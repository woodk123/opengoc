// SPDX-License-Identifier: GPL-3.0-or-later
//! One game tick on a [`World`]: `Game_tick` 0x663EF0 in the original order (docs/systems/tick.md "Order of
//! work"): the clock gate and the 256-tick random number, the fast half (train, the gangs', police's and FBI's
//! vehicles, the free vehicles, the goods deliveries) every tick, the slow half (birds, effects, actors, people,
//! hoods, projectiles, gangs, police / FBI / mayor) every second tick, then the clock. Decoded parts run; the
//! rest are named stubs counted in [`TickState::stubs`] (like `sim::week::WeekReport`).
//!
//! Vehicle movement is shared through [`vehicle_tick`] / `tick::vehicle_run`; police and FBI patrol cars and squads
//! enter through [`police_fbi_vehicles`] / [`police_fbi_slow`]. These are live parts of the tick, not optional hooks.

use super::people::{self, PeopleAnims, PeopleOptions, PeopleRun, Stubs, TickData};

/// The birds' flight (`Bird_tick` 0x624CE0, `Bird_respawn` 0x624550).
#[path = "birds.rs"]
pub mod birds;
use super::train::{self, Carriage, Train, TrainEnv};
use super::Clock;
use crate::map::Map;
use crate::world::{Class, ObjData, ObjId, World};

/// Week length game `+0x86E4` (not saved; the game set-up sets it).
pub const WEEK_LENGTH: u32 = 720_000;

/// Options of the tick (original bugs reproduced by default).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TickOptions {
    pub people: PeopleOptions,
    /// Fix of BUGS.md GC1: check each neighboring impact tile once.
    pub fix_gc1: bool,
}

/// Frame counts of the vehicle sprite table (game `+0x940`, `VehicleAndStreetFurnitureSprites*.dat`): sprite type
/// → animation → direction → frames.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VehicleAnims {
    pub counts: Vec<Vec<Vec<u8>>>,
    /// The parts (sprite table type `+0xC` -> part -> direction): door offset (dx, dy) and frame count (the 8-byte
    /// entries 0x615410 / 0x615140 / 0x615360 read).
    pub parts: Vec<Vec<Vec<(i8, i8, u8)>>>,
}

impl VehicleAnims {
    pub fn from_sprites(s: &formats::vehicles::VehicleSprites) -> VehicleAnims {
        VehicleAnims {
            counts: s.types.iter().map(|t| t.anims.iter().map(|a| a.dirs.iter().map(|d| d.len().min(255) as u8).collect()).collect()).collect(),
            parts: s
                .types
                .iter()
                .map(|t| t.parts.iter().map(|p| p.dirs.iter().map(|d| (d.dx, d.dy, d.frames.len().min(255) as u8)).collect()).collect())
                .collect(),
        }
    }

    /// Frames of (type, animation, direction); 8 when the table is missing (a port-only stand-in for tests without
    /// the graphics data; not reachable in play), never 0.
    pub fn frames(&self, t: u16, anim: u8, dir: u8) -> u8 {
        if self.counts.is_empty() {
            return 8;
        }
        self.counts
            .get(usize::from(t))
            .and_then(|a| a.get(usize::from(anim)))
            .and_then(|d| d.get(usize::from(dir)))
            .copied()
            .unwrap_or(1)
            .max(1)
    }
}

/// Runtime state of the tick that the world does not hold: the clock (`Game_tick`'s counters are not saved),
/// the static tables, the train's working copy, the order-id counter and the stub counters.
#[derive(Debug, Clone)]
pub struct TickState {
    pub clock: Clock,
    pub map: Map,
    pub anims: PeopleAnims,
    pub vehicle_anims: VehicleAnims,
    /// `VehicleScript.vs` (game `+0x2590`) and the tangent table 0x8FCD70 for the vehicle drive (`tick::vehicle_run`).
    pub maneuvers: std::sync::Arc<super::vehicle_move::Maneuvers>,
    pub tan: [i32; 33],
    pub actions: formats::tables::combat::Actions,
    pub sin: Vec<i32>,
    /// Global 0x79D59C (next order id): copied from / back to `World::order_serial` around each tick.
    pub next_order_id: i16,
    pub opts: TickOptions,
    /// Stub counters since the state was made.
    pub stubs: Stubs,
    /// Ticks run (past the gate).
    pub ticks: u64,
    /// The people's unsaved `+0x64` bits (`people::UNSAVED_FLAGS`), per object (0 after a load).
    pub unsaved: crate::world::IdMap<u32>,
    /// The vehicles' unsaved tile-slot turn bits (`+0x88` bits 9–10, 0 after a load; `tick::vehicle_slots_run`).
    pub slot_turns: crate::world::IdMap<[u8; 12]>,
    /// Game list `+0x2A8`: the arrest / body markers (`tick::arrest_marker`; save chunk 20, empty between weeks; a
    /// front end that loads a mid-week save fills it with `Markers::from_saved`).
    pub markers: super::arrest_marker::Markers,
    /// Fan large city (run 82 f): the residents' level of detail ([`super::lod`]).
    pub lod: super::lod::Lod,
}

