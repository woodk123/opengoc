# SPDX-License-Identifier: GPL-3.0-or-later
"""Probe loaded rival goals with the local original. Run with the game exe path.

Uses the private installation's first scenario in memory. No save, snapshot,
executable bytes or game records are written. The two fixed node addresses
are in the oracle's scratch pages, outside the allocator's heap.
"""
import argparse
from pathlib import Path
import struct

from unicorn.x86_const import UC_X86_REG_EAX, UC_X86_REG_EDI
from parity_starts import Original, pe_emu


def probe(exe):
    m = Original(exe, log=lambda *_: None)
    game = m.start_headless()
    m.require_success(0x450F80, game, m.alloc_str('Scenarios/Scene1.dat'))
    gangs = [m.u32(game + 0x1FC + 4 * i) for i in range(4)]
    us = gangs[1]
    orders = m.alloc(32)
    people = []
    first, second = 0x20010000, 0x21810000
    inputs = []
    m.watch(0x73AACE, lambda cpu: inputs.append(cpu.reg(UC_X86_REG_EDI)))
    m.watch(0x73AC36, lambda cpu: inputs.append(cpu.reg(UC_X86_REG_EDI)))

    def expand(kind, target, seed=1, node=first):
        inputs.clear()
        m.poke(node, bytes(0x98))
        m.poke(orders, bytes(32))
        m.w32(orders + 28, 1)
        m.call(0x674590, node, kind, us, us + 0x344, 0)
        m.poke(node + 8, bytes([target]))
        m.w32(node + 64, 9)
        m.w32(pe_emu.SEED, seed)
        m.call(0x6773F0, node, orders)
        result = m.reg(UC_X86_REG_EAX) & 255
        output = []
        link = m.u32(orders)
        while link:
            order = m.u32(link)
            person = m.u32(order + 32)
            output.append((*m.peek(order + 20, 2), struct.unpack('<hhBB', m.peek(order + 24, 6)),
                           people.index(person) if person else None, m.u32(order + 84)))
            link = m.u32(link + 4)
        if len(output) != m.u32(orders + 12) or m.divzero or m.text_missing or m.unhandled:
            raise RuntimeError('incomplete PE run')
        print(kind, target, seed, hex(node), result, m.u32(pe_emu.SEED),
              list(m.peek(node + 68, 2)), [hex(i) for i in inputs], output)
        return output

    # Target 14 makes child 29 return immediately. Isolate zero and one
    # eligible HQ, then compare two physical placements of the same node.
    m.poke(us + 0x4BB, bytes([1, 0, 1, 1]))
    expand(27, 14)
    expand(27, 15)  # Real exploration orders from the child.
    m.poke(us + 0x4BB, bytes([1, 0, 4, 1]))
    for seed in [1, 3, 4]:
        expand(27, 14, seed)
    m.poke(us + 0x4BB, bytes([1, 0, 4, 4]))
    a, b, again = (expand(27, 14, node=n) for n in (first, second, first))
    if a != again or a == b:
        raise RuntimeError('expected address-sensitive ranking')

    # Six synthetic marked people on three rival lists. Leave the acting
    # gang intact for its original manpower limit. No informer offers.
    m.poke(game + 0x144, bytes(16))
    for i in (0, 2, 3):
        for offset in (0x488, 0x48C, 0x13C, 0x15C, 0x1BC, 0xFC, 0x11C):
            m.w32(gangs[i] + offset, 0)
    prev = 0
    for i, skill in enumerate([20, 40, 10, 55, 33, 22]):
        gang = gangs[[0, 2, 3][i // 2]]
        p = m.alloc(0x220)
        people.append(p)
        m.w32(p, 0x781878)
        m.w32(p + 10, 0x1D)
        m.w32(p + 0x74, gang)
        m.w32(p + 0x80, 40)
        m.w32(p + 0x84, 0x200)
        m.poke(p + 0xAC, bytes([skill] * 10))
        m.poke(p + 0x3E, bytes([107, 47]))
        m.poke(p + 4, struct.pack('<hhBB', 30 + i, 50 + i, 10 + i, 20 + i))
        link = m.alloc(12)
        m.w32(link, p)
        m.w32(prev + 4 if i % 2 else gang + 0x13C, link)
        prev = link
    m.poke(us + 0x18, bytes([70, 0, 60, 0]))
    m.poke(us + 0x1C, bytes([30, 0, 30, 0]))
    expand(28, 2)
    m.poke(us + 0x4BB, bytes([4, 0, 1, 1]))
    expand(28, 1)
    for seed in [1, 4, 7]:
        expand(28, 2, seed)
    m.poke(people[0] + 0xA8, bytes([12]))
    expand(28, 2)
    for p in people[1:]:
        m.w32(p + 0x84, 0)
    expand(28, 2)
    m.poke(people[0] + 0xAC, bytes([40] * 10))
    expand(28, 2)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('exe', type=Path)
    probe(parser.parse_args().exe.resolve())
