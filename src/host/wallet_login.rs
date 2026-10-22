//! Keep KDE's PAM auth/session handoff together in a bounded, single-threaded
//! child. Credentials travel only over an inherited private socket. The broker
//! never keeps a password while serving an established remote desktop.
use super::auth;
use std::{
    ffi::{CStr, CString, c_void},
    io::{Read, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Command, Stdio},
    time::Duration,
};

pub struct Login(crate::crypto::Secret);
impl Login {
    pub fn new(password: &str) -> Self {
        Self(crate::crypto::Secret(password.as_bytes().to_vec()))
    }
    pub fn complete(mut self, user: &str, uid: u32) {
        if let Err(error) = self.handoff(user, uid) {
            eprintln!("KWallet login handoff: {error}; the wallet remains protected");
        }
    }
    fn handoff(&mut self, user: &str, uid: u32) -> Result<(), String> {
        let (mut control, child_socket) = UnixStream::pair().map_err(|e| e.to_string())?;
        control
            .set_read_timeout(Some(Duration::from_secs(12)))
            .map_err(|e| e.to_string())?;
        control
            .set_write_timeout(Some(Duration::from_secs(2)))
            .map_err(|e| e.to_string())?;
        let input: OwnedFd = child_socket.try_clone().map_err(|e| e.to_string())?.into();
        let output: OwnedFd = child_socket.into();
        let mut child = user_command(
            user,
            &[
                "/usr/bin/fnrdp-host",
                "--pam-session",
                user,
                &uid.to_string(),
            ],
        )
        .stdin(Stdio::from(input))
        .stdout(Stdio::from(output))
        .spawn()
        .map_err(|e| e.to_string())?;
        let result = (|| {
            control
                .write_all(&(self.0.0.len() as u32).to_le_bytes())
                .map_err(|e| e.to_string())?;
            control.write_all(&self.0.0).map_err(|e| e.to_string())?;
            crate::crypto::erase(&mut self.0.0);
            let mut reply = [0];
            control.read_exact(&mut reply).map_err(|e| e.to_string())?;
            if reply == [1] {
                Ok(())
            } else {
                Err("Wallet did not unlock with the login password".into())
            }
        })();
        let _ = control.shutdown(std::net::Shutdown::Both);
        let _ = child.wait();
        result
    }
}

