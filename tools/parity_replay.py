# SPDX-License-Identifier: GPL-3.0-or-later
r"""Compare a live single-player replay starting from the same copied packed save.

Build with cargo build --release -p formats -p sim --example unpack_save --example week_from_save.
Use 'reference' with a private work directory, a local game installation and a copy of
the analysed Ghidra project. Supply the emulator's Emu.java and EmuJit.java via
--scripts and its look-record door table via --doors. Use the resulting reference
directory with 'check' to run a freshly compiled week_from_save example and compare.

  python tools/parity_replay.py reference --save COPIED_SAVE --game-exe GAME_EXE --work PRIVATE \
      --weeks 3 --speed 10 --ghidra GHIDRA --jdk21 JDK --project PROJECT_COPY \
      --project-name PROJECT --program PROGRAM --scripts EMU_SCRIPTS --doors DOORS --unpack UNPACK_SAVE
  python tools/parity_replay.py check --save COPIED_SAVE --game-exe GAME_EXE --work PRIVATE \
      --reference REFERENCE_DIRECTORY --port WEEK_FROM_SAVE

Use --weeks N --speed 10 to request speed 10 before every campaign tick, or
--speed 0 to leave speed under game control. --points 100,500 performs a street
clip under game speed control, saving at exactly those tick counts. The saves use
the running world and can change later ticks. A campaign saves after Week_end and
after gang processing, or stops at the saved Week_end if the game ends naturally.
Use 'spec' to inspect the schedule, or 'compare' to compare two existing logs and
their checkpoint directories without running either program. Include any separate
port diagnostics with --port-stderr.
"""

import argparse
from dataclasses import asdict, dataclass
import hashlib
from itertools import zip_longest
import json
import os
from pathlib import Path
import re
import shutil
import struct
import sys
import tempfile

from week_chain import run, short_path
from weeksavecase import JUMPS


ROOT = Path(__file__).resolve().parents[1]
ORACLE = ROOT / 'tools/oracle/EmuWeekSaveLoop.java'
SETUP = [('6686c0', 'g'), ('4f4c60', 'g+2a0*'), ('57a260', 'g+29c*')]
ORIGINAL_ARGS = ['trig', 'grids', 'fbi53', *JUMPS]
JAVA_OPTIONS = '-XX:-DontCompileHugeMethods -XX:ActiveProcessorCount=3'
EMULATOR_ENV = {'EMU_WSPRINTF': '1'}
STATE = re.compile(r'replay (\w+) seed=([\da-fA-F]{1,8}) crt=([\da-fA-F]{1,8}) time=(\d+) end=([01]) ids=(\d+)')
SAVE = re.compile(r'gamesave (.+) reached=(true|false) run=(true|false)(?: chunks=\[[\d, ]*\] seed=[\da-fA-F]{1,8})?')
G_SCRIPT = re.compile(r'^INFO\s+EmuWeekSaveLoop\.java> (.*?)\s+\(GhidraScript\)$')
U_SCRIPT = re.compile(r'^INFO\s+UnicornParity> (.*)$')
STATE_FIELDS = ('seed', 'CRT', 'time', 'end', 'ids')
ORIGINAL_GANGS = 4
SAVE_CHUNKS = set(range(26)) - {17}
FAN_MAGIC = b'GXFAN\x001\x00'


class ReplayError(ValueError):
    pass


