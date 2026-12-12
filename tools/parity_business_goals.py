# SPDX-License-Identifier: GPL-3.0-or-later
"""Check loaded goals 2, 16 and 17 with the original executable and one synthetic lot.

Set OPENGOC_GAME_EXE and run python tools/parity_business_goals.py with Unicorn
and Capstone installed. The corresponding port tests run with
cargo test -p sim --lib gang_ai_business_goals -- --include-ignored
and use Scene1 for the surrounding world.
"""
import os
from pathlib import Path
from struct import pack

from unicorn.x86_const import UC_X86_REG_EAX

from parity_campaign_pe import Campaign, pe_emu


def probe(exe, kind, ours, budget, result, order_kind, ty, remaining, seed, child,
          territory=True, present=False):
    m = Campaign(exe, b"", print)
    game, gang, block = m.alloc(0x8000), m.alloc(0x1000), m.alloc(128)
    m.w32(0x7C0024, game)
    m.poke(0x7C008C, bytes(1))
    m.w32(game, m.alloc(4))
    m.w32(m.u32(game), block)
    m.poke(game + 0x2C8, pack("<4I", 1, 1, 5, 5))
    m.w32(game + 0x200, gang)
    m.w32(gang, 0x781428)
    m.poke(gang + 10, bytes([0x1E]))
    m.w32(gang + 0x84, 1)
    m.poke(gang + 0xF8, bytes([1]))
    m.w32(gang + 0x348, gang)
    grid = m.alloc(1)
    m.poke(gang + 0x54C, pack("<4I", grid, 1, 1, 1))
    m.poke(grid, bytes([128 if territory else 0]))
    m.w32(gang + 0x518, budget)

    # Slot 6 is a closed kind-1 building. The surrounding streets have pavement
    # and all four door directions are enabled for look record zero.
    m.w32(game + 0x7BC, m.alloc(20))
    m.w32(game + 0x1220, 0x01010101)
    m.poke(block + 0x68, bytes([0x50]))
    for slot in range(25):
        tile = m.alloc(128)
        m.w32(block + 4 * slot, tile)
        x, y = divmod(slot, 5)
        inner = 1 <= x <= 3 and 1 <= y <= 3
        m.w32(tile, 0x7801B0 if inner else 0x782040)
        m.poke(tile + 4, bytes([x, y, 0, 1 if slot == 6 else 10 if inner else 0]))
        if slot == 6:
            lot = tile
            m.w32(lot + 0x28, 0x10)
            m.w32(lot + 0x2C, gang if ours else 0)
        elif not inner:
            m.poke(tile + 0x28, bytes([1]))

    # Land costs 600. The two legal types cost 200 and 400 after scaling.
    land, row = m.alloc(64), m.alloc(4)
    m.w32(game + 0x9F8, land)
    m.w32(land + 5 * 4, row)
    m.w32(row, 500)
    legal = m.alloc(150 * 0x84)
    m.w32(game + 0x9E0, legal)
    for index, base in [(3, 150), (139, 300)]:
        m.poke(legal + index * 0x84 + 0x40, bytes([1]))
        m.w32(legal + index * 0x84 + 0x6C, base)
    for order in (6, 9):
        m.poke(game + 0x16FC + 32 * order, bytes([1]))

    node, orders = m.alloc(0x98), m.alloc(32)
    m.w32(orders + 28, 1)
    m.call(0x674590, node, kind, gang, gang + 0x344, 0)
    m.poke(gang + 0x352, bytes([int(present or kind == 2), 1]))
    m.w32(pe_emu.SEED, 1)
    m.call(0x6773F0, node, orders)
    sub = m.u32(node + 0x48)
    actual = (m.reg(UC_X86_REG_EAX) & 255, m.u32(gang + 0x518), m.u32(pe_emu.SEED),
              m.u32(orders + 12), m.peek(node + 0x44, 2), m.u32(sub + 4) if sub else None,
              m.u32(lot + 0x2C) == gang)
    expected = (result, remaining & 0xffffffff, seed, int(bool(order_kind)),
                bytes([int(result != 0), int(child is not None)]), child, ours or order_kind == 6)
    if actual != expected or m.divzero or m.unhandled:
        raise RuntimeError(f"goal {kind}, budget {budget}: {actual} != {expected}")
    if order_kind:
        order = m.u32(m.u32(orders))
        if m.peek(order + 0x14, 2) != bytes([order_kind, 1]) or m.peek(order + 0x18, 6) != pack("<hhBB", 1, 1, 48, 48):
            raise RuntimeError("unexpected order or position")
        if order_kind == 9 and m.peek(order + 0x4C, 2) != bytes([3, ty]):
            raise RuntimeError("unexpected business type")


if __name__ == "__main__":
    exe = Path(os.environ["OPENGOC_GAME_EXE"])
    for case in [
        (16, False, 88, 0, 0, 0, 88, 2745024, None),
        (16, False, 89, 2, 6, 0, -511, 2745024, None),
        (2, False, 300, 1, 6, 0, -300, 2745024, 16),
        (2, True, 200, 0, 0, 0, 200, 3357800067, None),
        (2, True, 201, 2, 9, 3, 1, 3357800067, None),
        (2, True, 401, 2, 9, 139, 1, 3357800067, None),
        (17, True, 401, 1, 9, 139, 1, 3357800067, 2),
        (17, False, 401, 1, 6, 0, -199, 2745024, 2),
    ]:
        probe(exe, *case)
    for kind, present in [(2, False), (16, False), (17, False), (17, True)]:
        probe(exe, kind, False, 300, 0, 0, 0, 300, 1, None, False, present)
    print("Loaded business goals matched all 12 synthetic cases")
