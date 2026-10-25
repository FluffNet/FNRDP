//! Camera-only decoding/conversion through FFmpeg, already required by FNRDP.
//! A bounded worker keeps camera codecs outside desktop/input callbacks.
use super::provider::Shared;
use crate::rdp::abi::*;
use std::{
    ffi::{c_char, c_void},
    ptr,
    sync::{
        Arc,
        atomic::Ordering,
        mpsc::{self, SyncSender},
    },
    thread::JoinHandle,
    time::Duration,
};
unsafe extern "C" {
    fn avcodec_find_decoder_by_name(name: *const c_char) -> *const c_void;
    fn avcodec_alloc_context3(codec: *const c_void) -> *mut HostAvCodecContext;
    fn avcodec_open2(
        context: *mut HostAvCodecContext,
        codec: *const c_void,
        options: *mut c_void,
    ) -> i32;
    fn avcodec_free_context(context: *mut *mut HostAvCodecContext);
    fn avcodec_send_packet(context: *mut HostAvCodecContext, packet: *const HostAvPacket) -> i32;
    fn avcodec_receive_frame(context: *mut HostAvCodecContext, frame: *mut HostAvFrame) -> i32;
    fn av_packet_alloc() -> *mut HostAvPacket;
    fn av_new_packet(packet: *mut HostAvPacket, size: i32) -> i32;
    fn av_packet_unref(packet: *mut HostAvPacket);
    fn av_packet_free(packet: *mut *mut HostAvPacket);
    fn av_frame_alloc() -> *mut HostAvFrame;
    fn av_frame_unref(frame: *mut HostAvFrame);
    fn av_frame_free(frame: *mut *mut HostAvFrame);
    fn av_image_get_buffer_size(format: i32, width: i32, height: i32, alignment: i32) -> i32;
    fn av_image_fill_arrays(
        data: *mut *mut u8,
        stride: *mut i32,
        source: *const u8,
        format: i32,
        width: i32,
        height: i32,
        alignment: i32,
    ) -> i32;
}
#[link(name = "swscale")]
unsafe extern "C" {
    fn sws_getContext(
        sw: i32,
        sh: i32,
        sf: i32,
        dw: i32,
        dh: i32,
        df: i32,
        flags: i32,
        src_filter: *mut c_void,
        dst_filter: *mut c_void,
        params: *const f64,
    ) -> *mut c_void;
    fn sws_scale(
        context: *mut c_void,
        source: *const *const u8,
        stride: *const i32,
        y: i32,
        height: i32,
        destination: *const *mut u8,
        dst_stride: *const i32,
    ) -> i32;
    fn sws_freeContext(context: *mut c_void);
}
struct Conversion {
    codec: *mut HostAvCodecContext,
    packet: *mut HostAvPacket,
    frame: *mut HostAvFrame,
    scale: *mut c_void,
    source_format: i32,
    format: i32,
    bottom_up: bool,
    width: i32,
    height: i32,
}
impl Conversion {
    fn new(format: i32, bottom_up: bool, width: i32, height: i32) -> Result<Self, String> {
        let mut value = Self {
            codec: ptr::null_mut(),
            packet: ptr::null_mut(),
            frame: ptr::null_mut(),
            scale: ptr::null_mut(),
            source_format: -1,
            format,
            bottom_up,
            width,
            height,
        };
        if format <= 2 {
            unsafe {
                let name = if format == 1 { c"h264" } else { c"mjpeg" };
                let codec = avcodec_find_decoder_by_name(name.as_ptr());
                if codec.is_null() {
                    return Err("System camera decoder unavailable".into());
                }
                value.codec = avcodec_alloc_context3(codec);
                value.packet = av_packet_alloc();
                value.frame = av_frame_alloc();
                if value.codec.is_null() || value.packet.is_null() || value.frame.is_null() {
                    return Err("Cannot allocate camera decoder".into());
                }
                (*value.codec).thread_count = 1;
                (*value.codec).max_pixels = 1920 * 1080;
                if avcodec_open2(value.codec, codec, ptr::null_mut()) < 0 {
                    return Err("Cannot open system camera decoder".into());
                }
            }
        }
        Ok(value)
    }
    fn convert(&mut self, input: &[u8]) -> Result<Option<Vec<u8>>, String> {
        let mut source = [ptr::null_mut(); 8];
        let mut stride = [0; 8];
        let pixel_format;
        unsafe {
            if self.format <= 2 {
                if av_new_packet(
                    self.packet,
                    input
                        .len()
                        .try_into()
                        .map_err(|_| "Camera packet too large")?,
                ) < 0
                {
                    return Err("Cannot allocate camera sample".into());
                }
                ptr::copy_nonoverlapping(input.as_ptr(), (*self.packet).data, input.len());
                let sent = avcodec_send_packet(self.codec, self.packet);
                av_packet_unref(self.packet);
                if sent < 0 {
                    return Err(format!("Invalid camera packet ({sent})"));
                }
                av_frame_unref(self.frame);
                let received = avcodec_receive_frame(self.codec, self.frame);
                if received == -11 {
                    return Ok(None);
                } // A predictive codec may need another picture.
                if received < 0
                    || (*self.frame).width != self.width
                    || (*self.frame).height != self.height
                {
                    return Err("Invalid camera picture dimensions or content".into());
                }
                source = (*self.frame).data;
                stride = (*self.frame).linesize;
                pixel_format = (*self.frame).format;
            } else {
                pixel_format = match self.format {
                    3 => AV_PIX_FMT_YUYV422,
                    4 => AV_PIX_FMT_NV12,
                    5 => AV_PIX_FMT_YUV420P,
                    6 => AV_PIX_FMT_BGR24,
                    7 => AV_PIX_FMT_BGR0,
                    _ => return Err("Unsupported camera sample format".into()),
                } as i32;
                // Windows DIB RGB rows are DWORD aligned; planar YUV has tight rows.
                let align = if self.format >= 6 { 4 } else { 1 };
                let expected =
                    av_image_get_buffer_size(pixel_format, self.width, self.height, align);
                if expected < 0 || input.len() != expected as usize {
                    return Err("Incomplete raw camera sample".into());
                }
                if av_image_fill_arrays(
                    source.as_mut_ptr(),
                    stride.as_mut_ptr(),
                    input.as_ptr(),
                    pixel_format,
                    self.width,
                    self.height,
                    align,
                ) != expected
                {
                    return Err("Invalid raw camera layout".into());
                }
            }
            if self.scale.is_null() || self.source_format != pixel_format {
                if !self.scale.is_null() {
                    sws_freeContext(self.scale);
                }
                self.scale = sws_getContext(
                    self.width,
                    self.height,
                    pixel_format,
                    self.width,
                    self.height,
                    AV_PIX_FMT_BGR0 as i32,
                    2,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null(),
                );
                self.source_format = pixel_format;
                if self.scale.is_null() {
                    return Err("Cannot convert camera pixels".into());
                }
            }
            let row = self.width as usize * 4;
            let mut pixels = vec![0; row * self.height as usize];
            let output = [
                pixels.as_mut_ptr(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            ];
            let lines = [self.width * 4, 0, 0, 0];
            if sws_scale(
                self.scale,
                source.as_ptr().cast(),
                stride.as_ptr(),
                0,
                self.height,
                output.as_ptr(),
                lines.as_ptr(),
            ) != self.height
            {
                return Err("Incomplete converted camera picture".into());
            }
            if self.bottom_up {
                for y in 0..self.height as usize / 2 {
                    let opposite = self.height as usize - 1 - y;
                    let (top, bottom) = pixels.split_at_mut(opposite * row);
                    top[y * row..(y + 1) * row].swap_with_slice(&mut bottom[..row]);
                }
            }
            Ok(Some(pixels))
        }
    }
}
impl Drop for Conversion {
    fn drop(&mut self) {
        unsafe {
            if !self.scale.is_null() {
                sws_freeContext(self.scale);
            }
            av_frame_free(&mut self.frame);
            av_packet_free(&mut self.packet);
            avcodec_free_context(&mut self.codec);
        }
    }
}
pub struct Decoder {
    sender: Option<SyncSender<Vec<u8>>>,
    worker: Option<JoinHandle<()>>,
    shared: Arc<Shared>,
}
impl Decoder {
    pub fn new(f: &CamType, shared: Arc<Shared>) -> Result<Self, String> {
        let (format, bottom_up, width, height) =
            (f.Format, f.Flags & 2 != 0, f.Width as i32, f.Height as i32);
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(2);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let state = shared.clone();
        let worker = std::thread::spawn(move || {
            let mut conversion = match Conversion::new(format, bottom_up, width, height) {
                Ok(v) => {
                    let _ = ready_tx.send(Ok(()));
                    v
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            while let Ok(data) = rx.recv() {
                match conversion.convert(&data) {
                    Ok(Some(frame)) => {
                        *state.latest.lock().unwrap_or_else(|e| e.into_inner()) = frame
                    }
                    Ok(None) => {}
                    Err(error) => {
                        eprintln!("Camera sample: {error}");
                        state.failed.store(true, Ordering::Release);
                        break;
                    }
                }
            }
        });
        let decoder = Self {
            sender: Some(tx),
            worker: Some(worker),
            shared,
        };
        ready_rx
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| "Camera decoder startup timed out")??;
        Ok(decoder)
    }
    pub fn push(&self, data: &[u8]) {
        if self
            .sender
            .as_ref()
            .is_none_or(|tx| tx.try_send(data.to_vec()).is_err())
        {
            // Never silently drop a predictive picture and continue with corrupt history.
            self.shared.failed.store(true, Ordering::Release);
        }
    }
}
impl Drop for Decoder {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_rgb_preserves_colors_orientation_and_rejects_partial_samples() {
        let mut converter = Conversion::new(7, true, 2, 2).unwrap();
        let data = [0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0];
        let pixels = converter.convert(&data).unwrap().unwrap();
        assert_eq!(&pixels[..3], &[255, 0, 0]);
        assert_eq!(&pixels[8..11], &[0, 0, 255]);
        assert!(converter.convert(&data[..15]).is_err());
    }
}
