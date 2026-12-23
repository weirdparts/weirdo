#include "FS.h"
#include "lfs2.h"
#include <limits.h>
#include <stdlib.h>
#include <string.h>
#if defined(__riscv)
inline void *operator new(size_t, void *address) noexcept { return address; }
#else
#include <new>
#endif

#ifdef WEIRD_CH32
// CH32X035 flash programs whole 256-byte pages; smaller programs would
// rewrite a page holding earlier commits.
#define WEIRD_LFS_PROG 256
#else
#define WEIRD_LFS_PROG 32
#endif
#define WEIRD_LFS_CACHE (WEIRD_LFS_PROG > 128 ? WEIRD_LFS_PROG : 128)

namespace fs {
struct Volume {
    uint32_t handle = 0;
    lfs2_t lfs = {};
    lfs2_config config = {};
    uint8_t readCache[WEIRD_LFS_CACHE], writeCache[WEIRD_LFS_CACHE], lookahead[32];
    FileState *files = nullptr;
    int error = 0;
    bool mounted = false;
};
struct FileState {
    Volume *volume = nullptr;
    FileState *next = nullptr;
    unsigned references = 1;
    lfs2_file_t file = {};
    lfs2_dir_t dir = {};
    lfs2_file_config config = {};
    uint8_t cache[WEIRD_LFS_CACHE];
    char *path = nullptr;
    bool directory = false;
    int flags = 0;
    int error = 0;
};

static int status(uint32_t value) {
    switch (value) {
    case WEIRD_OK: return 0;
    case WEIRD_INVALID_ARGUMENT: return LFS2_ERR_INVAL;
    case WEIRD_BUSY: return -16; // EBUSY
    case WEIRD_NOT_SUPPORTED: return -19; // ENODEV
    default: return LFS2_ERR_IO;
    }
}
static int record(Volume *volume, int result) {
    volume->error = result < 0 ? result : 0;
    return result;
}
static int record(FileState *file, int result) {
    file->error = result < 0 ? result : 0;
    if (file->volume) record(file->volume, result);
    return result;
}
static int readBlock(const lfs2_config *config, lfs2_block_t block,
                     lfs2_off_t offset, void *data, lfs2_size_t size) {
    auto *volume = static_cast<Volume *>(config->context);
    return status(weird_storage_read(volume->handle,
        block * config->block_size + offset, static_cast<uint8_t *>(data), size));
}
static int programBlock(const lfs2_config *config, lfs2_block_t block,
                        lfs2_off_t offset, const void *data, lfs2_size_t size) {
    auto *volume = static_cast<Volume *>(config->context);
    return status(weird_storage_program(volume->handle,
        block * config->block_size + offset, static_cast<const uint8_t *>(data), size));
}
static int eraseBlock(const lfs2_config *config, lfs2_block_t block) {
    return status(weird_storage_erase(static_cast<Volume *>(config->context)->handle, block));
}
static int syncBlocks(const lfs2_config *) {
    // The shared Rust driver waits for NOR completion before returning.
    return 0;
}
bool FS::acquire() {
    if (volume) return true;
    if (weird_abi_version() != WEIRD_ABI_VERSION) { error = -19; return false; }
    auto result = weird_storage_open();
    error = status(result.status);
    if (error) return false;
    auto blocks = weird_storage_blocks(result.value);
    auto size = weird_storage_block_size(result.value);
    if (blocks.status == WEIRD_OK) blocks.status = size.status;
    if (blocks.status != WEIRD_OK || blocks.value < 2 || !size.value || size.value % WEIRD_LFS_CACHE ||
        blocks.value > UINT32_MAX / size.value) {
        error = blocks.status == WEIRD_OK ? LFS2_ERR_INVAL : status(blocks.status);
        weird_close(result.value);
        return false;
    }
    void *memory = malloc(sizeof(Volume));
    if (!memory) { weird_close(result.value); error = LFS2_ERR_NOMEM; return false; }
    volume = new (memory) Volume;
    volume->handle = result.value;
    auto &config = volume->config;
    config.context = volume;
    config.read = readBlock;
    config.prog = programBlock;
    config.erase = eraseBlock;
    config.sync = syncBlocks;
    // Match MicroPython VfsLfs2 defaults and the partition's erase geometry.
    config.read_size = 32;
    config.prog_size = WEIRD_LFS_PROG;
    config.block_size = size.value;
    config.block_count = blocks.value;
    config.block_cycles = 100;
    config.cache_size = sizeof(volume->readCache);
    config.lookahead_size = sizeof(volume->lookahead);
    config.read_buffer = volume->readCache;
    config.prog_buffer = volume->writeCache;
    config.lookahead_buffer = volume->lookahead;
    return true;
}
bool FS::begin() {
    if (volume && volume->mounted) { record(volume, 0); return true; }
    if (!acquire()) return false;
    error = lfs2_mount(&volume->lfs, &volume->config);
    if (error) {
        weird_close(volume->handle);
        volume->~Volume();
        free(volume);
        volume = nullptr;
        return false;
    }
    volume->mounted = true;
    return true;
}
static int closeFile(FileState *file) {
    if (!file->volume) return file->error;
    auto *volume = file->volume;
    int result = file->directory ? lfs2_dir_close(&volume->lfs, &file->dir)
                                : lfs2_file_close(&volume->lfs, &file->file);
    record(file, result);
    FileState **link = &volume->files;
    while (*link != file) link = &(*link)->next;
    *link = file->next;
    file->volume = nullptr;
    file->next = nullptr;
    return result;
}
bool FS::end() {
    if (!volume) return true;
    error = 0;
    while (volume->files) {
        int result = closeFile(volume->files);
        if (result < 0 && !error) error = result;
    }
    if (volume->mounted) {
        int result = lfs2_unmount(&volume->lfs);
        if (result < 0 && !error) error = result;
    }
    int result = status(weird_close(volume->handle));
    if (result < 0 && !error) error = result;
    volume->~Volume();
    free(volume);
    volume = nullptr;
    return error == 0;
}
FS::~FS() { end(); }
bool FS::format() {
    if (volume) { record(volume, -16); return false; }
    if (!acquire()) return false;
    int result = lfs2_format(&volume->lfs, &volume->config);
    bool released = end();
    if (result < 0) error = result;
    return result == 0 && released;
}

static int modeFlags(const char *mode) {
    if (!mode || !*mode) return LFS2_ERR_INVAL;
    int flags;
    switch (*mode++) {
    case 'r': flags = LFS2_O_RDONLY; break;
    case 'w': flags = LFS2_O_WRONLY | LFS2_O_CREAT | LFS2_O_TRUNC; break;
    case 'a': flags = LFS2_O_WRONLY | LFS2_O_CREAT | LFS2_O_APPEND; break;
    default: return LFS2_ERR_INVAL;
    }
    bool plus = false, binary = false;
    for (; *mode; ++mode) {
        if (*mode == '+' && !plus) plus = true;
        else if (*mode == 'b' && !binary) binary = true;
        else return LFS2_ERR_INVAL;
    }
    return plus ? (flags & ~3) | LFS2_O_RDWR : flags;
}
static FileState *openFile(Volume *volume, const char *path, const char *mode) {
    int flags = modeFlags(mode);
    if (!path || path[0] != '/' || flags < 0) {
        record(volume, LFS2_ERR_INVAL);
        return nullptr;
    }
    size_t length = strlen(path);
    void *memory = malloc(sizeof(FileState));
    if (!memory) { record(volume, LFS2_ERR_NOMEM); return nullptr; }
    auto *file = new (memory) FileState;
    file->flags = flags;
    file->path = static_cast<char *>(malloc(length + 1));
    if (!file->path) {
        file->~FileState(); free(file); record(volume, LFS2_ERR_NOMEM); return nullptr;
    }
    memcpy(file->path, path, length + 1);
    // Keep directory child paths and name() consistent with trailing slashes.
    while (length > 1 && file->path[length - 1] == '/') file->path[--length] = 0;
    lfs2_info info;
    int result = lfs2_stat(&volume->lfs, path, &info);
    file->directory = result == 0 && info.type == LFS2_TYPE_DIR;
    if (file->directory) {
        result = flags == LFS2_O_RDONLY ? lfs2_dir_open(&volume->lfs, &file->dir, path) : LFS2_ERR_ISDIR;
    } else if (result == 0 || result == LFS2_ERR_NOENT) {
        file->config.buffer = file->cache;
        result = lfs2_file_opencfg(&volume->lfs, &file->file, path, flags, &file->config);
    }
    record(volume, result);
    if (result < 0) { free(file->path); file->~FileState(); free(file); return nullptr; }
    file->volume = volume;
    file->next = volume->files;
    volume->files = file;
    return file;
}
File FS::open(const char *path, const char *mode) {
    if (!volume) { error = LFS2_ERR_BADF; return {}; }
    return File(openFile(volume, path, mode));
}
static int statPath(Volume *volume, const char *path, lfs2_info *info) {
    if (!path || *path != '/') return record(volume, LFS2_ERR_INVAL);
    return record(volume, lfs2_stat(&volume->lfs, path, info));
}
bool FS::exists(const char *path) {
    if (!volume) { error = LFS2_ERR_BADF; return false; }
    lfs2_info info;
    return statPath(volume, path, &info) == 0;
}
bool FS::mkdir(const char *path) {
    if (!volume) { error = LFS2_ERR_BADF; return false; }
    if (!path || *path != '/') return record(volume, LFS2_ERR_INVAL) == 0;
    return record(volume, lfs2_mkdir(&volume->lfs, path)) == 0;
}
static int removePath(Volume *volume, const char *path, bool directory) {
    lfs2_info info;
    int result = statPath(volume, path, &info);
    if (result < 0) return result;
    if ((info.type == LFS2_TYPE_DIR) != directory)
        return record(volume, directory ? LFS2_ERR_NOTDIR : LFS2_ERR_ISDIR);
    return record(volume, lfs2_remove(&volume->lfs, path));
}
bool FS::remove(const char *path) {
    if (!volume) { error = LFS2_ERR_BADF; return false; }
    return removePath(volume, path, false) == 0;
}
bool FS::rmdir(const char *path) {
    if (!volume) { error = LFS2_ERR_BADF; return false; }
    return removePath(volume, path, true) == 0;
}
bool FS::rename(const char *from, const char *to) {
    if (!volume) { error = LFS2_ERR_BADF; return false; }
    if (!from || !to || *from != '/' || *to != '/') return record(volume, LFS2_ERR_INVAL) == 0;
    return record(volume, lfs2_rename(&volume->lfs, from, to)) == 0;
}
size_t FS::totalBytes() const {
    return volume ? volume->config.block_size * volume->config.block_count : 0;
}
size_t FS::usedBytes() {
    if (!volume) { error = LFS2_ERR_BADF; return 0; }
    int blocks = record(volume, lfs2_fs_size(&volume->lfs));
    return blocks < 0 ? 0 : static_cast<size_t>(blocks) * volume->config.block_size;
}
int FS::lastError() const { return volume ? volume->error : error; }

File::File(const File &other) : Stream(other), state(other.state) { if (state) ++state->references; }
File &File::operator=(const File &other) {
    if (this != &other) {
        release(); Stream::operator=(other); state = other.state;
        if (state) ++state->references;
    }
    return *this;
}
File::File(File &&other) noexcept : Stream(other), state(other.state) { other.state = nullptr; }
File &File::operator=(File &&other) noexcept {
    if (this != &other) { release(); Stream::operator=(other); state = other.state; other.state = nullptr; }
    return *this;
}
void File::release() {
    if (state && --state->references == 0) {
        closeFile(state);
        free(state->path);
        state->~FileState();
        free(state);
    }
    state = nullptr;
}
File::~File() { release(); }
File::operator bool() const { return state && state->volume; }
bool File::isDirectory() const { return *this && state->directory; }
int File::lastError() const { return state ? state->error : LFS2_ERR_BADF; }
static bool regularFile(FileState *file) {
    if (!file) return false;
    if (!file->volume) { record(file, LFS2_ERR_BADF); return false; }
    if (file->directory) { record(file, LFS2_ERR_ISDIR); return false; }
    return true;
}
size_t File::write(uint8_t byte) { return write(&byte, 1); }
size_t File::write(const uint8_t *buffer, size_t length) {
    if (!regularFile(state)) { setWriteError(1); return 0; }
    if ((state->flags & 3) == LFS2_O_RDONLY) { record(state, LFS2_ERR_BADF); setWriteError(1); return 0; }
    if ((!buffer && length) || length > INT32_MAX) {
        record(state, LFS2_ERR_INVAL); setWriteError(1); return 0;
    }
    if (!length) { record(state, 0); return 0; }
    int result = record(state, lfs2_file_write(&state->volume->lfs, &state->file, buffer, length));
    if (result < 0) { setWriteError(1); return 0; }
    return result;
}
int File::read(uint8_t *buffer, size_t length) {
    if (!regularFile(state)) return -1;
    if ((state->flags & 3) == LFS2_O_WRONLY) { record(state, LFS2_ERR_BADF); return -1; }
    if ((!buffer && length) || length > INT32_MAX) { record(state, LFS2_ERR_INVAL); return -1; }
    if (!length) { record(state, 0); return 0; }
    int result = record(state, lfs2_file_read(&state->volume->lfs, &state->file, buffer, length));
    return result < 0 ? -1 : result;
}
int File::read() { uint8_t byte; return read(&byte, 1) == 1 ? byte : -1; }
size_t File::readBytes(char *buffer, size_t length) {
    int result = read(reinterpret_cast<uint8_t *>(buffer), length);
    return result < 0 ? 0 : result;
}
String File::readString() {
    String result;
    char buffer[128];
    int count;
    while ((count = read(reinterpret_cast<uint8_t *>(buffer), sizeof buffer)) > 0) {
        if (!result.concat(buffer, count)) { record(state, LFS2_ERR_NOMEM); break; }
    }
    return result;
}
String File::readStringUntil(char terminator) {
    String result;
    int byte;
    while ((byte = read()) >= 0 && byte != terminator) {
        if (!result.concat(static_cast<char>(byte))) { record(state, LFS2_ERR_NOMEM); break; }
    }
    return result;
}
int File::peek() {
    int byte = read();
    if (byte >= 0 && record(state, lfs2_file_seek(&state->volume->lfs, &state->file, -1, LFS2_SEEK_CUR)) < 0)
        return -1;
    return byte;
}
size_t File::position() const {
    if (!regularFile(state)) return 0;
    int result = record(state, lfs2_file_tell(&state->volume->lfs, &state->file));
    return result < 0 ? 0 : result;
}
size_t File::size() const {
    if (!regularFile(state)) return 0;
    int result = record(state, lfs2_file_size(&state->volume->lfs, &state->file));
    return result < 0 ? 0 : result;
}
int File::available() {
    if (!regularFile(state)) return 0;
    auto length = size(), offset = position();
    return length > offset ? static_cast<int>(length - offset) : 0;
}
bool File::seek(uint32_t offset, SeekMode mode) {
    if (!regularFile(state)) return false;
    if (offset > INT32_MAX || mode < SeekSet || mode > SeekEnd)
        return record(state, LFS2_ERR_INVAL) == 0;
    return record(state, lfs2_file_seek(&state->volume->lfs, &state->file, offset, mode)) >= 0;
}
bool File::truncate(uint32_t length) {
    if (!regularFile(state)) return false;
    if ((state->flags & 3) == LFS2_O_RDONLY) return record(state, LFS2_ERR_BADF) == 0;
    if (length > INT32_MAX) return record(state, LFS2_ERR_INVAL) == 0;
    return record(state, lfs2_file_truncate(&state->volume->lfs, &state->file, length)) == 0;
}
bool File::sync() {
    if (!regularFile(state)) return false;
    return record(state, lfs2_file_sync(&state->volume->lfs, &state->file)) == 0;
}
void File::flush() { if (!sync()) setWriteError(1); }
void File::close() { if (state) closeFile(state); }
const char *File::path() const { return state ? state->path : ""; }
const char *File::name() const {
    const char *value = path();
    const char *slash = strrchr(value, '/');
    return slash && slash[1] ? slash + 1 : value;
}
File File::openNextFile(const char *mode) {
    if (!isDirectory()) { if (state) record(state, LFS2_ERR_NOTDIR); return {}; }
    // Directory enumeration never creates/truncates children.
    if (modeFlags(mode) != LFS2_O_RDONLY) { record(state, LFS2_ERR_INVAL); return {}; }
    lfs2_info info;
    int result;
    do {
        result = record(state, lfs2_dir_read(&state->volume->lfs, &state->dir, &info));
    } while (result > 0 && (!strcmp(info.name, ".") || !strcmp(info.name, "..")));
    if (result <= 0) return {};
    size_t base = strlen(path()), child = strlen(info.name);
    char *joined = static_cast<char *>(malloc(base + child + 2));
    if (!joined) { record(state, LFS2_ERR_NOMEM); return {}; }
    memcpy(joined, path(), base);
    if (base != 1) joined[base++] = '/';
    memcpy(joined + base, info.name, child + 1);
    auto *entry = openFile(state->volume, joined, mode);
    state->error = state->volume->error;
    free(joined);
    return File(entry);
}
void File::rewindDirectory() {
    if (!isDirectory()) { if (state) record(state, LFS2_ERR_NOTDIR); return; }
    record(state, lfs2_dir_rewind(&state->volume->lfs, &state->dir));
}
}
