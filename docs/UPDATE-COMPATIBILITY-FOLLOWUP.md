# FNRDP update compatibility and release follow-up

Recorded: 2026-10-22

Update, 2026-12-07: the pointer adapter version gate and private member-offset
dependencies are replaced in 2026.12-2. See [pointer compatibility](POINTER-COMPATIBILITY.md).
The implementation/evidence below records the earlier state; the broader
release compatibility follow-up remains separate.

Status: deferred. Fluff Linux's new ISO is due today, and Harry is installing
it today. This document records future work; it does not introduce a new
updater, change the ISO, or establish release readiness. More testing and
potential improvements remain before deciding the next revision is complete.

## Intended result

Users should receive a working FNRDP installation through ordinary system
updates, without manually rebuilding components after KDE updates. This covers
the entire client and host: desktop capture, input, virtual displays, scaling,
multi-monitor behavior, audio, hardware encoding/decoding, settings and session
lifecycle. It is not limited to automatic mouse locking.

Some components may still require rebuilding internally. The goal is to make
that the responsibility of Fluff's build and packaging infrastructure, rather
than each user's responsibility. One unchanged binary cannot be assumed to
remain compatible with every future system library.

## Current implementation and evidence

- The last pushed FNRDP source revision at the time of this note is
  `3423e4570f932e743ea914609ee791c09b3af649`.
- The client and most host integration use system libraries and versioned
  interfaces. Their compatibility boundaries still need an explicit audit.
- The compositor adapter additionally uses typed KWin interfaces to read
  pointer-lock state and the current cursor position. It currently checks the
  exact runtime KWin version against its build version.
- The original adapter was built against KWin 6.8.0. After shy-pc and Acer
  installed KDE 6.8.1, the adapter alone was rebuilt against KWin 6.8.1 and
  installed on both. The main client and host binaries were unchanged.
- The matching 6.8.1 adapter entrypoint is
  `bbf0972a20980eefd/main.qml`. Installed runtime hashes matched between shy-pc
  and Acer after that replacement.
- The planned reboot and installed-client connection test after the 6.8.1
  update had not been confirmed when this note was written. Build success and
  matching installed hashes are not substitutes for that runtime test.
- No automatic rebuild, dependency-triggered delivery, compatibility CI matrix
  or coordinated KDE/FNRDP update mechanism has been implemented by this work.

KWin explicitly documents that binary compositor extensions require rebuilding
for new releases. Removing FNRDP's version check would not establish binary
compatibility. A successful link or symbol lookup alone is also insufficient.

References:

