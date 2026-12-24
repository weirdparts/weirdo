// ISR-to-VM bridge. Upstream owns the IRQ object API and scheduled dispatch;
// Rust owns registers and interrupt routing. No Python runs on a Rust frame.
#include "device.h"
#include "shared/runtime/mpirq.h"
WEIRD_DRIVER_CODE(irq)

#define IRQ_SLOTS 16
MP_REGISTER_ROOT_POINTER(mp_obj_t weird_pin_irqs[16]);
static volatile uint8_t pending[IRQ_SLOTS];

typedef struct {
    mp_irq_obj_t irq;
    mp_obj_t pin, handler;
    uint8_t slot, trigger, flags;
    bool active;
} pin_irq_t;

static uint32_t trigger_tag(mp_uint_t trigger) {
    if (trigger == 1) return 1;
    if (trigger == 2) return 0;
    if (trigger == 3) return 4;
    mp_raise_ValueError(MP_ERROR_TEXT("only rising/falling edge IRQs are supported"));
}
static void on_interrupt(size_t slot) {
    // Sole non-nesting hart; foreground reads/clears with IRQs disabled.
    pending[slot] = 1;
}
static void detach(pin_irq_t *irq) {
    if (!irq->active) return;
    weird_device_t *pin = MP_OBJ_TO_PTR(irq->pin);
    (void)weird_gpio_irq(pin->handle, 0, NULL, 0);
    irq->active = false;
    irq->trigger = 0;
    pending[irq->slot] = 0;
    MP_STATE_VM(weird_pin_irqs)[irq->slot] = MP_OBJ_NULL;
}
void weird_pin_irq_detach(mp_obj_t pin) {
    for (unsigned i = 0; i < IRQ_SLOTS; ++i) {
        mp_obj_t root = MP_STATE_VM(weird_pin_irqs)[i];
        if (root != MP_OBJ_NULL) {
            pin_irq_t *irq = MP_OBJ_TO_PTR(root);
            if (irq->pin == pin) detach(irq);
        }
    }
}
void weird_pin_irq_reset(void) {
    for (unsigned i = 0; i < IRQ_SLOTS; ++i) {
        mp_obj_t root = MP_STATE_VM(weird_pin_irqs)[i];
        if (root != MP_OBJ_NULL) detach(MP_OBJ_TO_PTR(root));
        pending[i] = 0;
    }
}
static mp_obj_t dispatch(mp_obj_t obj) {
    pin_irq_t *irq = MP_OBJ_TO_PTR(obj);
    // A queued event keeps its original registration alive. Detach/re-register
    // cannot redirect an old event to a new handler or a recycled HAL handle.
    if (irq->active) mp_call_function_1(irq->handler, irq->pin);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_1(dispatch_obj, dispatch);
void weird_pin_irq_poll(void) {
    for (unsigned i = 0; i < IRQ_SLOTS; ++i) {
        if (!pending[i]) continue;
        WeirdResult mask = weird_interrupts_set(0);
        if (mask.status != WEIRD_OK) return;
        pending[i] = 0;
        (void)weird_interrupts_set(mask.value);
        mp_obj_t root = MP_STATE_VM(weird_pin_irqs)[i];
        if (root == MP_OBJ_NULL) continue;
        pin_irq_t *irq = MP_OBJ_TO_PTR(root);
        irq->flags = irq->trigger; // both-edge mode reports its configured mask
        if (!mp_sched_schedule(MP_OBJ_FROM_PTR(&dispatch_obj), root)) pending[i] = 1;
    }
}
static mp_uint_t set_trigger(mp_obj_t obj, mp_uint_t trigger) {
    pin_irq_t *irq = MP_OBJ_TO_PTR(obj);
    if (!trigger) { detach(irq); return 0; }
    uint32_t tag = trigger_tag(trigger);
    if (!irq->active) mp_raise_ValueError(MP_ERROR_TEXT("IRQ is detached"));
    uint32_t status = weird_gpio_irq(weird_handle(irq->pin, &weird_pin_type), tag, on_interrupt, irq->slot);
    if (status == WEIRD_OK) irq->trigger = trigger;
    weird_check(status);
    return 0;
}
static mp_uint_t info(mp_obj_t obj, mp_uint_t kind) {
    pin_irq_t *irq = MP_OBJ_TO_PTR(obj);
    return kind == MP_IRQ_INFO_FLAGS ? irq->flags : irq->trigger;
}
static const mp_irq_methods_t irq_methods = {.trigger = set_trigger, .info = info};
static mp_obj_t pin_irq(size_t n, const mp_obj_t *args, mp_map_t *kw) {
    enum { HANDLER, TRIGGER, HARD };
    static const mp_arg_t allowed[] = {
        {MP_QSTR_handler, MP_ARG_OBJ, {.u_obj = mp_const_none}},
        {MP_QSTR_trigger, MP_ARG_INT, {.u_int = 3}},
        {MP_QSTR_hard, MP_ARG_KW_ONLY | MP_ARG_BOOL, {.u_bool = false}},
    };
    mp_arg_val_t p[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all(n - 1, args + 1, kw, MP_ARRAY_SIZE(allowed), allowed, p);
    uint32_t handle = weird_handle(args[0], &weird_pin_type);
    if (p[HARD].u_bool) mp_raise_ValueError(MP_ERROR_TEXT("hard Python IRQs are unsupported"));
    if (p[HANDLER].u_obj == mp_const_none) { weird_pin_irq_detach(args[0]); return mp_const_none; }
    if (!mp_obj_is_callable(p[HANDLER].u_obj)) mp_raise_TypeError(MP_ERROR_TEXT("IRQ handler must be callable"));
    uint32_t tag = trigger_tag(p[TRIGGER].u_int);
    unsigned slot;
    for (slot = 0; slot < IRQ_SLOTS; ++slot) {
        mp_obj_t root = MP_STATE_VM(weird_pin_irqs)[slot];
        if (root == MP_OBJ_NULL || ((pin_irq_t *)MP_OBJ_TO_PTR(root))->pin == args[0]) break;
    }
    if (slot == IRQ_SLOTS) mp_raise_msg(&mp_type_RuntimeError, MP_ERROR_TEXT("no IRQ slot"));
    pin_irq_t *irq = m_new0(pin_irq_t, 1);
    mp_irq_init(&irq->irq, &irq_methods, MP_OBJ_FROM_PTR(irq));
    irq->irq.handler = MP_OBJ_FROM_PTR(&dispatch_obj);
    irq->pin = args[0];
    irq->handler = p[HANDLER].u_obj;
    irq->slot = slot;
    irq->trigger = p[TRIGGER].u_int;
    // Register before replacing roots; the ISR only writes a numeric slot.
    WeirdResult mask = weird_interrupts_set(0);
    if (mask.status != WEIRD_OK) weird_check(mask.status);
    uint32_t status = weird_gpio_irq(handle, tag, on_interrupt, slot);
    if (status == WEIRD_OK) {
        mp_obj_t old = MP_STATE_VM(weird_pin_irqs)[slot];
        if (old != MP_OBJ_NULL) ((pin_irq_t *)MP_OBJ_TO_PTR(old))->active = false;
        irq->active = true;
        pending[slot] = 0;
        MP_STATE_VM(weird_pin_irqs)[slot] = MP_OBJ_FROM_PTR(irq);
    }
    (void)weird_interrupts_set(mask.value);
    weird_check(status);
    return MP_OBJ_FROM_PTR(irq);
}
MP_DEFINE_CONST_FUN_OBJ_KW(weird_pin_irq_obj, 1, pin_irq);
