//! Explicit VM-only service lifecycle checks, using isolated temporary units.
use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};

fn systemctl(args: &[&str]) -> std::process::Output {
    Command::new("systemctl").args(args).output().unwrap()
}
fn checked(args: &[&str]) {
    let output = systemctl(args);
    assert!(
        output.status.success(),
        "systemctl {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
struct Units(Vec<PathBuf>);
impl Drop for Units {
    fn drop(&mut self) {
        for file in &self.0 {
            let _ = systemctl(&["stop", file.file_name().unwrap().to_str().unwrap()]);
            let _ = fs::remove_file(file);
        }
        let _ = systemctl(&["daemon-reload"]);
        for file in &self.0 {
            let _ = systemctl(&["reset-failed", file.file_name().unwrap().to_str().unwrap()]);
        }
    }
}
#[test]
#[ignore = "requires root on an authorized systemd test VM; creates only temporary isolated units"]
fn live_upgrade_pulls_new_helpers_and_bounds_an_unresponsive_worker() {
    assert_eq!(
        Command::new("id").arg("-u").output().unwrap().stdout,
        b"0\n"
    );
    let prefix = format!("fnrdp-qa-{}-", std::process::id());
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("packaging");
    let manager = format!("{prefix}host.service");
    let worker = format!("{prefix}host@fixture.service");
    let rename = |s: &str| {
        s.replace("fnrdp-", &prefix)
            .replace("%i", "fixture")
            .replace("@.", "@fixture.")
    };
    let mut units = Units(Vec::new());
    let mut upgraded = Vec::new();
    for file in fs::read_dir(&root).unwrap().map(Result::unwrap) {
        let name = file.file_name().to_str().unwrap().to_string();
        if !name.starts_with("fnrdp-") || !name.ends_with(".service") || name == "fnrdp-network.service" {
            continue;
        }
        let mut original = fs::read_to_string(file.path()).unwrap();
        if name == "fnrdp-host@.service" {
            let drop_in = fs::read_to_string(root.join("fnrdp-host-seat-guard.conf")).unwrap();
            original.push_str(&drop_in);
        }
        let mut section = "";
        let mut text = String::from("[Unit]\n");
        for line in original.lines() {
            if line.starts_with('[') {
                section = line;
                continue;
            }
            if section == "[Unit]" && !line.is_empty() && !line.starts_with('#') {
                // Keep the real FNRDP graph without activating unrelated
                // system services such as the machine's printing socket.
                if let Some((key, value)) = line.split_once('=') {
                    if ["Wants", "Requires", "BindsTo", "PartOf", "After", "Before"].contains(&key)
                    {
                        let dependencies = value
                            .split_whitespace()
                            .filter(|name| name.starts_with("fnrdp-"))
                            .collect::<Vec<_>>()
                            .join(" ");
                        if !dependencies.is_empty() {
                            text.push_str(&rename(&format!("{key}={dependencies}\n")));
                        }
                        continue;
                    }
                }
                text.push_str(&rename(line));
                text.push('\n');
            }
        }
        text.push_str("[Service]\nType=simple\nExecStart=/usr/bin/sleep infinity\n");
        if name == "fnrdp-host.service" {
            // The real account manager starts enrolled workers when it starts.
            // Emulate that action, without PAM, real accounts or any RDP port.
            text.push_str(&format!(
                "ExecStartPost=/usr/bin/systemctl start {worker}\n"
            ));
        }
        let path = PathBuf::from("/run/systemd/system").join(rename(&name));
        assert!(!path.exists());
        units.0.push(path.clone());
        upgraded.push((path, text));
    }
    // Simulate a running old installation which did not have these helpers.
    fs::write(
        format!("/run/systemd/system/{manager}"),
        "[Service]\nExecStart=/usr/bin/sleep infinity\n",
    )
    .unwrap();
    fs::write(
        format!("/run/systemd/system/{worker}"),
        format!("[Unit]\nPartOf={manager}\n[Service]\nExecStart=/usr/bin/sleep infinity\n"),
    )
    .unwrap();
    checked(&["daemon-reload"]);
    checked(&["start", &manager, &worker]);
    for (path, text) in &upgraded {
        fs::write(path, text).unwrap();
    }
    checked(&["daemon-reload"]);
    let router = format!("{prefix}router.service");
    assert!(
        !systemctl(&["is-active", "--quiet", &router])
            .status
            .success()
    );
    checked(&["restart", &manager]);
    for (path, _) in &upgraded {
        let name = path.file_name().unwrap().to_str().unwrap();
        checked(&["is-active", "--quiet", name]);
        assert_ne!(
            String::from_utf8_lossy(
                &systemctl(&["show", "-p", "UnitFileState", "--value", name]).stdout
            )
            .trim(),
            "enabled"
        );
    }
    println!(
        "PASS: restarting an old active manager starts every newly installed helper without enabling units"
    );
    checked(&["stop", &manager]);
    for (path, _) in &upgraded {
        assert!(
            !systemctl(&[
                "is-active",
                "--quiet",
                path.file_name().unwrap().to_str().unwrap()
            ])
            .status
            .success()
        );
    }
    checked(&["daemon-reload"]);
    assert!(
        !systemctl(&["is-active", "--quiet", &manager])
            .status
            .success()
    );
    assert!(
        !systemctl(&["is-active", "--quiet", &router])
            .status
            .success()
    );
    checked(&["start", &worker]);
    for (path, _) in &upgraded {
        let name = path.file_name().unwrap().to_str().unwrap();
        if name != manager {
            checked(&["is-active", "--quiet", name]);
        }
    }
    println!(
        "PASS: stopped installations stay stopped; starting a worker independently also pulls all helpers"
    );
    checked(&["stop", &worker]);
    // Verify the package's actual timeout against a process ignoring SIGTERM.
    let original = fs::read_to_string(root.join("fnrdp-host@.service")).unwrap();
    let timeout = original
        .lines()
        .find(|line| line.starts_with("TimeoutStopSec="))
        .unwrap();
    assert_eq!(timeout, "TimeoutStopSec=5");
    let stuck = format!("{prefix}stuck.service");
    let marker = format!("/run/{prefix}ready");
    let path = PathBuf::from("/run/systemd/system").join(&stuck);
    units.0.push(path.clone());
    fs::write(path, format!(
        "[Service]\n{timeout}\nExecStart=/bin/sh -c 'trap \"\" TERM; touch {marker}; exec /usr/bin/sleep infinity'\n"
    )).unwrap();
    checked(&["daemon-reload"]);
    checked(&["start", &stuck]);
    let start = Instant::now();
    while !std::path::Path::new(&marker).exists() {
        assert!(start.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(10));
    }
    let start = Instant::now();
    let _ = systemctl(&["stop", &stuck]);
    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_secs(4) && elapsed < Duration::from_millis(6500),
        "Hard stop took {elapsed:?}"
    );
    assert!(
        !systemctl(&["is-active", "--quiet", &stuck])
            .status
            .success()
    );
    fs::remove_file(marker).unwrap();
    println!("PASS: a deliberately unresponsive worker is forcibly stopped in {elapsed:?}");
}
