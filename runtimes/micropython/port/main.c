// Experimental minimal runtime. Startup and PSRAM ownership stay in Rust.
#include "py/runtime.h"
#include "py/builtin.h"
#include "py/cstack.h"
#include "py/gc.h"
#include "py/mphal.h"
#include "py/lexer.h"
#include "py/mperrno.h"
#include "py/ringbuf.h"
#include "shared/runtime/gchelper.h"
#include "shared/runtime/pyexec.h"
#include "weird_hal.h"
#ifdef WEIRD_DIRETTA
// All project modules live in the frozen image. No writable filesystem.
mp_import_stat_t mp_import_stat(const char *path) { return MP_IMPORT_STAT_NO_EXIST; }
mp_lexer_t *mp_lexer_new_from_file(qstr filename) { mp_raise_OSError(MP_ENOENT); }
#else
#include "extmod/vfs.h"
#include "extmod/vfs_lfs.h"
#endif
extern const mp_obj_type_t weird_storage_type;
extern void weird_micropython_sweep_all(void);
extern void weird_pin_irq_poll(void);
extern void weird_timer_poll(void);
extern void weird_irq_poll(void);

#if WEIRD_BOARD_MODULE
static void mount_storage(void) {
    // Mount an existing LittleFS volume only. Unknown/factory data is never
    // formatted automatically. A missing or damaged volume leaves the REPL usable.
    nlr_buf_t nlr;
    volatile mp_obj_t device = MP_OBJ_NULL;
    if (nlr_push(&nlr) == 0) {
        device = mp_call_function_0(MP_OBJ_FROM_PTR(&weird_storage_type));
        mp_obj_t volume = mp_call_function_1(MP_OBJ_FROM_PTR(&mp_type_vfs_lfs2), device);
        mp_obj_t args[] = {volume, MP_OBJ_NEW_QSTR(MP_QSTR__slash_)};
        mp_map_t empty;
        mp_map_init_fixed_table(&empty, 0, NULL);
        mp_vfs_mount(2, args, &empty);
        mp_vfs_chdir(args[1]);
        nlr_pop();
    } else {
        if (device != MP_OBJ_NULL) {
            // Release the unmounted owner's claim without dispatching events.
            mp_obj_t method[2];
            mp_load_method(device, MP_QSTR___del__, method);
            mp_call_method_n_kw(0, 0, method);
            if (pyexec_mode_kind == PYEXEC_MODE_FRIENDLY_REPL) {
                mp_hal_stdout_tx_str("Filesystem not mounted; flash contents preserved.\r\n");
            }
        }
    }
}
#endif

static _Alignas(16) uint8_t heap[64 * 1024];
static uint32_t console;
static uint8_t stdin_storage[256];
static ringbuf_t stdin_buffer = {stdin_storage, sizeof(stdin_storage), 0, 0};
static _Noreturn void fail(void) { for (;;) {} }

#ifdef WEIRD_STARTUP_TRACE
// Private diagnostic entry, absent from the public ABI and ordinary builds.
extern void weird_startup_console_trace(uint32_t polls, uint32_t received,
    uint32_t errors, uint32_t interrupts, uint32_t last_byte, int interrupt_char);
static uint32_t trace_polls, trace_received, trace_errors, trace_interrupts, trace_last_byte;
static uint64_t trace_at;
#endif

void weird_micropython_poll(void) {
    #if WEIRD_BOARD_MODULE
    weird_pin_irq_poll();
    weird_timer_poll();
    #elif defined(WEIRD_DIRETTA)
    weird_irq_poll();
    if (!console) return;
    #endif
    uint8_t bytes[32];
    // Bounded work, including when a host sends continuously. Poll through the
    // owned Rust console; never raise an exception across an active Rust frame.
    WeirdResult result = weird_console_read(console, bytes, sizeof(bytes));
    // RX errors consume a damaged UART byte in the HAL. They can occur during
    // USB connection or a serial break and must not permanently stop Python.
    // Retain any valid bytes received before the error, then poll again later.
    if (result.status != WEIRD_OK && result.status != WEIRD_WOULD_BLOCK &&
        result.status != WEIRD_IO) fail();
    for (uint32_t i = 0; i < result.value; ++i) {
        if (bytes[i] == mp_interrupt_char) {
            mp_sched_keyboard_interrupt();
            #ifdef WEIRD_STARTUP_TRACE
            ++trace_interrupts;
            #endif
        } else {
            // Preserve input for the REPL. On overflow drop new ordinary bytes,
            // but keep scanning so Ctrl-C still works with a full input buffer.
            (void)ringbuf_put(&stdin_buffer, bytes[i]);
        }
    }
    #ifdef WEIRD_STARTUP_TRACE
    ++trace_polls;
    trace_received += result.value;
    trace_errors += result.status == WEIRD_IO;
    if (result.value != 0) trace_last_byte = bytes[result.value - 1];
    WeirdTime now = weird_time_now();
    if (now.status == WEIRD_OK && now.micros - trace_at >= 1000000) {
        trace_at = now.micros;
        // All Rust ABI borrows have ended. This does not invoke VM event hooks.
        weird_startup_console_trace(trace_polls, trace_received, trace_errors,
            trace_interrupts, trace_last_byte, mp_interrupt_char);
    }
    #endif
}

