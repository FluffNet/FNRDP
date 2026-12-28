//! One-time KDE integration: keep separate client connections directly clickable.
//! Grouping belongs to Plasma, not to an app's window title or Wayland app ID.
use crate::{json::J, settings, storage};
use std::{
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
};

const SCRIPT: &str = include_str!("../packaging/kde-separate-connections.js");
static STARTED: AtomicBool = AtomicBool::new(false);

pub fn start() {
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    if !enabled() {
        return;
    }
    if let Err(e) = settings::refresh_shortcuts() {
        eprintln!("FNRDP shortcuts: {e}");
    }
    setup();
}
pub fn enabled() -> bool {
    let kde = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .any(|part| part.eq_ignore_ascii_case("KDE"));
    // Test fixtures and server-side login rendering must not change the desktop.
    kde && !std::env::args().skip(1).any(|arg| {
        arg.starts_with("--check-")
            || matches!(
                arg.as_str(),
                "--smoke-test" | "--host-login-ui" | "--folder-places"
            )
    })
}
fn setup() {
    let marker = settings::xdg("XDG_STATE_HOME", ".local/state").join("FNRDP/kde-taskbar-v1");
    if marker.exists() {
        return;
    }
    std::thread::spawn(move || {
        let result = configure().and_then(|count| {
            if count == 0 {
                return Err("No KDE task-manager widget available yet".into());
            }
            storage::atomic_write(
                &marker,
                b"FNRDP-only taskbar preference configured.\n",
                true,
            )
        });
        if let Err(error) = result {
            eprintln!("FNRDP taskbar setup: {error}");
        }
    });
}
fn configure() -> Result<usize, String> {
    let output = Command::new("/usr/bin/busctl")
        .args([
            "--user",
            "--timeout=3",
            "call",
            "org.kde.plasmashell",
            "/PlasmaShell",
            "org.kde.PlasmaShell",
            "evaluateScript",
            "s",
            SCRIPT,
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("KDE taskbar settings are unavailable".into());
    }
    let text = String::from_utf8(output.stdout).map_err(|e| e.to_string())?;
    let encoded = text
        .trim()
        .strip_prefix("s ")
        .ok_or("Unexpected KDE setup reply")?;
    let value = J::parse(encoded.as_bytes())?;
    let result = J::parse(value.str().trim().as_bytes())?;
    let count = result["widgets"].int();
    if result["ok"].bool() && count > 0 {
        Ok(count as usize)
    } else {
        Err("KDE taskbar preference was not confirmed".into())
    }
}
