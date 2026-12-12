// SPDX-License-Identifier: GPL-3.0-or-later
//! Mayor election with gang candidates (docs/systems/election.md "Gang candidates"): `Gang_election_shares`
//! 0x4BC3F0 and its block helpers `Election_free_blocks` 0x4BD7E0, `Gang_campaign_weight` 0x4BD890,
//! `Election_buy_blocks` 0x4BD9A0, `Gang_votes` 0x4BDA70, plus the election start 0x4BCD00 (called by the mayor's
//! weekly every 22 weeks). Written against [`ElectionMap`] so the emulator oracle (tools/electcase.py) can run them on
//! fabricated maps; [`shares_world`] / [`start_world`] are the World adapters.

use crate::election::{attitude, civilian_votes, to_percent, Election};
use crate::gang_slots::MAX_GANGS;
use crate::plans::{gbit, gclear, gcount, grid, gset};
use formats::save::objects::BitGrid;

/// A tile controller (vt `+0xA8`) as the election reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Voter {
    /// Type byte `+0x0A` (0x1C hood, 0x1E gang object; `Person_is_hood_class` 0x712D30 = 0x1A..=0x1F).
    pub class: u8,
    /// Class 0x1C: the gang (`+0x74`) index byte `+0xF8` (`None`: a null `+0x74`, which the original would read
    /// through; here: no gang).
    pub gang74: Option<u8>,
    /// Byte `+0xF8` of the controller itself (the gang index of a gang object; for other classes whatever byte the
    /// object has there - read by kind-2 tiles only).
    pub f8: u8,
    /// `+0x18 + g` hostility, `+0x1C + g` fear ([`MAX_GANGS`] wide since run 82 ab; gangs 4..7 are 0 in a game of
    /// up to four gangs, so their attitude is the original's 128 of g > 3).
    pub hostility: [u8; MAX_GANGS],
    pub fear: [u8; MAX_GANGS],
}

impl Voter {
    /// `Actor_attitude` 0x5A4400 towards gang `g`, with the hostility zeroed first when `own` (the
    /// `vt +0x68(g, 0)` ... `vt +0x68(g, old)` pair of 0x4BDA70). A gang object (class 0x1E) is the exception: its
    /// slot `+0x68` does not touch the hostility the attitude reads, so a block he runs counts with the hostility he
    /// has (native Multiplayer 4 week 23, block 589: kind 2, controller 0x1E of gang 1 with hostility 106 and fear 64
    /// gave the attitude 149 = (106 - 64 + 256) >> 1, not 96).
    fn attitude(&self, g: u8, own: bool) -> i32 {
        if usize::from(g) >= MAX_GANGS {
            return 128;
        }
        let h = if own && self.class != 0x1E { 0 } else { self.hostility[usize::from(g)] };
        i32::from(attitude(h, self.fear[usize::from(g)]))
    }
}

/// A map tile as 0x4BD7E0 / 0x4BDA70 read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VoteTile {
    /// vt `+0x20` (signed byte; 0 = no tile).
    pub kind: i8,
    /// vt `+0x11C` != 0 (kind 3 / 9: a linked part of a bigger building).
    pub linked: bool,
    /// Kinds 6 / 7 / 8: the anchor search (0x5C4950 / 0x5C4700 with `Charity_type` / 0x5C4A60 with
    /// `Kind8_subtype`) succeeds and gives this tile's own position.
    pub anchor_ok: bool,
    /// The controller (vt `+0xA8`; a linked part forwards to its anchor).
    pub ctrl: Option<Voter>,
}

/// What the election helpers read of the map: the block grid size (game `+0x2C8` / `+0x2CC`), block types
/// (`+0x64`) and tiles (`Map_tile_at` / the block's tile pointers).
pub trait ElectionMap {
    fn size(&self) -> (i32, i32);
    fn block_type(&self, bx: i32, by: i32) -> i32;
    fn tile(&self, x: i32, y: i32) -> VoteTile;
}

/// `Person_is_hood_class` 0x712D30.
pub fn is_hood_class(class: u8) -> bool {
    (0x1A..=0x1F).contains(&class)
}

fn free_block(m: &dyn ElectionMap, bx: i32, by: i32) -> bool {
    matches!(m.block_type(bx, by), 11..=14) && m.tile(bx * 5 + 1, by * 5 + 1).ctrl.is_some_and(|c| !is_hood_class(c.class))
}

