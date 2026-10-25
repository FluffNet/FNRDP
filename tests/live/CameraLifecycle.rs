//! Root-only, disposable VM camera hotplug regression. Operates only the kernel
//! vivid fixture, never a physical USB camera. Requires an authenticated RDP
//! session for USER so its native-camera lease is active.
#[path = "../../src/json.rs"]
#[allow(dead_code)]
mod json;
use std::{
    fs,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
fn run(name: &str, args: &[&str]) -> String {
    let out = Command::new(name).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
fn wait(mut condition: impl FnMut() -> bool, label: &str) {
    let started = Instant::now();
    while !condition() {
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "Timed out: {label}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    assert_eq!(args.len(), 2, "Usage: camera-lifecycle USER COUNT");
    let user = &args[0];
    assert!(
        user.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    );
    assert_eq!(run("id", &["-u"]).trim(), "0");
    let uid = run("id", &["-u", user]).trim().parse::<u32>().unwrap();
    assert!(uid >= 1000);
    let count = args[1].parse::<u32>().unwrap();
    assert!((1..=30).contains(&count));
    assert!(run("v4l2-ctl", &["-d", "/dev/video0", "--info"]).contains("vivid"));
    assert_eq!(
        fs::read_link("/sys/class/video4linux/video0/device/driver")
            .unwrap()
            .file_name()
            .unwrap(),
        "vivid"
    );
    let expected = format!("user:{uid}:rw-");
    assert!(
        run("getfacl", &["-cpn", "/dev/video0"])
            .lines()
            .any(|s| s == expected)
    );
    for i in 1..=count {
        fs::write("/sys/bus/platform/drivers/vivid/unbind", b"vivid.0").unwrap();
        wait(
            || !Path::new("/dev/video0").exists(),
            "synthetic camera removal",
        );
        fs::write("/sys/bus/platform/drivers/vivid/bind", b"vivid.0").unwrap();
        wait(
            || Path::new("/dev/video0").exists(),
            "synthetic camera return",
        );
        wait(
            || {
                let out = Command::new("getfacl")
                    .args(["-cpn", "/dev/video0"])
                    .output()
                    .unwrap();
                out.status.success()
                    && String::from_utf8_lossy(&out.stdout)
                        .lines()
                        .any(|s| s == expected)
            },
            "event-driven native camera permission",
        );
        let journal = fs::read(format!("/run/fnrdp-host-auth-{user}/native-cameras.json")).unwrap();
        let journal = json::J::parse(&journal).unwrap();
        assert_eq!(
            journal.arr().len(),
            1,
            "Unplugged camera identities must not accumulate"
        );
        println!("PASS camera hotplug {i}: native access restored, one live journal entry");
    }
    let status = Command::new("runuser")
        .args([
            "-u",
            user,
            "--",
            "timeout",
            "8",
            "v4l2-ctl",
            "-d",
            "/dev/video0",
            "--stream-mmap",
            "--stream-count=3",
            "--stream-to=/dev/null",
        ])
        .status()
        .unwrap();
    assert!(
        status.success(),
        "Native user must capture real fixture frames after hotplug"
    );
    println!("PASS native capture after {count} hotplugs during RDP");
}
