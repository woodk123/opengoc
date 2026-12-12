// SPDX-License-Identifier: GPL-3.0-or-later
//! People and other moving map objects. Class tree (constructor → load method):
//!
//! ```text
//! Entity 0x712580 → 0x7126D0
//! └ Actor (type 0x0F) 0x5A1580 → 0x5A3140
//!   └ Person 0x4A4270 → 0x4A44A0                        (optional Route)
//!     └ Civilian (type 0x10) 0x5D1D20 → 0x5D20C0
//!       ├ type 0x18 0x468AB0 → 0x468BE0
//!       ├ type 0x15 0x486F90 → 0x487060
//!       ├ type 0x16 0x4FBC70 → 0x4FBD40
//!       ├ type 0x11 0x5160D0 → 0x5194B0
//!       │ └ type 0x12 0x742380 → 0x748140             (crime-event investigator, see EventLog strings)
//!       ├ type 0x13 0x4252E0 → 0x427A00
//!       │ └ type 0x14 0x580100 → 0x585170
//!       ├ type 0x19 0x702640 → 0x7028C0
//!       │ └ type 0x23 0x6EF0A0 → 0x6EF380
//!       ├ type 0x24 0x630B30 → 0x630D80
//!       └ Hood base 0x460120 → 0x460BD0                 (intelligence +0x80)
//!         ├ type 0x1D hood 0x6F1AC0 → 0x6F7D50          (skills +0xAC)
//!         │ └ type 0x1C 0x4C3760 → 0x4D7D40            (+ Garage)
//!         │   └ type 0x1F 0x48C950 → 0x497A30
//!         ├ type 0x1A 0x4BED80 → 0x4BF2A0
//!         ├ type 0x1B 0x75C450 → 0x75CB60
//!         └ type 0x1E gang (boss) 0x6CAB20 → 0x6CCD60  (chunks 6–9)
//! ```
//! Types 0x20, 0x21, 0x22 (constructors 0x4C2E20, 0x56BCD0, 0x4F36C0) derive from both `Garage`
//! (`0x5F1960`, at `+0`) and Civilian (at `+0x48`); they are in this module too.

use super::vehicle::{RoadVehicle, Garage};
use super::{bad, record, Blob, BitGrid, Entity, Pos, Rd};
use crate::cur::Cur;
use crate::Result;

/// The bit-field bytes of [`Actor`]: 13 in saved games, 12 in scenarios. The scenarios lack the save layout's byte
/// 10 (`+0x28` bit 7, loader 0x5A3140): their bytes 10 / 11 are the sex / name group (0x44CC60; saves 11 / 12;
/// `sim::new_game::sex_group_index`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActorBits(pub Vec<u8>);
impl Rd for ActorBits {
    fn rd(c: &mut Cur) -> Result<Self> {
        let n = if super::format() == super::Format::Save { 13 } else { 12 };
        Ok(ActorBits(c.take(n)?.to_vec()))
    }
}

record! {
    /// Moving map object, type 0x0F (ctor `0x5A1580`, vtable `0x780118`, 0x54 bytes), load `0x5A3140`.
    pub struct Actor {
        base: Entity,
        /// `+0x44` tick / animation counter (+1 per tick; every 16th tick the look-around, behaviour.md).
        /// Was `f_44`.
        tick_counter: u8,
        /// `+0x18 + g` (4 bytes): hostility towards gang g (`Actor_hostility` 0x5A2AB0; for a gang object its stance-driving hostility).
        /// Was `f_18`.
        hostility: super::GangBytes,
        /// `+0x1C + g` (4 bytes): fear of gang g (`Actor_fear` 0x5A42B0).
        /// Was `f_1c`.
        fear: super::GangBytes,
        /// `+0x20 + g` (4 bytes): attitude towards gang g (virtual `+0x78`: hostility − fear − 76 (+20 outside the gang's area), person_init.md).
        /// Was `f_20`.
        attitude: super::GangBytes,
        /// `+0x3C` face (head) index, with `+0x3D` (person_init.md).
        /// Was `f_3c`.
        face: u8,
        /// `+0x3D` face part, see `+0x3C`.
        /// Was `f_3d`.
        face_part: u8,
        /// `+0x40` object id (the game id other objects refer to; `World` `game_id`).
        /// Was `f_40`.
        game_id: u32,
        /// `+0x3E` home tile x (low byte; `+0x3F` y): set to the HQ on hiring and when the HQ moves; a controller hands
        /// the tile at his home to his gang (`sim::building_construct`, `sim::actions`).
        f_3e: super::Coord,
        /// `+0x3F` home / target tile y, see `+0x3E`.
        f_3f: super::Coord,
        /// Bytes split into the bit fields `+0x24` / `+0x28`: 13 in saved games, 12 in scenarios.
        bits_24: ActorBits,
        /// `+0x4C` the code of the last message posted to this actor (slot `+0x60` → 0x5A40C0 writes the sender
        /// `+0x48` and this code; `sim::tick::squad_enter::post_message`). Delivery clears only `+0x48`; the weekly
        /// `Actor_week_fix_refs` 0x5A41B0 clears this byte when its pending sender is not alive.
        f_4c: u8,
        /// Bits 27–29 of `+0x24`.
        bits_24b: u8,
    }
}

record! {
    /// Head of a route / order queue (`0x566C60`), the first part of the 0x70-byte `Route` object
    /// (ctor `0x568670`, vtable `0x77FC14`); offsets are relative to that object.
    pub struct RouteHead {
        /// Two bytes split into the bit field `+0x0C`.
        bits_0c: [u8; 2],
        f_04: i16,
        f_06: i16,
        /// Read into the global `0x79D59C`, the next order serial (`World::order_serial`; every saved route head
        /// carries the current value, the last loaded one wins).
        g_79d59c: i16,
        f_08: i16,
        f_10: u8,
        f_11: u8,
        /// `u32` in saves, `u16` in scenarios.
        f_20: super::Wide,
        f_24: u8,
        f_49: u8,
        f_48: u8,
        f_12: u8,
        grid_28: BitGrid,
        grid_38: BitGrid,
        pos_14: Pos,
        pos_4a: Pos,
    }
}

