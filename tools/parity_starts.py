# SPDX-License-Identifier: GPL-3.0-or-later
"""Compare single-player starts against the installed PE using the render oracle's Unicorn machine.

Build with cargo build --release -p game -p formats --bin game --example unpack_save.
Set OPENGOC_GAME_EXE to the installed executable, install Python unicorn and capstone, then run
python tools/parity_starts.py --work PRIVATE_DIR --cities 1000 --jobs 4 --both
python tools/parity_starts.py --work PRIVATE_DIR --only-cities --seed 17 --seed 52 --seed 141

The second command is the regression for a lieutenant's placement at an earlier gang's HQ.

The work directory must be outside the repository and installation. Only successful original saves
are cached. Each case uses a fresh process with a timeout. Output is a JSON line per case and mode.
The first differing chunk/offset is in serialization order, not necessarily the first divergent call.
Use newgame_fields show on the saved pair to identify differing field paths.

Scenarios and tutorials use the EmuNewGameSave.java pre-clock checkpoint (news). Generated cities
use the full launch clock reset, with GetTickCount pinned after the initial seed. The display, sound,
window loop and elapsed wall time are not simulated. No save fields are normalized for comparison.
"""
import argparse
import concurrent.futures
import hashlib
import json
import math
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

import unicorn
from unicorn.x86_const import UC_X86_REG_EAX, UC_X86_REG_ECX, UC_X86_REG_EIP
from oracle import render_oracle
import newgame_leader
import pe_emu
import r24_trig

HERE = Path(__file__).resolve()
ROOT = HERE.parents[1]
NO_WINDOW = getattr(subprocess, 'CREATE_NO_WINDOW', 0)


class Original(render_oracle.Machine):
    """Run the game's own chunk writer up to the file flush (0x5F1000)."""

    # All data for these calls is mapped. Fail on bad pointers instead of attempting a fresh map
    # on every heap callback.
    def peek(self, a, n):
        return bytes(self.mu.mem_read(a, n))

    def poke(self, a, data):
        self.mu.mem_write(a, bytes(data))

    def call(self, func, this=0, *args):
        # Wall time is bounded by the parent process, no per-instruction hook is needed.
        if not super().call(func, this, *args, limit=0):
            raise RuntimeError(f'{func:x}: {self.error}')
        return True

    def require_success(self, func, this, *args):
        self.call(func, this, *args)
        if not self.reg(UC_X86_REG_EAX) & 1:
            raise RuntimeError(f'{func:x} returned failure')

    def start_headless(self):
        # Same display and message pump stand-ins as EmuNewGameSave, with no live window.
        for addr, arg_bytes, result in (
            (0x6A0570, 8, None), (0x6A08F0, 0, 0), (0x6AF560, 0, 0),
            (0x727DB0, 0, 1), (0x72E160, 0, 1), (0x5CE720, 16, 0),
            (0x5CEE30, 8, 0), (0x5D0850, 4, 0), (0x646810, 20, 0),
        ):
            self.hook(addr, lambda m, n=arg_bytes, v=result: m.ret(n, m.reg(UC_X86_REG_ECX) if v is None else v))
        for lo, hi in ((0x79A434, 0x79A644), (0x79A000, 0x79A330)):
            for i in range(lo, hi, 4):
                f = self.u32(i)
                if f:
                    self.call(f)
        game = self.alloc(0x40000)
        self.w32(render_oracle.GAME_PTR, game)
        self.call(0x650EE0, game, 0)
        self.call(0x72AED0, game)
        self.call(0x5C1D80, game)
        self.call(0x727660, game + 0x7B8)
        self.require_success(0x5C2780, game, 0)
        if not render_oracle.load_heads(self):
            raise RuntimeError('Heads_load failed')
        self.trig_tables()
        return game

    def start(self, tag):
        game = self.start_headless()
        leader = newgame_leader.build(*(self.cstr(a) for a in (0x7A1268, 0x7A12A0, 0x7A12D8)))
        self.poke(0x902944, leader + bytes(3 * len(leader)))
        if tag.startswith('city'):
            self.city(game, int(tag[4:]))
        else:
            tutorial = tag.startswith('Tutorial')
            folder = 'Tutorials' if tutorial else 'Scenarios'
            self.require_success(0x657D90 if tutorial else 0x450F80, game, self.alloc_str(f'{folder}/{tag}.dat'))
            if tutorial:
                self.poke(0x902944, leader)
            self.call(0x669190, game, 0x902910)
            if tutorial:
                self.poke(game + 0x2EC2, b'\x01')
        report = self.u32(0x7C0038)
        if not report:
            raise RuntimeError('missing news report')
        self.call(0x43B130, report)
        data = self.save(game)
        if self.divzero or self.text_missing or self.unhandled:
            raise RuntimeError(f'Incomplete execution: {self.divzero} divisions, {len(self.text_missing)} missing files, {self.unhandled}')
        return data

    def trig_tables(self):
        # The original initializer is stubbed, as in the Java oracle.
        for addr, values in zip((0x8FCD70, 0x8FCDF8), r24_trig.tables()):
            self.poke(addr, struct.pack('<33i', *values))
        for i in range(8):
            n = 2 << i
            row = 0x8FCE80 + 321 * 4 * i
            for j in range(n + (n >> 2)):
                self.w32(row + 4 * j, round(math.sin(j * r24_trig.PI / (n / 2)) * 65536))
            self.w32(row + 320 * 4, round(math.tan(r24_trig.PI / n) * 131072))
        self.w32(0x8FCE7C, 0x8FF19C)

    def city(self, game, seed):
        # Mirror --menu new with Setup::default() and the install's leader.
        self.poke(0x902914, struct.pack('<10I', 0, 100, 100000, 20, 640, 0x101, 6000, 6, 1, 0))
        players = self.u32(0x7C0014) or self.alloc(0x1000)
        self.w32(0x7C0014, players)
        self.w_GetTickCount = lambda: self.ret(0, seed)
        self.call(0x46A940, players)
        del self.w_GetTickCount
        self.call(0x46B7C0, players, 0x902910)
        if self.u32(game + 0x86D4) != seed or self.u32(pe_emu.SEED) != seed:
            raise RuntimeError('city seed alignment failed')
        self.require_success(0x654C50, game, self.alloc_str('Data/economics.txt'))
        self.require_success(0x654AD0, game, self.alloc_str('Data/street.ver'), self.alloc_str('Data/street.hor'))
        self.call(0x46BB10, players)
        for _ in range(2):
            self.call(0x5C3C50, game)

    def save(self, game):
        self.hook(0x5F1000, lambda m: m.mu.emu_stop())
        super().call(0x65D320, game, self.alloc_str('saved.bin'), limit=0)
        if self.reg(UC_X86_REG_EIP) != 0x5F1000:
            raise RuntimeError(f'original save failed: {self.error}')
        return self.container_at_flush()

    def container_at_flush(self):
        node = self.u32(self.reg(UC_X86_REG_ECX) + 0x38)
        chunks = []
        while node:
            idx, src, pos, cap, size, flags, node = struct.unpack('<7I', self.mu.mem_read(node, 28))
            if len(chunks) >= 25 or size > cap or pos != size:
                raise ValueError('invalid original chunk list')
            chunks.append(struct.pack('<BII', idx & 255, flags, size) + self.mu.mem_read(src, size))
        return struct.pack('<I', len(chunks)) + b''.join(chunks)


