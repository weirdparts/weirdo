#pragma once
#include "py/runtime.h"
#include "py/mphal.h"
#include "weird_hal.h"

// Native wrappers contain opaque handles, never framebuffer or peripheral pointers.
typedef struct {
    mp_obj_base_t base;
    uint32_t handle;
} weird_device_t;

extern const mp_obj_type_t weird_display_type;
extern const mp_obj_type_t weird_touch_type;
extern const mp_obj_type_t weird_pin_type;
extern const mp_obj_type_t weird_uart_type;
extern const mp_obj_type_t weird_i2c_type;
extern const mp_obj_type_t weird_spi_type;
extern const mp_obj_type_t weird_hardware_spi_type;
extern const mp_obj_type_t weird_adc_type;
extern const mp_obj_type_t weird_pwm_type;
extern const mp_obj_type_t weird_timer_type;
extern const mp_obj_type_t weird_wdt_type;
extern const mp_obj_fun_builtin_fixed_t weird_reset_obj;
extern const mp_obj_fun_builtin_fixed_t weird_reset_flags_obj;
void weird_timer_poll(void);
void weird_timer_reset(void);
extern const mp_obj_type_t weird_storage_type;
uint32_t weird_pin_id(mp_obj_t value);
extern const mp_obj_fun_builtin_var_t weird_pin_irq_obj;
void weird_pin_irq_detach(mp_obj_t pin);
void weird_pin_irq_reset(void);
void weird_pin_irq_poll(void);

void weird_check(uint32_t status);
uint32_t weird_handle(mp_obj_t obj, const mp_obj_type_t *type);
extern const mp_obj_fun_builtin_fixed_t weird_device_deinit_obj;
extern const mp_obj_fun_builtin_fixed_t weird_device_del_obj;
mp_obj_t weird_device_make_new(const mp_obj_type_t *type, size_t n_args,
    size_t n_kw, const mp_obj_t *args);
