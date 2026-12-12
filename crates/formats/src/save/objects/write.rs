// SPDX-License-Identifier: GPL-3.0-or-later
//! Writing the object chunks back: [`Wr`] is the inverse of [`Rd`](super::Rd) (docs/formats/save_write.md). The
//! `record!` structs get it from the macro; the hand-written readers have their writers here. Format-dependent
//! fields ([`Wide`], [`ActorBits`]) follow [`super::format`], like the readers.

use super::chunks::{Delivery, Marker, MixedHood, Object, Resident, Str8};
use super::person::{ActorBits, AnyHood, AnyHoods, Route, Step, StepArgs, TreeNode, Type1A, Type1F, Type1FSlot, Type21};
use super::vehicle::{DrivePlan, RoadVehicle, Vehicle, Waypoint};
use super::{BitGrid, Blob, Fixed, SaveOnly, ScenOnly, Wide};

/// Writing one value the way the game's save methods do (inverse of `Rd`).
pub(crate) trait Wr {
    fn wr(&self, w: &mut Vec<u8>);
}

impl Wr for u8 {
    fn wr(&self, w: &mut Vec<u8>) {
        w.push(*self);
    }
}
impl Wr for u16 {
    fn wr(&self, w: &mut Vec<u8>) {
        w.extend_from_slice(&self.to_le_bytes());
    }
}
impl Wr for i16 {
    fn wr(&self, w: &mut Vec<u8>) {
        w.extend_from_slice(&self.to_le_bytes());
    }
}
impl Wr for u32 {
    fn wr(&self, w: &mut Vec<u8>) {
        w.extend_from_slice(&self.to_le_bytes());
    }
}
impl<const N: usize> Wr for [u8; N] {
    fn wr(&self, w: &mut Vec<u8>) {
        w.extend_from_slice(self);
    }
}
/// `u32 count; count × T`.
impl<T: Wr> Wr for Vec<T> {
    fn wr(&self, w: &mut Vec<u8>) {
        (self.len() as u32).wr(w);
        for v in self {
            v.wr(w);
        }
    }
}
/// `u32 present (1); T`.
impl<T: Wr> Wr for Option<T> {
    fn wr(&self, w: &mut Vec<u8>) {
        match self {
            None => 0u32.wr(w),
            Some(v) => {
                1u32.wr(w);
                v.wr(w);
            }
        }
    }
}
impl<T: Wr> Wr for Box<T> {
    fn wr(&self, w: &mut Vec<u8>) {
        (**self).wr(w);
    }
}
/// Written by the format, as the reader reads it (run 65 d): a saved-game field is left out of a scenario, and a
/// saved game always holds it (`T::default()` when the value is missing; `sim::new_game::to_saved_layout` gives
/// the original's values before a live save, `World::game_save_with`). The writer's length so always follows the
/// reader's; a scenario-layout World that was played is still not fully writable in the scenario layout (e.g. the
/// police's fifth type-0x12 list), which is why the live save converts it first.
impl<T: Wr + Default> Wr for SaveOnly<T> {
    fn wr(&self, w: &mut Vec<u8>) {
        if super::format() == super::Format::Save {
            match &self.0 {
                Some(v) => v.wr(w),
                None => T::default().wr(w),
            }
        }
    }
}
/// As [`SaveOnly`]'s writer, the other way round.
impl<T: Wr + Default> Wr for ScenOnly<T> {
    fn wr(&self, w: &mut Vec<u8>) {
        if super::format() == super::Format::Scenario {
            match &self.0 {
                Some(v) => v.wr(w),
                None => T::default().wr(w),
            }
        }
    }
}
/// The original layouts' four bytes of a [`super::GangBytes`] (debug-checks that gangs 4..7 are 0).
pub(crate) fn write_gang_bytes(v: super::GangBytes) -> u32 {
    debug_assert!(
        v.0[super::ORIGINAL_GANGS..].iter().all(|&b| b == 0),
        "per-gang bytes of gangs 4..7 ({:?}) do not fit the original layouts",
        v.0
    );
    v.low_u32()
}
impl Wr for super::GangBytes {
    fn wr(&self, w: &mut Vec<u8>) {
        let n = crate::save::gang_width();
        if n == super::ORIGINAL_GANGS {
            write_gang_bytes(*self).wr(w)
        } else {
            w.extend_from_slice(&self.0[..n])
        }
    }
}
impl<const N: usize> Wr for super::GangTable<N> {
    fn wr(&self, w: &mut Vec<u8>) {
        w.extend_from_slice(self.saved())
    }
}
impl Wr for super::GangWords {
    fn wr(&self, w: &mut Vec<u8>) {
        let n = crate::save::gang_width();
        debug_assert!(n > super::ORIGINAL_GANGS || self.0[n..].iter().all(|&v| v == 0), "per-gang words of gangs 4..7 ({:?}) do not fit the original layouts", self.0);
        for v in &self.0[..n] {
            (*v as u32).wr(w)
        }
    }
}
impl Wr for super::Coord {
    fn wr(&self, w: &mut Vec<u8>) {
        if crate::save::wide() {
            self.0.wr(w)
        } else {
            debug_assert!(self.0 < 256, "tile position {} does not fit the save's byte (Fan V2 layout)", self.0);
            w.push(self.0 as u8)
        }
    }
}
impl Wr for super::CoordOr {
    fn wr(&self, w: &mut Vec<u8>) {
        if crate::save::wide() {
            self.0.wr(w)
        } else {
            debug_assert!(self.0 < 256 || self.0 == crate::save::POS_NONE, "tile position {} does not fit the save's byte (Fan V2 layout)", self.0);
            w.push(self.0 as u8)
        }
    }
}
impl Wr for Wide {
    fn wr(&self, w: &mut Vec<u8>) {
        match super::format() {
            super::Format::Save => self.0.wr(w),
            super::Format::Scenario => (self.0 as u16).wr(w),
        }
    }
}
impl<T: Wr, const N: usize> Wr for Fixed<T, N> {
    fn wr(&self, w: &mut Vec<u8>) {
        for v in &self.0 {
            v.wr(w);
        }
    }
}
impl Wr for BitGrid {
    fn wr(&self, w: &mut Vec<u8>) {
        self.w.wr(w);
        self.h.wr(w);
        (self.data.len() as u32).wr(w);
        w.extend_from_slice(&self.data);
    }
}
impl Wr for Blob {
    fn wr(&self, w: &mut Vec<u8>) {
        (self.0.len() as u32).wr(w);
        w.extend_from_slice(&self.0);
    }
}

