"""Runs a Python testbench for `weirdo sim`, which has the simulator.

Both send lines of JSON. `run` asks for a callback and gets `done`. Meanwhile
`call` and `text` ask the simulator for something and get a `value`.
"""

import io
import json
import os
import signal
import sys
import types

signal.signal(signal.SIGINT, signal.SIG_DFL)
source = os.fdopen(os.dup(0), "rb")
target = os.fdopen(os.dup(1), "wb")
# What else writes to standard output must not end up between the messages.
os.dup2(2, 1)


def send(kind, message):
    target.write(json.dumps({kind: message}).encode() + b"\n")
    target.flush()


def receive():
    """The next value. The simulator can ask for callbacks before it answers."""
    while line := source.readline():
        kind, value = json.loads(line)
        if kind == "value":
            return value
        send("done", run(value))
    sys.exit()


def ask(kind):
    def call(name, *args):
        send(kind, (name, args))
        return receive()

    return call


class Output(io.TextIOBase):
    encoding = "utf-8"

    def writable(self):
        return True

    def write(self, text):
        send("print", text)
        return len(text)


def run(callback):
    if callback:
        return simulator._run(callback)
    weirdo_bench.run(bench, top, int(seed))
    return 0


bench, top, seed = sys.argv[1:]
here = os.path.dirname(os.path.abspath(__file__))
sys.path[0] = os.path.join(here, "site")
sys.path.append(os.path.join(here, "later"))
sys.stdout = sys.stderr = Output()
sys.modules["_weirdo"] = types.ModuleType("_weirdo")
sys.modules["_weirdo"].call = ask("call")
sys.modules["_weirdo"].text = ask("text")

import weirdo_bench
from cocotb import simulator

receive()
