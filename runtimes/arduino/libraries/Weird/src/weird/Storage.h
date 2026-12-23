#pragma once
#include "weird_hal.h"
namespace weird {
// Raw access to the configured filesystem partition only. Erase is explicit.
class Storage {
    uint32_t handle = 0;
public:
    Storage() = default;
    Storage(const Storage &) = delete;
    Storage &operator=(const Storage &) = delete;
    ~Storage() { end(); }
    uint32_t begin() {
        if (handle) return WEIRD_BUSY;
        if (weird_abi_version() != WEIRD_ABI_VERSION) return WEIRD_NOT_SUPPORTED;
        auto result = weird_storage_open();
        if (result.status == WEIRD_OK) handle = result.value;
        return result.status;
    }
    uint32_t end() {
        if (!handle) return WEIRD_OK;
        auto status = weird_close(handle);
        if (status != WEIRD_BUSY) handle = 0;
        return status;
    }
    WeirdResult blocks() { return weird_storage_blocks(handle); }
    WeirdResult blockSize() { return weird_storage_block_size(handle); }
    uint32_t read(uint32_t offset, uint8_t *bytes, uint32_t length) {
        return weird_storage_read(handle, offset, bytes, length);
    }
    uint32_t program(uint32_t offset, const uint8_t *bytes, uint32_t length) {
        return weird_storage_program(handle, offset, bytes, length);
    }
    uint32_t erase(uint32_t block) { return weird_storage_erase(handle, block); }
};
}
