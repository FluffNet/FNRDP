//! Immutable exported RGB images. Qt imports them on its render thread; CPU
//! pixels are downloaded only for screenshots or an incompatible renderer.
use std::{ffi::{c_char,c_void},os::fd::{FromRawFd,OwnedFd},ptr,sync::{Arc,OnceLock}};
use crate::host::desktop::dmabuf::Image;
static AVAILABLE:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);
pub fn available(value:bool){AVAILABLE.store(value,std::sync::atomic::Ordering::Release);}
pub fn enabled()->bool {
    match std::env::var("FNRDP_GPU_PRESENT").as_deref() {
        Ok("0")=>false,
        Ok("1")=>true,
        _=>AVAILABLE.load(std::sync::atomic::Ordering::Acquire),
    }
}
type Handle=*mut c_void;
type CreateImage=unsafe extern "C" fn(Handle,Handle,u32,Handle,*const i32)->Handle;
type DestroyImage=unsafe extern "C" fn(Handle,Handle)->u32;
type ImageTarget=unsafe extern "C" fn(u32,Handle);
unsafe extern "C" {
    fn eglGetProcAddress(name:*const c_char)->*const c_void;
    fn eglGetCurrentDisplay()->Handle;
    fn eglGetCurrentContext()->Handle;
    fn glGenTextures(count:i32,textures:*mut u32);
    fn glBindTexture(target:u32,texture:u32);
    fn glTexParameteri(target:u32,name:u32,value:i32);
    fn glDeleteTextures(count:i32,textures:*const u32);
    fn glGetError()->u32;
    fn glFlush();
    fn glFinish();
    fn poll(fds:*mut FencePoll,count:usize,timeout:i32)->i32;
}
#[repr(C)]
struct FencePoll {fd:i32,events:i16,revents:i16}
fn retire_completed_fences(fences: &mut Vec<OwnedFd>) {
    use std::os::fd::AsRawFd;
    fences.retain(|fence| {
        let mut descriptor = FencePoll { fd: fence.as_raw_fd(), events: 1, revents: 0 };
        // Zero-timeout collection only. Keep every pending/failed fence, just
        // as ready_for_reuse does, without changing its reuse decision.
        unsafe { poll(&mut descriptor, 1, 0) <= 0 || descriptor.revents & 1 == 0 }
    });
}
pub struct GpuImage {
    id:u64,
    pub image:Image,
    _fd:OwnedFd,
    pixels:OnceLock<Vec<u8>>,
    lifetime:Arc<()>,
    fences:std::sync::Mutex<Vec<OwnedFd>>,
    recyclable:std::sync::atomic::AtomicBool,
}
impl GpuImage {
    pub fn ready_for_reuse(&self)->bool {
        use std::os::fd::AsRawFd;
        if !self.recyclable.load(std::sync::atomic::Ordering::Acquire){return false;}
        let mut fences=self.fences.lock().unwrap();
        for fence in fences.iter() {
            let mut fd=FencePoll{fd:fence.as_raw_fd(),events:1,revents:0};
            if unsafe{poll(&mut fd,1,0)}<=0 || fd.revents&1==0 {return false;}
        }
        fences.clear();true
    }
    pub fn clear_cached_pixels(&mut self){self.pixels.take();}
    pub fn pixels(&self)->&[u8] {
        self.pixels.get_or_init(||crate::host::graphics::gpu::download_capture(&self.image))
    }
    /// Export completed immutable RGB storage.
    ///
    /// # Safety
    /// `display` and `context` must identify the current context owning
    /// `texture`. Its rendering must be complete before calling this method.
    pub unsafe fn export(display:Handle,context:Handle,texture:u32,width:u32,height:u32)->Option<Arc<Self>> {
        unsafe {
            let create=eglGetProcAddress(c"eglCreateImageKHR".as_ptr());
            let destroy=eglGetProcAddress(c"eglDestroyImageKHR".as_ptr());
            let query=eglGetProcAddress(c"eglExportDMABUFImageQueryMESA".as_ptr());
            let export=eglGetProcAddress(c"eglExportDMABUFImageMESA".as_ptr());
            if [create,destroy,query,export].iter().any(|p|p.is_null()){return None;}
            let create:CreateImage=std::mem::transmute(create);
            let destroy:DestroyImage=std::mem::transmute(destroy);
            let query:unsafe extern "C" fn(Handle,Handle,*mut i32,*mut i32,*mut u64)->u32=std::mem::transmute(query);
            let export:unsafe extern "C" fn(Handle,Handle,*mut i32,*mut i32,*mut i32)->u32=std::mem::transmute(export);
            let image=create(display,context,0x30b1,texture as usize as Handle,[0x30bc,0,0x30d2,1,0x3038].as_ptr());
            if image.is_null(){return None;}
            let (mut fourcc,mut planes)=(0,0);let mut modifiers=[0u64;4];
            if query(display,image,&mut fourcc,&mut planes,modifiers.as_mut_ptr())==0 || planes!=1 {
                destroy(display,image);return None;
            }
            let (mut fd,mut stride,mut offset)=(-1,0,0);
            let ok=export(display,image,&mut fd,&mut stride,&mut offset)!=0;
            destroy(display,image);
            if fd<0{return None;}
            let fd=OwnedFd::from_raw_fd(fd);
            if !ok || stride<i32::try_from(width.checked_mul(4)?).ok()? || offset<0 {return None;}
            use std::os::fd::AsRawFd;
            static NEXT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(1);
            Some(Arc::new(Self {id:NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed),image:Image {fd:fd.as_raw_fd(),offset:offset as u32,stride:stride as u32,width,height,modifier:modifiers[0],fourcc:fourcc as u32},_fd:fd,pixels:OnceLock::new(),lifetime:Arc::new(()),fences:std::sync::Mutex::new(Vec::new()),recyclable:std::sync::atomic::AtomicBool::new(true)}))
        }
    }
    /// Import into the caller's current Qt OpenGL render context.
    ///
    /// # Safety
    /// The caller must keep its EGL context current during this call and
    /// destroy the returned texture on the same render thread/context.
    pub unsafe fn import(self:&Arc<Self>)->Option<Texture> {
        unsafe {
            let display=eglGetCurrentDisplay();let context=eglGetCurrentContext();
            if display.is_null() || context.is_null(){return None;}
            if let Some(imported)=IMPORTS.with(|cache| {
                let mut cache=cache.borrow_mut();
                // Track source lifetime separately: a Weak<GpuImage> would
                // prevent Arc::get_mut from safely recycling an idle target.
                cache.retain(|(_,alive,texture)|texture.context!=context as usize || alive.strong_count()>0);
                cache.iter().find(|(id,_,texture)|*id==self.id && texture.context==context as usize).map(|(_,_,texture)|texture.clone())
            }) {
                return Some(Texture {texture:imported.texture,_imported:imported,_source:self.clone()});
            }
            let create=eglGetProcAddress(c"eglCreateImageKHR".as_ptr());
            let destroy=eglGetProcAddress(c"eglDestroyImageKHR".as_ptr());
            let target=eglGetProcAddress(c"glEGLImageTargetTexture2DOES".as_ptr());
            if [create,destroy,target].iter().any(|p|p.is_null()){return None;}
            let create:CreateImage=std::mem::transmute(create);
            let destroy:DestroyImage=std::mem::transmute(destroy);
            let target:ImageTarget=std::mem::transmute(target);
            let i=self.image;
            if i.width>i32::MAX as u32 || i.height>i32::MAX as u32 || i.stride>i32::MAX as u32 || i.offset>i32::MAX as u32 {return None;}
            let mut attributes=vec![0x3057,i.width as i32,0x3056,i.height as i32,0x3271,i.fourcc as i32,0x3272,i.fd,0x3273,i.offset as i32,0x3274,i.stride as i32];
            if i.modifier!=0 && i.modifier!=u64::MAX {attributes.extend([0x3443,i.modifier as i32,0x3444,(i.modifier>>32) as i32]);}
            attributes.push(0x3038);
            let image=create(display,ptr::null_mut(),0x3270,ptr::null_mut(),attributes.as_ptr());
            if image.is_null(){return None;}
            let mut texture=0;glGenTextures(1,&mut texture);glBindTexture(0x0de1,texture);
            glTexParameteri(0x0de1,0x2801,0x2600);glTexParameteri(0x0de1,0x2800,0x2600);
            glTexParameteri(0x0de1,0x2802,0x812f);glTexParameteri(0x0de1,0x2803,0x812f);
            target(0x0de1,image);
            let imported=Arc::new(Imported {texture,display:display as usize,context:context as usize,image:image as usize,destroy});
            if glGetError()!=0{return None;}
            IMPORTS.with(|cache| {
                let mut cache=cache.borrow_mut();cache.push((self.id,Arc::downgrade(&self.lifetime),imported.clone()));
                while cache.iter().filter(|(_,_,t)|t.context==context as usize).count()>32 {
                    let Some(index)=cache.iter().position(|(_,_,t)|t.context==context as usize && Arc::strong_count(t)==1) else{break;};
                    cache.remove(index);
                }
            });
            Some(Texture {texture,_imported:imported,_source:self.clone()})
        }
    }
}
type ImportCache=Vec<(u64,std::sync::Weak<()>,Arc<Imported>)>;
thread_local! {static IMPORTS:std::cell::RefCell<ImportCache>=const{std::cell::RefCell::new(Vec::new())};}
pub fn clear_current_cache() {
    let context=unsafe{eglGetCurrentContext()} as usize;
    IMPORTS.with(|cache|cache.borrow_mut().retain(|(_,_,t)|t.context!=context));
}
#[cfg(test)]
pub(crate) fn cached_import_count()->usize {
    let context=unsafe{eglGetCurrentContext()} as usize;
    IMPORTS.with(|cache|cache.borrow().iter().filter(|(_,_,t)|t.context==context).count())
}
pub struct Texture {pub texture:u32,_imported:Arc<Imported>,_source:Arc<GpuImage>}
impl Drop for Texture {
    fn drop(&mut self) {unsafe {
        // Releasing the CPU lease does not imply that Qt's GPU draw has
        // finished reading the storage. Export a read-completion fence before
        // returning this target to the producer's bounded pool.
        if eglGetCurrentContext() as usize!=self._imported.context {
            self._source.recyclable.store(false,std::sync::atomic::Ordering::Release);return;
        }
        let create=eglGetProcAddress(c"eglCreateSyncKHR".as_ptr());
        let destroy=eglGetProcAddress(c"eglDestroySyncKHR".as_ptr());
        let duplicate=eglGetProcAddress(c"eglDupNativeFenceFDANDROID".as_ptr());
        if [create,destroy,duplicate].iter().all(|p|!p.is_null()) {
            let create:unsafe extern "C" fn(Handle,u32,*const i32)->Handle=std::mem::transmute(create);
            let destroy:unsafe extern "C" fn(Handle,Handle)->u32=std::mem::transmute(destroy);
            let duplicate:unsafe extern "C" fn(Handle,Handle)->i32=std::mem::transmute(duplicate);
            let display=self._imported.display as Handle;
            let sync=create(display,0x3144,[0x3038].as_ptr());
            if !sync.is_null() {
                glFlush();let fd=duplicate(display,sync);destroy(display,sync);
                if fd>=0 {
                    let mut fences = self._source.fences.lock().unwrap();
                    retire_completed_fences(&mut fences);
                    fences.push(OwnedFd::from_raw_fd(fd));
                    return;
                }
            }
        }
        // Older EGL implementations retain a correct synchronous fallback.
        glFinish();
    }}
}
struct Imported {texture:u32,display:usize,context:usize,image:usize,destroy:DestroyImage}
impl Drop for Imported {
    fn drop(&mut self) {unsafe {
        if eglGetCurrentContext() as usize==self.context {glDeleteTextures(1,&self.texture);}
        (self.destroy)(self.display as Handle,self.image as Handle);
    }}
}

#[cfg(test)]
mod fence_cleanup_tests {
    use super::*;
    use std::{io::Write,os::{fd::AsRawFd,unix::net::UnixStream}};
    #[test]
    fn repeated_presentation_releases_completed_descriptors_but_keeps_pending_reads() {
        let (pending, mut signal) = UnixStream::pair().unwrap();
        let pending = OwnedFd::from(pending);
        let pending_id = pending.as_raw_fd();
        let mut fences = vec![pending];
        for _ in 0..2000 {
            let (completed, mut writer) = UnixStream::pair().unwrap();
            writer.write_all(&[1]).unwrap();
            retire_completed_fences(&mut fences);
            assert_eq!(fences.len(), 1);
            assert_eq!(fences[0].as_raw_fd(), pending_id);
            fences.push(completed.into());
        }
        // Completion, rather than an arbitrary count or timeout, releases it.
        signal.write_all(&[1]).unwrap();
        retire_completed_fences(&mut fences);
        assert!(fences.is_empty());
    }
}
