#include <Arduino.h>
#include <LittleFS.h>

LittleFSFS files;

void setup() {
    Serial.begin(115200);
    if (!files.begin()) {
        Serial.print("Filesystem not mounted; contents preserved. Error: ");
        Serial.println(files.lastError());
        return;
    }

    // Appending is intentional. This example writes only its own log file.
    File log = files.open("/arduino-example.txt", FILE_APPEND);
    if (!log || log.println("Hello from Arduino") != 20 || !log.sync()) {
        Serial.println("Could not append the example log");
        return;
    }
    log.close();

    File input = files.open("/arduino-example.txt");
    if (!input) {
        Serial.println("Could not reopen the example log");
        return;
    }
    while (input.available()) Serial.write(static_cast<uint8_t>(input.read()));
    input.close();

    File root = files.open("/");
    while (File entry = root.openNextFile()) {
        Serial.print(entry.isDirectory() ? "Directory: " : "File: ");
        Serial.println(entry.name());
    }
    if (!files.end()) Serial.println("Filesystem flush failed");
}

void loop() { delay(1000); }
