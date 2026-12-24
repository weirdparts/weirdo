#include "device.h"
WEIRD_DRIVER_CODE(adc)

static mp_obj_t adc_make_new(const mp_obj_type_t *type, size_t n, size_t nkw, const mp_obj_t *args) {
    mp_arg_check_num(n, nkw, 1, 1, false);
    uint32_t pin = weird_pin_id(args[0]);
    weird_device_t *self = mp_obj_malloc_with_finaliser(weird_device_t, type);
    self->handle = 0;
    WeirdResult r = weird_adc_open(pin);
    if (r.status == WEIRD_OK) self->handle = r.value;
    weird_check(r.status);
    return MP_OBJ_FROM_PTR(self);
}
static mp_obj_t adc_read(mp_obj_t obj) {
    WeirdResult r = weird_adc_read(weird_handle(obj, &weird_adc_type));
    weird_check(r.status);
    // D121 returns 12-bit raw counts. Replicate the high bits for full-scale
    // normalization; this adds no physical precision or calibration.
    return mp_obj_new_int_from_uint((r.value << 4) | (r.value >> 8));
}
static MP_DEFINE_CONST_FUN_OBJ_1(adc_read_obj, adc_read);
static const mp_rom_map_elem_t adc_methods[] = {
    {MP_ROM_QSTR(MP_QSTR_read_u16), MP_ROM_PTR(&adc_read_obj)},
    {MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&weird_device_deinit_obj)},
    {MP_ROM_QSTR(MP_QSTR___del__), MP_ROM_PTR(&weird_device_del_obj)},
};
static MP_DEFINE_CONST_DICT(adc_dict, adc_methods);
MP_DEFINE_CONST_OBJ_TYPE(weird_adc_type, MP_QSTR_ADC, MP_TYPE_FLAG_NONE,
    make_new, adc_make_new, locals_dict, &adc_dict);

WEIRD_DRIVER_CODE(pwm)
typedef struct {
    weird_device_t device;
    uint32_t hz;
    uint16_t duty;
} pwm_t;

