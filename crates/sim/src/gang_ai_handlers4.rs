// SPDX-License-Identifier: GPL-3.0-or-later
//! Goal-tree handlers Attack IBusiness (55, 0x73C3B0) and Attack LBusiness (57, 0x73DEE0)
//! (docs/systems/gang_ai_handlers4.md), written against [`Handlers`] so the emulator oracle (tools/handlers4case.py)
//! can run them with a stubbed Obtain Info child.

use crate::gang_ai_goals::{attack_strategies, AttackKind};
use crate::gang_ai_officials::add_child;
use crate::gang_ai_tree::{expand, subtree_has, GoalNode, GoalTree, Handlers};
use crate::rng::GameRng;

pub const ATTACK_IBUSINESS: u8 = 55;
pub const ATTACK_LBUSINESS: u8 = 57;
pub const OBTAIN_INFO: u8 = 29;

/// A tile of the intel list: position bytes `+0x04/+0x05`, the anchor 0x5C4610 of that position, and the
/// controller vt `+0xA8` (tag, position `+0x3E/+0x3F`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BizTile {
    pub pos: (u16, u16),
    pub anchor: (u16, u16),
    pub controller: Option<(u32, (u16, u16))>,
}

/// An entry of the target's intel list (55: illegal businesses, gang `+0x5B8 + 0x94 t`; 57: legal ones,
/// `+0x5D8 + 0x94 t`): the business, and for 55 the tile linked to it (`+0x56/+0x58`, 0x664D50) when it is kind 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BizIntel {
    pub tile: BizTile,
    pub linked: Option<BizTile>,
}

/// An order of 55 / 57: a typed order at a place (`+0x18/+0x1A`, kill: `+0x20` = the controller), or block orders
/// 12 (explore, 0x6753B0) over the blocks (x / 5, y / 5) of the listed businesses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BizOrder {
    At { kind: u8, x: u16, y: u16, target: Option<u32> },
    Explore(Vec<(u8, u8)>),
    /// Strategy 4: 55 bomb (25) / 57 torch (28) at a picked building, order flags `+0x10 |= 4` (the repeat flag
    /// `plans::flag::REPEAT`, copied into the plan by `Lieutenant_add_plan`; run 34 U emulator golden).
    Picked { kind: u8, x: u16, y: u16 },
}

/// Strategy 4's candidates of one block (bx, by): the inner 3 × 3 tiles (x offset 1..3 outer, y offset 1..3 inner)
/// of kind 3 or 9 (vt `+0x20`) that are no linked part (vt `+0x11C` = 0) and that no gang hood controls (vt `+0x68`
/// `Tile_controller_gang` 0x61FC30 = 0xF), as positions.
pub type BlockCandidates<'a> = &'a dyn Fn(i32, i32) -> Vec<(u16, u16)>;

/// Strategy 4 met without a candidate source (`attack_business(.., None, ..)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unported;