/// `Election_free_blocks` 0x4BD7E0 (arg = grid): every block (row by row) of type 11..=14 whose tile (1, 1) (block
/// pointer `+0x18`) has a controller that is no hood (`Person_is_hood_class` 0x712D30 = 0) is set in `f`; returns
/// their number.
pub fn free_blocks(m: &dyn ElectionMap, f: &mut BitGrid) -> i32 {
    let (w, h) = m.size();
    let mut n = 0;
    for by in 0..h {
        for bx in 0..w {
            if free_block(m, bx, by) {
                n += 1;
                gset(f, bx, by);
            }
        }
    }
    n
}

/// `Election_buy_blocks` 0x4BD9A0 (gang grid `g`, free grid `f`, n): the free blocks (row by row) still of type
/// 11..=14 with a non-hood controller move from `f` to `g` until `n` were moved (n <= 0: all of them, as the
/// original's `dec / jz` never meets 0; not reachable from 0x4BC3F0).
pub fn buy_blocks(m: &dyn ElectionMap, g: &mut BitGrid, f: &mut BitGrid, mut n: i32) {
    let (w, h) = m.size();
    for by in 0..h {
        for bx in 0..w {
            if gbit(f, bx, by) && free_block(m, bx, by) {
                gclear(f, bx, by);
                gset(g, bx, by);
                n = n.wrapping_sub(1);
                if n == 0 {
                    return;
                }
            }
        }
    }
}

/// `Gang_campaign_weight` 0x4BD890 (gang): over the gang's kind-2 list `+0x1FC` (`(illegal type +0x54, business
/// type)` per entry, the business type = vt `+0x12C` of the tile at `+0x56/+0x58` (its anchor through vt `+0x11C`
/// when linked) when that tile's kind is 3, else `None`): 3 when an entry of type 13 has a kind-3 front business of
/// type 0x71, else 1 when any entry has type 13, else 0.
pub fn campaign_weight(offices: &[(u8, Option<u8>)]) -> i32 {
    let mut w = 0;
    for &(t, front) in offices {
        if t == 13 {
            w = w.max(1);
            if front == Some(0x71) {
                w = 3;
            }
        }
    }
    w
}

