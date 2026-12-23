# AG32 memory streamer timing probe

`streamer.v` implements the `wlm` development probe. It copies words from an
incrementing source address to a fixed destination through the processor AHB
slave port. Configure source and destination while idle, then write the word
count to start. Register 3 reports busy, bus error and the 14-bit completed-word
count. A count of 16384 completes when that counter wraps.

The original combinational address was `source + {done, 2'b00}`. Its 32-bit
addition missed the 100 MHz target. The replacement keeps an address register
and computes the next address in four eight-bit sections with registered carry
bits. The existing read and write phases give those registers time to settle,
including when AHB inserts wait states. Active transfers and completion timing
stay the same. Addresses presented while `HTRANS` is idle can differ.

`reference.v` preserves the original implementation as `streamer_old`. Run the
comparison from this directory with Icarus Verilog:

```sh
iverilog -g2012 -s tb -o /tmp/ag32-streamer-tb reference.v streamer.v tb.v
vvp /tmp/ag32-streamer-tb
```

The test compares transfers, write data and status with random read data,
wait states and errors, plus address and word-counter wrap. It configures only
while idle. Mid-transfer configuration writes are outside this probe's contract.

The Diretta board check sent ten 64-word streams at 100 MHz. Each returned
`00000040`. Logic Pro channels 5 and 6 on IO11 and IO12 captured all 64 output
words in order at 100 MS/s, with the two observed bits repeating 0, 1, 2, 3.
This is an internal hardware probe, not a new public peripheral API.