impl TickState {
    /// The state after a load: `Clock::new` from the saved time / week start / speed, the map of the world (with
    /// the door table when the world has its assets), the people animation table of the assets
    /// ([`crate::world::GameAssets::people_anims`]) or else the fallback table.
    pub fn new(w: &World) -> TickState {
        let c = &w.game.city;
        let mut map = Map::from_world(w);
        if let Some(a) = &w.assets {
            map.doors = a.doors.clone();
        }
        let next_order_id = w.order_serial;
        TickState {
            clock: Clock::new(c.g_16dc, c.g_944, WEEK_LENGTH, c.g_16d8.max(1)),
            map,
            anims: w.assets.as_ref().and_then(|a| a.people_anims.clone()).unwrap_or_else(PeopleAnims::fallback),
            vehicle_anims: VehicleAnims::default(),
            maneuvers: Default::default(),
            tan: crate::trig::Tables::build().tan,
            actions: w.tables.actions.clone(),
            sin: crate::trig::Tables::build().sine_rows[7].to_vec(),
            next_order_id,
            opts: TickOptions::default(),
            stubs: Stubs::default(),
            ticks: 0,
            unsaved: Default::default(),
            slot_turns: Default::default(),
            markers: Default::default(),
            lod: super::lod::Lod::for_city(w.map_size()),
        }
    }

    /// The people animation table from `PeopleSprites*.dat`.
    pub fn with_people_sprites(mut self, s: &formats::people::PeopleSprites) -> TickState {
        self.anims = PeopleAnims::from_sprites(s);
        self
    }

    /// The vehicle maneuvers of `Graphics/VehicleScript.vs` (without them a turn way-point ends at once).
    pub fn with_vehicle_scripts(mut self, s: &[formats::vehscript::Script]) -> TickState {
        self.maneuvers = std::sync::Arc::new(super::vehicle_move::Maneuvers::from_file(s));
        self
    }

    /// The vehicle frame counts from `VehicleAndStreetFurnitureSprites*.dat`.
    pub fn with_vehicle_sprites(mut self, s: &formats::vehicles::VehicleSprites) -> TickState {
        self.vehicle_anims = VehicleAnims::from_sprites(s);
        self
    }
}

/// The global 0x79D59C after a load: the order loader stores every order's saved value there, the last one wins
/// (here: the last order in object order). The loader's order does not matter: `Game_save` writes the current global
/// into every order head, so all heads of a save hold the same value (run 49 a4; `tests/run34_save_serial.rs` on
/// the 4 saves).
pub fn last_order_id(w: &World) -> i16 {
    let mut v = 0i16;
    for o in &w.objects {
        if let Some(c) = o.data.civilian() {
            if let Some(r) = &c.base.route {
                v = r.head.g_79d59c;
            }
        }
        if let Some(h) = o.data.hood_base() {
            if let Some(r) = h.routes.last() {
                v = r.head.g_79d59c;
            }
        }
    }
    v
}

/// What one call of [`run_tick`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickReport {
    /// The tick got past the gate (not frozen, not at the end of the week).
    pub ran: bool,
    /// The slow half ran.
    pub slow: bool,
    /// The end-of-week flag is now set (the weekly turn is due).
    pub end_of_week: bool,
}

