//! Reachability and an unauthenticated RDP negotiation before asking for secrets.
use crate::{config, endpoint, get, resolver};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

pub fn check(input: &str, cancelled: impl Fn() -> bool) -> Result<(), String> {
    let options = config(input)?;
    let computer = get(&options, "computer", "");
    let gateway = get(&options, "gateway", "");
    let resolved = if gateway.is_empty() {
        resolver::resolve_with_cancel(computer, &cancelled)?
    } else {
        let mut ep = endpoint(gateway)?;
        let explicit_port = if gateway.starts_with('[') {
            !gateway.ends_with(']')
        } else {
            gateway.matches(':').count() == 1
        };
        if !explicit_port {
            ep.port = 443;
        }
        format!("{}\t{}", ep.host, ep.port)
    };
    let parts: Vec<_> = resolved.split('\t').collect();
    let port = parts[1].parse::<u16>().map_err(|_| "Invalid port.")?;
    let addresses: Vec<_> = (parts[0], port)
        .to_socket_addrs()
        .map_err(|_| {
            format!(
                "Could not find {}. Check the computer name or DNS.",
                if gateway.is_empty() {
                    computer
                } else {
                    gateway
                }
            )
        })?
        .take(8)
        .collect();
    let deadline = Instant::now() + Duration::from_secs(5);
    for address in addresses {
        if cancelled() {
            return Err("Connection cancelled.".into());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let Ok(mut stream) =
            TcpStream::connect_timeout(&address, remaining.min(Duration::from_millis(1200)))
        else {
            continue;
        };
        if !gateway.is_empty() {
            // The destination behind an RD Gateway can only be checked after
            // authenticating to that gateway. Check its HTTPS transport here.
            return Ok(());
        }
        let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
        let request = [
            3, 0, 0, 19, 14, 0xe0, 0, 0, 0, 0, 0, 1, 0, 8, 0, 11, 0, 0, 0,
        ];
        if stream.write_all(&request).is_err() {
            continue;
        }
        let mut header = [0; 4];
        if read(&mut stream, &mut header, deadline, &cancelled).is_err() || header[..2] != [3, 0] {
            continue;
        }
        let length = usize::from(u16::from_be_bytes([header[2], header[3]]));
        if !(11..=4096).contains(&length) {
            continue;
        }
        let mut packet = vec![0; length];
        packet[..4].copy_from_slice(&header);
        if read(&mut stream, &mut packet[4..], deadline, &cancelled).is_ok() && rdp_confirm(&packet)
        {
            return Ok(());
        }
    }
    if cancelled() {
        return Err("Connection cancelled.".into());
    }
    Err(if gateway.is_empty() {
        format!(
            "Could not connect to {computer}. Check that the computer is on and Remote Desktop is enabled."
        )
    } else {
        format!(
            "Could not connect to the gateway {gateway}. Check the gateway address and network connection."
        )
    })
}

fn read(
    stream: &mut TcpStream,
    mut output: &mut [u8],
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
) -> Result<(), ()> {
    while !output.is_empty() && Instant::now() < deadline && !cancelled() {
        match stream.read(output) {
            Ok(0) => return Err(()),
            Ok(length) => output = &mut output[length..],
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::Interrupted | ErrorKind::WouldBlock | ErrorKind::TimedOut
                ) => {}
            Err(_) => return Err(()),
        }
    }
    if output.is_empty() { Ok(()) } else { Err(()) }
}

fn rdp_confirm(packet: &[u8]) -> bool {
    if packet.len() < 11 || packet[4] as usize + 5 != packet.len() || packet[5] != 0xd0 {
        return false;
    }
    // Legacy RDP may omit negotiation data. Modern servers select exactly one
    // protocol, or report a negotiation failure that must precede credentials.
    packet.len() == 11
        || (packet.len() == 19
            && packet[11] == 2
            && packet[13..15] == [8, 0]
            && matches!(
                u32::from_le_bytes(packet[15..19].try_into().unwrap()),
                0 | 1 | 2 | 8
            ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    #[test]
    fn only_rdp_services_pass_before_credentials() {
        for valid in [true, false] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 19];
                stream.read_exact(&mut request).unwrap();
                assert_eq!(request[5], 0xe0);
                assert_eq!(request[15], 11);
                let reply = if valid {
                    vec![3, 0, 0, 19, 14, 0xd0, 0, 0, 0, 0, 0, 2, 0, 8, 0, 2, 0, 0, 0]
                } else {
                    b"HTTP/1.1 200 OK\r\n\r\n".to_vec()
                };
                stream.write_all(&reply).unwrap();
            });
            assert_eq!(
                check(&format!("computer\t{address}\n"), || false).is_ok(),
                valid
            );
            server.join().unwrap();
        }
    }
    #[test]
    fn rejects_closed_ports_and_honors_cancellation() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        assert!(check(&format!("computer\t{address}\n"), || false).is_err());
        assert_eq!(
            check(&format!("computer\t{address}\n"), || true).unwrap_err(),
            "Connection cancelled."
        );
    }
}
