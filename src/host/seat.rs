//! One physical-input owner for all hosted accounts. Events stay on this machine.
//! The kernel relay preserves the ordinary login screen and other local users;
//! only switching to a remotely owned VT triggers that account's takeover.
use super::{auth, guard, session};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::OpenOptionsExt,
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
const SOCKET: &str = "/run/fnrdp-seat/control";
const PREFIX: &str = "FNRDP physical relay ";
static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn stop(_: i32) {
    STOP.store(true, Ordering::Relaxed);
}
unsafe extern "C" {
    fn ioctl(fd: i32, request: usize, value: usize) -> i32;
    fn getsockopt(
        fd: i32,
        level: i32,
        option: i32,
        value: *mut std::ffi::c_void,
        len: *mut u32,
    ) -> i32;
    fn geteuid() -> u32;
}
fn ior(n: usize, size: usize) -> usize {
    (2 << 30) | (size << 16) | (b'E' as usize) << 8 | n
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Event {
    sec: isize,
    usec: isize,
    kind: u16,
    code: u16,
    value: i32,
}
#[repr(C)]
struct Setup {
    id: [u16; 4],
    name: [u8; 80],
    effects: u32,
}
#[repr(C)]
#[derive(Default)]
struct Abs {
    code: u16,
    padding: u16,
    info: [i32; 6],
}
fn bits(file: &File, kind: u16) -> [u8; 128] {
    let mut result = [0; 128];
    unsafe {
        ioctl(
            file.as_raw_fd(),
            ior(0x20 + kind as usize, result.len()),
            result.as_mut_ptr() as usize,
        );
    }
    result
}
fn has(bits: &[u8], code: usize) -> bool {
    bits.get(code / 8)
        .is_some_and(|b| b & (1 << (code % 8)) != 0)
}
struct Relay {
    physical: File,
    virtual_device: File,
    name: String,
    keys: BTreeSet<u16>,
}
impl Relay {
    fn open(path: &std::path::Path) -> Result<Option<Self>, String> {
        let physical = OpenOptions::new()
            .read(true)
            .custom_flags(0x800)
            .open(path)
            .map_err(|e| e.to_string())?;
        let mut name = [0u8; 256];
        if unsafe {
            ioctl(
                physical.as_raw_fd(),
                ior(0x06, name.len()),
                name.as_mut_ptr() as usize,
            )
        } < 0
        {
            return Ok(None);
        }
        let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
        if String::from_utf8_lossy(&name[..end]).starts_with(PREFIX) {
            return Ok(None);
        }
        let events = bits(&physical, 0);
        if ![1, 2, 3, 5].iter().any(|c| has(&events, *c)) {
            return Ok(None);
        }
        let virtual_device = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(0x800)
            .open("/dev/uinput")
            .map_err(|e| format!("Cannot open the system input relay: {e}"))?;
        let relay = Self {
            physical,
            virtual_device,
            name: path.file_name().unwrap().to_string_lossy().into(),
            keys: BTreeSet::new(),
        };
        for (kind, set) in [(1, 101), (2, 102), (3, 103), (4, 104), (5, 109)] {
            if !has(&events, kind) {
                continue;
            }
            relay.set(0x40045564, kind)?;
            let codes = bits(&relay.physical, kind as u16);
            for code in 0..1024 {
                if !has(&codes, code) {
                    continue;
                }
                relay.set(0x40045500 | set, code)?;
                if kind == 3 {
                    let mut abs = Abs {
                        code: code as u16,
                        ..Abs::default()
                    };
                    if unsafe {
                        ioctl(
                            relay.physical.as_raw_fd(),
                            ior(0x40 + code, 24),
                            abs.info.as_mut_ptr() as usize,
                        )
                    } < 0
                    {
                        return Err("Cannot read physical absolute-input limits".into());
                    }
                    relay.set(0x401c5504, (&abs as *const Abs) as usize)?;
                }
            }
        }
        let mut properties = [0u8; 8];
        unsafe {
            ioctl(
                relay.physical.as_raw_fd(),
                ior(0x09, 8),
                properties.as_mut_ptr() as usize,
            );
        }
        for p in 0..32 {
            if has(&properties, p) {
                relay.set(0x4004556e, p)?;
            }
        }
        let mut setup = Setup {
            id: [6, 0x1d6b, 0xfafd, 1],
            name: [0; 80],
            effects: 0,
        };
        let name = format!("{PREFIX}{}", relay.name);
        setup.name[..name.len().min(79)].copy_from_slice(&name.as_bytes()[..name.len().min(79)]);
        relay.set(0x405c5503, (&setup as *const Setup) as usize)?;
        relay.set(0x5501, 0)?;
        if unsafe { ioctl(relay.physical.as_raw_fd(), 0x40044590, 1) } != 0 {
            return Err("Physical input is still owned by another guard".into());
        }
        Ok(Some(relay))
    }
    fn set(&self, request: usize, value: usize) -> Result<(), String> {
        if unsafe { ioctl(self.virtual_device.as_raw_fd(), request, value) } < 0 {
            Err(format!(
                "Input relay setup: {}",
                std::io::Error::last_os_error()
            ))
        } else {
            Ok(())
        }
    }
    fn send(&mut self, mut event: Event) -> Result<(), String> {
        // The kernel supplies a fresh timestamp to the virtual device.
        event.sec = 0;
        event.usec = 0;
        let bytes = unsafe {
            std::slice::from_raw_parts(
                (&event as *const Event).cast::<u8>(),
                std::mem::size_of::<Event>(),
            )
        };
        self.virtual_device
            .write_all(bytes)
            .map_err(|e| e.to_string())?;
        if event.kind == 1 {
            if event.value == 0 {
                self.keys.remove(&event.code);
            } else {
                self.keys.insert(event.code);
            }
        }
        Ok(())
    }
    fn release_keys(&mut self) {
        for code in self.keys.clone() {
            let _ = self.send(Event {
                kind: 1,
                code,
                value: 0,
                ..Event::default()
            });
        }
        let _ = self.send(Event::default());
    }
}
impl Drop for Relay {
    fn drop(&mut self) {
        self.release_keys();
        unsafe {
            ioctl(self.physical.as_raw_fd(), 0x40044590, 0);
            ioctl(self.virtual_device.as_raw_fd(), 0x5502, 0);
        }
    }
}
fn root_peer(stream: &UnixStream) -> bool {
    let mut peer = [0u32; 3];
    let mut size = 12;
    unsafe {
        getsockopt(
            stream.as_raw_fd(),
            1,
            17,
            peer.as_mut_ptr().cast(),
            &mut size,
        ) == 0
            && size == 12
            && peer[1] == 0
    }
}
fn connect(message: &str) -> Result<UnixStream, String> {
    let mut stream =
        UnixStream::connect(SOCKET).map_err(|e| format!("Shared physical-seat service: {e}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(50)))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(message.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut reply = [0];
    stream.read_exact(&mut reply).map_err(|e| e.to_string())?;
    if reply != [1] {
        return Err("Shared physical-seat operation failed".into());
    }
    Ok(stream)
}
pub fn hold() -> Result<UnixStream, String> {
    connect("H\n")
}
pub fn takeover(user: &str) -> Result<(), String> {
    connect(&format!("T {user}\n")).map(|_| ())
}
fn output(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().into())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().into())
    }
}
fn active() -> String {
    output(
        "/usr/bin/loginctl",
        &["show-seat", "seat0", "--value", "-p", "ActiveSession"],
    )
    .unwrap_or_default()
}
fn user_uid(user: &str) -> Result<u32, String> {
    if !auth::valid_user(user) {
        return Err("Invalid physical account".into());
    }
    output("/usr/bin/id", &["-u", user])?
        .parse()
        .ok()
        .filter(|uid| *uid >= 1000)
        .ok_or("Not a regular account".into())
}
fn end_remote(user: &str) -> Result<(), String> {
    let uid = user_uid(user)?;
    super::reconnect::revoke_for_takeover(user)?;
    let path = format!("/run/fnrdp-host-{user}/active");
    if !std::path::Path::new(&path).exists() {
        return Ok(());
    }
    session::lock(uid)?;
    output(
        "/usr/bin/systemctl",
        &[
            "kill",
            "--kill-whom=main",
            "--signal=USR1",
            &format!("fnrdp-host@{user}"),
        ],
    )?;
    let start = Instant::now();
    while std::path::Path::new(&path).exists() && start.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(20));
    }
    if std::path::Path::new(&path).exists() {
        return Err("The matching remote session did not end".into());
    }
    eprintln!("Physical sign-in ended only the RDP session for {user}");
    Ok(())
}
struct Handoff {
    user: String,
    sessions: Vec<String>,
    greeter: String,
    replacement_at: Option<Instant>,
    started: Instant,
}
fn retained_desktop(sessions: Vec<String>, display: &str) -> Vec<String> {
    if sessions.iter().any(|id| id == display) {
        vec![display.to_owned()]
    } else if sessions.len() == 1 {
        sessions
    } else {
        // Multiple launchers can share one per-user compositor. Never choose
        // an arbitrary VT when logind cannot identify its retained display.
        Vec::new()
    }
}
impl Handoff {
    fn new(user: &str) -> Self {
        let sessions = user_uid(user).ok().filter(|uid| session::resumable(*uid))
            .map(guard::sessions).unwrap_or_default().into_iter()
            .filter(|id| session::is_graphical_desktop(id)).collect();
        let display = output("/usr/bin/loginctl", &["show-user", user, "--value", "-p", "Display"])
            .unwrap_or_default();
        Self {
            user: user.into(),
            sessions: retained_desktop(sessions, &display),
            greeter: active(),
            replacement_at: None,
            started: Instant::now(),
        }
    }
    fn duplicate_desktop(&self, id: &str, class: &str, user: &str) -> bool {
        // PAM authenticated this account before this handoff was created. PLM
        // can start another launcher instead of reusing its original compositor,
        // particularly for a live ISO's existing autologin desktop.
        !self.sessions.is_empty() && !self.greeter.is_empty() && !id.is_empty()
            && !self.sessions.iter().any(|session| session == id)
            && class == "user" && user == self.user
    }
    fn observe(&mut self, id: &str, class: &str) -> bool {
        // PAM account processing follows authentication. A replacement greeter
        // is enough evidence of this reuse race even if the desktop activation
        // was shorter than our observation interval. Never activate on the
        // original greeter, an empty query, or another user's desktop.
        if !self.sessions.is_empty()
            && !self.greeter.is_empty()
            && class == "greeter"
            && !id.is_empty()
            && id != self.greeter
        {
            self.replacement_at
                .get_or_insert_with(Instant::now)
                .elapsed()
                >= Duration::from_secs(1)
        } else {
            self.replacement_at = None;
            false
        }
    }
}
fn vt_key(code: u16) -> Option<u16> {
    match code {
        59..=68 => Some(code - 58),
        87 => Some(11),
        88 => Some(12),
        _ => None,
    }
}
fn hosted_vt(vt: u16) -> bool {
    let Ok(rows) = output(
        "/usr/bin/loginctl",
        &["list-sessions", "--no-legend", "--no-pager"],
    ) else {
        return true;
    };
    rows.lines().any(|row| {
        let f = row.split_whitespace().collect::<Vec<_>>();
        f.len() >= 4
            && auth::valid_user(f[2])
            && f.contains(&format!("tty{vt}").as_str())
            && std::path::Path::new(&format!("/run/fnrdp-host-{}/active", f[2])).is_file()
    })
}
fn switch_vt(vt: u16) -> Result<(), String> {
    let rows = output(
        "/usr/bin/loginctl",
        &["list-sessions", "--no-legend", "--no-pager"],
    )?;
    for row in rows.lines() {
        let f = row.split_whitespace().collect::<Vec<_>>();
        if f.len() < 4 || !f.contains(&format!("tty{vt}").as_str()) {
            continue;
        }
        if f[1].parse::<u32>().unwrap_or(0) >= 1000
            && std::path::Path::new(&format!("/run/fnrdp-host-{}/active", f[2])).is_file()
        {
            // A key chord is not authentication. Keep this user's remote
            // desktop running behind the greeter until their PAM sign-in.
            return output(
                "/usr/bin/busctl",
                &[
                    "call",
                    "org.freedesktop.DisplayManager",
                    "/org/freedesktop/DisplayManager/Seat0",
                    "org.freedesktop.DisplayManager.Seat",
                    "SwitchToGreeter",
                ],
            )
            .map(|_| ());
        }
        output("/usr/bin/loginctl", &["activate", f[0]])?;
        if auth::valid_user(f[2]) && f[1].parse::<u32>().unwrap_or(0) >= 1000 {
            let _ = session::restore_local_layout(f[2]);
        }
        return Ok(());
    }
    output(
        "/usr/bin/busctl",
        &[
            "call",
            "org.freedesktop.login1",
            "/org/freedesktop/login1/seat/seat0",
            "org.freedesktop.login1.Seat",
            "SwitchTo",
            "u",
            &vt.to_string(),
        ],
    )
    .map(|_| ())
}
pub fn physical_login() -> Result<(), String> {
    // pam_exec runs this account hook only after the display manager has
    // authenticated. Never use delegated RDP/SSH account checks as takeover.
    if unsafe { geteuid() } != 0
        || std::env::var("PAM_TYPE").as_deref() != Ok("account")
        || !physical_pam(
            &std::env::var("PAM_SERVICE").unwrap_or_default(),
            &std::env::var("PAM_TTY").unwrap_or_default(),
            &std::env::var("PAM_RHOST").unwrap_or_default(),
        )
    {
        return Ok(());
    }
    let user = std::env::var("PAM_USER").map_err(|_| "Missing physical PAM account")?;
    if user_uid(&user).is_err() {
        return Ok(());
    }
    // PID 1 uses the display manager's PAM session policy when starting a
    // remote desktop, so Plasma can later reuse it for physical sign-in.
    // Identify that startup by its kernel cgroup and the system manager's
    // unit, never a caller-controlled environment flag or the seat lease.
    if remote_desktop_startup(&user) {
        eprintln!("Remote desktop PAM startup; physical takeover not requested");
        return Ok(());
    }
    super::reconnect::revoke_for_takeover(&user)?;
    let remote_active = std::path::Path::new(&format!("/run/fnrdp-host-{user}/active")).exists();
    let hosted_desktop = user_uid(&user)
        .map(guard::sessions)
        .unwrap_or_default()
        .iter()
        .any(|id| session::is_remote_created(id));
    let was_remote = std::path::Path::new(&format!("/run/fnrdp-host-{user}/was-remote")).is_file();
    if !remote_active && !hosted_desktop && !was_remote && !super::audio::routes::pending_for(&user) {
        return Ok(());
    }
    if !output(
        "/usr/bin/systemctl",
        &["is-active", &format!("fnrdp-host@{user}.service")],
    )
    .is_ok_and(|s| s == "active")
    {
        return Ok(());
    }
    if !auth::account_allowed(&user) {
        return Ok(());
    }
    takeover(&user)
}
fn remote_desktop_startup(user: &str) -> bool {
    let Ok(groups) = fs::read_to_string("/proc/self/cgroup") else {
        return false;
    };
    let Ok(expected) = output(
        "/usr/bin/systemctl",
        &[
            "show",
            &format!("fnrdp-desktop@{user}.service"),
            "--value",
            "-p",
            "ControlGroup",
        ],
    ) else {
        return false;
    };
    startup_cgroup_matches(&groups, &expected)
}
fn startup_cgroup_matches(groups: &str, expected: &str) -> bool {
    // Template units can live in an automatically generated system slice.
    // Read that exact path from PID 1 rather than assuming a slice spelling.
    expected.starts_with("/system.slice/")
        && !expected.ends_with('/')
        && groups.lines().any(|line| {
            let mut parts = line.splitn(3, ':');
            match (parts.next(), parts.next(), parts.next()) {
                (Some("0"), Some(""), Some(path)) => path == expected,
                (Some(id), Some("name=systemd"), Some(path)) => {
                    id.parse::<u32>().is_ok_and(|id| id > 0) && path == expected
                }
                _ => false,
            }
        })
}
fn physical_pam(service: &str, tty: &str, remote: &str) -> bool {
    if !remote.is_empty() {
        return false;
    }
    match service {
        "plasmalogin" | "sddm" => true,
        // systemd's --machine=user@.host user-bus proxy also uses PAM login.
        // It is not a physical sign-in and must never end an RDP connection.
        "login" => tty
            .strip_prefix("/dev/")
            .unwrap_or(tty)
            .strip_prefix("tty")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())),
        _ => false,
    }
}
const PAM_HOOK: &str = "account required pam_exec.so quiet /usr/bin/fnrdp-host --physical-login # FNRDP physical takeover";
const WALLET_AUTH_HOOK: &str = "auth optional pam_fnrdp_wallet.so # FNRDP physical wallet";
const WALLET_ACCOUNT_HOOK: &str = "account optional pam_fnrdp_wallet.so # FNRDP physical wallet";
const OLD_PAM_HOOK: &str = "account optional pam_exec.so quiet /usr/bin/fnrdp-host --physical-login # FNRDP physical takeover";
fn login_hook_text(original: &str, enabled: bool) -> String {
    let mut text = original
        .lines()
        .filter(|line| ![PAM_HOOK, OLD_PAM_HOOK, WALLET_AUTH_HOOK, WALLET_ACCOUNT_HOOK].contains(line))
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    if enabled {
        for hook in [PAM_HOOK, WALLET_AUTH_HOOK, WALLET_ACCOUNT_HOOK] {
            text.push_str(hook);
            text.push('\n');
        }
    }
    text
}
pub fn sync_login_hook(enabled: bool) -> Result<(), String> {
    if unsafe { geteuid() } != 0 {
        return Err("PAM integration requires administrator authorization".into());
    }
    use std::io::{Seek, SeekFrom};
    unsafe extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(0x20000)
        .open("/etc/pam.d/system-login")
        .map_err(|e| e.to_string())?;
    if unsafe { flock(file.as_raw_fd(), 2) } != 0 {
        return Err("Cannot lock the PAM integration file".into());
    }
    let mut text = String::new();
    file.read_to_string(&mut text).map_err(|e| e.to_string())?;
    let updated = login_hook_text(&text, enabled);
    if updated == text {
        return Ok(());
    }
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    file.write_all(updated.as_bytes())
        .map_err(|e| e.to_string())?;
    file.set_len(updated.len() as u64)
        .map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())
}
fn relay_candidate(name: &str, capabilities: &str) -> bool {
    !name.starts_with(PREFIX)
        && capabilities
            .split_whitespace()
            .last()
            .and_then(|word| u64::from_str_radix(word, 16).ok())
            .is_some_and(|events| events & ((1 << 1) | (1 << 2) | (1 << 3) | (1 << 5)) != 0)
}
fn remote_active_in(directory: &std::path::Path) -> bool {
    // Fail closed: a runtime-directory failure must not release a hosted seat.
    let Ok(entries) = fs::read_dir(directory) else {
        return true;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix("fnrdp-host-"))
            .is_some_and(auth::valid_user)
            && entry.path().join("active").is_file()
    })
}
fn refresh(relays: &mut Vec<Relay>) -> Result<(), String> {
    for entry in fs::read_dir("/dev/input")
        .map_err(|e| e.to_string())?
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("event") || relays.iter().any(|r| r.name == name) {
            continue;
        }
        // Opening and closing an evdev node can wait for a kernel RCU grace
        // period. Do not repeatedly open our own virtual devices (or sound-only
        // devices) on the thread responsible for forwarding physical input.
        let sysfs = std::path::Path::new("/sys/class/input")
            .join(&name)
            .join("device");
        let device_name = fs::read_to_string(sysfs.join("name")).map_err(|e| e.to_string())?;
        let capabilities =
            fs::read_to_string(sysfs.join("capabilities/ev")).map_err(|e| e.to_string())?;
        if !relay_candidate(&device_name, &capabilities) {
            continue;
        }
        if let Some(relay) = Relay::open(&entry.path())? {
            relays.push(relay);
        }
    }
    Ok(())
}
pub fn run() -> Result<(), String> {
    if unsafe { geteuid() } != 0 {
        return Err("Physical-seat service requires root".into());
    }
    let _ = fs::remove_file(SOCKET);
    let listener = UnixListener::bind(SOCKET).map_err(|e| e.to_string())?;
    fs::set_permissions(SOCKET, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let mut relays = Vec::new();
    if remote_active_in(std::path::Path::new("/run")) {
        refresh(&mut relays)?;
    }
    unsafe {
        super::signal(15, stop);
        super::signal(2, stop);
    }
    let mut lease: Option<UnixStream> = None;
    let mut waiting = std::collections::VecDeque::<UnixStream>::new();
    let mut handoff: Option<Handoff> = None;
    let mut held = BTreeSet::new();
    let mut scan = Instant::now();
    let mut activity_at = Instant::now();
    let mut watched = active();
    let mut watched_at = Instant::now();
    eprintln!(
        "Shared physical-seat broker ready with {} local input relays",
        relays.len()
    );
    while !STOP.load(Ordering::Relaxed) {
        if let Some(stream) = &mut lease {
            if !matches!(stream.read(&mut [0]), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
            {
                lease = None;
            }
        }
        if let Ok((mut stream, _)) = listener.accept() {
            if root_peer(&stream) {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                let mut line = Vec::new();
                for _ in 0..40 {
                    let mut b = [0];
                    if stream.read_exact(&mut b).is_err() || b[0] == b'\n' {
                        break;
                    }
                    line.push(b[0]);
                }
                if line == b"H" && waiting.len() < 8 {
                    waiting.push_back(stream);
                } else if let Some(user) = std::str::from_utf8(&line)
                    .ok()
                    .and_then(|s| s.strip_prefix("T "))
                {
                    let result = end_remote(user);
                    if result.is_ok() {
                        let pending = Handoff::new(user);
                        if !pending.sessions.is_empty()
                            || std::path::Path::new(&format!("/run/fnrdp-host-{user}/was-remote")).is_file()
                            || super::audio::routes::pending_for(user) {
                            if let Err(error) = session::recover_local_audio(user) {
                                eprintln!("Physical audio recovery could not start for {user}: {error}");
                            }
                        }
                        handoff = Some(pending);
                    }
                    if let Err(e) = &result {
                        eprintln!("Physical sign-in: {e}");
                    }
                    let _ = stream.write_all(&[u8::from(result.is_ok())]);
                }
            }
        }
        if lease.is_none() {
            if let Some(mut next) = waiting.pop_front() {
                handoff = None;
                // Grab input before acknowledging startup protection. While
                // idle, the physical desktop uses its original devices directly.
                refresh(&mut relays)?;
                for r in &mut relays {
                    r.release_keys();
                }
                if next.write_all(&[1]).is_ok() {
                    next.set_nonblocking(true).map_err(|e| e.to_string())?;
                    lease = Some(next);
                }
            }
        }
        if lease.is_none() && activity_at.elapsed() >= Duration::from_millis(250) {
            activity_at = Instant::now();
            if !relays.is_empty() && !remote_active_in(std::path::Path::new("/run")) {
                relays.clear();
                held.clear();
                eprintln!("No hosted desktop; physical input returned directly to the local seat");
            }
        }
        let mut requested_vt = None;
        for r in &mut relays {
            let mut bytes = [0u8; 768];
            loop {
                match r.physical.read(&mut bytes) {
                    Ok(0) => break,
                    Ok(n) => {
                        for raw in bytes[..n].chunks_exact(std::mem::size_of::<Event>()) {
                            let e =
                                unsafe { std::ptr::read_unaligned(raw.as_ptr().cast::<Event>()) };
                            if e.kind == 1 {
                                if e.value == 0 {
                                    held.remove(&e.code);
                                } else {
                                    held.insert(e.code);
                                }
                                if e.value == 1
                                    && held.iter().any(|c| [29, 97].contains(c))
                                    && held.iter().any(|c| [56, 100].contains(c))
                                {
                                    requested_vt = vt_key(e.code).filter(|vt| hosted_vt(*vt));
                                }
                            }
                            if lease.is_none() && requested_vt.is_none() {
                                r.send(e)?;
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }
        if let Some(vt) = requested_vt {
            handoff = None;
            for r in &mut relays {
                r.release_keys();
            }
            if let Err(e) = switch_vt(vt) {
                eprintln!("Physical VT switch: {e}");
            }
        }
        if handoff
            .as_ref()
            .is_some_and(|h| h.started.elapsed() > Duration::from_secs(8))
        {
            handoff = None;
        }
        if lease.is_none()
            && (!relays.is_empty() || handoff.is_some())
            && watched_at.elapsed() > Duration::from_millis(50)
        {
            watched_at = Instant::now();
            let now = active();
            let class = if handoff.is_some() {
                output(
                    "/usr/bin/loginctl",
                    &["show-session", &now, "--value", "-p", "Class"],
                )
                .unwrap_or_default()
            } else {
                String::new()
            };
            let name = if class == "user" {
                output("/usr/bin/loginctl", &["show-session", &now, "--value", "-p", "Name"])
                    .unwrap_or_default()
            } else { String::new() };
            let same_account = handoff.as_ref().is_some_and(|h| h.duplicate_desktop(&now, &class, &name));
            let duplicate = same_account && session::is_graphical_desktop(&now);
            if class == "user" && !same_account && handoff.as_ref().is_some_and(|h| !h.sessions.contains(&now)) {
                handoff = None;
            }
            let recover = handoff.as_mut().is_some_and(|h| {
                if duplicate {
                    // logind registers the new session before the display
                    // manager's helper finishes its explicit VT switch.
                    h.replacement_at.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(1)
                } else {
                    h.observe(&now, &class)
                }
            });
            if recover {
                if let Some(h) = handoff.take() {
                    if let Some(id) = h.sessions.first() {
                        // Revalidate after authentication; the desktop may
                        // have logged out during greeter startup. Recovery
                        // failure must never terminate the shared seat broker.
                        if user_uid(&h.user).is_ok_and(|uid| session::resumable(uid) && guard::sessions(uid).contains(id))
                            && session::is_graphical_desktop(id)
                            && !std::path::Path::new(&format!("/run/fnrdp-host-{}/active", h.user)).exists()
                        {
                            match output("/usr/bin/loginctl", &["activate", id])
                                .and_then(|_| session::restore_local_layout(&h.user))
                                .and_then(|_| output("/usr/bin/loginctl", &["unlock-session", id]).map(|_| ()))
                            {
                                Ok(()) => eprintln!(
                                    "Restored the authenticated retained desktop after login handoff for {}",
                                    h.user
                                ),
                                Err(error) => {
                                    eprintln!("Physical desktop recovery for {}: {error}", h.user)
                                }
                            }
                        }
                    }
                }
            }
            if now != watched {
                watched = now.clone();
                // Plasma Login recreates its greeter after reusing a desktop.
                // Its new Wayland helper can switch back to the greeter VT after
                // login1 already activated the authenticated desktop. Correct
                // only that authenticated handoff, once, within this PAM transaction.
                if let Ok(user) = output(
                    "/usr/bin/loginctl",
                    &["show-session", &now, "--value", "-p", "Name"],
                ) {
                    if user_uid(&user).is_ok() && !same_account {
                        // A successful PAM sign-in already ended this account's
                        // RDP session. A duplicate launcher must wait until its
                        // retained desktop owns the VT before restoring outputs.
                        let _ = session::restore_local_layout(&user);
                    }
                }
            }
        }
        if !relays.is_empty() && scan.elapsed() > Duration::from_secs(2) {
            refresh(&mut relays)?;
            scan = Instant::now();
        }
        thread::sleep(Duration::from_millis(5));
    }
    // Lock all still-hosted accounts before releasing physical input on stop.
    if let Ok(entries) = fs::read_dir("/run") {
        for entry in entries.flatten() {
            if let Some(user) = entry
                .file_name()
                .to_str()
                .and_then(|s| s.strip_prefix("fnrdp-host-"))
                .filter(|s| auth::valid_user(s))
            {
                if let Ok(uid) = user_uid(user) {
                    if entry.path().join("active").is_file() && !guard::sessions(uid).is_empty() {
                        let _ = session::lock(uid);
                    }
                }
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn device_scan_skips_virtual_relays_and_sound_without_opening_evdev() {
        assert!(!relay_candidate("FNRDP physical relay event10\n", "17\n"));
        assert!(!relay_candidate("PC Speaker\n", "40001\n"));
        assert!(!relay_candidate("Unknown", ""));
        assert!(!relay_candidate("Unknown", "invalid"));
        assert!(relay_candidate("Gaming mouse", "17\n"));
        assert!(relay_candidate("Keyboard", "120013\n"));
        assert!(relay_candidate("Headphone switch", "21\n"));
        assert!(relay_candidate("Extended bitmask", "1 0000000000000017\n"));
    }
    #[test]
    fn input_protection_is_retained_until_the_last_hosted_account_ends() {
        let root = std::env::temp_dir().join(format!("fnrdp-seat-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("fnrdp-host-alice")).unwrap();
        fs::create_dir_all(root.join("fnrdp-host-bob")).unwrap();
        assert!(!remote_active_in(&root));
        fs::write(root.join("fnrdp-host-alice/active"), b"active\n").unwrap();
        fs::write(root.join("fnrdp-host-bob/active"), b"active\n").unwrap();
        assert!(remote_active_in(&root));
        fs::remove_file(root.join("fnrdp-host-alice/active")).unwrap();
        assert!(remote_active_in(&root));
        fs::remove_file(root.join("fnrdp-host-bob/active")).unwrap();
        assert!(!remote_active_in(&root));
        fs::remove_dir_all(&root).unwrap();
        assert!(remote_active_in(&root));
    }
    #[test]
    fn physical_vt_keys_are_exact() {
        assert_eq!(vt_key(59), Some(1));
        assert_eq!(vt_key(66), Some(8));
        assert_eq!(vt_key(87), Some(11));
        assert_eq!(vt_key(88), Some(12));
        assert_eq!(vt_key(30), None);
    }
    #[test]
    fn login_hook_preserves_policy_migrates_and_removes_only_owned_lines() {
        let original =
            "auth include system-auth\naccount include system-auth\nsession include system-auth\n";
        let installed = login_hook_text(original, true);
        assert_eq!(login_hook_text(&installed, true), installed);
        assert_eq!(login_hook_text(&installed, false), original);
        assert_eq!(
            login_hook_text(&format!("{original}{OLD_PAM_HOOK}\n"), true),
            installed
        );
        assert!(installed.contains("account required pam_exec.so"));
    }
    #[test]
    fn user_bus_proxy_and_remote_logins_are_not_physical_takeovers() {
        assert!(!physical_pam("login", "", ""));
        assert!(!physical_pam("login", "/dev/pts/1", ""));
        assert!(!physical_pam("sshd", "/dev/tty8", ""));
        assert!(!physical_pam("login", "/dev/tty8", "remote"));
        assert!(physical_pam("login", "/dev/tty8", ""));
        assert!(physical_pam("plasmalogin", "", ""));
    }
    #[test]
    fn remote_startup_requires_the_exact_system_manager_cgroup() {
        let unit = "/system.slice/system-fnrdp\\x2ddesktop.slice/fnrdp-desktop@alice.service";
        assert!(startup_cgroup_matches(&format!("0::{unit}\n"), unit));
        assert!(startup_cgroup_matches(
            &format!("1:name=systemd:{unit}\n2:memory:/other\n"),
            unit
        ));
        for group in [
            "0::/user.slice/user-1000.slice/session-10.scope\n".to_owned(),
            "0::/system.slice/plasmalogin.service\n".to_owned(),
            format!("0::{}\n", unit.replace("alice", "bob")),
            format!("0::{unit}/child\n"),
            format!("0::{unit}-spoof\n"),
            format!("2:memory:{unit}\n"),
            format!("7::{unit}\n"),
            unit.to_owned(),
        ] {
            assert!(!startup_cgroup_matches(&group, unit), "{group}");
        }
        assert!(!startup_cgroup_matches("0::/\n", ""));
        assert!(!startup_cgroup_matches(
            "0::/user.slice/fake.service\n",
            "/user.slice/fake.service"
        ));
        assert!(!startup_cgroup_matches(
            "0::/system.slice/\n",
            "/system.slice/"
        ));
    }
    #[test]
    fn retained_display_excludes_extra_launchers_and_ambiguous_sessions() {
        assert_eq!(retained_desktop(vec!["1".into(), "17".into()], "1"), ["1"]);
        assert_eq!(retained_desktop(vec!["8".into()], ""), ["8"]);
        assert!(retained_desktop(vec!["1".into(), "17".into()], "").is_empty());
        assert!(retained_desktop(vec!["1".into(), "17".into()], "another").is_empty());
        assert!(retained_desktop(vec![], "1").is_empty());
    }
    #[test]
    fn authenticated_duplicate_login_returns_only_to_that_users_retained_desktop() {
        let mut handoff = Handoff {
            user: "fluff".into(), sessions: vec!["1".into()], greeter: "c1".into(),
            replacement_at: None, started: Instant::now(),
        };
        assert!(handoff.duplicate_desktop("17", "user", "fluff"));
        for (id, class, user) in [("1", "user", "fluff"), ("", "user", "fluff"),
            ("17", "greeter", "fluff"), ("17", "user", "another"), ("17", "user", "")] {
            assert!(!handoff.duplicate_desktop(id, class, user));
        }
        handoff.sessions.clear();
        assert!(!handoff.duplicate_desktop("17", "user", "fluff"));
        handoff.sessions.push("1".into());
        handoff.greeter.clear();
        assert!(!handoff.duplicate_desktop("17", "user", "fluff"));
    }
    #[test]
    fn authenticated_greeter_replacement_recovers_even_when_activation_was_missed() {
        let mut h = Handoff {
            user: "test".into(),
            sessions: vec!["20".into()],
            greeter: "c1".into(),
            replacement_at: None,
            started: Instant::now(),
        };
        assert!(!h.observe("c1", "greeter"));
        assert!(!h.observe("", "greeter"));
        assert!(!h.observe("c2", "greeter"));
        h.replacement_at = Some(Instant::now() - Duration::from_secs(2));
        assert!(h.observe("c2", "greeter"));
        assert!(!h.observe("31", "user"));
        assert!(h.replacement_at.is_none());
        h.sessions.clear();
        h.replacement_at = Some(Instant::now() - Duration::from_secs(2));
        assert!(!h.observe("c2", "greeter"));
    }
}
