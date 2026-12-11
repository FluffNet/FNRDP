# FNRDP translations

FNRDP follows the desktop's language selection. The inventory in `languages.tsv`
contains 96 language/script choices; `regions.tsv` maps 172 regional choices.
Swiss German spelling and Brazilian Portuguese wording have additional catalogs.
Chinese, Serbian and Punjabi script choices remain distinct.

The flat UTF-8 JSON catalogs are authored directly with Codex. Product names,
protocol identifiers, addresses and account data retain their meaning.
Technical values remain English in every language: ms, KB/s, fps, Hz, bit,
codec/encoder names and protocol names. Human labels and explanations remain
translated. RTL layouts isolate number/unit pairs and dimensions so their data
keeps left-to-right order. Password fields also remain left-to-right, with the
reveal control on the right.
The application, host sign-in window, Remote Desktop settings module, launchers,
authorization prompt and connection-file type labels use the same catalogs.

Rust selects the locale and looks up messages. The Qt adapter installs the
translator and the corresponding layout direction before creating the UI.
The installed catalogs are under `/usr/share/fnrdp/translations`. A binary in the
source tree's `build` directory can also find the adjacent source catalogs.
`FNRDP_TRANSLATION_DIR` selects a separate catalog directory for development.

When adding an interface message, append its English text to
`source-strings.json`, translate it in every catalog, and run:

```sh
python3 scripts/update-localized-metadata.py
python3 scripts/check-translations.py
```

The checks cover message coverage, placeholders, diagnostic line breaks,
script selection, typography and all generated system metadata. Python is only
used for these development checks; the installed application uses no Python.
The catalog check is also registered with CTest when Python is available.

For reproducible rendering and text-bound checks on a Linux Qt installation:

```sh
LANGUAGE=he FNRDP_TRANSLATION_DIR="$PWD/translations/catalogs" \
  QT_QPA_PLATFORM=offscreen QT_QUICK_BACKEND=software \
  ./build/fnrdp --capture-ui /tmp/fnrdp-he --check-localization
```

Use a disposable `XDG_CONFIG_HOME` for tests. `--check-long-path` additionally
checks an unbroken folder path. `QT_FONT_DPI=144` exercises larger text.
