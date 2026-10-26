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
        usable(s)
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
fn policy() -> Option<J> {
    let output = Command::new("/usr/bin/timeout")
        .args(["--signal=KILL", "2", "/usr/bin/pw-dump"])
        .output()
        .ok()?;
    (output.status.success() && output.stdout.len() <= 8 * 1024 * 1024)
        .then(|| J::parse(&output.stdout).ok())
        .flatten()
}
fn policy_node<'a>(graph: &'a J, stream: &J) -> Option<&'a J> {
    graph.arr().iter().find(|node| {
        let props = &node["info"]["props"];
        node["type"].str() == "PipeWire:Interface:Node"
            && props["media.class"].str() == "Stream/Output/Audio"
            && props["object.serial"].int() == stream["index"].int()
            && !stream["properties"]["application.process.id"]
                .str()
                .is_empty()
            && props["application.process.id"].text()
                == stream["properties"]["application.process.id"].text()
    })
}
fn follows_default(graph: &J, stream: &J) -> Option<bool> {
    let node = policy_node(graph, stream)?;
    let metadata = graph.arr().iter().find(|item| {
        item["type"].str() == "PipeWire:Interface:Metadata"
            && item["props"]["metadata.name"].str() == "default"
    })?;
    // Metadata overrides a client property. -1 explicitly returns the stream
    // to policy, and also clears WirePlumber's persisted application pin.
    for key in ["target.object", "target.node"] {
        if let Some(target) = metadata["metadata"]
            .arr()
            .iter()
            .find(|value| value["subject"] == node["id"] && value["key"].str() == key)
        {
            return Some(target["value"].text() == "-1");
        }
    }
    let props = &node["info"]["props"];
    Some(["target.object", "node.target"].iter().all(|key| {
        let value = props[key].text();
        value.is_empty() || value == "-1"
    }))
}
fn restore_target(graph: &J, stream: &J, target: Option<&J>) -> Result<(), String> {
    let node = policy_node(graph, stream).ok_or("Playback stream changed during recovery")?;
    let destination = if let Some(sink) = target {
        Some(
            graph
                .arr()
                .iter()
                .find(|item| {
                    let props = &item["info"]["props"];
                    item["type"].str() == "PipeWire:Interface:Node"
                        && props["media.class"].str() == "Audio/Sink"
                        && props["object.serial"].int() == sink["index"].int()
                        && props["node.name"].str() == sink["name"].str()
                })
                .ok_or("Playback output changed during recovery")?["id"]
                .int()
                .to_string(),
        )
    } else {
        None
    };
    for key in ["target.object", "target.node"] {
        // Use PulseAudio's target.node form for an explicit choice. Retaining
        // target.object (even -1) would mask a later application-device move.
        let value = destination.as_deref().filter(|_| key == "target.node");
        let mut command = Command::new("/usr/bin/timeout");
        command.args([
            "--signal=KILL",
            "2",
            "/usr/bin/pw-metadata",
            "-n",
            "default",
        ]);
        if value.is_none() {
            command.arg("-d");
        }
        command.args(["--", &node["id"].int().to_string(), key]);
        if let Some(value) = value {
            command.args([value, "Spa:Id"]);
        }
        let output = command.output().map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err("Cannot return playback to the selected default output".into());
        }
    }
    Ok(())
}
fn process_start(stream: &J) -> String {
    stream["properties"]["application.process.id"]
        .str()
        .parse::<u32>()
        .ok()
        .and_then(|pid| fs::read_to_string(format!("/proc/{pid}/stat")).ok())
        .and_then(|stat| {
            stat.rsplit_once(')')
                .and_then(|(_, fields)| fields.split_whitespace().nth(19))
                .map(str::to_owned)
        })
        .unwrap_or_default()
}
fn stream_identity(stream: &J) -> J {
    J::Object(
        [
            "application.id",
            "application.name",
            "media.name",
            "media.role",
        ]
        .into_iter()
        .map(|key| (key.into(), stream["properties"][key].clone()))
        .collect(),
    )
}
fn stream_key(stream: &J) -> J {
    J::obj([
        ("index", stream["index"].clone()),
        (
            "pid",
            stream["properties"]["application.process.id"].clone(),
        ),
        ("processStart", process_start(stream).into()),
        ("identity", stream_identity(stream)),
    ])
}
fn same_stream(saved: &J, stream: &J) -> bool {
    saved["index"] == stream["index"]
        && !saved["pid"].str().is_empty()
        && saved["pid"] == stream["properties"]["application.process.id"]
        && (saved["processStart"].str().is_empty()
            || saved["processStart"].str() == process_start(stream))
}
fn recreated_stream(saved: &J, stream: &J) -> bool {
    !saved["processStart"].str().is_empty()
        && saved["pid"] == stream["properties"]["application.process.id"]
        && saved["processStart"].str() == process_start(stream)
        && !saved["identity"]["application.name"].str().is_empty()
        && saved["identity"] == stream_identity(stream)
}
fn original_stream<'a>(saved: &'a [J], stream: &J, current: &[J]) -> Option<&'a J> {
    if let Some(entry) = saved.iter().find(|entry| same_stream(entry, stream)) {
        return Some(entry);
    }
    // A graph restart changes PulseAudio stream IDs. Recover only an
    // unambiguous stream from the same process incarnation and identity.
    let mut candidates = saved.iter().filter(|entry| recreated_stream(entry, stream));
    let entry = candidates.next()?;
    (candidates.next().is_none()
        && current
            .iter()
            .filter(|s| recreated_stream(entry, s))
            .count()
            == 1)
        .then_some(entry)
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
pub(crate) fn remember(physical_playback: bool) -> Result<(), String> {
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
            let graph = policy();
            for stream in listing("sink-inputs")?.arr().iter().take(256) {
                if let Some(sink) = sinks
                    .arr()
                    .iter()
                    .find(|s| native(s) && s["index"] == stream["sink"])
                {
                    let mut saved = stream_key(stream);
                    set(&mut saved, "route", route(sink));
                    if let Some(follows) = graph.as_ref().and_then(|g| follows_default(g, stream)) {
                        set(&mut saved, "followDefault", follows.into());
                    }
                    streams.push(saved);
                }
            }
            let preferred = previous.as_ref().filter(|saved| {
                saved["fallbackName"].str() == name && resolve(&saved["default"], &sinks).is_none()
            }).map(|saved| saved["default"].clone()).unwrap_or_else(|| route(default));
            return save(&J::obj([
                ("pending", true.into()),
                ("boot", boot().into()),
                ("default", preferred),
                ("fallbackName", previous.as_ref().map(|saved| saved["fallbackName"].clone()).unwrap_or(J::Null)),
                ("streams", J::Array(streams)),
                ("hardwareMixer", if physical_playback { super::hardware_mixer::snapshot() } else { J::Null }),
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
pub(super) fn hardware_mixer() -> J {
    path().ok().and_then(|p| load(&p))
        .map(|saved| saved["hardwareMixer"].clone()).unwrap_or(J::Null)
}
fn usable(sink: &J) -> bool {
    native(sink) && !sink["ports"].arr().iter().any(|port| {
        port["name"] == sink["active_port"]
            && matches!(port["available"].str(), "no" | "not available")
    })
}
fn fallback<'a>(sinks: &'a J, current: &str) -> Option<&'a J> {
    sinks.arr().iter().find(|sink| usable(sink) && sink["name"].str() == current)
        .or_else(|| sinks.arr().iter().find(|sink| usable(sink)))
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
            set(&mut entry, "followDefault", true.into());
            entries.push(entry);
        }
    }
    set(&mut saved, "streams", J::Array(entries));
    let _ = save(&saved);
}
pub(crate) fn restore(mut local: impl FnMut() -> bool, complete: bool) -> Result<(), String> {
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
        // The preparatory pass must not wait on missing hardware before the
        // recovery helper gets a chance to refresh its enumeration.
        if complete && started.elapsed() >= Duration::from_secs(3)
            && fallback(&sinks, &pulse(&["get-default-sink"]).unwrap_or_default()).is_some()
        {
            break sinks;
        }
        if !complete || started.elapsed() >= Duration::from_secs(3) {
            return Err("The saved native playback device is not available yet".into());
        }
        thread::sleep(Duration::from_millis(100));
    };
    let preferred = resolve(&saved["default"], &sinks);
    let target = preferred.or_else(|| fallback(&sinks, &pulse(&["get-default-sink"]).unwrap_or_default()))
        .ok_or("No native playback device is available")?;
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
        let graph = policy();
        let streams = listing("sink-inputs")?;
        for stream in streams.arr() {
            if !local() || started.elapsed() >= Duration::from_secs(10) {
                return Ok(());
            }
            if let Some(original) = original_stream(saved["streams"].arr(), stream, streams.arr()) {
                let original_sink = resolve(&original["route"], &sinks);
                let sink = original_sink.unwrap_or(target);
                if let Some(graph) = &graph {
                    restore_target(
                        graph,
                        stream,
                        (!original["followDefault"].bool() && original_sink.is_some()).then_some(sink),
                    )?;
                } else {
                    pulse(&[
                        "move-sink-input",
                        &stream["index"].int().to_string(),
                        sink["name"].str(),
                    ])?;
                }
            }
        }
    }
    if !local() {
        return Ok(());
    }
    // Save the recreated name for the next cold boot; retain stable identity.
    if preferred.is_some() {
        set(&mut saved, "default", route(target));
    }
    set(&mut saved, "fallbackName", if preferred.is_none() { target["name"].clone() } else { J::Null });
    if complete || saved["boot"].str() != boot() {
        set(&mut saved, "streams", J::Array(Vec::new()));
    }
    set(&mut saved, "boot", boot().into());
    set(&mut saved, "pending", (!complete).into());
    save(&saved)?;
    if complete {
        eprintln!("Native playback selection and affected application routes restored");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_preference_wins_over_remote_monitor_and_missing_hardware_has_a_native_fallback() {
        let preferred = J::parse(br#"{"name":"alsa_output.headphones","active_port":"headphones","properties":{"device.serial":"USB-123"}}"#).unwrap();
        let saved = route(&preferred);
        let sinks = J::parse(br#"[{"name":"fnrdp_host_1000_USB_0"},{"name":"auto_null"},{"name":"alsa_output.headphones.2","properties":{"device.serial":"USB-123"}},{"name":"alsa_output.monitor","active_port":"hdmi","ports":[{"name":"hdmi","available":"yes"}]}]"#).unwrap();
        let target = resolve(&saved, &sinks).or_else(|| fallback(&sinks, "alsa_output.monitor")).unwrap();
        assert_eq!(target["name"].str(), "alsa_output.headphones.2");
        let absent = J::parse(br#"[{"name":"fnrdp_host_1000_USB_0"},{"name":"auto_null"},{"name":"alsa_output.unplugged","active_port":"hdmi","ports":[{"name":"hdmi","available":"no"}]},{"name":"alsa_output.monitor","active_port":"hdmi","ports":[{"name":"hdmi","available":"yes"}]}]"#).unwrap();
        assert!(resolve(&saved, &absent).is_none());
        assert_eq!(fallback(&absent, "fnrdp_host_1000_USB_0").unwrap()["name"].str(), "alsa_output.monitor");
        assert_eq!(saved["name"].str(), "alsa_output.headphones");
        assert!(fallback(&J::parse(br#"[{"name":"auto_null"},{"name":"fnrdp_host_1000_HDMI_0"}]"#).unwrap(), "auto_null").is_none());
    }
    #[test]
    fn graph_restart_matches_only_one_stream_from_the_original_process() {
        let mut stream = J::obj([
            ("index", 10i64.into()),
            (
                "properties",
                J::obj([
                    (
                        "application.process.id",
                        std::process::id().to_string().into(),
                    ),
                    ("application.name", "Browser".into()),
                    ("media.name", "Tab".into()),
                ]),
            ),
        ]);
        let saved = stream_key(&stream);
        assert!(!saved["processStart"].str().is_empty());
        set(&mut stream, "index", 20i64.into());
        assert!(
            original_stream(
                std::slice::from_ref(&saved),
                &stream,
                std::slice::from_ref(&stream)
            )
            .is_some()
        );
        assert!(
            original_stream(
                &[saved.clone(), saved.clone()],
                &stream,
                std::slice::from_ref(&stream)
            )
            .is_none()
        );
        assert!(
            original_stream(
                std::slice::from_ref(&saved),
                &stream,
                &[stream.clone(), stream.clone()]
            )
            .is_none()
        );
        let mut reused = saved.clone();
        set(&mut reused, "processStart", "different-incarnation".into());
        assert!(original_stream(&[reused], &stream, std::slice::from_ref(&stream)).is_none());
    }
    #[test]
    fn recovery_distinguishes_default_following_from_explicit_application_outputs() {
        let stream =
            J::parse(br#"{"index":260,"properties":{"application.process.id":"123"}}"#).unwrap();
        let mut graph = J::parse(br#"[{"id":58,"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Stream/Output/Audio","object.serial":260,"application.process.id":123}}},{"type":"PipeWire:Interface:Metadata","props":{"metadata.name":"default"},"metadata":[]}]"#).unwrap();
        assert_eq!(follows_default(&graph, &stream), Some(true));
        let J::Array(items) = &mut graph else {
            unreachable!()
        };
        set(
            &mut items[1],
            "metadata",
            J::parse(br#"[{"subject":58,"key":"target.object","value":169}]"#).unwrap(),
        );
        assert_eq!(follows_default(&graph, &stream), Some(false));
        let J::Array(items) = &mut graph else {
            unreachable!()
        };
        set(
            &mut items[1],
            "metadata",
            J::parse(br#"[{"subject":58,"key":"target.object","value":-1}]"#).unwrap(),
        );
        assert_eq!(follows_default(&graph, &stream), Some(true));
        let mut reused = stream.clone();
        set(
            &mut reused,
            "properties",
            J::obj([("application.process.id", "456".into())]),
        );
        assert_eq!(follows_default(&graph, &reused), None);
    }
    #[test]
    #[ignore = "Requires a disposable PipeWire graph with FNRDP_ROUTE_TEST_OUTPUTS set"]
    fn live_restore_retains_default_following_and_explicit_routes() {
        let outputs = std::env::var("FNRDP_ROUTE_TEST_OUTPUTS").unwrap();
        let (a, b) = outputs.split_once(',').unwrap();
        assert!(a.starts_with("qa_") && b.starts_with("qa_"));
        let stream_index = std::env::var("FNRDP_ROUTE_TEST_STREAM")
            .unwrap()
            .parse::<i64>()
            .unwrap();
        let state = path().unwrap();
        assert!(state.to_string_lossy().contains("fnrdp-route-qa"));
        let sinks = listing("sinks").unwrap();
        let target = sinks
            .arr()
            .iter()
            .find(|sink| sink["name"].str() == a)
            .unwrap();
        let original = listing("sink-inputs")
            .unwrap()
            .arr()
            .iter()
            .find(|s| s["index"].int() == stream_index)
            .unwrap()
            .clone();
        for follows in [true, false] {
            let mut entry = stream_key(&original);
            set(&mut entry, "route", route(target));
            set(&mut entry, "followDefault", follows.into());
            save(&J::obj([
                ("pending", true.into()),
                ("boot", boot().into()),
                ("default", route(target)),
                ("streams", J::Array(vec![entry])),
            ]))
            .unwrap();
            pulse(&["set-default-sink", b]).unwrap();
            pulse(&["move-sink-input", &stream_index.to_string(), b]).unwrap();
            thread::sleep(Duration::from_millis(150));
            restore(|| true, false).unwrap();
            let prepared = load(&state).unwrap();
            assert!(prepared["pending"].bool());
            assert_eq!(prepared["streams"].arr().len(), 1);
            // Recovery can change the output again after that first pass.
            // Retain enough state to restore this same application afterwards.
            pulse(&["set-default-sink", b]).unwrap();
            pulse(&["move-sink-input", &stream_index.to_string(), b]).unwrap();
            restore(|| true, true).unwrap();
            assert!(!load(&state).unwrap()["pending"].bool());
            thread::sleep(Duration::from_millis(150));
            assert_eq!(
                follows_default(&policy().unwrap(), &original),
                Some(follows)
            );
            pulse(&["set-default-sink", b]).unwrap();
            thread::sleep(Duration::from_millis(150));
            let current = listing("sink-inputs")
                .unwrap()
                .arr()
                .iter()
                .find(|s| s["index"].int() == stream_index)
                .unwrap()
                .clone();
            let expected = if follows { b } else { a };
            assert!(
                sinks
                    .arr()
                    .iter()
                    .any(|sink| sink["index"] == current["sink"] && sink["name"].str() == expected)
            );
        }
    }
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
