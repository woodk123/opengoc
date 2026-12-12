// SPDX-License-Identifier: GPL-3.0-or-later
//! Goal-tree handlers **Elections** (50, 0x6AFA90, the running branches), **Stop Winner** (59, 0x73F0F0) and
//! **Assets** (41, 0x4B3C50) (docs/systems/gang_ai_handlers9.md), written against [`Handlers`] so the emulator
//! oracles (tools/handlers9case.py) can run them with stubbed children.

use crate::election::Election;
use crate::gang_ai_officials::add_child;
use crate::gang_ai_tree::{expand, make_child, subtree_has, GoalNode, GoalTree, Handlers};

pub const ATTACK_ENEMY: u8 = 26;
pub const BRIBE: u8 = 36;
pub const DONATE: u8 = 37;
pub const RECRUIT_LAWYER: u8 = 39;
pub const OBTAIN_INFO: u8 = 29;
pub const PROTECTION: u8 = 18;
pub const GAIN_MONEY: u8 = 1;

/// The gang candidate's person type (gang objects, `+0x0A`).
pub const GANG_TYPE: u8 = 0x1E;

// ---------------------------------------------------------------------------------------------------------------
// Elections (50)

/// A candidate object as Elections reads it through 0x4BC170 (slot → object): its type byte `+0x0A`, its gang index
/// byte `+0xF8` (gangs only) and a tag for a Bribe child (`+0x08` = the object; here its `ObjId` index).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CandidateObj {
    pub kind: u8,
    pub gang: u8,
    pub tag: u32,
}

/// What Elections reads and writes of its gang (gang `+0x10` of the node) and the game.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ElectionsGang {
    /// Gang `+0xF8`.
    pub me: u8,
    /// `Gang_campaign_land_value` 0x6DD210 (sum of the land values of the territory's blocks).
    pub land_value: i32,
    /// `g_const_election_cost_divisor` 0x902814 (Constants.txt, 4).
    pub cost_divisor: i32,
    /// `g_const_election_min_blocks` 0x902894 (Constants.txt, 100).
    pub min_blocks: i32,
    /// `BitGrid_count` of the territory `+0x54C`.
    pub blocks: i32,
    /// `+0x514` cash.
    pub cash: i32,
    /// `+0x518` the planning budget (allowance).
    pub allowance: i32,
    /// `+0x48C` a lawyer.
    pub has_lawyer: bool,
    /// `+0x4CB` running for mayor.
    pub running: bool,
    /// `+0x4BB` stances, `+0x4BF` diplomacy offers, `+0x4C3` last stances, `+0x4C7` stance weights (one per gang
    /// slot, [`crate::gang_slots::MAX_GANGS`] wide since run 82 y; [`ElectionsGang::gangs`] in play).
    pub stance: [u8; crate::gang_slots::MAX_GANGS],
    pub offer: [u8; crate::gang_slots::MAX_GANGS],
    pub last_stance: [u8; crate::gang_slots::MAX_GANGS],
    pub weight: [u8; crate::gang_slots::MAX_GANGS],
    /// The per-gang entries in play (`World::gang_bytes`).
    pub gangs: usize,
}

/// The election object (game `+0x2554`) with its candidate objects: `civilians[k]` = the object in slot `+0x0C` /
/// `+0x10` (type and tag; `None` = empty), the gang slots by gang index ([`Election::gangs`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ElectionView {
    pub e: Election,
    pub civilians: [Option<CandidateObj>; 2],
}

impl ElectionView {
    /// 0x4BC170(slot): slot 1 / 2 = the civilians `+0x0C` / `+0x10`, 3..6 = the gang slots `+0x14..+0x20`, else none.
    pub fn candidate(&self, slot: u8) -> Option<CandidateObj> {
        match slot {
            1 | 2 => self.civilians[usize::from(slot - 1)],
            3..=6 => self.e.gangs[usize::from(slot - 3)].map(|g| CandidateObj { kind: GANG_TYPE, gang: g, tag: 0 }),
            _ => None,
        }
    }
}

/// `Gang_apply_offers` 0x6DDE60 (our name, from what it does; also the 0x4C7 writer list, run 48 C): `+0x4C3` = `+0x4BB`, `+0x4BB` = `+0x4BF` (the offers),
/// `+0x4C7 + g` = 2, 7, 12, 17, 22 by the new stance 0..4 (other values keep the old weight). Called by Elections
/// right after it wrote War into `+0x4BB`, so **the War ends up in `+0x4C3` only** and the stance becomes the offer.
pub fn apply_offers(g: &mut ElectionsGang) {
    g.last_stance = g.stance;
    g.stance = g.offer;
    for k in 0..g.gangs {
        if g.stance[k] <= 4 {
            g.weight[k] = 2 + 5 * g.stance[k];
        }
    }
}

/// 0x4BCC50 (this = the election): the shares (count < 2: all six zeroed; 2: `Two_candidate_shares` 0x4BC1D0; more:
/// `Gang_election_shares` 0x4BC3F0 — both through `shares`), then the leader: the first slot `1..=count` with the
/// strictly highest share (`votes[slot − 1]`); (0, 0) when every share is 0.
pub fn election_leader(v: &mut ElectionView, shares: &mut dyn FnMut(&mut ElectionView)) -> (u8, i32) {
    if v.e.count < 2 {
        v.e.votes = [0; 6];
    } else {
        shares(v);
    }
    let (mut slot, mut best) = (0u8, 0i32);
    for s in 1..=v.e.count {
        // the original reads +0x20 + 4 s, past the six shares for a count above 6
        let x = v.e.votes.get(usize::from(s) - 1).copied().unwrap_or(0);
        if best < x {
            slot = s;
            best = x;
        }
    }
    (slot, best)
}

/// Elections 0x6AFA90 (re-run every turn), a `do { … } while (true)` loop:
///
/// 1. `+0x46` = 1, `+0x44` = 0, cost = land value / divisor.
/// 2. No election (game `+0x2555` = 0): `+0x4CB` = 0, end.
/// 3. Running (`+0x4CB`): allowance −= cost; leader [`election_leader`]; when the leader slot is not ours
///    (0x4BCCC0 = 3 + gang slot): a gang leader (type 0x1E) → our stance towards it = War, [`apply_offers`], and
///    an Attack Enemy (26, byte `+0x08` = its index) child unless the subtree has one; any other leader → a Bribe
///    (36, `+0x08` = the leader) child (kept → `+0x44` = 1; no "already there" test); then a Donate (37) child unless
///    the subtree has one. End.
/// 4. Not running: blocks < min, week > 3 or cash ≤ cost → only the War / Attack Enemy step on a gang leader; end.
///    No lawyer → a Recruit Lawyer (39) child unless the tree has one; end. Else `Election_enter` 0x4BC040; when
///    the leader slot is not ours and our votes (0x4BC1C0: `+0x20 + 4 × slot`) ≤ 4/5 of the leader's →
///    `Election_withdraw` 0x4BC0A0, `+0x4CB` = 0, end; else `+0x4CB` = 1, allowance −= cost and **loop** (so the
///    first week pays the cost twice).
///
/// End: result 2 without children, else 1. Children: kept on 1 (0x677A80), deleted on 0 / 2. The gang and the
/// election are read and written through [`ElectionsWorld`].
///
/// A leader slot 0 (every share 0) would make the original read the type through a null pointer; here that step is
/// skipped. Not reachable (run 49 c2): we only get here as a candidate, and `Election_enter` leaves the count ≥ 2
/// (`Election_withdraw` never takes it below 2; week 0 ends the running first); with 2 the two shares are
/// v1 and 100 − v1, with more `to_percent` makes them add up to 100 over ≥ 500 civilian voters: one is > 0. When `Election_enter` could not add us (four gang
/// candidates already) 0x4BC1C0(0) reads the fourth gang slot pointer `+0x20` as our votes: taken as "more than
/// the leader" when that slot is used (a heap pointer), else 0.
pub fn elections<H: Handlers + ElectionsWorld>(tree: &mut GoalTree, node: &mut GoalNode, h: &mut H) -> u8 {
    let (mut g, mut v) = h.election_load();
    // children read the World (allowance, stances): stored before each one is expanded, reloaded after
    macro_rules! child {
        ($e:expr) => {{
            h.election_store(&g, &v);
            let r = $e;
            (g, v) = h.election_load();
            r
        }};
    }
    loop {
        node.rerun = true;
        node.expanded = false;
        let cost = if g.cost_divisor == 0 { 0 } else { g.land_value.wrapping_div(g.cost_divisor) };
        if v.e.week == 0 {
            g.running = false;
            break;
        }
        if g.running {
            g.allowance = g.allowance.wrapping_sub(cost);
            let mine = v.e.is_candidate(g.me).unwrap_or(0);
            let (leader, _) = election_leader(&mut v, &mut |x| h.election_shares(x));
            if leader != mine {
                match v.candidate(leader) {
                    Some(c) if c.kind == GANG_TYPE => {
                        war_stance(&mut g, c.gang);
                        if !subtree_has(node, ATTACK_ENEMY) {
                            child!(make_child(tree, node, ATTACK_ENEMY, &|n| n.data[0] = c.gang, h));
                        }
                    }
                    Some(c) => {
                        let mut n = tree.new_node(BRIBE);
                        n.data[..4].copy_from_slice(&c.tag.to_le_bytes());
                        if child!(expand(tree, &mut n, h)) == 1 {
                            add_child(tree, node, n);
                            node.expanded = true;
                        } else {
                            tree.delete(n);
                        }
                    }
                    None => {}
                }
                if !subtree_has(node, DONATE) {
                    child!(make_child(tree, node, DONATE, &|_| {}, h));
                }
            }
            break;
        }
        if g.blocks < g.min_blocks || v.e.week > 3 || g.cash <= cost {
            let (leader, _) = election_leader(&mut v, &mut |x| h.election_shares(x));
            if let Some(c) = v.candidate(leader) {
                if c.kind == GANG_TYPE {
                    war_stance(&mut g, c.gang);
                    if !subtree_has(node, ATTACK_ENEMY) {
                        child!(make_child(tree, node, ATTACK_ENEMY, &|n| n.data[0] = c.gang, h));
                    }
                }
            }
            break;
        }
        if !g.has_lawyer {
            if !tree.has(RECRUIT_LAWYER) {
                child!(make_child(tree, node, RECRUIT_LAWYER, &|_| {}, h));
            }
            break;
        }
        v.e.enter(g.me);
        let (leader, leader_votes) = election_leader(&mut v, &mut |x| h.election_shares(x));
        let mine = v.e.is_candidate(g.me).unwrap_or(0);
        if mine != leader {
            let my_votes = if mine == 0 {
                if v.e.gangs[3].is_some() { i32::MAX } else { 0 }
            } else {
                v.e.votes[usize::from(mine) - 1]
            };
            if crate::gang_ai_goals::election_withdraws(my_votes, leader_votes) {
                v.e.withdraw(g.me);
                g.running = false;
                break;
            }
        }
        g.running = true;
        g.allowance = g.allowance.wrapping_sub(cost);
    }
    h.election_store(&g, &v);
    if node.children.is_empty() { 2 } else { 1 }
}

/// Where Elections reads and writes its gang and the election object: loaded at the start, stored before each
/// child is expanded (the children read the World) and reloaded after, stored at the end.
pub trait ElectionsWorld {
    fn election_load(&mut self) -> (ElectionsGang, ElectionView);
    fn election_store(&mut self, g: &ElectionsGang, v: &ElectionView);
    /// `Two_candidate_shares` 0x4BC1D0 (count 2) / `Gang_election_shares` 0x4BC3F0 (count > 2) into `v.e.votes`.
    fn election_shares(&mut self, v: &mut ElectionView);
}

