// SPDX-License-Identifier: GPL-3.0-only
//
// A printer's own board that is not there: Klipper's own code for boards, unchanged, with this in
// place of a chip. Its clock goes on only as far as whoever started it says, so that nothing
// depends on how quick the computer is. `tools/motion-sim/src/board.rs` is the other end.
//
// It is started with its name, of which its number on a CAN bus is made, and what is wired to
// it, a word each: `adc=PIN` for a sensor, `uart=PIN,ADDRESS[,DIAG[,SELECT,IS]]` for a TMC2209 on one wire, connected
// to it while a pin is so,
// `spi=CS,SCLK,MOSI,MISO[,DIAG]` for a TMC2130 or one of its kin on four, `short=` for a
// TMC2660, `heat=KIND,CS` for a chip that reads a sensor (Klipper's `thermocouple_type`) and
// gets the first 16 bits of what it says, `adxl=CS` for an ADXL345 on the chip's own four, and
// `hx71=DOUT,SCLK,HERTZ` for an HX717 with a load cell, with pins by their numbers.
//
// It is told, on its standard input: from when and until when to run (64 bits each, in ticks),
// what each pin is at (twice 64 bits), what the converter reads for each sensor (eight times 16
// bits), which drivers feel that their motor is held (16 bits), whether they have power, how
// many samples an ADXL345 takes now, or 255 if its wires are off (8 bits each), those samples
// (three times 16 bits each), what an HX717 reads from when and until when that is (32 bits
// each), how many frames follow (8 bits), and the frames: identifier (16
// bits), length (8 bits) and 8 bytes. It answers with how many frames there are and the frames, and then how many pins
// changed (32 bits) and for each when (64 bits), which one and to what (8 bits each), and how
// much each of eight drivers gives its motor, from 0 to 31 (8 bits each). 255 frames
// are none: it has started anew. On a serial wire a frame is some bytes, and its identifier is
// nothing.

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include "autoconf.h"
#include "board/gpio.h"
#include "board/irq.h"
#include "board/misc.h"
#include "board/timer_irq.h"
#include "command.h"
#include "generic/canbus.h"
#if CONFIG_SERIAL
#include "generic/serial_irq.h"
#else
#include "generic/canserial.h"
#endif
#include "sched.h"

DECL_ENUMERATION_RANGE("pin", "PA0", 0, 16);
DECL_ENUMERATION_RANGE("pin", "PB0", 16, 16);
DECL_ENUMERATION_RANGE("pin", "PC0", 32, 16);
DECL_ENUMERATION_RANGE("pin", "PD0", 48, 16);
DECL_ENUMERATION_RANGE("pin", "PE0", 64, 16);
DECL_ENUMERATION_RANGE("pin", "PF0", 80, 16);
DECL_ENUMERATION_RANGE("pin", "PG0", 96, 16);
DECL_ENUMERATION("pin", "ADC_TEMPERATURE", 127);
DECL_ENUMERATION_RANGE("spi_bus", "spi1", 0, 3);
DECL_ENUMERATION("spi_bus", "spi2a", 3);
DECL_ENUMERATION("spi_bus", "spi3a", 5);
DECL_CONSTANT("ADC_MAX", 4095);
DECL_CONSTANT_STR("MCU", "stm32f407xx");

static char **arguments;
static uint64_t now, until;
static uint64_t inputs[2];
static uint16_t analog[8];
static uint8_t analog_pins[8], analog_count;
// Which chip reads that sensor and says it in numbers, from one on, as in Klipper's
// thermocouple.c, and what it has been told
static uint8_t chips[8], chip_told[8][4];
static uint16_t held;
static uint8_t powered;

#define EVENTS 65536
static struct { uint64_t at; uint8_t pin, value; } events[EVENTS];
static uint32_t event_count;
static uint8_t outputs[128];

static struct canbus_msg outgoing[3];
static uint32_t outgoing_count;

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
 * What drives motors
 ****************************************************************/

#define BIT (CONFIG_CLOCK_FREQ / 40000)
#define NONE 255

