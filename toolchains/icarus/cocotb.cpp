// cocotb's own interface to the simulator, for a Python outside of it. The host
// has the exports of build.sh and the import `python`, which runs a callback.
#include <cstdint>
#include <gpi.h>
#include <string>
#include <_vendor/vpi/vpi_user.h>

extern "C" {
__attribute__((import_module("weirdo"), import_name("python"))) int python(int callback);

/// Inputs have no value until Python sets one. On an FPGA they always have, and
/// a clock's first edge with an unknown input would spoil the registers.
static void clear_inputs() {
    vpiHandle modules = vpi_iterate(vpiModule, nullptr);
    while (vpiHandle module = modules ? vpi_scan(modules) : nullptr) {
        vpiHandle ports = vpi_iterate(vpiPort, module);
        while (vpiHandle port = ports ? vpi_scan(ports) : nullptr) {
            if (vpi_get(vpiDirection, port) != vpiInput) continue;
            std::string name = vpi_get_str(vpiName, port);
            vpiHandle net = vpi_handle_by_name(name.data(), module);
            int size = net ? vpi_get(vpiSize, net) : 0;
            if (size < 1) continue;
            std::string zeros(size, '0');
            s_vpi_value value{vpiBinStrVal, {zeros.data()}};
            vpi_put_value(net, &value, nullptr, vpiNoDelay);
        }
    }
}

static int run(void *callback) { return python(static_cast<int>(reinterpret_cast<intptr_t>(callback))); }
static void end(void *) { python(-1); }
#define ID(callback) reinterpret_cast<void *>(static_cast<intptr_t>(callback))

static int start(void *) {
    clear_inputs();
    return python(0);
}

/// Runs before the simulation. Callback 0 is its start, and -1 its end.
void weirdo_start() {
    gpi_register_start_of_sim_time_callback(start, nullptr);
    gpi_register_end_of_sim_time_callback(end, nullptr);
}

double weirdo_time() {
    uint32_t high, low;
    gpi_get_sim_time(&high, &low);
    return high * 4294967296.0 + low;
}
int weirdo_precision() {
    int32_t precision;
    gpi_get_sim_precision(&precision);
    return precision;
}
gpi_cb_hdl weirdo_after(int callback, double steps) {
    return gpi_register_timed_callback(run, ID(callback), static_cast<uint64_t>(steps));
}
gpi_cb_hdl weirdo_change(int callback, gpi_sim_hdl signal, int edge) {
    return gpi_register_value_change_callback(run, ID(callback), signal, static_cast<gpi_edge>(edge));
}
gpi_cb_hdl weirdo_phase(int callback, int phase) {
    auto add = phase == 0 ? gpi_register_readwrite_callback
             : phase == 1 ? gpi_register_readonly_callback : gpi_register_nexttime_callback;
    return add(run, ID(callback));
}

struct Clock {
    gpi_sim_hdl signal;
    gpi_cb_hdl next;
    uint64_t high, low;
    int value;
    gpi_set_action action;
};
static int toggle(void *data) {
    auto clock = static_cast<Clock *>(data);
    gpi_set_signal_value_int(clock->signal, clock->value, clock->action);
    uint64_t steps = clock->value ? clock->high : clock->low;
    clock->value = !clock->value;
    clock->next = gpi_register_timed_callback(toggle, clock, steps);
    return !clock->next;
}
/// Python sets signals in this phase. The next one comes once they have settled.
static int first(void *data) {
    auto clock = static_cast<Clock *>(data);
    clock->next = gpi_register_readwrite_callback(toggle, clock);
    return !clock->next;
}
/// Its first edge comes after what Python sets at the same time.
Clock *weirdo_clock(gpi_sim_hdl signal, double period, double high, int value, int action) {
    auto clock = new Clock{signal, nullptr, static_cast<uint64_t>(high),
        static_cast<uint64_t>(period - high), value, static_cast<gpi_set_action>(action)};
    clock->next = gpi_register_readwrite_callback(first, clock);
    return clock;
}
void weirdo_clock_stop(Clock *clock) {
    gpi_remove_cb(clock->next);
    delete clock;
}
}
