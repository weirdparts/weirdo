; NEC infrared transmitter on IO0. Marks are a 38 kHz, 50 % carrier from
; timer 0; spaces and idle are low (LED off). Drive the IR LED through a
; transistor.
;
; SFR_DATA_REG0..3 hold the four frame bytes in send order (address,
; inverted or high address, command, inverted command). Command 1 sends a
; frame, 2 a repeat code. SFR_CTRL_RD answers 0 after the final mark, 1 for
; an unknown command, raising SB_INT_REQ.
CLOCK_MHZ       EQU   48
; Timer mode, clock / 8, output toggles every 79 counts: 37.97 kHz at 48 MHz.
CARRIER_INIT    EQU   256 - 79
CARRIER_ON      EQU   0b00110100
UNITS           EQU   SFR_DATA_REG23
SHIFT           EQU   SFR_DATA_REG24
BITS            EQU   SFR_DATA_REG25
BYTES           EQU   SFR_DATA_REG26
DLY_US          EQU   SFR_DATA_REG30
DLY_IN          EQU   SFR_DATA_REG31

                BC    SFR_PORT_IO, SB_PORT_OUT0
                BS    SFR_PORT_DIR, SB_PORT_DIR0
                MOVL  CARRIER_INIT
                MOVA  SFR_TMR0_INIT
IDLE:           WAITB WB_DATA_MW_SR_1
                MOV   SFR_CTRL_WR, A
                CMPZ  1, FRAME
                CMPZ  2, REPEAT
                MOVL  1
                JMP   REPLY

FRAME:          MOVL  16                            ; 9 ms leader
                CALL  MARK
                MOVL  8                             ; 4.5 ms
                CALL  SPACE
                MOVIA SFR_DATA_REG0
                MOVL  4
                MOVA  BYTES
F_BYTE:         MOV   SFR_INDIR_PORT2, A
                MOVA  SHIFT
                MOVL  8
                MOVA  BITS
F_BIT:          MOVL  1
                CALL  MARK
                RCR   SHIFT                         ; LSB first
                MOVL  1
                BTSC  SFR_STATUS_REG, SB_FLAG_C
                MOVL  3
                CALL  SPACE
                DECSZ BITS
                JMP   F_BIT
                DECSZ BYTES
                JMP   F_BYTE
                JMP   FINAL
REPEAT:         MOVL  16
                CALL  MARK
                MOVL  4                             ; 2.25 ms
                CALL  SPACE
FINAL:          MOVL  1
                CALL  MARK
                CLRA
REPLY:          MOVA  SFR_CTRL_RD
                BS    SFR_SYS_CFG, SB_INT_REQ
                WAITB WB_DATA_SW_MR_0
                BC    SFR_SYS_CFG, SB_INT_REQ
                JMP   IDLE

; Carrier for A units of 562 us.
MARK:           MOVA  UNITS
                MOVL  CARRIER_INIT
                MOVA  SFR_TMR0_COUNT
                MOVL  CARRIER_ON
                MOVA  SFR_TIMER_CTRL
                CALL  WAIT_UNITS
                CLR   SFR_TIMER_CTRL
                RET
; Silence for A units of 562 us.
SPACE:          MOVA  UNITS
WAIT_UNITS:     MOVL  250
                CALL  DELAY_US
                MOVL  250
                CALL  DELAY_US
                MOVL  62
                CALL  DELAY_US
                DECSZ UNITS
                JMP   WAIT_UNITS
                RET

                INCLUDE delay.asm
