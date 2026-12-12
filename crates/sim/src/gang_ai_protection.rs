// SPDX-License-Identifier: GPL-3.0-or-later
//! Goal handlers Protection (18, 0x694DE0) with its fresh children Collect Protection (7, 0x694CF0) and Increase
//! Protection (8, 0x694A70), and Dump Assets (19, 0x691DD0) with its children Sell Empty Land (21, 0x691C20),
//! Sell Business (13, 0x6918C0), Close Business (5, 0x691B70) and Sack People (20, 0x6918B0) (the last two are
//! stubs returning 0). docs/systems/gang_ai.md "Money"; helper run20n.
//!
//! - **Protection** 18: a node 7 and a node 8 (ctor 0x674590 with parent 0) are each made, expanded
//!   (`GangTreeNode_expand` 0x6773F0) and deleted at once; 0 when both returned 0, else `+0x44` = 1 and 2.
//! - **Collect Protection** 7: a block grid (`Map_width_blocks` × `Map_height_blocks`) filled by the spiral walk
//!   0x60AD60 from the HQ block (`+0x2D0 / 5`, `+0x2D2 / 5`) with callback 0x690E80: every block x < 40, y < 32
//!   set in the gang's territory `+0x54C` (the callback always returns 1, so the whole map is walked), then
//!   `GangPlan_block_orders` 0x6753B0(grid, 7); `+0x44` = 1, result 2 (also with no block).
//! - **Increase Protection** 8: per block (x outer, y inner), over pointer slots 6..8, 11..13, 16..18 (the inner
//!   3 × 3, centre included): tiles of kind 1..10 owned by us (vt `+0x60`) with a controller (vt `+0xA8`) count, and
//!   the controller's `Actor_attitude` 0x5A4400 towards us is summed; with a count the level
//!   ([`crate::gang_ai_goals::protection_level`]) goes to block byte `+0x79 + g` and every tile of slots 5..8,
//!   10..13, 15..18 (rows `x % 5` 1..3, columns `y % 5` **0..3**: the decompile's 4 × 3 loop from `+0x14`) of kind
//!   3 or 9 whose controller has type byte 0x0F and whose owner (vt `+0xB0`) is our gang object gets vt `+0x138`
//!   = record PR × level × 50 / 100 into `+0x4E` (a linked part forwards every one of these slots to its anchor).
//!   Result `+0x44 ? 2 : 0` (0 on a fresh node).
//! - **Dump Assets** 19: for the row of table 0x7BAF28 by `+0x4B6` ([`crate::gang_ai_goals::DUMP_ASSETS_CHILDREN`])
//!   each type not in the tree gets a child: 1 → kept, 2 → deleted, both count as "something done"; 0 → deleted.
//!   Something done or children (`+0x45`) → `+0x44` = 1, result 1; else 0.
//! - **Sell Empty Land** 21: every tile (x outer 0..5 bw, y inner 0..5 bh) of kind 1, closed (vt `+0xDC`, on sale)
//!   and controlled by us (vt `+0x58`); the one in the block with the lowest land value `+0x68` (0x691B80, the first on
//!   a tie) is sold (`Gang_sell_property` 0x6D8E60); `+0x44` = 1, 2. None → 0.
//! - **Sell Business** 13: the legal businesses of `+0x1DC` whose record has CC × 100 / NP < 110 (`+0x58`, `+0x64`)
//!   and that are not the front of the kind-2 tile at their block centre (its `+0x56 / +0x58` = their position) are
//!   listed, sorted by `List_sort` 0x4FA550 with 0x691840 (profit group `+0x34`, draws), and each whose weekly
//!   result (vt `+0x15C` = i16 `+0x56`) is negative is sold; `+0x44` = 1, 2. An empty list → 0. (The decompiler
//!   drops the sale loop as unreachable; read from the disassembly 0x691A9D..0x691B4C.)

use crate::gang_ai_tree::{expand, make_child, GoalNode, GoalTree};
use crate::gang_ai_turn::{AiOrder, WorldHandlers};
use crate::world::{ObjId, World};
use formats::save::city::TileBody;

/// Collect Protection.
pub const COLLECT_PROTECTION: u8 = 7;
/// Increase Protection.
pub const INCREASE_PROTECTION: u8 = 8;
/// Protection.
pub const PROTECTION: u8 = 18;
/// Dump Assets.
pub const DUMP_ASSETS: u8 = 19;
/// Sell Empty Land.
pub const SELL_EMPTY_LAND: u8 = 21;
/// Sell Business.
pub const SELL_BUSINESS: u8 = 13;

