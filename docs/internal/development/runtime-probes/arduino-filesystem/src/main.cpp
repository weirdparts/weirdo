#include <Arduino.h>
#include <LittleFS.h>
#include <weird/Watchdog.h>

LittleFSFS files;
constexpr const char *scratch = "/weird-arduino-fs-test";
constexpr const char *persisted = "/weird-arduino-fs-validation.txt";

void require(bool condition, const char *phase) {
    if (condition) return;
    Serial.print("ARDUINO_FS_FAIL ");
    Serial.print(phase);
    Serial.print(" error=");
    Serial.println(files.lastError());
    files.end();
    for (;;) delay(1000);
}
void sentinels() {
    auto saved = files.open("/weird-validation.txt");
    require(saved && saved.size() == 5200, "saved file size");
    for (unsigned n = 0; n < 200; ++n)
        require(saved.readStringUntil('\n') == "weird storage persistence", "saved file data");
    saved.close();
    auto finalizer = files.open("/finalizer.txt");
    require(finalizer && finalizer.readString() == "flushed on soft reset", "finalizer file");
}
void setup() {
    Serial.begin(115200);
    Serial.println("ARDUINO_FS_BEGIN");
    require(files.begin(), "mount existing volume");
    sentinels();
    require(!files.exists(scratch) && !files.exists(persisted), "scratch paths already exist");
    require(files.mkdir(scratch), "mkdir");
    auto data = files.open("/weird-arduino-fs-test/data", "w+");
    require(data, "open");
    uint8_t bytes[256];
    for (unsigned n = 0; n < sizeof bytes; ++n) bytes[n] = n;
    for (unsigned n = 0; n < 40; ++n)
        require(data.write(bytes, sizeof bytes) == sizeof bytes, "multi-block write");
    require(data.sync() && data.size() == 10240 && data.seek(0), "sync and seek");
    for (unsigned n = 0; n < 10240; ++n)
        require(data.read() == static_cast<int>(n % 256), "multi-block read");
    File alias = data;
    require(alias.seek(17) && data.position() == 17, "shared cursor");
    alias.close();
    require(!data, "shared close");
    require(files.rename("/weird-arduino-fs-test/data", "/weird-arduino-fs-test/renamed"), "rename");
    auto dir = files.open(scratch);
    auto child = dir.openNextFile();
    require(child && String(child.name()) == "renamed" && !dir.openNextFile(), "directory iteration");
    require(files.end() && !child && !dir, "unmount invalidates files");
    require(files.begin(), "remount");
    require(files.open("/weird-arduino-fs-test/renamed").size() == 10240, "remount contents");
    require(files.remove("/weird-arduino-fs-test/renamed") && files.rmdir(scratch), "scratch cleanup");
    auto output = files.open(persisted, FILE_WRITE);
    require(output && output.print("Arduino LittleFS persistence\n") == 29, "persistence write");
    require(output.sync(), "persistence sync");
    output.close();
    sentinels();
    require(files.end(), "final unmount");
    Serial.println("ARDUINO_FS_PASS returning to installed MicroPython");
    Serial.flush();
    delay(250);
    weird::reset();
}
void loop() { delay(1000); }
