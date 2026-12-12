// SPDX-License-Identifier: GPL-3.0-or-later
//! The computer gangs' goal tree as a runtime structure and its walk, `GangTreeNode_expand` 0x6773F0 (called by
//! `GangTree_turn` 0x677DE0 from `Gang_ai_plan` 0x6D4690; docs/systems/gang_ai.md "The goal tree").
//!
//! The tree object is gang `+0x344` (saved by 0x6784C0 as gang `GangTree`): `+0x04` gang, `+0x08` node id counter
//! (saved `f_34c`), `+0x0C + type` "a node of this type exists" bytes (saved `f_350`, 61 bytes), `+0x4C` root.
//! Node (0x98 bytes, ctor 0x674590, dtor 0x674840): `+0x04` type, `+0x08` 8 data bytes, `+0x0C` second datum,
//! `+0x10` gang, `+0x14` tree, `+0x18` parent, `+0x1C` id, `+0x40` priority bonus, `+0x44` expanded, `+0x45` / `+0x48`
//! children (at most 20), `+0x46` re-run every turn.
//!
//! The handlers live behind [`Handlers`]; [`expand`] reproduces the walk itself, including its quirks:
//! - a child returning 2 (done) is deleted and the list shifts down, but the index still advances, so **the child
//!   after a finished one is not expanded this turn**;
//! - a child returning 0 (failed) deletes all children, the node is marked not expanded, and the loop ends;
//! - the node's own handler runs when it is not yet expanded and no child finished, or when it is re-run;
//!   otherwise the node returns 2 if it has no children left, else 1.
//! - deleting a node (dtor 0x674840) clears the presence byte of its type even when another node of the same type
//!   is still in the tree, and lowers the gang's per-type counter `+0x394 + 4 type`.

/// Node types whose creation counts the tree's id counter up (table 0x7B9F60).
pub const ID_TYPES: [u8; 16] = [1, 22, 23, 24, 29, 31, 40, 47, 49, 53, 54, 55, 56, 57, 58, 59];

thread_local! {
    static FIX_GA14: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Sets the GA14 fix for [`GoalTree::delete`] on this thread (the AI planning sets it for its duration).
pub fn set_fix_ga14(on: bool) {
    FIX_GA14.with(|c| c.set(on));
}

/// A goal-tree node.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GoalNode {
    /// `+0x04`.
    pub kind: u8,
    /// `+0x08..+0x0F` (per type; ctor presets in [`GoalTree::new_node`]).
    pub data: [u8; 8],
    /// `+0x1C`.
    pub id: u32,
    /// `+0x40` priority bonus copied in full to the node's orders (`+0x54`, 0x6751F0).
    pub priority: i32,
    /// `+0x44`.
    pub expanded: bool,
    /// `+0x46`.
    pub rerun: bool,
    pub children: Vec<GoalNode>,
    /// Rust only: the node's pre-order number + 1 in the gang's tree as last stored on the World (its chunk-12
    /// links are keyed by that number, `world/tree_links.rs`); 0 for a node made since.
    pub key: u32,
    /// Rust only: the order serials this node's handler added to its list `+0x20` in this planning
    /// (`GangPlan_new_order` 0x6751F0; the loaded entries are `tree.node.+0x20` links on the World).
    pub serials: Vec<i16>,
}

/// The tree object (gang `+0x344`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalTree {
    pub root: Option<GoalNode>,
    /// `+0x0C + type`.
    pub present: [u8; 61],
    /// `+0x08`.
    pub next_id: u32,
    /// Gang `+0x394 + 4 type`: nodes of each type made minus deleted.
    pub counts: [i32; 61],
}

impl GoalTree {
    /// `GangTree_set_root` 0x677B40(type): presence bytes cleared, the old root deleted, a new root node.
    pub fn set_root(&mut self, kind: u8) {
        if let Some(r) = self.root.take() {
            self.delete(r);
        }
        self.present = [0; 61];
        let mut n = self.new_node(kind);
        self.present[usize::from(kind)] = 1;
        if kind == 1 {
            n.data[..4].copy_from_slice(&1_000_000i32.to_le_bytes());
        }
        self.root = Some(n);
    }

    /// `GangTreeNode_ctor` 0x674590: presence byte set, the gang's counter + 1, the id counter + 1 for
    /// [`ID_TYPES`], data preset (Expand Territory 14: two zero i16; Extort 15: zero i16; Obtain Info / attack
    /// nodes 26–29: byte 15; others 0).
    pub fn new_node(&mut self, kind: u8) -> GoalNode {
        let k = usize::from(kind);
        let mut data = [0u8; 8];
        if (26..=29).contains(&kind) {
            data[0] = 15;
        }
        if k < 61 {
            self.present[k] = 1;
            self.counts[k] = self.counts[k].wrapping_add(1);
        }
        if ID_TYPES.contains(&kind) {
            self.next_id = self.next_id.wrapping_add(1);
        }
        GoalNode { kind, data, id: self.next_id, ..GoalNode::default() }
    }

