#include "Arduino.h"

// Highest pad ID + 1; board headers for smaller chips define a lower bound.
#ifndef WEIRD_PIN_COUNT
#define WEIRD_PIN_COUNT 160
#endif
// Pads with an ADC channel (D121 PA0..PA5).
#ifndef WEIRD_ADC_PIN
#define WEIRD_ADC_PIN(id) ((id) <= 5)
#endif
static uint32_t lastError = WEIRD_OK;
static uint32_t pins[WEIRD_PIN_COUNT] = {};
static uint8_t modes[WEIRD_PIN_COUNT] = {};
static uint8_t latches[WEIRD_PIN_COUNT] = {};
static uint8_t kinds[WEIRD_PIN_COUNT] = {}; // 0 digital, 1 ADC, 2 PWM, 3 touch
static unsigned readBits = 10, writeBits = 8;
static voidFuncPtr callbacks[WEIRD_PIN_COUNT] = {};
static voidFuncPtrParam paramCallbacks[WEIRD_PIN_COUNT] = {};
static void *callbackParams[WEIRD_PIN_COUNT] = {};
static uint8_t triggers[WEIRD_PIN_COUNT] = {};
// Set by attachInterrupt, so that other sketches don't link the interrupt code.
static void (*keepInterrupt)(pin_size_t id) = nullptr;
uint32_t weirdLastError() {
    return lastError;
}
void weirdSetLastError(uint32_t status) {
    lastError = status;
}