/// The handlers of this module by node type (7, 8, 13, 18, 19, 21; 5 and 20 are stubs: 0).
pub fn run(h: &mut WorldHandlers<'_>, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
    match node.kind {
        COLLECT_PROTECTION => collect_protection(h, node),
        INCREASE_PROTECTION => increase_protection(h.w, h.gi, node),
        PROTECTION => protection(h, tree, node),
        DUMP_ASSETS => dump_assets(h, tree, node),
        SELL_EMPTY_LAND => sell_empty_land(h.w, h.gi, node),
        SELL_BUSINESS => sell_business(h.w, h.gi, node),
        _ => 0,
    }
}

/// Protection 0x694DE0.
pub fn protection(h: &mut WorldHandlers<'_>, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
    let mut n7 = tree.new_node(COLLECT_PROTECTION);
    let r7 = expand(tree, &mut n7, h);
    tree.delete(n7);
    let mut n8 = tree.new_node(INCREASE_PROTECTION);
    let r8 = expand(tree, &mut n8, h);
    tree.delete(n8);
    if r7 == 0 && r8 == 0 {
        return 0;
    }
    node.expanded = true;
    2
}

/// The block grid of Collect Protection: the gang's territory `+0x54C` cells with x < 40, y < 32 (callback 0x690E80;
/// run 82 f: the rule size's blocks, 40 × 32 unless a Fan large city).
pub fn collect_grid(w: &World, gi: usize) -> formats::save::objects::BitGrid {
    let (bw, bh) = (w.game.city.blocks_w, w.game.city.blocks_h);
    let mut g = crate::plans::grid(bw, bh);
    let t = crate::week::territory_grid(crate::week::gang_data(w, gi));
    let (rw, rh) = w.rule_size().blocks();
    for x in 0..(bw as i32).min(rw as i32) {
        for y in 0..(bh as i32).min(rh as i32) {
            if crate::plans::gbit(t, x, y) {
                crate::plans::gset(&mut g, x, y);
            }
        }
    }
    g
}

/// Collect Protection 0x694CF0: block orders 7 (manpower 1) over [`collect_grid`]; always 2.
pub fn collect_protection(h: &mut WorldHandlers<'_>, node: &mut GoalNode) -> u8 {
    let g = collect_grid(h.w, h.gi);
    let (id, bonus) = (node.id as i32, node.priority);
    let b = crate::gang_ai_handlers7::block_orders_world(h.w, h.gi, COLLECT_PROTECTION, g);
    h.push_block_orders(b, |area| AiOrder { node: id, kind: COLLECT_PROTECTION, men: 1, bonus, pos: crate::path::NONE, area: Some(area), serial: [0; 2] });
    node.expanded = true;
    2
}

/// The tile (block, file index) of pointer slot `s` of block `bi`, forwarded to its anchor for a linked part.
fn slot_tile(w: &World, bi: usize, s: usize) -> (usize, usize) {
    crate::tile_sale::virtual_tile(w, bi, crate::block_lots::tile_of(s))
}

/// Controller (`+0x2C`, vt `+0xA8`) and owner (`+0x30`, vt `+0xB0`) of an (already forwarded) tile.
fn links(w: &World, bi: usize, k: usize) -> (Option<ObjId>, Option<ObjId>) {
    w.tile_links
        .find(bi, k)
        .map_or((None, None), |l| (l.f_2c.obj(), l.f_30.obj()))
}

/// Byte `+0xF8` of a tile owner as 0x61FCA0 reads it (the owner is a gang object).
fn owner_gang_index(w: &World, id: ObjId) -> Option<u8> {
    match &w.obj(id).data {
        crate::world::ObjData::Gang(p) => Some(p.gang_index),
        _ => None,
    }
}

fn type_byte(w: &World, id: ObjId) -> u8 {
    w.obj(id).data.entity().map_or(0, |e| e.kind)
}

