# Switch User and KDE logout

FNRDP now ends the connection deliberately when the authenticated desktop
requests Switch User, while preserving that desktop. It also sends a terminal
logoff when the captured Plasma compositor leaves the user bus. It revokes
recovery for both actions, rather than interpreting them as transient network
loss. Ordinary screen locking does not end the connection.

The existing privileged account broker observes only SwitchToGreeter method
calls addressed to org.freedesktop.DisplayManager. It resolves the caller's
bus UID and checks both account and the actual matching seat path before
notifying that account's host. The observer belongs to the authenticated login
and is stopped during its cleanup. It does not inspect authentication messages
or require a new service, library dependency or display-manager modification.

The unprivileged connection separately watches the captured KWin bus owner.
Another service disappearing, a screen-lock signal, or a bus read failure is
not treated as evidence of logout. Compositor replacement/loss ends the old
capture connection rather than silently attaching it to a different desktop.
KDE remains responsible for its logout confirmation and application shutdown;
FNRDP does not force-kill applications or bypass their cancellation prompts.

## Blocked logout investigation

On dev-vm, plasma-shutdown PID 30383 owned org.kde.Shutdown while two later
logout prompts reported that the service was already registered. KSMServer
reported isShuttingDown=false. The helper started at 15:13:06, during our
previous D-Bus inspection, so diagnostic activation of an idle helper is a
likely explanation; the evidence does not prove a previous logout was stuck
inside FNRDP teardown. A requested stack capture was denied by ptrace policy.

Stopped only the exact old helper unit, preserving the desktop. A confirmed
KDE logout through SessionManagement.requestLogout(Skip) then completed:
session 26 and its Plasma processes exited, the shutdown name was released,
and FLLM returned to greeter c5. No production workaround that kills shutdown
helpers on every logout was added. Avoid introspection that activates this
service during future diagnostics; inspect its bus ownership without activation.

## Live candidate verification

Target: mai@192.168.0.93, FLLM 2026.12-3, independent offscreen FNRDP ARM
client 2026.12-2 on 192.168.64.4. User explicitly authorized closing the mai
desktop, so no temporary account was created.

- A new FNRDP connection created desktop session 68, leader 79295 and Plasma
  shell 79397. The fresh systemd-launched shell inherited the correct
  XDG_SEAT_PATH, completing fresh-start verification of the seat-path fix.
- Ordinary KDE Lock left the RDP active marker present and connection alive.
- KDE SessionManagement.switchUser() produced reason=switch-user at 15:54:45,
  terminal ERRINFO_RPC_INITIATED_DISCONNECT, recovery revocation and completed
  cleanup. Session 68, its leader and shell survived. FLLM's greeter stayed
  active. This specifically exercised Switch User with an already-active
  physical greeter, rather than relying on a VT change as a proxy for intent.
- Reconnected with normal stored-certificate validation. FNRDP reused session
  68 and leader 79295.
- Confirmed KDE logout through SessionManagement.requestLogout(Skip) ended
  that desktop at 15:55:58. The host sent ERRINFO_LOGOFF_BY_USER and recorded
  reason=desktop-ended; recovery was revoked and cleanup completed.
- The ARM test client received both terminal reasons and exited without
  automatic reconnect. Its current UI classifies these server reasons as an
  error state/dialog; silent UI treatment is not part of this host change.
- Final inspection: no mai Plasma shell, KWin or plasma-shutdown process;
  no desktop/remote login session; FLLM greeter c5 active. SSH and the user
  manager remained, as expected. The account broker returned to its original
  two threads, the RDP host remained active, and package integrity reported
  161 files with none missing.

These tests called KDE's real SessionManagement API with explicit confirmation
mode; they did not automate a literal click on the application-menu button.
