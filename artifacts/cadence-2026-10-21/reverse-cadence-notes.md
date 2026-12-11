# Acer client to shy-pc host - 2026-10-21

One Acer internal display, 1920 x 1080 at 60.049 Hz. The remote virtual
display runs at 60 Hz. Native independent H.264 AVC444v2, VA-API encoding on
the RX 7800 XT, VA-API decoding on the Intel HD 620. The fixture independently
measures its source animation and queued window updates at about 60 fps.

The early shared-image presentation candidate decoded about 60 fps but
presented only about 40-48 fps. Reusing exported RGB targets and their Qt
imports removed allocation work, but did not by itself fix presentation
cadence. Avoiding an extra blocking swap wait brought delivery close to 60.
Qt's public QSurfaceFormat swap interval API applies that adjustment; the
client remains driven by incoming remote updates. This does not measure
physical scanout or end-to-end input latency.

The sustained sample in pacing-sustained.jsonl spans 153.024 seconds between
its first and last timestamps. The delivered counter increased by 9,159,
equivalent to about 59.85 fps over that interval. Graphics statistics are
periodically published, so counter endpoints have some publication-time
uncertainty. Thirty sampled short-window readings ranged from 56.94 to
61.09 fps, with a mean of 59.65. The latter is not a claim that the panel
physically exceeds 60 Hz. Short dips remain; this is not a perfectly flat
60 fps result.

After explicit GPU read-completion fences and automatic selection were added,
the production run in production-sustained.jsonl delivered 7,153 updates over
121.148 seconds, about 59.04 fps. Its sampled short-window readings ranged
from 51.97 to 60.13 fps; the one low sample had about 57.39 decoded fps.
This final run takes precedence over the earlier candidate's higher mean.
Removing Qt's update idle delay did not improve it: no-idle-sustained.jsonl
records about 58.78 fps over 58.281 seconds. That override was removed.

Host processing was about 6 ms. Client decoding/reconstruction was usually
about 9-13 ms. The earlier UI screenshot records 59.2 delivered fps and 10.2 ms
decoding. The final ordinary-client screenshot records about 59.8 fps.
Capture and UI screenshots are excluded from the sustained runs.

The native decoder queue now admits the whole legal three-frame sender
window even when its worker has not started consuming it. This prevents a
scheduling burst from incorrectly rejecting the channel and falling back.
CPU fallback readback uses a cached GPU reader instead of repeatedly
creating EGL contexts or reading AMD VRAM through a slow CPU mapping.

Shared GPU images use a bounded pool and are not overwritten while referenced
by snapshots, Qt textures or screenshots. Imports are cached while their
source storage lives and evicted after it expires. The separate weak lifetime
token does not prevent exclusive reuse of idle targets. Native EGL completion
fences prevent reuse while Qt's GPU commands are still reading a surface;
older EGL implementations retain a synchronous completion fallback. Screenshot readback
restores the caller's previous EGL context, surfaces and API binding.

Validation:

- 198 regular Rust tests passed; 20 hardware/environment tests are opt-in.
- Strict all-target Clippy and the Qt client build passed.
- Real Intel and AMD EGL tests passed for RGB import reuse, expired-cache
  eviction, exclusive target reuse and restoring a bound/unbound context.
- Both-output H.264 CPU/GPU reconstruction comparisons passed with maximum
  RGB difference 0 on Intel and AMD, including retaining older GPU frames
  while decoding newer frames.
- Those isolated two-output GPU comparisons averaged 16.90 ms on Intel and
  2.74 ms on AMD. They are not live dual-monitor delivery benchmarks.
- The AMD two-output AV1 comparison also passed with maximum RGB difference
  0, averaging 5.39 ms on the GPU versus 20.49 ms with libdav1d on the CPU.
- Live minimize/restore and reconnect recovered GPU presentation at about
  60 fps on the Acer.
- Four deliberate 200 ms client pauses recovered without rejecting the
  native channel. Forced CPU presentation remained usable at about 51-53 fps.
- The ordinary installed client automatically selects GPU presentation on the
  Acer without codec/presentation test overrides.
- Both VM directions passed live connection smoke tests. These used an
  offscreen client and do not establish physical-device feel or display FPS.

The installed client and host binaries now match on the dev VM, test VM,
shy-pc and Acer. The version remains 2026.10-3. SHA-256 values:

- Client: b7521bc3d96af43939f0a36bb0bdf6b2c5fd070d6825967b1a774698b504816a
- Host: f5b10f048d12044701d820577169ba71d219c3c4d8e9c9a59709fd0c49a5900a

The real-GPU host tests still use their existing capture/overlap overrides.
This rollout does not establish automatic DMA-BUF negotiation on every GPU.
Desktop sessions and their applications were preserved during installation.

Repeated reconnects exposed retained glibc allocator pages after codec workers
ended. A diagnostic release of unused heap pages reduced RSS from about
663 MB to 480 MB without changing the live session. Client teardown now calls
glibc's malloc_trim after connection resources are freed. This is conditional
on Linux/glibc and runs only on teardown, not periodically or per frame. Three
subsequent reconnect checks observed about 476, 471 and 497 MB RSS, 46 threads
and 82 descriptors. This is a bounded short test, not a claim about arbitrary
long-term memory use. Regular tests, strict Clippy and the production build
passed again after this change.

The opposite direction's 2560 x 1440 full-color target and live dual-monitor
60 fps target remain separate unfinished work. This test is not evidence
that the Acer host can encode both full-color outputs at 60 fps. NVIDIA
hardware was not available for this shared-image path; CPU presentation
remains available when direct import is unsupported.
