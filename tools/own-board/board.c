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
// TMC2660, `clocked=` for a TMC5262, whose clock has to be begun, `warm=IS_HTU,ADDRESS` for an LM75 or an HTU21D on two wires, which says the 16 bits that it gets and is
// not there if those are all set, `angle=KIND,CS` for a chip that says how far a motor has turned (of `hs_cnc::ANGLES`), that of the driver
// that is named last before it, `heat=KIND,CS` for a chip that reads a sensor (Klipper's `thermocouple_type`) and
// gets the first 16 bits of what it says, `volts=ADDRESS,WHICH` for one input of an ADS1115 on two wires, which says
// the 16 bits that it gets, `notes=ADDRESS` for any other chip on two wires that is only told something, `log=FILE` for
// where that is written down, `shakes=KIND,CS,ADDRESS` for an accelerometer,
// of `hs_cnc::ACCELEROMETERS`, on the chip's own four, or on two if CS is 255, and
// `cell=KIND,DOUT,SCLK,HERTZ,INPUTS` for what reads a load cell: an HX717 (0), a CS1237, an ADS1220, for which these are
// the pins that say that it has something new and that pick it out, or an ADS131M0x with so many
// inputs, up to four of them, or `coil=ADDRESS[,INTB]` for an LDC1612 with
// a coil on two wires, or `front=CS,DC,RESET,SCL,SDA,FILE` for the display of one of Prusa's, what feels a finger, and
// where that shows and is told what it does (`struct front_shows`). Pins are by their numbers.
//
// It is told, on its standard input: from when and until when to run (64 bits each, in ticks),
// what each pin is at (twice 64 bits), what the converter reads for each sensor (eight times 16
// bits), which drivers feel that their motor is held (16 bits), whether they have power, how
// many samples an accelerometer takes now, or 255 if its wires are off (8 bits each), those samples
// (three times 16 bits each), what each of four load cells reads, or the first an LDC1612, from when and until when that is
// (32 bits each), what the first reads on its other channel (32 bits), what has come back on the wire for what hangs behind it (how
// long that is, or 255 for not yet, and so many
// bytes), how many frames follow (8 bits), and the frames: identifier (16
// bits), length (8 bits) and 8 bytes. It answers with how many frames there are and the frames, and then how many pins
// changed (32 bits) and for each when (64 bits), which one and to what (8 bits each), and how
// much each of eight drivers gives its motor, from 0 to 31 (8 bits each), where in a round of its magnets each has
// its motor, from 0 to 1023 (16 bits each), and what it says to what hangs behind it (how
// long that is, or 0, and so many bytes). 255 frames
// are none: it has started anew. On a serial wire a frame is some bytes, and its identifier is
// nothing.

#include <fcntl.h>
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
// Those that say by two wires how warm it is: their addresses, or 0
static uint8_t warm[8], warm_is_htu[8];
// Those that measure a voltage: their addresses, or 0, which input it is, and what each was told
static uint8_t volts[8], volts_at[8];
static uint16_t volts_told[8];
// Those that are only told something, and where that goes
static uint8_t notes_at[8], notes_count;
static FILE *notes_to;
static uint16_t held;
static uint8_t powered;

#define EVENTS 65536
static struct { uint64_t at; uint8_t pin, value; } events[EVENTS];
static uint32_t event_count;
static uint8_t outputs[128];

// The wire for what hangs behind it, as the Klipper of github.com/hyiger/coreone-indx-klipper speaks on it. That
// one waits until the answer is there and does nothing else meanwhile, which this does not
#define BEHIND 52
#define NONE 255
static struct {
    uint8_t is_there, says_len, says[NONE], heard_len, heard[NONE], waits;
    uint32_t said;
} behind;
// Somebody waits for all of it, or takes what is there
enum { WHOLE = 1, PARTS };

void
command_config_puppybus_bus(uint32_t *args)
{
    if (behind.is_there)
        shutdown("puppybus already configured");
    behind.is_there = 1;
}
DECL_COMMAND(command_config_puppybus_bus, "config_puppybus_bus de_pin=%u baud=%u de_tx_level=%u");

void
command_puppybus_txrx(uint32_t *args)
{
    if (!behind.is_there)
        shutdown("puppybus not configured");
    // The other end is told one thing at a time
    if (args[0] > BEHIND || behind.waits)
        shutdown("puppybus write too large");
    behind.says_len = args[0];
    memcpy(behind.says, command_decode_ptr(args[1]), args[0]);
    behind.waits = WHOLE;
    behind.heard_len = NONE;
}
DECL_COMMAND(command_puppybus_txrx, "puppybus_txrx write=%*s read_timeout=%u gap=%u");
DECL_CONSTANT("PUPPYBUS_TXRX_MAX", BEHIND);

void
behind_task(void)
{
    if (behind.waits != WHOLE || behind.heard_len == NONE)
        return;
    behind.waits = 0;
    if (behind.heard_len > BEHIND)
        behind.heard_len = BEHIND;
    sendf("puppybus_response read=%*s", behind.heard_len, behind.heard);
}
DECL_TASK(behind_task);

#if CONFIG_HAVE_PUPPYBUS || HAS_LONG
// The same for what asks an INDX by itself (src/indx_head.c there), or for more at once, which does not wait
#include "board/puppybus.h"

int
puppybus_xfer_start(const uint8_t *tx, uint_fast8_t len, struct task_wake *wake)
{
    if (!behind.is_there || len > PUPPYBUS_XFER_MAX)
        return -1;
    behind.says_len = len;
    memcpy(behind.says, tx, len);
    behind.waits = PARTS;
    behind.heard_len = NONE;
    // 230400 bits a second
    behind.said = timer_read_time() + timer_from_us(len * 43);
    return 0;
}

int
puppybus_xfer_sent(uint32_t *end_time)
{
    *end_time = behind.said;
    return behind.waits == PARTS && !timer_is_before(timer_read_time(), behind.said);
}

uint_fast8_t
puppybus_xfer_read(const uint8_t **rx)
{
    *rx = behind.heard;
    return behind.waits != PARTS || behind.heard_len == NONE ? 0 : behind.heard_len;
}

void
puppybus_xfer_end(void)
{
    if (behind.waits == PARTS)
        behind.waits = 0;
}
#endif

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

static struct driver {
    uint32_t registers[128];
    uint8_t written, address;
    // On four wires what picks it out, or on one that
    uint8_t is_spi, is_short, is_clocked, pin, clock, in, out, diag;
    // Of several on one wire, what connects this one to it, and how
    uint8_t select, selected;
    // What comes in, and what goes out
    uint64_t shifts;
    uint32_t last;
    // When its clock runs, if it was told to begin
    uint64_t clock_runs;
    uint8_t bits, asked, last_out;
    // The pins that have it make a step and say which way, and where in a round it is: 256 of a step
    uint8_t has_steps, step, dir;
    uint16_t round;
    // The same of a whole turn, of 200 whole steps
    uint32_t turned;
    // Whether it goes by currents, and where these have its motor in a round, of 65536
    uint8_t is_direct;
} drivers[8];
static uint8_t driver_count;

