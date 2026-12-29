// A USB port that is not there, for Klipper's own code of what a board is on USB
//
// Copyright (C) 2026 The PrintSpool authors
//
// This file may be distributed under the terms of the GNU GPLv3 license.
//
// Everything else of a board is left out: as a serial port it says back what it hears, and as a
// bridge to a CAN bus what is said to somebody comes back from the next number, backwards.
// `crates/hs-usb/tests/klipper.rs` is the other end. It says a letter for what goes over the wire,
// and is told how that went, or what came: 0xff for "not now", and 0xfe for "never".

#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define CONFIG_USB_VENDOR_ID 0x1d50
#define CONFIG_USB_DEVICE_ID 0x614e
#define CONFIG_MCU "stm32f103xe"
#define CONFIG_USB_SERIAL_NUMBER "12345"
#define CONFIG_USB_SERIAL_NUMBER_CHIPID 1
#define CONFIG_HAVE_BOOTLOADER_REQUEST 1
#define CONFIG_CANBUS_FREQUENCY 1000000
#define CONFIG_MACH_AVR 0

// Of the libraries for the chips
#define __packed __attribute__((packed))
#ifdef BRIDGE
#include "generic/usb_canbus.c"
#else
#include "generic/usb_cdc.c"
#endif

// What waits at the port: what was asked last, and one packet each way
static struct packet { uint8_t data[64]; int8_t len; } asked = { .len = -1 },
    in0 = { .len = -1 }, out0 = { .len = -1 }, in = { .len = -1 }, out = { .len = -1 };
static uint8_t stalls, address, next_address, is_on;

static int_fast8_t
put(struct packet *p, const void *data, uint_fast8_t len)
{
    if (p->len >= 0)
        return -1;
    memcpy(p->data, data, len);
    return p->len = len;
}

static int_fast8_t
take(struct packet *p, void *data, uint_fast8_t max)
{
    if (p->len < 0)
        return -1;
    int_fast8_t len = p->len < max ? p->len : max;
    memcpy(data, p->data, len);
    p->len = -1;
    return len;
}

int_fast8_t usb_read_bulk_out(void *data, uint_fast8_t max) {
    int_fast8_t ret = take(&out, data, max);
    if (ret >= 0)
        usb_notify_bulk_out();
    return ret;
}
int_fast8_t usb_send_bulk_in(void *data, uint_fast8_t len) {
    return is_on ? put(&in, data, len) : -1;
}
int_fast8_t usb_read_ep0(void *data, uint_fast8_t max) { return take(&out0, data, max); }
int_fast8_t usb_read_ep0_setup(void *data, uint_fast8_t max) { return take(&asked, data, max); }
int_fast8_t usb_send_ep0(const void *data, uint_fast8_t len) { return put(&in0, data, len); }
int_fast8_t usb_send_ep0_progmem(const void *data, uint_fast8_t len) {
    return usb_send_ep0(data, len);
}
void usb_stall_ep0(void) { stalls = 1; }
void usb_set_address(uint_fast8_t to) { next_address = to; usb_send_ep0(NULL, 0); }
void usb_set_configure(void) { is_on = 1; }

static struct {
    struct usb_string_descriptor desc;
    uint16_t data[24];
} serial_number;
struct usb_string_descriptor *
usbserial_get_serialid(void)
{
    usb_fill_serial(&serial_number.desc, 24, "\x30\xff\xd4\x05\x4e\x42\x38\x35\x16\x09\x51\x57");
    return &serial_number.desc;
}

void sched_wake_task(struct task_wake *w) { w->wake = 1; }
uint8_t sched_check_wake(struct task_wake *w) { uint8_t was = w->wake; w->wake = 0; return was; }

#ifdef BRIDGE
uint32_t timer_read_time(void) { return 0; }
uint32_t timer_from_us(uint32_t us) { return us; }
uint8_t timer_is_before(uint32_t a, uint32_t b) { return (int32_t)(a - b) < 0; }
const struct command_encoder *ctr_lookup_encoder(const char *str) { return NULL; }
void command_sendf(const struct command_encoder *ce, ...) { }

