//! Install-hook checks use private fixtures, never system/user MIME defaults.
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn upgrade_drops_all_old_host_owners_and_preserves_inactive_services() {
    let folder = std::env::temp_dir().join(format!(
        "fnrdp-upgrade-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&folder).unwrap();
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(folder.clone());
    let mock = folder.join("systemctl");
    fs::write(
        &mock,
        r#"#!/bin/sh
printf '%s\n' "$*" >> "$FNRDP_TEST_LOG"
if [ "$1" = "$FNRDP_TEST_FAIL" ]; then exit 1; fi
case "$1" in
 is-active) printf '%s\n' "$FNRDP_TEST_STATE"; [ "$FNRDP_TEST_STATE" = active ] ;;
 list-units) printf '%s' "$FNRDP_TEST_UNITS" ;;
 stop|start|try-restart|daemon-reload) exit 0 ;;
 *) exit 99 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&mock, fs::Permissions::from_mode(0o755)).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("packaging/fnrdp.install");
    let log = folder.join("calls");
    let units = "fnrdp-host@alice.service loaded active running Host\nfnrdp-host@bob.service loaded activating start Host\n";
    for (state, workers, failure) in [
        ("active", units, ""),
        ("inactive", "", ""),
        ("inactive", units, ""),
        ("activating", "", ""),
        ("active", units, "list-units"),
        ("active", units, "stop"),
        ("active", units, "daemon-reload"),
        ("active", units, "start"),
        ("active", units, "try-restart"),
    ] {
        fs::write(&log, "").unwrap();
        let output = Command::new("sh")
            .args(["-c", ". \"$1\"; fnrdp_upgrade_host", "fnrdp-upgrade-test"])
            .arg(&script)
            .env("PATH", format!("{}:/usr/bin:/bin", folder.display()))
            .env("FNRDP_TEST_LOG", &log)
            .env("FNRDP_TEST_STATE", state)
            .env("FNRDP_TEST_UNITS", workers)
            .env("FNRDP_TEST_FAIL", failure)
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            failure.is_empty(),
            "{state}: {failure}"
        );
        let calls = fs::read_to_string(&log).unwrap();
        assert!(
            !calls.contains("enable"),
            "Upgrade must preserve boot enablement"
        );
        assert!(
            !calls.contains("fnrdp-desktop@"),
            "Retained desktops must not be killed"
        );
        if !failure.is_empty() {
            if failure != "start" {
                assert!(!calls.lines().any(|l| l.starts_with("start ")));
            }
            continue;
        }
        if state == "inactive" && workers.is_empty() {
            assert!(
                !calls.lines().any(|line| line.starts_with("stop ") || line.starts_with("start "))
            );
            assert!(calls.contains("try-restart fnrdp-network.service"));
            assert!(calls.contains("daemon-reload"));
            continue;
        }
        let operations: Vec<_> = calls
            .lines()
            .filter(|l| l.starts_with("stop ") || l.starts_with("start ") || *l == "daemon-reload")
            .collect();
        assert_eq!(operations[0], "daemon-reload");
        assert_eq!(operations[1], "stop fnrdp-host.service");
        for owner in [
            "fnrdp-host-guard@*.service",
            "fnrdp-name@*.service",
            "fnrdp-seat.service",
            "fnrdp-router.service",
            "fnrdp-name.service",
        ] {
            assert!(operations[2].contains(owner), "Old owner missing: {owner}");
        }
        assert_eq!(operations[3], "daemon-reload");
        if !workers.is_empty() {
            assert!(operations[2].contains("fnrdp-host@alice.service fnrdp-host@bob.service"));
            assert_eq!(
                operations[4],
                "start fnrdp-host@alice.service fnrdp-host@bob.service"
            );
        }
        assert_eq!(
            operations.contains(&"start fnrdp-host.service"),
            state != "inactive"
        );
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .contains("all inbound RDP connections will disconnect")
        );
    }
}

