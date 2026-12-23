#include "device.h"

static mp_obj_t touch_read(mp_obj_t self) {
    WeirdTouchReport report = weird_touch_poll(weird_handle(self, &weird_touch_type));
    mp_event_handle_nowait();
    if (report.status == WEIRD_WOULD_BLOCK) return mp_const_none;
    weird_check(report.status);
    if (report.count > 5) weird_check(WEIRD_IO);
    mp_obj_t contacts[5] = {MP_OBJ_NULL};
    for (uint32_t i = 0; i < report.count; ++i) {
        mp_obj_t fields[] = {mp_obj_new_int_from_uint(report.contacts[i].id),
            mp_obj_new_int_from_uint(report.contacts[i].x), mp_obj_new_int_from_uint(report.contacts[i].y)};
        contacts[i] = mp_obj_new_tuple(3, fields);
    }
    return mp_obj_new_tuple(report.count, contacts);
}
static MP_DEFINE_CONST_FUN_OBJ_1(read_obj, touch_read);
static const mp_rom_map_elem_t methods[] = {
    {MP_ROM_QSTR(MP_QSTR_read), MP_ROM_PTR(&read_obj)},
    {MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&weird_device_deinit_obj)},
    {MP_ROM_QSTR(MP_QSTR___del__), MP_ROM_PTR(&weird_device_del_obj)},
};
static MP_DEFINE_CONST_DICT(methods_dict, methods);
MP_DEFINE_CONST_OBJ_TYPE(weird_touch_type, MP_QSTR_Touch, MP_TYPE_FLAG_NONE,
    make_new, weird_device_make_new,
    locals_dict, &methods_dict);

static const mp_rom_map_elem_t globals[] = {
    {MP_ROM_QSTR(MP_QSTR___name__), MP_ROM_QSTR(MP_QSTR_touch)},
    {MP_ROM_QSTR(MP_QSTR_Touch), MP_ROM_PTR(&weird_touch_type)},
};
static MP_DEFINE_CONST_DICT(globals_dict, globals);
const mp_obj_module_t weird_touch_module = {
    .base = {&mp_type_module}, .globals = (mp_obj_dict_t *)&globals_dict,
};
