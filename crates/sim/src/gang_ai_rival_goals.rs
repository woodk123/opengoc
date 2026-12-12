// SPDX-License-Identifier: GPL-3.0-or-later
//! Loaded rival goal handlers 27 (0x73A8A0) and 28 (0x73B3A0).
use crate::behaviour::Pos;
use crate::gang_ai_tree::{make_child, subtree_has, GoalNode, GoalTree};
use crate::gang_ai_turn::WorldHandlers;
use crate::gang_intel::{IntelMap, WorldIntel};
use crate::world::{ObjId, World};

/// A second qualifying building makes the outcome depend on the live
/// address of the goal node. 0x73A95B puts that pointer in EDI. The first
/// score subtracts EDI at 0x73AACE or 0x73AC36, then each subsequent score
/// uses the preceding one. Moving the node reverses the two orders in
/// tools/parity_rival_goals.py. Keep the scan's draws local until we know
/// we can finish, so the unsupported case leaves the turn untouched.
fn business(h: &mut WorldHandlers<'_>, node: &GoalNode) -> Result<bool, ()> {
    use crate::gang_ai_recruit::{saved_tile, street_tile_near, Streets};
    use formats::save::city::TileBody;

    let w: &World = h.w;
    let gang = crate::week::gang_data(w, h.gi);
    let me = gang.gang_index;
    let map = w.place_map_shared();
    if map.doors.is_empty() {
        return Err(());
    }
    let streets = Streets(&map);
    let links = w.tile_links.link_map();
    let intel = WorldIntel::new(w);
    let mut rng = w.rng;
    let mut found = None;
    for bx in 0..w.game.city.blocks_w as i32 {
        for by in 0..w.game.city.blocks_h as i32 {
            for dx in 1..4 {
                for dy in 1..4 {
                    let (x, y) = (5 * bx + dx, 5 * by + dy);
                    let tile = saved_tile(w, x, y).ok_or(())?;
                    // The original looks up streets using the tile's own
                    // position bytes before it tests the business type.
                    let (tx, ty) = (tile.base.b_4 as i16, tile.base.b_5 as i16);
                    if !street_tile_near(w, &links, &map, &streets, &mut rng, tx, ty, usize::from(me)) {
                        continue;
                    }
                    let t = intel.tile(x, y, me, me);
                    if !matches!(t.kind, 2 | 3) || !t.known {
                        continue;
                    }
                    let owner = intel.gang_ctrl(x, y).ok_or(())?;
                    if owner == me || owner == 15 || !matches!(gang.stance.0.get(usize::from(owner)), Some(3 | 4)) {
                        continue;
                    }
                    let (ax, ay) = crate::gang_intel::slot_anchor(w, x, y);
                    let b = match &saved_tile(w, ax, ay).ok_or(())?.body {
                        TileBody::Kind2 { building, .. } | TileBody::Kind3 { building, .. } => building,
                        _ => return Err(()),
                    };
                    if b.b_34 != 0 || b.bits_38_a & 7 != 0 {
                        continue;
                    }
                    if found.is_some() {
                        return Err(());
                    }
                    let counter = map.tile(x, y).ok_or(())?.b3c;
                    let men = crate::gang_ai_goals::tile_gang_bits(counter, me, h.fixes.ga10) + 1;
                    found = Some((Pos { x: tx, y: ty, ..crate::path::NONE }, men));
                }
            }
        }
    }
    h.w.rng = rng;
    let Some((pos, men)) = found else { return Ok(false) };
    let kind = [27, 25, 28][h.w.rng.below(3) as usize];
    let k = h.new_order(node, kind);
    h.orders[k].pos = pos;
    h.orders[k].men = men;
    Ok(true)
}

#[derive(Clone)]
struct Candidate {
    id: ObjId,
    score: i32,
    skill: i32,
    men: u8,
}

fn candidates(w: &World, gi: usize) -> Vec<Candidate> {
    let gang = crate::week::gang_data(w, gi);
    let me = gang.gang_index;
    // 0x73B4B9 reads stance[0] on every iteration, even for slots 2 and 3.
    if !matches!(gang.stance[0], 3 | 4) {
        return vec![];
    }
    let intel = WorldIntel::new(w);
    let mut out = vec![];
    for rival in 0..4 {
        if rival == usize::from(me) {
            continue;
        }
        let attitude = crate::gang_assets::attitude(w, w.gangs[gi].boss, rival);
        for id in crate::gang_intel::people_of(w, usize::from(me), rival) {
            let d = &w.obj(id).data;
            let Some(a) = d.actor() else { continue };
            let t = intel.tile(a.f_3e.into(), a.f_3f.into(), me, rival as u8);
            if !(1..=10).contains(&t.kind) || !t.known {
                continue;
            }
            let Some(hb) = d.hood_base() else { continue };
            let kind = a.base.kind;
            let bonus = match kind {
                0x1A | 0x1B => 12,
                0x1F => 24,
                _ => 0,
            };
            let skill = match kind {
                0x1C | 0x1D | 0x1F => crate::gang_ai_handlers2::hood_skill_average(hb.intelligence, &crate::gang_ai_turn::hood_view(w, id).skills),
                _ => i32::from(hb.intelligence >> 2),
            };
            // 0x462C00 masks the person's +0xA8 without shifting. GA10
            // controls the separate tile counter at 0x528FB0.
            let men = (hb.f_a8 & (3 << (2 * me))) + 1;
            let score = (bonus + skill - i32::from(attitude >> 3)) / i32::from(men);
            out.push(Candidate { id, score, skill, men });
        }
    }
    out
}

