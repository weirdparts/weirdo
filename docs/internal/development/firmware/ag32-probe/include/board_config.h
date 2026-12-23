/* Diretta AG32 probe pin overlay for raspberrypi/debugprobe. */
#ifndef BOARD_CONFIG_H_
#define BOARD_CONFIG_H_

#define PROBE_IO_RAW
#define PROBE_CDC_UART

/* SWD is the AG32's two-wire JTMS/JTCK debug transport. */
#define PROBE_SM 0
#define PROBE_PIN_OFFSET 20
#define PROBE_PIN_SWDIO 20
#define PROBE_PIN_SWCLK 21
#define PROBE_PIN_RESET 11

/*
 * GP18/GP19 have no hardware-UART function on RP2350A. Keep the stock CDC
 * UART endpoint on unconnected GP0/GP1; target UART is captured by sigrok-pico.
 * Do not connect target UART0 to these placeholder pins.
 */
#define PROBE_UART_TX 0
#define PROBE_UART_RX 1
#define PROBE_UART_INTERFACE uart0
#define PROBE_UART_BAUDRATE 115200

#define PROBE_PRODUCT_STRING "Diretta AG32 Debugprobe (CMSIS-DAP)"

#endif
