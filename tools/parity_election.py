# SPDX-License-Identifier: GPL-3.0-or-later
"""Compare original mayor-week and election-start calls on a copied four-gang save.

cargo build -p game --example parity_election
python tools/parity_election.py --game-exe GAME_EXE --save SAVE --doors DOORS --port PORT_EXAMPLE

Uses parity_campaign_pe's headless loader (Unicorn and Capstone) and door table.
The save needs a mayor and at least three judges. No election, share, judge or
random routine is stubbed. No files from the game are written. Each case starts
from a fresh load. Compare both live candidate indices (-1 = mayor), RNG, object
counter, judge count and the complete 25-chunk save. Empty-list probes are PE
diagnostics only. The original consumes uninitialised stack memory there.
"""

import argparse
import os
from pathlib import Path
import struct
import subprocess
import tempfile

import unicorn

from parity_campaign_pe import Campaign, pe_emu
from parity_starts import compare


CASES = [
    # The mayor resets his own life state before starting an election.
    ("week", "0", "clear"), ("week", "0", "first"), ("week", "3", "middle"),
    ("week", "0", "last"), ("week", "0", "all"),
    # Direct calls can also select a judge for slot 1.
    ("start", "0", "clear"), ("start", "0", "all"),
    ("start", "1", "clear"), ("start", "6", "last"),
    ("start", "none", "clear"), ("start", "none", "first"), ("start", "none", "all"),
]


def empty_probes(exe):
    # The two judge searches reuse the same stack local at EBP-0x10.
    # Poison it on entry and require an actual read through it at the flag test.
    _, sections, imports = pe_emu.load_pe(exe)
    game, poison, sp = 0x20000000, 0x2BAD0000, pe_emu.STACK + 0x8000
    for mayor, pc in [(0, 0x4BCE47), (game + 0x3000, 0x4BCF9F)]:
        uc = pe_emu.fresh(sections, imports)
        for addr, value in [(0x7C0024, game), (game + 0x2A4, mayor), (sp - 0x14, poison), (sp, pe_emu.SENTINEL)]:
            uc.mem_write(addr, struct.pack("<I", value))
        uc.reg_write(pe_emu.UC_X86_REG_ESP, sp)
        uc.reg_write(pe_emu.UC_X86_REG_ECX, game + 0x2554)
        accesses = []

        def invalid(mu, access, address, size, value, user):
            accesses.append((mu.reg_read(pe_emu.UC_X86_REG_EIP), address, size))
            return False

        uc.hook_add(unicorn.UC_HOOK_MEM_READ_UNMAPPED, invalid)
        try:
            uc.emu_start(0x4BCD00, pe_emu.SENTINEL, count=5000)
        except unicorn.UcError as error:
            if error.errno != unicorn.UC_ERR_READ_UNMAPPED:
                raise
        if accesses != [(pc, poison + 0x80, 1)]:
            raise RuntimeError(f"unexpected empty-list access: {accesses}")
        print(f"empty list, mayor={bool(mayor)}: uninitialised pointer read at {pc:#x}", flush=True)


def judges(m, game):
    node = m.u32(game + 0xE4)
    result = []
    for _ in range(m.u32(game + 0xF0)):
        if not node or m.u32(node) in result:
            raise RuntimeError("broken judge list")
        result.append(m.u32(node))
        node = m.u32(node + 4)
    if node or len(result) < 3:
        raise RuntimeError("expected at least three judges and a complete list")
    return result


def prepare(m, game, mayor, before, life, pattern):
    if life == "none":
        m.w32(game + 0x2A4, 0)
    else:
        m.w32(mayor + 0x6C, (m.u32(mayor + 0x6C) & ~0x38000000) | (int(life) << 27))
        m.w32(mayor + 0xB8, 21)
    flags = [int(pattern == "all")] * len(before)
    if pattern in ("first", "middle", "last"):
        flags[{"first": 0, "middle": len(flags) // 2, "last": -1}[pattern]] = 1
    for judge, flag in zip(before, flags):
        m.poke(judge + 0x80, bytes([flag]))
    gangs = [m.u32(game + 0x1FC + 4*i) for i in range(4)]
    m.poke(game + 0x2554, struct.pack("<BB2xIB3x12I", 7, 3, 0, 6, before[0], before[0], *gangs, *([11] * 6)))
    return ",".join(map(str, flags))


def run(args, routine, life, pattern):
    m = Campaign(args.game_exe, args.save.read_bytes(), lambda msg: None)
    game = m.load(args.doors.read_bytes())
    election = game + 0x2554
    mayor = m.u32(game + 0x2A4)
    if not mayor:
        raise RuntimeError("expected a mayor")
    before = judges(m, game)
    if life == "loaded":
        if m.u32(mayor + 0xB8) != 21:
            raise RuntimeError("expected mayor counter 21 for --as-loaded")
        flags = "loaded"
    else:
        flags = prepare(m, game, mayor, before, life, pattern)
    if routine == "week":
        m.call(0x4C32F0, mayor + 0x48)
    elif routine == "start":
        m.call(0x4BCD00, election)
    if life == "none":
        m.w32(game + 0x2A4, mayor)
    after = judges(m, game)
    picks = [m.u32(election + offset) for offset in (0xC, 0x10)]
    indices = [-2 if not p and routine == "control" else -1 if p == mayor + 0x48 else after.index(p) for p in picks]
    live = [m.u32(pe_emu.SEED), m.u32(game + 0x16F4), len(after), *indices]
    original = m.save(game)
    errors = []
    with tempfile.TemporaryDirectory() as work:
        for mode in ("strict", "default"):
            cmd = [args.port, args.save, mode, routine, life, flags]
            result = subprocess.check_output(cmd, cwd=work, timeout=120,
                                             env=dict(os.environ, OPENGOC_GAME_EXE=str(args.game_exe)))
            line, container = result.split(b"\n", 1)
            observed = list(map(int, line.split()))
            diff = compare(original, container)
            if live != observed or original != container:
                errors.append(f"{routine}/{life}/{pattern}/{mode} PE={live} port={observed} {diff}")
    if not errors:
        print(f"{routine}/{life}/{pattern} strict+default picks={indices} added={len(after)-len(before)} "
              f"seed={live[0]} ids={live[1]} 25 chunks exact", flush=True)
    return errors


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for option in ("game-exe", "save", "doors", "port"):
        parser.add_argument("--" + option, required=True, type=lambda arg: Path(arg).resolve(strict=True))
    parser.add_argument("--as-loaded", action="store_true",
                        help="compare a no-op load/save and the mayor week with the save's own counter (must be 21)")
    args = parser.parse_args()
    empty_probes(args.game_exe)
    cases = [("control", "loaded", "loaded"), ("week", "loaded", "loaded")] if args.as_loaded else CASES
    failures = []
    for case in cases:
        failures.extend(run(args, *case))
    if failures:
        raise SystemExit("\n".join(failures))
