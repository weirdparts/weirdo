// Host-only hooks. This module is never bundled with target firmware.
#include "py/runtime.h"
#include "weird_hal.h"
extern uint32_t weird_test_install(void);
extern void weird_test_gpio_interrupt(uint32_t pin);
extern void weird_pin_irq_poll(void);
extern void weird_pin_irq_reset(void);
extern void weird_timer_poll(void);
extern void weird_timer_reset(void);

static mp_obj_t fire(mp_obj_t pin) {
    weird_test_gpio_interrupt(mp_obj_get_int(pin));
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_1(fire_obj, fire);
static mp_obj_t poll(void) {
    weird_pin_irq_poll();
    weird_timer_poll();
    mp_handle_pending(true);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_0(poll_obj, poll);
static mp_obj_t advance(mp_obj_t us) {
    if (weird_delay_us(mp_obj_get_int(us)) != WEIRD_OK) mp_raise_ValueError(MP_ERROR_TEXT("clock advance failed"));
    weird_timer_poll();
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_1(advance_obj, advance);
static mp_obj_t noop(mp_obj_t arg) { return arg; }
static MP_DEFINE_CONST_FUN_OBJ_1(noop_obj, noop);
static mp_obj_t saturate(void) {
    mp_sched_lock();
    while (mp_sched_schedule(MP_OBJ_FROM_PTR(&noop_obj), mp_const_none)) {}
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_0(saturate_obj, saturate);
static mp_obj_t unlock(void) { mp_sched_unlock(); return mp_const_none; }
static MP_DEFINE_CONST_FUN_OBJ_0(unlock_obj, unlock);

static mp_obj_t install(void) {
    if (weird_test_install() != WEIRD_OK) mp_raise_ValueError(MP_ERROR_TEXT("fixture already installed"));
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_0(install_obj, install);
static mp_obj_t reset(void) {
    weird_timer_reset();
    weird_pin_irq_reset();
    if (weird_release_all() != WEIRD_OK) mp_raise_ValueError(MP_ERROR_TEXT("fixture reset failed"));
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_0(reset_obj, reset);
static const mp_rom_map_elem_t globals[] = {
    {MP_ROM_QSTR(MP_QSTR___name__), MP_ROM_QSTR(MP_QSTR__weird_fixture)},
    {MP_ROM_QSTR(MP_QSTR_install), MP_ROM_PTR(&install_obj)},
    {MP_ROM_QSTR(MP_QSTR_reset), MP_ROM_PTR(&reset_obj)},
    {MP_ROM_QSTR(MP_QSTR_fire), MP_ROM_PTR(&fire_obj)},
    {MP_ROM_QSTR(MP_QSTR_poll), MP_ROM_PTR(&poll_obj)},
    {MP_ROM_QSTR(MP_QSTR_advance), MP_ROM_PTR(&advance_obj)},
    {MP_ROM_QSTR(MP_QSTR_saturate), MP_ROM_PTR(&saturate_obj)},
    {MP_ROM_QSTR(MP_QSTR_unlock), MP_ROM_PTR(&unlock_obj)},
};
static MP_DEFINE_CONST_DICT(globals_dict, globals);
const mp_obj_module_t fixture_module = {
    .base = {&mp_type_module}, .globals = (mp_obj_dict_t *)&globals_dict,
};
MP_REGISTER_MODULE(MP_QSTR__weird_fixture, fixture_module);
