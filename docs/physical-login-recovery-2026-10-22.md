# Physical sign-in and vanished-client recovery - 2026-10-22

## Reproduction and cause

The dev VM (`mai`, Plasma 6.8.0) retained an FNRDP-created desktop on VT8 while the physical greeter was active. A correct physical password produced a successful PLM authentication, briefly selected the existing desktop, then recreated the greeter on VT1. The new greeter took the seat back. The desktop and its applications had not crashed.

This was reproduced with the previous installed host before applying the candidate. Removing the FNRDP PAM hook on shy-pc earlier had not fixed the loop, so the hook alone was not the cause.

Two recovery gaps contributed:

- The PAM account hook returned early once the remote connection's `active` marker disappeared, even when an FNRDP-created desktop remained. That bypassed the bounded handoff observer for a disconnected desktop.
- The observer required seeing the brief desktop activation before allowing recovery after greeter replacement. A fast activation/replacement could fall entirely between observations.

PLM's upstream [Display.cpp](https://github.com/KDE/plasma-login-manager/blob/master/src/daemon/Display.cpp) and [Seat.cpp](https://github.com/KDE/plasma-login-manager/blob/master/src/daemon/Seat.cpp) also show the existing-session activation and subsequent greeter recreation involved in this handoff. The live journal, not only source inspection, established the failure on these VMs.

Separately, the public TCP router had no bounded dead-peer probing. Its connection to the account worker is a healthy loopback connection even if the external laptop disappears. A probe only on the worker socket cannot establish external-client liveness.

## Changes

- Register the authenticated physical handoff for a retained FNRDP-created desktop as well as an active RDP connection.
- Restrict candidate sessions to the authenticated user's FNRDP-created desktops. A different user session cancels recovery. The original greeter, missing state and a failed password do not trigger activation.
- Recover once after a replacement greeter remains active for one second, within the existing eight-second observation window. Revalidate the target session before activation and restore its local display layout. Preserve applications and the desktop session.
- Log activation/layout failures without terminating the shared physical-seat broker. Bound the layout helper with a 12-second outer timeout and an eight-second service runtime limit plus a two-second stop limit.
- Configure Linux TCP keepalive on both the public client socket and directly accepted worker sockets: idle 10 seconds, interval 3 seconds, count 3. A 20-second TCP user timeout also bounds unacknowledged streaming data. These are per-connection settings, with no global networking changes or idle-user disconnect timer.
- No dependency, C++ or QML additions are needed for these changes. Idle physical desktops do not get a new polling service; the handoff observer runs only for a physical authentication request.

## Verification

- Before/after physical PLM login on the dev VM: old build returned to the greeter; patched build returned to the original session 12, leader 108022. Repeated valid logins preserved the same desktop. One deliberately incorrect password stayed at the greeter and did not trigger recovery.
- Physical PLM login on the test VM after remote disconnect: returned to the original `sy` session 220, leader 1720253, with `Active=yes` and `LockedHint=no` after greeter replacement.
- Physical PLM login while `sy` was actively connected through RDP: ended that account's connection and returned to the original desktop. The other account's desktop leader (`fnrdpqa`, PID 1103) remained unchanged.
- Abrupt client process kill: the redirected mount and helper stopped, remote ownership cleared and the preserved desktop locked.
- Silent loss: temporarily dropped only TCP/UDP port 3389 traffic between the two VMs, with a prearmed firewall-cleanup timer. Ownership was released after 12 seconds in this run. The folder mount and remote audio sink disappeared, the desktop locked, and its leader remained unchanged. The temporary firewall table was removed. This simulates a silent path failure, not just an orderly FIN from killing a client.
- Audio: a continuous PulseAudio test stream followed the default sink into RDP, was measured at the client, then returned to the local VM sink after disconnect without restarting PipeWire. RMS levels were approximately -24.25 dB remotely and -24.27 dB after returning locally. This proves software endpoint recovery, not physical sound-card or DRM-driver recovery.
- Final release host build, all-target strict Clippy and the full Rust suite passed: 243 unit tests, five integration tests; 23 environment-specific tests remained ignored. The live VM cases above were run separately.

![Test VM after authenticated physical recovery](physical-login-recovered-2026-10-22.png)

## Hardware incident and remaining verification

Shy-pc became usable after manually activating the retained desktop, but audio and video playback in both YouTube and Netflix remained broken. The user clarified that restarting Firefox and clearing its cache did not fix playback; only a full system reboot restored it. The report was not of a literal GPU hang.

Previous-boot logs show repeated Firefox PulseAudio stream timeouts after the host, guard and shared broker were stopped. At 17:29 Firefox also logged `OnMediaSinkAudioError` and `OpenCubeb() failed to init cubeb`. After Firefox restarted at 17:32:08, its new process logged the same audio initialization failure at 17:33:13, followed by another PulseAudio stream timeout. This is direct evidence that audio initialization remained broken across the browser restart. It makes the shared audio/session state a concrete investigation target; it does not yet prove that it was the only cause of video playback failure.

WirePlumber also reported missing ALSA controls during the preceding session transitions. An earlier AMD display-register timeout is present, but this does not establish a persistent GPU hang or identify the cause of the later playback failure.

Do not count the earlier manual activation as a complete recovery. Physical audio/video recovery on shy-pc still needs a controlled test when the user is ready. Neither VM has shy-pc's AMD GPU and sound devices; the successful virtual-audio test cannot certify those devices. No services, drivers or audio devices on shy-pc were reset during this investigation after its reboot.

The subsequent [local media recovery investigation](local-media-recovery-2026-10-22.md) reproduces a blocked-audio-server dependency in the physical handoff, removes that dependency, and tests conditional audio repair with native and Flatpak Firefox. Hardware-specific verification remains pending.

## Deployment

Installed on the dev VM and test VM only, preserving their existing KWin adapters. Both the host and printer-backend executable have SHA-256:

`a9190f820a52092977c23425adfa55de948f21f09637e8d7524b14f3fc0d520e`

The client remains the sidebar/password-eye build documented in `sidebar-sign-in-2026-10-22.md`; client code did not change here. Shy-pc remains on that preceding installed host build, and the Acer update remains explicitly pending. After shy-pc's reboot its enabled host services started again automatically; they were observed read-only and were not restarted or stopped by these tests.
