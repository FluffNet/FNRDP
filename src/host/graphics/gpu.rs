//! Headless EGL conversion into VA-API-owned NV12 surfaces. The EGL context,
//! encoder and imported images belong to one encoding worker. No Qt context or
//! physical output is touched. Drivers without writable DMA-BUF planes retain
//! the CPU conversion path.
use super::*;
use std::ffi::{CString, c_void};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

type Handle = *mut c_void;
fn hardware_renderer(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    !name.is_empty() && !["llvmpipe", "softpipe", "swrast", "software",
        "swiftshader", "gdi generic", "lavapipe"].iter().any(|cpu| name.contains(cpu))
}
type ImageTarget = unsafe extern "C" fn(u32, Handle);
type CreateImage = unsafe extern "C" fn(Handle, Handle, u32, Handle, *const i32) -> Handle;
type DestroyImage = unsafe extern "C" fn(Handle, Handle) -> u32;
unsafe extern "C" {
    fn gbm_create_device(fd: i32) -> Handle;
    fn gbm_device_destroy(device: Handle);
    fn eglGetPlatformDisplay(platform: u32, native: Handle, attributes: *const isize) -> Handle;
    fn eglInitialize(display: Handle, major: *mut i32, minor: *mut i32) -> u32;
    fn eglBindAPI(api: u32) -> u32;
    fn eglChooseConfig(
        display: Handle,
        attributes: *const i32,
        configs: *mut Handle,
        size: i32,
        count: *mut i32,
    ) -> u32;
    fn eglCreateContext(
        display: Handle,
        config: Handle,
        share: Handle,
        attributes: *const i32,
    ) -> Handle;
    fn eglMakeCurrent(display: Handle, draw: Handle, read: Handle, context: Handle) -> u32;
    fn eglGetCurrentDisplay() -> Handle;
    fn eglGetCurrentContext() -> Handle;
    fn eglGetCurrentSurface(which: i32) -> Handle;
    fn eglQueryAPI() -> u32;
    fn eglDestroyContext(display: Handle, context: Handle) -> u32;
    fn eglTerminate(display: Handle) -> u32;
    fn eglGetProcAddress(name: *const c_char) -> *const c_void;
    fn glGenTextures(count: i32, textures: *mut u32);
    fn glDeleteTextures(count: i32, textures: *const u32);
    fn glBindTexture(target: u32, texture: u32);
    fn glTexParameteri(target: u32, name: u32, value: i32);
    fn glTexImage2D(
        target: u32,
        level: i32,
        internal: i32,
        w: i32,
        h: i32,
        border: i32,
        format: u32,
        kind: u32,
        data: *const c_void,
    );
    fn glTexSubImage2D(
        target: u32,
        level: i32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        format: u32,
        kind: u32,
        data: *const c_void,
    );
    fn glPixelStorei(name: u32, value: i32);
    fn glCreateShader(kind: u32) -> u32;
    fn glShaderSource(shader: u32, count: i32, sources: *const *const c_char, lengths: *const i32);
    fn glCompileShader(shader: u32);
    fn glGetShaderiv(shader: u32, name: u32, value: *mut i32);
    fn glGetShaderInfoLog(shader: u32, max: i32, length: *mut i32, log: *mut c_char);
    fn glDeleteShader(shader: u32);
    fn glCreateProgram() -> u32;
    fn glAttachShader(program: u32, shader: u32);
    fn glLinkProgram(program: u32);
    fn glGetProgramiv(program: u32, name: u32, value: *mut i32);
    fn glDeleteProgram(program: u32);
    fn glUseProgram(program: u32);
    fn glGetUniformLocation(program: u32, name: *const c_char) -> i32;
    fn glUniform1i(location: i32, value: i32);
    fn glUniform2i(location: i32, x: i32, y: i32);
    fn glGenVertexArrays(count: i32, arrays: *mut u32);
    fn glBindVertexArray(array: u32);
    fn glDeleteVertexArrays(count: i32, arrays: *const u32);
    fn glGenFramebuffers(count: i32, buffers: *mut u32);
    fn glBindFramebuffer(target: u32, buffer: u32);
    fn glFramebufferTexture2D(
        target: u32,
        attachment: u32,
        texture_target: u32,
        texture: u32,
        level: i32,
    );
    fn glCheckFramebufferStatus(target: u32) -> u32;
    fn glDeleteFramebuffers(count: i32, buffers: *const u32);
    fn glViewport(x: i32, y: i32, w: i32, h: i32);
    fn glDrawArrays(mode: u32, first: i32, count: i32);
    fn glBindImageTexture(unit:u32,texture:u32,level:i32,layered:u8,layer:i32,access:u32,format:u32);
    fn glDispatchCompute(x:u32,y:u32,z:u32);
    fn glMemoryBarrier(barriers:u32);
    fn glGetIntegerv(name:u32,value:*mut i32);
    fn glGetString(name:u32)->*const u8;
    fn glFinish();
    fn glActiveTexture(texture: u32);
    fn glReadPixels(x: i32, y: i32, w: i32, h: i32, format: u32, kind: u32, data: *mut c_void);
    fn glGetError() -> u32;
    fn vaExportSurfaceHandle(
        display: Handle,
        surface: u32,
        memory: u32,
        flags: u32,
        descriptor: *mut HostVaPrime,
    ) -> i32;
    fn vaSyncSurface(display: Handle, surface: u32) -> i32;
}
const TEXTURE: u32 = 0x0de1;
const FRAMEBUFFER: u32 = 0x8d40;

pub(super) struct ConvertedFrames(Vec<*mut HostAvFrame>);
/// Constructed only after detaching EGL from its previous thread. The new
/// owner attaches it before use and performs all subsequent GL work and drop.
pub(super) struct Detached(Converter);
unsafe impl Send for Detached {}
impl Detached {pub fn attach(self)->Option<Converter>{let converter=self.0;unsafe{(eglBindAPI(0x30a2)!=0 && converter.current()).then_some(converter)}}}
impl ConvertedFrames {
    pub fn frames(&self) -> &[*mut HostAvFrame] { &self.0 }
}
impl Drop for ConvertedFrames {
    fn drop(&mut self) {
        for frame in &mut self.0 { unsafe { encoder::av_frame_free(frame); } }
    }
}

