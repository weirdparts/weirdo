#include <Arduino.h>
#include <SPI.h>
#include <Wire.h>
#include <weird/Storage.h>
#include <weird/Uart.h>
#include <weird/Watchdog.h>

// ch32-pico self-checks that need no wiring. Pad levels are read back from
// INDR. UART RX bits and EXTI edges come from briefly driving the unconnected
// input pad as a GPIO output: pull-downs have no visible effect on PA16-PA23
// or port B, and the EXTI and USART inputs still see an output pad's level.
// Send 't'; each line is "<id> ok|FAIL|info <value>", then PASSED/FAILED <n>.
#define REG(a) (*reinterpret_cast<volatile uint32_t *>(a))
#define GPIOA_CFGLR REG(0x40010800)
#define GPIOA_INDR REG(0x40010808)
#define GPIOA_OUTDR REG(0x4001080C)
#define GPIOB_INDR REG(0x40010C08)
#define GPIOB_OUTDR REG(0x40010C0C)

static unsigned failures;
static void check(unsigned id, bool ok, long value) {
    Serial.print(id);
    Serial.print(ok ? " ok " : " FAIL ");
    Serial.println(value);
    failures += !ok;
}
static void info(unsigned id, long value) {
    Serial.print(id);
    Serial.print(" info ");
    Serial.println(value);
}
static volatile uint32_t &indr(pin_size_t pad) {
    return pad < 32 ? GPIOA_INDR : GPIOB_INDR;
}
static volatile uint32_t &outdr(pin_size_t pad) {
    return pad < 32 ? GPIOA_OUTDR : GPIOB_OUTDR;
}
static bool level(pin_size_t pad) {
    return (indr(pad) >> (pad % 32)) & 1;
}
static unsigned highPercent(pin_size_t pad) {
    delay(2); // a new duty takes effect at the next 1 ms period
    unsigned long high = 0, total = 0, start = micros();
    while (micros() - start < 20000) {
        high += level(pad);
        total++;
    }
    return high * 100 / total;
}
static unsigned risingEdges(pin_size_t pad, unsigned long us) {
    unsigned edges = 0;
    bool last = level(pad);
    unsigned long start = micros();
    while (micros() - start < us) {
        bool now = level(pad);
        edges += now && !last;
        last = now;
    }
    return edges;
}
static volatile uint32_t &cfg(pin_size_t pad) {
    static const uint32_t offset[] = {0x00, 0x04, 0x1c}; // CFGLR, CFGHR, CFGXR
    return REG((pad < 32 ? 0x40010800 : 0x40010C00) + offset[(pad % 32) / 8]);
}
static void setCfg(pin_size_t pad, uint32_t value) {
    unsigned shift = (pad % 8) * 4;
    cfg(pad) = (cfg(pad) & ~(0xfu << shift)) | value << shift;
}
static const uint32_t OUTPUT_PP = 0b0011, INPUT_PULL = 0b1000;
// Selects the pull of an INPUT_PULL pad, or the level of an output.
static void setPull(pin_size_t pad, bool up) {
    if (up)
        outdr(pad) |= 1u << (pad % 32);
    else
        outdr(pad) &= ~(1u << (pad % 32));
}

static void testAdc() {
    analogReadResolution(12);
    int vbus = analogRead(WEIRD_PIN_VBUS_SENSE); // ~5.3 V / 11 of 3.3 V
    check(1, weirdLastError() == WEIRD_OK && vbus > 450 && vbus < 750, vbus);
    analogRead(8); // PA8 has no ADC channel
    check(2, weirdLastError() == WEIRD_NOT_SUPPORTED, weirdLastError());
    analogRead(0);
    check(3, weirdLastError() == WEIRD_OK, weirdLastError());
    pinMode(0, INPUT);
    pinMode(WEIRD_PIN_VBUS_SENSE, INPUT);
}

