//! Lossless RDP8 bulk compression for the standard graphics DVC.
//! Uses segment-local matches, keeping the receiver's history identical to
//! the original stream. Already compressed or unknown packets pass unchanged.
const MAX: usize = 4 * 1024 * 1024;
#[derive(Default)]
pub(super) struct Flow {
    pending: Vec<Vec<u8>>,
    data: Vec<u8>,
    expected: usize,
    original_bytes: u64,
    sent_bytes: u64,
    compressed_messages: u64,
}
fn field(bytes: &[u8], at: usize, size: usize) -> Option<usize> {
    let mut value = [0; 4];
    value[..size].copy_from_slice(bytes.get(at..at + size)?);
    Some(u32::from_le_bytes(value) as usize)
}
impl Flow {
    pub fn push(&mut self, bytes: &[u8], id: u32) -> Vec<Vec<u8>> {
        let Some(&header) = bytes.first() else {
            return self.flush(bytes);
        };
        let command = header >> 4;
        let Some(size) = [1, 2, 4].get((header & 3) as usize).copied() else {
            return self.flush(bytes);
        };
        let mut at = 1 + size;
        if command == 2 {
            if !self.pending.is_empty() {
                return self.flush(bytes);
            }
            let Some(length_size) = [1, 2, 4].get(((header >> 2) & 3) as usize).copied() else {
                return self.flush(bytes);
            };
            let Some(expected) = field(bytes, at, length_size) else {
                return self.flush(bytes);
            };
            if expected == 0 || expected > MAX {
                return self.flush(bytes);
            }
            self.expected = expected;
            at += length_size;
        } else if command != 3 {
            return self.flush(bytes);
        }
        let Some(payload) = bytes.get(at..) else {
            return self.flush(bytes);
        };
        if self.expected == 0 {
            let compressed = recompress(payload);
            self.measure(payload.len(), compressed.as_ref().map(Vec::len));
            return compressed.map_or_else(|| vec![bytes.to_vec()], |data| fragment(id, &data));
        }
        if payload.is_empty()
            || self.pending.len() >= 4096
            || self.data.len().saturating_add(payload.len()) > self.expected
        {
            return self.flush(bytes);
        }
        self.data.extend_from_slice(payload);
        self.pending.push(bytes.to_vec());
        if self.data.len() < self.expected {
            return Vec::new();
        }
        let compressed = recompress(&self.data);
        self.measure(self.data.len(), compressed.as_ref().map(Vec::len));
        let output = compressed
            .map(|b| fragment(id, &b))
            .unwrap_or_else(|| std::mem::take(&mut self.pending));
        self.pending.clear();
        self.data.clear();
        self.expected = 0;
        output
    }
    fn measure(&mut self, before: usize, after: Option<usize>) {
        self.original_bytes += before as u64;
        self.sent_bytes += after.unwrap_or(before) as u64;
        self.compressed_messages += u64::from(after.is_some());
    }
    fn flush(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        self.data.clear();
        self.expected = 0;
        let mut output = std::mem::take(&mut self.pending);
        output.push(bytes.to_vec());
        output
    }
}
impl Drop for Flow {
    fn drop(&mut self) {
        if self.original_bytes > 0
            && std::env::var("FNRDP_TRACE_GRAPHICS_BULK").as_deref() == Ok("1")
        {
            eprintln!(
                "RDP8 graphics bulk compression: {} -> {} bytes, {} compressed messages",
                self.original_bytes, self.sent_bytes, self.compressed_messages
            );
        }
    }
}
fn fragment(id: u32, data: &[u8]) -> Vec<Vec<u8>> {
    let mut output = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let first = at == 0 && data.len() > 1595;
        let mut packet = vec![if first { 0x2a } else { 0x32 }];
        packet.extend_from_slice(&id.to_le_bytes());
        if first {
            packet.extend_from_slice(&(data.len() as u32).to_le_bytes());
        }
        let count = (1600 - packet.len()).min(data.len() - at);
        packet.extend_from_slice(&data[at..at + count]);
        at += count;
        output.push(packet);
    }
    output
}
struct Bits {
    bytes: Vec<u8>,
    bits: usize,
}
impl Bits {
    fn put(&mut self, value: u32, count: usize) {
        for bit in (0..count).rev() {
            if self.bits % 8 == 0 {
                self.bytes.push(0);
            }
            if value & (1 << bit) != 0 {
                let last = self.bytes.len() - 1;
                self.bytes[last] |= 1 << (7 - self.bits % 8);
            }
            self.bits += 1;
        }
    }
    fn finish(mut self) -> Vec<u8> {
        self.bytes.push(((8 - self.bits % 8) % 8) as u8);
        self.bytes
    }
}
fn match_token(out: &mut Bits, distance: usize, length: usize) {
    // MS-RDPEGFX RDP8 match-distance prefix ranges.
    let (prefix, bits, extra, base) = match distance {
        1..=31 => (17, 5, 5, 0),
        32..=159 => (18, 5, 7, 32),
        160..=671 => (19, 5, 9, 160),
        672..=1695 => (20, 5, 10, 672),
        1696..=5791 => (21, 5, 12, 1696),
        5792..=22175 => (44, 6, 14, 5792),
        22176..=54943 => (45, 6, 15, 22176),
        _ => (92, 7, 18, 54944),
    };
    out.put(prefix, bits);
    out.put((distance - base) as u32, extra);
    let power = usize::BITS as usize - 1 - length.leading_zeros() as usize;
    out.put(1, 1);
    for _ in 2..power {
        out.put(1, 1);
    }
    out.put(0, 1);
    out.put((length - (1 << power)) as u32, power);
}
fn segment(input: &[u8]) -> Vec<u8> {
    let mut out = Bits {
        bytes: Vec::new(),
        bits: 0,
    };
    let mut table = vec![usize::MAX; 16384];
    let hash = |at: usize| {
        ((u32::from(input[at]).wrapping_mul(0x1e35a7bd)
            ^ u32::from(input[at + 1]).wrapping_mul(0x9e3779b1)
            ^ u32::from(input[at + 2])) as usize)
            & 16383
    };
    let mut at = 0;
    while at < input.len() {
        let mut length = 0;
        let mut distance = 0;
        if at + 3 <= input.len() {
            let key = hash(at);
            let old = table[key];
            table[key] = at;
            if old != usize::MAX && at - old <= 65535 && input[old..old + 3] == input[at..at + 3] {
                length = 3;
                distance = at - old;
                while at + length < input.len() && input[old + length] == input[at + length] {
                    length += 1;
                }
            }
        }
        if length >= 4 {
            match_token(&mut out, distance, length);
            for i in at + 1..at + length {
                if i + 3 <= input.len() {
                    table[hash(i)] = i;
                }
            }
            at += length;
        } else {
            match input[at] {
                0 => out.put(24, 5),
                1 => out.put(25, 5),
                2 => out.put(52, 6),
                3 => out.put(53, 6),
                255 => out.put(54, 6),
                value => out.put(u32::from(value), 9),
            }
            at += 1;
        }
    }
    let bytes = out.finish();
    if bytes.len() < input.len() {
        let mut out = vec![0x24];
        out.extend(bytes);
        out
    } else {
        let mut out = vec![4];
        out.extend_from_slice(input);
        out
    }
}
fn recompress(packet: &[u8]) -> Option<Vec<u8>> {
    if packet.len() < 128 || packet.len() > MAX {
        return None;
    }
    // Entropy-coded H.264 pixels cannot usefully be LZ-compressed again.
    // Avoid spending a frame's CPU budget searching those bytes for matches.
    let raw = match packet[0] {
        0xe0 if packet.get(1) == Some(&4) => packet.get(2..),
        0xe1 if packet.get(11) == Some(&4) => packet.get(12..),
        _ => None,
    };
    if raw.is_some_and(|data| {
        use crate::rdp::abi::{
            RDPGFX_CODECID_AVC420, RDPGFX_CODECID_AVC444, RDPGFX_CODECID_AVC444v2,
        };
        field(data, 0, 2) == Some(1)
            && field(data, 10, 2).is_some_and(|codec| {
                [
                    RDPGFX_CODECID_AVC420,
                    RDPGFX_CODECID_AVC444,
                    RDPGFX_CODECID_AVC444v2,
                ]
                .contains(&(codec as u32))
            })
    }) {
        return None;
    }
    let mut output = Vec::with_capacity(packet.len());
    match *packet.first()? {
        0xe0 => {
            if packet.get(1) != Some(&4) || packet.len() - 2 > 65535 {
                return None;
            }
            output.push(0xe0);
            output.extend(segment(&packet[2..]));
        }
        0xe1 => {
            let count = field(packet, 1, 2)?;
            let total = field(packet, 3, 4)?;
            if count == 0 || total > MAX {
                return None;
            }
            output.extend_from_slice(packet.get(..7)?);
            let mut at = 7;
            let mut sum = 0;
            for _ in 0..count {
                let size = field(packet, at, 4)?;
                at += 4;
                let data = packet.get(at..at.checked_add(size)?)?;
                at += size;
                if data.first() != Some(&4) || !(2..=65536).contains(&size) {
                    return None;
                }
                sum += size - 1;
                let encoded = segment(&data[1..]);
                output.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
                output.extend(encoded);
            }
            if at != packet.len() || sum != total {
                return None;
            }
        }
        _ => return None,
    }
    (output.len() + 32 < packet.len()).then_some(output)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::c_void, ptr};
    #[test]
    fn encoded_h264_video_bypasses_bulk_but_raw_surface_data_still_compresses() {
        use crate::rdp::abi::{
            RDPGFX_CODECID_AVC420, RDPGFX_CODECID_AVC444, RDPGFX_CODECID_AVC444v2,
        };
        for codec in [
            RDPGFX_CODECID_AVC420,
            RDPGFX_CODECID_AVC444,
            RDPGFX_CODECID_AVC444v2,
            0,
        ] {
            let mut data = vec![1, 0, 0, 0];
            data.extend_from_slice(&512u32.to_le_bytes());
            data.extend_from_slice(&1u16.to_le_bytes());
            data.extend_from_slice(&(codec as u16).to_le_bytes());
            data.resize(512, 0);
            let mut single = vec![0xe0, 4];
            single.extend_from_slice(&data);
            let mut multi = vec![0xe1, 1, 0];
            multi.extend_from_slice(&(data.len() as u32).to_le_bytes());
            multi.extend_from_slice(&((data.len() + 1) as u32).to_le_bytes());
            multi.push(4);
            multi.extend_from_slice(&data);
            for packet in [single, multi] {
                assert_eq!(recompress(&packet).is_none(), codec != 0);
            }
        }
    }
    unsafe extern "C" {
        fn zgfx_context_new(encoder: i32) -> *mut c_void;
        fn zgfx_context_free(context: *mut c_void);
        fn zgfx_decompress(
            context: *mut c_void,
            data: *const u8,
            length: u32,
            out: *mut *mut u8,
            size: *mut u32,
            flags: u32,
        ) -> i32;
        fn free(data: *mut c_void);
    }
    fn decode(context: *mut c_void, packet: &[u8]) -> Vec<u8> {
        unsafe {
            let mut data = ptr::null_mut();
            let mut size = 0;
            assert!(
                zgfx_decompress(
                    context,
                    packet.as_ptr(),
                    packet.len() as u32,
                    &mut data,
                    &mut size,
                    0
                ) > 0
            );
            let out = std::slice::from_raw_parts(data, size as usize).to_vec();
            free(data.cast());
            out
        }
    }
    #[test]
    fn system_decoder_accepts_lossless_matches_literals_and_boundaries() {
        unsafe {
            let decoder = zgfx_context_new(0);
            assert!(!decoder.is_null());
            for n in [128, 255, 1600, 32768, 65535] {
                for pattern in [
                    vec![0],
                    vec![255],
                    (0..=255).collect(),
                    b"FNRDP desktop rectangle / repeated text\0".to_vec(),
                ] {
                    let input: Vec<_> = (0..n).map(|i| pattern[i % pattern.len()]).collect();
                    let mut raw = vec![0xe0, 4];
                    raw.extend_from_slice(&input);
                    let encoded = recompress(&raw).unwrap_or_else(|| raw.clone());
                    assert_eq!(decode(decoder, &encoded), input);
                    assert_eq!(
                        decode(decoder, &raw),
                        input,
                        "alternating compressed/raw history"
                    );
                }
            }
            zgfx_context_free(decoder);
        }
    }
    #[test]
    fn distance_and_length_codes_match_the_independent_system_decoder() {
        unsafe {
            let decoder = zgfx_context_new(0);
            let seed: Vec<u8> = (0..65535).map(|i| (i * 37 % 251) as u8).collect();
            let mut raw = vec![0xe0, 4];
            raw.extend_from_slice(&seed);
            for distance in [
                1, 31, 32, 159, 160, 671, 672, 1695, 1696, 5791, 5792, 22175, 22176, 54943, 54944,
                65531,
            ] {
                for length in [4, 7, 8, 15, 16, 255, 1024, 65535] {
                    assert_eq!(decode(decoder, &raw), seed);
                    let mut bits = Bits {
                        bytes: Vec::new(),
                        bits: 0,
                    };
                    match_token(&mut bits, distance, length);
                    let mut packet = vec![0xe0, 0x24];
                    packet.extend(bits.finish());
                    let expected: Vec<_> = (0..length)
                        .map(|i| seed[seed.len() - distance + i % distance])
                        .collect();
                    assert_eq!(
                        decode(decoder, &packet),
                        expected,
                        "distance {distance}, length {length}"
                    );
                }
            }
            zgfx_context_free(decoder);
        }
    }
    #[test]
    fn mixed_stream_crosses_receiver_history_wrap_without_pixel_loss() {
        unsafe {
            let decoder = zgfx_context_new(0);
            let mut seed = 7u32;
            for frame in 0..96 {
                let size = if frame % 2 == 0 { 65535 } else { 32768 };
                let mut input = vec![0u8; size];
                for (i, p) in input.iter_mut().enumerate() {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    *p = match frame % 3 {
                        0 => 0,
                        1 => (seed >> 24) as u8,
                        _ => (i % 251) as u8,
                    };
                }
                let mut raw = vec![0xe0, 4];
                raw.extend_from_slice(&input);
                let packet = recompress(&raw).unwrap_or(raw);
                assert_eq!(
                    decode(decoder, &packet),
                    input,
                    "history wrap frame {frame}"
                );
            }
            zgfx_context_free(decoder);
        }
    }
    #[test]
    fn fragmented_messages_preserve_data_and_other_packets() {
        let input = b"owned desktop pixels".repeat(8000);
        let mut packet = vec![0xe1, 3, 0];
        packet.extend_from_slice(&(input.len() as u32).to_le_bytes());
        for chunk in input.chunks(65535) {
            packet.extend_from_slice(&((chunk.len() + 1) as u32).to_le_bytes());
            packet.push(4);
            packet.extend(chunk);
        }
        let mut flow = Flow::default();
        let mut output = Vec::new();
        for part in fragment(1234, &packet) {
            output.extend(flow.push(&part, 1234));
        }
        let mut assembled = Vec::new();
        for part in output {
            let at = if part[0] >> 4 == 2 { 9 } else { 5 };
            assembled.extend_from_slice(&part[at..]);
        }
        unsafe {
            let decoder = zgfx_context_new(0);
            assert_eq!(decode(decoder, &assembled), input);
            zgfx_context_free(decoder);
        }
        assert!(assembled.len() < packet.len() / 10);
        for bad in [vec![0xe1, 2], vec![0xe0, 0x24, 0], vec![1, 2, 3]] {
            assert!(recompress(&bad).is_none());
        }
        let malformed = [0x2a, 1, 0, 0, 0, 255, 255, 255, 255];
        assert_eq!(flow.push(&malformed, 1), vec![malformed.to_vec()]);
    }
}
