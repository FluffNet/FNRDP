# Physical desktop media recovery - 2026-10-22

## What is established

The user confirmed that video playback in YouTube and Netflix stayed broken across Firefox restarts and cache clearing, and only rebooting restored it. They did not separately test audio. Shy-pc's previous-boot journal contains Firefox audio-initialization failures after the browser restart and PulseAudio stream timeouts, so audio is a concrete lead, not a proven original cause.

On the test VM, the old PLM focus loop was reproduced with a temporary ALSA dummy card and a real Firefox video. Returning manually to the desktop did not consistently reproduce the persistent media failure: the simulated card often recovered normally. An unresponsive user audio service was therefore injected explicitly to test the failure class seen in the journal.

Holding `pipewire-pulse` unresponsive froze Firefox's media clock in one run and made a video reload time out. Restarting that service restored playback without restarting Firefox or rebooting. Video can continue without working audio in some states, so a moving picture alone is not an audio-health test.

The combined fault also exposed a concrete FNRDP bug: `--restore` performed audio cleanup before restoring displays. Its `pactl` request could wait indefinitely. The seat broker then waited for that restore helper, missed its handoff window, and left the physical greeter active. The first recovery candidate reproduced this interaction. The final implementation removes audio-server work from display restoration entirely.

## Behavior

- A correct physical password still ends only the matching account's RDP connection. Existing desktops and applications are retained. Audio repair is not part of password verification and does not block the return to the desktop.
- After authenticated physical takeover, a short-lived user service waits for a stable physical desktop, then plays and drains 20 milliseconds of silence through the actual default output. Merely checking `pactl info` is insufficient to verify stream creation.
- Healthy playback causes no restart. A failed probe first restarts only the user's `pipewire-pulse.service`. Only another failed playback probe escalates to the same user's PipeWire, WirePlumber and PulseAudio compatibility services.
- Every audio control request is bounded to two seconds. The recovery helper has a 30-second maximum lifetime. It does not retry indefinitely. A blocked service shutdown has a bounded fallback that targets only the fixed audio user units.
- Before any restart or further probe, recheck physical ownership, presence of the host runtime and absence of an active RDP session. A stopped host, new remote connection or different physical user cancels recovery. Other users' audio services are never targeted.
- No service, driver or browser restart runs merely because a normal RDP disconnect occurred. There is no periodic media-health poll. A private runtime marker remembers when RDP reused a native physical desktop, so its later physical sign-in gets the same check as an FNRDP-created desktop. The marker disappears with the host runtime directory.
- Application code is Rust. No C++, QML or package dependencies were added. The implementation uses the existing system audio tools and user service manager.

## Live verification

Both VMs used their existing accounts and retained their desktop leaders. The temporary `snd_dummy` device exercises ALSA enumeration and logind device permissions; it does not emulate shy-pc's exact AMD GPU, USB headset or drivers.

| Case | Result |
| --- | --- |
| Healthy physical takeover, dev VM | Audio probe passed; PipeWire, WirePlumber and PulseAudio service PIDs remained unchanged. |
| Unresponsive PulseAudio service, test VM | Desktop returned first; background recovery restarted only that user's PulseAudio service. Native Firefox resumed playback in the same process. |
| Unresponsive PipeWire core, test VM | First repair was insufficient; the second probe triggered the wider user-audio restart. Firefox resumed without a browser restart or reboot. |
| Unresponsive PulseAudio service, dev VM | Flatpak Firefox resumed in its disposable profile without a browser restart or reboot. |
| Abrupt RDP client kill with unresponsive host audio | Remote ownership was released; PLM returned to the original test-VM desktop; background audio repair completed. |
| Other test account | `fnrdpqa` desktop leader and all three audio-service PIDs remained unchanged throughout the tested repairs. |

The native-browser PulseAudio repair completed in about 4.8 seconds from helper startup; wider PipeWire repair completed in about 7.0 seconds. These are background recovery measurements, not a PLM password delay. The helper begins before the VT change and waits for stable ownership before probing.

After testing, both disposable browser instances and their local automation listeners were stopped. All fault-rescue timers were removed. The temporary ALSA dummy cards were disconnected and their kernel module unloaded from both VMs, returning them to their original no-sound-card setup without restarting the audio services again.

The Rust browser fixture at `tests/live/MediaRecovery.rs` uses Firefox's local Marionette protocol and a disposable profile. It checks both playback-clock and decoded-frame progress. Native Firefox advanced 62 frames over about 2.01 seconds in the final sample; Flatpak Firefox advanced 61 frames over about 2.06 seconds. The 30 fps VP9/Opus clip is local test media, not Netflix DRM or a network service. Browser lock-screen pause/resume is treated separately from a stalled media clock.

Release build and strict all-target Clippy passed. The full Rust suite passed 247 unit tests and five integration tests, with 23 environment-specific tests ignored. The new policy tests cover healthy no-op behavior, minimal restart, escalation, seat/remote-session cancellation and a bounded unrecoverable outcome. The standalone browser fixture also compiled with warnings denied.

![Native Firefox after recovery](native-media-recovered-2026-10-22.png)

![Flatpak Firefox after recovery](flatpak-media-recovered-2026-10-22.png)

## Limits and deployment

This validates recovery from the tested audio-server stalls and fixes a demonstrated dependency between stuck audio and PLM handoff. It does not establish what originally wedged shy-pc's audio state. Its exact physical drivers and actual YouTube/Netflix playback still need a controlled hardware retest.

The old-build stress run also crashed the VM's PLM greeter UI while inactive. The test harness restarted only that greeter before later authentication trials. Do not count that UI crash as an automatically fixed PLM problem; the FNRDP patch addresses authenticated desktop handoff and removes the audio dependency from it.

Final host and printer-backend SHA-256, matching on dev and test VMs:

`fdf73eadac94bbbce79bc4709a579cc27575d2a23a88124521407c3cb298682f`

Shy-pc and Acer were not updated or used for these interactive tests. Existing KWin adapters and client binaries were retained. Shy-pc's current desktop, browser and audio services were left running.
