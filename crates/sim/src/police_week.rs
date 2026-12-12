// SPDX-License-Identifier: GPL-3.0-or-later
//! The patrol part of the police weekly 0x56D5E0 (its step 8, after the crime events) on a [`World`]: the
//! business guards `Police_business_guards` 0x575330 and patrols `Police_business_patrols` 0x575F40
//! (`sim::patrol::business`, no random numbers) and the area patrols `Police_allocate_patrols` 0x577450
//! (`sim::patrol::alloc`, draws), with each new area patrol placed by `Patrol_start_pos` 0x74A770
//! (`sim::patrol::point::start_pos`, draws). docs/systems/patrols.md; the call site: docs/systems/week_run.md.
//!
//! What the World gets: the business records (police item lists, `Type21Item` wanted `+0x04` / timer `+0x28`, new
//! records appended) with their officers (refs `items.+8`), the policeman pool (child list `type11`) and the cell
//! lists (refs `grid`). A pool policeman who becomes a patrol is replaced by a **new** detective object and a
//! dismissed patrol by a new policeman, as in the original ([`renew`]); his position and orders are not changed. Block `+0x76` ("trouble near") and
//! `+0x74` (score part) come from [`World::block_trouble`] (`trouble.rs`; not saved, 0 after a load as in the original).

use crate::patrol::alloc::{self, AllocFixes, AllocInput, BlockInfo, Officer, Patrols};
use crate::patrol::business::{self, Building, Change, Mode, Record};
use crate::patrol::point::start_pos;
use crate::world::{Link, ObjData, ObjId, Ref, World};
use formats::save::city::TileBody;


/// What [`patrols_week`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PatrolsWeek {
    pub buildings: u32,
    pub records_added: u32,
    pub business_created: u32,
    pub business_dismissed: u32,
    pub area_created: u32,
    pub area_dismissed: u32,
    /// New area patrols whose start position search gave up (the original would keep searching).
    pub not_placed: u32,
}

/// The sort key of `Patrol_cmp` 0x5783F0: `Actor_attitude` 0x5A4400 of the actor's **current** hostility `+0x18`
/// and fear `+0x1C` ((h - f + 256) >> 1 per gang), not the stored `+0x20` bytes (they lag behind; the new city's
/// pool sorts only fit with the live value, run 17).
fn attitude(w: &World, o: ObjId) -> [u8; crate::gang_slots::MAX_GANGS] {
    w.obj(o).data.actor().map_or([0; crate::gang_slots::MAX_GANGS], |a| {
        let (h, f) = (a.hostility.bytes(), a.fear.bytes());
        std::array::from_fn(|g| actor_attitude(h, f, g as u8) as u8)
    })
}

fn write_business_items(items: &mut [Vec<formats::save::objects::person::Type21Item>], lists: &[Vec<Record<ObjId>>]) {
    for (li, records) in lists.iter().enumerate() {
        let Some(out) = items.get_mut(li) else { continue };
        for (k, r) in records.iter().enumerate() {
            if k >= out.len() {
                let mut it = out.first().cloned().unwrap_or_else(|| formats::save::objects::person::Type21Item {
                    f_00: r.kind,
                    f_28: 7,
                    f_04: 0,
                    pos: formats::save::objects::Pos { x: -1, y: -1, f_4: 0x30, f_5: 0x30 },
                });
                it.f_00 = r.kind;
                it.pos.x = r.x;
                it.pos.y = r.y;
                out.push(it);
            }
            out[k].f_00 = r.kind;
            out[k].f_04 = r.wanted as u32;
            out[k].f_28 = r.timer as u32;
            out[k].pos.x = r.x;
            out[k].pos.y = r.y;
        }
    }
}

fn business_item_links(lists: &[Vec<Record<ObjId>>]) -> Vec<Link> {
    let mut links = Vec::new();
    for (li, list) in lists.iter().enumerate() {
        for (k, r) in list.iter().enumerate() {
            for (j, &o) in r.patrols.iter().enumerate() {
                links.push(Link { field: "items.+8", at: [li as u32, k as u32, j as u32], target: Ref::To(o) });
            }
        }
    }
    links
}

fn store_business_records(w: &mut World, police: ObjId, lists: &[Vec<Record<ObjId>>]) {
    if let ObjData::T21(t) = &mut w.obj_mut(police).data {
        write_business_items(&mut t.items, lists);
    }
    let p = w.obj_mut(police);
    p.links.retain(|l| l.field != "items.+8");
    p.links.extend(business_item_links(lists));
}

fn write_area_counter_bytes(bytes: &mut [u8], per_gang: &[i32]) {
    for (g, &v) in per_gang.iter().take(crate::gang_slots::MAX_GANGS).enumerate() {
        let start = 4 * g;
        if let Some(slot) = bytes.get_mut(start..start + 4) {
            slot.copy_from_slice(&v.to_le_bytes());
        }
    }
}

pub(crate) fn write_area_counters(t: &mut formats::save::objects::person::Type21, per_gang: &[i32]) {
    write_area_counter_bytes(&mut t.f_ed8[..], per_gang);
}

fn tile(w: &World, x: i32, y: i32) -> Option<&formats::save::city::Tile> {
    let c = &w.game.city;
    let (bw, bh) = (c.blocks_w as i32, c.blocks_h as i32);
    if x < 0 || y < 0 || x >= bw * 5 || y >= bh * 5 {
        return None;
    }
    c.blocks[((y / 5) * bw + x / 5) as usize].tiles.get(((y % 5) * 5 + x % 5) as usize)
}

/// The buildings the two business steps visit: anchors of kind 3 and 8 with an item list, tile positions x outer,
/// y inner. Economy record (0x84 bytes): `group_first[0] + business type` for kind 3 (game `+0x9BC`),
/// `group_first[6] + sub-type` for kind 8 (`+0x9D4`); guards use bytes `+0x47` / `+0x48`, patrols `+0x49` / `+0x4A`.
fn buildings(w: &World, mode: Mode) -> Vec<Building> {
    let c = &w.game.city;
    let (tw, th) = (c.blocks_w as i32 * 5, c.blocks_h as i32 * 5);
    let e = &w.game.economy;
    let anchors = crate::population_week::Kind8Anchors::new(w);
    let mut out = Vec::new();
    for x in 0..tw {
        for y in 0..th {
            let Some(t) = tile(w, x, y) else { continue };
            let (kind, sub, building) = match &t.body {
                TileBody::Kind3 { k3, building } if t.a == -1 => (3u8, k3.b_44, building),
                TileBody::Kind8 { b_44, building } => {
                    if anchors.anchor(w, x, y, *b_44) != (x, y) {
                        continue;
                    }
                    (8u8, *b_44, building)
                }
                _ => continue,
            };
            let Some(list) = business::item_list(kind, sub) else { continue };
            let slot = if kind == 3 { 0 } else { 6 };
            let rec = e.businesses.get(e.group_first[slot] as usize + usize::from(sub));
            let (base, max) = match (rec, mode) {
                (Some(r), Mode::Guard) => (r.b_3c[11], r.b_3c[12]),
                (Some(r), Mode::Patrol) => (r.b_3c[13], r.b_3c[14]),
                (None, _) => (0, 0),
            };
            out.push(Building {
                x: x as i16,
                y: y as i16,
                list,
                base,
                max,
                // Police_trouble_near 0x666EA0: block +0x76 within ±4 blocks (trouble.rs)
                trouble: w.trouble_near(x, y),
                // virtual +0x88 = (+0x38 >> 3): bit 0x20 is bit 5 of the saved bits_38_b.
                flag_20: building.bits_38_b & 0x20 != 0,
            });
        }
    }
    out
}

/// The objects of a patrol step made new as in the original: a pool policeman who became a patrol is deleted and
/// a new detective (type 0x12, `Investigator12` copied by 0x748A60: `+0x88` = 0, no route) takes his place in the
/// patrol list `field` of the police; a dismissed patrol is deleted and a new policeman (type 0x11 copied by
/// 0x519950) takes his place in the pool. With `map` (the business steps 0x575330 / 0x575F40, not the area
/// patrols 0x577450) the new detective is placed at his `(x, y)` item with sub-tile 0x30 / 0x30 and the new
/// policeman at the station `+0xEE8` (vt +4 `Civilian_set_pos`, run 18). The new objects' game ids are copied
/// (0x5A18C0 copies actor `+0x40`; only `Actor_init` 0x5A2CD0 takes a fresh id, and the renew path does not call it,
/// run 18). `order` = `Some(1)` gives the new guard detective his type-1 order (0x566900 + 0x745860 case 1),
/// `Some(0xE)` the new patrol his type-0xE order (a block grid with his record's block set; run 19).
/// `retaken` (run 50 b2): patrols dismissed and taken from the pool again in the same step ([`retaken`]); the
/// original copied them into policemen at the dismissal, so each is copied twice (0x519950, then 0x748A60) and the
/// new detective is appended to `field` like any other new patrol.
fn renew<'a>(
    w: &mut World,
    police: ObjId,
    pool: &mut [ObjId],
    dismissed: &[ObjId],
    patrols: impl Iterator<Item = (&'a mut ObjId, Option<crate::behaviour::Pos>)>,
    field: &'static str,
    map: Option<&Map>,
    order: Option<u8>,
    serials: Option<&std::collections::HashMap<ObjId, i16>>,
    sent_back: &[ObjId],
    retaken: &[ObjId],
    events: Option<&[Change<ObjId>]>,
) {
    let station = crate::patrol::squad::station(w);
    // The original works building by building in the order of the step's events (a dismissal, a new patrol, ...):
    // each person copy retires the old object at once, so game list `+0x24` gets the retired objects in event
    // order, the dismissed ones and the new patrols' policemen interleaved (measured: a multiplayer start's week
    // after a raid, chunk 15). The two loops below keep the lists of the objects in order; the retired objects
    // are put in event order at the end.
    let tail = w.lists.objects.len();
    let mut keys: Vec<(ObjId, usize)> = Vec::new();
    let rank = |c: &dyn Fn(&Change<ObjId>) -> bool| events.and_then(|e| e.iter().position(|x| c(x))).unwrap_or(usize::MAX);
    for o in pool.iter_mut() {
        // a guard squad member sent back (0x575330 l.2932-3060 / l.3297-3311): `+0x88` = 0, the pool, vt +4 to the
        // station `+0xEE8`. Run 45 J: in pool order, i.e. record by record as the original's scan (a dismissed
        // record's members, then its detective's copy below; a shrunk record's first members), interleaved with
        // the copies of the dismissed detectives
        if sent_back.contains(o) {
            clear_link(w, *o, "+0x88");
            w.obj_mut(*o).owner = Some((police, "type11"));
            if let Some(m) = map {
                person_set_pos(w, m, *o, station);
            }
            continue;
        }
        // 0x577450 (decomp/FUN_00577450.c l.523-616) copies every dismissed cell entry into a new `Person11` and
        // calls its vt +8, whatever its class: a cell entry can be a pool policeman (type 0x11) when the weekly
        // grid rule followed a dissolved patrol's id to him, and `Police_sweep_squads` may have put him into a
        // squad's members `+0x98` since. Run 17 (save A weeks 8-9: a live T11 in the pool owned by a squad).
        let base = match &w.obj(*o).data {
            ObjData::T12(t) => Some(t.base.clone()),
            ObjData::T11(t) if dismissed.contains(o) => Some((**t).clone()),
            _ => None,
        };
        if let Some(p) = base {
            let old = *o;
            *o = policeman_from(w, police, *o, p, map, station);
            keys.push((old, rank(&|c| matches!(c, Change::Dismissed(d) if *d == old))));
        }
    }
    for (o, at) in patrols {
        // run 50 b2: a patrol dismissed earlier in this step and taken from the pool again (the pool ran short, so
        // the copy appended at its tail was reached): the original made his policeman copy at the dismissal
        // (0x519950) and now copies that one into the new detective, so he is renewed twice (two retired objects)
        let orig = *o;
        if retaken.contains(o) {
            if let ObjData::T12(t) = &w.obj(*o).data {
                let p = t.base.clone();
                let old = *o;
                *o = policeman_from(w, police, *o, p, map, station);
                keys.push((old, rank(&|c| matches!(c, Change::Dismissed(d) if *d == orig))));
            }
        }
        if let ObjData::T11(t) = &w.obj(*o).data {
            let mut b: Type11 = (**t).clone();
            detective_copy(&mut b);
            copy_set_pos_draws(w, pos6(&b.base.base.base.base.pos));
            // 0x575330 / 0x575F40 after the copy 0x748A60: the route `+0x54` deleted and the queue `+0x78`
            // cleared (0x569230)
            b.base.base.route = None;
            b.routes.clear();
            let det = Type12 { base: b, members: Vec::new(), vehicle: None };
            let links = new_patrol_links(&w.obj(*o).links);
            // the old policeman's vt +8 0x51B5F0 (`+0x88` = 0, Civilian 0x5DC040, his orders freed): retired, not
            // freed (decomp/all/0x00570000.c l.2624, 3269, 3893, 5130; run 15, was `remove_object`)
            retire_policeman(w, *o);
            keys.push((*o, rank(&|c| matches!(c, Change::Created { officer, .. } if *officer == orig))));
            let n = w.add_object(Class::T12, ObjData::T12(Box::new(det)), Some((police, field)));
            w.obj_mut(n).children.push(crate::world::ChildList { field: "members", ids: Vec::new() });
            w.obj_mut(n).links = links;
            drop_message_stack(w, n);
            // 0x575330 (0x575DD1) / 0x575F40: vt +4 to the record's (x, y) with sub-tile 0x30 / 0x30 (`Pos_ctor`)
            if let (Some(m), Some(at)) = (map, at) {
                person_set_pos(w, m, n, at);
            }
            // 0x575330 (l.3274-3287): a template `ReportObject_ctor` 0x566900(0, 1) with type `+0xC` = 1 and the
            // target `+0x10` / `+0x14` = the record's (x, y, 0x30, 0x30), given by 0x745860 case 1: a new order,
            // `+4` (order `+8`) = the type's order time (game `+0x16F8 + 0x20`), `Order_reset` 0x568810 (copies
            // the head), appended to the queue `+0x78` (0x568FE0). Serials: see [`template_order`].
            // 0x575F40 (0x576942..0x5769B0, run 19): template type 0xE, its grid `+0x24` (order `+0x28`) =
            // `BitGrid_alloc` 0x4124E0(map blocks w, h) with the block (x / 5, y / 5) of the record set
            // (`BitGrid_set` 0x411E80); 0x745860 case 0xE sets no time and no target (`Order_copy` 0x567220).
            if let (Some(kind), Some(at)) = (order, at) {
                // the patrol step's serials come from [`patrol_serials`] (dismissals interleaved)
                let mut s = serials.and_then(|m| m.get(&orig).copied()).unwrap_or(w.order_serial);
                let mut head = template_order(&mut s);
                if serials.is_none() {
                    w.order_serial = s;
                }
                head.f_10 = kind;
                if kind == 0xE {
                    let m = map.expect("the patrol order needs the map");
                    head.grid_28 = crate::plans::galloc(m.blocks_w, m.blocks_h);
                    crate::plans::gset(&mut head.grid_28, i32::from(at.x) / 5, i32::from(at.y) / 5);
                } else {
                    head.f_08 = w.tables.crimes.get(usize::from(kind)).map_or(0, |c| c.order_time as i16);
                    head.pos_14 = formats::save::objects::Pos { x: at.x, y: at.y, f_4: at.sx as u8, f_5: at.sy as u8 };
                }
                if let ObjData::T12(t) = &mut w.obj_mut(n).data {
                    t.base.routes.push(formats::save::objects::person::Route { head, steps: Vec::new() });
                }
            }
            *o = n;
        }
    }
    if events.is_some() && w.lists.objects.len() > tail + 1 {
        let mut part: Vec<ObjId> = w.lists.objects.split_off(tail);
        let key = |id: &ObjId| keys.iter().find(|(k, _)| k == id).map_or(usize::MAX, |(_, r)| *r);
        part.sort_by_key(key);
        w.lists.objects.extend(part);
    }
}

/// `Policeman_from_detective` 0x519950 on a World object: the policeman copy `p` (type 0x11 part of `o`) replaces
/// `o` in the pool `type11`; `o` is retired; the copy keeps `o`'s links except `+0xBC` / `+0xC0` and goes to the
/// station with `map` (the business steps).
fn policeman_from(
    w: &mut World,
    police: ObjId,
    o: ObjId,
    mut p: Type11,
    map: Option<&Map>,
    station: crate::behaviour::Pos,
) -> ObjId {
    policeman_copy(w, &mut p);
    // 0x519950 (run 17): `Person_copy` 0x4A4610 deep-copies the route `+0x54` (0x568CF0), 0x569660 the
    // queue `+0x78`, and `+0x88` / `+0x8C` are copied; nothing after the copy clears them here (the next
    // pool loop clears `+0x88`). Type 0x11 is 0x98 bytes: the detective's +0xBC / +0xC0 go.
    let links: Vec<Link> = w.obj(o).links.iter().filter(|l| l.field != "+0xBC" && l.field != "+0xC0").cloned().collect();
    // the old detective's vt +8 0x74AAB0 (-> Civilian 0x5DC040): retired, not freed (0x575330
    // decomp/all/0x00570000.c l.3228; run 15, was `remove_object`)
    crate::actions::retire(w, o);
    let n = w.add_object(Class::T11, ObjData::T11(Box::new(p)), Some((police, "type11")));
    w.obj_mut(n).links = links;
    drop_message_stack(w, n);
    list_copy_at_pos(w, n);
    // 0x575330 / 0x575F40: the copy gets vt +4 (`Civilian_set_pos`) to the station `+0xEE8` (0x577450 none)
    if let Some(m) = map {
        person_set_pos(w, m, n, station);
    }
    n
}

/// The patrols dismissed in a business step and taken from the pool again later in the same step (the World keeps
/// the dismissed object, by id, in the pool until [`renew`]).
fn retaken(changes: &[Change<ObjId>]) -> Vec<ObjId> {
    let mut out = Vec::new();
    for (i, c) in changes.iter().enumerate() {
        if let Change::Dismissed(o) = *c {
            let again = changes[i + 1..].iter().any(|c| matches!(c, Change::Created { officer, .. } if *officer == o));
            if again && !out.contains(&o) {
                out.push(o);
            }
        }
    }
    out
}

/// The order serials (global 0x79D59C) of the patrol step 0x575F40 in the original's order of events (building by
/// building): every person copy takes one serial per order it copies, the route `+0x54` and each order of the queue
/// `+0x78` (`OrderQueue_copy` 0x569660 makes them with `ReportObject_ctor(0, 1)`; the copy keeps the old id). A
/// dismissed patrol is copied into a new policeman at once (`Policeman_from_detective` 0x519950); a new patrol is
/// the pool policeman's copy (`Detective_from_policeman` 0x748A60), then his order takes two ([`template_order`]).
/// Returns the serial each new patrol's order starts from (by the pool policeman taken) and the global after the
/// step. Emulator golden `run18_police_pos::police_renew_patrol_order_golden` (run 19: ids 22887, 22890, 22895 =
/// one route copy before each order, two dismissed patrols with a route between the 2nd and 3rd); run 49 b4: with
/// `serial=1` it also checks the global before (22886) and after the guard + patrol steps (22899).
/// Run 20: the guard step 0x575330 the same way, with `detective` telling which created officers became a record's
/// detective (0x748A60 copy + order; a squad member stays a policeman, no copy, decomp l.3290) and only dismissed
/// detectives (type 0x12) copied (0x519950, l.3057; a squad member sent back is not copied). Emulator golden
/// `run18_police_pos::police_renew_guard_order_golden`.
/// The orders a person copy makes (one serial each): the route `+0x54` (`Person_copy`) and every order of the
/// queue `+0x78`.
fn copied_orders(w: &World, o: ObjId) -> i16 {
    (match &w.obj(o).data {
        ObjData::T11(t) => usize::from(t.base.base.route.is_some()) + t.routes.len(),
        ObjData::T12(t) => usize::from(t.base.base.base.route.is_some()) + t.base.routes.len(),
        _ => 0,
    }) as i16
}

fn patrol_serials(
    w: &World,
    changes: &[Change<ObjId>],
    detective: impl Fn(ObjId) -> bool,
) -> (std::collections::HashMap<ObjId, i16>, i16) {
    // the orders a person copy makes: the route `+0x54` (`Person_copy`) and every order of the queue `+0x78`
    let copied = |o: ObjId| match &w.obj(o).data {
        ObjData::T11(t) => usize::from(t.base.base.route.is_some()) + t.routes.len(),
        ObjData::T12(t) => usize::from(t.base.base.base.route.is_some()) + t.base.routes.len(),
        _ => 0,
    } as i16;
    let mut s = w.order_serial;
    let mut at = std::collections::HashMap::new();
    for c in changes {
        match *c {
            Change::Dismissed(o) if matches!(w.obj(o).data, ObjData::T12(_)) => s = s.wrapping_add(copied(o)),
            Change::Dismissed(_) => {}
            Change::Created { officer, .. } if detective(officer) => {
                s = s.wrapping_add(copied(officer));
                at.insert(officer, s);
                s = s.wrapping_add(2);
            }
            Change::Created { .. } => {}
        }
    }
    (at, s)
}

/// Where `o` was taken from the pool in the step's changes (the building order): the new detectives are appended
/// to the police list in that order (run 20 emulator golden `police_renew_guard_order_golden`: three guard records
/// of lists 3 and 4, created in building order 81,73 / 87,103 / 93,87, not in record order). Officers not created
/// in the step sort last (stable sort; [`renew`] leaves them as they are).
fn created_rank(changes: &[Change<ObjId>], o: ObjId) -> usize {
    changes.iter().position(|c| matches!(c, Change::Created { officer, .. } if *officer == o)).unwrap_or(usize::MAX)
}

/// `Civilian_set_pos` 0x5D1E50 (vt `+4` of policemen and detectives, no RNG) on a World object: nothing in life
/// state 3; off the map only `+0x6C` = 0x36; else `+0x6C` = the street kind (street tile) or 0x29, and the
/// position (as [`crate::tick::people::civilian_set_pos`]).
fn civ_set_pos(w: &mut World, map: &Map, o: ObjId, to: crate::behaviour::Pos) -> bool {
    let t = map.tile(to.x.into(), to.y.into()).map(|t| if t.kind == 0 { t.street_kind } else { 0x29 });
    let Some(c) = crate::tick::people::civ_mut(&mut w.obj_mut(o).data) else { return false };
    if c.base.base.bits_24b == 3 {
        return false;
    }
    match t {
        Some(k) => {
            c.street_kind = k;
            let e = &mut c.base.base.base.pos;
            (e.x, e.y, e.f_4, e.f_5) = (to.x, to.y, to.sx as u8, to.sy as u8);
            true
        }
        None => {
            c.street_kind = 0x36;
            false
        }
    }
}

fn pos_of_obj(w: &World, o: ObjId) -> Option<crate::behaviour::Pos> {
    let e = &w.obj(o).data.civilian()?.base.base.base.pos;
    Some(crate::behaviour::Pos { x: e.x, y: e.y, sx: e.f_4 as i8, sy: e.f_5 as i8 })
}

/// The police weekly's patrol steps, in the original order: 0x575330 (guards) for every building, then 0x575F40
/// (patrols) for every building, then 0x577450 (area patrols; draws). `None` without a police object or without
/// the data-file tables (the start positions need the door bytes).
pub fn patrols_week(w: &mut World, fixes: AllocFixes) -> Option<PatrolsWeek> {
    patrols_week_with(w, fixes, |_| {})
}

/// [`patrols_week`] with `between` run after the business steps and before the area patrols (the original runs
/// `Police_assign_detectives` 0x576B30 and 0x576F50 there: [`assign_detectives`]). The pool is written back to
/// the World before `between` and read again after it.
pub fn patrols_week_with(w: &mut World, fixes: AllocFixes, between: impl FnOnce(&mut World)) -> Option<PatrolsWeek> {
    patrols_week_hooks(w, fixes, |_| {}, between)
}

