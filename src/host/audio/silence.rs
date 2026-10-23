//! Stop sending digital silence without closing the client's playback device.
//!
//! Keep a short tail so buffered legacy RDPSND packets containing the last
//! audible samples are flushed. Only exact PCM zero is silent: even the
//! quietest representable sample must survive unchanged.
#[derive(Default)]
pub(super) struct Silence {
    tail: usize,
}

impl Silence {
    const FRAME: usize = 4; // 44.1 kHz, stereo, signed 16-bit little-endian.
    const TAIL: usize = 44100 * Self::FRAME * 120 / 1000;

    /// Prefix to transmit; the caller must consume the entire aligned input,
    /// including suppressed silence, so an idle period never becomes backlog.
    pub(super) fn prefix(&mut self, pcm: &[u8]) -> usize {
        let mut frames = pcm.chunks_exact(Self::FRAME);
        let length = frames.len() * Self::FRAME;
        if let Some(last) = frames.rposition(|frame| frame.iter().any(|&byte| byte != 0)) {
            let audible_end = (last + 1) * Self::FRAME;
            let end = length.min(audible_end + Self::TAIL);
            self.tail = Self::TAIL - (end - audible_end);
            end
        } else {
            let end = length.min(self.tail);
            self.tail -= end;
            end
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Silence;

    #[test]
    fn initial_and_sustained_silence_use_no_packets() {
        let mut gate = Silence::default();
        for _ in 0..1000 {
            assert_eq!(gate.prefix(&[0; 3528]), 0);
        }
    }

    #[test]
    fn quietest_samples_in_either_channel_survive_without_thresholding() {
        let mut gate = Silence::default();
        for sample in [
            [1, 0, 0, 0],
            [255, 255, 0, 0],
            [0, 0, 1, 0],
            [0, 0, 255, 255],
        ] {
            assert_eq!(gate.prefix(&sample), 4);
        }
    }

    #[test]
    fn tail_flushes_legacy_packets_then_stops_exactly() {
        let mut gate = Silence::default();
        assert_eq!(gate.prefix(&[1, 0, 0, 0]), 4);
        let mut sent = 0;
        for _ in 0..100 {
            sent += gate.prefix(&[0; 3528]);
        }
        assert_eq!(sent, Silence::TAIL);
        assert!(sent >= 44100 * 4 * 40 / 1000);
        assert_eq!(gate.prefix(&[0; 3528]), 0);
    }

    #[test]
    fn trailing_silence_in_a_capture_counts_towards_tail() {
        let mut pcm = vec![0; Silence::TAIL * 2];
        pcm[0] = 1;
        let mut gate = Silence::default();
        assert_eq!(gate.prefix(&pcm), 4 + Silence::TAIL);
        assert_eq!(gate.prefix(&[0; 3528]), 0);
    }

    #[test]
    fn resumed_audio_is_immediate_and_preserves_interleaved_silence() {
        let mut gate = Silence::default();
        let mut pcm = vec![0; 3528];
        pcm[123] = 1;
        pcm[3500] = 1;
        for _ in 0..3 {
            assert_eq!(gate.prefix(&pcm), pcm.len());
            for _ in 0..4000 {
                gate.prefix(&[0; 3528]);
            }
            assert_eq!(gate.prefix(&[0; 3528]), 0);
        }
    }

    #[test]
    fn arbitrary_capture_boundaries_only_emit_complete_stereo_frames() {
        let mut gate = Silence::default();
        assert_eq!(gate.prefix(&[1, 0, 0, 0, 1, 0]), 4);
        let mut total = 0;
        for size in (4..2000).step_by(7) {
            let count = gate.prefix(&vec![0; size]);
            assert_eq!(count % 4, 0);
            assert!(count <= size / 4 * 4);
            total += count;
        }
        assert_eq!(total, Silence::TAIL);
    }
}
