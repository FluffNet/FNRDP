//! Authenticated physical playback leases. Never grant capture or audio-group membership.
use super::*;
use std::os::unix::process::CommandExt;
use std::{
    fs,
    os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt},
    path::Path,
    sync::{Arc, Mutex},
};

#[derive(Default)]
pub(crate) struct AccessState {
    users: usize,
    grant: Option<Grant>,
}
pub(crate) struct Lease(Arc<Mutex<AccessState>>);
impl Lease {
    pub(crate) fn acquire(
        shared: Arc<Mutex<AccessState>>,
        user: &str,
        uid: u32,
    ) -> Result<Self, String> {
        let mut state = shared.lock().unwrap();
        if state.users == 0 {
            state.grant = Some(Grant::new(user, uid)?);
        }
        state.users += 1;
        drop(state);
        Ok(Self(shared))
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        let mut state = self.0.lock().unwrap();
        state.users -= 1;
        if state.users == 0 {
            state.grant.take();
        }
    }
}
fn playback_device(name: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if let Some(card) = name.strip_prefix("controlC") {
        return digits(card);
    }
    name.strip_prefix("pcmC")
        .and_then(|s| s.strip_suffix('p'))
        .and_then(|s| s.split_once('D'))
        .is_some_and(|(card, device)| digits(card) && digits(device))
}
fn valid_device(path: &Path, device: Option<u64>) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.uid() == 0
            && m.file_type().is_char_device()
            && ((m.rdev() >> 8) & 0xfff) == 116
            && device.is_none_or(|id| id == m.rdev())
    })
}
fn acl(path: &Path, uid: u32) -> Result<Option<String>, String> {
    let out = Command::new("/usr/bin/getfacl")
        .args(["-cpn", "--"])
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("Cannot read physical playback permissions".into());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    if text
        .lines()
        .find_map(|s| s.strip_prefix("mask::"))
        .is_some_and(|s| !s.starts_with("rw"))
    {
        return Err("Physical playback device has a restricted ACL mask".into());
    }
    let prefix = format!("user:{uid}:");
    Ok(text
        .lines()
        .find_map(|s| s.strip_prefix(&prefix))
        .map(|s| s.split_whitespace().next().unwrap_or("").to_owned()))
}
fn set_acl(path: &Path, uid: u32, permission: Option<&str>) -> Result<(), String> {
    let mut command = Command::new("/usr/bin/setfacl");
    command.arg("--no-mask");
    if let Some(p) = permission {
        if !matches!(
            p,
            "---" | "r--" | "-w-" | "rw-" | "--x" | "r-x" | "-wx" | "rwx"
        ) {
            return Err("Invalid saved playback permission".into());
        }
        command.args(["--modify", &format!("u:{uid}:{p}")]);
    } else {
        command.args(["--remove", &format!("u:{uid}")]);
    }
    let status = command
        .arg("--")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Cannot update physical playback permissions".into())
    }
}
fn journal(user: &str) -> PathBuf {
    PathBuf::from(format!(
        "/run/fnrdp-host-auth-{user}/physical-playback.json"
    ))
}
struct Grant {
    user: String,
    uid: u32,
    entries: Vec<J>,
}
impl Grant {
    fn save(&self) -> Result<(), String> {
        let path = journal(&self.user);
        let tmp = path.with_extension("tmp");
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .custom_flags(0x20000)
            .open(&tmp)
            .map_err(|e| e.to_string())?;
        file.write_all(J::Array(self.entries.clone()).encode().as_bytes())
            .map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        fs::rename(tmp, path).map_err(|e| e.to_string())
    }
    fn new(user: &str, uid: u32) -> Result<Self, String> {
        let mut grant = Self {
            user: user.into(),
            uid,
            entries: Vec::new(),
        };
        let hardware = fs::read_to_string("/proc/asound/pcm").map_err(|e| e.to_string())?;
        let cards: Vec<_> = endpoints(&hardware).iter().map(|e| e.0).collect();
        for entry in fs::read_dir("/dev/snd")
            .map_err(|e| e.to_string())?
            .flatten()
            .take(512)
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name
                .strip_prefix("controlC")
                .is_some_and(|card| card.parse::<u32>().is_ok_and(|id| !cards.contains(&id)))
            {
                continue;
            }
            if !playback_device(&name) || !valid_device(&entry.path(), None) {
                continue;
            }
            let previous = acl(&entry.path(), uid)?;
            if previous.as_deref().is_some_and(|p| p.starts_with("rw")) {
                continue;
            }
            let device = fs::symlink_metadata(entry.path())
                .map_err(|e| e.to_string())?
                .rdev();
            grant.entries.push(J::obj([
                ("name", name.into()),
                ("device", (device as i64).into()),
                ("previous", previous.map(J::from).unwrap_or(J::Null)),
            ]));
            // Persist before changing access so a killed guard can be cleaned up.
            grant.save()?;
            set_acl(&entry.path(), uid, Some("rw-"))?;
        }
        eprintln!(
            "Physical playback access leased to authenticated account {user}; capture devices excluded"
        );
        Ok(grant)
    }
}
impl Drop for Grant {
    fn drop(&mut self) {
        let _ = cleanup_uid(&self.user, self.uid);
    }
}
fn cleanup_uid(user: &str, uid: u32) -> Result<(), String> {
    let path = journal(user);
    let data = match fs::read(&path) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    if !fs::symlink_metadata(&path).is_ok_and(|m| {
        m.uid() == 0 && m.is_file() && m.permissions().mode() & 0o077 == 0 && m.len() <= 131072
    }) {
        return Err("Invalid physical playback recovery journal".into());
    }
    let entries = J::parse(&data)?;
    let local = crate::host::session::owns_physical_console(uid);
    for entry in entries.arr().iter().take(512) {
        let name = entry["name"].str();
        if !playback_device(name) {
            continue;
        }
        let device = Path::new("/dev/snd").join(name);
        // logind owns permissions again after this account takes the console.
        if !local
            && valid_device(&device, Some(entry["device"].int() as u64))
            && acl(&device, uid)?.as_deref() == Some("rw-")
        {
            let previous = if entry["previous"] == J::Null {
                None
            } else {
                Some(entry["previous"].str())
            };
            set_acl(&device, uid, previous)?;
        }
    }
    fs::remove_file(path).map_err(|e| e.to_string())
}
pub(crate) fn cleanup(user: &str) -> Result<(), String> {
    if crate::host::auth::uid() != 0 || !crate::host::auth::valid_user(user) {
        return Err("Physical playback cleanup requires the account guard".into());
    }
    let out = Command::new("/usr/bin/id")
        .args(["-u", user])
        .output()
        .map_err(|e| e.to_string())?;
    let uid = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<u32>()
        .map_err(|_| "Invalid audio account")?;
    if !out.status.success() || uid < 1000 {
        return Err("Invalid audio account".into());
    }
    cleanup_uid(user, uid)
}

