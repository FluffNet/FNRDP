//! Short-lived, bounded read-ahead for sequential filesystem reads. Kernel
//! page-cache requests may be smaller than the negotiated RDP block size.
use super::*;
pub(super) struct Cache(BTreeMap<(u32, u32), (u64, Vec<u8>, Instant)>);
impl Cache {
    pub fn new() -> Self {
        Self(BTreeMap::new())
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn remove(&mut self, device: u32, file: u32) {
        self.0.remove(&(device, file));
    }
    pub fn get(&self, device: u32, file: u32, offset: u64, length: usize) -> Option<Vec<u8>> {
        let (start, data, time) = self.0.get(&(device, file))?;
        if time.elapsed() > Duration::from_secs(1) {
            return None;
        }
        let at = usize::try_from(offset.checked_sub(*start)?).ok()?;
        if at > data.len() || at.checked_add(length)? > data.len() && data.len() == BLOCK {
            return None;
        }
        Some(
            data.get(at..at.saturating_add(length).min(data.len()))?
                .to_vec(),
        )
    }
    pub fn insert(&mut self, device: u32, file: u32, offset: u64, data: Vec<u8>) {
        self.0
            .retain(|_, (_, _, time)| time.elapsed() < Duration::from_secs(1));
        if self.0.len() >= 8 {
            self.0.clear();
        }
        if data.len() <= BLOCK {
            self.0
                .insert((device, file), (offset, data, Instant::now()));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_offset_reads_never_wrap_or_cross_cached_bounds() {
        let mut c = Cache::new();
        let base = (1u64 << 32) + 31;
        c.insert(7, 8, base, vec![9; BLOCK]);
        assert_eq!(c.get(7, 8, base + 100, 64), Some(vec![9; 64]));
        assert!(c.get(7, 8, base - 1, 3).is_none());
        assert!(c.get(7, 8, base + BLOCK as u64 - 4, 8).is_none());
        assert!(c.get(9, 8, base, 4).is_none());
        c.remove(7, 8);
        assert!(c.get(7, 8, base, 4).is_none());
    }
    #[test]
    fn eof_cache_and_mutations_are_bounded() {
        let mut c = Cache::new();
        c.insert(1, 2, 400, vec![3; 10]);
        assert_eq!(c.get(1, 2, 405, 20), Some(vec![3; 5]));
        assert_eq!(c.get(1, 2, 410, 20), Some(vec![]));
        c.clear();
        assert!(c.get(1, 2, 405, 20).is_none());
    }
}