/// Elections' step against a leading gang `t` (before its Attack Enemy child): stance `+0x4BB + t` = 4 (War),
/// then [`apply_offers`].
fn war_stance(g: &mut ElectionsGang, t: u8) {
    if let Some(s) = g.stance.get_mut(usize::from(t)) {
        *s = 4;
    }
    apply_offers(g);
}

// ---------------------------------------------------------------------------------------------------------------
// Elections on the World

use crate::world::{ObjId, Ref, World};

fn bit(g: &formats::save::objects::BitGrid, i: usize) -> bool {
    i < (g.w * g.h) as usize && g.data.get(i >> 3).is_some_and(|b| b & (0x80 >> (i & 7)) != 0)
}

/// The candidate slots of the election object: chunk 12's game references `g_2554` (`0x4BBEA0`: `+0x0C`, `+0x10`
/// civilians, `+0x14..+0x20` gangs) — **they are saved** (the refs pass), only chunk 23 itself lacks them.
fn candidate_slots(w: &World) -> [Option<ObjId>; 6] {
    let mut out = [None; 6];
    for l in w.game_links.iter().filter(|l| l.field == "g_2554") {
        if let Some(s) = out.get_mut(l.at[0] as usize) {
            *s = l.target.obj();
        }
    }
    out
}

/// [`ElectionsGang`] and [`ElectionView`] of gang `gi` on the World. A gang slot whose object is not one of the
/// four gangs' objects is dropped. Not reachable in play (run 49 c): the only writer `Election_enter` 0x4BC040 is
/// called with a gang (0x6AFB3B `GoalElections`, EBX = the gang; 0x75EA16 the lawyer's run for office, EDI = the
/// gang whose `+0x4CB` it sets); only the game loader could store something else.
pub fn election_load(w: &World, gi: usize) -> (ElectionsGang, ElectionView) {
    let g = crate::week::gang_data(w, gi);
    let grid = crate::week::territory_grid(g);
    let blocks = (0..(grid.w * grid.h) as usize).filter(|&i| bit(grid, i)).count() as i32;
    let bw = w.game.city.blocks_w as usize;
    let land = crate::gang_week::campaign_land_value(
        (0..w.game.city.blocks.len()).map(|k| {
            let (x, y) = (k % bw, k / bw);
            x < grid.w as usize && y < grid.h as usize && bit(grid, y * grid.w as usize + x)
        }),
        w.game.city.blocks.iter().map(|b| b.b_68),
    );
    // run 82 f: `election_min_blocks` × the area on a Fan large city (owner answer Q4: 400 on Huge)
    let k = w.constants_of_size();
    let eg = ElectionsGang {
        me: gi as u8,
        land_value: land,
        cost_divisor: k.election_cost_divisor,
        min_blocks: k.election_min_blocks,
        blocks,
        cash: g.cash as i32,
        allowance: g.allowance as i32,
        has_lawyer: !w.obj(w.gangs[gi].boss).child_list("t1b").is_empty(),
        running: g.running_for_mayor != 0,
        stance: g.stance.bytes(),
        offer: g.diplomacy_offer.bytes(),
        last_stance: g.last_stance.bytes(),
        weight: g.stance_weight.bytes(),
        gangs: w.gang_bytes(),
    };
    let c = &w.game.chunk23;
    let slots = candidate_slots(w);
    let mut e = Election {
        week: c.g_2555,
        hold: c.packed & 0x80 != 0,
        count: c.packed & 0x7F,
        ..Default::default()
    };
    for k in 0..6 {
        e.votes[k] = i32::from_le_bytes(c.g_2578[4 * k..4 * k + 4].try_into().unwrap());
    }
    let mut v = ElectionView::default();
    for k in 0..2 {
        if let Some(o) = slots[k] {
            e.civilians[k] = Some(o.0);
            let kind = w.obj(o).class.type_id().unwrap_or(0);
            v.civilians[k] = Some(CandidateObj { kind, gang: 0, tag: o.0 });
        }
    }
    for k in 0..4 {
        e.gangs[k] = slots[2 + k].and_then(|o| w.gangs.iter().position(|s| s.boss == o)).map(|i| i as u8);
    }
    v.e = e;
    (eg, v)
}

/// Writes [`election_load`]'s values back (gang `+0x4BB..+0x4CB`, `+0x518`; chunk 23 count / shares and the
/// candidate references).
pub fn election_store(w: &mut World, gi: usize, eg: &ElectionsGang, v: &ElectionView) {
    let gangs: Vec<ObjId> = w.gangs.iter().map(|s| s.boss).collect();
    let g = crate::week::gang_data_mut(w, gi);
    g.allowance = eg.allowance as u32;
    g.running_for_mayor = u8::from(eg.running);
    g.stance = crate::gang_slots::GangBytes(eg.stance);
    g.diplomacy_offer = crate::gang_slots::GangBytes(eg.offer);
    g.last_stance = crate::gang_slots::GangBytes(eg.last_stance);
    g.stance_weight = crate::gang_slots::GangBytes(eg.weight);
    let c = &mut w.game.chunk23;
    c.packed = (c.packed & 0x80) | (v.e.count & 0x7F);
    for k in 0..6 {
        c.g_2578[4 * k..4 * k + 4].copy_from_slice(&v.e.votes[k].to_le_bytes());
    }
    let targets: Vec<Ref> = (0..6)
        .map(|k| {
            let o = if k < 2 { v.e.civilians[k].map(ObjId) } else { v.e.gangs[k - 2].and_then(|i| gangs.get(usize::from(i)).copied()) };
            o.map_or(Ref::Null, Ref::To)
        })
        .collect();
    for l in w.game_links.iter_mut().filter(|l| l.field == "g_2554") {
        if let Some(&t) = targets.get(l.at[0] as usize) {
            l.target = t;
        }
    }
}

impl ElectionsWorld for crate::gang_ai_turn::WorldHandlers<'_> {
    fn election_load(&mut self) -> (ElectionsGang, ElectionView) {
        election_load(self.w, self.gi)
    }
    fn election_store(&mut self, g: &ElectionsGang, v: &ElectionView) {
        election_store(self.w, self.gi, g, v)
    }
    /// Count 2: `Two_candidate_shares` 0x4BC1D0 ([`two_candidate_shares_world`] with the filter 0x4BC9C0) into
    /// shares 0 / 1. Count > 2: `Gang_election_shares` 0x4BC3F0 ([`crate::election_shares::shares_world`], all six
    /// shares; left as they are when a civilian candidate is missing).
    fn election_shares(&mut self, v: &mut ElectionView) {
        if v.e.count > 2 {
            if let Some(s) = crate::election_shares::shares_world(self.w, &v.e) {
                v.e.votes = s;
            }
            return;
        }
        if v.e.count != 2 {
            return;
        }
        let Some(civ1) = candidate_slots(self.w)[0] else { return };
        if let Some((a, b)) = two_candidate_shares_world(self.w, civ1) {
            v.e.votes[0] = a;
            v.e.votes[1] = b;
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Stop Winner (59)

use crate::rng::GameRng;

/// The target gang t (byte `+0x08`) as Stop Winner reads it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StopTarget {
    /// `+0x24 & 0x38000000` clear.
    pub alive: bool,
    /// `BitGrid_count` of its territory `+0x54C`.
    pub blocks: i32,
    /// `Gang_net_worth` 0x6DD2A0 (read only in objective 2 while alive; the World computes it only then).
    pub net_worth: i32,
    /// `+0x4CB` running for mayor.
    pub running: bool,
    /// `+0x48C` its lawyer: position bytes `+0x04..+0x09` and a tag for the kill order's `+0x20`.
    pub lawyer: Option<([u8; 6], u32)>,
    /// `+0x4E8` (weeks with a lawyer, game-end code 4).
    pub lawyer_weeks: i32,
    /// Counts of its lists `+0x1DC` (legal kind 3/9 tiles; `+0x1E8`) and `+0x1FC` (kind-2 tiles; `+0x208`).
    pub legal_count: i32,
    pub illegal_count: i32,
}

/// What Stop Winner reads besides the target.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StopWinnerInput {
    /// `Game_gang_by_index` 0x666AC0(t) (game `+0x1FC + 4 t`, null for t ≥ 4).
    pub target: Option<StopTarget>,
    /// Game `+0x25A8` objective (1 blocks, 2 money), `+0x25AC` block goal, `+0x25B0` money goal.
    pub mode: u8,
    pub goal_blocks: i32,
    pub goal_money: i32,
    /// Our stance towards t (`+0x4BB + t`).
    pub stance: u8,
    /// Our intel record on t (`+0x5A4 + 0x94 t`): positions (`+0x04/+0x05`) of the entries of the lists `+0x34`
    /// (legal businesses) and `+0x14` (illegal ones), and `BitGrid_count` of the block grid `+0x04`.
    pub legal: Vec<(u16, u16)>,
    pub illegal: Vec<(u16, u16)>,
    pub intel_blocks: i32,
}

/// An order of Stop Winner (all with the node's priority −4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwOrder {
    /// `GangPlan_block_orders` 0x6753B0 over the intel grid `+0x04` of t: `kind` 18 (extort) scaled to a 200 × 160
    /// tile grid (0x412BE0) when `tiles`, else 12 (explore) on the 40 × 32 block grid itself (0x4121D0 copy).
    Blocks { kind: u8, tiles: bool },
    /// `GangPlan_patrol_orders` 0x675A30 over the intel grid (block grid), at most 8 blocks per order.
    Patrols,
    /// A torch (28) / bomb (25) order at `+0x18/+0x1A` = (x, y) of an intel-list entry.
    At { kind: u8, x: u16, y: u16 },
    /// A kill order (26) on t's lawyer: `+0x18..+0x1D` = the lawyer's `+0x04..+0x09`, `+0x20` = the lawyer.
    Kill { pos: [u8; 6], target: u32 },
}

/// `kind` orders at the entries of the legal list, then of the illegal list, with **one counter for both**: each
/// list is walked with a do-while (its first entry is always taken when the list is not empty), going on while
/// fewer than 27 orders were made.
fn list_orders(kind: u8, inp: &StopWinnerInput, out: &mut Vec<SwOrder>) {
    let mut n = 0;
    for list in [&inp.legal, &inp.illegal] {
        for (i, &(x, y)) in list.iter().enumerate() {
            if i > 0 && n >= 27 {
                break;
            }
            out.push(SwOrder::At { kind, x, y });
            n += 1;
        }
    }
}

/// Stop Winner 0x73F0F0 (node 59, child of Attack Enemy; target t = byte `+0x08`). With t's gang present and alive:
/// priority `+0x40` = −4, then
/// 1. objective 1 and t's blocks > goal × 80 / 100: stance Cease Fire (2) → extort (block orders 18) t's known
///    territory, `+0x44` = 1; Aggression / War (3, 4) → `rand() & 1`: 0 the same, 1 torch (28) t's known businesses
///    ([`list_orders`]), `+0x44` = 1; other stances nothing. **Else** objective 2 and t's net worth > goal × 80 / 100:
///    `rand() & 1`: 0 patrols over t's known blocks, 1 bombs (25) on its known businesses; `+0x44` = 1.
/// 2. t running for mayor (`+0x4CB`): `rand() % 3`: 0 extort its known territory; 1 a kill order (26) on its lawyer
///    — **without a lawyer this falls through to case 2** —; 2 bombs on its known businesses; `+0x44` = 1.
/// 3. t's `+0x4E8` > 0: `rand() % 3`: 0 patrols, 1 bombs, 2 explore (block orders 12) its known blocks; `+0x44` = 1.
///
/// Then (also with a dead target) unless the subtree has an Obtain Info (29): when t has more legal or more illegal
/// businesses than our intel lists hold, or more blocks than our intel grid, an Obtain Info child (byte `+0x08` =
/// t | 0x40): 1 → kept, `+0x44` = 1; 2 → `+0x44` = 1, deleted; 0 → deleted. **Original bug**: without a gang in
/// slot t that test reads through a null pointer (here: no child). End: children → `+0x44` = 1, result 1; else 2
/// when `+0x44`, else 0. `+0x44` is never cleared.
pub fn stop_winner(
    tree: &mut GoalTree,
    node: &mut GoalNode,
    inp: &StopWinnerInput,
    rng: &mut GameRng,
    h: &mut dyn Handlers,
) -> (u8, Vec<SwOrder>) {
    let out = stop_winner_orders(node, inp, rng);
    (stop_winner_finish(tree, node, inp, h), out)
}

