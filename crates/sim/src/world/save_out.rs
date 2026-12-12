// SPDX-License-Identifier: GPL-3.0-or-later
//! Saving the live world: the inverse of the world builder (`super::build`, `World::from_save`).
//!
//! Every object's data is cloned and its owned objects (the [`ChildList`]s) are put back into the `formats`
//! struct fields they came from, in their current order; removed objects are left out. The result can be written
//! with `formats::save::write_chunks` and the packer. Spec: docs/formats/save_write.md ("Saving the live world").
//!
//! Chunk 12 (the references) is rebuilt from the objects' [`Link`]s by `super::refs_out` ([`World::to_refs`]).

use super::object::*;
use super::World;
use formats::chunks::Chunk;
use formats::save::objects::chunks::{
    Chunk10, Chunk14, Chunk15, Chunk22, Chunk5, Chunk6, Chunk9, ChunkGang, GangStats, MixedHood, Object as SaveObject,
    Objects, Resident,
};
use formats::save::objects::person::*;
use formats::save::objects::vehicle::{Garage, RoadVehicle, Train};
use formats::save::objects::{Fixed, SaveOnly};
use formats::save::Save;

impl World {
    /// The live (not removed) objects of `id`'s child list `field`.
    fn out_kids(&self, id: ObjId, field: &str) -> Vec<ObjId> {
        self.obj(id)
            .children
            .iter()
            .filter(|c| c.field == field)
            .flat_map(|c| c.ids.iter().copied())
            .filter(|k| !self.removed.contains(k))
            .collect()
    }

    fn data(&self, id: ObjId) -> ObjData {
        let mut d = self.obj(id).data.clone();
        stamp_order_serials(&mut d, self.order_serial);
        // HoodBase_save 0x460d00 masks the runtime-only flag bits 12-17 (0x3F000) when it writes +0x84.
        if matches!(self.layout, formats::save::header::Layout::Saved) {
            if let Some(h) = crate::tick::people::hood_base_mut(&mut d) {
                h.flags = saved_hood_flags(h.flags);
            }
        }
        d
    }

    fn out_car(&self, id: ObjId) -> formats::save::objects::vehicle::Car {
        match self.data(id) {
            ObjData::Car(b) => *b,
            d => panic!("save_out: {id:?} is not a car: {d:?}"),
        }
    }

    fn out_truck(&self, id: ObjId) -> formats::save::objects::vehicle::Truck {
        match self.data(id) {
            ObjData::Truck(b) => *b,
            d => panic!("save_out: {id:?} is not a truck: {d:?}"),
        }
    }

    fn out_road(&self, id: ObjId) -> RoadVehicle {
        match self.data(id) {
            ObjData::Truck(b) => RoadVehicle::Truck(b),
            ObjData::Car(b) => RoadVehicle::Car(b),
            d => panic!("save_out: {id:?} is not a road vehicle: {d:?}"),
        }
    }

    fn out_roads(&self, id: ObjId, field: &str) -> Vec<RoadVehicle> {
        self.out_kids(id, field).into_iter().map(|k| self.out_road(k)).collect()
    }

    fn out_vehicle(&self, id: ObjId) -> Option<RoadVehicle> {
        self.out_kids(id, "vehicle").first().map(|&k| self.out_road(k))
    }

    fn out_garage(&self, g: &mut Garage, id: ObjId) {
        g.cars = self.out_kids(id, "garage.cars").into_iter().map(|k| self.out_car(k)).collect();
        g.trucks = self.out_kids(id, "garage.trucks").into_iter().map(|k| self.out_truck(k)).collect();
    }

    fn out_train(&self, id: ObjId) -> Train {
        let ObjData::Train(mut b) = self.data(id) else { panic!("save_out: {id:?} is not the train") };
        b.carriages = Fixed(
            self.out_kids(id, "carriages")
                .into_iter()
                .map(|k| match self.data(k) {
                    ObjData::TrainCarriage(c) => *c,
                    d => panic!("save_out: {k:?} is not a carriage: {d:?}"),
                })
                .collect(),
        );
        *b
    }

    fn out_t11(&self, id: ObjId) -> Type11 {
        let ObjData::T11(b) = self.data(id) else { panic!("save_out: {id:?} is not type 0x11") };
        *b
    }

    fn out_t13(&self, id: ObjId) -> Type13 {
        let ObjData::T13(mut b) = self.data(id) else { panic!("save_out: {id:?} is not type 0x13") };
        b.bits_90 = saved_agent_bits(b.bits_90);
        *b
    }

    fn out_t12(&self, id: ObjId) -> Type12 {
        let ObjData::T12(mut p) = self.data(id) else { panic!("save_out: {id:?} is not type 0x12") };
        p.members = self.out_kids(id, "members").into_iter().map(|k| self.out_t11(k)).collect();
        p.vehicle = self.out_vehicle(id);
        *p
    }

    fn out_t14(&self, id: ObjId) -> Type14 {
        let ObjData::T14(mut p) = self.data(id) else { panic!("save_out: {id:?} is not type 0x14") };
        p.base.bits_90 = saved_agent_bits(p.base.bits_90);
        p.members = self.out_kids(id, "members").into_iter().map(|k| self.out_t13(k)).collect();
        p.vehicle = self.out_vehicle(id);
        *p
    }

    fn out_t23(&self, id: ObjId) -> Type23 {
        let ObjData::T23(mut p) = self.data(id) else { panic!("save_out: {id:?} is not type 0x23") };
        p.members = self
            .out_kids(id, "members")
            .into_iter()
            .map(|k| match self.data(k) {
                ObjData::T19(x) => *x,
                d => panic!("save_out: {k:?} is not type 0x19: {d:?}"),
            })
            .collect();
        *p
    }

    fn out_hood(&self, id: ObjId) -> Hood {
        self.out_hood_in(id, "?")
    }

    /// `ctx` names the list the hood was found in (for the panic message only).
    fn out_hood_in(&self, id: ObjId, ctx: &str) -> Hood {
        let ObjData::Hood(b) = self.data(id) else {
            let o = self.obj(id);
            panic!("save_out: {id:?} in {ctx} is not a hood: class {:?}, life state {:?}, removed {}", o.class, self.data(id).life_state(), self.removed.contains(&id))
        };
        *b
    }

    fn out_hoods(&self, id: ObjId, field: &str) -> Vec<Hood> {
        let ctx = format!("{id:?} ({:?}).{field}", self.obj(id).class);
        self.out_kids(id, field).into_iter().map(|k| self.out_hood_in(k, &ctx)).collect()
    }

    fn out_t1a(&self, id: ObjId) -> Type1A {
        let ObjData::T1A(mut p) = self.data(id) else { panic!("save_out: {id:?} is not type 0x1A") };
        p.vehicle = self.staff_vehicle(id).map(|car| self.out_road(car));
        *p
    }

    fn out_t1b(&self, id: ObjId) -> Type1B {
        let ObjData::T1B(mut p) = self.data(id) else { panic!("save_out: {id:?} is not type 0x1B") };
        p.vehicle = self.staff_vehicle(id).map(|car| self.out_road(car));
        *p
    }

    fn out_t1c_parts(&self, p: &mut Type1C, id: ObjId) {
        self.out_garage(&mut p.garage, id);
        p.hoods = self.out_hoods(id, "hoods");
    }

    fn out_t1c(&self, id: ObjId) -> Type1C {
        let ObjData::T1C(mut p) = self.data(id) else { panic!("save_out: {id:?} is not type 0x1C") };
        self.out_t1c_parts(&mut p, id);
        *p
    }

