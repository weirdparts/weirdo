#!/bin/sh
# Host rendering regressions for the actual C++ and Python example sources.
set -eu
cd "$(dirname "$0")/.."
mkdir -p target/multitouch-tests
"${CXX:-c++}" -std=c++17 -Wall -Wextra -Werror -x c++ \
    -I crates/weird-hal-ffi/include -I runtimes/arduino/libraries/Weird/src \
    examples/arduino/multitouch/src/main.cpp \
    docs/internal/development/runtime-probes/multitouch-test.cpp \
    -o target/multitouch-tests/arduino
target/multitouch-tests/arduino
python3 docs/internal/development/runtime-probes/multitouch_test.py