void pinMode(pin_size_t id, PinMode mode) {
    if (id >= WEIRD_PIN_COUNT) {
        lastError = WEIRD_INVALID_ARGUMENT;
        return;
    }
    uint32_t halMode;
    switch (mode) {
    case INPUT:
        halMode = WEIRD_INPUT;
        break;
    case INPUT_PULLUP:
        halMode = WEIRD_INPUT_PULL_UP;
        break;
    case INPUT_PULLDOWN:
        halMode = WEIRD_INPUT_PULL_DOWN;
        break;
    case OUTPUT:
        halMode = WEIRD_OUTPUT;
        break;
    default:
        lastError = WEIRD_NOT_SUPPORTED;
        return;
    }
    if (pins[id]) {
        lastError = weird_close(pins[id]);
        if (lastError != WEIRD_OK && lastError != WEIRD_INVALID_HANDLE)
            return;
        pins[id] = 0;
    }
    auto result = weird_gpio_open(id, halMode, latches[id] == HIGH);
    lastError = result.status;
    if (result.status == WEIRD_OK) {
        pins[id] = result.value;
        modes[id] = mode;
        kinds[id] = 0;
        if (keepInterrupt && mode != OUTPUT)
            keepInterrupt(id);
    }
}
void digitalWrite(pin_size_t id, PinStatus value) {
    if (id >= WEIRD_PIN_COUNT || (value != LOW && value != HIGH)) {
        lastError = WEIRD_INVALID_ARGUMENT;
        return;
    }
    latches[id] = value;
    if (pins[id] && kinds[id] != 0) {
        pinMode(id, OUTPUT);
        if (lastError != WEIRD_OK)
            return;
    }
    if (!pins[id] || modes[id] != OUTPUT) {
        pinMode(id, value == HIGH ? INPUT_PULLUP : INPUT);
        return;
    }
    lastError = weird_gpio_write(pins[id], value == HIGH);
}
PinStatus digitalRead(pin_size_t id) {
    if (id >= WEIRD_PIN_COUNT) {
        lastError = WEIRD_INVALID_ARGUMENT;
        return LOW;
    }
    if (!pins[id] || kinds[id] != 0)
        pinMode(id, INPUT);
    if (!pins[id])
        return LOW;
    auto result = weird_gpio_read(pins[id]);
    lastError = result.status;
    return result.value ? HIGH : LOW;
}
void analogReadResolution(int bits) {
    if (bits < 1 || bits > 16) {
        lastError = WEIRD_INVALID_ARGUMENT;
        return;
    }
    readBits = bits;
    lastError = WEIRD_OK;
}
void analogWriteResolution(int bits) {
    if (bits < 1 || bits > 16) {
        lastError = WEIRD_INVALID_ARGUMENT;
        return;
    }
    writeBits = bits;
    lastError = WEIRD_OK;
}
void analogReference(uint8_t mode) {
    lastError = mode == DEFAULT ? WEIRD_OK : WEIRD_NOT_SUPPORTED;
}
int analogRead(pin_size_t id) {
    if (id >= WEIRD_PIN_COUNT || !WEIRD_ADC_PIN(id)) {
        lastError = WEIRD_NOT_SUPPORTED;
        return 0;
    }
    if (pins[id] && kinds[id] != 1) {
        lastError = weird_close(pins[id]);
        if (lastError == WEIRD_BUSY)
            return 0;
        pins[id] = 0;
    }
    if (!pins[id]) {
        auto result = weird_adc_open(id);
        lastError = result.status;
        if (lastError != WEIRD_OK)
            return 0;
        pins[id] = result.value;
        kinds[id] = 1;
    }
    auto result = weird_adc_read(pins[id]);
    lastError = result.status;
    return readBits <= 12 ? result.value >> (12 - readBits) : result.value << (readBits - 12);
}
// Raw touch-key counts on an ADC pad (CH32X035). The first call on a pin
// calibrates its charge time, so keep the pad untouched then. Other boards
// report WEIRD_NOT_SUPPORTED through weirdLastError().
uint32_t touchRead(pin_size_t id) {
    if (id >= WEIRD_PIN_COUNT || !WEIRD_ADC_PIN(id)) {
        lastError = WEIRD_NOT_SUPPORTED;
        return 0;
    }
    if (pins[id] && kinds[id] != 3) {
        lastError = weird_close(pins[id]);
        if (lastError == WEIRD_BUSY)
            return 0;
        pins[id] = 0;
    }
    if (!pins[id]) {
        auto result = weird_touchkey_open(id);
        lastError = result.status;
        if (lastError != WEIRD_OK)
            return 0;
        pins[id] = result.value;
        kinds[id] = 3;
    }
    auto result = weird_touchkey_read(pins[id]);
    lastError = result.status;
    return result.value;
}
void analogWrite(pin_size_t id, int value) {
    const uint32_t maximum = (1UL << writeBits) - 1;
    if (id >= WEIRD_PIN_COUNT || value < 0 || static_cast<uint32_t>(value) > maximum) {
        lastError = WEIRD_INVALID_ARGUMENT;
        return;
    }
    if (pins[id] && kinds[id] != 2) {
        lastError = weird_close(pins[id]);
        if (lastError == WEIRD_BUSY)
            return;
        pins[id] = 0;
    }
    if (!pins[id]) {
        auto result = weird_pwm_open(id, 1000);
        lastError = result.status;
        if (lastError == WEIRD_NOT_SUPPORTED) {
            // Standard Wiring behavior for a valid pad without a PWM route.
            pinMode(id, OUTPUT);
            if (lastError == WEIRD_OK)
                digitalWrite(id, static_cast<uint32_t>(value) > maximum / 2 ? HIGH : LOW);
            return;
        }
        if (lastError != WEIRD_OK)
            return;
        pins[id] = result.value;
        kinds[id] = 2;
    }
    lastError = weird_pwm_write(pins[id], static_cast<uint32_t>(value) * 65535 / maximum);
}
unsigned long micros() {
    auto now = weird_time_now();
    lastError = now.status;
    return static_cast<unsigned long>(static_cast<uint32_t>(now.micros));
}
unsigned long millis() {
    auto now = weird_time_now();
    lastError = now.status;
    // floor(micros / 1000) mod 2^32 without a 64-bit divide (about 1 KB on
    // RV32). 2^32 = 4294967 * 1000 + 296; exact while hi < 14.5 million.
    uint32_t hi = static_cast<uint32_t>(now.micros >> 32), lo = static_cast<uint32_t>(now.micros);
    return static_cast<unsigned long>(hi * 4294967u + lo / 1000 + (hi * 296u + lo % 1000) / 1000);
}
void delayMicroseconds(unsigned int us) {
    lastError = weird_delay_us(us);
}
void delay(unsigned long ms) {
    while (ms) {
        unsigned long chunk = ms > UINT32_MAX / 1000 ? UINT32_MAX / 1000 : ms;
        lastError = weird_delay_us(chunk * 1000);
        if (lastError != WEIRD_OK)
            return;
        ms -= chunk;
    }
}
void yield() {
    delayMicroseconds(1);
}

