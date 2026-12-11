use super::{reliable::Reliable, tls::Tls};
use std::{
    net::{SocketAddr, UdpSocket},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
pub struct Tunnel {
    outbound: SyncSender<Vec<u8>>,
    pub inbound: Inbound,
    status: Arc<AtomicU8>, // 0 handshake, 1 bound, 2 closed
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    registration: Option<PathBuf>,
    traffic: Arc<Traffic>,
}
#[derive(Default)]
struct Traffic {
    sent: AtomicU64,
    received: AtomicU64,
}
const INBOUND_BYTES: usize = 8 * 1024 * 1024;
// FreeRDP commonly writes 1600-byte DVC fragments. An eight-message batch
// followed by the worker's 1 ms wait caps useful throughput near 100 Mbit/s,
// regardless of the network or codec. Budget bytes as well as message count.
const WRITE_BATCH_BYTES: usize = 128 * 1024;
const WRITE_BATCH_MESSAGES: usize = 128;
const PLAIN_BATCH_BYTES: usize = 512 * 1024;
fn append_plain(input: &mut Vec<u8>, plain: &[u8]) -> bool {
    if input.len().saturating_add(plain.len()) > PLAIN_BATCH_BYTES { return false; }
    input.extend_from_slice(plain);
    true
}
struct TunnelPdu<'a> { action: u8, header: usize, payload: &'a [u8], total: usize }
fn parse_pdu(input: &[u8]) -> Result<Option<TunnelPdu<'_>>, ()> {
    if input.len() < 4 { return Ok(None); }
    let length = u16::from_le_bytes([input[1], input[2]]) as usize;
    let header = input[3] as usize;
    if header < 4 || header + length > 65536 { return Err(()); }
    if input.len() < header + length { return Ok(None); }
    Ok(Some(TunnelPdu { action: input[0] & 15, header,
        payload: &input[header..header + length], total: header + length }))
}
fn write_batch(rx: &Receiver<Vec<u8>>, mut write: impl FnMut(&[u8]) -> bool) -> Option<usize> {
    let mut bytes = 0;
    for _ in 0..WRITE_BATCH_MESSAGES {
        if bytes >= WRITE_BATCH_BYTES { break; }
        let Ok(message) = rx.try_recv() else { break; };
        if !write(&message) { return None; }
        bytes += message.len();
    }
    Some(bytes)
}
pub struct Inbound {
    receiver: Receiver<Vec<u8>>,
    queued: Arc<AtomicUsize>,
    ready:Arc<crate::event::Ready>,
}
struct InboundSender {
    sender: SyncSender<Vec<u8>>,
    queued: Arc<AtomicUsize>,
    ready:Arc<crate::event::Ready>,
}
impl Inbound {
    fn channel() -> Option<(InboundSender, Self)> {
        // Bound bytes as well as message count: DRDYNVC fragments are often
        // much smaller than their 16 KiB maximum, especially during startup.
        let (sender, receiver) = mpsc::sync_channel(8192);
        let queued = Arc::new(AtomicUsize::new(0));
        let ready=crate::event::Ready::new()?;
        Some((
            InboundSender {
                sender,
                queued: queued.clone(),
                ready:ready.clone(),
            },
            Self { receiver, queued,ready },
        ))
    }
    pub fn try_recv(&self) -> Result<Vec<u8>, mpsc::TryRecvError> {
        let bytes = match self.receiver.try_recv() {
            Ok(bytes)=>bytes,
            Err(error)=>{
                self.ready.reset();
                // Publication reserves bytes before sending and signals after
                // send. Recheck after reset so a concurrent send cannot lose
                // the wake-up between the empty read and reset.
                if self.queued.load(Ordering::Acquire)!=0 {self.ready.signal();}
                return Err(error);
            }
        };
        self.queued.fetch_sub(bytes.len(), Ordering::AcqRel);
        Ok(bytes)
    }
}
impl InboundSender {
    fn send(&self, bytes: &[u8]) -> bool {
        let mut used = self.queued.load(Ordering::Acquire);
        loop {
            let Some(next) = used
                .checked_add(bytes.len())
                .filter(|n| *n <= INBOUND_BYTES)
            else {
                return false;
            };
            match self
                .queued
                .compare_exchange_weak(used, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => break,
                Err(current) => used = current,
            }
        }
        if self.sender.try_send(bytes.to_vec()).is_err() {
            self.queued.fetch_sub(bytes.len(), Ordering::AcqRel);
            return false;
        }
        self.ready.signal();
        true
    }
}
#[derive(Clone)]
pub struct Config {
    pub request: u32,
    pub cookie: [u8; 16],
    pub certificate: Option<(String, String)>,
    pub pin: Option<Vec<u8>>,
    pub remote: Option<SocketAddr>,
    pub runtime: Option<PathBuf>,
}
impl Drop for Config {
    fn drop(&mut self) {
        crate::crypto::erase(&mut self.cookie);
    }
}
fn pdu(action: u8, bytes: &[u8]) -> Option<Vec<u8>> {
    let size = u16::try_from(bytes.len()).ok()?;
    let mut pdu = vec![action, size as u8, (size >> 8) as u8, 4];
    pdu.extend_from_slice(bytes);
    Some(pdu)
}
impl Tunnel {
    pub fn new(config: Config) -> Option<Self> {
        let server = config.certificate.is_some();
        let hash = crate::crypto::sha256(&config.cookie);
        let socket = UdpSocket::bind(if server { "127.0.0.1:0" } else { "0.0.0.0:0" }).ok()?;
        super::socket::configure(&socket);
        socket.set_nonblocking(true).ok()?;
        if let Some(remote) = config.remote {
            socket.connect(remote).ok()?;
        }
        let registration = if let Some(root) = &config.runtime {
            use std::{
                io::Write,
                os::unix::fs::{OpenOptionsExt, PermissionsExt},
            };
            let name = hash.iter().map(|b| format!("{b:02x}")).collect::<String>();
            let path = root.join(format!("udp-{name}"));
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o644)
                .open(&path)
                .ok()?;
            // Only a public routing hash and loopback port are exposed. This
            // lets the sandboxed DynamicUser broker read routes without root.
            // The secret cookie remains solely in its authenticated session.
            if file
                .set_permissions(std::fs::Permissions::from_mode(0o644))
                .is_err()
            {
                let _ = std::fs::remove_file(&path);
                return None;
            }
            if writeln!(file, "{}", socket.local_addr().ok()?.port()).is_err() {
                let _ = std::fs::remove_file(&path);
                return None;
            }
            Some(path)
        } else {
            None
        };
        let (outbound, rx) = mpsc::sync_channel(128);
        // A 4K keyframe can arrive while the UI thread is painting. Keep a
        // bounded 8 MiB burst allowance instead of aborting a healthy tunnel
        // after only 64 small DRDYNVC fragments.
        let (tx, inbound) = Inbound::channel()?;
        let status = Arc::new(AtomicU8::new(0));
        let status_worker = status.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_worker = stop.clone();
        let traffic = Arc::new(Traffic::default());
        let traffic_worker = traffic.clone();
        let worker = thread::spawn(move || {
            let pending = Instant::now();
            loop {
                let result = run(
                    &config,
                    &socket,
                    hash,
                    &rx,
                    &tx,
                    (&status_worker, &stop_worker),
                    &traffic_worker,
                );
                if !server
                    || status_worker.load(Ordering::Acquire) == 1
                    || stop_worker.load(Ordering::Acquire)
                    || pending.elapsed() >= Duration::from_secs(60)
                {
                    if result.is_none() {
                        eprintln!(
                            "Encrypted UDP tunnel ended; the session will retain or recover TCP"
                        );
                    }
                    break;
                }
                // An unbound offer is not a consumed tunnel. Keep its listener
                // available for the client's bounded background attempts.
                thread::sleep(Duration::from_millis(20));
            }
            status_worker.store(2, Ordering::Release);
        });
        Some(Self {
            outbound,
            inbound,
            status,
            stop,
            worker: Some(worker),
            registration,
            traffic,
        })
    }
    pub fn traffic(&self) -> (u64, u64) {
        (self.traffic.sent.load(Ordering::Relaxed), self.traffic.received.load(Ordering::Relaxed))
    }
    pub fn bound(&self) -> bool {
        self.status.load(Ordering::Acquire) == 1
    }
    pub fn ready(&self)->Arc<crate::event::Ready>{self.inbound.ready.clone()}
    pub fn closed(&self) -> bool {
        self.status.load(Ordering::Acquire) == 2
    }
    pub fn send(&self, bytes: &[u8]) -> bool {
        // Bound the queue, but let the worker drain large keyframes instead
        // of dropping a dynamic-channel fragment when the queue fills.
        bytes.len() <= 16384 && self.bound() && self.outbound.send(bytes.to_vec()).is_ok()
    }
    pub fn wait(&self, deadline: Duration) -> bool {
        let start = Instant::now();
        while !self.bound() && !self.closed() && start.elapsed() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
        self.bound()
    }
}
impl Drop for Tunnel {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Some(path) = &self.registration {
            let _ = std::fs::remove_file(path);
        }
    }
}
fn run(
    config: &Config,
    socket: &UdpSocket,
    hash: [u8; 32],
    rx: &Receiver<Vec<u8>>,
    tx: &InboundSender,
    signals: (&AtomicU8, &AtomicBool),
    traffic: &Traffic,
) -> Option<()> {
    let (status, stop) = signals;
    let server = config.certificate.is_some();
    let cert = config
        .certificate
        .as_ref()
        .map(|(cert, key)| (cert.as_str(), key.as_str()));
    let mut tls = Tls::new(cert, config.pin.clone())?;
    let initial = u32::from_le_bytes(crate::crypto::random().ok()?);
    let mut reliable = Reliable::new(server, initial);
    let mut destination = config.remote;
    let start = Instant::now();
    let mut last_received = start;
    let mut candidate = None;
    let mut input = Vec::new();
    let mut encrypted_pending = Vec::new();
    let mut requested = false;
    let mut bound = false;
    let mut received_bytes = 0u64;
    let mut sent_bytes = 0u64;
    let mut last_trace = 0u64;
    let mut packet = [0u8; 2048];
    while !stop.load(Ordering::Acquire) {
        let now = start.elapsed().as_millis() as u64;
        // MS-RDPEUDP 3.1.1.9 permits an idle peer up to 65 seconds between
        // datagrams. Active lost data still hits the bounded retransmission
        // deadline; an unchanged desktop must not trigger TCP recovery.
        let handshake_expired = if server {
            candidate.is_some_and(|at: Instant| at.elapsed() > Duration::from_secs(3))
                || now > 60000
        } else {
            now > 3000
        };
        if (!bound && handshake_expired) || last_received.elapsed() > Duration::from_secs(65) {
            break;
        }
        for _ in 0..128 {
            match socket.recv_from(&mut packet) {
                Ok((size, address)) => {
                    if destination.is_none() && server {
                        let offered = super::reliable::routing_hash(&packet[..size]);
                        if offered.is_some_and(|offered| offered != hash)
                            || !super::reliable::initial_syn(&packet[..size])
                        {
                            continue;
                        }
                        destination = Some(address);
                        candidate = Some(Instant::now());
                        eprintln!("Reliable UDP peer accepted");
                    }
                    if destination != Some(address) {
                        continue;
                    }
                    traffic.received.fetch_add(size as u64, Ordering::Relaxed);
                    if let Some((chunks, replies)) = reliable.receive(&packet[..size], now) {
                        last_received = Instant::now();
                        for chunk in chunks {
                            if !tls.input(&chunk) {
                                return None;
                            }
                        }
                        for reply in replies {
                            let n = socket.send_to(&reply, address).ok()?;
                            traffic.sent.fetch_add(n as u64, Ordering::Relaxed);
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => return None,
            }
        }
        if !server && !requested && tls.established() {
            let mut request = config.request.to_le_bytes().to_vec();
            request.extend_from_slice(&[0; 4]);
            request.extend_from_slice(&config.cookie);
            if !tls.write(&pdu(0, &request)?) {
                return None;
            }
            requested = true;
        }
        if bound && encrypted_pending.is_empty() && reliable.has_write_capacity() {
            sent_bytes += write_batch(rx, |bytes| pdu(2, bytes)
                .is_some_and(|packet| tls.write(&packet)))? as u64;
            // Liveness belongs to the reliable transport's ACK keepalives.
            // Do not manufacture empty application DATA: Windows dispatches
            // each tunnel DATA to the DVC parser, which requires a header.
        }
        let (plain, encrypted) = tls.pump().or_else(|| {
            eprintln!("UDP TLS stream closed or failed verification");
            None
        })?;
        // TLS output cannot be discarded or re-encrypted if the reliable
        // queue is temporarily full. Retain this bounded batch and stop
        // accepting more application data until the transport drains it.
        encrypted_pending.extend(encrypted);
        if reliable.enqueue(&encrypted_pending) {
            encrypted_pending.clear();
        }
        if encrypted_pending.len() > 256 * 1024 || !append_plain(&mut input, &plain) {
            eprintln!(
                "UDP TLS framing/queue limit reached: pending {}, decoded {}, encoded {}",
                input.len(),
                plain.len(),
                encrypted_pending.len()
            );
            return None;
        }
        let mut consumed = 0;
        while let Some(packet) = parse_pdu(&input[consumed..]).map_err(|()| {
            eprintln!("Invalid UDP tunnel header");
        }).ok()? {
            let TunnelPdu { action, header, payload, total } = packet;
            let length = payload.len();
            match action {
                0 if server && !bound && payload.len() == 24 => {
                    // Hash equality avoids early-exit comparison of secret cookie bytes.
                    if payload[..4] != config.request.to_le_bytes()
                        || crate::crypto::sha256(&payload[8..24]) != hash
                    {
                        return None;
                    }
                    if !tls.write(&pdu(1, &[0; 4])?) {
                        return None;
                    }
                    bound = true;
                    if let Some(root) = &config.runtime {
                        let name = hash.iter().map(|b| format!("{b:02x}")).collect::<String>();
                        let _ = std::fs::remove_file(root.join(format!("udp-{name}")));
                    }
                    status.store(1, Ordering::Release);
                    eprintln!("Encrypted RDP UDP tunnel bound to authenticated TCP session");
                }
                1 if !server && requested && !bound && payload == [0; 4] => {
                    bound = true;
                    status.store(1, Ordering::Release);
                    eprintln!("Encrypted RDP UDP tunnel verified against the TCP certificate");
                }
                2 if bound && payload.len() <= 16384 => {
                    received_bytes += payload.len() as u64;
                    crate::cadence::trace(if server {"udp_payload_host"} else {"udp_payload_client"},
                        received_bytes, payload.len() as f64, 0.0);
                    // Windows sends empty data as a tunnel keepalive. It is
                    // not an empty dynamic-channel PDU for FreeRDP to parse.
                    if !payload.is_empty() && !tx.send(payload) {
                        eprintln!("UDP decoded-channel queue exhausted; recovering over TCP");
                        return None;
                    }
                }
                _ => {
                    eprintln!(
                        "Unexpected UDP tunnel action {action}, header {header}, length {length}, bound {bound}"
                    );
                    return None;
                }
            }
            consumed += total;
        }
        // A burst can contain hundreds of small channel fragments. Compact
        // once, retaining only the incomplete tail, rather than moving the
        // remaining burst after every fragment.
        input.drain(..consumed);
        if let Some(destination) = destination {
            for bytes in reliable.tick(now).or_else(|| {
                eprintln!("UDP retransmission limit reached");
                None
            })? {
                let n = socket.send_to(&bytes, destination).ok()?;
                traffic.sent.fetch_add(n as u64, Ordering::Relaxed);
            }
        }
        if crate::cadence::trace_enabled() && now.saturating_sub(last_trace) >= 100 {
            reliable.trace();
            last_trace = now;
        }
        thread::sleep(Duration::from_millis(1));
    }
    if bound {
        eprintln!(
            "RDP UDP tunnel ended: sent {sent_bytes} channel bytes, received {received_bytes}, {} retransmitted datagrams",
            reliable.retransmits
        );
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_large_decrypted_flight_parses_every_pdu_and_retains_its_partial_tail() {
        let mut wire = Vec::new();
        for sequence in 0..256u32 {
            let mut payload = vec![17; 1600];
            payload[..4].copy_from_slice(&sequence.to_le_bytes());
            wire.extend(pdu(2, &payload).unwrap());
        }
        wire.extend(&[2, 64, 6]);
        let mut input = Vec::new();
        assert!(append_plain(&mut input, &wire));
        let mut consumed = 0;
        for sequence in 0..256u32 {
            let packet = parse_pdu(&input[consumed..]).unwrap().unwrap();
            assert_eq!(packet.action, 2);
            assert_eq!(packet.payload.len(), 1600);
            assert_eq!(u32::from_le_bytes(packet.payload[..4].try_into().unwrap()), sequence);
            consumed += packet.total;
        }
        assert!(parse_pdu(&input[consumed..]).unwrap().is_none());
        input.drain(..consumed);
        assert_eq!(input, [2, 64, 6]);
        assert!(!append_plain(&mut input, &vec![0; PLAIN_BATCH_BYTES]));
        assert_eq!(input, [2, 64, 6]);
        assert!(parse_pdu(&[2, 0, 0, 3]).is_err());
    }
    #[test]
    fn fragmented_sixty_fps_stream_drains_without_an_artificial_message_rate_ceiling() {
        let (tx, rx) = mpsc::sync_channel(128);
        // One second of 224 KiB compressed frames at 60 Hz, split the same
        // way as FreeRDP's DVC writer. Model a 2 ms worker scheduling period.
        let total = 60 * 224 * 1024;
        let mut produced = 0;
        let mut delivered = Vec::new();
        for _ in 0..500 {
            while produced < total {
                let size = (total - produced).min(1600);
                let bytes = (produced..produced + size).map(|n| n as u8).collect::<Vec<_>>();
                if tx.try_send(bytes).is_err() { break; }
                produced += size;
            }
            let moved = write_batch(&rx, |bytes| { delivered.extend_from_slice(bytes); true }).unwrap();
            assert!(moved <= WRITE_BATCH_BYTES + 1600);
        }
        assert_eq!(delivered, (0..total).map(|n| n as u8).collect::<Vec<_>>());
        tx.send(vec![1]).unwrap(); tx.send(vec![2]).unwrap();
        assert!(write_batch(&rx, |_| false).is_none());
        assert_eq!(rx.try_recv().unwrap(), [2], "A rejected write must not consume later data");
    }
    unsafe extern "C" {fn WaitForSingleObject(event:*mut std::ffi::c_void,timeout:u32)->u32;}
    #[test]
    fn udp_inbound_wakes_the_session_and_clears_only_after_drain() {
        let (sender,receiver)=Inbound::channel().unwrap();
        let ready=receiver.ready.clone();
        assert_eq!(unsafe{WaitForSingleObject(ready.handle(),0)},0x102);
        assert!(sender.send(&[17]));assert!(sender.send(&[31]));
        assert_eq!(unsafe{WaitForSingleObject(ready.handle(),0)},0);
        assert_eq!(receiver.try_recv().unwrap(),[17]);
        assert_eq!(unsafe{WaitForSingleObject(ready.handle(),0)},0);
        assert_eq!(receiver.try_recv().unwrap(),[31]);assert!(receiver.try_recv().is_err());
        assert_eq!(unsafe{WaitForSingleObject(ready.handle(),0)},0x102);
        assert!(sender.send(&[43]));assert_eq!(unsafe{WaitForSingleObject(ready.handle(),0)},0);
        drop(sender);drop(receiver);
        assert_eq!(unsafe{WaitForSingleObject(ready.handle(),0)},0,"The wait owns its handle across channel replacement");
    }
    #[test]
    fn concurrent_udp_publication_and_empty_reset_cannot_lose_a_wake() {
        let (sender,receiver)=Inbound::channel().unwrap();
        let producer=thread::spawn(move||{for n in 0..4000u32 {assert!(sender.send(&n.to_le_bytes()));if n%7==0{thread::yield_now();}}});
        for expected in 0..4000u32 {
            loop {match receiver.try_recv() {
                Ok(bytes)=>{assert_eq!(bytes,expected.to_le_bytes());break;},
                Err(mpsc::TryRecvError::Empty)=>assert_eq!(unsafe{WaitForSingleObject(receiver.ready.handle(),1000)},0,"Published UDP data must wake without a polling timeout"),
                Err(error)=>panic!("Premature UDP close: {error}"),
            }}
        }
        producer.join().unwrap();assert_eq!(receiver.queued.load(Ordering::Acquire),0);
    }
    #[test]
    fn inbound_burst_is_byte_bounded_and_refunds_consumed_or_rejected_messages() {
        let (sender, receiver) = Inbound::channel().unwrap();
        for n in 0..4000u32 {
            let mut bytes = vec![0; 1600];
            bytes[..4].copy_from_slice(&n.to_le_bytes());
            assert!(sender.send(&bytes));
        }
        assert!(!sender.send(&vec![0; INBOUND_BYTES]));
        assert_eq!(sender.queued.load(Ordering::Acquire), 6_400_000);
        for n in 0..4000u32 {
            assert_eq!(&receiver.try_recv().unwrap()[..4], &n.to_le_bytes());
        }
        assert_eq!(sender.queued.load(Ordering::Acquire), 0);
        drop(receiver);
        assert!(!sender.send(&[1]));
        assert_eq!(sender.queued.load(Ordering::Acquire), 0);
        let (sender, _receiver) = Inbound::channel().unwrap();
        for _ in 0..8192 {
            assert!(sender.send(&[1]));
        }
        assert!(!sender.send(&[1]));
        assert_eq!(sender.queued.load(Ordering::Acquire), 8192);
    }
}