/// 55 (`kind` = 55) / 57 (not re-run). With a non-empty intel list: the strategies of
/// [`attack_strategies`] (one pass, two at War; draws), each pass setting `+0x44` = 1; the order counter is **shared
/// by both passes** and tested after each business (do-while: the first business of a pass is always taken):
/// - 0 torch (28) each business (55: and its linked kind-3 tile), while < 27 orders;
/// - 1 kill (26) the controller of each business (55: and of its linked tile), while < 18;
/// - 2 explore (block orders 12) the blocks of the businesses (no count);
/// - 3 raid (21): 55 the business and the anchor of its linked tile, 57 the anchor of the business, while < 27;
/// - 4 the blocks (x / 5, y / 5) of the businesses (taken do-while, stopping once the shared counter is >= 27),
///   then the candidates ([`BlockCandidates`]) of those blocks (x outer, y inner) in one list; up to 27 times
///   (a counter of its own; the shared counter is not raised) `rand() % n` picks one, removes it and gives an order
///   55 bomb (25) / **57 torch (28)** with flag 4 ([`BizOrder::Picked`]). No candidates: no draw. Without
///   `cands`: `Err(Unported)`.
///
/// Verified with non-empty lists (all five strategies, the shared counter, strategy 4's picks and draws): emulator
/// 28 / 28, `tools/electcase.py biz`, test `attack_business_golden`.
///
/// Then, unless the node's own subtree has an Obtain Info (29) (0x677970; not the tree presence byte), with fewer than 3 intel entries an Obtain Info child (`+0x08` =
/// t | 0x40): 1 → kept, `+0x44` = 1; 2 → `+0x44` = 1, deleted; 0 → deleted. End: children → `+0x44` = 1, result 1;
/// else 2 when `+0x44`, else 0.
pub fn attack_business(
    kind: u8,
    tree: &mut GoalTree,
    node: &mut GoalNode,
    stance: u8,
    list: &[BizIntel],
    rng: &mut GameRng,
    fix_ga4: bool,
    cands: Option<BlockCandidates>,
    h: &mut dyn Handlers,
) -> Result<(u8, Vec<BizOrder>), Unported> {
    let ib = kind == ATTACK_IBUSINESS;
    let mut orders = vec![];
    let mut count = 0;
    if !list.is_empty() {
        for s in attack_strategies(AttackKind::Business, stance, rng, fix_ga4) {
            let at = |kind, (x, y): (u16, u16), target| BizOrder::At { kind, x, y, target };
            let limit = match s {
                0 | 3 => 27,
                1 => 18,
                _ => 0,
            };
            match s {
                0 | 1 | 3 => {
                    for b in list {
                        match s {
                            0 => {
                                orders.push(at(28, b.tile.pos, None));
                                count += 1;
                                if let (true, Some(l)) = (ib, b.linked) {
                                    orders.push(at(28, l.pos, None));
                                    count += 1;
                                }
                            }
                            1 => {
                                let linked = if ib { b.linked.and_then(|l| l.controller) } else { None };
                                for (tag, p) in b.tile.controller.into_iter().chain(linked) {
                                    orders.push(at(26, (u16::from(p.0), u16::from(p.1)), Some(tag)));
                                    count += 1;
                                }
                            }
                            _ => {
                                if ib {
                                    orders.push(at(21, b.tile.pos, None));
                                    count += 1;
                                    if let Some(l) = b.linked {
                                        orders.push(BizOrder::At { kind: 21, x: l.anchor.0, y: l.anchor.1, target: None });
                                        count += 1;
                                    }
                                } else {
                                    let a = b.tile.anchor;
                                    orders.push(BizOrder::At { kind: 21, x: a.0, y: a.1, target: None });
                                    count += 1;
                                }
                            }
                        }
                        if count >= limit {
                            break;
                        }
                    }
                }
                2 => {
                    let mut blocks: Vec<(u8, u8)> = vec![];
                    for b in list {
                        // block coordinates (< 256 blocks a side)
                        let k = ((b.tile.pos.0 / 5) as u8, (b.tile.pos.1 / 5) as u8);
                        if !blocks.contains(&k) {
                            blocks.push(k);
                        }
                    }
                    orders.push(BizOrder::Explore(blocks));
                }
                4 => {
                    let Some(cands) = cands else { return Err(Unported) };
                    let mut blocks: Vec<(u8, u8)> = vec![];
                    for b in list {
                        // block coordinates (< 256 blocks a side)
                        let k = ((b.tile.pos.0 / 5) as u8, (b.tile.pos.1 / 5) as u8);
                        if !blocks.contains(&k) {
                            blocks.push(k);
                        }
                        if count >= 27 {
                            break;
                        }
                    }
                    blocks.sort();
                    let mut pool: Vec<(u16, u16)> = vec![];
                    for (bx, by) in blocks {
                        for c in cands(i32::from(bx), i32::from(by)) {
                            if !pool.contains(&c) {
                                pool.push(c);
                            }
                        }
                    }
                    let kind = if ib { 25 } else { 28 };
                    let mut left = 27;
                    while !pool.is_empty() && left > 0 {
                        let i = rng.below(pool.len() as i32) as usize;
                        let (x, y) = pool.remove(i);
                        orders.push(BizOrder::Picked { kind, x, y });
                        left -= 1;
                    }
                }
                _ => return Err(Unported),
            }
            node.expanded = true;
        }
    }
    // the original appends each order to the planning list as it makes it, before the child below
    h.biz_orders(node, &mut orders);
    if !subtree_has(node, OBTAIN_INFO) && list.len() < 3 {
        let mut n = tree.new_node(OBTAIN_INFO);
        n.data[0] = node.data[0] | 0x40;
        h.swap_rng(rng);
        let r = expand(tree, &mut n, h);
        h.swap_rng(rng);
        match r {
            1 => {
                add_child(tree, node, n);
                node.expanded = true;
            }
            2 => {
                node.expanded = true;
                tree.delete(n);
            }
            _ => tree.delete(n),
        }
    }
    if !node.children.is_empty() {
        node.expanded = true;
        return Ok((1, orders));
    }
    Ok((if node.expanded { 2 } else { 0 }, orders))
}

