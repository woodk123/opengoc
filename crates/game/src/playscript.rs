// SPDX-License-Identifier: GPL-3.0-or-later
//! `--script FILE` (headless, with `--png OUT`): a played stretch of the game as a list of steps, one per line, run
//! after the other `--png` options (run 33 piece D play-test). Each step works on the frame drawn before it, as the
//! window loop does; `#` starts a comment.
//!
//! | Step | Does |
//! |------|------|
//! | `click X,Y` / `click X,Y>X2,Y2` / `dbl X,Y` / `ctrl X,Y` / `rclick X,Y` | a left press + release (a drag to X2,Y2; a double click; with Ctrl), a right click |
//! | `rdrag X,Y>X2,Y2` | a right-button drag (the organiser's Rooftop window scrolls) |
//! | `key VK[,VK…]` | keys (hex `0x0D` or decimal) as the window loop: Enter, Esc, O, 1..8, E, P, Insert, Home, `/`, Space (the organiser's map swap), J (Lieutenant's Area with its list window), the open clipboard's keys; in the organiser its hot keys (F1..F8, 1..8, C / H / V / W, `0x1004C` / `0x10053` / `0x10051` = Ctrl+L / S / Q) |
//! | `type TEXT` | characters to the organiser (`<` = Backspace) |
//! | `ticks N` / `week` / `skip` | N game ticks (as the window loop: not while the organiser or a pick is open) / ticks until the week ends (a closing organiser, e.g. the autosave box after the streets button, gets up to 60 frames first) / the clock to just before the week's end |
//! | `ok` | OK on the week-end box (the organiser opens) |
//! | `org PAGE` / `buttons [FILTER]` / `press FILTER` | the organiser on a page / its clickable areas of the last frame / a click on the first whose name contains FILTER |
//! | `pick N` / `pick near` | the job card's map pick: the map window centred on its N-th selectable tile (`near`: the one nearest the lieutenant), a press there (a drag over it in the territory modes) |
//! | `street` / `plan` / `lt N` / `target ID|near` / `popup ID` / `hover X,Y` | as the `--in-street`, `--select-lieutenant`, `--target-hood`, `--popup`, `--hover` options |
//! | `hudselect ID` | headless mod-layout aid: select an existing person and show the original order column docked, without changing the world (requires Bottom HUD) |
//! | `popmove X,Y` | the last person window moved to X,Y |
//! | `png FILE` / `status` | the frame to a file / a status line (week, cash, open windows, the organiser's message box, title text) |
//! | `wait MS` | the front end's frame clock `Ui::ms` on by MS (each step adds 100 ms, a tick 30 ms): notices expire |
//! | `frames N` | N frames: the organiser's update states (organiser/confirm.rs) step N times, the frame drawn each time |
//!
//! Every step is one frame: it starts with one organiser update (`main::org_frame`), so the work a Yes leaves
//! (the regenerating box, the saving box, a load) runs a step or two later, as in the original.
//! | `news` | the newspaper of the last organiser opening (`Session::paper`) as text: headline, sub-headline, every item |
//! | `plans` | the player's lieutenants' plan lists (kind, men, flags, money, place, area cells, target) |
//! | `answer N` / `boxinfo` | a click on button N of the top organiser message box (0 = Yes / OK, 1 = No) / the open already-running box's place, controller and its gang |
//! | `drag X,Y>X2,Y2` | a left press, the held mouse moved in 2-pixel steps with a frame drawn at each (the organiser's Volume knobs follow the mouse only while it is on them), the release |
//! | `hold X,Y>X2,Y2` / `up X,Y` | `drag` without the release (the button stays down: a `png` shows the Resources page's dragged item) / the release |
//! | `sound` | the sound settings (prefs.rs: volumes, mutes, CD player, Advanced Options) and the registry values they would be stored as; the panels' requests to the sound device are printed after each step (`RestartMusic` advances the CD player as `CD_next_track(1)` does) |
//! | `wheel X,Y N` | the mouse wheel N notches (> 0 in, < 0 out) at X,Y over the street view's map: the Fan street zoom, or the mod layer's when an enabled mod wants the wheel, as the window loop (run 81 h fuzz; the registry is not written) |
//! | `modclick X,Y` / `moddrag X,Y>X2,Y2` | a left press (a drag in 4-pixel steps, then the release) through the mod layer's pointer path, as the window loop feeds it (the minimap's panel) |
//! | `reload` | the save -> reload check (`crate::reload_check`; loads without `after_game_load` as the soaks do, because the loader's draws move the seed) on the running world as the organiser's Save writes it (`World::game_save` on a copy): prints `reload ok` or `RELOAD FAIL` |

use crate::gfx::{Art, Frame};
use crate::plan::Marker;
use crate::session::Session;
use crate::{click, close_box, pair, release, render_live as render, street_balloons, Ui};
use formats::GameDir;

// The save -> reload check of the play-script `reload` command. It lives at `src/reload_check.rs` (not only in the
// soak tests) so the command needs no test fixture to build; the soaks keep their own copy of the same check.
#[path = "reload_check.rs"]
mod reload_check;

/// `reload`: [`reload_check::check`] on a copy of the world after the organiser Save's reference fix-up
/// (`World::game_save`), loaded as the soaks load (`World::from_save` without `after_game_load`, whose loader draws
/// move the chunk-2 seed the check compares).
pub(crate) fn reload(g: &GameDir, s: &Session) -> Result<String, String> {
    let raw = s.raw.clone();
    let tables = formats::tables::Tables::load(g).map_err(|e| format!("tables: {e}"))?;
    let (assets, _) = crate::session::load_assets(g)?;
    let mut w = s.world.clone();
    sim::fix_refs::week_fix_references(&mut w);
    let load = |p: formats::save::Save| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            sim::world::World::from_save(p, tables.clone()).with_assets(assets.clone())
        }))
        .map_err(|_| "World::from_save panicked on the written save".to_string())
    };
    let r = reload_check::check(&w, &raw, &load)?;
    let mut m = format!("{} dropped reference(s), {} unresolved, {} GW5 entr(y/ies), {} GW13 entr(y/ies), {} GX12 entr(y/ies)", r.drops, r.unresolved, r.gw5, r.gw13, r.gx12);
    // run 82 h: which references were dropped (as the soaks' SOAK_DROPS list)
    if r.drops > 0 {
        let (s1, s2) = (w.to_save(raw.clone()), r.world.to_save(raw.clone()));
        for d in reload_check::list_drops(&s1.refs, &s2.refs) {
            m.push_str("\n      ");
            m.push_str(&d.replace('\n', "\n      "));
        }
    }
    Ok(m)
}

fn keys(v: &str) -> Vec<u32> {
    v.split(',').filter_map(|v| v.trim().strip_prefix("0x").map_or_else(|| v.trim().parse().ok(), |h| u32::from_str_radix(h, 16).ok())).collect()
}

