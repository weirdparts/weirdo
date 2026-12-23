/* SIZE PROTOTYPE, NEVER RUN: a hand-written CDC-ACM device for the CH32X035
   USBFS controller (PC16/PC17), with 1200-baud ROM entry. It implements the
   standard and class requests a CDC console needs, multi-packet control IN,
   bulk IN/OUT with rings and DTR tracking. Registers follow WCH's
   ch32x035_usb.h and weird-hal-wch/src/usb/bus.rs. */
#include <stdint.h>
#define R8(a) (*(volatile uint8_t *)(a))
#define R16(a) (*(volatile uint16_t *)(a))
#define R32(a) (*(volatile uint32_t *)(a))
#define USB 0x40023400u
#define CTRL R8(USB + 0x00)
#define UDEV R8(USB + 0x01)
#define INT_EN R8(USB + 0x02)
#define DEV_AD R8(USB + 0x03)
#define INT_FG R8(USB + 0x06)
#define INT_ST R8(USB + 0x07)
#define RX_LEN R16(USB + 0x08)
#define UEP4_1_MOD R8(USB + 0x0c)
#define UEP2_3_MOD R8(USB + 0x0d)
#define UEP_DMA(n) R32(USB + 0x10 + 4 * (n))
#define UEP_TLEN(n) R8(USB + 0x30 + 4 * (n))
#define UEP_CTRL(n) R8(USB + 0x32 + 4 * (n))
#define T_ACK 0x00
#define T_NAK 0x02
#define T_STALL 0x03
#define R_ACK 0x00
#define R_NAK 0x08
#define R_STALL 0x0c
#define T_TOG 0x40
#define R_TOG 0x80
#define RCC_AHBPCENR R32(0x40021014u)
#define AFIO_CTLR R32(0x40010018u)
#define PFIC_IENR(n) R32(0xe000e100u + 4 * (n))
#define FLASH_KEYR R32(0x40022004u)
#define FLASH_MODEKEYR R32(0x40022028u)
#define FLASH_STATR R32(0x4002200cu)
#define FLASH_CTLR R32(0x40022010u)
#define PFIC_CFGR R32(0xe000e048u)

static uint8_t ep0[64] __attribute__((aligned(4)));
static uint8_t ep1[64] __attribute__((aligned(4)));
static uint8_t ep2[128] __attribute__((aligned(4))); /* OUT then IN, 64 each */
static uint8_t rx_ring[128], tx_ring[256];
static volatile uint8_t rx_head, rx_tail, tx_busy, dtr, config, rom_pending;
static volatile uint16_t tx_head, tx_tail;
static const uint8_t *ctl_ptr;
static uint8_t ctl_len, ctl_req, set_addr;
static uint8_t line[7] = {0x00, 0xc2, 0x01, 0x00, 0, 0, 8};
void (*mp_kbd_hook)(void);
int mp_interrupt_char = -1;

static const uint8_t dev_desc[18] = {18, 1, 0x00, 0x02, 2, 0, 0, 64, 0x09, 0x12, 0x01, 0x00,
    0x00, 0x01, 1, 2, 3, 1};
static const uint8_t cfg_desc[67] = {
    9, 2, 67, 0, 2, 1, 0, 0x80, 50,
    9, 4, 0, 0, 1, 2, 2, 1, 0,
    5, 0x24, 0x00, 0x10, 0x01,
    5, 0x24, 0x01, 0x00, 0x01,
    4, 0x24, 0x02, 0x02,
    5, 0x24, 0x06, 0x00, 0x01,
    7, 5, 0x81, 3, 8, 0, 255,
    9, 4, 1, 0, 2, 0x0a, 0, 0, 0,
    7, 5, 0x02, 2, 64, 0, 0,
    7, 5, 0x82, 2, 64, 0, 0};
static const uint8_t lang_desc[4] = {4, 3, 0x09, 0x04};
static const char *const strings[2] = {"weird.parts", "ch32-pico"};
static uint8_t str_buf[2 + 2 * 24];