    fn out_t1f(&self, id: ObjId) -> Type1F {
        let ObjData::T1F(mut p) = self.data(id) else { panic!("save_out: {id:?} is not type 0x1F") };
        self.out_t1c_parts(&mut p.base, id);
        p.hoods_a = self.out_hoods(id, "hoods_a");
        p.hoods_b = self.out_hoods(id, "hoods_b");
        p.type1c = self.out_kids(id, "type1c").into_iter().map(|k| self.out_t1c(k)).collect();
        p.vehicles = self.out_roads(id, "vehicles");
        *p
    }

    fn out_any_hood(&self, id: ObjId) -> AnyHood {
        match self.obj(id).class {
            Class::T1A => AnyHood::T1A(Box::new(self.out_t1a(id))),
            Class::T1B => AnyHood::T1B(Box::new(self.out_t1b(id))),
            Class::T1C => AnyHood::T1C(Box::new(self.out_t1c(id))),
            Class::Hood => AnyHood::T1D(Box::new(self.out_hood(id))),
            Class::T1F => AnyHood::T1F(Box::new(self.out_t1f(id))),
            c => panic!("save_out: {id:?} ({c:?}) is not a hood class"),
        }
    }

    /// The entries of one of chunk 5's mixed lists (people for hire `+0x124`, jail `+0x1A4`) that the file can hold.
    /// The loader reads the types 0x1A, 0x1B and 0x1D there and fails the whole load on any other (0x65A5B6), but the
    /// game does leave a gangster or lieutenant in them: a conviction jails the retired original of the released one
    /// (bug GL3), and a computer gang's dropped candidate goes back for hire whatever his class (0x6D7218). The
    /// original writes him with his own record (0x65E140, 0x65E1AA) and cannot load that save (docs/BUGS.md GL7).
    /// Here a retired one is left out (his full record is among chunk 15's objects) and any other is written as the
    /// plain hood a release makes of him ([`Self::out_mixed`]). The running game is not changed.
    pub(super) fn mixed_saved(&self, list: &[ObjId]) -> Vec<ObjId> {
        let retired = |k: ObjId| matches!(self.obj(k).class, Class::T1C | Class::T1F) && self.lists.objects.contains(&k);
        list.iter().copied().filter(|&k| !self.removed.contains(&k) && !retired(k)).collect()
    }

    fn out_mixed(&self, id: ObjId) -> AnyHood {
        let mut h = match self.data(id) {
            ObjData::T1C(p) => p.base,
            ObjData::T1F(p) => p.base.base,
            _ => return self.out_any_hood(id),
        };
        h.base.base.base.base.base.kind = 0x1D;
        AnyHood::T1D(Box::new(h))
    }

    fn out_gang(&self, id: ObjId) -> Gang {
        let ObjData::Gang(mut g) = self.data(id) else { panic!("save_out: {id:?} is not a gang") };
        g.t1a = self.out_kids(id, "t1a").first().map(|&k| self.out_t1a(k));
        g.t1b = self.out_kids(id, "t1b").first().map(|&k| self.out_t1b(k));
        self.out_garage(&mut g.garage, id);
        g.t1f_a = self.out_kids(id, "t1f_a").into_iter().map(|k| self.out_t1f(k)).collect();
        g.t1f_b = self.out_kids(id, "t1f_b").into_iter().map(|k| self.out_t1f(k)).collect();
        g.t1c = self.out_kids(id, "t1c").into_iter().map(|k| self.out_t1c(k)).collect();
        g.hoods_a = self.out_hoods(id, "hoods_a");
        g.hoods_b = self.out_hoods(id, "hoods_b");
        g.any.0 = self.out_kids(id, "any").into_iter().map(|k| self.out_any_hood(k)).collect();
        g.vehicles = self.out_roads(id, "vehicles");
        *g
    }

    fn out_t20(&self, id: ObjId) -> Type20 {
        let ObjData::T20(mut p) = self.data(id) else { panic!("save_out: {id:?} is not type 0x20") };
        self.out_garage(&mut p.garage, id);
        *p
    }

    fn out_events(&self, id: ObjId) -> Vec<CrimeEvent> {
        self.out_kids(id, "events")
            .into_iter()
            .map(|k| match self.data(k) {
                ObjData::CrimeEvent(e) => *e,
                d => panic!("save_out: {k:?} is not a crime event: {d:?}"),
            })
            .collect()
    }

    fn out_t21(&self, id: ObjId) -> Type21 {
        let ObjData::T21(mut p) = self.data(id) else { panic!("save_out: {id:?} is not type 0x21") };
        self.out_garage(&mut p.garage, id);
        p.events = self.out_events(id);
        // The number of type-0x12 lists is fixed by the layout (5 in saves, 4 in scenarios): keep it.
        let n = self.obj(id).children.iter().filter(|c| c.field.starts_with("type12.")).count();
        p.type12 = (0..n)
            .map(|k| self.out_kids(id, ["type12.0", "type12.1", "type12.2", "type12.3", "type12.4"][k.min(4)]).into_iter().map(|x| self.out_t12(x)).collect())
            .collect();
        p.type11 = self.out_kids(id, "type11").into_iter().map(|k| self.out_t11(k)).collect();
        p.vehicles = self.out_roads(id, "vehicles");
        *p
    }

    fn out_t22(&self, id: ObjId) -> Type22 {
        let ObjData::T22(mut p) = self.data(id) else { panic!("save_out: {id:?} is not type 0x22") };
        self.out_garage(&mut p.garage, id);
        p.events = self.out_events(id);
        p.type14 = self.out_kids(id, "type14").into_iter().map(|k| self.out_t14(k)).collect();
        p.type13 = self.out_kids(id, "type13").into_iter().map(|k| self.out_t13(k)).collect();
        p.vehicles = self.out_roads(id, "vehicles");
        *p
    }

    /// An object of chunk 15 (any class).
    fn out_object(&self, id: ObjId) -> SaveObject {
        use SaveObject as S;
        match self.data(id) {
            ObjData::Plain(e) => S::Plain(e),
            ObjData::T07(e) => S::T07(e),
            ObjData::Tram(b) => S::Tram(b),
            ObjData::Train(_) => S::Train(Box::new(self.out_train(id))),
            ObjData::Vehicle0B(b) => S::Vehicle0B(b),
            ObjData::Truck(b) => S::Truck(b),
            ObjData::Car(b) => S::Car(b),
            ObjData::Actor(a) => S::Actor(a),
            ObjData::Civilian(p) => S::Civilian(p),
            ObjData::T15(p) => S::T15(p),
            ObjData::T16(p) => S::T16(p),
            ObjData::T18(p) => S::T18(p),
            ObjData::T24(p) => S::T24(p),
            ObjData::T20(_) => S::T20(Box::new(self.out_t20(id))),
            ObjData::T11(p) => S::T11(p),
            ObjData::T12(_) => S::T12(Box::new(self.out_t12(id))),
            // The agent writer 0x427B40 packs every type-0x13 record, wherever it is written: a retired copy that
            // lives in chunk 15 is packed like a pool agent or a leader's member (out_t13).
            ObjData::T13(_) => S::T13(Box::new(self.out_t13(id))),
            ObjData::T14(_) => S::T14(Box::new(self.out_t14(id))),
            ObjData::T19(p) => S::T19(p),
            ObjData::T23(_) => S::T23(Box::new(self.out_t23(id))),
            ObjData::T1A(_) => S::T1A(Box::new(self.out_t1a(id))),
            ObjData::T1B(_) => S::T1B(Box::new(self.out_t1b(id))),
            ObjData::T1C(_) => S::T1C(Box::new(self.out_t1c(id))),
            ObjData::Hood(p) => S::Hood(p),
            ObjData::T1F(_) => S::T1F(Box::new(self.out_t1f(id))),
            ObjData::Gang(_) => S::Gang(Box::new(self.out_gang(id))),
            ObjData::T21(_) => S::T21(Box::new(self.out_t21(id))),
            ObjData::T22(_) => S::T22(Box::new(self.out_t22(id))),
            d @ (ObjData::Junction(_) | ObjData::T7219(_) | ObjData::TrainCarriage(_) | ObjData::CrimeEvent(_)) => {
                panic!("save_out: {id:?} cannot be a chunk-15 object: {d:?}")
            }
        }
    }

