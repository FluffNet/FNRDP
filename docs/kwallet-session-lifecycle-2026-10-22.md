# KWallet session lifecycle - 2026-10-22

## Problem and implementation

FNRDP authenticated through its account PAM service but ended that transaction without giving KDE's wallet PAM module a corresponding authenticated session handoff. A desktop created later through PID 1's PAM session had no password token. On mai, the wallet remained locked after a successful RDP login.

The privileged account check remains `fnrdp-host` with the system authentication/account policy. Only after it succeeds, a bounded private credential handoff starts a helper as the same desktop user. A separate wallet-only PAM service invokes the system `pam_kwallet5` module. This service grants no account access and creates no logind desktop session. The helper confirms the actual wallet is unlocked. Passwords travel through anonymous local sockets/pipes, never command arguments, environment variables, logs or files, and FNRDP erases its copies. An authenticated caller that never prepares a desktop loses its pending password after 20 seconds.

The user service preserves KDE's daemonized wallet process when initialization exits. Already-open wallets are left running. Missing wallet integration, a different wallet password, GPG protection or passwordless authentication does not weaken account authentication or remove the wallet's normal protection.

PLM reuses a running desktop without calling `pam_open_session` again. An optional Rust PAM module captures the login token during the auth stage and schedules reopening after the required physical-takeover account hook. This background work checks account policy, a running FNRDP host, the retained desktop and actual physical ownership. It never delays or rejects PLM, and it ignores SSH, user-bus proxies and accounts without the FNRDP runtime marker. New physical desktops retain KDE's ordinary PAM behavior.

Explicit FNRDP disconnect closes application wallet handles and locks the actual Secret Service collections on that account's user bus. Current KDE's compatibility `closeAllWallets` method alone does not lock those collections. A dropped connection retains the unlocked wallet only for the existing 120-second ARC window, as requested. A successful resume cancels expiry; expiry locks the wallet unless the account has returned to its physical desktop. No plaintext password is retained for reconnect. Wallet transitions are serialized per account.

An actual socket-drop test also exposed ARC arriving before the previous connection marked its ticket detached. The broker now waits at most three seconds only for a matching, valid proof to become detached, without holding the ticket/wallet locks. Invalid proofs, account-policy changes, expired grants and replacement desktops still fail.

## Verification

All interactive tests used mai on the dev VM, with the test VM as the RDP client. Shy-pc and Acer were not used for interactive tests.

- Reproduced the original locked-wallet state after successful RDP authentication.
- Powered the dev VM off and started it again. No graphical user desktop existed before the RDP login. The correct password created the desktop and unlocked its existing encrypted wallet.
- Dolphin opened ShyDrive with saved credentials; an independent KIO listing succeeded, returning 47 lines. No wallet contents or NAS listings are included in this report.
- A wrong RDP password was rejected without creating a desktop or starting a wallet helper.
- Fresh reconnect to an already-unlocked wallet preserved the wallet daemon PID.
- Explicit Disconnect from the installed FNRDP client locked the actual wallet, verified through its Secret Service `Locked` property.
- Incorrect physical PLM password left the wallet locked and the greeter active. Correct physical PLM password returned to the retained desktop and reopened the wallet.
- Destroyed the live client's TCP/UDP sockets. Automatic ARC resumed successfully without a password prompt; wallet PID and unlocked state were preserved.
- Killed the client abruptly. Wallet remained unlocked at the early sample and was locked after its two-minute expiry.
- Full Rust tests: 247 unit tests and five integration tests passed; 23 environment-specific tests ignored. Strict all-target Clippy passed. The standalone Rust PAM module built through CMake with warnings denied, and the live wallet fixture compiled with warnings denied.

Generic clients that close their window without sending the standard user-requested disconnect are treated as interrupted connections and use the bounded ARC grace period. The installed FNRDP client's Disconnect action was tested to send the explicit-close indication.

## References

- [KDE kwallet-pam](https://github.com/KDE/kwallet-pam/tree/Plasma/6.8)
- [KDE wallet daemon and compatibility service](https://github.com/KDE/kwallet/tree/v6.31.0/src/runtime)
- [PLM PAM backend](https://github.com/KDE/plasma-login-manager/blob/master/src/helper/backend/PamBackend.cpp)

## Deployment

The dev VM has the tested host, wallet-only PAM configuration and optional Rust PAM bridge installed. The other hosts are pending this update. The unrelated CUPS backend was left unchanged. No sign-in page design was changed.
