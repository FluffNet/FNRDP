//! System FFmpeg AV1 decoding, followed by FreeRDP's public full-color
//! reconstruction. Each output keeps an independent decoder history.
use super::*;
use std::{
    ffi::{CString, c_char, c_void},
    ptr,
};
unsafe extern "C" {
    fn avcodec_find_decoder_by_name(name: *const c_char) -> *const c_void;
    fn avcodec_get_hw_config(codec: *const c_void, index: i32) -> *const HostAvCodecHwConfig;
    fn av_hwdevice_ctx_create(
        device: *mut *mut HostAvBuffer,
        kind: i32,
        name: *const c_char,
        options: *mut c_void,
        flags: i32,
    ) -> i32;
    fn av_hwframe_transfer_data(
        destination: *mut HostAvFrame,
        source: *const HostAvFrame,
        flags: i32,
    ) -> i32;
    fn vaCreateConfig(
        display: *mut c_void,
        profile: i32,
        entry: i32,
        attributes: *mut c_void,
        count: i32,
        config: *mut u32,
    ) -> i32;
    fn vaDestroyConfig(display: *mut c_void, config: u32) -> i32;
    fn avcodec_alloc_context3(codec: *const c_void) -> *mut HostAvCodecContext;
    fn avcodec_open2(
        context: *mut HostAvCodecContext,
        codec: *const c_void,
        options: *mut c_void,
    ) -> i32;
    fn avcodec_free_context(context: *mut *mut HostAvCodecContext);
    fn av_buffer_ref(buffer:*const HostAvBuffer)->*mut HostAvBuffer;
    fn avcodec_send_packet(context: *mut HostAvCodecContext, packet: *const HostAvPacket) -> i32;
    fn avcodec_receive_frame(context: *mut HostAvCodecContext, frame: *mut HostAvFrame) -> i32;
    fn av_packet_alloc() -> *mut HostAvPacket;
    fn av_new_packet(packet: *mut HostAvPacket, size: i32) -> i32;
    fn av_packet_unref(packet: *mut HostAvPacket);
    fn av_packet_free(packet: *mut *mut HostAvPacket);
    fn av_frame_alloc() -> *mut HostAvFrame;
    fn av_frame_unref(frame: *mut HostAvFrame);
    fn av_frame_ref(destination: *mut HostAvFrame, source: *const HostAvFrame) -> i32;
    fn av_frame_free(frame: *mut *mut HostAvFrame);
    fn av_opt_set(
        object: *mut c_void,
        name: *const c_char,
        value: *const c_char,
        flags: i32,
    ) -> i32;
    fn yuv_context_new(encoder: i32, flags: u32) -> *mut c_void;
    fn yuv_context_reset(context: *mut c_void, w: u32, h: u32) -> i32;
    fn yuv_context_free(context: *mut c_void);
    fn yuv444_context_decode(
        context: *mut c_void,
        kind: u8,
        source: *const *const u8,
        stride: *const u32,
        src_height: u32,
        planes: *const *mut u8,
        dst_stride: *const u32,
        format: u32,
        dst: *mut u8,
        row: u32,
        regions: *const HostRectangle,
        count: u32,
    ) -> i32;
}
pub struct Decoder {
    codec: *mut HostAvCodecContext,
    aux_codec:*mut HostAvCodecContext,
    frame: *mut HostAvFrame,
    packet: *mut HostAvPacket,
    yuv: *mut c_void,
    w: u32,
    h: u32,
    cw: u32,
    ch: u32,
    planes: [Vec<u8>; 3],
    pixels: Vec<u8>,
    download: *mut HostAvFrame,
    chroma: [Vec<u8>; 2],
    backend: &'static str,
    hardware: bool,
    fallback: String,
    main: *mut HostAvFrame,
    gpu: Option<crate::host::graphics::gpu::Converter>,
    native_image:Option<std::sync::Arc<crate::gpu_image::GpuImage>>,
    #[cfg(test)]
    frames: usize,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Preference {
    Auto,
    Cpu,
    Gpu,
}
impl Preference {
    pub fn configured() -> Self {
        if std::env::var("FNRDP_AV1_DECODER").as_deref() == Ok("cpu") {
            Self::Cpu
        } else {
            Self::Auto
        }
    }
}
pub struct Decoded {
    pub pixels: Vec<u8>,
    pub gpu:Option<std::sync::Arc<crate::gpu_image::GpuImage>>,
    pub backend: &'static str,
    pub hardware: bool,
    pub fallback: String,
}
pub fn preferred_hardware_codec() -> Option<(Codec, bool)> {
    if Preference::configured() == Preference::Cpu { return None; }
    let accelerated = |codec| Decoder::with_codec(64, 64, Preference::Gpu, codec)
        .is_some_and(|decoder| decoder.hardware && decoder.gpu.is_some());
    choose_hardware_codec(accelerated(Codec::Av1), accelerated(Codec::H264Split),
        std::env::var("FNRDP_NATIVE_CODEC").as_deref() == Ok("native-h264"))
}
fn choose_hardware_codec(av1: bool, h264: bool, prefer_h264: bool) -> Option<(Codec, bool)> {
    if av1 && !prefer_h264 { Some((Codec::Av1, h264)) }
    else if h264 { Some((Codec::H264Split, false)) }
    else { None }
}
// Select only the device-backed format we explicitly initialized. Returning -1
// makes unsupported hardware fail instead of silently pretending to use a GPU.
unsafe extern "C" fn hardware_format(context: *mut HostAvCodecContext, formats: *const i32) -> i32 {
    unsafe {
        let device = (*context).hw_device_ctx;
        if device.is_null() || formats.is_null() {
            return -1;
        }
        let kind = (*(*device).data.cast::<HostAvDevice>()).r#type;
        let wanted = if kind == AV_HWDEVICE_TYPE_VAAPI as i32 {
            AV_PIX_FMT_VAAPI as i32
        } else if kind == AV_HWDEVICE_TYPE_CUDA as i32 {
            AV_PIX_FMT_CUDA as i32
        } else {
            return -1;
        };
        for i in 0..64 {
            let value = *formats.add(i);
            if value == -1 {
                break;
            }
            if value == wanted {
                return value;
            }
        }
        -1
    }
}
impl Decoder {
    pub fn available() -> bool {
        unsafe { !avcodec_find_decoder_by_name(c"libdav1d".as_ptr()).is_null() }
    }
    #[cfg(test)]
    pub fn new(w: u32, h: u32) -> Option<Self> {
        Self::with_preference(w, h, Preference::configured())
    }
    #[cfg(test)]
    pub fn with_preference(w: u32, h: u32, preference: Preference) -> Option<Self> {
        Self::with_codec(w, h, preference, Codec::Av1)
    }
    pub fn with_codec(w: u32, h: u32, preference: Preference, codec: Codec) -> Option<Self> {
        area(w, h)?;
        if preference != Preference::Cpu {
            let mut nodes = std::fs::read_dir("/dev/dri")
                .ok()
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("renderD"))
                })
                .collect::<Vec<_>>();
            nodes.sort();
            for node in nodes {
                if let Some(decoder) = Self::open(
                    w,
                    h,
                    Some((AV_HWDEVICE_TYPE_VAAPI as i32, Some(&node))),
                    codec,
                ) {
                    return Some(decoder);
                }
            }
            if std::path::Path::new("/dev/nvidiactl").exists()
                && let Some(decoder) =
                    Self::open(w, h, Some((AV_HWDEVICE_TYPE_CUDA as i32, None)), codec)
            {
                return Some(decoder);
            }
            if preference == Preference::Gpu {
                return None;
            }
        }
        let mut decoder = Self::open(w, h, None, codec)?;
        if preference == Preference::Auto {
            decoder.fallback = format!("{} hardware decoding unavailable; using CPU", codec.name());
        }
        Some(decoder)
    }
    fn open(
        w: u32,
        h: u32,
        hardware: Option<(i32, Option<&std::path::Path>)>,
        codec: Codec,
    ) -> Option<Self> {
        unsafe {
            area(w, h)?;
            let align = if codec == Codec::Av1 { 64 } else { 32 };
            let (cw, ch) = (w.div_ceil(align) * align, h.div_ceil(16) * 16);
            area(cw, ch)?;
            let implementation = avcodec_find_decoder_by_name(
                if codec != Codec::Av1 {
                    c"h264"
                } else if hardware.is_some() {
                    c"av1"
                } else {
                    c"libdav1d"
                }
                .as_ptr(),
            );
            if implementation.is_null() {
                return None;
            }
            let mut d = Self {
                codec: avcodec_alloc_context3(implementation),
                aux_codec:ptr::null_mut(),
                frame: av_frame_alloc(),
                packet: av_packet_alloc(),
                yuv: yuv_context_new(0, 0),
                w,
                h,
                cw,
                ch,
                planes: std::array::from_fn(|_| vec![0; (cw * (ch + 32)) as usize]),
                pixels: vec![0; (cw * ch * 4) as usize],
                download: av_frame_alloc(),
                chroma: std::array::from_fn(|_| vec![0; (cw * ch / 4) as usize]),
                backend: match hardware {
                    Some((kind, _)) if kind == AV_HWDEVICE_TYPE_VAAPI as i32 => "VA-API (GPU)",
                    Some(_) => "CUDA (GPU)",
                    None => {
                        if codec == Codec::Av1 {
                            "libdav1d (CPU)"
                        } else {
                            "FFmpeg H.264 (CPU)"
                        }
                    }
                },
                hardware: hardware.is_some(),
                fallback: String::new(),
                main: av_frame_alloc(),
                gpu: None,
                native_image:None,
                #[cfg(test)]
                frames: 0,
            };
            if d.codec.is_null()
                || d.frame.is_null()
                || d.download.is_null()
                || d.main.is_null()
                || d.packet.is_null()
                || d.yuv.is_null()
            {
                return None;
            }
            if let Some((kind, node)) = hardware {
                let mut supported = false;
                for index in 0..64 {
                    let config = avcodec_get_hw_config(implementation, index);
                    if config.is_null() {
                        break;
                    }
                    if (*config).device_type == kind
                        && (*config).methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as i32 != 0
                    {
                        supported = true;
                        break;
                    }
                }
                if !supported {
                    return None;
                }
                let name = node
                    .map(|n| CString::new(n.as_os_str().as_encoded_bytes()))
                    .transpose()
                    .ok()?;
                if av_hwdevice_ctx_create(
                    &mut (*d.codec).hw_device_ctx,
                    kind,
                    name.as_ref().map_or(ptr::null(), |n| n.as_ptr()),
                    ptr::null_mut(),
                    0,
                ) < 0
                {
                    return None;
                }
                if kind == AV_HWDEVICE_TYPE_VAAPI as i32 {
                    let device = &*(*(*d.codec).hw_device_ctx).data.cast::<HostAvDevice>();
                    let va = (*device.hwctx.cast::<HostVaDevice>()).display;
                    let mut config = 0;
                    if vaCreateConfig(
                        va,
                        if codec == Codec::Av1 {
                            VAProfileAV1Profile0 as i32
                        } else {
                            VAProfileH264ConstrainedBaseline as i32
                        },
                        VAEntrypointVLD as i32,
                        ptr::null_mut(),
                        0,
                        &mut config,
                    ) != 0
                    {
                        return None;
                    }
                    vaDestroyConfig(va, config);
                }
                (*d.codec).get_format = Some(hardware_format);
            }
            (*d.codec).thread_count = 2;
            if codec != Codec::Av1
                && av_opt_set(
                    d.codec.cast(),
                    c"thread_type".as_ptr(),
                    c"slice".as_ptr(),
                    0,
                ) < 0
            {
                return None;
            }
            (*d.codec).max_pixels = MAX_PIXELS as i64;
            av_opt_set(
                d.codec.cast(),
                c"max_frame_delay".as_ptr(),
                c"1".as_ptr(),
                1,
            );
            if avcodec_open2(d.codec, implementation, ptr::null_mut()) < 0
                || yuv_context_reset(d.yuv, cw, ch) == 0
            {
                return None;
            }
            if codec==Codec::H264Split {
                d.aux_codec=avcodec_alloc_context3(implementation);
                if d.aux_codec.is_null(){return None;}
                (*d.aux_codec).thread_count=2;
                (*d.aux_codec).max_pixels=MAX_PIXELS as i64;
                av_opt_set(d.aux_codec.cast(),c"thread_type".as_ptr(),c"slice".as_ptr(),0);
                if hardware.is_some(){
                    (*d.aux_codec).hw_device_ctx=av_buffer_ref((*d.codec).hw_device_ctx);
                    if (*d.aux_codec).hw_device_ctx.is_null(){return None;}
                    (*d.aux_codec).get_format=Some(hardware_format);
                }
                if avcodec_open2(d.aux_codec,implementation,ptr::null_mut())<0{return None;}
            }
            if let Some((kind, Some(node))) = hardware
                && kind == AV_HWDEVICE_TYPE_VAAPI as i32
                && std::env::var("FNRDP_AV1_RECONSTRUCTION").as_deref() != Ok("cpu")
            {
                d.gpu = crate::host::graphics::gpu::Converter::new_program(
                    (*d.codec).hw_device_ctx,
                    node,
                    w,
                    h,
                    cw,
                    super::reconstruction::FRAGMENT,
                ).filter(|converter| converter.hardware());
                if d.gpu.is_some() {
                    d.backend = "VA-API + OpenGL (GPU)";
                }
            }
            Some(d)
        }
    }
    pub fn decode(&mut self, parts: &[Vec<u8>; 2]) -> Option<Vec<u8>> {
        unsafe {
            self.native_image=None;
            self.pixels.resize((self.cw * self.ch * 4) as usize, 0);
            #[cfg(test)]
            {
                self.frames += 1;
                if self.hardware
                    && std::env::var("FNRDP_AV1_TEST_GPU_FAIL_AFTER")
                        .ok()
                        .and_then(|s| s.parse::<usize>().ok())
                        .is_some_and(|n| self.frames > n)
                {
                    return None;
                }
            }
            let region = HostRectangle {
                left: 0,
                top: 0,
                right: self.cw as u16,
                bottom: self.ch as u16,
            };
            for (index, data) in parts.iter().enumerate() {
                if data.is_empty()
                    || data.len() > MAX_PACKET
                    || av_new_packet(self.packet, data.len().try_into().ok()?) < 0
                {
                    return None;
                }
                ptr::copy_nonoverlapping(data.as_ptr(), (*self.packet).data, data.len());
                let context=if index==1 && !self.aux_codec.is_null(){self.aux_codec}else{self.codec};
                let sent = avcodec_send_packet(context, self.packet);
                av_packet_unref(self.packet);
                av_frame_unref(self.frame);
                let received = avcodec_receive_frame(context, self.frame);
                if sent < 0 || received < 0 {
                    eprintln!("AV1 decode packet: send {sent}, receive {received}, part {index}");
                    return None;
                }
                let hardware_frame = matches!(
                    (*self.frame).format as u32,
                    AV_PIX_FMT_VAAPI | AV_PIX_FMT_CUDA
                );
                if self.hardware != hardware_frame {
                    return None;
                }
                if self.gpu.is_some() {
                    if (*self.frame).format != AV_PIX_FMT_VAAPI as i32
                        || (*self.frame).width != self.cw as i32
                        || (*self.frame).height != self.ch as i32
                    {
                        return None;
                    }
                    if index == 0 {
                        av_frame_unref(self.main);
                        if av_frame_ref(self.main, self.frame) < 0 {
                            return None;
                        }
                    } else {
                        if crate::gpu_image::enabled() {
                            self.native_image=self.gpu.as_mut()?.reconstruct_gpu(self.main,self.frame);
                            if self.native_image.is_some() {av_frame_unref(self.main);return Some(Vec::new());}
                        }
                        if !self
                            .gpu
                            .as_mut()?
                            .reconstruct(self.main, self.frame, &mut self.pixels)
                        {
                            return None;
                        }
                        av_frame_unref(self.main);
                        let mut pixels = std::mem::take(&mut self.pixels);
                        pixels.truncate((self.w * self.h * 4) as usize);
                        return Some(pixels);
                    }
                    continue;
                }
                let f = if hardware_frame {
                    av_frame_unref(self.download);
                    if av_hwframe_transfer_data(self.download, self.frame, 0) < 0 {
                        return None;
                    }
                    &*self.download
                } else {
                    &*self.frame
                };
                if f.width != self.cw as i32
                    || f.height != self.ch as i32
                    || !matches!(f.format as u32, AV_PIX_FMT_YUV420P | AV_PIX_FMT_NV12)
                {
                    eprintln!(
                        "AV1 decoded layout {}x{} format {}, expected {}x{}",
                        f.width, f.height, f.format, self.cw, self.ch
                    );
                    return None;
                }
                let mut strides = [f.linesize[0] as u32, self.cw / 2, self.cw / 2];
                if f.data[0].is_null() || f.linesize[0] < self.cw as i32 {
                    return None;
                }
                let source = if f.format == AV_PIX_FMT_NV12 as i32 {
                    if f.data[1].is_null() || f.linesize[1] < self.cw as i32 {
                        return None;
                    }
                    for y in 0..self.ch as usize / 2 {
                        let row = std::slice::from_raw_parts(
                            f.data[1].add(y * f.linesize[1] as usize),
                            self.cw as usize,
                        );
                        for (x, uv) in row.chunks_exact(2).enumerate() {
                            let at = y * self.cw as usize / 2 + x;
                            self.chroma[0][at] = uv[0];
                            self.chroma[1][at] = uv[1];
                        }
                    }
                    [
                        f.data[0].cast_const(),
                        self.chroma[0].as_ptr(),
                        self.chroma[1].as_ptr(),
                    ]
                } else {
                    for (i, stride) in strides.iter_mut().enumerate().skip(1) {
                        if f.data[i].is_null() || f.linesize[i] < (self.cw / 2) as i32 {
                            return None;
                        }
                        *stride = f.linesize[i] as u32;
                    }
                    [
                        f.data[0].cast_const(),
                        f.data[1].cast_const(),
                        f.data[2].cast_const(),
                    ]
                };
                let planes = self.planes.each_mut().map(|p| p.as_mut_ptr());
                let dst_stride = [self.cw; 3];
                if yuv444_context_decode(
                    self.yuv,
                    if index == 0 { 0 } else { 2 },
                    source.as_ptr(),
                    strides.as_ptr(),
                    self.ch,
                    planes.as_ptr(),
                    dst_stride.as_ptr(),
                    PIXEL_FORMAT_BGRX32,
                    self.pixels.as_mut_ptr(),
                    self.cw * 4,
                    &region,
                    1,
                ) == 0
                {
                    eprintln!("AV1 full-color reconstruction failed for part {index}");
                    return None;
                }
            }
            let mut output = Vec::with_capacity((self.w * self.h * 4) as usize);
            for row in self
                .pixels
                .chunks_exact((self.cw * 4) as usize)
                .take(self.h as usize)
            {
                output.extend_from_slice(&row[..(self.w * 4) as usize]);
            }
            Some(output)
        }
    }
}
impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            avcodec_free_context(&mut self.aux_codec);
            self.gpu.take();
            av_frame_free(&mut self.main);
            avcodec_free_context(&mut self.codec);
            av_frame_free(&mut self.frame);
            av_frame_free(&mut self.download);
            av_packet_free(&mut self.packet);
            if !self.yuv.is_null() {
                yuv_context_free(self.yuv);
            }
        }
    }
}