@dataclass(frozen=True)
class Schedule:
    points: tuple = ()
    weeks: int = 0
    speed: int = 0
    gangs: int = ORIGINAL_GANGS

    def __post_init__(self):
        object.__setattr__(self, 'points', tuple(self.points))
        if self.gangs != ORIGINAL_GANGS:
            raise ReplayError('original single-player replays require four gang slots')
        if self.points:
            if self.weeks or self.speed or not 0 < self.points[0] <= self.points[-1] < 2**32:
                raise ReplayError('street clips require positive --points and use the game speed')
            if any(a >= b for a, b in zip(self.points, self.points[1:])):
                raise ReplayError('--points must be strictly increasing')
        elif not (0 < self.weeks < 2**32 and 0 <= self.speed <= 10):
            raise ReplayError('campaigns require positive --weeks and --speed from 0 to 10')

    def spec(self, checkpoints):
        lines = ['case live', 'nodraws', 'replay 1']

        def save(name):
            lines.append('gamesave ' + (checkpoints / name).as_posix())

        if self.points:
            last = 0
            for point in self.points:
                lines.extend('pre 663ef0 g' for _ in range(last, point))
                save(f'tick{point}.bin')
                last = point
        else:
            for week in range(1, self.weeks + 1):
                lines.extend([f'street {self.speed}', 'pre 65fa00 g'])
                save(f'end{week}.bin')
                lines.extend(['stopending', 'w g+944 g+16dc* 4', 'w g+16e8 0 4'])
                lines.extend(f'pre {op} {arg}' for op, arg in SETUP)
                lines.append('pre 6d6860 g+1fc*')
                lines.extend(f'pre 6d6070 g+{0x1fc + 4 * gang:x}*' for gang in range(1, self.gangs))
                save(f'proc{week}.bin')
        return '\n'.join(lines) + '\n'


def log_records(path, original, require_fbi53, partials, operation=lambda: 'unknown operation'):
    """Read protocol records and report emulator failures even after the last event."""
    loaded = False
    fbi53 = False
    source = None
    complete = False
    with path.open(encoding='utf-8', errors='replace') as log:
        for number, line in enumerate(log, 1):
            line = line.strip()
            if original:
                if re.match(r'^(ERROR|FATAL)\b', line):
                    raise ReplayError(f'{path}: {line}')
                script = G_SCRIPT.fullmatch(line)
                backend = 'Ghidra'
                if not script:
                    script = U_SCRIPT.fullmatch(line)
                    backend = 'Unicorn'
                if not script:
                    continue
                if (source is not None and source != backend) or (backend == 'Unicorn' and require_fbi53):
                    raise ReplayError(f'{path}: unexpected {backend} reference record')
                source = backend
                line = script[1]
                if complete:
                    raise ReplayError(f'{path}: unexpected record after completion: {line}')
                if source == 'Unicorn' and line == 'complete':
                    complete = True
                    continue
                fbi53 |= line == 'fbi53 active'
                if line.startswith('loader: '):
                    if loaded or not line.startswith('loader: true '):
                        raise ReplayError(f'{path}: unexpected loader result: {line}')
                    loaded = True
                if (re.match(r'^(error in case|unknown command|pre-call .* failed|read past|gamesave:)', line)
                        or re.search(r'\b(false|[1-9]\d* failed|divide by 0 .* skipped)\b', line)
                        and line.startswith(('constructor:', 'start-up call ', 'sprites:', 'heads:', 'cinit:', 'divide by 0 '))):
                    raise ReplayError(f'{path}: {line}')
            if line.startswith(('replay ', 'gamesave ')):
                if original and (not loaded or require_fbi53 and not fbi53):
                    raise ReplayError(f'{path}: missing successful loader or required fbi53 before replay')
                yield line
            elif not original and line.startswith(('partial ', 'stub counter ')):
                label = operation()
                if line.startswith('stub counter '):
                    # Cumulative counters are emitted just before a save. A counter identifies
                    # the first checkpoint that saw the gap, not the exact tick that reached it.
                    name, _, count = line[len('stub counter '):].rpartition(' ')
                    if not name or not re.fullmatch(r'[1-9]\d*', count):
                        raise ReplayError(f'{path}: invalid port stub counter at {label}: {line}')
                    key = ('stub counter', name)
                else:
                    key = ('partial', number, path)
                if key not in partials:
                    partials.add(key)
                    print(f'Partial port operation first reported at {label} in {path}, line {number}. {line}',
                          file=sys.stderr)
            elif not original and 'panicked at ' in line:
                raise ReplayError(f'{path}: incomplete port run: {line}')
    if source == 'Unicorn' and not complete:
        raise ReplayError(f'{path}: missing Unicorn completion record')