// ---------------------------------------------------------------------------------------------------------------
// Attack Protection (56, 0x73D500) - code-read (docs/systems/gang_intel.md)

pub const ATTACK_PROTECTION: u8 = 56;

/// What 56 reads besides the tree: the stance towards the target t (gang `+0x4BB + t`), our temper `+0x4BA`, the
/// intel record on t (gang `+0x5A4 + 0x94 t`: grid `+0x04`, list `+0x74`) and `BitGrid_count` of the target's
/// territory `+0x54C` (`Game_gang_by_index(t)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtectionInput {
    pub stance: u8,
    pub temper: u8,
    pub grid: formats::save::objects::BitGrid,
    pub target_blocks: i32,
}

/// An order of 56.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtectionOrder {
    /// Strategy 0: smash up (27) / torch (28) / bomb (25) by temper 0 / 1 / 2 at a snapped place.
    Smash { kind: u8, pos: crate::behaviour::Pos },
    /// Strategy 1: raid (21) at `Tile_anchor` 0x5C4610 of a picked `+0x74` building.
    Raid { x: i16, y: i16 },
    /// Strategy 2: `GangPlan_patrol_orders` 0x675A30 over the intel grid, 8 blocks each, node `+0x40` − 1 around
    /// the call (`crate::gang_ai_patrol`).
    Patrols,
    /// Strategy 3: `GangPlan_block_orders` 0x6753B0 kind 18 (extort) on the intel grid scaled to 200 × 160 tiles
    /// (0x4124E0 / 0x412BE0).
    Extort,
}

/// Attack Protection 0x73D500 (target t = node `+0x08`). Passes: 2 at War (stance 4), else 1; the first pass draws
/// the strategy ([`attack_strategies`] with `AttackKind::Protection`, GA4), the second takes the first − 1 (0 → 1).
/// Strategies 1 / 2 / 3 set `+0x44` = 1, strategy 0 does not (its case leaves through `break`).
/// - 0: a copy of the intel grid; while it has cells: an order (27 / 28 / 25 by `temper` 0 / 1 / 2; another temper
///   reuses a stale pointer: no order here; not reachable, run 49 c3: temper `+0x4BA` is 0..2 in every table row
///   and is 0 for all 72 gangs of the shipped saves, scenarios and tutorials) at a random cell (0x414140, one
///   draw), the blocks within ±5 cleared (0x413090), the place × 5 (block → tile) and snapped (0x60DCC0, `snap`).
///   **Does not set `+0x44`.**
/// - 1: up to 27 times while `owned` (the record's list `+0x74`, **changed in place**) is not empty: `rand() % n`
///   picks one, it is removed, raid (21) at its anchor (`anchor`).
/// - 2: patrols ([`ProtectionOrder::Patrols`]); 3: extortion block orders 18 ([`ProtectionOrder::Extort`]).
///
/// Then, unless the node's own subtree has an Obtain Info (29, 0x677970), when `BitGrid_count(intel grid)` <
/// `target_blocks / 3`: an Obtain Info child (`+0x08` = t | 0x40) expanded: 1 → kept, `+0x44` = 1; 2 → `+0x44` = 1,
/// deleted; 0 → deleted. End: children → `+0x44` = 1, 1; else 2 when `+0x44`, else 0. Strategies 0..3: emulator
/// goldens (tests/attack_business_golden.rs, tools/electcase.py `protection` / `smash`, empty target territory);
/// the Obtain Info tail: emulator goldens (run 50 c, tools/protinfocase.py, tests/run50c_protection_info.rs: both sides
/// of the bound, child results 0 / 1 / 2, the tree byte of 29, an expanded node, the strategy draws).
#[allow(clippy::too_many_arguments)]
pub fn attack_protection(
    tree: &mut GoalTree,
    node: &mut GoalNode,
    inp: &ProtectionInput,
    owned: &mut Vec<(u16, u16)>,
    rng: &mut GameRng,
    fix_ga4: bool,
    anchor: &dyn Fn(i32, i32) -> (i32, i32),
    snap: &mut dyn FnMut(&mut GameRng, &mut crate::behaviour::Pos),
    h: &mut dyn Handlers,
) -> (u8, Vec<ProtectionOrder>) {
    let orders = protection_orders(node, inp, owned, rng, fix_ga4, anchor, snap);
    (protection_finish(tree, node, inp, h), orders)
}

