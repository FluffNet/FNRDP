//! Desktop startup uses PAM, logind and systemd, never a display-manager
//! autologin setting. The compositor is started locked before it can own a VT.
use super::{auth, guard};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    fs,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
static STOP_DESKTOP: AtomicBool = AtomicBool::new(false);
static START_DESKTOP: AtomicBool = AtomicBool::new(false);
const DESKTOP_STARTUP_TIMEOUT: Duration = Duration::from_secs(40);
#[repr(C)]
struct MonotonicTime { seconds: std::ffi::c_long, nanoseconds: std::ffi::c_long }
extern "C" fn stop_desktop(_: i32) {
    STOP_DESKTOP.store(true, Ordering::Relaxed);
}
unsafe extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
    fn clock_gettime(clock: i32, time: *mut MonotonicTime) -> i32;
}
extern "C" fn start_desktop(_: i32) {
    START_DESKTOP.store(true, Ordering::Relaxed);
}

fn output(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
fn active_session() -> String {
    output(
        "/usr/bin/loginctl",
        &["show-seat", "seat0", "--value", "-p", "ActiveSession"],
    )
    .unwrap_or_default()
}
fn greeter_account<'a>(rows: &'a str, active: &str) -> Option<&'a str> {
    rows.lines().find_map(|line| {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        (fields.len() >= 7
            && fields[0] == active
            && fields[3] == "seat0"
            && fields[5] == "greeter"
            && auth::valid_user(fields[2]))
        .then(|| fields[2])
    })
}
const LOGIN_TARGET: &str = "plasma-login-wayland.target";
fn login_screen_unit(operation: &str) -> Result<(), String> {
    let rows = output(
        "/usr/bin/loginctl",
        &["list-sessions", "--no-legend", "--no-pager"],
    )?;
    let active = active_session();
    let user = greeter_account(&rows, &active).ok_or("The physical greeter is not active")?;
    output(
        "/usr/bin/timeout",
        &[
            "--signal=KILL",
            "15",
            "/usr/bin/systemctl",
            "--user",
            &format!("--machine={user}@.host"),
            operation,
            LOGIN_TARGET,
        ],
    )
    .map(|_| ())
    .map_err(|error| {
        if error.is_empty() {
            format!("The physical login screen could not {operation} within fifteen seconds")
        } else {
            error
        }
    })
}
fn wait_for_login_screen() -> Result<(), String> {
    // A boot-time reconnect can arrive before the greeter compositor opens
    // DRM. Switching VT then makes its first device open fail permanently.
    // Wait for its public systemd session target, not a fixed startup delay.
    let started = Instant::now();
    loop {
        let active = active_session();
        if output(
            "/usr/bin/loginctl",
            &["show-session", &active, "--value", "-p", "Class"],
        )
        .is_ok_and(|class| class == "user")
            || login_screen_unit("is-active").is_ok()
        {
            return Ok(());
        }
        if started.elapsed() >= Duration::from_secs(8) {
            return Err("The physical login screen is still starting".into());
        }
        thread::sleep(Duration::from_millis(100));
    }
}
fn restore_login_screen() -> Result<(), String> {
    if output("/usr/bin/systemctl", &["is-active", "plasmalogin"]).is_ok_and(|s| s == "active") {
        let rows = output(
            "/usr/bin/loginctl",
            &["list-sessions", "--no-legend", "--no-pager"],
        )?;
        if greeter_account(&rows, &active_session()).is_some() {
            // Restarting only a crashed greeter leaves its wallpaper stopped:
            // both belong to this target. Starting it is idempotent and never
            // affects an authenticated physical user's session.
            login_screen_unit("start")?;
        }
    }
    Ok(())
}
pub struct GreeterPause {
    greeter: String,
    desktop: String,
    uid: u32,
    completed: bool,
}
impl GreeterPause {
    pub fn complete(&mut self) {
        self.completed = true;
    }
}
impl Drop for GreeterPause {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        // Also unwind an interrupted startup before the ready request arrives.
        // Never displace a different physical session or show an unlocked one.
        if active_session() == self.desktop && lock(self.uid).is_ok() {
            let _ = output("/usr/bin/loginctl", &["activate", &self.greeter]);
        }
        if let Err(error) = restore_login_screen() {
            eprintln!("Login screen recovery: {error}");
        }
    }
}
pub fn console_may_takeover(uid: u32) -> bool {
    let active = active_session();
    guard::sessions(uid).contains(&active)
        || output(
            "/usr/bin/loginctl",
            &["show-session", &active, "--value", "-p", "Class"],
        )
        .is_ok_and(|s| s == "greeter")
}
pub fn is_remote_created(id: &str) -> bool {
    if output(
        "/usr/bin/loginctl",
        &["show-session", id, "--value", "-p", "Service"],
    )
    .is_ok_and(|s| s == "fnrdp-host-session")
    {
        return true;
    }
    let Ok(user) = output(
        "/usr/bin/loginctl",
        &["show-session", id, "--value", "-p", "Name"],
    ) else {
        return false;
    };
    if !auth::valid_user(&user) {
        return false;
    }
    let leader = output(
        "/usr/bin/loginctl",
        &["show-session", id, "--value", "-p", "Leader"],
    );
    let main = output(
        "/usr/bin/systemctl",
        &[
            "show",
            &format!("fnrdp-desktop@{user}"),
            "--value",
            "-p",
            "MainPID",
        ],
    );
    matches!((leader, main), (Ok(a), Ok(b)) if a != "0" && a == b)
}
pub fn lock_current_desktop() -> Result<(), String> {
    // This path runs as the desktop account in ExecStopPost, also after a host
    // crash. It needs no privileged helper and retains the service sandbox.
    output(
        "/usr/bin/busctl",
        &[
            "--user",
            "--timeout=3",
            "call",
            "org.freedesktop.ScreenSaver",
            "/ScreenSaver",
            "org.freedesktop.ScreenSaver",
            "Lock",
        ],
    )?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        if output(
            "/usr/bin/busctl",
            &[
                "--user",
                "--timeout=1",
                "call",
                "org.freedesktop.ScreenSaver",
                "/ScreenSaver",
                "org.freedesktop.ScreenSaver",
                "GetActive",
            ],
        )
        .is_ok_and(|s| s == "b true")
        {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("The desktop did not confirm locking during host shutdown".into())
}
fn checked_desktop_exists(uid: u32) -> Result<bool, String> {
    user_bus(
        uid,
        &[
            "call",
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            "s",
            "org.kde.KWin",
        ],
    )
    .and_then(|reply| match reply.as_str() {
        "b true" => Ok(true),
        "b false" => Ok(false),
        _ => Err("Invalid KWin discovery reply".into()),
    })
}
fn desktop_exists(uid: u32) -> bool {
    checked_desktop_exists(uid).unwrap_or(false)
}
pub fn resumable(uid: u32) -> bool {
    desktop_exists(uid) && !guard::sessions(uid).is_empty()
}
fn graphical_desktop(properties: &str) -> bool {
    let value = |key| properties.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name == key).then_some(value)
    });
    value("Type") == Some("wayland") && value("Class") == Some("user")
        && value("Seat") == Some("seat0") && value("Remote") == Some("no")
        && matches!(value("State"), Some("active" | "online"))
}
pub(super) fn is_graphical_desktop(id: &str) -> bool {
    output("/usr/bin/loginctl", &[
        "show-session", id, "-p", "Type", "-p", "Class", "-p", "Seat", "-p", "Remote", "-p", "State",
    ]).is_ok_and(|properties| graphical_desktop(&properties))
}
pub(super) fn user_bus(uid: u32, args: &[&str]) -> Result<String, String> {
    let user = output("/usr/bin/id", &["-nu", &uid.to_string()])?;
    let machine = format!("--machine={user}@.host");
    let mut argv = vec!["--user", "--timeout=2", &machine];
    argv.extend_from_slice(args);
    output("/usr/bin/busctl", &argv)
}
fn desktop_call(uid: u32, method: &str) -> Result<String, String> {
    user_bus(
        uid,
        &[
            "call",
            "org.freedesktop.ScreenSaver",
            "/ScreenSaver",
            "org.freedesktop.ScreenSaver",
            method,
        ],
    )
}
fn compositor_locked(uid: u32) -> bool {
    desktop_call(uid, "GetActive").is_ok_and(|s| s == "b true")
}
pub fn lock(uid: u32) -> Result<(), String> {
    let ids = guard::sessions(uid);
    if ids.is_empty() {
        return Err("The desktop has no registered login session".into());
    }
    guard::session_command("lock-session", uid);
    desktop_call(uid, "Lock")?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        if compositor_locked(uid) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err("The compositor did not confirm that the desktop is locked".into())
}
pub fn owns_physical_console(uid: u32) -> bool {
    guard::sessions(uid).contains(&active_session())
}
fn free_vt(rows: &str) -> Result<u32, String> {
    (8..=63)
        .find(|vt| {
            !rows
                .split_whitespace()
                .any(|word| word == format!("tty{vt}"))
        })
        .ok_or_else(|| "No unused virtual terminal is available".into())
}
fn logout_owns_console(rows: &str, user: &str, vt: u32, active_vt: &str) -> bool {
    if !(8..=63).contains(&vt) || active_vt.trim() != format!("tty{vt}") {
        return false;
    }
    let rows = rows
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .filter(|fields| fields.len() >= 7 && fields[3] == "seat0")
        .collect::<Vec<_>>();
    // Never switch away from another account that has since acquired this VT.
    if rows
        .iter()
        .any(|fields| fields[6] == format!("tty{vt}") && (fields[2] != user || fields[5] != "user"))
    {
        return false;
    }
    true
}
pub fn desktop_ended(user: &str, vt: u32) -> Result<(), String> {
    if auth::uid() != 0 || !auth::valid_user(user) {
        return Err("Desktop exit cleanup requires its privileged system service".into());
    }
    let active_vt = fs::read_to_string("/sys/class/tty/tty0/active").map_err(|e| e.to_string())?;
    let rows = output(
        "/usr/bin/loginctl",
        &["list-sessions", "--no-legend", "--no-pager"],
    )?;
    if !logout_owns_console(&rows, user, vt, &active_vt) {
        return Ok(());
    }
    let greeter = rows.lines().find_map(|line| {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        (fields.len() >= 7 && fields[3] == "seat0" && fields[5] == "greeter").then(|| fields[0])
    });
    if let Some(id) = greeter {
        output("/usr/bin/loginctl", &["activate", id])?;
    } else {
        // The display manager may have stopped its greeter after takeover.
        // Ask it to create one instead of leaving an unowned VT on screen.
        output(
            "/usr/bin/busctl",
            &[
                "--timeout=5",
                "call",
                "org.freedesktop.DisplayManager",
                "/org/freedesktop/DisplayManager/Seat0",
                "org.freedesktop.DisplayManager.Seat",
                "SwitchToGreeter",
            ],
        )?;
    }
    restore_login_screen()?;
    eprintln!("Returned the physical console to the login screen after {user} exited tty{vt}");
    Ok(())
}
pub fn prepare(user: &str, uid: u32) -> Result<Option<GreeterPause>, String> {
    let discovery_started = Instant::now();
    loop {
        let discovered = checked_desktop_exists(uid).and_then(|compositor| {
            guard::checked_sessions(uid).and_then(|sessions| match (compositor, sessions.is_empty()) {
                (true, false) => Ok(Some(sessions)),
                (false, true) => Ok(None),
                _ => Err("Desktop discovery is inconsistent".into()),
            })
        });
        match discovered {
            Ok(Some(sessions)) => {
                eprintln!("Desktop event=reuse account={user} uid={uid} registered_sessions={sessions:?}");
                return lock(uid).map(|()| None);
            }
            Ok(None) => {
                eprintln!("Desktop event=creation-selected account={user} uid={uid} discovery=absent");
                break;
            }
            Err(error) => {
                if discovery_started.elapsed() >= Duration::from_secs(5) {
                    eprintln!("Desktop event=discovery-refused account={user} uid={uid} reason={error:?}");
                    return Err(format!("Desktop discovery failed; refusing fresh startup: {error}"));
                }
                eprintln!("Desktop event=discovery-retry account={user} uid={uid} reason={error:?}");
                thread::sleep(Duration::from_millis(200));
            }
        }
    }
    let unit = format!("fnrdp-desktop@{user}.service");
    if output("/usr/bin/systemctl", &["is-active", &unit]).is_ok_and(|s| s == "active") {
        let launched = output("/usr/bin/systemctl", &[
            "show", &unit, "--value", "-p", "ActiveEnterTimestampMonotonic",
        ]).ok().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        // show loads an inactive target without starting it. Inactive target
        // timestamps may have disappeared when systemd garbage-collected it.
        let phase = output("/usr/bin/timeout", &[
            "5", "/usr/bin/systemctl", "--user", &format!("--machine={user}@.host"),
            "show", "graphical-session.target", "--value", "-p", "ActiveState",
        ]).unwrap_or_default();
        let age = monotonic_usec().and_then(|now| now.checked_sub(launched))
            .filter(|_| launched != 0).map(Duration::from_micros);
        if !retired_desktop(checked_desktop_exists(uid)?, &phase, age) {
            return Err("The remote desktop session is still starting or shutting down".into());
        }
        eprintln!("Retiring the launcher of an ended remote desktop for {user}");
        // Plasma can retain its shutdown D-Bus helper after a rejected reboot.
        // It otherwise ignores all subsequent logout/reboot requests. Stop only
        // that user's obsolete helper, after the graphical session has ended.
        output("/usr/bin/timeout", &[
            "5", "/usr/bin/systemctl", "--user", &format!("--machine={user}@.host"),
            "stop", "dbus-*-org.kde.Shutdown@*.service",
        ])?;
        output("/usr/bin/systemctl", &["stop", "--no-block", &unit])?;
        let closing = Instant::now();
        while output("/usr/bin/systemctl", &["show", &unit, "--value", "-p", "ActiveState"])
            .is_ok_and(|s| s == "active" || s == "deactivating")
        {
            if closing.elapsed() >= Duration::from_secs(5) {
                return Err("The previous remote desktop is still closing; try connecting again shortly".into());
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    let previous = active_session();
    let return_path = format!("/run/fnrdp-host-auth-{user}/return-session");
    // Keep an already signed-in different user on the physical console after
    // the brief locked startup needed to initialize KWin's DRM backend.
    if !previous.is_empty() && !console_may_takeover(uid) {
        fs::write(&return_path, previous.as_bytes()).map_err(|e| e.to_string())?;
    } else {
        let _ = fs::remove_file(&return_path);
    }
    let pam = if output("/usr/bin/systemctl", &["is-active", "plasmalogin"])
        .is_ok_and(|s| s == "active")
    {
        "plasmalogin"
    } else if output("/usr/bin/systemctl", &["is-active", "sddm"]).is_ok_and(|s| s == "active") {
        "sddm"
    } else {
        "fnrdp-host-session"
    };
    if pam == "plasmalogin" {
        wait_for_login_screen()?;
    }
    let rows = output(
        "/usr/bin/loginctl",
        &["list-sessions", "--no-legend", "--no-pager"],
    )?;
    let vt = free_vt(&rows)?;
    output(
        "/usr/bin/systemd-run",
        &[
            "--quiet",
            "--collect",
            "--service-type=notify",
            "--property=TimeoutStartSec=15",
            &format!("--unit={unit}"),
            &format!("--property=User={user}"),
            &format!("--property=PAMName={pam}"),
            &format!("--property=TTYPath=/dev/tty{vt}"),
            // A reused RDP-created desktop is not a display-manager child.
            // Handle logout/crash even if its unprivileged launcher was killed.
            &format!("--property=ExecStopPost=+/usr/bin/fnrdp-host --desktop-ended {user} {vt}"),
            "--property=StandardInput=tty",
            "--property=StandardOutput=journal",
            "--property=StandardError=journal",
            "--property=KillMode=mixed",
            "--property=TimeoutStopSec=20",
            "--setenv=XDG_SESSION_TYPE=wayland",
            "--setenv=XDG_SESSION_CLASS=user",
            "--setenv=XDG_SESSION_DESKTOP=KDE",
            "--setenv=XDG_CURRENT_DESKTOP=KDE",
            "--setenv=DESKTOP_SESSION=plasma",
            "--setenv=XDG_SEAT=seat0",
            &format!("--setenv=XDG_VTNR={vt}"),
            "/usr/bin/fnrdp-host",
            "--desktop-session",
        ],
    )?;
    let id = guard::sessions(uid)
        .into_iter()
        .find(|id| is_remote_created(id))
        .ok_or("The new desktop has no PAM login session")?;
    let mut pause = None;
    if pam == "plasmalogin" {
        let active = active_session();
        let rows = output(
            "/usr/bin/loginctl",
            &["list-sessions", "--no-legend", "--no-pager"],
        )?;
        if greeter_account(&rows, &active).is_some() {
            pause = Some(GreeterPause {
                greeter: active,
                desktop: id.clone(),
                uid,
                completed: false,
            });
            // Qt's greeter ListView can crash during the last-screen removal.
            // Retire its UI while its output still exists, keeping its KWin
            // compositor alive. Recreate the complete UI after returning the
            // console, rather than constructing it on a placeholder screen.
            login_screen_unit("stop")?;
        }
    }
    // KWin must first open DRM on an active VT. The launcher waits with the
    // locked-start override installed, so its first visible frame is locked.
    output("/usr/bin/loginctl", &["activate", &id])?;
    output(
        "/usr/bin/systemctl",
        &["kill", "--kill-whom=main", "--signal=USR2", &unit],
    )?;
    let started = Instant::now();
    while started.elapsed() < DESKTOP_STARTUP_TIMEOUT {
        if desktop_exists(uid) && compositor_locked(uid) {
            eprintln!("Started a locked desktop for {user} on tty{vt}");
            return Ok(pause);
        }
        if output("/usr/bin/systemctl", &["is-active", &unit])
            .is_ok_and(|s| s == "failed" || s == "inactive")
        {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    // Never unlock or activate an unconfirmed startup. Stop only our new unit.
    let _ = output("/usr/bin/systemctl", &["stop", &unit]);
    Err("The new desktop did not become ready in locked mode".into())
}
fn monotonic_usec() -> Option<u64> {
    let mut time = MonotonicTime { seconds: 0, nanoseconds: 0 };
    if unsafe { clock_gettime(1, &mut time) } != 0 { return None; } // CLOCK_MONOTONIC
    u64::try_from(time.seconds).ok()?.checked_mul(1_000_000)?
        .checked_add(u64::try_from(time.nanoseconds).ok()? / 1_000)
}
fn retired_desktop(compositor: bool, phase: &str, age: Option<Duration>) -> bool {
    !compositor && phase == "inactive" && age.is_some_and(|age| age >= DESKTOP_STARTUP_TIMEOUT)
}
pub fn remote_ready(uid: u32) -> Result<(), String> {
    // The host has already disabled every physical output. A greeter (or
    // another user's session) must own the console before this user is unlocked.
    let ids = guard::sessions(uid);
    if ids.is_empty() {
        return Err("No desktop login session".into());
    }
    if ids.contains(&active_session()) {
        let user = output("/usr/bin/id", &["-nu", &uid.to_string()])?;
        let return_path = format!("/run/fnrdp-host-auth-{user}/return-session");
        let returned = fs::read_to_string(&return_path)
            .ok()
            .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))
            .is_some_and(|id| output("/usr/bin/loginctl", &["activate", &id]).is_ok());
        let _ = fs::remove_file(return_path);
        if !returned {
            // Plasma Login can retain a different VT after reusing one of our
            // desktops. Prefer the existing logind greeter over its cached VT.
            let rows = output(
                "/usr/bin/loginctl",
                &["list-sessions", "--no-legend", "--no-pager"],
            )?;
            let greeter = rows.lines().find_map(|line| {
                let fields = line.split_whitespace().collect::<Vec<_>>();
                (fields.len() >= 7 && fields[3] == "seat0" && fields[5] == "greeter")
                    .then(|| fields[0])
            });
            if let Some(id) = greeter {
                output("/usr/bin/loginctl", &["activate", id])?;
            } else {
                output(
                    "/usr/bin/busctl",
                    &[
                        "call",
                        "org.freedesktop.DisplayManager",
                        "/org/freedesktop/DisplayManager/Seat0",
                        "org.freedesktop.DisplayManager.Seat",
                        "SwitchToGreeter",
                    ],
                )?;
            }
        }
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(8) {
        let active = active_session();
        if !active.is_empty() && !ids.contains(&active) {
            restore_login_screen()?;
            guard::session_command("unlock-session", uid);
            eprintln!(
                "Physical console remains protected by session {active}; remote desktop unlocked"
            );
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err("Cannot unlock remotely while the desktop owns the physical console".into())
}
pub fn restore_local_layout(user: &str) -> Result<(), String> {
    output(
        "/usr/bin/timeout",
        &[
            "12",
            "/usr/bin/systemd-run",
            "--user",
            &format!("--machine={user}@.host"),
            "--quiet",
            "--collect",
            "--wait",
            "--service-type=exec",
            "--property=RuntimeMaxSec=8s",
            "--property=TimeoutStopSec=2s",
            &format!("--setenv=FNRDP_HOST_RUNTIME=/run/fnrdp-host-{user}"),
            &format!("--setenv=FNRDP_HOST_STATE=/var/lib/fnrdp-host-{user}"),
            "/usr/bin/fnrdp-host",
            "--restore-local-desktop",
        ],
    )
    .map(|_| ())
}
pub fn restore_local_desktop() -> Result<(), String> {
    let uid = auth::uid();
    if uid < 1000 {
        return Err("Run desktop recovery as the desktop account".into());
    }
    let active = active_session();
    let primary = output(
        "/usr/bin/loginctl",
        &["show-user", &uid.to_string(), "--value", "-p", "Display"],
    )
    .unwrap_or_default();
    let user = output("/usr/bin/id", &["-nu", &uid.to_string()])?;
    if active == primary
        && guard::sessions(uid).contains(&active)
        && is_graphical_desktop(&active)
        && !Path::new(&format!("/run/fnrdp-host-{user}/active")).exists()
    {
        if let Err(error) = super::desktop_environment::restore(uid, &active) {
            eprintln!("Application activation recovery: {error}");
        }
    }
    // Preserve the existing output restoration even when activation recovery
    // is ineligible or unavailable. Layout restoration has its own seat guard.
    super::layout::restore()
}
pub fn recover_local_audio(user: &str) -> Result<(), String> {
    // Do not wait for a media check on the authentication path. The user helper
    // verifies physical ownership before probing or restarting any user unit.
    output("/usr/bin/timeout", &[
        "3", "/usr/bin/systemd-run", "--user", &format!("--machine={user}@.host"),
        "--quiet", "--collect", "--unit=fnrdp-local-audio-recovery",
        "--property=RuntimeMaxSec=40s", "--property=TimeoutStopSec=2s",
        &format!("--setenv=FNRDP_HOST_RUNTIME=/run/fnrdp-host-{user}"),
        &format!("--setenv=FNRDP_HOST_STATE=/var/lib/fnrdp-host-{user}"),
        "/usr/bin/fnrdp-host", "--recover-local-audio",
    ]).map(|_| ())
}
// Plasma needs Flatpak exports in its environment before starting its services.
fn flatpak_data_dirs() -> Option<std::ffi::OsString> {
    let output = Command::new("flatpak").arg("--installations").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let installations = String::from_utf8(output.stdout).ok()?;
    let user_data = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/share"))
        });
    let inherited = std::env::var_os("XDG_DATA_DIRS")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut dirs = Vec::new();
    for path in user_data
        .into_iter()
        .map(|path| path.join("flatpak"))
        .chain(installations.lines().map(std::path::PathBuf::from))
        .filter(|path| path.is_absolute())
        .map(|path| path.join("exports/share"))
        .chain(std::env::split_paths(&inherited))
    {
        if !dirs.iter().any(|dir: &std::path::PathBuf| dir.components().eq(path.components())) {
            dirs.push(path);
        }
    }
    std::env::join_paths(dirs).ok()
}

pub fn run_desktop() -> Result<(), String> {
    let uid = auth::uid();
    if uid < 1000 {
        return Err("A regular desktop account is required".into());
    }
    let notify = std::env::var("NOTIFY_SOCKET")
        .map_err(|_| "Desktop startup requires its PAM system service")?;
    let runtime = format!("/run/user/{uid}");
    let directory = Path::new(&runtime).join("systemd/user/plasma-kwin_wayland.service.d");
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let override_path = directory.join("zz-fnrdp-locked-login.conf");
    fs::write(
        &override_path,
        "[Service]\nExecStart=\nExecStart=/usr/bin/kwin_wayland_wrapper --xwayland --lockscreen\n",
    )
    .map_err(|e| e.to_string())?;
    let bus = format!("unix:path={runtime}/bus");
    struct LockedStart(std::path::PathBuf, String, String);
    impl Drop for LockedStart {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
            let _ = Command::new("/usr/bin/systemctl")
                .args(["--user", "daemon-reload"])
                .env("XDG_RUNTIME_DIR", &self.1)
                .env("DBUS_SESSION_BUS_ADDRESS", &self.2)
                .status();
        }
    }
    let _locked_start = LockedStart(override_path.clone(), runtime.clone(), bus.clone());
    let reload = || {
        Command::new("/usr/bin/systemctl")
            .args(["--user", "daemon-reload"])
            .env("XDG_RUNTIME_DIR", &runtime)
            .env("DBUS_SESSION_BUS_ADDRESS", &bus)
            .status()
    };
    reload().map_err(|e| e.to_string())?;
    unsafe {
        super::signal(15, stop_desktop);
        super::signal(12, start_desktop);
    }
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixDatagram};
    let address = if let Some(name) = notify.strip_prefix('@') {
        SocketAddr::from_abstract_name(name.as_bytes())
    } else {
        SocketAddr::from_pathname(notify)
    }
    .map_err(|e| e.to_string())?;
    UnixDatagram::unbound()
        .and_then(|s| s.send_to_addr(b"READY=1", &address))
        .map_err(|e| e.to_string())?;
    let barrier = Instant::now();
    while !START_DESKTOP.load(Ordering::Relaxed) {
        if STOP_DESKTOP.load(Ordering::Relaxed) || barrier.elapsed() > Duration::from_secs(15) {
            return Err("The locked desktop startup was cancelled".into());
        }
        thread::sleep(Duration::from_millis(20));
    }
    if let Err(error) = super::plasma::prepare_activity() {
        eprintln!("Plasma activity preparation: {error}");
    }
    // Keep Plasma's normal Qt Quick backend, including Mesa's CPU OpenGL
    // fallback on adapters without a DRM render node. Forcing Qt's raster
    // backend changes desktop rendering and drops shader-based effects.
    let mut plasma = Command::new("/usr/bin/startplasma-wayland");
    let seat = std::env::var("XDG_SESSION_ID").ok()
        .and_then(|session| match super::desktop_environment::seat_environment(&session) {
            Ok(values) => Some(values),
            Err(error) => { eprintln!("Desktop seat environment: {error}"); None }
        }).unwrap_or_default();
    // Plasma components are launched by the existing user manager, not just
    // this child. Publish before startplasma starts those systemd units.
    if let Err(error) = super::desktop_environment::publish(&seat, &runtime, &bus) {
        eprintln!("Desktop seat activation environment: {error}");
    }
    plasma.env_remove("XDG_SEAT_PATH").envs(&seat);
    if let Some(dirs) = flatpak_data_dirs() {
        plasma.env("XDG_DATA_DIRS", dirs);
    }
    let mut child = plasma
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("DBUS_SESSION_BUS_ADDRESS", &bus)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .spawn()
        .map_err(|e| e.to_string())?;
    let result = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if STOP_DESKTOP.swap(false, Ordering::Relaxed) {
            unsafe {
                kill(child.id() as i32, 15);
            }
        }
        thread::sleep(Duration::from_millis(100));
    };
    if result.success() {
        Ok(())
    } else {
        Err("The desktop session ended unsuccessfully".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retained_desktops_include_native_autologin_but_exclude_other_seats_and_ttys() {
        let native = "Type=wayland\nClass=user\nSeat=seat0\nRemote=no\nState=online\nService=plasmalogin-autologin\n";
        assert!(graphical_desktop(native));
        assert!(graphical_desktop(&native.replace("plasmalogin-autologin", "fnrdp-host-session")));
        for (from, to) in [("wayland", "tty"), ("Class=user", "Class=greeter"),
            ("seat0", "seat1"), ("Remote=no", "Remote=yes"), ("online", "closing")] {
            assert!(!graphical_desktop(&native.replace(from, to)));
        }
        assert!(!graphical_desktop(""));
    }
    #[test]
    fn ended_desktop_recovery_never_retires_a_live_or_unconfirmed_startup() {
        let old = Some(DESKTOP_STARTUP_TIMEOUT);
        assert!(retired_desktop(false, "inactive", old));
        assert!(!retired_desktop(true, "inactive", old));
        for phase in ["active", "activating", "deactivating", "", "error"] {
            assert!(!retired_desktop(false, phase, old));
        }
        for age in [None, Some(Duration::ZERO), Some(DESKTOP_STARTUP_TIMEOUT - Duration::from_micros(1))] {
            assert!(!retired_desktop(false, "inactive", age));
        }
        let before = monotonic_usec().unwrap();
        assert!(monotonic_usec().unwrap() >= before);
    }
    #[test]
    fn login_screen_recovery_targets_only_the_active_seat_greeter() {
        let rows = "c1 956 plasmalogin seat0 100 greeter tty1\nc2 957 otherdm seat1 200 greeter tty2\n4 1002 fnrdpqa seat0 300 user tty8\n";
        assert_eq!(greeter_account(rows, "c1"), Some("plasmalogin"));
        assert_eq!(greeter_account(rows, "c2"), None);
        assert_eq!(greeter_account(rows, "4"), None);
        assert_eq!(greeter_account(rows, ""), None);
        assert_eq!(
            greeter_account("c1 956 bad@host seat0 100 greeter tty1", "c1"),
            None
        );
    }
    #[test]
    fn startup_never_reuses_an_occupied_terminal() {
        assert_eq!(
            free_vt("1 1001 sy seat0 200 user tty8\n2 1002 other seat0 201 user tty9"),
            Ok(10)
        );
        assert_eq!(free_vt("1 1001 sy seat0 200 user tty18"), Ok(8));
        assert!(
            free_vt(
                &(8..=63)
                    .map(|v| format!("tty{v}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
            .is_err()
        );
    }
    #[test]
    fn logout_returns_only_the_departed_physical_terminal_to_the_greeter() {
        let rows =
            "c2 956 plasmalogin seat0 2449 greeter tty1\n18 1004 fnrdptls seat0 3003 user tty9\n";
        assert!(logout_owns_console(rows, "sy", 8, "tty8\n"));
        assert!(!logout_owns_console(rows, "sy", 8, "tty1\n"));
        assert!(!logout_owns_console(rows, "sy", 8, "tty9\n"));
        assert!(!logout_owns_console(rows, "sy", 1, "tty1\n"));
        let closing = format!("{rows}19 1001 sy seat0 4000 user tty8\n");
        assert!(logout_owns_console(&closing, "sy", 8, "tty8"));
        let replaced = format!("{rows}20 1005 other seat0 4001 user tty8\n");
        assert!(!logout_owns_console(&replaced, "sy", 8, "tty8"));
        assert!(logout_owns_console("", "sy", 8, "tty8"));
    }
}