    /// The dtor 0x674840 on a node and (after it) its children (GA14 as set by [`set_fix_ga14`], default off).
    pub fn delete(&mut self, n: GoalNode) {
        self.delete_opt(n, FIX_GA14.with(std::cell::Cell::get));
    }

    /// [`GoalTree::delete`]; `fix_ga14`: the presence byte is cleared only when no node of the type is left
    /// (the per-type counter `+0x394 + 4 type` reaches 0) instead of always (bug GA14).
    pub fn delete_opt(&mut self, n: GoalNode, fix_ga14: bool) {
        let k = usize::from(n.kind);
        if k < 61 {
            self.counts[k] = self.counts[k].wrapping_sub(1);
            if !fix_ga14 || self.counts[k] <= 0 {
                self.present[k] = 0;
            }
        }
        for c in n.children {
            self.delete_opt(c, fix_ga14);
        }
    }

    /// Whether `present[kind]` is set (the handlers' "already in the tree" test).
    pub fn has(&self, kind: u8) -> bool {
        self.present.get(usize::from(kind)).is_some_and(|&b| b != 0)
    }
}

/// `GangTreeNode_find` 0x677970: whether some node of the subtree below `n` (not `n` itself) has this type.
pub fn subtree_has(n: &GoalNode, kind: u8) -> bool {
    n.children.iter().any(|c| c.kind == kind || subtree_has(c, kind))
}

/// The node handlers (the `GangTreeNode_expand` switch). `run` returns 0 (failed), 1 (planned / waiting) or 2
/// (done) and may create children with [`make_child`].
pub trait Handlers {
    fn run(&mut self, tree: &mut GoalTree, node: &mut GoalNode) -> u8;
    /// Attack IBusiness / LBusiness ([`crate::gang_ai_handlers4::attack_business`]): the orders made so far, handed
    /// over where the original has appended them to the planning list, before its Obtain Info child is expanded
    /// (run 34 J: the child's explore orders come after them). Orders taken out of `orders` are not in the
    /// handler's result. Default: all kept there.
    fn biz_orders(&mut self, _node: &GoalNode, _orders: &mut Vec<crate::gang_ai_handlers4::BizOrder>) {}
    /// A handler that draws from its own copy of the random numbers swaps it with the world's around a child's
    /// expansion, so that the child draws from the same sequence. Default: nothing.
    fn swap_rng(&mut self, _rng: &mut crate::rng::GameRng) {}
    /// Called at the start of every [`expand`] (probe notes; default: nothing).
    fn on_expand(&self, _node: &GoalNode) {}
    /// GA13: keep the shifted next child in this iteration after removing a finished child.
    fn fix_ga13(&self) -> bool { false }
}

