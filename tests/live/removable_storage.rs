//! Run as root with a desktop application PID (or an SSH PID as a negative
//! control). Supplying polkit details requires a trusted caller. Queries only;
//! never modifies disks. Compile with rustc --edition=2024.
use std::process::Command;
fn main() {
    let expect = match std::env::args().nth(1).as_deref() {
        Some("allowed") => true,
        Some("denied") => false,
        _ => panic!("usage: removable-storage-probe allowed|denied SUBJECT_PID"),
    };
    let pid = std::env::args().nth(2).expect("Missing subject PID");
    assert!(pid.parse::<u32>().is_ok_and(|pid| pid > 0));
    let cases = [
        (
            "filesystem-mount-other-seat",
            "true",
            "usb",
            "filesystem",
            expect,
        ),
        (
            "filesystem-mount-other-seat",
            "false",
            "usb",
            "filesystem",
            false,
        ),
        (
            "filesystem-mount-other-seat",
            "true",
            "ata",
            "filesystem",
            false,
        ),
        (
            "filesystem-mount-other-seat",
            "true",
            "usb",
            "crypto",
            false,
        ),
        (
            "filesystem-mount-system",
            "true",
            "usb",
            "filesystem",
            false,
        ),
        (
            "filesystem-mount-other-user",
            "true",
            "usb",
            "filesystem",
            false,
        ),
        (
            "filesystem-unmount-others",
            "true",
            "usb",
            "filesystem",
            false,
        ),
        ("filesystem-fstab", "true", "usb", "filesystem", false),
        ("modify-device-system", "true", "usb", "filesystem", false),
        ("open-device-system", "true", "usb", "filesystem", false),
    ];
    for (action, removable, bus, usage, expected) in cases {
        let action = format!("org.freedesktop.udisks2.{action}");
        let status = Command::new("/usr/bin/pkcheck")
            .args([
                "--action-id",
                &action,
                "--process",
                &pid,
                "--detail",
                "drive.removable",
                removable,
                "--detail",
                "drive.removable.bus",
                bus,
                "--detail",
                "id.usage",
                usage,
            ])
            .status()
            .unwrap();
        // 1 is denied, 2 requires interactive authentication. Both are
        // expected negative results. Other failures are test errors.
        assert!(
            matches!(status.code(), Some(0 | 1 | 2)),
            "pkcheck failed: {action}: {status}"
        );
        assert_eq!(
            status.success(),
            expected,
            "unexpected policy: {action} {removable}/{bus}/{usage}"
        );
        println!("PASS {action} removable={removable} bus={bus} usage={usage} allowed={expected}");
    }
}
