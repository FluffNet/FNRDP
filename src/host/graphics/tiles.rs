//! Independently encoded output surfaces. A wide desktop never needs a wide
//! H.264 picture: each monitor (or bounded part of a very large monitor) has
//! its own decoder history, mapped to its actual desktop position.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}
fn plan(monitors: &[HostGfxMonitor], w: u32, h: u32) -> Vec<Rect> {
    plan_limit(monitors, w, h, 4096)
}
fn plan_parallel(monitors: &[HostGfxMonitor], w: u32, h: u32, limit: u32) -> Vec<Rect> {
    let mut result = Vec::new();
    for monitor in monitors {
        for bounds in plan_limit(&[*monitor], w, h, 16384) {
            let columns = bounds.w.div_ceil(limit);
            let rows = bounds.h.div_ceil(limit);
            let tw = bounds.w.div_ceil(columns).div_ceil(32) * 32;
            let th = bounds.h.div_ceil(rows).div_ceil(16) * 16;
            for y in (0..bounds.h).step_by(th as usize) {
                for x in (0..bounds.w).step_by(tw as usize) {
                    result.push(Rect { x: bounds.x+x, y: bounds.y+y, w:tw.min(bounds.w-x), h:th.min(bounds.h-y) });
                }
            }
        }
    }
    result
}
fn plan_limit(monitors: &[HostGfxMonitor], w: u32, h: u32, limit: u32) -> Vec<Rect> {
    let mut result = Vec::new();
    for m in monitors {
        let left = m.left.max(0) as u32;
        let top = m.top.max(0) as u32;
        let right = (m.right.saturating_add(1).max(0) as u32).min(w);
        let bottom = (m.bottom.saturating_add(1).max(0) as u32).min(h);
        for y in (top..bottom).step_by(limit as usize) {
            for x in (left..right).step_by(limit as usize) {
                result.push(Rect {
                    x,
                    y,
                    w: (right - x).min(limit),
                    h: (bottom - y).min(limit),
                });
            }
        }
    }
    result
}
type EncodedOutput = (usize, Rect, [Vec<u8>; 2]);
// Until construction succeeds, every wire-side allocation needs rollback too.
// Dropping encoders alone does not release the client's offscreen surfaces.
struct CreatedSurfaces {
    context: *mut HostGfx,
    ids: Vec<u16>,
}
impl CreatedSurfaces {
    unsafe fn create(&mut self, create: &HostGfxCreate, map: &HostGfxMap) -> bool {
        unsafe {
            if (*self.context).CreateSurface.is_none_or(|send| send(self.context, create) != 0) {
                return false;
            }
            self.ids.push(create.surfaceId);
            (*self.context).MapSurfaceToOutput.is_some_and(|send| send(self.context, map) == 0)
        }
    }
    fn commit(mut self) { self.ids.clear(); }
}
impl Drop for CreatedSurfaces {
    fn drop(&mut self) {
        for &id in self.ids.iter().rev() {
            unsafe {
                if let Some(delete) = (*self.context).DeleteSurface {
                    let _ = delete(self.context, &HostGfxDelete { surfaceId: id });
                }
            }
        }
    }
}
#[cfg(test)]
mod allocation_tests {
    use super::*;
    #[derive(Default)]
    struct Client {
        live: std::collections::BTreeSet<u16>,
        deleted: Vec<u16>,
        fail_create: Option<u16>,
        fail_map: Option<u16>,
    }
    unsafe fn client<'a>(context: *mut HostGfx) -> &'a mut Client {
        unsafe { &mut *(*context).custom.cast::<Client>() }
    }
    unsafe extern "C" fn create(context: *mut HostGfx, pdu: *const HostGfxCreate) -> u32 {
        unsafe {
            let id = (*pdu).surfaceId;
            let client = client(context);
            if client.fail_create == Some(id) { return 8; }
            assert!(client.live.insert(id), "duplicate live surface");
            0
        }
    }
    unsafe extern "C" fn map(context: *mut HostGfx, pdu: *const HostGfxMap) -> u32 {
        unsafe { if client(context).fail_map == Some((*pdu).surfaceId) { 8 } else { 0 } }
    }
    unsafe extern "C" fn delete(context: *mut HostGfx, pdu: *const HostGfxDelete) -> u32 {
        unsafe {
            let client = client(context);
            assert!(client.live.remove(&(*pdu).surfaceId), "double/unowned deletion");
            client.deleted.push((*pdu).surfaceId);
        }
        0
    }
    #[test]
    fn failed_construction_rolls_back_client_allocations_and_success_transfers_ownership() {
        let mut client = Client::default();
        let mut context: HostGfx = zero();
        context.custom = (&mut client as *mut Client).cast();
        context.CreateSurface = Some(create);
        context.MapSurfaceToOutput = Some(map);
        context.DeleteSurface = Some(delete);
        for round in 0..2000 {
            client.fail_create = (round % 2 == 0).then_some(2);
            client.fail_map = (round % 2 != 0).then_some(2);
            let mut allocated = CreatedSurfaces { context: &mut context, ids: Vec::new() };
            for id in 0..=2 {
                let create = HostGfxCreate { surfaceId: id, width: 64, height: 64, ..zero() };
                let map = HostGfxMap { surfaceId: id, ..zero() };
                assert_eq!(unsafe { allocated.create(&create, &map) }, id != 2);
            }
            drop(allocated);
            assert!(client.live.is_empty(), "resources retained after failure {round}");
            assert_eq!(client.deleted, if round % 2 == 0 { vec![1, 0] } else { vec![2, 1, 0] });
            client.deleted.clear();
        }
        client.fail_create = None;
        client.fail_map = None;
        let mut allocated = CreatedSurfaces { context: &mut context, ids: Vec::new() };
        assert!(unsafe { allocated.create(&HostGfxCreate { surfaceId: 1, ..zero() }, &HostGfxMap { surfaceId: 1, ..zero() }) });
        allocated.commit();
        assert_eq!(client.live.into_iter().collect::<Vec<_>>(), vec![1]);
        assert!(client.deleted.is_empty(), "successful surfaces belong to Channel teardown");
    }
}
struct Surface {
    rect: Rect,
    encoder: super::worker::Worker,
    pixels: Vec<u8>,
    initialized: bool,
    capture:Option<std::sync::Arc<crate::host::desktop::dmabuf::Frame>>,
}
pub(super) struct Surfaces {
    entries: Vec<Surface>,
    completed: std::sync::Arc<crate::event::Ready>,
    pending: Option<Pending>,
    elapsed: Duration,
}
struct Pending {
    started: Instant,
    outputs: Vec<(usize, Rect, Option<super::worker::ResultFrame>)>,
}
impl Surfaces {
    pub fn pending(&self) -> bool { self.pending.is_some() }
    pub fn completion(&self) -> std::sync::Arc<crate::event::Ready> { self.completed.clone() }
    pub fn elapsed(&self) -> Duration { self.elapsed }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn regions(&self) -> Vec<(u16, u32, u32, u32, u32)> {
        self.entries
            .iter()
            .enumerate()
            .map(|(i, s)| ((i + 1) as u16, s.rect.x, s.rect.y, s.rect.w, s.rect.h))
            .collect()
    }
    pub fn invalidate_video(&mut self) {
        // Exact bitmap updates changed the displayed pixels without changing
        // codec reference pictures. The next video update must repaint even
        // if its source happens to match the last encoded video frame.
        for entry in &mut self.entries { entry.initialized = false; }
    }
    pub fn gpu_conversion(&self) -> bool {
        self.entries.iter().all(|s| s.encoder.gpu_conversion())
    }
    pub fn hardware(&self) -> bool {
        self.entries.iter().all(|s| {
            matches!(
                s.encoder.backend(),
                "h264_vaapi" | "h264_nvenc" | "av1_vaapi" | "av1_nvenc"
            )
        })
    }
    pub fn backend(&self) -> String {
        let mut names = Vec::new();
        for s in &self.entries {
            if !names.contains(&s.encoder.backend()) {
                names.push(s.encoder.backend());
            }
        }
        names.join(" + ")
    }
    pub fn status(&self) -> J {
        J::Array(
            self.entries
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    J::obj([
                        ("id", (i + 1).into()),
                        ("x", (s.rect.x as usize).into()),
                        ("y", (s.rect.y as usize).into()),
                        ("width", (s.rect.w as usize).into()),
                        ("height", (s.rect.h as usize).into()),
                        ("encoder", s.encoder.backend().into()),
                        ("gpuConversion", s.encoder.gpu_conversion().into()),
                        ("gpuCapture",s.encoder.gpu_capture().into()),
                    ])
                })
                .collect(),
        )
    }
    #[cfg(test)]
    pub unsafe fn new(
        context: *mut HostGfx,
        monitors: &[HostGfxMonitor],
        w: u32,
        h: u32,
        rate: f64,
    ) -> Option<Self> {
        unsafe { Self::new_mode(context, monitors, w, h, rate, Mode::Avc420) }
    }
    pub unsafe fn new_mode(
        context: *mut HostGfx,
        monitors: &[HostGfxMonitor],
        w: u32,
        h: u32,
        rate: f64,
        mode: Mode,
    ) -> Option<Self> {
        let rects = if let Some(limit) = std::env::var("FNRDP_HOST_SURFACE_LIMIT").ok().and_then(|s| s.parse::<u32>().ok()).filter(|n| (256..=4096).contains(n)) {
            plan_parallel(monitors, w, h, limit)
        } else if mode == Mode::Av1 {
            plan_limit(monitors, w, h, 8192)
        } else {
            plan(monitors, w, h)
        };
        if rects.is_empty() || rects.len() > 128 {
            return None;
        }
        let mut prepared = Vec::new();
        let completed = crate::event::Ready::new()?;
        for rect in rects {
            prepared.push((
                rect,
                super::worker::Worker::new_notifying(rect.w, rect.h, rate, mode, Some(completed.clone()))?,
            ));
        }
        let mut created = CreatedSurfaces { context, ids: Vec::new() };
        // Output gaps have no video stream. Paint a black backing surface once
        // so a smaller/portrait monitor cannot expose stale or white pixels.
        unsafe {
            let create = HostGfxCreate {
                surfaceId: 0,
                width: w as u16,
                height: h as u16,
                pixelFormat: GFX_PIXEL_FORMAT_XRGB_8888 as u8,
                ..zero()
            };
            let map = HostGfxMap {
                surfaceId: 0,
                reserved: 0,
                outputOriginX: 0,
                outputOriginY: 0,
            };
            let mut rect = HostRectangle {
                left: 0,
                top: 0,
                right: w as u16,
                bottom: h as u16,
            };
            let fill = HostGfxFill {
                surfaceId: 0,
                fillPixel: HostGfxColor {
                    B: 0,
                    G: 0,
                    R: 0,
                    XA: 255,
                },
                fillRectCount: 1,
                fillRects: &mut rect,
            };
            if !created.create(&create, &map)
                || (*context)
                    .SolidFill
                    .is_none_or(|send| send(context, &fill) != 0)
            {
                return None;
            }
        }
        let mut entries = Vec::new();
        for (index, (rect, encoder)) in prepared.into_iter().enumerate() {
            let id = (index + 1) as u16;
            let create = HostGfxCreate {
                surfaceId: id,
                width: rect.w as u16,
                height: rect.h as u16,
                pixelFormat: GFX_PIXEL_FORMAT_XRGB_8888 as u8,
                ..zero()
            };
            let map = HostGfxMap {
                surfaceId: id,
                reserved: 0,
                outputOriginX: rect.x,
                outputOriginY: rect.y,
            };
            unsafe {
                if !created.create(&create, &map) {
                    return None;
                }
            }
            eprintln!(
                "Graphics output surface {id}: {}x{} at {},{}, {}",
                rect.w,
                rect.h,
                rect.x,
                rect.y,
                encoder.backend()
            );
            entries.push(Surface {
                rect,
                encoder,
                pixels: vec![0; (rect.w * rect.h * 4) as usize],
                capture:None,
                initialized: false,
            });
        }
        created.commit();
        Some(Self { entries, completed, pending: None, elapsed: Duration::ZERO })
    }
    fn encode(
        &mut self,
        pixels: &[u8],
        w: u32,
        h: u32,
        damage: (u32, u32, u32, u32),
        mode: Mode,
        regions: &[desktop::Rect],
    ) -> Option<Vec<EncodedOutput>> {
        if pixels.len() != (w as usize).checked_mul(h as usize)?.checked_mul(4)? {
            return None;
        }
        let mut pending = Vec::new();
        for (index, surface) in self.entries.iter_mut().enumerate() {
            // Bitmap invalidation may have marked every encoder uninitialized.
            // Do not advance or repaint an untouched output's video history.
            if !regions.is_empty() && !regions.iter().any(|r| usize::from(r.surface) == index + 1) {
                continue;
            }
            let r = surface.rect;
            if surface.pixels.len() != (r.w*r.h*4) as usize {
                surface.pixels.resize((r.w*r.h*4) as usize,0);surface.initialized=false;
            }
            if surface.initialized
                && (damage.2 <= r.x
                    || damage.0 >= r.x + r.w
                    || damage.3 <= r.y
                    || damage.1 >= r.y + r.h)
            {
                continue;
            }
            let mut changed = !surface.initialized;
            for row in 0..r.h {
                let source = ((r.y + row) * w * 4 + r.x * 4) as usize;
                let target = (row * r.w * 4) as usize;
                let input = &pixels[source..source + (r.w * 4) as usize];
                let output = &mut surface.pixels[target..target + (r.w * 4) as usize];
                changed |= input != output;
                if input != output {
                    output.copy_from_slice(input);
                }
            }
            if !changed {
                continue;
            }
            if !surface
                .encoder
                .submit(std::mem::take(&mut surface.pixels), mode)
            {
                return None;
            }
            pending.push((index, r));
        }

        // All workers are already encoding. Collect their results before
        // emitting any surface command, preserving a complete frame.
        let mut encoded = Vec::with_capacity(pending.len());
        for (index, r) in pending {
            let result = self.entries[index].encoder.receive()?;
            self.entries[index].pixels = result.pixels;
            encoded.push((index, r, result.streams?));
        }
        Some(encoded)
    }
    pub fn send_native(
        &mut self,
        pixels: &[u8],
        size: (u32, u32),
        damage: (u32, u32, u32, u32),
        id: u32,
        generation: u64,
        native: &mut crate::native_graphics::host::Host,
    ) -> Option<Option<u64>> {
        let (w, h) = size;
        let mode = Mode::for_codec(native.codec);
        let pending = self.encode(pixels, w, h, damage, mode, &[])?;
        self.send_encoded(pending, size, id, generation, native)
    }
    pub fn cached_desktop(&self, w: u32, h: u32) -> Option<Vec<u8>> {
        if self.entries.iter().any(|s| {
            s.rect.x + s.rect.w > w
                || s.rect.y + s.rect.h > h
                || s.capture.as_ref().map_or(s.pixels.len(),|c|c.pixels().len()) != (s.rect.w * s.rect.h * 4) as usize
        }) {
            return None;
        }
        let mut pixels = vec![0; (w as usize).checked_mul(h as usize)?.checked_mul(4)?];
        for s in &self.entries {
            let source=s.capture.as_ref().map_or(s.pixels.as_slice(),|c|c.pixels());
            for row in 0..s.rect.h as usize {
                let from = row * s.rect.w as usize * 4;
                let to = ((s.rect.y as usize + row) * w as usize + s.rect.x as usize) * 4;
                pixels[to..to + s.rect.w as usize * 4]
                    .copy_from_slice(&source[from..from + s.rect.w as usize * 4]);
            }
        }
        Some(pixels)
    }
    pub fn send_outputs(
        &mut self,
        captures: &mut Vec<crate::host::desktop::CapturedOutput>,
        redraw: bool,
        size: (u32, u32),
        id: u32,
        generation: u64,
        native: &mut crate::native_graphics::host::Host,
    ) -> Option<Option<u64>> {
        let mode = Mode::for_codec(native.codec);
        if self.pending.is_none() {
            let started = Instant::now();
            let outputs = self.submit_outputs(captures, redraw, mode)?;
            if outputs.is_empty() { return Some(None); }
            self.pending = Some(Pending { started, outputs: outputs.into_iter().map(|(i, r)| (i, r, None)).collect() });
        }
        // Input, ACKs and device channels stay on the peer thread while its
        // exclusive encoder workers finish. Reset before checking the queues:
        // a concurrent completion either appears here or leaves a signalled
        // event for the next wait. Keep partial results until every output is
        // ready, preserving atomic multi-monitor updates.
        self.completed.reset();
        let pending = self.pending.as_mut()?;
        for (index, _, result) in &mut pending.outputs {
            if result.is_none() { *result = self.entries[*index].encoder.try_receive().ok()?; }
        }
        if pending.outputs.iter().any(|(_, _, r)| r.is_none()) { return Some(None); }
        let pending = self.pending.take()?;
        self.elapsed = pending.started.elapsed();
        let mut encoded = Vec::with_capacity(pending.outputs.len());
        for (index, rect, result) in pending.outputs {
            let result = result?;
            self.entries[index].pixels = result.pixels;
            encoded.push((index, rect, result.streams?));
        }
        self.send_encoded(encoded, size, id, generation, native)
    }
    fn encode_outputs(&mut self,captures:&mut Vec<crate::host::desktop::CapturedOutput>,redraw:bool,mode:Mode)->Option<Vec<EncodedOutput>> {
        let pending = self.submit_outputs(captures, redraw, mode)?;
        let mut encoded = Vec::with_capacity(pending.len());
        for (index, r) in pending {
            let result = self.entries[index].encoder.receive()?;
            self.entries[index].pixels = result.pixels;
            encoded.push((index, r, result.streams?));
        }
        Some(encoded)
    }
    fn submit_outputs(&mut self,captures:&mut Vec<crate::host::desktop::CapturedOutput>,redraw:bool,mode:Mode)->Option<Vec<(usize,Rect)>> {
        let mut pending = Vec::new();
        for (index, surface) in self.entries.iter_mut().enumerate() {
            let r = surface.rect;
            let input=captures.iter().find(|((w,h,_),x,y)|*x>=0 && *y>=0 && *x as u32==r.x && *y as u32==r.y && *w==r.w && *h==r.h);
            let gpu_capture=input.and_then(|((_,_,pixels),_,_)|pixels.dma()).or_else(||(redraw && input.is_none()).then(||surface.capture.clone()).flatten());
            if let Some(capture)=gpu_capture {
                if !surface.encoder.submit_capture(capture.clone(),mode){return None;}
                surface.capture=Some(capture);pending.push((index,r));continue;
            }
            let mut changed = redraw || !surface.initialized;
            if let Some(((w, h, pixels), x, y)) = captures.iter().find(|((w, h, _), x, y)| {
                *x >= 0
                    && *y >= 0
                    && *x as u32 <= r.x
                    && *y as u32 <= r.y
                    && *x as u64 + u64::from(*w) >= u64::from(r.x + r.w)
                    && *y as u64 + u64::from(*h) >= u64::from(r.y + r.h)
            }) {
                surface.capture=None;
                if surface.pixels.len() != (r.w*r.h*4) as usize {
                    surface.pixels.resize((r.w*r.h*4) as usize,0);changed=true;
                }
                if pixels.len() != (*w as usize).checked_mul(*h as usize)?.checked_mul(4)? {
                    return None;
                }
                for row in 0..r.h {
                    let from = (((r.y - *y as u32 + row) * w + r.x - *x as u32) * 4) as usize;
                    let to = (row * r.w * 4) as usize;
                    let input = &pixels[from..from + r.w as usize * 4];
                    let target = &mut surface.pixels[to..to + r.w as usize * 4];
                    if input != target {
                        changed = true;
                        target.copy_from_slice(input);
                    }
                }
            }
            if changed {
                if !surface
                    .encoder
                    .submit(std::mem::take(&mut surface.pixels), mode)
                {
                    return None;
                }
                pending.push((index, r));
            }
        }
        // Encoder jobs own their input copies. Return PipeWire sample leases
        // before waiting for the GPU or network, so neither output's capture
        // pool is pinned by a slower output's encode/delivery work.
        captures.clear();
        Some(pending)
    }
    pub unsafe fn send_compat_outputs(&mut self,context:*mut HostGfx,captures:&mut Vec<crate::host::desktop::CapturedOutput>,redraw:bool,mode:Mode,start:&HostGfxStart)->Option<Option<u64>> {
        let pending=self.encode_outputs(captures,redraw,mode)?;
        unsafe{self.send_compat_encoded(context,pending,mode,start,&[])}
    }
    fn send_encoded(
        &mut self,
        pending: Vec<EncodedOutput>,
        size: (u32, u32),
        id: u32,
        generation: u64,
        native: &mut crate::native_graphics::host::Host,
    ) -> Option<Option<u64>> {
        let (w, h) = size;
        if pending.is_empty() {
            return Some(None);
        }
        let indices = pending.iter().map(|p| p.0).collect::<Vec<_>>();
        let update = crate::native_graphics::Update {
            generation,
            width: w,
            height: h,
            pictures: pending
                .into_iter()
                .map(|(index, r, data)| crate::native_graphics::Picture {
                    rect: crate::native_graphics::Rect {
                        id: (index + 1) as u32,
                        x: r.x,
                        y: r.y,
                        w: r.w,
                        h: r.h,
                    },
                    data,
                })
                .collect(),
        };
        let bytes = native.send(id, &update)?;
        for index in indices {
            self.entries[index].initialized = true;
        }
        Some(Some(bytes))
    }
    /// Some(None) means no output changed, so no frame or ACK slot was used.
    /// All images are encoded before StartFrame, keeping the update atomic.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn send(
        &mut self,
        context: *mut HostGfx,
        pixels: &[u8],
        w: u32,
        h: u32,
        damage: (u32, u32, u32, u32),
        mode: Mode,
        start: &HostGfxStart,
        regions: &[desktop::Rect],
    ) -> Option<Option<u64>> {
        let pending = self.encode(pixels, w, h, damage, mode, regions)?;
        unsafe{self.send_compat_encoded(context,pending,mode,start,regions)}
    }
    unsafe fn send_compat_encoded(&mut self,context:*mut HostGfx,pending:Vec<EncodedOutput>,mode:Mode,start:&HostGfxStart,regions:&[desktop::Rect])->Option<Option<u64>> {
        if pending.is_empty() {
            return Some(None);
        }
        unsafe {
            let mut bytes = 0;
            if (*context)
                .StartFrame
                .is_none_or(|send| send(context, start) != 0)
            {
                return None;
            }
            for (index, r, mut streams) in pending {
                let mut region = HostRectangle {
                    left: 0,
                    top: 0,
                    right: r.w as u16,
                    bottom: r.h as u16,
                };
                let mut quality: HostH264Quality = zero();
                quality.qp = 22;
                quality.qualityVal = 90;
                let meta = HostH264Meta {
                    numRegionRects: 1,
                    regionRects: &mut region,
                    quantQualityVals: (&mut quality as *mut HostH264Quality).cast(),
                    ..zero()
                };
                let mut avc420: HostAvc420 = zero();
                let mut avc444: HostAvc444 = zero();
                let mut command: HostGfxCommand = zero();
                command.surfaceId = (index + 1) as u32;
                command.codecId = mode.id();
                command.format = PIXEL_FORMAT_BGRX32;
                command.right = r.w;
                command.bottom = r.h;
                command.width = r.w;
                command.height = r.h;
                if mode == Mode::Avc420 {
                    avc420.meta = meta;
                    avc420.data = streams[0].as_mut_ptr();
                    avc420.length = streams[0].len() as u32;
                    command.extra = (&mut avc420 as *mut HostAvc420).cast();
                } else {
                    for (part, data) in avc444.bitstream.iter_mut().zip(&mut streams) {
                        part.meta = meta;
                        part.data = data.as_mut_ptr();
                        part.length = data.len() as u32;
                    }
                    avc444.LC = 0;
                    avc444.cbAvc420EncodedBitstream1 = 14 + avc444.bitstream[0].length;
                    command.extra = (&mut avc444 as *mut HostAvc444).cast();
                }
                if !send_picture_regions(context, &command, &avc444, regions) {
                    return None;
                }
                bytes += streams.iter().map(|s| s.len() as u64).sum::<u64>();
                self.entries[index].initialized = true;
            }
            let end = HostGfxEnd {
                frameId: start.frameId,
            };
            if (*context)
                .EndFrame
                .is_none_or(|send| send(context, &end) != 0)
            {
                return None;
            }
            Some(Some(bytes))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Received {
        size: (u32, u32),
        decoder: H264,
        pixels: Vec<u8>,
        position: (u32, u32),
    }
    #[derive(Default)]
    struct Receiver {
        images: std::collections::BTreeMap<u16, Received>,
        events: Vec<(u8, u32)>,
        mapped: Vec<u16>,
    }
    unsafe fn receiver<'a>(context: *mut HostGfx) -> &'a mut Receiver {
        unsafe { &mut *(*context).custom.cast::<Receiver>() }
    }
    unsafe extern "C" fn created(context: *mut HostGfx, pdu: *const HostGfxCreate) -> u32 {
        unsafe {
            let p = &*pdu;
            let decoder = H264 { context: h264_context_new(0), invalidated: false, range: None };
            if h264_context_reset(decoder.context, p.width.into(), p.height.into()) == 0 {
                return 13;
            }
            receiver(context).images.insert(
                p.surfaceId,
                Received {
                    size: (p.width.into(), p.height.into()),
                    decoder,
                    pixels: vec![0; p.width as usize * p.height as usize * 4],
                    position: (0, 0),
                },
            );
            0
        }
    }
    unsafe extern "C" fn mapped(context: *mut HostGfx, pdu: *const HostGfxMap) -> u32 {
        unsafe {
            let p = &*pdu;
            receiver(context).mapped.push(p.surfaceId);
            receiver(context)
                .images
                .get_mut(&p.surfaceId)
                .unwrap()
                .position = (p.outputOriginX, p.outputOriginY);
            0
        }
    }
    unsafe extern "C" fn filled(context: *mut HostGfx, pdu: *const HostGfxFill) -> u32 {
        // Mapping clears the client's dirty region. Filling first would leave
        // white/stale pixels in the gaps between unequal monitor rectangles.
        unsafe {
            if receiver(context).mapped.contains(&(*pdu).surfaceId) {
                0
            } else {
                13
            }
        }
    }
    unsafe extern "C" fn begun(context: *mut HostGfx, pdu: *const HostGfxStart) -> u32 {
        unsafe {
            receiver(context).events.push((0, (*pdu).frameId));
            0
        }
    }
    unsafe extern "C" fn ended(context: *mut HostGfx, pdu: *const HostGfxEnd) -> u32 {
        unsafe {
            receiver(context).events.push((3, (*pdu).frameId));
            0
        }
    }
    unsafe extern "C" {
        fn avc420_decompress(context: *mut c_void, data: *const u8, size: u32,
            pixels: *mut u8, format: u32, stride: u32, width: u32, height: u32,
            rects: *const HostRectangle, count: u32) -> i32;
        fn avc444_decompress(
            context: *mut c_void,
            op: u8,
            rect: *const HostRectangle,
            count: u32,
            data: *const u8,
            size: u32,
            aux_rect: *const HostRectangle,
            aux_count: u32,
            aux: *const u8,
            aux_size: u32,
            pixels: *mut u8,
            format: u32,
            stride: u32,
            width: u32,
            height: u32,
            codec: u32,
        ) -> i32;
    }
    unsafe extern "C" fn picture(context: *mut HostGfx, command: *const HostGfxCommand) -> u32 {
        unsafe {
            let c = &*command;
            if c.codecId == RDPGFX_CODECID_AVC420 {
                let a = &*c.extra.cast::<HostAvc420>();
                let state = receiver(context);
                state.events.push((1, c.surfaceId));
                let image = state.images.get_mut(&(c.surfaceId as u16)).unwrap();
                return if avc420_decompress(image.decoder.context, a.data, a.length,
                    image.pixels.as_mut_ptr(), PIXEL_FORMAT_BGRX32, image.size.0*4,
                    image.size.0, image.size.1, a.meta.regionRects, a.meta.numRegionRects) < 0 { 13 } else { 0 };
            }
            let a = &*c.extra.cast::<HostAvc444>();
            let state = receiver(context);
            state.events.push((a.LC, c.surfaceId));
            let image = state.images.get_mut(&(c.surfaceId as u16)).unwrap();
            let s = &a.bitstream[0];
            if avc444_decompress(
                image.decoder.context,
                a.LC,
                s.meta.regionRects,
                s.meta.numRegionRects,
                s.data,
                s.length,
                ptr::null(),
                0,
                ptr::null(),
                0,
                image.pixels.as_mut_ptr(),
                PIXEL_FORMAT_BGRX32,
                image.size.0 * 4,
                image.size.0,
                image.size.1,
                c.codecId,
            ) < 0
            {
                13
            } else {
                0
            }
        }
    }
    fn roundtrip(hardware: bool) {
        let layouts = if hardware {
            vec![(2560, 1440, 1920, 1080), (1440, 2560, 1920, 1080)]
        } else {
            vec![(320, 256, 288, 192)]
        };
        for (aw, ah, bw, bh) in layouts {
            let (w, h) = (aw + bw, ah.max(bh));
            let monitors = [
                HostGfxMonitor {
                    left: bw as i32,
                    top: 0,
                    right: w as i32 - 1,
                    bottom: ah as i32 - 1,
                    flags: 1,
                },
                HostGfxMonitor {
                    left: 0,
                    top: 0,
                    right: bw as i32 - 1,
                    bottom: bh as i32 - 1,
                    flags: 0,
                },
            ];
            let mut state = Receiver::default();
            let mut context: HostGfx = zero();
            context.custom = (&mut state as *mut Receiver).cast();
            context.CreateSurface = Some(created);
            context.MapSurfaceToOutput = Some(mapped);
            context.SolidFill = Some(filled);
            context.StartFrame = Some(begun);
            context.EndFrame = Some(ended);
            context.SurfaceCommand = Some(picture);
            let mut surfaces =
                unsafe { Surfaces::new(&mut context, &monitors, w, h, 60.0) }.unwrap();
            if hardware {
                assert!(surfaces.hardware(), "Every monitor must use the GPU");
                if std::env::var("FNRDP_REQUIRE_GPU_CONVERSION").as_deref() == Ok("1") {
                    assert!(surfaces.entries.iter().all(|s| s.encoder.gpu_conversion()));
                }
            }
            for frame in 0..3 {
                let mut pixels = vec![0; (w * h * 4) as usize];
                for y in 0..h {
                    for x in 0..w {
                        let color = if x >= bw {
                            [32 + frame * 20, 64, 208, 255]
                        } else {
                            [208, 64 + frame * 20, 32, 255]
                        };
                        pixels[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize]
                            .copy_from_slice(&color);
                    }
                }
                let start = HostGfxStart {
                    timestamp: 0,
                    frameId: frame as u32 + 1,
                };
                assert!(
                    unsafe {
                        surfaces.send(
                            &mut context,
                            &pixels,
                            w,
                            h,
                            (0, 0, w, h),
                            Mode::Avc420,
                            &start,
                            &[],
                        )
                    }
                    .unwrap()
                    .is_some()
                );
                assert_eq!(
                    state.events,
                    [
                        (0, frame as u32 + 1),
                        (1, 1),
                        (1, 2),
                        (3, frame as u32 + 1)
                    ]
                );
                for id in [1, 2] {
                    let image = &state.images[&id];
                    let (x, y) = image.position;
                    let expected =
                        &pixels[((y * w + x) * 4) as usize..((y * w + x) * 4 + 3) as usize];
                    assert!(
                        image
                            .pixels
                            .chunks_exact(4)
                            .all(|p| (0..3).all(|c| p[c].abs_diff(expected[c]) < 16)),
                        "Surface {id} has stale or incorrect colors"
                    );
                }
                state.events.clear();
                assert_eq!(
                    unsafe {
                        surfaces.send(
                            &mut context,
                            &pixels,
                            w,
                            h,
                            (0, 0, w, h),
                            Mode::Avc420,
                            &start,
                            &[],
                        )
                    },
                    Some(None)
                );
                assert!(
                    state.events.is_empty(),
                    "Unchanged monitors must not consume a frame slot"
                );
            }
        }
    }
    #[test]
    fn monitor_images_decode_independently_in_one_atomic_frame() {
        roundtrip(false);
    }
    #[test]
    fn preview_on_one_output_preserves_exact_pixels_and_history_on_the_other() {
        let (w, h) = (512u32, 256u32);
        let monitors = [
            HostGfxMonitor {
                left: 0,
                top: 0,
                right: 255,
                bottom: 255,
                flags: 1,
            },
            HostGfxMonitor {
                left: 256,
                top: 0,
                right: 511,
                bottom: 255,
                flags: 0,
            },
        ];
        let mut state = Receiver::default();
        let mut context: HostGfx = zero();
        context.custom = (&mut state as *mut Receiver).cast();
        context.CreateSurface = Some(created);
        context.MapSurfaceToOutput = Some(mapped);
        context.SolidFill = Some(filled);
        context.StartFrame = Some(begun);
        context.EndFrame = Some(ended);
        context.SurfaceCommand = Some(picture);
        let mut surfaces = unsafe { Surfaces::new(&mut context, &monitors, w, h, 60.0) }.unwrap();
        let mut pixels = [100, 120, 140, 255].repeat((w * h) as usize);
        let start = HostGfxStart {
            timestamp: 0,
            frameId: 1,
        };
        assert!(
            unsafe {
                surfaces.send(
                    &mut context,
                    &pixels,
                    w,
                    h,
                    (0, 0, w, h),
                    Mode::Avc420,
                    &start,
                    &[],
                )
            }
            .unwrap()
            .is_some()
        );
        // An intervening exact bitmap changes the second output without a
        // video picture. The next preview belongs only to the first output.
        for y in 0..h {
            for x in 256..w {
                let at = ((y * w + x) * 4) as usize;
                pixels[at..at + 4].copy_from_slice(&[211, 197, 153, 255]);
            }
        }
        state.images.get_mut(&2).unwrap().pixels = [211, 197, 153, 255].repeat((256 * h) as usize);
        let untouched = state.images[&2].pixels.clone();
        surfaces.invalidate_video();
        let now = Instant::now();
        let mut desktop = desktop::Desktop::new(w, h, &surfaces.regions()).unwrap();
        assert!(matches!(
            desktop.plan(&pixels, now),
            Some(desktop::Plan::Updates(_))
        ));
        for frame in 2..=8 {
            for y in 0..h {
                for x in 0..256 {
                    let at = ((y * w + x) * 4) as usize;
                    pixels[at..at + 3].copy_from_slice(&[
                        (x * 3 + frame * 13) as u8,
                        (y * 7 + frame * 11) as u8,
                        (x ^ y ^ frame) as u8,
                    ]);
                }
            }
            let Some(desktop::Plan::Video(regions)) =
                desktop.plan(&pixels, now + Duration::from_millis(u64::from(frame) * 16))
            else {
                panic!()
            };
            assert!(regions.iter().all(|r| r.surface == 1));
            state.events.clear();
            assert!(
                unsafe {
                    surfaces.send(
                        &mut context,
                        &pixels,
                        w,
                        h,
                        (0, 0, w, h),
                        Mode::Avc420,
                        &HostGfxStart {
                            timestamp: 0,
                            frameId: frame,
                        },
                        &regions,
                    )
                }
                .unwrap()
                .is_some()
            );
            assert!(
                !state
                    .events
                    .iter()
                    .any(|&(op, id)| (op == 1 || op == 2) && id == 2)
            );
            assert_eq!(state.images[&2].pixels, untouched);
        }
        // When motion finally reaches that output its retained predictive
        // history must still decode, without disturbing the first output.
        let first = state.images[&1].pixels.clone();
        for y in 0..h {
            for x in 256..w {
                let at = ((y * w + x) * 4) as usize;
                pixels[at..at + 3].copy_from_slice(&[(x * 3) as u8, (y * 7) as u8, (x ^ y) as u8]);
            }
        }
        let Some(desktop::Plan::Video(regions)) =
            desktop.plan(&pixels, now + Duration::from_millis(160))
        else {
            panic!()
        };
        assert!(regions.iter().all(|r| r.surface == 2));
        assert!(
            unsafe {
                surfaces.send(
                    &mut context,
                    &pixels,
                    w,
                    h,
                    (0, 0, w, h),
                    Mode::Avc420,
                    &HostGfxStart {
                        timestamp: 0,
                        frameId: 9,
                    },
                    &regions,
                )
            }
            .unwrap()
            .is_some()
        );
        assert_eq!(state.images[&1].pixels, first);
        assert_ne!(state.images[&2].pixels, untouched);
    }

    #[test]
    #[ignore = "requires an accessible VA-API or NVENC encoder for both full-size monitors"]
    fn hardware_wide_and_portrait_monitors_preserve_colors_and_frame_boundaries() {
        roundtrip(true);
    }
    #[test]
    fn mixed_portrait_outputs_are_independent_and_preserve_gaps() {
        let monitors = [
            HostGfxMonitor {
                left: 0,
                top: 0,
                right: 1919,
                bottom: 1079,
                flags: 0,
            },
            HostGfxMonitor {
                left: 1920,
                top: 0,
                right: 3359,
                bottom: 2559,
                flags: 1,
            },
        ];
        assert_eq!(
            plan(&monitors, 3360, 2560),
            vec![
                Rect {
                    x: 0,
                    y: 0,
                    w: 1920,
                    h: 1080
                },
                Rect {
                    x: 1920,
                    y: 0,
                    w: 1440,
                    h: 2560
                }
            ]
        );
    }
    #[test]
    fn combined_width_does_not_reach_the_encoder_and_large_monitors_are_split() {
        let monitors = [
            HostGfxMonitor {
                left: 0,
                top: 0,
                right: 2559,
                bottom: 1439,
                flags: 1,
            },
            HostGfxMonitor {
                left: 2560,
                top: 0,
                right: 4479,
                bottom: 1079,
                flags: 0,
            },
        ];
        let rects = plan(&monitors, 4480, 1440);
        assert_eq!(rects.iter().map(|r| r.w).collect::<Vec<_>>(), [2560, 1920]);
        let huge = [HostGfxMonitor {
            left: 0,
            top: 0,
            right: 7679,
            bottom: 4319,
            flags: 1,
        }];
        let rects = plan(&huge, 7680, 4320);
        assert!(rects.iter().all(|r| r.w <= 4096 && r.h <= 4096));
        assert_eq!(
            rects
                .iter()
                .map(|r| u64::from(r.w) * u64::from(r.h))
                .sum::<u64>(),
            7680 * 4320
        );
    }
}
