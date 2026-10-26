# Immediate graphics policy - 2026-10-26

Policy-only build, before the cold-boot renderer correction. The dev VM has a
Bochs adapter without a DRM render node and uses libx264. Its installed package
was upgraded from repository 2026.10-6 to the complete local 2026.11-1 candidate.
The comparison VM's installed package was not changed; its test client ran from
a temporary executable with isolated configuration and session-only certificate
acceptance after the host identity had been verified over SSH.

- `policy-validation.txt`: Cargo/CTest results and compiler warning counts.
- `policy-package.sha256`: the exact policy-only package installed on the dev VM.
- `live-policy.json`: measured client status from a real TLS connection. The
  host journal independently confirmed AVC420/libx264 and encrypted UDP.

One earlier parallel test run hit the existing pointer observer disconnect
timing assertion. An immediate full Cargo rerun and subsequent CTest both
passed. No pointer observer implementation or test was changed.

The tests exercise codec selection, hardware failure followed by fresh AVC420
history, actual CPU encode/decode and independent surface updates. They do not
replace live hardware AV1/full-color validation. The FNRDP-to-Windows client
codec configuration and its regression tests are unchanged.
