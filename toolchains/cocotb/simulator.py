"""cocotb's interface to a simulator that runs outside of this Python.

`_weirdo.call` runs a function of `gpi.h`, or one of `toolchains/icarus/cocotb.cpp`.
"""

import _weirdo

_call = _weirdo.call

UNKNOWN = 0
MEMORY = 1
MODULE = 2
NETARRAY = 6
ENUM = 7
STRUCTURE = 8
REAL = 9
INTEGER = 10
STRING = 11
FIXED_STRING = 12
GENARRAY = 13
PACKAGE = 14
PACKED = 15
LOGIC = 16
LOGIC_ARRAY = 17

OBJECTS = 1
DRIVERS = 2
LOADS = 3
_PACKAGES = 4
_ROOTS = 5

VALUE_CHANGE = 0
RISING = 1
FALLING = 2

RANGE_DOWN = -1
RANGE_NO_DIR = 0
RANGE_UP = 1

_callbacks = {}
_last = 0
_ended = None


def _text(name, *args):
    """A string of the simulator, which has one byte for each character."""
    return _weirdo.text(name, *args)


class _Handle:
    __slots__ = ("_hdl",)

    def __init__(self, hdl):
        self._hdl = hdl

    def __eq__(self, other):
        return self._hdl == other._hdl if type(self) is type(other) else NotImplemented

    def __hash__(self):
        return hash(self._hdl)

    def __repr__(self):
        return f"<cocotb.simulator.{type(self).__name__} at {self._hdl:#x}>"


def _object(hdl):
    return sim_obj(hdl) if hdl else None


class sim_obj(_Handle):
    __slots__ = ()

    def get_const(self):
        return bool(_call("gpi_is_constant", self._hdl))

    def get_definition_file(self):
        return _text("gpi_get_definition_file", self._hdl)

    def get_definition_name(self):
        return _text("gpi_get_definition_name", self._hdl)

    def get_handle_by_index(self, index):
        return _object(_call("gpi_get_handle_by_index", self._hdl, index))

    def get_handle_by_name(self, name, discovery_method=0):
        return _object(_call("gpi_get_handle_by_name", self._hdl, name, int(discovery_method)))

    def get_indexable(self):
        return bool(_call("gpi_is_indexable", self._hdl))

    def get_name_string(self):
        return _text("gpi_get_signal_name_str", self._hdl)

    def get_num_elems(self):
        return _call("gpi_get_num_elems", self._hdl)

    def get_range(self):
        ends = ("left", "right", "dir")
        return tuple(_call("gpi_get_range_" + end, self._hdl) for end in ends)

    def get_signal_val_binstr(self):
        value = _text("gpi_get_signal_value_binstr", self._hdl)
        if value is None:
            raise RuntimeError("Simulator yielded a null pointer instead of binstr")
        return value

    def get_signal_val_long(self):
        return _call("gpi_get_signal_value_long", self._hdl)

    def get_signal_val_real(self):
        return float(_call("gpi_get_signal_value_real", self._hdl))

    def get_signal_val_str(self):
        value = _text("gpi_get_signal_value_str", self._hdl)
        if value is None:
            raise RuntimeError("Simulator yielded a null pointer instead of string")
        return value.encode("latin-1")

    def get_signed(self):
        return _call("gpi_is_signed", self._hdl)

    def get_type(self):
        return _call("gpi_get_object_type", self._hdl)

    def get_type_string(self):
        return _text("gpi_get_signal_type_str", self._hdl)

    def iterate(self, mode):
        return _iterate(self._hdl, mode)

    def set_signal_val_binstr(self, action, value):
        _call("gpi_set_signal_value_binstr", self._hdl, value, int(action))

    def set_signal_val_int(self, action, value):
        value = (int(value) + (1 << 31)) % (1 << 32) - (1 << 31)
        _call("gpi_set_signal_value_int", self._hdl, value, int(action))

    def set_signal_val_real(self, action, value):
        _call("gpi_set_signal_value_real", self._hdl, float(value), int(action))

    def set_signal_val_str(self, action, value):
        _call("gpi_set_signal_value_str", self._hdl, value.decode("latin-1"), int(action))


class sim_obj_iterator(_Handle):
    __slots__ = ()

    def __iter__(self):
        return self

    def __next__(self):
        hdl = _call("gpi_next", self._hdl)
        if not hdl:
            raise StopIteration
        return sim_obj(hdl)


def _iterate(hdl, mode):
    found = _call("gpi_iterate", hdl, mode)
    return sim_obj_iterator(found) if found else None


class sim_callback(_Handle):
    __slots__ = ("_id",)

    def deregister(self):
        _callbacks.pop(self._id, None)
        _call("gpi_remove_cb", self._hdl)


def _register(name, func, args, *more):
    global _last
    _last += 1
    _callbacks[_last] = func, args
    hdl = _call(name, _last, *more)
    if not hdl:
        del _callbacks[_last]
        raise RuntimeError("The simulator refused a callback")
    callback = sim_callback(hdl)
    callback._id = _last
    return callback


def register_timed_callback(time, func, *args):
    if time < 0:
        raise ValueError("Timer value must be a positive integer")
    return _register("weirdo_after", func, args, float(time))


def register_value_change_callback(signal, func, edge, *args):
    return _register("weirdo_change", func, args, signal._hdl, int(edge))


def register_rwsynch_callback(func, *args):
    return _register("weirdo_phase", func, args, 0)


def register_readonly_callback(func, *args):
    return _register("weirdo_phase", func, args, 1)


def register_nextstep_callback(func, *args):
    return _register("weirdo_phase", func, args, 2)


def _run(callback):
    """What the simulator calls. It stops when this is not 0."""
    try:
        if callback < 0:
            if _ended:
                _ended()
        else:
            func, args = _callbacks.pop(callback)
            func(*args)
        return 0
    except SystemExit:
        return 1
    except BaseException:
        import traceback

        traceback.print_exc()
        return 1


class cpp_clock(_Handle):
    __slots__ = ("_signal",)

    def start(self, period_steps, high_steps, start_high, set_action):
        if self._hdl:
            raise RuntimeError("Failed to start clock: already started!")
        if period_steps < 2 or not 0 < high_steps < period_steps:
            raise ValueError("Failed to start clock: invalid arguments!")
        times = float(period_steps), float(high_steps)
        action = int(set_action)
        self._hdl = _call("weirdo_clock", self._signal, *times, int(start_high), action)

    def stop(self):
        if self._hdl:
            _call("weirdo_clock_stop", self._hdl)
            self._hdl = 0

    __del__ = stop


def clock_create(hdl):
    clock = cpp_clock(0)
    clock._signal = hdl._hdl
    return clock


def get_precision():
    return _call("weirdo_precision")


def get_root_handle(name):
    return _object(_call("gpi_get_root_handle", name))


def root_iterate():
    return _iterate(0, _ROOTS)


def package_iterate():
    return _iterate(0, _PACKAGES)


def get_sim_time():
    time = int(_call("weirdo_time"))
    return time >> 32, time & 0xFFFFFFFF


def get_simulator_product():
    return _text("gpi_get_simulator_product")


def get_simulator_version():
    return _text("gpi_get_simulator_version")


def get_simulator_args():
    return []


def is_running():
    return True


def stop_simulator():
    _call("gpi_finish")


def set_gpi_log_level(level):
    _call("gpi_native_logger_set_level", int(level))


def initialize_logger(log_func, get_logger):
    """The simulator writes to the output itself."""


def set_sim_event_callback(sim_event_callback):
    global _ended
    _ended = sim_event_callback
