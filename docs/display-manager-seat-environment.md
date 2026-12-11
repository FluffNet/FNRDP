# Display manager seat environment

FNRDP-created Plasma sessions had XDG_SEAT but no XDG_SEAT_PATH. KDE's
Switch User action therefore stopped with `Cannot switch user: XDG_SEAT_PATH
not set`, without calling the display manager. Returning to the same desktop
physically did not repair its already-running Plasma environment.

Before starting Plasma, FNRDP now reads the PAM session's actual logind seat,
resolves the corresponding FLLM/SDDM object against the display manager's
advertised Seats property, and passes XDG_SEAT_PATH to the child and the
D-Bus/systemd user activation environment. This covers systemd-launched
plasmashell rather than only the startplasma process. Physical desktop
activation recovery uses the same lookup instead of assuming seat0.

There is no fallback to another seat's object. An unseated session, missing
object or unavailable display manager gets no usable seat path. A stale path
is cleared from D-Bus activation and removed from the systemd environment.
No remote-specific Switch User restriction, authentication change or session
handoff change is introduced.

## Verification on dev-vm

- Target: mai@192.168.0.93, FLLM 2026.12-3. The previous FNRDP package was
  2026.12-1. Its desktop session 26 had seat0 but no XDG_SEAT_PATH in either
  the user manager or plasmashell; KDE logged the reported failure.
- FLLM advertised /org/freedesktop/DisplayManager/Seat0 and CanSwitch=true.
- Four desktop-environment tests passed, including non-default seat matching,
  absent/malformed inventories and retained-compositor validation. Five
  existing session tests also passed.
- Live lookup and activation publication supplied the expected path to a new
  systemd-run user process.
- Built a complete normal fakeroot/package and installed the 2026.12-3
  candidate on dev-vm. Package inventory verification reported no missing
  files. No other machine was upgraded for this change.
- Applied the environment repair to the existing physical desktop and restarted
  only plasma-plasmashell.service. Its new process inherited both seat0 and
  the matching display manager path. Session leader 9086 and KWin 9163 remained
  alive, and the session ID remained 26. No desktop logout or reboot occurred.

Subsequent lifecycle tests created a genuinely fresh FNRDP desktop (session 68)
and verified the path in its systemd-launched Plasma shell. KDE Switch User
preserved that desktop while ending RDP, and confirmed KDE logout closed it
and returned to FLLM. See rdp-session-exit-2026-12-10.md for the exact checks
and the distinction between API-driven testing and a literal menu click.
