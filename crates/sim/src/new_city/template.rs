// SPDX-License-Identifier: GPL-3.0-or-later
//! Step 1 of "a World from the new city" (re/notes/run14_newcity2_handover.md): a template [`World`].
//!
//! The sim only builds a `World` from save structures ([`World::from_save`]). A new city keeps everything the
//! install provides (rules tables, data-file assets, the game-object chunks' constants and layout, the vehicle
//! model templates of chunk 14) and starts with no objects. [`template`] takes a World loaded from a scenario,
//! converts it to the saved-game layout ([`crate::new_game::to_saved_layout`], as a started game is saved) and
//! then empties every object list (except the train, a fixed member of the lists), the gangs, the references,
//! the tile links and the unsaved run-time state.
//!
//! What is left for the next steps: the city map (`game.city` blocks / tiles: [`super::save_city`]), the owners of
//! the building tiles (`tile_links`), the people, the four gangs (`gangs` is empty after this), the seeds.
//! The chunk constants below game `+0x2600` were checked (run 49 E2, `run33_newcity::chunk_constants_against_g_lines`,
//! EmuNewCity8 `G` lines of 11 new cities): chunk 0's river table `+0x1398` and `+0x2DC` ([`set_city`]), chunk 6's
//! `+0x214` / `+0x505`, chunk 9's `+0x8C` / `+0x92` / `+0x93`, chunk 11 `+0x1220`, chunk 14's vehicle templates
//! `+0x24E6`, chunk 23 `+0x2554..+0x258F` and chunk 25 `+0x25A8` equal the template's; chunk 0's river band
//! `+0x14D8` / `+0x14D9` did not (the scenario's stayed; now the generator's, `build::build_with`). The others are
//! pointers / lists (chunks 3, 13, 16, 19..21) or past the dump (`+0x6F40`, `+0x86D8`); the names-used bitmaps
//! (chunk 4) are cleared (the new city's name pool starts empty) and the 40 tail bytes are kept.

use crate::world::{GameLists, ObjId, World};

/// The template World made from a loaded scenario (consumed). See the module documentation.
pub fn template(mut w: World) -> World {
    crate::new_game::to_saved_layout(&mut w);
    // The train is a fixed member of the lists (`GameLists::train`): keep the scenario's train and carriages as
    // objects 0, 1.. (without references) until the new city's own train (Train09_ctor, step 10) replaces it.
    let train = w.lists.train;
    let carriages: Vec<ObjId> = w.objects[train.index()].child_list("carriages").to_vec();
    let mut t = w.objects[train.index()].clone();
    t.owner = None;
    t.links.clear();
    let mut kept = vec![];
    for (k, c) in carriages.iter().enumerate() {
        let mut o = w.objects[c.index()].clone();
        o.owner = Some((ObjId(0), "carriages"));
        o.links.clear();
        kept.push(o);
        if let Some(l) = t.children.iter_mut().find(|l| l.field == "carriages") {
            l.ids[k] = ObjId(k as u32 + 1);
        }
    }
    w.objects.all_mut().clear();
    w.objects.push(t);
    w.tile_people.dirty.mark_all();
    w.objects.all_mut().extend(kept);
    w.lists = GameLists { train: ObjId(0), ..GameLists::default() };
    w.gangs.clear();
    w.game_links.clear();
    w.tile_links.clear();
    w.values.texts.clear();
    for g in &mut w.names_used.groups {
        for p in g.iter_mut() {
            p.bytes.iter_mut().for_each(|b| *b = 0);
        }
    }
    w.removed.clear();
    w.tile_people = Default::default();
    w.drive_kit = None;
    w.tile_marks.clear();
    w.riders_out.clear();
    w.vehicle_leaves.clear();
    w.bare_vehicles.clear();
    w.sound_bursts.clear();
    w.sound_events.clear();
    w.speech_events.clear();
    w.projectile_flags.clear();
    w.actor_tags.clear();
    w.wide_bits = Default::default();
    w.police_pool_stale.clear();
    w.lieutenant_at.clear();
    w.lieutenant_week_flags.clear();
    w.message_log = Default::default();
    w.week_news.clear();
    w.gang_week_takings = [[0; 2]; crate::gang_slots::MAX_GANGS];
    w.gang_week_crimes = [0; crate::gang_slots::MAX_GANGS];
    w.gang_intel_node = [[56; crate::gang_slots::MAX_GANGS]; crate::gang_slots::MAX_GANGS];
    w.reindex();
    w
}

