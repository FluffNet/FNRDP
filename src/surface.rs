//! Pixel-aligned display geometry independent of Qt and compositor scaling.
use crate::json::J;
pub fn geometry(v: &J) -> J {
    let sw = v["sourceWidth"].num();
    let sh = v["sourceHeight"].num();
    let width = v["width"].num();
    let height = v["height"].num();
    let ratio = v["ratio"].num().max(0.1);
    if sw <= 0.0 || sh <= 0.0 || width <= 0.0 || height <= 0.0 {
        return J::obj([
            ("x", 0.into()),
            ("y", 0.into()),
            ("width", width.into()),
            ("height", height.into()),
            ("native", false.into()),
        ]);
    }
    let scale = (width / sw).min(height / sh);
    let (mut w, mut h) = (sw * scale, sh * scale);
    let native = (w * ratio - sw).abs() <= 1.0 && (h * ratio - sh).abs() <= 1.0;
    let (x, y) = if native {
        w = sw / ratio;
        h = sh / ratio;
        (
            ((width - w) * ratio / 2.0).round() / ratio,
            ((height - h) * ratio / 2.0).round() / ratio,
        )
    } else {
        ((width - w) / 2.0, (height - h) / 2.0)
    };
    J::obj([
        ("x", x.into()),
        ("y", y.into()),
        ("width", w.into()),
        ("height", h.into()),
        ("native", native.into()),
    ])
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fractional_native_pixels_align_without_filtering() {
        let v = geometry(&J::obj([
            ("sourceWidth", 1920.into()),
            ("sourceHeight", 1200.into()),
            ("width", 1536.into()),
            ("height", 960.into()),
            ("ratio", 1.25.into()),
        ]));
        assert!(v["native"].bool());
        assert_eq!(v["width"].num(), 1536.0);
        assert_eq!(v["x"].num(), 0.0);
    }
}
