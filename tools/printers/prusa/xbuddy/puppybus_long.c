// Requests on the "puppy" bus that are longer than a message of Klipper
//
// Copyright (C) 2026  D1plo1d
//
// This file may be distributed under the terms of the GNU GPLv3 license.

// The reader for the tags of spools is only listened to if it is told all of 135 bytes, and answers with 131. They come in
// parts here, go out as one, and what comes back is passed on in parts. Motors go on meanwhile, as nothing waits here.
//
// It goes on top of what puppybus.h has. `add.sh` puts it there.

#include <string.h> // memcpy
#include "basecmd.h" // oid_alloc
#include "board/gpio.h" // struct gpio_out
#include "board/irq.h" // irq_disable
#include "board/misc.h" // timer_read_time
#include "board/puppybus.h" // puppybus_xfer_start
#include "command.h" // DECL_COMMAND
#include "sched.h" // DECL_TASK

#define LONGEST PUPPYBUS_XFER_MAX
// How much of an answer goes into one message
#define PART 48
// How often it is looked whether anything has come, in microseconds
#define LOOKS 500
// How long one of its messages takes to where it goes, on the slowest wire
#define PASSES 3000

DECL_CONSTANT("PUPPYBUS_LONG_MAX", LONGEST);

static struct {
    struct timer timer;
    uint8_t says[LONGEST];
    // It waits for something; how much has come so far, and whether the request is out
    uint8_t waits, count, is_out;
    // How much of it has been passed on, and when the last of that was
    uint8_t at;
    uint32_t passed;
    // Since when nothing more has come, and how long that may last before the first and after
    uint32_t since, patient, gap;
} line;
static struct task_wake line_wake;

static uint_fast8_t
line_event(struct timer *timer)
{
    if (!line.waits)
        return SF_DONE;
    sched_wake_task(&line_wake);
    timer->waketime += timer_from_us(LOOKS);
    return SF_RESCHEDULE;
}

void
command_puppybus_part(uint32_t *args)
{
    uint32_t offset = args[0], len = args[1];
    uint8_t *write = command_decode_ptr(args[2]);
    if (line.waits || offset + len > LONGEST)
        shutdown("puppybus part does not fit");
    memcpy(&line.says[offset], write, len);
}
DECL_COMMAND(command_puppybus_part, "puppybus_part offset=%c write=%*s");

void
command_puppybus_long(uint32_t *args)
{
    uint32_t len = args[0];
    if (line.waits || !len || len > LONGEST)
        shutdown("puppybus part does not fit");
    line.patient = timer_from_us(args[1]);
    line.gap = timer_from_us(args[2]);
    line.count = line.is_out = line.at = 0;
    line.since = timer_read_time();
    // If it cannot be sent, nothing comes back, and that is said in the end
    puppybus_xfer_start(line.says, len, NULL);
    line.waits = 1;
    sched_del_timer(&line.timer);
    line.timer.func = line_event;
    line.timer.waketime = line.since + timer_from_us(LOOKS);
    sched_add_timer(&line.timer);
}
DECL_COMMAND(command_puppybus_long, "puppybus_long len=%c read_timeout=%u gap=%u");

void
puppybus_long_task(void)
{
    if (!sched_check_wake(&line_wake) || !line.waits)
        return;
    const uint8_t *all;
    uint32_t end, now = timer_read_time();
    if (!line.is_out && puppybus_xfer_sent(&end)) {
        line.is_out = 1;
        line.since = end;
    }
    uint8_t count = puppybus_xfer_read(&all);
    if (count != line.count) {
        line.count = count;
        line.since = now;
        return;
    }
    if (now - line.since < (count ? line.gap : line.patient))
        return;
    // One after the other: what does not fit into what is to be sent is lost
    if (line.at && now - line.passed < timer_from_us(PASSES))
        return;
    uint32_t left = count - line.at;
    sendf("puppybus_long_response offset=%c count=%c read=%*s"
          , line.at, count, left > PART ? PART : left, &all[line.at]);
    line.passed = now;
    if (left > PART) {
        line.at += PART;
        return;
    }
    puppybus_xfer_end();
    line.waits = 0;
}
DECL_TASK(puppybus_long_task);

void
puppybus_long_shutdown(void)
{
    line.waits = 0;
}
DECL_SHUTDOWN(puppybus_long_shutdown);
