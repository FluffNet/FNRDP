# AVC444v2 WAN pauses - 2026-10-21

Direction: Acer Intel HD 620 client to shy-pc RX 7800 XT host over ZeroTier.
One 1920x1080 virtual output at the client's exact 60.049 Hz mode. The overlay
reported a relayed peer route. These are sequential tests on a variable real
network, not a reproducible laboratory bandwidth comparison. Delivered update
counters measure new pictures in the client window, not physical scanout FPS
or input-to-photon latency. Idle periods are not a valid animation benchmark.

## What caused the pauses

The original measurements did not justify attributing every pause to packet
loss. Added opt-in frame-stage traces record identifiers, byte counts and
timings, without pixels, clipboard contents or credentials. They distinguish
host admission, UDP queues, completed channel arrival, decoding, publication
and client presentation.

- A 380.879 ms arrival gap at frame 1567907471 matched a 380.378 ms host-send
  gap. Return UDP source sequence 48322235 was missing. Its first retry at
  166 ms did not resolve the gap; a timer retry 300 ms later did. Fourteen
  queued return datagrams were released together. The host's native frame
  window had stopped capture, although the remote source kept animating and
  the client had decoder capacity. This is an FNRDP feedback/backpressure
  problem triggered by loss, not a complete connection outage.
- Routine full keyframes arrived every 120 desktop updates, about two seconds
  with independent brightness/color histories. They were roughly 54 KiB,
  versus about 8 KiB for ordinary updates. At frame 1570484204, a 220.51 ms
  arrival gap followed only a 5.90 ms host-send gap. Twenty-seven channel
  payload fragments arrived during it, but the large picture could not finish.
  The sender had about 249 KiB queued and only 42-44 datagrams of congestion
  credit. No missing client source sequence was recorded during that gap.
  These periodic bursts and sender queueing were another software-side cause.
- Staggered loss timers could repeatedly halve the congestion window within
  one measured round trip, making the queue drain extremely slowly. The
  dispatch trace recorded a fall from about 106 packets to 53 and then about
  eight during a recovery episode. Packet-stagger regression tests reproduce
  the repeated-cut problem independently of the live network.
- Actual forward loss also occurred. For example, frame 1567906042 was sent
  14.83 ms after its predecessor but arrived 150.26 ms later, with missing UDP
  source sequence 3645999081 and a matching host retry after 139 ms. This case
  must not be described as an encoder or client rendering stall.

Paired endpoint packet captures found 26 retransmitted host data packets and
51 retransmitted client data packets in the common approximately 59-second
baseline window. Their originals were absent at the opposite endpoint before
retry. Median retry delay was about 300 ms in each direction. Independent
300-packet, 1000-byte ICMP checks later measured 0/300 missing Acer-to-shy-pc
replies and 1/300 in the reverse test. Neither small ping samples nor a
continuously connected session establish zero packet loss for the RDP stream.

## Changes retained

- Detect a missing UDP source packet after three distinct later source ACKs.
  Duplicate ACK vectors cannot manufacture loss. Retries preserve the original
  encrypted byte stream and source order, including sequence wrap.
- Mirror only complete cumulative native frame ACKs over the existing
  authenticated TLS/TCP connection. Keep the ordinary DVC write as well.
  Duplicate frame ACKs are already harmless at the host. This uses the known
  FNRDP native graphics channel only; other DVC traffic and Microsoft clients
  do not use this extra path. Reused/closed channel IDs are cleared.
- Base native frame credit on a bounded observed transit tail, with immediate
  contraction when a slow decoder needs fewer credits. Preserve legacy
  negotiation, the 32-update cap, compressed-byte limits and fresh-history
  CPU/standard-RDPGFX fallbacks.
- Respect one congestion reduction per measured RTT. Estimate RTT only from
  fresh acknowledged source packets, retain each retry's established deadline,
  and use at least twice RTT or the protocol's minimum timeout. Startup grows
  exponentially until the first congestion threshold, then additively.
- Space routine H.264 keyframes farther apart: 30 coded seconds, approximately
  60 desktop seconds for split histories. AV1 cadence and quantization settings
  are unchanged. Creating an encoder after startup, resize or decoder recovery
  still begins with fresh keyframes.

References: Microsoft's [lost-datagram detection](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpeudp/b7c69b86-6ef2-41fd-946e-ab2bf5c05c04),
[congestion control](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpeudp/dee0ec22-a3d5-4b22-909b-6bcd2e6587e8)
and [retransmission timer](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpeudp/78e889c9-26c3-4ffe-8c29-e9cb4ed34345).

## Intermediate measurements and rejected experiments