/// Runs one `Game_tick` 0x663EF0 on the world.
pub fn run_tick(w: &mut World, st: &mut TickState) -> TickReport {
    st.clock.speed = w.game.city.g_16d8.max(1);
    // the order serial is the World's global 0x79D59C (the weekly turn makes orders too)
    st.next_order_id = w.order_serial;
    if !st.clock.frozen && !st.clock.end_of_week && st.clock.tick == 0 {
        crate::draw_probe::mark(0x663F88, 0, w.rng.seed);
    }
    let Some(plan) = st.clock.begin(&mut w.rng) else {
        return TickReport { ran: false, slow: false, end_of_week: st.clock.end_of_week };
    };
    st.ticks += 1;
    st.map.sync_bits38(&w.game);
    // clamp of global 0x80CBA4 to 0..0x548: no other instruction of the exe reads or writes it (InsnGrep), so it has
    // no effect (docs/systems/tick_stubs.md)

    // ---- fast half: every tick ----
    // vehicles removed since the last tick leave the map (0x618CD0 tile part; tick::vehicle_leave)
    super::vehicle_leave::apply(w, st);
    // run 60 b (owner report R3, stuck at corners): the tile marks made between two ticks (the weekly turn, the week
    // processing, the organiser) go onto the map before the vehicles run, as the original writes them at once into
    // its one map. Drained only at the end of the tick, the first tick's vehicles moved their lane counters
    // (`+0x2C` bits 8-23) first and the marks, bit-wise differences against the map before, then left counts that no
    // vehicle holds: walkers wait at that kerb for ever (`walk_rules::kerb_busy`).
    apply_tile_marks(w, st);
    // A1 the elevated train (only when the map has rails: +0x2C8 != +0x2DC)
    if w.game.city.blocks_w != w.game.chunk0.g_2dc {
        crate::draw_probe::mark(0x663FC4, 0, w.rng.seed);
        train_step(w, st);
    }
    // A2 4 × Gang_tick_vehicles 0x6D7AD0
    for gi in 0..w.gangs.len() {
        let g = w.gangs[gi].boss;
        crate::draw_probe::mark(0x663FCD + 11 * gi as u32, 0, w.rng.seed);
        gang_vehicles(w, st, g);
    }
    // A3 Police_tick_vehicles 0x56CD30, Fbi_tick_vehicles 0x4F3C80
    crate::draw_probe::mark(0x663FF9, 0, w.rng.seed);
    police_fbi_vehicles(w, st);
    // A4 the free vehicles: trams +0x21C, trucks +0x23C, cars +0x25C
    // Fan large city (run 82 f, g): a free tram, truck or car far from everything that matters drives every k-th tick
    // at k × the speed (`tick::lod`); one skipped by its block after its last drive is not looked at (run 82 g); off
    // on every city that is not large
    let lod_tick = st.ticks;
    for (list, pc) in [(w.lists.trams.clone(), 0x664059), (w.lists.trucks.clone(), 0x664153), (w.lists.cars.clone(), 0x66424D)] {
        let list: Vec<ObjId> = if st.lod.on() { list.into_iter().filter(|&id| !st.lod.vehicle_skip_known(id, lod_tick)).collect() } else { list };
        for (k, &id) in list.iter().enumerate() {
            // run 82 s: a far truck or car drives as a ghost (`lod::Ghost`: no tile slots, no road-ahead step)
            let (speed, ghost) = match st.lod.vehicle(w, id, lod_tick) {
                super::lod::Tick::Normal => (None, false),
                super::lod::Tick::Skip => continue,
                super::lod::Tick::Fast(s) => (Some(std::mem::replace(&mut st.clock.speed, s)), st.lod.ghost_eligible(w, id)),
            };
            // run 82 u: a far parked one only counts its wait down (`Lod::parked_wait`)
            if speed.is_some() && !ghost && st.lod.parked_wait(w, &st.map, id, st.clock.speed) {
                if let Some(s) = speed {
                    st.clock.speed = s;
                }
                st.lod.note_vehicle(w, id);
                continue;
            }
            st.lod.drive_mode = st.lod.ghost_mode(id, ghost);
            st.lod.far_drive = speed.is_some();
            super::vehicle_run::prefetch_vehicles(w, &st.map, &list, k);
            crate::draw_probe::mark_obj(pc, w, id);
            vehicle_tick(w, st, id);
            st.lod.drive_mode = super::lod::Ghost::Off;
            st.lod.far_drive = false;
            if let Some(s) = speed {
                st.clock.speed = s;
            }
            st.lod.note_vehicle(w, id);
        }
    }
    // A5 4 × GoodsLedger_tick_deliveries 0x41DFA0
    for gi in 0..w.gangs.len() {
        crate::draw_probe::mark(0x66430A, 0, w.rng.seed);
        for s in crate::goods_delivery::tick_deliveries(w, st, gi) {
            st.stubs.hit(s);
        }
    }

    // the tiles' entity lists follow every object that moved (vehicles, train; people sync when stored)
    w.sync_all_tiles();
    if plan.slow {
        slow_half(w, st);
        crate::draw_probe::mark(0x664CDF, 0, w.rng.seed);
    } else {
        crate::draw_probe::mark(0x664CEB, 0, w.rng.seed);
    }
    // vehicles removed during this tick (fast half, people tick) leave the map in this tick, not the next one: the
    // original calls slot +8 at the deletion itself (tick::vehicle_leave: no vehicle is deleted inside a tick, run 50 a2)
    super::vehicle_leave::apply(w, st);
    crate::car_riders::deliver_out(w, st);
    // 0x664D22 reads the current speed, including a log notification's
    // reset to normal speed during the slow half (0x481C20 -> 0x74E470).
    st.clock.speed = w.game.city.g_16d8.max(1);
    apply_tile_marks(w, st);
    st.clock.end();
    sync_clock(w, st);
    w.order_serial = st.next_order_id;
    TickReport { ran: true, slow: plan.slow, end_of_week: st.clock.end_of_week }
}

/// The clock fields of the world follow the tick's clock (game `+0x16DC`).
fn sync_clock(w: &mut World, st: &TickState) {
    w.game.city.g_16dc = st.clock.time;
}

