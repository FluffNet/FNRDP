# Localization validation - 2026-10-27

All 96 language/script choices have 394 translated messages each, plus two
regional catalogs. The application uses directly authored Codex catalogs. No external translation
service was used to author these catalogs. The client, host sign-in UI, host
settings module, launchers, administrator prompt and RDP file-type labels share
the same translations. Account names, network addresses, protocol identifiers,
remote files and applications, and the original license text retain their data.

Locale resolution covers the shared 96 language/script choices and 172 regional
choices. Swiss German and Brazilian Portuguese have separate wording catalogs.
Chinese, Serbian and Punjabi scripts are resolved independently.

The screenshots are renders of the actual Qt application and actual KCM module,
using the offscreen Qt platform and software rendering on dev-vm. They are not
mockups. Client pages were tested in both expanded and compact windows. The KCM
was tested at a width of 520 logical pixels in TLS, NLA and legacy RDP modes;
the fixture never applies a host setting. The NLA password dialog is also
rendered, and a negative context check ensures the translator does not change
unrelated System Settings modules.

Hebrew paragraphs keep their right-to-left direction even when they begin with
TLS or another Latin protocol name. Inputs containing computer names and remote
pixels retain their required orientation. The host settings title is
`שולחן עבודה מרוחק`.

German was additionally tested with `QT_FONT_DPI=144`, including a long unbroken
folder path. Read-only shared-folder fields now wrap rather than shortening the
status or path. Text audits check truncation, text width/height, horizontal
window bounds, translated headings and layout direction.

The all-language matrix and final deployment record are stored alongside this
report. Render output includes six client states and three host-settings states
and the NLA password dialog per catalog. The source-tree binary also finds adjacent catalogs without the
development directory override.

## Other verification

- The complete regular Rust suite passed: 384 unit tests and eight integration
  tests, with 39 environment-dependent tests ignored.
- Locale/script selection, formatted messages, Unicode boundaries, RTL paragraph
  direction and placeholder-like host data have direct Rust regression tests.
- Hebrew, German and Japanese error-dialog Enter, keypad Enter and Escape checks
  passed. Their Quick Settings popup selection, toggle and Escape checks passed.
- Synthetic wheel, pixel-scroll direction, touch dragging and scroll bounds
  passed for Hebrew, German and Japanese. Physical-device feel was not assessed
  by these synthetic checks.
- Strict Clippy initially reported five unchanged `unnecessary_cast` findings in
  `src/host/audio/hardware_mixer.rs`. The all-target run with that one existing
  lint excluded passed with all other warnings denied. That unrelated audio
  implementation was not modified for localization.

## Final deployment

The identical package was installed on dev-vm and shy-pc. Every one of its 129
payload files matches the recorded SHA256 manifest on both machines, with root
ownership throughout. Both host workers, account guards and discovery services
are active; TLS hosting remains enabled. The normal shy-pc client was restarted
successfully as PID 244507. The test VM was skipped at the user's explicit request.

This manually staged archive has no mtree file, so `pacman -Qkk` cannot supply
mtree-based checks. The complete per-file SHA256 comparison and ownership check
provide the recorded installed-file verification instead.

All 98 final catalog renders passed, including 96 language/script choices and two
regional variants. The matrix checks six client states, three host settings modes
and the NLA password dialog for each catalog. All catalog letters have font
coverage on dev-vm. The final CTest run passed both registered checks, including
the full Rust suite. All 988 expected source files matched the build tree; the
stopped rendering investigation's uncommitted changes were excluded.

## Requested screenshots

| Language | Client | Remote Desktop settings |
| --- | --- | --- |
| Hebrew | [Client](screenshots/hebrew-client.png) | [שולחן עבודה מרוחק](screenshots/hebrew-host-settings.png) |
| German | [Client](screenshots/german-client.png) | [Host settings](screenshots/german-host-settings.png) |
| Japanese | [Client](screenshots/japanese-client.png) | [Host settings](screenshots/japanese-host-settings.png) |

Additional captures show [Hebrew connection information from a real RDP session](screenshots/hebrew-live-information.png),
[Hebrew credentials](screenshots/hebrew-credentials.png), and
[German host settings with 150% text scaling](screenshots/german-large-host-settings.png).

## Hebrew dialog follow-up

The popup/password RTL corrections, screenshots and deployment records
are in [the Hebrew dialog follow-up](hebrew-dialogs/README.md).

The latest candidate keeps passwords LTR and technical values in English across
all languages. See [the corrected screenshots and deployment checks](password-ltr/README.md).
