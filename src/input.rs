//! Keyboard/mouse translation and stuck-key prevention. Qt only reports events.
use crate::{json::J, rdp::abi::*};
use std::collections::BTreeSet;
// Internal command tag, removed before sending the standard RDP extended PDU.
pub(crate) const EXTENDED_MOUSE: u32 = 1 << 16;
pub(crate) const RELATIVE_MOUSE: u32 = 1 << 17;
#[derive(Default)]
pub struct InputState {
    keys: BTreeSet<u32>,
    buttons: u32,
    x: i32,
    y: i32,
    release_shortcut: bool,
}
fn key(code: u32, down: bool, repeat: bool) -> J {
    J::obj([
        ("kind", 0.into()),
        ("code", (code as i64).into()),
        ("down", down.into()),
        ("repeat", repeat.into()),
    ])
}
fn mouse(flags: u32, x: i32, y: i32) -> J {
    J::obj([
        ("kind", 2.into()),
        ("code", (flags as i64).into()),
        ("x", x.into()),
        ("y", y.into()),
    ])
}
fn flag(button: u32) -> u32 {
    match button {
        1 => PTR_FLAGS_BUTTON1,
        2 => PTR_FLAGS_BUTTON2,
        4 => PTR_FLAGS_BUTTON3,
        8 => EXTENDED_MOUSE | PTR_XFLAGS_BUTTON1,
        16 => EXTENDED_MOUSE | PTR_XFLAGS_BUTTON2,
        _ => 0,
    }
}
fn released_button(button: u32, x: i32, y: i32, relative: bool) -> J {
    let flags = flag(button);
    if relative && flags & EXTENDED_MOUSE == 0 {
        // Releasing held input must not replay the last desktop coordinates.
        // They stopped following the pointer when relative capture began.
        mouse(flags | RELATIVE_MOUSE, 0, 0)
    } else {
        // The standard relative PDU has no extended-button flags. Retain the
        // negotiated absolute fallback for those buttons and older servers.
        mouse(flags, x, y)
    }
}
impl InputState {
    pub fn event(&mut self, event: &J) -> J {
        let mut commands = Vec::new();
        let down = event["down"].bool();
        let repeat = event["repeat"].bool();
        match event["type"].str() {
            "key" => {
                if event["key"].int() == 77 {
                    if down && event["modifiers"].int() & 0x18000000 == 0x18000000 {
                        self.release_shortcut = true;
                        crate::interaction::capture(None, true);
                        crate::pointer_lock::call(false);
                        return self.event(&J::obj([("type", "release".into())]));
                    }
                    if self.release_shortcut && !down {
                        self.release_shortcut = false;
                        return J::Array(commands);
                    }
                }
                let scan = unsafe {
                    GetVirtualScanCodeFromVirtualKeyCode(
                        GetVirtualKeyCodeFromKeycode(
                            event["scan"].int() as u32,
                            WINPR_KEYCODE_TYPE_XKB,
                        ),
                        WINPR_KBD_TYPE_IBM_ENHANCED,
                    )
                };
                if scan != 0 {
                    if down {
                        self.keys.insert(scan);
                    } else if repeat {
                        return J::Array(commands);
                    } else {
                        self.keys.remove(&scan);
                    }
                    commands.push(key(scan, down, repeat));
                } else if down && !event["text"].str().is_empty() {
                    commands.push(J::obj([
                        ("kind", 1.into()),
                        ("text", event["text"].clone()),
                    ]));
                }
            }
            "mouse" | "wheel" => {
                if event["move"].bool() && crate::pointer_lock::active() {
                    return J::Array(commands);
                }
                self.x = event["x"].int() as i32;
                self.y = event["y"].int() as i32;
                let flags = if event["type"].str() == "wheel" {
                    let y = event["deltaY"].int() as i32;
                    let horizontal = y == 0;
                    let delta = if horizontal {
                        event["deltaX"].int() as i32
                    } else {
                        y
                    };
                    if delta == 0 {
                        return J::Array(commands);
                    }
                    let base = if horizontal {
                        PTR_FLAGS_HWHEEL
                    } else {
                        PTR_FLAGS_WHEEL
                    };
                    let amount = delta.unsigned_abs().min(255);
                    base | if delta < 0 {
                        PTR_FLAGS_WHEEL_NEGATIVE | (0x100 - amount)
                    } else {
                        amount
                    }
                } else if event["move"].bool() {
                    PTR_FLAGS_MOVE
                } else {
                    let button = event["button"].int() as u32;
                    if down {
                        self.buttons |= button;
                    } else {
                        self.buttons &= !button;
                    }
                    let f = flag(button);
                    if f == 0 {
                        return J::Array(commands);
                    }
                    f | if down { PTR_FLAGS_DOWN } else { 0 }
                };
                if crate::pointer_lock::active() && flags & EXTENDED_MOUSE == 0 {
                    commands.push(mouse(flags | RELATIVE_MOUSE, 0, 0));
                } else {
                    commands.push(mouse(flags, self.x, self.y));
                }
            }
            "release" => {
                for scan in std::mem::take(&mut self.keys) {
                    commands.push(key(scan, false, false));
                }
                for button in [1, 2, 4, 8, 16] {
                    if self.buttons & button != 0 {
                        commands.push(released_button(
                            button,
                            self.x,
                            self.y,
                            crate::interaction::can_send_relative(),
                        ));
                    }
                }
                self.buttons = 0;
            }
            _ => {}
        }
        J::Array(commands)
    }
}
pub fn shortcut(name: &str) -> J {
    let keys: &[(u32, bool)] = match name {
        "windows" => &[(RDP_SCANCODE_LWIN, true), (RDP_SCANCODE_LWIN, false)],
        "cad" => &[
            (RDP_SCANCODE_LCONTROL, true),
            (RDP_SCANCODE_LMENU, true),
            (RDP_SCANCODE_DELETE, true),
            (RDP_SCANCODE_DELETE, false),
            (RDP_SCANCODE_LMENU, false),
            (RDP_SCANCODE_LCONTROL, false),
        ],
        _ => &[],
    };
    J::Array(
        keys.iter()
            .map(|(scan, down)| key(*scan, *down, false))
            .collect(),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn releasing_captured_buttons_never_replays_stale_absolute_coordinates() {
        for button in [1, 2, 4] {
            let release = released_button(button, 2870, 900, true);
            assert_eq!(release["code"].int(), (flag(button) | RELATIVE_MOUSE) as i64);
            assert_eq!((release["x"].int(), release["y"].int()), (0, 0));
            assert_eq!(release["code"].int() & PTR_FLAGS_DOWN as i64, 0);
            let fallback = released_button(button, 2870, 900, false);
            assert_eq!(fallback["code"].int(), flag(button) as i64);
            assert_eq!((fallback["x"].int(), fallback["y"].int()), (2870, 900));
        }
        for button in [8, 16] {
            let release = released_button(button, 2870, 900, true);
            assert_eq!(release["code"].int(), flag(button) as i64);
            assert_eq!(release["code"].int() & RELATIVE_MOUSE as i64, 0);
        }
    }
    #[test]
    fn release_shortcut_is_consumed_locally_and_releases_held_input() {
        let mut input = InputState::default();
        input.keys.insert(0x15b);
        input.keys.insert(0x38);
        input.buttons = 1;
        let result = input.event(&J::obj([
            ("type", "key".into()),
            ("key", 77.into()),
            ("modifiers", 0x18000000.into()),
            ("down", true.into()),
        ]));
        assert_eq!(result.arr().len(), 3);
        assert!(result.arr().iter().all(|v| !v["down"].bool()));
        let up = input.event(&J::obj([
            ("type", "key".into()),
            ("key", 77.into()),
            ("down", false.into()),
        ]));
        assert!(up.arr().is_empty());
        assert!(input.keys.is_empty());
        assert_eq!(input.buttons, 0);
    }
    #[test]
    fn alt_tab_and_meta_forward_as_scancodes_and_release_on_focus_loss() {
        let mut input = InputState::default();
        for (native, remote) in [
            (64, RDP_SCANCODE_LMENU),
            (23, 0x0f),
            (133, RDP_SCANCODE_LWIN),
        ] {
            let command = input.event(&J::obj([
                ("type", "key".into()),
                ("scan", native.into()),
                ("down", true.into()),
            ]));
            assert_eq!(command.arr()[0]["code"].int(), remote as i64);
            assert!(command.arr()[0]["down"].bool());
        }
        let releases = input.event(&J::obj([("type", "release".into())]));
        assert_eq!(releases.arr().len(), 3);
        assert!(releases.arr().iter().all(|key| !key["down"].bool()));
        assert!(
            input
                .event(&J::obj([("type", "release".into())]))
                .arr()
                .is_empty()
        );
    }
    #[test]
    fn repeated_release_keeps_key_down_until_real_release() {
        let mut i = InputState::default();
        let event = |down, repeat| {
            J::obj([
                ("type", "key".into()),
                ("scan", 38.into()),
                ("down", J::Bool(down)),
                ("repeat", J::Bool(repeat)),
            ])
        };
        assert_eq!(i.event(&event(true, false)).arr().len(), 1);
        assert!(i.event(&event(false, true)).arr().is_empty());
        assert_eq!(
            i.event(&J::obj([("type", "release".into())])).arr().len(),
            1
        );
        assert!(
            i.event(&J::obj([("type", "release".into())]))
                .arr()
                .is_empty()
        );
    }
    #[test]
    fn button_and_wheel_flags_release_without_stuck_buttons() {
        let mut i = InputState::default();
        let a = i.event(&J::obj([
            ("type", "mouse".into()),
            ("button", 1.into()),
            ("down", true.into()),
            ("x", 4.into()),
            ("y", 5.into()),
        ]));
        assert_eq!(a.arr()[0]["code"].int(), 0x9000);
        let a = i.event(&J::obj([("type", "release".into())]));
        assert_eq!(a.arr()[0]["code"].int(), 0x1000);
    }
    #[test]
    fn side_buttons_use_extended_pdus_and_release_on_focus_loss() {
        let mut input = InputState::default();
        for (button, wire) in [(8, 1), (16, 2)] {
            let commands = input.event(&J::obj([
                ("type", "mouse".into()),
                ("button", button.into()),
                ("down", true.into()),
                ("x", 20.into()),
                ("y", 30.into()),
            ]));
            assert_eq!(
                commands.arr()[0]["code"].int(),
                i64::from(EXTENDED_MOUSE | PTR_XFLAGS_DOWN | wire)
            );
        }
        let releases = input.event(&J::obj([("type", "release".into())]));
        assert_eq!(
            releases
                .arr()
                .iter()
                .map(|v| v["code"].int())
                .collect::<Vec<_>>(),
            [i64::from(EXTENDED_MOUSE | 1), i64::from(EXTENDED_MOUSE | 2)]
        );
        assert!(
            input
                .event(&J::obj([("type", "release".into())]))
                .arr()
                .is_empty()
        );
    }
}
