// SPDX-License-Identifier: GPL-3.0-or-later
//! The world model: every object of a loaded game, the game's object lists in their original order, the
//! references between objects resolved to [`ObjId`]s, and the game-level state (clock, economy, city, gangs).
//! Built from a parsed save (`formats::save::Save`) and the rules tables (`formats::tables::Tables`); no I/O.
//! Spec: docs/systems/world.md.

mod assets;
mod build;
mod edit;
pub mod fast_hash;
mod id_set;
mod id_table;
pub use id_set::IdSet;
mod lt_flags;
mod object_store;
pub use object_store::ObjectStore;
pub mod object;
mod refs_out;
mod resolve;
pub use resolve::id_lookup_findable;
mod save_out;
pub use save_out::{apply_week_marks, save_prune_seen, save_prune_seen_with, set_fix_gz3, stamp_order_serials, sync_tick_map, world_flags_into_map};
mod spawn;
mod tile_people;
mod tree_links;
pub use tree_links::A_CASE_NULL;

pub use assets::{AssetViews, GameAssets, GangGrids, PersonKit};
pub use build::GangTiles;
pub use edit::GameList;
pub use spawn::{civilian_object, ctor_civilian, LotBuild};
pub use tile_people::{set_fix_gx11, IdMap, TilePeople};
pub use object::{ChildList, Class, Link, Lookup, ObjData, ObjId, Object, Ref};

use crate::economy::CapacityDrift;
use crate::rng::{CrtRng, GameRng};
use formats::save::city;
use formats::save::header::Layout;
use formats::save::objects::chunks::{Objects, Resident, TextRecord};
use formats::save::{game::GameState, names_used::NamesUsed, Save};
use formats::tables::Tables;
use std::collections::HashMap;

/// The game's object lists (game object offsets), each in its original order: the order the loader appended
/// the objects, which is the order the game iterates them (and draws random numbers for them).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameLists {
    /// `+0x04`: civilians and type 0x18 (chunk 5).
    pub residents: Vec<ObjId>,
    /// `+0x144`: type 0x24 (chunk 5).
    pub t24: Vec<ObjId>,
    /// `+0xC4`: junctions (chunk 5).
    pub junctions: Vec<ObjId>,
    /// `+0x44`: type 0x23 (chunk 5).
    pub t23: Vec<ObjId>,
    /// `+0x64`: hoods, type 0x1D (chunk 5).
    pub hoods: Vec<ObjId>,
    /// `+0x124`: hoods of types 0x1A / 0x1B / 0x1D (chunk 5).
    pub mixed_a: Vec<ObjId>,
    /// `+0x1A4`: the same, saved games only (chunk 5).
    pub mixed_b: Vec<ObjId>,
    /// `+0x23CC`: `Type7219` (chunk 5).
    pub t7219: Vec<ObjId>,
    /// `+0x27C`: actors, type 0x0F (chunk 5).
    pub actors: Vec<ObjId>,
    /// `+0xE4`: type 0x15 (chunk 22).
    pub t15: Vec<ObjId>,
    /// `+0x104`: type 0x16 (chunk 22).
    pub t16: Vec<ObjId>,
    /// `+0x24`: all objects of chunk 15 (map objects, vehicles, people of any class).
    pub objects: Vec<ObjId>,
    /// `+0x2A4`: type 0x20 (chunk 5, optional).
    pub t20: Option<ObjId>,
    /// `+0x29C`: type 0x21 (chunk 10, optional).
    pub t21: Option<ObjId>,
    /// `+0x2A0`: type 0x22 (chunk 10, optional).
    pub t22: Option<ObjId>,
    /// `+0x218`: the elevated train, type 0x09 (chunk 14).
    pub train: ObjId,
    /// `+0x21C`: trams, type 0x08 (chunk 14).
    pub trams: Vec<ObjId>,
    /// `+0x23C`: free trucks, type 0x0C (chunk 14; deliveries put their truck back here).
    pub trucks: Vec<ObjId>,
    /// `+0x25C`: free cars, type 0x0D (chunk 14).
    pub cars: Vec<ObjId>,
    /// `+0x1C4`: the graveyard (not saved, empty after a load): ticked each tick (B16, slot `+0x4C`), emptied at
    /// the week end (`List_remove` 0x4A1740 + vtable `+8` on each). Filled by `Gangster_die` 0x4C7700 (gang-0xF
    /// squad members).
    pub graveyard: Vec<ObjId>,
}

/// One goods delivery of a gang's statistics block / goods ledger (`0x419530`): the vehicle and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub vehicle: ObjId,
    /// Bit field `+4`.
    pub bits_4: u8,
    pub f_8: u8,
    pub f_9: u16,
    pub f_a: u16,
    pub f_b: u16,
    pub f_c: u16,
}

/// One of the four gang slots (game `+0x1FC + 4i`, chunks 6–9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GangSlot {
    /// The gang object (type 0x1E, its boss).
    pub boss: ObjId,
    /// Chunk 12's tile lists of the gang.
    pub tiles: GangTiles,
    /// The gang's goods ledger `+0x20..+0x84` (game `+0x84A4 + 0x8C·i`, from `+0x84C4`): 26 values, one per
    /// ledger dword (`goods_ledger::ledger(off)` = `(off - 0x20) / 4`); meanings in docs/systems/goods.md (table)
    /// and docs/systems/goods_ledger.md (`+0x20..+0x3C`).
    pub stats: Vec<u32>,
    /// Its goods deliveries (each delivery's vehicle is a world object without owner).
    pub deliveries: Vec<Delivery>,
    /// → `+0x88` of the statistics block.
    pub stats_88: Ref,
}

/// A building tile of the city map with its two references (chunk 12, `0x524500`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileLink {
    /// Index in `game.city.blocks`.
    pub block: u32,
    /// Index in the block's `tiles` (file order).
    pub tile: u8,
    /// → tile `+0x2C`.
    pub f_2c: Ref,
    /// → tile `+0x30`.
    pub f_30: Ref,
}

/// [`World::tile_links`] (run 62 b): the list with an index of the first entry of each (block, tile), built on the
/// first [`TileLinks::find`] after a change. Every mutable access (`DerefMut`, `&mut` iteration) drops the index, so
/// it always answers as the linear search of the list would. Compares, clones and prints as the list.
#[derive(Default)]
pub struct TileLinks {
    list: Vec<TileLink>,
    index: std::sync::OnceLock<std::collections::HashMap<(u32, u8), usize>>,
    /// Run 82 r: [`TileLinks::link_map`]'s answer, kept until the next write (every write drops it).
    map: std::sync::OnceLock<std::sync::Arc<fast_hash::LinkMap>>,
    /// Run 82 t: the objects some entry's `+0x2C` names ([`TileLinks::names_2c`]), kept until the next write.
    named_2c: std::sync::OnceLock<id_set::IdSet>,
}

impl TileLinks {
    /// The first entry of block `bi` tile `k` (the `tile_links.iter().find(..)` of the callers).
    pub fn find(&self, bi: usize, k: usize) -> Option<&TileLink> {
        let (Ok(b), Ok(t)) = (u32::try_from(bi), u8::try_from(k)) else { return None };
        let ix = self.index.get_or_init(|| {
            let mut m = std::collections::HashMap::with_capacity(self.list.len());
            for (i, l) in self.list.iter().enumerate() {
                m.entry((l.block, l.tile)).or_insert(i);
            }
            m
        });
        ix.get(&(b, t)).map(|&i| &self.list[i])
    }

    /// [`TileLinks::find`] for writing the entry's references (run 82 p): the index stays, as only `f_2c` / `f_30`
    /// can change through it, never the (block, tile) key. A `DerefMut` here dropped the index, so a loop that
    /// looks up and then sets one tile after the other (`Gang_end`'s map scan: 920 ms on a Huge city late in a
    /// game) rebuilt it for every tile.
    pub fn find_mut(&mut self, bi: usize, k: usize) -> Option<&mut TileLink> {
        let (Ok(b), Ok(t)) = (u32::try_from(bi), u8::try_from(k)) else { return None };
        self.map.take();
        self.named_2c.take();
        self.find(bi, k)?;
        let i = *self.index.get().and_then(|ix| ix.get(&(b, t)))?;
        let l = &mut self.list[i];
        Some(l)
    }

    /// Appends an entry; a built index takes it in (as its first entry of that tile when it has none), so it keeps
    /// answering as the linear search would.
    pub fn push_link(&mut self, l: TileLink) {
        self.map.take();
        self.named_2c.take();
        let i = self.list.len();
        if let Some(ix) = self.index.get_mut() {
            ix.entry((l.block, l.tile)).or_insert(i);
        }
        self.list.push(l);
    }

    /// Run 82 r: every link by (block, tile) → (`+0x2C`, `+0x30`), the last entry of a key winning (as the scans'
    /// `collect` into a map did); shared and kept until the list is written (the gangs' plan scans asked for it per
    /// scan, a sixth of a late Huge gang turn).
    pub fn link_map(&self) -> std::sync::Arc<fast_hash::LinkMap> {
        std::sync::Arc::clone(self.map.get_or_init(|| {
            let mut m = fast_hash::LinkMap::with_capacity_and_hasher(self.list.len(), fast_hash::FastHash);
            m.extend(self.list.iter().map(|t| ((t.block, t.tile), (t.f_2c, t.f_30))));
            std::sync::Arc::new(m)
        }))
    }

    /// Whether some entry's `+0x2C` names `id` (the `iter().any(|l| l.f_2c.obj() == Some(id))` of `actions::retire`,
    /// run 82 t: a scan of every tile link of a Huge city per retired person, ≈ 600 per week turn).
    pub fn names_2c(&self, id: ObjId) -> bool {
        self.named_2c
            .get_or_init(|| {
                let mut s = id_set::IdSet::default();
                for l in &self.list {
                    if let Some(o) = l.f_2c.obj() {
                        s.insert(o);
                    }
                }
                s
            })
            .contains(&id)
    }
}

#[cfg(test)]
mod game_links_tests {
    use super::{GameLinks, Link, ObjId, Ref, JUNCTION_LINK_FIELDS};