void interrupts() {
    lastError = weird_interrupts_set(1).status;
}
void noInterrupts() {
    lastError = weird_interrupts_set(0).status;
}
static void gpioInterrupt(uintptr_t id) {
    if (paramCallbacks[id])
        paramCallbacks[id](callbackParams[id]);
    else if (callbacks[id])
        callbacks[id]();
}
static void listen(pin_size_t id) {
    if (callbacks[id] || paramCallbacks[id])
        lastError = weird_gpio_irq(pins[id], triggers[id], gpioInterrupt, id);
}
static void attach(pin_size_t id, voidFuncPtr function, voidFuncPtrParam parameterized,
                   PinStatus mode, void *param) {
    if (id >= WEIRD_PIN_COUNT || (!function && !parameterized)) {
        lastError = WEIRD_INVALID_ARGUMENT;
        return;
    }
    uint32_t trigger;
    switch (mode) {
    case FALLING:
        trigger = 0;
        break;
    case RISING:
        trigger = 1;
        break;
    case LOW:
        trigger = 2;
        break;
    case HIGH:
        trigger = 3;
        break;
    case CHANGE:
        trigger = 4;
        break;
    default:
        lastError = WEIRD_INVALID_ARGUMENT;
        return;
    }
    if (!pins[id] || kinds[id] != 0 || modes[id] == OUTPUT) {
        pinMode(id, INPUT);
        if (lastError != WEIRD_OK)
            return;
    }
    if (!pins[id])
        return;
    auto saved = weird_interrupts_set(0);
    if (saved.status != WEIRD_OK) {
        lastError = saved.status;
        return;
    }
    auto old = callbacks[id];
    auto oldParam = paramCallbacks[id];
    auto oldContext = callbackParams[id];
    callbacks[id] = function;
    paramCallbacks[id] = parameterized;
    callbackParams[id] = param;
    uint32_t status = weird_gpio_irq(pins[id], trigger, gpioInterrupt, id);
    if (status != WEIRD_OK) {
        callbacks[id] = old;
        paramCallbacks[id] = oldParam;
        callbackParams[id] = oldContext;
    } else {
        triggers[id] = trigger;
        keepInterrupt = listen;
    }
    weird_interrupts_set(saved.value);
    lastError = status;
}
void attachInterrupt(pin_size_t id, voidFuncPtr function, PinStatus mode) {
    attach(id, function, nullptr, mode, nullptr);
}
void attachInterruptParam(pin_size_t id, voidFuncPtrParam function, PinStatus mode, void *param) {
    attach(id, nullptr, function, mode, param);
}
void detachInterrupt(pin_size_t id) {
    if (id >= WEIRD_PIN_COUNT) {
        lastError = WEIRD_INVALID_ARGUMENT;
        return;
    }
    lastError = WEIRD_OK;
    if (pins[id] && kinds[id] == 0 && modes[id] != OUTPUT)
        lastError = weird_gpio_irq(pins[id], 0, nullptr, 0);
    if (lastError == WEIRD_OK) {
        callbacks[id] = nullptr;
        paramCallbacks[id] = nullptr;
        callbackParams[id] = nullptr;
    }
}

