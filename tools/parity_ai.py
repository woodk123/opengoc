# SPDX-License-Identifier: GPL-3.0-or-later
"""Differential tests for small parts of weekly gang planning.

Set OPENGOC_GAME_EXE and OPENGOC_GAME_DIR and install Python unicorn.
cargo build -p sim --example parity_ai
python tools/parity_ai.py target/debug/examples/parity_ai --count 2048

Each family uses independent numbered synthetic inputs. Reproduce one
failure with --family NAME --start INDEX --count 1. The tree cases use
the installed scenario as scaffolding only. No reference data is saved.
"""
import argparse
import collections
import os
import random
import re
import struct
import subprocess
import sys

import pe_emu as pe
import treecases as trees

FAMILIES = ('diplomacy', 'job', 'hire', 'node', 'tree')
# Dispatcher cases with no handler or an unconditional failure handler.
LEAVES = (0, 4, 5, 9, 10, 11, 20, 33, 35, 42, 44)
GAME, DATA, VT = 0x20200000, 0x20300000, 0x20400000
U32 = struct.Struct('<I')


def generate(family, index):
    r = random.Random(index)
    if family == 'diplomacy':
        h = (0, 1, 105, 106, 107, 122, 123, 155, 156, 188, 189, 221, 222, 254, 255)
        return [r.getrandbits(32), index % 4, r.choice((0, 5, 10)), 0, 0, 0,
                r.randrange(256), r.choice((0, 63, 127, 191, 255)), r.randrange(3),
                *(r.choice(h) if r.randrange(2) else r.randrange(256) for _ in range(8)),
                *(r.randrange(5) for _ in range(16))]
    if family == 'job':
        n = r.randrange(1, 17)
        return [n, *(x for _ in range(n) for x in (r.randrange(30), r.randrange(11)))]
    if family == 'hire':
        bits = 1 << (index % 32)
        if r.randrange(2):
            bits |= r.getrandbits(32)
        return [bits, r.choice((0, 31, 32, 33, 63, 99)),
                *(r.choice((0, 19, 20, 21, 63, 99)) for _ in range(10))]
    if family == 'node':
        return [index % 61, r.choice((r.getrandbits(32), 0, 0xffffffff)),
                r.choice((r.randint(-1000, 1000), -2**31, 2**31-1, 0))]
    if family == 'tree':
        def leaf():
            return r.choice(LEAVES), r.randrange(2), r.randrange(2)
        n = r.randrange(21)
        return [*leaf(), n, *(v for _ in range(n) for v in leaf())]
    raise ValueError(family)


