#include "CAN.h"
WeirdCAN CAN;

bool WeirdCAN::begin(CanBitRate bitrate) {
    end();
    auto opened = weird_can_open(0, static_cast<uint32_t>(bitrate));
    handle = opened.value;
    weirdSetLastError(opened.status);
    return handle != 0;
}
void WeirdCAN::end() {
    if (handle)
        weirdSetLastError(weird_close(handle));
    handle = 0;
    waiting = false;
}
int WeirdCAN::write(const CanMsg &message) {
    WeirdCanFrame out = {};
    bool extended = message.isExtendedId();
    out.id = extended ? message.getExtendedId() : message.getStandardId();
    out.flags = extended ? WEIRD_CAN_EXTENDED : 0;
    out.len = message.data_length;
    for (uint32_t i = 0; i < out.len && i < sizeof(out.data); ++i)
        out.data[i] = message.data[i];
    uint32_t status = weird_can_send(handle, &out);
    weirdSetLastError(status);
    return status == WEIRD_OK ? 1 : -static_cast<int>(status);
}
size_t WeirdCAN::available() {
    if (!waiting)
        waiting = weird_can_receive(handle, &frame) == WEIRD_OK;
    return waiting;
}
CanMsg WeirdCAN::read() {
    if (!available())
        return CanMsg();
    waiting = false;
    uint32_t flag = frame.flags & WEIRD_CAN_EXTENDED ? CanMsg::CAN_EFF_FLAG : 0;
    return CanMsg(frame.id | flag, frame.len, frame.data);
}
bool WeirdCAN::loopback(bool on) {
    uint32_t status = weird_can_self_test(handle, on);
    weirdSetLastError(status);
    return status == WEIRD_OK;
}
