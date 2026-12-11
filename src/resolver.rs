//! System DNS first, then bounded RFC 1002 NetBIOS queries on local IPv4 LANs.
//! Uses standard UDP sockets and libc interface discovery; no helper or crate.
use crate::{crypto, endpoint};
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

pub fn resolve(value: &str) -> Result<String, String> {
    resolve_with_cancel(value, || false)
}

pub fn resolve_with_cancel(value: &str, cancelled: impl Fn() -> bool) -> Result<String, String> {
    let ep = endpoint(value)?;
    if ep.host.parse::<IpAddr>().is_ok() {
        return Ok(format!("{}\t{}\tIP address", ep.host, ep.port));
    }
    if (ep.host.as_str(), ep.port)
        .to_socket_addrs()
        .is_ok_and(|mut addrs| addrs.next().is_some())
    {
        return Ok(format!("{}\t{}\tSystem DNS", ep.host, ep.port));
    }
    if let Some(ip) = netbios(&ep.host, &cancelled) {
        return Ok(format!("{ip}\t{}\tWindows name (NetBIOS)", ep.port));
    }
    if cancelled() {
        return Err("Connection cancelled.".into());
    }
    Err(format!(
        "Could not find {}. Check the computer name, DNS, or LAN connection.",
        ep.host
    ))
}

pub(crate) fn encoded_name(host: &str) -> Option<Vec<u8>> {
    if host.is_empty()
        || host.len() > 15
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return None;
    }
    let mut name = [b' '; 16];
    name[..host.len()].copy_from_slice(host.to_ascii_uppercase().as_bytes());
    name[15] = 0; // Workstation name, matching Windows computer-name lookup.
    let mut encoded = vec![32];
    for c in name {
        encoded.extend_from_slice(&[b'A' + (c >> 4), b'A' + (c & 15)]);
    }
    encoded.push(0);
    Some(encoded)
}

fn query(id: u16, name: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(50);
    for field in [id, 0x0110, 1, 0, 0, 0] {
        packet.extend_from_slice(&field.to_be_bytes());
    }
    packet.extend_from_slice(name);
    packet.extend_from_slice(&[0, 0x20, 0, 1]); // NB, IN
    packet
}

