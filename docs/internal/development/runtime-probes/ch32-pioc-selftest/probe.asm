; PIOC self-test program for the ch32-pico, IO0 on the unconnected PC7 pad.
; Regenerate src/probe.h with:
;   weirdo pioc asm probe.asm --name PROBE -o src/probe.h
; Commands (SFR_CTRL_WR); every reply raises SB_INT_REQ until read.
;   1/2   drive IO0 high/low; reply 1/2
;   3     release IO0; reply its input level (0/1)
;   4     REG16..31 = ~REG0..15; reply 4
;   5     a timed loop of 771 * REG0 clocks plus a fixed overhead; reply 5
;   6     REG0 * 256 periods of a ~10 kHz square wave on IO0; reply 6
;   7     raise SB_INT_REQ with no reply; the next command lowers it
;   8     timer 0 PWM on IO0: clock / 64, compare 191 (25 % high, 2.93 kHz)
;   9     timer 0 timer mode on IO0: clock / 1024, reload 0x80 (183.1 Hz)
;   10    stop timer 0, IO0 low; reply 10
;   other reply command + 1
; Scratch outside the data registers, which INVERT uses entirely.
COUNT       EQU   SFR_DATA_EXCH
INNER       EQU   SFR_INDIR_ADDR2
SPIN        EQU   SFR_INDIR_ADDR

            BC    SFR_PORT_IO, SB_PORT_OUT0
            BS    SFR_PORT_DIR, SB_PORT_DIR0
MAIN:       WAITB WB_DATA_MW_SR_1
            BC    SFR_SYS_CFG, SB_INT_REQ
            MOV   SFR_CTRL_WR, A
            CMPZ  1, HIGH
            CMPZ  2, LOW
            CMPZ  3, RELEASE
            CMPZ  4, INVERT
            CMPZ  5, TIMED
            CMPZ  6, SQUARE
            CMPZ  7, RAISE
            CMPZ  8, PWM
            CMPZ  9, TIMER
            CMPZ  10, STOP
            ADDL  1
            JMP   REPLY

HIGH:       BS    SFR_PORT_DIR, SB_PORT_DIR0
            BS    SFR_PORT_IO, SB_PORT_OUT0
            MOVL  1
            JMP   REPLY
LOW:        BS    SFR_PORT_DIR, SB_PORT_DIR0
            BC    SFR_PORT_IO, SB_PORT_OUT0
            MOVL  2
            JMP   REPLY
RELEASE:    BC    SFR_PORT_DIR, SB_PORT_DIR0
            NOP
            NOP
            CLRA
            BTSC  SFR_PORT_IO, SB_PORT_IN0
            MOVL  1
            JMP   REPLY

INVERT:     MOVIA SFR_DATA_REG0
            MOVIP SFR_DATA_REG16
            MOVL  16
            MOVA  COUNT
INV_LOOP:   MOV   SFR_INDIR_PORT2, A
            XORL  0xFF
            MOVA  SFR_INDIR_PORT
            INC   SFR_INDIR_ADDR
            DECSZ COUNT
            JMP   INV_LOOP
            MOVL  4
            JMP   REPLY

TIMED:      MOV   SFR_DATA_REG0, A
            MOVA  COUNT
T_OUTER:    CLR   INNER
T_INNER:    DECSZ INNER
            JMP   T_INNER
            DECSZ COUNT
            JMP   T_OUTER
            MOVL  5
            JMP   REPLY

; REG0 * 256 periods of about 2400 clocks high and 2400 low (10 kHz at 48 MHz).
SQUARE:     BS    SFR_PORT_DIR, SB_PORT_DIR0
            MOV   SFR_DATA_REG0, A
            MOVA  COUNT
SQ_OUTER:   CLR   INNER
SQ_PERIOD:  BS    SFR_PORT_IO, SB_PORT_OUT0
            CALL  HALF
            BC    SFR_PORT_IO, SB_PORT_OUT0
            CALL  HALF
            DECSZ INNER
            JMP   SQ_PERIOD
            DECSZ COUNT
            JMP   SQ_OUTER
            MOVL  6
            JMP   REPLY
; 2393 clocks including the CALL: 2 + 2 + 199 * 12 - 1 + 2.
HALF:       MOVL  199
            MOVA  SPIN
HALF_LOOP:  NOP
            NOP
            NOP
            NOP
            NOP
            NOP
            NOP
            NOP
            NOP
            DECSZ SPIN
            JMP   HALF_LOOP
            RET

RAISE:      BS    SFR_SYS_CFG, SB_INT_REQ
            JMP   MAIN

PWM:        MOVL  191
            MOVA  SFR_TMR0_INIT
            MOVL  0b00111010            ; enable, IO0 output, PWM, clock / 64
            MOVA  SFR_TIMER_CTRL
            MOVL  8
            JMP   REPLY
TIMER:      MOVL  0x80
            MOVA  SFR_TMR0_INIT
            MOVA  SFR_TMR0_COUNT
            MOVL  0b00110000            ; enable, IO0 output, timer, clock / 1024
            MOVA  SFR_TIMER_CTRL
            MOVL  9
            JMP   REPLY
STOP:       CLR   SFR_TIMER_CTRL
            BC    SFR_PORT_IO, SB_PORT_OUT0
            MOVL  10

REPLY:      MOVA  SFR_CTRL_RD
            BS    SFR_SYS_CFG, SB_INT_REQ
            WAITB WB_DATA_SW_MR_0
            BC    SFR_SYS_CFG, SB_INT_REQ
            JMP   MAIN