static void configure(pwm_t *self, size_t n, const mp_obj_t *args, mp_map_t *kw) {
    enum { FREQ, DUTY, NS };
    static const mp_arg_t allowed[] = {
        {MP_QSTR_freq, MP_ARG_KW_ONLY | MP_ARG_OBJ, {.u_obj = MP_OBJ_NULL}},
        {MP_QSTR_duty_u16, MP_ARG_KW_ONLY | MP_ARG_OBJ, {.u_obj = MP_OBJ_NULL}},
        {MP_QSTR_duty_ns, MP_ARG_KW_ONLY | MP_ARG_OBJ, {.u_obj = MP_OBJ_NULL}},
    };
    mp_arg_val_t p[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all(n, args, kw, MP_ARRAY_SIZE(allowed), allowed, p);
    if (p[DUTY].u_obj != MP_OBJ_NULL && p[NS].u_obj != MP_OBJ_NULL)
        mp_raise_ValueError(MP_ERROR_TEXT("specify one duty representation"));
    mp_int_t hz = p[FREQ].u_obj == MP_OBJ_NULL ? self->hz : mp_obj_get_int(p[FREQ].u_obj);
    mp_int_t duty = p[DUTY].u_obj == MP_OBJ_NULL ? self->duty : mp_obj_get_int(p[DUTY].u_obj);
    mp_int_t ns = p[NS].u_obj == MP_OBJ_NULL ? -1 : mp_obj_get_int(p[NS].u_obj);
    if (hz <= 0 || duty < 0 || duty > 65535 || (p[NS].u_obj != MP_OBJ_NULL &&
        (ns < 0 || (uint64_t)ns * hz > 1000000000)))
        mp_raise_ValueError(MP_ERROR_TEXT("invalid PWM frequency or duty"));
    uint32_t handle = weird_handle(MP_OBJ_FROM_PTR(self), &weird_pwm_type);
    if ((uint32_t)hz != self->hz) {
        WeirdResult r = weird_pwm_set_frequency(handle, hz);
        // Commit adapter state before event dispatch can raise KeyboardInterrupt.
        if (r.status == WEIRD_OK) self->hz = r.value;
        weird_check(r.status);
    }
    if (ns >= 0) duty = ((uint64_t)ns * self->hz * 65535) / 1000000000;
    uint32_t status = weird_pwm_write(handle, duty);
    if (status == WEIRD_OK) self->duty = duty;
    weird_check(status);
}
static mp_obj_t pwm_make_new(const mp_obj_type_t *type, size_t n, size_t nkw, const mp_obj_t *args) {
    mp_arg_check_num(n, nkw, 1, 1, true);
    uint32_t pin = weird_pin_id(args[0]);
    pwm_t *self = mp_obj_malloc_with_finaliser(pwm_t, type);
    self->device.handle = 0;
    self->hz = 1000;
    self->duty = 0;
    // Constructor failures explicitly close the partial owner, including an
    // invalid keyword or a pending KeyboardInterrupt during configuration.
    mp_map_t kw;
    mp_map_init_fixed_table(&kw, nkw, args + n);
    nlr_buf_t nlr;
    if (nlr_push(&nlr) == 0) {
        WeirdResult r = weird_pwm_open(pin, self->hz);
        if (r.status == WEIRD_OK) self->device.handle = r.value;
        weird_check(r.status);
        r = weird_pwm_frequency(self->device.handle);
        if (r.status == WEIRD_OK) self->hz = r.value;
        weird_check(r.status);
        configure(self, 0, NULL, &kw);
        nlr_pop();
    } else {
        if (self->device.handle) (void)weird_close(self->device.handle);
        self->device.handle = 0;
        nlr_raise(nlr.ret_val);
    }
    return MP_OBJ_FROM_PTR(self);
}
static mp_obj_t pwm_init(size_t n, const mp_obj_t *args, mp_map_t *kw) {
    configure(MP_OBJ_TO_PTR(args[0]), n - 1, args + 1, kw);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_KW(init_obj, 1, pwm_init);
static mp_obj_t setting(size_t n, const mp_obj_t *args, qstr name) {
    pwm_t *self = MP_OBJ_TO_PTR(args[0]);
    (void)weird_handle(args[0], &weird_pwm_type);
    if (n == 2) {
        mp_obj_t pair[] = {MP_OBJ_NEW_QSTR(name), args[1]};
        mp_map_t kw;
        mp_map_init_fixed_table(&kw, 1, pair);
        configure(self, 0, NULL, &kw);
        return mp_const_none;
    }
    uint32_t value = name == MP_QSTR_freq ? self->hz : self->duty;
    if (name == MP_QSTR_duty_ns) value = (uint64_t)self->duty * 1000000000 / ((uint64_t)65535 * self->hz);
    return mp_obj_new_int_from_uint(value);
}
static mp_obj_t freq(size_t n, const mp_obj_t *args) { return setting(n, args, MP_QSTR_freq); }
static mp_obj_t duty(size_t n, const mp_obj_t *args) { return setting(n, args, MP_QSTR_duty_u16); }
static mp_obj_t ns(size_t n, const mp_obj_t *args) { return setting(n, args, MP_QSTR_duty_ns); }
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(freq_obj, 1, 2, freq);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(duty_obj, 1, 2, duty);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(ns_obj, 1, 2, ns);
static const mp_rom_map_elem_t pwm_methods[] = {
    {MP_ROM_QSTR(MP_QSTR_init), MP_ROM_PTR(&init_obj)},
    {MP_ROM_QSTR(MP_QSTR_freq), MP_ROM_PTR(&freq_obj)},
    {MP_ROM_QSTR(MP_QSTR_duty_u16), MP_ROM_PTR(&duty_obj)},
    {MP_ROM_QSTR(MP_QSTR_duty_ns), MP_ROM_PTR(&ns_obj)},
    {MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&weird_device_deinit_obj)},
    {MP_ROM_QSTR(MP_QSTR___del__), MP_ROM_PTR(&weird_device_del_obj)},
};
static MP_DEFINE_CONST_DICT(pwm_dict, pwm_methods);
MP_DEFINE_CONST_OBJ_TYPE(weird_pwm_type, MP_QSTR_PWM, MP_TYPE_FLAG_NONE,
    make_new, pwm_make_new, locals_dict, &pwm_dict);
