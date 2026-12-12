// SPDX-License-Identifier: GPL-3.0-or-later
//! World glue of the computer gangs' weekly turn `Gang_ai_turn` 0x6D6070 (docs/systems/gang_ai.md "The AI turn"):
//! the lieutenant dissolve 0x6D6DA0, hiring and lieutenants `Gang_ai_hire` 0x6D7080 and the release of the
//! candidates that never joined (step 9). None of these draws random numbers.
//!
//! Lists (actions.rs naming): lieutenants `t1f_a` (`+0xFC`) and `t1f_b` (`+0x11C`, the AI's own), pool `hoods_a`
//! (`+0x13C`), candidates `any` (`+0x27C`).

use crate::actions;
use crate::gang_ai::{best_hood, candidates_kept, suits_failed_orders, wants_member, HireTest, HoodView, Opponents};
use crate::world::{Class, GameList, ObjData, ObjId, World};

/// What the AI turn's people steps did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiPeople {
    /// Lieutenants turned back into plain hoods (0x6D6DA0).
    pub dissolved: u32,
    /// Candidates dropped from the end of the list (`Gang_ai_hire` step 1).
    pub dropped: u32,
    /// Candidates hired into the pool.
    pub hired: u32,
    /// New lieutenants (`+0x11C`).
    pub lieutenants: u32,
    /// Candidates released at the end of the turn (step 9).
    pub released: u32,
    /// Branches met that are not reproduced (no available hood, duplicate lieutenant).
    pub not_done: Vec<&'static str>,
}

fn gang(w: &World, g: ObjId) -> &formats::save::objects::person::Gang {
    match &w.obj(g).data {
        ObjData::Gang(x) => x,
        _ => unreachable!("gang object"),
    }
}

fn gang_mut(w: &mut World, g: ObjId) -> &mut formats::save::objects::person::Gang {
    match &mut w.obj_mut(g).data {
        ObjData::Gang(x) => x,
        _ => unreachable!("gang object"),
    }
}

/// A hood as the choosers see him (`+0x80` intelligence, `+0xAC` skills, `+0x84 & 0x40000`).
pub fn hood_view(w: &World, id: ObjId) -> HoodView {
    let d = &w.obj(id).data;
    let Some(h) = d.hood_base() else { return HoodView::default() };
    let skills = match d {
        ObjData::Hood(p) => p.skills,
        ObjData::T1C(p) => p.base.skills,
        ObjData::T1F(p) => p.base.base.skills,
        _ => [0; 10],
    };
    HoodView { intelligence: h.intelligence, skills, busy: h.flags & 0x40000 != 0 }
}

fn hb_mut(d: &mut ObjData) -> Option<&mut formats::save::objects::person::HoodBase> {
    use ObjData::*;
    Some(match d {
        T1A(p) => &mut p.base,
        T1B(p) => &mut p.base,
        T1C(p) => &mut p.base.base,
        Hood(p) => &mut p.base,
        Gang(p) => &mut p.base,
        T1F(p) => &mut p.base.base.base,
        _ => return None,
    })
}

fn pool(w: &World, g: ObjId) -> Vec<ObjId> {
    w.obj(g).child_list("hoods_a").to_vec()
}

/// `Gang_ai_dissolve_lieutenants` 0x6D6DA0: every lieutenant of `+0xFC`, then of `+0x11C`, gives his squad to the
/// pool (vtable `+0x158`) and becomes a plain hood (0x6F8C60, `+0xBC` / `+0xC0` = 0) appended to the pool `+0x13C`.
/// Then every pool hood loses his current order `+0x54` (vtable `[0](1)`, the deleting destructor; `+0x54` = 0):
/// the World's `route` and its `route.*` links (run 23h, EmuSteps "a shipped save" gang 1: the three pool hoods with
/// an order end with `+0x54` = 0, no draws).
pub fn dissolve_lieutenants(w: &mut World, g: ObjId) -> u32 {
    let mut n = 0;
    for field in ["t1f_a", "t1f_b"] {
        for lt in w.obj(g).child_list(field).to_vec() {
            if actions::demote(w, g, lt).is_ok() {
                n += 1;
            }
        }
    }
    for h in pool(w, g) {
        drop_current_order(w, h);
    }
    n
}

/// The current order `+0x54` deleted (the queued orders `+0x88` kept).
fn drop_current_order(w: &mut World, id: ObjId) {
    if let Some(c) = w.obj_mut(id).data.civilian_mut() {
        c.base.route = None;
    }
    w.obj_mut(id).links.retain(|l| !l.field.starts_with("route."));
}

/// "Released" candidate (`Gang_ai_hire` step 1, `Gang_ai_turn` step 9): one without a gang (`+0x74` none) gets gang
/// bits 0xF, bit 4 cleared and goes back to the people for hire, game list `+0x124` (`List_add_unique` 0x434960 with
/// `ECX = game + 0x124`: 0x6D7218 in the hire, 0x6D6216 in the turn); in every case he leaves the candidate list.
fn drop_candidate(w: &mut World, g: ObjId, c: ObjId) {
    let free = w.obj(c).link("+0x74").and_then(|r| r.obj()).is_none();
    let _ = g;
    actions::detach(w, c);
    if free {
        if let Some(h) = hb_mut(&mut w.obj_mut(c).data) {
            h.flags = (h.flags & !0x10) | 0xF;
        }
        w.list_add_unique(GameList::MixedA, c);
    }
}

/// `Gang_ai_hire` 0x6D7080 on gang `g` (index `gi`).
pub fn ai_hire(w: &mut World, g: ObjId, gi: u8, opponents: Opponents, out: &mut AiPeople) {
    // 1. candidates kept
    let cands = w.obj(g).child_list("any").to_vec();
    let free = pool(w, g).len() as i32;
    let (kept, may_hire) = candidates_kept(cands.len() as i32, opponents, free);
    let mut list = cands;
    while list.len() as i32 > kept && list.len() >= 2 {
        let c = list.pop().unwrap();
        drop_candidate(w, g, c);
        out.dropped += 1;
    }
    // 2. hiring
    let drive = gang(w, g).personality[1];
    if may_hire {
        for c in list.clone() {
            let gd = gang(w, g);
            let demand = actions::wage_inputs(w, c, gi).map_or(0, |i| i32::from(actions::demand_formula(&i)));
            let t = HireTest {
                gang_size: gd.size as i32,
                wage_bill: crate::hoods::wage_bill(w, g),
                demand,
                income: gd.legal_income.wrapping_add(gd.illegal_income) as i32,
                wage_expense: gd.wages as i32,
                cash: gd.cash as i32,
            };
            if !wants_member(&t, drive) {
                continue;
            }
            if let Some(old) = w.obj(c).link("+0x74").and_then(|r| r.obj()) {
                rehire(w, g, old, c, out);
                continue;
            }
            if w.obj(c).class != Class::Hood {
                continue;
            }
            let v = hood_view(w, c);
            let failed = gang(w, g).ai_hire_mask;
            let free_now = pool(w, g).len();
            if !(suits_failed_orders(v.intelligence, &v.skills, failed) || free_now < 4) {
                continue;
            }
            let wage = w.obj(c).data.hood_base().map_or(0, |h| i32::from(h.wage_paid as i16));
            let gd = gang_mut(w, g);
            gd.allowance = (gd.allowance as i32).wrapping_sub(wage) as u32;
            actions::detach(w, c);
            actions::add_member(w, g, c);
            actions::clear_links(w, c, &["+0xBC", "+0xC0"]);
            actions::attach(w, c, g, "hoods_a");
            let gd = gang_mut(w, g);
            gd.size = gd.size.wrapping_add(1);
            out.hired += 1;
        }
    }
    // 3.
    gang_mut(w, g).ai_hire_mask = 0;
    // 4. lieutenants into +0x11C
    let target = crate::gang_ai::lieutenants_wanted(pool(w, g).len() as i32);
    while (w.obj(g).child_list("t1f_b").len() as i32) < target {
        let p = pool(w, g);
        if !p.is_empty() {
            let views: Vec<HoodView> = p.iter().map(|&h| hood_view(w, h)).collect();
            // 0x6D55E0 with mask 0 takes nobody when every pool hood is busy: the original then makes a
            // lieutenant from NULL (0x499F80(NULL), vtable `+8` of NULL) and crashes (bug GA28, docs/BUGS.md; run 35
            // L4 emulator fuzz case sad_g1_s4_3); the port stops making lieutenants.
            let Some(k) = best_hood(0, &views) else {
                crate::draw_probe::note(|| "path GA28 hire: every pool hood busy".into());
                out.not_done.push("Gang_ai_hire: every pool hood busy");
                break;
            };
            let Some(lt) = actions::make_lieutenant(w, p[k]) else { break };
            actions::attach(w, lt, g, "t1f_b");
            out.lieutenants += 1;
        } else if w.obj(g).child_list("t1f_a").is_empty() {
            // 0x6D7840: every candidate walked costs his wage `+0x7E` (the allowance `+0x518` is lowered before the
            // type test), up to and including the first 0x1D, who is taken
            let mut cand = None;
            for c in w.obj(g).child_list("any").to_vec() {
                let wage = w.obj(c).data.hood_base().map_or(0, |h| i32::from(h.wage_paid as i16));
                let gd = gang_mut(w, g);
                gd.allowance = (gd.allowance as i32).wrapping_sub(wage) as u32;
                if w.obj(c).class == Class::Hood {
                    cand = Some(c);
                    break;
                }
            }
            let Some(c) = cand else { break };
            actions::detach(w, c);
            actions::add_member(w, g, c);
            let Some(lt) = actions::make_lieutenant(w, c) else { break };
            actions::attach(w, lt, g, "t1f_b");
            out.lieutenants += 1;
        } else if w.obj(g).child_list("t1f_a").iter().all(|&lt| w.obj(lt).child_list("hoods_a").is_empty()) {
            // 0x6D7A39: no +0x1A0 squad supplied a hood. Move the first
            // existing lieutenant to +0x11C, without creating a new one.
            let first = w.obj(g).child_list("t1f_a")[0];
            actions::attach(w, first, g, "t1f_b");
        } else {
            // 0x6D79C1 passes the old lieutenant, not the new one, to
            // +0x11C. World cannot give one lieutenant two owners.
            out.not_done.push("Gang_ai_hire: lieutenant from a +0xFC squad (no pool hood)");
            break;
        }
    }
}

/// `Gang_ai_hire` step 2, a candidate whose gang `+0x74` is `old` (0x6D7456..0x6D7630): `Gang_remove_member`
/// 0x6D87A0 on `old` ([`actions::sack`]), then the person is looked up again by his id (0x664E30); alive and a 0x1D:
/// `Gang_add_member`, the allowance `+0x518` -= his wage `+0x7E` (read after the add, which sets it to the demand),
/// out of game lists `+0x64` and `+0x124`, `+0xC0` / `+0xBC` = 0, appended to the pool `+0x13C`, size `+0x528` + 1.
/// No skill test. In the original he also stays in the candidate list (removed by step 9 without release, his
/// `+0x74` being set); in the World he leaves it now.
fn rehire(w: &mut World, g: ObjId, old: ObjId, c: ObjId, out: &mut AiPeople) {
    let Some(id) = w.obj(c).game_id else { return };
    actions::sack(w, old, c);
    w.refresh_index();
    let Some(p) = w.lookup(id) else { return };
    if w.is_removed(p) || w.obj(p).data.life_state().unwrap_or(0) != 0 || w.obj(p).class != Class::Hood {
        return;
    }
    actions::detach(w, p);
    actions::add_member(w, g, p);
    let wage = w.obj(p).data.hood_base().map_or(0, |h| i32::from(h.wage_paid as i16));
    let gd = gang_mut(w, g);
    gd.allowance = (gd.allowance as i32).wrapping_sub(wage) as u32;
    w.list_remove(GameList::Hoods, p);
    w.list_remove(GameList::MixedA, p);
    actions::clear_links(w, p, &["+0xBC", "+0xC0"]);
    actions::attach(w, p, g, "hoods_a");
    let gd = gang_mut(w, g);
    gd.size = gd.size.wrapping_add(1);
    out.hired += 1;
}

/// `Gang_ai_turn` step 9: every candidate still in `+0x27C` is released ([`drop_candidate`]) and removed.
pub fn release_candidates(w: &mut World, g: ObjId) -> u32 {
    let c = w.obj(g).child_list("any").to_vec();
    for &x in &c {
        drop_candidate(w, g, x);
    }
    c.len() as u32
}

// ---------------------------------------------------------------------------------------------------------------
// The goal tree on the World (GangTree_turn 0x677DE0)

use crate::gang_ai_tree::{expand, make_child, make_child_keep, subtree_has, GoalNode, GoalTree, Handlers};
use formats::save::objects::person::{TreeNode, TreeNodeHead, TreePriority};

/// The saved tree node (`0x674960`) as a [`GoalNode`].
pub fn goal_node(n: &TreeNode) -> GoalNode {
    GoalNode {
        kind: n.head.f_04 as u8,
        data: n.head.f_08,
        id: n.head.f_1c,
        priority: n.head.f_40.0,
        expanded: n.head.f_44 != 0,
        rerun: n.head.f_46 != 0,
        children: n.children.iter().map(goal_node).collect(),
        key: 0,
        serials: vec![],
    }
}

/// Numbers the nodes in pre-order ([`GoalNode::key`] = number + 1); a Bribe (36) node's person tag comes from its
/// `+0x8` link (`World::bribe_node_tag`), an A Case (40) node's case tag from its `+0xC` link
/// (`World::a_case_node_tag`).
fn number_nodes(w: &World, boss: ObjId, n: &mut GoalNode, next: &mut u32) {
    if n.kind == 0x24 {
        n.data[..4].copy_from_slice(&w.bribe_node_tag(boss, *next).to_le_bytes());
    }
    if n.kind == 0x28 {
        n.data[4..].copy_from_slice(&w.a_case_node_tag(boss, *next).to_le_bytes());
    }
    *next += 1;
    n.key = *next;
    for c in n.children.iter_mut() {
        number_nodes(w, boss, c, next);
    }
}

/// The nodes' [`GoalNode::key`]s in pre-order.
fn node_keys(n: &GoalNode, out: &mut Vec<u32>) {
    out.push(n.key);
    n.children.iter().for_each(|c| node_keys(c, out));
}