/// The order part of [`stop_winner`] (all its draws).
pub fn stop_winner_orders(node: &mut GoalNode, inp: &StopWinnerInput, rng: &mut GameRng) -> Vec<SwOrder> {
    let mut out = vec![];
    if let Some(tg) = inp.target.as_ref().filter(|tg| tg.alive) {
        node.priority = -4;
        if inp.mode == 1 {
            if inp.goal_blocks.wrapping_mul(80) / 100 < tg.blocks {
                let torch = match inp.stance {
                    2 => Some(false),
                    3 | 4 => Some(rng.next() & 1 != 0),
                    _ => None,
                };
                match torch {
                    Some(false) => out.push(SwOrder::Blocks { kind: 18, tiles: true }),
                    Some(true) => list_orders(28, inp, &mut out),
                    None => {}
                }
                if torch.is_some() {
                    node.expanded = true;
                }
            }
        } else if inp.mode == 2 && inp.goal_money.wrapping_mul(80) / 100 < tg.net_worth {
            if rng.next() & 1 == 0 {
                out.push(SwOrder::Patrols);
            } else {
                list_orders(25, inp, &mut out);
            }
            node.expanded = true;
        }
        if tg.running {
            match rng.next() % 3 {
                0 => out.push(SwOrder::Blocks { kind: 18, tiles: true }),
                1 if tg.lawyer.is_some() => {
                    let (pos, target) = tg.lawyer.unwrap();
                    out.push(SwOrder::Kill { pos, target });
                }
                _ => list_orders(25, inp, &mut out),
            }
            node.expanded = true;
        }
        if tg.lawyer_weeks > 0 {
            match rng.next() % 3 {
                0 => out.push(SwOrder::Patrols),
                1 => list_orders(25, inp, &mut out),
                _ => out.push(SwOrder::Blocks { kind: 12, tiles: false }),
            }
            node.expanded = true;
        }
    }
    out
}

/// The Obtain Info child and the result of [`stop_winner`] (no draws of its own).
pub fn stop_winner_finish(tree: &mut GoalTree, node: &mut GoalNode, inp: &StopWinnerInput, h: &mut dyn Handlers) -> u8 {
    let t = node.data[0];
    if !subtree_has(node, OBTAIN_INFO) {
        let need = inp.target.as_ref().is_some_and(|tg| {
            !(tg.legal_count <= inp.legal.len() as i32
                && tg.illegal_count <= inp.illegal.len() as i32
                && tg.blocks <= inp.intel_blocks)
        });
        if need {
            let mut n = tree.new_node(OBTAIN_INFO);
            n.data[0] = t | 0x40;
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
    }
    if !node.children.is_empty() {
        node.expanded = true;
        1
    } else if node.expanded {
        2
    } else {
        0
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Stop Winner on the World

/// [`StopWinnerInput`] of gang `gi`'s Stop Winner node with target `t` on the World. `intel` = our intel record on
/// t (`+0x5A4 + 0x94 t`: lists `+0x14` / `+0x34`, grid `+0x04`; `crate::gang_intel`, rebuilt at the start of the
/// tree turn; `None` = empty). Gang_net_worth (with its `+0x56` side effect) runs only in objective 2 for a live
/// target, as in the original.
pub fn stop_winner_input(w: &mut World, gi: usize, t: u8, intel: Option<&crate::gang_intel::IntelRecord>) -> StopWinnerInput {
    let set = w.game.settings.g_25a8;
    let ti = usize::from(t);
    let mode = set[0] as u8;
    let stance = if ti < w.gang_bytes() { crate::week::gang_data(w, gi).stance[ti] } else { 0 };
    let target = (ti < 4 && ti < w.gangs.len()).then(|| {
        let d = crate::week::gang_data(w, ti);
        let grid = crate::week::territory_grid(d);
        let blocks = (0..(grid.w * grid.h) as usize).filter(|&i| bit(grid, i)).count() as i32;
        let alive = !crate::week::gang_out_flags(d);
        let running = d.running_for_mayor != 0;
        let lawyer_weeks = d.lawyer_weeks as i32;
        let lawyer = w.obj(w.gangs[ti].boss).child_list("t1b").first().and_then(|&a| {
            crate::message_log::pos_of(w, a).map(|p| {
                let (x, y) = (p.x.to_le_bytes(), p.y.to_le_bytes());
                ([x[0], x[1], y[0], y[1], p.sx as u8, p.sy as u8], a.0)
            })
        });
        let tiles = &w.gangs[ti].tiles;
        StopTarget {
            alive,
            blocks,
            net_worth: 0,
            running,
            lawyer,
            lawyer_weeks,
            legal_count: tiles.tiles_1dc.len() as i32,
            illegal_count: tiles.tiles_1fc.len() as i32,
        }
    });
    let mut target = target;
    if let Some(tg) = target.as_mut() {
        if mode == 2 && tg.alive {
            tg.net_worth = crate::week::net_worth(w, ti).total();
        }
    }
    StopWinnerInput {
        target,
        mode,
        goal_blocks: set[1] as i32,
        goal_money: set[2] as i32,
        stance,
        legal: intel.map_or(vec![], |r| r.legal.clone()),
        illegal: intel.map_or(vec![], |r| r.illegal.clone()),
        intel_blocks: intel.map_or(0, |r| r.blocks()),
    }
}

/// Stop Winner on the World ([`stop_winner_input`], the game's random generator); its orders on the planning list:
/// the kill order (26) at the lawyer with `h3.targets` = the lawyer's `ObjId` index, torch / bomb orders at their
/// places, block orders (18 on the intel grid scaled to tiles, 12 on the block grid) through
/// `gang_ai_handlers7::block_orders_world` (manpower 1), patrol orders through `gang_ai_patrol::patrol_orders`
/// 0x675A30 (8 blocks each, manpower 2).
pub fn stop_winner_world(h: &mut crate::gang_ai_turn::WorldHandlers<'_>, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
    let intel = h.h3.intel.get(usize::from(node.data[0])).cloned();
    let inp = stop_winner_input(h.w, h.gi, node.data[0], intel.as_ref());
    let mut rng = h.w.rng;
    let orders = stop_winner_orders(node, &inp, &mut rng);
    h.w.rng = rng;
    for o in orders {
        let (kind, pos, target) = match o {
            SwOrder::At { kind, x, y } => (kind, crate::behaviour::Pos { x: x as i16, y: y as i16, ..crate::path::NONE }, None),
            SwOrder::Kill { pos, target } => {
                let p = crate::behaviour::Pos {
                    x: i16::from_le_bytes([pos[0], pos[1]]),
                    y: i16::from_le_bytes([pos[2], pos[3]]),
                    sx: pos[4] as i8,
                    sy: pos[5] as i8,
                };
                (26, p, Some(target))
            }
            SwOrder::Blocks { kind, tiles } => {
                let Some(r) = intel.as_ref() else { continue };
                let g = if tiles {
                    // exe hard-codes the size: `BitGrid_alloc(0xC8, 0xA0)` at 0x73F75B / 0x73FA58 (run 80 h); run 82 f:
                    // the rule size (the same unless a Fan large city)
                    let mut t = h.w.rule_size().tile_grid();
                    crate::plans::gscale(&mut t, &r.grid);
                    t
                } else {
                    r.grid.clone()
                };
                let (id, bonus) = (node.id as i32, node.priority);
                let b = crate::gang_ai_handlers7::block_orders_world(h.w, h.gi, kind, g);
                h.push_block_orders(b, |area| crate::gang_ai_turn::AiOrder { node: id, kind, men: 1, bonus, pos: crate::path::NONE, area: Some(area), serial: [0; 2] });
                continue;
            }
            SwOrder::Patrols => {
                // GangPlan_patrol_orders 0x675A30 over a copy of the intel grid, 8 blocks per order
                let Some(r) = intel.as_ref() else { continue };
                for area in crate::gang_ai_patrol::patrol_orders_opt(&r.grid, 8, h.fixes.ga23) {
                    let (kind, men) = (crate::gang_ai_patrol::PATROL, crate::gang_ai_patrol::PATROL_MEN);
                    h.push_block_order(crate::gang_ai_turn::AiOrder { node: node.id as i32, kind, men, bonus: node.priority, pos: crate::path::NONE, area: Some(area), serial: [0; 2] });
                }
                continue;
            }
        };
        let men = h.w.tables.crimes.get(usize::from(kind)).map_or(0, |c| c.manpower as u8);
        h.push_order(crate::gang_ai_turn::AiOrder { node: node.id as i32, kind, men, bonus: node.priority, pos, area: None, serial: [0; 2] });
        if let Some(t) = target {
            h.h3.targets.push((h.orders.len() - 1, t));
        }
    }
    stop_winner_finish(tree, node, &inp, h)
}

// ---------------------------------------------------------------------------------------------------------------
// Assets (41)

/// A reporter (game list `+0x44`, any type) or religious leader (type 0x18 of game list `+0x04`) as Assets reads
/// him for its bribe.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AssetsPerson {
    /// Tag of the person (the bribe order's `+0x20`).
    pub tag: u32,
    /// Type byte `+0x0A`: 0x23 (reporter) → place `+0xCC`, radius 50 tiles; else place `+0x70`, radius 25.
    pub kind: u8,
    /// That place, 6 bytes (x i16, y i16, sub-tile bytes).
    pub pos: [u8; 6],
    /// `Actor_hostility` 0x5A2AB0: byte `+0x18 + our index`.
    pub hostility: u8,
    /// vt `+0x64(our index)`: his price.
    pub price: i32,
}

/// What Assets' own part reads, after its five upkeep steps ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetsInput {
    /// `+0x4BA` temper.
    pub temper: u8,
    /// Our territory `+0x54C` (block grid, 40 × 32).
    pub territory: formats::save::objects::BitGrid,
    /// The reporters (list `+0x44` order) then the religious leaders (list `+0x04` order) not already listed.
    pub people: Vec<AssetsPerson>,
    /// `Gang_wage_bill` 0x6D3B20, `+0x4F4` (illegal income), `+0x4F0` (legal income).
    pub wage_bill: i32,
    pub illegal_income: i32,
    pub legal_income: i32,
}

/// The bribe order (17) of Assets: `+0x18..+0x1D` = the person's place, `+0x20` = him, `+0x24` = the price.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetsBribe {
    pub pos: [u8; 6],
    pub target: u32,
    pub price: i32,
}

/// Keep the Assets bribe's target and `+0x24` price in the same side data consumed by `Gang_ai_plan`.
fn record_assets_bribe(extra: &mut crate::gang_ai_handlers3::Extra, order: usize, bribe: &AssetsBribe) {
    extra.targets.push((order, bribe.target));
    extra.money.push((order, bribe.price));
}