/// Increase Protection 0x694A70 for gang `gi`.
pub fn increase_protection(w: &mut World, gi: usize, node: &mut GoalNode) -> u8 {
    let gang = w.gangs[gi].boss;
    let g = crate::week::gang_data(w, gi).gang_index;
    let (bw, bh) = (w.game.city.blocks_w as usize, w.game.city.blocks_h as usize);
    let mut anchors = crate::tick::tile_virtuals::LazyAnchors::new(None);
    for bx in 0..bw {
        for by in 0..bh {
            let bi = by * bw + bx;
            let (mut sum, mut n) = (0i32, 0i32);
            for row in 1..4 {
                for col in 1..4 {
                    let (tb, tk) = slot_tile(w, bi, row * 5 + col);
                    let kind = w.game.city.blocks[tb].tiles[tk].base.b_7 as i8;
                    if !(1..=10).contains(&kind) {
                        continue;
                    }
                    // vt +0xA8 (0x694B43; a kind-6 / 7 / 8 part asks its anchor, run 27 C)
                    // slot row * 5 + col is the tile (row, col) of the block (block_lots::tile_of)
                    let ctrl = anchors.controller(w, (bx * 5 + row) as i16, (by * 5 + col) as i16);
                    let (_, owner) = links(w, tb, tk);
                    // vt +0x60 (Tile_owned_by_gang 0x61FCA0): kind 1..10 (checked) and the owner's gang index is g
                    if !owner.is_some_and(|o| owner_gang_index(w, o) == Some(g)) {
                        continue;
                    }
                    let Some(c) = ctrl else { continue };
                    n += 1;
                    sum += i32::from(crate::gang_assets::attitude(w, c, usize::from(g)));
                }
            }
            if n <= 0 {
                continue;
            }
            let level = crate::gang_ai_goals::protection_level(sum / n);
            if usize::from(g) < w.gang_bytes() {
                w.game.city.blocks[bi].v_79[usize::from(g)] = level;
            } else {
                // not reachable (run 47 V): the AI turn runs only for the game's gangs, indices 0..3; a larger
                // index would write past `+0x7C` in the original
            }
            for row in 1..4 {
                for col in 0..4 {
                    let (tb, tk) = slot_tile(w, bi, row * 5 + col);
                    let kind = w.game.city.blocks[tb].tiles[tk].base.b_7;
                    if kind != 3 && kind != 9 {
                        continue;
                    }
                    let (ctrl, owner) = links(w, tb, tk);
                    if !ctrl.is_some_and(|c| type_byte(w, c) == 0x0F) || owner != Some(gang) {
                        continue;
                    }
                    let ty = match &w.game.city.blocks[tb].tiles[tk].body {
                        TileBody::Kind3 { k3, .. } | TileBody::Kind9 { k3, .. } | TileBody::Kind5 { k3, .. } => k3.b_44,
                        _ => continue,
                    };
                    let pr = w.game.economy.businesses.get(usize::from(ty)).map_or(0, |r| r.protection as i16);
                    let v = crate::gang_ai_goals::protection_value(pr, level);
                    if let TileBody::Kind3 { k3, .. } | TileBody::Kind9 { k3, .. } | TileBody::Kind5 { k3, .. } =
                        &mut w.game.city.blocks[tb].tiles[tk].body
                    {
                        k3.w_4e = v as u16;
                    }
                }
            }
        }
    }
    if node.expanded {
        2
    } else {
        0
    }
}

/// Dump Assets 0x691DD0.
pub fn dump_assets(h: &mut WorldHandlers<'_>, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
    let row = usize::from(crate::week::gang_data(h.w, h.gi).personality[2]);
    let Some(kinds) = crate::gang_ai_goals::DUMP_ASSETS_CHILDREN.get(row).copied() else {
        // not reachable: `+0x4B6` > 3 would read past the table 0x7BAF28, but its only writer is Gang_ctor
        // 0x6CAB20 (from the 24 personality rows, all 0..3); the loader restores the saved byte (run 47 V2)
        return 0;
    };
    let mut any = false;
    for t in kinds {
        if tree.has(t) {
            continue;
        }
        if make_child(tree, node, t, &|_| {}, h) != 0 {
            any = true;
        }
    }
    if any || !node.children.is_empty() {
        node.expanded = true;
        return 1;
    }
    0
}

/// The kind-1 tiles of Sell Empty Land in scan order (x outer, y inner): closed (on sale) and controlled by gang `g`.
pub fn empty_land_for_sale(w: &World, g: u8) -> Vec<(usize, usize)> {
    let (bw, bh) = (w.game.city.blocks_w as i16 * 5, w.game.city.blocks_h as i16 * 5);
    let mut out = Vec::new();
    for x in 0..bw {
        for y in 0..bh {
            let Some((bi, k)) = crate::building_window::tile_index(w, x, y) else { continue };
            let t = &w.game.city.blocks[bi].tiles[k];
            let TileBody::Kind1 { building } = &t.body else { continue };
            if t.base.b_7 != 1 || building.bits_28 & 0x10 == 0 {
                continue;
            }
            if crate::tile_sale::controlled_by_gang(w, bi, k, g) {
                out.push((bi, k));
            }
        }
    }
    out
}

