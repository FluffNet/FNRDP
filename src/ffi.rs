//! Private native adapter ABI. Handles remain live until their matching free;
//! buffers and C strings must point to valid storage for their supplied lengths.
#![allow(clippy::missing_safety_doc)]
use crate::credentials::Credentials;
use crate::state::AppState;
use crate::{crypto, json::J, monitors, vault::Vault};
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::Mutex;
pub fn string(value: String) -> *mut c_char {
    CString::new(value.replace('\0', "")).unwrap().into_raw()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_preflight(
    input: *const c_char,
    cancelled: extern "C" fn() -> bool,
) -> *mut c_char {
    let result = if input.is_null() {
        Err("Missing input.".into())
    } else if let Ok(input) = unsafe { CStr::from_ptr(input) }.to_str() {
        crate::preflight::check(input, || cancelled())
    } else {
        Err("Invalid UTF-8.".into())
    };
    string(result.err().map(|e| format!("!{e}")).unwrap_or_default())
}
unsafe fn request(input: *const c_char) -> Result<J, String> {
    if input.is_null() {
        return Err("Missing request.".into());
    }
    J::parse(unsafe { CStr::from_ptr(input) }.to_bytes())
}
unsafe fn file_request(input: *const c_char) -> Result<J, String> {
    if input.is_null() {
        return Err("Missing file request.".into());
    }
    J::parse_file_metadata(unsafe { CStr::from_ptr(input) }.to_bytes())
}
fn failure(e: String) -> J {
    J::obj([("ok", false.into()), ("error", e.into())])
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_state_new(input: *const c_char) -> *mut c_void {
    match if input.is_null() {
        crate::settings::load().map(crate::history::startup)
    } else {
        unsafe { request(input) }
    } {
        Ok(input) => Box::into_raw(Box::new(Mutex::new(AppState::new(input)))).cast(),
        Err(_) => std::ptr::null_mut(),
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_state_free(state: *mut c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<Mutex<AppState>>()) });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_state_call(state: *mut c_void, input: *const c_char) -> *mut c_char {
    let result = (|| {
        if state.is_null() {
            return Err("Missing backend state.".into());
        }
        let input = unsafe { request(input) }?;
        let state = unsafe { &*state.cast::<Mutex<AppState>>() };
        Ok(state
            .lock()
            .map_err(|_| "Backend state unavailable.")?
            .call(&input))
    })();
    string(result.unwrap_or_else(failure).encode())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_credentials_new(path: *const c_char) -> *mut c_void {
    let path = if path.is_null() {
        crate::settings::vault_path()
    } else {
        let Ok(path) = unsafe { CStr::from_ptr(path) }.to_str() else {
            return std::ptr::null_mut();
        };
        path.into()
    };
    Box::into_raw(Box::new(Mutex::new(Credentials::new(path)))).cast()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_credentials_free(state: *mut c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<Mutex<Credentials>>()) });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_credentials_call(
    state: *mut c_void,
    input: *const c_char,
) -> *mut c_char {
    let result = (|| {
        if state.is_null() {
            return Err("Missing credential state.".into());
        }
        let input = unsafe { request(input) }?;
        let state = unsafe { &*state.cast::<Mutex<Credentials>>() };
        Ok(state
            .lock()
            .map_err(|_| "Credential state unavailable.")?
            .call(&input))
    })();
    string(result.unwrap_or_else(failure).encode())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_vault_new(path: *const c_char) -> *mut c_void {
    if path.is_null() {
        return std::ptr::null_mut();
    }
    let Ok(path) = unsafe { CStr::from_ptr(path) }.to_str() else {
        return std::ptr::null_mut();
    };
    Box::into_raw(Box::new(Mutex::new(Vault::new(path.into())))).cast()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_vault_free(vault: *mut c_void) {
    if !vault.is_null() {
        drop(unsafe { Box::from_raw(vault.cast::<Mutex<Vault>>()) });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_vault_call(vault: *mut c_void, input: *const c_char) -> *mut c_char {
    let result = (|| {
        if vault.is_null() {
            return Err("Missing vault.".into());
        }
        let input = unsafe { request(input) }?;
        let v = unsafe { &*vault.cast::<Mutex<Vault>>() };
        Ok(v.lock()
            .map_err(|_| "Vault state unavailable.")?
            .call(&input))
    })();
    string(result.unwrap_or_else(failure).encode())
}
#[repr(C)]
pub struct Bytes {
    data: *mut u8,
    length: usize,
}
pub fn bytes(value: Vec<u8>) -> Bytes {
    if value.is_empty() {
        return Bytes {
            data: std::ptr::null_mut(),
            length: 0,
        };
    }
    let mut value = value.into_boxed_slice();
    let result = Bytes {
        data: value.as_mut_ptr(),
        length: value.len(),
    };
    std::mem::forget(value);
    result
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_bytes_free(value: Bytes) {
    if !value.data.is_null() {
        let mut data =
            unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(value.data, value.length)) };
        crypto::erase(&mut data);
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_derive_key(
    master: *const u8,
    length: usize,
    salt: *const u8,
    salt_length: usize,
) -> Bytes {
    if master.is_null() || salt.is_null() || length > 16384 || salt_length != 16 {
        return bytes(Vec::new());
    }
    bytes(crypto::derive(
        unsafe { std::slice::from_raw_parts(master, length) },
        unsafe { std::slice::from_raw_parts(salt, salt_length) },
    ))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_monitors(input: *const c_char) -> *mut c_char {
    let result = unsafe { request(input) }.and_then(|v| monitors::layout(&v));
    string(result.unwrap_or_else(failure).encode())
}
#[repr(C)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}
#[unsafe(no_mangle)]
pub extern "C" fn fnrdp_map_coordinates(
    sx: f64,
    sy: f64,
    sw: f64,
    sh: f64,
    tx: f64,
    ty: f64,
    tw: f64,
    th: f64,
    px: f64,
    py: f64,
    fw: i32,
    fh: i32,
) -> Point {
    Point {
        x: monitors::coordinate(sx, sw, tx, tw, px, fw),
        y: monitors::coordinate(sy, sh, ty, th, py, fh),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_bitmap_file(data: *const u8, length: usize) -> Bytes {
    if data.is_null() || length > crate::clipboard::MAX_IMAGE {
        return bytes(Vec::new());
    }
    bytes(
        crate::clipboard::bitmap_file(unsafe { std::slice::from_raw_parts(data, length) })
            .unwrap_or_default(),
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn fnrdp_image_allowed(width: i32, height: i32, length: usize) -> bool {
    crate::clipboard::dimensions(width, height, length)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_clipboard_text(
    data: *const u8,
    length: usize,
    to_windows: bool,
) -> Bytes {
    if data.is_null() || length > 32 * 1024 * 1024 {
        return bytes(Vec::new());
    }
    let data = unsafe { std::slice::from_raw_parts(data, length) };
    if to_windows {
        bytes(
            std::str::from_utf8(data)
                .map(crate::clipboard::encode_text)
                .unwrap_or_default(),
        )
    } else {
        bytes(
            crate::clipboard::decode_text(data)
                .unwrap_or_default()
                .into_bytes(),
        )
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_file_uris(input: *const c_char, recursive: bool) -> Bytes {
    bytes(
        unsafe { file_request(input) }
            .and_then(|v| crate::files::local_uris(&v, recursive))
            .unwrap_or_default()
            .into_bytes(),
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn fnrdp_file_limits(length: usize, count: usize) -> bool {
    length > 0
        && u32::try_from(length).is_ok()
        && (count == usize::MAX || (count > 0 && u32::try_from(count).is_ok()))
}
#[unsafe(no_mangle)]
pub extern "C" fn fnrdp_aliases_new() -> *mut c_void {
    Box::into_raw(Box::new(crate::files::Aliases::default())).cast()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_aliases_free(aliases: *mut c_void) {
    if !aliases.is_null() {
        drop(unsafe { Box::from_raw(aliases.cast::<crate::files::Aliases>()) });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_alias_create(
    aliases: *mut c_void,
    base: *const c_char,
    runtime: *const c_char,
) -> *mut c_char {
    let result = (|| {
        if aliases.is_null() || base.is_null() || runtime.is_null() {
            return Err("Missing clipboard alias path.".into());
        }
        let base = unsafe { CStr::from_ptr(base) }
            .to_str()
            .map_err(|_| "Invalid clipboard path.")?;
        let runtime = unsafe { CStr::from_ptr(runtime) }
            .to_str()
            .map_err(|_| "Invalid runtime path.")?;
        let alias = unsafe { &mut *aliases.cast::<crate::files::Aliases>() }
            .create(std::path::Path::new(base), std::path::Path::new(runtime))?;
        Ok(J::obj([("path", alias.into())]))
    })();
    string(result.unwrap_or_else(failure).encode())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_session_new(
    options: *const c_char,
    password: *const u8,
    length: usize,
) -> *mut c_void {
    let Ok(options) = (unsafe { request(options) }) else {
        return std::ptr::null_mut();
    };
    if password.is_null() || length > 16384 {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(crate::session::Session::new(
        options,
        unsafe { std::slice::from_raw_parts(password, length) }.to_vec(),
    )))
    .cast()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_session_free(s: *mut c_void) {
    if !s.is_null() {
        drop(unsafe { Box::from_raw(s.cast::<crate::session::Session>()) });
    }
}
unsafe fn session<'a>(s: *mut c_void) -> &'a crate::session::Session {
    unsafe { &*s.cast() }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_session_call(s: *mut c_void, input: *const c_char) -> *mut c_char {
    string(
        unsafe { request(input) }
            .map(|v| unsafe { session(s) }.call(&v))
            .unwrap_or_else(failure)
            .encode(),
    )
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_session_stop(s: *mut c_void) {
    unsafe { session(s) }.stop();
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_session_stopped(s: *mut c_void) -> bool {
    unsafe { session(s) }.stopped()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_session_certificate(s: *mut c_void, op: i32, decision: i32) -> i32 {
    let s = unsafe { session(s) };
    match op {
        0 => s.certificate_begin() as i32,
        1 => s.certificate_wait(),
        _ => {
            s.answer_certificate(decision);
            0
        }
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_session_frame(s: *mut c_void, publish: bool) -> bool {
    unsafe { session(s) }.frame(publish)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_session_input(
    s: *mut c_void,
    input: *const c_char,
    data: *const u8,
    length: usize,
) {
    if length > crate::clipboard::MAX_IMAGE || (length > 0 && data.is_null()) {
        return;
    }
    if let Ok(value) = unsafe { file_request(input) } {
        let bytes = if length == 0 {
            vec![]
        } else {
            unsafe { std::slice::from_raw_parts(data, length) }.to_vec()
        };
        unsafe { session(s) }.push(crate::session::Input {
            kind: value["kind"].int() as i32,
            value,
            data: bytes,
        });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_session_layout(s: *mut c_void, input: *const c_char) {
    if let Ok(layout) = unsafe { request(input) } {
        *unsafe { session(s) }.initial.lock().unwrap() = layout;
    }
}
#[repr(C)]
pub struct Pixels {
    bytes: Bytes,
    width: i32,
    height: i32,
    stride: i32,
}
#[repr(C)]
pub struct ImageRef {
    data: *const u8,
    owner: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    revision: u64,
}
fn snapshot(mut frame: crate::session::Frame) -> Option<crate::presentation::Snapshot> {
    let width = u32::try_from(frame.width).ok().filter(|w| *w > 0)?;
    let height = u32::try_from(frame.height).ok().filter(|h| *h > 0)?;
    if frame.images.is_empty() {
        let row = width as usize * 4;
        let stride = usize::try_from(frame.stride).ok()?;
        if stride < row || frame.pixels.len() < stride.checked_mul(height as usize)? { return None; }
        let pixels = if stride == row { frame.pixels } else {
            frame.pixels.chunks_exact(stride).take(height as usize).flat_map(|r| r[..row].iter().copied()).collect()
        };
        frame.images.push(crate::presentation::Image {
            x: 0, y: 0, width, height, pixels: std::sync::Arc::new(pixels),
            revision: crate::presentation::revision(), timing:None,
            gpu:None,
        });
    }
    Some(crate::presentation::Snapshot::new(width, height, frame.images))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_session_snapshot(s: *mut c_void) -> *mut c_void {
    let session = unsafe { session(s) };
    let mut pending = session.pixels.lock().unwrap();
    let frame = std::mem::take(&mut *pending);
    session.frame(false);
    drop(pending);
    snapshot(frame).map_or(std::ptr::null_mut(), |s| Box::into_raw(Box::new(s)).cast())
}
/// The native video producer already limits updates to the client's cadence.
/// Avoid a second blocking swap wait when sharing decoded GPU images with Qt.
#[unsafe(no_mangle)]
pub extern "C" fn fnrdp_video_swap_interval() -> i32 {
    if std::env::var("FNRDP_GPU_PRESENT").as_deref()!=Ok("0")
        && std::env::var_os("WAYLAND_DISPLAY").is_some()
        && std::env::var_os("QSG_NO_VSYNC").is_none() {0}else{-1}
}
#[unsafe(no_mangle)]
pub extern "C" fn fnrdp_gpu_presentation_available(available:bool){crate::gpu_image::available(available);}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_snapshot_free(s: *mut c_void) {
    if !s.is_null() { drop(unsafe { Box::from_raw(s.cast::<crate::presentation::Snapshot>()) }); }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_snapshot_region(s: *mut c_void, x: i32, y: i32, w: i32, h: i32, previous: u64) -> ImageRef {
    let Some(snapshot) = (unsafe { s.cast::<crate::presentation::Snapshot>().as_ref() }) else { return unsafe { std::mem::zeroed() }; };
    let Some(image) = snapshot.region(x,y,w,h,previous) else { return unsafe { std::mem::zeroed() }; };
    let timings = snapshot.timings(&image);
    let view=crate::presentation::view(&image);
    view.use_gpu(false);
    let pixels=if image.gpu.is_some(){std::sync::Arc::new(image.cpu_pixels().to_vec())}else{image.pixels.clone()};
    if pixels.len()!=image.width as usize*image.height as usize*4 {return unsafe{std::mem::zeroed()};}
    let lease = Box::new(ImageLease {pixels,gpu:None,timings,view,revision:image.revision,presented:std::sync::atomic::AtomicBool::new(false)});
    ImageRef {
        data: lease.pixels.as_ptr(), owner: Box::into_raw(lease).cast(),
        width: image.width as i32, height: image.height as i32,
        stride: image.width as i32 * 4, revision: image.revision,
    }
}
struct ImageLease {
    pixels: std::sync::Arc<Vec<u8>>,
    gpu:Option<std::sync::Arc<crate::gpu_image::GpuImage>>,
    timings: Vec<(std::sync::Arc<std::sync::Mutex<crate::cadence::OutputTiming>>,u64)>,
    view: std::sync::Arc<crate::presentation::ViewTiming>,
    revision:u64,
    presented: std::sync::atomic::AtomicBool,
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_snapshot_native_region(s:*mut c_void,x:i32,y:i32,w:i32,h:i32,previous:u64)->ImageRef {
    let Some(snapshot)=(unsafe{s.cast::<crate::presentation::Snapshot>().as_ref()}) else{return unsafe{std::mem::zeroed()};};
    let Some(image)=snapshot.native_region(x,y,w,h,previous) else{return unsafe{std::mem::zeroed()};};
    let lease=Box::new(ImageLease {pixels:image.pixels.clone(),gpu:image.gpu.clone(),timings:snapshot.timings(&image),view:crate::presentation::view(&image),revision:image.revision,presented:std::sync::atomic::AtomicBool::new(false)});
    ImageRef {data:std::ptr::null(),owner:Box::into_raw(lease).cast(),width:image.width as i32,height:image.height as i32,stride:image.width as i32*4,revision:image.revision}
}
#[repr(C)]
pub struct NativeTexture {texture:u32,owner:*mut c_void}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_native_texture(owner:*mut c_void)->NativeTexture {
    let value=(|| {
        let lease=unsafe{owner.cast::<ImageLease>().as_ref()}?;
        let texture=unsafe{lease.gpu.as_ref()?.import()}?;
        lease.view.use_gpu(true);
        Some(NativeTexture {texture:texture.texture,owner:Box::into_raw(Box::new(texture)).cast()})
    })();
    value.unwrap_or(NativeTexture {texture:0,owner:std::ptr::null_mut()})
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_native_texture_free(owner:*mut c_void) {
    if !owner.is_null(){drop(unsafe{Box::from_raw(owner.cast::<crate::gpu_image::Texture>())});}
}
#[unsafe(no_mangle)]
pub extern "C" fn fnrdp_native_texture_cache_clear(){crate::gpu_image::clear_current_cache();}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_image_presented(owner: *mut c_void) {
    let Some(lease)=(unsafe{owner.cast::<ImageLease>().as_ref()}) else {return;};
    if !lease.presented.swap(true,std::sync::atomic::Ordering::AcqRel) {
        let now=std::time::Instant::now();
        lease.view.present(lease.revision,now);
        for (timing,revision) in &lease.timings {timing.lock().unwrap().present(*revision,now);}
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_image_ref_free(owner: *mut c_void) {
    if !owner.is_null() { drop(unsafe { Box::from_raw(owner.cast::<ImageLease>()) }); }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_session_pixels(s: *mut c_void) -> Pixels {
    let session = unsafe { session(s) };
    let mut frame = session.pixels.lock().unwrap();
    session.frame(false);
    Pixels {
        bytes: bytes(std::mem::take(&mut frame.pixels)),
        width: frame.width,
        height: frame.height,
        stride: frame.stride,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_session_run(
    s: *mut c_void,
    owner: *mut c_void,
    ui: *const crate::rdp::Ui,
) {
    crate::rdp::run(unsafe { session(s) }, owner, unsafe { &*ui });
}
#[unsafe(no_mangle)]
pub extern "C" fn fnrdp_native_scan(key: u32) -> u32 {
    unsafe {
        crate::rdp::abi::GetVirtualScanCodeFromVirtualKeyCode(
            crate::rdp::abi::GetVirtualKeyCodeFromKeycode(
                key,
                crate::rdp::abi::WINPR_KEYCODE_TYPE_XKB,
            ),
            crate::rdp::abi::WINPR_KBD_TYPE_IBM_ENHANCED,
        )
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn fnrdp_connection_quality(latency: i32) -> i32 {
    crate::session::quality(latency)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_decode_text(data: *const u8, length: usize) -> *mut c_char {
    if data.is_null() || length > 16 * 1024 * 1024 {
        return std::ptr::null_mut();
    }
    crate::clipboard::decode_text(unsafe { std::slice::from_raw_parts(data, length) })
        .map(string)
        .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_image_decode(data: *const u8, length: usize, kind: i32) -> Pixels {
    let image = if data.is_null() || length > crate::clipboard::MAX_IMAGE {
        crate::rdp::Image::default()
    } else {
        crate::rdp::Image::decode(unsafe { std::slice::from_raw_parts(data, length) }, kind)
    };
    Pixels {
        width: image.width,
        height: image.height,
        stride: image.width * 4,
        bytes: bytes(image.pixels),
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_image_encode(
    data: *const u8,
    length: usize,
    width: i32,
    height: i32,
    kind: i32,
) -> Bytes {
    if data.is_null() || length > crate::clipboard::MAX_IMAGE {
        return bytes(vec![]);
    }
    bytes(
        crate::rdp::Image::new(width, height, unsafe {
            std::slice::from_raw_parts(data, length)
        })
        .encode(kind),
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn fnrdp_boot() -> *mut c_char {
    string(crate::launch::boot().encode())
}
#[unsafe(no_mangle)]
pub extern "C" fn fnrdp_monitor_orientation(rotation: i32, angle: i32, portrait: bool) -> i32 {
    crate::monitors::orientation(rotation, angle, portrait)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_test_tools(input: *const c_char) -> *mut c_char {
    string(
        unsafe { request(input) }
            .and_then(|v| crate::launch::tools(&v))
            .unwrap_or_else(failure)
            .encode(),
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_display_plan(input: *const c_char) -> *mut c_char {
    let result = unsafe { request(input) }.and_then(|v| crate::monitors::display_plan(&v));
    string(result.unwrap_or_else(failure).encode())
}

#[unsafe(no_mangle)]
pub extern "C" fn fnrdp_input_new() -> *mut c_void {
    Box::into_raw(Box::new(crate::input::InputState::default())).cast()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_input_free(input: *mut c_void) {
    if !input.is_null() {
        drop(unsafe { Box::from_raw(input.cast::<crate::input::InputState>()) });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_input_event(
    state: *mut c_void,
    input: *const c_char,
) -> *mut c_char {
    string(
        unsafe { request(input) }
            .map(|v| unsafe { &mut *state.cast::<crate::input::InputState>() }.event(&v))
            .unwrap_or_else(failure)
            .encode(),
    )
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_surface_rect(input: *const c_char) -> *mut c_char {
    string(
        unsafe { request(input) }
            .map(|v| crate::surface::geometry(&v))
            .unwrap_or_else(failure)
            .encode(),
    )
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_session_shortcut(state: *mut c_void, name: *const c_char) {
    if !name.is_null() {
        if let Ok(name) = unsafe { CStr::from_ptr(name) }.to_str() {
            for value in crate::input::shortcut(name).arr() {
                unsafe { session(state) }.push(crate::session::Input {
                    kind: 0,
                    value: value.clone(),
                    data: vec![],
                });
            }
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_wallet_call(input: *const c_char) -> *mut c_char {
    string(
        unsafe { request(input) }
            .map(|v| crate::wallet::perform(&v))
            .unwrap_or_else(failure)
            .encode(),
    )
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_cleanse(data: *mut u8, len: usize) {
    if !data.is_null() {
        crate::crypto::erase(unsafe { std::slice::from_raw_parts_mut(data, len) });
    }
}