static void testPwm() {
    analogWriteResolution(8);
    analogWrite(6, 64); // PA6, TIM3 remap 0 CH1
    check(10, weirdLastError() == WEIRD_OK, weirdLastError());
    unsigned p = highPercent(6);
    check(11, p >= 20 && p <= 30, p);
    analogWrite(7, 192); // PA7, same timer and remap
    check(12, weirdLastError() == WEIRD_OK, weirdLastError());
    p = highPercent(7);
    check(13, p >= 70 && p <= 80, p);
    unsigned f = risingEdges(6, 100000);
    check(14, f >= 98 && f <= 102, f); // 1 kHz over 100 ms
    analogWrite(4, 128); // PA4 needs TIM3 remap 3 while remap 0 runs
    check(15, weirdLastError() == WEIRD_BUSY, weirdLastError());
    analogWrite(42, 128); // PB10, TIM1 remap 2 CH2
    check(16, weirdLastError() == WEIRD_OK, weirdLastError());
    p = highPercent(42);
    check(17, p >= 45 && p <= 55, p);
    analogWrite(43, 255); // PB11, TIM1 CH3
    p = highPercent(43);
    analogWrite(43, 0);
    p = p * 1000 + highPercent(43);
    check(18, p == 100000, p);
    pinMode(6, INPUT);
    pinMode(7, INPUT);
    analogWrite(37, 128); // PB5, TIM3 remap 1 CH2 once remap 0 is released
    check(19, weirdLastError() == WEIRD_OK, weirdLastError());
    p = highPercent(37);
    check(20, p >= 45 && p <= 55, p);
    pinMode(37, INPUT);
    analogWrite(4, 64); // PA4, TIM3 remap 3 CH2
    check(21, weirdLastError() == WEIRD_OK, weirdLastError());
    p = highPercent(4);
    check(22, p >= 20 && p <= 30, p);
    info(24, risingEdges(4, 100000));
    pinMode(4, INPUT);
    pinMode(42, INPUT);
    pinMode(43, INPUT);
    check(23, weirdLastError() == WEIRD_OK, weirdLastError());
}

static volatile unsigned edges;
static void onEdge() { edges++; }
static void testExti() {
    // PA16..PA23 (not PA21) use EXTI lines 16-23; PA12 covers EXTI15_8.
    const pin_size_t pins[] = {12, 16, 17, 18, 19, 20, 22, 23};
    unsigned id = 30;
    for (pin_size_t pin : pins) {
        pinMode(pin, INPUT_PULLUP);
        delay(1);
        edges = 0;
        attachInterrupt(pin, onEdge, CHANGE);
        bool attached = weirdLastError() == WEIRD_OK;
        setCfg(pin, OUTPUT_PP);
        for (unsigned i = 0; i < 10; i++) {
            setPull(pin, false);
            delay(1);
            setPull(pin, true);
            delay(1);
        }
        setCfg(pin, INPUT_PULL);
        detachInterrupt(pin);
        unsigned seen = edges;
        check(id++, attached && seen == 20, attached ? seen : -1);
        pinMode(pin, INPUT);
    }
    // Pins with the same number share a line: PB1 is refused while PA1 holds line 1.
    pinMode(1, INPUT_PULLUP);
    attachInterrupt(1, onEdge, CHANGE);
    pinMode(33, INPUT_PULLUP);
    attachInterrupt(33, onEdge, CHANGE);
    check(id++, weirdLastError() == WEIRD_BUSY, weirdLastError());
    detachInterrupt(1);
    pinMode(1, INPUT);
    pinMode(33, INPUT);
}

