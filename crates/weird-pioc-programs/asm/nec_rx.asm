; NEC infrared receiver on IO0, for a demodulating receiver module whose
; output is low during marks (TSOP382xx and similar); IO0's pull-up is on.
;
; For each frame, SFR_DATA_REG0..3 receive the four bytes as sent and
; SFR_CTRL_RD answers 0; a repeat code answers 1. Both raise SB_INT_REQ,
; which the program drops once the host has read SFR_CTRL_RD. Read the
; bytes before the next frame ends (at least 40 ms). SFR_DATA_REG4 counts
; answers overwritten before the host read them. Malformed bursts are ignored.
CLOCK_MHZ       EQU   48
TICKS           EQU   SFR_DATA_REG22
VALUE           EQU   SFR_DATA_REG23
BITS            EQU   SFR_DATA_REG25
BYTES           EQU   SFR_DATA_REG26
BUFFER          EQU   SFR_DATA_REG27                ; four bytes: REG27..REG30 hold the frame
DLY_US          EQU   SFR_DATA_REG20
DLY_IN          EQU   SFR_DATA_REG21
; Durations are counted in TICK units of about 40 us.
TICK_US         EQU   39

                BC    SFR_PORT_DIR, SB_PORT_DIR0
                BS    SFR_PORT_DIR, SB_PORT_PU0     ; the host turns it on after 10 us
IDLE:           BTSS  SFR_SYS_CFG, SB_DATA_SW_MR
                BC    SFR_SYS_CFG, SB_INT_REQ
                BTSC  SFR_PORT_IO, SB_PORT_IN0
                JMP   IDLE
                CALL  LOW_TIME                      ; leader mark, 9 ms = 225
                MOVA  VALUE
                CMPL  254
                JC    IDLE
                MOV   VALUE, A
                CMPL  180 - 1
                JNC   IDLE
                CALL  HIGH_TIME                     ; 4.5 ms = 112, 2.25 ms = 56
                MOVA  VALUE
                CMPL  140
                JC    IDLE
                MOV   VALUE, A
                CMPL  90 - 1
                JC    DATA
                MOV   VALUE, A
                CMPL  75
                JC    IDLE
                MOV   VALUE, A
                CMPL  40 - 1
                JNC   IDLE
                CALL  BIT_MARK                      ; repeat: final mark
                JNC   IDLE
                MOVL  1
                JMP   ANSWER

DATA:           MOVIA BUFFER
                MOVL  4
                MOVA  BYTES
D_BYTE:         MOVL  8
                MOVA  BITS
D_BIT:          CALL  BIT_MARK
                JNC   IDLE
                CALL  HIGH_TIME                     ; 0: 562 us = 14, 1: 1688 us = 42
                MOVA  VALUE
                CMPL  60
                JC    IDLE
                MOV   VALUE, A
                CMPL  6 - 1
                JNC   IDLE
                MOV   VALUE, A
                CMPL  27                            ; C = space longer than 1.1 ms
                RCR   SFR_INDIR_PORT2               ; LSB first
                DECSZ BITS
                JMP   D_BIT
                INC   SFR_INDIR_ADDR2
                DECSZ BYTES
                JMP   D_BYTE
                CALL  BIT_MARK                      ; final mark
                JNC   IDLE
                MOV   BUFFER, A
                MOVA  SFR_DATA_REG0
                MOV   SFR_DATA_REG28, A
                MOVA  SFR_DATA_REG1
                MOV   SFR_DATA_REG29, A
                MOVA  SFR_DATA_REG2
                MOV   SFR_DATA_REG30, A
                MOVA  SFR_DATA_REG3
                CLRA
ANSWER:         BTSC  SFR_SYS_CFG, SB_DATA_SW_MR
                INC   SFR_DATA_REG4                 ; previous answer unread
                MOVA  SFR_CTRL_RD
                BS    SFR_SYS_CFG, SB_INT_REQ
                JMP   IDLE

; C set if the mark now starting lasts 240..1200 us.
BIT_MARK:       CALL  LOW_TIME
                MOVA  VALUE
                CMPL  30
                JC    BM_BAD
                MOV   VALUE, A
                CMPL  6 - 1
                RET
BM_BAD:         BC    SFR_STATUS_REG, SB_FLAG_C
                RET

; A = ticks until IO0 goes high (255: timeout).
LOW_TIME:       CLR   TICKS
LT_LOOP:        BTSC  SFR_PORT_IO, SB_PORT_IN0
                JMP   T_DONE
                CALL  TICK
                JNZ   LT_LOOP
                JMP   T_DONE
; A = ticks until IO0 goes low (255: timeout).
HIGH_TIME:      CLR   TICKS
HT_LOOP:        BTSS  SFR_PORT_IO, SB_PORT_IN0
                JMP   T_DONE
                CALL  TICK
                JNZ   HT_LOOP
T_DONE:         MOV   TICKS, A
                RET
; Wait one tick; Z set once TICKS reaches 255.
TICK:           MOVL  TICK_US
                CALL  DELAY_US
                INC   TICKS
                MOV   TICKS, A
                XORL  255
                RET

                INCLUDE delay.asm
