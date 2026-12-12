// SPDX-License-Identifier: GPL-3.0-or-later
//! One weekly turn on a [`World`]: `Week_end` 0x65FA00 (the 39 calls in the original order, see
//! docs/systems/weekly_turn_A/B/C.md) followed by the week-processing screen (human turn 0x6D6860 per human gang,
//! AI turn 0x6D6070 per computer gang, docs/systems/gang_ai.md). Spec of this driver: docs/systems/week_run.md.
//!
//! Every step of the original appears here in order. Steps whose rules exist in `sim` are wired to the World
//! (inputs read from the objects / game fields, results written back, the game RNG passed in the original
//! order); the others are explicit no-op stubs that record themselves as [`Status::Stub`] in the
//! [`WeekReport`] with the original address and what is missing. Missing steps that draw random numbers in the
//! original (lot building, succession, civilian set-up, population, AI planning …) leave the generator behind
//! the original's from that point on; the report lists them.
//!
//! The field mappings cite their decompile / emulator evidence where they are used (run 51 d: no assumption is
//! left unmarked; what is still incomplete is reported by the steps' [`Status::Partial`] / [`Status::Stub`] texts).

use crate::business_week::{self as bw, Controller};
use crate::city_week;
use crate::game_end;
use crate::gang_ai::{self, AiGang, Personality};
use crate::gang_week::{self, Accountant, CloseInputs, GangBooks};
use crate::lot_build;
use crate::police::{self, Difficulty, FbiInputs};
use crate::population;
use crate::rng::GameRng;
use crate::weekly_report::{self, PowerInputs};
use crate::world::{ObjData, ObjId, Ref, World};
use formats::save::city::{Block, TileBody};
use formats::save::objects::person::Gang;
use std::collections::HashMap;

/// Options of the weekly turn. `Default` = the original behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeekOptions {
    /// Global `0x7C0084` set (self-running mode): the clock speed is not reset to 1. Not reachable (run 47 V): the
    /// exe has 11 reads of it and no write or data reference (Ghidra refs), and its file value is 0, so it stays
    /// `false` in play.
    pub auto_continue: bool,
    /// Run the week-processing screen after `Week_end` (human turn bookkeeping and the computer gangs' AI turn).
    pub ai_turn: bool,
    /// Fix of BUGS.md GA1 in the AI diplomacy step (`gang_ai::diplomacy_week_with`).
    pub fix_ga1: bool,
    /// Fix of BUGS.md GN1 in the territory distance 0x413810 used by the AI power assessment (true minimum).
    pub fix_gn1: bool,
    /// Fix of BUGS.md GL1 in the trial (`trial::progress_case`): "no verdict" acquits instead of convicting.
    pub fix_gl1: bool,
    /// Fix of BUGS.md GL2 in `CourtCase_remove` 0x4849C0: every perpetrator is visited, not only every second one.
    pub fix_gl2: bool,
    /// Fix of BUGS.md GL3 in the conviction step: the convicted hood copy is jailed instead of the retired old object.
    pub fix_gl3: bool,
    /// Fix of BUGS.md G4 in the free-game loss check: test every gang other than the player.
    pub fix_g4: bool,
    /// Fix of BUGS.md G7: take new residents' fear bases from the owner's fear, not hostility.
    pub fix_g7: bool,
    /// Fix of the kind-7 profit quirk 0x55F540 (extra cost and shares from record `[+0x9D0 + type]`, `sim::legal_week`).
    pub fix_k7_record: bool,
    /// Fix of BUGS.md GP5 (`patrol::alloc::AllocFixes::gp5`): a cell with several gangs is processed once.
    pub fix_gp5: bool,
    /// Fixes of the computer gangs' planning (BUGS.md GA2-GA7, GA10-GA13, GA15-GA17, GA22, GA23, GO3).
    pub ai: crate::gang_ai_turn::AiPlanFixes,
    /// Fix of BUGS.md G8 (`takings::book_takings`): no stale skim kept back again.
    pub fix_g8: bool,
    /// Fix of BUGS.md GW6: continue squad walks past a member who deserts during his weekly.
    pub fix_gw6: bool,
    /// Fix of BUGS.md GE1 (`news::build_with`): the newspaper-office filter covers only the columns near the office.
    pub fix_ge1: bool,
    /// Fixes of BUGS.md GP1 / GP2 / GP7 (`police_week::detectives_week_with`).
    pub detective: crate::crime_events::DetectiveFixes,
    /// Fix of BUGS.md GW5 (`crime_events_week`): a crime event deleted by the police / FBI weekly is also taken
    /// out of every type-0x23 object's event list `+0x9C` (the original leaves a stale entry there).
    pub fix_gw5: bool,
    /// Run the organiser's `News_build` 0x596640 after `Week_end` (its tip ageing, milestone bits and the gangs
    /// learning the week's buildings, `news::news_build`). The game session turns it off and runs it itself when its
    /// organiser opens (it shows that paper).
    pub news_build: bool,
    /// Run step 8 of the week-processing box, the goods ledgers (`sim::goods_ledger`), after the AI turns. The game
    /// session turns it on; off by default because the emulator chains behind the week goldens stop after step 7.
    pub goods_ledgers: bool,
    /// Live `GetTickCount` for a gang built during the turn (`Gang_ctor` +0x824; `sim::succession`). `None` keeps the
    /// deterministic 1000 the original-side harness stubs it to.
    pub clock: Option<fn() -> u32>,
}

impl Default for WeekOptions {
    fn default() -> Self {
        WeekOptions { auto_continue: false, ai_turn: true, fix_ga1: false, fix_gn1: false, fix_gl1: false, fix_gl2: false, fix_gl3: false, fix_g4: false, fix_g7: false, fix_k7_record: false, fix_gp5: false, ai: Default::default(), fix_g8: false, fix_gw6: false, fix_ge1: false, detective: Default::default(), fix_gw5: false, news_build: true, goods_ledgers: false, clock: None }
    }
}

/// How far a step is reproduced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Wired to the World.
    Done,
    /// Wired in part; the text says what is missing.
    Partial(&'static str),
    /// Not implemented: a no-op here. The text says why / what is missing.
    Stub(&'static str),
    /// Display, sound or network only: nothing to do in the simulation.
    Ui,
    /// Not run this week (condition false).
    Skipped,
}

/// One step of the turn as it ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRecord {
    /// Address of the original function (or of the inline code in `Week_end`).
    pub addr: u32,
    pub name: &'static str,
    /// Gang the step ran for, if per gang.
    pub gang: Option<usize>,
    pub status: Status,
    /// Game RNG draws made by this step here.
    pub rng_draws: u32,
    /// The order serial global 0x79D59C (`World::order_serial`) after the step (run 35 K).
    pub serial: u16,
}

/// Counters of what the wired steps did (for tests and the save-pair comparison).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WeekCounts {
    pub legal_businesses: u32,
    pub illegal_businesses: u32,
    /// Kind-3 tiles skipped because their record's `+0x64` (NP) is 0: the original would divide by zero.
    pub legal_div_zero: u32,
    /// Tiles whose record / table index is out of range (skipped).
    pub bad_index: u32,
    pub lot_countdowns: u32,
    /// Empty lots that get a new building (`Block_week`'s choice found a record).
    pub lots_to_build: u32,
    /// Of those: built (`block_lots::lot_build`) / not built (not implemented or no assets).
    pub lots_built: u32,
    pub lots_not_built: u32,
    /// Kind-3 / 9 businesses turned back into lots by `Tile_clear_building` after their weekly update.
    pub businesses_cleared: u32,
    pub land_value_rescaled: u32,
    pub sales_not_done: u32,
    pub destroyed_not_cleared: u32,
    pub civilians_to_create: i32,
    /// Civilians created (`World::create_civilians`; 0 without assets).
    pub civilians_created: u32,
    pub judges_to_create: i32,
    pub attorneys_to_create: i32,
    pub type24_to_spawn: i32,
    pub junctions_moved: u32,
    pub campaign_dropped: u32,
    pub eliminations_pending: u32,
    /// `GoodsWeek`: deliveries still under way given the per-good update / gangs whose storage passes ran.
    pub deliveries_not_updated: u32,
    pub goods_passes_not_done: u32,
    pub crime_events_updated: u32,
    pub crime_events_deleted: u32,
    /// Court cases after the step (chunk 16 list; 0 in every shipped save).
    pub court_cases: u32,
    /// Police weekly: detectives turned back into pool policemen / events solved by detectives / new detectives.
    pub detectives_dissolved: u32,
    pub detective_solved: u32,
    pub detectives_assigned: u32,
    /// Policemen the original would create to reach `g_const_police` (not created).
    pub police_to_create: i32,
    /// The second `Week_fix_references` 0x6635D0 inside `World_cleanup_week` 0x663A00 (step 25): what it changed.
    pub fix_again: crate::fix_refs::FixReport,
}

/// What [`run_week`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WeekReport {
    pub steps: Vec<StepRecord>,
    pub counts: WeekCounts,
    /// Ending code (game `+0x16D0`) set this week, if any.
    pub ending: Option<u8>,
}

impl WeekReport {
    pub fn stubs(&self) -> impl Iterator<Item = &StepRecord> {
        self.steps.iter().filter(|s| matches!(s.status, Status::Stub(_) | Status::Partial(_)))
    }
}

/// Number of draws between two generator states (bounded).
fn draws_between(before: &GameRng, after: &GameRng) -> u32 {
    let mut r = *before;
    for n in 0..5_000_000u32 {
        if r.seed == after.seed {
            return n;
        }
        r.next();
    }
    u32::MAX
}

struct Run<'a> {
    w: &'a mut World,
    rep: WeekReport,
}

impl Run<'_> {
    fn step(&mut self, addr: u32, name: &'static str, gang: Option<usize>, f: impl FnOnce(&mut World, &mut WeekCounts) -> Status) {
        let pair_trace = std::env::var_os("WF_TRACE_PAIRS").is_some();
        let before_pairs: Vec<_> = if pair_trace {
            self.w.objects.iter().enumerate().filter_map(|(i, o)| match &o.data {
                ObjData::T1B(p) => Some((i, o.game_id, p.f_124, p.pairs.len())),
                _ => None,
            }).collect()
        } else { Vec::new() };
        let before = self.w.rng;
        // seed checkpoint at the step's entry (tests: sim::draw_probe; run 34 C, the "Q" probes of tools/week2case.py)
        crate::draw_probe::mark(addr, gang.map_or(0xFF, |g| g as u32), before.seed);
        let status = f(self.w, &mut self.rep.counts);
        if pair_trace {
            for &(i, id, serial, len) in &before_pairs {
                if let Some(o) = self.w.objects.get(i) {
                    if let ObjData::T1B(p) = &o.data {
                        if (serial, len) != (p.f_124, p.pairs.len()) {
                            eprintln!("PAIR_STEP addr=0x{addr:X} name={name} id={} serial={}->{} len={}->{}", id.unwrap_or(i as u32), serial, p.f_124, len, p.pairs.len());
                        }
                    }
                }
            }
            let old_indices: std::collections::HashSet<usize> = before_pairs.iter().map(|x| x.0).collect();
            for (i, o) in self.w.objects.iter().enumerate().filter(|(i, _)| !old_indices.contains(i)) {
                if let ObjData::T1B(p) = &o.data {
                    if !p.pairs.is_empty() || p.f_124 != 0 {
                        eprintln!("PAIR_NEW addr=0x{addr:X} name={name} ix={i} id={:?} serial={} len={}", o.game_id, p.f_124, p.pairs.len());
                    }
                }
            }
        }
        let rng_draws = draws_between(&before, &self.w.rng);
        self.rep.steps.push(StepRecord { addr, name, gang, status, rng_draws, serial: self.w.order_serial as u16 });
    }
    // no week step is a stub since run 35 M2 (HallOfFame_add is the front end's); kept for new ones
    #[allow(dead_code)]
    fn stub(&mut self, addr: u32, name: &'static str, gang: Option<usize>, why: &'static str) {
        self.rep.steps.push(StepRecord { addr, name, gang, status: Status::Stub(why), rng_draws: 0, serial: self.w.order_serial as u16 });
    }
    fn ui(&mut self, addr: u32, name: &'static str) {
        self.rep.steps.push(StepRecord { addr, name, gang: None, status: Status::Ui, rng_draws: 0, serial: self.w.order_serial as u16 });
    }
    fn ui_gang(&mut self, addr: u32, name: &'static str, gang: Option<usize>) {
        self.rep.steps.push(StepRecord { addr, name, gang, status: Status::Ui, rng_draws: 0, serial: self.w.order_serial as u16 });
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Accessors (World → the fields the sim modules use)
// ---------------------------------------------------------------------------------------------------------------

/// The gang object data of slot `i`.
pub fn gang_data(w: &World, i: usize) -> &Gang {
    match &w.obj(w.gangs[i].boss).data {
        ObjData::Gang(g) => g,
        _ => unreachable!("gang slot holds a gang"),
    }
}

pub fn gang_data_mut(w: &mut World, i: usize) -> &mut Gang {
    let id = w.gangs[i].boss;
    match &mut w.obj_mut(id).data {
        ObjData::Gang(g) => g,
        _ => unreachable!("gang slot holds a gang"),
    }
}

/// Gang `+0x24 & 0x38000000 != 0` (0x6D0491; the saved life-state byte `bits_24b` = bits 27–29, as 0x43B370's
/// `== 0x10000000` test is state 2).
pub fn gang_out_flags(g: &Gang) -> bool {
    g.base.base.base.base.bits_24b != 0
}

/// Game byte `+0x20C + i`: gang `i` still plays (chunk 2 `g_20c` holds the four bytes).
pub fn gang_alive(w: &World, i: usize) -> bool {
    w.game.city.g_20c.bytes().get(i).is_some_and(|&b| b != 0)
}

fn set_gang_alive(w: &mut World, i: usize, v: bool) {
    w.game.city.g_20c[i] = v as u8;
}

/// `GangIsAi` 0x46C4B0 (players byte `+0x5FC + i`): taken from the four bytes of chunk 6 that the loader passes
/// to `0x46C4D0(i, v)`, which stores `v != 0` at `+0x5FC + i` (decided run 47 V2: the loaders 0x450F80 / 0x657D90
/// read one byte per gang into it; all saved games: `[0, 1, 1, 1]`).
pub fn gang_is_ai(w: &World, i: usize) -> bool {
    w.values.per_player[i] != 0
}

/// Game byte `+0x25BD` (Opponents / difficulty): byte 1 of the settings word at `+0x25BC`.
pub fn difficulty_byte(w: &World) -> u8 {
    w.game.settings.g_25a8[5].to_le_bytes()[1]
}

/// [`difficulty_byte`] as `police::Difficulty`. Value 3 (Random) compares unequal to 0 and 2 in the original, so
/// it acts like Normal for every reader that takes this enum (checked run 47 V2 over every read of `+0x25BD`: 3 goes
/// the Normal way in 0x425430, 0x516240, 0x4F5860, 0x6CFB30, 0x6D4690 / 0x6D7080 (there with Hard: `1..=3`),
/// 0x6566A0, 0x702710; only 0x56D040 and 0x6CAB20 give it its own `default` branch, and the port passes them the
/// raw byte: `new_city::steps::police_chief_attitudes`, `gang_ai::pick_personality`).
pub fn difficulty(w: &World) -> Difficulty {
    match difficulty_byte(w) {
        0 => Difficulty::Easy,
        2 => Difficulty::Hard,
        _ => Difficulty::Normal,
    }
}

/// Index of the gang slot whose boss is `id`.
fn gang_index_of(w: &World, id: ObjId) -> Option<usize> {
    w.gangs.iter().position(|g| g.boss == id)
}

/// The gang's territory grid `+0x54C` = the **second** of the three saved bit grids (`grid_b`): its bit count equals
/// the number of blocks with the gang's presence byte `+0x6A + gang` in every saved game, and `PowerShare_week` on
/// the loaded state reproduces the saved shares of `Week 25.011` exactly with it (with `grid_a`: off by 1–2 %;
/// test `week_saves::mapping_checks`). The other two saved grids are `grid_a` = `+0x53C` (block size) and `grid_c` =
/// `+0x56C` (tile size): `Gang_load` 0x6CCD60 reads the three with `LEA ECX,[EBX+0x53C / 0x54C / 0x56C]` before
/// `PairBitmap_read` (0x6CD468 / 0x6CD47F / 0x6CD496), the saver 0x6CE920 writes them in that order. Neither has a
/// reader or writer outside `Gang_ctor` 0x6CAB20, the loaders, the savers (0x6CE920, 0x6BC400) and the dtor: every
/// instruction with displacement `0x53C` / `0x540` / `0x56C` / `0x570` (InsnGrep, run 50 c) on a gang is one of
/// those, so the port only keeps them for the save round trip.
pub fn territory_grid(g: &Gang) -> &formats::save::objects::BitGrid {
    &g.grid_b
}

fn grid_bit(grid: &formats::save::objects::BitGrid, x: u32, y: u32) -> bool {
    if x >= grid.w || y >= grid.h {
        return false;
    }
    let i = (y * grid.w + x) as usize;
    grid.data.get(i >> 3).is_some_and(|b| b & (0x80 >> (i & 7)) != 0)
}

fn grid_count(grid: &formats::save::objects::BitGrid) -> i32 {
    let n = (grid.w * grid.h) as usize;
    (0..n).filter(|&i| grid.data.get(i >> 3).is_some_and(|b| b & (0x80 >> (i & 7)) != 0)).count() as i32
}

/// Block presence byte `+0x6A + gang` (the saved u32 `v_6a` holds `+0x6A..+0x6D`).
fn presence(b: &Block, gang: usize) -> u8 {
    b.v_6a[gang]
}

/// Accountant (`+0x488`, type 0x1A) of gang `i`.
fn accountant(w: &World, i: usize) -> Option<ObjId> {
    w.obj(w.gangs[i].boss).child_list("t1a").first().copied()
}

/// The gang's hostility bytes `+0x18 + g` (the actor's `u32 +0x18`).
pub fn gang_hostility(g: &Gang) -> [u8; crate::gang_slots::MAX_GANGS] {
    g.base.base.base.base.hostility.bytes()
}

fn set_gang_hostility(g: &mut Gang, h: [u8; crate::gang_slots::MAX_GANGS]) {
    g.base.base.base.base.hostility = crate::gang_slots::GangBytes(h);
}

/// What a tile's controller / owner reference points to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CtrlInfo {
    pub(crate) ctrl: Controller,
    /// The controlling object (hood 0x1C or gang).
    pub(crate) obj: Option<ObjId>,
    /// The controller's gang index (gang itself, or a hood's gang `+0x74`).
    pub(crate) gang: Option<usize>,
    /// `+0x84 & 0x1F` of a hood / gang controller (index into the per-gang shares).
    pub(crate) share_index: Option<u8>,
}