#[test]
fn rdp_defaults_preserve_other_handlers_and_survive_upgrade_and_removal() {
    let folder = std::env::temp_dir().join(format!(
        "fnrdp-package-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&folder).unwrap();
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(folder.clone());
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("packaging/fnrdp.install");
    let file = folder.join("mimeapps.list");
    let run = |mode: &str| {
        let output = Command::new("sh")
            .args([
                "-c",
                ". \"$1\"; fnrdp_defaults \"$2\" \"$3\"",
                "fnrdp-package-test",
            ])
            .arg(&script)
            .arg(mode)
            .arg(&file)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        fs::read_to_string(&file).unwrap()
    };
    let desktop = "com.flufflinux.FNRDP.desktop";
    let original = "# Distribution defaults\n[Default Applications]\ntext/plain=editor.desktop;\napplication/x-rdp=org.kde.krdc.desktop;org.remmina.Remmina.desktop;\n[Added Associations]\napplication/x-rdp=org.remmina.Remmina.desktop;\n";
    fs::write(&file, original).unwrap();
    let installed = run("install");
    assert!(installed.contains(&format!(
        "application/x-rdp={desktop};org.kde.krdc.desktop;org.remmina.Remmina.desktop;"
    )));
    assert!(installed.contains("text/plain=editor.desktop;"));
    assert!(
        installed.contains("[Added Associations]\napplication/x-rdp=org.remmina.Remmina.desktop;")
    );
    assert_eq!(
        run("install"),
        installed,
        "An upgrade must not duplicate the default"
    );
    assert_eq!(
        run("remove"),
        original,
        "Removal must restore the fallback handlers"
    );
    assert_eq!(run("remove"), original);

    fs::remove_file(&file).unwrap();
    assert_eq!(
        run("install"),
        format!("[Default Applications]\napplication/x-rdp={desktop};\n")
    );
    assert_eq!(run("remove"), "[Default Applications]\n");

    fs::write(&file, "[Added Associations]\ntext/plain=editor.desktop;\n").unwrap();
    let installed = run("install");
    assert!(installed.ends_with(&format!(
        "[Default Applications]\napplication/x-rdp={desktop};\n"
    )));
    assert!(installed.starts_with("[Added Associations]\ntext/plain=editor.desktop;\n"));
    assert_eq!(run("install"), installed);

    fs::write(
        &file,
        "[Default Applications]\napplication/x-rdp=other.desktop;\n",
    )
    .unwrap();
    assert_eq!(
        run("remove"),
        "[Default Applications]\napplication/x-rdp=other.desktop;\n",
        "Removal must preserve a replacement chosen after installing FNRDP"
    );
}

// Verify the installed startup graph, including template instances and the
// account-broker drop-in. Ordering/PartOf alone do not start missing helpers.
#[test]
fn every_packaged_host_helper_is_pulled_in_when_the_host_starts() {
    use std::collections::{BTreeMap, BTreeSet};
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let packaging = root.join("packaging");
    let cmake = fs::read_to_string(root.join("CMakeLists.txt")).unwrap();
    let mut units = BTreeMap::new();
    for file in fs::read_dir(&packaging).unwrap().map(Result::unwrap) {
        let name = file.file_name().to_str().unwrap().to_string();
        if name.starts_with("fnrdp-") && name.ends_with(".service") && name != "fnrdp-network.service" {
            assert!(
                cmake.contains(&format!("packaging/{name}")),
                "Uninstalled unit: {name}"
            );
            let text = fs::read_to_string(file.path()).unwrap();
            units.insert(
                name.replace("@.", "@fixture."),
                text.replace("%i", "fixture"),
            );
        }
    }
    let drop_in = fs::read_to_string(packaging.join("fnrdp-host-seat-guard.conf")).unwrap();
    assert!(cmake.contains("lib/systemd/system/fnrdp-host@.service.d"));
    units
        .get_mut("fnrdp-host@fixture.service")
        .unwrap()
        .push_str(&drop_in.replace("%i", "fixture"));
    let mut pending = vec![
        "fnrdp-host.service".to_string(),
        "fnrdp-host@fixture.service".to_string(),
    ];
    let mut reachable = BTreeSet::new();
    while let Some(unit) = pending.pop() {
        if !reachable.insert(unit.clone()) {
            continue;
        }
        for line in units.get(&unit).unwrap().lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if ["Wants", "Requires", "BindsTo"].contains(&key) {
                pending.extend(
                    value
                        .split_whitespace()
                        .filter(|name| units.contains_key(*name))
                        .map(str::to_string),
                );
            }
        }
    }
    for unit in units.keys() {
        assert!(
            reachable.contains(unit),
            "Host startup leaves helper stopped: {unit}"
        );
    }
    // The public listener and privileged seat/authentication brokers are
    // essential. Name discovery remains optional (e.g. Samba owns UDP 137).
    for (unit, required) in [
        ("fnrdp-host.service", "fnrdp-router.service"),
        ("fnrdp-host@fixture.service", "fnrdp-router.service"),
        (
            "fnrdp-host@fixture.service",
            "fnrdp-host-guard@fixture.service",
        ),
        ("fnrdp-host-guard@fixture.service", "fnrdp-seat.service"),
    ] {
        let text = &units[unit];
        for key in ["Requires", "After"] {
            assert!(
                text.lines()
                    .filter_map(|line| line.strip_prefix(&format!("{key}=")))
                    .flat_map(str::split_whitespace)
                    .any(|value| value == required),
                "{unit}: missing {key}={required}"
            );
        }
    }
}

#[test]
fn client_network_service_activates_independently_and_preserves_crash_recovery() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let unit = fs::read_to_string(root.join("packaging/fnrdp-network.service")).unwrap();
    assert!(!unit.contains("[Install]"));
    assert!(!unit.contains("Requires=fnrdp-host") && !unit.contains("PartOf=fnrdp-host"));
    assert!(unit.contains("Type=dbus") && unit.contains("BusName=com.flufflinux.FNRDP.Network"));
    assert!(unit.contains("--restore-network-scans") && unit.contains("RuntimeDirectoryPreserve=yes"));
    let activation = fs::read_to_string(root.join("packaging/com.flufflinux.FNRDP.Network.service")).unwrap();
    assert!(activation.contains("SystemdService=fnrdp-network.service"));
    let cmake = fs::read_to_string(root.join("CMakeLists.txt")).unwrap();
    for name in [
        "fnrdp-network.service",
        "com.flufflinux.FNRDP.Network.service",
        "com.flufflinux.FNRDP.Network.conf",
    ] {
        assert!(cmake.contains(&format!("packaging/{name}")));
    }
}

#[test]
fn plasma_jobs_and_both_sleep_inhibitors_use_the_launcher_icon() {
    let icon = include_str!("../packaging/com.flufflinux.FNRDP.desktop")
        .lines()
        .find_map(|line| line.strip_prefix("Icon="))
        .unwrap();
    assert!(include_str!("../CMakeLists.txt").contains(&format!("RENAME {icon}.svg")));
    assert!(include_str!("../packaging/com.flufflinux.FNRDP.Host.desktop")
        .lines().any(|line| line == format!("Icon={icon}")));
    assert!(include_str!("../src/host/file_progress.rs")
        .contains(&format!("Arg::Text(\"{icon}\")")));
}
