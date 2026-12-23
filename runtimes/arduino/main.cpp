// Internal runner; the core header supplies the Arduino setup()/loop() contract.
#include "Arduino.h"
extern "C" [[noreturn]] void weird_foreign_main() {
    interrupts();
    setup();
    for (;;) loop();
}
