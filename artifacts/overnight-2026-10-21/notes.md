# Overnight 1440p AVC444 investigation - 2026-10-21

Historical checkpoint at 881dc7e. The subsequent [retained-GPU checkpoint](../retained-gpu-2026-10-21/notes.md)
records newer measurements and installed hashes; references to installed builds
below describe this earlier checkpoint.

Checkpoint, not a completed 1440p60 performance claim. Direction is shy-pc primary DP-1 client (2560x1440,
169.831 Hz, 125% local scaling) to Acer HD 620 host. No new user accounts.
Production initially used 314c6a2 on all four machines. Verified fixes below
are now installed on shy-pc, Acer, the dev VM and the test VM. All 22 packaged
runtime files match by SHA-256. Version remains 2026.10-3. Temporary Acer
candidate overrides were removed; its host and shy-pc's client use /usr/bin.

## Findings verified so far

- KDE reports shy-pc DP-1 at 169.831 Hz. Initial fullscreen FNRDP correctly
  negotiates that rate. The manual resolution action previously used a
  default 60 Hz layout; the candidate forwards the current client screen's
  refresh rate and a live 2560x1440 resolution action retained 169.831 Hz.
- Native graphics negotiation could miss its eight-second window because
  desktop startup and initial graphics capability negotiation consumed it.
  The candidate starts the native offer window when the channel is eligible.
  Live connections then use independent full-color H.264 streams with
  VA-API encoding and direct GPU presentation, including after slow startup.
- Two initial connections failed physical greeter handover; the third worked.
  The guard logged an empty desktop-login error during the failures. This
  startup issue still needs follow-up; it was not worked around by unlocking
  the physical screen. The active physical greeter remains protected.
- Native output encoding previously blocked the RDP peer loop for roughly
  20-22 ms, delaying mouse input and other channels. The candidate submits a
  bounded batch, continues receiving input, and collects results via a shared
  completion event. Partial multi-output results remain private until all
  outputs finish. Network backpressure and compatibility fallback are retained.
- Live peer-loop send time dropped from about 22 ms to about 0.06 ms; the
  full-screen animation still delivers about 44 fps. This is an input-service
  improvement, not a demonstrated full-screen throughput improvement.
- A bounded last-256-frame interval sample now accompanies diagnostic output
  statistics (median, p95, maximum), expiring while idle. UI wording unchanged.

## Initial measurements

All runs below use one 2560x1440 full-color virtual display at 60 Hz. Source
animation/capture is measured separately. Counter-based rates exclude the
first eight seconds where stated; they measure delivered updates, not physical
scanout or a guarantee every update contains unique pixels.

| Run | Delivered updates/s | Notes |
| --- | ---: | --- |
| Synchronous baseline, 48 moving cards | 45.10 | source about 60; 35.4 s steady interval |
| Asynchronous batch, 48 moving cards | 43.64 | source about 60; 39.9 s steady interval |
| Constrained-baseline/CAVLC, 48 cards | 43.11 | no useful improvement over High-profile diagnostic |
| Small-area animation, one card | about 45 | stream about 0.27 Mbit/s, still about 21 ms codec |
| Verified System Settings dragging | 47.35 | 33.1 s counter interval; short samples about 45-55 |
| Small-area animation at 169.831 Hz | 23.46 | source/compositor overload; not high-refresh success |
| Alternate VA-API engine | 36.38 | slower; dedicated low-power engine retained |
| Fragment conversion, verified 60 Hz | 43.01 | no useful gain over compute conversion |
| CPU auxiliary-color encoder | 24.00 | slower; hardware color encoding retained |
| Encoder clock experiment at 60 Hz | 45.64 | no useful gain; diagnostic removed |
| Cursor metadata observer disabled | 45.64 | no useful gain; normal pointer support restored |

The animated workload measured about 89-93% video-engine busy and about
70-73% render-engine busy using Linux DRM fdinfo counters with duplicate DRM
client IDs removed. Sampling itself adds some observer load; do not call
these exact hardware-saturation limits. Window dragging used less video-engine
work (about 57-74%). Source and delivered rates differ, and idle output is 0 fps.

A temporary diagnostic minimum GPU clock of 1000 MHz (the stock maximum)
did not materially improve the small-area run. A shell trap restored the
original 300 MHz minimum, verified afterward. No overclock was performed.
Separate encoder devices also did not materially improve the small-area run.
Disabling preparation/encoding overlap delivered 42.15 fps; linear capture
43.90 fps; a wider compute workgroup 45.21 fps. None justified a production
setting change. The workgroup diagnostic and tall-picture prototype were
removed from application sources.

