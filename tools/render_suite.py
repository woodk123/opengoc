# SPDX-License-Identifier: GPL-3.0-or-later
r"""The render-comparison suite: the original's own drawing against the port's, frame by frame, from one manifest.

    python tools/render_compare.py --suite SUITE.txt [--only NAME,NAME] [--no-oracle] [--table OUT.md]

SUITE.txt is a small text file (keep it, and its work folder, outside the repo: it names the install and saves).

    game_dir = C:\...\<selected-folder>           # the install (read only)
    game_exe = C:\...\<selected-file>             # or set OPENGOC_GAME_EXE
    port_exe = C:\...\game.exe                     # default: target/release/game.exe
    work_dir = C:\...\work                         # snapshots, original surfaces, port frames, pictures
    save w10 | C:\...\w10.bin | C:/.../Saved Games/Week 10.012       # name | the unpacked save | the save the port loads
    frame street    w10-hq        w10 800                          # kind name save res [key=value ...]
    frame street    w10-flip      w10 800 at=100,50 flip=1 cut=1 ticks=100
    frame street-ui w10-client    w10 800                          # the port's real window: 792 x 551 client at (4, 45)
    frame plan      w10-plan      w10 800 at=300,200
    frame building  w10-bld-102-42 w10 800 at=102,42                # the building window of map tile X,Y

kinds: `organiser` (the Gang Organiser's page given as `page=NAME` (news graphs maps options lawyer gangs lieutenants), the whole
frame), `street` (the port's `--view street` snapshot, the street over the whole frame), `street-ui` (the street inside the
window client of the port's play-script frame; its scroll is found by a small search around the centred one: the port does
not print it), `plan` (the City Plan in the window client), `building` (the building window of a map tile: the port's
`--building X,Y`, the original's `Popup_add_location` window; compared over the window's client rect - frame + 4 / 21,
the client size the original's own window reports). keys: `at=X,Y` (the tile to centre on / the plan scroll / the
building window's tile), `flip=1`, `cut=1` (Remove Buildings: +0x984 = 0), `nocut=1` (key B off: +0x2534 = 0), `ticks=N` (game ticks run on both
sides first), `periodic=off` (street kinds: the original is drawn without the draw-time `Civilian_tick_periodic` 0x5D8160,
docs/decisions/render-oracle.md), `mask=x,y,w,h` (organiser kind: a rectangle left out of the comparison, `;`-separated for several - the card
portraits, which the original seeds from heap addresses so their garments cannot be reproduced; by design, see
docs/decisions/render-oracle.md "The card portraits are seeded from a heap pointer"), `mask=portrait` (building kind:
leave the portrait square (client 0, 24, 80, 80) out - the original's heads object is the snapshot's, so the face's
size / parts are the harness's; by design, not a gap).
`ui_scale=2` with `view_size=2560x1440` (or `3840x2160`): the port's hi-res UI scale (a port-only picture - the original
has no UI scale - for eyeballing and the length checks, not the pixel comparison). `res` is 640, 800 or 1024.

The saved-game load is the slow part. `work_dir/<save>.snap` keeps the loaded game for later runs.
Each street frame starts from that snapshot because drawing can change walkers. Output: one line per frame (pixels
compared, pixels differing, the sprite-call counts) and a markdown table (`--table`). Counts only: the pictures of the
frames that differ go to `work_dir/pics` for a person to look at, never into the repo.
"""
import os
import pathlib
import re
import subprocess
import sys

import numpy as np

import render_compare as rc

HEIGHT = {640: 480, 800: 600, 1024: 768}
# the organiser's page pairs (left, right) as `Organiser_set_pages` 0x414BA0 takes them (docs/systems/ui.md): the port's
# `--organiser` names. The right page must be the one the page's own entry (`Organiser_set_pages`'s tail: 0x6011B0 for
# the Lawyer page, 0x601020 for the Accountant page) sets for this save's staff, not a copy of the left page: the
# Lawyer page opens as (8, 2) with a lawyer, the Accountant page as (7, 2) with an accountant (accountant.rs / lawyer.rs),
# and the third round's (8, 8) / (7, 7) frames are the *without staff* page the game only shows for a gang without one
# (the `right=` option of a frame line overrides it, e.g. `right=7` for that page).
# the plan's overlay flags (the window `+0x1C8` word) and the port's `--overlay` names (`plan::Overlay::flag`)
OVERLAY_NAMES = {0x8: 'lieutenant',
                 0x10: 'land',
                 0x20: 'controlled',
                 0x40: 'events',
                 0x80: 'security',
                 0x100: 'types',
                 0x200: 'hostility',
                 0x400: 'crime',
                 0x800: 'territory'}
