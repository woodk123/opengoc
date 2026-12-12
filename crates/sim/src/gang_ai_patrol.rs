// SPDX-License-Identifier: GPL-3.0-or-later
//! `GangPlan_patrol_orders` 0x675A30 (docs/systems/gang_ai.md "Patrol orders"): patrol orders (type 14, manpower
//! 2) over a block grid, at most `n` blocks each, used by Attack Robbery (54), Attack Protection (56, strategy 2)
//! and Stop Winner (59). Verified against the emulator (tools/electcase.py patrol, test `patrol_orders_golden`).

use crate::plans::{gbit, gclear, gcount, grid, gset};
use formats::save::objects::BitGrid;

/// Order type patrol.
pub const PATROL: u8 = 14;
/// Manpower written over the crimes-table value (`+0x15` = 2).
pub const PATROL_MEN: u8 = 2;

/// 0x675870 (`src`, order `area`, n): the first set cell of `src` (x outer, y inner) moves to `area` (n -= 1); then
/// the ring walk 0x60AD60 around **(x + 1, y + 1)** (the scan's counters after the find, not the cell itself) with
/// callback 0x675930: a position with x > 0 (**column 0 is never taken by the walk**: `jle` on x), x < w, 0 <= y < h:
/// stop when n <= 0, else a set `src` cell moves to `area` (n -= 1). Without a set cell the walk starts at (w, h)
/// and takes nothing (not reached from 0x675A30).
///
/// Bug GA23: the `x <= 0` test; `fix_ga23` takes column 0 too.
pub fn patrol_fill(src: &mut BitGrid, area: &mut BitGrid, n: i32, fix_ga23: bool) {
    let (w, h) = (src.w as i32, src.h as i32);
    let mut n = n;
    let mut c = (w, h);
    'scan: for x in 0..w {
        for y in 0..h {
            if gbit(src, x, y) {
                gclear(src, x, y);
                gset(area, x, y);
                n -= 1;
                c = (x + 1, y + 1);
                break 'scan;
            }
        }
    }
    crate::territory::ring_walk(c.0, c.1, w, h, |x, y| {
        if (if fix_ga23 { x < 0 } else { x <= 0 }) || x >= w || y < 0 || y >= h {
            return true;
        }
        if n <= 0 {
            return false;
        }
        if gbit(src, x, y) {
            n -= 1;
            gclear(src, x, y);
            gset(area, x, y);
        }
        true
    });
}

/// `GangPlan_patrol_orders` 0x675A30 (this = node; `grid`, list, `n`): on a copy of `grid`, while it has cells: a
/// new order (0x6751F0 type 14, so `+0x54` = the node's priority at that moment), its area `+0x2C` the size of the
/// grid, manpower `+0x15` = 2, serial `+0x0A` from global 0x79D59C, filled by [`patrol_fill`]; an order with no cell
/// would be deleted (cannot happen: the first cell is always taken), else appended to the planning list unless
/// already there. Returns the areas in order. No RNG. As the original (bug GA23 kept): [`patrol_orders_opt`].
pub fn patrol_orders(g: &BitGrid, n: i32) -> Vec<BitGrid> {
    patrol_orders_opt(g, n, false)
}

/// [`patrol_orders`] with the fix option for bug GA23 (docs/BUGS.md).
pub fn patrol_orders_opt(g: &BitGrid, n: i32, fix_ga23: bool) -> Vec<BitGrid> {
    let mut src = g.clone();
    let mut out = Vec::new();
    while gcount(&src) >= 1 {
        let mut area = grid(src.w, src.h);
        patrol_fill(&mut src, &mut area, n, fix_ga23);
        if gcount(&area) < 1 {
            break;
        }
        out.push(area);
    }
    out
}

/// Attack Robbery (54, 0x73C200; this = node, arg = the planning list) without the World: node `+0x40` −= 1 (an int
/// decrement, **not restored**: every run lowers it again), then [`patrol_orders`] over `intel` (the intel grid of the
/// target t = node byte `+0x08`, gang `+0x5A8 + 0x94 t`), 8 blocks each; then the Rob Business candidates 0x6911E0
/// (tile positions) set as blocks (`x / 5`, `y / 5`) of a `bw × bh` grid and, when there is any candidate, patrol
/// orders over it, 10 blocks each. Result 2. Returns the order areas in list order (all type 14, manpower 2, `+0x54`
/// = the lowered priority). Emulator golden 6 cases (tools/robcase.py, test `attack_robbery_golden`).
pub fn attack_robbery(intel: &BitGrid, cands: &[(i32, i32)], bw: u32, bh: u32) -> Vec<BitGrid> {
    attack_robbery_with(intel, cands, bw, bh, false)
}

/// [`attack_robbery`] with the GA23 fix option ([`patrol_orders_opt`]).
pub fn attack_robbery_with(intel: &BitGrid, cands: &[(i32, i32)], bw: u32, bh: u32, fix_ga23: bool) -> Vec<BitGrid> {
    let mut out = patrol_orders_opt(intel, 8, fix_ga23);
    if !cands.is_empty() {
        let mut g = grid(bw, bh);
        for &(x, y) in cands {
            gset(&mut g, x / 5, y / 5);
        }
        out.extend(patrol_orders_opt(&g, 10, fix_ga23));
    }
    out
}

/// [`attack_robbery`] on the World: the intel record of the target (`h3.intel[t]`, an empty one when there is none),
/// the candidates of `gang_ai_handlers7::rob_candidates_world` (their street tests draw), the city's block size.
pub fn attack_robbery_world(h: &mut crate::gang_ai_turn::WorldHandlers<'_>, node: &mut crate::gang_ai_tree::GoalNode) -> u8 {
    node.priority = node.priority.wrapping_sub(1);
    let t = usize::from(node.data[0]);
    let intel = h.h3.intel.get(t).map(|r| r.grid.clone()).unwrap_or_else(|| h.w.rule_size().block_grid());
    let cands: Vec<(i32, i32)> = crate::gang_ai_handlers7::rob_candidates_world(h.w, h.gi, h.fixes.ga16)
        .iter()
        .map(|c| (i32::from(c.pos.0), i32::from(c.pos.1)))
        .collect();
    let (bw, bh) = (h.w.game.city.blocks_w, h.w.game.city.blocks_h);
    for area in attack_robbery_with(&intel, &cands, bw, bh, h.fixes.ga23) {
        h.push_block_order(crate::gang_ai_turn::AiOrder {
            node: node.id as i32,
            kind: PATROL,
            men: PATROL_MEN,
            bonus: node.priority,
            pos: crate::path::NONE,
            area: Some(area),
            serial: [0; 2],
        });
    }
    2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_zero_one_per_order() {
        let mut g = grid(40, 32);
        for y in 0..5 {
            gset(&mut g, 0, y);
        }
        let o = patrol_orders(&g, 8);
        assert_eq!(o.len(), 5);
        assert!(o.iter().all(|a| gcount(a) == 1));
        assert_eq!(patrol_orders_opt(&g, 8, true).len(), 1);
    }
}