/// B1: `Bird_tick` on every flock of game list `+0xC4` ([`birds`]).
fn birds_step(w: &mut World, st: &TickState) {
    let speed = w.game.city.g_16d8.max(1);
    let map = &st.map;
    let on_map = |x: i16, y: i16| map.tile(x.into(), y.into()).is_some();
    let va = &st.vehicle_anims;
    let frames = |t: u16, a: u8, d: u8| va.frames(t, a, d);
    let part = |e: &formats::save::objects::Entity, wob: u32, v: u32| birds::Bird {
        pos: crate::behaviour::Pos { x: e.pos.x, y: e.pos.y, sx: e.pos.f_4 as i8, sy: e.pos.f_5 as i8 },
        dir: e.f_0e,
        frame: e.f_0f,
        dir2: e.f_10,
        sprite: e.f_0c,
        anim: e.f_11,
        wobble: wob as i32,
        wobble_v: v as i32,
    };
    let put = |e: &mut formats::save::objects::Entity, wob: &mut u32, v: &mut u32, b: &birds::Bird| {
        e.pos = formats::save::objects::Pos { x: b.pos.x, y: b.pos.y, f_4: b.pos.sx as u8, f_5: b.pos.sy as u8 };
        (e.f_0e, e.f_0f, e.f_10) = (b.dir, b.frame, b.dir2);
        *wob = b.wobble as u32;
        *v = b.wobble_v as u32;
    };
    let store = |w: &mut World, id: ObjId, f: &birds::Flock| {
        let ObjData::Junction(j) = &mut w.obj_mut(id).data else { return };
        put(&mut j.base, &mut j.f_1c, &mut j.f_20, &f.leader);
        j.f_24 = f.dx as u32;
        j.f_28 = f.dy as u32;
        for (m, b) in [j.b.as_mut(), j.c.as_mut()].into_iter().zip(f.followers) {
            if let (Some(m), Some(b)) = (m, b) {
                put(&mut m.base, &mut m.f_1c, &mut m.f_20, &b);
            }
        }
    };
    let tile = |b: &birds::Bird| (b.pos.x, b.pos.y);
    for id in w.lists.junctions.clone() {
        let ObjData::Junction(j) = &mut w.obj_mut(id).data else { continue };
        let nums = birds::follower_numbers(j);
        let mut f = birds::Flock {
            leader: part(&j.base, j.f_1c, j.f_20),
            dx: j.f_24 as i32,
            dy: j.f_28 as i32,
            followers: [j.b.as_ref().map(|m| part(&m.base, m.f_1c, m.f_20)), j.c.as_ref().map(|m| part(&m.base, m.f_1c, m.f_20))],
        };
        let before = f;
        crate::draw_probe::mark(0x664362, 0, w.rng.seed);
        let gone = birds::bird_fly(&mut f, speed, &frames, &on_map, &mut w.rng);
        // run 68 h: each bird changes tile list at once (0x624CE0: leader, then `+0x2C`, then `+0x30`; the leaves
        // and joins draw nothing, so doing them after the flight keeps the draws), not at the next tick's sync
        store(w, id, &f);
        w.bird_moved(id, None, tile(&before.leader), tile(&f.leader));
        for (k, (b0, b1)) in nums.into_iter().zip(before.followers.iter().zip(&f.followers)) {
            if let (Some(k), Some(b0), Some(b1)) = (k, b0, b1) {
                w.bird_moved(id, Some(k), tile(b0), tile(b1));
            }
        }
        if gone {
            // `Bird_respawn` 0x624550: `Entity_set_pos` of the leader, then of `+0x2C` and `+0x30`
            birds::respawn_in(w.rule_size(), &mut f, &mut w.rng);
            store(w, id, &f);
            w.bird_placed(id, None, tile(&f.leader));
            for (k, b) in nums.into_iter().zip(&f.followers) {
                if let (Some(k), Some(b)) = (k, b) {
                    w.bird_placed(id, Some(k), tile(b));
                }
            }
        }
    }
}

fn slow_half(w: &mut World, st: &mut TickState) {
    birds_step(w, st);
    // B2 type-7 animations (+0x164, the bullet-impact puffs): done -> deleted, else Effect07_tick 0x43E230
    let va = &st.vehicle_anims;
    crate::puffs::tick(w, &|t, a, d| va.frames(t, a, d));
    // B3 sound bursts (+0x184): done -> unlinked and freed, else SoundBurst_tick 0x6725A0 (its sounds through
    // Sound_play_kind 0x6ABCA0, `tick::sounds`)
    w.sound_bursts.retain(|b| !b.done);
    for i in 0..w.sound_bursts.len() {
        let mut b = w.sound_bursts[i];
        crate::draw_probe::mark(0x6644D1, 0, w.rng.seed);
        let kind = b.tick(&mut w.rng);
        w.sound_bursts[i] = b;
        if let Some(k) = kind {
            super::sounds::play_kind(w, b.x, b.y, k);
        }
    }
    // B4 effect entities (+0x84, Effect04_tick 0x51DAB0), B5 map markers (+0xA4, MapMarker_tick 0x51D1A0)
    crate::map_markers::tick(w);
    // the drive parts the people tick cannot reach, lent to the World for the export step (vt +0x38 of the other
    // delivery vehicles inside 0x41FD70; vehicle_run::DriveKit), taken back at the end
    w.drive_kit = Some(super::vehicle_run::DriveKit {
        maneuvers: std::sync::Arc::clone(&st.maneuvers),
        tan: st.tan,
        slot_turns: std::mem::take(&mut st.slot_turns),
    });
    slow_people(w, st);
    if let Some(k) = w.drive_kit.take() {
        st.slot_turns = k.slot_turns;
    }
}