/// The parts of Assets that read or change the World (the five upkeep steps are not ported: `TODO`).
pub trait AssetsWorld: Handlers {
    /// `GangAssets_lawyer_upkeep` 0x4B4AE0, `GangAssets_wages` 0x4B4D40, `GangAssets_run_businesses` 0x4B5AF0.
    fn assets_lawyer_upkeep(&mut self, node: &mut GoalNode);
    fn assets_wages(&mut self, node: &mut GoalNode);
    fn assets_run_businesses(&mut self, node: &mut GoalNode);
    /// `GangAssets_hq_safety` 0x4B5DA0 (may make a New HQ (43) child).
    fn assets_hq_safety(&mut self, tree: &mut GoalTree, node: &mut GoalNode);
    /// `GangAssets_racket_upkeep` 0x4B4500: > 0 when it acted (then the bribe step runs).
    fn assets_racket_upkeep(&mut self, node: &mut GoalNode) -> i32;
    fn assets_input(&mut self) -> AssetsInput;
    /// Gang `+0x518`.
    fn assets_allowance(&mut self) -> i32;
    fn assets_set_allowance(&mut self, v: i32);
    /// The bribe order (17) made by the bribe step (`GangPlan_new_order` 0x6751F0 at once, so before any order of
    /// step 4's Gain Money child; run 46 J, AI fuzz cases `pv_*`). Default: nothing.
    fn assets_bribe_order(&mut self, _node: &GoalNode, _b: &AssetsBribe) {}
}

/// `BitGrid_scale_from` 0x412BE0 of a block grid onto a 200 × 160 tile grid (block (x, y) → its 5 × 5 tiles), the
/// rectangle `x0..=x1 × y0..=y1` (0x413020, clipped), and the number of tiles in both.
pub fn territory_tiles_in_rect(territory: &formats::save::objects::BitGrid, x0: i32, y0: i32, x1: i32, y1: i32) -> i32 {
    let (bw, bh) = (territory.w as i32, territory.h as i32);
    // exe hard-codes the size: 0x4B3C76 builds both grids with `BitGrid_ctor(0xC8, 0xA0)` (0x4B3C7B / 0x4B3C93, run 80 h);
    // run 82 f: the rule size of the territory's city (the same unless a Fan large city)
    let rule = crate::map_size::MapSize::new(territory.w, territory.h).rule_size();
    let (tw, th) = (rule.tiles_w() as i32, rule.tiles_h() as i32);
    let mut n = 0;
    for y in y0.max(0)..=y1.min(th - 1) {
        for x in x0.max(0)..=x1.min(tw - 1) {
            let (bx, by) = (x * bw / tw, y * bh / th);
            if bx < bw && by < bh && bit(territory, (by * bw + bx) as usize) {
                n += 1;
            }
        }
    }
    n
}

/// Assets 0x4B3C50 (re-run every turn: `+0x46` = 1, `+0x44` = 0; result always 1):
/// 1. a Protection (18) child: 1 → kept, `+0x44` = 1; 2 → deleted, `+0x44` = 0; 0 → deleted;
/// 2. the five upkeep steps ([`AssetsWorld`]);
/// 3. when the racket upkeep acted (> 0): among the people of [`AssetsInput::people`] with
///    `hostility − 32 × temper > 160` the one whose square (place ± radius) covers most tiles of our territory
///    (strictly more; at least one) is bribed: price < allowance → allowance −= price, bribe order (17); else a Gain
///    Money (1, `+0x08` = price) child: 1 → kept, `+0x44` = 1 and **step 4 is skipped**; 2 → deleted, `+0x44` = 0,
///    step 4 skipped; 0 → deleted;
/// 4. [`crate::gang_ai_goals::assets_wants_money`] (GA7: low bytes) with "the subtree has a Gain Money" → a Gain
///    Money (1, `+0x08` = 10 000 000) child, kept on 1 (`+0x44` untouched), deleted on 0 / 2.
pub fn assets<H: AssetsWorld>(tree: &mut GoalTree, node: &mut GoalNode, h: &mut H, fix_ga7: bool) -> (u8, Option<AssetsBribe>) {
    assets_opt(tree, node, h, fix_ga7, false)
}

/// [`assets`] with GA21: no new Protection child (and `+0x44` untouched by that step) while `tree.has(18)`.
pub fn assets_opt<H: AssetsWorld>(tree: &mut GoalTree, node: &mut GoalNode, h: &mut H, fix_ga7: bool, fix_ga21: bool) -> (u8, Option<AssetsBribe>) {
    let was_expanded = node.expanded;
    node.rerun = true;
    node.expanded = false;
    if fix_ga21 && tree.has(PROTECTION) {
        node.expanded = was_expanded;
    } else {
        let mut n = tree.new_node(PROTECTION);
        match expand(tree, &mut n, h) {
            1 => {
                add_child(tree, node, n);
                node.expanded = true;
            }
            2 => {
                tree.delete(n);
                node.expanded = false;
            }
            _ => tree.delete(n),
        }
    }
    h.assets_lawyer_upkeep(node);
    h.assets_wages(node);
    h.assets_run_businesses(node);
    h.assets_hq_safety(tree, node);
    let acted = h.assets_racket_upkeep(node);
    let mut bribe = None;
    let inp = h.assets_input();
    if acted > 0 {
        let mut best: Option<(&AssetsPerson, i32)> = None;
        for p in &inp.people {
            if i32::from(p.hostility) - 32 * i32::from(inp.temper) <= 160 {
                continue;
            }
            let r = if p.kind == 0x23 { 50 } else { 25 };
            let x = i32::from(i16::from_le_bytes([p.pos[0], p.pos[1]]));
            let y = i32::from(i16::from_le_bytes([p.pos[2], p.pos[3]]));
            let c = territory_tiles_in_rect(&inp.territory, x - r, y - r, x + r, y + r);
            if c > 0 && best.is_none_or(|(_, b)| b < c) {
                best = Some((p, c));
            }
        }
        if let Some((p, _)) = best {
            let allowance = h.assets_allowance();
            if p.price < allowance {
                h.assets_set_allowance(allowance - p.price);
                let b = AssetsBribe { pos: p.pos, target: p.tag, price: p.price };
                h.assets_bribe_order(node, &b);
                bribe = Some(b);
            } else {
                let mut n = tree.new_node(GAIN_MONEY);
                n.data[..4].copy_from_slice(&p.price.to_le_bytes());
                match expand(tree, &mut n, h) {
                    1 => {
                        add_child(tree, node, n);
                        node.expanded = true;
                        return (1, None);
                    }
                    2 => {
                        tree.delete(n);
                        node.expanded = false;
                        return (1, None);
                    }
                    _ => tree.delete(n),
                }
            }
        }
    }
    let has_gm = subtree_has(node, GAIN_MONEY);
    if crate::gang_ai_goals::assets_wants_money(inp.wage_bill, inp.illegal_income, inp.legal_income, has_gm, fix_ga7) {
        make_child(tree, node, GAIN_MONEY, &|n| n.data[..4].copy_from_slice(&10_000_000i32.to_le_bytes()), h);
    }
    (1, bribe)
}

// ---------------------------------------------------------------------------------------------------------------
// Assets on the World

/// All five upkeep steps run on the World: lawyer upkeep 0x4B4AE0 ([`lawyer_upkeep_world`]), wages 0x4B4D40 and
/// run businesses 0x4B5AF0 ([`crate::gang_assets`]), HQ safety 0x4B5DA0 with its moves, racket upkeep 0x4B4500;
/// the bribe step's people come from [`crate::gang_assets::assets_people`].
impl AssetsWorld for crate::gang_ai_turn::WorldHandlers<'_> {
    fn assets_lawyer_upkeep(&mut self, _: &mut GoalNode) {
        lawyer_upkeep_world(self.w, self.gi);
    }
    /// `GangAssets_wages` 0x4B4D40: [`crate::gang_assets::wages_world`].
    fn assets_wages(&mut self, _: &mut GoalNode) {
        crate::gang_assets::wages_world(self.w, self.gi);
    }
    /// `GangAssets_run_businesses` 0x4B5AF0: [`crate::gang_assets::run_businesses_world`]; its own-business
    /// orders (2) go on the planning list.
    fn assets_run_businesses(&mut self, node: &mut GoalNode) {
        for (x, y) in crate::gang_assets::run_businesses_world(self.w, self.gi) {
            let men = self.w.tables.crimes.get(2).map_or(0, |c| c.manpower as u8);
            let pos = crate::behaviour::Pos { x: x as i16, y: y as i16, ..crate::path::NONE };
            self.push_order(crate::gang_ai_turn::AiOrder { node: node.id as i32, kind: 2, men, bonus: node.priority, pos, area: None, serial: [0; 2] });
        }
    }
    /// [`hq_safety`] on the World, then its moves: [`move_hq`] (0x6DBC70) / [`move_hideaway`] (0x6DBC40) to the
    /// chosen tile of list `+0x1FC`. (The original moves inside the loop, before it looks at the hideaway; the
    /// hideaway test reads the tiles only, which the HQ move does not change, so applying both after is the same.)
    fn assets_hq_safety(&mut self, tree: &mut GoalTree, node: &mut GoalNode) {
        let inp = hq_safety_input(self.w, self.gi);
        let fix = self.fixes.ga19;
        let m = hq_safety_opt(tree, node, &inp, self, fix);
        let list = hq_list_positions(self.w, self.gi);
        if let Some(&[x, y]) = m.hq.and_then(|i| list.get(i)) {
            move_hq(self.w, self.gi, x, y);
        }
        if let Some(&[x, y]) = m.hideaway.and_then(|i| list.get(i)) {
            move_hideaway(self.w, self.gi, x, y);
        }
    }
    /// [`racket_upkeep_world`] (0x4B4500).
    fn assets_racket_upkeep(&mut self, node: &mut GoalNode) -> i32 {
        racket_upkeep_world(self, node)
    }
    /// The bribe order (17) on the planning list: preserve its target and `+0x24` price for the `OrderCard` built
    /// later by `Gang_ai_plan`.
    fn assets_bribe_order(&mut self, node: &GoalNode, b: &AssetsBribe) {
        let men = self.w.tables.crimes.get(17).map_or(0, |c| c.manpower as u8);
        let pos = crate::behaviour::Pos {
            x: i16::from_le_bytes([b.pos[0], b.pos[1]]),
            y: i16::from_le_bytes([b.pos[2], b.pos[3]]),
            sx: b.pos[4] as i8,
            sy: b.pos[5] as i8,
        };
        self.push_order(crate::gang_ai_turn::AiOrder { node: node.id as i32, kind: 17, men, bonus: node.priority, pos, area: None, serial: [0; 2] });
        record_assets_bribe(&mut self.h3, self.orders.len() - 1, b);
    }
    fn assets_input(&mut self) -> AssetsInput {
        let w = &*self.w;
        let g = crate::week::gang_data(w, self.gi);
        AssetsInput {
            temper: g.personality[6],
            territory: crate::week::territory_grid(g).clone(),
            people: crate::gang_assets::assets_people(w, self.gi),
            wage_bill: crate::hoods::wage_bill(w, w.gangs[self.gi].boss),
            illegal_income: g.illegal_income as i32,
            legal_income: g.legal_income as i32,
        }
    }
    fn assets_allowance(&mut self) -> i32 {
        crate::week::gang_data(self.w, self.gi).allowance as i32
    }
    fn assets_set_allowance(&mut self, v: i32) {
        crate::week::gang_data_mut(self.w, self.gi).allowance = v as u32;
    }
}

