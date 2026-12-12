// SPDX-License-Identifier: GPL-3.0-or-later
//! Goal-tree handlers **Recruit** (30, 0x6760B0) as a tree node, **Recruit Lawyer** (39, 0x676D60) and **Recruit
//! Accountant** (53, 0x6768D0) (docs/systems/gang_ai_handlers8.md).
//!
//! - Recruit (30): `crate::gang_ai_recruit::recruit_node` (verified earlier); its orders go on the planning list.
//! - Recruit Accountant / Lawyer: without one (`+0x488` / `+0x48C`), the first fitting candidate of the gang's list
//!   `+0x27C` is hired ([`take_candidate`]); else, once per tree turn (tree bytes `+0x4A` / `+0x49`,
//!   [`OfficeFlags`]), recruit block orders (15) over the offices found by [`office_tiles`].

use crate::behaviour::building_enterable;
use crate::gang_ai_recruit::{centre_search, saved_tile, tile_of_gang, Streets, RECRUIT};
use crate::gang_ai_tree::{make_child, GoalNode, GoalTree};
use crate::gang_ai_turn::{AiOrder, WorldHandlers};
use crate::plans::{gcount, gset};
use crate::world::{Class, ObjId, World};
use formats::save::city::TileBody;
use formats::save::objects::BitGrid;

/// Tree bytes `+0x49` (law offices searched) / `+0x4A` (accountants' offices searched): the presence slots 61 / 62,
/// cleared by `GangTree_turn` 0x677DE0 each turn and not saved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OfficeFlags {
    pub law: bool,
    pub accountants: bool,
}

/// Which offices [`office_tiles`] looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Office {
    /// Recruit Lawyer: kind-3 tiles of business type 'F' (70), kind-8 tiles of sub-type (0x6FD860) 1.
    Law,
    /// Recruit Accountant: kind-3 tiles of business type 0 or 'C' (67).
    Accountants,
}

/// The office search of 0x676D60 / 0x6768D0: every block (y outer, x inner), its inner 3 × 3 tiles (x outer 1..=3,
/// y inner 1..=3, as the block's tile array `(x % 5) · 5 + y % 5`); a tile of the wanted kind / type that is its own
/// anchor (`Tile_anchor` 0x5C4610) and passes `Pos_street_tile_near` 0x609F40 for the gang (`+0xF8`; one
/// `rand() % 4` per door scan) is set in a 200 × 160 grid. The position handed to 0x609F40 is not changed by it, so
/// the cell is the tile itself.
pub fn office_tiles(w: &mut World, gi: usize, office: Office) -> BitGrid {
    let map = w.place_map_shared();
    let k8 = crate::population_week::Kind8Anchors::new(w);
    let links = crate::world::fast_hash::link_map(&w.tile_links);
    let (bw, bh) = (w.game.city.blocks_w as i32, w.game.city.blocks_h as i32);
    let streets = Streets(&map);
    let mut rng = w.rng;
    let wr: &World = w;
    // exe hard-codes the size: `BitGrid_alloc(0xC8, 0xA0)` at 0x677131 (lawyer) / 0x676A0C (accountant) (run 80 h)
    let mut g = wr.rule_size().tile_grid();
    for by in 0..bh {
        for bx in 0..bw {
            for dx in 1..4 {
                for dy in 1..4 {
                    let (x, y) = (bx * 5 + dx, by * 5 + dy);
                    let Some(t) = saved_tile(wr, x, y) else { continue };
                    let wanted = match (&t.body, t.kind, office) {
                        (TileBody::Kind3 { k3, .. }, 3, Office::Law) => k3.b_44 == b'F' && t.a == -1,
                        (TileBody::Kind3 { k3, .. }, 3, Office::Accountants) => matches!(k3.b_44, 0 | b'C') && t.a == -1,
                        (TileBody::Kind8 { b_44, .. }, 8, Office::Law) => *b_44 == 1 && k8.anchor(wr, x, y, *b_44) == (x, y),
                        _ => false,
                    };
                    if !wanted {
                        continue;
                    }
                    // 0x609F40: a block centre that is not kind 2 runs the gang-owned search, other tiles their own
                    // door scan (as `gang_ai_recruit::recruit_tiles`).
                    let found = if x % 5 == 2 && y % 5 == 2 && t.kind != 2 {
                        centre_search(&mut rng, &streets, &|tx, ty| tile_of_gang(wr, &links, tx, ty, gi), x as i16, y as i16)
                    } else {
                        building_enterable(&mut rng, &streets, x as i16, y as i16)
                    };
                    if found {
                        gset(&mut g, x, y);
                    }
                }
            }
        }
    }
    w.rng = rng;
    g
}