struct Route {
    uint8_t index, tx, rx;
};
// Pads as port * 32 + pin. PB0/PB1 (USART4 remap 0) are skipped: PB0 is the
// VBUS sense divider.
static const Route routes[] = {
    {1, 42, 43}, {1, 10, 11}, {1, 7, 34}, {2, 2, 3},  {2, 20, 19},
    {2, 15, 16}, {3, 35, 36}, {4, 5, 9},  {4, 41, 10},
};
// A pad is back with the platform if a plain GPIO handle can take it.
static bool returned(pin_size_t pad) {
    auto r = weird_gpio_open(pad, WEIRD_INPUT, 0);
    if (r.status != WEIRD_OK)
        return false;
    weird_close(r.value);
    return true;
}
static void inject(pin_size_t rx, const uint8_t *bytes, unsigned count) {
    setPull(rx, true);
    setCfg(rx, OUTPUT_PP);
    for (unsigned n = 0; n < count; n++) {
        uint16_t frame = 0x200 | bytes[n] << 1; // start, 8 data LSB first, stop
        unsigned long start = micros();
        for (unsigned bit = 0; bit < 10; bit++) {
            while (micros() - start < bit * 833UL) {}
            setPull(rx, (frame >> bit) & 1);
        }
        while (micros() - start < 10 * 833UL) {}
    }
    setCfg(rx, INPUT_PULL);
}
static void testUart() {
    weird::Uart refused;
    check(50, refused.begin(2, 16, 15, 1200) == WEIRD_INVALID_ARGUMENT, 0);
    check(51, refused.begin(4, 80, 81, 1200) == WEIRD_INVALID_ARGUMENT, 0);
    check(52, refused.begin(5, 2, 3, 1200) == WEIRD_NOT_SUPPORTED, 0);
    unsigned id = 60;
    for (const Route &r : routes) {
        weird::Uart uart;
        uint32_t status = uart.begin(r.index, r.tx, r.rx, 1200);
        delay(12); // enabling TX sends one idle frame
        bool idle = level(r.tx);
        uint8_t zero = 0;
        uart.write(&zero, 1);
        unsigned long start = micros();
        bool low = false;
        while (micros() - start < 2000)
            low |= !level(r.tx);
        start = millis();
        while (uart.flush() == WEIRD_WOULD_BLOCK && millis() - start < 100) {}
        // Anything received before injection is a stray byte from opening.
        uint8_t stray[8];
        auto pre = uart.read(stray, sizeof stray);
        if (pre.status != WEIRD_OK || pre.value)
            info(90 + (id - 60) / 2, pre.status * 100 + pre.value);
        const uint8_t sent[] = {0x55, 0xa3};
        inject(r.rx, sent, 2);
        delay(5);
        uint8_t got[4] = {};
        auto read = uart.read(got, sizeof got);
        bool rx = read.status == WEIRD_OK && read.value == 2 && got[0] == 0x55 && got[1] == 0xa3;
        bool tx = status == WEIRD_OK && idle && low;
        long value = r.index * 100000L + r.tx * 100 + r.rx;
        check(id++, tx && rx, value);
        if (!(tx && rx))
            info(id - 1, status * 100000L + idle * 10000 + low * 1000 + read.status * 100 + read.value * 10 + (got[0] == 0x55));
        check(id++, uart.end() == WEIRD_OK && returned(r.tx) && returned(r.rx), 0);
    }
}

static void testStorage() {
    weird::Storage s;
    uint32_t status = s.begin();
    check(100, status == WEIRD_OK, status);
    check(101, s.blockSize().value == 256, s.blockSize().value);
    uint32_t blocks = s.blocks().value;
    check(102, blocks == 8, blocks);
    uint8_t boots = 0;
    s.read((blocks - 1) * 256, &boots, 1);
    info(103, boots);
    check(104, s.erase(0) == WEIRD_OK, 0);
    uint8_t bytes[8];
    s.read(0, bytes, sizeof bytes);
    check(105, bytes[0] == 0xff && bytes[7] == 0xff, bytes[0]);
    const uint8_t text[] = "weird";
    check(106, s.program(3, text, 5) == WEIRD_OK, 0);
    s.read(0, bytes, sizeof bytes);
    check(107, memcmp(bytes + 3, text, 5) == 0 && bytes[2] == 0xff, bytes[3]);
    const uint8_t clear = 0x00, set = 0xff;
    check(108, s.program(3, &clear, 1) == WEIRD_OK, 0);
    check(109, s.program(3, &set, 1) == WEIRD_IO, 0);
    check(110, s.erase(blocks) == WEIRD_INVALID_ARGUMENT, 0);
    s.read(4, bytes, 1);
    check(111, bytes[0] == 'e', bytes[0]);
    uint8_t next = boots == 0xff ? 1 : boots + 1;
    s.erase(blocks - 1);
    check(112, s.program((blocks - 1) * 256, &next, 1) == WEIRD_OK, next);
}

