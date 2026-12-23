; WS2812 / SK6812 ("NeoPixel") output on IO0, using the PIOC's PWM bit codec:
; each bit is a period starting high, 25 % high for 0 and 75 % for 1.
;
; The host stores the bytes (GRB order for each LED) in the PIOC SRAM after
; this program, two per word with the low byte first, then writes
;   SFR_DATA_REG0/1  byte count, little-endian, nonzero
;   SFR_DATA_REG2    codec bit period in clocks: 56 is 1.167 us at 48 MHz
;   SFR_DATA_REG3    first data word address, bits 10..8
;   SFR_DATA_REG4    first data word address, bits 7..0
;   SFR_DATA_REG5    low time after the frame, in 64 us units (0: none)
; and command 1 to SFR_CTRL_WR. SFR_CTRL_RD answers 0 once the frame and
; the low time are done, 1 for an unknown command, 2 for a zero count; each
; answer raises SB_INT_REQ until the host reads it.
CLOCK_MHZ       EQU   48
COUNT_L         EQU   SFR_DATA_REG0
COUNT_H         EQU   SFR_DATA_REG1
PERIOD          EQU   SFR_DATA_REG2
ADDR_H          EQU   SFR_DATA_REG3
ADDR_L          EQU   SFR_DATA_REG4
LATCH           EQU   SFR_DATA_REG5
NEXT            EQU   SFR_DATA_REG27
HIGH_BYTE       EQU   SFR_DATA_REG28
PHASE           EQU   SFR_DATA_REG29    ; bit 0: next byte is HIGH_BYTE; bit 1: last byte
DLY_US          EQU   SFR_DATA_REG30
DLY_IN          EQU   SFR_DATA_REG31
CMD_SEND        EQU   1

                BC    SFR_PORT_IO, SB_PORT_OUT0
                BS    SFR_PORT_DIR, SB_PORT_DIR0
                MOVL  1 << SB_BIT_TX_EN             ; encode, PWM-duty mode
                MOVA  SFR_BIT_CONFIG
IDLE:           WAITB WB_DATA_MW_SR_1
                MOV   SFR_CTRL_WR, A
                XORL  CMD_SEND
                JZ    SEND
                MOVL  1
                JMP   REPLY
SEND:           MOV   COUNT_L, A
                IOR   COUNT_H, A
                MOVL  2
                JZ    REPLY
                CLR   PHASE
                CALL  FETCH
                MOV   NEXT, A
                MOVA  SFR_DATA_EXCH
                ANDL  0x80
                IOR   PERIOD, A
                MOVA  SFR_BIT_CYCLE                 ; start with bit 7 queued
; Each rising edge on IO0 starts a period; queue the bit for the next one.
BYTE:           WAITB WB_PORT_I0_RISE
                BP2F  BO_BIT_TX_O0, 6
                CALL  COUNT_DOWN
                WAITB WB_PORT_I0_RISE
                BP2F  BO_BIT_TX_O0, 5
                BTSS  PHASE, 1
                CALL  FETCH
                WAITB WB_PORT_I0_RISE
                BP2F  BO_BIT_TX_O0, 4
                WAITB WB_PORT_I0_RISE
                BP2F  BO_BIT_TX_O0, 3
                WAITB WB_PORT_I0_RISE
                BP2F  BO_BIT_TX_O0, 2
                WAITB WB_PORT_I0_RISE
                BP2F  BO_BIT_TX_O0, 1
                WAITB WB_PORT_I0_RISE
                BP2F  BO_BIT_TX_O0, 0
                WAITB WB_PORT_I0_RISE
                BTSC  PHASE, 1
                JMP   LAST
                MOV   NEXT, A
                MOVA  SFR_DATA_EXCH
                BP2F  BO_BIT_TX_O0, 7
                JMP   BYTE
; Bit 0 of the last byte is running: stop after its high time.
LAST:           BC    SFR_BIT_CYCLE, SB_BIT_TX_O0   ; also clears the edge records
                WAITB WB_PORT_I0_FALL
                CLR   SFR_BIT_CYCLE
                MOV   LATCH, F
                JZ    DONE
LATCH_LOOP:     MOVL  64
                CALL  DELAY_US
                DECSZ LATCH
                JMP   LATCH_LOOP
DONE:           CLRA
REPLY:          MOVA  SFR_CTRL_RD
                BS    SFR_SYS_CFG, SB_INT_REQ
                WAITB WB_DATA_SW_MR_0
                BC    SFR_SYS_CFG, SB_INT_REQ
                JMP   IDLE

; COUNT_L/H -= 1; set PHASE bit 1 at zero.
COUNT_DOWN:     DEC   COUNT_L
                INC   COUNT_L, A
                BTSC  SFR_STATUS_REG, SB_FLAG_Z
                DEC   COUNT_H
                MOV   COUNT_L, A
                IOR   COUNT_H, A
                BTSC  SFR_STATUS_REG, SB_FLAG_Z
                BS    PHASE, 1
                RET

; NEXT = the next data byte, reading a word every second byte.
FETCH:          BTSC  PHASE, 0
                JMP   FETCH_HIGH
                MOV   ADDR_L, A
                MOVA  SFR_INDIR_ADDR
                MOV   ADDR_H, A
                RDCODE
                MOVA  NEXT
                MOV   SFR_INDIR_ADDR, A
                MOVA  HIGH_BYTE
                INC   ADDR_L
                BTSC  SFR_STATUS_REG, SB_FLAG_Z
                INC   ADDR_H
                BS    PHASE, 0
                RET
FETCH_HIGH:     MOV   HIGH_BYTE, A
                MOVA  NEXT
                BC    PHASE, 0
                RET

                INCLUDE delay.asm