def events(log, checkpoints, schedule, original, require_fbi53=False, partials=None):
    """Check the operation sequence while labelling comparable states and save points."""
    operation = 'load'
    records = iter(log_records(log, original, require_fbi53, set() if partials is None else partials,
                               lambda: operation))

    def take(label):
        nonlocal operation
        operation = label
        line = next(records, None)
        if line is None:
            raise ReplayError(f'{log}: incomplete transcript at {label}')
        return line

    def state(label, op, line=None):
        if line is None:
            line = take(label)
        m = STATE.fullmatch(line)
        if not m or m[1] != op:
            raise ReplayError(f'{log}: expected {op} at {label}, got {line}')
        return (int(m[2], 16), int(m[3], 16), int(m[4]), int(m[5]), int(m[6]))

    def save(label, filename):
        line = take(label)
        m = SAVE.fullmatch(line)
        if not m or m[2] != 'true' or m[3] != 'true' or m[1].replace('\\', '/').split('/')[-1] != filename:
            raise ReplayError(f'{log}: expected successful {filename} at {label}, got {line}')
        return checkpoints / filename

    load = state('load', 'load')
    if load[3] != 0:
        raise ReplayError(f'{log}: replay starts with the end-of-week flag set')
    yield 'load', load
    tick = 0
    if schedule.points:
        ended = False
        for point in schedule.points:
            for tick in range(tick + 1, point + 1):
                label = f'street tick {tick} (663ef0)'
                if ended:
                    raise ReplayError(f'{log}: {label} follows the end of the week')
                values = state(label, '663ef0')
                ended = values[3] == 1
                yield label, values
            label = f'street tick {point} save'
            yield label, save(label, f'tick{point}.bin')
    else:
        for week in range(1, schedule.weeks + 1):
            label = f'week {week}'
            for local_tick in range(1, 25_001):
                tick += 1
                tick_label = f'{label}, tick {local_tick} (663ef0, total {tick})'
                values = state(tick_label, '663ef0')
                yield tick_label, values
                if values[3] == 1:
                    break
            else:
                raise ReplayError(f'{log}: no end-of-week flag after {tick_label}')
            yield f'{label} end (65fa00)', state(f'{label} end', '65fa00')
            yield f'{label} end save', save(f'{label} end save', f'end{week}.bin')
            line = take(f'{label} ending or processing')
            if line.startswith('replay ending '):
                ending = re.fullmatch(r'replay ending ([1-9]\d{0,2})', line)
                if not ending or int(ending[1]) > 255:
                    raise ReplayError(f'{log}: invalid ending at {label}: {line}')
                yield f'{label} ending', int(ending[1])
                break
            if original:
                # These operations are part of the port's human turn observation.
                state(f'{label} setup ({SETUP[0][0]})', SETUP[0][0], line)
                for op, _ in SETUP[1:]:
                    state(f'{label} setup ({op})', op)
                line = take(f'{label} human turn')
            setup = ', '.join(op for op, _ in SETUP)
            human = f'{label} setup ({setup}) through human gang 0 (6d6860)'
            yield human, state(human, '6d6860', line)
            for gang in range(1, schedule.gangs):
                gang_label = f'{label} AI gang {gang} (6d6070)'
                yield gang_label, state(gang_label, '6d6070')
            yield f'{label} processing save', save(f'{label} processing save', f'proc{week}.bin')
    extra = next(records, None)
    if extra is not None:
        raise ReplayError(f'{log}: unexpected event after replay: {extra}')


