#include "device.h"
#include "py/mperrno.h"

static mp_obj_t make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    enum { ARG_id, ARG_scl, ARG_sda, ARG_freq };
    static const mp_arg_t allowed[] = {
        {MP_QSTR_id, MP_ARG_REQUIRED | MP_ARG_INT, {.u_int = 0}},
        {MP_QSTR_scl, MP_ARG_REQUIRED | MP_ARG_KW_ONLY | MP_ARG_OBJ, {.u_obj = MP_OBJ_NULL}},
        {MP_QSTR_sda, MP_ARG_REQUIRED | MP_ARG_KW_ONLY | MP_ARG_OBJ, {.u_obj = MP_OBJ_NULL}},
        {MP_QSTR_freq, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 100000}},
    };
    mp_arg_val_t parsed[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all_kw_array(n_args, n_kw, args, MP_ARRAY_SIZE(allowed), allowed, parsed);
    if (parsed[ARG_id].u_int < 0 || parsed[ARG_id].u_int > 1 || (parsed[ARG_freq].u_int != 100000 && parsed[ARG_freq].u_int != 400000))
        mp_raise_ValueError(MP_ERROR_TEXT("I2C requires controller 0/1 and 100000 or 400000 Hz"));
    uint32_t scl = weird_pin_id(parsed[ARG_scl].u_obj), sda = weird_pin_id(parsed[ARG_sda].u_obj);
    weird_device_t *self = mp_obj_malloc_with_finaliser(weird_device_t, type);
    self->handle = 0;
    WeirdResult opened = weird_i2c_open(parsed[ARG_id].u_int, scl, sda, parsed[ARG_freq].u_int);
    if (opened.status == WEIRD_OK) self->handle = opened.value;
    weird_check(opened.status);
    return MP_OBJ_FROM_PTR(self);
}
static uint32_t address(mp_obj_t obj) {
    mp_int_t n = mp_obj_get_int(obj);
    if (n < 0 || n > 127) mp_raise_ValueError(MP_ERROR_TEXT("I2C address must be seven-bit"));
    return n;
}
static void check_io(uint32_t status) {
    mp_event_handle_nowait();
    if (status != WEIRD_OK) mp_raise_OSError(status == WEIRD_TIMEOUT ? MP_ETIMEDOUT : MP_EIO);
}
static void segment(mp_obj_t obj, uint32_t addr, const void *tx, size_t tx_len, void *rx, size_t rx_len, bool stop) {
    if (tx_len > WEIRD_MAX_TRANSFER || rx_len > WEIRD_MAX_TRANSFER || (!tx_len && !rx_len))
        mp_raise_ValueError(MP_ERROR_TEXT("I2C transfer length out of range"));
    check_io(weird_i2c_segment(weird_handle(obj, &weird_i2c_type), addr, tx, tx_len, rx, rx_len, stop));
}
static void transfer(mp_obj_t obj, uint32_t addr, const void *tx, size_t tx_len, void *rx, size_t rx_len) {
    segment(obj, addr, tx, tx_len, rx, rx_len, true);
}
static bool stop_arg(size_t n, const mp_obj_t *args, mp_map_t *kw) {
    static const mp_arg_t allowed[] = {{MP_QSTR_stop, MP_ARG_BOOL, {.u_bool = true}}};
    mp_arg_val_t p[1];
    mp_arg_parse_all(n - 3, args + 3, kw, 1, allowed, p);
    return p[0].u_bool;
}
static mp_obj_t writeto(size_t n, const mp_obj_t *args, mp_map_t *kw) {
    bool stop = stop_arg(n, args, kw);
    uint32_t addr = address(args[1]);
    mp_buffer_info_t buffer;
    mp_get_buffer_raise(args[2], &buffer, MP_BUFFER_READ);
    if (!buffer.len) {
        if (!stop) mp_raise_ValueError(MP_ERROR_TEXT("empty probe requires STOP"));
        check_io(weird_i2c_probe(weird_handle(args[0], &weird_i2c_type), addr));
    } else segment(args[0], addr, buffer.buf, buffer.len, NULL, 0, stop);
    return mp_obj_new_int_from_uint(buffer.len);
}
static MP_DEFINE_CONST_FUN_OBJ_KW(writeto_obj, 3, writeto);
static size_t length(mp_obj_t obj) {
    mp_int_t n = mp_obj_get_int(obj);
    if (n <= 0 || n > WEIRD_MAX_TRANSFER) mp_raise_ValueError(MP_ERROR_TEXT("I2C transfer length out of range"));
    return n;
}
static mp_obj_t readfrom(size_t n, const mp_obj_t *args, mp_map_t *kw) {
    bool stop = stop_arg(n, args, kw);
    uint32_t addr = address(args[1]);
    vstr_t data;
    vstr_init_len(&data, length(args[2]));
    segment(args[0], addr, NULL, 0, data.buf, data.len, stop);
    return mp_obj_new_bytes_from_vstr(&data);
}
static MP_DEFINE_CONST_FUN_OBJ_KW(readfrom_obj, 3, readfrom);
static mp_obj_t readfrom_into(size_t n, const mp_obj_t *args, mp_map_t *kw) {
    bool stop = stop_arg(n, args, kw);
    uint32_t addr = address(args[1]);
    mp_buffer_info_t buffer;
    mp_get_buffer_raise(args[2], &buffer, MP_BUFFER_WRITE);
    segment(args[0], addr, NULL, 0, buffer.buf, buffer.len, stop);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_KW(readfrom_into_obj, 3, readfrom_into);
static mp_obj_t scan(mp_obj_t obj) {
    uint32_t handle = weird_handle(obj, &weird_i2c_type);
    mp_obj_t found = mp_obj_new_list(0, NULL);
    for (unsigned addr = 8; addr < 120; ++addr) {
        uint32_t status = weird_i2c_probe(handle, addr);
        if (status == WEIRD_OK) mp_obj_list_append(found, MP_OBJ_NEW_SMALL_INT(addr));
        else if (status != WEIRD_ADDRESS_NACK) check_io(status);
        mp_event_handle_nowait();
    }
    return found;
}
static MP_DEFINE_CONST_FUN_OBJ_1(scan_obj, scan);
static mp_obj_t cancel(mp_obj_t obj) {
    check_io(weird_i2c_cancel(weird_handle(obj, &weird_i2c_type)));
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_1(cancel_obj, cancel);
static mp_obj_t init(size_t n, const mp_obj_t *args, mp_map_t *kw) {
    static const mp_arg_t allowed[] = {{MP_QSTR_freq, MP_ARG_REQUIRED | MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 0}}};
    mp_arg_val_t p[1];
    mp_arg_parse_all(n - 1, args + 1, kw, 1, allowed, p);
    if (p[0].u_int != 100000 && p[0].u_int != 400000) mp_raise_ValueError(MP_ERROR_TEXT("unsupported I2C frequency"));
    check_io(weird_i2c_set_frequency(weird_handle(args[0], &weird_i2c_type), p[0].u_int));
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_KW(init_obj, 1, init);
// Memory-device helpers keep the register prefix and payload in one transaction.
static mp_obj_t memory_op(size_t n_args, const mp_obj_t *args, mp_map_t *kw, bool write, bool into) {
    enum { ARG_addrsize };
    static const mp_arg_t allowed[] = {{MP_QSTR_addrsize, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 8}}};
    mp_arg_val_t parsed[1];
    mp_arg_parse_all(n_args - 4, args + 4, kw, 1, allowed, parsed);
    mp_int_t bits = parsed[ARG_addrsize].u_int, reg = mp_obj_get_int(args[2]);
    if ((bits != 8 && bits != 16) || reg < 0 || reg > (bits == 8 ? 255 : 65535))
        mp_raise_ValueError(MP_ERROR_TEXT("invalid I2C memory address"));
    uint8_t prefix[2] = {(uint8_t)(reg >> 8), (uint8_t)reg};
    size_t prefix_len = bits / 8;
    uint8_t *prefix_start = prefix + (2 - prefix_len);
    uint32_t addr = address(args[1]);
    if (write) {
        mp_buffer_info_t buffer;
        mp_get_buffer_raise(args[3], &buffer, MP_BUFFER_READ);
        if (buffer.len > WEIRD_MAX_TRANSFER - prefix_len) mp_raise_ValueError(MP_ERROR_TEXT("I2C transfer too long"));
        vstr_t data;
        vstr_init_len(&data, prefix_len + buffer.len);
        memcpy(data.buf, prefix_start, prefix_len);
        memcpy(data.buf + prefix_len, buffer.buf, buffer.len);
        transfer(args[0], addr, data.buf, data.len, NULL, 0);
        vstr_clear(&data);
        return mp_const_none;
    }
    if (into) {
        mp_buffer_info_t buffer;
        mp_get_buffer_raise(args[3], &buffer, MP_BUFFER_WRITE);
        transfer(args[0], addr, prefix_start, prefix_len, buffer.buf, buffer.len);
        return mp_const_none;
    }
    vstr_t data;
    vstr_init_len(&data, length(args[3]));
    transfer(args[0], addr, prefix_start, prefix_len, data.buf, data.len);
    return mp_obj_new_bytes_from_vstr(&data);
}
static mp_obj_t readfrom_mem(size_t n, const mp_obj_t *args, mp_map_t *kw) { return memory_op(n, args, kw, false, false); }
static MP_DEFINE_CONST_FUN_OBJ_KW(readfrom_mem_obj, 4, readfrom_mem);
static mp_obj_t readfrom_mem_into(size_t n, const mp_obj_t *args, mp_map_t *kw) { return memory_op(n, args, kw, false, true); }
static MP_DEFINE_CONST_FUN_OBJ_KW(readfrom_mem_into_obj, 4, readfrom_mem_into);
static mp_obj_t writeto_mem(size_t n, const mp_obj_t *args, mp_map_t *kw) { return memory_op(n, args, kw, true, false); }
static MP_DEFINE_CONST_FUN_OBJ_KW(writeto_mem_obj, 4, writeto_mem);
static const mp_rom_map_elem_t methods[] = {
    {MP_ROM_QSTR(MP_QSTR_scan), MP_ROM_PTR(&scan_obj)},
    {MP_ROM_QSTR(MP_QSTR_init), MP_ROM_PTR(&init_obj)},
    {MP_ROM_QSTR(MP_QSTR_cancel), MP_ROM_PTR(&cancel_obj)},
    {MP_ROM_QSTR(MP_QSTR_writeto), MP_ROM_PTR(&writeto_obj)},
    {MP_ROM_QSTR(MP_QSTR_readfrom), MP_ROM_PTR(&readfrom_obj)},
    {MP_ROM_QSTR(MP_QSTR_readfrom_into), MP_ROM_PTR(&readfrom_into_obj)},
    {MP_ROM_QSTR(MP_QSTR_readfrom_mem), MP_ROM_PTR(&readfrom_mem_obj)},
    {MP_ROM_QSTR(MP_QSTR_readfrom_mem_into), MP_ROM_PTR(&readfrom_mem_into_obj)},
    {MP_ROM_QSTR(MP_QSTR_writeto_mem), MP_ROM_PTR(&writeto_mem_obj)},
    {MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&weird_device_deinit_obj)},
    {MP_ROM_QSTR(MP_QSTR___del__), MP_ROM_PTR(&weird_device_del_obj)},
};
static MP_DEFINE_CONST_DICT(methods_dict, methods);
MP_DEFINE_CONST_OBJ_TYPE(weird_i2c_type, MP_QSTR_I2C, MP_TYPE_FLAG_NONE,
    make_new, make_new, locals_dict, &methods_dict);
