// SPDX-License-Identifier: GPL-3.0-or-later
//! Civilian periodic walk avoidance (0x5D8160).

use super::people::Person;
use crate::behaviour::Pos;
use crate::world::{ObjData, ObjId, World};
use formats::save::objects::person::StepArgs;

/// The walker follows a tail's sub-list, but the *other* pedestrian is tested
/// using the outer head only. Read live steps before the saved representation.
fn other_walk(w: &World, id: ObjId) -> Option<(i8, i8, u8)> {
    let route = w.obj(id).data.civilian()?.base.route.as_ref()?;
    if let Some(goals) = w.objects.live().get(id.index(), w.objects.version(id.index())) {
        let g = goals.front()?;
        return (g.kind() == 2).then_some((g.b[8] as i8, g.b[9] as i8, g.b[0x10]));
    }
    match &route.steps.first()?.args {
        StepArgs::B { f_08, f_09, f_10, .. } => Some((*f_08 as i8, *f_09 as i8, *f_10)),
        _ => None,
    }
}

fn position(e: &formats::save::objects::Entity) -> Pos {
    Pos { x: e.pos.x, y: e.pos.y, sx: e.pos.f_4 as i8, sy: e.pos.f_5 as i8 }
}

/// 0x5DA660 / 0x5DAA40 (y) and 0x5DAE20 / 0x5DB220 (x) differ by
/// axis, sign and response routine. Bounds include both ends along the walk.
struct Scan {
    horizontal: bool,
    sign: i32,
    here: Pos,
    end: Pos,
    speed: u8,
    normal: u32,
}

impl Scan {
    /// Tile coordinate, sub-tile coordinate and transverse sub-tile coordinate.
    fn coords(&self, p: Pos) -> (i16, i32, i32) {
        if self.horizontal { (p.x, p.sx.into(), p.sy.into()) } else { (p.y, p.sy.into(), p.sx.into()) }
    }

    /// Exclude obstacles beyond the destination, or a destination on this tile
    /// less than 32 units away. Return the signed transverse separation.
    fn in_range(&self, at: Pos, low: i32, high: i32) -> Option<i32> {
        let (tile, along, cross) = self.coords(at);
        if !(low..=high).contains(&along) { return None; }
        let (own_tile, start, centre) = self.coords(self.here);
        let (end_tile, end, _) = self.coords(self.end);
        if (tile == end_tile && (end - along) * self.sign < 0)
            || (own_tile == end_tile && (end - start) * self.sign < 32)
        {
            return None;
        }
        Some(cross - centre)
    }

    fn entity(&self, w: &World, id: ObjId, low: i32, high: i32) -> Option<(Pos, u32)> {
        let data = &w.obj(id).data;
        let e = data.entity()?;
        let at = position(e);
        let cross = self.in_range(at, low, high)?;
        if (8..15).contains(&e.kind) && data.vehicle().is_some_and(|v| v.f_48[7] == 0) {
            return (cross.abs() < 30).then_some((at, if self.horizontal { 0x5D87A0 } else { 0x5D83B0 }));
        }
        if cross.abs() >= 6 { return None; }
        if e.kind < 15 { return Some((at, self.normal)); }
        let Some((dx, dy, speed)) = other_walk(w, id) else {
            return Some((at, self.normal));
        };
        let (along, across) = if self.horizontal { (dx, dy) } else { (dy, dx) };
        let addr = match (i32::from(along) * self.sign, across) {
            (-1, 0) => self.normal,
            (0, -1) if cross > 0 => if self.horizontal { 0x5D9490 } else { 0x5DA1F0 },
            (0, 1) if cross < 0 => if self.horizontal { 0x5D9020 } else { 0x5D9D80 },
            (1, 0) if speed <= self.speed => {
                let dist = if self.horizontal { super::goals::sub_dx } else { super::goals::sub_dy };
                if dist(self.here, at).abs() >= 10 { return None; }
                self.normal
            }
            _ => return None,
        };
        Some((at, addr))
    }