static struct driver {
    uint32_t registers[128];
    uint8_t written, address;
    // On four wires what picks it out, or on one that
    uint8_t is_spi, is_short, pin, clock, in, out, diag;
    // Of several on one wire, what connects this one to it, and how
    uint8_t select, selected;
    // What comes in, and what goes out
    uint64_t shifts;
    uint32_t last;
    uint8_t bits, asked, last_out;
} drivers[8];
static uint8_t driver_count;

// Whether its motor is held, and it is told to say so
static uint8_t
feels(int i)
{
    struct driver *d = &drivers[i];
    if (!(held >> i & 1) || !powered || !d->registers[0x14])
        return 0;
    if (d->is_spi)
        return (d->registers[0] & 0x100) && !(d->registers[0] & 4);
    return d->registers[0x40] && !(d->registers[0] & 4) && !d->registers[0x13];
}

static struct wire {
    uint8_t pin;
    uint64_t told_at;
    uint8_t told[2048]; // the wire at every quarter of a bit
    uint32_t told_len;
    // How long a bit is, which a driver measures at the first four of every message
    uint32_t bit;
    uint8_t before, edges;
    uint64_t changed_at;
    uint8_t reply[10 * 8];
    uint64_t reply_at;
    uint32_t reply_bits;
} wires[8];
static uint8_t wire_count;

static struct wire *
wire_of(uint8_t pin)
{
    for (int i = 0; i < wire_count; i++)
        if (wires[i].pin == pin)
            return &wires[i];
    return NULL;
}

static void wire_let_go(struct wire *w);