/// Assets on the World: [`assets`] (GA7 kept); its bribe order (17) is made in the step
/// ([`AssetsWorld::assets_bribe_order`]).
pub fn assets_world(h: &mut crate::gang_ai_turn::WorldHandlers<'_>, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
    let fix_ga7 = h.fixes.ga7;
    let fix_ga21 = h.fixes.ga21;
    assets_opt(tree, node, h, fix_ga7, fix_ga21).0
}

// ---------------------------------------------------------------------------------------------------------------
// Assets: HQ safety (0x4B5DA0)

pub const MOVE_HQ: u8 = 42;
pub const NEW_HQ: u8 = 43;
pub const MOVE_HIDEAWAY: u8 = 44;

/// A kind-2 tile as HQ safety reads it: `+0x54` illegal business type (10 = an HQ-type business), flag word
/// (vt `+0x88`; bit 0x20), state (vt `+0xC8`; non-zero = not usable, e.g. damaged), and "known to gang g"
/// (vt `+0x90(g)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HqTile {
    /// The tile's kind (vt `+0x20`); only 2 counts for the HQ / hideaway tiles.
    pub kind: u8,
    pub business: u8,
    pub flags: u32,
    pub state: u8,
    pub known: [bool; crate::gang_slots::MAX_GANGS],
}

/// HQ safety's inputs: `hq` / `hideaway` = `Map_tile_at` of gang `+0x2D0` / `+0x2D6` (`None`: no tile there),
/// `same` = both are the same tile object, `list` = our kind-2 tiles (gang list `+0x1FC`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HqSafetyInput {
    pub me: u8,
    pub hq: Option<HqTile>,
    pub hideaway: Option<HqTile>,
    pub same: bool,
    pub list: Vec<HqTile>,
}

/// What HQ safety did: the list index the HQ (0x6DBC70) / the hideaway (0x6DBC40) moved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HqMoves {
    pub hq: Option<usize>,
    pub hideaway: Option<usize>,
}

/// The game's `rand()` (0x712500) for handlers whose children may draw too.
pub trait GameRand {
    fn game_rand(&mut self) -> i32;
}

impl GameRand for crate::gang_ai_turn::WorldHandlers<'_> {
    fn game_rand(&mut self) -> i32 {
        self.w.rng.next()
    }
}

fn known_by_other(t: &HqTile, me: u8) -> bool {
    // gangs 4..7 (run 82 z): never known in a game of up to four gangs
    (0..crate::gang_slots::MAX_GANGS).any(|u| u != usize::from(me) && t.known[u])
}

/// `GangAssets_hq_safety` 0x4B5DA0 (sets `+0x46`). For the HQ tile, then the hideaway tile (skipped when it is
/// the HQ tile), each a kind-2 tile: unless the subtree has a Move HQ (42) / Move Hideaway (44) node, the place is
/// given up when its flag word has 0x20, its state is non-zero, or another gang knows it and `rand() % 20 == 0`
/// (drawn only then). The new place is the first tile of the list with business type 10, no flag 0x20 and state 0
/// — **but the "known to another gang" test of the candidates reads the HQ tile** (for the hideaway too; when
/// the HQ is not a kind-2 tile the original calls vt `+0x90` on the Assets node itself, so a known HQ blocks every
/// candidate. The node's slot `+0x90` (vtable 0x780F5C, thunk 0x4079D2) is a bare `RET` at 0x7390E0: AL = the low
/// byte of the vtable address (0x5C, "known"), so with a non-kind-2 HQ every hideaway candidate is blocked too
/// (`blocked` below; run 49 c, disassembly 0x4B605F..0x4B61A6: EDI = `[EBP-0x14]` = the node). That `RET` does not
/// pop the pushed gang index, so the epilogue 0x4B62DC pops the caller's EDI / ESI / EBX from the shifted stack
/// (docs/BUGS.md GA19; not modelled). No candidate → a New HQ (43) child unless the subtree has
/// one (kept on 1, deleted on 0 / 2).
pub fn hq_safety<H: Handlers + GameRand>(tree: &mut GoalTree, node: &mut GoalNode, inp: &HqSafetyInput, h: &mut H) -> HqMoves {
    hq_safety_opt(tree, node, inp, h, false)
}

/// [`hq_safety`] with GA19: each candidate is tested for being known to another gang itself, not the HQ tile.
pub fn hq_safety_opt<H: Handlers + GameRand>(tree: &mut GoalTree, node: &mut GoalNode, inp: &HqSafetyInput, h: &mut H, fix_ga19: bool) -> HqMoves {
    node.rerun = true;
    let mut moves = HqMoves::default();
    let hq = inp.hq.filter(|t| t.kind == 2);
    // the candidate test calls vt +0x90 of the HQ tile, or of the Assets node itself when the HQ is not a kind-2
    // tile: that slot of the node's vtable returns non-zero in the emulator ("known": every candidate blocked)
    let blocked = hq.is_none_or(|r| known_by_other(&r, inp.me));
    let places = [(hq, MOVE_HQ), (inp.hideaway.filter(|t| t.kind == 2 && !(inp.same && hq.is_some())), MOVE_HIDEAWAY)];
    for (k, (tile, guard)) in places.into_iter().enumerate() {
        let Some(t) = tile else { continue };
        let known = known_by_other(&t, inp.me);
        if subtree_has(node, guard) {
            continue;
        }
        if !(t.flags & 0x20 != 0 || t.state != 0 || (known && h.game_rand() % 20 == 0)) {
            continue;
        }
        let to = inp.list.iter().position(|c| c.business == 10 && c.flags & 0x20 == 0 && c.state == 0 && if fix_ga19 { !known_by_other(c, inp.me) } else { !blocked });
        if k == 0 {
            moves.hq = to;
        } else {
            moves.hideaway = to;
        }
        if to.is_none() && !subtree_has(node, NEW_HQ) {
            make_child(tree, node, NEW_HQ, &|_| {}, h);
        }
    }
    moves
}

/// A saved tile as [`HqTile`]: flag word (vt `+0x88`) = `bits_38_b`, state (vt `+0xC8`) = `bits_38_a & 7`, known
/// to gang g (vt `+0x90(g)`) = `bits_28` bit g (kind-2 / kind-4 vtables 0x781600 / 0x781B58 slot `+0x90` =
/// `Tile_gang_knows` 0x5256A0, bit g of `+0x28`: read from the exe, run 48 c2; Hit Boss reads the same bits),
/// business type = kind-2 `+0x54`.
fn hq_tile_at(w: &World, x: i32, y: i32) -> Option<HqTile> {
    use formats::save::city::TileBody;
    let t = crate::gang_ai_recruit::saved_tile(w, x, y)?;
    let mut h = HqTile { kind: t.kind, ..HqTile::default() };
    let (b, k2) = match &t.body {
        TileBody::Kind2 { building, k2 } | TileBody::Kind4 { building, k2, .. } => (Some(building), Some(k2)),
        TileBody::Kind3 { building, .. } | TileBody::Kind5 { building, .. } | TileBody::Kind6 { building, .. }
        | TileBody::Kind7 { building, .. } => (Some(building), None),
        _ => (None, None),
    };
    if let Some(b) = b {
        h.flags = u32::from(b.bits_38_b);
        h.state = b.bits_38_a & 7;
        h.known = std::array::from_fn(|g| crate::gang_bits::knows_at(w, x, y, g) || (g < 4 && b.bits_28 & (1 << g) != 0));
    }
    if let Some(k2) = k2 {
        h.business = k2.b_54;
    }
    Some(h)
}

/// [`HqSafetyInput`] of gang `gi` on the World: the HQ `+0x2D0`, the hideaway `+0x2D6`, our kind-2 tiles `+0x1FC`.
pub fn hq_safety_input(w: &World, gi: usize) -> HqSafetyInput {
    let g = crate::week::gang_data(w, gi);
    let (hx, hy) = (i32::from(g.pos_2d0.x), i32::from(g.pos_2d0.y));
    let (dx, dy) = (i32::from(g.pos_2d6.x), i32::from(g.pos_2d6.y));
    HqSafetyInput {
        me: gi as u8,
        hq: hq_tile_at(w, hx, hy),
        hideaway: hq_tile_at(w, dx, dy),
        same: (hx, hy) == (dx, dy),
        list: hq_list_positions(w, gi).iter().filter_map(|p| hq_tile_at(w, i32::from(p[0]), i32::from(p[1]))).collect(),
    }
}

/// The positions of list `+0x1FC` that have a saved tile, in the order of [`HqSafetyInput::list`].
fn hq_list_positions(w: &World, gi: usize) -> Vec<[u16; 2]> {
    w.gangs[gi].tiles.tiles_1fc.iter().copied().filter(|p| hq_tile_at(w, i32::from(p[0]), i32::from(p[1])).is_some()).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// HQ / hideaway moves (0x6DBC70 / 0x6DBC40)

/// The people `Gang_move_hq` 0x6DBC70 moves, in its order: the accountant `+0x488`, the lawyer `+0x48C`, the
/// hoods `+0x13C`, `+0x15C`, then per lieutenant of `+0xFC` and then `+0x11C`: the lieutenant, his `+0x1A0`,
/// `+0x1E0` hoods, his gangsters `+0x1C0` each followed by the gangster's `+0x114` hoods. (Unlike the loyalty /
/// wage walks the gang's business runners `+0x1BC` and the candidates `+0x27C` are not moved.)
pub fn hq_move_people(w: &World, g: ObjId) -> Vec<ObjId> {
    let go = w.obj(g);
    let mut out: Vec<ObjId> = go.child_list("t1a").iter().chain(go.child_list("t1b")).copied().collect();
    out.extend(go.child_list("hoods_a"));
    out.extend(go.child_list("hoods_b"));
    for field in ["t1f_a", "t1f_b"] {
        for &l in go.child_list(field) {
            let lo = w.obj(l);
            out.push(l);
            out.extend(lo.child_list("hoods_a"));
            out.extend(lo.child_list("hoods_b"));
            for &c in lo.child_list("type1c") {
                out.push(c);
                out.extend(w.obj(c).child_list("hoods"));
            }
        }
    }
    out
}

/// `Gang_move_hq` 0x6DBC70 (thiscall gang, arg = a kind-2 tile at `(x, y)` = tile bytes `+4` / `+5`): HQ
/// `+0x2D0` = x, `+0x2D2` = y (u16; `+0x2D4` / `+0x2D5` kept); the gang's virtual `+4` (`Entity_set_pos`) to that
/// position; then every person of [`hq_move_people`]: virtual `+4` to it and home `+0x3E` / `+0x3F` = x / y. The
/// virtual `+4` is `Civilian_set_pos` 0x5D1E50 for the gang object and every hood class
/// ([`crate::lt_week_start::person_set_pos`]: the whole 6-byte position, sub-tile included, `+0x6C` = 0x29 on the
/// kind-2 HQ tile, nobody moved in life state 3; the home bytes are written all the same; decompile FUN_006dbc70,
/// run 49 c4: before, `+0x6C` was not set and life state 3 was moved).
pub fn move_hq(w: &mut World, gi: usize, x: u16, y: u16) {
    let g = w.gangs[gi].boss;
    let hq = {
        let gd = crate::week::gang_data_mut(w, gi);
        gd.pos_2d0.x = x as i16;
        gd.pos_2d0.y = y as i16;
        crate::behaviour::Pos { x: gd.pos_2d0.x, y: gd.pos_2d0.y, sx: gd.pos_2d0.f_4 as i8, sy: gd.pos_2d0.f_5 as i8 }
    };
    let map = w.place_map_shared();
    // vt +4 of the gang object and of every civilian class is `Civilian_set_pos` 0x5D1E50
    // (`lt_week_start::person_set_pos`); the home bytes are written whatever its life state
    let set = |w: &mut World, id: ObjId, home: bool| {
        crate::lt_week_start::person_set_pos(w, &map, id, hq);
        if home {
            if let Some(h) = crate::actions::hb_mut(&mut w.obj_mut(id).data) {
                let a = &mut h.base.base.base;
                a.f_3e = formats::save::objects::Coord(x);
                a.f_3f = formats::save::objects::Coord(y);
            }
        }
    };
    set(w, g, false);
    for id in hq_move_people(w, g) {
        set(w, id, true);
    }
}

/// `Gang_move_hideaway` 0x6DBC40 (thiscall gang, arg = tile): hideaway `+0x2D6` = tile byte `+4`, `+0x2D8` = byte
/// `+5` (u16 each); nothing else.
pub fn move_hideaway(w: &mut World, gi: usize, x: u16, y: u16) {
    let gd = crate::week::gang_data_mut(w, gi);
    gd.pos_2d6.x = x as i16;
    gd.pos_2d6.y = y as i16;
}

// ---------------------------------------------------------------------------------------------------------------
// Election shares on the World (0x4BC9C0, 0x4BC1D0)

/// What `Election_block_filter` 0x4BC9C0 reads of the map: blocks per row / rows (game `+0x2C8` / `+0x2CC`), the
/// block types (`+0x64`, row by row), the tram avenues (`+0x320 + 0x44 i` column, `+0x430 + 0x44 i` row; chunk 0
/// `per_player`) and the river table (game `+0x1398`: value, signed step per column).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FilterMap {
    pub w: i32,
    pub h: i32,
    pub types: Vec<u32>,
    pub avenues: Vec<[u32; 2]>,
    pub river: Vec<(u32, i8)>,
}

