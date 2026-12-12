// SPDX-License-Identifier: GPL-3.0-or-later
//! The objects of a new city that the step records describe but the build did not put into the [`World`] (run 32
//! piece I): the civilians of step 15 (`Civilian_ctor` 0x5D1D20 + `Civilian_init` 0x5D1FB0, game list `+0x04`).
//! No draws: the records come from the draw-exact steps ([`super::people::people`]).

use crate::judge::Person15Init;
use crate::person::CivilianInit;
use crate::world::{Class, ObjData, ObjId, World};
use formats::save::objects::chunks::{Junction, Marker};
use formats::save::objects::person::Civilian;

/// The class templates the new objects copy their constructor defaults from (taken from the scenario before
/// [`super::template::template`] empties it). Checked against the raw object bytes of EmuNewCity8 nc33c s2 / opp2
/// (run 49 E, `run33_newcity::actor_bits_against_emulator_objects`): every saved Actor / Person / Civilian field of
/// the civilians, Person18s, groups, judges, attorneys and owners equals (the civilians' and groups' body / sex /
/// name group bits were the template's before: now written, [`place_civilians`], [`place_groups`]); the flocks'
/// kind 6 and `+0x18` (no marker) too. Run 49 E3 (`run49_newcity_vehicles`, the 11 dumps): every vehicle base field
/// of the free trucks / cars and the trams (entity, `+0x18`, `+0x24`, `+0x48..+0x60`, `+0x64` dwords, the 12 tile
/// slots, `+0x114`, `+0x128`, `+0x12C`, `+0x13C`, `+0x140`, `+0x144`, `+0x158`; the car's kind `+0x164`) and the FBI
/// agents' Actor / Civilian fields, `+0x70..+0x73` and `+0x90` equal (the agents' `+0x58`, anim, `+0x11` and `+0x90`
/// were the template's before, [`place_fbi`]). Not compared: the tram's own fields `+0x164..` (the dump stops at
/// `+0x180`).
#[derive(Debug, Clone, Default)]
pub struct Protos {
    pub civilian: Option<Civilian>,
    /// A bird flock (game list `+0xC4`, the save's "junction" objects) and a follower (`Marker`).
    pub flock: Option<Junction>,
    pub follower: Option<Marker>,
    /// A tram (list `+0x21C`).
    pub tram: Option<formats::save::objects::vehicle::Tram>,
    /// A group leader (type 0x23, list `+0x44`) and a group member (type 0x19).
    pub group: Option<formats::save::objects::person::Type23>,
    pub member: Option<formats::save::objects::person::Civilian>,
    /// A judge (type 0x15, list `+0xE4`), an attorney (0x16, `+0x104`) and a Person18 (0x18, list `+0x04`): their
    /// Civilian parts are the templates of the step-16 / 17 people (run 33 C).
    pub judge: Option<Civilian>,
    pub attorney: Option<Civilian>,
    pub person18: Option<formats::save::objects::person::Type18>,
    /// The mayor (type 0x20, game `+0x2A4`).
    pub mayor: Option<formats::save::objects::person::Type20>,
    /// A hood (type 0x1D) and a lieutenant's grid (type 0x1F, cleared): the gang members of step 22.
    pub hood: Option<formats::save::objects::person::Hood>,
    pub lt_grid: Option<formats::save::objects::BitGrid>,
    /// The FBI (type 0x22, game `+0x2A0`) with its child list names, and an FBI agent (type 0x13).
    pub fbi: Option<(formats::save::objects::person::Type22, Vec<&'static str>)>,
    pub agent: Option<formats::save::objects::person::Type13>,
}

impl Protos {
    pub fn from_scenario(w: &World) -> Protos {
        let civilian = w.lists.residents.iter().find_map(|&o| match &w.obj(o).data {
            ObjData::Civilian(c) => Some((**c).clone()),
            _ => None,
        });
        let flock = w.lists.junctions.iter().find_map(|&o| match &w.obj(o).data {
            ObjData::Junction(j) => Some((**j).clone()),
            _ => None,
        });
        let follower = flock.as_ref().and_then(|j| j.b.as_deref().or(j.c.as_deref()).cloned());
        let tram = w.lists.trams.iter().find_map(|&o| match &w.obj(o).data {
            ObjData::Tram(t) => Some((**t).clone()),
            _ => None,
        });
        let group = w.lists.t23.iter().find_map(|&o| match &w.obj(o).data {
            ObjData::T23(t) => Some((**t).clone()),
            _ => None,
        });
        let member = w.objects.iter().find_map(|o| match &o.data {
            ObjData::T19(p) => Some(p.base.clone()),
            _ => None,
        });
        let judge = w.lists.t15.iter().find_map(|&o| match &w.obj(o).data {
            ObjData::T15(t) => Some(t.base.clone()),
            _ => None,
        });
        let attorney = w.lists.t16.iter().find_map(|&o| match &w.obj(o).data {
            ObjData::T16(t) => Some(t.base.clone()),
            _ => None,
        });
        let person18 = w.objects.iter().find_map(|o| match &o.data {
            ObjData::T18(t) => Some((**t).clone()),
            _ => None,
        });
        let mayor = w.lists.t20.and_then(|o| match &w.obj(o).data {
            ObjData::T20(t) => Some((**t).clone()),
            _ => None,
        });
        let hood = w.objects.iter().find_map(|o| match &o.data {
            ObjData::Hood(h) if h.base.base.base.base.base.kind == 0x1D => Some((**h).clone()),
            _ => None,
        });
        let lt_grid = w.objects.iter().find_map(|o| match &o.data {
            ObjData::T1F(p) => Some(formats::save::objects::BitGrid { w: p.grid.w, h: p.grid.h, data: vec![0; p.grid.data.len()].into() }),
            _ => None,
        });
        let fbi = w.lists.t22.and_then(|o| match &w.obj(o).data {
            ObjData::T22(t) => Some(((**t).clone(), w.obj(o).children.iter().map(|c| c.field).collect())),
            _ => None,
        });
        let agent = w.objects.iter().find_map(|o| match &o.data {
            ObjData::T13(t) => Some((**t).clone()),
            _ => None,
        });
        Protos { civilian, flock, follower, tram, group, member, judge, attorney, person18, mayor, hood, lt_grid, fbi, agent }
    }
}

/// A gang member as `Game_new_city` leaves him (run 33 C; EmuNewCity6 `nc29e/set1.members`, hoods 10): the
/// template hood with the init's fields, type `kind`, standing at `pos` (sub-tile 0x30, 0x30) with that home,
/// `+0x84` / `+0xA0` bits 0-4 / `+0x9D` / loyalty added from `bits`, wage paid = wage demanded = `wage`, attitude per gang = hostility -
/// fear + (`own` towards gang `g`, `other` towards the rest), suspicion 0, no weapon.
#[allow(clippy::too_many_arguments)]
fn member_hood(
    t: &formats::save::objects::person::Hood,
    i: &super::hq::HoodInit,
    kind: u8,
    pos: (i32, i32),
    g: usize,
    bits: (u32, u8, u8, u8),
    wage: i32,
    attitude: (u8, u8),
    layout: formats::save::header::Layout,
    serial: &mut i16,
) -> formats::save::objects::person::Hood {
    let (flags, bits_a0, f_9d, loyalty_add) = bits;
    let (own, other) = attitude;
    let mut h = t.clone();
    h.skills = i.skills;
    h.weapon = 0;
    h.bits_b8 = 0;
    h.f_c6 = 0;
    h.f_c8 = 0;
    let hb = &mut h.base;
    hb.flags = flags;
    hb.bits_a0 = bits_a0;
    hb.nickname = i.nickname;
    // the week tail's hood weekly: + loyalty_add, clamped (run 34 L: EmuNewCity8 fe4 / hum2, a 255)
    hb.loyalty = i.loyalty.saturating_add(loyalty_add);
    hb.intelligence = i.intelligence;
    hb.suspicion = 0;
    hb.wage_paid = wage as u16;
    hb.wage_demanded = wage as u16;
    hb.f_9d = f_9d;
    hb.routes.clear();
    let civ = &mut hb.base;
    civ.seen_by_gang = crate::gang_slots::GangBytes::ZERO;
    civ.f_60 = i.facing;
    civ.street_kind = 0x29;
    // a new route (`Person_init` 0x402B80 under `Civilian_init`: `Order_ctor` 0x568670, id = the order serial):
    // the lieutenant queues his orders on it
    civ.base.anim = if kind == 0x1C { 0 } else { 15 };
    civ.base.route = Some(formats::save::objects::person::Route { head: crate::tick::people::new_order(serial), steps: vec![] });
    let a = &mut civ.base.base;
    a.base.kind = kind;
    // run 34 L: the whole sprite word (EmuNewCity8 with the real sprite tables; the older runs without them kept only
    // the facing part)
    a.base.f_0c = i.sprite as u16;
    a.base.f_0e = 0;
    a.base.f_0f = 0;
    a.base.f_10 = 0;
    // state `+0x11` = 2 and animation `+0x59` = 15 (the members; the HQ lieutenant 0, 0)
    a.base.f_11 = if kind == 0x1C { 0 } else { 2 };
    a.base.pos = formats::save::objects::Pos { x: pos.0 as i16, y: pos.1 as i16, f_4: 0x30, f_5: 0x30 };
    a.f_3e = crate::map_size::coord_of(pos.0);
    a.f_3f = crate::map_size::coord_of(pos.1);
    a.tick_counter = i.b44;
    a.hostility = crate::gang_slots::GangBytes::from_le_bytes(i.hostility);
    a.fear = crate::gang_slots::GangBytes::from_le_bytes(i.fear);
    let att: [u8; 4] = std::array::from_fn(|k| i.hostility[k].wrapping_sub(i.fear[k]).wrapping_add(if k == g { own } else { other }));
    a.attitude = crate::gang_slots::GangBytes::from_le_bytes(att);
    a.face = i.face.0;
    a.face_part = i.face.1;
    a.game_id = i.id as u32;
    a.bits_24b = 0;
    let (sex_i, group_i) = crate::new_game::sex_group_index(layout);
    let b = &mut a.bits_24.0;
    if b.len() > group_i {
        b.iter_mut().for_each(|x| *x = 0);
        let f = i.body;
        b[0] = (f & 0x3F) as u8;
        b[1] = (f >> 6 & 3) as u8;
        b[2] = (f >> 8 & 7) as u8;
        b[3] = (f >> 11 & 1) as u8;
        b[4] = (f >> 12 & 7) as u8;
        b[sex_i] = i.flags & 1;
        b[group_i] = i.flags >> 1 & 0xF;
    }
    h
}

/// A fresh type-0x1C part around a hood (garage empty, no lists; as `actions::new_lieutenant`).
fn type1c(h: formats::save::objects::person::Hood) -> formats::save::objects::person::Type1C {
    formats::save::objects::person::Type1C {
        garage: formats::save::objects::vehicle::Garage { f_4: 0, cars: vec![], trucks: vec![] },
        base: h,
        f_134: 0,
        f_138: 0,
        f_13c: 0,
        hoods: vec![],
        routes: vec![],
        b_0: 0,
    }
}

/// Steps 20-22's gang people as World objects (run 33 C: before, only their init records were kept, and a new
/// city's gangs had nobody to give orders to). Per gang `g` (EmuNewCity6 `nc29e/set1.members`):
/// - the HQ pass's lieutenant (type 0x1C, gang list `+0x1BC`, World `t1c`) on the HQ building, made its
///   controller; `+0x84` = 0x20000 | 0x100 << g | g, `+0x9D` = 100, attitude h - f + 50 (+20 outside territory); he runs
///   the HQ (run 34 L: `+0x150` bit 0, and `+0x138` = the week tail's takings that `Gangster_week`
///   0x4C3AA0 moved there from `+0x134`, written by the build after `Block_week` (run 34 T, `week_tail::block_weeks`);
///   without the bit the first `Week_end` turned him into a plain hood and the HQ lost its controller);
/// - 0x6CC190's boss (type 0x1F, gang list `+0xFC`, World `t1f_a`) at the HQ centre, `+0xC0` = himself;
/// - the second (type 0x1D) in the boss's list `+0x1A0` (World `hoods_a`), `+0xC0` = the boss;
/// - the `n - 2` further hoods (type 0x1D) in the gang's pool `+0x13C` (World `hoods_a`);
///
/// the members' `+0x84` = 0x220F00 | g, `+0x9D` = 101, loyalty + 4, sprite word = its facing part, attitude h - f + 100 (boss 10) towards
/// their gang and + 120 (boss 30) towards the others; everyone's `+0x74` = the gang, home = his position, wage paid
/// = demanded = `hoods::wage_demand` (as `people::start_wage_bill`). The lieutenant classes' own fields are a fresh
/// lieutenant's (`actions::new_lieutenant`): checked (run 49 E) on the EmuNewCity8 `.members` of nc33c s2 / s6 /
/// opp2: `+0x134..+0x13C`, `+0x150`, `+0x174..+0x19C`, `+0x27C` (MEMBER rows of the goldens), the boss's slot
/// count `+0x240`, `+0x244`, `+0x17C`, `+0x180` = 0, the garage `+0xD0` = 0 with empty lists, the grid `+0x160`
/// 40 × 32 (0xA0 bytes; its bits are not in the dump, the port's are clear). Returns the new objects.
pub fn place_gang_members(
    w: &mut World,
    protos: &Protos,
    gangs: &[super::start::GangStart],
    members: &[super::people::GangMembers],
    lieutenant_serials: &[i16],
) -> Vec<ObjId> {
    use crate::hoods::{wage_demand, Abilities, HoodClass, WageInputs};
    use crate::patrol::officer::set_link;
    use formats::save::objects::person::Type1F;
    let Some(t) = &protos.hood else { return vec![] };
    let layout = w.layout;
    let mut serial = w.order_serial;
    let mut out = vec![];
    let wage = |class, p: &super::hq::HoodInit, g: usize| {
        wage_demand(&WageInputs {
            class,
            abilities: Abilities { intelligence: p.intelligence, skills: Some(p.skills) },
            hostility: p.hostility[g & 3],
            fear: p.fear[g & 3],
        })
    };
    for (g, (gs, m)) in gangs.iter().zip(members).enumerate() {
        let Some(gang) = w.gangs.get(g).map(|s| s.boss) else { continue };
        let gi = g as u32;
        let (centre, building) = (gs.site.centre, gs.site.building);
        // the HQ lieutenant
        let lt = &gs.lieutenant;
        // his route serial was taken before `Population_week` (`build.rs`'s `lieutenant_serials`): in the emulated new
        // city his `Person_init` serial (2 571..2 574) comes before the pool hoods' (2 575..), though his object is
        // made here, after the pool
        let mut lt_serial = match lieutenant_serials.get(g) {
            Some(&s) => s,
            None => {
                let s = serial;
                serial = serial.wrapping_add(1);
                s
            }
        };
        let mut h = member_hood(t, lt, 0x1C, building, g, (0x20000 | (0x100u32.checked_shl(g as u32).filter(|_| g < 4).unwrap_or(0)) | gi, 0, 100, 0), wage(HoodClass::Gangster, lt, g), (70, 70), layout, &mut lt_serial);
        // At 0x6D8DA7 the runner is still at his random placement. 0x4DB6A0
        // checks territory there (0x6096B0) before this gang claims its HQ.
        // Only the earlier gangs' blocks count. The returned byte wraps.
        if let Some((x, y)) = lt.pos {
            for other in 0..g.min(4) {
                let grid = crate::week::territory_grid(crate::week::gang_data(w, other));
                if crate::territory::bit(grid, i32::from(x) / 5, i32::from(y) / 5) {
                    let attitude = &mut h.base.base.base.base.attitude[other];
                    *attitude = attitude.wrapping_sub(20);
                }
            }
        }
        let mut runner = type1c(h);
        runner.b_0 = 1;
        // the HQ pass drops the runner's own route (`+0x54` = NULL in the emulated type-0x1C; the serial stays taken)
        runner.base.base.base.base.route = None;
        let hq = w.add_object(Class::T1C, ObjData::T1C(Box::new(runner)), Some((gang, "t1c")));
        // gangs 4..7: "known to his own gang" beside the record (run 82 z; `0x100 << g` would hit the marker counts)
        if g >= 4 {
            crate::gang_bits::hood_mark(w, hq, g);
        }
        set_link(w, hq, "+0x74", Some(gang));
        if let Some((bi, k)) = crate::building_window::tile_index(w, building.0 as i16, building.1 as i16) {
            if let Some(l) = w.tile_links.iter_mut().find(|l| l.block as usize == bi && usize::from(l.tile) == k) {
                if l.f_2c.obj().is_none() {
                    l.f_2c = crate::world::Ref::To(hq);
                }
            }
        }
        out.push(hq);
        // the boss lieutenant
        // `+0x9C` + 4 against the records: the emulator's members have it. The only + 4 rule found is the hoods'
        // weekly virtual `+0x50` base `HoodBase_week` 0x460300 (wage paid = demanded → gap 0 → loyalty + 4,
        // `hoods::wage_week`), reached in the week tail through the members' `+0x50` = `Gangster_week` 0x4C3AA0
        // (0x1C / 0x1F; run 49 E2, decompile): with `+0x150` bit 0 clear it runs `Hood_week` 0x6F9950 →
        // `HoodBase_week` (+ 4) for him and his hoods; with the bit set (running a business: the HQ runner above,
        // `b_0 = 1`) it takes the takings branch instead and never calls `HoodBase_week`, so the runner keeps his
        // record value (goldens: + 0). Code-read; the values are the goldens' (MEMBER rows `+0x9C`).
        // The first `Gang_week_update` runs `HoodBase_week` on the 0x6CC190 boss, second and pool hoods. Their
        // fresh `+0xA0` week counter therefore ages once; the HQ runner takes the business branch and stays at zero.
        let bits = (0x220F00 | gi, crate::hoods::age_a0(0), 101, 4);
        let h = member_hood(t, &m.boss, 0x1F, centre, g, bits, wage(HoodClass::Lieutenant, &m.boss, g), (10, 30), layout, &mut serial);
        let boss = Type1F {
            // `Person_init`'s route is taken (the serial) and then dropped: the emulated save's 0x6CC190 people
            // (the boss 0x1F, the second and the hoods) have `+0x54` = NULL like the HQ runner (gang members stand
            // in the HQ and queue no walk); the port kept the route (48 leaves + its refs)
            base: { let mut t1 = type1c(h); t1.base.base.base.base.route = None; t1 },
            f_244: 0,
            slots: vec![],
            // the original's constructor 0x48C950 writes `+0x240` = 0 (emulated), not -1
            slots_none: false,
            f_178: 0,
            f_179: 0,
            f_174: 0,
            f_184: 0,
            f_188: 0,
            f_18c: 0,
            f_190: 0,
            f_194: 0,
            f_198: 0,
            f_19c: 0,
            f_27c: 0,
            grid: protos.lt_grid.clone().unwrap_or(formats::save::objects::BitGrid { w: 0, h: 0, data: vec![].into() }),
            blob: formats::save::objects::Blob(vec![]),
            plans_a: vec![],
            plans_b: vec![],
            hoods_a: vec![],
            hoods_b: vec![],
            type1c: vec![],
            vehicles: vec![],
            f_17c: 0,
            f_180: 0,
            g_79be28: 0,
        };
        let b = w.add_object(Class::T1F, ObjData::T1F(Box::new(boss)), Some((gang, "t1f_a")));
        set_link(w, b, "+0x74", Some(gang));
        set_link(w, b, "+0xC0", Some(b));
        // Gang_new_city_members' Hood1F gets the same first-name team label as Lieutenant_from_hood 0x499F80:
        // first name + "' team" when it ends in s, otherwise + "'s team" (run 14 hoodlist emulator golden).
        if let Some(name) = crate::actions::team_name_from_assets(w, b) {
            if let ObjData::T1F(p) = &mut w.obj_mut(b).data {
                p.blob = formats::save::objects::Blob(name);
            }
        }
        out.push(b);
        // the second, in the boss's squad
        let mut h = member_hood(t, &m.second, 0x1D, centre, g, bits, wage(HoodClass::Hood, &m.second, g), (100, 120), layout, &mut serial);
        h.base.base.base.route = None;
        let s = w.add_object(Class::Hood, ObjData::Hood(Box::new(h)), Some((b, "hoods_a")));
        set_link(w, s, "+0x74", Some(gang));
        set_link(w, s, "+0xC0", Some(b));
        out.push(s);
        // the pool
        for i in &m.hoods {
            let mut h = member_hood(t, i, 0x1D, centre, g, bits, wage(HoodClass::Hood, i, g), (100, 120), layout, &mut serial);
            h.base.base.base.route = None;
            let o = w.add_object(Class::Hood, ObjData::Hood(Box::new(h)), Some((gang, "hoods_a")));
            set_link(w, o, "+0x74", Some(gang));
            out.push(o);
        }
    }
    w.order_serial = serial;
    w.reindex();
    out
}

/// Apply the fields that Step 16d's `Type22_ctor` 0x4F36C0 initializes on a cloned prototype: the FBI byte is
/// written to Garage `+4`, while the FBI purge-cycle flag `+0x16C` and constructor-owned lists / gang tables start
/// empty. The ctor sets `+0x16C` to zero; carrying it from the scenario prototype changes the first FBI purge cycle.
fn init_fbi_head_ctor_fields(
    head: &mut formats::save::objects::person::Type22,
    b4: u8,
    pos: &formats::save::objects::Pos,
) {
    head.garage.f_4 = b4;
    head.garage.cars.clear();
    head.garage.trucks.clear();
    head.pos = pos.clone();
    head.f_15e = crate::gang_slots::GangBytes::ZERO;
    head.f_162 = crate::gang_slots::GangBytes::ZERO;
    head.f_166 = crate::gang_slots::GangBytes::ZERO;
    head.f_190 = Default::default();
    head.f_170 = Default::default();
    head.f_16c = 0;
    head.events.clear();
    head.type14.clear();
    head.type13.clear();
    head.vehicles.clear();
}

/// Step 16d: the FBI head (`Type22_ctor` 0x4F36C0, game `+0x2A0`) on the FBI building's tile `pos` (made its
/// controller) with his `Constants.fbi_agents` agents (type 0x13, child list `type13`, at his position), from the
/// records of [`super::steps::fbi_head_init_full`]. The agents' law stats go to `+0x70..+0x73` (not in the dump),
/// their facing `+0x60` is 0. Returns the head.
pub fn place_fbi(w: &mut World, protos: &Protos, pos: (i32, i32), fbi: &super::steps::FbiInit) -> Option<ObjId> {
    use crate::world::ChildList;
    let (t, fields) = protos.fbi.as_ref()?;
    let p = formats::save::objects::Pos { x: pos.0 as i16, y: pos.1 as i16, f_4: 0x30, f_5: 0x30 };
    let mut serial = w.order_serial;
    let mut head = t.clone();
    head.base = crate::judge::court_civilian(t.base.clone(), &fbi.head, 0x22, w.layout, &mut serial, p.clone(), true);
    init_fbi_head_ctor_fields(&mut head, fbi.b4, &p);
    let id = w.add_object(Class::T22, ObjData::T22(Box::new(head)), None);
    w.obj_mut(id).children = fields.iter().map(|&field| ChildList { field, ids: vec![] }).collect();
    if let Some(a) = &protos.agent {
        for (i, stats) in &fbi.agents {
            let mut ag = a.clone();
            ag.base = crate::judge::court_civilian(a.base.clone(), i, 0x13, w.layout, &mut serial, p.clone(), true);
            // facing `+0x60` = 0 (EmuNewCity8 Opponents-2 run: every agent; their hostility / fear / attitude equal)
            ag.base.f_60 = 0;
            ag.f_70 = stats.f70;
            ag.f_71 = stats.shooting;
            ag.f_72 = stats.dodge;
            ag.f_73 = stats.weapon;
            ag.routes.clear();
            // run 49 E3 (raw bytes of the 11 EmuNewCity8 dumps, `run49_newcity_vehicles`): as the policemen
            // (`police_week::build_policeman`) the body set `+0x58` is the weapon and the bit field `+0x90` is 0 (the
            // template's was 0x222222); the FBI head's weekly (agents' `Civilian_week`, then `+0x11` = 2 and anim
            // `+0x59` = `Sprite_anim_index(+0x58, 2)`, `objects_week::week_anim`) leaves its marks on the agents
            ag.base.base.f_58 = stats.weapon;
            ag.bits_90 = [0; 3];
            crate::objects_week::week_anim(&mut ag.base, &w.tables.actions);
            w.add_object(Class::T13, ObjData::T13(Box::new(ag)), Some((id, "type13")));
        }
    }
    w.order_serial = serial;
    w.lists.t22 = Some(id);
    super::owners::set_person_controller(w, pos, id);
    w.reindex();
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use formats::save::header::Layout;
    use formats::save::objects::{person::Type22, vehicle::Garage, Pos};

    #[test]
    fn new_city_fbi_head_clears_cloned_purge_flag() {
        let pos = Pos { x: 12, y: 34, f_4: 0x30, f_5: 0x30 };
        let mut head = Type22 {
            garage: Garage { f_4: 0xF8, cars: vec![], trucks: vec![] },
            base: crate::world::ctor_civilian(Layout::Saved),
            pos: Pos { x: -1, y: -1, f_4: 0x30, f_5: 0x30 },
            f_15e: crate::gang_slots::GangBytes::from_u32(0x0102_0304),
            f_162: crate::gang_slots::GangBytes::from_u32(0x0102_0304),
            f_166: crate::gang_slots::GangBytes::from_u32(0x0102_0304),
            f_190: Default::default(),
            f_170: Default::default(),
            f_16c: 1,
            events: vec![],
            type14: vec![],
            type13: vec![],
            vehicles: vec![],
        };

        init_fbi_head_ctor_fields(&mut head, 0x42, &pos);

        assert_eq!(head.garage.f_4, 0x42);
        assert_eq!((head.pos.x, head.pos.y), (12, 34));
        assert_eq!(head.f_16c, 0);
        assert_eq!(head.f_15e, crate::gang_slots::GangBytes::ZERO);
        assert_eq!(head.f_162, crate::gang_slots::GangBytes::ZERO);
        assert_eq!(head.f_166, crate::gang_slots::GangBytes::ZERO);
    }
}

/// The tiles' entity lists (tile `+0x20`) as the original leaves them: every person and vehicle joined its tile's
/// list at the head when it was made, so a list holds its entities newest first. The new city's objects are not in
/// the World in creation order (the build adds them in several passes), so the order is taken from the ids, which
/// count up in creation order (game `+0x16F4`); the bird flocks (no id) come between the groups (step 13) and the
/// civilians (step 15); objects without id first. Checked (run 49 E, `newcity_objs_cmp.py --r33` on nc33c s2 /
/// opp2): 1774 / 1752 tile lists equal, among them the FBI agents' (opp2).
///
/// Run 49 E3: the patrol policemen (police list `+0x138`, `type12.1`) joined their tiles in list order, not in id
/// order (the patrols week moves them onto their beats one after the other): their keys are their own ids sorted
/// and handed out in list order, so a later list entry lies nearer the head. Checked with the policemen tagged on
/// both sides (`newcity_objs_cmp.R33_LISTS` U / P / H / W / Y, `run33_newcity::dump`) on the nine dumps with the
/// police lists (nc33c opp2, nc34b s3 / s7, nc34l fe4 / h10b10 / hum2 / opp1 / opp3 / pw9): every policeman's
/// fields and every comparable tile list equal (before: 5 tiles with two patrol men in the other order).
pub fn join_tiles_in_creation_order(w: &mut World) {
    let first_civilian = w.lists.residents.iter().filter_map(|&o| w.obj(o).data.game_id()).min().unwrap_or(0);
    let mut order: Vec<(u64, ObjId)> = (0..w.objects.len() as u32)
        .map(ObjId)
        .map(|id| {
            let o = w.obj(id);
            let key = match o.class {
                Class::Junction => (u64::from(first_civilian) * 2).saturating_sub(1),
                _ => o.data.game_id().map_or(0, |g| u64::from(g) * 2),
            };
            (key, id)
        })
        .collect();
    if let Some(police) = w.lists.t21 {
        let patrols = w.obj(police).child_list("type12.1").to_vec();
        let at: std::collections::HashMap<ObjId, usize> = order.iter().enumerate().map(|(i, &(_, id))| (id, i)).collect();
        let mut keys: Vec<u64> = patrols.iter().filter_map(|id| at.get(id).map(|&i| order[i].0)).collect();
        keys.sort_unstable();
        for (&id, k) in patrols.iter().filter(|id| at.contains_key(id)).zip(keys) {
            order[at[&id]].0 = k;
        }
    }
    order.sort();
    let ids: Vec<ObjId> = order.into_iter().map(|(_, id)| id).collect();
    w.build_tile_people_in(&ids);
}

/// Step 16b: the mayor (`Type20_ctor` 0x4C2E20, game `+0x2A4`; init 0x4C2FD0 = [`super::steps::mayor_init`]) on the
/// city hall tile `pos` (sub-tile 0x30, 0x30), home = the tile, made its controller (the tile's `+0xAC`). Garage
/// `+4` = 0 and empty, `+0xB8` = 4 (EmuNewCity8 seed 1: id, position, hostility / fear / attitude, `+0x44`,
/// `+0x60`, `+0x64`, `+0x6C`, `+0xB8`; the ctor 0x4C2E20 writes `+0xB8` = 4; `Type20_load` 0x4C2F50 / 0x4C2F90 carry it). Returns the new
/// object (`None` without a template).
pub fn place_mayor(w: &mut World, protos: &Protos, pos: (i32, i32), m: &super::steps::MayorInit) -> Option<ObjId> {
    let t = protos.mayor.as_ref()?;
    let init = Person15Init {
        civilian: m.civilian.clone(),
        flags: m.flags,
        face: m.face,
        body: m.body,
        sprite: m.sprite,
        hostility: m.hostility,
        fear: m.fear,
        attitude: m.attitude,
    };
    let p = formats::save::objects::Pos { x: pos.0 as i16, y: pos.1 as i16, f_4: 0x30, f_5: 0x30 };
    let mut serial = w.order_serial;
    let mut o = t.clone();
    o.base = crate::judge::court_civilian(t.base.clone(), &init, 0x20, w.layout, &mut serial, p, true);
    o.garage.f_4 = 0;
    o.garage.cars.clear();
    o.garage.trucks.clear();
    o.f_b8 = 4;
    w.order_serial = serial;
    let id = w.add_object(Class::T20, ObjData::T20(Box::new(o)), None);
    w.lists.t20 = Some(id);
    super::owners::set_person_controller(w, pos, id);
    w.reindex();
    Some(id)
}

/// Step 16a: `Court_staff_top_up` 0x663080 on empty lists, the judges (`Person15_ctor` 0x486F90 + `Person15_init`,
/// list `+0xE4`) then the attorneys (`Person16_ctor` 0x4FBC70 + `Person16_init`, `+0x104`, with their `+0x70`), at
/// the court house (game `+0x2402`, `recs_23f0[3]`) as [`World::create_judge`] / [`World::create_attorney`] make
/// them ([`crate::judge::court_civilian`]; the routes take the order serial). EmuNewCity8 seed 1: positions, ids,
/// sprite, faces, hostility / fear / attitude, `+0x44`, `+0x60`, `+0x64`, `+0x6C`, `+0x70` equal.
pub fn place_court_staff(w: &mut World, protos: &Protos, judges: &[Person15Init], attorneys: &[(Person15Init, u8)]) -> Vec<ObjId> {
    use formats::save::objects::person::{Type15, Type16};
    let court = w.game.city.recs_23f0.get(3).cloned().unwrap_or_default();
    let pos = formats::save::objects::Pos { x: court.a as i16, y: court.b as i16, f_4: court.c, f_5: court.d };
    let on_map = crate::gang_ai_recruit::saved_tile(w, pos.x.into(), pos.y.into()).is_some();
    let mut serial = w.order_serial;
    let mut out = vec![];
    if let Some(t) = protos.judge.as_ref().or(protos.civilian.as_ref()) {
        for i in judges {
            let c = crate::judge::court_civilian(t.clone(), i, 0x15, w.layout, &mut serial, pos.clone(), on_map);
            let id = w.add_object(Class::T15, ObjData::T15(Box::new(Type15 { base: c, f_70: Default::default(), f_80: 0 })), None);
            w.lists.t15.push(id);
            out.push(id);
        }
    }
    if let Some(t) = protos.attorney.as_ref().or(protos.civilian.as_ref()) {
        for (i, f_70) in attorneys {
            let c = crate::judge::court_civilian(t.clone(), i, 0x16, w.layout, &mut serial, pos.clone(), on_map);
            let id = w.add_object(Class::T16, ObjData::T16(Box::new(Type16 { base: c, f_70: *f_70, f_74: Default::default() })), None);
            w.lists.t16.push(id);
            out.push(id);
        }
    }
    w.order_serial = serial;
    w.reindex();
    out
}

/// Step 17: the four Person18 (`Person18_ctor` 0x468AB0: Civilian ctor, type 0x18, `+0x70` Pos, cleared BitGrid
/// `+0x78` (40 × 32), `+0x88` = 0; virtual `+0x0C` = [`super::steps::person18_init`]) at `Tile_anchor` of tile
/// (1, 2) of the block `+0x2486 + 6g` (`sites`), sub-tile (0x30, 0x30) in `+0x70` and the position, home
/// `+0x3E/+0x3F` = the tile, appended to game list `+0x04` and made the tile's controller (the tile's virtual
/// `+0xAC`; [`super::owners::set_person_controller`]). Returns the new objects.
pub fn place_person18(w: &mut World, protos: &Protos, sites: &[(i32, i32); 4], inits: &[Person15Init]) -> Vec<ObjId> {
    use formats::save::objects::Pos;
    let Some(t) = &protos.person18 else { return vec![] };
    let mut serial = w.order_serial;
    let mut out = vec![];
    for (&(x, y), i) in sites.iter().zip(inits) {
        let pos = Pos { x: x as i16, y: y as i16, f_4: 0x30, f_5: 0x30 };
        let mut p = t.clone();
        p.base = crate::judge::court_civilian(t.base.clone(), i, 0x18, w.layout, &mut serial, pos.clone(), true);
        p.pos_70 = pos;
        p.grid_78 = w.rule_size().block_grid();
        p.f_88 = 0;
        let id = w.add_object(Class::T18, ObjData::T18(Box::new(p)), None);
        w.lists.residents.push(id);
        super::owners::set_person_controller(w, (x, y), id);
        out.push(id);
    }
    w.order_serial = serial;
    w.reindex();
    out
}

/// Step 15: each civilian record becomes a type-0x10 object appended to game list `+0x04` in creation order (the
/// loop of `Game_new_city` 0x654C50: `operator_new(0x70)`, `Civilian_ctor`, virtual `+0x0C` = `Civilian_init`,
/// list append). Returns the new objects.
pub fn place_civilians(w: &mut World, protos: &Protos, inits: &[CivilianInit]) -> Vec<ObjId> {
    let Some(t) = &protos.civilian else { return vec![] };
    let mut out = Vec::with_capacity(inits.len());
    let (sex_i, group_i) = crate::new_game::sex_group_index(w.layout);
    for ci in inits {
        let mut c = crate::world::civilian_object(t, ci);
        // `Person_init` 0x4A4380 (first call of `Civilian_init` 0x5D1FB0) gives every new person a new empty route
        // (`Order_ctor` 0x568670: the next order serial, global 0x79D59C); the prototype's route head (Scene1's first
        // resident, one serial) must not be copied. Measured: emulated new city seed 1, the residents' heads carry
        // 36, 37, 38, ... (one serial each); the port wrote the prototype's serial for all of them.
        c.base.route = Some(formats::save::objects::person::Route {
            head: crate::tick::people::new_order(&mut w.order_serial),
            steps: Vec::new(),
        });
        // run 49 E: `Civilian_init`'s body (bits 0-14 of `+0x24` after `Body_reroll`; `Actor_init` clears 15-19)
        // and sex / name group (`+0x28` bits 0 / 1-4); `civilian_object` kept the template's (EmuNewCity8 nc33c
        // s2 / opp2 `.objs`: every civilian's `+0x24` / `+0x28` now equal)
        set_body_flags(&mut c.base.base, (sex_i, group_i), ci.body, ci.actor.flags);
        let id = w.add_object(Class::Civilian, ObjData::Civilian(Box::new(c)), None);
        out.push(id);
    }
    // the civilians come before step 17's Person18s in list `+0x04` (they are made first; the build places the
    // Person18s earlier, as building controllers for `Population_week`)
    let at = w.lists.residents.iter().position(|&o| w.obj(o).class == Class::T18).unwrap_or(w.lists.residents.len());
    w.lists.residents.splice(at..at, out.iter().copied());
    w.reindex();
    out
}

/// Writes an init's body (bits 0-14 of `+0x24`; `Actor_init` cleared bits 15-19) and sex / name group (`+0x28` bits
/// 0 / 1-4) into the actor bit-field bytes (`sex_group`: [`crate::new_game::sex_group_index`] of the layout).
pub(crate) fn set_body_flags(a: &mut formats::save::objects::person::Actor, (sex_i, group_i): (usize, usize), body: u32, flags: u8) {
    let b = &mut a.bits_24.0;
    if b.len() > group_i {
        let f = body;
        (b[0], b[1], b[2], b[3], b[4]) = ((f & 0x3F) as u8, (f >> 6 & 3) as u8, (f >> 8 & 7) as u8, (f >> 11 & 1) as u8, (f >> 12 & 7) as u8);
        (b[5], b[7]) = (0, 0);
        b[sex_i] = flags & 1;
        b[group_i] = flags >> 1 & 0xF;
    }
}

/// The street furniture of the generator ([`super::StreetTiles::furniture`]: per block, slot `tx·5 + ty`, creation
/// order) as each city tile's `TileSub` list (chunk 2 `subs`): `+0x0E` / `+0x10` from the direction counts `dirs`
/// (per sprite type, [`crate::world::GameAssets::furniture_dirs`]; missing = 0, the emulator's skipped `% 0`),
/// `+0x0F` = `+0x11` = 0, position = the tile with the sub-tile `+8` / `+9`.
pub fn place_furniture(c: &mut formats::save::city::City, furn: &[Vec<Vec<super::finish::Furn>>], dirs: &[u8]) {
    use formats::save::city::TileSub;
    use formats::save::report::Rec6;
    let bw = c.blocks_w as usize;
    for (bi, b) in c.blocks.iter_mut().enumerate() {
        let Some(slots) = furn.get(bi) else { continue };
        for (i, list) in slots.iter().enumerate() {
            if list.is_empty() {
                continue;
            }
            let (tx, ty) = (i / 5, i % 5);
            let Some(t) = b.tiles.get_mut(ty * 5 + tx) else { continue };
            let (x, y) = ((bi % bw) * 5 + tx, (bi / bw) * 5 + ty);
            // `Tile_add_entity` 0x61EEA0 puts each new entity at the head of the list `+0x20` (link `+0x14`)
            for f in list.iter().rev() {
                let (d, d2) = f.dirs(dirs.get(usize::from(f.cat)).copied().unwrap_or(0));
                t.base.subs.push(TileSub {
                    b_e: d,
                    b_10: d2,
                    b_f: 0,
                    w_c: f.cat,
                    b_11: 0,
                    kind: f.kind,
                    pos: Rec6 { a: x as u16, b: y as u16, c: f.sx, d: f.sy },
                });
            }
            t.base.sub_count = t.base.subs.len() as u32;
        }
    }
}

/// Step 14: the 50 bird flocks of `spawn_birds` (`Bird_ctor` 0x6240C0 + 0x624220, game list `+0xC4`) as the save's
/// flock objects: leader entity (sprite, facing, frame, position), wobble `+0x1C` / `+0x20`, direction `+0x24` /
/// `+0x28`, followers in `+0x2C` / `+0x30` (`b` / `c`). Other fields from the scenario's flock: kind 6 and no
/// marker `+0x18` (`a`), as all 50 flocks of nc33c s2 (run 49 E); the rows of list B (entity, wobble, direction)
/// equal on the 12 `run34_newcity` goldens.
pub fn place_birds(w: &mut World, protos: &Protos, flocks: &[crate::tick::run::birds::Flock]) -> Vec<ObjId> {
    let Some(t) = &protos.flock else { return vec![] };
    let ent = |e: &mut formats::save::objects::Entity, b: &crate::tick::run::birds::Bird| {
        e.pos = formats::save::objects::Pos { x: b.pos.x, y: b.pos.y, f_4: b.pos.sx as u8, f_5: b.pos.sy as u8 };
        (e.f_0e, e.f_0f, e.f_10, e.f_0c, e.f_11) = (b.dir, b.frame, b.dir2, b.sprite, b.anim);
    };
    let mut out = vec![];
    for f in flocks {
        let mut j = t.clone();
        ent(&mut j.base, &f.leader);
        j.f_1c = f.leader.wobble as u32;
        j.f_20 = f.leader.wobble_v as u32;
        j.f_24 = f.dx as u32;
        j.f_28 = f.dy as u32;
        let follower = |b: &Option<crate::tick::run::birds::Bird>| -> Option<Box<Marker>> {
            let (b, m) = (b.as_ref()?, protos.follower.as_ref()?);
            let mut m = m.clone();
            ent(&mut m.base, b);
            m.f_1c = b.wobble as u32;
            m.f_20 = b.wobble_v as u32;
            m.next = None;
            Some(Box::new(m))
        };
        j.b = follower(&f.followers[0]);
        j.c = follower(&f.followers[1]);
        let id = w.add_object(Class::Junction, ObjData::Junction(Box::new(j)), None);
        w.lists.junctions.push(id);
        out.push(id);
    }
    w.reindex();
    out
}

/// Step 11: the start vehicles of `City_spawn_vehicles` 0x53B0A0 ([`super::start_vehicles::spawn_vehicles`]) as
/// trucks (type 0x0C, list `+0x23C`) and cars (type 0x0D, list `+0x25C`): the constructor state
/// (`goods_delivery::new_truck`: colour, sprite), then `Vehicle_place_new` 0x610F50 (decompile
/// `re/notes/decomp/FUN_00610f50.c`): position and `+0x12C` = the stop tile with the lane sub-tile, `+0x4A`
/// heading and `+0x158` bits 3-6 by the stop tile's street kind, `+0x48` = template byte 4, `+0x80` = game
/// `+0x16F4`++ (`next_id`), the part arrays (`n` = sprite table byte `+8` of the sprite type: `+0x1C` = 0xFF·n,
/// `+0x20` = 0·n), `+0x49` = `+0x50` = 4, a new drive plan `+0x13C` (kind 0), `Vehicle_set_axis`, `+0x128` = −1,
/// `+0x144` = 0xC, `+0x60` bit 7; then the truck's 0x605FE0 (`+0x49` = `+0x50` = 3) or the car's
/// `Car0D_set_model_place` 0x5FA280 (model, template): `+0x0E` = heading, `+0x10` = it + dirs / 2 (mod dirs), `+0x0F`
/// = 0. `+0x54` bit 0 = the block is an avenue (vtable `+4` 0x615E80). `parts(sprite)` = the sprite table byte `+8`.
pub fn place_start_vehicles(
    w: &mut World,
    starts: &[super::start_vehicles::VehicleStart],
    next_id: &mut u32,
    parts: &dyn Fn(u16) -> u8,
) -> Vec<ObjId> {
    use formats::save::objects::vehicle::{Car, Truck};
    let map = w.place_map_shared();
    let tables = crate::trig::Tables::build();
    let mut out = vec![];
    for v in starts {
        let t = &w.values.vehicle_templates;
        let k = if v.truck { 33 } else { usize::from(v.model) * 11 };
        let Some(tb) = t.get(k..k + 11) else { continue };
        let mut base = crate::goods_delivery::new_truck(v.colour, v.sprite).base;
        base.base.kind = if v.truck { 0x0C } else { 0x0D };
        place_new_base(&mut base, &map, &tables, tb, v, *next_id, usize::from(parts(v.sprite)));
        *next_id += 1;
        let id = if v.truck {
            let id = w.add_object(Class::Truck, ObjData::Truck(Box::new(Truck { base })), None);
            w.lists.trucks.push(id);
            id
        } else {
            let id = w.add_object(Class::Car, ObjData::Car(Box::new(Car { kind: v.model, base })), None);
            w.lists.cars.push(id);
            id
        };
        out.push(id);
    }
    w.reindex();
    out
}

/// `Vehicle_place_new` 0x610F50 on the vehicle `base` (see [`place_start_vehicles`]: position and `+0x12C` = the stop
/// tile with the lane sub-tile `v.at`, heading, `+0x158` by street kind, `+0x48` = template byte 4, `+0x80` = `id`,
/// the part arrays of `n`, speeds 4, a new drive plan kind 0, `Vehicle_set_axis`, `+0x128` = −1, `+0x144` = 0xC,
/// `+0x54` = the colour + the avenue bit, `+0x60` = bit 7 only), then the facing of the truck's 0x605FE0 / the car's
/// 0x5FA280 and, for a truck, 0x605FE0's speeds `+0x49` = `+0x50` = 3. `tb` = the vehicle's 11-byte template.
pub(crate) fn place_new_base(
    base: &mut formats::save::objects::vehicle::Vehicle,
    map: &crate::map::Map,
    tables: &crate::trig::Tables,
    tb: &[u8],
    v: &super::start_vehicles::VehicleStart,
    id: u32,
    n: usize,
) {
    use crate::tick::vehicle_run::{pack_54, pack_60};
    use formats::save::objects::vehicle::DrivePlan;
    let sv = |p: crate::behaviour::Pos| formats::save::objects::Pos { x: p.x, y: p.y, f_4: p.sx as u8, f_5: p.sy as u8 };
    let (dirs, top) = (tb[0], tb[4]);
    let street = map.tile(v.at.x.into(), v.at.y.into()).map_or(0xFF, |t| t.street_kind);
    let f158: u32 = match street {
        0 | 8 => 0x20,
        1 | 9 => 0x60,
        2 | 10 => 0x18,
        3 | 11 => 0x08,
        _ => 0,
    };
    base.f_48[0] = top;
    base.f_48[2] = v.heading;
    base.f_64.0[7] = id;
    base.base.pos = sv(v.at);
    base.pos = sv(v.at);
    base.list_a = vec![0xFF; n];
    base.list_b = vec![0; n];
    base.f_24 = 0;
    base.f_48[1] = 4;
    base.f_48[8] = 4;
    base.drive_plan = Some(DrivePlan { kind: 0, data: None });
    base.bits_140 = 0;
    base.f_128 = u32::MAX;
    base.f_144 = 0x0C;
    base.bits_158 = crate::tick::vehicle_run::pack_158(f158);
    let mut f54 = u32::from(v.colour & 0xF) << 3;
    if let Some(b) = map.block_of(v.at.x, v.at.y) {
        if (0x22..=0x25).contains(&b.kind) {
            f54 |= 1;
        }
    }
    base.b_0 = pack_54(f54);
    base.b_1 = pack_60(u32::from(v.bit60_7) << 7);
    // Vehicle_set_axis 0x613680 (as police_car::new_car)
    let mut m = crate::tick::vehicle_move::Mover {
        heading: v.heading,
        facing_off: 0,
        current: 4,
        effective: 4,
        flags_54: f54,
        flags_158: f158,
        wait: 0,
        maneuver: 0,
        step: 0,
        item: 0,
        axis_x: 0,
        axis_y: 0,
        dir_x: 0,
        dir_y: 0,
        acc: 0,
        minor: 0,
        rest: 0,
        dirs,
        top: [tb[4], tb[5]],
        shift: tb[7],
        queue: vec![],
    };
    m.set_axis(&tables.tan);
    for (i, x) in [m.axis_x, m.axis_y, m.dir_x, m.dir_y, m.acc, m.minor, m.rest].iter().enumerate() {
        base.f_64.0[i] = *x as u32;
    }
    // 0x605FE0 / 0x5FA280: the facing
    let e = v.heading % dirs.max(1);
    base.base.f_0e = e;
    base.base.f_10 = ((u32::from(e) + u32::from(dirs >> 1)) % u32::from(dirs.max(1))) as u8;
    base.base.f_0f = 0;
    if v.truck {
        base.f_48[1] = 3;
        base.f_48[8] = 3;
    }
}

/// Step 10: the 64 trams of `City_spawn_trams` 0x53A520 ([`super::steps::spawn_trams`]) in list `+0x21C`: on a
/// scenario tram as template (`Tram08_ctor` 0x620D80 defaults: sprite 7, `+0x48` = `+0x49` = `+0x50` = 3, no part
/// arrays, `+0x12C` = (−1, −1), `+0x144` = 0xC), the colour `+0x54` bits 3-6, the start position, `+0x64..+0x70`
/// (`+0x64` (rows) or `+0x68` (columns) = 0x10000, `+0x6C` / `+0x70` = the direction), `+0x80` = game `+0x16F4`++,
/// `+0x184` = the avenue, the way-points (kind 0 to the far edge with `+0xA` = 1, then kind 3). Seed 1: every
/// field compared equals EmuNewCity7's trams; their line queues (run 33 C) see below.
pub fn place_trams(w: &mut World, protos: &Protos, trams: &[super::steps::TramStart], next_id: &mut u32) -> Vec<ObjId> {
    use formats::save::objects::vehicle::{Waypoint, WaypointHead};
    let Some(t) = &protos.tram else { return vec![] };
    let sv = |p: crate::behaviour::Pos| formats::save::objects::Pos { x: p.x, y: p.y, f_4: p.sx as u8, f_5: p.sy as u8 };
    let mut out = vec![];
    for s in trams {
        let mut tr = t.clone();
        let v = &mut tr.base;
        v.base.pos = sv(s.pos);
        (v.base.f_0e, v.base.f_0f, v.base.f_10, v.base.f_11) = (0, 0, 0, 0);
        v.f_48 = [3, 3, 0, 0, 0, 0, 0, 0, 3];
        v.b_0 = crate::tick::vehicle_run::pack_54(u32::from(s.colour & 0xF) << 3);
        v.b_1 = 0;
        let mut f = [0u32; 8];
        if s.dx != 0 {
            f[0] = 0x10000;
            f[2] = i32::from(s.dx) as u32;
        } else {
            f[1] = 0x10000;
            f[3] = i32::from(s.dy) as u32;
        }
        f[7] = *next_id;
        *next_id += 1;
        v.f_64 = formats::save::objects::Fixed(f.to_vec());
        v.pos = formats::save::objects::Pos { x: -1, y: -1, f_4: 0x30, f_5: 0x30 };
        v.drive_plan = None;
        v.waypoints = vec![
            // the straight walk's direction in the head's `+0xA` / `+0xB` (as signed bytes: a row avenue's trams
            // +x or -x, a column avenue's +y or -y; emulated seed 1: 1 / 255 on the rows, 1 / 255 on the columns,
            // which is `s.dx` / `s.dy`)
            Waypoint { head: WaypointHead { pos: sv(s.target), kind: 0, f_0a: s.dx as u8, f_0b: s.dy as u8, f_0c: 0 }, f_08: Some([0, 0]) },
            Waypoint { head: WaypointHead { pos: formats::save::objects::Pos { x: -1, y: -1, f_4: 0x30, f_5: 0x30 }, kind: 3, f_0a: 0, f_0b: 0, f_0c: 0 }, f_08: None },
        ];
        tr.f_184 = s.line;
        let id = w.add_object(Class::Tram, ObjData::Tram(Box::new(tr)), None);
        w.lists.trams.push(id);
        // its line queue (run 33 C, 0x53A520's list appends): the column avenues' queues game `+0x2E0 + 0x44·i`
        // (list +0x00 northbound, +0x20 southbound), the rows' `+0x3F0 + 0x44·i` (+0x00 eastbound, +0x20
        // westbound), kept as the game links `players[line][list]` (`tick::tram`: list 0 / 1 / 2 / 3)
        let list = match (s.dx, s.dy) {
            (0, d) if d < 0 => 0,
            (0, _) => 1,
            (d, _) if d > 0 => 2,
            _ => 3,
        };
        let k = w.game_links.iter().filter(|l| l.field == "players" && l.at[0] == u32::from(s.line) && l.at[1] == list).count() as u32;
        w.game_links.push(crate::world::Link { field: "players", at: [u32::from(s.line), list, k], target: crate::world::Ref::To(id) });
        out.push(id);
    }
    w.reindex();
    out
}

/// Step 13: the four groups (`Person23_ctor` 0xD8, list `+0x44`) with their 8 members each (`Group23_regroup_home`
/// 0x6EFA50: the leader's and the members' `Person19_init` records are `people.groups`, 9 per group in order).
/// Group g's home is the kind-3 tile without anchor in the inner 3 × 3 of the type-7 block `+0x246E + 6g`
/// (`plan.blocks7`; seed 1: the emulator's four homes), sub-tile (0x30, 0x30); its BitGrid holds quadrant g (0 NW,
/// 1 NE, 2 SE, 3 SW) of the block grid. Leader and members stand at the home (`+0x3E/+0x3F` its low bytes); the
/// members are the leader's `members` and on the map. Templates from the scenario; the leaders' saved fields equal
/// the emulator's (run 49 E, nc33c s2 / opp2; their body / sex / name group are written from the init now); the
/// members take the same writes (not in a game list of the dump).
pub fn place_groups(w: &mut World, protos: &Protos, blocks7: &[(i32, i32); 4], inits: &[crate::regroup::Person19Init]) -> Vec<ObjId> {
    use formats::save::objects::person::Type19;
    let (Some(t), Some(mt)) = (&protos.group, &protos.member) else { return vec![] };
    let map = w.place_map_shared();
    let (gw, gh) = (w.game.city.blocks_w, w.game.city.blocks_h);
    let sg = crate::new_game::sex_group_index(w.layout);
    let mut out = vec![];
    // `Person_init` 0x4A4380 (the first call of every person's init) makes a new empty route with the next order
    // serial: measured on the emulated new city (seed 1) the four groups take 0..35, each leader before its eight
    // members (`Type23` 0, 9, 18, 27; the members 1..35). The port copied the prototype's route instead (all of them
    // one serial and no serial taken, which also left the city's serial 41 short).
    let mut serial = w.order_serial;
    for (g, &(bx, by)) in blocks7.iter().enumerate() {
        let Some(chunk) = inits.get(9 * g..9 * g + 9) else { break };
        let mut home = None;
        'find: for tx in 1..4 {
            for ty in 1..4 {
                let (x, y) = (bx * 5 + tx, by * 5 + ty);
                if map.tile(x, y).is_some_and(|t| t.kind == 3 && t.anchor.is_none()) {
                    home = Some((x as i16, y as i16));
                    break 'find;
                }
            }
        }
        let Some((hx, hy)) = home else { continue };
        let hp = formats::save::objects::Pos { x: hx, y: hy, f_4: 0x30, f_5: 0x30 };
        let mut lead = t.clone();
        let mut grid = formats::save::objects::BitGrid { w: gw, h: gh, data: vec![0; (gw * gh) as usize >> 3].into() };
        let (qx, qy) = [(0, 0), (gw / 2, 0), (gw / 2, gh / 2), (0, gh / 2)][g];
        for yy in qy..qy + gh / 2 {
            for xx in qx..qx + gw / 2 {
                let i = (yy * gw + xx) as usize;
                if let Some(b) = grid.data.get_mut(i >> 3) {
                    *b |= 0x80 >> (i & 7);
                }
            }
        }
        lead.grid = grid;
        lead.members.clear();
        lead.f_d2 = 0;
        lead.pos = hp.clone();
        crate::regroup::store(&mut lead.base.base, &chunk[0]);
        // run 49 E: the body / sex / name group (`regroup::store` does not write them; EmuNewCity8 nc33c s2 / opp2)
        set_body_flags(&mut lead.base.base.base.base, sg, chunk[0].body, chunk[0].flags);
        let a = &mut lead.base.base.base.base;
        a.base.kind = 0x23;
        a.base.pos = hp.clone();
        a.f_3e = crate::map_size::coord_of(hx);
        a.f_3f = crate::map_size::coord_of(hy);
        lead.base.base.base.route = Some(formats::save::objects::person::Route {
            head: crate::tick::people::new_order(&mut serial),
            steps: Vec::new(),
        });
        let id = w.add_object(Class::T23, ObjData::T23(Box::new(lead)), None);
        w.lists.t23.push(id);
        out.push(id);
        for i in &chunk[1..] {
            let mut c = mt.clone();
            crate::regroup::store(&mut c, i);
            set_body_flags(&mut c.base.base, sg, i.body, i.flags);
            let a = &mut c.base.base;
            a.base.kind = 0x19;
            a.base.f_0e = 0;
            a.base.f_0f = 0;
            a.base.pos = hp.clone();
            a.f_3e = crate::map_size::coord_of(hx);
            a.f_3f = crate::map_size::coord_of(hy);
            a.bits_24b = 0;
            let mut c = c;
            c.base.route = Some(formats::save::objects::person::Route {
                head: crate::tick::people::new_order(&mut serial),
                steps: Vec::new(),
            });
            let m = w.add_object(Class::T19, ObjData::T19(Box::new(Type19 { base: c })), Some((id, "members")));
            // the member's leader `+0x70` (saved as the leader's id, `Type19Refs::f_70`; run 34 Y2: without it the
            // original's loader leaves +0x70 NULL and `Person19_tick` 0x702B40 plans its path to address 0xCC)
            w.obj_mut(m).links.push(crate::world::Link { field: "+0x70", at: [0; 3], target: crate::world::Ref::To(id) });
            w.place_on_map(m);
        }
    }
    w.order_serial = serial;
    w.reindex();
    out
}