/// The strategy passes of [`attack_protection`] (no tree change but `+0x44`).
pub fn protection_orders(
    node: &mut GoalNode,
    inp: &ProtectionInput,
    owned: &mut Vec<(u16, u16)>,
    rng: &mut GameRng,
    fix_ga4: bool,
    anchor: &dyn Fn(i32, i32) -> (i32, i32),
    snap: &mut dyn FnMut(&mut GameRng, &mut crate::behaviour::Pos),
) -> Vec<ProtectionOrder> {
    use crate::gang_ai_goals::AttackKind;
    let mut orders = vec![];
    for s in attack_strategies(AttackKind::Protection, inp.stance, rng, fix_ga4) {
        match s {
            0 => {
                let mut g = inp.grid.clone();
                let kind = crate::gang_ai_goals::PROTECTION_SMASH_BY_TEMPER.get(usize::from(inp.temper)).copied();
                while crate::plans::gcount(&g) > 0 {
                    let mut p = crate::behaviour::Pos { x: 0, y: 0, sx: 0x30, sy: 0x30 };
                    if let Some((x, y)) = crate::gang_ai_handlers9::grid_random_cell(&g, rng) {
                        p.x = x as i16;
                        p.y = y as i16;
                    }
                    let (cx, cy) = (i32::from(p.x), i32::from(p.y));
                    for xx in cx - 5..=cx + 5 {
                        for yy in cy - 5..=cy + 5 {
                            crate::plans::gclear(&mut g, xx, yy);
                        }
                    }
                    p.x *= 5;
                    p.y *= 5;
                    snap(rng, &mut p);
                    if let Some(kind) = kind {
                        orders.push(ProtectionOrder::Smash { kind, pos: p });
                    }
                }
            }
            1 => {
                let mut left = 27;
                while !owned.is_empty() && left > 0 {
                    let i = rng.below(owned.len() as i32) as usize;
                    let (x, y) = owned.remove(i);
                    let (ax, ay) = anchor(i32::from(x), i32::from(y));
                    orders.push(ProtectionOrder::Raid { x: ax as i16, y: ay as i16 });
                    left -= 1;
                }
                node.expanded = true;
            }
            2 => {
                orders.push(ProtectionOrder::Patrols);
                node.expanded = true;
            }
            _ => {
                orders.push(ProtectionOrder::Extort);
                node.expanded = true;
            }
        }
    }
    orders
}

/// The Obtain Info child and the result of [`attack_protection`].
pub fn protection_finish(tree: &mut GoalTree, node: &mut GoalNode, inp: &ProtectionInput, h: &mut dyn Handlers) -> u8 {
    if !subtree_has(node, OBTAIN_INFO) && crate::plans::gcount(&inp.grid) < inp.target_blocks / 3 {
        let mut n = tree.new_node(OBTAIN_INFO);
        n.data[0] = node.data[0] | 0x40;
        match expand(tree, &mut n, h) {
            1 => {
                add_child(tree, node, n);
                node.expanded = true;
            }
            2 => {
                node.expanded = true;
                tree.delete(n);
            }
            _ => tree.delete(n),
        }
    }
    if !node.children.is_empty() {
        node.expanded = true;
        return 1;
    }
    if node.expanded {
        2
    } else {
        0
    }
}