/// One order of a route (`0x562020`): a kind byte, kind-specific arguments, then the byte `+4`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// `+5` order kind.
    pub kind: u8,
    pub args: StepArgs,
    /// `+4` the goal's flag byte: bit 0 = the walk before a vehicle goal (`tick::gangster_drive`, `patrol::squad`),
    /// bit 1 = a corner walk inserted by `GoalList_merge_walks` 0x5633F0 (not merged again).
    pub f_4: u8,
}

/// Arguments of a [`Step`], by kind (fields named after their offset in the 0x28-byte step object).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepArgs {
    /// Kinds without arguments (0 and > 0x0F).
    None,
    /// Kinds 1, 0x0C, 0x0F.
    A { f_08: u16, f_0a: u8 },
    /// Kind 2.
    B { f_08: u8, f_09: u8, f_10: u8, f_11: u8, pos: Pos },
    /// Kind 3.
    C { f_0c: u8, f_0d: u8, pos: Pos },
    /// Kinds 4, 0x0E.
    D { f_08: u8, f_09: u8, f_0a: u8 },
    /// Kind 5.
    E { f_0c: u8, f_0d: u8, f_0e: u8 },
    /// Kind 6: a nested step list (object `0x77FC10`, list loader `0x563230`).
    F { bits_18: u8, f_1c: u8, pos: Pos, steps: Vec<Step> },
    /// Kind 7.
    G { f_08: u8, f_09: u8 },
    /// Kind 8.
    H { pos: Pos, f_0e: u8, f_0f: u8, f_10: u8 },
    /// Kind 9.
    I { f_0c: u8, f_0d: u8 },
    /// Kind 10.
    J { f_0c: u8, f_0d: u8, f_0e: u8, f_16: u8, pos: Pos },
    /// Kind 0x0B.
    K { f_0c: u8, f_0d: u8, f_0e: u8, f_0f: u8 },
    /// Kind 0x0D (`bits` go to the bit field `+0x10`).
    M { f_0c: u8, f_0d: u8, bits_a: u8, f_0e: u8, bits_b: u8, bits_c: u8, f_0f: u8, bits_d: u8 },
}

impl Rd for Step {
    fn rd(c: &mut Cur) -> Result<Self> {
        let kind = c.u8()?;
        let args = match kind {
            1 | 0x0C | 0x0F => StepArgs::A { f_08: c.u16()?, f_0a: c.u8()? },
            2 => StepArgs::B { f_08: c.u8()?, f_09: c.u8()?, f_10: c.u8()?, f_11: c.u8()?, pos: Pos::rd(c)? },
            3 => StepArgs::C { f_0c: c.u8()?, f_0d: c.u8()?, pos: Pos::rd(c)? },
            4 | 0x0E => StepArgs::D { f_08: c.u8()?, f_09: c.u8()?, f_0a: c.u8()? },
            5 => StepArgs::E { f_0c: c.u8()?, f_0d: c.u8()?, f_0e: c.u8()? },
            6 => StepArgs::F { bits_18: c.u8()?, f_1c: c.u8()?, pos: Pos::rd(c)?, steps: super::nested(c, steps)? },
            7 => StepArgs::G { f_08: c.u8()?, f_09: c.u8()? },
            8 => StepArgs::H { pos: Pos::rd(c)?, f_0e: c.u8()?, f_0f: c.u8()?, f_10: c.u8()? },
            9 => StepArgs::I { f_0c: c.u8()?, f_0d: c.u8()? },
            10 => StepArgs::J { f_0c: c.u8()?, f_0d: c.u8()?, f_0e: c.u8()?, f_16: c.u8()?, pos: Pos::rd(c)? },
            0x0B => StepArgs::K { f_0c: c.u8()?, f_0d: c.u8()?, f_0e: c.u8()?, f_0f: c.u8()? },
            0x0D => StepArgs::M {
                f_0c: c.u8()?,
                f_0d: c.u8()?,
                bits_a: c.u8()?,
                f_0e: c.u8()?,
                bits_b: c.u8()?,
                bits_c: c.u8()?,
                f_0f: c.u8()?,
                bits_d: c.u8()?,
            },
            _ => StepArgs::None,
        };
        Ok(Step { kind, args, f_4: c.u8()? })
    }
}

/// `i16 count; count × Step` (`0x563230`; the count is stored at `+4` of the list object).
fn steps(c: &mut Cur) -> Result<Vec<Step>> {
    let n = c.i16()?;
    (0..n.max(0)).map(|_| Step::rd(c)).collect()
}

/// A route: head + order list (`0x5687E0` = `0x566C60` + `0x563230`). Lists of routes (`u32 n; n × Route`) are
/// loaded by `0x569300`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub head: RouteHead,
    pub steps: Vec<Step>,
}
impl Rd for Route {
    fn rd(c: &mut Cur) -> Result<Self> {
        Ok(Route { head: RouteHead::rd(c)?, steps: steps(c)? })
    }
}

record! {
    /// Person base (ctor `0x4A4270`), load `0x4A44A0`.
    pub struct Person {
        base: Actor,
        /// `+0x58` carry state / body set: the row of `graphics\actions.txt` that `Sprite_anim_index` 0x48A750 combines
        /// with the action into the animation `+0x59` (docs/systems/combat.md: the weapon carried; the attack type
        /// and the close-fight body set depend on it).
        f_58: u8,
        /// `+0x59` current animation (`Sprite_anim_index` 0x48A750, behaviour.md).
        /// Was `f_59`.
        anim: u8,
        /// `+0x54` current route (`u32` present flag).
        route: Option<Route>,
    }
}

record! {
    /// Civilian, type 0x10 (ctor `0x5D1D20`, vtable `0x7803C0`, 0x70 bytes), load `0x5D20C0`. Base of all people.
    pub struct Civilian {
        base: Person,
        /// `+0x5C + g` (4 bytes): "gang g can see me" (cleared weekly, hoods.md).
        /// Was `f_5c`.
        seen_by_gang: super::GangBytes,
        /// `+0x6C` the street tile kind he stands on (`+0x29` of the tile, 0x29 elsewhere, 0x36 off the map; person_init.md).
        /// Was `f_6c`.
        street_kind: u8,
        /// `+0x60` look variant 0..3: the sprite `+0x0C` is the look group's entry (`looks[k] << 2`, `Body_reroll`
        /// 0x666CC0) plus this (docs/systems/hoods.md, person_init.md: civilians `rand() & 3`, hoods 0 with weapon
        /// 9 / 10 else `rand() % 3 + 1`); the stop goal's idle choice depends on it (variant 0 may smoke / look,
        /// 3 gets out; behaviour.md "Stop").
        f_60: u8,
        /// 12 bytes split into the bit field `+0x64`.
        bits_64: [u8; 12],
    }
}