// --- vehicle.rs ---

impl Wr for Waypoint {
    fn wr(&self, w: &mut Vec<u8>) {
        self.head.wr(w);
        if let Some(b) = &self.f_08 {
            b.wr(w);
        }
    }
}
impl Wr for DrivePlan {
    fn wr(&self, w: &mut Vec<u8>) {
        self.kind.wr(w);
        if let Some((pos, b)) = &self.data {
            pos.wr(w);
            b.wr(w);
        }
    }
}
impl Wr for Vehicle {
    fn wr(&self, w: &mut Vec<u8>) {
        self.base.wr(w);
        self.f_48.wr(w);
        self.b_0.wr(w);
        self.f_58.wr(w);
        self.f_5a.wr(w);
        self.f_5c.wr(w);
        self.f_5e.wr(w);
        self.b_1.wr(w);
        self.f_64.wr(w);
        self.tiles.wr(w);
        self.f_128.wr(w);
        (self.list_a.len() as u8).wr(w);
        w.extend_from_slice(&self.list_a);
        w.extend_from_slice(&self.list_b);
        self.f_24.wr(w);
        self.pos.wr(w);
        match &self.drive_plan {
            None => 0u8.wr(w),
            Some(p) => {
                1u8.wr(w);
                p.wr(w);
            }
        }
        self.bits_140.wr(w);
        self.f_144.wr(w);
        self.waypoints.wr(w);
        self.bits_158.wr(w);
    }
}
impl Wr for RoadVehicle {
    fn wr(&self, w: &mut Vec<u8>) {
        match self {
            RoadVehicle::Truck(t) => {
                0x0Cu8.wr(w);
                t.wr(w);
            }
            RoadVehicle::Car(c) => {
                0x0Du8.wr(w);
                c.wr(w);
            }
        }
    }
}

// --- person.rs ---