/// 0x5C2C30 calls 0x5D8160 during street collection in single player
/// (+0x16E4 = 1, +0x16F0 = 0 at 0x46A940). Visit in tile-list order.
/// A changed goal is visible to subsequent people in this very frame.
pub fn street_periodic(w: &mut World, st: &mut TickState, people: &[ObjId]) {
    let TickState { map, anims, actions, sin, stubs, next_order_id, opts, unsaved, vehicle_anims, markers, .. } = st;
    let d = TickData { map, anims, actions, sin, vehicle_anims };
    *next_order_id = w.order_serial;
    let mut r = PeopleRun { d: &d, stubs, opts: opts.people, next_order_id, g_16f0: false, unsaved, markers };
    for &id in people {
        let Some(mut p) = r.load(w, id) else { continue };
        if let Some((other, addr)) = super::avoid_scan::scan(w, &p) {
            super::avoid_response::respond(w, &mut p, other, addr);
            // 0x5D83A4 dispatches slot +0x80 after a hit, even when
            // the detour helper did not change the queue.
            super::messages::start_goal(&mut p, w, &mut r);
            r.store(w, &p);
        }
    }
    w.order_serial = *r.next_order_id;
}

/// The people part of [`slow_half`] (B6..B19).
fn slow_people(w: &mut World, st: &mut TickState) {
    let TickState { map, anims, actions, sin, stubs, next_order_id, opts, unsaved, vehicle_anims, markers, clock, lod, .. } = st;
    let d = TickData { map, anims, actions, sin, vehicle_anims };
    let mut r = PeopleRun { d: &d, stubs, opts: opts.people, next_order_id, g_16f0: false, unsaved, markers };
    r.markers.fix_gq4 = r.opts.fix_gq4;

    // B1 birds (+0xC4): birds_step above (Bird_tick 0x624CE0)
    // B2 type-7 effects: not modelled (empty after a load); B3–B5: in slow_half above
    // B6 actors (+0x27C)
    // run 82 an: the business owners (about 5 000 on a Huge city): the object four ahead and the data box two ahead
    // asked for from memory first (hints only: `people::prefetch_actors`)
    let ids = w.lists.actors.clone();
    for (k, &id) in ids.iter().enumerate() {
        people::prefetch_actors(w, &ids, k);
        crate::draw_probe::mark_obj(0x6646D4, w, id);
        people::actor_tick(w, id, &mut r);
    }
    // B7 list +0x2A8 (chunk 20: empty in every shipped file): the markers of 0x5212C0
    let tick = clock.tick;
    r.markers.tick_all(w, r.stubs, r.next_order_id, tick);
    // B8 residents (+0x04): killed → unlinked, else slot +0x4C
    // Fan large city (run 82 f): a resident far from everything that matters ticks every k-th slow tick at k × the
    // speed (`tick::lod`); off on every city that is not large
    lod.begin(w);
    let ids: Vec<ObjId> = if lod.on() {
        w.lists.residents.iter().copied().filter(|&id| !lod.skip_known(id)).collect()
    } else {
        w.lists.residents.clone()
    };
    for (k, &id) in ids.iter().enumerate() {
        people::prefetch_people(w, &ids, k);
        people::prefetch_walk(w, r.d.map, &ids, k);
        if w.obj(id).data.life_state() == Some(2) {
            w.lists.residents.retain(|&x| x != id);
            continue;
        }
        let speed = match lod.resident(w, id) {
            super::lod::Tick::Normal => None,
            super::lod::Tick::Skip => continue,
            super::lod::Tick::Fast(s) => Some(std::mem::replace(&mut w.game.city.g_16d8, s)),
        };
        crate::draw_probe::mark_obj(0x664796, w, id);
        people::tick_object(w, id, &mut r);
        if let Some(s) = speed {
            w.game.city.g_16d8 = s;
        }
        lod.note(w, id);
    }
    // B9 type 0x24 (+0x144)
    let ids = w.lists.t24.clone();
    for (k, &id) in ids.iter().enumerate() {
        people::prefetch_people(w, &ids, k);
        people::prefetch_walk(w, r.d.map, &ids, k);
        if w.obj(id).data.life_state() == Some(2) {
            w.lists.t24.retain(|&x| x != id);
            continue;
        }
        crate::draw_probe::mark_obj(0x664805, w, id);
        people::tick_object(w, id, &mut r);
    }
    // B10 groups 0x23 (+0x44); B11 0x16 (+0x104); B12 0x15 (+0xE4)
    for (list, pc) in [(w.lists.t23.clone(), 0x664844), (w.lists.t16.clone(), 0x664892), (w.lists.t15.clone(), 0x6648E0)] {
        for (k, &id) in list.iter().enumerate() {
            people::prefetch_people(w, &list, k);
            people::prefetch_walk(w, r.d.map, &list, k);
            crate::draw_probe::mark_obj(pc, w, id);
            people::tick_object(w, id, &mut r);
        }
    }
    // B13 hoods (+0x64): killed or replaced → removed from the list
    let ids = w.lists.hoods.clone();
    for (k, &id) in ids.iter().enumerate() {
        people::prefetch_people(w, &ids, k);
        people::prefetch_walk(w, r.d.map, &ids, k);
        if matches!(w.obj(id).data.life_state(), Some(2 | 3)) {
            w.lists.hoods.retain(|&x| x != id);
            continue;
        }
        crate::draw_probe::mark_obj(0x66493C, w, id);
        people::tick_object(w, id, &mut r);
    }
    // B14 mixed hood list (+0x124)
    let ids = w.lists.mixed_a.clone();
    for (k, &id) in ids.iter().enumerate() {
        people::prefetch_people(w, &ids, k);
        people::prefetch_walk(w, r.d.map, &ids, k);
        if matches!(w.obj(id).data.life_state(), Some(2 | 3)) {
            w.lists.mixed_a.retain(|&x| x != id);
            continue;
        }
        crate::draw_probe::mark_obj(0x6649B2, w, id);
        people::tick_object(w, id, &mut r);
    }
    // B15 projectiles (+0x23CC, the Type7219 objects): tick::projectile
    super::projectile::world_step(w, &mut r, &|t, a, d| vehicle_anims.frames(t, a, d), st.opts.fix_gc1);
    // B16 graveyard +0x1C4 (empty after a load; Gangster_die's gang-0xF squad members): slot +0x4C of each
    for id in w.lists.graveyard.clone() {
        crate::draw_probe::mark_obj(0x664A78, w, id);
        people::tick_object(w, id, &mut r);
    }
    // B17 the dying hoods of +0x2EC4 (Hood_die 0x6F84B0; empty after a load): killed or replaced -> out of the list;
    // else slot +0x4C, but only when the hood has an owner that no longer lists him
    for id in w.dying_hoods.clone() {
        if matches!(w.obj(id).data.life_state(), Some(2 | 3)) {
            w.dying_hoods.retain(|&x| x != id);
            continue;
        }
        if dying_hood_unlisted(w, id) {
            people::tick_object(w, id, &mut r);
        }
    }
    // B18 gangs
    for gi in 0..w.gangs.len() {
        let g = w.gangs[gi].boss;
        crate::draw_probe::mark(0x664C76 + 15 * gi as u32, 0, w.rng.seed);
        people::gang_tick(w, g, &mut r);
    }
    // B19 police +0x29C, FBI +0x2A0 (helper patrol), mayor +0x2A4 (Civilian_tick)
    crate::draw_probe::mark(0x664CB6, 0, w.rng.seed);
    // Fan large city (run 82 p): the squads far from every gang's people tick every k-th slow tick (`tick::lod`)
    if lod.on() {
        crate::patrol::squad::police_fbi_tick_lod(w, &mut r, Default::default(), Some(lod));
    } else {
        police_fbi_slow(w, &mut r);
    }
    if let Some(m) = w.lists.t20 {
        crate::draw_probe::mark_obj(0x664CDC, w, m);
        people::tick_object(w, m, &mut r);
    }
}