record! {
    /// Type 0x18 (ctor `0x468AB0`, vtable `0x77E5B8`, 0x8C bytes), load `0x468BE0`.
    pub struct Type18 {
        base: Civilian,
        pos_70: Pos,
        grid_78: BitGrid,
        f_88: u32,
    }
}

record! {
    /// Type 0x15 (ctor `0x486F90`, vtable `0x77E6F8`, 0x84 bytes), load `0x487060`. Chunk 22, first list.
    pub struct Type15 {
        base: Civilian,
        /// 4 × i32, one per gang ([`super::GangTable`], run 82 y).
        f_70: super::GangTable<32>,
        f_80: u8,
    }
}

record! {
    /// Type 0x16 (ctor `0x4FBC70`, vtable `0x77F400`, 0x84 bytes), load `0x4FBD40`. Chunk 22, second list.
    pub struct Type16 {
        base: Civilian,
        f_70: u8,
        /// Cases per gang, 4 × i32 ([`super::GangTable`], run 82 y).
        f_74: super::GangTable<32>,
    }
}

record! {
    /// Type 0x11 (ctor `0x5160D0`, vtable `0x77F530`, 0x98 bytes), load `0x5194B0`.
    pub struct Type11 {
        base: Civilian,
        f_70: u8,
        f_71: u8,
        f_72: u8,
        f_73: u8,
        routes: Vec<Route>,
        /// Bits 0–6 of `+0x90`.
        bits_90: u8,
    }
}

record! {
    /// Type 0x12 (ctor `0x742380`, vtable `0x782360`, 0xCC bytes), load `0x748140`. Its virtual methods write the
    /// crime-event lines of `EventLog.txt` (the investigator-on-payroll one): the police detective (types 0x11 / 0x12 are
    /// the police people, `sim::patrol::officer`; `Police_allocate_stations` makes detectives of list `+0x198`).
    pub struct Type12 {
        base: Type11,
        /// `+0x98` list of type 0x11 people.
        members: Vec<Type11>,
        /// `+0xB8` his car (type byte 0x0C / 0x0D, then the vehicle).
        vehicle: Option<RoadVehicle>,
    }
}

record! {
    /// Type 0x13 (ctor `0x4252E0`, vtable `0x77E000`, 0x94 bytes), load `0x427A00`.
    pub struct Type13 {
        base: Civilian,
        f_70: u8,
        f_71: u8,
        f_72: u8,
        f_73: u8,
        /// Three bytes split into the bit field `+0x90`.
        bits_90: [u8; 3],
        routes: Vec<Route>,
    }
}

record! {
    /// Type 0x14 (ctor `0x580100`, vtable `0x77FD68`, 0xC8 bytes), load `0x585170`.
    pub struct Type14 {
        base: Type13,
        /// `+0x94` list of type 0x13 people.
        members: Vec<Type13>,
        /// `+0xB4` his car (type byte 0x0C / 0x0D, then the vehicle).
        vehicle: Option<RoadVehicle>,
    }
}

record! {
    /// Type 0x19 (ctor `0x702640`, vtable `0x781E58`, 0x7C bytes), load `0x7028C0` (only the Civilian part).
    pub struct Type19 {
        base: Civilian,
    }
}

record! {
    /// Type 0x23 (ctor `0x6EF0A0`, vtable `0x781748`, 0xD8 bytes), load `0x6EF380`.
    pub struct Type23 {
        base: Type19,
        grid: BitGrid,
        pos: Pos,
        /// `+0x7C` list of type 0x19 people.
        members: Vec<Type19>,
        f_d2: u32,
    }
}

record! {
    /// Type 0x24 (ctor `0x630B30`, vtable `0x780D28`, 0xB0 bytes), load `0x630D80`.
    pub struct Type24 {
        base: Civilian,
        /// Low 16 bits → `+0x90`, bits 16–23 → `+0x99` (0 becomes 1).
        f_90: u32,
        f_94: u32,
        f_98: u8,
        pos_a: Pos,
        pos_b: Pos,
        pos_c: Pos,
        pos_d: Pos,
        /// Saved games only (scenarios: the scenario loader `0x444940` sets `+0x99` with `rand()`).
        f_9a: super::SaveOnly<u8>,
    }
}

record! {
    /// Base of hoods and gang bosses (ctor `0x460120`), load `0x460BD0`.
    pub struct HoodBase {
        base: Civilian,
        /// `+0xA0`: bits 0–4 a cop-killer count, bits 5–7 a week counter (aged by `HoodBase_week` 0x460300).
        bits_a0: u8,
        /// `+0x70` nickname index (`rand() % names`, 0x58DD00; Hoods.txt record `+0x0F`).
        /// Was `f_70`.
        nickname: u8,
        /// `+0x7C` suspicion (`i16`; −10 % per week, not below 0).
        /// Was `f_7c`.
        suspicion: u16,
        /// `+0x7E` wage paid (`i16`).
        /// Was `f_7e`.
        wage_paid: u16,
        /// `+0x84` flags: bits 0–4 gang index (0xF = none / for hire), 0x40 wanted, 0x80 arrested, bits 12–16 selected for an in-week order, 0x100000 leaves this week, 0x200000 member at the last week end, 0x400000 predefined hood (hoods.md).
        /// Was `f_84`.
        flags: u32,
        /// `+0x80` intelligence (docs/BUGS.md G1).
        intelligence: u8,
        /// `+0x98` the gang whose territory the hood stands in (`HoodBase_update_territory` 0x462820: the last of
        /// the four gangs whose `+0x54C` grid holds his block; unchanged when none does).
        f_98: u8,
        /// `+0x9A` wage demanded (`i16`).
        /// Was `f_9a`.
        wage_demanded: u16,
        /// `+0x9C` loyalty (0..255).
        /// Was `f_9c`.
        loyalty: u8,
        /// `+0x9D` weeks counter (+1 per week up to 255, `HoodBase_week` 0x460300; 100 on hiring, 0x6D8D10): what the
        /// hood knows of his gang: as a captive he gives away `+0x9D >> 3` of its people and `>> 4` of its
        /// businesses (`Captive_fill` 0x4A6C60).
        f_9d: u8,
        /// `+0xA8` per gang g a 2-bit attack counter (bits 2g..2g+1, 0 → 1, else 3; 0x529000), bumped when gang g
        /// attacks him (`tick::order_report`).
        f_a8: u8,
        routes: Vec<Route>,
    }
}

