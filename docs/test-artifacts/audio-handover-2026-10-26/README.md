# Physical audio handover - 2026-10-26

## Evidence and changes

The user reported a gap with no audio devices after returning to the physical
seat, followed by silent Firefox playback until Firefox was reopened.
shy-pc's recovery journal records the old sequence twice: native output absent,
restart pipewire-pulse, restart the entire PipeWire graph, then recover. Each
sequence took about 11 seconds. These logs confirm the disruptive recovery
sequence, but do not directly establish Firefox's internal failure state.

### Additional user observation about the pre-patch behavior

The recovery delay also occurred with playback redirected to the client's own
audio device. In that path, audio recovered properly and Firefox did not need to
be reopened. With playback on the remote computer's physical devices, Firefox
remained silent until reopened. These are two distinct symptoms: the delay was
shared, while the browser restart requirement was specific to physical-host
playback in the user's observation.

This narrows further investigation toward physical-output removal/recreation
and application routing across that handover. It does not by itself establish
which operation stranded Firefox, nor verify the patched physical playback path.
The user's impression that the delay is now resolved is encouraging, but audible
Firefox recovery after a real physical-device handover remains unverified.

The new order checks playback, refreshes WirePlumber hardware/routing policy,
and only escalates to audio-server restarts if playback still fails. Healthy
audio is left alone, and a changed seat cancels recovery. Hardware discovery is
given a short bounded settling window after the policy manager starts. The
initial route preparation no longer waits three seconds on missing devices
before allowing that refresh to happen. Dummy or retiring FNRDP outputs cannot
make the physical playback check succeed.

Route recovery now has preparatory and completion phases. The original output
and per-application selections remain pending until a successful playback check
and final restoration. Previously the first pass cleared that state, making the
promised second restoration after a service restart a no-op. Entries from an old
boot are still discarded to avoid matching unrelated reused process IDs.

The bounded user helper has a 40-second ceiling for the additional recovery
stage. That is a failure ceiling, not a delay imposed on a healthy desktop.

## Verification

- Release build and CTest passed, with 371 regular tests and no compiler warnings.
- Recovery-state tests cover healthy playback, policy-only recovery, escalation
  after failed playback, cancellation on seat change, and bounded failure.
- The existing ignored live route test ran against a private PipeWire graph.
  Both default-following and explicitly pinned application routes survived a
  second output change between preparation and completion; pending state was
  retained until completion.
- A continuous silent PulseAudio client survived a WirePlumber restart in that
  same isolated graph. Its stream ID, client process, PipeWire process and
  pipewire-pulse process remained alive, and active playback links returned.
  See handover-result.json for the measured synthetic relinking time.
- Private runtime/config/state directories, a private D-Bus session, disabled
  hardware monitors and two test null outputs kept this test separate from the
  running desktop. Its owned processes were cleaned up afterwards.
- Actual sound on the physical outputs and audible Firefox recovery have not
  been verified: the user could not perform listening tests at this time.
  The silent test demonstrates routing and connection preservation, not
  end-to-end physical-device behavior.

No system-wide WirePlumber configuration, device naming, profiles, or future
Fluff Linux installation defaults were changed. Restarting WirePlumber can
still briefly recreate device nodes. PulseAudio and full-graph restart remain
last-resort fallbacks for genuinely failed playback and can disconnect clients.

The candidate package is installed on shy-pc and dev VM with no running host or
audio services restarted. Package verification reports 63 files, zero altered
files on both. The new helper is executed on the next authenticated physical
handover. The running seat service retains its previous 30-second ceiling until
its next restart; afterwards the new 40-second failure ceiling applies.