static const uint8_t *string_desc(uint8_t index, uint8_t *len) {
    if (index == 0) { *len = 4; return lang_desc; }
    uint8_t n = 0;
    if (index == 3) {
        const uint8_t *uid = (const uint8_t *)0x1ffff7e8u;
        for (; n < 24; n++) {
            uint8_t nib = (uid[n / 2] >> ((n & 1) ? 0 : 4)) & 15;
            str_buf[2 + 2 * n] = nib < 10 ? '0' + nib : 'A' + nib - 10;
            str_buf[3 + 2 * n] = 0;
        }
    } else if (index <= 2) {
        for (const char *s = strings[index - 1]; *s; s++, n++) {
            str_buf[2 + 2 * n] = *s;
            str_buf[3 + 2 * n] = 0;
        }
    } else {
        return 0;
    }
    str_buf[0] = *len = 2 + 2 * n;
    str_buf[1] = 3;
    return str_buf;
}

static void ctl_send(void) {
    uint8_t n = ctl_len > 64 ? 64 : ctl_len;
    for (uint8_t i = 0; i < n; i++) ep0[i] = ctl_ptr[i];
    ctl_ptr += n;
    ctl_len -= n;
    UEP_TLEN(0) = n;
    UEP_CTRL(0) = (UEP_CTRL(0) & ~3) | T_ACK;
}

static void kick_tx(void) {
    if (tx_busy || tx_head == tx_tail || !dtr) return;
    uint8_t n = 0;
    while (tx_tail != tx_head && n < 64) {
        ep2[64 + n++] = tx_ring[tx_tail];
        tx_tail = (tx_tail + 1) & 255;
    }
    tx_busy = 1;
    UEP_TLEN(2) = n;
    UEP_CTRL(2) = (UEP_CTRL(2) & ~3) | T_ACK;
}

static void bus_reset(void) {
    DEV_AD = 0;
    config = dtr = tx_busy = rom_pending = 0;
    UEP4_1_MOD = 0x40;      /* EP1 TX */
    UEP2_3_MOD = 0x0c;      /* EP2 TX + RX */
    UEP_DMA(0) = (uint32_t)ep0;
    UEP_DMA(1) = (uint32_t)ep1;
    UEP_DMA(2) = (uint32_t)ep2;
    UEP_CTRL(0) = T_NAK | R_ACK;
    UEP_CTRL(1) = T_NAK;
    UEP_CTRL(2) = T_NAK | R_ACK;
    INT_FG = 0xff;
}

static void __attribute__((noreturn)) enter_rom(void) {
    PFIC_IENR(1) = 0;
    CTRL = 0x06;
    AFIO_CTLR &= ~0xfcu;
    for (volatile uint32_t i = 0; i < 1600000; i++) {}
    FLASH_KEYR = 0x45670123; FLASH_KEYR = 0xcdef89ab;
    FLASH_MODEKEYR = 0x45670123; FLASH_MODEKEYR = 0xcdef89ab;
    FLASH_STATR = 1u << 14;
    FLASH_CTLR |= 1u << 7;
    PFIC_CFGR = 0xbeef0080;
    for (;;) {}
}

static void setup(void) {
    uint8_t type = ep0[0], req = ep0[1];
    uint16_t value = ep0[2] | ep0[3] << 8, length = ep0[6] | ep0[7] << 8;
    static uint8_t reply[2];
    ctl_req = req;
    ctl_len = 0;
    UEP_CTRL(0) = T_NAK | R_NAK | T_TOG | R_TOG;
    if ((type & 0x60) == 0x20) {
        if (req == 0x20) { UEP_CTRL(0) = T_NAK | R_ACK | T_TOG | R_TOG; return; } /* SET_LINE_CODING */
        if (req == 0x21) { ctl_ptr = line; ctl_len = 7; }
        else if (req == 0x22) { dtr = value & 1; kick_tx(); }
        else if (req != 0x23) goto stall;
    } else switch (req) {
        case 6: {
            uint8_t t = value >> 8, n = 0;
            if (t == 1) { ctl_ptr = dev_desc; n = 18; }
            else if (t == 2) { ctl_ptr = cfg_desc; n = 67; }
            else if (t == 3 && (ctl_ptr = string_desc(value & 255, &n))) {}
            else goto stall;
            ctl_len = n;
            break;
        }
        case 5: set_addr = value; break;
        case 9: config = value; break;
        case 8: reply[0] = config; ctl_ptr = reply; ctl_len = 1; break;
        case 0: reply[0] = reply[1] = 0; ctl_ptr = reply; ctl_len = 2; break;
        case 1: case 11: break;
        default: goto stall;
    }
    if (ctl_len > length) ctl_len = length;
    ctl_send();
    return;
stall:
    UEP_CTRL(0) = T_STALL | R_STALL | T_TOG | R_TOG;
}