static void
wire_is(struct wire *w, uint8_t value, uint64_t at)
{
    // High for longer than any byte: what was said before is over
    if (w->told_len && w->before && !value && at - w->changed_at > 12 * w->bit)
        wire_let_go(w);
    w->changed_at = at;
    if (!w->told_len && value)
        return;
    if (!w->told_len) {
        w->told_at = at;
        w->before = 0;
        w->bit = BIT;
        w->edges = 1;
        w->told[w->told_len++] = 0;
        return;
    }
    if (value != w->before && w->edges < 5 && ++w->edges == 5) {
        w->bit = (at - w->told_at + 2) / 4;
        for (w->told_len = 0; w->told_len < 16; w->told_len++)
            w->told[w->told_len] = w->told_len / 4 & 1;
    }
    uint32_t end = (at - w->told_at) * 4 / w->bit;
    while (w->told_len < end && w->told_len < sizeof(w->told))
        w->told[w->told_len++] = w->before;
    w->before = value;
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
is_told(struct driver *d, uint8_t reg, uint32_t value)
{
    // Ones clear what it has noticed
    d->registers[reg] = reg == 1 ? d->registers[1] & ~value : value;
    d->written++;
}

static void
wire_let_go(struct wire *w)
{
    if (!w->told_len)
        return;
    // The high bits at its end do not show
    while (w->told_len < sizeof(w->told) && w->told_len % 40)
        w->told[w->told_len++] = 1;
    uint8_t bytes[8] = {};
    int count = w->told_len / 40;
    for (int i = 0; i < count && i < 8; i++)
        for (int j = 0; j < 8; j++)
            bytes[i] |= w->told[4 * (10 * i + 1 + j) + 2] << j;
    w->told_len = 0;
    w->reply_bits = 0;
    struct driver *d = NULL;
    for (int i = 0; i < driver_count; i++)
        if (!drivers[i].is_spi && drivers[i].pin == w->pin
            && drivers[i].address == bytes[1]
            && (drivers[i].select == NONE
                || outputs[drivers[i].select] == drivers[i].selected))
            d = &drivers[i];
    if (!powered || bytes[0] != 0xf5 || !d)
        return;
    uint8_t reg = bytes[2] & 0x7f;
    if (bytes[2] & 0x80) {
        if (bytes[7] == crc8(bytes, 7))
            is_told(d, reg, (uint32_t)bytes[3] << 24 | bytes[4] << 16
                            | bytes[5] << 8 | bytes[6]);
        return;
    }
    if (bytes[3] != crc8(bytes, 3))
        return;
    d->registers[2] = d->written;
    uint32_t value = d->registers[reg];
    uint8_t out[8] = { 0x05, 0xff, reg, value >> 24, value >> 16, value >> 8
                       , value };
    out[7] = crc8(out, 7);
    // It has heard the last bit out in the middle of that, and counts from there
    w->reply_at = now + 23 * w->bit + w->bit / 2;
    for (int i = 0; i < 8; i++) {
        w->reply[w->reply_bits++] = 0;
        for (int j = 0; j < 8; j++)
            w->reply[w->reply_bits++] = out[i] >> j & 1;
        w->reply[w->reply_bits++] = 1;
    }
}

static uint8_t
wire_read(struct wire *w)
{
    if (now < w->reply_at || !w->reply_bits)
        return 1;
    uint32_t bit = (now - w->reply_at) / w->bit;
    return bit < w->reply_bits ? w->reply[bit] : 1;
}

// How many bits it is told at a time, of which a short one takes the last twenty
static uint8_t width(struct driver *d) { return d->is_short ? 24 : 40; }

// How a TMC2660 is: how much it gives its motor, and that this stands still
static uint32_t
is_well(struct driver *d)
{
    uint32_t what = d->registers[0xe] >> 4 & 3;
    return (what == 2 ? (d->registers[0xc] & 0x1f) << 14 : 0) | 0x800;
}

// Four wires: what was asked last comes out while the next goes in
static void
picked(struct driver *d, uint8_t is)
{
    if (is) {
        // Of what it was told it says just that
        uint32_t value = d->asked & 0x80 ? d->last : d->registers[d->asked];
        d->shifts = !powered ? 0 : d->is_short ? is_well(d) : value;
        d->bits = 0;
        return;
    }
    if (d->bits != width(d) || !powered)
        return;
    if (d->is_short) {
        uint8_t reg = d->shifts >> 19 & 1 ? d->shifts >> 16 & 0xe : 0;
        d->registers[reg] = d->shifts & (reg ? 0x1ffff : 0x3ffff);
        d->written++;
        return;
    }
    uint8_t reg = d->shifts >> 32;
    if (reg & 0x80)
        is_told(d, reg & 0x7f, d->shifts);
    d->asked = reg;
    d->last = d->shifts;
}

static void
spi_pin(uint8_t pin, uint8_t value)
{
    for (int i = 0; i < driver_count; i++) {
        struct driver *d = &drivers[i];
        if (!d->is_spi)
            continue;
        if (pin == d->pin)
            picked(d, !value);
        else if (pin == d->clock && value && !outputs[d->pin]) {
            uint64_t all = (1ull << width(d)) - 1;
            d->last_out = d->shifts >> (width(d) - 1) & 1;
            d->shifts = (d->shifts << 1 | outputs[d->in]) & all;
            d->bits++;
        }
    }
}

static int
spi_read(uint8_t pin)
{
    for (int i = 0; i < driver_count; i++) {
        struct driver *d = &drivers[i];
        // It was there before the clock went up, and that has just moved it on
        if (d->is_spi && pin == d->out && !outputs[d->pin])
            return d->last_out;
    }
    return -1;
}


/****************************************************************
 * Pins
 ****************************************************************/

// An HX717, which has another sample at its own pace, and is asked for it bit by bit
static struct {
    uint8_t is_there, data, clock, is_ready, bits, last_out;
    uint64_t period, ready_at, high_since;
    int32_t value;
    // What it reads, from when and until when
    int32_t reads[2];
    uint64_t from;
    uint32_t seed;
} cell;

static void cell_clock(uint8_t value);
static uint8_t cell_read(void);

static void
set(uint8_t pin, uint8_t value)
{
    value = !!value;
    struct wire *w = wire_of(pin);
    if (w)
        wire_is(w, value, now);
    else if (outputs[pin] != value) {
        uint8_t is_spi = 0;
        for (int i = 0; i < driver_count; i++)
            is_spi |= drivers[i].is_spi && (pin == drivers[i].pin
                      || pin == drivers[i].clock || pin == drivers[i].in);
        if (cell.is_there && pin == cell.clock)
            cell_clock(value);
        else if (is_spi)
            spi_pin(pin, value);
        else if (event_count < EVENTS) {
            events[event_count].at = now;
            events[event_count].pin = pin;
            events[event_count++].value = value;
        }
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
    struct wire *w = wire_of(g.pin);
    if (w)
        wire_let_go(w);
}
uint8_t gpio_in_read(struct gpio_in g) {
    struct wire *w = wire_of(g.pin);
    if (w)
        return wire_read(w);
    if (cell.is_there && g.pin == cell.data)
        return cell_read();
    int spi = spi_read(g.pin);
    if (spi >= 0)
        return spi;
    for (int i = 0; i < driver_count; i++)
        if (drivers[i].diag == g.pin)
            return feels(i);
    return inputs[g.pin / 64] >> (g.pin % 64) & 1;
}
struct gpio_pwm gpio_pwm_setup(uint8_t pin, uint32_t cycle_time, uint8_t val) {
    set(pin, !!val);
    return (struct gpio_pwm){.pin=pin};
}
// Only whether it is on at all is seen, and not for how much of the time.
void gpio_pwm_write(struct gpio_pwm g, uint8_t val) { set(g.pin, !!val); }
DECL_CONSTANT("PWM_MAX", 255);
struct gpio_adc gpio_adc_setup(uint8_t pin) {
    return (struct gpio_adc){.pin=pin};
}
uint32_t gpio_adc_sample(struct gpio_adc g) { return 0; }
uint16_t gpio_adc_read(struct gpio_adc g) {
    for (int i = 0; i < analog_count; i++)
        if (analog_pins[i] == g.pin && !chips[i])
            return analog[i];
    return 4095;
}
void gpio_adc_cancel_sample(struct gpio_adc g) { }

// An ADXL345, which keeps up to 32 samples until it is asked for them
static struct {
    uint8_t is_there, is_off, pin, registers[64], count;
    int16_t kept[32][3];
} shakes;

static void
shakes_take(int16_t *sample)
{
    // Bit 3 of its register for power has it measure
    if (!shakes.is_there || !(shakes.registers[0x2d] & 8) || shakes.count >= 32)
        return;
    memcpy(shakes.kept[shakes.count++], sample, 6);
}

static void
shakes_transfer(uint8_t receive_data, uint8_t len, uint8_t *data)
{
    uint8_t at = data[0] & 0x3f;
    if (shakes.is_off) {
        memset(data, 0xff, len);
        return;
    }
    if (!(data[0] & 0x80)) {
        if (len > 1)
            shakes.registers[at] = data[1];
        if (at == 0x2d)
            shakes.count = 0;
        return;
    }
    // From its data on, to how many samples it has left
    shakes.registers[0] = 0xe5;
    if (at == 0x32 && len > 6) {
        memcpy(&shakes.registers[0x32], shakes.kept[0], 6);
        if (shakes.count)
            memmove(shakes.kept[0], shakes.kept[1], 6 * --shakes.count);
    }
    shakes.registers[0x39] = shakes.count;
    for (int i = 1; receive_data && i < len; i++)
        data[i] = shakes.registers[(at + i - 1) & 0x3f];
}

static void
cell_take(void)
{
    if (cell.is_ready && (cell.bits || now < cell.ready_at + cell.period))
        return;
    while (cell.is_ready && now >= cell.ready_at + cell.period)
        cell.ready_at += cell.period;
    if (now < cell.ready_at)
        return;
    double part = until > cell.from ? ((double)cell.ready_at - cell.from) / (until - cell.from) : 0;
    cell.seed = cell.seed * 1103515245 + 12345;
    int32_t noise = (int)(cell.seed >> 16 & 127) - 64;
    cell.value = cell.reads[0] + part * (cell.reads[1] - cell.reads[0]) + noise;
    cell.is_ready = 1;
    cell.bits = 0;
}

static void
cell_clock(uint8_t value)
{
    if (!value) {
        // It rests if that was high for long, and takes some to be right again
        if (now - cell.high_since > CONFIG_CLOCK_FREQ / 1000000 * 60) {
            cell.is_ready = 0;
            cell.ready_at = now + 4 * cell.period;
        }
        return;
    }
    cell.high_since = now;
    if (!cell.is_ready)
        return;
    cell.bits++;
    cell.last_out = cell.bits > 24 || cell.value >> (24 - cell.bits) & 1;
    if (cell.bits > 24) {
        cell.is_ready = 0;
        while (cell.ready_at <= now)
            cell.ready_at += cell.period;
    }
}

static uint8_t
cell_read(void)
{
    if (shakes.is_off || outputs[cell.clock])
        return 1;
    cell_take();
    return cell.is_ready ? cell.bits && cell.last_out : 1;
}

static void
chip_transfer(int i, uint8_t receive_data, uint8_t len, uint8_t *data)
{
    uint8_t kind = chips[i] - 1, at = data[0], says[4] = { analog[i] >> 8, analog[i] };
    // Two that have registers, of which the first says whether it measures at all
    uint8_t has = kind == 1 || kind == 2;
    if (has && at & 0x80) {
        for (int k = 1; k < len; k++)
            if ((at & 0x7f) + k - 1 < 4)
                chip_told[i][(at & 0x7f) + k - 1] = data[k];
        return;
    }
    if (!receive_data)
        return;
    memset(data, 0, len);
    if (!powered || (has && !(chip_told[i][0] & 0x80)))
        return;
    if (!has)
        memcpy(data, says, len < 4 ? len : 4);
    else if (at == (kind == 1 ? 0x0c : 0x01))
        memcpy(&data[1], says, len > 3 ? 3 : len - 1);
}

struct spi_config spi_setup(uint32_t bus, uint8_t mode, uint32_t rate) {
    return (struct spi_config){ };
}
void spi_prepare(struct spi_config config) { }
void spi_transfer(struct spi_config config, uint8_t receive_data, uint8_t len
                  , uint8_t *data) {
    if (shakes.is_there && !outputs[shakes.pin] && len)
        return shakes_transfer(receive_data, len, data);
    for (int i = 0; i < analog_count; i++)
        if (chips[i] && !outputs[analog_pins[i]] && len)
            return chip_transfer(i, receive_data, len, data);
    for (int i = 0; i < driver_count; i++) {
        struct driver *d = &drivers[i];
        if (!d->is_spi || outputs[d->pin])
            continue;
        for (; len; len--, data++) {
            uint8_t in = *data;
            if (receive_data)
                *data = d->shifts >> (width(d) - 8);
            d->shifts = (d->shifts << 8 | in) & ((1ull << width(d)) - 1);
            d->bits += 8;
        }
    }
}


/****************************************************************
 * The bus
 ****************************************************************/

// Where addresses are counted from, which are longer here than on a chip.
extern char __executable_start[];
void *console_receive_buffer(void) { return __executable_start; }

#if CONFIG_SERIAL
void serial_enable_tx_irq(void) { }

static void
collect(void)
{
    while (outgoing_count < ARRAY_SIZE(outgoing)) {
        struct canbus_msg *msg = &outgoing[outgoing_count];
        msg->id = 0;
        for (msg->dlc = 0; msg->dlc < 8; msg->dlc++)
            if (serial_get_tx_byte(&msg->data[msg->dlc]) < 0)
                break;
        if (!msg->dlc)
            break;
        outgoing_count++;
    }
}

static void
hears(struct canbus_msg *msg)
{
    for (int i = 0; i < msg->dlc; i++)
        serial_rx_byte(msg->data[i]);
}
static void sent(void) { }
void bus_init(void) { }
#else
static uint32_t filter;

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
static void collect(void) { }

static void
hears(struct canbus_msg *msg)
{
    if (msg->id == CANBUS_ID_ADMIN || (filter && (msg->id & ~1) == filter))
        canbus_process_data(msg);
}
static void sent(void) { canbus_notify_tx(); }

void
bus_init(void)
{
    canserial_set_uuid((uint8_t *)arguments[1], strlen(arguments[1]) + 1);
}
#endif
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
    collect();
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
        for (int i = 0; i < 8; i++) {
            struct driver *d = &drivers[i];
            uint8_t gives = d->is_short ? d->registers[0xc] & 0x1f
                : d->registers[0x10] >> 8 & 0x1f;
            put(&gives, 1);
        }
        for (size_t at = 0; at < answer_len;) {
            ssize_t ret = write(STDOUT_FILENO, &answer[at], answer_len - at);
            if (ret <= 0)
                exit(0);
            at += ret;
        }
        answer_len = 0;
    }
    int went = outgoing_count;
    outgoing_count = event_count = 0;
    uint64_t from;
    uint8_t count, was = powered;
    get(&from, 8);
    get(&until, 8);
    get(inputs, sizeof(inputs));
    get(analog, sizeof(analog));
    get(&held, 2);
    get(&powered, 1);
    get(&count, 1);
    shakes.is_off = count == 255;
    for (count = shakes.is_off ? 0 : count; count; count--) {
        int16_t sample[3];
        get(sample, 6);
        shakes_take(sample);
    }
    get(cell.reads, sizeof(cell.reads));
    cell.from = from;
    get(&count, 1);
    if (powered && !was) {
        for (int i = 0; i < driver_count; i++) {
            memset(drivers[i].registers, 0, sizeof(drivers[i].registers));
            drivers[i].registers[1] = 1;
            drivers[i].written = 0;
        }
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
        hears(&msg);
    }
    if (went)
        sent();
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
    uint8_t nothing[13] = { 0xff };
    if (write(STDOUT_FILENO, nothing, 13) == 13)
        execv("/proc/self/exe", arguments);
    exit(1);
}
DECL_COMMAND_FLAGS(command_reset, HF_IN_SHUTDOWN, "reset");

