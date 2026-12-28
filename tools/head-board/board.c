// SPDX-License-Identifier: GPL-3.0-only
//
// A print head's board that is not there: Klipper's own code for boards, unchanged, with this in
// place of a chip. Its clock goes on only as far as whoever started it says, so that nothing
// depends on how quick the computer is. `tools/motion-sim/src/board.rs` is the other end.
//
// It is told, on its standard input: from when and until when to run (64 bits each, in ticks),
// what each pin is at (64 bits), what a converter reads (16 bits), whether the driver has power
// and how many frames follow (8 bits each), and the frames: identifier (16 bits), length
// (8 bits) and 8 bytes. It answers with how many frames there are and the frames, and then how
// many pins changed (32 bits) and for each when (64 bits), which one and to what (8 bits each).
// 255 frames are none: it has started anew.

#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include "autoconf.h"
#include "board/gpio.h"
#include "board/irq.h"
#include "board/misc.h"
#include "board/timer_irq.h"
#include "command.h"
#include "generic/canbus.h"
#include "generic/canserial.h"
#include "sched.h"

DECL_ENUMERATION_RANGE("pin", "PA0", 0, 16);
DECL_ENUMERATION_RANGE("pin", "PB0", 16, 16);
DECL_ENUMERATION_RANGE("pin", "PC0", 32, 16);
DECL_ENUMERATION_RANGE("pin", "PD0", 48, 16);
DECL_CONSTANT("ADC_MAX", 4095);

static char **arguments;
static uint64_t now, until;
static uint64_t inputs;
static uint16_t analog;
static uint8_t powered;

#define EVENTS 65536
static struct { uint64_t at; uint8_t pin, value; } events[EVENTS];
static uint32_t event_count;
static uint8_t outputs[64];

static struct canbus_msg outgoing[3];
static uint32_t outgoing_count;
static uint32_t filter;

static void
get(void *to, size_t len)
{
    for (char *p = to; len;) {
        ssize_t ret = read(STDIN_FILENO, p, len);
        if (ret <= 0)
            exit(0);
        p += ret;
        len -= ret;
    }
}

static uint8_t answer[EVENTS * 10 + 1024];
static size_t answer_len;

static void
put(const void *from, size_t len)
{
    memcpy(&answer[answer_len], from, len);
    answer_len += len;
}


/****************************************************************
 * A TMC2209 on one wire, PB9
 ****************************************************************/

#define WIRE 25
#define BIT (CONFIG_CLOCK_FREQ / 40000)
static uint32_t registers[128];
static uint8_t written;
static uint64_t told_at;
static uint8_t told[2048]; // the wire at every quarter of a bit
static uint32_t told_len;
static uint8_t before = 1;
static uint64_t changed_at;
static uint8_t reply[10 * 8];
static uint64_t reply_at;
static uint32_t reply_bits;

static void wire_let_go(void);

static void
wire_is(uint8_t value, uint64_t at)
{
    // High for longer than any byte: what was said before is over
    if (told_len && before && !value && at - changed_at > 12 * BIT)
        wire_let_go();
    changed_at = at;
    if (!told_len && value)
        return;
    if (!told_len) {
        told_at = at;
        before = 0;
        told[told_len++] = 0;
        return;
    }
    uint32_t end = (at - told_at) * 4 / BIT;
    while (told_len < end && told_len < sizeof(told))
        told[told_len++] = before;
    before = value;
}

static uint8_t
crc8(uint8_t *bytes, int len)
{
    uint8_t crc = 0;
    for (int i = 0; i < len; i++) {
        uint8_t b = bytes[i];
        for (int j = 0; j < 8; j++, b >>= 1)
            crc = (crc << 1) ^ (((crc >> 7) ^ (b & 1)) ? 7 : 0);
    }
    return crc;
}

