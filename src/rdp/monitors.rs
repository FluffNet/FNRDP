//! FreeRDP display negotiation uses the Rust-validated monitor layout.
use super::abi::*;
use crate::{json::J, monitors};
pub fn definitions(layout: &J) -> Vec<Monitor> {
    layout["monitors"]
        .arr()
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let mut d: Monitor = zero();
            d.x = m["x"].int() as i32;
            d.y = m["y"].int() as i32;
            d.width = m["width"].int() as i32;
            d.height = m["height"].int() as i32;
            d.is_primary = m["primary"].bool() as u32;
            d.orig_screen = i as u32;
            d.attributes.physicalWidth =
                m["physicalWidth"].num().round().clamp(10.0, 10000.0) as u32;
            d.attributes.physicalHeight =
                m["physicalHeight"].num().round().clamp(10.0, 10000.0) as u32;
            d.attributes.orientation = m["orientation"].int() as u32;
            d.attributes.desktopScaleFactor = m["desktopScaleFactor"].int() as u32;
            d.attributes.deviceScaleFactor = 100;
            d
        })
        .collect()
}
pub fn controls(defs: &[Monitor]) -> Vec<DisplayMonitor> {
    defs.iter()
        .map(|m| {
            let mut d: DisplayMonitor = zero();
            d.Flags = m.is_primary;
            d.Left = m.x;
            d.Top = m.y;
            d.Width = m.width as u32;
            d.Height = m.height as u32;
            d.PhysicalWidth = m.attributes.physicalWidth;
            d.PhysicalHeight = m.attributes.physicalHeight;
            d.Orientation = m.attributes.orientation;
            d.DesktopScaleFactor = m.attributes.desktopScaleFactor;
            d.DeviceScaleFactor = 100;
            d
        })
        .collect()
}
pub unsafe fn configure(settings: *mut std::ffi::c_void, layout: &J) -> bool {
    unsafe {
        let defs = definitions(layout);
        if defs.is_empty() || layout.has("error") {
            return false;
        }
        freerdp_settings_set_bool(settings, FreeRDP_UseMultimon, (defs.len() > 1) as i32) != 0
            && freerdp_settings_set_monitor_def_array_sorted(settings, defs.as_ptr(), defs.len())
                != 0
            && freerdp_settings_set_uint32(
                settings,
                FreeRDP_DesktopWidth,
                layout["bounds"]["width"].int() as u32,
            ) != 0
            && freerdp_settings_set_uint32(
                settings,
                FreeRDP_DesktopHeight,
                layout["bounds"]["height"].int() as u32,
            ) != 0
            && freerdp_settings_set_uint32(
                settings,
                FreeRDP_DesktopScaleFactor,
                defs[0].attributes.desktopScaleFactor,
            ) != 0
            && freerdp_settings_set_uint32(settings, FreeRDP_DeviceScaleFactor, 100) != 0
    }
}
pub fn build(screens: &J) -> J {
    monitors::layout(screens).unwrap_or_else(|e| J::obj([("error", e.into())]))
}
