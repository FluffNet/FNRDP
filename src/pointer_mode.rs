//! Versioned lock state and the local user's release override.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mode {
    pub available: bool,
    pub locked: bool,
    pub generation: u64,
}
impl Mode {
    pub fn encode(self) -> [u8; 10] {
        let mut bytes = [0u8; 10];
        bytes[0] = 1;
        bytes[1] = u8::from(self.available) | (u8::from(self.locked) << 1);
        bytes[2..].copy_from_slice(&self.generation.to_le_bytes());
        bytes
    }
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 10 || bytes[0] != 1 || bytes[1] & !3 != 0 || bytes[1] == 2 {
            return None;
        }
        Some(Self {
            available: bytes[1] & 1 != 0,
            locked: bytes[1] & 2 != 0,
            generation: u64::from_le_bytes(bytes[2..].try_into().ok()?),
        })
    }
}
#[derive(Default)]
pub struct Capture {
    pub requested: bool,
    pub automatic: bool,
    blocked: bool,
    last: Option<Mode>,
}
impl Capture {
    pub fn update(&mut self, mode: Mode) {
        self.automatic = mode.available;
        if self.last == Some(mode) {
            return;
        }
        if mode.available
            && self
                .last
                .is_none_or(|old| old.generation != mode.generation || !mode.locked)
        {
            self.blocked = false;
        }
        self.requested = mode.available && mode.locked && !self.blocked;
        self.last = Some(mode);
    }
    pub fn release(&mut self) {
        self.blocked = true;
        self.requested = false;
    }
    pub fn request(&mut self, enabled: bool) {
        self.requested = enabled;
        self.blocked = false;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn emergency_release_survives_duplicate_status_until_new_lock_cycle() {
        let mut s = Capture::default();
        let locked = Mode {
            available: true,
            locked: true,
            generation: 1,
        };
        s.update(locked);
        assert!(s.requested);
        s.release();
        s.update(locked);
        assert!(!s.requested);
        s.update(Mode {
            locked: false,
            generation: 2,
            ..locked
        });
        assert!(!s.requested);
        s.update(Mode {
            generation: 3,
            ..locked
        });
        assert!(s.requested);
    }
    #[test]
    fn observer_loss_releases_and_stale_generation_cannot_override_local_release() {
        let mut s = Capture::default();
        let locked = Mode {
            available: true,
            locked: true,
            generation: 4,
        };
        s.update(locked);
        s.release();
        s.update(Mode {
            available: false,
            locked: false,
            ..locked
        });
        s.update(locked);
        assert!(!s.requested);
        assert!(s.automatic);
        s.update(Mode {
            generation: 6,
            ..locked
        });
        assert!(s.requested);
    }
    #[test]
    fn malformed_or_future_wire_modes_are_rejected() {
        let valid = Mode {
            available: true,
            locked: true,
            generation: u64::MAX,
        };
        assert_eq!(Mode::parse(&valid.encode()), Some(valid));
        assert!(Mode::parse(&[1, 2, 0, 0, 0, 0, 0, 0, 0, 0]).is_none());
        assert!(Mode::parse(&[2, 3, 0, 0, 0, 0, 0, 0, 0, 0]).is_none());
        assert!(Mode::parse(&[1, 7, 0, 0, 0, 0, 0, 0, 0, 0]).is_none());
        assert!(Mode::parse(&[]).is_none());
    }
}
