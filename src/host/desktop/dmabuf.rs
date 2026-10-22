//! Immutable PipeWire DMA-BUF sample lease. CPU mapping is deferred until a
//! compatibility encoder or screenshot actually needs it.
use std::{ffi::{c_void,CStr}, sync::OnceLock};
#[repr(C)]
struct PollFd{fd:i32,events:i16,revents:i16}
unsafe extern "C" {fn poll(fds:*mut PollFd,count:usize,timeout:i32)->i32;}
fn ready(fd:i32)->bool {
    let mut pollfd=PollFd{fd,events:1,revents:0};
    unsafe{poll(&mut pollfd,1,0)!=0}
}
pub(super) unsafe fn sample_ready(sample:*mut c_void)->bool {
    unsafe {
        let buffer=super::gst_sample_get_buffer(sample);
        if buffer.is_null() || gst_buffer_n_memory(buffer)!=1 {return true;}
        let memory=gst_buffer_peek_memory(buffer,0);
        if memory.is_null() || gst_is_dmabuf_memory(memory)==0 {return true;}
        ready(gst_dmabuf_memory_get_fd(memory))
    }
}
#[derive(Clone,Copy)]
pub struct Image {pub fd:i32,pub offset:u32,pub stride:u32,pub width:u32,pub height:u32,pub modifier:u64,pub fourcc:u32}
pub struct Frame {sample:usize,buffer:usize,pub image:Image,bytes:OnceLock<Vec<u8>>,pub source:Option<std::sync::Weak<super::feed::Feed>>}
#[link(name="gstallocators-1.0")]
unsafe extern "C" {fn gst_is_dmabuf_memory(memory:*mut c_void)->i32; fn gst_dmabuf_memory_get_fd(memory:*mut c_void)->i32;}
#[link(name="gstvideo-1.0")]
unsafe extern "C" {fn gst_buffer_get_video_meta(buffer:*mut c_void)->*const crate::rdp::abi::HostGstVideoMeta;}
unsafe extern "C" {
    fn gst_buffer_n_memory(buffer:*mut c_void)->u32;
    fn gst_buffer_peek_memory(buffer:*mut c_void,index:u32)->*mut c_void;
    fn gst_memory_get_sizes(memory:*mut c_void,offset:*mut usize,maxsize:*mut usize)->usize;
}
impl Frame {
    /// On success this takes the caller's sample reference. Only one-plane,
    /// XR24 is negotiated. A tiled image must be imported with its modifier;
    /// mapping tiled bytes as ordinary BGRx would corrupt the desktop.
    ///
    /// # Safety
    /// `sample` must own a live GStreamer sample reference containing `buffer`.
    /// The caller must release that reference only when this returns `None`.
    pub unsafe fn new(sample:*mut c_void,buffer:*mut c_void,width:u32,height:u32)->Option<Self>{
        unsafe {
            if gst_buffer_n_memory(buffer)!=1{return None;}
            let memory=gst_buffer_peek_memory(buffer,0);
            if memory.is_null() || gst_is_dmabuf_memory(memory)==0 {return None;}
            let caps=super::gst_sample_get_caps(sample);
            let structure=super::gst_caps_get_structure(caps,0);
            let format=super::gst_structure_get_string(structure,c"drm-format".as_ptr());
            if format.is_null(){return None;}
            let modifier=parse_format(CStr::from_ptr(format).to_str().ok()?)?;
            let meta=gst_buffer_get_video_meta(buffer).as_ref()?;
            let mut offset=0;let mut capacity=0;
            gst_memory_get_sizes(memory,&mut offset,&mut capacity);
            let stride=u32::try_from(meta.stride[0]).ok()?;
            let start=offset.checked_add(meta.offset[0])?;
            let end=start.checked_add((height.saturating_sub(1) as usize).checked_mul(stride as usize)?)?.checked_add(width as usize*4)?;
            let fd=gst_dmabuf_memory_get_fd(memory);
            if meta.n_planes!=1 || meta.width!=width || meta.height!=height || stride<width.checked_mul(4)? || end>capacity || fd<0 {return None;}
            if std::env::var("FNRDP_HOST_CAPTURE_DIAGNOSTIC").as_deref()==Ok("1") {
                use std::sync::atomic::{AtomicU64,Ordering};
                static COUNT:AtomicU64=AtomicU64::new(0);static PENDING:AtomicU64=AtomicU64::new(0);
                if !ready(fd){PENDING.fetch_add(1,Ordering::Relaxed);}
                let count=COUNT.fetch_add(1,Ordering::Relaxed)+1;
                if count%128==0 {eprintln!("Capture fences: {} of {count} selected images still await GPU writers",PENDING.load(Ordering::Relaxed));}
            }
            Some(Self{sample:sample as usize,buffer:buffer as usize,image:Image{fd,offset:u32::try_from(start).ok()?,stride,width,height,modifier,fourcc:0x34325258},bytes:OnceLock::new(),source:None})
        }
    }
    pub fn pixels(&self)->&[u8]{
        self.bytes.get_or_init(||unsafe {
            // A linear DMA-BUF can still live in discrete GPU memory. Reading
            // its CPU mapping byte by byte is much slower than a GPU transfer.
            let downloaded=crate::host::graphics::gpu::download_capture(&self.image);
            if downloaded.len()==self.image.width as usize*self.image.height as usize*4 {return downloaded;}
            if self.image.modifier!=0{return Vec::new();}
            let mut info=crate::rdp::abi::zero();
            if super::gst_buffer_map(self.buffer as *mut c_void,&mut info,1)==0{return Vec::new();}
            let image=self.image;
            let mut pixels=Vec::new();
            // GstBuffer's logical data starts at the memory offset, whereas
            // EGL imports the descriptor's absolute DMA-BUF offset.
            let meta=gst_buffer_get_video_meta(self.buffer as *mut c_void);
            if let Some(meta)=meta.as_ref() {
                let offset=meta.offset[0];
                let required=offset+(image.height as usize-1)*image.stride as usize+image.width as usize*4;
                if !info.data.is_null() && info.size>=required {
                    pixels.resize(image.width as usize*image.height as usize*4,0);
                    for y in 0..image.height as usize {
                        std::ptr::copy_nonoverlapping(info.data.add(offset+y*image.stride as usize),pixels.as_mut_ptr().add(y*image.width as usize*4),image.width as usize*4);
                    }
                }
            }
            super::gst_buffer_unmap(self.buffer as *mut c_void,&mut info);pixels
        })
    }
}
fn parse_format(value:&str)->Option<u64>{
    if value=="XR24" {return Some(0);}
    let suffix=value.strip_prefix("XR24:0x")?;
    if suffix.is_empty() || suffix.len()>16 {return None;}
    u64::from_str_radix(suffix,16).ok()
}
impl Drop for Frame {fn drop(&mut self){unsafe{super::gst_mini_object_unref(self.sample as *mut c_void);}}}
#[cfg(test)]
mod tests {
    #[test]
    fn capture_modifier_is_explicit_and_format_checked(){
        assert_eq!(super::parse_format("XR24"),Some(0));
        assert_eq!(super::parse_format("XR24:0x0100000000000002"),Some(0x0100000000000002));
        for bad in ["AR24","XR24:","XR24:0x","XR24:0x10000000000000000","XR24:0xINVALID"] {assert_eq!(super::parse_format(bad),None);}
    }
}