/// A [`GoalNode`] back in the saved form. `+0x18` is written as 0: the saver 0x674BA0 stores the live parent pointer
/// (`GangTreeNode_ctor` 0x674590 argument 5; a heap address, 0 for a root) and `GangTreeNode_load` 0x674960 reads
/// it back unchanged (it sets only `+0x14`, the tree, from its argument), so the saved bytes are not reproducible;
/// whether anything reads a loaded node's stale `+0x18` is not checked (run 48 C).
pub fn tree_node(n: &GoalNode) -> TreeNode {
    TreeNode {
        head: TreeNodeHead {
            f_1c: n.id,
            f_18: 0,
            f_04: u32::from(n.kind),
            f_44: u8::from(n.expanded),
            f_46: u8::from(n.rerun),
            f_40: TreePriority(n.priority),
            f_08: n.data,
        },
        children: n.children.iter().map(tree_node).collect(),
    }
}

/// The gang's tree (gang `+0x344`: root `+0x390`, presence `+0x350`, id counter `+0x34C`, counters `+0x394`).
pub fn goal_tree(w: &World, gi: usize) -> GoalTree {
    let g = crate::week::gang_data(w, gi);
    let mut present = [0u8; 61];
    present.copy_from_slice(&g.tree.f_350);
    let mut counts = [0i32; 61];
    for (k, c) in counts.iter_mut().enumerate() {
        *c = i32::from_le_bytes(g.f_394[4 * k..4 * k + 4].try_into().unwrap());
    }
    let mut root = g.tree.root.as_ref().map(goal_node);
    if let Some(r) = root.as_mut() {
        number_nodes(w, w.gangs[gi].boss, r, &mut 0);
    }
    GoalTree { root, present, next_id: g.tree.f_34c, counts }
}

/// Writes a [`GoalTree`] back into the gang; the nodes' chunk-12 links move with them
/// (`World::store_tree`).
pub fn store_goal_tree(w: &mut World, gi: usize, t: &GoalTree) {
    let mut keys = Vec::new();
    if let Some(r) = &t.root {
        node_keys(r, &mut keys);
    }
    let boss = w.gangs[gi].boss;
    w.store_tree(boss, t.root.as_ref().map(tree_node), &keys);
    let g = crate::week::gang_data_mut(w, gi);
    g.tree.f_350.copy_from_slice(&t.present);
    g.tree.f_34c = t.next_id;
    for (k, c) in t.counts.iter().enumerate() {
        g.f_394[4 * k..4 * k + 4].copy_from_slice(&c.to_le_bytes());
    }
}

fn blocks(w: &World, gi: usize) -> i32 {
    crate::week::territory_grid(crate::week::gang_data(w, gi)).data.iter().map(|b| b.count_ones() as i32).sum()
}

/// Goal handlers on the World. See `run_handler_inner` for the dispatch and
/// the unsupported branches which keep the node and record its type.
pub struct WorldHandlers<'a> {
    pub w: &'a mut World,
    pub gi: usize,
    /// Handler types run, in order.
    pub ran: Vec<u8>,
    /// Handler types met that are not ported (their nodes are left as they are, result 1).
    pub unported: Vec<u8>,
    /// The planning list: orders made by the handlers, in order.
    pub orders: Vec<AiOrder>,
    /// Gang `+0x55C` (200 × 160, not saved): tiles the Extort nodes took this week (cleared weekly by
    /// `Gang_week_update` 0x6D08A0 at 0x6D0807). A fresh grid per turn is exact: `Gang_ai_plan` runs once a week and
    /// only for a gang with `+0x4CD` = 0 and clear life flags, the same tests that reach the clear; the Extort
    /// node (`gang_ai_extort`) is its only known user (run 49 c3, code-read).
    pub planned_55c: formats::save::objects::BitGrid,
    /// Bribes offered to the lawyer and kill-order targets (`crate::gang_ai_handlers3`).
    pub h3: crate::gang_ai_handlers3::Extra,
    /// Tree bytes `+0x49` / `+0x4A` (law / accountants' offices searched this turn, `crate::gang_ai_handlers8`).
    pub h8: crate::gang_ai_handlers8::OfficeFlags,
    /// Set-up orders (9) of Set Up Illegal: (index in `orders`, the order with its `+0x4C..+0x50`).
    pub h6: Vec<(usize, crate::gang_ai_handlers6::BizOrder)>,
    /// Bug-fix options of this planning (default = the original).
    pub fixes: AiPlanFixes,
    /// The nodes whose handler is running (innermost last): their id and the serials of the orders they made
    /// (moved into [`GoalNode::serials`] when the handler returns).
    pub running: Vec<(u32, Vec<i16>)>,
}

/// `GangPlan_block_orders` creates an order even when its trimmed area is empty. The original's `GangPlan_new_order`
/// appends that deleted order's `+0x08` serial to the active node's `+0x20` list before the destructor; `tail == 2`
/// means `next_serial` is that first serial and the second is consumed by `+0x0A`.
fn record_empty_block_order_serial(running: &mut [(u32, Vec<i16>)], next_serial: i16, tail: i16) {
    match tail {
        0 => {}
        2 => running.last_mut().expect("block orders run inside a goal-node handler").1.push(next_serial),
        _ => unreachable!("empty block order consumes two serials, got {tail}"),
    }
}

impl Handlers for WorldHandlers<'_> {
    fn biz_orders(&mut self, node: &GoalNode, orders: &mut Vec<crate::gang_ai_handlers4::BizOrder>) {
        let o = std::mem::take(orders);
        self.convert_biz_orders(node, o);
    }

    fn swap_rng(&mut self, rng: &mut crate::rng::GameRng) {
        std::mem::swap(rng, &mut self.w.rng);
    }

    /// As the emulator's "X6773f0" probe (tools/ghidra_scripts/EmuMarker.java) on `GangTreeNode_expand`.
    fn on_expand(&self, node: &GoalNode) {
        crate::draw_probe::note(|| format!("E kind={} id={} data={:02x?} seed={:x}", node.kind, node.id, &node.data[..2], self.w.rng.seed));
    }

    fn fix_ga13(&self) -> bool { self.fixes.ga13 }

    fn run(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        self.running.push((node.id, vec![]));
        let r = self.run_handler(tree, node);
        if let Some((_, s)) = self.running.pop() {
            node.serials.extend(s);
        }
        r
    }
}

impl WorldHandlers<'_> {
    /// The handler of `node`'s type ([`Handlers::run`] without the node-list bookkeeping); with `GX_TIMING=1` each
    /// call is timed under "kind N" (docs/status/perf.md).
    fn run_handler(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        if !crate::timing::enabled() {
            return self.run_handler_inner(tree, node);
        }
        let kind = node.kind;
        let t = std::time::Instant::now();
        let r = self.run_handler_inner(tree, node);
        crate::timing::add_str(&format!("kind {kind}"), t.elapsed());
        r
    }

    fn run_handler_inner(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        self.ran.push(node.kind);
        crate::draw_probe::note(|| format!("N kind={} id={} data={:02x?} seed={:x}", node.kind, node.id, &node.data[..2], self.w.rng.seed));
        match node.kind {
            49 => crate::gang_ai_tree::win_game(tree, node, self),
            25 => self.sole_leader(tree, node),
            22 => self.make_me_strong(tree, node),
            23 => self.make_them_weak(tree, node),
            1 => self.gain_money(tree, node),
            2 | 16 | 17 => crate::gang_ai_business_goals::run(self, tree, node),
            27 | 28 => crate::gang_ai_rival_goals::run(self, tree, node),
            14 => self.expand_territory(tree, node),
            45 => self.buy_weapons(tree, node),
            24 => self.consolidate(node),
            15 => self.extort(node),
            47 => crate::gang_ai_known::run(self, tree, node),
            48 => self.take_over_protection(node),
            31 => {
                let inp = crate::gang_ai_officials::officials_input(self.w, self.gi);
                crate::gang_ai_officials::officials(tree, node, &inp, self)
            }
            32 => {
                let s = crate::gang_ai_officials::fbi_suspicion(self.w, self.gi);
                let acc = crate::gang_ai_officials::has_accountant(self.w, self.gi);
                crate::gang_ai_officials::fbi(tree, node, s, acc, self)
            }
            46 => {
                let d = crate::gang_ai_officials::buy_vehicles_world(self.w, self.gi);
                crate::gang_ai_officials::buy_vehicles(tree, node, d, self)
            }
            38 => {
                let chief = crate::gang_ai_handlers2::police_chief_tag(self.w);
                crate::gang_ai_handlers2::police_chief(tree, node, chief, self)
            }
            34 => crate::gang_ai_handlers2::court_cases(tree, node, self),
            40 => self.a_case(tree, node),
            26 => {
                let inp = crate::gang_ai_handlers2::attack_enemy_input(self.w, self.gi, node.data[0]);
                crate::gang_ai_handlers2::attack_enemy(tree, node, &inp, self)
            }
            36 => self.bribe(tree, node),
            60 => {
                let inp = crate::gang_ai_handlers3::hit_boss_input(self.w, self.gi, node.data[0]);
                let (r, o) = crate::gang_ai_handlers3::hit_boss(&inp, u32::from(node.data[0]));
                // 0x740100: `+0x20` = the target gang's object (`Game_gang_by_index` 0x666AC0); `h3.targets` holds
                // `ObjId` indices
                let t = usize::from(node.data[0]);
                let o = o.map(|mut k| {
                    if let Some(s) = self.w.gangs.get(t) {
                        k.target = s.boss.0;
                    }
                    k
                });
                self.kill_order(node, o);
                r
            }
            58 => {
                let inp = crate::gang_ai_handlers3::attack_accounts_input(self.w, node.data[0]);
                let (r, o) = crate::gang_ai_handlers3::attack_accounts(tree, node, &inp, self);
                self.kill_order(node, o);
                r
            }
            55 | 57 => self.attack_business(tree, node),
            56 => crate::gang_ai_handlers4::attack_protection_world(self, tree, node),
            54 => crate::gang_ai_patrol::attack_robbery_world(self, node),
            29 if node.data[0] & crate::gang_ai_handlers7::INFO_INFORMER != 0 => {
                // the informer branch (latent: only Attack People, never created, sets the flag)
                let t = usize::from(node.data[0] & 0xF);
                let list = crate::gang_ai_handlers7::informer_offers(self.w, self.gi, t);
                let offers: Vec<_> = list.iter().map(|x| x.1).collect();
                let allowance = crate::week::gang_data(self.w, self.gi).allowance as i32;
                let (r, paid) = crate::gang_ai_handlers7::obtain_info_informer(tree, node, &offers, allowance, self);
                if let Some((i, price)) = paid {
                    crate::gang_ai_handlers7::informer_pay(self.w, self.gi, t, offers[i].knows, price);
                }
                r
            }
            29 => {
                let (bw, bh) = (self.w.game.city.blocks_w, self.w.game.city.blocks_h);
                let mut planned = self.h3.planned_57c.take().unwrap_or_else(|| crate::plans::grid(bw, bh));
                let intel = self.h3.intel.get(usize::from(node.data[0] & 0xF)).map(|r| r.grid.clone());
                let r = crate::gang_ai_handlers7::obtain_info_world(self.w, self.gi, node, &mut planned, intel.as_ref(), self.fixes.ga22);
                self.h3.planned_57c = Some(planned);
                match r {
                    Ok((r, (areas, tail))) => {
                        for a in areas {
                            let k = self.new_order(node, crate::gang_ai_handlers7::EXPLORE);
                            self.orders[k].serial[1] = crate::gang_ai_recruit::take_serial(self.w);
                            self.orders[k].men = 1;
                            self.orders[k].area = Some(a);
                        }
                        crate::gang_ai_recruit::take_serials(self.w, tail);
                        r
                    }
                    Err(_) => {
                        self.unported.push(29);
                        1
                    }
                }
            }
            12 => match crate::gang_ai_handlers7::rob_business_world_with(self.w, self.gi, node, self.fixes) {
                Ok((r, orders)) => {
                    for o in orders {
                        let k = self.new_order(node, 21);
                        self.orders[k].pos = Pos { x: o.x as i16, y: o.y as i16, ..crate::path::NONE };
                        self.orders[k].men = o.manpower;
                    }
                    r
                }
                Err(_) => {
                    self.unported.push(12);
                    1
                }
            },
            30 => self.recruit_tree_node(node),
            39 => self.recruit_lawyer(tree, node),
            37 => self.donate(tree, node),
            53 => self.recruit_accountant(node),
            50 => crate::gang_ai_handlers9::elections(tree, node, self),
            51 | 52 => crate::gang_ai_election_goals::run(self, tree, node),
            3 => self.buy_legal_node(tree, node),
            6 => self.set_up_illegal_node(tree, node),
            43 => self.new_hq_node(tree, node),
            59 => crate::gang_ai_handlers9::stop_winner_world(self, tree, node),
            41 => crate::gang_ai_handlers9::assets_world(self, tree, node),
            7 | 8 | 13 | 18 | 19 | 21 => crate::gang_ai_protection::run(self, tree, node),
            // 0x6773F0: cases without a handler and handlers that always
            // return zero. A loaded tree can contain these even if this
            // planner never creates them. Failure triggers parent replanning.
            0 | 4 | 5 | 9 | 10 | 11 | 20 | 33 | 35 | 42 | 44 => 0,
            k => {
                self.unported.push(k);
                1
            }
        }
    }
}

impl crate::gang_ai_handlers2::CourtWorld for WorldHandlers<'_> {
    fn court_bribe_targets(&mut self) -> Vec<u32> {
        crate::gang_ai_handlers2::bribe_targets(self.w, self.gi)
    }
    fn court_case_count(&mut self) -> usize {
        crate::court_week::court_cases(self.w).len()
    }
    fn court_case(&mut self, k: usize) -> crate::gang_ai_handlers2::CaseView {
        crate::gang_ai_handlers2::case_view(self.w, k, self.gi)
    }
    fn court_case_verdict(&mut self, k: usize) -> u8 {
        crate::court_week::case_verdict(self.w, k)
    }
    fn court_case_mark(&mut self, k: usize) {
        crate::court_week::set_case_handled(self.w, k)
    }
}