/// [`patrols_week_with`] with `after_guards` run between the guard step 0x575330 and the patrol step 0x575F40
/// (the original's `Police_week` 0x56D5E0 calls `Police_allocate_stations` 0x574DF0 there: [`allocate_stations`],
/// decomp `FUN_0056d5e0.c` l.918-920). The pool is written back to the World before it and read again after it.
pub fn patrols_week_hooks(
    w: &mut World,
    fixes: AllocFixes,
    after_guards: impl FnOnce(&mut World),
    between: impl FnOnce(&mut World),
) -> Option<PatrolsWeek> {
    w.assets.as_ref()?;
    let mut after_guards = Some(after_guards);
    let police = w.lists.t21?;
    let mut rep = PatrolsWeek::default();
    let ObjData::T21(t21) = &w.obj(police).data else { return None };
    // The records with their officers.
    let mut lists: Vec<Vec<Record<ObjId>>> = t21
        .items
        .iter()
        .map(|l| {
            l.iter()
                .map(|it| Record { kind: it.f_00, x: it.pos.x, y: it.pos.y, wanted: it.f_04 as i32, timer: it.f_28 as i32, patrols: vec![] })
                .collect()
        })
        .collect();
    for l in &w.obj(police).links {
        if l.field == "items.+8" {
            if let (Some(o), Some(r)) = (l.target.obj(), lists.get_mut(l.at[0] as usize).and_then(|v| v.get_mut(l.at[1] as usize))) {
                r.patrols.push(o);
            }
        }
    }
    let saved_len: Vec<usize> = lists.iter().map(|l| l.len()).collect();
    let mut pool: Vec<ObjId> = w.obj(police).child_list("type11").to_vec();
    for mode in [Mode::Guard, Mode::Patrol] {
        if mode == Mode::Patrol {
            if let Some(f) = after_guards.take() {
                if let Some(cl) = w.obj_mut(police).children.iter_mut().find(|c| c.field == "type11") {
                    cl.ids = pool.clone();
                }
                f(w);
                pool = w.obj(police).child_list("type11").to_vec();
            }
        }
        let mut dry = false;
        let mut changes = Vec::new();
        // 0x575330 counts a guard record as its detective (`items.+8` first) plus his squad (`+0x98`, count
        // `+0xA4`): the squad members are part of the record while the step runs (run 17 emulator golden).
        let mut old_members: Vec<(ObjId, Vec<ObjId>)> = Vec::new();
        if mode == Mode::Guard {
            for r in lists.iter_mut().flatten().filter(|r| r.kind == 1) {
                if let Some(&d) = r.patrols.first() {
                    let m = w.obj(d).child_list("members").to_vec();
                    r.patrols.truncate(1);
                    r.patrols.extend(m.iter().copied());
                    old_members.push((d, m));
                }
            }
        }
        for b in buildings(w, mode) {
            rep.buildings += 1;
            business::week(mode, &b, &mut lists[b.list], &mut pool, &mut dry, &mut changes);
        }
        for c in &changes {
            match c {
                Change::Created { .. } => rep.business_created += 1,
                Change::Dismissed(_) => rep.business_dismissed += 1,
            }
        }
        // Guards go to the police list +0x118, building patrols to +0x138.
        if mode == Mode::Guard {
            // Only the record's first officer is (or becomes) a detective of `+0x118`; a pool policeman taken while
            // the record has one joins his squad (`+0x88` = the detective, 0x575330 decomp l.3229-3236) and stays a
            // policeman; a squad member sent back goes to the pool as he is (`+0x88` = 0). Positions (run 18): a new
            // detective at the record (x, y, 0x30, 0x30), a new member at his detective, sent back at the station.
            let map = w.place_map_shared();
            let at = |r: &Record<ObjId>| Some(crate::behaviour::Pos { x: r.x, y: r.y, sx: 0x30, sy: 0x30 });
            // a new detective: a pool policeman (type 0x11) first in his record (members are never first)
            let firsts: Vec<ObjId> = lists.iter().flatten().filter(|r| r.kind == 1).filter_map(|r| r.patrols.first().copied()).collect();
            let rt = retaken(&changes);
            let (serials, next) = patrol_serials(w, &changes, |o| {
                firsts.contains(&o) && (matches!(w.obj(o).data, ObjData::T11(_)) || rt.contains(&o))
            });
            let mut firsts: Vec<_> = lists
                .iter_mut()
                .flatten()
                .filter(|r| r.kind == 1)
                .filter_map(|r| {
                    let p = at(r);
                    r.patrols.first_mut().map(|o| (o, p))
                })
                .collect();
            // a member sent back: `+0x88` = 0 and vt +4 to the station `+0xEE8` (l.3297-3311, l.2932-3060), done by
            // `renew` in pool order: a dismissed record's members before its detective's copy (run 44 T: emulated
            // `Week_end` of save B, HQ tile list), record by record in the scan order (run 45 J; run 44 T moved
            // all members before all copies, which differs when a dismissed record comes before another record
            // that sends members back)
            let sent_back: Vec<ObjId> = old_members.iter().flat_map(|(_, m)| m.iter().copied()).filter(|m| pool.contains(m)).collect();
            firsts.sort_by_key(|(o, _)| created_rank(&changes, **o));
            renew(
                w,
                police,
                &mut pool,
                &[],
                firsts.into_iter(),
                "type12.0",
                Some(&map),
                Some(1),
                Some(&serials),
                &sent_back,
                &rt,
                Some(&changes),
            );
            w.order_serial = next;
            for (d, _) in &old_members {
                if let Some(c) = w.obj_mut(*d).children.iter_mut().find(|c| c.field == "members") {
                    c.ids.clear();
                }
            }
            for r in lists.iter_mut().flatten().filter(|r| r.kind == 1) {
                if r.patrols.len() < 2 {
                    continue;
                }
                let d = r.patrols[0];
                // run 50 b2: a dismissed guard detective taken again as a squad member was copied into a policeman
                // at his dismissal (0x519950) and stays one
                for m in r.patrols[1..].iter_mut().filter(|m| rt.contains(m)) {
                    if let ObjData::T12(t) = &w.obj(*m).data {
                        let p = t.base.clone();
                        *m = policeman_from(w, police, *m, p, Some(&map), crate::patrol::squad::station(w));
                    }
                }
                let members: Vec<ObjId> = r.patrols.drain(1..).collect();
                for &m in &members {
                    move_child(w, m, d, "members");
                    clear_link(w, m, "+0x88");
                    w.obj_mut(m).links.push(Link { field: "+0x88", at: [0; 3], target: Ref::To(d) });
                }
                // a member taken from the pool: vt +4 to the detective's position `+4` (0x575330 l.3291-3293, the
                // only vt +4 of a joining member). The members already in the squad are not moved here: they stood
                // at the order's place since the detectives' weekly (`Detective_set_pos`). Run 44 T: emulated
                // `Week_end` tile-list dumps (tests/r42e_week_tlists.rs): the old members keep their place in the
                // tile list (run 35 M3 had moved every member, which re-joined them at the head).
                let at = pos_of_obj(w, d);
                let old: Vec<ObjId> = old_members.iter().filter(|(o, _)| *o == d).flat_map(|(_, m)| m.iter().copied()).collect();
                for &m in members.iter().filter(|m| !old.contains(m)) {
                    if let Some(at) = at {
                        person_set_pos(w, &map, m, at);
                    }
                }
                *child_list_mut(w, d, "members") = members;
            }
            continue;
        }
        let map = w.place_map_shared();
        let (serials, next) = patrol_serials(w, &changes, |_| true);
        let rt = retaken(&changes);
        let mut officers: Vec<_> = lists
            .iter_mut()
            .flatten()
            .flat_map(|r| {
                let p = Some(crate::behaviour::Pos { x: r.x, y: r.y, sx: 0x30, sy: 0x30 });
                r.patrols.iter_mut().map(move |o| (o, p))
            })
            .collect();
        officers.sort_by_key(|(o, _)| created_rank(&changes, **o));
        renew(
            w,
            police,
            &mut pool,
            &[],
            officers.into_iter(),
            "type12.1",
            Some(&map),
            Some(0xE),
            Some(&serials),
            &[],
            &rt,
            Some(&changes),
        );
        w.order_serial = next;
    }
    rep.records_added = lists.iter().zip(&saved_len).map(|(l, &n)| (l.len() - n) as u32).sum();

    // The business records and their officer references are live state for the two police steps after this point,
    // not a deferred save-only write. In particular `between` callers can snapshot the World here and rerun just the
    // area allocation (new-city HQ block presence); that snapshot must keep the business lists intact.
    store_business_records(w, police, &lists);
    if let Some(cl) = w.obj_mut(police).children.iter_mut().find(|c| c.field == "type11") {
        cl.ids = pool.clone();
    }
    between(w);
    let pool: Vec<ObjId> = w.obj(police).child_list("type11").to_vec();
    // Area patrols.
    let c = &w.game.city;
    let (bw, bh) = (c.blocks_w as i32, c.blocks_h as i32);
    let blocks: Vec<BlockInfo> = c
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| BlockInfo { density: b.b_68, f_74: w.block_trouble(i).heat, gangs: std::array::from_fn(|g| u32::from(b.v_6a[g as usize]) != 0) })
        .collect();
    let patrol_list = w.obj(police).child_list("type12.1").len() as i32;
    let mayor = w.lists.t20.and_then(|m| w.obj(m).data.actor()).map(|a| {
        let (h, f) = (a.hostility.bytes(), a.fear.bytes());
        std::array::from_fn(|g| (h[g], f[g]))
    });
    let input = AllocInput {
        blocks_w: bw,
        blocks_h: bh,
        blocks,
        pool: pool.len() as i32,
        patrols: patrol_list,
        attitude: attitude(w, police),
        mayor,
        gangs: w.gang_bytes(),
        divisor: w.tables.constants.police_patrol_divisor,
    };
    // Run 35 K2: the allocation works on tokens (index into `objs`, the token's object now): one per object, and
    // one more per dismissal (the copy 0x519950 is appended to the pool, [`alloc::allocate_with`]), so a cell entry
    // that is still a pool policeman stays in the pool beside his copy, as in the original.
    let mut objs: Vec<ObjId> = Vec::new();
    let mut token_of: std::collections::HashMap<ObjId, usize> = std::collections::HashMap::new();
    let mut token = |o: ObjId, objs: &mut Vec<ObjId>| {
        *token_of.entry(o).or_insert_with(|| {
            objs.push(o);
            objs.len() - 1
        })
    };
    let mut cells: Vec<Vec<Vec<Officer<usize>>>> = vec![vec![Vec::new(); 8]; ((bw / 4).max(0) as usize).max(10)];
    for l in &w.obj(police).links {
        if l.field == "grid" {
            if let Some(o) = l.target.obj() {
                let (cx, cy) = (l.at[0] as usize / 8, l.at[0] as usize % 8);
                if cx < cells.len() {
                    cells[cx][cy].push(Officer { id: token(o, &mut objs), attitude: attitude(w, o) });
                }
            }
        }
    }
    let pool: Vec<Officer<usize>> = pool.iter().map(|&o| Officer { id: token(o, &mut objs), attitude: attitude(w, o) }).collect();
    let mut state = Patrols { pool, cells };
    // a dismissal's copy token -> the dismissed token
    let mut src: Vec<Option<usize>> = vec![None; objs.len()];
    // each token's position and whether it is in life state 3, for the draws of the copies inside the allocation
    let at: std::cell::RefCell<Vec<(crate::behaviour::Pos, bool)>> = std::cell::RefCell::new(
        objs.iter()
            .map(|&o| (pos_of_obj(w, o).unwrap_or(crate::behaviour::Pos { x: -1, y: -1, sx: 0x30, sy: 0x30 }), w.obj(o).data.actor().is_some_and(|a| a.bits_24b == 3)))
            .collect(),
    );
    let map = w.place_map_shared();
    // The patrol order's grid has the map's block size (`BitGrid_alloc` 0x4124E0 with the same sizes the cells
    // are cut from), the cell's 4 x 4 blocks set (0x411E80).
    let (gw, gh) = (bw.max(0) as u32, bh.max(0) as u32);
    let cell_grid = |cx: usize, cy: usize| {
        let mut g = crate::plans::galloc(gw as i32, gh as i32);
        for x in cx as i32 * 4..(cx as i32 * 4 + 4).min(gw as i32) {
            for y in cy as i32 * 4..(cy as i32 * 4 + 4).min(gh as i32) {
                crate::plans::gset(&mut g, x, y);
            }
        }
        g
    };
    let mut rng = w.rng;
    let mut not_placed = 0;
    let mut starts: Vec<Option<crate::behaviour::Pos>> = Vec::new();
    crate::draw_probe::mark(0x577450, 0, rng.seed);
    let res = alloc::allocate_with(&input, &mut state, &mut rng, fixes, |rng, t, cx, cy| {
        // run 35 K2: the copy 0x748A60 draws first (`Entity_copy`'s vt `+4` with the source's position)
        let (from, dead) = at.borrow()[t];
        let _ = copy_draws(&map, rng, from);
        // seed probe at each `Patrol_start_pos` call (run 35 K)
        crate::draw_probe::mark(0x74A770, 0, rng.seed);
        let g = cell_grid(cx, cy);
        let p = start_pos(&map, rng, &g, 100_000);
        if p.is_none() {
            not_placed += 1;
        }
        // the start position's vt `+4`: a detective in life state 3 does not move
        if let (Some(p), false) = (p, dead) {
            at.borrow_mut()[t].0 = p;
        }
        starts.push(p);
    }, |t| {
        let s = at.borrow()[t];
        at.borrow_mut().push(s);
        src.push(Some(t));
        src.len() - 1
    });
    w.rng = rng;
    objs.resize(src.len(), police);
    // Run 35 K: the objects one by one in the allocation's order (decomp/FUN_00577450.c l.523-616 and 703-735), so a
    // patrol set up and dismissed again in a later pass is copied twice, as in the original:
    // - dismissed: `Person11_ctor` + `Policeman_from_detective` 0x519950 (a copy, not placed: he stays where the
    //   detective stood; `+0x71` / `+0x72` = the constructor's 0), appended to the pool (0x45CC70), the detective
    //   out of list `+0x138` and taken out (vt `+8`);
    // - set up: `Investigator12_ctor` + 0x748A60 (the copy), his route `+0x54` deleted and queue `+0x78` cleared
    //   (0x569230), the policeman taken out (vt `+8`), appended to list `+0x138`; a template `ReportObject_ctor`
    //   0x566900(0, 1) of type 0xE with the cell's grid given by 0x745860 (case 0xE: `Order_copy`, queued), then
    //   `Patrol_start_pos` 0x74A770: the start position's vt `+4` (`Civilian_set_pos`).
    // Order serials (global 0x79D59C): one per order a copy makes (the route and each queued order), two per
    // patrol order ([`template_order`]). Emulator serial trace of `Week_end` on the second played week of save B.
    let set_map = w.place_map_shared();
    let mut starts = starts.into_iter();
    for ev in &res.events {
        match *ev {
            alloc::AllocEvent::Dismissed(t) => {
                let o = objs[src[t].expect("a dismissal's copy")];
                objs[t] = policeman_from_detective(w, police, o);
            }
            alloc::AllocEvent::Created(t, cx, cy) => {
                let at = starts.next().flatten();
                objs[t] = area_patrol_set_up(w, police, objs[t], cell_grid(cx, cy), at, &set_map);
            }
        }
    }
    let mut new_pool: Vec<ObjId> = state.pool.iter().map(|o| objs[o.id]).collect();
    let mut cell_objs: Vec<Vec<Vec<Officer<ObjId>>>> = state
        .cells
        .iter()
        .map(|col| col.iter().map(|l| l.iter().map(|o| Officer { id: objs[o.id], attitude: o.attitude }).collect()).collect())
        .collect();
    // A cell entry can still be a pool policeman (the grid rule followed a dissolved patrol's id to him; since the
    // guard step counts squads, run 17 commit 5155052, such a policeman is no longer taken by a guard record first):
    // he is made a detective as before run 35, the copy retires him (save B week soak). Decided (run 49 b): the
    // original's vt +8 `Policeman_retire` 0x51B5F0 (`+0x88` = 0, Civilian vt +8 0x5DC040, `OrderList_clear` 0x569230)
    // touches no police list, so the pool keeps a stale entry until `police_members_fix` (0x5788D6) drops the
    // not-alive policeman. Run 50 b: kept as `World::police_pool_stale` (the World's pool is an owning child list),
    // read through [`pool_with_stale`] by [`force_people`] (hostility of a hit on the police, the FBI purge count,
    // the organiser) and the fix.

    renew(w, police, &mut [], &[], cell_objs.iter_mut().flatten().flatten().map(|o| (&mut o.id, None)), "type12.1", None, None, None, &[], &[], None);
    w.police_pool_stale = new_pool.iter().enumerate().filter(|(_, p)| w.lists.objects.contains(p)).map(|(i, &p)| (i, p)).collect();
    new_pool.retain(|p| !w.lists.objects.contains(p));
    rep.area_created = res.created.len() as u32;
    rep.area_dismissed = res.dismissed.len() as u32;
    rep.not_placed = not_placed;

    // Write back the final business state and the area-allocation counters.
    store_business_records(w, police, &lists);
    if let ObjData::T21(t) = &mut w.obj_mut(police).data {
        // `+0xED8 + 4·g`: the four per-gang shares from this allocation.
        write_area_counters(t, &res.per_gang);
    }
    let p = w.obj_mut(police);
    p.links.retain(|l| l.field != "grid");
    for (cx, col) in cell_objs.iter().enumerate() {
        for (cy, list) in col.iter().enumerate() {
            for (j, o) in list.iter().enumerate() {
                p.links.push(Link { field: "grid", at: [(cx * 8 + cy) as u32, j as u32, 0], target: Ref::To(o.id) });
            }
        }
    }
    if let Some(cl) = p.children.iter_mut().find(|c| c.field == "type11") {
        cl.ids = new_pool;
    }
    Some(rep)
}

// ---------------------------------------------------------------------------------------------------------------
// The rest of the police weekly 0x56D5E0 (helper "justice"): the detectives' weekly virtual (type 0x12 vtable
// +0x50 = `Detective_week` 0x7425E0) and the pool's (type 0x11 +0x50 = 0x516230), `Police_assign_detectives`
// 0x576B30. docs/systems/crime_events.md, police_fbi.md.
// ---------------------------------------------------------------------------------------------------------------

use crate::crime_events::{self as ce, DetectiveFixes, Investigation};
use crate::map::Map;
use crate::patrol::DETECTIVE_LISTS;
use crate::rng::GameRng;
use crate::world::Class;
use formats::save::objects::person::{Civilian, Type11, Type12, Type13, Type14};

/// The crime-event rank of `Police_assign_detectives`' sort (byte table 0x79D558, indexed by crime type; the bytes
/// after the 32 entries are 0 in the exe). The police event lists of every saved game are in this order.
pub const EVENT_RANK: [u8; 32] = [30, 10, 30, 0, 30, 7, 30, 8, 30, 30, 30, 30, 12, 30, 11, 30, 30, 10, 9, 11, 6, 5, 30, 1, 7, 3, 2, 8, 4, 30, 30, 12];

pub fn event_rank(kind: u8) -> u8 {
    EVENT_RANK.get(usize::from(kind)).copied().unwrap_or(0)
}

/// The sort comparator 0x57A1E0 (`cmp(pivot, node)`): 1 when the node's rank is smaller, −1 when larger, else 0;
/// with `List_sort`'s "> 0 first" the list ends up in ascending rank order.
pub fn rank_compare(pivot: u8, node: u8) -> i32 {
    let (p, n) = (event_rank(pivot), event_rank(node));
    if n > p {
        -1
    } else if n < p {
        1
    } else {
        0
    }
}

/// `Actor_attitude` 0x5A4400 (byte `+0x18 + r` hostility, `+0x1C + r` fear): `(h − f + 256) >> 1` for r < 4,
/// else 128.
/// Run 82 z: any width (gangs 4..7 read their bytes: 0 in a game of up to four gangs, so 128 as the original's r > 3).
pub fn actor_attitude<const N: usize>(h: [u8; N], f: [u8; N], r: u8) -> i32 {
    if usize::from(r) < N.min(crate::gang_slots::MAX_GANGS) {
        (i32::from(h[usize::from(r)]) - i32::from(f[usize::from(r)]) + 0x100) >> 1
    } else {
        0x100 >> 1
    }
}

/// [`actor_attitude`] of person `p` (0x5A4400) towards gang `r`: the original's four bytes (a gang 4.. reads the
/// neutral 0x80) in a game of up to four gangs; Fan, more than four gangs (run 82 am): gangs 4..7 read their own
/// bytes. No actor: the zeros' 0x80.
pub fn actor_attitude_in(w: &World, p: ObjId, r: u8) -> i32 {
    let Some(a) = w.obj(p).data.actor() else { return actor_attitude([0; 4], [0; 4], r) };
    if w.gang_bytes() > crate::gang_slots::ORIGINAL_GANGS && usize::from(r) < w.gang_bytes() {
        actor_attitude(a.hostility.bytes(), a.fear.bytes(), r)
    } else {
        actor_attitude(a.hostility.orig4(), a.fear.orig4(), r)
    }
}

/// The policeman preference 0x578500 of `Police_assign_detectives`: `|A − attitude(p, room)| + |A − skill(p)|`,
/// A = the police's attitude toward the event's room (gang). The pool walk keeps the first policeman with the
/// smallest score.
pub fn policeman_score(police_att: i32, att: i32, skill: u8) -> i32 {
    (police_att - att).abs() + (police_att - i32::from(skill)).abs()
}

/// What [`detectives_week`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetectivesWeek {
    pub detectives: u32,
    /// Squads kept this week (route kinds 1, 0x0E in list `+0x138`, 0x21 still investigating).
    pub kept: u32,
    /// Detectives turned back into pool policemen (with their squads).
    pub dissolved: u32,
    /// Patrol placements (route kind 0x0E) / of those not found.
    pub placed: u32,
    pub not_placed: u32,
    pub solved: u32,
    pub dropped: u32,
    /// People handed into the police custody `+0xB8` from the detectives' prisoners `+0xBC` ([`detective_hand_over`]).
    pub into_custody: u32,
    /// Policeman weeklies (0x516230: the civilian weekly; draws).
    pub weeklies: u32,
    /// Dead pool policemen removed.
    pub pool_dead: u32,
    /// List walks cut short after a dissolved detective (BUGS.md GP7: the rest of that list gets no weekly).
    pub walks_cut: u32,
}

fn civ_of(d: &mut ObjData) -> Option<&mut Civilian> {
    match d {
        ObjData::T11(p) => Some(&mut p.base),
        ObjData::T12(p) => Some(&mut p.base.base),
        ObjData::T13(p) => Some(&mut p.base),
        ObjData::T14(p) => Some(&mut p.base.base),
        _ => None,
    }
}

/// The policeman weekly 0x516230 (`+0x94` = 0, not saved; then `Civilian_week` 0x5D1EC0 with the class's squeal
/// virtual `+0x78`, as a byte, 0 for g ≥ 4: detective (type 0x12, vtable 0x782360) 0x74A900 =
/// `hostility − fear − 6`; policeman (type 0x11, vtable 0x77F530) 0x51B110 = `hostility − fear +
/// POLICE_SQUEAL_BASE` (Constants.txt line 83, 0x9027A8)).
fn policeman_weekly(w: &mut World, o: ObjId, map: &Map, rep: &mut DetectivesWeek) {
    let mut rng = w.rng;
    let base = if matches!(w.obj(o).data, ObjData::T11(_)) { w.tables.constants.police_squeal_base } else { -6 };
    let actions = w.tables.actions.clone();
    let life = w.obj(o).data.actor().map_or(0, |a| a.bits_24b);
    if let Some(c) = civ_of(&mut w.obj_mut(o).data) {
        crate::objects_week::civilian_week_with(c, map, &mut rng, |_, h, f| i32::from(h) - i32::from(f) + base);
        // 0x5D1EC0 cleared the current route's goal list (`objects_week::civilian_week_with`; run 35 K, emulator dump
        // of the pool after `Week_end` of the second played week of save B: 0 goals)
        // the end of 0x5D1EC0: +0x11 = 2, anim = Sprite_anim_index(+0x58, 2)
        crate::objects_week::week_anim(c, &actions);
        rep.weeklies += 1;
    }
    w.obj_mut(o).links.retain(|l| l.field != "route.step");
    crate::objects_week::actor_week_links(w, o);
    w.rng = rng;
    crate::objects_week::week_relink(w, o, life);
}

fn child_list_mut<'a>(w: &'a mut World, o: ObjId, field: &'static str) -> &'a mut Vec<ObjId> {
    let ob = w.obj_mut(o);
    if let Some(i) = ob.children.iter().position(|c| c.field == field) {
        return &mut ob.children[i].ids;
    }
    ob.children.push(crate::world::ChildList { field, ids: Vec::new() });
    &mut ob.children.last_mut().unwrap().ids
}

/// Moves `o` to the end of `owner`'s child list `field` (out of its old owner's list).
fn move_child(w: &mut World, o: ObjId, owner: ObjId, field: &'static str) {
    if let Some((old, f)) = w.obj(o).owner {
        if let Some(c) = w.obj_mut(old).children.iter_mut().find(|c| c.field == f) {
            c.ids.retain(|&x| x != o);
        }
    }
    let l = child_list_mut(w, owner, field);
    if !l.contains(&o) {
        l.push(o);
    }
    w.obj_mut(o).owner = Some((owner, field));
}

fn clear_link(w: &mut World, o: ObjId, field: &str) {
    w.obj_mut(o).links.retain(|l| l.field != field);
}

fn link_of(w: &World, o: ObjId, field: &str) -> Option<ObjId> {
    w.obj(o).link(field).and_then(|r| r.obj())
}

/// A pool policeman again: `Detective_week` 0x7425E0 makes a new policeman (`Person11_ctor`, copied from him by
/// 0x519950), appends it to the pool `+0x1B8` (0x45CC70) with `+0x88` = 0 and then takes the detective out with
/// his vtable `+8` (decomp/FUN_007425e0.c l.143-152, 905-908, 962-966): here a new type 0x11 object at the end of
/// the pool and the detective [`crate::actions::retire`]d (life state 3, game list `+0x24`, not freed). The tile
/// records (`items.+8`) that still name him are dropped by the next [`drop_dead_tile_entries`] (run 15 soak: when
/// the object kept its id and became the pool policeman in place, a building record and the pool named the same
/// policeman, and the patrol step retired him while the pool kept him). The new policeman keeps the game id, as in
/// [`renew`] (run 49 b: 0x519950 â†’ `Civilian_copy_5dc440` â†’ `Person_copy` 0x4A4610 â†’ `Actor_copy` 0x5A18C0 copies
/// `+0x40`; the type-0x11 ctor does not call `Actor_init` 0x5A2CD0). 0x519950 copies the route `+0x54`, the queue `+0x78` and `+0x88` / `+0x8C`

/// (`+0xBC` / `+0xC0` are beyond type 0x11; `+0x88` is then zeroed here).
/// The copy keeps the life state (`Actor_copy` 0x5A18C0 copies `+0x24 & 0x38000000`): a policeman made from a dead
/// officer is dead in the pool until the pool's weekly drops him.
/// His squad members follow him into the pool (their weekly is run by the caller).
fn dissolve(w: &mut World, police: ObjId, d: ObjId) {
    // His event (if it still names him) loses its investigator: the original leaves a pointer to the freed object,
    // which the next clean-up 0x724770 clears.
    if let Some(e) = link_of(w, d, "+0xC0") {
        if link_of(w, e, "+0x2C") == Some(d) {
            clear_link(w, e, "+0x2C");
        }
    }
    clear_link(w, d, "+0xC0");
    clear_link(w, d, "+0xBC");
    clear_link(w, d, "+0x88");
    w.obj_mut(d).children.retain(|c| c.field != "members" && c.field != "vehicle");
    let ObjData::T12(t) = &w.obj(d).data else {
        move_child(w, d, police, "type11");
        return;
    };
    // 0x519950 (`Person_copy` 0x4A4610: route +0x54 deep-copied by 0x568CF0; queue +0x78 by 0x569660; +0x88 /
    // +0x8C; run 17) keeps the route and the queue; 0x7425E0 then sets `+0x88` = 0 (cleared above).
    let mut p: Type11 = t.base.clone();
    policeman_copy(w, &mut p);
    // run 35 K: `Detective_week` 0x7425E0 makes the last queued order current and clears the queue `+0x78`
    // (0x569230) at its start and deletes the route `+0x54` before each copy (decomp l.115-146, 240-246, 905-915),
    // so the copy holds no order and takes no order serial (emulator serial trace of `Week_end` on the second played
    // week of save B: 0 serials in the detectives' weeklies, where copying the port's routes took 8);
    p.base.base.route = None;
    p.routes.clear();
    let links: Vec<Link> =
        w.obj(d).links.iter().filter(|l| !l.field.starts_with("route.") && !l.field.starts_with("routes_78.")).cloned().collect();
    crate::actions::retire(w, d);
    let n = w.add_object(Class::T11, ObjData::T11(Box::new(p)), Some((police, "type11")));
    w.obj_mut(n).links = links;
    drop_message_stack(w, n);
}

/// The parts of `Detective_from_policeman` 0x748A60 that a plain clone of the policeman does not give: the copy
/// 0x519900 takes `+0x70`, `+0x73`, the queue, `+0x88` / `+0x8C` but not `+0x71` / `+0x72` (shooting / dodge) nor
/// the `+0x90` bits (`Person11_ctor` 0x5160D0 zeroes them, the low byte); then type 0x12 and slot `+0x9C`
/// (`Detective_refresh_attitudes` 0x74A8D0: attitude[g] = `Detective_squeal` 0x74A900 = hostility - fear - 6, a
/// byte, wrapping). Run 35 L: every detective of the shipped saves has `+0x71` / `+0x72` = 0; the port kept the
/// policeman's values and type 0x11.
pub(crate) fn detective_copy(b: &mut Type11) {
    (b.f_71, b.f_72, b.bits_90) = (0, 0, 0);
    crate::tick::people::actor_copy_bits_24(&mut b.base.base.base.bits_24.0);
    copied_flags64(&mut b.base);
    b.base.base.base.base.kind = 0x12;
    officer_attitudes(&mut b.base, -6);
}

/// The draws of a policeman's copy into a new detective (0x748A60 -> 0x519900 -> `Person_copy` -> `Actor_copy`
/// 0x5A18C0 -> `Entity_copy` 0x7128B0): `Entity_copy` calls the new object's vt `+4` with the source's position
/// before it copies the position itself, and a new detective's `+4` is `Detective_set_pos` 0x74A5B0: on a
/// building tile (`Pos_is_building` 0x6064C0: kind 1..=11) no draw; else `n = rand() & 3`, `Spot_reset` 0x60BE90
/// and one `Spot_next` 0x60BAB0 (he has no squad yet). The spot's position is overwritten by the copy, so only
/// the draws stay (decided, run 49 b5: the street kind `+0x6C` the spot's `Civilian_set_pos` writes is overwritten
/// too: the civilian part's copy `0x5DC3C0`, called by 0x519900 after `Entity_copy`, copies `+0x6C` from the source). Run 35 K2, emulator draw trace of `Week_end` on the third played week of save B:
/// policeman 0x1D24 (a dismissed area patrol standing on a street) made a patrol again took five
/// draws in 0x748A60 (0x74A5D6, 0x60BE9F, 0x60BEE6, 0x60BCE9, 0x60BD0B); pool policemen at the HQ none.
fn copy_set_pos_draws(w: &mut World, at: crate::behaviour::Pos) -> Option<crate::behaviour::Pos> {
    let map = w.place_map_shared();
    let mut rng = w.rng;
    let spot = copy_draws(&map, &mut rng, at);
    w.rng = rng;
    spot
}

/// One area patrol set up by 0x577450 on the World (run 35 K, shared with `new_city::patrols` since run 35 K3):
/// `Investigator12_ctor` + 0x748A60 (the copy's draws were taken in the allocation, [`area_copy_draws`]; one order
/// serial per order copied), appended to list `+0x138`, the policeman taken out; a template order of type 0xE with
/// the cell's `grid` given and queued (two serials, [`template_order`]); `Patrol_start_pos`'s vt `+4` to `at`.
pub(crate) fn area_patrol_set_up(
    w: &mut World,
    police: ObjId,
    o: ObjId,
    grid: formats::save::objects::BitGrid,
    at: Option<crate::behaviour::Pos>,
    map: &Map,
) -> ObjId {
    w.order_serial = w.order_serial.wrapping_add(copied_orders(w, o));
    let n = detective_from_policeman_draws(w, police, o, "type12.1", false, |_| {});
    let mut head = template_order(&mut w.order_serial);
    head.f_10 = 0xE;
    head.grid_28 = grid;
    if let ObjData::T12(t) = &mut w.obj_mut(n).data {
        t.base.routes.push(formats::save::objects::person::Route { head, steps: Vec::new() });
    }
    if let Some(at) = at {
        person_set_pos(w, map, n, at);
    }
    n
}

