//! RDP Unicode events carry UTF-16 code units, including separate releases.
/// Standard absolute and relative RDP mouse packets share the button flags.
/// Track them identically so changing motion modes cannot strand a drag.
pub fn mouse_buttons(current: u16, flags: u16) -> u16 {
    let buttons = flags & 0x7000;
    if flags & 0x8000 != 0 {
        current | buttons
    } else {
        current & !buttons
    }
}
/// Keep RDP's absolute targeting while emitting native relative counts. A
/// stale absolute packet must never move a currently captured camera. If the
/// optional compositor position reader is unavailable, retain desktop input.
pub fn absolute_motion(
    target: (i32, i32),
    current: Option<(bool, i32, i32)>,
) -> Option<(u32, i32, i32)> {
    match current {
        Some((true, _, _)) => None,
        Some((false, x, y)) => {
            let dx = target.0.checked_sub(x)?;
            let dy = target.1.checked_sub(y)?;
            (dx != 0 || dy != 0).then_some((1, dx, dy))
        }
        None => Some((9, target.0, target.1)),
    }
}
#[derive(Clone, Debug)]
pub struct PointerRegion {
    pub pixels: (i32, i32, u32, u32),
    pub logical: (i32, i32),
    pub scale: f64,
}
/// RDP positions address captured pixels; Wayland fake-input addresses logical
/// compositor coordinates. Preserve fractional positions in Wayland 24.8 units.
pub fn pointer_position(regions: &[PointerRegion], x: u16, y: u16) -> Option<(i32, i32)> {
    regions.iter().find_map(|region| {
        let (left, top, width, height) = region.pixels;
        let dx = i64::from(x) - i64::from(left);
        let dy = i64::from(y) - i64::from(top);
        if dx < 0
            || dy < 0
            || dx >= i64::from(width)
            || dy >= i64::from(height)
            || !(0.5..=5.0).contains(&region.scale)
        {
            return None;
        }
        Some((
            ((f64::from(region.logical.0) + dx as f64 / region.scale) * 256.0).round() as i32,
            ((f64::from(region.logical.1) + dy as f64 / region.scale) * 256.0).round() as i32,
        ))
    })
}
/// Convert set-1 RDP positions to Linux evdev positions. WinPR's inverse XKB
/// lookup is ambiguous for Meta and returns zero for some right modifiers.
pub fn scan_code(scan: u8, flags: u16) -> Option<u32> {
    if flags & 0x200 != 0 {
        return (scan == 0x45).then_some(119);
    }
    if flags & 0x100 == 0 {
        return match scan {
            1..=0x53 | 0x56..=0x58 => Some(u32::from(scan)),
            0x54 => Some(99),
            0x64..=0x6f => Some(183 + u32::from(scan - 0x64)),
            0x70 => Some(93),
            0x71 => Some(123),
            0x72 => Some(122),
            0x73 => Some(89),
            0x76 => Some(194),
            0x79 => Some(92),
            0x7b => Some(94),
            0x7d => Some(124),
            0x7e => Some(121),
            _ => None,
        };
    }
    Some(match scan {
        0x10 => 165,
        0x19 => 163,
        0x1c => 96,
        0x1d => 97,
        0x20 => 113,
        0x21 => 140,
        0x22 => 164,
        0x24 => 166,
        0x2e => 114,
        0x30 => 115,
        0x32 => 172,
        0x35 => 98,
        0x37 => 99,
        0x38 => 100,
        0x46 => 119,
        0x47 => 102,
        0x48 => 103,
        0x49 => 104,
        0x4b => 105,
        0x4d => 106,
        0x4f => 107,
        0x50 => 108,
        0x51 => 109,
        0x52 => 110,
        0x53 => 111,
        0x5b => 125,
        0x5c => 126,
        0x5d => 127,
        0x5e => 116,
        0x5f => 142,
        0x63 => 143,
        0x65 => 217,
        0x66 => 156,
        0x67 => 173,
        0x68 => 128,
        0x69 => 159,
        0x6a => 158,
        0x6b => 157,
        0x6c => 155,
        0x6d => 226,
        _ => return None,
    })
}
#[derive(Default)]
pub struct Unicode {
    high: [Option<u16>; 2],
}
impl Unicode {
    pub fn decode(&mut self, unit: u16, down: bool) -> Option<u32> {
        let pending = &mut self.high[usize::from(down)];
        if (0xd800..=0xdbff).contains(&unit) {
            *pending = Some(unit);
            None
        } else if (0xdc00..=0xdfff).contains(&unit) {
            let high = pending.take()?;
            Some(0x10000 + ((u32::from(high) - 0xd800) << 10) + u32::from(unit) - 0xdc00)
        } else {
            *pending = None;
            Some(u32::from(unit))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_targeting_preserves_relative_source_and_capture() {
        assert_eq!(
            absolute_motion((1024, 768), Some((false, 512, 256))),
            Some((1, 512, 512))
        );
        assert_eq!(
            absolute_motion((-512, 0), Some((false, 512, 256))),
            Some((1, -1024, -256))
        );
        assert_eq!(absolute_motion((512, 256), Some((false, 512, 256))), None);
        assert_eq!(absolute_motion((1024, 768), Some((true, 512, 256))), None);
        assert_eq!(absolute_motion((1024, 768), None), Some((9, 1024, 768)));
        assert_eq!(
            absolute_motion((i32::MAX, 0), Some((false, i32::MIN, 0))),
            None
        );
    }
    #[test]
    fn relative_and_absolute_button_transitions_share_held_state() {
        let mut held = mouse_buttons(0, 0x9000);
        assert_eq!(held, 0x1000);
        // Motion/wheel packets must not implicitly release held buttons.
        held = mouse_buttons(held, 0x0800);
        held = mouse_buttons(held, 0x0278);
        assert_eq!(held, 0x1000);
        held = mouse_buttons(held, 0xa000);
        held = mouse_buttons(held, 0x1000);
        assert_eq!(held, 0x2000);
        held = mouse_buttons(held, 0x2000);
        assert_eq!(held, 0);
    }
    #[test]
    fn pointer_coordinates_follow_fractional_and_mixed_monitor_scaling() {
        let regions = [
            PointerRegion {
                pixels: (0, 0, 1920, 1080),
                logical: (-1280, 0),
                scale: 1.5,
            },
            PointerRegion {
                pixels: (1920, 0, 1280, 800),
                logical: (0, 0),
                scale: 1.0,
            },
        ];
        assert_eq!(
            pointer_position(&regions, 960, 540),
            Some((-640 * 256, 360 * 256))
        );
        assert_eq!(pointer_position(&regions, 1920, 0), Some((0, 0)));
        assert_eq!(
            pointer_position(&regions, 2560, 400),
            Some((640 * 256, 400 * 256))
        );
        assert_eq!(pointer_position(&regions, 3200, 400), None);
        assert_eq!(pointer_position(&regions, 1, 1), Some((-327509, 171)));
        let invalid = [PointerRegion {
            scale: f64::NAN,
            ..regions[0].clone()
        }];
        assert_eq!(pointer_position(&invalid, 1, 1), None);
    }
    #[test]
    fn right_modifiers_meta_and_navigation_use_evdev_positions() {
        for (scan, expected) in [
            (0x1d, 97),
            (0x38, 100),
            (0x5b, 125),
            (0x5c, 126),
            (0x53, 111),
            (0x1c, 96),
        ] {
            assert_eq!(scan_code(scan, 0x100), Some(expected));
            assert_eq!(scan_code(scan, 0x8100), Some(expected));
        }
        assert_eq!(scan_code(0x1d, 0), Some(29));
        assert_eq!(scan_code(0x45, 0x200), Some(119));
        assert_eq!(scan_code(0, 0), None);
    }
    #[test]
    fn surrogate_press_and_release_can_be_interleaved() {
        let mut decoder = Unicode::default();
        assert_eq!(decoder.decode(0xd83d, true), None);
        assert_eq!(decoder.decode(0xd83d, false), None);
        assert_eq!(decoder.decode(0xdc3e, true), Some(0x1f43e));
        assert_eq!(decoder.decode(0xdc3e, false), Some(0x1f43e));
        assert_eq!(decoder.decode(0xdc3e, true), None);
        assert_eq!(decoder.decode(0x61, true), Some(0x61));
    }
}
