// Diretta v0 bench only. Tigard B, SRST -> IO5 input, SWD idle.
// Supply the exact USB serial. Send "baud edges repeat" lines on stdin.
// Keep the pipe open between bursts. Releasing the adapter can clock IO5.
#include <ftdi.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

#define CHECK(call) do { if ((call) < 0) { \
    fprintf(stderr, "%s: %s\n", #call, ftdi_get_error_string(f)); \
    goto cleanup; \
} } while (0)

int main(int argc, char **argv) {
    if (argc != 2 || !argv[1][0]) return 1;
    struct ftdi_context *f = ftdi_new();
    if (!f) return 1;
    int status = 1, opened = 0, enabled = 0;
    CHECK(ftdi_set_interface(f, INTERFACE_B));
    CHECK(ftdi_usb_open_desc(f, 0x0403, 0x6010, "Tigard V1.1", argv[1]));
    opened = 1;
    CHECK(ftdi_set_bitmode(f, 0x3b, BITMODE_BITBANG));
    enabled = 1;
    unsigned char idle = 0x18;
    CHECK(ftdi_write_data(f, &idle, 1));
    usleep(40000);
    puts("ready");
    fflush(stdout);
    unsigned baud, count, repeat;
    while (scanf("%u %u %u", &baud, &count, &repeat) == 3) {
        if ((baud != 400000 && baud != 600000 && baud != 750000) ||
            repeat != 1 || !count || count > 262144) goto cleanup;
        CHECK(ftdi_set_baudrate(f, baud));
        int n = 2 * count;
        unsigned char *data = malloc(n);
        if (!data) goto cleanup;
        for (int i = 0; i < n; i++) data[i] = (i & 1) ? idle : (idle | 0x20);
        int written = ftdi_write_data(f, data, n);
        free(data);
        CHECK(written);
        if (written != n) goto cleanup;
        usleep(50000 + n * 1.0e6 / (baud * 4.0));
        printf("sent %u %u %u\n", baud, count, repeat);
        fflush(stdout);
    }
    status = feof(stdin) && !ferror(stdin) ? 0 : 1;
cleanup:
    if (enabled && ftdi_disable_bitbang(f) < 0) status = 1;
    if (opened && ftdi_usb_close(f) < 0) status = 1;
    ftdi_free(f);
    return status;
}