    /// Run 82 r: `push` / `remove` keep the junction index, and every lookup answers as the linear search of the list
    /// (other links pushed and removed between the junction entries, a junction entry removed, a second entry of a key).
    #[test]
    fn push_and_remove_keep_the_index_as_the_list() {
        let mut rng = crate::rng::GameRng::new(82);
        let mut gl = GameLinks::default();
        let lin = |gl: &GameLinks, tail: bool, i: u32| {
            gl.iter().position(|l| l.field == JUNCTION_LINK_FIELDS[usize::from(tail)] && l.at == [i, 0, 0]).and_then(|n| gl[n].target.obj())
        };
        for step in 0..3000u32 {
            match rng.below(5) {
                0 | 1 => {
                    let f = ["players", "report.+8", JUNCTION_LINK_FIELDS[0], JUNCTION_LINK_FIELDS[1]][rng.below(4) as usize];
                    gl.push(Link { field: f, at: [rng.below(12) as u32, 0, 0], target: Ref::To(ObjId(step)) });
                }
                2 if !gl.is_empty() => {
                    let i = rng.below(gl.len() as i32) as usize;
                    gl.remove(i);
                }
                _ => {
                    let (tail, i) = (rng.below(2) == 1, rng.below(12) as u32);
                    assert_eq!(gl.junction_get(tail, i), lin(&gl, tail, i), "step {step}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tile_links_tests {
    use super::{TileLink, TileLinks};
    use super::{ObjId, Ref};

    /// Run 82 p: `find_mut` / `push_link` keep the index and answer as the linear search of the list (the first entry
    /// of a tile, also with two entries of one tile and after pushes onto a built index).
    #[test]
    fn index_kept_across_writes_answers_as_the_list() {
        let l = |b: u32, t: u8| TileLink { block: b, tile: t, f_2c: Ref::Null, f_30: Ref::Null };
        let mut tl = TileLinks::from(vec![l(1, 2), l(3, 4), l(1, 2)]);
        assert!(tl.find(1, 2).is_some());
        tl.find_mut(1, 2).unwrap().f_2c = Ref::To(ObjId(7));
        tl.push_link(l(5, 6));
        tl.push_link(l(3, 4));
        tl.find_mut(5, 6).unwrap().f_30 = Ref::To(ObjId(9));
        tl.find_mut(3, 4).unwrap().f_2c = Ref::To(ObjId(8));
        let lin = |b: u32, t: u8, tl: &TileLinks| tl.iter().position(|x| x.block == b && x.tile == t);
        for (b, t) in [(1, 2), (3, 4), (5, 6), (9, 9)] {
            assert_eq!(tl.find(b as usize, t as usize).map(|x| x as *const _), lin(b, t, &tl).map(|i| &tl[i] as *const _));
        }
        assert_eq!(tl[0].f_2c, Ref::To(ObjId(7)));
        assert_eq!(tl[2].f_2c, Ref::Null);
        assert_eq!(tl[1].f_2c, Ref::To(ObjId(8)));
        assert_eq!(tl[3].f_30, Ref::To(ObjId(9)));
    }
}

impl From<Vec<TileLink>> for TileLinks {
    fn from(list: Vec<TileLink>) -> Self {
        TileLinks { list, index: Default::default(), map: Default::default(), named_2c: Default::default() }
    }
}

impl FromIterator<TileLink> for TileLinks {
    fn from_iter<I: IntoIterator<Item = TileLink>>(it: I) -> Self {
        TileLinks::from(it.into_iter().collect::<Vec<_>>())
    }
}

impl std::ops::Deref for TileLinks {
    type Target = Vec<TileLink>;
    fn deref(&self) -> &Vec<TileLink> {
        &self.list
    }
}

impl std::ops::DerefMut for TileLinks {
    fn deref_mut(&mut self) -> &mut Vec<TileLink> {
        self.index.take();
        self.map.take();
        self.named_2c.take();
        &mut self.list
    }
}

impl<'a> IntoIterator for &'a TileLinks {
    type Item = &'a TileLink;
    type IntoIter = std::slice::Iter<'a, TileLink>;
    fn into_iter(self) -> Self::IntoIter {
        self.list.iter()
    }
}

impl<'a> IntoIterator for &'a mut TileLinks {
    type Item = &'a mut TileLink;
    type IntoIter = std::slice::IterMut<'a, TileLink>;
    fn into_iter(self) -> Self::IntoIter {
        self.index.take();
        self.map.take();
        self.named_2c.take();
        self.list.iter_mut()
    }
}

impl Clone for TileLinks {
    fn clone(&self) -> Self {
        TileLinks::from(self.list.clone())
    }
}

impl PartialEq for TileLinks {
    fn eq(&self, o: &Self) -> bool {
        self.list == o.list
    }
}

impl Eq for TileLinks {}

impl std::fmt::Debug for TileLinks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.list.fmt(f)
    }
}

/// [`World::game_links`] (run 63 b): the list with an index of the first `slots.+0x18` / `slots.+0x1C` entry of each
/// junction (`at` = [i, 0, 0]), built on the first junction lookup after a change. Every mutable access (`DerefMut`,
/// `&mut` iteration) drops the index; [`GameLinks::junction_set`] keeps it (it changes only a target or appends the
/// first entry of its key). So the lookups answer as the linear `link_obj` / `set_link` of the list would.
/// Compares, clones and prints as the list. `GX_GLINKS_VERIFY=1`: every lookup is checked against the linear search.
#[derive(Default)]
pub struct GameLinks {
    list: Vec<Link>,
    index: std::sync::OnceLock<fast_hash::FastMap<u32, [u32; 2]>>,
}

/// The junction head / tail link fields of the game object (the queue of junction `i`, city slots `+0x18` / `+0x1C`).
pub const JUNCTION_LINK_FIELDS: [&str; 2] = ["slots.+0x18", "slots.+0x1C"];

fn glinks_verify() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("GX_GLINKS_VERIFY").is_ok_and(|v| v == "1"))
}

impl GameLinks {
    fn junction_index(&self) -> &fast_hash::FastMap<u32, [u32; 2]> {
        self.index.get_or_init(|| {
            let mut m = fast_hash::FastMap::<u32, [u32; 2]>::default();
            for (n, l) in self.list.iter().enumerate() {
                let Some(f) = JUNCTION_LINK_FIELDS.iter().position(|&f| f == l.field) else { continue };
                if l.at[1] != 0 || l.at[2] != 0 {
                    continue;
                }
                let e = m.entry(l.at[0]).or_insert([u32::MAX; 2]);
                if e[f] == u32::MAX {
                    e[f] = n as u32;
                }
            }
            m
        })
    }

    /// The position of the first entry `JUNCTION_LINK_FIELDS[tail]` with `at` = [i, 0, 0].
    fn junction_pos(&self, tail: bool, i: u32) -> Option<usize> {
        let r = self.junction_index().get(&i).map(|e| e[usize::from(tail)]).filter(|&n| n != u32::MAX).map(|n| n as usize);
        if glinks_verify() {
            let f = JUNCTION_LINK_FIELDS[usize::from(tail)];
            let lin = self.list.iter().position(|l| l.field == f && l.at == [i, 0, 0]);
            assert_eq!(r, lin, "GX_GLINKS_VERIFY: junction {i} {f}: index {r:?}, list {lin:?}");
        }
        r
    }

    /// `link_obj(list, JUNCTION_LINK_FIELDS[tail], [i, 0, 0])`.
    pub fn junction_get(&self, tail: bool, i: u32) -> Option<ObjId> {
        self.junction_pos(tail, i).and_then(|n| self.list[n].target.obj())
    }

    /// `set_link(list, JUNCTION_LINK_FIELDS[tail], [i, 0, 0], to)`, keeping the index.
    pub fn junction_set(&mut self, tail: bool, i: u32, to: Option<ObjId>) {
        let target = to.map_or(Ref::Null, Ref::To);
        match self.junction_pos(tail, i) {
            Some(n) => self.list[n].target = target,
            None if to.is_some() => {
                let n = self.list.len() as u32;
                self.list.push(Link { field: JUNCTION_LINK_FIELDS[usize::from(tail)], at: [i, 0, 0], target });
                // no entry of this key before: the new one is its first
                if let Some(m) = self.index.get_mut() {
                    m.entry(i).or_insert([u32::MAX; 2])[usize::from(tail)] = n;
                }
            }
            None => {}
        }
    }
}

impl GameLinks {
    /// `Vec::push`, keeping the index (run 82 r): the entries before keep their positions; a junction entry
    /// (`at` = [i, 0, 0]) of a key without one becomes its first, as the linear search would find it.
    pub fn push(&mut self, l: Link) {
        let n = self.list.len() as u32;
        if let Some(m) = self.index.get_mut() {
            if let Some(f) = JUNCTION_LINK_FIELDS.iter().position(|&f| f == l.field).filter(|_| l.at[1] == 0 && l.at[2] == 0) {
                let e = m.entry(l.at[0]).or_insert([u32::MAX; 2]);
                if e[f] == u32::MAX {
                    e[f] = n;
                }
            }
        }
        self.list.push(l);
    }

    /// `Vec::remove`, keeping the index when the removed entry is not a junction entry (run 82 r: the trams' queue
    /// removals dropped it, and its rebuild over the whole list cost about 0.25 ms on a Huge city, 279 times in a
    /// week): the later entries move down by one.
    pub fn remove(&mut self, i: usize) -> Link {
        let l = self.list.remove(i);
        let junction = JUNCTION_LINK_FIELDS.contains(&l.field) && l.at[1] == 0 && l.at[2] == 0;
        if junction {
            self.index.take();
        } else if let Some(m) = self.index.get_mut() {
            for e in m.values_mut() {
                for v in e.iter_mut() {
                    if *v != u32::MAX && *v as usize > i {
                        *v -= 1;
                    }
                }
            }
        }
        l
    }
}

impl From<Vec<Link>> for GameLinks {
    fn from(list: Vec<Link>) -> Self {
        GameLinks { list, index: Default::default() }
    }
}

impl FromIterator<Link> for GameLinks {
    fn from_iter<I: IntoIterator<Item = Link>>(it: I) -> Self {
        GameLinks::from(it.into_iter().collect::<Vec<_>>())
    }
}

impl std::ops::Deref for GameLinks {
    type Target = Vec<Link>;
    fn deref(&self) -> &Vec<Link> {
        &self.list
    }
}

impl std::ops::DerefMut for GameLinks {
    fn deref_mut(&mut self) -> &mut Vec<Link> {
        self.index.take();
        &mut self.list
    }
}

impl<'a> IntoIterator for &'a GameLinks {
    type Item = &'a Link;
    type IntoIter = std::slice::Iter<'a, Link>;
    fn into_iter(self) -> Self::IntoIter {
        self.list.iter()
    }
}

impl<'a> IntoIterator for &'a mut GameLinks {
    type Item = &'a mut Link;
    type IntoIter = std::slice::IterMut<'a, Link>;
    fn into_iter(self) -> Self::IntoIter {
        self.index.take();
        self.list.iter_mut()
    }
}

impl Clone for GameLinks {
    fn clone(&self) -> Self {
        GameLinks::from(self.list.clone())
    }
}

impl PartialEq for GameLinks {
    fn eq(&self, o: &Self) -> bool {
        self.list == o.list
    }
}

impl Eq for GameLinks {}

impl std::fmt::Debug for GameLinks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.list.fmt(f)
    }
}

