//! VM fixture controller for Microsoft's unmodified VirtualCameraMediaSource
//! sample DLL. Requires Windows 11. FNRDP itself never installs this component.
use std::{
    ffi::c_void,
    ptr,
    time::{Duration, Instant},
};
type Obj = *mut c_void;
#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(p: Obj, mode: u32) -> i32;
    fn CoUninitialize();
}
#[link(name = "mfplat")]
unsafe extern "system" {
    fn MFStartup(v: u32, f: u32) -> i32;
    fn MFShutdown() -> i32;
}
#[link(name = "mfsensorgroup")]
unsafe extern "system" {
    fn MFCreateVirtualCamera(
        kind: i32,
        lifetime: i32,
        access: i32,
        name: *const u16,
        id: *const u16,
        categories: *const c_void,
        count: u32,
        camera: *mut Obj,
    ) -> i32;
}
unsafe fn method<T: Copy>(o: Obj, index: usize) -> T {
    unsafe { std::mem::transmute_copy(&*(*(o.cast::<*mut Obj>())).add(index)) }
}
fn check(hr: i32, label: &str) {
    assert!(hr >= 0, "{}: HRESULT {:#x}", label, hr);
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    assert_eq!(args.len(), 2, "Usage: virtual-camera SECONDS STOP_FILE");
    let seconds = args[0].parse::<u64>().unwrap();
    assert!(seconds <= 7200);
    let stop = &args[1];
    let _ = std::fs::remove_file(stop);
    unsafe {
        check(CoInitializeEx(ptr::null_mut(), 0), "COM");
        check(MFStartup(0x20070, 0), "Media Foundation");
        let mut camera = ptr::null_mut();
        check(
            MFCreateVirtualCamera(
                0,
                0,
                0,
                wide("FNRDP QA synthetic Windows camera").as_ptr(),
                wide("{7B89B92E-FE71-42D0-8A41-E137D06EA184}").as_ptr(),
                ptr::null(),
                0,
                &mut camera,
            ),
            "Create virtual camera",
        );
        let start: unsafe extern "system" fn(Obj, Obj) -> i32 = method(camera, 36);
        check(start(camera, ptr::null_mut()), "Start virtual camera");
        println!("Synthetic Windows camera started");
        let time = Instant::now();
        while time.elapsed() < Duration::from_secs(seconds) && !std::path::Path::new(stop).exists()
        {
            std::thread::sleep(Duration::from_millis(100));
        }
        let stop: unsafe extern "system" fn(Obj) -> i32 = method(camera, 37);
        check(stop(camera), "Stop virtual camera");
        let remove: unsafe extern "system" fn(Obj) -> i32 = method(camera, 38);
        check(remove(camera), "Remove virtual camera");
        let shutdown: unsafe extern "system" fn(Obj) = method(camera, 43);
        shutdown(camera);
        let release: unsafe extern "system" fn(Obj) -> u32 = method(camera, 2);
        release(camera);
        check(MFShutdown(), "MF shutdown");
        CoUninitialize();
        println!("Synthetic Windows camera removed");
    }
}
