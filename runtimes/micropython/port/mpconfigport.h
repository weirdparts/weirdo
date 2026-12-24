#include <stdint.h>
#include <alloca.h>

// Bare-metal newlib need not expose POSIX SSIZE_MAX. MicroPython's signed
// machine integer has pointer width on this port.
#define MP_SSIZE_MAX INTPTR_MAX

// Real compiler, bytecode VM, REPL and GC; deliberately minimal feature set.
#define MICROPY_CONFIG_ROM_LEVEL MICROPY_CONFIG_ROM_LEVEL_MINIMUM
// Real Python packages use object.__new__, str.encode and bytes.decode.
#define MICROPY_CPYTHON_COMPAT (1)
#define MICROPY_ENABLE_SOURCE_LINE (1)
#define MICROPY_ENABLE_COMPILER (1)
#define MICROPY_ENABLE_EXTERNAL_IMPORT (1)
#define MICROPY_PERSISTENT_CODE_LOAD (1)
#define MICROPY_LONGINT_IMPL (MICROPY_LONGINT_IMPL_MPZ)
#define MICROPY_PY_SYS_MAXSIZE (1)
#define MICROPY_ENABLE_GC (1)
#define MICROPY_ENABLE_FINALISER (1)
#define MICROPY_PY_GC (1)
#ifndef WEIRD_DIRETTA
#define MICROPY_PY_FRAMEBUF (1)
#endif
#define MICROPY_PY_TIME (1)
#define MICROPY_PY_MICROPYTHON (1)
#define MICROPY_PY_BUILTINS_INPUT (1)
#define MICROPY_PY_BUILTINS_BYTEARRAY (1)
#define MICROPY_PY_BUILTINS_MEMORYVIEW (1)
#define MICROPY_PY_BUILTINS_SLICE (1)
#define MICROPY_STREAMS_NON_BLOCK (1)
#ifndef WEIRD_DIRETTA
#define MICROPY_VFS (1)
#define MICROPY_READER_VFS (1)
#define MICROPY_PY_VFS (1)
#define MICROPY_PY_OS (1)
#define MICROPY_PY_IO (1)
#else
// Registers of the project's own circuit.
#define MICROPY_PY_MACHINE_MEMX (1)
#endif
#define MICROPY_MODULE_BUILTIN_SUBPACKAGES (1)
#define MICROPY_HELPER_REPL (1)
#define MICROPY_KBD_EXCEPTION (1)
#define MICROPY_ENABLE_SCHEDULER 1
// Upstream raw-paste grants two half-windows before consuming input. Keep the
// complete outstanding burst (plus EOF) below the polled UART FIFO capacity,
// even while the parser/GC is busy. The 256-byte ring has only 255 usable slots;
// upstream's default of 256 must not describe that ring.
#define MICROPY_REPL_STDIN_BUFFER_MAX (32)
// Poll at VM branch points even for a pure-Python infinite loop. The hook only
// schedules exceptions; the VM raises them after recording its bytecode state.
void weird_micropython_poll(void);
#define MICROPY_VM_HOOK_LOOP do { weird_micropython_poll(); } while (0);
#define MICROPY_INTERNAL_EVENT_HOOK weird_micropython_poll()
#define MICROPY_STACK_CHECK (1)
#define MICROPY_STACK_CHECK_MARGIN (1024)
#define MICROPY_ALLOC_PARSE_CHUNK_INIT (16)
// Weirdo supplies exact identity through a generated header. Standalone size
// probes do not represent a board and use explicit development labels.
#ifndef MICROPY_HW_BOARD_NAME
#define MICROPY_HW_BOARD_NAME "development-probe"
#endif
#ifndef MICROPY_HW_MCU_NAME
#define MICROPY_HW_MCU_NAME "D121"
#endif
#define MP_STATE_PORT MP_STATE_VM
typedef long mp_off_t;
