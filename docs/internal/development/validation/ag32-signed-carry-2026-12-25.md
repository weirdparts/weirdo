# Signed operands of different widths, 2026-12-25

`ag32_carry_map.v` maps Yosys' `$alu` to the slice's carry chain. It widened each
operand with `A_SIGNED ? $signed(A) : $unsigned(A)`. A `?:` with an unsigned side is
unsigned as a whole, so the narrower operand of a signed add, subtract or compare got
zeros in place of copies of its sign bit. Only signed operands of different widths, or a
result wider than both, were wrong.

The map now picks one of two assignments in a `generate` block.

## On Diretta

This core reads two signed numbers from the processor and gives back `a - b`. `a` has 12
bits and `b` has 8.

| `a - b` | Before | After |
| --- | ---: | ---: |
| `100 - -1` | -155 | 101 |
| `100 - 1` | 99 | 99 |
| `-5 - -5` | -256 | 0 |

The published `2026.12.25` toolchain, which `weirdo` installed for a new project on
2026-12-26, gives the results of the last column too.

A design with only unsigned arithmetic builds to the same image, byte for byte, with both
maps.

## In the suite

`app/test/built.test.mjs` synthesizes a signed adder and subtractor of 9 and 4 bits with
this map and compares it with the Verilog. It fails with the old map.

Toolchain `2026.12.10-r2` has the old map, and `2026.12.25` has the new one. The browser
packs the map from this repository. In a project that stays with the older toolchain,
`lut_adders = true` avoids the carry chain.