pub(crate) fn word(packet: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        packet.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

// Expand only bounded, backwards-pointing DNS-style name compression. The
// returned wire name must match the exact name and suffix that we requested.
pub(crate) fn read_name(packet: &[u8], cursor: &mut usize) -> Option<Vec<u8>> {
    let mut position = *cursor;
    let mut jumped = false;
    let mut name = Vec::new();
    for _ in 0..128 {
        let length = *packet.get(position)?;
        if length & 0xc0 == 0xc0 {
            let target = usize::from(word(packet, position)? & 0x3fff);
            if target < 12 || target >= position {
                return None;
            }
            if !jumped {
                *cursor = position + 2;
                jumped = true;
            }
            position = target;
        } else {
            if length & 0xc0 != 0 || name.len() + usize::from(length) + 1 > 255 {
                return None;
            }
            name.push(length);
            position += 1;
            name.extend_from_slice(packet.get(position..position + usize::from(length))?);
            position += usize::from(length);
            if !jumped {
                *cursor = position;
            }
            if length == 0 {
                return Some(name);
            }
        }
    }
    None
}

fn response(packet: &[u8], id: u16, requested: &[u8]) -> Option<Ipv4Addr> {
    if word(packet, 0)? != id || word(packet, 2)? & 0xfa0f != 0x8000 {
        return None; // Wrong transaction, non-query response, failure or truncation.
    }
    let questions = word(packet, 4)?;
    let answers = word(packet, 6)?;
    if questions > 1 || !(1..=32).contains(&answers) {
        return None;
    }
    let mut cursor = 12;
    for _ in 0..questions {
        if read_name(packet, &mut cursor)? != requested
            || word(packet, cursor)? != 0x20
            || word(packet, cursor + 2)? != 1
        {
            return None;
        }
        cursor += 4;
    }
    for _ in 0..answers {
        let name = read_name(packet, &mut cursor)?;
        let kind = word(packet, cursor)?;
        let class = word(packet, cursor + 2)?;
        let length = usize::from(word(packet, cursor + 8)?);
        cursor += 10;
        let data = packet.get(cursor..cursor + length)?;
        cursor += length;
        if name != requested || kind != 0x20 || class != 1 || length == 0 || length % 6 != 0 {
            continue;
        }
        for entry in data.chunks_exact(6) {
            let ip = Ipv4Addr::new(entry[2], entry[3], entry[4], entry[5]);
            if entry[0] & 0x80 == 0 // A computer's unique name, not a workgroup.
                && !ip.is_unspecified() && !ip.is_broadcast()
                && !ip.is_multicast() && !ip.is_loopback()
            {
                return Some(ip);
            }
        }
    }
    None
}

fn netbios(host: &str, cancelled: &impl Fn() -> bool) -> Option<Ipv4Addr> {
    let name = encoded_name(host)?;
    if cancelled() {
        return None;
    }
    let id = u16::from_be_bytes(crypto::random::<2>().ok()?);
    let packet = query(id, &name);
    let sockets: Vec<_> = interfaces()
        .into_iter()
        .filter_map(|(local, broadcast)| {
            let socket = UdpSocket::bind((local, 0)).ok()?;
            socket.set_broadcast(true).ok()?;
            socket.set_nonblocking(true).ok()?;
            Some((socket, broadcast))
        })
        .collect();
    if sockets.is_empty() {
        return None;
    }
    let start = Instant::now();
    let mut buffer = [0; 2048];
    for attempt in 1..=3 {
        if cancelled() {
            return None;
        }
        for (socket, broadcast) in &sockets {
            let _ = socket.send_to(&packet, (*broadcast, 137));
        }
        let deadline = start + Duration::from_secs(attempt);
        while Instant::now() < deadline {
            if cancelled() {
                return None;
            }
            for (socket, _) in &sockets {
                // Cap each drain so unrelated traffic cannot defeat the deadline.
                for _ in 0..32 {
                    match socket.recv_from(&mut buffer) {
                        Ok((length, sender)) if sender.port() == 137 && sender.is_ipv4() => {
                            if let Some(ip) = response(&buffer[..length], id, &name) {
                                return Some(ip);
                            }
                        }
                        Ok(_) => {}
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            }
            std::thread::sleep(
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(20)),
            );
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn interfaces() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    use std::ffi::{c_char, c_int, c_uint, c_void};
    // Public libc getifaddrs ABI, including the ifa_ifu broadcast-address union.
    #[repr(C)]
    struct SockAddr {
        family: u16,
        port: u16,
        address: [u8; 4],
        padding: [u8; 8],
    }
    #[repr(C)]
    struct IfAddrs {
        next: *mut IfAddrs,
        name: *mut c_char,
        flags: c_uint,
        address: *const SockAddr,
        netmask: *const SockAddr,
        broadcast: *const SockAddr,
        data: *mut c_void,
    }
    unsafe extern "C" {
        fn getifaddrs(list: *mut *mut IfAddrs) -> c_int;
        fn freeifaddrs(list: *mut IfAddrs);
    }
    let mut head = std::ptr::null_mut();
    let mut result = Vec::new();
    // SAFETY: libc owns this list until freeifaddrs. SockAddr's IPv4 fields
    // are read only after checking AF_INET; flags exclude point-to-point unions.
    unsafe {
        if getifaddrs(&mut head) == 0 {
            let mut current = head;
            while let Some(interface) = current.as_ref() {
                if interface.flags & 0x0b == 0x03
                    && !interface.address.is_null()
                    && !interface.broadcast.is_null()
                    && (*interface.address).family == 2
                    && (*interface.broadcast).family == 2
                {
                    result.push((
                        Ipv4Addr::from((*interface.address).address),
                        Ipv4Addr::from((*interface.broadcast).address),
                    ));
                }
                current = interface.next;
            }
            freeifaddrs(head);
        }
    }
    result.sort_unstable();
    result.dedup();
    result
}

#[cfg(not(target_os = "linux"))]
fn interfaces() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    vec![(Ipv4Addr::UNSPECIFIED, Ipv4Addr::BROADCAST)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windows_reply() -> Vec<u8> {
        // Captured from the real Windows 10 VM, transaction 0x53a1.
        let hex = "53a18500000000010000000020454545464644454c464545504641434e454544474442454944414546454741410000200001000493e000060000c0a80057";
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn workstation_query_encoding_and_bounds() {
        let name = encoded_name("fred").unwrap();
        assert_eq!(&name[1..9], b"EGFCEFEE");
        assert_eq!(&name[9..31], b"CACACACACACACACACACACA");
        assert_eq!(&name[31..], b"AA\0");
        let packet = query(0x53a1, &name);
        assert_eq!(
            &packet[..12],
            &[0x53, 0xa1, 1, 0x10, 0, 1, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(packet.len(), 50);
        assert_eq!(&packet[46..], &[0, 32, 0, 1]);
        assert_eq!(
            encoded_name("desktop-d61h0ef"),
            encoded_name("DESKTOP-D61H0EF")
        );
        assert!(encoded_name("123456789012345").is_some());
        for invalid in [
            "",
            "1234567890123456",
            "pc.example.com",
            "café",
            "a b",
            "*",
            "a/b",
        ] {
            assert!(encoded_name(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn accepts_real_windows_reply_and_compressed_names() {
        let name = encoded_name("DESKTOP-D61H0EF").unwrap();
        let packet = windows_reply();
        let expected = Some(Ipv4Addr::new(192, 168, 0, 87));
        assert_eq!(response(&packet, 0x53a1, &name), expected);
        let mut compressed = packet[..12].to_vec();
        compressed[5] = 1;
        compressed.extend_from_slice(&name);
        compressed.extend_from_slice(&[0, 32, 0, 1]);
        compressed.extend_from_slice(&[0xc0, 12]);
        compressed.extend_from_slice(&packet[46..]);
        assert_eq!(response(&compressed, 0x53a1, &name), expected);
    }

    #[test]
    fn rejects_wrong_transactions_names_flags_and_addresses() {
        let name = encoded_name("DESKTOP-D61H0EF").unwrap();
        let packet = windows_reply();
        assert!(response(&packet, 0x53a2, &name).is_none());
        assert!(response(&packet, 0x53a1, &encoded_name("OTHER-PC").unwrap()).is_none());
        for flags in [0x0500u16, 0x8503, 0x8700, 0xad00] {
            let mut bad = packet.clone();
            bad[2..4].copy_from_slice(&flags.to_be_bytes());
            assert!(response(&bad, 0x53a1, &name).is_none());
        }
        for (index, value) in [(7, 0), (7, 33), (47, 0x21), (49, 2), (55, 7), (56, 0x80)] {
            let mut bad = packet.clone();
            bad[index] = value;
            assert!(response(&bad, 0x53a1, &name).is_none(), "index {index}");
        }
        for address in [
            [0, 0, 0, 0],
            [255, 255, 255, 255],
            [224, 0, 0, 1],
            [127, 0, 0, 1],
        ] {
            let mut bad = packet.clone();
            bad[58..62].copy_from_slice(&address);
            assert!(response(&bad, 0x53a1, &name).is_none());
        }
        for length in 0..packet.len() {
            assert!(response(&packet[..length], 0x53a1, &name).is_none());
        }
    }

    #[test]
    fn rejects_compression_cycles_and_out_of_bounds_names() {
        for packet in [vec![0xc0, 12], vec![0xc0, 255], vec![64, 0], vec![32, 65]] {
            let mut padded = vec![0; 12];
            padded.extend_from_slice(&packet);
            assert!(read_name(&padded, &mut 12).is_none());
        }
    }

    #[test]
    fn ip_dns_and_concise_failure_without_helpers() {
        assert_eq!(
            resolve("[2001:db8::1]:3390").unwrap(),
            "2001:db8::1\t3390\tIP address"
        );
        assert!(
            resolve("localhost:3391")
                .unwrap()
                .ends_with("3391\tSystem DNS")
        );
        assert_eq!(
            resolve("fnrdp-missing.invalid").unwrap_err(),
            "Could not find fnrdp-missing.invalid. Check the computer name, DNS, or LAN connection."
        );
        assert!(netbios("DESKTOP-D61H0EF", &|| true).is_none());
    }

    #[test]
    fn parser_never_panics_on_packet_noise() {
        let name = encoded_name("DESKTOP-D61H0EF").unwrap();
        let mut seed = 0x51b7u32;
        for length in 0..2048 {
            let mut packet = vec![0; length];
            for byte in &mut packet {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                *byte = seed as u8;
            }
            let _ = response(&packet, 0x53a1, &name);
        }
    }
}
