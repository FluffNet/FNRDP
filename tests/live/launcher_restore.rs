//! Live Wayland regression for launcher restoration after a real RDP session.
//! Env: FNRDP_TEST_CLIENT_SSH, FNRDP_TEST_CLIENT_SOCKET (optional),
//! FNRDP_TEST_AGENT and FNRDP_TEST_ROOT. Args: RDP host and user; password on stdin.
//! Run against an isolated, already-running --ui-agent instance.
#[path = "../../src/json.rs"]
mod json;
use json::J;
use std::{
    io::{self, Read, Write},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
fn agent(value: J) -> J {
    let mut fields = value.map();
    fields.insert(
        "seq".into(),
        (SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_micros() as i64)
            .into(),
    );
    let mut ssh = Command::new("ssh");
    if let Ok(socket) = std::env::var("FNRDP_TEST_CLIENT_SOCKET") {
        ssh.args(["-S", &socket]);
    }
    let mut child = ssh
        .args([
            "-o",
            "BatchMode=yes",
            &std::env::var("FNRDP_TEST_CLIENT_SSH").unwrap(),
            &format!(
                "{} agent {}",
                quote(&std::env::var("FNRDP_TEST_AGENT").unwrap()),
                quote(&std::env::var("FNRDP_TEST_ROOT").unwrap())
            ),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(J::Object(fields).encode().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "UI controller failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    J::parse(&out.stdout).unwrap()
}
fn action(name: &str) -> J {
    agent(J::obj([("action", name.into())]))
}
fn option(key: &str, value: &str) {
    agent(J::obj([
        ("action", "option".into()),
        ("key", key.into()),
        ("value", value.into()),
    ]));
}
fn click(name: &str) {
    agent(J::obj([("action", "click".into()), ("name", name.into())]));
}
fn opened(name: &str) -> bool {
    agent(J::obj([
        ("action", "geometry".into()),
        ("name", name.into()),
    ]))["result"]["opened"]
        .bool()
}
fn connect(secret: &str) {
    click("connectButton");
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        let s = action("snapshot")["snapshot"].clone();
        if s["state"].str() == "connected" {
            return;
        }
        assert_ne!(s["state"].str(), "error", "Live connection failed");
        assert!(Instant::now() < deadline, "Timed out connecting");
        if opened("credentialsDialog") {
            agent(J::obj([
                ("action", "field".into()),
                ("name", "passwordField".into()),
                ("text", secret.into()),
            ]));
            click("credentialOkButton");
        }
        if opened("certificateDialog") {
            click("certificateConnectButton");
        }
        thread::sleep(Duration::from_millis(100));
    }
}
fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    assert_eq!(
        args.len(),
        3,
        "Usage: launcher-restore RDP_HOST USER < password"
    );
    let mut secret = String::new();
    io::stdin().read_to_string(&mut secret).unwrap();
    let secret = secret.trim_end_matches(['\r', '\n']);
    option("computer", &args[1]);
    option("username", &args[2]);
    option("useMultimon", "0");
    option("reconnect", "0");
    // A preflight/auth cancellation must not keep a stale launcher snapshot.
    if !action("snapshot")["snapshot"]["launcher"]["expanded"].bool() {
        click("optionsButton");
    }
    click("connectButton");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !opened("credentialsDialog") {
        assert!(
            Instant::now() < deadline,
            "Credentials did not open for cancellation"
        );
    }
    click("credentialCancelButton");
    assert_eq!(
        action("snapshot")["snapshot"]["launcher"]["saved"],
        J::Null,
        "Cancelled preflight kept a stale snapshot"
    );
    println!("PASS cancelled credentials before changing launcher layout");
    for (label, expanded, tab, mode, alteration) in [
        ("compact fullscreen", false, 0, "2", "fullscreen"),
        ("expanded Advanced fullscreen", true, 4, "2", "fullscreen"),
        ("expanded Resources maximized", true, 2, "1", "maximize"),
        ("compact resized window", false, 0, "1", "resize"),
    ] {
        if action("snapshot")["snapshot"]["launcher"]["expanded"].bool() != expanded {
            click("optionsButton");
        }
        agent(J::obj([("action", "tab".into()), ("index", tab.into())]));
        option("screenMode", mode);
        thread::sleep(Duration::from_millis(400));
        let before = action("snapshot")["snapshot"].clone();
        connect(secret);
        if alteration == "resize" {
            agent(J::obj([
                ("action", "restore".into()),
                ("width", 1000.into()),
                ("height", 700.into()),
            ]));
        } else {
            action(alteration);
        }
        thread::sleep(Duration::from_millis(500));
        action("disconnect");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let s = action("snapshot")["snapshot"].clone();
            if !s["launcher"]["connectedView"].bool() && s["state"].str() != "connecting" {
                break;
            }
            assert!(Instant::now() < deadline, "Timed out disconnecting");
        }
        // Include compositor configures delivered after the disconnect callback.
        thread::sleep(Duration::from_millis(800));
        let after = action("snapshot")["snapshot"].clone();
        for key in ["width", "height"] {
            assert_eq!(after[key], before[key], "{label}: wrong {key}");
        }
        assert_eq!(
            after["launcher"]["expanded"], before["launcher"]["expanded"],
            "{label}: expanded state lost"
        );
        assert_eq!(
            after["launcher"]["tab"], before["launcher"]["tab"],
            "{label}: tab lost"
        );
        assert_eq!(
            after["launcher"]["visibility"].int(),
            2,
            "{label}: not a normal window"
        );
        assert_eq!(
            after["position"]["screen"], before["position"]["screen"],
            "{label}: screen lost"
        );
        for (dimension, minimum, maximum) in [
            ("width", "minimumWidth", "maximumWidth"),
            ("height", "minimumHeight", "maximumHeight"),
        ] {
            assert_eq!(
                after[dimension], after["launcher"][minimum],
                "{label}: minimum differs"
            );
            assert_eq!(
                after[dimension], after["launcher"][maximum],
                "{label}: maximum differs"
            );
        }
        agent(J::obj([
            ("action", "capture".into()),
            (
                "path",
                format!(
                    "{}/{}.png",
                    std::env::var("FNRDP_TEST_ROOT").unwrap(),
                    label.replace(' ', "-")
                )
                .into(),
            ),
        ]));
        println!(
            "PASS {label}: {}x{}, tab {}; position before={} after={}",
            after["width"].int(),
            after["height"].int(),
            tab,
            before["position"].encode(),
            after["position"].encode()
        );
    }
    println!("PASS four real connection/disconnection cycles");
}
