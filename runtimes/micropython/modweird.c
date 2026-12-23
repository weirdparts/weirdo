// Board discovery only. Operations belong to the returned device objects.
#include "device.h"

extern const mp_obj_module_t weird_board_module;
extern const mp_obj_module_t weird_display_module;
extern const mp_obj_module_t weird_touch_module;
extern const mp_obj_module_t weird_storage_module;
static const mp_rom_map_elem_t globals[] = {
    {MP_ROM_QSTR(MP_QSTR___name__), MP_ROM_QSTR(MP_QSTR_weird)},
    {MP_ROM_QSTR(MP_QSTR_board), MP_ROM_PTR(&weird_board_module)},
    {MP_ROM_QSTR(MP_QSTR_display), MP_ROM_PTR(&weird_display_module)},
    {MP_ROM_QSTR(MP_QSTR_touch), MP_ROM_PTR(&weird_touch_module)},
    {MP_ROM_QSTR(MP_QSTR_storage), MP_ROM_PTR(&weird_storage_module)},
};
static MP_DEFINE_CONST_DICT(globals_dict, globals);
const mp_obj_module_t weird_module = {
    .base = {&mp_type_module}, .globals = (mp_obj_dict_t *)&globals_dict,
};
MP_REGISTER_MODULE(MP_QSTR_weird, weird_module);
