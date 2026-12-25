"""Runs a Python testbench of the project, and prints what an author needs."""

import logging
import os
import re
import sys
import traceback

import _weirdo


def duration(ns):
    for size, unit in (1e6, "ms"), (1e3, "µs"), (1, "ns"):
        if ns >= size or unit == "ns":
            return f"{ns / size:.3f}".rstrip("0").rstrip(".") + " " + unit


def place(path):
    """The path in the project, or nothing for a library's file."""
    try:
        path = os.path.relpath(path).replace(os.sep, "/")
    except ValueError:  # It is on another drive.
        return None
    return None if path.startswith(("..", "target/", "<")) else path


def explain(error, at):
    """An error at its line in the project, or at `at` if it has none."""
    print("".join(lines(error, at)).rstrip())


def number(match):
    bits = match[1]
    return str(int(bits, 2)) if set(bits) <= {"0", "1"} else repr(bits)


def plain(text):
    """What pytest says about an assertion, with numbers and names for cocotb's objects."""
    text = re.sub(r"\bLogic(?:Array)?\('([^']*)'(?:, Range\([^)]*\))?\)", number, text)
    text = re.sub(r"\b[A-Z]\w*Object\(([\w.$\[\]]+)\)", r"\1", text)
    return "\n".join(line for line in text.split("\n") if "HierarchyObject(" not in line)


def lines(error, at):
    if isinstance(error, BaseExceptionGroup):
        for inner in error.exceptions:
            yield from lines(inner, at)
        return
    if isinstance(error, SyntaxError) and error.filename and place(error.filename):
        yield f"{place(error.filename)}:{error.lineno or 1}: error: {error.msg}\n"
        return
    calls = [
        (place(call.filename), call.lineno) for call in traceback.extract_tb(error.__traceback__)
    ]
    calls = [call for call in calls if call[0]]
    text = str(error)
    kind = type(error).__name__
    if kind == "SimTimeoutError":
        text = text or "this took longer than its timeout"
    if isinstance(error, AssertionError):
        text = plain(text)
    else:
        text = f"{kind}: {text}" if text else kind
    first, *rest = (text or "this assertion failed").split("\n")
    if isinstance(error, ImportError):
        rest = []
    path, line = calls.pop() if calls else at
    yield f"{path}:{line}: error: {first}\n"
    for line in rest:
        yield f"  {line}\n"
    for path, line in reversed(calls):
        yield f"  from {path}:{line}\n"


class Lines(logging.Handler):
    """Messages with the time, and warnings with their line."""

    def emit(self, record):
        from cocotb.simtime import get_sim_time

        try:
            text = record.getMessage()
            path = place(record.pathname)
            # Only what raises an error fails a test.
            if record.levelno >= logging.WARNING:
                text = f"{path}:{record.lineno}: warning: {text}" if path else f"warning: {text}"
            else:
                text = f"{duration(get_sim_time('ns'))}  {text}"
            print(text)
            if record.exc_info and record.exc_info[1]:
                print("".join(traceback.format_exception(record.exc_info[1])).rstrip())
        except Exception:
            self.handleError(record)


def warn(message, category, filename, line, file=None, source=None):
    path = place(filename)
    if path:
        print(f"{path}:{line}: warning: {message}")


def manager(bench):
    from cocotb import regression

    class Manager(regression.RegressionManager):
        def _report(self, mark, text=""):
            time = duration(self._test_results[-1].sim_time_ns)
            print(f"{mark} {self._name()} · {time}{text}")

        def _name(self):
            return self._test_results[-1].test_fullname.split(".", 1)[1]

        def _place(self):
            path = place(self._test.func.__code__.co_filename)
            return path or bench, self._get_lineno(self._test)

        def _log_test_start(self):
            pass

        def _record_test_passed(self, **found):
            super()._record_test_passed(**found)
            self._report("✓")

        def _record_test_xfail(self, **found):
            super()._record_test_xfail(**found)
            self._report("✓", " · " + (found["msg"] or "failed as expected"))

        def _record_test_skipped(self, **found):
            super()._record_test_skipped(**found)
            print(f"- {self._name()} · skipped" + (": " + found["msg"] if found["msg"] else ""))

        def _record_test_init_failed(self):
            super()._record_test_init_failed()
            self._report("✗")
            explain(sys.exc_info()[1], self._place())

        def _record_test_failed(self, **found):
            super()._record_test_failed(**found)
            self._report("✗", " · " + found["msg"] if found["msg"] else "")
            error = found["result"]
            if isinstance(error, regression.SimFailure):
                ended = "the simulation ended before the test. Is the clock running?"
                error = AssertionError(ended)
            explain(error or AssertionError("this test failed"), self._place())

        def _log_test_summary(self):
            if self.failures:
                print(f"{self.failures} of {self.total_tests} tests failed")

    return Manager


def run(bench, top, seed):
    """Start the tests of the file `bench` on `top`, at the start of the simulation."""
    folder, name = os.path.split(bench)
    module = name.removesuffix(".py")
    os.environ.update(
        COCOTB_TEST_MODULES=module,
        COCOTB_TOPLEVEL=top,
        COCOTB_ANSI_OUTPUT="0",
        COCOTB_RANDOM_SEED=str(seed),
    )
    sys.path.insert(0, os.path.abspath(folder))
    try:
        from cocotb import _init, _xunit_reporter, clock, regression

        # The simulator's own clock is faster than one in Python.
        clock._trust_inertial = True
        root = logging.getLogger()
        root.handlers[:] = [Lines()]
        root.setLevel(logging.INFO)
        _xunit_reporter.XUnitReporter.write = lambda *_: None
        for quiet in "cocotb.regression", "cocotb.initialize":
            logging.getLogger(quiet).setLevel(logging.CRITICAL + 1)
        _init.init_package_from_simulation()
        regression.RegressionManager = manager(bench)
        import warnings

        warnings.showwarning = warn
        regression._run_regression()
    except BaseException as error:
        if str(error).startswith("No tests were discovered"):
            error = AssertionError("this file has no tests. Put @cocotb.test() before each one")
        explain(error, (bench, 1))
        _weirdo.call("gpi_finish")
