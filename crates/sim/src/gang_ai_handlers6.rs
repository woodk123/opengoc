// SPDX-License-Identifier: GPL-3.0-or-later
//! Goal-tree handlers Set Up Illegal (6, 0x6937D0) and Buy Legal (3, 0x6958E0) (docs/systems/gang_ai_handlers6.md),
//! checked against the emulated original (tools/handlers6case.py) on a fabricated mini map with fabricated
//! candidate / place lists.
//!
//! The world queries (tile objects' virtuals, the candidate and place lists) go through [`SetUpWorld`] /
//! [`BuyLegalWorld`]; the economics and suitability tables through [`Econ`].

use crate::gang_ai_tree::{make_child_keep, GoalNode, GoalTree, Handlers};
use crate::rng::GameRng;
use crate::succession::list_sort;

pub const BUY_LEGAL: u8 = 3;
pub const SET_UP_ILLEGAL: u8 = 6;
pub const EXPAND_TERRITORY: u8 = 14;
pub const GAIN_MONEY: u8 = 1;
pub const NEW_HQ: u8 = 43;
/// The illegal type of a headquarters / hideaway (New HQ's only type).
pub const HQ_TYPE: u8 = 10;
/// The church business type: sorted before every other type by [`legal_type_cmp`].
pub const CHURCH: u8 = 0x8B;
/// What 0x6934A0 returns when no legal type qualifies (one past the 150 economics records).
pub const NO_LEGAL_TYPE: u8 = 150;

/// The fields of a legal economics record (game `+0x9E0`, stride 0x84) read here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegalRecord {
    /// `+0x40` Size (1 = fits on one lot).
    pub size: u8,
    /// `+0x6C` set-up cost (per land value: `cost × (land + 15) / 15`).
    pub setup_cost: i32,
    /// `+0x58` (CC, demand).
    pub demand: i32,
    /// `+0x64` (NP, supply).
    pub supply: i32,
    /// `+0x34` profit group.
    pub group: u8,
    /// `+0x70 + 2 g` (i16) != 0: the gang already runs this type.
    pub ours: bool,
}

impl Default for LegalRecord {
    fn default() -> Self {
        LegalRecord { size: 0, setup_cost: 0, demand: 0, supply: 1, group: 0, ours: false }
    }
}

/// An illegal economics record (game `+0xA2C`, stride 0x84) as the type sort reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IllegalRecord {
    /// `IllegalProfit_lookup` 0x4FB880 of the type.
    pub profit: i32,
    /// `+0x41`.
    pub group: u8,
    /// `+0x56 + 2 g` (i16) != 0.
    pub ours: bool,
}

/// The tables both handlers read.
#[derive(Debug, Clone, Default)]
pub struct Econ {
    /// Legal records by business type (types past the table would read other game memory, taken as
    /// [`LegalRecord::default`]; not reachable: the economy has 171 records (docs/formats/save_state.md, game
    /// `+0x998`) and every business type is a record index < 171; run 49 c4).
    pub legal: Vec<LegalRecord>,
    /// Suitability game `+0x25F8 + 15 × business type + illegal type` (rows past the table: zeros).
    pub suit: Vec<[u8; 15]>,
    /// Record 150 `+0x6C` (the empty-lot price base, `site_cost`).
    pub site_base: i32,
    /// Illegal records 0..9 (only 0 and 2..9 are tried).
    pub illegal: [IllegalRecord; 10],
    /// Gang `+0x4B5` (drive): subtracted from the profit group of types the gang already runs.
    pub drive: u8,
}

impl Econ {
    fn rec(&self, t: u8) -> LegalRecord {
        self.legal.get(usize::from(t)).copied().unwrap_or_default()
    }
    /// `suit[t][ty]`.
    pub fn suit(&self, t: u8, ty: u8) -> u8 {
        self.suit.get(usize::from(t)).map_or(0, |r| r[usize::from(ty) % 15])
    }
    fn hosts(&self, t: u8) -> bool {
        self.suit.get(usize::from(t)).is_some_and(|r| r.iter().any(|&v| v != 0))
    }
    /// `site_cost`: `((land + 15) × record 150 +0x6C) / 15` (C division).
    pub fn site_cost(&self, land: u8) -> i32 {
        (i32::from(land) + 15).wrapping_mul(self.site_base) / 15
    }
}

/// `LegalType_cmp` 0x6906E0(a, b) (this = the node): the church (0x8B) first; then profitable types (demand /
/// supply ≥ 1.0, as doubles) first; then types that can host an illegal business (a non-zero suitability row)
/// first; then the higher profit group (`+0x34`, minus the gang's drive for types it already runs) first. Never 0
/// for two different types (equal groups give 1).
pub fn legal_type_cmp(e: &Econ, a: u8, b: u8) -> i32 {
    if a == CHURCH && b != CHURCH {
        return -1;
    }
    if a != CHURCH && b == CHURCH {
        return 1;
    }
    let (ra, rb) = (e.rec(a), e.rec(b));
    // supply 0 gives inf / NaN here as in the original's x87 code: 0x6907F6 `FLD1; FCOMP ratio; TEST AH,0x41; JZ`
    // takes "< 1.0" only when C0 = C3 = 0, so inf and NaN (unordered: C0 = C2 = C3 = 1) count as profitable,
    // as `<` does here (run 48 C).
    let da = f64::from(ra.demand) / f64::from(ra.supply);
    let db = f64::from(rb.demand) / f64::from(rb.supply);
    let group = |r: LegalRecord| {
        let g = i32::from(r.group);
        if r.ours {
            g - i32::from(e.drive)
        } else {
            g
        }
    };
    let (ga, gb) = (group(ra), group(rb));
    let by_group = if ga <= gb { 1 } else { -1 };
    let (ua, ub) = (da < 1.0, db < 1.0);
    if ua && !ub {
        return 1;
    }
    if !ua && ub {
        return -1;
    }
    match (e.hosts(a), e.hosts(b)) {
        (false, true) => 1,
        (true, false) => -1,
        _ => by_group,
    }
}

/// `IllegalType_cmp` 0x693370(a, b) (this = the node): profitable types (`IllegalProfit_lookup` ≥ 1) first, then
/// the higher group (`+0x41`, minus the drive for types the gang already runs) first; equal groups give 1.
pub fn illegal_type_cmp(e: &Econ, a: u8, b: u8) -> i32 {
    let ra = e.illegal[usize::from(a) % 10];
    let rb = e.illegal[usize::from(b) % 10];
    let group = |r: IllegalRecord| {
        let g = i32::from(r.group);
        if r.ours {
            g - i32::from(e.drive)
        } else {
            g
        }
    };
    let by_group = if group(ra) <= group(rb) { 1 } else { -1 };
    match (ra.profit < 1, rb.profit < 1) {
        (true, false) => 1,
        (false, true) => -1,
        _ => by_group,
    }
}

/// A tile object the handlers look at (the World's key for it).
pub type TileRef = usize;

/// A candidate place of Set Up Illegal (12-byte record of 0x6923E0 / 0x692AE0): the block tile, the kind of deal
/// (0 none, 1 buy a building, 2 buy an empty lot, 3 set up on our own lot, 4 convert a business of ours; set by
/// the per-type filter 0x692140) and the tile chosen for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub tile: TileRef,
    pub kind: u8,
    pub chosen: TileRef,
}

/// An order made by these handlers: buy premises (6) or set up business (9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BizOrder {
    /// `+0x14`.
    pub kind: u8,
    /// `+0x18 / +0x1A`.
    pub pos: (u16, u16),
    /// `+0x4C` (set up: 3 new building on our lot, 2 convert).
    pub mode: u8,
    /// `+0x4D` (set up: the business type).
    pub ty: u8,
    /// `+0x4E / +0x50` (convert: the business converted).
    pub second: Option<(u16, u16)>,
}

impl BizOrder {
    fn buy(pos: (u16, u16)) -> Self {
        BizOrder { kind: 6, pos, mode: 0, ty: 0, second: None }
    }
}

/// What Set Up Illegal reads of the world.
pub trait SetUpWorld {
    fn rng(&mut self) -> &mut GameRng;
    /// Gang `+0x518` (the allowance).
    fn budget(&self) -> i32;
    fn set_budget(&mut self, v: i32);
    /// The planning list append (0x4B9D60).
    fn push_order(&mut self, o: BizOrder);
    fn econ(&self) -> Econ;
    /// Tile `+0x04 / +0x05`.
    fn tile_pos(&self, t: TileRef) -> (u16, u16);
    /// Block `+0x68 >> 4` of the tile's block.
    fn tile_land(&self, t: TileRef) -> u8;
    /// Virtual `+0x12C` (business type).
    fn tile_business(&self, t: TileRef) -> u8;
    /// Virtual `+0xE0(gang)` (asking price).
    fn tile_price(&mut self, t: TileRef) -> i32;
    /// Virtual `+0xD4(mode, type)` (set-up / conversion price).
    fn tile_setup_price(&mut self, t: TileRef, mode: u8, ty: u8) -> i32;
    /// Pass 1: 0x6923E0, pass 2: 0x692AE0 (records with kind 0, no chosen tile).
    fn places(&mut self, pass: u8) -> Vec<Place>;
    /// 0x692140(places, type): raises the kinds and sets the chosen tiles (kept from type to type).
    fn filter_places(&mut self, places: &mut [Place], ty: u8);
}

