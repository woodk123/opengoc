// SPDX-License-Identifier: GPL-3.0-or-later
//! Loaded business goals 2 (0x694F30), 16 (0x695460) and 17 (0x695B90).

use crate::gang_ai_handlers6::{self as business, BizOrder, ScanMap, WorldScan};
use crate::gang_ai_tree::{make_child_keep, GoalNode, GoalTree};
use crate::gang_ai_turn::WorldHandlers;
use crate::week::{gang_data, gang_data_mut};
use crate::world::World;

pub(crate) fn run(h: &mut WorldHandlers<'_>, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
    match node.kind {
        2 => set_up(h, tree, node),
        16 => buy(h, node),
        17 => {
            for kind in [2, 3] {
                if !tree.has(kind) && make_child_keep(tree, node, kind, &|_| {}, h) != 0 {
                    node.expanded = true;
                    return 1;
                }
            }
            if node.children.is_empty() {
                return 0;
            }
            node.expanded = true;
            1
        }
        _ => unreachable!("business goal"),
    }
}

// Both scans visit the eight inner lots in column order. The street test
// and order use the tile's own position, which can differ from its slot.
fn inner(bx: i32, by: i32) -> impl Iterator<Item = (i32, i32)> {
    (1..=3).flat_map(move |x| (1..=3).filter_map(move |y| {
        ((x, y) != (2, 2)).then_some((5 * bx + x, 5 * by + y))
    }))
}

fn position(w: &World, x: i32, y: i32) -> Option<(i32, i32)> {
    let t = crate::gang_ai_recruit::saved_tile(w, x, y)?;
    Some((i32::from(t.base.b_4), i32::from(t.base.b_5)))
}

// 0x690CD0: the first accessible closed kind-1 lot we control.
fn site(scan: &mut WorldScan<'_>, me: u8) -> Option<(i32, i32)> {
    let (bw, bh) = scan.blocks();
    for bx in 0..bw {
        for by in 0..bh {
            if !scan.ours(bx, by) {
                continue;
            }
            for (x, y) in inner(bx, by) {
                if scan.kind(x, y) == 1 && scan.ctrl(x, y, me) && scan.closed(x, y) {
                    let (px, py) = position(scan.w, x, y)?;
                    if scan.street(px, py) {
                        return Some((px, py));
                    }
                }
            }
        }
    }
    None
}

fn set_up(h: &mut WorldHandlers<'_>, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
    let me = gang_data(h.w, h.gi).gang_index;
    let Some((x, y)) = business::with_scan(h.w, h.gi, |s| site(s, me)) else {
        if make_child_keep(tree, node, 16, &|_| {}, h) == 0 {
            return 0;
        }
        node.expanded = true;
        return 1;
    };
    let city = &h.w.game.city;
    let land = city.blocks[(y / 5 * city.blocks_w as i32 + x / 5) as usize].b_68 >> 4;
    let econ = business::econ_of(h.w, h.gi);
    let types = econ.legal.iter().take(150).enumerate()
        .filter_map(|(i, r)| (r.size == 1).then_some(i as u8)).collect();
    let sorted = crate::succession::list_sort(types, &mut |a, b| business::legal_type_cmp(&econ, *a, *b), &mut h.w.rng);
    let budget = gang_data(h.w, h.gi).allowance as i32;
    for ty in sorted {
        let cost = econ.legal[usize::from(ty)].setup_cost.wrapping_mul(i32::from(land) + 15) / 15;
        if cost < budget {
            gang_data_mut(h.w, h.gi).allowance = budget.wrapping_sub(cost) as u32;
            let i = h.new_order(node, 9);
            h.orders[i].pos = crate::behaviour::Pos { x: x as i16, y: y as i16, ..crate::path::NONE };
            h.h6.push((i, BizOrder { kind: 9, pos: (x as u16, y as u16), mode: 3, ty, second: None }));
            node.expanded = true;
            return 2;
        }
    }
    0
}