    fn live(&self, v: &[ObjId]) -> Vec<ObjId> {
        v.iter().copied().filter(|k| !self.removed.contains(k)).collect()
    }

    fn out_stats(&self, i: usize) -> GangStats {
        let s = &self.gangs[i];
        GangStats {
            values: Fixed(s.stats.clone()),
            deliveries: s
                .deliveries
                .iter()
                .map(|d| formats::save::objects::chunks::Delivery {
                    vehicle: self.out_road(d.vehicle),
                    bits_4: d.bits_4,
                    f_8: d.f_8,
                    f_9: d.f_9,
                    f_a: d.f_a,
                    f_b: d.f_b,
                    f_c: d.f_c,
                })
                .collect(),
        }
    }

    /// The object chunks (5, 6–10, 14, 15, 22) of the live world.
    pub fn to_objects(&self) -> Objects {
        // run 73 d: in save form (a clone writes the live table's entries into its objects)
        if self.objects.live().any_dirty() {
            return self.clone().to_objects();
        }
        let l = &self.lists;
        let residents = self
            .live(&l.residents)
            .into_iter()
            .map(|k| match self.data(k) {
                ObjData::Civilian(p) => Resident::Civilian(p),
                ObjData::T18(p) => Resident::T18(p),
                d => panic!("save_out: resident {k:?} is {d:?}"),
            })
            .collect();
        let t24 = self.live(&l.t24).into_iter().map(|k| match self.data(k) {
            ObjData::T24(p) => *p,
            d => panic!("save_out: {k:?} is not type 0x24: {d:?}"),
        });
        let junctions = self.live(&l.junctions).into_iter().map(|k| match self.data(k) {
            ObjData::Junction(j) => *j,
            d => panic!("save_out: {k:?} is not a junction: {d:?}"),
        });
        let t7219 = self.live(&l.t7219).into_iter().map(|k| match self.data(k) {
            ObjData::T7219(t) => *t,
            d => panic!("save_out: {k:?} is not a Type7219: {d:?}"),
        });
        let actors = self.live(&l.actors).into_iter().map(|k| match self.data(k) {
            ObjData::Actor(a) => *a,
            d => panic!("save_out: {k:?} is not an actor: {d:?}"),
        });
        let mixed = |v: &[ObjId]| -> Vec<MixedHood> { self.mixed_saved(v).into_iter().map(|k| MixedHood(self.out_mixed(k))).collect() };
        let chunk5 = Chunk5 {
            residents,
            t24: t24.collect(),
            junctions: junctions.collect(),
            t23: self.live(&l.t23).into_iter().map(|k| self.out_t23(k)).collect(),
            hoods: self.live(&l.hoods).into_iter().map(|k| self.out_hood_in(k, "lists.hoods")).collect(),
            mixed_a: mixed(&l.mixed_a),
            // Saved games carry the list (possibly empty), scenarios do not.
            mixed_b: SaveOnly(match self.layout {
                formats::save::header::Layout::Scenario => None,
                _ => Some(mixed(&l.mixed_b)),
            }),
            t7219: t7219.collect(),
            actors: actors.collect(),
            t20: l.t20.map(|k| self.out_t20(k)),
        };
        let chunk22 = Chunk22 {
            t15: self.live(&l.t15).into_iter().map(|k| match self.data(k) {
                ObjData::T15(p) => *p,
                d => panic!("save_out: {k:?} is not type 0x15: {d:?}"),
            }).collect(),
            t16: self.live(&l.t16).into_iter().map(|k| match self.data(k) {
                ObjData::T16(p) => *p,
                d => panic!("save_out: {k:?} is not type 0x16: {d:?}"),
            }).collect(),
        };
        let chunk15 = Chunk15 { objects: self.live(&l.objects).into_iter().map(|k| self.out_object(k)).collect(), texts: self.values.texts.clone() };
        let v = &self.values;
        let chunk6 = Chunk6 { g_505: v.g_505, g_214: v.g_214, per_player: v.per_player, gang: self.out_gang(self.gangs[0].boss), stats: self.out_stats(0) };
        let chunk7 = ChunkGang { gang: self.out_gang(self.gangs[1].boss), stats: self.out_stats(1) };
        // a Fan game of 2..3 gangs has no gang 2 / 3 (run 82 ab: no chunk 8, chunk 9 holds only the flags)
        let slot = |i: usize| self.gangs.get(i).map(|s| ChunkGang { gang: self.out_gang(s.boss), stats: self.out_stats(i) });
        let chunk8 = slot(2);
        let chunk9 = Chunk9 { gang3: slot(3), flags: SaveOnly(v.option_flags) };
        let chunk10 = Chunk10 { t22: l.t22.map(|k| self.out_t22(k)), t21: l.t21.map(|k| self.out_t21(k)) };
        let chunk14 = Chunk14 {
            templates: v.vehicle_templates,
            train: self.out_train(l.train),
            trams: self.live(&l.trams).into_iter().map(|k| match self.data(k) {
                ObjData::Tram(b) => *b,
                d => panic!("save_out: {k:?} is not a tram: {d:?}"),
            }).collect(),
            trucks: self.live(&l.trucks).into_iter().map(|k| self.out_truck(k)).collect(),
            cars: self.live(&l.cars).into_iter().map(|k| self.out_car(k)).collect(),
        };
        // Fan, more than four gangs (run 82 y): gangs 4.. in their own chunks (a Fan V2 file)
        let more_gangs = (4..self.gangs.len()).map(|i| ChunkGang { gang: self.out_gang(self.gangs[i].boss), stats: self.out_stats(i) }).collect();
        Objects { chunk5, chunk6, chunk7, chunk8, chunk9, chunk10, chunk14, chunk15, chunk22, more_gangs }
    }

    /// The live world as a [`Save`]. `raw` = the chunk order and container flags to write (take them from the
    /// loaded file's `Save::raw`; only `id` and `flags` are used by `write_chunks::chunks`). Chunk 12 is
    /// rebuilt from the world ([`World::to_refs`]).
    ///
    /// The first u32 of chunk 2 (`game.city.seed`) is what `Game_save` 0x65D320 writes there: `rand_peek()` 0x712530
    /// of the live generator ([`crate::rng::GameRng::save_value`], docs/systems/rng.md), taken after chunks 0x17,
    /// 0x15, 0x14, 0x13, 0x12, 0, 0xB and 1 are written (none of their writers draws). A loaded world therefore
    /// never writes the loaded value back: the load reseeds with it ([`crate::rng::GameRng::after_load`]) and its
    /// object constructors draw ([`World::after_game_load`], [`crate::load_draws`]), so a save → load → save writes
    /// the advanced generator's peek the second time (`after_load(v).save_value()` after [`World::from_save`] alone).
    pub fn to_save(&self, raw: Vec<Chunk>) -> Save {
        // the retired hoods whose list entry waits for the gang's member-link fix are in game list `+0x24` in a save
        if !self.retire_later.is_empty() {
            let mut c = self.clone();
            crate::actions::flush_retired(&mut c);
            return c.to_save(raw);
        }
        // run 73 d: in save form (a clone writes the live table's entries into its objects)
        if self.objects.live().any_dirty() {
            return self.clone().to_save(raw);
        }
        let mut game = self.game.clone();
        game.city.seed = self.rng.save_value();
        // the report objects of chunk 18 (copies of order heads) also get the current global 0x79D59C (run 34 U3)
        for e in &mut game.report.entries {
            use formats::save::report::EntryData;
            match &mut e.data {
                EntryData::WithList { object, .. } | EntryData::Object { object, .. } => object.global_79d59c = self.order_serial as u16,
                EntryData::OptObject { object: Some(object), .. } => object.global_79d59c = self.order_serial as u16,
                _ => {}
            }
        }
        self.map_markers.to_saved(&mut game.chunk19);
        Save { raw, names_used: self.names_used.clone(), game, objects: self.to_objects(), refs: self.to_refs() }
    }

