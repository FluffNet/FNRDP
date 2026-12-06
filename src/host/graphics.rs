//! RDPGFX surfaces, H.264 encoding and bounded frame flow control. All callbacks
//! run on the peer thread through the system FreeRDP server's public polling API.
use super::*;
mod desktop;
mod range;
mod mac;
mod encoder;
pub(crate) mod gpu;
mod tiles;
mod worker;
mod prepare;
mod recovery;
unsafe extern "C" {
    fn rdpgfx_server_context_new(vcm: *mut c_void) -> *mut HostGfx;
    fn rdpgfx_server_context_free(context: *mut HostGfx);
    fn rdpgfx_server_handle_messages(context: *mut HostGfx) -> u32;
    fn WTSVirtualChannelManagerGetDrdynvcState(vcm: *mut c_void) -> u8;
    fn h264_context_new(compressor: i32) -> *mut c_void;
    fn h264_context_free(context: *mut c_void);
    fn h264_context_reset(context: *mut c_void, width: u32, height: u32) -> i32;
    fn h264_context_set_option(context: *mut c_void, option: u32, value: u32) -> i32;
    fn avc420_compress(
        context: *mut c_void,
        pixels: *const u8,
        format: u32,
        stride: u32,
        width: u32,
        height: u32,
        region: *const HostRectangle,
        data: *mut *mut u8,
        size: *mut u32,
        meta: *mut HostH264Meta,
    ) -> i32;
    fn avc444_compress(
        context: *mut c_void,
        pixels: *const u8,
        format: u32,
        stride: u32,
        width: u32,
        height: u32,
        version: u8,
        region: *const HostRectangle,
        operation: *mut u8,
        data: *mut *mut u8,
        size: *mut u32,
        auxiliary: *mut *mut u8,
        auxiliary_size: *mut u32,
        meta: *mut HostH264Meta,
        auxiliary_meta: *mut HostH264Meta,
    ) -> i32;
    fn free_h264_metablock(meta: *mut HostH264Meta);
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Av1,
    NativeH264,
    NativeH264Split,
    Avc444v2,
    Avc444,
    Avc420,
    Raw,
}
impl Mode {
    fn native(self) -> bool {
        matches!(self, Self::Av1 | Self::NativeH264 | Self::NativeH264Split)
    }
    fn for_codec(codec:crate::native_graphics::Codec)->Self {match codec {
        crate::native_graphics::Codec::Av1=>Self::Av1,
        crate::native_graphics::Codec::H264=>Self::NativeH264,
        crate::native_graphics::Codec::H264Split=>Self::NativeH264Split,
    }}
    fn name(self) -> &'static str {
        match self {
            Self::Av1 => "AV1 (full color)",
            Self::NativeH264 => "H.264 AVC444v2 (native)",
            Self::NativeH264Split => "H.264 AVC444v2",
            Self::Avc444v2 => "H.264 AVC444v2",
            Self::Avc444 => "H.264 AVC444",
            Self::Avc420 => "H.264 AVC420",
            Self::Raw => "RDPGFX uncompressed",
        }
    }
    fn id(self) -> u32 {
        match self {
            Self::Av1 => 1,
            Self::NativeH264 | Self::NativeH264Split => RDPGFX_CODECID_AVC444v2,
            Self::Avc444v2 => RDPGFX_CODECID_AVC444v2,
            Self::Avc444 => RDPGFX_CODECID_AVC444,
            Self::Avc420 => RDPGFX_CODECID_AVC420,
            Self::Raw => RDPGFX_CODECID_UNCOMPRESSED,
        }
    }
    fn for_encoder(self, hardware: bool) -> Self {
        if self == Self::Raw || (hardware && self.native()) { self } else { Self::Avc420 }
    }
    fn fallback(self) -> Option<Self> {
        match self {
            Self::Av1 | Self::NativeH264 | Self::NativeH264Split => Some(Self::Avc420),
            Self::Avc444v2 => Some(Self::Avc420),
            Self::Avc444 => Some(Self::Avc420),
            Self::Avc420 => Some(Self::Raw),
            Self::Raw => None,
        }
    }
}
fn select(caps: &[HostGfxCapset], h264: bool, preference: &str) -> Option<(HostGfxCapset, Mode)> {
    for version in [
        RDPGFX_CAPVERSION_107,
        RDPGFX_CAPVERSION_106,
        RDPGFX_CAPVERSION_106_ERR,
        RDPGFX_CAPVERSION_105,
        RDPGFX_CAPVERSION_104,
        RDPGFX_CAPVERSION_103,
        RDPGFX_CAPVERSION_102,
        RDPGFX_CAPVERSION_101,
        RDPGFX_CAPVERSION_10,
        RDPGFX_CAPVERSION_81,
        RDPGFX_CAPVERSION_8,
    ] {
        if let Some(cap) = caps.iter().find(|c| c.version == version) {
            let mut cap = *cap;
            let mode = if !h264 || preference == "uncompressed" || version == RDPGFX_CAPVERSION_8 {
                Mode::Raw
            } else if version == RDPGFX_CAPVERSION_81 {
                if cap.flags & RDPGFX_CAPS_FLAG_AVC420_ENABLED != 0 {
                    Mode::Avc420
                } else {
                    Mode::Raw
                }
            } else if cap.flags & RDPGFX_CAPS_FLAG_AVC_DISABLED != 0 {
                Mode::Raw
            } else if preference == "avc420" {
                Mode::Avc420
            } else if preference == "avc444" || version == RDPGFX_CAPVERSION_10 {
                Mode::Avc444
            } else {
                Mode::Avc444v2
            };
            // Standard RDP clients always use AVC420. Full-color codecs are
            // reserved for the separately negotiated native GPU pipeline.
            let mode = mode.for_encoder(false);
            if mode == Mode::Raw {
                cap.flags |= RDPGFX_CAPS_FLAG_AVC_DISABLED;
            }
            // 8.1 uses the positive AVC420 flag, unlike 10.x's AVC_DISABLED.
            if version == RDPGFX_CAPVERSION_81 && mode == Mode::Raw {
                cap.flags &= !RDPGFX_CAPS_FLAG_AVC420_ENABLED;
            }
            return Some((cap, mode));
        }
    }
    None
}
#[derive(Default)]
struct Flow {
    sent: u32,
    acknowledged: u32,
    suspended: bool,
}
fn utc_timestamp(ms: u64) -> u32 {
    ((ms % 1000)
        | ((ms / 1000 % 60) << 10)
        | ((ms / 60000 % 60) << 16)
        | ((ms / 3600000 % 24) << 22)) as u32
}
impl Flow {
    fn available(&self) -> bool {
        self.suspended || self.sent.wrapping_sub(self.acknowledged) < 2
    }
    fn acknowledge(&mut self, frame: u32, depth: u32) {
        if depth == u32::MAX {
            self.suspended = true;
            self.acknowledged = self.sent;
            return;
        }
        self.suspended = false;
        if self.sent.wrapping_sub(frame) < 0x80000000
            && frame.wrapping_sub(self.acknowledged) < 0x80000000
        {
            self.acknowledged = frame;
        }
    }
}
// Use separate luma/chroma commands inside one frame. macOS Windows App
// acknowledges packed LC=0 images without displaying them. LC=1/LC=2 commands
// use the same continuous H.264 stream and retain one atomic desktop frame.
unsafe fn send_frame(
    context: *mut HostGfx,
    command: &HostGfxCommand,
    avc444: &HostAvc444,
    start: &HostGfxStart,
    end: &HostGfxEnd,
    regions: &[desktop::Rect],
) -> bool {
    unsafe {
        if command.codecId == RDPGFX_CODECID_AVC444 || command.codecId == RDPGFX_CODECID_AVC444v2 {
            let (Some(begin), Some(finish)) = ((*context).StartFrame, (*context).EndFrame) else {
                return false;
            };
            if begin(context, start) != 0 {
                return false;
            }
            if !send_picture_regions(context, command, avc444, regions) {
                return false;
            }
            finish(context, end) == 0
        } else {
            let (Some(begin), Some(finish)) = ((*context).StartFrame, (*context).EndFrame) else {
                return false;
            };
            begin(context, start) == 0
                && send_picture_regions(context, command, avc444, regions)
                && finish(context, end) == 0
        }
    }
}
// Decode complete predictive pictures but repaint only changed desktop tiles.
// Both AVC444 subpictures describe RGB destination regions here; the codec
// still receives its full input so packed chroma and reference history agree.
unsafe fn send_picture_regions(
    context: *mut HostGfx,
    command: &HostGfxCommand,
    avc444: &HostAvc444,
    regions: &[desktop::Rect],
) -> bool {
    let mut rectangles = regions.iter()
        .filter(|r| u32::from(r.surface) == command.surfaceId)
        .map(|r| HostRectangle {
            left: r.x as u16, top: r.y as u16,
            right: (r.x + r.w) as u16, bottom: (r.y + r.h) as u16,
        }).collect::<Vec<_>>();
    if rectangles.is_empty() || command.codecId == RDPGFX_CODECID_UNCOMPRESSED {
        return unsafe { send_picture(context, command, avc444) };
    }
    let mut qualities = vec![HostH264Quality { qp: 22, qualityVal: 90, ..zero() }; rectangles.len()];
    let meta = HostH264Meta {
        numRegionRects: rectangles.len() as u32,
        regionRects: rectangles.as_mut_ptr(),
        quantQualityVals: qualities.as_mut_ptr().cast(),
        ..zero()
    };
    let mut command = *command;
    let mut picture = *avc444;
    let mut avc420: HostAvc420;
    if command.codecId == RDPGFX_CODECID_AVC420 {
        unsafe { avc420 = *command.extra.cast::<HostAvc420>(); }
        avc420.meta = meta;
        command.extra = (&mut avc420 as *mut HostAvc420).cast();
    } else {
        for stream in &mut picture.bitstream { stream.meta = meta; }
        picture.cbAvc420EncodedBitstream1 = 4 + meta.numRegionRects * 10 + picture.bitstream[0].length;
        command.extra = (&mut picture as *mut HostAvc444).cast();
    }
    unsafe { send_picture(context, &command, &picture) }
}
// One desktop frame can contain independently encoded monitor surfaces.
// Their luma/chroma updates share the enclosing StartFrame/EndFrame pair.
unsafe fn send_picture(
    context: *mut HostGfx,
    command: &HostGfxCommand,
    avc444: &HostAvc444,
) -> bool {
    unsafe {
        let Some(send) = (*context).SurfaceCommand else {
            return false;
        };
        if command.codecId != RDPGFX_CODECID_AVC444 && command.codecId != RDPGFX_CODECID_AVC444v2 {
            return send(context, command) == 0;
        }
        let mut part = *avc444;
        let mut command = *command;
        if avc444.LC == 2 {
            part.bitstream[0] = avc444.bitstream[1];
            part.cbAvc420EncodedBitstream1 = 0;
        } else {
            part.LC = 1;
        }
        command.extra = (&mut part as *mut HostAvc444).cast();
        if send(context, &command) != 0 {
            return false;
        }
        if avc444.LC == 0 {
            let mut auxiliary = *avc444;
            auxiliary.LC = 2;
            auxiliary.cbAvc420EncodedBitstream1 = 0;
            auxiliary.bitstream[0] = avc444.bitstream[1];
            command.extra = (&mut auxiliary as *mut HostAvc444).cast();
            if send(context, &command) != 0 {
                return false;
            }
        }
        true
    }
}
struct State {
    mode: Option<Mode>,
    h264: bool,
    preference: String,
    flow: Flow,
    generation: u64,
    ack_revision: u64,
    mac_client: bool,
}
unsafe extern "C" fn caps(context: *mut HostGfx, pdu: *const HostGfxCaps) -> u32 {
    unsafe {
        if pdu.is_null()
            || (*pdu).capsSetCount == 0
            || (*pdu).capsSetCount > 64
            || (*pdu).capsSets.is_null()
        {
            return 13;
        }
        let state = &mut *(*context).custom.cast::<State>();
        let advertised = std::slice::from_raw_parts((*pdu).capsSets, (*pdu).capsSetCount as usize);
        if std::env::var_os("FNRDP_HOST_GRAPHICS_TRACE").is_some() {
            for cap in advertised {
                eprintln!(
                    "Graphics trace: offered version={:#x} flags={:#x}",
                    cap.version, cap.flags
                );
            }
        }
        // Windows App for macOS acknowledges low-delay AVC444 without showing
        // pixels. Its capability profile also identifies versions that report
        // an unspecified OS type. Codec negotiation must not force a CPU
        // encoder: standard AVC420 can use the host's hardware encoder.
        state.mac_client |= advertised.iter().any(|c| {
            c.version == RDPGFX_CAPVERSION_103 && c.flags & RDPGFX_CAPS_FLAG_AVC_DISABLED != 0
        }) && advertised
            .iter()
            .any(|c| c.version == RDPGFX_CAPVERSION_107 && c.flags & 0x80 != 0)
            && advertised.iter().any(|c| c.version == 0xb0300);
        let preference = if state.mac_client && state.preference != "uncompressed" {
            "avc420"
        } else {
            &state.preference
        };
        let Some((mut cap, mode)) = select(advertised, state.h264, preference) else {
            return 50;
        };
        let confirm = HostGfxConfirm { capsSet: &mut cap };
        let result = (*context)
            .CapsConfirm
            .map_or(50, |send| send(context, &confirm));
        if result == 0 {
            state.mode = Some(mode);
            state.flow.acknowledged = state.flow.sent;
            state.flow.suspended = false;
            state.generation = state.generation.wrapping_add(1);
            eprintln!(
                "Graphics pipeline negotiated: {}, capability {:#x}, transport TCP",
                mode.name(),
                cap.version
            );
        }
        result
    }
}
unsafe extern "C" fn acknowledged(context: *mut HostGfx, pdu: *const HostGfxAck) -> u32 {
    if !pdu.is_null() {
        unsafe {
            if std::env::var_os("FNRDP_HOST_GRAPHICS_TRACE").is_some() {
                eprintln!(
                    "Graphics trace: ACK frame={} depth={} decoded={}",
                    (*pdu).frameId,
                    (*pdu).queueDepth,
                    (*pdu).totalFramesDecoded
                );
            }
            let state = &mut *(*context).custom.cast::<State>();
            let before = (state.flow.acknowledged, state.flow.suspended);
            state.flow.acknowledge((*pdu).frameId, (*pdu).queueDepth);
            if before != (state.flow.acknowledged, state.flow.suspended) {
                state.ack_revision = state.ack_revision.wrapping_add(1);
            }
        }
    }
    0
}
struct H264 {
    context: *mut c_void,
    invalidated: bool,
    range: Option<range::FullRange>,
}
impl H264 {
    fn configure(encoder: &mut Option<Self>, mode: Mode, w: u32, h: u32) -> bool {
        if mode == Mode::Raw {
            // The wire mode is already selected. Retire the unused codec and
            // its reference pictures instead of allocating another raw-size codec.
            *encoder = None;
            return true;
        }
        encoder.as_mut().is_some_and(|encoder| encoder.reset(w, h))
    }
    fn new() -> Option<Self> {
        let context = unsafe { h264_context_new(1) };
        if context.is_null() {
            return None;
        }
        let mut encoder = Self { context, invalidated: false, range: None };
        encoder.range = Some(range::FullRange::new()?);
        for (option, value) in [
            (H264_CONTEXT_OPTION_FRAMERATE, 60),
            (H264_CONTEXT_OPTION_QP, 22),
            (H264_CONTEXT_OPTION_USAGETYPE, 0),
        ] {
            if unsafe { h264_context_set_option(context, option, value) } == 0 {
                return None;
            }
        }
        Some(encoder)
    }
    fn reset(&mut self, w: u32, h: u32) -> bool {
        // FreeRDP's reset restarts its codec but retains AVC444 dirty-picture
        // history. A new client surface has none of that history. Recreate the
        // public context so its first luma and auxiliary pictures cover it all.
        let Some(replacement) = Self::new() else {
            return false;
        };
        let ready = unsafe {
            h264_context_set_option(
                replacement.context,
                H264_CONTEXT_OPTION_BITRATE,
                (w.saturating_mul(h).saturating_mul(6)).clamp(4_000_000, 80_000_000),
            ) != 0
                && h264_context_reset(replacement.context, w, h) != 0
        };
        if ready {
            *self = replacement;
        }
        ready
    }
    fn invalidate(&mut self) {
        self.invalidated = true;
    }
    fn prepare(&mut self, w: u32, h: u32) -> bool {
        // The software AVC444 encoder compares against its last VIDEO input.
        // Bitmap/cache commands can overwrite different client pixels between
        // those inputs. Discard that dirty history before resuming video, or
        // unchanged/partly changed pictures leave stale desktop rectangles.
        !self.invalidated || self.reset(w, h)
    }
}
impl Drop for H264 {
    fn drop(&mut self) {
        unsafe {
            h264_context_free(self.context);
        }
    }
}
#[cfg(test)]
mod memory_cleanup_tests {
    use super::*;
    #[test]
    fn uncompressed_mode_retires_codec_history_without_initializing_another_codec() {
        let mut encoder = Some(H264::new().unwrap());
        assert!(H264::configure(&mut encoder, Mode::Avc420, 64, 64));
        assert!(encoder.is_some());
        // Invalid codec dimensions are irrelevant for a mode that sends pixels.
        assert!(H264::configure(&mut encoder, Mode::Raw, u32::MAX, u32::MAX));
        assert!(encoder.is_none());
        assert!(H264::configure(&mut encoder, Mode::Raw, 64, 64));
        assert!(!H264::configure(&mut encoder, Mode::Avc420, 64, 64));
    }
}
pub struct Channel {
    context: *mut HostGfx,
    state: Box<State>,
    encoder: Option<H264>,
    realtime: Option<encoder::Encoder>,
    native: Option<crate::native_graphics::host::Host>,
    native_selected: bool,
    native_redraw: bool,
    native_epoch: u64,
    native_offer_started: Option<Instant>,
    opened: bool,
    surface: Option<(u32, u32)>,
    started: Instant,
    measured: Instant,
    frames: u64,
    bytes: u64,
    encode_time: Duration,
    avc420_frames: u64,
    avc444_frames: u64,
    generation: u64,
    reset_surface: bool,
    fallback_pixels: Vec<u8>,
    frames_started: bool,
    progress: Instant,
    progress_frame: u32,
    recovery: recovery::Recovery,
    target_rate: f64,
    mean_encode_ms: f64,
    encode_samples: u32,
    tiles: Option<tiles::Surfaces>,
    desktop: Option<desktop::Desktop>,
}
impl Channel {
    pub fn pending_outputs(&self) -> bool { self.state.mode.is_some_and(Mode::native) && self.tiles.as_ref().is_some_and(tiles::Surfaces::pending) }
    pub fn completion(&self) -> Option<std::sync::Arc<crate::event::Ready>> {
        self.pending_outputs().then(|| self.tiles.as_ref().unwrap().completion())
    }
    pub fn set_refresh_rate(&mut self, rate: f64) {
        if (self.target_rate - rate).abs() > 0.5 {
            self.target_rate = rate.clamp(24.0, 1000.0);
            self.reset_surface = true;
            self.mean_encode_ms = 0.0;
            self.encode_samples = 0;
        }
    }

