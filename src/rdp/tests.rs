//! Tests exercise actual system FreeRDP settings, not a parallel settings model.
use super::{abi::*, monitors, performance_settings};
use crate::{json::J, monitors::layout};
use std::{
    ffi::{CString, c_void},
    ptr,
};
unsafe extern "C" {
    fn freerdp_settings_new(flags: u32) -> *mut c_void;
    fn freerdp_settings_free(settings: *mut c_void);
    fn freerdp_settings_clone(settings: *const c_void) -> *mut c_void;
    fn freerdp_set_connection_type(settings: *mut c_void, kind: u32) -> i32;
}
struct Settings(*mut c_void);
impl Settings {
    fn new() -> Self {
        let v = Self(unsafe { freerdp_settings_new(0) });
        assert!(!v.0.is_null());
        v
    }
}
impl Drop for Settings {
    fn drop(&mut self) {
        unsafe { freerdp_settings_free(self.0) }
    }
}
#[test]
fn administrative_session_reaches_system_freerdp_settings() {
    for enabled in [false, true] {
        let wire = format!(
            "computer\t192.0.2.1\nusername\tunchanged-user\nadmin\t{}\n",
            u8::from(enabled)
        );
        let arguments = crate::arguments(&wire).unwrap();
        assert!(arguments.lines().any(|arg| arg == "/u:unchanged-user"));
        let arguments = arguments
            .lines()
            .map(|arg| CString::new(arg).unwrap())
            .collect::<Vec<_>>();
        let mut argv = arguments
            .iter()
            .map(|arg| arg.as_ptr().cast_mut())
            .collect::<Vec<_>>();
        let settings = Settings::new();
        unsafe {
            assert_eq!(
                freerdp_client_settings_parse_command_line(
                    settings.0,
                    argv.len() as i32,
                    argv.as_mut_ptr(),
                    0
                ),
                0
            );
            assert_eq!(
                freerdp_settings_get_bool(settings.0, FreeRDP_ConsoleSession) != 0,
                enabled
            );
        }
    }
}
#[test]
fn client_really_advertises_h264_and_avc444_to_system_freerdp() {
    let args = crate::arguments("computer\t192.0.2.1\nusername\tuser\n").unwrap();
    let args = args
        .lines()
        .map(|s| CString::new(s).unwrap())
        .collect::<Vec<_>>();
    let mut argv = args
        .iter()
        .map(|s| s.as_ptr().cast_mut())
        .collect::<Vec<_>>();
    let settings = Settings::new();
    unsafe {
        assert_eq!(
            freerdp_client_settings_parse_command_line(
                settings.0,
                argv.len() as i32,
                argv.as_mut_ptr(),
                0
            ),
            0
        );
        for field in [
            FreeRDP_SupportGraphicsPipeline,
            FreeRDP_GfxH264,
            FreeRDP_GfxAVC444,
            FreeRDP_GfxAVC444v2,
        ] {
            assert_ne!(
                freerdp_settings_get_bool(settings.0, field),
                0,
                "Missing capability {field}"
            );
        }
    }
}
#[test]
fn automatic_security_and_compatibility_retry_use_real_system_settings() {
    for enabled in [true, false] {
        let wire = format!(
            "computer\t192.0.2.1\nusername\tuser\nnla\t{}\n",
            if enabled { 1 } else { 0 }
        );
        let args = crate::arguments(&wire).unwrap();
        for failed in [None, Some(8), Some(2), Some(1)] {
            let args = if let Some(protocol) = failed {
                super::security::compatibility_arguments(&args, protocol)
            } else {
                args.clone()
            };
            let args = args
                .lines()
                .map(|s| CString::new(s).unwrap())
                .collect::<Vec<_>>();
            let mut argv = args
                .iter()
                .map(|s| s.as_ptr().cast_mut())
                .collect::<Vec<_>>();
            let settings = Settings::new();
            unsafe {
                assert_eq!(
                    freerdp_client_settings_parse_command_line(
                        settings.0,
                        argv.len() as i32,
                        argv.as_mut_ptr(),
                        0
                    ),
                    0
                );
                assert_eq!(
                    freerdp_settings_get_bool(settings.0, FreeRDP_NlaSecurity) != 0,
                    failed != Some(2)
                );
                assert_eq!(
                    freerdp_settings_get_bool(settings.0, FreeRDP_ExtSecurity) != 0,
                    !matches!(failed, Some(8 | 2))
                );
                assert_eq!(
                    freerdp_settings_get_bool(settings.0, FreeRDP_TlsSecurity) != 0,
                    true
                );
                assert!(freerdp_settings_get_bool(settings.0, FreeRDP_RdpSecurity) != 0);
            }
        }
    }
}
#[test]
fn explicit_appearance_survives_all_presets_info_regeneration_and_reconnect() {
    for network in [
        "auto",
        "modem",
        "broadband-low",
        "broadband-high",
        "wan",
        "lan",
    ] {
        for choices in 0..32 {
            for cache in [false, true] {
                let settings = Settings::new();
                let args = [
                    "fnrdp".to_owned(),
                    "/v:localhost".into(),
                    format!("/network:{network}"),
                    "/log-level:ERROR".into(),
                ]
                .map(|s| CString::new(s).unwrap());
                let mut argv = args
                    .iter()
                    .map(|s| s.as_ptr().cast_mut())
                    .collect::<Vec<_>>();
                assert_eq!(
                    unsafe {
                        freerdp_client_settings_parse_command_line(
                            settings.0,
                            argv.len() as i32,
                            argv.as_mut_ptr(),
                            0,
                        )
                    },
                    0
                );
                let flags = (choices & 15) | if choices & 16 != 0 { 0x80 } else { 0 };
                let verify = |value| unsafe {
                    freerdp_performance_flags_make(value);
                    assert_eq!(
                        freerdp_settings_get_uint32(value, FreeRDP_PerformanceFlags) & 0x8f,
                        flags
                    );
                    for (key, bit) in [
                        (FreeRDP_DisableWallpaper, 1),
                        (FreeRDP_DisableFullWindowDrag, 2),
                        (FreeRDP_DisableMenuAnims, 4),
                        (FreeRDP_DisableThemes, 8),
                        (FreeRDP_AllowFontSmoothing, 0x80),
                    ] {
                        assert_eq!(freerdp_settings_get_bool(value, key) != 0, flags & bit != 0);
                    }
                    assert_eq!(
                        freerdp_settings_get_bool(value, FreeRDP_BitmapCachePersistEnabled) != 0,
                        cache
                    );
                };
                assert!(unsafe { performance_settings(settings.0, flags, cache) });
                verify(settings.0);
                let retry = Settings(unsafe { freerdp_settings_clone(settings.0) });
                assert!(!retry.0.is_null());
                verify(retry.0);
                assert_ne!(unsafe { freerdp_set_connection_type(retry.0, 1) }, 0);
                assert!(unsafe { performance_settings(retry.0, flags, cache) });
                verify(retry.0);
            }
        }
    }
}
fn screen(name: &str, x: i32, y: i32, w: i32, h: i32, primary: bool, scale: f64) -> J {
    J::obj([
        ("name", name.into()),
        ("x", x.into()),
        ("y", y.into()),
        ("width", w.into()),
        ("height", h.into()),
        ("physicalWidth", 530.into()),
        ("physicalHeight", 300.into()),
        ("orientation", if h > w { 90 } else { 0 }.into()),
        ("primary", primary.into()),
        ("scale", scale.into()),
        ("desktopScaleFactor", (scale * 100.0).into()),
    ])
}
#[test]
fn real_monitor_definitions_controls_hotplug_and_fractional_dpi() {
    let primary = screen("main", 0, 0, 1920, 1080, true, 1.0);
    let left = screen("portrait", -1080, -400, 1080, 1920, false, 1.0);
    let right = screen("right", 1920, 180, 2560, 1440, false, 1.0);
    let v = layout(&J::Array(vec![left, right.clone(), primary.clone()])).unwrap();
    assert_eq!(v["bounds"]["width"].int(), 5560);
    let defs = monitors::definitions(&v);
    assert_eq!(defs[0].is_primary, 1);
    assert_eq!(defs[1].attributes.orientation, 90);
    let controls = monitors::controls(&defs);
    assert_eq!(controls[1].Left, -1080);
    assert_eq!(controls[1].Top, -400);
    assert_eq!(controls[2].Width, 2560);
    let settings = Settings::new();
    for screens in [
        vec![primary.clone(), right],
        vec![primary],
        vec![screen("scaled", 0, 0, 1536, 960, true, 1.25)],
    ] {
        let v = layout(&J::Array(screens)).unwrap();
        assert!(unsafe { monitors::configure(settings.0, &v) });
        unsafe {
            assert_eq!(
                freerdp_settings_get_uint32(settings.0, FreeRDP_MonitorCount) as usize,
                v["monitors"].arr().len()
            );
            assert_eq!(
                freerdp_settings_get_bool(settings.0, FreeRDP_UseMultimon) != 0,
                v["monitors"].arr().len() > 1
            );
            assert_eq!(
                freerdp_settings_get_uint32(settings.0, FreeRDP_DesktopWidth) as i64,
                v["bounds"]["width"].int()
            );
        }
    }
    unsafe {
        assert_eq!(
            freerdp_settings_get_uint32(settings.0, FreeRDP_DesktopScaleFactor),
            125
        )
    };
    assert!(unsafe { !monitors::configure(ptr::null_mut(), &J::Null) });
}