// Integer full-range transform and stream layout match MS-RDPEGFX 3.3.8.3.3.
// The main chroma contains the average of each 2x2 block; the auxiliary image
// retains the other three samples. Clamp visible edges before coded padding.
const VERTEX: &str = "#version 330 core\nvoid main(){ vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2); gl_Position=vec4(p*2.0-1.0,0,1); }";
const FRAGMENT: &str = r#"#version 330 core
uniform sampler2D source;
uniform int desktop601;
uniform ivec2 visible;
uniform int codedWidth;
uniform int part;
uniform int plane;
out vec4 result;
ivec3 yuv(ivec2 p) {
    ivec3 bgr=ivec3(round(texelFetch(source,clamp(p,ivec2(0),visible-1),0).rgb*255.0));
    int b=bgr.r,g=bgr.g,r=bgr.b;
    if(desktop601!=0) return clamp(ivec3((19595*r+38470*g+7471*b+32768)>>16, ((-11059*r-21709*g+32768*b+32768)>>16)+128, ((32768*r-27439*g-5329*b+32768)>>16)+128),ivec3(0),ivec3(255));
    return ivec3((54*r+183*g+18*b)>>8, ((-29*r-99*g+128*b)>>8)+128, ((128*r-116*g-12*b)>>8)+128);
}
void main(){
    ivec2 p=ivec2(gl_FragCoord.xy);
    ivec2 value=ivec2(0);
    if(part==0){
        if(plane==0) value.x=yuv(p).x;
        else { ivec2 q=p*2; value=(yuv(q).yz+yuv(q+ivec2(1,0)).yz+yuv(q+ivec2(0,1)).yz+yuv(q+ivec2(1,1)).yz)/4; }
    } else if(plane==0){
        bool v=p.x>=codedWidth/2;
        value.x=yuv(ivec2((p.x-(v?codedWidth/2:0))*2+1,p.y))[v?2:1];
    } else {
        bool v=p.x>=codedWidth/4;
        int x=(p.x-(v?codedWidth/4:0))*4;
        value=ivec2(yuv(ivec2(x,p.y*2+1))[v?2:1],yuv(ivec2(x+2,p.y*2+1))[v?2:1]);
    }
    result=vec4(vec2(value)/255.0,0,1);
}"#;

// One invocation converts four by two source pixels, sharing their RGB reads
// and integer transforms across all four protocol planes. No atomic writes or
// cross-workgroup coordination is needed: every destination texel has one owner.
const COMPUTE:&str=r#"#version 430 core
layout(local_size_x=8,local_size_y=4) in;
uniform sampler2D source;
uniform int desktop601;
uniform ivec2 visible;
uniform ivec2 coded;
uniform int parts;
layout(r8,binding=0) writeonly uniform image2D mainY;
layout(rg8,binding=1) writeonly uniform image2D mainUV;
layout(r8,binding=2) writeonly uniform image2D auxY;
layout(rg8,binding=3) writeonly uniform image2D auxUV;
vec3 yuv(ivec2 p){
    vec3 bgr=round(texelFetch(source,clamp(p,ivec2(0),visible-1),0).rgb*255.0);
    if(desktop601!=0) return clamp(floor((vec3(dot(bgr,vec3(7471,38470,19595)),dot(bgr,vec3(32768,-21709,-11059)),dot(bgr,vec3(-5329,-27439,32768)))+32768.0)/65536.0)+vec3(0,128,128),vec3(0),vec3(255));
    // All products and sums are exact integers within float's 24-bit mantissa.
    // Division by 256 is exact; floor preserves signed arithmetic-shift rules.
    return floor(vec3(dot(bgr,vec3(18,183,54)),dot(bgr,vec3(128,-99,-29)),dot(bgr,vec3(-12,-116,128)))/256.0)+vec3(0,128,128);
}
vec4 one(float v){return vec4(v/255.0,0,0,1);}
vec4 pair(vec2 v){return vec4(v/255.0,0,1);}
void main(){
    ivec2 p=ivec2(gl_GlobalInvocationID.xy)*ivec2(4,2);
    if(any(greaterThanEqual(p,coded)))return;
    vec3 a=yuv(p),b=yuv(p+ivec2(1,0)),c=yuv(p+ivec2(2,0)),d=yuv(p+ivec2(3,0));
    vec3 e=yuv(p+ivec2(0,1)),f=yuv(p+ivec2(1,1)),g=yuv(p+ivec2(2,1)),h=yuv(p+ivec2(3,1));
    imageStore(mainY,p,one(a.x));imageStore(mainY,p+ivec2(1,0),one(b.x));
    imageStore(mainY,p+ivec2(2,0),one(c.x));imageStore(mainY,p+ivec2(3,0),one(d.x));
    imageStore(mainY,p+ivec2(0,1),one(e.x));imageStore(mainY,p+ivec2(1,1),one(f.x));
    imageStore(mainY,p+ivec2(2,1),one(g.x));imageStore(mainY,p+ivec2(3,1),one(h.x));
    imageStore(mainUV,p>>1,pair(floor((a.yz+b.yz+e.yz+f.yz)*0.25)));
    imageStore(mainUV,(p>>1)+ivec2(1,0),pair(floor((c.yz+d.yz+g.yz+h.yz)*0.25)));
    if(parts==1)return;
    ivec2 q=ivec2(p.x>>1,p.y);
    imageStore(auxY,q,one(b.y));imageStore(auxY,q+ivec2(1,0),one(d.y));
    imageStore(auxY,q+ivec2(0,1),one(f.y));imageStore(auxY,q+ivec2(1,1),one(h.y));
    q.x+=coded.x>>1;
    imageStore(auxY,q,one(b.z));imageStore(auxY,q+ivec2(1,0),one(d.z));
    imageStore(auxY,q+ivec2(0,1),one(f.z));imageStore(auxY,q+ivec2(1,1),one(h.z));
    imageStore(auxUV,ivec2(p.x>>2,p.y>>1),pair(vec2(e.y,g.y)));
    imageStore(auxUV,ivec2((p.x+coded.x)>>2,p.y>>1),pair(vec2(e.z,g.z)));
}"#;