    pub fn status(&self, refresh_rate: f64) -> J {
        let backend = self.realtime.as_ref().map_or(
            if self.state.mode == Some(Mode::Raw) {
                "uncompressed"
            } else {
                "FreeRDP software"
            },
            |e| e.backend(),
        );
        let tiled_backend = self.tiles.as_ref().map(tiles::Surfaces::backend);
        let backend = tiled_backend.as_deref().unwrap_or(backend);
        let hardware = self.tiles.as_ref().map_or_else(
            || {
                matches!(
                    backend,
                    "h264_vaapi" | "h264_nvenc" | "av1_vaapi" | "av1_nvenc"
                )
            },
            tiles::Surfaces::hardware,
        );
        let limited = slow_graphics(self.mean_encode_ms, self.encode_samples);
        J::obj([
            ("reported", true.into()),
            ("encoder", backend.into()),
            ("hardwareEncoding", hardware.into()),
            (
                "gpuConversion",
                self.tiles
                    .as_ref()
                    .map_or_else(
                        || {
                            self.realtime
                                .as_ref()
                                .is_some_and(encoder::Encoder::gpu_conversion)
                        },
                        tiles::Surfaces::gpu_conversion,
                    )
                    .into(),
            ),
            (
                "codec",
                self.state.mode.map_or("Negotiating", Mode::name).into(),
            ),
            ("refreshRate", refresh_rate.into()),
            ("encodeMs", self.mean_encode_ms.into()),
            ("frameFlow", self.native.as_ref().map_or(J::Null, |n| n.status())),
            ("graphicsLimited", limited.into()),
            (
                "surfaces",
                self.tiles.as_ref().map_or(J::Null, tiles::Surfaces::status),
            ),
            (
                "fallbackReason",
                if self.native_selected && self.native.as_ref().is_some_and(|n| n.failed) {
                    self.native.as_ref().map_or("", |n| n.reason.as_str())
                } else if backend.contains("libx264 (color)") {
                    "Full-color encoding shared between the GPU and CPU"
                } else if hardware {
                    ""
                } else if self.state.mac_client {
                    "Compatibility encoder selected for this client"
                } else {
                    "Hardware H.264 encoding is unavailable for this desktop; using software"
                }
                .into(),
            ),
        ])
    }
    pub unsafe fn new(vcm: *mut c_void, rdp: *mut Context) -> Result<Option<Self>, String> {
        unsafe {
            if freerdp_settings_get_bool((*rdp).settings, FreeRDP_SupportGraphicsPipeline) == 0 {
                return Ok(None);
            }
            let preference = std::env::var("FNRDP_HOST_GRAPHICS").unwrap_or_default();
            if preference == "nscodec" {
                return Ok(None);
            }
            let context = rdpgfx_server_context_new(vcm);
            if context.is_null() {
                return Err("Cannot initialize the graphics pipeline".into());
            }
            if (*context)
                .Initialize
                .is_none_or(|initialize| initialize(context, 1) == 0)
            {
                rdpgfx_server_context_free(context);
                return Err("Cannot poll the graphics channel".into());
            }
            let encoder = H264::new();
            let frame_base = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u32;
            let mut state = Box::new(State {
                mode: None,
                h264: encoder.is_some() || encoder::Encoder::available(),
                preference: std::env::var("FNRDP_HOST_GRAPHICS").unwrap_or_default(),
                flow: Flow {
                    sent: frame_base,
                    acknowledged: frame_base,
                    suspended: false,
                },
                generation: 0,
                ack_revision: 0,
                mac_client: matches!(
                    freerdp_settings_get_uint32((*rdp).settings, FreeRDP_OsMajorType),
                    3 | 6
                ),
            });
            (*context).custom = (&mut *state as *mut State).cast();
            (*context).rdpcontext = rdp;
            (*context).CapsAdvertise = Some(caps);
            (*context).FrameAcknowledge = Some(acknowledged);
            Ok(Some(Self {
                context,
                state,
                encoder,
                realtime: None,
                native: None,
                native_selected: false,
                native_redraw: false,
                native_epoch: 0,
                native_offer_started: None,
                opened: false,
                surface: None,
                started: Instant::now(),
                measured: Instant::now(),
                frames: 0,
                bytes: 0,
                encode_time: Duration::ZERO,
                avc420_frames: 0,
                avc444_frames: 0,
                generation: 0,
                reset_surface: false,
                fallback_pixels: Vec::new(),
                frames_started: false,
                progress: Instant::now(),
                progress_frame: frame_base,
                recovery: recovery::Recovery::default(),
                target_rate: 60.0,
                mean_encode_ms: 0.0,
                encode_samples: 0,
                tiles: None,
                desktop: None,
            }))
        }
    }
    pub fn active(&self) -> bool {
        self.state.mode.is_some()
    }
    pub fn refresh(&mut self) {
        // A resumed/recovered client may have discarded decoder references.
        // A fresh surface and encoder provide a complete independently
        // decodable image, including when the desktop itself has no damage.
        self.reset_surface = true;
    }
    pub fn negotiating(&self) -> bool {
        !self.active() && self.started.elapsed() < Duration::from_secs(3)
    }
    pub fn migratable(&self) -> bool {
        // CapsConfirm and the initial surface are queued by WTS. A decoded
        // frame ACK proves they reached the client before TCP_FLUSHED is sent.
        self.active()
            && self.state.mode != Some(Mode::Raw)
            && self.frames_started
            && self.state.flow.acknowledged == self.state.flow.sent
    }
    pub fn has_frames(&self) -> bool {
        self.state.mode.is_some_and(|mode| mode != Mode::Raw) && self.frames_started
    }
    pub fn available(&self) -> bool {
        if self.state.mode.is_some_and(Mode::native) {
            return self.native.as_ref().is_some_and(|n| n.available());
        }
        !self.active() || self.state.flow.available()
    }
    pub fn poll(&mut self) -> Result<bool, String> {
        unsafe {
            if !self.opened && WTSVirtualChannelManagerGetDrdynvcState((*self.context).vcm) == 2 {
                self.opened = (*self.context)
                    .Open
                    .is_some_and(|open| open(self.context) != 0);
                if !self.opened {
                    return Err("Client declined the graphics channel".into());
                }
                // Desktop startup and console handover can take longer than
                // the native-channel offer window. Start that window only
                // once dynamic channels can actually be opened.
                self.started = Instant::now();
            }
            if self.native_redraw {
                self.native_redraw = false;
                return Ok(true);
            }
            if self.opened
                && self.state.mode.is_some()
                && self.native.is_none()
                && self.native_offer_started.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(8)
                && !self.state.mac_client
                && !matches!(
                    std::env::var("FNRDP_HOST_ENCODER").as_deref(),
                    Ok("freerdp" | "x264")
                )
                && matches!(self.state.preference.as_str(), "" | "av1")
            {
                self.native = crate::native_graphics::host::Host::new((*self.context).vcm);
            }
            if let Some(native) = &mut self.native {
                native.set_rate(self.target_rate);
                native.poll();
                if self.state.mode.is_some_and(Mode::native) && native.failed {
                    self.fallback_avc420("Native graphics channel or decoder failed");
                    return Ok(true);
                }
                if native.ready && !native.failed && !self.native_selected {
                    self.native_selected = true;
                    self.state.mode = Some(Mode::for_codec(native.codec));
                    self.reset_surface = true;
                    self.frames_started = false;
                    self.state.flow.acknowledged = self.state.flow.sent;
                    self.mean_encode_ms = 0.0;
                    self.encode_samples = 0;
                    return Ok(true);
                }
            }
            let active = self.active();

            if self.opened {
                let result = rdpgfx_server_handle_messages(self.context);
                if result != 0 && result != 232 {
                    return Err(format!("Graphics channel failed: {result}"));
                }
            }
            if self.generation != self.state.generation {
                self.generation = self.state.generation;
                self.reset_surface = true;
                return Ok(true);
            }
            self.recovery.observe(self.state.ack_revision);
            if !self.frames_started
                || self.state.flow.suspended
                || self.state.flow.sent == self.state.flow.acknowledged
                || self.progress_frame != self.state.flow.acknowledged
            {
                self.progress = Instant::now();
                self.progress_frame = self.state.flow.acknowledged;
            } else if recovery::timed_out(self.progress.elapsed()) {
                let mode = self.state.mode.unwrap();
                let next = match self.recovery.next(mode.fallback().is_some()) {
                    recovery::Action::Fallback => mode.fallback().unwrap(),
                    recovery::Action::Redraw => mode,
                    recovery::Action::Refuse => {
                        return Err(format!(
                            "Graphics acknowledgements still stalled after recovery: sent={} acknowledged={} mode={}",
                            self.state.flow.sent, self.state.flow.acknowledged, mode.name()
                        ));
                    }
                };
                eprintln!(
                    "Graphics acknowledgement timeout: mode={} sent={} acknowledged={}; recovering with {} and a full surface redraw",
                    mode.name(), self.state.flow.sent, self.state.flow.acknowledged, next.name()
                );
                self.state.mode = Some(next);
                self.state.flow.acknowledged = self.state.flow.sent;
                self.state.flow.suspended = false;
                self.reset_surface = true;
                self.frames_started = false;
                self.progress = Instant::now();
                return Ok(true);
            }
            if self.state.flow.available()
                && self
                    .desktop
                    .as_mut()
                    .is_some_and(|desktop| desktop.due(Instant::now()))
            {
                return Ok(true);
            }
            Ok(!active && self.active())
        }
    }
    unsafe fn surface(&mut self, w: u32, h: u32) -> bool {
        unsafe {
            if self.surface == Some((w, h)) && !self.reset_surface {
                return true;
            }
            let context = self.context;
            if self.surface.is_some() {
                let count = self.tiles.as_ref().map_or(1, tiles::Surfaces::len);
                for id in usize::from(self.tiles.is_none())..=count {
                    let pdu = HostGfxDelete {
                        surfaceId: id as u16,
                    };
                    if (*context)
                        .DeleteSurface
                        .is_none_or(|send| send(context, &pdu) != 0)
                    {
                        return false;
                    }
                }
            }
            self.tiles = None;
            self.desktop = None;
            let settings = (*(*context).rdpcontext).settings;
            let count = freerdp_settings_get_uint32(settings, FreeRDP_MonitorCount).min(8);
            let mut monitors = Vec::new();
            for index in 0..count {
                let m = freerdp_settings_get_pointer_array(
                    settings,
                    FreeRDP_MonitorDefArray,
                    index as usize,
                )
                .cast::<Monitor>();
                if !m.is_null() {
                    let m = &*m;
                    monitors.push(HostGfxMonitor {
                        left: m.x,
                        top: m.y,
                        right: m.x + m.width - 1,
                        bottom: m.y + m.height - 1,
                        flags: m.is_primary,
                    });
                }
            }
            if monitors.is_empty() {
                monitors.push(HostGfxMonitor {
                    left: 0,
                    top: 0,
                    right: w as i32 - 1,
                    bottom: h as i32 - 1,
                    flags: 1,
                });
            }
            let left = monitors.iter().map(|m| m.left).min().unwrap();
            let top = monitors.iter().map(|m| m.top).min().unwrap();
            for m in &mut monitors {
                m.left -= left;
                m.right -= left;
                m.top -= top;
                m.bottom -= top;
            }
            let reset = HostGfxReset {
                width: w,
                height: h,
                monitorCount: monitors.len() as u32,
                monitorDefArray: monitors.as_mut_ptr(),
                ..zero()
            };
            if (*context)
                .ResetGraphics
                .is_none_or(|send| send(context, &reset) != 0)
            {
                return false;
            }
            if self.state.mode != Some(Mode::Raw)
                && !self.state.mac_client
                && std::env::var("FNRDP_HOST_ENCODER").as_deref() != Ok("freerdp")
                && (self.state.mode.is_some_and(Mode::native)
                    || std::env::var("FNRDP_HOST_DIRECT_RDPGFX").as_deref()==Ok("1")
                    || monitors.len() > 1
                    || w > 4096
                    || h > 4096)
            {
                let mode = self.state.mode.unwrap();
                let surfaces =
                    tiles::Surfaces::new_mode(context, &monitors, w, h, self.target_rate, mode);
                let surfaces = if let Some(surfaces) = surfaces {
                    surfaces
                } else if mode.native() {
                    let native_h264 = mode == Mode::Av1
                        && self.native.as_mut().is_some_and(|n| n.fallback_h264());
                    let fallback_mode = if native_h264 {
                        let mode=Mode::for_codec(self.native.as_ref().unwrap().codec);
                        self.state.mode = Some(mode);
                        mode
                    } else {
                        self.fallback_avc420("Native encoding unavailable for this output layout");
                        Mode::Avc420
                    };
                    let surfaces = tiles::Surfaces::new_mode(
                        context,
                        &monitors,
                        w,
                        h,
                        self.target_rate,
                        fallback_mode,
                    );
                    if let Some(surfaces) = surfaces {
                        surfaces
                    } else if fallback_mode.native() {
                        self.fallback_avc420("No fully accelerated native encoder; using AVC420");
                        let Some(surfaces) = tiles::Surfaces::new_mode(
                            context, &monitors, w, h, self.target_rate, Mode::Avc420,
                        ) else { return false; };
                        surfaces
                    } else {
                        return false;
                    }
                } else {
                    return false;
                };
                self.apply_encoder_policy(surfaces.hardware() && surfaces.gpu_conversion());
                eprintln!(
                    "Graphics surface ready: {w}x{h}, {} independent surfaces, {}",
                    surfaces.len(),
                    surfaces.backend()
                );
                self.native_epoch = self.native_epoch.wrapping_add(1);
                self.tiles = Some(surfaces);
                self.prepare_desktop(w, h);
                self.realtime = None;
                self.surface = Some((w, h));
                self.reset_surface = false;
                return true;
            }
            let create = HostGfxCreate {
                surfaceId: 1,
                width: w as u16,
                height: h as u16,
                pixelFormat: GFX_PIXEL_FORMAT_XRGB_8888 as u8,
                ..zero()
            };
            let map = HostGfxMap {
                surfaceId: 1,
                reserved: 0,
                outputOriginX: 0,
                outputOriginY: 0,
            };
            if (*context)
                .CreateSurface
                .is_none_or(|send| send(context, &create) != 0)
                || (*context)
                    .MapSurfaceToOutput
                    .is_none_or(|send| send(context, &map) != 0)
            {
                return false;
            }
            self.realtime = if self.state.mode != Some(Mode::Raw)
                && std::env::var("FNRDP_HOST_ENCODER").as_deref() != Ok("freerdp")
            {
                encoder::Encoder::new(w, h, self.target_rate)
                    .filter(|encoder| !self.state.mac_client || encoder.hardware())
                    .and_then(|mut encoder| {
                        if self.state.mac_client { encoder.desktop601()?; }
                        Some(encoder)
                    })
            } else {
                None
            };
            if self.realtime.is_none()
                && !H264::configure(&mut self.encoder, self.state.mode.unwrap(), w, h)
            {
                self.encoder = None;
                self.state.mode = Some(Mode::Raw);
            }
            if self.state.mode == Some(Mode::Raw) {
                self.fallback_pixels = Vec::new();
            }
            self.apply_encoder_policy(self.realtime.as_ref().is_some_and(encoder::Encoder::fully_accelerated));
            if self.state.mac_client && self.realtime.is_none() {
                eprintln!(
                    "Graphics compatibility: system encoder selected for macOS AVC interoperability"
                );
            }
            self.surface = Some((w, h));
            self.reset_surface = false;
            self.prepare_desktop(w, h);
            eprintln!(
                "Graphics surface ready: {w}x{h}, {}",
                self.state.mode.unwrap().name()
            );
            true
        }
    }
    fn apply_encoder_policy(&mut self, hardware: bool) {
        let Some(mode) = self.state.mode else { return; };
        let hardware = hardware && !(mode == Mode::NativeH264Split
            && std::env::var("FNRDP_HOST_CPU_COLOR_ENCODER").as_deref() == Ok("1"));
        let selected = mode.for_encoder(hardware);
        if selected == mode { return; }
        if mode.native() && let Some(native) = &mut self.native {
            native.fail("Software encoding uses standard AVC420");
        }
        self.state.mode = Some(selected);
        eprintln!("Software encoding policy: using {}", selected.name());
    }
    fn prepare_desktop(&mut self, w: u32, h: u32) {
        // Bitmap/video mixing can leave stale client pixels and stall ACKs.
        // Keep video compression enabled, with mixing opt-in for diagnostics.
        self.desktop = if self.state.mode.is_some_and(Mode::native)
            || std::env::var("FNRDP_HOST_DESKTOP_GRAPHICS").as_deref() != Ok("1")
        {
            None
        } else {
            let regions = self.tiles.as_ref().map_or_else(
                || vec![(1, 0, 0, w, h)],
                tiles::Surfaces::regions,
            );
            desktop::Desktop::new(w, h, &regions)
        };
    }
    pub fn send(&mut self, pixels: &[u8], w: u32, h: u32, region: (u32, u32, u32, u32)) -> bool {
        unsafe {
            if !self.surface(w, h) {
                return false;
            }
            let mut video_regions = Vec::new();
            if let Some(desktop) = &mut self.desktop {
                let started = Instant::now();
                match desktop.plan(pixels, started) {
                    Some(desktop::Plan::Updates(ops)) => {
                        if ops.is_empty() {
                            return true;
                        }
                        let mode = self.state.mode.unwrap();
                        let frame = self.state.flow.sent.wrapping_add(1);
                        let start = HostGfxStart {
                            timestamp: utc_timestamp(
                                std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map_or(0, |t| t.as_millis() as u64),
                            ),
                            frameId: frame,
                        };
                        let result = desktop::send(self.context, &ops, &start).map(Some);
                        if let Some(tiles) = &mut self.tiles {
                            tiles.invalidate_video();
                        }
                        if let Some(encoder) = &mut self.encoder {
                            encoder.invalidate();
                        }
                        return self.finish_tiles(result, mode, frame, started.elapsed());
                    }
                    Some(desktop::Plan::Video(regions)) => video_regions = regions,
                    None => return false,
                }
            }
            if self.tiles.is_some() {
                return self.send_tiles(pixels, w, h, region, &video_regions);
            }
            let mode = self.state.mode.unwrap();
            let started = Instant::now();
            let mut command: HostGfxCommand = zero();
            command.surfaceId = 1;
            command.codecId = mode.id();
            command.format = PIXEL_FORMAT_BGRX32;
            // Each H.264 picture covers the whole surface. Some clients also
            // clip against the wire rectangle, independently of H.264 metadata.
            let (left, top, right, bottom) = if mode == Mode::Raw {
                region
            } else {
                (0, 0, w, h)
            };
            command.left = left;
            command.top = top;
            command.right = right;
            command.bottom = bottom;
            command.width = w;
            command.height = h;
            let region = HostRectangle {
                left: left as u16,
                top: top as u16,
                right: right as u16,
                bottom: bottom as u16,
            };
            let mut avc420: HostAvc420 = zero();
            let mut avc444: HostAvc444 = zero();
            let mut raw = Vec::new();
            let mut signaled = [Vec::new(), Vec::new()];
            let mut result = 1;
            let mut encoded = None;
            let mut quality: HostH264Quality = zero();
            quality.qp = 22;
            quality.qualityVal = 90;
            // AVC444's auxiliary picture rearranges chroma spatially. A source
            // RGB dirty rectangle is not a valid auxiliary-picture region.
            let mut changed = HostRectangle {
                left: 0,
                top: 0,
                right: w as u16,
                bottom: h as u16,
            };
            if mode != Mode::Raw
                && let Some(encoder) = &mut self.realtime
            {
                encoded = encoder.encode_video(pixels, mode, &changed);
                if let Some(streams) = &mut encoded {
                    let meta = HostH264Meta {
                        numRegionRects: 1,
                        regionRects: &mut changed,
                        quantQualityVals: (&mut quality as *mut HostH264Quality).cast(),
                        ..zero()
                    };
                    if mode == Mode::Avc420 {
                        avc420.meta = meta;
                        avc420.data = streams[0].as_mut_ptr();
                        avc420.length = streams[0].len() as u32;
                        command.extra = (&mut avc420 as *mut HostAvc420).cast();
                    } else {
                        for (stream, bytes) in avc444.bitstream.iter_mut().zip(streams) {
                            stream.meta = meta;
                            stream.data = bytes.as_mut_ptr();
                            stream.length = bytes.len() as u32;
                        }
                        avc444.LC = 0;
                        avc444.cbAvc420EncodedBitstream1 = 14 + avc444.bitstream[0].length;
                        command.extra = (&mut avc444 as *mut HostAvc444).cast();
                    }
                } else {
                    eprintln!(
                        "Low-delay H.264 encoder unavailable; trying the system FreeRDP encoder"
                    );
                    self.realtime = None;
                    if mode != Mode::Avc420 {
                        self.fallback_avc420("Hardware encoding failed; software uses AVC420");
                        return self.send(pixels, w, h, (0, 0, w, h));
                    }
                    if self.encoder.as_mut().is_none_or(|e| !e.reset(w, h)) {
                        result = -1;
                    }
                }
            }
            if encoded.is_none()
                && let Some(encoder) = &mut self.encoder
            {
                // The system encoder requires even image dimensions. Keep
                // the visible surface/regions unchanged and pad its input.
                let (coded_width, coded_height) = (w.div_ceil(32) * 32, h.div_ceil(16) * 16);
                if !encoder.prepare(coded_width, coded_height) {
                    return false;
                }
                let pixels = if (coded_width, coded_height) != (w, h) {
                    self.fallback_pixels
                        .resize((coded_width * coded_height * 4) as usize, 0);
                    for y in 0..coded_height {
                        let source = (y.min(h - 1) * w * 4) as usize;
                        let target = (y * coded_width * 4) as usize;
                        self.fallback_pixels[target..target + (w * 4) as usize]
                            .copy_from_slice(&pixels[source..source + (w * 4) as usize]);
                        for x in w..coded_width {
                            let edge = source + ((w - 1) * 4) as usize;
                            let at = target + (x * 4) as usize;
                            self.fallback_pixels[at..at + 4]
                                .copy_from_slice(&pixels[edge..edge + 4]);
                        }
                    }
                    self.fallback_pixels.as_slice()
                } else {
                    pixels
                };
                if self.state.mac_client && matches!(mode, Mode::Avc444v2 | Mode::Avc420) {
                    encoded = mac::encode(encoder, pixels, coded_width, coded_height, mode);
                    if let Some(streams) = &mut encoded {
                        let meta = HostH264Meta {
                            numRegionRects: 1,
                            regionRects: &mut changed,
                            quantQualityVals: (&mut quality as *mut HostH264Quality).cast(),
                            ..zero()
                        };
                        if mode == Mode::Avc420 {
                            avc420.meta = meta;
                            avc420.data = streams[0].as_mut_ptr();
                            avc420.length = streams[0].len() as u32;
                            command.extra = (&mut avc420 as *mut HostAvc420).cast();
                        } else {
                            for (stream, bytes) in avc444.bitstream.iter_mut().zip(streams) {
                                stream.meta = meta;
                                stream.data = bytes.as_mut_ptr();
                                stream.length = bytes.len() as u32;
                            }
                            avc444.LC = 0;
                            avc444.cbAvc420EncodedBitstream1 = 14 + avc444.bitstream[0].length;
                            command.extra = (&mut avc444 as *mut HostAvc444).cast();
                        }
                        result = 1;
                    } else {
                        result = -1;
                    }
                } else {
                    match mode {
                        Mode::Avc420 => {
                            result = avc420_compress(
                                encoder.context,
                                pixels.as_ptr(),
                                PIXEL_FORMAT_BGRX32,
                                coded_width * 4,
                                coded_width,
                                coded_height,
                                &region,
                                &mut avc420.data,
                                &mut avc420.length,
                                &mut avc420.meta,
                            );
                            command.extra = (&mut avc420 as *mut HostAvc420).cast();
                        }
                        Mode::Avc444 | Mode::Avc444v2 => {
                            let (first, second) = avc444.bitstream.split_at_mut(1);
                            result = avc444_compress(
                                encoder.context,
                                pixels.as_ptr(),
                                PIXEL_FORMAT_BGRX32,
                                coded_width * 4,
                                coded_width,
                                coded_height,
                                if mode == Mode::Avc444v2 { 2 } else { 1 },
                                &changed,
                                &mut avc444.LC,
                                &mut first[0].data,
                                &mut first[0].length,
                                &mut second[0].data,
                                &mut second[0].length,
                                &mut first[0].meta,
                                &mut second[0].meta,
                            );
                            avc444.cbAvc420EncodedBitstream1 = 4
                                + avc444.bitstream[0].meta.numRegionRects * 10
                                + avc444.bitstream[0].length;
                            command.extra = (&mut avc444 as *mut HostAvc444).cast();
                        }
                        Mode::Raw | Mode::Av1 | Mode::NativeH264 | Mode::NativeH264Split => {}
                    }
                }
            }
            self.encode_time += started.elapsed();
            if result < 0 {
                free_h264_metablock(&mut avc420.meta);
                for stream in &mut avc444.bitstream {
                    free_h264_metablock(&mut stream.meta);
                }
                self.encoder = None;
                self.realtime = None;
                self.state.mode = Some(Mode::Raw);
                eprintln!(
                    "H.264 encoder failed; using the graphics pipeline's uncompressed fallback"
                );
                return self.send(pixels, w, h, (0, 0, w, h));
            }
            if encoded.is_none() && result > 0 && mode != Mode::Raw {
                let filter = self.encoder.as_mut().unwrap().range.as_mut().unwrap();
                let streams = if mode == Mode::Avc420 {
                    std::slice::from_mut(&mut avc420)
                } else {
                    &mut avc444.bitstream[..]
                };
                for (stream, output) in streams.iter_mut().zip(&mut signaled) {
                    if stream.length == 0 { continue; }
                    let input = std::slice::from_raw_parts(stream.data, stream.length as usize);
                    let Some(bytes) = filter.apply(input) else {
                        for stream in streams { free_h264_metablock(&mut stream.meta); }
                        eprintln!("Could not signal the system encoder's RDP color range");
                        return false;
                    };
                    *output = bytes;
                    stream.data = output.as_mut_ptr();
                    stream.length = output.len() as u32;
                }
                if mode != Mode::Avc420 {
                    avc444.cbAvc420EncodedBitstream1 = 4
                        + avc444.bitstream[0].meta.numRegionRects * 10
                        + avc444.bitstream[0].length;
                }
            }
            if mode == Mode::Raw {
                for row in top..bottom {
                    let start = ((row * w + left) * 4) as usize;
                    raw.extend_from_slice(&pixels[start..start + ((right - left) * 4) as usize]);
                }
                command.data = raw.as_mut_ptr();
                command.length = raw.len() as u32;
            }
            let encoded_bytes = raw.len() as u64
                + avc420.length as u64
                + avc444
                    .bitstream
                    .iter()
                    .map(|s| s.length as u64)
                    .sum::<u64>();
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            self.mean_encode_ms = if self.encode_samples == 0 {
                elapsed
            } else {
                self.mean_encode_ms * 0.9 + elapsed * 0.1
            };
            self.encode_samples = self.encode_samples.saturating_add(1);
            let mut success = true;
            if result > 0 {
                let frame = self.state.flow.sent.wrapping_add(1);
                let start = HostGfxStart {
                    timestamp: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |t| utc_timestamp(t.as_millis() as u64)),
                    frameId: frame,
                };
                let end = HostGfxEnd { frameId: frame };
                success = send_frame(self.context, &command, &avc444, &start, &end, &video_regions);
                if success {
                    self.state.flow.sent = frame;
                    if mode.native() {
                        self.state.flow.acknowledged = frame;
                    }
                    self.frames_started = true;
                    self.frames += 1;
                    if mode == Mode::Avc420 {
                        self.avc420_frames += 1;
                    }
                    if matches!(mode, Mode::Avc444 | Mode::Avc444v2) {
                        self.avc444_frames += 1;
                    }
                    self.bytes += encoded_bytes;
                }
            }
            if encoded.is_none() {
                free_h264_metablock(&mut avc420.meta);
                for stream in &mut avc444.bitstream {
                    free_h264_metablock(&mut stream.meta);
                }
            }
            if self.measured.elapsed() >= Duration::from_secs(5) {
                let seconds = self.measured.elapsed().as_secs_f64();
                eprintln!(
                    "Graphics performance: {}, {:.1} fps, {:.2} Mbit/s encoded, {:.2} ms encode/frame; AVC444 frames {}, AVC420 frames {}",
                    mode.name(),
                    self.frames as f64 / seconds,
                    self.bytes as f64 * 8.0 / seconds / 1_000_000.0,
                    self.encode_time.as_secs_f64() * 1000.0 / self.frames.max(1) as f64,
                    self.avc444_frames,
                    self.avc420_frames
                );
                self.measured = Instant::now();
                self.frames = 0;
                self.bytes = 0;
                self.encode_time = Duration::ZERO;
                self.avc420_frames = 0;
                self.avc444_frames = 0;
            }
            success
        }
    }
    pub fn cached_desktop(&self, w: u32, h: u32) -> Option<Vec<u8>> {
        self.tiles.as_ref()?.cached_desktop(w, h)
    }
    /// Native streams already have an independent surface per output. Feed
    /// those surfaces directly instead of composing then cropping a desktop.
    pub fn send_outputs(
        &mut self,
        captures: &mut Vec<crate::host::desktop::CapturedOutput>,
        redraw: bool,
        w: u32,
        h: u32,
    ) -> Option<bool> {
        let direct=std::env::var("FNRDP_HOST_DIRECT_RDPGFX").as_deref()==Ok("1") && self.state.mode==Some(Mode::Avc420);
        if !self.state.mode.is_some_and(Mode::native) && !direct {
            return None;
        }
        if !unsafe { self.surface(w, h) } {
            return Some(false);
        }
        if !self.state.mode.is_some_and(Mode::native) && !direct {
            return None;
        }
        let frame = self.state.flow.sent.wrapping_add(1);
        let started = Instant::now();
        let result = if direct {
            let start=HostGfxStart {
                timestamp:std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0,|t|utc_timestamp(t.as_millis() as u64)),
                frameId:frame,
            };
            unsafe{self.tiles.as_mut()?.send_compat_outputs(self.context,captures,redraw,Mode::Avc420,&start)}
        } else {self.tiles.as_mut()?.send_outputs(
            captures,
            redraw,
            (w, h),
            frame,
            self.native_epoch,
            self.native.as_mut()?,
        )};
        let elapsed = if direct { started.elapsed() } else { self.tiles.as_ref()?.elapsed() };
        Some(self.finish_tiles(result, self.state.mode.unwrap(), frame, elapsed))
    }
    fn fallback_avc420(&mut self, reason: &str) {
        if let Some(native) = &mut self.native {
            if !native.failed {
                native.fail(reason);
            }
        }
        self.state.mode = Some(Mode::Avc420);
        self.reset_surface = true;
        self.native_redraw = true;
        self.frames_started = false;
        self.state.flow.acknowledged = self.state.flow.sent;
        self.mean_encode_ms = 0.0;
        self.encode_samples = 0;
    }
    fn send_tiles(&mut self, pixels: &[u8], w: u32, h: u32, region: (u32, u32, u32, u32), video_regions: &[desktop::Rect]) -> bool {
        let mode = self.state.mode.unwrap();
        let frame = self.state.flow.sent.wrapping_add(1);
        let start = HostGfxStart {
            timestamp: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |t| utc_timestamp(t.as_millis() as u64)),
            frameId: frame,
        };
        let started = Instant::now();
        let result = if mode.native() {
            self.tiles.as_mut().unwrap().send_native(
                pixels,
                (w, h),
                region,
                frame,
                self.native_epoch,
                self.native.as_mut().unwrap(),
            )
        } else {
            unsafe {
                self.tiles
                    .as_mut()
                    .unwrap()
                    .send(self.context, pixels, w, h, region, mode, &start, video_regions)
            }
        };
        self.finish_tiles(result, mode, frame, started.elapsed())
    }
    fn finish_tiles(
        &mut self,
        result: Option<Option<u64>>,
        mode: Mode,
        frame: u32,
        elapsed: Duration,
    ) -> bool {
        let Some(result) = result else {
            if mode.native() {
                self.fallback_avc420("Native graphics encoding or delivery failed");
                return true;
            }
            // A hardware-to-software encoder transition returns before the
            // surface layer starts its wire frame. Recreate all histories in
            // AVC420 rather than sending software AVC444 under the old mode.
            if mode != Mode::Avc420 && self.tiles.as_ref().is_some_and(|t| !t.hardware() || !t.gpu_conversion()) {
                self.fallback_avc420("Output encoder fell back to software; using AVC420");
                return true;
            }
            // Other failures may occur inside a wire frame; do not retry it.
            eprintln!("Independent graphics surface encoding or transport failed");
            return false;
        };
        if let Some(bytes) = result {
            self.state.flow.sent = frame;
            if mode.native() {
                self.state.flow.acknowledged = frame;
            }
            self.frames_started = true;
            self.frames += 1;
            self.bytes += bytes;
            self.encode_time += elapsed;
            let ms = elapsed.as_secs_f64() * 1000.0;
            self.mean_encode_ms = if self.encode_samples == 0 {
                ms
            } else {
                self.mean_encode_ms * 0.9 + ms * 0.1
            };
            self.encode_samples = self.encode_samples.saturating_add(1);
            if self.measured.elapsed() >= Duration::from_secs(5) {
                let seconds = self.measured.elapsed().as_secs_f64();
                eprintln!(
                    "Graphics performance: {}, independent surfaces, {:.1} fps, {:.2} Mbit/s encoded, {:.2} ms encode/frame",
                    mode.name(),
                    self.frames as f64 / seconds,
                    self.bytes as f64 * 8.0 / seconds / 1_000_000.0,
                    self.encode_time.as_secs_f64() * 1000.0 / self.frames.max(1) as f64
                );
                self.measured = Instant::now();
                self.frames = 0;
                self.bytes = 0;
                self.encode_time = Duration::ZERO;
            }
        }
        true
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        unsafe {
            if self.opened {
                if let Some(close) = (*self.context).Close {
                    close(self.context);
                }
            }
            rdpgfx_server_context_free(self.context);
        }
    }
}

