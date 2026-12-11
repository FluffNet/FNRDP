//! Native Wayland drag relay integration probe. Uses KWin input, not evdev.
#![allow(dead_code)]
// Build the core first, then pass -C panic=abort --extern fnrdp_core=.../libfnrdp_core.rlib.
use fnrdp_core::host::desktop;
use std::{process::Command, thread, time::Duration};
fn main() {
    let a = std::env::args().skip(1).collect::<Vec<_>>();
    if a[0] == "--virtual-monitor" {
        let mut desktop = desktop::Desktop::connect().unwrap();
        let node = desktop
            .stream(
                0,
                0,
                a[2].parse().unwrap(),
                a[3].parse().unwrap(),
                Some(&a[1]),
            )
            .unwrap();
        println!("Created QA monitor {}, node {node}", a[1]);
        thread::sleep(Duration::from_secs(a[4].parse().unwrap()));
        return;
    }
    if a[0] == "--outputs" {
        let changes = a[1..]
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let parts = value.split(',').collect::<Vec<_>>();
                (
                    parts[0].to_owned(),
                    parts[1] != "off",
                    parts[1].parse().unwrap_or(0),
                    parts[2].parse().unwrap(),
                    Some(1.0),
                    (index + 1) as u32,
                )
            })
            .collect::<Vec<_>>();
        desktop::outputs::apply(&changes).unwrap();
        return;
    }
    if a[0] == "--click" || a[0] == "--move" {
        let desktop = desktop::Desktop::connect().unwrap();
        let x = a[1].parse().unwrap();
        let y = a[2].parse().unwrap();
        desktop.mouse(0x0800, x, y);
        thread::sleep(Duration::from_millis(100));
        if a[0] == "--move" { return; }
        desktop.mouse(0x9000, x, y);
        thread::sleep(Duration::from_millis(100));
        desktop.mouse(0x1000, x, y);
        thread::sleep(Duration::from_millis(100));
        return;
    }
    let x = a[0].parse::<u16>().unwrap();
    let y = a[1].parse::<u16>().unwrap();
    let mut relay = Command::new("/usr/lib/qt6/bin/qml")
        .arg(&a[2])
        .arg("--")
        .arg("--fnrdp-uris")
        .args(&a[3..])
        .spawn()
        .unwrap();
    thread::sleep(Duration::from_millis(1200));
    let desktop = desktop::Desktop::connect().unwrap();
    desktop.mouse(0x0800, 1, 1);
    thread::sleep(Duration::from_millis(100));
    desktop.mouse(0x9000, 1, 1);
    thread::sleep(Duration::from_millis(500));
    desktop.mouse(0x0800, x + 2, y);
    thread::sleep(Duration::from_millis(300));
    desktop.mouse(0x1000, x + 2, y);
    thread::sleep(Duration::from_millis(200));
    println!("Native drag relay exited: {}", relay.wait().unwrap());
}
