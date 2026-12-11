//! Match macOS Windows App's AVC reconstruction while retaining the desktop's
//! sRGB primaries. Other clients keep the standard RDP conversion path.
use super::*;
unsafe extern "C" {
    fn h264_get_yuv_buffer(
        context: *mut c_void,
        stride: u32,
        width: u32,
        height: u32,
        planes: *mut *mut u8,
        strides: *mut u32,
    ) -> i32;
    fn h264_compress(context: *mut c_void, data: *mut *mut u8, size: *mut u32) -> i32;
}
fn yuv(pixel: &[u8]) -> [u8; 3] {
    let (b, g, r) = (
        i32::from(pixel[0]),
        i32::from(pixel[1]),
        i32::from(pixel[2]),
    );
    let sample = |value: i32| ((value + 32768) >> 16).clamp(0, 255) as u8;
    [
        sample(19595 * r + 38470 * g + 7471 * b),
        sample(-11059 * r - 21709 * g + 32768 * b + 128 * 65536),
        sample(32768 * r - 27439 * g - 5329 * b + 128 * 65536),
    ]
}
pub(super) fn convert420(pixels: &[u8], w: usize, h: usize, strides: [u32; 3], planes: &mut [Vec<u8>; 3]) {
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let mut uv = [0u32; 2];
            for dy in 0..2 { for dx in 0..2 {
                let color = yuv(&pixels[((y + dy) * w + x + dx) * 4..][..4]);
                planes[0][(y + dy) * strides[0] as usize + x + dx] = color[0];
                uv[0] += u32::from(color[1]); uv[1] += u32::from(color[2]);
            }}
            for c in 0..2 {
                planes[c + 1][y / 2 * strides[c + 1] as usize + x / 2] = (uv[c] / 4) as u8;
            }
        }
    }
}
pub(super) fn encode(
    encoder: &mut H264,
    pixels: &[u8],
    w: u32,
    h: u32,
    mode: Mode,
) -> Option<[Vec<u8>; 2]> {
    let (w, h) = (w as usize, h as usize);
    if w == 0
        || h == 0
        || w % 32 != 0
        || h % 16 != 0
        || w.checked_mul(h)?.checked_mul(4)? != pixels.len()
        || !matches!(mode, Mode::Avc420 | Mode::Avc444v2)
    {
        return None;
    }
    let mut output = [Vec::new(), Vec::new()];
    for (part, bytes) in
        output
            .iter_mut()
            .enumerate()
            .take(if mode == Mode::Avc420 { 1 } else { 2 })
    {
        unsafe {
            let mut planes = [ptr::null_mut(); 3];
            let mut strides = [0u32; 3];
            if h264_get_yuv_buffer(
                encoder.context,
                w as u32 * 4,
                w as u32,
                h as u32,
                planes.as_mut_ptr(),
                strides.as_mut_ptr(),
            ) < 0
            {
                return None;
            }
            if planes.iter().any(|p| p.is_null()) {
                return None;
            }
            let mut rows = [
                std::slice::from_raw_parts_mut(planes[0], strides[0] as usize * h),
                std::slice::from_raw_parts_mut(planes[1], strides[1] as usize * h / 2),
                std::slice::from_raw_parts_mut(planes[2], strides[2] as usize * h / 2),
            ];
            for p in &mut rows {
                p.fill(128);
            }
            if part == 0 {
                for y in (0..h).step_by(2) {
                    for x in (0..w).step_by(2) {
                        let mut uv = [0u32; 2];
                        for dy in 0..2 {
                            for dx in 0..2 {
                                let offset = ((y + dy) * w + x + dx) * 4;
                                let color = yuv(&pixels[offset..offset + 4]);
                                rows[0][(y + dy) * strides[0] as usize + x + dx] = color[0];
                                uv[0] += u32::from(color[1]);
                                uv[1] += u32::from(color[2]);
                            }
                        }
                        for c in 0..2 {
                            rows[c + 1][y / 2 * strides[c + 1] as usize + x / 2] =
                                (uv[c] / 4) as u8;
                        }
                    }
                }
            } else {
                for y in 0..h {
                    for x in 0..w {
                        if x % 2 == 0 && y % 2 == 0 {
                            continue;
                        }
                        let offset = (y * w + x) * 4;
                        let color = yuv(&pixels[offset..offset + 4]);
                        if x % 2 == 1 {
                            rows[0][y * strides[0] as usize + x / 2] = color[1];
                            rows[0][y * strides[0] as usize + x / 2 + w / 2] = color[2];
                        } else {
                            let plane = if x % 4 == 0 { 1 } else { 2 };
                            rows[plane][y / 2 * strides[plane] as usize + x / 4] = color[1];
                            rows[plane][y / 2 * strides[plane] as usize + x / 4 + w / 4] = color[2];
                        }
                    }
                }
            }
            let mut data = ptr::null_mut();
            let mut size = 0;
            if h264_compress(encoder.context, &mut data, &mut size) <= 0
                || data.is_null()
                || size == 0
            {
                return None;
            }
            *bytes = std::slice::from_raw_parts(data, size as usize).to_vec();
            encoder.range.as_mut()?.desktop601()?;
            *bytes = encoder.range.as_mut()?.apply(bytes)?;
        }
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_matrix_preserves_grays_and_has_no_dark_rounding_bias() {
        for value in 0..=255 {
            assert_eq!(yuv(&[value, value, value, 255]), [value, 128, 128]);
        }
        for r in (0..=255).step_by(17) {
            for g in (0..=255).step_by(17) {
                for b in (0..=255).step_by(17) {
                    let [y, u, v] = yuv(&[b, g, r, 255]);
                    let (y, u, v) = (f64::from(y), f64::from(u) - 128.0, f64::from(v) - 128.0);
                    let restored = [
                        y + 1.402 * v,
                        y - 0.344136 * u - 0.714136 * v,
                        y + 1.772 * u,
                    ];
                    for (expected, actual) in [r, g, b].into_iter().zip(restored) {
                        assert!(expected.abs_diff(actual.round().clamp(0.0, 255.0) as u8) <= 1);
                    }
                }
            }
        }
    }
    #[test]
    fn packed_avc444v2_planes_survive_a_real_codec_round_trip() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let (w, h) = (64usize, 32usize);
        let mut pixels = Vec::new();
        for y in 0..h {
            for x in 0..w {
                pixels.extend_from_slice(&[
                    (x * 3 + y * 7) as u8,
                    (x * 5 + y * 11) as u8,
                    (x * 13 + y * 17) as u8,
                    255,
                ]);
            }
        }
        let colors = pixels.chunks_exact(4).map(yuv).collect::<Vec<_>>();
        let mut encoder = H264::new().unwrap();
        assert!(encoder.reset(w as u32, h as u32));
        unsafe {
            assert_ne!(
                h264_context_set_option(
                    encoder.context,
                    H264_CONTEXT_OPTION_RATECONTROL,
                    H264_RATECONTROL_CQP
                ),
                0
            );
            assert_ne!(
                h264_context_set_option(encoder.context, H264_CONTEXT_OPTION_QP, 0),
                0
            );
        }
        let streams = encode(&mut encoder, &pixels, w as u32, h as u32, Mode::Avc444v2).unwrap();
        let mut probe = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-f",
                "h264",
                "-i",
                "pipe:0",
                "-show_entries",
                "frame=color_range,color_space,color_transfer,color_primaries",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        probe.stdin.take().unwrap().write_all(&streams[0]).unwrap();
        let metadata = probe.wait_with_output().unwrap();
        assert!(metadata.status.success());
        let metadata = String::from_utf8(metadata.stdout).unwrap();
        for expected in [
            "color_range=pc",
            "color_space=smpte170m",
            "color_transfer=iec61966-2-1",
            "color_primaries=bt709",
        ] {
            assert!(metadata.contains(expected), "{metadata}");
        }
        let mut decoder = Command::new("ffmpeg")
            .args([
                "-v", "error", "-threads", "1", "-f", "h264", "-i", "pipe:0", "-pix_fmt",
                "yuvj420p", "-f", "rawvideo", "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = decoder.stdin.take().unwrap();
        for bytes in streams {
            input.write_all(&bytes).unwrap();
        }
        drop(input);
        let result = decoder.wait_with_output().unwrap();
        assert!(result.status.success());
        let length = w * h * 3 / 2;
        assert_eq!(result.stdout.len(), length * 2);
        let (main, aux) = result.stdout.split_at(length);
        for y in 0..h {
            for x in 0..w {
                let color = colors[y * w + x];
                assert_eq!(main[y * w + x], color[0]);
                if x % 2 == 1 {
                    assert_eq!(aux[y * w + x / 2], color[1]);
                    assert_eq!(aux[y * w + x / 2 + w / 2], color[2]);
                } else if y % 2 == 1 {
                    let plane = if x % 4 == 0 { w * h } else { w * h * 5 / 4 };
                    assert_eq!(aux[plane + y / 2 * w / 2 + x / 4], color[1]);
                    assert_eq!(aux[plane + y / 2 * w / 2 + x / 4 + w / 4], color[2]);
                } else {
                    for channel in 1..=2 {
                        let average = (u32::from(color[channel])
                            + u32::from(colors[y * w + x + 1][channel])
                            + u32::from(colors[(y + 1) * w + x][channel])
                            + u32::from(colors[(y + 1) * w + x + 1][channel]))
                            / 4;
                        assert_eq!(
                            main[w * h + (channel - 1) * w * h / 4 + y / 2 * w / 2 + x / 2],
                            average as u8
                        );
                    }
                }
            }
        }
    }
}