/// One area patrol dismissed by 0x577450 (`Person11_ctor` + 0x519950 appended to the pool, [`policeman_from_detective`]).
pub(crate) fn area_patrol_dismiss(w: &mut World, police: ObjId, d: ObjId) -> ObjId {
    policeman_from_detective(w, police, d)
}

/// The draws of 0x748A60 for a source standing at `at` ([`copy_draws`]), for the area patrol allocation's callback.
pub(crate) fn area_copy_draws(map: &Map, rng: &mut GameRng, at: crate::behaviour::Pos) -> Option<crate::behaviour::Pos> {
    copy_draws(map, rng, at)
}

/// An object's position (the civilian part), for the area patrol allocation.
pub(crate) fn area_pos_of(w: &World, o: ObjId) -> Option<crate::behaviour::Pos> {
    pos_of_obj(w, o)
}

/// [`copy_set_pos_draws`] on a map and a generator. Returns the spot the new detective's `Detective_set_pos` put
/// him on (the tile list he joins; the position is then overwritten by the copy), `None` on a building tile.
fn copy_draws(map: &Map, rng: &mut GameRng, at: crate::behaviour::Pos) -> Option<crate::behaviour::Pos> {
    if map.tile(i32::from(at.x), i32::from(at.y)).is_some_and(|t| (1..=11).contains(&t.kind)) {
        return None;
    }
    let n = (rng.next() & 3) as i32;
    let mut spot = crate::tick::arrest_marker::Spot::default();
    spot.reset(at, n, rng);
    Some(crate::spot::next_spot(&mut spot, map, rng))
}

/// `Policeman_from_detective` 0x519950 on top of a clone of the detective's type-0x11 part: `+0x71` / `+0x72` and
/// the `+0x90` bits are the ctor's 0 (not copied), type 0x11, slot `+0x9C` (0x51B0E0: attitude[g] =
/// `Policeman_squeal` 0x51B110 = hostility - fear + Constants `police_squeal_base`, a byte). Run 35 L.
fn policeman_copy(w: &World, p: &mut Type11) {
    (p.f_71, p.f_72, p.bits_90) = (0, 0, 0);
    crate::tick::people::actor_copy_bits_24(&mut p.base.base.base.bits_24.0);
    copied_flags64(&mut p.base);
    p.base.base.base.base.kind = 0x11;
    officer_attitudes(&mut p.base, w.tables.constants.police_squeal_base);
}

/// The civilian flag word `+0x64` of a copy made by 0x5DC3C0 / 0x5DC440 (the civilian part of 0x519900 /
/// 0x519950): only bit 0 and bits 13-16 come from the source; the rest is the constructor's (`Civilian_ctor`
/// 0x5D1D20: bits 3, 4 and 19 set, the saved bits 0-21 otherwise 0). Run 35 M4: field compare of the emulated
/// `Week_end` of save B, area patrol 0x1AB3 dismissed and set up again lost his `+0x64` bit 1 (decompiled).
fn copied_flags64(c: &mut Civilian) {
    let v = crate::tick::people::flags64_from_saved(&c.bits_64);
    c.bits_64 = crate::tick::people::flags64_to_saved(0x80018 | (v & 0x1E001));
}

/// Attitude byte `+0x20 + g` = hostility `+0x18 + g` - fear `+0x1C + g` + `add` for the four gangs (the officers'
/// slot `+0x9C`; the byte is passed on zero-extended, so `Actor_set_attitude` 0x5A43B0's clamp never applies).
fn officer_attitudes(c: &mut Civilian, add: i32) {
    let a = &mut c.base.base;
    let (h, f) = (a.hostility, a.fear);
    for g in 0..crate::gang_slots::GangBytes::used(&[h, f]) {
        a.attitude[g] = (i32::from(h[g]) - i32::from(f[g]) + add) as u8;
    }
}

/// A pool policeman made a detective as the original does it (0x576B30 / 0x576F50 / 0x574DF0): a new type 0x12
/// (`Investigator12_ctor`, copied by `Detective_from_policeman` 0x748A60: `+0x88` = 0) is appended to the police's
/// list `field` (`PtrList_add_unique` / 0x435B60), the policeman leaves the pool (0x57E1C0) and is taken out with
/// his vtable `+8` 0x51B5F0 ([`crate::actions::retire`]: life state 3, game list `+0x24`, not freed). `edit`
/// changes the copied data (route, room bit). Links are copied except `+0x88` (as [`renew`]); the new object
/// keeps the game id (`Actor_copy` 0x5A18C0 copies `+0x40`). Before run 16 the policeman object itself was turned
/// into the detective in place. The new detective is listed on the tile of his set-pos spot (run 41 a, see the
/// body). Decided (run 50 b): no actor-list entries to make: `Actor_ctor` 0x5A1580 registers the object in no list
/// (its only call is `TileSub_ctor`), the copy path does not call `Actor_init`, and the game's actor list `+0x27C`
/// holds only type-0x0F actors (`World::to_refs` asserts it), so neither the policeman nor the detective is in it.
fn detective_from_policeman(w: &mut World, police: ObjId, p: ObjId, field: &'static str, edit: impl FnOnce(&mut Type11)) -> ObjId {
    detective_from_policeman_draws(w, police, p, field, true, edit)
}

/// [`detective_from_policeman`]; `draws` = false when the caller took the copy's draws ([`copy_draws`]) already
/// (the area patrols: the allocation runs before the objects are made).
fn detective_from_policeman_draws(
    w: &mut World,
    police: ObjId,
    p: ObjId,
    field: &'static str,
    draws: bool,
    edit: impl FnOnce(&mut Type11),
) -> ObjId {
    // run 35 K2: 0x748A60 copies the type-0x11 part of any pool object (0x519900 reads only that part), so a type-0x12
    // object in the pool would be copied too, not moved. Run 35 K4: no detective object ever enters the pool (every
    // pool entry is a `Person11`, also those with type byte 0x12; emulator, tests/run35_chain.rs
    // `pool_entries_are_policemen_sds02`), so the `T12` arm is a guard only
    let mut b: Type11 = match &w.obj(p).data {
        ObjData::T11(t) => (**t).clone(),
        ObjData::T12(t) => t.base.clone(),
        _ => {
            clear_link(w, p, "+0x88");
            move_child(w, p, police, field);
            return p;
        }
    };
    detective_copy(&mut b);
    let at = pos6(&b.base.base.base.base.pos);
    let spot = if draws { copy_set_pos_draws(w, at) } else { None };
    // 0x576B30 / 0x576F50 / 0x574DF0 right after the copy: the copied route `+0x54` is deleted (its vtable 0,
    // `+0x54` = 0) and the queue `+0x78` cleared (`OrderList_clear` 0x569230 on `+0x78`; run 17, disassembly
    // 0x576C60..0x576C80), so their links go too.
    b.routes.clear();
    b.base.base.route = None;
    edit(&mut b);
    let det = Type12 { base: b, members: Vec::new(), vehicle: None };
    let links: Vec<Link> = w
        .obj(p)
        .links
        .iter()
        .filter(|l| l.field != "+0x88" && !l.field.starts_with("route.") && !l.field.starts_with("routes_78."))
        .cloned()
        .collect();
    retire_policeman(w, p);
    let n = w.add_object(Class::T12, ObjData::T12(Box::new(det)), Some((police, field)));
    w.obj_mut(n).children.push(crate::world::ChildList { field: "members", ids: Vec::new() });
    w.obj_mut(n).links = links;
    drop_message_stack(w, n);
    // Run 41 a: as in `officer_die::promote` (run 40 a), the new detective's `Detective_set_pos` 0x74A5B0 (vt `+4`
    // in `Entity_copy` 0x7128B0, before the position is copied) lists him on the street spot's tile; the copied
    // position is no move, so that entry stays (code-read 0x74A5B0 / 0x7128B0: the same 0x748A60 path; the tick
    // case is emulator-verified). On a building tile `Civilian_set_pos` gets the source's own position
    // (he joins that tile's list, below).
    // Run 42 E (emulated `Week_end` of a shipped save, tile-list dump): on a building tile (the pool policemen stand
    // in the HQ) `Civilian_set_pos` puts him on the source's own tile, at the head of its list (17 new detectives
    // at the head of the HQ tile's list after the police weekly).
    if let Some(s) = spot {
        w.tile_people.join_off_pos(n, (s.x, s.y), (at.x, at.y));
    } else if crate::tick::building_attack::save_tile(w, at.x, at.y)
        .is_some_and(|(bi, k)| (1..=11).contains(&w.game.city.blocks[bi].tiles[k].base.b_7))
        && w.obj(n).data.life_state() != Some(3)
    {
        w.tile_people.join_off_pos(n, (at.x, at.y), (at.x, at.y));
    }
    n
}

/// A pool policeman (type 0x11) taken out by his vtable `+8` 0x51B5F0: `+0x88` = 0, his orders freed (the current route
/// `+0x54` and the queue `+0x78`), then the civilian part 0x5DC040 ([`crate::actions::retire`]). The retired object stays
/// in game list `+0x24` until the next week and is saved there (chunk 15): run 35 M3, the emulated `Week_end` of the
/// shipped saves leaves no orders on the retired policemen (tests/run35_week_fields.rs).
pub(crate) fn retire_policeman(w: &mut World, p: ObjId) {
    if let ObjData::T11(t) = &mut w.obj_mut(p).data {
        t.routes.clear();
        t.base.base.route = None;
    }
    let links = &mut w.obj_mut(p).links;
    retire_policeman_links(links);
    crate::actions::retire(w, p);
}

/// Empties an officer's message stack (`+0xC4` / `+0xC0`), the World's `patrol.msgq` links: the weekly routines
/// of both leaders do, so nothing queued in one week is delivered in the next.
///
/// A new officer object made by one of the weekly copies (policeman <-> detective, agent <-> leader) starts with an
/// empty message stack (`+0xC4` / `+0xC0`): only `Detective_die` / `Leader_die` copy the dead boss's stack over
/// ([`crate::tick::officer_die`]), the copy constructors do not. Without this a message queued late in a week was
/// delivered to the copy in the next one.
fn drop_message_stack(w: &mut World, n: ObjId) {
    w.obj_mut(n).links.retain(|l| l.field != "patrol.msgq");
}

/// The links a pool policeman's copy keeps as a new patrol detective: not `+0x88`, and nothing of the orders deleted
/// with the copy (`+0x54` the current route, `+0x78` the queue). A target link left over from the old queue names the
/// same index as the patrol's new order, and the save's dead-reference pass would delete that order.
fn new_patrol_links(old: &[Link]) -> Vec<Link> {
    old.iter()
        .filter(|l| l.field != "+0x88" && !l.field.starts_with("route.") && !l.field.starts_with("routes_78."))
        .cloned()
        .collect()
}

/// The link part of `Person11`'s vt `+8` 0x51B5F0 (as [`retire_policeman`]): `+0x88` = 0 -- the boss link of a
/// policeman leaving the force -- and the orders freed (`+0x54` the current route, `+0x78` the queue: their links
/// `route.*` / `routes_78.*`). `+0x8C` and the rest stay. Pure, so a fabricated link list tests it
/// (`policeman_retire_clears_the_boss_link`); it was missing the `+0x88` clear, and a squad member promoted in
/// `Detective_die` therefore kept the link to his dying detective in the retired copy (the ticked loop, week 2
/// tick 2976: `refs.objects[].f_88` named the dead boss on the port, none on the original).
fn retire_policeman_links(links: &mut Vec<Link>) {
    links.retain(|l| l.field != "+0x88" && !l.field.starts_with("route.") && !l.field.starts_with("routes_78."));
}

/// `Person11_ctor` 0x5160D0 + `Policeman_from_detective` 0x519950 on a detective (or a policeman) `d`: a new
/// policeman appended to the pool (0x45CC70), `d` taken out (vt `+8`, [`crate::actions::retire`]). The copy takes
/// the civilian part (`Person_copy`: the route `+0x54` deep-copied), `+0x70`, `+0x73`, the queue `+0x78`
/// (`OrderQueue_copy` 0x569660), `+0x88`, `+0x8C`; `+0x71`, `+0x72` and the bits `+0x90` keep the constructor's 0
/// (decomp 0x519950; emulator run 35 F: policeman 0x1D26 after `Week_end` of the second played week of
/// save B). One order serial per order copied ([`copied_orders`]). Links are copied but `+0xBC` / `+0xC0`.
fn policeman_from_detective(w: &mut World, police: ObjId, d: ObjId) -> ObjId {
    let mut p: Type11 = match &w.obj(d).data {
        ObjData::T12(t) => t.base.clone(),
        ObjData::T11(t) => (**t).clone(),
        _ => return d,
    };
    w.order_serial = w.order_serial.wrapping_add(copied_orders(w, d));
    policeman_copy(w, &mut p);
    let links: Vec<Link> = w.obj(d).links.iter().filter(|l| l.field != "+0xBC" && l.field != "+0xC0").cloned().collect();
    crate::actions::retire(w, d);
    let n = w.add_object(Class::T11, ObjData::T11(Box::new(p)), Some((police, "type11")));
    w.obj_mut(n).links = links;
    drop_message_stack(w, n);
    list_copy_at_pos(w, n);
    n
}

/// `Entity_copy` 0x7128B0 calls the new policeman's vt `+4` (`Civilian_set_pos` 0x5D1E50 -> `Entity_set_pos`) with
/// the source's position before it copies the position: unless in life state 3 or off the map he joins the head of
/// that tile's list. Run 42 E: emulated `Week_end` of a shipped save, tile-list dump: six area patrols set up and
/// dismissed again in the allocation (0x577450) are listed as policemen on their street tiles.
fn list_copy_at_pos(w: &mut World, n: ObjId) {
    let Some(e) = w.obj(n).data.entity() else { return };
    let (x, y) = (e.pos.x, e.pos.y);
    if w.obj(n).data.life_state() != Some(3) && crate::tick::building_attack::save_tile(w, x, y).is_some() {
        w.tile_people.join_off_pos(n, (x, y), (x, y));
    }
}

