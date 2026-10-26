# Windows App hardware AVC420 - 2026-10-26

Tested shy-pc's Radeon RX 7800 XT host against Windows App 11.3.7.3040
on macOS. The initial attempt to remove the macOS software-encoder restriction
produced black/corrupt updates and stopped acknowledging after three AVC420
pictures. Returning to the prior package restored operation.

An isolated 1920x1200 hardware stream and the actual failing live stream both
decoded through macOS VideoToolbox with hardware output surfaces and no decode
errors. The live stream contained a correct desktop image. Full-frame AVC420
without bitmap/cache updates still stalled, so mixing exact desktop updates
was not necessary to reproduce the initial failure.

The VA-API encoder emitted buffering-period and picture-timing SEI, including
HRD buffering, in addition to RDP frame timing. Holding the full-frame test
configuration constant and disabling these SEI timing messages allowed Windows
App to acknowledge hundreds of frames continuously. The fix keeps encoder
identification and recovery-point signaling, rate control and GPU encoding.
The successful run reached approximately 50-53 fps in some five-second video
intervals; this is not a sustained 60 fps guarantee.

Re-enabling normal exact desktop updates exposed a second issue: the GPU used
the standard RDP conversion while the existing working macOS software path used
full-range BT.601 with sRGB primaries/transfer. Switching between video and exact
bitmaps therefore produced visibly different color patches. The fix applies
the existing macOS conversion in the compute and fragment GPU shaders, retains
CPU conversion for a partial hardware path, and signals matching full-range
color metadata. Other clients retain the standard conversion. Actual hardware
failure retains the macOS color settings when falling back to software AVC420.

The final candidate removes the macOS-only hardware-encoder exclusion and
retains the previous software path when no hardware encoder can be opened.
No temporary graphics overrides, frame tracing or stream dumping remain in the
installed configuration. No audio timing or synchronization code changed.

Validation:

- Release compilation without compiler warnings; 371 unit and eight integration
  tests passed. There are 37 environment-dependent ignored tests.
- Explicit hardware checks compare GPU color planes to the working macOS
  software conversion across grays, moving colors, padded sizes and repeated
  surfaces. Compute, fragment and packed conversion runs passed.
- Standard GPU planes still match the existing RDP reference conversion.
- A regression test injects hardware failure and verifies retained software
  conversion and full-range color metadata.
- The corrected exported AVC420 stream decoded 12/12 frames through Mac
  VideoToolbox with hardware surfaces and zero errors. ffprobe reports pc range,
  smpte170m matrix, iec61966-2-1 transfer and bt709 primaries.
- Live final candidate uses h264_vaapi and EGL/VA-API GPU conversion with normal
  desktop updates. The user confirmed: "Colors look correct" while checking
  scrolling and moving windows, and reported improved smoothness earlier.

Windows App's UDP preference was off and the user enabled it during testing.
The host UDP listener was enabled throughout. The logged graphics sessions used
TCP; changing the client preference does not prove UDP was negotiated. No UDP
settings were changed in the fix.

Occasional video slowdowns remain a separate unresolved observation. The final
color verification does not claim these are fixed. Other client versions and
older mobile RDP applications have not been tested in this run. Synthetic color
and decoder tests do not replace the user's live visual confirmation.

The evidence omits live desktop bitstreams and screenshots containing unrelated
browser content. Those were used locally for diagnosis only.