/// B17's owner test (`Game_tick` 0x663EF0, list `+0x2EC4`): the hood's leader `+0xBC` (a 0x1C: his list `+0x114`),
/// else his lieutenant `+0xC0` (a 0x1F: lists `+0x1A0` / `+0x1E0`), else his gang `+0x74` (lists `+0x13C` / `+0x15C`)
/// is the owner; true when the owner lists him in none of those (no owner: false, not ticked).
fn dying_hood_unlisted(w: &World, id: ObjId) -> bool {
    use crate::patrol::officer::link_obj;
    let has = |o: ObjId, lists: &[&str]| lists.iter().any(|l| w.obj(o).child_list(l).contains(&id));
    if let Some(l) = link_obj(w, id, "+0xBC") {
        !has(l, &["hoods"])
    } else if let Some(t) = link_obj(w, id, "+0xC0") {
        !has(t, &["hoods_a", "hoods_b"])
    } else if let Some(g) = link_obj(w, id, "+0x74") {
        !has(g, &["hoods_a", "hoods_b"])
    } else {
        false
    }
}

/// `Police_tick` 0x56CDE0 and `Fbi_tick` 0x4F3CC0 (slot `+0x4C` of the civilian parts of game `+0x29C` /
/// `+0x2A0`), run in the slow half after the gangs, including their patrol and squad goals.
pub fn police_fbi_slow(w: &mut World, r: &mut PeopleRun) {
    // detectives / leaders with their squads: sim::patrol::squad (goal engines 0x516A70 / 0x425A90, patrols.md)
    crate::patrol::squad::police_fbi_tick(w, r, Default::default());
}

/// `Police_tick_vehicles` 0x56CD30 and `Fbi_tick_vehicles` 0x4F3C80 in the fast half: tick every patrol car
/// returned by `patrol::patrol_cars` through the shared vehicle runner.
pub fn police_fbi_vehicles(w: &mut World, st: &mut TickState) {
    for id in crate::patrol::patrol_cars(w) {
        vehicle_tick(w, st, id);
    }
}

/// `Gang_tick_vehicles` 0x6D7AD0: the cars of the accountant (`+0x488` → `+0xAC`) and the lawyer (`+0x48C` →
/// `+0xEC`), every car of the gang list `+0x19C`, and the cars of each lieutenant (lists `+0xFC`, `+0x11C`, his
/// `+0x220`).
fn gang_vehicles(w: &mut World, st: &mut TickState, gang: ObjId) {
    let mut cars = Vec::new();
    for f in ["t1a", "t1b"] {
        for &p in w.obj(gang).child_list(f) {
            cars.extend(w.staff_vehicle(p));
        }
    }
    cars.extend(w.obj(gang).child_list("vehicles").iter().copied());
    for f in ["t1f_a", "t1f_b"] {
        for &l in w.obj(gang).child_list(f) {
            cars.extend(w.obj(l).child_list("vehicles").iter().copied());
        }
    }
    for (k, &id) in cars.iter().enumerate() {
        super::vehicle_run::prefetch_vehicles(w, &st.map, &cars, k);
        vehicle_tick(w, st, id);
    }
}

