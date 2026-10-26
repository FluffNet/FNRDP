# Physical playback gain and independent choices - 2026-10-26

The user reproduced silence through the SteelSeries Arctis Nova 3 during a
Windows App connection configured to play audio on the remote computer.
Firefox was unchanged (PID 251372), its stream was uncorked and unmuted,
PipeWire carried a nonzero signal, and ALSA buffers advanced. Native playback
worked at the same S24_3LE/48 kHz format. The hardware PCM level differed:
native was 175/175 (0 dB), but takeover left 112/112 (-23.63 dB) despite the
150% sink volume shown by the desktop. Restoring the measured native level
manually restored audible RDP playback; the user confirmed it. Two subsequent
native takeovers recovered audible Firefox playback without reopening it.

The candidate snapshots playback-only ALSA simple-mixer controls before native
seat takeover, alongside the existing native output identity and application
routes. It loads the system ALSA library dynamically, adds no crate/package,
never binds capture setters, and excludes controls shared with capture. Card
matching uses kernel device path and card identity, not a persisted card index.
Replay validates control name, index, channel and current volume range. Saved
mute states and exact levels are retained, rather than forcing maximum gain.

Only the remote-computer playback mode captures/replays these controls. The
client playback channel, sample delivery, timestamps and synchronization were
not changed. RDP output preference remains in host-audio-output, independently
of native-playback.json. Native recovery selects the saved native device,
otherwise an available native fallback after bounded enumeration. It retains
the missing preferred choice and does not overwrite it with the fallback.
Remote and dummy sinks and explicitly unavailable ports are excluded.

An initial candidate restored before output selection. The live check caught
setup resetting the gain after this successful restore. The corrected candidate
restores on the following poll after default selection and stream policy setup.
It performs a one-time replay for each created card, not an ongoing gain clamp.
The final live check showed 175/175 automatically without a manual adjustment;
logs record output ready before mixer replay. Firefox remained PID 251372.
At the captured check, RDP selected the Dell monitor, while the saved native
preference and original application route still pointed to the headset.

Validation: release compilation without compiler warnings; 370 unit tests and
eight integration tests passed (36 environment-dependent tests ignored).
An additional explicitly authorized ALSA hardware test passed, snapshotting and
replaying the existing headset controls without changing their values. Unit
coverage includes range validation, independently resolving native headphones
when RDP selected a monitor, absent-device fallback and exclusion of dummy,
remote and unplugged outputs. Package integrity reported 63 files, zero altered.

The corrected package is installed on shy-pc. Auditory confirmation of the
updated automatic path and the monitor-RDP/headphones-native matrix is pending
user participation. Missing-device fallback is covered by automated fixtures;
a physical unplug test has not been performed. Other machines have not yet
received this audio candidate.
