# Shared-folder names - 2026-10-22

The single selected client folder is announced as `FNRDP - <folder name>`. Windows receives the full friendly name in the public RDP drive DeviceData stream, separately from its short legacy DOS alias. Folder names preserve spaces and Unicode, while reserved characters and invalid path components are sanitized or rejected.

On Fluff Linux, Dolphin uses that same full name in Network and directly under the sidebar's Remote group. The sidebar entry opens the selected folder itself. It is removed when redirection ends, including connection loss and a crashed mount helper. This does not add a multiple-folder selector.

## Verification

- Test VM client to dev VM: the real redirected folder appeared under Dolphin's Remote sidebar, and its files could be read directly.
- Real FUSE/KIO regression: delayed folder announcement, hot unplug/replug, connection loss and SIGKILL all passed. The test checks the full sidebar/location label and direct access to `probe.txt` through the Remote URL.
- Test VM client to Windows 11 VM: Explorer's This PC showed `FNRDP - FNRDP Share Demo` under Redirected drives and folders. Reading and writing through `\\tsclient\FNRDP - FNRDP Share Demo` both passed within the RDP logon session.
- Unit coverage includes spaces, Hebrew names, root-directory fallback, legacy aliases and malicious path/control characters.

The photos use a disposable demo folder. No NAS contents or wallet secrets are included. Windows 10 was not interactively retested in this run.