/// Loose values of the object chunks that are not objects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectChunkValues {
    /// Chunk 6: game `+0x505`: the local player's gang index (decided run 48 b: compared with a person's gang bits
    /// `+0x84 & 0x1F` in 0x4386E0 / 0x438900, passed as the gang to vt `+0x90` in 0x438580).
    pub g_505: u8,
    /// Chunk 6: game `+0x214 + g`: gang g's colour slot (0 red, 1 green, 2 blue, 3 yellow; Fan 4..7 purple,
    /// orange, cyan, white). One byte per gang ([`crate::gang_slots::GangBytes`], run 82 w).
    pub g_214: crate::gang_slots::GangBytes,
    /// Chunk 6: four bytes passed to `0x46C4D0(i, v)`.
    pub per_player: crate::gang_slots::GangBytes,
    /// Chunk 9: option flags (saved games only; bit 0 → game `+0x8C`, bits 1–6 → bytes `+0x92..+0x97`).
    pub option_flags: Option<u32>,
    /// Chunk 14: game `+0x24E6`, the 7 vehicle model templates of 11 bytes (see `formats::save::objects::chunks::Chunk14`).
    pub vehicle_templates: [u8; 0x4D],
    /// Chunk 15: the text records (game list `+0x25F0`).
    pub texts: Vec<TextRecord>,
}

#[derive(Debug, Clone, Default)]
struct Index {
    /// Set when an object was added or retired, or a game list changed since the last [`World::reindex`]: the
    /// game's `0x664E30` scans the live lists on every call, so `by_id` may then name another object than the
    /// original would (run 17). [`World::refresh_index`] rebuilds it.
    stale: bool,
    by_id: id_table::IdTable,
    events_21: id_table::IdTable,
    events_22: id_table::IdTable,
    /// Run 82 t: the crime events, kept for the victim counts of [`World::reindex`] ([`id_table::EventList`]).
    events: id_table::EventList,
}

/// A weekly-report entry with a payload that is not saved (docs/systems/newspaper.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeekNews {
    /// Kind 0x14, 0x439920: a gang (its boss object) went bankrupt.
    Bankrupt(ObjId),
    /// Kind 0x13, 0x439830: the old gang's boss and the successor gang's boss.
    Succession { old: ObjId, heir: ObjId },
}

/// Ids (game `+0x16F4`) the loader's `Train09_ctor` 0x52B230 takes after the counter is read (see
/// [`World::after_game_load`]): the train and its 4 carriages.
pub const LOAD_TRAIN_IDS: u32 = 5;

/// The police station `+0xEE8` tile of the scenario prototype (`Scenarios/Scene1.dat`), which the port's new games of
/// before run 79 j kept ([`World::after_game_load`] repairs it, run 79 m).
pub const PROTOTYPE_STATION: (i16, i16) = (96, 52);

/// A loaded game.
#[derive(Debug, Clone)]
pub struct World {
    /// Saved-game or scenario layout of the source file.
    pub layout: Layout,
    /// Every object, in the order the original loader constructs them (owners before the objects they own).
    /// Run 67 f: writes only through its guarded methods ([`ObjectStore`]: per-object versions).
    pub objects: ObjectStore,
    pub lists: GameLists,
    /// Gangs 0–3.
    pub gangs: Vec<GangSlot>,
    /// The game-object chunks (0–3, 11, 13, 16, 18–21, 23–25): economy (`game.economy`), city map
    /// (`game.city`), settings, last-week report …
    pub game: GameState,
    /// Chunk 4.
    pub names_used: NamesUsed,
    pub values: ObjectChunkValues,
    /// References held by the game object itself (chunk 12 walk steps 6–12): report entries, `+0x1E4`,
    /// `+0x2554`, the city slots, the per-player id lists. Field names: docs/systems/world.md.
    pub game_links: GameLinks,
    /// The building tiles of the map with their references.
    pub tile_links: TileLinks,
    /// The game's random generator: [`World::from_save`] seeds it with chunk 2's stored value; the original's
    /// loader constructors then draw [`crate::load_draws::loader_draws`] numbers, which [`World::after_game_load`]
    /// makes (docs/systems/rng.md "Loading").
    pub rng: GameRng,
    /// The C runtime `rand` (0x76B160, used ~144× in the game, e.g. the jailed-boss ending). Never saved: it
    /// starts at 1 here. Decided run 48 b, not reproducible: the state is per thread and not saved; after a load
    /// it holds what the session left (1 in a fresh process; every portrait build 0x53D690 / 0x53DB80 / 0x53E090
    /// reseeds it with `srand(game +0x16E0 + id)` / `srand(id)`, the network lobby 0x7215B0 with a tick count).
    pub crt: CrtRng,
    /// The people's shot counters (`+0x74` of the officers 0x11 / 0x13, `+0x7B` of 0x19, `+0xC5` of the hoods):
    /// `Shot_frame` 0x6AC6D0 on a firing frame adds 1 ([`World::count_shot`]), the street view's ambient scan takes 1
    /// for each shot sound it starts (it keeps what it took: game::ambient). Not saved (run 50 f6).
    pub shots: std::collections::HashMap<ObjId, u8>,
    /// The rules tables of the install.
    pub tables: Tables,
    /// The tables built from the data files (look, people, sprite tables; docs/systems/world.md "Runtime tables
    /// built from the data files"). `None` after [`World::from_save`]; add them with [`World::with_assets`].
    pub assets: Option<GameAssets>,
    /// Objects removed by the simulation (their slots stay; see `World::remove_object`).
    pub removed: IdSet,
    /// The tiles' entity lists (tile `+0x20`; not saved, rebuilt after a load): `tile_people.rs`.
    pub tile_people: TilePeople,
    /// The tick state's vehicle drive parts while the people tick runs (`tick::vehicle_run::DriveKit`: `run_tick`
    /// lends them for the export step's vt `+0x38` calls); `None` otherwise. Not saved.
    pub drive_kit: Option<crate::tick::vehicle_run::DriveKit>,
    /// Run 61 b: spare people of `tick::people::tick_object` (allocations reused between person ticks). Not saved;
    /// a clone starts empty.
    pub person_pool: crate::tick::people::PersonPool,
    /// Run 73 d: the residents' tick form (experiment).
    pub live: crate::tick::people::LiveTable,
    /// Run 63 b: [`crate::tick::vehicle_run::drive_with`]'s reused buffers. Not saved; a clone starts empty.
    pub drive_spare: crate::tick::vehicle_run::DriveSpare,
    /// Run 65 a: the map of the last [`World::place_map`] (`map::MapCache`). Not saved; a clone starts empty.
    pub map_cache: crate::map::MapCache,
    /// Tile-flag changes queued by code that has no `&mut Map` (new police cars: `police_car.rs`); `run_tick` applies them.
    pub tile_marks: Vec<crate::police_car::TileMark>,
    /// Retired objects whose entry in game list `+0x24` waits for the end of the gang's turn (`actions::retire_later`).
    pub retire_later: Vec<ObjId>,
    /// `+0x15C` of the vehicles (the place `Vehicle_go_to` 0x617010 was given, not saved): kept while `+0x60` bit 6
    /// makes `Vehicle_move` retry `Vehicle_go_to_plan` 0x617090 (run 49 e5); absent = `Pos_ctor`'s (-1, -1, 0x30, 0x30).
    pub vehicle_targets: std::collections::BTreeMap<ObjId, crate::behaviour::Pos>,
    /// Cars that stopped on a kind-2 way-point and let their passengers out (`car_riders::deliver_out` sends them code 6).
    pub riders_out: Vec<ObjId>,
    /// Trucks / cars / trams removed from the World whose tile part of `Vehicle_leave_world` 0x618CD0 (vtable slot `+8`:
    /// slot 0 release, lane counters down, destination marks) has not run on the tick's map yet (`World::remove_object`
    /// queues them, `run_tick` applies them at its start: `tick::vehicle_leave`). Not saved.
    pub vehicle_leaves: Vec<ObjId>,
    /// Vehicles made with the base `Vehicle_ctor` 0x60FCA0 (vtable 0x780780) although they are cars: the FBI's new
    /// cars (`police_car::new_fbi_car`, 0x4F73D0). They get no car facing update (`Car0D_tick` 0x5FA320). Not saved.
    pub bare_vehicles: std::collections::BTreeSet<ObjId>,
    /// Game list `+0x184`: the sound bursts (not saved, empty after a load; made by `tick::squad_enter`).
    pub sound_bursts: Vec<crate::tick::SoundBurst>,
    /// Game lists `+0xA4` (map markers) and `+0x84` (their effect entities): fire / smoke on attacked buildings
    /// (`crate::map_markers`; saved in chunk 19, `game.chunk19` keeps only the type-7 list live).
    pub map_markers: crate::map_markers::Markers,
    /// Game list `+0x2EC4`: the hoods (0x1D) `Hood_die` 0x6F84B0 put there; ticked by the slow half's B17 when their
    /// owner no longer lists them, freed by `Week_end` (not saved; `tick::run`).
    pub dying_hoods: Vec<ObjId>,
    /// The one-shot sounds (`Sound_play_kind` 0x6ABCA0) queued by the ticks (only while [`World::sound_on`]; not
    /// saved): the front end drains them. `tick::sounds`.
    pub sound_events: Vec<crate::tick::sounds::SoundEvent>,
    /// The speeches (`Speech_say` 0x6ABEA0) queued by the ticks (only while [`World::sound_on`]; not saved): the
    /// front end drains them. The CRT draws for the phrase choice happen in the callers either way. `tick::sounds`.
    pub speech_events: Vec<crate::tick::sounds::SpeechEvent>,
    /// `g_sound +0x27DC` (sound system initialised): when set, 0x6ABCA0 draws its CRT `rand` numbers and queues
    /// [`World::sound_events`]. False by default (as the emulator goldens); the front end sets it. Not saved.
    pub sound_on: bool,
    /// Game byte `+0x2EC2`: the game was started from a tutorial (launch mode 6, `App_start_game` 0x72BA90 sets it
    /// after `Game_load_saved`; [`crate::new_game::start_tutorial`]). `Week_end` stops the game in weeks 1 and 2
    /// with it (`game_end::early_stop`), `Organiser_autosave` 0x7041E0 writes nothing, `Game_load_dispatch` 0x7047D0
    /// reloads with the saved-game loader. Not saved (`Game_ctor` / `Game_clear` 0x653560 clear it; a loaded game
    /// has 0).
    pub tutorial: bool,
    /// The low byte of game `+0x210` (the local player's gang pointer) after bug GX9 overwrote it with the breakaway
    /// "slot 4" gang's alive byte (`Gang_succession` 0x6D1410; `crate::player_pointer`); `None` = intact. Not saved:
    /// `Game_load` 0x450F80 sets `+0x210` from the slot again.
    pub player_ptr_low: Option<u8>,
    /// The gangsters / lieutenants whose message stack `+0x158` the running weekly turn frees, collected per gang at
    /// its `Gang_week_update` 0x6CFB30 step ([`crate::fix_refs_people::gangster_msgs_week_owners_of`]); the stacks
    /// themselves are the tick state's (`tick::week_turn::end_week` frees them after the turn). Not saved.
    pub week_msg_owners: Vec<ObjId>,
    /// The projectiles' unsaved byte `+0x2C` ("may damage a building", 0 after a load) by object; the projectiles
    /// themselves are the `Type7219` objects of list `+0x23CC` (`tick::projectile`).
    pub projectile_flags: std::collections::BTreeMap<ObjId, u8>,
    /// The actors' (type 0x0F and every person class) tag byte `+0x51`: the 2-bit owner-gang tags of the seen-list
    /// slots `+0x2C..` (set by `Actor_on_message` 0x5A3C90, shifted by `Actor_drop_dead_links` 0x5A3F10 and
    /// `Actor_week_fix_refs` 0x5A41B0). Not saved: `Actor_load` 0x5A3140 does not read it and the constructor
    /// 0x5A1580 zeroes it, so 0 (absent) after a load. `tick::actor_message`.
    pub actor_tags: std::collections::BTreeMap<ObjId, u8>,
    /// Run 50 b: pool policemen (police `+0x1B8`, child list `type11`) that the area patrols 0x577450 made detectives
    /// (`police_week::area patrols`, the cell entries): the original's retire touches no police list, so each stays in
    /// the pool, not alive, until `police_members_fix` (0x5788D6) of the next `Week_fix_references`. (pool index,
    /// id), ascending; [`crate::police_week::pool_with_stale`] puts them back in place. Not saved (every save runs
    /// the fix first).
    pub police_pool_stale: Vec<(usize, ObjId)>,
    /// The lieutenants' `+0x250` (not saved): the position the last check of their plans
    /// (`Lieutenant_check_plans` 0x4917D0 / `Lieutenant_route_start` 0x499820) left, by lieutenant; written by
    /// `plans::world` after every check. `Gang_ai_meetings` 0x6D6390 groups the lieutenants by it
    /// (`gang_meetings.rs`). Absent: never checked since the load; the original then holds the `Pos_ctor` 0x606340
    /// default (âˆ’1, âˆ’1, 0x30, 0x30) of `Hood1F_ctor` (0x48CB5A `LEA ECX,[ESI+0x250]`), as no loader writes it (run 49
    /// b, `FieldUses.java`: the only writers with displacement 0x250 in lieutenant code are 0x48FF82 and
    /// `Lieutenant_route_start` 0x499820); `gang_meetings::place_of` uses that default.

