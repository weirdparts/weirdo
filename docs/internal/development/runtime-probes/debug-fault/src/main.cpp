#include <Arduino.h>
__attribute__((noinline)) void fault_site() { __asm__ volatile("unimp"); }
void setup() { Serial.begin(115200); Serial.println("Intentional RAM trap"); Serial.flush(); fault_site(); }
void loop() {}
