# SPDX-License-Identifier: GPL-3.0-or-later
r"""Record a single-player replay from the installed original PE with Unicorn.

Install Python unicorn and capstone. Build unpack_save with
``cargo build --release -p formats --example unpack_save``.

  python tools/parity_campaign_pe.py --game-exe GAME_EXE --save COPIED_SAVE \
      --unpack UNPACK_SAVE --work PRIVATE --weeks 1 --speed 10 \
      --port-log PORT_LOG --port-saves PORT_CHECKPOINTS

Omit both port arguments to record the original alone. The original runs in a
separate process for --timeout seconds at most. Each invocation creates a fresh
private run folder with a line-buffered trace and checkpoints for inspection.
A failed or interrupted run retains its prefix and cannot pass a comparison.
The application window, sound, wall clock and save file flush use stand-ins.
The emulator log records zero-filled low-memory reads from unset tables.
The original loads its own look records. --doors optionally checks their
door bytes against a private export, without replacing any loaded values.
"""

import argparse
from dataclasses import asdict
import json
import math
import multiprocessing
from pathlib import Path
import re
import shutil
import struct
import sys
import tempfile

import unicorn
from unicorn.x86_const import UC_X86_REG_EIP

from parity_replay import (ReplayError, SETUP, checked_run, compare, copy_save, digest, events, path_arg,
                           private_work, schedule_of, schedule_options, validate_container, validate_input)
from parity_starts import Original, pe_emu, render_oracle
from weeksavecase import JUMPS


INPUT_NAME = 'input.011'
TIME = 0x16DC
END = 0x16E8
TICK = 0x663EF0
MAX_WEEK_TICKS = 25_000


def executable_ranges(path):
    """Reject images outside the 32-bit x86 layout used by the oracle addresses."""
    data = path.read_bytes()
    try:
        pe, = struct.unpack_from('<I', data, 0x3C)
        machine, count = struct.unpack_from('<HH', data, pe + 4)
        size, = struct.unpack_from('<H', data, pe + 20)
        optional = pe + 24
        magic, = struct.unpack_from('<H', data, optional)
        base, = struct.unpack_from('<I', data, optional + 28)
        if (data[:2] != b'MZ' or data[pe:pe + 4] != b'PE\0\0' or machine != 0x14c or magic != 0x10b
                or base != 0x400000 or size < 112 or not 0 < count <= 96):
            raise ReplayError('expected a 32-bit x86 PE at image base 0x400000')
        ranges = []
        for index in range(count):
            section = optional + size + 40 * index
            length, address, raw_size, raw = struct.unpack_from('<IIII', data, section + 8)
            flags, = struct.unpack_from('<I', data, section + 36)
            if raw + raw_size > len(data):
                raise ReplayError('truncated PE section')
            if flags & 0x20000000:
                ranges.append((base + address, base + address + min(length, raw_size)))
    except struct.error as error:
        raise ReplayError(f'{path}: incomplete PE headers') from error
    return ranges


def week_jumps(ranges, specs=JUMPS):
    jumps = {}
    for spec in specs:
        match = re.fullmatch(r'J([\da-fA-F]+):([\da-fA-F]+)', spec)
        if not match:
            raise ReplayError(f'unsupported week-end jump {spec}')
        source, target = (int(value, 16) for value in match.groups())
        if (source in jumps or source == target or
                not any(lo <= source < hi and lo <= target < hi for lo, hi in ranges)):
            raise ReplayError(f'invalid week-end jump {spec} for this PE')
        jumps[source] = target
    for entry in (TICK, 0x657D90, 0x65FA00, 0x65D320, 0x5F1000, 0x6D6860, 0x6D6070,
                  *(int(op, 16) for op, _ in SETUP)):
        if not any(lo <= entry < hi for lo, hi in ranges):
            raise ReplayError(f'replay entry {entry:#x} is outside PE code')
    return jumps


