//! FNRDP's own RFC 1002 name responder. No SMB server or Samba dependency.
use crate::resolver::{encoded_name, read_name, word};
use std::{
    net::{IpAddr, Ipv4Addr, UdpSocket},
    time::{Duration, Instant},
};
fn answer(query: &[u8], hostname: &str, ip: Ipv4Addr) -> Option<Vec<u8>> {
    if query.len() > 512
        || word(query, 2)? & 0xf80f != 0
        || word(query, 4)? != 1
        || word(query, 6)? != 0
        || word(query, 8)? != 0
        || word(query, 10)? != 0
    {
        return None;
    }
    let mut cursor = 12;
    let name = read_name(query, &mut cursor)?;
    let kind = word(query, cursor)?;
    if word(query, cursor + 2)? != 1 || cursor + 4 != query.len() {
        return None;
    }
    let workstation = encoded_name(hostname)?;
    let mut server = workstation.clone();
    server[31] = b'C';
    server[32] = b'A'; // suffix 0x20
    let data = if kind == 0x20 && (name == workstation || name == server) {
        let mut data = vec![0, 0];
        data.extend(ip.octets());
        data
    } else if kind == 0x21 && name.len() == 34 && name[0] == 32 {
        let mut raw = [0u8; 16];
        for (index, pair) in name[1..33].chunks_exact(2).enumerate() {
            if !pair.iter().all(|c| (b'A'..=b'P').contains(c)) {
                return None;
            }
            raw[index] = (pair[0] - b'A') * 16 + (pair[1] - b'A');
        }
        if name != workstation && name != server && raw[0] != b'*' {
            return None;
        }
        let mut data = vec![2];
        for suffix in [0, 0x20] {
            let mut label = [b' '; 16];
            let host = hostname.to_ascii_uppercase();
            label[..host.len()].copy_from_slice(host.as_bytes());
            label[15] = suffix;
            data.extend(label);
            data.extend([0x04, 0]); // unique, active
        }
        data.extend([0; 46]); // No SMB adapter identity is exposed.
        data
    } else {
        return None;
    };
    let mut response = Vec::new();
    for field in [word(query, 0)?, 0x8500, 0, 1, 0, 0] {
        response.extend(field.to_be_bytes());
    }
    response.extend(name);
    response.extend(kind.to_be_bytes());
    response.extend(1u16.to_be_bytes());
    response.extend(if kind == 0x20 { 120u32 } else { 0 }.to_be_bytes());
    response.extend((data.len() as u16).to_be_bytes());
    response.extend(data);
    Some(response)
}
pub fn run() -> Result<(), String> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 137))
        .map_err(|e| format!("Cannot listen for NetBIOS names: {e}"))?;
    socket.set_ttl(1).map_err(|e| e.to_string())?;
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .map_err(|e| e.to_string())?;
    let mut window = Instant::now();
    let mut count = 0;
    let mut bytes = [0u8; 1024];
    loop {
        let (n, remote) = match socket.recv_from(&mut bytes) {
            Ok(v) => v,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        if window.elapsed() >= Duration::from_secs(1) {
            window = Instant::now();
            count = 0;
        }
        count += 1;
        if count > 100 || remote.port() == 0 || !remote.is_ipv4() {
            continue;
        }
        let host =
            std::fs::read_to_string("/proc/sys/kernel/hostname").map_err(|e| e.to_string())?;
        let host = host.trim().split('.').next().unwrap_or("");
        if !host.is_ascii() {
            continue;
        }
        // NetBIOS computer names are at most 15 ASCII characters.
        let host = &host[..host.len().min(15)];
        if encoded_name(host).is_none() {
            continue;
        }
        let route = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(|e| e.to_string())?;
        if route.connect(remote).is_err() {
            continue;
        }
        let Ok(local) = route.local_addr() else {
            continue;
        };
        let IpAddr::V4(ip) = local.ip() else {
            continue;
        };
        if let Some(reply) = answer(&bytes[..n], host, ip) {
            let _ = socket.send_to(&reply, remote);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn own_netbios_queries_and_malformed_packets() {
        let name = encoded_name("shy-pc").unwrap();
        let mut q = vec![0x12, 0x34, 1, 0x10, 0, 1, 0, 0, 0, 0, 0, 0];
        q.extend(&name);
        q.extend([0, 0x20, 0, 1]);
        let response = answer(&q, "shy-pc", Ipv4Addr::new(192, 168, 0, 24)).unwrap();
        assert_eq!(&response[..4], &[0x12, 0x34, 0x85, 0]);
        assert_eq!(&response[response.len() - 4..], &[192, 168, 0, 24]);
        assert!(answer(&q, "other-pc", Ipv4Addr::LOCALHOST).is_none());
        q[2] = 0x80;
        assert!(answer(&q, "shy-pc", Ipv4Addr::LOCALHOST).is_none());
        for n in 0..q.len() {
            assert!(answer(&q[..n], "shy-pc", Ipv4Addr::LOCALHOST).is_none());
        }
    }
}