record! {
    /// Hood, type 0x1D (ctor `0x6F1AC0`, vtable `0x781878`, 0xCC bytes), load `0x6F7D50`.
    pub struct Hood {
        base: HoodBase,
        /// `+0xAC` the 10 skills, in struct order: arson, fists, driving, business, stealth, explosives,
        /// intimidation, firearms, knives, organisation (docs/BUGS.md G1).
        skills: [u8; 10],
        /// Bit 0 of `+0xB8`.
        bits_b8: u8,
        /// Bit 0 → `+0xB8` bit 1 (`Hood_load` 0x6F7D50, 0x6F7DBB..0x6F7DD5): the close-fight flag set by
        /// `Gangster_next_order` 0x4C5D70 and read by `Person_start_goal` 0x5D7110 (`sim::tick::order_steps::set_b8_bit1`).
        b_2: u8,
        /// `+0xC4` weapon (combat.md kinds 1, 2, 3, 9, 10; counted into the gang's stock on hiring, then 0).
        /// Was `f_c4`.
        weapon: u8,
        f_c6: u16,
        f_c8: u16,
    }
}

record! {
    /// Type 0x1C (ctor `0x4C3760`, vtable `0x77EF60`, 0x160 bytes), load `0x4D7D40`: a hood that owns
    /// vehicles (`Garage` at `+0xCC`) and has hoods under him.
    pub struct Type1C {
        garage: Garage,
        base: Hood,
        f_134: u32,
        f_138: u32,
        f_13c: u32,
        /// `+0x114` list of hoods.
        hoods: Vec<Hood>,
        routes: Vec<Route>,
        b_0: u8,
    }
}

/// Hours per day: the loader sets global `0x7C4750` = 720000 / ((12000 / 24) × 60) = 24 before loading.
pub const HOURS: usize = 24;

/// Element of the `+0x248` array of type 0x1F (0x18 bytes, ctor `0x49CCF0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Type1FSlot {
    /// One optional `u32` per hour (`u32 present; if present: u32`).
    pub hours: Vec<Option<u32>>,
    /// `+8`.
    pub f_08: Option<u32>,
    /// `+0xC`.
    pub f_0c: u8,
    pub pos: Pos,
}
impl Rd for Type1FSlot {
    fn rd(c: &mut Cur) -> Result<Self> {
        let hours = (0..HOURS).map(|_| Option::<u32>::rd(c)).collect::<Result<_>>()?;
        Ok(Type1FSlot { hours, f_08: Option::rd(c)?, f_0c: c.u8()?, pos: Pos::rd(c)? })
    }
}

record! {
    /// 0x74-byte object of the two lists of type 0x1F (vtable `0x77EA04`): a route head + six `u32`.
    pub struct Plan {
        head: RouteHead,
        f_50: u32,
        f_54: u32,
        f_5c: u32,
        f_60: u32,
        f_64: u32,
        f_68: u32,
    }
}

/// Type 0x1F (ctor `0x48C950`, vtable `0x77E848`, 0x284 bytes), load `0x497A30`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Type1F {
    pub base: Type1C,
    pub f_244: u32,
    /// `+0x248` array, `+0x240` count. The count is **signed**: the original's loader reads it and treats
    /// `<= 0` as "no array" (a shipped save stores `-1` there, byte offset 8446 of its chunk 6), so a negative
    /// count is read as no slots here.
    pub slots: Vec<Type1FSlot>,
    /// The `+0x240` count was negative ("no array") in the file: the writer stores `-1` back. Fresh objects have
    /// it false, the value the original's constructor `0x48C950` writes there (`+0x240` = 0, emulated).
    pub slots_none: bool,
    pub f_178: u8,
    pub f_179: u8,
    pub f_174: u32,
    pub f_184: u32,
    pub f_188: u32,
    pub f_18c: u32,
    pub f_190: u32,
    pub f_194: u32,
    pub f_198: u32,
    pub f_19c: u32,
    pub f_27c: u32,
    pub grid: BitGrid,
    /// `+0x160` buffer.
    pub blob: Blob,
    /// `+0x200` list.
    pub plans_a: Vec<Plan>,
    /// `+0x258` list.
    pub plans_b: Vec<Plan>,
    /// `+0x1A0` list.
    pub hoods_a: Vec<Hood>,
    pub hoods_b: Vec<Hood>,
    pub type1c: Vec<Type1C>,
    pub vehicles: Vec<RoadVehicle>,
    pub f_17c: u32,
    pub f_180: u32,
    /// Read into the global `0x79BE28`, the next AI plan id (`sim::plans::world::next_plan_id`).
    pub g_79be28: u32,
}
/// The `+0x240` slot array count. The original's loader (read caller `0x497A92`, branch `0x497B44`) treats a
/// **signed** count `<= 0` as no array: the emulated loader loads a save with `-1`, `-2` or `0x80000000` there
/// without reading any slot, while `1` makes it read slots (and run past the end of a file whose array is absent).
/// Returns (`slots_none`, number of slots): `slots_none` only for a negative count, so the writer can store `-1`
/// back as the original does; `0` writes `0`, as the original's constructor does.
fn slot_count(c: &mut Cur) -> Result<(bool, usize)> {
    let n = c.u32()? as i32;
    Ok((n < 0, if n > 0 { n as usize } else { 0 }))
}

impl Rd for Type1F {
    fn rd(c: &mut Cur) -> Result<Self> {
        let base = Type1C::rd(c)?;
        let (slots_none, n) = slot_count(c)?;
        let f_244 = c.u32()?;
        let slots = (0..n).map(|_| Type1FSlot::rd(c)).collect::<Result<_>>()?;
        Ok(Type1F {
            base,
            f_244,
            slots,
            slots_none,
            f_178: c.u8()?,
            f_179: c.u8()?,
            f_174: c.u32()?,
            f_184: c.u32()?,
            f_188: c.u32()?,
            f_18c: c.u32()?,
            f_190: c.u32()?,
            f_194: c.u32()?,
            f_198: c.u32()?,
            f_19c: c.u32()?,
            f_27c: c.u32()?,
            grid: Rd::rd(c)?,
            blob: Rd::rd(c)?,
            plans_a: Rd::rd(c)?,
            plans_b: Rd::rd(c)?,
            hoods_a: Rd::rd(c)?,
            hoods_b: Rd::rd(c)?,
            type1c: Rd::rd(c)?,
            vehicles: Rd::rd(c)?,
            f_17c: c.u32()?,
            f_180: c.u32()?,
            g_79be28: c.u32()?,
        })
    }
}