/// Attack Protection (56) on the World: input from `h3.intel[t]` (t >= 4 or no records: an empty record;
/// t >= 4 is not reachable, as for 55 / 57: the target byte comes from Attack Enemy (26), run 49 c), the target's territory `+0x54C`, our temper (`personality[6]`); the list `+0x74` is taken from
/// and put back into `h3.intel[t]` (picked entries removed, as the original). `Tile_anchor` as
/// `gang_intel::tile_anchor_own` (of the listed tile's bytes); the snap 0x60DCC0 as Racket Upkeep (`gang_ai_handlers9::snap_uncontrolled` with
/// `pos_random_near`). Orders: smash / raid at their places (manpower from the crimes table), extortion block
/// orders 18 (manpower 1); patrols through `gang_ai_patrol::patrol_orders` 0x675A30 (priority - 1, manpower 2).
pub fn attack_protection_world(h: &mut crate::gang_ai_turn::WorldHandlers<'_>, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
    let t = usize::from(node.data[0]);
    let gi = h.gi;
    let rec = if t < 4 { h.h3.intel.get(t).cloned() } else { None }.unwrap_or_default();
    let mut owned = rec.owned.clone();
    let inp = {
        let w: &crate::world::World = h.w;
        let gd = crate::week::gang_data(w, gi);
        let target_blocks = if t < w.gang_bytes() && t < w.gangs.len() { crate::plans::gcount(crate::week::territory_grid(crate::week::gang_data(w, t))) } else { 0 };
        ProtectionInput { stance: if t < w.gang_bytes() { gd.stance[t] } else { 0 }, temper: gd.personality[6], grid: rec.grid.clone(), target_blocks }
    };
    let mut rng = h.w.rng;
    let orders = {
        let w: &crate::world::World = h.w;
        // 0x73D500: `x = tile+4; y = tile+5; Tile_anchor` of the listed tile (the list names the tile)
        let anchor = |x: i32, y: i32| crate::gang_intel::tile_anchor_own(w, x, y);
        let wi = crate::gang_intel::WorldIntel::new(w);
        let map = w.place_map_shared();
        let streets = crate::gang_ai_recruit::Streets(&map);
        // 0x60B040's result is the found tile's `Tile_anchor` 0x5C4610 (a linked kind-3 / 9 part: its anchor tile; run
        // 34 J, emulator Week 25.011 smash-up places; it was (-1, -1) here)
        let k8 = crate::population_week::Kind8Anchors::new(w);
        let near_anchor = |x: i32, y: i32| crate::gang_ai_handlers7::world_anchor(w, &k8, x, y);
        // vt +0x68 of the snap's tile with the buildings' own anchors (run 34 J)
        let gang_ctrl = |x: i32, y: i32| wi.gang_ctrl_anchored(&k8, x, y);
        let mut near = |rng: &mut GameRng, p: &mut crate::behaviour::Pos, r: i32| {
            crate::gang_ai_handlers7::pos_random_near(rng, &streets, &near_anchor, p, r);
        };
        let mut snap = |rng: &mut GameRng, p: &mut crate::behaviour::Pos| {
            crate::gang_ai_handlers9::snap_uncontrolled(p, rng, &mut near, &gang_ctrl);
        };
        protection_orders(node, &inp, &mut owned, &mut rng, h.fixes.ga4, &anchor, &mut snap)
    };
    h.w.rng = rng;
    if let Some(r) = h.h3.intel.get_mut(t).filter(|_| t < 4) {
        r.owned = owned;
    }
    let bonus = node.priority;
    for o in orders {
        let (kind, pos) = match o {
            ProtectionOrder::Smash { kind, pos } => (kind, pos),
            ProtectionOrder::Raid { x, y } => (21, crate::behaviour::Pos { x, y, ..crate::path::NONE }),
            ProtectionOrder::Patrols => {
                // 0x73DC5A: node +0x40 - 1 around GangPlan_patrol_orders 0x675A30 (intel grid, 8 blocks per order)
                for area in crate::gang_ai_patrol::patrol_orders_opt(&rec.grid, 8, h.fixes.ga23) {
                    let (kind, men) = (crate::gang_ai_patrol::PATROL, crate::gang_ai_patrol::PATROL_MEN);
                    h.push_block_order(crate::gang_ai_turn::AiOrder { node: node.id as i32, kind, men, bonus: bonus - 1, pos: crate::path::NONE, area: Some(area), serial: [0; 2] });
                }
                continue;
            }
            ProtectionOrder::Extort => {
                // exe hard-codes the size: 0x73DC91 `push 0xA0; push 0xC8; call BitGrid_alloc` (run 80 h)
                let mut g = h.w.rule_size().tile_grid();
                crate::plans::gscale(&mut g, &rec.grid);
                let id = node.id as i32;
                let b = crate::gang_ai_handlers7::block_orders_world(h.w, gi, 18, g);
                h.push_block_orders(b, |area| crate::gang_ai_turn::AiOrder { node: id, kind: 18, men: 1, bonus, pos: crate::path::NONE, area: Some(area), serial: [0; 2] });
                continue;
            }
        };
        let men = h.w.tables.crimes.get(usize::from(kind)).map_or(0, |c| c.manpower as u8);
        h.push_order(crate::gang_ai_turn::AiOrder { node: node.id as i32, kind, men, bonus, pos, area: None, serial: [0; 2] });
    }
    protection_finish(tree, node, &inp, h)
}