/// Each output decoder has one owner. Decode all changed monitors concurrently,
/// then compose the complete desktop before it becomes visible.
pub struct Worker {
    request: Option<std::sync::mpsc::SyncSender<DecodeJob>>,
    recycled: std::sync::Mutex<Vec<u8>>,
    response: std::sync::mpsc::Receiver<Option<Decoded>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
struct DecodeJob {
    parts: [Vec<u8>; 2],
    pixels: Vec<u8>,
}
impl Worker {
    pub fn new_codec(w: u32, h: u32, preference: Preference, codec: Codec) -> Option<Self> {
        let (request, jobs) = std::sync::mpsc::sync_channel::<DecodeJob>(1);
        let (results, response) = std::sync::mpsc::sync_channel(1);
        let (ready, initialized) = std::sync::mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("fnrdp-av1-output".into())
            .spawn(move || {
                let Some(mut decoder) = Decoder::with_codec(w, h, preference, codec) else {
                    let _ = ready.send(false);
                    return;
                };
                if ready.send(true).is_err() {
                    return;
                }
                while let Ok(job) = jobs.recv() {
                    if decoder.gpu.is_some() && !job.pixels.is_empty() {
                        decoder.pixels = job.pixels;
                    }
                    let result = decoder.decode(&job.parts).map(|pixels| Decoded {
                        pixels,
                        gpu:decoder.native_image.take(),
                        backend: decoder.backend,
                        hardware: decoder.hardware,
                        fallback: decoder.fallback.clone(),
                    });
                    if results.send(result).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        if !initialized.recv().unwrap_or(false) {
            let _ = thread.join();
            return None;
        }
        Some(Self {
            request: Some(request),
            recycled: std::sync::Mutex::new(Vec::new()),
            response,
            thread: Some(thread),
        })
    }
    pub fn submit(&self, parts: [Vec<u8>; 2]) -> bool {
        let pixels = std::mem::take(&mut *self.recycled.lock().unwrap());
        self.request
            .as_ref()
            .is_some_and(|q| q.send(DecodeJob { parts, pixels }).is_ok())
    }
    pub fn recycle(&self, pixels: Vec<u8>) {
        *self.recycled.lock().unwrap() = pixels;
    }
    pub fn receive(&self) -> Option<Decoded> {
        self.response.recv().ok().flatten()
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.request.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_codec_selection_requires_accelerated_decoding_and_conversion() {
        assert!(choose_hardware_codec(false, false, false).is_none());
        assert!(choose_hardware_codec(true, true, false) == Some((Codec::Av1, true)));
        assert!(choose_hardware_codec(true, false, false) == Some((Codec::Av1, false)));
        assert!(choose_hardware_codec(false, true, false) == Some((Codec::H264Split, false)));
        assert!(choose_hardware_codec(true, true, true) == Some((Codec::H264Split, false)));
        assert!(choose_hardware_codec(true, false, true).is_none());
    }
    #[test]
    fn hardware_format_is_bound_to_each_devices_context_not_global_state() {
        let jobs = [AV_HWDEVICE_TYPE_VAAPI, AV_HWDEVICE_TYPE_CUDA].map(|kind| {
            std::thread::spawn(move || unsafe {
                let mut device: HostAvDevice = zero();
                device.r#type = kind as i32;
                let mut buffer: HostAvBuffer = zero();
                buffer.data = (&mut device as *mut HostAvDevice).cast();
                let mut context: HostAvCodecContext = zero();
                context.hw_device_ctx = &mut buffer;
                let formats = [
                    AV_PIX_FMT_YUV420P as i32,
                    AV_PIX_FMT_CUDA as i32,
                    AV_PIX_FMT_VAAPI as i32,
                    -1,
                ];
                let expected = if kind == AV_HWDEVICE_TYPE_VAAPI {
                    AV_PIX_FMT_VAAPI
                } else {
                    AV_PIX_FMT_CUDA
                };
                for _ in 0..32 {
                    assert_eq!(
                        hardware_format(&mut context, formats.as_ptr()),
                        expected as i32
                    );
                }
                assert_eq!(
                    hardware_format(&mut context, [AV_PIX_FMT_YUV420P as i32, -1].as_ptr()),
                    -1
                );
                context.hw_device_ctx = ptr::null_mut();
                assert_eq!(hardware_format(&mut context, formats.as_ptr()), -1);
            })
        });
        for job in jobs {
            job.join().unwrap();
        }
    }
}
