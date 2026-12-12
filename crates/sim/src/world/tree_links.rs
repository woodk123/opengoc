// SPDX-License-Identifier: GPL-3.0-or-later
//! The chunk-12 links of the gangs' tree nodes (`GangTreeNode_load_refs` 0x674C80 / `GangTreeNode_write_refs`
//! 0x675040).
//!
//! The loader numbers the nodes of a gang's tree in pre-order and keys their links `tree.node.*` by that number
//! (`at[0]`). The sim edits the tree as a [`crate::gang_ai_tree::GoalTree`]: every node read from the World carries
//! its pre-order number + 1 in [`crate::gang_ai_tree::GoalNode::key`] (0 = made since), and [`World::store_tree`]
//! moves each link to its node's new number and drops the links of deleted nodes, so a link travels with its node.
//!
//! A Bribe (0x24) node's `+0x08` is the bribed person's pointer: 0x674C80 overwrites it with
//! `Game_object_by_id`(id) when the id is present (NULL when not found) and leaves the node's data bytes as loaded
//! otherwise (NULL in any file the original wrote: its writer writes "not present" only for NULL); Bribe 0x4B3970
//! reads that pointer (NULL → result 0, else its type `+0x0A`). On the World the target is the node's
//! `tree.node.+0x8` link (none = NULL). The raw round trip keeps the loaded bytes, while Game_save masks
//! the pointer in its output copy. The sim's handlers keep an `ObjId` tag in the data bytes `+0x08..+0x0B` instead
//! ([`World::bribe_tag`]): `goal_tree` sets it from the link ([`World::bribe_node_tag`]), and a Bribe node made
//! in play gets its link from the tag when the tree is stored.
//!
//! An A Case (0x28) node's `+0x0C` is the court case's pointer: 0x674C80 overwrites it with `CourtCases_find`
//! 0x485800(id) (the case whose `+4` is the id; NULL when not found) when the id is present and leaves the data
//! bytes otherwise (0 in any file the original wrote: 0x675040 writes "not present" only for NULL, else the case's
//! `+4`; the saver 0x674BA0 writes the pointer bytes as they are). The sim's tag in the data bytes `+0x0C..+0x0F` is
//! the case's index in the court case list (`game.chunk16`, [`A_CASE_NULL`] = NULL): `goal_tree` sets it from the
//! `tree.node.+0xC` link ([`World::a_case_node_tag`]) and [`World::store_tree`] writes the link back from the tag
//! (run 49 c5; before, a loaded node kept its stale pointer bytes as the index and a node made in play saved no
//! case).

use super::{Link, ObjData, ObjId, Ref, World};
use formats::save::objects::person::TreeNode;

const BRIBE: u32 = 0x24;
const F_8: &str = "tree.node.+0x8";
const A_CASE: u32 = 0x28;
const F_C: &str = "tree.node.+0xC";

/// The A Case tag for "no court case" (the original's NULL `+0x0C`).
pub const A_CASE_NULL: u32 = u32::MAX;

/// The data bytes `+0x08..+0x0F` of the nodes in pre-order.
fn data_bytes(n: &TreeNode, out: &mut Vec<[u8; 8]>) {
    out.push(n.head.f_08);
    n.children.iter().for_each(|c| data_bytes(c, out));
}

/// Calls `f`(pre-order number, node) on every node of the tree under `node`.
fn each_node_mut(node: &mut TreeNode, next: &mut u32, f: &mut dyn FnMut(u32, &mut TreeNode)) {
    f(*next, node);
    *next += 1;
    for c in node.children.iter_mut() {
        each_node_mut(c, next, f);
    }
}

/// 0x674BA0 temporarily zeroes a Bribe node's +8 pointer while writing its eight
/// data bytes. The target id is written separately in chunk 12 by 0x675040.
pub(super) fn mask_saved_bribe_pointers(o: &mut formats::save::objects::chunks::Objects) {
    for gang in [&mut o.chunk6.gang, &mut o.chunk7.gang].into_iter()
        .chain(o.chunk8.iter_mut().chain(&mut o.chunk9.gang3).chain(&mut o.more_gangs).map(|c| &mut c.gang))
    {
        if let Some(root) = gang.tree.root.as_mut() {
            each_node_mut(root, &mut 0, &mut |_, n| {
                if n.head.f_04 == BRIBE {
                    n.head.f_08[..4].fill(0);
                }
            });
        }
    }
}

