# KRDP compatibility baseline

## KDE / KRDP 6.8.0 final - tested 2026-10-16

**The final stack improves authentication selection, observed shutdown reliability and virtual-output rendering. It does not resolve all KRDP limitations.** This section supersedes the beta results below for the checks explicitly repeated here.

Verified installed KRDP, KWin, Plasma Workspace/Desktop, KPipeWire and KDE portal **6.8.0-1**, and live KWin **6.8.0**. KRDP uses the system executable and libraries. Server Qt is 6.12.0-3, Frameworks 6.31.0, FreeRDP 3.32.2, PipeWire 1.6.9 and libei 1.6.0. FNRDP remained **2026.10b-1**, SHA-256 `cd8c2322b8d44e0c82b5cb01377524c5a9a5e899967ceb007151755acafd9d9b`; no application code or version changed. The beta comparison client predated the already-tested FNRDP fullscreen fix, so improved fullscreen fitting is not attributed to this server upgrade.

### What improved since the matching 6.8 beta

| Check | Matching beta baseline | Final 6.8.0 result |
| --- | --- | --- |
| PAM/system-user negotiation | Incorrect Extended NLA selection, failed authentication, then TLS | **Fixed selection:** TLS immediately for offers 0x0b, 0x03 and 0x01. First scripted authentication 142 ms, restart 46 ms; no failed NLA round trip |
| Configured RDP account | Extended NLA selected | **Honest route selection:** ordinary NLA selected for 0x0b and 0x03; TLS rejected. Successful authentication in 93 ms; subsequent visible session authenticated in 43 ms. Extended NLA is explicitly disabled |
| Incorrect configured-account password | Two failed NLA-family attempts | **One rejection:** ordinary NLA failed in 37 ms; no TLS/Legacy downgrade |
| Graceful KRDP shutdown | Four of six stops timed out at 15 seconds | **Six of six clean:** 32, 35, 66, 55, 52 and 96 ms, including active NLA/TLS sessions. The old intermittent stall did not reproduce in this bounded run |
| Virtual-output software QML rendering | Timer ran but server/RDP pixels froze at marker 0 | **Updating now:** direct output showed markers 48 then 130; portal output at unchanged 1024 x 768 advanced from 119 to 156. Both use the same software QML fixture. This is a full-stack improvement; the individual Qt/KWin/KRDP cause is not isolated |