def unpack(data):
    count, = struct.unpack_from('<I', data)
    if count != 25:
        raise ValueError(f'expected 25 chunks, got {count}')
    chunks = {}
    pos = 4
    for _ in range(count):
        idx, flags, n = struct.unpack_from('<BII', data, pos)
        pos += 9
        if idx in chunks or pos + n > len(data):
            raise ValueError('duplicate or truncated chunk')
        chunks[idx] = flags, data[pos:pos + n]
        pos += n
    # Huffman padding can leave trailing bytes outside the container. Report their count.
    return chunks, len(data) - pos


def compare(original, port):
    a, extra_a = unpack(original)
    b, extra_b = unpack(port)
    changed = [k for k in a if a[k] != b.get(k)]
    row = dict(equal=list(a) == list(b) and not changed, changed=changed, order_equal=list(a) == list(b),
               trailing=[extra_a, extra_b], seed_equal=a[2][1][:4] == b[2][1][:4])
    if changed and changed[0] in b:
        idx = changed[0]
        left, right = a[idx][1], b[idx][1]
        row.update(first_chunk=idx, flags_equal=a[idx][0] == b[idx][0], lengths=[len(left), len(right)])
        if left != right:
            row['first_offset'] = next((i for i, (x, y) in enumerate(zip(left, right)) if x != y),
                                       min(len(left), len(right)))
    return row