__attribute__((interrupt)) void USBFS_IRQHandler(void) {
    uint8_t fg = INT_FG;
    if (fg & 1) { bus_reset(); return; }
    if (fg & 2) {
        uint8_t st = INT_ST, ep = st & 15, tok = st & 0x30;
        if (tok == 0x30) {
            setup();
        } else if (tok == 0x20) {
            if (ep == 0) {
                if (ctl_req == 5) DEV_AD = set_addr;
                if (rom_pending) enter_rom();
                if (ctl_len) { UEP_CTRL(0) ^= T_TOG; ctl_send(); }
                else UEP_CTRL(0) = T_NAK | R_ACK;
            } else if (ep == 2) {
                UEP_CTRL(2) = ((UEP_CTRL(2) & ~3) | T_NAK) ^ T_TOG;
                tx_busy = 0;
                kick_tx();
            }
        } else if (tok == 0 && (st & 0x40)) {
            uint8_t n = RX_LEN;
            if (ep == 0) {
                if (ctl_req == 0x20 && n == 7) {
                    for (uint8_t i = 0; i < 7; i++) line[i] = ep0[i];
                    rom_pending = line[0] == 0xb0 && line[1] == 0x04 && !line[2] && !line[3];
                }
                UEP_TLEN(0) = 0;
                UEP_CTRL(0) = T_ACK | R_NAK | T_TOG;
            } else if (ep == 2) {
                UEP_CTRL(2) ^= R_TOG;
                for (uint8_t i = 0; i < n; i++) {
                    if (ep2[i] == mp_interrupt_char && mp_kbd_hook) { mp_kbd_hook(); continue; }
                    uint8_t next = (rx_head + 1) & 127;
                    if (next != rx_tail) { rx_ring[rx_head] = ep2[i]; rx_head = next; }
                }
            }
        }
        INT_FG = 2;
    }
    if (fg & 4) INT_FG = 4;
}

void cdc_init(void) {
    RCC_AHBPCENR |= 1u << 12;
    AFIO_CTLR = (AFIO_CTLR & ~0xfcu) | (1u << 7) | (1u << 6) | (3u << 4); /* IOEN, PHY 3V3, 1.5k D+ */
    CTRL = 0x06;
    for (volatile int i = 0; i < 100; i++) {}
    CTRL = 0x09;
    bus_reset();
    INT_EN = 0x07;
    UDEV = 0x81;
    CTRL |= 0x20;
    PFIC_IENR(1) = 1u << (45 - 32);
}

int cdc_getc(void) {
    if (rx_head == rx_tail) return -1;
    uint8_t c = rx_ring[rx_tail];
    rx_tail = (rx_tail + 1) & 127;
    return c;
}

unsigned cdc_write(const char *s, unsigned n) {
    for (unsigned i = 0; i < n; i++) {
        uint16_t next = (tx_head + 1) & 255;
        while (next == tx_tail && dtr) {}
        if (!dtr) return i;
        tx_ring[tx_head] = s[i];
        tx_head = next;
        PFIC_IENR(1) = 0; /* would be a masked critical section in a real port */
        kick_tx();
        PFIC_IENR(1) = 1u << (45 - 32);
    }
    return n;
}