def container_chunks(path, data):
    if len(data) < 4:
        raise ReplayError(f'{path}: missing container header')
    count, = struct.unpack_from('<I', data)
    pos = 4
    chunks = {}
    if not 0 < count <= 256:
        raise ReplayError(f'{path}: invalid chunk count {count}')
    for _ in range(count):
        if pos + 9 > len(data):
            raise ReplayError(f'{path}: truncated chunk header at byte {pos:#x}')
        idx, _, length = struct.unpack_from('<BII', data, pos)
        end = pos + 9 + length
        if idx in chunks or end > len(data):
            raise ReplayError(f'{path}: duplicate or truncated chunk {idx}')
        chunks[idx] = memoryview(data)[pos + 9:end]
        pos = end
    if chunks.keys() != SAVE_CHUNKS or len(chunks[9]) <= 4:
        raise ReplayError(f'{path}: expected all original save chunks and four gang slots')
    return chunks, pos


def validate_container(path, data):
    _, pos = container_chunks(path, data)
    if pos != len(data):
        raise ReplayError(f'{path}: trailing bytes start at {pos:#x}')


def validate_input(path):
    data = path.read_bytes()
    chunks, pos = container_chunks(path, data)
    if data[pos:].startswith(FAN_MAGIC):
        raise ReplayError(f'{path}: expected an original save without a Fan block')
    # Chunk 6 begins with the local player's gang index, four colours and four AI flags.
    players = chunks[6]
    if len(players) < 9 or players[0] != 0 or players[5] != 0 or not all(players[6:9]):
        raise ReplayError(f'{path}: expected one human player in gang zero and three AI gangs')


def compare(original_log, original_saves, port_log, port_saves, schedule, port_status=0, port_stderr=None,
            diagnose_saves=False):
    state_count = save_count = byte_count = 0
    unequal = 0
    partials = set()
    if port_stderr is not None:
        for record in log_records(port_stderr, False, False, partials):
            raise ReplayError(f'{port_stderr}: unexpected transcript record: {record}')
    original = events(original_log, original_saves, schedule, True)
    port = events(port_log, port_saves, schedule, False, partials=partials)
    for a, b in zip_longest(original, port):
        if a is None or b is None or a[0] != b[0]:
            raise ReplayError(f'event mismatch: original {a[0] if a else "finished"}, port {b[0] if b else "finished"}')
        label, left = a
        right = b[1]
        if isinstance(left, Path):
            la, ra = left.read_bytes(), right.read_bytes()
            if la != ra:
                offset = next((i for i, (x, y) in enumerate(zip(la, ra)) if x != y), min(len(la), len(ra)))
                lbyte = f'{la[offset]:#04x}' if offset < len(la) else 'EOF'
                rbyte = f'{ra[offset]:#04x}' if offset < len(ra) else 'EOF'
                detail = (f'{label} ({left.name}): first differing raw byte {offset:#x}, '
                          f'original {lbyte} ({len(la)} bytes), port {rbyte} ({len(ra)} bytes)')
                if not diagnose_saves:
                    raise ReplayError(detail)
                print(detail, flush=True)
                validate_container(left, la)
                validate_container(right, ra)
                unequal += 1
                continue
            validate_container(left, la)
            save_count += 1
            byte_count += len(la)
        elif left != right:
            if isinstance(left, tuple):
                differences = []
                for i, (field, lv, rv) in enumerate(zip(STATE_FIELDS, left, right)):
                    if lv != rv:
                        fmt = '#010x' if i < 2 else 'd'
                        differences.append(f'{field} original {lv:{fmt}}, port {rv:{fmt}}')
                raise ReplayError(f'{label}: ' + '. '.join(differences))
            raise ReplayError(f'{label}: original {left}, port {right}')
        else:
            state_count += 1
    print(f'Matched live events {state_count}, raw save checkpoints {save_count}, bytes {byte_count:,}.', flush=True)
    if schedule.weeks:
        print('Setup is compared after the human gang turn. Intermediate original setup states have no port observation.')
    if unequal:
        raise ReplayError(f'{unequal} unequal save checkpoints out of {save_count + unequal}')
    if port_status:
        raise ReplayError(f'port exit code {port_status}. See {port_log}')
    if partials:
        raise ReplayError(f'port reported {len(partials)} partial operations')


