//! Exact desktop updates using the standard RDP graphics bitmap cache.
//! Video retains its predictive encoder and native FNRDP transport. Only
//! losslessly painted pixels enter this bounded, connection-local cache.
use super::*;
use std::collections::{HashMap, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};

const EDGE: u32 = 64;
const SLOTS: usize = 768; // At most 12 MiB, below even the 16 MiB small cache.
const MAX_PIXELS: usize = 16 * 1024 * 1024;
const SETTLE: Duration = Duration::from_millis(350);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rect {
    pub surface: u16,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    left: u32,
    top: u32,
}
impl Rect {
    fn wire(self) -> HostRectangle {
        HostRectangle {
            left: self.x as u16,
            top: self.y as u16,
            right: (self.x + self.w) as u16,
            bottom: (self.y + self.h) as u16,
        }
    }
    fn pixels(self, frame: &[u8], width: u32) -> Vec<u8> {
        let mut data = Vec::with_capacity((self.w * self.h * 4) as usize);
        for y in self.top..self.top + self.h {
            let at = ((y * width + self.left) * 4) as usize;
            for pixel in frame[at..at + self.w as usize * 4].chunks_exact(4) {
                data.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
            }
        }
        data
    }
}
#[derive(Debug)]
pub(super) enum Op {
    Paint(Rect, Vec<u8>),
    Restore(Rect, u16),
    Store(Rect, u16, u64),
}
pub(super) enum Plan {
    Video(Vec<Rect>),
    Updates(Vec<Op>),
}
struct Entry {
    hash: u64,
    w: u32,
    h: u32,
    pixels: Vec<u8>,
}
#[derive(Default)]
struct Cache {
    slots: Vec<Entry>,
    index: HashMap<u64, Vec<usize>>,
    next: usize,
}
impl Cache {
    fn hash(w: u32, h: u32, pixels: &[u8]) -> u64 {
        let mut hash = DefaultHasher::new();
        (w, h, pixels).hash(&mut hash);
        hash.finish()
    }
    fn find(&self, rect: Rect, pixels: &[u8]) -> Option<u16> {
        let hash = Self::hash(rect.w, rect.h, pixels);
        self.index.get(&hash)?.iter().find_map(|&i| {
            let entry = &self.slots[i];
            (entry.w == rect.w && entry.h == rect.h && entry.pixels == pixels)
                .then_some((i + 1) as u16)
        })
    }
    fn insert(&mut self, rect: Rect, pixels: Vec<u8>) -> (u16, u64) {
        let hash = Self::hash(rect.w, rect.h, &pixels);
        let entry = Entry {
            hash,
            w: rect.w,
            h: rect.h,
            pixels,
        };
        let i = if self.slots.len() < SLOTS {
            self.slots.push(entry);
            self.slots.len() - 1
        } else {
            let i = self.next;
            let old = self.slots[i].hash;
            if let Some(indices) = self.index.get_mut(&old) {
                indices.retain(|&slot| slot != i);
                if indices.is_empty() {
                    self.index.remove(&old);
                }
            }
            self.slots[i] = entry;
            self.next = (i + 1) % SLOTS;
            i
        };
        self.index.entry(hash).or_default().push(i);
        // RDPGFX bitmap cache slots are one-based, unlike ClearCodec glyphs.
        ((i + 1) as u16, hash)
    }
}
struct Tile {
    rect: Rect,
    exact: bool,
}
pub(super) struct Desktop {
    width: u32,
    height: u32,
    previous: Vec<u8>,
    tiles: Vec<Tile>,
    cache: Cache,
    changed: Option<Instant>,
    moving: u8,
    refinement: Option<Instant>,
    refining: bool,
}
fn simple(pixels: &[u8]) -> bool {
    // Text and flat UI have long constant-color runs. Photographs and game
    // images do not. Never feed a detailed first-use image into the cache.
    let mut changes = 0;
    let mut previous = &[][..];
    for pixel in pixels.chunks_exact(4) {
        if pixel[..3] != *previous {
            changes += 1;
            previous = &pixel[..3];
        }
    }
    changes * 3 < pixels.len() / 4
}
impl Desktop {
    pub fn new(width: u32, height: u32, regions: &[(u16, u32, u32, u32, u32)]) -> Option<Self> {
        let pixels = (width as usize).checked_mul(height as usize)?;
        if width == 0 || height == 0 || pixels > MAX_PIXELS {
            return None;
        }
        let mut tiles = Vec::new();
        for &(surface, left, top, w, h) in regions {
            if w == 0 || h == 0 || left.checked_add(w)? > width || top.checked_add(h)? > height {
                return None;
            }
            for y in (0..h).step_by(EDGE as usize) {
                for x in (0..w).step_by(EDGE as usize) {
                    tiles.push(Tile {
                        rect: Rect {
                            surface,
                            x,
                            y,
                            w: EDGE.min(w - x),
                            h: EDGE.min(h - y),
                            left: left + x,
                            top: top + y,
                        },
                        exact: false,
                    });
                }
            }
        }
        Some(Self {
            width,
            height,
            previous: Vec::new(),
            tiles,
            cache: Cache::default(),
            changed: None,
            moving: 0,
            refinement: None,
            refining: false,
        })
    }
    pub fn due(&mut self, now: Instant) -> bool {
        if self
            .refinement
            .is_some_and(|at| now.saturating_duration_since(at) >= SETTLE)
        {
            self.refinement = None;
            self.refining = true;
            return true;
        }
        false
    }
    pub fn plan(&mut self, pixels: &[u8], now: Instant) -> Option<Plan> {
        if pixels.len() != self.width as usize * self.height as usize * 4 {
            return None;
        }
        let mut changed = Vec::new();
        for (i, tile) in self.tiles.iter().enumerate() {
            let r = tile.rect;
            let differs = self.previous.len() != pixels.len()
                || (r.top..r.top + r.h).any(|y| {
                    let at = ((y * self.width + r.left) * 4) as usize;
                    pixels[at..at + r.w as usize * 4]
                        .chunks_exact(4)
                        .zip(self.previous[at..at + r.w as usize * 4].chunks_exact(4))
                        .any(|(a, b)| a[..3] != b[..3])
                });
            if differs {
                changed.push(i);
            }
        }
        if !changed.is_empty() {
            self.refining = false;
            self.moving = if self
                .changed
                .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(100))
            {
                self.moving.saturating_add(1)
            } else {
                0
            };
            self.changed = Some(now);
        }
        let indices = if self.refining {
            self.tiles
                .iter()
                .enumerate()
                .filter_map(|(i, t)| (!t.exact).then_some(i))
                .collect::<Vec<_>>()
        } else {
            changed
        };
        let was_refining = self.refining;
        let busy = !self.refining && self.moving >= 2 && indices.len() * 4 > self.tiles.len();
        let mut candidates = Vec::new();
        let mut detailed = 0;
        if !busy {
            for &i in &indices {
                let rect = self.tiles[i].rect;
                let data = rect.pixels(pixels, self.width);
                let cached = self.cache.find(rect, &data);
                let eligible = cached.is_some() || simple(&data);
                detailed += usize::from(!eligible);
                if !self.refining || eligible {
                    candidates.push((i, data, cached));
                }
            }
        }
        if busy || (!self.refining && detailed > 0 && (indices.len() > 4 || self.moving >= 2)) {
            self.previous.clear();
            self.previous.extend_from_slice(pixels);
            let mut regions = Vec::new();
            for &i in &indices {
                let tile = &mut self.tiles[i];
                tile.exact = false;
                let r = tile.rect;
                if let Some(last) = regions.last_mut().filter(|last: &&mut Rect| {
                    last.surface == r.surface && last.y == r.y && last.h == r.h
                        && last.x + last.w == r.x
                }) {
                    last.w += r.w;
                } else {
                    regions.push(r);
                }
            }
            self.refinement = Some(now);
            return Some(Plan::Video(regions));
        }
        let mut ops = Vec::new();
        // Complete each horizontal band before adding it to the cache. A
        // restore never refers to a slot whose corresponding store is still
        // pending, including when the ring overwrites old cache entries.
        let mut at = 0;
        while at < candidates.len() {
            let first = self.tiles[candidates[at].0].rect;
            let end = candidates[at..]
                .iter()
                .position(|(i, _, _)| {
                    let r = self.tiles[*i].rect;
                    r.surface != first.surface || r.y != first.y
                })
                .map_or(candidates.len(), |n| at + n);
            let band = &mut candidates[at..end];
            for (i, data, cached) in band.iter_mut() {
                *cached = self.cache.find(self.tiles[*i].rect, data);
            }
            let mut cursor = 0;
            while cursor < band.len() {
                let (i, _, cached) = &band[cursor];
                let mut rect = self.tiles[*i].rect;
                if let Some(slot) = cached {
                    ops.push(Op::Restore(rect, *slot));
                    cursor += 1;
                    continue;
                }
                let mut count = 1;
                while cursor + count < band.len() {
                    let (next, _, cached) = &band[cursor + count];
                    let r = self.tiles[*next].rect;
                    if cached.is_some()
                        || r.x != rect.x + rect.w
                        || r.h != rect.h
                        || rect.w + r.w > 2048
                    {
                        break;
                    }
                    rect.w += r.w;
                    count += 1;
                }
                ops.push(Op::Paint(rect, rect.pixels(pixels, self.width)));
                cursor += count;
            }
            for (i, data, cached) in band.iter() {
                if cached.is_none() {
                    let r = self.tiles[*i].rect;
                    // A duplicate in this band can reuse an existing entry
                    // without sending another SurfaceToCache command.
                    if self.cache.find(r, data).is_none() {
                        let (slot, key) = self.cache.insert(r, data.clone());
                        ops.push(Op::Store(r, slot, key));
                    }
                }
                self.tiles[*i].exact = true;
            }
            at = end;
        }
        self.previous.clear();
        self.previous.extend_from_slice(pixels);
        self.refining = false;
        self.refinement = if was_refining || self.tiles.iter().all(|tile| tile.exact) {
            None
        } else {
            self.changed
        };
        Some(Plan::Updates(ops))
    }
}

