#pragma once
#include <Arduino.h>
#include <api/HardwareCAN.h>

// The CAN controller of Diretta, on the pins of the project's `can0` core.
class WeirdCAN final : public arduino::HardwareCAN {
    uint32_t handle = 0;
    bool waiting = false;
    WeirdCanFrame frame = {};

  public:
    WeirdCAN() = default;
    WeirdCAN(const WeirdCAN &) = delete;
    WeirdCAN &operator=(const WeirdCAN &) = delete;
    bool begin(CanBitRate bitrate) override;
    void end() override;
    // Returns 1, or less than 0 with the last error in weirdLastError().
    int write(const CanMsg &message) override;
    size_t available() override;
    CanMsg read() override;
    // Receive what this board sends, without another device on the bus.
    bool loopback(bool on);
};
extern WeirdCAN CAN;
