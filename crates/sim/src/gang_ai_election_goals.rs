// SPDX-License-Identifier: GPL-3.0-or-later
//! Loaded goals 51 (0x4B1360, reporters) and 52 (0x4B1850, religious leaders).
//! Both use a 50-tile radius, including the leaders whose Assets radius is 25.
//! See tools/parity_vote_goals.py for the original dispatch and child-result probes.

use crate::gang_ai_handlers9::{territory_tiles_in_rect, AssetsBribe, AssetsWorld, GAIN_MONEY};
use crate::gang_ai_tree::{make_child, GoalNode, GoalTree, Handlers};
use crate::gang_ai_turn::WorldHandlers;

fn raise_money(h: &mut dyn Handlers, tree: &mut GoalTree, node: &mut GoalNode, price: i32) -> u8 {
    match make_child(tree, node, GAIN_MONEY, &|n| n.data[..4].copy_from_slice(&price.to_le_bytes()), h) {
        1 => {
            node.expanded = true;
            1
        }
        2 => {
            node.expanded = false;
            1
        }
        _ => 0,
    }
}

pub(crate) fn run(h: &mut WorldHandlers<'_>, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
    let class = match node.kind {
        51 => 0x23,
        52 => 0x18,
        _ => unreachable!(),
    };
    let gang = crate::week::gang_data(h.w, h.gi);
    let threshold = 160 + 32 * i32::from(gang.personality[6]);
    let mut best = None;
    let mut most = 0;
    for person in crate::gang_assets::assets_people(h.w, h.gi) {
        if person.kind != class || i32::from(person.hostility) <= threshold {
            continue;
        }
        let [a, b, c, d, _, _] = person.pos;
        let x = i32::from(i16::from_le_bytes([a, b]));
        let y = i32::from(i16::from_le_bytes([c, d]));
        let count = territory_tiles_in_rect(crate::week::territory_grid(gang), x - 50, y - 50, x + 50, y + 50);
        if count > most {
            most = count;
            best = Some(person);
        }
    }
    let Some(p) = best else { return 0 };
    let allowance = h.assets_allowance();
    if p.price >= allowance {
        return raise_money(h, tree, node, p.price);
    }
    h.assets_set_allowance(allowance.wrapping_sub(p.price));
    h.assets_bribe_order(node, &AssetsBribe { pos: p.pos, target: p.tag, price: p.price });
    // The original returns failure even after paying and appending the order.
    0
}

#[cfg(test)]
mod tests {
    use crate::gang_ai_turn::{goal_tree, store_goal_tree, tree_turn_with, AiPlanFixes};
    use crate::world::{ObjData, ObjId, World};
    use crate::{plans, week};
    use formats::save::objects::Pos;

    fn fixture() -> (World, [Vec<ObjId>; 2]) {
        let dir = formats::GameDir::locate(&[]).unwrap();
        let mut tables = formats::tables::Tables::load(&dir).unwrap();
        tables.constants.reporter_bribe_base = 100;
        tables.constants.religious_leader_bribe_base = 200;
        tables.constants.reporter_bribe_multiplier = 255;
        tables.constants.religious_leader_bribe_multiplier = 255;
        tables.crimes[17].manpower = 3;
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        // A retained Gain Money child runs a real Extort search. Its door tests need the map records.
        let loc = formats::locations::parse_locations(&dir.read("Graphics/Map Graphics/locations.dat").unwrap()).unwrap();
        let doors = loc.records.iter().map(|r| r.b.to_le_bytes().map(|b| b as i8)).collect();
        let mut w = World::from_save(save, tables).with_assets(crate::world::GameAssets { doors, ..Default::default() });
        let leaders = w.lists.residents.iter().copied().filter(|&id| matches!(w.obj(id).data, ObjData::T18(_))).collect();
        let lists = [w.lists.t23.clone(), leaders];
        for people in &lists {
            assert!(people.len() >= 2);
            for &id in people {
                let a = w.obj_mut(id).data.actor_mut().unwrap();
                a.hostility[1] = 0;
                a.fear[1] = 0;
            }
        }
        (w, lists)
    }

    fn place(w: &mut World, id: ObjId, x: i16, hostility: u8) {
        let p = Pos { x, y: 50, f_4: 12, f_5: 34 };
        let obj = &mut w.obj_mut(id).data;
        obj.actor_mut().unwrap().hostility[1] = hostility;
        match obj {
            ObjData::T23(t) => t.pos = p,
            ObjData::T18(t) => t.pos_70 = p,
            _ => unreachable!(),
        }
    }

