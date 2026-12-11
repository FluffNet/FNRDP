# Maximize-to-fullscreen client behavior - 2026-10-26

The new maximizeToFullscreen option defaults to 1. Both expanded Display options
and Quick Settings > Display edit the same saved option. Checked means native
maximize enters the existing fullscreen/monitor projection and hides minimize,
fullscreen/restore and disconnect buttons on the bar while windowed. Fullscreen
keeps these buttons visible. Unchecked preserves normal native maximizing and
keeps the bar buttons available, including the explicit fullscreen toggle.

The preference is local UI behavior, applies immediately without a reconnect,
and is saved in .rdp profiles using fnrdp maximize to fullscreen:i:0/1. Existing
standard Windows .rdp settings are unchanged. Missing extension defaults to 1.

## Verification

- Release build completed without compiler warnings. The serial CTest run
  passed all 376 regular tests (368 unit and eight integration tests), with
  35 environment-dependent tests ignored. Extended existing profile/default
  and live-option regression assertions cover the new setting.
- Offscreen live RDP verification passed the checked and unchecked paths.
- An isolated KWin virtual Wayland compositor connected the candidate client
  to idle test VM 192.168.0.24, rather than touching the active shy-pc/dev-vm
  RDP sessions. Final native run passed all 42 agent commands, including
  maximize to fullscreen, restoring the window, immediate opt-out, normal
  maximizing, explicit bar fullscreen/restore, re-enabling the preference,
  both settings checkboxes, and clean disconnect. Screenshots here come from
  that final native run. QQuickWindow captures show client content without
  compositor-owned title-bar decorations. This is not a physical mouse-feel
  or fresh multi-monitor topology verification.
- Native testing caught a real restore loop that the offscreen platform did
  not expose. After showNormal(), Wayland briefly reported the old maximized
  state (Windowed -> Maximized within 3 ms). The new handler originally
  interpreted that as another maximize request. When a fullscreen projection
  is still active and not suspended, it now finishes restoring the normal
  window instead of starting fullscreen again. The final native run verifies
  this corrected path using the actual bar button's click handler.
- Existing playback-popup check passed; Resources retains index 1.
  Existing connection-bar check also passed, including four docking edges,
  grip hover/drag, resizing, auto-hide and reveal.
- Isolated desktop portal/wallet activation emitted warnings on its private
  bus. The client did not require wallet access. No QML TypeError,
  ReferenceError or binding-loop diagnostics appeared in the final client log.

The initial harness passed relative XDG directories, which the application
correctly rejected in favor of the real user's preferences. This inadvertently
changed shy-pc's saved client target to the test VM, disabled the disconnect
prompt and changed the launcher expansion preference. The final harness uses
absolute private directories. The disconnect prompt was re-enabled and the
original compact launcher restored; the test target remains in saved/recent
client entries. Host settings and running sessions were not changed.

The initial client-only installation used an atomic replacement. After the user
requested a full sync, the final stripped package was installed on shy-pc,
dev-vm and the test VM. Shy-pc and dev-vm package integrity checks reported
63 files, zero altered files; all five relevant FNRDP services were active.
The test VM initially reported 24 shared system-directory UID/GID mismatches:
its existing /etc, /usr and related directories belonged to UID/GID 1000.
The package manifest correctly requires root ownership. These exact package
listed directories were repaired non-recursively, without changing file
contents or restarting services. Acer was unreachable and was not updated.

The installed binaries on all three machines match the package's stripped
binaries. SHA256:
- client: e4b5bfc08a383aaa3f078ac23f5f696503234b049b3c8907393a3c0ccab664ca
- host: a26701340beb56a7c66c0435bb2d822fb855b340f0acc0357896a85c758c4072

Host restarts were authorized for the full sync. No additional shy-pc restart
was performed after the user said they were reconnecting. The newly launched
client loads the updated Display settings automatically.
