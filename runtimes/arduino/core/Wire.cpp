// Wire.h then declares begin(address) out of line, for the vtable slot.
#define WEIRD_WIRE_SOURCE
#include "Wire.h"
#if defined(__riscv)
// Defined (weakly, inline) by every file that calls TwoWire::begin(address).
extern "C" __attribute__((weak)) void weirdWireTargetBegin(TwoWire *wire, uint8_t address);
#else
// Mach-O host tests cannot leave a weak function undefined.
extern "C" void weirdWireTargetBegin(TwoWire *wire, uint8_t address) {
    wire->targetBegin(address);
}
#endif
#if !defined(WEIRD_CH32)
TwoWire Wire;
#ifdef WEIRD_DIRETTA
TwoWire Wire1(1);
#endif
#elif defined(WEIRD_CH32_I2C) && defined(WEIRD_I2C_SCL)
// CH32X035 I2C1, on the route the board definition declares in [buses.i2c1].
TwoWire Wire(1, WEIRD_I2C_SCL, WEIRD_I2C_SDA);
#elif defined(WEIRD_CH32_I2C)
// CH32X035 I2C1; select PA10/PA11 or PA13/PA14 with setPins().
TwoWire Wire(1);
#endif
void TwoWire::error(uint32_t value) {
    status = value;
    weirdSetLastError(value);
    if (value != WEIRD_OK)
        setWriteError(value);
}
bool TwoWire::setPins(uint32_t scl, uint32_t sda) {
    if (handle) {
        error(WEIRD_BUSY);
        return false;
    }
    sclPin = scl;
    sdaPin = sda;
    error(WEIRD_OK);
    return true;
}
void TwoWire::begin() {
    if (handle && !targetMode) {
        error(WEIRD_OK);
        return;
    }
    end();
    if (handle)
        return;
    auto opened = weird_i2c_open(controller, sclPin, sdaPin, frequency);
    handle = opened.value;
    error(opened.status);
    if (handle)
        clearWriteError();
}
void TwoWire::targetReceive(size_t context, const uint8_t *data, uint32_t len) {
    auto wire = reinterpret_cast<TwoWire *>(context);
    size_t count = len < sizeof(wire->rx) ? len : sizeof(wire->rx);
    for (size_t i = 0; i < count; ++i)
        wire->rx[i] = data[i];
    wire->rxSize = count;
    wire->rxAt = 0;
    if (wire->receiveCallback)
        wire->receiveCallback(static_cast<int>(count));
}
uint32_t TwoWire::targetRequest(size_t context, uint8_t *data, uint32_t capacity) {
    auto wire = reinterpret_cast<TwoWire *>(context);
    wire->txSize = 0;
    wire->responding = true;
    if (wire->requestCallback)
        wire->requestCallback();
    wire->responding = false;
    size_t count = wire->txSize < capacity ? wire->txSize : capacity;
    for (size_t i = 0; i < count; ++i)
        data[i] = wire->tx[i];
    wire->txSize = 0;
    return static_cast<uint32_t>(count);
}
void TwoWire::begin(uint8_t own) {
#if defined(__riscv)
    if (!weirdWireTargetBegin) {
        end();
        if (!handle)
            error(WEIRD_NOT_SUPPORTED);
        return;
    }
#endif
    weirdWireTargetBegin(this, own);
}
void TwoWire::targetBegin(uint8_t own) {
    end();
    if (handle) // end() could not close the previous owner
        return;
    auto opened = weird_i2c_target_open(controller, sclPin, sdaPin, own, targetReceive,
                                        targetRequest, reinterpret_cast<size_t>(this));
    handle = opened.value;
    targetMode = handle != 0;
    error(opened.status);
    if (handle)
        clearWriteError();
}
void TwoWire::end() {
    if (handle) {
        error(weird_close(handle));
        if (status == WEIRD_BUSY)
            return;
        // Close revokes the handle even if hardware cleanup faults the owner.
        handle = 0;
    }
    targetMode = false;
    transmitting = false;
    txSize = rxSize = rxAt = 0;
}
void TwoWire::setClock(uint32_t hz) {
    // Validate before releasing an existing owner.
    if (hz != 100000 && hz != 400000) {
        error(WEIRD_NOT_SUPPORTED);
        return;
    }
    if (transmitting) {
        error(WEIRD_BUSY);
        return;
    }
    if (handle) {
        error(weird_i2c_set_frequency(handle, hz));
        if (status != WEIRD_OK)
            return;
    }
    frequency = hz;
    error(WEIRD_OK);
}
void TwoWire::beginTransmission(uint8_t target) {
    txSize = 0;
    overflow = false;
    address = target;
    transmitting = true;
    clearWriteError();
    error(target <= 127 ? WEIRD_OK : WEIRD_INVALID_ARGUMENT);
}
size_t TwoWire::write(uint8_t value) {
    return write(&value, 1);
}
size_t TwoWire::write(const uint8_t *data, size_t size) {
    if (!(transmitting || responding) || (!data && size)) {
        error(WEIRD_INVALID_ARGUMENT);
        return 0;
    }
    size_t limit = responding ? WEIRD_I2C_TARGET_BUFFER : sizeof(tx);
    size_t room = txSize < limit ? limit - txSize : 0;
    size_t copied = size < room ? size : room;
    for (size_t i = 0; i < copied; ++i)
        tx[txSize++] = data[i];
    if (copied != size) {
        overflow = true;
        error(WEIRD_CAPACITY);
    }
    return copied;
}
uint8_t TwoWire::endTransmission(bool stop) {
    if (!transmitting || !handle || address > 127) {
        if (handle)
            weird_i2c_cancel(handle);
        transmitting = false;
        error(WEIRD_INVALID_ARGUMENT);
        return 4;
    }
    transmitting = false;
    if (overflow) {
        weird_i2c_cancel(handle);
        error(WEIRD_CAPACITY);
        return 1;
    }
    // Never turn an address-only probe into a write of a dummy data byte.
    if (!txSize && !stop) {
        weird_i2c_cancel(handle);
        error(WEIRD_NOT_SUPPORTED);
        return 4;
    }
    error(txSize ? weird_i2c_segment(handle, address, tx, txSize, nullptr, 0, stop)
                 : weird_i2c_probe(handle, address));
    txSize = 0;
    switch (status) {
    case WEIRD_OK:
        return 0;
    case WEIRD_ADDRESS_NACK:
        return 2;
    case WEIRD_DATA_NACK:
        return 3;
    case WEIRD_TIMEOUT:
        return 5;
    default:
        return 4;
    }
}
size_t TwoWire::requestFrom(uint8_t target, size_t size, bool stop) {
    rxSize = rxAt = 0;
    if (!handle || transmitting || target > 127 || size > sizeof(rx) || size == 0) {
        if (handle)
            weird_i2c_cancel(handle);
        error(WEIRD_INVALID_ARGUMENT);
        return 0;
    }
    error(weird_i2c_segment(handle, target, nullptr, 0, rx, size, stop));
    if (status == WEIRD_OK)
        rxSize = size;
    return rxSize;
}
