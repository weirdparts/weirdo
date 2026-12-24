#include "device.h"
#include "py/mperrno.h"
WEIRD_DRIVER_CODE(can)

static mp_obj_t make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    enum { ID, BITRATE, LOOPBACK };
    static const mp_arg_t allowed[] = {
        {MP_QSTR_id, MP_ARG_REQUIRED | MP_ARG_INT, {.u_int = 0}},
        {MP_QSTR_bitrate, MP_ARG_INT, {.u_int = 500000}},
        {MP_QSTR_loopback, MP_ARG_KW_ONLY | MP_ARG_BOOL, {.u_bool = false}},
    };
    mp_arg_val_t p[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all_kw_array(n_args, n_kw, args, MP_ARRAY_SIZE(allowed), allowed, p);
    weird_device_t *self = mp_obj_malloc_with_finaliser(weird_device_t, type);
    self->handle = 0;
    WeirdResult opened = weird_can_open(p[ID].u_int, p[BITRATE].u_int);
    if (opened.status == WEIRD_OK) {
        self->handle = opened.value;
        opened.status = weird_can_self_test(self->handle, p[LOOPBACK].u_bool);
    }
    weird_check(opened.status);
    return MP_OBJ_FROM_PTR(self);
}
static mp_obj_t send(size_t n, const mp_obj_t *args, mp_map_t *kw) {
    enum { DATA, ID, EXTENDED, REMOTE };
    static const mp_arg_t allowed[] = {
        {MP_QSTR_data, MP_ARG_REQUIRED | MP_ARG_OBJ, {.u_obj = MP_OBJ_NULL}},
        {MP_QSTR_id, MP_ARG_REQUIRED | MP_ARG_INT, {.u_int = 0}},
        {MP_QSTR_extframe, MP_ARG_KW_ONLY | MP_ARG_BOOL, {.u_bool = false}},
        {MP_QSTR_rtr, MP_ARG_KW_ONLY | MP_ARG_BOOL, {.u_bool = false}},
    };
    mp_arg_val_t p[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all(n - 1, args + 1, kw, MP_ARRAY_SIZE(allowed), allowed, p);
    mp_buffer_info_t data;
    mp_get_buffer_raise(p[DATA].u_obj, &data, MP_BUFFER_READ);
    if (data.len > 8) mp_raise_ValueError(MP_ERROR_TEXT("a CAN frame holds 8 bytes"));
    WeirdCanFrame frame = {
        .id = p[ID].u_int, .len = data.len,
        .flags = (p[EXTENDED].u_bool ? WEIRD_CAN_EXTENDED : 0) | (p[REMOTE].u_bool ? WEIRD_CAN_REMOTE : 0),
    };
    memcpy(frame.data, data.buf, data.len);
    uint32_t handle = weird_handle(args[0], &weird_can_type);
    mp_uint_t start = mp_hal_ticks_ms();
    for (;;) {
        uint32_t status = weird_can_send(handle, &frame);
        if (status != WEIRD_WOULD_BLOCK) {
            weird_check(status);
            return mp_const_none;
        }
        // No other device acknowledged the frame before this one.
        if (mp_hal_ticks_ms() - start > 100) mp_raise_OSError(MP_ETIMEDOUT);
        mp_event_handle_nowait();
    }
}
static MP_DEFINE_CONST_FUN_OBJ_KW(send_obj, 1, send);
static mp_obj_t recv(mp_obj_t obj) {
    WeirdCanFrame frame;
    uint32_t status = weird_can_receive(weird_handle(obj, &weird_can_type), &frame);
    if (status == WEIRD_WOULD_BLOCK) return mp_const_none;
    weird_check(status);
    mp_obj_t items[] = {
        mp_obj_new_int_from_uint(frame.id),
        mp_obj_new_bool(frame.flags & WEIRD_CAN_EXTENDED),
        mp_obj_new_bool(frame.flags & WEIRD_CAN_REMOTE),
        mp_obj_new_bytes(frame.data, frame.len),
    };
    return mp_obj_new_tuple(MP_ARRAY_SIZE(items), items);
}
static MP_DEFINE_CONST_FUN_OBJ_1(recv_obj, recv);
static mp_obj_t errors(mp_obj_t obj) {
    WeirdResult r = weird_can_errors(weird_handle(obj, &weird_can_type));
    weird_check(r.status);
    mp_obj_t items[] = {
        MP_OBJ_NEW_SMALL_INT(r.value & 255), MP_OBJ_NEW_SMALL_INT(r.value >> 8 & 255),
        mp_obj_new_bool(r.value >> 16),
    };
    return mp_obj_new_tuple(MP_ARRAY_SIZE(items), items);
}
static MP_DEFINE_CONST_FUN_OBJ_1(errors_obj, errors);
static const mp_rom_map_elem_t methods[] = {
    {MP_ROM_QSTR(MP_QSTR_send), MP_ROM_PTR(&send_obj)},
    {MP_ROM_QSTR(MP_QSTR_recv), MP_ROM_PTR(&recv_obj)},
    {MP_ROM_QSTR(MP_QSTR_errors), MP_ROM_PTR(&errors_obj)},
    {MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&weird_device_deinit_obj)},
    {MP_ROM_QSTR(MP_QSTR___del__), MP_ROM_PTR(&weird_device_del_obj)},
};
static MP_DEFINE_CONST_DICT(methods_dict, methods);
MP_DEFINE_CONST_OBJ_TYPE(weird_can_type, MP_QSTR_CAN, MP_TYPE_FLAG_NONE,
    make_new, make_new, locals_dict, &methods_dict);
