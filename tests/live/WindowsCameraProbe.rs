//! VM-only Media Foundation camera enumeration/capture. Does not open a device
//! unless its name matches the explicit synthetic-fixture argument.
use std::{collections::BTreeSet, ffi::c_void, io::Write, ptr, time::Instant};
#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}
fn guid(s: &str) -> Guid {
    let h = s.replace('-', "");
    let mut d = [0; 8];
    for (i, v) in d.iter_mut().enumerate() {
        *v = u8::from_str_radix(&h[16 + i * 2..18 + i * 2], 16).unwrap();
    }
    Guid {
        a: u32::from_str_radix(&h[..8], 16).unwrap(),
        b: u16::from_str_radix(&h[8..12], 16).unwrap(),
        c: u16::from_str_radix(&h[12..16], 16).unwrap(),
        d,
    }
}
type Object = *mut c_void;
#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(p: Object, mode: u32) -> i32;
    fn CoTaskMemFree(p: Object);
    fn CoUninitialize();
}
#[link(name = "mfplat")]
unsafe extern "system" {
    fn MFStartup(version: u32, flags: u32) -> i32;
    fn MFShutdown() -> i32;
    fn MFCreateAttributes(p: *mut Object, count: u32) -> i32;
    fn MFCreateMediaType(p: *mut Object) -> i32;
}
#[link(name = "mf")]
unsafe extern "system" {
    fn MFEnumDeviceSources(attr: Object, devices: *mut *mut Object, count: *mut u32) -> i32;
}
#[link(name = "mfreadwrite")]
unsafe extern "system" {
    fn MFCreateSourceReaderFromMediaSource(
        source: Object,
        attr: Object,
        reader: *mut Object,
    ) -> i32;
}
unsafe fn method<T: Copy>(o: Object, i: usize) -> T {
    assert!(!o.is_null());
    unsafe { std::mem::transmute_copy(&*(*(o.cast::<*mut Object>())).add(i)) }
}
fn check(hr: i32, label: &str) {
    assert!(hr >= 0, "{}: HRESULT {:#x}", label, hr);
}
unsafe fn release(o: Object) {
    if !o.is_null() {
        let f: unsafe extern "system" fn(Object) -> u32 = unsafe { method(o, 2) };
        unsafe {
            f(o);
        }
    }
}
unsafe fn set_guid(o: Object, key: &str, value: &str) {
    let f: unsafe extern "system" fn(Object, *const Guid, *const Guid) -> i32 =
        unsafe { method(o, 24) };
    check(unsafe { f(o, &guid(key), &guid(value)) }, "SetGUID");
}
unsafe fn set_u32(o: Object, key: &str, value: u32) {
    let f: unsafe extern "system" fn(Object, *const Guid, u32) -> i32 = unsafe { method(o, 21) };
    check(unsafe { f(o, &guid(key), value) }, "SetUINT32");
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let fixture = args.first().map(String::as_str).unwrap_or("");
    let wanted = args.get(2).map(|s| s.parse::<u32>().unwrap()).unwrap_or(90);
    assert!((1..=300).contains(&wanted));
    unsafe {
        check(CoInitializeEx(ptr::null_mut(), 0), "COM");
        check(MFStartup(0x20070, 0), "MFStartup");
        let mut attr = ptr::null_mut();
        check(MFCreateAttributes(&mut attr, 1), "attributes");
        set_guid(
            attr,
            "c60ac5fe-252a-478f-a0ef-bc8fa5f7cad3",
            "8ac3587a-4ae7-42d8-99e0-0a6013eef90f",
        );
        let (mut cameras, mut count) = (ptr::null_mut(), 0);
        check(
            MFEnumDeviceSources(attr, &mut cameras, &mut count),
            "enumerate cameras",
        );
        release(attr);
        println!("CAMERAS {count}");
        let mut selected = ptr::null_mut();
        for i in 0..count.min(64) {
            let device = *cameras.add(i as usize);
            let get: unsafe extern "system" fn(
                Object,
                *const Guid,
                *mut *mut u16,
                *mut u32,
            ) -> i32 = method(device, 13);
            let (mut text, mut n) = (ptr::null_mut(), 0);
            check(
                get(
                    device,
                    &guid("60d0e559-52f8-4fa2-bbce-acdb34a8ec01"),
                    &mut text,
                    &mut n,
                ),
                "friendly name",
            );
            let name = String::from_utf16_lossy(std::slice::from_raw_parts(text, n as usize));
            println!("DEVICE {name}");
            CoTaskMemFree(text.cast());
            if !fixture.is_empty()
                && name.to_lowercase().contains(&fixture.to_lowercase())
                && selected.is_null()
            {
                let activate: unsafe extern "system" fn(Object, *const Guid, *mut Object) -> i32 =
                    method(device, 33);
                check(
                    activate(
                        device,
                        &guid("279a808d-aec7-40c8-9c6b-a6b492c78a66"),
                        &mut selected,
                    ),
                    "activate camera",
                );
            }
            release(device);
        }
        CoTaskMemFree(cameras.cast());
        if !fixture.is_empty() {
            assert!(!selected.is_null(), "Requested fixture camera not found");
            let mut reader_attr = ptr::null_mut();
            check(MFCreateAttributes(&mut reader_attr, 1), "reader attributes");
            set_u32(reader_attr, "fb394f3d-ccf1-42ee-bbb3-f9b845d5681d", 1);
            let mut reader = ptr::null_mut();
            check(
                MFCreateSourceReaderFromMediaSource(selected, reader_attr, &mut reader),
                "source reader",
            );
            release(reader_attr);
            let mut media = ptr::null_mut();
            check(MFCreateMediaType(&mut media), "media type");
            set_guid(
                media,
                "48eba18e-f8c9-4687-bf11-0a74c9f96a8f",
                "73646976-0000-0010-8000-00aa00389b71",
            );
            set_guid(
                media,
                "f7e34c9a-42e8-4714-b74b-cb29d72c35e5",
                "00000016-0000-0010-8000-00aa00389b71",
            );
            let set64: unsafe extern "system" fn(Object, *const Guid, u64) -> i32 =
                method(media, 22);
            check(
                set64(
                    media,
                    &guid("1652c33d-d6b2-4012-b834-72030849a37d"),
                    (640u64 << 32) | 480,
                ),
                "requested frame size",
            );
            check(
                set64(
                    media,
                    &guid("c459a2e8-3d2c-4e44-b132-fee5156c7bb0"),
                    (30u64 << 32) | 1,
                ),
                "requested frame rate",
            );
            let set: unsafe extern "system" fn(Object, u32, *mut u32, Object) -> i32 =
                method(reader, 7);
            check(
                set(reader, 0xfffffffc, ptr::null_mut(), media),
                "RGB32 camera format",
            );
            release(media);
            let get: unsafe extern "system" fn(Object, u32, *mut Object) -> i32 = method(reader, 6);
            let mut current = ptr::null_mut();
            check(get(reader, 0xfffffffc, &mut current), "current format");
            let u64get: unsafe extern "system" fn(Object, *const Guid, *mut u64) -> i32 =
                method(current, 8);
            let mut size = 0u64;
            check(
                u64get(
                    current,
                    &guid("1652c33d-d6b2-4012-b834-72030849a37d"),
                    &mut size,
                ),
                "frame size",
            );
            release(current);
            let (w, h) = ((size >> 32) as usize, (size & 0xffffffff) as usize);
            assert!((1..=4096).contains(&w) && (1..=2160).contains(&h));
            println!("FORMAT {w}x{h} RGB32");
            let start = Instant::now();
            let mut frames = 0;
            let mut hashes = BTreeSet::new();
            let mut bytes = 0;
            while frames < wanted && start.elapsed().as_secs() < 120 {
                let (mut actual, mut flags, mut time, mut sample) = (0, 0, 0i64, ptr::null_mut());
                let read: unsafe extern "system" fn(
                    Object,
                    u32,
                    u32,
                    *mut u32,
                    *mut u32,
                    *mut i64,
                    *mut Object,
                ) -> i32 = method(reader, 9);
                check(
                    read(
                        reader,
                        0xfffffffc,
                        0,
                        &mut actual,
                        &mut flags,
                        &mut time,
                        &mut sample,
                    ),
                    "read camera frame",
                );
                if sample.is_null() {
                    continue;
                }
                let mut buffer = ptr::null_mut();
                let contiguous: unsafe extern "system" fn(Object, *mut Object) -> i32 =
                    method(sample, 41);
                check(contiguous(sample, &mut buffer), "frame buffer");
                let (mut data, mut maximum, mut len) = (ptr::null_mut(), 0, 0);
                let lock: unsafe extern "system" fn(
                    Object,
                    *mut *mut u8,
                    *mut u32,
                    *mut u32,
                ) -> i32 = method(buffer, 3);
                check(
                    lock(buffer, &mut data, &mut maximum, &mut len),
                    "frame lock",
                );
                assert!(!data.is_null() && len as usize >= w * h * 4 && len <= maximum);
                let frame = std::slice::from_raw_parts(data, len as usize);
                let hash = frame.iter().fold(0xcbf29ce484222325u64, |h, b| {
                    (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
                });
                hashes.insert(hash);
                bytes += len as u64;
                if frames == 0 {
                    if let Some(path) = args.get(1) {
                        let mut f = std::fs::File::create(path).unwrap();
                        write!(f, "P6\n{w} {h}\n255\n").unwrap();
                        for row in frame[..w * h * 4].chunks_exact(w * 4).rev() {
                            for pixel in row.chunks_exact(4) {
                                f.write_all(&[pixel[2], pixel[1], pixel[0]]).unwrap();
                            }
                        }
                    }
                }
                let unlock: unsafe extern "system" fn(Object) -> i32 = method(buffer, 4);
                check(unlock(buffer), "frame unlock");
                release(buffer);
                release(sample);
                frames += 1;
            }
            println!(
                "RESULT frames={frames} unique={} bytes={bytes} seconds={:.3}",
                hashes.len(),
                start.elapsed().as_secs_f64()
            );
            assert_eq!(frames, wanted);
            assert!(hashes.len() > 1, "Camera frames must change");
            let shutdown: unsafe extern "system" fn(Object) -> i32 = method(selected, 12);
            check(shutdown(selected), "camera shutdown");
            release(reader);
            release(selected);
        }
        check(MFShutdown(), "MFShutdown");
        CoUninitialize();
    }
}
