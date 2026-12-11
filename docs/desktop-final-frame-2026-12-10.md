# Final desktop update regression

A normal FNRDP desktop could retain a faded closed window or an incomplete
checkbox until that area changed again. Waiting did not repair it.

On the dev PC with KWin 6.8.3, an ARM FNRDP client, AVC420/VA-API and the
ordinary CPU-mapped PipeWire capture path, an automatically closing QML
window reproduced the problem. The ghost was already in the host's composed
RGB cache. Independently decoding the recorded H.264 stream and reading the
ARM client's decoded framebuffer showed the same image. This located the
failure before client painting or decoding.

CPU capture also retained the last two GStreamer samples in the feed intended
for asynchronous DMA-BUF preparation. No preparation worker consumes that
feed in the ordinary CPU path. Those extra references kept PipeWire pool
buffers checked out after synchronous composition finished, potentially
leaving the compositor without a reusable buffer for its final update.

Only retain preparation history when DMA-BUF capture is enabled. CPU capture
still sequences and coalesces incoming frames, but releases its pool leases
when composition finishes. No periodic full-desktop repaint, video queue,
codec change, or compression change is introduced.

## Validation

- Instrumented unchanged host: 5 stale results in 14 close-animation trials.
- Same host with the unused history disabled: 28 consecutive completed trials
  cleared correctly, including four trials with the original longer workload.
  The first trial started before connection readiness and was excluded.
- The image check sampled a fixed interior region after the QML process exited,
  without pointer movement or a screenshot request that could force repaint.
- Eight capture regression tests passed, including a new GStreamer weak-reference
  check proving that CPU capture releases each consumed final buffer while idle.
  Existing prepared-frame, DMA readiness and cursor-only-frame tests also passed.

These are reproduction-specific results, not proof against every possible
stale-image failure or validation of every optional DMA-BUF configuration.

The clean installed host was then tested without the temporary tracing or
comparison environment. Three additional closing-window trials through the
ARM client's decoded framebuffer cleared correctly. The complete package file
inventory was checked against the previous test package, authentication was
accepted, and the normal host service remained active. A temporary packaging
omission of the PAM configuration was corrected before these final trials.