/// `GangTreeNode_expand` 0x6773F0.
pub fn expand(tree: &mut GoalTree, node: &mut GoalNode, h: &mut dyn Handlers) -> u8 {
    h.on_expand(node);
    let mut all_kept = true;
    let mut i = 0;
    while i < node.children.len() {
        let mut child = std::mem::take(&mut node.children[i]);
        let r = expand(tree, &mut child, h);
        node.children[i] = child;
        match r {
            0 => {
                for c in std::mem::take(&mut node.children) {
                    tree.delete(c);
                }
                node.expanded = false;
                // the loop index restarts at 0 and is compared with the (now zero) child count
                break;
            }
            2 => {
                let c = node.children.remove(i);
                tree.delete(c);
                node.expanded = false;
                all_kept = false;
                if h.fix_ga13() {
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    if (!node.expanded && all_kept) || node.rerun {
        h.run(tree, node)
    } else if node.children.is_empty() {
        2
    } else {
        1
    }
}

/// The common "create a child" step of the handlers (0x677970 + ctor + expand + 0x677A80): a new node of `kind`
/// (after `init` set its data) is expanded at once; on 1 it is kept as a child of `parent` (at most 20 children:
/// a 21st is deleted and counts as not kept), on 0 or 2 it is deleted. Returns the expand result.
pub fn make_child(
    tree: &mut GoalTree,
    parent: &mut GoalNode,
    kind: u8,
    init: &dyn Fn(&mut GoalNode),
    h: &mut dyn Handlers,
) -> u8 {
    let mut n = tree.new_node(kind);
    init(&mut n);
    let r = expand(tree, &mut n, h);
    if r == 1 {
        if parent.children.len() < 20 {
            parent.children.push(n);
        } else {
            tree.delete(n);
        }
    } else {
        tree.delete(n);
    }
    r
}

/// As [`make_child`], but the new node is kept on any result but 0 (Gain Money 0x695CE0, Buy weapons 0x4B76B0:
/// a child that finished at once (2) is kept too and removed by the next walk).
pub fn make_child_keep(
    tree: &mut GoalTree,
    parent: &mut GoalNode,
    kind: u8,
    init: &dyn Fn(&mut GoalNode),
    h: &mut dyn Handlers,
) -> u8 {
    let mut n = tree.new_node(kind);
    init(&mut n);
    let r = expand(tree, &mut n, h);
    if r != 0 && parent.children.len() < 20 {
        parent.children.push(n);
    } else {
        tree.delete(n);
    }
    r
}

/// Win Game (49, 0x6AF720, the root): re-run every turn; children Elections (50) and Become Sole Gang Leader (25)
/// unless the subtree already has one; returns 1 when a child was kept or done or children exist, else 0.
pub fn win_game(tree: &mut GoalTree, node: &mut GoalNode, h: &mut dyn Handlers) -> u8 {
    node.rerun = true;
    node.expanded = false;
    let mut any = false;
    for kind in crate::gang_ai::WIN_GAME_CHILDREN {
        let kind = kind as u8;
        if subtree_has(node, kind) {
            continue;
        }
        let r = make_child(tree, node, kind, &|_| {}, h);
        if r == 1 || r == 2 {
            any = true;
        }
    }
    u8::from(any || !node.children.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(Vec<(u8, u8)>, Vec<u8>, bool);
    impl Handlers for Fixed {
        fn fix_ga13(&self) -> bool { self.2 }
        fn run(&mut self, _t: &mut GoalTree, n: &mut GoalNode) -> u8 {
            self.1.push(n.kind);
            self.0.iter().find(|(k, _)| *k == n.kind).map_or(1, |&(_, r)| r)
        }
    }

    fn tree() -> GoalTree {
        GoalTree { root: None, present: [0; 61], next_id: 0, counts: [0; 61] }
    }

    #[test]
    fn restored_goal_counters_wrap_as_dwords() {
        let mut t = tree();
        t.next_id = u32::MAX;
        assert_eq!(t.new_node(6).id, u32::MAX);
        assert_eq!(t.new_node(29).id, 0);
        assert_eq!(t.next_id, 0);
        for ga14 in [false, true] {
            t.counts[1] = i32::MAX;
            let n = t.new_node(1);
            assert_eq!(t.counts[1], i32::MIN);
            t.delete_opt(n, ga14);
            assert_eq!(t.counts[1], i32::MAX);
            assert_eq!(t.has(1), ga14);
        }
    }

    #[test]
    fn done_child_skips_the_next() {
        let mut t = tree();
        let mut root = t.new_node(49);
        root.expanded = true;
        for k in [7, 8, 12] {
            let mut c = t.new_node(k);
            c.expanded = false;
            root.children.push(c);
        }
        let mut h = Fixed(vec![(7, 2)], vec![], false);
        let r = expand(&mut t, &mut root, &mut h);
        // 7 finished and was removed; 8 shifted into its slot and was skipped; 12 ran; the root did not run
        assert_eq!(h.1, vec![7, 12]);
        assert_eq!(root.children.iter().map(|c| c.kind).collect::<Vec<_>>(), vec![8, 12]);
        assert_eq!(r, 1);
        assert!(!t.has(7));
    }

    #[test]
    fn ga13_fix_expands_the_child_shifted_into_a_finished_childs_slot() {
        let mut t = tree();
        let mut root = t.new_node(49);
        root.expanded = true;
        for k in [7, 8, 12] {
            let mut c = t.new_node(k);
            c.expanded = false;
            root.children.push(c);
        }
        let mut h = Fixed(vec![(7, 2)], vec![], true);
        expand(&mut t, &mut root, &mut h);
        assert_eq!(h.1, vec![7, 8, 12]);
        assert_eq!(root.children.iter().map(|c| c.kind).collect::<Vec<_>>(), vec![8, 12]);
    }

    #[test]
    fn failed_child_drops_all() {
        let mut t = tree();
        let mut root = t.new_node(49);
        root.expanded = true;
        for k in [7, 8] {
            root.children.push(t.new_node(k));
        }
        let mut h = Fixed(vec![(7, 0)], vec![], false);
        let r = expand(&mut t, &mut root, &mut h);
        assert!(root.children.is_empty());
        assert_eq!(h.1, vec![7, 49]);
        assert_eq!(r, 1);
    }
}