/// `Place_cmp_kind` 0x6904A0 (this = the node, `+0x08` = the type being tried): higher kind first; kinds 1 / 4
/// tie on the suitability of the chosen tile's business for the type, higher first; other ties 0.
fn place_cmp(e: &Econ, ty: u8, a: &(Place, u8), b: &(Place, u8)) -> i32 {
    if a.0.kind > b.0.kind {
        return -1;
    }
    if a.0.kind != b.0.kind {
        return 1;
    }
    if a.0.kind != 4 && a.0.kind != 1 {
        return 0;
    }
    let (sa, sb) = (e.suit(a.1, ty), e.suit(b.1, ty));
    if sb < sa {
        -1
    } else {
        i32::from(sa != sb)
    }
}

/// 0x6934A0(type, tile) (this = the node): the legal type set up on our own lot for illegal type `ty`: the legal
/// types with Size 1 and a non-zero suitability for `ty`, sorted by [`legal_type_cmp`] (list sort 0x698A30,
/// draws), the first whose `set-up cost × (land + 15) / 15` is within the budget; none within -> the last one
/// tried; none at all -> 150.
pub fn set_up_type(e: &Econ, ty: u8, land: u8, budget: i32, rng: &mut GameRng) -> u8 {
    let cands: Vec<u8> = (0..150u8).filter(|&t| e.rec(t).size == 1 && e.suit(t, ty) != 0).collect();
    let sorted = list_sort(cands, &mut |a: &u8, b: &u8| legal_type_cmp(e, *a, *b), rng);
    let mut last = NO_LEGAL_TYPE;
    for t in sorted {
        last = t;
        let cost = e.rec(t).setup_cost.wrapping_mul(i32::from(land) + 15) / 15;
        if cost <= budget {
            return t;
        }
    }
    last
}

/// The deal for place `p` of `pass` for illegal type `ty` (the per-kind table of [`set_up_illegal`], shared with
/// [`new_hq`]): its price, the order and whether it is the pass-1 conversion (`+0x44` = 1, result 2). `None` for
/// kinds other than 1..4 (skipped, not "seen").
fn price_place<W: SetUpWorld>(w: &mut W, e: &Econ, p: Place, pass: u8, ty: u8, budget: i32) -> Option<(i32, BizOrder, bool)> {
    Some(match (p.kind, pass) {
        (1, _) => (w.tile_price(p.chosen), BizOrder::buy(w.tile_pos(p.chosen)), false),
        (2, _) => {
            let land = w.tile_land(if pass == 1 { p.chosen } else { p.tile });
            (e.site_cost(land), BizOrder::buy(w.tile_pos(p.chosen)), false)
        }
        (3, _) => {
            let land = w.tile_land(p.chosen);
            let t3 = set_up_type(e, ty, land, budget, w.rng());
            let (x, y) = w.tile_pos(p.chosen);
            let o = BizOrder { kind: 9, pos: (u16::from(x), u16::from(y)), mode: 3, ty: t3, second: None };
            (w.tile_setup_price(p.chosen, 3, t3), o, false)
        }
        (4, 1) => {
            let (x, y) = w.tile_pos(p.tile);
            let (x2, y2) = w.tile_pos(p.chosen);
            let o = BizOrder { kind: 9, pos: (u16::from(x), u16::from(y)), mode: 2, ty, second: Some((u16::from(x2), u16::from(y2))) };
            (w.tile_setup_price(p.tile, 2, ty), o, true)
        }
        (4, _) => (e.site_cost(w.tile_land(p.tile)), BizOrder::buy(w.tile_pos(p.tile)), false),
        _ => return None,
    })
}

/// Set Up Illegal (6, 0x6937D0). The illegal types 0, 2..9 sorted by [`illegal_type_cmp`] (0x6993C0, draws);
/// then for pass 1 (places 0x6923E0) and pass 2 (0x692AE0, after pass 1 found nothing affordable), when the pass
/// has places, for each type in that order: filter (0x692140), node `+0x08` = the type, places sorted by
/// [`place_cmp`] (0x698210, draws), and the first affordable place (price ≤ budget) is planned and charged:
///
/// | kind | pass 1 | pass 2 |
/// |---|---|---|
/// | 1 | buy (6) the chosen tile, its vt `+0xE0` price | same |
/// | 2 | buy (6) the chosen tile, `site_cost(land of the chosen tile)` | same, land of the **place** tile |
/// | 3 | set up (9, mode 3, [`set_up_type`]) on the chosen tile, vt `+0xD4(3, that type)` | same |
/// | 4 | convert (9, mode 2, the type) at the place tile, second position the chosen tile, place tile vt `+0xD4(2, type)` | buy (6) the place tile, `site_cost(land of the place tile)` |
///
/// Kinds 1–3 (and pass-2 kind 4) set `+0x44` = 0 and return 1 (planned again next turn); pass-1 kind 4 sets
/// `+0x44` = 1 and returns 2. Places of other kinds are skipped. Some place seen but none affordable -> 0. No place
/// (of kinds 1–4) at all -> an Expand Territory child (14, i16 `+0x08` = 4), kept unless it fails: 0 -> 0, else
/// `+0x44` = 1, 1.
pub fn set_up_illegal<W: SetUpWorld + Handlers>(tree: &mut GoalTree, node: &mut GoalNode, w: &mut W) -> u8 {
    let types: Vec<u8> = (0..10u8).filter(|&t| t != 1).collect();
    let types = {
        let e = w.econ();
        list_sort(types, &mut |a: &u8, b: &u8| illegal_type_cmp(&e, *a, *b), w.rng())
    };
    let mut seen = false;
    for pass in 1..=2u8 {
        let mut places = w.places(pass);
        if places.is_empty() {
            continue;
        }
        for &ty in &types {
            w.filter_places(&mut places, ty);
            node.data[0] = ty;
            let e = w.econ();
            let keyed: Vec<(Place, u8)> = places.iter().map(|p| (*p, w.tile_business(p.chosen))).collect();
            let sorted = list_sort(keyed, &mut |a: &(Place, u8), b: &(Place, u8)| place_cmp(&e, ty, a, b), w.rng());
            places = sorted.into_iter().map(|(p, _)| p).collect();
            for p in places.clone() {
                let budget = w.budget();
                let Some((price, order, done)) = price_place(w, &e, p, pass, ty, budget) else { continue };
                if price <= budget {
                    w.push_order(order);
                    w.set_budget(budget.wrapping_sub(price));
                    node.expanded = done;
                    return if done { 2 } else { 1 };
                }
                seen = true;
            }
        }
    }
    if seen {
        return 0;
    }
    if make_child_keep(tree, node, EXPAND_TERRITORY, &|c| c.data[..2].copy_from_slice(&4i16.to_le_bytes()), w) == 0 {
        return 0;
    }
    node.expanded = true;
    1
}

/// What New HQ reads of the world besides [`SetUpWorld`] (whose `places` it does not use).
pub trait NewHqWorld: SetUpWorld {
    /// Pass 1: 0x692710, pass 2: 0x692ED0 (records with kind 0, no chosen tile).
    fn hq_places(&mut self, pass: u8) -> Vec<Place>;
}

/// New HQ (43, 0x4B6320; made by Assets' HQ check when no type-10 tile is left for the HQ / hideaway). Set Up
/// Illegal for the one type 10, without the type sort: for pass 1 (places 0x692710) and pass 2 (0x692ED0, after
/// pass 1 found nothing affordable), when the pass has places: filter 0x692140(10), node byte `+0x08` = 10, the
/// places sorted by `Place_cmp_kind` (0x690580 -> 0x690590, the same order as [`place_cmp`]) with an inline
/// random-pivot partition (the pivot stays in the list and meets itself) whose two sides go to the quicksort
/// 0x4BA3F0 (`gang_ai_arm::arm_sort` / `list_sort`), then the first affordable place (price <= budget) is planned
/// and charged as in [`set_up_illegal`] (same kinds, positions and prices, type 10): kinds 1..3 and pass-2 kind 4
/// `+0x44` = 0, 1; pass-1 kind 4 `+0x44` = 1, 2. Some place of kinds 1..4 seen but none affordable -> a child
/// **Gain Money** (1) with i32 `+0x08` = the dearest price seen (0 at least); no such place -> a child Expand
/// Territory (14, i16 `+0x08` = 4). The child is kept unless its expand fails (0 -> deleted, 0); kept -> `+0x44`
/// = 1, 1.
pub fn new_hq<W: NewHqWorld + Handlers>(tree: &mut GoalTree, node: &mut GoalNode, w: &mut W) -> u8 {
    let mut seen = false;
    let mut dearest = 0i32;
    for pass in 1..=2u8 {
        let mut places = w.hq_places(pass);
        if places.is_empty() {
            continue;
        }
        w.filter_places(&mut places, HQ_TYPE);
        node.data[0] = HQ_TYPE;
        let e = w.econ();
        let keyed: Vec<(Place, u8)> = places.iter().map(|p| (*p, w.tile_business(p.chosen))).collect();
        let sorted =
            crate::gang_ai_arm::arm_sort(keyed, w.rng(), &|a: &(Place, u8), b: &(Place, u8)| place_cmp(&e, HQ_TYPE, a, b));
        for (p, _) in sorted {
            let budget = w.budget();
            let Some((price, order, done)) = price_place(w, &e, p, pass, HQ_TYPE, budget) else { continue };
            if price <= budget {
                w.push_order(order);
                w.set_budget(budget.wrapping_sub(price));
                node.expanded = done;
                return if done { 2 } else { 1 };
            }
            dearest = dearest.max(price);
            seen = true;
        }
    }
    let r = if seen {
        make_child_keep(tree, node, GAIN_MONEY, &|c| c.data[..4].copy_from_slice(&dearest.to_le_bytes()), w)
    } else {
        make_child_keep(tree, node, EXPAND_TERRITORY, &|c| c.data[..2].copy_from_slice(&4i16.to_le_bytes()), w)
    };
    if r == 0 {
        return 0;
    }
    node.expanded = true;
    1
}

