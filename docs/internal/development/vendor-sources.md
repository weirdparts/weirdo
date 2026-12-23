# JC4827Q343 vendor source search

Both manufacturer Q343 product pages have a Download button without an attached
file. The [model list](https://www.guition.com/model-selection) leaves the Q343
development-download cell empty. Guition's
[public file server](https://pan.jczn1688.com/) lists `JC8048Q350.zip`, but no
Q343 package in any of its public directories. The exact Q343 ZIP lookup returns
file not found. GitHub searches found no matching board source. This does not
establish that a Q343 package is unavailable privately.

Downloaded and SHA-256 checked against the vendor's manifests:

- `reference-downloads/guition/JC8048Q350.zip`: related 800×480 D121BBV board,
  containing MCU, LCD, and peripheral schematics, product PDF, and mechanical
  drawing. It is **not the Q343 schematic**.
- `reference-downloads/guition/JC4827B043N.pdf`: bare 480×272 RGB panel datasheet,
  naming ILI6485. Its use on this board is unverified.

These local downloads are ignored by Git. `sources.json` alongside them records
URLs, sizes, hashes, and lookup results; the Q350 archive is also extracted there.
The exact package remains unavailable from these public sources. Subsequent
read-only flash inspection recovered the panel configuration directly from this
board's factory OS; see the [evidence record](validation/jc4827q343-panel-profile-2026-10-27.md).
