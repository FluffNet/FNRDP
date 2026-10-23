//! Four three-second sounds separated by two-second silent gaps. Observe only
//! the QA speaker's monitor; verify silence suppression preserves wall time.
use std::{fs, io::Write};
const RATE: usize = 44100;

fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert_eq!(args.len(), 3, "tone|check PATH");
    if args[1] == "tone" {
        let mut pcm = Vec::new();
        for frame in 0..RATE * 22 {
            let at = frame as f64 / RATE as f64 - 2.0;
            let id = (at / 5.0).floor() as i32;
            let audible = (0..4).contains(&id) && (0.0..3.0).contains(&(at - id as f64 * 5.0));
            let hz = 440.0 + id as f64 * 220.0;
            let sample = if audible {
                (8192.0 * (std::f64::consts::TAU * hz * frame as f64 / RATE as f64).sin()) as i16
            } else {
                0
            };
            pcm.extend_from_slice(&sample.to_le_bytes());
            pcm.extend_from_slice(&sample.to_le_bytes());
        }
        let mut out = fs::File::create(&args[2]).unwrap();
        out.write_all(b"RIFF").unwrap();
        out.write_all(&((pcm.len() + 36) as u32).to_le_bytes())
            .unwrap();
        out.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x02\0").unwrap();
        out.write_all(&(RATE as u32).to_le_bytes()).unwrap();
        out.write_all(&((RATE * 4) as u32).to_le_bytes()).unwrap();
        out.write_all(b"\x04\0\x10\0data").unwrap();
        out.write_all(&(pcm.len() as u32).to_le_bytes()).unwrap();
        out.write_all(&pcm).unwrap();
    } else {
        assert_eq!(args[1], "check");
        let pcm = fs::read(&args[2]).unwrap();
        let block_bytes = RATE / 50 * 4;
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for (index, block) in pcm.chunks_exact(block_bytes).enumerate() {
            let energy = block
                .chunks_exact(4)
                .map(|s| {
                    let value = i16::from_le_bytes([s[0], s[1]]) as f64 / 32768.0;
                    value * value
                })
                .sum::<f64>()
                / (RATE / 50) as f64;
            if energy < 0.0004 {
                continue;
            }
            if let Some(last) = spans.last_mut().filter(|last| index <= last.1 + 3) {
                last.1 = index;
            } else {
                spans.push((index, index));
            }
        }
        assert_eq!(spans.len(), 4, "Sounds clipped, dropped, or interrupted");
        let durations: Vec<_> = spans
            .iter()
            .map(|s| (s.1 + 1 - s.0) as f64 / 50.0)
            .collect();
        let gaps: Vec<_> = spans
            .windows(2)
            .map(|s| (s[1].0 - s[0].1 - 1) as f64 / 50.0)
            .collect();
        println!("toneSeconds={durations:?}, silentGapSeconds={gaps:?}");
        assert!(
            durations
                .iter()
                .all(|duration| (duration - 3.0).abs() < 0.16)
        );
        assert!(
            gaps.iter().all(|gap| (gap - 2.0).abs() < 0.16),
            "Suppressed silence changed audio timing"
        );
    }
}