// What a chip has written down about its own sensor: STM32F4's
static void
note_temperatures(void)
{
    // Addresses that it is told are counted from there
    uint16_t *notes = mmap(__executable_start + 0x1fff7000, 4096, PROT_READ | PROT_WRITE
                           , MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0);
    if (notes == MAP_FAILED)
        exit(2);
    notes[0xa2c / 2] = 943;
    notes[0xa2e / 2] = 1191;
}

int
main(int argc, char **argv)
{
    arguments = argv;
    note_temperatures();
    for (int i = 2; i < argc; i++) {
        int p[5] = { 0, 0, 0, 0, NONE };
        struct driver *d = &drivers[driver_count];
        if (sscanf(argv[i], "adc=%d", &p[0]) == 1)
            analog_pins[analog_count++] = p[0];
        else if (sscanf(argv[i], "hx71=%d,%d,%d", &p[0], &p[1], &p[2]) == 3) {
            cell.is_there = 1;
            cell.data = p[0];
            cell.clock = p[1];
            // Its own pace is not quite what it is said to be
            cell.period = CONFIG_CLOCK_FREQ / (p[2] * 1.013);
        } else if (sscanf(argv[i], "heat=%d,%d", &p[0], &p[1]) == 2) {
            chips[analog_count] = p[0] + 1;
            analog_pins[analog_count++] = p[1];
            outputs[p[1]] = 1;
        } else if (sscanf(argv[i], "adxl=%d", &p[0]) == 1) {
            shakes.is_there = outputs[p[0]] = 1;
            shakes.pin = p[0];
        } else if (sscanf(argv[i], "spi=%d,%d,%d,%d,%d", &p[0], &p[1], &p[2]
                        , &p[3], &p[4]) >= 4
                   || sscanf(argv[i], "short=%d,%d,%d,%d", &p[0], &p[1]
                             , &p[2], &p[3]) == 4) {
            *d = (struct driver){ .is_spi = 1, .is_short = *argv[i] == 's' && argv[i][1] == 'h', .pin = p[0], .clock = p[1]
                                  , .in = p[2], .out = p[3], .diag = p[4] };
            outputs[p[0]] = outputs[p[1]] = 1;
            driver_count++;
        } else if (sscanf(argv[i], "uart=%d,%d,%d,%d,%d", &p[0], &p[1], &p[4], &p[2]
                          , &p[3]) >= 2) {
            uint8_t has = p[2] || p[3];
            *d = (struct driver){ .pin = p[0], .address = p[1], .diag = p[4]
                                  , .select = has ? p[2] : NONE, .selected = p[3] };
            driver_count++;
            if (!wire_of(p[0])) {
                wires[wire_count].before = 1;
                wires[wire_count++].pin = p[0];
            }
        }
    }
    exchange();
    sched_main();
    return 0;
}
