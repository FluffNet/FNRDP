//! Live audio fixture: four distinct, ordered tones prove that a complete clip
//! traversed RDP. Record only an explicitly created synthetic monitor source.
use std::{fs, io::Write};
const RATE: usize = 44100;
const FREQUENCIES: [f64; 4] = [440.0, 660.0, 880.0, 1100.0];

fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert_eq!(args.len(), 4, "tone|check PATH SECONDS");
    let seconds: usize = args[3].parse().unwrap();
    assert!((4..=120).contains(&seconds) && seconds.is_multiple_of(4));
    let count = RATE * seconds;
    if args[1] == "tone" {
        let mut file = fs::File::create(&args[2]).unwrap();
        file.write_all(b"RIFF").unwrap();
        file.write_all(&((count * 4 + 36) as u32).to_le_bytes())
            .unwrap();
        file.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x02\0").unwrap();
        file.write_all(&(RATE as u32).to_le_bytes()).unwrap();
        file.write_all(&((RATE * 4) as u32).to_le_bytes()).unwrap();
        file.write_all(b"\x04\0\x10\0data").unwrap();
        file.write_all(&((count * 4) as u32).to_le_bytes()).unwrap();
        let mut bytes = Vec::with_capacity(count * 4);
        for i in 0..count {
            let hz = FREQUENCIES[i / (count / 4)];
            let sample =
                ((i as f64 * hz * std::f64::consts::TAU / RATE as f64).sin() * 8192.0) as i16;
            bytes.extend_from_slice(&sample.to_le_bytes());
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        file.write_all(&bytes).unwrap();
    } else {
        assert_eq!(args[1], "check");
        let bytes = fs::read(&args[2]).unwrap();
        let frames: Vec<f64> = bytes
            .chunks_exact(4)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f64 / 32768.0)
            .collect();
        let mut classified = Vec::new();
        for block in frames.chunks_exact(RATE / 50) {
            let energy: f64 = block.iter().map(|s| s * s).sum();
            if energy / (block.len() as f64) < 0.0004 {
                classified.push(None);
                continue;
            }
            let mut best = (0usize, 0.0f64);
            for (id, hz) in FREQUENCIES.iter().enumerate() {
                let (mut real, mut imag) = (0.0, 0.0);
                for (i, sample) in block.iter().enumerate() {
                    let phase = i as f64 * hz * std::f64::consts::TAU / RATE as f64;
                    real += sample * phase.cos();
                    imag += sample * phase.sin();
                }
                let ratio = 2.0 * (real * real + imag * imag) / (block.len() as f64 * energy);
                if ratio > best.1 {
                    best = (id, ratio);
                }
            }
            classified.push((best.1 > 0.7).then_some(best.0));
        }
        let first = classified
            .iter()
            .position(Option::is_some)
            .expect("No test signal");
        let last = classified.iter().rposition(Option::is_some).unwrap();
        let mut counts = [0usize; 4];
        let (mut gap, mut longest, mut previous) = (0, 0, 0);
        for item in &classified[first..=last] {
            if let Some(id) = item {
                assert!(*id >= previous, "Tones arrived out of order");
                previous = *id;
                counts[*id] += 1;
                gap = 0;
            } else {
                gap += 1;
                longest = longest.max(gap);
            }
        }
        let durations = counts.map(|n| n as f64 / 50.0);
        println!(
            "expectedSeconds={seconds}, toneSeconds={durations:?}, maximumInternalGapMs={}",
            longest * 20
        );
        for duration in durations {
            assert!(
                (duration - seconds as f64 / 4.0).abs() < 0.16,
                "Clip truncated or samples lost"
            );
        }
        assert!(longest <= 2, "Audible dropout inside the clip");
    }
}
