//! Temporarily suspend only this user's device notifier during remote output changes.
//! KDED versions that classify custom virtual outputs as hardware otherwise show
//! repeated connection notices. Other users and notification modules stay active.
use crate::json::J;
use std::{io::Write, os::unix::fs::OpenOptionsExt, path::PathBuf, process::Command};
fn marker() -> Option<PathBuf> {
    std::env::var_os("FNRDP_HOST_STATE").map(|p| PathBuf::from(p).join("remote-device-notifier"))
}
fn call(method: &str, argument: Option<&str>) -> Option<J> {
    let mut c = Command::new("/usr/bin/timeout");
    // Cleanup must never auto-start a GUI daemon in a logged-out account.
    c.args([
        "3",
        "/usr/bin/busctl",
        "--user",
        "--auto-start=no",
        "--json=short",
        "call",
        "org.kde.kded6",
        "/kded",
        "org.kde.kded6",
        method,
    ]);
    if let Some(arg) = argument {
        c.args(["s", arg]);
    }
    let out = c.output().ok()?;
    if !out.status.success() {
        return None;
    }
    J::parse(&out.stdout)
        .ok()
        .and_then(|j| j["data"].arr().first().cloned())
}
pub fn suspend() {
    let Some(path) = marker() else {
        return;
    };
    if !call("loadedModules", None)
        .is_some_and(|s| s.arr().iter().any(|m| m.str() == "devicenotifications"))
    {
        return;
    }
    if !path.exists()
        && std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(0x20000)
            .open(&path)
            .and_then(|mut f| {
                f.write_all(b"devicenotifications\n")?;
                f.sync_all()
            })
            .is_err()
    {
        return;
    }
    if call("unloadModule", Some("devicenotifications")).is_some_and(|s| s.bool()) {
        eprintln!("Remote session device connection notifications suspended");
    }
}
pub fn restore() {
    let Some(path) = marker().filter(|p| p.is_file()) else {
        return;
    };
    if call("loadedModules", None)
        .is_some_and(|s| s.arr().iter().any(|m| m.str() == "devicenotifications"))
        || call("loadModule", Some("devicenotifications")).is_some_and(|s| s.bool())
    {
        let _ = std::fs::remove_file(path);
        eprintln!("Original device notifications restored");
    }
}
