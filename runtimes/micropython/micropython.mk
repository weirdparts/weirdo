ifeq ($(DIRETTA),1)
SRC_USERMOD_C += $(USERMOD_DIR)/device.c $(USERMOD_DIR)/pin.c \
    $(USERMOD_DIR)/uart.c $(USERMOD_DIR)/i2c.c $(USERMOD_DIR)/spi.c $(USERMOD_DIR)/analog.c \
    $(USERMOD_DIR)/can.c $(USERMOD_DIR)/irq.c $(USERMOD_DIR)/upstream_irq.c
else
SRC_USERMOD_C += $(USERMOD_DIR)/modweird.c $(USERMOD_DIR)/board.c \
    $(USERMOD_DIR)/display.c $(USERMOD_DIR)/touch.c $(USERMOD_DIR)/device.c \
    $(USERMOD_DIR)/pin.c $(USERMOD_DIR)/uart.c $(USERMOD_DIR)/i2c.c $(USERMOD_DIR)/spi.c \
    $(USERMOD_DIR)/storage.c $(USERMOD_DIR)/analog.c $(USERMOD_DIR)/irq.c
SRC_USERMOD_C += $(USERMOD_DIR)/upstream_irq.c
SRC_USERMOD_C += $(USERMOD_DIR)/timer.c $(USERMOD_DIR)/upstream_softtimer.c
SRC_USERMOD_C += $(USERMOD_DIR)/watchdog.c
CFLAGS_USERMOD += -DMICROPY_ENABLE_SCHEDULER=1
CFLAGS_USERMOD += -DWEIRD_BOARD_MODULE=1
endif
