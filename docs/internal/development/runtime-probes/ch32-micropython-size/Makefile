# CH32X035 MicroPython size measurement. Driven by measure.sh; variant knobs
# come from the command line: OPT, COMPRESS, FROZEN, EXTRA_CFLAGS, EXTRA_LDFLAGS, EXTRA_OBJ.
include $(MICROPY_DIR)/py/mkenv.mk
QSTR_DEFS = qstrdefsport.h
COMPRESS ?= 0
MICROPY_ROM_TEXT_COMPRESSION = $(COMPRESS)
include $(TOP)/py/py.mk
CC = $(TARGET_CC)
CPP = $(CC) -E
AS = $(CC)
LD = $(RUST_LLD) -flavor gnu
SIZE = $(LLVM_BIN)/llvm-size
OPT ?= -Os
CSUPEROPT = $(OPT)
CFLAGS += -I. -I$(TOP) -I$(BUILD) -isystem $(NEWLIB_INCLUDE)
# No -ffreestanding or -fno-builtin: MP_COMPRESSED_ROM_TEXT needs folded strcmp.
CFLAGS += -std=c11 $(OPT) -g1 -DNDEBUG -fno-stack-protector -mcmodel=medany
CFLAGS += -ffunction-sections -fdata-sections -fno-unwind-tables -fno-asynchronous-unwind-tables
CFLAGS += -Wall -Werror $(EXTRA_CFLAGS)
LDFLAGS += --gc-sections -T $(PORT_DIR)/ch32.x -Map=$@.map $(EXTRA_LDFLAGS)
SRC_C = main.c uart_core.c shared/libc/string0.c shared/libc/printf.c \
    shared/readline/readline.c shared/runtime/pyexec.c shared/runtime/stdout_helpers.c
FROZEN ?= 1
ifeq ($(FROZEN),1)
SRC_C += $(BUILD)/_frozen_mpy.c
else
CFLAGS += -DMP_NO_FROZEN
endif
SRC_QSTR += shared/readline/readline.c shared/runtime/pyexec.c
OBJ += $(PY_CORE_O) $(addprefix $(BUILD)/, $(SRC_C:.c=.o))
$(BUILD)/shared/libc/string0.o: CFLAGS += -fno-builtin
all: $(BUILD)/firmware.elf
$(BUILD)/_frozen_mpy.c: $(TOP)/tests/assets/frozentest.mpy $(BUILD)/genhdr/qstrdefs.generated.h
	$(ECHO) "MISC freezing bytecode"
	$(Q)$(PYTHON) $(TOP)/tools/mpy-tool.py -f -q $(BUILD)/genhdr/qstrdefs.preprocessed.h -mlongint-impl=none $< > $@
$(BUILD)/firmware.elf: $(OBJ) $(EXTRA_OBJ)
	$(ECHO) "LINK $@"
	$(Q)$(LD) $(LDFLAGS) -o $@ $^
	$(Q)$(SIZE) $@
include $(TOP)/py/mkrules.mk