static FIX_GX13: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `--fix-bug GX13` (BUGS.md): [`gang_votes`] tests a kind-2 controller as kinds 3 / 6 / 7 do (0x1C by `+0x74`,
/// 0x1E by `+0xF8`, else never own) instead of reading byte `+0xF8` of any other class. Default off = the original.
pub fn set_fix_gx13(on: bool) {
    FIX_GX13.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The gang index byte a kind-3 / 6 / 7 / 9 controller answers with (0x1C: its gang `+0x74`; 0x1E: `+0xF8`; else
/// -1, never equal).
fn owner_39(c: &Voter) -> Option<u8> {
    match c.class {
        0x1C => c.gang74,
        0x1E => Some(c.f8),
        _ => None,
    }
}

/// `Gang_votes` 0x4BDA70 (gang index g, grid `p` = a copy of g's campaign grid). For every set block (row by row):
/// - type 4 / 7 / 9 / 11..=14: kept as it is (its tile (1, 1)'s controller attitude is read and dropped);
/// - else the mean attitude towards g of the controllers of the inner 3 x 3 tiles (kinds 2; 3 / 9 unless linked; 6
///   / 7 / 8 when [`VoteTile::anchor_ok`]; g's own people - kind 2: class 0x1C by `+0x74`, any other class by its
///   byte `+0xF8`; 3 / 6 / 7 / 9: 0x1C by `+0x74`, 0x1E by `+0xF8`; never for kind 8 - counted with their
///   hostility to g taken as 0); no controller: mean 0. Mean >= 164: the block is lost; 64..=163: it moves to a
///   second grid (mean summed); below 64: kept.
///
/// Then `keep = count(second) x (164 - mean of those means) / 100`, and the second grid is walked **column by
/// column** (x outer): the first `keep` set cells stay, every later cell is cleared. It is OR-ed back into `p`;
/// returns `BitGrid_count(p)`.
pub fn gang_votes(m: &dyn ElectionMap, g: u8, p: &mut BitGrid) -> i32 {
    let (w, h) = m.size();
    let mut k = grid(p.w, p.h);
    let (mut sum, mut cnt) = (0i32, 0i32);
    for by in 0..h {
        for bx in 0..w {
            if !gbit(p, bx, by) {
                continue;
            }
            if matches!(m.block_type(bx, by), 4 | 7 | 9 | 11..=14) {
                continue;
            }
            let (mut s, mut n) = (0i32, 0i32);
            for dy in 1..4 {
                for dx in 1..4 {
                    let t = m.tile(bx * 5 + dx, by * 5 + dy);
                    let Some(c) = t.ctrl else { continue };
                    let own = match t.kind {
                        2 if FIX_GX13.load(std::sync::atomic::Ordering::Relaxed) => owner_39(&c) == Some(g),
                        2 => (if c.class == 0x1C { c.gang74 } else { Some(c.f8) }) == Some(g),
                        3 | 9 if !t.linked => owner_39(&c) == Some(g),
                        6 | 7 if t.anchor_ok => owner_39(&c) == Some(g),
                        8 if t.anchor_ok => false,
                        _ => continue,
                    };
                    s += c.attitude(g, own);
                    n += 1;
                }
            }
            let mean = if n == 0 { 0 } else { s / n };
            if mean >= 0xA4 {
                gclear(p, bx, by);
            } else if mean >= 0x40 {
                gclear(p, bx, by);
                gset(&mut k, bx, by);
                sum += mean;
                cnt += 1;
            }
        }
    }
    if sum != 0 {
        sum /= cnt;
    }
    let mut keep = gcount(&k).wrapping_mul(0xA4 - sum) / 100;
    for x in 0..w {
        for y in 0..h {
            if keep == 0 {
                gclear(&mut k, x, y);
            } else if gbit(&k, x, y) {
                keep -= 1;
            }
        }
    }
    for (a, b) in p.data.iter_mut().zip(&k.data) {
        *a |= b;
    }
    gcount(p)
}

/// What [`gang_election_shares`] reads besides the map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharesInput {
    /// `Game_gang_by_index` 0x666AC0(g) territory `+0x54C` (g = 0..3; a missing gang: an empty grid). Not reachable
    /// in play (run 49 b): the slots `+0x1FC..+0x208` are written only by the gang creators (new city, the save
    /// chunks 6-9) and `Gang_succession` 0x6D1410 (a successor into the same slot); nothing clears them, and a gang out
    /// of the game keeps its object, so all four are always set.
    /// One per gang slot in play (the original's four; every slot of a Fan game of more gangs, run 82 y).
    pub territory: Vec<BitGrid>,
    /// [`campaign_weight`] of the gangs running for mayor (`+0x4CB`), 0 for the others (as [`SharesInput::territory`]).
    pub weight: Vec<i32>,
    /// [`attitude`] of civilian candidate 1 (`+0x0C`) / 2 (`+0x10`) towards gangs 0..3 (towards each gang in play,
    /// `World::gang_bytes`, in a Fan game of other than four gangs: run 82 ab).
    pub civ_att: [Vec<u8>; 2],
    /// The gang index byte `+0xF8` of the gang candidates in slots `+0x14..` (the first `count - 2`).
    pub candidates: Vec<u8>,
}

/// `Gang_election_shares` 0x4BC3F0 (this = the election, count > 2): the six shares (percent).
///
/// 1. Free grid: [`free_blocks`]; each gang's grid = its territory; weights as [`SharesInput::weight`]; when their
///    sum is not 0, gang g buys `weight x free / sum` (C division, skipped when 0) of the free blocks
///    ([`buy_blocks`], gangs 0..3 in order).
/// 2. Voters = the complement of the union of the four grids, filtered by `Election_block_filter` 0x4BC9C0, at
///    least 500; the two civilians share them ([`civilian_votes`]).
/// 3. Each gang candidate gets [`gang_votes`] on a copy of its grid.
/// 4. [`to_percent`] over voters + the gang votes.
pub fn gang_election_shares(
    m: &dyn ElectionMap,
    filter: &crate::gang_ai_handlers9::FilterMap,
    inp: &SharesInput,
) -> [i32; 6] {
    let (w, h) = m.size();
    let mut f = grid(w as u32, h as u32);
    let free = free_blocks(m, &mut f);
    let mut grids: Vec<BitGrid> = inp
        .territory
        .iter()
        .map(|t| {
            let mut out = grid(w as u32, h as u32);
            let n = out.data.len().min(t.data.len());
            out.data[..n].copy_from_slice(&t.data[..n]);
            out
        })
        .collect();
    let sum = inp.weight.iter().fold(0i32, |s, &x| s.wrapping_add(x));
    if sum != 0 {
        for g in 0..inp.weight.len().min(grids.len()) {
            let n = inp.weight[g].wrapping_mul(free) / sum;
            if n != 0 {
                buy_blocks(m, &mut grids[g], &mut f, n);
            }
        }
    }
    let mut u = crate::new_business::BitGrid::new(w, h);
    for gr in &grids {
        for (a, b) in u.bits.iter_mut().zip(&gr.data) {
            *a |= b;
        }
    }
    for b in u.bits.iter_mut() {
        *b = !*b;
    }
    crate::gang_ai_handlers9::election_block_filter(&mut u, filter);
    let voters = u.bits.iter().map(|b| b.count_ones() as i32).sum::<i32>().max(500);
    let s1: i32 = inp.civ_att[0].iter().map(|&a| i32::from(a)).sum();
    let s2: i32 = inp.civ_att[1].iter().map(|&a| i32::from(a)).sum();
    let (c1, c2) = civilian_votes(voters, s1, s2);
    let mut votes = [c1, c2, 0, 0, 0, 0];
    let mut total = voters;
    for (i, &g) in inp.candidates.iter().take(4).enumerate() {
        let mut p = grids.get(usize::from(g)).cloned().unwrap_or_else(|| grid(w as u32, h as u32));
        let v = gang_votes(m, g, &mut p);
        total = total.wrapping_add(v);
        votes[2 + i] = v;
    }
    to_percent(votes, total)
}

// ---------------------------------------------------------------------------------------------------------------
// Election start 0x4BCD00

/// Who a civilian candidate slot gets in [`election_start`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartPick {
    /// The mayor's civilian part (game `+0x2A4` + 0x48).
    Mayor,
    /// Judge `i` of game list `+0xE4` (list order).
    Judge(usize),
    /// A new judge: `Person15_ctor` 0x486F90 (0x84 bytes) + its vt `+0x0C`, appended to list `+0xE4` (0x45F370).
    NewJudge,
}

/// The judge search of 0x4BCD00 over game list `+0xE4` (flags = byte `+0x80` of each judge, list order): the walk
/// stops at the first judge whose flag is set, which makes the start create a **new** judge; when no flag is set
/// the walk ends on the **last** judge, who is taken. `None` for an empty list (the original then reads an
/// uninitialised local). Not reachable in play (run 49 b): `Court_staff_top_up` 0x663080 runs earlier in the same
/// week (before `Election_week` 0x4BD310 and the mayor step that calls 0x4BCD00) and fills `+0xE4` up to
/// `g_const_judges` 0x9028E4 (12 in the shipped Constants), and at most one judge (a week-6 winner) leaves it between. The flags are never cleared (run 34 V, `election_week::week_world`), so once
/// any judge has stood every later start makes new judges.
pub fn judge_pick(flags: &[u8]) -> Option<StartPick> {
    if flags.is_empty() {
        return None;
    }
    Some(if flags.iter().any(|&f| f != 0) { StartPick::NewJudge } else { StartPick::Judge(flags.len() - 1) })
}

/// `Election_start` 0x4BCD00 (this = the election, game `+0x2554`): the object cleared (`+0x00`, week `+0x01`, count,
/// both civilians, the four gang slots, the six shares, `+0x04`); candidate 1 = the mayor when there is one whose
/// life state (`+0x6C & 0x38000000`) is 0, else [`judge_pick`]; candidate 2 = [`judge_pick`] again (after
/// candidate 1's flag was set); each picked or new judge gets `+0x80` = 1. Week = 1, hold `+0x04` = 1, count = 2,
/// then the shares of a two-candidate race (0x4BC1D0, by the caller). `flags` is updated in place (a new judge is
/// pushed with flag 1, i.e. it is the last entry). Returns the two picks, or `None` when a search met an empty list.
pub fn election_start(e: &mut Election, mayor_alive: bool, flags: &mut Vec<u8>) -> Option<[StartPick; 2]> {
    *e = Election::default();
    let take = |flags: &mut Vec<u8>| -> Option<StartPick> {
        let p = judge_pick(flags)?;
        match p {
            StartPick::Judge(i) => flags[i] = 1,
            _ => flags.push(1),
        }
        Some(p)
    };
    let first = if mayor_alive { StartPick::Mayor } else { take(flags)? };
    let second = take(flags)?;
    e.week = 1;
    e.hold = true;
    e.count = 2;
    Some([first, second])
}

// ---------------------------------------------------------------------------------------------------------------
// World adapters

use crate::world::{ObjId, Ref, World};
use std::collections::HashMap;

/// The actor part of any object (civilian classes, hoods and gang objects).
pub(crate) fn actor_of(w: &World, id: ObjId) -> Option<&formats::save::objects::person::Actor> {
    let d = &w.obj(id).data;
    d.actor().or_else(|| d.hood_base().map(|h| &h.base.base.base))
}

/// A controller object as a [`Voter`]: class = its type byte; class 0x1C: the gang of its `+0x74` link (as
/// `week::ctrl_info`); a gang object: `+0xF8` = its gang index. Only `Gang_votes` kind 2 reads `+0xF8` of another
/// class (run 49 b4): a lieutenant 0x1F becomes a kind-2 controller when he finishes a build order himself
/// (`Lieutenant_report_orders` 0x49B700 calls `Order_build_finish` 0x4CD2E0 with ECX = the lieutenant, 0x49B962).
/// His `+0xF8` lies in his `Garage` (`+0xCC`): `Garage + 0x2C`, the tail node pointer of the trucks list (head `+0x28`,
/// tail `+0x2C`, count `+0x34`; ctor 0x5F1960, load 0x5F1AF0), so the byte is 0 while that list is empty (BUGS.md
/// GX13: he then counts as gang 0's own person). A non-empty list gives the low byte of a heap address, which the
/// World cannot know (taken as 0xFF). `--fix-bug GX13` reads kind 2 as kinds 3 / 6 / 7 (0x1E only). Other classes
/// cannot control a kind-2 tile (hood 0x1D: `Gangster_die` 0x4C7700 promotes him to 0x1C first); 0xFF.
/// An object without an actor part answers attitude 128; not reachable (run 49 b): a voter is a tile controller
/// (`+0x2C`), and every controller class (people 0x10..0x1F, the gang objects, the civic T20 / T21 / T22 with their
/// civilian part at `+0x48`) has one ([`crate::world::ObjData::actor`] / `hood_base`).

fn voter(w: &World, id: ObjId) -> Voter {
    let class = w.obj(id).class.type_id().unwrap_or(0);
    let gang = crate::week::ctrl_info(w, Ref::To(id)).gang.map(|g| g as u8);
    let (h, f) = actor_of(w, id).map_or(([0; MAX_GANGS], [0; MAX_GANGS]), |a| {
        (std::array::from_fn(|g| a.hostility[g]), std::array::from_fn(|g| a.fear[g]))
    });
    Voter {
        class,
        gang74: if class == 0x1C { gang } else { None },
        f8: match &w.obj(id).data {
            crate::world::ObjData::Gang(g) => g.gang_index,
            crate::world::ObjData::T1F(p) if p.base.garage.trucks.is_empty() => 0,
            _ => 0xFF,
        },
        hostility: h,
        fear: f,
    }
}

/// The World as an [`ElectionMap`]: block types `+0x64`; tiles from the saved city (a linked kind-3 / 9 part asks its
/// anchor for the controller, as vt `+0xA8` 0x6B7880 forwards); kind 8: the anchor test of `Kind8_anchor`
/// 0x5C4A60; kinds 6 / 7: the door searches 0x5C4950 / 0x5C4700 (run 49 b2: [`crate::path::tile_anchor`] on the
/// place map, the smallest same-kind (kind 7: same `Charity_type`) neighbour with a door; the tile counts when that
/// is itself, as kind 8; before, every kind-6 / 7 tile with its own `+0x2C` counted).
pub struct WorldElection<'a> {
    w: &'a World,
    links: HashMap<(u32, u8), Ref>,
    k8: crate::population_week::Kind8Anchors,
    map: std::sync::Arc<crate::map::Map>,
}

