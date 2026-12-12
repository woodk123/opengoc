// SPDX-License-Identifier: GPL-3.0-or-later
//! The new city's gang start state: the whole HQ pass `Gang_place_hqs` 0x6566A0 (thunk at 0x65640B; parts in
//! [`super::hq`]) as one call, and what it leaves for the World of the first week (steps 21-22: `Population_week`
//! 0x656413 and the week updates).
//!
//! [`hq_pass`] runs the draws in the emulator's order (seed 1 draw-exact through draw 1 183 421, test
//! `new_city_rust_map`). [`super::build::build_with`] uses [`apply_hqs`] and the returned starts to build the World.

use super::hq::{self, HoodInit, HqAttitude, HqSite, HqTables};
use crate::map::Map;
use crate::new_business::{Look, LookTables};
use crate::person::{IllegalConsts, PersonWorld};
use crate::rng::GameRng;
use formats::tables::constants::Constants;
use formats::tables::hoods::CharacterGeneration;

/// What the HQ pass made for one gang.
#[derive(Clone, Debug)]
pub struct GangStart {
    /// The quadrant searched ([`hq::quadrant_of`]).
    pub quadrant: usize,
    /// The HQ building and its block centre (gang `+0x2D0` / `+0x2D6`, sub 0x30/0x30).
    pub site: HqSite,
    /// The lieutenant (`Hood1C`, type 0x1C): the HQ building's new controller.
    pub lieutenant: HoodInit,
    /// The HQ tile (`TileKind2` of type 10 at the centre): `+0x5C` and its look.
    pub hq_b5c: u8,
    pub hq_look: Look,
    /// The attitude pass: one entry per building controller (type 0x0F) in the pass order.
    pub attitudes: Vec<HqAttitude>,
    /// The search's start move (Opponents 1..3 only).
    pub near: Option<hq::NearTrace>,
    /// The generator after this gang's part of the pass (after its attitude pass).
    pub seed_after: u32,
}

/// The tables and constants the pass reads.
pub struct HqInputs<'a> {
    pub tables: &'a HqTables<'a>,
    pub looks: LookTables<'a>,
    pub cg: &'a CharacterGeneration,
    pub k: &'a Constants,
    pub ic: &'a IllegalConsts,
    pub nicknames: i32,
    /// Game `+0x25BD` (Opponents): 1..3 move each HQ search's start ([`hq::hq_start_radius`]).
    pub opponents: u8,
}

/// `Gang_place_hqs` 0x6566A0: `rand() & 3`, then per gang 0..3 the HQ search on `map` ([`hq::find_hq`]; draws
/// nothing), the lieutenant ([`hq::lieutenant_init`]), the HQ tile ([`hq::hq_tile`]) and the attitude pass
/// ([`hq::controllers`] minus the HQ buildings so far, [`hq::attitude_pass`]).
///
/// `overrides[g]`: a site to use instead of the search's (`[None; 4]` = the original; seed 1 needs none since the
/// search skips the blocks near the earlier HQs). `None` if a quadrant has no candidate (the original's behaviour
/// then is not read).
pub fn hq_pass(
    map: &Map,
    inp: &HqInputs,
    pw: &mut PersonWorld,
    overrides: [Option<HqSite>; 4],
    rng: &mut GameRng,
) -> Option<[GangStart; 4]> {
    hq_pass_n(map, inp, pw, &overrides, 4, rng)?.try_into().ok()
}

/// [`hq_pass`] for `gangs` gangs (run 82 y, Fan "up to 8 gangs"): up to four the original's quadrants and draws;
/// 5..8 gangs search the 4 × 2 start areas ([`hq::area_of`]), each gang's draws after the gang before's, as the
/// original's four. In a Fan area without a candidate the search takes the whole city.
pub fn hq_pass_n(
    map: &Map,
    inp: &HqInputs,
    pw: &mut PersonWorld,
    overrides: &[Option<HqSite>],
    gangs: usize,
    rng: &mut GameRng,
) -> Option<Vec<GangStart>> {
    let r = (rng.next() & 3) as i32;
    let mut done: Vec<(i32, i32)> = Vec::new();
    let mut out: Vec<GangStart> = Vec::with_capacity(gangs);
    // 0x6566A0 installs each centre before the next lieutenant's Civilian_init.
    // 0x606DC0 skips a vacant lot (kind 1), but calls 0x6071E0 on a completed
    // HQ (kind 2), consuming door draws. Keep the caller's pre-HQ map intact.
    let mut live = map.clone();
    for g in 0..gangs {
        let quadrant = hq::area_of(g, r, gangs);
        let mut near_trace = None;
        let site = match overrides.get(g).copied().flatten() {
            Some(s) => s,
            None => {
                let near = hq::hq_start_radius(inp.opponents).map(|r| (r, &mut *rng, Some(&mut near_trace)));
                match hq::find_hq_near(&live, inp.tables, quadrant, &done, near) {
                    Some(s) => s,
                    None if gangs > 4 => (0..4).find_map(|q| hq::find_hq(&live, inp.tables, q, &done))?,
                    None => return None,
                }
            }
        };
        done.push(site.building);
        let mut person = PersonWorld { map: &live, faces: &mut *pw.faces, next_id: &mut *pw.next_id, ..*pw };
        let lieutenant = hq::lieutenant_init(&mut person, inp.cg, inp.k, inp.ic, inp.nicknames, g, rng);
        let mut hq_look = Look::default();
        let hq_b5c = hq::hq_tile(&inp.looks, &mut hq_look, rng);
        apply_hq(&mut live, g, &site);
        let ctl = hq::controllers(map, &done);
        let attitudes = hq::attitude_pass(&ctl, site.centre, map.rule_size(), rng);
        out.push(GangStart { quadrant, site, lieutenant, hq_b5c, hq_look, attitudes, near: near_trace, seed_after: rng.seed });
    }
    Some(out)
}

