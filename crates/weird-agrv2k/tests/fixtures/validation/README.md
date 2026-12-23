# AG32 clock and RAM fixtures

The 29 files here are byte-for-byte copies of the same relative paths under
`docs/internal/development/validation/` at Weirdo commit `7203b9a`. The
campaign names identify the source experiments. They cover the five clock
buffers, dual and gated clocks, split RAM clock routing and the pin-clock
probe inputs. Keep these baselines independent of the evidence archives.

When replacing a baseline, record the campaign, explain the change and
compare both the raw bytes and the decoded routing in the compiler tests.