/// Hook: slot `+0x38` of one vehicle (trucks / cars `Vehicle_tick` 0x611300 then the facing frames (verified,
/// `tick::vehicle_frames`); trams `Tram08_tick` 0x621020). Helper "router" (the vehicle router and road driving,
/// tick/vehicle.rs) replaces the stubbed common part.
pub fn vehicle_tick(w: &mut World, st: &mut TickState, id: ObjId) {
    if w.is_removed(id) {
        return;
    }
    match w.obj(id).class {
        Class::Truck | Class::Car => {
            crate::draw_probe::mark_obj(0x611300, w, id);
            // Vehicle_tick 0x611300 + Vehicle_move way-points (tick::vehicle_run; tile slots / drive plan TODO)
            super::vehicle_run::drive(w, st, id);
            road_vehicle_facing(w, id);
        }
        Class::Tram => {
            crate::draw_probe::mark_obj(0x621020, w, id);
            // Tram08_tick 0x621020 (tick::tram): entry wait, drive, facing, turn at the far edge
            if super::tram::pre(w, id, st) {
                crate::draw_probe::mark_obj(0x611300, w, id);
                super::vehicle_run::drive(w, st, id);
                super::tram::post(w, id, st);
            }
        }
        _ => return,
    }
    // the tile lists follow the vehicle at once (vt +4 `Vehicle_set_pos` 0x615E80 -> `Entity_set_pos` 0x7125C0 at each
    // tile change: the head of the new tile), so the vehicles ticked later see it there (run 30 J: the vehicle ahead
    // in `Vehicle_fill_slots` 0x6145C0, tick 1 trucks 0x81B / 0x87A)
    w.sync_tile(id);
    // run 34 A: the passengers hear "the car arrived" (code 6) from inside `Vehicle_move` 0x6121F0 case 2, so before
    // the people tick of the same Game_tick (tick 1899 of the real-set-up golden: a detective whose car stopped asks
    // for his door in that tick, and the door's moving part keeps the car from drawing its stride in the next one)
    crate::car_riders::deliver_out(w, st);
}

/// [`vehicle_tick`] of a truck or car with the drive parts given one by one (`vehicle_run::DriveCtx`; the export
/// step in the people tick). Returns false for the other classes (trams need the tick state: not done).
pub fn road_vehicle_tick(w: &mut World, cx: &mut super::vehicle_run::DriveCtx, id: ObjId) -> bool {
    if w.is_removed(id) {
        return true;
    }
    if !matches!(w.obj(id).class, Class::Truck | Class::Car) {
        return false;
    }
    super::vehicle_run::drive_with(w, cx, id);
    road_vehicle_facing(w, id);
    w.sync_tile(id);
    true
}

/// The facing frames after the drive of a truck / car (`Car0D_tick` 0x5FA320 / the truck's tick).
fn road_vehicle_facing(w: &mut World, id: ObjId) {
    let car = w.obj(id).class == Class::Car;
    // an FBI car made by the base constructor ticks with Vehicle_tick alone (no Car0D_tick facing)
    if w.bare_vehicles.contains(&id) {
        return;
    }
    let templates = w.values.vehicle_templates;
    let o = w.obj_mut(id);
    // template +0x120: trucks game +0x2507, cars +0x24E6 + 11 × kind; byte 0 = direction count
    let kind = match &o.data {
        ObjData::Car(c) => c.kind as usize,
        _ => 0,
    };
    let t0 = if car { templates.get(kind * 11).copied() } else { templates.get(0x2507 - 0x24E6).copied() };
    let count = t0.unwrap_or(8).max(1);
    let v = match &mut o.data {
        ObjData::Truck(t) => &mut t.base,
        ObjData::Car(c) => &mut c.base,
        _ => unreachable!(),
    };
    let (e, f) = super::vehicle_frames(v.f_48[2], v.f_48[3] as i8, count);
    v.base.f_0e = e;
    v.base.f_10 = f;
    if car {
        v.base.f_0f = 0;
    }
}