impl<'a> WorldElection<'a> {
    pub fn new(w: &'a World) -> Self {
        WorldElection {
            w,
            links: w.tile_links.iter().map(|t| ((t.block, t.tile), t.f_2c)).collect(),
            k8: crate::population_week::Kind8Anchors::new(w),
            map: w.place_map_shared(),
        }
    }

    fn ctrl_at(&self, x: i32, y: i32) -> Option<ObjId> {
        let bw = self.w.game.city.blocks_w as i32;
        let key = (((y / 5) * bw + x / 5) as u32, ((y % 5) * 5 + x % 5) as u8);
        self.links.get(&key).and_then(|r| r.obj())
    }
}

impl ElectionMap for WorldElection<'_> {
    fn size(&self) -> (i32, i32) {
        (self.w.game.city.blocks_w as i32, self.w.game.city.blocks_h as i32)
    }
    fn block_type(&self, bx: i32, by: i32) -> i32 {
        let bw = self.w.game.city.blocks_w as i32;
        self.w.game.city.blocks.get((by * bw + bx) as usize).map_or(0, |b| b.v_64 as i32)
    }
    fn tile(&self, x: i32, y: i32) -> VoteTile {
        use formats::save::city::TileBody;
        let Some(t) = crate::gang_ai_recruit::saved_tile(self.w, x, y) else { return VoteTile::default() };
        let linked = (t.kind == 3 || t.kind == 9) && t.a != -1;
        // the controller is vt +0xA8, which a linked part forwards to its anchor +0x6C (the block's slot (a, b));
        // 0x4BDA70 calls no Tile_anchor (run 35 I: it took the anchor's own bytes, another tile after GX5)
        let (ax, ay) = if linked && (0..5).contains(&t.a) && (0..5).contains(&t.b) { (x / 5 * 5 + t.a, y / 5 * 5 + t.b) } else { (x, y) };
        let anchor_ok = match &t.body {
            TileBody::Kind8 { b_44, .. } => self.k8.anchor(self.w, x, y, *b_44) == (x, y),
            _ if t.kind == 6 || t.kind == 7 => crate::path::tile_anchor(&self.map, x, y) == (x, y),
            _ => true,
        };
        VoteTile { kind: t.kind as i8, linked, anchor_ok, ctrl: self.ctrl_at(ax, ay).map(|c| voter(self.w, c)) }
    }
}