    pub lieutenant_at: std::collections::BTreeMap<ObjId, crate::behaviour::Pos>,
    /// The lieutenants' unsaved week bytes `+0x17A` (bit 0, [`World::LT_RESCHEDULE`]) and `+0x280` (bit 1,
    /// [`World::LT_ARRESTED`]) by lieutenant: set by `Lieutenant_schedule_cleanup` 0x494D50, `Lieutenant_die`
    /// 0x496FF0, `Hood_die` 0x6F84B0 and `Hood_arrest` 0x6F8F90, read by the plan walk of 0x49B700 (results 4 / 7),
    /// cleared by `Lieutenant_week` 0x48E140 right after that walk; 0 after a load (the ctor zeroes them). `lt_flags.rs`.
    pub lieutenant_week_flags: std::collections::BTreeMap<ObjId, u8>,
    /// The four gangs' message logs (game `+0x24D4`; not saved; `message_log.rs`).
    pub message_log: crate::message_log::MessageLogs,
    /// Report entries of kinds 0x14 / 0x13 made this week (0x439920 / 0x439830): the payload pointers the save does
    /// not keep, in creation order (`news::build` reads them; cleared by `run_week`).
    pub week_news: Vec<WeekNews>,
    /// Gang `+0x838` / `+0x83C` by gang slot (not saved; zeroed by the gang turns): the week's collect / extort
    /// and raid money of the report virtuals (`tick::order_report`).
    pub gang_week_takings: [[i32; 2]; crate::gang_slots::MAX_GANGS],
    /// Gang `+0x834` by gang slot (not saved; zeroed by the gang turns): the crimes of the week (`Hood_commit_crime`
    /// 0x4DB700, types 0x15 / 0x17..0x1C); `History_week` 0x43B370 copies it to the history row `+0x10`.
    pub gang_week_crimes: [i32; crate::gang_slots::MAX_GANGS],
    /// Fan edition: the difficulty of each gang slot (`gang_difficulty`; 0..=3 or `gang_difficulty::FOLLOW`, slots
    /// past the end follow game `+0x25BD`). Empty in the Legacy edition; saved in the Fan block.
    pub gang_difficulty: Vec<u8>,
    /// Intel record `+0x00` of gang slot i on gang slot g (gang i `+0x5A4 + 0x94·g`, not saved; 56 from the record
    /// constructor 0x6DEC60): the attack node `GangIntel_income_type` 0x6DF4C0 sets in `Gang_week_update` for every
    /// g other than i (`gang_week_update::intel_week`). Read by Attack Enemy (26).
    pub gang_intel_node: [[u32; crate::gang_slots::MAX_GANGS]; crate::gang_slots::MAX_GANGS],
    /// The blocks' trouble counters `+0x76` and heat map `+0x74` by block index (not saved, 0 after a load:
    /// `trouble.rs`).
    pub block_trouble: Vec<crate::trouble::BlockTrouble>,
    /// Global 0x79D59C: the next order serial (`ReportObject_ctor` 0x566900(0, 1) writes it to `+0`/`+2` and
    /// post-increments it). Not saved by itself: every saved order head / report object holds it and each load
    /// overwrites it, so after a load it is the last loaded value ([`crate::tick::run::last_order_id`]).
    pub order_serial: i16,
    /// Global 0x7BFC4C: the next crime-event id (`CrimeEvent_ctor` 0x722D80 / `CrimeEvent_new` 0x722DF0 write it to
    /// `+8` and post-increment it). Not saved: `Game_ctor` 0x650EE0 zeroes it and the loaders (`Type21_load`
    /// 0x56E770, `Type22_load` 0x4F4DD0, scenario 0x44D4F0 / 0x4467F0) build every saved event with 0x722D80 before
    /// its saved id overwrites `+8`, so after a load it is the number of loaded events (Week 25.011: 0x158, while
    /// the largest saved id is 0x239: new ids can repeat old ones, as in the original).
    pub event_counter: u32,
    /// The informers' (type 0x24) `+0x9C[g]` (g = gang slot 0..4): how many hoods of gang g they can tell about, as
    /// 0x6317B0 last wrote it. Not saved: the constructor 0x630B30 zeroes it, and only the organiser's informer list
    /// 0x751230 (the player's slot) fills it, so absent = zeros after a load. Read by Obtain Info's informer branch
    /// (`Informer_knows` 0x631F10, `gang_ai_handlers7::informer_offers`); `informer::store_knowledge` writes it.
    pub informer_knows: std::collections::BTreeMap<ObjId, [i32; 5]>,
    /// Run 82 z: the packed per-gang bits of gangs 4..7 (`crate::gang_bits`; empty in a game of up to four gangs).
    pub wide_bits: crate::gang_bits::WideBits,
    /// Run 82 z: the Fan "Hold the city" options and runs (`crate::hold_city`; off by default).
    pub hold_city: crate::hold_city::HoldCity,
    /// Run 82 am (Fan, more than four gangs): the local message log's filters of colour slots 4..7 (bit c − 4;
    /// `crate::message_log::fan_filter`). 0 in every game of up to four gangs. Saved as a Fan block record.
    pub fan_log_filters: u8,
    /// Run 82 ah: the Fan "Gang merger" option and its pending offer (`crate::gang_merger`; off by default).
    pub gang_merger: crate::gang_merger::GangMerger,
    /// The captive records' `+0x58` (not saved: the constructor 0x4A69F0 zeroes it and the loader 0x4A7080 does
    /// not read it): set by `Captive_talk` 0x4A7A10 when it runs its test, cleared by `Captive_week` 0x4A79C0.
    /// Kept as the victims of the records of each captor gang object whose `+0x58` is 1 (absent = 0, as after a
    /// load). The Prisoners report's Assault (0x4A7D00) runs the talk test only on a record with `+0x58` = 0
    /// (`captive_week`, run 35 N).
    pub captive_talked: std::collections::BTreeMap<ObjId, std::collections::BTreeSet<ObjId>>,
    index: Index,
}

fn opt_ref(v: Option<u32>, lookup: Lookup) -> Ref {
    match v {
        Some(id) => Ref::Unresolved { id, lookup },
        None => Ref::Null,
    }
}

impl World {
    /// `Shot_frame` 0x6AC6D0 found a firing frame: the person's shot counter goes up ([`World::shots`]).
    pub fn count_shot(&mut self, id: ObjId) {
        let c = self.shots.entry(id).or_insert(0);
        *c = c.wrapping_add(1);
    }