/// One frame of the window loop's simulation: a tick unless paused / organiser / pick (main.rs).
fn tick(s: &mut Session, ui: &mut Ui, marks: &mut Vec<Marker>) -> bool {
    if ui.paused || ui.organiser.is_some() || ui.picking.is_some() || s.week_box.is_some() {
        return false;
    }
    // the organiser closed (by the streets button or some other way): the week-processing box first (weekproc.rs),
    // one step a tick as the window loop gives it one a frame; the clock waits until it closes
    if ui.week_proc.is_some() || s.processing_due {
        crate::open_week_proc(s, ui);
        if crate::org_frame(s, ui) {
            *marks = crate::plan::markers(&s.world);
        }
        return false;
    }
    if s.tick_with(|w| ui.persons.close_all(w)) {
        ui.message = "Weekly turn done".into();
        ui.orders.clear(&mut s.world);
        ui.orders.col.close();
        *marks = crate::plan::markers(&s.world);
        return true;
    }
    false
}

/// `stallmon <ticks>` (run 58 a's stall monitor, run 60 b): every 500 ticks of `ticks` / `week`, each hood-base person
/// with a route whose position (tile and sub-tile) and route (order `+0x10`, first step kind, step count) did not
/// change for `<ticks>` ticks is printed once ("STALL ..."); bosses' guards (kind 0x1E), gang 15, an empty order
/// with no steps and the sub-tile (48, 48) (inside a building) are skipped.
#[derive(Default)]
struct StallMon {
    after: u32,
    ticks: u32,
    seen: std::collections::HashMap<usize, (u64, u32, bool)>,
    /// `lanecheck`: tile -> vehicles with a slot on it, last tick; the stale tiles already reported
    lanes: bool,
    holders: std::collections::HashMap<(i32, i32), Vec<usize>>,
    stale: std::collections::HashSet<(i32, i32)>,
    /// `vstallmon <ticks>` (run 61 a): vehicles whose tile and sub-tile did not change for <ticks>
    vafter: u32,
    vseen: std::collections::HashMap<usize, (u64, u32, bool)>,
    /// `vtrace <obj>` (run 61 a): that vehicle's position, slots (with their tiles' lane words) and first
    /// way-points every tick
    vtrace: Option<usize>,
    /// `lanecount` (run 61 a): every tick, each street tile's four lane counters against the sum of the counted
    /// slots of all vehicles (vehicles at a kind-2 stop skipped); a changed difference is printed
    lanecount: bool,
    cdiff: std::collections::HashMap<(i32, i32), [i32; 4]>,
    cheld: std::collections::HashMap<(i32, i32), Vec<(usize, u8)>>,
}

impl StallMon {
    fn lanes(&mut self, s: &Session) {
        let mut holders: std::collections::HashMap<(i32, i32), Vec<usize>> = Default::default();
        for (i, o) in s.world.objects.iter().enumerate() {
            if let Some(v) = o.data.vehicle() {
                for t in v.tiles.0.iter().filter(|t| !t.x.is_none()) {
                    holders.entry((i32::from(t.x), i32::from(t.y))).or_default().push(i);
                }
            }
        }
        let m = &s.tick.map;
        for y in 0..m.tiles_h() {
            for x in 0..m.tiles_w() {
                let Some(t) = m.tile(x, y) else { continue };
                if t.flags2c & 0xFF_FF00 == 0 || holders.contains_key(&(x, y)) || !self.stale.insert((x, y)) {
                    continue;
                }
                let was = self.holders.get(&(x, y)).cloned().unwrap_or_default();
                println!("    LANE tick {} tile ({x}, {y}) {:06x} held last tick by {was:?}", self.ticks, t.flags2c);
                for i in was {
                    let o = &s.world.objects[i];
                    let e = o.data.entity();
                    let v = o.data.vehicle();
                    println!(
                        "      obj {i} id {:?} class {:?} kind {:?} pos {:?} removed {} slots {:?}",
                        o.game_id, o.class, e.map(|e| e.kind), e.map(|e| (e.pos.x, e.pos.y, e.pos.f_4, e.pos.f_5)),
                        s.world.removed.contains(&sim::world::ObjId(i as u32)),
                        v.map(|v| v.tiles.0.iter().map(|t| (t.x, t.y)).collect::<Vec<_>>())
                    );
                }
            }
        }
        self.holders = holders;
    }

    fn counts(&mut self, s: &Session) {
        const C: [(u8, u32); 4] = [(4, 8), (1, 12), (8, 20), (2, 16)];
        let m = &s.tick.map;
        let mut want: std::collections::HashMap<(i32, i32), [i32; 4]> = Default::default();
        let mut held: std::collections::HashMap<(i32, i32), Vec<(usize, u8)>> = Default::default();
        for (i, o) in s.world.objects.iter().enumerate() {
            let Some(v) = o.data.vehicle() else { continue };
            if s.world.removed.contains(&sim::world::ObjId(i as u32)) || v.waypoints.first().is_some_and(|w| w.head.kind == 2) {
                continue;
            }
            for (k, t) in v.tiles.0.iter().enumerate() {
                if k > 0 && k >= usize::from(v.f_144) || t.x.is_none() {
                    break;
                }
                let (x, y) = (i32::from(t.x), i32::from(t.y));
                if !m.tile(x, y).is_some_and(|t| t.kind == 0) {
                    continue;
                }
                held.entry((x, y)).or_default().push((i, t.bits[0] & 0xF));
                let e = want.entry((x, y)).or_default();
                for (j, (b, _)) in C.iter().enumerate() {
                    if t.bits[0] & b != 0 {
                        e[j] += 1;
                    }
                }
            }
        }
        for y in 0..m.tiles_h() {
            for x in 0..m.tiles_w() {
                let Some(t) = m.tile(x, y) else { continue };
                if t.kind != 0 {
                    continue;
                }
                let w = want.get(&(x, y)).copied().unwrap_or_default();
                let mut d = [0i32; 4];
                for (j, (_, sh)) in C.iter().enumerate() {
                    d[j] = ((t.flags2c >> sh) & 0xF) as i32 - w[j].min(15);
                }
                let old = self.cdiff.get(&(x, y)).copied().unwrap_or_default();
                if d != old {
                    println!(
                        "    COUNT tick {} tile ({x}, {y}) {:06x} diff(l4,l1,l8,l2) {d:?} was {old:?} held now {:?} last tick {:?}",
                        self.ticks, t.flags2c, held.get(&(x, y)), self.cheld.get(&(x, y))
                    );
                    if d == [0; 4] {
                        self.cdiff.remove(&(x, y));
                    } else {
                        self.cdiff.insert((x, y), d);
                    }
                }
            }
        }
        self.cheld = held;
    }

    fn vline(s: &Session, i: usize, tick: u32) {
        let o = &s.world.objects[i];
        let (Some(v), Some(e)) = (o.data.vehicle(), o.data.entity()) else { return };
        let m = &s.tick.map;
        let slots: Vec<String> = v.tiles.0.iter().filter(|t| !t.x.is_none()).map(|t| {
            let w = m.tile(i32::from(t.x), i32::from(t.y)).map_or(0, |t| t.flags2c);
            format!("{},{}:{:02x}{:02x}/{:06x}", t.x.0, t.y.0, t.bits[1], t.bits[0], w)
        }).collect();
        println!(
            "    VT {tick} ({},{}|{},{}) n{} b140 {:02x} b158 {:02x} j{} slots {} wps {:?}",
            e.pos.x, e.pos.y, e.pos.f_4, e.pos.f_5, v.f_144, v.bits_140, v.bits_158, v.f_128 as i32, slots.join(" "),
            v.waypoints.iter().take(4).map(|w| (w.head.kind, w.head.pos.x, w.head.pos.y, w.head.pos.f_4, w.head.pos.f_5, w.f_08)).collect::<Vec<_>>()
        );
    }

