# Session controls and sleep inhibitor icons

The client and host pass their installed desktop-entry IDs to logind. Plasma resolves the client as FNRDP with `krdc`, and the host as FNRDP Host with `preferences-system-network-remote`. The live Plasma inhibition model reported both icons available while the client and host inhibitors were active. See `inhibitor-icons.json` and the read-only `tests/live/InhibitorIcons.qml` probe.

Main settings has no mouse capture/release actions or shortcut note. Session Quick settings retains Release mouse and the Win+Alt+M note. Capture mouse buttons were removed; automatic application-requested capture and cleanup are unchanged. Quick settings now uses the same microphone passthrough wording as main settings.

Validation: release build, strict all-target Clippy, and 201 passing library tests (21 ignored). Main settings was rendered offscreen and its existing tab/overflow capture checks passed. Quick settings was captured from Acer's live session. Release mouse and Win+Alt+M cleared simulated capture requests; this was not a physical relative-mouse device test.

The final client and host were installed on shy-pc, Acer, dev VM and test VM. All 22 packaged runtime files have identical SHA-256 hashes across those four machines (`installed.sha256`). Acer was left connected to shy-pc over ZeroTier. No graphics performance claims are part of this change.