    /// Builds the world from a parsed save (consumed) and the tables.
    pub fn from_save(save: Save, tables: Tables) -> World {
        use formats::save::refs::ReportRefs;
        let Save { names_used, game, objects, refs, raw: _ } = save;
        let Objects { chunk5, chunk6, chunk7, chunk8, chunk9, chunk10, chunk14, chunk15, chunk22, more_gangs } = objects;
        let mut b = build::Builder::default();
        let mut lists = GameLists::default();

        // Chunk 5.
        for (k, r) in chunk5.residents.into_iter().enumerate() {
            let rr = refs.residents.get(k);
            lists.residents.push(match r {
                Resident::Civilian(p) => b.civ(Class::Civilian, ObjData::Civilian(p), rr, None),
                Resident::T18(p) => b.civ(Class::T18, ObjData::T18(p), rr, None),
            });
        }
        for (k, p) in chunk5.t24.into_iter().enumerate() {
            lists.t24.push(b.civ(Class::T24, ObjData::T24(Box::new(p)), refs.t24.get(k), None));
        }
        lists.junctions = chunk5.junctions.into_iter().map(|j| b.junction(j)).collect();
        for (k, p) in chunk5.t23.into_iter().enumerate() {
            lists.t23.push(b.t23(p, refs.t23.get(k), None));
        }
        for (k, p) in chunk5.hoods.into_iter().enumerate() {
            lists.hoods.push(b.hood(p, refs.hoods.get(k), None));
        }
        for (k, h) in chunk5.mixed_a.into_iter().enumerate() {
            lists.mixed_a.push(b.any_hood(h.0, refs.mixed_a.get(k), None));
        }
        for (k, h) in chunk5.mixed_b.0.unwrap_or_default().into_iter().enumerate() {
            lists.mixed_b.push(b.any_hood(h.0, refs.mixed_b.get(k), None));
        }
        for (k, t) in chunk5.t7219.into_iter().enumerate() {
            lists.t7219.push(b.t7219(t, refs.t7219.get(k).copied()));
        }
        for (k, a) in chunk5.actors.into_iter().enumerate() {
            lists.actors.push(b.actor(a, refs.actors.get(k), None));
        }
        lists.t20 = chunk5.t20.map(|p| b.t20(p, refs.t20.as_ref(), None));

        // Chunk 22.
        for (k, p) in chunk22.t15.into_iter().enumerate() {
            lists.t15.push(b.civ(Class::T15, ObjData::T15(Box::new(p)), refs.t15.get(k), None));
        }
        for (k, p) in chunk22.t16.into_iter().enumerate() {
            lists.t16.push(b.civ(Class::T16, ObjData::T16(Box::new(p)), refs.t16.get(k), None));
        }

        // Chunk 15.
        let obj_refs: HashMap<u32, &formats::save::refs::ObjectRefs> = refs.objects.iter().map(|(i, r)| (*i, r)).collect();
        for (k, o) in chunk15.objects.into_iter().enumerate() {
            lists.objects.push(b.object(o, obj_refs.get(&(k as u32)).copied()));
        }

        // Chunks 6–9: the gangs and their statistics blocks.
        let mut gangs = Vec::new();
        for (i, (g, st)) in [(chunk6.gang, chunk6.stats), (chunk7.gang, chunk7.stats)]
        .into_iter()
        // a Fan game of 2..3 gangs has no gang 2 / 3 (run 82 ab)
        .chain(chunk8.into_iter().chain(chunk9.gang3).map(|m| (m.gang, m.stats)))
        .chain(more_gangs.into_iter().map(|m| (m.gang, m.stats)))
        .enumerate()
        {
            let r = refs.gangs.get(i);
            let (boss, tiles) = b.gang(g, r.map(|r| &r.0), None);
            let deliveries = st
                .deliveries
                .into_iter()
                .enumerate()
                .map(|(k, h)| Delivery {
                    vehicle: b.road_vehicle(h.vehicle, r.and_then(|r| r.1.deliveries.get(k)), None),
                    bits_4: h.bits_4,
                    f_8: h.f_8,
                    f_9: h.f_9,
                    f_a: h.f_a,
                    f_b: h.f_b,
                    f_c: h.f_c,
                })
                .collect();
            let stats_88 = opt_ref(r.and_then(|r| r.1.f_88), Lookup::ById);
            gangs.push(GangSlot { boss, tiles, stats: st.values.0, deliveries, stats_88 });
        }

        // Chunk 10.
        lists.t22 = chunk10.t22.map(|p| b.t22(p, refs.t22.as_ref(), None));
        lists.t21 = chunk10.t21.map(|p| b.t21(p, refs.t21.as_ref(), None));

        // Chunk 14.
        lists.train = b.train(chunk14.train, Some(&refs.train), None);
        for (k, x) in chunk14.trams.into_iter().enumerate() {
            lists.trams.push(b.vehicle(Class::Tram, ObjData::Tram(Box::new(x)), refs.trams.get(k), None));
        }
        for (k, x) in chunk14.trucks.into_iter().enumerate() {
            lists.trucks.push(b.vehicle(Class::Truck, ObjData::Truck(Box::new(x)), refs.trucks.get(k), None));
        }
        for (k, x) in chunk14.cars.into_iter().enumerate() {
            lists.cars.push(b.vehicle(Class::Car, ObjData::Car(Box::new(x)), refs.cars.get(k), None));
        }

        // References of the game object itself.
        let mut game_links = Vec::new();
        let mut push = |field: &'static str, at: [u32; 3], target: Ref| game_links.push(Link { field, at, target });
        for (k, r) in refs.report.iter().enumerate() {
            let k = k as u32;
            match *r {
                ReportRefs::Object(v) => push("report.object", [k, 0, 0], opt_ref(v, Lookup::ById)),
                ReportRefs::Id(v) => push("report.+8", [k, 0, 0], opt_ref(Some(v), Lookup::ById)),
                ReportRefs::Kind9(v) => push("report.kind9", [k, 0, 0], opt_ref(Some(v), Lookup::AnyEvent)),
                ReportRefs::Pair(a, c) => {
                    push("report.pair", [k, 0, 0], opt_ref(Some(a), Lookup::ById));
                    push("report.pair", [k, 1, 0], opt_ref(Some(c), Lookup::ById));
                }
                ReportRefs::None => {}
            }
        }
        for (k, &v) in refs.g_1e4.iter().enumerate() {
            push("g_1e4", [k as u32, 0, 0], opt_ref(Some(v), Lookup::ById));
        }
        for (k, &v) in refs.g_2554.iter().enumerate() {
            push("g_2554", [k as u32, 0, 0], opt_ref(v, Lookup::ById));
        }
        for &(slot, a, c) in &refs.slots {
            push("slots.+0x18", [slot as u32, 0, 0], opt_ref(a, Lookup::ById));
            push("slots.+0x1C", [slot as u32, 0, 0], opt_ref(c, Lookup::ById));
        }
        for (p, l4) in refs.players.iter().enumerate() {
            for (li, l) in l4.iter().enumerate() {
                for (k, &v) in l.iter().enumerate() {
                    push("players", [p as u32, li as u32, k as u32], opt_ref(Some(v), Lookup::ById));
                }
            }
        }
        let tile_links = refs
            .tiles
            .iter()
            .map(|t| TileLink { block: t.block, tile: t.tile, f_2c: opt_ref(t.f_2c, Lookup::ById), f_30: opt_ref(t.f_30, Lookup::ById) })
            .collect();

        let values = ObjectChunkValues {
            g_505: chunk6.g_505,
            g_214: chunk6.g_214,
            per_player: chunk6.per_player,
            option_flags: chunk9.flags.0,
            vehicle_templates: chunk14.templates,
            texts: chunk15.texts,
        };
        let map_markers = crate::map_markers::Markers::from_saved(&game.chunk19);
        let mut w = World {
            layout: game.layout,
            objects: b.into_objects().into(),
            lists,
            gangs,
            rng: GameRng::after_load(game.city.seed),
            game,
            names_used,
            values,
            game_links: game_links.into(),
            tile_links,
            crt: CrtRng::default(),
            shots: Default::default(),
            drive_kit: None,
            person_pool: Default::default(),
            live: Default::default(),
            drive_spare: Default::default(),
            map_cache: Default::default(),
            tables,
            assets: None,
            removed: Default::default(),
            tile_people: TilePeople::default(),
            tile_marks: Vec::new(),
            retire_later: Vec::new(),
            vehicle_targets: Default::default(),
            riders_out: Vec::new(),
            vehicle_leaves: Vec::new(),
            bare_vehicles: Default::default(),
            sound_bursts: Vec::new(),
            map_markers: map_markers,
            dying_hoods: Vec::new(),
            sound_events: Vec::new(),
            speech_events: Vec::new(),
            sound_on: false,
            tutorial: false,
            player_ptr_low: None,
            week_msg_owners: Vec::new(),
            projectile_flags: Default::default(),
            actor_tags: Default::default(),
            police_pool_stale: Vec::new(),
            lieutenant_at: Default::default(),
            lieutenant_week_flags: Default::default(),
            message_log: Default::default(),
            week_news: Vec::new(),
            gang_week_takings: [[0; 2]; crate::gang_slots::MAX_GANGS],
            gang_week_crimes: [0; crate::gang_slots::MAX_GANGS],
            gang_difficulty: Vec::new(),
            gang_intel_node: [[56; crate::gang_slots::MAX_GANGS]; crate::gang_slots::MAX_GANGS],
            block_trouble: Vec::new(),
            order_serial: 0,
            event_counter: 0,
            informer_knows: Default::default(),
            wide_bits: Default::default(),
            hold_city: Default::default(),
            fan_log_filters: 0,
            gang_merger: Default::default(),
            captive_talked: Default::default(),
            index: Index::default(),
        };
        w.resolve_all();
        w.build_tile_people();
        w.order_serial = crate::tick::run::last_order_id(&w);
        w.event_counter = w.objects.iter().filter(|o| matches!(o.data, ObjData::CrimeEvent(_))).count() as u32;
        w
    }

