# SPDX-License-Identifier: GPL-3.0-or-later
"""Compare GameEnd_check against the installed original PE on 10,000 seeded cases.

Install Python unicorn and capstone. Build with
``cargo build --release -p sim --example parity_endings`` and run
``python tools/parity_endings.py PORT_EXAMPLE --game-exe ORIGINAL_EXE``.

The original decides every outcome. The jail cases supply the thread-local C
runtime rand state and model only that call, with its result and count tracked
separately. The original-mode check always runs. G4's optional fix is checked
separately on the known omitted-opponent cases. Use --start INDEX --count 1
with the same --seed to reproduce a failure.
"""

import argparse
from collections import Counter
from dataclasses import dataclass, field
from pathlib import Path
import random
import struct
import subprocess
import sys

from parity_ai import DATA, GAME, Oracle, pe


ROUTINE = 0x666F40
REPORT = DATA + 0x8000
CADENCE = ('alliance', 'dead_rival', 'mayor', 'straight', 'blocks', 'money', 'score_tie', 'score_win',
           'score_overflow', 'score_wrong_week', 'out', 'cash', 'jail', 'opponent_mayor', 'g4', 'mixed')


@dataclass
class Gang:
    alive: int = 1
    out: int = 0
    mayor: int = 0
    convicted: int = 0
    straight_weeks: int = 0
    cash: int = 1
    bonus: int = 0
    stances: list = field(default_factory=lambda: [0] * 4)
    worth: int = 0
    blocks: int = 0
    hoods: int = 0

    def values(self):
        return (self.alive, self.out, self.mayor, self.convicted, self.straight_weeks, self.cash, self.bonus,
                *self.stances, self.worth, self.blocks, self.hoods)


@dataclass
class Case:
    index: int
    family: str
    crt: int
    me: int
    objective: int
    blocks: int
    money: int
    target_week: int
    week: int
    history_count: int
    gangs: list

    def row(self):
        fields = (self.index, self.crt, self.me, self.objective, self.blocks, self.money, self.target_week, self.week,
                  *(value for gang in self.gangs for value in gang.values()))
        return ' '.join(map(str, fields)) + '\n'

    @property
    def g4_difference(self):
        return self.family == 'g4' and self.me in (2, 3)


