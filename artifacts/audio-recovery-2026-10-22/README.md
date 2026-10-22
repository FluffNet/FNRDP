# Acer output-driver stall recovery

Route: Acer client to shy-pc host, AVC444v2, one 1920x1080 display.
The user reported several seconds of complete silence, sometimes followed by
synchronized recovery. The failure also affected YouTube, not only Overwatch.

## Captured failure

The host's FNRDP parec continued producing approximately 176 KB/s of stereo
PCM. The Acer's FNRDP pacat process remained alive and unmuted, but its rchar
counter stayed at 7,596,992 throughout a ten-second observation. Its pipe held
7,564 queued bytes without consumption. Replacing only that player did not
resolve the failure: its replacement consumed its initial data, then stalled.
An independent four-second pacat check on the same selected output stalled too.

PipeWire repeatedly logged `snd_pcm_avail after recover: Broken pipe` for
`hw:1p`. The kernel logged Intel AVS pipeline/reset failures, including ASoC
error -121. The stream and links still appeared active. Suspending/resuming
only the selected per-user sink restored the existing player immediately;
its read counter advanced continuously, and the user confirmed sound returned.
This is evidence of a local output-driver/graph stall, distinct from transport
silence or the earlier synchronous inventory-query interruptions.

## Recovery implementation

While a connected playback stream receives fresh PCM, FNRDP observes its pipe
occupancy without reading any samples. It detects a non-consuming player after
one second of queued playback, and asks the existing device worker to reset
only the selected sink in the current user's audio server. The PCM worker does
not wait for the operation. Each operation has a deadline; retries are at least
ten seconds apart and stop after three attempts without consumption. Regular
playback progress clears the failed-attempt count. A network pause, an empty
pipe, and a slow player that still consumes samples do not trigger recovery.

This complements the existing event-driven device inventory: devices that
return after disappearance or an audio-server restart are enumerated again,
and exited playback helpers are reopened when fresh PCM arrives. This does
not reload kernel modules or restart the sound server. If the OS cannot make
the hardware usable again, the application waits for usable devices rather
than issuing unlimited resets. No observer or recovery process runs without
an active FNRDP audio session.

## Validation and limits

- Rust suite: 234 passed, 21 ignored; integration suites 2 + 1 + 1 passed.
  Strict all-target Clippy and release build passed. An initial parallel run
  hit an unrelated vault-lock contention; the isolated retry and serialized
  full suite passed.
- Regression tests cover fresh-audio gating, continued consumption, network
  pauses, retry spacing/budget and non-destructive pipe observation.
- On the Acer, a deliberately stopped FNRDP playback helper was detected in
  1.068 seconds and one output reset was issued. Resuming that diagnostic
  helper restored consumption without replacing its PID. Stopping a process
  is a detector test, not a reproduced hardware-driver failure.
- A deliberate normal sink suspend recovered immediately through normal
  audio-server handling, so it did not exercise the watchdog. The actual AVS
  fault was recovered manually with the same reset operation used by the
  watchdog; a second spontaneous AVS fault has not yet been observed.
- No raw audio samples were captured. Timing counters do not prove acoustic
  continuity or end-to-end synchronization. Physical USB unplug/replug and a
  genuinely unrecoverable kernel-driver failure have not been simulated.

## Separate unresolved pointer issue

Overwatch hero selection can still lose automatic capture after choosing a
hero and continuing; the user also reported unreliable Alt-Tab recovery. The
client trial that suppressed absolute input while a Wayland lock was pending
was rolled back. The host reported an actual unlocked state during the failure.
A separate host-side duplicate-coordinate hypothesis is retained for further
testing and is not included in this audio change. The earlier Steam overlay
full-queue hang is a separate confirmed failure; disabling that overlay did
not eliminate this hero-selection problem.

## Final runtime

All 24 runtime files in `runtime.sha256` were verified identical on the dev VM,
test VM, shy-pc and Acer. The final audio-only client was reconnected on the
Acer, and the user confirmed stable, synchronized sound. Host daemon roles
whose behavior did not change were not restarted just for this client fix.
The user deferred the remaining Overwatch hero-selection issue and requested
switching to Hammer; it is not considered solved.