// Optional four-byte views reduce typed byte stores on compatible tiled
// surfaces. Reference-pixel validation is required before enabling this path.
const PACKED_COMPUTE:&str=r#"#version 430 core
layout(local_size_x=4,local_size_y=4) in;
uniform sampler2D source;
uniform int desktop601;
uniform ivec2 visible;
uniform ivec2 coded;
uniform int parts;
layout(rgba8,binding=0) writeonly uniform image2D mainY;
layout(rgba8,binding=1) writeonly uniform image2D mainUV;
layout(rgba8,binding=2) writeonly uniform image2D auxY;
layout(rgba8,binding=3) writeonly uniform image2D auxUV;
vec3 yuv(ivec2 p){
    vec3 bgr=round(texelFetch(source,clamp(p,ivec2(0),visible-1),0).rgb*255.0);
    if(desktop601!=0) return clamp(floor((vec3(dot(bgr,vec3(7471,38470,19595)),dot(bgr,vec3(32768,-21709,-11059)),dot(bgr,vec3(-5329,-27439,32768)))+32768.0)/65536.0)+vec3(0,128,128),vec3(0),vec3(255));
    return floor(vec3(dot(bgr,vec3(18,183,54)),dot(bgr,vec3(128,-99,-29)),dot(bgr,vec3(-12,-116,128)))/256.0)+vec3(0,128,128);
}
void main(){
    ivec2 p=ivec2(gl_GlobalInvocationID.xy)*ivec2(8,2);
    if(any(greaterThanEqual(p,coded)))return;
    vec3 a=yuv(p),b=yuv(p+ivec2(1,0)),c=yuv(p+ivec2(2,0)),d=yuv(p+ivec2(3,0));
    vec3 e=yuv(p+ivec2(0,1)),f=yuv(p+ivec2(1,1)),g=yuv(p+ivec2(2,1)),h=yuv(p+ivec2(3,1));
    vec3 i=yuv(p+ivec2(4,0)),j=yuv(p+ivec2(5,0)),k=yuv(p+ivec2(6,0)),l=yuv(p+ivec2(7,0));
    vec3 m=yuv(p+ivec2(4,1)),n=yuv(p+ivec2(5,1)),o=yuv(p+ivec2(6,1)),q=yuv(p+ivec2(7,1));
    ivec2 y=ivec2(p.x/4,p.y),uv=ivec2(p.x/4,p.y/2),aux=ivec2(p.x/8,p.y);
    imageStore(mainY,y,vec4(a.x,b.x,c.x,d.x)/255.0);
    imageStore(mainY,y+ivec2(1,0),vec4(i.x,j.x,k.x,l.x)/255.0);
    imageStore(mainY,y+ivec2(0,1),vec4(e.x,f.x,g.x,h.x)/255.0);
    imageStore(mainY,y+ivec2(1,1),vec4(m.x,n.x,o.x,q.x)/255.0);
    imageStore(mainUV,uv,floor(vec4(a.yz+b.yz+e.yz+f.yz,c.yz+d.yz+g.yz+h.yz)*0.25)/255.0);
    imageStore(mainUV,uv+ivec2(1,0),floor(vec4(i.yz+j.yz+m.yz+n.yz,k.yz+l.yz+o.yz+q.yz)*0.25)/255.0);
    if(parts==1)return;
    imageStore(auxY,aux,vec4(b.y,d.y,j.y,l.y)/255.0);
    imageStore(auxY,aux+ivec2(0,1),vec4(f.y,h.y,n.y,q.y)/255.0);
    aux.x+=coded.x/8;
    imageStore(auxY,aux,vec4(b.z,d.z,j.z,l.z)/255.0);
    imageStore(auxY,aux+ivec2(0,1),vec4(f.z,h.z,n.z,q.z)/255.0);
    imageStore(auxUV,ivec2(p.x/8,p.y/2),vec4(e.y,g.y,m.y,o.y)/255.0);
    imageStore(auxUV,ivec2((p.x+coded.x)/8,p.y/2),vec4(e.z,g.z,m.z,o.z)/255.0);
}"#;