    fn tile(&self, w: &World, me: ObjId, x: i16, y: i16, low: i32, high: i32) -> Option<(Pos, u32)> {
        if !w.tile_exists(x, y) { return None; }
        let lists = &w.tile_people;
        // Tile +0x20 is head first. The world stores scenery and short-lived
        // entities separately. Merge only successful hits using their join stamps.
        let first = lists.at(x, y).iter().filter(|&&id| id != me).find_map(|&id| {
            self.entity(w, id, low, high).map(|hit| (lists.stamp_of(id).unwrap_or(0), hit))
        });
        let mut best = first;
        let mut obstacle = |at: Pos, stamp: u64| {
            if best.is_none_or(|(old, _)| stamp > old)
                && self.in_range(at, low, high).is_some_and(|c| c.abs() < 6)
            {
                best = Some((stamp, (at, self.normal)));
            }
        };
        if let Some(t) = crate::gang_ai_recruit::saved_tile(w, x.into(), y.into()) {
            let subs = &t.base.subs;
            for (j, s) in subs.iter().enumerate() {
                let at = Pos { x: t.base.b_4 as i16, y: t.base.b_5 as i16, sx: s.pos.c as i8, sy: s.pos.d as i8 };
                obstacle(at, lists.sub_stamp(x, y, j, subs.len()).unwrap_or(0));
            }
        }
        for (i, puff) in w.game.chunk19.t07.iter().enumerate() {
            let at = position(&puff.base);
            if (at.x, at.y) == (x, y) {
                obstacle(at, lists.puff_stamp(i).unwrap_or(u64::MAX));
            }
        }
        let effects = &w.map_markers.effects;
        if let Some(stamps) = lists.effect_stamps(effects.len()) {
            for (e, &stamp) in effects.iter().zip(stamps) {
                if (e.x, e.y) == (x, y) {
                    obstacle(Pos { x, y, sx: e.sx as i8, sy: e.sy as i8 }, stamp);
                }
            }
        }
        if !lists.birds_at((x, y)).is_empty() {
            for ((id, k), (tile, stamp)) in lists.bird_entries() {
                if tile != (x, y) { continue; }
                if let ObjData::Junction(j) = &w.obj(id).data {
                    if let Some(marker) = super::run::birds::markers(j).get(k as usize) {
                        obstacle(position(&marker.base), stamp);
                    }
                }
            }
        }
        if let Some((_, hit)) = best { return Some(hit); }
        // Only when no entity matched, scan bodies (+0x24) without consulting orders.
        lists.bodies_at(x, y).iter().filter(|&&id| id != me).find_map(|&id| {
            let e = w.obj(id).data.entity()?;
            let at = position(e);
            (e.kind >= 15 && self.in_range(at, low, high)?.abs() < 6).then_some((at, self.normal))
        })
    }
}