/// `Gang_campaign_weight` 0x4BD890 of gang `g` on the World: its kind-2 list `+0x1FC` (`tiles_1fc`), illegal type =
/// tile byte `+0x54`, the front tile `+0x56/+0x58` (`rec_56`) and its anchor's business type `+0x44` (vt `+0x12C`)
/// when that tile is of kind 3.
pub fn campaign_weight_world(w: &World, g: usize) -> i32 {
    use formats::save::city::TileBody;
    let offices: Vec<(u8, Option<u8>)> = w.gangs[g]
        .tiles
        .tiles_1fc
        .iter()
        .filter_map(|p| match &crate::gang_ai_recruit::saved_tile(w, i32::from(p[0]), i32::from(p[1]))?.body {
            TileBody::Kind2 { k2, .. } => {
                let (fx, fy) = (i32::from(k2.rec_56.a as i16), i32::from(k2.rec_56.b as i16));
                // vt +0x20 / +0x12C of the front tile, which a linked part forwards to its anchor +0x6C (0x4BD890 calls
                // no Tile_anchor; run 35 I: it took the anchor's own bytes, another tile after GX5)
                let front = crate::gang_ai_recruit::saved_tile(w, fx, fy).and_then(|_| {
                    let (ax, ay) = crate::gang_intel::slot_anchor(w, fx, fy);
                    match &crate::gang_ai_recruit::saved_tile(w, ax, ay)?.body {
                        TileBody::Kind3 { k3, .. } => Some(k3.b_44),
                        _ => None,
                    }
                });
                Some((k2.b_54, front))
            }
            _ => None,
        })
        .collect();
    campaign_weight(&offices)
}