impl WorldHandlers<'_> {
    /// 0x6AF840 (`gang_ai::sole_leader_pressure`).
    fn sole_leader(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        node.rerun = true;
        node.expanded = false;
        let w = &mut *self.w;
        let nb = w.gang_bytes();
        let shares: Vec<i32> = (0..nb).map(|k| crate::week::power_share_of(w, k)).collect();
        let alive: Vec<bool> = (0..nb).map(|k| crate::week::gang_alive(w, k)).collect();
        let g = crate::week::gang_data(w, self.gi);
        let p = crate::gang_ai::Personality::from_bytes(g.personality);
        let mut h = crate::week::gang_hostility(g);
        let sole = crate::gang_ai::sole_leader_pressure(self.gi, &shares, &alive, &p, &mut h);
        set_hostility(w, self.gi, h);
        if sole {
            node.expanded = true;
            return 2;
        }
        for kind in crate::gang_ai::SOLE_LEADER_CHILDREN {
            let kind = kind as u8;
            if !subtree_has(node, kind) {
                make_child(tree, node, kind, &|_| {}, self);
            }
        }
        u8::from(!node.children.is_empty())
    }

    /// 0x4B0990 (`gang_ai::make_me_strong_children`).
    fn make_me_strong(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        let w = &*self.w;
        let own = crate::hoods::gang_size(w, w.gangs[self.gi].boss);
        let own_blocks = blocks(w, self.gi);
        let gangs: Vec<(i32, i32)> = (0..w.gang_bytes())
            .filter(|&k| crate::week::gang_alive(w, k))
            .map(|k| (crate::hoods::gang_size(w, w.gangs[k].boss), blocks(w, k)))
            .collect();
        let wanted = crate::gang_ai::make_me_strong_children(own, own_blocks, &gangs);
        node.rerun = true;
        node.expanded = false;
        let mut any = false;
        for kind in wanted {
            let kind = kind as u8;
            if subtree_has(node, kind) {
                continue;
            }
            let init = |n: &mut GoalNode| {
                if n.kind == 14 {
                    n.data[..2].copy_from_slice(&10i16.to_le_bytes());
                }
            };
            let r = make_child(tree, node, kind, &init, self);
            any |= r == 1 || r == 2;
        }
        u8::from(any || !node.children.is_empty())
    }

    /// 0x73A130 (`gang_ai::make_them_weak_targets`): an Attack Enemy (26) child per hostile live gang.
    fn make_them_weak(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        node.rerun = true;
        node.expanded = false;
        let w = &*self.w;
        let g = crate::week::gang_data(w, self.gi);
        let nb = w.gang_bytes();
        let stance = &g.stance.bytes()[..nb];
        let power = &g.ai_power.0[..nb];
        let alive: Vec<bool> = (0..nb).map(|k| crate::week::gang_alive(w, k)).collect();
        let has: Vec<bool> = (0..nb).map(|u| node.children.iter().any(|c| c.kind == 26 && usize::from(c.data[0]) == u)).collect();
        let mut any = false;
        for (u, prio) in crate::gang_ai::make_them_weak_targets_with(self.gi, stance, power, &alive, &has, self.fixes.ga3) {
            let init = move |n: &mut GoalNode| {
                n.data[0] = u as u8;
                n.priority = prio;
            };
            let r = make_child(tree, node, 26, &init, self);
            any |= r == 1 || r == 2;
        }
        u8::from(any || !node.children.is_empty())
    }
}

impl WorldHandlers<'_> {
    /// Gain Money 0x695CE0 (`gang_ai_goals::GAIN_MONEY_OPTIONS`; re-run every turn). `+0x08` = target money.
    fn gain_money(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        node.rerun = true;
        let target = i32::from_le_bytes(node.data[..4].try_into().unwrap());
        let g = crate::week::gang_data(self.w, self.gi);
        let row = usize::from(g.personality[2] & 3);
        let budget = g.allowance as i32;
        let opts = crate::gang_ai_goals::GAIN_MONEY_OPTIONS[row];
        let init = move |n: &mut GoalNode| n.data[..4].copy_from_slice(&target.to_le_bytes());
        if node.children.is_empty() {
            if target <= budget {
                return 2;
            }
            let mut found = false;
            for &(t, min) in &opts {
                if found {
                    break;
                }
                if !tree.has(t) && min < target {
                    found = make_child_keep(tree, node, t, &init, self) != 0;
                }
            }
            if !found {
                for &(t, min) in &opts {
                    if found {
                        break;
                    }
                    if t != 6 && min < target {
                        found = make_child_keep(tree, node, t, &init, self) != 0;
                    }
                }
            }
            if !found {
                found = make_child_keep(tree, node, 19, &init, self) != 0;
            }
            if !found {
                return 0;
            }
        } else {
            let first = node.children[0].kind;
            for &(t, min) in &opts {
                if t == first {
                    break;
                }
                if !tree.has(t) && min < target {
                    for c in std::mem::take(&mut node.children) {
                        tree.delete(c);
                    }
                    break;
                }
            }
        }
        node.expanded = true;
        1
    }

    /// Expand Territory 0x676690 (`gang_ai_goals::ExpandTerritory`, i16 `+0x08` target, `+0x0A` held): below the
    /// target a child Extort (15, allowed even when one exists) with i16 `+0x08` = blocks still wanted.
    fn expand_territory(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        let mut e = crate::gang_ai_goals::ExpandTerritory {
            target: i16::from_le_bytes([node.data[0], node.data[1]]),
            held: i16::from_le_bytes([node.data[2], node.data[3]]),
        };
        let r = e.run(blocks(self.w, self.gi) as i16);
        node.data[..2].copy_from_slice(&e.target.to_le_bytes());
        node.data[2..4].copy_from_slice(&e.held.to_le_bytes());
        let Some(n) = r else {
            node.expanded = true;
            return 2;
        };
        let mut c = tree.new_node(15);
        c.data[..2].copy_from_slice(&n.to_le_bytes());
        match expand(tree, &mut c, self) {
            1 => {
                if node.children.len() < 20 {
                    node.children.push(c);
                } else {
                    tree.delete(c);
                }
                node.expanded = true;
                1
            }
            2 => {
                tree.delete(c);
                node.expanded = false;
                1
            }
            _ => {
                tree.delete(c);
                0
            }
        }
    }

    /// Buy weapons 0x4B76B0 (`gang_ai_goals::buy_weapons`, GA6 reproduced): 0 (dropped, made again next week) unless
    /// a Gain Money child is kept.
    fn buy_weapons(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        let boss = self.w.gangs[self.gi].boss;
        let size = crate::hoods::gang_size(self.w, boss);
        let g = crate::week::gang_data_mut(self.w, self.gi);
        let mut stock = crate::gang_ai_goals::WeaponStock {
            w10: g.stock_weapon10 as i32,
            w9: g.stock_weapon9 as i32,
            w2: g.stock_weapon2 as i32,
            w1: g.stock_weapon1 as i32,
            w3: g.stock_weapon3 as i32,
        };
        let (mut budget, mut cash) = (g.allowance as i32, g.cash as i32);
        // the price table game +0x2542 is written only by Game_ctor (run 48 C): its constants
        let r = crate::gang_ai_goals::buy_weapons(&mut stock, size, &mut budget, &mut cash, &crate::gang_ai_goals::DEFAULT_WEAPON_PRICES, self.fixes.ga6);
        g.stock_weapon10 = stock.w10 as u32;
        g.stock_weapon9 = stock.w9 as u32;
        g.stock_weapon2 = stock.w2 as u32;
        g.stock_weapon1 = stock.w1 as u32;
        g.stock_weapon3 = stock.w3 as u32;
        g.allowance = budget as u32;
        g.cash = cash as u32;
        if let crate::gang_ai_goals::BuyWeapons::NeedMoney(t) = r {
            let init = move |n: &mut GoalNode| n.data[..4].copy_from_slice(&t.to_le_bytes());
            let mut c = tree.new_node(1);
            init(&mut c);
            if expand(tree, &mut c, self) != 0 {
                if node.children.len() < 20 {
                    node.children.push(c);
                } else {
                    tree.delete(c);
                }
                node.expanded = true;
                return 1;
            }
            tree.delete(c);
        }
        0
    }
}

fn set_hostility(w: &mut World, gi: usize, h: [u8; crate::gang_slots::MAX_GANGS]) {
    let boss = w.gangs[gi].boss;
    if let Some(hb) = hb_mut(&mut w.obj_mut(boss).data) {
        hb.base.base.base.hostility = crate::gang_slots::GangBytes(h);
    }
}

/// What [`tree_turn`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeTurn {
    /// The expand result of the root (0 / 1 / 2).
    pub result: u8,
    /// The gang had no root (not met: every gang of the shipped saved games has one).
    pub no_root: bool,
    pub ran: Vec<u8>,
    pub unported: Vec<u8>,
    /// The orders the handlers made (the list `Gang_ai_plan` groups into jobs).
    pub orders: Vec<AiOrder>,
    /// Bribes offered to the lawyer and kill-order targets (`crate::gang_ai_handlers3`).
    pub h3: crate::gang_ai_handlers3::Extra,
    /// Set-up orders of Set Up Illegal (`WorldHandlers::h6`).
    pub h6: Vec<(usize, crate::gang_ai_handlers6::BizOrder)>,
}

/// `GangTree_turn` 0x677DE0 for gang `gi`: tree bytes `+0x49` / `+0x4A` (the law / accountant office search flags,
/// presence slots 61 / 62 — outside the 61 saved bytes, so not kept here) cleared, the root expanded.
pub fn tree_turn(w: &mut World, gi: usize) -> TreeTurn {
    tree_turn_with(w, gi, AiPlanFixes::default())
}

/// [`tree_turn`] with bug-fix options.
pub fn tree_turn_with(w: &mut World, gi: usize, fixes: AiPlanFixes) -> TreeTurn {
    crate::gang_ai_tree::set_fix_ga14(fixes.ga14);
    let r = tree_turn_inner(w, gi, fixes);
    crate::gang_ai_tree::set_fix_ga14(false);
    r
}

fn tree_turn_inner(w: &mut World, gi: usize, fixes: AiPlanFixes) -> TreeTurn {
    let mut t = goal_tree(w, gi);
    let mut out = TreeTurn::default();
    let Some(mut root) = t.root.take() else {
        out.no_root = true;
        return out;
    };
    // Gang_ai_turn 0x6D6070 step 5: GangIntel_update 0x6DEED0 on every record but ours, before the planning.
    let h3 = crate::gang_ai_handlers3::Extra { intel: crate::gang_intel::intel_update_world(w, gi), ..Default::default() };
    let planned_55c = w.rule_size().tile_grid();
    let mut h = WorldHandlers { w, gi, ran: vec![], unported: vec![], orders: vec![], planned_55c, h3, h8: Default::default(), h6: vec![], fixes, running: vec![] };
    out.result = expand(&mut t, &mut root, &mut h);
    out.h3 = std::mem::take(&mut h.h3);
    out.h6 = std::mem::take(&mut h.h6);
    out.ran = h.ran;
    out.unported = h.unported;
    out.orders = h.orders;
    // (each planning-list order took its order serials when it was made: `WorldHandlers::push_order`)
    t.root = Some(root);
    store_goal_tree(w, gi, &t);
    add_node_serials(w, gi, &t);
    out
}

