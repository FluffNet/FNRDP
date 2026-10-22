# Retained GPU pixels - 2026-10-21

This is another checkpoint toward sustained single-monitor 1440p60 AVC444.
Direction: shy-pc RX 7800 XT client to Acer HD 620 host, one 2560x1440 output.
All throughput comparisons below use a 60 Hz virtual display unless specified.
Rates are differences in delivered-update counters after excluding the first
eight seconds. They are not physical scanout or measured mouse-to-photon latency.

## Implemented

The compute color converter compares normalized output bytes with the content
already present in a reusable VA-API surface. It skips stores whose bytes would
be identical. Every invocation owns its texels. A half-byte threshold preserves
exact quantized values. First use or a changed brightness/color role forces a
complete write; surface pairs are reordered to retain their previous roles.
The FFmpeg pool still owns each frame and VA synchronization precedes export.
There is no unbounded frame queue or extra CPU readback.

This path is enabled by default; FNRDP_HOST_CONDITIONAL_STORES=0 retains the
previous complete-write path for diagnostics. Unsupported packed views retry
ordinary byte-plane compute, unsupported read/write images retry complete GPU
writes, then the existing fragment/CPU/encoder fallbacks remain available.
No new dependency, codec quality reduction, C++ logic or idle-host work.
An idle shy-pc host remained at one thread with zero added CPU ticks in a
five-second sample while its separate client connection stayed active.

AMD testing exposed an older optional packed-view problem: EGL could accept
an RGBA reinterpretation of a format-dependent tiled plane yet return incorrect
pixels at 1350x900. Packed reinterpretation is now limited to linear storage and
uncompressed Intel X/Y byte tiles. Other modifiers retry native R8/RG8 GPU views.
The previously failing forced-packed AMD reference test passes afterward.
The kernel documents format/modifier pairs and the byte addressing of those
Intel layouts in [drm_fourcc.h](https://github.com/torvalds/linux/blob/master/include/uapi/drm/drm_fourcc.h).

## Measurements

| Workload | Delivered updates/s | Notes |
| --- | ---: | --- |
| Same candidate, retained stores disabled, small animation | 46.40 | control |
| Retained stores, original exact-byte comparison | 53.01 / 52.70 | repeated independent connections |
| Retained stores, two-minute small-animation run | 53.54 | 110.7 s steady interval |
| Half-byte comparison candidate | 51.74 | overlaps a short hardware oracle check; not a clean speed comparison |
| Final candidate, default setting, one-minute small animation | 53.24 | 50.9 s steady interval |
| Installed build, default setting, one-minute small animation | 52.49 | 50.9 s steady interval; source verified at 60 |
| Retained stores, 48 moving cards | 51.90 | source approximately 59-60 |
| System Settings window drag | 55.97 | verified title-bar movement; source approximately 59 |
| Retained stores with preparation overlap disabled | 47.36 | slower; overlap retained |
| Fresh small-animation fixture at 169.831 Hz | 24.92 | rendering/capture overload persists |

The repeated small-animation comparison is roughly a 15% improvement. Regular
window dragging improves over the earlier 47.35 result, but this is not a stable
60 fps pass. Typical 60 Hz-run encoding time decreased from about 21.6 ms to
18.5 ms; sampled presentation p95 remained roughly 23-27 ms, with occasional
longer gaps. The maximize/restore fixture still has uneven transitions; its
average FPS includes deliberate 2.5 s idle periods and is not a throughput test.
Do not treat its idle gaps as proof of a rendering stall or claim it solved.

A separate 32 s PMU run with the small animation averaged 90.72% video-engine
busy and 64.97% rendering busy, negligible video wait/semaphore counters,
6656 MiB/s reads and 3317 MiB/s writes. These counters do not establish a hard
hardware ceiling or eliminate contention elsewhere in the pipeline.

## Validation

- 201 regular Rust unit tests, packaging test and negotiation-parser test pass.
- Strict all-target Clippy, optimized test build and optimized host build pass.
- Real Intel HD 620 and AMD RX 7800 XT tests compare all Y/U/V samples with
  the system FreeRDP reference, including non-aligned/padded dimensions.
- Retained surfaces are byte-identical to a complete GPU repaint oracle over
  thirteen frames: unchanged content, moving patches, padded-edge changes,
  full color inversion, and pool reuse while earlier pictures remain held.
- Both Intel packed and ordinary byte-plane paths pass. AMD ordinary planes
  and forced-packed-to-byte-plane fallback pass. No NVIDIA hardware run.
- Forcing compute off also passes Intel's plane-reference test; fragment
  conversion keeps the original write-only surface export requirements.
- Independent H.264 CPU/GPU decoding of identical 2560x1440 and 1920x1080
  packets matches exactly in RGB on AMD; GPU mean decode time was 4.99 ms.
- Capture-damage metadata negotiation was investigated, but no metadata
  observer reordering, fixed startup delay or unused parser is shipped.

## Scope still open

Sustained 1440p60, higher partial-update rates and maximize/restore stalls remain
unfinished. The four-machine installation is a synchronization check, not a
new Windows/macOS, two-monitor or WAN performance pass. No new accounts or
permanent clock/lock-policy changes were made.

All 22 packaged runtime files match by SHA-256 on shy-pc, Acer, the dev VM and
test VM. Host/CUPS hash is e2d2535a82f56b67a34e205b40dc0b4ba6d813cac695312621c4954bbce6672b;
the unchanged client hash is ecb7c62b17c2db1f8aa596f340919d3abf354584c68d40d8c57dd854b158b658.
Version remains 2026.10-3. Temporary candidate overrides and test workloads
were stopped; Acer runs /usr/bin/fnrdp-host and shy-pc runs /usr/bin/fnrdp.
The client is left connected, one 2560x1440 output at 169.831 Hz. This is an
idle configuration check, not proof of 170 fps delivery. Existing desktop
sessions were preserved during the service update.

Restarting the complete server service set invalidated the prior TLS reconnect
grant. The automatic connection reached the sign-in screen; the host explicitly
logged that fresh interactive authentication was required. A fresh client
connection supplied the password and restored the existing desktop. This is
not a passwordless full-server-restart recovery pass; it differs from the
previous network-interruption recovery check.

![Measured 60 Hz test configuration, about 52 fps delivered](information-1440p60-dialog.png)

![169.83 Hz mode restored after testing; idle output is expected to report zero fps](information-170hz-idle.png)
