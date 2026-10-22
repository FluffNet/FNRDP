# Adaptive native graphics flow - 2026-10-21

Direction: Acer HD 620 client at work to shy-pc RX 7800 XT host over ZeroTier.
One 1920x1080 output, maximum 60.05 Hz, AVC444v2, GPU encoding/conversion/decoding.
`GraphicsNative.qml` generated 60 animation updates and queued frames per second.
The measurements below count updates delivered to the client window. They are
not physical scanout FPS or a mouse-to-photon measurement.

## Implemented

The old native path allowed only three unacknowledged updates, imposing roughly
3/RTT updates per second. The new client advertises a bounded window capability
and reports decode, decoder-queue and publication-wait timing. The host adapts
the window to acknowledgement time, client refresh rate and decoder throughput.
It allows at most two extra frame intervals for transit jitter and backs off
when client work waits. The hard bound is 32 updates. Host admission pauses at
32 MiB of outstanding compressed data; one additional packet can cross that
threshold, up to the separate 64 MiB receiver queue bound. Decoded publication
keeps only the newest complete desktop; predictive compressed pictures are
never discarded to catch up. Capture backpressure applies before encoding.

The initial jitter trial exposed an existing recovery error during a real
network interruption. A three-second graphics ACK timeout incorrectly treated
the network pause as codec failure, then fell through AVC444v2/AVC444/AVC420 to
uncompressed graphics and disconnected. The partial trial is retained in
`jitter-window.jsonl`; it is not evidence of a sustained performance improvement.

The final protocol advertises liveness probes. A network blackout retains the
current codec and is left to transport recovery. Codec recovery is still allowed
if the client answers probes continuously for three seconds without publishing
another frame. Explicit decoder rejection, CPU retry, H.264 and standard RDPGFX
fallbacks remain. Probes only run during a stalled active native session.
Failure messages now name the actual codec, and Connection information displays
H.264 AVC444v2 without the independent-streams suffix.

Old clients retain their three-update limit. A new client connecting to an old
host falls back to ordinary RDPGFX; this was verified live on the test VM before
upgrading its host. The extension is not offered to unmodified RDP clients.
No new dependency, C++ implementation, codec quality reduction or idle-host work.

## WAN comparison

Same animation and host, sequential runs on a real variable network:

| Run | Samples | Median ping | Delivered counter updates/s | Median rolling FPS | Peak rolling FPS | Median reported p95 interval |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Old client, new host retaining legacy window | 45 | 123 ms | 20.13 | 21.33 | 22.58 | 107.43 ms |
| First adaptive candidate | 90 | 126 ms | 41.68 | 41.66 | 60.95 | 46.62 ms |
| Final candidate with jitter budget and probes | 90 | 122 ms | 42.79 | 42.56 | 60.77 | 40.29 ms |

Counter averages span 43.97, 89.03 and 88.99 seconds respectively. All samples in
these completed runs reported connected with no graphics fallback. The final
window was 10-11 updates. Median sampled decoder queue wait was 0.058 ms,
maximum 24.58 ms; at most one update was waiting at the sampled instants. Maximum
sampled outstanding compressed data was 146,771 bytes. These results support
roughly double the previous WAN throughput, not constant 60 FPS. The small
difference between the two adaptive candidates is not a controlled attribution
of benefit to the jitter margin. Network/frame timing still varies considerably.

## Recovery and compatibility

- A one-second targeted outbound RDP interruption passed on the first candidate.
- The final candidate passed a four-second targeted interruption: 1,271 packets,
  1,220,393 bytes deliberately dropped. All 45 samples remained connected and
  reported AVC444v2 with an empty fallback reason. Motion resumed without a new
  sign-in or reconnect; final rolling delivery was 41.66 FPS. Temporary nftables
  rules were removed and absence verified. SSH and other traffic were excluded.
- A low-latency dev VM to test VM session used a two-update window at 1 ms ping
  with CPU H.264 encoding/decoding. This checks small-window behavior and the CPU
  fallback, not VM smoothness or GPU performance (`lan-flow.json`).
- Synthetic pointer focus and keyboard input changed the fixture's input box
  to green, visible in `eDP-1.png`. Physical-device feel was not measured.
- 205 library tests passed, 21 ignored; strict all-target Clippy and the release
  client/host build passed. Tests cover high RTT, high refresh rates, queue
  backoff, jitter bounds, legacy offers, decoder hangs versus network blackouts,
  full-window queue capacity and ACK timing ownership across publication.

All four Linux machines have matching hashes for all 22 packaged runtime files
(`installed.sha256`) and their host services were restarted. Acer remains
connected to shy-pc. The owned animation fixture was stopped after screenshots.
No new Windows/macOS client matrix or 1440p/high-refresh claim is made here.

## Ordinary window tests

A real decorated 840x540 Qt window was dragged through the client for 35 seconds.
The compositor probe confirmed changing frame positions, so this did not mistake
a missed title bar for a successful drag. The 25-sample measurement covered
24.06 seconds: 38.95 delivered counter updates/s, median rolling 34.99 FPS and
peak 57.93 FPS. Every sample remained connected on AVC444v2. Synthetic motion
does not establish physical mouse feel or a steady-60 result.

The same fixture completed 12 native maximize/restore transitions, with real
Qt visibility and compositor geometry changes. All 25 connection samples stayed
on AVC444v2 without fallback. Idle time between transitions makes the average
FPS and intervals unsuitable as a transition-speed/stutter metric; no claim is
made that maximize/restore is now flawless. A preliminary attempt sent the wrong
native key scan code and did not start the cycles; that file was overwritten by
the verified run. The fixture and compositor logs are retained separately.

The client then switched from fullscreen to a 1280x800 window, and the remote
desktop resized to exactly 1280x800. Returning to fullscreen restored 1920x1080,
while remaining connected on AVC444v2 with an empty fallback reason. See
`window-modes.json` and `final-windowed.png`. The owned window fixture and KWin
observer were removed after testing; the client was left connected fullscreen.
