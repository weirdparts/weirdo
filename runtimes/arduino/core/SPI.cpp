#include "SPI.h"
#ifdef WEIRD_DIRETTA
WeirdSPI SPI(0);
#elif defined(WEIRD_SPI_SCK)
// The chip's only offered hardware SPI route; chip select stays with the sketch.
WeirdSPI SPI(1, WEIRD_SPI_SCK, WEIRD_SPI_MOSI, WEIRD_SPI_MISO);
#else
WeirdSPI SPI;
#endif
bool WeirdSPI::setPins(uint32_t sck, uint32_t mosi, uint32_t miso) {
    if (handle) {
        error(WEIRD_BUSY);
        return false;
    }
    sckPin = sck;
    mosiPin = mosi;
    misoPin = miso;
    error(WEIRD_OK);
    return true;
}
void WeirdSPI::begin() {
    if (handle) {
        error(WEIRD_OK);
        return;
    }
    auto result = weird_spi_open(controller, sckPin, mosiPin, misoPin);
    handle = result.value;
    error(result.status);
}
void WeirdSPI::end() {
    endTransaction();
    if (handle) {
        error(weird_close(handle));
        if (status == WEIRD_BUSY)
            return;
        handle = 0;
    }
    transaction = false;
}
void WeirdSPI::beginTransaction(SPISettings config) {
    if (!handle) {
        error(WEIRD_INVALID_HANDLE);
        return;
    }
    if (transaction) {
        error(WEIRD_BUSY);
        return;
    }
    if (config.getBusMode() != SPI_CONTROLLER ||
        (config.getBitOrder() != MSBFIRST && config.getBitOrder() != LSBFIRST)) {
        error(WEIRD_NOT_SUPPORTED);
        return;
    }
    bool guards = false;
    for (auto mask : registeredIrqs)
        guards |= mask != 0;
    if (guards) {
        auto saved = weird_interrupts_set(0);
        error(saved.status);
        if (status != WEIRD_OK)
            return;
        priorIrqs = saved.value;
        masked = true;
    }
    auto result = weird_spi_configure(handle, config.getClockFreq(), config.getDataMode(),
                                      config.getBitOrder() == LSBFIRST);
    error(result.status);
    if (status == WEIRD_OK) {
        settings = config;
        transaction = true;
    } else if (masked) {
        weird_interrupts_set(priorIrqs);
        masked = false;
    }
}
void WeirdSPI::endTransaction() {
    transaction = false;
    if (masked) {
        weird_interrupts_set(priorIrqs);
        masked = false;
    }
}
void WeirdSPI::usingInterrupt(int interrupt) {
    if (transaction) {
        error(WEIRD_BUSY);
        return;
    }
    if (interrupt < 0 || interrupt >= 160) {
        error(WEIRD_INVALID_ARGUMENT);
        return;
    }
    registeredIrqs[interrupt / 32] |= uint32_t(1) << (interrupt % 32);
    error(WEIRD_OK);
}
void WeirdSPI::notUsingInterrupt(int interrupt) {
    if (transaction) {
        error(WEIRD_BUSY);
        return;
    }
    if (interrupt < 0 || interrupt >= 160) {
        error(WEIRD_INVALID_ARGUMENT);
        return;
    }
    registeredIrqs[interrupt / 32] &= ~(uint32_t(1) << (interrupt % 32));
    error(WEIRD_OK);
}
uint8_t WeirdSPI::transfer(uint8_t value) {
    if (!handle) {
        error(WEIRD_INVALID_HANDLE);
        return 0;
    }
    uint8_t received = 0;
    auto result = weird_spi_transfer(handle, &value, &received, 1, 0xff);
    error(result.status);
    return received;
}
uint16_t WeirdSPI::transfer16(uint16_t value) {
    uint8_t bytes[2];
    bool lsb = settings.getBitOrder() == LSBFIRST;
    bytes[0] = lsb ? value : value >> 8;
    bytes[1] = lsb ? value >> 8 : value;
    transfer(bytes, 2);
    return lsb ? uint16_t(bytes[0]) | (uint16_t(bytes[1]) << 8)
               : (uint16_t(bytes[0]) << 8) | bytes[1];
}
void WeirdSPI::transfer(void *buffer, size_t count) {
    if (!handle || (!buffer && count)) {
        error(WEIRD_INVALID_ARGUMENT);
        return;
    }
    auto data = static_cast<uint8_t *>(buffer);
    while (count) {
        size_t chunk = count > WEIRD_MAX_TRANSFER ? WEIRD_MAX_TRANSFER : count;
        auto result = weird_spi_transfer(handle, data, data, chunk, 0xff);
        error(result.status);
        if (status != WEIRD_OK)
            return;
        data += chunk;
        count -= chunk;
    }
}