/// Step 2: the new city's map as the World's city (chunk 2 blocks / tiles via [`super::save_city::to_saved_blocks`],
/// `b44` = the kind-3 business records, e.g. `StreetTiles::record`), the river table (chunk 0 `+0x1398`) and the
/// rail column `+0x2DC`. The quarter table `+0x1220` is kept from the scenario when the map has none (it is the same
/// in every file of the install, `quarter_table_is_one`). The cart-attack records are cleared.
/// `recs_23f0` (civic records), `slots` (the junction table) and the tram avenues `per_player` are the new city's,
/// set by the caller after this (`build::build_with`), as `g_16f4` (next id) and the seed. The other scalar city
/// fields (run 49 E, EmuNewCity8 `G` dumps of 19 new cities at the end of `Game_new_city`, game bytes 0..0x2600):
/// `g_16d8` / `g_16d9` = 1, `g_20c` = 0x01010101, `g_16ec` = 1, `g_2594` = 0 on every dump, the scenario's values;
/// the portrait base `g_16e0` = 0 on every dump (`Game_ctor` 0x650EE0 writes `rand()` then 0; the scenario has
/// 30612): set here. The session supplies the clock pair `g_16dc` / `g_944` from the previous game
/// for an in-place rebuild or from `Game_reset_clock` 0x5C3C50 for a fresh launch.
/// the power shares `g_2598` come from `PowerShare_week` in the build's week
/// tail (`build::build_with`); `g_849c` / `g_84a0` (past the dump) are zeroed by `Game_ctor` (the scenario's are 0);
/// `g_86d4` is the launch's seed (`game::session_city`).
pub fn set_city(w: &mut World, map: &crate::map::Map, b44: &dyn Fn(i32, i32) -> Option<u8>) {
    set_city_with(w, map, b44, &|_, _| false)
}

/// [`set_city`] with the kind-7 tiles `TileKind7_setup` 0x55E8B0 made ([`super::StreetTiles::kind7_constructed`]):
/// their `+0x48` = 999 is saved as `v_44[1]`.
pub fn set_city_with(w: &mut World, map: &crate::map::Map, b44: &dyn Fn(i32, i32) -> Option<u8>, k7_ctor: &dyn Fn(i32, i32) -> bool) {
    let c = &mut w.game.city;
    c.blocks = super::save_city::to_saved_blocks_with(map, b44, k7_ctor).into();
    c.blocks_w = map.blocks_w as u32;
    c.blocks_h = map.blocks_h as u32;
    // The territory edge planes (chunk 3) are new blocks: `Game_new_city` 0x654C50 allocates the four buffers
    // (`+0x988` / `+0x98C` / `+0x990` / `+0x994`) with `operator_new` at `blocks_w * blocks_h` bytes (`+0x2C8` ×
    // `+0x2CC`, sites 0x65501F / 0x655032 / 0x655044 / 0x655056) and zeroes each with `rep stosd` / `stosb`
    // (0x655072..0x6550C3), so a generated city never carries the template's edges. `plan_overlay::territory_edges`
    // writes them again at each organiser open.
    let n = c.blocks.len();
    for m in w.game.block_maps.maps.iter_mut().filter(|m| !m.is_empty()) {
        m.clear();
        m.resize(n, 0);
    }
    let c = &mut w.game.city;
    c.cart.clear();
    c.g_16e0 = 0;
    let h = &mut w.game.chunk0;
    h.history = map.bands.iter().map(|b| formats::save::misc::HistoryEntry { value: b.value, step: b.step as u8 as u32 }).collect();
    h.g_2dc = map.g_2dc as u32;
    if !map.quarters.is_empty() {
        w.game.chunk11.g_1220.clone_from(&map.quarters);
    }
}

