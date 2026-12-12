# SPDX-License-Identifier: GPL-3.0-or-later
"""Replay isolated legal operations against an installed 32-bit executable.

Build with cargo build -p sim --example parity_legal, set OPENGOC_GAME_EXE,
then run python tools/parity_legal.py target/debug/examples/parity_legal.exe.
Requires Unicorn, like pe_emu.py. No original data is written to disk.
Replay a single failure with --start INDEX --count 1, keeping --stress
and --fbi if used. Detective comparisons cover the model and flag conversion.
Run the ignored investigation_releases_withdrawn_witness_flags test too
to exercise writeback into a World with both detective policies.
"""
import argparse
import os
from pathlib import Path
from random import Random
from struct import pack, pack_into, unpack_from
import subprocess

import pe_emu as pe

# Keep the PE and translated code warm, but start every case with a clean
# register context, scratch stack, game state and PRNG. No lookup stubs.
GAME = 0x20000000
EVENT = GAME + 0x2000
PERP = GAME + 0x2200
DETECTIVE = GAME + 0x2400
PEOPLE = GAME + 0x2600
FRAME = pe.STACK + 0x8000
START_CALLS = (0x4F5EE8, 0x4F5F17)


class Oracle:
    def __init__(self, path):
        _, sections, imports = pe.load_pe(path)
        self.uc = pe.fresh(sections, imports)
        self.uc.mem_write(0x7C0024, pack("<I", GAME))
        self.uc.mem_write(0x7C008C, bytes(1))
        # Sample the decision to start an investigation before it builds a team.
        for pc in START_CALLS:
            self.uc.hook_add(pe.UC_HOOK_CODE, lambda uc, *_: uc.emu_stop(), begin=pc, end=pc)
        self.context = self.uc.context_save()

    def start(self):
        self.data = bytearray(0x5000)

    def put(self, addr, value, size=4):
        offset = addr - GAME
        assert 0 <= offset <= len(self.data) - size
        pack_into({1: "<B", 4: "<I"}[size], self.data, offset, value & ((1 << (size * 8)) - 1))

    def word(self, addr):
        return unpack_from("<I", self.data, addr - GAME)[0]

    def byte(self, addr):
        return self.data[addr - GAME]

    def run(self, seed, pc, this, stop=pe.SENTINEL, fbi_owner=None):
        mu = self.uc
        mu.context_restore(self.context)
        mu.mem_write(GAME, bytes(self.data))
        mu.mem_write(pe.SEED, pack("<I", seed))
        mu.mem_write(FRAME - 0x1000, bytes(0x1000))
        mu.mem_write(FRAME - 0x100, pack("<I", pe.SENTINEL))
        mu.reg_write(pe.UC_X86_REG_ESP, FRAME - 0x100)
        mu.reg_write(pe.REGS["EBP"], FRAME)
        mu.reg_write(pe.REGS["ESI"], DETECTIVE)
        mu.reg_write(pe.UC_X86_REG_ECX, this)
        if fbi_owner is not None:
            mu.mem_write(FRAME - 0x10, pack("<I", EVENT))
            mu.reg_write(pe.REGS["EAX"], PERP)
            mu.reg_write(pe.REGS["EDI"], fbi_owner)
        mu.emu_start(pc, stop, count=50000)
        exit_pc = mu.reg_read(pe.UC_X86_REG_EIP)
        if stop == 0x4F5F29 and exit_pc in START_CALLS:
            result = 1
        elif exit_pc != stop:
            raise RuntimeError("legal routine did not reach its exit")
        else:
            result = 0 if stop == 0x4F5F29 else mu.reg_read(pe.UC_X86_REG_EAX) & 255
        self.data = mu.mem_read(GAME, len(self.data))
        return result, unpack_from("<I", mu.mem_read(pe.SEED, 4))[0]


