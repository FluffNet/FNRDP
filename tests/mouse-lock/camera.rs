//! Independent mouse-lock fixture. No RDP connection or cursor warping here.
#![allow(dead_code)]
#[path = "../../src/json.rs"]
mod json;
#[path = "../../src/pointer_lock.rs"]
mod pointer_lock;
#[path = "../../src/shortcuts.rs"]
mod shortcuts;
use json::J;
use std::{
    cell::RefCell,
    collections::BTreeSet,
    ffi::{CStr, CString, c_char},
    time::Instant,
};

#[derive(Default)]
struct Camera {
    yaw: f64,
    pitch: f64,
    x: f64,
    z: f64,
    dx: f64,
    dy: f64,
    total_dx: f64,
    total_dy: f64,
    distance: f64,
    events: usize,
    keys: BTreeSet<i64>,
    requested: bool,
}
impl Camera {
    fn motion(&mut self, dx: f64, dy: f64, sensitivity: f64) {
        if !dx.is_finite() || !dy.is_finite() {
            return;
        }
        self.dx = dx;
        self.dy = dy;
        self.total_dx += dx;
        self.total_dy += dy;
        self.yaw = (self.yaw + dx * sensitivity).rem_euclid(360.0);
        self.pitch = (self.pitch - dy * sensitivity).clamp(-89.0, 89.0);
        if dx != 0.0 || dy != 0.0 {
            self.events += 1;
            self.distance += dx.hypot(dy);
        }
    }
    fn release(&mut self) {
        self.requested = false;
        self.keys.clear();
        self.dx = 0.0;
        self.dy = 0.0;
    }
    fn step(&mut self, seconds: f64) {
        let pressed = |keys: &[i64]| keys.iter().any(|k| self.keys.contains(k));
        let forward = i32::from(pressed(&[87, 16777235])) - i32::from(pressed(&[83, 16777237]));
        let side = i32::from(pressed(&[68, 16777236])) - i32::from(pressed(&[65, 16777234]));
        let norm = f64::from(forward * forward + side * side).sqrt().max(1.0);
        let speed = seconds.clamp(0.0, 0.05) * 4.0 / norm;
        let (sin, cos) = self.yaw.to_radians().sin_cos();
        self.x += (f64::from(forward) * sin + f64::from(side) * cos) * speed;
        self.z += (f64::from(forward) * cos - f64::from(side) * sin) * speed;
    }
    fn view(&self, p: [f64; 3]) -> [f64; 3] {
        let (s, c) = self.yaw.to_radians().sin_cos();
        let (sp, cp) = self.pitch.to_radians().sin_cos();
        let x = p[0] - self.x;
        let y = p[1] - 1.6;
        let z = p[2] - self.z;
        let forward = x * s + z * c;
        [x * c - z * s, y * cp - forward * sp, y * sp + forward * cp]
    }
    fn project(p: [f64; 3], w: f64, h: f64) -> J {
        let focal = h * 0.72;
        J::Array(vec![
            (w * 0.5 + p[0] * focal / p[2]).into(),
            (h * 0.5 - p[1] * focal / p[2]).into(),
        ])
    }
    fn scene(&self, w: f64, h: f64) -> J {
        let mut faces = Vec::new();
        for (x, z, height, color) in [
            (-4.0, 6.0, 3.0, "#227d8e"),
            (0.0, 9.0, 2.0, "#e7a643"),
            (4.0, 7.0, 4.0, "#7257ab"),
            (-5.0, -5.0, 3.0, "#d56563"),
            (4.0, -7.0, 2.5, "#3d9d79"),
        ] {
            let v = [
                [x - 0.8, 0.0, z - 0.8],
                [x + 0.8, 0.0, z - 0.8],
                [x + 0.8, height, z - 0.8],
                [x - 0.8, height, z - 0.8],
                [x - 0.8, 0.0, z + 0.8],
                [x + 0.8, 0.0, z + 0.8],
                [x + 0.8, height, z + 0.8],
                [x - 0.8, height, z + 0.8],
            ];
            for indices in [
                [0, 1, 2, 3],
                [4, 7, 6, 5],
                [0, 4, 5, 1],
                [3, 2, 6, 7],
                [0, 3, 7, 4],
                [1, 5, 6, 2],
            ] {
                let points: Vec<_> = indices.iter().map(|i| self.view(v[*i])).collect();
                let clipped = clip(&points);
                if clipped.len() < 3 {
                    continue;
                }
                let depth = points.iter().map(|p| p[2]).sum::<f64>() / 4.0;
                let poly = J::Array(
                    clipped
                        .into_iter()
                        .map(|p| Self::project(p, w, h))
                        .collect(),
                );
                faces.push((depth, J::obj([("points", poly), ("color", color.into())])));
            }
        }
        faces.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut lines = Vec::new();
        for n in -20..=20 {
            for (a, b) in [
                ([f64::from(n), 0.0, -20.0], [f64::from(n), 0.0, 20.0]),
                ([-20.0, 0.0, f64::from(n)], [20.0, 0.0, f64::from(n)]),
            ] {
                let mut a = self.view(a);
                let mut b = self.view(b);
                if a[2] < 0.1 && b[2] < 0.1 {
                    continue;
                }
                if a[2] < 0.1 {
                    a = intersect(a, b);
                }
                if b[2] < 0.1 {
                    b = intersect(b, a);
                }
                lines.push(J::Array(vec![
                    Self::project(a, w, h),
                    Self::project(b, w, h),
                ]));
            }
        }
        J::obj([
            (
                "faces",
                J::Array(faces.into_iter().map(|(_, f)| f).collect()),
            ),
            ("lines", J::Array(lines)),
        ])
    }
}
fn intersect(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let t = (0.1 - a[2]) / (b[2] - a[2]);
    [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1]), 0.1]
}
fn clip(points: &[[f64; 3]]) -> Vec<[f64; 3]> {
    let mut out = Vec::new();
    let mut previous = *points.last().unwrap();
    for &point in points {
        if (previous[2] >= 0.1) != (point[2] >= 0.1) {
            out.push(intersect(previous, point));
        }
        if point[2] >= 0.1 {
            out.push(point);
        }
        previous = point;
    }
    out
}
struct Lab {
    camera: Camera,
    last: Instant,
    was_locked: bool,
}
thread_local! {static LAB:RefCell<Lab>=RefCell::new(Lab {camera:Camera::default(),last:Instant::now(),was_locked:false});}
fn exchange(input: &J) -> J {
    LAB.with(|slot| {
        let mut lab = slot.borrow_mut();
        let now = Instant::now();
        let dt = now.duration_since(lab.last).as_secs_f64();
        lab.last = now;
        match input["op"].str() {
            "capture" => {
                lab.camera.requested = true;
            }
            "release" => lab.camera.release(),
            "reset" => {
                let requested = lab.camera.requested;
                lab.camera = Camera::default();
                lab.camera.requested = requested;
            }
            "key" => {
                let key = input["key"].int();
                if input["down"].bool() {
                    lab.camera.keys.insert(key);
                } else {
                    lab.camera.keys.remove(&key);
                }
            }
            _ => {}
        }
        if input.has("focused") && !input["focused"].bool() {
            lab.camera.release();
        }
        let lock = pointer_lock::call(lab.camera.requested);
        let locked = lock["active"].bool();
        if lab.was_locked != locked {
            eprintln!(
                "MOUSE_LAB_LOCK active={locked} requested={}",
                lab.camera.requested
            );
            lab.was_locked = locked;
        }
        if locked {
            let sensitivity = if input.has("sensitivity") {
                input["sensitivity"].num().clamp(0.005, 1.0)
            } else {
                0.035
            };
            lab.camera
                .motion(lock["x"].num(), lock["y"].num(), sensitivity);
            lab.camera.step(dt);
        } else {
            lab.camera.keys.clear();
        }
        let c = &lab.camera;
        J::obj([
            ("locked", locked.into()),
            ("requested", c.requested.into()),
            ("available", lock["available"].clone()),
            ("yaw", c.yaw.into()),
            ("pitch", c.pitch.into()),
            ("dx", c.dx.into()),
            ("dy", c.dy.into()),
            ("rawX", c.total_dx.into()),
            ("rawY", c.total_dy.into()),
            ("distance", c.distance.into()),
            ("events", c.events.into()),
            (
                "scene",
                c.scene(
                    input["width"].num().clamp(100.0, 7680.0),
                    input["height"].num().clamp(100.0, 4320.0),
                ),
            ),
        ])
    })
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mouse_lab_call(input: *const c_char) -> *mut c_char {
    let value = unsafe { CStr::from_ptr(input) };
    let result = match J::parse(value.to_bytes()) {
        Ok(v) => exchange(&v),
        Err(e) => J::obj([("error", e.into())]),
    };
    CString::new(result.encode()).unwrap().into_raw()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mouse_lab_free(value: *mut c_char) {
    if !value.is_null() {
        drop(unsafe { CString::from_raw(value) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_counts_have_the_same_angle_regardless_of_batching() {
        let mut combined = Camera::default();
        combined.motion(360.0, -120.0, 0.035);
        let mut batched = Camera::default();
        for _ in 0..120 {
            batched.motion(3.0, -1.0, 0.035);
        }
        assert!((combined.yaw - 12.6).abs() < 1e-8);
        assert!((combined.pitch - 4.2).abs() < 1e-8);
        assert!((combined.yaw - batched.yaw).abs() < 1e-8);
        assert!((combined.pitch - batched.pitch).abs() < 1e-8);
        assert_eq!((batched.total_dx, batched.total_dy), (360.0, -120.0));
    }
    #[test]
    fn unlimited_turning_and_pitch_limits() {
        let mut c = Camera::default();
        for _ in 0..100 {
            c.motion(1000.0, -1000.0, 0.12);
        }
        assert!((c.yaw - 120.0).abs() < 1e-8);
        assert_eq!(c.pitch, 89.0);
        assert_eq!(c.events, 100);
        c.motion(0.0, 100000.0, 0.12);
        assert_eq!(c.pitch, -89.0);
    }
    #[test]
    fn release_clears_keys_and_stalls_cannot_teleport() {
        let mut c = Camera::default();
        c.keys.insert(87);
        c.step(10.0);
        assert!((c.z - 0.2).abs() < 1e-8);
        c.release();
        c.step(0.05);
        assert!((c.z - 0.2).abs() < 1e-8);
        assert!(!c.requested);
    }
    #[test]
    fn forward_follows_camera_and_diagonal_speed_is_normalized() {
        let mut c = Camera {
            yaw: 90.0,
            ..Camera::default()
        };
        c.keys.insert(87);
        c.step(0.05);
        assert!((c.x - 0.2).abs() < 1e-8);
        assert!(c.z.abs() < 1e-8);
        let mut c = Camera::default();
        c.keys.extend([87, 68]);
        c.step(0.05);
        assert!((c.x.hypot(c.z) - 0.2).abs() < 1e-8);
    }
    #[test]
    fn near_plane_clipping_keeps_finite_projected_polygons() {
        let points = clip(&[
            [-1.0, 0.0, -1.0],
            [1.0, 0.0, 1.0],
            [1.0, 1.0, 1.0],
            [-1.0, 1.0, -1.0],
        ]);
        assert_eq!(points.len(), 4);
        assert!(points.iter().all(|p| p[2] >= 0.1));
        let c = Camera {
            z: 5.2,
            ..Camera::default()
        };
        let text = c.scene(1280.0, 720.0).encode();
        assert!(!text.contains("null"));
    }
}