def generate(seed, index):
    rng = random.Random((seed << 64) | index)
    group, me = divmod(index, 4)
    cycle, group = divmod(group, len(CADENCE))
    family = CADENCE[group]
    opponent = (me + rng.randrange(1, 4)) % 4
    week = rng.randint(2, 100)
    blocks, money = rng.randint(2, 1279), rng.randint(100, 25_000_000)
    gangs = [Gang(cash=rng.randint(1, 10_000_000), bonus=rng.choice((0, -100 - slot, 30 + slot)),
                  worth=rng.randint(-100_000, 19_999_998), blocks=rng.randrange(1_281), hoods=rng.randrange(221))
             for slot in range(4)]
    case = Case(index, family, rng.getrandbits(32), me, 0, blocks, money, week, week, rng.randint(1, 8), gangs)
    player = gangs[me]
    if family != 'alliance':
        # One directed non-alliance suffices. Vary which side supplies it.
        a, b = (me, opponent) if cycle % 2 == 0 else (opponent, me)
        gangs[a].stances[b] = rng.randint(1, 4)
    if family == 'dead_rival':
        gangs[opponent].alive = 0
    elif family == 'mayor':
        player.mayor = 1
        player.straight_weeks = 3  # Competing win in the same case.
    elif family == 'straight':
        player.straight_weeks = 2 + cycle % 2
    elif family == 'blocks':
        case.objective = 1
        for gang in gangs:
            gang.blocks = blocks - 1
        if cycle % 3 == 0:
            player.blocks = blocks
        elif cycle % 3 == 1:
            gangs[opponent].blocks = blocks
    elif family == 'money':
        case.objective = 2
        for gang in gangs:
            gang.worth = money - 1
        if cycle % 3 == 0:
            player.worth = money
        elif cycle % 3 == 1:
            gangs[opponent].worth = money
    elif family.startswith('score_'):
        case.objective = 3
        if family == 'score_tie':
            for gang in gangs:
                gang.worth = 19_999_999 if cycle % 2 == 0 else 20_000_000
                gang.blocks, gang.hoods = 100, 2
        elif family == 'score_overflow':
            player.worth, player.blocks, player.hoods = 20_000_000, 100, 2
        else:
            player.worth, player.blocks, player.hoods = 20_000_000, 3, 2
            if family == 'score_wrong_week':
                case.target_week += rng.choice((-1, 1))
    elif family == 'out':
        player.out, player.cash, player.convicted = 1, 0, 1
    elif family == 'cash':
        player.cash, player.convicted = rng.choice((-1, 0)), 1
    elif family == 'jail':
        player.convicted = 1
    elif family == 'opponent_mayor':
        gangs[(1, 0, 1, 1)[me]].mayor = 1
    elif family == 'g4':
        # The original omits opponent 3 for player 2 and opponent 0 for player 3.
        # Players 0 and 1 are controls that still test the elected opponent.
        gangs[(3, 3, 3, 0)[me]].mayor = 1
    elif family == 'mixed':
        case.objective = rng.randrange(4)
        for slot, gang in enumerate(gangs):
            gang.alive = int(slot == me or rng.randrange(3) != 0)
            gang.stances = [rng.randrange(5) for _ in range(4)]
            gang.stances[slot] = 0
            gang.worth = rng.choice((gang.worth, 19_999_999, 20_000_000, 2_147_483_647))
        player.cash = rng.choice((player.cash, -1, 0, 1))
        player.convicted = rng.randrange(2)
        player.straight_weeks = rng.randrange(4)
    return case


class EndOracle(Oracle):
    def __init__(self, exe):
        super().__init__(exe)
        self.mu.hook_add(pe.UC_HOOK_CODE, self.crt_rand, begin=pe.CRT_RAND, end=pe.CRT_RAND)

    def allocator(self, mu, addr, size, user):
        raise RuntimeError(f'unexpected allocator call at {addr:#x}')

    def draw(self, mu, addr, size, user):
        raise RuntimeError(f'unexpected game RNG call at {addr:#x}')

    def crt_rand(self, mu, addr, size, user):
        if self.draws:
            raise RuntimeError('unexpected second CRT draw')
        self.crt = (self.crt * 214_013 + 2_531_011) & 0xFFFFFFFF
        value = (self.crt >> 16) & 0x7FFF
        self.draws.append(value)
        sp = mu.reg_read(pe.UC_X86_REG_ESP)
        mu.reg_write(pe.UC_X86_REG_EAX, value)
        mu.reg_write(pe.UC_X86_REG_EIP, self.word(sp))
        mu.reg_write(pe.UC_X86_REG_ESP, sp + 4)

    def ending(self, case):
        game, report = bytearray(0x2600), bytearray(0x328)
        game[0x505] = case.me
        game[0x25A8] = case.objective
        struct.pack_into('<i', game, 0x2594, case.week)
        struct.pack_into('<iii', game, 0x25AC, case.blocks, case.money, case.target_week)
        struct.pack_into('<I', game, 0x210, DATA + case.me * 0x1000)
        struct.pack_into('<I', report, 0x320, case.history_count)
        for slot, gang in enumerate(case.gangs):
            addr = DATA + slot * 0x1000
            game[0x20C + slot] = gang.alive
            struct.pack_into('<I', game, 0x1FC + slot * 4, addr)
            data = bytearray(0x518)
            struct.pack_into('<I', data, 0x24, gang.out * 0x1000_0000)
            data[0x4BB:0x4BF] = bytes(gang.stances)
            data[0x4CC:0x4CE] = bytes((gang.mayor, gang.convicted))
            struct.pack_into('<ii', data, 0x4E4, gang.bonus, gang.straight_weeks)
            struct.pack_into('<i', data, 0x514, gang.cash)
            self.mu.mem_write(addr, bytes(data))
            row = 0x20 + (case.history_count - 1) * 0x60 + slot * 0x18
            struct.pack_into('<iii', report, row, gang.worth, gang.blocks, gang.hoods)
        self.mu.mem_write(GAME, bytes(game))
        self.mu.mem_write(REPORT, bytes(report))
        self.put(0x7C0038, REPORT)
        self.crt = case.crt
        self.draws = []
        self.call(ROUTINE, GAME)
        code = self.mu.mem_read(GAME + 0x16D0, 1)[0]
        bonus = tuple(struct.unpack('<i', self.mu.mem_read(DATA + slot * 0x1000 + 0x4E4, 4))[0] for slot in range(4))
        if len(self.draws) != int(code in (10, 11)):
            raise RuntimeError(f'ending {code} had {len(self.draws)} CRT draws')
        return (code, self.crt, *bonus)


