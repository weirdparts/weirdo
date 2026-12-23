#include <Arduino.h>
#include <SPI.h>
#include <Wire.h>

// ch32-pico bus checks that need no wiring: SPI1 DMA and remap 2, and I2C1
// target mode. MISO levels come from the input pull on the MISO pad; MOSI and
// SCK are read back from INDR. The I2C target is driven by bit-banging a
// controller on its own pads as GPIO outputs (the trick the USART self-test
// uses for RX); the target's ACK and reply bits cannot reach the pads then.
// Send 't'; each line is "<id> ok|FAIL|info <value>", then PASSED/FAILED <n>.
#define REG(a) (*reinterpret_cast<volatile uint32_t *>(a))
#define GPIOA_INDR REG(0x40010808)
#define GPIOA_OUTDR REG(0x4001080C)
#define AFIO_PCFR1 REG(0x40010004)
#define SPI1_CTLR2 REG(0x40013004)
#define DMA1_CH2_CFGR REG(0x4002001C)
#define DMA1_CH2_MADDR REG(0x40020028)
#define DMA1_CH3_MADDR REG(0x4002003C)
#define I2C1_CTLR1 REG(0x40005400)
#define I2C1_CTLR2 REG(0x40005404)
#define I2C1_OADDR1 REG(0x40005408)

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
static bool level(pin_size_t pad) {
    return (GPIOA_INDR >> pad) & 1;
}
static volatile uint32_t &cfg(pin_size_t pad) {
    static const uint32_t offset[] = {0x00, 0x04, 0x1c}; // CFGLR, CFGHR, CFGXR
    return REG(0x40010800 + offset[pad / 8]);
}
static void setCfg(pin_size_t pad, uint32_t value) {
    unsigned shift = (pad % 8) * 4;
    cfg(pad) = (cfg(pad) & ~(0xfu << shift)) | value << shift;
}
static const uint32_t OUTPUT_PP = 0b0011, INPUT_PULL = 0b1000, AF_PP = 0b1011;
static void setPull(pin_size_t pad, bool up) {
    if (up)
        GPIOA_OUTDR |= 1u << pad;
    else
        GPIOA_OUTDR &= ~(1u << pad);
}
static void pullMiso(pin_size_t pad, bool up) {
    setCfg(pad, INPUT_PULL);
    setPull(pad, up);
    delay(1);
}
static bool all(const uint8_t *bytes, size_t n, uint8_t value) {
    for (size_t i = 0; i < n; i++)
        if (bytes[i] != value)
            return false;
    return true;
}

// A pad is back with the platform if a plain GPIO handle can take it. Never
// pinMode() a pad a later driver needs: the core keeps that handle.
static bool returned(pin_size_t pad) {
    auto r = weird_gpio_open(pad, WEIRD_INPUT, 0);
    if (r.status != WEIRD_OK)
        return false;
    weird_close(r.value);
    return true;
}

static uint8_t big[4096];
static const uint8_t pattern[64] = {1, 2, 3, 4}; // in flash: polled, not DMA

static void testSpiDma() {
    SPI.begin(); // board default: remap 0, PA5/PA7/PA6
    check(300, SPI.lastError() == WEIRD_OK, SPI.lastError());
    SPI.beginTransaction(SPISettings(6000000, MSBFIRST, SPI_MODE0));
    pullMiso(6, true);
    memset(big, 0x5a, sizeof big);
    unsigned long start = micros();
    SPI.transfer(big, sizeof big);
    unsigned long took = micros() - start;
    check(301, SPI.lastError() == WEIRD_OK && all(big, sizeof big, 0xff), big[0]);
    // The RX channel was programmed with this buffer and has finished.
    check(302, DMA1_CH2_MADDR == uint32_t(big) && (DMA1_CH2_CFGR & 1) == 0 && (SPI1_CTLR2 & 3) == 0,
          long(DMA1_CH2_MADDR - uint32_t(big)));
    info(303, took); // 4096 bytes at 6 MHz: about 5.5 ms of shifting
    // Full speed: SCK = HCLK / 2 leaves 16 CPU cycles per byte for both
    // channels. A lost byte is reported as WEIRD_IO (overrun), not a hang.
    SPI.endTransaction();
    SPI.beginTransaction(SPISettings(24000000, MSBFIRST, SPI_MODE0));
    memset(big, 0x5a, sizeof big);
    SPI.transfer(big, sizeof big);
    check(307, SPI.lastError() == WEIRD_OK && all(big, sizeof big, 0xff), SPI.lastError());
    SPI.endTransaction();
    SPI.beginTransaction(SPISettings(6000000, MSBFIRST, SPI_MODE0));
    pullMiso(6, false);
    memset(big, 0x5a, 512);
    noInterrupts(); // the blocking DMA path polls the channel counter
    SPI.transfer(big, 512);
    interrupts();
    check(304, SPI.lastError() == WEIRD_OK && all(big, 512, 0x00), big[0]);
    // A short transfer is polled and leaves the DMA registers untouched.
    uint8_t small[8];
    memset(small, 0x5a, sizeof small);
    uint32_t before = DMA1_CH2_MADDR;
    SPI.transfer(small, sizeof small);
    check(305, all(small, sizeof small, 0x00) && DMA1_CH2_MADDR == before, small[0]);
    SPI.endTransaction();
    SPI.end();
    // Through the C ABI with separate buffers: TX in flash, RX in SRAM. DMA
    // cannot reach flash, so this one is polled.
    uint32_t txBefore = DMA1_CH3_MADDR;
    auto opened = weird_spi_open(1, 5, 7, 6);
    WeirdResult flash = {opened.status, 0};
    if (opened.status == WEIRD_OK) {
        weird_spi_configure(opened.value, 1000000, 0, 0);
        memset(big, 0, sizeof pattern);
        pullMiso(6, true);
        flash = weird_spi_transfer(opened.value, pattern, big, sizeof pattern, 0);
        weird_close(opened.value);
    }
    check(306, flash.status == WEIRD_OK && flash.value == sizeof pattern &&
                   all(big, sizeof pattern, 0xff) && DMA1_CH3_MADDR == txBefore,
          flash.status * 1000L + flash.value);
    check(308, returned(5) && returned(6) && returned(7), 0);
}

