//! Per-session certificate decisions and bounded security compatibility.
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Decisions {
    accepted: BTreeMap<(String, u16, String), u32>,
    pub rejected: bool,
}
impl Decisions {
    pub fn compatibility_retry(&self, protocol: u32, error: u32) -> bool {
        // ERRINFO is a deliberate server refusal/termination, not a security
        // negotiation failure. Do not retry sign-in with weaker security.
        matches!(protocol, 8 | 2 | 1) && error != 0 && error >> 16 != 1 && !self.rejected
    }
    pub fn accepted(&self, host: &str, port: u16, fingerprint: &str) -> Option<u32> {
        self.accepted
            .get(&(host.into(), port, fingerprint.into()))
            .copied()
    }
    pub fn record(&mut self, host: &str, port: u16, fingerprint: &str, decision: u32) {
        self.rejected |= decision == 0;
        if matches!(decision, 1 | 2) && !fingerprint.is_empty() {
            self.accepted
                .insert((host.into(), port, fingerprint.into()), decision);
        }
    }
}

pub fn compatibility_arguments(args: &str, protocol: u32) -> String {
    args.lines()
        .map(|arg| {
            let Some(options) = arg.strip_prefix("/sec:") else {
                return arg.to_owned();
            };
            let options = options
                .split(',')
                .map(|option| match (option, protocol) {
                    ("ext:on", 8 | 2 | 1) => "ext:off",
                    ("nla:on", 2 | 1) => "nla:off",
                    ("tls:on", 1) => "tls:off",
                    _ => option,
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("/sec:{options}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepted_certificate_is_scoped_and_rejection_blocks_retry() {
        let mut decisions = Decisions::default();
        assert!(decisions.compatibility_retry(8, 1));
        assert!(decisions.compatibility_retry(2, 1));
        assert!(decisions.compatibility_retry(1, 1));
        for (protocol, error) in [(8, 0), (2, 0), (1, 0), (0, 1), (4, 1),
            (8, 0x10007), (2, 0x10007), (1, 0x10007), (1, 0x10001)] {
            assert!(!decisions.compatibility_retry(protocol, error));
        }
        decisions.record("host", 3389, "fingerprint-a", 2);
        assert_eq!(decisions.accepted("host", 3389, "fingerprint-a"), Some(2));
        for (host, port, fingerprint) in [
            ("other", 3389, "fingerprint-a"),
            ("host", 3390, "fingerprint-a"),
            ("host", 3389, "fingerprint-b"),
        ] {
            assert_eq!(decisions.accepted(host, port, fingerprint), None);
        }
        decisions.record("host", 3389, "", 2);
        assert_eq!(decisions.accepted("host", 3389, ""), None);
        decisions.record("host", 3389, "fingerprint-b", 0);
        assert_eq!(decisions.accepted("host", 3389, "fingerprint-b"), None);
        assert!(!decisions.compatibility_retry(8, 1));
    }
}
