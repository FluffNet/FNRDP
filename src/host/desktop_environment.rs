//! Publish seat context at startup and restore activation from the retained compositor.
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Component, Path},
    process::Command,
};

fn display_manager_seat_path(seat: &str, reply: &crate::json::J) -> Option<String> {
    // FLLM/SDDM publish seatN as DisplayManager/SeatN. Resolve that seat's
    // advertised object, never the first seat or a hard-coded Seat0 fallback.
    let suffix = seat.strip_prefix("seat")?;
    if suffix.is_empty() || !suffix.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return None;
    }
    let path = format!("/org/freedesktop/DisplayManager/Seat{suffix}");
    (reply["type"].str() == "ao" && reply["data"].arr().iter().any(|p| p.str() == path))
        .then_some(path)
}

pub(super) fn seat_environment(session: &str) -> Result<BTreeMap<String, String>, String> {
    let seat = Command::new("/usr/bin/loginctl")
        .args(["show-session", session, "--value", "-p", "Seat"])
        .output().map_err(|e| e.to_string())?;
    if !seat.status.success() {
        return Err("Cannot identify the desktop session's seat".into());
    }
    let seat = String::from_utf8_lossy(&seat.stdout).trim().to_owned();
    let mut values = BTreeMap::new();
    if seat.is_empty() {
        return Ok(values);
    }
    let reply = Command::new("/usr/bin/busctl")
        .args(["--system", "--auto-start=no", "--timeout=2", "--json=short", "get-property",
            "org.freedesktop.DisplayManager", "/org/freedesktop/DisplayManager",
            "org.freedesktop.DisplayManager", "Seats"])
        .output();
    if let Ok(reply) = reply
        && reply.status.success()
        && let Ok(reply) = crate::json::J::parse(&reply.stdout)
        && let Some(path) = display_manager_seat_path(&seat, &reply)
    {
        values.insert("XDG_SEAT_PATH".into(), path);
    }
    values.insert("XDG_SEAT".into(), seat);
    Ok(values)
}

pub(super) fn publish(values: &BTreeMap<String, String>, runtime: &str, bus: &str) -> Result<(), String> {
    // D-Bus activation cannot remove a variable. Clear an obsolete path there,
    // then remove it from systemd's environment so future user units cannot
    // inherit a path belonging to a different or now-missing seat.
    let mut activation = values.clone();
    activation.entry("XDG_SEAT_PATH".into()).or_default();
    let status = Command::new("/usr/bin/dbus-update-activation-environment")
        .arg("--systemd")
        .args(activation.iter().map(|(key, value)| format!("{key}={value}")))
        .env("XDG_RUNTIME_DIR", runtime)
        .env("DBUS_SESSION_BUS_ADDRESS", bus)
        .status().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("Cannot update the application activation environment".into());
    }
    if !values.contains_key("XDG_SEAT_PATH") {
        let status = Command::new("/usr/bin/systemctl")
            .args(["--user", "unset-environment", "XDG_SEAT_PATH"])
            .env("XDG_RUNTIME_DIR", runtime)
            .env("DBUS_SESSION_BUS_ADDRESS", bus)
            .status().map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("Cannot clear the obsolete display manager seat path".into());
        }
    }
    Ok(())
}

fn environment(command: &[u8], runtime: &Path) -> Result<BTreeMap<String, String>, String> {
    let text = std::str::from_utf8(command).map_err(|_| "Invalid compositor arguments")?;
    let args: Vec<_> = text.split('\0').filter(|s| !s.is_empty()).collect();
    if args
        .first()
        .and_then(|s| Path::new(s).file_name())
        .is_none_or(|s| s != "kwin_wayland")
    {
        return Err("The display service is not the retained compositor".into());
    }
    let argument = |name: &str| {
        args.windows(2)
            .find_map(|a| (a[0] == name).then_some(a[1]))
            .or_else(|| {
                args.iter()
                    .find_map(|a| a.strip_prefix(&format!("{name}=")))
            })
    };
    let socket =
        argument("--socket").ok_or("The compositor did not identify its Wayland socket")?;
    if Path::new(socket).components().count() != 1
        || !matches!(
            Path::new(socket).components().next(),
            Some(Component::Normal(_))
        )
    {
        return Err("Invalid compositor socket".into());
    }
    let mut values = BTreeMap::from([
        ("WAYLAND_DISPLAY".into(), socket.into()),
        ("DISPLAY".into(), String::new()),
        ("XAUTHORITY".into(), String::new()),
    ]);
    if let Some(display) = argument("--xwayland-display") {
        let parts: Vec<_> = display.strip_prefix(':').unwrap_or("").split('.').collect();
        if !(1..=2).contains(&parts.len())
            || parts
                .iter()
                .any(|p| p.is_empty() || !p.bytes().all(|c| c.is_ascii_digit()))
        {
            return Err("Invalid compositor X11 display".into());
        }
        let authority =
            argument("--xwayland-xauthority").ok_or("Missing compositor X11 authority")?;
        if !Path::new(authority).starts_with(runtime)
            || Path::new(authority)
                .components()
                .any(|c| c == Component::ParentDir)
        {
            return Err("Invalid compositor X11 authority path".into());
        }
        values.insert("DISPLAY".into(), display.into());
        values.insert("XAUTHORITY".into(), authority.into());
    }
    Ok(values)
}

