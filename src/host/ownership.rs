//! Bounded sign-in attempts, followed by exclusive authenticated desktop access.
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Admissions(AtomicUsize);
pub struct Permit(Arc<Admissions>);
impl Admissions {
    pub fn idle(&self) -> bool {
        self.0.load(Ordering::Acquire) == 0
    }

    pub fn enter(self: &Arc<Self>) -> Option<Permit> {
        let mut count = self.0.load(Ordering::Acquire);
        loop {
            if count >= 8 {
                return None;
            }
            match self.0.compare_exchange_weak(
                count,
                count + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(Permit(self.clone())),
                Err(current) => count = current,
            }
        }
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.0.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Default)]
pub struct Desktop {
    transfer: Mutex<()>,
    owner: Mutex<Option<Arc<AtomicBool>>>,
    released: Condvar,
}
pub struct Lease<'a> {
    desktop: &'a Desktop,
    stopped: Arc<AtomicBool>,
}
impl Desktop {
    // Only call after PAM/NLA or a standard reconnect proof succeeds. Neither
    // a TCP connection nor an unsuccessful password may evict the owner.
    pub fn claim(
        &self,
        stopped: Arc<AtomicBool>,
        valid: impl Fn() -> bool,
        timeout: Duration,
    ) -> Result<Lease<'_>, String> {
        let started = Instant::now();
        let _transfer = loop {
            if !valid() || started.elapsed() >= timeout {
                return Err("Desktop handover cancelled or timed out".into());
            }
            if let Ok(lock) = self.transfer.try_lock() {
                break lock;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let mut owner = self.owner.lock().unwrap();
        if let Some(previous) = &*owner {
            previous.store(true, Ordering::Release);
        }
        while owner.is_some() {
            if !valid() || started.elapsed() >= timeout {
                return Err("Previous remote connection did not finish closing".into());
            }
            owner = self
                .released
                .wait_timeout(owner, Duration::from_millis(50))
                .unwrap()
                .0;
        }
        if !valid() {
            return Err("Desktop handover cancelled".into());
        }
        *owner = Some(stopped.clone());
        Ok(Lease {
            desktop: self,
            stopped,
        })
    }
}
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let mut owner = self.desktop.owner.lock().unwrap();
        if owner
            .as_ref()
            .is_some_and(|owner| Arc::ptr_eq(owner, &self.stopped))
        {
            *owner = None;
            self.desktop.released.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shutdown_waits_until_every_peer_has_finished_cleanup() {
        let admissions = Arc::new(Admissions::default());
        assert!(admissions.idle());
        let first = admissions.enter().unwrap();
        let last = admissions.enter().unwrap();
        assert!(!admissions.idle());
        drop(first);
        assert!(!admissions.idle());
        drop(last);
        assert!(admissions.idle());
    }
    #[test]
    fn bounded_pending_authentication_does_not_evict_the_desktop() {
        let admissions = Arc::new(Admissions::default());
        let desktop = Desktop::default();
        let stop = Arc::new(AtomicBool::new(false));
        let owner = desktop
            .claim(stop.clone(), || true, Duration::from_secs(1))
            .unwrap();
        let pending: Vec<_> = (0..8).map(|_| admissions.enter().unwrap()).collect();
        assert!(admissions.enter().is_none());
        assert!(!stop.load(Ordering::Acquire));
        drop(pending);
        assert!(admissions.enter().is_some());
        drop(owner);
    }
    #[test]
    fn replacement_waits_for_all_previous_cleanup() {
        let desktop = Desktop::default();
        let stop = Arc::new(AtomicBool::new(false));
        let owner = desktop
            .claim(stop.clone(), || true, Duration::from_secs(2))
            .unwrap();
        std::thread::scope(|scope| {
            let next = scope.spawn(|| {
                desktop
                    .claim(
                        Arc::new(AtomicBool::new(false)),
                        || true,
                        Duration::from_secs(2),
                    )
                    .unwrap()
            });
            let deadline = Instant::now() + Duration::from_secs(1);
            while !stop.load(Ordering::Acquire) {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            assert!(!next.is_finished());
            drop(owner);
            let replacement = next.join().unwrap();
            assert!(!replacement.stopped.load(Ordering::Acquire));
            drop(replacement);
        });
    }
    #[test]
    fn slow_previous_cleanup_can_finish_within_the_fifteen_second_handoff() {
        let desktop = Desktop::default();
        let stop = Arc::new(AtomicBool::new(false));
        let owner = desktop.claim(stop.clone(), || true, Duration::from_secs(1)).unwrap();
        std::thread::scope(|scope| {
            let next = scope.spawn(|| desktop.claim(Arc::new(AtomicBool::new(false)), || true, Duration::from_secs(15)).unwrap());
            let deadline = Instant::now() + Duration::from_secs(1);
            while !stop.load(Ordering::Acquire) {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            // Acer's old transport needed nine seconds to release all desktop
            // resources. It must retain exclusivity until that cleanup ends.
            std::thread::sleep(Duration::from_secs(9));
            assert!(!next.is_finished());
            drop(owner);
            drop(next.join().unwrap());
        });
    }
    #[test]
    fn revoked_physical_generation_cannot_claim_or_evict() {
        let desktop = Desktop::default();
        let stop = Arc::new(AtomicBool::new(false));
        let owner = desktop
            .claim(stop.clone(), || true, Duration::from_secs(1))
            .unwrap();
        assert!(
            desktop
                .claim(
                    Arc::new(AtomicBool::new(false)),
                    || false,
                    Duration::from_secs(1)
                )
                .is_err()
        );
        assert!(!stop.load(Ordering::Acquire));
        drop(owner);
    }
    #[test]
    fn timeout_does_not_admit_overlapping_desktop_resources() {
        let desktop = Desktop::default();
        let owner = desktop
            .claim(
                Arc::new(AtomicBool::new(false)),
                || true,
                Duration::from_secs(1),
            )
            .unwrap();
        assert!(
            desktop
                .claim(
                    Arc::new(AtomicBool::new(false)),
                    || true,
                    Duration::from_millis(20)
                )
                .is_err()
        );
        drop(owner);
        assert!(
            desktop
                .claim(
                    Arc::new(AtomicBool::new(false)),
                    || true,
                    Duration::from_secs(1)
                )
                .is_ok()
        );
    }
}