    fn vehicles(&mut self, s: &Session) {
        for (i, o) in s.world.objects.iter().enumerate() {
            let (Some(v), Some(e)) = (o.data.vehicle(), o.data.entity()) else { continue };
            if e.pos.x < 0 || s.world.removed.contains(&sim::world::ObjId(i as u32)) {
                self.vseen.remove(&i);
                continue;
            }
            let key = (e.pos.x as u16 as u64) | (e.pos.y as u16 as u64) << 16 | u64::from(e.pos.f_4) << 32 | u64::from(e.pos.f_5) << 40;
            let ent = self.vseen.entry(i).or_insert((key, self.ticks, false));
            if ent.0 != key {
                *ent = (key, self.ticks, false);
            } else if !ent.2 && self.ticks - ent.1 >= self.vafter {
                ent.2 = true;
                let m = &s.tick.map;
                let slots: Vec<String> = v.tiles.0.iter().filter(|t| !t.x.is_none()).map(|t| {
                    let w = m.tile(i32::from(t.x), i32::from(t.y)).map_or(0, |t| t.flags2c);
                    format!("({},{}) bits {:02x}{:02x} lane {:06x}", t.x.0, t.y.0, t.bits[1], t.bits[0], w)
                }).collect();
                println!(
                    "    VSTALL tick {} obj {i} id {:?} class {:?} kind {:#x} tile ({}, {}) sub ({}, {}) since {} plan {:?} b140 {:02x} b158 {:02x} f144 {} f5e {} vpos {:?}",
                    self.ticks, o.game_id, o.class, e.kind, e.pos.x, e.pos.y, e.pos.f_4, e.pos.f_5, ent.1, v.drive_plan, v.bits_140, v.bits_158, v.f_144, v.f_5e, v.pos
                );
                println!("      slots {slots:?}");
                println!("      wps {:?}", v.waypoints.iter().take(6).map(|w| (w.head.kind, w.head.pos.x, w.head.pos.y, w.head.pos.f_4, w.head.pos.f_5, w.f_08)).collect::<Vec<_>>());
            }
        }
    }

    fn check(&mut self, s: &Session) {
        self.ticks += 1;
        if self.lanes {
            self.lanes(s);
        }
        if self.vafter != 0 {
            self.vehicles(s);
        }
        if self.lanecount {
            self.counts(s);
        }
        if let Some(i) = self.vtrace {
            Self::vline(s, i, self.ticks);
        }
        if self.after == 0 || self.ticks % 500 != 0 {
            return;
        }
        for (i, o) in s.world.objects.iter().enumerate() {
            let (Some(h), Some(e), Some(c)) = (o.data.hood_base(), o.data.entity(), o.data.civilian()) else { continue };
            let gang = h.flags & 0x1F;
            // run 73 f: the goals through a load (the route steps of a person in the people live table may be older)
            let goals = || sim::tick::people::Person::load(&s.world, sim::world::ObjId(i as u32)).map(|p| p.goals).unwrap_or_default();
            let (order, step, steps) =
                c.base.route.as_ref().map_or((0xFF, 0xFF, 0), |r| (r.head.f_10, goals().front().map_or(0xFF, |g| g.kind()), goals().len()));
            if e.pos.x < 0 || order == 0x1E || gang == 15 || (e.pos.f_4 == 48 && e.pos.f_5 == 48) {
                self.seen.remove(&i);
                continue;
            }
            // the tile only (people in a clump shuffle inside it), the order and its steps
            let key = (e.pos.x as u16 as u64) | (e.pos.y as u16 as u64) << 16 | u64::from(order) << 48 | u64::from(step) << 56;
            let key = key ^ (steps as u64).rotate_left(32);
            let ent = self.seen.entry(i).or_insert((key, self.ticks, false));
            if ent.0 != key {
                *ent = (key, self.ticks, false);
            } else if !ent.2 && self.ticks - ent.1 >= self.after {
                ent.2 = true;
                let p = sim::tick::people::Person::load(&s.world, sim::world::ObjId(i as u32));
                let goals: Vec<String> = p.as_ref().map(|p| p.goals.iter().take(4).map(|g| format!("{}:{:02x?}", g.kind(), &g.b[..0x18])).collect()).unwrap_or_default();
                let fl = p.as_ref().and_then(|p| p.order.as_ref()).map(sim::tick::people::order_flags);
                println!("    STALL goals flags {fl:x?} {goals:?}");
                println!(
                    "    STALL tick {} obj {i} id {:?} kind {:#x} gang {gang} tile ({}, {}) sub ({}, {}) order {:#x} step0 {:#x} steps {} since tick {}",
                    self.ticks, o.game_id, e.kind, e.pos.x, e.pos.y, e.pos.f_4, e.pos.f_5, order, step, steps, ent.1
                );
            }
        }
    }
}

