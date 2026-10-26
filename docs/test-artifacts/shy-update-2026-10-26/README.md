# Shy-pc client and host update - 2026-10-26

Built source revision `95c4962f4033d1880b4fc7b8c42b9804e7178c73` natively on
shy-pc, with its Radeon RX 7800 XT and DRM render node. Installed the complete
local 2026.11-1 package, updating both client and host from 2026.10-6.

- Release build and CTest pass with no compiler warnings: 361 unit tests and
  8 integration tests passed, with 35 environment-dependent tests ignored.
- Separately passed three otherwise ignored hardware tests: GPU color-plane
  conversion against the protocol reference, independent AVC444v2 hardware
  encoding/CPU-and-GPU decoding comparisons, and AV1 hardware encoding/CPU-and-GPU
  decoding comparisons. The latter two test independent 2560x1440 and 1920x1080
  outputs using the Radeon OpenGL renderer. These are headless codec tests,
  rather than a live hardware-to-hardware RDP transport test.
- Verified every staged path was present in the package integrity manifest
  before installation. Corrected root ownership on two pre-existing FNRDP
  directories, without recursive ownership changes. Final root package check:
  **63 total files, 0 altered files**.
- The host, per-user worker and router are active; TCP port 3389 is listening.
- The installed client starts and renders its launcher successfully in an
  isolated offscreen process. That process exited normally. The test renderer
  flags apply only to that process; no user client was terminated or restarted.
- The user can restart their existing client to load the updated executable.

`verification.json` records executable hashes and test results. `package.sha256`
identifies the exact installed candidate. This local test package has not been
published to the FluffNet repository. The PR description retains only the
requested Fixed and Added features sections.