static void
wire_let_go(void)
{
    if (!told_len)
        return;
    // The high bits at its end do not show
    while (told_len < sizeof(told) && told_len % 40)
        told[told_len++] = 1;
    uint8_t bytes[8] = {};
    int count = told_len / 40;
    for (int i = 0; i < count && i < 8; i++)
        for (int j = 0; j < 8; j++)
            bytes[i] |= told[4 * (10 * i + 1 + j) + 2] << j;
    told_len = 0;
    reply_bits = 0;
    if (!powered || bytes[0] != 0xf5 || bytes[1] != 0)
        return;
    uint8_t reg = bytes[2] & 0x7f;
    if (bytes[2] & 0x80) {
        if (bytes[7] != crc8(bytes, 7))
            return;
        uint32_t value = (uint32_t)bytes[3] << 24 | bytes[4] << 16
                         | bytes[5] << 8 | bytes[6];
        // Ones clear what it has noticed
        registers[reg] = reg == 1 ? registers[1] & ~value : value;
        written++;
        return;
    }
    if (bytes[3] != crc8(bytes, 3))
        return;
    registers[2] = written;
    uint32_t value = registers[reg];
    uint8_t out[8] = { 0x05, 0xff, reg, value >> 24, value >> 16, value >> 8
                       , value };
    out[7] = crc8(out, 7);
    reply_at = now + 24 * BIT;
    for (int i = 0; i < 8; i++) {
        reply[reply_bits++] = 0;
        for (int j = 0; j < 8; j++)
            reply[reply_bits++] = out[i] >> j & 1;
        reply[reply_bits++] = 1;
    }
}

static uint8_t
wire_read(void)
{
    if (now < reply_at || !reply_bits)
        return 1;
    uint32_t bit = (now - reply_at) / BIT;
    return bit < reply_bits ? reply[bit] : 1;
}


/****************************************************************
 * Pins
 ****************************************************************/

static void
set(uint8_t pin, uint8_t value)
{
    value = !!value;
    if (pin == WIRE)
        wire_is(value, now);
    else if (outputs[pin] != value && event_count < EVENTS) {
        events[event_count].at = now;
        events[event_count].pin = pin;
        events[event_count++].value = value;
    }
    outputs[pin] = value;
}

struct gpio_out gpio_out_setup(uint8_t pin, uint8_t val) {
    set(pin, val);
    return (struct gpio_out){.pin=pin};
}
void gpio_out_reset(struct gpio_out g, uint8_t val) { set(g.pin, val); }
void gpio_out_toggle_noirq(struct gpio_out g) { set(g.pin, !outputs[g.pin]); }
void gpio_out_toggle(struct gpio_out g) { set(g.pin, !outputs[g.pin]); }
void gpio_out_write(struct gpio_out g, uint8_t val) { set(g.pin, val); }
struct gpio_in gpio_in_setup(uint8_t pin, int8_t pull_up) {
    return (struct gpio_in){.pin=pin};
}
void gpio_in_reset(struct gpio_in g, int8_t pull_up) {
    if (g.pin == WIRE)
        wire_let_go();
}
uint8_t gpio_in_read(struct gpio_in g) {
    return g.pin == WIRE ? wire_read() : inputs >> g.pin & 1;
}
struct gpio_pwm gpio_pwm_setup(uint8_t pin, uint32_t cycle_time, uint8_t val) {
    return (struct gpio_pwm){.pin=pin};
}
void gpio_pwm_write(struct gpio_pwm g, uint8_t val) { }
struct gpio_adc gpio_adc_setup(uint8_t pin) {
    return (struct gpio_adc){.pin=pin};
}
uint32_t gpio_adc_sample(struct gpio_adc g) { return 0; }
uint16_t gpio_adc_read(struct gpio_adc g) { return analog; }
void gpio_adc_cancel_sample(struct gpio_adc g) { }
struct spi_config spi_setup(uint32_t bus, uint8_t mode, uint32_t rate) {
    return (struct spi_config){ };
}
void spi_prepare(struct spi_config config) { }
void spi_transfer(struct spi_config config, uint8_t receive_data, uint8_t len
                  , uint8_t *data) { }


/****************************************************************
 * The bus
 ****************************************************************/

