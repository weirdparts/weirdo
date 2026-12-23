; DELAY_US: wait A microseconds (A = 0 waits 256). With the MOVL that loads
; A and the CALL, the delay is 48 * A + 5 clocks at 48 MHz. Preserves C and
; Z. The including program defines CLOCK_MHZ (a multiple of 3, at least 9),
; DLY_US and DLY_IN.
US_LOOPS        EQU   (CLOCK_MHZ - 6) / 3

DELAY_US:       MOVA  DLY_US
DU_OUTER:       MOVL  US_LOOPS
                MOVA  DLY_IN
DU_INNER:       DECSZ DLY_IN
                JMP   DU_INNER
                NOP
                NOP
                DECSZ DLY_US
                JMP   DU_OUTER
                RET
