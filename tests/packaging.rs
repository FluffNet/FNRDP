//! Install-hook checks use private fixtures, never system/user MIME defaults.
use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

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
