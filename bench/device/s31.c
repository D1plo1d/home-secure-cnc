// SPDX-License-Identifier: AGPL-3.0-or-later
//
// What a program costs on an ESP32-S31 that runs it from external RAM: a plugin for QEMU
// (https://www.qemu.org/docs/master/devel/tcg-plugins.html), which counts instructions only.
//
// The chip has 32 kB of cache for each core's instructions, and 64 kB for the data of both, in
// lines of 64 bytes, two for each place (ESP32-S31 datasheet, 4.1.2). Code and constants are in
// external RAM, all else in memory inside, whose lines are had sooner. The program says with
// `slti x0, x0, N` where a piece of work begins (N odd) and ends (N + 1). Each N is counted by
// itself.
//
// Arguments: end=ADDRESS (where code and constants end), miss=CYCLES (what a line from external
// RAM takes), near=CYCLES (one from inside), and other=0|1|2: the other core does nothing; has emptied the data cache before each
// piece of work; or all the time, and this core's cache for instructions is empty too each time.
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <qemu-plugin.h>

QEMU_PLUGIN_EXPORT int qemu_plugin_version = QEMU_PLUGIN_VERSION;

typedef struct { uint64_t tag[1024][2]; uint8_t old[1024]; unsigned sets; } Cache;
static Cache code = {.sets = 32768 / 64 / 2}, data = {.sets = 65536 / 64 / 2};
static uint64_t end = ~0ull, miss = 100, near = 12, other;
static uint64_t cycles, instructions, imisses, dmisses;
typedef struct { uint64_t pieces, cycles, i, im, dm, worst, wi, wim, wdm; } Tally;
static Tally tallies[4];
static unsigned inside;

static void empty(Cache *c) { memset(c->tag, 0xff, sizeof c->tag); }

static int hit(Cache *c, uint64_t address) {
    uint64_t line = address / 64;
    unsigned set = line % c->sets;
    for (int way = 0; way < 2; way++)
        if (c->tag[set][way] == line) { c->old[set] = !way; return 1; }
    int way = c->old[set];
    c->tag[set][way] = line;
    c->old[set] = !way;
    return 0;
}

static void on_instruction(unsigned cpu, void *p) {
    uint64_t address = (uintptr_t)p & 0xffffffffu, extra = (uintptr_t)p >> 32;
    instructions++;
    cycles += 1 + extra;
    if (!hit(&code, address)) { imisses++; cycles += miss; }
}

static void on_memory(unsigned cpu, qemu_plugin_meminfo_t info, uint64_t address, void *p) {
    address &= 0xffffffffu;
    if (address < 0x80000000u) return;
    int far = address < end;
    if (hit(&data, address) && !(far && other == 2)) return;
    if (far) dmisses++;
    cycles += far ? miss : near;
}

static void on_mark(unsigned cpu, void *p) {
    unsigned mark = (uintptr_t)p;
    if (mark % 2) {
        if (other >= 1) empty(&data);
        if (other == 2) empty(&code);
        inside = mark;
        cycles = instructions = imisses = dmisses = 0;
    } else if (inside == mark - 1) {
        Tally *t = &tallies[inside / 2 % 4];
        inside = 0;
        t->pieces++;
        t->cycles += cycles; t->i += instructions; t->im += imisses; t->dm += dmisses;
        if (cycles > t->worst) {
            t->worst = cycles; t->wi = instructions; t->wim = imisses; t->wdm = dmisses;
        }
    }
}

// What an instruction takes beyond its first cycle, on the safe side: the manufacturer gives
// no table. Its CoreMark (6.86 for each MHz of two cores) says that others take one.
static uint64_t extra(uint32_t i, size_t size) {
    if (size == 2) {
        unsigned top = i >> 13, low = i & 3;
        if (low == 1 && top >= 5) return 2;            // c.j, c.beqz, c.bnez
        if ((low == 0 || low == 2) && top >= 2 && top <= 3) return 1; // loads
        if (low == 2 && top == 4) return 2;            // c.jr, c.jalr, and some that are not
        return 0;
    }
    unsigned op = i & 0x7f, f7 = i >> 25, f3 = i >> 12 & 7;
    if (op == 0x03 || op == 0x07) return 1;            // loads
    if (op == 0x63 || op == 0x6f || op == 0x67) return 2;
    if (op == 0x33 && f7 == 1) return f3 >= 4 ? 34 : 2; // div, mul
    if (op == 0x53) return f7 == 0x0c || f7 == 0x2c ? 30 : 3; // fdiv, fsqrt, others
    if (op == 0x43 || op == 0x47 || op == 0x4b || op == 0x4f) return 4;
    return 0;
}

static void on_block(qemu_plugin_id_t id, struct qemu_plugin_tb *tb) {
    size_t count = qemu_plugin_tb_n_insns(tb);
    for (size_t k = 0; k < count; k++) {
        struct qemu_plugin_insn *insn = qemu_plugin_tb_get_insn(tb, k);
        size_t size = qemu_plugin_insn_size(insn);
        uint32_t bits = 0;
        memcpy(&bits, qemu_plugin_insn_data(insn), size);
        uint64_t what = qemu_plugin_insn_vaddr(insn) | extra(bits, size) << 32;
        qemu_plugin_register_vcpu_insn_exec_cb(insn, on_instruction, QEMU_PLUGIN_CB_NO_REGS,
                                               (void *)(uintptr_t)what);
        qemu_plugin_register_vcpu_mem_cb(insn, on_memory, QEMU_PLUGIN_CB_NO_REGS,
                                         // Asked for reads, QEMU 8.2 leaves out some of them.
                                         QEMU_PLUGIN_MEM_RW, NULL);
        if ((bits & 0xfffff) == 0x02013 && bits >> 20 && bits >> 20 <= 8)
            qemu_plugin_register_vcpu_insn_exec_cb(insn, on_mark, QEMU_PLUGIN_CB_NO_REGS,
                                                   (void *)(uintptr_t)(bits >> 20));
    }
}

static void at_end(qemu_plugin_id_t id, void *p) {
    char line[400];
    for (int k = 0; k < 4; k++) {
        Tally *t = &tallies[k];
        if (!t->pieces) continue;
        snprintf(line, sizeof line,
                 "S31,%d,times %" PRIu64 ",mean %" PRIu64 " cycles (%" PRIu64 " instructions; "
                 "lines %" PRIu64 " + %" PRIu64 "),worst %" PRIu64 " (%" PRIu64 "; %" PRIu64
                 " + %" PRIu64 ")\n",
                 2 * k + 1, t->pieces, t->cycles / t->pieces, t->i / t->pieces, t->im / t->pieces,
                 t->dm / t->pieces, t->worst, t->wi, t->wim, t->wdm);
        qemu_plugin_outs(line);
    }
}

QEMU_PLUGIN_EXPORT int qemu_plugin_install(qemu_plugin_id_t id, const qemu_info_t *info, int argc,
                                           char **argv) {
    for (int i = 0; i < argc; i++) {
        if (!strncmp(argv[i], "end=", 4)) end = strtoull(argv[i] + 4, 0, 0);
        if (!strncmp(argv[i], "miss=", 5)) miss = strtoull(argv[i] + 5, 0, 0);
        if (!strncmp(argv[i], "near=", 5)) near = strtoull(argv[i] + 5, 0, 0);
        if (!strncmp(argv[i], "other=", 6)) other = strtoull(argv[i] + 6, 0, 0);
    }
    empty(&code);
    empty(&data);
    qemu_plugin_register_vcpu_tb_trans_cb(id, on_block);
    qemu_plugin_register_atexit_cb(id, at_end, NULL);
    return 0;
}