/// One of the hood classes, stored with its type byte (lists in chunk 5 and in the gang object).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnyHood {
    T1A(Box<Type1A>),
    T1B(Box<Type1B>),
    T1C(Box<Type1C>),
    T1D(Box<Hood>),
    T1F(Box<Type1F>),
}
impl AnyHood {
    /// Reads the type byte and the object; `allowed` = the types the calling loader accepts.
    pub(crate) fn rd_of(c: &mut Cur, allowed: &[u8]) -> Result<Self> {
        let t = c.u8()?;
        if !allowed.contains(&t) {
            return Err(bad(c, "hood type", t as u32));
        }
        Ok(match t {
            0x1A => AnyHood::T1A(Rd::rd(c)?),
            0x1B => AnyHood::T1B(Rd::rd(c)?),
            0x1C => AnyHood::T1C(Rd::rd(c)?),
            0x1D => AnyHood::T1D(Rd::rd(c)?),
            _ => AnyHood::T1F(Rd::rd(c)?),
        })
    }
}

/// Type 0x1A (ctor `0x4BED80`, vtable `0x77EC80`, 0x110 bytes), load `0x4BF2A0`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Type1A {
    pub base: HoodBase,
    /// `+0xB0` the accountant's history: 16 × i32, this week's tax cut at index `+0xF0`.
    /// Was `f_b0`.
    pub tax_cut_history: [u8; 64],
    /// `+0xF0` history index (`(+0xF0 + 1) & 15` each week, `Accountant_week` 0x4BEF30).
    /// Was `f_f0`.
    pub tax_cut_index: u8,
    /// `+0x10C` the week an order was last queued for the accountant (set by the order code, 0 when his routes
    /// are cleared and weekly by `Gang_week_update`; `tick::accountant_orders`).
    pub f_10c: u32,
    /// `+0xF8` (low byte of a dword): the human gang's accountant keeps a cut only when it is set (`Gang_week_update` 0x6D1196).
    /// Was `f_f8`.
    pub keeps_cut: u8,
    /// `+0xFC`.
    pub routes: Vec<Route>,
    /// `+0xAC` his car (`u32` present, `u8` type 0x0C / 0x0D, vehicle), from the disassembly of `0x4BF2A0`.
    pub vehicle: Option<RoadVehicle>,
}
impl Rd for Type1A {
    fn rd(c: &mut Cur) -> Result<Self> {
        Ok(Type1A {
            base: Rd::rd(c)?,
            tax_cut_history: Rd::rd(c)?,
            tax_cut_index: c.u8()?,
            f_10c: c.u32()?,
            keeps_cut: c.u8()?,
            routes: Rd::rd(c)?,
            vehicle: Rd::rd(c)?,
        })
    }
}

record! {
    /// 0x54-byte element of the first list of type 0x1B: `u32` at `+0x50`, then a route head.
    pub struct Type1BItem {
        f_50: u32,
        head: RouteHead,
    }
}

record! {
    /// 0x0C-byte element of the second list of type 0x1B.
    pub struct Type1BPair {
        f_0: u32,
        f_8: u32,
    }
}

record! {
    /// Type 0x1B (ctor `0x75C450`, vtable `0x782568`, 0x128 bytes), load `0x75CB60`.
    pub struct Type1B {
        base: HoodBase,
        f_120: u32,
        f_124: u32,
        items: Vec<Type1BItem>,
        pairs: Vec<Type1BPair>,
        routes: Vec<Route>,
        /// `+0xEC` his car (type byte 0x0C / 0x0D, then the vehicle).
        vehicle: Option<RoadVehicle>,
    }
}

record! {
    /// Type 0x20 (ctor `0x4C2E20`, 0xBC bytes; `Garage` vtable `0x77EF30` at `+0`, Civilian part at `+0x48`),
    /// load = `Garage` vtable slot `+4` = `0x4C2F50`.
    pub struct Type20 {
        garage: Garage,
        base: Civilian,
        f_b8: u32,
    }
}

record! {
    /// Crime event (0x48 bytes, ctor `0x722D80`), load `0x723100`. State machine in `0x723FC0` (docs/BUGS.md G2):
    /// state = bits 0–4 of `+0x14`.
    pub struct CrimeEvent {
        /// `+0x00` tile of the crime (the anchor tile of a building).
        pos: Pos,
        /// `+0x06` crime type (crime.txt row).
        /// Was `f_06`.
        crime_type: u8,
        /// `+0x08` id (global counter 0x7BFC4C; court cases refer to it).
        /// Was `f_08`.
        event_id: u32,
        /// Bits 0–4 of `+0x14` (state).
        bits_14a: u8,
        /// Bits 5–6 of `+0x14`: age (2 at creation, −1 per week); bit 7 announced to the gangs.
        bits_14b: u8,
        bits_14c: u8,
        /// `+0x24` evidence / seriousness (crime.txt "suspicion" at creation).
        /// Was `f_24`.
        evidence: u32,
        /// `+0x28` weeks left (the crime file's investigation column).
        /// Was `f_28`.
        weeks_left: u8,
        /// `+0x20` owner: 0 police, 1 FBI.
        /// Was `f_20`.
        owner: u32,
        /// `+0x07` always 0: set by `CrimeEvent_ctor` 0x722D80 / `CrimeEvent_new` (0x722E76), copied by
        /// `CrimeEvent_copy` (0x722FBD), otherwise only loaded / saved (InsnGrep `byte ptr [reg + 0x7]`); 0 in all
        /// 94 743 events of 517 files (run 50 h).
        f_07: u8,
        /// `+0x40` "room": gang bits of the last perpetrator (0xF at creation); index of the judge's / attorney's case counter.
        /// Was `f_40`.
        room: u8,
    }
}

record! {
    /// 0x34-byte element of the 24 lists of type 0x21 (ctor `0x57E420`).
    pub struct Type21Item {
        f_00: u8,
        f_28: u32,
        f_04: u32,
        pos: Pos,
    }
}