static void testSpiRemap2() {
    // Remap 0 must be released first; Wire is not running, so PA10/PA11 are free.
    check(310, !SPI.setPins(11, 9, 10) || (SPI.begin(), SPI.lastError() == WEIRD_INVALID_ARGUMENT),
          SPI.lastError());
    SPI.end();
    SPI.setPins(11, 10, 9); // PA11 SCK, PA10 MOSI, PA9 MISO
    SPI.begin();
    check(311, SPI.lastError() == WEIRD_OK && (AFIO_PCFR1 & 3) == 2, AFIO_PCFR1 & 3);
    SPI.beginTransaction(SPISettings(1000000, MSBFIRST, SPI_MODE0));
    pullMiso(9, true);
    uint8_t high = SPI.transfer(0x00);
    memset(big, 0, 100);
    SPI.transfer(big, 100); // DMA on remap 2
    bool dmaHigh = all(big, 100, 0xff);
    pullMiso(9, false);
    uint8_t low = SPI.transfer(0xff);
    check(312, high == 0xff && low == 0x00 && dmaHigh, high << 8 | low);
    bool idle0 = level(11);
    SPI.endTransaction();
    SPI.beginTransaction(SPISettings(187500, MSBFIRST, SPI_MODE0));
    unsigned highs[2] = {};
    const uint8_t patterns[] = {0xff, 0x00};
    for (unsigned n = 0; n < 2; n++) {
        REG(0x4001300C) = patterns[n]; // SPI1 DATAR
        unsigned long start = micros();
        while (micros() - start < 40)
            highs[n] += level(10);
        while (!(REG(0x40013008) & 1)) {} // RXNE
        (void)REG(0x4001300C);
    }
    check(313, highs[0] > 0 && highs[1] == 0, highs[0] * 1000 + highs[1]);
    SPI.endTransaction();
    SPI.beginTransaction(SPISettings(1000000, MSBFIRST, SPI_MODE2));
    SPI.transfer(0x00);
    bool idle2 = level(11);
    check(314, !idle0 && idle2, idle0 * 10 + idle2);
    SPI.endTransaction();
    SPI.end();
    SPI.setPins(5, 7, 6);
    check(315, returned(9) && returned(10) && returned(11), 0);
}

// Bit-banged controller on PA10 (SCL) and PA11 (SDA) driven as push-pull
// GPIO. It is a test-method stand-in, not a bus: it cannot see the target's
// ACK, reply bits or clock stretching. To approximate honouring stretching it
// pauses after every ACK clock, where the target holds SCL (ADDR, RxNE, TxE).
// Its results are reported as `info`; the wired test decides.
static const pin_size_t SCL_PAD = 10, SDA_PAD = 11;
static void line(pin_size_t pad, bool high) {
    setPull(pad, high);
    delayMicroseconds(100);
}
static void drive() {
    setPull(SCL_PAD, true);
    setPull(SDA_PAD, true);
    setCfg(SCL_PAD, OUTPUT_PP);
    setCfg(SDA_PAD, OUTPUT_PP);
    delayMicroseconds(200);
}
static void release() {
    setCfg(SCL_PAD, AF_PP);
    setCfg(SDA_PAD, AF_PP);
}
static void start() {
    line(SDA_PAD, false);
    line(SCL_PAD, false);
}
static void stop() {
    line(SDA_PAD, false);
    line(SCL_PAD, true);
    line(SDA_PAD, true);
}
// Eight bits MSB first, then the ACK slot with SDA high (the target's ACK
// cannot reach the pad), then a stretch-length pause with SCL low.
static void sendByte(uint8_t value) {
    for (int bit = 7; bit >= 0; bit--) {
        line(SDA_PAD, (value >> bit) & 1);
        line(SCL_PAD, true);
        line(SCL_PAD, false);
    }
    line(SDA_PAD, true);
    line(SCL_PAD, true);
    line(SCL_PAD, false);
    delay(2);
}
static void controllerWrite(uint8_t address, const uint8_t *bytes, size_t n) {
    drive();
    stop(); // a STOP clears BUSY latched while the lines floated low
    start();
    sendByte(address << 1);
    for (size_t i = 0; i < n; i++)
        sendByte(bytes[i]);
    stop();
    release();
}
static void controllerRead(uint8_t address, size_t n) {
    drive();
    stop();
    start();
    sendByte(address << 1 | 1);
    for (size_t i = 0; i < n; i++)
        sendByte(0xff); // SDA high: each read byte, and finally a NACK
    stop();
    release();
}
// A START immediately followed by STOP, addressing nobody.
static void startStop() {
    drive();
    stop();
    start();
    line(SCL_PAD, true);
    line(SDA_PAD, true);
    release();
}