    /// `Game_save` 0x65D320 on the live world: `Week_fix_references` 0x6635D0 first (it repairs the live objects'
    /// references, which stay repaired after the save; its only random numbers are `Court_verdict`'s for a gang tree's
    /// A Case node with a court case, `fix_refs::gang_tree_fix`), then the chunks
    /// ([`World::to_save`]). The front end saves through this; [`World::to_save`] stays a pure encode for the
    /// byte-exact round-trip checks.
    ///
    /// The block writer 0x54F460 writes the bytes `+0x68, +0x6F, +0x69, +0x6E`, the reader 0x54EE90 reads them back
    /// as `+0x68, +0x69, +0x6E, +0x6F` (both decompiled, run 35 M3): the three bytes rotate on every save and load
    /// (`Block::b_69` / `b_6e` / `b_6f` name the reader's fields). The emulated `Game_save` of a loaded shipped save
    /// writes each block's `b_69` value in the `b_6e` place (tests/run35_week_fields.rs). [`World::to_save`] keeps
    /// the reader's order (the byte-exact round trips of the parser).
    ///
    /// Run 35 M4: the street tiles' `+0x2C` marks the World still holds as pending (the tiles of the vehicles retired
    /// in `World::vehicle_leaves`, then [`World::tile_marks`]: the weekly turn's vehicle stops, placed cars take `0x80`
    /// on their stop, the old stop loses `0xE0`; `tick::vehicle_leave::week_map`) are written into the saved tiles;
    /// the original changes the tiles at once (field compare of the emulated `Week_end`, three shipped
    /// saves: 13-19 tiles). The marks a running game applied to the tick map (`TickState::map`: the ticks' vehicle
    /// stops and lane counters) reach the World's tiles through [`sync_tick_map`], which [`World::game_save_with`]
    /// (front-end saves) and `tick::week_turn::end_week` run first (run 50 b3; was: the loaded marks).
    pub fn game_save(&mut self, raw: Vec<Chunk>) -> Save {
        self.game_save_with(raw, None)
    }

    /// [`World::game_save`] with the running game's tick state: the save's seen-list prune ([`save_prune_seen_with`])
    /// tests line of sight on its live map with its options (the fixes, e.g. `fix_gb3`), as the original runs the
    /// prune inside the live game. `None`: a fresh tick state of the World with default options.
    pub fn game_save_with(&mut self, raw: Vec<Chunk>, mut tick: Option<&mut crate::tick::TickState>) -> Save {
        crate::actions::flush_retired(self);
        self.objects.flush_all();
        // `Game_save` has only the saved-game writer (docs/systems/new_game.md, "Saving a scenario-started game"): a
        // World still in the scenario layout (a scenario file loaded as a game, `game --save Scene1.dat`, without
        // `start_scenario`) takes the saved form first. Run 65 d: such a World saved after a played week mixed both
        // forms (the sim makes new actors with 13 bit bytes) and the file did not load ("save chunk 6: need
        // 151003611 bytes"). Nothing changes for a World that has the saved layout.
        crate::new_game::to_saved_layout(self);
        if let Some(st) = &tick {
            sync_tick_map(self, st);
        }
        // The week's pending tile changes onto the World's own tiles, then back into the live tick map: the original
        // has one map and applies both the ticks' and the week's changes to it at once (a vehicle's stop takes `0x80`
        // on its tile, 0x618CD0 frees the old stop's, the week's drives write the flags of the tiles they touch); the
        // port keeps the week's changes in `tile_marks` / `vehicle_leaves` and replays them into the maps it builds.
        // Without this a *second* week's vehicle placement starts from tiles without the first week's changes (the
        // week chain: the detectives' cars of week 2 landed on other stops than the original's, 148 leaves in 2 fields).
        apply_week_marks(self);
        if let Some(st) = tick.as_deref_mut() {
            world_flags_into_map(self, st);
        }
        // The lane counters `+0x2C` bits 8-23 count the vehicles' slots on a street tile; the original lowers them as
        // its cars move, so its own saves never hold a count above the slots (run 61 a on four shipped saves). The
        // port's ticks leak them (the ticked week's save held 1,480 tiles with a surplus count, 1 field; run 60 b /
        // run 61 a are the repairs for a loaded file), so repair before the save: the saved bytes are then the
        // original's, and the state of a running game keeps the counters the next week's placement reads.
        crate::tick::vehicle_leave::clear_orphan_lanes(self);
        crate::tick::vehicle_leave::trim_lane_counts(self);
        crate::fix_refs::week_fix_references(self);
        let mut s = self.to_save(raw);
        super::tree_links::mask_saved_bribe_pointers(&mut s.objects);
        // run 76 b: chunk 20 = the running game's arrest markers (game list `+0x2A8`, kept in the tick state; empty
        // between weeks). Without a tick state the World's loaded list is written back.
        if let Some(st) = &tick {
            s.game.chunk20 = chunk20_for_save(&st.markers, |p| self.obj(p).game_id);
        }
        // Chunk 12 is written last (`Save_write_refs` 0x65F460 after every object chunk, `Game_save` 0x65D320), and
        // its actor writer 0x5A3760 first runs each alive actor's vt `+0x48` ([`save_prune_seen`], run 50 b): the
        // object chunks hold the state before that prune, chunk 12 and the live world the state after it.
        match tick {
            Some(st) => {
                save_prune_seen_with(self, st);
                // run 76 b: `Civilian_write_refs` 0x5D2560 clears each saved person's marker pointer `+0x68`
                st.markers.saved_refs(self);
            }
            None => save_prune_seen(self),
        }
        s.refs = self.to_refs();
        // `Game_save` builds a new container (`Container_create_chunk` 0x5F1050 sets every chunk's flags `+0x14` to 0):
        // a game started from a tutorial (flags 1 there) is saved with 0 (run 47 V4).
        for c in &mut s.raw {
            c.flags = 0;
        }
        for b in &mut s.game.city.blocks {
            (b.b_69, b.b_6e, b.b_6f) = (b.b_6f, b.b_69, b.b_6e);
        }
        if !self.tile_marks.is_empty() || !self.vehicle_leaves.is_empty() {
            let a = self.place_map_shared();
            let b = crate::tick::vehicle_leave::week_map(self);
            let mut marks = Vec::new();
            let (w, h) = (s.game.city.blocks_w as i32 * 5, s.game.city.blocks_h as i32 * 5);
            for y in 0..h {
                for x in 0..w {
                    if let (Some(ta), Some(tb)) = (a.tile(x, y), b.tile(x, y)) {
                        if ta.flags2c != tb.flags2c {
                            let (clear, set) = (ta.flags2c & !tb.flags2c, tb.flags2c & !ta.flags2c);
                            marks.push(crate::police_car::TileMark { x: x as i16, y: y as i16, clear, set });
                        }
                    }
                }
            }
            apply_tile_marks(&mut s, &marks);
        }
        for block in &mut s.game.city.blocks {
            write_tile_headers(block);
        }
        s
    }
}