class Oracle:
    """Reuse the mapped executable. Reset the CPU, stack and touched objects per case."""
    def __init__(self, exe):
        _, segs, imports = pe.load_pe(exe)
        self.mu = pe.fresh(segs, imports)
        self.context = self.mu.context_save()
        for addr in pe.NEW_FNS + pe.FREE_FNS:
            self.mu.hook_add(pe.UC_HOOK_CODE, self.allocator, begin=addr, end=addr)
        self.mu.hook_add(pe.UC_HOOK_CODE, self.draw, begin=pe.GAME_RAND, end=pe.GAME_RAND)

    def draw(self, mu, addr, size, user):
        self.draws.append(self.word(pe.SEED))

    def allocator(self, mu, addr, size, user):
        sp = mu.reg_read(pe.UC_X86_REG_ESP)
        if addr in pe.NEW_FNS:
            if self.word(sp + 4) != 12 or self.allocated:
                raise RuntimeError('unexpected allocation in node constructor')
            self.allocated = True
            mu.mem_write(pe.HEAP, bytes(12))
            mu.reg_write(pe.UC_X86_REG_EAX, pe.HEAP)
        else:
            mu.reg_write(pe.UC_X86_REG_EAX, 0)
        mu.reg_write(pe.UC_X86_REG_EIP, self.word(sp))
        mu.reg_write(pe.UC_X86_REG_ESP, sp + 4)

    def word(self, addr):
        return U32.unpack(self.mu.mem_read(addr, 4))[0]

    def put(self, addr, value):
        self.mu.mem_write(addr, U32.pack(value & 0xffffffff))

    def call(self, routine, this, *args):
        mu = self.mu
        mu.context_restore(self.context)
        sp = pe.STACK + pe.STACK_SIZE - 128
        mu.mem_write(sp - 4096, bytes(4224))
        mu.mem_write(pe.TEB, bytes(4))
        mu.mem_write(sp, struct.pack('<I' + 'I'*len(args), pe.SENTINEL, *args))
        mu.reg_write(pe.UC_X86_REG_ESP, sp)
        mu.reg_write(pe.UC_X86_REG_ECX, this)
        mu.emu_start(routine, pe.SENTINEL, count=500000)
        if mu.reg_read(pe.UC_X86_REG_EIP) != pe.SENTINEL:
            raise RuntimeError(f'{routine:x} did not return')
        return mu.reg_read(pe.UC_X86_REG_EAX) & 255

    def run(self, family, data):
        self.draws = []
        self.allocated = False
        self.put(pe.SEED, 1)
        out = getattr(self, family)(data)
        if family != 'diplomacy' and self.draws:
            raise RuntimeError('unexpected draws in ' + family)
        return out

    def diplomacy(self, a):
        seed, me = a[:2]
        self.put(pe.SEED, seed)
        self.put(0x7c0024, GAME)
        self.put(VT + 0x68, 0x6df6c0)
        for g in range(4):
            base = DATA + 4096*g
            self.mu.mem_write(base, bytes(4096))
            self.put(GAME + 0x1fc + 4*g, base)
            self.put(base, VT)
            self.put(base + 0xf8, g)
            self.mu.mem_write(base + 0x4bb, bytes(a[17+4*g:21+4*g]))
        base = DATA + 4096*me
        write = self.mu.mem_write
        write(base + 0x4b4, bytes(a[2:9]))
        write(base + 0x18, bytes(a[9:13]))
        write(base + 0x81e, bytes(a[13:17]))
        self.call(0x6dd950, base)
        return [self.word(pe.SEED), *(b for off in (0x18, 0x81e, 0x4bb, 0x4c3, 0x4c7)
                                    for b in self.mu.mem_read(base + off, 4))]

    def job(self, a):
        # Linked list of planning orders, job at DATA.
        n = a[0]
        buf = bytearray(64 + n * 64)
        U32.pack_into(buf, 8, DATA + 64)
        for i in range(n):
            off = 64 + i*64
            struct.pack_into('<II', buf, off, DATA + off + 16, DATA + off + 64 if i+1 < n else 0)
            buf[off+36:off+38] = bytes(a[1+2*i:3+2*i])
        self.mu.mem_write(DATA, bytes(buf))
        self.call(0x6d5ba0, trees.GANG, DATA)
        return list(struct.unpack('<hhH', self.mu.mem_read(DATA + 0x28, 6)))

    def hire(self, a):
        self.mu.mem_write(DATA, bytes(256))
        self.mu.mem_write(DATA + 0x80, bytes([a[1]]))
        self.mu.mem_write(DATA + 0xac, bytes(a[2:]))
        return [self.call(0x6f9f60, DATA, a[0])]

    def node(self, a):
        k, seq, count = a
        ptr, gang, tree = trees.NODE, trees.GANG, trees.TREE
        counter = gang + 0x394 + 4*k
        present = tree + 12 + k
        self.mu.mem_write(ptr, bytes(0x98))
        self.put(tree + 8, seq)
        self.put(counter, count)
        self.mu.mem_write(present, bytes(1))
        self.call(0x674590, ptr, k, gang, tree, 0)
        def values():
            return [struct.unpack('<i', self.mu.mem_read(counter, 4))[0], self.mu.mem_read(present, 1)[0]]
        out = [self.word(ptr + 28), self.word(tree + 8), *values(),
               int.from_bytes(self.mu.mem_read(ptr + 8, 8), 'little')]
        self.call(0x674840, ptr)
        return [*out, *values()]

    def tree(self, a):
        children = [(*a[i:i+3], []) for i in range(4, len(a), 3)]
        lines, root, nodes = trees.build((*a[:3], children))
        self.mu.mem_write(root, bytes(256 * len(nodes)))
        self.mu.mem_write(trees.TREE, bytes(256))
        self.mu.mem_write(trees.GANG, bytes(4096))
        for line in lines:
            _, addr, value, size = line.split()
            self.mu.mem_write(int(addr, 16), int(value, 16).to_bytes(int(size), 'little'))
        # treecases.build sets counts to one. Include duplicates here.
        for k, n in collections.Counter([a[0], *a[4::3]]).items():
            self.put(trees.GANG + 0x394 + 4*k, n)
        result = self.call(0x6773f0, root, 0)
        expanded, n = self.mu.mem_read(root + 0x44, 2)
        kept = [self.word(self.word(root + 0x48 + i*4) + 4) for i in range(n)]
        counts = struct.unpack('<61i', self.mu.mem_read(trees.GANG + 0x394, 244))
        present = self.mu.mem_read(trees.TREE + 12, 61)
        return [result, expanded, n, *kept, *(v for pair in zip(present, counts) for v in pair)]


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('port')
    cli.add_argument('--family', choices=FAMILIES)
    cli.add_argument('--start', type=int, default=0)
    cli.add_argument('--count', type=int, default=2048)
    args = cli.parse_args()
    if args.count <= 0 or args.start < 0:
        cli.error('supply a non-negative start and positive count')
    oracle = Oracle(os.environ['OPENGOC_GAME_EXE'])
    failures = 0
    for family in ([args.family] if args.family else FAMILIES):
        indices = range(args.start, args.start + args.count)
        cases = [generate(family, i) for i in indices]
        rows = ''.join(family + ' ' + ' '.join(map(str, a)) + '\n' for a in cases)
        result = subprocess.run([args.port], input=rows, text=True, capture_output=True)
        actual = result.stdout.splitlines()
        if result.returncode or len(actual) != args.count:
            print(result.stderr[-1500:], file=sys.stderr)
            raise SystemExit(f'port stopped in {family} after {len(actual)}/{args.count}')
        traces = [[] for _ in indices]
        ended = 0
        for line in result.stderr.splitlines():
            match = re.match(r'PORTDR week=(\d+) tick=0 n=(\d+) seed=([0-9a-f]+) ', line)
            end = re.fullmatch(r'PORTDR_END week=(\d+) tick=0 draws=(\d+) seed=([0-9a-f]+)', line)
            if match:
                if int(match[1]) != ended or int(match[2]) != len(traces[ended]):
                    raise SystemExit('out-of-order port RNG trace')
                traces[ended].append(int(match[3], 16))
            elif end:
                if (int(end[1]) != ended or int(end[2]) != len(traces[ended])
                        or int(end[3], 16) != int(actual[ended].split()[0])):
                    raise SystemExit('inconsistent port RNG trace')
                ended += 1
            else:
                print(line, file=sys.stderr)
        if family == 'diplomacy' and ended != args.count:
            raise SystemExit('incomplete port RNG trace')
        bad = draws = 0
        for index, case, row, trace in zip(indices, cases, actual, traces):
            expected = oracle.run(family, case)
            got = list(map(int, row.split()))
            draws += len(oracle.draws)
            if expected != got or oracle.draws != trace:
                if not bad:
                    label = 'field'
                    if oracle.draws != trace:
                        label, expected, got = 'RNG draw', oracle.draws, trace
                    field = next(i for i in range(max(len(got), len(expected)))
                                 if expected[i:i+1] != got[i:i+1])
                    print(f'first mismatch --family {family} --start {index} --count 1 '
                          f'{label} {field} original {expected[field:field+1]} port {got[field:field+1]}')
                bad += 1
        distinct = len(set(map(tuple, cases)))
        print(f'{family}: {args.count-bad}/{args.count} matched, {distinct} unique inputs, '
              f'{draws} original game RNG calls', flush=True)
        failures += bad
    return int(failures > 0)


if __name__ == '__main__':
    sys.exit(main())