ORG_PAGES = {'news': (0xB, 0xB), 'graphs': (0xC, 0xC), 'maps': (2, 2), 'options': (0xD, 0xD), 'lawyer': (8, 2),
             'gangs': (0xE, 0xE), 'lieutenants': (3, 2), 'resources': (0xA, 0xA), 'accountant': (7, 2)}


class Frame:
    def __init__(self, kind, name, save, res, opts):
        self.kind, self.name, self.save, self.res, self.opts = kind, name, save, int(res), opts
        self.w, self.h = self.res, HEIGHT[self.res]
        self.ticks = int(opts.get('ticks', 0))
        self.result = None


def parse(path):
    cfg, saves, frames = {}, {}, []
    for raw in pathlib.Path(path).read_text().splitlines():
        line = raw.split('#')[0].strip()
        if not line:
            continue
        if line.startswith('frame '):
            f = line.split()[1:]
            frames.append(Frame(f[0], f[1], f[2], f[3], dict(x.split('=', 1) for x in f[4:])))
        elif line.startswith('save '):
            n, binp, port = [x.strip() for x in line[5:].split('|')]
            saves[n] = (binp, port)
        else:
            k, v = line.split('=', 1)
            cfg[k.strip()] = v.strip()
    return cfg, saves, frames


def run_port(exe, game_dir, args, env=None, cwd=None):
    e = dict(os.environ)
    e.update(env or {})
    select = ['--game-exe', e['OPENGOC_GAME_EXE']] if e.get('OPENGOC_GAME_EXE') else []
    p = subprocess.run([str(exe), '--game-dir', str(game_dir), *select, '--original-bugs', '--mute'] + [str(a) for a in args], capture_output=True,
                       text=True, cwd=cwd, env=e)
    return p.returncode, p.stdout + p.stderr


def port_args(fr, save_path, png):
    a = ['--save', save_path, '--res', fr.res, '--png', png]
    if 'ticks' in fr.opts:
        a += ['--ticks', fr.opts['ticks']]
    if fr.kind in ('street', 'street-ui'):
        if fr.kind == 'street':
            a += ['--view', 'street']
        if 'at' in fr.opts:
            a += ['--at', fr.opts['at']]
        if fr.opts.get('flip') == '1':
            a += ['--flip']
        if fr.opts.get('cut') == '1':
            a += ['--cut']
        if fr.opts.get('nocut') == '1':
            a += ['--no-cut']
    elif fr.kind == 'organiser':
        a += ['--organiser', fr.opts['page']]
    elif fr.kind == 'building':
        a += ['--building', fr.opts['at']]
    # a frame rendered at the hi-res view's UI scale (docs/design/hires-street.md "The UI scale"): a port-only
    # picture (the original has no UI scale), for eyeballing and length checks, not the pixel comparison
    if 'ui_scale' in fr.opts:
        a += ['--ui-scale', fr.opts['ui_scale']]
        if 'view_size' in fr.opts:
            a += ['--view-size', fr.opts['view_size']]
    else:
        a += ['--at', fr.opts.get('at', '0,0')]
        if 'overlay' in fr.opts:  # `plan` frames: the overlay flag as hex -> the port's overlay name
            a += ['--overlay', OVERLAY_NAMES.get(int(fr.opts['overlay'], 0), 'none')]
    return a


def client_of(fr):
    return 4, 45, fr.w - 8, fr.h - 49


def orig_origin(fr):
    """Where the client sits in the original's surface: the street draw is window-relative (0, 0), the plan is drawn at the
    window's place (4, 45)."""
    return (0, 0) if fr.kind == 'street-ui' else None