def compare(oracle, cases, port):
    process = subprocess.run([str(port)], input=''.join(case.row() for case in cases), text=True, capture_output=True,
                             timeout=120)
    rows = process.stdout.splitlines()
    if process.returncode or process.stderr or len(rows) != len(cases):
        raise RuntimeError(f'port failed or returned incomplete output ({len(rows)}/{len(cases)}): {process.stderr.strip()}')
    ordinary, jail, g4 = Counter(), Counter(), Counter()
    for case, row in zip(cases, rows):
        fields = tuple(map(int, row.split()))
        if len(fields) != 13 or fields[0] != case.index:
            raise RuntimeError(f'case {case.index}: missing, malformed or out-of-order port output')
        original = oracle.ending(case)
        strict, fixed = fields[1:7], fields[7:]
        if strict != original:
            raise RuntimeError(f'case {case.index} ({case.family}), slot {case.me}: original {original}, strict port {strict}')
        expected_fixed = (12, *original[1:]) if case.g4_difference else original
        if fixed != expected_fixed or case.g4_difference and original[0] != 0:
            raise RuntimeError(f'case {case.index} ({case.family}), slot {case.me}: optional G4 {fixed}, '
                               f'expected {expected_fixed}, original {original}')
        (jail if oracle.draws else ordinary)[original[0]] += 1
        if case.g4_difference:
            g4[case.me] += 1
    if len(cases) >= 10_000 and (set(ordinary) != {0, 2, 3, 4, 5, 6, 7, 8, 9, 12, 13, 14, 15}
                                 or set(jail) != {10, 11} or set(g4) != {2, 3}):
        raise RuntimeError(f'incomplete ending coverage: {ordinary}, jail {jail}, G4 {g4}')
    print(f'Strict match on {len(cases):,} cases (ending, CRT state and all four gang bonuses).')
    print(f'Original without CRT draw by ending {dict(sorted(ordinary.items()))}')
    print(f'Original jail endings with one modeled CRT draw {dict(sorted(jail.items()))}')
    print(f'Optional G4 expected differences by player slot {dict(sorted(g4.items()))}')


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('port', type=Path)
    parser.add_argument('--game-exe', type=Path, required=True)
    parser.add_argument('--seed', type=int, default=0)
    parser.add_argument('--start', type=int, default=0)
    parser.add_argument('--count', type=int, default=10_000)
    args = parser.parse_args(argv)
    if args.seed < 0 or args.start < 0 or args.count <= 0 or args.start + args.count > 2**64:
        parser.error('supply nonnegative seed and start, and a positive count within the u64 case index range')
    if not hasattr(pe, 'UcError'):
        parser.exit(1, 'Ending comparison requires Python unicorn.\n')
    try:
        cases = [generate(args.seed, index) for index in range(args.start, args.start + args.count)]
        compare(EndOracle(args.game_exe), cases, args.port.resolve())
    except (AssertionError, RuntimeError, ValueError, OSError, struct.error, subprocess.TimeoutExpired, pe.UcError) as error:
        print(f'Ending comparison failed (seed {args.seed}): {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