fn people(h: &mut WorldHandlers<'_>, node: &GoalNode) -> bool {
    let list = candidates(h.w, h.gi);
    if list.is_empty() {
        return false;
    }
    // 0x73B6AF sets the cursor before the inline partition. 0x73B86B
    // resumes at that same list node, skipping any now ahead of it.
    let sorted = crate::gang_ai_arm::arm_sort(list.into_iter().enumerate().collect(), &mut h.w.rng,
        &|(_, a), (_, b)| crate::gang_ai_arm::score_compare(b.score, a.score));
    let mut budget = crate::hoods::gang_size(h.w, h.w.gangs[h.gi].boss) / 4 + 1;
    for (_, c) in sorted.into_iter().skip_while(|(i, _)| *i != 0) {
        let kind = if c.skill >= 32 || h.w.rng.below(100) < 20 { 26 } else { 24 };
        let k = h.new_order(node, kind);
        h.orders[k].pos = crate::message_log::pos_of(h.w, c.id).unwrap();
        h.orders[k].men = c.men;
        h.h3.targets.push((k, c.id.0));
        budget -= i32::from(c.men);
        if budget <= 0 {
            break;
        }
    }
    true
}

pub(crate) fn run(h: &mut WorldHandlers<'_>, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
    let me = crate::week::gang_data(h.w, h.gi).gang_index;
    if me >= 4 || h.w.gang_count() != 4 {
        h.unported.push(node.kind);
        return 1;
    }
    let flag = if node.kind == 27 {
        let Ok(expanded) = business(h, node) else {
            h.unported.push(node.kind);
            return 1;
        };
        node.expanded = expanded;
        0x40
    } else {
        if node.data[0] == me {
            node.expanded = false;
            return 0;
        }
        node.expanded = people(h, node);
        0x80
    };
    if !subtree_has(node, 29) {
        let target = node.data[0] | flag;
        if make_child(tree, node, 29, &|n| n.data[0] = target, h) == 1 {
            node.expanded = true;
        }
    }
    if !node.children.is_empty() {
        if node.kind == 28 {
            node.expanded = true;
        }
        1
    } else if node.expanded {
        2
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use crate::gang_ai_turn::{goal_tree, store_goal_tree, tree_turn, TreeTurn};
    use crate::world::{Class, GameAssets, GameList, World};
    use crate::{actions, week};

    fn world() -> World {
        let dir = formats::GameDir::locate(&[]).expect("game installation");
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let loc = formats::locations::parse_locations(&dir.read("Graphics/Map Graphics/locations.dat").unwrap()).unwrap();
        let doors = loc.records.iter().map(|r| r.b.to_le_bytes().map(|b| b as i8)).collect();
        World::from_save(save, formats::tables::Tables::load(&dir).unwrap())
            .with_assets(GameAssets { doors, ..Default::default() })
    }

    fn turn(w: &mut World, kind: u8, target: u8, seed: u32) -> TreeTurn {
        let mut t = goal_tree(w, 1);
        t.set_root(kind);
        let n = t.root.as_mut().unwrap();
        n.priority = 9;
        n.data[0] = target;
        store_goal_tree(w, 1, &t);
        w.rng = crate::rng::GameRng::new(seed);
        tree_turn(w, 1)
    }

    // tools/parity_rival_goals.py. Target 14 isolates the scan by making
    // the Obtain Info child return zero without drawing.
    #[test]
    #[ignore = "requires the installed Scene1 scenario and look records"]
    fn business_scan_keeps_draws_but_refuses_pointer_dependent_sort() {
        let mut w = world();
        week::gang_data_mut(&mut w, 1).stance.0[..4].copy_from_slice(&[1, 0, 1, 1]);
        let out = turn(&mut w, 27, 14, 1);
        assert_eq!((out.result, w.rng.seed), (0, 1309371982));
        assert_eq!(out.ran, [27, 29]);
        assert!(out.orders.is_empty() && out.unported.is_empty());
        // Child 29 can finish and create exploration orders even when the
        // parent has no business to attack and therefore still returns 0.
        let out = turn(&mut w, 27, 15, 1);
        assert_eq!((out.result, w.rng.seed, out.orders.len()), (0, 2703948191, 7));
        assert!(out.orders.iter().all(|o| (o.kind, o.men, o.bonus) == (12, 1, 0)));
        week::gang_data_mut(&mut w, 1).stance.0[2] = 4;
        for (seed, after, kind) in [(1, 1782254553, 27), (3, 2774612635, 28), (4, 1123308028, 25)] {
            let out = turn(&mut w, 27, 14, seed);
            assert_eq!((out.result, w.rng.seed), (2, after));
            assert_eq!(out.ran, [27, 29]);
            assert!(out.unported.is_empty());
            assert_eq!(out.orders.len(), 1);
            let o = &out.orders[0];
            let hq = &week::gang_data(&w, 2).pos_2d0;
            assert_eq!((o.kind, o.men, o.bonus), (kind, 1, 9));
            assert_eq!((o.pos.x, o.pos.y, o.pos.sx, o.pos.sy), (hq.x, hq.y, 48, 48));
        }
        week::gang_data_mut(&mut w, 1).stance.0[3] = 4;
        let serial = w.order_serial;
        let out = turn(&mut w, 27, 14, 1);
        assert_eq!(out.unported, [27]);
        assert!(out.orders.is_empty());
        assert_eq!((out.result, w.rng.seed, w.order_serial), (1, 1, serial));
    }

    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn people_walk_begins_at_the_original_cursor_after_sort() {
        let mut w = world();
        w.lists.t24.clear();
        for rival in [0, 2, 3] {
            for id in crate::gang_intel::people_of(&w, 1, rival) {
                crate::tick::people::hood_base_mut(&mut w.obj_mut(id).data).unwrap().flags &= !0x200;
            }
        }
        let ids: Vec<_> = w.list(GameList::Hoods).iter().copied()
            .filter(|&id| w.obj(id).class == Class::Hood).take(6).collect();
        assert_eq!(ids.len(), 6);
        for (i, &id) in ids.iter().enumerate() {
            let boss = w.gangs[[0, 2, 3][i / 2]].boss;
            actions::detach(&mut w, id);
            actions::add_member(&mut w, boss, id);
            actions::attach(&mut w, id, boss, "hoods_a");
            let hood = actions::hood_part_mut(&mut w.obj_mut(id).data).unwrap();
            hood.base.flags |= 0x200;
            hood.base.intelligence = 40;
            hood.base.f_a8 = 0;
            hood.skills.fill([20, 40, 10, 55, 33, 22][i]);
            let a = w.obj_mut(id).data.actor_mut().unwrap();
            a.f_3e.0 = 107;
            a.f_3f.0 = 47;
            a.base.pos = formats::save::objects::Pos { x: 30 + i as i16, y: 50 + i as i16, f_4: 10 + i as u8, f_5: 20 + i as u8 };
        }
        let a = w.obj_mut(w.gangs[1].boss).data.actor_mut().unwrap();
        a.hostility.0[..4].copy_from_slice(&[70, 0, 60, 0]);
        a.fear.0[..4].copy_from_slice(&[30, 0, 30, 0]);
        for (stance, target) in [([1, 0, 4, 4], 2), ([4, 0, 1, 1], 1)] {
            week::gang_data_mut(&mut w, 1).stance.0[..4].copy_from_slice(&stance);
            let out = turn(&mut w, 28, target, 1);
            assert_eq!((out.result, w.rng.seed), (0, 1));
            assert!(out.unported.is_empty() && out.orders.is_empty());
            assert_eq!(out.ran.contains(&29), target != 1);
        }
        for (seed, after, kinds) in [(1, 1030492215, [24, 24]), (4, 1364157565, [26, 26]), (7, 2574545229, [24, 26])] {
            let out = turn(&mut w, 28, 2, seed);
            assert!(out.unported.is_empty());
            assert_eq!((out.result, w.rng.seed), (2, after));
            assert_eq!(out.ran, [28, 29]);
            assert_eq!(out.h3.targets, [(0, ids[0].0), (1, ids[2].0)]);
            assert_eq!(out.orders.len(), 2);
            for (j, o) in out.orders.iter().enumerate() {
                assert_eq!((o.kind, o.men, o.bonus), (kinds[j], 1, 9));
                assert_eq!(o.pos, crate::message_log::pos_of(&w, ids[j * 2]).unwrap());
            }
        }
        crate::tick::people::hood_base_mut(&mut w.obj_mut(ids[0]).data).unwrap().f_a8 = 12;
        let out = turn(&mut w, 28, 2, 1);
        assert_eq!((w.rng.seed, out.orders.len(), out.orders[0].men), (3403800452, 1, 13));
        for &id in &ids[1..] {
            crate::tick::people::hood_base_mut(&mut w.obj_mut(id).data).unwrap().flags &= !0x200;
        }
        for (skill, kind, after) in [(20, 24, 2745024), (40, 26, 1)] {
            actions::hood_part_mut(&mut w.obj_mut(ids[0]).data).unwrap().skills.fill(skill);
            let out = turn(&mut w, 28, 2, 1);
            assert_eq!((w.rng.seed, out.orders.len(), out.orders[0].kind), (after, 1, kind));
        }
    }
}