impl FilterMap {
    pub fn from_world(w: &World) -> FilterMap {
        let c = &w.game.city;
        FilterMap {
            w: c.blocks_w as i32,
            h: c.blocks_h as i32,
            types: c.blocks.iter().map(|b| b.v_64).collect(),
            avenues: c.per_player.iter().chain(&c.avenues_more).copied().collect(),
            river: w.game.chunk0.history.iter().map(|h| (h.value, h.step as u8 as i8)).collect(),
        }
    }
}

/// `Election_block_filter` 0x4BC9C0 (`this` = a block grid): clears the blocks without voters — type 0, every
/// block of the four tram avenues (column `avenues[i][0]`, row `avenues[i][1]`), the river (start row =
/// `(value[0] & 0xFE) >> 1`, done only when that is < the map height; per column x: when `value[x] & 1`, the
/// signed step s clears s cells going down (s > 0) or |s| going up (s < 0) from the current row, moving it; then
/// (x, row)), and blocks of type 0x19..=0x21 or 0x3E..=0x43: the building-less block layouts (every tile of those
/// blocks is street class in the shipped cities, `filter_tests`). Cells outside the grid are ignored, as in
/// `BitGrid_clear_bit` 0x411EC0 (0 <= x < w, 0 <= y < h tested before the XOR of a set bit; run 48 c2, decompile).
pub fn election_block_filter(g: &mut crate::new_business::BitGrid, m: &FilterMap) {
    let clear = |g: &mut crate::new_business::BitGrid, x: i32, y: i32| {
        if x >= 0 && y >= 0 && x < g.w && y < g.h {
            let i = (y * g.w + x) as usize;
            g.bits[i >> 3] &= !(0x80 >> (i & 7));
        }
    };
    let ty = |x: i32, y: i32| m.types.get((y * m.w + x) as usize).copied().unwrap_or(0);
    for y in 0..m.h {
        for x in 0..m.w {
            if ty(x, y) == 0 {
                clear(g, x, y);
            }
        }
    }
    for a in &m.avenues {
        for x in 0..m.w {
            clear(g, x, a[1] as i32);
        }
        for y in 0..m.h {
            clear(g, a[0] as i32, y);
        }
    }
    let mut row = ((m.river.first().map_or(0, |r| r.0) & 0xFE) >> 1) as i32;
    if row < m.h {
        for x in 0..m.w {
            let (v, s) = m.river.get(x as usize).copied().unwrap_or((0, 0));
            if v & 1 != 0 {
                if s > 0 {
                    for _ in 0..s {
                        clear(g, x, row);
                        row += 1;
                    }
                } else if s < 0 {
                    for _ in 0..-i32::from(s) {
                        clear(g, x, row);
                        row -= 1;
                    }
                }
            }
            clear(g, x, row);
        }
    }
    for y in 0..m.h {
        for x in 0..m.w {
            if matches!(ty(x, y), 0x19..=0x21 | 0x3E..=0x43) {
                clear(g, x, y);
            }
        }
    }
}

fn grid_of(g: &formats::save::objects::BitGrid) -> crate::new_business::BitGrid {
    let mut out = crate::new_business::BitGrid::new(g.w as i32, g.h as i32);
    let n = out.bits.len().min(g.data.len());
    out.bits[..n].copy_from_slice(&g.data[..n]);
    out
}

fn count(g: &crate::new_business::BitGrid) -> i32 {
    (0..g.w * g.h).filter(|&i| g.bits[(i >> 3) as usize] & (0x80 >> (i & 7)) != 0).count() as i32
}

/// The neutral blocks of 0x4BC1D0: the complement of the union of the four gangs' territories (`+0x54C`),
/// filtered by [`election_block_filter`]; also each gang's block count. A missing gang counts 0 blocks
/// (not reachable: the original reads gang slots `+0x1FC..+0x208` without a test, and they always hold a gang
/// object: `Week_end` 0x65FA00 calls `Gang_week_update` through all four without one either; run 47 V2). Every gang
/// slot of a Fan game (run 82 ab): the slots past the last gang count 0.
pub fn neutral_blocks(w: &World) -> (i32, [i32; crate::gang_slots::MAX_GANGS]) {
    let m = FilterMap::from_world(w);
    let mut union = crate::new_business::BitGrid::new(m.w, m.h);
    let mut n = [0; crate::gang_slots::MAX_GANGS];
    for (gi, s) in w.gangs.iter().enumerate().take(crate::gang_slots::MAX_GANGS) {
        let crate::world::ObjData::Gang(d) = &w.obj(s.boss).data else { continue };
        let g = grid_of(crate::week::territory_grid(d));
        n[gi] = count(&g);
        for (u, b) in union.bits.iter_mut().zip(&g.bits) {
            *u |= b;
        }
    }
    for b in union.bits.iter_mut() {
        *b = !*b;
    }
    election_block_filter(&mut union, &m);
    (count(&union), n)
}

/// `Two_candidate_shares` 0x4BC1D0 on the World: [`crate::election::two_candidate_shares`] with
/// [`neutral_blocks`] and civilian 1's attitudes (`None` when civilian 1 is no actor: shares left as they are).
pub fn two_candidate_shares_world(w: &World, civ1: ObjId) -> Option<(i32, i32)> {
    let a = w.obj(civ1).data.actor()?;
    let att = std::array::from_fn(|g| crate::election::attitude(a.hostility[g], a.fear[g]));
    let (neutral, n) = neutral_blocks(w);
    Some(crate::election::two_candidate_shares(neutral, n, att))
}

// ---------------------------------------------------------------------------------------------------------------
// Assets: lawyer upkeep (0x4B4AE0)

/// A person as the lawyer upkeep reads him: position `+4` / `+6` (tiles), hostility to our gang (`Actor_hostility`
/// 0x5A2AB0, byte `+0x18 + g`) and the bit field `+0x90` (payroll bits 0..3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UpkeepPerson {
    pub x: i16,
    pub y: i16,
    pub hostility: u8,
    pub payroll: u32,
}

/// `BitGrid_get` 0x401CC1 of the territory on the block of tile (x, y): block = tile / 5 (C division, so −4..−1
/// fall into block 0); outside the grid → false (verified: tile 200 / 160 and −5 are "outside").
pub fn territory_has_tile(t: &formats::save::objects::BitGrid, x: i16, y: i16) -> bool {
    let (bx, by) = (i32::from(x) / 5, i32::from(y) / 5);
    bx >= 0 && by >= 0 && bx < t.w as i32 && by < t.h as i32 && bit(t, (by * t.w as i32 + bx) as usize)
}

/// `GangAssets_lawyer_upkeep` 0x4B4AE0. `avg` = the mean (C division; 0 when none) of the hostility to us of the
/// police's people (game `+0x29C` list `+0x138`) standing in our territory. Then, with a lawyer, over his bribe list
/// `+0xCC` (`bribes` = per entry the index of its person in `persons`): an entry whose person is outside our
/// territory, or inside with hostility > 0x80 and > `avg`, is cancelled by `Lawyer_cancel_bribe` 0x75D6E0 (the
/// **first** entry with that person is removed; the person's hostility to the lawyer's gang (`+0x84 & 0x1F`) +=
/// 3 × itself through vt `+0x6C` (`Actor_change_hostility` 0x5A2B10, clamped to 255) and his payroll bit for that
/// gang cleared (0x51B390, gangs 0..3)), and the walk **starts again** at the head. Returns the list positions
/// removed, in order (each relative to the list at that moment). Verified: golden `handlers9_lawyer` (19 cases).
pub fn lawyer_upkeep(
    territory: &formats::save::objects::BitGrid,
    me: u8,
    police: &[UpkeepPerson],
    persons: &mut [UpkeepPerson],
    bribes: &mut Vec<usize>,
) -> Vec<usize> {
    let inside: Vec<i32> =
        police.iter().filter(|p| territory_has_tile(territory, p.x, p.y)).map(|p| i32::from(p.hostility)).collect();
    let avg = if inside.is_empty() { 0 } else { inside.iter().sum::<i32>() / inside.len() as i32 };
    let mut removed = Vec::new();
    let mut i = 0;
    while i < bribes.len() {
        let p = persons[bribes[i]];
        let h = i32::from(p.hostility);
        if territory_has_tile(territory, p.x, p.y) && !(h > 0x80 && h > avg) {
            i += 1;
            continue;
        }
        let who = bribes[i];
        let first = bribes.iter().position(|&k| k == who).unwrap_or(i);
        bribes.remove(first);
        removed.push(first);
        let q = &mut persons[who];
        q.hostility = (4 * i32::from(q.hostility)).min(255) as u8;
        if me < 4 {
            q.payroll &= !(1 << me);
        }
        i = 0;
    }
    removed
}

fn upkeep_person(w: &World, id: ObjId, me: u8) -> UpkeepPerson {
    let pos = crate::message_log::pos_of(w, id);
    UpkeepPerson {
        x: pos.map_or(0, |p| p.x),
        y: pos.map_or(0, |p| p.y),
        hostility: crate::patrol::officer::attitude(w, id, u32::from(me)).0,
        payroll: crate::patrol::officer::bits_90(w, id),
    }
}

