# Remote desktop reboot - 2026-10-27

## Reproduced cause

The dev VM reproduced the reported failure with an FNRDP desktop connected
from shy-pc and no SSH login on the host. Plasma stopped its graphical session
and PolicyKit authentication agent, then called logind's `Reboot(true)`.
logind replied with `org.freedesktop.DBus.Error.InteractiveAuthorizationRequired`.
The kernel boot ID stayed `fbc45d17-8419-4e14-bf07-25224a309c88`, the graphical
target was inactive, and `plasma-shutdown` remained alive. The focused wire
evidence is in [failure-excerpt.txt](failure-excerpt.txt).

The retained journal from the original October 26 failure independently shows
the graphical session and authentication agent stopping at 06:36:17, with no
system reboot. The new wire capture establishes the authorization failure for
the reproduced case; the original request was not recorded on the bus.

An SSH login masked this failure: the SSH session kept the account active.
An SSH `CanReboot=challenge` probe was also misleading in the opposite direction:
the same query from the user manager returned `yes` while SSH was connected.
Initial reboot attempts with SSH present therefore succeeded. Closing SSH
before a timer invoked the same Plasma shutdown method reproduced the failure.

FNRDP's existing graphical session must remain on an inactive console VT while
the greeter or another user protects the physical screen. It cannot be made
physically active just to obtain power permissions.

## Change

After authentication and desktop preparation, the root account broker opens a
separate seatless PAM/logind login for that connection, before unlocking the
remote desktop. PID 1 uses the existing `fnrdp-host-session` PAM stack and runs
the Rust login helper as the authenticated account. The helper acknowledges
registration before the broker proceeds. No passwords enter the helper.

This represents the authenticated remote login independently of the inactive
physical VT. Standard logind/PolicyKit active-session policy applies. No
PolicyKit permission grants, authentication bypasses, changes to the physical
seat, or new dependencies are installed. Multiple-user and inhibitor policy
remain logind's responsibility.

Each connection owns a separate transient system unit and private control
socket. Disconnect closes the socket. The login stays for five seconds while
Plasma makes its final power request after KWin's exit closes RDP, then ends.
The root broker independently enforces expiration, including if the user stops
the helper. Binding the unit to the account guard also cleans it up if that
guard stops. Concurrent connections cannot remove each other's registration.

The initial system-registration probe completed an SSH-free reboot, changing
the boot ID to `2987ca68-b821-4a65-a475-0c1b912938f6`.

## Validation

- Release build completed without compiler warnings. All 383 regular tests
  passed serially; 39 environment-dependent tests were ignored. The complete
  output is in [tests.log](tests.log).
- Installed the packaged candidate on dev-vm and restarted its host services.
  Pacman verified 63 files with zero altered files. The host binary SHA256 is
  `5b60278c11c2ea50153836afaedf6dee1d2d383cc41e00d6d43002dcf75ea34b`.
  The package checksum is in [package.sha256](package.sha256).
- The new connection created an active, seatless `fnrdp-host-session` login,
  while the physical console stayed on greeter `c1`. The existing graphical
  session retained its separate console VT.
- Deliberately stopped the account-owned login helper with SIGSTOP, then
  disconnected the client. The root broker stopped its unique transient unit;
  the unit and login disappeared and the physical greeter stayed active.
- Two compiled-candidate reboot cycles passed with SSH closed before the
  desktop's request. In both, the recorded session list contains the graphical
  desktop, its remote login, user manager and greeter, with no SSH session.
  `CanReboot` from the user manager returned `yes`. The boot IDs changed from
  `2987ca68-b821-4a65-a475-0c1b912938f6` to
  `511bb747-4755-4f62-afb8-084a6900c9cf`, then to
  `5f330b57-cac6-4a3f-84fa-f72d5b0b5167`. See [fixed-1.json](fixed-1.json)
  and [fixed-2.json](fixed-2.json).
- A temporary second-user login retained this distribution's existing
  `CanReboot=yes` behavior. Its shipped `reboot-multiple-sessions` policy also
  specifies `allow_active=yes`; no administrator challenge was expected or
  bypassed in this fixture. The temporary account and sessions were removed.
- The temporary policy trace rule was removed before the compiled-candidate
  tests. No policy rules are part of the fix or installed package.

The client runs on shy-pc with Qt's offscreen platform for these lifecycle
tests. Reboot is invoked through Plasma's real
`org.kde.Shutdown.logoutAndReboot` method, rather than root or `systemctl reboot`.
These are actual VM reboots, not simulated shutdown results. Physical-device
graphics feel is unrelated and was not tested. This update was installed only
on dev-vm; the other machines' installed runtimes were not changed.

## Actual Plasma menu click follow-up

At 16:06-16:07 Asia/Jerusalem, opened the normal Wayland FNRDP window on
shy-pc and connected to dev-vm. Used the live window's pointer input to open
Plasma's application menu, click **Restart**, and click **Restart Now** in
Plasma's confirmation screen. No direct shutdown D-Bus method, terminal reboot
command, or simulated shutdown was used for this follow-up. The live window
was observed through a localhost-only test viewer; its clicks were delivered
as mouse events to that FNRDP window and forwarded over the real RDP session.

The diagnostic SSH connection was closed before the menu clicks. The host
rebooted: boot ID changed from `5f330b57-cac6-4a3f-84fa-f72d5b0b5167` to
`7042e535-8ab5-4fc5-80c4-4c923d7bced9`. At 16:07:50, the new boot reported
uptime under one minute. This verifies the actual Plasma-menu route in
addition to the earlier direct invocation of the same Plasma action.

## References

- [Plasma shutdown ordering](https://github.com/KDE/plasma-workspace/blob/v6.8.1/startkde/plasma-shutdown/shutdown.cpp)
- [PAM/logind session classes](https://www.freedesktop.org/software/systemd/man/latest/pam_systemd.html)
