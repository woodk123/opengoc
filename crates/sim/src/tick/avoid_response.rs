// SPDX-License-Identifier: GPL-3.0-or-later
//! Pedestrian detours during street drawing (0x5D8160).
use super::goals::{drive_list, sub_dx, sub_dy, Goal, GoalQueue};
use super::people::Person;
use crate::behaviour::Pos;
use crate::rng::GameRng;
use crate::world::World;

/// Apply the selected response. The caller handles slot +0x80 even when
/// a vehicle detour declined to edit the walk.
pub(crate) fn respond(w: &mut World, p: &mut Person, other: Pos, addr: u32) -> bool {
    use formats::save::city::TileBody;
    let here = p.body.pos;
    // 0x606450 checks the candidate quarter on the same street tile. The
    // edge cases in 0x5DB620 return before trying to step off the tile.
    let street = crate::gang_ai_recruit::saved_tile(w, here.x.into(), here.y.into()).and_then(|t| match t.body {
        TileBody::Kind0 { b_29, .. } | TileBody::Kind0B { b_29, .. } => Some(b_29),
        _ => None,
    });
    let table = &w.game.chunk11.g_1220;
    edit(&mut p.goals, here, other, p.body.flags, addr, &mut w.rng, |candidate| {
        street.is_some_and(|k| {
            let q = i32::from(k) * 4 + i32::from(candidate.sx / 48) * 2 + i32::from(candidate.sy / 48);
            table.get(q as usize).is_some_and(|&b| b != 0)
        })
    })
}

/// 0x5DB620. A draw is taken only for an unforced turn with the other
/// pedestrian on or below our transverse coordinate, away from either edge.
fn choose_side(here: Pos, other: Pos, step: i8, forced: i8, rng: &mut GameRng, pavement: impl FnOnce(Pos) -> bool) -> i8 {
    if here.sx <= step {
        return 1;
    }
    if here.sx >= 96 - step {
        return -1;
    }
    let side = if forced != 0 {
        forced
    } else if here.sx < other.sx || rng.next() & 1 == 0 {
        -1
    } else {
        1
    };
    let candidate = Pos { sx: here.sx.wrapping_add(step * side), ..here };
    if pavement(candidate) { side } else { -side }
}

fn offset(mut p: Pos, dx: i8, dy: i8) -> Pos {
    p.sx = p.sx.wrapping_add(dx);
    p.sy = p.sy.wrapping_add(dy);
    crate::spot::normalise(&mut p);
    p
}