fn ed_kind(w: &World, e: ObjId) -> u8 {
    match &w.obj(e).data {
        ObjData::CrimeEvent(d) => d.crime_type,
        _ => 0,
    }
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

/// The investigation block of `Detective_week` (0x742FE4, [`ce::detective_week`]) on the World for detective `d`
/// with event `e`. Returns whether the event is still worked on.
fn investigate(w: &mut World, d: ObjId, e: ObjId, rng: &mut GameRng, rep: &mut DetectivesWeek, fixes: DetectiveFixes) -> bool {
    let ObjData::CrimeEvent(ed) = &w.obj(e).data else { return false };
    let (kind, id, state, evidence, timer) = (ed.crime_type, ed.event_id, ed.bits_14a, ed.evidence, ed.weeks_left);
    let mut people: Vec<ce::Person> = Vec::new();
    let mut ids: Vec<ObjId> = Vec::new();
    let mut add = |w: &World, o: ObjId, people: &mut Vec<ce::Person>| -> usize {
        if let Some(i) = ids.iter().position(|&x| x == o) {
            return i;
        }
        let dd = &w.obj(o).data;
        let a = dd.actor();
        let hb = dd.hood_base();
        people.push(ce::Person {
            life: dd.life_state().unwrap_or(0),
            f84: hb.map_or(0xF, |h| h.flags),
            suspicion: hb.map_or(0, |h| h.suspicion as i16),
            in_gang: link_of(w, o, "+0x74").is_some(),
            hostility: a.map_or([0; 8], |a| a.hostility.bytes()),
            fear: a.map_or([0; 8], |a| a.fear.bytes()),
            ..Default::default()
        });
        ids.push(o);
        ids.len() - 1
    };
    let mut ev = ce::CrimeEvent::new(kind, id, 0, 0);
    ev.state = state;
    ev.evidence = evidence as i32;
    ev.timer = timer;
    let perps = crate::court_week::linked(w, e, "+0x10");
    let wits = crate::court_week::linked(w, e, "+0x1C");
    ev.perps = perps.iter().map(|&p| add(w, p, &mut people)).collect();
    ev.witnesses = wits.iter().map(|&p| {
        let i = add(w, p, &mut people);
        people[i].witness = true;
        i
    }).collect();
    let me = add(w, d, &mut people);
    ev.investigator = link_of(w, e, "+0x2C").map(|i| add(w, i, &mut people));
    let ids = ids;
    let (skill, bits) = match &w.obj(d).data {
        ObjData::T12(t) => (t.base.f_70, u32::from(t.base.bits_90)),
        _ => (0, 0),
    };
    let investigation = w.tables.crimes.get(usize::from(kind)).map_or(0, |t| t.investigation);
    let victim_police = link_of(w, e, "+0x44").is_some_and(|v| matches!(w.obj(v).class, Class::T11 | Class::T12 | Class::T13 | Class::T14));
    let wide = w.wide_bits.officer_bits.get(&d).copied().unwrap_or(0);
    let res = ce::detective_week(&mut ev, &mut people, me, skill, |g| if g < 4 { bits & (1 << g) != 0 } else { g < 8 && wide >> (g - 4) & 1 != 0 }, investigation, rng, fixes);
    // 0x7430D8 calls 0x723BB0, which also clears the person's witness
    // and status bits. Withdrawn witnesses are no longer linked when the
    // event is eventually deleted, so the deletion pass cannot do this.
    for (i, &p) in ids.iter().enumerate() {
        if !people[i].witness && wits.contains(&p) {
            release_witness(w, p);
        }
    }
    // Write back: state, timer, evidence, the witnesses left.
    if let ObjData::CrimeEvent(ed) = &mut w.obj_mut(e).data {
        ed.bits_14a = ev.state;
        ed.weeks_left = ev.timer;
        ed.evidence = ev.evidence as u32;
    }
    let left: Vec<ObjId> = ev.witnesses.iter().map(|&i| ids[i]).collect();
    let o = w.obj_mut(e);
    o.links.retain(|l| l.field != "+0x1C");
    for (k, &p) in left.iter().enumerate() {
        o.links.push(Link { field: "+0x1C", at: [k as u32, 0, 0], target: Ref::To(p) });
    }
    match res {
        Investigation::Solved => {
            rep.solved += 1;
            // A killing of a policeman / agent: the perpetrators' cop-killer counter (+0xA0 bits 0-4) += 4.
            if kind == 0x1A && victim_police {
                for &p in &perps {
                    if let Some(hb) = hood_base_mut(&mut w.obj_mut(p).data) {
                        hb.bits_a0 = ce::cop_killer_add(u32::from(hb.bits_a0), 4) as u8;
                    }
                }
            }
            // `CrimeEvent_reset_timer` 0x724750 only resets the timer +0x28 (done by the model); the investigator
            // +0x2C stays (decompile of 0x724750 and of the solved branch of 0x7425E0; FBI leader emulator cases,
            // run 35 H)
            false
        }
        Investigation::Continue => true,
        _ => {
            rep.dropped += 1;
            false
        }
    }
}

/// Step 3 of the police weekly: the weekly virtual of every detective of the five lists `+0x118 … +0x198` (in
/// order), then of every pool policeman (`+0x88` = 0, the dead ones leave the pool). `Detective_week` 0x7425E0:
/// the prisoner `+0xBC` is handed over ([`detective_hand_over`]), his car `+0xB8` is deleted, the last queued
/// route (list `+0x78`) becomes the current one `+0x54`; then by the route's kind:
/// - none / dead / other kinds: dissolved (own weekly first, then each squad member's weekly; all into the pool);
/// - 1: own weekly, the members' weekly, moved to the route's position `+0x14`; kept;
/// - 0x0E: own weekly; in list `+0x138` the members' weekly and a new start position ([`start_pos`] on the
///   route's grid `+0x28`); otherwise dissolved;
/// - 0x21: own weekly; the members' weekly and into the pool; the investigation ([`ce::detective_week`]); kept
///   while the event is still worked on, else dissolved.
///
/// Each list is walked as `Police_week` 0x56D5E0 walks it (0x56D900..0x56DB55, one loop per list): the node of the
/// detective whose weekly is called is kept in EBX and the walk goes on with that node's `next` (0x56DA31 for list
/// `+0x158`). A dissolved detective leaves his list through 0x57E590 (list remove by value), which puts his node in
/// the list's free pool with `next` = 0, so the walk of that list ends after him: the detectives behind a dissolved
/// one get no weekly that week (BUGS.md GP7; a shipped save: list `+0x158` stops after its 15th of 40, 0x1197,
/// emulator `Q` probes at the five call sites, test `run34_week_end`). Only a dissolved first detective is
/// followed: 0x57E590 then points the list's cursor at the new head and clears the advance flag, and the walk
/// takes the new head. The pool's walk (0x56DB9B) reads the list's own cursor and is not affected.
/// `fixes.gp7` walks every list to its end.
///
/// `None` without the police object or the data-file tables (the entrance tests need the doors).
pub fn detectives_week(w: &mut World) -> Option<DetectivesWeek> {
    detectives_week_with(w, DetectiveFixes::default())
}

/// [`detectives_week`] with the BUGS.md GP1 / GP2 / GP7 fix options.
pub fn detectives_week_with(w: &mut World, fixes: DetectiveFixes) -> Option<DetectivesWeek> {
    w.assets.as_ref()?;
    let police = w.lists.t21?;
    let map = w.place_map_shared();
    let mut rep = DetectivesWeek::default();
    // The five call sites of the detectives' weekly virtual in 0x56D5E0 (seed probes, `sim::draw_probe`).
    const WEEKLY_AT: [u32; 5] = [0x56D922, 0x56D9A1, 0x56DA20, 0x56DA9F, 0x56DB1E];
    for (li, list) in DETECTIVE_LISTS.iter().enumerate() {
        let mut k = 0usize;
        while let Some(&d) = w.obj(police).child_list(list).get(k) {
            crate::draw_probe::mark_obj(WEEKLY_AT[li], w, d);
            rep.detectives += 1;
            // 0x7425E0 starts by freeing the message stack `+0xC4` (0x5148F0)
            drop_message_stack(w, d);
            rep.into_custody += detective_hand_over(w, &map, police, d);
            // The car is deleted every week (0x576F50 / 0x576B30 give new ones).
            // 0x7425E0: passengers +0x28 freed, vtable +8 0x618CD0, +0xB8 = 0: retired into game list +0x24
            // (run 15 vehicle15, was `remove_object`)
            for v in w.obj(d).child_list("vehicle").to_vec() {
                crate::vehicle_retire::retire_vehicle(w, v, true);
            }
            let dead = w.obj(d).data.life_state().unwrap_or(0) != 0;
            // the phase bits 10-14 of the flag word `+0x0C` are cleared on every order taken from the queue and,
            // when he is alive, on the current one (decomp l.121-127 and l.186; run 35 M4: field compare of the
            // emulated `Week_end`, investigator 0x1189 of a shipped save kept phase 2)
            let clear_phase = |h: &mut formats::save::objects::person::RouteHead| {
                let f = crate::tick::people::order_flags(h) & 0x83FF;
                crate::tick::people::set_order_flags(h, f);
            };
            // run 51 m (emulator sds52: area detective 0x10E5 of a played week had one queued order): the last
            // queued order becomes the current one with its target `+0x1C`; the old current order's links and the
            // other queued orders' go with their routes
            let queued = match &w.obj(d).data {
                ObjData::T12(t) => t.base.routes.len() as u32,
                _ => 0,
            };
            if queued > 0 {
                let o = w.obj_mut(d);
                // (the goals go too: 0x5631B0 below empties the current order's goal list)
                o.links.retain(|l| {
                    !l.field.starts_with("route.")
                        && l.field != "routes_78.step"
                        && !(l.field == "routes_78.+0x1C" && l.at[0] + 1 != queued)
                });
                for l in o.links.iter_mut().filter(|l| l.field == "routes_78.+0x1C") {
                    l.field = "route.+0x1C";
                    l.at[0] = 0;
                }
            }
            let kind = match &mut w.obj_mut(d).data {
                ObjData::T12(t) => {
                    let t: &mut Type12 = t;
                    if let Some(mut r) = t.base.routes.pop() {
                        clear_phase(&mut r.head);
                        t.base.routes.clear();
                        t.base.base.base.route = Some(r);
                    }
                    if !dead {
                        if let Some(r) = t.base.base.base.route.as_mut() {
                            clear_phase(&mut r.head);
                        }
                    }
                    t.base.base.base.route.as_ref().map(|r| r.head.f_10)
                }
                _ => None,
            };
            let members = w.obj(d).child_list("members").to_vec();
            let kind = if dead { None } else { kind };
            match kind {
                Some(1) => {
                    // decomp l.190-195: the kind-1 branch stores `flags & 0xFFFF83FF`, then over it the same old
                    // value `& 0xFFFF83FE`: bit 0 goes too (run 51 m, emulator sds52: seven area detectives of a
                    // played week kept it)
                    if let ObjData::T12(t) = &mut w.obj_mut(d).data {
                        if let Some(r) = t.base.base.base.route.as_mut() {
                            let f = crate::tick::people::order_flags(&r.head) & 0x83FE;
                            crate::tick::people::set_order_flags(&mut r.head, f);
                        }
                    }
                    policeman_weekly(w, d, &map, &mut rep);
                    for &m in &members {
                        policeman_weekly(w, m, &map, &mut rep);
                    }
                    // vt +4 `Detective_set_pos` 0x74A5B0 to the order's place `+0x14` (decomp l.226): he and every
                    // member (run 35 M4: the members' weekly had sent them home to the station; field compare of
                    // the emulated `Week_end`, squad 0x1204 of a shipped save)
                    let to = match &w.obj(d).data {
                        ObjData::T12(t) => t.base.base.base.route.as_ref().map(|r| pos6(&r.head.pos_14)),
                        _ => None,
                    };
                    if let Some(to) = to {
                        detective_set_pos(w, &map, d, to);
                    }
                    rep.kept += 1;
                }
                Some(0x0E) if li == 1 => {
                    policeman_weekly(w, d, &map, &mut rep);
                    for &m in &members {
                        policeman_weekly(w, m, &map, &mut rep);
                    }
                    let grid = match &w.obj(d).data {
                        ObjData::T12(t) => t.base.base.base.route.as_ref().map(|r| r.head.grid_28.clone()),
                        _ => None,
                    };
                    let mut rng = w.rng;
                    let p = grid.and_then(|g| start_pos(&map, &mut rng, &g, 100_000));
                    w.rng = rng;
                    match p {
                        Some(p) => {
                            rep.placed += 1;
                            // the inlined `Patrol_start_pos` ends with vt `+4` (decomp 0x7425E0 l.1000-1015): the
                            // detective is listed on the new tile (run 42 E: emulated `Week_end` of a shipped save /
                            // save B, tile-list dumps: the kept area patrols leave the HQ tile's list)
                            person_set_pos(w, &map, d, p);
                        }
                        None => rep.not_placed += 1,
                    }
                    rep.kept += 1;
                }
                Some(0x21) => {
                    policeman_weekly(w, d, &map, &mut rep);
                    for &m in &members {
                        policeman_weekly(w, m, &map, &mut rep);
                        move_child(w, m, police, "type11");
                        clear_link(w, m, "+0x88");
                    }
                    let mut rng = w.rng;
                    let keep = match link_of(w, d, "+0xC0") {
                        Some(e) => investigate(w, d, e, &mut rng, &mut rep, fixes),
                        None => false,
                    };
                    w.rng = rng;
                    if keep {
                        rep.kept += 1;
                    } else {
                        dissolve(w, police, d);
                        rep.dissolved += 1;
                    }
                }
                _ => {
                    policeman_weekly(w, d, &map, &mut rep);
                    dissolve(w, police, d);
                    for &m in &members {
                        policeman_weekly(w, m, &map, &mut rep);
                        move_child(w, m, police, "type11");
                        clear_link(w, m, "+0x88");
                    }
                    rep.dissolved += 1;
                }
            }
            if w.obj(police).child_list(list).get(k) == Some(&d) {
                k += 1;
            } else if k > 0 && !fixes.gp7 {
                // GP7: the walk went on through the dissolved detective's freed node (`next` = 0)
                rep.walks_cut += 1;
                break;
            }
        }
    }
    // The pool.
    for p in w.obj(police).child_list("type11").to_vec() {
        crate::draw_probe::mark_obj(0x56DB9B, w, p);
        policeman_weekly(w, p, &map, &mut rep);
        clear_link(w, p, "+0x88");
        if w.obj(p).data.life_state().unwrap_or(0) != 0 {
            child_list_mut(w, police, "type11").retain(|&x| x != p);
            rep.pool_dead += 1;
        }
    }
    Some(rep)
}

/// A new policeman as `Person11_ctor` 0x5160D0 + `Policeman_init` 0x516240 leave him (run 35 F, emulator dumps
/// of the five new policemen of the second played week of save B): `template` (any type 0x11 object, for the
/// fields nobody writes) with the constructor defaults (`+0x0E..+0x11`, anim, `+0x4C`, `+0x5C`, `+0x60`, `+0x90` =
/// 0, actor bit bytes = body / sex 0 / name group, `+0x64` = 0x80018), the init `pi` (`Name_pick` face,
/// `Body_reroll` sprite and body, `+0x70..+0x73`, `+0x58` = the weapon, hostility / fear), attitude =
/// `Policeman_squeal` (hostility - fear + `squeal`, a byte), standing at `pos` (vt `+4` `Civilian_set_pos`:
/// `street` = his `+0x6C`) with his home there, and a route `+0x54` of his own (`Person_init`'s `Order_ctor`: one
/// order serial from `serial`). Shared by [`new_policemen`] and the new city's `place_police` (run 35 K).
pub fn build_policeman(
    template: &Type11,
    pi: &crate::new_city::steps::PolicemanInit,
    pos: &formats::save::objects::Pos,
    street: u8,
    squeal: u8,
    serial: &mut i16,
    layout: formats::save::header::Layout,
) -> Type11 {
    let ci = &pi.civilian;
    let mut p = template.clone();
    p.routes.clear();
    p.f_70 = pi.stats.f70;
    p.f_71 = pi.stats.shooting;
    p.f_72 = pi.stats.dodge;
    p.f_73 = pi.stats.weapon;
    p.bits_90 = 0;
    let c = &mut p.base;
    c.seen_by_gang = crate::gang_slots::GangBytes::ZERO;
    c.f_60 = 0;
    c.street_kind = street;
    c.bits_64 = [0, 0, 6, 0, 0, 0, 0, 0, 0, 0, 1, 0];
    c.base.anim = 0;
    c.base.f_58 = pi.stats.weapon;
    // Person_init: a new route object (Order_ctor 0x568670 takes an order serial)
    c.base.route = Some(formats::save::objects::person::Route { head: crate::tick::people::new_order(serial), steps: vec![] });
    let a = &mut c.base.base;
    a.base.kind = 0x11;
    a.base.f_0c = pi.sprite as u16;
    a.base.f_0e = 0;
    a.base.f_0f = 0;
    a.base.f_10 = 0;
    a.base.f_11 = 0;
    a.base.pos = pos.clone();
    a.tick_counter = ci.actor.b44;
    a.hostility = crate::gang_slots::GangBytes::from_le_bytes(ci.hostility);
    a.fear = crate::gang_slots::GangBytes::from_le_bytes(ci.fear);
    a.attitude = crate::gang_slots::GangBytes::from_le_bytes::<4>(std::array::from_fn(|g| ci.hostility[g].wrapping_sub(ci.fear[g]).wrapping_add(squeal)));
    a.face = pi.face.0;
    a.face_part = pi.face.1;
    a.game_id = ci.actor.id as u32;
    a.f_3e = crate::map_size::coord_of(pos.x);
    a.f_3f = crate::map_size::coord_of(pos.y);
    a.f_4c = 0;
    a.bits_24b = 0;
    let (sex_i, group_i) = crate::new_game::sex_group_index(layout);
    let b = &mut a.bits_24.0;
    b.iter_mut().for_each(|x| *x = 0);
    if b.len() > group_i {
        let f = pi.body;
        b[0] = (f & 0x3F) as u8;
        b[1] = (f >> 6 & 3) as u8;
        b[2] = (f >> 8 & 7) as u8;
        b[3] = (f >> 11 & 1) as u8;
        b[4] = (f >> 12 & 7) as u8;
        b[sex_i] = 0;
        b[group_i] = ci.actor.flags >> 1 & 0xF;
    }
    p
}

/// The tail of `Police_week` 0x56D5E0 (decompile l.496-511): `g_const_police` - [`force_size`] times a new
/// policeman: `new` 0x98 + `Person11_ctor` 0x5160D0, virtual `+0x0C` `Policeman_init` 0x516240
/// ([`crate::new_city::steps::policeman_init_full`]: `Civilian_init` with type 0x10, then type 0x11, sex 0,
/// `Name_pick`, `Body_reroll`, the stats, the police hostility / fear), virtual `+4` (0x51B640 = `Civilian_set_pos`
/// 0x5D1E50) to the police Pos `+0xEE8` (no draw), home `+0x3E/+0x3F` = that tile, appended to the pool `+0x170`
/// (0x45CC70), `+0x8C` = the police object. Run 34 U3: the second played week of save B needs it.
///
/// The saved fields (run 35 F, emulator: the five new policemen 0x1D24..0x1D28 of that week dumped at the pool
/// append, X probe 0x45CC70, `crates/sim/tests/run35_policemen.rs`): the constructors' defaults (`Entity` `+0x0E` /
/// `+0x0F` / `+0x10` / `+0x11` = 0, anim `+0x59` = 0, `+0x4C` = 0, `+0x5C` = 0, `+0x60` = 0 (`Policeman_init`
/// clears the facing), the actor bit bytes 0 but the body of `Body_reroll`, sex 0 and the name group, `+0x64` =
/// 0x00080018, `+0x90` = 0); a route `+0x54` of its own (`Person_init` 0x4A4380: `Order_ctor` 0x568670, one order
/// serial 0x79D59C each, no steps); the sprite of `Body_reroll` (type 0x11: the second list, no facing); the face of
/// `Name_pick`; the stored attitude `+0x20` = virtual `+0x78` `Policeman_squeal` 0x51B110 = hostility − fear +
/// `POLICE_SQUEAL_BASE` as a byte; `+0x70` .. `+0x73` = the stats and `+0x58` = the weapon `+0x73`; `+0x6C` from
/// `Civilian_set_pos` (0x29: the HQ is a building tile). Only the empty routes list `+0x78` and the vtable-level
/// parts come from a pool policeman taken as a template. Returns how many were made (`None`: no police object,
/// template or assets).
pub fn new_policemen(w: &mut World) -> Option<u32> {
    let police = w.lists.t21?;
    // run 82 f: × the area on a Fan large city (`World::constants_of_size`)
    let n = w.constants_of_size().police - force_size(w);
    if n <= 0 {
        return Some(0);
    }
    let template = w.objects.iter().find_map(|o| match &o.data {
        ObjData::T11(t) => Some(t.clone()),
        _ => None,
    })?;
    let (Some(mut kit), Some(assets)) = (w.person_kit(), w.assets.clone()) else { return None };
    let views = assets.views();
    let consts = w.tables.constants.clone();
    let level = crate::week::difficulty_byte(w);
    let pos = match &w.obj(police).data {
        ObjData::T21(t) => t.pos.clone(),
        _ => return None,
    };
    let layout = w.layout;
    // Civilian_set_pos: `+0x6C` = 0x29 on a building tile, the tile's street kind on a street, 0x36 off the map
    let street = match w.place_map_shared().tile(i32::from(pos.x), i32::from(pos.y)) {
        None => 0x36,
        Some(t) if t.kind != 0 => 0x29,
        Some(t) => t.street_kind,
    };
    let squeal = consts.police_squeal_base as u8;
    let mut serial = w.order_serial;
    let mut made = Vec::new();
    for _ in 0..n {
        let pi = crate::new_city::steps::policeman_init_full(&mut kit.person_world(&views), &consts, 0x10, level, &mut w.rng);
        let p = build_policeman(&template, &pi, &pos, street, squeal, &mut serial, layout);
        made.push(p.clone());
        let id = w.add_object(crate::world::Class::T11, ObjData::T11(Box::new(p)), Some((police, "type11")));
        w.obj_mut(id).links.push(Link { field: "+0x8C", at: [0; 3], target: Ref::To(police) });
        w.place_on_map(id);
    }
    w.order_serial = serial;
    w.store_person_kit(&kit);
    w.reindex();
    NEW_POLICEMEN.with(|m| *m.borrow_mut() = made);
    Some(n as u32)
}

thread_local! {
    /// The policemen the last [`new_policemen`] on this thread made, as made ([`last_new_policemen`]).
    static NEW_POLICEMEN: std::cell::RefCell<Vec<formats::save::objects::person::Type11>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The policemen the last [`new_policemen`] call on this thread made, as they were at their pool append (tests:
/// their saved fields against the emulator's dumps).
pub fn last_new_policemen() -> Vec<formats::save::objects::person::Type11> {
    NEW_POLICEMEN.with(|m| m.borrow().clone())
}

/// The force size 0x573720: 1 + Σ over the five detective lists (1 + squad size `+0xA4`) + the pool.
pub fn force_size(w: &World) -> i32 {
    let Some(police) = w.lists.t21 else { return 0 };
    let p = w.obj(police);
    let mut n = 1 + p.child_list("type11").len() as i32;
    for l in DETECTIVE_LISTS {
        for &d in p.child_list(l) {
            n += 1 + w.obj(d).child_list("members").len() as i32;
        }
    }
    n
}

/// What [`assign_detectives`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssignWeek {
    pub events: u32,
    /// New detectives (from the pool) for pending events.
    pub assigned: u32,
    /// Events in states 4–7 that got a random detective of list `+0x158` as `+0x2C`.
    pub investigators_set: u32,
    /// Police cars made for the new detectives (one draw each; the car objects are not made).
    pub cars: u32,
}

/// `Police_assign_detectives` 0x576B30: the event list `+0xF8` is sorted by [`EVENT_RANK`] (`List_sort` 0x57E890 =
/// [`crate::succession::list_sort`] with [`rank_compare`]; draws); then up to `40 − |list +0x158|` pending
/// events with perpetrators and no investigator each get a detective: the pool policeman with the smallest
/// [`policeman_score`] (first on ties) becomes a detective ([`detective_from_policeman`]: a new type 0x12 object
/// appended to list `+0x158`, the policeman retired), bit `0x10 << room` of `+0x90` (0x51B4B0), event `+0x2C` / detective `+0xC0` linked, event
/// state 2, the detective's queue `+0x78` gets an investigation order (kind 0x21, 0x566900 / 0x745860, run 17); the police car at the station
/// (0x5FA0D0, model 2) only draws its colour (one draw, the object is not made). Then every event in state 4–7 without
/// investigator gets detective `rand() % n` of list `+0x158` (one draw each; the walk from the nearer end finds the
/// same element).
pub fn assign_detectives(w: &mut World) -> Option<AssignWeek> {
    let mut week_map = crate::tick::vehicle_leave::WeekMapCache::default();
    let police = w.lists.t21?;
    let mut rep = AssignWeek::default();
    let events = w.obj(police).child_list("events").to_vec();
    rep.events = events.len() as u32;
    let mut rng = w.rng;
    let kinds: std::collections::HashMap<ObjId, u8> = events.iter().map(|&e| (e, ed_kind(w, e))).collect();
    let sorted = crate::succession::list_sort(events, &mut |p: &ObjId, n: &ObjId| rank_compare(kinds[p], kinds[n]), &mut rng);
    w.rng = rng;
    child_list_mut(w, police, "events").clone_from(&sorted);

    let (ph, pf) = w.obj(police).data.actor().map_or(([0; 8], [0; 8]), |a| (a.hostility.bytes(), a.fear.bytes()));
    let mut left = 40 - w.obj(police).child_list("type12.2").len() as i32;
    let mut order_serial = w.order_serial; // global 0x79D59C
    // a do-while: the test `left > 0` is at the loop's end (0x576DDD), so the first event is always looked at
    // (run 40 P: a shipped save week 84, 40 detectives in list +0x158, the original still assigns the first pending event)
    for (i, &e) in sorted.iter().enumerate() {
        if i > 0 && left <= 0 {
            break;
        }
        let ObjData::CrimeEvent(d) = &w.obj(e).data else { continue };
        let room = d.room;
        if d.bits_14a != ce::state::PENDING || link_of(w, e, "+0x2C").is_some() || crate::court_week::linked(w, e, "+0x10").is_empty() {
            continue;
        }
        let pool = w.obj(police).child_list("type11").to_vec();
        if pool.is_empty() {
            continue;
        }
        let a = actor_attitude(ph, pf, room);
        let score = |o: ObjId| -> i32 {
            let (h, f, skill) = match &w.obj(o).data {
                ObjData::T11(t) => (t.base.base.base.hostility.bytes(), t.base.base.base.fear.bytes(), t.f_70),
                _ => ([0; 8], [0; 8], 0),
            };
            policeman_score(a, actor_attitude(h, f, room), skill)
        };
        let mut best = pool[0];
        for &p in &pool[1..] {
            if score(best) > score(p) {
                best = p;
            }
        }
        // 0x748A60: a new detective copied from the policeman (type 0x12, +0x88 = 0), his route / queue cleared,
        // the policeman retired; `Detective_set_gang_bit` 0x51B4B0.
        // the copy: one serial per order the policeman holds (run 35 K, emulator serial trace)
        order_serial = order_serial.wrapping_add(copied_orders(w, best));
        let best = detective_from_policeman(w, police, best, "type12.2", |b| {
            if room < 4 {
                b.bits_90 |= 0x10 << room;
            }
        });
        let o = w.obj_mut(e);
        o.links.retain(|l| l.field != "+0x2C");
        o.links.push(Link { field: "+0x2C", at: [0; 3], target: Ref::To(best) });
        let o = w.obj_mut(best);
        o.links.retain(|l| l.field != "+0xC0");
        o.links.push(Link { field: "+0xC0", at: [0; 3], target: Ref::To(e) });
        if let ObjData::CrimeEvent(d) = &mut w.obj_mut(e).data {
            d.bits_14a = ce::state::INVESTIGATING;
        }
        // The investigation order (0x576CDB..0x576D25, run 17): a template `ReportObject_ctor` 0x566900(0, 1) with
        // type `+0xC` = 0x21 given by 0x745860 case 0x21: a new order (`Order_ctor`), `Order_reset` 0x568810
        // copies the head (no goals, no order time: case 0x21 leaves `+4` as the template's 0), appended to the
        // queue `+0x78` (0x568FE0); the template is freed. The tick's investigate step (0x747080) works the event
        // `+0xC0`. Serials: see [`template_order`].
        let mut head = template_order(&mut order_serial);
        head.f_10 = crate::patrol::orders::order::INVESTIGATE;
        if let ObjData::T12(t) = &mut w.obj_mut(best).data {
            t.base.routes.push(formats::save::objects::person::Route { head, steps: Vec::new() });
        }
        // The police car: Car0D_ctor 0x5FA0D0 → Vehicle_ctor 0x60FCA0 draws once (colour bits 3–6 of +0x54);
        // the placement at the station (car vtable +0x3C → `Vehicle_place_at` 0x614E10) draws once more at its
        // end (bit 7 of +0x60; its Vehicle_find_stop spiral itself does not draw). Emulator: 2 draws per car
        // (test goldens_week). Run 35 M3: the car object is made (`police_car::new_station_car`).
        station_car(w, best, &mut week_map);
        rep.cars += 1;
        rep.assigned += 1;
        left -= 1;
    }
    for &e in &sorted {
        let ObjData::CrimeEvent(d) = &w.obj(e).data else { continue };
        let ev_state = d.bits_14a;
        let n = w.obj(police).child_list("type12.2").len() as i32;
        if link_of(w, e, "+0x2C").is_none() && (4..8).contains(&ev_state) && n > 0 {
            let r = w.rng.next() % n;
            let det = w.obj(police).child_list("type12.2")[r as usize];
            // The loaded event can already carry a present-but-NULL `+0x2C` link: the original writes the
            // pointer over it, so the link is replaced, not appended (an appended one stayed second and the
            // writer read the NULL first: the third save's week 3 differed in refs.t21.events[].f_2c).
            set_link(w, e, "+0x2C", det);
            rep.investigators_set += 1;
        }
    }
    w.order_serial = order_serial;
    Some(rep)
}

/// A police car for detective `d` at the station (`police_car::new_station_car`, on
/// [`crate::tick::vehicle_leave::week_map`]: the retired vehicles' tiles freed, the pending tile marks applied); without
/// a car in the World to copy the unsaved defaults from, only its two draws.
fn station_car(w: &mut World, d: ObjId, week_map: &mut crate::tick::vehicle_leave::WeekMapCache) {
    let station = crate::patrol::squad::station(w);
    // run 82 t: the week map kept from the car before when only marks were added since (`WeekMapCache`)
    let map = week_map.get(w);
    if crate::police_car::new_station_car(w, map, d, station).is_none() {
        w.rng.next();
        w.rng.next();
    }
}

/// What [`sweep_squads`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SweepWeek {
    /// Squads of list `+0x178` that had no car and got one.
    pub cars_existing: u32,
    /// New sweep squads (leader from the pool).
    pub squads: u32,
    /// Pool policemen that joined them as members.
    pub members: u32,
}

/// The police weekly's 0x576F50 (after `Police_assign_detectives` 0x576B30, before the area patrols 0x577450):
/// 1. every squad of list `+0x178` without a car (`+0xB8`) gets a police car (Car0D_ctor 0x5FA0D0, model 2,
///    placed at the station `+0xEE8`, flag `+0x54 |= 4`);
/// 2. an order of kind 0x0E is prepared on a grid covering the whole map (0x4124E0 / 0x413020);
/// 3. up to 16 times, while the pool `+0x1B8` is not empty: its first policeman becomes a detective
///    (`Detective_from_policeman` 0x748A60; his current route deleted, the queue `+0x78` cleared, the policeman
///    object deleted), appended to list `+0x178`, with a new police car; the next up to 3 pool policemen join his
///    squad `+0x98` (`+0x88` = him); he gets the kind-0x0E order (0x745860).
///
/// Random numbers: two per car (Vehicle_ctor 0x60FCA0 colour; `Vehicle_place_at` 0x614E10 bit 7 of `+0x60` at
/// its end; the placement's spiral starts with heading 0 and does not draw). Verified in the emulator on
/// `a shipped save` (test `goldens_week::sweep_squads_golden`). Here a new detective object, the policeman retired ([`detective_from_policeman`], run 16); the cars
/// (`station_car`) and the kind-0x0E orders (the template's serial, then one per detective with the template's id
/// and the all-blocks grid) are made since run 35 K (run 50 b: the old "not made" note was stale); the squads are
/// dissolved by the next week's [`detectives_week`] (list `+0x178` is not list `+0x138`).
pub fn sweep_squads(w: &mut World) -> Option<SweepWeek> {
    let mut week_map = crate::tick::vehicle_leave::WeekMapCache::default();
    let police = w.lists.t21?;
    let mut rep = SweepWeek::default();
    for d in w.obj(police).child_list(DETECTIVE_LISTS[3]).to_vec() {
        if w.obj(d).child_list("vehicle").is_empty() {
            // Car ctor + placement 0x614E10 (see `assign_detectives`)
            station_car(w, d, &mut week_map);
            rep.cars_existing += 1;
        }
    }
    // run 35 K: the template order `ReportObject_ctor` 0x566900(0, 1) made at the entry (one serial; its type 0xE
    // and grid `BitGrid_alloc` 0x4124E0 of the map's blocks, all set by 0x413020)
    let template = w.order_serial;
    w.order_serial = w.order_serial.wrapping_add(1);
    let (bw, bh) = (w.game.city.blocks_w as i32, w.game.city.blocks_h as i32);
    let mut grid = crate::plans::galloc(bw, bh);
    for x in 0..bw {
        for y in 0..bh {
            crate::plans::gset(&mut grid, x, y);
        }
    }
    for _ in 0..16 {
        let Some(&p) = w.obj(police).child_list("type11").first() else { break };
        // the copy 0x748A60: one serial per order the policeman holds
        w.order_serial = w.order_serial.wrapping_add(copied_orders(w, p));
        let p = detective_from_policeman(w, police, p, DETECTIVE_LISTS[3], |_| {});
        station_car(w, p, &mut week_map);
        rep.squads += 1;
        for _ in 0..3 {
            let Some(&m) = w.obj(police).child_list("type11").first() else { break };
            move_child(w, m, p, "members");
            clear_link(w, m, "+0x88");
            w.obj_mut(m).links.push(Link { field: "+0x88", at: [0; 3], target: Ref::To(p) });
            rep.members += 1;
        }
        // 0x745860 (case 0xE, `Order_copy`): a new order (its own serial) with the template's id `+4` / `+6`, queued
        let mut head = crate::tick::people::new_order(&mut w.order_serial);
        head.f_04 = template;
        head.f_06 = template;
        head.f_10 = 0xE;
        head.grid_28 = grid.clone();
        if let ObjData::T12(t) = &mut w.obj_mut(p).data {
            t.base.routes.push(formats::save::objects::person::Route { head, steps: Vec::new() });
        }
    }
    Some(rep)
}

/// What [`allocate_stations`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StationsWeek {
    /// Station buildings (anchors of kind 3 / 8) visited.
    pub buildings: u32,
    /// Squads made (a detective of list `+0x198` each).
    pub squads: u32,
    /// Pool policemen that joined them as members.
    pub members: u32,
    /// Kind-0x1E (gather) orders queued, one per detective.
    pub orders: u32,
}

/// `Police_allocate_stations` 0x574DF0 (docs/systems/police_stations.md): for every anchor of a kind-3 / kind-8
/// building (x outer, y inner) `pout[0]` (economy record byte `+0x80`) squads are formed from the pool `+0x1B8`
/// while it is not empty: the first policeman becomes a detective of list `+0x198` (`type12.4`, a kind-0x1E order at
/// the building's street spot in his queue `+0x78`), the next ones join his squad `+0x98` (`+0x88` = him). The detective's placement
/// draws are in the golden (`goldens_week::allocate_stations_golden`).
pub fn allocate_stations(w: &mut World) -> Option<StationsWeek> {
    let police = w.lists.t21?;
    let c = &w.game.city;
    let (tw, th) = (c.blocks_w as i32 * 5, c.blocks_h as i32 * 5);
    let anchors = crate::population_week::Kind8Anchors::new(w);
    let mut jobs: Vec<(i16, i16, u32)> = Vec::new();
    for x in 0..tw {
        for y in 0..th {
            let Some(t) = tile(w, x, y) else { continue };
            let (slot, sub) = match &t.body {
                TileBody::Kind3 { k3, .. } if t.a == -1 => (0usize, k3.b_44),
                TileBody::Kind8 { b_44, .. } => {
                    if anchors.anchor(w, x, y, *b_44) != (x, y) {
                        continue;
                    }
                    (6, *b_44)
                }
                _ => continue,
            };
            let e = &w.game.economy;
            let n = e.businesses.get(e.group_first[slot] as usize + usize::from(sub)).map_or(0, |r| u32::from(r.pout[0]));
            jobs.push((x as i16, y as i16, n));
        }
    }
    let map = w.place_map_shared();
    let mut rep = StationsWeek::default();
    let mut order_serial = w.order_serial; // global 0x79D59C
    for (x, y, count) in jobs {
        rep.buildings += 1;
        // 0x6071E0 on the building position (a street spot next to its door; draws 1-2 + sub-tile offsets).
        let mut pos = crate::behaviour::Pos { x, y, sx: 0x30, sy: 0x30 };
        crate::path::street_door(&map, &mut w.rng, &mut pos);
        let mut leader: Option<ObjId> = None;
        for _ in 0..count {
            let Some(&p) = w.obj(police).child_list("type11").first() else { break };
            match leader {
                None => {
                    // `Detective_from_policeman` 0x748A60 copies the policeman: one serial per order copied (the
                    // route `+0x54` and each order of the queue `+0x78`), then his order takes two (run 24 golden
                    // `run24_police::stations_orders_golden`).
                    order_serial = order_serial.wrapping_add(copied_orders(w, p));
                    let p = detective_from_policeman(w, police, p, DETECTIVE_LISTS[4], |_| {});
                    leader = Some(p);
                    rep.squads += 1;
                    // The order (0x5751A0..0x5751F3, helper run10_fbi): a template `ReportObject_ctor`
                    // 0x566900(0, 1) with type 0x1E (gather, `+0xC` = order `+0x10`), the building's street spot
                    // (`+0x10` = order `+0x14`) and flag bit 0 (`+8` = order `+0xC`), given by 0x745860 case 0x1E:
                    // a new order, `+4` (order `+8`) = the type's order time (game `+0x16F8 + 0x20·0x1E`),
                    // `Order_reset` (copies the head, no goals), appended to the queue `+0x78`.
                    // Serials: see [`template_order`]. The order keeps flag bit 0 (flags word 1, emulator golden
                    // `run24_police::stations_orders_golden`).
                    let mut head = template_order(&mut order_serial);
                    head.f_10 = crate::patrol::orders::order::GATHER;
                    head.f_08 = w.tables.crimes.get(usize::from(crate::patrol::orders::order::GATHER)).map_or(0, |c| c.order_time as i16);
                    head.pos_14 = formats::save::objects::Pos { x: pos.x, y: pos.y, f_4: pos.sx as u8, f_5: pos.sy as u8 };
                    let f = crate::tick::people::order_flags(&head) | 1;
                    crate::tick::people::set_order_flags(&mut head, f);
                    if let ObjData::T12(t) = &mut w.obj_mut(p).data {
                        t.base.routes.push(formats::save::objects::person::Route { head, steps: Vec::new() });
                    }
                    rep.orders += 1;
                }
                Some(d) => {
                    move_child(w, p, d, "members");
                    clear_link(w, p, "+0x88");
                    w.obj_mut(p).links.push(Link { field: "+0x88", at: [0; 3], target: Ref::To(d) });
                    rep.members += 1;
                }
            }
        }
        // The detective's placement (virtual +4 = 0x74A5B0 on a street position): a ring `n = rand & 3`
        // (Spot_reset 0x60BE90), then a spot for him and for each squad member (0x60BAB0).
        if let Some(d) = leader {
            let n = (w.rng.next() & 3) as i32;
            let mut spot = crate::tick::arrest_marker::Spot::default();
            spot.reset(pos, n, &mut w.rng);
            // run 35 K: the spots are where they stand (vt `+4` `Civilian_set_pos`; emulator dump after `Week_end` of
            // the second played week of save B: the seven station detectives at their spots, e.g. 0x10EF at
            // (70, 97, 0x42, 0x3D); the port left them at the HQ)
            let set_map = w.place_map_shared();
            let at = crate::spot::next_spot(&mut spot, &map, &mut w.rng);
            person_set_pos(w, &set_map, d, at);
            for m in w.obj(d).child_list("members").to_vec() {
                let at = crate::spot::next_spot(&mut spot, &map, &mut w.rng);
                person_set_pos(w, &set_map, m, at);
            }
            // run 35 M4: then `Person_face_tile` 0x5D7E30 towards the building tile (x, y) for him and each member
            // (decomp/FUN_00574df0.c l.204-216; field compare of a shipped save: the seven station squads' facing)
            let bld = crate::behaviour::Pos { x, y, sx: 0, sy: 0 };
            for o in std::iter::once(d).chain(w.obj(d).child_list("members").to_vec()) {
                face_tile_obj(w, o, bld);
            }
        }
    }
    w.order_serial = order_serial;
    Some(rep)
}

/// `Detective_set_pos` 0x74A5B0 (the detective's vt `+4`) on the World: on a building tile (`Pos_is_building`
/// 0x6064C0, kind 1..=11) he and each member of his squad `+0x98` (their own vt `+4`, `Civilian_set_pos`) go to
/// `to`; else a ring around it (`n = rand() & 3`, `Spot_reset` 0x60BE90) and `Spot_next` 0x60BAB0 gives him, then
/// each member in squad order, a spot of his own (as `patrol::squad::set_pos_with_squad` in the tick).
pub(crate) fn detective_set_pos(w: &mut World, map: &Map, d: ObjId, to: crate::behaviour::Pos) {
    let members = w.obj(d).child_list("members").to_vec();
    if map.tile(i32::from(to.x), i32::from(to.y)).is_some_and(|t| (1..=11).contains(&t.kind)) {
        for o in std::iter::once(d).chain(members) {
            person_set_pos(w, map, o, to);
        }
        return;
    }
    let n = (w.rng.next() & 3) as i32;
    let mut spot = crate::tick::arrest_marker::Spot::default();
    spot.reset(to, n, &mut w.rng);
    for o in std::iter::once(d).chain(members) {
        let at = crate::spot::next_spot(&mut spot, map, &mut w.rng);
        person_set_pos(w, map, o, at);
    }
}

