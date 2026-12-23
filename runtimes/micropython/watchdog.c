#include "device.h"

static mp_obj_t make_new(const mp_obj_type_t *type, size_t n, size_t k, const mp_obj_t *args) {
    enum { ID, TIMEOUT };
    static const mp_arg_t allowed[] = {
        {MP_QSTR_id, MP_ARG_INT, {.u_int = 0}},
        {MP_QSTR_timeout, MP_ARG_INT, {.u_int = 5000}},
    };
    mp_arg_val_t p[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all_kw_array(n, k, args, MP_ARRAY_SIZE(allowed), allowed, p);
    if (p[ID].u_int != 0 || p[TIMEOUT].u_int < 1 || p[TIMEOUT].u_int > 60000)
        mp_raise_ValueError(MP_ERROR_TEXT("WDT id=0, timeout=1..60000 ms"));
    weird_device_t *self = mp_obj_malloc_with_finaliser(weird_device_t, type);
    self->handle = 0;
    WeirdResult r = weird_watchdog_open(p[TIMEOUT].u_int);
    if (r.status == WEIRD_OK) self->handle = r.value;
    weird_check(r.status);
    return MP_OBJ_FROM_PTR(self);
}
static mp_obj_t feed(mp_obj_t self) {
    weird_check(weird_watchdog_feed(weird_handle(self, &weird_wdt_type)));
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_1(feed_obj, feed);
static const mp_rom_map_elem_t methods[] = {
    {MP_ROM_QSTR(MP_QSTR_feed), MP_ROM_PTR(&feed_obj)},
    {MP_ROM_QSTR(MP_QSTR___del__), MP_ROM_PTR(&weird_device_del_obj)},
};
static MP_DEFINE_CONST_DICT(methods_dict, methods);
MP_DEFINE_CONST_OBJ_TYPE(weird_wdt_type, MP_QSTR_WDT, MP_TYPE_FLAG_NONE,
    make_new, make_new, locals_dict, &methods_dict);
static mp_obj_t reset(void) {
    // Close application files before hardware reset. LittleFS commits on close;
    // upstream os.sync only flushes FAT and cannot flush live Python streams.
    weird_check(weird_reset());
    return mp_const_none;
}
MP_DEFINE_CONST_FUN_OBJ_0(weird_reset_obj, reset);
static mp_obj_t reset_flags(void) {
    WeirdResult r = weird_reset_flags();
    weird_check(r.status);
    return mp_obj_new_int_from_uint(r.value);
}
MP_DEFINE_CONST_FUN_OBJ_0(weird_reset_flags_obj, reset_flags);