/// A business of the Buy Legal list 0x68FF20.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegalCandidate {
    /// `+0x04 / +0x05`.
    pub pos: (u16, u16),
    /// Virtual `+0x12C`.
    pub business: u8,
    /// Virtual `+0xE0(gang)`.
    pub price: i32,
}

/// What Buy Legal reads of the world.
pub trait BuyLegalWorld {
    fn rng(&mut self) -> &mut GameRng;
    fn budget(&self) -> i32;
    fn set_budget(&mut self, v: i32);
    fn push_order(&mut self, o: BizOrder);
    fn econ(&self) -> Econ;
    /// 0x68FDD0: we control more than half of the kind-3 tiles of our blocks' inner 3 × 3.
    fn owns_most_legal(&mut self) -> bool;
    /// 0x68FAD0: a kind-3 tile of nobody with a street spot within two blocks of our territory.
    fn free_legal_nearby(&mut self) -> bool;
    /// 0x68FF20: those tiles (each once), in search order.
    fn legal_candidates(&mut self) -> Vec<LegalCandidate>;
    /// Virtual `+0xE0(gang)` of a candidate, asked in the sorted order until one is affordable (on the World it has
    /// a side effect, `crate::net_worth::legal_tile_value`).
    fn candidate_price(&mut self, c: &LegalCandidate) -> i32 {
        c.price
    }
}

