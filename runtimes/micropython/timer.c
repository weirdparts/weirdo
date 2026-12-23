// Upstream softtimer owns ordering/wraparound. The HAL supplies the monotonic
// hardware counter. Dispatch stays in the VM and cannot unwind through Rust.
#include "device.h"
#include "py/mperrno.h"
#include "shared/runtime/softtimer.h"

#define TIMER_SLOTS 16
MP_REGISTER_ROOT_POINTER(mp_obj_t weird_timers[16]);
static bool scheduled;
static uint32_t next_ms;

typedef struct {
    soft_timer_entry_t entry;
    mp_obj_t owner, callback;
    uint8_t slot;
    bool active, pending, queued, linked;
} registration_t;
typedef struct { mp_obj_base_t base; registration_t *registration; } weird_timer_obj_t;
extern const mp_obj_type_t weird_timer_type;

uint32_t soft_timer_get_ms(void) { return (uint32_t)(weird_time_now().micros / 1000); }
void soft_timer_schedule_at_ms(uint32_t ticks) { next_ms = ticks; scheduled = true; }
static void detach(registration_t *r) {
    if (r == NULL || !r->active) return;
    if (r->linked) soft_timer_remove(&r->entry);
    r->active = r->pending = r->linked = false;
    MP_STATE_VM(weird_timers)[r->slot] = MP_OBJ_NULL;
}
static void expired(soft_timer_entry_t *entry) {
    registration_t *r = (registration_t *)entry;
    r->pending = true;
    r->linked = entry->mode == SOFT_TIMER_MODE_PERIODIC;
    // Skip missed periods instead of filling the scheduler after a long native
    // operation. The upstream handler adds delta_ms after this callback.
    if (r->linked) entry->expiry_ms = soft_timer_get_ms();
}
static mp_obj_t dispatch(mp_obj_t value) {
    registration_t *r = MP_OBJ_TO_PTR(value);
    r->queued = false;
    if (r->active) {
        if (r->entry.mode == SOFT_TIMER_MODE_ONE_SHOT) detach(r);
        mp_call_function_1(r->callback, r->owner);
    }
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_1(dispatch_obj, dispatch);
void weird_timer_poll(void) {
    if (scheduled && soft_timer_ticks_diff(soft_timer_get_ms(), next_ms) >= 0) {
        scheduled = false;
        soft_timer_handler();
    }
    for (unsigned i = 0; i < TIMER_SLOTS; ++i) {
        mp_obj_t value = MP_STATE_VM(weird_timers)[i];
        if (value == MP_OBJ_NULL) continue;
        registration_t *r = MP_OBJ_TO_PTR(value);
        if (r->pending && !r->queued && mp_sched_schedule(MP_OBJ_FROM_PTR(&dispatch_obj), value)) {
            r->pending = false;
            r->queued = true;
        }
    }
}
void weird_timer_reset(void) {
    for (unsigned i = 0; i < TIMER_SLOTS; ++i) {
        mp_obj_t r = MP_STATE_VM(weird_timers)[i];
        if (r != MP_OBJ_NULL) detach(MP_OBJ_TO_PTR(r));
    }
    soft_timer_deinit();
    scheduled = false;
}
static mp_obj_t init(size_t n_args, const mp_obj_t *args, mp_map_t *kw) {
    if (!mp_obj_is_type(args[0], &weird_timer_type)) mp_raise_TypeError(MP_ERROR_TEXT("expected Timer"));
    enum { MODE, CALLBACK, PERIOD, FREQ, HARD };
    static const mp_arg_t allowed[] = {
        {MP_QSTR_mode, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = SOFT_TIMER_MODE_PERIODIC}},
        {MP_QSTR_callback, MP_ARG_KW_ONLY | MP_ARG_OBJ, {.u_obj = MP_OBJ_NULL}},
        {MP_QSTR_period, MP_ARG_KW_ONLY | MP_ARG_INT, {.u_int = 1000}},
        {MP_QSTR_freq, MP_ARG_KW_ONLY | MP_ARG_OBJ, {.u_obj = mp_const_none}},
        {MP_QSTR_hard, MP_ARG_KW_ONLY | MP_ARG_BOOL, {.u_bool = false}},
    };
    mp_arg_val_t p[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all(n_args - 1, args + 1, kw, MP_ARRAY_SIZE(allowed), allowed, p);
    weird_timer_obj_t *self = MP_OBJ_TO_PTR(args[0]);
    if (p[CALLBACK].u_obj == MP_OBJ_NULL)
        p[CALLBACK].u_obj = self->registration == NULL ? mp_const_none : self->registration->callback;
    mp_int_t period = p[PERIOD].u_int;
    if (p[FREQ].u_obj != mp_const_none) {
        mp_int_t frequency = mp_obj_get_int(p[FREQ].u_obj);
        if (frequency < 1 || frequency > 1000) mp_raise_ValueError(MP_ERROR_TEXT("freq must be 1..1000 Hz"));
        period = 1000 / frequency;
    }
    if (p[HARD].u_bool || period < 1 || period >= 0x40000000 ||
        (p[MODE].u_int != SOFT_TIMER_MODE_ONE_SHOT && p[MODE].u_int != SOFT_TIMER_MODE_PERIODIC))
        mp_raise_ValueError(MP_ERROR_TEXT("invalid soft timer mode/period; hard callbacks unsupported"));
    if (p[CALLBACK].u_obj != mp_const_none && !mp_obj_is_callable(p[CALLBACK].u_obj))
        mp_raise_TypeError(MP_ERROR_TEXT("callback must be callable"));
    // Allocate a distinct registration so queued old callbacks cannot invoke a
    // replacement handler after deinit/init or a collected timer's slot reuse.
    registration_t *r = m_new0(registration_t, 1);
    int slot = -1;
    for (unsigned i = 0; i < TIMER_SLOTS; ++i)
        if (MP_STATE_VM(weird_timers)[i] == MP_OBJ_NULL ||
            MP_STATE_VM(weird_timers)[i] == MP_OBJ_FROM_PTR(self->registration)) { slot = i; break; }
    if (slot < 0) mp_raise_OSError(MP_ENOMEM);
    detach(self->registration);
    self->registration = r;
    r->callback = p[CALLBACK].u_obj;
    if (p[CALLBACK].u_obj == mp_const_none) return mp_const_none;
    r->owner = args[0]; r->callback = p[CALLBACK].u_obj; r->slot = slot;
    r->active = r->linked = true;
    soft_timer_static_init(&r->entry, p[MODE].u_int, period, expired);
    r->entry.flags = SOFT_TIMER_FLAG_GC_ALLOCATED;
    MP_STATE_VM(weird_timers)[slot] = MP_OBJ_FROM_PTR(r);
    soft_timer_insert(&r->entry, period);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_KW(init_obj, 1, init);
static mp_obj_t make_new(const mp_obj_type_t *type, size_t n, size_t k, const mp_obj_t *args) {
    mp_arg_check_num(n, k, 0, 1, true);
    if (n && mp_obj_get_int(args[0]) != -1) mp_raise_ValueError(MP_ERROR_TEXT("only virtual Timer(-1) is supported"));
    weird_timer_obj_t *self = mp_obj_malloc(weird_timer_obj_t, type);
    self->registration = NULL;
    if (k) {
        mp_map_t kw;
        mp_map_init_fixed_table(&kw, k, args + n);
        mp_obj_t obj = MP_OBJ_FROM_PTR(self);
        init(1, &obj, &kw);
    }
    return MP_OBJ_FROM_PTR(self);
}
static mp_obj_t deinit(mp_obj_t self) {
    if (!mp_obj_is_type(self, &weird_timer_type)) mp_raise_TypeError(MP_ERROR_TEXT("expected Timer"));
    detach(((weird_timer_obj_t *)MP_OBJ_TO_PTR(self))->registration);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_1(deinit_obj, deinit);
static const mp_rom_map_elem_t methods[] = {
    {MP_ROM_QSTR(MP_QSTR_init), MP_ROM_PTR(&init_obj)},
    {MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&deinit_obj)},
    {MP_ROM_QSTR(MP_QSTR_ONE_SHOT), MP_ROM_INT(SOFT_TIMER_MODE_ONE_SHOT)},
    {MP_ROM_QSTR(MP_QSTR_PERIODIC), MP_ROM_INT(SOFT_TIMER_MODE_PERIODIC)},
};
static MP_DEFINE_CONST_DICT(methods_dict, methods);
MP_DEFINE_CONST_OBJ_TYPE(weird_timer_type, MP_QSTR_Timer, MP_TYPE_FLAG_NONE,
    make_new, make_new, locals_dict, &methods_dict);