impl World {
    /// The Bribe tag of target `t` (`None` → 0): its `ObjId` index. The police chief is the police object's
    /// embedded part `+0x48` (Police Chief 0x4B1FB0 stores `police + 0x48`; its id `+0x88` is the police object's
    /// game id), so a loaded chief id resolves to the police object, the same tag as the sim's
    /// `gang_ai_handlers2::police_chief_tag`.
    pub fn bribe_tag(&self, t: Option<ObjId>) -> u32 {
        t.map_or(0, |t| t.0)
    }

    /// The object a Bribe tag stands for (the inverse of [`World::bribe_tag`]): 0 / out of range → `None`.
    pub fn bribe_tag_target(&self, tag: u32) -> Option<ObjId> {
        (tag != 0 && (tag as usize) < self.objects.len()).then_some(ObjId(tag))
    }

    /// The tag of gang `g`'s node `n` (pre-order) for the sim: the target of its `tree.node.+0x8` link (0 without
    /// one, or when the id did not resolve: the original's NULL).
    pub fn bribe_node_tag(&self, g: ObjId, n: u32) -> u32 {
        let l = self.obj(g).links.iter().find(|l| l.field == F_8 && l.at[0] == n);
        self.bribe_tag(l.and_then(|l| l.target.obj()))
    }

    /// The A Case tag of gang `g`'s node `n` (pre-order): the index in the court case list of the case whose `+4`
    /// is the id of its `tree.node.+0xC` link (`CourtCases_find` 0x485800); [`A_CASE_NULL`] without a link or when
    /// no case has that id.
    pub fn a_case_node_tag(&self, g: ObjId, n: u32) -> u32 {
        let l = self.obj(g).links.iter().find(|l| l.field == F_C && l.at[0] == n);
        match l.map(|l| l.target) {
            Some(Ref::Unresolved { id, .. }) => self.game.chunk16.iter().position(|c| c.v4 == id).map_or(A_CASE_NULL, |k| k as u32),
            _ => A_CASE_NULL,
        }
    }

    /// The court case id an A Case tag stands for (the case's `+4`); `None` for NULL / out of range.
    fn a_case_id(&self, tag: u32) -> Option<u32> {
        self.game.chunk16.get(tag as usize).map(|c| c.v4)
    }

    /// 0x674C80 replaces a saved case pointer with the result of 0x485800,
    /// including a null result when no case with the saved id exists.
    pub(super) fn resolve_saved_tree_cases(&mut self) {
        for gi in 0..self.gangs.len() {
            let g = self.gangs[gi].boss;
            for i in 0..self.obj(g).links.len() {
                let link = &self.obj(g).links[i];
                if link.field == F_C && matches!(link.target, Ref::Unresolved { id, .. }
                    if !self.game.chunk16.iter().any(|case| case.v4 == id))
                {
                    self.clear_case_node(g, i);
                }
            }
        }
    }

    /// 0x6779C0 clears the same pointer that 0x674BA0 writes in the node
    /// data and 0x675040 writes as an optional case id in the references.
    pub(crate) fn clear_case_node(&mut self, gang: ObjId, link: usize) {
        let g = self.obj_mut(gang);
        let index = g.links[link].at[0];
        g.links[link].target = Ref::Null;
        let ObjData::Gang(data) = &mut g.data else { return };
        if let Some(root) = data.tree.root.as_mut() {
            each_node_mut(root, &mut 0, &mut |i, n| {
                if i == index && n.head.f_04 == A_CASE {
                    n.head.f_08[4..].fill(0);
                }
            });
        }
    }

