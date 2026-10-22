//! Negotiated FNRDP graphics extension. Standard RDPGFX remains the bootstrap
//! and fallback. This channel is never sent to an unmodified RDP client.
pub(crate) mod client;
pub(crate) mod decoder;
pub(crate) mod host;
mod flow;
mod reconstruction;
use crate::rdp::abi::*;
use std::collections::BTreeMap;
pub const NAME: &std::ffi::CStr = c"Fluff::FNRDP::Graphics::1";
pub const MAX_PACKET: usize = 32 * 1024 * 1024;
pub const MAX_PIXELS: usize = 33_554_432;
pub const MAX_IN_FLIGHT: usize = 32;
pub const MAX_QUEUED_BYTES: usize = MAX_PACKET * 2;
pub const HELLO: u8 = 1;
pub const FRAME: u8 = 2;
pub const ACK: u8 = 3;
pub const STOP: u8 = 4;
pub const REJECT: u8 = 5;
pub const RETRY_CPU: u8 = 6;
pub const FRAME_H264: u8 = 7;
pub const FRAME_H264_SPLIT: u8 = 8;
pub const PROBE: u8 = 9;
pub const AV1_H264_OFFER: &[u8] = b"AV1-H264-FULLCOLOR-2;ffmpeg";
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Av1,
    H264,
    H264Split,
}
impl Codec {
    pub fn name(self) -> &'static str {
        match self {
            Self::Av1 => "AV1",
            Self::H264 | Self::H264Split => "H.264",
        }
    }
    pub fn hello(self) -> &'static [u8] {
        match self {
            Self::Av1 => b"AV1-FULLCOLOR-1;libdav1d",
            Self::H264 => b"H264-FULLCOLOR-1;ffmpeg",
            Self::H264Split => b"H264-FULLCOLOR-2;ffmpeg",
        }
    }
    pub fn kind(self) -> u8 {
        match self {
            Self::Av1 => FRAME,
            Self::H264 => FRAME_H264,
            Self::H264Split => FRAME_H264_SPLIT,
        }
    }
    pub fn from_kind(kind: u8) -> Option<Self> {
        match kind {
            FRAME => Some(Self::Av1),
            FRAME_H264 => Some(Self::H264),
            FRAME_H264_SPLIT => Some(Self::H264Split),
            _ => None,
        }
    }
}
pub fn packet(kind: u8, id: u32, body: &[u8]) -> Vec<u8> {
    let mut bytes = b"FNG1".to_vec();
    bytes.push(kind);
    bytes.extend_from_slice(&[0; 3]);
    bytes.extend_from_slice(&id.to_le_bytes());
    bytes.extend_from_slice(body);
    bytes
}
pub fn parse(bytes: &[u8]) -> Option<(u8, u32, &[u8])> {
    if !(12..=MAX_PACKET).contains(&bytes.len())
        || bytes.get(..4)? != b"FNG1"
        || bytes[5..8] != [0; 3]
    {
        return None;
    }
    Some((
        bytes[4],
        u32::from_le_bytes(bytes[8..12].try_into().ok()?),
        &bytes[12..],
    ))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub id: u32,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}
