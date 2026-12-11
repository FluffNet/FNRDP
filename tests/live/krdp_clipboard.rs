//! Opt-in, real KDE clipboard regression; use existing authorized SSH sessions.
//! Required env: FNRDP_TEST_CLIENT_SSH, FNRDP_TEST_SERVER_SSH,
//! FNRDP_TEST_AGENT (remote controller executable), FNRDP_TEST_ROOT (running --ui-agent directory).
//! Optional env: FNRDP_TEST_CLIENT_SOCKET, FNRDP_TEST_SERVER_SOCKET and *_UID.
#[path = "../../src/json.rs"]
mod json;
use json::J;
use std::{
    io::Write,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
fn remote(server: bool, command: &str, input: &str) -> String {
    let prefix = if server {
        "FNRDP_TEST_SERVER"
    } else {
        "FNRDP_TEST_CLIENT"
    };
    let host = std::env::var(format!("{prefix}_SSH")).expect("Authorized SSH test host required");
    let mut ssh = Command::new("ssh");
    if let Ok(socket) = std::env::var(format!("{prefix}_SOCKET")) {
        ssh.args(["-S", &socket]);
    }
    let mut child = ssh
        .args(["-o", "BatchMode=yes", &host, command])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
fn uid(server: bool) -> String {
    let key = if server {
        "FNRDP_TEST_SERVER_UID"
    } else {
        "FNRDP_TEST_CLIENT_UID"
    };
    let value = std::env::var(key).unwrap_or("1000".into());
    assert!(!value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()));
    value
}
fn agent(mut value: J) -> J {
    let mut fields = value.map();
    fields.insert(
        "seq".into(),
        (SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_micros() as i64)
            .into(),
    );
    value = J::Object(fields);
    let executable =
        std::env::var("FNRDP_TEST_AGENT").expect("Remote UI agent controller required");
    let root = std::env::var("FNRDP_TEST_ROOT").expect("Running UI agent directory required");
    J::parse(
        remote(
            false,
            &format!("{} agent {}", quote(&executable), quote(&root)),
            &value.encode(),
        )
        .as_bytes(),
    )
    .unwrap()
}
fn copy(server: bool, text: &str) {
    let uid = uid(server);
    remote(
        server,
        &format!(
            "XDG_RUNTIME_DIR=/run/user/{uid} DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/{uid}/bus qdbus6 org.kde.klipper /klipper setClipboardContents {}",
            quote(text)
        ),
        "",
    );
}
fn clipboard(server: bool) -> String {
    if server {
        native_clipboard(true)
    } else {
        agent(J::obj([("action", "snapshot".into())]))["snapshot"]["clipboard"]["text"]
            .str()
            .replace("\r\n", "\n")
    }
}
fn native_clipboard(server: bool) -> String {
    let uid = uid(server);
    let output = remote(
        server,
        &format!(
            "XDG_RUNTIME_DIR=/run/user/{uid} DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/{uid}/bus qdbus6 org.kde.klipper /klipper getClipboardContents"
        ),
        "",
    );
    output
        .strip_suffix('\n')
        .unwrap_or(&output)
        .replace("\r\n", "\n")
}
fn main() {
    let count = std::env::args()
        .nth(1)
        .unwrap_or("10".into())
        .parse::<usize>()
        .unwrap();
    let mut passed = 0;
    let mut failed = 0;
    for i in 0..count {
        for server in [false, true] {
            let text = format!(
                "FNRDP regression {} {i}\nUnicode: café שלום 🐾\nSecond line.",
                if server { "reverse" } else { "forward" }
            );
            copy(server, &text);
            let start = Instant::now();
            let mut success = false;
            while start.elapsed() < Duration::from_secs(3) {
                if clipboard(!server) == text {
                    success = true;
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            if success {
                assert_eq!(
                    native_clipboard(!server),
                    text,
                    "Native clipboard must match, not only the Qt object"
                );
                passed += 1;
            } else {
                failed += 1;
            }
            println!(
                "{} {} {i}: {} ms",
                if success { "PASS" } else { "FAIL" },
                if server { "reverse" } else { "forward" },
                start.elapsed().as_millis()
            );
        }
    }
    // No copies or recoveries may cross the sharing-disabled boundary.
    agent(J::obj([
        ("action", "option".into()),
        ("key", "clipboard".into()),
        ("value", "0".into()),
    ]));
    copy(false, "disabled local sentinel");
    copy(true, "disabled remote sentinel");
    thread::sleep(Duration::from_millis(400));
    assert_eq!(clipboard(false), "disabled local sentinel");
    assert_eq!(clipboard(true), "disabled remote sentinel");
    println!("PASS sharing disabled: no transfer or recovery");
    agent(J::obj([
        ("action", "option".into()),
        ("key", "clipboard".into()),
        ("value", "1".into()),
    ]));
    thread::sleep(Duration::from_millis(300));
    for i in 0..3 {
        let text = format!("latest rapid remote {i}: café שלום 🐾");
        for n in 0..4 {
            copy(true, &format!("superseded rapid {i}/{n}"));
        }
        copy(true, &text);
        thread::sleep(Duration::from_millis(500));
        assert_eq!(clipboard(false), text);
    }
    println!("PASS sharing re-enabled and rapid remote changes");
    for i in 0..3 {
        copy(true, &format!("pending remote {i}"));
        let local = format!("new local copy wins {i}");
        copy(false, &local);
        thread::sleep(Duration::from_millis(500));
        assert_eq!(clipboard(false), local);
        assert_eq!(clipboard(true), local);
    }
    println!("PASS newer local copy cancels pending recovery");
    let same = "repeated identical Unicode: café שלום 🐾";
    for _ in 0..4 {
        copy(true, same);
        thread::sleep(Duration::from_millis(250));
        assert_eq!(clipboard(false), same);
    }
    println!("PASS repeated identical text");
    println!(
        "SKIP empty/clear: Klipper's text setter ignores empty strings; its getter returns history, not a native clear-state probe"
    );
    println!("RESULT {passed} passed, {failed} failed");
    std::process::exit(if failed == 0 { 0 } else { 1 });
}
