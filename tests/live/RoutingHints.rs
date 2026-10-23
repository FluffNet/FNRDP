//! Standard-library live routing regression. No credentials or desktop access.
//! rustc --edition=2024 tests/live/RoutingHints.rs -o /tmp/fnrdp-routing-hints
//! /tmp/fnrdp-routing-hints HOST:3389 REAL_ACCOUNT STALE_ACCOUNT
use std::{io::{Read, Write}, net::TcpStream, time::Duration};

fn negotiate(address: &str, cookie: &str) -> std::io::Result<Vec<u8>> {
    let mut packet = vec![3, 0, 0, 0, 0, 0xe0, 0, 0, 0, 0, 0];
    packet.extend_from_slice(cookie.as_bytes());
    packet.extend_from_slice(&[1, 0, 8, 0, 3, 0, 0, 0]);
    let length = packet.len();
    packet[2..4].copy_from_slice(&(length as u16).to_be_bytes());
    packet[4] = (length - 5) as u8;
    let mut socket = TcpStream::connect(address)?;
    socket.set_read_timeout(Some(Duration::from_secs(12)))?;
    socket.set_write_timeout(Some(Duration::from_secs(3)))?;
    socket.write_all(&packet)?;
    let mut header = [0; 4];
    socket.read_exact(&mut header)?;
    let length = u16::from_be_bytes([header[2], header[3]]) as usize;
    if header[..2] != [3, 0] || !(11..=256).contains(&length) {
        return Err(std::io::Error::other("Invalid negotiation reply"));
    }
    let mut reply = vec![0; length];
    reply[..4].copy_from_slice(&header);
    socket.read_exact(&mut reply[4..])?;
    Ok(reply)
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert_eq!(args.len(), 4, "Expected HOST:PORT REAL_ACCOUNT STALE_ACCOUNT");
    let correct = format!("Cookie: mstshash={}\r\n", args[2]);
    let stale = format!("Cookie: mstshash={}\r\n", args[3]);
    let expected = negotiate(&args[1], &correct).expect("Correct hint must negotiate");
    assert_eq!(expected.get(11), Some(&2), "Server must accept security negotiation");
    for _ in 0..12 {
        for cookie in [&stale, &correct, ""] {
            std::thread::sleep(Duration::from_millis(250));
            assert_eq!(negotiate(&args[1], cookie).unwrap(), expected);
        }
    }
    std::thread::sleep(Duration::from_secs(1));
    let explicit = format!("Cookie: msts=FNRDP:{}\r\n", args[3]);
    assert!(negotiate(&args[1], &explicit).is_err(), "Explicit unavailable account must not fall back");
    assert_eq!(negotiate(&args[1], &correct).unwrap(), expected);
    println!("36 alternating stale/correct/absent hints passed; explicit unavailable account rejected; listener remained usable");
}