fn edit(goals: &mut GoalQueue, here: Pos, other: Pos, flags: u32, addr: u32, rng: &mut GameRng, pavement: impl FnOnce(Pos) -> bool) -> bool {
    let (horizontal, forced) = match addr {
        0x5D9910 | 0x5D83B0 => (false, 0),
        0x5D9D80 => (false, -1),
        0x5DA1F0 => (false, 1),
        0x5D8BA0 | 0x5D87A0 => (true, 0),
        0x5D9020 => (true, -1),
        0x5D9490 => (true, 1),
        _ => return false,
    };
    // Work with y along the walk and x across it, transposing back when
    // accessing the actual map and goal records.
    let orient = |p: Pos| if horizontal { Pos { x: p.y, y: p.x, sx: p.sy, sy: p.sx } } else { p };
    let (across, along) = if horizontal { (9, 8) } else { (8, 9) };
    let q = drive_list(goals);
    let Some(head) = q.front().filter(|g| g.kind() == 2) else { return false };
    let (here, other, dest) = (orient(here), orient(other), orient(head.pos(10)));
    let forward = head.i8(along);
    let run = head.b[16];
    let vehicle = matches!(addr, 0x5D83B0 | 0x5D87A0);
    let walk = |dx: i8, dy: i8, pos: Pos| {
        let mut g = Goal::new(2);
        g.b[4] = if vehicle { 0x80 } else { 0 };
        g.b[across] = dx as u8;
        g.b[along] = dy as u8;
        g.set_pos(10, orient(pos));
        g.b[16] = run;
        g
    };
    if vehicle {
        let remaining = sub_dy(dest, other).abs();
        if head.b[4] & 0x80 != 0 || sub_dy(here, other).abs() > remaining {
            return false;
        }
        // The clearance is measured from the destination line.
        let dx = sub_dx(dest, other);
        let side: i8 = if dx < 0 { 1 } else { -1 };
        let shift = side.wrapping_mul((30 - dx.abs()) as i8);
        let past = Pos { y: other.y, sy: other.sy, ..here };
        let ahead = forward.wrapping_mul(30);
        if remaining <= 30 {
            q[0].b[along] = forward.wrapping_neg() as u8;
        }
        q.push_front(walk(-side, 0, offset(past, 0, ahead)));
        q.push_front(walk(0, forward, offset(past, shift, ahead)));
        q.push_front(walk(side, 0, offset(here, shift, 0)));
        return true;
    }

    // Signed five-bit distance at +0x64 bits 2..6.
    let step = ((flags << 25) as i32 >> 27) as i8;
    let side = choose_side(here, other, step, forced, rng, |p| pavement(orient(p)));
    let advance = forward.wrapping_mul(step);
    let first = offset(here, side * step, advance);
    if q.get(1).is_some_and(|g| g.kind() == 2 && g.i8(across) == side && g.i8(along) == forward) {
        let end = orient(q[1].pos(10));
        q.pop_front();
        q.pop_front();
        q.push_front(walk(0, forward, end));
    } else if sub_dy(here, dest).abs() < 2 * i32::from(step) {
        // Only 0x5D8BA0 copies the run byte here and negates the old
        // direction. Its five siblings leave the byte zero and write -1.
        let mut back = walk(-side, forward, offset(first, -side * step, advance));
        if addr == 0x5D8BA0 {
            q[0].b[along] = forward.wrapping_neg() as u8;
        } else {
            back.b[16] = 0;
            q[0].b[along] = 0xFF;
        }
        q.push_front(back);
    } else {
        let middle = offset(Pos { sx: first.sx, ..dest }, 0, advance.wrapping_neg());
        q.pop_front();
        q.push_front(walk(-side, forward, offset(middle, -side * step, advance)));
        q.push_front(walk(0, forward, middle));
    }
    q.push_front(walk(side, forward, first));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(sx: i8, sy: i8) -> Pos {
        Pos { x: 10, y: 11, sx, sy }
    }

    fn leg(dx: i8, dy: i8, dest: Pos, run: u8, flags: u8) -> Goal {
        let mut g = Goal::new(2);
        g.b[4] = flags;
        g.b[8] = dx as u8;
        g.b[9] = dy as u8;
        g.set_pos(10, dest);
        g.b[16] = run;
        g
    }

    // Original PE on a fabricated street with all four pavement quarters. The
    // automatic side choice draws once, while the forced variants draw nothing.
    #[test]
    fn crossing_walks() {
        for (addr, side, seed) in [(0x5D9910, 1, 2745024), (0x5D9D80, -1, 1), (0x5DA1F0, 1, 1)] {
            let mut q = GoalQueue::from([leg(0, 1, pos(45, 92), 3, 0)]);
            let mut rng = GameRng::new(1);
            assert!(edit(&mut q, pos(45, 40), pos(41, 60), 48, addr, &mut rng, |_| true));
            assert_eq!(rng.seed, seed);
            let x = 45 + side * 12;
            assert_eq!(q, [
                leg(side, 1, pos(x, 52), 3, 0),
                leg(0, 1, pos(x, 80), 3, 0),
                leg(-side, 1, pos(45, 92), 3, 0),
            ]);
        }
    }

    #[test]
    fn short_walk_backtracks_differently_in_the_unforced_horizontal_case() {
        for (addr, side, run, back) in [(0x5D8BA0, 1, 3, 1), (0x5D9020, -1, 0, -1), (0x5D9490, 1, 0, -1)] {
            let mut q = GoalQueue::from([leg(-1, 0, pos(34, 45), 3, 0)]);
            assert!(edit(&mut q, pos(40, 45), pos(60, 41), 48, addr, &mut GameRng::new(1), |_| true));
            assert_eq!(q, [
                leg(-1, side, pos(28, 45 + side * 12), 3, 0),
                leg(-1, -side, pos(16, 45), run, 0),
                leg(back, 0, pos(34, 45), 3, 0),
            ]);
        }
    }

    #[test]
    fn matching_diagonal_replaces_two_legs_under_a_tail() {
        let mut tail = Goal::new(6);
        let end = Pos { x: 13, y: 14, sx: 15, sy: 16 };
        tail.sub.extend([leg(0, 1, pos(45, 92), 3, 0), leg(-1, 1, end, 7, 4)]);
        let mut q = GoalQueue::from([tail]);
        assert!(edit(&mut q, pos(45, 40), pos(41, 60), 48, 0x5D9D80, &mut GameRng::new(1), |_| true));
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].sub, [leg(-1, 1, pos(33, 52), 3, 0), leg(0, 1, end, 3, 0)]);
    }

    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn pavement_uses_the_candidate_quarter_and_edges_skip_the_draw() {
        use formats::save::city::TileBody;
        let dir = formats::GameDir::locate(&[]).unwrap();
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let mut w = World::from_save(save, formats::tables::Tables::load(&dir).unwrap());
        let mut p = w.lists.residents.iter().find_map(|&id| Person::load(&w, id)).unwrap();
        let block = 2 * w.game.city.blocks_w as usize + 2;
        let tile = &mut w.game.city.blocks[block].tiles[5]; // (10, 11)
        tile.kind = 0;
        tile.body = TileBody::Kind0 { b_29: 1, b_28: 0, bits_2c: [0; 3] };
        p.body.flags = 48;
        for (quarter, expected) in [(0, -1), (1, 1)] {
            w.game.chunk11.g_1220[4..8].copy_from_slice(&[0, 0, quarter, 0]);
            w.rng = GameRng::new(1);
            p.body.pos = pos(45, 40);
            p.goals = [leg(0, 1, pos(45, 92), 3, 0)].into();
            assert!(respond(&mut w, &mut p, pos(41, 60), 0x5D9910));
            assert_eq!(p.goals[0].i8(8), expected);
            assert_eq!(w.rng.seed, 2745024);
        }
        w.rng = GameRng::new(1);
        p.body.pos = pos(12, 90);
        p.goals = [leg(0, 1, pos(45, 92), 3, 0)].into();
        assert!(respond(&mut w, &mut p, pos(11, 95), 0x5D9910));
        assert_eq!(p.goals[0], leg(1, 1, Pos { x: 10, y: 12, sx: 24, sy: 6 }, 3, 0));
        assert_eq!(w.rng.seed, 1);
    }

    #[test]
    fn vehicle_legs_are_guarded_and_can_reverse_the_old_walk() {
        let mut rng = GameRng::new(1);
        let mut q = GoalQueue::from([leg(0, 1, pos(45, 92), 3, 0)]);
        assert!(edit(&mut q, pos(45, 40), pos(41, 60), 48, 0x5D83B0, &mut rng, |_| false));
        assert_eq!(q, [
            leg(1, 0, pos(71, 40), 3, 128),
            leg(0, 1, pos(71, 90), 3, 128),
            leg(-1, 0, pos(45, 90), 3, 128),
            leg(0, 1, pos(45, 92), 3, 0),
        ]);
        assert!(!edit(&mut q, pos(45, 40), pos(41, 60), 48, 0x5D87A0, &mut rng, |_| true));
        let mut q = GoalQueue::from([leg(-1, 0, pos(34, 45), 3, 0)]);
        assert!(edit(&mut q, pos(40, 45), pos(60, 41), 48, 0x5D87A0, &mut rng, |_| false));
        assert_eq!(q, [
            leg(0, 1, pos(40, 71), 3, 128),
            leg(-1, 0, pos(30, 71), 3, 128),
            leg(0, -1, pos(30, 45), 3, 128),
            leg(1, 0, pos(34, 45), 3, 0),
        ]);
        assert_eq!(rng.seed, 1);
    }
}