/// 0x5D8160 after the caller's +0x16E4 gate. A hit selects a response
/// and causes slot +0x80 to run even if the response leaves the walk alone.
pub(crate) fn scan(w: &World, p: &Person) -> Option<(Pos, u32)> {
    p.order.as_ref()?;
    let g = p.goals.front()?;
    let g = if g.kind() == 6 { g.sub.front()? } else { g };
    if g.kind() != 2 || g.b[4] & 1 != 0 { return None; }
    let (horizontal, dir) = match (g.b[8], g.b[9]) {
        (0, dy) => (false, dy),
        (dx, 0) => (true, dx),
        _ => return None,
    };
    let here = p.body.pos;
    let s = Scan {
        horizontal, sign: if dir == 0xFF { -1 } else { 1 }, here,
        end: g.pos(0xA), speed: g.b[0x10], normal: if horizontal { 0x5D8BA0 } else { 0x5D9910 },
    };
    let (_, start, _) = s.coords(here);
    // North and west pass reversed bounds (low = start + 96, high = start + 64)
    // to their neighbour scan. No coordinate can pass that test.
    if s.sign > 0 && start > 64 {
        let (x, y) = if horizontal { (here.x.checked_add(1)?, here.y) } else { (here.x, here.y.checked_add(1)?) };
        if let Some(hit) = s.tile(w, p.id, x, y, start - 96, start - 64) {
            return Some(hit);
        }
    }
    let end = start + 32 * s.sign;
    s.tile(w, p.id, here.x, here.y, start.min(end), start.max(end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tick::{goals::Goal, people::new_order};

    fn walk(dx: i8, dy: i8, speed: u8) -> Goal {
        let mut g = Goal::new(2);
        g.b[8] = dx as u8;
        g.b[9] = dy as u8;
        g.b[0x10] = speed;
        g
    }

    /// Original 0x5D8160 with response and start-goal calls traced on all four axes.
    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn walk_avoidance_scan_matches_tile_order_and_bounds() {
        let dir = formats::GameDir::locate(&[]).unwrap();
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let mut w = World::from_save(save, formats::tables::Tables::load(&dir).unwrap());
        let mut people = w.lists.residents.iter().filter_map(|&id| Person::load(&w, id));
        let mut p = people.next().unwrap();
        let mut other = people.next().unwrap();
        let mut body = people.next().unwrap();
        let car = w.lists.cars[0];
        p.order = Some(new_order(&mut 1));
        other.order = Some(new_order(&mut 2));
        for (horizontal, normal, parked, minus, plus) in [
            (false, 0x5D9910, 0x5D83B0, 0x5D9D80, 0x5DA1F0),
            (true, 0x5D8BA0, 0x5D87A0, 0x5D9020, 0x5D9490),
        ] {
            for sign in [-1i8, 1] {
                let pos = |tile: i16, along, cross| {
                    if horizontal { Pos { x: tile, y: 10, sx: along, sy: cross } }
                    else { Pos { x: 10, y: tile, sx: cross, sy: along } }
                };
                let goal = |d, q, speed| if horizontal { walk(d, q, speed) } else { walk(q, d, speed) };
                w.tile_people = Default::default();
                w.tile_base_mut(10, 10).unwrap().subs.clear();
                let next_tile = 10 + i16::from(sign);
                p.body.pos = pos(10, 48, 48);
                p.goals = [goal(sign, 0, 2)].into();
                other.body.pos = pos(10, 48 + 14 * sign, 48);
                other.goals.clear();
                other.store(&mut w);
                w.tile_people.join(other.id, 10, 10);
                w.tile_people.join(p.id, 10, 10);
                assert_eq!(scan(&w, &p), Some((other.body.pos, normal)));
                p.goals[0].b[4] = 1;
                assert_eq!(scan(&w, &p), None);
                p.goals[0].b[4] = 0;
                for distance in [31, 32] {
                    p.goals[0].set_pos(10, pos(10, 48 + distance * sign, 48));
                    assert_eq!(scan(&w, &p).is_some(), distance == 32);
                }
                let mut tail = Goal::new(6);
                tail.sub = [goal(sign, 0, 2)].into();
                p.goals = [tail].into();
                assert_eq!(scan(&w, &p), Some((other.body.pos, normal)));
                for (distance, cross, d, q, speed, want) in [
                    (14, 0, -sign, 0, 2, Some(normal)), (14, 0, sign, 0, 2, None),
                    (32, 5, -sign, 0, 2, Some(normal)), (33, 5, -sign, 0, 2, None),
                    (14, 5, 0, -1, 2, Some(plus)), (14, -5, 0, 1, 2, Some(minus)),
                    (14, 5, 0, 1, 2, None), (14, 6, -sign, 0, 2, None),
                    (9, 0, sign, 0, 2, Some(normal)), (10, 0, sign, 0, 2, None),
                    (5, 0, sign, 0, 3, None),
                ] {
                    other.body.pos = pos(10, 48 + distance * sign, 48 + cross);
                    other.goals = [goal(d, q, speed)].into();
                    other.store(&mut w);
                    assert_eq!(scan(&w, &p), want.map(|a| (other.body.pos, a)));
                }
                body.body.pos = pos(10, 48 + sign * 6, 48);
                body.store(&mut w);
                w.tile_people.leave(body.id);
                w.tile_people.add_body(body.id, 10, 10);
                assert_eq!(scan(&w, &p), Some((body.body.pos, normal)));
                // Loaded scenery is at the tail of +0x20, still ahead of the body list.
                let sub = pos(10, 48 + 14 * sign, 48);
                w.tile_base_mut(10, 10).unwrap().subs.push(formats::save::city::TileSub {
                    kind: 2, b_e: 0, b_10: 0, b_f: 0, w_c: 0, b_11: 0,
                    pos: formats::save::report::Rec6 { a: 10, b: 10, c: sub.sx as u8, d: sub.sy as u8 },
                });
                assert_eq!(scan(&w, &p), Some((sub, normal)));
                other.goals = [Goal::new(6)].into();
                other.store(&mut w);
                assert_eq!(scan(&w, &p), Some((other.body.pos, normal)));
                w.tile_base_mut(10, 10).unwrap().subs.clear();
                w.tile_people.join(car, 10, 10);
                for (state, cross, addr) in [(0, 29, parked), (0, 30, normal), (1, 5, normal), (1, 6, normal)] {
                    let at = pos(10, 48 + 14 * sign, 48 + cross);
                    let v = crate::tick::vehicle_run::vehicle_mut(&mut w.obj_mut(car).data).unwrap();
                    v.f_48[7] = state;
                    v.base.pos = formats::save::objects::Pos { x: 10, y: 10, f_4: at.sx as u8, f_5: at.sy as u8 };
                    let first = if cross == 30 || cross == 6 { other.body.pos } else { at };
                    assert_eq!(scan(&w, &p), Some((first, addr)));
                }
                w.tile_people.leave(car);
                let start = if sign == 1 { 90 } else { 6 };
                p.body.pos = pos(10, start, 48);
                body.body.pos = pos(10, start + 3 * sign, 48);
                body.store(&mut w);
                other.body.pos = pos(next_tile, start - 76 * sign, 48);
                other.store(&mut w);
                let first = if sign == 1 { other.body.pos } else { body.body.pos };
                assert_eq!(scan(&w, &p), Some((first, normal)));
            }
        }
    }
}