class Campaign(Original):
    _save_freed = None
    _output_name = None

    def alloc(self, n, zero=True):
        if self.heap_next + ((n + 15) & ~15) + 16 > render_oracle.BIG_HEAP + render_oracle.BIG_HEAP_SIZE:
            raise ReplayError('campaign heap exhausted')
        return super().alloc(n, zero)

    def _heap_hook(self, uc, addr, size, user):
        # The base oracle has a monotonic allocator. A single Game_save can
        # grow and release tens of MiB of chunk buffers via realloc and free.
        if self._save_freed is not None and (addr in pe_emu.FREE_FNS or addr == pe_emu.REALLOC_FN):
            self._save_freed.add(self.arg(0))
        super()._heap_hook(uc, addr, size, user)

    def __init__(self, exe, packed, diagnostics):
        self.jumps = week_jumps(executable_ranges(exe))
        super().__init__(exe, log=diagnostics)
        self.packed = packed
        self.saved = None

    def _lazy_map(self, uc, access, address, size, value, user):
        if access == unicorn.UC_MEM_READ_UNMAPPED and address + size <= 0x10000:
            # The headless oracle supplies zeroed low memory for legacy reads
            # through unset display and sound tables. Keep writes and execution invalid.
            uc.mem_map(address & ~0xFFF, 0x1000, unicorn.UC_PROT_READ)
            self.log(f'Zero-filled low-memory read at {address:#x}')
            return True
        self.error = f'unmapped memory access at {address:#x}'
        return False

    def call(self, func, this=0, *args):
        super().call(func, this, *args)
        if self.divzero or self.text_missing or self.unhandled:
            raise ReplayError(f'{func:#x}: incomplete execution, divisions={self.divzero}, '
                              f'missing text={self.text_missing}, imports={self.unhandled}')
        return True

    def read_game_file(self, name):
        if Path(name.replace('\\', '/')).name.casefold() == INPUT_NAME and self.packed is not None:
            return self.packed
        return super().read_game_file(name)

    def w_GetTickCount(self):
        self.ret(0, 1000)

    def load(self, doors=None):
        game = self.start_headless()
        self.require_success(0x657D90, game, self.alloc_str(INPUT_NAME))
        self.packed = None
        count, = struct.unpack('<H', self.peek(game + 0x7B8, 2))
        table = self.u32(game + 0x7BC)
        if not table or not count:
            raise ReplayError('the original did not load the look records')
        if doors is not None:
            loaded = b''.join(self.peek(table + i * 0x14 + 10, 4) for i in range(count))
            if doors != loaded:
                raise ReplayError('door table differs from the installed original')
        self.rand_state = 1
        for source, target in self.jumps.items():
            if source in self.hooks:
                raise ReplayError(f'week-end jump overwrites hook at {source:#x}')
            self.hook(source, lambda m, pc=target: m.mu.reg_write(UC_X86_REG_EIP, pc))
        self.hook(0x5F1000, lambda m: m.capture_save())
        return game

    def capture_save(self):
        if self.saved is not None:
            raise ReplayError('Game_save reached the file flush twice')
        self.saved = self.container_at_flush()
        self.ret(0, 1)

    def save(self, game):
        self.saved = None
        if self._output_name is None:
            self._output_name = self.alloc_str('saved.bin')
        start = self.heap_next
        self._save_freed = freed = set()
        try:
            self.require_success(0x65D320, game, self._output_name)
        finally:
            self._save_freed = None
        if self.saved is None:
            raise ReplayError('Game_save returned without reaching the file flush')
        # Only release a contiguous suffix of explicitly freed allocations
        # from this call. Never rewind over any live object or pre-save block.
        end = self.heap_next
        while self.blocks:
            last = next(reversed(self.blocks))
            if last < start or last not in freed:
                break
            self.blocks.popitem()
            self.heap_next = last
        for address in range(self.heap_next, end, 1 << 20):
            self.poke(address, bytes(min(end - address, 1 << 20)))
        return self.saved


def campaign(machine, game, schedule, trace, checkpoints):
    def row(op):
        end = machine.u32(game + END)
        if end not in (0, 1):
            raise ReplayError(f'{op}: unexpected end-of-week flag {end}')
        trace(f'replay {op} seed={machine.u32(pe_emu.SEED):x} crt={machine.rand_state:x} '
              f'time={machine.u32(game + TIME)} end={end} ids={machine.u32(game + 0x16F4)}')
        return end

    def save(name):
        path = checkpoints / name
        data = machine.save(game)
        validate_container(path, data)
        partial = path.with_suffix('.part')
        with partial.open('xb') as f:
            f.write(data)
        if path.exists():
            raise ReplayError(f'checkpoint already exists at {path}')
        partial.rename(path)
        trace(f'gamesave {path.as_posix()} reached=true run=true')

    def tick():
        if schedule.speed:
            machine.poke(game + 0x16D8, bytes([schedule.speed]))
        machine.call(TICK, game)
        return row(f'{TICK:x}')

    if row('load'):
        raise ReplayError('replay loaded with the end-of-week flag set')
    if schedule.points:
        last = 0
        ended = False
        for point in schedule.points:
            for current in range(last + 1, point + 1):
                if ended:
                    raise ReplayError(f'street tick {current} follows the end of the week')
                ended = tick()
            save(f'tick{point}.bin')
            last = point
        return

    for week in range(1, schedule.weeks + 1):
        for _ in range(MAX_WEEK_TICKS):
            if tick():
                break
        else:
            raise ReplayError(f'week {week}: no end-of-week flag after {MAX_WEEK_TICKS} ticks')
        machine.call(0x65FA00, game)
        row('65fa00')
        save(f'end{week}.bin')
        ending = machine.peek(game + 0x16D0, 1)[0]
        if ending:
            trace(f'replay ending {ending}')
            return
        machine.w32(game + 0x944, machine.u32(game + TIME))
        machine.w32(game + END, 0)
        for (op, _), slot in zip(SETUP, (None, 0x2A0, 0x29C)):
            machine.call(int(op, 16), game if slot is None else machine.u32(game + slot))
            row(op)
        for gang in range(schedule.gangs):
            op = 0x6D6070 if gang else 0x6D6860
            machine.call(op, machine.u32(game + 0x1FC + 4 * gang))
            row(f'{op:x}')
        save(f'proc{week}.bin')


