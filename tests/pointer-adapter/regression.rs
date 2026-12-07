//! Run inside dbus-run-session. No RDP, physical outputs or production services.
#[allow(dead_code)]
#[path = "../../src/json.rs"]
mod json;
#[allow(dead_code)]
#[path = "../../src/pointer_mode.rs"]
mod pointer_mode;
#[allow(dead_code)]
#[path = "../../src/host/pointer_observer.rs"]
mod pointer_observer;
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        net::UnixStream,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
const SOCKET: &str = "wayland-fnrdp-adapter-test";
const SCRIPT: &str = "fnrdp-pointer-observer";
struct Compositor(Child);
impl Drop for Compositor {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn wait(mut test: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !test() {
        assert!(
            Instant::now() < deadline,
            "isolated compositor operation timed out"
        );
        thread::sleep(Duration::from_millis(20));
    }
}
fn scripting(method: &str, args: &[&str]) -> String {
    let output = Command::new("busctl")
        .args([
            "--user",
            "--auto-start=no",
            "--timeout=2",
            "call",
            "org.kde.KWin",
            "/Scripting",
            "org.kde.kwin.Scripting",
            method,
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "busctl {method}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().into()
}
fn loaded(name: &str) -> bool {
    scripting("isScriptLoaded", &["s", name]) == "b true"
}
fn load(path: &Path, name: &str) {
    assert!(
        scripting(
            "loadDeclarativeScript",
            &["ss", path.to_str().unwrap(), name]
        )
        .starts_with("i ")
    );
    scripting("start", &[]);
}
fn unload(name: &str) {
    assert_eq!(scripting("unloadScript", &["s", name]), "b true");
    wait(|| !loaded(name));
}
fn compositor_log(pid: u32) -> String {
    // KWin routes Qt/QML messages to journald even with redirected stderr.
    // Filter this private compositor's exact PID, never the user's desktop.
    let output = Command::new("journalctl")
        .args([
            "--user",
            "--no-pager",
            "--output=cat",
            &format!("_PID={pid}"),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "private compositor journal is unavailable"
    );
    String::from_utf8(output.stdout).unwrap()
}
fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}
fn package(build: &Path, root: &Path) -> PathBuf {
    let entry = fs::read_to_string(build.join("entrypoint")).unwrap();
    let directory = root.join(entry.trim()).parent().unwrap().to_owned();
    fs::create_dir_all(&directory).unwrap();
    fs::copy(build.join("main.qml"), directory.join("main.qml")).unwrap();
    copy_tree(&build.join("native"), &directory.join("native"));
    fs::write(root.join("entrypoint"), entry).unwrap();
    root.join("entrypoint")
}
fn entry(path: &Path) -> PathBuf {
    path.parent()
        .unwrap()
        .join(fs::read_to_string(path).unwrap().trim())
}
fn status(socket: &Path) -> UnixStream {
    let mut connection = None;
    wait(|| {
        connection = UnixStream::connect(socket).ok();
        connection.is_some()
    });
    let mut stream = connection.unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut bytes = [0; 16];
    stream.read_exact(&mut bytes).unwrap();
    assert_eq!(&bytes[..5], b"FNPL\x01");
    stream
}
fn position(stream: &mut UnixStream) {
    let mut query = [0; 16];
    query[..5].copy_from_slice(b"FNPQ\x01");
    stream.write_all(&query).unwrap();
    let mut reply = [0; 16];
    stream.read_exact(&mut reply).unwrap();
    assert_eq!(&reply[..5], b"FNPP\x01");
}
fn main() {
    let args = env::args().collect::<Vec<_>>();
    assert_eq!(
        args.len(),
        2,
        "usage: regression ADAPTER_BUILD_DIRECTORY (inside dbus-run-session)"
    );
    assert!(
        env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some(),
        "private D-Bus session required"
    );
    let build = fs::canonicalize(&args[1]).unwrap();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = env::temp_dir().join(format!(
        "fnrdp-adapter-regression-{}-{nonce}",
        std::process::id()
    ));
    let runtime = root.join("runtime");
    fs::create_dir_all(&runtime).unwrap();
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
    // This process and its virtual compositor use a private runtime, config and bus.
    unsafe {
        env::set_var("XDG_RUNTIME_DIR", &runtime);
    }
    let log = root.join("kwin.log");
    let output = fs::File::create(&log).unwrap();
    let mut kwin = Compositor(
        Command::new("kwin_wayland")
            .args([
                "--virtual",
                "--socket",
                SOCKET,
                "--width",
                "640",
                "--height",
                "480",
                "--no-lockscreen",
                "--no-global-shortcuts",
            ])
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_DATA_HOME", root.join("data"))
            .env("LIBGL_ALWAYS_SOFTWARE", "1")
            .env("QT_QUICK_BACKEND", "software")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .stdout(Stdio::from(output.try_clone().unwrap()))
            .stderr(Stdio::from(output))
            .spawn()
            .unwrap(),
    );
    println!("Evidence: {}", root.display());
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        assert!(
            kwin.0.try_wait().unwrap().is_none(),
            "private KWin exited; inspect {}",
            log.display()
        );
        let response = Command::new("busctl")
            .args(["--user", "--timeout=1", "status", "org.kde.KWin"])
            .output()
            .unwrap();
        if response.status.success() && runtime.join(SOCKET).exists() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "private KWin startup timed out; inspect {}",
            log.display()
        );
        thread::sleep(Duration::from_millis(50));
    }
    let first = package(&build, &root.join("first"));
    let second = package(&build, &root.join("second"));
    let socket = runtime.join(format!("{SOCKET}.fnrdp-pointer"));
    for (adapter, name) in [
        (&first, "fnrdp-import-first"),
        (&second, "fnrdp-import-second"),
    ] {
        load(&entry(adapter), name);
        let mut stream = status(&socket);
        position(&mut stream);
        drop(stream);
        wait(|| !loaded(name) && !socket.exists());
    }
    assert!(!compositor_log(kwin.0.id()).contains("into protected module"));
    println!(
        "PASS same module imported from two package paths, position query and last-reader teardown"
    );

    // Failed imports remain registered in KWin. The actual Reader must retire
    // that registration and bootstrap a valid adapter without compositor restart.
    let broken = root.join("broken.qml");
    fs::write(&broken, "import QtQuick\nItem { this is invalid QML }\n").unwrap();
    load(&broken, SCRIPT);
    wait(|| loaded(SCRIPT));
    let mut reader = pointer_observer::Reader::with_adapter(SOCKET, &first);
    wait(|| reader.poll().available);
    let inode = fs::metadata(&socket).unwrap().ino();
    let mut additional = pointer_observer::Reader::with_adapter(SOCKET, &second);
    wait(|| additional.poll().available);
    assert_eq!(
        fs::metadata(&socket).unwrap().ino(),
        inode,
        "healthy observer was replaced"
    );
    println!("PASS stale failed import repaired; healthy observer reused");
    drop(additional);
    unload(SCRIPT);
    wait(|| !reader.poll().available);
    wait(|| reader.poll().available);
    println!("PASS observer loss repaired automatically");
    drop(reader);
    wait(|| !loaded(SCRIPT) && !socket.exists());

    // Deliberately slow QML initialization must not be mistaken for failure on
    // the first host-loop poll immediately following loadDeclarativeScript.
    let delayed = package(&build, &root.join("delayed"));
    fs::write(
        entry(&delayed),
        r#"import QtQuick
import "native" as Native
Item {
    id: root
    Component.onCompleted: console.log("FNRDP_DELAYED_BOOT_ONCE")
    Loader { id: loader; active: false; sourceComponent: Component {
        Native.PointerObserver { onIdle: stopOwner(root) }
    } }
    Timer { interval: 350; running: true; onTriggered: loader.active = true }
}
"#,
    )
    .unwrap();
    let mut delayed_reader = pointer_observer::Reader::with_adapter(SOCKET, &delayed);
    wait(|| delayed_reader.poll().available);
    assert_eq!(
        compositor_log(kwin.0.id())
            .matches("FNRDP_DELAYED_BOOT_ONCE")
            .count(),
        1,
        "initial poll restarted a still-starting script"
    );
    drop(delayed_reader);
    wait(|| !loaded(SCRIPT) && !socket.exists());
    println!("PASS asynchronous startup is not unloaded prematurely");
    println!("PASS no RDP connection or production desktop/service changes");
}