/// Copies of one object of each person type in `types` from `src` (a scenario World), without owner, children or
/// references: the class prototypes the weekly code copies new people from (`Population_week`'s template, which
/// looks in lists `+0x124` / `+0x64` first). Take them before [`template`] consumes the scenario.
pub fn prototypes(src: &World, types: &[u8]) -> Vec<crate::world::Object> {
    types
        .iter()
        .filter_map(|&t| src.objects.iter().find(|o| o.data.actor().is_some_and(|a| a.base.kind == t)))
        .map(|o| {
            let mut o = o.clone();
            o.owner = None;
            o.links.clear();
            for l in &mut o.children {
                l.ids.clear();
            }
            o
        })
        .collect()
}

/// Puts [`prototypes`] into the World as removed objects (in no list; their slots stay, as every removed object).
/// The original constructs new people with the class constructors; the prototypes stand in for the constructor
/// defaults. For the new city's own objects that is checked (run 49 E, `run33_newcity::actor_bits_against_emulator_objects`:
/// every saved Actor / Person / Civilian field of the civilians, groups, judges, attorneys and owners equals the
/// emulator's raw bytes). The weekly people made later (run 51 d, closed): `Population_week`'s new hoods /
/// accountants / lawyers copy these prototypes but write the init's body / sex / name-group bytes and every other
/// saved field themselves (run 35 M3 / M4, `population_week::store`; field-equal to the emulated `Week_end` in
/// run35_week_fields); `create_civilians` copies a resident and writes the bits too (run 49 b2); group followers,
/// judges / attorneys and informers start from `crate::world::ctor_civilian` (run 50 d6), not from a prototype.
pub fn keep_prototypes(w: &mut World, protos: Vec<crate::world::Object>) {
    for o in protos {
        let id = ObjId(w.objects.len() as u32);
        w.objects.push(o);
        w.removed.insert(id);
        w.tile_people.dirty.mark(id);
    }
    w.reindex();
}

/// The business records of a new city (`Game_new_city` loads `Data\economics.txt` afresh; the template World
/// carries the scenario's records): every record's city capacity `+0x58`, CC Min `+0x5C`, CC Max `+0x60` from the
/// file, drift momentum / last drift `+0x53` / `+0x54` = 0, and the number present `+0x64` (the loader zeroes the
/// file's NP) = 0x40 per building set up on the new map: `supply` = the generator's own counts
/// ([`crate::new_city::StreetTiles::supply`], run 34 T: every record equal to EmuNewCity8's after `Economy_new`),
/// else (no generator counts) every own-anchor kind-3 / kind-9 tile (`a` = −1) of `w.game.city` for its `+0x44`.
/// `no_docks`: `Economy_new` cleared the docks record. Then `Game_new_city`'s CC-0 step (below). Call after
/// [`set_city`] and before the drifts. The other record fields stay the scenario's (the same file values for the
/// static ones): checked (run 49 E), the ECON rows of the 12 `run34_newcity` emulator goldens cover every saved
/// field but the name and phrases (texts from the same file) and are equal.
pub fn fresh_business_records(w: &mut World, file: &formats::tables::economics::Economics, supply: Option<&[i32]>, no_docks: bool) {
    use formats::save::city::TileBody;
    let n = w.game.economy.businesses.len();
    let mut present = vec![0u32; n];
    for b in &w.game.city.blocks {
        for t in &b.tiles {
            if t.a != -1 {
                continue;
            }
            if let TileBody::Kind3 { k3, .. } | TileBody::Kind9 { k3, .. } = &t.body {
                if let Some(p) = present.get_mut(usize::from(k3.b_44)) {
                    *p += 0x40;
                }
            }
        }
    }
    // run 34 T: the generator's own counts when it has them (every set-up, every building it made, also the
    // kind-6 / 7 / 8 ones and the houses a later block type deleted)
    if let Some(sv) = supply {
        for (p, &v) in present.iter_mut().zip(sv) {
            *p = v as u32;
        }
    }
    for ((r, f), np) in w.game.economy.businesses.iter_mut().zip(&file.businesses).zip(present) {
        r.i_58[0] = f.city_capacity as u32;
        r.i_58[1] = f.city_capacity_min as u32;
        r.i_58[2] = f.city_capacity_max as u32;
        r.i_58[3] = np;
        r.b_53 = [0, 0];
    }
    // `Economy_new` without a river zeroes the docks record's CC, CC Min, CC Max and number present (run 34 T)
    if no_docks {
        if let Some(r) = w.game.economy.businesses.get_mut(0x7C) {
            r.i_58[..4].fill(0);
        }
    }
    // `Game_new_city` right after `Economy_new` (decomp lines 283..293; run 34 T, EmuNewCity8 snapshots seed 3:
    // between `Economy_new` and the HQ pass): every record of the group slots 0 and 1 (the first `count[0] +
    // count[1]` records) whose city capacity is 0 (the file's) and whose number present is not takes it as its
    // capacity. The generator built such records up to CC Max (0x54D850's `CC == 0` branch).
    let e = &mut w.game.economy;
    let n = (e.group_counts[0] as usize).wrapping_add(e.group_counts[1] as usize);
    for r in e.businesses.iter_mut().take(n) {
        if r.i_58[0] == 0 && r.i_58[3] != 0 {
            r.i_58[0] = r.i_58[3];
        }
    }
}