def worker(exe, stage, schedule):
    with ((stage / 'original.log').open('x', buffering=1, encoding='utf-8') as log,
          (stage / 'emulator.log').open('x', buffering=1, encoding='utf-8') as diagnostics):
        def trace(message):
            print(f'INFO  UnicornParity> {message}', file=log)

        try:
            machine = Campaign(exe, (stage / INPUT_NAME).read_bytes(), lambda msg: print(msg, file=diagnostics))
            doors = stage / 'doors.bin'
            game = machine.load(doors.read_bytes() if doors.exists() else None)
            trace(f'loader: true seed={machine.u32(pe_emu.SEED)}')
            campaign(machine, game, schedule, trace, stage / 'checkpoints')
            trace('complete')
        except Exception as error:
            print(f'ERROR UnicornParity> {error}', file=log)
            raise


def record(args, schedule):
    private_work(args)
    stage = Path(tempfile.mkdtemp(prefix='unicorn-reference-', dir=args.work))
    checkpoints = stage / 'checkpoints'
    checkpoints.mkdir()
    print(f'Original Unicorn replay. Files in {stage}', flush=True)
    packed = copy_save(args.save, stage, digest(args.save))
    container = stage / 'input.bin'
    checked_run([args.unpack, packed, container], stage / 'unpack.log', cwd=stage)
    validate_input(container)
    doors = stage / 'doors.bin'
    if args.doors:
        shutil.copyfile(args.doors, doors)
    manifest = {'backend': 'Unicorn', 'version': unicorn.__version__, 'schedule': asdict(schedule),
                'executable': digest(args.game_exe), 'save': digest(packed), 'doors': digest(doors) if args.doors else None}
    (stage / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n', encoding='utf-8')
    process = multiprocessing.get_context('spawn').Process(target=worker, args=(args.game_exe, stage, schedule))
    process.start()
    try:
        process.join(args.timeout)
        if process.is_alive():
            raise ReplayError(f'original reached the {args.timeout:g}-second timeout. Inspect {stage / "original.log"}')
        if process.exitcode:
            raise ReplayError(f'original exited with code {process.exitcode}. Inspect {stage / "original.log"}')
    except (ReplayError, KeyboardInterrupt) as error:
        if process.is_alive():
            process.terminate()
            process.join()
        with (stage / 'original.log').open('a', encoding='utf-8') as log:
            print(f'ERROR UnicornParity> {str(error) or "interrupted"}', file=log)
        raise
    finally:
        if process.is_alive():
            process.terminate()
            process.join()
        process.close()
    for _ in events(stage / 'original.log', checkpoints, schedule, True):
        pass
    print(f'Complete original replay in {stage}', flush=True)
    return stage


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--doors', type=path_arg, help='verify an optional private door export against the installed table')
    for name in ('game-exe', 'save', 'unpack', 'work'):
        parser.add_argument(f'--{name}', type=path_arg, required=True)
    for name in ('port-log', 'port-saves', 'port-stderr'):
        parser.add_argument(f'--{name}', type=path_arg)
    parser.add_argument('--timeout', type=float, default=3600, help='maximum seconds for original PE execution')
    schedule_options(parser)
    args = parser.parse_args(argv)
    if bool(args.port_log) != bool(args.port_saves) or args.port_stderr and not args.port_log:
        parser.error('--port-log and --port-saves must be supplied together')
    if not math.isfinite(args.timeout) or args.timeout <= 0:
        parser.error('--timeout must be positive and finite')
    try:
        schedule = schedule_of(args)
        stage = record(args, schedule)
        if args.port_log:
            compare(stage / 'original.log', stage / 'checkpoints', args.port_log, args.port_saves,
                    schedule, port_stderr=args.port_stderr)
    except (ReplayError, OSError, KeyboardInterrupt) as error:
        print(f'Replay failed: {str(error) or "interrupted"}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
