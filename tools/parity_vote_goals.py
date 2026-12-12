# SPDX-License-Identifier: GPL-3.0-or-later
"""Exercise goals 51/52 in the original dispatch on synthetic lists and prices.

Set OPENGOC_GAME_EXE. Run python tools/parity_vote_goals.py and
cargo test -p sim --lib gang_ai_election_goals -- --include-ignored
to check the same cases in the port. Requires Unicorn and Capstone.
The equal-budget case enters the real Gain Money handler. Two additional
cases isolate the parent's reaction to a retained or failed child by
substituting that child's return at 0x695CE0. The deficit case uses the
installed first scenario to run Gain Money and Extort without substitution.
"""

import os
from pathlib import Path
from struct import pack

from unicorn.x86_const import UC_X86_REG_EAX, UC_X86_REG_ECX

from parity_campaign_pe import Campaign, pe_emu


def check(exe, kind, x, host, x2, host2, budget, pick, child=None, scene=False):
    m = Campaign(exe, b"", print)
    if scene:
        game = m.start_headless()
        m.require_success(0x450F80, game, m.alloc_str("Scenarios/Scene1.dat"))
        gang = m.u32(game + 0x200)
        m.poke(gang + 0x4B6, bytes(1))
        m.poke(gang + 0x350, bytes(61))
    else:
        game, gang = m.alloc(0x8000), m.alloc(0x1000)
        m.w32(0x7C0024, game)
        m.w32(game + 0x200, gang)
        m.poke(gang + 0xF8, bytes([1]))
        m.w32(gang + 0x348, gang)
    grid = m.alloc(160)
    m.poke(0x7C008C, bytes(1))
    m.poke(gang + 0x54C, pack("<4I", grid, 40, 32, 160))
    m.poke(grid, bytes([128]))  # block (0, 0)
    m.poke(gang + 0x4BA, bytes([1]))
    m.w32(gang + 0x518, budget)
    for address, value in [(0x9027AC, 255), (0x902AA0, 100), (0x90275C, 255), (0x902AC0, 200)]:
        m.w32(address, value)
    m.poke(game + 0x16FC + 0x20 * 17, bytes([3]))
    m.w32(0x79D59C, 700)

    targets = []
    for goal, slot, typ, vt, pos in [(51, 0x44, 0x23, 0x781748, 0xCC), (52, 4, 0x18, 0x77E5B8, 0x70)]:
        people = [(x, host), (x2, host2)] if goal == kind else [(50, 255)]
        # An ordinary resident must be skipped by goal 52.
        if goal == 52:
            people.insert(0, (50, 255))
        head = m.alloc(12 * len(people))
        m.poke(game + slot, pack("<4I", head, head + 12 * (len(people) - 1), 0, len(people)))
        for i, (px, hostility) in enumerate(people):
            p = m.alloc(0x200)
            link = head + 12 * i
            m.poke(link, pack("<3I", p, link + 12 if i + 1 < len(people) else 0, link - 12 if i else 0))
            m.w32(p, vt)
            resident = goal == 52 and i == 0
            m.poke(p + 10, bytes([0x10 if resident else typ]))
            m.poke(p + 0x19, bytes([hostility]))
            m.poke(p + pos, pack("<hhBB", px, 50, 12, 34))
            if goal == kind and not resident:
                targets.append(p)

    node, orders = m.alloc(0x98), m.alloc(32)
    m.w32(orders + 28, 1)
    m.call(0x674590, node, kind, gang, gang + 0x344, 0)
    m.w32(node + 0x40, 7)
    price = 328 if kind == 51 else 428
    children = []

    def money(cpu):
        n = cpu.reg(UC_X86_REG_ECX)
        children.append((cpu.u32(n + 4), cpu.u32(n + 8)))
        if child is not None:
            cpu.ret(4, child)

    m.hook(0x695CE0, money)
    m.w32(pe_emu.SEED, 1)
    m.call(0x6773F0, node, orders)
    paid = int(pick is not None)
    keep = int(child == 1 or scene)
    result = m.reg(UC_X86_REG_EAX) & 255
    actual = (result, m.u32(gang + 0x518), m.u32(orders + 12), m.u32(node + 0x2C), m.peek(node + 0x44, 3),
              m.u32(pe_emu.SEED), m.u32(0x79D59C), children)
    expected = (int(budget == price or keep), budget - paid * price, 10 if scene else paid, paid, bytes([keep, keep, 0]),
                555965476 if scene else 1, 721 if scene else 700 + paid, [(1, price)] if budget <= price else [])
    if actual != expected:
        raise RuntimeError(f"{kind}: {actual} != {expected}")
    if scene:
        goal = m.u32(node + 0x48)
        if m.peek(goal + 0x44, 3) != bytes([1, 1, 1]) or m.u32(m.u32(goal + 0x48) + 4) != 15:
            raise RuntimeError("Gain Money did not retain the Extort child")
        link = m.u32(orders)
        for _ in range(10):
            if not link or m.peek(m.u32(link) + 0x14, 2) != bytes([18, 1]):
                raise RuntimeError("expected a one-person Extort order")
            link = m.u32(link + 4)
    if paid:
        order = m.u32(m.u32(orders))
        actual = (m.peek(order + 0x14, 2), m.peek(order + 0x18, 6), m.u32(order + 0x20), m.u32(order + 0x24),
                  m.u32(order + 0x54), m.u32(order + 4), m.peek(order + 8, 4))
        expected = (bytes([17, 3]), pack("<hhBB", [x, x2][pick], 50, 12, 34), targets[pick], price,
                    7, m.u32(node + 0x1C), pack("<HH", 700, 700))
        if actual != expected:
            raise RuntimeError(f"{kind} order: {actual} != {expected}")


if __name__ == "__main__":
    exe = Path(os.environ["OPENGOC_GAME_EXE"])
    for kind, price in [(51, 328), (52, 428)]:
        for case in [(50, 192, 50, 0, 1000, None), (55, 200, 50, 0, 1000, None),
                     (54, 200, 50, 0, 1000, 0), (54, 255, 50, 200, 1000, 1),
                     (50, 200, 50, 255, 1000, 0), (50, 200, 50, 0, price + 1, 0),
                     (50, 200, 50, 0, price, None)]:
            check(exe, kind, *case)
        for child in (0, 1):
            check(exe, kind, 50, 200, 50, 0, price - 1, None, child)
        check(exe, kind, 50, 200, 50, 0, price - 1, None, scene=True)
        print(f"{kind}: 7 direct cases, 1 full deficit case and 2 child-result probes matched")