static uint32_t powerDown(uint32_t mode, uint32_t ms, int pin, PinStatus edge) {
    uint32_t handle = 0, trigger = 0;
    if (pin >= 0) {
        if (pin >= WEIRD_PIN_COUNT || !pins[pin] || kinds[pin] != 0 || modes[pin] == OUTPUT) {
            lastError = WEIRD_INVALID_ARGUMENT;
            return 0;
        }
        switch (edge) {
        case FALLING:
            trigger = 0;
            break;
        case RISING:
            trigger = 1;
            break;
        case CHANGE:
            trigger = 4;
            break;
        default:
            lastError = WEIRD_NOT_SUPPORTED;
            return 0;
        }
        handle = pins[pin];
    }
    auto result = weird_power_deep_sleep(mode, ms, handle, trigger);
    lastError = result.status;
    return result.status == WEIRD_OK ? result.value : 0;
}
bool weird::sleep() {
    lastError = weird_power_sleep();
    return lastError == WEIRD_OK;
}
uint32_t weird::deepSleep(uint32_t ms) {
    return powerDown(WEIRD_POWER_STOP, ms, -1, LOW);
}
uint32_t weird::deepSleep(uint32_t ms, pin_size_t pin, PinStatus mode) {
    return powerDown(WEIRD_POWER_STOP, ms, pin, mode);
}
uint32_t weird::standby(uint32_t ms) {
    return powerDown(WEIRD_POWER_STANDBY, ms, -1, LOW);
}
uint32_t weird::standby(uint32_t ms, pin_size_t pin, PinStatus mode) {
    return powerDown(WEIRD_POWER_STANDBY, ms, pin, mode);
}
bool weird::vddBelow(uint32_t millivolts) {
    auto result = weird_power_vdd_below(millivolts);
    lastError = result.status;
    return result.status == WEIRD_OK && result.value;
}

WeirdConsoleSerial Serial;
void WeirdConsoleSerial::begin(unsigned long baud) {
    begin(baud, SERIAL_8N1);
}
void WeirdConsoleSerial::begin(unsigned long baud, uint16_t config) {
    // The runtime console has board-owned wiring/baud. General UARTs use an
    // explicitly constructed weird::Uart and never change the console's role.
    if (baud != WEIRD_CONSOLE_BAUD || config != SERIAL_8N1) {
        setWriteError(WEIRD_NOT_SUPPORTED);
        return;
    }
    if (handle)
        return;
    auto result = weird_console_open();
    if (result.status == WEIRD_OK) {
        handle = result.value;
        clearWriteError();
    } else
        setWriteError(result.status);
}
void WeirdConsoleSerial::end() {
    if (handle) {
        auto status = weird_close(handle);
        if (status == WEIRD_OK || status == WEIRD_INVALID_HANDLE) {
            handle = 0;
            pending = -1;
        } else
            setWriteError(status);
    }
}
int WeirdConsoleSerial::peek() {
    if (!handle)
        return -1;
    if (pending < 0) {
        uint8_t byte;
        auto result = weird_console_read(handle, &byte, 1);
        if (result.value)
            pending = byte;
        if (result.status != WEIRD_OK && result.status != WEIRD_WOULD_BLOCK)
            setWriteError(result.status);
    }
    return pending;
}
int WeirdConsoleSerial::available() {
    return peek() >= 0 ? 1 : 0;
}
int WeirdConsoleSerial::read() {
    int value = peek();
    pending = -1;
    return value;
}
size_t WeirdConsoleSerial::write(uint8_t byte) {
    return write(&byte, 1);
}
size_t WeirdConsoleSerial::write(const uint8_t *data, size_t size) {
    if (!handle) {
        setWriteError(WEIRD_INVALID_HANDLE);
        return 0;
    }
    size_t sent = 0;
    uint32_t started = millis();
    while (sent < size) {
        size_t remaining = size - sent;
        auto result = weird_console_write(
            handle, data + sent, remaining > WEIRD_MAX_TRANSFER ? WEIRD_MAX_TRANSFER : remaining);
        sent += result.value;
        if (result.status != WEIRD_OK && result.status != WEIRD_WOULD_BLOCK) {
            setWriteError(result.status);
            break;
        }
        if (result.value)
            started = millis();
        if (static_cast<uint32_t>(millis() - started) >= 1000) {
            setWriteError(WEIRD_WOULD_BLOCK);
            break;
        }
        if (sent < size)
            yield();
    }
    return sent;
}
void WeirdConsoleSerial::flush() {
    if (!handle) {
        setWriteError(WEIRD_INVALID_HANDLE);
        return;
    }
    uint32_t started = millis();
    for (;;) {
        auto status = weird_console_flush(handle);
        if (status == WEIRD_OK)
            return;
        if (status != WEIRD_WOULD_BLOCK || static_cast<uint32_t>(millis() - started) >= 1000) {
            setWriteError(status);
            return;
        }
        yield();
    }
}