/// Hiring a candidate in 0x676D60 / 0x6768D0: when he belongs to a gang (`+0x74`) he is sacked there
/// (`Gang_remove_member` 0x6D87A0) and, if his life state is 3 (`+0x24 & 0x38000000 == 0x18000000`), taken out of
/// game list `+0x24` with the state cleared; then `Gang_add_member` 0x6D8D10 (wage paid = demand), the budget
/// `+0x518` −= wage paid (`i16 +0x7E`), stored as accountant `+0x488` / lawyer `+0x48C` (`field` "t1a" / "t1b").
/// The original leaves him in the candidate list `+0x27C` (step 9 of `Gang_ai_turn` takes him out later without
/// releasing him, `+0x74` being set); here he leaves it at once. Equivalent (run 49 c4): the only readers of the list
/// between the hire and step 9 are these two handlers, which read it only while the gang has no accountant /
/// lawyer (`+0x488` / `+0x48C`, set by the hire) and pick types 0x1A / 0x1B apart, and step 9's `drop_candidate`
/// does nothing to a hired man but take him out.
pub fn take_candidate(w: &mut World, gi: usize, c: ObjId, field: &'static str) {
    let g = w.gangs[gi].boss;
    if let Some(old) = w.obj(c).link("+0x74").and_then(|r| r.obj()) {
        if w.obj(old).class == Class::Gang {
            crate::actions::sack(w, old, c);
        }
        if w.obj(c).data.life_state() == Some(3) {
            if let Some(cv) = crate::tick::people::civ_mut(&mut w.obj_mut(c).data) {
                cv.base.base.bits_24b = 0;
            }
            w.list_remove(crate::world::GameList::Objects, c);
        }
    }
    crate::actions::detach(w, c);
    crate::actions::add_member(w, g, c);
    crate::actions::attach(w, c, g, field);
    let wage = w.obj(c).data.hood_base().map_or(0, |h| i32::from(h.wage_paid as i16));
    let gd = crate::week::gang_data_mut(w, gi);
    gd.allowance = (gd.allowance as i32).wrapping_sub(wage) as u32;
}

/// The lawyer test of 0x676D60 for a candidate: `Gang_wage_bill` 0x6D3B20 + his demand (0x4607B0 towards the
/// gang) < legal + illegal income (`+0x4F0 + +0x4F4`), or the wage expense `+0x4FC` < cash `+0x514` / 20.
/// Returns (affordable, demand).
pub fn lawyer_affordable(w: &World, gi: usize, c: ObjId) -> (bool, i32) {
    let g = w.gangs[gi].boss;
    let bill = crate::hoods::wage_bill(w, g);
    let demand = crate::actions::wage_inputs(w, c, gi as u8).map_or(0, |i| i32::from(crate::actions::demand_formula(&i)));
    let gd = crate::week::gang_data(w, gi);
    let income = gd.legal_income.wrapping_add(gd.illegal_income) as i32;
    let ok = demand.wrapping_add(bill) < income || (gd.wages as i32) < (gd.cash as i32) / 20;
    (ok, demand)
}

/// The candidate choice of Recruit Accountant 0x6768D0: the first candidate (list `+0x27C` order) of type 0x1A, no
/// money test. Emulator golden (tests/hire_golden.rs).
pub fn accountant_pick(types: &[u8]) -> Option<usize> {
    types.iter().position(|&t| t == 0x1A)
}

/// The gang's money as Recruit Lawyer 0x676D60 tests it: `Gang_wage_bill` 0x6D3B20, legal + illegal income
/// `+0x4F0 + +0x4F4`, wages `+0x4FC`, cash `+0x514`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LawyerMoney {
    pub bill: i32,
    pub income: i32,
    pub wages: i32,
    pub cash: i32,
}

/// What [`lawyer_pick`] chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LawyerPick {
    /// Hire candidate `i`.
    Hire(usize),
    /// Every type-0x1B candidate was too dear: a Gain Money (1) child with `+0x08` = the **last** one's demand.
    GainMoney(i32),
    /// No type-0x1B candidate: the office branch.
    Offices,
}

/// The candidate choice of Recruit Lawyer 0x676D60 over `(type, demand)` in list order (demand = `Hood_wage_demand`
/// 0x4607B0 towards the gang, only read for type 0x1B): the first 0x1B candidate with `bill + demand < income` or
/// `wages < cash / 20` (C division) is hired. Emulator golden (tests/hire_golden.rs).
pub fn lawyer_pick(cands: &[(u8, i32)], m: &LawyerMoney) -> LawyerPick {
    let mut short = None;
    for (i, &(t, demand)) in cands.iter().enumerate() {
        if t != 0x1B {
            continue;
        }
        if demand.wrapping_add(m.bill) < m.income || m.wages < m.cash / 20 {
            return LawyerPick::Hire(i);
        }
        short = Some(demand);
    }
    short.map_or(LawyerPick::Offices, LawyerPick::GainMoney)
}