    /// Stores `root` as gang `g`'s tree. `keys` are the nodes' [`crate::gang_ai_tree::GoalNode::key`]s in
    /// pre-order (old pre-order number + 1, 0 = made in play). The `tree.node.*` links move with their nodes (the
    /// first copy of a key keeps them; links of deleted nodes go). A Bribe node keeps its old data bytes `+0x08..`
    /// (the link is its target); one made in play gets a `tree.node.+0x8` link from its tag and data bytes `+0x08..+0x0B`
    /// = 0 (`GangTreeNode_save` 0x674BA0 writes the pointer as 0).
    pub fn store_tree(&mut self, g: ObjId, mut root: Option<TreeNode>, keys: &[u32]) {
        let ObjData::Gang(d) = &self.obj(g).data else { return };
        let mut old = vec![];
        if let Some(r) = &d.tree.root {
            data_bytes(r, &mut old);
        }
        let mut map: Vec<Option<u32>> = vec![None; old.len()];
        for (i, &k) in keys.iter().enumerate() {
            if let Some(m) = (k as usize).checked_sub(1).and_then(|k| map.get_mut(k)) {
                m.get_or_insert(i as u32);
            }
        }
        self.renumber_tree_links(g, &map);
        let mut added = vec![];
        let mut cases: Vec<(u32, Option<u32>, Option<usize>)> = vec![];
        if let Some(r) = root.as_mut() {
            each_node_mut(r, &mut 0, &mut |i, n| {
                if n.head.f_04 == A_CASE {
                    let k = keys.get(i as usize).copied().unwrap_or(0) as usize;
                    let old_k = k.checked_sub(1).filter(|&k| map.get(k).copied().flatten() == Some(i));
                    let tag = u32::from_le_bytes(n.head.f_08[4..].try_into().unwrap());
                    // The missing case sentinel is internal. Store the
                    // original's null pointer and never restore stale bytes.
                    if tag == A_CASE_NULL {
                        n.head.f_08[4..].fill(0);
                        cases.push((i, None, None));
                    } else {
                        cases.push((i, Some(tag), old_k));
                    }
                    return;
                }
                if n.head.f_04 != BRIBE {
                    return;
                }
                let k = keys.get(i as usize).copied().unwrap_or(0) as usize;
                match k.checked_sub(1).filter(|&k| map.get(k).copied().flatten() == Some(i)) {
                    Some(k) => n.head.f_08[..4].copy_from_slice(&old[k][..4]),
                    None => {
                        added.push((i, u32::from_le_bytes(n.head.f_08[..4].try_into().unwrap())));
                        // `GangTreeNode_save` 0x674BA0 writes a Bribe node's pointer `+0x08` as 0 (run 36 D)
                        n.head.f_08[..4].fill(0);
                    }
                }
            });
        }
        let mut added: Vec<Link> = added
            .into_iter()
            .map(|(i, tag)| Link { field: F_8, at: [i, 0, 0], target: self.bribe_tag_target(tag).map_or(Ref::Null, Ref::To) })
            .collect();
        // A Case: the link follows the tag. A loaded node whose case is unchanged keeps its link and its loaded data
        // bytes (a loaded game saves back byte-identical); otherwise the link is the tag's case (none: NULL) and the
        // data bytes keep the tag (the original's are a heap pointer).
        let mut drop_c = vec![];
        for (i, tag, old_k) in cases {
            let want = tag.and_then(|t| self.a_case_id(t));
            let have = self.obj(g).links.iter().find(|l| l.field == F_C && l.at[0] == i).map(|l| l.target);
            let have_id = match have {
                Some(Ref::Unresolved { id, .. }) => Some(id),
                _ => None,
            };
            if want == have_id {
                if let (Some(k), Some(r)) = (old_k, root.as_mut()) {
                    each_node_mut(r, &mut 0, &mut |j, n| {
                        if j == i {
                            n.head.f_08[4..].copy_from_slice(&old[k][4..]);
                        }
                    });
                }
                continue;
            }
            drop_c.push(i);
            added.push(Link {
                field: F_C,
                at: [i, 0, 0],
                target: want.map_or(Ref::Null, |id| Ref::Unresolved { id, lookup: super::Lookup::CourtCase }),
            });
        }
        let o = self.obj_mut(g);
        o.links.retain(|l| !(l.field == F_C && drop_c.contains(&l.at[0])));
        o.links.extend(added);
        if let ObjData::Gang(d) = &mut o.data {
            d.tree.root = root;
        }
    }

    /// Gang `g`'s tree nodes were renumbered: node `old` is now node `map[old]` (`None` = deleted). Moves the
    /// `tree.node.*` links with their nodes; links of deleted nodes go.
    pub fn renumber_tree_links(&mut self, g: ObjId, map: &[Option<u32>]) {
        self.obj_mut(g).links.retain_mut(|l| {
            if !l.field.starts_with("tree.node.") {
                return true;
            }
            match map.get(l.at[0] as usize).copied().flatten() {
                Some(n) => {
                    l.at[0] = n;
                    true
                }
                None => false,
            }
        });
    }
}