    /// What the original's loading of a save does on top of the decoded file ([`World::from_save`] stays a pure
    /// decode, so a loaded world writes the same bytes back): `Game_load_saved` 0x657D90 reads the id counter
    /// `+0x16F4` in chunk 2, then its chunk-14 object case 9 builds the train with `Train09_ctor` 0x52B230, whose
    /// `Train09_reenter(1)` 0x52B680 takes 1 id for the train and 1 per carriage (4 x 0x725D60) before the saved
    /// fields overwrite theirs: the live counter is the saved one + [`LOAD_TRAIN_IDS`] (emulator run19 "build",
    /// Week 25.011: 0x1E60 in the file, 0x1E65 after load; a save written afterwards keeps the + 5).
    /// The loader's constructors also draw random numbers after its `srand(stored value)`: the generator is advanced
    /// by [`crate::load_draws::loader_draws`] (run 34 R; equals the emulated loader on every tested file, so a load
    /// reaches the "loader seed" the emulator goldens start from).
    ///
    /// Each tile's sub-objects (street furniture, rubble: the tile list `+0x20` entries of type < 4) come back in
    /// reverse file order: `Tile_read` 0x61F530 puts every one it reads at the head of the list (slot `+0x30`), and
    /// `Tile_write` 0x61F690 writes the list head first, so the original reverses them on every load and save (run 34
    /// AA, emulated writer on `Week 25.011`). `TileBase::subs` holds the in-memory order (head first), as the new
    /// city and the rubble piles ([`crate::damage_looks::add_rubble`]) do.
    pub fn after_game_load(mut self) -> World {
        self.repair_police_station();
        // run 82 ae: a Fan large city saved before FL1 / FL2 (no effect on any other city)
        self.heal_large_city();
        self.after_game_load_exact()
    }

    /// [`World::after_game_load`] without the run 79 m station repair: what the original's loader does to a file
    /// whose station `+0xEE8` is not the police HQ. Only for the emulator goldens recorded by running the original on
    /// saves the port wrote with the wrong station (`run34_newcity_week`).
    pub fn after_game_load_exact(mut self) -> World {
        self.game.city.g_16f4 = self.game.city.g_16f4.wrapping_add(LOAD_TRAIN_IDS);
        for b in &mut self.game.city.blocks {
            for t in &mut b.tiles {
                t.base.subs.reverse();
                // Tile_read also sets each sub's x / y (+4 / +6, u16) to the tile's own position bytes +4 / +5
                for s in &mut t.base.subs {
                    (s.pos.a, s.pos.b) = (u16::from(t.base.b_4), u16::from(t.base.b_5));
                }
            }
        }
        // run 35 B2: the lieutenant's schedule slots (`+0x248`) come back from the loader with their current plan
        // `+8` empty (emulator: busy week 1, lieutenant 0x1864 right after the load: `+8` = 0 in every slot while the
        // file holds the plan ids); `Lieutenant_reschedule` 0x496310 and its cleanup 0x494D50 read it before they set it
        // run 55 c: `Hood1F_load` 0x497A30 reads each hour as an optional id into an array the slot ctor 0x49CCF0
        // zeroed (an empty hour stays 0), then swaps every hour equal to the id `+0x68` of a loaded week copy
        // (`+0x258`, `plans_b`) for that copy and zeroes the hours no copy matched: an empty hour comes back as the
        // week copy with id 0 when there is one, a stale id as empty (emulator, Scene1 week 2 `w1m` right after the
        // load: lieutenant 0x3F49's empty hours 21..23 hold his plan 0, which he took up at tick 3122). Only the
        // saved-game loader; the scenario loader 0x44AFB0 is another function.
        let saved = matches!(self.layout, Layout::Saved);
        for o in &mut self.objects {
            if let ObjData::T1F(l) = &mut o.data {
                let ids: Vec<u32> = l.plans_b.iter().map(|p| p.f_68).collect();
                for s in &mut l.slots {
                    s.f_08 = None;
                    if saved {
                        for h in s.hours.iter_mut() {
                            let id = h.unwrap_or(0);
                            *h = ids.contains(&id).then_some(id);
                        }
                    }
                }
            }
        }
        // run 37 b2: the police's 80 patrol grid lists (`+0x190 + 0x20·i`) are read by 0x571D90 with
        // `Game_object_by_id` 0x664E30 and the unique append 0x435B60: an id the lookup does not find is skipped and
        // an object already in the list is not added again. A save can hold the same id twice in one list (a
        // patrol set up from the pool's copy of a dismissed patrol keeps its id, so the list held two objects with
        // that id when it was written); after the load the list has it once (emulator, Week 25.011 chain week 34:
        // cell (6, 3) `112f 116b 112f` in the file, 2 entries at `Police_allocate_patrols` 0x577450).
        // run 38 b: the same holds for the id list at element `+8` of each record of the 24 item lists
        // (`+0xB90 + 0x20·i`): 0x571D90 (5 lists inline) and `Type21Item_load_refs` 0x579F20 (the other 19) add them
        // with `Game_object_by_id` and the same unique append (thunk 0x403661), so a record names an officer once.
        for o in &mut self.objects {
            if matches!(o.data, ObjData::T21(_)) {
                unique_id_lists(&mut o.links, "grid", 1);
                unique_id_lists(&mut o.links, "items.+8", 2);
            }
        }
        if saved {
            self.resolve_saved_tree_cases();
        }
        self.gang_tile_lists_load();
        // The scenario loader's street clean-up (`Game_load` 0x450F80): after the city chunk and its subs are read, the
        // lot-kind switch at 0x456340 clears the street furniture on the edges of a rectangle of blocks and removes the
        // 38 / 39 / 40 subs on its inner lines (docs/newgame-compare.md 7c). The saved-game loader 0x657D90 does not
        // run it; a scenario's start does (Scene 8 / 9 equal the emulator's start saves with it).
        if self.layout == Layout::Scenario {
            scenario_street_cleanup(&mut self.game.city.blocks, self.game.city.blocks_w);
            // The scenario loader also gives each chunk-5 resident (type 0x18, the priests) its own position as its
            // site `+0x70`: the emulated MP Scene5 load has `pos_70 == pos` for all four (the file holds one stale
            // (3, 2)); the class init and `new_city::populate::place_person18` set it that way at creation. The
            // saved-game loader leaves the file's value (the port's saved-game rows are field-equal without this).
            let residents = self.lists.residents.clone();
            for id in residents {
                if let ObjData::T18(p) = &mut self.objects.at_mut(id).data {
                    let pos = p.base.base.base.base.pos.clone();
                    p.pos_70 = pos;
                }
            }
        }
        for _ in 0..crate::load_draws::loader_draws(&self) {
            self.rng.next();
        }
        self
    }

    /// run 79 m: repair of a port bug's leftovers (run 79 j). `0x56D040` makes the police station `+0xEE8` the police
    /// HQ Pos game `+0x23F0` in every new game and no action ever moves one without the other: all 600 original-written
    /// files (Scenes, Tutorials, Saved Games, emulator runs) have them equal. Saves the port wrote from a new game before
    /// the fix kept the scenario prototype's tile (Scene1: (96, 52)), so the police cars, prisoners and new policemen
    /// were placed far from the HQ. A different tile is set to the HQ tile (sub-tile 0x30 / 0x30 as `place_police`);
    /// cars already parked elsewhere stay and move by the original rules. Original files are equal: unchanged.
    /// Run 79 n: only a station on that prototype tile (96, 52) is repaired, so the load stays the original's on any
    /// other file the original could play with a station away from the HQ (none is known; the map editor moves
    /// neither, the original game has no editor).
    fn repair_police_station(&mut self) {
        if let Some(hq) = self.game.city.recs_23f0.first().copied().filter(|r| (r.a as i16) >= 0 && (r.b as i16) >= 0) {
            for o in &mut self.objects {
                if let ObjData::T21(p) = &mut o.data {
                    if (p.pos.x, p.pos.y) == PROTOTYPE_STATION && (p.pos.x, p.pos.y) != (hq.a as i16, hq.b as i16) {
                        p.pos = formats::save::objects::Pos { x: hq.a as i16, y: hq.b as i16, f_4: 0x30, f_5: 0x30 };
                    }
                }
            }
        }
    }

    /// `Gang_load_refs` 0x6CF120 keeps of each saved tile list only the tiles whose kind (virtual `+0x20` of
    /// `Map_tile_at` 0x664D50 at the saved position) fits the list: `+0x1DC` and `+0x21C` kinds 3 / 9, `+0x1FC`
    /// kind 2, `+0x23C` kind 6, `+0x25C` kind 7, each added once (0x1DC inline unique append; 0x434C60 / 0x434F60 /
    /// 0x435260 / 0x435560). Run 45 S: sds.02 week 183, gang 0's `+0x21C` held two kind-1 tiles ((87,81), (92,86))
    /// in the port's file the original drops at the load (989 entries at `Gang_succession`'s sort, port 991).
    fn gang_tile_lists_load(&mut self) {
        let kind_at = |w: &World, p: [u16; 2]| -> Option<u8> {
            let (x, y) = ((p[0] as i16), (p[1] as i16));
            if !w.tile_exists(x, y) {
                return None;
            }
            let bw = w.game.city.blocks_w as usize;
            let (x, y) = (usize::from(p[0]), usize::from(p[1]));
            let (bi, k) = ((y / 5) * bw + x / 5, (y % 5) * 5 + x % 5);
            w.game.city.blocks.get(bi).and_then(|b| b.tiles.get(k)).map(|t| t.base.b_7)
        };
        let keep = |w: &World, l: &[[u16; 2]], ok: &dyn Fn(u8) -> bool| -> Vec<[u16; 2]> {
            let mut out: Vec<[u16; 2]> = Vec::with_capacity(l.len());
            for &p in l {
                if kind_at(w, p).is_some_and(ok) && !out.contains(&p) {
                    out.push(p);
                }
            }
            out
        };
        for gi in 0..self.gangs.len() {
            let t = &self.gangs[gi].tiles;
            let new = crate::world::GangTiles {
                tiles_1dc: keep(self, &t.tiles_1dc, &|k| k == 3 || k == 9),
                tiles_1fc: keep(self, &t.tiles_1fc, &|k| k == 2),
                tiles_21c: keep(self, &t.tiles_21c, &|k| k == 3 || k == 9),
                tiles_23c: keep(self, &t.tiles_23c, &|k| k == 6),
                tiles_25c: keep(self, &t.tiles_25c, &|k| k == 7),
            };
            self.gangs[gi].tiles = new;
        }
    }

    pub fn obj(&self, id: ObjId) -> &Object {
        &self.objects[id.index()]
    }

    /// The object to change (run 58 d: marked for the next [`World::sync_all_tiles`]).
    pub fn obj_mut(&mut self, id: ObjId) -> &mut Object {
        self.tile_people.dirty.mark_obj(id);
        self.objects.at_mut(id)
    }

