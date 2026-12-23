# Executed on the board, not by host Python. Repeated after a VM soft reset.
import gc

try:
    reset_sentinel
except NameError:
    reset_sentinel = 1
else:
    raise AssertionError("globals survived soft reset")

assert sum(range(100)) == 4950
assert {"x": [2, 3]}["x"][1] == 3

def keep_roots():
    held = [i * 3 for i in range(128)]
    for i in range(300):
        garbage = [j + i for j in range(128)]
        if i % 7 == 0:
            gc.collect()
    assert held[0] == 0 and held[127] == 381
    return len(held)

assert keep_roots() == 128
try:
    1 // 0
except ZeroDivisionError:
    pass
else:
    raise AssertionError("exception was not caught")

gc.collect()
before = gc.mem_free()
try:
    huge = [0] * 1000000
except MemoryError:
    pass
else:
    raise AssertionError("allocation exceeded the GC heap")
gc.collect()
assert gc.mem_free() > before // 2
print("WEIRD_MICROPYTHON_PASS")
