//! Bounded MS-RDPEUDP reliable transport, sans I/O. Version 2 retains the v1
//! datagram framing. TLS and MS-RDPEMT run above this ordered byte stream.
use std::collections::{BTreeMap, VecDeque};
const SYN: u16 = 1;
const FIN: u16 = 2;
const ACK: u16 = 4;
const DATA: u16 = 8;
const SYNEX: u16 = 0x1000;
// A full-color moving desktop can require more than 100 Mbit/s. A 128-packet
// window cannot sustain that with a 10-20 ms round trip. Keep a bounded larger
// window, and retain its entire selective ACK history, including across wrap.
const WINDOW: u32 = 256;
// Reserve the largest possible selective ACK vector, reset and source headers
// in the minimum negotiated 1132-byte MTU, also on retransmission.
const PAYLOAD: usize = 1132 - 8 - (2 + WINDOW as usize).div_ceil(4) * 4 - 4 - 8 - 4;
const MAX_QUEUE: usize = 4 * 1024 * 1024;
// MS-RDPEUDP 3.1.1.9 allows idle keepalives up to 65 seconds apart.
// Five seconds preserves NAT mappings without sending empty ACKs at 5 Hz.
// Data ACKs and retransmissions retain their independent, immediate paths.
const KEEPALIVE_MS: u64 = 5000;
type Step = (Vec<Vec<u8>>, Vec<Vec<u8>>);
fn u16be(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}
fn u32be(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}
fn before(a: u32, b: u32) -> bool {
    b.wrapping_sub(a) < 0x8000_0000
}
#[derive(Debug)]
struct Packet<'a> {
    ack: u32,
    window: u16,
    flags: u16,
    syn: Option<u32>,
    payload: Option<(u32, &'a [u8])>,
    version: u16,
    acknowledged: Vec<u32>,
    reset: Option<u32>,
}
impl<'a> Packet<'a> {
    fn acknowledges(&self, sequence: u32) -> bool {
        // Parsing produces source numbers in decreasing serial order. Search
        // by their distance from the highest ACK, so wrap remains ordered and
        // each outstanding packet avoids scanning a whole flight's history.
        self.acknowledged.binary_search_by_key(&self.ack.wrapping_sub(sequence),
            |number| self.ack.wrapping_sub(*number)).is_ok()
    }
    fn parse(bytes: &'a [u8]) -> Option<Self> {
        if bytes.len() > 1232 {
            return None;
        }
        let ack = u32be(bytes, 0)?;
        let window = u16be(bytes, 4)?;
        let flags = u16be(bytes, 6)?;
        let mut at = 8;
        let mut acknowledged = Vec::new();
        if flags & ACK != 0 && flags & SYN == 0 {
            let count = u16be(bytes, at)? as usize;
            if count > 256 {
                return None;
            }
            let mut sequence = ack;
            for run in bytes.get(at + 2..at + 2 + count)? {
                // The low six bits count additional datagrams: Windows' 00
                // element acknowledges one packet, 01 acknowledges two.
                for _ in 0..=(run & 63) {
                    if run >> 6 == 0 {
                        acknowledged.push(sequence);
                    }
                    sequence = sequence.wrapping_sub(1);
                }
            }
            at += (2 + count).div_ceil(4) * 4;
            bytes.get(..at)?;
        }
        let reset = if flags & 0x100 != 0 && flags & SYN == 0 {
            let reset = u32be(bytes, at)?;
            at += 4;
            Some(reset)
        } else {
            None
        };
        let mut syn = None;
        let mut payload = None;
        let mut version = 1;
        if flags & SYN != 0 {
            syn = Some(u32be(bytes, at)?);
            let up = u16be(bytes, at + 4)?;
            let down = u16be(bytes, at + 6)?;
            if !(1132..=1232).contains(&up) || !(1132..=1232).contains(&down) {
                return None;
            }
            if flags & SYNEX != 0 {
                let at = 16 + if flags & 0x800 != 0 { 32 } else { 0 };
                if u16be(bytes, at)? & 1 != 0 {
                    version = u16be(bytes, at + 2)?;
                }
                if ![1, 2, 0x101].contains(&version) {
                    return None;
                }
            }
        } else if flags & DATA != 0 && flags & 0x10 == 0 {
            // FEC packets advance the coded sequence independently. A peer
            // may send parity even when we recover lost source data by RTX.
            // Ordering/ACKs use the source sequence, never their equality.
            let _coded = u32be(bytes, at)?;
            let sequence = u32be(bytes, at + 4)?;
            payload = Some((sequence, bytes.get(at + 8..)?));
        }
        Some(Self {
            ack,
            window,
            flags,
            syn,
            payload,
            version,
            acknowledged,
            reset,
        })
    }
}
/// The SHA-256 routing hint is not authentication. TLS and the one-use cookie
/// are checked by the owning session before it accepts channel data.
pub fn routing_hash(bytes: &[u8]) -> Option<[u8; 32]> {
    let p = Packet::parse(bytes)?;
    if p.flags & (SYN | SYNEX | ACK) != SYN | SYNEX {
        return None;
    }
    let at = 16 + if p.flags & 0x800 != 0 { 32 } else { 0 };
    if u16be(bytes, at)? & 1 == 0 || u16be(bytes, at + 2)? != 0x101 {
        return None;
    }
    let mut hash: [u8; 32] = bytes.get(at + 4..at + 36)?.try_into().ok()?;
    // MS-RDPEUDP treats this as eight 32-bit network-order integer values,
    // rather than an untransformed byte string (including on Windows).
    for word in hash.chunks_exact_mut(4) {
        word.reverse();
    }
    Some(hash)
}
pub fn initial_syn(bytes: &[u8]) -> bool {
    Packet::parse(bytes).is_some_and(|p| p.syn.is_some() && p.flags & ACK == 0)
}
struct Outstanding {
    sequence: u32,
    payload: Vec<u8>,
    sent: u64,
    retries: u8,
    later_acks: u8,
    fast_retry: bool,
    timeout: u64,
}
pub struct Reliable {
    server: bool,
    established: bool,
    initial: u32,
    next: u32,
    coded: u32,
    receive: Option<u32>,
    peer_window: u16,
    pending: VecDeque<u8>,
    unacked: VecDeque<Outstanding>,
    reordered: BTreeMap<u32, Vec<u8>>,
    congestion: f64,
    slow_start_threshold: f64,
    congestion_response: Option<u32>,
    cwr_pending: bool,
    recovery_end: Option<u32>,
    rtt_ms: Option<u64>,
    last_decrease: Option<u64>,
    last_send: u64,
    version: u16,
    highest: Option<u32>,
    history: VecDeque<u32>,
    ack_of_acks: Option<u32>,
    pub retransmits: u64,
}
impl Reliable {
    pub fn new(server: bool, initial: u32) -> Self {
        Self {
            server,
            established: false,
            initial,
            next: initial.wrapping_add(1),
            coded: initial.wrapping_add(1),
            receive: None,
            peer_window: 1,
            pending: VecDeque::new(),
            unacked: VecDeque::new(),
            reordered: BTreeMap::new(),
            congestion: 4.0,
            slow_start_threshold: WINDOW as f64,
            congestion_response: None,
            cwr_pending: false,
            recovery_end: None,
            rtt_ms: None,
            last_decrease: None,
            last_send: 0,
            version: 2,
            highest: None,
            history: VecDeque::new(),
            ack_of_acks: None,
            retransmits: 0,
        }
    }
    fn header(&self, flags: u16) -> Vec<u8> {
        let mut out = self
            .highest
            .or(self.receive.map(|n| n.wrapping_sub(1)))
            .unwrap_or(u32::MAX)
            .to_be_bytes()
            .to_vec();
        out.extend_from_slice(&(WINDOW as u16).to_be_bytes());
        out.extend_from_slice(&flags.to_be_bytes());
        out
    }
    fn syn(&self) -> Vec<u8> {
        let mut out = self.header(SYN | SYNEX | if self.server { ACK } else { 0 });
        out.extend_from_slice(&self.initial.to_be_bytes());
        out.extend_from_slice(&1132u16.to_be_bytes());
        out.extend_from_slice(&1132u16.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&self.version.to_be_bytes());
        out.resize(1132, 0); // SYN/SYN+ACK padding proves the negotiated path MTU.
        out
    }
    fn acknowledgment(&self) -> Vec<u8> {
        let mut out = self.header(ACK | if self.ack_of_acks.is_some() { 0x100 } else { 0 });
        out.extend_from_slice(&self.vector());
        if let Some(ack) = self.ack_of_acks {
            out.extend_from_slice(&ack.to_be_bytes());
        }
        out
    }
    fn vector(&self) -> Vec<u8> {
        let mut runs = Vec::<u8>::new();
        if let Some(highest) = self.highest.filter(|_| !self.history.is_empty()) {
            let length = self
                .history
                .iter()
                .map(|n| highest.wrapping_sub(*n))
                .max()
                .unwrap_or(0)
                .min(WINDOW - 1)
                + 1;
            for delta in 0..length {
                let state = if self.history.contains(&highest.wrapping_sub(delta)) {
                    0
                } else {
                    0xc0
                };
                if let Some(last) = runs
                    .last_mut()
                    .filter(|last| **last & 0xc0 == state && **last & 63 < 63)
                {
                    *last += 1;
                } else {
                    runs.push(state);
                }
            }
        }
        let mut bytes = (runs.len() as u16).to_be_bytes().to_vec();
        bytes.extend(runs);
        bytes.resize(bytes.len().div_ceil(4) * 4, 0);
        bytes
    }
    fn data(&mut self, sequence: u32, bytes: &[u8]) -> Vec<u8> {
        let mut out = self.header(
            ACK | DATA
                | if self.ack_of_acks.is_some() { 0x100 } else { 0 }
                | if self.cwr_pending { 0x40 } else { 0 },
        );
        if self.cwr_pending {
            self.congestion_response = Some(sequence);
            self.cwr_pending = false;
        }
        out.extend_from_slice(&self.vector());
        if let Some(ack) = self.ack_of_acks {
            out.extend_from_slice(&ack.to_be_bytes());
        }
        // Retransmission keeps the source sequence but is a new coded packet.
        out.extend_from_slice(&self.coded.to_be_bytes());
        self.coded = self.coded.wrapping_add(1);
        out.extend_from_slice(&sequence.to_be_bytes());
        out.extend_from_slice(bytes);
        out
    }
    pub fn enqueue(&mut self, bytes: &[u8]) -> bool {
        if self.pending.len()
            + self.unacked.iter().map(|p| p.payload.len()).sum::<usize>()
            + bytes.len()
            > MAX_QUEUE
        {
            return false;
        }
        self.pending.extend(bytes);
        true
    }
    pub fn has_write_capacity(&self) -> bool {
        self.pending.len() + self.unacked.iter().map(|p| p.payload.len()).sum::<usize>()
            <= MAX_QUEUE - 256 * 1024
    }
    pub fn receive(&mut self, bytes: &[u8], now: u64) -> Option<Step> {
        let p = Packet::parse(bytes)?;
        if p.flags & FIN != 0 {
            return None;
        }
        let mut output = Vec::new();
        let mut delivered = Vec::new();
        if let Some(sequence) = p.syn {
            if !self.server && p.version > 2 {
                return None;
            }
            self.version = p.version.min(2);
            if let Some(receive) = self.receive {
                if receive != sequence.wrapping_add(1) && !self.established {
                    return None;
                }
            } else {
                self.receive = Some(sequence.wrapping_add(1));
            }
            self.peer_window = p.window.min(WINDOW as u16);
            if self.server {
                output.push(self.syn());
            } else {
                if p.flags & ACK == 0 || p.ack != self.initial {
                    return None;
                }
                output.push(self.acknowledgment());
            }
            self.established = true;
        } else if self.established {
            self.peer_window = p.window.min(WINDOW as u16);
            // MS-RDPEUDP 3.1.1.8 requires a congestion response and a CWR on
            // the next source packet. Do not repeatedly halve the window for
            // notifications that predate the response already in flight.
            if p.flags & 0x20 != 0
                && self
                    .congestion_response
                    .is_none_or(|seq| before(seq, p.ack))
                && !self.cwr_pending
            {
                self.reduce_congestion(now);
                self.cwr_pending = true;
                self.recovery_end = Some(self.next.wrapping_sub(1));
            }
            if let Some(reset) = p
                .reset
                .filter(|reset| before(*reset, self.receive.unwrap().wrapping_sub(1)))
            {
                self.history.retain(|sequence| !before(*sequence, reset));
            }
            // Never accept acknowledgements for data that has not been sent.
            if p.flags & ACK != 0 && before(p.ack, self.next.wrapping_sub(1)) {
                // snSourceAck is the highest seen, not a cumulative ACK.
                // Removing every older packet silently loses TLS bytes when
                // Windows reports a gap in its selective ACK vector.
                let prior = self.unacked.len();
                // Karn's rule: a retransmitted packet cannot provide an
                // unambiguous RTT sample. Prefer the newest fresh ACK in a
                // cumulative vector rather than inflating RTT with old gaps.
                if let Some(sample) = self.unacked.iter()
                    .filter(|sent| sent.retries == 0 && p.acknowledges(sent.sequence))
                    .map(|sent| now.saturating_sub(sent.sent).max(1)).min() {
                    self.rtt_ms = Some(self.rtt_ms.map_or(sample, |old| (old * 7 + sample) / 8));
                }
                let newly_acked = self.unacked.iter()
                    .filter(|sent| p.acknowledges(sent.sequence))
                    .map(|sent| sent.sequence).collect::<Vec<_>>();
                self.unacked
                    .retain(|sent| !p.acknowledges(sent.sequence));
                if self.recovery_end.is_some_and(|end| self.unacked.front()
                    .is_none_or(|sent| sent.sequence != end && before(end, sent.sequence))) {
                    self.recovery_end = None;
                }
                // MS-RDPEUDP 3.1.1.4.1: three distinct later source ACKs
                // establish a loss. Repeated/selective ACK vectors must not
                // count the same packet again. Retry a detected gap before
                // the 300/500 ms timer, preserving the original TLS bytes.
                for sent in &mut self.unacked {
                    if sent.retries == 0 {
                        let later = newly_acked.iter().filter(|&&seq|
                            seq != sent.sequence && before(sent.sequence, seq)).count();
                        sent.later_acks = sent.later_acks.saturating_add(later as u8);
                        sent.fast_retry = sent.later_acks >= 3;
                    }
                }
                for _ in self.unacked.len()..prior {
                    let growth = if self.congestion < self.slow_start_threshold { 1.0 }
                        else { 1.0 / self.congestion };
                    self.congestion = (self.congestion + growth).min(WINDOW as f64);
                }
                let floor = self.unacked.front().map_or(p.ack, |sent| {
                    if before(sent.sequence, p.ack) {
                        sent.sequence.wrapping_sub(1)
                    } else {
                        p.ack
                    }
                });
                self.ack_of_acks = Some(floor);
            }
            if let Some((sequence, payload)) = p.payload {
                let expected = self.receive?;
                if sequence != expected && before(expected, sequence) {
                    crate::cadence::trace(if self.server {"udp_gap_host"} else {"udp_gap_client"},
                        expected as u64, sequence as f64, self.reordered.len() as f64);
                }
                if sequence.wrapping_sub(expected) < WINDOW {
                    if !self.history.contains(&sequence) {
                        self.history.push_back(sequence);
                        if self.history.len() > WINDOW as usize {
                            self.history.pop_front();
                        }
                        if self.highest.is_none_or(|old| before(old, sequence)) {
                            self.highest = Some(sequence);
                        }
                    }
                    self.reordered
                        .entry(sequence)
                        .or_insert_with(|| payload.to_vec());
                }
                let mut expected = expected;
                while let Some(bytes) = self.reordered.remove(&expected) {
                    delivered.push(bytes);
                    expected = expected.wrapping_add(1);
                }
                self.receive = Some(expected);
                if delivered.len() > 1 {
                    crate::cadence::trace(if self.server {"udp_release_host"} else {"udp_release_client"},
                        expected as u64, delivered.len() as f64, 0.0);
                }
                output.push(self.acknowledgment());
            }
        }
        if !output.is_empty() {
            self.last_send = now;
        }
        Some((delivered, output))
    }
    pub fn tick(&mut self, now: u64) -> Option<Vec<Vec<u8>>> {
        let mut output = Vec::new();
        if !self.established {
            if !self.server && (self.last_send == 0 || now.saturating_sub(self.last_send) >= 800) {
                output.push(self.syn());
                self.last_send = now;
            }
            return Some(output);
        }
        // Fast recovery refreshes an older packet's timer independently.
        // A later missing packet must still retain its own deadline.
        let timeout = self.retransmit_ms();
        let timed_out = self.unacked.iter().any(|p| now.saturating_sub(p.sent) >= timeout.max(p.timeout));
        if timed_out || self.unacked.iter().any(|p| p.fast_retry) {
            // Several gaps from one flight are a single congestion event.
            // A fresh timer expiration may reduce the rate again.
            if timed_out || self.recovery_end.is_none() {
                self.reduce_congestion(now);
                self.cwr_pending = true;
                self.recovery_end = Some(self.next.wrapping_sub(1));
            }
            let mut retransmit = Vec::new();
            for p in &mut self.unacked {
                if p.fast_retry || now.saturating_sub(p.sent) >= timeout.max(p.timeout) {
                    crate::cadence::trace(if self.server {"udp_retry_host"} else {"udp_retry_client"},
                        p.sequence as u64, now.saturating_sub(p.sent) as f64, f64::from(p.fast_retry));
                    if p.retries >= 15 {
                        return None;
                    }
                    p.retries += 1;
                    p.sent = now;
                    p.fast_retry = false;
                    p.later_acks = 0;
                    p.timeout = p.timeout.max(timeout);
                    retransmit.push((p.sequence, p.payload.clone()));
                    self.retransmits += 1;
                }
            }
            for (seq, bytes) in retransmit {
                output.push(self.data(seq, &bytes));
            }
        }
        let allowed = usize::from(self.peer_window).min(self.congestion as usize);
        while self.unacked.len() < allowed
            && !self.pending.is_empty()
            && self.unacked.front().is_none_or(|oldest| {
                self.next.wrapping_sub(oldest.sequence) < u32::from(self.peer_window)
            })
        {
            let payload = self
                .pending
                .drain(..self.pending.len().min(PAYLOAD))
                .collect::<Vec<_>>();
            let sequence = self.next;
            self.next = self.next.wrapping_add(1);
            output.push(self.data(sequence, &payload));
            self.unacked.push_back(Outstanding {
                sequence,
                payload,
                sent: now,
                retries: 0,
                later_acks: 0,
                fast_retry: false,
                timeout,
            });
        }
        if output.is_empty() && now.saturating_sub(self.last_send) >= KEEPALIVE_MS {
            output.push(self.acknowledgment());
        }
        if !output.is_empty() {
            self.last_send = now;
        }
        Some(output)
    }
    pub fn trace(&self) {
        crate::cadence::trace(if self.server {"udp_flow_host"} else {"udp_flow_client"},
            self.pending.len() as u64, self.unacked.len() as f64, self.congestion);
    }
    fn retransmit_ms(&self) -> u64 {
        self.rtt_ms.unwrap_or(0).saturating_mul(2)
            .max(if self.version == 1 { 500 } else { 300 })
    }
    fn reduce_congestion(&mut self, now: u64) {
        // MS-RDPEUDP 3.1.1.8: several losses within one round trip are one
        // congestion event. Staggered packet timers must not repeatedly halve
        // a healthy WAN's window to two packets during the same loss flight.
        if self.last_decrease.is_none_or(|last| now.saturating_sub(last) >= self.rtt_ms.unwrap_or(150).max(1)) {
            let previous = self.congestion;
            self.congestion = (self.congestion / 2.0).max(2.0);
            self.slow_start_threshold = self.congestion;
            self.last_decrease = Some(now);
            crate::cadence::trace(if self.server {"udp_reduce_host"} else {"udp_reduce_client"},
                self.rtt_ms.unwrap_or(0), previous, self.congestion);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_keepalives_are_sparse_but_new_data_is_immediate() {
        let mut sender = Reliable::new(true, 20);
        sender.established = true;
        sender.last_send = 100;
        for now in 101..5100 {
            assert!(sender.tick(now).unwrap().is_empty());
        }
        let keepalive = sender.tick(5100).unwrap();
        assert_eq!(keepalive.len(), 1);
        assert!(Packet::parse(&keepalive[0]).unwrap().payload.is_none());
        assert!(sender.enqueue(b"changed desktop"));
        let sent = sender.tick(5101).unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(Packet::parse(&sent[0]).unwrap().payload.unwrap().1, b"changed desktop");
        assert!(sender.tick(5102).unwrap().is_empty());
        assert_eq!(sender.tick(5401).unwrap().len(), 1, "Loss recovery must not wait for keepalive");
    }

    #[test]
    fn receiving_empty_keepalives_cannot_postpone_our_own_forever() {
        let mut receiver = Reliable::new(true, 20);
        receiver.established = true;
        receiver.last_send = 100;
        let mut peer = Reliable::new(false, 40);
        peer.established = true;
        for now in (1100..5100).step_by(1000) {
            let (_, reply) = receiver.receive(&peer.acknowledgment(), now).unwrap();
            assert!(reply.is_empty());
            assert!(receiver.tick(now).unwrap().is_empty());
        }
        assert_eq!(receiver.tick(5100).unwrap().len(), 1);
    }

    #[test]
    fn expanded_window_preserves_a_reversed_full_flight_across_sequence_wrap() {
        let mut sender = Reliable::new(false, u32::MAX - 10);
        sender.established = true;
        sender.peer_window = WINDOW as u16;
        sender.congestion = WINDOW as f64;
        sender.receive = Some(501);
        let mut receiver = Reliable::new(true, 500);
        receiver.established = true;
        receiver.receive = Some(sender.next);
        let bytes = vec![17; PAYLOAD * WINDOW as usize];
        assert!(sender.enqueue(&bytes));
        let packets = sender.tick(1).unwrap();
        assert_eq!(packets.len(), WINDOW as usize);
        let mut delivered = Vec::new();
        for packet in packets.iter().rev() {
            let (chunks, replies) = receiver.receive(packet, 10).unwrap();
            delivered.extend(chunks.into_iter().flatten());
            for reply in replies { sender.receive(&reply, 20).unwrap(); }
        }
        assert_eq!(delivered, bytes);
        assert!(sender.unacked.is_empty());
    }
    #[test]
    fn largest_fragment_still_fits_with_maximum_selective_ack_overhead() {
        let mut endpoint = Reliable::new(false, 100);
        endpoint.highest = Some(99);
        endpoint.ack_of_acks = Some(5);
        for delta in (0..WINDOW).step_by(2) {
            endpoint.history.push_back(99u32.wrapping_sub(delta));
        }
        let packet = endpoint.data(101, &vec![17; PAYLOAD]);
        assert!(packet.len() <= 1132);
        let parsed = Packet::parse(&packet).unwrap();
        for delta in 0..WINDOW {
            assert_eq!(parsed.acknowledges(99u32.wrapping_sub(delta)), delta % 2 == 0);
        }
        assert_eq!(parsed.payload.unwrap().1, vec![17; PAYLOAD]);
    }
    #[test]
    fn startup_doubles_a_full_flight_then_loss_switches_to_additive_growth() {
        let mut sender=Reliable::new(false,10);
        sender.established=true; sender.peer_window=128; sender.receive=Some(501);
        let mut receiver=Reliable::new(true,500);
        receiver.established=true; receiver.receive=Some(11);
        assert!(sender.enqueue(&vec![7;PAYLOAD*16]));
        let first=sender.tick(1).unwrap(); assert_eq!(first.len(),4);
        for bytes in first {for ack in receiver.receive(&bytes,61).unwrap().1 {
            sender.receive(&ack,121).unwrap();
        }}
        assert_eq!(sender.congestion,8.0);
        let next=sender.tick(122).unwrap(); assert_eq!(next.len(),8);
        sender.reduce_congestion(123);
        assert_eq!(sender.congestion,4.0);
        for bytes in next {for ack in receiver.receive(&bytes,182).unwrap().1 {
            sender.receive(&ack,242).unwrap();
        }}
        assert!(sender.congestion<6.0,"A loss must end exponential startup");
    }
    #[test]
    fn staggered_loss_timers_reduce_congestion_once_per_round_trip() {
        let mut sender = Reliable::new(false, 100);
        sender.established = true;
        sender.peer_window = 128;
        sender.congestion = 64.0;
        sender.rtt_ms = Some(120);
        for index in 0..3 {
            sender.unacked.push_back(Outstanding { sequence: 101 + index,
                payload: vec![7], sent: u64::from(index) * 20,
                retries: 0, later_acks: 0, fast_retry: false, timeout: 300 });
        }
        sender.next = 104;
        assert_eq!(sender.tick(300).unwrap().len(), 1);
        assert_eq!(sender.congestion, 32.0);
        assert_eq!(sender.tick(320).unwrap().len(), 1);
        assert_eq!(sender.tick(340).unwrap().len(), 1);
        assert_eq!(sender.congestion, 32.0);
        assert_eq!(sender.tick(600).unwrap().len(), 1);
        assert_eq!(sender.congestion, 16.0);
    }
    #[test]
    fn retransmission_deadline_covers_twice_the_measured_round_trip() {
        let mut sender = Reliable::new(false, 100);
        sender.rtt_ms = Some(450);
        assert_eq!(sender.retransmit_ms(), 900);
        sender.established = true;
        sender.unacked.push_back(Outstanding {sequence:101,payload:vec![7],sent:0,
            retries:0,later_acks:0,fast_retry:false,timeout:300});
        assert!(sender.tick(899).unwrap().iter().all(|p|Packet::parse(p).unwrap().payload.is_none()));
        assert_eq!(sender.tick(900).unwrap().len(),1);
        sender.rtt_ms = Some(20);
        assert_eq!(sender.retransmit_ms(), 300);
        assert!(sender.tick(1200).unwrap().iter().all(|p|Packet::parse(p).unwrap().payload.is_none()),
            "A retry must retain its established deadline");
        assert_eq!(sender.tick(1800).unwrap().len(),1);
        sender.version = 1;
        assert_eq!(sender.retransmit_ms(), 500);
    }
    fn flight(initial: u32) -> (Reliable, Reliable, Vec<Vec<u8>>) {
        let mut sender = Reliable::new(false, initial);
        sender.established = true;
        sender.peer_window = 16;
        sender.congestion = 16.0;
        sender.receive = Some(501);
        let mut receiver = Reliable::new(true, 500);
        receiver.established = true;
        receiver.receive = Some(initial.wrapping_add(1));
        assert!(sender.enqueue(&vec![27; PAYLOAD * 8]));
        let packets = sender.tick(1).unwrap();
        (sender, receiver, packets)
    }
    #[test]
    fn selective_loss_recovers_before_the_timer_and_preserves_tls_order_across_wrap() {
        for initial in [100, u32::MAX - 2] {
            let (mut sender, mut receiver, packets) = flight(initial);
            // One-way latency 60 ms. The first source packet is lost.
            let mut feedback = Vec::new();
            for packet in &packets[1..] {
                let (chunks, replies) = receiver.receive(packet, 61).unwrap();
                assert!(chunks.is_empty());
                feedback.extend(replies);
            }
            for reply in feedback { sender.receive(&reply, 121).unwrap(); }
            let repairs = sender.tick(121).unwrap();
            assert_eq!(repairs.len(), 1);
            assert_eq!(sender.retransmits, 1);
            assert_eq!(Packet::parse(&repairs[0]).unwrap().payload,
                Packet::parse(&packets[0]).unwrap().payload);
            assert_ne!(Packet::parse(&repairs[0]).unwrap().flags & 0x40, 0);
            let (chunks, replies) = receiver.receive(&repairs[0], 181).unwrap();
            assert_eq!(chunks.concat(), vec![27; PAYLOAD * 8]);
            for reply in replies { sender.receive(&reply, 241).unwrap(); }
            assert!(sender.unacked.is_empty());
        }
    }
    #[test]
    fn duplicate_ack_vectors_and_two_reordered_packets_do_not_trigger_fast_retries() {
        let (mut sender, mut receiver, packets) = flight(100);
        for packet in &packets[1..3] {
            let reply = receiver.receive(packet, 61).unwrap().1.remove(0);
            for _ in 0..10 { sender.receive(&reply, 121).unwrap(); }
        }
        assert!(sender.tick(121).unwrap().is_empty());
        assert_eq!(sender.retransmits, 0);
        // The delayed original arrives before the third later packet.
        let (_, replies) = receiver.receive(&packets[0], 122).unwrap();
        for reply in replies { sender.receive(&reply, 182).unwrap(); }
        assert!(sender.tick(182).unwrap().is_empty());
        assert_eq!(sender.retransmits, 0);
    }
    #[test]
    fn multiple_gaps_in_one_flight_reduce_congestion_once_and_retry_once() {
        let (mut sender, mut receiver, packets) = flight(100);
        for index in [1, 3, 4] {
            for reply in receiver.receive(&packets[index], 61).unwrap().1 {
                sender.receive(&reply, 121).unwrap();
            }
        }
        assert_eq!(sender.tick(121).unwrap().len(), 1);
        for reply in receiver.receive(&packets[5], 62).unwrap().1 {
            sender.receive(&reply, 122).unwrap();
        }
        let congestion = sender.congestion;
        assert_eq!(sender.tick(122).unwrap().len(), 1);
        assert_eq!(sender.congestion, congestion);
        let reply = receiver.acknowledgment();
        for _ in 0..20 { sender.receive(&reply, 123).unwrap(); }
        assert!(sender.tick(123).unwrap().is_empty());
        // Lost repairs still use the bounded timer recovery path.
        assert_eq!(sender.tick(301).unwrap().len(), 2);
        assert_eq!(sender.tick(422).unwrap().len(), 2);
    }
    #[test]
    fn congestion_notification_is_answered_once_then_awaits_the_response_ack() {
        let mut sender = Reliable::new(false, 10);
        sender.established = true;
        sender.receive = Some(101);
        sender.congestion = 8.0;
        let mut peer = Reliable::new(true, 100);
        peer.receive = Some(11);
        let mut notification = peer.acknowledgment();
        notification[6..8].copy_from_slice(&(ACK | 0x20).to_be_bytes());
        sender.receive(&notification, 1).unwrap();
        assert_eq!(sender.congestion, 4.0);
        sender.receive(&notification, 2).unwrap();
        assert_eq!(sender.congestion, 4.0);
        let response = sender.data(11, b"response");
        assert_ne!(Packet::parse(&response).unwrap().flags & 0x40, 0);
        assert_eq!(
            Packet::parse(&sender.data(12, b"next")).unwrap().flags & 0x40,
            0
        );
        sender.receive(&notification, 3).unwrap();
        assert_eq!(sender.congestion, 4.0);
    }
    #[test]
    fn selectively_acked_packets_cannot_advance_beyond_a_gap_in_the_receive_window() {
        let mut sender = Reliable::new(false, u32::MAX - 2);
        sender.established = true;
        sender.peer_window = 4;
        sender.congestion = 64.0;
        sender.next = 2;
        sender.unacked.push_back(Outstanding {
            sequence: u32::MAX - 1,
            payload: vec![1],
            sent: 1,
            retries: 0,
            later_acks: 0,
            fast_retry: false,
            timeout: 300,
        });
        assert!(sender.enqueue(&vec![2; 4000]));
        assert!(sender.tick(2).unwrap().is_empty());
        sender.unacked.clear();
        assert_eq!(sender.tick(3).unwrap().len(), 4);
    }
    #[test]
    fn retransmission_advances_coded_sequence_and_ack_reset_trims_history() {
        let mut sender = Reliable::new(false, 100);
        let first = sender.data(101, b"same TLS bytes");
        let retry = sender.data(101, b"same TLS bytes");
        let at = 8 + sender.vector().len();
        assert_eq!(u32be(&first, at), Some(101));
        assert_eq!(u32be(&retry, at), Some(102));
        assert_eq!(
            Packet::parse(&first).unwrap().payload,
            Packet::parse(&retry).unwrap().payload
        );
        let mut receiver = Reliable::new(true, 200);
        receiver.established = true;
        receiver.receive = Some(104);
        receiver.highest = Some(103);
        receiver.history.extend([101, 102, 103]);
        sender.ack_of_acks = Some(102);
        receiver.receive(&sender.acknowledgment(), 1).unwrap();
        assert_eq!(receiver.history, [103]);
        assert_eq!(receiver.vector(), [0, 1, 0, 0]);
        sender.ack_of_acks = Some(103);
        receiver.receive(&sender.acknowledgment(), 2).unwrap();
        assert!(receiver.history.is_empty());
        assert_eq!(receiver.vector(), [0, 0, 0, 0]);
    }
    #[test]
    fn windows_zero_length_run_acknowledges_one_datagram() {
        let bytes = [0x61, 0xf4, 0x54, 0xd0, 0, 200, 4, 4, 0, 1, 0, 0];
        assert_eq!(Packet::parse(&bytes).unwrap().acknowledged, [0x61f454d0]);
        let mut endpoint = Reliable::new(false, 9);
        endpoint.highest = Some(11);
        endpoint.history.push_back(11);
        assert_eq!(endpoint.vector(), [0, 1, 0, 0]);
        endpoint.highest = Some(12);
        endpoint.history.push_back(12);
        assert_eq!(endpoint.vector(), [0, 1, 1, 0]);
    }
    #[test]
    fn selective_ack_never_discards_a_missing_older_source_packet() {
        let mut a = Reliable::new(false, 10);
        let mut b = Reliable::new(true, 20);
        let syn = a.tick(1).unwrap().remove(0);
        let syn_ack = b.receive(&syn, 2).unwrap().1.remove(0);
        let ack = a.receive(&syn_ack, 3).unwrap().1.remove(0);
        b.receive(&ack, 4).unwrap();
        assert!(a.enqueue(&vec![7; 3000]));
        for packet in a.tick(5).unwrap() {
            if Packet::parse(&packet).unwrap().payload.unwrap().0 == 12 {
                continue;
            }
            for reply in b.receive(&packet, 6).unwrap().1 {
                a.receive(&reply, 7).unwrap();
            }
        }
        assert_eq!(a.unacked.len(), 1);
        assert_eq!(a.unacked[0].sequence, 12);
    }
    #[test]
    fn windows_fec_coded_numbers_do_not_discard_valid_source_data_or_acks() {
        let mut a = Reliable::new(false, 100);
        let mut bytes = a.data(111, b"encrypted TLS bytes");
        let at = 8 + a.vector().len();
        bytes[at..at + 4].copy_from_slice(&137u32.to_be_bytes());
        let packet = Packet::parse(&bytes).unwrap();
        assert_eq!(
            packet.payload,
            Some((111, b"encrypted TLS bytes".as_slice()))
        );
    }
    #[test]
    fn reordering_loss_duplicates_and_wrap_preserve_exact_bytes() {
        let mut a = Reliable::new(false, u32::MAX - 10);
        let mut b = Reliable::new(true, 500);
        let data = (0..100_000).map(|n| n as u8).collect::<Vec<_>>();
        assert!(a.enqueue(&data));
        let mut received = Vec::new();
        let mut wire = VecDeque::new();
        for now in (1..30_000).step_by(10) {
            for (to_server, endpoint) in [(true, &mut a), (false, &mut b)] {
                for bytes in endpoint.tick(now).unwrap() {
                    wire.push_back((to_server, bytes));
                }
            }
            let mut batch = wire.drain(..).collect::<Vec<_>>();
            batch.reverse();
            for (index, (to_server, bytes)) in batch.into_iter().enumerate() {
                if (now as usize + index) % 13 == 0 {
                    continue;
                }
                let endpoint = if to_server { &mut b } else { &mut a };
                if let Some((chunks, replies)) = endpoint.receive(&bytes, now) {
                    if to_server {
                        for chunk in chunks {
                            received.extend(chunk);
                        }
                    }
                    for reply in replies {
                        wire.push_back((!to_server, reply));
                    }
                    let duplicate = endpoint.receive(&bytes, now).unwrap().0;
                    assert!(duplicate.is_empty());
                }
            }
            if received.len() == data.len() {
                break;
            }
        }
        assert_eq!(received, data);
        assert!(a.retransmits > 0);
    }
    #[test]
    fn malformed_packets_and_queues_are_bounded() {
        for len in 0..4096 {
            let _ = Packet::parse(&vec![0xff; len]);
        }
        let mut endpoint = Reliable::new(false, 0);
        assert!(!endpoint.enqueue(&vec![0; MAX_QUEUE + 1]));
        let mut syn = endpoint.tick(1).unwrap().remove(0);
        assert!(routing_hash(&syn).is_none());
        // Standard Windows v3 SYN routing, including the word-byte order.
        syn[18..20].copy_from_slice(&0x101u16.to_be_bytes());
        for (index, word) in syn[20..52].chunks_exact_mut(4).enumerate() {
            word.copy_from_slice(&[
                (index * 4 + 3) as u8,
                (index * 4 + 2) as u8,
                (index * 4 + 1) as u8,
                (index * 4) as u8,
            ]);
        }
        for len in 0..52 {
            assert!(routing_hash(&syn[..len]).is_none());
        }
        assert_eq!(&syn[20..24], &[3, 2, 1, 0]);
        assert_eq!(
            routing_hash(&syn).unwrap(),
            std::array::from_fn(|n| n as u8)
        );
    }

    #[test]
    fn backpressure_retains_a_full_queue_until_acknowledged_bytes_drain() {
        let mut sender = Reliable::new(false, 100);
        sender.established = true;
        sender.peer_window = 128;
        sender.congestion = 128.0;
        sender.receive = Some(501);
        let mut receiver = Reliable::new(true, 500);
        receiver.established = true;
        receiver.receive = Some(101);
        let original = vec![27; MAX_QUEUE];
        assert!(sender.enqueue(&original));
        assert!(!sender.has_write_capacity());
        let retry = vec![41; 8192];
        assert!(!sender.enqueue(&retry));
        let mut delivered = Vec::new();
        let mut now = 1;
        while !sender.has_write_capacity() {
            for packet in sender.tick(now).unwrap() {
                let (chunks, replies) = receiver.receive(&packet, now + 1).unwrap();
                delivered.extend(chunks.into_iter().flatten());
                for reply in replies { sender.receive(&reply, now + 2).unwrap(); }
            }
            now += 3;
        }
        assert!(sender.enqueue(&retry));
        while !sender.pending.is_empty() || !sender.unacked.is_empty() {
            for packet in sender.tick(now).unwrap() {
                let (chunks, replies) = receiver.receive(&packet, now + 1).unwrap();
                delivered.extend(chunks.into_iter().flatten());
                for reply in replies { sender.receive(&reply, now + 2).unwrap(); }
            }
            now += 3;
        }
        assert_eq!(delivered, [original, retry].concat());
    }
}
