# Source animation verification - 2026-10-20

Direction: shy-pc (RX 7800 XT client) to Acer (Intel HD 620 host).
One 2560 x 1440 virtual monitor. These are development candidates, not a
completed rollout or proof that the two-monitor performance target passes.

The QML fixture now counts FrameAnimation updates and Window.frameSwapped
signals over measured wall-clock intervals. The latter means frames queued
for presentation, not physical scanout. Its binary marker changes with each
animation update. Source cadence and client-delivered cadence are separate.

| Run | Measured source animation | Measured source window queued | Client delivery |
| --- | --- | --- | --- |
| 60 Hz source, full-color native H.264 | about 59.95-60.05 fps | about 59.95-60.05 fps | about 45-46 fps |
| 169.831 Hz source, diagnostic AVC420 | about 127-129 fps after warmup | about 127-129 fps | about 21 fps |
| 60 Hz source, diagnostic AVC420 before ACK ordering fix | about 60 fps | about 60 fps | about 44-47 fps |
| 60 Hz source, diagnostic AVC420 after ACK ordering fix | about 60 fps | about 60 fps | about 57-60 fps |
| 60 Hz source, full-color H.264 with non-LP VA-API encoder | about 60 fps | about 60 fps | about 33-38 fps |

Higher source cadence adds GPU work and is not a valid way to claim a stable
60 fps full-color result. The animation is already running at the requested
60 fps in the normal test. At the faster mode, capture callbacks were about
90 fps even though the QML fixture queued about 128 fps.

The host loop previously consumed graphics channel ACKs before delivering
incoming UDP channel data. An ACK could therefore wait for another peer-loop
wake-up. UDP receive events and transport-before-graphics polling remove that
extra wait. The diagnostic AVC420 path improved after this ordering change.

Full-color native H.264 still needs about 21 ms per frame on this workload.
The HD 620 video engine measured about 89-91% busy; render engine total about
70%. This is not proof that every GPU resource is saturated. The earlier
isolated encoder benchmark alternated two prepared images and must not be
treated as live desktop throughput.

The ordinary Rust suite passes: 197 passed, 19 environment-dependent tests
ignored, zero failures. Strict all-target Clippy passes. Reverted the slower
non-LP hardware-encoder experiment. Restored the visible connection to normal
native full-color H.264 at 60 Hz. Two-monitor 60 fps, production packaging,
all-machine synchronization and GitHub push remain unfinished.

This is the historical checkpoint. Later reverse-direction results and rollout
status are recorded in ../cadence-2026-10-21/reverse-cadence-notes.md.