/// `Person_face_tile` 0x5D7E30 on a person object (the World's people animations for the direction count, 8
/// without them).
pub(crate) fn face_tile_obj(w: &mut World, o: ObjId, to: crate::behaviour::Pos) {
    let Some(mut p) = crate::tick::people::Person::load(w, o) else { return };
    let dirs = w.assets.as_ref().and_then(|a| a.people_anims.as_ref()).map_or(8, |a| a.dirs(p.body.anim));
    (p.body.dir, p.body.dir2) = crate::tick::goals::face_tile(dirs, (p.body.pos.x, p.body.pos.y), (to.x, to.y));
    p.store(w);
}

// ---------------------------------------------------------------------------------------------------------------
// The FBI weekly 0x4F4340, its first loops (helper "justice2"): the leaders' weekly virtual (type 0x14 vtable
// 0x77FD68 +0x50 = `Leader_week` 0x580360) for list +0xB8, then the agents' (type 0x13 vtable 0x77E000 +0x50 =
// `Civilian_week` 0x5D1EC0) for the pool +0xD8. docs/systems/crime_events.md "FBI leader's weekly".
// ---------------------------------------------------------------------------------------------------------------

/// What [`fbi_leaders_week`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LeadersWeek {
    pub leaders: u32,
    pub kept: u32,
    pub dissolved: u32,
    pub solved: u32,
    pub dropped: u32,
    /// People handed into the FBI custody `+0xF8` from the leaders' prisoners `+0xB8` ([`leader_hand_over`]).
    pub into_custody: u32,
    /// Agent / leader weeklies run (civilian weekly with the FBI squeal).
    pub weeklies: u32,
}

/// The FBI people's weekly: `Civilian_week` 0x5D1EC0 with the squeal virtual `+0x78` of types 0x13 / 0x14
/// (0x429630): `hostility − fear + FBI_SQUEAL_BASE` (Constants.txt, 0x902758) as a byte, 0 for g ≥ 4.
fn agent_weekly(w: &mut World, o: ObjId, map: &Map, rep: &mut LeadersWeek) {
    let mut rng = w.rng;
    let base = w.tables.constants.fbi_squeal_base;
    let actions = w.tables.actions.clone();
    let life = w.obj(o).data.actor().map_or(0, |a| a.bits_24b);
    if let Some(c) = civ_of(&mut w.obj_mut(o).data) {
        crate::objects_week::civilian_week_with(c, map, &mut rng, |_, h, f| i32::from(h) - i32::from(f) + base);
        // 0x5D1EC0 cleared the current route's goal list (`objects_week::civilian_week_with`; run 35 K, emulator dump
        // of the pool after `Week_end` of the second played week of save B: 0 goals)
        // the end of 0x5D1EC0: +0x11 = 2, anim = Sprite_anim_index(+0x58, 2)
        crate::objects_week::week_anim(c, &actions);
        rep.weeklies += 1;
    }
    w.obj_mut(o).links.retain(|l| l.field != "route.step");
    crate::objects_week::actor_week_links(w, o);
    w.rng = rng;
    crate::objects_week::week_relink(w, o, life);
}

/// A leader back into the pool: `operator new` + `Person13_ctor` 0x4252E0 + `Agent_copy_from` 0x427F20 (the
/// civilian copy 0x5DC540: the person copy 0x4A4610 with the actor part and a **copy of the current route**
/// `+0x54` (a new `Order_ctor`: one order serial, the copied head keeps the leader's order id), civilian `+0x48`,
/// `+0x4C`, `+0x5C`, `+0x60`, `+0x64` bits, `+0x68`, `+0x6C`; then `+0x70`, `+0x73`, the queue `+0x78` (one serial
/// per order; empty here, the queue became the current route), `+0x88`, `+0x8C`, the `+0x90` nibbles; class 0x13),
/// appended to the pool `+0xD8` (0x45CF70) with `+0x88` = 0. `+0x71` / `+0x72` are the ctor's (0; the leader's
/// are 0 too: his own copy 0x427E60 did not take them). The new object keeps the leader's game id (emulator: id
/// 0x1265, position, `+0x70..+0x73`, `+0x90` = the leader's). The leader leaves the list `+0xB8` and is taken out with
/// his vtable `+8` (0x5874B0: `+0xC0` freed, `+0xB8` / `+0xB4` / `+0xBC` = 0, Civilian 0x5DC040: life state 3,
/// game list `+0x24`, not freed) after his car was handled ([`LeaderCar`]). Run 35 H (`tests/run35_fbi_leader.rs`).
fn leader_to_pool(w: &mut World, fbi: ObjId, d: ObjId, car: LeaderCar) {
    for l in ["+0xBC", "+0xB8", "+0x88"] {
        clear_link(w, d, l);
    }
    for v in w.obj(d).child_list("vehicle").to_vec() {
        match car {
            // the car +0xB4 (route list +0x28 freed, fields +0x28..+0x34 = 0, vtable +8 0x618CD0, +0xB4 = 0): retired
            // into game list +0x24 (run 15 vehicle15)
            LeaderCar::Delete => crate::vehicle_retire::retire_vehicle(w, v, true),
            // no route / not alive: only the leader's +0xB4 = 0 (0x5874B0); the car object stays where it is,
            // unreachable (emulator: game list +0x24 grows by the leader only)
            LeaderCar::Keep => {
                if let Some(c) = w.obj_mut(d).children.iter_mut().find(|c| c.field == "vehicle") {
                    c.ids.retain(|&x| x != v);
                }
                if w.obj(v).owner.is_some_and(|(o, _)| o == d) {
                    w.obj_mut(v).owner = None;
                }
            }
        }
    }
    let ObjData::T14(t) = &w.obj(d).data else {
        move_child(w, d, fbi, "type13");
        return;
    };
    let mut a: Type13 = t.base.clone();
    // not copied by 0x427F20: Person13_ctor's 0; 0x427F20 writes type 0x13
    (a.f_71, a.f_72) = (0, 0);
    a.base.base.base.base.kind = 0x13;
    // Order_ctor for the copied route, OrderQueue_copy for the queue: one serial each (ReportObject_ctor)
    let copied = usize::from(a.base.base.route.is_some()) + a.routes.len();
    w.order_serial = w.order_serial.wrapping_add(copied as i16);
    let links = w.obj(d).links.clone();
    crate::actions::retire(w, d);
    w.obj_mut(d).children.retain(|c| c.field != "members" && c.field != "vehicle");
    let n = w.add_object(Class::T13, ObjData::T13(Box::new(a)), None);
    w.obj_mut(n).links = links;
    drop_message_stack(w, n);
    move_child(w, n, fbi, "type13");
}

/// What happens to a dissolved leader's car `+0xB4` in `Leader_week`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LeaderCar {
    /// Route kind 0x21 finished / other kinds: the car is deleted.
    Delete,
    /// No route or not alive: the car is left alone (only the pointer is dropped).
    Keep,
}

/// A squad member back into the pool (0x4F9EE0 out of `+0x94`, `+0x88` = 0, appended to `+0xD8`).
fn member_to_pool(w: &mut World, fbi: ObjId, m: ObjId) {
    move_child(w, m, fbi, "type13");
    clear_link(w, m, "+0x88");
}

/// The racket input of the FBI's tests ([`ce::fbi_leader_solves`], [`ce::fbi_starts_investigation`]) for an event
/// of kind `kind` at (x, y): racket kinds (>= 0x2C) need a kind-2 tile there whose controller (virtual `+0xA8`) is
/// a gangster (type 0x1C): (FBI `+0x190`[his gang], business `+0xAF`, organisation `+0xB5`). `None` otherwise.
fn fbi_racket(w: &World, fbi: ObjId, map: &Map, kind: u8, x: i16, y: i16) -> Option<(i32, u8, u8)> {
    if kind < 0x2C || !map.tile(i32::from(x), i32::from(y)).is_some_and(|t| t.kind == 2) {
        return None;
    }
    let c = &w.game.city;
    let bw = c.blocks_w as i32;
    let key = (((i32::from(y) / 5) * bw + i32::from(x) / 5) as u32, ((i32::from(y) % 5) * 5 + i32::from(x) % 5) as u8);
    let runner = w.tile_links.find(key.0 as usize, usize::from(key.1)).and_then(|l| l.f_2c.obj());
    runner.and_then(|r| match &w.obj(r).data {
        ObjData::T1C(g) => {
            let gi = (g.base.base.flags & 0x1F) as usize;
            let inc = match &w.obj(fbi).data {
                ObjData::T22(t) if gi < crate::gang_slots::MAX_GANGS => i32::from_le_bytes(t.f_190[4 * gi..4 * gi + 4].try_into().unwrap()),
                // Gang bits >= 4 are not reachable here (run 49 b): a gangster leaves his gang only through
                // `Gangster_released` 0x4D93F0, which hands his business tile to the gang and turns him into a plain
                // hood before the bits become 0xF (`actions::release`), so a kind-2 runner of type 0x1C is a member.
                _ => 0,
            };
            Some((inc, g.base.skills[3], g.base.skills[9]))
        }
        _ => None,
    })
}

/// The solve test of `Leader_week` for event `e` (0x580DC4..0x580FFF, [`ce::fbi_leader_solves`]): an event whose
/// investigator is not this leader is dropped (`+0x28` = 1, state 3); a non-dropped one is solved when the test
/// passes (state 4; a killing (0x1A) of a policeman / agent (victim type 0x11..0x14) adds 4 to every
/// perpetrator's cop-killer counter `+0xA0`; 0x724750 resets the timer `+0x28` to crime.txt investigation, the
/// investigator `+0x2C` stays; `+0xBC` = 0), else dropped when its
/// timer `+0x28` is 0. Racket events (≥ 0x2C) need a kind-2 tile at the event's position whose controller
/// (virtual `+0xA8`) is a gangster (type 0x1C): `FBI +0x190[his gang] + skill + evidence > business +0xAF +
/// organisation +0xB5 + 180`. Returns whether the leader keeps working on it.
fn leader_investigate(w: &mut World, fbi: ObjId, d: ObjId, e: ObjId, map: &Map, rep: &mut LeadersWeek) -> bool {
    if link_of(w, e, "+0x2C") != Some(d) {
        if let ObjData::CrimeEvent(ed) = &mut w.obj_mut(e).data {
            ed.weeks_left = 1;
            ed.bits_14a = ce::state::DROPPED;
        }
    }
    let ObjData::CrimeEvent(ed) = &w.obj(e).data else { return false };
    let (kind, state, evidence, timer, (x, y)) = (ed.crime_type, ed.bits_14a, ed.evidence as i32, ed.weeks_left, (ed.pos.x, ed.pos.y));
    if state == ce::state::DROPPED {
        rep.dropped += 1;
        return false;
    }
    let skill = match &w.obj(d).data {
        ObjData::T14(t) => t.base.f_70,
        _ => 0,
    };
    let racket = fbi_racket(w, fbi, map, kind, x, y);
    let mut rng = w.rng;
    let solved = ce::fbi_leader_solves(kind, skill, evidence, racket, &mut rng);
    w.rng = rng;
    if solved {
        rep.solved += 1;
        if let ObjData::CrimeEvent(ed) = &mut w.obj_mut(e).data {
            ed.bits_14a = ce::state::SOLVED;
        }
        let victim_police = link_of(w, e, "+0x44").is_some_and(|v| matches!(w.obj(v).class, Class::T11 | Class::T12 | Class::T13 | Class::T14));
        if kind == 0x1A && victim_police {
            for p in crate::court_week::linked(w, e, "+0x10") {
                if let Some(hb) = hood_base_mut(&mut w.obj_mut(p).data) {
                    hb.bits_a0 = ce::cop_killer_add(u32::from(hb.bits_a0), 4) as u8;
                }
            }
        }
        // `CrimeEvent_reset_timer` 0x724750: +0x28 = crime.txt investigation of the kind; the investigator +0x2C
        // stays (emulator, run 35 H: the event keeps naming the retired leader)
        let inv = w.tables.crimes.get(usize::from(kind)).map_or(0, |c| c.investigation);
        if let ObjData::CrimeEvent(ed) = &mut w.obj_mut(e).data {
            ed.weeks_left = inv;
        }
        clear_link(w, d, "+0xBC");
        return false;
    }
    if timer == 0 {
        rep.dropped += 1;
        if let ObjData::CrimeEvent(ed) = &mut w.obj_mut(e).data {
            ed.weeks_left = 1;
            ed.bits_14a = ce::state::DROPPED;
        }
        return false;
    }
    true
}

static FIX_GX10: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Sets the GX10 fix (docs/BUGS.md): the leaders after a dissolved non-head leader still get their `Leader_week`
/// (`false`, the default: the original's walk ends there, see [`next_leader`]).
pub fn set_fix_gx10(on: bool) {
    FIX_GX10.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The leader the walk of [`fbi_leaders_week`] goes to after `d`, who stood at index `pos` of the list before
/// his `Leader_week`; `live` is the list now. Kept leader: the next one. Dissolved head: the new head. Dissolved
/// non-head: the original's walk ends (`None`; the cached old node's next pointer was zeroed by the free-node
/// pool, bug GX10); with `fix` it goes on with the leader that took his place (`live[pos]`).
fn next_leader(live: &[ObjId], d: ObjId, pos: usize, fix: bool) -> Option<ObjId> {
    if live.contains(&d) {
        live.get(pos + 1).copied()
    } else if pos == 0 || fix {
        live.get(pos).copied()
    } else {
        None
    }
}

/// `Leader_week` 0x580360 for every leader of the FBI list `+0xB8` (in order), then the pool agents' weekly:
///
/// 1. his weekly (civilian weekly, [`agent_weekly`]) and each squad member's;
/// 2. the escorted prisoner `+0xB8` is handed over: into the FBI custody `+0xF8` with the event `+0xBC` (added as a
///    perpetrator, 0x723A10) or, without one, the **police** event naming him (0x578A30 on game `+0x29C`; also
///    for each hood `+0x114` of a gangster / lieutenant), a report message (0x438C80) and moved to the FBI
///    building `+0x158` ([`leader_hand_over`]);
/// 3. the last queued route (`+0x78`) becomes the current one;
/// 4. no current route or not alive: **dissolved**: his weekly again, he goes into the pool, then each member
///    gets his weekly again and goes into the pool;
/// 5. route kind 0x21 (investigate): his weekly again; each member's weekly again and into the pool; the event
///    `+0xBC` ([`leader_investigate`]); still worked on (and not dropped): kept, else dissolved (pool, car deleted);
/// 6. other kinds: his weekly again, he and then the members (weekly again) into the pool, car deleted.
///
/// So every leader and member gets two weeklies. Then the pool `+0xD8` (including the people just added) gets
/// its weekly. `None` without the FBI object or the data-file tables.
pub fn fbi_leaders_week(w: &mut World) -> Option<LeadersWeek> {
    w.assets.as_ref()?;
    let fbi = w.lists.t22?;
    let map = w.place_map_shared();
    let mut rep = LeadersWeek::default();
    // 0x4F4340 starts with the FBI object's own vt `+4` (civilian part, `Civilian_set_pos`) to its HQ `+0x158`
    // (decomp l.34): it leaves and joins the HQ tile's list at the head, before the agents' weeklies (run 42 E:
    // emulated `Week_end` of a shipped save / save B, tile-list dump: the FBI object stays at the tail of its tile
    // after the building weekly's people cleanup had taken it off)
    if let Some(hq) = crate::police_car::fbi_hq(w) {
        person_set_pos(w, &map, fbi, hq);
    }
    // The walk of `+0xB8` keeps a cursor `+0xC0` (advance flag `+0xD4`): a leader taken out of the list (dissolved)
    // moves the cursor to the node before him, or, as the head, to the new head with the flag cleared (the next
    // leader is walked); Fbi_week then advances from the cached old node, whose next pointer the free-node pool
    // zeroed, so a dissolved leader that was **not** the head ends the walk and the leaders after him get no
    // `Leader_week` this week (decomp 0x4F4340 / 0x580360; run 43 Q: a shipped save week 152, emulator probes
    // 0x580360: leaders 1247, 126f, 12a1 (kept), 12a9 (dissolved), 12a3 / 12a4 not walked)
    let mut cur = w.obj(fbi).child_list("type14").first().copied();
    while let Some(d) = cur {
        let pos = w.obj(fbi).child_list("type14").iter().position(|&x| x == d).unwrap_or(0);
        leader_week(w, &map, fbi, d, &mut rep);
        let live = w.obj(fbi).child_list("type14");
        cur = next_leader(live, d, pos, FIX_GX10.load(std::sync::atomic::Ordering::Relaxed));
    }
    for a in w.obj(fbi).child_list("type13").to_vec() {
        agent_weekly(w, a, &map, &mut rep);
    }
    Some(rep)
}

/// `Leader_week` 0x580360 for one leader `d` of the FBI `fbi` (steps 1-6 of [`fbi_leaders_week`]; the pool's weekly
/// is the caller's). Emulator goldens (run 35 H, `tests/run35_fbi_leader.rs`): 21 cases on a shipped save.
pub fn leader_week(w: &mut World, map: &Map, fbi: ObjId, d: ObjId, rep: &mut LeadersWeek) {
    rep.leaders += 1;
    // 0x580360, like `Detective_week`, frees the message stack `+0xC0` (0x5148F0)
    drop_message_stack(w, d);
    agent_weekly(w, d, map, rep);
    let members = w.obj(d).child_list("members").to_vec();
    for &m in &members {
        agent_weekly(w, m, map, rep);
    }
    rep.into_custody += leader_hand_over(w, map, fbi, d);
    let dead = w.obj(d).data.life_state().unwrap_or(0) != 0;
    let kind = match &mut w.obj_mut(d).data {
        ObjData::T14(t) => {
            let t: &mut formats::save::objects::person::Type14 = t;
            // the queue +0x78: every order's flags lose bits 10-14 (& 0xFFFF83FF), the last one becomes the
            // current route (the old one deleted), the queue is emptied
            if let Some(mut r) = t.base.routes.pop() {
                r.head.bits_0c[1] &= 0x83; // l.142, on every queued order (the last one stays)
                t.base.routes.clear();
                t.base.base.base.route = Some(r);
            }
            // the current route's flags & 0xFFFF83FF again and its goal list cleared (0x5631B0; goal lists are
            // not in the World): only for a living leader (0x580360 l.276 is the else branch of `route == 0 ||
            // +0x24 & 0x38000000`, as the detective's 0x7425E0): a dead leader without a queue keeps his phase
            // bits (run 52 c, decompile). Run 53 b (emulator, tests/run35_fbi_leader.rs `dead_leader_matches_the_original`):
            // not reachable from Leader_week's start: the leader's own weekly (0x5D1EC0, `agent_weekly` above) has
            // already cleared his life state, so a killed leader (life 1 / 2) is alive here, his phase bits are
            // cleared and he stays (the original agrees)
            if let Some(r) = t.base.base.base.route.as_mut() {
                if !dead {
                    r.head.bits_0c[1] &= 0x83;
                }
            }
            t.base.base.base.route.as_ref().map(|r| r.head.f_10)
        }
        _ => None,
    };
    agent_weekly(w, d, map, rep);
    match if dead { None } else { kind } {
        // no route or not alive: he and then the members (weekly again) into the pool; the car is not deleted
        None => {
            leader_to_pool(w, fbi, d, LeaderCar::Keep);
            for &m in &members {
                agent_weekly(w, m, map, rep);
                member_to_pool(w, fbi, m);
            }
        }
        Some(0x21) => {
            // Members first, then the investigation; a dissolved leader joins the pool after them.
            for &m in &members {
                agent_weekly(w, m, map, rep);
                member_to_pool(w, fbi, m);
            }
            let keep = match link_of(w, d, "+0xBC") {
                Some(e) => leader_investigate(w, fbi, d, e, map, rep),
                None => false,
            };
            if keep {
                rep.kept += 1;
                return;
            }
            leader_to_pool(w, fbi, d, LeaderCar::Delete);
        }
        Some(_) => {
            // The leader joins the pool before his members.
            leader_to_pool(w, fbi, d, LeaderCar::Delete);
            for &m in &members {
                agent_weekly(w, m, map, rep);
                member_to_pool(w, fbi, m);
            }
        }
    }
    rep.dissolved += 1;
}

// ---------------------------------------------------------------------------------------------------------------
// Week-processing screen, before the gangs' turns: 0x6686C0(game), 0x4F4C60(FBI), 0x57A260(police)
// (docs/systems/weekly_stubs.md; helper "weekly2")
// ---------------------------------------------------------------------------------------------------------------

/// The per-gang byte counters of the FBI object rolled by 0x4F4C60: `+0x15E + g` last week, `+0x162 + g` this
/// week, `+0x166 + g` a countdown. Both weeks ≥ 2 → countdown 5, else it counts down to 0; then last week = this
/// week and this week = 0. Nothing counts into `+0x162` during play (run 49 b, `FieldUses.java` over every write
/// with displacement 0x162 / 0x11a): its only writers are `Type22_ctor` 0x4F3862 (0), the loaders 0x4467F0 /
/// 0x4F4DD0, `FbiHead_die` 0x4F80D0 (the FBI copy, 0x4F8577, from the old FBI's `+0x48 + 0x11A`) and this roll, so saved values
/// decay and the countdown only runs out.
/// Golden: 0x4F4C60 in the emulator (EmuCall, fabricated FBI): ([2,1,3,0], [2,2,1,5], [0,3,4,1]) →
/// ([2,2,1,5], [0;4], [5,2,3,0]).
pub fn fbi_gang_counters<const N: usize>(last: [u8; N], this: [u8; N], count: [u8; N]) -> ([u8; N], [u8; N], [u8; N]) {
    let mut c = count;
    for g in 0..N {
        if last[g] >= 2 && this[g] >= 2 {
            c[g] = 5;
        } else if c[g] != 0 {
            c[g] -= 1;
        }
    }
    (this, [0; N], c)
}

/// 0x4F4C60 (this = the FBI object): virtual `+0xFC` of every leader (list `+0xB8`, 0x587190 = the agent's
/// `Fbi_cool_down` 0x429750 on himself, then on every member of his squad `+0x94`) and of every pool agent
/// (`+0xD8`, 0x429750), then [`fbi_gang_counters`]. No RNG. Returns the number of people cooled down, or `None`
/// without an FBI object.
pub fn fbi_week_processing(w: &mut World) -> Option<u32> {
    use crate::patrol::{fbi, officer};
    let f = w.lists.t22?;
    let mut people = Vec::new();
    for d in w.obj(f).child_list("type14").to_vec() {
        people.push(d);
        people.extend(w.obj(d).child_list("members").iter().copied());
    }
    people.extend(w.obj(f).child_list("type13").iter().copied());
    for &p in &people {
        let v = officer::bits_90(w, p);
        officer::set_bits_90(w, p, fbi::cool_down(v));
        crate::gang_bits::fbi_cool_down(w, p);
    }
    if let ObjData::T22(t) = &mut w.obj_mut(f).data {
        let (a, b, c) = fbi_gang_counters(t.f_15e.bytes(), t.f_162.bytes(), t.f_166.bytes());
        t.f_15e = crate::gang_slots::GangBytes(a);
        t.f_162 = crate::gang_slots::GangBytes(b);
        t.f_166 = crate::gang_slots::GangBytes(c);
    }
    Some(people.len() as u32)
}

/// 0x57A260 (this = the police object): for every detective of the five lists `+0x118..+0x198` and every pool
/// policeman `+0x1B8`, `GoalList_clear` 0x5631B0 on the goal list `+0x54` of each route queued in his order
/// queue `+0x78` (`OrderQueue_first` 0x5691E0, next `+0x68`): the queued routes stay, their steps are freed.
/// The current route `+0x54` of the person is not touched; squad members are not visited. No RNG. Returns the
/// number of steps cleared, or `None` without a police object. (Disassembly 0x57A260..0x57A31A.)
pub fn police_week_processing(w: &mut World) -> Option<u32> {
    let p = w.lists.t21?;
    let mut people: Vec<ObjId> = DETECTIVE_LISTS.iter().flat_map(|l| w.obj(p).child_list(l).to_vec()).collect();
    people.extend(w.obj(p).child_list("type11").iter().copied());
    let mut n = 0;
    for id in people {
        let routes = match &mut w.obj_mut(id).data {
            ObjData::T11(t) => &mut t.routes,
            ObjData::T12(t) => &mut t.base.routes,
            _ => continue,
        };
        for r in routes.iter_mut() {
            n += r.steps.len() as u32;
            r.steps.clear();
        }
    }
    Some(n)
}

/// 0x6686C0 (this = the game): the text records of game list `+0x25EC` (chunk 15's texts, the news phrases keyed
/// `x << 16 | y`) are kept, in order, only where a court case's event (`+0x6F20`), a police crime event (`+0xF8`)
/// or an FBI crime event (`+0x138`) lies; the others are freed. Court cases find their event by id in those two
/// lists, so the event positions are enough. Positions are marked in a map-sized bit grid (`BitGrid` 0x406F00,
/// `+0x2D0` × `+0x2D4`); an event off the map marks nothing: decided run 48 b, `BitGrid_set` 0x411E80 and
/// `BitGrid_test` 0x411D30 both need `0 <= x < width` and `0 <= y < height` (before, only x / y < 0 were tested; a
/// record off the grid is then always dropped).
/// No RNG. Returns (records before, after). Golden: 0x6686C0 in the emulator (EmuCall, fabricated game with one
/// police and one FBI event and three records): the record without an event is dropped, the order is kept.
pub fn prune_event_texts(w: &mut World) -> (usize, usize) {
    let mut keys = std::collections::HashSet::new();
    let (mw, mh) = (w.game.city.blocks_w as i32 * 5, w.game.city.blocks_h as i32 * 5);
    for owner in [w.lists.t21, w.lists.t22].into_iter().flatten() {
        for &e in w.obj(owner).child_list("events") {
            if let ObjData::CrimeEvent(ev) = &w.obj(e).data {
                let (x, y) = (i32::from(ev.pos.x), i32::from(ev.pos.y));
                if (0..mw).contains(&x) && (0..mh).contains(&y) {
                    keys.insert(((ev.pos.x as u32) << 16) | ev.pos.y as u32);
                }
            }
        }
    }
    let before = w.values.texts.len();
    w.values.texts.retain(|t| keys.contains(&t.f_0));
    (before, w.values.texts.len())
}

/// The mayor's weekly (game `+0x2A4`, type 0x20; virtual `+0x50` of its Civilian part = 0x4C32F0), `Week_end`
/// step 17. On the mayor: `Civilian_set_pos` 0x5D1E50 to his own position (refreshes `+0x6C` from the tile and
/// puts him at the head of his tile's entity list, unless his life state is 3), life state `+0x24 & 0x38000000` = 0,
/// sprite `+0x11` = 2, `+0x0E` = `+0x10` = 0, animation `+0x59` = 0x48A750(`+0x58`, 2); the week counter
/// `+0x70` (object `+0xB8`) += 1 and past 21 back to 0 with the election start 0x4BCD00 (game `+0x2554`, **not
/// ported**: returned as `true`). Then the police (game `+0x29C`) and every judge (game list `+0xE4`) move 1/10
/// towards the mayor's hostility: `Actor_hostility_add` 0x5A2B10 of `(mayor − them) / 10` (C division) per gang.
/// No RNG. `None` without a mayor. Golden: 0x4C32F0 in the emulator (EmuCall, fabricated mayor / police / judge,
/// test `mayor_week_golden`).
pub fn mayor_week(w: &mut World) -> Option<bool> {
    mayor_week_with(w, &mut |_| {})
}

/// [`mayor_week`] with the election start: `start` runs when the counter passes 21, **before** the police and
/// judge pull, as in 0x4C32F0 (0x4BCD00 is called right after the counter reset), so a judge the start creates is
/// pulled too (run 50 c: emulator week end of `save A` with the counter at 21, `tests/run50c_withdraw.rs`).
pub fn mayor_week_with(w: &mut World, start: &mut dyn FnMut(&mut World)) -> Option<bool> {
    let m = w.lists.t20?;
    // Virtual +4 `Civilian_set_pos` 0x5D1E50 to his own position `+4` (run 29): not in life state 3 (tested before
    // the life state is cleared below); off the map only `+0x6C` = 0x36; on the map `+0x6C` = the street kind of a
    // street tile or 0x29, and `Entity_set_pos` 0x7125C0 leaves the tile's entity list (slot +0x34) and joins it
    // again at the head (slot +0x30), so the mayor ends up first on his tile.
    let (life, pos) = match &w.obj(m).data {
        ObjData::T20(t) => (t.base.base.base.bits_24b, (t.base.base.base.base.pos.x, t.base.base.base.base.pos.y)),
        _ => return None,
    };
    if life != 3 {
        let map = w.place_map_shared();
        let tile = map.tile(pos.0.into(), pos.1.into()).map(|t| if t.kind == 0 { t.street_kind } else { 0x29 });
        if let ObjData::T20(t) = &mut w.obj_mut(m).data {
            t.base.street_kind = tile.unwrap_or(0x36);
        }
        if tile.is_some() {
            w.place_on_map(m);
        }
    }
    let actions = w.tables.actions.clone();
    let (host, election) = match &mut w.obj_mut(m).data {
        ObjData::T20(t) => {
            // +0x11 = 2, +0x59 = Sprite_anim_index 0x48A750(+0x58, 2) (as `objects_week::week_anim`)
            crate::objects_week::week_anim(&mut t.base, &actions);
            let a = &mut t.base.base.base;
            a.bits_24b = 0;
            a.base.f_0e = 0;
            a.base.f_10 = 0;
            a.base.f_11 = 2;
            t.f_b8 = t.f_b8.wrapping_add(1);
            let due = (t.f_b8 as i32) > 0x15;
            if due {
                t.f_b8 = 0;
            }
            (t.base.base.base.hostility, due)
        }
        _ => return None,
    };
    if election {
        start(w);
    }
    let mut people: Vec<ObjId> = w.lists.t21.into_iter().collect();
    people.extend(w.lists.t15.iter().copied());
    let nb = w.gang_bytes();
    for p in people {
        let a = match &mut w.obj_mut(p).data {
            ObjData::T21(t) => &mut t.base.base.base,
            ObjData::T15(t) => &mut t.base.base.base,
            _ => continue,
        };
        let b = &mut a.hostility;
        for g in 0..nb {
            let d = (i32::from(host[g]) - i32::from(b[g])) / 10;
            b[g] = (i32::from(b[g]) + d).clamp(0, 255) as u8;
        }
    }
    Some(election)
}

// ---------------------------------------------------------------------------------------------------------------
// The first steps of the police weekly 0x56D5E0 (helper "weekly3", run 8): the hostility drift and the police
// car deletion, and the dead-entry drop of the kind-3 / 8 tile lists (step 6). docs/systems/police_fbi.md.
// ---------------------------------------------------------------------------------------------------------------

/// The people of the police force in the order of the iterator 0x573BA0 / 0x573CA0 / 0x573EC0 (`this` = the
/// police object, state `+0xEF0` / `+0xEF4`): every detective of the five lists `+0x118..+0x198`, each followed by
/// the members of his squad `+0x98`, then every policeman of the pool `+0x1B8`.
pub fn force_people(w: &World) -> Vec<ObjId> {
    let Some(p) = w.lists.t21 else { return Vec::new() };
    let mut out = Vec::new();
    for l in DETECTIVE_LISTS {
        for &d in w.obj(p).child_list(l) {
            out.push(d);
            out.extend(w.obj(d).child_list("members").iter().copied());
        }
    }
    out.extend(pool_with_stale(w, p));
    out
}

/// The police pool `+0x1B8` as the original holds it: the child list `type11` with the stale entries of
/// `World::police_pool_stale` put back at their places (run 50 b).
pub fn pool_with_stale(w: &World, police: ObjId) -> Vec<ObjId> {
    let mut v = w.obj(police).child_list("type11").to_vec();
    for &(i, id) in &w.police_pool_stale {
        v.insert(i.min(v.len()), id);
    }
    v
}

/// One gang's hostility after the weekly drift: `(3·own + police) / 4` (C division; both bytes).
pub fn drift_hostility(own: u8, police: u8) -> u8 {
    ((3 * i32::from(own) + i32::from(police)) / 4) as u8
}

/// Step 1 of the police weekly 0x56D5E0 (0x56D618..0x56D677): for every person of [`force_people`] and each gang
/// g < 4, `Actor_set_hostility` 0x5A2C50 (virtual `+0x68`, no clamp) of `(3·Actor_hostility(person, g) +
/// Actor_hostility(police, g)) / 4` — the police's own hostility is the civilian part's (`+0x48 + 0x18`). No RNG.
/// Returns the number of people, or `None` without the police object. Golden: 0x56D5E0 in the emulator (test
/// `police_week_start_golden`).
pub fn police_hostility_drift(w: &mut World) -> Option<u32> {
    let p = w.lists.t21?;
    // 0x56D5E0 starts with vt +4 of its civilian part (`Civilian_set_pos` 0x5D1E50) to the station `+0xEE8`: the
    // police object joins the head of the station tile's list (run 31 E, emulator tile lists `week2`, where it ends
    // last on the tile: everything the weekly places there later goes in front of it).
    let station = owner_station(w, false);
    let map = w.place_map_shared();
    person_set_pos(w, &map, p, station);
    let police = w.obj(p).data.actor()?.hostility;
    let people = force_people(w);
    let nb = w.gang_bytes();
    for &o in &people {
        if let Some(c) = civ_of(&mut w.obj_mut(o).data) {
            let a = &mut c.base.base;
            for g in 0..nb {
                a.hostility[g] = drift_hostility(a.hostility[g], police[g]);
            }
        }
    }
    Some(people.len() as u32)
}

/// Step 2 of the police weekly (0x56D679..0x56D8E3): every car of the police car pool `+0xD8` (child list
/// `vehicles`) gets virtual `+0x3C` (placed at the station `+0xEE8`), virtual `+0x34` (the vehicle weekly), its
/// passenger list `+0x28` freed, and is deleted (virtual `+8`) and unlinked. Run 10 (helper run10_fbi): the
/// placement and the vehicle weekly run first ([`crate::vehicle_week::pool_cars_week`], the same loop as the
/// FBI's [`fbi_cars_week`]). The police's own vtable `+4` on the station first is not modelled (no draws; the
/// police object stands there on the saves). Emulator golden run 35 L2 (`tests/run35_police_cars.rs`: a dead
/// investigator's car put in the pool by `Detective_die`, then `Police_week` up to the end of this loop; also one
/// `Police_tick_vehicles` with the pool car). Returns the number of cars deleted, or `None` without the police object.
pub fn delete_police_cars(w: &mut World) -> Option<u32> {
    w.lists.t21?;
    let cars = w.obj(w.lists.t21?).child_list("vehicles").to_vec();
    let at = crate::patrol::squad::station(w);
    Some(crate::vehicle_week::pool_cars_week(w, &cars, at).cars)
}

/// The FBI car list `+0x118`, the first loop of `Fbi_week` 0x4F4340 (disassembly-read, helper run10_fbi): the
/// FBI's civilian part gets vtable `+4` (`Civilian_set_pos` 0x5D1E50) on the headquarters `+0x158` (no draws; the
/// street-kind byte `+0x6C` not modelled), then every car of the list gets `Car0D_place_at` 0x5FA380 at the
/// headquarters, the car weekly 0x5FA3D0, its passenger list freed, and is deleted (vtable `+8`) and unlinked
/// ([`crate::vehicle_week::pool_cars_week`]). The list fills when a leader dies without a successor (test
/// car_pools.rs); it is empty on the shipped saves. `None` without the FBI object. Emulator golden run 35 L
/// (`tests/run35_fbi_cars.rs`: an arrest team's truck in the list, `Fbi_week` up to the end of this loop).
pub fn fbi_cars_week(w: &mut World) -> Option<crate::vehicle_week::PoolCarsWeek> {
    let f = w.lists.t22?;
    let hq = crate::police_car::fbi_hq(w)?;
    let cars = w.obj(f).child_list("vehicles").to_vec();
    Some(crate::vehicle_week::pool_cars_week(w, &cars, hq))
}

/// 0x74AF90 (fastcall, the detective; disassembly-read, helper run10_fbi; emulator golden on four detectives of
/// a shipped save, `run29_weekly::clear_orders_golden`) on one detective:
/// 1. when his order queue `+0x78` is not empty: the current order `+0x54` is deleted (vtable `+0`(1)); every
///    queued order loses its phase bits 10–14 (`+0xC &= 0xFFFF83FF`) and becomes `+0x54` in turn, so the **last**
///    queued order ends up current (`OrderQueue_first` 0x40333C / next 0x569200); it is taken out of the queue
///    (`OrderQueue_remove`) and the rest of the queue is cleared (`OrderList_clear` 0x569230);
/// 2. a current order of type `+0x10` = 0x20 (escort) is deleted (`+0x54` = 0), any other loses its goals
///    (`GoalList_clear` on order `+0x54`).
///
/// Here: the World's current route `+0x54` and queued routes `+0x78`, with their target links `+0x1C` and goal
/// links. No RNG. Returns false when `id` is no detective.
///
/// Run 34 I: an FBI leader (type 0x14) takes the FBI's copy 0x587930 (called for every leader of list `+0xB8`
/// at the end of `Fbi_week` 0x4F4340, before `Fbi_investigations`; decompile and disassembly-read): the same
/// queue step, then a current order whose type is **not** 0x21 (investigate) is deleted, an investigation loses
/// its goals.
pub fn clear_orders(w: &mut World, id: ObjId) -> bool {
    let o = w.obj_mut(id);
    let (route, queue, leader) = match &mut o.data {
        ObjData::T12(t) => (&mut t.base.base.base.route, &mut t.base.routes, false),
        ObjData::T14(t) => (&mut t.base.base.base.route, &mut t.base.routes, true),
        _ => return false,
    };
    if let Some(mut last) = queue.pop() {
        let k = queue.len() as u32;
        queue.clear();
        let f = crate::tick::people::order_flags(&last.head) & 0x83FF;
        crate::tick::people::set_order_flags(&mut last.head, f);
        *route = Some(last);
        o.links.retain(|l| l.field != "route.+0x1C" && l.field != "route.step" && !(l.field.starts_with("routes_78") && l.at[0] != k));
        for l in o.links.iter_mut() {
            if l.field == "routes_78.+0x1C" {
                l.field = "route.+0x1C";
                l.at[0] = 0;
            } else if l.field == "routes_78.step" {
                l.field = "route.step";
                l.at[0] = 0;
            }
        }
    }
    let delete = route.as_ref().is_some_and(|r| {
        if leader {
            r.head.f_10 != crate::patrol::orders::order::INVESTIGATE
        } else {
            r.head.f_10 == crate::patrol::orders::order::ESCORT
        }
    });
    if delete {
        *route = None;
        o.links.retain(|l| !l.field.starts_with("route."));
    } else if let Some(r) = route.as_mut() {
        r.steps.clear();
        o.links.retain(|l| l.field != "route.step");
    }
    true
}

/// The 0x74AF90 pass of the police weekly (0x56E4B6..0x56E720): [`clear_orders`] on every detective of the five
/// lists `+0x118..+0x198` in order, before `Police_business_guards` 0x575330. Returns the number of detectives, or
/// `None` without the police object.
pub fn clear_detective_orders(w: &mut World) -> Option<u32> {
    let p = w.lists.t21?;
    let mut n = 0;
    for list in DETECTIVE_LISTS {
        for d in w.obj(p).child_list(list).to_vec() {
            if clear_orders(w, d) {
                n += 1;
            }
        }
    }
    Some(n)
}

/// The 0x587930 pass at the end of `Fbi_week` 0x4F4340 (0x4F4BE8..0x4F4C3F, after the event loop): [`clear_orders`]
/// on every leader of the FBI list `+0xB8` in order. Returns the number of leaders, or `None` without the FBI.
pub fn clear_leader_orders(w: &mut World) -> Option<u32> {
    let f = w.lists.t22?;
    let mut n = 0;
    for d in w.obj(f).child_list("type14").to_vec() {
        if clear_orders(w, d) {
            n += 1;
        }
    }
    Some(n)
}

/// What [`fbi_investigations`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FbiInvestigations {
    /// The FBI object's byte `+4` (the FBI's skill, `rand() % 80 - 0x80` at the start of a game).
    pub b4: u8,
    /// FBI events made from the prosecution records `+0x170` (raid on the gang's boss, state 4).
    pub raids: u32,
    /// Gang accountants made wanted (`+0x84 |= 0x40`).
    pub accountants_flagged: u32,
    /// Events in states 4..7 without investigator that got leader `rand() % n` of list `+0xB8` (both walks).
    pub investigators_set: u32,
    /// Pending events whose start test passed and that got a leader ([`fbi_start_investigation`]).
    pub investigations_started: u32,
    /// The arrest teams sent to the events in state 4 ([`fbi_start_arrest_team`]).
    pub arrest_teams: Vec<ArrestTeam>,
    /// The sweep over the gangs' people ([`crate::new_city::week_tail::fbi_investigations_rest`]; its check
    /// counts are those of [`accountant_checks`]).
    pub rest: crate::new_city::week_tail::FbiRest,
    /// 0x4F6750 ([`fbi_purge`]).
    pub purge: FbiPurge,
    /// 0x4F6220 ([`accountant_checks`]).
    pub checks: AccountantChecks,
}