/// Type 0x21 (ctor `0x56BCD0`, 0xEFC bytes; `Garage` vtable `0x77FD50`), load `0x56E770`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Type21 {
    pub garage: Garage,
    pub base: Civilian,
    pub pos: Pos,
    /// 4 × i32, one per gang ([`super::GangTable`], run 82 y).
    pub f_ed8: super::GangTable<32>,
    pub events: Vec<CrimeEvent>,
    /// Lists of type 0x12: five in saved games (`+0x120`, `+0x140`, `+0x158`, `+0x178`, `+0x198`; `Type21_load`
    /// 0x56E770), four in scenarios: `Type21_load_scen` 0x44D4F0 reads `+0x120`, `+0x140`, `+0x158`, `+0x178` and
    /// leaves `+0x198` empty (disassembly: the list appends at 0x44DED8 / 0x44DF61 vs 0x56F10C / 0x56F19C / 0x56F228).
    pub type12: Vec<Vec<Type12>>,
    pub type11: Vec<Type11>,
    pub vehicles: Vec<RoadVehicle>,
    pub items: Vec<Vec<Type21Item>>,
}
/// Number of `Type21Item` lists in type 0x21.
pub const TYPE21_LISTS: usize = 24;
impl Rd for Type21 {
    fn rd(c: &mut Cur) -> Result<Self> {
        Ok(Type21 {
            garage: Rd::rd(c)?,
            base: Rd::rd(c)?,
            pos: Rd::rd(c)?,
            f_ed8: Rd::rd(c)?,
            events: Rd::rd(c)?,
            type12: {
                let n = if super::format() == super::Format::Save { 5 } else { 4 };
                (0..n).map(|_| Rd::rd(c)).collect::<Result<_>>()?
            },
            type11: Rd::rd(c)?,
            vehicles: Rd::rd(c)?,
            items: (0..TYPE21_LISTS).map(|_| Rd::rd(c)).collect::<Result<_>>()?,
        })
    }
}

record! {
    /// Type 0x22 (ctor `0x4F36C0`, 0x1A8 bytes; `Garage` vtable `0x77F3C8`), load `0x4F4DD0`.
    pub struct Type22 {
        garage: Garage,
        base: Civilian,
        pos: Pos,
        /// A byte per gang (`f_15e / f_162 / f_166`, [`super::GangBytes`] since run 82 y).
        f_15e: super::GangBytes,
        f_162: super::GangBytes,
        f_166: super::GangBytes,
        /// 4 × i32, one per gang.
        f_190: super::GangTable<32>,
        /// 4 × 8 bytes, one record per gang.
        f_170: super::GangTable<64>,
        f_16c: u32,
        events: Vec<CrimeEvent>,
        type14: Vec<Type14>,
        type13: Vec<Type13>,
        vehicles: Vec<RoadVehicle>,
    }
}

/// Live node priority (`+0x40`) is a signed dword. Only the low byte is saved
/// (0x674BA0). The loader (0x674960) reads it over the constructor's zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreePriority(pub i32);
impl Rd for TreePriority {
    fn rd(c: &mut Cur) -> Result<Self> {
        Ok(Self(i32::from(c.u8()?)))
    }
}

record! {
    /// Node of the gang's tree (`0x674960`, 0x98 bytes, vtable `0x780F5C`): fields, then `+0x45` children.
    pub struct TreeNodeHead {
        f_1c: u32,
        f_18: u32,
        f_04: u32,
        f_44: u8,
        f_46: u8,
        f_40: TreePriority,
        f_08: [u8; 8],
    }
}

/// A tree node with its children (`u8` child count at `+0x45`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    pub head: TreeNodeHead,
    pub children: Vec<TreeNode>,
}
impl Rd for TreeNode {
    fn rd(c: &mut Cur) -> Result<Self> {
        let head = TreeNodeHead::rd(c)?;
        let n = c.u8()?;
        let children = super::nested(c, |c| (0..n).map(|_| TreeNode::rd(c)).collect::<Result<_>>())?;
        Ok(TreeNode { head, children })
    }
}

record! {
    /// Gang sub-object at `+0x348` (`0x6784C0`).
    pub struct GangTree {
        root: Option<TreeNode>,
        f_350: [u8; 61],
        f_34c: u32,
    }
}

record! {
    /// 0x5C-byte gang list element (ctor `0x4A69F0`), load `0x4A7080`.
    pub struct GangPath {
        f_4c: u32,
        f_50: u32,
        f_54: u8,
        f_08: u32,
        f_55: u8,
        points: Vec<Pos>,
    }
}

/// A list of hoods of any class (`u32 n; n × (u8 type; object)`), as stored in the gang object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnyHoods(pub Vec<AnyHood>);
impl Rd for AnyHoods {
    fn rd(c: &mut Cur) -> Result<Self> {
        let n = c.count32()?;
        Ok(AnyHoods((0..n).map(|_| AnyHood::rd_of(c, &[0x1A, 0x1B, 0x1C, 0x1D, 0x1F])).collect::<Result<_>>()?))
    }
}

