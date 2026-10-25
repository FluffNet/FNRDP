//! Isolated multi-radio integration probe. Run only inside an authorized VM
//! network namespace with a private system bus, a single-channel hwsim AP and
//! fnqa1/fnqa2 associated using distinct explicit bgscan settings. Never point
//! this fixture at a user's real network. See network_scans.sh.
use std::{
    ffi::{CString, c_char, c_void},
    fs,
    process::{Child, Command, Stdio},
    ptr, thread,
    time::{Duration, Instant},
};
#[link(name = "dbus-1")]
unsafe extern "C" {
    fn dbus_bus_get_private(k: i32, e: *mut c_void) -> *mut c_void;
    fn dbus_connection_set_exit_on_disconnect(b: *mut c_void, v: i32);
    fn dbus_connection_close(b: *mut c_void);
    fn dbus_connection_unref(b: *mut c_void);
    fn dbus_message_new_method_call(
        d: *const c_char,
        p: *const c_char,
        i: *const c_char,
        m: *const c_char,
    ) -> *mut c_void;
    fn dbus_message_append_args(m: *mut c_void, t: i32, ...) -> i32;
    fn dbus_connection_send_with_reply_and_block(
        b: *mut c_void,
        m: *mut c_void,
        t: i32,
        e: *mut c_void,
    ) -> *mut c_void;
    fn dbus_message_get_type(m: *mut c_void) -> i32;
    fn dbus_message_unref(m: *mut c_void);
}
struct Bus(*mut c_void);
impl Bus {
    fn open() -> Self {
        unsafe {
            let b = dbus_bus_get_private(1, ptr::null_mut());
            assert!(!b.is_null());
            dbus_connection_set_exit_on_disconnect(b, 0);
            Self(b)
        }
    }
    fn set(&self, on: bool) -> bool {
        unsafe {
            let n = CString::new("com.flufflinux.FNRDP.Network").unwrap();
            let p = CString::new("/com/flufflinux/FNRDP/Network").unwrap();
            let m = CString::new("SetRemoteDesktopFocused").unwrap();
            let q = dbus_message_new_method_call(n.as_ptr(), p.as_ptr(), n.as_ptr(), m.as_ptr());
            assert!(!q.is_null());
            let v = i32::from(on);
            assert_ne!(dbus_message_append_args(q, b'b' as i32, &v, 0), 0);
            let r = dbus_connection_send_with_reply_and_block(self.0, q, 1000, ptr::null_mut());
            dbus_message_unref(q);
            if r.is_null() {
                return false;
            }
            let good = dbus_message_get_type(r) == 2;
            dbus_message_unref(r);
            good
        }
    }
}
impl Drop for Bus {
    fn drop(&mut self) {
        unsafe {
            dbus_connection_close(self.0);
            dbus_connection_unref(self.0);
        }
    }
}
fn cli(iface: &str, args: &[&str]) -> String {
    let o = Command::new("wpa_cli")
        .args(["-s", "/run/fnrdp-network", "-i", iface])
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success());
    String::from_utf8(o.stdout).unwrap().trim().into()
}
fn network(i: &str) -> String {
    cli(i, &["list_networks"])
        .lines()
        .nth(1)
        .and_then(|l| l.split_whitespace().next())
        .unwrap_or("0")
        .into()
}
fn value(i: &str) -> String {
    cli(i, &["get_network", &network(i), "bgscan"])
}
fn wait(label: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "timeout: {label}, radio1={}, radio2={}",
            value("fnqa1"),
            value("fnqa2")
        );
        thread::sleep(Duration::from_millis(30));
    }
    println!("PASS {label} ({:.3}s)", t.elapsed().as_secs_f64());
}
fn start(path: &str) -> Child {
    let c = Command::new(path)
        .arg("--network-session")
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    thread::sleep(Duration::from_millis(200));
    c
}
fn globals(args: &[&str]) -> String {
    let o = Command::new("wpa_cli")
        .args(["-g", "/run/fnrdp-radio-qa/global"])
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success());
    String::from_utf8(o.stdout).unwrap().trim().into()
}
fn ticks(pid: u32) -> u64 {
    let s = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    s.split_whitespace()
        .skip(13)
        .take(2)
        .map(|v| v.parse::<u64>().unwrap())
        .sum()
}
fn main() {
    let arguments = std::env::args().collect::<Vec<_>>();
    if arguments.get(1).is_some_and(|v| v == "--deny") {
        assert!(
            !Bus::open().set(true),
            "Inactive caller unexpectedly authorized"
        );
        println!("PASS inactive caller denied");
        return;
    }
    if arguments.get(1).is_some_and(|v| v == "--lease") {
        let bus = Bus::open();
        for _ in 0..12 {
            assert!(bus.set(true), "Active caller focus lease rejected");
            println!("Lease renewed");
            thread::sleep(Duration::from_secs(5));
        }
        return;
    }
    let host = arguments
        .get(1)
        .expect("Pass the candidate fnrdp-host path");
    let original1 = "\"simple:30:-70:86400\"";
    let original2 = "\"simple:40:-70:86400\"";
    assert_eq!(value("fnqa1"), original1);
    assert_eq!(value("fnqa2"), original2);
    let mut helper = start(host);
    let b = Bus::open();
    wait("helper method ready", || b.set(false));
    let t = Instant::now();
    assert!(b.set(true));
    assert!(
        t.elapsed() < Duration::from_millis(500),
        "focus ack delayed"
    );
    wait("two adapters paused independently", || {
        value("fnqa1") == "\"\"" && value("fnqa2") == "\"\""
    });
    assert!(b.set(false));
    wait("exact originals restored on focus loss", || {
        value("fnqa1") == original1 && value("fnqa2") == original2
    });
    for _ in 0..12 {
        assert!(b.set(true));
        wait("rapid focus gained", || value("fnqa1") == "\"\"");
        assert!(b.set(false));
        wait("rapid focus lost", || value("fnqa1") == original1);
    }
    let c = Bus::open();
    assert!(b.set(true));
    assert!(c.set(true));
    assert!(b.set(false));
    thread::sleep(Duration::from_millis(400));
    assert_eq!(value("fnqa1"), "\"\"");
    drop(c);
    wait("last client owner disappearing restores both", || {
        value("fnqa1") == original1 && value("fnqa2") == original2
    });
    assert!(b.set(true));
    wait("pause before adapter disconnect", || {
        value("fnqa2") == "\"\""
    });
    assert_eq!(cli("fnqa2", &["disconnect"]), "OK");
    wait(
        "disconnected adapter restores while other stays paused",
        || value("fnqa2") == original2 && value("fnqa1") == "\"\"",
    );
    assert_eq!(cli("fnqa2", &["reconnect"]), "OK");
    wait("reconnected adapter paused by notification", || {
        value("fnqa2") == "\"\""
    });
    assert_eq!(globals(&["interface_remove", "fnqa2"]), "OK");
    thread::sleep(Duration::from_millis(300));
    assert_eq!(
        globals(&[
            "interface_add",
            "fnqa2",
            "/run/fnrdp-radio-qa/sta2.conf",
            "nl80211",
            "/run/wpa_supplicant"
        ]),
        "OK"
    );
    wait("hotplug adapter gets its own fresh original", || {
        value("fnqa2") == "\"\""
    });
    assert_eq!(
        fs::read_to_string("/run/fnrdp-network/paused.json")
            .unwrap()
            .matches("\"interface\"")
            .count(),
        2,
        "obsolete network journal entry retained"
    );
    assert!(b.set(false));
    wait("hotplug originals restored", || {
        value("fnqa2") == original2 && value("fnqa1") == original1
    });
    assert!(b.set(true));
    wait("pause before physical adapter replacement", || {
        value("fnqa2") == "\"\""
    });
    let phy = fs::read_link("/sys/class/net/fnqa2/phy80211")
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(globals(&["interface_remove", "fnqa2"]), "OK");
    assert!(
        Command::new("iw")
            .args(["dev", "fnqa2", "del"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("iw")
            .args(["phy", &phy, "interface", "add", "fnqa2", "type", "managed"])
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(
        globals(&[
            "interface_add",
            "fnqa2",
            "/run/fnrdp-radio-qa/sta2.conf",
            "nl80211",
            "/run/wpa_supplicant"
        ]),
        "OK"
    );
    wait(
        "replaced adapter with new ifindex pauses on connection",
        || value("fnqa2") == "\"\"",
    );
    assert!(b.set(false));
    wait("replacement uses its own original", || {
        value("fnqa2") == original2 && value("fnqa1") == original1
    });
    assert!(b.set(true));
    wait("pause before helper crash", || value("fnqa1") == "\"\"");
    helper.kill().unwrap();
    helper.wait().unwrap();
    assert!(
        fs::read_to_string("/run/fnrdp-network/paused.json")
            .unwrap()
            .contains("simple:30")
    );
    helper = start(host);
    wait("helper crash journal recovery", || {
        value("fnqa1") == original1 && value("fnqa2") == original2
    });
    assert!(b.set(true));
    wait("pause before explicit stop restoration", || {
        value("fnqa1") == "\"\""
    });
    helper.kill().unwrap();
    helper.wait().unwrap();
    assert!(
        Command::new(host)
            .arg("--restore-network-scans")
            .status()
            .unwrap()
            .success()
    );
    wait("stop-post restores after hard kill", || {
        value("fnqa1") == original1 && value("fnqa2") == original2
    });
    helper = start(host);
    assert!(b.set(true));
    wait("pause before steady renewals", || value("fnqa1") == "\"\"");
    let before = ticks(helper.id());
    let mut longest = Duration::ZERO;
    for _ in 0..3 {
        thread::sleep(Duration::from_secs(5));
        let t = Instant::now();
        assert!(b.set(true));
        longest = longest.max(t.elapsed());
    }
    println!(
        "PASS steady keepalive: max round trip {:.3}ms, helper CPU {} scheduler ticks in 15 seconds",
        longest.as_secs_f64() * 1000.,
        ticks(helper.id()) - before
    );
    assert!(b.set(true));
    wait("pause before expiry", || value("fnqa1") == "\"\"");
    println!("Waiting for stale lease expiry with connection still open");
    thread::sleep(Duration::from_secs(16));
    wait("stale keepalive expires without client cleanup", || {
        value("fnqa1") == original1 && value("fnqa2") == original2
    });
    assert_eq!(
        fs::read_to_string("/run/fnrdp-network/paused.json").unwrap(),
        "[]"
    );
    helper.kill().unwrap();
    helper.wait().unwrap();
    println!("ALL REAL RADIO INTEGRATION CASES PASSED");
}
