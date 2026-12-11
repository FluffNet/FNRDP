# Automatic pointer lock and busy-scene streaming

Test route: Acer laptop client to shy-pc host over home Wi-Fi/LAN, one
1920x1080 output at 60.049 Hz. AMD VA-API encoding, Intel VA-API decoding,
GPU color conversion and AVC444v2 were active. These results are not a
dual-monitor, WAN or NVIDIA hardware qualification.

## Input coverage

- Isolated KWin 6.8 VMs: real Wayland lock notifications, initial locked-state
  attachment, raw relative-motion count preservation, same-UID socket checks,
  resource teardown, killed-host cleanup and exact owning-script cleanup.
- HL1: user confirmed smooth camera control, menu release/relock and forced
  release. An earlier stale game instance snapped back even with host-local
  motion. Restart/fullscreen initialization was not isolated as its cause.
- HL2: `m_rawinput 1` requests a real lock; the legacy warp mode did not.
  Automatic capture, native client motion, Escape release/relock, Win+Alt+M,
  disconnect release and attachment after client relaunch passed. Existing
  game state survived the host-worker restarts used during graphics tests.
- Blender 5.2 user Flatpak, installed through App Center: native Wayland walk
  navigation triggered automatic capture. Native synthetic client motion,
  forced release, Escape/relock and disconnect release passed. Physical feel
  remains separate from those automated observations.
- Overwatch Proton practice: user exercised camera control. Capture followed
  remote focus, and was active again after reconnect/refocus. Audio testing
  exposed a separate playback backlog and is still being qualified below.
- The Windows Hammer bundled with Alive and Kicking exited with status 255
  before opening an editor under Proton 10, including a separate HL2-content
  configuration. WineD3D plus `-nop4` reached a missing-content-layout dialog;
  an isolated copy/layout has been prepared, pending the user's switch from
  Overwatch. Hammer input is not validated. The native Linux HL2 install
  does not contain that editor executable.

## HL2 fire and broad camera movement

The original run had visible stalls despite fast codec timings. Socket receive
overflows, a small reliable packet window, an eight-fragment worker batch and
decrypted-burst rejection were independently reproduced and repaired. A full
encrypted send queue now applies backpressure instead of dropping TLS output
and ending the session. Tests cover reversed flights across sequence wrap,
maximum ACK overhead, full-queue recovery and large fragmented TLS bursts.

Transport repairs alone were insufficient for the user's faster camera turns:
compressed CQP frames could briefly reach 620 KB. Hardware H.264 now attempts
bounded VBR, retaining hardware CQP and existing software fallbacks if needed.
AVC444v2 and full-color reconstruction remain enabled. On this driver the
requested frame-size budget is not a hard maximum.

Comparable broad synthetic sweeps after transport repairs:

| Measurement | Hardware CQP | Hardware bounded VBR |
| --- | ---: | ---: |
| Mean compressed update | 253,505 bytes | 126,406 bytes |
| Arrived updates/s | 56.90 | 60.06 |
| Decoded updates/s | 56.82 | 60.03 |
| Distinct presented updates/s | 54.25 | 57.75 |
| Largest decoded interval | 54.9 ms | 64.9 ms |
| UDP receive/send buffer errors | 0 | 0 |

VBR reduces the burst size and improves average delivery here; these samples
do not prove elimination of all timing tails. The final user-driven fire test
was reported as "Smooth, picture looks good." No objective image-quality score
or input-to-photon measurement was performed. NVIDIA VBR is implemented with
same-backend fallback but has not been physically tested on NVIDIA hardware.

`hl2-cqp-frame-trace.json` and `hl2-vbr-frame-trace.json` contain these sweeps.
`hl2-final-frame-trace.json`, `hl2-final-soak.json` and `hl2-fire.jpg` are the
earlier transport-only stage, before the VBR change. The game FPS overlay is
the game's render rate, not the remotely presented rate. The Blender images
document App Center installation and the app running over the test desktop.

## Build and deployment