pub(crate) fn ctrl_info(w: &World, r: Ref) -> CtrlInfo {
    let none = CtrlInfo { ctrl: Controller::None, obj: None, gang: None, share_index: None };
    // An unresolved id is NULL in the game.
    let Some(id) = r.obj() else { return none };
    match &w.obj(id).data {
        ObjData::T1C(h) => {
            let hb = &h.base.base;
            let gang = w.obj(id).link("+0x74").and_then(|r| r.obj()).and_then(|g| gang_index_of(w, g));
            CtrlInfo {
                // +0xAF / +0xB5 = skills[3] / skills[9] (skills start at +0xAC).
                ctrl: Controller::Hood { skill_af: h.base.skills[3], skill_b5: h.base.skills[9], bonus: hb.wage_paid as i16 },
                obj: Some(id),
                gang,
                share_index: Some((hb.flags & 0x1F) as u8),
            }
        }
        ObjData::Gang(g) => CtrlInfo {
            ctrl: Controller::Gang,
            obj: Some(id),
            gang: gang_index_of(w, id),
            share_index: Some((g.base.flags & 0x1F) as u8),
        },
        _ => CtrlInfo { ctrl: Controller::Other, obj: Some(id), gang: None, share_index: None },
    }
}

/// The per-gang `i16` share `+0x70 + 2 idx` of an economics record (buildings of the type run by gang idx). An index
/// ≥ 4 reads on into the next field `+0x78` (owned counts of gangs 0..3): reachable with idx 4 for the GX9
/// breakaway gang (docs/BUGS.md; its `+0xF8` is 4), which then reads gang 0's owned count. `Business_tally_week`
/// 0x669390 only counts the four slot gangs (switch on slots 0..3, 0x669390 inner loop), so nothing else lands
/// there (run 48 d; was 0). Higher indexes cannot occur (GX9 gives at most 4); they read 0 here.
/// Run 82 z: `gangs` = `World::gang_bytes`; in a game of more gangs gang g < `gangs` reads its own count.
pub(crate) fn share(r: &formats::save::economy::Business, idx: Option<u8>, gangs: usize) -> i16 {
    let g = match idx {
        Some(g) => usize::from(g),
        None => return 0,
    };
    if gangs > 4 && g < gangs.min(crate::gang_slots::MAX_GANGS) {
        return i16::from_le_bytes([r.b_70[2 * g], r.b_70[2 * g + 1]]);
    }
    let b = match g {
        0..=3 => &r.b_70[2 * g..2 * g + 2],
        4..=7 => &r.b_78[2 * (g - 4)..2 * (g - 4) + 2],
        _ => return 0,
    };
    i16::from_le_bytes([b[0], b[1]])
}

/// Map of the building tiles' references: (block, tile index in file order) → (controller `+0x2C`, owner `+0x30`).
fn tile_refs(w: &World) -> std::sync::Arc<crate::world::fast_hash::LinkMap> {
    crate::world::fast_hash::link_map(&w.tile_links)
}

/// Whether a tile of kind 3 / 9 is a linked part of a bigger building (class 0x6B7540, `a != -1`; its virtual
/// `+0x11C` returns the anchor). Exact for loaded tiles: `Block_read` 0x54EE90 picks the class by `a` (kind 3 / 9
/// with `a == -1`: `TileKind3_ctor` 0x626520 / `TileKind9_ctor`, else `TileKind3B_ctor` 0x6B7540), and the builders
/// give their parts the anchor's slot (`building_construct::put_tile`).
fn is_linked(kind: u8, a: i32) -> bool {
    (kind == 3 || kind == 9) && a != -1
}

fn add_i32(v: &mut u32, d: i32) {
    *v = (*v as i32).wrapping_add(d) as u32;
}