// 0x6952D0: stop at the first accessible, uncontrolled, closed lot in
// this block. An unaffordable one skips the rest of the block.
fn for_sale(w: &mut World, gi: usize, bx: i32, by: i32) -> Option<(i32, i32, i32, i32)> {
    business::with_scan(w, gi, |s| {
        let intel = crate::gang_intel::WorldIntel::new(s.w);
        let anchors = crate::population_week::Kind8Anchors::new(s.w);
        for (x, y) in inner(bx, by) {
            if s.kind(x, y) >= 12 || !s.closed(x, y) || intel.gang_ctrl_anchored(&anchors, x, y) != Some(15) {
                continue;
            }
            let (px, py) = position(s.w, x, y)?;
            if s.street(px, py) {
                return Some((x, y, px, py));
            }
        }
        None
    })
}

fn buy(h: &mut WorldHandlers<'_>, node: &mut GoalNode) -> u8 {
    let (w, gi) = (&mut *h.w, h.gi);
    let gang = gang_data(w, gi);
    let (cx, cy) = (i32::from(gang.pos_2d0.x) / 5, i32::from(gang.pos_2d0.y) / 5);
    let (bw, bh) = (w.game.city.blocks_w as i32, w.game.city.blocks_h as i32);
    let budget = gang.allowance as i32;
    let mut bought = None;
    crate::territory::ring_walk(cx, cy, bw, bh, |bx, by| {
        if !(0..40).contains(&bx) || !(0..32).contains(&by) || !crate::plans::gbit(&gang_data(w, gi).grid_b, bx, by) {
            return true;
        }
        let Some((x, y, px, py)) = for_sale(w, gi, bx, by) else { return true };
        // 0x69540F compares only AL, but 0x6954FC asks again and charges
        // the full value. The original can spend more than the allowance.
        if i32::from(business::tile_value(w, x, y) as u8) >= budget {
            return true;
        }
        let price = business::tile_value(w, x, y);
        gang_data_mut(w, gi).allowance = budget.wrapping_sub(price) as u32;
        crate::tile_controller::give_business(w, x as i16, y as i16, w.gangs[gi].boss);
        bought = Some((px, py));
        false
    });
    let Some((x, y)) = bought else { return 0 };
    let i = h.new_order(node, 6);
    h.orders[i].pos = crate::behaviour::Pos { x: x as i16, y: y as i16, ..crate::path::NONE };
    node.expanded = true;
    2
}

#[cfg(test)]
mod tests {
    use crate::gang_ai_turn::{goal_tree, store_goal_tree, tree_turn_with, AiPlanFixes};
    use crate::world::{GameAssets, World};
    use crate::week::{gang_data, gang_data_mut};

