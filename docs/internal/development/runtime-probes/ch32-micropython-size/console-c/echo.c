/* Stand-in for a VM: echo through the prototype console. */
void cdc_init(void);
int cdc_getc(void);
unsigned cdc_write(const char *s, unsigned n);
int main(void) {
    cdc_init();
    for (;;) {
        int c = cdc_getc();
        if (c >= 0) { char b = c; cdc_write(&b, 1); }
    }
}
