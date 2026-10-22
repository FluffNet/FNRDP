//! Disposable VM audio fixture and PCM detector. No host device is recorded by
//! this test: callers select explicitly created monitor sources.
use std::{fs, io::Write};
fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    assert_eq!(args.len(), 4, "tone|check PATH FREQUENCY");
    let hz: f64 = args[3].parse().unwrap();
    assert!((100.0..=4000.0).contains(&hz));
    if args[1] == "tone" {
        let length = 44100u32 * 3 * 4;
        let mut out = fs::File::create(&args[2]).unwrap();
        out.write_all(b"RIFF").unwrap();
        out.write_all(&(length + 36).to_le_bytes()).unwrap();
        out.write_all(b"WAVEfmt ").unwrap();
        out.write_all(&16u32.to_le_bytes()).unwrap();
        for n in [1u16, 2] {
            out.write_all(&n.to_le_bytes()).unwrap();
        }
        for n in [44100u32, 176400] {
            out.write_all(&n.to_le_bytes()).unwrap();
        }
        for n in [4u16, 16] {
            out.write_all(&n.to_le_bytes()).unwrap();
        }
        out.write_all(b"data").unwrap();
        out.write_all(&length.to_le_bytes()).unwrap();
        for i in 0..44100 * 3 {
            let sample = ((i as f64 * hz * std::f64::consts::TAU / 44100.0).sin() * 8192.0) as i16;
            for _ in 0..2 {
                out.write_all(&sample.to_le_bytes()).unwrap();
            }
        }
    } else {
        assert_eq!(args[1], "check");
        let bytes = fs::read(&args[2]).unwrap();
        let samples = bytes
            .chunks_exact(4)
            .map(|s| i16::from_le_bytes([s[0], s[1]]) as f64 / 32768.0)
            .collect::<Vec<_>>();
        let mut best = (0.0f64, 0.0f64);
        for block in samples.chunks_exact(4410) {
            let energy = block.iter().map(|v| v * v).sum::<f64>();
            let (mut real, mut imag) = (0.0, 0.0);
            for (i, sample) in block.iter().enumerate() {
                let phase = i as f64 * hz * std::f64::consts::TAU / 44100.0;
                real += sample * phase.cos();
                imag += sample * phase.sin();
            }
            let rms = (energy / block.len() as f64).sqrt();
            let ratio = if energy > 0.0 {
                2.0 * (real * real + imag * imag) / (block.len() as f64 * energy)
            } else {
                0.0
            };
            if rms > 0.01 && ratio > best.1 {
                best = (rms, ratio);
            }
        }
        println!(
            "PCM bytes={}, tone={}Hz rms={:.5} spectral_ratio={:.5}",
            bytes.len(),
            hz,
            best.0,
            best.1
        );
        assert!(
            best.0 > 0.01 && best.1 > 0.8,
            "Expected test tone did not traverse the redirected audio path"
        );
    }
}