#[test]
fn automatic_security_reaches_legacy_hosts_without_post_failure_downgrade() {
    use std::{io::{Read, Write}, net::TcpListener, thread, time::{Duration, Instant}};
    // A loopback wire fixture stops at MCS, before credentials or a desktop.
    // Exercise both old X.224-only hosts and explicit SSL_NOT_ALLOWED replies.
    for explicit_refusal in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let server = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut offers = Vec::new();
            loop {
                assert!(Instant::now() < deadline, "legacy negotiation timed out: {offers:?}");
                let (mut stream, _) = match listener.accept() {
                    Ok(peer) => peer,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(e) => panic!("accept: {e}"),
                };
                stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                stream.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut header = [0; 4];
                stream.read_exact(&mut header).unwrap();
                let length = usize::from(u16::from_be_bytes([header[2], header[3]]));
                assert!((11..=4096).contains(&length));
                let mut packet = vec![0; length];
                packet[..4].copy_from_slice(&header);
                stream.read_exact(&mut packet[4..]).unwrap();
                let tail = &packet[length - 8..];
                let offered = if tail[..4] == [1, 0, 8, 0] {
                    u32::from_le_bytes(tail[4..].try_into().unwrap())
                } else { 0 };
                offers.push(offered);
                assert!(offers.len() <= 4, "unbounded legacy fallback: {offers:?}");
                if explicit_refusal && offered != 0 {
                    stream.write_all(&[3, 0, 0, 19, 14, 0xd0, 0, 0, 0, 0, 0, 3, 0, 8, 0, 2, 0, 0, 0]).unwrap();
                    continue;
                }
                stream.write_all(&[3, 0, 0, 11, 6, 0xd0, 0, 0, 0, 0, 0]).unwrap();
                let mut mcs = [0; 7];
                stream.read_exact(&mut mcs).unwrap();
                assert_eq!(&mcs[..2], &[3, 0], "expected TPKT, not a TLS handshake");
                assert_eq!(&mcs[4..], &[2, 0xf0, 0x80], "expected MCS data after legacy selection");
                return offers;
            }
        });
        unsafe {
            let mut entry: Entry = zero();
            entry.Size = std::mem::size_of::<Entry>() as u32;
            entry.Version = RDP_CLIENT_INTERFACE_VERSION;
            entry.ContextSize = std::mem::size_of::<ClientContext>() as u32;
            let context = freerdp_client_context_new(&mut entry);
            assert!(!context.is_null());
            let wire = format!("computer\t{address}\nusername\tfixture\n");
            let args = crate::arguments(&wire).unwrap().lines()
                .chain(["/d:fixture"])
                .map(|s| CString::new(s).unwrap()).collect::<Vec<_>>();
            let mut argv = args.iter().map(|s| s.as_ptr().cast_mut()).collect::<Vec<_>>();
            assert_eq!(freerdp_client_settings_parse_command_line((*context).settings,
                argv.len() as i32, argv.as_mut_ptr(), 0), 0);
            assert_ne!(freerdp_settings_set_string((*context).settings, FreeRDP_Password,
                c"fixture".as_ptr()), 0);
            // Fixture deliberately closes after MCS, so full login must fail.
            assert_eq!(freerdp_connect((*context).instance), 0);
            freerdp_client_context_free(context);
        }
        let offers = server.join().unwrap();
        assert_eq!(offers[0], 11, "normal negotiation must start with TLS/NLA enabled");
        if explicit_refusal { assert_eq!(offers.last(), Some(&0)); }
    }
}
