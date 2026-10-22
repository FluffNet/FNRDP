# Dolphin sidebar and remote sign-in follow-up - 2026-10-22

## User-visible changes

**Client shared folders** now appears directly under **Remote** in Dolphin's sidebar, in addition to its existing Network location. It opens the same redirected filesystem. The shortcut is created only for a connected client that shares folders and is removed on unsharing, disconnection or a folder-helper crash.

The FNRDP remote sign-in page now has a show/hide password eye button. Passwords remain hidden by default, and submission, rejection and Escape reset visibility. While explicitly revealed, the preview and rendered image remain inside the existing private, disposable RAM runtime directory. Temporary Rust serialization buffers are erased. The client connection dialog already had its native Kirigami password eye.

The remote sign-in keyboard now applies the client's Num Lock and Caps Lock synchronization flags. Previously the sign-in handler ignored them, so keypad digits could be interpreted as navigation keys despite Num Lock being on at the client. This change is confined to the isolated sign-in screen.

## Implementation

- Rust owns sidebar URL validation, idempotency, duplicate removal and connection lifecycle. A small typed Qt binding calls the system `KFilePlacesModel` API. KDE owns bookmark persistence, grouping and notifications; FNRDP does not rewrite the bookmark XML itself.
- Only the current connection's unpredictable reserved Network URL is added or removed. Other bookmarks and other connections' entries are preserved. The helper runs offscreen, with a bounded timeout, only on sharing lifecycle transitions.
- The existing user-service stop hook removes the sidebar entry after a mount-helper crash, alongside Network-location and FUSE cleanup.
- The system `kio` dependency is now explicit in CMake and package metadata. No Cargo dependencies were added. Password input logic remains Rust and its interface remains QML.
- Account lockout policy and account passwords are unchanged. A temporary failed-login lockout on shy-pc was cleared separately; subsequent authentication succeeded.

## Verification

- Release build, full CTest and strict all-target Clippy passed.
- The real FUSE/user-service/KIO fixture verifies the actual KDE **Remote** group, sharing removal and reannouncement, socket-loss cleanup and SIGKILL cleanup.
- A VM-to-VM RDP session verified the shortcut visually in Dolphin. The existing file-read/write and client-crash checks remain applicable to the same redirected mount.
- Rust regression coverage checks idempotency, duplicate removal, strict URL validation and preservation of unrelated sidebar entries.
- US and Hebrew keyboard tests check Num Lock keypad input; the Caps Lock test verifies uppercase and the transition back to lowercase.
- A real offscreen Qt sign-in test clicks the rendered eye-button bounds, checks reveal/hide behavior, then verifies submission, rejection and Escape clear the preview. Test data uses synthetic secrets, never user credentials.

![Dolphin Remote sidebar](shared-folders-sidebar-2026-10-22.png)

![Remote sign-in password eye](sign-in-password-eye-2026-10-22.png)

## Deployment

Final runtime hashes and synchronization results are recorded below after installation. The Acer is explicitly left pending at the user's request while it is unavailable.

The final build is installed and active on the dev VM, test VM and shy-pc. All 24 packaged-file checks matched each machine's expected manifest, retaining the correct existing KWin adapter for its KDE version. Main-user host services and the test VM's QA host were restarted with no active RDP connections. The Acer remains on its previously installed sidebar-only build, explicitly pending at the user's request. Further interactive testing is confined to the VMs while the user uses shy-pc.

- Client: `f68d435a6b6a34b508e38f4b7e8869c29acfc73d58490bf0238c96b20361c190`
- Host / printer backend: `424edb38cba2f4d4bcde6c9a9feefe398564f16b64ec6705710babb1a6cd055c`
