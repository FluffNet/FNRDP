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
                    !matches!(failed, Some(2 | 1))
                );
                assert_eq!(
                    freerdp_settings_get_bool(settings.0, FreeRDP_ExtSecurity) != 0,
                    failed.is_none()
                );
                assert_eq!(
                    freerdp_settings_get_bool(settings.0, FreeRDP_TlsSecurity) != 0,
                    failed != Some(1)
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