static volatile int receivedCount = -1;
static volatile unsigned requests;
static uint8_t received[8];
static void onReceive(int count) {
    receivedCount = count;
    for (int i = 0; i < count && i < int(sizeof received); i++)
        received[i] = Wire.read();
}
static void onRequest() {
    requests++;
    Wire.write(uint8_t(0xa5));
}
// count * 0x10000 + first two bytes; -65536 means no callback, then reset.
static long takeReceived() {
    delay(2);
    long value = receivedCount * 0x10000L + received[0] * 0x100 + received[1];
    receivedCount = -1;
    received[0] = received[1] = 0;
    return value;
}

static void testI2cTarget() {
    Wire.begin(uint8_t(0x07));
    check(320, Wire.lastError() == WEIRD_INVALID_ARGUMENT, Wire.lastError());
    Wire.begin(uint8_t(0x78));
    check(321, Wire.lastError() == WEIRD_INVALID_ARGUMENT, Wire.lastError());
    Wire.onReceive(onReceive);
    Wire.onRequest(onRequest);
    Wire.begin(uint8_t(0x42)); // board [buses.i2c1]: PA10 SCL, PA11 SDA
    check(322, Wire.lastError() == WEIRD_OK, Wire.lastError());
    // OADDR1 address bits 7:1 and ADDMODE clear. Bit 14 reads back as 0 on
    // the X035 (WCH's header defines no bit there), so it is not compared.
    check(323, (I2C1_OADDR1 & 0x83ff) == 0x42 << 1, I2C1_OADDR1);
    // CTLR1 PE and ACK; CTLR2 ITERREN and ITEVTEN.
    check(324, (I2C1_CTLR1 & 0x401) == 0x401 && (I2C1_CTLR2 & 0x300) == 0x300,
          (I2C1_CTLR1 & 0xffff) << 16 | (I2C1_CTLR2 & 0xffff));
    // Master operations are refused on a target.
    Wire.beginTransmission(0x50);
    Wire.write(uint8_t(1));
    check(325, Wire.endTransmission() == 4, Wire.lastError());
    // The pads are owned while the target runs.
    check(326, !returned(SCL_PAD) && !returned(SDA_PAD), 0);

    // Bit-banged transactions: info only (expected values in the record).
    const uint8_t sent[] = {0x5a, 0xc3};
    takeReceived();
    controllerWrite(0x42, sent, 2);
    info(340, takeReceived()); // expect 0x25ac3 (2 bytes 5a c3)
    startStop();
    info(341, takeReceived()); // expect -65536: nothing left to deliver
    controllerWrite(0x43, sent, 2);
    info(342, takeReceived()); // expect -65536: another address
    requests = 0;
    controllerRead(0x42, 2);
    delay(2);
    info(343, requests); // expect 1
    controllerWrite(0x42, sent + 1, 1);
    info(344, takeReceived()); // expect 0x1c300 (1 byte c3)
    controllerWrite(0x42, nullptr, 0);
    info(345, takeReceived()); // expect 0 (an address-only scan)
    startStop();
    info(346, takeReceived()); // expect -65536

    Wire.end();
    check(331, Wire.lastError() == WEIRD_OK && (I2C1_CTLR1 & 1) == 0, I2C1_CTLR1 & 0xffff);
    check(332, returned(SCL_PAD) && returned(SDA_PAD), 0);
    Wire.begin(); // back to the controller role
    check(333, Wire.lastError() == WEIRD_OK, Wire.lastError());
    Wire.end();
    check(334, Wire.lastError() == WEIRD_OK && returned(SCL_PAD) && returned(SDA_PAD),
          Wire.lastError());
}

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
}

void loop() {
    if (Serial.available() <= 0 || Serial.read() != 't')
        return;
    failures = 0;
    testSpiDma();
    // The target runs before remap 2, which also uses PA10/PA11.
    testI2cTarget();
    testSpiRemap2();
    Serial.print(failures ? "FAILED " : "PASSED ");
    Serial.println(failures);
}
