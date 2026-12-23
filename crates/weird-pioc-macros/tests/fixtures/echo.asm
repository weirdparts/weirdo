; Mailbox echo: reply to each command byte with command + 1.
INCLUDE  PIOC_INC.ASM
INCLUDE  echo_inc.asm
WAIT:     WAITB  WB_DATA_MW_SR_1
          MOV    SFR_CTRL_WR, A
          ADDL   STEP
          MOVA   SFR_CTRL_RD
          JMP    WAIT