fn user_command(user: &str, args: &[&str]) -> Command {
    let mut command = Command::new("/usr/bin/timeout");
    command
        .args([
            "--kill-after=1",
            "15",
            "/usr/bin/systemd-run",
            "--user",
            &format!("--machine={user}@.host"),
            "--quiet",
            "--collect",
            "--wait",
            "--pipe",
            // KDE daemonizes the wallet during pam_open_session. Its lifetime
            // belongs to the desktop, not this bounded initialization helper.
            "--property=KillMode=process",
            "--property=RuntimeMaxSec=12s",
            "--property=TimeoutStopSec=1s",
        ])
        .args(args)
        .stdin(Stdio::null());
    command
}
fn already_open() -> bool {
    // Query only. Do not ask to open a wallet or display a password dialog.
    Command::new("/usr/bin/busctl")
        .args([
            "--user",
            "--timeout=2",
            "get-property",
            "org.freedesktop.secrets",
            "/org/freedesktop/secrets/aliases/default",
            "org.freedesktop.Secret.Collection",
            "Locked",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|out| out.status.success() && out.stdout == b"b false\n")
}
pub fn run(user: &str, uid: u32) -> Result<(), String> {
    if auth::uid() != uid || !auth::valid_user(user) || uid < 1000 {
        return Err("Run the wallet handoff as its desktop account".into());
    }
    if !Command::new("/usr/bin/id")
        .args(["-u", user])
        .output()
        .is_ok_and(|out| {
            out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == uid.to_string()
        })
    {
        return Err("PAM desktop account changed".into());
    }
    let mut control = std::io::stdin().lock();
    let mut reply = std::io::stdout().lock();
    let mut length = [0; 4];
    control.read_exact(&mut length).map_err(|e| e.to_string())?;
    let length = u32::from_le_bytes(length) as usize;
    if !(1..=4096).contains(&length) {
        return Err("Invalid credential size".into());
    }
    let mut password = crate::crypto::Secret(vec![0; length]);
    control
        .read_exact(&mut password.0)
        .map_err(|e| e.to_string())?;
    let password_text =
        std::str::from_utf8(&password.0).map_err(|_| "Invalid credential encoding")?;
    let accepted = auth::checked("fnrdp-wallet", user, password_text, |handle| {
        let complete = already_open() || open_wallet(handle, uid);
        let _ = reply
            .write_all(&[u8::from(complete)])
            .and_then(|()| reply.flush());
    });
    if !accepted {
        let _ = reply.write_all(&[0]).and_then(|()| reply.flush());
    }
    Ok(())
}

fn open_wallet(handle: *mut c_void, uid: u32) -> bool {
    unsafe {
        let runtime = CString::new(format!("XDG_RUNTIME_DIR=/run/user/{uid}")).unwrap();
        if auth::pam_putenv(handle, runtime.as_ptr()) != 0
            || auth::pam_putenv(handle, c"XDG_SESSION_TYPE=wayland".as_ptr()) != 0
            || auth::pam_open_session(handle, 0) != 0
        {
            return false;
        }
        let address = auth::pam_getenv(handle, c"PAM_KWALLET5_LOGIN".as_ptr());
        let expected = format!("/run/user/{uid}/kwallet5.socket");
        let success = !address.is_null()
            && CStr::from_ptr(address).to_bytes() == expected.as_bytes()
            && Command::new("/usr/bin/timeout")
                .args(["--kill-after=1", "5", "/usr/lib/pam_kwallet_init"])
                .env("PAM_KWALLET5_LOGIN", expected)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
        let started = std::time::Instant::now();
        let mut unlocked = false;
        while success && started.elapsed() < Duration::from_secs(3) {
            if already_open() {
                unlocked = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        auth::pam_close_session(handle, 0);
        unlocked
    }
}

/// Only called by the optional post-authentication PAM account hook.
pub fn physical(user: &str) -> Result<(), String> {
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    if unsafe { geteuid() } != 0 || !auth::valid_user(user) || !auth::account_allowed(user) {
        return Ok(());
    }
    let runtime = format!("/run/fnrdp-host-{user}");
    if !std::path::Path::new(&runtime).join("was-remote").is_file() {
        return Ok(());
    }
    if !Command::new("/usr/bin/systemctl")
        .args([
            "is-active",
            "--quiet",
            &format!("fnrdp-host@{user}.service"),
        ])
        .status()
        .is_ok_and(|s| s.success())
    {
        return Ok(());
    }
    let uid = Command::new("/usr/bin/id")
        .args(["-u", user])
        .output()
        .map_err(|e| e.to_string())?;
    let uid: u32 = String::from_utf8_lossy(&uid.stdout)
        .trim()
        .parse()
        .map_err(|_| "Invalid desktop UID")?;
    if uid < 1000 || !super::session::resumable(uid) {
        return Ok(());
    }
    let mut length = [0; 4];
    std::io::stdin()
        .read_exact(&mut length)
        .map_err(|e| e.to_string())?;
    let length = u32::from_le_bytes(length) as usize;
    if !(1..=4096).contains(&length) {
        return Err("Invalid credential size".into());
    }
    let mut password = crate::crypto::Secret(vec![0; length]);
    std::io::stdin()
        .read_exact(&mut password.0)
        .map_err(|e| e.to_string())?;
    let started = std::time::Instant::now();
    while std::path::Path::new(&runtime).join("active").exists() {
        if started.elapsed() > Duration::from_secs(5) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // This helper is asynchronous to PLM. Do not unlock until that account
    // actually owns the physical desktop, including the retained-session path.
    let started = std::time::Instant::now();
    while !super::session::owns_physical_console(uid) {
        if started.elapsed() > Duration::from_secs(8) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Login(password).complete(user, uid);
    Ok(())
}

pub fn lock(uid: u32) {
    let _ = super::session::user_bus(
        uid,
        &[
            "--auto-start=no",
            "call",
            "org.kde.kwalletd6",
            "/modules/kwalletd6",
            "org.kde.KWallet",
            "closeAllWallets",
        ],
    );
    // New KWallet's compatibility service only closes application handles.
    // Lock the actual Secret Service collections as well, without starting it.
    let Ok(collections) = super::session::user_bus(
        uid,
        &[
            "--auto-start=no",
            "--json=short",
            "get-property",
            "org.freedesktop.secrets",
            "/org/freedesktop/secrets",
            "org.freedesktop.Secret.Service",
            "Collections",
        ],
    ) else {
        return;
    };
    let Ok(value) = crate::json::J::parse(collections.as_bytes()) else {
        return;
    };
    let paths: Vec<String> = value["data"]
        .arr()
        .iter()
        .filter_map(|v| {
            let path = v.str();
            (path.starts_with("/org/freedesktop/secrets/collection/")
                && path
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"/_".contains(&c)))
            .then(|| path.to_owned())
        })
        .collect();
    if paths.is_empty() {
        return;
    }
    let count = paths.len().to_string();
    let mut args = vec![
        "--auto-start=no",
        "call",
        "org.freedesktop.secrets",
        "/org/freedesktop/secrets",
        "org.freedesktop.Secret.Service",
        "Lock",
        "ao",
        &count,
    ];
    args.extend(paths.iter().map(String::as_str));
    if let Err(error) = super::session::user_bus(uid, &args) {
        eprintln!("KWallet close: {error}");
    }
}