/// The set-ups of the generator's buildings (run 34 T): each `(tile, set-up)` writes the anchor's start percent
/// `+0x52`, bank `+0x48` (from its record's `+0x68`), efficiency `+0x4C` and protection `+0x4E` = record `+0x3A`
/// ([`crate::new_city::OwnerSetup`]); `hq` = the HQ buildings with their size byte (the HQ pass's vt `+0x128`,
/// `week_tail::hq_size`) in place of the efficiency. Kind-3 / kind-9 anchors only.
pub fn apply_setups(w: &mut World, setups: &[((i32, i32), crate::new_city::OwnerSetup)], hq: &[((i32, i32), u8)]) {
    use formats::save::city::TileBody;
    let bw = w.game.city.blocks_w as i32;
    let at = |(x, y): (i32, i32)| ((y / 5) * bw + x / 5, (y % 5) * 5 + x % 5);
    for &(pos, s) in setups {
        let (bi, k) = at(pos);
        let Some(t) = w.game.city.blocks.get_mut(bi as usize).and_then(|b| b.tiles.get_mut(k as usize)) else { continue };
        if t.a != -1 {
            continue;
        }
        let (TileBody::Kind3 { k3, .. } | TileBody::Kind9 { k3, .. }) = &mut t.body else { continue };
        let (bank, protection) = w.game.economy.businesses.get(usize::from(k3.b_44)).map_or((0, 0), |r| (r.i_58[4] as i32, r.protection));
        k3.b_52 = s.start_pct;
        k3.v_48 = s.bank(bank) as u32;
        k3.b_4c = s.efficiency;
        k3.w_4e = protection;
    }
    for &(pos, size) in hq {
        let (bi, k) = at(pos);
        let Some(t) = w.game.city.blocks.get_mut(bi as usize).and_then(|b| b.tiles.get_mut(k as usize)) else { continue };
        if let TileBody::Kind3 { k3, .. } | TileBody::Kind9 { k3, .. } = &mut t.body {
            k3.b_4c = size;
        }
    }
}

