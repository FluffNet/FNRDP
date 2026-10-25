//! Live Wayland regression for launcher restoration after a real RDP session.
//! Env: FNRDP_TEST_CLIENT_SSH, FNRDP_TEST_CLIENT_SOCKET (optional),
//! FNRDP_TEST_AGENT and FNRDP_TEST_ROOT. Args: RDP host and user; password on stdin.
//! Run against an isolated, already-running --ui-agent instance.
//! Add --endings to check failed startup and real server-initiated endings,
//! or --dialog-ending to check remote ending while session dialogs are open.
//! That mode also requires FNRDP_TEST_SERVER_SSH and optional *_SERVER_SOCKET.
//! It creates/stops only fnrdp-launcher-end.service, on server port 3391.
#[path = "../../src/json.rs"]
#[allow(dead_code)] // The standalone runner uses only part of the shared JSON API.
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
fn wait_ended() -> J {
    // FreeRDP's three automatic recovery attempts include connection waits.
    let deadline = Instant::now() + Duration::from_secs(75);
    loop {
        let s = action("snapshot")["snapshot"].clone();
        if !s["launcher"]["connectedView"].bool()
            && matches!(s["state"].str(), "error" | "disconnected")
        {
            thread::sleep(Duration::from_millis(800));
            return action("snapshot")["snapshot"].clone();
        }
        assert!(
            Instant::now() < deadline,
            "Terminal state did not restore launcher"
        );
    }
}
fn check_restored(label: &str, before: &J, after: &J) {
    for key in ["width", "height"] {
        assert_eq!(after[key], before[key], "{label}: wrong {key}");
    }
    assert_eq!(
        after["launcher"]["expanded"], before["launcher"]["expanded"],
        "{label}: lost expanded layout"
    );
    assert_eq!(
        after["launcher"]["tab"].int(),
        0,
        "{label}: Computer page not restored"
    );
    if !opened("connectionErrorDialog") {
        assert!(
            after["launcher"]["computerFocused"].bool(),
            "{label}: Computer editor not focused"
        );
    }
    assert_eq!(
        after["launcher"]["visibility"].int(),
        2,
        "{label}: not a normal window"
    );
    assert_eq!(
        after["position"]["screen"], before["position"]["screen"],
        "{label}: screen lost"
    );
    assert_eq!(
        after["launcher"]["saved"],
        J::Null,
        "{label}: stale launcher snapshot"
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
        "PASS {label}: {}x{}, tab {}, state {}; position before={} after={}",
        after["width"].int(),
        after["height"].int(),
        after["launcher"]["tab"].int(),
        after["state"].str(),
        before["position"].encode(),
        after["position"].encode()
    );
}
fn layout(expanded: bool) -> J {
    if action("snapshot")["snapshot"]["launcher"]["expanded"].bool() != expanded {
        click("optionsButton");
    }
    agent(J::obj([
        ("action", "tab".into()),
        ("index", (if expanded { 4 } else { 0 }).into()),
    ]));
    thread::sleep(Duration::from_millis(300));
    action("snapshot")["snapshot"].clone()
}
fn server(command: &str) {
    let mut ssh = Command::new("ssh");
    if let Ok(socket) = std::env::var("FNRDP_TEST_SERVER_SOCKET") {
        ssh.args(["-S", &socket]);
    }
    let out = ssh
        .args([
            "-o",
            "BatchMode=yes",
            &std::env::var("FNRDP_TEST_SERVER_SSH").unwrap(),
            command,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "Disposable server command failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
fn start_server() {
    server(
        "systemctl --user stop fnrdp-launcher-end.service 2>/dev/null || true\nsystemd-run --user --unit fnrdp-launcher-end --collect --property=TimeoutStopSec=15s /usr/bin/krdpserver --port 3391 --plasma --monitor 0 --mode SharedAccess",
    );
    thread::sleep(Duration::from_millis(500));
}
fn endings(host: &str, user: &str, secret: &str) {
    assert!(
        host.ends_with(":3391"),
        "Use only the disposable port-3391 endpoint"
    );
    option("screenMode", "2");
    // Verify an unavailable endpoint before a desktop has ever been shown.
    for expanded in [false, true] {
        option("computer", "127.0.0.1:9");
        option("username", user);
        let before = layout(expanded);
        click("connectButton");
        let after = wait_ended();
        assert_eq!(
            after["state"].str(),
            "error",
            "Unreachable startup must fail"
        );
        check_restored(
            if expanded {
                "expanded failed startup"
            } else {
                "compact failed startup"
            },
            &before,
            &after,
        );
        if opened("connectionErrorDialog") {
            agent(J::obj([
                ("action", "close".into()),
                ("name", "connectionErrorDialog".into()),
            ]));
        }
    }
    option("computer", host);
    option("username", user);
    // Establish the disposable endpoint's account row before size comparisons.
    start_server();
    connect(secret);
    action("disconnect");
    wait_ended();
    for (abrupt, reconnect) in [(false, false), (true, false), (true, true)] {
        for expanded in [false, true] {
            option("reconnect", if reconnect { "1" } else { "0" });
            start_server();
            let before = layout(expanded);
            connect(secret);
            assert!(
                action("snapshot")["snapshot"]["fullscreen"].bool(),
                "Test session did not enter fullscreen"
            );
            server(if abrupt {
                "systemctl --user kill --signal=KILL fnrdp-launcher-end.service"
            } else {
                "systemctl --user stop fnrdp-launcher-end.service"
            });
            let after = wait_ended();
            let label = match (abrupt, reconnect, expanded) {
                (false, _, false) => "compact remote shutdown",
                (false, _, true) => "expanded remote shutdown",
                (true, false, false) => "compact abrupt transport failure",
                (true, false, true) => "expanded abrupt transport failure",
                (true, true, false) => "compact automatic recovery failure",
                (true, true, true) => "expanded automatic recovery failure",
            };
            check_restored(label, &before, &after);
            if opened("connectionErrorDialog") {
                agent(J::obj([
                    ("action", "close".into()),
                    ("name", "connectionErrorDialog".into()),
                ]));
            }
        }
    }
    println!(
        "PASS eight startup-failure / server-ending cases; no client disconnect used in ending cases"
    );
}
fn dialog_ending(host: &str, secret: &str) {
    assert!(
        host.ends_with(":3391"),
        "Use only the disposable port-3391 endpoint"
    );
    option("screenMode", "2");
    for (name, command, label) in [
        (
            "connectionInformationDialog",
            "info",
            "remote shutdown with information open",
        ),
        (
            "quickSettingsDialog",
            "quick",
            "remote shutdown with quick settings open",
        ),
        (
            "disconnectDialog",
            "confirmation",
            "remote shutdown with disconnect confirmation open",
        ),
    ] {
        let before = layout(false);
        start_server();
        connect(secret);
        if command == "confirmation" {
            agent(J::obj([
                ("action", "confirmation".into()),
                ("enabled", true.into()),
            ]));
            click("connectionBarDisconnectButton");
        } else {
            action(command);
        }
        assert!(opened(name), "Session dialog did not open: {name}");
        server("systemctl --user stop fnrdp-launcher-end.service");
        let after = wait_ended();
        check_restored(label, &before, &after);
        assert!(
            !opened(name),
            "Session dialog remained open over the launcher: {name}"
        );
        if opened("connectionErrorDialog") {
            agent(J::obj([
                ("action", "close".into()),
                ("name", "connectionErrorDialog".into()),
            ]));
        }
    }
    println!("PASS three session dialogs dismissed on remote endings");
}
fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    assert!(
        args.len() == 3
            || args.len() == 4 && ["--endings", "--dialog-ending"].contains(&args[3].as_str()),
        "Usage: launcher-restore RDP_HOST USER [--endings|--dialog-ending] < password"
    );
    let mut secret = String::new();
    io::stdin().read_to_string(&mut secret).unwrap();
    let secret = secret.trim_end_matches(['\r', '\n']);
    option("computer", &args[1]);
    option("username", &args[2]);
    option("useMultimon", "0");
    option("reconnect", "0");
    if args.len() == 4 {
        if args[3] == "--dialog-ending" {
            dialog_ending(&args[1], secret);
        } else {
            endings(&args[1], &args[2], secret);
        }
        return;
    }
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
        check_restored(label, &before, &after);
    }
    println!("PASS four real connection/disconnection cycles");
}
