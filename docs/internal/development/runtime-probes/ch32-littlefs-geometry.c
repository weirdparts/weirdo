// Host check of the CH32 LittleFS geometry used by runtimes/arduino/core/FS.cpp
// (run by scripts/check-ch32.sh against the toolchain's pinned lfs2 source):
// 256-byte erase blocks, 256-byte programs (whole pages), 256-byte caches.
#include "lfs2.h"
#include <stdio.h>
#include <string.h>
enum { BLOCK = 256, COUNT = 8 };
static uint8_t flash[BLOCK * COUNT];
static unsigned erases, progs;
static int rd(const struct lfs2_config *c, lfs2_block_t b, lfs2_off_t o, void *d, lfs2_size_t n) { memcpy(d, flash + b * BLOCK + o, n); return 0; }
static int pg(const struct lfs2_config *c, lfs2_block_t b, lfs2_off_t o, const void *d, lfs2_size_t n) {
    if (o % BLOCK || n % BLOCK) { printf("unaligned program %u+%u\n", (unsigned)o, (unsigned)n); return LFS2_ERR_IO; }
    for (unsigned i = 0; i < n; i++) {
        uint8_t *p = flash + b * BLOCK + o + i, v = ((const uint8_t *)d)[i];
        if ((*p & v) != v) { printf("program over unerased data\n"); return LFS2_ERR_IO; }
        *p = v;
    }
    progs++;
    return 0;
}
static int er(const struct lfs2_config *c, lfs2_block_t b) { memset(flash + b * BLOCK, 0xff, BLOCK); erases++; return 0; }
static int sy(const struct lfs2_config *c) { return 0; }
static uint8_t rc[256], wc[256], la[32], fc[256];
int main(void) {
    memset(flash, 0xff, sizeof flash);
    struct lfs2_config cfg = {.read = rd, .prog = pg, .erase = er, .sync = sy, .read_size = 32, .prog_size = 256,
        .block_size = BLOCK, .block_count = COUNT, .block_cycles = 100, .cache_size = 256, .lookahead_size = 32,
        .read_buffer = rc, .prog_buffer = wc, .lookahead_buffer = la};
    lfs2_t fs;
    int e = lfs2_format(&fs, &cfg);
    if (!e) e = lfs2_mount(&fs, &cfg);
    printf("format+mount %d\n", e);
    struct lfs2_file_config fcfg = {.buffer = fc};
    for (int boot = 0; boot < 50 && !e; boot++) {
        lfs2_file_t f;
        e = lfs2_file_opencfg(&fs, &f, "/boots", LFS2_O_WRONLY | LFS2_O_CREAT | LFS2_O_APPEND, &fcfg);
        if (!e) e = lfs2_file_write(&fs, &f, ".", 1) == 1 ? 0 : -1;
        if (!e) e = lfs2_file_close(&fs, &f);
        if (!e) { lfs2_unmount(&fs); e = lfs2_mount(&fs, &cfg); }
    }
    char text[] = "a small settings file that is longer than an inline entry would hold, about one hundred bytes long.";
    lfs2_file_t f;
    if (!e) e = lfs2_file_opencfg(&fs, &f, "/settings.txt", LFS2_O_WRONLY | LFS2_O_CREAT | LFS2_O_TRUNC, &fcfg);
    if (!e) e = lfs2_file_write(&fs, &f, text, sizeof text) == sizeof text ? 0 : -1;
    if (!e) e = lfs2_file_close(&fs, &f);
    if (!e) { lfs2_unmount(&fs); e = lfs2_mount(&fs, &cfg); }
    struct lfs2_info info;
    if (!e) e = lfs2_stat(&fs, "/boots", &info);
    printf("after 50 appends + remounts: %d, /boots size %u\n", e, e ? 0 : (unsigned)info.size);
    char back[sizeof text] = {0};
    if (!e) e = lfs2_file_opencfg(&fs, &f, "/settings.txt", LFS2_O_RDONLY, &fcfg);
    if (!e) e = lfs2_file_read(&fs, &f, back, sizeof back) == sizeof back ? 0 : -1;
    if (!e) e = lfs2_file_close(&fs, &f);
    printf("settings read back: %d match=%d, erases %u, programs %u\n", e, !memcmp(back, text, sizeof text), erases, progs);
    return e != 0 || memcmp(back, text, sizeof text);
}