static void testSpi() {
    SPI.begin();
    check(120, SPI.lastError() == WEIRD_OK, SPI.lastError());
    SPI.beginTransaction(SPISettings(1000000, MSBFIRST, SPI_MODE0));
    // Pull MISO (PA6) with its input pull to read a known level.
    setCfg(6, INPUT_PULL);
    setPull(6, true);
    delay(1);
    uint8_t high = SPI.transfer(0x00);
    setPull(6, false);
    delay(1);
    uint8_t low = SPI.transfer(0xff);
    check(121, high == 0xff && low == 0x00, high << 8 | low);
    bool idle0 = level(5); // SCK idles low in mode 0
    SPI.endTransaction();
    // MOSI (PA7): start a byte at the slowest clock by writing the data
    // register directly and sample the pad while the hardware shifts it.
    SPI.beginTransaction(SPISettings(187500, MSBFIRST, SPI_MODE0));
    unsigned highs[2] = {};
    const uint8_t patterns[] = {0xff, 0x00};
    for (unsigned n = 0; n < 2; n++) {
        REG(0x4001300C) = patterns[n]; // SPI1 DATAR
        unsigned long start = micros();
        while (micros() - start < 40)
            highs[n] += level(7);
        while (!(REG(0x40013008) & 1)) {} // RXNE
        (void)REG(0x4001300C);
    }
    check(122, highs[0] > 0 && highs[1] == 0, highs[0] * 1000 + highs[1]);
    SPI.endTransaction();
    SPI.beginTransaction(SPISettings(1000000, MSBFIRST, SPI_MODE2));
    SPI.transfer(0x00);
    bool idle2 = level(5); // and high in mode 2
    check(123, !idle0 && idle2, idle0 * 10 + idle2);
    setPull(6, true);
    uint8_t buffer[70];
    memset(buffer, 0x5a, sizeof buffer);
    SPI.transfer(buffer, sizeof buffer);
    check(124, SPI.lastError() == WEIRD_OK && buffer[0] == 0xff && buffer[69] == 0xff, buffer[0]);
    SPI.endTransaction();
    SPI.end();
    pinMode(5, INPUT);
    check(125, weirdLastError() == WEIRD_OK, weirdLastError());
}

static void testI2c() {
    Wire.begin(); // board [buses.i2c1]: PA10 SCL, PA11 SDA
    check(140, Wire.lastError() == WEIRD_OK, Wire.lastError());
    info(141, level(10) * 10 + level(11));
    unsigned long start = millis();
    Wire.beginTransmission(0x3c);
    Wire.write(uint8_t(0));
    uint8_t result = Wire.endTransmission();
    unsigned long took = millis() - start;
    // No pull-ups: the lines float low and the bus error is reported at once.
    // Floating lines usually read low (bus error at once); if they still hold
    // charge high, START goes out and the address phase times out instead.
    check(142, (result == 4 || result == 5) && took < 100, result * 1000 + took);
    Wire.setClock(400000);
    check(143, Wire.lastError() == WEIRD_OK, Wire.lastError());
    Wire.setClock(123456);
    check(144, Wire.lastError() == WEIRD_NOT_SUPPORTED, Wire.lastError());
    Wire.end();
    pinMode(10, INPUT);
    check(145, weirdLastError() == WEIRD_OK, weirdLastError());
    check(146, !Wire.setPins(11, 10) || (Wire.begin(), Wire.lastError() == WEIRD_INVALID_ARGUMENT), Wire.lastError());
    Wire.end();
    Wire.setPins(10, 11);
}

// Which pads follow their internal pull? Unconnected header and pad GPIO.
static void probePulls() {
    const pin_size_t pads[] = {0,  1,  2,  3,  4,  5,  6,  7,  8,  9,  10, 11, 12, 13,
                               14, 15, 16, 17, 18, 19, 20, 22, 23, 33, 34, 36, 37, 38,
                               39, 40, 41, 42, 43, 44, 45, 70, 71};
    for (pin_size_t pad : pads) {
        pinMode(pad, INPUT_PULLDOWN);
        delay(2);
        int down = digitalRead(pad);
        pinMode(pad, INPUT_PULLUP);
        delay(2);
        int up = digitalRead(pad);
        pinMode(pad, INPUT);
        // Pull-downs only take visible effect on PA0-PA15.
        check(200 + pad, up == 1 && (pad >= 16 || down == 0), down * 10 + up);
    }
}

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
}

void loop() {
    if (Serial.available() <= 0)
        return;
    int command = Serial.read();
    if (command == 'f') {
        info(9, weird::resetFlags().value);
        return;
    }
    if (command != 't')
        return;
    failures = 0;
    info(9, weird::resetFlags().value);
    // The Arduino core keeps a GPIO handle for every pin pinMode/analog*
    // touches, so the drivers that claim pads directly run first.
    testUart();
    testSpi();
    testI2c();
    testStorage();
    testAdc();
    testPwm();
    testExti();
    probePulls();
    Serial.print(failures ? "FAILED " : "PASSED ");
    Serial.println(failures);
}