The final KRDP source explicitly adds `ExtSecurity=false` and replaces two PipeWire `setActive(false)` shutdown calls with `stopStreaming()`. The latter is consistent with improved stops, but the test does not isolate causation or prove every shutdown race eliminated. See the [official beta-to-final comparison](https://github.com/KDE/krdp/compare/v6.7.91...v6.8.0).

Relative to **old 6.7.5**, the final default portal path also retains the improvements already seen in the matching beta: pointer input survives physical scaling/resolution changes, display control is available, and virtual displays resize live. These are not newly discovered final-only changes.

### Works in the repeated checks

- Shared physical desktop: visible 1920 x 1080 image and working input.
- Default portal: correct target 0/4/8 receipts after scale-only 200% and after changing to 1024 x 768, with FNRDP recovery disabled throughout the mutations.
- Both virtual backends: manual 800 x 600, 1280 x 800 and 1024 x 768 requests change the real output/framebuffer without reconnecting. Portal virtual input reaches 0/4/8 correctly.
- Unicode text clipboard: **100/100**, 50 each direction, plus sharing off/on, rapid changes, newer local copy wins and repeated identical text. Native KDE clipboard contents were checked, not only the Qt object.
- Keyboard: 16 application combinations recorded remotely (Ctrl+A/C/V/X/Z/Y/S/F/W/Q, Ctrl+Tab, Ctrl+Shift+Tab, Shift+Tab, Alt+Enter, Escape and Enter). Native Meta, Alt+Tab, Alt+F4, Ctrl+Shift+Esc, Ctrl+Alt+Del and focused Win+L also passed. Alt+F4 closed a disposable remote fixture while FNRDP stayed connected.
- Fresh TLS connection while the remote desktop is locked, followed by unlocking through RDP Return/digit scancodes/Return. Automatic recovery was disabled; no host unlock was used for this check.
- Restart session applied and later removed a disposable shared-folder selection, retained TLS and reused the unsaved password without prompting.
- Ping and bandwidth reporting: connection information showed TLS, 1920 x 1080, sub-millisecond RTT and a bandwidth estimate (126.5 Mbps in the saved photo). This is protocol telemetry, not a speed benchmark or proof of better encoding/adaptation.

Physical device feel, an exhaustive shortcut matrix and actual constrained-network quality were not measured. One initial Win+L probe ran without confirmed remote focus and locked the client host; it was discarded, the host was restored, and the focused repeat explicitly confirmed remote locked/client unlocked. An Alt+Space probe was sent but is not counted as a passing application receipt.

### Does not work or only partly works

| Feature | Result | Ownership / evidence |
| --- | --- | --- |
| Direct Plasma backend after scale-only changes | **Broken until Restart session** | At 1920 x 1080, scale 100% center reaches target 4; after 200%, it reaches 8; restarting reaches 4 again. KRDP direct-backend logical-size mapping remains stale. Default portal passes |
| Direct Plasma virtual pointer | **Broken** | Virtual origin 1920,0 receives no center click; physical control receives target 0. KRDP's direct mapping omits the output origin. Resizing/rendering working does not make this mode fully usable |
| Startup / first desktop image | **Intermittent** | One valid configured-account NLA session authenticated and opened graphics/display channels but received no image, then failed with recovery disabled. Next connection worked. Capture/startup integration remains unresolved; this run does not isolate the precise KRDP/PipeWire/FNRDP cause or prove automatic recovery for that occurrence |
| Text clipboard without client workaround | **Still needs fallback** | Guarded FNRDP Qt/Wayland native-publication fallback activated **54 times** in the shared stress session. It is a client-side publication problem; retain the fallback |
| Independent RDP monitors | **Unsupported** | Live maximum is one; KRDP's display-control handler accepts one monitor. A physical plus virtual host output is not two independently streamed RDP monitors |
| Image clipboard | **Unsupported in server source** | Release implementation handles CF_UNICODETEXT only. A client 160 x 96 image did not appear as server image pixels. Reverse image publication by the disposable server Qt probe was inconclusive, so no successful native reverse-image test is claimed |
| File/folder clipboard and drag/drop | **Unsupported** | No file-streaming capability; drop returned false while connection remained usable. File announcement exposed no files through the server probe; that probe has the native-publication limitation noted above |
| Shared-folder/drive redirection | **Unavailable with this KRDP build** | Disposable Unicode/nested/4 MiB folder selected and session restarted, including a clipboard-disabled control. No remote Shared drive/mount appeared. Client rdpdr announcement is not server acceptance; source initializes clipboard, display-control and graphics, with no rdpdr device handler. Remote file/hash/create/rename/delete checks could not begin |
| Remote sound playback | **Not implemented** | Release explicitly disables AudioPlayback; no successful remote audio playback claimed |
| AVC444 / AVC444v2 | **Disabled** | Explicitly disabled in release source. This does not mean all graphics/video codecs are unavailable |
| Legacy RDP security | **Rejected** | PAM requires TLS, configured account requires NLA. Client Legacy compatibility cannot override a server rejection |
| Extended NLA | **Not offered by this build** | Explicitly disabled in final KRDP. FNRDP correctly uses TLS for PAM or ordinary NLA for configured accounts |

Source checks: [security/audio/codecs](https://github.com/KDE/krdp/blob/v6.8.0/src/RdpConnection.cpp), [direct input mapping](https://github.com/KDE/krdp/blob/v6.8.0/src/PlasmaScreencastV1Session.cpp), [clipboard](https://github.com/KDE/krdp/blob/v6.8.0/src/Clipboard.cpp), [single-monitor display control](https://github.com/KDE/krdp/blob/v6.8.0/src/DisplayControl.cpp). These explain implementation limits; source inspection is distinguished from an end-to-end device operation.

**Still unverified:** real printer/smart-card/microphone operations, USB/serial, RemoteApp, gateway, concurrent successful clients, headless/login-screen sessions, hardware-rendered virtual applications/other graphics drivers, adaptive-quality behavior under controlled loss/latency/bandwidth, native clipboard clear-state, Flatpak and physical input feel. There is no server device-redirection implementation in the examined source, but no real-device success/failure is fabricated. Windows was not rerun for this server-only update; FNRDP was unchanged and its prior Windows 10 regression baseline remains separate.

### Negotiation, photos and final state

| Client offer | PAM/system user | Configured RDP account |
| --- | --- | --- |
| Extended NLA + NLA + TLS (0x0b) | TLS (1) | NLA (2) |
| NLA + TLS (0x03) | TLS (1) | NLA (2) |
| TLS only (0x01) | TLS (1) | Failure 5: NLA required |
| Legacy (0x00) | Failure 1: TLS required | Failure 5: NLA required |
| No negotiation extension | Failure 1: TLS required | Failure 5: NLA required |

Both selected-protocol responses had flags **0x0b**. These are per-offer measurements, not one complete server advertisement. The FNRDP order remains Extended NLA > NLA > TLS > Legacy; KRDP now chooses an appropriate available route immediately. Scripted timing tests accepted the known test certificate; final normal FNRDP required explicit certificate approval. Its 11.208-second authentication measurement includes that human-style prompt wait and is excluded from speed comparisons.

![Measured final negotiation](docs/images/krdp-6.8.0/negotiation.png)

![Working final connection](docs/images/krdp-6.8.0/working.png)

![Actual authentication and bandwidth information](docs/images/krdp-6.8.0/authentication-tls.png)

More evidence: [configured-account NLA](docs/images/krdp-6.8.0/authentication-nla.png), [portal 200% scale](docs/images/krdp-6.8.0/portal-scale-200.png), [direct scale failure](docs/images/krdp-6.8.0/direct-scale-200.png), [direct virtual image](docs/images/krdp-6.8.0/virtual-direct-800.png), [later direct frame](docs/images/krdp-6.8.0/virtual-direct-later.png), [portal frame 119](docs/images/krdp-6.8.0/virtual-portal-first.png), [portal frame 156](docs/images/krdp-6.8.0/virtual-portal-later.png), [fresh locked capture](docs/images/krdp-6.8.0/fresh-locked.png), [remote Meta](docs/images/krdp-6.8.0/meta.png), [remote Ctrl+Alt+Del](docs/images/krdp-6.8.0/ctrl-alt-del.png) and [remote Ctrl+Shift+Esc](docs/images/krdp-6.8.0/ctrl-shift-escape.png). The blank launcher visible over the virtual animation in two photos is the disposable native clipboard probe, not a nested connection.

[Structured results](tests/baselines/krdp-6.8.0.json) retain measurements and limitations. Test fixtures remain Rust and Qt/QML. Original KRDP config is byte-for-byte preserved, temporary backend/account overrides removed, test fixtures closed, physical output restored to 1920 x 1080 at 100%, and the existing 15-second stop bound retained. **Normal installed FNRDP is left connected through TLS**, with clipboard, shortcut forwarding and recovery enabled. Server evidence: `/home/user/FNRDP-6.8.0-test-2026-10-16`; client evidence: `/home/mai/FNRDP-final-2026-10-13/release-6.8-*`.

## Certificate choices and administrative-session request - FNRDP 2026.10b-1

**Connect anyway** suppresses unverified/changed-certificate prompts while selected; it preserves the normal security negotiation and does not write permanent certificate trust. Normal, non-smoke-test connections passed against KRDP's untrusted certificate over TLS and against an intentionally mismatched saved-certificate fixture for the Windows 10 endpoint over Extended NLA. Restart session retained those routes without a certificate prompt. The existing saved-certificate fixture remained byte-for-byte unchanged, and the KRDP test saved no trusted certificate. On KRDP, **Do not connect** rejected the untrusted certificate without a prompt; **Warn me and let me decide** opened the prompt and honored cancellation.

The administrative-session checkbox is retained: a test against the actual system FreeRDP parser confirms `/admin` toggles `ConsoleSession` and preserves the selected username. Server-side administration-session behavior remains unverified on KRDP; a dedicated server-session test is still needed for an endpoint supporting that mode. This request does not grant account permissions. The Rust suite passed 80 core tests plus the negotiation and packaging integration tests, with one wallet test ignored.

## Shared-folder redirection retest - FNRDP 2026.10b-1

The Local Resources note now describes the folder as **Shared on the remote computer**, without assuming a particular server operating system. Shared-folder/drive redirection remains **unverified on KRDP**, including the matching 6.8 Beta 2 stack. This uses RDP device redirection (`rdpdr`); the confirmed lack of file clipboard/streaming support (`cliprdr`) does not by itself establish whether a redirected drive works.

For the next KRDP release:

1. Select a disposable local folder containing nested directories, Unicode file names and small/large test files. Restart session with an unsaved password; check that no password prompt appears and the working authentication route is retained.
2. Record whether KRDP accepts the redirected drive and exposes **Shared** in the remote desktop/file manager. Capture the channel/device negotiation and a screenshot of the remote location. A client channel announcement alone is insufficient evidence of server support.
3. Read files remotely and copy files in both directions, comparing file sizes and hashes. Check creation, rename and deletion using only the disposable test contents. Record any server permissions or read-only restrictions separately from transport failures.
4. Change or disable the shared folder and restart; verify the new selection takes effect and the previous share is no longer exposed. Repeat with Clipboard disabled to establish that drive access does not depend on clipboard file transfer.

Record the KRDP/FreeRDP versions, portal/direct backend, authentication route, accepted device capabilities, remote path, screenshots and client/server errors. Mark unsupported only after a capability check or an end-to-end failure establishes it; assign a client or server bug only with evidence from the failing step. These are pending tests, not new passing results.

Retest the other resources mentioned by the note independently: print a disposable document through a redirected printer, check access to a test smart card, record a short microphone sample remotely, and play a remote test sound locally. Printer, smart-card and microphone workflows remain unverified; audio playback was unavailable in the examined KRDP builds. For a new release, require an actual device operation and record advertised/accepted channels and server services, rather than treating an enabled client checkbox as proof of support.

## FNRDP fullscreen fitting follow-up - 2026.10-22

The client fullscreen fitting gap is fixed. A single view fits the actual framebuffer while preserving aspect ratio; display-control requests and Windows multimonitor crops are retained. KRDP portal resolution/scaling checks passed without recovery, 40 clipboard transfers passed with the guarded fallback retained, and Windows 10 resizing, fractional client scaling and three monitor views passed. See [test details and photos](docs/FULLSCREEN-FIT-2026-10-14.md). The server comparison below remains the unchanged-build 2026.10-20 baseline.

## Matching Plasma 6.8 Beta 2 stack - tested 2026-10-14

Upgraded the whole `192.168.0.24` VM with a signed full-system package transaction and rebooted it. KRDP, KWin, Plasma Workspace/Desktop, the login manager, KPipeWire and the KDE portal are now **6.7.91-1**. Live KWin information and KRDP/portal process paths were checked after boot. Qt is 6.12.0, Frameworks 6.31.0 and FreeRDP 3.32.2. The comparison matrix used the unchanged **FNRDP 2026.10-20** binary. The subsequent **2026.10-21** connection-information update is documented below.

6.7.91 is [Plasma 6.8 Beta 2](https://kde.org/announcements/plasma/6/6.7.91/). This records the matching packaged beta stack available during installation; it does not certify 6.8 final. See [installation state](docs/KRDP-PLASMA-6.8-VM.md) and [structured results](tests/baselines/krdp-plasma-6.8-beta2.json). The earlier isolated-runtime comparison is preserved below.

| Feature | Current result | Evidence / remaining issue |
| --- | --- | --- |
| Normal shared desktop | **Works** | Visible 1920 x 1080 desktop, keyboard and pointer; final normal FNRDP left connected |
| System-user/PAM login | **Works through TLS fallback** | Extended NLA still selects a route without a matching SAM user. Scripted authentication failed in 138 ms; the next offer selected TLS and connected in 46 ms |
| Configured RDP-only account | **Extended NLA works** | First authentication passed in 50 ms. A narrower offer selects ordinary NLA. Temporary account configuration removed afterward |
| Invalid NLA password | **Rejection works** | Extended NLA 40 ms, ordinary NLA 28 ms, then stop. No TLS or legacy downgrade; the extra NLA attempt remains a client compatibility tradeoff |
| Text clipboard | **100/100 pass** | 50 Unicode transfers each direction plus disabled sharing, rapid changes, newer-local-copy and identical-text controls. Guarded client recovery activated 58 times |
| Common shortcuts | **Tested shortcuts work** | 17 combinations recorded remotely; native Meta, Alt+Tab, Alt+F4, Ctrl+Shift+Esc, Ctrl+Alt+Del and Win+L passed. Synthetic compositor input; physical-device feel remains separate |
| Default portal pointer after physical display changes | **Works in these tests** | Nine baseline targets; targets 0/4/8 after scale-only 200%, combined 1920 x 1080 / 125%, and a decrease to 1024 x 768. Recovery disabled during mutations |
| Direct Plasma pointer after scale-only change | **Fails until restart** | At unchanged 1920 x 1080, 200% scaling sends the visible center click to target 8 instead of 4. **Restart Session** restores target 4 |
| Existing lock/unlock and fresh locked TLS capture | **Pass** | Real lock-screen pixels and successful RDP scancode unlock; no host unlock or automatic image retries for these checks. Bounded tests do not establish that all intermittent startup failures are gone |
| First-image reliability | **Intermittent** | One configured-account session authenticated but received no image. FNRDP's existing 5-second retry restored the desktop while retaining extended NLA |
| Virtual-monitor resolution control | **Geometry now works on both backends** | Explicit 800 x 600 and automatic increase to 1280 x 800 / decrease to 1024 x 768 reached actual KWin outputs without reconnecting. Portal still initially creates 1920 x 1080 when automatic resizing is off, despite the CLI's 1280 x 800 request |
| Portal virtual-monitor input | **Pass** | Three complete RDP pointer gestures reached the correct 0/4/8 targets on the resized virtual output |
| Direct Plasma virtual-monitor input | **Fails** | At virtual origin 1920,0, the virtual grid received no clicks; a physical control grid received the same center click. The direct backend's absolute pointer calculation omits the output origin |
| Continuous software QML rendering on a virtual output | **Fails in this VM control** | Virtual timer reaches 458 but visible marker remains 0. Server-side Spectacle also sees 0; identical physical-output QML shows marker 9. FNRDP's decoded/rendered pixel check passed. Exact Qt/KWin cause and other application/render paths remain unverified |
| Graceful service shutdown | **Intermittent** | Four of six ordinary post-session stops needed the 15-second forced stop; two completed in 29 ms and 93 ms. An additional harness-reset restart also timed out |
| Independent RDP monitors | **Unsupported** | One graphics monitor; display control advertises a maximum of one. A physical output plus a virtual output on the server is not two independent RDP monitors |
| Image/file clipboard, file streaming/drop | **Unsupported** | Unicode-text-only server implementation; 160 x 96 image announcement tested, file drop refused without disconnect |
| Shared-folder/drive redirection | **Unverified** | Retest redirected-drive acceptance, Shared visibility, file operations and session restart using the plan above; separate from clipboard file transfer |
| Audio playback, AVC444/v2, legacy security | **Unavailable** | Disabled in candidate source; legacy negotiation rejected |
| Fitting a smaller shared desktop in fullscreen | **Client gap in 2026.10-20; fixed in 2026.10-22** | Follow-up resolution/scaling and Windows tests are recorded above |

### Negotiation and fallbacks

RDP responds to the client's protocol offer with a selection or rejection. These measurements are **per-offer responses**, not a complete capability list returned by the server.

| Client offer | KRDP system-user/PAM | KRDP configured RDP account | Windows 10 |
| --- | --- | --- | --- |
| Extended NLA + NLA + TLS (`0x0b`) | Extended NLA (`8`), authentication fails | Extended NLA (`8`), authentication passes | Extended NLA (`8`) |
| NLA + TLS (`0x03`) | TLS (`1`) | NLA (`2`) | NLA (`2`) |
| TLS (`0x01`) | TLS (`1`) | Failure `5`: NLA required | Failure `5`: NLA required |
| Legacy (`0x00`) | Failure `1`: TLS required | Failure `5`: NLA required | Failure `5`: NLA required |
| Old client without negotiation extension | Failure `1`: TLS required | Failure `5`: NLA required | Connection reset |

Response flags were `0x0b` for KRDP and `0x1f` for Windows 10. Normal KRDP therefore takes **Extended NLA -> TLS** on this system account: the second offer does not select ordinary NLA. Configured-account authentication takes the highest route successfully. Invalid passwords stop after the NLA attempts. Legacy remains available as a client compatibility route for an appropriate server, but these servers reject it.

Authentication timing runs used scripted initial certificate acceptance. The final normal app required explicit approval; its prompt wait is excluded from the timing comparison. The Windows 10 negotiation probe was repeated; its earlier functional tests remain below. XP and other Windows releases have not been live-tested here.

![Measured security negotiation and fallbacks](docs/images/krdp-plasma-6.8/negotiation.png)

### Negotiated authentication in connection information

FNRDP **2026.10-21** adds an Authentication row using FreeRDP's selected security protocol from the successful live session. It shows the route used after fallback, rather than the user's certificate policy or the server's first selection. Names follow the [RDP negotiation response values](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpbcgr/b2975bdc-6d56-49ee-9c57-f2ff3a0b6817): Legacy RDP security, TLS, NLA (CredSSP), Extended NLA (CredSSP), RDSTLS or RDS-AAD authentication. This does not identify the server's internal PAM implementation or NTLM/Kerberos choice.

Live verification on the upgraded VM: the system account selected Extended NLA, failed authentication, then connected through TLS; the dialog showed **TLS**. The temporary configured RDP account connected through Extended NLA and showed **Extended NLA (CredSSP)**. Content fitted at 205 x 268 and 252 x 268 pixels respectively, with fixed minimum/maximum dimensions and no minimize/maximize controls. The Rust suite passed 77 tests, with one wallet test skipped; the lifecycle test verifies replacement, connecting, stop and expired-session information. Ordinary NLA and Legacy labels were not exercised against live servers in this UI check.

![Actual negotiated TLS after fallback](docs/images/krdp-plasma-6.8/authentication-tls.png)

![Actual negotiated Extended NLA with the configured RDP account](docs/images/krdp-plasma-6.8/authentication-nla.png)

The temporary account override was removed. The final installed 2026.10-21 app is connected normally through TLS to the original system account. Escape closes connection information and restores remote focus and shortcut forwarding. These UI checks are separate from the unchanged-build comparison matrix above. See [authentication UI verification](tests/baselines/authentication-info-2026-10-14.json) and the [final installed client photo](docs/images/krdp-plasma-6.8/working-authentication.png).

### Ownership and photos

The intermittent reverse-text problem still requires **FNRDP's Qt/Wayland native publication recovery**. Successful UTF-16 delivery and 100 passing native clipboard comparisons support keeping the guarded fallback; a server upgrade does not remove this client-side failure.

The direct Plasma input findings match [KRDP's cached logical-size initialization and absolute-coordinate calculation](https://github.com/KDE/krdp/blob/v6.7.91/src/PlasmaScreencastV1Session.cpp). The scale failure recovered after recreating the session. The virtual-output origin omission requires a server-side fix; changing FNRDP's normal coordinates would break the passing portal path.

The rendering control separates received video from actual server rendering: both RDP and the server screenshot contain the same stale virtual pixels, while the physical control updates. This implicates the server's Qt/KWin virtual rendering path on this VM. It does not isolate the precise cause or establish behavior for every application and graphics driver. Four regular shutdown stalls and the first-image retry also remain real reliability gaps.

![Normal installed FNRDP left connected](docs/images/krdp-plasma-6.8/working.png)

![Physical and virtual rendering controls - physical marker 9, virtual marker 0](docs/images/krdp-plasma-6.8/server-video-pair.png)

Additional photos: [17 remote combinations](docs/images/krdp-plasma-6.8/keyboard.png), [portal 200% scale](docs/images/krdp-plasma-6.8/scale-200.png), [direct-backend scale failure](docs/images/krdp-plasma-6.8/direct-scale-200.png), [after Restart Session](docs/images/krdp-plasma-6.8/direct-scale-recovered.png), [resized direct virtual output](docs/images/krdp-plasma-6.8/virtual-plasma.png), and [fresh locked capture](docs/images/krdp-plasma-6.8/fresh-locked.png). Pointer receipts are recorded in the JSON; a frozen virtual grid's visual click counter is not used to infer input failure by itself.

Reproduction fixtures: [virtual target grid](tests/live/VirtualPointerSink.qml) and [animated physical/virtual control](tests/live/VirtualVideoSink.qml). They use Qt/QML; application logic and native helpers remain Rust. No application implementation or C++ build was changed for this comparison.

The final server uses its original system-user/PAM configuration, default portal and shared desktop. Temporary account, backend, virtual-output and autologin settings are removed. Physical display: 1920 x 1080, origin 0,0, scale 100%. Normal FNRDP is connected with clipboard, shortcut forwarding and recovery enabled.

Still unverified: 6.8 final, headless/login-screen operation, concurrent successful clients, microphone/device/drive/printer/smartcard/USB/serial/RemoteApp/gateway workflows, hardware-rendered virtual applications, controlled network-performance comparisons, physical input feel, the finished Flatpak and Windows releases beyond the existing Windows 10 tests.

## Earlier isolated comparison - KRDP 6.7.91, tested 2026-10-14

Earlier on this date, the [Arch KRDP candidate](https://archlinux.org/packages/kde-unstable/x86_64/krdp/), 6.7.91-1 (Plasma 6.8 Beta 2), was tested on `192.168.0.24` before the full-stack upgrade above. FNRDP stayed at 2026.10-20 with FreeRDP 3.32.2. That runtime used KRDP/KPipeWire 6.7.91, Qt 6.12.0 and FreeRDP 3.32.1, while KWin and the portal were still 6.7.5. The statements in this section describe that earlier installation.

The signed packages run from an isolated installation, with a persistent user-service override and matching KDE desktop metadata. The system package database still reports KRDP 6.7.5; the running server reports 6.7.91. This avoids changing the rest of the desktop during the comparison. See [installation and rollback](docs/KRDP-CANDIDATE-VM.md) and [machine-readable results](tests/baselines/krdp-6.7.91.json).

| Feature | Previous 6.7.5 baseline | 6.7.91 result on this VM |
| --- | --- | --- |
| System-user/PAM security | False extended-NLA selection, then TLS | Still needs fallback: extended NLA has no matching SAM user; TLS succeeds. Scripted attempts measured 82 ms + 32 ms |
| Configured RDP-only account | Not separately live-tested | Extended NLA succeeds on the first attempt in 48 ms; a narrower offer selects ordinary NLA |
| Invalid NLA password | Not separately recorded | Rejected after extended NLA and one ordinary-NLA attempt. No TLS or legacy attempt. The extra NLA attempt is a client compatibility tradeoff |
| Unicode text clipboard | Passes with guarded client recovery | 100/100 alternating transfers passed, plus sharing toggles, rapid changes, newer-local-copy and identical-text controls. Client recovery still activated 53 times across the shared test run |
| Image/file clipboard and file drop | Unsupported | Still text-only with no file streaming. Image announcement tested; file drop rejected without disconnect |
| Keyboard shortcuts | Tested common shortcuts pass | 17 common combinations recorded remotely; Meta, Alt+Tab, Alt+F4, Ctrl+Shift+Esc, Ctrl+Alt+Del and Win+L pass through native client-compositor input |
| Pointer after physical resolution changes | Needed a fresh session | Correct visible targets after a resolution decrease to 1024 x 768 and a combined increase to 1920 x 1080 / 125%, with automatic client recovery disabled |
| Pointer after scale-only changes | Unreported scale change could break mapping | Default portal/libei path passes 200% scale-only input at unchanged RDP dimensions. The direct Plasma backend's physical scale handling was not separately tested |
| Startup and input while locked | Intermittent missing image or unresponsive unlock input | Existing lock/unlock and a fresh TLS capture while locked passed; unlocked using RDP scancodes, without a host unlock or automatic image retries. This bounded check does not prove the intermittent issue is eliminated |
| Display-control channel | Absent | Present, with a maximum of one monitor |
| Virtual monitor | Fixed virtual monitor available | Both backends create one. Live resizing did not pass: a 1024 x 768 request left the portal monitor at 1920 x 1080 and the Plasma monitor at 1280 x 800. Retest matching 6.8 KWin/portal before assigning ownership |
| Independent RDP monitors | One graphics monitor | Still one graphics monitor and one display-control monitor, regardless of the host's additional virtual output |
| Service stop/restart | One stop stalled beyond 90 seconds | Two stops stalled and needed systemd's configured 15-second forced stop. Later cycles completed in 0.201 and 0.058 seconds |
| Sound playback, AVC444 and legacy security | Unavailable/disabled | Still disabled in this candidate's source; legacy offers are rejected |
| Fullscreen fitting of a smaller shared desktop | Fits the whole framebuffer without display control | New FNRDP layout gap: advertised display control makes fullscreen retain the requested host viewport, leaving unused area around a smaller shared framebuffer. This is separate from accurate pointer input |

The valid pointer checks use the centers of the targets actually rendered on screen. Initial 1280 x 800 probe coordinates assumed the framebuffer filled the client window; inspecting the screenshot showed a native-size viewport instead. Those assumptions were discarded rather than reported as a server input failure.

The final server uses its original shared-access mode and system-user/PAM login. The temporary RDP-only account configuration is removed; the physical display is restored to 1920 x 1080 at 100%. Normal FNRDP is left connected with explicit certificate approval, without smoke-test autoacceptance.

Photos: [working desktop](docs/images/krdp-6.7.91/working.png), [remote common shortcuts](docs/images/krdp-6.7.91/keyboard.png), [200% scale input](docs/images/krdp-6.7.91/scale-200.png), [virtual-monitor resize result](docs/images/krdp-6.7.91/virtual-resize.png), and [measured negotiation report](docs/images/krdp-6.7.91/negotiation.png). The negotiation image is a Qt-rendered report from measured packets and trace logs, not a capture of a server settings page.

At this earlier stage, the complete matching desktop stack was still unverified. That comparison is now recorded above. Final KRDP 6.8, headless/login-screen operation, concurrent successful clients, microphone/device/drive/printer/smartcard/RemoteApp/gateway workflows, controlled network-performance comparisons, physical-device feel, the finished Flatpak and other Windows versions remain separate tests. The historical Windows 10 results remain below.

## Historical 6.7.5 baseline

Recorded 2026-10-13. Server: KRDP 6.7.5-1, FreeRDP 3.32.1, KDE Wayland. Client: FNRDP 2026.10-4, Qt 6.12.0, FreeRDP 3.32.2. Windows comparison machine: Windows 10. This is a baseline for testing KRDP 6.8, not a certification of every server or Windows version.

## Monitor support - correction

KRDP supports choosing a host screen and, with the Plasma screencast backend, capturing the whole workspace. Several physical screens can therefore appear inside one wide remote desktop. It also has a single virtual-monitor option. These capabilities are different from exposing independent remote monitors matching the client's monitor layout. [6.7.5 screencast implementation](https://github.com/KDE/krdp/blob/v6.7.5/src/PlasmaScreencastV1Session.cpp), [session selection](https://github.com/KDE/krdp/blob/v6.7.5/server/SessionController.cpp).

KRDP 6.7.5's graphics reset explicitly sends `monitorCount = 1`, with one rectangle covering its stream. Our live connection had one 1280 x 800 desktop and no display-control channel. The earlier three-output client checks tested fitting this shared desktop and local hotplug; they did not prove three independent KRDP monitors. The portal backend also selects one returned stream. [Graphics reset](https://github.com/KDE/krdp/blob/v6.7.5/src/VideoStream.cpp#L678), [portal stream selection](https://github.com/KDE/krdp/blob/v6.7.5/src/PortalSession.cpp).

## Unsupported or unavailable in this baseline

| Feature | KRDP 6.7.5 status and evidence | KRDP 6.8 retest |
| --- | --- | --- |
| Independent RDP monitors | Unsupported: one RDP graphics monitor, even when sharing a larger workspace | Test two and three client outputs, including portrait and mixed scale; verify remote monitor rectangles |
| Client-driven display layout and resolution | Unavailable in the tested session: no display-control channel; resizing FNRDP fits the existing desktop | Test physical sharing separately from virtual-monitor mode; resize, add and remove outputs |
| Image clipboard in either direction | Unsupported: server clipboard exposes Unicode text, not PNG/DIB pixels | Copy an image both ways and compare actual pixels |
| File clipboard, directories and clipboard file streaming | Unsupported: server disables streaming, huge-file support and clipboard locking | Copy files and folders both ways; verify contents and large-file progress |
| File drag and drop through clipboard | Unavailable because clipboard file streaming is absent; FNRDP refuses the drop without disconnecting | Check accepted drop plus destination contents |
| PNG-as-file compatibility fallback | Unavailable because server file streaming is absent | Enable only following a rejected image announcement, then verify received PNG |
| Remote sound playback | Not implemented in source: audio playback is disabled | Play server audio and verify sound on the client |
| AVC444 / AVC444v2 graphics | Disabled in source; H.264 AVC420 and progressive graphics are separate supported paths | Inspect negotiated codec and compare text/image fidelity |
| Clients without RDP Graphics Pipeline support | Rejected by the server capability check | Test an appropriate legacy client; do not infer compatibility from TLS alone |
| Legacy RDP security | Rejected by the tested server with TLS-required failure | Confirm rejection remains intentional; no reason to weaken KRDP for old clients |
| Working extended NLA with the tested system account | Negotiation selects extended NLA but authentication fails; TLS/PAM works | Verify successful NLA authentication, invalid-password rejection and no unnecessary downgrade |

Clipboard limits come from the [6.7.5 clipboard implementation](https://github.com/KDE/krdp/blob/v6.7.5/src/Clipboard.cpp). Audio, codecs and graphics capability requirements come from [connection setup](https://github.com/KDE/krdp/blob/v6.7.5/src/RdpConnection.cpp). Protocol results and live capabilities are preserved in [the machine-readable baseline](tests/baselines/krdp-6.7.5.json).

## Bugs and reliability gaps

| Issue | Ownership / current result | 6.8 acceptance test |
| --- | --- | --- |
| Intermittent KRDP-to-FNRDP text | Reproduced on the client: KRDP returned a successful UTF-16 response; FNRDP decoded the complete text, but Qt/Wayland sometimes failed to replace the native clipboard. Restored old text was then announced back to KRDP. Fixed in Rust/QML with native-publication recovery and echo suppression. | Alternating multiline Unicode copies, focus changes, repeated identical copies, rapid updates and clipboard disable/enable |
| Clipboard origin marker lost by the clipboard manager | FNRDP's MIME-only guard was insufficient. Rust now suppresses exact text-only echoes of the latest remote delivery. Images, files and different local text retain their normal behavior. | Confirm no repeating announcements and that genuinely different local copies still win |
| Initial clipboard handshake / upstream echo handling | KDE lists clipboard readiness and echo-guard changes for the 6.8 development cycle. These are upstream fixes to retest; they do not establish that our observed client publication failure is a KRDP payload bug. | Copy before connecting and immediately after connecting, including an initially empty client clipboard |
| KRDP service stop stalled | One earlier stop exceeded 90 seconds and required reset; not a declaration that stop always fails | Repeated connect/disconnect and graceful service stop/start with bounded completion |
| New connection while the KDE desktop is locked | Observed with FNRDP 2026.10-10: TLS and clipboard connected, but no desktop image arrived. KRDP logged `Tried to make uncreated stream active`. Unlocking the desktop and making a fresh connection restored the image with the unchanged client binary, pointing to KRDP capture startup. This is one observed failure, not a claim that every locked connection fails. | Connect while locked, reconnect after unlocking, and lock/unlock an existing session; verify actual desktop pixels rather than only connection status |
| Lock-screen image arrives but unlock input does not respond | One FNRDP 2026.10-20 check on 2026-10-14 displayed the live lock-screen clock, but forwarded Return, pointer input and a Unicode space did not reveal unlock controls. An authenticated same-user host unlock restored the desktop in the existing RDP connection; the forwarded Meta key then opened the remote launcher. Earlier RDP unlocking passed, so this is an intermittent observation with ownership still unresolved. | Repeat fresh connections while locked and lock/unlock transitions; verify that remote input can actually unlock, separately from receipt of lock-screen pixels |
| Pointer coordinates after changing the server's display resolution | Reproduced: after 1920 x 1080 changed to 1280 x 800, clicking the center target incremented the bottom-right target. FNRDP's reported image dimensions were correct. KRDP's Plasma backend stores logical size when the stream is created and scales pointer input using that value, while the video size changes. FNRDP 2026.10-12 recovers automatically when the server has no display-control channel. | Test resolution increases, decreases, aspect-ratio and scale changes with automatic reconnection disabled to expose the upstream result; separately verify client fallback and no fallback when display control is supported |
| Pointer coordinates after a scale-only change | Reproduced at 125% and 200% with unchanged 1920 x 1200 RDP dimensions and no new size/recovery event. The cached logical input size becomes stale. FNRDP 2026.10-13 provides an explicit Recover session action using active credentials. Automatic detection of an unreported scale change remains unavailable. | Change only scaling in both directions; require a usable pointer without client recovery, or a reliable scale-change notification |

FNRDP tries Qt publication first. A one-shot check after 150 ms requires Qt to still report the previous or empty text and Klipper's latest text history to remain unchanged. Only those combined failure signals trigger Klipper's existing D-Bus setter. A new different local copy cancels recovery; images and files cancel it too. Missing Klipper, expired checks, disabled sharing and disconnects do not trigger recovery. No recurring clipboard polling or unconditional fallback is used. A matching old-text rollback is suppressed only during the bounded publication window; there is no platform signal that distinguishes it from manually recopying the identical old text during that short window. Klipper's setter also updates KDE's primary selection.

Empty text and clearing remain unverified: Klipper's setter ignores an empty string, and its getter returns the latest history item rather than a native clear-state probe. The fallback excludes empty payloads, and the live runner reports this case as skipped. These test API limitations must not be reported as a KRDP failure. [Klipper D-Bus implementation](https://github.com/KDE/plasma-workspace/blob/v6.7.5/klipper/klipper.cpp#L156).

## Missing desktop image recovery - FNRDP 2026.10-12

FNRDP now keeps startup in the connecting state until it receives an actual GDI paint update. An empty paint cycle or an allocated resize buffer does not establish readiness. The existing progress dialog shows that it is waiting for the remote desktop image. After five seconds without an image, automatic reconnection allows at most two fresh connection attempts. Each attempt reuses the in-memory startup password and the current security arguments. Missing graphics never lowers security. The retry secret is erased when an image arrives or startup ends. Cancel stops recovery; disabling automatic reconnection prevents these retries. A static desktop after its first image does not trigger this watchdog.

Clipboard deliveries that arrive before the first image are held until the connected status reaches Qt, so the stricter startup check does not discard an initial clipboard update. If all image attempts fail, FNRDP reports that the server connected without providing a desktop image instead of leaving an apparently connected black window.

Validation: 76 Rust tests passed, one system-wallet test was ignored. Real unlocked KRDP startup and two locked-startup attempts displayed desktop/lock-screen pixels; the original locked-startup failure did not recur consistently. Windows 10 displayed a live desktop with extended NLA. Two runs of a temporary test build withheld received images for seven seconds while retaining real KRDP transport, authentication and channels. Both recovered automatically, one on the first retry and one on the second, with TLS retained and no password prompt. This is controlled client-side fault injection, not evidence that KRDP's capture bug is fixed. Pausing PipeWire instead made KRDP explicitly end the connection and therefore did not test the missing-image timeout.

KRDP still needs reliable capture creation and recovery after unlocking. FNRDP cannot create a missing server capture stream or identify a genuinely black server-provided image as an error. Retest new connections while locked, delayed first images, explicit server termination, and lock/unlock transitions against 6.8.

## Resolution-change input fallback - FNRDP 2026.10-12

Normal display-control sessions keep their live resize path. For an established server without that channel, a changed desktop size requests a fresh session using FreeRDP's existing in-memory credentials and the current security arguments. This refreshes KRDP's stale logical input dimensions. The temporary retry copy is erased after the first image, stale queued input is dropped, and the missing-image attempts remain bounded. Disabling automatic reconnection disables this fallback. No additional password storage, dependency, C++ implementation or server modification is introduced.

The source evidence is the [logical size set on stream creation and pointer scaling](https://github.com/KDE/krdp/blob/v6.7.5/src/PlasmaScreencastV1Session.cpp#L177), alongside [video-size updates wired separately](https://github.com/KDE/krdp/blob/v6.7.5/server/SessionController.cpp#L40). This establishes a server-side mapping problem rather than a failure to receive the new client image size.

The installed 2026.10-12 Windows 10 comparison connected once using extended NLA and resized its live desktop to 1024 x 768 through display control. No resolution-recovery reconnect occurred.

Live fallback tests changed KRDP from 1280 x 800 to 1920 x 1080, then 1024 x 768, then back to 1280 x 800. The top-left, center and bottom-right targets received the intended clicks after automatic recovery on every transition. A fresh nine-target grid then received exactly one click per target. One transition also needed the missing-first-image retry before becoming usable, providing a real combined recovery test. Twenty installed clipboard transfers passed in both directions, including sharing toggles, rapid changes, identical text and newer-local-copy cancellation. Empty/clear clipboard behavior remains unverified.

## Scale-only recovery and progress text - FNRDP 2026.10-13

Changing the host's scale can leave RDP image dimensions unchanged. Live tests held the physical mode at 1920 x 1200 while changing between 125% and 200%. FNRDP received neither a desktop-size update nor a scale notification, so the automatic resolution fallback had no trigger. The center click landed on a different target. This is separate from resizing the RDP image itself. KRDP's [stream wrapper stores the screen's logical size at creation](https://github.com/KDE/krdp/blob/v6.7.5/src/screencasting.cpp#L109), and its input mapper continues to use that cached size.

The connection bar's session menu includes Restart Session (named Recover session in 2026.10-13 and renamed in 2026.10-14). It creates a fresh session using the current credentials and negotiated security arguments, without a manual disconnect or another password prompt. The existing progress dialog says Waiting for the remote desktop. Explicit recovery works even when automatic reconnection is disabled; requests are rejected when idle, duplicated or no longer attached to a live session. Failed recovery cannot re-enter initial security fallback. The temporary credential copy is erased on completion.

Live scale recovery retained TLS, completed with no credential prompt, and restored the intended top-left, center and bottom-right clicks. Rust checks passed: 77 tests, zero failures, one system-wallet test ignored. This is a manual fallback for missing server metadata; it must not be reported as automatic detection or an upstream scale fix. No periodic reconnect, image-content guess, SSH monitor or server modification is used.

FNRDP 2026.10-14 changes the visible action to Restart Session. The installed menu wording was checked on the VM, and invoking it returned to a connected 1920 x 1200 KRDP desktop. The recovery implementation is unchanged.

## Security negotiation actually observed

RDP negotiation returns one selected protocol or a failure, not a complete server support list. The client offers a mask and probes narrower masks when needed. FNRDP's order is extended NLA (8), NLA (2), TLS (1), then legacy RDP (0), with bounded initial attempts and no artificial delay. Certificate refusal and TLS/ordinary-NLA authentication rejection stop retries. An extended-NLA logon failure can cause one narrower NLA offer for compatibility; the 6.7.91 invalid-password test confirms two NLA attempts, followed by rejection without a TLS downgrade.

| Offer | KRDP 6.7.5 | Windows 10 VM |
| --- | --- | --- |
| Extended NLA + NLA + TLS (`0x0b`) | Selects extended NLA, flags `0x0b`; authentication fails with `SEC_E_NO_CREDENTIALS` / missing SAM credentials | Selects extended NLA, flags `0x1f`; authentication succeeds |
| NLA + TLS (`0x03`) | Selects TLS, flags `0x0b` | Selects NLA, flags `0x1f` |
| TLS (`0x01`) | Selects TLS; successful system-user login | Failure 5: NLA required |
| Legacy (`0x00`) | Failure 1: TLS required | Failure 5: NLA required |
| No negotiation extension | Failure 1: TLS required | Connection reset |

The KRDP connection consequently takes two attempts: failed extended NLA, followed by TLS selected from the remaining NLA/TLS offer. It does not separately try ordinary NLA when KRDP selects TLS. Earlier installed measurements were 53 ms + 45 ms. There is no evidence here that KRDP accepted ordinary NLA. The mismatch is in the KRDP/FreeRDP server negotiation and authentication configuration, separate from the client clipboard defect.

## Works and still unverified

### Keyboard shortcut forwarding

FNRDP now enables Forward shortcuts by default beside Clipboard. Rust requests the standard Wayland shortcut inhibitor for the focused Qt surface; QML also accepts shortcut-override events so FNRDP's own shortcuts do not consume remote keys. The toggle applies without reconnecting and capture releases for local dialogs, focus loss and disconnect. These checks used a temporary Rust uinput keyboard through the actual KDE compositor, rather than injecting events directly into the RDP client.

| Shortcut / behavior | KRDP 6.7.5 | Windows 10 |
| --- | --- | --- |
| Meta / Windows key | Remote Kickoff opens | Remote Start opens |
| Alt+Tab | Remote windows switch; host FNRDP stays focused | Remote windows switch; host FNRDP stays focused |
| Alt+F4 | Closes the disposable remote editor; client stays connected | Closes test Notepad and Task Manager; client stays connected |
| Ctrl+Shift+Esc | Opens remote Mission Center | Opens remote Task Manager |
| Ctrl+Alt+Del | Opens remote KDE logout/power chooser; canceled after capture | Opens remote Windows security screen; canceled after capture |
| Win+L | Locks the remote KDE session; host remains unlocked | Not tested in this pass |
| Ctrl+A/C/V/X/Z/Y/S/F/W/Q, Ctrl+Tab, Ctrl+Shift+Tab, Shift+Tab, Alt+Enter | The installed build's remote QML editor recorded every combination; Ctrl+A/C returned the disposable editor text | Not individually tested in this pass |
| Ctrl+Alt+Enter/Home/End | Forwarded instead of invoking FNRDP controls | Not individually tested in this pass |
| Forward shortcuts off | Meta opens the host launcher; switching back on restores remote capture immediately | Not individually tested in this pass |

Native fullscreen and windowed KRDP capture both passed. The installed 2026.10-4 build also passed 20 alternating Unicode clipboard transfers and the sharing, rapid-change, newer-local-copy and identical-text controls. Ctrl+Alt+Del does not require translating it to Ctrl+Alt+End when capture is enabled. The compositor may reserve an emergency escape and may deactivate the inhibitor; a literal guarantee of every shortcut on every host cannot be made. X11, physical keyboard feel, additional compositor implementations and the finished Flatpak remain separate tests. The product uses the Wayland socket, without a privileged helper or host input-device access. See [Flatpak preparation](docs/FLATPAK.md) and [keyboard baseline](tests/baselines/keyboard-2026-10-13.json).

Working in live KRDP tests: TLS connection, visible shared desktop, keyboard input/unlocking, forward Unicode text, clipboard sharing toggle, and fitting the complete fixed desktop in resized/fullscreen client windows. Reverse text now passes the alternating-copy retest with the guarded client fallback. Physical input-device feel is separate from synthetic input tests.

Microphone input, drive redirection, printers, smartcards, serial/USB devices, RemoteApp, gateway routing, login-screen/headless operation, concurrent clients, long-running reconnect recovery and hardware encoder combinations have not been comprehensively tested here. Source inspection shows no device-redirection setup in the examined connection path, but these must remain **unverified** until a specific capability probe or end-to-end test establishes the result. Audio playback is explicitly disabled and is therefore listed separately as unsupported.

## Testing 6.8 and replacement criteria

KDE's [6.8 beta changelog](https://kde.org/announcements/changelogs/plasma/6/6.7.5-6.7.90/) lists clipboard handshake/echo fixes, NLA fixes, dynamic virtual-monitor resizing, input changes and session lifecycle fixes. Both the earlier mixed-stack experiment and the matching 6.8 Beta 2 stack are now recorded above. Virtual resizing reaches the requested dimensions on the matching stack; input, actual rendering and shutdown must still be assessed separately. Workspace sharing and virtual resizing do not establish independent multimonitor support.

Record the exact KRDP/FreeRDP/Qt versions, backend mode, negotiated protocol, channel capabilities and real screenshots. Rerun the matrix above and store a new baseline beside the existing JSON. Require reliable bidirectional text, correct security selection, a visible controllable desktop, bounded disconnect/reconnect behavior, and the monitor behavior Fluff Linux needs. If 6.8 still fails those requirements, compare a replacement against this same matrix rather than judging it only by whether it connects.

## Current works / does not work checklist

- **Works in the matching beta tests:** shared desktop over TLS/PAM, configured-account extended NLA authentication, invalid-password rejection without TLS downgrade, 100/100 text clipboard transfers with client recovery, tested common shortcuts, default-portal physical pointer changes, bounded lock/unlock checks, virtual resize dimensions on both backends and portal virtual pointer receipts.
- **Does not reliably work:** first-image startup and graceful service shutdown. Direct Plasma scale changes require Restart Session; direct virtual input reaches the wrong output. Software QML updates freeze on the virtual output in the server-side rendering control. The FNRDP fullscreen fitting gap was fixed and retested in 2026.10-22.
- **Unsupported/unavailable:** independent RDP monitors, image/file clipboard and streaming/drop, audio playback, AVC444/v2 and legacy security on KRDP. System-user/PAM extended NLA still fails and needs the working TLS route.
- **Unverified:** shared-folder/drive redirection (see the explicit retest plan above), final 6.8, other Windows releases, finished Flatpak, physical input feel, headless/login-screen and concurrent clients, device/gateway workflows and other virtual application/rendering paths. Keep these distinct from confirmed failures.

## FNRDP Host replacement testing - 2026-10-17

The separate [FNRDP Host report](fnrdp-host.md) now records Windows 10 and FNRDP client tests against the new host on running Plasma/KWin 6.7.5 and 6.8.0. It includes native file drops, rich clipboard formats, live resizing, one fullscreen client view per output, monitor-removal window recovery and photos. A fully logged-out connection still cannot start a desktop, and independent user sessions remain unfinished. These are FNRDP Host results; they do not change the KRDP-specific baseline above.