/// The election's candidate objects (chunk 12 game references `g_2554`: slot 0 / 1 civilians, 2..5 gangs).
pub(crate) fn candidate_slots(w: &World) -> [Option<ObjId>; 6] {
    let mut out = [None; 6];
    for l in w.game_links.iter().filter(|l| l.field == "g_2554") {
        if let Some(s) = out.get_mut(l.at[0] as usize) {
            *s = l.target.obj();
        }
    }
    out
}

/// [`gang_election_shares`] on the World for the election `e` (count > 2): territories `+0x54C`, the running gangs'
/// [`campaign_weight_world`], the civilian candidates' attitudes, the gang candidates of `e`. `None` when a civilian
/// candidate is missing or has no actor part (the original reads through the pointer).
pub fn shares_world(w: &World, e: &Election) -> Option<[i32; 6]> {
    let slots = candidate_slots(w);
    let nb = w.gang_bytes();
    let att = |o: Option<ObjId>| -> Option<Vec<u8>> {
        let a = actor_of(w, o?)?;
        Some((0..nb).map(|g| attitude(a.hostility[g], a.fear[g])).collect())
    };
    let civ_att = [att(slots[0])?, att(slots[1])?];
    let (bw, bh) = (w.game.city.blocks_w, w.game.city.blocks_h);
    let territory = (0..nb)
        .map(|g| if g < w.gangs.len() { crate::week::territory_grid(crate::week::gang_data(w, g)).clone() } else { grid(bw, bh) })
        .collect();
    let weight = (0..nb)
        .map(|g| if g < w.gangs.len() && crate::week::gang_data(w, g).running_for_mayor != 0 { campaign_weight_world(w, g) } else { 0 })
        .collect();
    let n = usize::from(e.count).saturating_sub(2).min(4);
    let candidates = e.gangs[..n].iter().map(|g| g.unwrap_or(0)).collect();
    let inp = SharesInput { territory, weight, civ_att, candidates };
    let m = WorldElection::new(w);
    Some(gang_election_shares(&m, &crate::gang_ai_handlers9::FilterMap::from_world(w), &inp))
}