    /// Run 82 an: the object to change in a way that keeps everything the tile sync reads of it (its tile x, y,
    /// entity kind and life state: [`World::wanted_tile`]); its version moves as with [`World::obj_mut`], but it is not
    /// marked for the next [`World::sync_all_tiles`]. A sync after such a write finds the object listed where it
    /// belongs (it was when it was last synced, and nothing the sync reads changed), so leaving the mark out changes
    /// nothing; `GX_SYNC_VERIFY=1` checks that with a full sync pass after every tick's sync. Used for the business
    /// owners' tick counters (`Actor_tick`, about 5 000 per tick on a Huge city, each a sync check before).
    #[inline]
    pub fn obj_mut_tile_kept(&mut self, id: ObjId) -> &mut Object {
        self.objects.at_mut(id)
    }

    /// The gang object of player `i` (0–3).
    /// The accountant's +0xAC or lawyer's +0xEC. Staff normally own the vehicle, but an escort
    /// can give them a reference to the officer's vehicle without moving it from the squad.
    pub fn staff_vehicle(&self, id: ObjId) -> Option<ObjId> {
        let staff = self.obj(id);
        staff.link("staff.escort_vehicle").and_then(Ref::obj)
            .or_else(|| staff.child_list("vehicle").first().copied())
            .filter(|&car| !self.is_removed(car))
    }

    pub fn set_staff_escort_vehicle(&mut self, staff: ObjId, car: Option<ObjId>) {
        // The write replaces the old pointer even if the escorter has no vehicle. This is
        // usually already clear because the arrest puts the staff vehicle on the retired list.
        if let Some(&old) = self.obj(staff).child_list("vehicle").first() {
            crate::actions::detach(self, old);
        }
        let links = &mut self.obj_mut(staff).links;
        links.retain(|l| l.field != "staff.escort_vehicle");
        if let Some(car) = car {
            links.push(Link { field: "staff.escort_vehicle", at: [0; 3], target: Ref::To(car) });
        }
    }

    pub fn gang(&self, i: usize) -> &Object {
        self.obj(self.gangs[i].boss)
    }

    /// The week counter (game `+0x2594`, incremented by `Week_end`). 0-based: decided run 48 b, the screens show
    /// it + 1 (a week line, with an "of N" form in 0x51FA90 and 0x5EE370); the week-ended box (0x43DDB0) prints it as
    /// it is.
    pub fn week(&self) -> u32 {
        self.game.city.g_2594
    }

    /// Every reference of the world: (owning object or `None` for the game / map tiles / gang stats, link).
    pub fn all_refs(&self) -> impl Iterator<Item = (Option<ObjId>, Ref)> + '_ {
        let objs = self.objects.iter().enumerate().flat_map(|(i, o)| o.links.iter().map(move |l| (Some(ObjId(i as u32)), l.target)));
        let game = self.game_links.iter().map(|l| (None, l.target));
        let tiles = self.tile_links.iter().flat_map(|t| [(None, t.f_2c), (None, t.f_30)]);
        let stats = self.gangs.iter().map(|g| (None, g.stats_88));
        objs.chain(game).chain(tiles).chain(stats)
    }

    // ---- adapters for the existing sim modules ----

    /// The per-business fields of the weekly capacity drift (`crate::economy`), in record order.
    pub fn capacity_drift_records(&self) -> Vec<CapacityDrift> {
        self.game
            .economy
            .businesses
            .iter()
            .map(|b| CapacityDrift {
                trend: b.b_53[0] as i8,
                last: b.b_53[1] as i8,
                capacity: b.i_58[0] as i32,
                capacity_min: b.i_58[1] as i32,
                capacity_max: b.i_58[2] as i32,
            })
            .collect()
    }

    /// Writes [`World::capacity_drift_records`] back (only trend, last and capacity change).
    pub fn set_capacity_drift_records(&mut self, recs: &[CapacityDrift]) {
        for (b, r) in self.game.economy.businesses.iter_mut().zip(recs) {
            b.b_53 = [r.trend as u8, r.last as u8];
            b.i_58[0] = r.capacity as u32;
        }
    }

    /// `Economy_week_drift` 0x46EE80 on this world (`crate::economy::weekly_drift_all` with the economy's group
    /// slots and the world's random generator).
    pub fn economy_week_drift(&mut self) {
        let e = &self.game.economy;
        let first = e.group_first.map(|v| v as i32);
        let count = e.group_counts.map(|v| v as i32);
        let mut recs = self.capacity_drift_records();
        crate::economy::weekly_drift_all(&mut recs, &first, &count, &mut self.rng);
        self.set_capacity_drift_records(&recs);
    }
}

/// The links `field` of one object hold id lists keyed by `at[..key]` with the position at `at[key]`: keep each
/// list's first occurrence of an object (order kept), drop unresolved ids and renumber the positions, as a load with
/// `Game_object_by_id` + the unique append 0x435B60 builds them.
fn unique_id_lists(links: &mut Vec<Link>, field: &'static str, key: usize) {
    if !links.iter().any(|l| l.field == field) {
        return;
    }
    let mut all: Vec<Link> = links.iter().filter(|l| l.field == field).cloned().collect();
    links.retain(|l| l.field != field);
    all.sort_by_key(|l| l.at);
    let mut kept: Vec<([u32; 3], ObjId)> = Vec::new();
    for l in all {
        if let Ref::To(t) = l.target {
            let mut k = [0u32; 3];
            k[..key].copy_from_slice(&l.at[..key]);
            if !kept.contains(&(k, t)) {
                kept.push((k, t));
            }
        }
    }
    let mut j = 0u32;
    let mut prev = None;
    for (mut k, t) in kept {
        if prev != Some(k) {
            (prev, j) = (Some(k), 0);
        }
        k[key] = j;
        links.push(Link { field, at: k, target: Ref::To(t) });
        j += 1;
    }
}

/// The scenario loader's street clean-up (`Game_load` 0x450F80, the switch at 0x456340 on the block's lot kind
/// `+0x64` `v_64`): three cases walk a rectangle of blocks and (a) clear the tile sub-objects of its edge tiles
/// (`FUN_00711060` walks the tile's list `+0x20` and frees every node with `+0x0A < 4`, then zeroes the head) and
/// (b) remove the `+0xC` 0x26 / 0x27 / 0x28 sub-objects (38 / 39 / 40) of its inner lines (`Tile_remove_entity`
/// 0x61EEF0, thunk 0x40121c, then the sub's `vt[0]`). Every step needs the tile's byte `+7` to be 0 (the tile
/// virtual `+0x20` is a thunk to 0x61F7C0 = `byte tile+7`). This is what drops 253 / 365 saved sub records of
/// Scenario 8 / 9 (docs/newgame-compare.md 7c); with it both scenarios' start saves are equal to the emulator's in
/// the tile subs (0 extras, 0 missing). Returns `(cleared subs, removed subs)`.
///
/// The loader walks tile coordinates `bx*5+k` / `by*5+k` of the 5 x 5 tile blocks (`Tile_at` 0x664D50), for
/// `bx < 0x28`, `by < 0x20`. The cases (the searches run over the block array, 40 pointers per row, 0xA0 = one row
/// per column step):
/// - lot kind 0x1C (case 0, 0x456398): `fx` = the first block at `x >= bx` in the row with kind 0x1B; `fy` = the
///   first block at `y >= by` in `fx`'s column with kind 0x1E. Clear `(x, by*5+1)` and `(x, fy*5+3)` for
///   `x` in `bx*5+1 ..= fx*5+3`, and `(bx*5+1, y)` / `(fx*5+3, y)` for `y` in `by*5+1 ..= fy*5+3`. Remove
///   `(x, by*5+2)` and `(x, fy*5+2)` for `x` in `bx*5+2 ..= fx*5+2`, and `(bx*5+2, y)` / `(fx*5+2, y)` for `y` in
///   `by*5+2 ..= fy*5+2`.
/// - lot kind 0x3E (case 1, 0x456738): `fx` = the first block at `x >= bx` in the row with kind 0x3F (a 0x46 stops
///   the search but only a 0x3F proceeds); one block tall. Clear `(x, by*5+1)` / `(x, by*5+3)` for `x` in
///   `bx*5+1 ..= fx*5+3` and `(bx*5+1, y)` / `(fx*5+3, y)` for `y` in `by*5+1 ..= by*5+3`. Remove `(x, by*5+2)` for
///   `x` in `bx*5+2 ..= fx*5+2`.
/// - lot kind 0x40 (case 2, 0x4568FA): `fy` = the first block at `y >= by` in the column with kind 0x41 (a 0x44
///   stops the search but only a 0x41 proceeds); one block wide. Clear `(x, by*5+1)` / `(x, fy*5+3)` for `x` in
///   `bx*5+1 ..= bx*5+3` and `(bx*5+1, y)` / `(bx*5+3, y)` for `y` in `by*5+1 ..= fy*5+3`. Remove `(bx*5+2, y)` for
///   `y` in `by*5+2 ..= fy*5+2`. 0x45 shares the case label but the branch's own `CMP EDX,0x40` leaves it inert.
pub fn scenario_street_cleanup(blocks: &mut city::Blocks, blocks_w: u32) -> (u32, u32) {
    let bw = blocks_w as i32;
    if bw <= 0 || blocks.len() < blocks_w as usize {
        return (0, 0);
    }
    let bh = blocks.len() as i32 / bw;
    let kind = |blocks: &city::Blocks, x: i32, y: i32| -> Option<u32> {
        if x < 0 || y < 0 || x >= bw || y >= bh {
            return None;
        }
        blocks.get((y * bw + x) as usize).map(|b| b.v_64)
    };
    let (cols, rows) = (bw.min(0x28), bh.min(0x20));
    let mut clear: Vec<(i32, i32)> = Vec::new();
    let mut remove: Vec<(i32, i32)> = Vec::new();
    for by in 0..rows {
        for bx in 0..cols {
            match kind(blocks, bx, by) {
                Some(0x1C) => {
                    let Some(fx) = (bx..0x28).find(|&x| kind(blocks, x, by) == Some(0x1B)) else { continue };
                    let Some(fy) = (by..0x20).find(|&y| kind(blocks, fx, y) == Some(0x1E)) else { continue };
                    for x in bx * 5 + 1..=fx * 5 + 3 {
                        clear.push((x, by * 5 + 1));
                        clear.push((x, fy * 5 + 3));
                    }
                    for y in by * 5 + 1..=fy * 5 + 3 {
                        clear.push((bx * 5 + 1, y));
                        clear.push((fx * 5 + 3, y));
                    }
                    for x in bx * 5 + 2..=fx * 5 + 2 {
                        remove.push((x, by * 5 + 2));
                        remove.push((x, fy * 5 + 2));
                    }
                    for y in by * 5 + 2..=fy * 5 + 2 {
                        remove.push((bx * 5 + 2, y));
                        remove.push((fx * 5 + 2, y));
                    }
                }
                Some(0x3E) => {
                    let Some(fx) = (bx..0x28).find(|&x| matches!(kind(blocks, x, by), Some(0x3F | 0x46))) else { continue };
                    if kind(blocks, fx, by) != Some(0x3F) {
                        continue;
                    }
                    for x in bx * 5 + 1..=fx * 5 + 3 {
                        clear.push((x, by * 5 + 1));
                        clear.push((x, by * 5 + 3));
                    }
                    for y in by * 5 + 1..=by * 5 + 3 {
                        clear.push((bx * 5 + 1, y));
                        clear.push((fx * 5 + 3, y));
                    }
                    for x in bx * 5 + 2..=fx * 5 + 2 {
                        remove.push((x, by * 5 + 2));
                    }
                }
                Some(0x40) => {
                    let Some(fy) = (by..0x20).find(|&y| matches!(kind(blocks, bx, y), Some(0x41 | 0x44))) else { continue };
                    if kind(blocks, bx, fy) != Some(0x41) {
                        continue;
                    }
                    for x in bx * 5 + 1..=bx * 5 + 3 {
                        clear.push((x, by * 5 + 1));
                        clear.push((x, fy * 5 + 3));
                    }
                    for y in by * 5 + 1..=fy * 5 + 3 {
                        clear.push((bx * 5 + 1, y));
                        clear.push((bx * 5 + 3, y));
                    }
                    for y in by * 5 + 2..=fy * 5 + 2 {
                        remove.push((bx * 5 + 2, y));
                    }
                }
                _ => {}
            }
        }
    }
    let mut cleared = 0u32;
    for &(x, y) in &clear {
        if let Some(t) = tile_at_mut(blocks, blocks_w, x, y) {
            if t.base.b_7 == 0 && !t.base.subs.is_empty() {
                cleared += t.base.subs.len() as u32;
                t.base.subs.clear();
                t.base.sub_count = 0;
            }
        }
    }
    let mut removed = 0u32;
    for &(x, y) in &remove {
        if let Some(t) = tile_at_mut(blocks, blocks_w, x, y) {
            if t.base.b_7 == 0 {
                let n = t.base.subs.len();
                t.base.subs.retain(|s| !matches!(s.w_c, 0x26 | 0x27 | 0x28));
                let d = (n - t.base.subs.len()) as u32;
                if d > 0 {
                    removed += d;
                    t.base.sub_count = t.base.subs.len() as u32;
                }
            }
        }
    }
    (cleared, removed)
}

