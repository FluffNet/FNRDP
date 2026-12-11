//! Bounded, unprivileged network measurements independent of graphics dispatch.
use std::{
    net::{IpAddr, SocketAddr, TcpStream},
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    time::{Duration, Instant},
};

type Reply = (SocketAddr, Instant, Option<i32>, bool);

#[derive(Default)]
pub struct Probe {
    sender: Option<SyncSender<(SocketAddr, bool)>>,
    receiver: Option<Receiver<Reply>>,
    latest: Option<Reply>,
    pending: bool,
    started: bool,
    requested: Option<(SocketAddr, Instant)>,
}
impl Probe {
    pub fn sample(&mut self, peer: SocketAddr, allow_handshake: bool) -> Option<i32> {
        if !self.started {
            self.started = true;
            let (sender, requests) = sync_channel::<(SocketAddr, bool)>(1);
            let (results, receiver) = sync_channel(1);
            if std::thread::Builder::new()
                .name("fnrdp-ping".into())
                .spawn(move || {
                    while let Ok((peer, allow_handshake)) = requests.recv() {
                        let mut value = echo(peer.ip());
                        let used_handshake = value.is_none() && allow_handshake;
                        if used_handshake { value = handshake(peer); }
                        if results.send((peer, Instant::now(), value, used_handshake)).is_err() {
                            break;
                        }
                    }
                })
                .is_ok()
            {
                self.sender = Some(sender);
                self.receiver = Some(receiver);
            }
        }
        if let Some(receiver) = &self.receiver {
            while let Ok(reply) = receiver.try_recv() {
                self.pending = false;
                self.latest = Some(reply);
            }
        }
        // The existing two-second connection timer drains results. Rate-limit
        // probes independently, including when a server blocks echo requests.
        if !self.pending
            && self.requested.is_none_or(|(address, time)| {
                address != peer || time.elapsed() >= Duration::from_secs(5)
            })
            && self
                .sender
                .as_ref()
                .is_some_and(|s| s.try_send((peer, allow_handshake)).is_ok())
        {
            self.pending = true;
            self.requested = Some((peer, Instant::now()));
        }
        self.latest
            .filter(|(address, time, _, used_handshake)| {
                *address == peer && time.elapsed() < Duration::from_secs(12)
                    && (allow_handshake || !used_handshake)
            })
            .and_then(|(_, _, value, _)| value)
    }
}

fn handshake(peer: SocketAddr) -> Option<i32> {
    // An idle RDP socket's smoothed RTT includes the server's delayed ACKs.
    // SYN/SYN-ACK measures a fresh round trip without that application delay,
    // even when a Windows firewall blocks ICMP. Send no RDP data or login and
    // close immediately; never create a second authenticated desktop session.
    let started = Instant::now();
    let socket = TcpStream::connect_timeout(&peer, Duration::from_secs(1)).ok()?;
    let elapsed = started.elapsed();
    drop(socket);
    Some(
        elapsed
            .as_micros()
            .div_ceil(1000)
            .clamp(1, i32::MAX as u128) as i32,
    )
}