    #[test]
    fn money_child_uses_full_price_and_only_keeps_a_pending_goal() {
        use crate::gang_ai_tree::{GoalNode, GoalTree, Handlers};
        struct Money(u8);
        impl Handlers for Money {
            fn run(&mut self, _: &mut GoalTree, node: &mut GoalNode) -> u8 {
                assert_eq!(node.kind, 1);
                assert_eq!(node.data[..4], 328i32.to_le_bytes());
                self.0
            }
        }
        for response in [0, 1, 2] {
            let mut tree = GoalTree { root: None, present: [0; 61], next_id: 0, counts: [0; 61] };
            let mut parent = tree.new_node(51);
            let result = super::raise_money(&mut Money(response), &mut tree, &mut parent, 328);
            assert_eq!(result, u8::from(response != 0));
            assert_eq!(parent.expanded, response == 1);
            assert_eq!(parent.children.len(), usize::from(response == 1));
            assert_eq!(tree.has(1), response == 1);
        }
    }

    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn insufficient_allowance_runs_gain_money_and_keeps_its_subtree() {
        let (base, lists) = fixture();
        for corrected in [false, true] {
            let fixes = AiPlanFixes { ga13: corrected, ga14: corrected, ga21: corrected, ..Default::default() };
            for (kind, index, price) in [(51, 0, 328u32), (52, 1, 428u32)] {
                let mut w = base.clone();
                place(&mut w, lists[index][0], 50, 200);
                let gang = week::gang_data_mut(&mut w, 1);
                gang.grid_b = plans::grid(40, 32);
                plans::gset(&mut gang.grid_b, 0, 0);
                gang.personality[2] = 0;
                gang.personality[6] = 1;
                gang.allowance = price - 1;
                let mut tree = goal_tree(&w, 1);
                tree.set_root(kind);
                store_goal_tree(&mut w, 1, &tree);
                w.order_serial = 700;
                w.rng = crate::rng::GameRng::new(1);
                let out = tree_turn_with(&mut w, 1, fixes);
                assert!(out.unported.is_empty(), "{:?}", out.unported);
                assert_eq!(out.result, 1);
                assert_eq!(out.ran, [kind, 1, 15]);
                assert_eq!(out.orders.len(), 10);
                assert!(out.orders.iter().all(|o| (o.kind, o.men) == (18, 1)));
                assert_eq!(week::gang_data(&w, 1).allowance, price - 1);
                assert_eq!((w.rng.seed, w.order_serial), (555965476, 721));
                let root = goal_tree(&w, 1).root.unwrap();
                assert!(root.expanded);
                assert_eq!(root.children.len(), 1);
                let child = &root.children[0];
                assert_eq!(child.kind, 1);
                assert_eq!(child.data[..4], price.to_le_bytes());
                assert!(child.expanded && child.rerun);
                assert_eq!(child.children.len(), 1);
                assert_eq!(child.children[0].kind, 15);
            }
        }
    }

    // Same controlled prices and positions as tools/parity_vote_goals.py.
    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn loaded_vote_goals_choose_by_overlap_and_pay_before_returning_zero() {
        let (mut w, lists) = fixture();
        for corrected in [false, true] {
            let fixes = AiPlanFixes { ga13: corrected, ga14: corrected, ga21: corrected, ..Default::default() };
            for (kind, index, price) in [(51, 0, 328u32), (52, 1, 428u32)] {
                let ids = &lists[index];
                // The other list contains an attractive target, even on the no-order cases.
                place(&mut w, lists[1 - index][0], 50, 255);
                for (x, host, temper, other_x, other_host, budget, pick) in [
                    (50, 192, 1, 50, 0, 1000, None),
                    (55, 200, 1, 50, 0, 1000, None),
                    (54, 200, 1, 50, 0, 1000, Some(0)),
                    (54, 255, 1, 50, 200, 1000, Some(1)),
                    (50, 200, 1, 50, 255, 1000, Some(0)),
                    (50, 200, 1, 50, 0, price + 1, Some(0)),
                    (50, 200, 1, 50, 0, price, None),
                ] {
                    place(&mut w, ids[0], x, host);
                    place(&mut w, ids[1], other_x, other_host);
                    let gang = week::gang_data_mut(&mut w, 1);
                    gang.grid_b = plans::grid(40, 32);
                    plans::gset(&mut gang.grid_b, 0, 0);
                    gang.personality[6] = temper;
                    gang.allowance = budget;
                    let mut t = goal_tree(&w, 1);
                    t.set_root(kind);
                    let id = t.root.as_ref().unwrap().id;
                    t.root.as_mut().unwrap().priority = 7;
                    store_goal_tree(&mut w, 1, &t);
                    w.order_serial = 700;
                    w.rng = crate::rng::GameRng::new(1);
                    let out = tree_turn_with(&mut w, 1, fixes);
                    assert!(out.unported.is_empty(), "{:?}", out.unported);
                    assert_eq!(out.result, u8::from(budget == price));
                    assert_eq!(out.ran, if budget == price { vec![kind, 1] } else { vec![kind] });
                    assert_eq!(w.rng.seed, 1);
                    let root = goal_tree(&w, 1).root.unwrap();
                    assert!(!root.expanded && !root.rerun && root.children.is_empty());
                    assert_eq!(out.orders.len(), usize::from(pick.is_some()));
                    assert_eq!(w.order_serial, 700 + i16::from(pick.is_some()));
                    assert_eq!(week::gang_data(&w, 1).allowance, budget - if pick.is_some() { price } else { 0 });
                    if let Some(i) = pick {
                        let o = &out.orders[0];
                        assert_eq!((o.node, o.kind, o.men, o.bonus, o.serial), (id as i32, 17, 3, 7, [700, 700]));
                        assert_eq!((o.pos.x, o.pos.y, o.pos.sx, o.pos.sy), ([x, other_x][i], 50, 12, 34));
                        assert_eq!(out.h3.targets, [(0, ids[i].0)]);
                        assert_eq!(out.h3.money, [(0, price as i32)]);
                    }
                }
            }
        }
    }
}