pub(crate) struct Outputs {
    children: Vec<Child>,
    previous: String,
    names: Vec<String>,
    started: Instant,
    last_attempt: Instant,
    selected: bool,
    mixer: J,
    mixer_outputs: Vec<(u32, String)>,
    mixer_applied: std::collections::BTreeSet<u32>,
}
fn endpoints(text: &str) -> Vec<(u32, u32, String)> {
    text.lines()
        .filter_map(|line| {
            let (id, details) = line.split_once(':')?;
            if !details.contains("playback ") {
                return None;
            }
            let (card, dev) = id.trim().split_once('-')?;
            Some((
                card.parse().ok()?,
                dev.parse().ok()?,
                details.split(':').next()?.trim().to_owned(),
            ))
        })
        .take(64)
        .collect()
}
fn preference() -> PathBuf {
    std::env::var_os("FNRDP_HOST_STATE")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::settings::xdg("XDG_STATE_HOME", ".local/state").join("fnrdp"))
        .join("host-audio-output")
}
fn card_description(cards: &str, card: u32) -> Option<&str> {
    cards.lines().find_map(|line| {
        let (index, _) = line.trim().split_once(' ')?;
        (index.parse::<u32>().ok()? == card)
            .then(|| line.split_once(" - ").map(|(_, name)| name.trim()))
            .flatten()
    })
}
fn connected_monitor(eld: &str) -> Option<&str> {
    let value = |key| {
        eld.lines().find_map(|line| {
            let (name, value) = line.split_once(char::is_whitespace)?;
            (name == key).then_some(value.trim())
        })
    };
    (value("monitor_present") == Some("1") && value("eld_valid") == Some("1"))
        .then(|| value("monitor_name"))
        .flatten()
}
fn route_label(card: u32, label: &str) -> Option<String> {
    let Some(index) = label
        .strip_prefix("HDMI ")
        .and_then(|s| s.parse::<u32>().ok())
    else {
        return Some(label.into());
    };
    let Ok(entries) = fs::read_dir(format!("/proc/asound/card{card}")) else {
        return Some(label.into());
    };
    let mut found = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("eld#") || !name.ends_with(&format!(".{index}")) {
            continue;
        }
        if let Ok(text) = fs::read_to_string(entry.path()) {
            found = true;
            if let Some(monitor) = connected_monitor(&text) {
                return Some(monitor.into());
            }
        }
    }
    (!found).then(|| label.into())
}
fn existing_output(sinks: &J, card: u32, device: u32) -> Option<&str> {
    sinks.arr().iter().find_map(|sink| {
        let properties = &sink["properties"];
        (!sink["name"].str().starts_with("fnrdp_host_")
            && properties["alsa.card"].str().parse::<u32>().ok() == Some(card)
            && properties["alsa.device"].str().parse::<u32>().ok() == Some(device))
        .then(|| sink["name"].str())
    })
}
impl Outputs {
    pub(crate) fn new() -> Result<Self, String> {
        let mut output = Self {
            children: Vec::new(),
            previous: pulse(&["get-default-sink"])?,
            names: Vec::new(),
            started: Instant::now(),
            last_attempt: Instant::now(),
            selected: false,
            mixer: super::routes::hardware_mixer(),
            mixer_outputs: Vec::new(),
            mixer_applied: std::collections::BTreeSet::new(),
        };
        let hardware = fs::read_to_string("/proc/asound/pcm").map_err(|e| e.to_string())?;
        let cards = fs::read_to_string("/proc/asound/cards").unwrap_or_default();
        let preferred = fs::read_to_string(preference()).unwrap_or_default();
        let native = pulse(&["--format=json", "list", "sinks"])
            .ok()
            .and_then(|text| J::parse(text.as_bytes()).ok())
            .unwrap_or(J::Null);
        let endpoints = endpoints(&hardware);
        let mut outputs = Vec::new();
        let parent = std::process::id();
        for (card, device, label) in &endpoints {
            let (card, device) = (*card, *device);
            if label.contains("Digital")
                && endpoints
                    .iter()
                    .any(|e| e.0 == card && e.2.contains("Analog"))
            {
                continue;
            }
            let Some(route) = route_label(card, label) else {
                continue;
            };
            let id = fs::read_to_string(format!("/sys/class/sound/card{card}/id"))
                .unwrap_or_else(|_| card.to_string());
            let id: String = id
                .trim()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            let name = existing_output(&native, card, device)
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    format!("fnrdp_host_{}_{}_{}", crate::host::auth::uid(), id, device)
                });
            let card_name = card_description(&cards, card).unwrap_or(label);
            let description =
                format!("{card_name} - {route}").replace(['"', '\\', '\n', '\r'], " ");
            // Keep an explicit selection; otherwise prefer speakers/headphones to HDMI.
            let rank = if name == preferred.trim() {
                0
            } else if label.contains("USB") {
                1
            } else if label.contains("HDMI") {
                4
            } else if label.contains("Digital") {
                3
            } else {
                2
            };
            outputs.push((rank, name.clone()));
            if existing_output(&native, card, device).is_some() {
                continue;
            }
            output.mixer_outputs.push((card, name.clone()));
            let props = format!(
                "{{ factory.name = api.alsa.pcm.sink node.name = {name} node.description = \"{description}\" media.class = Audio/Sink node.virtual = false device.class = sound api.alsa.path = \"hw:{card},{device}\" audio.channels = 2 audio.position = [ FL FR ] object.linger = false }}"
            );
            let mut command = Command::new("/usr/bin/pw-cli");
            command
                .args(["-m", "create-node", "adapter", &props])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            // A killed host must not leave a helper retaining playback hardware.
            unsafe {
                command.pre_exec(move || {
                    unsafe extern "C" {
                        fn prctl(option: i32, ...) -> i32;
                        fn getppid() -> i32;
                    }
                    if prctl(1, 15) != 0 || getppid() as u32 != parent {
                        return Err(std::io::Error::other("Physical playback owner ended"));
                    }
                    Ok(())
                });
            }
            output
                .children
                .push(command.spawn().map_err(|e| e.to_string())?);
        }
        outputs.sort_by_key(|(rank, _)| *rank);
        output.names = outputs.into_iter().map(|(_, name)| name).collect();
        Ok(output)
    }
    pub(crate) fn poll(&mut self) {
        if (self.selected && self.mixer_outputs.iter().all(|(card, _)| self.mixer_applied.contains(card)))
            || self.started.elapsed().as_secs() >= 5
            || self.last_attempt.elapsed().as_millis() < 250
        {
            return;
        }
        self.last_attempt = Instant::now();
        let Ok(sinks) = pulse(&["list", "short", "sinks"]) else {
            return;
        };
        if self.selected {
            // Finish output selection and stream policy on the preceding poll.
            // Their setup can reset ALSA controls after a node first appears.
            for (card, name) in &self.mixer_outputs {
                if !self.mixer_applied.contains(card)
                    && sinks.lines().any(|line| line.split('\t').nth(1) == Some(name.as_str()))
                {
                    match super::hardware_mixer::restore(&self.mixer, *card) {
                        Ok(count) => {
                            self.mixer_applied.insert(*card);
                            if count > 0 { eprintln!("Preserved {count} native playback mixer values for ALSA card {card}"); }
                        }
                        Err(error) => {
                            eprintln!("Physical playback mixer: {error}");
                        }
                    }
                }
            }
            return;
        }
        if let Some(first) = self.names.iter().find(|name| {
            sinks
                .lines()
                .any(|line| line.split('\t').nth(1) == Some(name.as_str()))
        }) {
            if pulse(&["set-default-sink", first]).is_ok() {
                move_streams("sink-inputs", &self.previous, first);
                self.selected = true;
                eprintln!("Host playback ready on this account's physical output devices");
            }
        }
    }
}
impl Drop for Outputs {
    fn drop(&mut self) {
        super::routes::remember_remote_streams(&self.names);
        if let Ok(current) = pulse(&["get-default-sink"])
            && self.names.contains(&current)
        {
            let path = preference();
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(path, current);
        }
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
        // Release raw ALSA nodes before native policy tries to reopen them.
        // Full identity-based restoration waits for authenticated local login.
        if pulse(&["list", "short", "sinks"]).is_ok_and(|text| {
            text.lines()
                .any(|line| line.split('\t').nth(1) == Some(self.previous.as_str()))
        }) {
            let _ = pulse(&["set-default-sink", &self.previous]);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permissions_exclude_capture_midi_and_path_traversal() {
        for p in ["controlC0", "controlC12", "pcmC0D0p", "pcmC12D24p"] {
            assert!(playback_device(p));
        }
        for p in [
            "pcmC0D0c",
            "hwC0D0",
            "seq",
            "timer",
            "../controlC0",
            "controlC",
            "pcmC1Dxp",
            "pcmC1D2p/other",
        ] {
            assert!(!playback_device(p));
        }
    }
    #[test]
    fn enumerates_playback_without_capture_only_devices() {
        assert_eq!(
            endpoints(
                "00-00: Generic Analog : Generic Analog : playback 1 : capture 1\n01-02: USB : USB : capture 1\n02-03: HDMI : HDMI : playback 1\nbad"
            ),
            [(0, 0, "Generic Analog".into()), (2, 3, "HDMI".into())]
        );
    }
    #[test]
    fn monitors_require_a_connected_valid_eld_and_native_routes_are_reused() {
        assert_eq!(
            connected_monitor("monitor_present\t1\neld_valid\t1\nmonitor_name\tDELL S2721H\n"),
            Some("DELL S2721H")
        );
        assert_eq!(
            connected_monitor("monitor_present\t0\neld_valid\t0\n"),
            None
        );
        assert_eq!(
            connected_monitor("monitor_present\t1\neld_valid\t0\nmonitor_name\tOld monitor"),
            None
        );
        let sinks=J::parse(br#"[{"name":"alsa_output.monitor","properties":{"alsa.card":"0","alsa.device":"7"}},{"name":"fnrdp_host_1000_HDMI_8","properties":{"alsa.card":"0","alsa.device":"8"}}]"#).unwrap();
        assert_eq!(existing_output(&sinks, 0, 7), Some("alsa_output.monitor"));
        assert_eq!(existing_output(&sinks, 0, 8), None);
        assert_eq!(existing_output(&sinks, 1, 7), None);
    }
}
