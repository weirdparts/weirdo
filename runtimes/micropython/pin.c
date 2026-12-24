#include "device.h"
#include "py/builtin.h"
#include "py/objstr.h"
#ifdef WEIRD_DIRETTA
#include "extmod/modmachine.h"
// The linker sets each of these to its driver, or to weird_machine_missing when
// the circuit doesn't connect one, which leaves that driver out of the program.
// python_links in weird-board-config lists them.
extern const mp_obj_type_t weird_machine_uart, weird_machine_i2c, weird_machine_spi,
    weird_machine_adc, weird_machine_pwm, weird_machine_can;
extern const mp_obj_fun_builtin_var_t weird_machine_irq;
static mp_obj_t missing(size_t n, const mp_obj_t *args, mp_map_t *kw) {
    mp_raise_ValueError(MP_ERROR_TEXT("add a core for this to weird.toml"));
}
MP_DEFINE_CONST_FUN_OBJ_KW(weird_machine_missing, 0, missing);
void weird_irq_missing(void) {}
#else
#define weird_machine_irq weird_pin_irq_obj
#endif

uint32_t weird_pin_id(mp_obj_t value) {
    if (mp_obj_is_str(value)) {
        size_t len;
        const char *s = mp_obj_str_get_data(value, &len);
#ifdef WEIRD_DIRETTA
        if ((len == 3 || len == 4) && s[0] == 'I' && s[1] == 'O') {
            unsigned pad = 0;
            for (size_t i = 2; i < len; ++i) {
                if (s[i] < '0' || s[i] > '9') goto invalid;
                pad = pad * 10 + s[i] - '0';
            }
            if (pad < 32) return pad;
        }
        if (len == 5 && !memcmp(s, "U0_TX", 5)) return 20;
        if (len == 5 && !memcmp(s, "U0_RX", 5)) return 21;
#else
        if (len >= 3 && len <= 4 && s[0] == 'P' && s[1] >= 'A' && s[1] <= 'E') {
            unsigned pad = 0;
            for (size_t i = 2; i < len; ++i) {
                if (s[i] < '0' || s[i] > '9') goto invalid;
                pad = pad * 10 + s[i] - '0';
            }
            if (pad < 32) return (s[1] - 'A') * 32 + pad;
        }
#endif
    } else {
        mp_int_t id = mp_obj_get_int(value);
        if (id >= 0 && id < 160) return id;
    }
invalid:
    mp_raise_ValueError(MP_ERROR_TEXT("invalid pin ID"));
}

static mp_obj_t make_new(const mp_obj_type_t *type, size_t n_args,
    size_t n_kw, const mp_obj_t *args) {
    enum { ARG_id, ARG_mode, ARG_pull, ARG_value };
    static const mp_arg_t allowed[] = {
        {MP_QSTR_id, MP_ARG_REQUIRED | MP_ARG_OBJ, {.u_obj = MP_OBJ_NULL}},
        {MP_QSTR_mode, MP_ARG_INT, {.u_int = 0}},
        {MP_QSTR_pull, MP_ARG_OBJ, {.u_obj = mp_const_none}},
        {MP_QSTR_value, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 0}},
    };
    mp_arg_val_t parsed[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all_kw_array(n_args, n_kw, args, MP_ARRAY_SIZE(allowed), allowed, parsed);
    uint32_t id = weird_pin_id(parsed[ARG_id].u_obj);
    mp_int_t mode = parsed[ARG_mode].u_int;
    mp_int_t pull = parsed[ARG_pull].u_obj == mp_const_none ? 0 : mp_obj_get_int(parsed[ARG_pull].u_obj);
    mp_int_t initial = parsed[ARG_value].u_int;
    if ((mode != 0 && mode != 1) || pull < 0 || pull > 2 || (mode == 1 && pull != 0)
        || initial < 0 || initial > 1) mp_raise_ValueError(MP_ERROR_TEXT("unsupported pin configuration"));
    weird_device_t *self = mp_obj_malloc_with_finaliser(weird_device_t, type);
    self->handle = 0;
    WeirdResult opened = weird_gpio_open(id, mode == 1 ? WEIRD_OUTPUT : pull, initial);
    if (opened.status == WEIRD_OK) self->handle = opened.value;
    weird_check(opened.status);
    return MP_OBJ_FROM_PTR(self);
}