/// Buy Legal (3, 0x6958E0): 0x68FDD0 holds -> 0. Without a free legal business nearby (0x68FAD0) an Expand
/// Territory child (14, i16 `+0x08` = 4) first: 0 -> deleted, 0; else kept. Then the candidates 0x68FF20 sorted by
/// [`legal_type_cmp`] of their business types (`List_sort` 0x4FA550 with 0x6906B0, draws); the first with price
/// **below** the budget is charged: without the child a buy premises order (6) at it and **2** (`+0x44`
/// untouched); with the child no order, `+0x44` = 1 and 1. None -> 0 (a kept child goes with the node).
pub fn buy_legal<W: BuyLegalWorld + Handlers>(tree: &mut GoalTree, node: &mut GoalNode, w: &mut W) -> u8 {
    if w.owns_most_legal() {
        return 0;
    }
    let mut child = false;
    if !w.free_legal_nearby() {
        if make_child_keep(tree, node, EXPAND_TERRITORY, &|c| c.data[..2].copy_from_slice(&4i16.to_le_bytes()), w) == 0 {
            return 0;
        }
        child = true;
    }
    let cands = w.legal_candidates();
    let e = w.econ();
    let sorted = list_sort(cands, &mut |a: &LegalCandidate, b: &LegalCandidate| legal_type_cmp(&e, a.business, b.business), w.rng());
    let budget = w.budget();
    let mut pick = None;
    for c in sorted {
        let price = w.candidate_price(&c);
        if price < budget {
            pick = Some((c, price));
            break;
        }
    }
    let Some((c, price)) = pick else {
        return 0;
    };
    w.set_budget(budget.wrapping_sub(price));
    if child {
        node.expanded = true;
        1
    } else {
        w.push_order(BizOrder::buy(c.pos));
        2
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The World side (docs/systems/gang_ai_handlers6.md, "World"): the scans 0x68FDD0 / 0x68FAD0 / 0x68FF20 (Buy
// Legal), 0x6923E0 / 0x692AE0 / 0x692140 (Set Up Illegal), the set-up price (tile virtual `+0xD4` = 0x5271C0) and
// the two handlers on `WorldHandlers`.

use crate::behaviour::building_enterable;
use crate::gang_ai_recruit::{centre_search, saved_tile, tile_of_gang, Streets};
use crate::world::{Ref, World};
use formats::save::city::{Building, Tile, TileBody};

/// The [`TileRef`] of map tile (x, y) on the World.
pub fn tile_ref(x: i32, y: i32) -> TileRef {
    // run 81 g: 16 bits of x (8 before: a Fan large city's x past 255); the order of refs is the same (y, then x)
    ((y as usize) << 16) | (x as usize & 0xFFFF)
}

/// The map position of a [`tile_ref`].
pub fn ref_pos(t: TileRef) -> (i32, i32) {
    ((t & 0xFFFF) as i32, (t >> 16) as i32)
}

/// What the scans read of the map (virtuals of the tile at a map position). Block pointer slot `s` of a block is
/// the tile at in-block offset (`s / 5`, `s % 5`) (x, y).
pub trait ScanMap {
    /// `Map_width_blocks` / `Map_height_blocks`.
    fn blocks(&self) -> (i32, i32);
    /// Bit (bx, by) of our territory grid (gang `+0x54C`).
    fn ours(&self, bx: i32, by: i32) -> bool;
    /// Virtual `+0x20` (kind).
    fn kind(&self, x: i32, y: i32) -> u8;
    /// Virtual `+0x58(g)` `Tile_controlled_by_gang` 0x61FBE0.
    fn ctrl(&self, x: i32, y: i32, g: u8) -> bool;
    /// Virtual `+0xDC` `Building_is_closed` 0x527520 (bit 4 of `+0x28`: empty / on sale).
    fn closed(&self, x: i32, y: i32) -> bool;
    /// Virtual `+0x12C` (business type of a kind-3 tile).
    fn business(&self, x: i32, y: i32) -> u8;
    /// `Pos_street_tile_near` 0x609F40(our slot) at (x, y) (draws).
    fn street(&mut self, x: i32, y: i32) -> bool;
    /// Run 82 aj: the gang `g` for which [`ScanMap::ctrl`]`(x, y, g)` holds (one at most), `None` for none.
    fn ctrl_gang_at(&self, x: i32, y: i32) -> Option<u8> {
        (0..=u8::MAX).find(|&g| self.ctrl(x, y, g))
    }
}

/// 0x68FDD0 (fastcall node): over our blocks (x outer, y inner), the inner 3 × 3 tiles of kind 3 are counted, and
/// those we control (`+0x58(us)`); true when `total >> 1 < ours`. No draws.
pub fn owns_most_legal_scan(m: &mut dyn ScanMap, me: u8) -> bool {
    let (w, h) = m.blocks();
    let (mut total, mut ours) = (0i32, 0i32);
    for bx in 0..w {
        for by in 0..h {
            if !m.ours(bx, by) {
                continue;
            }
            for a in 1..4 {
                for b in 1..4 {
                    let (x, y) = (bx * 5 + a, by * 5 + b);
                    if m.kind(x, y) == 3 {
                        if m.ctrl(x, y, me) {
                            ours += 1;
                        }
                        total += 1;
                    }
                }
            }
        }
    }
    total >> 1 < ours
}

/// 0x68FAD0 (`first_only`, true when the list is not empty) / 0x68FF20 (the list): for our blocks (x outer, y
/// inner), the blocks (x + dx, y + dy), dx outer and dy inner in −2..=2, with **0 < x + dx < w and 0 < y + dy < h**
/// (block row / column 0 is never looked at: bug GA17) not looked at yet (each block once); in each, the tiles at
/// in-block x 1..=3 (outer), y **0..=3** (inner) of kind 3, controlled by none of the gangs 0..3 (`+0x58(g)` in
/// that order) whose position passes `Pos_street_tile_near` (draws). 0x68FF20 appends each tile once (pointer
/// dedupe), in that order; 0x68FAD0 stops at the first.
pub fn free_legal_scan(m: &mut dyn ScanMap, first_only: bool, fix_ga17: bool) -> Vec<(i32, i32)> {
    let (w, h) = m.blocks();
    let lo = if fix_ga17 { 0 } else { 1 };
    let mut seen = vec![false; (w.max(0) * h.max(0)) as usize];
    let mut out = Vec::new();
    for bx in 0..w {
        for by in 0..h {
            if !m.ours(bx, by) {
                continue;
            }
            for dx in -2..=2 {
                for dy in -2..=2 {
                    let (nx, ny) = (bx + dx, by + dy);
                    if !(lo <= nx && nx < w && lo <= ny && ny < h) || seen[(ny * w + nx) as usize] {
                        continue;
                    }
                    seen[(ny * w + nx) as usize] = true;
                    for a in 1..4 {
                        for b in 0..4 {
                            let (x, y) = (nx * 5 + a, ny * 5 + b);
                            if m.kind(x, y) != 3 || matches!(m.ctrl_gang_at(x, y), Some(0..=3)) || !m.street(x, y) {
                                continue;
                            }
                            if !out.contains(&(x, y)) {
                                out.push((x, y));
                            }
                            if first_only {
                                return out;
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// 0x6923E0 (Set Up Illegal pass 1): blocks y outer, x inner; the block centre (in-block (2, 2), pointer `+0x30`)
/// when it is an empty lot (kind 1) we control (`+0x58(us)`). No draws.
pub fn places_pass1(m: &mut dyn ScanMap, me: u8) -> Vec<Place> {
    let (w, h) = m.blocks();
    let mut out = Vec::new();
    for by in 0..h {
        for bx in 0..w {
            let (x, y) = (bx * 5 + 2, by * 5 + 2);
            if m.kind(x, y) == 1 && m.ctrl(x, y, me) {
                out.push(Place { tile: tile_ref(x, y), kind: 0, chosen: 0 });
            }
        }
    }
    out
}

/// 0x692AE0 (Set Up Illegal pass 2, thiscall node): our blocks x outer, y inner; the blocks within two (dx outer,
/// dy inner, **0 < x + dx < w, 0 < y + dy < h** as 0x68FAD0: GA17), each once: the centre when it is an empty lot
/// (kind 1) that is closed (`+0xDC`, on sale). No draws.
pub fn places_pass2(m: &mut dyn ScanMap, fix_ga17: bool) -> Vec<Place> {
    let (w, h) = m.blocks();
    let lo = if fix_ga17 { 0 } else { 1 };
    let mut seen = vec![false; (w.max(0) * h.max(0)) as usize];
    let mut out = Vec::new();
    for bx in 0..w {
        for by in 0..h {
            if !m.ours(bx, by) {
                continue;
            }
            for dx in -2..=2 {
                for dy in -2..=2 {
                    let (nx, ny) = (bx + dx, by + dy);
                    if !(lo <= nx && nx < w && lo <= ny && ny < h) || seen[(ny * w + nx) as usize] {
                        continue;
                    }
                    seen[(ny * w + nx) as usize] = true;
                    let (x, y) = (nx * 5 + 2, ny * 5 + 2);
                    if m.kind(x, y) == 1 && m.closed(x, y) {
                        out.push(Place { tile: tile_ref(x, y), kind: 0, chosen: 0 });
                    }
                }
            }
        }
    }
    out
}

/// Whether block (bx, by) is within 7 blocks of one of `near` (tile positions; `i16 / 5` as the original's 16-bit
/// `IDIV`) on **either** axis (`|dx| < 8` jumps straight to the block test, `|dy|` is only looked at otherwise: a
/// band, not a square): the test of New HQ's place scans.
fn hq_near(near: &[(i16, i16)], bx: i32, by: i32) -> bool {
    near.iter().any(|&(x, y)| (i32::from(x / 5) - bx).abs() < 8 || (i32::from(y / 5) - by).abs() < 8)
}

/// 0x692710 (New HQ pass 1, thiscall node, disassembly 0x692710..0x692AD5). `near` = the HQ position (gang
/// `+0x2D0`, x / y words) and the positions (`+4` / `+5`) of the gang's kind-2 tiles (list `+0x1FC`) whose byte
/// `+0x54` is 10 ([`hq_near_world`]). Blocks y outer, x inner: when the block is within 7 blocks of one of them on
/// either axis ([`hq_near`]), its centre (pointer `+0x30`) if it is of kind 2 and we control it (`+0x58(us)`). No draws.
pub fn hq_places_pass1(m: &mut dyn ScanMap, me: u8, near: &[(i16, i16)]) -> Vec<Place> {
    let (w, h) = m.blocks();
    let mut out = Vec::new();
    for by in 0..h {
        for bx in 0..w {
            if !hq_near(near, bx, by) {
                continue;
            }
            let (x, y) = (bx * 5 + 2, by * 5 + 2);
            if m.kind(x, y) == 2 && m.ctrl(x, y, me) {
                out.push(Place { tile: tile_ref(x, y), kind: 0, chosen: 0 });
            }
        }
    }
    out
}

/// 0x692ED0 (New HQ pass 2, disassembly 0x692ED0..0x6932A0): our blocks (x outer, y inner); the blocks within two
/// (dx outer, dy inner, **0 < x + dx < w, 0 < y + dy < h**: GA17 as 0x692AE0), each once (marked looked-at
/// before the distance test); the centre when it is an empty lot (kind 1) that is closed (`+0xDC`, on sale), but
/// only when **our** block (x, y), not the looked-at one, is within 7 blocks of one of `near` on either axis
/// ([`hq_near`]).
/// No draws.
pub fn hq_places_pass2(m: &mut dyn ScanMap, near: &[(i16, i16)], fix_ga17: bool) -> Vec<Place> {
    let (w, h) = m.blocks();
    let lo = if fix_ga17 { 0 } else { 1 };
    let mut seen = vec![false; (w.max(0) * h.max(0)) as usize];
    let mut out = Vec::new();
    for bx in 0..w {
        for by in 0..h {
            if !m.ours(bx, by) {
                continue;
            }
            let close = hq_near(near, bx, by);
            for dx in -2..=2 {
                for dy in -2..=2 {
                    let (nx, ny) = (bx + dx, by + dy);
                    if !(lo <= nx && nx < w && lo <= ny && ny < h) || seen[(ny * w + nx) as usize] {
                        continue;
                    }
                    seen[(ny * w + nx) as usize] = true;
                    if !close {
                        continue;
                    }
                    let (x, y) = (nx * 5 + 2, ny * 5 + 2);
                    if m.kind(x, y) == 1 && m.closed(x, y) {
                        out.push(Place { tile: tile_ref(x, y), kind: 0, chosen: 0 });
                    }
                }
            }
        }
    }
    out
}

/// 0x692140(places, type) (this = the node): for each place, the 8 ring tiles of its block (in-block x 1..=3
/// outer, y 1..=3 inner, not the centre): kind 1 → street (draws), we control it and kind < 3 → 3; kind 3 →
/// street (draws), then: suitability of its business for `ty` is 0 → closed (`+0xDC`) and kind < 2 → 2; else we
/// control it → (kind < 4) 4; else nobody (gangs 0..3) controls it and kind == 0 → 1. A raised kind takes that
/// tile as the chosen one. Kinds are kept from type to type.
pub fn filter_places_scan(m: &mut dyn ScanMap, e: &Econ, me: u8, places: &mut [Place], ty: u8) {
    for p in places.iter_mut() {
        let (px, py) = ref_pos(p.tile);
        let (x0, y0) = (px / 5 * 5, py / 5 * 5);
        for a in 1..4 {
            for b in 1..4 {
                if a == 2 && b == 2 {
                    continue;
                }
                let (x, y) = (x0 + a, y0 + b);
                let raised = match m.kind(x, y) {
                    // run 82 aj: the controlling gang looked up once ([`ScanMap::ctrl_gang_at`]; `ctrl` has no
                    // side effects): ctrl(me) = it is us, "none of gangs 0..3" = it is none of them
                    1 => {
                        if m.street(x, y) && m.ctrl_gang_at(x, y) == Some(me) && p.kind < 3 {
                            Some(3)
                        } else {
                            None
                        }
                    }
                    3 if m.street(x, y) => {
                        if e.suit(m.business(x, y), ty) == 0 {
                            (m.closed(x, y) && p.kind < 2).then_some(2)
                        } else {
                            let cg = m.ctrl_gang_at(x, y);
                            if cg == Some(me) {
                                (p.kind < 4).then_some(4)
                            } else {
                                (!matches!(cg, Some(0..=3)) && p.kind == 0).then_some(1)
                            }
                        }
                    }
                    _ => None,
                };
                if let Some(k) = raised {
                    p.kind = k;
                    p.chosen = tile_ref(x, y);
                }
            }
        }
    }
}

fn building_of(t: &Tile) -> Option<&Building> {
    use TileBody::*;
    match &t.body {
        Kind1 { building } | Kind2 { building, .. } | Kind3 { building, .. } | Kind4 { building, .. } | Kind5 { building, .. }
        | Kind6 { building, .. } | Kind7 { building, .. } | Kind8 { building, .. } | Kind9 { building, .. } | Kind10 { building } => {
            Some(building)
        }
        _ => None,
    }
}

/// `Tile_controller_gang` of a controller (as `gang_ai_handlers7`): a person of type 0x1C..0x1F gives `+0x84 &
/// 0x1F`, a gang object its slot, else 0xF.
fn ctrl_gang(w: &World, c: Ref) -> u8 {
    let Some(c) = c.obj() else { return 0xF };
    let o = w.obj(c);
    match o.data.entity().map_or(0, |e| e.kind) {
        0x1E => w.gangs.iter().position(|g| g.boss == c).map_or(0xF, |i| i as u8),
        0x1C..=0x1F => o.data.hood_base().map_or(0xF, |h| (h.flags & 0x1F) as u8),
        _ => 0xF,
    }
}

fn tile_links(w: &World) -> std::sync::Arc<crate::world::fast_hash::LinkMap> {
    w.tile_links.link_map()
}

/// The World as a [`ScanMap`] for gang `gi`. A linked part of a kind-3/9 building (`a != -1`, class 0x781260)
/// forwards its virtuals to the anchor `+0x6C` (run 49 a / d VtDump): kind, controller, closed and business are read
/// on the anchor ([`WorldScan::anchor`]).
pub struct WorldScan<'a> {
    pub w: &'a World,
    links: std::sync::Arc<crate::world::fast_hash::LinkMap>,
    map: Option<std::sync::Arc<crate::map::Map>>,
    pub rng: GameRng,
    gi: usize,
}

impl<'a> WorldScan<'a> {
    pub fn new(w: &'a World, gi: usize) -> Self {
        // run 82 r: the shared street map (no copy of the whole map per scan: a fifth of a late Huge gang turn)
        WorldScan { w, links: tile_links(w), map: Some(w.place_map_shared()), rng: w.rng, gi }
    }
    /// Without the street map (no [`ScanMap::street`] calls).
    fn plain(w: &'a World, gi: usize) -> Self {
        WorldScan { w, links: Default::default(), map: None, rng: w.rng, gi }
    }
    /// The tile whose virtuals answer for (x, y): a linked part of a kind-3/9 building (`a != -1`, class 0x781260)
    /// forwards to its anchor `+0x6C`, taken as the tile at in-block offset (`a`, `b`) of the same block
    /// (`Block_read` 0x54EE90 sets `+0x6C` to the block's pointer slot `5 · a + b`, run 34 AC:
    /// `tick::building_attack::part_anchor`; it matches the EmuWeek run).
    fn anchor(&self, x: i32, y: i32) -> (i32, i32) {
        match saved_tile(self.w, x, y) {
            Some(t) if (t.kind == 3 || t.kind == 9) && t.a != -1 && (0..5).contains(&t.a) && (0..5).contains(&t.b) => {
                (x / 5 * 5 + t.a, y / 5 * 5 + t.b)
            }
            _ => (x, y),
        }
    }
    fn link(&self, x: i32, y: i32) -> (Ref, Ref) {
        let bw = self.w.game.city.blocks_w as i32;
        let key = ((((y / 5) * bw + x / 5) as u32), ((y % 5) * 5 + x % 5) as u8);
        if self.links.is_empty() {
            return self.w.tile_links.find(key.0 as usize, usize::from(key.1)).map_or((Ref::Null, Ref::Null), |t| (t.f_2c, t.f_30));
        }
        self.links.get(&key).copied().unwrap_or((Ref::Null, Ref::Null))
    }
}

impl ScanMap for WorldScan<'_> {
    fn blocks(&self) -> (i32, i32) {
        (self.w.game.city.blocks_w as i32, self.w.game.city.blocks_h as i32)
    }
    fn ours(&self, bx: i32, by: i32) -> bool {
        crate::plans::gbit(crate::week::territory_grid(crate::week::gang_data(self.w, self.gi)), bx, by)
    }
    fn kind(&self, x: i32, y: i32) -> u8 {
        let (x, y) = self.anchor(x, y);
        saved_tile(self.w, x, y).map_or(0, |t| t.kind)
    }
    fn ctrl(&self, x: i32, y: i32, g: u8) -> bool {
        let (x, y) = self.anchor(x, y);
        (1..=10).contains(&self.kind(x, y)) && ctrl_gang(self.w, self.link(x, y).0) == g
    }
    fn ctrl_gang_at(&self, x: i32, y: i32) -> Option<u8> {
        let (x, y) = self.anchor(x, y);
        (1..=10).contains(&self.kind(x, y)).then(|| ctrl_gang(self.w, self.link(x, y).0))
    }
    fn closed(&self, x: i32, y: i32) -> bool {
        let (x, y) = self.anchor(x, y);
        saved_tile(self.w, x, y).and_then(building_of).is_some_and(|b| b.bits_28 & 0x10 != 0)
    }
    fn business(&self, x: i32, y: i32) -> u8 {
        let (x, y) = self.anchor(x, y);
        match saved_tile(self.w, x, y).map(|t| &t.body) {
            Some(TileBody::Kind3 { k3, .. } | TileBody::Kind9 { k3, .. } | TileBody::Kind5 { k3, .. }) => k3.b_44,
            _ => 0,
        }
    }
    fn street(&mut self, x: i32, y: i32) -> bool {
        let map: &crate::map::Map = self.map.as_ref().expect("WorldScan::new");
        let (ax, ay) = self.anchor(x, y);
        let streets = AnchorStreets { s: Streets(map), at: (x as i16, y as i16), anchor: (ax as i16, ay as i16) };
        crate::gang_ai_recruit::street_tile_near(self.w, &self.links, map, &streets, &mut self.rng, x as i16, y as i16, self.gi)
    }
}

/// The street map with the tile at `at` answering as `anchor` (a linked part's building virtuals forward to its
/// anchor; its position stays), except the look `+0x1C` (building type for the door table): the part keeps its own,
/// door-less type, so the door scan of 0x609CF0 fails there (EmuWeek run 20 with real doors: 2 draws in 0x68FAD0 for
/// gang 1, test `handlers6_world_golden`).
struct AnchorStreets<'a> {
    s: Streets<'a>,
    at: (i16, i16),
    anchor: (i16, i16),
}

impl crate::behaviour::StreetMap for AnchorStreets<'_> {
    fn tile(&self, x: i16, y: i16) -> Option<crate::behaviour::TileView> {
        if (x, y) == self.at && self.at != self.anchor {
            let own = self.s.tile(x, y)?;
            return self.s.tile(self.anchor.0, self.anchor.1).map(|a| crate::behaviour::TileView { building_type: own.building_type, ..a });
        }
        self.s.tile(x, y)
    }
    fn door_on_side(&self, building_type: i16, side: u8) -> bool {
        self.s.door_on_side(building_type, side)
    }
    fn street_kind_used(&self, kind: u8) -> bool {
        self.s.street_kind_used(kind)
    }
    fn rule_tiles(&self) -> (i16, i16) {
        self.s.rule_tiles()
    }
}

/// Runs `f` on a [`WorldScan`] of gang `gi`; the draws go to `w.rng`.
pub fn with_scan<T>(w: &mut World, gi: usize, f: impl FnOnce(&mut WorldScan) -> T) -> T {
    let mut s = WorldScan::new(w, gi);
    let r = f(&mut s);
    let rng = s.rng;
    w.rng = rng;
    r
}

/// Block land value byte `+0x68` of the block holding tile (x, y).
fn block_land(w: &World, x: i32, y: i32) -> u8 {
    let c = &w.game.city;
    c.blocks.get(((y / 5) * c.blocks_w as i32 + x / 5) as usize).map_or(0, |b| b.b_68)
}

/// Tile virtual `+0xE0` (asking price / value, `crate::net_worth`) of the tile at (x, y). Kinds 3 / 9 run
/// `LegalBusiness_value` 0x626CA0 with its side effect (`+0x56`). A linked part (class 0x781260, vt `+0xE0` =
/// 0x6B77C0) gives its anchor's value (`tile_sale::virtual_tile` on (bi, k); reachable, `free_legal_scan` takes
/// inner kind-3 tiles, parts included; run 49 c4). Kind 5 (vtable 0x77E140) has the same vt `+0xE0` 0x626CA0
/// (run 49 d3), so it is valued as kinds 3 / 9 (`net_worth::legal_tile_value_with(.., true)`; run 49 c4).
pub fn tile_value(w: &mut World, x: i32, y: i32) -> i32 {
    let Some(t) = saved_tile(w, x, y) else { return 0 };
    let land = block_land(w, x, y);
    let closed = building_of(t).is_some_and(|b| b.bits_28 & 0x10 != 0);
    let row0 = w.game.economy.empty_land_cost.get(usize::from(land >> 4)).and_then(|r| r.first()).copied().unwrap_or(0);
    match t.kind {
        1 | 2 | 4 | 8 | 10 => crate::net_worth::land_price(row0),
        6 => crate::net_worth::kind6_value(land, closed),
        7 => crate::net_worth::kind7_value(land, closed),
        3 | 5 | 9 => {
            let c = &w.game.city;
            let (bi, k) = (((y / 5) * c.blocks_w as i32 + x / 5) as usize, ((y % 5) * 5 + x % 5) as usize);
            let (bi, k) = crate::tile_sale::virtual_tile(w, bi, k);
            let (ctrl, _, owner, share) = crate::week::tile_controller(w, bi, k);
            let mut parts = crate::net_worth::NetWorthParts::default();
            crate::net_worth::legal_tile_value_with(w, bi, k, ctrl, owner, share, &mut parts, true)
        }
        _ => 0,
    }
}

/// Game `+0xA2C + 0x84·i + 0x49`: byte `+0x49` of illegal record `i` (`b_41[8]`), the byte the mode 3 / 9 set-up
/// price reads for a legal type `i`. For `i` ≥ 15 the address (game `+0xA75 + 0x84·i`) is past the 15 illegal
/// records, an out-of-range read of the original (docs/BUGS.md "Set-up price past the illegal records"); the port
/// reads the game field that lies there (run 36 b / b2, emulator dump of game `+0x11E8..+0x5A2C` after loading
/// Week 25.011, all `i` = 15..154 compared in `run35_chain::illegal_b49_dump`):
///
/// - `i` = 15..17: the quarter table `+0x1220` (chunk 11); 18..20: the river table `+0x1398` (chunk 0, u32 pairs);
/// - `i` = 21, 22: street name pointers (`+0x14E8` / `+0x156C`, heap): **not reproducible**, taken as 0
///   (the strings are allocated while the save is read, so the bytes depend on the save: the emulator has
///   0xF4 / 0xEF on Week 25.011 week 8, 0xD1 / 0xCB on sds.02 week 12; run 36 b3);
/// - `i` = 23: a personality byte (`+0x1628`); 24: byte 1 of the player rank `+0x16D4` (−1 during play: 0xFF);
/// - `i` = 25..39: the `crime.txt` records (`+0x16F8 + 0x20·r`); the name / newspaper pointers there (`i` = 30, 31,
///   38, 39) are heap addresses: the port takes the native original's bytes, 62 / 62 / 68 / 68 (read from its memory at
///   every week start of 11 starts, run 83; the emulator's loader gave 11, 13, 20, 22 and 184 for type 30 on one save);
/// - `i` = 40..49: `graphics\actions.txt` (`+0x1E9C`, 13 × 51 `i16`; run 36 b);
/// - `i` = 50, 51: the high byte of the third word of a 6-byte position record (`+0x2432 + 6k`, `+0x24BC`), 0x30
///   in every loaded save and in a new game (`Economy_new` writes sub-tile bytes 0x30, 0x30 in every record,
///   `new_city::template::civic_records`, EmuNewCity8; run 49 c3);
/// - `i` = 52: the price table `+0x2542` (byte 1 of weapon price 1, 2000); 53: byte 1 of the business count
///   `+0x25C8` (≤ 50: 0);
/// - `i` = 54..70: `Business Suspicion.txt` (`+0x25F8 + 15·business + type`);
/// - `i` ≥ 71: past `+0x2EE4` the dump is 0.
pub fn illegal_b49(w: &World, i: usize) -> u8 {
    if let Some(r) = w.game.economy.illegal.get(i) {
        return r.b_41[8];
    }
    let a = 0xA75 + 0x84 * i;
    let t = &w.tables;
    match a {
        0x1220..=0x1397 => w.game.chunk11.g_1220.get(a - 0x1220).copied().unwrap_or(0),
        0x1398..=0x14D7 => {
            let k = a - 0x1398;
            w.game.chunk0.history.get(k / 8).map_or(0, |h| {
                let v = if k % 8 < 4 { h.value } else { h.step };
                (v >> (8 * (k % 4))) as u8
            })
        }
        0x1628..=0x16CF => crate::gang_ai::PERSONALITIES[(a - 0x1628) / 7][(a - 0x1628) % 7],
        0x16D4..=0x16D7 => 0xFF,
        0x16F8..=0x1E97 => {
            let (r, o) = ((a - 0x16F8) / 0x20, (a - 0x16F8) % 0x20);
            let Some(c) = t.crimes.get(r) else { return 0 };
            match o {
                0..=3 => (c.order_time >> (8 * o)) as u8,
                4..=7 => (c.manpower >> (8 * (o - 4))) as u8,
                8..=11 => (c.max_manpower >> (8 * (o - 8))) as u8,
                0x0C => c.suspicion,
                0x0D => c.sentence,
                0x0F => c.investigation,
                0x10 => c.risk_public,
                0x11 => c.risk_private,
                0x1C => c.ai_priority,
                // heap pointers (name +0x14, newspaper +0x18): byte 1, read from the native original at every week start
                // of the 11 starts (identical in all: 62 / 62 / 68 / 68; the emulator's loader has other bytes)
                _ => match i {
                    30 | 31 => 62,
                    38 | 39 => 68,
                    _ => 0,
                },
            }
        }
        0x1E9C..=0x23C7 => {
            let k = (a - 0x1E9C) / 2;
            let v = t.actions.rows.get(k / 51).map_or(0, |r| r[k % 51]) as u16;
            if (a - 0x1E9C) % 2 == 0 { v as u8 } else { (v >> 8) as u8 }
        }
        0x2414..=0x24C1 if (a - 0x2414) % 6 >= 4 => 0x30,
        0x2542..=0x2553 => {
            let v = crate::net_worth::PRICES[(a - 0x2542) / 2];
            if (a - 0x2542) % 2 == 0 { v as u8 } else { (v >> 8) as u8 }
        }
        0x25F8..=0x2EC1 => {
            let k = a - 0x25F8;
            t.business_suspicion.rows.get(k / 15).map_or(0, |r| r[k % 15])
        }
        _ => 0,
    }
}

/// The set-up / conversion price, tile virtual `+0xD4(mode, type)` = 0x5271C0 (all tile classes; the linked part
/// forwards to its anchor), for the modes used here (`None` for the others, `TODO`): with `l` the block land byte,
/// `band = l >> 4`, `F` = 0x5294D0 (income) and `G` = 0x529680 (cost) at a land byte, `avg` = (LV min + LV max) / 2:
///
/// - mode 2 (convert to illegal type `ty`): types 2 / 8: `(band·5 + 75)·200 / 15 + 2000`; else `p =
///   ((F(avg) − G(avg))·4 − G(l) + F(l))·3 >> 2` with `F(b) = income[b >> 4][R+0x41]·game+0xA04 / 100 + R+0x4C`,
///   `G(b) = cost[b >> 4][R+0x4D] + R+0x49` (R = illegal record `ty`);
/// - mode 3 (new legal business `ty` on an empty lot): `p = ((F(avg) − G(avg))·2 − G(l) + F(l))·9 >> 2` with `F(b) =
///   income[b >> 4][r+0x34] + r+0x44`, `G(b) = cost[b >> 4][r+0x45] +` **the byte `+0x49` of illegal record `ty`**
///   (game `+0xA75 + 0x84·ty`: the legal record's `+0x42` was probably meant; for `ty` ≥ 15 that address is past
///   the illegal records: [`illegal_b49`]);
///
/// - modes 6 / 7 / 9 (run 34 W, the player's card): see docs/systems/gang_ai_handlers6.md "Set-up price";
///
/// and the result is `max(p, +0xE0)` (the tile's own value, [`tile_value`]) for modes 2 / 3 / 9.
pub fn setup_price(w: &mut World, x: i32, y: i32, mode: u8, ty: u8) -> Option<i32> {
    let l = block_land(w, x, y);
    let band = i32::from(l >> 4);
    let e = &w.game.economy;
    let cell = |t: &Vec<Vec<i16>>, b: u8, col: u8| -> i32 {
        t.get(usize::from(b >> 4)).and_then(|r| r.get(usize::from(col))).map_or(0, |&v| i32::from(v))
    };
    let p = match mode {
        2 => {
            if ty == 2 || ty == 8 {
                return Some((band * 5 + 75) * 200 / 15 + 2000);
            }
            // An illegal type past the 15 records would read other game memory (taken as zeros): not reachable, the
            // mode-2 callers pass illegal types 0..9 (`Econ::illegal`; run 49 c4).
            let r = e.illegal.get(usize::from(ty)).map_or([0u8; 15], |r| r.b_41);
            let avg = ((u32::from(r[3]) + u32::from(r[4])) >> 1) as u8;
            let pct = i32::from(e.e_6c);
            let f = |b: u8| cell(&e.income_groups, b, r[0]).wrapping_mul(pct) / 100 + i32::from(r[11]);
            let g = |b: u8| cell(&e.running_costs, b, r[12]).wrapping_add(i32::from(r[8]));
            f(avg).wrapping_sub(g(avg)).wrapping_mul(4).wrapping_sub(g(l)).wrapping_add(f(l)).wrapping_mul(3) >> 2
        }
        3 => {
            // Type 150 (no legal type, 0x6934A0) is record 150, the kind-1 lot record (171 records, game `+0x998`), with
            // `illegal_b49(150)` = 0 (emulator dump); types past the table are not reachable (run 49 c4).
            let (gp, lo, hi, add, rc) = e
                .businesses
                .get(usize::from(ty))
                .map_or((0, 0, 0, 0, 0), |r| (r.profit_group, r.lv_min, r.lv_max, r.b_3c[8], r.b_3c[9]));
            let ic = illegal_b49(w, usize::from(ty));
            let avg = ((u32::from(lo) + u32::from(hi)) >> 1) as u8;
            let f = |b: u8| cell(&e.income_groups, b, gp).wrapping_add(i32::from(add));
            let g = |b: u8| cell(&e.running_costs, b, rc).wrapping_add(i32::from(ic));
            f(avg).wrapping_sub(g(avg)).wrapping_mul(2).wrapping_sub(g(l)).wrapping_add(f(l)).wrapping_mul(9) >> 2
        }
        // run 34 W (the player's Set up business card, 0x5B82F0): group 6 a fixed price by the land band, no +0xE0
        6 => return Some((((band * 5 + 75) * 400) / 15 * 3 + 6000) >> 2),
        // group 7: the set-up cost `+0x6C` of record `(ty + game +0x9D0) & 0xFF` · (band + 15) / 15, no +0xE0
        7 => {
            let i = usize::from(ty.wrapping_add(e.group_first[5] as u8));
            let cost = e.businesses.get(i).map_or(0, |r| r.i_58[5] as i32);
            return Some(cost.wrapping_mul(band + 15) / 15);
        }
        // group 9: as 3 with the record game `+0x9D8` (whatever `ty`), the illegal byte of that index ([`illegal_b49`])
        // and factor 12
        9 => {
            let k = e.group_first[7] as usize;
            let (gp, lo, hi, add, rc) =
                e.businesses.get(k).map_or((0, 0, 0, 0, 0), |r| (r.profit_group, r.lv_min, r.lv_max, r.b_3c[8], r.b_3c[9]));
            let ic = illegal_b49(w, k);
            let avg = ((u32::from(lo) + u32::from(hi)) >> 1) as u8;
            let f = |b: u8| cell(&e.income_groups, b, gp).wrapping_add(i32::from(add));
            let g = |b: u8| cell(&e.running_costs, b, rc).wrapping_add(i32::from(ic));
            f(avg).wrapping_sub(g(avg)).wrapping_mul(2).wrapping_sub(g(l)).wrapping_add(f(l)).wrapping_mul(12) >> 2
        }
        _ => return None,
    };
    let v = tile_value(w, x, y);
    Some(if v <= p { p } else { v })
}

/// [`Econ`] of gang `gi` from the World: legal records (Size `+0x40`, set-up `+0x6C`, CC `+0x58`, NP `+0x64`, group
/// `+0x34`, share `+0x70 + 2 g`), Business Suspicion (game `+0x25F8`), record 150 `+0x6C` (the kind-1 lot record; the
/// economy has 171 records, so never past the table; run 49 c4), illegal records 0..9 (`IllegalProfit_lookup`, `+0x41`, share `+0x56 + 2
/// g`), drive gang `+0x4B5`.
pub fn econ_of(w: &World, gi: usize) -> Econ {
    let e = &w.game.economy;
    let g = gi.min(3);
    let legal = e
        .businesses
        .iter()
        .map(|r| LegalRecord {
            size: r.b_3c[4],
            setup_cost: r.i_58[5] as i32,
            demand: r.i_58[0] as i32,
            supply: r.i_58[3] as i32,
            group: r.profit_group,
            ours: r.b_70[2 * g] != 0 || r.b_70[2 * g + 1] != 0,
        })
        .collect();
    let illegal = std::array::from_fn(|i| {
        e.illegal.get(i).map_or(IllegalRecord::default(), |r| IllegalRecord {
            profit: crate::legal_business::market_illegal(w, i as u8),
            group: r.b_41[0],
            ours: r.b_56[2 * g] != 0 || r.b_56[2 * g + 1] != 0,
        })
    });
    Econ {
        legal,
        suit: w.tables.business_suspicion.rows.clone(),
        site_base: e.businesses.get(150).map_or(0, |r| r.i_58[5] as i32),
        illegal,
        drive: crate::week::gang_data(w, gi).personality[1],
    }
}

/// The handlers' view of `WorldHandlers` while one node of type 3 or 6 runs (the node's id and priority for the
/// orders it makes).
struct Six<'a, 'b> {
    h: &'a mut crate::gang_ai_turn::WorldHandlers<'b>,
    node: i32,
    priority: i32,
    fix_ga17: bool,
}

impl Handlers for Six<'_, '_> {
    fn run(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        self.h.run(tree, node)
    }
}

impl Six<'_, '_> {
    fn allowance(&self) -> i32 {
        crate::week::gang_data(self.h.w, self.h.gi).allowance as i32
    }
    fn set_allowance(&mut self, v: i32) {
        crate::week::gang_data_mut(self.h.w, self.h.gi).allowance = v as u32;
    }
    /// `GangPlan_new_order` 0x6751F0 (manpower from `crime.txt`, bonus = the node's priority); a set-up order's
    /// `+0x4C..+0x50` go to `h6`.
    fn add_order(&mut self, o: BizOrder) {
        let men = self.h.w.tables.crimes.get(usize::from(o.kind)).map_or(0, |c| c.manpower as u8);
        let pos = crate::behaviour::Pos { x: o.pos.0 as i16, y: o.pos.1 as i16, ..crate::path::NONE };
        self.h.push_order(crate::gang_ai_turn::AiOrder {
            node: self.node,
            kind: o.kind,
            men,
            bonus: self.priority,
            pos,
            area: None,
            serial: [0; 2],
        });
        if o.kind == 9 {
            let k = self.h.orders.len() - 1;
            self.h.h6.push((k, o));
        }
    }
}

impl SetUpWorld for Six<'_, '_> {
    fn rng(&mut self) -> &mut GameRng {
        &mut self.h.w.rng
    }
    fn budget(&self) -> i32 {
        self.allowance()
    }
    fn set_budget(&mut self, v: i32) {
        self.set_allowance(v)
    }
    fn push_order(&mut self, o: BizOrder) {
        self.add_order(o)
    }
    fn econ(&self) -> Econ {
        econ_of(self.h.w, self.h.gi)
    }
    fn tile_pos(&self, t: TileRef) -> (u16, u16) {
        let (x, y) = ref_pos(t);
        (x as u16, y as u16)
    }
    fn tile_land(&self, t: TileRef) -> u8 {
        let (x, y) = ref_pos(t);
        block_land(self.h.w, x, y) >> 4
    }
    fn tile_business(&self, t: TileRef) -> u8 {
        let (x, y) = ref_pos(t);
        WorldScan::plain(self.h.w, self.h.gi).business(x, y)
    }
    fn tile_price(&mut self, t: TileRef) -> i32 {
        let (x, y) = ref_pos(t);
        tile_value(self.h.w, x, y)
    }
    fn tile_setup_price(&mut self, t: TileRef, mode: u8, ty: u8) -> i32 {
        let (x, y) = ref_pos(t);
        setup_price(self.h.w, x, y, mode, ty).unwrap_or(-1)
    }
    fn places(&mut self, pass: u8) -> Vec<Place> {
        let (gi, fix) = (self.h.gi, self.fix_ga17);
        with_scan(self.h.w, gi, |m| if pass == 1 { places_pass1(m, gi as u8) } else { places_pass2(m, fix) })
    }
    fn filter_places(&mut self, places: &mut [Place], ty: u8) {
        let gi = self.h.gi;
        let e = econ_of(self.h.w, gi);
        with_scan(self.h.w, gi, |m| filter_places_kept(m, &e, gi as u8, places, ty))
    }
}

/// Run 82 aj: what [`filter_places_scan`] reads of a tile besides the street test: kind, business, closed and the
/// controlling gang ([`ScanMap::ctrl_gang_at`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct ScanFacts {
    kind: u8,
    business: u8,
    closed: bool,
    ctrl: Option<u8>,
}

/// The facts of the 8 ring tiles of one block (in [`filter_places_scan`]'s order) and what they were read from: the
/// block's version and, per tile, the controller object (index, version) when one was read.
#[derive(Clone)]
struct BlockFacts {
    bver: u64,
    tiles: [ScanFacts; 8],
    objs: [Option<(u32, u64)>; 8],
}

/// Run 82 aj: [`BlockFacts`] by block index, for the city's blocks `src` (`Blocks::id`), the tile links `links`
/// (kept, so the shared map is the same object while it is in use) and the gang slots' bosses `bosses`. Set Up
/// Illegal filters the same places for nine types in a row, and the gangs' turns filter them again and again.
struct FactCache {
    src: u64,
    links: std::sync::Arc<crate::world::fast_hash::LinkMap>,
    bosses: Vec<crate::world::ObjId>,
    blocks: crate::world::fast_hash::FastMap<usize, BlockFacts>,
}

thread_local! {
    static FACTS: std::cell::RefCell<Option<FactCache>> = const { std::cell::RefCell::new(None) };
}

/// `GX_FACTS_VERIFY=1`: every kept [`BlockFacts`] used is checked against a fresh read.
fn facts_verify() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("GX_FACTS_VERIFY").is_ok_and(|v| v != "0" && !v.is_empty()))
}

/// The ring tiles of the block of `p` in [`filter_places_scan`]'s order (in-block x 1..=3 outer, y 1..=3 inner, not
/// the centre).
fn ring_tiles(p: &Place) -> [(i32, i32); 8] {
    let (px, py) = ref_pos(p.tile);
    let (x0, y0) = (px / 5 * 5, py / 5 * 5);
    let mut out = [(0, 0); 8];
    let mut n = 0;
    for a in 1..4 {
        for b in 1..4 {
            if a == 2 && b == 2 {
                continue;
            }
            out[n] = (x0 + a, y0 + b);
            n += 1;
        }
    }
    out
}

impl WorldScan<'_> {
    /// The [`ScanFacts`] of (x, y) and the controller object read for them (index, version).
    fn scan_facts(&self, x: i32, y: i32) -> (ScanFacts, Option<(u32, u64)>) {
        let f = ScanFacts { kind: self.kind(x, y), business: self.business(x, y), closed: self.closed(x, y), ctrl: self.ctrl_gang_at(x, y) };
        let (ax, ay) = self.anchor(x, y);
        let obj = if (1..=10).contains(&self.kind(ax, ay)) {
            self.link(ax, ay).0.obj().map(|o| (o.0, self.w.objects.version(o.index())))
        } else {
            None
        };
        (f, obj)
    }

    fn block_facts(&self, p: &Place, bver: u64) -> BlockFacts {
        let mut b = BlockFacts { bver, tiles: [ScanFacts::default(); 8], objs: [None; 8] };
        for (k, (x, y)) in ring_tiles(p).into_iter().enumerate() {
            (b.tiles[k], b.objs[k]) = self.scan_facts(x, y);
        }
        b
    }
}

/// [`filter_places_scan`] on the World with the tiles' facts kept from call to call ([`FactCache`]): a block's
/// facts are read again when its version, the tile links, the gang slots' bosses or a controller object read for
/// them changed. The street tests (draws) are made as there, in the same order and on the same conditions.
fn filter_places_kept(m: &mut WorldScan, e: &Econ, me: u8, places: &mut [Place], ty: u8) {
    let w = m.w;
    let blocks = &w.game.city.blocks;
    let bosses: Vec<crate::world::ObjId> = w.gangs.iter().map(|g| g.boss).collect();
    let bw = w.game.city.blocks_w as i32;
    FACTS.with(|c| {
        let mut c = c.borrow_mut();
        let ok = c.as_ref().is_some_and(|k| k.src == blocks.id() && std::sync::Arc::ptr_eq(&k.links, &m.links) && k.bosses == bosses);
        if !ok {
            *c = Some(FactCache { src: blocks.id(), links: m.links.clone(), bosses, blocks: Default::default() });
        }
        let cache = c.as_mut().expect("set above");
        for p in places.iter_mut() {
            let (px, py) = ref_pos(p.tile);
            let bi = ((py / 5) * bw + px / 5) as usize;
            let bver = blocks.versions().get(bi).copied().unwrap_or(u64::MAX);
            let fresh = cache.blocks.get(&bi).is_some_and(|b| {
                b.bver == bver && b.objs.iter().all(|o| o.is_none_or(|(i, v)| w.objects.version(i as usize) == v))
            });
            if !fresh {
                let b = m.block_facts(p, bver);
                cache.blocks.insert(bi, b);
            }
            let b = cache.blocks.get(&bi).expect("set above").clone();
            if facts_verify() {
                let now = m.block_facts(p, bver);
                assert_eq!(b.tiles, now.tiles, "GX_FACTS_VERIFY: kept facts of block {bi} differ");
            }
            for (k, (x, y)) in ring_tiles(p).into_iter().enumerate() {
                let f = b.tiles[k];
                let raised = match f.kind {
                    1 => {
                        if m.street(x, y) && f.ctrl == Some(me) && p.kind < 3 {
                            Some(3)
                        } else {
                            None
                        }
                    }
                    3 if m.street(x, y) => {
                        if e.suit(f.business, ty) == 0 {
                            (f.closed && p.kind < 2).then_some(2)
                        } else if f.ctrl == Some(me) {
                            (p.kind < 4).then_some(4)
                        } else {
                            (!matches!(f.ctrl, Some(0..=3)) && p.kind == 0).then_some(1)
                        }
                    }
                    _ => None,
                };
                if let Some(k) = raised {
                    p.kind = k;
                    p.chosen = tile_ref(x, y);
                }
            }
        }
    });
}

/// The positions New HQ's place scans measure from (gang `gi`): the HQ `+0x2D0` (x / y words), then the tiles of
/// list `+0x1FC` (`tiles_1fc`) whose byte `+0x54` (`k2.b_54`) is 10.
pub fn hq_near_world(w: &World, gi: usize) -> Vec<(i16, i16)> {
    let g = crate::week::gang_data(w, gi);
    let mut out = vec![(g.pos_2d0.x as i16, g.pos_2d0.y as i16)];
    for p in &w.gangs[gi].tiles.tiles_1fc {
        let b54 = saved_tile(w, i32::from(p[0]), i32::from(p[1])).and_then(|t| match &t.body {
            TileBody::Kind2 { k2, .. } | TileBody::Kind4 { k2, .. } => Some(k2.b_54),
            _ => None,
        });
        if b54 == Some(HQ_TYPE) {
            out.push(((p[0] as i16), (p[1] as i16)));
        }
    }
    out
}

impl NewHqWorld for Six<'_, '_> {
    fn hq_places(&mut self, pass: u8) -> Vec<Place> {
        let (gi, fix) = (self.h.gi, self.fix_ga17);
        let near = hq_near_world(self.h.w, gi);
        with_scan(self.h.w, gi, |m| if pass == 1 { hq_places_pass1(m, gi as u8, &near) } else { hq_places_pass2(m, &near, fix) })
    }
}

impl BuyLegalWorld for Six<'_, '_> {
    fn rng(&mut self) -> &mut GameRng {
        &mut self.h.w.rng
    }
    fn budget(&self) -> i32 {
        self.allowance()
    }
    fn set_budget(&mut self, v: i32) {
        self.set_allowance(v)
    }
    fn push_order(&mut self, o: BizOrder) {
        self.add_order(o)
    }
    fn econ(&self) -> Econ {
        econ_of(self.h.w, self.h.gi)
    }
    fn owns_most_legal(&mut self) -> bool {
        let gi = self.h.gi;
        with_scan(self.h.w, gi, |m| owns_most_legal_scan(m, gi as u8))
    }
    fn free_legal_nearby(&mut self) -> bool {
        let (gi, fix) = (self.h.gi, self.fix_ga17);
        with_scan(self.h.w, gi, |m| !free_legal_scan(m, true, fix).is_empty())
    }
    fn legal_candidates(&mut self) -> Vec<LegalCandidate> {
        let (gi, fix) = (self.h.gi, self.fix_ga17);
        let list = with_scan(self.h.w, gi, |m| {
            free_legal_scan(m, false, fix).into_iter().map(|(x, y)| (x, y, m.business(x, y))).collect::<Vec<_>>()
        });
        list.into_iter().map(|(x, y, b)| LegalCandidate { pos: (x as u16, y as u16), business: b, price: 0 }).collect()
    }
    fn candidate_price(&mut self, c: &LegalCandidate) -> i32 {
        tile_value(self.h.w, i32::from(c.pos.0), i32::from(c.pos.1))
    }
}

impl crate::gang_ai_turn::WorldHandlers<'_> {
    /// Set Up Illegal (6, [`set_up_illegal`]) on the World (GA17 reproduced).
    pub fn set_up_illegal_node(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        let fix_ga17 = self.fixes.ga17;
        let mut s = Six { h: self, node: node.id as i32, priority: node.priority, fix_ga17 };
        set_up_illegal(tree, node, &mut s)
    }

    /// New HQ (43, [`new_hq`]) on the World (GA17 reproduced).
    pub fn new_hq_node(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        let fix_ga17 = self.fixes.ga17;
        let mut s = Six { h: self, node: node.id as i32, priority: node.priority, fix_ga17 };
        new_hq(tree, node, &mut s)
    }

    /// Buy Legal (3, [`buy_legal`]) on the World (GA17 reproduced).
    pub fn buy_legal_node(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        let fix_ga17 = self.fixes.ga17;
        let mut s = Six { h: self, node: node.id as i32, priority: node.priority, fix_ga17 };
        buy_legal(tree, node, &mut s)
    }
}

#[cfg(test)]
mod b49_tests {
    use super::*;

    /// Run 83: the set-up price of the legal types 30, 31, 38 and 39 reads the byte of a heap pointer past the
    /// illegal records: 62 / 62 / 68 / 68 in the native original (read from its memory at every week start of 11
    /// starts). Skipped without the install.
    #[test]
    fn type_30_reads_the_native_heap_byte() {
        let Some(dir) = std::env::var_os("GANGSTERS_DIR").or_else(|| std::env::var_os("OPENGOC_GAME_DIR")) else { return };
        let game = formats::GameDir::new(std::path::PathBuf::from(dir));
        let Ok(tables) = formats::tables::Tables::load(&game) else { return };
        let Ok(bytes) = std::fs::read(game.path("Saved Games/Week 11.011")) else { return };
        let Ok(save) = formats::save::parse(&bytes) else { return };
        let w = World::from_save(save, tables).after_game_load();
        assert_eq!((illegal_b49(&w, 30), illegal_b49(&w, 31), illegal_b49(&w, 38), illegal_b49(&w, 39)), (62, 62, 68, 68));
    }
}