fn status(s: &Session, ui: &Ui) -> String {
    format!(
        "week {} time {} cash {} | organiser {:?} {:?} {} | box {:?} | week box {:?}{} | street {} | selected {} | title {:?} | popups {} | buildings {} | picking {} | quit box {} | log {:?} | lieutenant list {:?}{}",
        s.shown_week(),
        s.tick.clock.time.wrapping_sub(s.tick.clock.week_start),
        s.cash(),
        ui.organiser.as_ref().map(|o| o.page),
        ui.organiser.as_ref().map_or("", |o| o.order_message()),
        ui.organiser.as_ref().map_or(String::new(), |o| o.map_summary(s)),
        ui.organiser.as_ref().map(|o| o.box_texts().iter().map(|t| t.chars().take(60).collect::<String>()).collect::<Vec<_>>()).unwrap_or_default(),
        s.week_box,
        ui.week_proc.as_ref().map_or(String::new(), |wp| format!(" | week processing step {}", wp.step)),
        ui.in_street,
        ui.orders.sel.len(),
        ui.title(),
        ui.persons.list.len(),
        ui.buildings.len(),
        ui.picking.is_some(),
        ui.quit.is_some(),
        ui.log.win.as_ref().map(|w| w.list),
        ui.lt_list.as_ref().map(|l| (l.geom.x, l.geom.y, l.selected().and_then(|id| crate::names::person(&s.world, id)))),
        // a weekly turn that ended the game (the window loop would restart the front end: gameover.rs)
        s.game_over.map_or(String::new(), |o| format!(" | game over {o:?}")),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run(g: &GameDir, art: &Art, s: &mut Session, ui: &mut Ui, f: &mut Frame, marks: &mut Vec<Marker>, path: &str) -> Result<(), String> {
    // the script's clicks and keys are the main thread's input (crate::crt); its ticks the sim thread's
    crate::crt::enter(&mut s.world);
    let r = run_steps(g, art, s, ui, f, marks, path);
    crate::crt::leave(&mut s.world);
    r
}

#[allow(clippy::too_many_arguments)]
fn run_steps(g: &GameDir, art: &Art, s: &mut Session, ui: &mut Ui, f: &mut Frame, marks: &mut Vec<Marker>, path: &str) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let (w, h) = (f.w, f.h);
    let mut stall = StallMon::default();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let (cmd, arg) = line.split_once(' ').map_or((line, ""), |(c, a)| (c, a.trim()));
        println!("[{}] {line}", n + 1);
        if crate::org_frame(s, ui) {
            *marks = crate::plan::markers(&s.world);
        }
        match cmd {
            "frames" => {
                for _ in 0..arg.parse::<u32>().unwrap_or(1) {
                    render(f, art, s, ui, marks);
                    if crate::org_frame(s, ui) {
                        *marks = crate::plan::markers(&s.world);
                    }
                }
            }
            "click" | "dbl" | "ctrl" => {
                let (a, b) = arg.split_once('>').unwrap_or((arg, arg));
                let (Some((x, y)), Some((x2, y2))) = (pair(a), pair(b)) else { return Err(format!("line {}: bad point", n + 1)) };
                street_balloons::advance(ui.orders.dbl.time + 1);
                render(f, art, s, ui, marks);
                ui.ctrl = cmd == "ctrl";
                if cmd == "dbl" {
                    click(s, ui, art, marks, x, y);
                    release(s, ui, art, x, y);
                }
                ui.left_held = true;
                click(s, ui, art, marks, x, y);
                if let (Some(o), true) = (&mut ui.organiser, (x, y) != (x2, y2)) {
                    o.held(x2, y2);
                    o.wins_held(art, x2, y2);
                }
                ui.left_held = false;
                release(s, ui, art, x2, y2);
                ui.ctrl = false;
                ui.log.update(s, art);
                if let Some(st) = &mut ui.street {
                    for _ in 0..10_000 {
                        if !st.auto_step() {
                            break;
                        }
                    }
                }
                let m = std::mem::take(&mut ui.orders.not_valid);
                if m {
                    println!("    (not-valid sound)");
                }
            }
            // run 35 N2: `hold X,Y>X2,Y2` = a left press and the held mouse moved there (2-pixel steps, a frame drawn
            // at each), the button kept down (a `png` then shows a Resources drag); `up X,Y` = the release there
            "hold" => {
                let (a, b) = arg.split_once('>').unwrap_or((arg, arg));
                let (Some((x, y)), Some((x2, y2))) = (pair(a), pair(b)) else { return Err(format!("line {}: bad point", n + 1)) };
                render(f, art, s, ui, marks);
                ui.left_held = true;
                click(s, ui, art, marks, x, y);
                let steps = ((x2 - x).abs().max((y2 - y).abs()) / 2).max(1);
                for i in 1..=steps {
                    let (mx, my) = (x + (x2 - x) * i / steps, y + (y2 - y) * i / steps);
                    render(f, art, s, ui, marks);
                    if let Some(o) = &mut ui.organiser {
                        o.held(mx, my);
                    }
                }
            }
            "up" => {
                let Some((x, y)) = pair(arg) else { return Err(format!("line {}: bad point", n + 1)) };
                ui.left_held = false;
                release(s, ui, art, x, y);
            }
            "drag" => {
                let (a, b) = arg.split_once('>').unwrap_or((arg, arg));
                let (Some((x, y)), Some((x2, y2))) = (pair(a), pair(b)) else { return Err(format!("line {}: bad point", n + 1)) };
                render(f, art, s, ui, marks);
                ui.left_held = true;
                click(s, ui, art, marks, x, y);
                let steps = ((x2 - x).abs().max((y2 - y).abs()) / 2).max(1);
                for i in 1..=steps {
                    let (mx, my) = (x + (x2 - x) * i / steps, y + (y2 - y) * i / steps);
                    render(f, art, s, ui, marks);
                    if let Some(o) = &mut ui.organiser {
                        o.held(mx, my);
                    }
                }
                ui.left_held = false;
                release(s, ui, art, x2, y2);
            }
            "sound" => {
                let p = crate::prefs::get();
                println!(
                    "    sfx volume {} mute {} (gain {:.3}) | cd volume {} mute {} (MCI {}) | music {:?} | advanced {:?}",
                    p.sfx_volume,
                    p.sfx_mute,
                    p.sfx_gain(),
                    p.cd_volume,
                    p.cd_mute,
                    p.music_level(),
                    p.music,
                    p.advanced
                );
                let v: Vec<String> = p.values().iter().map(|(k, v)| format!("{k}={v}")).collect();
                println!("    registry: {}", v.join(" "));
            }
            "rdrag" => {
                // a right-button drag from X,Y to X2,Y2 (the organiser's Rooftop window scrolls by the move)
                let (a, b) = arg.split_once('>').unwrap_or((arg, arg));
                let (Some((x, y)), Some((x2, y2))) = (pair(a), pair(b)) else { return Err(format!("line {}: bad point", n + 1)) };
                render(f, art, s, ui, marks);
                if let Some(o) = &mut ui.organiser {
                    o.right_drag(true, x, y);
                    o.right_drag(true, x2, y2);
                    o.right_drag(false, x2, y2);
                }
            }
            "rclick" => {
                let Some((x, y)) = pair(arg) else { return Err(format!("line {}: bad point", n + 1)) };
                render(f, art, s, ui, marks);
                // as the window loop: the organiser first (the street's person windows under it get no input)
                if ui.organiser.as_mut().is_some_and(|o| o.right_click(x, y)) {
                } else if ui.organiser.is_none() && ui.in_street && ui.persons.right_click(art, s, x, y) {
                } else {
                    crate::end_pick(s, ui, None);
                    ui.sel = None;
                }
            }
            "key" => {
                for k in keys(arg) {
                    render(f, art, s, ui, marks);
                    // the organiser's hot keys (0x593080, organiser/hotkeys.rs; `0x1004C` = Ctrl+L): not while an
                    // edit box has the focus
                    if let Some(c) = ui.organiser.as_mut().and_then(|o| o.hot_key(s, k & 0xFFFF, k & platform::KEY_CTRL != 0, false)) {
                        crate::org_result(s, ui, c);
                        continue;
                    }
                    // the legend's edit box over the organiser's map pages has the focus (mapwins.rs)
                    if !matches!(k, 0x1B | 0x0D) && ui.organiser.as_ref().is_some_and(|o| o.wins_focus()) {
                        let code = match k {
                            0x24 => Some(0x80),
                            0x25 => Some(0x83),
                            0x27 => Some(0x84),
                            0x23 => Some(0x85),
                            0x2E => Some(0x89),
                            _ => None,
                        };
                        if let (Some(c), Some(o)) = (code, &mut ui.organiser) {
                            o.wins_key(s, c);
                        }
                        continue;
                    }
                    if !matches!(k, 0x1B | 0x0D) && ui.organiser.as_ref().is_some_and(|o| o.clip_is_open()) {
                        if let Some(o) = &mut ui.organiser {
                            o.clip_key(s, k);
                        }
                        continue;
                    }
                    match k {
                        0x1B => crate::esc(s, ui),
                        0x0D => crate::enter_key(s, ui),
                        0x74..=0x77 => ui.log.open(s, art, k as usize - 0x74, (w, h)),
                        0x4F => crate::o_key(s, ui),
                        0x45 => s.skip_to_week_end(),
                        0x50 => ui.paused = !ui.paused,
                        0xBF => ui.help = true,
                        0x2D => crate::switch_view(s, ui),
                        0x31..=0x38 if ui.in_street => {
                            if let Some(st) = &mut ui.street {
                                street_balloons::lt_key(&mut ui.orders, s, st, art, k as usize - 0x31, street_balloons::now_ms());
                            }
                        }
                        0x24 if ui.in_street && ui.organiser.is_none() => crate::open_rooftop_from_street(s, ui, art),
                        // J: the map views' Lieutenant's Area (the toolbar's 0x6D, its lieutenant list window)
                        0x4A if ui.organiser.is_none() => crate::lt_area_toggle(s, ui, art, (w, h)),
                        0x20 if ui.organiser.is_some() => {
                            if let Some(o) = &mut ui.organiser {
                                o.space();
                            }
                        }
                        _ => println!("    (key {k:#x} not handled by the script)"),
                    }
                }
            }
            "type" => {
                for c in arg.chars() {
                    let c = if c == '<' { '\u{8}' } else { c };
                    match &mut ui.organiser {
                        Some(o) if o.wins_focus() => o.wins_key(s, c as u32),
                        Some(o) => {
                            o.clip_char(c);
                        }
                        None => {}
                    }
                }
            }
            "ticks" | "week" => {
                let n = if cmd == "week" { 2_000_000 } else { arg.parse::<u32>().map_err(|e| format!("line {}: {e}", n + 1))? };
                let mut done = 0;
                // `week` (run 72 l): an organiser that is closing (the streets button -> Yes -> the autosave box
                // the saving box) gets its frames first, as the window loop gives it, so the week runs after it
                let mut org_frames = 0;
                while cmd == "week" && ui.organiser.is_some() && ui.picking.is_none() && s.week_box.is_none() && org_frames < 60 {
                    org_frames += 1;
                    ui.ms += 100;
                    if crate::org_frame(s, ui) {
                        *marks = crate::plan::markers(&s.world);
                    }
                }
                for _ in 0..n {
                    done += 1;
                    ui.ms += 30;
                    let ticked = tick(s, ui, marks);
                    stall.check(s);
                    if ticked {
                        println!("    week ended after {done} ticks: {:?}", s.week_box);
                        break;
                    }
                    if ui.organiser.is_some() || ui.picking.is_some() || s.week_box.is_some() {
                        println!("    clock stopped (organiser / pick / box open)");
                        break;
                    }
                }
                ui.log.update(s, art);
                *marks = crate::plan::markers(&s.world);
            }
            // `sndlog N` (run 66 c): N ticks with the sound system on (`World::sound_on`); the sound requests
            // (`Sound_play_kind` / `Sound_queue_at`), the speeches (`Speech_say`, by first phrase) and the live sound
            // bursts (+0x184) are counted and printed every
            // 500 ticks and at the end
            "sndlog" => {
                let n = arg.parse::<u32>().map_err(|e| format!("line {}: {e}", n + 1))?;
                let was = s.world.sound_on;
                s.world.sound_on = true;
                let mut by: std::collections::BTreeMap<(u8, u8, i32, i32), u32> = Default::default();
                for t in 1..=n {
                    ui.ms += 30;
                    let ended = tick(s, ui, marks);
                    for e in std::mem::take(&mut s.world.sound_events) {
                        *by.entry((e.kind, e.sample, e.x / 0x60, e.y / 0x60)).or_default() += 1;
                    }
                    for e in std::mem::take(&mut s.world.speech_events) {
                        *by.entry((0xFF, e.phrases[0].id, e.x / 0x60, e.y / 0x60)).or_default() += 1;
                    }
                    if t % 500 == 0 || t == n || ended {
                        let bursts: Vec<String> = s.world.sound_bursts.iter().map(|b| format!("({},{} n{} ph{})", b.x / 0x60, b.y / 0x60, b.count, b.phase)).collect();
                        println!("    tick {t}: {} request kinds, bursts {}", by.len(), bursts.join(" "));
                        for ((k, smp, x, y), c) in &by {
                            if *k == 0xFF {
                                println!("      speech phrase {smp} at ({x}, {y}): {c}");
                            } else {
                                println!("      kind {k} sample {smp:#x} at ({x}, {y}): {c}");
                            }
                        }
                        by.clear();
                        // people in life state 1 (dying, the scan's cry while frame < 5) on the map
                        for i in 0..s.world.objects.len() {
                            let id = sim::world::ObjId(i as u32);
                            if s.world.removed.contains(&id) {
                                continue;
                            }
                            if let Some(l) = crate::ambient::person_look(&s.world, id) {
                                let e = s.world.obj(id).data.entity().unwrap();
                                if l.life == 1 {
                                    println!("      dying obj {i} class {:#x} frame {} action {} at ({}, {})", l.class, l.frame, l.action, e.pos.x, e.pos.y);
                                }
                            }
                        }
                    }
                    if ended || ui.organiser.is_some() || s.week_box.is_some() {
                        break;
                    }
                }
                s.world.sound_on = was;
            }
            // `logdump` (run 66 c): the local player's four message lists (number, kind, place) and the window's state
            "logdump" => {
                let g = usize::from(s.world.values.g_505);
                if let Some(log) = s.world.message_log.logs.get(g) {
                    for (k, l) in log.lists.iter().enumerate() {
                        let items: Vec<String> = l.iter().map(|m| format!("#{} k{} ({},{})", m.id, m.kind, m.pos.x, m.pos.y)).collect();
                        println!("    list {k}: {} [{}]", l.len(), items.join(" "));
                    }
                }
            }
            // `tiles x0 y0 x1 y1` (run 60 b): kind and lane word `+0x2C` of each tile, the vehicles on them
            "tiles" => {
                let v: Vec<i32> = arg.split_whitespace().filter_map(|t| t.parse().ok()).collect();
                let m = &s.tick.map;
                for y in v[1]..=v[3] {
                    let row: Vec<String> = (v[0]..=v[2]).map(|x| m.tile(x, y).map_or("-".into(), |t| format!("{}.{}:{:06x}", t.kind, t.street_kind, t.flags2c))).collect();
                    println!("    y {y}: {}", row.join(" "));
                }
                for (i, o) in s.world.objects.iter().enumerate() {
                    let (Some(vh), Some(e)) = (o.data.vehicle(), o.data.entity()) else { continue };
                    let inb = |x: i32, y: i32| (v[0]..=v[2]).contains(&x) && (v[1]..=v[3]).contains(&y);
                    let slots: Vec<(u16, u16)> = vh.tiles.0.iter().filter(|t| !t.x.is_none()).map(|t| (t.x.0, t.y.0)).collect();
                    if inb(i32::from(e.pos.x), i32::from(e.pos.y)) || slots.iter().any(|&(x, y)| inb(i32::from(x), i32::from(y))) {
                        println!("    vehicle obj {i} id {:?} kind {:#x} tile ({}, {}) sub ({}, {}) slots {slots:?}", o.game_id, e.kind, e.pos.x, e.pos.y, e.pos.f_4, e.pos.f_5);
                    }
                }
            }
            "lanecheck" => stall.lanes = true,
            // `lanesum`: the tiles whose lane counters are set while no vehicle has a slot on them
            "lanesum" => {
                let mut held = std::collections::HashSet::new();
                for o in &s.world.objects {
                    if let Some(v) = o.data.vehicle() {
                        held.extend(v.tiles.0.iter().filter(|t| !t.x.is_none()).map(|t| (i32::from(t.x), i32::from(t.y))));
                    }
                }
                let m = &s.tick.map;
                let v: Vec<(i32, i32)> = (0..m.tiles_h()).flat_map(|y| (0..m.tiles_w()).map(move |x| (x, y))).filter(|&(x, y)| m.tile(x, y).is_some_and(|t| t.flags2c & 0xFF_FF00 != 0) && !held.contains(&(x, y))).collect();
                println!("    lanesum: {} tiles with lane counts and no vehicle slot", v.len());
                if arg == "list" {
                    println!("    lanelist: {v:?}");
                }
            }
            // `vparked` (run 61 a): vehicles whose head way-point is a stop (kind 2): position, the stop, the tile kind
            "vparked" => {
                for (i, o) in s.world.objects.iter().enumerate() {
                    let (Some(v), Some(e)) = (o.data.vehicle(), o.data.entity()) else { continue };
                    let Some(w) = v.waypoints.first() else { continue };
                    if w.head.kind != 2 || e.pos.x < 0 {
                        continue;
                    }
                    let t = s.tick.map.tile(i32::from(e.pos.x), i32::from(e.pos.y));
                    println!(
                        "    PARKED obj {i} {:?} at ({}, {}|{}, {}) street {:?} stop ({}, {}|{}, {}) b8/9 {:?} wps {}",
                        o.class, e.pos.x, e.pos.y, e.pos.f_4, e.pos.f_5, t.map(|t| (t.kind, t.street_kind)),
                        w.head.pos.x, w.head.pos.y, w.head.pos.f_4, w.head.pos.f_5, w.f_08, v.waypoints.len()
                    );
                }
            }
            "lanecount" => {
                stall.lanecount = true;
                stall.counts(s);
            }
            // `vidle` (run 61 a): vehicles on the map with an empty way-point queue
            "vidle" => {
                let mut n = 0;
                for (i, o) in s.world.objects.iter().enumerate() {
                    let (Some(v), Some(e)) = (o.data.vehicle(), o.data.entity()) else { continue };
                    if !v.waypoints.is_empty() || e.pos.x < 0 || e.kind == 8 {
                        continue;
                    }
                    n += 1;
                    println!(
                        "    IDLE obj {i} id {:?} {:?} at ({}, {}|{}, {}) plan {:?} b140 {:02x} b158 {:02x} n {} b0 {:02x} b1 {:02x} f48 {:02x?} f5e {}",
                        o.game_id, o.class, e.pos.x, e.pos.y, e.pos.f_4, e.pos.f_5, v.drive_plan, v.bits_140, v.bits_158, v.f_144, v.b_0, v.b_1, v.f_48, v.f_5e
                    );
                }
                println!("    vidle: {n}");
            }
            "vtrace" => stall.vtrace = arg.parse().ok(),
            "vstallmon" => stall.vafter = arg.parse().unwrap_or(300),
            "stallmon" => {
                stall.after = arg.parse().unwrap_or(3000);
                println!("    player gang {}", s.player());
            }
            "skip" => s.skip_to_week_end(),
            "ok" => close_box(s, ui),
            "org" => {
                let mut o = crate::organiser::Organiser::new();
                o.page = crate::organiser::Page::from_name(arg);
                ui.organiser = Some(o);
            }
            // `tipzones`: every tooltip zone the organiser's last draw registered (drawing coordinates), id and text
            "tipzones" => {
                render(f, art, s, ui, marks);
                if ui.tips.is_none() {
                    ui.tips = Some(crate::tooltip::Tooltips::load(g));
                }
                if let (Some(o), Some(t)) = (&ui.organiser, &ui.tips) {
                    for ((x, y, w, h), id) in o.tip_zones() {
                        println!("    zone {x},{y} {w}x{h} tip {id} {:?}", t.text(id).unwrap_or_default().replace('\n', " / "));
                    }
                }
            }
            // `tips [FILTER]`: every organiser button (as `buttons`) with the tooltip its centre gives (id, text)
            "tips" => {
                render(f, art, s, ui, marks);
                if ui.tips.is_none() {
                    ui.tips = Some(crate::tooltip::Tooltips::load(g));
                }
                if let (Some(o), Some(t)) = (&ui.organiser, &ui.tips) {
                    for b in o.button_list().into_iter().filter(|b| b.contains(arg)) {
                        let tip = b.split(' ').next().and_then(pair).and_then(|(x, y)| o.org_tooltip(x, y));
                        let txt = tip.as_ref().map(|(id, text, _)| text.clone().or_else(|| t.text(*id)).unwrap_or_default().replace('\n', " / "));
                        println!("    {b} -> {}", tip.map_or("NO TOOLTIP".into(), |(id, _, _)| format!("tip {id} {:?}", txt.unwrap_or_default())));
                    }
                }
            }
            "buttons" => {
                render(f, art, s, ui, marks);
                if let Some(o) = &ui.organiser {
                    for b in o.button_list().into_iter().filter(|b| b.contains(arg)) {
                        println!("    {b}");
                    }
                }
            }
            // `press FILTER`: a left click on the centre of the organiser's first button whose name contains FILTER
            "press" => {
                render(f, art, s, ui, marks);
                let hit = ui.organiser.as_ref().and_then(|o| o.button_list().into_iter().find(|b| b.contains(arg)));
                match hit.and_then(|b| b.split(' ').next().and_then(pair)) {
                    Some((x, y)) => {
                        street_balloons::advance(ui.orders.dbl.time + 1);
                        ui.left_held = true;
                        click(s, ui, art, marks, x, y);
                        ui.left_held = false;
                        release(s, ui, art, x, y);
                    }
                    None => println!("    (no button {arg:?})"),
                }
            }
            // `pick N`: the job card's map pick of its N-th selectable tile on the map window shown (organiser/cardsel.rs)
            "pick" => {
                render(f, art, s, ui, marks);
                let n = if arg == "near" { ui.organiser.as_ref().and_then(|o| o.card_pick_near(s)).unwrap_or(0) } else { arg.parse::<usize>().unwrap_or(0) };
                let pts = ui.organiser.as_mut().and_then(|o| o.card_pick_points(n));
                render(f, art, s, ui, marks);
                match pts {
                    Some(((x, y), (x2, y2))) => {
                        println!("    pick at {x},{y} > {x2},{y2}");
                        street_balloons::advance(ui.orders.dbl.time + 1);
                        ui.left_held = true;
                        click(s, ui, art, marks, x, y);
                        if let Some(o) = &mut ui.organiser {
                            o.held(x2, y2);
                            o.wins_held(art, x2, y2);
                        }
                        ui.left_held = false;
                        release(s, ui, art, x2, y2);
                    }
                    None => println!("    (no map pick)"),
                }
            }
            "street" => {
                if ui.street.is_none() {
                    ui.street = crate::street_view(g, art, s, w, h);
                }
                ui.in_street = ui.street.is_some();
                ui.roof = None;
            }
            // `roofat X,Y` (run 66 c): the open Rooftop view centred on tile (X, Y) (mode 0), its centre printed
            "roofat" => {
                if let (Some(r), Some((x, y))) = (&mut ui.roof, pair(arg)) {
                    r.centre_on(x * 0x60 + 0x30, y * 0x60 + 0x30, 0, 0);
                }
                if let Some(r) = &ui.roof {
                    let (cx, cy) = r.centre();
                    println!("    rooftop centre tile {},{}", cx / 0x60, cy / 0x60);
                }
            }
            "plan" => {
                ui.in_street = false;
                ui.roof = None;
            }
            "lt" => {
                ui.in_street = ui.street.is_some();
                let k = arg.parse::<usize>().unwrap_or(1);
                match crate::select_lieutenant(f, s, ui, art, marks, k) {
                    Some((id, (x, y))) => {
                        let c = &ui.orders.col;
                        // the buttons Kill, Assault, Tail, Go to, Flee, Cancel at (x + 4, y + 4 + 22 i), 22 px tall
                        let at: Vec<String> = (0..6).map(|i| format!("{},{}", c.x + 15, c.y + 15 + 22 * i)).collect();
                        println!("    lieutenant {k}: hood #{} at {x},{y}; selected {}; order buttons {}", id.0, ui.orders.sel.len(), at.join(" "));
                    }
                    None => println!("    lieutenant {k}: no own hood to select"),
                }
            }
            "target" => match crate::target_hood(f, s, ui, art, marks, arg) {
                Some((id, (x, y))) => println!("    target hood #{} at {x},{y}", id.0),
                None => println!("    target {arg}: none on the street"),
            },
            // Headless HUD layout aid only: place an existing person in the view selection without
            // changing world state. The action buttons are still the original Column, not fake UI.
            #[cfg(feature = "mods")]
            "hudselect" => {
                if !crate::mods_glue::hud_active() { return Err(format!("line {}: enable Bottom HUD", n + 1)); }
                let id = arg.parse::<u32>().map(sim::world::ObjId).map_err(|e| format!("line {}: {e}", n + 1))?;
                if s.world.objects.get(id.index()).is_none_or(|o| o.class.type_id().is_none_or(|k| k <= 0x0e)) {
                    return Err(format!("line {}: no such person #{arg}", n + 1));
                }
                ui.in_street = ui.street.is_some();
                ui.sel = Some(crate::plan::Selection::Object(id));
                ui.orders.col.open_at(w / 2, h / 2, (4, 45, w - 4, h - 4));
                println!("    HUD focus #{arg}, order buttons docked");
            }
            "popup" => {
                let id = arg.parse::<u32>().ok().map(sim::world::ObjId).or_else(|| s.world.gang(s.player()).child_list("t1f_a").first().copied());
                if let Some(id) = id {
                    let open = ui.persons.open(art, s, id, &[], (w, h));
                    println!("    popup for #{}: {open}", id.0);
                }
            }
            // `popmove X,Y`: the last person window moved to X,Y (its top-left)
            "popmove" => {
                let Some((x, y)) = pair(arg) else { return Err(format!("line {}: bad point", n + 1)) };
                if let Some(p) = ui.persons.list.last_mut() {
                    p.place.x = x;
                    p.place.y = y;
                }
            }
            // run 81 h fuzz: `wheel X,Y N` = the mouse wheel N notches (> 0 in) at frame point X,Y as the window loop handles it
            // (the Fan edition's own street zoom, or the mod layer's wheel when an enabled mod wants it; over the street
            // view's map only), without writing the zoom to the registry; prints the zoom and the view's own
            "wheel" => {
                let (pt, notches) = arg.split_once(' ').unwrap_or((arg, "1"));
                let Some((x, y)) = pair(pt) else { return Err(format!("line {}: bad point", n + 1)) };
                let notches: i32 = notches.trim().parse().map_err(|e| format!("line {}: {e}", n + 1))?;
                #[cfg_attr(not(feature = "mods"), allow(unused_mut))]
                let mut mods_took = false;
                if crate::wheel_on_street(s, ui, art, w, h, x, y) {
                    #[cfg(feature = "mods")]
                    if !crate::edition::running_fan() && crate::mods_glue::wants_wheel() {
                        crate::mods_glue::wheel(notches * 120, (x, y));
                        crate::dispatch_mod_requests(s, ui, art, (w, h), (x, y));
                        mods_took = true;
                    }
                    if !mods_took {
                        let q = crate::street_ui::zoom_step_fan(crate::edition::street_zoom_now(), notches);
                        if q != crate::edition::street_zoom_now() {
                            crate::edition::set_street_zoom(q);
                            if let Some(st) = &mut ui.street {
                                let (_, _, cw, ch) = crate::toolbar::Layout::new(art, crate::toolbar::Kind::Street, w, h).client();
                                st.zoom_at(q, &art.rgb, (cw, ch), (x - st.at.0, y - st.at.1), s);
                            }
                        }
                    }
                }
                render(f, art, s, ui, marks);
                println!(
                    "    wheel {notches} at {x},{y}: street zoom {} (view {}), mods {}",
                    crate::edition::street_zoom_name(crate::edition::street_zoom_now()),
                    ui.street.as_ref().map_or("none".to_string(), |st| crate::edition::street_zoom_name(st.q())),
                    mods_took
                );
            }
            // `modclick X,Y` / `moddrag X,Y>X2,Y2`: a left press (and a drag in 4-pixel steps, then the
            // release) through the mod layer's own pointer path, as the window loop feeds it (the minimap's
            // panel takes the press, moves and release; anything else is left to the game)
            "modclick" | "moddrag" => {
                let (a, b) = match arg.split_once('>') {
                    Some((a, b)) => (a.trim(), Some(b.trim())),
                    None => (arg.trim(), None),
                };
                #[cfg_attr(not(feature = "mods"), allow(unused_variables))]
                let (Some((x, y)), Some((x2, y2))) = (pair(a), b.and_then(pair).or(Some((0, 0)))) else { return Err(format!("line {}: bad point", n + 1)) };
                #[cfg_attr(not(feature = "mods"), allow(unused_mut))]
                let mut took = false;
                #[cfg(feature = "mods")]
                {
                    // the mods draw from the frame before the press (the window loop draws them every frame;
                    // the script's renders do not, so a mod panel needs one here to exist at all)
                    render(f, art, s, ui, marks);
                    crate::mods_glue::draw(f, art, s, ui, (x, y));
                    took |= crate::mods_glue::pointer_click((x, y));
                    if b.is_some() {
                        let steps = ((x2 - x).abs().max((y2 - y).abs()) / 4).max(1);
                        for i in 1..=steps {
                            let (px, py) = (x + (x2 - x) * i / steps, y + (y2 - y) * i / steps);
                            took |= crate::mods_glue::pointer_move((px, py), true);
                        }
                    }
                    took |= crate::mods_glue::pointer_release(if b.is_some() { (x2, y2) } else { (x, y) });
                    crate::dispatch_mod_requests(s, ui, art, (w, h), (x, y));
                }
                render(f, art, s, ui, marks);
                println!("    mod {} at {x},{y}{} taken {took}", if b.is_some() { "drag" } else { "click" }, b.map_or(String::new(), |bb| format!(" > {bb}")));
            }
            "hover" => {
                let Some((x, y)) = pair(arg) else { return Err(format!("line {}: bad point", n + 1)) };
                if let Some(o) = &mut ui.organiser {
                    o.hover(x, y);
                }
                if ui.tips.is_none() {
                    ui.tips = Some(crate::tooltip::Tooltips::load(g));
                }
                render(f, art, s, ui, marks);
                for ms in [1, 1100] {
                    crate::tips_at(s, ui, art, w, h, x, y, ms);
                }
                println!("    tooltip: {:?}", ui.tips.as_ref().and_then(|t| t.boxed()));
            }
            "png" => {
                ui.log.update(s, art);
                render(f, art, s, ui, marks);
                #[cfg(feature = "mods")]
                crate::mods_glue::draw(f, art, s, ui, (0, 0));
                std::fs::write(arg, platform::png::encode(&f.px, w as usize, h as usize)).map_err(|e| format!("{arg}: {e}"))?;
            }
            "status" => {}
            "answer" => {
                render(f, art, s, ui, marks);
                let want = format!(", {})", arg.trim());
                let hit = ui.organiser.as_ref().and_then(|o| o.button_list().into_iter().filter(|b| b.contains("BoxBtn(") && b.ends_with(&want)).last());
                match hit.and_then(|b| b.split(' ').next().and_then(pair)) {
                    Some((x, y)) => {
                        ui.left_held = true;
                        click(s, ui, art, marks, x, y);
                        ui.left_held = false;
                        release(s, ui, art, x, y);
                    }
                    None => println!("    (no box button {arg})"),
                }
            }
            "boxinfo" => println!("    {}", ui.organiser.as_ref().and_then(|o| o.running_box_info(s)).unwrap_or_else(|| "(no already-running box)".into())),
            "reload" => match reload(g, s) {
                Ok(m) => println!("    reload ok: {m}"),
                Err(e) => println!("    RELOAD FAIL: {e}"),
            },
            // run 80 c fuzz: F9 (the Fan organiser size) and Shift+F11 (the sampling) as the window loop handles them, then
            // the frame's view shown by the presenter in a client of `arg` (WxH, default 1904x1000)
            "f9" | "shiftf11" | "present" => {
                use std::sync::Mutex;
                static DISP: Mutex<Option<(platform::display::Settings, platform::display::Presenter)>> = Mutex::new(None);
                render(f, art, s, ui, marks);
                let mut g = DISP.lock().unwrap_or_else(|e| e.into_inner());
                let (st, pr) = g.get_or_insert_with(|| (platform::display::Settings { pixel_art_offered: true, ..Default::default() }, Default::default()));
                match cmd {
                    "f9" => crate::edition::set_organiser_size(crate::edition::organiser_size_now().next()),
                    "shiftf11" => st.next_sampling(),
                    _ => {}
                }
                let (cw, ch) = arg.split_once('x').and_then(|(a, b)| Some((a.trim().parse::<i32>().ok()?, b.trim().parse::<i32>().ok()?))).unwrap_or((1904, 1000));
                let view = crate::edition::organiser_view(crate::edition::Edition::Fan, &f.px, w, h, ui.organiser.as_ref().and_then(|o| o.view_rect()), crate::edition::organiser_size_now());
                let view = platform::display::clamp_view(view, w, h);
                let (vx, vy, vw, vh) = view.unwrap_or((0, 0, w, h));
                let px: Vec<u32> = (vy..vy + vh).flat_map(|y| f.px[y as usize * w as usize + vx as usize..y as usize * w as usize + (vx + vw) as usize].iter().copied()).collect();
                let l = if view.is_some() { platform::display::view_layout(cw, ch, vw, vh, st.mode) } else { platform::display::layout(cw, ch, vw, vh, st.mode) };
                let n = pr.present(&px, vw as usize, vh as usize, l.w as usize, l.h as usize, st.sampling()).len();
                println!("    shown view {view:?} -> {}x{} ({:?}, {n} px)", l.w, l.h, st.sampling());
            }
            // run 80 c: `saveout FILE` writes the live world as the organiser's Save does (headless Legacy comparisons)
            "saveout" => crate::save_out::write(s, arg)?,
            "wait" => ui.ms += arg.parse::<u64>().map_err(|e| format!("line {}: {e}", n + 1))?,
            "news" => {
                let p = s.paper.clone().unwrap_or_else(|| sim::news::build(&s.world, crate::names::all(), 0));
                println!("    paper {:?} {:?} / {:?}", sim::news::PAPER_NAMES[usize::from(p.title & 3)], p.headline, p.subheadline);
                for (k, name) in sim::news::SECTION_NAMES.iter().enumerate() {
                    for item in p.button(k) {
                        println!("    [{name}] {item}");
                    }
                }
            }
            // `plans`: the player's lieutenants' plan lists (the Orders page's lines, sim::order_issue::plan_lines)
            "plans" => {
                let w = &s.world;
                let slot = usize::from(w.values.g_505).min(w.gangs.len().saturating_sub(1));
                for lt in crate::overlays::lieutenants(w, slot) {
                    let lines = sim::order_issue::plan_lines(w, lt);
                    let txt: Vec<String> = lines
                        .iter()
                        .map(|p| format!("#{} kind {} men {} flags {:#x} money {} at {},{} area {} target {:?}", p.id, p.kind, p.men, p.flags, p.money, p.x, p.y, p.area_cells, p.target.map(|t| t.0)))
                        .collect();
                    println!("    lieutenant #{}: {} plans{}{}", lt.0, lines.len(), if txt.is_empty() { "" } else { ": " }, txt.join("; "));
                    // Set up business plans: the group / type / front of the route head (`+0x48` / `+0x49` / `+0x4A`)
                    if let sim::world::ObjData::T1F(f) = &w.obj(lt).data {
                        for q in f.plans_a.iter().filter(|q| q.head.f_10 == 9) {
                            let h = &q.head;
                            println!("      set up business: group {} type {} at {},{} front {},{} money {}", h.f_48, h.f_49, h.pos_14.x, h.pos_14.y, h.pos_4a.x, h.pos_4a.y, h.f_20.0);
                        }
                    }
                }
            }
            // `biz`: Set up business's type panel (organiser/bizcard.rs): its category and entries
            "biz" => match ui.organiser.as_ref().and_then(|o| o.biz_rows()) {
                Some((cat, rows)) => {
                    println!("    category {cat}: {} entries", rows.len());
                    for (i, r) in rows.iter().enumerate().take(40) {
                        println!("      {i}: {r}");
                    }
                }
                None => println!("    (no business panel)"),
            },
            // `who ID`: the info panel's lines of an object (info.rs)
            "who" => {
                let id = sim::world::ObjId(arg.parse().map_err(|e| format!("line {}: {e}", n + 1))?);
                println!("    {}", crate::info::lines(s, crate::plan::Selection::Object(id), marks).join(" | "));
            }
            _ => return Err(format!("line {}: unknown step {cmd:?}", n + 1)),
        }
        // the Volume / CD panels' requests (main.rs gives them to the sound device; none here)
        for c in ui.organiser.as_mut().map(|o| o.take_sound()).unwrap_or_default() {
            if c == crate::organiser::soundopts::SoundCmd::RestartMusic {
                let mut m = crate::prefs::get().music;
                // the CD panel's restart (0x704BA0): the main thread's generator (the world holds it here)
                let t = crate::audio::next_track(&mut m, 1, &mut s.world.crt);
                crate::prefs::update(|p| p.music = m);
                println!("    (sound: {c:?} -> track {t})");
            } else {
                println!("    (sound: {c:?})");
            }
        }
        ui.ms += 100;
        ui.stamp();
        println!("    {}", status(s, ui));
    }
    Ok(())
}
