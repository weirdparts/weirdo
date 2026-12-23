// All timer heap operations run in VM foreground; no ISR touches this heap.
#define MICROPY_PY_PENDSV_ENTER
#define MICROPY_PY_PENDSV_EXIT
#include "shared/runtime/softtimer.c"