struct Target {
    surface: u32,
    part: Option<usize>,
    images: [Handle; 2],
    textures: [u32; 2],
    buffers: [u32; 2],
    // Exported descriptor ownership is explicit and bounded by the frame pool.
    _fds: Vec<OwnedFd>,
}
struct PresentTarget {texture:u32,image:std::sync::Arc<crate::gpu_image::GpuImage>}
pub(crate) struct Converter {
    hardware: bool,
    desktop601: bool,
    display: Handle,
    context: Handle,
    gbm: Handle,
    _fd: std::fs::File,
    va: Handle,
    texture: u32,
    source_texture:std::cell::Cell<u32>,
    capture_texture:u32,
    capture_image:Handle,
    program: u32,
    compute:u32,
    packed:bool,
    conditional_stores:bool,
    retained_frames:u64,
    compute_times:[std::time::Duration;2],
    compute_count:u32,
    compute_started:std::time::Instant,
    vao: u32,
    width: u32,
    height: u32,
    create_image: CreateImage,
    destroy_image: DestroyImage,
    image_target: ImageTarget,
    targets: Vec<Target>,
    readback_buffer: u32,
    presentation_targets:Vec<PresentTarget>,
}
impl Converter {
    pub fn hardware(&self) -> bool { self.hardware }
    pub(super) fn cached_surfaces(&self) -> usize { self.targets.len() }
    pub(super) fn set_desktop601(&mut self) {
        self.desktop601 = true;
        for target in &mut self.targets { target.part = None; }
    }
    pub(super) fn detach(self)->Option<Detached>{unsafe{(eglMakeCurrent(self.display,ptr::null_mut(),ptr::null_mut(),ptr::null_mut())!=0).then_some(Detached(self))}}
    #[cfg(test)]
    pub(super) fn compute_conversion(&self)->bool{self.compute!=0}
    #[cfg(test)]
    pub(super) fn retained_frames(&self)->u64{self.retained_frames}
    #[cfg(test)]
    pub(super) unsafe fn convert_complete(&mut self,frames:*mut HostAvBuffer,count:usize)->Option<ConvertedFrames>{unsafe{self.convert_compute(frames,count,false)}}
    pub unsafe fn new(
        device: *mut HostAvBuffer,
        node: &std::path::Path,
        w: u32,
        h: u32,
        coded_width: u32,
    ) -> Option<Self> {
        unsafe {
            let mut converter=Self::new_program(device,node,w,h,coded_width,FRAGMENT)?;
            if !converter.hardware() { return None; }
            converter.packed=std::env::var("FNRDP_HOST_PACKED_CONVERSION").as_deref()==Ok("1");
            converter.conditional_stores=std::env::var("FNRDP_HOST_CONDITIONAL_STORES").as_deref()!=Ok("0");
            if std::env::var("FNRDP_HOST_COMPUTE").as_deref()!=Ok("0") {
                converter.initialize_compute();
                if converter.compute==0 && converter.conditional_stores {
                    converter.conditional_stores=false;converter.initialize_compute();
                }
            }
            if converter.compute==0 {converter.conditional_stores=false;}
            Some(converter)
        }
    }
    /// Shared headless EGL/device ownership for decoder reconstruction. The
    /// supplied shader is embedded Rust source, never network-provided code.
    pub unsafe fn new_program(
        device: *mut HostAvBuffer,
        node: &std::path::Path,
        w: u32,
        h: u32,
        coded_width: u32,
        fragment_source: &str,
    ) -> Option<Self> {
        unsafe {
            let fd = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(node)
                .ok()?;
            let gbm = gbm_create_device(fd.as_raw_fd());
            if gbm.is_null() {
                return None;
            }
            let display = eglGetPlatformDisplay(0x31d7, gbm, ptr::null());
            let load = |name: &std::ffi::CStr| {
                let p = eglGetProcAddress(name.as_ptr());
                if p.is_null() { None } else { Some(p) }
            };
            let Some(create) = load(c"eglCreateImageKHR") else {
                gbm_device_destroy(gbm);
                return None;
            };
            let Some(destroy) = load(c"eglDestroyImageKHR") else {
                gbm_device_destroy(gbm);
                return None;
            };
            let Some(target) = load(c"glEGLImageTargetTexture2DOES") else {
                gbm_device_destroy(gbm);
                return None;
            };
            let va = if device.is_null() {ptr::null_mut()}else {
                let dev = &*(*device).data.cast::<HostAvDevice>();
                (*dev.hwctx.cast::<HostVaDevice>()).display
            };
            let mut c = Self {
                hardware: false,
                display,
                context: ptr::null_mut(),
                gbm,
                _fd: fd,
                va,
                texture: 0,
                source_texture:std::cell::Cell::new(0),
                capture_texture:0,
                capture_image:ptr::null_mut(),
                program: 0,
                compute:0,
                packed:false,
                conditional_stores:false,
                retained_frames:0,
                desktop601:false,
                compute_times:[std::time::Duration::ZERO;2],
                compute_count:0,
                compute_started:std::time::Instant::now(),
                vao: 0,
                width: w,
                height: h,
                create_image: std::mem::transmute::<*const c_void, CreateImage>(create),
                destroy_image: std::mem::transmute::<*const c_void, DestroyImage>(destroy),
                image_target: std::mem::transmute::<*const c_void, ImageTarget>(target),
                targets: Vec::new(),
                readback_buffer: 0,
                presentation_targets:Vec::new(),
            };
            let mut config = ptr::null_mut();
            let mut count = 0;
            if display.is_null()
                || eglInitialize(display, ptr::null_mut(), ptr::null_mut()) == 0
                || eglBindAPI(0x30a2) == 0
                || eglChooseConfig(
                    display,
                    [0x3040, 8, 0x3033, 0, 0x3038].as_ptr(),
                    &mut config,
                    1,
                    &mut count,
                ) == 0
                || count == 0
            {
                return None;
            }
            c.context = eglCreateContext(
                display,
                config,
                ptr::null_mut(),
                [0x3098, 4, 0x30fb, 3, 0x3038].as_ptr(),
            );
            if c.context.is_null() {
                c.context=eglCreateContext(display,config,ptr::null_mut(),[0x3098,3,0x30fb,3,0x3038].as_ptr());
            }
            if c.context.is_null() || !c.current() {
                return None;
            }
            let renderer=glGetString(0x1f01);
            // A working EGL context may still run shaders on the CPU. Do not
            // advertise that as GPU color conversion or reconstruction.
            if !renderer.is_null() {
                let renderer = std::ffi::CStr::from_ptr(renderer.cast()).to_string_lossy();
                eprintln!("Headless conversion renderer: {renderer}");
                c.hardware = hardware_renderer(&renderer);
            }
            let vertex = compile(0x8b31, VERTEX)?;
            let fragment = compile(0x8b30, fragment_source)?;
            c.program = glCreateProgram();
            glAttachShader(c.program, vertex);
            glAttachShader(c.program, fragment);
            glLinkProgram(c.program);
            glDeleteShader(vertex);
            glDeleteShader(fragment);
            let mut ok = 0;
            glGetProgramiv(c.program, 0x8b82, &mut ok);
            if ok == 0 {
                return None;
            }
            glUseProgram(c.program);
            glUniform1i(glGetUniformLocation(c.program, c"source".as_ptr()), 0);
            glUniform2i(
                glGetUniformLocation(c.program, c"visible".as_ptr()),
                w as i32,
                h as i32,
            );
            glUniform1i(
                glGetUniformLocation(c.program, c"codedWidth".as_ptr()),
                coded_width as i32,
            );
            glGenVertexArrays(1, &mut c.vao);
            glBindVertexArray(c.vao);
            glGenTextures(1, &mut c.texture);
            c.source_texture.set(c.texture);
            texture(c.texture);
            glTexImage2D(
                TEXTURE,
                0,
                0x8058,
                w as i32,
                h as i32,
                0,
                0x1908,
                0x1401,
                ptr::null(),
            );
            if glGetError() != 0 {
                return None;
            }
            Some(c)
        }
    }
    unsafe fn current(&self) -> bool {
        unsafe { eglMakeCurrent(self.display, ptr::null_mut(), ptr::null_mut(), self.context) != 0 }
    }
    /// Upload RGB once, independently of the number of AVC444 coded pictures.
    pub unsafe fn upload(&self, pixels: &[u8]) -> bool {
        unsafe {
            if pixels.len() != (self.width * self.height * 4) as usize || !self.current() {
                return false;
            }
            texture(self.texture);
            self.source_texture.set(self.texture);
            glPixelStorei(0x0cf5, 4);
            glTexSubImage2D(
                TEXTURE,
                0,
                0,
                0,
                self.width as i32,
                self.height as i32,
                0x1908,
                0x1401,
                pixels.as_ptr().cast(),
            );
            glGetError() == 0
        }
    }
    pub unsafe fn import_capture(&mut self, image:&crate::host::desktop::dmabuf::Image)->bool {
        unsafe {
            if image.width!=self.width || image.height!=self.height || image.offset>i32::MAX as u32 || image.stride>i32::MAX as u32 || !self.current(){return false;}
            // Import the modifier negotiated by PipeWire; tiled bytes must
            // never be interpreted as a linear texture.
            let mut attributes=vec![0x3057,image.width as i32,0x3056,image.height as i32,0x3271,image.fourcc as i32,0x3272,image.fd,0x3273,image.offset as i32,0x3274,image.stride as i32];
            if image.modifier!=0 && image.modifier!=u64::MAX {attributes.extend([0x3443,image.modifier as i32,0x3444,(image.modifier>>32) as i32]);}
            attributes.push(0x3038);
            let imported=(self.create_image)(self.display,ptr::null_mut(),0x3270,ptr::null_mut(),attributes.as_ptr());
            if imported.is_null(){return false;}
            if self.capture_texture==0 {glGenTextures(1,&mut self.capture_texture);}
            texture(self.capture_texture);
            (self.image_target)(TEXTURE,imported);
            // CPU RGB uploads contain BGR bytes in an RGBA texture. Match that
            // shader convention when importing a natively interpreted XR24 image.
            glTexParameteri(TEXTURE,0x8e42,0x1905);
            glTexParameteri(TEXTURE,0x8e44,0x1903);
            if glGetError()!=0 {(self.destroy_image)(self.display,imported);return false;}
            if !self.capture_image.is_null(){(self.destroy_image)(self.display,self.capture_image);}
            self.capture_image=imported;self.source_texture.set(self.capture_texture);true
        }
    }
    unsafe fn read_capture(&mut self,image:&crate::host::desktop::dmabuf::Image)->Option<Vec<u8>> {
        unsafe {
            if !self.import_capture(image){return None;}
            if self.readback_buffer==0 {glGenFramebuffers(1,&mut self.readback_buffer);}
            glBindFramebuffer(FRAMEBUFFER,self.readback_buffer);
            glFramebufferTexture2D(FRAMEBUFFER,0x8ce0,TEXTURE,self.capture_texture,0);
            if glCheckFramebufferStatus(FRAMEBUFFER)!=0x8cd5{return None;}
            let mut pixels=vec![0;image.width as usize*image.height as usize*4];
            glReadPixels(0,0,image.width as i32,image.height as i32,0x80e1,0x1401,pixels.as_mut_ptr().cast());
            (glGetError()==0).then_some(pixels)
        }
    }
    pub unsafe fn convert(
        &mut self,
        frames: *mut HostAvBuffer,
        part: usize,
    ) -> Option<*mut HostAvFrame> {
        unsafe {
            if self.packed {
                let mut pictures=self.convert_images(frames,2)?;
                return (part<pictures.0.len()).then(||pictures.0.remove(part));
            }
            self.convert_part(frames, part, true)
        }
    }
    /// Both AVC444 pictures use the same RGB texture. Queue their conversion
    /// together and synchronize once before handing either surface to VA-API.
    pub(super) unsafe fn convert_images(&mut self, frames: *mut HostAvBuffer, count: usize) -> Option<ConvertedFrames> {
        unsafe {
            while (1..=2).contains(&count) && self.compute!=0 {
                if let Some(result)=self.convert_compute(frames,count,true){return Some(result);}
                glFinish();for _ in 0..16 {if glGetError()==0 {break;}}
                glDeleteProgram(self.compute);self.compute=0;
                for mut target in std::mem::take(&mut self.targets){self.destroy_target(&mut target);}
                if self.packed {
                    eprintln!("Packed GPU views unavailable; retrying native byte planes");
                    self.packed=false;
                } else if self.conditional_stores {
                    eprintln!("Retained GPU conversion unavailable; retrying complete GPU writes");
                    self.conditional_stores=false;
                } else {
                    eprintln!("GPU compute conversion unavailable; retaining fragment conversion");
                    break;
                }
                self.initialize_compute();
            }
            if self.packed {
                for mut target in std::mem::take(&mut self.targets){self.destroy_target(&mut target);}
                self.packed=false;
            }
            self.conditional_stores=false; // Fragment conversion never reads prior output.
            let mut result = ConvertedFrames(Vec::with_capacity(count));
            for part in 0..count { result.0.push(self.convert_part(frames, part, false)?); }
            glFinish();
            (glGetError() == 0).then_some(result)
        }
    }
    unsafe fn convert_part(
        &mut self,
        frames: *mut HostAvBuffer,
        part: usize,
        finish: bool,
    ) -> Option<*mut HostAvFrame> {
        unsafe {
            let (frame,index)=self.allocate_target(frames)?;
            glUseProgram(self.program);
            glUniform1i(glGetUniformLocation(self.program,c"desktop601".as_ptr()),i32::from(self.desktop601));
            glBindVertexArray(self.vao);
            texture(self.source_texture.get());
            glUniform1i(
                glGetUniformLocation(self.program, c"part".as_ptr()),
                part as i32,
            );
            let target = &self.targets[index];
            for plane in 0..2 {
                glUniform1i(
                    glGetUniformLocation(self.program, c"plane".as_ptr()),
                    plane as i32,
                );
                glBindFramebuffer(FRAMEBUFFER, target.buffers[plane]);
                glViewport(
                    0,
                    0,
                    (*frame).width / (plane as i32 + 1),
                    (*frame).height / (plane as i32 + 1),
                );
                glDrawArrays(4, 0, 3);
            }
            // VA-API export has no implicit GL/VA synchronization contract.
            // Finish before encoding, as required by vaExportSurfaceHandle.
            if finish { glFinish(); }
            if glGetError() != 0 {
                let mut frame = frame;
                encoder::av_frame_free(&mut frame);
                return None;
            }
            self.targets[index].part=Some(part);
            Some(frame)
        }
    }
    unsafe fn allocate_target(&mut self,frames:*mut HostAvBuffer)->Option<(*mut HostAvFrame,usize)> {
        unsafe {
            // Reuse the bounded FFmpeg pool. Sync before rewriting a picture
            // still referenced by the encoder (which may retain reference frames).
            // AVFrame refcounts are handled by the codec; writable storage must
            // instead come from the FFmpeg pool for every submission.
            let frame = encoder::av_frame_alloc();
            if frame.is_null() {
                return None;
            }
            if encoder::av_hwframe_get_buffer(frames, frame, 0) < 0 {
                let mut f = frame;
                encoder::av_frame_free(&mut f);
                return None;
            }
            let surface = (*frame).data[3] as usize as u32;
            // READ_WRITE exports also need the VA writer complete before the
            // exported storage is inspected by another API.
            if vaSyncSurface(self.va, surface) != 0 {
                let mut frame = frame;
                encoder::av_frame_free(&mut frame);
                return None;
            }
            let found = self.targets.iter().position(|t| t.surface == surface);
            let index = if let Some(i) = found {
                i
            } else {
                let Some(t) = self.import(frame, true) else {
                    let mut f = frame;
                    encoder::av_frame_free(&mut f);
                    return None;
                };
                self.targets.push(t);
                self.targets.len() - 1
            };
            Some((frame,index))
        }
    }
    unsafe fn initialize_compute(&mut self) {
        unsafe {
            let (mut major,mut minor)=(0,0);
            glGetIntegerv(0x821b,&mut major);glGetIntegerv(0x821c,&mut minor);
            if (major,minor)<(4,3) {return;}
            let source=if self.packed{PACKED_COMPUTE}else{COMPUTE};
            let source=if self.conditional_stores {
                // Compare normalized byte values with a half-byte threshold.
                // This retains byte-identical output without integer conversions.
                // Each invocation owns its output texels, so no atomics or
                // inter-workgroup synchronization are needed.
                let source=source.replace("writeonly ","").replace("imageStore(","STORE(");
                source.replacen('\n',"\nuniform int retain;\n#define STORE(img,coord,value) { ivec2 storeAt=(coord); vec4 storeValue=(value); if(retain==0 || any(greaterThan(abs(imageLoad(img,storeAt)-storeValue),vec4(0.5/255.0)))) imageStore(img,storeAt,storeValue); }\n",1)
            } else {source.to_owned()};
            let Some(shader)=compile(0x91b9,&source) else{return;};
            let program=glCreateProgram();glAttachShader(program,shader);glLinkProgram(program);glDeleteShader(shader);
            let mut ok=0;glGetProgramiv(program,0x8b82,&mut ok);
            if ok==0 {glDeleteProgram(program);return;}
            self.compute=program;
            eprintln!("Single-pass GPU compute color conversion available");
            if self.conditional_stores {eprintln!("GPU conversion compares and retains unchanged output texels");}
        }
    }
    unsafe fn convert_compute(&mut self,frames:*mut HostAvBuffer,count:usize,allow_retain:bool)->Option<ConvertedFrames> {
        unsafe {
            let allocation=std::time::Instant::now();
            let mut result=ConvertedFrames(Vec::with_capacity(count));let mut indices=vec![0;count];
            for index in &mut indices {let (frame,target)=self.allocate_target(frames)?;result.0.push(frame);*index=target;}
            if self.conditional_stores && count==2 {
                // A pool may return the two surfaces in reverse release order.
                // Keep brightness/color roles where possible to avoid replacing
                // otherwise unchanged bytes with the other stream's layout.
                let roles=[self.targets[indices[0]].part,self.targets[indices[1]].part];
                let direct=usize::from(roles[0]==Some(0))+usize::from(roles[1]==Some(1));
                let reversed=usize::from(roles[1]==Some(0))+usize::from(roles[0]==Some(1));
                if reversed>direct {indices.swap(0,1);result.0.swap(0,1);}
            }
            let retain=allow_retain && self.conditional_stores && indices.iter().enumerate().all(|(part,&index)|self.targets[index].part==Some(part));
            self.compute_times[0]+=allocation.elapsed();
            let dispatch=std::time::Instant::now();
            glUseProgram(self.compute);
            glUniform1i(glGetUniformLocation(self.compute,c"desktop601".as_ptr()),i32::from(self.desktop601));texture(self.source_texture.get());
            glUniform1i(glGetUniformLocation(self.compute,c"source".as_ptr()),0);
            glUniform2i(glGetUniformLocation(self.compute,c"visible".as_ptr()),self.width as i32,self.height as i32);
            let (w,h)=((*result.0[0]).width,(*result.0[0]).height);
            glUniform2i(glGetUniformLocation(self.compute,c"coded".as_ptr()),w,h);
            glUniform1i(glGetUniformLocation(self.compute,c"parts".as_ptr()),count as i32);
            glUniform1i(glGetUniformLocation(self.compute,c"retain".as_ptr()),i32::from(retain));
            for (part,&index) in indices.iter().enumerate() {
                for plane in 0..2 {glBindImageTexture((part*2+plane) as u32,self.targets[index].textures[plane],0,0,0,if self.conditional_stores{0x88ba}else{0x88b9},if self.packed {0x8058}else if plane==0 {0x8229}else{0x822b});}
            }
            if count==1 {for unit in 2..4 {glBindImageTexture(unit,0,0,0,0,0x88b9,0x8229);}}
            glDispatchCompute(if self.packed{(w as u32/8).div_ceil(4)}else{(w as u32/4).div_ceil(8)},(h as u32/2).div_ceil(4),1);
            glMemoryBarrier(0x20);glFinish();
            self.compute_times[1]+=dispatch.elapsed();self.compute_count+=1;
            if self.compute_started.elapsed()>=std::time::Duration::from_secs(5) {
                let times=self.compute_times.map(|v|v.as_secs_f64()*1000.0/f64::from(self.compute_count));
                eprintln!("Compute conversion stages: surface acquisition {:.2} ms, GPU dispatch/fence {:.2} ms",times[0],times[1]);
                if self.conditional_stores {eprintln!("Conditional GPU conversion: {} batches reused initialized surfaces",self.retained_frames);}
                self.compute_times=[std::time::Duration::ZERO;2];self.compute_count=0;self.compute_started=std::time::Instant::now();
            }
            if glGetError()!=0{return None;}
            for (part,index) in indices.into_iter().enumerate(){self.targets[index].part=Some(part);}
            if retain {self.retained_frames+=1;}
            Some(result)
        }
    }
    /// Reconstruct both decoded NV12 pictures on the GPU, then read one BGRx
    /// image. Never download two YUV images or deinterleave chroma on the CPU.
    pub unsafe fn reconstruct(
        &mut self,
        main: *mut HostAvFrame,
        aux: *mut HostAvFrame,
        pixels: &mut [u8],
    ) -> bool {
        unsafe {
            if pixels.len() < (self.width * self.height * 4) as usize || !self.current() {
                return false;
            }
            if !self.render_decoded(main,aux,self.texture,false){return false;}
            glPixelStorei(0x0d05,4);
            glReadPixels(0,0,self.width as i32,self.height as i32,0x1908,0x1401,pixels.as_mut_ptr().cast());
            glGetError()==0
        }
    }
    pub unsafe fn reconstruct_gpu(&mut self,main:*mut HostAvFrame,aux:*mut HostAvFrame)->Option<std::sync::Arc<crate::gpu_image::GpuImage>> {
        unsafe {
            if !self.current(){return None;}
            let index=if let Some(index)=self.presentation_targets.iter().position(|t|std::sync::Arc::strong_count(&t.image)==1 && t.image.ready_for_reuse()) {index}else{
                if self.presentation_targets.len()>=6 {return None;}
                let mut target=0;glGenTextures(1,&mut target);texture(target);
                glTexImage2D(TEXTURE,0,0x8058,self.width as i32,self.height as i32,0,0x1908,0x1401,ptr::null());
                glFinish();
                let Some(image)=crate::gpu_image::GpuImage::export(self.display,self.context,target,self.width,self.height) else{glDeleteTextures(1,&target);return None;};
                self.presentation_targets.push(PresentTarget{texture:target,image});self.presentation_targets.len()-1
            };
            let target=&mut self.presentation_targets[index];
            // Reuse storage only after snapshots, Qt textures and screenshots
            // have all released it. Never overwrite a published frame.
            std::sync::Arc::get_mut(&mut target.image)?.clear_cached_pixels();
            let texture=target.texture;
            if !self.render_decoded(main,aux,texture,true){return None;}
            glFinish();
            Some(self.presentation_targets[index].image.clone())
        }
    }
    unsafe fn render_decoded(&mut self,main:*mut HostAvFrame,aux:*mut HostAvFrame,target:u32,rgba:bool)->bool {
        unsafe {
            if !self.current(){return false;}
            let mut indices = [0; 2];
            let sync_started=std::time::Instant::now();
            for (part, frame) in [main, aux].into_iter().enumerate() {
                let surface = (*frame).data[3] as usize as u32;
                if vaSyncSurface(self.va, surface) != 0 {
                    return false;
                }
                let index = if let Some(i) = self.targets.iter().position(|t| t.surface == surface)
                {
                    i
                } else {
                    if self.targets.len() >= 128 {
                        return false;
                    }
                    let Some(target) = self.import(frame, false) else {
                        return false;
                    };
                    self.targets.push(target);
                    self.targets.len() - 1
                };
                indices[part] = index;
            }
            let sync_time=sync_started.elapsed();
            let reconstruction_started=std::time::Instant::now();
            glUseProgram(self.program);
            glUniform1i(glGetUniformLocation(self.program,c"desktop601".as_ptr()),i32::from(self.desktop601));
            glUniform1i(glGetUniformLocation(self.program,c"nativeRgba".as_ptr()),i32::from(rgba));
            glBindVertexArray(self.vao);
            for (unit, name) in [c"mainY", c"mainUV", c"auxY", c"auxUV"].iter().enumerate() {
                glActiveTexture(0x84c0 + unit as u32);
                texture(self.targets[indices[unit / 2]].textures[unit % 2]);
                glUniform1i(
                    glGetUniformLocation(self.program, name.as_ptr()),
                    unit as i32,
                );
            }
            if self.readback_buffer == 0 {
                glGenFramebuffers(1, &mut self.readback_buffer);
                glBindFramebuffer(FRAMEBUFFER, self.readback_buffer);
            } else {
                glBindFramebuffer(FRAMEBUFFER, self.readback_buffer);
            }
            glFramebufferTexture2D(FRAMEBUFFER,0x8ce0,TEXTURE,target,0);
            if glCheckFramebufferStatus(FRAMEBUFFER) != 0x8cd5 {
                return false;
            }
            glViewport(0, 0, self.width as i32, self.height as i32);
            glDrawArrays(4, 0, 3);
            let ok = glGetError() == 0;
            glActiveTexture(0x84c0);
            if std::env::var("FNRDP_DECODE_TRACE").as_deref()==Ok("1") {
                self.compute_times[0]+=sync_time;self.compute_times[1]+=reconstruction_started.elapsed();self.compute_count+=1;
                if self.compute_started.elapsed()>=std::time::Duration::from_secs(5) {
                    let times=self.compute_times.map(|v|v.as_secs_f64()*1000.0/f64::from(self.compute_count));
                    eprintln!("GPU decode reconstruction: synchronization {:.2} ms, draw submission {:.2} ms",times[0],times[1]);
                    self.compute_times=[std::time::Duration::ZERO;2];self.compute_count=0;self.compute_started=std::time::Instant::now();
                }
            }
            ok
        }
    }
    unsafe fn import(&self, frame: *mut HostAvFrame, writable: bool) -> Option<Target> {
        unsafe {
            let mut desc: HostVaPrime = zero();
            if vaExportSurfaceHandle(
                self.va,
                (*frame).data[3] as usize as u32,
                0x40000000,
                if writable { if self.conditional_stores {7}else{6} } else { 5 },
                &mut desc,
            ) != 0
            {
                return None;
            }
            let fds = desc
                .objects
                .iter()
                .take(desc.num_objects.min(4) as usize)
                .map(|o| OwnedFd::from_raw_fd(o.fd))
                .collect::<Vec<_>>();
            if std::env::var("FNRDP_HOST_TRACE_IMPORT").as_deref()==Ok("1") {
                use std::os::unix::fs::MetadataExt;
                let objects=fds.iter().filter_map(|fd|std::fs::metadata(format!("/proc/self/fd/{}",fd.as_raw_fd())).ok().map(|m|m.ino())).collect::<Vec<_>>();
                eprintln!("GPU shared surface {}: memory objects {objects:?}",(*frame).data[3] as usize as u32);
            }
            if desc.num_objects > 4 || desc.num_layers != 2 {
                return None;
            }
            let mut target = Target {
                surface: 0,
                part: None,
                images: [ptr::null_mut(); 2],
                textures: [0; 2],
                buffers: [0; 2],
                _fds: fds,
            };
            glGenTextures(2, target.textures.as_mut_ptr());
            if writable {
                glGenFramebuffers(2, target.buffers.as_mut_ptr());
            }
            let mut ok = true;
            for plane in 0..2 {
                let l = &desc.layers[plane];
                if l.num_planes != 1 || l.object_index[0] >= desc.num_objects {
                    ok = false;
                    break;
                }
                let o = &desc.objects[l.object_index[0] as usize];
                // Reinterpreting four byte-wide texels as one RGBA texel is
                // valid only when addressing is byte-based. Other modifiers
                // can depend on pixel format/bpp even if EGL accepts the view.
                if writable && self.packed && !packed_modifier(o.drm_format_modifier) {
                    ok=false;break;
                }
                let attrs = [
                    0x3057,
                    if writable && self.packed {(*frame).width/4}else{(*frame).width / (plane as i32 + 1)},
                    0x3056,
                    (*frame).height / (plane as i32 + 1),
                    0x3271,
                    if writable && self.packed {0x34324241}else{l.drm_format as i32},
                    0x3272,
                    o.fd,
                    0x3273,
                    l.offset[0] as i32,
                    0x3274,
                    l.pitch[0] as i32,
                    0x3443,
                    o.drm_format_modifier as i32,
                    0x3444,
                    (o.drm_format_modifier >> 32) as i32,
                    0x3038,
                ];
                let image = (self.create_image)(
                    self.display,
                    ptr::null_mut(),
                    0x3270,
                    ptr::null_mut(),
                    attrs.as_ptr(),
                );
                if image.is_null() {
                    ok = false;
                    break;
                }
                target.images[plane] = image;
                texture(target.textures[plane]);
                (self.image_target)(TEXTURE, image);
                if writable {
                    glBindFramebuffer(FRAMEBUFFER, target.buffers[plane]);
                    glFramebufferTexture2D(FRAMEBUFFER, 0x8ce0, TEXTURE, target.textures[plane], 0);
                }
                if (writable && glCheckFramebufferStatus(FRAMEBUFFER) != 0x8cd5)
                    || glGetError() != 0
                {
                    ok = false;
                    break;
                }
            }
            if !ok {
                self.destroy_target(&mut target);
                return None;
            }
            target.surface = (*frame).data[3] as usize as u32;
            Some(target)
        }
    }
    unsafe fn destroy_target(&self, t: &mut Target) {
        unsafe {
            glDeleteFramebuffers(2, t.buffers.as_ptr());
            glDeleteTextures(2, t.textures.as_ptr());
            for image in t.images {
                if !image.is_null() {
                    (self.destroy_image)(self.display, image);
                }
            }
        }
    }
}
/// Compatibility handover and screenshots may request CPU pixels from a tiled
/// capture. Detile through EGL instead of exposing tiled storage as BGRx.
pub(crate) fn download_capture(image:&crate::host::desktop::dmabuf::Image)->Vec<u8> {
    // Screenshots can be requested by a thread that already owns a Qt or
    // decoder context. A cached reader must not leave that context displaced.
    let _context = CurrentContext::save();
    thread_local! {static READER:std::cell::RefCell<Option<Converter>>=const {std::cell::RefCell::new(None)};}
    READER.with(|slot| {
        let mut cached=slot.borrow_mut();
        if let Some(converter)=cached.as_mut()
            && (converter.width,converter.height)==(image.width,image.height)
            && let Some(pixels)=unsafe{converter.read_capture(image)} {return pixels;}
        cached.take();
        let Ok(entries)=std::fs::read_dir("/dev/dri") else{return Vec::new();};
        let mut nodes=entries.flatten().map(|e|e.path()).filter(|p|p.file_name().is_some_and(|n|n.to_string_lossy().starts_with("renderD"))).collect::<Vec<_>>();nodes.sort();
        for node in nodes {unsafe {
            if let Some(mut converter)=Converter::new_program(ptr::null_mut(),&node,image.width,image.height,image.width,FRAGMENT)
                && let Some(pixels)=converter.read_capture(image) {*cached=Some(converter);return pixels;}
        }}
        Vec::new()
    })
}
struct CurrentContext {display:Handle,context:Handle,draw:Handle,read:Handle,api:u32}
impl CurrentContext {
    fn save()->Self {unsafe {Self {display:eglGetCurrentDisplay(),context:eglGetCurrentContext(),draw:eglGetCurrentSurface(0x3059),read:eglGetCurrentSurface(0x305a),api:eglQueryAPI()}}}
}
impl Drop for CurrentContext {
    fn drop(&mut self) {unsafe {
        eglBindAPI(self.api);
        let display=if self.display.is_null(){eglGetCurrentDisplay()}else{self.display};
        if !display.is_null(){eglMakeCurrent(display,self.draw,self.read,self.context);}
    }}
}
// Linear storage and Intel's uncompressed X/Y byte tiles preserve byte
// addressing across R8/RG8/RGBA8 views. Compressed/vendor-specific layouts do not.
fn packed_modifier(modifier:u64)->bool {matches!(modifier,0|0x0100_0000_0000_0001|0x0100_0000_0000_0002)}
unsafe fn texture(id: u32) {
    unsafe {
        glBindTexture(TEXTURE, id);
        glTexParameteri(TEXTURE, 0x2801, 0x2600);
        glTexParameteri(TEXTURE, 0x2800, 0x2600);
    }
}
unsafe fn compile(kind: u32, text: &str) -> Option<u32> {
    unsafe {
        let text = CString::new(text).ok()?;
        let shader = glCreateShader(kind);
        glShaderSource(shader, 1, &text.as_ptr(), ptr::null());
        glCompileShader(shader);
        let mut ok = 0;
        glGetShaderiv(shader, 0x8b81, &mut ok);
        if ok == 0 {
            let mut log = [0u8; 2048];
            glGetShaderInfoLog(shader, 2048, ptr::null_mut(), log.as_mut_ptr().cast());
            eprintln!("GPU conversion shader: {}", String::from_utf8_lossy(&log));
            glDeleteShader(shader);
            None
        } else {
            Some(shader)
        }
    }
}
impl Drop for Converter {
    fn drop(&mut self) {
        unsafe {
            if !self.context.is_null() && self.current() {
                for mut target in std::mem::take(&mut self.targets) {
                    self.destroy_target(&mut target);
                }
                glDeleteTextures(1, &self.texture);
                for target in &self.presentation_targets {glDeleteTextures(1,&target.texture);}
                self.presentation_targets.clear();
                if !self.capture_image.is_null(){(self.destroy_image)(self.display,self.capture_image);}
                glDeleteTextures(1,&self.capture_texture);
                glDeleteFramebuffers(1, &self.readback_buffer);
                glDeleteProgram(self.compute);
                glDeleteProgram(self.program);
                glDeleteVertexArrays(1, &self.vao);
                eglMakeCurrent(
                    self.display,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                );
                eglDestroyContext(self.display, self.context);
            }
            // EGL displays are shared per GBM device. Each converter owns its GBM
            // device and initialize/terminate pair; no application display is used.
            if !self.display.is_null() {
                eglTerminate(self.display);
            }
            if !self.gbm.is_null() {
                gbm_device_destroy(self.gbm);
            }
        }
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    #[test]
    fn software_gl_cannot_qualify_as_gpu_color_conversion() {
        for name in ["", "  ", "llvmpipe (LLVM 23.1.3, 128 bits)",
            "softpipe", "Software Rasterizer", "SwiftShader Device", "GDI Generic",
            "zink Vulkan 1.4 (llvmpipe)", "swrast", "lavapipe"] {
            assert!(!hardware_renderer(name), "CPU renderer accepted: {name}");
        }
        for name in ["Mesa Intel(R) UHD Graphics", "AMD Radeon Graphics", "NVIDIA GeForce", "virgl"] {
            assert!(hardware_renderer(name), "Hardware renderer rejected: {name}");
        }
    }
    #[test]
    fn packed_views_reject_format_dependent_and_unknown_modifiers() {
        for modifier in [0,0x0100_0000_0000_0001,0x0100_0000_0000_0002] {assert!(packed_modifier(modifier));}
        for modifier in [u64::MAX,0x0200_0000_0000_0001,0x0100_0000_0000_0004] {assert!(!packed_modifier(modifier));}
    }
    #[test]
    #[ignore = "requires DMA-BUF-capable EGL hardware; validates imported RGB and screenshot context ownership"]
    fn exported_rgb_imports_reuse_textures_and_readback_restores_the_callers_context() {
        let nodes=std::fs::read_dir("/dev/dri").unwrap();
        let node=nodes.flatten().map(|entry|entry.path()).find(|path|path.file_name().unwrap().to_string_lossy().starts_with("renderD")).unwrap();
        unsafe {
            let converter=Converter::new_program(ptr::null_mut(),&node,64,64,64,FRAGMENT).unwrap();
            let pixels=[20u8,60,180,255].repeat(64*64);
            texture(converter.texture);
            glTexSubImage2D(TEXTURE,0,0,0,64,64,0x1908,0x1401,pixels.as_ptr().cast());
            glFinish();
            let image=crate::gpu_image::GpuImage::export(converter.display,converter.context,converter.texture,64,64).unwrap();
            let first=image.import().unwrap();
            let second=image.import().unwrap();
            assert_eq!(first.texture,second.texture,"Repeated frames must reuse the imported texture");
            assert_eq!(image.pixels(),[180u8,60,20,255].repeat(64*64));
            assert_eq!(eglGetCurrentContext(),converter.context,"Screenshots must restore the caller's context");
            assert_eq!(eglGetCurrentDisplay(),converter.display);
            drop(first);drop(second);
            glFinish();
            let before = std::fs::read_dir("/proc/self/fd").unwrap().count();
            // Repainting one retained image must not retain every completed
            // presentation fence until a different decoded picture arrives.
            for _ in 0..128 {
                drop(image.import().unwrap());
                glFinish();
            }
            let after = std::fs::read_dir("/proc/self/fd").unwrap().count();
            eprintln!("GPU_FENCE_RESOURCES before={before} after={after} presentations=128");
            assert!(after <= before + 2, "Completed native fence descriptors accumulated");
            assert_eq!(image.pixels(),[180u8,60,20,255].repeat(64*64));
            crate::gpu_image::clear_current_cache();
            for _ in 0..40 {
                let mut source=crate::gpu_image::GpuImage::export(converter.display,converter.context,converter.texture,64,64).unwrap();
                drop(source.import().unwrap());
                assert!(std::sync::Arc::get_mut(&mut source).is_some(),"The import cache must not prevent target recycling");
                glFinish();
                assert!(source.ready_for_reuse(),"Completed GPU reads must release the target for reuse");
                assert_eq!(crate::gpu_image::cached_import_count(),1,"Expired sources must not accumulate across reconnects");
            }
            crate::gpu_image::clear_current_cache();
            assert_ne!(eglMakeCurrent(converter.display,ptr::null_mut(),ptr::null_mut(),ptr::null_mut()),0);
            assert_eq!(download_capture(&image.image).len(),64*64*4);
            assert!(eglGetCurrentContext().is_null(),"An unbound caller must stay unbound after readback");
        }
    }
}