static mp_obj_t value(size_t n, const mp_obj_t *args) {
    uint32_t handle = weird_handle(args[0], &weird_pin_type);
    if (n == 1) {
        WeirdResult result = weird_gpio_read(handle);
        weird_check(result.status);
        return MP_OBJ_NEW_SMALL_INT(result.value);
    }
    weird_check(weird_gpio_write(handle, mp_obj_is_true(args[1])));
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(value_obj, 1, 2, value);
static mp_obj_t call(mp_obj_t self, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    mp_arg_check_num(n_args, n_kw, 0, 1, false);
    mp_obj_t values[] = {self, n_args ? args[0] : mp_const_none};
    return value(n_args + 1, values);
}
static mp_obj_t on(mp_obj_t self) {
    weird_check(weird_gpio_write(weird_handle(self, &weird_pin_type), 1));
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_1(on_obj, on);
static mp_obj_t off(mp_obj_t self) {
    weird_check(weird_gpio_write(weird_handle(self, &weird_pin_type), 0));
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_1(off_obj, off);
static const mp_rom_map_elem_t methods[] = {
    {MP_ROM_QSTR(MP_QSTR_IN), MP_ROM_INT(0)},
    {MP_ROM_QSTR(MP_QSTR_OUT), MP_ROM_INT(1)},
#ifndef WEIRD_DIRETTA
    {MP_ROM_QSTR(MP_QSTR_PULL_UP), MP_ROM_INT(1)},
    {MP_ROM_QSTR(MP_QSTR_PULL_DOWN), MP_ROM_INT(2)},
#endif
    {MP_ROM_QSTR(MP_QSTR_IRQ_RISING), MP_ROM_INT(1)},
    {MP_ROM_QSTR(MP_QSTR_IRQ_FALLING), MP_ROM_INT(2)},
    {MP_ROM_QSTR(MP_QSTR_irq), MP_ROM_PTR(&weird_machine_irq)},
    {MP_ROM_QSTR(MP_QSTR_value), MP_ROM_PTR(&value_obj)},
    {MP_ROM_QSTR(MP_QSTR_on), MP_ROM_PTR(&on_obj)},
    {MP_ROM_QSTR(MP_QSTR_off), MP_ROM_PTR(&off_obj)},
    {MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&weird_device_deinit_obj)},
    {MP_ROM_QSTR(MP_QSTR___del__), MP_ROM_PTR(&weird_device_del_obj)},
};
static MP_DEFINE_CONST_DICT(methods_dict, methods);
MP_DEFINE_CONST_OBJ_TYPE(weird_pin_type, MP_QSTR_Pin, MP_TYPE_FLAG_NONE,
    make_new, make_new, call, call, locals_dict, &methods_dict);
static const mp_rom_map_elem_t globals[] = {
    {MP_ROM_QSTR(MP_QSTR___name__), MP_ROM_QSTR(MP_QSTR_machine)},
    {MP_ROM_QSTR(MP_QSTR_Pin), MP_ROM_PTR(&weird_pin_type)},
#ifndef WEIRD_DIRETTA
    {MP_ROM_QSTR(MP_QSTR_UART), MP_ROM_PTR(&weird_uart_type)},
    {MP_ROM_QSTR(MP_QSTR_I2C), MP_ROM_PTR(&weird_i2c_type)},
    {MP_ROM_QSTR(MP_QSTR_SoftSPI), MP_ROM_PTR(&weird_spi_type)},
    {MP_ROM_QSTR(MP_QSTR_SPI), MP_ROM_PTR(&weird_hardware_spi_type)},
    {MP_ROM_QSTR(MP_QSTR_ADC), MP_ROM_PTR(&weird_adc_type)},
    {MP_ROM_QSTR(MP_QSTR_PWM), MP_ROM_PTR(&weird_pwm_type)},
    {MP_ROM_QSTR(MP_QSTR_Timer), MP_ROM_PTR(&weird_timer_type)},
    {MP_ROM_QSTR(MP_QSTR_WDT), MP_ROM_PTR(&weird_wdt_type)},
    {MP_ROM_QSTR(MP_QSTR_reset), MP_ROM_PTR(&weird_reset_obj)},
    {MP_ROM_QSTR(MP_QSTR_reset_flags), MP_ROM_PTR(&weird_reset_flags_obj)},
#else
    {MP_ROM_QSTR(MP_QSTR_UART), MP_ROM_PTR(&weird_machine_uart)},
    {MP_ROM_QSTR(MP_QSTR_I2C), MP_ROM_PTR(&weird_machine_i2c)},
    {MP_ROM_QSTR(MP_QSTR_SPI), MP_ROM_PTR(&weird_machine_spi)},
    {MP_ROM_QSTR(MP_QSTR_ADC), MP_ROM_PTR(&weird_machine_adc)},
    {MP_ROM_QSTR(MP_QSTR_PWM), MP_ROM_PTR(&weird_machine_pwm)},
    {MP_ROM_QSTR(MP_QSTR_CAN), MP_ROM_PTR(&weird_machine_can)},
    {MP_ROM_QSTR(MP_QSTR_mem8), MP_ROM_PTR(&machine_mem8_obj)},
    {MP_ROM_QSTR(MP_QSTR_mem16), MP_ROM_PTR(&machine_mem16_obj)},
    {MP_ROM_QSTR(MP_QSTR_mem32), MP_ROM_PTR(&machine_mem32_obj)},
#endif
    {MP_ROM_QSTR(MP_QSTR_soft_reset), MP_ROM_PTR(&mp_sys_exit_obj)},
};
static MP_DEFINE_CONST_DICT(globals_dict, globals);
const mp_obj_module_t weird_machine_module = {
    .base = {&mp_type_module}, .globals = (mp_obj_dict_t *)&globals_dict,
};
MP_REGISTER_MODULE(MP_QSTR_machine, weird_machine_module);
