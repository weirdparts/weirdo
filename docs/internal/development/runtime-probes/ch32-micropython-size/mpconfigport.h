#include <stdint.h>
#include <alloca.h>
// Upstream ports/minimal configuration; measure.sh overrides the knobs from CFLAGS.
#ifndef MICROPY_CONFIG_ROM_LEVEL
#define MICROPY_CONFIG_ROM_LEVEL (MICROPY_CONFIG_ROM_LEVEL_MINIMUM)
#endif
#ifndef MICROPY_ENABLE_COMPILER
#define MICROPY_ENABLE_COMPILER     (1)
#endif
#ifndef MP_NO_FROZEN
#define MICROPY_QSTR_EXTRA_POOL           mp_qstr_frozen_const_pool
#define MICROPY_MODULE_FROZEN_MPY         (1)
#endif
#define MICROPY_ENABLE_GC                 (1)
#ifndef MICROPY_HELPER_REPL
#define MICROPY_HELPER_REPL               (1)
#endif
#ifndef MICROPY_ENABLE_EXTERNAL_IMPORT
#define MICROPY_ENABLE_EXTERNAL_IMPORT    (1)
#endif
#define MICROPY_ALLOC_PATH_MAX            (256)
#define MICROPY_ALLOC_PARSE_CHUNK_INIT    (16)
#define MICROPY_PY_SYS_MODULES            (0)
#ifndef MICROPY_PY_SYS_EXIT
#define MICROPY_PY_SYS_EXIT               (0)
#endif
#define MICROPY_PY_SYS_PATH               (0)
#define MICROPY_PY_SYS_ARGV               (0)
typedef long mp_off_t;
#define MICROPY_HW_BOARD_NAME "minimal"
#define MICROPY_HW_MCU_NAME "unknown-cpu"
#ifndef MICROPY_HEAP_SIZE
#define MICROPY_HEAP_SIZE      (8192)
#endif
#define MP_STATE_PORT MP_STATE_VM