/// Sell Empty Land 0x691C20.
pub fn sell_empty_land(w: &mut World, gi: usize, node: &mut GoalNode) -> u8 {
    let g = crate::week::gang_data(w, gi).gang_index;
    let list = empty_land_for_sale(w, g);
    let land = |(bi, _): (usize, usize)| w.game.city.blocks[bi].b_68;
    let mut best: Option<(usize, usize)> = None;
    for t in list {
        // 0x691B80(best, next) > 0 (best's block land value higher) → next
        if best.is_none_or(|b| land(b) > land(t)) {
            best = Some(t);
        }
    }
    let Some((bi, k)) = best else { return 0 };
    let gang = w.gangs[gi].boss;
    crate::tile_sale::gang_sell_property(w, gang, bi, k);
    node.expanded = true;
    2
}

/// The candidates of Sell Business in `+0x1DC` order (positions), before the sort.
pub fn businesses_to_sell(w: &World, gi: usize) -> Vec<[u16; 2]> {
    let mut out = Vec::new();
    for &[x, y] in &w.gangs[gi].tiles.tiles_1dc {
        let Some((bi, k)) = crate::building_window::tile_index(w, (x as i16), (y as i16)) else { continue };
        let ty = match &w.game.city.blocks[bi].tiles[k].body {
            TileBody::Kind3 { k3, .. } | TileBody::Kind9 { k3, .. } | TileBody::Kind5 { k3, .. } => k3.b_44,
            _ => continue,
        };
        let Some(r) = w.game.economy.businesses.get(usize::from(ty)) else { continue };
        let (cc, np) = (r.i_58[0] as i32, r.i_58[3] as i32);
        // NP 0 divides by zero in the original (0x6918C0); not reachable with the shipped economics: only record
        // 0x96 (Empty Land) has NP 0, and empty land is a kind-1 tile (no kind-3 / 5 / 9 tile of type 0x96 in any
        // shipped save; run 47 V2). Such a record is taken as not losing.
        if np == 0 || cc.wrapping_mul(100) / np >= 110 {
            continue;
        }
        let (cx, cy) = ((x - x % 5 + 2) as i16, (y - y % 5 + 2) as i16);
        let front = crate::building_window::tile_index(w, cx, cy).is_some_and(|(cb, ck)| {
            let t = &w.game.city.blocks[cb].tiles[ck];
            match &t.body {
                TileBody::Kind2 { k2, .. } => t.base.b_7 == 2 && k2.rec_56.a == u16::from(x) && k2.rec_56.b == u16::from(y),
                _ => false,
            }
        });
        if !front {
            out.push([x, y]);
        }
    }
    out
}

/// Sell Business 0x6918C0.
pub fn sell_business(w: &mut World, gi: usize, node: &mut GoalNode) -> u8 {
    let list = businesses_to_sell(w, gi);
    let group = |w: &World, p: [u16; 2]| -> i32 {
        crate::building_window::tile_index(w, (p[0] as i16), (p[1] as i16))
            .and_then(|(bi, k)| match &w.game.city.blocks[bi].tiles[k].body {
                TileBody::Kind3 { k3, .. } | TileBody::Kind9 { k3, .. } | TileBody::Kind5 { k3, .. } => Some(k3.b_44),
                _ => None,
            })
            .and_then(|t| w.game.economy.businesses.get(usize::from(t)))
            .map_or(0, |r| i32::from(r.profit_group))
    };
    let groups: Vec<(i32, [u16; 2])> = list.iter().map(|&p| (group(w, p), p)).collect();
    // 0x691840(a, b) = sign(group a − group b)
    let sorted = crate::succession::list_sort(groups, &mut |a: &(i32, [u16; 2]), b: &(i32, [u16; 2])| (a.0 - b.0).signum(), &mut w.rng);
    if sorted.is_empty() {
        return 0;
    }
    let gang = w.gangs[gi].boss;
    for (_, [x, y]) in sorted {
        let Some((bi, k)) = crate::building_window::tile_index(w, (x as i16), (y as i16)) else { continue };
        let result = match &w.game.city.blocks[bi].tiles[k].body {
            TileBody::Kind3 { k3, .. } | TileBody::Kind9 { k3, .. } | TileBody::Kind5 { k3, .. } => k3.w_56 as i16,
            _ => 0,
        };
        if result < 0 {
            crate::tile_sale::gang_sell_property(w, gang, bi, k);
        }
    }
    node.expanded = true;
    2
}