/// 13 bytes in saved games, 12 in scenarios, as the reader (run 65 d): byte 10 (`+0x28` bit 7) is the one the
/// scenario layout lacks (`sim::new_game::to_saved_layout` inserts 0 there, the editor's `to_scenario_layout`
/// removes it). The sim makes new actors in the saved form, so a scenario-layout World that was played holds both
/// lengths; writing the bytes as held gave files the reader could not take ("save chunk 6: need 151003611 bytes").
impl Wr for ActorBits {
    fn wr(&self, w: &mut Vec<u8>) {
        let b = &self.0;
        match (super::format(), b.len()) {
            (super::Format::Save, 12) => {
                w.extend_from_slice(&b[..10]);
                w.push(0);
                w.extend_from_slice(&b[10..]);
            }
            (super::Format::Scenario, 13) => {
                w.extend_from_slice(&b[..10]);
                w.extend_from_slice(&b[11..]);
            }
            _ => w.extend_from_slice(b),
        }
    }
}
impl Wr for Step {
    fn wr(&self, w: &mut Vec<u8>) {
        self.kind.wr(w);
        match &self.args {
            StepArgs::None => {}
            StepArgs::A { f_08, f_0a } => {
                f_08.wr(w);
                f_0a.wr(w);
            }
            StepArgs::B { f_08, f_09, f_10, f_11, pos } => {
                w.extend_from_slice(&[*f_08, *f_09, *f_10, *f_11]);
                pos.wr(w);
            }
            StepArgs::C { f_0c, f_0d, pos } => {
                w.extend_from_slice(&[*f_0c, *f_0d]);
                pos.wr(w);
            }
            StepArgs::D { f_08, f_09, f_0a } => w.extend_from_slice(&[*f_08, *f_09, *f_0a]),
            StepArgs::E { f_0c, f_0d, f_0e } => w.extend_from_slice(&[*f_0c, *f_0d, *f_0e]),
            StepArgs::F { bits_18, f_1c, pos, steps: s } => {
                w.extend_from_slice(&[*bits_18, *f_1c]);
                pos.wr(w);
                steps(s, w);
            }
            StepArgs::G { f_08, f_09 } => w.extend_from_slice(&[*f_08, *f_09]),
            StepArgs::H { pos, f_0e, f_0f, f_10 } => {
                pos.wr(w);
                w.extend_from_slice(&[*f_0e, *f_0f, *f_10]);
            }
            StepArgs::I { f_0c, f_0d } => w.extend_from_slice(&[*f_0c, *f_0d]),
            StepArgs::J { f_0c, f_0d, f_0e, f_16, pos } => {
                w.extend_from_slice(&[*f_0c, *f_0d, *f_0e, *f_16]);
                pos.wr(w);
            }
            StepArgs::K { f_0c, f_0d, f_0e, f_0f } => w.extend_from_slice(&[*f_0c, *f_0d, *f_0e, *f_0f]),
            StepArgs::M { f_0c, f_0d, bits_a, f_0e, bits_b, bits_c, f_0f, bits_d } => {
                w.extend_from_slice(&[*f_0c, *f_0d, *bits_a, *f_0e, *bits_b, *bits_c, *f_0f, *bits_d])
            }
        }
        self.f_4.wr(w);
    }
}
/// `i16 count; count × Step`.
fn steps(s: &[Step], w: &mut Vec<u8>) {
    (s.len() as i16).wr(w);
    for v in s {
        v.wr(w);
    }
}
impl Wr for Route {
    fn wr(&self, w: &mut Vec<u8>) {
        self.head.wr(w);
        steps(&self.steps, w);
    }
}
impl Wr for Type1FSlot {
    fn wr(&self, w: &mut Vec<u8>) {
        for h in &self.hours {
            h.wr(w);
        }
        self.f_08.wr(w);
        self.f_0c.wr(w);
        self.pos.wr(w);
    }
}
/// The `+0x240` slot count as the original's writer stores it: `-1` for a loaded "no array" with no slots, else the
/// element count (0 for a fresh object, the constructor `0x48C950`'s value).
fn slot_count_bytes(slots_none: bool, len: usize) -> u32 {
    if slots_none && len == 0 {
        u32::MAX
    } else {
        len as u32
    }
}

impl Wr for Type1F {
    fn wr(&self, w: &mut Vec<u8>) {
        self.base.wr(w);
        slot_count_bytes(self.slots_none, self.slots.len()).wr(w);
        self.f_244.wr(w);
        for s in &self.slots {
            s.wr(w);
        }
        for v in [self.f_178, self.f_179] {
            v.wr(w);
        }
        for v in [
            self.f_174, self.f_184, self.f_188, self.f_18c, self.f_190, self.f_194, self.f_198, self.f_19c, self.f_27c,
        ] {
            v.wr(w);
        }
        self.grid.wr(w);
        self.blob.wr(w);
        self.plans_a.wr(w);
        self.plans_b.wr(w);
        self.hoods_a.wr(w);
        self.hoods_b.wr(w);
        self.type1c.wr(w);
        self.vehicles.wr(w);
        self.f_17c.wr(w);
        self.f_180.wr(w);
        self.g_79be28.wr(w);
    }
}
impl Wr for AnyHood {
    fn wr(&self, w: &mut Vec<u8>) {
        match self {
            AnyHood::T1A(h) => {
                0x1Au8.wr(w);
                h.wr(w);
            }
            AnyHood::T1B(h) => {
                0x1Bu8.wr(w);
                h.wr(w);
            }
            AnyHood::T1C(h) => {
                0x1Cu8.wr(w);
                h.wr(w);
            }
            AnyHood::T1D(h) => {
                0x1Du8.wr(w);
                h.wr(w);
            }
            AnyHood::T1F(h) => {
                0x1Fu8.wr(w);
                h.wr(w);
            }
        }
    }
}
impl Wr for AnyHoods {
    fn wr(&self, w: &mut Vec<u8>) {
        self.0.wr(w);
    }
}
impl Wr for Type1A {
    fn wr(&self, w: &mut Vec<u8>) {
        self.base.wr(w);
        self.tax_cut_history.wr(w);
        self.tax_cut_index.wr(w);
        self.f_10c.wr(w);
        self.keeps_cut.wr(w);
        self.routes.wr(w);
        self.vehicle.wr(w);
    }
}
impl Wr for Type21 {
    fn wr(&self, w: &mut Vec<u8>) {
        self.garage.wr(w);
        self.base.wr(w);
        self.pos.wr(w);
        self.f_ed8.wr(w);
        self.events.wr(w);
        for l in &self.type12 {
            l.wr(w);
        }
        self.type11.wr(w);
        self.vehicles.wr(w);
        for l in &self.items {
            l.wr(w);
        }
    }
}
impl Wr for super::person::TreePriority {
    fn wr(&self, w: &mut Vec<u8>) {
        w.push(self.0 as u8);
    }
}
impl Wr for TreeNode {
    fn wr(&self, w: &mut Vec<u8>) {
        self.head.wr(w);
        (self.children.len() as u8).wr(w);
        for c in &self.children {
            c.wr(w);
        }
    }
}