/// [`lawyer_upkeep`] on the World: the police object (`lists.t21`) list `+0x138` = its second type-0x12 list
/// (child list `type12.1`: the loader 0x56E770 fills `+0xF8` events, `+0x118`, `+0x138`, ...), the lawyer = the
/// gang's `t1b` child, his bribes [`crate::resources::bribes`]. Cancels are applied with
/// [`crate::resources::remove_bribe_entry`], the hostility through [`crate::actions::change_hostility`] and the payroll
/// with [`crate::patrol::officer::set_bits_90`] (types 0x11..0x14 only). Other types are never bribed (run 49 c): the
/// only adder `Lawyer_add_bribe` 0x75D3B0 is called from `Lawyer_employ_police` 0x75FFF0 for the order's target
/// `+0x1C` and his squad `+0x98`; the target is set only by the police search 0x7607C0 (`tick::lawyer_orders::
/// find_police`: a type 0x12 detective, or the boss of a type 0x11 policeman), whose squad holds police.
/// An entry without a person (null `+4`) would crash the original (0x4B4AE0 reads the person's `+4` / `+6` with no
/// test); it is left alone here. Not reachable in play (run 48 c2): the only adder `Lawyer_add_bribe` 0x75D3B0 stores
/// its `this` person; the purge 0x4F6750 cancels before it deletes; a null can only come from `Hood1B_load_refs`
/// 0x75D0F0 (`+4` = id lookup 0x664E30) on a save whose bribed person id no longer resolves.
pub fn lawyer_upkeep_world(w: &mut World, gi: usize) {
    let me = gi as u8;
    let Some(&lawyer) = w.obj(w.gangs[gi].boss).child_list("t1b").first() else { return };
    let police: Vec<UpkeepPerson> = w
        .lists
        .t21
        .map(|p| w.obj(p).child_list("type12.1").to_vec())
        .unwrap_or_default()
        .into_iter()
        .map(|id| upkeep_person(w, id, me))
        .collect();
    let list = crate::resources::bribes(w, lawyer);
    let mut ids: Vec<ObjId> = Vec::new();
    let mut entries = Vec::new();
    let mut map = Vec::new();
    for (k, b) in list.iter().enumerate() {
        let Some(t) = b.target else { continue };
        let j = ids.iter().position(|&x| x == t).unwrap_or_else(|| {
            ids.push(t);
            ids.len() - 1
        });
        entries.push(j);
        map.push(k);
    }
    let before: Vec<UpkeepPerson> = ids.iter().map(|&id| upkeep_person(w, id, me)).collect();
    let mut persons = before.clone();
    let territory = crate::week::territory_grid(crate::week::gang_data(w, gi)).clone();
    let entries_before = entries.clone();
    for pos in lawyer_upkeep(&territory, me, &police, &mut persons, &mut entries) {
        crate::resources::remove_bribe_entry(w, lawyer, map[pos]);
        let k = map.remove(pos);
        for m in map.iter_mut().filter(|m| **m > k) {
            *m -= 1;
        }
    }
    for (&id, (a, b)) in ids.iter().zip(before.iter().zip(&persons)) {
        if a.hostility != b.hostility {
            crate::actions::change_hostility(w, id, me, i32::from(b.hostility) - i32::from(a.hostility));
        }
        if a.payroll != b.payroll {
            crate::patrol::officer::set_bits_90(w, id, b.payroll);
        }
    }
    // gangs 4..7 of a game of more gangs (run 82 z): the cancelled persons' payroll bits beside the records
    if crate::gang_bits::is_wide(w, usize::from(me)) {
        let mut left = entries.clone();
        for j in entries_before {
            if let Some(p) = left.iter().position(|&e| e == j) {
                left.remove(p);
            } else {
                crate::gang_bits::set_officer_bit(w, ids[j], usize::from(me), false);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Assets: run businesses (0x4B5AF0)

/// A business tile as `GangAssets_run_businesses` reads it: position bytes `+4` / `+5`, profit (legal: vt `+0x154`,
/// used as an `i16`; kind 2: `0x6EC840`, an `i32`), flag word (vt `+0x88`; 0x100 = open), "controller (vt `+0xA8`)
/// is our gang object itself" and the kind-2 business type `+0x54`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RunBusiness {
    pub x: u16,
    pub y: u16,
    pub profit: i32,
    pub flags: u32,
    pub ours: bool,
    pub btype: u8,
}

/// What [`run_businesses`] did: indices closed / opened per list (`legal`, `kind2`) and the own-business orders (2)
/// at (x, y), in order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunActs {
    pub closed: Vec<(bool, usize)>,
    pub opened: Vec<(bool, usize)>,
    pub orders: Vec<(u16, u16)>,
}

/// `GangAssets_run_businesses` 0x4B5AF0. Legal list `+0x1DC`: profit (vt `+0x154`, `i16`) < 0 → close (vt `+0x120`)
/// when open; else closed → open (vt `+0x124`) and an order 2 at the tile, open and controlled by the gang object
/// itself → order 2. Kind-2 list `+0x1FC` (skipping business type 10, the HQ type): profit (0x6EC840, `i32`) < 0 →
/// close (0x6ED950) when open; else closed → open (0x6ED9B0) and order 2, open and ours → order 2. Orders go through
/// `OrderList_add_unique`. Verified: golden `handlers9_run` (18 cases; the virtuals fabricated).
pub fn run_businesses(legal: &[RunBusiness], kind2: &[RunBusiness]) -> RunActs {
    let mut a = RunActs::default();
    for (k2, list) in [(false, legal), (true, kind2)] {
        for (i, t) in list.iter().enumerate() {
            if k2 && t.btype == 10 {
                continue;
            }
            let loss = if k2 { t.profit < 0 } else { (t.profit as i16) < 0 };
            let open = t.flags & 0x100 != 0;
            if loss {
                if open {
                    a.closed.push((k2, i));
                }
            } else if !open {
                a.opened.push((k2, i));
                a.orders.push((t.x, t.y));
            } else if t.ours {
                a.orders.push((t.x, t.y));
            }
        }
    }
    a
}

// ---------------------------------------------------------------------------------------------------------------
// Assets: racket upkeep (0x4B4500)

/// Block order type of the racket upkeep at temper 0: 19 = "intimidate" (the crimes table's `# type` column,
/// docs/systems/orders.md; run 48 c2).
pub const RACKET_BLOCK_ORDER: u8 = 19;
/// Torch (temper 1) and bomb (temper 2) orders of the racket upkeep.
pub const RACKET_TORCH: u8 = 28;
pub const RACKET_BOMB: u8 = 25;

/// A tile of an inner 3 × 3 of one of our blocks as the racket upkeep reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RacketTile {
    /// vt `+0x20`.
    pub kind: u8,
    /// vt `+0x11C` ≠ 0 (kinds 3 / 9: a linked part of a business).
    pub linked: bool,
    /// `Tile_anchor` 0x5C4610 of the tile's position.
    pub anchor: (i32, i32),
    /// Type byte `+0x0A` of the controller (vt `+0xA8`), 0 = none.
    pub ctrl_type: u8,
    /// The controller's hostility / fear bytes toward us (`Actor_attitude` 0x5A4400).
    pub hostility: u8,
    pub fear: u8,
    /// Owner (vt `+0xB0`) is our gang object.
    pub owner_ours: bool,
}

/// What [`racket_upkeep`] did: the count (its result), the cells set in the 200 × 160 grid, the tiles given
/// vt `+0xA4(our index, 0)`, the grid handed to `GangPlan_block_orders` (temper 0, when any), the torch / bomb orders
/// (temper 1 / 2) and the number of 0x60B040 calls made by the snaps 0x60DCC0.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RacketOut {
    pub count: i32,
    pub set: Vec<(i32, i32)>,
    pub a4: Vec<(i32, i32)>,
    pub block: Option<formats::save::objects::BitGrid>,
    pub orders: Vec<(u8, crate::behaviour::Pos)>,
    pub snaps: i32,
}

/// 0x414140 (thiscall grid; arg = a position): `rand() % (set bits)`-th set cell, walking **x outer, y inner**;
/// `None` (no draw) when the grid is empty.
pub fn grid_random_cell(g: &formats::save::objects::BitGrid, rng: &mut GameRng) -> Option<(i32, i32)> {
    let n = crate::plans::gcount(g);
    if n <= 0 {
        return None;
    }
    let mut k = rng.next() % n;
    for x in 0..g.w as i32 {
        for y in 0..g.h as i32 {
            if crate::plans::gbit(g, x, y) {
                k -= 1;
                if k < 0 {
                    return Some((x, y));
                }
            }
        }
    }
    None
}

/// 0x60DCC0 (`this` = a position): up to 1000 rounds of "remember the place, 0x60B040(round / 5 + 1) on it; when the
/// tile of the **new** place has vt `+0x68` (`Tile_controller_gang` 0x61FC30) 0xF (no gang hood controls it) stop
/// there, else put the remembered place back" (run 34 J, emulator traces: Week 25.011's smash-ups each kept the
/// building of their one 0x60B040 call; on sds.02 one found a kind-6 building whose anchor gang 0 controls, went back
/// and tried again from the same place; the decompile reads as if the remembered place were tested). `gang_ctrl` =
/// `Map_tile_at` + vt `+0x68` (`None`: no tile). Returns the number of 0x60B040 calls.
pub fn snap_uncontrolled(
    p: &mut crate::behaviour::Pos,
    rng: &mut GameRng,
    snap: &mut dyn FnMut(&mut GameRng, &mut crate::behaviour::Pos, i32),
    gang_ctrl: &dyn Fn(i32, i32) -> Option<u8>,
) -> i32 {
    let mut n = 0;
    while n <= 999 {
        let save = *p;
        n += 1;
        snap(rng, p, n / 5 + 1);
        if gang_ctrl(i32::from(p.x), i32::from(p.y)) == Some(0xF) {
            break;
        }
        *p = save;
    }
    n
}

/// `GangAssets_racket_upkeep` 0x4B4500 (sets node `+0x40` = 2). Over our territory blocks (row by row), the inner
/// 3 × 3 tiles of each (block tile slots 6..8, 11..13, 16..18): kind 1..11 (3 / 9 only when not linked), its own
/// anchor, controller of type 0x0F and owner = our gang: when `Actor_attitude` > caution `+0x4B4` × 3 + 140 the tile
/// is counted and set in a 200 × 160 grid, else vt `+0xA4(our index, 0)` (`Tile_set_nibble_40`: our nibble of
/// `+0x40` = 0). With any counted, by temper `+0x4BA`: 0 → `GangPlan_block_orders(grid, 19)`; 1 / 2 → while the
/// grid has cells: a torch (28) / bomb (25) order at a random cell (0x414140, one draw), the cells within ±5 of it
/// cleared (0x413090), the place snapped (0x60DCC0, [`snap_uncontrolled`]) and added. Returns the count.
#[allow(clippy::too_many_arguments)]
pub fn racket_upkeep(
    territory: &formats::save::objects::BitGrid,
    blocks: (i32, i32),
    caution: u8,
    temper: u8,
    tile: &dyn Fn(i32, i32) -> Option<RacketTile>,
    gang_ctrl: &dyn Fn(i32, i32) -> Option<u8>,
    rng: &mut GameRng,
    snap: &mut dyn FnMut(&mut GameRng, &mut crate::behaviour::Pos, i32),
) -> RacketOut {
    let mut out = RacketOut::default();
    // exe hard-codes the size: 0x4B4526 `push 0xA0; push 0xC8; call BitGrid_ctor` (run 80 h); run 82 f: the rule size
    // of the city (the same unless a Fan large city)
    let mut g = crate::map_size::MapSize::new(blocks.0 as u32, blocks.1 as u32).rule_size().tile_grid();
    let limit = u32::from(caution) * 3 + 140;
    for by in 0..blocks.1 {
        for bx in 0..blocks.0 {
            if !crate::plans::gbit(territory, bx, by) {
                continue;
            }
            for ty in 1..=3 {
                for tx in 1..=3 {
                    let (x, y) = (bx * 5 + tx, by * 5 + ty);
                    // the original reads every inner slot (a missing tile would crash it)
                    let Some(t) = tile(x, y) else { continue };
                    if !(1..12).contains(&t.kind) || ((t.kind == 3 || t.kind == 9) && t.linked) {
                        continue;
                    }
                    if t.anchor != (x, y) || t.ctrl_type != 0x0F || !t.owner_ours {
                        continue;
                    }
                    if u32::from(crate::election::attitude(t.hostility, t.fear)) > limit {
                        out.count += 1;
                        crate::plans::gset(&mut g, x, y);
                        out.set.push((x, y));
                    } else {
                        out.a4.push((x, y));
                    }
                }
            }
        }
    }
    if out.count <= 0 {
        return out;
    }
    match temper {
        0 => {
            if crate::plans::gcount(&g) > 0 {
                out.block = Some(g);
            }
        }
        1 | 2 => {
            let kind = if temper == 1 { RACKET_TORCH } else { RACKET_BOMB };
            while crate::plans::gcount(&g) > 0 {
                // Pos_ctor: (0, 0), sub-tile 0x30 / 0x30 (golden)
                let mut p = crate::behaviour::Pos { x: 0, y: 0, sx: 0x30, sy: 0x30 };
                if let Some((x, y)) = grid_random_cell(&g, rng) {
                    p.x = x as i16;
                    p.y = y as i16;
                }
                let (cx, cy) = (i32::from(p.x), i32::from(p.y));
                for xx in cx - 5..=cx + 5 {
                    for yy in cy - 5..=cy + 5 {
                        crate::plans::gclear(&mut g, xx, yy);
                    }
                }
                out.snaps += snap_uncontrolled(&mut p, rng, snap, gang_ctrl);
                out.orders.push((kind, p));
            }
        }
        _ => {}
    }
    out
}

