# Ended desktop recovery and startup errors - 2026-10-26

## Observed failure

The dev VM had not rebooted after its 06:36 desktop shutdown. Its kernel was
still running from 03:03:30. KWin and Plasma had exited, the Wayland socket was
gone, and the user graphical-session target was inactive. The FNRDP system
desktop unit was nevertheless active because its startplasma launcher remained
alive. Subsequent PAM authentication succeeded, but prepare() rejected this
unit as still starting or shutting down. PostConnect then returned failure
without delivering a terminal RDP error, producing the apparent silent login.

The old org.kde.Shutdown helper also remained alive in Qt's main event loop.
Read-only authorization checks returned CanReboot=challenge and required
administrator authentication. KDE's logoutAndReboot implementation stops the
graphical session before requesting the system reboot, and its shutdown helper
does not reset its in-progress shutdown state after a backend failure. This is
consistent with the observed abandoned session, but the exact failed historical
reboot request was not captured. Locale changes are not established as its cause.

After recovery, a deliberate logoutAndReboot on the empty test desktop
successfully rebooted the VM at 07:24:54. The D-Bus excerpt records Reboot(true).
This confirms reboot works in the recovered session; it does not establish why
the original request failed. No power authorization policy was changed.

KDE source references:

- https://raw.githubusercontent.com/KDE/plasma-workspace/v6.8.1/startkde/plasma-shutdown/shutdown.cpp
- https://raw.githubusercontent.com/KDE/plasma-workspace/master/libkworkspace/sessionmanagementbackend.cpp

## New connection flow

1. Authenticate, then resume and lock an existing live desktop as before.
2. If only an active FNRDP launcher remains, confirm that KWin is absent and the
   user's graphical-session target is inactive. Require a known launcher age of
   at least the existing 40-second desktop startup allowance. Unknown states,
   live desktops and younger launchers are never retired by this recovery.
3. Stop only that user's obsolete Plasma shutdown helper and desktop launcher.
   Wait at most five seconds for launcher shutdown. Start a fresh PAM desktop
   using the existing locked-start and physical-console protection flow.
4. If startup, handover or console protection fails, record a startup refusal.
   After the PostConnect callback returns, send standard RDP ErrorInfo 7 and
   drain the connection before destroying TLS. Do not recurse into peer events
   from inside the callback.
5. The client displays: "The remote computer could not start or resume your
   desktop. It may still be restarting. Try connecting again." A server refusal
   neither rejects the password nor triggers a weaker-security compatibility
   retry. Other clients receive the standard server-denied-connection code.

Inactive systemd targets can be garbage-collected and lose their timestamps.
The final implementation therefore measures the system launcher's age against
CLOCK_MONOTONIC and checks the target state separately. An earlier comparison
against the inactive target timestamp failed the live fixture and was replaced.

## Validation and deployment

- Release build and CTest passed without compiler warnings: 363 unit tests and
  eight integration tests passed, 35 environment-dependent tests ignored.
- One earlier parallel run stalled in an existing graphics repaint test. Its
  owned test process was stopped. A full serial run passed, then the final
  release build and normal parallel CTest passed (9.66 seconds).
- A bounded, empty desktop-launcher fixture first exercised the startup grace
  period. The real updated client received ErrorInfo 7 and the friendly message,
  exited with the expected failure result, and did not retry weaker security.
- After the same fixture aged past 40 seconds, the host automatically retired
  it, started a locked desktop, protected the physical console and delivered a
  decoded 800x800 AVC420 frame. Guard logs record each transition.
- The deliberate reboot then succeeded. The installed client connected again
  as the first desktop login after boot, using AVC420/libx264 with CPU color
  conversion. The saved snapshot confirms a connected session.
- Both dev VM and shy-pc have the same updated client and host binaries. Root
  package verification reported 63 total files, zero altered files on each.
  Host and account-guard services are active. Existing interactive clients were
  left for the user to restart. The dev source tree also has the corrected Rust
  sources. No dependencies were added.
- Package SHA256 is in startup-package.sha256. Installed binary SHA256 values:
  client c1f97b81206ec2af2271b854bb75b532f6edc8e1cb923dcc2a6a3a143a8573e0;
  host 65b450f015b5ae97d68a9b40a243657cb98296f16e0427f35863920801d93157.

The bounded fixture was replaced by the real desktop and is no longer running.
The VM is online and ready for an interactive connection. The final frame
checks are synthetic/offscreen client checks, not physical-device feel testing.