/// The map tile at (x, y) (`Map_tile_at` 0x664D50: block `(x / 5, y / 5)`, tile `(y % 5) * 5 + x % 5`).
fn tile_at_mut(blocks: &mut city::Blocks, blocks_w: u32, x: i32, y: i32) -> Option<&mut city::Tile> {
    if x < 0 || y < 0 {
        return None;
    }
    let (bw, x, y) = (blocks_w as usize, x as usize, y as usize);
    if x / 5 >= bw {
        return None;
    }
    let bi = (y / 5) * bw + x / 5;
    let ti = (y % 5) * 5 + x % 5;
    blocks.get_mut(bi).and_then(|b| b.tiles.get_mut(ti))
}

#[cfg(test)]
mod scenario_cleanup_tests {
    //! Hand-made tile fixture for [`scenario_street_cleanup`] (no game file needed).
    use super::*;

    fn tile(x: u16, y: u16) -> city::Tile {
        city::Tile {
            kind: 0,
            a: -1,
            b: 0,
            base: city::TileBase {
                b_7: 0,
                b_4: x,
                b_5: y,
                b_6: 0,
                sub_count: 0,
                subs: Vec::new(),
                b_8: 0,
                path_words: Vec::new(),
                path_bytes: Vec::new(),
                path_c: 0,
                path_e: 0,
                path_10: 0,
                path_12: 0,
            },
            body: city::TileBody::Kind0 { b_29: 41, b_28: 1, bits_2c: [0, 0, 0] },
        }
    }

    fn block(kind: u32) -> city::Block {
        let mut tiles = Vec::new();
        for y in 0..5u16 {
            for x in 0..5u16 {
                tiles.push(tile(x, y));
            }
        }
        city::Block {
            b_68: 0,
            b_69: 0,
            b_6e: 0,
            b_6f: 0,
            v_64: kind,
            v_6a: formats::save::objects::GangBytes::ZERO,
            b_78: 0,
            v_79: formats::save::objects::GangBytes::ZERO,
            tiles,
        }
    }

    fn sub(x: u16, y: u16, w_c: u16, kind: u8) -> city::TileSub {
        city::TileSub { b_e: 0, b_10: 0, b_f: 0, w_c, b_11: 0, kind, pos: formats::save::report::Rec6 { a: x, b: y, c: 0, d: 0 } }
    }

    /// A 6 x 4 block fixture (30 x 20 tiles) with the three lot-kind cases and one sub per tile the rule treats
    /// differently; coordinates are map coordinates.
    fn fixture() -> Vec<city::Block> {
        let mut kinds = [[0u32; 6]; 4];
        kinds[0][0] = 0x1C;
        kinds[0][2] = 0x1B;
        kinds[1][2] = 0x1E;
        kinds[2][0] = 0x3E;
        kinds[2][3] = 0x3F;
        kinds[2][4] = 0x40;
        kinds[3][4] = 0x41;
        let mut blocks: Vec<city::Block> = kinds.iter().flat_map(|row| row.iter().map(|&k| block(k))).collect();
        for (by, row) in kinds.iter().enumerate() {
            for (bx, _) in row.iter().enumerate() {
                for y in 0..5u16 {
                    for x in 0..5u16 {
                        let t = &mut blocks[by * 6 + bx].tiles[(y * 5 + x) as usize];
                        t.base.b_4 = bx as u16 * 5 + x;
                        t.base.b_5 = by as u16 * 5 + y;
                    }
                }
            }
        }
        for (x, y, wc, k, b7) in [
            (1u16, 1u16, 4u16, 1u8, 0u8), // case 0 left clear edge
            (13, 5, 4, 1, 0),            // case 0 right clear edge
            (3, 2, 38, 1, 0),            // case 0 top removal line
            (6, 2, 39, 1, 0),            // case 0 top removal line
            (4, 3, 4, 1, 0),             // between the lines: kept
            (1, 3, 4, 1, 1),             // +7 != 0: kept
            (4, 2, 38, 1, 1),            // removal line but +7 != 0: kept
            (1, 12, 4, 1, 0),            // case 1 left clear edge
            (5, 11, 38, 1, 0),           // case 1 top clear edge
            (3, 12, 5, 3, 0),            // case 1 removal line, w_c 5: kept
            (22, 15, 40, 1, 0),          // case 2 removal column
            (22, 18, 38, 1, 0),          // case 2 bottom clear edge
            (29, 19, 38, 1, 0),          // outside every walk: kept
        ] {
            let t = &mut blocks[(y as usize / 5) * 6 + x as usize / 5].tiles[(y as usize % 5) * 5 + x as usize % 5];
            t.base.b_7 = b7;
            t.base.subs.push(sub(x, y, wc, k));
            t.base.sub_count = t.base.subs.len() as u32;
        }
        blocks
    }

    fn subs(blocks: &city::Blocks, x: usize, y: usize) -> usize {
        blocks[(y / 5) * 6 + x / 5].tiles[(y % 5) * 5 + x % 5].base.subs.len()
    }

    #[test]
    fn clears_the_edges_and_removes_38_to_40_on_the_inner_lines_only() {
        let mut blocks = city::Blocks::from(fixture());
        assert_eq!(scenario_street_cleanup(&mut blocks, 6), (5, 3));
        for (x, y, want) in [
            (1, 1, 0),   // cleared, case 0
            (13, 5, 0),  // cleared, case 0
            (3, 2, 0),   // removed, case 0
            (6, 2, 0),   // removed, case 0
            (4, 3, 1),   // kept
            (1, 3, 1),   // kept: +7 != 0
            (4, 2, 1),   // kept: removal gate +7 != 0
            (1, 12, 0),  // cleared, case 1
            (5, 11, 0),  // cleared, case 1
            (3, 12, 1),  // kept: case 1 removes only 38 / 39 / 40
            (22, 15, 0), // removed, case 2
            (22, 18, 0), // cleared, case 2
            (29, 19, 1), // outside every walk
        ] {
            assert_eq!(subs(&blocks, x, y), want, "tile ({x}, {y})");
        }
        for b in &blocks {
            for t in &b.tiles {
                assert_eq!(t.base.sub_count as usize, t.base.subs.len(), "sub_count follows the list");
            }
        }
    }

    #[test]
    fn a_block_set_without_triggers_is_untouched() {
        let mut blocks = city::Blocks::from(vec![block(0); 6]);
        let t = tile_at_mut(&mut blocks, 6, 1, 1).unwrap();
        t.base.subs.push(sub(1, 1, 38, 1));
        t.base.sub_count = 1;
        assert_eq!(scenario_street_cleanup(&mut blocks, 6), (0, 0));
        assert_eq!(subs(&blocks, 1, 1), 1);
    }

    #[test]
    fn the_45_case_stays_inert_and_the_0x44_search_aborts() {
        let mut blocks = city::Blocks::from(vec![block(0); 12]);
        blocks.get_mut(0).unwrap().v_64 = 0x40;
        blocks.get_mut(6).unwrap().v_64 = 0x44; // column 0, row 1: the search stops here and 0x44 does not proceed
        let t = tile_at_mut(&mut blocks, 6, 1, 1).unwrap();
        t.base.subs.push(sub(1, 1, 4, 1));
        t.base.sub_count = 1;
        assert_eq!(scenario_street_cleanup(&mut blocks, 6), (0, 0));
        // 0x45 does not run the branch even with a 0x41 below it (the branch's CMP EDX,0x40 gate)
        blocks.get_mut(0).unwrap().v_64 = 0x45;
        blocks.get_mut(6).unwrap().v_64 = 0x41;
        assert_eq!(scenario_street_cleanup(&mut blocks, 6), (0, 0));
        assert_eq!(subs(&blocks, 1, 1), 1);
    }
}