/// The train (`Train09_tick` 0x52B8C0, verified: `tick::train`) on the world's train object and its carriages.
fn train_step(w: &mut World, st: &mut TickState) {
    let id = w.lists.train;
    let cars: Vec<ObjId> = w.obj(id).child_list("carriages").to_vec();
    let ObjData::Train(t) = &w.obj(id).data else { return };
    let e = &t.base.base;
    let mut tr = Train {
        pos: train::Pos { x: e.pos.x, y: e.pos.y, sub_x: e.pos.f_4 as i8, sub_y: e.pos.f_5 as i8 },
        facing: e.f_0e,
        frame: e.f_0f,
        facing2: e.f_10,
        // +0x54 (flicker bits): the saved byte, unpacked by the vehicle loader 0x610430 (train load 0x52B570; run 30 J:
        // the emulated first tick draws 4, not 6)
        flags: super::vehicle_run::unpack_54(t.base.b_0),
        id: t.base.f_64.0[7],
        f48: t.base.f_48[0],
        stop_at: t.f_164 as i32,
        creep_to: t.f_168 as i32,
        station_row: t.f_16c as i32,
        dwell: t.f_170 as i16,
        speed: t.f_172 as i16,
        state: t.f_174,
        accel_wait: t.f_175,
        brake_wait: t.f_176,
        dir: t.f_178,
        stopped: t.f_17c,
        carriages: t.f_190,
    };
    let mut cs = [Carriage::default(); 4];
    for (k, &c) in cars.iter().take(4).enumerate() {
        if let ObjData::TrainCarriage(v) = &w.obj(c).data {
            let e = &v.base.base;
            cs[k] = Carriage {
                pos: train::Pos { x: e.pos.x, y: e.pos.y, sub_x: e.pos.f_4 as i8, sub_y: e.pos.f_5 as i8 },
                facing: e.f_0e,
                frame: e.f_0f,
                flags: super::vehicle_run::unpack_54(v.base.b_0),
                id: v.base.f_64.0[7],
                f48: v.base.f_48[0],
            };
        }
    }
    let map = &st.map;
    let va = &st.vehicle_anims;
    let on_map = |x: i16, y: i16| map.tile(x.into(), y.into()).is_some();
    let tf = |f: u8| va.frames(15, 0, f);
    let cf = |f: u8| va.frames(6, 0, f);
    let tpl = w.values.vehicle_templates;
    let mut next_id = w.game.city.g_16f4;
    let mut env = TrainEnv {
        blocks_h: w.game.city.blocks_h as i32,
        column: w.game.chunk0.g_2dc as i32,
        next_id: &mut next_id,
        on_map: &on_map,
        train_frames: &tf,
        carriage_frames: &cf,
        train_template4: tpl[5 * 11 + 4],
        carriage_template4: tpl[6 * 11 + 4],
    };
    let id0 = tr.id;
    train::train_tick(&mut tr, &mut cs, &mut env, &mut w.rng);
    let reentered = tr.id != id0;
    w.game.city.g_16f4 = next_id;
    if let ObjData::Train(t) = &mut w.obj_mut(id).data {
        let e = &mut t.base.base;
        e.pos.x = tr.pos.x;
        e.pos.y = tr.pos.y;
        e.pos.f_4 = tr.pos.sub_x as u8;
        e.pos.f_5 = tr.pos.sub_y as u8;
        (e.f_0e, e.f_0f, e.f_10) = (tr.facing, tr.frame, tr.facing2);
        t.base.f_64.0[7] = tr.id;
        t.base.f_48[0] = tr.f48;
        t.f_164 = tr.stop_at as u32;
        t.f_168 = tr.creep_to as u32;
        t.f_16c = tr.station_row as u32;
        t.f_170 = tr.dwell as u16;
        t.f_172 = tr.speed as u16;
        (t.f_174, t.f_175, t.f_176) = (tr.state, tr.accel_wait, tr.brake_wait);
        t.f_178 = tr.dir;
        t.f_17c = tr.stopped;
        t.f_190 = tr.carriages;
        t.base.b_0 = super::vehicle_run::pack_54(tr.flags);
    }
    w.sync_game_id(id);
    if reentered {
        // run 69 c: `Train09_reenter` 0x52B680 writes the new start position by plain stores; only the move's
        // `Entity_set_pos` (when the tile row y changes) lists the train again. The set_pos that took it off the map
        // just before left it on no list, so the train is on no tile list until its first row change (emulator after a
        // reload of Week 25.011 + a week + 7300 ticks: re-entry at (167, 0) on tick 8, first listed on (167, 1) at
        // tick 20; the street view does not draw it in between)
        w.unlink_until_moved(id);
    }
    for (k, &c) in cars.iter().take(4).enumerate() {
        if let ObjData::TrainCarriage(v) = &mut w.obj_mut(c).data {
            v.base.b_0 = super::vehicle_run::pack_54(cs[k].flags);
            let e = &mut v.base.base;
            e.pos.x = cs[k].pos.x;
            e.pos.y = cs[k].pos.y;
            e.pos.f_4 = cs[k].pos.sub_x as u8;
            e.pos.f_5 = cs[k].pos.sub_y as u8;
            (e.f_0e, e.f_0f) = (cs[k].facing, cs[k].frame);
            v.base.f_64.0[7] = cs[k].id;
            v.base.f_48[0] = cs[k].f48;
        }
        w.sync_game_id(c);
    }
}

/// The pending `World::tile_marks` onto the tick's map, in order.
fn apply_tile_marks(w: &mut World, st: &mut TickState) {
    for m in w.tile_marks.drain(..) {
        if let Some(mut t) = st.map.tile_mut(m.x.into(), m.y.into()) {
            t.flags2c = (t.flags2c & !m.clear) | m.set;
        }
    }
}
