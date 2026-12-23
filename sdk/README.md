# Exported SDK dependencies

The development workspace includes the host FPGA compiler. The SDK embedded
by Weirdo omits it and ships this Cargo-generated lockfile at the root of
the exported workspace. It uses the same pins as the development workspace.
Building Weirdo inside an exported SDK reuses its root lockfile.

After updating workspace dependencies, run `sh scripts/sdk-lock.sh --update`
from the repository root and commit the result with the dependency change.
The check in `scripts/check-ag32.sh` regenerates the lock in a temporary
export and compares it byte for byte. Ordinary CLI builds and project
creation need no extra dependency resolution.