fn checksum(bytes: &[u8]) -> u16 {
    let mut sum: u32 = bytes
        .chunks(2)
        .map(|part| u16::from_be_bytes([part[0], part.get(1).copied().unwrap_or(0)]) as u32)
        .sum();
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn request(ipv6: bool, nonce: u64) -> [u8; 24] {
    let mut packet = [0u8; 24];
    packet[0] = if ipv6 { 128 } else { 8 };
    packet[6..8].copy_from_slice(&(nonce as u16).to_be_bytes());
    packet[8..16].copy_from_slice(b"FNRDP\0\0\x01");
    packet[16..24].copy_from_slice(&nonce.to_be_bytes());
    if !ipv6 {
        let value = checksum(&packet);
        packet[2..4].copy_from_slice(&value.to_be_bytes());
    }
    packet
}

fn matches(reply: &[u8], sent: &[u8], ipv6: bool) -> bool {
    reply.len() == sent.len()
        && reply[0] == if ipv6 { 129 } else { 0 }
        && reply[1] == 0
        && reply[6..] == sent[6..]
}

#[cfg(target_os = "linux")]
fn echo(peer: IpAddr) -> Option<i32> {
    use std::{
        net::{SocketAddr, UdpSocket},
        os::fd::FromRawFd,
        sync::atomic::{AtomicU64, Ordering},
    };
    unsafe extern "C" {
        fn socket(domain: i32, kind: i32, protocol: i32) -> i32;
    }
    static NONCE: AtomicU64 = AtomicU64::new(1);
    let ipv6 = peer.is_ipv6();
    // Linux ping sockets use the existing ping_group_range policy. Never try
    // a raw socket, change permissions, or require a privileged helper.
    let fd = unsafe {
        socket(
            if ipv6 { 10 } else { 2 },
            2 | 0x80000,
            if ipv6 { 58 } else { 1 },
        )
    };
    if fd < 0 {
        return None;
    }
    let socket = unsafe { UdpSocket::from_raw_fd(fd) };
    socket.connect(SocketAddr::new(peer, 0)).ok()?;
    socket
        .set_write_timeout(Some(Duration::from_millis(100)))
        .ok()?;
    let packet = request(ipv6, NONCE.fetch_add(1, Ordering::Relaxed));
    let started = Instant::now();
    socket.send(&packet).ok()?;
    let timeout = Duration::from_secs(1);
    let mut reply = [0u8; 512];
    for _ in 0..8 {
        let remaining = timeout.checked_sub(started.elapsed())?;
        socket.set_read_timeout(Some(remaining)).ok()?;
        let count = socket.recv(&mut reply).ok()?;
        if matches(&reply[..count], &packet, ipv6) {
            return Some(
                started
                    .elapsed()
                    .as_micros()
                    .div_ceil(1000)
                    .clamp(1, i32::MAX as u128) as i32,
            );
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
fn echo(_: IpAddr) -> Option<i32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replies_must_match_family_sequence_and_payload() {
        for ipv6 in [false, true] {
            let sent = request(ipv6, 123456);
            if !ipv6 {
                assert_eq!(checksum(&sent), 0);
            }
            let mut reply = sent;
            reply[0] = if ipv6 { 129 } else { 0 };
            reply[4..6].copy_from_slice(&[12, 34]); // Kernel owns the echo identifier.
            assert!(matches(&reply, &sent, ipv6));
            assert!(!matches(&reply[..8], &sent, ipv6));
            assert!(!matches(&reply, &sent, !ipv6));
            reply[23] ^= 1;
            assert!(!matches(&reply, &sent, ipv6));
        }
    }
    #[test]
    fn results_expire_and_never_cross_peers() {
        let peer = "192.0.2.1:3389".parse().unwrap();
        let mut probe = Probe {
            started: true,
            latest: Some((peer, Instant::now(), Some(1), false)),
            ..Probe::default()
        };
        assert_eq!(probe.sample(peer, true), Some(1));
        assert_eq!(probe.sample("192.0.2.2:3389".parse().unwrap(), true), None);
        assert_eq!(probe.sample("192.0.2.1:3390".parse().unwrap(), true), None);
        probe.latest = Some((peer, Instant::now() - Duration::from_secs(13), Some(1), false));
        assert_eq!(probe.sample(peer, true), None);
        probe.latest = Some((peer, Instant::now(), None, false));
        assert_eq!(probe.sample(peer, true), None);
    }
    #[test]
    fn fallback_handshake_sends_no_application_data_and_does_not_wait_for_it() {
        use std::{io::Read, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        // The listener need not accept or implement RDP for the network
        // handshake to complete. No worker or UI waits for an RDP response.
        assert!(handshake(address).is_some_and(|ms| ms >= 1));
        let (mut accepted, _) = listener.accept().unwrap();
        accepted
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        assert_eq!(accepted.read(&mut [0; 1]).unwrap(), 0);
        drop(listener);
        assert_eq!(handshake(address), None);
    }
    #[test]
    fn frequent_ui_samples_do_not_create_frequent_probe_connections() {
        let peer = "192.0.2.1:3389".parse().unwrap();
        let (sender, requests) = sync_channel(1);
        let (results, receiver) = sync_channel(1);
        let mut probe = Probe {
            started: true,
            sender: Some(sender),
            receiver: Some(receiver),
            ..Probe::default()
        };
        assert_eq!(probe.sample(peer, true), None);
        assert_eq!(requests.try_recv().unwrap(), (peer, true));
        results.send((peer, Instant::now(), Some(1), false)).unwrap();
        for _ in 0..1000 {
            assert_eq!(probe.sample(peer, true), Some(1));
            assert!(requests.try_recv().is_err());
        }
        probe.requested = Some((peer, Instant::now() - Duration::from_secs(6)));
        assert_eq!(probe.sample(peer, true), Some(1));
        assert_eq!(requests.try_recv().unwrap(), (peer, true));
    }
    #[test]
    fn rdp_peers_request_only_echo_and_reject_cached_handshake_results() {
        let peer = "192.0.2.1:3389".parse().unwrap();
        let (sender, requests) = sync_channel(1);
        let (results, receiver) = sync_channel(1);
        let mut probe = Probe {
            started: true, sender: Some(sender), receiver: Some(receiver),
            latest: Some((peer, Instant::now(), Some(40), true)),
            ..Probe::default()
        };
        assert_eq!(probe.sample(peer, false), None);
        assert_eq!(requests.try_recv().unwrap(), (peer, false));
        results.send((peer, Instant::now(), Some(1), false)).unwrap();
        assert_eq!(probe.sample(peer, false), Some(1));
        assert!(requests.try_recv().is_err());
    }
    #[test]
    #[ignore = "requires permission for the system's unprivileged ping sockets"]
    fn system_echo_uses_unprivileged_ipv4_and_ipv6_sockets() {
        for peer in ["127.0.0.1", "::1"] {
            assert!(echo(peer.parse().unwrap()).is_some_and(|ms| (1..1000).contains(&ms)));
        }
    }
}