_Noreturn void weird_foreign_main(void) {
    // Leave headroom for the Rust caller below this C entry's stack frame.
    mp_cstack_init_with_sp_here(15 * 1024);
    for (;;) {
        WeirdResult opened = weird_console_open();
        // A Diretta circuit without USB has no console. The program still runs.
        if (opened.status != WEIRD_OK && opened.status != WEIRD_BUSY) fail();
        console = opened.value;
        gc_init(heap, heap + sizeof(heap));
        mp_init();
        // Filesystem packages override their frozen defaults after deployment.
        mp_obj_t paths[] = {MP_OBJ_NEW_QSTR(MP_QSTR_),
            MP_OBJ_NEW_QSTR(MP_QSTR__slash_lib), MP_OBJ_NEW_QSTR(MP_QSTR__dot_frozen)};
        mp_sys_path = mp_obj_new_list(MP_ARRAY_SIZE(paths), paths);
        ringbuf_reset(&stdin_buffer);
        mp_hal_set_interrupt_char(-1);
        #if WEIRD_BOARD_MODULE
        mount_storage();
        #endif
        #ifdef WEIRD_STARTUP_TRACE
        mp_hal_stdout_tx_str("STARTUP VM ready\r\n");
        #endif
        // Raw REPL soft reset must stay available to tools such as mpremote.
        // Friendly soft reset reruns the user's application as on other ports.
        if (pyexec_mode_kind == PYEXEC_MODE_FRIENDLY_REPL) {
            int boot_result = pyexec_file_if_exists("boot.py");
            if (boot_result & PYEXEC_FORCED_EXIT) goto soft_reset;
            if (boot_result != 0 && mp_import_stat("main.py") == MP_IMPORT_STAT_FILE) {
                if (pyexec_file("main.py") & PYEXEC_FORCED_EXIT) goto soft_reset;
            }
            #ifdef WEIRD_RUN_MAIN
            else if (boot_result != 0) {
                if (pyexec_frozen_module("main.py", true) & PYEXEC_FORCED_EXIT) goto soft_reset;
            }
            #endif
        }
        for (;;) {
            int result = pyexec_mode_kind == PYEXEC_MODE_RAW_REPL
                ? pyexec_raw_repl() : pyexec_friendly_repl();
            if (result & PYEXEC_FORCED_EXIT) break;
        }
        soft_reset:
        mp_hal_stdout_tx_str("MPY: soft reboot\r\n");
        #if WEIRD_BOARD_MODULE || defined(WEIRD_DIRETTA)
        weird_micropython_sweep_all();
        #else
        gc_sweep_all();
        #endif
        mp_deinit();
        // Revoke foreign handles after the VM releases its wrappers. Board
        // controllers and active scanout buffers remain owned by Rust.
        if (weird_release_all() != WEIRD_OK) fail();
        console = 0;
    }
}

void gc_collect(void) {
    gc_collect_start();
    gc_helper_collect_regs_and_stack();
    gc_collect_end();
}

void nlr_jump_fail(void *value) { (void)value; fail(); }

int mp_hal_stdin_rx_chr(void) {
    for (;;) {
        mp_event_handle_nowait();
        int byte = ringbuf_get(&stdin_buffer);
        if (byte >= 0) return byte;
    }
}

mp_uint_t mp_hal_stdout_tx_strn(const char *bytes, size_t length) {
    size_t sent = console ? 0 : length;
    while (sent < length) {
        size_t remaining = length - sent;
        uint32_t chunk = remaining > 4096 ? 4096 : remaining;
        WeirdResult result = weird_console_write(console, (const uint8_t *)bytes + sent, chunk);
        sent += result.value;
        if (result.status != WEIRD_OK && result.status != WEIRD_WOULD_BLOCK) fail();
        mp_event_handle_nowait();
    }
    return sent;
}

mp_uint_t mp_hal_ticks_ms(void) {
    WeirdTime time = weird_time_now();
    if (time.status != WEIRD_OK) fail();
    return time.micros / 1000;
}

mp_uint_t mp_hal_ticks_us(void) {
    WeirdTime time = weird_time_now();
    if (time.status != WEIRD_OK) fail();
    return time.micros;
}

// The fastest clock exposed by the shared ABI is the microsecond counter.
mp_uint_t mp_hal_ticks_cpu(void) { return mp_hal_ticks_us(); }

// No RTC is exposed yet. File timestamps use the epoch until one is configured.
uint64_t mp_hal_time_ns(void) { return 0; }

void mp_hal_delay_us(mp_uint_t us) {
    // Long sleeps remain interruptible. Handle events only after Rust returns.
    mp_uint_t start = mp_hal_ticks_us();
    for (;;) {
        mp_event_handle_nowait();
        mp_uint_t elapsed = mp_hal_ticks_us() - start;
        if (elapsed >= us) return;
        mp_uint_t remaining = us - elapsed;
        if (weird_delay_us(remaining < 1000 ? remaining : 1000) != WEIRD_OK) fail();
    }
}

void mp_hal_delay_ms(mp_uint_t ms) {
    // Avoid overflow in the ABI's 32-bit microsecond argument.
    while (ms > 1000) {
        mp_hal_delay_us(1000000);
        ms -= 1000;
    }
    mp_hal_delay_us(ms * 1000);
}
