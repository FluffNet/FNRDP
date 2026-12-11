//! Low-delay system FFmpeg encoder. FreeRDP's public YUV API provides the
//! protocol-specific AVC444 packing; no private library structures are used.
use super::*;
use std::ffi::{CStr, CString};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
unsafe extern "C" {
    fn vaGetConfigAttributes(
        display: *mut c_void,
        profile: i32,
        entry: i32,
        attributes: *mut HostVaAttribute,
        count: i32,
    ) -> i32;
    fn avcodec_find_encoder_by_name(name: *const c_char) -> *const c_void;
    fn avcodec_alloc_context3(codec: *const c_void) -> *mut HostAvCodecContext;
    fn avcodec_free_context(context: *mut *mut HostAvCodecContext);
    fn avcodec_open2(
        context: *mut HostAvCodecContext,
        codec: *const c_void,
        options: *mut c_void,
    ) -> i32;
    fn avcodec_send_frame(context: *mut HostAvCodecContext, frame: *const HostAvFrame) -> i32;
    fn avcodec_receive_packet(context: *mut HostAvCodecContext, packet: *mut HostAvPacket) -> i32;
    pub(super) fn av_frame_alloc() -> *mut HostAvFrame;
    pub(super) fn av_frame_free(frame: *mut *mut HostAvFrame);
    fn av_frame_ref(destination: *mut HostAvFrame, source: *const HostAvFrame) -> i32;
    fn av_frame_get_buffer(frame: *mut HostAvFrame, align: i32) -> i32;
    fn av_frame_make_writable(frame: *mut HostAvFrame) -> i32;
    fn av_frame_unref(frame: *mut HostAvFrame);
    fn av_hwdevice_ctx_create(
        device: *mut *mut HostAvBuffer,
        kind: i32,
        name: *const c_char,
        options: *mut c_void,
        flags: i32,
    ) -> i32;
    fn av_hwframe_ctx_alloc(device: *mut HostAvBuffer) -> *mut HostAvBuffer;
    fn av_hwframe_ctx_init(frames: *mut HostAvBuffer) -> i32;
    pub(super) fn av_hwframe_get_buffer(
        frames: *mut HostAvBuffer,
        frame: *mut HostAvFrame,
        flags: i32,
    ) -> i32;
    fn av_hwframe_transfer_data(
        destination: *mut HostAvFrame,
        source: *const HostAvFrame,
        flags: i32,
    ) -> i32;
    fn av_hwframe_map(destination: *mut HostAvFrame, source: *const HostAvFrame, flags: i32) -> i32;
    pub(super) fn av_buffer_ref(buffer: *const HostAvBuffer) -> *mut HostAvBuffer;
    pub(super) fn av_buffer_unref(buffer: *mut *mut HostAvBuffer);
    fn av_packet_alloc() -> *mut HostAvPacket;
    fn av_packet_free(packet: *mut *mut HostAvPacket);
    fn av_packet_unref(packet: *mut HostAvPacket);
    fn av_opt_set(
        object: *mut c_void,
        name: *const c_char,
        value: *const c_char,
        flags: i32,
    ) -> i32;
    fn yuv_context_new(encoder: i32, flags: u32) -> *mut c_void;
    fn yuv_context_reset(context: *mut c_void, w: u32, h: u32) -> i32;
    fn yuv_context_free(context: *mut c_void);
    fn yuv420_context_encode(
        context: *mut c_void,
        pixels: *const u8,
        stride: u32,
        format: u32,
        strides: *const u32,
        planes: *const *mut u8,
        regions: *const HostRectangle,
        count: u32,
    ) -> i32;
    fn yuv444_context_encode(
        context: *mut c_void,
        version: u8,
        pixels: *const u8,
        stride: u32,
        format: u32,
        strides: *const u32,
        luma: *const *mut u8,
        chroma: *const *mut u8,
        regions: *const HostRectangle,
        count: u32,
    ) -> i32;
}
/// An immutable picture lease transferred to the exclusive auxiliary codec
/// thread. Refcounted storage stays alive until the codec has consumed it.
struct Picture(*mut HostAvFrame);
unsafe impl Send for Picture {}
impl Picture {
    unsafe fn copy(frame: *const HostAvFrame) -> Option<Self> {
        unsafe {
            let picture = Self(av_frame_alloc());
            if picture.0.is_null() || av_frame_ref(picture.0, frame) < 0 { return None; }
            Some(picture)
        }
    }
}
impl Drop for Picture {
    fn drop(&mut self) { unsafe { av_frame_free(&mut self.0); } }
}
// FFmpeg device references are atomically refcounted. The context itself is
// created, used and destroyed exclusively on the worker thread.
struct SharedDevice(*mut HostAvBuffer);
unsafe impl Send for SharedDevice {}
impl SharedDevice {
    unsafe fn copy(device: *mut HostAvBuffer) -> Self {
        Self(if device.is_null() { ptr::null_mut() } else { unsafe { av_buffer_ref(device) } })
    }
    fn pointer(&self) -> *mut HostAvBuffer { self.0 }
}
impl Drop for SharedDevice {
    fn drop(&mut self) { unsafe { av_buffer_unref(&mut self.0); } }
}
struct Auxiliary {
    software:bool,
    request: Option<SyncSender<Picture>>,
    response: Receiver<Option<Vec<u8>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Auxiliary {
    fn new(parent: &Encoder) -> Option<Self> {
        let device = unsafe { SharedDevice::copy(parent.device) };
        if !parent.device.is_null() && device.pointer().is_null() { return None; }
        let (w,h,backend,rate,low_power) = (parent.width,parent.height,parent.backend,parent.refresh_rate,parent.low_power);
        let software=backend=="h264_vaapi" && std::env::var("FNRDP_HOST_CPU_COLOR_ENCODER").as_deref()==Ok("1");
        let render_node=parent.render_node.clone();
        let isolated=render_node.is_some() && backend.ends_with("_vaapi") && std::env::var("FNRDP_HOST_ISOLATED_ENCODERS").as_deref()==Ok("1");
        let (request,jobs) = sync_channel::<Picture>(1);
        let (results,response) = sync_channel(1);
        let (ready,initialized) = sync_channel(1);
        let thread = std::thread::Builder::new().name("fnrdp-color-encode".into()).spawn(move || {
            let Some(mut encoder) = Encoder::with_device_mode(w,h,if software {"libx264_nv12"}else{backend},rate,render_node.as_deref(),low_power && !software,if isolated {None} else {Some(device.pointer())}) else {
                let _ = ready.send(false); return;
            };
            // This thread only encodes; color conversion belongs to its parent.
            encoder.gpu.take();
            if ready.send(true).is_err() { return; }
            while let Ok(picture) = jobs.recv() {
                let bytes = unsafe { if software {encoder.downloaded_picture(picture.0)}else if isolated {encoder.imported_picture(picture.0)} else {encoder.picture(picture.0)} };
                if results.send(bytes).is_err() { break; }
            }
        }).ok()?;
        if initialized.recv().ok() != Some(true) { let _ = thread.join(); return None; }
        Some(Self{software,request:Some(request),response,thread:Some(thread)})
    }
    unsafe fn submit(&self, frame: *const HostAvFrame) -> bool {
        let Some(picture) = (unsafe { Picture::copy(frame) }) else { return false; };
        self.request.as_ref().is_some_and(|q|q.send(picture).is_ok())
    }
    fn receive(&self) -> Option<Vec<u8>> { self.response.recv().ok().flatten() }
}
impl Drop for Auxiliary {
    fn drop(&mut self) {
        self.request.take();
        // Exactly one picture can be outstanding, so its response fits even
        // during error cleanup. Join before releasing the parent surface pool.
        if let Some(thread) = self.thread.take() { let _ = thread.join(); }
    }
}
pub struct Encoder {
    desktop601: bool,
    color_range: Option<super::range::FullRange>,
    auxiliary:Option<Auxiliary>,
    preparation:Option<super::prepare::Worker>,
    low_power:bool,
    nv12:bool,
    render_node:Option<std::path::PathBuf>,
    gpu: Option<super::gpu::Converter>,
    mode: Option<Mode>,
    context: *mut HostAvCodecContext,
    frame: *mut HostAvFrame,
    packet: *mut HostAvPacket,
    yuv: *mut c_void,
    width: u32,
    height: u32,
    stride: [u32; 3],
    planes: [[Vec<u8>; 3]; 2],
    padded: Vec<u8>,
    sequence: i64,
    hardware_frame: *mut HostAvFrame,
    hardware_frames: *mut HostAvBuffer,
    device: *mut HostAvBuffer,
    backend: &'static str,
    refresh_rate: f64,
    timings: [Duration; 3],
    timing_frames: u32,
    timing_started: Instant,
    dma:bool,
}
#[derive(Clone, Copy)]
struct DeviceMode { low_power: bool, bounded: bool }
fn rate_control<T>(bounded: bool, mut open: impl FnMut(bool) -> Option<T>) -> Option<T> {
    if bounded {
        if let Some(encoder) = open(true) { return Some(encoder); }
        eprintln!("Bounded H.264 rate control unavailable; retaining the hardware constant-quality encoder");
    }
    open(false)
}
impl Encoder {
    pub(super) fn desktop601(&mut self) -> Option<()> {
        let mut range = super::range::FullRange::new()?;
        range.desktop601()?;
        self.color_range = Some(range);
        self.desktop601 = true;
        if let Some(gpu) = &mut self.gpu { gpu.set_desktop601(); }
        Some(())
    }
    pub fn backend(&self) -> &'static str {
        if self.auxiliary.as_ref().is_some_and(|aux|aux.software){"h264_vaapi + libx264 (color)"}else{self.backend}
    }
    pub fn hardware(&self) -> bool {
        matches!(self.backend(), "h264_vaapi" | "h264_nvenc" | "av1_vaapi" | "av1_nvenc")
    }
    pub fn fully_accelerated(&self) -> bool { self.hardware() && self.gpu_conversion() }
    pub fn supports_video_mode(&self, mode: Mode) -> bool {
        mode == Mode::Avc420 || (self.fully_accelerated()
            && !(mode == Mode::NativeH264Split
                && std::env::var("FNRDP_HOST_CPU_COLOR_ENCODER").as_deref() == Ok("1")))
    }
    pub fn encode_video(&mut self, pixels: &[u8], mode: Mode, region: &HostRectangle) -> Option<[Vec<u8>; 2]> {
        if !self.supports_video_mode(mode) { return None; }
        let mut result = self.encode(pixels, mode, region);
        if let Some(streams) = &mut result && let Some(range) = &mut self.color_range {
            for stream in streams.iter_mut().filter(|stream| !stream.is_empty()) {
                *stream = range.apply(stream)?;
            }
        }
        if !self.supports_video_mode(mode) { None } else { result }
    }
    pub fn encode_video_capture(&mut self, capture: &crate::host::desktop::dmabuf::Frame, mode: Mode) -> Option<[Vec<u8>; 2]> {
        if !self.supports_video_mode(mode) { return None; }
        let result = self.encode_capture(capture, mode);
        if !self.supports_video_mode(mode) { None } else { result }
    }
    pub fn gpu_capture(&self)->bool{self.dma}
    fn ensure_histories(&mut self,mode:Mode)->bool {
        if mode==Mode::NativeH264Split && self.auxiliary.is_none() {
            self.auxiliary=Auxiliary::new(self);
            if self.auxiliary.is_none(){return false;}
            eprintln!("Independent brightness and color encoding histories initialized");
        }
        true
    }
    pub fn available() -> bool {
        unsafe { !avcodec_find_encoder_by_name(c"libx264".as_ptr()).is_null() }
    }
    pub fn new(width: u32, height: u32, refresh_rate: f64) -> Option<Self> {
        let requested = std::env::var("FNRDP_HOST_ENCODER").unwrap_or_default();
        let backends: &[&str] = match requested.as_str() {
            "x264" => &["libx264"],
            "vaapi" => &["h264_vaapi", "libx264"],
            "nvenc" => &["h264_nvenc", "libx264"],
            _ => &["h264_vaapi", "h264_nvenc", "libx264"],
        };
        backends
            .iter()
            .find_map(|name| Self::with_backend(width, height, name, refresh_rate))
    }
    pub(super) fn new_av1(width: u32, height: u32, rate: f64) -> Option<Self> {
        ["av1_vaapi", "av1_nvenc"]
            .iter()
            .find_map(|name| Self::with_backend(width, height, name, rate))
    }
    fn with_backend(width: u32, height: u32, name: &str, refresh_rate: f64) -> Option<Self> {
        if name.ends_with("_vaapi") {
            let mut nodes = std::fs::read_dir("/dev/dri")
                .ok()?
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("renderD"))
                .map(|e| e.path())
                .collect::<Vec<_>>();
            nodes.sort();
            nodes
                .iter()
                .find_map(|node| Self::with_device(width, height, name, refresh_rate, Some(node)))
        } else {
            Self::with_device(width, height, name, refresh_rate, None)
        }
    }
    fn with_device(
        width: u32,
        height: u32,
        name: &str,
        refresh_rate: f64,
        render_node: Option<&std::path::Path>,
    ) -> Option<Self> {
        // Prefer the dedicated VA-API encoding engine when the driver exposes
        // it. Failed initialization retains the normal hardware encoder.
        if name == "h264_vaapi"
            && std::env::var("FNRDP_HOST_LOW_POWER").as_deref() != Ok("0")
            && let Some(encoder) = Self::with_device_mode(
                width, height, name, refresh_rate, render_node, true,None,
            )
        {
            return Some(encoder);
        }
        Self::with_device_mode(width, height, name, refresh_rate, render_node, false,None)
    }
    fn with_device_mode(
        width: u32,
        height: u32,
        name: &str,
        refresh_rate: f64,
        render_node: Option<&std::path::Path>,
        low_power: bool,
        shared_device:Option<*mut HostAvBuffer>,
    ) -> Option<Self> {
        let bounded = matches!(name, "h264_vaapi" | "h264_nvenc")
            && std::env::var("FNRDP_HOST_H264_RATE_CONTROL").as_deref() != Ok("cqp");
        rate_control(bounded, |bounded| Self::open_device_mode(width, height, name,
            refresh_rate, render_node, DeviceMode { low_power, bounded }, shared_device))
    }
    fn open_device_mode(
        width: u32, height: u32, name: &str, refresh_rate: f64,
        render_node: Option<&std::path::Path>, mode: DeviceMode,
        shared_device: Option<*mut HostAvBuffer>,
    ) -> Option<Self> {
        let low_power = mode.low_power;
        unsafe {
            let software_nv12=name=="libx264_nv12";
            let backend = match name {
                "h264_vaapi" => "h264_vaapi",
                "h264_nvenc" => "h264_nvenc",
                "av1_vaapi" => "av1_vaapi",
                "av1_nvenc" => "av1_nvenc",
                _ => "libx264",
            };
            let name = CString::new(backend).ok()?;
            let codec = avcodec_find_encoder_by_name(name.as_ptr());
            if codec.is_null() {
                return None;
            }
            let mut encoder = Self {
                desktop601: false,
                color_range: None,
                auxiliary:None,
                preparation:None,
                low_power,
                nv12:backend.ends_with("_vaapi") || software_nv12,
                render_node:render_node.map(std::path::Path::to_path_buf),
                gpu: None,
                mode: None,
                context: avcodec_alloc_context3(codec),
                frame: av_frame_alloc(),
                packet: av_packet_alloc(),
                yuv: yuv_context_new(1, 0),
                width,
                height,
                stride: [
                    width.div_ceil(if backend.starts_with("av1_") { 64 } else { 32 })
                        * if backend.starts_with("av1_") { 64 } else { 32 },
                    (width.div_ceil(if backend.starts_with("av1_") { 64 } else { 32 })
                        * if backend.starts_with("av1_") { 64 } else { 32 })
                        / 2,
                    (width.div_ceil(if backend.starts_with("av1_") { 64 } else { 32 })
                        * if backend.starts_with("av1_") { 64 } else { 32 })
                        / 2,
                ],
                planes: std::array::from_fn(|_| std::array::from_fn(|_| Vec::new())),
                padded: Vec::new(),
                sequence: 0,
                hardware_frame: ptr::null_mut(),
                hardware_frames: ptr::null_mut(),
                device: ptr::null_mut(),
                backend,
                refresh_rate,
                timings: [Duration::ZERO; 3],
                timing_frames: 0,
                timing_started: Instant::now(),
                dma:false,
            };
            if encoder.context.is_null()
                || encoder.frame.is_null()
                || encoder.packet.is_null()
                || encoder.yuv.is_null()
            {
                return None;
            }
            // AVC444 packing touches complete 16-line blocks. Pad the buffers
            // and coded image, while surface metadata clips to the desktop.
            let coded_width = width.div_ceil(if backend.starts_with("av1_") { 64 } else { 32 })
                * if backend.starts_with("av1_") { 64 } else { 32 };
            let coded_height = height.div_ceil(16) * 16;
            for planes in &mut encoder.planes {
                for (index, plane) in planes.iter_mut().enumerate() {
                    plane.resize((encoder.stride[index] * (coded_height + 32)) as usize, 0);
                }
            }
            let context = &mut *encoder.context;
            context.width = coded_width as i32;
            context.height = coded_height as i32;
            context.pix_fmt = if backend.ends_with("_vaapi") {
                AV_PIX_FMT_VAAPI
            } else if software_nv12 {
                AV_PIX_FMT_NV12
            } else {
                AV_PIX_FMT_YUV420P
            } as i32;
            context.time_base = [1, (refresh_rate.clamp(24.0, 1000.0) * 2.0).round() as i32]; // AVC444 emits two coded pictures per desktop image.
            context.bit_rate = i64::from((width * height * 6).clamp(4_000_000, 80_000_000));
            // RDP delivers every predictive picture reliably. One-second
            // coded GOPs produced large full-image bursts every two seconds
            // in split AVC444, stalling a WAN after congestion recovery.
            // Keep periodic H.264 refresh bounded but much less frequent;
            // new/changed surfaces and recovery still create a fresh context
            // with an immediate first keyframe. Quantization stays unchanged.
            context.gop_size = context.time_base[1] * if backend.starts_with("av1_") { 1 } else { 30 };
            if backend.starts_with("av1_") {
                context.global_quality = std::env::var("FNRDP_AV1_QINDEX")
                    .ok()
                    .and_then(|v| v.parse::<i32>().ok())
                    .unwrap_or(80)
                    .clamp(20, 180);
            }

            context.max_b_frames = 0;
            context.thread_count = 2;
            let options: &[(&CStr, &CStr)] = match backend {
                "av1_vaapi" => &[
                    (c"async_depth", c"1"),
                    (c"rc_mode", c"CQP"),
                    (c"profile", c"main"),
                ],
                "h264_vaapi" => &[
                    (c"async_depth", c"1"),
                    // RDP owns presentation timing; do not introduce a
                    // second HRD buffering/picture-timing clock in the stream.
                    (c"sei", c"identifier+recovery_point"),
                    (c"rc_mode", c"CQP"),
                    (c"qp", c"22"),
                    (c"profile", c"constrained_baseline"),
                    (c"refs", c"2"), // Keep the matching luma/auxiliary reference pictures.
                ],
                "h264_nvenc" | "av1_nvenc" => &[
                    (c"preset", c"p1"),
                    (c"tune", c"ull"),
                    (c"zerolatency", c"1"),
                    (c"delay", c"0"),
                    (c"rc", c"constqp"),
                    (c"qp", c"22"),
                    (c"rc-lookahead", c"0"),
                    (c"refs", c"2"),
                ],
                _ => &[
                    (c"preset", c"ultrafast"),
                    (c"tune", c"zerolatency"),
                    (c"crf", c"22"),
                    (c"refs", c"2"), // AVC444 alternates luma and auxiliary pictures.
                ],
            };
            for &(name, value) in options {
                if av_opt_set(encoder.context.cast(), name.as_ptr(), value.as_ptr(), 1) < 0 {
                    return None;
                }
            }
            if backend == "libx264" && std::env::var("FNRDP_HOST_SOFTWARE_H264_CABAC").as_deref() != Ok("0")
                && av_opt_set(encoder.context.cast(), c"coder".as_ptr(), c"ac".as_ptr(), 1) < 0 { return None; }
            if software_nv12 && (av_opt_set(encoder.context.cast(),c"crf".as_ptr(),c"-1".as_ptr(),1)<0 || av_opt_set(encoder.context.cast(),c"qp".as_ptr(),c"22".as_ptr(),1)<0) {return None;}
            if backend=="h264_vaapi" && std::env::var("FNRDP_HOST_SINGLE_REFERENCE").as_deref()==Ok("1") && av_opt_set(encoder.context.cast(),c"refs".as_ptr(),c"1".as_ptr(),1)<0 {return None;}
            if backend=="h264_vaapi" && (mode.bounded || std::env::var("FNRDP_HOST_H264_HIGH").as_deref()==Ok("1")) && av_opt_set(encoder.context.cast(),c"profile".as_ptr(),c"high".as_ptr(),1)<0 {return None;}
            if mode.bounded && matches!(backend, "h264_vaapi" | "h264_nvenc") {
                // Both AVC444 coded pictures share one desktop frame budget.
                // Independent histories each emit half the nominal coded rate.
                // Keep busy scenes from producing multi-round-trip CQP bursts.
                let rate = refresh_rate.clamp(24.0, 1000.0);
                let target = (f64::from(width) * f64::from(height) * rate * 0.48)
                    .clamp(8_000_000.0, 240_000_000.0) as u64;
                let maximum = target * 3 / 2;
                let picture_rate = context.time_base[1] as u64;
                context.bit_rate = target as i64;
                let mut options = vec![
                    (c"maxrate", maximum.to_string()),
                    (c"bufsize", (maximum * 2 / picture_rate).to_string()),
                    (c"qmin", "18".to_owned()),
                    (c"qmax", "40".to_owned()),
                ];
                if backend == "h264_vaapi" {
                    options.push((c"rc_mode", "VBR".to_owned()));
                    options.push((c"max_frame_size", (maximum / picture_rate / 8).to_string()));
                } else {
                    options.push((c"rc", "vbr".to_owned()));
                    options.push((c"cq", "22".to_owned()));
                }
                for (name, value) in options {
                    let value = CString::new(value).ok()?;
                    if av_opt_set(encoder.context.cast(), name.as_ptr(), value.as_ptr(), 1) < 0 { return None; }
                }
                eprintln!("H.264 bounded VBR: nominal {target} bit/s, coded picture budget {} bytes", maximum / picture_rate / 8);
            }
            if low_power && av_opt_set(encoder.context.cast(), c"low_power".as_ptr(), c"1".as_ptr(), 1) < 0 {
                return None;
            }
            if backend.ends_with("_vaapi") {
                // Probe render nodes with the public FFmpeg API. No device is
                // opened until a session actually needs an encoder.
                if let Some(device)=shared_device {
                    encoder.device=av_buffer_ref(device);
                    if encoder.device.is_null(){return None;}
                } else {
                    let node = CString::new(render_node?.to_string_lossy().as_bytes()).ok()?;
                    if av_hwdevice_ctx_create(
                    &mut encoder.device,
                    AV_HWDEVICE_TYPE_VAAPI as i32,
                    node.as_ptr(),
                    ptr::null_mut(),
                    0,
                ) < 0
                {
                    return None;
                }
                }
                // Ask the driver for its fastest supported quality preset. The
                // constant QP remains unchanged; never assume vendor-specific
                // preset ranges or sacrifice decoding/color compatibility.
                let dev = &*(*encoder.device).data.cast::<HostAvDevice>();
                let va = (*dev.hwctx.cast::<HostVaDevice>()).display;
                let mut attribute = HostVaAttribute {
                    r#type: 21,
                    value: 0,
                };
                let entry = if low_power { 8 } else { 6 };
                if vaGetConfigAttributes(va, 13, entry, &mut attribute, 1) == 0
                    && (1..=16).contains(&attribute.value)
                {
                    let quality = CString::new(attribute.value.to_string()).ok()?;
                    if av_opt_set(
                        encoder.context.cast(),
                        c"quality".as_ptr(),
                        quality.as_ptr(),
                        1,
                    ) >= 0
                    {
                        eprintln!("VA-API interactive encoding preset: {}", attribute.value);
                    }
                }
                encoder.hardware_frames = av_hwframe_ctx_alloc(encoder.device);

                if encoder.hardware_frames.is_null() {
                    return None;
                }
                let frames = &mut *(*encoder.hardware_frames).data.cast::<HostAvFrames>();
                frames.format = AV_PIX_FMT_VAAPI as i32;
                frames.sw_format = AV_PIX_FMT_NV12 as i32;
                frames.width = coded_width as i32;
                frames.height = coded_height as i32;
                frames.initial_pool_size = 8;
                if av_hwframe_ctx_init(encoder.hardware_frames) < 0 {
                    return None;
                }
                context.hw_frames_ctx = av_buffer_ref(encoder.hardware_frames).cast();
                encoder.hardware_frame = av_frame_alloc();
                if context.hw_frames_ctx.is_null() || encoder.hardware_frame.is_null() {
                    return None;
                }
            }
            if avcodec_open2(encoder.context, codec, ptr::null_mut()) < 0
                || yuv_context_reset(encoder.yuv, coded_width, coded_height) == 0
            {
                return None;
            }
            if low_power {
                eprintln!("VA-API dedicated low-power encoding engine initialized");
            }
            let frame = &mut *encoder.frame;
            frame.width = coded_width as i32;
            frame.height = coded_height as i32;
            frame.format = if encoder.nv12 {
                AV_PIX_FMT_NV12
            } else {
                AV_PIX_FMT_YUV420P
            } as i32;
            if av_frame_get_buffer(encoder.frame, 32) < 0 {
                return None;
            }
            eprintln!(
                "Video encoder: system FFmpeg/{backend}, zero B frames, bounded capture queue"
            );
            if backend.ends_with("_vaapi")
                && shared_device.is_none()
                && std::env::var("FNRDP_HOST_GPU_CONVERSION").as_deref() != Ok("0")
            {
                if let Some(node) = render_node {
                    if let Some(mut gpu) =
                        super::gpu::Converter::new(encoder.device, node, width, height, coded_width)
                    {
                        let pixels = vec![0; (width * height * 4) as usize];
                        if gpu.upload(&pixels) {
                            if let Some(mut frame) = gpu.convert(encoder.hardware_frames, 0) {
                                av_frame_free(&mut frame);
                                eprintln!(
                                    "GPU color conversion: EGL/VA-API shared NV12 surfaces, one RGB upload"
                                );
                                encoder.gpu = Some(gpu);
                            }
                        }
                    }
                }
            }
            Some(encoder)
        }
    }
    pub fn encode(
        &mut self,
        pixels: &[u8],
        mode: Mode,
        region: &HostRectangle,
    ) -> Option<[Vec<u8>; 2]> {
        let output = self.encode_once(pixels, mode);
        if output.is_some() || self.backend == "libx264" || mode == Mode::Av1 {
            return output;
        }
        eprintln!("H.264 hardware encoder failed; replacing it with a fresh software encoder");
        let desktop601 = self.desktop601;
        *self = Self::with_backend(self.width, self.height, "libx264", self.refresh_rate)?;
        if desktop601 { self.desktop601()?; }
        let _ = region;
        // The caller must reset its surface/codec history before changing the
        // wire codec. Never retry AVC444 or a native stream on the CPU here.
        if mode != Mode::Avc420 { return None; }
        self.encode_once(pixels, mode)
    }
    fn encode_once(&mut self, pixels: &[u8], mode: Mode) -> Option<[Vec<u8>; 2]> {
        if !self.ensure_histories(mode){return None;}
        self.mode = Some(mode);
        if self.gpu.is_some()
            && matches!(
                mode,
                Mode::Avc444v2 | Mode::Avc420 | Mode::Av1 | Mode::NativeH264 | Mode::NativeH264Split
            )
        {
            return self.encode_gpu(pixels, mode);
        }
        let conversion_started = Instant::now();
        unsafe {
            if pixels.len() != (self.width * self.height * 4) as usize {
                return None;
            }
            let coded_width = self.width.div_ceil(if self.backend.starts_with("av1_") {
                64
            } else {
                32
            }) * if self.backend.starts_with("av1_") {
                64
            } else {
                32
            };
            let coded_height = self.height.div_ceil(16) * 16;
            // AVC444v2 packs auxiliary chroma relative to the coded width.
            // Using the visible width corrupts colors after fractional-DPI
            // resizing. Extend edge pixels before conversion, then clip only
            // the transmitted surface metadata to the visible desktop.
            let pixels = if coded_width != self.width || coded_height != self.height {
                self.padded
                    .resize((coded_width * coded_height * 4) as usize, 0);
                for y in 0..coded_height {
                    let from = (y.min(self.height - 1) * self.width * 4) as usize;
                    let to = (y * coded_width * 4) as usize;
                    self.padded[to..to + self.width as usize * 4]
                        .copy_from_slice(&pixels[from..from + self.width as usize * 4]);
                    for x in self.width..coded_width {
                        let edge = from + (self.width as usize - 1) * 4;
                        let at = to + x as usize * 4;
                        self.padded[at..at + 4].copy_from_slice(&pixels[edge..edge + 4]);
                    }
                }
                self.padded.as_slice()
            } else {
                pixels
            };
            let region = &HostRectangle {
                left: 0,
                top: 0,
                right: coded_width as u16,
                bottom: coded_height as u16,
            };
            let mut luma = self.planes[0].each_mut().map(|p| p.as_mut_ptr());
            let mut chroma = self.planes[1].each_mut().map(|p| p.as_mut_ptr());
            let converted = if mode == Mode::Avc420 && self.desktop601 {
                super::mac::convert420(pixels, coded_width as usize, coded_height as usize, self.stride, &mut self.planes[0]);
                1
            } else if mode == Mode::Avc420 {
                yuv420_context_encode(
                    self.yuv,
                    pixels.as_ptr(),
                    coded_width * 4,
                    PIXEL_FORMAT_BGRX32,
                    self.stride.as_ptr(),
                    luma.as_mut_ptr(),
                    region,
                    1,
                )
            } else {
                yuv444_context_encode(
                    self.yuv,
                    if matches!(mode, Mode::Avc444v2 | Mode::Av1 | Mode::NativeH264 | Mode::NativeH264Split) {
                        2
                    } else {
                        1
                    },
                    pixels.as_ptr(),
                    coded_width * 4,
                    PIXEL_FORMAT_BGRX32,
                    self.stride.as_ptr(),
                    luma.as_mut_ptr(),
                    chroma.as_mut_ptr(),
                    region,
                    1,
                )
            };
            if converted == 0 {
                return None;
            }
            self.timings[0] += conversion_started.elapsed();
            let mut output = [Vec::new(), Vec::new()];
            for (index, bytes) in
                output
                    .iter_mut()
                    .enumerate()
                    .take(if mode == Mode::Avc420 { 1 } else { 2 })
            {
                let upload_started = Instant::now();
                if av_frame_make_writable(self.frame) < 0 {
                    return None;
                }
                let frame = &mut *self.frame;
                for plane in 0..if self.nv12 {
                    1
                } else {
                    3
                } {
                    let rows = frame.height as usize / if plane == 0 { 1 } else { 2 };
                    let columns = frame.width as usize / if plane == 0 { 1 } else { 2 };
                    for row in 0..rows {
                        ptr::copy_nonoverlapping(
                            self.planes[index][plane]
                                .as_ptr()
                                .add(row * self.stride[plane] as usize),
                            frame.data[plane].add(row * frame.linesize[plane] as usize),
                            columns,
                        );
                    }
                }
                if self.nv12 {
                    // AVC444's two protocol-packed YUV420 pictures use the same
                    // hardware encoder. Upload each as NV12 without changing
                    // the packing or interpreting it as native YUV444.
                    for row in 0..frame.height as usize / 2 {
                        for column in 0..frame.width as usize / 2 {
                            let source = row * self.stride[1] as usize + column;
                            let destination =
                                frame.data[1].add(row * frame.linesize[1] as usize + column * 2);
                            *destination = self.planes[index][1][source];
                            *destination.add(1) = self.planes[index][2][source];
                        }
                    }
                }
                frame.pts = self.sequence;
                self.sequence += 1;
                let submitted = if self.hardware_frame.is_null() {
                    self.frame
                } else {
                    av_frame_unref(self.hardware_frame);
                    if av_hwframe_get_buffer(self.hardware_frames, self.hardware_frame, 0) < 0
                        || av_hwframe_transfer_data(self.hardware_frame, self.frame, 0) < 0
                    {
                        return None;
                    }
                    (*self.hardware_frame).pts = frame.pts;
                    self.hardware_frame
                };
                self.timings[1] += upload_started.elapsed();
                let encode_started = Instant::now();
                *bytes = if index==1 && mode==Mode::NativeH264Split {
                    let aux=self.auxiliary.as_ref()?;
                    if !aux.submit(submitted) { return None; }
                    aux.receive()?
                } else { self.picture(submitted)? };
                self.timings[2] += encode_started.elapsed();
            }
            self.timing_frames += 1;
            if self.timing_started.elapsed() >= Duration::from_secs(5) {
                let times = self
                    .timings
                    .map(|t| t.as_secs_f64() * 1000.0 / f64::from(self.timing_frames));
                eprintln!(
                    "Encoder stages/frame: conversion {:.2} ms, upload {:.2} ms, codec {:.2} ms ({})",
                    times[0], times[1], times[2], self.backend
                );
                self.timings = [Duration::ZERO; 3];
                self.timing_frames = 0;
                self.timing_started = Instant::now();
            }
            Some(output)
        }
    }
}
impl Encoder {
    pub fn gpu_conversion(&self) -> bool {
        (self.gpu.is_some() || self.preparation.is_some()) && self.mode != Some(Mode::Avc444)
    }
    fn encode_gpu(&mut self, pixels: &[u8], mode: Mode) -> Option<[Vec<u8>; 2]> {
        self.dma=false;
        unsafe {
            let started = Instant::now();
            let gpu = self.gpu.as_mut()?;
            if !gpu.upload(pixels) {
                return None;
            }
            self.timings[1] += started.elapsed();
        }
        self.encode_gpu_ready(mode)
    }
    pub fn encode_capture(&mut self,capture:&crate::host::desktop::dmabuf::Frame,mode:Mode)->Option<[Vec<u8>;2]>{
        if !self.ensure_histories(mode){return None;}
        self.mode=Some(mode);
        let source=capture.source.as_ref().and_then(std::sync::Weak::upgrade);
        if self.preparation.as_ref().is_some_and(|worker|!source.as_ref().is_some_and(|source|worker.uses_source(source))) {
            self.preparation.take();
            self.gpu=self.render_node.as_ref().and_then(|node|unsafe{super::gpu::Converter::new(self.device,node,self.width,self.height,(*self.context).width as u32)});
        }
        if self.preparation.is_none() && mode.native() && std::env::var("FNRDP_HOST_OVERLAP").as_deref()==Ok("1")
            && let Some(source)=source
            && let Some(gpu)=self.gpu.take() {
            self.preparation=super::prepare::Worker::new(gpu,self.hardware_frames,source);
            if self.preparation.is_some(){eprintln!("GPU preparation overlaps encoding with one prepared frame maximum");}
        }
        if self.preparation.is_some() {
            let started=Instant::now();
            let prepared=self.preparation.as_ref()?.receive();
            self.timings[1]+=started.elapsed();
            if let Some(prepared)=prepared {
                self.dma=true;self.timings[0]+=prepared.conversion;
                return self.encode_converted(prepared.pictures,mode);
            }
            eprintln!("GPU preparation stopped; retaining CPU conversion and hardware/software encoder fallbacks");
            self.preparation.take();
        }
        let started=Instant::now();
        if self.gpu.as_mut().is_some_and(|gpu|unsafe{gpu.import_capture(&capture.image)}) {
            if !self.dma {eprintln!("DMA-BUF capture imported directly into GPU color conversion");}
            self.dma=true;
            self.timings[1]+=started.elapsed();
            if let Some(encoded)=self.encode_gpu_ready(mode){return Some(encoded);}
        }
        let region=HostRectangle{left:0,top:0,right:self.width as u16,bottom:self.height as u16};
        self.encode(capture.pixels(),mode,&region)
    }
    fn encode_gpu_ready(&mut self,mode:Mode)->Option<[Vec<u8>;2]>{
        if mode==Mode::NativeH264Split { return self.encode_gpu_overlapped(); }
        unsafe {
            let gpu=self.gpu.as_mut()?;
            let mut output = [Vec::new(), Vec::new()];
            let started = Instant::now();
            let converted = gpu.convert_images(self.hardware_frames, if mode == Mode::Avc420 { 1 } else { 2 })?;
            self.timings[0] += started.elapsed();
            for (index, bytes) in
                output
                    .iter_mut()
                    .enumerate()
                    .take(if mode == Mode::Avc420 { 1 } else { 2 })
            {
                let frame = converted.frames()[index];
                (*frame).pts = self.sequence;
                self.sequence += 1;
                let started = Instant::now();
                let (context,packet)=(self.context,self.packet);
                let submitted = avcodec_send_frame(context, frame);
                if submitted < 0 || avcodec_receive_packet(context, packet) < 0 {
                    return None;
                }
                let coded = &*packet;
                if coded.size <= 0 || coded.data.is_null() {
                    return None;
                }
                bytes.extend_from_slice(std::slice::from_raw_parts(
                    coded.data,
                    coded.size as usize,
                ));
                av_packet_unref(packet);
                self.timings[2] += started.elapsed();
            }
            self.timing_frames += 1;
            if self.timing_started.elapsed() >= Duration::from_secs(5) {
                let t = self
                    .timings
                    .map(|t| t.as_secs_f64() * 1000.0 / f64::from(self.timing_frames));
                eprintln!(
                    "GPU encoder stages/frame: conversion {:.2} ms, RGB upload {:.2} ms, codec {:.2} ms ({}); cached VA surfaces={}",
                    t[0], t[1], t[2], self.backend,
                    self.gpu.as_ref().map_or(0, |gpu| gpu.cached_surfaces())
                );
                self.timings = [Duration::ZERO; 3];
                self.timing_frames = 0;
                self.timing_started = Instant::now();
            }
            Some(output)
        }
    }
    unsafe fn picture(&mut self, frame:*const HostAvFrame)->Option<Vec<u8>> {
        unsafe {
            if avcodec_send_frame(self.context,frame)<0 || avcodec_receive_packet(self.context,self.packet)<0 { return None; }
            let coded=&*self.packet;
            let bytes=if coded.size>0 && !coded.data.is_null() {
                Some(std::slice::from_raw_parts(coded.data,coded.size as usize).to_vec())
            } else { None };
            av_packet_unref(self.packet);
            bytes
        }
    }
    unsafe fn imported_picture(&mut self, frame:*const HostAvFrame)->Option<Vec<u8>> {
        unsafe {
            let drm=Picture(av_frame_alloc());
            let mapped=Picture(av_frame_alloc());
            if drm.0.is_null() || mapped.0.is_null() {return None;}
            (*drm.0).format=AV_PIX_FMT_DRM_PRIME as i32;
            if av_hwframe_map(drm.0,frame,9)<0 {return None;}
            (*mapped.0).format=AV_PIX_FMT_VAAPI as i32;
            (*mapped.0).hw_frames_ctx=av_buffer_ref(self.hardware_frames).cast();
            if (*mapped.0).hw_frames_ctx.is_null() || av_hwframe_map(mapped.0,drm.0,9)<0 {return None;}
            (*mapped.0).pts=(*frame).pts;
            self.picture(mapped.0)
        }
    }
    unsafe fn downloaded_picture(&mut self,frame:*const HostAvFrame)->Option<Vec<u8>> {
        unsafe {
            if av_frame_make_writable(self.frame)<0 || av_hwframe_transfer_data(self.frame,frame,0)<0 {return None;}
            (*self.frame).pts=(*frame).pts;self.picture(self.frame)
        }
    }
    fn encode_gpu_overlapped(&mut self)->Option<[Vec<u8>;2]> {
        let started=Instant::now();
        let converted=unsafe{self.gpu.as_mut()?.convert_images(self.hardware_frames,2)?};
        self.timings[0]+=started.elapsed();
        self.encode_converted(converted,Mode::NativeH264Split)
    }
    fn encode_converted(&mut self,converted:super::gpu::ConvertedFrames,mode:Mode)->Option<[Vec<u8>;2]> {
        unsafe {
            let total=Instant::now();
            let main_frame=converted.frames()[0];
            let color_frame=converted.frames()[1];
            (*main_frame).pts=self.sequence;
            (*color_frame).pts=self.sequence+1;
            self.sequence+=2;
            let split=mode==Mode::NativeH264Split;
            if split && !self.auxiliary.as_ref()?.submit(color_frame) { return None; }
            // Submit both independent contexts without waiting for the first
            // packet. Conversion is batched so it needs only one GL fence.
            let main=self.picture(main_frame);
            // Always drain the auxiliary result, including conversion failures,
            // so a subsequent fallback cannot consume a stale response.
            let color=if split {self.auxiliary.as_ref()?.receive()}else{self.picture(color_frame)};
            self.timings[2]+=total.elapsed();
            self.timing_frames+=1;
            if self.timing_started.elapsed()>=Duration::from_secs(5) {
                let t=self.timings.map(|v|v.as_secs_f64()*1000.0/f64::from(self.timing_frames));
                eprintln!("GPU pipeline stages/frame: conversion {:.2} ms, transfer/wait {:.2} ms, codec {:.2} ms ({})",t[0],t[1],t[2],self.backend);
                self.timings=[Duration::ZERO;3]; self.timing_frames=0;self.timing_started=Instant::now();
            }
            Some([main?,color?])
        }
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            self.preparation.take();
            self.auxiliary.take();
            self.gpu.take();
            avcodec_free_context(&mut self.context);
            av_frame_free(&mut self.frame);
            av_frame_free(&mut self.hardware_frame);
            av_buffer_unref(&mut self.hardware_frames);
            av_buffer_unref(&mut self.device);
            av_packet_free(&mut self.packet);
            if !self.yuv.is_null() {
                yuv_context_free(self.yuv);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_hardware_does_not_retry_avc444_on_the_cpu() {
        let (w, h) = (64, 64);
        let mut encoder = Encoder::with_backend(w, h, "libx264", 60.0).unwrap();
        // Inject a failed hardware submission without requiring a GPU. The
        // invalid input is rejected before it can reach the codec context.
        encoder.backend = "h264_vaapi";
        let region = HostRectangle { left: 0, top: 0, right: w as u16, bottom: h as u16 };
        assert!(encoder.encode(&[], Mode::Avc444v2, &region).is_none());
        assert_eq!(encoder.backend(), "libx264");
        assert!(!encoder.hardware());
        assert!(!encoder.fully_accelerated());
        assert!(encoder.encode_video(&vec![160; (w*h*4) as usize], Mode::NativeH264Split, &region).is_none());
        let mode = Mode::Avc444v2.for_encoder(encoder.fully_accelerated());
        let streams = encoder.encode(&vec![160; (w*h*4) as usize], mode, &region).unwrap();
        assert!(!streams[0].is_empty());
        assert!(streams[1].is_empty(), "CPU output must have no AVC444 auxiliary picture");
        use std::io::Write;
        let mut probe = std::process::Command::new("ffprobe")
            .args(["-v", "error", "-f", "h264", "-show_entries", "stream=pix_fmt",
                "-of", "csv=p=0", "-i", "pipe:0"])
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped())
            .spawn().unwrap();
        probe.stdin.take().unwrap().write_all(&streams[0]).unwrap();
        let result = probe.wait_with_output().unwrap();
        assert!(result.status.success());
        assert!(String::from_utf8(result.stdout).unwrap().contains("420"));
    }
    #[test]
    fn mac_avc420_hardware_failure_preserves_software_colors_and_metadata() {
        use std::io::Write;
        let (w, h) = (64u32, 64u32);
        let mut encoder = Encoder::with_backend(w, h, "libx264", 60.0).unwrap();
        encoder.desktop601().unwrap();
        encoder.backend = "h264_vaapi";
        let region = HostRectangle { left: 0, top: 0, right: w as u16, bottom: h as u16 };
        assert!(encoder.encode_video(&[], Mode::Avc420, &region).is_none());
        assert_eq!(encoder.backend(), "libx264");
        assert!(encoder.desktop601);
        let pixels = vec![128; (w * h * 4) as usize];
        let streams = encoder.encode_video(&pixels, Mode::Avc420, &region).unwrap();
        assert!(encoder.planes[0][0].iter().take((w * h) as usize).all(|&v| v == 128));
        let mut probe = std::process::Command::new("ffprobe")
            .args(["-v", "error", "-f", "h264", "-i", "pipe:0", "-show_entries", "stream=pix_fmt,color_range,color_space,color_transfer,color_primaries"])
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        probe.stdin.take().unwrap().write_all(&streams[0]).unwrap();
        let result = probe.wait_with_output().unwrap();
        assert!(result.status.success());
        let metadata = String::from_utf8(result.stdout).unwrap();
        for expected in ["420p", "color_range=pc", "color_space=smpte170m", "color_transfer=iec61966-2-1", "color_primaries=bt709"] {
            assert!(metadata.contains(expected), "{metadata}");
        }
    }
    #[test]
    fn unsupported_bitrate_controls_retry_the_same_hardware_before_software_fallback() {
        let mut attempted = Vec::new();
        let encoder = rate_control(true, |bounded| {
            attempted.push(bounded);
            (!bounded).then_some("same GPU")
        });
        assert_eq!(encoder, Some("same GPU"));
        assert_eq!(attempted, [true, false]);
        attempted.clear();
        assert_eq!(rate_control(true, |bounded| { attempted.push(bounded); Some(7) }), Some(7));
        assert_eq!(attempted, [true]);
        attempted.clear();
        assert_eq!(rate_control(false, |bounded| { attempted.push(bounded); Some(7) }), Some(7));
        assert_eq!(attempted, [false]);
    }
    unsafe extern "C" {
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
    #[test]
    #[ignore = "requires VA-API/EGL; validates exclusive EGL context migration and shared immutable frame storage"]
    fn hardware_gpu_preparation_context_moves_to_its_own_thread() {
        let mut encoder=Encoder::with_backend(128,128,"h264_vaapi",60.0).unwrap();
        let converter=encoder.gpu.take().unwrap().detach().unwrap();
        let pool=unsafe{SharedDevice::copy(encoder.hardware_frames)};
        std::thread::spawn(move||unsafe {
            let mut converter=converter.attach().expect("Detached EGL context must attach on its new owner");
            assert!(converter.upload(&[0u8,0,255,255].repeat(128*128)));
            let pictures=converter.convert_images(pool.pointer(),2).unwrap();
            for (part,expected) in [53u8,99].into_iter().enumerate() {
                let frame=Picture(av_frame_alloc());assert!(!frame.0.is_null());
                (*frame.0).format=AV_PIX_FMT_NV12 as i32;
                assert!(av_hwframe_transfer_data(frame.0,pictures.frames()[part],0)>=0);
                assert!(!(*frame.0).data[0].is_null());
                assert!((*(*frame.0).data[0]).abs_diff(expected)<=1);
            }
        }).join().unwrap();
    }
    #[test]
    #[ignore = "requires hardware AV1 encode/decode; compares both monitors with identical CPU/GPU decoder packets"]
    fn hardware_av1_cpu_gpu_decode_comparison() {
        hardware_decode_comparison(crate::native_graphics::Codec::Av1);
    }
    #[test]
    #[ignore = "requires VA-API; measures the full-color media-engine floor without capture or conversion"]
    fn hardware_h264_media_throughput() {
        let mut encoder=Encoder::new(2560,1440,60.0).unwrap();
        assert_eq!(encoder.backend(),"h264_vaapi");
        assert!(encoder.ensure_histories(Mode::NativeH264Split));
        let mut pixels=(0..2560u32*1440).flat_map(|i|[(i%251) as u8,(i/2560%241) as u8,128,255]).collect::<Vec<_>>();
        if let Ok(path)=std::env::var("FNRDP_BENCH_DESKTOP") {
            let image=crate::rdp::Image::decode(&std::fs::read(path).unwrap(),1);
            assert_eq!((image.width,image.height),(2560,1440));
            pixels=image.pixels;
        }
        let mut pictures=Vec::new();
        for _ in 0..2 { unsafe {
            let gpu=encoder.gpu.as_mut().unwrap();
            assert!(gpu.upload(&pixels));
            pictures.push(gpu.convert_images(encoder.hardware_frames,2).unwrap());
            for row in pixels.chunks_exact_mut(2560*4) {row.rotate_left(23*4);}
        }}
        let mut elapsed=Duration::ZERO;
        let mut conversion=Duration::ZERO;
        for n in 0..125 {
            let convert=std::env::var("FNRDP_BENCH_CONVERT").as_deref()==Ok("1");
            let changed=if convert {unsafe{
                for row in pixels.chunks_exact_mut(2560*4) {row.rotate_left(7*4);}
                let started=Instant::now();
                let gpu=encoder.gpu.as_mut().unwrap();assert!(gpu.upload(&pixels));
                let converted=gpu.convert_images(encoder.hardware_frames,2).unwrap();
                if n>=5 {conversion+=started.elapsed();}Some(converted)
            }} else {None};
            let started=Instant::now();
            unsafe {
                let converted=changed.as_ref().unwrap_or(&pictures[n as usize%pictures.len()]);
                let main=converted.frames()[0]; let color=converted.frames()[1];
                (*main).pts=n*2;(*color).pts=n*2+1;
                assert!(encoder.auxiliary.as_ref().unwrap().submit(color));
                assert!(encoder.picture(main).is_some());
                assert!(encoder.auxiliary.as_ref().unwrap().receive().is_some());
            }
            if n>=5 {elapsed+=started.elapsed();}
        }
        eprintln!("MEDIA_THROUGHPUT full_color_1440p_fps={:.2} milliseconds_per_frame={:.2}",120.0/elapsed.as_secs_f64(),elapsed.as_secs_f64()*1000.0/120.0);
        if conversion!=Duration::ZERO {eprintln!("CONVERSION_THROUGHPUT milliseconds_per_frame={:.2} combined_fps={:.2}",conversion.as_secs_f64()*1000.0/120.0,120.0/(elapsed+conversion).as_secs_f64());}
    }
    #[test]
    #[ignore = "requires hardware H.264 encode/decode; checks native full-color GPU reconstruction on both outputs"]
    fn hardware_h264_cpu_gpu_decode_comparison() {
        hardware_decode_comparison(crate::native_graphics::Codec::H264);
    }
    #[test]
    #[ignore = "requires hardware H.264 encode/decode; validates independent brightness/color histories on both outputs"]
    fn hardware_independent_h264_cpu_gpu_decode_comparison() {
        hardware_decode_comparison(crate::native_graphics::Codec::H264Split);
    }
    #[test]
    fn independent_h264_histories_preserve_moving_desktop_colors_in_cpu_fallback() {
        use crate::native_graphics::{Codec,decoder::{Decoder,Preference}};
        let mut image=crate::rdp::Image::decode(include_bytes!("../../../tests/fixtures/graphics-1350x900.png"),1);
        let (w,h)=(image.width as u32,image.height as u32);
        let mut encoder=Encoder::with_backend(w,h,"libx264",60.0).unwrap();
        let mut decoder=Decoder::with_codec(w,h,Preference::Cpu,Codec::H264Split).unwrap();
        let region=HostRectangle{left:0,top:0,right:w as u16,bottom:h as u16};
        for _ in 0..12 {
            for row in image.pixels.chunks_exact_mut(w as usize*4){row.rotate_left(23*4);}
            let streams=encoder.encode(&image.pixels,Mode::NativeH264Split,&region).unwrap();
            let decoded=decoder.decode(&streams).unwrap();
            let bad=image.pixels.chunks_exact(4).zip(decoded.chunks_exact(4)).filter(|(a,b)|(0..3).any(|c|a[c].abs_diff(b[c])>40)).count();
            assert!(bad<(w*h) as usize/100,"Independent codec lost desktop color fidelity");
        }
    }
    #[test]
    fn long_h264_history_preserves_colors_without_recurring_short_keyframe_bursts() {
        use crate::native_graphics::{Codec,decoder::{Decoder,Preference}};
        // Cross the old 120-picture GOP repeatedly, then recreate at a new
        // size to check that a fresh decoder immediately gets keyframes.
        for (w,h) in [(128u32,96u32),(150,98)] {
            let mut encoder=Encoder::with_backend(w,h,"libx264",60.0).unwrap();
            let mut decoder=Decoder::with_codec(w,h,Preference::Cpu,Codec::H264Split).unwrap();
            let region=HostRectangle{left:0,top:0,right:w as u16,bottom:h as u16};
            let mut keyframes=0;
            for frame in 0..300 {
                let mut pixels=[0x20,0x20,0x20,0xff].repeat((w*h) as usize);
                let left=8+frame*2%(w-40);
                for y in 16..48 {for x in left..left+24 {
                    let at=((y*w+x)*4) as usize;
                    pixels[at..at+4].copy_from_slice(&[0x20,0x20,0xe0,0xff]);
                }}
                let streams=encoder.encode(&pixels,Mode::NativeH264Split,&region).unwrap();
                let keys=streams.iter().filter(|s|s.windows(4).any(|n|n[..3]==[0,0,1] && n[3]&31==5)).count();
                if frame==0 {assert_eq!(keys,2,"Both fresh histories require an IDR");}
                keyframes+=keys;
                let decoded=decoder.decode(&streams).unwrap();
                let bad=pixels.chunks_exact(4).zip(decoded.chunks_exact(4))
                    .filter(|(a,b)|(0..3).any(|c|a[c].abs_diff(b[c])>40)).count();
                assert!(bad<(w*h) as usize/100,"Long history left stale colors in frame {frame}");
            }
            assert_eq!(keyframes,2,"Routine two-second keyframe bursts returned");
        }
    }
    fn hardware_decode_comparison(codec: crate::native_graphics::Codec) {
        use crate::native_graphics::decoder::{Preference, Worker};
        let sizes = [(2560u32, 1440u32), (1920, 1080)];
        let mode = Mode::for_codec(codec);
        let mut encoders = sizes.map(|(w, h)| {
            (if mode == Mode::Av1 {
                Encoder::new_av1(w, h, 60.0)
            } else {
                Encoder::new(w, h, 60.0)
            })
            .unwrap()
        });
        let mut images = sizes.map(|(w, h)| {
            (0..w * h)
                .flat_map(|i| {
                    [
                        ((i % w) * 255 / w) as u8,
                        ((i / w) * 255 / h) as u8,
                        128,
                        255,
                    ]
                })
                .collect::<Vec<_>>()
        });
        let mut packets = Vec::new();
        for frame in 0..40 {
            let mut pair = Vec::new();
            for (i, (w, h)) in sizes.iter().copied().enumerate() {
                for row in images[i].chunks_exact_mut(w as usize * 4) {
                    row.rotate_left(23 * 4);
                }
                images[i][0] = frame;
                let region = HostRectangle {
                    left: 0,
                    top: 0,
                    right: w as u16,
                    bottom: h as u16,
                };
                pair.push(encoders[i].encode(&images[i], mode, &region).unwrap());
            }
            packets.push(pair);
        }
        drop(encoders);
        let mut reference = Vec::new();
        let mut held_reference=Vec::new();
        for preference in [Preference::Cpu, Preference::Gpu] {
            let workers = sizes.map(|(w, h)| Worker::new_codec(w, h, preference, codec).unwrap());
            let mut samples = Vec::new();
            let ticks = || {
                let s = std::fs::read_to_string("/proc/self/stat").unwrap();
                let fields = s
                    .rsplit_once(')')
                    .unwrap()
                    .1
                    .split_whitespace()
                    .collect::<Vec<_>>();
                fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap()
            };
            let initial_ticks = ticks();
            let mut last = Vec::new();
            let mut held_gpu=Vec::new();
            for (frame, pair) in packets.iter().enumerate() {
                let jobs = pair.clone();
                let started = Instant::now();
                for (worker, parts) in workers.iter().zip(jobs) {
                    assert!(worker.submit(parts));
                }
                let results = workers
                    .iter()
                    .map(|worker| worker.receive().unwrap())
                    .collect::<Vec<_>>();
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                assert!(
                    results
                        .iter()
                        .all(|image| image.hardware == (preference == Preference::Gpu))
                );
                if preference==Preference::Gpu && std::env::var("FNRDP_GPU_PRESENT").as_deref()==Ok("1") {
                    assert!(results.iter().all(|image|image.gpu.is_some()),"Direct presentation must export real GPU images");
                }
                if frame==6 {
                    if preference==Preference::Cpu {held_reference=results.iter().map(|i|i.pixels.clone()).collect::<Vec<_>>();}
                    else {held_gpu=results.iter().filter_map(|i|i.gpu.clone()).collect::<Vec<_>>();}
                }
                if frame >= 6 {
                    samples.push(ms);
                }
                last = results;
            }
            samples.sort_by(f64::total_cmp);
            eprintln!(
                "DECODE_COMPARE backend={} displays=2560x1440+1920x1080 mean_ms={:.3} p50_ms={:.3} p95_ms={:.3} process_cpu_ticks={}",
                last[0].backend,
                samples.iter().sum::<f64>() / samples.len() as f64,
                samples[samples.len() / 2],
                samples[samples.len() * 95 / 100],
                ticks() - initial_ticks
            );
            if let Ok(directory) = std::env::var("FNRDP_DECODE_PHOTOS") {
                let mut pixels = vec![0; 4480 * 1440 * 4];
                for (i, image) in last.iter().enumerate() {
                    let source=image.gpu.as_ref().map_or(image.pixels.as_slice(),|gpu|gpu.pixels());
                    let (w, h) = sizes[i];
                    let x = if i == 0 { 0 } else { 2560 };
                    for y in 0..h as usize {
                        let at = (y * 4480 + x) * 4;
                        let from = y * w as usize * 4;
                        pixels[at..at + w as usize * 4]
                            .copy_from_slice(&source[from..from + w as usize * 4]);
                    }
                }
                for pixel in pixels.chunks_exact_mut(4) {
                    pixel[3] = 255;
                }
                std::fs::write(
                    format!(
                        "{directory}/{}.png",
                        if preference == Preference::Gpu {
                            "gpu"
                        } else {
                            "cpu"
                        }
                    ),
                    crate::rdp::Image::new(4480, 1440, &pixels).encode(1),
                )
                .unwrap();
            }
            if preference == Preference::Cpu {
                reference = last.into_iter().map(|image| image.pixels).collect();
            } else {
                for (cpu, gpu) in reference.iter().zip(last) {
                    let pixels=gpu.gpu.as_ref().map_or(gpu.pixels.as_slice(),|image|image.pixels());
                    assert_eq!(cpu.len(),pixels.len(),"Exported frames must contain complete CPU-readable fallback pixels");
                    let mut maximum = 0;
                    let mut error = 0u64;
                    for (a, b) in cpu.chunks_exact(4).zip(pixels.chunks_exact(4)) {
                        for c in 0..3 {
                            let delta = a[c].abs_diff(b[c]);
                            maximum = maximum.max(delta);
                            error += u64::from(delta);
                        }
                    }
                    let mean = error as f64 / (cpu.len() / 4 * 3) as f64;
                    eprintln!(
                        "DECODE_QUALITY maximum_rgb_difference={maximum} mean_rgb_difference={mean:.6}"
                    );
                    assert!(
                        maximum <= 2 && mean < 0.05,
                        "GPU reconstruction differs from CPU reference"
                    );
                }
                for (cpu,gpu) in held_reference.iter().zip(held_gpu) {
                    let pixels=gpu.pixels();assert_eq!(cpu.len(),pixels.len());
                    assert!(cpu.chunks_exact(4).zip(pixels.chunks_exact(4)).all(|(a,b)|(0..3).all(|c|a[c].abs_diff(b[c])<=2)),"A retained GPU frame changed after newer frames were decoded");
                }
            }
        }
    }
    #[test]
    #[ignore = "requires hardware AV1; compares decoded full-color desktop quality, bytes and processing against H.264"]
    fn hardware_av1_full_color_quality_and_bandwidth() {
        let image = crate::rdp::Image::decode(
            include_bytes!("../../../tests/fixtures/graphics-1350x900.png"),
            1,
        );
        let (w, h) = (image.width as u32, image.height as u32);
        let region = HostRectangle {
            left: 0,
            top: 0,
            right: w as u16,
            bottom: h as u16,
        };
        let mut av1 = Encoder::new_av1(w, h, 60.0).expect("Hardware AV1 required");
        let mut h264 = Encoder::with_backend(w, h, "h264_vaapi", 60.0).unwrap();
        let mut av1_decoder = crate::native_graphics::decoder::Decoder::new(w, h).unwrap();
        let h264_decoder = H264 { context: unsafe { h264_context_new(0) }, invalidated: false, range: None };
        assert_ne!(unsafe { h264_context_reset(h264_decoder.context, w, h) }, 0);
        let mut pixels = image.pixels;
        let mut decoded = vec![0; (w * h * 4) as usize];
        let mut bytes = [0usize; 2];
        let mut elapsed = [Duration::ZERO; 2];
        let mut errors = [0f64; 2];
        let frames = 30;
        for _ in 0..frames {
            for row in pixels.chunks_exact_mut(w as usize * 4) {
                row.rotate_left(7 * 4);
            }
            let start = Instant::now();
            let encoded = h264.encode(&pixels, Mode::Avc444v2, &region).unwrap();
            elapsed[0] += start.elapsed();
            bytes[0] += encoded.iter().map(Vec::len).sum::<usize>();
            assert!(
                unsafe {
                    avc444_decompress(
                        h264_decoder.context,
                        0,
                        &region,
                        1,
                        encoded[0].as_ptr(),
                        encoded[0].len() as u32,
                        &region,
                        1,
                        encoded[1].as_ptr(),
                        encoded[1].len() as u32,
                        decoded.as_mut_ptr(),
                        PIXEL_FORMAT_BGRX32,
                        w * 4,
                        w,
                        h,
                        RDPGFX_CODECID_AVC444v2,
                    )
                } >= 0
            );
            errors[0] += pixels
                .chunks_exact(4)
                .zip(decoded.chunks_exact(4))
                .map(|(a, b)| {
                    (0..3)
                        .map(|i| f64::from(a[i].abs_diff(b[i])).powi(2))
                        .sum::<f64>()
                })
                .sum::<f64>();
            let start = Instant::now();
            let encoded = av1
                .encode(&pixels, Mode::Av1, &region)
                .expect("AV1 must not silently emit H.264");
            elapsed[1] += start.elapsed();
            bytes[1] += encoded.iter().map(Vec::len).sum::<usize>();
            let decoded = av1_decoder
                .decode(&encoded)
                .expect("Every AV1 image must decode immediately");
            errors[1] += pixels
                .chunks_exact(4)
                .zip(decoded.chunks_exact(4))
                .map(|(a, b)| {
                    (0..3)
                        .map(|i| f64::from(a[i].abs_diff(b[i])).powi(2))
                        .sum::<f64>()
                })
                .sum::<f64>();
        }
        for i in 0..2 {
            let mse = errors[i] / f64::from(w * h * 3 * frames);
            let psnr = 10.0 * (255.0 * 255.0 / mse.max(0.00001)).log10();
            eprintln!(
                "CODEC_COMPARE codec={} bytes={} processing_ms={:.3} psnr_rgb={:.3}",
                if i == 0 { "H264" } else { "AV1" },
                bytes[i],
                elapsed[i].as_secs_f64() * 1000.0 / f64::from(frames),
                psnr
            );
            assert!(psnr > 32.0, "Desktop color quality too low");
        }
        assert!(av1.backend().starts_with("av1_"));
    }
    #[test]
    #[ignore = "requires writable EGL/VA-API surfaces; compares GPU packing with the system FreeRDP reference"]
    fn hardware_gpu_planes_match_protocol_reference() {
        for (w, h) in [(128u32, 128u32), (150, 130), (1350, 900)] {
            let pixels = (0..w * h)
                .flat_map(|i| {
                    [
                        (i % 251) as u8,
                        ((i / w) % 239) as u8,
                        ((i * 7) % 233) as u8,
                        255,
                    ]
                })
                .collect::<Vec<_>>();
            for mode in [Mode::Avc420, Mode::Avc444v2] {
                let mut reference = Encoder::with_backend(w, h, "libx264", 60.0).unwrap();
                let region = HostRectangle {
                    left: 0,
                    top: 0,
                    right: w as u16,
                    bottom: h as u16,
                };
                reference.encode(&pixels, mode, &region).unwrap();
                let mut encoded = Encoder::with_backend(w, h, "h264_vaapi", 60.0).unwrap();
                let gpu = encoded
                    .gpu
                    .as_mut()
                    .expect("GPU conversion must not fall back");
                unsafe {
                    assert!(gpu.upload(&pixels));
                    let converted=gpu.convert_images(encoded.hardware_frames,if mode==Mode::Avc420 {1}else{2}).unwrap();
                    if mode==Mode::Avc444v2 && std::env::var("FNRDP_REQUIRE_COMPUTE").as_deref()==Ok("1") {assert!(gpu.compute_conversion());}
                    for part in 0..if mode == Mode::Avc420 { 1 } else { 2 } {
                        let frame = converted.frames()[part];
                        assert!(av_frame_make_writable(encoded.frame) >= 0);
                        assert!(av_hwframe_transfer_data(encoded.frame, frame, 0) >= 0);
                        let cpu = &*encoded.frame;
                        for plane in 0..3 {
                            let width = cpu.width as usize / if plane == 0 { 1 } else { 2 };
                            let height = cpu.height as usize / if plane == 0 { 1 } else { 2 };
                            for y in 0..height {
                                for x in 0..width {
                                    let got = if plane == 0 {
                                        *cpu.data[0].add(y * cpu.linesize[0] as usize + x)
                                    } else {
                                        *cpu.data[1]
                                            .add(y * cpu.linesize[1] as usize + x * 2 + plane - 1)
                                    };
                                    let expected = reference.planes[part][plane]
                                        [y * reference.stride[plane] as usize + x];
                                    assert!(
                                        got.abs_diff(expected) <= 1,
                                        "{w}x{h} part {part} plane {plane} at {x},{y}: GPU {got}, reference {expected}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    #[ignore = "requires EGL/VA-API and FNRDP_HOST_CONDITIONAL_STORES=1; verifies reused surfaces with moving, unchanged and padded-edge content"]
    fn hardware_retained_gpu_planes_match_reference_across_surface_reuse() {
        for (w,h) in [(150u32,130u32),(1350,900)] {
            let mut pixels=(0..w*h).flat_map(|i|[(i%251) as u8,((i/w)%239) as u8,((i*7)%233) as u8,255]).collect::<Vec<_>>();
            let mut reference=Encoder::with_backend(w,h,"libx264",60.0).unwrap();
            let mut encoded=Encoder::with_backend(w,h,"h264_vaapi",60.0).unwrap();
            let region=HostRectangle{left:0,top:0,right:w as u16,bottom:h as u16};
            let gpu=encoded.gpu.as_mut().expect("Retained conversion must use the GPU");
            assert!(gpu.compute_conversion());
            let mut held=Vec::new();
            for n in 0u32..13 {
                if n==9 {for pixel in pixels.chunks_exact_mut(4){for channel in &mut pixel[..3]{*channel=255-*channel;}}}
                else if n>0 && n%3==2 {
                    for y in n*7%h..(n*7%h+9).min(h) {for x in n*11%w..(n*11%w+13).min(w) {
                        let at=((y*w+x)*4) as usize;pixels[at..at+3].copy_from_slice(&[n as u8*17,211,31]);
                    }}
                } else if n>0 && n%3==0 {
                    let at=((w*h-1)*4) as usize;pixels[at..at+3].copy_from_slice(&[15,n as u8*17,217]);
                }
                reference.encode(&pixels,Mode::Avc444v2,&region).unwrap();
                unsafe {
                    assert!(gpu.upload(&pixels));
                    let converted=gpu.convert_images(encoded.hardware_frames,2).unwrap();
                    let complete=gpu.convert_complete(encoded.hardware_frames,2).unwrap();
                    for part in 0..2 {
                        assert!(av_frame_make_writable(encoded.frame)>=0);
                        assert!(av_hwframe_transfer_data(encoded.frame,converted.frames()[part],0)>=0);
                        let cpu=&*encoded.frame;
                        let full=Picture(av_frame_alloc());assert!(!full.0.is_null());
                        (*full.0).format=AV_PIX_FMT_NV12 as i32;
                        assert!(av_hwframe_transfer_data(full.0,complete.frames()[part],0)>=0);
                        let full=&*full.0;
                        for plane in 0..3 {
                            let columns=cpu.width as usize/if plane==0{1}else{2};
                            let rows=cpu.height as usize/if plane==0{1}else{2};
                            for y in 0..rows {for x in 0..columns {
                                let got=if plane==0 {*cpu.data[0].add(y*cpu.linesize[0] as usize+x)} else {*cpu.data[1].add(y*cpu.linesize[1] as usize+x*2+plane-1)};
                                let painted=if plane==0 {*full.data[0].add(y*full.linesize[0] as usize+x)} else {*full.data[1].add(y*full.linesize[1] as usize+x*2+plane-1)};
                                assert_eq!(got,painted,"Retained conversion differs from a complete repaint at frame {n}, part {part}, plane {plane}, {x},{y}");
                                let expected=reference.planes[part][plane][y*reference.stride[plane] as usize+x];
                                assert!(got.abs_diff(expected)<=1,"{w}x{h} frame {n}, part {part}, plane {plane}, {x},{y}: {got} vs {expected}");
                            }}
                        }
                    }
                    held.push(converted);
                    if held.len()>2 {held.remove(0);}
                }
            }
            assert!(gpu.retained_frames()>4,"The test must exercise reused, initialized GPU surfaces");
        }
    }
    #[test]
    #[ignore = "owned desktop compression and codec timing measurement"]
    fn software_desktop_compression_probe() {
        let a = std::fs::read(std::env::var("FNRDP_DESKTOP_PROBE_BEFORE").unwrap()).unwrap();
        let b = std::fs::read(std::env::var("FNRDP_DESKTOP_PROBE_AFTER").unwrap()).unwrap();
        let (w,h) = (1024,768);
        assert_eq!(a.len(), (w*h*4) as usize); assert_eq!(b.len(),a.len());
        let mut encoder = Encoder::with_backend(w,h,"libx264",60.0).unwrap();
        let region = HostRectangle { left:0, top:0, right:w as u16, bottom:h as u16 };
        let mut bytes = 0;
        let start = Instant::now();
        for frame in 0..120 {
            let encoded = encoder.encode(if frame%2==0 { &a } else { &b }, Mode::Avc444v2, &region).unwrap();
            bytes += encoded.iter().map(Vec::len).sum::<usize>();
        }
        println!("Desktop codec probe: {bytes} bytes, {:.2} ms/frame", start.elapsed().as_secs_f64()*1000.0/120.0);
    }
    #[test]
    #[ignore = "requires VA-API/EGL; compares macOS AVC420 GPU color planes with the working software conversion"]
    fn hardware_mac_avc420_planes_match_software() {
        for (w, h) in [(150u32, 130u32), (1350, 900)] {
            let mut encoder = Encoder::with_backend(w, h, "h264_vaapi", 60.0).unwrap();
            encoder.desktop601().unwrap();
            assert!(encoder.fully_accelerated());
            let cw = encoder.stride[0] as usize;
            let ch = h.div_ceil(16) as usize * 16;
            let mut expected = std::array::from_fn(|p| vec![0; encoder.stride[p] as usize * ch]);
            for n in 0..5usize {
                let pixels = (0..w as usize * h as usize).flat_map(|i| {
                    let v = ((i + n * 31) % 256) as u8;
                    if n == 0 { [v, v, v, 255] } else { [v, (i * 7) as u8, (i * 13 + n * 17) as u8, 255] }
                }).collect::<Vec<_>>();
                let mut padded = vec![0; cw * ch * 4];
                for y in 0..ch { for x in 0..cw {
                    let from = (y.min(h as usize - 1) * w as usize + x.min(w as usize - 1)) * 4;
                    padded[(y * cw + x) * 4..][..4].copy_from_slice(&pixels[from..][..4]);
                }}
                super::super::mac::convert420(&padded, cw, ch, encoder.stride, &mut expected);
                unsafe {
                    let gpu = encoder.gpu.as_mut().unwrap();
                    assert!(gpu.upload(&pixels));
                    let frames = gpu.convert_images(encoder.hardware_frames, 1).unwrap();
                    assert!(av_frame_make_writable(encoder.frame) >= 0);
                    assert!(av_hwframe_transfer_data(encoder.frame, frames.frames()[0], 0) >= 0);
                    let cpu = &*encoder.frame;
                    for p in 0..3 { for y in 0..ch / if p == 0 {1} else {2} {
                        for x in 0..cw / if p == 0 {1} else {2} {
                            let got = if p == 0 { *cpu.data[0].add(y * cpu.linesize[0] as usize + x) }
                                else { *cpu.data[1].add(y * cpu.linesize[1] as usize + x * 2 + p - 1) };
                            let reference = expected[p][y * encoder.stride[p] as usize + x];
                            assert!(got.abs_diff(reference) <= 1, "{w}x{h} frame {n}, plane {p}, {x},{y}: {got} vs {reference}");
                        }
                    }}
                }
            }
        }
    }
    #[test]
    #[ignore = "requires VA-API; exports standard AVC420 frames for an independent decoder interoperability check"]
    fn hardware_avc420_interoperability_stream() {
        use std::io::Write;
        let directory = std::env::var("FNRDP_AVC420_PROBE_DIR").expect("explicit probe output directory");
        std::fs::create_dir_all(&directory).unwrap();
        let (w, h) = (1920u32, 1200u32);
        let mut encoder = Encoder::with_backend(w, h, "h264_vaapi", 60.0).unwrap();
        encoder.desktop601().unwrap();
        assert!(encoder.fully_accelerated());
        let region = HostRectangle { left: 0, top: 0, right: w as u16, bottom: h as u16 };
        let mut output = std::fs::File::create(format!("{directory}/hardware.h264")).unwrap();
        for n in 0..12u32 {
            let pixels = (0..w * h).flat_map(|i| {
                let (x, y) = (i % w, i / w);
                if (x + n * 19) % 300 < 130 && (y + n * 11) % 240 < 90 {
                    [25, 180, 230, 255]
                } else { [48, 38, 29, 255] }
            }).collect::<Vec<_>>();
            let streams = encoder.encode_video(&pixels, Mode::Avc420, &region).unwrap();
            assert!(!streams[0].is_empty());
            assert!(streams[1].is_empty());
            output.write_all(&streams[0]).unwrap();
        }
    }
    #[test]
    fn real_desktop_colors_survive_a_moving_avc444_roundtrip() {
        desktop_roundtrip(false);
    }
    #[test]
    #[ignore = "requires an accessible VA-API H.264 encoder"]
    fn hardware_avc444_preserves_moving_desktop_colors() {
        desktop_roundtrip(true);
    }
    fn desktop_roundtrip(hardware: bool) {
        let image = crate::rdp::Image::decode(
            include_bytes!("../../../tests/fixtures/graphics-1350x900.png"),
            1,
        );
        let (width, height) = (image.width as u32, image.height as u32);
        let mut encoder = if hardware {
            Encoder::with_backend(width, height, "h264_vaapi", 60.0)
        } else {
            Encoder::with_backend(width, height, "libx264", 60.0)
        }
        .expect("requested encoder must initialize without fallback");
        if hardware && std::env::var("FNRDP_REQUIRE_GPU_CONVERSION").as_deref() == Ok("1") {
            assert!(
                encoder.gpu_conversion(),
                "GPU conversion must initialize without fallback"
            );
        }
        let decoder = H264 { context: unsafe { h264_context_new(0) }, invalidated: false, range: None };
        assert_ne!(unsafe { h264_context_reset(decoder.context, width, height) }, 0);
        let region = HostRectangle {
            left: 0,
            top: 0,
            right: width as u16,
            bottom: height as u16,
        };
        let mut pixels = image.pixels;
        let mut decoded = pixels.clone();
        for frame in 0..20 {
            for row in pixels.chunks_exact_mut(width as usize * 4) {
                row.rotate_left(7 * 4);
            }
            let encoded = encoder.encode(&pixels, Mode::Avc444v2, &region).unwrap();
            if hardware {
                assert_eq!(
                    encoder.backend(),
                    "h264_vaapi",
                    "Hardware must remain active"
                );
            }
            if hardware && std::env::var("FNRDP_REQUIRE_GPU_CONVERSION").as_deref() == Ok("1") {
                assert!(encoder.gpu_conversion());
            }
            assert!(
                unsafe {
                    avc444_decompress(
                        decoder.context,
                        0,
                        &region,
                        1,
                        encoded[0].as_ptr(),
                        encoded[0].len() as u32,
                        &region,
                        1,
                        encoded[1].as_ptr(),
                        encoded[1].len() as u32,
                        decoded.as_mut_ptr(),
                        PIXEL_FORMAT_BGRX32,
                        width * 4,
                        width,
                        height,
                        RDPGFX_CODECID_AVC444v2,
                    )
                } >= 0
            );
            let bad = pixels
                .chunks_exact(4)
                .zip(decoded.chunks_exact(4))
                .filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 40))
                .count();
            assert!(
                bad < (width * height) as usize / 100,
                "Frame {frame}: {bad} bad color pixels"
            );
        }
    }
    #[test]
    fn moving_colors_roundtrip_without_chroma_trails_after_odd_resize() {
        for (width, height) in [(128u32, 96u32), (150, 98), (1350, 900)] {
            let mut encoder = Encoder::new(width, height, 60.0).expect("System libx264 required");
            let decoder = H264 { context: unsafe { h264_context_new(0) }, invalidated: false, range: None };
            assert!(!decoder.context.is_null());
            assert_ne!(unsafe { h264_context_reset(decoder.context, width, height) }, 0);
            let region = HostRectangle {
                left: 0,
                top: 0,
                right: width as u16,
                bottom: height as u16,
            };
            let mut decoded = vec![0u8; (width * height * 4) as usize];
            for frame in 0..12 {
                let left = 8 + frame * 7 % (width - 40);
                let mut pixels = vec![0x20u8; decoded.len()];
                for y in 16..48 {
                    for x in left..left + 24 {
                        let at = ((y * width + x) * 4) as usize;
                        pixels[at..at + 4].copy_from_slice(&[0x20, 0x20, 0xe0, 0xff]);
                    }
                }
                let encoded = encoder.encode(&pixels, Mode::Avc444v2, &region).unwrap();
                assert!(
                    unsafe {
                        avc444_decompress(
                            decoder.context,
                            0,
                            &region,
                            1,
                            encoded[0].as_ptr(),
                            encoded[0].len() as u32,
                            &region,
                            1,
                            encoded[1].as_ptr(),
                            encoded[1].len() as u32,
                            decoded.as_mut_ptr(),
                            PIXEL_FORMAT_BGRX32,
                            width * 4,
                            width,
                            height,
                            RDPGFX_CODECID_AVC444v2,
                        )
                    } >= 0
                );
                let mut bad = 0;
                for y in 0..height {
                    for x in 0..width {
                        // Lossy edges may ring. Flat interiors and old positions
                        // must track this frame, not retain the preceding chroma.
                        if (x.abs_diff(left) < 3 || x.abs_diff(left + 24) < 3)
                            && (13..51).contains(&y)
                        {
                            continue;
                        }
                        if y.abs_diff(16) < 3 || y.abs_diff(48) < 3 {
                            continue;
                        }
                        let at = ((y * width + x) * 4) as usize;
                        if (0..3).any(|c| pixels[at + c].abs_diff(decoded[at + c]) > 32) {
                            bad += 1;
                        }
                    }
                }
                assert!(
                    bad < width * height / 100,
                    "{width}x{height} frame {frame}: {bad} stale/incorrect pixels"
                );
            }
        }
    }
}