/// 0x54F460 writes the runtime kind and anchor position; 0x6B79A0 forwards a linked part's kind.
fn write_tile_headers(block: &mut formats::save::city::Block) {
    use formats::save::city::TileBody;
    let headers: Vec<_> = block.tiles.iter().map(|t| {
        let anchor = if matches!(t.kind, 3 | 9) && t.a != -1 {
            if !(0..5).contains(&t.a) || !(0..5).contains(&t.b) {
                // TODO(verify): malformed anchor coordinates; retain the existing representation.
                return (t.kind, t.a, t.b);
            }
            let Some(a) = block.tiles.get((t.b * 5 + t.a) as usize) else { return (t.kind, t.a, t.b) };
            Some((a.kind, a.base.b_4, a.base.b_5))
        } else { None };
        let junction = match &t.body {
            TileBody::Kind0 { bits_2c, .. } => bits_2c[0] & 0x10 != 0,
            TileBody::Kind0B { .. } => true,
            _ => false,
        };
        saved_tile_header(t.kind, junction, anchor)
    }).collect();
    for (t, (kind, a, b)) in block.tiles.iter_mut().zip(headers) {
        (t.kind, t.a, t.b) = (kind, a, b);
    }
}

fn saved_tile_header(kind: u8, junction: bool, anchor: Option<(u8, u16, u16)>) -> (u8, i32, i32) {
    let kind = anchor.map_or(kind, |a| a.0);
    match (kind, anchor) {
        (0, _) => (kind, -1, i32::from(junction)),
        (3 | 9, Some((_, x, y))) => (kind, i32::from(x % 5), i32::from(y % 5)),
        _ => (kind, -1, -1),
    }
}

#[cfg(test)]
mod tree_save_tests {
    use super::*;

    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn game_save_masks_nested_bribe_pointer_but_keeps_target_and_live_data() {
        let dir = formats::GameDir::locate(&[]).expect("game installation");
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let mut save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let raw = std::mem::take(&mut save.raw);
        let mut w = World::from_save(save, tables);
        crate::new_game::to_saved_layout(&mut w);
        let target = w.gangs[0].boss;
        let id = w.obj(target).game_id.unwrap();
        let mut tree = crate::gang_ai_turn::goal_tree(&w, 1);
        tree.set_root(1);
        let mut child = tree.new_node(0x24);
        child.data[..4].copy_from_slice(&w.bribe_tag(Some(target)).to_le_bytes());
        child.data[4..].copy_from_slice(&[1, 2, 3, 4]);
        tree.root.as_mut().unwrap().children.push(child);
        crate::gang_ai_turn::store_goal_tree(&mut w, 1, &tree);
        // Older saves can contain a nonzero pointer word alongside the chunk-12 target.
        let root = crate::week::gang_data_mut(&mut w, 1).tree.root.as_mut().unwrap();
        root.children[0].head.f_08[..4].copy_from_slice(&0x12345678u32.to_le_bytes());
        let live = root.clone();
        let bytes = formats::save::write::save_file(&w.game_save(raw), None).unwrap();
        let saved = formats::save::parse(&bytes).unwrap();
        let root = saved.objects.chunk7.gang.tree.root.unwrap();
        assert_eq!(root.head, live.head);
        assert_eq!(root.children[0].head.f_08, [0, 0, 0, 0, 1, 2, 3, 4]);
        assert_eq!(saved.refs.gangs[1].0.tree.root.as_ref().unwrap().children[0].f_8, Some(Some(id)));
        assert_eq!(crate::week::gang_data(&w, 1).tree.root.as_ref(), Some(&live));
        assert_eq!(w.bribe_node_tag(w.gangs[1].boss, 1), w.bribe_tag(Some(target)));
    }
}

#[cfg(test)]
mod staff_vehicle_tests {
    use super::*;

    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn save_writes_a_borrowed_vehicle_without_transferring_ownership() {
        let dir = formats::GameDir::locate(&[]).expect("game installation");
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let save = formats::save::parse(&std::fs::read(dir.path("Scenarios/Scene1.dat")).unwrap()).unwrap();
        let mut w = World::from_save(save, tables);
        let find = |class| ObjId(w.objects.iter().position(|o| o.class == class).unwrap() as u32);
        let lawyer = find(Class::T1B);
        let truck = find(Class::Truck);
        let detective = find(Class::T12);
        crate::actions::attach(&mut w, truck, detective, "vehicle");
        let owner = Some((detective, "vehicle"));

        w.set_staff_escort_vehicle(lawyer, Some(truck));
        assert_eq!(w.obj(truck).owner, owner);
        assert_eq!(w.staff_vehicle(lawyer), Some(truck));
        assert_eq!(w.out_t1b(lawyer).vehicle, Some(w.out_road(truck)));

        w.set_staff_escort_vehicle(lawyer, None);
        assert_eq!(w.out_t1b(lawyer).vehicle, None);
        assert_eq!(w.obj(truck).owner, owner);
    }
}

#[cfg(test)]
mod mixed_list_tests {
    use super::*;
    use crate::world::GameList;

    /// A retired lieutenant in the jail list (a conviction, bug GL3) and a living one among the people for hire (a
    /// dropped candidate): the save loads, the first is left out of the list and the second comes back as a hood.
    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn a_lieutenant_in_the_jail_or_for_hire_list_still_saves_a_loadable_file() {
        let dir = formats::GameDir::locate(&[]).expect("game installation");
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let bytes = std::fs::read(dir.path("Scenarios/Scene1.dat")).unwrap();
        let save = formats::save::parse(&bytes).unwrap();
        let raw = save.raw.clone();
        let mut w = World::from_save(save, tables.clone());
        crate::new_game::to_saved_layout(&mut w);
        let lts: Vec<(ObjId, ObjId)> = w.gangs.iter().filter_map(|g| w.obj(g.boss).child_list("t1f_a").first().map(|&lt| (g.boss, lt))).collect();
        let ((gang, jailed), (_, loose)) = (lts[0], lts[1]);
        assert!(crate::actions::sack(&mut w, gang, jailed), "the sacked lieutenant leaves as a hood copy");
        assert!(w.list(GameList::Objects).contains(&jailed), "his old object is retired");
        w.lists.mixed_b.push(jailed);
        crate::actions::detach(&mut w, loose);
        w.list_add_unique(GameList::MixedA, loose);
        let loose_id = w.obj(loose).data.game_id();
        let (jail, hire) = (w.lists.mixed_b.len(), w.lists.mixed_a.len());

        let out = formats::save::write::write_packed(&formats::save::write_chunks::chunks(&w.to_save(raw))).expect("encode");
        let loaded = World::from_save(formats::save::parse(&out).expect("the save loads"), tables);

        assert_eq!(w.lists.mixed_b.len(), jail, "saving does not change the running game");
        assert_eq!(loaded.lists.mixed_b.len(), jail - 1);
        assert_eq!(loaded.lists.mixed_a.len(), hire);
        let back = loaded.lists.mixed_a.iter().find(|&&k| loaded.obj(k).data.game_id() == loose_id).expect("still for hire");
        assert_eq!(loaded.obj(*back).class, Class::Hood);
    }
}

#[cfg(test)]
mod tile_header_tests {
    #[test]
    fn tile_headers_use_runtime_kind_and_anchor() {
        let cases = [
            (0, false, None, (0, -1, 0)),
            (0, true, None, (0, -1, 1)),
            (1, false, None, (1, -1, -1)),
            (2, false, None, (2, -1, -1)),
            (3, false, None, (3, -1, -1)),
            (9, false, None, (9, -1, -1)),
            (6, false, None, (6, -1, -1)),
            (13, false, None, (13, -1, -1)),
            (3, false, Some((9, 7, 18)), (9, 2, 3)),
            (9, false, Some((3, 7, 18)), (3, 2, 3)),
        ];
        for (kind, junction, anchor, expected) in cases {
            assert_eq!(super::saved_tile_header(kind, junction, anchor), expected);
        }
    }
}

#[cfg(test)]
mod week_marks_tests {
    use formats::save::city::{Block, Tile, TileBase, TileBody};

