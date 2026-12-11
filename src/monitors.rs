//! RDP display validation and coordinate mapping, independent of Qt and FreeRDP ABI.
use crate::json::J;
// KScreen reports the output transform even when QScreen's native/current
// orientations are identical for a rotated Wayland output.
pub fn orientation(rotation: i32, qt_angle: i32, portrait: bool) -> i32 {
    match rotation {
        1 => 0,
        2 => 90,
        4 => 180,
        8 => 270,
        _ if qt_angle == 0 && portrait => 90,
        _ => qt_angle,
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}
impl Rect {
    fn right(self) -> i64 {
        self.x + self.w
    }
    fn bottom(self) -> i64 {
        self.y + self.h
    }
    fn intersects(self, b: Self) -> bool {
        self.x < b.right() && b.x < self.right() && self.y < b.bottom() && b.y < self.bottom()
    }
    fn adjacent(self, b: Self) -> bool {
        ((self.right() == b.x || b.right() == self.x)
            && self.y.max(b.y) < self.bottom().min(b.bottom()))
            || ((self.bottom() == b.y || b.bottom() == self.y)
                && self.x.max(b.x) < self.right().min(b.right()))
    }
    fn json(self) -> J {
        J::obj([
            ("x", self.x.into()),
            ("y", self.y.into()),
            ("width", self.w.into()),
            ("height", self.h.into()),
        ])
    }
}
fn rect(v: &J) -> Rect {
    Rect {
        x: v["x"].int(),
        y: v["y"].int(),
        w: v["width"].int(),
        h: v["height"].int(),
    }
}
// Qt supplies logical placement and each output's pixel ratio. RDP monitor
// rectangles must use real pixels. Equal-scale layouts retain every coordinate;
// mixed-scale layouts retain adjoining edges and top/bottom/centre alignment.
fn pixels(mut screens: Vec<J>) -> Result<Vec<J>, String> {
    if let Some(i) = screens.iter().position(|s| s["primary"].bool()) {
        let primary = screens.remove(i);
        screens.insert(0, primary);
    }
    let mut unique = Vec::<J>::new();
    for screen in screens {
        let r = rect(&screen);
        if [r.x, r.y, r.w, r.h]
            .iter()
            .any(|n| n.unsigned_abs() > i32::MAX as u64)
            || r.w <= 0
            || r.h <= 0
        {
            return Err("Invalid monitor coordinates.".into());
        }
        if unique.iter().any(|s| rect(s) == r) {
            continue;
        }
        if unique.iter().any(|s| rect(s).intersects(r)) {
            return Err("The display arrangement contains overlapping monitors.".into());
        }
        unique.push(screen);
    }
    let ratio = |s: &J| {
        if s.has("scale") {
            s["scale"].num()
        } else {
            1.0
        }
    };
    if unique
        .iter()
        .any(|s| !ratio(s).is_finite() || !(0.5..=8.0).contains(&ratio(s)))
    {
        return Err("Invalid display scale.".into());
    }
    let even = |n: f64| (n / 2.0).round() as i64 * 2;
    let origin = rect(&unique[0]);
    let scale = ratio(&unique[0]);
    let same_scale = unique.iter().all(|s| (ratio(s) - scale).abs() < 0.0001);
    let mut positions = vec![None; unique.len()];
    if same_scale {
        for (i, screen) in unique.iter().enumerate() {
            let r = rect(screen);
            let x = even((r.x - origin.x) as f64 * scale);
            let y = ((r.y - origin.y) as f64 * scale).round() as i64;
            positions[i] = Some(Rect {
                x,
                y,
                w: even((r.right() - origin.x) as f64 * scale) - x,
                h: ((r.bottom() - origin.y) as f64 * scale).round() as i64 - y,
            });
        }
    } else {
        let sizes: Vec<_> = unique
            .iter()
            .map(|s| {
                let r = rect(s);
                let scale = ratio(s);
                Rect {
                    x: 0,
                    y: 0,
                    w: even(r.w as f64 * scale),
                    h: (r.h as f64 * scale).round() as i64,
                }
            })
            .collect();
        positions[0] = Some(sizes[0]);
        // Align equal edges exactly. For a staggered placement, preserve the
        // shared edge's midpoint in each monitor's own scale.
        let align = |a: i64,
                     extent_a: i64,
                     b: i64,
                     extent_b: i64,
                     pixel_a: i64,
                     pixels_a: i64,
                     pixels_b: i64| {
            if a == b {
                pixel_a
            } else if a + extent_a == b + extent_b {
                pixel_a + pixels_a - pixels_b
            } else if 2 * a + extent_a == 2 * b + extent_b {
                pixel_a + (pixels_a - pixels_b) / 2
            } else {
                let midpoint = (a.max(b) + (a + extent_a).min(b + extent_b)) as f64 / 2.0;
                pixel_a
                    + ((midpoint - a as f64) * pixels_a as f64 / extent_a as f64
                        - (midpoint - b as f64) * pixels_b as f64 / extent_b as f64)
                        .round() as i64
            }
        };
        while positions.iter().any(Option::is_none) {
            let mut progress = false;
            for j in 1..unique.len() {
                if positions[j].is_some() {
                    continue;
                }
                let child = rect(&unique[j]);
                for i in 0..unique.len() {
                    let Some(parent_pixels) = positions[i] else {
                        continue;
                    };
                    let parent = rect(&unique[i]);
                    if !parent.adjacent(child) {
                        continue;
                    }
                    let mut r = sizes[j];
                    if parent.right() == child.x || child.right() == parent.x {
                        r.x = if parent.right() == child.x {
                            parent_pixels.right()
                        } else {
                            parent_pixels.x - r.w
                        };
                        r.y = align(
                            parent.y,
                            parent.h,
                            child.y,
                            child.h,
                            parent_pixels.y,
                            parent_pixels.h,
                            r.h,
                        );
                    } else {
                        r.y = if parent.bottom() == child.y {
                            parent_pixels.bottom()
                        } else {
                            parent_pixels.y - r.h
                        };
                        r.x = even(align(
                            parent.x,
                            parent.w,
                            child.x,
                            child.w,
                            parent_pixels.x,
                            parent_pixels.w,
                            r.w,
                        ) as f64);
                    }
                    if positions.iter().flatten().any(|p| p.intersects(r)) {
                        continue;
                    }
                    positions[j] = Some(r);
                    progress = true;
                    break;
                }
            }
            if !progress {
                return Err(
                    "The display arrangement cannot form an adjoining RDP pixel layout.".into(),
                );
            }
        }
    }
    Ok(unique
        .into_iter()
        .zip(positions)
        .map(|(screen, position)| {
            let r = position.unwrap();
            let desktop_scale = if screen.has("desktopScaleFactor") {
                screen["desktopScaleFactor"].num()
            } else {
                ratio(&screen) * 100.0
            };
            let mut m = screen.map();
            m.remove("scale");
            for (key, value) in r.json().map() {
                m.insert(key, value);
            }
            m.insert(
                "desktopScaleFactor".into(),
                desktop_scale.round().clamp(100.0, 500.0).into(),
            );
            J::Object(m)
        })
        .collect())
}
// Servers that share an existing desktop may ignore monitor and resize requests.
// Fit their entire framebuffer on the primary output instead of cropping it into
// invented monitors. Dynamic Windows sessions retain the host monitor layout.
pub fn display_plan(v: &J) -> Result<J, String> {
    if v["initial"].bool() && v["options"]["screenMode"].text() != "2" {
        return Ok(J::obj([("monitors", J::Array(vec![]))]));
    }
    let all = if v["initial"].bool() {
        v["options"]["useMultimon"].text() == "1"
    } else {
        v["all"].bool()
    };
    let mut screens = v["screens"].arr().to_vec();
    screens.sort_by_key(|m| !m["primary"].bool());
    if !all || v["primaryOnly"].bool() {
        // Single-monitor fullscreen follows the session window, rather than
        // the desktop's primary output. A removed output falls back safely.
        let preferred = v["preferredScreen"].str();
        if !preferred.is_empty()
            && let Some(index) = screens.iter().position(|s| s["name"].str() == preferred)
        {
            screens.swap(0, index);
        }
        screens.truncate(1);
    }
    let mut plan = match layout(&J::Array(screens.clone())) {
        Ok(plan) => plan,
        Err(error) => {
            screens.truncate(1);
            let mut plan = layout(&J::Array(screens.clone()))?.map();
            plan.insert(
                "warning".into(),
                format!("{error}\nUsing the primary monitor.").into(),
            );
            J::Object(plan)
        }
    };
    let remote = &v["remote"];
    if remote["connected"].bool()
        && !remote["displayControl"].bool()
        && remote["width"].int() > 0
        && remote["height"].int() > 0
        && (plan["bounds"]["width"].int() != remote["width"].int()
            || plan["bounds"]["height"].int() != remote["height"].int())
    {
        let multiple = plan["monitors"].arr().len() > 1;
        screens.truncate(1);
        let mut fallback = layout(&J::Array(screens))?.map();
        fallback.insert("wholeDesktop".into(), true.into());
        if multiple {
            fallback.insert(
                "warning".into(),
                "The server shares an existing desktop. Showing it on the primary monitor.".into(),
            );
        }
        plan = J::Object(fallback);
    }
    Ok(plan)
}
pub fn layout(input: &J) -> Result<J, String> {
    let mut screens = input.arr().to_vec();
    if screens.is_empty() {
        return Err("No active display is available.".into());
    }
    if screens.len() > 64 {
        return Err("Too many host outputs.".into());
    }
    if let Some(i) = screens.iter().position(|s| s["primary"].bool()) {
        let primary = screens.remove(i);
        screens.insert(0, primary);
    }
    let screens = pixels(screens)?;
    let origin = rect(&screens[0]);
    let mut monitors = Vec::new();
    let mut rectangles = Vec::<Rect>::new();
    for screen in screens {
        let original = rect(&screen);
        if [original.x, original.y, original.w, original.h]
            .iter()
            .any(|n| n.unsigned_abs() > i32::MAX as u64)
        {
            return Err("Invalid monitor coordinates.".into());
        }
        let even = |x: i64| ((x as f64 / 2.0).round() as i64) * 2;
        let x = original.x - origin.x;
        let r = Rect {
            x: even(x),
            y: original.y - origin.y,
            w: even(x + original.w) - even(x),
            h: original.h,
        };
        if r.w < 200 || r.w > 8192 || r.h < 200 || r.h > 8192 {
            return Err("A display exceeds the RDP monitor size limits.".into());
        }
        if rectangles.contains(&r) {
            continue;
        }
        if rectangles.iter().any(|o| o.intersects(r)) {
            return Err("The display arrangement contains overlapping monitors.".into());
        }
        let mut m = r.json().map();
        let rate = if screen.has("refreshRate") {
            screen["refreshRate"].num()
        } else {
            60.0
        };
        if !rate.is_finite() || !(24.0..=1000.0).contains(&rate) {
            return Err("Invalid display refresh rate.".into());
        }
        m.insert("refreshRate".into(), rate.into());
        m.insert("name".into(), screen["name"].clone());
        m.insert(
            "desktopScaleFactor".into(),
            screen["desktopScaleFactor"].clone(),
        );
        m.insert("primary".into(), monitors.is_empty().into());
        let angle = screen["orientation"].int();
        m.insert(
            "orientation".into(),
            if [0, 90, 180, 270].contains(&angle) {
                angle.into()
            } else {
                0.into()
            },
        );
        for k in ["physicalWidth", "physicalHeight"] {
            let n = screen[k].num();
            m.insert(
                k.into(),
                if n.is_finite() {
                    n.round().clamp(10.0, 10000.0).into()
                } else {
                    10.into()
                },
            );
        }
        monitors.push(J::Object(m));
        rectangles.push(r);
    }
    let x = rectangles.iter().map(|r| r.x).min().unwrap_or(0);
    let y = rectangles.iter().map(|r| r.y).min().unwrap_or(0);
    let bounds = Rect {
        x,
        y,
        w: rectangles.iter().map(|r| r.right()).max().unwrap_or(0) - x,
        h: rectangles.iter().map(|r| r.bottom()).max().unwrap_or(0) - y,
    };
    if monitors.len() > 16
        || bounds.w > 32766
        || bounds.h > 32766
        || bounds.w * bounds.h > 64 * 1024 * 1024
    {
        return Err("The display arrangement exceeds the RDP desktop size limits.".into());
    }
    let mut connected = vec![false; monitors.len()];
    connected[0] = true;
    let mut queue = vec![0];
    let mut i = 0;
    while i < queue.len() {
        for j in 0..monitors.len() {
            if !connected[j] && rectangles[queue[i]].adjacent(rectangles[j]) {
                connected[j] = true;
                queue.push(j);
            }
        }
        i += 1;
    }
    if connected.contains(&false) {
        return Err(
            "RDP requires monitors to share an edge; the display arrangement has a gap.".into(),
        );
    }
    Ok(J::obj([
        ("monitors", J::Array(monitors)),
        ("bounds", bounds.json()),
    ]))
}
pub fn allowed_by_server(value: &J, count: u32, a: u32, b: u32) -> bool {
    let monitors = value["monitors"].arr();
    let limit = (a as u64)
        .saturating_mul(b as u64)
        .saturating_mul(count as u64);
    let area = monitors
        .iter()
        .map(|m| m["width"].int().max(0) as u64 * m["height"].int().max(0) as u64)
        .sum::<u64>();
    !monitors.is_empty() && monitors.len() <= count as usize && (limit == 0 || area <= limit)
}
pub fn coordinate(
    source: f64,
    extent: f64,
    target: f64,
    target_extent: f64,
    position: f64,
    framebuffer: i32,
) -> i32 {
    (source + ((position - target) * extent / target_extent.max(1.0)).round())
        .clamp(0.0, framebuffer.saturating_sub(1).max(0) as f64) as i32
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_each_clients_refresh_limit_through_repeated_layout_validation() {
        let mut primary = screen(0, 0, 2560, 1440, true).map();
        primary.insert("refreshRate".into(), 169.83.into());
        let mut secondary = screen(2560, 0, 1920, 1080, false).map();
        secondary.insert("refreshRate".into(), 60.0.into());
        let first = layout(&J::Array(vec![J::Object(primary), J::Object(secondary)])).unwrap();
        let second = layout(&first["monitors"]).unwrap();
        assert_eq!(second["monitors"].arr()[0]["refreshRate"].num(), 169.83);
        assert_eq!(second["monitors"].arr()[1]["refreshRate"].num(), 60.0);
    }
    #[test]
    fn wayland_output_transform_overrides_ambiguous_qt_orientation() {
        assert_eq!(orientation(2, 0, true), 90);
        assert_eq!(orientation(8, 0, true), 270);
        assert_eq!(orientation(4, 0, false), 180);
        assert_eq!(orientation(1, 90, false), 0);
        assert_eq!(orientation(0, 0, true), 90);
    }

    fn screen(x: i32, y: i32, w: i32, h: i32, primary: bool) -> J {
        J::obj([
            ("x", x.into()),
            ("y", y.into()),
            ("width", w.into()),
            ("height", h.into()),
            ("primary", primary.into()),
            ("orientation", 90.into()),
        ])
    }
    fn named_fullscreen_screens() -> J {
        let mut primary = scaled(screen(1920, 0, 2048, 1152, true), 1.25).map();
        primary.insert("name".into(), "DP-1".into());
        primary.insert("refreshRate".into(), 169.83.into());
        let mut secondary = screen(0, 0, 1920, 1080, false).map();
        secondary.insert("name".into(), "HDMI-A-1".into());
        secondary.insert("refreshRate".into(), 74.97.into());
        J::Array(vec![J::Object(primary), J::Object(secondary)])
    }
    #[test]
    fn single_fullscreen_follows_window_output_without_changing_multi_monitor_policy() {
        let mut input = J::obj([
            ("screens", named_fullscreen_screens()),
            ("all", false.into()),
            ("preferredScreen", "HDMI-A-1".into()),
        ])
        .map();
        let selected = display_plan(&J::Object(input.clone())).unwrap();
        assert_eq!(selected["monitors"].arr().len(), 1);
        let monitor = &selected["monitors"].arr()[0];
        assert_eq!(monitor["name"].str(), "HDMI-A-1");
        assert_eq!(monitor["width"].int(), 1920);
        assert_eq!(monitor["height"].int(), 1080);
        assert_eq!(monitor["desktopScaleFactor"].int(), 100);
        assert_eq!(monitor["refreshRate"].num(), 74.97);
        assert!(monitor["primary"].bool());
        assert_eq!(monitor["x"].int(), 0);

        input.insert("all".into(), true.into());
        let multi = display_plan(&J::Object(input.clone())).unwrap();
        assert_eq!(multi["monitors"].arr().len(), 2);
        assert_eq!(multi["monitors"].arr()[0]["name"].str(), "DP-1");
        assert_eq!(multi["monitors"].arr()[0]["width"].int(), 2560);
        assert_eq!(multi["monitors"].arr()[0]["desktopScaleFactor"].int(), 125);
        input.insert("primaryOnly".into(), true.into());
        assert_eq!(
            display_plan(&J::Object(input.clone())).unwrap()["monitors"].arr()[0]["name"].str(),
            "HDMI-A-1"
        );

        input.insert("all".into(), false.into());
        input.insert(
            "remote".into(),
            J::obj([
                ("connected", true.into()),
                ("displayControl", false.into()),
                ("width", 1280.into()),
                ("height", 800.into()),
            ]),
        );
        let fixed = display_plan(&J::Object(input.clone())).unwrap();
        assert!(fixed["wholeDesktop"].bool());
        assert_eq!(fixed["monitors"].arr()[0]["name"].str(), "HDMI-A-1");
        assert!(!fixed.has("warning"));

        input.insert("preferredScreen".into(), "unplugged-output".into());
        assert_eq!(
            display_plan(&J::Object(input.clone())).unwrap()["monitors"].arr()[0]["name"].str(),
            "DP-1"
        );
        input.insert("preferredScreen".into(), "HDMI-A-1".into());
        input.insert(
            "screens".into(),
            J::Array(vec![named_fullscreen_screens().arr()[0].clone()]),
        );
        assert_eq!(
            display_plan(&J::Object(input)).unwrap()["monitors"].arr()[0]["name"].str(),
            "DP-1"
        );
    }
    #[test]
    fn initial_single_fullscreen_uses_launcher_output_but_windowed_does_not_request_monitors() {
        let mut input = J::obj([
            ("screens", named_fullscreen_screens()),
            ("initial", true.into()),
            ("preferredScreen", "HDMI-A-1".into()),
            (
                "options",
                J::obj([("screenMode", "2".into()), ("useMultimon", "0".into())]),
            ),
        ])
        .map();
        assert_eq!(
            display_plan(&J::Object(input.clone())).unwrap()["monitors"].arr()[0]["name"].str(),
            "HDMI-A-1"
        );
        input.insert("options".into(), J::obj([("screenMode", "1".into())]));
        assert!(
            display_plan(&J::Object(input)).unwrap()["monitors"]
                .arr()
                .is_empty()
        );
    }
    #[test]
    fn fixed_shared_desktop_fits_whole_frame_on_primary() {
        let mut input = J::obj([
            ("all", true.into()),
            (
                "screens",
                J::Array(vec![
                    screen(0, 0, 1024, 768, true),
                    screen(1024, 0, 800, 1280, false),
                ]),
            ),
            (
                "remote",
                J::obj([
                    ("connected", true.into()),
                    ("displayControl", false.into()),
                    ("width", 1280.into()),
                    ("height", 800.into()),
                ]),
            ),
        ])
        .map();
        let plan = display_plan(&J::Object(input.clone())).unwrap();
        assert!(plan["wholeDesktop"].bool());
        assert_eq!(plan["monitors"].arr().len(), 1);
        assert!(plan.has("warning"));
        input.insert("all".into(), false.into());
        let plan = display_plan(&J::Object(input.clone())).unwrap();
        assert!(plan["wholeDesktop"].bool());
        assert!(!plan.has("warning"));
        let mut remote = input["remote"].map();
        remote.insert("displayControl".into(), true.into());
        input.insert("remote".into(), J::Object(remote));
        input.insert("all".into(), true.into());
        let plan = display_plan(&J::Object(input.clone())).unwrap();
        assert!(!plan["wholeDesktop"].bool());
        assert_eq!(plan["monitors"].arr().len(), 2);
        input.remove("remote");
        assert_eq!(
            display_plan(&J::Object(input)).unwrap()["monitors"]
                .arr()
                .len(),
            2
        );
    }
    fn scaled(mut screen: J, scale: f64) -> J {
        let mut value = screen.map();
        value.insert("scale".into(), scale.into());
        screen = J::Object(value);
        screen
    }
    #[test]
    fn native_pixels_preserve_fractional_and_mixed_scale_edges() {
        let single = layout(&J::Array(vec![scaled(screen(0, 0, 1536, 960, true), 1.25)])).unwrap();
        assert_eq!(single["bounds"]["width"].int(), 1920);
        assert_eq!(single["bounds"]["height"].int(), 1200);
        assert_eq!(single["monitors"].arr()[0]["desktopScaleFactor"].int(), 125);
        // Passing an already built layout through display-control policy must
        // preserve physical dimensions and its DPI metadata, without rescaling.
        assert_eq!(layout(&single["monitors"]).unwrap(), single);
        let equal = layout(&J::Array(vec![
            scaled(screen(0, 0, 1536, 960, true), 1.25),
            scaled(screen(-1536, 0, 1536, 960, false), 1.25),
        ]))
        .unwrap();
        assert_eq!(equal["bounds"]["width"].int(), 3840);
        assert_eq!(equal["monitors"].arr()[1]["x"].int(), -1920);
        for y in [0, 240, 480] {
            let mixed = layout(&J::Array(vec![
                scaled(screen(0, 0, 1920, 1080, true), 1.0),
                scaled(screen(1920, y, 960, 600, false), 2.0),
                scaled(screen(-720, 0, 720, 1280, false), 1.5),
            ]))
            .unwrap();
            assert_eq!(mixed["monitors"].arr()[1]["x"].int(), 1920);
            assert_eq!(mixed["monitors"].arr()[1]["width"].int(), 1920);
            assert_eq!(mixed["monitors"].arr()[1]["height"].int(), 1200);
            assert_eq!(mixed["monitors"].arr()[2]["x"].int(), -1080);
            assert_eq!(mixed["monitors"].arr()[2]["height"].int(), 1920);
            if y == 0 {
                assert_eq!(mixed["monitors"].arr()[1]["y"].int(), 0);
            }
            if y == 480 {
                assert_eq!(mixed["monitors"].arr()[1]["y"].int(), -120);
            }
            assert!(allowed_by_server(&mixed, 3, 8192, 8192));
        }
        let below = layout(&J::Array(vec![
            scaled(screen(0, 0, 1280, 720, true), 1.5),
            scaled(screen(0, 720, 1920, 1080, false), 1.0),
        ]))
        .unwrap();
        assert_eq!(below["monitors"].arr()[1]["y"].int(), 1080);
        assert_eq!(below["bounds"]["height"].int(), 2160);
        assert!(layout(&J::Array(vec![scaled(screen(0, 0, 1920, 1080, true), 0.0)])).is_err());
        assert!(layout(&J::Array(vec![scaled(screen(0, 0, 1920, 1080, true), 8.0)])).is_err());
    }
    #[test]
    fn portrait_negative_mirror_remove_and_limits() {
        let screens = J::Array(vec![
            screen(-1280, 240, 1280, 800, false),
            screen(0, 0, 800, 1280, true),
            screen(800, 0, 1280, 800, false),
        ]);
        let v = layout(&screens).unwrap();
        assert_eq!(v["bounds"]["width"].int(), 3360);
        assert!(v["monitors"].arr()[0]["primary"].bool());
        assert_eq!(v["monitors"].arr()[1]["x"].int(), -1280);
        assert!(allowed_by_server(&v, 3, 8192, 8192));
        assert!(!allowed_by_server(&v, 2, 8192, 8192));
        assert_eq!(
            layout(&J::Array(vec![
                screen(0, 0, 800, 1280, true),
                screen(0, 0, 800, 1280, false)
            ]))
            .unwrap()["monitors"]
                .arr()
                .len(),
            1
        );
        assert!(
            layout(&J::Array(vec![
                screen(0, 0, 800, 1280, true),
                screen(850, 0, 1280, 800, false)
            ]))
            .is_err()
        );
        assert!(
            layout(&J::Array(vec![
                screen(0, 0, 800, 1280, true),
                screen(500, 0, 1280, 800, false)
            ]))
            .is_err()
        );
        assert_eq!(coordinate(800.0, 1280.0, 0.0, 1280.0, 640.0, 2080), 1440);
    }
}