| Run | Delivered updates/s | Median sampled p95 interval | Worst sampled interval |
| --- | ---: | ---: | ---: |
| Initial 55-sample baseline | 47.87 | See raw telemetry | 441.5 ms |
| Paired-capture 60-sample baseline | 43.87 | 32.01 ms | 592.8 ms |
| Fast UDP repair, 90 samples | 48.02 | 29.69 ms | 252.9 ms |
| Bounded transit-tail credit, settled 90 samples | 56.87 | 26.09 ms | 373.0 ms |
| Redundant TCP frame feedback, settled 180 samples | 56.95 | 26.12 ms | 168.1 ms |

The last settled run stayed connected on GPU AVC444v2 throughout. Trace analysis
counted 31 host-feedback pauses over 80 ms in 104.05 baseline seconds versus 18
in 179.06 seconds with redundant feedback. Its worst traced arrival gaps were
forward UDP recovery cases; this still did not establish constant 60 FPS.

A larger five-second recovery credit cushion did not improve the result. It
was removed rather than retaining a larger queue as a performance fix. Its
telemetry and traces remain under `wan-recovery*` and `wan-dispatch*`. The latter
recorded no FreeRDP TCP/UDP dispatch call lasting over 20 ms, while demonstrating
sender queues and periodic large pictures.

An 8 ms staggered backup ACK was also tested. It delivered 57.41 updates/s in
101.03 settled seconds, with eight host-feedback pauses over 80 ms. That did
not clearly improve pause frequency compared with immediate redundant feedback,
so the delayed-feedback queue and timer were removed. Its `wan-stagger*`
measurements remain for comparison.

The TCP-only diagnostic froze after about 22 seconds and is not a valid FPS
comparison. An initial mirrored-feedback trial hit UDP retry limits and
automatic reconnects; its full `wan-feedback120.jsonl` is retained and must not
be counted as a successful run. Later settled comparisons passed, but these
failed trials are not fully explained by an isolated controlled fault.

The GPU engine counter check measured about 65% encoder use on shy-pc, and 28%
video-decoder / 50% rendering use for FNRDP on Acer. Those two-second process
samples establish headroom at those instants, not whole-session GPU utilization.

## Final validation

The retained keyframe/congestion build passed a 180-sample live run. All 176
connected samples reported GPU AVC444v2 with no fallback. Including startup,
the delivered average was 56.84 updates/s. Excluding the first 20 connected
samples, 156 samples covered 155.03 seconds at **56.94 delivered updates/s**,
median ping 134 ms, median encoding 6.08 ms and decoding 11.52 ms. The median
sampled p95 frame interval was 25.74 ms and the worst settled sampled interval
was 161.47 ms. The screenshot captured a rolling 60.0 FPS reading; that is not
the sustained average.

Frame traces in that settled interval measured 59.49 completed arrivals/s.
There were 13 host-feedback arrival pauses over 80 ms and five forward UDP
recovery pauses. The worst five arrival gaps, approximately 153-160 ms, matched
missing forward UDP sequences while the host kept sending at approximately
16.7 ms intervals. No pause in this final trace was left in the preliminary
transport/dispatch category. Ten measured congestion reductions respected the
RTT guard. Large routine pictures were 3,600 desktop updates apart, approximately
60-61 seconds, rather than 120 updates apart. See `final-pause-correlation.json`.

Thus the periodic keyframe bursts and excessive recovery cuts are fixed, and
feedback-related capture stalls are reduced. **Occasional freezes remain; a
locked 60 FPS result and a fully stutter-free WAN session are not established.**
More work on feedback recovery and forward-loss recovery is still needed.

The retained implementation passes 216 Rust library tests (21 hardware/live
tests ignored), strict all-target Clippy, the release client/host build and
packaged CTest. The 600-frame CPU color-history regression crosses the former
short GOP repeatedly, checks moving colors and verifies both fresh histories
start with IDRs after recreating at a different size. Live GPU encoding and
Intel GPU decoding are covered by the Acer/shy-pc run.

No new Windows/macOS interoperability matrix or two-monitor WAN benchmark is
implied by these single-output tests. Physical mouse feel was not measured by
the synthetic input checks.

## Installed state

The retained build is installed on shy-pc, Acer, dev VM and test VM. All 22
packaged runtime files match across the four machines; see `installed.sha256`.
The running Acer client uses `/usr/bin/fnrdp`, and the host services were
restarted on all four machines. Temporary frame tracing was removed.

A post-install remote title-bar drag moved the owned window, confirmed by
compositor geometry notifications. The keyboard-triggered maximize/restore
check completed all 12 transitions. Initially it accepted only Latin M;
logging showed the active Hebrew layout delivered character 1510 instead.
After correcting the owned fixture to accept that key too, it passed. These
are functional input/window checks, not sustained FPS or mouse-feel evidence.
See `window-drag.log` and `window-maximize-restore.log`. The test window and its
compositor probe were removed afterward. Acer is left connected to shy-pc on
hardware AVC444v2.

The stored screenshot contains only Connection information. Full desktop
captures and clipboard/configuration snapshots are excluded from these
artifacts.
