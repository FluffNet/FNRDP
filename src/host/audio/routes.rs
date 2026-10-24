//! Restore native playback by device identity after authenticated seat handoff.
//! Remote selections are separate from the physical desktop's saved choice.
use super::*;
use std::{fs, os::unix::fs::MetadataExt, path::Path, thread, time::Duration};

const FILE: &str = "native-playback.json";
const KEYS: &[&str] = &[
    "device.bus_path",
    "device.serial",
    "api.bluez5.address",
    "alsa.id",
    "alsa.device",
    "device.profile.name",
];
fn set(value: &mut J, key: &str, next: J) {
    if let J::Object(fields) = value {
        fields.insert(key.into(), next);
    }
}
fn path() -> Result<PathBuf, String> {
    Ok(
        PathBuf::from(std::env::var_os("FNRDP_HOST_STATE").ok_or("Missing audio state")?)
            .join(FILE),
    )
}
fn load(path: &Path) -> Option<J> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(0x20000)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.uid() < 1000 || meta.mode() & 0o077 != 0 || meta.len() > 262144 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(262145).read_to_end(&mut bytes).ok()?;
    J::parse(&bytes).ok()
}
fn save(value: &J) -> Result<(), String> {
    crate::storage::atomic_write(&path()?, value.encode().as_bytes(), false)
}
pub(crate) fn pending_for(user: &str) -> bool {
    super::super::auth::valid_user(user)
        && load(&PathBuf::from(format!("/var/lib/fnrdp-host-{user}/{FILE}")))
            .is_some_and(|j| j["pending"].bool() || j["boot"].str() != boot())
}
fn native(sink: &J) -> bool {
    let name = sink["name"].str();
    !name.is_empty() && name != "auto_null" && !name.starts_with("fnrdp_")
}
fn route(sink: &J) -> J {
    J::obj([
        ("name", sink["name"].clone()),
        ("port", sink["active_port"].clone()),
        (
            "identity",
            J::Object(
                KEYS.iter()
                    .filter_map(|&key| {
                        let value = sink["properties"][key].str();
                        (!value.is_empty()).then(|| (key.into(), value.into()))
                    })
                    .collect(),
            ),
        ),
    ])
}
fn resolve<'a>(saved: &J, sinks: &'a J) -> Option<&'a J> {
    let identity = &saved["identity"];
    let compatible = |s: &&J| {
        native(s)
            && KEYS
                .iter()
                .all(|&k| identity[k].str().is_empty() || identity[k] == s["properties"][k])
    };
    // Names can gain a .2 suffix when logind removes and recreates a device.
    // Never match just a label, numeric PipeWire ID or ALSA card number.
    sinks
        .arr()
        .iter()
        .find(|s| compatible(s) && s["name"] == saved["name"])
        .or_else(|| {
            sinks
                .arr()
                .iter()
                .find(|s| compatible(s) && KEYS[..4].iter().any(|&k| !identity[k].str().is_empty()))
        })
}
fn listing(kind: &str) -> Result<J, String> {
    J::parse(pulse(&["--format=json", "list", kind])?.as_bytes())
}
fn stream_key(stream: &J) -> J {
    J::obj([
        ("index", stream["index"].clone()),
        (
            "pid",
            stream["properties"]["application.process.id"].clone(),
        ),
    ])
}
fn same_stream(saved: &J, stream: &J) -> bool {
    saved["index"] == stream["index"]
        && !saved["pid"].str().is_empty()
        && saved["pid"] == stream["properties"]["application.process.id"]
}
fn boot() -> String {
    fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .unwrap_or_default()
        .trim()
        .into()
}
fn configured_sink() -> Option<String> {
    let output = Command::new("/usr/bin/timeout")
        .args([
            "--signal=KILL",
            "2",
            "/usr/bin/pw-metadata",
            "-n",
            "default",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| {
            if !line.contains("key:'default.configured.audio.sink'") {
                return None;
            }
            let value = line.split_once(" value:'")?.1.rsplit_once("' type:")?.0;
            Some(J::parse(value.as_bytes()).ok()?["name"].str().to_owned())
        })
}
fn cold_selection(saved: &J, configured: &str) -> bool {
    configured == saved["default"]["name"].str() || configured.starts_with("fnrdp_")
}
/// Called before prepare() switches away from the native seat and ALSA nodes
/// disappear. A reconnect or cold-start remote login must not overwrite it.
pub(crate) fn remember() -> Result<(), String> {
    let previous = path().ok().and_then(|p| load(&p));
    if super::super::session::owns_physical_console(super::super::auth::uid()) {
        let sinks = listing("sinks")?;
        let name = pulse(&["get-default-sink"])?;
        if let Some(default) = sinks
            .arr()
            .iter()
            .find(|s| native(s) && s["name"].str() == name)
        {
            let mut streams = Vec::new();
            for stream in listing("sink-inputs")?.arr().iter().take(256) {
                if let Some(sink) = sinks
                    .arr()
                    .iter()
                    .find(|s| native(s) && s["index"] == stream["sink"])
                {
                    let mut saved = stream_key(stream);
                    set(&mut saved, "route", route(sink));
                    streams.push(saved);
                }
            }
            return save(&J::obj([
                ("pending", true.into()),
                ("boot", boot().into()),
                ("default", route(default)),
                ("streams", J::Array(streams)),
            ]));
        }
    }
    if let Some(mut previous) = previous {
        if !previous["pending"].bool() || previous["boot"].str() != boot() {
            set(&mut previous, "streams", J::Array(Vec::new()));
        }
        set(&mut previous, "boot", boot().into());
        set(&mut previous, "pending", true.into());
        save(&previous)?;
    }
    Ok(())
}
/// Include applications opened during RDP, without replacing an existing
/// application's original per-device selection. No settings of other users.
pub(crate) fn remember_remote_streams(names: &[String]) {
    let Some(mut saved) = path()
        .ok()
        .and_then(|p| load(&p))
        .filter(|j| j["pending"].bool())
    else {
        return;
    };
    let Ok(sinks) = listing("sinks") else { return };
    let Ok(streams) = listing("sink-inputs") else {
        return;
    };
    let mut entries = saved["streams"].arr().to_vec();
    for stream in streams.arr().iter().take(256) {
        if entries.len() >= 256 {
            break;
        }
        if sinks
            .arr()
            .iter()
            .any(|s| names.iter().any(|n| n == s["name"].str()) && s["index"] == stream["sink"])
            && !entries.iter().any(|entry| same_stream(entry, stream))
        {
            let mut entry = stream_key(stream);
            set(&mut entry, "route", saved["default"].clone());
            entries.push(entry);
        }
    }
    set(&mut saved, "streams", J::Array(entries));
    let _ = save(&saved);
}
pub(crate) fn restore(mut local: impl FnMut() -> bool) -> Result<(), String> {
    let Some(mut saved) = path()
        .ok()
        .and_then(|p| load(&p))
        .filter(|j| j["pending"].bool() || j["boot"].str() != boot())
    else {
        return Ok(());
    };
    if !saved["pending"].bool() {
        // A recreated name may have been persisted before reboot. Only repair
        // that known selection; a later user choice always wins.
        let configured = configured_sink().unwrap_or_default();
        if !local() {
            return Ok(());
        }
        if !cold_selection(&saved, &configured) {
            set(&mut saved, "boot", boot().into());
            set(&mut saved, "streams", J::Array(Vec::new()));
            return save(&saved);
        }
    }
    let started = Instant::now();
    let sinks = loop {
        if !local() {
            return Ok(());
        }
        let sinks = listing("sinks")?;
        if resolve(&saved["default"], &sinks).is_some() {
            break sinks;
        }
        if started.elapsed() >= Duration::from_secs(3) {
            return Err("The saved native playback device is not available yet".into());
        }
        thread::sleep(Duration::from_millis(100));
    };
    let target = resolve(&saved["default"], &sinks).unwrap();
    if !local() {
        return Ok(());
    }
    let port = saved["default"]["port"].str();
    if !port.is_empty()
        && target["ports"]
            .arr()
            .iter()
            .any(|p| p["name"].str() == port)
    {
        pulse(&["set-sink-port", target["name"].str(), port])?;
    }
    pulse(&["set-default-sink", target["name"].str()])?;
    if saved["boot"].str() == boot() {
        for stream in listing("sink-inputs")?.arr() {
            if !local() || started.elapsed() >= Duration::from_secs(10) {
                return Ok(());
            }
            if let Some(original) = saved["streams"]
                .arr()
                .iter()
                .find(|r| same_stream(r, stream))
                && let Some(sink) = resolve(&original["route"], &sinks)
            {
                pulse(&[
                    "move-sink-input",
                    &stream["index"].int().to_string(),
                    sink["name"].str(),
                ])?;
            }
        }
    }
    if !local() {
        return Ok(());
    }
    // Save the recreated name for the next cold boot; retain stable identity.
    set(&mut saved, "default", route(target));
    set(&mut saved, "boot", boot().into());
    set(&mut saved, "pending", false.into());
    set(&mut saved, "streams", J::Array(Vec::new()));
    save(&saved)?;
    eprintln!("Native playback selection and affected application routes restored");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recreated_native_names_resolve_by_hardware_and_pcm_not_display_label() {
        let before=J::parse(br#"{"name":"alsa_output.headphones","active_port":"headphones","properties":{"device.serial":"USB-123","alsa.device":"0","device.profile.name":"analog-stereo"}}"#).unwrap();
        let sinks=J::parse(br#"[{"name":"fnrdp_host_1000_USB_0","properties":{"device.serial":"USB-123","alsa.device":"0","device.profile.name":"analog-stereo"}},{"name":"alsa_output.other","properties":{"device.serial":"USB-456","alsa.device":"0","device.profile.name":"analog-stereo"}},{"name":"alsa_output.headphones.2","properties":{"device.serial":"USB-123","alsa.device":"0","device.profile.name":"analog-stereo"}}]"#).unwrap();
        assert_eq!(
            resolve(&route(&before), &sinks).unwrap()["name"].str(),
            "alsa_output.headphones.2"
        );
        let mut wrong = before.clone();
        set(
            &mut wrong,
            "properties",
            J::obj([
                ("device.serial", "USB-123".into()),
                ("alsa.device", "1".into()),
            ]),
        );
        assert!(resolve(&route(&wrong), &sinks).is_none());
    }
    #[test]
    fn stream_ids_cannot_move_an_unrelated_reused_process_or_untracked_application() {
        let stream =
            J::parse(br#"{"index":19,"properties":{"application.process.id":"100"}}"#).unwrap();
        let saved = stream_key(&stream);
        assert!(same_stream(&saved, &stream));
        let mut other = stream.clone();
        set(
            &mut other,
            "properties",
            J::obj([("application.process.id", "101".into())]),
        );
        assert!(!same_stream(&saved, &other));
        set(&mut other, "index", 20i64.into());
        assert!(!same_stream(&saved, &other));
        assert!(!same_stream(&J::Null, &J::Null));
    }
    #[test]
    fn cold_boot_repair_preserves_a_later_native_user_selection() {
        let saved = J::obj([("default", J::obj([("name", "headphones.2".into())]))]);
        assert!(cold_selection(&saved, "headphones.2"));
        assert!(cold_selection(&saved, "fnrdp_host_1000_HDMI_0"));
        assert!(!cold_selection(&saved, "new-headphones"));
        assert!(!cold_selection(&saved, ""));
        let weak = J::obj([
            ("name", "old".into()),
            ("identity", J::obj([("alsa.device", "0".into())])),
        ]);
        let sinks =
            J::parse(br#"[{"name":"unrelated","properties":{"alsa.device":"0"}}]"#).unwrap();
        assert!(resolve(&weak, &sinks).is_none());
    }
    #[test]
    fn a_reused_sink_name_cannot_select_a_different_physical_device() {
        let saved = J::obj([
            ("name", "headphones".into()),
            (
                "identity",
                J::obj([("device.serial", "original-USB".into())]),
            ),
        ]);
        let sinks=J::parse(br#"[{"name":"headphones","properties":{"device.serial":"different-USB"}},{"name":"headphones.2","properties":{"device.serial":"original-USB"}}]"#).unwrap();
        assert_eq!(
            resolve(&saved, &sinks).unwrap()["name"].str(),
            "headphones.2"
        );
    }
}
