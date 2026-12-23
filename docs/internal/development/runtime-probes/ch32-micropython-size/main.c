#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include "py/builtin.h"
#include "py/compile.h"
#include "py/runtime.h"
#include "py/repl.h"
#include "py/gc.h"
#include "py/persistentcode.h"
#include "py/mphal.h"
#include "py/mperrno.h"
#include "shared/runtime/pyexec.h"

static char *stack_top;
static char heap[MICROPY_HEAP_SIZE];

int main(int argc, char **argv) {
    int stack_dummy;
    stack_top = (char *)&stack_dummy;
    gc_init(heap, heap + sizeof(heap));
    mp_init();
    #if MICROPY_ENABLE_COMPILER
    pyexec_friendly_repl();
    #elif MICROPY_PERSISTENT_CODE_LOAD
    // Host-compiled REPL: each input arrives as a length-prefixed .mpy built by mpy-cross.
    for (;;) {
        size_t len = mp_hal_stdin_rx_chr() | mp_hal_stdin_rx_chr() << 8;
        byte *buf = m_new(byte, len);
        for (size_t i = 0; i < len; i++) buf[i] = mp_hal_stdin_rx_chr();
        nlr_buf_t nlr;
        if (nlr_push(&nlr) == 0) {
            mp_module_context_t *ctx = m_new_obj(mp_module_context_t);
            ctx->module.globals = mp_globals_get();
            mp_compiled_module_t cm = {.context = ctx};
            mp_raw_code_load_mem(buf, len, &cm);
            mp_call_function_0(mp_make_function_from_proto_fun(cm.rc, ctx, NULL));
            nlr_pop();
        } else {
            mp_obj_print_exception(&mp_plat_print, MP_OBJ_FROM_PTR(nlr.ret_val));
        }
        m_del(byte, buf, len);
    }
    #else
    pyexec_frozen_module("frozentest.py", false);
    #endif
    mp_deinit();
    return 0;
}

void gc_collect(void) {
    void *dummy;
    gc_collect_start();
    gc_collect_root(&dummy, ((mp_uint_t)stack_top - (mp_uint_t)&dummy) / sizeof(mp_uint_t));
    gc_collect_end();
}

mp_lexer_t *mp_lexer_new_from_file(qstr filename) { mp_raise_OSError(MP_ENOENT); }
mp_import_stat_t mp_import_stat(const char *path) { return MP_IMPORT_STAT_NO_EXIST; }
void nlr_jump_fail(void *val) { while (1) {} }
void MP_NORETURN __fatal_error(const char *msg) { while (1) {} }
