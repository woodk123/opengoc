// SPDX-License-Identifier: GPL-3.0-or-later
//! Recruit Known (goal 47, 0x73BB10) in a loaded goal tree.

use crate::gang_ai_tree::{make_child_keep, GoalNode, GoalTree};
use crate::gang_ai_turn::WorldHandlers;
use crate::world::{ObjData, ObjId, World};

struct Candidate {
    id: ObjId,
    employer: ObjId,
    skill: i32,
    employer_hostility: i32,
    price: i32,
}

impl Candidate {
    // 0x73BF00 compares skill only within one gang. Across gangs the lower
    // hostility minus fear wins. Both comparisons keep the first on ties.
    fn beats(&self, best: &Self) -> bool {
        if self.employer == best.employer {
            self.skill > best.skill
        } else {
            self.employer_hostility < best.employer_hostility
        }
    }
}

fn candidate(w: &World, boss: ObjId, me: usize, id: ObjId) -> Option<Candidate> {
    let person = w.obj(id);
    match &person.data {
        ObjData::Hood(_) | ObjData::T1F(_) => {}
        ObjData::T1C(t) if t.b_0 & 1 == 0 => {}
        _ => return None,
    }
    let a = person.data.actor()?;
    let (hostility, fear) = (a.hostility[me], a.fear[me]);
    if i32::from(hostility) - i32::from(fear) >= 64 {
        return None;
    }
    let view = crate::gang_ai_turn::hood_view(w, id);
    let skill = crate::gang_ai_handlers2::hood_skill_average(view.intelligence, &view.skills)
        - (crate::hoods::attitude(hostility, fear) >> 3);
    let employer = person.link("+0x74")?.obj()?;
    let ObjData::Gang(g) = &w.obj(employer).data else { return None };
    let other = usize::from(g.gang_index);
    let us = w.obj(boss).data.actor()?;
    let employer_hostility = i32::from(*us.hostility.0.get(other)?) - i32::from(us.fear[other]);
    let price = i32::from(person.data.hood_base()?.wage_demanded as i16);
    Some(Candidate { id, employer, skill, employer_hostility, price })
}

pub(crate) fn run(h: &mut WorldHandlers<'_>, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
    let boss = h.w.gangs[h.gi].boss;
    let gang = crate::week::gang_data(h.w, h.gi);
    let me = usize::from(gang.gang_index);
    let stance = gang.stance;
    let temper = gang.personality[6];
    let size = crate::hoods::gang_size(h.w, boss);
    if !crate::gang_ai_goals::recruit_known_runs(size, temper, &mut h.w.rng) {
        return 2;
    }
    // 0x6D93B0 and 0x45C670 both append unique entries. Walking each
    // gang's marked people once preserves the first encounter order.
    let mut best = None;
    for gi in 0..4 {
        if gi == me || stance[gi] == 1 {
            continue;
        }
        for id in crate::gang_intel::people_of(h.w, me, gi) {
            let Some(c) = candidate(h.w, boss, me, id) else { continue };
            if best.as_ref().map_or(true, |b| c.beats(b)) {
                best = Some(c);
            }
        }
    }
    let Some(Candidate { id, price, .. }) = best else { return 2 };
    let gang = crate::week::gang_data_mut(h.w, h.gi);
    let budget = gang.allowance as i32;
    if budget > price {
        gang.allowance = budget.wrapping_sub(price) as u32;
        let order = h.new_order(node, 15);
        h.h3.targets.push((order, id.0));
        return 2;
    }
    // 0x73BDF5 also keeps a Gain Money child that immediately finished
    // because the allowance exactly equalled the price.
    let init = |child: &mut GoalNode| child.data[..4].copy_from_slice(&price.to_le_bytes());
    if make_child_keep(tree, node, 1, &init, h) == 0 {
        return 0;
    }
    node.expanded = true;
    1
}