Full Rust suite after audio changes: 232 passed, 21 ignored; integration suites:
2 + 1 + 1 passed.
Strict all-target Clippy and the release build passed. The installed default
was reconnected without the temporary rate-control override and negotiated
hardware AVC444v2, GPU conversion and GPU decoding.

The 24 installed runtime files in `runtime.sha256` match on dev VM, test VM,
shy-pc and Acer. No new Linux account was created on shy-pc. AppCenter-installed
Blender and the isolated Hammer compatibility prefix are test applications,
not FNRDP runtime dependencies. Idle account/name/seat daemon roles were not
all restarted solely to replace unchanged in-memory role code; the router,
shy-pc capture worker and active Acer client were restarted for the new build.

## Audio follow-up during Overwatch

The user reported sound becoming about a second late after a dropout. An
eight-second live probe found the host capture pipe empty, but the Acer's
playback pipe consistently held 347-368 ms. The client could retain another
65,536 bytes (372 ms) of old stereo PCM, rejecting newer samples when full.

Playback now retains the newest 80 ms and limits the OS pipe to 8,192 bytes
(46.4 ms at stereo s16/44.1 kHz). It keeps the speaker player across app corks,
focus changes and delivery pauses; only an exited player is replaced. Unused
microphone capture still stops immediately. No audio samples were recorded
for diagnostics.

The initial one-page experiment was too restrictive for pacat's paced reads:
it consumed about 71 KB/s versus the host's 176.5 KB/s. Increasing that live
pipe to two pages raised consumption to 173.7 KB/s. The user reported restored
synchronization but intermittent dropouts; a restarted interim player was
found back at the old one-page setting. An intermediate 150 ms delivery-gap
restart was removed as well: a brief pause must not reset the playback clock.
The permanent build retains two-page continuous playback. The final
event-driven build was confirmed stable by the user with YouTube playback.

The user's music test still exposed interruptions. A 30-second probe using only
process IO counters found client playback gaps at 0.27, 2.27, 4.27, 6.28, 8.28
seconds and subsequent two-second intervals, lasting 50-96 ms. Host capture
continued in 40 ms periods, and TCP delivered approximately 1.74 MB in ten
seconds, consistent with the required PCM data rate. Device enumeration was
synchronously running in the client audio worker at exactly that interval.
Discovery now runs on a separate bounded request/reply worker. After the
initial acknowledged inventory, audio-server sink/source/card/default events
drive updates instead of two-second polling. Stream/client events are ignored
so a query cannot retrigger itself. Subscription recovery re-enumerates after
an audio-server restart. A blocked-query test verifies that live PCM IO can
progress before discovery completes.

An earlier per-stream recording monitor affected pacing and is not used to
claim an exact amount of audible sound lost. Timing-only counters and the
user's physical listening remain the relevant qualification.

Two consecutive 30-second timing-only checks after the event-driven fix
observed maximum playback-feed gaps of 23.69 and 23.77 ms, with no gaps over
50 ms and 5,306,966 process-IO bytes per interval. These counters measure
player feed timing, not an acoustic recording or end-to-end latency. The user
reported that YouTube playback was stable and consistent. A temporary owned
null sink appeared in the remote device list on creation and disappeared on
removal, validating event-driven inventory updates; it was then unloaded.
Physical USB unplug/replug has not been exercised in this run.

The final audio client and host files are installed identically on all four
machines, as recorded in `runtime.sha256`. The Acer client is running this
version and remains connected. Host daemon roles with unchanged runtime
behavior were not restarted solely for the client-side audio fix.

### Later output-driver failure

The later Acer silence was traced to repeated Intel AVS/ALSA output errors,
with audio queued in a live player that had stopped consuming it. Resetting
the selected user-session sink restored sound. Bounded automatic output
recovery and the updated four-machine manifest are documented in
[the October 22 recovery record](../audio-recovery-2026-10-22/README.md).
That record supersedes the earlier runtime manifest for the current install.
Overwatch hero-selection capture remains unresolved and was deferred by the
user before moving to Hammer.