/// `GangPlan_new_order` 0x6751F0 appends the new order's serial `+0x08` (as a sign-extended int, `List_add_unique`
/// 0x67A2E0 on a fresh pointer: always appended) to the list `+0x20` of the node that made it (`this`; saved as
/// plain numbers by `GangTreeNode_write_refs` 0x675040). Node ids repeat (only some types take a new id), so the
/// serials travel with the node ([`GoalNode::serials`]); on the World they become `tree.node.+0x20` links of the gang
/// (node = pre-order number) after the loaded ones. A node deleted in the planning takes its list with it (run 36 D:
/// the AI gangs' node lists after the processing, tests/run35_week_fields.rs).
fn add_node_serials(w: &mut World, gi: usize, t: &GoalTree) {
    fn pre<'a>(n: &'a GoalNode, out: &mut Vec<&'a [i16]>) {
        out.push(&n.serials);
        n.children.iter().for_each(|c| pre(c, out));
    }
    let mut lists = vec![];
    if let Some(r) = &t.root {
        pre(r, &mut lists);
    }
    let boss = w.gangs[gi].boss;
    let o = w.obj_mut(boss);
    for (i, s) in lists.into_iter().enumerate() {
        let i = i as u32;
        let mut j = o.links.iter().filter(|l| l.field == "tree.node.+0x20" && l.at[0] == i).map(|l| l.at[1] + 1).max().unwrap_or(0);
        for &v in s {
            o.links.push(crate::world::Link {
                field: "tree.node.+0x20",
                at: [i, j, 0],
                target: crate::world::Ref::Unresolved { id: i32::from(v) as u32, lookup: crate::world::Lookup::Ignored },
            });
            j += 1;
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Orders made by the handlers, Consolidate Territory (24), and the order allocation of Gang_ai_plan 0x6D4690

use crate::behaviour::Pos;

/// An order of the planning list (`GangPlan_new_order` 0x6751F0, 0x58 bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiOrder {
    /// `+0x04` the id of the node that made it.
    pub node: i32,
    /// `+0x14` type.
    pub kind: u8,
    /// `+0x15` manpower (`crime.txt` manpower unless the handler sets it).
    pub men: u8,
    /// `+0x54` = the node's `+0x40` when the order was made.
    pub bonus: i32,
    /// `+0x18` place.
    pub pos: Pos,
    /// `+0x2C` area (block grid 40 × 32 or tile grid 200 × 160).
    pub area: Option<formats::save::objects::BitGrid>,
    /// `+0x08` / `+0x0A` the order serials (global 0x79D59C): `GangPlan_new_order` 0x6751F0 takes one for both
    /// (`ReportObject_ctor(0, 1)`), `GangPlan_block_orders` 0x6753B0 / `GangPlan_patrol_orders` 0x675A30 then give
    /// `+0x0A` the next one. Set by [`WorldHandlers::push_order`] / [`WorldHandlers::push_block_order`] when the order
    /// is made; `Lieutenant_add_plan` 0x48F860 copies them into the plan head `+4` / `+6` (run 34 U2, emulator
    /// "plansx").
    pub serial: [i16; 2],
}

impl WorldHandlers<'_> {
    /// Bribe 0x4B3970 (`crate::gang_ai_handlers3::bribe`) on the World: allowance `+0x518`; an offered bribe is
    /// recorded in `h3.lawyer_bribes` and given to the lawyer as a job (`order_issue::lawyer_give` on his job list
    /// `+0xF0`, checked with `lawyer_check` 0x760880 and taken back on a negative result; run 35 K2). Every price is ported (run 25: `bribe_input` is always `Some`).
    /// Donate 0x4B35F0 (`crate::gang_ai_donate`, run 38 C): the place search, then a donate order (8) with the amount
    /// when it is below the allowance (charged at once), else a Gain Money (1) child for the amount.
    fn donate(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        let Some((x, y)) = crate::gang_ai_donate::donate_place(self.w, self.gi) else { return 0 };
        let amount = crate::gang_ai_donate::place_donation(self.w, x, y);
        let allowance = crate::week::gang_data(self.w, self.gi).allowance as i32;
        if amount < allowance {
            crate::week::gang_data_mut(self.w, self.gi).allowance = (allowance - amount) as u32;
            let k = self.new_order(node, crate::gang_ai_donate::DONATE_ORDER);
            self.orders[k].pos = crate::gang_ai_donate::order_pos(x, y);
            self.h3.money.push((k, amount));
            node.expanded = true;
            return 2;
        }
        match crate::gang_ai_tree::make_child(tree, node, 1, &|n| n.data[..4].copy_from_slice(&amount.to_le_bytes()), self) {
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

    fn bribe(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        let tag = u32::from_le_bytes(node.data[..4].try_into().unwrap());
        let Some(inp) = crate::gang_ai_handlers3::bribe_input(self.w, self.gi, tag) else {
            self.unported.push(36);
            return 1;
        };
        let mut budget = crate::week::gang_data(self.w, self.gi).allowance as i32;
        let mut offered = false;
        let r = crate::gang_ai_handlers3::bribe(tree, node, &inp, &mut budget, &mut offered, self);
        // Only the offered path charges the allowance (0x4B3970 subtracts the price from `+0x518` itself). The other
        // paths may expand a Recruit Lawyer / Gain Money child whose handlers spend `+0x518` (e.g. Set Up Illegal
        // buying premises); writing the value read before the child back would undo those charges (run 37 E2:
        // an original gang-turn probe: the next Set Up Illegal sees the reduced allowance).
        if offered {
            crate::week::gang_data_mut(self.w, self.gi).allowance = budget as _;
        }
        if offered {
            self.h3.lawyer_bribes.push(tag);
            // run 35 K2: the bribe order (`ReportObject_ctor` 0x566900(0, 1): one order serial) of type 0x29 with the
            // person `+0x18`, given to the gang's lawyer `+0x48C` (`Lawyer_job_add` 0x760A70: a new job, its head
            // `OrderHead_ctor`: the second serial), checked (`Lawyer_jobs_check` 0x760880) and taken back on a
            // negative result (`Lawyer_job_remove` 0x760BF0); the template is freed. The job is started by the
            // lawyer's weekly 0x760E00 at the end of this turn (`Lawyer_start_plan` 0x75F2A0: a new order on his
            // queue, the third serial; emulator serial trace of the second played week of save B, gang 2).
            let mut head = crate::tick::people::new_order(&mut self.w.order_serial);
            head.f_10 = 0x29;
            let law = self.w.obj(self.w.gangs[self.gi].boss).child_list("t1b").first().copied();
            match law {
                Some(law) => {
                    crate::gang_ai_recruit::take_serials(self.w, 1);
                    let job = crate::order_issue::lawyer_give(self.w, law, &mut head, Some(ObjId(tag)));
                    if crate::order_issue::lawyer_check(self.w, self.gi, law) < 0 {
                        crate::order_issue::lawyer_job_remove(self.w, law, job.handle);
                    }
                }
                None => crate::gang_ai_recruit::take_serials(self.w, 1),
            }
        }
        r
    }

    /// Attack IBusiness (55) / Attack LBusiness (57) (`crate::gang_ai_handlers4::attack_business`) on the World.
    /// The intel list of the target t's businesses (gang `+0x5B8` / `+0x5D8` + 0x94 t) comes from `h3.intel[t]`
    /// (`crate::gang_intel::biz_intel_world`; t >= 4 or no records: empty; t >= 4 is not reachable, run 49 c: every
    /// target byte comes from an Attack Enemy (26) node, made by Make Them Weak 0x73A130 for gang slots 0..3 or by
    /// Elections for a candidate gang's `+0xF8`, and is copied down to Attack Enemy's children and Attack Accounts'
    /// 57). Kill orders (26) put the controller's `ObjId` index in `h3.targets`; explore (strategy 2)
    /// becomes block orders 12 over a map-sized block grid (0x6753B0, `gang_ai_handlers7::block_orders_world`);
    /// strategy 4's candidates are `gang_intel::WorldIntel::uncontrolled_anchors` (its orders' flag 4 goes into
    /// `h3.order_flags` and on into the plans).
    fn attack_business(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        let t = usize::from(node.data[0]);
        let stance = if t < self.w.gang_bytes() { crate::week::gang_data(self.w, self.gi).stance[t] } else { 0 };
        let list = match self.h3.intel.get(t) {
            Some(rec) if t < 4 => crate::gang_intel::biz_intel_world(self.w, rec, node.kind == crate::gang_ai_handlers4::ATTACK_IBUSINESS),
            _ => vec![],
        };
        let mut rng = self.w.rng;
        // strategy 4's candidates of the listed blocks, looked up before the call (it borrows `self` as handlers)
        let blocks: std::collections::HashMap<(i32, i32), Vec<(u16, u16)>> = {
            let wi = crate::gang_intel::WorldIntel::new(self.w);
            list.iter()
                .map(|b| (i32::from(b.tile.pos.0 / 5), i32::from(b.tile.pos.1 / 5)))
                .map(|k| (k, wi.uncontrolled_anchors(k.0, k.1)))
                .collect()
        };
        let r = {
            let cands = |bx: i32, by: i32| blocks.get(&(bx, by)).cloned().unwrap_or_default();
            let cands: crate::gang_ai_handlers4::BlockCandidates = &cands;
            crate::gang_ai_handlers4::attack_business(node.kind, tree, node, stance, &list, &mut rng, self.fixes.ga4, Some(cands), self)
        };
        self.w.rng = rng;
        match r {
            Ok((r, orders)) => {
                // what the handler kept (it hands its orders over before its Obtain Info child: biz_orders)
                self.convert_biz_orders(node, orders);
                r
            }
            Err(_) => {
                self.unported.push(node.kind);
                1
            }
        }
    }

    /// The orders of Attack IBusiness / LBusiness put on the planning list (`GangPlan_new_order` 0x6751F0; explore:
    /// `GangPlan_block_orders` 0x6753B0), in the handler's order.
    fn convert_biz_orders(&mut self, node: &GoalNode, orders: Vec<crate::gang_ai_handlers4::BizOrder>) {
        for o in orders {
            match o {
                crate::gang_ai_handlers4::BizOrder::At { kind, x, y, target } => {
                    let k = self.new_order(node, kind);
                    self.orders[k].pos = Pos { x: x as i16, y: y as i16, ..crate::path::NONE };
                    if let Some(tag) = target {
                        self.h3.targets.push((k, tag));
                    }
                }
                crate::gang_ai_handlers4::BizOrder::Picked { kind, x, y } => {
                    let k = self.new_order(node, kind);
                    self.orders[k].pos = Pos { x: x as i16, y: y as i16, ..crate::path::NONE };
                    // 0x73C3B0 / 0x73DEE0: `+0x10 |= 4` after GangPlan_new_order (the plan's repeat flag)
                    self.h3.order_flags.push((k, crate::plans::flag::REPEAT));
                }
                crate::gang_ai_handlers4::BizOrder::Explore(blocks) => {
                    // GA26: 0x73C3B0 / 0x73DEE0 strategy 2 allocate the grid (BitGrid_alloc 0x4124E0) with
                    // `Map_width_blocks` 0x664E10 twice, so it is 40 × 40 on a 40 × 32 map (run 34 J,
                    // emulator save B: the explore orders' areas are 40 × 40 and split differently)
                    let (bw, bh) = (self.w.game.city.blocks_w, self.w.game.city.blocks_h);
                    let bh = if fix_ga26() { bh } else { bw };
                    let mut g = crate::plans::grid(bw, bh);
                    for (bx, by) in blocks {
                        crate::plans::gset(&mut g, i32::from(bx), i32::from(by));
                    }
                    let (areas, tail) = crate::gang_ai_handlers7::block_orders_world(self.w, self.gi, 12, g);
                    for area in areas {
                        let k = self.new_order(node, 12);
                        self.orders[k].serial[1] = crate::gang_ai_recruit::take_serial(self.w);
                        self.orders[k].men = 1;
                        self.orders[k].area = Some(area);
                    }
                    crate::gang_ai_recruit::take_serials(self.w, tail);
                }
            }
        }
    }

    /// A kill order (26) of Hit Boss / Attack Accounts on the planning list; its target `+0x20` in `h3.targets`.
    fn kill_order(&mut self, node: &GoalNode, o: Option<crate::gang_ai_handlers3::KillOrder>) {
        let Some(o) = o else { return };
        let k = self.new_order(node, crate::gang_ai_handlers3::KILL);
        self.orders[k].pos = o.pos;
        if let Some(m) = o.men {
            self.orders[k].men = m;
        }
        self.h3.targets.push((k, o.target));
    }

    /// A Case (40) 0x4B2150 (run 42 b, decompile + disassembly; the importance-4 / Gain Money path checked in the
    /// emulator, save B week 73 gang 1). `+0x08` importance, `+0x0C` the court case (here its index).
    ///
    /// 1. The case gone, closed (state 3) or its verdict (0x485B10, **drawn again**) not 2: `+0x44` = 1, the case's
    ///    byte `+8` = 0, `+0x0C` = 0, done (2).
    /// 2. The event's jurors (`+0x3C`, 8 bytes each, count `+0x38`): "all ours" while each passes 0x7250F0 (stops at
    ///    the first that does not; civilians: `+0x64` bits 13-15 = our index + 1, 0x5DDC60).
    /// 3. Importance 4: with a judge (`+0x30`) and no Bribe (36) below this node: his price (vt `+0x64`) under the
    ///    allowance: allowance - price, a Bribe child of the judge; else, when the case's `+1` >= 2, a Gain Money
    ///    child of the price (kept: `+0x44` = 1). Importance 3 / 4: a kill order (26) on the DA (`+0x34`) when his
    ///    `+0x70` > 192. Importance 2-4: with a DA, unless all jurors are ours and his hostility <= 100, and no Bribe
    ///    below: the **judge's** price (GA11) under the allowance: Bribe the DA, else a Gain Money child unless one
    ///    is below. Importance 1-4: the jurors: the highest hostility of those "ours"; above 0 the juror after the
    ///    last one (**GA9**; fixed: the most hostile) is bribed (order 17, priced by vt `+0x64`, when under the
    ///    allowance), else by temper: Gain Money + intimidate (19), intimidate, or a kill order (26). Other
    ///    importances: 1.
    fn a_case(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8 {
        let k = u32::from_le_bytes(node.data[4..8].try_into().unwrap()) as usize;
        let g = self.gi as u8;
        let cases = crate::court_week::court_cases(self.w);
        let open = cases.get(k).is_some_and(|c| c.0.state != 3);
        if !open || crate::court_week::case_verdict(self.w, k) != 2 {
            node.expanded = true;
            if let Some(e) = self.w.game.chunk16.get_mut(k) {
                e.b8 = 0;
            }
            node.data[4..8].copy_from_slice(&0u32.to_le_bytes());
            return 2;
        }
        let weeks = cases[k].0.weeks;
        let Some(ev) = crate::court_week::case_event(self.w, k) else { return 1 };
        let link = |w: &World, f: &str| w.obj(ev).link(f).and_then(|r| r.obj()).filter(|&o| !w.is_removed(o));
        let judge = link(self.w, "+0x30");
        let da = link(self.w, "+0x34");
        let jurors = crate::court_week::linked(self.w, ev, "+0x3C");
        // 0x7250F0 (by the type byte `+0x0A`): an Actor (type 0x0F, a business owner of the jury pool, game list
        // `+0x27C`) is "ours" by `+0x24` bits 24-26 = our index + 1 (0x5A47E0, saved bit byte 6; set when our lawyer
        // bribes the DA, 0x5A4870); any other type by the civilian's `+0x64` bits 13-15 (0x5DDC60)
        let ours = |w: &World, j: ObjId| match &w.obj(j).data {
            ObjData::Actor(a) => a.bits_24.0.get(6) == Some(&(g + 1)),
            d => d.civilian().is_some_and(|c| c.bits_64[6] == g + 1),
        };
        let hostility =
            |w: &World, j: ObjId| w.obj(j).data.actor().map_or(0, |a| crate::trial::hostility(&a.hostility.bytes(), g));
        let all_ours = jurors.iter().all(|&j| ours(self.w, j));
        let imp = i32::from_le_bytes(node.data[..4].try_into().unwrap());
        if !(1..=4).contains(&imp) {
            return 1;
        }
        let price_of = |w: &World, p: ObjId| crate::tick::lawyer_orders::bribe_price(w, p, g);
        let gain_money = |price: i32| move |n: &mut GoalNode| n.data[..4].copy_from_slice(&price.to_le_bytes());
        if imp == 4 {
            if let Some(j) = judge.filter(|_| !subtree_has(node, 36)) {
                let price = price_of(self.w, j);
                let allowance = crate::week::gang_data(self.w, self.gi).allowance as i32;
                if price < allowance {
                    crate::week::gang_data_mut(self.w, self.gi).allowance = (allowance - price) as _;
                    make_child(tree, node, 36, &move |n: &mut GoalNode| n.data[..4].copy_from_slice(&j.0.to_le_bytes()), self);
                } else if weeks >= 2 && make_child(tree, node, 1, &gain_money(price), self) == 1 {
                    node.expanded = true;
                }
            }
        }
        if imp >= 3 {
            if let Some(d) = da.filter(|&d| matches!(&self.w.obj(d).data, ObjData::T16(t) if t.f_70 > 0xC0)) {
                let pos = self.w.obj(d).data.entity().map_or(crate::path::NONE, |e| Pos {
                    x: e.pos.x,
                    y: e.pos.y,
                    sx: e.pos.f_4 as i8,
                    sy: e.pos.f_5 as i8,
                });
                self.kill_order(node, Some(crate::gang_ai_handlers3::KillOrder { target: d.0, pos, men: None }));
            }
        }
        if imp >= 2 {
            if let Some(d) = da.filter(|&d| (!all_ours || hostility(self.w, d) > 100) && !subtree_has(node, 36)) {
                // GA11: the original asks the judge for the price; the correction asks the DA instead.
                let Some(payer) = ga11_price_person(judge, d, self.fixes.ga11) else { return 1 };
                let price = price_of(self.w, payer);
                let allowance = crate::week::gang_data(self.w, self.gi).allowance as i32;
                if price < allowance {
                    crate::week::gang_data_mut(self.w, self.gi).allowance = (allowance - price) as _;
                    make_child(tree, node, 36, &move |n: &mut GoalNode| n.data[..4].copy_from_slice(&d.0.to_le_bytes()), self);
                } else if !subtree_has(node, 1) {
                    make_child(tree, node, 1, &gain_money(price), self);
                }
            }
        }
        // 0x4B280D: the jurors: the highest hostility among those passing 0x7250F0 (strict `>`, from 0)
        let target = ga9_juror(&jurors, |j| ours(self.w, j), |j| hostility(self.w, j));
        if target.is_none() {
            return 1;
        }
        // GA9: the index kept is the jury count (`[EBP-0x1C]` = count, 0x4B2835), so the juror used is
        // `jurors[count]`: the slot after the last one. The array is `new[] 12 x 8` (0x723C40, 100 bytes with the
        // count): with a full jury of 12 (every court case: an event goes to court only with 12 jurors) the read is
        // past the block, with fewer it is an empty (null) slot. The emulated original (zeroed memory there) calls
        // vt +0x64 of a null person and stops (run 43 J, `acase` cases with `:-`); the real game reads heap memory.
        // Nothing to reproduce: without the fix the port makes nothing. The real game reads the 112-byte block's
        // never-written slack (BUGS.md GA9: a stale dword or 0 = crash), not reproducible (run 49 c3: decided).
        // Fix: the first valid juror with the highest hostility (what the loop meant to keep).
        let Some(j) = target.filter(|_| self.fixes.ga9) else {
            crate::draw_probe::note(|| "path GA9 a_case: juror after the last one".into());
            return 1;
        };
        let jpos = self.w.obj(j).data.entity().map_or(crate::path::NONE, |e| Pos { x: e.pos.x, y: e.pos.y, sx: e.pos.f_4 as i8, sy: e.pos.f_5 as i8 });
        let price = price_of(self.w, j);
        let allowance = crate::week::gang_data(self.w, self.gi).allowance as i32;
        if price < allowance {
            // 0x4B28AB: bribe order (17): `+0x20` = the juror, `+0x18` his position, `+0x24` = the price
            crate::week::gang_data_mut(self.w, self.gi).allowance = (allowance - price) as _;
            let k = self.new_order(node, 0x11);
            self.orders[k].pos = jpos;
            self.h3.targets.push((k, j.0));
            self.h3.money.push((k, price));
            return 1;
        }
        // 0x4B2B06: by temper `+0x4BA`: 0 a Gain Money child of the price (unless one is below; `+0x44` untouched),
        // then as 1: an intimidate order (19) on the juror (`+0x20` only, no position); 2 a kill order (26) with
        // his position; other: nothing
        let temper = crate::week::gang_data(self.w, self.gi).personality[6];
        match temper {
            0 | 1 => {
                if temper == 0 && !subtree_has(node, 1) {
                    make_child(tree, node, 1, &gain_money(price), self);
                }
                // `+0x20` only: no place, no area. The arming's risk (`Order_risk` 0x567660, kind 19) takes the
                // block of the target's tile when the plan has a target (`+0x1C`), so the juror's block counts
                // (run 43 J case ac_w252_ji0: 58 draws; run 44 J: the original never writes the area).
                let k = self.new_order(node, 0x13);
                self.h3.targets.push((k, j.0));
            }
            2 => {
                let k = self.new_order(node, crate::gang_ai_handlers3::KILL);
                self.orders[k].pos = jpos;
                self.h3.targets.push((k, j.0));
            }
            _ => {}
        }
        1
    }

    /// 0x73C020 uses the chosen gang's territory (+0x54C), not our intel.
    /// A valid target with an empty grid still completes the goal.
    fn take_over_protection(&mut self, node: &GoalNode) -> u8 {
        let me = crate::week::gang_data(self.w, self.gi);
        let present = [true; crate::gang_slots::MAX_GANGS];
        let Some(target) = crate::gang_ai_goals::take_over_target(
            self.gi, &me.stance.bytes(), &crate::week::gang_hostility(me), &present[..self.w.gangs.len()],
        ) else { return 0 };
        let mut tiles = self.w.rule_size().tile_grid();
        crate::plans::gscale(&mut tiles, crate::week::territory_grid(crate::week::gang_data(self.w, target)));
        let kind = crate::gang_ai_extort::EXTORT;
        let orders = crate::gang_ai_handlers7::block_orders_world(self.w, self.gi, kind, tiles);
        self.push_block_orders(orders, |area| AiOrder {
            node: node.id as i32, kind, men: 1, bonus: node.priority,
            pos: crate::path::NONE, area: Some(area), serial: [0; 2],
        });
        2
    }

    /// `GangPlan_new_order` 0x6751F0: a new order of `kind` for `node`, manpower from `crime.txt`, appended to the
    /// planning list.
    pub(crate) fn new_order(&mut self, node: &GoalNode, kind: u8) -> usize {
        let men = self.w.tables.crimes.get(usize::from(kind)).map_or(0, |c| c.manpower as u8);
        self.push_order(AiOrder { node: node.id as i32, kind, men, bonus: node.priority, pos: crate::path::NONE, area: None, serial: [0; 2] })
    }

    /// `GangPlan_new_order` 0x6751F0 made `o` (one order serial for `+0x08` / `+0x0A`); appended to the planning list.
    pub fn push_order(&mut self, mut o: AiOrder) -> usize {
        let s = crate::gang_ai_recruit::take_serial(self.w);
        o.serial = [s, s];
        // 0x6751F0 appends the serial to the making node's list +0x20 (the innermost running node of that id)
        if let Some(r) = self.running.iter_mut().rev().find(|r| r.0 as i32 == o.node) {
            r.1.push(s);
        }
        self.orders.push(o);
        self.orders.len() - 1
    }

    /// An order of `GangPlan_block_orders` 0x6753B0 / `GangPlan_patrol_orders` 0x675A30: [`Self::push_order`], then
    /// `+0x0A` = the next serial.
    pub fn push_block_order(&mut self, o: AiOrder) -> usize {
        let k = self.push_order(o);
        self.orders[k].serial[1] = crate::gang_ai_recruit::take_serial(self.w);
        k
    }

    /// The orders of one `GangPlan_block_orders` 0x6753B0 call (`crate::gang_ai_handlers7::block_orders_world`: the
    /// areas kept and the serials of a deleted empty order, taken after theirs), each made by `make`.
    pub fn push_block_orders(&mut self, (areas, tail): (Vec<formats::save::objects::BitGrid>, i16), mut make: impl FnMut(formats::save::objects::BitGrid) -> AiOrder) {
        for a in areas {
            self.push_block_order(make(a));
        }
        record_empty_block_order_serial(&mut self.running, self.w.order_serial, tail);
        crate::gang_ai_recruit::take_serials(self.w, tail);
    }

    /// The street spot next to a building: `Pos_street_spot` 0x607530 with the gang byte `+0xF8`
    /// ([`crate::gang_ai_recruit::street_spot`]; as `Building_street_door` 0x6071E0 except for the gang-owned
    /// inner-ring search on a block centre; run 49 c4).
    fn street_spot(&mut self, p: &mut Pos) -> bool {
        let map = self.w.place_map_shared();
        let links = crate::world::fast_hash::link_map(&self.w.tile_links);
        let mut rng = self.w.rng;
        let r = crate::gang_ai_recruit::street_spot(self.w, &links, &map, &mut rng, p, self.gi);
        self.w.rng = rng;
        r
    }

    fn tile_byte_3c(&self, x: i16, y: i16) -> u8 {
        let map = self.w.place_map_shared();
        map.tile(i32::from(x), i32::from(y)).map_or(0, |t| t.b3c)
    }

    /// Extort 0x695790 (`crate::gang_ai_extort`): block orders 18 (manpower 1) over the tiles found; done (2), or 0
    /// when no tile was found.
    fn extort(&mut self, node: &mut GoalNode) -> u8 {
        let n = crate::gang_ai_extort::extort_node(self.w, self.gi, &mut self.planned_55c);
        if n.tiles.count == 0 {
            return 0;
        }
        for a in n.areas {
            let k = self.new_order(node, crate::gang_ai_extort::EXTORT);
            self.orders[k].serial[1] = crate::gang_ai_recruit::take_serial(self.w);
            self.orders[k].men = 1;
            self.orders[k].area = Some(a);
        }
        record_empty_block_order_serial(&mut self.running, self.w.order_serial, n.tail);
        crate::gang_ai_recruit::take_serials(self.w, n.tail);
        node.expanded = true;
        2
    }

    /// Consolidate Territory 0x4B0C40 (re-run every turn). `Tile_gang_bits` 0x528FB0 reads (ECX) the HQ tile
    /// (`Map_tile_at(+0x2D0, +0x2D2)` kept in EDI, 0x4B0CD4..0x4B0D63) for the guard count and the business list's
    /// tile pointer for both business orders (0x4B0FF5 / 0x4B106B, the same stack slot): as ported (run 49 c3,
    /// disassembly; GA10 kept). Both `Pos_street_spot` calls push the gang's `+0xF8` (the second, 0x4B1035,
    /// `byte [ESI]` with ESI = `[EBP+0x10] + 0xF8` from 0x4B0FCD; run 49 a6, disassembly), so `self.gi` for both.
    fn consolidate(&mut self, node: &mut GoalNode) -> u8 {
        node.expanded = false;
        node.rerun = true;
        let gi = self.gi as u8;
        let g = crate::week::gang_data(self.w, self.gi);
        let hq = Pos { x: g.pos_2d0.x, y: g.pos_2d0.y, sx: g.pos_2d0.f_4 as i8, sy: g.pos_2d0.f_5 as i8 };
        node.priority = -2;
        let mut p = hq;
        if self.street_spot(&mut p) {
            let m = crate::gang_ai_goals::tile_gang_bits_at(self.w, i32::from(hq.x), i32::from(hq.y), self.tile_byte_3c(hq.x, hq.y), gi, self.fixes.ga10);
            let k = self.new_order(node, 0);
            self.orders[k].pos = p;
            self.orders[k].men = m.wrapping_add(1);
            let bits = crate::gang_ai_goals::tile_gang_bits_at(self.w, i32::from(hq.x), i32::from(hq.y), self.tile_byte_3c(hq.x, hq.y), gi, self.fixes.ga10);
            if bits != 0xFD {
                let mut i = 0;
                loop {
                    i += 1;
                    let k = self.new_order(node, 1);
                    self.orders[k].pos = hq;
                    self.orders[k].men = 4;
                    if i >= i32::from(bits) + 3 {
                        break;
                    }
                }
            }
        }
        let k = self.new_order(node, 14);
        // run 82 f: the rule size (40 × 32 unless a Fan large city)
        let rule = self.w.rule_size();
        let mut grid = rule.block_grid();
        let (bx, by) = (i32::from(hq.x) / 5, i32::from(hq.y) / 5);
        if rule.contains_block(bx, by) {
            let b = rule.block_index(bx, by) as usize;
            grid.data[b >> 3] |= 0x80 >> (b & 7);
        }
        self.orders[k].area = Some(grid);
        self.orders[k].men = 2;
        node.priority = 0;
        // the legal businesses +0x1DC, re-sorted by profit group (random pivot when there are two or more)
        let mut tiles = crate::gang_ai_turn::legal_business_tiles(self.w, self.gi);
        if tiles.len() >= 2 {
            let groups: Vec<u8> = tiles.iter().map(|&(x, y)| business_group(self.w, x, y)).collect();
            let mut idx: Vec<usize> = (0..tiles.len()).collect();
            // comparator 0x6917D0(pivot, node): node of a higher profit group first
            let cmp = |a: usize, b: usize| i32::from(groups[b]) - i32::from(groups[a]);
            list_sort_4ba140(&mut idx, &mut self.w.rng, &cmp);
            // the sort relinks the gang's list `+0x1DC` itself: the next run (Consolidate is re-run every turn and
            // may run twice in one tree walk) and everything else that walks the list see the sorted order (run 35
            // L4, emulator fuzz case sadp2_g2_s6_2: the second run's pivot)
            let l = &mut self.w.gangs[self.gi].tiles.tiles_1dc;
            if l.len() == idx.len() {
                *l = idx.iter().map(|&i| l[i]).collect();
            }
            tiles = idx.into_iter().map(|i| tiles[i]).collect();
        }
        for (x, y) in tiles {
            let k = self.new_order(node, 1);
            // the order's place is the tile's own bytes +4 / +5 (0x4B0C40 reads them off the list's tile pointer;
            // the list entry names the tile, crate::tile_controller::list_pos); differs only after GX5
            let (px, py) = crate::gang_ai_recruit::saved_tile(self.w, i32::from(x), i32::from(y))
                .map_or((x, y), |t| ((t.base.b_4 as i16), (t.base.b_5 as i16)));
            let pos = Pos { x: px, y: py, sx: crate::path::NONE.sx, sy: crate::path::NONE.sy };
            self.orders[k].pos = pos;
            let m = crate::gang_ai_goals::tile_gang_bits_at(self.w, i32::from(x), i32::from(y), self.tile_byte_3c(x, y), gi, self.fixes.ga10);
            self.orders[k].men = m.wrapping_add(1);
            let mut p = pos;
            if self.street_spot(&mut p) {
                let k = self.new_order(node, 0);
                self.orders[k].pos = p;
                self.orders[k].men = m.wrapping_add(1);
            }
        }
        1
    }
}

/// The gang's legal businesses (`+0x1DC`, tiles of kind 3 / 9) in list order, as saved.
pub fn legal_business_tiles(w: &World, gi: usize) -> Vec<(i16, i16)> {
    w.gangs[gi].tiles.tiles_1dc.iter().map(|t| ((t[0] as i16), (t[1] as i16))).collect()
}

/// The `crime`/economics profit group of the legal business at a tile (record `(game +0x9E0)[+0x44]` `+0x34`).
fn business_group(w: &World, x: i16, y: i16) -> u8 {
    let c = &w.game.city;
    let bw = c.blocks_w as i32;
    let (x, y) = (i32::from(x), i32::from(y));
    let Some(b) = c.blocks.get(((y / 5) * bw + x / 5) as usize) else { return 0 };
    let Some(t) = b.tiles.get(((y % 5) * 5 + x % 5) as usize) else { return 0 };
    let ty = match &t.body {
        formats::save::city::TileBody::Kind3 { k3, .. } | formats::save::city::TileBody::Kind9 { k3, .. } => k3.b_44,
        _ => return 0,
    };
    w.game.economy.businesses.get(usize::from(ty)).map_or(0, |r| r.profit_group)
}

/// The list quicksort of Consolidate Territory (inline first level, then 0x4BA140 on each side): pivot
/// `rand() % n` (not taken out), every node compared with it and prepended to "greater" (cmp > 0), "equal" or
/// "less"; each side with two or more nodes sorted recursively by 0x4BA140 (`List_sort_rec`: its decompilation is the one of 0x4A3BF0
/// line for line, run 48 C); result greater + equal + less.
pub fn list_sort_4ba140(list: &mut Vec<usize>, rng: &mut crate::rng::GameRng, cmp: &dyn Fn(usize, usize) -> i32) {
    let n = list.len();
    if n < 2 {
        return;
    }
    let pivot = list[(rng.next() % n as i32) as usize];
    let (mut g, mut e, mut l) = (Vec::new(), Vec::new(), Vec::new());
    for &x in list.iter() {
        let c = cmp(pivot, x);
        if c < 0 {
            l.insert(0, x);
        } else if c > 0 {
            g.insert(0, x);
        } else {
            e.insert(0, x);
        }
    }
    if g.len() > 1 {
        sort_sub(&mut g, rng, cmp);
    }
    if l.len() > 1 {
        sort_sub(&mut l, rng, cmp);
    }
    list.clear();
    list.extend(g);
    list.extend(e);
    list.extend(l);
}

fn sort_sub(list: &mut Vec<usize>, rng: &mut crate::rng::GameRng, cmp: &dyn Fn(usize, usize) -> i32) {
    let n = list.len();
    let pivot = list.remove((rng.next() % n as i32) as usize);
    let (mut g, mut e, mut l) = (Vec::new(), Vec::new(), Vec::new());
    for &x in list.iter() {
        let c = cmp(pivot, x);
        if c < 0 {
            l.insert(0, x);
        } else if c > 0 {
            g.insert(0, x);
        } else {
            e.insert(0, x);
        }
    }
    if g.len() < l.len() {
        g.insert(0, pivot);
    } else {
        l.insert(0, pivot);
    }
    if g.len() > 1 {
        sort_sub(&mut g, rng, cmp);
    }
    if l.len() > 1 {
        sort_sub(&mut l, rng, cmp);
    }
    list.clear();
    list.extend(g);
    list.extend(e);
    list.extend(l);
}

// ---------------------------------------------------------------------------------------------------------------
// Gang_ai_plan 0x6D4690 after the tree: jobs, men, orders given to the job lieutenants

/// What [`ai_plan`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiPlan {
    pub tree: TreeTurn,
    /// Jobs made from the orders.
    pub jobs: usize,
    /// Job lieutenants made (`+0xFC`).
    pub lieutenants: usize,
    /// Hoods given to the squads.
    pub squad_men: usize,
    /// Orders the lieutenants kept / refused.
    pub given: usize,
    pub refused: usize,
    /// Some job was short of men (−1 / −2).
    pub short_of_men: bool,
    /// Area orders checked again after the area shrink 0x492E80.
    pub shrink_retries: usize,
    /// Score entries armed by `Gang_ai_arm` 0x6DBFE0 (`crate::gang_ai_arm`).
    pub armed: usize,
    /// "More men": recruit orders made by the Recruit node (`crate::gang_ai_recruit`) and kept by lieutenants.
    pub recruit_orders: usize,
    pub recruit_given: usize,
    /// Steps not reproduced.
    pub not_done: Vec<&'static str>,
}

/// `Order_end_pos` 0x5674D0 of a goal-tree order (its place, area; no target is set by the ported handlers).
fn ai_order_end_pos(o: &AiOrder, map: &crate::map::Map, rng: &mut crate::rng::GameRng) -> Pos {
    let mut p = crate::plans::Plan::new(o.kind, o.pos);
    p.men = o.men;
    if let Some(a) = &o.area {
        p.area = a.clone();
    }
    crate::plans::end_pos(&p, map, rng)
}

/// Notes ([`crate::draw_probe::note`]) of an order list as the emulator's "J" probe prints it (EmuMarker.java
/// `jobOrders`): "J n=<count> seed=<seed>", one "jo" line per order.
fn note_orders(w: &World, orders: &[AiOrder], list: &[usize]) {
    if !crate::draw_probe::notes_on() {
        return;
    }
    crate::draw_probe::note(|| format!("J n={} seed={:x}", list.len(), w.rng.seed));
    for (k, &i) in list.iter().enumerate() {
        let o = &orders[i];
        crate::draw_probe::note(|| {
            let mut s = format!(
                "jo {k} node={} t={:x} m={} pos={},{},{},{} bonus={} area=",
                o.node, o.kind, o.men, o.pos.x, o.pos.y, o.pos.sx as u8, o.pos.sy as u8, o.bonus
            );
            match &o.area {
                Some(a) => {
                    let mut cnt = 0;
                    let mut cells = String::new();
                    for b in 0..(a.data.len() * 8) {
                        if a.w > 0 && a.data[b >> 3] & (0x80 >> (b & 7)) != 0 {
                            if cnt < 12 {
                                cells += &format!("{},{};", b as u32 % a.w, b as u32 / a.w);
                            }
                            cnt += 1;
                        }
                    }
                    s += &format!("{}x{}:{cnt}:{cells}", a.w, a.h);
                }
                None => s += "0x0",
            }
            s
        });
    }
}

static FIX_GA26: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// GA26 (docs/BUGS.md): Attack IBusiness / LBusiness explore orders get a grid of the map's block height instead of
/// the original's width × width (process flag, off = the original; set at start-up like GX4 / GX5).
pub fn set_fix_ga26(on: bool) {
    FIX_GA26.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn fix_ga26() -> bool {
    FIX_GA26.load(std::sync::atomic::Ordering::Relaxed)
}

/// A job's orders sorted by `JobOrders_sort` 0x6E78A0 (comparator 0x6DA270: AI priority, then distance of the end
/// position from the gang's HQ position `+0x2D0`; random pivots, and the end-position search may draw too).
fn sorted_job_orders(w: &mut World, gi: usize, orders: &[AiOrder], list: &[usize], prio: &[u8]) -> Vec<usize> {
    use crate::gang_ai_plan::{job_order_cmp, rand_sort_rng};
    let g = crate::week::gang_data(w, gi);
    let hq = Pos { x: g.pos_2d0.x, y: g.pos_2d0.y, sx: g.pos_2d0.f_4 as i8, sy: g.pos_2d0.f_5 as i8 };
    let map = w.place_map_shared();
    let pr = |i: usize| prio.get(usize::from(orders[i].kind)).copied().unwrap_or(0);
    let mut out = list.to_vec();
    rand_sort_rng(&mut out, &mut w.rng, &mut |rng, a, b| {
        job_order_cmp(pr(a), pr(b), &mut || {
            let da = crate::plans::distance(hq, ai_order_end_pos(&orders[a], &map, rng));
            let db = crate::plans::distance(hq, ai_order_end_pos(&orders[b], &map, rng));
            (da, db)
        })
    });
    out
}

/// Step 6 of `Gang_ai_plan` 0x6D4690 ("more men"): a Recruit node (type 0x1E, 0x674590) is expanded
/// (`gang_ai_recruit::recruit_node`), its orders sorted by 0x6E78A0 (comparator 0x4079DC → 0x6DA250 → `JobOrder_cmp`
/// 0x6DA270, the one of [`sorted_job_orders`]; run 48 C), cut to [`crate::gang_ai::recruit_orders_kept`] from the end, and each lieutenant of
/// `+0x11C` in turn is offered every order left (0x48F860 + 0x4917D0, no shrink retry); an accepted order leaves
/// the list, a refused one is taken back (0x48FAE0).
/// The node's ctor `GangTreeNode_ctor` 0x674590(0x1E, gang, tree `+0x344`, 0) sets the tree's presence byte
/// `+0x350 + 0x1E` and type count `+0x394 + 4 × 0x1E` and takes the tree's id counter `+0x34C` as its id (type 30
/// does not raise it; the orders' `+4`); its dtor 0x674840 at the end of the step lowers the count again and clears
/// the presence byte (GA14: only when no Recruit node is left), run 34 J (emulator: the orders' node id).
/// The node's `+0x40` is 0: the ctor 0x674590 writes `param_1[0x10] = 0` for every type (decompile, run 49 c).
fn recruit_more(w: &mut World, gi: usize, opp: Opponents, prio: &[u8], next_order_id: &mut i16, out: &mut AiPlan, ga14: bool) {
    const NODE: usize = 0x1E;
    let node_id = {
        let g = crate::week::gang_data_mut(w, gi);
        g.tree.f_350[NODE] = 1;
        let c = i32::from_le_bytes(g.f_394[4 * NODE..4 * NODE + 4].try_into().unwrap()).wrapping_add(1);
        g.f_394[4 * NODE..4 * NODE + 4].copy_from_slice(&c.to_le_bytes());
        g.tree.f_34c as i32
    };
    // the node takes its serials from the global (the budget head, each block order's pair, a deleted order's two)
    w.order_serial = *next_order_id;
    let node = crate::gang_ai_recruit::recruit_node(w, gi);
    out.recruit_orders = node.areas.len();
    let orders: Vec<AiOrder> = node
        .areas
        .into_iter()
        .map(|a| {
            let s = crate::gang_ai_recruit::take_serial(w);
            let s2 = crate::gang_ai_recruit::take_serial(w);
            AiOrder { node: node_id, kind: crate::gang_ai_recruit::RECRUIT, men: 1, bonus: 0, pos: crate::path::NONE, area: Some(a), serial: [s, s2] }
        })
        .collect();
    crate::gang_ai_recruit::take_serials(w, node.tail);
    *next_order_id = w.order_serial;
    let idx: Vec<usize> = (0..orders.len()).collect();
    note_orders(w, &orders, &idx);
    let mut list = sorted_job_orders(w, gi, &orders, &idx, prio);
    let keep = crate::gang_ai::recruit_orders_kept(list.len() as i32, opp).max(0) as usize;
    list.truncate(keep);
    let g = w.gangs[gi].boss;
    let lts: Vec<ObjId> = w.obj(g).child_list("t1f_b").to_vec();
    for lt in lts {
        let mut k = 0;
        while k < list.len() {
            let o = &orders[list[k]];
            let mut card = crate::plans::world::OrderCard::new(o.kind);
            card.pos = o.pos;
            card.area = o.area.clone();
            card.men = o.men;
            card.serials = Some(o.serial);
            crate::draw_probe::mark_obj(0x48F860, w, lt);
            let (_, id, _) = crate::plans::world::add_plan(w, lt, &card, next_order_id);
            crate::draw_probe::mark_obj(0x4917D0, w, lt);
            if crate::plans::world::check_lieutenant(w, g, lt, next_order_id).is_ok() {
                list.remove(k);
                out.recruit_given += 1;
            } else {
                crate::plans::world::remove_plan(w, lt, id);
                k += 1;
            }
        }
    }
    // the node's dtor 0x674840
    let g = crate::week::gang_data_mut(w, gi);
    let c = i32::from_le_bytes(g.f_394[4 * NODE..4 * NODE + 4].try_into().unwrap()).wrapping_sub(1);
    g.f_394[4 * NODE..4 * NODE + 4].copy_from_slice(&c.to_le_bytes());
    if !ga14 || c <= 0 {
        g.tree.f_350[NODE] = 0;
    }
}

/// `Gang_ai_plan` 0x6D4690 for gang `gi`: `GangTree_turn` ([`tree_turn`]), `+0x58C` = 0, the jobs
/// (`gang_ai_plan::group_jobs`, sorted 0x6E9D80), their manpower 0x6D5BA0, the men (`gang_ai_plan::allocate_men`:
/// job lieutenants are new 0x1F objects appended to `+0xFC`, their squads `+0x1A0`), then each job's orders given
/// to its lieutenant (`plans::world::add_plan` 0x48F860 + `check_lieutenant` 0x4917D0; a refused order is taken back
/// 0x48FAE0: −6 (bombs) counts a bomb into the lieutenant's `+0x198` and `+0x340 += 5` at the end, −1 / −2 mark the
/// gang short of men, −3 / −2 with fewer than 4 vehicles make the gang want a car (`+0x58C`), any other failure sets
/// bit `type` of `+0x828`); every job lieutenant then sets off at once (`Lieutenant_start_week` 0x48FF60,
/// `order_run::start_week_with`, also one left without orders), and one whose start returns 0 is sacked
/// (`Gang_remove_member` 0x6D87A0). After the "more men" step every lieutenant of `+0x11C` is started the same way, then
/// the arming (run 34 C: emulator, save B: the AI plans are week copies when `Gang_ai_turn` returns; seeds equal
/// through the first job's start, tests/run34_week2.rs).
///
/// Each job's orders are first sorted by 0x6E78A0 ([`sorted_job_orders`]).
/// Area orders failing with −1 / −2 are retried once after the area shrink 0x492E80 (GO3, [`AiPlanFixes`]).
/// Then the arming `Gang_ai_arm` 0x6DBFE0 ([`crate::gang_ai_arm::gang_ai_arm`]).
/// When a job was short of men, the Recruit node for more men ([`recruit_more`]).
/// A −3 / −2 failure of a lieutenant with fewer than 4 cars moves the gang's first car to him and retries the
/// order (0x4A2700 / 0x42C4B0 / 0x6E7730 / 0x4B9D60, read from the disassembly, not run in the emulator).
pub fn ai_plan(w: &mut World, gi: usize) -> AiPlan {
    ai_plan_with(w, gi, AiPlanFixes::default())
}

/// Options to fix original bugs in [`ai_plan`] (all off = the original).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AiPlanFixes {
    /// GO3: the area-shrink retry shrinks the lieutenant's plan instead of the job's order head.
    pub go3: bool,
    /// GA15: arming hands the weapons out from the highest score down (`gang_ai_arm::ArmFixes`).
    pub ga15: bool,
    /// GA2: the job builder uses the guards' hiring skill mask (`gang_ai::job_manpower_with`).
    pub ga2: bool,
    /// GA3: Make Them Weak skips the own gang (`gang_ai::make_them_weak_targets_with`).
    pub ga3: bool,
    /// GA4: Attack Business / Protection strategies (`gang_ai_goals::attack_strategies`).
    pub ga4: bool,
    /// GA5: Rob Business pick count (`gang_ai_goals::rob_business_picks`).
    pub ga5: bool,
    /// GA6: weapon purchase bookkeeping (`gang_ai_goals::buy_weapons`).
    pub ga6: bool,
    /// GA7: Assets "wants money" test (`gang_ai_goals::assets_wants_money`).
    pub ga7: bool,
    /// GA10: `Tile_gang_bits` shift (`gang_ai_goals::tile_gang_bits`).
    pub ga10: bool,
    /// GA12: job grouping bonus / points (`gang_ai_plan::group_jobs_with`).
    pub ga12: bool,
    /// GA16: Rob Business candidates compare with the tile's own coordinates (`gang_ai_handlers7::rob_candidates`).
    pub ga16: bool,
    /// GA17: free-legal / places scans start at column 0 (`gang_ai_handlers6`).
    pub ga17: bool,
    /// GA22: Obtain Info position (`gang_ai_handlers7::InfoInput::fix_ga22`).
    pub ga22: bool,
    /// GA23: patrol fill accepts column 0 (`gang_ai_patrol::patrol_orders_opt`).
    pub ga23: bool,
    /// GA14: deleting a goal node keeps the presence byte while another node of the type remains
    /// (`gang_ai_tree::GoalTree::delete_opt`).
    pub ga14: bool,
    /// GA19: HQ safety tests each candidate's own visibility (`gang_ai_handlers9::hq_safety_opt`).
    pub ga19: bool,
    /// GA21: Assets makes no new Protection child while the tree has one (`gang_ai_handlers9::assets_opt`).
    pub ga21: bool,
    /// GA9: A Case bribes / intimidates / kills the most hostile "ours" juror instead of the slot after the last
    /// juror (`WorldHandlers::a_case`).
    pub ga9: bool,
    /// GA11: price a Bribe DA order using the DA's price rather than the judge's.
    pub ga11: bool,
    /// GA13: expand the next child after deleting a finished goal-tree child.
    pub ga13: bool,
}

fn ga11_price_person(judge: Option<ObjId>, da: ObjId, fix_ga11: bool) -> Option<ObjId> {
    if fix_ga11 { Some(da) } else { judge }
}

#[cfg(test)]
mod ga11_tests {
    use super::*;

    #[test]
    fn da_bribe_price_uses_the_original_judge_or_fixed_da() {
        let judge = Some(ObjId(3));
        let da = ObjId(7);
        assert_eq!(ga11_price_person(judge, da, false), judge);
        assert_eq!(ga11_price_person(judge, da, true), Some(da));
        assert_eq!(ga11_price_person(None, da, false), None);
        assert_eq!(ga11_price_person(None, da, true), Some(da));
    }
}

/// [`ai_plan`] with bug-fix options.
pub fn ai_plan_with(w: &mut World, gi: usize, fixes: AiPlanFixes) -> AiPlan {
    use crate::gang_ai_plan::{allocate_men, group_jobs_with, job_min_men, sort_jobs, JobNeed, PlanOrder};
    crate::draw_probe::mark(0x677DE0, gi as u32, w.rng.seed);
    // `GX_TIMING=1`: the phases of the AI turn (docs/status/perf.md)
    let tree = crate::timing::phase("ai: goal tree + handlers (0x677DE0)", || tree_turn_with(w, gi, fixes));
    let mut out = AiPlan { tree, ..AiPlan::default() };
    crate::week::gang_data_mut(w, gi).ai_wants_car = 0;
    let mut orders = std::mem::take(&mut out.tree.orders);
    let plan_orders: Vec<PlanOrder> = orders.iter().map(|o| PlanOrder { node: o.node, kind: o.kind, men: o.men, bonus: o.bonus }).collect();
    let prio: Vec<u8> = w.tables.crimes.iter().map(|c| c.ai_priority).collect();
    let mut jobs = crate::timing::phase("ai: group + sort jobs", || {
        group_jobs_with(&plan_orders, &|t| prio.get(usize::from(t)).copied().unwrap_or(0), fixes.ga12)
    });
    crate::timing::phase("ai: group + sort jobs", || sort_jobs(&mut jobs, &mut w.rng));
    out.jobs = jobs.len();
    let mut needs: Vec<JobNeed> = jobs
        .iter()
        .map(|j| {
            let plans: Vec<(u8, u8)> = j.orders.iter().map(|&i| (orders[i].kind, orders[i].men)).collect();
            let (men, mask) = crate::gang_ai::job_manpower_with(0, &plans, fixes.ga2);
            JobNeed { men: men.min(10), min: job_min_men(&plans), mask }
        })
        .collect();
    let g = w.gangs[gi].boss;
    let pool: Vec<ObjId> = w.obj(g).child_list("hoods_a").to_vec();
    let views: Vec<HoodView> = pool.iter().map(|&h| hood_view(w, h)).collect();
    // the jobs' needs before the sharing, for the notes (run34_week2::print_processing)
    let needs0 = if crate::draw_probe::notes_on() { needs.clone() } else { Vec::new() };
    let men = crate::timing::phase("ai: allocate men", || allocate_men(&mut needs, &views));
    crate::draw_probe::note(|| {
        let mut s = format!("M pool={} busy={}", pool.len(), views.iter().filter(|v| v.busy).count());
        for (j, (m, n)) in men.iter().zip(&needs0).enumerate() {
            let gid = |k: usize| w.obj(pool[k]).data.game_id().unwrap_or(0);
            s += &format!(
                " | j{j} need={}/{} mask={:x} lt={:x} squad={:?}",
                n.men,
                n.min,
                n.mask,
                m.lieutenant.map_or(0, gid),
                m.squad.iter().map(|&k| gid(k)).collect::<Vec<_>>()
            );
        }
        s
    });
    let t_orders = std::time::Instant::now();
    let t_orders = std::time::Instant::now();
    let mut bomb_failure = false;
    // the orders' target objects `+0x20` (kill, bribe: `h3.targets`, `ObjId` indices), copied into the plans' `+0x1C`
    // by Lieutenant_add_plan (run 34 J: emulator save B, the kill plans of 0x1A70 / 0x1415 aim at 0x156D)
    let targets: std::collections::HashMap<usize, ObjId> =
        out.tree.h3.targets.iter().filter(|&&(_, t)| (t as usize) < w.objects.len()).map(|&(k, t)| (k, ObjId(t))).collect();
    // the planning orders' flags `+0x10` (Order_copy in Lieutenant_add_plan takes them into the plan)
    let flags: std::collections::HashMap<usize, u16> = out.tree.h3.order_flags.iter().copied().collect();
    // the planning orders' money `+0x24` (Donate and Assets bribe), the plans' `+0x20`
    let money: std::collections::HashMap<usize, i32> = out.tree.h3.money.iter().copied().collect();
    // the order serial global 0x79D59C (`World::order_serial`; Order_ctor / GangPlan_block_orders take from it)
    let mut next_order_id: i16 = w.order_serial;
    for (j, m) in men.iter().enumerate() {
        // 0x6D4C8x: a job without a lieutenant has its orders deleted and sets the "more men" flag (the same
        // stack slot as the −1 / −2 failures, EBP−0x48 = 1 after the delete loop)
        let Some(k) = m.lieutenant else {
            crate::draw_probe::note(|| format!("path no-lieutenant g{gi} job {j}"));
            out.short_of_men = true;
            continue;
        };
        let Some(lt) = actions::make_lieutenant(w, pool[k]) else { continue };
        actions::attach(w, lt, g, "t1f_a");
        out.lieutenants += 1;
        for &s in &m.squad {
            actions::attach(w, pool[s], lt, "hoods_a");
            out.squad_men += 1;
        }
        note_orders(w, &orders, &jobs[j].orders);
        let job_orders = sorted_job_orders(w, gi, &orders, &jobs[j].orders, &prio);
        // The job's order list is walked with a cursor: a failed order taken back with a car or a bomb failure is
        // removed (0x6E7730) and appended again (0x4B9D60), so it is tried once more after the others. With a single
        // order the removal leaves the cursor null (0x6E7730: cursor = previous node, else the then empty head) and
        // the append does not set it, so the walk ends without the retry.
        let single = job_orders.len() == 1;
        let mut queue: std::collections::VecDeque<usize> = job_orders.into();
        let mut pops = 0;
        while let Some(oi) = queue.pop_front() {
            pops += 1;
            // The original walk always ends (run 49 c3, code-read): a retry is queued only after a bomb failure (-6),
            // which first adds a bomb to the lieutenant's stock `+0x198` (so the check of `bombs_used` passes after
            // at most as many retries as the job has bomb orders), or after a car moved from the gang's list `+0x19C`
            // to his (bounded by the gang's cars and the `+0x22C < 4` test). The cap is a guard only.
            if pops > 1000 {
                out.not_done.push("Gang_ai_plan: order retry loop cut at 1000 (not reachable in the original)");
                break;
            }
            let o = orders[oi].clone();
            let mut card = crate::plans::world::OrderCard::new(o.kind);
            card.pos = o.pos;
            card.area = o.area.clone();
            card.men = o.men;
            card.target = targets.get(&oi).copied();
            card.money = money.get(&oi).copied().unwrap_or(card.money);
            card.flags = flags.get(&oi).copied().unwrap_or(0);
            card.serials = Some(o.serial);
            if let Some((_, business)) = out.tree.h6.iter().find(|(index, _)| *index == oi) {
                set_business_card(&mut card, business);
            }
            crate::draw_probe::mark_obj(0x48F860, w, lt);
            let (_, id, _) = crate::plans::world::add_plan(w, lt, &card, &mut next_order_id);
            crate::draw_probe::mark_obj(0x4917D0, w, lt);
            let (mut checked, at) = crate::plans::world::check_lieutenant_at(w, g, lt, &mut next_order_id);
            crate::draw_probe::note(|| {
                format!(
                    "C {:x} {:?} t={:x} at={},{} squad={} cars={} plans={} seed={:x}",
                    w.obj(lt).data.game_id().unwrap_or(0),
                    checked,
                    o.kind,
                    at.x,
                    at.y,
                    w.obj(lt).child_list("hoods_a").len(),
                    w.obj(lt).child_list("vehicles").len(),
                    matches!(&w.obj(lt).data, ObjData::T1F(p) if !p.plans_a.is_empty()) as u8,
                    w.rng.seed
                )
            });
            // −1 / −2 on explore, extort, collect, intimidate, recruit: one retry after the area shrink 0x492E80
            // (GO3: on the job's order head, so the plan itself is unchanged).
            if matches!(checked, Err(crate::plans::CheckError::Time | crate::plans::CheckError::Men))
                && matches!(o.kind, 0xC | 0x12 | 7 | 0x13 | 0xF)
            {
                out.shrink_retries += 1;
                checked = if fixes.go3 {
                    crate::plans::world::shrink_plan(w, g, lt, id, at, &mut next_order_id);
                    crate::plans::world::check_lieutenant(w, g, lt, &mut next_order_id)
                } else {
                    // run 53 a: the shrink works on the job's order head itself, so a car / bomb retry of this order
                    // later in the walk is offered with the shrunk area (hum2_we9, lieutenant 0x1614: the retried
                    // extort drew 3 like its shrunk area, not 15 like the whole one)
                    let kind = o.kind;
                    let mut head = o.area.clone().unwrap_or(formats::save::objects::BitGrid { w: 0, h: 0, data: vec![].into() });
                    let r = crate::plans::world::ai_shrink_retry(w, g, lt, kind, &mut head, at, &mut next_order_id);
                    if orders[oi].area.is_some() {
                        orders[oi].area = Some(head);
                    }
                    r
                };
            }
            match checked {
                Ok(_) => out.given += 1,
                Err(e) => {
                    out.refused += 1;
                    crate::plans::world::remove_plan(w, lt, id);
                    use crate::plans::CheckError as E;
                    match e {
                        E::Bombs => {
                            crate::draw_probe::note(|| format!("path bombs g{gi} single={single}"));
                            bomb_failure = true;
                            if let ObjData::T1F(p) = &mut w.obj_mut(lt).data {
                                p.f_198 = p.f_198.wrapping_add(1);
                            }
                            if !single {
                                queue.push_back(oi);
                            }
                        }
                        E::Time | E::Men => out.short_of_men = true,
                        _ => {}
                    }
                    let few_cars = w.obj(lt).child_list("vehicles").len() < 4; // +0x22C = count of his car list +0x220 (both copies in 0x6D4690 test `+0x22C < 4`; run 47 V2)
                    if matches!(e, E::Other(-3) | E::Men) && few_cars {
                        if w.obj(g).child_list("vehicles").is_empty() {
                            crate::week::gang_data_mut(w, gi).ai_wants_car = 1;
                        } else {
                            // The gang's first vehicle (list `+0x19C`, 0x4A2700) goes to the lieutenant (`+0x220`,
                            // 0x42C4B0) and the order is tried again.
                            crate::draw_probe::note(|| format!("path car g{gi} single={single}"));
                            let car = w.obj(g).child_list("vehicles")[0];
                            actions::attach(w, car, lt, "vehicles");
                            if !single {
                                queue.push_back(oi);
                            }
                        }
                    } else if !matches!(e, E::Bombs) {
                        let gd = crate::week::gang_data_mut(w, gi);
                        gd.ai_hire_mask |= 1u32 << (o.kind & 0x1F);
                    }
                }
            }
        }
        // 0x6D4FF0..0x6D5050: `Lieutenant_start_week` 0x48FF60 right after the job's orders, also for a lieutenant
        // left without plans (run 34 C: the emulated original's AI lieutenants have their plans in the week copies
        // `+0x258` when Gang_ai_turn returns); when it returns 0 the gang sacks him (`Gang_remove_member` 0x6D87A0)
        crate::draw_probe::mark_obj(0x48FF60, w, lt);
        crate::draw_probe::note(|| format!("QN 48ff60 {:x} {:x}", w.obj(lt).game_id.unwrap_or(0), next_order_id as u16));
        let s = crate::order_run::start_week_with(w, lt, &mut next_order_id);
        if !s.ok {
            crate::draw_probe::note(|| format!("path sack g{gi}"));
            crate::draw_probe::mark_obj(0x6D87A0, w, g); // this = the gang (ECX at the emulator's probe)
            // the sack's hood copy takes order serials (actions::convert_to_hood): on the World's counter
            w.order_serial = next_order_id;
            actions::sack(w, g, lt);
            next_order_id = w.order_serial;
        }
    }
    crate::draw_probe::note(|| format!("QN more {:x}", next_order_id as u16));
    if out.short_of_men {
        // free hoods: the count +0x148 of the pool +0x13C, read into EBP-0x88 at 0x6D4xxx (decompile line after
        // `Gang_ai_job_manpower`, before the job loop over +0x13C), i.e. the pool before the jobs took men (run 49 c)
        let opp = crate::gang_difficulty::opponents(w, gi);
        if crate::gang_ai::may_recruit_more(pool.len() as i32, opp) {
            recruit_more(w, gi, opp, &prio, &mut next_order_id, &mut out, fixes.ga14);
        }
    }
    w.order_serial = next_order_id;
    if bomb_failure {
        let gd = crate::week::gang_data_mut(w, gi);
        gd.stock_explosives = gd.stock_explosives.wrapping_add(5);
    }
    // 0x6D5437..0x6D54CB: `Lieutenant_start_week` for every lieutenant of `+0x11C` (the recruiters, with or without
    // new Recruit orders), then the arming
    if crate::timing::enabled() {
        crate::timing::add("ai: order plans (0x6D4C88..0x6D5437)", t_orders.elapsed());
    }
    crate::timing::phase("ai: lieutenant start week (0x48FF60)", || {
        for lt in w.obj(g).child_list("t1f_b").to_vec() {
            crate::draw_probe::mark_obj(0x48FF60, w, lt);
            crate::draw_probe::note(|| format!("QN 48ff60 {:x} {:x}", w.obj(lt).game_id.unwrap_or(0), w.order_serial as u16));
            crate::order_run::start_week(w, lt);
        }
    });
    crate::draw_probe::mark(0x6DBFE0, gi as u32, w.rng.seed);
    let arm = crate::timing::phase("ai: arm (0x6DBFE0)", || crate::gang_ai_arm::gang_ai_arm(w, gi, crate::gang_ai_arm::ArmFixes { ga15: fixes.ga15 }));
    out.armed = arm.given.len();
    out
}

/// GA9 fix: among the valid jurors, choose the first with the highest positive hostility.
fn ga9_juror(jurors: &[ObjId], mut ours: impl FnMut(ObjId) -> bool, mut hostility: impl FnMut(ObjId) -> u8) -> Option<ObjId> {
    let highest = jurors.iter().copied().filter(|&j| ours(j)).map(&mut hostility).max().unwrap_or(0);
    (highest != 0).then(|| jurors.iter().copied().find(|&j| ours(j) && hostility(j) == highest)).flatten()
}

/// 0x6D4C88 gives the planning head to 0x48F860 with its business group, type and front position intact.
fn set_business_card(card: &mut crate::plans::world::OrderCard, business: &crate::gang_ai_handlers6::BizOrder) {
    card.f_48 = business.mode;
    card.f_49 = business.ty;
    card.pos_4a = business.second.map_or(crate::path::NONE, |(x, y)| Pos { x: x as i16, y: y as i16, ..crate::path::NONE });
}

#[cfg(test)]
mod hire_tests {
    use super::*;

    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn empty_pool_reassigns_first_lieutenant_if_no_squad_has_a_hood() {
        let dir = formats::GameDir::locate(&[]).expect("game installation");
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let mut w = World::from_save(save, tables);
        let gi = 1;
        let g = w.gangs[gi].boss;
        for field in ["hoods_a", "t1f_a", "t1f_b", "any"] {
            for id in w.obj(g).child_list(field).to_vec() {
                actions::detach(&mut w, id);
            }
        }
        let hoods: Vec<_> = w.list(GameList::Hoods).iter().copied()
            .filter(|&id| w.obj(id).class == Class::Hood).take(2).collect();
        assert_eq!(hoods.len(), 2);
        let mut leaders = vec![];
        for h in hoods {
            let lt = actions::make_lieutenant(&mut w, h).unwrap();
            actions::attach(&mut w, lt, g, "t1f_a");
            leaders.push(lt);
        }
        let mut out = AiPeople::default();
        let before = w.rng;
        ai_hire(&mut w, g, gi as u8, Opponents::Normal, &mut out);
        assert_eq!(w.obj(g).child_list("t1f_a"), &leaders[1..]);
        assert_eq!(w.obj(g).child_list("t1f_b"), &leaders[..1]);
        assert_eq!(w.obj(leaders[0]).owner, Some((g, "t1f_b")));
        assert_eq!(w.rng, before);
        assert_eq!(out, AiPeople::default());
    }
}

#[cfg(test)]
mod goal_dispatch_tests {
    use super::*;

    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn protection_takeover_uses_the_most_hostile_non_peace_target() {
        for fixed in [false, true] {
            let (mut w, _) = scene_world();
            let mut t = goal_tree(&w, 1);
            t.set_root(48);
            t.root.as_mut().unwrap().priority = 9;
            store_goal_tree(&mut w, 1, &t);
            let fixes = AiPlanFixes { ga12: fixed, ga14: fixed, ..Default::default() };
            let me = crate::week::gang_data_mut(&mut w, 1);
            for slot in 0..4 { me.stance[slot] = 1; }
            me.base.base.base.base.hostility[0] = 100;
            me.base.base.base.base.hostility[2] = 200;
            for i in [0, 2] {
                let rival = crate::week::gang_data_mut(&mut w, i);
                rival.grid_b.data.fill(0);
            }
            crate::plans::gset(&mut crate::week::gang_data_mut(&mut w, 0).grid_b, 0, 0);
            let before = w.rng;
            let peace = tree_turn_with(&mut w, 1, fixes);
            assert_eq!(peace.result, 0);
            assert!(peace.orders.is_empty() && peace.unported.is_empty());
            crate::week::gang_data_mut(&mut w, 1).stance[0] = 3;
            let first = tree_turn_with(&mut w, 1, fixes);
            assert_eq!(first.result, 2);
            assert!(!first.orders.is_empty());
            for order in first.orders {
                assert_eq!((order.kind, order.men, order.bonus), (18, 1, 9));
                let area = order.area.unwrap();
                assert_eq!((area.w, area.h), (200, 160));
            }
            // The more hostile rival has no territory. The goal succeeds
            // without falling through to the other rival's occupied block.
            crate::week::gang_data_mut(&mut w, 1).stance[2] = 4;
            let empty = tree_turn_with(&mut w, 1, fixes);
            assert_eq!(empty.result, 2);
            assert!(empty.orders.is_empty() && empty.unported.is_empty());
            assert_eq!(w.rng, before);
        }
    }

    #[test]
    fn live_goal_priority_survives_world_storage_beyond_a_signed_byte() {
        let mut n = GoalNode { kind: 54, ..Default::default() };
        for step in 1..=130 {
            n.priority = n.priority.wrapping_sub(1);
            n = goal_node(&tree_node(&n));
            assert_eq!(n.priority, -step);
        }
    }

    // 0x73C200 decrements the dword on every run. Only a file round trip
    // (0x674BA0 / 0x674960) turns -1 into 255 before the next decrement.
    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn robbery_priority_differs_after_a_reload() {
        use crate::gang_ai_plan::{group_jobs_with, PlanOrder};
        use crate::gang_intel::IntelRecord;

        for corrected in [false, true] {
            let fixes = AiPlanFixes { ga16: corrected, ga23: corrected, ga12: corrected, ..Default::default() };
            let (mut w, raw) = scene_world();
            // Own every block so the candidate scan adds no more orders.
            crate::week::gang_data_mut(&mut w, 1).grid_b.data.fill(0xff);
            let mut t = goal_tree(&w, 1);
            t.set_root(54);
            store_goal_tree(&mut w, 1, &t);
            let check = |world: &mut World, expected: i32| {
                // Two patrol orders from synthetic intel, as in the 0x73C200 probe.
                let mut tree = goal_tree(world, 1);
                let mut node = tree.root.take().unwrap();
                let mut grid = world.rule_size().block_grid();
                for x in 1..=14 {
                    crate::plans::gset(&mut grid, x, 1);
                }
                crate::plans::gset(&mut grid, 4, 25);
                let mut h3 = crate::gang_ai_handlers3::Extra::default();
                h3.intel.push(IntelRecord { grid, ..Default::default() });
                let planned_55c = world.rule_size().tile_grid();
                let mut h = WorldHandlers {
                    w: world, gi: 1, ran: vec![], unported: vec![], orders: vec![], planned_55c,
                    h3, h8: Default::default(), h6: vec![], fixes, running: vec![],
                };
                assert_eq!(expand(&mut tree, &mut node, &mut h), 2);
                assert_eq!(h.ran, [54]);
                assert_eq!(node.priority, expected);
                let orders: Vec<_> = h.orders.iter()
                    .map(|o| PlanOrder { node: o.node, kind: o.kind, men: o.men, bonus: o.bonus }).collect();
                assert_eq!(orders.iter().map(|o| o.bonus).collect::<Vec<_>>(), [expected; 2]);
                let jobs = group_jobs_with(&orders, &|_| 7, fixes.ga12);
                assert_eq!(jobs.len(), 1);
                assert_eq!(jobs[0].priority, 7 + if corrected { expected } else { expected.min(0) });
                tree.root = Some(node);
                store_goal_tree(world, 1, &tree);
            };
            check(&mut w, -1);
            let bytes = formats::save::write::save_file(&w.to_save(raw), None).unwrap();
            check(&mut w, -2);
            let mut loaded = World::from_save(formats::save::parse(&bytes).unwrap(), w.tables.clone());
            assert_eq!(goal_tree(&loaded, 1).root.unwrap().priority, 255);
            check(&mut loaded, 254);
        }
    }

    fn scene_world() -> (World, Vec<formats::chunks::Chunk>) {
        let dir = formats::GameDir::locate(&[]).expect("game installation");
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let mut save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let raw = std::mem::take(&mut save.raw);
        let mut w = World::from_save(save, tables);
        crate::new_game::to_saved_layout(&mut w);
        (w, raw)
    }

    // 0x6773F0 returns failure for these leaves, so the parent drops the
    // entire sibling list and retries its own handler in the same turn.
    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn failed_goal_replans_parent_instead_of_waiting() {
        let dir = formats::GameDir::locate(&[]).expect("game installation");
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let mut w = World::from_save(save, tables);
        for corrected in [false, true] {
            let fixes = AiPlanFixes { ga13: corrected, ga14: corrected, ..Default::default() };
            for kind in [0, 4, 5, 9, 10, 11, 20, 33, 35, 42, 44] {
                let mut t = goal_tree(&w, 1);
                t.set_root(0);
                let children = vec![t.new_node(kind), t.new_node(9)];
                let root = t.root.as_mut().unwrap();
                root.expanded = true;
                root.children = children;
                store_goal_tree(&mut w, 1, &t);
                let turn = tree_turn_with(&mut w, 1, fixes);
                assert_eq!(turn.ran, [kind, 0]);
                assert_eq!(turn.result, 0);
                assert!(turn.unported.is_empty());
                assert!(goal_tree(&w, 1).root.unwrap().children.is_empty());
            }
        }
    }
}

#[cfg(test)]
mod ga9_tests {
    use super::{ga9_juror, ObjId};

    #[test]
    fn fix_selects_first_most_hostile_valid_ours_juror() {
        let jurors = [ObjId(4), ObjId(9), ObjId(12), ObjId(15)];
        let ours = |j: ObjId| j != ObjId(9);
        let hostility = |j: ObjId| match j {
            ObjId(4) => 70,
            ObjId(9) => 250, // not ours: cannot be selected
            ObjId(12) | ObjId(15) => 180, // tie: the first valid juror wins
            _ => 0,
        };
        assert_eq!(ga9_juror(&jurors, ours, hostility), Some(ObjId(12)));
        assert_eq!(ga9_juror(&[ObjId(9)], |j| j == ObjId(9), |_| 0), None);
    }
}

#[cfg(test)]
mod block_order_serial_tests {
    use super::record_empty_block_order_serial;

    #[test]
    fn deleted_empty_block_order_keeps_its_first_serial_on_the_active_node() {
        let mut running = vec![(15, vec![4356, 4358, 4360, 4362, 4364])];
        record_empty_block_order_serial(&mut running, 4366, 2);
        assert_eq!(running[0].1, [4356, 4358, 4360, 4362, 4364, 4366]);
    }

    #[test]
    fn no_empty_block_order_adds_no_serial() {
        let mut running = vec![(15, vec![4356])];
        record_empty_block_order_serial(&mut running, 4358, 0);
        assert_eq!(running[0].1, [4356]);
    }
}

#[cfg(test)]
mod business_card_tests {
    #[test]
    fn setup_business_metadata_reaches_order_card() {
        let mut card = crate::plans::world::OrderCard::new(9);
        card.pos = crate::behaviour::Pos { x: 15, y: 16, ..crate::path::NONE };
        let business = crate::gang_ai_handlers6::BizOrder { kind: 9, pos: (15, 16), mode: 2, ty: 4, second: Some((21, 22)) };
        super::set_business_card(&mut card, &business);
        assert_eq!((card.f_48, card.f_49), (2, 4));
        assert_eq!((card.pos_4a.x, card.pos_4a.y), (21, 22));
        assert_eq!((card.pos.x, card.pos.y), (15, 16));
        let business = crate::gang_ai_handlers6::BizOrder { mode: 3, ty: 5, second: None, ..business };
        super::set_business_card(&mut card, &business);
        assert_eq!((card.f_48, card.f_49), (3, 5));
        assert_eq!(card.pos_4a, crate::path::NONE);
    }
}