/// `Election_start` 0x4BCD00 on the World (called when the mayor's week counter passes 21): the judges are game list
/// `+0xE4` (`lists.t15`, flag `+0x80` = `f_80`), the mayor `lists.t20` alive when its civilian part's life state
/// (`+0x6C` = civilian `+0x24`, `bits_24b`) is 0. Chunk 23: `+0x00` = 0, week `+0x01` = 1, hold + count = 0x80 | 2,
/// shares zeroed and then `Two_candidate_shares` 0x4BC1D0 ([`crate::gang_ai_handlers9::two_candidate_shares_world`]);
/// candidate references `g_2554` slot 0 / 1 = the picks (the mayor slot points at the mayor object; decided run 48 b:
/// the original stores the mayor's civilian part, `ADD EDI,0x48` at 0x4BCD6B, a branch the pseudo-C drops; the World
/// links whole objects, so the T20 is the same reference), slots 2..5 cleared. A new judge is made by
/// [`World::create_judge`] (`Person15_ctor` 0x486F90 + `Person15_init` 0x4870E0, appended to `+0xE4`). `Err`
/// (nothing changed) when the judge list is empty or a new judge is needed and the World has no data-file tables.
pub fn start_world(w: &mut World) -> Result<[StartPick; 2], &'static str> {
    use crate::world::ObjData;
    let judges: Vec<ObjId> = w.lists.t15.clone();
    let mut flags: Vec<u8> = judges
        .iter()
        .map(|&j| match &w.obj(j).data {
            ObjData::T15(t) => t.f_80,
            _ => 0,
        })
        .collect();
    let mayor = w.lists.t20.filter(|&m| match &w.obj(m).data {
        ObjData::T20(t) => t.base.base.base.bits_24b == 0,
        _ => false,
    });
    let mut e = Election::default();
    let picks = election_start(&mut e, mayor.is_some(), &mut flags).ok_or("Election_start: no judge (the original reads an uninitialised local)")?;
    if picks.contains(&StartPick::NewJudge) && (w.assets.is_none() || w.person_kit().is_none()) {
        return Err("Election_start: a new judge is needed and the World has no data-file tables (World::create_judge)");
    }
    for (i, &j) in judges.iter().enumerate() {
        if let ObjData::T15(t) = &mut w.obj_mut(j).data {
            t.f_80 = flags[i];
        }
    }
    // The searches run in order: a new judge (`World::create_judge`, draws) is made by the search that needs it.
    let mut objs = [None; 2];
    for (k, &p) in picks.iter().enumerate() {
        objs[k] = match p {
            StartPick::Mayor => mayor,
            StartPick::Judge(i) => judges.get(i).copied(),
            StartPick::NewJudge => {
                let id = w.create_judge().ok_or("Election_start: World::create_judge found no template")?;
                if let ObjData::T15(t) = &mut w.obj_mut(id).data {
                    t.f_80 = 1;
                }
                Some(id)
            }
        };
    }
    let slots = [objs[0], objs[1], None, None, None, None];
    let c = &mut w.game.chunk23;
    c.g_2554 = 0;
    c.g_2555 = e.week;
    c.packed = 0x80 | e.count;
    c.g_2578 = [0; 24];
    for (k, s) in slots.iter().enumerate() {
        let target = s.map_or(Ref::Null, Ref::To);
        match w.game_links.iter_mut().find(|l| l.field == "g_2554" && l.at[0] as usize == k) {
            Some(l) => l.target = target,
            None => w.game_links.push(crate::world::Link { field: "g_2554", at: [k as u32, 0, 0], target }),
        }
    }
    if let Some((a, b)) = slots[0].and_then(|c1| crate::gang_ai_handlers9::two_candidate_shares_world(w, c1)) {
        w.game.chunk23.g_2578[0..4].copy_from_slice(&a.to_le_bytes());
        w.game.chunk23.g_2578[4..8].copy_from_slice(&b.to_le_bytes());
    }
    Ok(picks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn judge_pick_rules() {
        assert_eq!(judge_pick(&[]), None);
        assert_eq!(judge_pick(&[0, 0, 0]), Some(StartPick::Judge(2)));
        assert_eq!(judge_pick(&[0, 1, 0]), Some(StartPick::NewJudge));
        let mut f = vec![0, 0];
        let mut e = Election::default();
        assert_eq!(election_start(&mut e, false, &mut f), Some([StartPick::Judge(1), StartPick::NewJudge]));
        assert_eq!(f, vec![0, 1, 1]);
        assert_eq!((e.week, e.hold, e.count), (1, true, 2));
    }

    // 0x4BCD00, tools/parity_election.py. The second search sees the first pick's flag.
    #[test]
    fn start_replaces_the_previous_race_and_searches_again() {
        use StartPick::{Judge, Mayor, NewJudge};
        for (alive, mut flags, picks, after) in [
            (true, vec![0, 0, 0], [Mayor, Judge(2)], vec![0, 0, 1]),
            (true, vec![0, 1, 0], [Mayor, NewJudge], vec![0, 1, 0, 1]),
            (true, vec![1, 1, 1], [Mayor, NewJudge], vec![1, 1, 1, 1]),
            (false, vec![0, 0, 0], [Judge(2), NewJudge], vec![0, 0, 1, 1]),
            (false, vec![0, 0, 1], [NewJudge, NewJudge], vec![0, 0, 1, 1, 1]),
            (false, vec![1, 1, 1], [NewJudge, NewJudge], vec![1, 1, 1, 1, 1]),
        ] {
            let mut e = Election { week: 3, hold: false, count: 6, civilians: [Some(1); 2], gangs: [Some(0); 4], votes: [11; 6] };
            assert_eq!(election_start(&mut e, alive, &mut flags), Some(picks));
            assert_eq!(flags, after);
            assert_eq!(e, Election { week: 1, hold: true, count: 2, ..Election::default() });
        }
    }

    #[test]
    fn empty_list_has_no_defined_judge_in_either_slot() {
        // The PE reads an uninitialised pointer at 0x4BCE47 (first search) or 0x4BCF9F (second).
        for alive in [false, true] {
            let mut flags = vec![];
            assert_eq!(election_start(&mut Election::default(), alive, &mut flags), None);
            assert!(flags.is_empty());
        }
    }

    #[test]
    fn own_gang_object_keeps_its_hostility() {
        let mut v = Voter { class: 0x1C, ..Default::default() };
        v.hostility[1] = 106;
        v.fear[1] = 64;
        // an own hood counts with the hostility zeroed ...
        assert_eq!(v.attitude(1, true), (256 - 64) >> 1);
        // ... a gang object does not (the original gave 149 for it in the Multiplayer 4 week 23 election)
        v.class = 0x1E;
        assert_eq!(v.attitude(1, true), 149);
        assert_eq!(v.attitude(1, false), 149);
    }

    #[test]
    fn campaign_weights() {
        assert_eq!(campaign_weight(&[]), 0);
        assert_eq!(campaign_weight(&[(12, Some(0x71))]), 0);
        assert_eq!(campaign_weight(&[(13, None)]), 1);
        assert_eq!(campaign_weight(&[(13, Some(0x71)), (13, None)]), 3);
    }
}