    fn lot_fixture() -> (World, usize, i32, i32) {
        let dir = formats::GameDir::locate(&[]).expect("game installation");
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let mut w = World::from_save(save, tables).with_assets(GameAssets {
            doors: vec![[0; 4]], ..Default::default()
        });
        // Put one synthetic lot at the first inner slot of a block with pavement.
        let map = w.place_map_shared();
        let bi = (0..w.game.city.blocks.len()).find(|&bi| {
            let x = bi as i32 % map.blocks_w * 5;
            let y = bi as i32 / map.blocks_w * 5;
            map.tile(x, y + 1).is_some_and(|t| t.kind == 0 && t.flags28 & 1 != 0 && map.kind_has_pavement(t.street_kind))
                && w.tile_links.find(bi, 6).is_none_or(|l| l.f_2c.obj().is_none() && l.f_30.obj().is_none())
        }).unwrap();
        let (bx, by) = (bi as i32 % map.blocks_w, bi as i32 / map.blocks_w);
        let block = &mut w.game.city.blocks[bi];
        block.b_68 = 0x50;
        let tile = &mut block.tiles[6];
        tile.kind = 1;
        tile.base.b_7 = 1;
        tile.base.path_c = 0;
        tile.a = -1;
        tile.b = -1;
        let mut building = crate::building_construct::fresh_building();
        building.bits_28 = 0x10;
        tile.body = formats::save::city::TileBody::Kind1 { building };
        let g = gang_data_mut(&mut w, 1);
        g.grid_b.data.fill(0);
        crate::plans::gset(&mut g.grid_b, bx, by);
        w.game.economy.empty_land_cost[5][0] = 500;
        for (i, record) in w.game.economy.businesses.iter_mut().enumerate() {
            record.b_3c[4] = u8::from(matches!(i, 3 | 139));
            record.i_58[5] = if i == 3 { 150 } else { 300 };
        }
        (w, bi, bx * 5 + 1, by * 5 + 1)
    }

    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn no_lot_releases_failed_children_and_respects_presence_flags() {
        let (mut w, ..) = lot_fixture();
        gang_data_mut(&mut w, 1).grid_b.data.fill(0);
        for (kind, present, ran) in [
            (2, false, &[2, 16][..]), (16, false, &[16]), (17, false, &[17, 2, 16]), (17, true, &[17]),
        ] {
            let mut t = goal_tree(&w, 1);
            t.set_root(kind);
            t.present[3] = 1;
            t.present[2] = u8::from(present || kind == 2);
            store_goal_tree(&mut w, 1, &t);
            let rng = w.rng;
            let out = tree_turn_with(&mut w, 1, AiPlanFixes::default());
            assert_eq!(out.ran, ran);
            assert_eq!(out.result, 0);
            assert!(out.unported.is_empty() && out.orders.is_empty());
            assert_eq!(w.rng, rng);
            let tree = goal_tree(&w, 1);
            assert_eq!(tree.present, t.present);
            assert_eq!(tree.counts, t.counts);
            assert!(tree.root.unwrap().children.is_empty());
        }
    }

    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn loaded_business_goals_use_the_original_price_checks_and_child_results() {
        let (base, bi, x, y) = lot_fixture();
        for corrected in [false, true] {
            let fixes = AiPlanFixes { ga13: corrected, ga14: corrected, ga17: corrected, ..Default::default() };
            // goal, ours, budget, result, order, type, remaining, seed, first child
            for (kind, ours, budget, result, order, ty, remaining, seed, child) in [
                (16, false, 88, 0, 0, 0, 88, 2745024, None),
                (16, false, 89, 2, 6, 0, -511, 2745024, None),
                (2, false, 300, 1, 6, 0, -300, 2745024, Some(16)),
                (2, true, 200, 0, 0, 0, 200, 3357800067, None),
                (2, true, 201, 2, 9, 3, 1, 3357800067, None),
                (2, true, 401, 2, 9, 139, 1, 3357800067, None),
                (17, true, 401, 1, 9, 139, 1, 3357800067, Some(2)),
                (17, false, 401, 1, 6, 0, -199, 2745024, Some(2)),
            ] {
                let mut w = base.clone();
                let boss = w.gangs[1].boss;
                if ours {
                    crate::tile_controller::set_controller(&mut w, bi, 6, Some(boss));
                }
                gang_data_mut(&mut w, 1).allowance = budget;
                let mut t = goal_tree(&w, 1);
                t.set_root(kind);
                t.present[3] = 1;
                store_goal_tree(&mut w, 1, &t);
                w.rng = crate::rng::GameRng::new(1);
                let out = tree_turn_with(&mut w, 1, fixes);
                assert!(out.unported.is_empty(), "goal {kind}");
                assert_eq!(out.result, result, "goal {kind} budget {budget}");
                assert_eq!(w.rng.seed, seed, "goal {kind} budget {budget}");
                assert_eq!(gang_data(&w, 1).allowance as i32, remaining);
                let root = goal_tree(&w, 1).root.unwrap();
                assert_eq!(root.expanded, result != 0);
                assert_eq!(root.children.iter().map(|n| n.kind).collect::<Vec<_>>(), child.into_iter().collect::<Vec<_>>());
                assert_eq!(out.orders.len(), usize::from(order != 0));
                if order != 0 {
                    let o = &out.orders[0];
                    assert_eq!((o.kind, o.men, o.pos.x, o.pos.y), (order, 1, x as i16, y as i16));
                    assert_eq!(w.tile_links.find(bi, 6).unwrap().f_2c.obj(), Some(boss));
                }
                assert_eq!(out.h6.len(), usize::from(order == 9));
                if order == 9 {
                    let (index, setup) = out.h6[0];
                    assert_eq!((index, setup.mode, setup.ty, setup.second), (0, 3, ty, None));
                }
            }
        }
    }
}