def digest(path):
    with path.open('rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def digest_files(directory, files):
    return {f.relative_to(directory).as_posix(): digest(f) for f in sorted(files) if f.is_file()}


def copy_save(source, stage, expected):
    save = stage / 'input.011'
    shutil.copyfile(source, save)
    if digest(save) != expected:
        raise ReplayError(f'{source}: save changed while preparing the replay')
    return save


def game_inputs(save, exe):
    return {'save': digest(save), 'executable': digest(exe),
            'files': digest_files(exe.parent, (f for folder in ('Data', 'Graphics', 'Scenarios', 'Tutorials',
                                                              'Multiplayer Scenarios', 'Sound', 'Samples', 'Music', 'Video')
                                              for f in (exe.parent / folder).rglob('*')))}


def private_work(args):
    project = getattr(args, 'project', None)
    if any(args.work.is_relative_to(folder) for folder in (ROOT, args.game_exe.parent, project) if folder is not None):
        raise ReplayError('use a work directory outside the repository, game installation and project')
    args.work.mkdir(parents=True, exist_ok=True)


def checked_run(cmd, log, env=None, cwd=ROOT):
    status = run([str(arg) for arg in cmd], str(log), env=env, cwd=cwd)
    if status:
        raise ReplayError(f'exit code {status}. See {log}')


def load_manifest(directory):
    return json.loads((directory / 'manifest.json').read_text(encoding='utf-8'))


def emulator_env(java, inherited):
    env = {key: value for key, value in inherited.items()
           if not key.startswith('EMU_') and key not in ('_JAVA_OPTIONS', 'JDK_JAVA_OPTIONS')}
    env.update(EMULATOR_ENV, JAVA_HOME=str(java), JAVA_TOOL_OPTIONS=JAVA_OPTIONS,
               PATH=str(java / 'bin') + os.pathsep + env.get('PATH', ''))
    return env


def validate_reference(directory, manifest):
    if manifest.get('emulator_environment') != EMULATOR_ENV:
        raise ReplayError(f'{directory}: cache lacks required emulator settings. Regenerate the reference.')
    schedule = Schedule(**manifest['schedule'])
    expected = manifest['outputs']
    log = directory / 'original.log'
    container = directory / 'input.bin'
    if expected.get('original.log') != digest(log):
        raise ReplayError(f'{directory}: log differs from cached reference')
    if expected.get('input.bin') != digest(container):
        raise ReplayError(f'{directory}: unpacked input differs from cached reference')
    validate_input(container)
    checkpoints = directory / 'checkpoints'
    files = [log, container]
    for _, value in events(log, checkpoints, schedule, True, require_fbi53=True):
        if isinstance(value, Path):
            files.append(value)
    if set(files[2:]) != set(checkpoints.iterdir()):
        raise ReplayError(f'{directory}: missing or extra checkpoint files')
    if digest_files(directory, files) != expected:
        raise ReplayError(f'{directory}: checkpoints differ from cached reference')
    return schedule


def validate_cached(directory, key, game, schedule):
    manifest = load_manifest(directory)
    if (manifest.get('key') != key or manifest.get('game') != game
            or validate_reference(directory, manifest) != schedule):
        raise ReplayError(f'{directory}: cached inputs differ')


def reference(args):
    private_work(args)
    if args.project.is_relative_to(ROOT) or args.project.is_relative_to(args.game_exe.parent):
        raise ReplayError('use an external copy of the analysed Ghidra project')
    schedule = schedule_of(args)
    scripts = [ORACLE, args.scripts / 'Emu.java', args.scripts / 'EmuJit.java']
    project = args.project / f'{args.project_name}.gpr'
    repository = project.with_suffix('.rep')
    if (not args.project_name or any(c in args.project_name for c in '\\/:\r\n')
            or project.resolve().parent != args.project or repository.resolve().parent != args.project):
        raise ReplayError('use a project file name and project storage inside the external project directory')
    ghidra = args.ghidra
    launcher = ghidra / 'support' / ('analyzeHeadless.bat' if os.name == 'nt' else 'analyzeHeadless')
    java = args.jdk21
    inputs = {'schedule': asdict(schedule), 'game': game_inputs(args.save, args.game_exe),
              'spec': schedule.spec(Path('checkpoints')), 'program': args.program,
              'emulator_options': ORIGINAL_ARGS, 'emulator_environment': EMULATOR_ENV, 'java_options': JAVA_OPTIONS,
              'driver': digest(Path(__file__)), 'unpacker': digest(args.unpack),
              'doors': digest(args.doors), 'scripts': {s.name: digest(s) for s in scripts},
              'project': digest(project), 'project_data': digest_files(repository, (repository / 'idata').rglob('*')),
              'ghidra': digest_files(ghidra, (f for d in ('Ghidra', 'support') for f in (ghidra / d).rglob('*'))),
              'jdk': digest_files(java, (f for d in ('bin', 'lib', 'conf') for f in (java / d).rglob('*')))}
    key = hashlib.sha256(json.dumps(inputs, sort_keys=True).encode()).hexdigest()
    directory = args.work / key
    if directory.is_dir():
        validate_cached(directory, key, inputs['game'], schedule)
        print(f'Cached reference {directory}')
        return

    stage = Path(tempfile.mkdtemp(prefix='reference-', dir=args.work))
    print(f'Running original. Log {stage / "original.log"}', flush=True)
    checkpoints = stage / 'checkpoints'
    script_path = stage / 'scripts'
    checkpoints.mkdir()
    script_path.mkdir()
    for script in scripts:
        shutil.copyfile(script, script_path / script.name)
    spec = stage / 'original.spec'
    spec.write_text(schedule.spec(checkpoints), encoding='utf-8', newline='\n')
    container = stage / 'input.bin'
    save = copy_save(args.save, stage, inputs['game']['save'])
    checked_run([args.unpack, save, container], stage / 'unpack.log')
    validate_input(container)
    cmd = [launcher, args.project, args.project_name, '-process', args.program, '-noanalysis', '-readOnly',
           '-scriptPath', script_path, '-postScript', ORACLE.name, short_path(str(args.game_exe.parent)),
           container, spec, *ORIGINAL_ARGS, 'Y' + args.doors.as_posix()]
    log = stage / 'original.log'
    checked_run(cmd, log, emulator_env(java, os.environ), cwd=stage)
    files = [log, container]
    for _, value in events(log, checkpoints, schedule, True, require_fbi53=True):
        if isinstance(value, Path):
            validate_container(value, value.read_bytes())
            files.append(value)
    if set(files[2:]) != set(checkpoints.iterdir()):
        raise ReplayError(f'{stage}: missing or extra checkpoint files')
    manifest = {'key': key, 'game': inputs['game'], 'schedule': inputs['schedule'],
                'emulator_environment': inputs['emulator_environment'],
                'outputs': digest_files(stage, files)}
    (stage / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n', encoding='utf-8')
    try:
        stage.rename(directory)
    except OSError:
        if not directory.is_dir():
            raise
        validate_cached(directory, key, inputs['game'], schedule)
    print(f'Reference {directory}')


def check(args):
    private_work(args)
    manifest = load_manifest(args.reference)
    if manifest['game'] != game_inputs(args.save, args.game_exe):
        raise ReplayError('save or game files differ from the reference inputs')
    schedule = validate_reference(args.reference, manifest)
    stage = Path(tempfile.mkdtemp(prefix='port-', dir=args.work))
    checkpoints = stage / 'checkpoints'
    checkpoints.mkdir()
    save = copy_save(args.save, stage, manifest['game']['save'])
    env = {key: value for key, value in os.environ.items() if not key.startswith('NG_')}
    env.update(NG_KIND='replay', NG_SAVE=str(save), NG_OUT=str(checkpoints),
               OPENGOC_GAME_EXE=str(args.game_exe), OPENGOC_GAME_DIR=str(args.game_exe.parent))
    if schedule.points:
        env['NG_POINTS'] = ','.join(map(str, schedule.points))
    else:
        env.update(NG_SPEED=str(schedule.speed), NG_STEPS=str(schedule.weeks))
    log = stage / 'port.log'
    print(f'Running port. Log {log}', flush=True)
    status = run([str(args.port)], str(log), env=env, cwd=stage)
    compare(args.reference / 'original.log', args.reference / 'checkpoints', log, checkpoints, schedule, status)


def path_arg(value):
    return Path(value).resolve()


def schedule_options(parser):
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument('--points', help='comma-separated absolute tick counts for street clip saves')
    mode.add_argument('--weeks', type=int, default=0, help='number of complete weeks unless the game ends earlier')
    parser.add_argument('--speed', type=int, default=0, help='speed request before every campaign tick, or 0 for no request')
    parser.add_argument('--gangs', type=int, choices=[ORIGINAL_GANGS], default=ORIGINAL_GANGS,
                        help='the original single-player layout has four gang slots')


def schedule_of(args):
    return Schedule(tuple(map(int, args.points.split(','))) if args.points else (), args.weeks, args.speed, args.gangs)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    spec = commands.add_parser('spec', help='print the ordered original commands')
    spec.add_argument('--checkpoints', required=True, type=path_arg)
    schedule_options(spec)
    ref = commands.add_parser('reference', help='run or reuse an original reference')
    replay = commands.add_parser('check', help='run the port and compare with a complete cached reference')
    for command in (ref, replay):
        command.add_argument('--save', required=True, type=path_arg, help='copied packed save')
        command.add_argument('--game-exe', required=True, type=path_arg)
        command.add_argument('--work', required=True, type=path_arg, help='private scratch outside the repo and installation')
    schedule_options(ref)
    for flag in ('ghidra', 'project', 'scripts', 'doors', 'jdk21', 'unpack'):
        ref.add_argument('--' + flag, required=True, type=path_arg)
    ref.add_argument('--project-name', required=True, help='project file name without .gpr')
    ref.add_argument('--program', required=True, help='analysed program name in the project')
    replay.add_argument('--reference', required=True, type=path_arg)
    replay.add_argument('--port', required=True, type=path_arg, help='compiled week_from_save example')
    logs = commands.add_parser('compare', help='validate and compare existing logs and raw checkpoints')
    schedule_options(logs)
    for flag in ('original-log', 'original-saves', 'port-log', 'port-saves'):
        logs.add_argument('--' + flag, required=True, type=path_arg)
    logs.add_argument('--port-stderr', type=path_arg, help='diagnostics file if captured separately from the port log')
    logs.add_argument('--diagnose-saves', action='store_true',
                      help='after isolating a save difference, check the rest of the trace too. '
                           'Any unequal save still fails. Live divergence always stops comparison.')
    args = parser.parse_args(argv)
    try:
        if args.command == 'spec':
            print(schedule_of(args).spec(args.checkpoints), end='')
        elif args.command == 'reference':
            reference(args)
        elif args.command == 'check':
            check(args)
        else:
            compare(args.original_log, args.original_saves, args.port_log, args.port_saves, schedule_of(args),
                    port_stderr=args.port_stderr, diagnose_saves=args.diagnose_saves)
    except (ValueError, OSError, KeyError, TypeError) as e:
        print(f'Replay failed: {e}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