impl WorldHandlers<'_> {
    /// The recruit block orders (15) on the planning list, with their serials (`push_block_orders`).
    fn push_recruit_orders(&mut self, node: &GoalNode, areas: (Vec<BitGrid>, i16)) {
        let (id, bonus) = (node.id as i32, node.priority);
        self.push_block_orders(areas, |a| AiOrder { node: id, kind: RECRUIT, men: 1, bonus, pos: crate::path::NONE, area: Some(a), serial: [0; 2] });
    }

    /// Recruit 0x6760B0 as a tree node: no tile → 0; else block orders 15, `+0x44` = 1, 2.
    pub fn recruit_tree_node(&mut self, node: &mut GoalNode) -> u8 {
        let n = crate::gang_ai_recruit::recruit_node(self.w, self.gi);
        if gcount(&n.tiles.grid) < 1 {
            return 0;
        }
        self.push_recruit_orders(node, (n.areas, n.tail));
        node.expanded = true;
        2
    }

    /// Recruit Accountant 0x6768D0: with an accountant 0. Else the first candidate of type 0x1A is hired (2, no money
    /// test). Else: offices already searched this turn → `+0x44` = 1, 2; otherwise flag set, [`office_tiles`],
    /// priority `+0x40` −= 6, cells → block orders 15, `+0x44` = 1, 2; none → 0.
    pub fn recruit_accountant(&mut self, node: &mut GoalNode) -> u8 {
        let g = self.w.gangs[self.gi].boss;
        if !self.w.obj(g).child_list("t1a").is_empty() {
            return 0;
        }
        let cands = self.w.obj(g).child_list("any").to_vec();
        let types: Vec<u8> = cands.iter().map(|&c| self.w.obj(c).class.type_id().unwrap_or(0)).collect();
        if let Some(i) = accountant_pick(&types) {
            take_candidate(self.w, self.gi, cands[i], "t1a");
            return 2;
        }
        if self.h8.accountants {
            node.expanded = true;
            return 2;
        }
        self.h8.accountants = true;
        let mut cells = office_tiles(self.w, self.gi, Office::Accountants);
        node.priority = node.priority.wrapping_sub(6);
        if gcount(&cells) < 1 {
            return 0;
        }
        let areas = crate::gang_ai_recruit::recruit_block_orders(self.w, self.gi, &mut cells);
        self.push_recruit_orders(node, areas);
        node.expanded = true;
        2
    }

    /// Recruit Lawyer 0x676D60: with a lawyer 0. Else the first candidate of type 0x1B that passes
    /// [`lawyer_affordable`] is hired (2). Candidates of type 0x1B but none affordable → a Gain Money (1) child with
    /// `+0x08` = the last one's demand; kept on 1 (`+0x44` = 1, result 1), else deleted. Then as Recruit Accountant
    /// with tree byte `+0x49`, law offices, and no priority change.
    pub fn recruit_lawyer(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        let g = self.w.gangs[self.gi].boss;
        if !self.w.obj(g).child_list("t1b").is_empty() {
            return 0;
        }
        let cands = self.w.obj(g).child_list("any").to_vec();
        let gd = crate::week::gang_data(self.w, self.gi);
        let money = LawyerMoney {
            bill: crate::hoods::wage_bill(self.w, g),
            income: gd.legal_income.wrapping_add(gd.illegal_income) as i32,
            wages: gd.wages as i32,
            cash: gd.cash as i32,
        };
        let seen: Vec<(u8, i32)> = cands
            .iter()
            .map(|&c| {
                let t = self.w.obj(c).class.type_id().unwrap_or(0);
                // Hood_wage_demand 0x4607B0 is only asked for type-0x1B candidates
                (t, if t == 0x1B { lawyer_affordable(self.w, self.gi, c).1 } else { 0 })
            })
            .collect();
        let pick = lawyer_pick(&seen, &money);
        if let LawyerPick::Hire(i) = pick {
            take_candidate(self.w, self.gi, cands[i], "t1b");
            return 2;
        }
        if let LawyerPick::GainMoney(demand) = pick {
            let init = move |n: &mut GoalNode| n.data[..4].copy_from_slice(&demand.to_le_bytes());
            if make_child(tree, node, 1, &init, self) == 1 {
                node.expanded = true;
                return 1;
            }
        }
        if self.h8.law {
            node.expanded = true;
            return 2;
        }
        self.h8.law = true;
        let mut cells = office_tiles(self.w, self.gi, Office::Law);
        if gcount(&cells) < 1 {
            return 0;
        }
        let areas = crate::gang_ai_recruit::recruit_block_orders(self.w, self.gi, &mut cells);
        self.push_recruit_orders(node, areas);
        node.expanded = true;
        2
    }
}