#[cfg(test)]
mod tests {
    use crate::gang_ai_turn::{goal_tree, store_goal_tree, tree_turn_with, AiPlanFixes};
    use crate::world::{Class, GameList, ObjId, World};
    use crate::{actions, week};

    fn fixture() -> (World, Vec<ObjId>) {
        let dir = formats::GameDir::locate(&[]).expect("game installation");
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let mut w = World::from_save(save, tables);
        let ids: Vec<_> = w.list(GameList::Hoods).iter().copied()
            .filter(|&id| w.obj(id).class == Class::Hood).take(3).collect();
        assert_eq!(ids.len(), 3);
        for gi in [0, 2] {
            for p in crate::gang_intel::people_of(&w, 1, gi) {
                crate::tick::people::hood_base_mut(&mut w.obj_mut(p).data).unwrap().flags &= !0x200;
            }
        }
        for (i, &id) in ids.iter().enumerate() {
            let boss = w.gangs[if i < 2 { 0 } else { 2 }].boss;
            actions::detach(&mut w, id);
            actions::add_member(&mut w, boss, id);
            actions::attach(&mut w, id, boss, "hoods_a");
            let hood = actions::hood_part_mut(&mut w.obj_mut(id).data).unwrap();
            hood.base.flags |= 0x200;
            hood.base.intelligence = 40;
            hood.base.wage_demanded = 100 + i as u16;
            hood.skills.fill([20, 40, 10][i]);
            let a = w.obj_mut(id).data.actor_mut().unwrap();
            a.hostility[1] = 50;
            a.fear[1] = 50;
        }
        let gang = week::gang_data_mut(&mut w, 1);
        gang.personality[6] = 6; // size threshold zero
        gang.stance.0[..4].copy_from_slice(&[3, 0, 4, 1]);
        gang.allowance = 300;
        let a = w.obj_mut(w.gangs[1].boss).data.actor_mut().unwrap();
        a.hostility[0] = 70;
        a.hostility[2] = 60;
        a.fear[0] = 30;
        a.fear[2] = 30;
        (w, ids)
    }

    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn loaded_recruit_known_selects_a_target_or_keeps_gain_money() {
        let (mut w, ids) = fixture();
        for corrected in [false, true] {
            let fixes = AiPlanFixes { ga13: corrected, ga14: corrected, ..Default::default() };
            for (seed, stance, budget, target) in [
                (1, 4, 300, None), (3, 4, 300, Some(2)), (3, 1, 300, Some(1)), (3, 1, 101, None),
            ] {
                let gang = week::gang_data_mut(&mut w, 1);
                gang.stance.0[2] = stance;
                gang.allowance = budget;
                let mut t = goal_tree(&w, 1);
                t.set_root(47);
                t.root.as_mut().unwrap().priority = 9;
                store_goal_tree(&mut w, 1, &t);
                w.rng = crate::rng::GameRng::new(seed);
                let out = tree_turn_with(&mut w, 1, fixes);
                assert!(out.unported.is_empty());
                assert_eq!(w.rng.seed, if seed == 1 { 2745024 } else { 3173050 });
                assert_eq!(out.result, if budget == 101 { 1 } else { 2 });
                assert_eq!(out.orders.len(), usize::from(target.is_some()));
                assert_eq!(out.h3.targets, target.map(|i: usize| (0, ids[i].0)).into_iter().collect::<Vec<_>>());
                assert_eq!(week::gang_data(&w, 1).allowance, budget - target.map_or(0, |i| 100 + i as u32));
                if target.is_some() {
                    let o = &out.orders[0];
                    assert_eq!((o.kind, o.men, o.bonus), (15, 1, 9));
                }
                if budget == 101 {
                    let root = goal_tree(&w, 1).root.unwrap();
                    assert!(root.expanded);
                    assert_eq!(out.ran, [47, 1]);
                    assert_eq!(root.children.len(), 1);
                    assert_eq!(root.children[0].kind, 1);
                    assert_eq!(root.children[0].data[..4], 101i32.to_le_bytes());
                }
            }
        }
    }
}
