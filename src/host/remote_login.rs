//! Register the authenticated RDP login separately from the inactive console VT.
//! logind then applies its ordinary active-session policy to the user manager.
use super::auth;
use std::{
    io::{Read, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::Duration,
};

pub struct Login {
    control: Option<UnixStream>,
    child: Option<Child>,
    unit: String,
}
static NEXT_LOGIN: AtomicU64 = AtomicU64::new(0);

impl Login {
    // Called only by the privileged broker after authentication and preparation.
    pub fn open(user: &str) -> Result<Self, String> {
        if auth::uid() != 0 || !auth::valid_user(user) {
            return Err("Remote login registration requires the account broker".into());
        }
        let (mut control, socket) = UnixStream::pair().map_err(|e| e.to_string())?;
        control.set_read_timeout(Some(Duration::from_secs(8))).map_err(|e| e.to_string())?;
        let input: OwnedFd = socket.try_clone().map_err(|e| e.to_string())?.into();
        let output: OwnedFd = socket.into();
        let unit = format!("fnrdp-remote-login-{user}-{}-{}.service",
            std::process::id(), NEXT_LOGIN.fetch_add(1, Ordering::Relaxed));
        let child = Command::new("/usr/bin/systemd-run")
            .args([
                "--quiet", "--collect", "--wait", "--pipe", "--service-type=exec",
                &format!("--unit={unit}"),
                &format!("--property=User={user}"),
                "--property=PAMName=fnrdp-host-session",
                &format!("--property=BindsTo=fnrdp-host-guard@{user}.service"),
                "--property=TimeoutStartSec=5s", "--property=TimeoutStopSec=2s",
                "--setenv=XDG_SESSION_CLASS=user", "--setenv=XDG_SESSION_TYPE=unspecified",
                "/usr/bin/fnrdp-host", "--remote-login-session",
            ])
            .stdin(Stdio::from(input)).stdout(Stdio::from(output))
            .spawn().map_err(|e| e.to_string())?;
        let mut login = Self { control: None, child: Some(child), unit };
        let mut ready = [0];
        let result = control.read_exact(&mut ready);
        login.control = Some(control);
        if result.is_err() || ready != [1] {
            return Err("The authenticated remote login could not register with logind".into());
        }
        Ok(login)
    }
}

impl Drop for Login {
    fn drop(&mut self) {
        self.control.take();
        if let Some(mut child) = self.child.take() {
            let unit = self.unit.clone();
            thread::spawn(move || {
                // Enforce expiry from the root broker too: stopping or altering
                // the account-owned helper cannot retain an active login.
                for _ in 0..50 {
                    if child.try_wait().is_ok_and(|status| status.is_some()) { return; }
                    thread::sleep(Duration::from_millis(100));
                }
                let _ = Command::new("/usr/bin/systemctl")
                    .args(["stop", "--no-block", &unit]).status();
                let _ = child.wait();
            });
        }
    }
}

pub fn run() -> Result<(), String> {
    if auth::uid() < 1000 || std::env::var("XDG_SESSION_ID").is_err() {
        return Err("Remote login requires its PAM system service".into());
    }
    std::io::stdout().write_all(&[1]).map_err(|e| e.to_string())?;
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    let mut byte = [0];
    loop {
        match std::io::stdin().read(&mut byte) {
            Ok(0) => break,
            Ok(_) => return Err("Unexpected remote login control data".into()),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    // KWin going away closes RDP before plasma-shutdown calls logind. Retain
    // the login briefly so that final power request sees the same session.
    thread::sleep(Duration::from_secs(5));
    Ok(())
}
