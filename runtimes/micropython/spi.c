#include "device.h"
#include "py/mperrno.h"
WEIRD_DRIVER_CODE(spi)

typedef struct {
    weird_device_t device;
    uint32_t baud, mode, first;
} hardware_spi_t;

static void settings(hardware_spi_t *self, size_t n, const mp_obj_t *args, mp_map_t *kw) {
    enum { BAUD, POLARITY, PHASE, BITS, FIRST };
    const mp_arg_t allowed[] = {
        {MP_QSTR_baudrate, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = self->baud}},
        {MP_QSTR_polarity, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = self->mode >> 1}},
        {MP_QSTR_phase, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = self->mode & 1}},
        {MP_QSTR_bits, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 8}},
        {MP_QSTR_firstbit, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = self->first}},
    };
    mp_arg_val_t p[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all(n, args, kw, MP_ARRAY_SIZE(allowed), allowed, p);
    if (p[BAUD].u_int <= 0 || p[BITS].u_int != 8 || p[POLARITY].u_int < 0 || p[POLARITY].u_int > 1
        || p[PHASE].u_int < 0 || p[PHASE].u_int > 1 || p[FIRST].u_int < 0 || p[FIRST].u_int > 1)
        mp_raise_ValueError(MP_ERROR_TEXT("unsupported hardware SPI configuration"));
    uint32_t mode = p[POLARITY].u_int * 2 + p[PHASE].u_int;
    WeirdResult r = weird_spi_configure(weird_handle(MP_OBJ_FROM_PTR(self), &weird_hardware_spi_type),
        p[BAUD].u_int, mode, p[FIRST].u_int);
    if (r.status == WEIRD_OK) {
        self->baud = r.value;
        self->mode = mode;
        self->first = p[FIRST].u_int;
    }
    weird_check(r.status);
}
static mp_obj_t hardware_make_new(const mp_obj_type_t *type, size_t n, size_t nkw, const mp_obj_t *args) {
    enum { ID, SCK, MOSI, MISO, BAUD, POLARITY, PHASE, BITS, FIRST };
    static const mp_arg_t allowed[] = {
        {MP_QSTR_id, MP_ARG_REQUIRED | MP_ARG_INT, {.u_int = 0}},
        {MP_QSTR_sck, WEIRD_BUS_PIN, {.u_obj = MP_OBJ_NULL}},
        {MP_QSTR_mosi, WEIRD_BUS_PIN, {.u_obj = MP_OBJ_NULL}},
        {MP_QSTR_miso, WEIRD_BUS_PIN, {.u_obj = MP_OBJ_NULL}},
        {MP_QSTR_baudrate, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 1000000}},
        {MP_QSTR_polarity, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 0}},
        {MP_QSTR_phase, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 0}},
        {MP_QSTR_bits, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 8}},
        {MP_QSTR_firstbit, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 0}},
    };
    mp_arg_val_t p[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all_kw_array(n, nkw, args, MP_ARRAY_SIZE(allowed), allowed, p);
    if (p[ID].u_int < 0 || p[BAUD].u_int <= 0 || p[BITS].u_int != 8 || p[POLARITY].u_int < 0
        || p[POLARITY].u_int > 1 || p[PHASE].u_int < 0 || p[PHASE].u_int > 1
        || p[FIRST].u_int < 0 || p[FIRST].u_int > 1)
        mp_raise_ValueError(MP_ERROR_TEXT("unsupported hardware SPI configuration"));
    uint32_t sck = weird_bus_pin(p[SCK].u_obj), mosi = weird_bus_pin(p[MOSI].u_obj), miso = weird_bus_pin(p[MISO].u_obj);
    hardware_spi_t *self = mp_obj_malloc_with_finaliser(hardware_spi_t, type);
    self->device.handle = 0;
    self->baud = p[BAUD].u_int;
    self->mode = p[POLARITY].u_int * 2 + p[PHASE].u_int;
    self->first = p[FIRST].u_int;
    WeirdResult r = weird_spi_open(p[ID].u_int, sck, mosi, miso);
    if (r.status == WEIRD_OK) {
        self->device.handle = r.value;
        r = weird_spi_configure(self->device.handle, self->baud, self->mode, self->first);
        if (r.status == WEIRD_OK) self->baud = r.value;
        else { (void)weird_close(self->device.handle); self->device.handle = 0; }
    }
    weird_check(r.status);
    return MP_OBJ_FROM_PTR(self);
}
static mp_obj_t hardware_init(size_t n, const mp_obj_t *args, mp_map_t *kw) {
    settings(MP_OBJ_TO_PTR(args[0]), n - 1, args + 1, kw);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_KW(init_obj, 1, hardware_init);

#ifndef WEIRD_DIRETTA
static mp_obj_t make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    enum { BAUD, POLARITY, PHASE, BITS, FIRST, SCK, MOSI, MISO };
    static const mp_arg_t allowed[] = {
        {MP_QSTR_baudrate, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 100000}},
        {MP_QSTR_polarity, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 0}},
        {MP_QSTR_phase, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 0}},
        {MP_QSTR_bits, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 8}},
        {MP_QSTR_firstbit, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 0}},
        {MP_QSTR_sck, MP_ARG_REQUIRED | MP_ARG_KW_ONLY | MP_ARG_OBJ, {.u_obj = MP_OBJ_NULL}},
        {MP_QSTR_mosi, MP_ARG_REQUIRED | MP_ARG_KW_ONLY | MP_ARG_OBJ, {.u_obj = MP_OBJ_NULL}},
        {MP_QSTR_miso, MP_ARG_REQUIRED | MP_ARG_KW_ONLY | MP_ARG_OBJ, {.u_obj = MP_OBJ_NULL}},
    };
    mp_arg_val_t p[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all_kw_array(n_args, n_kw, args, MP_ARRAY_SIZE(allowed), allowed, p);
    if (p[BAUD].u_int < 10000 || p[BAUD].u_int > 500000 || p[BITS].u_int != 8
        || p[POLARITY].u_int < 0 || p[POLARITY].u_int > 1 || p[PHASE].u_int < 0 || p[PHASE].u_int > 1
        || p[FIRST].u_int < 0 || p[FIRST].u_int > 1) mp_raise_ValueError(MP_ERROR_TEXT("unsupported software SPI configuration"));
    uint32_t sck = weird_pin_id(p[SCK].u_obj), mosi = weird_pin_id(p[MOSI].u_obj), miso = weird_pin_id(p[MISO].u_obj);
    weird_device_t *self = mp_obj_malloc_with_finaliser(weird_device_t, type);
    self->handle = 0;
    WeirdResult opened = weird_soft_spi_open(sck, mosi, miso, p[BAUD].u_int,
        p[POLARITY].u_int * 2 + p[PHASE].u_int, p[FIRST].u_int);
    if (opened.status == WEIRD_OK) self->handle = opened.value;
    weird_check(opened.status);
    return MP_OBJ_FROM_PTR(self);
}
#endif
static void transfer(mp_obj_t self, const void *tx, void *rx, size_t len, mp_int_t fill) {
    if (len > WEIRD_MAX_TRANSFER || fill < 0 || fill > 255) mp_raise_ValueError(MP_ERROR_TEXT("invalid SPI transfer"));
    const mp_obj_type_t *type = &weird_hardware_spi_type;
#ifndef WEIRD_DIRETTA
    if (!mp_obj_is_type(self, type)) type = &weird_spi_type;
#endif
    WeirdResult result = weird_spi_transfer(weird_handle(self, type), tx, rx, len, fill);
    mp_event_handle_nowait();
    if (result.status != WEIRD_OK) mp_raise_OSError(MP_EIO);
}
static mp_obj_t spi_write(mp_obj_t self, mp_obj_t data) {
    mp_buffer_info_t buffer;
    mp_get_buffer_raise(data, &buffer, MP_BUFFER_READ);
    transfer(self, buffer.buf, NULL, buffer.len, 0);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_2(write_obj, spi_write);
static mp_obj_t spi_read(size_t n, const mp_obj_t *args) {
    mp_int_t len = mp_obj_get_int(args[1]);
    if (len < 0 || len > WEIRD_MAX_TRANSFER) mp_raise_ValueError(MP_ERROR_TEXT("invalid SPI transfer length"));
    mp_int_t fill = n > 2 ? mp_obj_get_int(args[2]) : 0;
    vstr_t data;
    vstr_init_len(&data, len);
    transfer(args[0], NULL, data.buf, data.len, fill);
    return mp_obj_new_bytes_from_vstr(&data);
}
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(read_obj, 2, 3, spi_read);
static mp_obj_t readinto(size_t n, const mp_obj_t *args) {
    mp_buffer_info_t buffer;
    mp_get_buffer_raise(args[1], &buffer, MP_BUFFER_WRITE);
    transfer(args[0], NULL, buffer.buf, buffer.len, n > 2 ? mp_obj_get_int(args[2]) : 0);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(readinto_obj, 2, 3, readinto);
static mp_obj_t write_readinto(mp_obj_t self, mp_obj_t tx, mp_obj_t rx) {
    mp_buffer_info_t a, b;
    mp_get_buffer_raise(tx, &a, MP_BUFFER_READ);
    mp_get_buffer_raise(rx, &b, MP_BUFFER_WRITE);
    if (a.len != b.len) mp_raise_ValueError(MP_ERROR_TEXT("SPI buffers must have equal length"));
    transfer(self, a.buf, b.buf, a.len, 0);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_3(write_readinto_obj, write_readinto);
#ifndef WEIRD_DIRETTA
static const mp_rom_map_elem_t methods[] = {
    {MP_ROM_QSTR(MP_QSTR_MSB), MP_ROM_INT(0)},
    {MP_ROM_QSTR(MP_QSTR_LSB), MP_ROM_INT(1)},
    {MP_ROM_QSTR(MP_QSTR_write), MP_ROM_PTR(&write_obj)},
    {MP_ROM_QSTR(MP_QSTR_read), MP_ROM_PTR(&read_obj)},
    {MP_ROM_QSTR(MP_QSTR_readinto), MP_ROM_PTR(&readinto_obj)},
    {MP_ROM_QSTR(MP_QSTR_write_readinto), MP_ROM_PTR(&write_readinto_obj)},
    {MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&weird_device_deinit_obj)},
    {MP_ROM_QSTR(MP_QSTR___del__), MP_ROM_PTR(&weird_device_del_obj)},
};
static MP_DEFINE_CONST_DICT(methods_dict, methods);
MP_DEFINE_CONST_OBJ_TYPE(weird_spi_type, MP_QSTR_SoftSPI, MP_TYPE_FLAG_NONE,
    make_new, make_new, locals_dict, &methods_dict);
#endif
static const mp_rom_map_elem_t hardware_methods[] = {
    {MP_ROM_QSTR(MP_QSTR_MSB), MP_ROM_INT(0)},
    {MP_ROM_QSTR(MP_QSTR_LSB), MP_ROM_INT(1)},
    {MP_ROM_QSTR(MP_QSTR_init), MP_ROM_PTR(&init_obj)},
    {MP_ROM_QSTR(MP_QSTR_write), MP_ROM_PTR(&write_obj)},
    {MP_ROM_QSTR(MP_QSTR_read), MP_ROM_PTR(&read_obj)},
    {MP_ROM_QSTR(MP_QSTR_readinto), MP_ROM_PTR(&readinto_obj)},
    {MP_ROM_QSTR(MP_QSTR_write_readinto), MP_ROM_PTR(&write_readinto_obj)},
    {MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&weird_device_deinit_obj)},
    {MP_ROM_QSTR(MP_QSTR___del__), MP_ROM_PTR(&weird_device_del_obj)},
};
static MP_DEFINE_CONST_DICT(hardware_dict, hardware_methods);
MP_DEFINE_CONST_OBJ_TYPE(weird_hardware_spi_type, MP_QSTR_SPI, MP_TYPE_FLAG_NONE,
    make_new, hardware_make_new, locals_dict, &hardware_dict);