    /// A hand-made block grid: `bw` blocks of 25 street tiles, `flags` = the `+0x2C` bytes (all zero here); block 1
    /// tile 6 is a kind-1 tile (a building) to show that other kinds are left alone.
    fn grid(bw: usize, bh: usize) -> formats::save::city::Blocks {
        fn tile(flags: [u8; 3], body: fn([u8; 3]) -> TileBody) -> Tile {
            let base = TileBase {
                b_7: 0,
                b_4: 0,
                b_5: 0,
                b_6: 0,
                sub_count: 0,
                subs: Vec::new(),
                b_8: 0,
                path_words: Vec::new(),
                path_bytes: Vec::new(),
                path_c: 0,
                path_e: 0,
                path_10: 0,
                path_12: 0,
            };
            Tile { kind: 0, a: -1, b: -1, base, body: body(flags) }
        }
        let street = |f: [u8; 3]| TileBody::Kind0 { b_29: 0, b_28: 0, bits_2c: f };
        formats::save::city::Blocks::new((0..bw * bh)
            .map(|bi| {
                let tiles = (0..25)
                    .map(|k| {
                        if bi == 1 && k == 6 {
                            Tile { kind: 13, body: TileBody::Plain, ..tile([0; 3], street) }
                        } else {
                            tile([0; 3], street)
                        }
                    })
                    .collect();
                Block {
                    b_68: 0,
                    b_69: 0,
                    b_6e: 0,
                    b_6f: 0,
                    v_64: 0,
                    v_6a: formats::save::objects::GangBytes::ZERO,
                    b_78: 0,
                    v_79: formats::save::objects::GangBytes::ZERO,
                    tiles,
                }
            })
            .collect())
    }

    fn flags_of(blocks: &[Block], bw: usize, x: usize, y: usize) -> [u8; 3] {
        match &blocks.get((y / 5) * bw + x / 5).and_then(|b| b.tiles.get((y % 5) * 5 + x % 5)).unwrap().body {
            TileBody::Kind0 { bits_2c, .. } => *bits_2c,
            other => panic!("not a street tile: {other:?}"),
        }
    }

    /// 0x80 taken, the lane counters in bytes 1-2: the write, its 24-bit width, a second call as a no-op
    /// (idempotent), and a tile of another kind untouched.
    #[test]
    fn week_marks_write_the_24_bit_tile_flags_and_are_idempotent() {
        let (bw, bh) = (4, 3);
        let mut blocks = grid(bw, bh);
        let marks = [(0, 0, 0x0080u32), (6, 7, 0x00_0A00 | 0x80), (3, 2, 0x00_0500), (99, 99, 0x80), (7, 11, 0x40)];
        // (x, y): (6, 7) is block 1 (6/5 = 1, 7/5 = 1 → block 1 * bw + 1 = 5), tile (7 % 5) * 5 + 6 % 5 = 11
        assert_eq!(super::write_tile_flags(&mut blocks, bw, &marks), 4, "the off-grid tile and block 1's tile 6 are skipped");
        assert_eq!(flags_of(&blocks, bw, 0, 0), [0x80, 0x00, 0x00]);
        assert_eq!(flags_of(&blocks, bw, 6, 7), [0x80, 0x0A, 0x00], "byte 1 holds the lane counters");
        assert_eq!(flags_of(&blocks, bw, 3, 2), [0x00, 0x05, 0x00]);
        assert_eq!(flags_of(&blocks, bw, 7, 11), [0x40, 0x00, 0x00]);
        // the kind-13 tile of block 1 stays a plain tile
        assert!(matches!(blocks[1].tiles[6].body, TileBody::Plain));
        assert_eq!(super::write_tile_flags(&mut blocks, bw, &marks), 0, "a second write changes nothing");
        // the width is the saved 24 bits: a value above them never reaches byte 3 (there is none)
        assert_eq!(super::write_tile_flags(&mut blocks, bw, &[(0, 0, 0xFF_FFFF)]), 1);
        assert_eq!(flags_of(&blocks, bw, 0, 0), [0xFF, 0xFF, 0xFF]);
    }

    /// The lane-counter repair halves of the save path on the same fabricated grid: an orphan counter (byte 1-2 with
    /// no vehicle holding a slot) is cleared by the repair the save runs, so a tile the week left dirty is written as
    /// the original would have it.
    #[test]
    fn lane_counters_are_the_saved_24_bit_form() {
        let (bw, bh) = (2, 2);
        let mut blocks = grid(bw, bh);
        assert_eq!(super::write_tile_flags(&mut blocks, bw, &[(1, 1, 0x00_1200)]), 1);
        assert_eq!(flags_of(&blocks, bw, 1, 1), [0x00, 0x12, 0x00]);
        assert_eq!(super::write_tile_flags(&mut blocks, bw, &[(1, 1, 0)]), 1, "clearing it back");
        assert_eq!(flags_of(&blocks, bw, 1, 1), [0x00, 0x00, 0x00]);
    }
}

#[cfg(test)]
mod chunk20_tests {
    use super::chunk20_for_save;
    use crate::tick::arrest_marker::{Marker, Markers};
    use crate::world::ObjId;

    /// The save writer's chunk 20: the listed markers' objects and then their people, flat, without counts -- and
    /// nothing for an unlisted marker or between weeks (an empty marker list).
    #[test]
    fn chunk20_carries_the_markers_people_uncounted() {
        let mut m = Markers { next_serial: 9, ..Markers::default() };
        m.list.push(Marker { people: vec![ObjId(4), ObjId(9)], ..Marker::default() });
        m.list.push(Marker { people: vec![ObjId(7)], unlisted: true, ..Marker::default() });
        m.list.push(Marker { mode: 3, done: true, people: vec![ObjId(2)], ..Marker::default() });
        // a game id of None (a person the World no longer holds) is written as 0, as the original writes a null id
        let c = chunk20_for_save(&m, |p| match p.0 {
            9 => None,
            _ => Some(p.0 + 100),
        });
        assert_eq!(c.entries.len(), 2, "only the listed markers get an object");
        assert_eq!(c.people, vec![104, 0, 102], "flat, in list order, no count between markers");
        let empty = chunk20_for_save(&Markers::default(), |_| None);
        assert!(empty.entries.is_empty() && empty.people.is_empty());
    }

    /// `--fix-bug GZ3`: the same save with the people left out (what every shipped save looks like, and what the
    /// original's own loader can read), everything else unchanged.
    #[test]
    fn gz3_fix_leaves_the_marker_people_out() {
        let mut m = Markers { next_serial: 9, ..Markers::default() };
        m.list.push(Marker { people: vec![ObjId(4), ObjId(9)], ..Marker::default() });
        let orig = super::chunk20_with(&m, false, |p| Some(p.0 + 100));
        let fixed = super::chunk20_with(&m, true, |p| Some(p.0 + 100));
        assert_eq!(orig.people, vec![104, 109]);
        assert!(fixed.people.is_empty(), "the fix writes no people");
        assert_eq!(orig.entries, fixed.entries, "the markers themselves are unchanged");
        // and the default switch is off: the original's behaviour unless the front end turns it on
        assert!(!super::fix_gz3());
        assert_eq!(super::chunk20_for_save(&m, |p| Some(p.0 + 100)).people, vec![104, 109]);
    }
}

/// Save chunk 20 of a running game: the listed markers (`Markers::to_saved`, writer 0x521530 per object) and then,
/// from `Save_write_refs` 0x65F460 -> 0x5215D0, the game ids of their people -- each marker's `+0x28` list in order,
/// flat and **without counts** (the original's own loader 0x5216E0 expects a count here, so the original cannot read
/// a mid-week save with a marker holding people; the port writes what the writer writes, as the save comparison of
/// the tick run needs). Between weeks the list is empty and nothing changes. `--fix-bug GZ3` leaves the people out
/// (the shipped saves' shape, which the original loads).
fn chunk20_for_save(
    markers: &crate::tick::arrest_marker::Markers,
    game_id: impl Fn(ObjId) -> Option<u32>,
) -> formats::save::misc::Chunk20 {
    chunk20_with(markers, fix_gz3(), game_id)
}