def sha(path):
    with path.open('rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def cache_key(exe):
    files = [exe, HERE, Path(render_oracle.__file__), Path(pe_emu.__file__), Path(r24_trig.__file__),
             Path(newgame_leader.__file__)]
    digest = hashlib.sha256(unicorn.__version__.encode())
    for folder in ('Data', 'Graphics', 'Scenarios', 'Tutorials'):
        files.extend(sorted(f for f in (exe.parent / folder).rglob('*') if f.is_file()))
    for path in files:
        digest.update(str(path.relative_to(exe.parent) if path.is_relative_to(exe.parent) else path.name).encode())
        digest.update(sha(path).encode())
    return digest.hexdigest()


def launch(cmd, work, env, timeout):
    subprocess.run(cmd, cwd=work, env=env, check=True, timeout=timeout, creationflags=NO_WINDOW,
                   stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)


def replay(args, tag):
    mode = 'reference'
    rows = []
    try:
        with tempfile.TemporaryDirectory(dir=args.work) as tmp:
            wd = Path(tmp)
            env = {**os.environ, 'OPENGOC_GAME_EXE': str(args.exe), 'OPENGOC_GAME_DIR': str(args.exe.parent),
                   'LOCALAPPDATA': str(wd / 'local'), 'APPDATA': str(wd / 'roaming')}
            ref = args.cache / f'{tag}.bin'
            checksum = ref.with_suffix('.sha256')
            cached = ref.exists() and checksum.exists() and checksum.read_text() == sha(ref)
            if not cached:
                launch([sys.executable, HERE, '--reference', tag], wd, env, args.timeout)
                out = wd / 'ref.bin'
                unpack(out.read_bytes())
                out.replace(ref)
                checksum.write_text(sha(ref))
            reference = ref.read_bytes()
            if tag.startswith('city'):
                options = ['--menu', 'new', '--seed', tag[4:]]
            elif tag.startswith('Tutorial'):
                options = ['--menu', 'tutorial', str(args.exe.parent / 'Tutorials' / (tag + '.dat'))]
            else:
                options = ['--new', tag + '.dat']
            for mode in (['original', 'default'] if args.both else ['original']):
                packed = wd / (mode + '.bin')
                port = wd / (mode + '.raw')
                flags = ['--original-bugs'] if mode == 'original' else []
                launch([args.game, *options, *flags, '--save-out', packed], wd, env, args.timeout)
                launch([args.unpack, packed, port], wd, env, args.timeout)
                result = compare(reference, port.read_bytes())
                if not result['equal']:
                    packed.replace(args.work / f'{tag}.{mode}.bin')
                rows.append(dict(tag=tag, mode=mode, cached=cached, **result))
    except Exception as exc:
        detail = str(exc)
        if isinstance(exc, subprocess.CalledProcessError):
            detail += '\n' + exc.stderr.decode(errors='replace')[-1200:]
        rows.append(dict(tag=tag, mode=mode, error=detail))
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--work', type=Path, required=True)
    parser.add_argument('--cities', type=int, default=0)
    parser.add_argument('--first', type=int, default=1)
    parser.add_argument('--seed', type=int, action='append', default=[])
    parser.add_argument('--jobs', type=int, default=1)
    parser.add_argument('--timeout', type=int, default=180)
    parser.add_argument('--only-cities', action='store_true')
    parser.add_argument('--both', action='store_true')
    suffix = '.exe' if os.name == 'nt' else ''
    parser.add_argument('--game', type=Path, default=ROOT / 'target/release' / ('game' + suffix))
    parser.add_argument('--unpack', type=Path, default=ROOT / 'target/release/examples' / ('unpack_save' + suffix))
    args = parser.parse_args()
    args.exe = Path(os.environ['OPENGOC_GAME_EXE']).resolve(strict=True)
    args.game = args.game.resolve(strict=True)
    args.unpack = args.unpack.resolve(strict=True)
    args.work = args.work.resolve()
    if args.work.is_relative_to(ROOT) or args.work.is_relative_to(args.exe.parent):
        parser.error('choose private scratch space outside the checkout and game directory')
    if args.cities < 0 or args.first < 0 or args.first + args.cities > 2**32 or any(not 0 <= s < 2**32 for s in args.seed):
        parser.error('invalid seed range')
    if args.only_cities and not (args.cities or args.seed):
        parser.error('supply --cities or --seed with --only-cities')
    if args.timeout <= 0 or args.jobs <= 0:
        parser.error('timeout and jobs must be positive')
    args.cache = args.work / cache_key(args.exe)
    args.cache.mkdir(parents=True, exist_ok=True)
    tags = [] if args.only_cities else ([f'Scene{i}' for i in range(1, 11)] + [f'Tutorial{i}' for i in range(1, 5)])
    tags.extend(f'city{i}' for i in range(args.first, args.first + args.cities))
    tags.extend(f'city{i}' for i in args.seed)
    if len(set(tags)) != len(tags):
        parser.error('duplicate seed')
    failed = False
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        for rows in pool.map(lambda t: replay(args, t), tags):
            for row in rows:
                print(json.dumps(row), flush=True)
                if 'error' in row or (row['mode'] == 'original' and not row['equal']):
                    failed = True
    return int(failed)


if __name__ == '__main__':
    if len(sys.argv) == 3 and sys.argv[1] == '--reference':
        machine = Original(os.environ['OPENGOC_GAME_EXE'])
        Path('ref.bin').write_bytes(machine.start(sys.argv[2]))
    else:
        sys.exit(main())