def detective(m, seed, g, skill, payroll, timer, evidence, investigation, *pairs):
    """The investigation block of 0x7425E0 after movement and before dissolution."""
    m.start()
    m.put(DETECTIVE + 0xC0, EVENT)
    m.put(DETECTIVE + 0x70, skill, 1)
    m.put(DETECTIVE + 0x90, payroll)
    m.put(GAME + 0x1707 + 0x20 * 0x12, investigation, 1)
    m.put(EVENT + 6, 0x12, 1)
    m.put(EVENT + 0xC, 1)
    m.put(EVENT + 0x10, EVENT + 0x80)
    m.put(EVENT + 0x80, PERP)
    m.put(PERP + 0x84, g)
    m.put(EVENT + 0x14, 2)
    count = len(pairs) // 2
    m.put(EVENT + 0x18, count)
    m.put(EVENT + 0x1C, EVENT + 0x100)
    m.put(EVENT + 0x24, evidence)
    m.put(EVENT + 0x28, timer, 1)
    m.put(EVENT + 0x2C, DETECTIVE)
    for k in range(count):
        p = PEOPLE + 0x100 * k
        m.put(EVENT + 0x100 + 8 * k, p)
        m.put(p + 0x18 + g, pairs[2*k], 1)
        m.put(p + 0x1C + g, pairs[2*k + 1], 1)
        m.put(p + 0x64, 0x1E011)
    _, new_seed = m.run(seed, 0x742FE4, 0, 0x74325F)
    slots = [(m.word(EVENT + 0x100 + 8*i) - PEOPLE) // 0x100 for i in range(m.byte(EVENT + 0x18))]
    flags = [m.word(PEOPLE + 0x100*k + 0x64) for k in range(count)]
    return [new_seed, m.byte(EVENT + 0x14), m.byte(EVENT + 0x28), m.word(EVENT + 0x24), *flags, *slots]


def verdict(m, seed, police, g, state, weight, lawyer, assigned, count, *fields):
    """0x484670 with real owner lookup, attorney selection and random draws."""
    m.start()
    case = GAME + 0x3200
    owner = GAME + 0x3300
    gang = GAME + 0x3600
    staff = GAME + 0x4000
    m.uc.mem_write(0x902818, pack("<I", 1))
    m.uc.mem_write(0x902B40, pack("<I", 1))
    m.put(case + 2, police, 1)
    m.put(case + 4, 1)
    m.put(GAME + (0x29C if police else 0x2A0), owner)
    m.put(owner + (0xF8 if police else 0x138), owner + 0x200)
    m.put(owner + 0x200, EVENT)
    m.put(EVENT + 8, 1)
    m.put(EVENT + 0xC, 1)
    m.put(EVENT + 0x10, EVENT + 0x80)
    m.put(EVENT + 0x80, PERP)
    m.put(PERP + 0x84, g | 0x80)
    m.put(EVENT + 0x14, state)
    m.put(EVENT + 0x24, weight)
    m.put(EVENT + 0x40, g, 1)
    m.put(GAME + 0x1FC + 4*g, gang)
    if lawyer <= 255:
        m.put(gang + 0x48C, gang + 0x500)
        m.put(gang + 0x580, lawyer, 1)
    if count:
        m.put(GAME + 0x104, staff + 0x500)
    for i in range(count):
        load, strictness, hostility = fields[3*i:3*i+3]
        p = staff + 0x100*i
        node = staff + 0x500 + 12*i
        m.put(node, p)
        if i+1 < count:
            m.put(node + 4, node + 12)
        m.put(p + 0x74, load)
        m.put(p + 0x70, strictness, 1)
        m.put(p + 0x18 + g, hostility, 1)
        if assigned == i+1:
            m.put(EVENT + 0x34, p)
    jury = fields[3*count:]
    m.put(EVENT + 0x38, len(jury))
    m.put(EVENT + 0x3C, EVENT + 0x100)
    for i, hostility in enumerate(jury):
        p = PEOPLE + 0x100*i
        m.put(EVENT + 0x100 + 8*i, p)
        m.put(p + 0x18 + g, hostility, 1)
    code, new_seed = m.run(seed, 0x484670, case)
    picked = m.word(EVENT + 0x34)
    return [new_seed, code, (picked - staff) // 0x100 + 1 if picked else 0]


def fbi(m, seed, pending, racket, skill, evidence, inc, af, b5):
    """FBI decision blocks. Racket inputs begin after locating the runner."""
    m.start()
    owner = GAME + 0x3800
    m.put(owner + 4, skill, 1)
    m.put(owner + 0x190, inc)
    m.put(DETECTIVE + 0xBC, EVENT)
    m.put(DETECTIVE + 0x70, skill, 1)
    m.put(DETECTIVE + 0x8C, owner)
    m.put(EVENT + 6, 0x2E if racket else 0x25, 1)
    m.put(EVENT + 0x2C, DETECTIVE)
    m.put(EVENT + 0x14, 1 if pending else 2)
    m.put(EVENT + 0x24, evidence)
    m.put(PERP + 0xAF, af, 1)
    m.put(PERP + 0xB5, b5, 1)
    if pending:
        result, new_seed = m.run(seed, 0x4F5EA7 if racket else 0x4F5E39, 0, 0x4F5F29, owner)
    else:
        result, new_seed = m.run(seed, 0x580E69 if racket else 0x580DC4, 0, 0x580EE2, EVENT)
    return [new_seed, result]


def generate(index, stress, fbi_only):
    r = Random(index)
    seed = r.getrandbits(32)
    g = r.randrange(4)
    weight = r.randrange(512)
    if stress:
        weight = r.choice((0xFFFFFFFF, 0x80000000, 0x7FFFFFFF, 0x40000000, r.getrandbits(32)))
    if fbi_only:
        return fbi, [seed, index & 1, (index >> 1) & 1, r.randrange(256), weight,
                     r.getrandbits(32) if stress else r.randrange(256), r.randrange(256), r.randrange(256)]
    if index % 2:
        payroll = r.choice([0, 0, 0, r.randrange(16)])
        count = r.randrange(7)
        return detective, [seed, g, r.randrange(256), payroll, r.randrange(5), weight, r.randrange(12),
                           *[r.randrange(256) for _ in range(count*2)]]
    count = r.randrange(5)
    assigned = r.choice([0, r.randrange(count+1)])
    staff = []
    for _ in range(count):
        staff.extend([r.choice([0, 1, 9998, 9999, r.randrange(64)]), r.randrange(256), r.randrange(256)])
    jury = [r.randrange(256) for _ in range(r.choice([0, 1, 12, 12, r.randrange(13)]))]
    return verdict, [seed, r.randrange(2), g, r.choice([3, 5, 7, 7]), weight, r.choice([256, r.randrange(256)]),
                     assigned, count, *staff, *jury]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", type=Path)
    parser.add_argument("--start", type=int, default=0)
    parser.add_argument("--count", type=int, default=10000)
    parser.add_argument("--stress", action="store_true", help="use synthetic full-width evidence words")
    parser.add_argument("--fbi", action="store_true", help="compare FBI start and solve decisions instead")
    args = parser.parse_args()
    if args.start < 0 or args.count <= 0:
        parser.error("require nonnegative start and positive count")
    m = Oracle(os.environ["OPENGOC_GAME_EXE"])
    totals = {}
    for first in range(args.start, args.start + args.count, 128):
        cases = []
        for i in range(first, min(first + 128, args.start + args.count)):
            fn, values = generate(i, args.stress, args.fbi)
            line = " ".join(map(str, [fn.__name__, *values]))
            cases.append((i, fn.__name__, line, fn(m, *values)))
        proc = subprocess.run([args.port.resolve()], text=True, capture_output=True,
                              input="".join(line + "\n" for _, _, line, _ in cases))
        output = proc.stdout.splitlines()
        for (i, name, line, reference), result in zip(cases, output):
            actual = list(map(int, result.split()))
            if reference != actual:
                raise SystemExit(f"case {i}: {line}\noriginal {reference}\nport {actual}")
            totals[name] = totals.get(name, 0) + 1
        if proc.returncode or len(output) != len(cases):
            raise SystemExit(f"port failed near case {first + len(output)}: {proc.stderr}")
    print("Equal routine outputs and RNG seeds:", totals)


if __name__ == "__main__":
    main()
