; 1-Wire bus master on IO0, standard speed. IO0 is open drain in software:
; driven low or released; fit a pull-up (4.7 kOhm to 3.3 V).
; The chip sets OUT0 when the released line goes high, so each slot clears it.
;
; Commands (SFR_CTRL_WR) and replies (SFR_CTRL_RD, raising SB_INT_REQ):
;   1  reset and presence      0: presence, 2: no device, 3: bus held low
;   2  write bytes             SFR_DATA_REG0 = count (1..16), data in REG1..
;   3  read bytes              SFR_DATA_REG0 = count (1..16), data to REG1..
;   4  write bit               SFR_DATA_REG0 bit 0
;   5  read bit                result in SFR_DATA_REG0 bit 0
;   6  search triplet          REG0 bit 0 = direction on a discrepancy; result
;                              REG0 bit 0 = id bit, bit 1 = complement, bit 2 =
;                              direction written (nothing written if both set)
;   7  write bytes, then drive IO0 high until the next command (strong
;      pull-up for parasite-powered devices)
; Other commands and bad counts answer 1; success answers 0.
CLOCK_MHZ       EQU   48
ARG             EQU   SFR_DATA_REG0
SHIFT           EQU   SFR_DATA_REG24
BITS            EQU   SFR_DATA_REG25
COUNT           EQU   SFR_DATA_REG26
RESULT          EQU   SFR_DATA_REG27
STRONG          EQU   SFR_DATA_REG28
DLY_US          EQU   SFR_DATA_REG30
DLY_IN          EQU   SFR_DATA_REG31

                BC    SFR_PORT_DIR, SB_PORT_DIR0    ; released
IDLE:           WAITB WB_DATA_MW_SR_1
                BC    SFR_PORT_DIR, SB_PORT_DIR0    ; end a strong pull-up
                CLR   STRONG
                MOV   SFR_CTRL_WR, A
                CMPZ  1, RESET
                CMPZ  2, WRITE
                CMPZ  3, READ
                CMPZ  4, WRITE_BIT
                CMPZ  5, READ_BIT
                CMPZ  6, TRIPLET
                CMPZ  7, WRITE_STRONG
BAD:            MOVL  1
                JMP   REPLY

RESET:          MOVL  3
                BTSS  SFR_PORT_IO, SB_PORT_IN0
                JMP   REPLY                         ; held low
                BC    SFR_PORT_IO, SB_PORT_OUT0
                BS    SFR_PORT_DIR, SB_PORT_DIR0    ; 480 us low
                MOVL  240
                CALL  DELAY_US
                MOVL  240
                CALL  DELAY_US
                BC    SFR_PORT_DIR, SB_PORT_DIR0
                MOVL  70
                CALL  DELAY_US
                CLR   RESULT
                BTSC  SFR_PORT_IO, SB_PORT_IN0      ; a device answers low
                BS    RESULT, 1
                MOVL  205
                CALL  DELAY_US
                MOVL  205
                CALL  DELAY_US
                MOV   RESULT, A
                JMP   REPLY

WRITE_STRONG:   BS    STRONG, 0
WRITE:          CALL  LOAD_COUNT
                JC    BAD
                MOVIA SFR_DATA_REG1
W_BYTE:         MOV   SFR_INDIR_PORT2, A
                MOVA  SHIFT
                MOVL  8
                MOVA  BITS
W_BIT:          RCR   SHIFT                         ; LSB first
                CALL  SLOT_WRITE
                DECSZ BITS
                JMP   W_BIT
                DECSZ COUNT
                JMP   W_BYTE
                BTSS  STRONG, 0
                JMP   OK
                BS    SFR_PORT_IO, SB_PORT_OUT0
                BS    SFR_PORT_DIR, SB_PORT_DIR0    ; drive high
                JMP   OK

READ:           CALL  LOAD_COUNT
                JC    BAD
                MOVIA SFR_DATA_REG1
R_BYTE:         MOVL  8
                MOVA  BITS
R_BIT:          CALL  SLOT_READ
                RCR   SHIFT
                DECSZ BITS
                JMP   R_BIT
                MOV   SHIFT, A
                MOVA  SFR_INDIR_PORT2
                DECSZ COUNT
                JMP   R_BYTE
                JMP   OK

WRITE_BIT:      RCR   ARG, A
                CALL  SLOT_WRITE
                JMP   OK

READ_BIT:       CALL  SLOT_READ
                CLR   ARG
                RCL   ARG
                JMP   OK

TRIPLET:        CLR   RESULT
                CALL  SLOT_READ
                RCL   RESULT                        ; bit 0: id bit
                CALL  SLOT_READ
                BTSC  SFR_STATUS_REG, SB_FLAG_C
                BS    RESULT, 1                     ; bit 1: complement
                MOV   RESULT, A
                CMPZ  3, T_DONE                     ; nobody answered
                CMPZ  0, T_CHOOSE                   ; discrepancy
                RCR   RESULT, A                     ; follow the id bit
                JMP   T_WRITE
T_CHOOSE:       RCR   ARG, A
T_WRITE:        BTSC  SFR_STATUS_REG, SB_FLAG_C
                BS    RESULT, 2
                CALL  SLOT_WRITE
T_DONE:         MOV   RESULT, A
                MOVA  ARG
OK:             CLRA
REPLY:          MOVA  SFR_CTRL_RD
                BS    SFR_SYS_CFG, SB_INT_REQ
                WAITB WB_DATA_SW_MR_0
                BC    SFR_SYS_CFG, SB_INT_REQ
                JMP   IDLE

; COUNT = ARG; C set unless 1 <= ARG <= 16.
LOAD_COUNT:     MOV   ARG, A
                MOVA  COUNT
                BS    SFR_STATUS_REG, SB_FLAG_C
                BTSC  SFR_STATUS_REG, SB_FLAG_Z
                RET
                CMPL  16
                RET

; Write the bit in C: 1 is 6 us low then 64 us released, 0 is 60 us low
; then 10 us released.
SLOT_WRITE:     BC    SFR_PORT_IO, SB_PORT_OUT0
                BS    SFR_PORT_DIR, SB_PORT_DIR0
                BTSS  SFR_STATUS_REG, SB_FLAG_C
                JMP   SLOT_ZERO
                MOVL  6
                CALL  DELAY_US
                BC    SFR_PORT_DIR, SB_PORT_DIR0
                MOVL  64
                JMP   DELAY_US
SLOT_ZERO:      MOVL  60
                CALL  DELAY_US
                BC    SFR_PORT_DIR, SB_PORT_DIR0
                MOVL  10
                JMP   DELAY_US

; Read a bit into C: 3 us low, sample 9 us after release, 55 us recovery.
SLOT_READ:      BC    SFR_PORT_IO, SB_PORT_OUT0
                BS    SFR_PORT_DIR, SB_PORT_DIR0
                MOVL  3
                CALL  DELAY_US
                BC    SFR_PORT_DIR, SB_PORT_DIR0
                MOVL  9
                CALL  DELAY_US
                BCTC  BI_PORT_IN0
                MOVL  55
                JMP   DELAY_US

                INCLUDE delay.asm
