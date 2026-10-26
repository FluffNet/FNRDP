# RDP-first desktop rendering investigation - 2026-10-26

## Cause and isolation

The dev VM has a Bochs display adapter with only `/dev/dri/card0`. The comparison
VM has a Virtio GPU and a DRM render node. FNRDP's desktop startup used the
absence of a render node to force `QT_QUICK_BACKEND=software` for a newly created
Plasma desktop. That selects Qt's raster scenegraph rather than Plasma's normal
Qt Quick rendering path. A console-created desktop never passed through that
FNRDP override, explaining why console login first avoided the artifacts.

KWin already used Mesa llvmpipe/OpenGL ES on the dev VM. A software OpenGL driver
and Qt's raster scenegraph are different rendering paths. Removing the override
lets Qt retain its normal backend with Mesa's CPU OpenGL fallback. Encoding and
color conversion still use AVC420 as required by the new codec policy.

Qt documents shader/effect and partial-update limitations in its
[software adaptation](https://doc.qt.io/qt-6.8/qtquick-visualcanvas-adaptations-software.html).
The diagnosis here rests on the controlled VM comparisons, not documentation
alone.

## Baseline evidence

- Native-console-first desktop: normal folder labels, no forced Qt backend.
- RDP first after boot at 01:42:10: forced raster backend and a dark rectangle
  behind folder text. Repository host 2026.10-6, software AVC444v2.
- RDP first after boot at 01:47:25: a temporary `QT_QUICK_BACKEND=rhi` override
  removed the label rectangle while retaining the repository host and software
  encoder. Wallpaper settings were scrolled to the bottom interactively and
  rendered cleanly. The temporary override was then removed.
- The codec policy was built, installed and verified before resuming the final
  renderer correction. RDP first after boot at 02:25:15 still reproduced the
  label rectangle using **AVC420/libx264**, with
  `QT_QUICK_BACKEND=software` in plasmashell. See
  `avc420-before-renderer-fix.png`, `policy-cold-baseline.json` and
  `policy-cold-kwin.txt`. Changing the codec alone did not remove this artifact.

## Scope

The correction only removes FNRDP's forced Qt raster backend. It adds no
dependency and leaves explicit administrator renderer choices intact. It does
not make the CPU-only VM eligible for native AV1/full-color codecs.

The macOS desktop locked during the investigation. Subsequent tests use the
repository's own offscreen FNRDP client and test agent. These decoded framebuffer
captures are distinct from interactive Windows App testing. Physical-GPU codec
paths and final-build interactive wallpaper scrolling need separate follow-up.
Shy-pc and Acer were offline and untouched. The comparison VM's installed FNRDP
package was not changed.

## Final candidate verification

- First final RDP-first boot: 02:36:53, boot ID in `final-cold-1.json`.
  No Qt backend override; KWin reports llvmpipe/OpenGL ES. The decoded desktop
  label is normal in `avc420-after-renderer-fix-boot-1.png`.
- Second final RDP-first boot: 02:51:10, a different boot ID recorded in
  `final-cold-2.json`. No console login preceded RDP. Again no Qt backend
  override. The owned fixture ran under the desktop's normal Qt backend.
  KWin text artifacts contain selected rendering fields; complete raw reports
  remain in the dev VM investigation directory.
- Existing `BitmapTransitions.qml`, phase 2: about 3,000 changing-color frames
  over approximately 50 seconds at 800x800, around 60 fps. The decoded image
  has no visible black blocks. Source and decoded images plus telemetry are
  included. The one-code-value animation was not synchronized to screenshot
  capture; these two images are not an exact-pixel assertion.
- `ColdBootWallpapers.qml`: 39 installed wallpapers, repeated across 117 grid
  entries and scrolled automatically in both directions. Five live changes
  passed: 1280x720, 1920x1080, 1024x768, 1600x900 and 800x800. A full reconnect
  completed, with host logs independently confirming a second negotiation.
- All 70 telemetry samples in `wallpaper-stress-samples.jsonl` report AVC420,
  libx264, hardwareEncoding=false and gpuConversion=false. The measured sequence
  spans about 164 seconds, including resize/reconnect and final comparison.
- After freezing the grid, compared the exact source to the decoded frame.
  Source transparency was composited mathematically against the window's
  `#202326` background. Mean absolute RGB error: 3.5986/255. RGB SSIM: 0.922542.
  AVC420 is lossy; neither metric asserts pixel-identical output.
- Unexpected-black check: source luminance above 96/255 and every decoded RGB
  channel below 24/255. There were **0** matching pixels and consequently no
  connected black region. This is a focused check for the reported black patches,
  not proof against every possible graphical defect.
- No coredumps were recorded during the final stress-test boot. The fixture
  exited through its test API; approximately 13.3 GiB remained available after
  cleanup. FNRDP Host remained active and enabled.
- The unchanged installed 2026.10-6 client also connected successfully to the
  final host. Its legacy native-channel offer was rejected for lacking GPU
  confirmation, and it displayed the clean desktop using AVC420/libx264.
  See `legacy-client-telemetry.json` and the second boot's desktop capture.

### CPU performance

Median delivered rates during this automated wallpaper workload:

| Desktop | Median fps |
| --- | ---: |
| 800x800 | 39.8 |
| 1280x720 | 34.9 |
| 1920x1080 | 27.3 |
| 1024x768 | 22.1 |
| 1600x900 | 30.2 |

Each larger resolution has only 5-6 samples and includes resizing/cache effects;
these are diagnostic observations, not comparable steady-state benchmarks.
The flat-color result is easier to render than wallpaper thumbnails. Automated
content-position animation does not measure physical wheel/touchpad feel.
Mesa also logged unsuccessful hardware/Zink probes before its working llvmpipe
fallback. The zero-warning claim applies to the compiler, not these runtime
device-probing diagnostics.

### Temporary package recovery

During an additional integrity check, the test operator initially generated an
incomplete `.MTREE` using only top-level paths with nonrecursive bsdtar. The
resulting reinstall skipped files, including FNRDP's required PAM login helper,
and temporarily blocked SSH account startup. This was a test-package mistake,
not a source-code change. The authorized VM guest agent restored the known
helper from the build staging. The manifest was then regenerated from all 64
staged paths and its complete path set was asserted before installation.

Reinstalled the complete candidate and verified **63 package files, 0 altered**
using root `pacman -Qkk`. Fresh normal SSH worked. The second final boot and the
wallpaper/resize/reconnect tests above happened after that repair. No PAM policy
was disabled and no VM hardware configuration was changed.

## Morning handback

Final fresh boot at 03:03:30. The dev VM at 192.168.0.93 has the complete local
2026.11-1 test candidate installed. Hosting and routing are active, hosting is
enabled, and port 3389 is listening. There is no mai desktop session or
diagnostic renderer override. The next RDP connection will be the first desktop
login after this boot. See `morning-ready-state.json` and
`final-installed-check.txt`. This candidate has not been published to the
fluffnet.org package repository.
