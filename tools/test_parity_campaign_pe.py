# SPDX-License-Identifier: GPL-3.0-or-later
from importlib.util import find_spec
from pathlib import Path
import struct
import tempfile
import unittest

from parity_replay import ReplayError, Schedule, events
from test_parity_replay import container, save, state


HAVE_UNICORN = find_spec('unicorn') is not None and find_spec('capstone') is not None
if HAVE_UNICORN:
    from parity_campaign_pe import Campaign, END, MAX_WEEK_TICKS, TIME, TICK, campaign, executable_ranges, week_jumps


class UnicornTraceTests(unittest.TestCase):
    def test_completion_required_only_after_all_scheduled_events(self):
        rows = ['loader: true seed=291', state('load'), state(), save('tick1.bin')]
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'original.log'
            self.write_trace(path, rows)
            with self.assertRaisesRegex(ReplayError, 'missing Unicorn completion'):
                list(events(path, path.parent, Schedule(points=(1,)), True))
            self.write_trace(path, [*rows, 'complete'])
            self.assertEqual(len(list(events(path, path.parent, Schedule(points=(1,)), True))), 3)
            self.write_trace(path, [*rows[:2], 'complete'])
            with self.assertRaisesRegex(ReplayError, 'incomplete transcript at street tick 1'):
                list(events(path, path.parent, Schedule(points=(1,)), True))

    def test_gating_and_terminal_failure_do_not_accept_unicorn_as_ghidra(self):
        rows = ['loader: true seed=291', state('load'), state(), save('tick1.bin'), 'complete']
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'original.log'
            self.write_trace(path, rows)
            with self.assertRaisesRegex(ReplayError, 'unexpected Unicorn reference'):
                list(events(path, path.parent, Schedule(points=(1,)), True, require_fbi53=True))
            with path.open('a') as log:
                log.write('ERROR UnicornParity> worker failed\n')
            with self.assertRaisesRegex(ReplayError, 'worker failed'):
                list(events(path, path.parent, Schedule(points=(1,)), True))

    @staticmethod
    def write_trace(path, rows):
        path.write_text(''.join(f'INFO  UnicornParity> {row}\n' for row in rows))


