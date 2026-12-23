# Removable storage during authenticated RDP

FNRDP 2026.12-4 adds a narrow, connection-owned authorization for mounting
removable USB filesystems through UDisks2. It does not activate the physical
seat, change logind session classifications, or unlock the console.

## Why a separate authorization is needed

The desktop's VT stays inactive while the physical greeter owns the seat.
FNRDP already registers a separate authenticated remote login, but that login
has no physical seat. UDisks can therefore select `filesystem-mount-other-seat`.
Making that login generally equivalent to the active physical console would
also affect unrelated polkit actions and device access. This change instead
supplies only the missing mount authorization.

The installed polkit rule accepts exactly `filesystem-mount` and
`filesystem-mount-other-seat`, with UDisks-provided `drive.removable=true`,
`drive.removable.bus=usb` and `id.usage=filesystem`. System-device actions,
mounting on behalf of another user, fstab authorization, formatting, raw device
access, partition changes, encryption, eject/power-off and unmounting someone
else's volume remain subject to existing administrator policy. UDisks continues
to validate mount options and perform the mount itself. No app-specific mount
wrapper is introduced, so Dolphin, Drives and other UDisks clients use the same
permission decision.

## Connection ownership and revocation

Only the root account broker creates a lease, after authentication, desktop
preparation and the ready transition. It verifies the graphical session's UID,
class/type, leader PID/start time and systemd session cgroup. Permission queries
validate the current calling process's real/effective/saved/filesystem UIDs,
start time and cgroup. The process must belong to a verified desktop scope or
that account's shared systemd user manager. The desktop leader must still match.
Direct SSH sessions, other login scopes and other UIDs do not qualify.

The shared user manager is intentionally included because Plasma starts Dolphin,
KIO workers and other applications there. Processes of one UID share that user
manager and user bus: this is a session usability policy, not isolation between
mutually hostile applications or logins sharing the same Unix account.

Each authenticated control connection owns its lease. Explicit disconnect
(including recoverable disconnect) revokes it before locking/cleanup. EOF also
revokes it before cleanup. A reconnect must authenticate and acquire a new
lease. Overlapping connections release only their own lease. Normal network
failure detection still determines when the host observes a lost client.

There are no authorization files or group changes to survive a crash. The
polkit helper makes a fresh bounded query to the live root broker each time;
missing/crashed/stopped brokers and unknown identities fail closed. Only root
and the polkitd account may query the socket, and the unprivileged helper checks
that the responding broker is root. The query protocol cannot create a lease
or perform disk operations. Grants and revocations are logged to the guard's
journal. The rule returns `YES`, never a cached `*_KEEP` grant; failure falls
through to existing administrator policy.

Disconnect does not force-unmount an existing filesystem or revoke open file
descriptors. UDisks retains its normal ownership rules, including password-free
unmounting of the caller's own mounts. This avoids interrupting writes and
matches normal local desktop behavior. Only FNRDP's additional mount permission
expires.

## Verification

See the live test results below. Unit regressions cover process/cgroup scope
boundaries, start-time parsing, fail-closed state and overlapping lease release.

### Live dev-pc results

Tested on the authorized dev-pc at 192.168.0.25 with its SanDisk Cruzer Blade,
`/dev/sda1`, FAT32 volume `LOL`, using the existing shy desktop. UDisks 2.12.0
and polkit 128 were installed. The host-only candidate and polkit rule are
installed there; the previous host binary was backed up. The distro package
version still reports 2026.12-3 because this was a test binary installation,
not a replacement distro package.

- Baseline: a user-manager-launched `udisksctl mount --no-user-interaction`
  reproduced `org.freedesktop.UDisks2.Error.NotAuthorizedCanObtain`.
- Candidate, disconnected: the same additional authorization was absent.
- A real FNRDP client connected over loopback using its existing isolated
  smoke-test mode. After authenticated ready, the root broker logged grant 1.
  Desktop user-manager mounts of the SanDisk succeeded without interaction.
- Owner unmount succeeded without authentication. One initial unmount reported
  `DeviceBusy`; a normal retry succeeded. No forced/lazy unmount was used.
- A direct same-account SSH `udisksctl` request remained unauthorized even
  while the desktop's grant was active. An untrusted direct broker-helper
  invocation was also rejected.
- The read-only `tests/live/removable_storage.rs` probe queried the real polkit
  daemon for the Plasma shell subject. All ten cases passed before connection,
  during connection, after normal disconnect, after reauthentication and after
  abrupt client termination. Wrong bus/removability/usage and all tested
  system-disk/other-user/format/raw-access/fstab actions did not gain approval.
- Normal disconnect logged revocation of grant 1. A subsequent new mount from
  the user manager was denied; ordinary owner unmount remained available.
- Reconnection acquired grant 2 and mounting succeeded again. SIGKILL of only
  that disposable client immediately produced revocation of grant 2. A new
  user-manager mount was denied afterward.
- Physical seat0 stayed on greeter `c1`; desktop session `4` and original leader
  PID `2009` survived. The desktop VT remained inactive throughout.
- Rust regressions: 417 passed, 40 explicitly ignored, zero failures. Disk-space
  tests used a disk-backed TMPDIR because this PC's RAM-backed /tmp is too small
  for the existing large-file fixtures.

These tests exercise real UDisks mounts and the real polkit policy used by
Dolphin/KIO and Drives. They do not claim a manual button-click test in each GUI,
a USB hotplug stress test, or a physical-console login test. No filesystem
formatting or partition modification was performed.

### Repeating the checks

Compile the read-only policy probe with:

```
rustc --edition=2024 -O tests/live/removable_storage.rs -o /tmp/removable-storage-probe
sudo /tmp/removable-storage-probe allowed PLASMASHELL_PID
```

Use `denied` instead of `allowed` before connecting and after disconnecting.
Polkit only permits trusted callers such as root to supply synthetic action
details; this probe therefore requires sudo. It only queries policy and never
executes disk operations. Use a fresh subject if local administrator rules
or previously retained administrator authorizations affect the comparison.

References:
- https://storaged.org/udisks/docs/udisks-polkit-actions.html
- https://www.freedesktop.org/software/polkit/docs/latest/polkit.8.html