pub struct Picture {
    pub rect: Rect,
    pub data: [Vec<u8>; 2],
}
pub struct Update {
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub pictures: Vec<Picture>,
}
fn area(w: u32, h: u32) -> Option<usize> {
    let n = (w as usize).checked_mul(h as usize)?;
    ((1..=16384).contains(&w) && (1..=16384).contains(&h) && n <= MAX_PIXELS).then_some(n)
}
impl Update {
    pub fn encode(&self) -> Option<Vec<u8>> {
        area(self.width, self.height)?;
        if self.pictures.is_empty() || self.pictures.len() > 128 {
            return None;
        }
        let mut bytes = self.generation.to_le_bytes().to_vec();
        for n in [self.width, self.height, self.pictures.len() as u32] {
            bytes.extend_from_slice(&n.to_le_bytes());
        }
        for p in &self.pictures {
            let r = p.rect;
            if r.id == 0
                || area(r.w, r.h).is_none()
                || r.x.checked_add(r.w)? > self.width
                || r.y.checked_add(r.h)? > self.height
            {
                return None;
            }
            for n in [
                r.id,
                r.x,
                r.y,
                r.w,
                r.h,
                p.data[0].len().try_into().ok()?,
                p.data[1].len().try_into().ok()?,
            ] {
                bytes.extend_from_slice(&n.to_le_bytes());
            }
            for data in &p.data {
                if data.is_empty() {
                    return None;
                }
                bytes.extend_from_slice(data);
            }
            if bytes.len() > MAX_PACKET - 12 {
                return None;
            }
        }
        Some(bytes)
    }
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_PACKET - 12 {
            return None;
        }
        let mut input = Reader(bytes);
        let generation = u64::from_le_bytes(input.take(8)?.try_into().ok()?);
        let (width, height, count) = (input.u32()?, input.u32()?, input.u32()?);
        area(width, height)?;
        if !(1..=128).contains(&count) {
            return None;
        }
        let mut pictures = Vec::new();
        let mut ids = std::collections::BTreeSet::new();
        for _ in 0..count {
            let r = Rect {
                id: input.u32()?,
                x: input.u32()?,
                y: input.u32()?,
                w: input.u32()?,
                h: input.u32()?,
            };
            let (a, b) = (input.u32()? as usize, input.u32()? as usize);
            area(r.w, r.h)?;
            if r.id == 0
                || !ids.insert(r.id)
                || r.x.checked_add(r.w)? > width
                || r.y.checked_add(r.h)? > height
                || a == 0
                || b == 0
            {
                return None;
            }
            pictures.push(Picture {
                rect: r,
                data: [input.take(a)?.to_vec(), input.take(b)?.to_vec()],
            });
        }
        if !input.0.is_empty() {
            return None;
        }
        Some(Self {
            generation,
            width,
            height,
            pictures,
        })
    }
}
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
}
pub struct Frame {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub images: Vec<crate::presentation::Image>,
    pub decoder: String,
    pub hardware: bool,
    pub fallback: String,
}
pub struct Desktop {
    codec: Codec,
    generation: Option<u64>,
    width: u32,
    height: u32,
    decoders: BTreeMap<u32, (Rect, decoder::Worker)>,
    images: BTreeMap<u32, crate::presentation::Image>,
    preference: decoder::Preference,
    status: BTreeMap<u32, (&'static str, bool, String)>,
}
impl Desktop {
    pub fn new() -> Self {
        Self::with_preference(decoder::Preference::configured())
    }
    pub fn with_preference(preference: decoder::Preference) -> Self {
        Self {
            codec: Codec::Av1,
            generation: None,
            width: 0,
            height: 0,
            decoders: BTreeMap::new(),
            images: BTreeMap::new(),
            preference,
            status: BTreeMap::new(),
        }
    }
    pub fn uses_hardware(&self) -> bool {
        self.decoders.values().any(|(_, worker)| worker.hardware)
    }
    pub fn decode_codec(&mut self, id: u32, update: Update, codec: Codec) -> Option<Frame> {
        area(update.width, update.height)?;
        if self.generation != Some(update.generation) || self.codec != codec {
            self.codec = codec;
            self.generation = Some(update.generation);
            self.width = update.width;
            self.height = update.height;
            self.decoders.clear();
            self.status.clear();
            self.images.clear();
        } else if self.width != update.width || self.height != update.height {
            return None;
        }
        let mut pending = Vec::new();
        for p in update.pictures {
            if !self.decoders.contains_key(&p.rect.id)
                && (self.decoders.len() >= 128
                    || self
                        .decoders
                        .values()
                        .map(|(r, _)| r.w as u64 * r.h as u64)
                        .sum::<u64>()
                        + p.rect.w as u64 * p.rect.h as u64
                        > MAX_PIXELS as u64)
            {
                return None;
            }
            if let std::collections::btree_map::Entry::Vacant(entry) =
                self.decoders.entry(p.rect.id)
            {
                entry.insert((
                    p.rect,
                    decoder::Worker::new_codec(p.rect.w, p.rect.h, self.preference, codec)?,
                ));
            }

            let (rect, decoder) = self.decoders.get_mut(&p.rect.id)?;
            if *rect != p.rect {
                return None;
            }
            if !decoder.submit(p.data) {
                return None;
            }
            pending.push(p.rect.id);
        }
        for id in pending {
            let (rect, decoder) = self.decoders.get(&id)?;
            let image = decoder.receive()?;
            self.status
                .insert(id, (image.backend, image.hardware, image.fallback));
            let timing=self.images.get(&id).and_then(|i|i.timing.clone()).unwrap_or_default();
            timing.lock().unwrap().decoded.record(std::time::Instant::now());
            let previous = self.images.insert(id, crate::presentation::Image {
                x: rect.x, y: rect.y, width: rect.w, height: rect.h,
                pixels: std::sync::Arc::new(image.pixels), revision: crate::presentation::revision(), timing:Some(timing),
                gpu:image.gpu,
            });
            if let Some(previous) = previous.and_then(|i| std::sync::Arc::try_unwrap(i.pixels).ok()) {
                decoder.recycle(previous);
            }
        }
        // Publish one immutable, complete desktop. No half-decoded monitor can
        // become visible. Compressed updates use a negotiated, bounded window;
        // decoded publication retains only the newest complete desktop.
        Some(Frame {
            id,
            width: self.width,
            height: self.height,
            images: self.images.values().cloned().collect(),
            decoder: self
                .status
                .values()
                .map(|s| s.0)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join(" + "),
            hardware: !self.status.is_empty() && self.status.values().all(|s| s.1),
            fallback: self
                .status
                .values()
                .map(|s| s.2.as_str())
                .filter(|s| !s.is_empty())
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join("; "),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_frame_validation_rejects_truncation_duplicates_and_impossible_rectangles() {
        let mut u = Update {
            generation: 7,
            width: 4480,
            height: 1440,
            pictures: vec![Picture {
                rect: Rect {
                    id: 1,
                    x: 1920,
                    y: 0,
                    w: 2560,
                    h: 1440,
                },
                data: [vec![1, 2], vec![3]],
            }],
        };
        let b = u.encode().unwrap();
        assert_eq!(
            Update::decode(&b).unwrap().pictures[0].rect,
            u.pictures[0].rect
        );
        for end in 0..b.len() {
            assert!(Update::decode(&b[..end]).is_none());
        }
        u.pictures[0].rect.x = u32::MAX;
        assert!(u.encode().is_none());
        assert!(parse(&packet(FRAME, 1, &vec![0; MAX_PACKET])).is_none());
    }
}