// A high-refresh display is a ceiling, not a responsiveness guarantee. Warn
// only after sustained processing slower than 25 updates/s; 24 ms on a 170 Hz
// display should not degrade an otherwise healthy network indicator.
fn slow_graphics(mean_ms: f64, samples: u32) -> bool {
    samples >= 12 && mean_ms > 40.0
}

#[cfg(test)]
mod tests {

    use super::*;
    unsafe extern "C" {
        fn avc444_decompress(
            context: *mut c_void, operation: u8,
            rects: *const HostRectangle, count: u32, data: *const u8, size: u32,
            aux_rects: *const HostRectangle, aux_count: u32, aux: *const u8, aux_size: u32,
            pixels: *mut u8, format: u32, stride: u32, width: u32, height: u32, codec: u32,
        ) -> i32;
    }
    #[test]
    fn moving_preview_cannot_overwrite_exact_surrounding_desktop_pixels() {
        struct Display {
            decoder: H264,
            pixels: Vec<u8>,
            w: u32,
            h: u32,
        }
        unsafe extern "C" fn begin(_: *mut HostGfx, _: *const HostGfxStart) -> u32 {
            0
        }
        unsafe extern "C" fn end(_: *mut HostGfx, _: *const HostGfxEnd) -> u32 {
            0
        }
        unsafe extern "C" fn draw(context: *mut HostGfx, command: *const HostGfxCommand) -> u32 {
            unsafe {
                let screen = &mut *(*context).custom.cast::<Display>();
                let command = &*command;
                let picture = &*command.extra.cast::<HostAvc444>();
                let [a, b] = picture.bitstream;
                u32::from(
                    avc444_decompress(
                        screen.decoder.context,
                        picture.LC,
                        a.meta.regionRects,
                        a.meta.numRegionRects,
                        a.data,
                        a.length,
                        b.meta.regionRects,
                        b.meta.numRegionRects,
                        b.data,
                        b.length,
                        screen.pixels.as_mut_ptr(),
                        PIXEL_FORMAT_BGRX32,
                        screen.w * 4,
                        screen.w,
                        screen.h,
                        command.codecId,
                    ) < 0,
                )
            }
        }
        let (w, h) = (384u32, 256u32);
        let now = Instant::now();
        for version in [1, 2] {
            let mut frame = vec![255; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let at = ((y * w + x) * 4) as usize;
                    frame[at..at + 3].copy_from_slice(if x % 32 < 3 {
                        &[231, 117, 42]
                    } else {
                        &[37, 35, 32]
                    });
                }
            }
            let mut desktop = desktop::Desktop::new(w, h, &[(1, 0, 0, w, h)]).unwrap();
            assert!(matches!(
                desktop.plan(&frame, now),
                Some(desktop::Plan::Updates(_))
            ));
            let background = frame.clone();
            let mut encoder = H264::new().unwrap();
            assert!(encoder.reset(w, h));
            let decoder = H264 {
                context: unsafe { h264_context_new(0) },
                invalidated: false,
                range: None,
            };
            assert_ne!(unsafe { h264_context_reset(decoder.context, w, h) }, 0);
            let mut screen = Display {
                decoder,
                pixels: frame.clone(),
                w,
                h,
            };
            let mut context: HostGfx = zero();
            context.custom = (&mut screen as *mut Display).cast();
            context.StartFrame = Some(begin);
            context.EndFrame = Some(end);
            context.SurfaceCommand = Some(draw);
            let full = HostRectangle {
                left: 0,
                top: 0,
                right: w as u16,
                bottom: h as u16,
            };
            let mut previous_video = Vec::new();
            for tick in 1..=24 {
                for y in 64..192 {
                    for x in 64..256 {
                        let at = ((y * w + x) * 4) as usize;
                        frame[at..at + 3].copy_from_slice(&[
                            (x * 3 + y + tick * 13) as u8,
                            (y * 5 + tick * 7) as u8,
                            (x ^ y ^ (tick * 19)) as u8,
                        ]);
                    }
                }
                let Some(desktop::Plan::Video(regions)) =
                    desktop.plan(&frame, now + Duration::from_millis(tick as u64 * 16))
                else {
                    panic!("preview should use video")
                };
                let mut picture: HostAvc444 = zero();
                let (a, b) = picture.bitstream.split_at_mut(1);
                assert!(
                    unsafe {
                        avc444_compress(
                            encoder.context,
                            frame.as_ptr(),
                            PIXEL_FORMAT_BGRX32,
                            w * 4,
                            w,
                            h,
                            version,
                            &full,
                            &mut picture.LC,
                            &mut a[0].data,
                            &mut a[0].length,
                            &mut b[0].data,
                            &mut b[0].length,
                            &mut a[0].meta,
                            &mut b[0].meta,
                        )
                    } > 0
                );
                let command = HostGfxCommand {
                    surfaceId: 1,
                    codecId: if version == 1 {
                        RDPGFX_CODECID_AVC444
                    } else {
                        RDPGFX_CODECID_AVC444v2
                    },
                    width: w,
                    height: h,
                    right: w,
                    bottom: h,
                    ..zero()
                };
                assert!(unsafe {
                    send_frame(
                        &mut context,
                        &command,
                        &picture,
                        &HostGfxStart {
                            timestamp: 0,
                            frameId: tick,
                        },
                        &HostGfxEnd { frameId: tick },
                        &regions,
                    )
                });
                for stream in &mut picture.bitstream {
                    unsafe {
                        free_h264_metablock(&mut stream.meta);
                    }
                }
                let mut current_video = Vec::new();
                for y in 0..h {
                    for x in 0..w {
                        let at = ((y * w + x) * 4) as usize;
                        if (64..256).contains(&x) && (64..192).contains(&y) {
                            current_video.extend_from_slice(&screen.pixels[at..at + 3]);
                        } else {
                            assert_eq!(
                                &screen.pixels[at..at + 3],
                                &background[at..at + 3],
                                "AVC444v{version} tick {tick}, background at {x},{y}"
                            );
                        }
                    }
                }
                assert_ne!(current_video, previous_video, "preview must keep moving");
                previous_video = current_video;
            }
        }
    }
    #[test]
    fn software_video_repaints_pixels_overwritten_by_exact_desktop_updates() {
        for version in [1, 2] {
            let (w, h) = (128, 64);
            let mut encoder = H264::new().unwrap();
            assert!(encoder.reset(w, h));
            let decoder = H264 { context: unsafe { h264_context_new(0) }, invalidated: false, range: None };
            assert_ne!(unsafe { h264_context_reset(decoder.context, w, h) }, 0);
            let mut frame = vec![160; (w * h * 4) as usize];
            for y in 32..h {
                for x in 0..w {
                    let p = ((y * w + x) * 4) as usize;
                    frame[p..p+3].copy_from_slice(&[[0,0,255], [0,255,0], [255,0,0], [32,35,38]][(x / 32) as usize]);
                }
            }
            let mut display = vec![0; frame.len()];
            let region = HostRectangle { left: 0, top: 0, right: w as u16, bottom: h as u16 };
            for transition in 0..24 {
                // An exact bitmap/cache update replaced the displayed pixels
                // between video frames. Even the SAME old source now needs a
                // complete video repaint, including both AVC444 subpictures.
                if transition > 0 {
                    display.fill(11); // Simulate an intervening exact bitmap/cache restore.
                    encoder.invalidate();
                }
                // Also exercise a small change in otherwise reused video.
                frame[..4].fill(if transition % 3 == 0 { 160 } else { 144 });
                assert!(encoder.prepare(w, h));
                let mut streams: [HostAvc420; 2] = zero();
                let (first, second) = streams.split_at_mut(1);
                let mut operation = 255;
                let result = unsafe { avc444_compress(
                    encoder.context, frame.as_ptr(), PIXEL_FORMAT_BGRX32, w * 4, w, h,
                    version, &region, &mut operation,
                    &mut first[0].data, &mut first[0].length,
                    &mut second[0].data, &mut second[0].length,
                    &mut first[0].meta, &mut second[0].meta,
                ) };
                let mut tagged = [Vec::new(), Vec::new()];
                if result > 0 {
                    for (stream, bytes) in streams.iter_mut().zip(&mut tagged) {
                        *bytes = encoder.range.as_mut().unwrap().apply(unsafe {
                            std::slice::from_raw_parts(stream.data, stream.length as usize)
                        }).expect("RDP video color metadata");
                        stream.data = bytes.as_mut_ptr();
                        stream.length = bytes.len() as u32;
                    }
                    if transition == 0 {
                        use std::io::Write;
                        let mut probe = std::process::Command::new("ffprobe")
                            .args(["-v", "error", "-f", "h264", "-show_entries", "frame=color_range,color_space",
                                "-of", "default=noprint_wrappers=1", "-i", "pipe:0"])
                            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped())
                            .spawn().expect("system FFmpeg probe");
                        probe.stdin.take().unwrap().write_all(&tagged[0]).unwrap();
                        let output = probe.wait_with_output().unwrap();
                        assert!(output.status.success());
                        let metadata = String::from_utf8(output.stdout).unwrap();
                        assert!(metadata.contains("color_range=pc"), "{metadata}");
                        assert!(metadata.contains("color_space=bt709"), "{metadata}");
                    }
                }
                let counts = streams.map(|s| s.meta.numRegionRects);
                let lengths = streams.map(|s| s.length);
                let decoded = if result > 0 { unsafe { avc444_decompress(
                    decoder.context, operation,
                    streams[0].meta.regionRects, counts[0], streams[0].data, lengths[0],
                    streams[1].meta.regionRects, counts[1], streams[1].data, lengths[1],
                    display.as_mut_ptr(), PIXEL_FORMAT_BGRX32, w * 4, w, h,
                    if version == 1 { RDPGFX_CODECID_AVC444 } else { RDPGFX_CODECID_AVC444v2 },
                ) } } else { -1 };
                for stream in &mut streams { unsafe { free_h264_metablock(&mut stream.meta) }; }
                assert!(result > 0, "AVC444v{version} transition {transition}: skipped repaint ({result})");
                assert_eq!(operation, 0, "AVC444v{version} transition {transition}");
                assert_eq!(counts, [1, 1], "AVC444v{version} transition {transition}");
                assert!(lengths.iter().all(|n| *n > 0));
                assert!(decoded >= 0, "AVC444v{version} transition {transition}: decode failed");
                assert!(display.chunks_exact(4).zip(frame.chunks_exact(4))
                    .all(|(a,b)| (0..3).all(|c| a[c].abs_diff(b[c]) < 20)),
                    "AVC444v{version} transition {transition}: stale pixels after exact update");
            }
        }
    }
    #[test]
    fn graphics_warning_reports_sustained_slowness_instead_of_missing_high_refresh() {
        assert!(!slow_graphics(24.4, 100));
        assert!(!slow_graphics(40.0, 100));
        assert!(!slow_graphics(90.0, 11));
        assert!(slow_graphics(49.3, 100));
        assert!(slow_graphics(90.0, 12));
    }
    #[test]
    fn recreated_graphics_surface_receives_a_complete_avc444_picture() {
        for version in [1, 2] {
            let mut encoder = H264::new().expect("system H.264 encoder");
            let (w, h) = (128, 64);
            let pixels = vec![160u8; (w * h * 4) as usize];
            let region = HostRectangle {
                left: 0,
                top: 0,
                right: w as u16,
                bottom: h as u16,
            };
            assert!(encoder.reset(w, h));
            // Recreating a client surface must invalidate encoder dirty history,
            // even when the captured desktop has not changed since the old one.
            for generation in 0..2 {
                if generation != 0 {
                    assert!(encoder.reset(w, h));
                }
                let mut streams: [HostAvc420; 2] = zero();
                let (first, second) = streams.split_at_mut(1);
                let mut operation = 255;
                let result = unsafe {
                    avc444_compress(
                        encoder.context,
                        pixels.as_ptr(),
                        PIXEL_FORMAT_BGRX32,
                        w * 4,
                        w,
                        h,
                        version,
                        &region,
                        &mut operation,
                        &mut first[0].data,
                        &mut first[0].length,
                        &mut second[0].data,
                        &mut second[0].length,
                        &mut first[0].meta,
                        &mut second[0].meta,
                    )
                };
                let rects = streams.map(|s| s.meta.numRegionRects);
                let lengths = streams.map(|s| s.length);
                for stream in &mut streams {
                    unsafe { free_h264_metablock(&mut stream.meta) };
                }
                assert!(
                    result > 0,
                    "AVC444v{version} surface {generation} returned {result}"
                );
                assert_eq!(operation, 0, "AVC444v{version} surface {generation}");
                assert_eq!(rects, [1, 1], "AVC444v{version} surface {generation}");
                assert!(lengths.iter().all(|n| *n > 0));
            }
        }
    }
    #[test]
    fn avc444_subpictures_share_a_frame_and_use_their_own_payloads() {
        unsafe extern "C" fn begin(context: *mut HostGfx, frame: *const HostGfxStart) -> u32 {
            unsafe {
                let events = &mut *(*context).custom.cast::<Vec<(u32, u32, u32)>>();
                events.push((10, (*frame).frameId, 0));
            }
            0
        }
        unsafe extern "C" fn picture(context: *mut HostGfx, command: *const HostGfxCommand) -> u32 {
            unsafe {
                let part = &*(*command).extra.cast::<HostAvc444>();
                let events = &mut *(*context).custom.cast::<Vec<(u32, u32, u32)>>();
                events.push((
                    part.LC.into(),
                    part.cbAvc420EncodedBitstream1,
                    part.bitstream[0].length,
                ));
            }
            0
        }
        unsafe extern "C" fn end(context: *mut HostGfx, frame: *const HostGfxEnd) -> u32 {
            unsafe {
                let events = &mut *(*context).custom.cast::<Vec<(u32, u32, u32)>>();
                events.push((11, (*frame).frameId, 0));
            }
            0
        }
        for codec in [RDPGFX_CODECID_AVC444, RDPGFX_CODECID_AVC444v2] {
            for operation in 0..=2 {
                let mut events = Vec::<(u32, u32, u32)>::new();
                let mut context: HostGfx = zero();
                context.custom = (&mut events as *mut Vec<_>).cast();
                context.StartFrame = Some(begin);
                context.SurfaceCommand = Some(picture);
                context.EndFrame = Some(end);
                let mut command: HostGfxCommand = zero();
                command.codecId = codec;
                let mut payload: HostAvc444 = zero();
                payload.LC = operation;
                payload.cbAvc420EncodedBitstream1 = 114;
                payload.bitstream[0].length = 100;
                payload.bitstream[1].length = 80;
                let start = HostGfxStart {
                    timestamp: 0,
                    frameId: 7,
                };
                let end = HostGfxEnd { frameId: 7 };
                assert!(unsafe { send_frame(&mut context, &command, &payload, &start, &end, &[]) });
                let mut expected = vec![(10, 7, 0)];
                if operation != 2 {
                    expected.push((1, 114, 100));
                }
                if operation != 1 {
                    expected.push((2, 0, 80));
                }
                expected.push((11, 7, 0));
                assert_eq!(events, expected);
            }
        }
    }
    #[test]
    fn graphics_timestamps_pack_utc_components_and_roll_over_at_midnight() {
        for ms in [0, 999, 1000, 1023, 60_000, 86_399_999, 86_400_000] {
            let timestamp = utc_timestamp(ms);
            assert_eq!(u64::from(timestamp & 1023), ms % 1000);
            assert_eq!(u64::from(timestamp >> 10 & 63), ms / 1000 % 60);
            assert_eq!(u64::from(timestamp >> 16 & 63), ms / 60000 % 60);
            assert_eq!(u64::from(timestamp >> 22), ms / 3600000 % 24);
        }
    }
    fn cap(version: u32, flags: u32) -> HostGfxCapset {
        HostGfxCapset {
            version,
            length: 4,
            flags,
        }
    }
    #[test]
    fn software_streams_use_avc420_while_hardware_keeps_its_mode() {
        for mode in [Mode::Av1, Mode::NativeH264, Mode::NativeH264Split,
            Mode::Avc444v2, Mode::Avc444, Mode::Avc420] {
            assert_eq!(mode.for_encoder(false), Mode::Avc420);
            assert_eq!(mode.for_encoder(true), if mode.native() { mode } else { Mode::Avc420 });
        }
        assert_eq!(Mode::Raw.for_encoder(false), Mode::Raw);
        for mode in [Mode::Av1, Mode::NativeH264, Mode::NativeH264Split] {
            assert_eq!(mode.fallback(), Some(Mode::Avc420));
        }
    }
    #[test]
    fn capabilities_select_only_advertised_supported_formats() {
        let caps = [
            cap(RDPGFX_CAPVERSION_81, RDPGFX_CAPS_FLAG_AVC420_ENABLED),
            cap(RDPGFX_CAPVERSION_107, 0),
        ];
        assert_eq!(select(&caps, true, "").unwrap().1, Mode::Avc420);
        assert_eq!(select(&caps, true, "avc420").unwrap().1, Mode::Avc420);
        assert_eq!(select(&caps, false, "").unwrap().1, Mode::Raw);
        assert_eq!(select(&caps[..1], true, "").unwrap().1, Mode::Avc420);
        assert_eq!(
            select(
                &[cap(RDPGFX_CAPVERSION_107, RDPGFX_CAPS_FLAG_AVC_DISABLED)],
                true,
                ""
            )
            .unwrap()
            .1,
            Mode::Raw
        );
        assert!(select(&[cap(u32::MAX, 0)], true, "").is_none());
    }
    #[test]
    fn graphics_fallbacks_are_bounded_and_keep_enhanced_formats_first() {
        let mut mode = Some(Mode::Avc444v2);
        for expected in [Mode::Avc444v2, Mode::Avc420, Mode::Raw] {
            assert_eq!(mode, Some(expected));
            mode = mode.unwrap().fallback();
        }
        assert_eq!(mode, None);
    }
    #[test]
    fn recovery_requires_real_acknowledgement_and_keeps_queue_bounded() {
        let mut state = State {
            mode: Some(Mode::Raw), h264: false, preference: String::new(),
            flow: Flow { sent: 12, acknowledged: 10, suspended: false },
            generation: 0, ack_revision: 0, mac_client: true,
        };
        let mut context: HostGfx = zero();
        context.custom = (&mut state as *mut State).cast();
        let mut recovery = recovery::Recovery::default();
        assert!(!state.flow.available());
        assert_eq!(recovery.next(false), recovery::Action::Redraw);
        // Replacing a surface retires old frames, but is not client progress.
        state.flow.acknowledged = state.flow.sent;
        for _ in 0..2 {
            assert!(state.flow.available());
            state.flow.sent += 1;
        }
        assert!(!state.flow.available());
        let mut ack = HostGfxAck { frameId: 11, queueDepth: 0, totalFramesDecoded: 11 };
        unsafe { acknowledged(&mut context, &ack); }
        recovery.observe(state.ack_revision);
        assert_eq!(recovery.next(false), recovery::Action::Refuse);
        assert!(!state.flow.available());
        // A delayed ACK for a newly sent frame resumes the bounded pipeline.
        ack.frameId = 13;
        unsafe { acknowledged(&mut context, &ack); }
        recovery.observe(state.ack_revision);
        assert!(state.flow.available());
        assert_eq!(recovery.next(false), recovery::Action::Redraw);
    }
    #[test]
    fn slow_clients_cannot_accumulate_a_video_queue() {
        let mut flow = Flow {
            sent: 2,
            acknowledged: 0,
            suspended: false,
        };
        assert!(!flow.available());
        flow.acknowledge(1, 0);
        assert!(flow.available());
        flow.acknowledge(9, 0);
        assert_eq!(flow.acknowledged, 1);
        flow.acknowledge(0, 0);
        assert_eq!(flow.acknowledged, 1);
        flow.acknowledge(0, u32::MAX);
        assert!(flow.available());
        flow = Flow {
            sent: 0,
            acknowledged: u32::MAX - 1,
            suspended: false,
        };
        assert!(!flow.available());
        flow.acknowledge(u32::MAX, 0);
        assert!(flow.available());
        flow.acknowledge(0, 0);
        assert!(flow.available());
    }
}
