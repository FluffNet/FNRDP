# Dolphin discovery of redirected folders - 2026-10-22

## Result

An active redirected-folder session appears in **Dolphin > Network > Client shared folders**. The selected FNRDP client folder is named **Shared** inside it. Windows clients that redirect multiple drives see those drives inside the same location. This is KDE's native Network-location mechanism, backed by the existing real FUSE filesystem, rather than a replacement file browser or a fake disk device.

![Client shared folders in Dolphin](shared-folder-discovery-2026-10-22.png)

Windows retains the standard **This PC > Redirected drives and folders** / `\\tsclient\Shared` behavior. Select sharing on the connecting computer and reconnect to change it.

## Implementation and lifetime

- Rust only; no additional dependencies or C++ changes.
- A private session descriptor advertises the real `/run/fnrdp-host-<user>/Client devices` mount through KDE's `remoteview` directory. A uniquely named link avoids overwriting users' existing locations.
- Folder availability is included in the helper's existing local liveness reply. No extra RDP device-enumeration polling is introduced. No discovery helper runs without an RDP device session.
- Native KDirNotify signals update already-open Dolphin windows when sharing starts or ends.
- Graceful disconnection and transport loss remove the entry and unmount the filesystem. The user service's stop hook also removes its own Network links and unmounts its own FNRDP filesystem after a mount-helper crash. The service manager removes the private runtime directory even after abnormal exit.
- FUSE auto-unmount remains an additional safeguard. The stop hook checks the exact mount path and `fuse.fnrdp` type before unmounting. Existing user locations and other accounts' sessions are preserved.

## Verification

- Release build and CTest passed on the dev VM.
- Rust tests: 240 passed, 22 ignored; integration suites: 3 + 1 + 1 passed. The explicit live folder test below is one of the normally ignored tests.
- Strict Clippy passed for all targets.
- A private-fixture live test uses a real root-free FUSE mount, user service and KDE KIO workers. It verifies no location before sharing, appearance after announcement, directory navigation, file reads, removal/reannouncement, socket loss, and SIGKILL of the mount-helper main process. Both failure cases unmounted the filesystem and removed the Network entry.
- A real RDP connection from the dev VM to the test VM redirected a fixture folder. KDE listed **Client shared folders**, read the client file, and wrote a file back to the client. Forcibly killing that RDP client removed the mount and the Network entry. The screenshot above is from that actual VM session.
- The virtual desktop, GPU, audio, pointer-lock and deferred updater implementations are unchanged. This is not a fresh Windows/Mac compatibility certification.

The normal live-test command, after building `fnrdp-host`, is:

```sh
FNRDP_FOLDER_TEST_HOST="$PWD/build/cargo/debug/fnrdp-host" \
CARGO_TARGET_DIR=build/cargo cargo test --locked --offline real_mount_dolphin -- --ignored --nocapture
```

This test needs the system's existing user systemd manager, FUSE and KDE KIO tools. It uses private directories and units and does not require root.

## Deployment

Dev VM, test VM, shy-pc and Acer have matching installed client, host and printer-backend binaries. All 24 packaged-file checks matched on each machine, retaining the correct existing compositor adapter for KWin 6.8.0 on the VMs and 6.8.1 on shy-pc/Acer. The main user host services and the test VM's QA host were restarted with no incoming RDP sessions active. Shy-pc's existing outgoing Windows connection was preserved.

Runtime hashes:

- Client: `c3d27dd2919eafc3a6a0c6994fb45496b39166bd4094586a023e98844f571e1d`
- Host / printer backend: `09219aed3be1d28c27edc46dbdaff09ae35b575fe02d9638fd7560d9cad8e24a`