/// Credit a business profit to a hood (0x1C `+0x134`) or to a gang (`field` and cash `+0x514`).
fn credit(w: &mut World, c: &CtrlInfo, p: i16, legal: bool) {
    let Some(id) = c.obj else { return };
    match &mut w.obj_mut(id).data {
        ObjData::T1C(h) => add_i32(&mut h.f_134, i32::from(p)),
        ObjData::Gang(g) => {
            if legal {
                add_i32(&mut g.legal_income, i32::from(p));
            } else {
                add_i32(&mut g.illegal_income, i32::from(p));
            }
            add_i32(&mut g.cash, i32::from(p));
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Steps
// ---------------------------------------------------------------------------------------------------------------

/// `Block_week` 0x5511A0 on every block, in the block's pointer-slot order (`slot = (x % 5) * 5 + y % 5`, row =
/// `x % 5`, col = `y % 5`; `block_lots::tile_of`). Lot countdowns, then per open tile (kinds read live): an empty
/// lot with countdown 0 and no controller gets the record of the choice loop (0x550830 / 0x54F6B0) through
/// `Tile_clear_building` 0x550A70 (a no-op on a lot) and `Lot_build` 0x54FA60 (`block_lots`), after which the open
/// array is recomputed (every kind-1 tile, the centre too); kind 2 `Illegal_business_week`; kinds 3 / 9
/// `LegalBusiness_week` (vt `+0x10C` 0x626DC0 for both classes) and, when it returns 1 with the bank `+0x48` < 0
/// and record supply != 0 (kind 3: `first[0]` + type, kind 9: `first[7]`), `Tile_clear_building`; land-value
/// rescale. Not ported: `Block_set_type` 0x545A40 for record `first[7]` (residential blocks of types 1 / 2 / 3 /
/// 0x27) and records without a builder (`lots_not_built`).
fn block_week(w: &mut World, c: &mut WeekCounts) -> Status {
    let mut refs = tile_refs(w);
    for bi in 0..w.game.city.blocks.len() {
        block_week_one(w, bi, &mut refs, c);
    }
    if c.lots_not_built > 0 {
        Status::Partial("Lot_build of record first[7] (Block_set_type 0x545A40) or a record without a builder not ported")
    } else {
        Status::Done
    }
}

/// [`block_week`] on block `bi` alone (tests / emulator goldens).
pub fn block_week_single(w: &mut World, bi: usize) -> WeekCounts {
    let mut c = WeekCounts::default();
    let mut refs = tile_refs(w);
    block_week_one(w, bi, &mut refs, &mut c);
    c
}

fn block_week_one(w: &mut World, bi: usize, refs: &mut std::sync::Arc<crate::world::fast_hash::LinkMap>, c: &mut WeekCounts) {
    use crate::block_lots::tile_of;
    let block_tiles = |w: &World, bi: usize| -> [city_week::BlockTile; 25] {
        std::array::from_fn(|s| {
            let t = &w.game.city.blocks[bi].tiles[tile_of(s)];
            city_week::BlockTile { kind: t.kind, linked: is_linked(t.kind, t.a) }
        })
    };
    {
        let land = w.game.city.blocks[bi].b_68;
        let mut open = city_week::open_tiles(&block_tiles(w, bi), false);
        // Second pass: lot countdowns.
        for s in 0..25 {
            let t = &mut w.game.city.blocks[bi].tiles[tile_of(s)];
            if open[s] && t.kind == city_week::kind::LOT {
                if let TileBody::Kind1 { building } = &mut t.body {
                    if building.b_34 != 0 {
                        building.b_34 = city_week::lot_countdown(building.b_34);
                        c.lot_countdowns += 1;
                    }
                }
            }
        }
        // Third pass.
        for s in 0..25 {
            if !open[s] {
                continue;
            }
            let k = tile_of(s);
            let (ctrl_ref, owner_ref) = refs.get(&(bi as u32, k as u8)).copied().unwrap_or((Ref::Null, Ref::Null));
            let ci = ctrl_info(w, ctrl_ref);
            let has_owner = owner_ref.obj().is_some();
            match w.game.city.blocks[bi].tiles[k].kind {
                1 => {
                    let countdown = match &w.game.city.blocks[bi].tiles[k].body {
                        TileBody::Kind1 { building } => building.b_34,
                        _ => 1,
                    };
                    if countdown == 0 && ci.obj.is_none() {
                        if let Some(t) = lot_choice(w, bi, s) {
                            c.lots_to_build += 1;
                            crate::block_lots::tile_clear_building(w, bi, s / 5, s % 5);
                            match crate::block_lots::lot_build(w, bi, s / 5, s % 5, t) {
                                crate::block_lots::LotResult::Built { .. } => c.lots_built += 1,
                                crate::block_lots::LotResult::Nothing => {}
                                crate::block_lots::LotResult::NotImplemented(_) => c.lots_not_built += 1,
                            }
                            *refs = tile_refs(w);
                            open = city_week::open_tiles(&block_tiles(w, bi), true);
                        }
                    }
                }
                2 => illegal_tile(w, c, bi, k, land, &ci, has_owner),
                kind @ (3 | 9) => {
                    if legal_tile(w, c, bi, k, land, &ci, has_owner) {
                        let e = &w.game.economy;
                        let t = &w.game.city.blocks[bi].tiles[k];
                        let (bank, ty) = match &t.body {
                            TileBody::Kind3 { k3, .. } | TileBody::Kind9 { k3, .. } => (k3.v_48 as i32, k3.b_44),
                            _ => (0, 0),
                        };
                        let rec = if kind == 3 { e.group_first[0] as usize + usize::from(ty) } else { e.group_first[7] as usize };
                        let supply = e.businesses.get(rec).map_or(0, |r| r.i_58[3]);
                        if bank < 0 && supply != 0 {
                            crate::block_lots::tile_clear_building(w, bi, s / 5, s % 5);
                            *refs = tile_refs(w);
                            c.businesses_cleared += 1;
                        }
                    }
                }
                _ => {}
            }
        }
        // Land value follows the number of buildings.
        let n = city_week::count_buildings(&block_tiles(w, bi));
        let b = &mut w.game.city.blocks[bi];
        let (lv, old) = city_week::rescale_land_value(b.b_68, b.b_6e, b.b_6f, n);
        if (lv, old) != (b.b_68, b.b_6e) {
            c.land_value_rescaled += 1;
        }
        b.b_68 = lv;
        b.b_6e = old;
    }
}

/// The choice loop of `Block_week` for an empty lot at pointer slot `s` (row `s / 5`, col `s % 5`): returns the
/// record to build, drawing the random numbers of 0x54F6B0 in the original order.
fn lot_choice(w: &mut World, bi: usize, s: usize) -> Option<u8> {
    let tiles = crate::block_lots::lot_tiles(w, bi);
    let recs = lot_records(w);
    let g = crate::block_lots::econ_groups(w);
    let b = &w.game.city.blocks[bi];
    let (block_type, land) = (b.v_64 as i32, b.b_68);
    lot_build::choose_record(&tiles, (s / 5) as i32, (s % 5) as i32, block_type, land, &g, &recs, &mut w.rng)
}

/// The economics records as `lot_build::LotRecord`s: demand `+0x58` (CC), supply `+0x64` (NP), size `+0x40`,
/// land-value range `+0x36` / `+0x37`.
fn lot_records(w: &World) -> Vec<lot_build::LotRecord> {
    w.game
        .economy
        .businesses
        .iter()
        .map(|b| lot_build::LotRecord {
            demand: b.i_58[0] as i32,
            supply: b.i_58[3] as i32,
            size: b.b_3c[4],
            lv_min: b.lv_min,
            lv_max: b.lv_max,
        })
        .collect()
}

fn table_cell(t: &[Vec<i16>], land: u8, col: u8) -> Option<i16> {
    t.get(usize::from(land >> 4))?.get(usize::from(col)).copied()
}

/// `Illegal_business_week` 0x6EC580 on a kind-2 tile.
fn illegal_tile(w: &mut World, c: &mut WeekCounts, bi: usize, k: usize, land: u8, ci: &CtrlInfo, has_owner: bool) {
    let e = &w.game.economy;
    let TileBody::Kind2 { building, k2 } = &w.game.city.blocks[bi].tiles[k].body else { return };
    let t = k2.b_54;
    if t == 15 {
        return;
    }
    let Some(r) = e.illegal.get(usize::from(t)) else {
        c.bad_index += 1;
        return;
    };
    let (Some(land_income), Some(base)) = (table_cell(&e.income_groups, land, r.b_41[0]), table_cell(&e.running_costs, land, r.b_41[12]))
    else {
        c.bad_index += 1;
        return;
    };
    let rows = e.profit_rows as i32;
    let idx = {
        // run 82 ae, FL2: the count / the area on a Fan large city
        let v = w.map_size().illegal_column(r.u_6c).min(rows - 1);
        i32::from(r.b_41[1]) * rows + v
    };
    let Some(&profit) = e.profit.get(idx.max(0) as usize) else {
        c.bad_index += 1;
        return;
    };
    let state = building.bits_38_a;
    let active = bw::income_active(state, building.bits_38_b, ci.ctrl);
    let ii = bw::IllegalIncomeIn {
        kind: t,
        land_income,
        // The counter is `i32 R+0x6C`; the save keeps 16 bits (`u_6c`; the loader 0x4FAE50 reads 2 bytes into the
        // low half at 0x4FAF91). Enough (run 48 d): a build adds 0x40, a removal (0x557AF0) floors it at 0x20, so the
        // value leaves 0x20..0xFFFF only after ~1000 buildings of one illegal type.
        profit: profit as i32,
        size: k2.b_5c,
        econ_pct: e.e_6c,
        add: r.b_41[11],
        stock68: k2.w_62[3],
        costs: k2.w_62[2] as i16,
    };
    let (inc, s68, p46) = bw::illegal_income(active, false, ci.ctrl, &ii);
    let e = &w.game.economy;
    // The costs index the *legal* record array with the illegal type (quirk of the original).
    let sh = e.businesses.get(usize::from(t)).map_or(0, |b| share(b, ci.share_index, w.gang_bytes()));
    let costs = bw::illegal_costs(ci.ctrl, has_owner, base, r.b_41[8], state, sh, &e.market_share);
    let TileBody::Kind2 { k2, .. } = &mut w.game.city.blocks[bi].tiles[k].body else { return };
    k2.w_62[1] = inc as u16;
    k2.w_62[3] = s68;
    if let Some(p) = p46 {
        k2.w_46 = p as u16;
    }
    k2.w_62[2] = costs as u16;
    let (p, trend) = city_week::illegal_week_profit(inc, costs, k2.b_5d);
    k2.w_46 = p as u16;
    k2.w_5e = p as u16;
    k2.b_5d = trend;
    c.illegal_businesses += 1;
    credit(w, ci, p, false);
}

/// `Illegal_business_week` 0x6EC580 (kind 2) / `LegalBusiness_week` 0x626DC0 (kind 3) on one tile with the block's
/// land value, outside the week (the build order 0x4CD2E0 calls them on the new business). Other kinds: nothing.
pub(crate) fn business_week_tile(w: &mut World, bi: usize, k: usize) {
    let land = w.game.city.blocks[bi].b_68;
    let (c, o) = w
        .tile_links
        .iter()
        .find(|l| l.block as usize == bi && usize::from(l.tile) == k)
        .map_or((Ref::Null, Ref::Null), |l| (l.f_2c, l.f_30));
    let ci = ctrl_info(w, c);
    let has_owner = o.obj().is_some();
    let mut counts = WeekCounts::default();
    match w.game.city.blocks[bi].tiles[k].kind {
        2 => illegal_tile(w, &mut counts, bi, k, land, &ci, has_owner),
        3 => {
            legal_tile(w, &mut counts, bi, k, land, &ci, has_owner);
        }
        _ => {}
    }
}

/// `LegalBusiness_week` 0x626DC0 on a kind-3 / kind-9 anchor tile (vt `+0x10C` of both classes); returns its value
/// (0 only for the countdown path and the skipped cases here).
fn legal_tile(w: &mut World, c: &mut WeekCounts, bi: usize, k: usize, land: u8, ci: &CtrlInfo, has_owner: bool) -> bool {
    let e = &w.game.economy;
    let (TileBody::Kind3 { building, k3 } | TileBody::Kind9 { building, k3, .. }) = &w.game.city.blocks[bi].tiles[k].body else {
        return false;
    };
    let t = k3.b_44;
    if t == 0x96 {
        return true;
    }
    if building.b_34 != 0 {
        if let TileBody::Kind3 { building, .. } | TileBody::Kind9 { building, .. } = &mut w.game.city.blocks[bi].tiles[k].body {
            building.b_34 -= 1;
        }
        return false;
    }
    // Record (game `+0x9E0`)[type].
    let Some(r) = e.businesses.get(usize::from(t)) else {
        c.bad_index += 1;
        return false;
    };
    let (Some(land_income), Some(base)) = (table_cell(&e.income_groups, land, r.profit_group), table_cell(&e.running_costs, land, r.b_3c[9]))
    else {
        c.bad_index += 1;
        return false;
    };
    let state = building.bits_38_a;
    let active = bw::income_active(state, building.bits_38_b, ci.ctrl);
    let div = r.i_58[3] as i32;
    if active && div == 0 {
        // The original divides by zero here. Not reachable: NP is never written in play, and in the economics of
        // all four shipped saves only record 0x96 (Empty Land) has NP 0, which returned above (0 hits in ~1980 legal
        // tiles of each save, run 47 V2).
        c.legal_div_zero += 1;
        return false;
    }
    let li = bw::LegalIncomeIn {
        land_income,
        size: k3.b_4c,
        mult: r.i_58[0] as i32,
        div,
        add: r.b_3c[8],
        econ_pct: e.e_6c,
        stock68: k3.w_64[2],
        stock66: k3.w_64[1],
    };
    let inc = bw::legal_income(active, false, ci.ctrl, &li);
    let costs = bw::legal_costs(ci.ctrl, has_owner, base, r.b_3c[6], state, share(r, ci.share_index, w.gang_bytes()), &e.market_share);
    let close = bw::legal_week_close(inc.income, costs, ci.ctrl, k3.v_48 as i32, k3.b_50);
    let (TileBody::Kind3 { building, k3 } | TileBody::Kind9 { building, k3, .. }) = &mut w.game.city.blocks[bi].tiles[k].body else {
        return false;
    };
    k3.w_64[2] = inc.stock68;
    k3.w_64[1] = inc.stock66;
    k3.w_58[2] = inc.income as u16;
    k3.w_58[3] = costs as u16;
    k3.b_51 = 1;
    k3.w_56 = close.profit as u16;
    k3.w_58[0] = close.profit as u16;
    k3.v_48 = close.bank as u32;
    k3.b_50 = close.trend;
    if close.bankrupt {
        building.b_34 = 8;
        // Virtual +0xD8(1): bit 4 of +0x28. The saved byte `bits_28` is +0x28 bits 0..7 as is (reader 0x5241B0:
        // bits 0-3, 4, 5-7 from the one byte; run 48 d).
        building.bits_28 |= 0x10;
    } else {
        k3.w_58[1] = k3.w_58[1].wrapping_add(1);
    }
    c.legal_businesses += 1;
    credit(w, ci, close.profit, true);
    true
}

/// `City_property_flags_week` 0x6654C0: flag 0x40 = NOT 0x100 on every building anchor of kind 1..10, flag 0x200 sold
/// (`sim::tile_sale::property_flags_week`, run 22).
fn property_flags(w: &mut World, c: &mut WeekCounts) -> Status {
    let r = crate::tile_sale::property_flags_week(w);
    c.sales_not_done += r.not_sold + r.null_controller;
    Status::Done
}

/// `Election_withdraw` 0x4BC0A0 for gang `i` on the World's election (as `tick::lawyer_orders`' drop out). Emulator:
/// the campaign dropped by the finance close of a week end equals the original field by field (run 50 c,
/// `tests/run50c_withdraw.rs`).
fn election_withdraw(w: &mut World, i: usize) {
    let mut race = crate::election_week::load(w);
    let mut e = crate::election::Election { week: race.week, hold: race.hold, count: race.count, ..Default::default() };
    for k in 0..4 {
        e.gangs[k] = race.gangs[k].and_then(|o| w.gangs.iter().position(|s| s.boss == o)).map(|x| x as u8);
    }
    e.withdraw(i as u8);
    for k in 0..4 {
        race.gangs[k] = e.gangs[k].and_then(|x| w.gangs.get(usize::from(x)).map(|s| s.boss));
    }
    race.count = e.count;
    crate::election_week::store(w, &race);
}

fn must_go(w: &World, i: usize) -> bool {
    let g = gang_data(w, i);
    game_end::gang_must_go(if gang_out_flags(g) { 0x0800_0000 } else { 0 }, g.out_of_game != 0, g.cash as i32)
}

/// `Gang_week_update` 0x6CFB30 for gang `i` (in-play branch): suspicion and hostility decay, size, finance close,
/// records, kind-2 byte, business takings and the hood-list weeklies (`sim::takings`), wages (`hoods::gang_pay_wages`),
/// HQ check, intel records, captives (`sim::captive_week`), `Gang_fix_member_links` 0x6DF710 at the end. A gang out
/// of the game (`+0x4CD`) takes [`gang_week_out_of_game`].
pub fn gang_week_update(w: &mut World, i: usize, c: &mut WeekCounts, fix_g8: bool, fix_gw6: bool) -> Status {
    // The out-of-game branch (decomp l. 44) tests only +0x4CD; the in-play branch needs +0x4CD clear and the life
    // flags +0x24 & 0x38000000 clear (0x6D0491..0x6D04A7, both failures jump to the area trim 0x6D1335, which runs
    // for every gang; decided run 47 V2). Gang 3 of the saved games (flags set, alive byte 0) so keeps its stale
    // +0x528 = 45 and +0x518 in every save.
    if gang_data(w, i).out_of_game != 0 {
        return gang_week_out_of_game(w, i, fix_g8, fix_gw6);
    }
    if gang_out_flags(gang_data(w, i)) {
        trim_lieutenant_areas(w, i);
        return Status::Skipped;
    }
    // 0x6DFFF0, intel records 0x6DF4C0, captives +0x17C, HQ check, vehicles +0x19C, +0x4E8 (sim::gang_week_update,
    // in the original's order; the suspicion decay between 0x6DFFF0 and the intel loop is done below, nothing here
    // reads it).
    crate::gang_week_update::hostile_blocks(w, i);
    crate::gang_week_update::intel_week(w, i);
    crate::captive_week::captives_week(w, i);
    if crate::gang_week_update::hq_check(w, i) == crate::gang_week_update::Hq::Lost {
        // gang vt +0x30 = `Gang_die` 0x6D9C20, then the update ends
        crate::gang_week_update::gang_die(w, i);
        return Status::Done;
    }
    crate::gang_week_update::vehicles_week(w, i);
    crate::gang_week_update::lawyer_weeks(w, i);
    // 0x6D0807..0x6D0835: two BitGrid_clear (+0x55C / +0x57C, not modelled), the boss's goal list cleared, and an
    // alive boss (`+0x24 & 0x38000000` = 0) takes vt +4 (`Civilian_set_pos` 0x5D1E50) to the HQ `+0x2D0`: he joins the
    // head of the HQ tile's list before his members are placed there (run 31 E, emulator tile lists `week2`).
    let boss = w.gangs[i].boss;
    if w.obj(boss).data.life_state() == Some(0) {
        if let ObjData::Gang(g) = &w.obj(boss).data {
            let p = &g.pos_2d0;
            let to = crate::behaviour::Pos { x: p.x, y: p.y, sx: p.f_4 as i8, sy: p.f_5 as i8 };
            let map = w.place_map_shared();
            crate::police_week::person_set_pos(w, &map, boss, to);
        }
    }
    // The message stacks `+0x158` that the hood-list weeklies below free (`Lieutenant_week` 0x48E140 at its start,
    // `Gangster_week` 0x4C3AA0 before its branches; run 51 d: taken here, where the original reaches them, instead
    // of before the whole turn; the tick state frees them after the turn, `tick::week_turn::end_week`).
    let owners = crate::fix_refs_people::gangster_msgs_week_owners_of(w, i);
    w.week_msg_owners.extend(owners);
    // Hood list weeklies, takings part only (`Gangster_week` 0x4C3AA0 / lieutenant week 0x48E140; G8 reproduced).
    crate::takings::book_takings(w, i, fix_g8, fix_gw6);
    // The accountant's and the lawyer's vt +0x50 (0x4BEF30 / 0x75C870, sim::gang_week_update).
    crate::gang_week_update::staff_week(w, i);
    let recruit_missing = crate::gang_week_update::new_recruit_needed(w, i)
        && crate::gang_week_update::new_recruit(w, i).is_none();
    let human = !gang_is_ai(w, i);
    let size = crate::hoods::gang_size(w, w.gangs[i].boss);
    let territory_land: Option<i32> = {
        let g = gang_data(w, i);
        (g.running_for_mayor != 0).then(|| {
            let bw_ = w.game.city.blocks_w;
            let grid = territory_grid(g);
            let bits = (0..w.game.city.blocks.len() as u32).map(|k| grid_bit(grid, k % bw_, k / bw_));
            gang_week::campaign_land_value(bits, w.game.city.blocks.iter().map(|b| b.b_68))
        })
    };
    let blocks_present = w.game.city.blocks.iter().filter(|b| presence(b, i) != 0).count() as i32;
    let acc = accountant(w, i).and_then(|a| match &w.obj(a).data {
        ObjData::T1A(p) => Some(Accountant {
            intelligence: p.base.intelligence,
            disabled: p.base.flags & 0x80 != 0,
            // The original tests the dword +0xF8; the save keeps the byte, which decides: the only in-play writer,
            // OrgSet_evade_tax 0x680530, stores 0 / 1 (run 47 V2).
            f_f8_set: p.keeps_cut != 0,
        }),
        _ => None,
    });
    let divisor = w.tables.constants.election_cost_divisor;
    // Fan (run 81 f): the gang's own difficulty (the game's unless the Fan menu chose one)
    let diff = crate::gang_difficulty::difficulty(w, i);
    let kind2_tiles = w.gangs[i].tiles.tiles_1fc.clone();
    let nb = w.gang_bytes();

    let g = gang_data_mut(w, i);
    g.f_82c = 0;
    g.base.suspicion = gang_week::decay_suspicion(g.base.suspicion as i16) as u16;
    let mut h = gang_hostility(g);
    for v in h.iter_mut().take(nb) {
        *v = gang_week::decay_gang_attitude(*v);
    }
    set_gang_hostility(g, h);
    g.size = size as u32;
    // `Gang_pay_wages` 0x6D3D20(1) (hoods.md; amounts emulator-verified) and its hostility walk 0x6D3E70.
    let boss = w.gangs[i].boss;
    let paid = crate::hoods::gang_pay_wages(w, boss);
    crate::gang_week_update::wage_hostility(w, i, paid.hostility_delta);
    // The lawyer's bribes 0x75DA90 read the cash after the campaign cost.
    let bribe_cash = {
        let cash = gang_data(w, i).cash as i32;
        match territory_land.map(|v| gang_week::campaign_cost(v, divisor)) {
            Some(cost) if cash.wrapping_sub(cost) >= 0 => cash - cost,
            _ => cash,
        }
    };
    let lawyer_cost = crate::gang_week_update::lawyer_bribes_week(w, i, bribe_cash);
    let g = gang_data_mut(w, i);
    let books = GangBooks {
        f_4f0: g.legal_income as i32,
        f_4f4: g.illegal_income as i32,
        f_4f8: g.other_income as i32,
        f_4fc: g.wages as i32,
        f_500: g.f_500 as i32,
        f_504: g.f_504 as i32,
        f_508: g.f_508 as i32,
        cash: g.cash as i32,
    };
    let r = gang_week::close_books(
        books,
        CloseInputs {
            human,
            difficulty: diff,
            campaign_land_value: territory_land,
            election_cost_divisor: divisor,
            lawyer_cost,
            accountant: acc,
        },
    );
    let b = r.books;
    g.f_504 = b.f_504 as u32;
    g.wages = b.f_4fc as u32;
    g.cash = b.cash as u32;
    g.tax = r.tax as u32;
    g.tax_paid = r.tax_paid as u32;
    g.allowance = r.f_518 as u32;
    if r.campaign_dropped {
        g.running_for_mayor = 0;
        c.campaign_dropped += 1;
    }
    if r.accountant_cut != 0 {
        if let Some(v) = g.hidden_tax.0.as_mut() {
            *v = (*v as i32).wrapping_add(r.accountant_cut) as u32;
        }
    }
    if r.campaign_dropped {
        // `Election_withdraw` 0x4BC0A0 on the election object game `+0x2554` (gang index `+0xF8`; docs/systems/
        // gang_week.md); it touches only the election, so its place after the books does not matter (run 49 c4)
        election_withdraw(w, i);
    }
    let net_worth = crate::gang_week_update::net_worth_record(w, i);
    let g = gang_data_mut(w, i);
    let mut rec = gang_week::Records { blocks: g.record_blocks as i32, size: g.record_size as i32, f_4dc: g.record_net_worth as i32, income: g.record_income as i32 };
    rec.update(blocks_present, size, net_worth, g.legal_income as i32, g.illegal_income as i32);
    g.record_blocks = rec.blocks as u32;
    g.record_size = rec.size as u32;
    g.record_net_worth = rec.f_4dc as u32;
    g.record_income = rec.income as u32;
    let delta = gang_week::kind2_byte_delta(g.hidden_tax.0.unwrap_or(0) as i32);
    // The accountant's history: +0xB0 + 4 × byte +0xF0.
    if r.accountant_cut != 0 {
        if let Some(a) = accountant(w, i) {
            if let ObjData::T1A(p) = &mut w.obj_mut(a).data {
                let k = usize::from(p.tax_cut_index) * 4;
                if k + 4 <= p.tax_cut_history.len() {
                    p.tax_cut_history[k..k + 4].copy_from_slice(&r.accountant_cut.to_le_bytes());
                }
            }
        }
    }
    // Byte +0x44 of each kind-2 tile of the gang's list +0x1FC. The save pair Week 25.011 → 26.012 looked like a
    // contradiction (gang 0: +0x830 = 0, i.e. −1 per week, yet its bytes keep their value): step 15 resets the byte
    // first (sim::illegal_suspicion::reset_all, docs/systems/week_run.md). Emulator: Week_end changes 23 of these
    // bytes on Week 25.011 and the port's values equal the original's (run35_week_fields, no open difference; run 50 c).
    let pos = tile_positions(w);
    for t in kind2_tiles {
        if let Some((bi, k)) = pos.get(&(u16::from(t[0]), u16::from(t[1]))) {
            if let TileBody::Kind2 { k2, .. } = &mut w.game.city.blocks[bi].tiles[k].body {
                k2.b_44 = k2.b_44.wrapping_add(delta);
            }
        }
    }
    // `Gang_fix_member_links` 0x6DF710: the last call of the in-play branch (no draws)
    crate::gang_member_links::gang_fix_member_links(w, w.gangs[i].boss);
    trim_lieutenant_areas(w, i);
    if recruit_missing {
        return Status::Partial("sim::gang_week_update; the new Hood of a gang with nobody left (0x6F1AC0 into +0x27C): no assets");
    }
    // run 29: the intel records 0x6DF4C0, the captives +0x17C (sim::captive_week), the members' move to the HQ and
    // the business gangsters' tile unlink (sim::takings) are wired; gang 0 of Week 25.011 is draw-exact (868)
    // run 30 B: 0x438580 after a member leaves, lieutenant cars with way-points, 0x6DF710 (EmuWeek goldens in
    // tests/run30_weekly.rs); the plan walk of the report virtual +0x160 is ported (tick::order_report)
    // run 30 I: its two unsaved week bytes +0x17A / +0x280 (World::lieutenant_week_flags, tests/run30_ltflags.rs)
    // gang 0 draw-exact against the emulator; the boss's goal list and grids +0x55C / +0x57C (his vt +4 to the HQ: run 31
    // E) are not saved. run 35 M3: the saved fields after `Week_end` equal the emulated original's on the three shipped saves (tests/run35_week_fields.rs)
    Status::Done
}

/// The out-of-game branch of `Gang_week_update` 0x6CFB30 (gang `+0x4CD` set; decomp l. 44-488, run 30 B; EmuWeek
/// golden `run30_weekly::out_of_game_golden`): no suspicion / hostility decay, intel, HQ check, wages, finance
/// close or records; the gang's people still get their weeklies:
/// 1. the captive records `+0x17C`: 0x4A79C0 alone (no talk test 0x4A7A10, `sim::captive_week`);
/// 2. the vehicles `+0x19C`: vt `+0x34` and the passenger lists `+0x28` freed (as in play);
/// 3. the goal list `+0x54` (0x5631B0) and the unsaved lists `+0x2DC` (members' `+0x84` bits 12-16 cleared) /
///    `+0x2FC` freed: none of them is in the World (empty after a load);
/// 4. the hood lists in the in-play order and with the same virtuals (pool `+0x13C`, candidates `+0x27C`, jail
///    `+0x15C`, lieutenants `+0xFC` / `+0x11C` with their takings, gangsters `+0x1BC`): `sim::takings`;
/// 5. the accountant `+0x488` and the lawyer `+0x48C` (vt `+0x50`, `staff_week`);
/// 6. `Gang_fix_member_links` 0x6DF710;
/// 7. as for every gang: the lieutenants' areas AND-ed with the presence grid ([`trim_lieutenant_areas`]).
pub fn gang_week_out_of_game(w: &mut World, i: usize, fix_g8: bool, fix_gw6: bool) -> Status {
    crate::captive_week::captives_week_out_of_game(w, i);
    crate::gang_week_update::vehicles_week(w, i);
    crate::takings::book_takings(w, i, fix_g8, fix_gw6);
    crate::gang_week_update::staff_week(w, i);
    crate::gang_member_links::gang_fix_member_links(w, w.gangs[i].boss);
    trim_lieutenant_areas(w, i);
    Status::Done
}

/// `Gang_week_update` 0x6D1335..0x6D13DF: a grid of the blocks where gang `i` is present (block `+0x6A + gang
/// +0xF8` != 0) is AND-ed (`BitGrid_and` 0x402D06, only when the sizes match) into the Lieutenant's Area grid
/// `+0x164` of every entry of the gang list `+0xFC` (`t1f_a`): a painted block the gang has left drops out of the
/// area. Returns the number of bits cleared. The branches 0x6D0499 / 0x6D04A7 that also jump to 0x6D1335 are the
/// in-play test (life flags / `+0x4CD`, [`gang_week_update`]); the temporary grid starts empty (`BitGrid_ctor`
/// 0x411C90 zeroes it; run 47 V2).
pub fn trim_lieutenant_areas(w: &mut World, i: usize) -> u32 {
    let si = w.gang_slot_index(i);
    let (bw, bh) = (w.game.city.blocks_w, w.game.city.blocks_h);
    let present: Vec<bool> = w.game.city.blocks.iter().map(|b| presence(b, si) != 0).collect();
    let Some(boss) = w.gangs.get(i).map(|g| g.boss) else { return 0 };
    let list = w.obj(boss).child_list("t1f_a").to_vec();
    let mut cleared = 0;
    for l in list {
        if let ObjData::T1F(p) = &mut w.obj_mut(l).data {
            let g = &mut p.grid;
            if (g.w, g.h) != (bw, bh) {
                continue;
            }
            for k in 0..(bw * bh) as usize {
                let m = 0x80u8 >> (k & 7);
                if let Some(b) = g.data.get_mut(k >> 3) {
                    if *b & m != 0 && !present.get(k).copied().unwrap_or(false) {
                        *b &= !m;
                        cleared += 1;
                    }
                }
            }
        }
    }
    cleared
}

/// (tile x, tile y) → (block, tile index) as `Map_tile_at` 0x664D50 finds the tile: block `(y / 5) · w + x / 5`, file
/// index `5 · (y % 5) + x % 5` (run 34 AC: it used the tiles' own position bytes `+4` / `+5`, which bug GX5 sets
/// wrong on a big building's inner tiles; equal on every other tile).
/// Run 81 g: keyed by u16 positions (a Fan large city's tiles past 255; the gang lists' saved bytes look up with
/// `u16::from`).
/// Run 82 f: computed per lookup (block `(y / 5) · w + x / 5`, file index `5 · (y % 5) + x % 5`, present when the
/// block has that many tiles) instead of a hash map of every tile built per call (128 000 entries on a Huge city);
/// the same answers as the map had.
pub(crate) fn tile_positions(w: &World) -> TilePositions {
    TilePositions {
        bw: (w.game.city.blocks_w as usize).max(1),
        counts: w.game.city.blocks.iter().map(|b| b.tiles.len().min(25) as u8).collect(),
    }
}

/// [`tile_positions`]: (tile x, tile y) → (block, file index).
pub(crate) struct TilePositions {
    bw: usize,
    /// Tiles per block (at most 25).
    counts: Vec<u8>,
}

impl TilePositions {
    pub(crate) fn get(&self, &(x, y): &(u16, u16)) -> Option<(usize, usize)> {
        let (x, y) = (usize::from(x), usize::from(y));
        if x / 5 >= self.bw {
            return None;
        }
        let bi = (y / 5) * self.bw + x / 5;
        let k = (y % 5) * 5 + x % 5;
        (k < usize::from(*self.counts.get(bi)?)).then_some((bi, k))
    }
}

/// `Gang_net_worth` 0x6DD2A0 of gang `i` (`sim::net_worth`), with the tile controllers resolved like `Block_week`.
/// Leaves `+0x56 = +0x5C − +0x5E` on the gang's legal businesses, as the original does.
pub fn net_worth(w: &mut World, i: usize) -> crate::net_worth::NetWorthParts {
    let refs = tile_refs(w);
    let ctrl_of = move |w: &World, bi: usize, k: usize| {
        let (c, o) = refs.get(&(bi as u32, k as u8)).copied().unwrap_or((Ref::Null, Ref::Null));
        let ci = ctrl_info(w, c);
        let t = &w.game.city.blocks[bi].tiles[k];
        let sh = match &t.body {
            TileBody::Kind3 { k3, .. } | TileBody::Kind9 { k3, .. } => {
                w.game.economy.businesses.get(usize::from(k3.b_44)).map_or(0, |r| share(r, ci.share_index, w.gang_bytes()))
            }
            _ => 0,
        };
        (ci.ctrl, o.obj().is_some(), sh)
    };
    crate::net_worth::gang_net_worth(w, i, &ctrl_of)
}

/// The controller of building tile `k` (file order) of block `bi` as [`net_worth`] sees it: (controller, the
/// controller's gang, has an owner, record share). Used by `sim::building_window`.
pub fn tile_controller(w: &World, bi: usize, k: usize) -> (Controller, Option<usize>, bool, i16) {
    let link = w.tile_links.find(bi, k);
    let (c, o) = link.map_or((Ref::Null, Ref::Null), |t| (t.f_2c, t.f_30));
    let ci = ctrl_info(w, c);
    let sh = match &w.game.city.blocks[bi].tiles[k].body {
        TileBody::Kind3 { k3, .. } | TileBody::Kind9 { k3, .. } => {
            w.game.economy.businesses.get(usize::from(k3.b_44)).map_or(0, |r| share(r, ci.share_index, w.gang_bytes()))
        }
        _ => 0,
    };
    (ci.ctrl, ci.gang, o.obj().is_some(), sh)
}

/// The newest history row of the loaded report for gang `g` (all six values), or `None` when the history is empty.
pub fn saved_history_row(w: &World, g: usize) -> Option<weekly_report::HistoryRow> {
    let r = &w.game.report;
    let n = r.v_320 as usize;
    if n == 0 || n > 8 {
        return None;
    }
    let at = crate::weekly_report::history_stride(w.gang_bytes()) * (n - 1) + 0x18 * g;
    let v = |k: usize| r.block_20.get(at + 4 * k..at + 4 * k + 4).map_or(0, |b| i32::from_le_bytes(b.try_into().unwrap()));
    Some(weekly_report::HistoryRow { net_worth: v(0), blocks: v(1), hoods: v(2), f_0c: v(3), f_10: v(4), suspicion: v(5) })
}

/// The new history column of gang `i` (`History_week` 0x43B370). `+0x10` = gang `+0x834`, the crimes of the week
/// ([`World::gang_week_crimes`]; not saved, so 0 in the first week after a load; the gang turns zero it later).
pub fn history_row(w: &mut World, i: usize) -> weekly_report::HistoryRow {
    let nw = net_worth(w, i).total();
    let blocks = w.game.city.blocks.iter().filter(|b| presence(b, i) != 0).count() as i32;
    let boss = w.gangs[i].boss;
    let advisors = ["t1a", "t1b"].iter().filter(|f| !w.obj(boss).child_list(f).is_empty()).count() as i32;
    let g = gang_data(w, i);
    weekly_report::HistoryRow {
        net_worth: nw,
        blocks,
        hoods: g.size as i32 - advisors,
        f_0c: crate::net_worth::gang_avg_9c(w, boss),
        f_10: w.gang_week_crimes[i],
        suspicion: i32::from(g.base.suspicion as i16),
    }
}

/// `History_week` 0x43B370 on the report history (save chunk 18: `block_20` = the 8 weeks, `v_320` count,
/// `v_324`). A gang whose life state (`+0x24` bits 27–29) is 2 has its column (by its byte `+0xF8`) cleared in
/// all 8 weeks (0x43B370 tests `(+0x24 & 0x38000000) == 0x10000000` for each slot, i.e. state 2 of the saved
/// bits 27–29 `bits_24b`; run 48 d. Gang 3 of the saves has state 2 and an all-zero column).
pub(crate) fn history_week(w: &mut World) -> Status {
    let mut h = weekly_report::History::default();
    let nb = w.gang_bytes();
    let stride = weekly_report::history_stride(nb);
    {
        let r = &w.game.report;
        h.count = r.v_320 as i32;
        h.f_324 = r.v_324 as i32;
        for (wk, row) in h.weeks.iter_mut().enumerate() {
            for (g, c) in row.iter_mut().enumerate().take(nb) {
                let at = stride * wk + 0x18 * g;
                let v = |k: usize| r.block_20.get(at + 4 * k..at + 4 * k + 4).map_or(0, |b| i32::from_le_bytes(b.try_into().unwrap()));
                *c = weekly_report::HistoryRow { net_worth: v(0), blocks: v(1), hoods: v(2), f_0c: v(3), f_10: v(4), suspicion: v(5) };
            }
        }
    }
    if !(0..=8).contains(&h.count) {
        return Status::Stub("history count out of range");
    }
    let rows: Vec<Option<weekly_report::HistoryRow>> = (0..nb).map(|g| Some(history_row(w, g))).collect();
    let gone: Vec<Option<usize>> = (0..nb)
        .map(|g| {
            let d = gang_data(w, g);
            (d.base.base.base.base.bits_24b == 2).then_some(usize::from(d.gang_index))
        })
        .collect();
    let blocks_1_18 = w.game.city.blocks.iter().filter(|b| (1..=18).contains(&(b.v_64 as i32))).count() as i32;
    h.push_week_of(&rows, &gone, blocks_1_18);
    let r = &mut w.game.report;
    r.v_320 = h.count as u32;
    r.v_324 = h.f_324 as u32;
    if r.block_20.len() < 8 * stride {
        r.block_20.resize(8 * stride, 0);
    }
    for (wk, row) in h.weeks.iter().enumerate() {
        for (g, c) in row.iter().enumerate().take(nb) {
            let at = stride * wk + 0x18 * g;
            for (k, v) in [c.net_worth, c.blocks, c.hoods, c.f_0c, c.f_10, c.suspicion].iter().enumerate() {
                r.block_20[at + 4 * k..at + 4 * k + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
    }
    Status::Done
}

/// The generated-city start writes a fresh first history row instead of retaining the template's eight rows.
/// `Game_new_city`'s saved start has one current row and zeroed older rows; use the same row builder as the weekly
/// `History_week` 0x43B370 so its counters and per-gang columns follow the live world.
fn reset_report_history(report: &mut formats::save::report::LastWeekReport) {
    report.v_320 = 0;
    report.v_324 = 0;
    report.block_20.fill(0);
}

pub fn new_city_history(w: &mut World) {
    reset_report_history(&mut w.game.report);
    let _ = history_week(w);
}

/// `Gang_ai_power` 0x6D5D70 for computer gang `i` (`gang_ai::power_assessment` with net worth 0x6DD2A0 and the
/// territory distance 0x413810 between the grids `+0x54C`).
fn ai_power(w: &mut World, i: usize, fix_gn1: bool) -> Status {
    let own_grid = territory_grid(gang_data(w, i)).clone();
    let mut views = vec![gang_ai::GangView::default(); w.gang_bytes()];
    for (g, v) in views.iter_mut().enumerate() {
        let nw = net_worth(w, g).total();
        let d = gang_data(w, g);
        let grid = territory_grid(d);
        *v = gang_ai::GangView {
            alive: !gang_out_flags(d),
            share: power_share_of(w, g),
            distance: crate::territory::distance(&own_grid, grid, fix_gn1),
            net_worth: nw,
            blocks: grid_count(grid),
            mayor_campaign: d.running_for_mayor != 0,
        };
    }
    let set = w.game.settings.g_25a8;
    let goal = gang_ai::VictoryGoal { mode: set[0] as u8, blocks: set[1] as i32, money: set[2] as i32, weeks: set[3] as i32, week: w.week() as i32 };
    let mut a = ai_gang(gang_data(w, i), i, w.gang_bytes());
    gang_ai::power_assessment(&mut a, &views, &goal);
    set_ai_gang(gang_data_mut(w, i), &a);
    Status::Done
}

/// `FbiSuspicion_week` 0x4F5860 for gang `i` (this = the F.B.I., argument = the gang object): skipped for a gang out
/// of the game (`+0x24 & 0x38000000`); a negative illegal income `+0x4F4` only zeroes `FBI +0x190 + 4i` (no suspicion,
/// no prosecution); else the increase ([`police::fbi_suspicion_increase`]: legal income `+0x4F0`, illegal income
/// `+0x4F4`, the gang's accountant `+0x488`) is added to the suspicion `+0x7C` (capped at 255) and stored in
/// `FBI +0x190 + 4i`. Above 200 the F.B.I. records a prosecution when the gang's record evidence `FBI +0x174 + 8i`
/// (i32) is below crime.txt row 0x12's (extortion) suspicion (game `+0x1944` = `+0x16F8 + 0x12 * 0x20 + 0x0C`, 20):
/// type byte `+0x170 + 8i` = 0x12, evidence = that suspicion. The next F.B.I. weekly turns the record into a raid on
/// the boss ([`crate::police_week::fbi_investigations`] step 1). Emulator goldens: run 35 H
/// (`tests/run35_fbi_suspicion.rs`). Fan large city (run 82 ak / al, not the original): the increase weighs the
/// illegal income x 3 / 5 ([`crate::map_size::MapSize::fbi_illegal_income`], `GX_FBI_AREA=0` turns it off).
pub fn fbi_suspicion_week(w: &mut World, i: usize, fbi: ObjId) -> Status {
    let g = gang_data(w, i);
    if gang_out_flags(g) {
        return Status::Skipped;
    }
    let advisor = accountant(w, i).and_then(|a| w.obj(a).data.hood_base().map(|h| h.intelligence));
    let inp = FbiInputs { ai: gang_is_ai(w, i), difficulty: crate::gang_difficulty::difficulty(w, i), f_4f0: g.legal_income as i32, f_4f4: g.illegal_income as i32, advisor_intelligence: advisor };
    if inp.f_4f4 < 0 {
        if let ObjData::T22(f) = &mut w.obj_mut(fbi).data {
            f.f_190[4 * i..4 * i + 4].fill(0);
        }
        return Status::Done;
    }
    // run 82 ak / al, Fan large-city rule: the formula weighs the illegal income x 3 / 5 on a large city
    let inp = FbiInputs { f_4f4: w.map_size().fbi_illegal_income(inp.f_4f4), ..inp };
    let inc = police::fbi_suspicion_increase(inp);
    let g = gang_data_mut(w, i);
    let s = police::add_suspicion(g.base.suspicion as i16, inc);
    g.base.suspicion = s as u16;
    let evidence = i32::from(w.tables.crimes.get(0x12).map_or(0, |c| c.suspicion));
    if let ObjData::T22(f) = &mut w.obj_mut(fbi).data {
        let o = 8 * i;
        if s > police::PROSECUTION_THRESHOLD && i32::from_le_bytes(f.f_170[o + 4..o + 8].try_into().unwrap()) < evidence {
            f.f_170[o] = 0x12;
            f.f_170[o + 4..o + 8].copy_from_slice(&evidence.to_le_bytes());
        }
        f.f_190[4 * i..4 * i + 4].copy_from_slice(&inc.to_le_bytes());
    }
    Status::Done
}

/// `Business_tally_week` 0x669390 (also the end of `Game_new_city` 0x654C50, after 0x6608E0; the legend window
/// 0x543630 reads the counts).
pub fn business_tally(w: &mut World) -> Status {
    let items = tally_items(w);
    let e = &w.game.economy;
    let tally = city_week::tally(e.businesses.len(), w.gang_bytes(), items);
    let e = &mut w.game.economy;
    business_tally_store(e, &tally);
    Status::Done
}

/// The buildings `Business_tally_week` 0x669390 counts: every anchor tile of kind 1..10 with a business record, as
/// (record, owner gang, controller gang) in block / tile order (also the Fan "Hold the city" rule, run 82 z).
pub fn tally_items(w: &World) -> Vec<(i32, Option<u8>, Option<u8>)> {
    let refs = tile_refs(w);
    let e = &w.game.economy;
    let first = e.group_first.map(|v| v as i32);
    let total = e.total as i32;
    let mut items = Vec::new();
    for (bi, b) in w.game.city.blocks.iter().enumerate() {
        for (k, t) in b.tiles.iter().enumerate() {
            if !(1..=10).contains(&t.kind) || is_linked(t.kind, t.a) {
                continue;
            }
            let sub = match &t.body {
                TileBody::Kind2 { k2, .. } | TileBody::Kind4 { k2, .. } => i32::from(k2.b_54),
                TileBody::Kind3 { k3, .. } | TileBody::Kind5 { k3, .. } => i32::from(k3.b_44),
                // `Charity_type` 0x55EBD0 = the dword `+0x44`; `Kind8_subtype` 0x6FD860 = the byte `+0x44`
                TileBody::Kind7 { v_44, .. } => v_44[0] as i32,
                TileBody::Kind8 { b_44, .. } => i32::from(*b_44),
                _ => 0,
            };
            let Some(rec) = city_week::tally_record(t.kind, sub, &first, total) else { continue };
            let (cr, or) = refs.get(&(bi as u32, k as u8)).copied().unwrap_or((Ref::Null, Ref::Null));
            let owner = or.obj().and_then(|o| gang_index_of(w, o)).map(|g| g as u8);
            let run = ctrl_info(w, cr).gang.map(|g| g as u8);
            items.push((rec, owner, run));
        }
    }
    items
}

fn business_tally_store(e: &mut formats::save::economy::Economy, tally: &city_week::Tally) {
    use crate::gang_slots::MAX_GANGS;
    use formats::save::objects::GangTable;
    let pack = |v: &[u16; MAX_GANGS]| {
        let mut out = GangTable::<16>::default();
        for g in 0..MAX_GANGS {
            out[2 * g..2 * g + 2].copy_from_slice(&v[g].to_le_bytes());
        }
        out
    };
    let pack32 = |v: &[i32; MAX_GANGS]| {
        let mut out = GangTable::<32>::default();
        for g in 0..MAX_GANGS {
            out[4 * g..4 * g + 4].copy_from_slice(&v[g].to_le_bytes());
        }
        out
    };
    for (r, b) in e.businesses.iter_mut().enumerate() {
        b.b_70 = pack(&tally.run[r]);
        b.b_78 = pack(&tally.owned[r]);
    }
    for (r, b) in e.illegal.iter_mut().enumerate() {
        if let (Some(run), Some(own)) = (tally.illegal_run.get(r), tally.illegal_owned.get(r)) {
            b.b_56 = pack(run);
            b.b_5e = pack(own);
        }
    }
    e.e_74 = pack32(&tally.owned_total);
    e.e_84 = pack32(&tally.run_total);
}

/// `Junction_clear_week` 0x47F150 on every junction of game `+0x6F78` (`Week_end` step 22, before the vehicles'
/// weekly and `World_cleanup_week`): its vehicle queue (head `+0x18`, tail `+0x1C`) is unlinked from the head, each
/// vehicle losing its links `+0x134` / `+0x138` and bit 0x40 of `+0x140`, and the queue ends are cleared. So no
/// junction names a car the week end deletes (run 34 S: the emulator empties a queue holding a deleted detective's
/// car and one holding a live free truck alike; this was BUGS.md GW7's junction part). Returns the vehicles unlinked.
pub fn junctions_clear_week(w: &mut World) -> u32 {
    use crate::tick::vehicle_slots_run::{load_junction, pack_140, set_link, unpack_140};
    let mut n = 0;
    for i in 0..w.game.city.slots.len() {
        let Some(j) = load_junction(&w.game, &w.game_links, &w.objects, i) else { continue };
        for &v in &j.queue {
            let o = &mut w.objects[v as usize];
            set_link(&mut o.links, "+0x134", [0; 3], None);
            set_link(&mut o.links, "+0x138", [0; 3], None);
            let b = match &mut o.data {
                ObjData::Tram(x) => Some(&mut x.base.bits_140),
                ObjData::Truck(x) => Some(&mut x.base.bits_140),
                ObjData::Car(x) => Some(&mut x.base.bits_140),
                _ => None,
            };
            if let Some(b) = b {
                *b = pack_140(unpack_140(*b) & !0x40);
            }
            n += 1;
        }
        w.game_links.junction_set(false, i as u32, None);
        w.game_links.junction_set(true, i as u32, None);
    }
    n
}

/// `Junction_week` 0x624550 (= `Bird_respawn`, tick/birds.rs) on every flock of list `+0xC4`: new tile, direction,
/// the followers' sub-tile bytes (8 draws), and the facing bytes `+0x0E` / `+0x10` of the leader and both followers
/// from the game tables `+0x94C` / `+0x955` (`tick::goals::facing8`; the emulator bird golden covers respawns).
fn junctions_week(w: &mut World, c: &mut WeekCounts) -> Status {
    let ids = w.lists.junctions.clone();
    for id in ids {
        let p = population::place_junction_in(w.rule_size(), &mut w.rng);
        let (d, d2) = crate::tick::goals::facing8(p.dir.0, p.dir.1);
        if let ObjData::Junction(j) = &mut w.obj_mut(id).data {
            j.base.pos.x = p.tile.0;
            j.base.pos.y = p.tile.1;
            j.base.pos.f_4 = 0x30;
            j.base.pos.f_5 = 0x30;
            (j.base.f_0e, j.base.f_10) = (d, d2);
            j.f_24 = p.dir.0 as u32;
            j.f_28 = p.dir.1 as u32;
            // The followers are `+0x2C` and `+0x30` (load order; the tick adapter uses the same).
            for (m, (s4, s5)) in [(&mut j.b, p.marker_a), (&mut j.c, p.marker_b)] {
                if let Some(m) = m.as_mut() {
                    m.base.pos.x = p.tile.0;
                    m.base.pos.y = p.tile.1;
                    m.base.pos.f_4 = s4;
                    m.base.pos.f_5 = s5;
                    (m.base.f_0e, m.base.f_10) = (d, d2);
                }
            }
            c.junctions_moved += 1;
        }
        // run 68 h: each `SetPos` is `Entity_set_pos` 0x7125C0 (vt `+4` of both classes): the leader, then `+0x2C`,
        // then `+0x30` leave their tiles and join the head of the new one at once (was: the leader at the next sync)
        if let ObjData::Junction(j) = &w.obj(id).data {
            let nums = crate::tick::run::birds::follower_numbers(j);
            w.bird_placed(id, None, p.tile);
            for k in nums.into_iter().flatten() {
                w.bird_placed(id, Some(k), p.tile);
            }
        }
    }
    Status::Done
}

/// `PowerShare_week` 0x6608E0 → game `+0x2598`.
pub(crate) fn power_share(w: &mut World) -> Status {
    let ins: Vec<Option<PowerInputs>> = (0..w.gang_bytes())
        .map(|i| {
            let g = gang_data(w, i);
            (!gang_out_flags(g)).then(|| PowerInputs {
                cash: g.cash as i32,
                people: crate::hoods::gang_size(w, w.gangs[i].boss),
                grid_bits: grid_count(territory_grid(g)),
            })
        })
        .collect();
    let shares = weekly_report::power_shares_of(&ins);
    for (i, s) in shares.iter().enumerate() {
        w.game.city.g_2598[4 * i..4 * i + 4].copy_from_slice(&s.to_le_bytes());
    }
    Status::Done
}

/// The power share of gang `i` (game `+0x2598 + 4i`).
pub fn power_share_of(w: &World, i: usize) -> i32 {
    let b = &w.game.city.g_2598;
    i32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]])
}

fn ai_gang(g: &Gang, i: usize, gangs: usize) -> AiGang {
    AiGang {
        index: i,
        gangs,
        hostility: gang_hostility(g),
        last_hostility: g.diplomacy_hostility.bytes(),
        stance: g.stance.bytes(),
        prev_stance: g.last_stance.bytes(),
        stance_weight: g.stance_weight.bytes(),
        power: g.ai_power.0,
        personality: Personality::from_bytes(g.personality),
    }
}

fn set_ai_gang(g: &mut Gang, a: &AiGang) {
    set_gang_hostility(g, a.hostility);
    g.diplomacy_hostility = crate::gang_slots::GangBytes(a.last_hostility);
    g.stance = crate::gang_slots::GangBytes(a.stance);
    g.last_stance = crate::gang_slots::GangBytes(a.prev_stance);
    g.stance_weight = crate::gang_slots::GangBytes(a.stance_weight);
    g.ai_power = formats::save::objects::GangWords(a.power);
}

/// The grudge memory at the end of both the human and the AI turn (`gang_ai::apply_hostility_memory`).
pub(crate) fn hostility_memory(g: &mut Gang) {
    let mut rows = [[0u8; 4]; 4];
    for (k, r) in rows.iter_mut().enumerate() {
        r.copy_from_slice(&g.hostility_memory[4 * k..4 * k + 4]);
    }
    let mut h = gang_hostility(g);
    gang_ai::apply_hostility_memory(&mut h, &mut rows);
    set_gang_hostility(g, h);
    for (k, r) in rows.iter().enumerate() {
        g.hostility_memory[4 * k..4 * k + 4].copy_from_slice(r);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Goods, game end, crime events
// ---------------------------------------------------------------------------------------------------------------

/// Index in `GangSlot::stats` (the ledger from `+0x20` on) of ledger offset `off`.
const fn ledger(off: usize) -> usize {
    (off - 0x20) / 4
}

/// `GoodsWeek` 0x41E260 on gang `i`'s ledger (game `+0x84A4 + 0x8C·i`, `GangSlot::stats` = ledger `+0x20..+0x88`).
/// Nothing at all (no storage, no backlog, no sale) when the delivery list is empty or the ledger has no gang
/// (`+0x88`; disassembly 0x41E26B..0x41E27D). Else:
/// 1. every delivery item through `GoodsDelivery_count` 0x41E140, called again when it returns 0: an arrived item
///    (`+4` bit 0x10) adds its amount to the pending counter (`+0x40 + 4 good`, flag bit 2: `+0x64 + 4 good`); one
///    still under way gets the per-good update 0x41F3D0 / 0x41F5D0 / 0x41F7D0 (`goods_delivery::goods_update_world`:
///    stored in or sold at its destination), which failing marks it arrived (so the second call counts it pending);
/// 2.–4. the storage passes ([`crate::goods_ledger::goods_week_storage`]);
/// 5. the list freed; 6. pending → backlog; 7. the sale.
fn goods_week(w: &mut World, i: usize, c: &mut WeekCounts) -> Status {
    let first = [ledger(0x40), ledger(0x44), ledger(0x48)];
    let second = [ledger(0x64), ledger(0x68), ledger(0x6C)];
    if w.gangs[i].deliveries.is_empty() || w.gangs[i].stats_88 == crate::world::Ref::Null {
        return Status::Done;
    }
    // 1. Deliveries: item = {object, u32 flags `+4` (`bits_4`, its low byte the only saved one), u8 amount `+8`
    // (`f_8`)}: `Holding_load` 0x419530 / `Holding_save` 0x419460 (run 48 d).
    for j in 0..w.gangs[i].deliveries.len() {
        let d = w.gangs[i].deliveries[j].clone();
        let kind = usize::from(d.bits_4 & 3);
        if kind == 3 {
            continue;
        }
        if d.bits_4 & 0x10 == 0 {
            c.deliveries_not_updated += 1;
            let it = crate::goods_delivery::DeliveryItem {
                vehicle: d.vehicle.0 + 1,
                flags: u32::from(d.bits_4),
                amount: d.f_8,
                from: [d.f_9, d.f_a],
                to: [d.f_b, d.f_c],
            };
            if crate::goods_delivery::goods_update_world(w, i, &it) {
                continue;
            }
            w.gangs[i].deliveries[j].bits_4 |= 0x10;
        }
        let slot = if d.bits_4 & 4 != 0 { second[kind] } else { first[kind] };
        let v = &mut w.gangs[i].stats[slot];
        *v = v.wrapping_add(u32::from(d.f_8));
    }
    // 2.–4. Storage passes.
    let st = &w.gangs[i].stats;
    if (0..3).any(|k| st[first[k]].wrapping_add(st[second[k]]) != 0) {
        c.goods_passes_not_done += 1;
        crate::goods_ledger::goods_week_storage(w, i);
    }
    let deliveries = w.gangs[i].deliveries.clone();
    // 5. The delivery list is freed (each record's object through its vtable +8, decomp/all/0x00410000.c l.7631):
    // the vehicle's 0x618CD0 retires it into game list +0x24 (run 15 vehicle15, was `remove_object`).
    for d in &deliveries {
        crate::vehicle_retire::retire_vehicle(w, d.vehicle, false);
    }
    // 6. Pending → backlog.
    let st = &mut w.gangs[i].stats;
    for k in 0..3 {
        let b1 = ledger(0x4C) + k;
        let b2 = ledger(0x70) + k;
        st[b1] = st[b1].wrapping_add(st[first[k]]);
        st[b2] = st[b2].wrapping_add(st[second[k]]);
    }
    // 7. Sale of the quantities +0x7C..+0x84.
    let sold = [ledger(0x7C), ledger(0x80), ledger(0x84)].map(|k| st[k] as i32);
    let income = crate::goods::sale_income(sold);
    let g = gang_data_mut(w, i);
    add_i32(&mut g.other_income, income);
    add_i32(&mut g.cash, income);
    Status::Done
}

/// The history row of `g_last_week_report` (save chunk 18 `block_20` = report `+0x20`, 0x60 bytes per week, 0x18
/// per gang) of the latest week (`+0x320` count − 1).
fn last_history_row(w: &World, g: usize) -> game_end::HistoryRow {
    let r = &w.game.report;
    let n = r.v_320 as usize;
    if n == 0 {
        return game_end::HistoryRow::default();
    }
    let at = crate::weekly_report::history_stride(w.gang_bytes()) * (n - 1) + 0x18 * g;
    let v = |k: usize| r.block_20.get(at + 4 * k..at + 4 * k + 4).map_or(0, |b| i32::from_le_bytes(b.try_into().unwrap()));
    game_end::HistoryRow { net_worth: v(0), blocks: v(1), hoods: v(2) }
}

/// `GameEnd_check` 0x666F40 on the newest history rows (pushed by `History_week` just before). Game `+0x210` (the player's gang pointer) is taken as the
/// local player's gang `+0x505`: `Game_load` 0x450F80 sets `+0x210` = slot `+0x1FC + 4 * (+0x505)` (switch on
/// `+0x505`, run 48 d); only the GX9 breakaway's alive byte can corrupt it (run 50 c3: `crate::player_pointer`,
/// the player's gang then read a few bytes below the real object, emulator case succ3).
fn game_end_check(w: &mut World, fix_g4: bool) -> game_end::Ending {
    let me = usize::from(w.values.g_505).min(3);
    let set = w.game.settings.g_25a8;
    // Bug GX9 (run 50 c3): the breakaway's "slot 4" alive byte over the low byte of `+0x210`: the player's gang is
    // then read a few bytes below the real object (`crate::player_pointer`; out flags `+0x24` fall outside it: 0)
    let shift = crate::player_pointer::shift(w);
    let player_override = shift.map(|s| {
        use crate::player_pointer::{read_u32, read_u8};
        let d = gang_data(w, me);
        game_end::GangState {
            out: read_u32(d, s, 0x24) & 0x3800_0000 != 0,
            rival: [false; crate::gang_slots::MAX_GANGS],
            f_4cc: read_u8(d, s, 0x4CC) != 0,
            f_4cd: read_u8(d, s, 0x4CD) != 0,
            f_4e8: read_u32(d, s, 0x4E8) as i32,
            cash: read_u32(d, s, 0x514) as i32,
        }
    });
    let nb = w.gang_bytes();
    let gangs: Vec<game_end::GangState> = (0..nb).map(|g| {
        let d = gang_data(w, g);
        game_end::GangState {
            out: gang_out_flags(d),
            rival: d.stance.bytes().map(|b| b != 0),
            f_4cc: d.f_4cc != 0,
            f_4cd: d.out_of_game != 0,
            f_4e8: d.lawyer_weeks as i32,
            cash: d.cash as i32,
        }
    }).collect();
    let inp = game_end::EndInputs {
        me,
        alive: (0..nb).map(|g| gang_alive(w, g)).collect(),
        gangs,
        player: Some(me),
        player_override,
        objective: game_end::Objective::from_byte(set[0] as u8),
        target_blocks: set[1] as i32,
        target_money: set[2] as i32,
        target_week: set[3] as i32,
        week: w.week() as i32,
        last_week: (0..nb).map(|g| last_history_row(w, g)).collect(),
    };
    // The game's +0x4E4 bonus for some endings is not kept (the field is not saved), except through the GX9 pointer,
    // where it lands on saved bytes of the gang (emulator case succ3: personality bytes 1..4).
    let e = game_end::check_game_end_with(&inp, &mut w.crt, fix_g4);
    if let (Some(s), Some(v)) = (shift, e.gang_4e4) {
        crate::player_pointer::write_u32(gang_data_mut(w, me), s, 0x4E4, v as u32);
    }
    e
}

fn hood_base_mut(d: &mut ObjData) -> Option<&mut formats::save::objects::person::HoodBase> {
    use ObjData::*;
    Some(match d {
        T1A(p) => &mut p.base,
        T1B(p) => &mut p.base,
        T1C(p) => &mut p.base.base,
        Hood(p) => &mut p.base,
        Gang(p) => &mut p.base,
        T1F(p) => &mut p.base.base.base,
        _ => return None,
    })
}

/// A crime-event person from a world object (the fields `sim::crime_events` reads).
fn ce_person(w: &World, o: ObjId) -> crate::crime_events::Person {
    let d = &w.obj(o).data;
    let a = d.actor();
    let hb = d.hood_base();
    crate::crime_events::Person {
        life: d.life_state().unwrap_or(0),
        // +0x24 bit 15 = saved actor bit byte 5; +0x64 bit 16 = `order_chain::WITNESS` of the saved civilian bytes.
        on_jury: a.is_some_and(|a| a.bits_24.0.get(5).is_some_and(|&b| b & 1 != 0)),
        witness: crate::tick::order_chain::flags64(w, o) & crate::tick::order_chain::WITNESS != 0,
        f84: hb.map_or(0xF, |h| h.flags),
        suspicion: hb.map_or(0, |h| h.suspicion as i16),
        in_gang: w.obj(o).link("+0x74").and_then(|r| r.obj()).is_some(),
        hostility: a.map_or([0; 8], |a| a.hostility.bytes()),
        fear: a.map_or([0; 8], |a| a.fear.bytes()),
    }
}

/// The people of [`crime_events_week`]'s model: one [`crate::crime_events::Person`] per World object.
#[derive(Default)]
struct EventPeople {
    idx: HashMap<ObjId, usize>,
    ids: Vec<ObjId>,
    people: Vec<crate::crime_events::Person>,
}

impl EventPeople {
    fn of(&mut self, w: &World, o: ObjId) -> usize {
        if let Some(&i) = self.idx.get(&o) {
            return i;
        }
        self.people.push(ce_person(w, o));
        self.ids.push(o);
        self.idx.insert(o, self.ids.len() - 1);
        self.ids.len() - 1
    }
}

/// Reads the World event `e`'s state, evidence and links (perpetrators, witnesses, jurors, victim, investigator,
/// judge, attorney) into `ev`; returns the investigator object.
fn event_links(
    w: &World,
    e: ObjId,
    ev: &mut crate::crime_events::CrimeEvent,
    pp: &mut EventPeople,
    judges: &[ObjId],
    attorneys: &[ObjId],
) -> Option<ObjId> {
    let o = w.obj(e);
    if let ObjData::CrimeEvent(d) = &o.data {
        ev.state = d.bits_14a;
        ev.evidence = d.evidence as i32;
    }
    let many = |field: &str| -> Vec<ObjId> { o.links.iter().filter(|l| l.field == field).filter_map(|l| l.target.obj()).collect() };
    let one = |field: &str| o.link(field).and_then(|r| r.obj());
    let (inv, victim) = (one("+0x2C"), one("+0x44"));
    ev.judge = one("+0x30").and_then(|j| judges.iter().position(|&x| x == j));
    ev.attorney = one("+0x34").and_then(|j| attorneys.iter().position(|&x| x == j));
    ev.perps = many("+0x10").into_iter().map(|p| pp.of(w, p)).collect();
    ev.witnesses = many("+0x1C").into_iter().map(|p| pp.of(w, p)).collect();
    ev.jurors = many("+0x3C").into_iter().map(|p| pp.of(w, p)).collect();
    ev.victim = victim.map(|p| pp.of(w, p));
    ev.investigator = inv.map(|p| pp.of(w, p));
    inv
}

/// [`crime_events_week`] on the police (`fbi` false) or FBI events alone (tests: emulator golden `run24_police`).
pub fn crime_events_week_of(w: &mut World, fbi: bool) -> Option<WeekCounts> {
    let owner = if fbi { w.lists.t22 } else { w.lists.t21 }?;
    let mut c = WeekCounts::default();
    crime_events_week(w, owner, &mut c, false);
    Some(c)
}

/// The crime-event part of the police (0x56D5E0) / FBI (0x4F4340) weekly method on the events of `owner`
/// (game `+0x29C` / `+0x2A0`). Wired: the per-state loop (duplicates, dropped-event timers, deletions with
/// `CrimeEvent_release_all` 0x724DD0, `police_week::release_model`) and `CrimeEvent_week` 0x723DA0 (age, racket
/// check 0x723E50, `CrimeEvent_update` 0x723FC0). The investigators' weekly methods and the custody list are their
/// own steps before this one (`police_week::detectives_week`, `fbi_leaders_week`, `custody_week`). The police's
/// cop-killer decrement after 0x724DD0 is dead code in the original (it loops over the perpetrator count that
/// 0x724DD0 zeroed). The person flags "on a jury" (bit byte 5) and "witness" (+0x64 bit 16) are read from / written
/// to the saved bits. Court cases: chunk 16 (`court_week::has_case`).
///
/// `fix_gw5` (BUGS.md GW5): the deleted events are also dropped from the `+0x9C` lists of the type-0x23 objects.
fn crime_events_week(w: &mut World, owner: ObjId, c: &mut WeekCounts, fix_gw5: bool) -> Status {
    use crate::crime_events as ce;
    let events: Vec<ObjId> = w.obj(owner).child_list("events").to_vec();
    // The FBI's duplicate test also compares the positions (0x6090F0: x, y, `+4`, `+5`); the police's does not.
    let fbi = w.lists.t22 == Some(owner);
    // `CrimeEvent_week` 0x723DA0 runs `CrimeEvent_cleanup` 0x724770 (after the age step, before the racket check)
    // per event, in list order, on every event the per-state loop does not skip (dropped / state 6 / duplicate
    // pending ones are not cleaned). So a pending event's duplicate test sees the earlier events cleaned and the
    // later ones (and itself) not yet, and a perpetrator retired by an earlier event's release (0x724DD0) is
    // dropped by the clean-up of a later one (emulator golden `run24_police`).
    let mut pp = EventPeople::default();
    let judges_ids = w.lists.t15.clone();
    let attorneys_ids = w.lists.t16.clone();
    let i32_at = |b: &[u8], k: usize| i32::from_le_bytes(b[4 * k..4 * k + 4].try_into().unwrap());
    let mut judges: Vec<ce::Officer> = judges_ids
        .iter()
        .map(|&j| match &w.obj(j).data {
            ObjData::T15(t) => ce::Officer { cases: std::array::from_fn(|k| i32_at(&t.f_70[..], k)) },
            _ => ce::Officer::default(),
        })
        .collect();
    let mut attorneys: Vec<ce::Officer> = attorneys_ids
        .iter()
        .map(|&j| match &w.obj(j).data {
            ObjData::T16(t) => ce::Officer { cases: std::array::from_fn(|k| i32_at(&t.f_74[..], k)) },
            _ => ce::Officer::default(),
        })
        .collect();
    // The jury pool: game list +0x27C.
    let jury_pool: Vec<usize> = w.lists.actors.clone().into_iter().map(|o| pp.of(w, o)).collect();
    let positions = tile_positions(w);
    let size = w.map_size();

    // Convert the events.
    let mut evs: Vec<(ObjId, ce::CrimeEvent, Option<ObjId>)> = Vec::new();
    let mut pos6: Vec<[u8; 6]> = Vec::new();
    for &e in &events {
        let ObjData::CrimeEvent(d) = &w.obj(e).data else { continue };
        let mut ev = ce::CrimeEvent::new(d.crime_type, d.event_id, 0, 0);
        ev.x = d.pos.x;
        ev.y = d.pos.y;
        // The saved bytes `bits_14b` / `bits_14c` are the age (bits 5–6) and the announced flag (bit 7) of +0x14:
        // `CrimeEvent_load` 0x723100 stores `(b << 5) & 0x60` (0x723179) and `(c << 7) & 0x80` (0x7231A7); run 48 d.
        ev.age = d.bits_14b;
        ev.announced = d.bits_14c != 0;
        ev.owner = d.owner as i32;
        ev.timer = d.weeks_left;
        ev.room = d.room;
        let (x, y) = (d.pos.x.to_le_bytes(), d.pos.y.to_le_bytes());
        pos6.push([x[0], x[1], y[0], y[1], d.pos.f_4, d.pos.f_5]);
        let inv = event_links(w, e, &mut ev, &mut pp, &judges_ids, &attorneys_ids);
        evs.push((e, ev, inv));
    }

    let crimes = w.tables.crimes.clone();
    let investigation = move |k: u8| crimes.get(usize::from(k)).map_or(0, |t| t.investigation);
    let mut deleted: Vec<ObjId> = Vec::new();
    // CrimeEvent_release_all 0x724DD0 (expired dropped events and state 6, police_week::release_model): witnesses
    // whose +0x64 bits 13-15 are cleared on the World afterwards (the perpetrators are retired in the loop).
    let mut released_witnesses: Vec<usize> = Vec::new();
    // Court cases are saved (chunk 16, CourtCases_find 0x485800).
    let has_case: Vec<bool> = evs.iter().map(|(_, ev, _)| crate::court_week::has_case(w, ev.id)).collect();
    let mut rng = w.rng;
    let alive: Vec<bool> = evs.iter().map(|(_, _, inv)| inv.is_some_and(|o| w.obj(o).data.life_state() == Some(0) && !w.is_removed(o))).collect();
    let business_at: Vec<Option<u8>> = evs
        .iter()
        .map(|(_, ev, _)| {
            let (bi, t) = positions.get(&(size.wrap_pos(i32::from(ev.x)), size.wrap_pos(i32::from(ev.y))))?;
            match &w.game.city.blocks[bi].tiles[t].body {
                TileBody::Kind2 { k2, .. } => Some(k2.b_54),
                _ => None,
            }
        })
        .collect();
    for k in 0..evs.len() {
        match evs[k].1.state {
            ce::state::PENDING => {
                // Any other event still in the list: same type, victim and perpetrators (count and order); the
                // FBI's also on the same position (0x6090F0).
                let dup = (0..evs.len()).any(|j| {
                    j != k && !deleted.contains(&evs[j].0) && ce::is_duplicate(&evs[k].1, &evs[j].1) && (!fbi || pos6[k] == pos6[j])
                });
                if dup {
                    deleted.push(evs[k].0);
                    continue;
                }
            }
            ce::state::DROPPED | 6 => {
                if evs[k].1.state == ce::state::DROPPED && evs[k].1.timer != 0 {
                    evs[k].1.timer -= 1;
                    continue;
                }
                // CrimeEvent_release_all 0x724DD0, here and now: a released perpetrator is retired before the
                // clean-up of the later events.
                deleted.push(evs[k].0);
                released_witnesses.extend(evs[k].1.witnesses.iter().copied());
                for p in crate::police_week::release_model(&evs[k].1, &mut pp.people, &mut judges, &mut attorneys) {
                    crate::police_week::release_delete(w, pp.ids[p]);
                }
                continue;
            }
            _ => {}
        }
        // CrimeEvent_week 0x723DA0: age, clean-up 0x724770 (on the World, the event read back), rackets, update.
        if evs[k].1.age != 0 {
            evs[k].1.age -= 1;
        }
        let (old_wit, old_jur) = (evs[k].1.witnesses.clone(), evs[k].1.jurors.clone());
        crate::fix_refs::crime_event_cleanup(w, evs[k].0);
        evs[k].2 = event_links(w, evs[k].0, &mut evs[k].1, &mut pp, &judges_ids, &attorneys_ids);
        // The people the clean-up let go: witness flag cleared; a juror's flag as the World has it now (a replaced
        // juror followed by id keeps his bits).
        for p in old_wit.into_iter().filter(|p| !evs[k].1.witnesses.contains(p)) {
            pp.people[p].witness = false;
        }
        for p in old_jur.into_iter().filter(|p| !evs[k].1.jurors.contains(p)) {
            pp.people[p].on_jury = ce_person(w, pp.ids[p]).on_jury;
        }
        let mut court = ce::Court { gangs: w.gang_bytes(), people: &mut pp.people, civilians: &jury_pool, judges: &mut judges, attorneys: &mut attorneys, investigation: &investigation };
        let ev = &mut evs[k].1;
        if (0x2C..=0x39).contains(&ev.kind) {
            ce::racket_week(ev, business_at[k], alive[k]);
        }
        if ce::is_updated(ev.kind) {
            ce::update(ev, &mut court, &mut rng, has_case[k], alive[k]);
            c.crime_events_updated += 1;
        }
    }
    w.rng = rng;
    c.crime_events_deleted += deleted.len() as u32;

    // Write back.
    let set = |o: &mut crate::world::Object, field: &'static str, v: Option<ObjId>| {
        let target = v.map_or(Ref::Null, Ref::To);
        match o.links.iter_mut().find(|l| l.field == field) {
            Some(l) => l.target = target,
            None => o.links.push(crate::world::Link { field, at: [0; 3], target }),
        }
    };
    for (e, ev, _) in &evs {
        if deleted.contains(e) {
            continue;
        }
        let o = w.obj_mut(*e);
        if let ObjData::CrimeEvent(d) = &mut o.data {
            d.bits_14a = ev.state;
            d.bits_14b = ev.age;
            d.evidence = ev.evidence as u32;
            d.weeks_left = ev.timer;
        }
        set(o, "+0x30", ev.judge.map(|j| judges_ids[j]));
        set(o, "+0x34", ev.attorney.map(|j| attorneys_ids[j]));
        o.links.retain(|l| l.field != "+0x3C");
        for (k, &p) in ev.jurors.iter().enumerate() {
            o.links.push(crate::world::Link { field: "+0x3C", at: [k as u32, 0, 0], target: Ref::To(pp.ids[p]) });
        }
    }
    for (k, p) in pp.people.iter().enumerate() {
        if let Some(hb) = hood_base_mut(&mut w.obj_mut(pp.ids[k]).data) {
            hb.flags = p.f84;
            hb.suspicion = p.suspicion as u16;
        }
        // The jury flag (+0x24 bit 15, bit byte 5; a juror leaving also clears bits 24-26, byte 6, as 0x5A48E0) and
        // the witness flag (+0x64 bit 16), written only when they changed.
        let now = ce_person(w, pp.ids[k]);
        if now.on_jury != p.on_jury {
            if let Some(a) = w.obj_mut(pp.ids[k]).data.actor_mut() {
                if let Some(b) = a.bits_24.0.get_mut(5) {
                    *b = u8::from(p.on_jury);
                }
                if !p.on_jury {
                    if let Some(b) = a.bits_24.0.get_mut(6) {
                        *b = 0;
                    }
                }
            }
        }
        if now.witness != p.witness {
            let f = crate::tick::order_chain::flags64(w, pp.ids[k]);
            let f = if p.witness { f | crate::tick::order_chain::WITNESS } else { f & !crate::tick::order_chain::WITNESS };
            crate::tick::order_chain::set_flags64(w, pp.ids[k], f);
        }
    }
    for (j, o) in judges.iter().enumerate() {
        if let ObjData::T15(t) = &mut w.obj_mut(judges_ids[j]).data {
            for g in 0..crate::gang_slots::MAX_GANGS {
                t.f_70[4 * g..4 * g + 4].copy_from_slice(&o.cases[g].to_le_bytes());
            }
        }
    }
    for (j, o) in attorneys.iter().enumerate() {
        if let ObjData::T16(t) = &mut w.obj_mut(attorneys_ids[j]).data {
            for g in 0..crate::gang_slots::MAX_GANGS {
                t.f_74[4 * g..4 * g + 4].copy_from_slice(&o.cases[g].to_le_bytes());
            }
        }
    }
    // The World-only part of the releases left for the end: witness bits 13-15.
    for &p in &released_witnesses {
        crate::police_week::release_witness(w, pp.ids[p]);
    }
    if fix_gw5 {
        drop_t23_event_entries(w, &deleted);
    }
    for e in deleted {
        w.remove_object(e);
    }
    Status::Done
}

/// Fix of BUGS.md GW5: takes the `deleted` crime events out of the event list `+0x9C` of every type-0x23 object
/// (entries renumbered in list order). The original leaves them there (`CrimeEvent_dtor` 0x723040 does not unlink
/// them; the group removes dispatched entries and clears its queue at its weekly reset). Returns the number dropped.
pub fn drop_t23_event_entries(w: &mut World, deleted: &[ObjId]) -> usize {
    let mut n = 0;
    for t in w.lists.t23.clone() {
        let o = w.obj_mut(t);
        let before = o.links.len();
        o.links.retain(|l| !(l.field == "+0x9C" && matches!(l.target, Ref::To(e) if deleted.contains(&e))));
        if o.links.len() == before {
            continue;
        }
        n += before - o.links.len();
        let mut list: Vec<&mut crate::world::Link> = o.links.iter_mut().filter(|l| l.field == "+0x9C").collect();
        list.sort_by_key(|l| l.at[0]);
        for (i, l) in list.into_iter().enumerate() {
            l.at[0] = i as u32;
        }
    }
    n
}

// ---------------------------------------------------------------------------------------------------------------
// The turn
// ---------------------------------------------------------------------------------------------------------------

/// Runs one week on the world: `Week_end` 0x65FA00, then (with `opts.ai_turn`) the week-processing screen.
pub fn run_week(world: &mut World, opts: &WeekOptions) -> WeekReport {
    run_week_with_ending(world, opts, &mut |_, _| {})
}

/// Run the normal weekly turn, with the front end's score writer at the same point as `HallOfFame_add`
/// (0x667DA0): after the end checks but before deferred human-gang succession.
pub fn run_week_with_ending(
    world: &mut World,
    opts: &WeekOptions,
    at_ending: &mut dyn FnMut(&mut World, Option<u8>),
) -> WeekReport {
    let pair_trace = std::env::var_os("WF_TRACE_PAIRS").is_some();
    let pair_snapshot = |w: &World| -> Vec<(usize, Option<u32>, u32, usize)> {
        w.objects.iter().enumerate().filter_map(|(i, o)| match &o.data {
            ObjData::T1B(p) => Some((i, o.game_id, p.f_124, p.pairs.len())),
            _ => None,
        }).collect()
    };
    let pairs_before_flush = pair_trace.then(|| pair_snapshot(world));
    // run 73 d: the week code reads the residents' route steps and goal links
    world.objects.flush_all();
    if let Some(before) = &pairs_before_flush {
        for &(i, id, serial, len) in before {
            if let Some(o) = world.objects.get(i) {
                if let ObjData::T1B(p) = &o.data {
                    if (serial, len) != (p.f_124, p.pairs.len()) {
                        eprintln!("PAIR_FLUSH id={} serial={}->{} len={}->{}", id.unwrap_or(i as u32), serial, p.f_124, len, p.pairs.len());
                    }
                }
            }
        }
    }
    world.week_news.clear();
    world.week_msg_owners.clear();
    let mut run = Run { w: world, rep: WeekReport::default() };
    week_end(&mut run, opts, at_ending);
    if std::env::var_os("EO_SEEDS").is_some() {
        eprintln!("EOSEED after Week_end {:08x}", run.w.rng.seed);
    }
    // News_build 0x596640 runs when the organiser opens after Week_end (0x5FD8A0 from Organiser_open, before "Hit the
    // streets!" and its week processing; run 34 H): kinds 0x13 / 0x14 come from `World::week_news`.
    if opts.news_build {
        let fix_ge1 = opts.fix_ge1;
        run.step(0x596640, "News_build (organiser open): tips aged, milestone bits (gang +0x4EC), the week's buildings learnt", None, move |w, _| {
            w.refresh_index();
            crate::news::news_build(w, None, fix_ge1);
            Status::Done
        });
    }
    if opts.ai_turn {
        week_processing(&mut run, opts);
    }
    run.rep
}

/// The week-processing screen alone (human turn 0x6D6860, AI turn 0x6D6070). The autosave is written after
/// `Week_end` and before this screen (helper "verify", docs/systems/save_pairs.md), so a save pair is
/// processing → play → `Week_end`.
pub fn run_week_processing(world: &mut World, opts: &WeekOptions) -> WeekReport {
    // run 73 d: the week code reads the residents' route steps and goal links
    world.objects.flush_all();
    let mut run = Run { w: world, rep: WeekReport::default() };
    week_processing(&mut run, opts);
    run.rep
}

fn week_end(run: &mut Run, opts: &WeekOptions, at_ending: &mut dyn FnMut(&mut World, Option<u8>)) {
    // 1. Week counter; +0x86F8 = 0 (not in the World).
    run.step(0x65FA00, "Week_end: week counter +0x2594 += 1", None, |w, _| {
        w.game.city.g_2594 = w.game.city.g_2594.wrapping_add(1);
        // Fan, more than four gangs (run 82 y): the week's new people get their bytes of gangs 4.. (no draws;
        // nothing in a game of up to four gangs)
        crate::new_city::gangs::mirror_new_people(w);
        Status::Done
    });
    // 2.
    run.ui(0x6ABA70, "Sound_week_reset");
    run.ui(0x46AAD0, "Net_week_flush");
    // 3.
    if opts.auto_continue {
        run.step(0x74E470, "Clock_week_reset_speed", None, |_, _| Status::Skipped);
    } else {
        run.step(0x74E470, "Clock_week_reset_speed (speed +0x16D8/+0x16D9 = 1)", None, |w, _| {
            w.game.city.g_16d8 = 1;
            w.game.city.g_16d9 = 1;
            Status::Done
        });
    }
    // 4.
    run.step(0x6635D0, "Week_fix_references (mayor, police 0x578690, FBI 0x4F7E00, gangs 0x6D9F00, crime events 0x724770, game lists slot +0x54)", None, |w, _| {
        crate::fix_refs::week_fix_references(w);
        // ported: mayor, police (lists +0x70 / +0x170 / grid, members), FBI (+0xB0, members), crime events (0x724770), gangs (hood-base step, paths +0x17C, members, staff, trees 0x6787D0, candidates +0x27C), the game lists' slot +0x54 (actor 0x5A41B0, civilian 0x5DD6B0, hood-base 0x462590 and the class rules), the last-week report 0x43BDA0 (sim::last_week_report), message stacks 0x514B80 (bosses +0xC4/+0xC0 here, gangsters +0x158 by the caller: fix_refs_people::gangster_msgs_week_fix), 0x1B pairs +0xCC (fix_refs_people::pairs_fix); seen-list tags +0x51 (World::actor_tags), the witnesses' +0x64 / jurors' +0x24 bits (fix_refs::release_juror), victim counters +0x50 derived (fix_refs::victim_count), the +0x1E4 compaction (run 35 M4). run 35 M4: the saved fields after `Week_end` equal the emulated original's on the three shipped saves (tests/run35_week_fields.rs)
        Status::Done
    });
    run.step(0x65FA00, "Week_end: most-wanted +0x1E4 / +0x2EE4 cleared", None, |w, _| {
        crate::week_people::clear_most_wanted(w);
        Status::Done
    });
    // 5.
    run.step(0x65FA00, "Week_end: block heat map +0x74 = +0x76 × 255 / max", None, |w, _| {
        w.week_heat_map();
        Status::Done
    });
    // 6.
    run.step(0x65FA00, "Week_end: free list +0x2EC4", None, |w, _| {
        // the nodes only (run 34 S): the dying hoods themselves stay where they are
        w.dying_hoods.clear();
        Status::Done
    });
    // 7.–9.
    run.step(0x482450, "MessageLog_week_clear ×4", None, |w, _| {
        w.message_log.week_clear(w.values.g_505);
        Status::Done
    });
    run.ui(0x62CC00, "Window_open 'Week %i has ended.' (+ 0x62EBD0, 0x4A6010)");
    run.ui(0x753150, "Popups_close_all (0x62ECF0)");
    run.ui(0x4F5860, "EventLog 'WEEK %d'");
    // 10.–11.
    // run 34 S: the map markers and their effects (sim::map_markers)
    run.step(0x51CE40, "list +0x84 deleted; MapMarker_remove on list +0xA4", None, |w, _| {
        crate::map_markers::week_clear(w);
        Status::Done
    });
    run.step(0x4A1740, "graveyard list +0x1C4: List_remove + vtable +8", None, |w, _| {
        // empty after a load; filled by Gangster_die (gang-0xF squad members), run 23
        for id in std::mem::take(&mut w.lists.graveyard) {
            crate::actions::retire(w, id);
        }
        Status::Done
    });
    // 12.
    run.step(0x46EE80, "Economy_week_drift", None, |w, _| {
        w.economy_week_drift();
        Status::Done
    });
    run.step(0x5511A0, "Block_week (every block)", None, block_week);
    // 13.
    run.step(0x6654C0, "City_property_flags_week", None, property_flags);
    // 14. AI gangs first.
    for i in 0..run.w.gang_bytes() {
        if !gang_alive(run.w, i) || !gang_is_ai(run.w, i) {
            continue;
        }
        if must_go(run.w, i) {
            // Fan "Gang merger" (run 82 ah, `crate::gang_merger`; off unless the new game turned it on, never in the
            // Legacy edition): a bankrupt gang joins the strongest gang that pays for it; an offer to the player keeps
            // the gang in play until the front end has the answer (`gang_merger::resolve`)
            if run.w.gang_merger.on {
                let mut offered = false;
                run.step(0x6D1410, "Fan gang merger (gang_merger::week_end)", Some(i), |w, _| {
                    offered = matches!(crate::gang_merger::week_end(w, i), crate::gang_merger::Outcome::Offered { .. });
                    Status::Done
                });
                if offered {
                    continue;
                }
            }
            run.step(0x6D1410, "Gang_succession (AI gang)", Some(i), |w, _| succession_status(w, i, opts.clock));
            if must_go(run.w, i) {
                run.step(0x65FA00, "Week_end: AI gang out (alive byte +0x20C = 0)", Some(i), |w, _| {
                    set_gang_alive(w, i, false);
                    Status::Done
                });
            }
        }
    }
    // 15.
    for i in 0..run.w.gang_bytes() {
        run.step(0x6E0890, "Gang_rebuild_property_lists", Some(i), move |w, _| {
            crate::gang_property_lists::rebuild_property_lists(w, i);
            Status::Done
        });
    }
    // 15: Block_tiles_week 0x557A40 runs, per block and per anchor tile in slot order, the tile virtual +0x18 and then
    // (bit 0x80) Building_remove_destroyed 0x557AF0 in one loop: sim::building_remove::week_tiles (run in the 0x557AF0
    // step). The two +0x18 steps stay as markers. Kinds 2 / 4 (0x6ED000) end with the suspicion byte reset 0x6EC950
    // (helper "verify", docs/systems/save_pairs.md); kinds 6 / 7 (0x52D330 / 0x55F270): profit credit, construction.
    run.step(0x6ED000, "Block_clear_destroyed: kind-2/4 virtual +0x18 (suspicion byte reset 0x6EC950)", None, |_, _| {
        // run per tile inside the 0x557AF0 step (sim::kind2_week, run 22); run 29: the FBI racket events of five blocks
        // of Week 25.011 equal the emulator (run29_weekly::racket_events_golden, sub-tile 0x30/0x30 by Pos_ctor)
        Status::Done
    });
    run.step(0x52D330, "Block_clear_destroyed: kind-6 / kind-7 virtual +0x18 (0x52D330 / 0x55F270)", None, |_, _| {
        // run per tile inside the 0x557AF0 step (sim::legal_week::week_tile): hood / gang controlled tiles; the generic
        // path 0x527640 (kinds 1/3/7/8/10: owner message, countdown, shutdown) is decoded, not met on the saves.
        // run 35 M3: the saved fields after `Week_end` equal the emulated original's on the three shipped saves (tests/run35_week_fields.rs)
        Status::Done
    });
    let fix_k7 = opts.fix_k7_record;
    run.step(0x557AF0, "Block_tiles_week: per anchor tile +0x18, then Building_remove_destroyed of shut-down anchors", None, move |w, _| {
        crate::building_remove::week_tiles(w, fix_k7);
        // run 29: kinds 0 / 12 / 13 run the people cleanup 0x61FD20 since run 14 (VtSlot: vtables 0x782040 / 0x780EB8 /
        // 0x780890 +0x18); kinds 11 / > 13 do not exist (the loader fails)
        // sim::building_remove::week_tiles: one loop as 0x557A40 (Tile_anchor incl. the kind 6/7/8 searches), kinds 0 / 12
        // / 13 the people cleanup 0x61FD20 (the people it takes off a tile are listed again at their next write,
        // World::sync_tile; the tiles' entity lists are not saved). run 35 M3: the saved fields after `Week_end` equal the emulated original's on the three shipped saves (tests/run35_week_fields.rs)
        Status::Done
    });
    // 16.
    run.step(0x660B70, "Objects_week", None, |w, _| match crate::objects_week::objects_week(w) {
        // run 35 M4: the saved fields after `Week_end` equal the emulated original's on the three shipped saves (tests/run35_week_fields.rs) (the religious leaders' squeal 0x468E30, run 35 M4)
        Some(r) if r.not_done.is_empty() => Status::Done,
        Some(_) => Status::Partial("sim::objects_week: some weekly virtuals not implemented"),
        None => Status::Stub("Objects_week needs the data-file tables (World::with_assets): the civilian weekly draws rand"),
    });
    run.step(0x663080, "Court_staff_top_up", None, |w, c| {
        let k = &w.tables.constants;
        c.judges_to_create = city_week::staff_to_create(k.judges, w.lists.t15.len() as i32);
        c.attorneys_to_create = city_week::staff_to_create(k.attorneys, w.lists.t16.len() as i32);
        // Judges first (new 0x84 + Person15_ctor 0x486F90 + vtable +0xC 0x4870E0, appended to +0xE4).
        let mut judges_made = 0;
        for _ in 0..c.judges_to_create {
            if w.create_judge().is_some() {
                judges_made += 1;
            }
        }
        // Then attorneys (new 0x84 + Person16_ctor 0x4FBC70 + vtable +0xC 0x4FBDC0, List_add_unique 0x45F670 to +0x104).
        let mut attorneys_made = 0;
        for _ in 0..c.attorneys_to_create {
            if w.create_attorney().is_some() {
                attorneys_made += 1;
            }
        }
        if judges_made < c.judges_to_create || attorneys_made < c.attorneys_to_create {
            Status::Stub("new judges / attorneys need the data-file tables (World::create_judge / create_attorney)")
        } else {
            Status::Done
        }
    });
    run.step(0x4BD310, "Election_week", None, |w, _| {
        // Election object game +0x2554: +0x01 week = chunk 23 g_2555.
        if w.game.chunk23.g_2555 == 0 {
            return Status::Done;
        }
        // a judge winning gives the new mayor object (Type20_ctor 0x4C2E20 + Civilian_copy 0x5DC340, a copy of the
        // judge's civilian part), verified run 50 c2 (emulator case `mayor`, tests/run50c2_week_cases.rs)
        crate::election_week::week_world(w);
        Status::Done
    });
    // 17.
    run.step(0x4C32F0, "mayor +0x2A4 weekly (vtable +0x50 = 0x4C32F0)", None, |w, _| {
        // run 29: the +0x6C tile refresh of Civilian_set_pos 0x5D1E50 and the animation +0x59 are ported; run 50 c:
        // the election start 0x4BCD00 runs inside, before the police / judge pull (as 0x4C32F0)
        let mut started: Option<Result<(), &'static str>> = None;
        let r = crate::police_week::mayor_week_with(w, &mut |w| started = Some(crate::election_shares::start_world(w).map(|_| ())));
        match (r, started) {
            (Some(false), _) => Status::Done,
            // 0x4C32F0 clears the mayor's life state before 0x4BCD00. tools/parity_election.py compares
            // the mayor with the last judge or a newly created judge, including the subsequent hostility
            // pull, both candidate links, the live seed and ID counter and all 25 saved chunks.
            (Some(true), Some(Ok(()))) if w.gang_count() == crate::gang_slots::ORIGINAL_GANGS => Status::Done,
            (Some(true), Some(Ok(()))) => Status::Partial("election started with a non-original gang count"),
            (Some(true), Some(Err(e))) => Status::Partial(e),
            (Some(true), None) => Status::Partial("election start not run"),
            (None, _) => Status::Skipped,
        }
    });
    let fix_gw5 = opts.fix_gw5;
    if let Some(p) = run.w.lists.t21 {
        // Police_week 0x56D5E0 in order (docs/systems/police_fbi.md "Weekly").
        run.step(0x56D5E0, "police weekly: hostility drift (0x573BA0 people)", None, |w, _| match crate::police_week::police_hostility_drift(w) {
            Some(_) => Status::Done,
            None => Status::Skipped,
        });
        run.step(0x56D5E0, "police weekly: police cars +0xD8 deleted", None, |w, _| match crate::police_week::delete_police_cars(w) {
            Some(0) => Status::Done,
            // run 50 c3: emulator case pwp (tests/run50c2_week_cases.rs): Week 25.011, investigator 0x1189 dies, his
            // car (one way-point in +0x114) in the pool, then Week_end whole: 0 saved-field differences (the way-point
            // walk of 0x614E10, the slot counters); run 35 L2 golden of the loop (run35_police_cars.rs)
            Some(_) => Status::Done,
            None => Status::Skipped,
        });
        let detective = opts.detective;
        run.step(0x7425E0, "police weekly: detectives' weekly (Detective_week 0x7425E0) and the pool's (0x516230)", None, move |w, c| {
            match crate::police_week::detectives_week_with(w, detective) {
                Some(r) => {
                    c.detectives_dissolved = r.dissolved;
                    c.detective_solved = r.solved;
                    // run 35 M4: the saved fields after `Week_end` equal the emulated original's on the three shipped saves (tests/run35_week_fields.rs)
                    Status::Done
                }
                None => Status::Stub("needs the police object and the data-file tables (World::with_assets)"),
            }
        });
        run.step(0x56D5E0, "police weekly: custody list +0xB8", None, |w, _| match crate::police_week::custody_week(w, false) {
            Some(_) => Status::Done,
            None => Status::Skipped,
        });
        run.step(0x573720, "police weekly: new policemen up to g_const_police", None, |w, c| {
            c.police_to_create = (w.constants_of_size().police - crate::police_week::force_size(w)).max(0);
            match crate::police_week::new_policemen(w) {
                Some(_) => Status::Done,
                None => Status::Partial("new policemen: no police object, pool template or data-file assets"),
            }
        });
        run.step(0x57E590, "police weekly: dead entries of the tile lists of kinds 3 / 8", None, |w, _| match crate::police_week::drop_dead_tile_entries(w) {
            Some(_) => Status::Done,
            None => Status::Skipped,
        });
        run.step(0x56D5E0, "police +0x29C weekly (vtable +0x50): crime events", None, |w, c| crime_events_week(w, p, c, fix_gw5));
        run.step(0x74AF90, "police weekly: 0x74AF90 per detective (last queued order current, goals cleared)", None, |w, _| match crate::police_week::clear_detective_orders(w) {
            // run 29: emulator golden run29_weekly::clear_orders_golden (4 detectives of Week 25.011)
            Some(_) => Status::Done,
            None => Status::Skipped,
        });
        // Police_week 0x56D5E0 l.918-923: 0x575330 (guards), 0x574DF0 (stations), 0x575F40 (patrols), 0x576B30, 0x576F50,
        // 0x577450 (run 21: the stations step moved between the guards and the patrols, as the original)
        run.step(0x575330, "police weekly: guards 0x575330, Police_allocate_stations 0x574DF0, patrols 0x575F40, Police_assign_detectives 0x576B30, area patrols 0x577450", None, |w, c| {
            let mut assigned = None;
            // seed probes at the six calls 0x56E725..0x56E74D of 0x56D5E0 (tests/run34_week_end.rs)
            crate::draw_probe::mark(0x56E725, 0, w.rng.seed);
            match crate::police_week::patrols_week_hooks(
                w,
                crate::patrol::alloc::AllocFixes { gp5: opts.fix_gp5 },
                |w| {
                    crate::draw_probe::mark(0x56E72D, 0, w.rng.seed);
                    crate::police_week::allocate_stations(w);
                    crate::draw_probe::mark(0x56E735, 0, w.rng.seed);
                },
                |w| {
                    crate::draw_probe::mark(0x56E73D, 0, w.rng.seed);
                    assigned = crate::police_week::assign_detectives(w);
                    crate::draw_probe::mark(0x56E745, 0, w.rng.seed);
                    crate::police_week::sweep_squads(w);
                    crate::draw_probe::mark(0x56E74D, 0, w.rng.seed);
                },
            ) {
                Some(_) => {
                    c.detectives_assigned = assigned.map_or(0, |a| a.assigned);
                    // run 35 M4: the saved fields after `Week_end` equal the emulated original's on the three shipped saves (tests/run35_week_fields.rs)
                    Status::Done
                }
                None => Status::Stub("needs the police object and the data-file tables (World::with_assets)"),
            }
        });
    }
    if let Some(f) = run.w.lists.t22 {
        run.step(0x4F7E00, "FBI +0x2A0 vtable +0x54 (Fbi_week_fix_refs, again)", None, move |w, _| {
            let mut rep = crate::fix_refs::FixReport::default();
            crate::fix_refs::fbi_week_fix(w, f, &mut rep);
            // run 29: the seen-list tags +0x51 (World::actor_tags, actor_fix) and the leaders' message stacks 0x514B80
            // (leader_fix -> msgq_drop_dead) are part of fbi_week_fix
            Status::Done
        });
        run.step(0x4F4340, "FBI weekly: car list +0x118 (virtuals +4, +0x3C, +0x34, +8)", None, |w, _| match crate::police_week::fbi_cars_week(w) {
            Some(r) if r.cars == 0 => Status::Done,
            // run 51 i: field-equal in a whole Week_end (tests/run51i_week_cases.rs fbi_car_list_week_end; the
            // original's leader +0xB4 is 0 after the week, as the World's single owner)
            Some(_) => Status::Done,
            None => Status::Skipped,
        });
        run.step(0x580360, "FBI weekly: leaders' weekly (Leader_week 0x580360) and the pool's (0x5D1EC0)", None, |w, _| {
            match crate::police_week::fbi_leaders_week(w) {
                // sim::police_week::fbi_leaders_week (dissolved leaders keep their object id, as the copy 0x5A18C0
                // does); run 35 M3: the saved fields after `Week_end` equal the emulated original's on the three shipped saves (tests/run35_week_fields.rs)
                Some(_) => Status::Done,
                None => Status::Stub("needs the FBI object and the data-file tables (World::with_assets)"),
            }
        });
        run.step(0x4F4340, "FBI weekly: custody list +0xF8", None, |w, _| match crate::police_week::custody_week(w, true) {
            Some(_) => Status::Done,
            None => Status::Skipped,
        });
        run.step(0x4F4340, "FBI +0x2A0 weekly (vtable +0x50): crime events", None, |w, c| crime_events_week(w, f, c, fix_gw5));
        // run 34 I: the end of Fbi_week 0x4F4340 (0x4F4BE8..0x4F4C44), emulator-checked (tests/run34_week_end.rs)
        run.step(0x587930, "FBI weekly: 0x587930 per leader (last queued order current, others than investigations deleted)", None, |w, _| {
            match crate::police_week::clear_leader_orders(w) {
                Some(_) => Status::Done,
                None => Status::Skipped,
            }
        });
        run.step(0x4F5AE0, "Fbi_investigations: raids, accountants, investigators, wanted sweep, accountant checks", None, |w, _| {
            let r = crate::police_week::fbi_investigations(w);
            match r {
                // run 34 S: 0x4F6BC0, 0x4F6ED0, 0x4F6750, 0x4F6220 ported with emulator goldens (tests/run34_fbi.rs)
                Some(_) => Status::Done,
                None => Status::Skipped,
            }
        });
    }
    // 18.
    let fix_gl1 = opts.fix_gl1;
    let (fix_gl2, fix_gl3) = (opts.fix_gl2, opts.fix_gl3);
    run.step(0x484CF0, "Court_cases_week (cases = chunk 16)", None, move |w, c| {
        let r = crate::court_week::court_cases_week_opts(w, fix_gl1, fix_gl2, fix_gl3);
        c.court_cases = r.cases + r.opened;
        // sim::court_week::court_cases_week (CourtCase_remove 0x4849C0 emulator-verified, bug GL2; conviction
        // emulator-verified, bug GL3); run 35 M3: the saved fields after `Week_end` equal the emulated original's on the three shipped saves (tests/run35_week_fields.rs)
        Status::Done
    });
    for i in 0..run.w.gang_bytes() {
        run.step(0x6D9F00, "gang vtable +0x54 (Gang_week_fix_refs, again)", Some(i), move |w, _| {
            let boss = w.gangs[i].boss;
            crate::fix_refs::gang_fix(w, boss);
            // sim::fix_refs::gang_fix (as step 4; the gangsters' message stacks +0x158 by the caller,
            // fix_refs_people::gangster_msgs_week_fix); run 35 M3: the saved fields after `Week_end` equal the emulated original's on the three shipped saves (tests/run35_week_fields.rs)
            Status::Done
        });
        let fix_g8 = opts.fix_g8;
        let fix_gw6 = opts.fix_gw6;
        run.step(0x6CFB30, "Gang_week_update", Some(i), move |w, c| gang_week_update(w, i, c, fix_g8, fix_gw6));
    }
    // 19.
    if let Some(fbi) = run.w.lists.t22 {
        for i in 0..run.w.gang_bytes() {
            run.step(0x4F5860, "FbiSuspicion_week", Some(i), |w, _| fbi_suspicion_week(w, i, fbi));
        }
    } else {
        run.step(0x4F5860, "FbiSuspicion_week (no FBI object)", None, |_, _| Status::Skipped);
    }
    // 20.
    run.step(0x669390, "Business_tally_week", None, |w, _| business_tally(w));
    // 21.
    run.step(0x65FA00, "vtable +0x50 on lists +0xE4, +0x104 (judges, attorneys)", None, |w, _| {
        lists_weekly_status(crate::objects_week::lists_weekly(w, &[crate::world::GameList::T15, crate::world::GameList::T16]))
    });
    run.step(0x624550, "Junction_week (list +0xC4)", None, junctions_week);
    run.step(0x65FA00, "vtable +0x50 on lists +0x27C, +0x64, +0x124", None, |w, _| {
        use crate::world::GameList as L;
        lists_weekly_status(crate::objects_week::lists_weekly(w, &[L::Actors, L::Hoods, L::MixedA]))
    });
    // 22.
    run.step(0x47F150, "Junction_clear_week (1353 slots)", None, |w, _| {
        junctions_clear_week(w);
        Status::Done
    });
    // 23.
    run.step(0x615B90, "vtable +0x34 on lists +0x23C, +0x25C (trucks 0x606100, cars 0x5FA3D0 -> 0x615B90)", None, |w, _| {
        // run 51 i: the junction leave, +0x60 bit 6 (Vehicle_go_to_plan) and +0x158 bit 0 of Vehicle_set_pos ported
        crate::vehicle_week::free_vehicles_week(w);
        Status::Done
    });
    run.step(0x622790, "vtable +0x34 on list +0x21C (trams, 0x622790)", None, |w, _| {
        crate::objects_week::tram_week(w);
        Status::Done
    });
    // 24.
    for i in 0..run.w.gang_bytes() {
        run.step(0x41E260, "GoodsWeek", Some(i), |w, c| goods_week(w, i, c));
    }
    // 25.
    run.step(0x663A00, "World_cleanup_week", None, |w, c| {
        // 0x663A00 marks the markers of list +0x2A8 (+0x20 = -1), then runs Week_fix_references 0x6635D0 a second
        // time before 0x672320 and list +0x24. The markers' part is tick::arrest_marker::Markers::week_cleanup (the
        // markers live in the tick state); here the pass on the World (run 31 E).
        c.fix_again = crate::fix_refs::week_fix_references(w);
        crate::week_people::world_cleanup_week(w);
        // The unsaved lists +0x2A8 / +0x164 / +0x184 are only emptied; the ageing of list +0x24 (derived victim counter
        // +0x50) equals the emulator on Week 25.011 (1069 -> 613 objects, test run20_block_week::cleanup_matches_the_emulator).
        Status::Done
    });
    // 26.
    run.step(0x5D1D20, "Civilians top-up (Civilian_ctor + vtable +0xC + List_add_unique 0x434660)", None, |w, c| {
        c.civilians_to_create = population::civilians_to_create(w.constants_of_size().civilians, w.lists.residents.len() as i32);
        if c.civilians_to_create == 0 {
            Status::Done
        } else if w.assets.is_some() {
            // Civilian_init 0x5D1FB0 (World::create_civilians); every saved field equals the original's (run 50 c2
            // emulator case `civ`, tests/run50c2_week_cases.rs)
            c.civilians_created = w.create_civilians(c.civilians_to_create).len() as u32;
            Status::Done
        } else {
            Status::Partial("creating civilians needs the data-file tables (World::with_assets), not loaded (draws rand)")
        }
    });
    // 27.
    run.step(0x6633F0, "Type24_week", None, |w, c| {
        let city = &mut w.game.city;
        let (mut wait, mut weeks) = (city.g_84a0 as i32, city.g_849c as i32);
        c.type24_to_spawn = population::type24_week(w.lists.t24.len() as i32, city.g_2594 as i32, &mut wait, &mut weeks);
        city.g_84a0 = wait as u32;
        city.g_849c = weeks as u32;
        if c.type24_to_spawn == 0 {
            Status::Done
        } else if w.assets.is_some() {
            let made = (0..c.type24_to_spawn).filter(|_| w.spawn_informer().is_some()).count();
            if made as i32 == c.type24_to_spawn {
                // Type24_spawn 0x663480 (World::spawn_informer, sim::informer); every saved field equals the
                // original's (run 50 c2 emulator case `inf`, tests/run50c2_week_cases.rs)
                Status::Done
            } else {
                Status::Partial("Type24_spawn: no template object for a new informer (RNG out of step)")
            }
        } else {
            Status::Partial("spawning type 0x24 (0x663480) needs the data-file tables (World::with_assets): draws rand")
        }
    });
    run.step(0x661160, "Population_week", None, |w, _| match crate::population_week::population_week_with(w, opts.fix_g7) {
        Ok(_) => Status::Done, // run 35 M4: the saved fields after `Week_end` equal the emulated original's on the three shipped saves (tests/run35_week_fields.rs)
        Err(crate::population_week::PopulationError::NoAssets) => {
            Status::Stub("Population_week needs the data-file tables (World::with_assets): draws rand")
        }
        Err(_) => Status::Partial("sim::population_week stopped: no template object for a new person (RNG out of step)"),
    });
    run.step(0x6608E0, "PowerShare_week", None, |w, _| power_share(w));
    run.step(0x5C4C20, "MostWanted_week", None, |w, _| {
        crate::week_people::most_wanted_week(w);
        Status::Done
    });
    run.step(0x43B370, "History_week", None, |w, _| {
        history_week(w)
    });
    // 28. Human gangs: elimination deferred.
    let mut pending = vec![false; run.w.gang_bytes()];
    for (i, p) in pending.iter_mut().enumerate() {
        if gang_alive(run.w, i) && !gang_is_ai(run.w, i) && must_go(run.w, i) {
            *p = true;
            run.step(0x65FA00, "Week_end: human gang out, elimination deferred", Some(i), |w, c| {
                set_gang_alive(w, i, false);
                c.eliminations_pending += 1;
                Status::Done
            });
        }
    }
    // 29.
    // game +0x2EC2: a game started from a tutorial (sim::new_game::start_tutorial)
    if game_end::early_stop(run.w.week() as i32, run.w.tutorial) {
        run.rep.ending = Some(1);
    } else {
        let mut code = 0;
        run.step(0x666F40, "GameEnd_check", None, |w, _| {
            code = game_end_check(w, opts.fix_g4).code;
            // Fan "Hold the city" / "A rival holds the city" (run 82 z, `crate::hold_city`; both off by default and
            // never on in the Legacy edition): only when the original's checks end nothing
            if code == 0 {
                code = crate::hold_city::week_end(w, usize::from(w.values.g_505));
            }
            Status::Done
        });
        if code != 0 {
            run.rep.ending = Some(code);
        }
        for i in 0..run.w.gang_bytes() {
            if !gang_is_ai(run.w, i) {
                // run 35 M2: the Hall of Fame file is the front end's (`game::hof::week_end`, scores
                // `game_end::hof_score` / `hof_insert`); the simulation keeps no state of it
                run.ui_gang(0x667DA0, "HallOfFame_add (front end: game::hof)", Some(i));
            }
        }
    }
    at_ending(run.w, run.rep.ending);
    // 30.
    for (i, &p) in pending.iter().enumerate() {
        if p {
            run.step(0x6D1410, "Gang_succession (human gang, deferred)", Some(i), |w, _| {
                set_gang_alive(w, i, true);
                let st = succession_status(w, i, opts.clock);
                if must_go(w, i) {
                    set_gang_alive(w, i, false);
                }
                st
            });
        }
    }
}

/// `Gang_succession` 0x6D1410 via [`crate::succession::world_succession`]: the decision, the lieutenants'
/// dissolution, the sorts, the hood split, the successor / breakaway gang objects with their shares and
/// `Gang_end` 0x6E01B0 ([`crate::succession::gang_end`]); its saved effects equal the original's (run 50 c3).
fn succession_status(w: &mut World, i: usize, clock: Option<fn() -> u32>) -> Status {
    match crate::succession::world_succession_with_clock(w, i, clock) {
        // run 50 c3: not qualified, qualified but too small, new gangs made: the saved fields after `Week_end` equal
        // the emulated original's (emulator cases elim (tests/run50c_withdraw.rs), succ, succ2, succ3
        // (tests/run50c2_week_cases.rs): 0 differences; the GX9 pointer of succ3: `crate::player_pointer`)
        Some(_) => Status::Done,
        None => Status::Stub("no gang object in this slot"),
    }
}

/// Status of `sim::objects_week::lists_weekly`.
fn lists_weekly_status(r: Option<crate::objects_week::ObjectsWeek>) -> Status {
    match r {
        // run 35 M4: the saved fields after `Week_end` equal the emulated original's on the three shipped saves (tests/run35_week_fields.rs) (the religious leaders' squeal 0x468E30, run 35 M4)
        Some(r) if r.not_done.is_empty() => Status::Done,
        Some(_) => Status::Partial("sim::objects_week: some classes' weekly virtual not implemented"),
        None => Status::Stub("needs the data-file tables (World::with_assets): the civilian weekly draws rand"),
    }
}

/// A test hook called before each computer gang's `Gang_ai_turn` 0x6D6070 in the week processing (gang index) and
/// once after the last (index 4); returning false ends the processing there (run 35 L4: the AI-turn fuzz cases of
/// tests/run35_aifuzz.rs edit the world and set the seed at the start of one gang's turn, then stop after it).
pub type AiTurnHook = Box<dyn FnMut(&mut World, usize) -> bool>;

thread_local! {
    static AI_TURN_HOOK: std::cell::RefCell<Option<AiTurnHook>> = const { std::cell::RefCell::new(None) };
}

/// Installs (or removes) the [`AiTurnHook`] of this thread.
pub fn set_ai_turn_hook(h: Option<AiTurnHook>) {
    AI_TURN_HOOK.with(|c| *c.borrow_mut() = h);
}

fn ai_turn_hook(w: &mut World, i: usize) -> bool {
    let h = AI_TURN_HOOK.with(|c| c.borrow_mut().take());
    let Some(mut h) = h else { return true };
    let go = h(w, i);
    AI_TURN_HOOK.with(|c| *c.borrow_mut() = Some(h));
    go
}

/// The week-processing screen after `Week_end` (code 0x766A04..0x766B37): its steps 0..7 in turn.
fn week_processing(run: &mut Run, opts: &WeekOptions) {
    for step in 0..week_processing_steps(run.w) {
        if !week_processing_step(run, opts, step) {
            return;
        }
    }
}

/// The steps of `WeekProcess_update` 0x7669D0 that run game code (one per UI frame; step 8 the goods ledgers and
/// step 9 the return to the city are the box's own).
pub const WEEK_PROCESSING_STEPS: u32 = 8;

/// The week-processing steps of this world: [`WEEK_PROCESSING_STEPS`] in a game of up to four gangs; two per gang
/// slot in a Fan game of more gangs (run 82 y: the human turns of every slot, then the computer gangs' turns).
pub fn week_processing_steps(w: &World) -> u32 {
    2 * w.gang_bytes() as u32
}

/// One step of the week-processing box ([`run_week_processing`] split as `WeekProcess_update` 0x7669D0 runs it,
/// one per UI frame; game/weekproc.rs). Returns the report of the step and false when the AI-turn hook stopped the
/// processing (tests only; the following steps then do nothing).
pub fn run_week_processing_step(world: &mut World, opts: &WeekOptions, step: u32) -> (WeekReport, bool) {
    // run 73 d: the week code reads the residents' route steps and goal links
    world.objects.flush_all();
    let mut run = Run { w: world, rep: WeekReport::default() };
    let go = week_processing_step(&mut run, opts, step);
    (run.rep, go)
}

/// Step `step` of 0x7669D0: 0 the set-up (`Players_assign_ai` 0x46AB20 (not modelled), 0x6686C0, the FBI 0x4F4C60,
/// the police 0x57A260), then 0..3 `Gang_human_turn` of gang `step` when it is human (`GangIsAi` 0x6CBB30 at the
/// step), 4..7 `Gang_ai_turn` of gang `step - 4` when it is a computer gang; the AI-turn hook's end call after 7.
fn week_processing_step(run: &mut Run, opts: &WeekOptions, step: u32) -> bool {
    if std::env::var_os("EO_SEEDS").is_some() {
        eprintln!("EOSEED before processing step {step} {:08x} orders {}", run.w.rng.seed, run.w.order_serial);
    }
    if step == 0 {
        week_processing_setup(run);
    }
    let n = run.w.gang_bytes() as u32;
    let i = (step % n) as usize;
    if step < n {
        if !gang_is_ai(run.w, i) {
            human_turn_step(run, i);
        }
    } else if step < 2 * n && gang_is_ai(run.w, i) && !ai_turn_step(run, opts, i) {
        return false;
    }
    if step == 2 * n - 1 {
        ai_turn_hook(run.w, 4);
        if opts.goods_ledgers {
            goods_ledgers_step(run);
        }
    }
    true
}

/// Step 8 of 0x7669D0 (run with step 7 here: nothing runs between them): `GoodsLedger_reset` 0x41FA10 and
/// `GoodsLedger_recalc_capacity` 0x41A1D0 on every gang's ledger ([`crate::goods_ledger`]).
fn goods_ledgers_step(run: &mut Run) {
    for i in 0..run.w.gang_count() {
        run.step(0x41A1D0, "week-processing step 8: GoodsLedger_reset + GoodsLedger_recalc_capacity", Some(i), |w, _| {
            let r = crate::goods_ledger::ledger_step(w, i);
            if r.stubs.is_empty() {
                Status::Done
            } else {
                Status::Partial(r.stubs[0])
            }
        });
    }
}

fn week_processing_setup(run: &mut Run) {
    run.step(0x6686C0, "week-processing: 0x6686C0(game): news text records kept only at crime events", None, |w, _| {
        crate::police_week::prune_event_texts(w);
        Status::Done
    });
    run.step(0x4F4C60, "week-processing: 0x4F4C60(FBI): agents' cool-down 0x429750, gang counters +0x15E..+0x169", None, |w, _| {
        match crate::police_week::fbi_week_processing(w) {
            Some(_) => Status::Done,
            None => Status::Skipped,
        }
    });
    run.step(0x57A260, "week-processing: 0x57A260(police): queued routes' goal lists cleared", None, |w, _| {
        match crate::police_week::police_week_processing(w) {
            Some(_) => Status::Done,
            None => Status::Skipped,
        }
    });
}

fn human_turn_step(run: &mut Run, i: usize) {
    {
        run.step(0x6D6860, "Gang_human_turn", Some(i), |w, _| {
            // sim::human_turn (run 22 I): captives, +0x29C, offers, lieutenants' week start, candidates, finance,
            // accountant +0xF4, lawyer 0x760E00, grudge memory, meetings, 0x6DF710 at both ends.
            let _ = crate::human_turn::human_turn(w, i);
            // draw-exact over all 929 draws of the emulated original on Week 25.011 (run22_human_turn::human_turn_golden,
            // runs 23 A / 24 B), with the data-file tables
            if w.assets.is_some() {
                Status::Done
            } else {
                Status::Partial("sim::human_turn without the data-file tables (World::with_assets): door bytes and people tables missing, out of step")
            }
        });
    }
}

/// `Gang_ai_turn` 0x6D6070 of computer gang `i` (false: the AI-turn hook stopped the processing).
fn ai_turn_step(run: &mut Run, opts: &WeekOptions, i: usize) -> bool {
    {
        if !ai_turn_hook(run.w, i) {
            return false;
        }
        // Step 1: +0x834..+0x83C = 0 (not saved; before the test below, so also for a gang whose turn is skipped);
        // paths with +0x55 released (not implemented).
        run.w.gang_week_crimes[i] = 0;
        run.w.gang_week_takings[i] = [0, 0];
        // ... and the gang's message log (game `+0x24D4 + 4g`) muted, `+0x90` = 1 (run 34 Y; as `Gang_init`)
        run.w.message_log.logs[i].muted = true;
        let g = gang_data(run.w, i);
        let runs = !gang_out_flags(g) && g.out_of_game == 0 && run.w.game.city.g_16ec != 0;
        if !runs {
            run.step(0x6D6070, "Gang_ai_turn (gang out, or AI switched off by +0x16EC)", Some(i), |_, _| Status::Skipped);
            return true;
        }
        run.step(0x6DF710, "Gang_fix_member_links", Some(i), move |w, _| {
            let boss = w.gangs[i].boss;
            crate::gang_member_links::gang_fix_member_links(w, boss);
            Status::Done
        });
        let fix_gn1 = opts.fix_gn1;
        run.step(0x6D5D70, "Gang_ai_power", Some(i), move |w, _| ai_power(w, i, fix_gn1));
        let fix = opts.fix_ga1;
        run.step(0x6DD950, "Gang_ai_diplomacy", Some(i), move |w, _| {
            let nb = w.gang_bytes();
            let stances: Vec<[u8; crate::gang_slots::MAX_GANGS]> = (0..nb).map(|k| gang_data(w, k).stance.bytes()).collect();
            let mut a = ai_gang(gang_data(w, i), i, nb);
            gang_ai::diplomacy_week_with(&mut a, &stances, &mut w.rng, fix);
            set_ai_gang(gang_data_mut(w, i), &a);
            Status::Done
        });
        // GangIntel_update 0x6DEED0 rebuilds the four rival records from scratch, draws nothing and is read only by
        // the planning: `gang_ai_turn::tree_turn` (Gang_ai_plan below) computes them (`gang_intel::intel_update_world`).
        run.step(0x6DEED0, "GangIntel_update (per other gang)", Some(i), |_, _| Status::Done);
        run.step(0x6D6DA0, "Gang_ai_dissolve_lieutenants", Some(i), move |w, _| {
            let g = w.gangs[i].boss;
            crate::gang_ai_turn::dissolve_lieutenants(w, g);
            Status::Done
        });
        run.step(0x6D7080, "Gang_ai_hire", Some(i), move |w, _| {
            let g = w.gangs[i].boss;
            let opp = crate::gang_difficulty::opponents(w, i);
            let mut out = crate::gang_ai_turn::AiPeople::default();
            crate::gang_ai_turn::ai_hire(w, g, i as u8, opp, &mut out);
            if out.not_done.is_empty() {
                Status::Done
            } else {
                Status::Partial("sim::gang_ai_turn: a branch was met that is not reproduced (squad lieutenant / every pool hood busy)")
            }
        });
        let ai_fixes = opts.ai;
        run.step(0x6D4690, "Gang_ai_plan", Some(i), move |w, _| {
            // GangTree_turn 0x677DE0, jobs, men and orders (sim::gang_ai_turn::ai_plan).
            let p = crate::gang_ai_turn::ai_plan_with(w, i, ai_fixes);
            if p.tree.no_root {
                Status::Partial("GangTree_turn: the gang has no goal-tree root (not met in the shipped files)")
            } else if let Some(&k) = p.tree.unported.first() {
                // run 54 c: a goal handler the port does not run (its node kept, result 1: TreeTurn::unported)
                Status::Partial(match k {
                    12 => "GangTree_turn: Rob Business (12) not run: GA5 (the original divides by zero; node kept)",
                    29 => "GangTree_turn: Obtain Info (29) not run: an empty target slot (uninitialised position; node kept)",
                    36 => "GangTree_turn: Bribe (36) not run: no bribe input (node kept)",
                    55 | 57 => "GangTree_turn: Attack IBusiness / LBusiness (55 / 57) not run: a strategy branch not ported (node kept)",
                    _ => "GangTree_turn: another goal handler that is not ported (node kept)",
                })
            } else {
                // every handler met on the shipped saves ported and golden-checked one by one; run 36 D: the saved state
                // after the processing equals the emulated original on three saves (tests/run35_week_fields.rs `proc`)
                Status::Done
            }
        });
        run.step(0x6D6070, "Gang_ai_turn: release candidates never joined (+0x27C)", Some(i), move |w, _| {
            let g = w.gangs[i].boss;
            crate::gang_ai_turn::release_candidates(w, g);
            Status::Done
        });
        run.step(0x6D6070, "Gang_ai_turn: weekly finance fields +0x4F0..+0x510 = 0", Some(i), |w, _| {
            let g = gang_data_mut(w, i);
            g.legal_income = 0;
            g.illegal_income = 0;
            g.other_income = 0;
            g.wages = 0;
            g.f_500 = 0;
            g.f_504 = 0;
            g.f_508 = 0;
            g.tax = 0;
            g.tax_paid = 0;
            // accountant +0x488: his +0xF4 = NULL; lawyer +0x48C: 0x760E00 (as in Gang_human_turn); then
            // Gang_fix_member_links 0x6DF710 a second time
            let boss = w.gangs[i].boss;
            for a in w.obj(boss).child_list("t1a").to_vec() {
                crate::human_turn::accountant_week(w, a);
            }
            for l in w.obj(boss).child_list("t1b").to_vec() {
                crate::human_turn::lawyer_week(w, l);
            }
            crate::gang_member_links::gang_fix_member_links(w, boss);
            Status::Done
        });
        run.step(0x6D6070, "Gang_ai_turn: hostility memory", Some(i), |w, _| {
            hostility_memory(gang_data_mut(w, i));
            Status::Done
        });
        run.step(0x6D6390, "Gang_ai_meetings", Some(i), |w, _| {
            let gang = w.gangs[i].boss;
            let ai = gang_is_ai(w, i);
            crate::gang_meetings::run_on_world(w, gang, ai);
            // squad / gangster branches draw-exact against the emulator (gang_meetings_golden, run 22n / 23e / 23i) with
            // the real people animations; without them the stand-in table changes the goals' frame counts
            if w.assets.as_ref().is_some_and(|a| a.people_anims.is_some()) {
                Status::Done
            } else {
                Status::Partial("sim::gang_meetings: stand-in people animations (GameAssets::people_anims not loaded)")
            }
        });
    }
    true
}

#[cfg(test)]
mod share_tests {
    use super::{reset_report_history, share};

    #[test]
    fn new_city_history_reset_clears_template_rows() {
        let mut report = formats::save::report::LastWeekReport {
            phrases: None,
            x: None,
            y: None,
            entries: Vec::new(),
            pairs: Vec::new(),
            v_320: 8,
            v_324: 123,
            block_20: vec![0xA5; 8 * 0x18 * 4],
        };
        reset_report_history(&mut report);
        assert_eq!((report.v_320, report.v_324), (0, 0));
        assert!(report.block_20.iter().all(|&b| b == 0));
    }

    /// run 48 d: index 0..3 read `+0x70 + 2g`; index 4 (the GX9 breakaway gang) reads on into `+0x78` = gang 0's
    /// owned count, as the original's unchecked `+0x70 + 2 idx` read; no index -> 0.
    #[test]
    fn share_index_past_four() {
        let r = formats::save::economy::Business {
            name: None,
            profit_group: 0,
            running_cost_group: 0,
            lv_min: 0,
            lv_max: 0,
            time: 0,
            protection: 0,
            b_3c: [0; 18],
            i_58: [0; 6],
            b_70: formats::save::objects::GangTable::from_slice(&[1, 0, 2, 0, 3, 0, 0xFF, 0xFF]),
            b_78: formats::save::objects::GangTable::from_slice(&[7, 0, 8, 0, 9, 0, 10, 0]),
            b_4e: [0; 5],
            pout: [0; 2],
            b_53: [0; 2],
            phrases: None,
        };
        assert_eq!(share(&r, Some(1), 4), 2);
        assert_eq!(share(&r, Some(3), 4), -1);
        assert_eq!(share(&r, Some(4), 4), 7);
        assert_eq!(share(&r, None, 4), 0);
        // run 82 z: a game of more gangs reads gang 4 from its own count
        assert_eq!(share(&r, Some(4), 8), 0);
    }
}
