#include <LittleFS.h>
#include <weird/Storage.h>
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <utility>

extern "C" uint32_t weird_test_install(void);

static void transfer(const char *path, bool load) {
    weird::Storage storage;
    assert(storage.begin() == WEIRD_OK);
    FILE *image = fopen(path, load ? "rb" : "wb");
    assert(image);
    uint8_t block[4096];
    for (unsigned n = 0; n < storage.blocks().value; ++n) {
        if (load) {
            assert(fread(block, 1, sizeof block, image) == sizeof block);
            assert(storage.erase(n) == WEIRD_OK);
            assert(storage.program(n * sizeof block, block, sizeof block) == WEIRD_OK);
        } else {
            assert(storage.read(n * sizeof block, block, sizeof block) == WEIRD_OK);
            assert(fwrite(block, 1, sizeof block, image) == sizeof block);
        }
    }
    assert(fclose(image) == 0);
}

static void interoperability(const char *path) {
    transfer(path, true);
    LittleFSFS files;
    assert(files.begin());
    File input = files.open("/python.txt");
    char bytes[16] = {};
    assert(input.readBytes(bytes, sizeof bytes) == 12);
    assert(!strcmp(bytes, "from Python\n"));
    input.close();
    auto append = files.open("/python.txt", FILE_APPEND);
    assert(append.print("from Arduino\n") == 13);
    assert(append.sync());
    append.close();
    auto output = files.open("/arduino.txt", FILE_WRITE);
    assert(output.print("shared filesystem\n") == 18);
    assert(files.end()); // flushes output and invalidates its owner
    assert(!output);
    transfer(path, false);
}

int main() {
    assert(weird_test_install() == WEIRD_OK);
    if (const char *image = getenv("WEIRD_FS_IMAGE")) { interoperability(image); return 0; }
    LittleFSFS files, competitor;
    assert(!files.begin()); // erased volume must remain erased
    {
        weird::Storage raw;
        assert(raw.begin() == WEIRD_OK); // failed mount released ownership
        uint8_t bytes[4096];
        for (unsigned n = 0; n < raw.blocks().value; ++n) {
            assert(raw.read(n * sizeof bytes, bytes, sizeof bytes) == WEIRD_OK);
            for (auto byte : bytes) assert(byte == 0xff);
        }
        memset(bytes, 0x5a, sizeof bytes);
        assert(raw.program(0, bytes, sizeof bytes) == WEIRD_OK);
    }
    assert(!files.begin()); // an unknown nonempty volume is preserved too
    {
        weird::Storage raw;
        assert(raw.begin() == WEIRD_OK);
        uint8_t bytes[4096];
        assert(raw.read(0, bytes, sizeof bytes) == WEIRD_OK);
        for (auto byte : bytes) assert(byte == 0x5a);
    }
    assert(files.format());
    assert(files.begin() && files.begin());
    assert(!competitor.begin() && competitor.lastError() == -16);
    assert(!files.format() && files.lastError() == -16);
    assert(files.totalBytes() == 32 * 4096 && files.usedBytes() >= 8192);
    assert(!files.open(nullptr) && !files.open("relative", "w"));
    assert(!files.open("/bad", "rw") && !files.exists("/bad"));
    assert(files.mkdir("/data"));
    File file = files.open(String("/data/value.txt"), "w+");
    assert(file && !file.isDirectory());
    assert(file.print("hello") == 5 && file.position() == 5 && file.size() == 5);
    assert(file.read() == -1 && file.available() == 0);
    assert(file.seek(0));
    assert(file.peek() == 'h' && file.position() == 0 && file.available() == 5);
    file.setTimeout(7);
    File copy = file;
    assert(copy.getTimeout() == 7);
    assert(copy.read() == 'h' && file.position() == 1);
    File moved = std::move(copy);
    assert(!copy && moved);
    assert(moved.truncate(3) && file.size() == 3);
    assert(file.sync());
    moved.close();
    assert(!file && !moved);
    assert(file.read() == -1 && file.lastError() == -9);
    file = files.open("/data/value.txt", FILE_APPEND);
    assert(file.print("p!") == 2);
    assert(file.read() == -1); // access-mode errors must not hit lfs assertions
    file.close();
    file = files.open("/data/value.txt", "rb");
    assert(!file.getWriteError() && file.getTimeout() == 1000);
    assert(file.write('x') == 0 && file.getWriteError());
    assert(!file.truncate(1));
    char bytes[32] = {};
    assert(file.readBytes(bytes, sizeof bytes) == 5 && !strcmp(bytes, "help!"));
    assert(!file.seek(UINT32_MAX));
    assert(file.seek(0, SeekEnd) && file.position() == 5);
    assert(file.seek(0) && file.readStringUntil('!') == "help" && file.available() == 0);
    assert(file.seek(0) && file.readString() == "help!");
    file.close();
    File dir = files.open("/data/");
    assert(dir.isDirectory() && !strcmp(dir.name(), "data"));
    assert(!dir.openNextFile(FILE_WRITE));
    File child = dir.openNextFile();
    assert(child && !strcmp(child.name(), "value.txt") && !strcmp(child.path(), "/data/value.txt"));
    child.close();
    assert(!dir.openNextFile() && dir.lastError() == 0);
    dir.rewindDirectory();
    assert(dir.openNextFile());
    assert(!files.remove("/data") && !files.rmdir("/data/value.txt") && !files.rmdir("/data"));
    assert(files.rename("/data/value.txt", "/data/saved.txt"));
    assert(!files.exists("/data/value.txt") && files.exists("/data/saved.txt"));
    assert(files.end() && !dir);
    assert(files.begin());
    file = files.open("/data/saved.txt", "r+");
    assert(file.size() == 5);
    assert(file.seek(0) && file.print("HELLO") == 5);
    assert(files.end()); // flush unclosed file before releasing the Rust handle
    assert(!file && !file.seek(0));
    assert(competitor.begin());
    file = competitor.open("/data/saved.txt");
    assert(file.readBytes(bytes, 5) == 5 && !memcmp(bytes, "HELLO", 5));
    assert(competitor.end());
    File survivor;
    {
        LittleFSFS scoped;
        assert(scoped.begin());
        survivor = scoped.open("/data/saved.txt");
    }
    assert(!survivor && survivor.read() == -1);
    assert(files.begin());
    assert(files.remove("/data/saved.txt") && files.rmdir("/data"));
    {
        auto original = files.open("/truncate", FILE_WRITE);
        assert(original.print("long contents"));
    }
    {
        auto replacement = files.open("/truncate", FILE_WRITE);
        assert(replacement.size() == 0 && replacement.print("short"));
    }
    assert(files.open("/truncate").readString() == "short");
    file = files.open("/full", FILE_WRITE);
    uint8_t block[4096] = {};
    while (file.write(block, sizeof block) == sizeof block) {}
    assert(file.getWriteError() && file.lastError() == -28);
    file.close();
    assert(files.remove("/full"));
    for (unsigned n = 0; n < 300; ++n) {
        auto temporary = files.open("/cycle", FILE_WRITE);
        assert(temporary && temporary.print(n));
    }
    assert(files.end() && files.begin());
    file = files.open("/cycle");
    assert(file.readBytes(bytes, sizeof bytes) == 3 && !memcmp(bytes, "299", 3));
    puts("PASS: Arduino filesystem ownership, streams, directories, remount, full volume and reuse");
}