static struct canbus_msg
answer(struct canbus_msg *msg)
{
    struct canbus_msg back = { .id = msg->id + 1, .dlc = msg->dlc };
    for (int i = 0; i < msg->dlc; i++)
        back.data[i] = msg->data[msg->dlc - 1 - i];
    return back;
}
// Somebody else on the bus
int canhw_send(struct canbus_msg *msg) {
    struct canbus_msg back = answer(msg);
    if (msg->id != CANBUS_ID_ADMIN)
        canbus_process_data(&back);
    return msg->dlc;
}
// The bridge itself, which is one of those that can be spoken to
static struct canbus_msg own;
static uint8_t has_own;
void canserial_process_data(struct canbus_msg *msg) {
    own = answer(msg);
    has_own = 1;
    canserial_notify_tx();
}
void canserial_notify_tx(void) {
    if (has_own && canbus_send(&own) >= 0)
        has_own = 0;
}
#else
static uint8_t said[256];
static int said_len;
int_fast8_t
command_find_and_dispatch(uint8_t *buf, uint_fast8_t len, uint_fast8_t *pop)
{
    static const struct command_encoder ce = { .max_size = 64 };
    if (!len)
        return 0;
    memcpy(said, buf, said_len = len);
    *pop = len;
    va_list none = {};
    console_sendf(&ce, none);
    return 1;
}
uint_fast8_t
#ifdef NO_MAX
command_encode_and_frame(uint8_t *buf, const struct command_encoder *ce, va_list args)
#else
command_encode_and_frame(uint8_t *buf, uint_fast8_t max, const struct command_encoder *ce
                         , va_list args)
#endif
{
    memcpy(buf, said, said_len);
    return said_len;
}
void bootloader_request(void) { exit(3); }
#endif

static void
all(int fd, void *data, int len, int writes)
{
    for (int at = 0; at < len;) {
        int ret = writes ? write(fd, data + at, len - at) : read(fd, data + at, len - at);
        if (ret <= 0)
            exit(0);
        at += ret;
    }
}

static void
says(uint8_t how, struct packet *p)
{
    all(1, &how, 1, 1);
    if (p)
        all(1, p->data, how, 1);
}

int
main(void)
{
    for (;;) {
        for (int i = 0; i < 8; i++) {
            usb_ep0_task();
#ifdef BRIDGE
            usbcan_task();
#else
            usb_bulk_out_task();
            usb_bulk_in_task();
#endif
        }
        // Which way, to whom, and how much
        uint8_t head[3], data[64];
        all(0, head, 3, 0);
        all(0, data, head[2], 0);
        int is_first = head[0] == 'S' || head[0] == 'I' || head[0] == 'O';
        if (head[1] != address || (!is_first && !is_on)) {
            // Nobody answers
            says(0xfd, NULL);
            continue;
        }
        if (head[0] == 'S') {
            stalls = 0;
            in0.len = out0.len = asked.len = -1;
            put(&asked, data, 8);
            usb_notify_ep0();
            says(0, NULL);
        } else if (is_first && stalls) {
            says(0xfe, NULL);
        } else if (head[0] == 'O') {
            // One without bytes only says that all has arrived
            int ret = head[2] ? put(&out0, data, head[2]) : 0;
            usb_notify_ep0();
            says(ret < 0 ? 0xff : 0, NULL);
        } else if (head[0] == 'o') {
            int ret = put(&out, data, head[2]);
            usb_notify_bulk_out();
            says(ret < 0 ? 0xff : 0, NULL);
        } else {
            struct packet *p = head[0] == 'I' ? &in0 : &in, now = *p;
            p->len = -1;
            if (p == &in0) {
                // From the answer to that on
                if (now.len >= 0)
                    address = next_address;
                usb_notify_ep0();
            }
            else if (now.len >= 0)
                usb_notify_bulk_in();
            says(now.len < 0 ? 0xff : now.len, now.len < 0 ? NULL : &now);
        }
    }
}
