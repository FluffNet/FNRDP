//! Standalone, standard-library-only RDP security negotiation probe.
//! This measures the server's selection, not successful authentication.
//! rustc --edition=2024 tests/negotiation_probe.rs -o negotiation-probe
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

fn name(protocol: u32) -> &'static str {
    match protocol {
        0 => "Legacy RDP",
        1 => "TLS",
        2 => "NLA",
        8 => "Extended NLA",
        _ => "Other",
    }
}

fn request(protocols: Option<u32>) -> Vec<u8> {
    let mut packet = vec![3, 0, 0, 11, 6, 0xe0, 0, 0, 0, 0, 0];
    if let Some(protocols) = protocols {
        packet[3] = 19;
        packet[4] = 14;
        packet.extend_from_slice(&[1, 0, 8, 0]);
        packet.extend_from_slice(&protocols.to_le_bytes());
    }
    packet
}

fn response(packet: &[u8]) -> io::Result<String> {
    let bad = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Malformed X.224 negotiation response",
        )
    };
    if packet.len() < 11
        || packet[0..2] != [3, 0]
        || packet[5] != 0xd0
        || usize::from(u16::from_be_bytes([packet[2], packet[3]])) != packet.len()
        || usize::from(packet[4]) + 5 != packet.len()
    {
        return Err(bad());
    }
    if packet.len() == 11 {
        return Ok("selected=0 (Legacy RDP); no negotiation data".into());
    }
    if packet.len() != 19 || packet[13..15] != [8, 0] {
        return Err(bad());
    }
    let value = u32::from_le_bytes(packet[15..19].try_into().unwrap());
    match packet[11] {
        2 => Ok(format!(
            "selected={value} ({}); flags={:#04x}",
            name(value),
            packet[12]
        )),
        3 => Ok(format!(
            "rejected={value} ({})",
            match value {
                1 => "TLS required",
                2 => "TLS not allowed",
                3 => "Server has no TLS certificate",
                4 => "Inconsistent flags",
                5 => "NLA required",
                6 => "TLS with user authentication required",
                _ => "Other failure",
            }
        )),
        _ => Err(bad()),
    }
}

fn probe(host: &str, offered: Option<u32>) -> io::Result<String> {
    let address = host
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No address"))?;
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(5))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(&request(offered))?;
    let mut header = [0; 4];
    stream.read_exact(&mut header)?;
    let length = usize::from(u16::from_be_bytes([header[2], header[3]]));
    if !(11..=256).contains(&length) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid TPKT size",
        ));
    }
    let mut packet = vec![0; length];
    packet[..4].copy_from_slice(&header);
    stream.read_exact(&mut packet[4..])?;
    response(&packet)
}

fn main() {
    for host in std::env::args().skip(1) {
        for offered in [Some(11), Some(3), Some(1), Some(0), None] {
            let label =
                offered.map_or_else(|| "absent (old client)".into(), |v| format!("{v:#04x}"));
            match probe(&host, offered) {
                Ok(result) => println!("{host}: offered={label}; {result}"),
                Err(error) => println!("{host}: offered={label}; error={error}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_selection_rejection_and_old_server_confirmation() {
        for value in [0u32, 1, 2, 8] {
            let mut packet = vec![3, 0, 0, 19, 14, 0xd0, 0, 0, 0, 0, 0, 2, 3, 8, 0];
            packet.extend(value.to_le_bytes());
            assert!(response(&packet).unwrap().contains(name(value)));
            packet[11] = 3;
            assert!(response(&packet).unwrap().starts_with("rejected="));
            packet[13] = 7;
            assert!(response(&packet).is_err());
        }
        assert!(
            response(&[3, 0, 0, 11, 6, 0xd0, 0, 0, 0, 0, 0])
                .unwrap()
                .contains("Legacy")
        );
        assert!(response(&[3, 0, 0, 11]).is_err());
    }
}
