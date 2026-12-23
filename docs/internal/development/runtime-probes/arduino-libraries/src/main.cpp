#include <Arduino.h>
#include <Adafruit_GFX.h>
#include <CRC32.h>
#include <Weird.h>

weird::Display screen;
weird::Touch touch;
weird::Watchdog watchdog;
unsigned long started;
weird::TouchReport previous[2]{};
unsigned back = 0;
void check(uint32_t status) {
    if (status != WEIRD_OK) {
        Serial.print("DISPLAY_FAIL "); Serial.println(status);
        for (;;) delay(1000);
    }
}
__attribute__((noinline)) void fault_site() { __asm__ volatile("unimp"); }
class Canvas : public Adafruit_GFX {
public:
    Canvas() : Adafruit_GFX(480, 272) {}
    void drawPixel(int16_t x, int16_t y, uint16_t color) override { check(screen.fillRect(x, y, 1, 1, color)); }
    void fillRect(int16_t x, int16_t y, int16_t w, int16_t h, uint16_t color) override {
        if (w > 0 && h > 0) check(screen.fillRect(x, y, w, h, color));
    }
    void drawFastVLine(int16_t x, int16_t y, int16_t h, uint16_t c) override { fillRect(x, y, 1, h, c); }
    void drawFastHLine(int16_t x, int16_t y, int16_t w, uint16_t c) override { fillRect(x, y, w, 1, c); }
    void writeFastVLine(int16_t x, int16_t y, int16_t h, uint16_t c) override { drawFastVLine(x, y, h, c); }
    void writeFastHLine(int16_t x, int16_t y, int16_t w, uint16_t c) override { drawFastHLine(x, y, w, c); }
    void writeFillRect(int16_t x, int16_t y, int16_t w, int16_t h, uint16_t c) override { fillRect(x, y, w, h, c); }
} canvas;
unsigned reports = 0;
void setup() {
    Serial.begin(115200);
    if (screen.begin() || touch.begin()) { Serial.println("LIBRARY_OPEN_FAIL"); for (;;) delay(1000); }
    const uint8_t known[] = {'1','2','3','4','5','6','7','8','9'};
    if (CRC32::calculate(known, sizeof(known)) != 0xcbf43926) { Serial.println("CRC_FAIL"); for (;;) delay(1000); }
    const auto clearStart = micros();
    canvas.fillScreen(0x001f);
    Serial.print("FULL_CLEAR_US "); Serial.println(micros() - clearStart);
    canvas.setTextColor(0xffff);
    canvas.setTextSize(2);
    canvas.setCursor(8, 8);
    canvas.println("Adafruit GFX + CRC32");
    canvas.drawCircle(240, 136, 40, 0xffe0);
    canvas.drawLine(0, 271, 479, 0, 0xf800);
    check(screen.present());
    delay(1000);
    // Initialize both buffers, then track each buffer's previous markers.
    for (unsigned i = 0; i < 2; ++i) {
        canvas.fillScreen(0x001f);
        check(screen.present());
    }
    Serial.println("LIBRARIES_DRAW_PASS: touch the screen");
    if (watchdog.begin(2000) != WEIRD_OK) {
        Serial.println("WDT_OPEN_FAIL");
        for (;;) delay(1000);
    }
    started = millis();
}
void loop() {
    if (millis() - started >= 60000) {
        Serial.println("INTENTIONAL_TRAP_AFTER_GFX: watchdog will reset the chip");
        Serial.flush();
        fault_site();
    }
    if (watchdog.feed() != WEIRD_OK) {
        Serial.println("WDT_FEED_FAIL");
        for (;;) delay(1000);
    }
    auto report = touch.read();
    if (report.status == WEIRD_OK) {
        ++reports;
        const auto drawStart = micros();
        for (uint32_t i = 0; i < previous[back].count; ++i) {
            const auto &finger = previous[back].contacts[i];
            canvas.fillRect(int16_t(finger.x) - 10, int16_t(finger.y) - 10, 21, 21, 0x001f);
        }
        for (uint32_t i = 0; i < report.count; ++i) canvas.fillCircle(report.contacts[i].x, report.contacts[i].y, 10, 0x07e0);
        const auto drawUs = micros() - drawStart;
        check(screen.present());
        const auto totalUs = micros() - drawStart;
        previous[back] = report;
        back ^= 1;
        // Bound serial reporting so the console cannot set the frame rate.
        static unsigned long lastReport = 0;
        if (millis() - lastReport >= 1000) {
            lastReport = millis();
            Serial.print("GFX_TOUCH "); Serial.print(reports); Serial.print(' '); Serial.print(report.count);
            Serial.print(" DRAW_US "); Serial.print(drawUs);
            Serial.print(" TOTAL_US "); Serial.println(totalUs);
        }
    } else if (report.status != WEIRD_WOULD_BLOCK) {
        Serial.print("TOUCH_FAIL "); Serial.println(report.status);
        for (;;) delay(1000);
    }
    delay(5);
}
