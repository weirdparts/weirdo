/* SIZE MEASUREMENT ONLY: echoes console input, standing in for a VM. */
long weird_console_read(unsigned char *bytes, unsigned long len);
long weird_console_write(const unsigned char *bytes, unsigned long len);
void weird_c_main(void) {
    unsigned char buf[64];
    for (;;) {
        long n = weird_console_read(buf, sizeof buf);
        for (long done = 0; done < n;) {
            long w = weird_console_write(buf + done, n - done);
            if (w > 0) done += w;
        }
    }
}