fn building_mut(b: &mut formats::save::city::TileBody) -> Option<&mut formats::save::city::Building> {
    use formats::save::city::TileBody::*;
    match b {
        Kind1 { building } | Kind2 { building, .. } | Kind3 { building, .. } | Kind4 { building, .. } | Kind5 { building, .. }
        | Kind6 { building, .. } | Kind7 { building, .. } | Kind8 { building, .. } | Kind9 { building, .. } | Kind10 { building } => {
            Some(building)
        }
        _ => None,
    }
}

/// [`racket_upkeep`] on the World for gang `gi`: tiles from the save (kind, linked = kinds 3 / 9 with `a` ≠ −1,
/// controller / owner = the `+0x2C` / `+0x30` links of `tile_links`, controller type 0x0F = `Class::Actor`, owner =
/// the gang object), `Tile_anchor` = `crate::gang_ai_handlers7::world_anchor` (kind 8: `Kind8Anchors`, kinds 6 / 7
/// 0x5C4950 / 0x5C4700; run 49 c4: before, kinds 6 / 7 were the tile itself), vt `+0xA4(g, 0)` = nibble g of `bits_40_hi` cleared (run 48 c2, vtables read from the
/// exe: slot `+0xA4` of the kind 1..10 vtables 0x77F710, 0x781600, 0x780AC0, 0x781B58, 0x77E140, 0x77F8B0, 0x77FAC8,
/// 0x781A10, 0x77FF68, 0x7801B0 is `Tile_set_nibble_40` 0x527980; the linked part 0x781260 forwards to its anchor,
/// and parts are skipped here), vt `+0x68` = 0xF unless the controller is a hood / gang (types
/// 0x1C..0x1F) on a tile of kind 1..10, 0x60B040 = `pos_random_near` with the streets of the place map. Orders:
/// block orders 19 (areas, manpower 1) or torch / bomb orders at the place (manpower from the crimes table) with
/// bonus = the node priority (2).
pub fn racket_upkeep_world(h: &mut crate::gang_ai_turn::WorldHandlers<'_>, node: &mut GoalNode) -> i32 {
    use crate::world::Class;
    node.priority = 2;
    let gi = h.gi;
    let me = gi as u8;
    let w: &World = h.w;
    let gd = crate::week::gang_data(w, gi);
    let (caution, temper) = (gd.personality[0], gd.personality[6]);
    let territory = crate::week::territory_grid(gd).clone();
    let blocks = (w.game.city.blocks_w as i32, w.game.city.blocks_h as i32);
    let gang = w.gangs[gi].boss;
    let links = crate::world::fast_hash::link_map(&w.tile_links);
    let link = |x: i32, y: i32| links.get(&((((y / 5) * blocks.0 + x / 5) as u32), ((y % 5) * 5 + x % 5) as u8)).copied();
    let k8 = crate::population_week::Kind8Anchors::new(w);
    // Tile_anchor 0x5C4610 (`gang_ai_handlers7::world_anchor`; linked parts are skipped before it is asked)
    let anchor = |x: i32, y: i32| -> (i32, i32) { crate::gang_ai_handlers7::world_anchor(w, &k8, x, y) };
    let live = |r: Ref| r.obj().filter(|&o| o.index() < w.objects.len() && !w.is_removed(o));
    let tile = |x: i32, y: i32| -> Option<RacketTile> {
        let t = crate::gang_ai_recruit::saved_tile(w, x, y)?;
        let (c, o) = link(x, y).unwrap_or((Ref::Null, Ref::Null));
        let mut r = RacketTile {
            kind: t.kind as u8,
            linked: (t.kind == 3 || t.kind == 9) && t.a != -1,
            anchor: anchor(x, y),
            owner_ours: live(o) == Some(gang),
            ..RacketTile::default()
        };
        if let Some(c) = live(c) {
            if w.obj(c).class == Class::Actor {
                r.ctrl_type = 0x0F;
                (r.hostility, r.fear) = crate::patrol::officer::attitude(w, c, u32::from(me));
            } else {
                r.ctrl_type = 0xFF; // any other type (only 0x0F is tested)
            }
        }
        Some(r)
    };
    let gang_ctrl = |x: i32, y: i32| -> Option<u8> {
        let t = crate::gang_ai_recruit::saved_tile(w, x, y)?;
        let c = link(x, y).and_then(|(c, _)| live(c));
        // `Tile_controller_gang` 0x61FC30 (disassembly, run 49 c): kinds 1..10 with a controller of type 0x1C..0x1F
        // return the byte `+0x84 & 0x1F` (`AND AL,0x1F`), so a controller without a gang (0xF) answers 0xF too
        let hood = c.filter(|&c| matches!(w.obj(c).class, Class::T1C | Class::Hood | Class::Gang | Class::T1F));
        Some(match hood {
            Some(c) if (1..=10).contains(&t.kind) => crate::gang_ai_handlers7::controller_gang(w, crate::world::Ref::To(c)),
            _ => 0xF,
        })
    };
    let map = w.place_map_shared();
    let streets = crate::gang_ai_recruit::Streets(&map);
    let mut rng = w.rng;
    // 0x60B040's result is the found tile's `Tile_anchor` 0x5C4610 (a linked kind-3 / 9 part: its anchor tile)
    let mut snap = |rng: &mut GameRng, p: &mut crate::behaviour::Pos, r: i32| {
        crate::gang_ai_handlers7::pos_random_near(rng, &streets, &|x, y| crate::gang_ai_handlers7::world_anchor(w, &k8, x, y), p, r);
    };
    let out = racket_upkeep(&territory, blocks, caution, temper, &tile, &gang_ctrl, &mut rng, &mut snap);
    h.w.rng = rng;
    for &(x, y) in &out.a4 {
        let c = &mut h.w.game.city;
        let bw = c.blocks_w as i32;
        if let Some(b) = c
            .blocks
            .get_mut(((y / 5) * bw + x / 5) as usize)
            .and_then(|b| b.tiles.get_mut(((y % 5) * 5 + x % 5) as usize))
            .and_then(|t| building_mut(&mut t.body))
        {
            if me < 4 {
                b.bits_40_hi &= !(0xF << (4 * me));
            }
        }
        if me >= 4 {
            if let Some((bi, k)) = crate::building_window::tile_index(h.w, x as i16, y as i16) {
                crate::gang_bits::set_tile_nibble(h.w, bi, k, usize::from(me), 0);
            }
        }
    }
    let bonus = node.priority;
    if let Some(g) = out.block.clone() {
        let id = node.id as i32;
        let b = crate::gang_ai_handlers7::block_orders_world(h.w, gi, RACKET_BLOCK_ORDER, g);
        h.push_block_orders(b, |area| crate::gang_ai_turn::AiOrder { node: id, kind: RACKET_BLOCK_ORDER, men: 1, bonus, pos: crate::path::NONE, area: Some(area), serial: [0; 2] });
    }
    for &(kind, pos) in &out.orders {
        let men = h.w.tables.crimes.get(usize::from(kind)).map_or(0, |c| c.manpower as u8);
        h.push_order(crate::gang_ai_turn::AiOrder { node: node.id as i32, kind, men, bonus, pos, area: None, serial: [0; 2] });
    }
    out.count
}

#[cfg(test)]
mod filter_tests {
    use super::*;

    /// `Election_block_filter` 0x4BC9C0 clears the blocks that cannot vote: type 0, the four tram-avenue
    /// columns / rows, the traced river line, and the building-less block layouts 0x19..=0x21 / 0x3E..=0x43
    /// (measured on the shipped cities: every tile of those 26 blocks is street class, lane-ai 2026-11-29).
    #[test]
    fn building_less_categories_and_the_river_are_cleared() {
        let mut g = crate::new_business::BitGrid::new(5, 4);
        g.bits.fill(0xFF);
        let types = vec![
            // row 0: type 0 and three building-less layouts, then an ordinary avenue block
            0, 25, 27, 33, 34, // row 1: a building-less layout, an ordinary block and the avenue's column
            62, 67, 40, 40, 40, // row 2: the avenue's row
            1, 2, 3, 4, 1, // row 3: one more building-less layout and ordinary blocks
            29, 1, 2, 3, 4,
        ];
        let m = FilterMap {
            w: 5,
            h: 4,
            types,
            avenues: vec![[2, 2]],
            // start row (3 & 0xFE) >> 1 = 1; column 0 is diagonal with a step of +1 (clears rows 1 and 2 there)
            river: vec![(3, 1), (2, 0), (2, 0), (2, 0), (2, 0)],
        };
        election_block_filter(&mut g, &m);
        let set = |x: i32, y: i32| g.bits[((y * 5 + x) >> 3) as usize] & (0x80 >> ((y * 5 + x) & 7)) != 0;
        for (x, y) in [(0, 0), (1, 0), (2, 0), (3, 0), (1, 1), (0, 3)] {
            assert!(!set(x, y), "({x}, {y}): type 0 or a building-less layout");
        }
        for (x, y) in [(0, 1), (0, 2), (1, 2), (3, 2), (4, 2)] {
            assert!(!set(x, y), "({x}, {y}) is on the traced river line");
        }
        for y in 0..4 {
            assert!(!set(2, y), "(2, {y}): the avenue's column");
        }
        for (x, y) in [(4, 0), (3, 1), (4, 1), (1, 3), (3, 3), (4, 3)] {
            assert!(set(x, y), "({x}, {y}) is no excluded block and off the river line");
        }
    }
}

#[cfg(test)]
mod assets_bribe_tests {
    use super::*;

    #[test]
    fn assets_bribe_keeps_price_for_the_plan_card() {
        let bribe = AssetsBribe { pos: [0; 6], target: 0xCAFE, price: 0x12345 };
        let mut extra = crate::gang_ai_handlers3::Extra::default();
        record_assets_bribe(&mut extra, 3, &bribe);

        assert_eq!(extra.targets, vec![(3, 0xCAFE)]);
        let money = extra.money.iter().find(|(order, _)| *order == 3).map(|(_, price)| *price);
        let mut card = crate::plans::world::OrderCard::new(17);
        card.money = money.unwrap_or(card.money);
        assert_eq!(card.money, 0x12345);
    }
}
