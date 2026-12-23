# weird-gt911

weird-gt911 is a `no_std`, allocation-free GT911 report reader over
`embedded-hal` 1.0 I²C. It does not depend on a HAL, graphics library or
executor.

The caller configures reset and address selection. Call `initialize` with the
I²C bus, 7-bit address and expected dimensions. It checks the stored geometry,
enters normal mode, verifies the product ID and clears stale status. It does
not rewrite the panel configuration. `InitError` distinguishes bus failures,
dimension mismatches and unexpected product IDs.

Pass the same bus, address and dimensions to `poll`. It returns `None` when no
new report is ready, and `Some(Contacts)` for a complete report with zero
through five contacts. Zero contacts means all fingers released. Iterate the
report to read tracking IDs and coordinates.

Reports use a fixed 40-byte read buffer and a compact 20-byte contact set. An
error either carries the underlying I²C error or reports invalid controller
data.
The reader rejects duplicate IDs, counts above five, IDs above 15 and points
outside the configured bounds or its 12-bit coordinate representation.

The reader acknowledges a successful data read before validating its contents.
It does not acknowledge a failed data read or an invalid count. An ack failure
returns an error and never publishes a partial frame. The caller owns recovery.
The crate does not cover area/pressure, keys, gestures or controller
configuration writes.

See the [Q343 interactive demo](../../docs/internal/development/interactive-demo.md) for an
application that draws a marker for each contact.