record! {
    /// Gang = its boss, type 0x1E (ctor `0x6CAB20`, vtable `0x781428`, 0x844 bytes), load `0x6CCD60`.
    /// One per player in chunks 6–9.
    pub struct Gang {
        /// `+0x7F4` first name (char[14]).
        first_name: [u8; 14],
        /// `+0x802` second name.
        second_name: [u8; 14],
        /// `+0x810` nickname.
        nick_name: [u8; 14],
        /// `+0x2D0` HQ position: where the gang's people gather / are moved to (docs/systems/gang_week.md, hoods.md).
        pos_2d0: Pos,
        /// `+0x2D6` the HQ building's tile (x, y set from a tile by 0x6DBC40; `Gang_succession` copies it).
        pos_2d6: Pos,
        /// `+0x394` 0xF4 bytes; the goal-tree nodes count their types in `+0x394 + 4 × type` (`GangTreeNode_ctor` 0x674590 / 0x674840): the whole block is these 61 u32 counters (scan run 50 h: all 17 899 non-zero bytes of 2068 gangs in 517 files lie at offsets ≡ 0 mod 4, the last at 0xC4).
        f_394: [u8; 0xF4],
        /// `+0x32C` weapon stock: weapon 10 (docs/systems/gang_ai_goals.md, buy weapons GA6).
        /// Was `f_32c`.
        stock_weapon10: u32,
        /// `+0x330` weapon stock: weapon 9 (also changed by `Gang_add_member` / `Hood_die`).
        /// Was `f_330`.
        stock_weapon9: u32,
        /// `+0x334` weapon stock: weapon 2.
        /// Was `f_334`.
        stock_weapon2: u32,
        /// `+0x338` weapon stock: weapon 1.
        /// Was `f_338`.
        stock_weapon1: u32,
        /// `+0x33C` weapon stock: weapon 3.
        /// Was `f_33c`.
        stock_weapon3: u32,
        /// `+0x340` explosives stock.
        /// Was `f_340`.
        stock_explosives: u32,
        /// `+0x51C` wage mode: 1 = the gang pays half of its wage bill (`Gang_pay_wages` 0x6D3D20).
        /// Was `f_51c`.
        wage_mode: super::SaveOnly<u8>,
        /// `+0x58C` the AI planning wants a car (read by the Buy Vehicles goal).
        /// Was `f_58c`.
        ai_wants_car: u32,
        /// `+0x590`: 0 from `Gang_ctor` (0x6CB3D3) and never changed — the other writers FieldUses finds (0x503AF0,
        /// 0x506A90, 0x5A9CE0, 0x5AA580, 0x5AB500) work on the organiser object (`+0x640` = its gang), and no
        /// instruction has `0x590` as an immediate; 0 in all 2068 gangs of 517 files (run 50 h).
        f_590: u32,
        /// `+0x4CB` running for mayor (the campaign costs a quarter of the territory's land value each week).
        /// Was `f_4cb`.
        running_for_mayor: u8,
        /// `+0x4CC` the gang's boss won the mayor election (`sim::election_week::week_world` sets 1); read by the
        /// game-end checks (game_end.md).
        f_4cc: u8,
        /// `+0x4CD` out of the game (boss jailed / killed; `Gang_week_update` takes the release branch).
        /// Was `f_4cd`.
        out_of_game: u8,
        /// `+0x4D0`: copied into the Hall of Fame entry `+0x10` (`HallOfFame_add` 0x667DA0), otherwise only set to 0
        /// by `Gang_ctor` (0x6CB39D) and loaded / saved (0x4FC2E0 / 0x4FE990 / 0x503230 write the organiser's own
        /// `+0x4D0`); 0 in all 2068 gangs of 517 files (run 50 h), so the Hall of Fame field is always 0.
        f_4d0: u32,
        /// `+0x4D4` record: most blocks with the gang present (`Gang_week_update`).
        /// Was `f_4d4`.
        record_blocks: u32,
        /// `+0x4D8` record: largest gang size (`+0x528`).
        /// Was `f_4d8`.
        record_size: u32,
        /// `+0x4DC` record: highest net worth (0x6DD2A0).
        /// Was `f_4dc`.
        record_net_worth: u32,
        /// `+0x4E0` record: highest weekly income `+0x4F0 + +0x4F4`.
        /// Was `f_4e0`.
        record_income: u32,
        /// `+0x830` the accountant's hidden (not yet laundered) tax money: + each week's cut, − intelligence × legal income / 31 (`Accountant_week` 0x4BEF30); drives the kind-2 suspicion byte (docs/systems/save_pairs.md). Saved games only.
        /// Was `f_830`.
        hidden_tax: super::SaveOnly<u32>,
        /// `+0x4EC` the newspaper milestone bits already reported (`sim::news::headlines`; bits 0x3F800 the weekly
        /// income levels).
        f_4ec: u32,
        /// `+0x4E8` week counter tied to the lawyer `+0x48C` (`Gang_week_update`; game-end code 4).
        /// Was `f_4e8`.
        lawyer_weeks: u32,
        /// `+0x594 + 4 g` (4 × i32): the "power" of gang g as this gang sees it (`Gang_ai_power`).
        /// Was `f_594`. [`super::GangWords`] (run 82 y): one per gang, 8 wide in memory.
        ai_power: super::GangWords,
        /// `+0x488` the accountant (type 0x1A).
        t1a: Option<Type1A>,
        /// `+0x48C` the lawyer (type 0x1B).
        t1b: Option<Type1B>,
        /// `+0x490 + g` four bytes, 127 each (`Gang_init` 0x6CBE10, 0x6CBEF0) and never changed: the only readers are
        /// 0x5A69A0 and `Chunk21_eval_conditions` 0x5A6490, which has no caller (0x5A69A0 is called only from
        /// it); 0x7F7F7F7F in all 2068 gangs of 517 files (run 50 h). No meaning in play.
        f_490: super::GangBytes,
        /// `+0x4BB + g` stance towards gang g (0 alliance … 4 war; gang_ai.md).
        /// Was `f_4bb`.
        stance: super::GangBytes,
        /// `+0x4BF + g` diplomacy offer to gang g (organiser diplomacy page).
        /// Was `f_4bf`.
        diplomacy_offer: super::GangBytes,
        /// `+0x4C3 + g` last week's stances.
        /// Was `f_4c3`.
        last_stance: super::GangBytes,
        /// `+0x4C7 + g` stance weight 2, 7, 12, 17, 22 for stance 0..4.
        /// Was `f_4c7`.
        stance_weight: super::GangBytes,
        /// `+0x4B4..+0x4BA` the AI personality (7 bytes, gang_ai.md `Personality`).
        /// Was `f_4b4`.
        personality: [u8; 7],
        /// `+0x514` cash (negative cash eliminates the gang).
        /// Was `f_514`.
        cash: u32,
        /// `+0x518` spending allowance for next week: (cash − `+0x4FC` − `+0x500`) / 2 at difficulty 0, × 4 / 5 otherwise; spent by the AI goals.
        /// Was `f_518`.
        allowance: u32,
        /// `+0x528` gang size (`Gang_size` 0x6D8B80, set weekly; stale once the gang is out).
        /// Was `f_528`.
        size: u32,
        /// `+0x52C` hostility memory: 4 × 4 bytes (row k = k weeks ago, column = gang). Stays four columns with more
        /// gangs (run 82 y): it has no live writer (`gang_ai::apply_hostility_memory`), so it only decays what a
        /// save brought, and an 8-gang game (always a new Fan city) starts with it 0.
        /// Was `f_52c`.
        hostility_memory: [u8; 16],
        /// `+0x81E + g` the hostility towards gang g at the end of the last diplomacy step.
        /// Was `f_81e`.
        diplomacy_hostility: super::GangBytes,
        /// `+0x4F0` this week's legal income (kinds 3 / 9; zeroed by the week processing).
        /// Was `f_4f0`.
        legal_income: u32,
        /// `+0x4F4` this week's illegal income (kind-2 businesses).
        /// Was `f_4f4`.
        illegal_income: u32,
        /// `+0x4F8` this week's other income: property sales (`Gang_sell_property`), goods sales.
        /// Was `f_4f8`.
        other_income: u32,
        /// `+0x4FC` this week's wages (`Gang_pay_wages` 0x6D3D20) plus the lawyer's cost.
        /// Was `f_4fc`.
        wages: u32,
        /// `+0x500` this week's bribes: the accounts page 0x51FA90 shows it as "Bribes:" (docs/systems/ui.md, page 7);
        /// writers `Order_bribe_step` 0x75F940, `Order_bribe_act` 0x4DD6A0.
        f_500: u32,
        /// `+0x508` this week's purchases: "Purchases:" on the accounts page 0x51FA90 (docs/systems/ui.md, page 7);
        /// added by `Order_buy_finish` 0x4CC8F0, the legal-business weekly code near 0x627493 (`TileKind6_week` /
        /// `TileKind7_week`) and the kind-4 settlement in 0x6ED000.
        f_508: u32,
        /// `+0x50C` this week's tax: 20 % of the profit.
        /// Was `f_50c`.
        tax: u32,
        /// `+0x510` tax paid (tax − the accountant's cut).
        /// Was `f_510`.
        tax_paid: u32,
        /// `+0x504` this week's other costs, labelled on the accounts page 0x51FA90 (docs/systems/ui.md, page
        /// 7); the election campaign cost, the bribe paid by `Order_bribe_finish` 0x4CE3A0, kind-2 business costs
        /// from 0x6ED000, `TileKind6_week` / `TileKind7_week`, `Game_tick`.
        f_504: u32,
        /// `+0x82C`: set to 0 by `Gang_ctor` (0x6CB4CD) and `Gang_week_update`, otherwise only loaded / saved — no
        /// reader (FieldUses 0x82C, no immediate 0x82C); 0 in all 2068 gangs of 517 files (run 50 h).
        f_82c: u32,
        /// `+0x520` the number of hoods this gang currently sees (person slot `+0x98` +1 / `+0x94` −1,
        /// `tick::hood_goals::seen_by_gang`).
        f_520: u32,
        /// `+0x524` the seen hoods that stand in this gang's territory (`seen_by_gang` and `HoodBase_update_territory`
        /// 0x462820 when a seen hood crosses into / out of the territory).
        f_524: u32,
        /// `+0x824` the gang's Hall of Fame identity: `GetTickCount` at `Gang_ctor` (0x6CB406..0x6CB411);
        /// `HallOfFame_add` 0x667DA0 stores it in the entry (`+0x60`) and replaces an older entry with the same id
        /// instead of adding a second one for the same game.
        f_824: u32,
        /// `+0x828` bit mask of hood types the AI wants to hire next week (`Gang_ai_hire`).
        /// Was `f_828`.
        ai_hire_mask: u32,
        /// `+0x53C` bit grid of blocks (40 × 32): set only for the local player's gang (game `+0x210`) by
        /// `Plan_territory_edges` 0x5C3C80 when the City Plan Territory overlay is built: cleared, then a bit per block
        /// where another gang has a claim the player knows of (`Block_claimed_by` 0x556020); the territory is `grid_b`.
        /// Scan run 50 h: set in 456 of 2068 gangs, never equal to or inside `grid_b`.
        grid_a: BitGrid,
        /// `+0x54C` territory: one bit per block (`PowerShare_week`, campaign cost).
        grid_b: BitGrid,
        /// `+0x56C` bit grid of tiles (200 × 160): only `Gang_ctor` / the destructor / the loaders / the save touch it
        /// (FieldUses 0x56C; the other 0x56C users are the organiser, front end and main menu objects); empty in all
        /// 2068 gangs of 517 files (run 50 h).
        grid_c: BitGrid,
        /// `+0x494` list of 8-byte records.
        pairs: Vec<[u8; 8]>,
        /// `+0x2BC` 20 bytes: the gang's short name (NUL-terminated; `sim::new_game` copies it, the organiser's
        /// gang headers show it).
        f_2bc: [u8; 20],
        garage: Garage,
        base: HoodBase,
        /// `+0xF8` gang index 0..3 (colour, slot).
        /// Was `f_f8`.
        gang_index: u8,
        /// `+0x104` list.
        t1f_a: Vec<Type1F>,
        /// `+0x124` list.
        t1f_b: Vec<Type1F>,
        /// `+0x1C4` list.
        t1c: Vec<Type1C>,
        /// `+0x144` list.
        hoods_a: Vec<Hood>,
        hoods_b: Vec<Hood>,
        any: AnyHoods,
        vehicles: Vec<RoadVehicle>,
        ids: Vec<u32>,
        paths: Vec<GangPath>,
        tree: GangTree,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The four bytes of a slot count, little-endian, through the reader.
    fn count(bytes: [u8; 4]) -> (bool, usize) {
        slot_count(&mut Cur::new(&bytes, "test slot count")).unwrap()
    }

    /// The +0x240 count is signed (original read callers 0x497A92 / 0x497B44): a non-positive count means
    /// "no array", a positive one is the number of slots; only a negative one is stored as -1 again. Hand-made
    /// bytes; no game data.
    #[test]
    fn slot_count_is_signed() {
        assert_eq!(count(0xFFFF_FFFFu32.to_le_bytes()), (true, 0), "-1 means no array (a shipped save stores it)");
        assert_eq!(count(0xFFFF_FFFEu32.to_le_bytes()), (true, 0), "-2 means no array");
        assert_eq!(count(0x8000_0000u32.to_le_bytes()), (true, 0), "the most negative i32 means no array");
        assert_eq!(count(0u32.to_le_bytes()), (false, 0), "0 means no array and is written back as 0");
        assert_eq!(count(1u32.to_le_bytes()), (false, 1));
        assert_eq!(count(24u32.to_le_bytes()), (false, 24));
    }
}