pub(super) fn restore(uid: u32, session: &str) -> Result<(), String> {
    let runtime = format!("/run/user/{uid}");
    let bus = format!("unix:path={runtime}/bus");
    let owner = Command::new("/usr/bin/busctl")
        .args([
            "--user",
            "--timeout=2",
            "call",
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetConnectionUnixProcessID",
            "s",
            "org.kde.KWin",
        ])
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("DBUS_SESSION_BUS_ADDRESS", &bus)
        .output()
        .map_err(|e| e.to_string())?;
    if !owner.status.success() {
        return Err("The retained compositor is unavailable".into());
    }
    let pid = String::from_utf8_lossy(&owner.stdout)
        .trim()
        .strip_prefix("u ")
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|pid| *pid > 1)
        .ok_or("Invalid compositor owner")?;
    let process = format!("/proc/{pid}");
    if fs::metadata(&process).map_err(|e| e.to_string())?.uid() != uid {
        return Err("The compositor belongs to another account".into());
    }
    let command = fs::read(format!("{process}/cmdline")).map_err(|e| e.to_string())?;
    let mut values = environment(&command, Path::new(&runtime))?;
    let socket = Path::new(&runtime).join(&values["WAYLAND_DISPLAY"]);
    if !fs::symlink_metadata(socket).is_ok_and(|m| m.uid() == uid && m.file_type().is_socket()) {
        return Err("The retained Wayland socket is unavailable".into());
    }
    if !values["XAUTHORITY"].is_empty()
        && !fs::symlink_metadata(&values["XAUTHORITY"]).is_ok_and(|m| m.uid() == uid && m.is_file())
    {
        return Err("The retained X11 authority is unavailable".into());
    }
    let vt = Command::new("/usr/bin/loginctl")
        .args(["show-session", session, "--value", "-p", "VTNr"])
        .output()
        .map_err(|e| e.to_string())?;
    let vt = String::from_utf8_lossy(&vt.stdout)
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|vt| *vt > 0)
        .ok_or("The retained desktop has no physical VT")?;
    values.insert("XDG_SESSION_ID".into(), session.into());
    values.insert("XDG_VTNR".into(), vt.to_string());
    values.insert("XDG_SESSION_TYPE".into(), "wayland".into());
    values.extend(seat_environment(session)?);
    publish(&values, &runtime, &bus)?;
    eprintln!(
        "Application activation environment restored from the retained compositor for session {session}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn display_manager_path_matches_the_actual_advertised_seat() {
        let reply = crate::json::J::parse(br#"{"type":"ao","data":["/org/freedesktop/DisplayManager/Seat7","/org/freedesktop/DisplayManager/Seat0"]}"#).unwrap();
        assert_eq!(display_manager_seat_path("seat0", &reply).as_deref(), Some("/org/freedesktop/DisplayManager/Seat0"));
        assert_eq!(display_manager_seat_path("seat7", &reply).as_deref(), Some("/org/freedesktop/DisplayManager/Seat7"));
        for seat in ["", "seat", "seat1", "seat0/other", "seat0\n", "remote", "other0"] {
            assert!(display_manager_seat_path(seat, &reply).is_none(), "Unexpected match for {seat:?}");
        }
    }
    #[test]
    fn missing_malformed_and_wrong_type_seat_inventories_do_not_supply_a_path() {
        for data in [
            r#"{"type":"ao","data":[]}"#,
            r#"{"type":"s","data":["/org/freedesktop/DisplayManager/Seat0"]}"#,
            r#"{"type":"ao","data":["/other/Seat0"]}"#,
            r#"{"type":"ao","data":[null,7]}"#,
            r#"{}"#,
        ] {
            let reply = crate::json::J::parse(data.as_bytes()).unwrap();
            assert!(display_manager_seat_path("seat0", &reply).is_none());
        }
    }
    #[test]
    fn display_context_comes_from_the_compositor_not_a_fixed_socket_number() {
        let args = b"/usr/bin/kwin_wayland\0--socket\0wayland-7\0--xwayland-display\0:3.0\0--xwayland-xauthority\0/run/user/1000/xauth_test\0";
        let values = environment(args, Path::new("/run/user/1000")).unwrap();
        assert_eq!(values["WAYLAND_DISPLAY"], "wayland-7");
        assert_eq!(values["DISPLAY"], ":3.0");
        assert_eq!(values["XAUTHORITY"], "/run/user/1000/xauth_test");
        let native = environment(
            b"kwin_wayland\0--socket=wayland-2\0",
            Path::new("/run/user/1000"),
        )
        .unwrap();
        assert_eq!(native["WAYLAND_DISPLAY"], "wayland-2");
        assert!(native["DISPLAY"].is_empty() && native["XAUTHORITY"].is_empty());
    }
    #[test]
    fn unknown_compositors_missing_sockets_and_foreign_authority_paths_are_rejected() {
        for args in [
            "other\0--socket\0wayland-1\0",
            "kwin_wayland\0",
            "kwin_wayland\0--socket\0../wayland-1\0",
            "kwin_wayland\0--socket\0wayland-1\0--xwayland-display\0:0\0--xwayland-xauthority\0/run/user/2000/auth\0",
            "kwin_wayland\0--socket\0wayland-1\0--xwayland-display\0bad\0",
        ] {
            assert!(environment(args.as_bytes(), Path::new("/run/user/1000")).is_err());
        }
    }
}