/// One event of the FBI list in the two walks of [`fbi_investigations`]: an event in states 4..7 without
/// investigator `+0x2C` gets leader `rand() % n` of list `+0xB8` (the walk from the nearer end finds that element;
/// one draw).
fn fbi_set_investigator(w: &mut World, fbi: ObjId, e: ObjId, rep: &mut FbiInvestigations) {
    let ObjData::CrimeEvent(d) = &w.obj(e).data else { return };
    let state = d.bits_14a;
    let n = w.obj(fbi).child_list("type14").len() as i32;
    if link_of(w, e, "+0x2C").is_none() && (4..8).contains(&state) && n > 0 {
        let r = w.rng.next() % n;
        let l = w.obj(fbi).child_list("type14")[r as usize];
        let o = w.obj_mut(e);
        o.links.retain(|x| x.field != "+0x2C");
        o.links.push(Link { field: "+0x2C", at: [0; 3], target: Ref::To(l) });
        rep.investigators_set += 1;
    }
}

/// `Fbi_investigations` 0x4F5AE0 (this = the FBI object; the last call of `Fbi_week` 0x4F4340; decompile
/// `re/notes/decomp/Fbi_investigations.c`, run 34 piece I):
/// 1. per gang 0..3 whose object (the boss) is alive and not arrested (`+0x84 & 0x80`): a prosecution record
///    `+0x170 + 8g` (type byte, evidence `i32 +4`) whose crime type has a sentence (game byte `+0x1705 + 0x20 *
///    type` = crime.txt "sentence") becomes an FBI event ([`raid_event`]); the record is zeroed and the boss gets
///    `+0x84 |= 0x40`. Then the gang's accountant `+0x488` is made wanted when `(intelligence +0x80 >> 1) + 0x96 <
///    FBI byte +4 + records * game byte +0x1BA4` (records = the positive ints of `+0xB0`,
///    `Accountant_record_count` 0x4BF160; `+0x1BA4` = crime.txt[0x25] suspicion);
/// 2. the event list `+0x138`: [`fbi_set_investigator`]; a pending event (state 1) gets the start test
///    ([`ce::fbi_starts_investigation`] with the byte `+4`; racket kinds need a gangster-run kind-2 tile, no draw)
///    and, when it passes, [`fbi_start_investigation`] (0x4F6BC0); an event in state 4 gets
///    [`fbi_start_arrest_team`] (0x4F6ED0) every week it is in state 4;
/// 3. a second walk with only [`fbi_set_investigator`];
/// 4. from 0x4F6092 the wanted sweep ([`crate::new_city::week_tail::fbi_investigations_rest`]; people by
///    `Gang_list_people` 0x6D93B0 = [`crate::tick::captive::gang_people`]), then [`fbi_purge`] (0x4F6750) and
///    [`accountant_checks`] (0x4F6220).
///
/// Emulator: `Fbi_week` on a shipped save draws 525 numbers (101 in the leaders' weekly, then here 1 + 418 sweep + 5
/// checks); test `run34_week_end`. `None` without the FBI object.
pub fn fbi_investigations(w: &mut World) -> Option<FbiInvestigations> {
    use crate::new_city::week_tail::{Runner, SweepPerson};
    let fbi = w.lists.t22?;
    // the object's byte +4 is the saved `Garage::f_4` (the FBI's skill; the civilian part starts at +0x48)
    let b4 = match &w.obj(fbi).data {
        ObjData::T22(t) => t.garage.f_4,
        _ => 0,
    };
    let mut rep = FbiInvestigations { b4, ..Default::default() };
    let tax = w.tables.crimes.get(0x25).map_or(0, |c| i32::from(c.suspicion));
    // 1.
    for g in 0..4 {
        let Some(gang) = w.gangs.get(g).map(|s| s.boss) else { continue };
        if w.is_removed(gang) || w.obj(gang).data.life_state().unwrap_or(0) != 0 {
            continue;
        }
        if w.obj(gang).data.hood_base().is_some_and(|h| h.flags & ce::flag84::ARRESTED != 0) {
            continue;
        }
        let (kind, evidence) = match &w.obj(fbi).data {
            ObjData::T22(t) => (t.f_170[8 * g], i32::from_le_bytes(t.f_170[8 * g + 4..8 * g + 8].try_into().unwrap())),
            _ => (0, 0),
        };
        if w.tables.crimes.get(usize::from(kind)).is_some_and(|c| c.sentence != 0) {
            raid_event(w, fbi, gang, kind, evidence);
            if let ObjData::T22(t) = &mut w.obj_mut(fbi).data {
                // 0x4F5C62..0x4F5C65 clears the kind and weight only.
                // The three intervening bytes survive in the saved record.
                t.f_170[8 * g] = 0;
                t.f_170[8 * g + 4..8 * g + 8].fill(0);
            }
            if let Some(h) = hood_base_mut(&mut w.obj_mut(gang).data) {
                h.flags |= ce::flag84::WANTED;
            }
            rep.raids += 1;
        }
        if let Some(acc) = w.obj(gang).child_list("t1a").first().copied() {
            if let ObjData::T1A(a) = &w.obj(acc).data {
                let records = a.tax_cut_history.chunks(4).filter(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]) > 0).count() as i32;
                if i32::from(a.base.intelligence >> 1) + 0x96 < i32::from(b4) + records * tax {
                    if let Some(h) = hood_base_mut(&mut w.obj_mut(acc).data) {
                        h.flags |= ce::flag84::WANTED;
                    }
                    rep.accountants_flagged += 1;
                }
            }
        }
    }
    // 2. and 3.
    let map = w.place_map_shared();
    for pass in 0..2 {
        for e in w.obj(fbi).child_list("events").to_vec() {
            fbi_set_investigator(w, fbi, e, &mut rep);
            if pass == 1 {
                continue;
            }
            let ObjData::CrimeEvent(d) = &w.obj(e).data else { continue };
            let (state, kind, evidence, x, y) = (d.bits_14a, d.crime_type, d.evidence as i32, d.pos.x, d.pos.y);
            if state == ce::state::PENDING {
                let racket = fbi_racket(w, fbi, &map, kind, x, y);
                let mut rng = w.rng;
                let starts = ce::fbi_starts_investigation(kind, b4, evidence, racket, &mut rng);
                w.rng = rng;
                if starts && fbi_start_investigation(w, fbi, e).is_some() {
                    rep.investigations_started += 1;
                }
            } else if state == ce::state::SOLVED {
                if let Some(t) = fbi_start_arrest_team(w, &map, fbi, e) {
                    rep.arrest_teams.push(t);
                }
            }
        }
    }
    // 4.
    let mut people: [Vec<ObjId>; 4] = Default::default();
    let mut sweep: [Vec<SweepPerson>; 4] = Default::default();
    for g in 0..4 {
        let Some(gang) = w.gangs.get(g).map(|s| s.boss) else { continue };
        if w.is_removed(gang) {
            continue;
        }
        for p in crate::tick::captive::gang_people(w, gang) {
            if let Some(h) = w.obj(p).data.hood_base() {
                sweep[g].push(SweepPerson { a0: u32::from(h.bits_a0), suspicion: h.suspicion as i16, f84: h.flags });
                people[g].push(p);
            }
        }
    }
    // the sweep only (the checks come after 0x4F6750, below)
    let runners: [Vec<Runner>; 4] = Default::default();
    let mut rng = w.rng;
    rep.rest = crate::new_city::week_tail::fbi_investigations_rest(&mut rng, b4, &mut sweep, &runners, [false; 4]);
    w.rng = rng;
    for g in 0..4 {
        for (k, &p) in people[g].iter().enumerate() {
            if let Some(h) = hood_base_mut(&mut w.obj_mut(p).data) {
                h.flags = sweep[g][k].f84;
            }
        }
    }
    rep.purge = fbi_purge(w, fbi, b4);
    rep.checks = accountant_checks(w, fbi, b4, &map);
    rep.rest.accountant_checks = rep.checks.checks;
    rep.rest.accountant_hits = rep.checks.hits;
    Some(rep)
}

/// What [`fbi_purge`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FbiPurge {
    /// The flag `+0x16C` was clear: the police force people on any gang's payroll were counted (`Some(n)`); the
    /// flag is set when `n > 100`.
    pub counted: Option<u32>,
    /// The flag was set (cleared now): the bribed people taken out, in order.
    pub removed: Vec<ObjId>,
}

/// `Fbi_purge` 0x4F6750 (this = the FBI; called by [`fbi_investigations`] between the wanted sweep and the
/// accountant checks), two weeks of a cycle on the FBI flag `+0x16C` (saved, `Type22::f_16c`):
/// - flag clear: the police force people ([`force_people`], iterator 0x573BA0) on the payroll of any gang 0..3
///   (`Detective_on_payroll` 0x51B2C0: `+0x90` bit g) are counted; more than 100 sets the flag. No draws.
/// - flag set: it is cleared, then for each gang 0..3 (game `+0x1FC + 4g`) with a lawyer (`+0x48C`):
///   `n = FBI byte +4 * |bribe list +0xCC| >> 9` times, entry `rand() % |list|` (the walk from the nearer end) names a
///   person (`+4`): `Lawyer_cancel_bribe` 0x75D6E0 (the first entry naming him removed, his hostility to the gang
///   `+= 3 *` itself through vt `+0x6C`, clamped to 255, payroll bit g cleared by 0x51B390), the police force
///   loses him ([`police_force_remove`], 0x574530) and he is taken out with his vtable `+8`
///   ([`crate::actions::retire`]). One draw per person.
///
/// An entry without a person would make the original read address 4 (here the walk of that gang stops); not
/// reachable in play (run 49 b3, as [`crate::gang_ai_handlers9::lawyer_upkeep_world`]): the only adder
/// `Lawyer_add_bribe` 0x75D3B0 stores a live person, `T1B_week_fix_refs` 0x761170 drops a record whose successor
/// lookup fails, and only `Hood1B_load_refs` 0x75D0F0 on a broken save could leave NULL. The payroll bit is cleared
/// for types 0x11..0x14 only, the only types ever bribed (run 49 c: targets come from the police search 0x7607C0).
pub fn fbi_purge(w: &mut World, fbi: ObjId, b4: u8) -> FbiPurge {
    let mut rep = FbiPurge::default();
    let flag = match &w.obj(fbi).data {
        ObjData::T22(t) => t.f_16c,
        _ => return rep,
    };
    if flag == 0 {
        let n = force_people(w).into_iter().filter(|&p| crate::patrol::officer::bits_90(w, p) & 0xF != 0).count() as u32;
        if n > 100 {
            if let ObjData::T22(t) = &mut w.obj_mut(fbi).data {
                t.f_16c = 1;
            }
        }
        rep.counted = Some(n);
        return rep;
    }
    if let ObjData::T22(t) = &mut w.obj_mut(fbi).data {
        t.f_16c = 0;
    }
    for g in 0..4u8 {
        let Some(&lawyer) = w.gangs.get(usize::from(g)).and_then(|s| w.obj(s.boss).child_list("t1b").first()) else { continue };
        let count = crate::resources::bribes(w, lawyer).len() as i32;
        let n = (i32::from(b4) * count) >> 9;
        for _ in 0..n {
            let list = crate::resources::bribes(w, lawyer);
            if list.is_empty() {
                break;
            }
            let k = (w.rng.next() % list.len() as i32) as usize;
            let Some(p) = list[k].target else { break };
            crate::resources::cancel_bribe_of(w, lawyer, p);
            police_force_remove(w, p);
            crate::actions::retire(w, p);
            rep.removed.push(p);
        }
    }
    rep
}

/// 0x574530 (this = the police, the person): the police force loses `p`. The detective lists `+0x118 .. +0x198`
/// are walked in order: a detective who is `p` leaves his list (0x57E590) after every member of his squad `+0x98`
/// went back to the pool `+0x1B8` (out of the squad, `+0x88` = 0, 0x45CC70 unique at the tail; for list `+0x158`
/// also 0x51B520: his `+0x90` bits 4..7 cleared); a squad member who is `p` only leaves the squad (`+0x88` = 0).
/// Then the pool (out of it). Returns whether he was found. No draws.
pub fn police_force_remove(w: &mut World, p: ObjId) -> bool {
    let Some(police) = w.lists.t21 else { return false };
    for (li, list) in DETECTIVE_LISTS.iter().enumerate() {
        for d in w.obj(police).child_list(list).to_vec() {
            if d == p {
                if li == 2 {
                    let b = crate::patrol::officer::bits_90(w, d) & !0xF0;
                    crate::patrol::officer::set_bits_90(w, d, b);
                }
                for m in w.obj(d).child_list("members").to_vec() {
                    clear_link(w, m, "+0x88");
                    move_child(w, m, police, "type11");
                }
                child_list_mut(w, police, list).retain(|&x| x != d);
                return true;
            }
            if w.obj(d).child_list("members").contains(&p) {
                child_list_mut(w, d, "members").retain(|&x| x != p);
                clear_link(w, p, "+0x88");
                return true;
            }
        }
    }
    if w.obj(police).child_list("type11").contains(&p) {
        child_list_mut(w, police, "type11").retain(|&x| x != p);
        return true;
    }
    false
}

/// One legal business of a gang's list `+0x1DC` as the accountant check reads it (the tile's own record:
/// type `+0x44`, stocks `+0x64` liquor / `+0x66` stolen / `+0x68` counterfeit in hundredths; the economy record of
/// its type: goods flags `+0x4E..+0x50`, capacity `+0x4C`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CheckedBusiness {
    pub flags: [bool; 3],
    pub stock: [u16; 3],
    pub capacity: u8,
}

impl CheckedBusiness {
    fn crates(v: u16) -> u32 {
        (u32::from(v) + 99) / 100
    }

    /// `0x628580 + 0x628840 + 0x628B10`: the goods in stock (hundredths) of the kinds the type deals in.
    pub fn goods(&self) -> i32 {
        (0..3).filter(|&i| self.flags[i]).map(|i| i32::from(self.stock[i])).sum()
    }

    /// `0x628650 + 0x628910 + 0x628BD0`: the room left, in hundredths (unsigned arithmetic, as `i32`):
    /// liquor `(cap * 10 - crates(liquor) - [stolen] crates(stolen)) * 100`, stolen `cap * 1000 - stolen -
    /// [liquor] 100 * crates(liquor)`, counterfeit `cap * 100 - counterfeit` (each only when the type deals in it).
    pub fn room(&self) -> i32 {
        let cap = u32::from(self.capacity);
        let [l, s, c] = self.stock;
        let mut r = 0u32;
        if self.flags[0] {
            let mut u = Self::crates(l);
            if self.flags[1] {
                u = u.wrapping_add(Self::crates(s));
            }
            r = r.wrapping_add((cap * 10).wrapping_sub(u).wrapping_mul(100));
        }
        if self.flags[1] {
            let u = if self.flags[0] { u32::from(s) + Self::crates(l) * 100 } else { u32::from(s) };
            r = r.wrapping_add((cap * 1000).wrapping_sub(u));
        }
        if self.flags[2] {
            r = r.wrapping_add((cap * 100).wrapping_sub(u32::from(c)));
        }
        r as i32
    }

    /// The check's draw: `10 < rand() % 10 + 10 * goods / (goods + room)` (a zero sum counts as 1; C division).
    pub fn hit(&self, rng: &mut GameRng) -> bool {
        let a = self.goods();
        let mut d = a.wrapping_add(self.room());
        if d == 0 {
            d = 1;
        }
        let r = rng.next() % 10;
        10 < r + a.wrapping_mul(10).wrapping_div(d)
    }