// Its motor goes by currents from here on, or no longer, or these are others. That is said as pins from `FINE` on: that it
// begins or ends for each driver, and then the low half and the high half of where the motor is
#define FINE 200
static void
says(int pin, uint8_t value)
{
    if (event_count < EVENTS) {
        events[event_count].at = now;
        events[event_count].pin = pin;
        events[event_count++].value = value;
    }
}

static void
says_place(int i, uint16_t place)
{
    says(FINE + 8 + i, place);
    says(FINE + 16 + i, place >> 8);
}

static void
has_currents(struct driver *d)
{
    int i = d - drivers;
    uint8_t is_direct = d->is_spi && !d->is_short && !d->is_clocked && d->registers[0] >> 16 & 1;
    if (!is_direct && !d->is_direct)
        return;
    if (!d->is_direct) {
        says(FINE + i, 1);
        says_place(i, d->round << 6);
    }
    // The first coil has the cosine of it, and the second the sine
    int32_t a = (int32_t)(d->registers[0x2d] << 23) >> 23, b = (int32_t)(d->registers[0x2d] << 7) >> 23;
    double angle = __builtin_atan2(b, a) / 6.283185307179586;
    says_place(i, is_direct ? (uint16_t)(int32_t)__builtin_rint(angle * 65536) : d->round << 6);
    if (!is_direct)
        says(FINE + i, 0);
    d->is_direct = is_direct;
}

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
    if (d->is_clocked && reg == 0xb) {
        value = (value & 0xfff) | (d->registers[0xb] & 0x7000 & ~value);
        if (value & 1)
            d->clock_runs = now + CONFIG_CLOCK_FREQ / 500;
    }
    d->registers[reg] = reg == 1 ? d->registers[1] & ~value : value;
    d->written++;
    if (reg == 0 || reg == 0x2d)
        has_currents(d);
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
    // Or where in a round it has that
    uint32_t is = what == 2 ? d->registers[0xc] & 0x1f : what ? 0 : d->round;
    return is << 14 | 0x800;
}