int
canhw_send(struct canbus_msg *msg)
{
    if (outgoing_count >= ARRAY_SIZE(outgoing))
        return -1;
    outgoing[outgoing_count++] = *msg;
    return CANMSG_DATA_LEN(msg);
}
void canhw_set_filter(uint32_t id) { filter = id; }
void canhw_get_status(struct canbus_status *status) { }

// Where addresses are counted from, which are longer here than on a chip.
extern char __executable_start[];
void *console_receive_buffer(void) { return __executable_start; }

void
bus_init(void)
{
    uint8_t name[] = "a board that is not there";
    canserial_set_uuid(name, sizeof(name));
}
DECL_INIT(bus_init);


/****************************************************************
 * Time
 ****************************************************************/

static uint32_t next_wake;

// Every look at the clock takes a moment, or whoever waits for it waits for ever.
uint32_t timer_read_time(void) { return now += 8; }
void timer_kick(void) { next_wake = now; }
void timer_init(void) { timer_kick(); }
DECL_INIT(timer_init);
void irq_disable(void) { }
void irq_enable(void) { }
irqstatus_t irq_save(void) { return 0; }
void irq_restore(irqstatus_t flag) { }

void
irq_poll(void)
{
    now += 4;
    if (!timer_is_before(now, next_wake))
        next_wake = timer_dispatch_many();
}

// Says what has happened, and hears what goes on.
static void
exchange(void)
{
    static uint8_t begun;
    if (begun) {
        uint8_t count = outgoing_count;
        put(&count, 1);
        for (int i = 0; i < count; i++) {
            uint16_t id = outgoing[i].id;
            uint8_t len = CANMSG_DATA_LEN(&outgoing[i]);
            put(&id, 2);
            put(&len, 1);
            put(outgoing[i].data, 8);
        }
        put(&event_count, 4);
        for (uint32_t i = 0; i < event_count; i++) {
            put(&events[i].at, 8);
            put(&events[i].pin, 1);
            put(&events[i].value, 1);
        }
        for (size_t at = 0; at < answer_len;) {
            ssize_t ret = write(STDOUT_FILENO, &answer[at], answer_len - at);
            if (ret <= 0)
                exit(0);
            at += ret;
        }
        answer_len = 0;
    }
    int sent = outgoing_count;
    outgoing_count = event_count = 0;
    uint64_t from;
    uint8_t count, was = powered;
    get(&from, 8);
    get(&until, 8);
    get(&inputs, 8);
    get(&analog, 2);
    get(&powered, 1);
    get(&count, 1);
    if (powered && !was) {
        memset(registers, 0, sizeof(registers));
        registers[1] = 1;
        written = 0;
    }
    if (now < from)
        now = from;
    if (!begun)
        next_wake = now;
    begun = 1;
    for (int i = 0; i < count; i++) {
        uint16_t id;
        uint8_t len;
        struct canbus_msg msg = {};
        get(&id, 2);
        get(&len, 1);
        get(msg.data, 8);
        msg.id = id;
        msg.dlc = len;
        if (id == CANBUS_ID_ADMIN || (filter && (id & ~1) == filter))
            canbus_process_data(&msg);
    }
    if (sent)
        canbus_notify_tx();
}

// Nothing to do until something happens.
void
irq_wait(void)
{
    int32_t left = next_wake - (uint32_t)now;
    if (left > 0)
        now = now + left < until ? now + left : until;
    if (now >= until)
        exchange();
    irq_poll();
}

void
command_reset(uint32_t *args)
{
    // It is gone at once, and says no more. What it had switched on goes off.
    uint8_t nothing[5] = { 0xff };
    if (write(STDOUT_FILENO, nothing, 5) == 5)
        execv("/proc/self/exe", arguments);
    exit(1);
}
DECL_COMMAND_FLAGS(command_reset, HF_IN_SHUTDOWN, "reset");

int
main(int argc, char **argv)
{
    arguments = argv;
    exchange();
    sched_main();
    return 0;
}