- [KWin binary extension compatibility](https://github.com/KDE/kwin/blob/master/src/plugin.h)
- [Arch package transaction hooks](https://man.archlinux.org/man/alpm-hooks.5)
- [Mouse regression implementation and evidence](../artifacts/mouse-source-2026-10-22/README.md)
- [Audio recovery evidence](../artifacts/audio-recovery-2026-10-22/README.md)
- [Broader game and input test record](../artifacts/game-input-2026-10-21/README.md)

## Compatibility work to resume after the ISO

### 1. Audit all dependency boundaries

Document each component's dependencies, how compatibility is checked, and what
happens when its requirements are not met. Include:

| Area | Questions to resolve |
| --- | --- |
| Client UI and settings | Qt, KDE Frameworks, QML imports, KCM loading and packaged resources |
| Compositor integration | KWin SDK/API coupling, adapter selection and lifecycle cleanup |
| Capture and displays | KDE Wayland protocol versions, PipeWire formats/metadata, virtual outputs, scaling and refresh rates |
| Remote protocol | FreeRDP ABI assumptions, generated bindings, channel negotiation and third-party client fallback |
| Graphics | FFmpeg ABI, VA-API/NVIDIA support, conversion, codec negotiation and decoder fallback |
| Audio and devices | PipeWire/PulseAudio routing, device changes, recovery, microphones and session isolation |
| Sessions and installation | PAM, systemd, physical-seat protection, upgrades, removal and recovery |

Prefer stable public interfaces and runtime capability negotiation where they
can provide the required behavior. Identify any remaining private interfaces
explicitly. Keep application behavior in Rust/QML and restrict native glue to
the necessary typed bindings.

### 2. Decide the packaging boundary

Evaluate separating the small KWin-specific adapter into a package that can be
rebuilt independently of the main client and host. Declare accurate build and
runtime dependencies in every supported packaging path, including
`packaging/PKGBUILD`, `.PKGINFO` and staging/install scripts.

The intended distribution workflow is:

1. A candidate KDE or relevant dependency update enters the build pipeline.
2. Rebuild the affected FNRDP components against it.
3. Run compatibility and regression tests before publication.
4. Publish matching packages with dependencies that prevent unsupported
   combinations from being installed silently.
5. Deliver them through the normal Fluff system update mechanism.

Do not introduce an independent privileged FNRDP downloader or background
update poller. A local package hook could detect a mismatch or provide a
source-build fallback, but should not silently require compilers on every
user's machine. Any automatic local build design needs separate testing and
clear failure reporting; it has not been selected or implemented.

### 3. Handle an update while an old desktop is still running

Installed KWin and running KWin can have different versions until logout or
reboot. Select an adapter for the running compositor, preserve needed old
adapter builds, and make the new build available for the next session.

Do not overwrite a mapped adapter library in place, automatically restart KWin,
or disrupt an active RDP session to finish a package update. Test normal
upgrades, failed builds, rollbacks and removal of obsolete adapter versions.

Keep machines on the same FNRDP source revision. Adapter binaries may differ
when their KWin versions differ; identical hashes are required only for builds
targeting the same dependency environment. Record both source revision and
adapter compatibility instead of treating all binaries as interchangeable.

### 4. Reduce future rebuild requirements where practical

Investigate whether the remaining KWin-specific access can use a stable public
interface, or whether a small upstream API addition is appropriate. There is
no implemented replacement in this revision. Do not infer capture from cursor
visibility or assume that every KDE patch release is binary-compatible.

## Tests still needed

- [ ] Reboot shy-pc into KDE 6.8.1 and connect using the installed Acer client.
- [ ] Confirm automatic lock, camera movement, menu release/relock,
  Win+Alt+M and reconnect with the actual post-upgrade compositor.
- [ ] Test a fresh installation of today's ISO, including host/client packages,
  KCM availability, services, permissions and required system dependencies.
- [ ] Repeat cold boot, physical login/logout, host restart, disconnect and
  network/router interruption recovery.
- [ ] Retest multi-monitor layouts, differing scales, portrait/landscape,
  refresh-rate reporting, cross-monitor dragging and window coordination.
- [ ] Exercise capture and hardware encode/decode with busy scenes, window
  dragging and maximize/restore; distinguish capture, encode, network, decode
  and presentation bottlenecks.
- [ ] Recheck audio continuity, synchronization, hotplug and recovery after
  endpoint/driver failure, plus microphone device visibility in KDE.
- [ ] Retest Windows App on macOS and Windows 10/11 clients, including codec
  negotiation, resolution/scaling, fallback and repeated reconnects.
- [ ] Retest Overwatch hero selection/respawn and focus transitions. The user's
  correction is that its pointer became stuck, rather than exhibiting TF2's
  camera snap-back. The TF2 fix does not establish this issue is resolved.
- [ ] Keep native Wayland, Source games, Proton and Flatpak applications in
  the input regression matrix. Report physical feel separately from synthetic
  count checks.
- [ ] Verify that no active RDP session means no retained capture/input
  observer or additional recurring compatibility work, and that one user's
  session does not alter another user's input, audio or physical desktop.

## Completion criteria for the deferred update work

- A supported dependency update can be installed through the normal package
  manager without manual FNRDP rebuilding or broken adapter selection.
- Existing sessions survive an update where supported; any required logout or
  reboot is handled clearly without an automatic compositor restart.
- Unsupported combinations fail safely and visibly rather than silently
  disabling an expected feature.
- The relevant regression matrix passes and its limits are recorded.
- Source, packages and machine installation records identify the same FNRDP
  revision and the correct adapter for each machine's KWin version.

The user will compile/test further before finalizing revision 3. Revision 4
can cover additional missed cases and subsequent improvements. Do not mark
either revision complete solely because this plan exists.
