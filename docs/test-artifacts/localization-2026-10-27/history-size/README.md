# Original-size history remove icons - 2026-10-27

The red remove icon now uses the original Breeze X path and square ends, with
the internal spacing restored to match the original rendered footprint. Button
dimensions, row layout and removal behavior are unchanged. Dialog close icons
retain their original styling.

The original themed icon and corrected red icon were rendered using identical
sample data, dimensions and the same embedded-popup fixture. Production source
was restored before the release build and packaging. This is a visual check;
the previous history fixture assertion limitation still applies.

- [Corrected red icons](computer-history.png)
- [Original icon comparison](original-comparison.png)
- [dev-vm verification](dev-vm-install.json)
- [shy-pc verification](shy-pc-install.json)
- [Payload manifest](package-manifest.json) and [package checksum](package.sha256)
