//! Keyboard/mouse translation and stuck-key prevention. Qt only reports events.
use crate::{json::J, rdp::abi::*};
use std::collections::BTreeSet;
#[derive(Default)]
pub struct InputState {
    keys: BTreeSet<u32>,
    buttons: u32,
    x: i32,
    y: i32,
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
        _ => 0,
    }
}
impl InputState {
    pub fn event(&mut self, event: &J) -> J {
        let mut commands = Vec::new();
        let down = event["down"].bool();
        let repeat = event["repeat"].bool();
        match event["type"].str() {
            "key" => {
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
                commands.push(mouse(flags, self.x, self.y));
            }
            "release" => {
                for scan in std::mem::take(&mut self.keys) {
                    commands.push(key(scan, false, false));
                }
                for button in [1, 2, 4] {
                    if self.buttons & button != 0 {
                        commands.push(mouse(flag(button), self.x, self.y));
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
}
