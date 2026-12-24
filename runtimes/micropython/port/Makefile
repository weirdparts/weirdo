# Upstream sources and compiler paths are supplied by the parent check script.
include $(MICROPY_DIR)/py/mkenv.mk
QSTR_DEFS = qstrdefsport.h
MICROPY_ROM_TEXT_COMPRESSION = 1
MPY_CROSS_FLAGS = -msmall-int-bits=31
MPY_TOOL_FLAGS = -mlongint-impl=mpz
include $(TOP)/py/py.mk
ifeq ($(DIRETTA),1)
CSUPEROPT = -Oz
else
MICROPY_VFS_LFS2 = 1
CSUPEROPT = -Os
endif
include $(TOP)/extmod/extmod.mk

CC = $(LLVM_BIN)/clang
AS = $(CC)
SIZE = $(LLVM_BIN)/llvm-size
TARGET_FLAGS ?= --target=riscv32-unknown-none-elf -march=rv32imac -mabi=ilp32 -mcmodel=medany
CFLAGS += $(TARGET_FLAGS)
ifeq ($(DIRETTA),1)
CFLAGS += -msave-restore
endif
ifneq ($(BOARD_HEADER),)
CFLAGS += -include $(BOARD_HEADER)
endif
# Upstream compressed error text relies on folding constant strcmp calls.
CFLAGS += -std=c11 -Os -g1 -DNDEBUG -fno-stack-protector
ifeq ($(WEIRD_STARTUP_TRACE),1)
CFLAGS += -DWEIRD_STARTUP_TRACE
endif
CFLAGS += -ffunction-sections -fdata-sections -fno-unwind-tables -fno-asynchronous-unwind-tables
CFLAGS += -Wall -Werror -I. -I$(TOP) -I$(BUILD) -I$(FFI_INCLUDE) -isystem $(NEWLIB_INCLUDE)
AFLAGS = -c $(TARGET_FLAGS)
SRC_C = main.c shared/libc/string0.c \
    shared/readline/readline.c shared/runtime/pyexec.c \
    shared/runtime/stdout_helpers.c shared/runtime/gchelper_native.c \
    shared/runtime/interrupt_char.c shared/timeutils/timeutils.c
SRC_S = shared/runtime/gchelper_rv32i.s
SRC_QSTR += main.c extmod/modtime.c shared/readline/readline.c shared/runtime/pyexec.c
OBJ = $(PY_O) $(addprefix $(BUILD)/,$(SRC_C:.c=.o)) $(addprefix $(BUILD)/,$(SRC_S:.s=.o))
ifneq ($(FROZEN_MANIFEST),)
CFLAGS += -DWEIRD_RUN_MAIN
endif
$(OBJ): Makefile mpconfigport.h mphalport.h $(TOOLCHAIN_STAMP) $(BOARD_HEADER)
QSTR_GLOBAL_DEPENDENCIES += Makefile mpconfigport.h mphalport.h $(TOOLCHAIN_STAMP) $(BOARD_HEADER)
$(BUILD)/shared/libc/string0.o: CFLAGS += -fno-builtin
# LLVM can recognize the frozen uint32_t size-table scan as wcslen. The minimal
# upstream libc supplies no wide-character API, so keep this loop in the VM.
$(BUILD)/py/frozenmod.o: CFLAGS += -fno-builtin-wcslen

all: $(BUILD)/measurement-only.elf
.PHONY: archive
archive: $(OBJ)
	$(Q)$(AR) rcs $(BUILD)/vm.a $(OBJ)
.PHONY: psram
psram: $(BUILD)/psram.elf
$(BUILD)/psram.elf: $(OBJ) $(FFI_PSRAM_ARCHIVE) $(PSRAM_LINKER)
	$(ECHO) "LINK checked PSRAM application"
	$(Q)$(RUST_LLD) -flavor gnu --gc-sections --wrap=d121_trap -T $(PSRAM_LINKER) -Map=$@.map $(OBJ) $(FFI_PSRAM_ARCHIVE) -o $@
	$(SIZE) $@

$(BUILD)/measurement-only.elf: $(OBJ) $(FFI_ARCHIVE) $(MEASUREMENT_LINKER)
	$(ECHO) "LINK measurement-only ELF"
	$(Q)$(RUST_LLD) -flavor gnu --gc-sections -T $(MEASUREMENT_LINKER) -Map=$@.map $(OBJ) $(FFI_ARCHIVE) -o $@
	$(SIZE) $@

include $(TOP)/py/mkrules.mk
