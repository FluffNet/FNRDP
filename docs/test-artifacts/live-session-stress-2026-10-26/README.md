# Live-session recovery and stress verification - 2026-10-26

Target: running Fluff Linux ISO, fluff@192.168.0.37, 8 GB RAM, retained
native/autologin desktop session 1. This tests the installed candidate on the
running ISO, not a newly rebuilt ISO boot. Existing user applications and the
retained compositor were preserved. No disk operations were performed in Disks.

## Application-launch recovery

After the earlier physical handoff, Disks failed with "cannot open display" and
Plasma reported "Remote peer disconnected". The per-user activation environment
had no WAYLAND_DISPLAY, DISPLAY or XAUTHORITY, and still named duplicate launcher
session 36/tty3 instead of retained desktop 1/tty1. Restoring those values from
the retained compositor fixed the actual Disks launch; the user confirmed it.

The candidate restores only the relevant display/session variables into D-Bus
and the systemd user manager after local handoff. It resolves the account's
actual KWin bus owner and arguments, validates its UID, Wayland socket and X11
authority path, and obtains the physical VT from logind. It does not assume
wayland-0, import the whole process environment, or change audio timing.
Activation recovery requires the account's active primary local Wayland desktop
and no active RDP session. Existing output restoration still runs independently
if the activation update is ineligible or unavailable.

Two parser regression tests cover alternate display numbers, Wayland-only
compositors, missing/invalid sockets, foreign authority paths and invalid X11
display identifiers.

## Live stress results

- Thirty live resolution changes through 1024x768, 1280x720, 1366x768,
  1600x900 and 1920x1080. All thirty reported the exact requested delivered
  dimensions, remained connected and used H.264 AVC420 with software encoding
  and CPU conversion. The final decoded framebuffer was saved and inspected.
- Twenty-four authenticated connections and clean disconnections, in two
  batches of twelve, with a decoded framebuffer on every connection. No failed
  connection or additional user desktop session appeared. Each complete probe
  took about ten seconds, including its intentional post-startup wait; this is
  not a login-latency benchmark.
- The first batch ran partly under a bounded two-worker CPU load, capped at
  150% CPU and 384 MB memory, for 65 seconds. Its measured peak memory was
  approximately 160 MB. The load unit ended and left no workers running.
- Forty deliberately cleared display-context recovery cycles all restored the
  retained compositor's real display variables and session ID. The recovery
  helper also succeeded with its inherited display variables removed.
- One hundred twenty fresh GTK4 initialization processes passed, split evenly between
  Wayland and X11, using the user manager's recovered environment. They did not
  require closing or restarting the user's running Disks application. X11
  emitted occasional Mesa DRI3 acceleration warnings on this VM, without a
  display initialization failure.
- Three service restart cycles passed after bounded readiness waits for the
  discovery service, router, seat broker, worker and account guard. An initial
  harness assertion checked asynchronous workers too early; adding readiness
  waits corrected the test. Package integrity under root reported 63 files,
  zero altered files. The unprivileged check could not read the root-only CUPS
  backend and was not treated as an integrity failure.
- No failed system/user units, new journal errors or coredumps were found in
  the test interval. The existing compositor and Plasma shell survived.

Plasma's RSS initially increased during display/reconnect churn. The second
batch started at 1,430,300 KiB and ended at 1,422,748 KiB, rather than continuing
linear growth. This short run does not establish long-soak memory behavior.
Existing inactive duplicate launcher sessions 17 and 36 remained; these tests
neither created further user desktop sessions nor attempted to terminate the
shared Plasma launchers.

## Build and coverage limits

Final release compilation had no compiler warnings. CTest passed with serial
Rust execution: 368 unit tests and eight integration tests passed, 35 tests
ignored. A parallel rerun stalled in the existing
recreated_graphics_surface_receives_a_complete_avc444_picture test on the build
PC and was terminated after about 173 seconds. The earlier parallel run passed;
the final complete serial run passed in 30.41 seconds. Both outcomes are kept
in the logs rather than hiding the interrupted run.

The initial and final candidates differ only in retaining the existing layout
fallback when activation recovery is ineligible. The final package was installed
on the live VM and its recovery/GTK checks repeated. Package hash is recorded
in activation-package.sha256.

The return to session 1 in this automated run used authorized administrator
activation and unlock, rather than a new human PAM sign-in. A real local
sign-in had already been verified for the preceding seat-handoff fix. These
checks do not substitute for another complete display-manager authentication
round trip, physical audio listening, native input feel, a fresh ISO boot, or a
long unattended soak. The client playback synchronization path was unchanged.
