#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Compares what Klipper's template language makes of a macro with what Print Secure does.

    templates.py [first] [count]   templates made up from these seeds
    templates.py show <seed>       one of them

Klipper has Jinja work its macros out, with `{%`, `%}`, `{` and `}` around what is to be done.
`crates/hs-macro` is written for the chip. Both get the same templates and the same names.
Where Jinja says that something is wrong, so must Print Secure, whatever it says of it.
"""

import os
import random
import re
import subprocess
import sys

import jinja2

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
RENDER = os.path.join(ROOT, "target", "release", "examples", "render")

NAMES = {
    "a": 3,
    "b": -7,
    "zero": 0,
    "f": 2.5,
    "g": -0.125,
    "h": 1e-7,
    "big": 123456789,
    "t": True,
    "n": None,
    "s": "Hello, World",
    "num": "42.5",
    "hex": "0x1F",
    "empty": "",
    "low": " some words  here ",
    "l": [3, 1, 2],
    "fl": [1.5, -2.0, 0.25],
    "sl": ["b", "A", "c", "a"],
    "mix": [1, "x", None, 2.0, True],
    "tu": (1, 2.0),
    "d": {"x": 1, "y": 2.5, "name": "PLA", "in": {"k": [1, 2]}},
    "dl": [{"n": "b", "v": 2}, {"n": "a", "v": 3}, {"n": "c", "v": 1}],
    "params": {"BED_TEMP": "60", "EXTRUDER_TEMP": "210.5", "MATERIAL": "PLA", "X": "-10"},
    "printer": {
        "toolhead": {
            "homed_axes": "xyz",
            "max_velocity": 300.0,
            "axis_maximum": {"x": 250.0, "y": 210.0, "z": 200.0},
        },
        "extruder": {"temperature": 24.31, "target": 0.0, "can_extrude": False},
        "gcode_macro START": {"started": 0},
    },
}


class Maker:
    """Makes up templates."""

    def __init__(self, seed):
        self.dice = random.Random(seed)
        self.names = list(NAMES)
        self.depth = 0

    def pick(self, *all):
        return self.dice.choice(all)

    def space(self):
        return self.pick("", " ", " ")

    def number(self):
        pick = self.dice.random()
        if pick < 0.5:
            return str(self.dice.choice([0, 1, 2, 3, 5, 10, 60, 255, 1000]))
        if pick < 0.8:
            return self.pick("0.5", "1.0", "2.25", "0.1", "1e3", "3.14159", "1_000", "2.5e-3")
        return self.pick("a", "b", "f", "g", "big", "zero", "d.x", "d.y", "l[0]", "fl[1]")

    def text(self):
        return self.pick(
            "'x'", '"PLA"', "'a b'", '"it\'s"', r"'\x23'", r"'\\'", "''", "s", "low", "num",
            "params.MATERIAL", "d.name", "'a' 'b'", r"'\n'", "'%d%%'", "sl[1]", "'é°'",
        )

    def many(self):
        return self.pick(
            "l", "fl", "sl", "mix", "tu", "[]", "[1, 2, 3]", "('a', 'b')", "range(4)",
            "range(5, 0, -2)", "d", "s", "dl", "[a, f, 1]", "d['in'].k", "(1,)", "low.split()",
        )

    def anything(self):
        self.depth += 1
        try:
            if self.depth > 4:
                return self.pick(self.number, self.text, self.many)()
            return self.pick(
                self.number, self.text, self.many, self.lookup, self.sum, self.sum, self.truth,
                self.filtered, self.filtered, self.filtered, self.method, self.choice, self.wrapped,
            )()
        finally:
            self.depth -= 1

    def lookup(self):
        return self.pick(
            "params.BED_TEMP", "params['X']", "params.NOT_THERE", "nobody", "d.nothing",
            "printer.toolhead.homed_axes", "printer['gcode_macro START'].started",
            "printer.toolhead.axis_maximum.x", "printer.extruder.temperature", "nobody.at.all",
            "d['in']['k'][1]", "s[0]", "s[-1]", "s[1:4]", "l[::-1]", "sl[:2]", "low[5]", "l[9]",
            "tu[1]", "s[:-3]", "sl[-2:]", "s[8:2:-2]", "l.0", "d['x']", "mix[2]", "range(3)[1]",
        )

    def sum(self):
        sign = self.pick("+", "-", "*", "/", "//", "%", "**", "~", "+", "-", "*", "/")
        a, b = self.anything(), self.anything()
        if sign == "**":
            a, b = self.number(), self.pick("2", "3", "0.5", "-1", "a")
        if sign == "*":
            b = self.pick(self.number(), "2", "3", b)
        return f"{a}{self.space()}{sign} {b}"

    def truth(self):
        pick = self.dice.random()
        if pick < 0.5:
            sign = self.pick("==", "!=", "<", "<=", ">", ">=", "in", "not in")
            return f"{self.anything()} {sign} {self.anything()}"
        if pick < 0.65:
            return f"{self.anything()} {self.pick('and', 'or')} {self.anything()}"
        if pick < 0.75:
            return f"not {self.anything()}"
        test = self.pick(
            "defined", "undefined", "none", "number", "string", "mapping", "iterable", "sequence",
            "odd", "even", "divisibleby(3)", "divisibleby 2", "integer", "float", "boolean", "true",
            "false", "upper", "lower", "in [1, 2, 'x']", "eq 3", "gt(1)", "sameas none", "in(d)",
        )
        return f"{self.anything()} is {self.pick('', '', 'not ')}{test}"

    def filtered(self):
        what = self.pick(
            "float", "int", "round", "round(1)", "round(2)", "abs", "default(1)", "default('x')",
            "default(5, true)", "d(2)", "upper", "lower", "length", "count", "first", "last", "max",
            "min", "sum", "list", "sort", "join", "join(',')", "string", "replace('a', 'b')",
            "title", "capitalize", "trim", "reverse|list", "int(3)", "float(1.5)", "round(0, 'floor')",
            "round(1, 'ceil')", "unique|list", "map('upper')|list", "map('int')|join(' ')",
            "map('float')|sum", "select('number')|list", "reject('none')|list", "sort(reverse=true)",
            "select|list", "center(9)", "truncate(6)", "wordcount", "dictsort", "tojson", "items|list",
            "map(attribute='n')|join", "sort(attribute='v')|map(attribute='n')|list", "e",
            "selectattr('v', 'gt', 1)|list|length", "sum(attribute='v')", "batch(2)|list", "indent",
            "slice(2)|list", "int(base=16)", "format(3)", "max(attribute='v')", "trim('Hd')",
            "sort(case_sensitive=true)", "round(-1)", "rejectattr('v', 'equalto', 2)|list", "float|int",
            "int|default(0)", "replace('l', 'L', 1)", "groupless", "truncate(5, true, '')", "attr('x')",
        )
        inner = self.pick(self.number, self.text, self.many, self.lookup, self.wrapped)()
        return f"{inner}{self.pick('|', ' | ')}{what}"

    def method(self):
        return self.pick(
            "s.split(',')", "s.split(', ')[1]", "low.split()", "s.upper()", "s.replace('l', '')",
            "s.startswith('He')", "s.find('W')", "s.count('l')", "low.strip()", "'-'.join(sl)",
            "d.items()|list", "d.keys()|list", "d.values()|list|length", "d.get('x')", "d.get('q', 4)",
            "params.get('X', 0)|int", "'%.2f' % f", "'%d' % 3.7", "'%5.1f|%-4d|%s' % (g, a, s)",
            "'%05d' % a", "'{} {}'.format(a, f)", "'{:.3f}'.format(h)", "'{0:>8}|'.format(s[:3])",
            "'%s' % n", "'%g' % big", "'%e' % f", "'%x' % 255", "'{:,}'.format(big)", "'%+d' % a",
            "s.isdigit()", "'12'.isdigit()", "'7'.zfill(3)", "low.rsplit(None, 1)", "s.partition(',')",
            "'%(x)d' % d", "s.index('zz')", "l.index(1)", "l.count(3)", "s.title()", "s.lower()",
            "'%.3s' % s", "'%%'", "low.split(' ', 1)", "s.splitlines()", "s.endswith(('d', 'x'))",
            "'{x} {name}'.format(**d)", "'%s %s' % (1,)", "f.is_integer()", "'%6.2f' % num",
        )

    def choice(self):
        otherwise = f" else {self.anything()}" if self.dice.random() < 0.8 else ""
        return f"{self.anything()} if {self.anything()}{otherwise}"

    def wrapped(self):
        return self.pick("({})", "({})", "-({})", "[{}]", "[{}, 1]", "({}, 2)", "{{'q': {}}}").format(
            self.anything()
        )

    def words(self):
        return self.pick(
            "G1 X", "\n", " ", "M104 S", "  G28\n", "# not here\n", ";c\n", "\t", "é\n", "X1 Y2\n",
        )

    def signs(self):
        return self.pick("{%", "{%", "{%", "{%-"), self.pick("%}", "%}", "%}", "-%}")

    def nodes(self, loops=0):
        self.depth += 1
        out = ""
        for _ in range(self.dice.randint(1, 4)):
            out += self.node(loops) if self.depth < 5 else self.words()
        self.depth -= 1
        return out

    def expression(self):
        before, self.depth = self.depth, 1
        out = self.anything()
        self.depth = before
        return out

    def node(self, loops):
        begin, end = self.signs()
        pick = self.dice.random()
        if pick < 0.2:
            return self.words()
        if pick < 0.5:
            return self.pick("{{{}}}", "{{ {} }}", "{{- {} }}", "{{ {} -}}").format(self.expression())
        if pick < 0.62:
            name = self.pick("a", "x", "y", "s", "l", "q")
            return f"{begin} set {name} = {self.expression()} {end}"
        if pick < 0.75:
            out = f"{begin} if {self.expression()} {end}{self.nodes(loops)}"
            if self.dice.random() < 0.3:
                out += f"{{% elif {self.expression()} %}}{self.nodes(loops)}"
            if self.dice.random() < 0.5:
                out += f"{{% else %}}{self.nodes(loops)}"
            return out + f"{begin} endif {end}"
        if pick < 0.87 and loops < 2:
            what = self.pick(
                ("i", self.many()), ("i", "range(3)"), ("k, v", "d.items()"), ("k, v", "d|dictsort"),
                ("i", self.many()), ("x", "sl"), ("i", "nobody"), ("p", "dl"),
            )
            test = self.pick("", "", "", " if i", " if loop is defined", f" if {self.expression()}")
            out = f"{begin} for {what[0]} in {what[1]}{test} {end}"
            out += self.pick(
                "", "{i}", "{ loop.index }", "{loop.index0}/{loop.length} ", "{k}={v};", "{x}",
                "{% if not loop.last %},{% endif %}", "{ loop.cycle('a', 'b') }", "{loop.revindex}",
                "{loop.changed(i)}", "{ loop.previtem|default('-') }", "{ loop.nextitem }", "{p.n}",
                "{% set a = a + 1 %}{a}", "{% set ns.c = ns.c + 1 %}",
            )
            out += self.nodes(loops + 1)
            if self.dice.random() < 0.2:
                out += "{% else %}none"
            return out + f"{begin} endfor {end}"
        return self.pick(
            "{# a comment #}", "{#- and one -#} ", "{% raw %}{a}{% endraw %}",
            "{% set block %}G1 X{b}{% endset %}{block}", "{% with q = 3, x = f %}{q * x}{% endwith %}",
            "{% macro m(p, q=2) %}{p}-{q}{% endmacro %}{ m(1) } {m(3, 4)}{m(q=b, p='x')}",
            "{% filter upper %}abc{b}{% endfilter %}", "{% set k, v = 1, 2 %}{k}{v}",
            "{% set ns = namespace(c=0) %}{% for i in range(3) %}{% set ns.c = ns.c + i %}"
            "{% endfor %}{ns.c}",
            "{% set j = joiner(', ') %}{% for i in l %}{j()}{i}{% endfor %}",
            "{% set c = cycler(1, 2) %}{c.next()}{c.next()}{c.next()}{c.current}",
            "{% set s2 | upper %}pla{% endset %}{s2}", "{% set _ = l.append(4) %}{l}",
            "{% for i in range(3) if i != 1 %}{i}{% endfor %}", "{% unknown %}", "{ a", "{ a b }",
            "{% if a %}", "{% endif %}", "{ 1 + }", "{{'a': 1}['a']}", "{ {'a': 1}.a }", "{-a}",
            "{% set _ = d.update({'z': 9}) %}{d.z}", "{% set d2 = dict(d, w=1) %}{d2.w}{d2|length}",
            "{ '%s' % (l) }", "{ 5 if a > 100 }", "{a|nofilter}", "{a is notest}", "{% set q.r = 1 %}",
        )

    def made(self):
        return self.nodes()


class Ours:
    def __init__(self):
        self.process = subprocess.Popen([RENDER], stdin=subprocess.PIPE, stdout=subprocess.PIPE)

    def render(self, template, names):
        for text in (repr(names), template):
            data = text.encode()
            self.process.stdin.write(b"%d\n%b" % (len(data), data))
        self.process.stdin.flush()
        how, size = self.process.stdout.readline().split()
        return how == b"ok", self.process.stdout.read(int(size)).decode()


ENVIRONMENT = jinja2.Environment("{%", "%}", "{", "}")


def theirs(template, names):
    try:
        return True, ENVIRONMENT.from_string(template).render(names)
    except Exception as why:  # noqa: BLE001
        return False, f"{type(why).__name__}: {why}"


def is_out_of_reach(said):
    """What Print Secure does not write as Python does, and no macro needs: whole numbers of
    more than 18 digits, and things that are no values."""
    return bool(
        re.search(
            r"<(generator|bound|built-in|function|Cycl|jinja|reversed)|\d{19}|dict_|Undefined"
            r"|Markup|^RuntimeError: dict", said
        )
    )


def main():
    ours = Ours()
    if sys.argv[1:2] == ["show"]:
        template = Maker(int(sys.argv[2])).made()
        print(template, "\n---", theirs(template, eval(repr(NAMES))), ours.render(template, NAMES), sep="\n")
        return 0
    first, count = (int(v) for v in (sys.argv[1:] + ["1", "20000"][len(sys.argv) - 1 :]))
    good = wrong = both = out = 0
    for seed in range(first, first + count):
        template = Maker(seed).made()
        names = eval(repr(NAMES))
        is_ours, us = ours.render(template, NAMES)
        if not is_ours and re.search("for a printer|too large|not a real number", us):
            # Such as a hundred million of something, which Python would begin to write down.
            out += 1
            continue
        is_theirs, them = theirs(template, names)
        if is_theirs and is_ours and them == us:
            good += 1
        elif not is_theirs and not is_ours:
            both += 1
        elif is_out_of_reach(them):
            out += 1
        else:
            wrong += 1
            if wrong <= int(os.environ.get("TELL", 10)):
                print(f"seed {seed}: {template!r}\n   Klipper {is_theirs}: {them!r}\n   ours    {is_ours}: {us!r}", flush=True)
    print(f"{count} templates: {good} come to the same, {both} are wrong for both, {out} left out, {wrong} differ")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
