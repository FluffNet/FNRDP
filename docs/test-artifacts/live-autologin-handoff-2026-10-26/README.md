# Retained native/autologin desktop handoff - 2026-10-26

## Reproduced failure

The live ISO originally autologged fluff into session 1 on tty1. FNRDP reused
that existing desktop for an isolated RDP verification connection. After the
connection ended, a physical Plasma Login sign-in authenticated successfully,
but started another startplasma launcher in session 17 on tty3. There was still
only one KWin compositor and Plasma shell, belonging to the original desktop.
Session 17 became active while session 1 remained inactive and locked. This
left the display on the old sign-in image instead of the desktop.

The existing physical-handoff observer tracked only FNRDP-created desktops.
It excluded the pre-existing native/autologin session, then discarded a handoff
when a newly registered user session appeared. Both conditions missed this case.

After verifying session 17 was the authenticated, active local fluff session
and no RDP session remained, the original session was manually activated, its
saved output layout restored and its lock released. Session 1 became active,
the real display was enabled and the screen locker reported false. The user
confirmed the desktop was visible and responsive. No desktop or app was killed.

## Candidate behavior

- Snapshot retained local Wayland user desktops on seat0 after the authenticated
  physical PAM handoff. Include a native or autologin desktop reused by RDP.
- Prefer logind's primary graphical Display session, so duplicate launchers do
  not become alternative recovery targets. If no primary display is available,
  accept only a single unambiguous graphical session.
- Recognize a new Wayland session of the same authenticated account as a
  duplicate launcher. Wait one second for the display manager's explicit VT
  switch to settle, inside the existing eight-second handoff window.
- Revalidate the target's account, compositor, graphical state and seat, and
  require that no new RDP session has become active. Activate the retained
  desktop, restore its output layout and unlock only that authenticated target.
- Preserve the previous bounded recovery after greeter replacement. A different
  user's login, a text console, another seat, remote/closing sessions, missing
  state or ambiguous targets cannot authorize this recovery.

Regression tests cover native/autologin session eligibility, rejection of other
seats/types/states, primary-display selection, ambiguity, and same-account versus
different-account duplicate logins. Release build and CTest passed without
compiler warnings: 366 unit tests and eight integration tests passed, with 35
environment-dependent tests ignored.

## Automatic live verification

Installed the final candidate on the running live VM. Package verification
reported 63 files, zero altered files, and all required host services active.
An isolated FNRDP client authenticated, received an AVC420 desktop, and then
disconnected cleanly. The user performed a new physical sign-in through the
real Plasma Login screen without further manual activation or unlock commands.

The seat broker logged "Restored the authenticated retained desktop after login
handoff for fluff". ActiveSession and the user's primary Display both returned
to session 1, the compositor was unlocked, and hosting remained on. The user
confirmed "Desktop recovered automatically". See verified-handoff.txt and
rdp-connection.json. This validates a real RDP-to-local handoff of the retained
native autologin desktop on the live VM, not a newly rebuilt ISO boot.

Plasma Login still registers an additional inactive launcher session on tty3.
The fix returns to the actual primary desktop; it does not kill those shared
per-user Plasma launchers or replace display-manager session management.

Primary API reference: [systemd login1's primary graphical Display](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.login1.html).