    /// 0x628A90: counterfeit crates when the type deals in counterfeit.
    pub fn counterfeit_crates(&self) -> u32 {
        if self.flags[2] {
            Self::crates(self.stock[2])
        } else {
            0
        }
    }

    /// 0x6287C0: stolen-goods crates when the type deals in stolen goods.
    pub fn stolen_crates(&self) -> u32 {
        if self.flags[1] {
            Self::crates(self.stock[1])
        } else {
            0
        }
    }
}

fn checked_business(w: &World, x: i16, y: i16) -> Option<CheckedBusiness> {
    let k3 = match &tile(w, x.into(), y.into())?.body {
        TileBody::Kind3 { k3, .. } | TileBody::Kind9 { k3, .. } | TileBody::Kind5 { k3, .. } => *k3,
        _ => return None,
    };
    let rec = w.game.economy.businesses.get(usize::from(k3.b_44))?;
    Some(CheckedBusiness {
        flags: [rec.b_4e[0] != 0, rec.b_4e[1] != 0, rec.b_4e[2] != 0],
        stock: k3.w_64,
        capacity: rec.b_3c[0x10],
    })
}

/// What [`accountant_checks`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountantChecks {
    pub checks: u32,
    pub hits: u32,
    /// The businesses raided for counterfeit (event 0x3B) and stolen goods (event 0x3C), in raid order, with the
    /// new FBI event of each.
    pub counterfeit: Vec<((i16, i16), ObjId)>,
    pub stolen: Vec<((i16, i16), ObjId)>,
}

/// `Fbi_accountant_checks` 0x4F6220 (this = the FBI, `b4` its byte `+4`; the last step of [`fbi_investigations`]):
/// for each gang 0..3 in play (game `+0x20C + g`), each legal business of its list `+0x1DC` whose controller (tile vt
/// `+0xA8`) is a gangster (type 0x1C) with `+0xAF + +0xB0 + +0xB5 + 0x3F < b4` gets one draw
/// ([`CheckedBusiness::hit`]). A hit puts the business into list A when it holds counterfeit crates (0x628A90 > 0)
/// and into list B when it holds stolen-goods crates (0x6287C0 > 0) (0x434F60, unique at the tail). Both lists are
/// sorted (`List_sort` 0x4FA550 = [`crate::succession::list_sort`], comparator 0x4F66E0: the controllers' skill sums,
/// the larger first; draws with two or more), then for each business of A, then of B: a new FBI event
/// (`CrimeEvent_new` 0x722DF0 with kind 0x3B for A, 0x3C for B; `+0x20` = 1; appended to the FBI's events by
/// 0x435860), the controller its perpetrator (0x723A10), x / y = the tile's bytes `+4` / `+5` (the sub-tile stays
/// the constructor's), and [`fbi_start_arrest_team`] on it. Ghidra's decompile drops this second half as
/// "unreachable"; the disassembly 0x4F648D..0x4F6674 has it.
///
/// Entries are kind-3 tiles only (run 49 b4): the appenders are the buy / build finishes (0x4CCB80, 0x4CD41A, both
/// kind 3) and 0x4B0C40 (0x4B0DD2) only re-appends the list's own entries in a rotated order; a release
/// (`TileKind3_release` 0x6277B0, vt `+0xF0`) unlinks the tile before it goes. A business without a controller
/// fails the 0x1C test before any draw in both, so [`checked_business`] returning `None` is not met in play.
pub fn accountant_checks(w: &mut World, fbi: ObjId, b4: u8, map: &Map) -> AccountantChecks {
    let mut rep = AccountantChecks::default();
    let mut anchors = crate::tick::tile_virtuals::LazyAnchors::new(Some(map));
    let skill = |w: &World, c: Option<ObjId>| -> Option<u32> {
        match c.map(|c| &w.obj(c).data) {
            Some(ObjData::T1C(t)) => {
                let s = &t.base.skills;
                Some(u32::from(s[3]) + u32::from(s[4]) + u32::from(s[9]) + 0x3F)
            }
            _ => None,
        }
    };
    let mut a: Vec<(i16, i16)> = Vec::new();
    let mut b: Vec<(i16, i16)> = Vec::new();
    for g in 0..4 {
        if w.gangs.get(g).is_none() || !crate::week::gang_alive(w, g) {
            continue;
        }
        for [x, y] in w.gangs[g].tiles.tiles_1dc.clone() {
            let (x, y) = (x as i16, y as i16);
            let c = anchors.controller(w, x, y);
            let Some(s) = skill(w, c) else { continue };
            if s >= u32::from(b4) {
                continue;
            }
            let Some(bus) = checked_business(w, x, y) else { continue };
            rep.checks += 1;
            if !bus.hit(&mut w.rng) {
                continue;
            }
            rep.hits += 1;
            if bus.counterfeit_crates() > 0 && !a.contains(&(x, y)) {
                a.push((x, y));
            }
            if bus.stolen_crates() > 0 && !b.contains(&(x, y)) {
                b.push((x, y));
            }
        }
    }
    let sums: std::collections::HashMap<(i16, i16), u32> = a
        .iter()
        .chain(&b)
        .map(|&(x, y)| ((x, y), skill(w, anchors.controller(w, x, y)).unwrap_or(0)))
        .collect();
    let mut cmp = |p: &(i16, i16), n: &(i16, i16)| -> i32 {
        let (sp, sn) = (sums[p], sums[n]);
        if sn < sp {
            -1
        } else {
            i32::from(sp < sn)
        }
    };
    let mut rng = w.rng;
    let a = crate::succession::list_sort(a, &mut cmp, &mut rng);
    let b = crate::succession::list_sort(b, &mut cmp, &mut rng);
    w.rng = rng;
    for (list, kind) in [(a, 0x3Bu8), (b, 0x3C)] {
        for (x, y) in list {
            let c = anchors.controller(w, x, y);
            // the event's x / y are the tile's own bytes (the list entry names the tile,
            // crate::tile_controller::list_pos; they differ only after GX5, docs/BUGS.md)
            let (ex, ey) = tile(w, x.into(), y.into()).map_or((x, y), |t| ((t.base.b_4 as i16), (t.base.b_5 as i16)));
            let e = business_event(w, fbi, kind, ex, ey, c);
            fbi_start_arrest_team(w, map, fbi, e);
            if kind == 0x3B {
                rep.counterfeit.push(((x, y), e));
            } else {
                rep.stolen.push(((x, y), e));
            }
        }
    }
    rep
}

/// The FBI event of an accountant-check raid ([`accountant_checks`]): `CrimeEvent_new` 0x722DF0(kind) (state 1,
/// age 2, room 0xF, timer = crime.txt investigation, the id from the global counter 0x7BFC4C as in
/// [`tax_evasion_event`], position `Pos_ctor` with sub-tile 0x30 / 0x30), owner FBI, appended to the FBI's events,
/// `perp` its perpetrator, x / y = the business tile.
pub(crate) fn business_event(w: &mut World, fbi: ObjId, kind: u8, x: i16, y: i16, perp: Option<ObjId>) -> ObjId {
    // 0x4F6529 and 0x4F6616 retain both values set by 0x722DF0.
    let (suspicion, inv) = w.tables.crimes.get(usize::from(kind)).map_or((0, 0), |c| (c.suspicion, c.investigation));
    let next_id = w.event_counter;
    w.event_counter = w.event_counter.wrapping_add(1);
    let ev = formats::save::objects::person::CrimeEvent {
        pos: formats::save::objects::Pos { x, y, f_4: 0x30, f_5: 0x30 },
        crime_type: kind,
        event_id: next_id,
        bits_14a: ce::state::PENDING,
        bits_14b: 2,
        bits_14c: 0,
        evidence: u32::from(suspicion),
        weeks_left: inv,
        owner: 1,
        f_07: 0,
        room: 0xF,
    };
    let e = w.add_object(Class::CrimeEvent, ObjData::CrimeEvent(Box::new(ev)), Some((fbi, "events")));
    let l = child_list_mut(w, fbi, "events");
    if !l.contains(&e) {
        l.push(e);
    }
    if let Some(p) = perp {
        event_add_perp(w, e, p);
    }
    e
}

/// What [`fbi_start_arrest_team`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrestTeam {
    pub leader: ObjId,
    pub members: Vec<ObjId>,
    /// Hoods on the event's tile made wanted (`+0x84 |= 0x40`).
    pub flagged: Vec<ObjId>,
    /// The leader's truck (`None` without the FBI headquarters / vehicle templates).
    pub truck: Option<ObjId>,
}

/// The common start of [`fbi_start_investigation`] and [`fbi_start_arrest_team`]: with the pool `+0xD8` not empty,
/// agent `rand() % count` (the walk from the nearer end names the same agent) is copied into a new leader
/// (`Person14_ctor` 0x580100, then 0x585A80: the type 0x13 copy 0x427E60 = civilian part with the route `+0x54`
/// (0x5DC4C0), `+0x70`, `+0x73`, the queue `+0x78` (0x569660), `+0x88`, `+0x8C`, the `+0x90` nibbles; then type
/// 0x14, `+0x88` = 0 and the route deleted when it is an empty one: kind `+0x10` 0 and x `+0x14` = -1). The agent
/// leaves the pool (inlined remove by value) and is taken out with his vtable `+8`
/// ([`crate::actions::retire`]). The new object keeps the agent's game id and links (except `+0x88`), as
/// [`detective_from_policeman`]; it is not yet in the leader list `+0xB8`. Order serials: one per copied order
/// (route and queue), as [`copied_orders`]. The type-0x13 part is cloned except `+0x71` (shooting) / `+0x72`
/// (dodge), which 0x427E60 does not copy: `Person13_ctor` 0x4252E0 sets them to 0, so every leader fights with
/// shooting / dodge 0 (emulator, run 35 H: the pool agent made from a dissolved arrest-team leader has 0 / 0).
fn fbi_new_leader(w: &mut World, fbi: ObjId) -> Option<ObjId> {
    let pool = w.obj(fbi).child_list("type13").to_vec();
    if pool.is_empty() {
        return None;
    }
    let a = pool[(w.rng.next() % pool.len() as i32) as usize];
    let ObjData::T13(t) = &w.obj(a).data else { return None };
    let mut b: Type13 = (**t).clone();
    // +0x71 (shooting) / +0x72 (dodge) are not copied by 0x427E60: Person13_ctor's 0 (emulator, run 35 H)
    (b.f_71, b.f_72) = (0, 0);
    // 0x585A80 after the copy: type 0x14 (the copy 0x427E60 wrote 0x13). Run 35 L: the port kept 0x13, so the
    // truck's arrival (`Vehicle_move` case 2 lets types 0x12 / 0x14 / hoods out) never reached the leader (was GX7)
    b.base.base.base.base.kind = 0x14;
    let copied = usize::from(b.base.base.route.is_some()) + b.routes.len();
    w.order_serial = w.order_serial.wrapping_add(copied as i16);
    let empty_route = b.base.base.route.as_ref().is_some_and(|r| r.head.f_10 == 0 && r.head.pos_14.x == -1);
    if empty_route {
        b.base.base.route = None;
    }
    let links: Vec<Link> = w
        .obj(a)
        .links
        .iter()
        .filter(|l| l.field != "+0x88" && !(empty_route && l.field.starts_with("route.")))
        .cloned()
        .collect();
    child_list_mut(w, fbi, "type13").retain(|&x| x != a);
    crate::actions::retire(w, a);
    let n = w.add_object(Class::T14, ObjData::T14(Box::new(Type14 { base: b, members: Vec::new(), vehicle: None })), None);
    w.obj_mut(n).children.push(crate::world::ChildList { field: "members", ids: Vec::new() });
    w.obj_mut(n).links = links;
    drop_message_stack(w, n);
    Some(n)
}

/// An order given to an FBI leader through a template (`ReportObject_ctor` 0x566900(0, 1), then `Leader_give_order`
/// 0x582F90, the FBI copy of 0x745860): appended to his queue `+0x78`. Serials as [`template_order`].
fn leader_give_order(w: &mut World, leader: ObjId, head: formats::save::objects::person::RouteHead) {
    if let ObjData::T14(t) = &mut w.obj_mut(leader).data {
        t.base.routes.push(formats::save::objects::person::Route { head, steps: Vec::new() });
    }
}

fn put_link(links: &mut Vec<Link>, field: &'static str, to: ObjId) {
    links.retain(|l| l.field != field);
    links.push(Link { field, at: [0; 3], target: Ref::To(to) });
}

fn set_link(w: &mut World, o: ObjId, field: &'static str, to: ObjId) {
    put_link(&mut w.obj_mut(o).links, field, to);
}

/// `Fbi_start_investigation` 0x4F6BC0 (this = the FBI, argument = a pending FBI event whose start test passed in
/// [`fbi_investigations`]): a new leader ([`fbi_new_leader`]; nothing without agents, no draw) gets an
/// investigation order (template type 0x21, no order time), leader `+0xBC` = the event, event `+0x2C` = the
/// leader; the leader is added to the list `+0xB8` (0x45EA70, unique at the tail) and the event goes to state 2
/// (`+0x14 & ~0x1D | 2`). One draw. Returns the leader.
pub fn fbi_start_investigation(w: &mut World, fbi: ObjId, e: ObjId) -> Option<ObjId> {
    let l = fbi_new_leader(w, fbi)?;
    let mut serial = w.order_serial;
    let mut head = template_order(&mut serial);
    w.order_serial = serial;
    head.f_10 = crate::patrol::orders::order::INVESTIGATE;
    leader_give_order(w, l, head);
    set_link(w, l, "+0xBC", e);
    set_link(w, e, "+0x2C", l);
    move_child(w, l, fbi, "type14");
    if let ObjData::CrimeEvent(d) = &mut w.obj_mut(e).data {
        d.bits_14a = ce::state::INVESTIGATING;
    }
    Some(l)
}

/// `Fbi_start_arrest_team` 0x4F6ED0 (this = the FBI, argument = an FBI event in state 4; called for every such
/// event each week, the event itself is not changed): a new leader ([`fbi_new_leader`]) gets a raid order
/// (template type 0x15, flags `|= 0x10`, place = the event's position `+0..+5`; `Leader_give_order` 0x582F90 case
/// 0x15 sets the order time from the type, game `+0x16F8 + 0x20 * type`), `+0xBC` = the event, and joins the list
/// `+0xB8`. Then agents `rand() % count` of the pool join his squad `+0x94` (pool remove 0x4F9EE0, squad add
/// 0x45CF70, `+0x88` = the leader) while there are agents, at most 7; each pick is drawn before the count test
/// ([`crate::patrol::fbi::arrest_team`]: 1 + 1 + 7 draws with a big pool). Every hood (type 0x1A..0x1F, dead ones
/// too) on the event's tile list (0x61EF40 / 0x61EF60) is made wanted (`+0x84 |= 0x40`). Last the truck
/// ([`crate::police_car::new_fbi_truck`]). `None` with an empty pool (no draw).
pub fn fbi_start_arrest_team(w: &mut World, map: &Map, fbi: ObjId, e: ObjId) -> Option<ArrestTeam> {
    let l = fbi_new_leader(w, fbi)?;
    let ObjData::CrimeEvent(d) = &w.obj(e).data else { return None };
    let pos = d.pos.clone();
    let mut serial = w.order_serial;
    let mut head = template_order(&mut serial);
    w.order_serial = serial;
    head.f_10 = crate::patrol::orders::order::RAID;
    let f = crate::tick::people::order_flags(&head) | 0x10;
    crate::tick::people::set_order_flags(&mut head, f);
    head.pos_14 = pos.clone();
    head.f_08 = w.tables.crimes.get(usize::from(crate::patrol::orders::order::RAID)).map_or(0, |c| c.order_time as i16);
    leader_give_order(w, l, head);
    set_link(w, l, "+0xBC", e);
    move_child(w, l, fbi, "type14");
    let mut members = Vec::new();
    loop {
        let n = w.obj(fbi).child_list("type13").len();
        if n == 0 {
            break;
        }
        let r = (w.rng.next() % n as i32) as usize;
        if members.len() >= 7 {
            break;
        }
        let m = w.obj(fbi).child_list("type13")[r];
        move_child(w, m, l, "members");
        set_link(w, m, "+0x88", l);
        members.push(m);
    }
    let mut flagged = Vec::new();
    if map.tile(pos.x.into(), pos.y.into()).is_some() {
        for p in w.tile_people.at(pos.x, pos.y).to_vec() {
            if w.obj(p).data.entity().is_some_and(|en| (0x1A..0x20).contains(&en.kind)) {
                if let Some(h) = hood_base_mut(&mut w.obj_mut(p).data) {
                    h.flags |= ce::flag84::WANTED;
                    flagged.push(p);
                }
            }
        }
    }
    // 0x4F6ED0 -> 0x614E10 reads current stop flags: 0x618CD0 has already freed retired vehicles,
    // and preceding arrest teams have reserved their stops. The caller's map predates those changes.
    let vehicle_map = crate::tick::vehicle_leave::week_map(w);
    let truck = crate::police_car::new_fbi_truck(w, &vehicle_map, l);
    Some(ArrestTeam { leader: l, members, flagged, truck })
}

/// The raid event of [`fbi_investigations`] step 1: `CrimeEvent_new` 0x722DF0(kind) (state 1, age 2, room 0xF,
/// timer = crime.txt investigation; the id from the global counter 0x7BFC4C as in [`tax_evasion_event`]), owner
/// FBI (`+0x20` = 1), appended to the FBI's events (0x435860), evidence `+0x24` = the record's, the gang's boss its
/// perpetrator (0x723A10), position = the gang's `+0x2D0`, state 4 (solved), age kept.
pub fn raid_event(w: &mut World, fbi: ObjId, gang: ObjId, kind: u8, evidence: i32) -> ObjId {
    let inv = w.tables.crimes.get(usize::from(kind)).map_or(0, |c| c.investigation);
    let next_id = w.event_counter;
    w.event_counter = w.event_counter.wrapping_add(1);
    let pos = match &w.obj(gang).data {
        ObjData::Gang(gd) => gd.pos_2d0.clone(),
        _ => formats::save::objects::Pos { x: 0, y: 0, f_4: 0, f_5: 0 },
    };
    let ev = formats::save::objects::person::CrimeEvent {
        pos,
        crime_type: kind,
        event_id: next_id,
        bits_14a: ce::state::SOLVED,
        bits_14b: 2,
        bits_14c: 0,
        evidence: evidence as u32,
        weeks_left: inv,
        owner: 1,
        f_07: 0,
        room: 0xF,
    };
    let e = w.add_object(Class::CrimeEvent, ObjData::CrimeEvent(Box::new(ev)), Some((fbi, "events")));
    let l = child_list_mut(w, fbi, "events");
    if !l.contains(&e) {
        l.push(e);
    }
    event_add_perp(w, e, gang);
    e
}

/// The record lists the dead-entry drop visits: `Police_item_list` 0x579AB0 for kind 3 with types 0..0x95 and
/// kind 8 with types 0..13 (0x56DFAE..0x56E1E7). List 11 (`+0xD38`) is never selected, and list 10 (`+0xD18`,
/// types 0x83 and 0x8B) twice (harmless: the second pass finds nothing).
pub fn dead_drop_lists() -> Vec<usize> {
    let mut v: Vec<usize> = (0..0x96u8).filter_map(|t| business::item_list(3, t)).chain((0..=13u8).filter_map(|t| business::item_list(8, t))).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Step 6 of the police weekly (0x56DFAE..0x56E1E7): in every record of the [`dead_drop_lists`], each officer of
/// the record's list `+8` whose life bits `+0x24 & 0x38000000` are set is unlinked (0x57E590: the first node whose
/// object is him, into the list's free nodes); the walk goes on with the next node. The officers themselves are
/// not touched. No RNG. Returns the number of entries dropped, or `None` without the police object. Golden:
/// 0x56D5E0 in the emulator (test `police_week_start_golden`: two dead officers out of one record, one out of a
/// kind-8 record, list 11 left alone).
pub fn drop_dead_tile_entries(w: &mut World) -> Option<u32> {
    let p = w.lists.t21?;
    let lists = dead_drop_lists();
    let dead: Vec<bool> = w
        .obj(p)
        .links
        .iter()
        .map(|l| {
            l.field == "items.+8"
                && lists.contains(&(l.at[0] as usize))
                && l.target.obj().is_some_and(|o| !w.is_removed(o) && w.obj(o).data.life_state().is_some_and(|s| s != 0))
        })
        .collect();
    let n = dead.iter().filter(|&&d| d).count() as u32;
    if n == 0 {
        return Some(0);
    }
    let mut k = 0;
    let links = &mut w.obj_mut(p).links;
    links.retain(|_| {
        k += 1;
        !dead[k - 1]
    });
    // Renumber the positions inside each record's list.
    let mut next: std::collections::HashMap<(u32, u32), u32> = std::collections::HashMap::new();
    for l in links.iter_mut().filter(|l| l.field == "items.+8") {
        let j = next.entry((l.at[0], l.at[1])).or_insert(0);
        l.at[2] = *j;
        *j += 1;
    }
    Some(n)
}

/// An order given through a template (`ReportObject_ctor` 0x566900(0, 1), then 0x745860): the template takes the
/// serial `s` (global 0x79D59C, `+0`/`+2`), the order's own `Order_ctor` takes `s + 1`, and `Order_reset` 0x568810
/// copies the template's `+0`/`+2` to the order's `+4`/`+6`: the order's id is `s`, the global ends at `s + 2`.
/// Emulator (run 17, global preset 0x1234): 0x566900(0, 1) leaves `+0` = 0x12341234 and the global 0x1235;
/// 0x745860 case 0x21 with template `+0` = 0x66665555 gives order `+4` = 0x5555, `+6` = 0x6666, global + 1.
pub(crate) fn template_order(serial: &mut i16) -> formats::save::objects::person::RouteHead {
    let mut h = crate::tick::people::new_order(serial);
    *serial = serial.wrapping_add(1);
    h.g_79d59c = *serial;
    h
}

// ---------------------------------------------------------------------------------------------------------------
// Custody and the event release (run 20 piece P): the custody step of the police weekly 0x56D5E0 (list `+0xB8`)
// and the FBI weekly 0x4F4340 (list `+0xF8`), the prisoner hand-over of `Detective_week` 0x7425E0 (`+0xBC`) and
// `Leader_week` 0x580360 (`+0xB8`), and `CrimeEvent_release_all` 0x724DD0. The World keeps the custody lists as
// the escort does (`patrol::steps::escort_step`): links "+0x70" (police) / "+0xB0" (FBI, civilian-relative names)
// on the owner object, `at[0]` = list position.
// ---------------------------------------------------------------------------------------------------------------

/// The World link field of the custody list: police `+0xB8` ("+0x70"), FBI `+0xF8` ("+0xB0").
pub fn custody_field(fbi: bool) -> &'static str {
    if fbi {
        "+0xB0"
    } else {
        "+0x70"
    }
}

/// The custody list of `owner`, in list order.
pub fn custody_list(w: &World, owner: ObjId, fbi: bool) -> Vec<ObjId> {
    let f = custody_field(fbi);
    // run 35 M4: `at = [0, position, 0]`, as the loader (`ids`) and the save writer (`at[0]` = 0) have them; the
    // custody steps wrote `[position, 0, 0]` before, and the save then kept only the first prisoner (a shipped save)
    let mut v: Vec<([u32; 3], ObjId)> = w.obj(owner).links.iter().filter(|l| l.field == f).filter_map(|l| Some((l.at, l.target.obj()?))).collect();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

fn set_custody_list(w: &mut World, owner: ObjId, fbi: bool, list: &[ObjId]) {
    let f = custody_field(fbi);
    let o = w.obj_mut(owner);
    o.links.retain(|l| l.field != f);
    for (k, &p) in list.iter().enumerate() {
        o.links.push(Link { field: f, at: [0, k as u32, 0], target: Ref::To(p) });
    }
}

/// `PtrList_add_unique` 0x434960 on a custody list.
pub fn custody_add(w: &mut World, owner: ObjId, fbi: bool, p: ObjId) {
    let mut l = custody_list(w, owner, fbi);
    if !l.contains(&p) {
        l.push(p);
        set_custody_list(w, owner, fbi, &l);
    }
}

fn type_of(w: &World, o: ObjId) -> u8 {
    w.obj(o).class.type_id().unwrap_or(0)
}

/// The prisoner's current order `+0x54` deleted (vtable `+0`(1), `+0x54` = 0).
fn drop_current_route(w: &mut World, p: ObjId) {
    if let Some(c) = crate::tick::people::civ_mut(&mut w.obj_mut(p).data) {
        c.base.route = None;
    }
    w.obj_mut(p).links.retain(|l| !l.field.starts_with("route."));
}

/// A lawyer's `+0xEC` / an accountant's `+0xAC` is cleared without retiring the vehicle.
fn clear_job_link(w: &mut World, p: ObjId) {
    if matches!(type_of(w, p), 0x1A | 0x1B) {
        w.set_staff_escort_vehicle(p, None);
    }
}

/// vtable `+4` of a person (`Civilian_set_pos` 0x5D1E50 for every civilian class) on the World: [`civ_set_pos`],
/// and the tile lists follow (`Entity_set_pos` 0x7125C0).
pub(crate) fn person_set_pos(w: &mut World, map: &Map, p: ObjId, to: crate::behaviour::Pos) {
    // `Entity_set_pos` 0x7125C0 runs only on the map and not in life state 3: then at the head of the tile
    if civ_set_pos(w, map, p, to) {
        w.place_on_map(p);
    }
}

fn pos6(p: &formats::save::objects::Pos) -> crate::behaviour::Pos {
    crate::behaviour::Pos { x: p.x, y: p.y, sx: p.f_4 as i8, sy: p.f_5 as i8 }
}

/// Where a released prisoner goes: his gang's headquarters (`+0x74` gang object `+0x2D0`), else a boss (0x1E) his
/// own `+0x2D0`, else nowhere (he stays where he is).
fn release_pos(w: &World, p: ObjId) -> Option<crate::behaviour::Pos> {
    if let Some(g) = link_of(w, p, "+0x74") {
        if let ObjData::Gang(gd) = &w.obj(g).data {
            return Some(pos6(&gd.pos_2d0));
        }
        return None;
    }
    match &w.obj(p).data {
        ObjData::Gang(gd) => Some(pos6(&gd.pos_2d0)),
        _ => None,
    }
}

/// The police / FBI station position: police `+0xEE8`, FBI `+0x158`.
fn owner_station(w: &World, fbi: bool) -> crate::behaviour::Pos {
    let p = if fbi { crate::police_car::fbi_hq(w).unwrap_or(crate::path::NONE) } else { crate::patrol::squad::station(w) };
    crate::behaviour::Pos { x: p.x, y: p.y, sx: p.sx, sy: p.sy }
}

/// The event of the owner naming person `p` (`Police_event_of_person` 0x578A30 / `Fbi_event_of_person` 0x4F7FC0).
fn owner_event_of(w: &World, owner: ObjId, p: ObjId) -> Option<ObjId> {
    let id = w.obj(p).data.game_id()?;
    crate::patrol::steps::event_of_person(w, owner, id)
}

/// `CrimeEvent_add_perp` 0x723A10 on the World: appended (at most 10), room = his gang bits.
pub fn event_add_perp(w: &mut World, e: ObjId, p: ObjId) {
    let n = crate::court_week::linked(w, e, "+0x10").len();
    if n >= 10 {
        return;
    }
    let g = w.obj(p).data.hood_base().map_or(0xF, |h| h.flags & 0x1F) as u8;
    let o = w.obj_mut(e);
    o.links.push(Link { field: "+0x10", at: [n as u32, 0, 0], target: Ref::To(p) });
    if let ObjData::CrimeEvent(d) = &mut o.data {
        d.room = g;
    }
}

/// What the custody step / the investigators' hand-over did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CustodyWeek {
    /// Prisoners in the list at the start.
    pub prisoners: u32,
    /// Kept (wanted and named by an event of the owner; wanted accountants).
    pub kept: u32,
    /// Released (out of the list, 0x80 / 0x40 cleared, back at the HQ).
    pub released: u32,
    /// Tax-evasion events (0x25) made for wanted accountants with records.
    pub tax_events: u32,
}

