#include "device.h"
#include "py/objtuple.h"

// Discovery returns identifiers only and never claims hardware.
static mp_obj_t identifiers(bool display) {
    WeirdResult count = display ? weird_display_count() : weird_touch_count();
    weird_check(count.status);
    mp_obj_tuple_t *ids = MP_OBJ_TO_PTR(mp_obj_new_tuple(count.value, NULL));
    for (uint32_t i = 0; i < count.value; ++i) ids->items[i] = MP_OBJ_NEW_SMALL_INT(i);
    return MP_OBJ_FROM_PTR(ids);
}
static mp_obj_t displays(void) { return identifiers(true); }
static MP_DEFINE_CONST_FUN_OBJ_0(displays_obj, displays);
static mp_obj_t touches(void) { return identifiers(false); }
static MP_DEFINE_CONST_FUN_OBJ_0(touches_obj, touches);
static const mp_rom_map_elem_t globals[] = {
    {MP_ROM_QSTR(MP_QSTR___name__), MP_ROM_QSTR(MP_QSTR_board)},
    {MP_ROM_QSTR(MP_QSTR_displays), MP_ROM_PTR(&displays_obj)},
    {MP_ROM_QSTR(MP_QSTR_touches), MP_ROM_PTR(&touches_obj)},
};
static MP_DEFINE_CONST_DICT(globals_dict, globals);
const mp_obj_module_t weird_board_module = {
    .base = {&mp_type_module}, .globals = (mp_obj_dict_t *)&globals_dict,
};
