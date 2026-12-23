# Replaying AG32 validation campaigns

Each `.tar.xz` stores the generated outputs and raw captures from one
campaign. Its matching `.sha256` lists original paths relative to that
campaign and the digest of each published file. Build paths and archive ownership have
been normalized. The indexes describe these sanitized copies. Physical board
IDs in test logs and examples use consistent synthetic values.

Run replay scripts from the checkout. Set `WEIRDO_REPLAY_TOOLS` to the
directory containing the original external tools and projects if they are
outside the default sibling `.tools` directory.

The device tables, experiment descriptions, scripts and directly linked
evidence remain readable in the checkout.

[duplicates.tsv](duplicates.tsv) maps identical historical inputs to one
readable original. Each tab-separated row lists the replay path, the original
path (both relative to the validation directory), and the SHA-256 of the bytes.
These are regular files with mode 0644. References always point directly to
a checked-in file. When updating a shared original, preserve its previous
bytes for every campaign that still needs them.

From the repository root, verify the archives and shared inputs with Python 3.

```sh
python3 scripts/ag32-evidence.py
```

Before running a historical verifier or using an archived project lock,
restore the files in a fresh directory. For example, to replay the three-clock
measurements without rebuilding or contacting hardware, run

```sh
python3 scripts/ag32-evidence.py --restore target/ag32-replay
cd target/ag32-replay/docs/internal/development/validation/ag32-three-clocks-2026-12-19
python3 verify.py
```

Restore copies the Git index, including staged changes, then checks the
archive entries, modes and SHA-256 values before writing each file. Choose
a new destination for each replay. It restores all campaigns together
because verifiers use sibling results, firmware, compiler fixtures and
device data. Historical hardware scripts still require their original
equipment and setup. The restore command runs no campaign scripts.

The [cleanup record](../ag32-cleanup-2026-12-20.md) covers original file
comparisons and the verifiers run on the restored tree.

The [compiler fixtures](../../../../../crates/weird-agrv2k/tests/fixtures/validation/README.md)
are independent of this workflow. For new campaigns, keep inputs and
directly linked results loose. Use relative paths and regular files with
mode 0644 for archived outputs. Verify the restored files and rerun the
campaign checks before removing any originals.
