# Development and testing

Run these commands from the repository root after following the [build guide](BUILDING.md).
The commands below describe the existing integration harness; live checks require the matching test machines and devices.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
ctest --test-dir build --output-on-failure
./build/fnrdp --screenshot /tmp/fnrdp-ui.png
./build/fnrdp --capture-credentials /tmp/fnrdp-credentials.png
./build/fnrdp --check-credentials-resize /tmp/fnrdp-credentials-captures
./build/fnrdp --capture-about /tmp/fnrdp-about
./build/fnrdp --capture-ui /tmp/fnrdp-tabs
./build/fnrdp --capture-dropdown /tmp/fnrdp-recents.png
XDG_CONFIG_HOME=$(mktemp -d) ./build/fnrdp --check-connection-bar /tmp/fnrdp-bar-check
./build/fnrdp --check-profile-launch /tmp/test.rdp /tmp/profile-launch.png
./build/fnrdp --check-profile-launch /tmp/test.rdp /tmp/profile-import.png --import-only
./build/fnrdp --check-scrolling
./build/fnrdp --check-connection-controls
./build/fnrdp --check-saved-login
./build/fnrdp --smoke-test COMPUTER USER /tmp/fnrdp-session.png
./build/fnrdp --smoke-test COMPUTER USER /tmp/fnrdp-info.png --capture-connection-info --keep-open
./build/fnrdp --smoke-test COMPUTER USER /tmp/fnrdp-exercise.png --exercise
./build/fnrdp --smoke-test COMPUTER USER /tmp/fnrdp-images.png --exercise-images
./build/fnrdp --smoke-test COMPUTER USER /tmp/fnrdp-files.png --exercise-files
./build/fnrdp --smoke-test COMPUTER USER /tmp/fnrdp-large-files.png --exercise-files-large
./build/fnrdp --smoke-test COMPUTER USER /tmp/fnrdp-quick-settings --exercise-quick-settings
```

The integration mode reads its password from standard input, accepts the test certificate **for that session only**, captures the remote view, sends the Windows key, captures its result, and disconnects. Use only with a test computer whose identity you have checked. It does not save credentials or trust a certificate permanently.

`--capture-connection-info` opens and captures the live connection information dialog without sending remote keyboard input. Add `--keep-open` to leave the session and dialog open after capture.

`--exercise` checks automatic Unicode/multiline clipboard text in both directions, windowed resizing and measured connection information. Its Windows PowerShell fixture is written to OUTPUT.png.ps1. Set `FNRDP_TEXT_TEST_EXTERNAL=1` when an interactive test runner stages that script, or let the check launch it through the Windows Run dialog. Test clipboard checks replace the current clipboard contents.

`--exercise-quick-settings` captures the live bar and each page, checks manual resolution, fixed resolution during resizing, immediate auto-resize restoration, clipboard enabling after sign-in with sharing disabled, pending/reverted device and performance selections, and session restart without a password prompt. Use isolated XDG settings with `connectionBar/width=0`. These are synthetic UI checks against a real server; physical monitor movement and device feel still need hardware testing.

`--exercise-images` checks a real image round trip through Windows Paint: Fluff clipboard pixels, Windows clipboard retrieval, Paint paste/copy, and matching image pixels returned to the Fluff clipboard. It uses a fresh test Paint window. Image codec unit checks cover PNG transparency, DIB RGB colors, row padding, indexed/top-down bitmaps, DIBV5, malformed data, and allocation limits. `--check-connection-bar` uses isolated settings and synthetic mouse input to check docking geometry, horizontal/vertical hostname orientation, minimum length, unpinning, reveal-line visibility and the disconnect dialog. Cross-output movement and pin persistence are covered by `--check-multi-monitor`. Physical-device drag/resize feel requires hardware testing.

`--exercise-files` creates uniquely named text files on the Fluff and Windows Desktops, pastes onto the Windows Desktop, copies the Windows file back using a native KDE file job, and exercises Qt's copy-on-drop action. Contents are checked using SHA-256. `--exercise-files-large` copies a 256 MiB Windows file through Dolphin's actual clipboard paste and captures its native progress display. These checks require Explorer, PowerShell, and KDE's copy tools; the large-file GUI check additionally uses the test VM's virtual input service and Spectacle. Test files are left on the two Desktops for inspection. The synthetic Qt drop check is separate from a real Wayland Dolphin drag. The check also writes its Windows script to OUTPUT.png.ps1; an external test runner can stage and run that script in the logged-in Windows session when GUI command automation is unavailable. FNRDP_FILE_TEST_SCRIPT selects a staged script path.

Live file checks on the same VMs cover Explorer/Desktop text-file paste, a real Wayland Dolphin drag onto the Windows Desktop, bidirectional contents checks, and a 256 MiB Windows file pasted through Dolphin with native progress, Pause, and Cancel controls. The actual copy contents are verified; device feel still needs hardware testing.

Live checks on KDE 6 / Wayland with Qt 6.11.2 and FreeRDP 3.32.1 cover Windows 10 connections by IP and Windows computer name, mouse input, keyboard input, fullscreen switching, remote resizing, and bidirectional text clipboard. The six settings tabs and compact dialog were visually checked on KDE. Device redirection and gateway connections require additional test equipment.

Wallet/certificate integration checks use separate app launches and an isolated `XDG_CONFIG_HOME` for the certificate store. `--save-password --trust-certificate` saves a verified test connection; `--use-saved-password --require-trusted` reconnects without reading a password from stdin or accepting a certificate prompt. `--reject-changed` expects and rejects a changed certificate. `--forget-password` removes the selected wallet credential without connecting. These options require `--smoke-test COMPUTER USER OUTPUT.png`; wallet operations may display KDE's normal access/unlock dialog. Verified save, restart/reuse, removal, remembered certificate reuse, changed certificate rejection, and session-only trust leaving the stored certificate unchanged.

Encrypted-vault unit checks cover create/restart/replacement/removal, wrong master passwords, tampering with ciphertext/tag/salt/account metadata, private permissions, and conflicting writes. Live denied-wallet checks cover creating the vault after a successful Windows connection, startup unlock, saved-password reuse, rejecting a wrong master password, cancelling into manual credentials, and replacing a rejected saved password. For integration checks, `--master-password-stdin` reads the master password after the RDP password (or as the only line with `--use-saved-password` / `--forget-password`); neither secret is passed in arguments. `--cancel-master-password` checks the manual-credential path; combined with `--master-password-stdin`, it cancels during derivation to verify that cancellation cannot save the vault. `--through-credentials` runs the integration connection through the actual credentials dialog and its opt-in save behavior. With `--use-saved-password`, `--retry-password-stdin --save-password` reads a corrected password after any master-password line and enters it into the reopened dialog, verifying removal, correction, and opt-in replacement. `--check-saved-login` requires an isolated config with a previously successful connection; it checks Change, an empty account for a new address and restoration on return; run it once in each launcher mode. `--capture-about` checks the information button, license opening, license closure when About closes, and main-window closure while both dialogs are open, and captures the dialogs. Synthetic scrolling checks cover one Kirigami handler per settings view, wheel and pixel-delta touchpad input, native touch dragging, and bounds. `--check-connection-controls` checks a full IPv6 endpoint, computer-field width and recent-computer dropdown opening. `--capture-ui` also verifies that each settings scrollbar appears only when its content overflows. Physical mouse/touchpad/touchscreen feel needs hardware testing.

The backend suite is entirely Rust, including the former native vault/image/file/monitor cases and checks for legacy-vault compatibility, concurrent writes and crash-lock recovery, cancellation during key derivation, successful-login account scoping, certificate wait cancellation, coalesced input ownership, reconnection cleanup, stale clipboard replies and ping boundaries. Live Wayland checks confirm hostname/IP connections, fullscreen/restore/resize, exact Unicode text round trips, Paint image paste/copy with matching returned pixels, Windows Desktop file paste, native KIO return copying and copy-on-drop with SHA-256 verification. Vault create/restart/reuse and invalid saved-password removal/correction/replacement pass with isolated stores. An independent interactive Windows test launcher drives clipboard checks when shortcut-based command automation is unavailable. Physical-device feel and a full Flatpak distribution remain separate validation.

Appearance regression checks cover all 32 appearance combinations with both cache states against six FreeRDP parser defaults (384 cases), Client Info flag regeneration and reconnect cloning. Rust checks cover persistence, `.rdp` round trips and ignoring old speed settings. Live Windows 10 checks query the connected session's wallpaper, font smoothing, full-window dragging and menu-animation state: enabled, disabled and enabled again match the checkboxes across repeated logins. The simplified Experience tab was visually checked with every option enabled by default and no speed selector.