@unittest.skipUnless(HAVE_UNICORN, 'Unicorn and Capstone are required')
class CampaignTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.work = Path(temp.name)

    def test_repeated_saves_reclaim_only_a_freed_suffix(self):
        machine = Campaign.__new__(Campaign)
        machine.heap_next, machine.blocks = 0x40000000, {}
        memory = bytearray(4096)
        def write(addr, data):
            off = addr - 0x40000000
            memory[off:off + len(data)] = data
        machine.poke = write
        keep = machine.alloc(32)
        write(keep, b'live')
        def save(*args):
            buf = machine.alloc(256)
            write(buf, bytes([1]) * 256)
            machine._save_freed.add(buf)
            machine.saved = b'checkpoint'
        machine.require_success = save
        for _ in range(30):
            self.assertEqual(machine.save(0), b'checkpoint')
        self.assertEqual(memory[:4], b'live')
        self.assertLess(machine.heap_next - keep, 256)
        self.assertEqual(memory[-256:], bytes(256))
        self.assertEqual(memory[machine.heap_next - keep:machine.heap_next - keep + 256], bytes(256))

    def test_pe_header_and_jump_contract(self):
        path = self.work / 'original.exe'
        path.write_bytes(b'MZ')
        with self.assertRaisesRegex(ReplayError, 'incomplete PE headers'):
            executable_ranges(path)
        code = [(0x400000, 0x700000)]
        self.assertEqual(week_jumps(code, ['J65fa4a:65fa4f']), {0x65FA4A: 0x65FA4F})
        with self.assertRaisesRegex(ReplayError, 'invalid week-end jump'):
            week_jumps(code, ['J65fa4a:800000'])
        with self.assertRaisesRegex(ReplayError, 'invalid week-end jump'):
            week_jumps(code, ['J65fa4a:65fa4f', 'J65fa4a:65fa50'])

    def test_week_requests_speed_per_tick_and_saves_both_boundaries(self):
        machine = FakeCampaign()
        trace = []
        campaign(machine, machine.game, Schedule(weeks=1, speed=10), trace.append, self.work)
        self.assertEqual(machine.speeds, [10, 10])
        self.assertEqual(sorted(p.name for p in self.work.iterdir()), ['end1.bin', 'proc1.bin'])
        ops = [row.split()[1] for row in trace if row.startswith('replay ')]
        self.assertEqual(ops, ['load', '663ef0', '663ef0', '65fa00', '6686c0', '4f4c60', '57a260', '6d6860',
                               '6d6070', '6d6070', '6d6070'])
        ai = [target for op, target in machine.calls if op == 0x6D6070]
        self.assertEqual(ai, [0x3010, 0x3020, 0x3030])

    def test_natural_ending_saves_only_week_end_and_does_not_force_speed(self):
        machine = FakeCampaign(ending=5)
        trace = []
        campaign(machine, machine.game, Schedule(weeks=3), trace.append, self.work)
        self.assertEqual(trace[-1], 'replay ending 5')
        self.assertEqual(machine.speeds, [])
        self.assertEqual([p.name for p in self.work.iterdir()], ['end1.bin'])

    def test_clip_retains_checkpoint_prefix_on_later_save_failure(self):
        machine = FakeCampaign(fail_at=2)
        trace = []
        with self.assertRaisesRegex(ReplayError, 'late save failed'):
            campaign(machine, machine.game, Schedule(points=(1, 2)), trace.append, self.work)
        self.assertEqual([p.name for p in self.work.iterdir()], ['tick1.bin'])
        self.assertFalse(any('gamesave ' in row and 'tick2.bin' in row for row in trace))

    def test_checkpoint_cannot_overwrite_existing_bytes(self):
        path = self.work / 'tick1.bin'
        path.write_bytes(b'earlier evidence')
        machine = FakeCampaign()
        with self.assertRaisesRegex(ReplayError, 'checkpoint already exists'):
            campaign(machine, machine.game, Schedule(points=(1,)), lambda line: None, self.work)
        self.assertEqual(path.read_bytes(), b'earlier evidence')

    def test_zero_speed_stops_if_no_week_boundary(self):
        machine = FakeCampaign(boundary=MAX_WEEK_TICKS + 1)
        with self.assertRaisesRegex(ReplayError, 'no end-of-week flag'):
            campaign(machine, machine.game, Schedule(weeks=1), lambda line: None, self.work)
        self.assertEqual(machine.saves, 0)


class FakeCampaign:
    game = 0x1000
    rand_state = 1

    def __init__(self, ending=0, fail_at=None, boundary=2):
        self.memory = {self.game + 0x1FC + 4 * g: 0x3000 + 0x10 * g for g in range(4)}
        self.memory[self.game + 0x16D0] = ending
        self.calls = []
        self.speeds = []
        self.ticks = self.saves = 0
        self.fail_at = fail_at
        self.boundary = boundary

    def call(self, op, target):
        self.calls.append((op, target))
        if op == TICK:
            self.ticks += 1
            self.memory[target + TIME] = 300 * self.ticks
            self.memory[target + END] = int(self.ticks == self.boundary)

    def u32(self, addr):
        return self.memory.get(addr, 0)

    def peek(self, addr, length):
        return struct.pack('<I', self.u32(addr))[:length]

    def w32(self, addr, value):
        self.memory[addr] = value

    def poke(self, addr, data):
        if addr == self.game + 0x16D8:
            self.speeds.extend(data)

    def save(self, game):
        self.saves += 1
        if self.saves == self.fail_at:
            raise ReplayError('late save failed')
        return container()


if __name__ == '__main__':
    unittest.main()
