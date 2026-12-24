#include "device.h"
#include "py/stream.h"
#include "py/mperrno.h"
WEIRD_DRIVER_CODE(uart)

typedef struct {
    weird_device_t device;
    int peek;
} uart_t;

static mp_obj_t make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    enum { ARG_id, ARG_baudrate, ARG_tx, ARG_rx };
    static const mp_arg_t allowed[] = {
        {MP_QSTR_id, MP_ARG_REQUIRED | MP_ARG_INT, {.u_int = 0}},
        {MP_QSTR_baudrate, MP_ARG_INT, {.u_int = 115200}},
        {MP_QSTR_tx, WEIRD_BUS_PIN, {.u_obj = MP_OBJ_NULL}},
        {MP_QSTR_rx, WEIRD_BUS_PIN, {.u_obj = MP_OBJ_NULL}},
    };
    mp_arg_val_t parsed[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all_kw_array(n_args, n_kw, args, MP_ARRAY_SIZE(allowed), allowed, parsed);
    if (parsed[ARG_id].u_int < 0 || parsed[ARG_id].u_int > 4 || parsed[ARG_baudrate].u_int <= 0)
        mp_raise_ValueError(MP_ERROR_TEXT("invalid UART configuration"));
    uint32_t tx = weird_bus_pin(parsed[ARG_tx].u_obj), rx = weird_bus_pin(parsed[ARG_rx].u_obj);
    uart_t *self = mp_obj_malloc_with_finaliser(uart_t, type);
    self->device.handle = 0;
    self->peek = -1;
    WeirdResult opened = weird_uart_open(parsed[ARG_id].u_int, tx, rx, parsed[ARG_baudrate].u_int);
    if (opened.status == WEIRD_OK) self->device.handle = opened.value;
    weird_check(opened.status);
    return MP_OBJ_FROM_PTR(self);
}

static mp_uint_t uart_read(mp_obj_t obj, void *buffer, mp_uint_t size, int *error) {
    uart_t *self = MP_OBJ_TO_PTR(obj);
    uint32_t handle = weird_handle(obj, &weird_uart_type);
    if (!size) return 0;
    if (self->peek >= 0) {
        *(uint8_t *)buffer = self->peek;
        self->peek = -1;
        return 1;
    }
    WeirdResult result = weird_uart_read(handle, buffer, size > WEIRD_MAX_TRANSFER ? WEIRD_MAX_TRANSFER : size);
    mp_event_handle_nowait();
    if (result.value || result.status == WEIRD_OK) return result.value;
    *error = result.status == WEIRD_WOULD_BLOCK ? MP_EAGAIN : MP_EIO;
    return MP_STREAM_ERROR;
}
static mp_uint_t uart_write(mp_obj_t obj, const void *buffer, mp_uint_t size, int *error) {
    WeirdResult result;
#ifdef WEIRD_DIRETTA
    // The UART holds 16 bytes. Wait for room, unless flow control stops it.
    mp_uint_t start = mp_hal_ticks_ms();
    do {
#endif
    result = weird_uart_write(weird_handle(obj, &weird_uart_type), buffer,
        size > WEIRD_MAX_TRANSFER ? WEIRD_MAX_TRANSFER : size);
    mp_event_handle_nowait();
#ifdef WEIRD_DIRETTA
    } while (size && !result.value && result.status == WEIRD_WOULD_BLOCK && mp_hal_ticks_ms() - start < 1000);
#endif
    if (result.value || result.status == WEIRD_OK) return result.value;
    *error = result.status == WEIRD_WOULD_BLOCK ? MP_EAGAIN : MP_EIO;
    return MP_STREAM_ERROR;
}
static mp_obj_t any(mp_obj_t obj) {
    uart_t *self = MP_OBJ_TO_PTR(obj);
    uint32_t handle = weird_handle(obj, &weird_uart_type);
    if (self->peek < 0) {
        uint8_t byte;
        WeirdResult result = weird_uart_read(handle, &byte, 1);
        if (result.value) self->peek = byte;
        if (result.status != WEIRD_WOULD_BLOCK) weird_check(result.status);
    }
    return MP_OBJ_NEW_SMALL_INT(self->peek >= 0);
}
static MP_DEFINE_CONST_FUN_OBJ_1(any_obj, any);
static mp_obj_t txdone(mp_obj_t obj) {
    uint32_t status = weird_uart_flush(weird_handle(obj, &weird_uart_type));
    if (status == WEIRD_WOULD_BLOCK) return mp_const_false;
    weird_check(status);
    return mp_const_true;
}
static MP_DEFINE_CONST_FUN_OBJ_1(txdone_obj, txdone);
static const mp_stream_p_t stream = {.read = uart_read, .write = uart_write, .is_text = false};
static const mp_rom_map_elem_t methods[] = {
    {MP_ROM_QSTR(MP_QSTR_read), MP_ROM_PTR(&mp_stream_read_obj)},
    {MP_ROM_QSTR(MP_QSTR_readinto), MP_ROM_PTR(&mp_stream_readinto_obj)},
    {MP_ROM_QSTR(MP_QSTR_readline), MP_ROM_PTR(&mp_stream_unbuffered_readline_obj)},
    {MP_ROM_QSTR(MP_QSTR_write), MP_ROM_PTR(&mp_stream_write_obj)},
    {MP_ROM_QSTR(MP_QSTR_any), MP_ROM_PTR(&any_obj)},
    {MP_ROM_QSTR(MP_QSTR_txdone), MP_ROM_PTR(&txdone_obj)},
    {MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&weird_device_deinit_obj)},
    {MP_ROM_QSTR(MP_QSTR___del__), MP_ROM_PTR(&weird_device_del_obj)},
};
static MP_DEFINE_CONST_DICT(methods_dict, methods);
MP_DEFINE_CONST_OBJ_TYPE(weird_uart_type, MP_QSTR_UART, MP_TYPE_FLAG_NONE,
    make_new, make_new, protocol, &stream, locals_dict, &methods_dict);