// Four wires: what was asked last comes out while the next goes in
static void
picked(struct driver *d, uint8_t is)
{
    if (is) {
        // Of what it was told it says just that
        if (d->clock_runs && now >= d->clock_runs) {
            // It has noticed that there was none
            d->registers[0xb] = (d->registers[0xb] & ~1) | 0x6000;
            d->clock_runs = 0;
        }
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

// What reads a load cell, which has another sample at its own pace: an HX717 or a CS1237, which are asked
// for it bit by bit, or an ADS1220 or ADS131M0x, for which `clock` is the pin that picks it out
enum { HX717, CS1237, ADS1220, ADS131 };
static struct cell {
    uint8_t kind, data, clock, is_ready, bits, last_out;
    // What a CS1237 was told, and that it says so; or whether an ADS1220 measures, and how many inputs
    // an ADS131M0x has
    uint8_t told, is_told, runs, inputs;
    uint16_t registers[16], last;
    uint64_t period, ready_at, high_since;
    int32_t value;
    // What it reads, from when and until when
    int32_t reads[2];
    uint64_t from;
    uint32_t seed;
    // The other channel, how often its clock went after the last bit, which says what is next, and what was
    int32_t second;
    uint8_t extra, is_second, was_second;
} cells[4];
static uint8_t cell_count;

// An LDC1612, which counts for as long as its registers say, one time after the other
static struct {
    uint8_t is_there, address, ready, is_new;
    uint16_t registers[128];
    uint32_t value;
} coil;
static void coil_take(void);
static uint16_t coil_get(uint8_t at);

static void cell_clock(struct cell *c, uint8_t value);
static uint8_t cell_read(struct cell *c);
static struct cell *cell_of(uint8_t pin, uint8_t is_clock);

static void front_starts(void);
static void finger_wires(uint8_t pin, uint8_t is);
static uint8_t has_front, front_reset;

// Whether that is for a motor that goes by currents: its driver counts it, and that is all
static uint8_t
is_no_step(uint8_t pin)
{
    for (int i = 0; i < driver_count; i++)
        if (drivers[i].has_steps && drivers[i].step == pin && drivers[i].is_direct)
            return 1;
    return 0;
}

static void
set(uint8_t pin, uint8_t value)
{
    value = !!value;
    if (has_front) {
        finger_wires(pin, value);
        if (pin == front_reset && !value)
            front_starts();
    }
    struct wire *w = wire_of(pin);
    if (w)
        wire_is(w, value, now);
    else if (outputs[pin] != value) {
        uint8_t is_spi = 0;
        for (int i = 0; i < driver_count; i++)
            is_spi |= drivers[i].is_spi && (pin == drivers[i].pin
                      || pin == drivers[i].clock || pin == drivers[i].in);
        struct cell *c = cell_of(pin, 1);
        if (c && c->kind <= CS1237)
            cell_clock(c, value);
        else if (c || cell_of(pin, 0))
            ;
        else if (is_spi)
            spi_pin(pin, value);
        else if (is_no_step(pin))
            ;
        else if (event_count < EVENTS) {
            events[event_count].at = now;
            events[event_count].pin = pin;
            events[event_count++].value = value;
        }
    }
    if (value && !outputs[pin])
        for (int i = 0; i < driver_count; i++) {
            struct driver *d = &drivers[i];
            if (!d->has_steps || d->step != pin)
                continue;
            // As Klipper has it: high is down
            uint16_t by = 1 << (d->is_short ? d->registers[0] & 15 : d->registers[0x6c] >> 24 & 15);
            d->round = (d->round + (outputs[d->dir] ? 1024 - by : by)) & 1023;
            d->registers[0x6a] = d->round;
            d->turned = (d->turned + (outputs[d->dir] ? 200 * 256 - by : by)) % (200 * 256);
        }
    outputs[pin] = value;
}

/****************************************************************
 * What is at the front of one of Prusa's
 ****************************************************************/

// A display and what feels a finger. How it is told is as with src/stm32/display_dma.c of github.com/hyiger/coreone-indx-klipper,
// which has a chip send it on: here so much is only on its way for as long. What it shows is in a file that the other end reads
#define FRONT_WIDE 480
#define FRONT_HIGH 320
#define FRONT_ROOM 512
#define FRONT_PIECE 48
static struct {
    uint8_t is_there, cs, dc, reset, scl, sda;
    // When each piece that is on its way is through, and where in that the next one goes
    uint64_t through[FRONT_ROOM], last;
    uint32_t at;
    // How long a byte takes
    uint32_t byte;
    // The display: the command it is told, how many bytes of that, and where it draws
    uint8_t command, is_awake, colours, way;
    uint32_t count;
    uint16_t from[2], to[2], x, y;
    uint8_t place[4], pixel[3];
    // Letters: how many pixels are still to come, and the colours between both
    uint32_t left;
    uint8_t mixes[16][3];
    // What feels a finger: what is on both wires, and what it is told or says, bit by bit
    uint8_t clock, data, holds, state, bits, byte_is, is_new;
    uint16_t place_is, places;
} front;
static struct front_shows {
    uint8_t picture[FRONT_WIDE * FRONT_HIGH * 3];
    // Whether it is on, how bright, and what somebody did wrong with it; how much was on its way at most
    uint8_t is_on, light;
    uint16_t wrong, most;
    // Where a finger is, and whether anything feels one
    uint16_t finger, x, y, has_touch;
} *shows;

#if CONFIG_HAVE_PUPPYBUS || HAS_LONG
static void
front_starts(void)
{
    front.is_awake = front.colours = front.way = front.command = 0;
    shows->is_on = 0;
}

// The display gets a byte
static void
front_hears(uint8_t is_data, uint8_t byte)
{
    if (!outputs[front.reset]) {
        shows->wrong |= 1;
        return;
    }
    if (!is_data) {
        front.command = byte;
        front.count = 0;
        if (byte == 0x11)
            front.is_awake = 1;
        else if (byte == 0x29 || byte == 0x28)
            shows->is_on = byte == 0x29 && front.is_awake;
        else if (byte == 0x2c) {
            front.x = front.from[0];
            front.y = front.from[1];
        }
        return;
    }
    uint32_t i = front.count++;
    switch (front.command) {
    case 0x36: front.way = byte; break;
    case 0x3a: front.colours = byte; break;
    case 0x51: shows->light = byte; break;
    case 0x2a:
    case 0x2b:
        if (i < 4)
            front.place[i] = byte;
        if (i == 3) {
            int k = front.command - 0x2a;
            front.from[k] = front.place[0] << 8 | front.place[1];
            front.to[k] = front.place[2] << 8 | front.place[3];
            if (front.to[k] >= (k ? FRONT_HIGH : FRONT_WIDE) || front.from[k] > front.to[k])
                shows->wrong |= 2;
        }
        break;
    case 0x2c:
        // Three bytes a pixel, blue first, landscape
        if (front.colours != 0x66 || front.way != 0xe0 || !front.is_awake)
            shows->wrong |= 4;
        front.pixel[i % 3] = byte;
        if (i % 3 != 2)
            break;
        if (front.y > front.to[1]) {
            shows->wrong |= 8;
            break;
        }
        if (front.x < FRONT_WIDE && front.y < FRONT_HIGH)
            for (int k = 0; k < 3; k++)
                shows->picture[3 * (front.y * FRONT_WIDE + front.x) + k] = front.pixel[2 - k];
        if (front.x++ == front.to[0]) {
            front.x = front.from[0];
            front.y++;
        }
    }
}

// Something is on its way to it, which has no room for more than so many of these
static void
front_push(uint8_t is_on, uint8_t is_data, const uint8_t *bytes, uint32_t len, uint32_t times)
{
    uint64_t since = now;
    while (front.through[front.at] > now)
        if (timer_read_time(), now - since > CONFIG_CLOCK_FREQ / 2)
            shutdown("display_dma ring stall");
    uint64_t begins = front.last > now ? front.last : now;
    front.last = begins + (uint64_t)len * times * front.byte;
    front.through[front.at] = front.last;
    front.at = (front.at + 1) % FRONT_ROOM;
    uint16_t waits = 0;
    for (int i = 0; i < FRONT_ROOM; i++)
        waits += front.through[i] > now;
    if (waits > shows->most)
        shows->most = waits;
    for (; is_on && times; times--)
        for (uint32_t i = 0; i < len; i++)
            front_hears(is_data, bytes[i]);
}

static void
front_place(uint32_t *at)
{
    uint8_t two[2][4], commands[] = { 0x2a, 0x2b, 0x2c };
    for (int k = 0; k < 2; k++) {
        uint32_t from = at[k], to = at[k] + at[k + 2] - 1;
        two[k][0] = from >> 8;
        two[k][1] = from;
        two[k][2] = to >> 8;
        two[k][3] = to;
        front_push(1, 0, &commands[k], 1, 1);
        front_push(1, 1, two[k], 4, 1);
    }
    front_push(1, 0, &commands[2], 1, 1);
}

void
command_config_display_dma(uint32_t *args)
{
    if (!front.is_there || args[2] || args[4] != front.cs || args[5] != front.dc)
        shutdown("There is no such display");
    front.byte = 8ull * CONFIG_CLOCK_FREQ / args[3];
}
DECL_COMMAND(command_config_display_dma,
             "config_display_dma oid=%c spi_bus=%u mode=%u rate=%u cs_pin=%u dc_pin=%u");
DECL_ENUMERATION("spi_bus", "spi6_PG12_PG14_PG13", 6);

void
command_display_dma_seg(uint32_t *args)
{
    if (args[2] > FRONT_PIECE)
        shutdown("display_dma segment too long");
    front_push(!(args[1] & 1), args[1] >> 1 & 1, command_decode_ptr(args[3]), args[2], 1);
}
DECL_COMMAND(command_display_dma_seg, "display_dma_seg oid=%c flags=%u data=%*s");

void
command_display_dma_fill(uint32_t *args)
{
    uint8_t colour[FRONT_PIECE];
    for (int i = 0; i < FRONT_PIECE; i++)
        colour[i] = args[5] >> (16 - 8 * (i % 3));
    uint32_t pixels = args[3] * args[4];
    if (!pixels)
        return;
    front_place(&args[1]);
    if (pixels >= FRONT_PIECE / 3)
        front_push(1, 1, colour, FRONT_PIECE, pixels / (FRONT_PIECE / 3));
    if (pixels % (FRONT_PIECE / 3))
        front_push(1, 1, colour, pixels % (FRONT_PIECE / 3) * 3, 1);
}
DECL_COMMAND(command_display_dma_fill, "display_dma_fill oid=%c x=%u y=%u w=%u h=%u color=%u");

void
command_display_dma_aa(uint32_t *args)
{
    if (front.left)
        shows->wrong |= 16;
    for (int i = 0; i < 16; i++)
        for (int k = 0; k < 3; k++) {
            int ink = args[5] >> (16 - 8 * k) & 255, ground = args[6] >> (16 - 8 * k) & 255;
            front.mixes[i][k] = ground + (ink - ground) * i / 15;
        }
    front_place(&args[1]);
    front.left = args[3] * args[4];
}
DECL_COMMAND(command_display_dma_aa, "display_dma_aa oid=%c x=%u y=%u w=%u h=%u fg=%u bg=%u");

void
command_display_dma_aa_data(uint32_t *args)
{
    uint8_t *data = command_decode_ptr(args[2]), out[FRONT_PIECE], len = 0;
    for (uint32_t i = 0; i < args[1]; i++)
        for (int k = 0; k <= (data[i] & 15) && front.left; k++, front.left--) {
            memcpy(&out[len], front.mixes[data[i] >> 4], 3);
            if ((len += 3) == FRONT_PIECE) {
                front_push(1, 1, out, len, 1);
                len = 0;
            }
        }
    if (len)
        front_push(1, 1, out, len, 1);
}
DECL_COMMAND(command_display_dma_aa_data, "display_dma_aa_data oid=%c data=%*s");

// What a GT911 has written at a place
static uint8_t
finger_get(uint16_t at)
{
    static const char is[] = "911";
    if (at >= 0x8140 && at < 0x8144)
        return is[at - 0x8140];
    if (at == 0x814e) {
        // It says so once if something is another
        static uint16_t was[3];
        if (memcmp(was, &shows->finger, sizeof(was)))
            front.is_new = 1;
        memcpy(was, &shows->finger, sizeof(was));
        return front.is_new ? 0x80 | shows->finger : 0;
    }
    switch (at) {
    case 0x8150: return shows->y;
    case 0x8151: return shows->y >> 8;
    case 0x8152: return shows->x;
    case 0x8153: return shows->x >> 8;
    }
    return 0;
}

// One of its two wires is another than before. It answers at 0x5d
enum { FINGER_RESTS, FINGER_CALLED, FINGER_TOLD, FINGER_SAYS };
static void
finger_wires(uint8_t pin, uint8_t is)
{
    if (!front.is_there || (pin != front.scl && pin != front.sda))
        return;
    uint8_t clock = front.clock, data = front.data;
    if (pin == front.scl)
        front.clock = is;
    else
        front.data = is;
    if (clock && front.clock && data != front.data && !front.holds) {
        // It begins, or it is over
        front.state = front.data ? FINGER_RESTS : FINGER_CALLED;
        front.bits = 0;
        return;
    }
    if (front.state == FINGER_RESTS || clock == front.clock)
        return;
    if (front.clock) {
        if (front.bits < 8 && front.state != FINGER_SAYS)
            front.byte_is = front.byte_is << 1 | front.data;
        else if (front.bits == 8 && front.state == FINGER_SAYS && front.data)
            // That was enough
            front.state = FINGER_RESTS;
        front.bits++;
        return;
    }
    if (front.bits == 8 && front.state != FINGER_SAYS) {
        uint8_t is_it = shows->has_touch && outputs[front.reset];
        if (front.state == FINGER_CALLED) {
            is_it = is_it && front.byte_is >> 1 == 0x5d;
            if (!(front.byte_is & 1))
                front.places = 0;
        } else if (front.places < 2) {
            front.place_is = front.place_is << 8 | front.byte_is;
            front.places++;
        } else {
            if (front.place_is == 0x814e && !front.byte_is)
                front.is_new = 0;
            front.place_is++;
        }
        front.holds = is_it;
        if (!is_it)
            front.state = FINGER_RESTS;
        return;
    }
    if (front.bits == 9) {
        front.bits = 0;
        front.holds = 0;
        if (front.state == FINGER_CALLED)
            front.state = front.byte_is & 1 ? FINGER_SAYS : FINGER_TOLD;
        if (front.state == FINGER_SAYS)
            front.byte_is = finger_get(front.place_is++);
    }
    if (front.state == FINGER_SAYS)
        front.holds = front.bits < 8 && !(front.byte_is >> (7 - front.bits) & 1);
}
#else
static void front_starts(void) { }
static void finger_wires(uint8_t pin, uint8_t is) { }
#endif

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
    if (has_front) {
        finger_wires(g.pin, 1);
        // Whoever speaks on that waits for each bit, and timers go on meanwhile
        if (g.pin == front.scl)
            irq_poll();
    }
    struct wire *w = wire_of(g.pin);
    if (w)
        wire_let_go(w);
}
uint8_t gpio_in_read(struct gpio_in g) {
    if (has_front && g.pin == front.sda)
        return !front.holds && front.data;
    struct wire *w = wire_of(g.pin);
    if (w)
        return wire_read(w);
    struct cell *c = cell_of(g.pin, 0);
    if (c)
        return cell_read(c);
    if (coil.is_there && coil.ready && g.pin == coil.ready) {
        coil_take();
        return !coil.is_new;
    }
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
        if (analog_pins[i] == g.pin && !chips[i] && !warm[i] && !volts[i])
            return analog[i];
    return 4095;
}
void gpio_adc_cancel_sample(struct gpio_adc g) { }

// An accelerometer, which keeps some samples until it is asked for them. Its kinds are those of
// `hs_cnc::ACCELEROMETERS`
enum { ADXL345, LIS2DW, LIS3DH, BMI160, MPU9250, ICM20948 };
static struct {
    uint8_t is_there, is_off, pin, address, kind, registers[4][128], count, at;
    int16_t kept[64][3];
    // A BMI160: whether it knows that there are four wires, and when it was woken
    uint8_t knows;
    uint64_t woken;
} shakes;

// Whether what it was told has it measure
static uint8_t
shakes_measure(void)
{
    uint8_t *r = shakes.registers[0];
    switch (shakes.kind) {
    case ADXL345:
        return r[0x2d] & 8;
    case LIS2DW:
        return r[0x20] == 0x94 && r[0x25] == 0x34 && r[0x2e] >> 5 == 6;
    case LIS3DH:
        return r[0x20] == 0x97 && r[0x23] == 0x38 && r[0x24] & 0x40 && r[0x2e] >> 6 == 2;
    case BMI160:
        return shakes.woken && r[0x40] == 0x2c && r[0x41] == 0x0c && r[0x47] & 0x40;
    case MPU9250:
        return !(r[0x6b] & 0x40) && r[0x1c] == 0x10 && r[0x6a] & 0x40 && r[0x23] & 8;
    default:
        return !(r[0x06] & 0x40) && shakes.registers[2][0x14] == 6 && r[0x03] & 0x40
            && r[0x67] & 0x10;
    }
}

static void
shakes_take(int16_t *sample)
{
    uint8_t most = shakes.kind <= LIS3DH ? 32 : 64;
    if (!shakes.is_there || !shakes_measure() || shakes.count >= most)
        return;
    // The others have finer steps than an ADXL345
    for (int i = 0; i < 3; i++)
        shakes.kept[shakes.count][i] = sample[i] * (shakes.kind == ADXL345 ? 1 : 8);
    shakes.count++;
}

static uint8_t
shakes_bank(uint8_t at)
{
    return shakes.kind == ICM20948 && at != 0x7f ? shakes.registers[0][0x7f] >> 4 & 3 : 0;
}

static void
shakes_set(uint8_t at, uint8_t to)
{
    if (shakes.kind == BMI160 && at == 0x7e) {
        if (to == 0x11)
            shakes.woken = now;
        else if (to == 0x10)
            shakes.woken = 0;
        else if (to == 0xb0)
            shakes.count = 0;
        return;
    }
    // It takes 50 ms to wake up
    if (shakes.kind == BMI160 && (!shakes.woken || now - shakes.woken < CONFIG_CLOCK_FREQ / 20))
        return;
    shakes.registers[shakes_bank(at)][at] = to;
    if (!shakes_measure())
        shakes.count = 0;
}

static uint8_t
shakes_get(uint8_t at)
{
    static const uint8_t firsts[] = { 0x32, 0x28, 0x28, 0x24, 0x74, 0x72 };
    uint8_t kind = shakes.kind, first = firsts[kind];
    // All of a sample come from one place if that is where all of them wait
    uint8_t is_one = kind >= BMI160, is_high = kind >= MPU9250;
    if (!shakes_bank(at) && at >= first && at < first + (is_one ? 1 : 6)) {
        uint8_t i = is_one ? shakes.at : at - first;
        uint8_t byte = (uint16_t)shakes.kept[0][i / 2] >> ((i & 1) != is_high ? 8 : 0);
        shakes.at = is_one ? (i + 1) % 6 : 0;
        if (i == 5 && shakes.count)
            memmove(shakes.kept[0], shakes.kept[1], 6 * --shakes.count);
        return byte;
    }
    uint16_t bytes = shakes.count * 6;
    if (kind == ADXL345 && at == 0x39)
        return shakes.count;
    if ((kind == LIS2DW || kind == LIS3DH) && at == 0x2f)
        return shakes.count == 32 ? 0x40 | 31
            : kind == LIS3DH && !shakes.count ? 0x20 : shakes.count;
    if (kind == BMI160 && (at == 0x22 || at == 0x23))
        return at == 0x22 ? bytes : bytes >> 8;
    if (is_high && !shakes_bank(at) && (at == first - 2 || at == first - 1))
        return at == first - 2 ? bytes >> 8 : bytes;
    static const uint8_t ids[][2] = { { 0x00, 0xe5 }, { 0x0f, 0x44 }, { 0x0f, 0x33 }
                                      , { 0x00, 0xd1 }, { 0x75, 0x71 }, { 0x00, 0xea } };
    if (!shakes_bank(at) && at == ids[kind][0])
        return ids[kind][1];
    return shakes.registers[shakes_bank(at)][at];
}

// From one place on it goes from register to register, and round again where samples are
static uint8_t
shakes_next(uint8_t at)
{
    uint8_t kind = shakes.kind;
    if ((kind == LIS2DW || kind == LIS3DH) && at == 0x2d)
        return 0x28;
    if ((kind == BMI160 && at == 0x24) || (kind == MPU9250 && at == 0x74)
        || (kind == ICM20948 && at == 0x72 && !shakes_bank(at)))
        return at;
    return at + 1;
}

static void
shakes_transfer(uint8_t receive_data, uint8_t len, uint8_t *data)
{
    uint8_t kind = shakes.kind, first = data[0], at = first & 0x7f, goes_on = 1;
    if (shakes.is_off) {
        memset(data, 0xff, len);
        return;
    }
    // Two have a bit that says whether it goes on to the next one
    if (kind == ADXL345 || kind == LIS3DH) {
        at &= 0x3f;
        goes_on = first >> 6 & 1;
    }
    if (kind == BMI160 && !shakes.knows) {
        shakes.knows = 1;
        return;
    }
    if (!(first & 0x80)) {
        if (len > 1)
            shakes_set(at, data[1]);
        return;
    }
    for (int i = 1; receive_data && i < len; i++, at = goes_on ? shakes_next(at) : at)
        data[i] = shakes_get(at);
}

#if CONFIG_HAVE_GPIO_I2C
#include "i2ccmds.h"
DECL_ENUMERATION("i2c_bus", "i2c1", 0);

struct i2c_config
i2c_setup(uint32_t bus, uint32_t rate, uint8_t addr)
{
    return (struct i2c_config){ .cfg = addr };
}

// One of those, if somebody is there: it says 0xffff if not
static int
warm_at(uint8_t address)
{
    for (int i = 0; i < analog_count; i++)
        if (warm[i] && warm[i] == address)
            return powered && analog[i] != 0xffff ? i : -1;
    return -1;
}

int
i2c_write(struct i2c_config config, uint8_t write_len, uint8_t *write)
{
    if (coil.is_there && config.cfg == coil.address) {
        if (shakes.is_off || !powered)
            return I2C_BUS_NACK;
        if (write_len == 3) {
            coil.registers[write[0] & 0x7f] = write[1] << 8 | write[2];
            // It begins anew if it is told how
            cells[0].ready_at = now;
        }
        return I2C_BUS_SUCCESS;
    }
    if (warm_at(config.cfg) >= 0)
        return I2C_BUS_SUCCESS;
    for (int i = 0; i < analog_count; i++) {
        if (volts[i] != config.cfg || !volts[i] || !powered)
            continue;
        // All that are on it hear that
        for (int k = i; k < analog_count && write_len == 3 && write[0] == 1; k++)
            if (volts[k] == config.cfg)
                volts_told[k] = write[1] << 8 | write[2];
        return I2C_BUS_SUCCESS;
    }
    for (int i = 0; i < notes_count; i++) {
        if (notes_at[i] != config.cfg || !powered)
            continue;
        fprintf(notes_to, "%d:", config.cfg);
        for (int k = 0; k < write_len; k++)
            fprintf(notes_to, " %d", write[k]);
        fprintf(notes_to, "\n");
        fflush(notes_to);
        return I2C_BUS_SUCCESS;
    }
    if (!shakes.is_there || shakes.is_off || config.cfg != shakes.address)
        return I2C_BUS_NACK;
    if (write_len > 1)
        shakes_set(write[0] & 0x7f, write[1]);
    return I2C_BUS_SUCCESS;
}

int
i2c_read(struct i2c_config config, uint8_t reg_len, uint8_t *reg, uint8_t read_len, uint8_t *read)
{
    if (coil.is_there && config.cfg == coil.address) {
        if (shakes.is_off || !powered || reg_len != 1)
            return I2C_BUS_NACK;
        uint16_t is = coil_get(reg[0]);
        uint8_t says[2] = { is >> 8, is };
        memcpy(read, says, read_len < 2 ? read_len : 2);
        return I2C_BUS_SUCCESS;
    }
    for (int k = 0; k < analog_count; k++) {
        // It measures what it was told last
        if (!volts[k] || volts[k] != config.cfg || !powered
            || (volts_told[k] >> 12 & 7) != volts_at[k])
            continue;
        uint16_t is = reg[0] ? volts_told[k] : analog[k];
        uint8_t says[2] = { is >> 8, is };
        memcpy(read, says, read_len < 2 ? read_len : 2);
        return I2C_BUS_SUCCESS;
    }
    int i = warm_at(config.cfg);
    if (i >= 0) {
        uint8_t says[3] = { analog[i] >> 8, analog[i] };
        for (int k = 0; k < 16; k++)
            says[2] = (says[2] ^ (k & 7 ? 0 : says[k >> 3])) << 1
                ^ ((says[2] ^ (k & 7 ? 0 : says[k >> 3])) & 0x80 ? 0x31 : 0);
        memcpy(read, says, read_len < 3 ? read_len : 3);
        // An HTU21D has no registers
        return warm_is_htu[i] && reg_len ? I2C_BUS_NACK : I2C_BUS_SUCCESS;
    }
    if (!shakes.is_there || shakes.is_off || config.cfg != shakes.address) {
        // Nobody pulls the wires down
        memset(read, 0xff, read_len);
        return I2C_BUS_NACK;
    }
    uint8_t at = reg[0] & 0x7f, goes_on = shakes.kind != LIS3DH || reg[0] & 0x80;
    for (int i = 0; i < read_len; i++, at = goes_on ? shakes_next(at) : at)
        read[i] = shakes_get(at);
    return I2C_BUS_SUCCESS;
}
#endif

static struct cell *
cell_of(uint8_t pin, uint8_t is_clock)
{
    for (int i = 0; i < cell_count; i++)
        if (pin == (is_clock ? cells[i].clock : cells[i].data))
            return &cells[i];
    return NULL;
}

static void
cell_take(struct cell *c)
{
    if (c->is_ready && (c->bits || now < c->ready_at + c->period))
        return;
    while (c->is_ready && now >= c->ready_at + c->period)
        c->ready_at += c->period;
    if (now < c->ready_at)
        return;
    double part = until > c->from ? ((double)c->ready_at - c->from) / (until - c->from) : 0;
    c->seed = c->seed * 1103515245 + 12345;
    int32_t noise = (int)(c->seed >> 16 & 127) - 64;
    c->value = c->reads[0] + part * (c->reads[1] - c->reads[0]) + noise;
    c->is_second = c->kind == HX717 && c->extra == 4;
    c->extra = 0;
    if (c->is_second) {
        c->value = c->second + noise / 8;
        c->was_second = 2;
    } else if (c->was_second) {
        // It takes some to be right again
        c->value -= 20000 * c->was_second--;
    }
    c->is_ready = 1;
    c->bits = 0;
}

static void
cell_taken(struct cell *c)
{
    c->is_ready = 0;
    while (c->ready_at <= now)
        c->ready_at += c->period;
}

static void
cell_clock(struct cell *c, uint8_t value)
{
    if (!value) {
        // It rests if that was high for long, and takes some to be right again
        if (now - c->high_since > CONFIG_CLOCK_FREQ / 1000000 * 60) {
            c->is_ready = c->bits = 0;
            c->ready_at = now + 4 * c->period;
            c->extra = c->was_second = 0;
        }
        return;
    }
    c->high_since = now;
    if (!c->is_ready && !(c->kind == CS1237 && c->bits >= 27)) {
        c->extra += !!c->extra;
        return;
    }
    c->bits++;
    c->last_out = c->bits > 24 || c->value >> (24 - c->bits) & 1;
    if (c->kind == HX717) {
        if (c->bits > 24) {
            c->extra = 1;
            cell_taken(c);
        }
        return;
    }
    // Whether it does as it was told, and nothing
    if (c->bits == 25)
        c->last_out = c->is_told;
    if (c->bits == 26)
        c->last_out = 0;
    if (c->bits == 27)
        cell_taken(c);
    // What it is to do, and how
    if (c->bits >= 30 && c->bits <= 45)
        c->last = c->last << 1 | outputs[c->data];
    if (c->bits == 46) {
        if (c->last >> 9 == 0x65)
            c->told = c->last, c->is_told = 1;
        c->bits = 0;
    }
}

static uint16_t
cell_crc(uint8_t *data, int len)
{
    uint16_t crc = 0xffff;
    for (int i = 0; i < len; i++) {
        crc ^= data[i] << 8;
        for (int k = 0; k < 8; k++)
            crc = crc << 1 ^ (crc & 0x8000 ? 0x1021 : 0);
    }
    return crc;
}

static void
cell_transfer(struct cell *c, uint8_t len, uint8_t *data)
{
    uint8_t said[40] = {};
    if (!powered || shakes.is_off || len > sizeof(said)) {
        memset(data, 0xff, len);
        return;
    }
    cell_take(c);
    uint8_t what = data[0], at = what >> 2 & 3, count = (what & 3) + 1;
    if (c->kind == ADS1220) {
        if (what == 0x06)
            memset(c->registers, 0, sizeof(c->registers)), c->runs = 0;
        else if (what == 0x08)
            c->runs = 1;
        for (int i = 0; i < count && at + i < 4 && i + 1 < len; i++) {
            if (what >> 4 == 2)
                said[i + 1] = c->registers[at + i];
            if (what >> 4 == 4)
                c->registers[at + i] = data[i + 1];
        }
        if (!what && c->runs && c->is_ready) {
            said[0] = c->value >> 16, said[1] = c->value >> 8, said[2] = c->value;
            cell_taken(c);
        }
        memcpy(data, said, len);
        return;
    }
    // Three bytes for each word. The first is about what it was told before
    uint16_t is = what << 8 | data[1], reg = c->last >> 7 & 15, says = c->last;
    if (!c->last)
        says = c->registers[1];
    else if (c->last == 0x11)
        says = 0xff20 | c->inputs;
    else if (c->last >> 13 == 5)
        says = c->registers[reg];
    said[0] = says >> 8, said[1] = says;
    if (!c->last && c->is_ready && c->registers[3]) {
        for (int i = 0; i < c->inputs; i++)
            if (c->registers[3] >> (8 + i) & 1)
                for (int k = 0; k < 3; k++)
                    said[3 + 3 * i + k] = c->value >> (16 - 8 * k);
        cell_taken(c);
    }
    int end = 3 * (1 + c->inputs);
    if (len >= end + 2) {
        uint16_t crc = cell_crc(said, end);
        said[end] = crc >> 8, said[end + 1] = crc;
    }
    if (is == 0x11) {
        memset(c->registers, 0, sizeof(c->registers));
        c->registers[0] = (0x20 | c->inputs) << 8;
        c->registers[1] = 0x0500;
        c->registers[2] = 0x0510;
    } else if (is >> 13 == 3) {
        c->registers[is >> 7 & 15] = data[3] << 8 | data[4];
        if ((is >> 7 & 15) == 2)
            // That it has begun anew is known then
            c->registers[1] = 0x0100;
    }
    c->last = is;
    memcpy(data, said, len);
}

static void
coil_take(void)
{
    // Asleep, or told to count for no time at all
    if (coil.registers[0x1a] & 1 << 13 || !coil.registers[0x08])
        return;
    // Its own clock of 12 MHz is a little fast
    cells[0].period = coil.registers[0x08] * 16 / 12.05e6 * CONFIG_CLOCK_FREQ;
    if (now < cells[0].ready_at + cells[0].period)
        return;
    while (now >= cells[0].ready_at + cells[0].period)
        cells[0].ready_at += cells[0].period;
    double part = until > cells[0].from ? ((double)cells[0].ready_at - cells[0].from) / (until - cells[0].from) : 0;
    cells[0].seed = cells[0].seed * 1103515245 + 12345;
    double noise = ((int)(cells[0].seed >> 16 & 127) - 64) / 8.0;
    coil.value = cells[0].reads[0] + part * (cells[0].reads[1] - cells[0].reads[0]) + noise;
    coil.is_new = 1;
}

static uint16_t
coil_get(uint8_t at)
{
    coil_take();
    switch (at) {
    case 0x00:
        return coil.value >> 16 & 0x0fff;
    case 0x01:
        coil.is_new = 0;
        return coil.value;
    case 0x18:
        return coil.is_new << 3;
    case 0x7e:
        return 0x5449;
    case 0x7f:
        return 0x3055;
    case 0x1e:
        // Unless it is told how hard to drive its coil, it finds that out itself
        if (!(coil.registers[0x1a] & 1 << 12))
            return coil.registers[at] | 17 << 6;
    }
    return coil.registers[at & 0x7f];
}

static uint8_t
cell_read(struct cell *c)
{
    if (shakes.is_off)
        return 1;
    if (c->kind > CS1237) {
        cell_take(c);
        return !(c->is_ready && (c->kind == ADS131 ? c->registers[3] : c->runs));
    }
    uint8_t is_high = outputs[c->clock];
    if (is_high && (c->kind == HX717 || now - c->high_since > CONFIG_CLOCK_FREQ / 1000000 * 60))
        return 1;
    if (!is_high)
        cell_take(c);
    return c->is_ready || is_high ? c->bits && c->last_out : 1;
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

/****************************************************************
 * How far a motor has turned
 ****************************************************************/

enum { A1333, AS5047D, TLE5012B, MT6816, MT6826S };

static struct angle {
    uint8_t is_there, kind, pin, driver, asked[2];
    uint16_t registers[0x200];
} angle;

// Of 65536. The magnet is not quite in the middle, and does not begin where the motor does
static uint16_t
angle_is(void)
{
    double part = drivers[angle.driver].turned / (200. * 256.);
    return (uint32_t)((part + 0.3 + 0.01 * 4 * part * (1 - part)) * 65536.) & 0xffff;
}

static uint8_t
angle_crc(uint8_t crc, uint8_t is, uint8_t *data, int len)
{
    while (len--) {
        crc ^= *data++;
        for (int i = 0; i < 8; i++)
            crc = crc & 0x80 ? crc << 1 ^ is : crc << 1;
    }
    return crc;
}

static void
angle_transfer(uint8_t len, uint8_t *data)
{
    uint16_t is = angle_is(), *all = angle.registers;
    uint8_t told[8] = { };
    memcpy(told, data, len < 8 ? len : 8);
    memset(data, 0, len);
    if (!powered)
        return;
    if (angle.kind == A1333 && len == 2) {
        // Of what it was asked before
        if (angle.asked[0] == 0x32) {
            data[0] = is >> 9;
            data[1] = is >> 1;
        }
    } else if (angle.kind == AS5047D && len == 2) {
        if (angle.asked[0] == 0x7f && angle.asked[1] == 0xfe) {
            data[0] = is >> 10;
            data[1] = is >> 2;
            data[0] |= __builtin_parity(data[0] ^ data[1]) << 7;
        }
    } else if (angle.kind == MT6816 && told[0] == 0x83 && len == 3) {
        data[1] = is >> 8;
        data[2] = is & 0xfc;
        data[2] |= __builtin_parity(data[1] ^ data[2]);
    } else if (angle.kind == MT6826S && len >= 3) {
        uint16_t at = (told[0] & 15) << 8 | told[1];
        all[3] = is >> 8;
        all[4] = is & 0xfe;
        all[5] = 0;
        all[6] = angle_crc(0, 0x07, (uint8_t[]){ all[3], all[4], all[5] }, 3);
        if (told[0] >> 4 == 3)
            for (int i = 2; i < len; i++)
                data[i] = all[(at + i - 2) & 0x1ff];
        else if (told[0] >> 4 == 6) {
            all[at & 0x1ff] = told[2];
            // It finds out itself how its magnet sits, and is content
            if (at == 0x155 && told[2] == 0x5e)
                all[0x113] = 3 << 6;
        }
    } else if (angle.kind == TLE5012B && len == 6) {
        uint8_t at = (told[0] & 3) << 4 | told[1] >> 4;
        if (told[0] & 0x80) {
            uint16_t says = at == 2 ? 0x8000 | is >> 1 : at == 5 ? 0x1000 | (uint16_t)-60 & 0x1ff : all[at];
            data[2] = says >> 8;
            data[3] = says;
        } else {
            all[at] = told[2] << 8 | told[3];
            data[2] = told[2];
            data[3] = told[3];
        }
        uint8_t crc[] = { told[0], told[1], data[2], data[3] };
        data[4] = 0xf0;
        data[5] = ~angle_crc(0xff, 0x1d, crc, 4);
    } else if (angle.kind == TLE5012B && len == 10 && told[0] == 0x84 && told[1] == 0x23) {
        // As it was when it was last let go of: how far, how fast, and how often it has measured.
        static uint8_t times;
        data[2] = 0x80 | is >> 9;
        data[3] = is >> 1;
        data[4] = data[5] = 0;
        data[6] = (++times & 0x3f) << 1;
        data[7] = 0;
        data[8] = 0xf0;
        uint8_t crc[] = { told[0], told[1], data[2], data[3], data[4], data[5], data[6], data[7] };
        data[9] = ~angle_crc(0xff, 0x1d, crc, 8);
    }
    angle.asked[0] = told[0];
    angle.asked[1] = told[1];
}

struct spi_config spi_setup(uint32_t bus, uint8_t mode, uint32_t rate) {
    return (struct spi_config){ };
}
void spi_prepare(struct spi_config config) { }
void spi_transfer(struct spi_config config, uint8_t receive_data, uint8_t len
                  , uint8_t *data) {
    if (shakes.is_there && shakes.pin != NONE && !outputs[shakes.pin] && len)
        return shakes_transfer(receive_data, len, data);
    if (angle.is_there && !outputs[angle.pin] && len) {
        uint8_t room[16];
        memcpy(room, data, len < 16 ? len : 16);
        angle_transfer(len, room);
        if (receive_data)
            memcpy(data, room, len);
        return;
    }
    for (int i = 0; i < cell_count; i++)
        if (cells[i].kind > CS1237 && !outputs[cells[i].clock] && len) {
            uint8_t room[40];
            memcpy(room, data, len < 40 ? len : 40);
            cell_transfer(&cells[i], len, room);
            if (receive_data)
                memcpy(data, room, len);
            return;
        }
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

#if HAS_PHASE
// Phase stepping: a timer that is due again and again, and five bytes that it has sent to a driver
#include "phase_shim.h"
SPI_TypeDef shim_spi3;
TIM_TypeDef shim_tim8;
DMA_Stream_TypeDef shim_stream5;
DMA_TypeDef shim_dma1;
RCC_TypeDef shim_rcc;
static uint64_t phase_due;
uint32_t _stack_start, _stack_end;
struct spidev_s;
void *spidev_get_spi(struct spidev_s *spi) { return &shim_spi3; }

static uint8_t
phase_runs(void)
{
    uint8_t runs = shim_tim8.CR1 & TIM_CR1_CEN && shim_tim8.DIER & TIM_DIER_UIE;
    if (!runs)
        phase_due = 0;
    else if (!phase_due)
        phase_due = now + shim_tim8.ARR + 1;
    return runs;
}

static void
phase_goes_on(void)
{
    while (phase_runs() && now >= phase_due) {
        phase_due += shim_tim8.ARR + 1;
        TIM8_UP_TIM13_IRQHandler();
        if (!(shim_stream5.CR & DMA_SxCR_EN))
            continue;
        // Addresses are longer here
        uintptr_t near = (uintptr_t)events, at = (near & ~0xffffffffull) | shim_stream5.M0AR;
        if (at > near && at - near > 1ull << 31)
            at -= 1ull << 32;
        else if (near > at && near - at > 1ull << 31)
            at += 1ull << 32;
        spi_transfer((struct spi_config){ }, 0, shim_stream5.NDTR, (uint8_t *)at);
        shim_dma1.HISR = DMA_HISR_TCIF5;
        DMA1_Stream5_IRQHandler();
        shim_dma1.HISR = 0;
    }
}
#else
static uint64_t phase_due;
static uint8_t phase_runs(void) { return 0; }
static void phase_goes_on(void) { }
#endif

// Every look at the clock takes a moment, or whoever waits for it waits for ever.
uint32_t timer_read_time(void) { return now += 8; }
void timer_kick(void) { next_wake = now; }
void timer_init(void) { timer_kick(); }
DECL_INIT(timer_init);
void irq_disable(void) { }
void irq_enable(void) { }
irqstatus_t irq_save(void) { return 0; }
void irq_restore(irqstatus_t flag) { }

static void exchange(void);

void
irq_poll(void)
{
    now += 4;
    // Klipper of 2024 asks an LIS2DW without a rest as long as that has nothing to say
    if (now > until + CONFIG_CLOCK_FREQ / 1000 && until)
        exchange();
    phase_goes_on();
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
                : d->is_clocked ? (d->registers[0xb] == 0x1ec ? d->registers[0x10] >> 8 : 0)
                : d->registers[0x10] >> 8 & 0x1f;
            put(&gives, 1);
        }
        for (int i = 0; i < 8; i++)
            put(&drivers[i].round, 2);
        put(&behind.says_len, 1);
        put(behind.says, behind.says_len);
        behind.says_len = 0;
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
    for (int i = 0; i < 4; i++) {
        get(cells[i].reads, sizeof(cells[i].reads));
        cells[i].from = from;
    }
    get(&cells[0].second, sizeof(cells[0].second));
    uint8_t heard, bytes[NONE];
    get(&heard, 1);
    get(bytes, heard == NONE ? 0 : heard);
    if (heard != NONE && behind.waits) {
        behind.heard_len = heard;
        memcpy(behind.heard, bytes, heard);
    }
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
    if (phase_runs() && (int64_t)(phase_due - now) < left)
        left = phase_due - now;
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
    uint8_t nothing[13 + 16 + 1] = { 0xff };
    if (write(STDOUT_FILENO, nothing, sizeof(nothing)) == sizeof(nothing))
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
        if (sscanf(argv[i], "steps=%d,%d", &p[0], &p[1]) == 2) {
            // Of the driver before this
            d--;
            d->has_steps = 1;
            d->step = p[0];
            d->dir = p[1];
        } else if (sscanf(argv[i], "angle=%d,%d", &p[0], &p[1]) == 2) {
            angle.is_there = 1;
            angle.kind = p[0];
            angle.pin = p[1];
            angle.driver = driver_count - 1;
            angle.registers[0x00e] = 7 << 4;
            outputs[p[1]] = 1;
        } else if (sscanf(argv[i], "adc=%d", &p[0]) == 1)
            analog_pins[analog_count++] = p[0];
        else if (sscanf(argv[i], "cell=%d,%d,%d,%d,%d", &p[0], &p[1], &p[2], &p[3], &p[4]) == 5) {
            struct cell *c = &cells[cell_count++];
            c->kind = p[0];
            c->data = p[1];
            c->clock = p[2];
            c->seed = i;
            // Its own pace is not quite what it is said to be
            c->period = CONFIG_CLOCK_FREQ / (p[3] * 1.013);
            c->inputs = p[4];
            c->registers[0] = (0x20 | p[4]) << 8;
            c->registers[1] = 0x0500;
            if (c->kind > CS1237)
                outputs[c->clock] = 1;
        } else if (sscanf(argv[i], "coil=%d,%d", &p[0], &p[1]) >= 1) {
            coil.is_there = 1;
            coil.address = p[0];
            coil.ready = p[1];
            coil.registers[0x1a] = 1 << 13;
        } else if (sscanf(argv[i], "heat=%d,%d", &p[0], &p[1]) == 2) {
            chips[analog_count] = p[0] + 1;
            analog_pins[analog_count++] = p[1];
            outputs[p[1]] = 1;
        } else if (sscanf(argv[i], "warm=%d,%d", &p[0], &p[1]) == 2) {
            warm_is_htu[analog_count] = p[0];
            warm[analog_count] = p[1];
            analog_pins[analog_count++] = NONE;
        } else if (sscanf(argv[i], "volts=%d,%d", &p[0], &p[1]) == 2) {
            volts[analog_count] = p[0];
            volts_at[analog_count] = p[1];
            analog_pins[analog_count++] = NONE;
        } else if (sscanf(argv[i], "notes=%d", &p[0]) == 1) {
            notes_at[notes_count++] = p[0];
        } else if (!strncmp(argv[i], "front=", 6)) {
            int q[5], len = 0;
            sscanf(argv[i], "front=%d,%d,%d,%d,%d,%n", &q[0], &q[1], &q[2], &q[3], &q[4], &len);
            front.cs = q[0];
            front.dc = q[1];
            front.reset = front_reset = q[2];
            front.scl = q[3];
            front.sda = q[4];
            front.clock = front.data = front.is_there = has_front = 1;
            int file = open(argv[i] + len, O_RDWR);
            shows = mmap(NULL, sizeof(*shows), PROT_READ | PROT_WRITE, MAP_SHARED, file, 0);
            if (file < 0 || shows == MAP_FAILED)
                exit(1);
        } else if (!strncmp(argv[i], "log=", 4)) {
            notes_to = fopen(argv[i] + 4, "w");
        } else if (sscanf(argv[i], "shakes=%d,%d,%d", &p[0], &p[1], &p[2]) == 3) {
            shakes.is_there = 1;
            shakes.kind = p[0];
            shakes.pin = p[1];
            shakes.address = p[2];
            if (p[1] != NONE)
                outputs[p[1]] = 1;
        } else if (sscanf(argv[i], "spi=%d,%d,%d,%d,%d", &p[0], &p[1], &p[2]
                        , &p[3], &p[4]) >= 4
                   || sscanf(argv[i], "short=%d,%d,%d,%d", &p[0], &p[1]
                             , &p[2], &p[3]) == 4
                   || sscanf(argv[i], "clocked=%d,%d,%d,%d", &p[0], &p[1]
                             , &p[2], &p[3]) == 4) {
            *d = (struct driver){ .is_spi = 1, .is_short = *argv[i] == 's' && argv[i][1] == 'h'
                                  , .is_clocked = *argv[i] == 'c', .pin = p[0], .clock = p[1]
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
