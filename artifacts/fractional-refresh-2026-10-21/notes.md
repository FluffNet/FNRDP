# Preserve fractional client refresh rates - 2026-10-21

The custom mode list sorted standard cadences alongside the client maximum and
deduplicated rates within 0.1 Hz, keeping the first entry. Acer's 60.048999786 Hz
was discarded in favor of 60 Hz. The list now retains standard lower cadences
that are at least 0.1 Hz below the maximum, then appends the exact client rate.
It never offers a standard cadence above the client's maximum.

The focused regression test covers 59.94, 60, 60.048999786, 74.97, 119.88,
169.831 and the 24 Hz lower validation boundary. The test, strict all-target
Clippy and the release client/host build passed.

Live Acer to shy-pc verification: requested 60.048999786 Hz, previously applied
60 Hz, now applied 60.049 Hz in the compositor's millihertz reporting. Connection
information displays 60.05 Hz for both applied and maximum rates. AVC444v2 remained
active with no fallback. This tiny cadence correction is not an FPS improvement
claim. See `comparison.json` and `connection-information.png`.

The client, host and CUPS backend were installed on shy-pc, Acer, dev VM and test
VM, their host services restarted, and all 22 packaged runtime file hashes were
confirmed identical (`installed.sha256`). Acer was left connected fullscreen.