/// Writes the HQs into the map ([`apply_hq`] for gang 0..3 in order).
pub fn apply_hqs(map: &mut Map, gangs: &[GangStart]) {
    for (g, gs) in gangs.iter().enumerate() {
        apply_hq(map, g, &gs.site);
    }
}

/// One HQ on the map, as the emulator's map after the pass (`re/original/nc15/seed1.65640b.map` against the
/// step-11 dump; test `new_city_hq_emu`): the block centre becomes kind 2 (`TileKind2`) with main tile = the HQ
/// building; its look `+0x18` stays record 307 (category 13 index 0, `Look_generate(0xD, 0, 2, 2)`: the same record
/// as the kind-1 centre it replaces; `TileKind2_set_type`'s type 10 is not the look); `+0x28` of the centre and of
/// the building = `1 << gang`. The building's new look (house 0x55 / business 0x76, 0x71, 0x6C, vt +0x128) and the
/// controller (`+0x2C`, the lieutenant) are not on the Rust `Tile`: the look is the HQ pass's (`GangStart::hq_look`,
/// written by `save_city::fill_looks`; TILES of the 12 `run34_newcity` emulator goldens equal, run 49 E), the
/// controller the HQ runner (`populate::place_gang_members`, tile link `+0x2C`; MEMBER rows `1bc` and the
/// `run34_newcity_week` week-end goldens).
pub fn apply_hq(map: &mut Map, gang: usize, site: &HqSite) {
    let (cx, cy) = site.centre;
    if let Some(mut t) = map.tile_mut(cx, cy) {
        t.kind = 2;
        t.main = (site.building.0 as i16, site.building.1 as i16);
        t.flags28 = known_bit(gang);
    }
    if let Some(mut t) = map.tile_mut(site.building.0, site.building.1) {
        t.flags28 = known_bit(gang);
    }
}

/// `1 << gang` of `+0x28` for gangs 0..3; 0 for gangs 4..7 (run 82 z: bits 4..7 are not gang bits, bit 4 is "closed";
/// their HQs are marked in `crate::gang_bits` once the World is built, `build::build_with`).
fn known_bit(gang: usize) -> u8 {
    if gang < 4 {
        1 << gang
    } else {
        0
    }
}

/// The businesses of the set-up (game `+0x25C8`) in 0x6566A0, per gang right after its HQ (before the attitude
/// pass; no draws): `Spiral_walk` 0x60AD60 from the HQ centre (gang `+0x2D6`) over the map (blocks × 5) with callback
/// 0x657BE0(`limit` = `+0x25C8 − 1`, count, gang): it stops once the count reaches `limit`; a tile whose kind
/// (virtual `+0x20`) is 3 or 9, that is its own anchor (`Tile_anchor` 0x5C4610) and has no owner (virtual `+0xB0`)
/// gets the gang as owner (virtual `+0xB4` = `Tile_set_owner` 0x526570: bits of `+0x28`, block presence `+0x6A + g`,
/// territory grid, list `+0x21C`; then the unique append 0x434F60), count + 1. The HQ building already has its
/// gang as owner (the pass set it) and is skipped here, where the World has no owner on it. Gangs in order, so a
/// later gang sees the earlier claims. Returns the claimed tiles per gang. Run on the World after the gangs exist
/// (the pass itself runs on the Rust map before the World; the claims change nothing the later HQ searches read).
pub fn claim_businesses(w: &mut crate::world::World, gangs: &[GangStart], limit: i32) -> Vec<Vec<(i32, i32)>> {
    let mut out = vec![vec![]; gangs.len().max(4)];
    if limit <= 0 {
        return out;
    }
    let (bw, bh) = (w.game.city.blocks_w as i32, w.game.city.blocks_h as i32);
    let hq_buildings: Vec<(i32, i32)> = gangs.iter().map(|g| g.site.building).collect();
    for (g, gs) in gangs.iter().enumerate() {
        let Some(slot) = w.gangs.get(g) else { break };
        let boss = slot.boss;
        let owners: std::collections::HashMap<(u32, u8), bool> =
            w.tile_links.iter().map(|l| ((l.block, l.tile), l.f_30.obj().is_some())).collect();
        let mut claimed = vec![];
        let wr: &crate::world::World = w;
        let (cx, cy) = gs.site.centre;
        crate::territory::ring_walk(cx, cy, bw * 5, bh * 5, |x, y| {
            if claimed.len() as i32 >= limit {
                return false;
            }
            let Some(t) = crate::gang_ai_recruit::saved_tile(wr, x, y) else { return true };
            if t.kind != 3 && t.kind != 9 {
                return true;
            }
            if crate::gang_intel::tile_anchor_world(wr, x, y) != (x, y) || hq_buildings.contains(&(x, y)) {
                return true;
            }
            let key = (((y / 5) * bw + x / 5) as u32, ((y % 5) * 5 + x % 5) as u8);
            if owners.get(&key).copied().unwrap_or(false) {
                return true;
            }
            claimed.push((x, y));
            true
        });
        for &(x, y) in &claimed {
            let (bi, k) = (((y / 5) * bw + x / 5) as usize, ((y % 5) * 5 + x % 5) as usize);
            crate::tile_controller::set_owner(w, bi, k, Some(boss));
        }
        out[g] = claimed;
    }
    out
}