Low-overhead i915 PMU samples confirmed roughly 90-93% video engine activity,
about 71% rendering activity, negligible video semaphore/wait counters and
about 9.8 GiB/s combined memory reads/writes. Those counters do not prove a
hard hardware ceiling. Pausing only the test host process, with a guaranteed
resume trap, retained compositor rendering for an isolated encoding comparison:
two independent pictures reached 79.58 equivalent 1440p updates/s; one tall
picture with the same pixel count reached 82.58. That small difference did not
justify a wire-format redesign. Adding fresh RGB upload/conversion measured
36.81 combined updates/s. These are isolated workload measurements, not live
RDP delivery rates, and the tall picture was not an AVC444 correctness test.

With an actual desktop screenshot instead of a synthetic gradient, cached
picture encoding measured 107.81 equivalent updates/s while the desktop was
idle. Fresh changing RGB upload/conversion plus encoding measured 54.31.
These isolates still do not include live compositor/capture work. The single
DDR4-2400 memory channel is shared by CPU, rendering and video engines; no
memory-bandwidth ceiling was established by these measurements.

The encoder clock experiment initially appeared faster at 169.831 Hz, but its
existing QML fixture continued at about 62.5 updates/s after the mode change.
Restarting that fixture restored the higher source workload and delivered only
24.69 fps. Exclude the stale-fixture run from a high-refresh comparison. This
rules out treating a requested display mode as proof of source animation rate.
Requesting eight capture buffers failed capture startup on this setup, so no
pool expansion is shipped. Disabling the separate cursor metadata observer
did not improve throughput. Fence diagnostics showed only 10 pending-writer
images among 1664 selected images, largely at startup. Both capture diagnostics
were removed from application sources.

The first drag workload showed movement and up to about 57 sampled fps.
A later attempted repetition missed the window title bar and produced no
motion; exclude `overnight-async-drag60.jsonl` from any performance conclusion.
A correctly targeted System Settings drag produced about 49-52 delivered fps
with capture around 60. These are short tests, not stable-60 evidence.

The maximize/restore fixture ran real Qt window-state transitions. Averaging
FPS across its 2.5-second idle intervals is not a valid transition-speed
measurement. Interval samples during transitions still show occasional 70-140
ms gaps. Samples spanning idle intervals are not stutter evidence. This is not
marked solved, and synthetic callbacks are not physical scanout measurements.

## Validation so far

- 200 regular Rust tests pass with serial execution; 20 environment/GPU tests
  are opt-in. Strict all-target Clippy and optimized production-profile builds pass.
- An initial parallel suite hit an existing vault-lock contention failure;
  the complete serial run passes. No vault implementation changes were made.
- The new worker completion-event test verifies published results are ready
  when the shared event signals, both output workers complete, and a second
  batch is collected without losing or consuming stale jobs.
- A 16-wide packed-compute workgroup passes real Intel GPU plane comparisons
  against the FreeRDP CPU reference, including padded/non-aligned sizes.

- A scoped eight-second bidirectional TCP/UDP interruption recovered the
  existing desktop automatically, renegotiated native hardware AVC444 and
  encrypted UDP, and cleared the waiting overlay. Temporary nftables rules
  were removed. This covers one LAN fault, not a WAN reliability guarantee.
- Repeated host restarts/reconnects selected native independent H.264 streams.
- No new accounts, permanent clock changes or encoder-quality reductions.
- Client hash: ecb7c62b17c2db1f8aa596f340919d3abf354584c68d40d8c57dd854b158b658.
- Host/CUPS hash: 1e70ead92b3a313446d203824f4e4d40d181dd605b4bfed55c28dc20fc0e984b.

The installed client is left connected from shy-pc to Acer, one 2560x1440
output negotiated at 169.831 Hz. Physical screen locking remains enabled and
was temporarily unlocked for the visible checks; no saved lock policy changed.
Sleep inhibition does not disable screen locking. Final idle counters do not
measure throughput.

Raw-run caveats: exclude overnight-async-drag60 (missed title bar, no motion).
overnight-small60-fragment actually ran at 169.831 Hz and its ending was
interrupted by a diagnostic; use fragment-verified for the controlled 60 Hz
comparison. Maximize/restore averages include deliberate idle intervals.
An operational test-command file write raced the QA reader and ended the
test-mode client; atomic command-file replacement corrected the orchestration.
That was not an ordinary desktop-client crash.

Still unfinished: sustained 1440p60 full-color delivery, higher/partial-update
rates and remaining maximize/restore stalls. Two-monitor 60 fps is not claimed.
No fresh Windows/macOS/NVIDIA matrix was run in this single-monitor Intel test.

![1440p60 test configuration delivering 44 fps, not a passed 60 fps result](information-1440p60-test.png)

![169.83 Hz negotiated correctly; idle output is expected to report 0 fps](information-170hz-idle.png)

![Acer desktop captured through shy-pc's client](final-desktop.png)
