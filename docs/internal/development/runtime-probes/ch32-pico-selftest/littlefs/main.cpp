#include <Arduino.h>
#include <LittleFS.h>
#include <weird/Watchdog.h>

// LittleFS on the ch32-pico's 2 KiB data partition. Send 't': mount (format
// only if mounting fails), bump /boots, rewrite /data, read both back.
static LittleFSFS files;
static unsigned failures;
static void check(unsigned id, bool ok, long value) {
    Serial.print(id);
    Serial.print(ok ? " ok " : " FAIL ");
    Serial.println(value);
    failures += !ok;
}

void setup() {
    Serial.begin(WEIRD_CONSOLE_BAUD);
}

void loop() {
    if (Serial.available() <= 0 || Serial.read() != 't')
        return;
    failures = 0;
    // RCC_RSTSCKR: bit 26 pin, 27 power-on, 28 software, 29 IWDG.
    Serial.print("0 info ");
    Serial.println(weird::resetFlags().value);
    bool mounted = files.begin();
    bool formatted = false;
    if (!mounted) {
        formatted = files.format();
        mounted = formatted && files.begin();
    }
    check(1, mounted, formatted);
    long boots = 0;
    if (files.exists("/boots")) {
        File f = files.open("/boots", FILE_READ);
        boots = f.parseInt();
        f.close();
    }
    File w = files.open("/boots", FILE_WRITE);
    w.print(boots + 1);
    w.close();
    File r = files.open("/boots", FILE_READ);
    long again = r.parseInt();
    r.close();
    check(2, again == boots + 1, again);
    File d = files.open("/data", FILE_WRITE);
    for (int i = 0; i < 300; i++)
        d.write(uint8_t(i * 7));
    d.close();
    File e = files.open("/data", FILE_READ);
    bool same = e.size() == 300;
    for (int i = 0; i < 300 && same; i++)
        same = e.read() == uint8_t(i * 7);
    e.close();
    check(3, same, 300);
    files.end();
    Serial.print(failures ? "FAILED " : "PASSED ");
    Serial.println(failures);
}
