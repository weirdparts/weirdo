#include "device.h"
#include "py/gc.h"
static bool sweeping_vm;

// Keep hardware owners alive while upstream file finalizers flush pending data.
// The Rust runtime revokes all handles after this final sweep returns.
void weird_micropython_sweep_all(void) {
#ifndef WEIRD_DIRETTA
    weird_timer_reset();
    weird_pin_irq_reset();
#endif
    sweeping_vm = true;
    gc_sweep_all();
    sweeping_vm = false;
}

#if !MICROPY_ENABLE_FINALISER
#error "Weird device ownership requires MicroPython GC finalisers"
#endif

#ifndef WEIRD_DIRETTA
mp_obj_t weird_device_make_new(const mp_obj_type_t *type, size_t n_args,
    size_t n_kw, const mp_obj_t *args) {
    mp_arg_check_num(n_args, n_kw, 1, 1, false);
    mp_int_t index = mp_obj_get_int(args[0]);
    bool display = type == &weird_display_type;
    WeirdResult count = display ? weird_display_count() : weird_touch_count();
    weird_check(count.status);
    if (index < 0 || (mp_uint_t)index >= count.value) {
        mp_raise_ValueError(MP_ERROR_TEXT("device index unavailable"));
    }
    // Allocate before acquiring the handle. If an interrupt is pending after
    // acquisition, GC can release the otherwise unreachable owner.
    weird_device_t *self = mp_obj_malloc_with_finaliser(weird_device_t, type);
    self->handle = 0;
    WeirdResult opened = display ? weird_display_open(index) : weird_touch_open(index);
    if (opened.status == WEIRD_OK) self->handle = opened.value;
    weird_check(opened.status);
    return MP_OBJ_FROM_PTR(self);
}

static weird_device_t *device(mp_obj_t obj) {
    if (!mp_obj_is_type(obj, &weird_display_type) && !mp_obj_is_type(obj, &weird_touch_type)
        && !mp_obj_is_type(obj, &weird_pin_type) && !mp_obj_is_type(obj, &weird_uart_type)
        && !mp_obj_is_type(obj, &weird_i2c_type) && !mp_obj_is_type(obj, &weird_spi_type)
        && !mp_obj_is_type(obj, &weird_storage_type)
        && !mp_obj_is_type(obj, &weird_hardware_spi_type)
        && !mp_obj_is_type(obj, &weird_adc_type) && !mp_obj_is_type(obj, &weird_pwm_type)
        && !mp_obj_is_type(obj, &weird_wdt_type)) {
        mp_raise_TypeError(MP_ERROR_TEXT("expected a device"));
    }
#else
static weird_device_t *device(mp_obj_t obj) {
    if (!mp_obj_is_type(obj, &weird_pin_type)) mp_raise_TypeError(MP_ERROR_TEXT("expected Pin"));
#endif
    return MP_OBJ_TO_PTR(obj);
}
static mp_obj_t deinit(mp_obj_t obj) {
    weird_device_t *self = device(obj);
#ifndef WEIRD_DIRETTA
    if (mp_obj_is_type(obj, &weird_pin_type)) weird_pin_irq_detach(obj);
#endif
    if (self->handle != 0) {
        uint32_t status = weird_close(self->handle);
        if (status != WEIRD_BUSY) self->handle = 0;
        weird_check(status);
    }
    return mp_const_none;
}
MP_DEFINE_CONST_FUN_OBJ_1(weird_device_deinit_obj, deinit);

static mp_obj_t finalize(mp_obj_t obj) {
    weird_device_t *self = device(obj);
    if (sweeping_vm) return mp_const_none;
#ifndef WEIRD_DIRETTA
    if (mp_obj_is_type(obj, &weird_pin_type)) weird_pin_irq_detach(obj);
#endif
    if (self->handle != 0) {
        // No allocation, event dispatch or exception from a GC callback.
        // Generation checks prevent old objects from closing a later owner.
        (void)weird_close(self->handle);
        self->handle = 0;
    }
    return mp_const_none;
}
MP_DEFINE_CONST_FUN_OBJ_1(weird_device_del_obj, finalize);

void weird_check(uint32_t status) {
    // Every Rust call has returned before an exception can unwind C frames.
    mp_event_handle_nowait();
    if (status != WEIRD_OK) {
        mp_raise_msg_varg(&mp_type_RuntimeError, MP_ERROR_TEXT("weird HAL status %u"), status);
    }
}
uint32_t weird_handle(mp_obj_t obj, const mp_obj_type_t *type) {
    if (!mp_obj_is_type(obj, type)) mp_raise_TypeError(MP_ERROR_TEXT("wrong device type"));
    weird_device_t *self = MP_OBJ_TO_PTR(obj);
    if (self->handle == 0) mp_raise_ValueError(MP_ERROR_TEXT("device is deinitialized"));
    return self->handle;
}
