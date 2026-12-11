//! Observe only the disposable Win10 stress test's numbered clipboard markers.
//! Ignores unrelated clipboard content and never records it.
use fnrdp_core::host::desktop::clipboard::Clipboard;
use std::{collections::BTreeSet, time::{Duration, Instant}};
fn main() {
    let wanted = std::env::args().nth(1).unwrap().parse::<u32>().unwrap();
    let mut clipboard = Clipboard::new().unwrap();
    let mut received = BTreeSet::new();
    let started = Instant::now();
    while received.len() < wanted as usize && started.elapsed() < Duration::from_secs(240) {
        if let Some(content) = clipboard.poll() {
            if let Some(bytes) = content.get("text/plain;charset=utf-8").or_else(|| content.get("text/plain")) {
                if let Ok(text) = std::str::from_utf8(bytes) {
                    if let Some(number) = text.strip_prefix("FNRDP-Win10-stress-").and_then(|s|s.lines().next()).and_then(|s|s.parse::<u32>().ok()) {
                        if (1..=wanted).contains(&number) && text.contains("שלום") && text.contains("second line") {
                            if received.insert(number) { println!("PASS clipboard marker {number}"); }
                        }
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(received.len(), wanted as usize, "Missing reconnect clipboard markers: {received:?}");
    println!("PASS {wanted} real Windows reconnects with Unicode/multiline clipboard delivery");
}
