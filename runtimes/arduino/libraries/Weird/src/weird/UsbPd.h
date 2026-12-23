#pragma once
#include "weird_hal.h"
namespace weird {
// USB-PD sink on the board's CC pins (CH32X035 boards with [usb_pd]). begin()
// starts the PHY; the first request is 5 V and no request ever exceeds the
// board's usb_pd.max_mv (WEIRD_USB_PD_MAX_MV). Negotiation runs in the PD
// interrupt; timeouts run whenever the sketch calls delay(), millis(),
// micros() or any method here. After a hard reset or detach VBUS is back at
// 5 V: callbacks and events report it from poll(), in sketch context.
class UsbPd {
    uint32_t handle = 0;
    uint32_t events = 0;
    void (*hardReset)() = nullptr;
    void (*contract)() = nullptr;

public:
    UsbPd() = default;
    UsbPd(const UsbPd &) = delete;
    UsbPd &operator=(const UsbPd &) = delete;
    ~UsbPd() { end(); }
    uint32_t begin() {
        if (handle) return WEIRD_BUSY;
        if (weird_abi_version() != WEIRD_ABI_VERSION) return WEIRD_NOT_SUPPORTED;
        auto result = weird_usbpd_open();
        if (result.status == WEIRD_OK) handle = result.value;
        return result.status;
    }
    // Releases the handle only; the sink and its contract keep running.
    uint32_t end() {
        if (!handle) return WEIRD_OK;
        auto status = weird_close(handle);
        if (status != WEIRD_BUSY) handle = 0;
        return status;
    }
    // Want millivolts (capped at the board limit) and milliamps (0 = the
    // source's maximum). value is the effective voltage target.
    WeirdResult request(uint32_t millivolts, uint32_t milliamps = 0) {
        return weird_usbpd_request(handle, millivolts, milliamps);
    }
    WeirdUsbPdStatus status() {
        auto s = weird_usbpd_status(handle);
        events |= s.events;
        return s;
    }
    // Run timers and callbacks; returns the WEIRD_USB_PD_EVENT_* bits seen
    // since the previous poll() or takeEvents().
    uint32_t poll() {
        status();
        auto seen = takeEvents();
        if ((seen & WEIRD_USB_PD_EVENT_HARD_RESET) && hardReset) hardReset();
        if ((seen & WEIRD_USB_PD_EVENT_CONTRACT) && contract) contract();
        return seen;
    }
    uint32_t takeEvents() {
        auto seen = events;
        events = 0;
        return seen;
    }
    bool hasContract() { return status().state == WEIRD_USB_PD_READY; }
    // Contract voltage, or the 5 V Type-C default without a contract.
    uint32_t millivolts() {
        auto s = status();
        return s.status == WEIRD_OK && s.millivolts ? s.millivolts : 5000;
    }
    uint32_t milliamps() { return status().milliamps; }
    uint32_t sourcePdoCount() { return status().source_pdos; }
    // Raw source PDO (0-based); fixed supplies have bits 31..30 clear,
    // voltage in bits 19..10 (50 mV) and current in bits 9..0 (10 mA).
    WeirdResult sourcePdo(uint32_t index) { return weird_usbpd_source_pdo(handle, index); }
    uint32_t hardResets() { return status().hard_resets; }
    uint32_t maxMillivolts() { return status().max_millivolts; }
    void onHardReset(void (*callback)()) { hardReset = callback; }
    void onContract(void (*callback)()) { contract = callback; }
};
} // namespace weird
