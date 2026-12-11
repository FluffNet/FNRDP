//! Standard RDP ARC grants, held only in the root account broker's memory.
//! The TLS verifier is HMAC-MD5(random, 32 zero bytes), as MS-RDPBCGR 5.5
//! requires. It is a bearer proof inside TLS, not a replacement password.
use crate::crypto;
use std::{
    ffi::c_void,
    fs,
    os::unix::fs::MetadataExt,
    time::{Duration, Instant},
};

pub const WINDOW: Duration = Duration::from_secs(120);
pub const ROTATE: Duration = Duration::from_secs(3600);
#[link(name = "crypto")]
unsafe extern "C" {
    fn EVP_md5() -> *const c_void;
    fn HMAC(
        md: *const c_void,
        key: *const c_void,
        key_len: i32,
        data: *const u8,
        data_len: usize,
        out: *mut u8,
        out_len: *mut u32,
    ) -> *mut u8;
    fn CRYPTO_memcmp(a: *const c_void, b: *const c_void, len: usize) -> i32;
}
fn hmac(key: &[u8; 16], data: &[u8]) -> Result<[u8; 16], String> {
    let mut out = [0; 16];
    let mut length = 0;
    if unsafe {
        HMAC(
            EVP_md5(),
            key.as_ptr().cast(),
            16,
            data.as_ptr(),
            data.len(),
            out.as_mut_ptr(),
            &mut length,
        )
    }
    .is_null()
        || length != 16
    {
        crypto::erase(&mut out);
        return Err("Cannot initialize standard RDP reconnect verification".into());
    }
    Ok(out)
}
pub struct Cookie {
    pub id: u32,
    pub random: [u8; 16],
}
impl Drop for Cookie {
    fn drop(&mut self) {
        crypto::erase(&mut self.random);
    }
}
pub struct Request {
    pub id: u32,
    pub proof: [u8; 16],
}
impl Drop for Request {
    fn drop(&mut self) {
        crypto::erase(&mut self.proof);
    }
}
impl Request {
    pub fn decode(bytes: &[u8; 28]) -> Option<Self> {
        if u32::from_le_bytes(bytes[..4].try_into().ok()?) != 28
            || u32::from_le_bytes(bytes[4..8].try_into().ok()?) != 1
        {
            return None;
        }
        Some(Self {
            id: u32::from_le_bytes(bytes[8..12].try_into().ok()?),
            proof: bytes[12..].try_into().ok()?,
        })
    }
    pub fn encode(&self) -> [u8; 28] {
        let mut out = [0; 28];
        out[..4].copy_from_slice(&28u32.to_le_bytes());
        out[4..8].copy_from_slice(&1u32.to_le_bytes());
        out[8..12].copy_from_slice(&self.id.to_le_bytes());
        out[12..].copy_from_slice(&self.proof);
        out
    }
}
#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    device: u64,
    inode: u64,
    modified: i64,
    modified_ns: i64,
    changed: i64,
    changed_ns: i64,
    size: u64,
}
fn stamp(path: &str) -> Result<Option<Stamp>, String> {
    let m = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    Ok(Some(Stamp {
        device: m.dev(),
        inode: m.ino(),
        modified: m.mtime(),
        modified_ns: m.mtime_nsec(),
        changed: m.ctime(),
        changed_ns: m.ctime_nsec(),
        size: m.len(),
    }))
}
#[derive(Clone, PartialEq, Eq)]
pub struct Policy(Vec<Option<Stamp>>);
impl Policy {
    pub fn read(user: &str) -> Result<Self, String> {
        // Metadata only: no shadow password hashes are read, copied or cached.
        // Conservatively revoke all grants if any local account database changes.
        let mut policy = Vec::new();
        for path in [
            "/etc/passwd",
            "/etc/shadow",
            "/etc/pam.d/fnrdp-host",
            "/etc/pam.d/system-remote-login",
            "/etc/pam.d/system-login",
            "/etc/pam.d/system-auth",
        ] {
            policy.push(stamp(path)?);
        }
        if policy[..3].iter().any(Option::is_none) {
            return Err("Account policy unavailable".into());
        }
        policy.push(stamp(&format!("/run/fnrdp-seat/takeover-{user}"))?);
        Ok(Self(policy))
    }
}
#[derive(Clone, PartialEq, Eq)]
pub struct Epoch {
    pub policy: Policy,
    sessions: Vec<String>,
}
impl Epoch {
    pub fn read(user: &str, uid: u32) -> Result<Self, String> {
        let policy = Policy::read(user)?;
        let mut sessions = super::guard::sessions(uid);
        sessions.sort();
        if sessions.is_empty() || !super::session::resumable(uid) {
            return Err("The original desktop is no longer available".into());
        }
        Ok(Self { policy, sessions })
    }
}
pub fn revoke_for_takeover(user: &str) -> Result<(), String> {
    if super::auth::uid() != 0 || !super::auth::valid_user(user) {
        return Err("Invalid takeover revocation".into());
    }
    let root = std::path::Path::new("/run/fnrdp-seat");
    if !root.exists() {
        return Ok(());
    }
    crate::storage::atomic_write(
        &root.join(format!("takeover-{user}")),
        &crypto::random::<16>()?,
        true,
    )
}
struct Ticket {
    id: u32,
    verifier: [u8; 16],
    epoch: Epoch,
    issued: Instant,
    detached: Option<Instant>,
}
impl Drop for Ticket {
    fn drop(&mut self) {
        crypto::erase(&mut self.verifier);
    }
}
#[derive(Default)]
pub struct Tickets {
    ticket: Option<Ticket>,
}
impl Tickets {
    pub fn clear(&mut self) {
        self.ticket = None;
    }
    pub fn issue(&mut self, epoch: Epoch, now: Instant) -> Result<Cookie, String> {
        let id = self
            .ticket
            .as_ref()
            .filter(|ticket| ticket.epoch == epoch && ticket.detached.is_none())
            .map(|ticket| ticket.id);
        self.clear();
        let cookie = Cookie {
            id: id.unwrap_or(u32::from_le_bytes(crypto::random()?).max(1)),
            random: crypto::random()?,
        };
        self.ticket = Some(Ticket {
            id: cookie.id,
            verifier: hmac(&cookie.random, &[0; 32])?,
            epoch,
            issued: now,
            detached: None,
        });
        Ok(cookie)
    }
    pub fn detach(&mut self, now: Instant) {
        if let Some(ticket) = &mut self.ticket {
            ticket.detached = Some(now);
        }
    }
    pub fn waiting_for_detach(&self, request: &Request, epoch: &Epoch, now: Instant) -> bool {
        self.ticket.as_ref().is_some_and(|ticket| {
            ticket.epoch == *epoch
                && ticket.detached.is_none()
                && now.duration_since(ticket.issued) < ROTATE
                && request.id == ticket.id
                && unsafe {
                    CRYPTO_memcmp(
                        request.proof.as_ptr().cast(),
                        ticket.verifier.as_ptr().cast(),
                        16,
                    )
                } == 0
        })
    }
    pub fn consume(&mut self, request: &Request, epoch: &Epoch, now: Instant) -> bool {
        let Some(ticket) = &self.ticket else {
            return false;
        };
        if &ticket.epoch != epoch
            || now.duration_since(ticket.issued) >= ROTATE
            || ticket
                .detached
                .is_some_and(|at| now.duration_since(at) >= WINDOW)
        {
            self.clear();
            return false;
        }
        if ticket.detached.is_none()
            || request.id != ticket.id
            || unsafe {
                CRYPTO_memcmp(
                    request.proof.as_ptr().cast(),
                    ticket.verifier.as_ptr().cast(),
                    16,
                )
            } != 0
        {
            return false;
        }
        self.clear(); // One successful use. The reconnected client receives a new grant.
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn epoch() -> Epoch {
        Epoch {
            policy: Policy(vec![]),
            sessions: vec!["original-session".into()],
        }
    }
    fn request(cookie: &Cookie) -> Request {
        Request {
            id: cookie.id,
            proof: hmac(&cookie.random, &[0; 32]).unwrap(),
        }
    }
    #[test]
    fn standard_hmac_matches_rfc_2104_vector() {
        assert_eq!(
            crypto::hex(&hmac(&[0x0b; 16], b"Hi There").unwrap()),
            "9294727a3638bb1c13f48ef8158bfc9d"
        );
    }
    #[test]
    fn grants_require_a_drop_and_are_one_use_only() {
        let now = Instant::now();
        let mut tickets = Tickets::default();
        let cookie = tickets.issue(epoch(), now).unwrap();
        let request = request(&cookie);
        assert!(tickets.waiting_for_detach(&request, &epoch(), now));
        let mut invalid = Request {
            id: request.id,
            proof: request.proof,
        };
        invalid.proof[0] ^= 1;
        assert!(!tickets.waiting_for_detach(&invalid, &epoch(), now));
        assert!(!tickets.consume(&request, &epoch(), now));
        tickets.detach(now);
        assert!(!tickets.waiting_for_detach(&request, &epoch(), now));
        let mut forged = Request {
            id: request.id,
            proof: request.proof,
        };
        forged.proof[7] ^= 1;
        assert!(!tickets.consume(&forged, &epoch(), now));
        assert!(tickets.consume(&request, &epoch(), now));
        assert!(!tickets.consume(&request, &epoch(), now));
    }
    #[test]
    fn rotation_revocation_expiry_and_desktop_change_reject_old_proofs() {
        let now = Instant::now();
        for reason in 0..5 {
            let mut tickets = Tickets::default();
            let cookie = tickets.issue(epoch(), now).unwrap();
            let request = request(&cookie);
            tickets.detach(now);
            let mut current = epoch();
            let mut at = now;
            match reason {
                0 => {
                    tickets.issue(epoch(), now).unwrap();
                    tickets.detach(now);
                }
                1 => tickets.clear(),
                2 => at += WINDOW,
                3 => current.sessions[0] = "new-login".into(),
                _ => current.policy.0.push(None),
            }
            assert!(
                !tickets.consume(&request, &current, at),
                "revocation case {reason}"
            );
        }
    }
    #[test]
    fn malformed_protocol_fields_are_rejected() {
        let request = Request {
            id: 17,
            proof: [9; 16],
        };
        let encoded = request.encode();
        assert_eq!(Request::decode(&encoded).unwrap().id, 17);
        for offset in [0, 4] {
            let mut bad = encoded;
            bad[offset] ^= 1;
            assert!(Request::decode(&bad).is_none());
        }
    }
}