// --- chunks.rs ---

impl Wr for Resident {
    fn wr(&self, w: &mut Vec<u8>) {
        match self {
            Resident::Civilian(p) => {
                0x10u8.wr(w);
                p.wr(w);
            }
            Resident::T18(p) => {
                0x18u8.wr(w);
                p.wr(w);
            }
        }
    }
}
impl Wr for Marker {
    fn wr(&self, w: &mut Vec<u8>) {
        self.base.wr(w);
        self.f_1c.wr(w);
        self.f_20.wr(w);
        self.next.wr(w);
    }
}
impl Wr for MixedHood {
    fn wr(&self, w: &mut Vec<u8>) {
        self.0.wr(w);
    }
}
impl Wr for Str8 {
    fn wr(&self, w: &mut Vec<u8>) {
        (self.0.len() as u8).wr(w);
        w.extend_from_slice(&self.0);
    }
}
impl Wr for Delivery {
    fn wr(&self, w: &mut Vec<u8>) {
        self.vehicle.wr(w);
        w.extend_from_slice(&[super::chunks::delivery_bits_to_file(self.bits_4), self.f_8]);
        for v in [self.f_9, self.f_a, self.f_b, self.f_c] {
            super::Coord(v).wr(w);
        }
    }
}
impl Wr for Object {
    fn wr(&self, w: &mut Vec<u8>) {
        use Object::*;
        fn t<T: Wr + ?Sized>(w: &mut Vec<u8>, ty: u8, v: &T) {
            ty.wr(w);
            v.wr(w);
        }
        match self {
            // Types 1–3 share one class; the type byte is the entity's own class id.
            Plain(e) => t(w, e.kind, e),
            T07(o) => t(w, 0x07, o),
            Tram(o) => t(w, 0x08, o),
            Train(o) => t(w, 0x09, o),
            Vehicle0B(o) => t(w, 0x0B, o),
            Truck(o) => t(w, 0x0C, o),
            Car(o) => t(w, 0x0D, o),
            Actor(o) => t(w, 0x0F, o),
            Civilian(o) => t(w, 0x10, o),
            T11(o) => t(w, 0x11, o),
            T12(o) => t(w, 0x12, o),
            T13(o) => t(w, 0x13, o),
            T14(o) => t(w, 0x14, o),
            T15(o) => t(w, 0x15, o),
            T16(o) => t(w, 0x16, o),
            T18(o) => t(w, 0x18, o),
            T19(o) => t(w, 0x19, o),
            T1A(o) => t(w, 0x1A, o),
            T1B(o) => t(w, 0x1B, o),
            T1C(o) => t(w, 0x1C, o),
            Hood(o) => t(w, 0x1D, o),
            Gang(o) => t(w, 0x1E, o),
            T1F(o) => t(w, 0x1F, o),
            T20(o) => t(w, 0x20, o),
            T21(o) => t(w, 0x21, o),
            T22(o) => t(w, 0x22, o),
            T23(o) => t(w, 0x23, o),
            T24(o) => t(w, 0x24, o),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The written +0x240 count on hand-made values (no game bytes): a fresh object writes the constructor's 0,
    /// a loaded "no array" writes -1 back, and a real array writes its length.
    #[test]
    fn slot_count_written() {
        assert_eq!(slot_count_bytes(false, 0), 0);
        assert_eq!(slot_count_bytes(true, 0), u32::MAX);
        assert_eq!(slot_count_bytes(false, 3), 3);
        assert_eq!(slot_count_bytes(true, 2), 2, "a marker with slots in it writes the count");
    }
}