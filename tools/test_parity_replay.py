# SPDX-License-Identifier: GPL-3.0-or-later
import contextlib
import io
from pathlib import Path
import struct
import tempfile
import unittest

from parity_replay import (ReplayError, Schedule, compare, copy_save, digest, emulator_env, events, validate_container,
                           validate_input, validate_reference)


def state(op='663ef0', seed='123', crt='1', time=30, end=0, ids=15):
    return f'replay {op} seed={seed} crt={crt} time={time} end={end} ids={ids}'


def save(name, run='true'):
    return f'gamesave path with spaces/{name} reached=true run={run}'


def container(payload=b'payload', flags=0, players=b'\x00\x00\x01\x02\x03\x00\x01\x01\x01', exclude=None):
    bodies = {18: payload, 6: players, 9: b'gang 3'}
    ids = [18] + [i for i in range(26) if i not in (17, 18, exclude)]
    return struct.pack('<I', len(ids)) + b''.join(struct.pack('<BII', i, flags if i == 18 else 0, len(bodies.get(i, b'')))
                                                + bodies.get(i, b'') for i in ids)


class ReplayTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.orig = Path(temp.name) / 'original'
        self.port = Path(temp.name) / 'port'
        self.orig.mkdir()
        self.port.mkdir()

    def logs(self, orig, port, files, fbi53=False):
        prefix = ['loader: true seed=291 heap=1000 game=2000']
        if fbi53:
            prefix.insert(0, 'fbi53 active')
        (self.orig / 'log').write_text(''.join(f'INFO  EmuWeekSaveLoop.java> {x} (GhidraScript)  \n'
                                             for x in [*prefix, *orig]))
        (self.port / 'log').write_text('\n'.join(port) + '\n')
        for name in files:
            for folder in self.orig, self.port:
                (folder / name).write_bytes(container())

    def compare(self, schedule):
        with contextlib.redirect_stdout(io.StringIO()) as output:
            compare(self.orig / 'log', self.orig, self.port / 'log', self.port, schedule)
        return output.getvalue()

    def test_spec_emits_exact_clip_schedule(self):
        self.assertEqual(Schedule(points=(1, 3)).spec(Path('save here')).splitlines(), [
            'case live', 'nodraws', 'replay 1', 'pre 663ef0 g', 'gamesave save here/tick1.bin',
            'pre 663ef0 g', 'pre 663ef0 g', 'gamesave save here/tick3.bin',
        ])

    def test_spec_emits_campaign_schedule(self):
        lines = Schedule(weeks=2, speed=10).spec(Path('out')).splitlines()
        self.assertEqual(lines[3:17], [
            'street 10', 'pre 65fa00 g', 'gamesave out/end1.bin', 'stopending', 'w g+944 g+16dc* 4',
            'w g+16e8 0 4', 'pre 6686c0 g', 'pre 4f4c60 g+2a0*', 'pre 57a260 g+29c*', 'pre 6d6860 g+1fc*',
            'pre 6d6070 g+200*', 'pre 6d6070 g+204*', 'pre 6d6070 g+208*', 'gamesave out/proc1.bin',
        ])
        self.assertEqual(lines[17:], [line.replace('1.bin', '2.bin') for line in lines[3:17]])

    def test_bad_schedules(self):
        for kwargs in ({'points': (2, 2)}, {'points': (1,), 'speed': 10}, {'weeks': 2, 'speed': 11}):
            with self.subTest(kwargs=kwargs), self.assertRaises(ReplayError):
                Schedule(**kwargs)

    def test_clip_requires_each_tick_and_each_save(self):
        lines = [state('load'), state(), save('tick1.bin'), state(time=60), save('tick2.bin')]
        self.logs(lines, lines, ['tick1.bin', 'tick2.bin'])
        self.assertIn('live events 3, raw save checkpoints 2', self.compare(Schedule(points=(1, 2))))

    def test_first_divergence_reports_fields_before_missing_checkpoint(self):
        lines = [state('load'), state(), state(time=60)]
        port = [*lines[:2], state(seed='124', crt='2', time=61, end=1, ids=16)]
        self.logs(lines, port, [])
        with self.assertRaisesRegex(ReplayError, r'street tick 2 .*seed original .*CRT original .*time .*end .*ids '):
            self.compare(Schedule(points=(2,)))

    def test_raw_compare_covers_chunk_header_and_reports_first_byte(self):
        lines = [state('load'), state(), save('tick1.bin')]
        self.logs(lines, lines, ['tick1.bin'])
        (self.port / 'tick1.bin').write_bytes(container(flags=2))
        with self.assertRaisesRegex(ReplayError, r'street tick 1 save .*raw byte 0x5, original 0x00 .*port 0x02'):
            self.compare(Schedule(points=(1,)))

    def test_diagnose_save_differences_still_fails_and_reports_each_one(self):
        lines = [state('load'), state(), save('tick1.bin'), state(time=60), save('tick2.bin')]
        self.logs(lines, lines, ['tick1.bin', 'tick2.bin'])
        for name in ['tick1.bin', 'tick2.bin']:
            (self.port / name).write_bytes(container(flags=1))
        output = io.StringIO()
        with contextlib.redirect_stdout(output), self.assertRaisesRegex(ReplayError, '2 unequal'):
            compare(self.orig / 'log', self.orig, self.port / 'log', self.port,
                    Schedule(points=(1, 2)), diagnose_saves=True)
        for name in ['tick1.bin', 'tick2.bin']:
            self.assertIn(name, output.getvalue())
        self.assertIn('live events 3, raw save checkpoints 0', output.getvalue())

    def test_raw_compare_covers_trailing_byte(self):
        lines = [state('load'), state(), save('tick1.bin')]
        self.logs(lines, lines, ['tick1.bin'])
        (self.port / 'tick1.bin').write_bytes(container() + b'\0')
        with self.assertRaisesRegex(ReplayError, rf'raw byte {len(container()):#x}, original EOF .*port 0x00'):
            self.compare(Schedule(points=(1,)))
        with self.assertRaisesRegex(ReplayError, 'trailing bytes'):
            validate_container(self.orig / 'tick1.bin', container() + b'\0')

    def test_truncated_transcripts_and_failed_saves(self):
        lines = [state('load'), state(), save('tick1.bin')]
        self.logs(lines, lines[:2], ['tick1.bin'])
        with self.assertRaisesRegex(ReplayError, 'incomplete transcript at street tick 1 save'):
            self.compare(Schedule(points=(1,)))
        self.logs(lines, [*lines[:2], save('tick1.bin', 'false')], ['tick1.bin'])
        with self.assertRaisesRegex(ReplayError, 'expected successful tick1.bin'):
            self.compare(Schedule(points=(1,)))

    def test_rejects_tail_errors_and_extra_events(self):
        lines = [state('load'), state(), save('tick1.bin')]
        for tail, expected in [(state(), 'unexpected event'), ('thread panicked at file.rs', 'incomplete port run')]:
            with self.subTest(tail=tail):
                self.logs(lines, [*lines, tail], ['tick1.bin'])
                with self.assertRaisesRegex(ReplayError, expected):
                    self.compare(Schedule(points=(1,)))
        self.logs(lines, lines, ['tick1.bin'])
        with (self.orig / 'log').open('a') as log:
            log.write('ERROR Script error in EmuWeekSaveLoop.java\n')
        with self.assertRaisesRegex(ReplayError, 'Script error'):
            self.compare(Schedule(points=(1,)))

    def test_new_references_require_fbi_mode(self):
        path = self.orig / 'log'
        lines = [state('load'), state(), save('tick1.bin')]
        schedule = Schedule(points=(1,))
        self.logs(lines, lines, ['tick1.bin'])
        with self.assertRaisesRegex(ReplayError, 'required fbi53'):
            list(events(path, self.orig, schedule, True, require_fbi53=True))
        self.logs(lines, lines, ['tick1.bin'], fbi53=True)
        self.assertEqual(len(list(events(path, self.orig, schedule, True, require_fbi53=True))), 3)

    def test_week_setup_interval_and_ai_gang_labels(self):
        prefix = [state('load'), state(end=1), state('65fa00', end=1), save('end1.bin')]
        suffix = [state('6d6860'), state('6d6070'), state('6d6070'), state('6d6070'), save('proc1.bin')]
        setup = [state('6686c0'), state('4f4c60'), state('57a260')]
        schedule = Schedule(weeks=1)
        self.logs(prefix + setup + suffix, prefix + suffix, ['end1.bin', 'proc1.bin'])
        self.assertIn('live events 7, raw save checkpoints 2', self.compare(schedule))
        self.logs(prefix + setup + suffix, prefix + [state('6d6860', ids=16), *suffix[1:]], ['end1.bin', 'proc1.bin'])
        with self.assertRaisesRegex(ReplayError, r'week 1 setup \(6686c0, 4f4c60, 57a260\) through human gang 0'):
            self.compare(schedule)
        self.logs(prefix + setup + suffix, prefix + [*suffix[:2], state('6d6070', time=35), *suffix[3:]],
                  ['end1.bin', 'proc1.bin'])
        with self.assertRaisesRegex(ReplayError, r'week 1 AI gang 2'):
            self.compare(schedule)

    def test_natural_ending_requires_matching_code_after_end_save(self):
        lines = [state('load'), state(end=1), state('65fa00', end=1), save('end1.bin'), 'replay ending 2']
        self.logs(lines, lines, ['end1.bin'])
        schedule = Schedule(weeks=100, speed=10)
        self.assertIn('live events 4, raw save checkpoints 1', self.compare(schedule))
        self.logs(lines, [*lines[:-1], 'replay ending 3'], ['end1.bin'])
        with self.assertRaisesRegex(ReplayError, 'week 1 ending: original 2, port 3'):
            self.compare(schedule)

    def test_nonzero_port_status_fails_even_with_matching_output(self):
        lines = [state('load'), state(), save('tick1.bin')]
        self.logs(lines, lines, ['tick1.bin'])
        with contextlib.redirect_stdout(io.StringIO()), self.assertRaisesRegex(ReplayError, 'port exit code 1'):
            compare(self.orig / 'log', self.orig, self.port / 'log', self.port, Schedule(points=(1,)), port_status=1)

    def test_partial_notices_report_after_comparing_matching_records(self):
        lines = [state('load'), state(), save('tick1.bin')]
        output, errors = io.StringIO(), io.StringIO()
        self.logs(lines, [lines[0], 'partial 0x1 None Foo', *lines[1:]], ['tick1.bin'])
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(errors):
            with self.assertRaisesRegex(ReplayError, 'port reported 1 partial operations'):
                compare(self.orig / 'log', self.orig, self.port / 'log', self.port, Schedule(points=(1,)))
        self.assertIn('live events 2, raw save checkpoints 1', output.getvalue())
        self.assertIn('partial 0x1 None Foo', errors.getvalue())

    def test_partial_notice_does_not_hide_later_state_mismatch(self):
        lines = [state('load'), state(), save('tick1.bin')]
        self.logs(lines, [lines[0], state(seed='122'), lines[2]], ['tick1.bin'])
        stderr = self.port / 'stderr'
        stderr.write_text('partial 0x1 None Foo\n')
        with contextlib.redirect_stderr(io.StringIO()) as errors:
            with self.assertRaisesRegex(ReplayError, r'street tick 1 .*seed original'):
                compare(self.orig / 'log', self.orig, self.port / 'log', self.port, Schedule(points=(1,)),
                        port_stderr=stderr)
        self.assertIn('partial 0x1 None Foo', errors.getvalue())

    def test_reference_hashes_are_checked(self):
        lines = [state('load'), state(), save('tick1.bin')]
        self.logs(lines, lines, ['tick1.bin'], fbi53=True)
        (self.orig / 'log').rename(self.orig / 'original.log')
        (self.orig / 'checkpoints').mkdir()
        checkpoint = self.orig / 'checkpoints' / 'tick1.bin'
        (self.orig / 'tick1.bin').rename(checkpoint)
        unpacked = self.orig / 'input.bin'
        unpacked.write_bytes(container())
        manifest = {'schedule': {'points': [1]},
                    'outputs': {'original.log': digest(self.orig / 'original.log'),
                                'input.bin': digest(unpacked),
                                'checkpoints/tick1.bin': digest(checkpoint)}}
        with self.assertRaisesRegex(ReplayError, 'cache lacks required emulator settings'):
            validate_reference(self.orig, manifest)
        manifest['emulator_environment'] = {'EMU_WSPRINTF': '1'}
        self.assertEqual(validate_reference(self.orig, manifest), Schedule(points=(1,)))
        unpacked.write_bytes(container(b'changed input'))
        with self.assertRaisesRegex(ReplayError, 'unpacked input differs from cached reference'):
            validate_reference(self.orig, manifest)
        unpacked.write_bytes(container())
        extra = checkpoint.with_name('tick2.bin')
        extra.write_bytes(container())
        with self.assertRaisesRegex(ReplayError, 'missing or extra checkpoint files'):
            validate_reference(self.orig, manifest)
        extra.unlink()
        checkpoint.write_bytes(container(b'changed'))
        with self.assertRaisesRegex(ReplayError, 'checkpoints differ from cached reference'):
            validate_reference(self.orig, manifest)

    def test_original_save_and_schedule_require_four_slots_and_one_human(self):
        for schedule in ({'weeks': 1, 'gangs': 3}, {'points': (1,), 'gangs': 2}):
            with self.subTest(schedule=schedule), self.assertRaisesRegex(ReplayError, 'require four gang slots'):
                Schedule(**schedule)
        path = self.orig / 'input.bin'
        path.write_bytes(container() + b'\xff')
        validate_input(path)  # Original packed files can contain Huffman padding.
        path.write_bytes(container(exclude=8))
        with self.assertRaisesRegex(ReplayError, 'expected all original save chunks and four gang slots'):
            validate_input(path)
        path.write_bytes(container() + b'GXFAN\x001\x00' + b'\x00' * 4)
        with self.assertRaisesRegex(ReplayError, 'without a Fan block'):
            validate_input(path)
        path.write_bytes(container(players=b'\x00\x00\x01\x02\x03\x00\x01\x00\x01'))
        with self.assertRaisesRegex(ReplayError, 'one human player'):
            validate_input(path)

    def test_stub_counter_reports_first_checkpoint_and_preserves_comparison(self):
        lines = [state('load'), state(), save('tick1.bin'), state(time=60), save('tick2.bin')]
        stub = 'stub counter this is a named stub '
        self.logs(lines, [*lines[:2], stub + '1', *lines[2:4], stub + '2', lines[-1]], ['tick1.bin', 'tick2.bin'])
        errors, output = io.StringIO(), io.StringIO()
        with contextlib.redirect_stderr(errors), contextlib.redirect_stdout(output):
            with self.assertRaisesRegex(ReplayError, 'port reported 1 partial operations'):
                compare(self.orig / 'log', self.orig, self.port / 'log', self.port, Schedule(points=(1, 2)))
        self.assertIn('live events 3, raw save checkpoints 2', output.getvalue())
        self.assertIn('first reported at street tick 1 save', errors.getvalue())
        self.assertIn(stub + '1', errors.getvalue())
        self.assertNotIn(stub + '2', errors.getvalue())

    def test_packed_input_snapshot_must_match_the_cache_key(self):
        source = self.orig / 'source.dat'
        source.write_bytes(b'old save bytes')
        original_hash = digest(source)
        source.write_bytes(b'new save bytes')
        with self.assertRaisesRegex(ReplayError, 'save changed while preparing the replay'):
            copy_save(source, self.port, original_hash)
        copy = copy_save(source, self.port, digest(source))
        self.assertEqual(copy.read_bytes(), b'new save bytes')

    def test_emulator_enables_message_formatting_and_clears_ambient_overrides(self):
        env = emulator_env(self.orig, {'EMU_WSPRINTF': '0', 'EMU_TLS': '1', 'EMU_JIT_OFF': '1',
                                       '_JAVA_OPTIONS': 'flags'})
        self.assertEqual(env['EMU_WSPRINTF'], '1')
        self.assertFalse(env.keys() & {'EMU_TLS', 'EMU_JIT_OFF', '_JAVA_OPTIONS'})


if __name__ == '__main__':
    unittest.main()