def run_suite(suite_path, only=None, no_oracle=False, table=None, repo=None):
    cfg, saves, frames = parse(suite_path)
    repo = pathlib.Path(repo or pathlib.Path(__file__).resolve().parent.parent)
    game = cfg['game_dir']
    original = cfg.get('game_exe') or os.environ.get('OPENGOC_GAME_EXE')
    if not original and not no_oracle:
        from pe_emu import selected_executable
        original = selected_executable(game)
    if not no_oracle and (not original or not pathlib.Path(original).is_file()):
        raise ValueError('select the original executable with game_exe or OPENGOC_GAME_EXE')
    port_env = {'OPENGOC_GAME_EXE': str(original)} if original else {}
    exe = cfg.get('port_exe') or str(repo / 'target' / 'release' / 'game.exe')
    work = pathlib.Path(cfg['work_dir'])
    for sub in ('port', 'orig', 'pics'):
        (work / sub).mkdir(parents=True, exist_ok=True)
    if only:
        frames = [f for f in frames if f.name in only]
        missing = only.difference(fr.name for fr in frames)
        if missing:
            raise ValueError(f'unknown frame names: {sorted(missing)}')
    if not frames:
        raise ValueError('no frames selected')
    org_res = sorted({f.res for f in frames if f.kind == 'organiser'})
    for res_ in org_res:  # the organiser frames are read through the book picture's palette (docs/ui-parity.md)
        pal = rc.organiser_palette(game, res_)
        gamepal = rc.load_palette(game)
        print('organiser %dx%d palette: %s, %d of 256 entries differ from game.pal, max delta %d' % (
            res_, HEIGHT[res_], rc.ORGANISER_BOOK.get(res_), int(np.any(pal != gamepal, axis=1).sum()),
            int(np.abs(pal.astype(int) - gamepal.astype(int)).max())))
    bases = {}  # (save, res, ticks, flip) -> the centred street's scroll, for the street-ui search
    plans = {}  # frame -> list of script lines for the original
    scripts = {}
    bld_rects = {}  # (save, name) -> the original's window frame rect (fx, fy, client w, client h), from its log
    for fr in frames:
        bin_path, save_path = saves[fr.save]
        png = work / 'port' / f'{fr.name}.png'
        draws = work / 'port' / f'{fr.name}.port'
        draws.unlink(missing_ok=True)
        if fr.kind == 'street-ui':
            # the play-script frame: the street window opened, then the picture
            script = work / 'port' / f'{fr.name}.script'
            script.write_text('street\npng %s\n' % png)
            args = ['--save', save_path, '--res', fr.res, '--png', work / 'port' / f'{fr.name}.dummy.png', '--script', script]
            if 'ticks' in fr.opts:
                args += ['--ticks', fr.opts['ticks']]
            if 'at' in fr.opts:
                args += ['--at', fr.opts['at']]
            rc_, out = run_port(exe, game, args, {**port_env, 'GOC_STREET_DRAWS': str(draws)})
            # the centred street's scroll at this view size: a `street` snapshot of the same state
            probe = work / 'port' / f'{fr.name}.probe.png'
            rc2, out2 = run_port(exe, game, ['--save', save_path, '--res', fr.res, '--png', probe, '--view', 'street']
                                 + (['--ticks', fr.opts['ticks']] if 'ticks' in fr.opts else []), port_env)
            if rc2:
                fr.result = {'error': f'port scroll probe exited with {rc2}'}
                continue
            m = re.search(r'scroll (-?\d+),(-?\d+)', out2)
        else:
            rc_, out = run_port(exe, game, port_args(fr, save_path, png), {**port_env, 'GOC_STREET_DRAWS': str(draws)})
            m = re.search(r'scroll (-?\d+),(-?\d+)', out)
        if rc_ or not png.exists() or (fr.kind not in ('plan', 'organiser', 'building') and not m):
            print(f'{fr.name}: the port made no picture ({out.strip().splitlines()[-1:] if out.strip() else rc_})')
            fr.result = {'error': 'no port picture'}
            continue
        flip = 1 if fr.opts.get('flip') == '1' else 0
        c2534 = 0 if fr.opts.get('nocut') == '1' else 1
        c984 = 0 if fr.opts.get('cut') == '1' else 1
        # one original run per save; the organiser frames of each screen size get a run of their own (a second
        # Organiser_open in one process reuses the first one's picture objects) and each building frame its own
        # (a third `Popups_add_location` of one run makes no window: measured, `-> 0 new window(s)`)
        # Every port screenshot starts a fresh process. In the original
        # 0x5C2C30 may change people's goals and advance the RNG, even
        # between two frames at the same tick. Do not carry those edits
        # over to a different screenshot or to a later tick prefix.
        key = fr.name if fr.kind in ('street', 'street-ui', 'building') else (fr.res if fr.kind == 'organiser' else None)
        lines = scripts.setdefault((fr.save, key), [])
        fr.orig_names = []
        if fr.kind == 'street':
            sx, sy = int(m.group(1)), int(m.group(2))
            body = f'street {fr.name} {sx} {sy} {fr.w} {fr.h} {flip} {c2534} {c984} 1'
            if fr.opts.get('periodic') == 'off':  # the original's draw without its draw-time Civilian_tick_periodic
                body = f'periodic off\n{body}\nperiodic on'
            lines.append((fr.ticks, fr.res, body))
            fr.orig_names = [fr.name]
        elif fr.kind == 'street-ui':
            x, y, cw, ch = client_of(fr)
            sx0, sy0 = int(m.group(1)), int(m.group(2))
            for i, (dx, dy) in enumerate((dx, dy) for dx in (0, 4, 8) for dy in range(21, 29)):
                nm = f'{fr.name}@{i}'
                lines.append((fr.ticks, fr.res, f'street {nm} {sx0 + dx} {sy0 + dy} {cw} {ch} {flip} {c2534} {c984} 1 {x} {y}'))
                fr.orig_names.append(nm)
        elif fr.kind == 'organiser':
            left, right = ORG_PAGES[fr.opts['page']]
            if 'right' in fr.opts:  # the right page of the pair, overriding the page's own entry
                right = int(fr.opts['right'], 0)
            # `ui=1`: the organiser the way the game opens it (`Window_open` 0x62CC00 type 0xD, then every window of
            # the list through its draw slot) -- a right page 2 / 4 is a City Plan / Rooftop *window* over the book
            # picture, which `Organiser_draw` alone never draws (docs/ui-parity.md, 2026-11-25 fourth round)
            kind = 'organiser-ui' if fr.opts.get('ui') == '1' else 'organiser'
            lines.append((fr.ticks, fr.res, f'{kind} {fr.name} {left} {right}'))
            fr.orig_names = [fr.name]
        elif fr.kind == 'building':
            tx, ty = (int(v) for v in fr.opts['at'].split(','))
            lines.append((fr.ticks, fr.res, f'building {fr.name} {tx} {ty}'))
            fr.orig_names = [fr.name]
        else:
            x, y, cw, ch = client_of(fr)
            sx, sy = (int(v) for v in fr.opts.get('at', '0,0').split(','))
            flag = int(fr.opts['overlay'], 0) if 'overlay' in fr.opts else 0
            lines.append((fr.ticks, fr.res, f'plan {fr.name} {x} {y} {cw} {ch} {sx} {sy}' + (f' {flag}' if flag else '')))
            fr.orig_names = [fr.name]
    # the original: one run per save
    for (save, org_res), lines in scripts.items():
        out_prefix = work / 'orig' / save
        script = work / 'orig' / f'{save}.{org_res or "all"}.script'
        order = sorted(range(len(lines)), key=lambda i: (lines[i][0], lines[i][1], i))
        text, cur_t, cur_r = [], 0, None
        for i in order:
            t, r, l = lines[i]
            if t != cur_t:
                text.append(f'ticks {t}')
                cur_t = t
            if r != cur_r:
                text.append(f'screen {r}x{HEIGHT[r]}')
                cur_r = r
            text.append(l)
        script.write_text('\n'.join(text) + '\n')
        if not no_oracle:
            cmd = [sys.executable, str(repo / 'tools' / 'oracle' / 'render_oracle.py'), '--game-exe', str(original), '--save', saves[save][0],
                   '--script', str(script), '--out', str(out_prefix), '--snapshot', str(work / f'{save}.snap')]
            p = subprocess.run(cmd, capture_output=True, text=True)
            (work / 'orig' / f'{save}.{org_res or "all"}.log').write_text(p.stdout + p.stderr)
            for m_ in re.finditer(r'^\s+(\S+): \d+ / \d+ back-buffer bytes non-zero, frame rect (-?\d+),(-?\d+) (\d+)x(\d+)',
                                  p.stdout, re.M):
                rect = tuple(int(v) for v in m_.groups()[1:])
                bld_rects[(save, m_.group(1))] = rect
                # a sidecar so a later --no-oracle run still knows the window's client rect
                (out_prefix.parent / f'{save}.{m_.group(1)}.rect').write_text(','.join(str(v) for v in rect))
            bad = [l for l in p.stdout.splitlines() if 'FAILED' in l or 'STOPPED' in l]
            print(f'original, save {save}{f" at {org_res}" if org_res else ""}: {len(text)} script lines, exit {p.returncode}' + (f', {bad[:2]}' if bad else ''))
            if p.returncode or bad:
                # A surface left by an earlier invocation is not a reference for this run.
                return 1
    # compare
    rows = []
    for fr in frames:
        if fr.result:
            continue
        w, h = fr.w, fr.h
        pic_dir = work / 'pics'
        port_png = work / 'port' / f'{fr.name}.png'
        draws = work / 'port' / f'{fr.name}.port'
        clock = (w - 104, h - 108, 104, 108)
        pal = rc.organiser_palette(game, fr.res) if fr.kind == 'organiser' else None
        # the building window's client: frame + (4, 21), the client size the original's own window reports in its log
        bld = None
        if fr.kind == 'building':
            rect = bld_rects.get((fr.save, fr.name))
            side = work / 'orig' / f'{fr.save}.{fr.name}.rect'
            if rect is None and side.exists():
                rect = tuple(int(v) for v in side.read_text().split(','))
            if rect is None:
                fr.result = {'error': 'the original made no window (no frame rect in its log)'}
                continue
            fx, fy, cw, ch = rect
            bld = ((fx + 4, fy + 21, cw, ch), w, h)
        best = None
        for nm in fr.orig_names:
            surf = work / 'orig' / f'{fr.save}.{nm}.surf'
            if not surf.exists():
                continue
            if fr.kind in ('street', 'organiser'):
                # `mask=x,y,w,h` (repeatable, comma-separated in the key): rectangles left out of the comparison -
                # the organiser frames use it for the card portraits, which the original seeds from heap addresses
                # (docs/decisions/render-oracle.md, twentieth round): by design, not a gap.
                keep = [tuple(int(v) for v in rect.split(',')) for rect in fr.opts.get('mask', '').split(';') if rect]
                r = rc.compare(game, surf, port_png, None, nm, None, keep, (w, h), palette=pal)
            elif fr.kind == 'building':
                (cx, cy, cw, ch), _, _ = bld
                keep = [(cx, cy + 24, 80, 80)] if fr.opts.get('mask') == 'portrait' else []
                r = rc.compare(game, surf, port_png, None, nm, (cx, cy, cw, ch), keep, (w, h), None, palette=pal)
            else:
                r = rc.compare(game, surf, port_png, None, nm, client_of(fr), [clock], (w, h), orig_origin(fr), palette=pal)
            if 'error' in r:
                best = best or (r, nm)
                continue
            if best is None or 'error' in best[0] or r['differing'] < best[0]['differing']:
                best = (r, nm)
        if best is None:
            fr.result = {'error': 'no original surface'}
            continue
        r, nm = best
        if 'error' not in r:
            if fr.kind == 'street-ui':
                r['scroll_candidate'] = nm.split('@')[1]
            calls = work / 'orig' / f'{fr.save}.{nm}.calls'
            if calls.exists() and draws.exists() and fr.kind in ('street', 'street-ui'):
                if fr.kind == 'street':
                    r['calls'] = rc.compare_calls(calls, draws, (w, h))
                else:
                    x, y, cw, ch = client_of(fr)
                    r['calls'] = rc.compare_calls(calls, draws, (cw, ch))
            if r['differing'] and pic_dir:
                if fr.kind == 'building':
                    (cx, cy, cw, ch), _, _ = bld
                    keep = [(cx, cy + 24, 80, 80)] if fr.opts.get('mask') == 'portrait' else []
                    rc.compare(game, work / 'orig' / f'{fr.save}.{nm}.surf', port_png, pic_dir, fr.name,
                               (cx, cy, cw, ch), keep, (w, h), None, palette=pal)
                else:
                    rc.compare(game, work / 'orig' / f'{fr.save}.{nm}.surf', port_png, pic_dir, fr.name,
                               None if fr.kind in ('street', 'organiser') else client_of(fr),
                               [] if fr.kind in ('street', 'organiser') else [clock], (w, h),
                               None if fr.kind in ('street', 'organiser') else orig_origin(fr), palette=pal)
        fr.result = r
    # report
    out = ['| Frame | Kind | Resolution | Ticks | Pixels compared | Pixels differing | Sprite calls: matched / port-only / original-only visible |',
           '|---|---|---|---:|---:|---:|---|']
    tc = td = n = 0
    for fr in frames:
        r = fr.result
        if 'error' in r:
            out.append(f'| {fr.name} | {fr.kind} | {fr.w}x{fr.h} | {fr.ticks} | - | - | {r["error"]} |')
            continue
        c = r.get('calls')
        cs = f"{c['matched']} / {c['port_only']} / {c['original_only_visible']}" if c else '-'
        out.append(f'| {fr.name} | {fr.kind} | {fr.w}x{fr.h} | {fr.ticks} | {r["compared"]} | {r["differing"]} | {cs} |')
        n += 1
        tc += r['compared']
        td += r['differing']
    out.append(f'| **{n} frame(s)** | | | | **{tc}** | **{td}** | |')
    text = '\n'.join(out)
    print(text)
    if table:
        pathlib.Path(table).write_text(text + '\n')
    return 0 if td == 0 and all('error' not in f.result for f in frames) else 1
