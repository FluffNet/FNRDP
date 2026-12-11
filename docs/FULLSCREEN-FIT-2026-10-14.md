# Fullscreen fitting regression - 2026-10-14

FNRDP 2026.10-22 fits a single fullscreen view to the actual received framebuffer. Previously, advertising display control made the view crop against the requested host-monitor rectangle even when KRDP continued sharing a smaller physical desktop. This left unused space and could hide part of a larger desktop.

The change is in QML. Monitor requests, Windows multimonitor crops, Rust input mapping and the guarded clipboard fallback are preserved. The existing Qt adapter objects were reused; no C++ or Python implementation or compilation was added.

## Live checks

| Check | Result |
| --- | --- |
| KRDP portal: 1280 x 800 desktop in a 1920 x 1200 fullscreen view | Fills the view; all nine targets clicked exactly once |
| KRDP scale-only change to 200% | Correct 0/4/8 targets; no reconnect |
| KRDP increase to 1920 x 1080 with 125% server scaling | Correct 0/4/8 targets; centered 1920 x 1080 image with 60-pixel aspect bars |
| KRDP decrease to 1024 x 768 at 100% | Correct 0/4/8 targets; centered 1600 x 1200 image with 160-pixel side bars |
| Installed build: KRDP 2560 x 1080, larger than the client screen | Whole desktop fits at 1920 x 810, centered vertically; correct 0/4/8 targets |
| KRDP clipboard | 40/40 alternating Unicode transfers; sharing off/on, rapid changes, newer local copy and repeated text pass. Guarded native recovery ran 26 times |
| Windows 10: initial 1920 x 1200 | All nine targets recorded by a separate Rust Win32 fixture; native-pixel comparison passes |
| Windows live resolution: 1024 x 768, then 1280 x 800 | Correct 0/4/8 targets at both sizes, without reconnecting |
| Windows windowed automatic resolution: 960 x 640 | Correct 0/4/8 targets and native-pixel comparison passes |
| Windows at 125% client Wayland scale | Correct 0/4/8 targets; after the display update settles, framebuffer 1920 x 1200, logical client view 1536 x 960, pixel ratio 1.25; native-pixel comparison passes |
| Windows three monitor views, including portrait | 3360 x 1280 framebuffer; crops 1280 x 800 at 0,0, 800 x 1280 at 1280,0, and 1280 x 800 at 2080,0. Native-pixel comparisons pass for all three views |
| Windows Unicode clipboard | Forward text validated by the Windows clipboard fixture; returned Unicode matches the native KDE clipboard |
| Existing Rust suite and QML projection checks | 77 Rust tests pass, one live-wallet test skipped; display projection and multimonitor UI checks exit successfully |

Automatic recovery was disabled during the resolution/scaling checks. KRDP had one connected status for all four mutations. Windows retained Extended NLA; the final normal KRDP connection uses TLS after the known system-account Extended-NLA failure.

The Windows fixture's dimensions and pointer coordinates are Win32 application coordinates. Windows DPI virtualization can make them differ from the received framebuffer dimensions during a scale change. The settled native-pixel comparison checks the actual received/rendered raster separately.

## Photos and reproduction

![KRDP 1280 x 800 fills the fullscreen view, all nine targets passed](images/fullscreen-fit/krdp-1280x800.png)

![KRDP 1024 x 768 preserves aspect ratio and pointer positions](images/fullscreen-fit/krdp-1024x768.png)

Additional photos: [Windows fixed-resolution fit](images/fullscreen-fit/windows-1024x768.png), [Windows fractional client scale](images/fullscreen-fit/windows-scale125.png), and [primary crop of the three-monitor Windows session](images/fullscreen-fit/windows-three-monitors-primary.png).

![Larger KRDP desktop fits without cropping; three intended targets passed](images/fullscreen-fit/krdp-larger-desktop.png)

![Installed FNRDP left connected normally](images/fullscreen-fit/working-final.png)

The separate [Windows pointer fixture](../tests/live/WindowsPointerSink.rs) uses Rust and system Win32 calls, with no crates. The [KRDP target fixture](../tests/live/PointerSink.qml) uses QML. Both draw independently of FNRDP and record visible target hits. See [structured baseline](../tests/baselines/fullscreen-fit-2026-10-14.json) and [Windows event receipts](../tests/baselines/windows-fullscreen-pointer-2026-10-14.jsonl).

The first manual Windows probe tried a control intentionally hidden in fullscreen and hit the test-agent guard. It was repeated through the existing resolution API; that is not counted as a product failure. Fractional-scale measurements were repeated after negotiation settled.

The older Windows `--exercise` workflow completed its Unicode clipboard transfer but did not finish the subsequent resize/info stage on either 2026.10-21 or 2026.10-22. Its incomplete workflow is recorded separately from the passing native clipboard comparison and dedicated resize/pixel checks; it is not counted as a new regression or a complete workflow pass.

The shared KRDP server is restored to 1920 x 1080 at 100%; the client output is restored to 1920 x 1200 at 100%. Disposable pointer windows and the Windows scheduled test task are removed. The installed FNRDP is left connected normally to KRDP with clipboard sharing, shortcut forwarding and recovery enabled.

This fixes the client fitting issue. KRDP direct-backend input bugs, virtual rendering and service lifecycle findings remain in [krdp.md](../krdp.md). Physical input feel, all Windows releases and the final Plasma 6.8 release are outside these checks.