pub(super) unsafe fn send(context: *mut HostGfx, ops: &[Op], start: &HostGfxStart) -> Option<u64> {
    if ops.is_empty() {
        return Some(0);
    }
    unsafe {
        if (*context)
            .StartFrame
            .is_none_or(|send| send(context, start) != 0)
        {
            return None;
        }
        let mut bytes = 0;
        for op in ops {
            let result = match op {
                Op::Paint(rect, data) => {
                    let mut command: HostGfxCommand = zero();
                    command.surfaceId = u32::from(rect.surface);
                    command.codecId = RDPGFX_CODECID_UNCOMPRESSED;
                    command.format = PIXEL_FORMAT_BGRX32;
                    command.left = rect.x;
                    command.top = rect.y;
                    command.right = rect.x + rect.w;
                    command.bottom = rect.y + rect.h;
                    command.width = rect.w;
                    command.height = rect.h;
                    command.data = data.as_ptr().cast_mut();
                    command.length = data.len() as u32;
                    bytes += data.len() as u64;
                    (*context)
                        .SurfaceCommand
                        .is_some_and(|send| send(context, &command) == 0)
                }
                Op::Restore(rect, slot) => {
                    let mut point = HostGfxPoint {
                        x: rect.x as u16,
                        y: rect.y as u16,
                    };
                    let pdu = HostGfxRestore {
                        cacheSlot: *slot,
                        surfaceId: rect.surface,
                        destPtsCount: 1,
                        destPts: &mut point,
                        ..zero()
                    };
                    bytes += 18;
                    (*context)
                        .CacheToSurface
                        .is_some_and(|send| send(context, &pdu) == 0)
                }
                Op::Store(rect, slot, key) => {
                    let pdu = HostGfxStore {
                        surfaceId: rect.surface,
                        cacheKey: *key,
                        cacheSlot: *slot,
                        rectSrc: rect.wire(),
                        ..zero()
                    };
                    bytes += 28;
                    (*context)
                        .SurfaceToCache
                        .is_some_and(|send| send(context, &pdu) == 0)
                }
            };
            if !result {
                return None;
            }
        }
        let end = HostGfxEnd {
            frameId: start.frameId,
        };
        (*context)
            .EndFrame
            .is_some_and(|send| send(context, &end) == 0)
            .then_some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Screen {
        pixels: Vec<u8>,
        width: u32,
        regions: Vec<(u16, u32, u32, u32, u32)>,
        cache: HashMap<u16, (u32, u32, Vec<u8>)>,
    }
    impl Screen {
        fn new(width: u32, height: u32, regions: &[(u16, u32, u32, u32, u32)]) -> Self {
            Self {
                pixels: vec![0; (width * height * 4) as usize],
                width,
                regions: regions.to_vec(),
                cache: HashMap::new(),
            }
        }
        fn target(&self, r: Rect) -> Rect {
            let &(_, x, y, w, h) = self.regions.iter().find(|p| p.0 == r.surface).unwrap();
            assert!(r.x + r.w <= w && r.y + r.h <= h);
            Rect {
                left: x + r.x,
                top: y + r.y,
                ..r
            }
        }
        fn apply(&mut self, plan: Plan) -> usize {
            let Plan::Updates(ops) = plan else {
                panic!("expected exact desktop update")
            };
            for op in &ops {
                match op {
                    Op::Paint(r, data) => self.paint(*r, data),
                    Op::Store(r, slot, _) => {
                        assert!((1..=SLOTS as u16).contains(slot));
                        let target = self.target(*r);
                        self.cache
                            .insert(*slot, (r.w, r.h, target.pixels(&self.pixels, self.width)));
                    }
                    Op::Restore(r, slot) => {
                        let (w, h, data) = self
                            .cache
                            .get(slot)
                            .expect("client cache entry must exist")
                            .clone();
                        assert_eq!((w, h), (r.w, r.h));
                        self.paint(*r, &data);
                    }
                }
            }
            assert!(
                self.cache.values().map(|v| v.2.len()).sum::<usize>()
                    <= SLOTS * (EDGE * EDGE * 4) as usize
            );
            ops.len()
        }
        fn paint(&mut self, r: Rect, data: &[u8]) {
            let target = self.target(r);
            assert_eq!(data.len(), (r.w * r.h * 4) as usize);
            for y in 0..r.h {
                let to = (((target.top + y) * self.width + target.left) * 4) as usize;
                let at = (y * r.w * 4) as usize;
                self.pixels[to..to + r.w as usize * 4]
                    .copy_from_slice(&data[at..at + r.w as usize * 4]);
            }
        }
    }
    fn page(w: u32, h: u32, revision: u32) -> Vec<u8> {
        let mut p = vec![255; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let tile = (x / EDGE) + (y / EDGE) * w.div_ceil(EDGE) + revision * 600;
                let a = ((y * w + x) * 4) as usize;
                p[a..a + 3].copy_from_slice(&[
                    (tile & 255) as u8,
                    ((tile >> 8) & 255) as u8,
                    ((tile >> 16) & 255) as u8,
                ]);
                if x % EDGE == 12 {
                    p[a..a + 3].copy_from_slice(&[240, 240, 240]);
                }
            }
        }
        p
    }
    #[test]
    fn cached_pages_and_small_changes_reconstruct_exact_pixels_without_idle_updates() {
        let regions = [(1, 0, 0, 256, 192)];
        let mut desktop = Desktop::new(256, 192, &regions).unwrap();
        let mut screen = Screen::new(256, 192, &regions);
        let now = Instant::now();
        let original = page(256, 192, 0);
        let other = page(256, 192, 1);
        for (i, source) in [&original, &other, &original].into_iter().enumerate() {
            let plan = desktop
                .plan(source, now + Duration::from_secs(i as u64))
                .unwrap();
            if i == 2 {
                let Plan::Updates(ops) = &plan else { panic!() };
                assert!(ops.iter().all(|op| matches!(op, Op::Restore(..))));
            }
            screen.apply(plan);
            assert_eq!(&screen.pixels, source);
        }
        assert_eq!(
            screen.apply(
                desktop
                    .plan(&original, now + Duration::from_secs(4))
                    .unwrap()
            ),
            0
        );
        assert!(!desktop.due(now + Duration::from_secs(8)));
        let mut alpha = original.clone();
        for p in alpha.chunks_exact_mut(4) {
            p[3] = 0;
        }
        assert_eq!(
            screen.apply(desktop.plan(&alpha, now + Duration::from_secs(9)).unwrap()),
            0
        );
    }
    #[test]
    fn bounded_cache_rollover_cannot_restore_reassigned_slots_or_cross_connections() {
        let (w, h) = (2048, 1024);
        let regions = [(1, 0, 0, w, h)];
        let mut desktop = Desktop::new(w, h, &regions).unwrap();
        let mut screen = Screen::new(w, h, &regions);
        let now = Instant::now();
        for (i, revision) in [0, 1, 0, 2, 1, 0].into_iter().enumerate() {
            let source = page(w, h, revision);
            screen.apply(
                desktop
                    .plan(&source, now + Duration::from_secs(i as u64))
                    .unwrap(),
            );
            assert_eq!(screen.pixels, source, "cache rollover frame {i}");
        }
        assert!(desktop.cache.slots.len() <= SLOTS);
        let mut fresh = Desktop::new(w, h, &regions).unwrap();
        let Plan::Updates(ops) = fresh.plan(&page(w, h, 0), now).unwrap() else {
            panic!()
        };
        assert!(!ops.iter().any(|op| matches!(op, Op::Restore(..))));
    }
    #[test]
    fn fractional_multiple_outputs_use_surface_relative_cache_coordinates() {
        let regions = [(1, 0, 0, 75, 98), (2, 75, 0, 75, 98)];
        let mut desktop = Desktop::new(150, 98, &regions).unwrap();
        let mut screen = Screen::new(150, 98, &regions);
        let now = Instant::now();
        for (i, revision) in [0, 1, 0].into_iter().enumerate() {
            let source = page(150, 98, revision);
            screen.apply(
                desktop
                    .plan(&source, now + Duration::from_secs(i as u64))
                    .unwrap(),
            );
            assert_eq!(screen.pixels, source);
        }
    }
    #[test]
    fn video_bypasses_exact_transfers_then_one_settling_update_repairs_only_ui() {
        let regions = [(1, 0, 0, 256, 192)];
        let mut desktop = Desktop::new(256, 192, &regions).unwrap();
        let now = Instant::now();
        let mut source = page(256, 192, 0);
        let mut random = 17u32;
        for y in 0..192 {
            for x in 0..128 {
                let a = ((y * 256 + x) * 4) as usize;
                for c in 0..3 {
                    random ^= random << 13;
                    random ^= random >> 17;
                    random ^= random << 5;
                    source[a + c] = random as u8;
                }
            }
        }
        assert!(matches!(desktop.plan(&source, now), Some(Plan::Video(_))));
        assert!(!desktop.due(now + Duration::from_millis(349)));
        assert!(desktop.due(now + SETTLE));
        let mut screen = Screen::new(256, 192, &regions);
        screen.apply(desktop.plan(&source, now + SETTLE).unwrap());
        for y in 0..192 {
            let a = ((y * 256 + 128) * 4) as usize;
            assert_eq!(&screen.pixels[a..a + 128 * 4], &source[a..a + 128 * 4]);
        }
        assert_eq!(&screen.pixels[..128 * 4], &vec![0; 128 * 4]);
        assert!(!desktop.due(now + Duration::from_secs(5)));
    }
    #[test]
    fn sustained_motion_uses_video_and_recovers_exact_desktop_after_it_stops() {
        let regions = [(1, 0, 0, 256, 192)];
        let mut desktop = Desktop::new(256, 192, &regions).unwrap();
        let now = Instant::now();
        let mut source = Vec::new();
        for i in 0..8 {
            source = page(256, 192, i);
            let plan = desktop
                .plan(&source, now + Duration::from_millis(u64::from(i) * 16))
                .unwrap();
            if i >= 2 {
                assert!(matches!(plan, Plan::Video(_)));
            }
        }
        assert!(desktop.due(now + Duration::from_secs(1)));
        let mut screen = Screen::new(256, 192, &regions);
        screen.apply(desktop.plan(&source, now + Duration::from_secs(1)).unwrap());
        assert_eq!(screen.pixels, source);
    }
    #[test]
    fn blurred_photographs_and_small_noisy_animations_do_not_flood_exact_updates() {
        let regions = [(1, 0, 0, 256, 192)];
        let now = Instant::now();
        let mut blurred = page(256, 192, 0);
        // Quantized, blurred photographs can repeat adjacent colors while
        // still being much more expensive to transmit than ordinary UI.
        for (i, pixel) in blurred.chunks_exact_mut(4).enumerate() {
            let value = (i / 2) as u32;
            pixel[..3].copy_from_slice(&[value as u8, (value >> 4) as u8, (value >> 9) as u8]);
        }
        assert!(!simple(&blurred));
        let mut desktop = Desktop::new(256, 192, &regions).unwrap();
        assert!(matches!(desktop.plan(&blurred, now), Some(Plan::Video(_))));
        assert!(desktop.due(now + SETTLE));
        let Some(Plan::Updates(ops)) = desktop.plan(&blurred, now + SETTLE) else {
            panic!()
        };
        assert!(ops.is_empty());
        assert!(!desktop.due(now + Duration::from_secs(5)));

        let mut desktop = Desktop::new(256, 192, &regions).unwrap();
        let mut source = page(256, 192, 0);
        desktop.plan(&source, now).unwrap();
        for frame in 1..=8 {
            for y in 0..64 {
                for x in 0..64 {
                    let at = (y * 256 + x) * 4;
                    source[at..at + 3].copy_from_slice(&[
                        (x + frame) as u8,
                        (y * 3 + frame) as u8,
                        (x ^ y ^ frame) as u8,
                    ]);
                }
            }
            let plan = desktop
                .plan(&source, now + Duration::from_millis(frame as u64 * 16))
                .unwrap();
            if frame >= 2 {
                assert!(matches!(plan, Plan::Video(_)));
            }
        }
    }
    #[test]
    fn invalid_geometry_and_short_frames_do_not_create_commands() {
        assert!(Desktop::new(0, 1, &[]).is_none());
        assert!(Desktop::new(16384, 16384, &[(1, 0, 0, 16384, 16384)]).is_none());
        assert!(Desktop::new(128, 128, &[(1, 100, 0, 64, 64)]).is_none());
        let mut desktop = Desktop::new(128, 128, &[(1, 0, 0, 128, 128)]).unwrap();
        assert!(desktop.plan(&[], Instant::now()).is_none());
        assert!(desktop.cache.slots.is_empty());
    }
}