/// Game `+0x23F0`: the 37 Pos records of the new city's plan (chunk 2 `recs_23f0`), as `Economy_new` leaves them
/// (run 33 C, EmuNewCity8 game bytes of seeds 2 / 6 / opponents 2, every record equal): the six civic buildings'
/// tiles (5 bx + 1, 5 by + 2) in slot order `+0x23F0` police HQ (`civic[3]`), `+0x23F6` FBI (`civic[2]`),
/// `+0x23FC` city hall (`civic[0]`), `+0x2402` court (`civic[1]`), `+0x2408` `civic[5]` (its tile (1, 1)),
/// `+0x240E` `civic[4]`; then block positions: `+0x2414` the centre, `+0x241A` the four type-0x10 blocks,
/// `+0x2432` the six landmarks, `+0x2456` the type-4, `+0x246E` the type-7 blocks, `+0x2486` the two-block lots,
/// `+0x249E` unset (−1, −1), `+0x24A4` the type-0x39 blocks, `+0x24BC` the docks block; `+0x24C2` the station's
/// tile (5 x + 2, 5 y + 2) and `+0x24C8` the docks' tile (5 x + 2, 5 y + 2). Sub-tile bytes 0x30, 0x30; a record
/// the plan does not have stays (−1, −1) (`Pos_ctor`).
pub fn civic_records(p: &super::CityPlan) -> Vec<formats::save::report::Rec6> {
    let rec = |x: i32, y: i32| formats::save::report::Rec6 { a: x as u16, b: y as u16, c: 0x30, d: 0x30 };
    let unset = rec(-1, -1);
    let tile = |b: (i32, i32), dx: i32, dy: i32| if b.0 < 0 || b.1 < 0 { unset } else { rec(b.0 * 5 + dx, b.1 * 5 + dy) };
    let block = |b: (i32, i32)| if b.0 < 0 || b.1 < 0 { unset } else { rec(b.0, b.1) };
    // a refused civic building (`CityPlan::civic_refused`, bug NC1) keeps the raw block position Economy_new wrote
    let civic = |k: usize, dx: i32, dy: i32| if p.civic_refused[k] { block(p.civic[k]) } else { tile(p.civic[k], dx, dy) };
    let mut out = vec![
        civic(3, 1, 2),
        civic(2, 1, 2),
        civic(0, 1, 2),
        civic(1, 1, 2),
        civic(5, 1, 1),
        civic(4, 1, 2),
        block(p.centre),
    ];
    out.extend(p.blocks10.iter().map(|&b| block(b)));
    out.extend(p.landmarks.iter().map(|&b| block(b)));
    out.extend(p.blocks4.iter().map(|&b| block(b)));
    out.extend(p.blocks7.iter().map(|&b| block(b)));
    out.extend(p.blocks2486.iter().map(|&b| block(b)));
    out.push(unset);
    out.extend(p.blocks39.iter().map(|&b| block(b)));
    out.push(block(p.docks));
    out.push(p.station.map_or(unset, |s| tile(s, 2, 2)));
    // `Economy_new` leaves the docks' tile Pos unset when this map has no river (new_city.md, step 10).
    out.push(if p.has_river { tile(p.docks, 2, 2) } else { unset });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use formats::GameDir;

    /// `Game_new_city` 0x654C50 replaces the four territory edge planes (save chunk 3, game `+0x988 + 4g`) with
    /// `operator_new` (0x76A240) buffers of `blocks_w * blocks_h` bytes (sites 0x65501F / 0x655032 / 0x655044 /
    /// 0x655056) zeroed by `rep stosd` + `stosb` (0x655072..0x6550C3), so a template's edges never reach a generated
    /// city. A scenario's planes are non-empty (Scene 1 ships edges); after [`set_city`] every plane is one zeroed
    /// byte per block. Skips without an install.
    #[test]
    fn set_city_zeroes_the_template_edge_planes() {
        let game = GameDir::locate(&[]).unwrap_or_else(|_| GameDir::new(std::path::PathBuf::new()));
        let Ok(bytes) = std::fs::read(game.path("Scenarios/Scene1.dat")) else {
            eprintln!("no Scene 1: skipped");
            return;
        };
        let Ok(tables) = formats::tables::Tables::load(&game) else {
            eprintln!("no tables: skipped");
            return;
        };
        let mut w = World::from_save(formats::save::parse(&bytes).expect("Scene 1 parses"), tables);
        assert!(w.game.block_maps.maps.iter().any(|m| m.iter().any(|&b| b != 0)), "Scene 1 ships non-empty planes");
        let planes = w.game.block_maps.maps.len();
        let map = w.place_map();
        set_city(&mut w, &map, &|_, _| None);
        let blocks = w.game.city.blocks.len();
        assert_eq!(blocks, map.blocks.len());
        assert_eq!(w.game.block_maps.maps.len(), planes);
        for (g, plane) in w.game.block_maps.maps.iter().enumerate() {
            if plane.is_empty() {
                continue;
            }
            assert_eq!(plane.len(), blocks, "plane {g} has one byte per block");
            assert!(plane.iter().all(|&b| b == 0), "plane {g} is Game_new_city's zeroed allocation");
        }
    }
}
