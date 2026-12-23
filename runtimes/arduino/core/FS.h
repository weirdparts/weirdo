#pragma once
#include <Arduino.h>

// ESP-style string modes. FILE_WRITE truncates; FILE_APPEND preserves contents.
#define FILE_READ "r"
#define FILE_WRITE "w"
#define FILE_APPEND "a"

namespace fs {
enum SeekMode { SeekSet = 0, SeekCur = 1, SeekEnd = 2 };
struct FileState;
struct Volume;

// Copies share a cursor. close() closes every copy; destruction closes the last.
class File : public Stream {
    FileState *state = nullptr;
    explicit File(FileState *value) : state(value) {}
    void release();
    friend class FS;
public:
    File() = default;
    File(const File &other);
    File &operator=(const File &other);
    File(File &&other) noexcept;
    File &operator=(File &&other) noexcept;
    ~File();
    using Print::write;
    size_t write(uint8_t byte) override;
    size_t write(const uint8_t *buffer, size_t length) override;
    int read() override;
    int read(uint8_t *buffer, size_t length);
    size_t readBytes(char *buffer, size_t length);
    size_t readBytes(uint8_t *buffer, size_t length) { return readBytes(reinterpret_cast<char *>(buffer), length); }
    String readString();
    String readStringUntil(char terminator);
    int peek() override;
    int available() override;
    void flush() override;
    bool sync();
    bool seek(uint32_t offset, SeekMode mode = SeekSet);
    bool truncate(uint32_t length);
    size_t position() const;
    size_t size() const;
    const char *name() const;
    const char *path() const;
    bool isDirectory() const;
    File openNextFile(const char *mode = FILE_READ);
    void rewindDirectory();
    void close();
    operator bool() const;
    int lastError() const;
};

// Owns the board's configured filesystem partition. Calls are synchronous and
// must be serialized by the sketch; never call filesystem methods from an ISR.
class FS {
    Volume *volume = nullptr;
    int error = 0;
    bool acquire();
public:
    FS() = default;
    FS(const FS &) = delete;
    FS &operator=(const FS &) = delete;
    ~FS();
    bool begin();
    bool end(); // closes files and invalidates outstanding File objects
    bool format(); // explicit erase, only while unmounted
    File open(const char *path, const char *mode = FILE_READ);
    File open(const String &path, const char *mode = FILE_READ) { return open(path.c_str(), mode); }
    bool exists(const char *path);
    bool exists(const String &path) { return exists(path.c_str()); }
    bool mkdir(const char *path);
    bool mkdir(const String &path) { return mkdir(path.c_str()); }
    bool remove(const char *path);
    bool remove(const String &path) { return remove(path.c_str()); }
    bool rmdir(const char *path);
    bool rmdir(const String &path) { return rmdir(path.c_str()); }
    bool rename(const char *from, const char *to);
    bool rename(const String &from, const String &to) { return rename(from.c_str(), to.c_str()); }
    size_t totalBytes() const;
    size_t usedBytes();
    int lastError() const;
};
}
using fs::File;
using fs::SeekMode;
using fs::SeekSet;
using fs::SeekCur;
using fs::SeekEnd;
