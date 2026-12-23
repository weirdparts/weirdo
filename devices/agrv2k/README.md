# Working on the AGRV2K device database

A routing question usually starts with a wire, a proposed connection or a
failed build. Use the index to find the original observations, then edit the
[device data](../../crates/weird-agrv2k/data/) in place. The compiler, release
packager and old experiments all use those paths. Keep the [MIT notice](../../crates/weird-agrv2k/data/NOTICE)
and the [history of the port](../../docs/internal/development/firmware/ag32-toolchain/README.md).

## Trace a connection

From the repository root, build the CLI once. The research commands use
Python 3.11+ with the standard library's SQLite and TOML modules. Firmware
builds and the packaged compiler have no dependency on the research index.

```sh
cargo build --locked -p weirdo
target/debug/weirdo chipdb inspect X13Y4
target/debug/weirdo chipdb explain X13Y4_RMUX68 --limit 1
target/debug/weirdo chipdb explain X10Y1_OMUX00.X11Y1_RMUX18
target/debug/weirdo chipdb coverage --package q32
```

A wire can have many incoming and outgoing connections. For a stable lookup,
pass both endpoints separated by a dot.
The OMUX example joins usage statistics to a vendor mapping, then follows
`CFG_RMUX3` selections 0 and 7 to byte 91174, masks 2 and 32 in
[pips_full.csv](../../crates/weird-agrv2k/data/chipdb/pips_full.csv).
The original CSVs keep their spelling. The join matches the compiler's
normalization of names such as `RMUX09` and `RMUX9`.

Pass `--root /path/to/weirdo` immediately after `chipdb` to select a different
checkout. No project, board connection or managed engine is required.
`chipdb index` and all lookups create or refresh `target/chipdb/agrv2k.sqlite`
from content hashes. The first import takes longer and needs about 550 MB
plus temporary space. A refresh builds a second file before replacing the
old one. The index is disposable. Keep edits in the source files.

## Find the right table

[device.toml](device.toml) describes the tile grid, bitstream payload, four
package maps, selector tables and a checked Q32 clock profile. The catalog
groups CSVs by purpose and records each exact header. Files are relative to
`crates/weird-agrv2k/data`.

| Topic | Start here |
| --- | --- |
| [Routing](tables/routing.toml) | Resources, candidate connections and control networks |
| [Bitstream](tables/bitstream.toml) | Selector cells, masks and configuration templates |
| [Clocks](tables/clocks.toml) | Sources, gates, alternate entries and negative clock results |
| [Packages](tables/packages.toml) | Bond maps, pad feeds, physical I/O and pin-specific paths |
| [Logic](tables/logic.toml) | Carry, feedback and logic placement |
| [Block RAM](tables/bram.toml) | Ports, site-specific encodings and routes |
| [MCU](tables/mcu.toml) | CPU bus, DMA, GPIO and peripheral paths |
| [Analog](tables/analog.toml) | ADC routes and selectors |
| [Evidence](tables/evidence.toml) | Route observations, vendor hops and silicon witnesses |
| [Negative results](tables/negative.toml) | Exclusions, retired observations and selector repairs |

[evidence.toml](evidence.toml) assigns meanings to the source tables whose
edges can be joined. A new table can be queried in raw form before its
interpretation is known. Never infer silicon success from a filename or
from the number of designs using a connection.

## Investigate gaps

```sh
target/debug/weirdo chipdb conflicts --limit 20
target/debug/weirdo chipdb explain X11Y4_RMUX09.X11Y4_RMUX38
target/debug/weirdo chipdb unverified --limit 20
target/debug/weirdo chipdb uncorroborated --limit 20
```

The example has a ring witness and an unresolved selector. Conduction of a
wire and the ability to encode it reliably are separate facts. Keep both.
The compiler still applies its exclusion lists, placement checks and
design-specific rules.

| Query | Meaning |
| --- | --- |
| `conflicts` | A silicon, vendor or corpus observation overlaps a silicon-dead edge or an unsupported selector. These historical overlaps stay visible. |
| `unverified` | An explicit vendor mapping or route lacks a silicon witness and has neither of those two exclusions. Other restrictions can apply. |
| `uncorroborated` | A row labelled observed has no matching usage, silicon, vendor or corpus row in the indexed sources. Check the raw tables before concluding there is no evidence. |
| `coverage` | Package-specific mapped pin counts and available qualification details, followed by fabric-wide record counts. |

An observation records its source and scope. A silicon witness can come
from one image, package and operating condition. A raw bit assignment is
one part of a codeword. Neither establishes package-wide support or timing.
A vendor-bitgen absence is conditional in the emitter, so the index exposes
`vendor_absent` separately. See the [qualification backlog](../../docs/AGMAG32-todo.md).

## Query SQLite directly

```sh
sqlite3 -readonly target/chipdb/agrv2k.sqlite
```

```sql
SELECT topic, name, path, rows FROM sources WHERE topic = 'clocks';

SELECT src, dst, kind, path, line
FROM observations JOIN sources ON sources.name = observations.source_table
WHERE src = 'X11Y4_RMUX9' AND dst = 'X11Y4_RMUX38';

SELECT src, dst FROM routing_edges
WHERE vendor_observed AND NOT silicon_witness AND NOT silicon_dead
  AND NOT unsupported AND src GLOB 'X13Y4_*'
ORDER BY src, dst LIMIT 20;
```

Every catalogued CSV has a `raw_<file_stem>` table with text fields and
`_line`, the starting physical line of the record. Use `ORDER BY _line` for
source order. Blank lines and leading comment blocks are skipped. Two
templates have an unnamed final field, exposed as `_trailing`. Each row must match
the width of its header. Leave unused selector fields empty on direct hops.
`documents` stores the JSON texts. The compiler continues to read its
existing binary tables directly.

The [initial validation record](../../docs/internal/development/validation/ag32-chipdb-2026-12-20.md)
shows how to distinguish a changed synthesis input from a routing regression.

## Add a discovery

1. Preserve the input files, board and package, operating conditions,
   tool versions, seed, image digest and observed result under
   [internal validation](../../docs/internal/development/validation/).
   Keep failures and competing explanations. Link to the record from the
   relevant evidence or qualification file.
2. Update the smallest applicable CSV or JSON. For a new CSV, add its
   relative path under the matching header in `tables/`. For a new kind of
   observation, document the source and add a rule in `evidence.toml`.
   Avoid reordering unrelated rows. Some readers depend on insertion order.
3. Run `target/debug/weirdo chipdb validate`. This forces a fresh import,
   checks catalog coverage, row structure, grid coordinates, pin maps,
   selector uniqueness, Q32 hop cells, clock assignments, joined wire
   references and the clock profile. Reinstating a retired or dead silicon
   observation requires reconciling the old exclusion first.
4. The review section tracks exact sets of conflicting and uncorroborated
   edge keys. To investigate changes, save the relevant command's output
   with a sufficiently large `--limit` before and after editing, then diff
   it. A review failure leaves the new index available for inspection.
   Update the reported SHA-256 only after accounting for each changed edge
   and recording why it changed. A removed conflict merits review too.
5. Run `sh scripts/check-ag32.sh` and `sh scripts/check-agrv2k.sh` from the
   repository root. The first checks the research CLI and host workflows.
   The second replays recorded synthesis through the compiler and compares
   image hashes. For a release, run the [archive checks](../../scripts/check-ag32-fabric-archive.py)
   with the bundled synthesizer. Verify intentional image changes on the
   appropriate board before updating reference hashes.