/// The tax-evasion event 0x25 of the custody step: `CrimeEvent_new` 0x722DF0(0x25) (state 1, age 2, room 0xF,
/// timer = crime.txt investigation), `+0x20` = owner (0 police, 1 FBI), appended to the owner's events (0x435860),
/// the accountant added as perpetrator (0x723A10: room = his gang), evidence `+0x24` = records · game byte
/// `+0x1BA4` (= crime.txt[0x25] suspicion), position = his gang's HQ `+0x2D0` (6 bytes) or, without a gang,
/// `Pos_ctor` (sub-tile 0x30 / 0x30) with x / y = his home `+0x3E/+0x3F`; state word `& 0xFFFFFFE4 | 4` = state 4
/// (solved), age kept. The id: the global counter 0x7BFC4C ([`World::event_counter`], the number of events loaded
/// plus those made since; it can repeat a saved id, as in the original).
fn tax_evasion_event(w: &mut World, owner: ObjId, fbi: bool, p: ObjId, records: u32) -> ObjId {
    let crime = w.tables.crimes.get(0x25).cloned();
    let (susp, inv) = crime.map_or((0, 0), |c| (c.suspicion, c.investigation));
    // the id: the global counter 0x7BFC4C (0x722DF0 post-increments it), run 21
    let next_id = w.event_counter;
    w.event_counter = w.event_counter.wrapping_add(1);
    let pos = match link_of(w, p, "+0x74").map(|g| &w.obj(g).data) {
        Some(ObjData::Gang(gd)) => gd.pos_2d0.clone(),
        _ => {
            let a = w.obj(p).data.actor();
            let (x, y) = a.map_or((0, 0), |a| (a.f_3e.0, a.f_3f.0));
            formats::save::objects::Pos { x: (x as i16), y: (y as i16), f_4: 0x30, f_5: 0x30 }
        }
    };
    let ev = formats::save::objects::person::CrimeEvent {
        pos,
        crime_type: 0x25,
        event_id: next_id,
        bits_14a: ce::state::SOLVED,
        bits_14b: 2,
        bits_14c: 0,
        evidence: (records * u32::from(susp)) as u32,
        weeks_left: inv,
        owner: u32::from(fbi),
        f_07: 0,
        room: 0xF,
    };
    let e = w.add_object(Class::CrimeEvent, ObjData::CrimeEvent(Box::new(ev)), Some((owner, "events")));
    let l = child_list_mut(w, owner, "events");
    if !l.contains(&e) {
        l.push(e);
    }
    event_add_perp(w, e, p);
    e
}

/// The custody step of the police weekly 0x56D5E0 (police list `+0xB8`, after the detectives' weekly) and of the
/// FBI weekly 0x4F4340 (FBI list `+0xF8`, after the leaders' and the pool's weekly), both before the events
/// (decompiles of 0x56D5E0 and 0x4F4340: the two loops are the same but for the owner flag and the station). For
/// every prisoner, in list order:
/// 1. his current order `+0x54` is deleted; a lawyer's `+0xEC` / an accountant's `+0xAC` are cleared;
/// 2. an accountant (0x1A): not wanted (`+0x84 & 0x40` = 0): `+0x84 &= ~0x80`, back at his gang's HQ (no gang: he
///    stays where he is) and **released**; wanted: with records (`Accountant_has_records` 0x4BF140: one of the 16
///    ints `+0xB0` > 0) a new tax-evasion event ([`tax_evasion_event`], **every week** while he is held) and he is
///    moved to the station; with or without records he **stays**;
/// 3. anyone else: not wanted: `&= ~0x80`, back at his gang's HQ (a boss 0x1E without a gang: his own `+0x2D0`)
///    and released; wanted and named by an event of the owner (0x578A30 / 0x4F7FC0): moved to the station, stays;
///    wanted and not named: `&= ~0x40`, `&= ~0x80`, back at the HQ, released.
///
/// No draws. `None` without the owner object.
pub fn custody_week(w: &mut World, fbi: bool) -> Option<CustodyWeek> {
    let owner = if fbi { w.lists.t22? } else { w.lists.t21? };
    let map = w.place_map_shared();
    let station = owner_station(w, fbi);
    let mut rep = CustodyWeek::default();
    let list = custody_list(w, owner, fbi);
    let mut keep: Vec<ObjId> = Vec::new();
    for p in list {
        rep.prisoners += 1;
        drop_current_route(w, p);
        clear_job_link(w, p);
        let t = type_of(w, p);
        let f84 = w.obj(p).data.hood_base().map_or(0, |h| h.flags);
        let wanted = f84 & ce::flag84::WANTED != 0;
        let release = |w: &mut World, clear: u32| {
            if let Some(f) = crate::court_week::hood_flags_mut(&mut w.obj_mut(p).data) {
                *f &= !clear;
            }
            if let Some(to) = release_pos(w, p) {
                person_set_pos(w, &map, p, to);
            }
        };
        if t == 0x1A {
            if !wanted {
                release(w, ce::flag84::ARRESTED);
                rep.released += 1;
                continue;
            }
            let records = match &w.obj(p).data {
                ObjData::T1A(a) => a.tax_cut_history.chunks(4).filter(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]) > 0).count() as u32,
                _ => 0,
            };
            if records > 0 {
                tax_evasion_event(w, owner, fbi, p, records);
                rep.tax_events += 1;
                person_set_pos(w, &map, p, station);
            }
            keep.push(p);
            rep.kept += 1;
            continue;
        }
        if wanted {
            if owner_event_of(w, owner, p).is_some() {
                person_set_pos(w, &map, p, station);
                keep.push(p);
                rep.kept += 1;
                continue;
            }
            release(w, ce::flag84::WANTED | ce::flag84::ARRESTED);
        } else {
            release(w, ce::flag84::ARRESTED);
        }
        rep.released += 1;
    }
    set_custody_list(w, owner, fbi, &keep);
    Some(rep)
}

/// One person handed into custody by an investigator: `PtrList_add_unique` 0x434960, the report entry 0x438C80
/// (kind 9, [`crate::patrol::steps::add_custody_report`]), vtable `+4` to the station (police `+0xEE8`, FBI
/// `+0x158`).
fn take_into_custody(w: &mut World, map: &Map, owner: ObjId, fbi: bool, p: ObjId, ev: ObjId) {
    custody_add(w, owner, fbi, p);
    if let Some(id) = w.obj(p).data.game_id() {
        crate::patrol::steps::add_custody_report(w, id, Some(ev));
    }
    let to = owner_station(w, fbi);
    person_set_pos(w, map, p, to);
}

/// The prisoner hand-over at the start of `Detective_week` 0x7425E0 (decompile l.42-88; disassembly 0x742661..:
/// the list is the detective's police `+0x8C` + 0xB8): the prisoner's current order `+0x54` deleted; a gangster /
/// lieutenant (0x1C / 0x1F): each of his hoods `+0x114` named by a police event (0x578A30) goes into custody
/// (report, to the station `+0xEE8`), then he himself the same way; anyone else: lawyer `+0xEC` / accountant
/// `+0xAC` cleared, into custody when named by a police event. People not named stay where they are (still flagged
/// arrested). `+0xBC` = 0. Returns how many went into custody.
pub fn detective_hand_over(w: &mut World, map: &Map, police: ObjId, d: ObjId) -> u32 {
    let Some(p) = link_of(w, d, "+0xBC") else { return 0 };
    drop_current_route(w, p);
    let mut people = Vec::new();
    let t = type_of(w, p);
    if t == 0x1C || t == 0x1F {
        people.extend(w.obj(p).child_list("hoods").to_vec());
    } else {
        clear_job_link(w, p);
    }
    people.push(p);
    let mut n = 0;
    for q in people {
        if let Some(ev) = owner_event_of(w, police, q) {
            take_into_custody(w, map, police, false, q, ev);
            n += 1;
        }
    }
    clear_link(w, d, "+0xBC");
    n
}

/// The prisoner hand-over of `Leader_week` 0x580360 (decompile l.62-130): the prisoner's current order `+0x54`
/// deleted; a gangster / lieutenant's hoods `+0x114` first: with the leader's event `+0xBC` each goes into the FBI
/// custody and is added to that event as perpetrator (0x723A10); without one only those named by a **police**
/// event (0x578A30 on game `+0x29C`, bug GX2) go in. Then the prisoner himself the same way. Anyone else first
/// loses `+0xEC` / `+0xAC`. Each one taken in gets the report entry 0x438C80 and is moved to the FBI building
/// `+0x158`. `+0xB8` = 0. Returns how many went into custody.
pub fn leader_hand_over(w: &mut World, map: &Map, fbi: ObjId, d: ObjId) -> u32 {
    let Some(p) = link_of(w, d, "+0xB8") else { return 0 };
    drop_current_route(w, p);
    let ev = link_of(w, d, "+0xBC");
    let police = w.lists.t21;
    let mut people = Vec::new();
    let t = type_of(w, p);
    if t == 0x1C || t == 0x1F {
        people.extend(w.obj(p).child_list("hoods").to_vec());
    } else {
        clear_job_link(w, p);
    }
    people.push(p);
    let mut n = 0;
    for q in people {
        // the report's event (0x438C80): the leader's event `+0xBC`, else the police event that names him
        let rep_ev = match ev {
            Some(e) => {
                custody_add(w, fbi, true, q);
                event_add_perp(w, e, q);
                e
            }
            None => {
                let Some(pe) = police.and_then(|pol| owner_event_of(w, pol, q)) else { continue };
                custody_add(w, fbi, true, q);
                pe
            }
        };
        if let Some(id) = w.obj(q).data.game_id() {
            crate::patrol::steps::add_custody_report(w, id, Some(rep_ev));
        }
        let to = owner_station(w, true);
        person_set_pos(w, map, q, to);
        n += 1;
    }
    clear_link(w, d, "+0xB8");
    n
}

/// What `CrimeEvent_release_all` 0x724DD0 does to the people of one event, on the crime-event model (so the
/// owner's event loop sees the changes at once): the `judge` / `attorney` case counters `+0x70` / `+0x74` of the
/// room −1 (room ≥ 4 writes past the counters in the original, bug GP3: skipped); every perpetrator: in state 6, one
/// both wanted and arrested (`+0x84 & 0xC0` = 0xC0) is returned (the caller takes him out of game list `+0x124`
/// and deletes him, [`release_delete`]), the others **keep** their flags (decompile: the clearing is the `else` of
/// the state test); in any other state `+0x84 &= ~0xC0`; the perpetrator count `+0xC` = 0; witnesses lose the
/// witness flag (`+0x64` bit 16; bits 13-15 by the World caller, `Person_clear_flags_13_15`); jurors leave the jury
/// (`+0x24` bit 15, bits 24-26).
///
/// The police weekly's cop-killer decrement right after 0x724DD0 (kind 0x1A with a victim of type 0x11..0x14:
/// `+0xA0` bits 0-4 − 1 per perpetrator) loops over the count `+0xC` that 0x724DD0 has just zeroed: **dead code**.
pub fn release_model(ev: &ce::CrimeEvent, people: &mut [ce::Person], judges: &mut [ce::Officer], attorneys: &mut [ce::Officer]) -> Vec<usize> {
    let room = usize::from(ev.room);
    if room < 4 {
        if let Some(a) = ev.attorney {
            attorneys[a].cases[room] -= 1;
        }
        if let Some(j) = ev.judge {
            judges[j].cases[room] -= 1;
        }
    }
    let mut delete = Vec::new();
    let both = ce::flag84::WANTED | ce::flag84::ARRESTED;
    for &p in &ev.perps {
        if ev.state & 0x1F == ce::state::DELETE {
            if people[p].f84 & both == both {
                delete.push(p);
            }
        } else {
            people[p].f84 &= !both;
        }
    }
    for &p in &ev.witnesses {
        people[p].witness = false;
    }
    for &p in &ev.jurors {
        people[p].on_jury = false;
    }
    delete
}

/// The part of 0x724DD0 for a state-6 perpetrator both wanted and arrested: out of game list `+0x124` and, **only
/// when he was in it**, deleted with his vtable `+8` ([`crate::actions::retire`], as
/// `court_week::case_remove_people`). Returns whether he was deleted.
pub fn release_delete(w: &mut World, p: ObjId) -> bool {
    if w.lists.mixed_a.contains(&p) {
        w.lists.mixed_a.retain(|&x| x != p);
        crate::actions::retire(w, p);
        true
    } else {
        false
    }
}

/// The witness part of 0x724DD0 on the World: `+0x64 &= ~0x10000` and `Person_clear_flags_13_15`.
pub fn release_witness(w: &mut World, p: ObjId) {
    let f = crate::tick::order_chain::flags64(w, p);
    crate::tick::order_chain::set_flags64(w, p, crate::tick::order_chain::unwitnessed(f));
}

/// What [`release_event`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Released {
    pub perps_cleared: u32,
    pub perps_deleted: u32,
    pub witnesses: u32,
    pub jurors: u32,
}

/// `CrimeEvent_release_all` 0x724DD0 on one World event ([`release_model`] applied to the World objects): the
/// perpetrator, witness and juror lists are emptied (the owner deletes the event right after).
pub fn release_event(w: &mut World, e: ObjId) -> Released {
    let mut r = Released::default();
    let ObjData::CrimeEvent(d) = &w.obj(e).data else { return r };
    let (state, room) = (d.bits_14a & 0x1F, usize::from(d.room));
    let i32_at = |b: &[u8], k: usize| i32::from_le_bytes(b[4 * k..4 * k + 4].try_into().unwrap());
    if room < 4 {
        if let Some(a) = link_of(w, e, "+0x34") {
            if let ObjData::T16(t) = &mut w.obj_mut(a).data {
                let v = i32_at(&t.f_74[..], room) - 1;
                t.f_74[4 * room..4 * room + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        if let Some(j) = link_of(w, e, "+0x30") {
            if let ObjData::T15(t) = &mut w.obj_mut(j).data {
                let v = i32_at(&t.f_70[..], room) - 1;
                t.f_70[4 * room..4 * room + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
    }
    let both = ce::flag84::WANTED | ce::flag84::ARRESTED;
    for p in crate::court_week::linked(w, e, "+0x10") {
        let f = w.obj(p).data.hood_base().map_or(0, |h| h.flags);
        if state == ce::state::DELETE {
            if f & both == both && release_delete(w, p) {
                r.perps_deleted += 1;
            }
        } else if let Some(f) = crate::court_week::hood_flags_mut(&mut w.obj_mut(p).data) {
            *f &= !both;
            r.perps_cleared += 1;
        }
    }
    for p in crate::court_week::linked(w, e, "+0x1C") {
        release_witness(w, p);
        r.witnesses += 1;
    }
    for p in crate::court_week::linked(w, e, "+0x3C") {
        crate::fix_refs::release_juror(w, p);
        r.jurors += 1;
    }
    w.obj_mut(e).links.retain(|l| !matches!(l.field, "+0x10" | "+0x1C" | "+0x3C"));
    r
}

#[cfg(test)]
mod business_item_tests {
    use super::*;

    #[test]
    fn business_item_writeback_keeps_wanted_timer_position_and_officer_refs() {
        let mut lists: Vec<Vec<Record<ObjId>>> = vec![Vec::new(); 24];
        lists[13].push(Record { kind: 0x0E, x: 42, y: 17, wanted: 2, timer: 7, patrols: vec![ObjId(91), ObjId(92)] });
        let mut items: Vec<Vec<formats::save::objects::person::Type21Item>> = vec![Vec::new(); 24];
        write_business_items(&mut items, &lists);
        let item = &items[13][0];
        assert_eq!((item.f_00, item.f_04, item.f_28, item.pos.x, item.pos.y), (0x0E, 2, 7, 42, 17));
        assert_eq!(
            business_item_links(&lists),
            [
                Link { field: "items.+8", at: [13, 0, 0], target: Ref::To(ObjId(91)) },
                Link { field: "items.+8", at: [13, 0, 1], target: Ref::To(ObjId(92)) },
            ]
        );
    }

    #[test]
    fn area_counters_are_written_as_signed_little_endian_slots() {
        let mut bytes = [0xAA; 16];
        write_area_counter_bytes(&mut bytes, &[1, -2, 0x1234, 4]);
        assert_eq!(&bytes, &[1, 0, 0, 0, 0xFE, 0xFF, 0xFF, 0xFF, 0x34, 0x12, 0, 0, 4, 0, 0, 0]);
    }
}

#[cfg(test)]
mod run17_tests {
    /// `Person11`'s vt `+8` 0x51B5F0 (`retire_policeman_links`): the boss link `+0x88` and the freed orders' links
    /// go, everything else stays. A promoted squad member kept `+0x88` before (week 2 tick 2976 of the ticked loop).
    #[test]
    fn policeman_retire_clears_the_boss_link() {
        use crate::world::{ObjId, Ref};
        let link = |field: &'static str| Link { field, at: [0; 3], target: Ref::To(ObjId(7)) };
        let mut links = vec![
            link("+0x68"),
            link("+0x88"),
            link("+0x8C"),
            link("patrol.msgq"),
            link("route.step"),
            link("route.+0x1C"),
            Link { field: "routes_78.step", at: [0, 0, 0], target: Ref::To(ObjId(7)) },
            Link { field: "routes_78.+0x1C", at: [0, 0, 0], target: Ref::To(ObjId(7)) },
        ];
        super::retire_policeman_links(&mut links);
        let left: Vec<&str> = links.iter().map(|l| l.field).collect();
        assert_eq!(left, ["+0x68", "+0x8C", "patrol.msgq"]);
    }

    #[test]
    fn template_order_takes_two_serials() {
        // emulator golden (see `template_order`): id = the global, the global + 2
        let mut s: i16 = 0x1234;
        let h = super::template_order(&mut s);
        assert_eq!((h.f_04, h.f_06, s), (0x1234, 0x1234, 0x1236));
    }
    use super::*;

    fn scene_world() -> World {
        let dir = formats::GameDir::locate(&[]).expect("game installation");
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        World::from_save(save, tables)
    }

    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn fbi_raid_preserves_prosecution_padding() {
        let mut w = scene_world();
        let fbi = w.lists.t22.unwrap();
        let ObjData::T22(t) = &mut w.obj_mut(fbi).data else { unreachable!() };
        t.f_170[..8].copy_from_slice(&[0x25, 3, 5, 7, 255, 0, 0, 0]);
        w.tables.crimes[0x25].sentence = 1;
        let report = fbi_investigations(&mut w).unwrap();
        assert_eq!(report.raids, 1);
        let ObjData::T22(t) = &w.obj(fbi).data else { unreachable!() };
        assert_eq!(&t.f_170[..8], &[0, 3, 5, 7, 0, 0, 0, 0]);
    }

    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn fbi_business_event_takes_evidence_from_the_crime_table() {
        let mut w = scene_world();
        let fbi = w.lists.t22.unwrap();
        let perp = w.gangs[0].boss;
        for kind in [0x3b, 0x3c] {
            for suspicion in [0, 173, 255] {
                let crime = &mut w.tables.crimes[usize::from(kind)];
                crime.suspicion = suspicion;
                crime.investigation = 7;
                let e = business_event(&mut w, fbi, kind, 32, 64, Some(perp));
                let ObjData::CrimeEvent(d) = &w.obj(e).data else { unreachable!() };
                assert_eq!((d.evidence, d.weeks_left), (u32::from(suspicion), 7));
                assert_eq!(crate::court_week::linked(&w, e, "+0x10"), [perp]);
            }
        }
    }

    /// 0x742FE4..0x74325F removes witnesses through 0x723BB0. Only
    /// those removed lose +0x64 bits 13..16, even on a continuing case.
    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn investigation_releases_withdrawn_witness_flags() {
        use crate::tick::order_chain::{flags64, set_flags64};
        use formats::save::objects::person::CrimeEvent;
        let mut base = scene_world();
        let police = base.lists.t21.unwrap();
        let officer = base.obj(police).child_list("type11")[0];
        let d = detective_from_policeman(&mut base, police, officer, DETECTIVE_LISTS[3], |p| {
            p.f_70 = 100;
            p.bits_90 = 0;
        });
        let p = base.gangs[1].boss;
        let event = CrimeEvent {
            pos: base.obj(p).data.entity().unwrap().pos.clone(), crime_type: 0x12, event_id: base.event_counter,
            bits_14a: 2, bits_14b: 0, bits_14c: 0, evidence: 100, weeks_left: 3, owner: 0, f_07: 0, room: 1,
        };
        let e = base.add_object(Class::CrimeEvent, ObjData::CrimeEvent(Box::new(event)), Some((police, "events")));
        set_link(&mut base, e, "+0x10", p);
        set_link(&mut base, e, "+0x2C", d);
        let witnesses: Vec<_> = base.objects.iter().enumerate().filter(|(_, o)| o.class == Class::Civilian)
            .take(3).map(|(i, _)| ObjId(i as u32)).collect();
        assert_eq!(witnesses.len(), 3);
        for (i, &id) in witnesses.iter().enumerate() {
            set_flags64(&mut base, id, 0x1e011);
            base.obj_mut(e).links.push(Link { field: "+0x1C", at: [i as u32, 0, 0], target: Ref::To(id) });
        }
        for fixed in [false, true] {
            let mut w = base.clone();
            for (i, &id) in witnesses.iter().enumerate() {
                let actor = w.obj_mut(id).data.actor_mut().unwrap();
                actor.hostility[1] = 0;
                actor.fear[1] = if fixed && i != 1 { 255 } else { 0 };
            }
            let mut rng = GameRng::new(12345);
            let fixes = DetectiveFixes { gp1: fixed, gp2: fixed, gp7: fixed };
            assert!(investigate(&mut w, d, e, &mut rng, &mut DetectivesWeek::default(), fixes));
            assert_eq!(crate::court_week::linked(&w, e, "+0x1C"), [witnesses[1]]);
            assert_eq!(witnesses.iter().map(|&id| flags64(&w, id)).collect::<Vec<_>>(), [0x11, 0x1e011, 0x11]);
        }
    }

    /// A weekly copy of a detective (and of that policeman back into a detective) starts with an empty message stack.
    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn officer_copies_start_with_no_queued_messages() {
        let dir = formats::GameDir::locate(&[]).expect("game installation");
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let save = formats::save::parse(&std::fs::read(dir.path("Scenarios/Scene1.dat")).unwrap()).unwrap();
        let mut w = World::from_save(save, tables);
        let police = w.lists.t21.expect("police");
        let pool = w.obj(police).child_list("type11").to_vec();
        let d = detective_from_policeman(&mut w, police, pool[0], DETECTIVE_LISTS[3], |_| {});
        crate::patrol::officer::queue_message(&mut w, d, pool[1], 0);
        let queued = |w: &World, o: ObjId| w.obj(o).links.iter().filter(|l| l.field == "patrol.msgq").count();
        assert_eq!(queued(&w, d), 1);
        let p = policeman_from_detective(&mut w, police, d);
        assert_eq!(queued(&w, p), 0);
        let d2 = detective_from_policeman(&mut w, police, p, DETECTIVE_LISTS[3], |_| {});
        assert_eq!(queued(&w, d2), 0);
        // and the weekly routine empties a stack that stayed with the same object
        crate::patrol::officer::queue_message(&mut w, d2, pool[1], 0);
        drop_message_stack(&mut w, d2);
        assert_eq!(queued(&w, d2), 0);
    }

    /// 0x577450 dismissal (run 17): a pool policeman (type 0x11) in a grid cell, put into a squad's members by
    /// `Police_sweep_squads` and then dismissed, becomes a new policeman in the pool and is retired himself; before,
    /// he stayed live in the pool while the squad still owned him (save A weeks 8-9, `CHUNK12_KIDS`).
    #[test]
    fn dismissed_pool_policeman_is_copied() {
        use formats::GameDir;
        let g = GameDir::locate(&[]).unwrap_or_else(|_| GameDir::new(std::path::PathBuf::new()));
        let Ok(tables) = formats::tables::Tables::load(&g) else { return };
        let Some(file) = std::env::var_os("WF_SAVEDIR").zip(std::env::var_os("WF_SAVE")).map(|(dir, name)| std::path::PathBuf::from(dir).join(name)) else { return };
        let Ok(bytes) = std::fs::read(file) else { return };
        let mut w = World::from_save(formats::save::parse(&bytes).unwrap(), tables);
        let police = w.lists.t21.expect("police");
        let pool = w.obj(police).child_list("type11").to_vec();
        let (x, keep) = (pool[0], pool[1]);
        let squad = w.obj(police).child_list(DETECTIVE_LISTS[3]).first().copied().unwrap_or_else(|| {
            detective_from_policeman(&mut w, police, pool[2], DETECTIVE_LISTS[3], |_| {})
        });
        move_child(&mut w, x, squad, "members");
        // 0x519950: `Person_copy` deep-copies the route `+0x54`, 0x569660 the queue `+0x78` (run 17)
        let route = |w: &World, o: ObjId| match &w.obj(o).data {
            ObjData::T11(t) => (t.base.base.route.as_ref().map(|r| r.head.f_04), t.routes.len()),
            _ => unreachable!(),
        };
        let before = route(&w, x);
        assert!(before.0.is_some(), "the test policeman has a route");
        let mut new_pool = vec![keep, x];
        renew(&mut w, police, &mut new_pool, &[x], std::iter::empty(), "type12.1", None, None, None, &[], &[], None);
        assert_eq!(new_pool[0], keep, "a pool policeman that was not dismissed stays");
        let n = new_pool[1];
        assert_ne!(n, x, "the dismissed policeman is copied");
        assert_eq!(w.obj(n).class, Class::T11);
        assert_eq!(w.obj(n).game_id, w.obj(x).game_id);
        assert_eq!(w.obj(n).data.life_state(), Some(0));
        assert_eq!(w.obj(x).data.life_state(), Some(3), "the dismissed object is retired (vt +8)");
        assert!(w.lists.objects.contains(&x));
        assert_eq!(route(&w, n), before, "the copy keeps the route and the queue");
    }
}

#[cfg(test)]
mod null_link_tests {
    use super::*;

    /// The third save's week 3: an event in state 4–7 can carry a present-but-NULL `+0x2C` from the load; the
    /// investigator assignment writes the pointer over it (0x576B30). Appending instead left the NULL first and the
    /// reference writer read it (`refs.t21.events[].f_2c`: original had the detective, the port none).
    #[test]
    fn new_patrol_drops_the_old_order_links() {
        let link = |field| Link { field, at: [0; 3], target: Ref::Null };
        let old = [link("+0x88"), link("+0x8C"), link("route.+0x1C"), link("routes_78.+0x1C"), link("routes_78.step")];
        let kept: Vec<_> = new_patrol_links(&old).iter().map(|l| l.field).collect();
        assert_eq!(kept, ["+0x8C"]);
    }

    #[test]
    fn investigator_link_overwrites_a_null_link() {
        let mut links = vec![
            Link { field: "+0x2C", at: [0; 3], target: Ref::Null },
            Link { field: "+0x2C", at: [0; 3], target: Ref::Null },
            Link { field: "+0x30", at: [0; 3], target: Ref::Null },
        ];
        put_link(&mut links, "+0x2C", ObjId(42));
        let mine: Vec<&Link> = links.iter().filter(|l| l.field == "+0x2C").collect();
        assert_eq!(mine.len(), 1, "one investigator link");
        assert_eq!(mine[0].target, Ref::To(ObjId(42)));
        assert_eq!(mine[0].at, [0; 3]);
        assert!(links.iter().any(|l| l.field == "+0x30"), "other fields stay");
    }
}

#[cfg(test)]
mod arrest_vehicle_tests;

#[cfg(test)]
mod gx10_tests {
    use super::*;

    /// Bug GX10: leaders a, b, c, d (indices 0..3); the walk after each one's `Leader_week`.
    #[test]
    fn dissolved_non_head_leader_ends_the_walk_unless_fixed() {
        let ids: Vec<ObjId> = (1..=4).map(ObjId).collect();
        let (a, b, c, d) = (ids[0], ids[1], ids[2], ids[3]);
        // kept: the next leader, either way
        assert_eq!(next_leader(&ids, a, 0, false), Some(b));
        assert_eq!(next_leader(&ids, c, 2, true), Some(d));
        // dissolved head a: the new head b is walked (original and fix)
        let rest = [b, c, d];
        assert_eq!(next_leader(&rest, a, 0, false), Some(b));
        assert_eq!(next_leader(&rest, a, 0, true), Some(b));
        // dissolved non-head b (index 1): original ends the walk, c and d get no Leader_week; fixed goes on with c
        let rest = [a, c, d];
        assert_eq!(next_leader(&rest, b, 1, false), None);
        assert_eq!(next_leader(&rest, b, 1, true), Some(c));
        // dissolved last leader: nothing left either way
        let rest = [a, b, c];
        assert_eq!(next_leader(&rest, d, 3, false), None);
        assert_eq!(next_leader(&rest, d, 3, true), None);
    }
}
