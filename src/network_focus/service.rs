//! Client-side, temporary Wi-Fi discovery integration. No saved profiles change.
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
const DIRECTORY: &str = "/run/fnrdp-network";
const TTL: Duration = Duration::from_secs(15);
const EMPTY: &str = "\"\"";
#[derive(Default)]
struct Leases(BTreeMap<String, Instant>);
impl Leases {
    fn update(&mut self, owner: String, focused: bool, now: Instant) {
        if !focused {
            self.0.remove(&owner);
        } else if self.0.contains_key(&owner) || self.0.len() < 16 {
            self.0.insert(owner, now + TTL);
        }
    }
    fn active(&mut self, now: Instant, mut alive: impl FnMut(&str) -> bool) -> bool {
        self.0.retain(|owner, until| now < *until && alive(owner));
        !self.0.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    interface: String,
    index: u32,
    network: u32,
    provider: String,
    profile: String,
}
#[derive(Clone, Debug)]
struct Saved {
    identity: Identity,
    original: String,
}
struct Observation {
    identity: Identity,
    bgscan: String,
}
enum Current {
    Present(String),
    Gone,
    Unavailable,
}
trait Radio {
    fn connected(&mut self) -> Vec<Observation>;
    fn current(&mut self, identity: &Identity) -> Current;
    fn set(&mut self, identity: &Identity, value: &str) -> bool;
}
trait Journal {
    fn save(&mut self, saved: &[Saved]) -> io::Result<()>;
}
#[derive(Default)]
struct Pauses {
    saved: Vec<Saved>,
    retry: bool,
}
impl Pauses {
    fn reconcile(
        &mut self,
        active: bool,
        radio: &mut impl Radio,
        journal: &mut impl Journal,
    ) -> io::Result<()> {
        self.retry = false;
        let connected = if active {
            radio.connected()
        } else {
            Vec::new()
        };
        let mut keep = Vec::new();
        for saved in &self.saved {
            let associated = connected.iter().any(|v| v.identity == saved.identity);
            match radio.current(&saved.identity) {
                Current::Unavailable => {
                    self.retry = true;
                    keep.push(saved.clone());
                }
                Current::Gone => {}
                // Respect a newer NetworkManager/admin update instead of
                // overwriting it with an old journal entry.
                Current::Present(value) if value != EMPTY => {}
                Current::Present(_) if active && associated => keep.push(saved.clone()),
                Current::Present(_) => {
                    if !radio.set(&saved.identity, &saved.original) {
                        self.retry = true;
                        keep.push(saved.clone());
                    }
                }
            }
        }
        if self.saved.len() != keep.len() {
            journal.save(&keep)?;
        }
        self.saved = keep;
        for observation in connected {
            if observation.bgscan == EMPTY
                || self
                    .saved
                    .iter()
                    .any(|s| s.identity == observation.identity)
                || self.saved.len() >= 64
            {
                continue;
            }
            let saved = Saved {
                identity: observation.identity,
                original: observation.bgscan,
            };
            self.saved.push(saved.clone());
            // The durable original must exist before any live setting changes.
            if let Err(error) = journal.save(&self.saved) {
                self.saved.pop();
                return Err(error);
            }
            if !radio.set(&saved.identity, EMPTY) {
                self.retry = true;
            }
        }
        Ok(())
    }
}

struct Disk(PathBuf);
impl Disk {
    fn open(path: &Path) -> io::Result<Self> {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_dir() || metadata.uid() != 0 || metadata.permissions().mode() & 0o077 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self(path.join("paused.json")))
    }
    fn load(&self) -> io::Result<Pauses> {
        let data = match fs::read(&self.0) {
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Pauses::default()),
            Err(e) => return Err(e),
        };
        if data.len() > 1024 * 1024 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let value = crate::json::J::parse(&data).map_err(io::Error::other)?;
        let crate::json::J::Array(values) = value else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        let saved = values
            .iter()
            .map(Saved::from_json)
            .collect::<io::Result<Vec<_>>>()?;
        if saved.len() > 64 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Pauses {
            saved,
            retry: false,
        })
    }
}
impl Journal for Disk {
    fn save(&mut self, saved: &[Saved]) -> io::Result<()> {
        use std::io::Write;
        let temporary = self
            .0
            .with_extension(format!("pending-{}", std::process::id()));
        let result = (|| {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)?;
            file.write_all(
                crate::json::J::Array(saved.iter().map(Saved::json).collect())
                    .encode()
                    .as_bytes(),
            )?;
            file.sync_all()?;
            fs::rename(&temporary, &self.0)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }
}

fn command(interface: &str, args: &[&str]) -> Option<String> {
    if interface.is_empty()
        || interface.len() >= 16
        || !interface
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    {
        return None;
    }
    let mut child = Command::new("/usr/bin/wpa_cli")
        .args(["-s", DIRECTORY, "-i", interface])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let mut text = String::new();
                child
                    .stdout
                    .take()?
                    .take(8193)
                    .read_to_string(&mut text)
                    .ok()?;
                return (text.len() <= 8192).then(|| text.trim().to_owned());
            }
            Ok(None) if start.elapsed() < Duration::from_millis(700) => {
                std::thread::sleep(Duration::from_millis(5))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}
struct SystemRadio {
    bus: *mut std::ffi::c_void,
}
impl SystemRadio {
    fn owner(&self) -> Option<String> {
        bus_text(self.bus, "GetNameOwner", "fi.w1.wpa_supplicant1")
    }
    fn observe(&self, interface: &str, network: u32) -> Option<Observation> {
        let index = fs::read_to_string(Path::new("/sys/class/net").join(interface).join("ifindex"))
            .ok()?
            .trim()
            .parse()
            .ok()?;
        let id = network.to_string();
        let ssid = command(interface, &["get_network", &id, "ssid"])?;
        let tag = command(interface, &["get_network", &id, "id_str"])?;
        let bgscan = command(interface, &["get_network", &id, "bgscan"])?;
        // NetworkManager provides an explicit quoted value. If another
        // manager leaves it unset, there is no safely restorable override.
        if !bgscan.starts_with('"') || !bgscan.ends_with('"') || ssid == "FAIL" {
            return None;
        }
        Some(Observation {
            identity: Identity {
                interface: interface.into(),
                index,
                network,
                provider: self.owner()?,
                profile: crate::json::J::Array(vec![ssid.into(), tag.into()]).encode(),
            },
            bgscan,
        })
    }
}
impl Radio for SystemRadio {
    fn connected(&mut self) -> Vec<Observation> {
        let Ok(interfaces) = fs::read_dir("/sys/class/net") else {
            return Vec::new();
        };
        interfaces
            .flatten()
            .filter(|p| p.path().join("wireless").exists())
            .filter_map(|p| {
                let interface = p.file_name().to_string_lossy().into_owned();
                let status = command(&interface, &["status"])?;
                let fields: BTreeMap<_, _> =
                    status.lines().filter_map(|l| l.split_once('=')).collect();
                if fields.get("wpa_state") != Some(&"COMPLETED") {
                    return None;
                }
                self.observe(&interface, fields.get("id")?.parse().ok()?)
            })
            .collect()
    }
    fn current(&mut self, identity: &Identity) -> Current {
        let Some(owner) = self.owner() else {
            return Current::Unavailable;
        };
        if owner != identity.provider
            || !Path::new("/sys/class/net")
                .join(&identity.interface)
                .exists()
            || fs::read_to_string(
                Path::new("/sys/class/net")
                    .join(&identity.interface)
                    .join("ifindex"),
            )
            .ok()
            .and_then(|value| value.trim().parse::<u32>().ok())
                != Some(identity.index)
        {
            return Current::Gone;
        }
        match self.observe(&identity.interface, identity.network) {
            Some(current) if current.identity == *identity => Current::Present(current.bgscan),
            Some(_) => Current::Gone,
            None => {
                // Hot-unplug/reconfiguration may remove a supplicant network
                // while the physical interface still exists. It has nothing
                // left to restore; do not keep retrying the obsolete ID.
                match command(&identity.interface, &["list_networks"]) {
                    Some(networks) if networks.starts_with("network id / ssid /") => {
                        if networks.lines().skip(1).any(|line| {
                            line.split('\t')
                                .next()
                                .and_then(|id| id.parse::<u32>().ok())
                                == Some(identity.network)
                        }) {
                            Current::Unavailable
                        } else {
                            Current::Gone
                        }
                    }
                    _ => Current::Unavailable,
                }
            }
        }
    }
    fn set(&mut self, identity: &Identity, value: &str) -> bool {
        command(
            &identity.interface,
            &[
                "set_network",
                &identity.network.to_string(),
                "bgscan",
                value,
            ],
        )
        .as_deref()
            == Some("OK")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Memory(Vec<Saved>);
    impl Journal for Memory {
        fn save(&mut self, saved: &[Saved]) -> io::Result<()> {
            self.0 = saved.to_vec();
            Ok(())
        }
    }
    #[derive(Default)]
    struct Fake {
        radios: BTreeMap<String, (Identity, String, bool)>,
    }
    impl Fake {
        fn add(&mut self, name: &str, value: &str) {
            self.radios.insert(
                name.into(),
                (
                    Identity {
                        interface: name.into(),
                        index: self.radios.len() as u32 + 1,
                        network: 0,
                        provider: ":1.2".into(),
                        profile: name.into(),
                    },
                    value.into(),
                    true,
                ),
            );
        }
        fn value(&self, name: &str) -> &str {
            &self.radios[name].1
        }
    }
    impl Radio for Fake {
        fn connected(&mut self) -> Vec<Observation> {
            self.radios
                .values()
                .filter(|r| r.2)
                .map(|r| Observation {
                    identity: r.0.clone(),
                    bgscan: r.1.clone(),
                })
                .collect()
        }
        fn current(&mut self, id: &Identity) -> Current {
            self.radios
                .get(&id.interface)
                .filter(|r| r.0 == *id)
                .map_or(Current::Gone, |r| Current::Present(r.1.clone()))
        }
        fn set(&mut self, id: &Identity, value: &str) -> bool {
            let r = self.radios.get_mut(&id.interface).unwrap();
            assert_eq!(r.0, *id);
            r.1 = value.into();
            true
        }
    }
    #[test]
    fn independent_adapters_hotplug_disconnect_and_original_settings() {
        let mut radio = Fake::default();
        radio.add("wlan0", "\"simple:30:-70:86400\"");
        radio.add("wlan1", "\"learn:20:-60:300\"");
        let mut state = Pauses::default();
        let mut journal = Memory::default();
        state.reconcile(true, &mut radio, &mut journal).unwrap();
        assert_eq!(state.saved.len(), 2);
        assert_eq!(radio.value("wlan0"), EMPTY);
        assert_eq!(radio.value("wlan1"), EMPTY);
        radio.add("wlan2", "\"simple:15:-65:120\"");
        radio.radios.get_mut("wlan1").unwrap().2 = false;
        state.reconcile(true, &mut radio, &mut journal).unwrap();
        assert_eq!(radio.value("wlan1"), "\"learn:20:-60:300\"");
        assert_eq!(radio.value("wlan2"), EMPTY);
        state.reconcile(false, &mut radio, &mut journal).unwrap();
        assert!(state.saved.is_empty());
        assert!(journal.0.is_empty());
        assert_eq!(radio.value("wlan0"), "\"simple:30:-70:86400\"");
        assert_eq!(radio.value("wlan2"), "\"simple:15:-65:120\"");
    }
    #[test]
    fn crash_journal_recovers_and_never_overwrites_a_newer_owner_or_admin() {
        let mut radio = Fake::default();
        radio.add("wlan0", "\"old\"");
        radio.add("wlan1", "\"other\"");
        let mut state = Pauses::default();
        let mut journal = Memory::default();
        state.reconcile(true, &mut radio, &mut journal).unwrap();
        radio.radios.get_mut("wlan1").unwrap().1 = "\"admin-update\"".into();
        let mut recovered = Pauses {
            saved: journal.0.clone(),
            ..Pauses::default()
        };
        recovered
            .reconcile(false, &mut radio, &mut journal)
            .unwrap();
        assert_eq!(radio.value("wlan0"), "\"old\"");
        assert_eq!(radio.value("wlan1"), "\"admin-update\"");
        assert!(journal.0.is_empty());
        recovered.reconcile(true, &mut radio, &mut journal).unwrap();
        radio.radios.get_mut("wlan0").unwrap().0.provider = ":1.3".into();
        radio.radios.get_mut("wlan0").unwrap().1 = "\"new-provider\"".into();
        recovered
            .reconcile(false, &mut radio, &mut journal)
            .unwrap();
        assert_eq!(radio.value("wlan0"), "\"new-provider\"");
    }
    #[test]
    fn focus_leases_are_owner_bound_expire_and_release_independently() {
        let start = Instant::now();
        let mut leases = Leases::default();
        leases.update(":1.10".into(), true, start);
        leases.update(":1.11".into(), true, start);
        leases.update(":1.10".into(), false, start);
        assert!(leases.active(start, |_| true));
        assert!(!leases.active(start, |_| false));
        leases.update(":1.12".into(), true, start);
        assert!(!leases.active(start + TTL, |_| true));
    }
    #[test]
    fn no_setting_changes_without_a_durable_original() {
        struct Broken;
        impl Journal for Broken {
            fn save(&mut self, _: &[Saved]) -> io::Result<()> {
                Err(io::ErrorKind::ReadOnlyFilesystem.into())
            }
        }
        let mut radio = Fake::default();
        radio.add("wlan0", "\"original\"");
        assert!(
            Pauses::default()
                .reconcile(true, &mut radio, &mut Broken)
                .is_err()
        );
        assert_eq!(radio.value("wlan0"), "\"original\"");
    }
    #[test]
    fn disk_journal_round_trip_retains_adapter_generation_and_original() {
        let path = std::env::temp_dir().join(format!(
            "fnrdp-scan-journal-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        let mut disk = Disk(path.join("paused.json"));
        let mut radio = Fake::default();
        radio.add("wlan0", "\"simple:30:-70:86400\"");
        let mut state = Pauses::default();
        state.reconcile(true, &mut radio, &mut disk).unwrap();
        let mut loaded = disk.load().unwrap();
        assert_eq!(loaded.saved.len(), 1);
        assert_eq!(loaded.saved[0].identity, state.saved[0].identity);
        assert_eq!(
            fs::metadata(&disk.0).unwrap().permissions().mode() & 0o777,
            0o600
        );
        loaded.reconcile(false, &mut radio, &mut disk).unwrap();
        assert_eq!(radio.value("wlan0"), "\"simple:30:-70:86400\"");
        assert!(disk.load().unwrap().saved.is_empty());
        fs::remove_dir_all(path).unwrap();
    }
}

impl Saved {
    fn json(&self) -> crate::json::J {
        use crate::json::J;
        J::obj([
            ("interface", self.identity.interface.clone().into()),
            ("index", (self.identity.index as usize).into()),
            ("network", (self.identity.network as usize).into()),
            ("provider", self.identity.provider.clone().into()),
            ("profile", self.identity.profile.clone().into()),
            ("original", self.original.clone().into()),
        ])
    }
    fn from_json(value: &crate::json::J) -> io::Result<Self> {
        let interface = value["interface"].str().to_owned();
        let original = value["original"].str().to_owned();
        if interface.is_empty()
            || interface.len() >= 16
            || !interface
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
            || !original.starts_with('"')
            || !original.ends_with('"')
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self {
            identity: Identity {
                interface,
                index: u32::try_from(value["index"].int()).map_err(io::Error::other)?,
                network: u32::try_from(value["network"].int()).map_err(io::Error::other)?,
                provider: value["provider"].str().into(),
                profile: value["profile"].str().into(),
            },
            original,
        })
    }
}

use super::Bus;
use std::ffi::{CStr, CString, c_char, c_int, c_ulong, c_void};
const NAME: &CStr = c"com.flufflinux.FNRDP.Network";
const PATH: &CStr = c"/com/flufflinux/FNRDP/Network";
#[link(name = "dbus-1")]
unsafe extern "C" {
    fn dbus_bus_request_name(
        bus: *mut c_void,
        name: *const c_char,
        flags: u32,
        error: *mut c_void,
    ) -> c_int;
    fn dbus_bus_get_unix_user(bus: *mut c_void, name: *const c_char, error: *mut c_void)
    -> c_ulong;
    fn dbus_bus_add_match(bus: *mut c_void, rule: *const c_char, error: *mut c_void);
    fn dbus_connection_read_write(bus: *mut c_void, timeout: c_int) -> c_int;
    fn dbus_connection_pop_message(bus: *mut c_void) -> *mut c_void;
    fn dbus_message_is_method_call(
        message: *mut c_void,
        interface: *const c_char,
        member: *const c_char,
    ) -> c_int;
    fn dbus_message_is_signal(
        message: *mut c_void,
        interface: *const c_char,
        member: *const c_char,
    ) -> c_int;
    fn dbus_message_get_sender(message: *mut c_void) -> *const c_char;
    fn dbus_message_get_path(message: *mut c_void) -> *const c_char;
    fn dbus_message_get_args(message: *mut c_void, error: *mut c_void, first: c_int, ...) -> c_int;
    fn dbus_message_iter_init(message: *mut c_void, iter: *mut crate::rdp::abi::DbusIter) -> c_int;
    fn dbus_message_iter_get_arg_type(iter: *mut crate::rdp::abi::DbusIter) -> c_int;
    fn dbus_message_iter_next(iter: *mut crate::rdp::abi::DbusIter) -> c_int;
    fn dbus_message_iter_recurse(
        iter: *mut crate::rdp::abi::DbusIter,
        child: *mut crate::rdp::abi::DbusIter,
    );
    fn dbus_message_iter_get_basic(iter: *mut crate::rdp::abi::DbusIter, value: *mut c_void);
    fn dbus_message_new_method_return(message: *mut c_void) -> *mut c_void;
    fn dbus_message_new_error(
        message: *mut c_void,
        name: *const c_char,
        text: *const c_char,
    ) -> *mut c_void;
    fn dbus_connection_send(bus: *mut c_void, message: *mut c_void, serial: *mut u32) -> c_int;
    fn dbus_connection_flush(bus: *mut c_void);
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    fn free(pointer: *mut c_void);
}
fn active_uid(uid: c_ulong) -> bool {
    if uid == 0 {
        return true;
    }
    let Ok(uid) = u32::try_from(uid) else {
        return false;
    };
    unsafe {
        let library = dlopen(c"libsystemd.so.0".as_ptr(), 2);
        if library.is_null() {
            return false;
        }
        let symbol = dlsym(library, c"sd_uid_get_seats".as_ptr());
        let mut seats: *mut *mut c_char = std::ptr::null_mut();
        let count = if symbol.is_null() {
            -1
        } else {
            let function: unsafe extern "C" fn(u32, c_int, *mut *mut *mut c_char) -> c_int =
                std::mem::transmute(symbol);
            function(uid, 1, &mut seats)
        };
        if !seats.is_null() {
            let mut p = seats;
            while !(*p).is_null() {
                free((*p).cast());
                p = p.add(1);
            }
            free(seats.cast());
        }
        dlclose(library);
        count > 0
    }
}
fn bus_text(bus: *mut c_void, member: &str, value: &str) -> Option<String> {
    unsafe {
        let member = CString::new(member).ok()?;
        let value = CString::new(value).ok()?;
        let message = super::dbus_message_new_method_call(
            c"org.freedesktop.DBus".as_ptr(),
            c"/org/freedesktop/DBus".as_ptr(),
            c"org.freedesktop.DBus".as_ptr(),
            member.as_ptr(),
        );
        if message.is_null() {
            return None;
        }
        let p = value.as_ptr();
        let ready = super::dbus_message_append_args(message, b's' as c_int, &p, 0);
        let reply = if ready != 0 {
            super::dbus_connection_send_with_reply_and_block(
                bus,
                message,
                500,
                std::ptr::null_mut(),
            )
        } else {
            std::ptr::null_mut()
        };
        super::dbus_message_unref(message);
        if reply.is_null() {
            return None;
        }
        let mut text: *const c_char = std::ptr::null();
        let ok = super::dbus_message_get_type(reply) == 2
            && dbus_message_get_args(reply, std::ptr::null_mut(), b's' as c_int, &mut text, 0) != 0
            && !text.is_null();
        let result = ok.then(|| CStr::from_ptr(text).to_string_lossy().into_owned());
        super::dbus_message_unref(reply);
        result
    }
}
fn reply(bus: *mut c_void, message: *mut c_void, ok: bool) {
    unsafe {
        let response = if ok {
            dbus_message_new_method_return(message)
        } else {
            dbus_message_new_error(
                message,
                c"org.freedesktop.DBus.Error.AccessDenied".as_ptr(),
                c"An active local desktop session is required".as_ptr(),
            )
        };
        if !response.is_null() {
            dbus_connection_send(bus, response, std::ptr::null_mut());
            super::dbus_message_unref(response);
            // Acknowledge focus before bounded per-adapter work. Otherwise a
            // slow radio could make the client discard a valid owner lease.
            dbus_connection_flush(bus);
        }
    }
}

pub(crate) fn restore() -> Result<(), String> {
    let bus = Bus::open().ok_or("System bus unavailable")?;
    let mut disk = Disk::open(Path::new(DIRECTORY)).map_err(|e| e.to_string())?;
    let mut pauses = disk.load().map_err(|e| e.to_string())?;
    pauses
        .reconcile(false, &mut SystemRadio { bus: bus.0 }, &mut disk)
        .map_err(|e| e.to_string())
}
pub(crate) fn serve() -> Result<(), String> {
    let bus = Bus::open().ok_or("System bus unavailable")?;
    let mut disk = Disk::open(Path::new(DIRECTORY)).map_err(|e| e.to_string())?;
    let mut pauses = disk.load().map_err(|e| e.to_string())?;
    let mut radio = SystemRadio { bus: bus.0 };
    pauses
        .reconcile(false, &mut radio, &mut disk)
        .map_err(|e| e.to_string())?;
    unsafe {
        if dbus_bus_request_name(bus.0, NAME.as_ptr(), 4, std::ptr::null_mut()) != 1 {
            return Err("Network integration already running".into());
        }
        dbus_bus_add_match(bus.0,c"type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged'".as_ptr(),std::ptr::null_mut());
        for rule in [
            c"type='signal',sender='org.freedesktop.NetworkManager',interface='org.freedesktop.NetworkManager.Device',member='StateChanged'",
            c"type='signal',sender='fi.w1.wpa_supplicant1',member='InterfaceAdded'",
            c"type='signal',sender='fi.w1.wpa_supplicant1',member='InterfaceRemoved'",
            c"type='signal',sender='fi.w1.wpa_supplicant1',member='PropertiesChanged'",
        ] {dbus_bus_add_match(bus.0,rule.as_ptr(),std::ptr::null_mut());}
    }
    let mut leases = Leases::default();
    let mut was_active = false;
    let mut last_check = Instant::now();
    let mut idle = Instant::now();
    loop {
        if unsafe { dbus_connection_read_write(bus.0, 250) } == 0 {
            let _ = pauses.reconcile(false, &mut radio, &mut disk);
            return Err("System bus disconnected".into());
        }
        let mut changed = false;
        for _ in 0..64 {
            let message = unsafe { dbus_connection_pop_message(bus.0) };
            if message.is_null() {
                break;
            }
            unsafe {
                let path = dbus_message_get_path(message);
                if !path.is_null()
                    && CStr::from_ptr(path) == PATH
                    && dbus_message_is_method_call(
                        message,
                        NAME.as_ptr(),
                        c"SetRemoteDesktopFocused".as_ptr(),
                    ) != 0
                {
                    let sender = dbus_message_get_sender(message);
                    let mut focused = 0i32;
                    let valid = !sender.is_null()
                        && dbus_message_get_args(
                            message,
                            std::ptr::null_mut(),
                            b'b' as c_int,
                            &mut focused,
                            0,
                        ) != 0;
                    let allowed = valid
                        && (focused == 0
                            || active_uid(dbus_bus_get_unix_user(
                                bus.0,
                                sender,
                                std::ptr::null_mut(),
                            )));
                    if allowed {
                        leases.update(
                            CStr::from_ptr(sender).to_string_lossy().into_owned(),
                            focused != 0,
                            Instant::now(),
                        );
                    }
                    reply(bus.0, message, allowed);
                } else if !dbus_message_get_sender(message).is_null()
                    && CStr::from_ptr(dbus_message_get_sender(message)) == c"org.freedesktop.DBus"
                    && dbus_message_is_signal(
                        message,
                        c"org.freedesktop.DBus".as_ptr(),
                        c"NameOwnerChanged".as_ptr(),
                    ) != 0
                {
                    let mut name: *const c_char = std::ptr::null();
                    let mut old: *const c_char = std::ptr::null();
                    let mut new: *const c_char = std::ptr::null();
                    if dbus_message_get_args(
                        message,
                        std::ptr::null_mut(),
                        b's' as c_int,
                        &mut name,
                        b's' as c_int,
                        &mut old,
                        b's' as c_int,
                        &mut new,
                        0,
                    ) != 0
                        && !name.is_null()
                        && !new.is_null()
                    {
                        let name = CStr::from_ptr(name).to_string_lossy();
                        if name == "fi.w1.wpa_supplicant1"
                            || name == "org.freedesktop.NetworkManager"
                        {
                            changed = true;
                        }
                        if *new == 0 {
                            leases.update(name.into_owned(), false, Instant::now());
                        }
                    }
                } else if dbus_message_is_signal(
                    message,
                    c"org.freedesktop.NetworkManager.Device".as_ptr(),
                    c"StateChanged".as_ptr(),
                ) != 0
                    || dbus_message_is_signal(
                        message,
                        c"fi.w1.wpa_supplicant1".as_ptr(),
                        c"InterfaceAdded".as_ptr(),
                    ) != 0
                    || dbus_message_is_signal(
                        message,
                        c"fi.w1.wpa_supplicant1".as_ptr(),
                        c"InterfaceRemoved".as_ptr(),
                    ) != 0
                    || relevant_property(message)
                {
                    changed = true;
                }
                super::dbus_message_unref(message);
            }
        }
        let active = leases.active(Instant::now(), |_| true);
        if changed
            || active != was_active
            || (pauses.retry && last_check.elapsed() >= Duration::from_secs(1))
        {
            if let Err(error) = pauses.reconcile(active, &mut radio, &mut disk) {
                leases.0.clear();
                let _ = pauses.reconcile(false, &mut radio, &mut disk);
                eprintln!("Temporary Wi-Fi scan policy unavailable: {error}");
            }
            was_active = active;
            last_check = Instant::now();
        }
        if active || !pauses.saved.is_empty() {
            idle = Instant::now();
        }
        if idle.elapsed() > Duration::from_secs(60)
            && leases.0.is_empty()
            && pauses.saved.is_empty()
        {
            return Ok(());
        }
    }
}

unsafe fn relevant_property(message: *mut c_void) -> bool {
    unsafe {
        if dbus_message_is_signal(
            message,
            c"fi.w1.wpa_supplicant1.Interface".as_ptr(),
            c"PropertiesChanged".as_ptr(),
        ) == 0
            && dbus_message_is_signal(
                message,
                c"fi.w1.wpa_supplicant1.Network".as_ptr(),
                c"PropertiesChanged".as_ptr(),
            ) == 0
            && dbus_message_is_signal(
                message,
                c"org.freedesktop.DBus.Properties".as_ptr(),
                c"PropertiesChanged".as_ptr(),
            ) == 0
        {
            return false;
        }
        let mut root: crate::rdp::abi::DbusIter = std::mem::zeroed();
        if dbus_message_iter_init(message, &mut root) == 0 {
            return false;
        }
        if dbus_message_iter_get_arg_type(&mut root) == b's' as c_int {
            dbus_message_iter_next(&mut root);
        }
        if dbus_message_iter_get_arg_type(&mut root) != b'a' as c_int {
            return false;
        }
        let mut entries = std::mem::zeroed();
        dbus_message_iter_recurse(&mut root, &mut entries);
        while dbus_message_iter_get_arg_type(&mut entries) == b'e' as c_int {
            let mut entry = std::mem::zeroed();
            dbus_message_iter_recurse(&mut entries, &mut entry);
            if dbus_message_iter_get_arg_type(&mut entry) == b's' as c_int {
                let mut name: *const c_char = std::ptr::null();
                dbus_message_iter_get_basic(&mut entry, (&mut name as *mut *const c_char).cast());
                if !name.is_null()
                    && [
                        b"State".as_slice(),
                        b"CurrentNetwork",
                        b"Properties",
                        b"bgscan",
                    ]
                    .contains(&CStr::from_ptr(name).to_bytes())
                {
                    return true;
                }
            }
            if dbus_message_iter_next(&mut entries) == 0 {
                break;
            }
        }
        false
    }
}