fn chunk20_with(
    markers: &crate::tick::arrest_marker::Markers,
    fix_gz3: bool,
    game_id: impl Fn(ObjId) -> Option<u32>,
) -> formats::save::misc::Chunk20 {
    let mut c = markers.to_saved();
    if !fix_gz3 {
        c.people = markers.saved_people(game_id);
    }
    c
}

static FIX_GZ3: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `--fix-bug GZ3` (docs/BUGS.md): `Save_write_refs` 0x65F460 -> 0x5215D0 appends the chunk-20 markers' people
/// without a count while the loader's reader 0x5216E0 expects one, so the original cannot load such a save. The fix
/// leaves the people out of the file (the shape every shipped save has, and the marker's people are rebuilt from the
/// persons' own `+0x68` when a file has them). Set at start-up by the front end; the default reproduces the original.
pub fn set_fix_gz3(on: bool) {
    FIX_GZ3.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn fix_gz3() -> bool {
    FIX_GZ3.load(std::sync::atomic::Ordering::Relaxed)
}

/// What the actor part writer 0x5A3760 (vt `+0x1C` of the actor classes, called by `Save_write_refs` 0x65F460)
/// does to the live actor before it writes the seen list `+0x2C..` (disassembly / decompile, run 50 b):
/// - dead (life bits 27-29 of `+0x24` set): the count bits 5-6 of `+0x28` are cleared (the list is emptied here);
/// - alive: its vt `+0x48`, `Actor_drop_dead_links` 0x5A3F10 in every actor vtable (VtRefs: 23 vtables), with the
///   class's vt `+0x44` and the dropped persons' vt `+0x94` (`Hood_unseen_by_gang` 0x462620 for the hood classes,
///   `Person_unseen_by_gang` 0x5D24E0 = `ret` for the others). vt `+0x44` (VtSlot): `Police_can_see` 0x5199B0
///   (0x11 vtable 0x77F530, 0x12 0x782360), `Fbi_can_see` 0x427FE0 (0x13 0x77E000, 0x14 0x77FD68), both
///   [`crate::patrol::officer::can_see`]; `Gangster_can_see` 0x4DCC10 (0x1C 0x77EF60, 0x1F 0x77E848), `Hood_can_see`
///   0x6F6660 (0x1D 0x781878), [`crate::tick::hood_goals::can_see`]; `Actor_can_see_near` 0x5A4000 for every other
///   actor class ([`crate::tick::actor_message::drop_dead_links_world`]).
///
/// So a save keeps the seen lists as the prune leaves them, including its skip of the slot after a dropped one (a
/// dead person moved into it stays listed and is written), and the live game goes on with the pruned lists. The
/// line-of-sight tests use a fresh tick map of the World ([`crate::tick::TickState::new`], default options); a
/// running game passes its own tick state ([`save_prune_seen_with`], [`World::game_save_with`]).
pub fn save_prune_seen(w: &mut World) {
    let mut st = crate::tick::TickState::new(w);
    st.next_order_id = w.order_serial;
    save_prune_seen_with(w, &mut st);
}

/// [`save_prune_seen`] on a given tick state (its map, tables and options: run 50 b2, the prune is part of the
/// live game in the original, so the line of sight sees the running game's map and the fixes chosen for it).
pub fn save_prune_seen_with(w: &mut World, st: &mut crate::tick::TickState) {
    use crate::patrol::officer;
    let crate::tick::TickState { map, anims, actions, sin, stubs, next_order_id, opts, unsaved, markers, vehicle_anims, .. } = st;
    let d = crate::tick::people::TickData { map, anims, actions, sin, vehicle_anims };
    let mut r = crate::tick::people::PeopleRun { d: &d, stubs, opts: opts.people, next_order_id, g_16f0: false, unsaved, markers };
    for i in 0..w.objects.len() {
        let id = ObjId(i as u32);
        if w.removed.contains(&id) {
            continue;
        }
        let Some(life) = w.obj(id).data.life_state() else { continue };
        let list = officer::seen(w, id);
        if list.count & 3 == 0 {
            continue;
        }
        if life != 0 {
            officer::set_seen(w, id, &Default::default());
            continue;
        }
        match w.obj(id).class.type_id() {
            Some(0x11..=0x14) => {
                let Some(p) = r.load(w, id) else { continue };
                let mut list = list;
                officer::prune(&p, w, &mut r, &mut list);
                officer::set_seen(w, id, &list);
            }
            Some(0x1A..=0x1F) => {
                let Some(p) = r.load(w, id) else { continue };
                let mut list = list;
                crate::tick::hood_goals::prune(&p, w, &mut r, &mut list);
                officer::set_seen(w, id, &list);
            }
            _ => {
                crate::tick::actor_message::drop_dead_links_world(w, id);
            }
        }
    }
}

/// The order heads' serial field (`RouteHead::g_79d59c`, head `+0x08`) as `Game_save` 0x65D320 writes it: every
/// order head's writer writes the **current** global 0x79D59C, not the head's own value (run 34 U2 / U3,
/// re/notes/run34_serials_handover.md; all heads of a shipped save hold the same value, which the loader leaves in the
/// global, `tick::run::last_order_id`). Covers the person's route, the route lists of the classes 0x11 - 0x14 and the
/// hood classes, the lawyer's items and the lieutenant's plans.
pub fn stamp_order_serials(d: &mut ObjData, v: i16) {
    fn routes(rs: &mut [Route], v: i16) {
        for r in rs {
            r.head.g_79d59c = v;
        }
    }
    if let Some(c) = d.civilian_mut() {
        if let Some(r) = c.base.route.as_mut() {
            r.head.g_79d59c = v;
        }
    }
    match d {
        ObjData::T11(p) => routes(&mut p.routes, v),
        ObjData::T12(p) => routes(&mut p.base.routes, v),
        ObjData::T13(p) => routes(&mut p.routes, v),
        ObjData::T14(p) => routes(&mut p.base.routes, v),
        ObjData::Hood(p) => routes(&mut p.base.routes, v),
        ObjData::T1A(p) => {
            routes(&mut p.base.routes, v);
            routes(&mut p.routes, v);
        }
        ObjData::T1B(p) => {
            routes(&mut p.base.routes, v);
            routes(&mut p.routes, v);
            for i in &mut p.items {
                i.head.g_79d59c = v;
            }
        }
        ObjData::T1C(p) => {
            routes(&mut p.base.base.routes, v);
            routes(&mut p.routes, v);
        }
        ObjData::T1F(p) => {
            routes(&mut p.base.base.base.routes, v);
            routes(&mut p.base.routes, v);
            for pl in p.plans_a.iter_mut().chain(p.plans_b.iter_mut()) {
                pl.head.g_79d59c = v;
            }
        }
        _ => {}
    }
}

/// Agent save routine 0x427B40 reuses its packed byte without clearing it before packing the next byte.
/// Apply that cumulative OR to the save copy; the live counters retain their independent bits.
fn saved_agent_bits(mut bits: [u8; 3]) -> [u8; 3] {
    bits[1] |= bits[0];
    bits[2] |= bits[1];
    bits
}

/// `HoodBase_save` 0x460d00 writes `+0x84` with bits 12-17 (0x3F000) cleared: the in-week order selection
/// bits 12-16 and bit 17 are runtime-only. The live hood keeps them; the save copy masks them.
fn saved_hood_flags(flags: u32) -> u32 {
    flags & 0xFFFC_0FFF
}

#[cfg(test)]
mod agent_save_tests {
    #[test]
    fn agent_save_accumulates_preceding_packed_bytes() {
        assert_eq!(super::saved_agent_bits([0x20, 0x01, 0x04]), [0x20, 0x21, 0x25]);
        assert_eq!(super::saved_agent_bits([0x01, 0x04, 0x80]), [0x01, 0x05, 0x85]);
    }

    #[test]
    fn hood_save_masks_runtime_flag_bits() {
        assert_eq!(super::saved_hood_flags(0xFFFF_FFFF), 0xFFFC_0FFF);
        assert_eq!(super::saved_hood_flags(0x2_0F00), 0x0F00);
        assert_eq!(super::saved_hood_flags(0x1_F000), 0);
        assert_eq!(super::saved_hood_flags(0x4_0000), 0x4_0000);
        assert_eq!(super::saved_hood_flags(0x8000_0000), 0x8000_0000);
    }
}

/// The week's pending tile changes onto the World's own street tiles, and the two pending lists emptied. The
/// original applies them at once (a vehicle's stop takes `0x80` on its tile, `0x618CD0` frees the old stop's bits,
/// `Vehicle_place_at` 0x614E10 and the week's other drives write the flags of the tiles they touch), so its live game,
/// its `Week_end` and its save all see the same tiles; the port queues them in [`World::tile_marks`] /
/// [`World::vehicle_leaves`] and replays them into the maps it builds (`week_map` / [`WeekMapCache`]) and into the save
/// copy. Without this, a *second* week's vehicle placement starts from tiles that still lack the first week's changes
/// (the week chain: the detectives' cars of week 2 landed on other stops than the original's).
/// Called at the end of the weekly turn ([`crate::tick::week_turn::flush_week_marks`]: `end_week`, `week_processing`)
/// and again by the save writer; the difference `place_map_shared` vs `week_map` is then empty, so the saved bytes do
/// not change.
///
/// [`WeekMapCache`]: crate::tick::vehicle_leave::WeekMapCache
pub fn apply_week_marks(w: &mut World) {
    if w.tile_marks.is_empty() && w.vehicle_leaves.is_empty() {
        return;
    }
    let map = crate::tick::vehicle_leave::week_map(w);
    let from = w.place_map_shared();
    let bw = w.game.city.blocks_w as usize;
    let (tw, th) = (bw as i32 * 5, w.game.city.blocks_h as i32 * 5);
    let changed: Vec<(i32, i32, u32)> = (0..th)
        .flat_map(|y| (0..tw).map(move |x| (x, y)))
        .filter_map(|(x, y)| match (from.tile(x, y), map.tile(x, y)) {
            (Some(a), Some(b)) if (a.flags2c ^ b.flags2c) & 0xFF_FFFF != 0 => Some((x, y, b.flags2c)),
            _ => None,
        })
        .collect();
    if std::env::var_os("NG_TRACE_WEEKMARKS").is_some() {
        for (x, y, f) in &changed {
            eprintln!("WEEKMARK ({x},{y}) -> {f:#x}");
        }
    }
    write_tile_flags(&mut w.game.city.blocks, bw, &changed);
    w.tile_marks.clear();
    w.vehicle_leaves.clear();
}

/// The street tiles' `+0x2C` (24 saved bits) of the tiles `(x, y, flags)` of a `blocks_w`-wide block grid written into
/// `blocks` (block `(y / 5) · bw + x / 5`, tile `(y % 5) · 5 + x % 5`); tiles of other kinds are left alone. The one
/// writer of [`apply_week_marks`] and [`world_flags_into_map`], so a fabricated block grid can test both.
fn write_tile_flags(blocks: &mut formats::save::city::Blocks, bw: usize, tiles: &[(i32, i32, u32)]) -> usize {
    use formats::save::city::TileBody;
    let mut n = 0;
    for &(x, y, v) in tiles {
        let (Ok(ux), Ok(uy)) = (usize::try_from(x), usize::try_from(y)) else { continue };
        let Some(t) = blocks.get_mut((uy / 5) * bw + ux / 5).and_then(|bl| bl.tiles.get_mut((uy % 5) * 5 + ux % 5)) else {
            continue;
        };
        if let TileBody::Kind0 { bits_2c, .. } | TileBody::Kind0B { bits_2c, .. } = &mut t.body {
            let b = [v as u8, (v >> 8) as u8, (v >> 16) as u8];
            if *bits_2c != b {
                *bits_2c = b;
                n += 1;
            }
        }
    }
    n
}

/// The street tiles' `+0x2C` (24 saved bits) of the running game's tick map written into the World's tiles where
/// they differ (run 50 b3). The original has one map: the ticks change the tiles' `+0x2C` in place (vehicle stops
/// `0x80`, destinations `0x20 / 0x40`, the lane counters), so `Week_end` and `Game_save` see those changes; the
/// port's ticks change `TickState::map` only (`run_tick` drains `World::tile_marks` into it), and the weekly code and
/// the save read the World's tiles (`Map::from_world`). Pending `World::tile_marks` / `vehicle_leaves` stay pending
/// (the tick map does not hold them yet; between ticks both are empty, `run_tick` drains them).
pub fn sync_tick_map(w: &mut World, st: &crate::tick::TickState) {
    use formats::save::city::TileBody;
    let from = w.place_map_shared();
    let bw = w.game.city.blocks_w as usize;
    let (tw, th) = (bw as i32 * 5, w.game.city.blocks_h as i32 * 5);
    for y in 0..th {
        for x in 0..tw {
            let (Some(a), Some(b)) = (from.tile(x, y), st.map.tile(x, y)) else { continue };
            if (a.flags2c ^ b.flags2c) & 0xFF_FFFF == 0 {
                continue;
            }
            let (ux, uy) = (x as usize, y as usize);
            let Some(t) = w.game.city.blocks.get_mut((uy / 5) * bw + ux / 5).and_then(|bl| bl.tiles.get_mut((uy % 5) * 5 + ux % 5)) else {
                continue;
            };
            if let TileBody::Kind0 { bits_2c, .. } | TileBody::Kind0B { bits_2c, .. } = &mut t.body {
                let v = b.flags2c;
                *bits_2c = [v as u8, (v >> 8) as u8, (v >> 16) as u8];
            }
        }
    }
}

/// The World's street-tile flags `+0x2C` into the running game's tick map where they differ (the inverse of
/// [`sync_tick_map`]): after the week's pending changes are on the World's tiles, the live map must hold them too
/// (the original's single map does).
pub fn world_flags_into_map(w: &World, st: &mut crate::tick::TickState) {
    let from = w.place_map_shared();
    let (tw, th) = (w.game.city.blocks_w as i32 * 5, w.game.city.blocks_h as i32 * 5);
    for y in 0..th {
        for x in 0..tw {
            let Some(a) = from.tile(x, y).map(|t| t.flags2c & 0xFF_FFFF) else { continue };
            let Some(mut b) = st.map.tile_mut(x, y) else { continue };
            if (a ^ b.flags2c) & 0xFF_FFFF == 0 {
                continue;
            }
            b.flags2c = a;
        }
    }
}

/// The pending tile marks on the saved street tiles' `+0x2C` bytes (block `(y / 5) · w + x / 5`, tile
/// `(y % 5) · 5 + x % 5`), see [`World::game_save`].
fn apply_tile_marks(s: &mut Save, marks: &[crate::police_car::TileMark]) {
    use formats::save::city::TileBody;
    let bw = s.game.city.blocks_w as usize;
    for m in marks {
        let (Ok(x), Ok(y)) = (usize::try_from(m.x), usize::try_from(m.y)) else { continue };
        let Some(t) = s.game.city.blocks.get_mut((y / 5) * bw + x / 5).and_then(|b| b.tiles.get_mut((y % 5) * 5 + x % 5)) else {
            continue;
        };
        if let TileBody::Kind0 { bits_2c, .. } | TileBody::Kind0B { bits_2c, .. } = &mut t.body {
            let v = u32::from(bits_2c[0]) | u32::from(bits_2c[1]) << 8 | u32::from(bits_2c[2]) << 16;
            let v = (v & !m.clear) | m.set;
            *bits_2c = [v as u8, (v >> 8) as u8, (v >> 16) as u8];
        }
    }
}
