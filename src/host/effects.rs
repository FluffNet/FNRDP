//! Suspend the remote desktop's cursor locator while RDP is active. The client
//! keeps its local locator, and the user's original runtime state is restored.
use std::{io::Write, os::unix::fs::OpenOptionsExt, path::PathBuf, process::Command};

fn marker() -> Option<PathBuf> {
    std::env::var_os("FNRDP_HOST_STATE")
        .or_else(|| std::env::var_os("FNRDP_HOST_RUNTIME"))
        .map(|p| PathBuf::from(p).join("remote-cursor-effect"))
}
fn call(method: &str, argument: Option<&str>) -> Option<String> {
    let mut command = Command::new("/usr/bin/timeout");
    command.args(["3", "/usr/bin/qdbus6", "org.kde.KWin", "/Effects", method]);
    if let Some(argument) = argument {
        command.arg(argument);
    }
    let output = command.output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}
pub fn suspend() {
    let Some(path) = marker() else {
        return;
    };
    let recovering = path.exists();
    let Some(loaded) = call("org.kde.kwin.Effects.loadedEffects", None) else {
        return;
    };
    if !loaded.lines().any(|effect| effect == "shakecursor") {
        return;
    }
    // Journal before changing runtime state, so an interrupted worker recovers.
    if !recovering {
        let saved = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut file| {
                file.write_all(b"shakecursor\n")?;
                file.sync_all()
            });
        if saved.is_err() {
            return;
        }
    }
    if call("org.kde.kwin.Effects.unloadEffect", Some("shakecursor")).is_some() {
        eprintln!("Remote cursor locator effect suspended for this session");
    } else if !recovering {
        let _ = std::fs::remove_file(path);
    }
}
pub fn restore() {
    let Some(path) = marker() else {
        return;
    };
    // An idle worker never queries KWin without an interrupted-session marker.
    if !path.is_file() {
        return;
    }
    let loaded = call("org.kde.kwin.Effects.loadedEffects", None)
        .is_some_and(|reply| reply.lines().any(|effect| effect == "shakecursor"));
    if loaded
        || call("org.kde.kwin.Effects.loadEffect", Some("shakecursor"))
            .is_some_and(|reply| reply.trim() == "true")
    {
        let _ = std::fs::remove_file(path);
        eprintln!("Original cursor locator effect restored");
    }
}
