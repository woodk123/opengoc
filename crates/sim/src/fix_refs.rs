// SPDX-License-Identifier: GPL-3.0-or-later
//! Weekly reference repair (`Week_fix_references` 0x6635D0 → slot `+0x54` per class, docs/systems/object_lifecycle.md):
//! the rules that work on the World so far.
//!
//! - [`crime_event_cleanup`]: `CrimeEvent_cleanup` 0x724770, run on every event of the police (list `+0xB0` of the
//!   civilian part, from `Police_week_fix_refs` 0x578690) and of the FBI (list `+0xF0`, `Fbi_week_fix_refs`
//!   0x4F7E00), and again by `CrimeEvent_week` 0x723DA0.
//! - [`gang_tree_fix`]: `GangTree_fix_refs` 0x6787D0 + the node walk 0x6779C0, from `Gang_week_fix_refs` 0x6D9F00.
//!
//! Goldens: EmuCall runs on fabricated objects, `crates/sim/tests/week_processing_golden.rs`.

use crate::world::{Link, ObjId, Ref, World};

/// Life state of a link target as the original sees it: bits 27–29 of `+0x24`; an object removed from the
/// World is "gone" (2: its memory was freed in the original, the pointer is never read again by these rules
/// because the id lookup no longer finds it).
pub(crate) fn state(w: &World, o: ObjId) -> u8 {
    if w.is_removed(o) {
        return 2;
    }
    w.obj(o).data.life_state().unwrap_or(0) & 7
}

/// `Game_object_by_id` 0x664E30 on the object's own id (`+0x40`). The original walks the live lists on every
/// call, so a fix that moved objects earlier in the same pass (e.g. the police fix taking a replaced detective out of
/// his list `+0x158..` before a lawyer's pair `+0xCC` follows the replaced policeman by his id) is seen: the index is
/// used only while it is up to date (run 34 U: Week 25.011 after a played week, the pair of policeman 4458 follows
/// his new 0x11 copy, not the retired detective copy the index named; emulator lawyer bribes of gang 0).
pub(crate) fn lookup_self(w: &World, o: ObjId) -> Option<ObjId> {
    if w.is_removed(o) {
        return None;
    }
    w.obj(o).game_id.and_then(|id| w.lookup_live(id))
}

/// What one [`crime_event_cleanup`] changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EventCleanup {
    pub perps_dropped: u32,
    pub perps_followed: u32,
    pub witnesses_dropped: u32,
    pub jurors_dropped: u32,
    pub jurors_followed: u32,
    /// Replaced victim whose id now finds another object (0 or 1). The replaced objects of the shipped saves are
    /// the only holders of their id, so the lookup finds themselves and nothing changes.
    pub victim_followed: u32,
    /// Investigator / judge / attorney cleared.
    pub roles_cleared: u32,
    /// State 2 without an investigator → 1.
    pub back_to_pending: bool,
}

/// Perpetrator types whose successor is followed (byte `+0x0A` of the new object).
fn hood_type(t: Option<u8>) -> bool {
    matches!(t, Some(0x1A..=0x1D | 0x1F))
}

/// The ordered targets of an event array field and the per-entry byte (`at[1]` of `+0x1C` / `+0x3C`).
fn entries(w: &World, e: ObjId, field: &str, index: usize) -> Vec<(u32, u32, Ref)> {
    let mut v: Vec<(u32, u32, Ref)> =
        w.obj(e).links.iter().filter(|l| l.field == field).map(|l| (l.at[index], l.at[1], l.target)).collect();
    v.sort_by_key(|x| x.0);
    v
}

/// `CrimeEvent_cleanup` 0x724770 on event `e` (EmuCall golden):
/// - perpetrators (`+0x0C` / `+0x10`): dropped when the id lookup of the perpetrator's own id fails, or he is not
///   alive — except a replaced one (state 3): the slot takes the object found by his id, kept when that is a hood
///   type 0x1A–0x1D / 0x1F and alive (or the event is in state 7); a failed lookup drops it;
/// - witnesses (`+0x18` / `+0x1C`): every not-alive one (replaced too) leaves, `evidence += evidence / -5` per
///   witness (C division), his `+0x64` bit 0x10000 and bits 13–15 cleared (`order_chain::unwitnessed`);
/// - jurors (`+0x38` / `+0x3C`): a replaced one is followed by id **without** an alive test (dropped when not
///   found, bits untouched), any other not-alive one leaves ([`release_juror`]: `+0x24 &= ~0x8000`, `0x5A48E0`:
///   `&= 0xF8FFFFFF`);
/// - victim `+0x44`: only a replaced one is followed (a killed victim stays); the actors' victim counters `+0x50`
///   (`0x5A4700` −1 / `0x5A46F0` +1, saturating) are not saved: derived ([`victim_count`]); a failed lookup
///   clears `+0x44`;
/// - investigator `+0x2C`, judge `+0x30`, attorney `+0x34`: cleared when not alive (replaced too);
/// - state 2 without investigator → 1.
///
/// `Ref::Unresolved` / `Ref::Null` entries are left alone (the original holds NULL there; a NULL perpetrator would
/// crash 0x724770). Decided (run 48 b): not reachable in play: the only adder 0x723A10 reads the new perpetrator's
/// `+0x84` (a NULL one crashes there first) and 0x724770 compacts out every slot it clears (0x724800); only a
/// loaded id that names no saved object could leave one.
pub fn crime_event_cleanup(w: &mut World, e: ObjId) -> EventCleanup {
    let mut r = EventCleanup::default();
    let Some(ev_state) = (match &w.obj(e).data {
        crate::world::ObjData::CrimeEvent(d) => Some(d.bits_14a & 0x1F),
        _ => None,
    }) else {
        return r;
    };
    // Perpetrators.
    let mut perps: Vec<Ref> = Vec::new();
    for (_, _, t) in entries(w, e, "+0x10", 1) {
        let Ref::To(p) = t else {
            perps.push(t);
            continue;
        };
        if lookup_self(w, p).is_none() {
            r.perps_dropped += 1;
            continue;
        }
        match state(w, p) {
            0 => perps.push(t),
            crate::lifecycle::STATE_REPLACED => match lookup_self(w, p) {
                Some(s) if hood_type(w.obj(s).class.type_id()) && (ev_state == 7 || state(w, s) == 0) => {
                    r.perps_followed += 1;
                    perps.push(Ref::To(s));
                }
                _ => r.perps_dropped += 1,
            },
            _ => r.perps_dropped += 1,
        }
    }
    // the witness links
    let mut wits: Vec<(u32, Ref)> = Vec::new();
    let mut evidence_cuts = 0;
    let mut wits_gone: Vec<ObjId> = Vec::new();
    for (_, b, t) in entries(w, e, "+0x1C", 0) {
        match t {
            Ref::To(p) if state(w, p) != 0 => {
                r.witnesses_dropped += 1;
                evidence_cuts += 1;
                wits_gone.push(p);
            }
            _ => wits.push((b, t)),
        }
    }
    // Jurors.
    let mut jurors: Vec<(u32, Ref)> = Vec::new();
    let mut jurors_gone: Vec<ObjId> = Vec::new();
    for (_, b, t) in entries(w, e, "+0x3C", 0) {
        match t {
            Ref::To(p) => match state(w, p) {
                0 => jurors.push((b, t)),
                crate::lifecycle::STATE_REPLACED => match lookup_self(w, p) {
                    Some(s) => {
                        r.jurors_followed += u32::from(s != p);
                        jurors.push((b, Ref::To(s)));
                    }
                    None => r.jurors_dropped += 1,
                },
                _ => {
                    r.jurors_dropped += 1;
                    jurors_gone.push(p);
                }
            },
            _ => jurors.push((b, t)),
        }
    }
    // Victim: only a replaced one is followed.
    let victim = w.obj(e).link("+0x44").and_then(Ref::obj);
    let new_victim = match victim {
        Some(v) if state(w, v) == crate::lifecycle::STATE_REPLACED => {
            let nv = lookup_self(w, v);
            r.victim_followed = u32::from(nv != Some(v));
            Some(nv)
        }
        _ => None,
    };
    let mut cleared: Vec<&'static str> = Vec::new();
    for f in ["+0x2C", "+0x30", "+0x34"] {
        if let Some(o) = w.obj(e).link(f).and_then(Ref::obj) {
            if state(w, o) != 0 {
                cleared.push(f);
            }
        }
    }
    r.roles_cleared = cleared.len() as u32;
    let has_investigator = w.obj(e).link("+0x2C").and_then(Ref::obj).is_some() && !cleared.contains(&"+0x2C");

    // Write back.
    let o = w.obj_mut(e);
    o.links.retain(|l| !matches!(l.field, "+0x10" | "+0x1C" | "+0x3C") && !cleared.contains(&l.field));
    for (j, t) in perps.into_iter().enumerate() {
        o.links.push(Link { field: "+0x10", at: [0, j as u32, 0], target: t });
    }
    for (k, (b, t)) in wits.into_iter().enumerate() {
        o.links.push(Link { field: "+0x1C", at: [k as u32, b, 0], target: t });
    }
    for (k, (b, t)) in jurors.into_iter().enumerate() {
        o.links.push(Link { field: "+0x3C", at: [k as u32, b, 0], target: t });
    }
    if let Some(nv) = new_victim {
        o.links.retain(|l| l.field != "+0x44");
        if let Some(v) = nv {
            o.links.push(Link { field: "+0x44", at: [0; 3], target: Ref::To(v) });
        }
    }
    if let crate::world::ObjData::CrimeEvent(d) = &mut o.data {
        for _ in 0..evidence_cuts {
            let ev = d.evidence as i32;
            d.evidence = (ev + ev / -5) as u32;
        }
        if !has_investigator && d.bits_14a & 0x1F == 2 {
            d.bits_14a = (d.bits_14a & !0x1F) | 1;
            r.back_to_pending = true;
        }
    }
    // The person bits of the people who left (on the left object itself, not on a successor).
    for p in wits_gone {
        let f = crate::tick::order_chain::flags64(w, p);
        crate::tick::order_chain::set_flags64(w, p, crate::tick::order_chain::unwitnessed(f));
    }
    for p in jurors_gone {
        release_juror(w, p);
    }
    r
}

/// A juror leaving an event: `+0x24 &= ~0x8000` (on a jury) and `0x5A48E0` `+0x24 &= 0xF8FFFFFF` (bits 24–26):
/// saved actor bit bytes 5 (bit 15) and 6 (bits 24–26), new_game.md.
pub fn release_juror(w: &mut World, p: ObjId) {
    if let Some(a) = w.obj_mut(p).data.actor_mut() {
        for i in [5, 6] {
            if let Some(b) = a.bits_24.0.get_mut(i) {
                *b = 0;
            }
        }
    }
}

/// The actor's victim counter `+0x50` (byte, not saved): the number of crime events holding him as victim `+0x44`.
/// `Actor_victim_count_inc` 0x5A46F0 (+1 unless 0xFF) / `_dec` 0x5A4700 (−1 unless 0) are called exactly where an
/// event's victim is set or replaced: `CrimeEvent_load_refs` 0x723300 (so a load rebuilds it), `CrimeEvent_copy`
/// 0x722F60.., `CrimeEvent_set_victim` 0x724D90, `CrimeEvent_cleanup` 0x724770 (the replaced victim followed) and
/// `CrimeEvent_dtor` 0x723040 (−1). So it is derived here from the live events (capped at 0xFF). Readers:
/// `Actor_is_active` 0x5A4710 in `Game_object_by_id` 0x664E30 (list `+0x24`: a victim stays findable after
/// ageing) and `World_cleanup_week` 0x663A00 (a victim is not aged / deleted).
pub fn victim_count(w: &World, actor: ObjId) -> u8 {
    let n = (0..w.objects.len() as u32)
        .map(ObjId)
        .filter(|&e| !w.is_removed(e) && matches!(w.obj(e).data, crate::world::ObjData::CrimeEvent(_)))
        .filter(|&e| w.obj(e).link("+0x44").and_then(Ref::obj) == Some(actor))
        .count();
    n.min(0xFF) as u8
}

/// [`victim_counts`] as a table by object index (run 82 r: no hashing; the id index and the weekly clean-up read it).
pub fn victim_counts_by_index(w: &World) -> Vec<u32> {
    victim_counts_of(w, (0..w.objects.len() as u32).map(ObjId))
}

/// [`victim_counts_by_index`] over the given objects only (run 82 t: the World's kept crime-event list); objects
/// that are not crime events are skipped.
pub fn victim_counts_of(w: &World, objects: impl Iterator<Item = ObjId>) -> Vec<u32> {
    let mut m = vec![0u32; w.objects.len()];
    for e in objects {
        // run 82 t: the kind first (a field read), then the removed set
        if !matches!(w.obj(e).data, crate::world::ObjData::CrimeEvent(_)) || w.is_removed(e) {
            continue;
        }
        if let Some(v) = w.obj(e).link("+0x44").and_then(Ref::obj) {
            if let Some(n) = m.get_mut(v.index()) {
                *n += 1;
            }
        }
    }
    m
}

/// [`victim_count`] of every actor at once (uncapped): live crime events by their resolved victim `+0x44`.
pub fn victim_counts(w: &World) -> std::collections::HashMap<ObjId, u32> {
    let mut m = std::collections::HashMap::new();
    for e in (0..w.objects.len() as u32).map(ObjId) {
        if w.is_removed(e) || !matches!(w.obj(e).data, crate::world::ObjData::CrimeEvent(_)) {
            continue;
        }
        if let Some(v) = w.obj(e).link("+0x44").and_then(Ref::obj) {
            *m.entry(v).or_insert(0) += 1;
        }
    }
    m
}

/// What one [`gang_tree_fix`] changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TreeFix {
    /// `tree.+0x4` / `tree.node.+0x10` replaced targets re-looked-up (the result is not checked again, NULL when
    /// not found).
    pub followed: u32,
    /// `tree.node.+0x8` (nodes of kind 0x24): not-alive targets that are not replaced, cleared.
    pub cleared: u32,
    /// `tree.node.+0xC` (nodes of kind 0x28): court cases let go (state 3 or a verdict other than 2).
    pub cases_released: u32,
}

/// `GangTree_fix_refs` 0x6787D0 on gang `g`'s tree: `+0x4` replaced → looked up by id; then, when there is a root
/// (`+0x4C`), every node (0x6779C0, recursive over the `+0x45` children): `+0x10` replaced → looked up by id; kind
/// 0x24: `+0x8` not alive → looked up when replaced, else cleared. A killed (not replaced) `+0x4` / `+0x10` target
/// is **kept** (as in the original). Kind 0x28 with a court case `+0xC`: unless the case's byte 0 is not 3 and
/// `Court_verdict` 0x484670 (ECX = the case, disassembly 0x677A04, as 0x485B10; draws) gives 2, the case's byte 8
/// is cleared and `+0xC` = 0 (run 50 b3, was not modelled). The cases are `World::game.chunk16`; a node's case is
/// the one whose `+4` is its link's id ([`World::a_case_node_tag`]); the nodes are taken in pre-order (the walk's
/// order, only these draw). A link whose case is gone (no case with the id) is skipped: the original would read
/// the freed case (`CourtCase_remove` 0x4849C0 does not clear the nodes).
pub fn gang_tree_fix(w: &mut World, g: ObjId) -> TreeFix {
    let mut r = TreeFix::default();
    let n = w.obj(g).links.len();
    for i in 0..n {
        let l = &w.obj(g).links[i];
        let field = l.field;
        let Ref::To(t) = l.target else { continue };
        let st = state(w, t);
        let new = match field {
            "tree.+0x4" | "tree.node.+0x10" | "tree.node.+0x8" if st == crate::lifecycle::STATE_REPLACED => {
                let n = lookup_self(w, t);
                r.followed += u32::from(n != Some(t));
                n
            }
            "tree.node.+0x8" if st != 0 => {
                r.cleared += 1;
                None
            }
            _ => continue,
        };
        w.obj_mut(g).links[i].target = new.map_or(Ref::Null, Ref::To);
    }
    // kind 0x28 (A Case) nodes with a case, in pre-order (`at[0]` = the node's pre-order number)
    let mut cases: Vec<(u32, usize)> = w
        .obj(g)
        .links
        .iter()
        .enumerate()
        .filter(|(_, l)| l.field == "tree.node.+0xC" && matches!(l.target, Ref::Unresolved { .. }))
        .map(|(i, l)| (l.at[0], i))
        .collect();
    cases.sort();
    for (n, i) in cases {
        let k = w.a_case_node_tag(g, n);
        if k == crate::world::A_CASE_NULL {
            continue;
        }
        let k = k as usize;
        if w.game.chunk16[k].b[0] != 3 && crate::court_week::case_verdict(w, k) == 2 {
            continue;
        }
        w.game.chunk16[k].b8 = 0;
        w.clear_case_node(g, i);
        r.cases_released += 1;
    }
    r
}

/// Totals of [`week_fix_references`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FixReport {
    pub events: u32,
    pub event: EventCleanup,
    pub tree: TreeFix,
    /// Police `+0x70` and grid lists.
    pub police: ListFix,
    /// FBI `+0xB0`.
    pub fbi: ListFix,
    /// The gangs' paths, staff and candidates (their trees: `tree`).
    pub paths_removed: u32,
    pub path_targets_followed: u32,
    pub path_entries_dropped: u32,
    pub staff_cleared: u32,
    pub candidates: ListFix,
    /// The people rules (slot `+0x54` of the mayor, the members of police / FBI / gangs, the game lists):
    /// `fix_refs_people`.
    pub people: crate::fix_refs_people::PeopleFix,
    /// Mayor `+0x2A4` cleared (not alive).
    pub mayor_cleared: bool,
    /// `LastWeekReport_week` 0x43BDA0 (`crate::last_week_report`).
    pub report: crate::last_week_report::ReportFix,
}

/// Runs [`crime_event_cleanup`] on every event of `owner` (police or FBI) and adds it up in `rep`.
pub fn cleanup_events(w: &mut World, owner: ObjId, rep: &mut FixReport) {
    for e in w.obj(owner).child_list("events").to_vec() {
        add_cleanup(rep, crime_event_cleanup(w, e));
    }
}

fn add_cleanup(rep: &mut FixReport, c: EventCleanup) {
    rep.events += 1;
    let t = &mut rep.event;
    t.perps_dropped += c.perps_dropped;
    t.perps_followed += c.perps_followed;
    t.witnesses_dropped += c.witnesses_dropped;
    t.jurors_dropped += c.jurors_dropped;
    t.jurors_followed += c.jurors_followed;
    t.victim_followed += c.victim_followed;
    t.roles_cleared += c.roles_cleared;
    t.back_to_pending |= c.back_to_pending;
}

/// `Week_fix_references` 0x6635D0 in the original order (object_lifecycle.md): the mayor `+0x2A4` cleared when
/// not alive, else his slot `+0x54` (civilian step); police 0x578690 ([`police_week_fix`]); FBI 0x4F7E00
/// ([`fbi_week_fix`]); the four gangs 0x6D9F00 ([`gang_fix`]); then slot `+0x54` of every object of the game lists
/// `+0x27C` (actors), `+0x144` (0x24), `+0xE4` (0x15), `+0x104` (0x16), `+0x44` (0x23), `+0x64` (hoods),
/// `+0x124` (0x1A / 0x1B / 0x1D), each from head to tail (`fix_refs_people::slot54`). The residents `+0x04` are
/// **not** walked. The report step `LastWeekReport_week` 0x43BDA0 runs between the gangs and the game lists
/// ([`crate::last_week_report`]). First the most-wanted slots game `+0x1E4` are compacted: a person whose life
/// bits (`+0x24 & 0x38000000`) are set leaves and the later slots move up (count `+0x2EE4` - 1); in `Week_end` the
/// slots are cleared right after, but `Game_save` keeps the compacted list (run 35 M4, field compare of Week 25.011:
/// a most-wanted person arrested in the week). The person bits of [`crime_event_cleanup`] are written; the victim counters `+0x50` are derived
/// ([`victim_count`]).
pub fn week_fix_references(w: &mut World) -> FixReport {
    // `Game_object_by_id` 0x664E30 scans the live lists: the index is rebuilt for the current lists first (run 17;
    // before, copies made since the last rebuild, e.g. new detectives, were not found ahead of retired objects).
    w.reindex();
    let mut rep = FixReport::default();
    let wanted = crate::week_people::most_wanted(w);
    let kept: Vec<ObjId> = wanted.iter().copied().filter(|&o| state(w, o) == 0).collect();
    if kept.len() != wanted.len() {
        crate::week_people::set_most_wanted(w, &kept);
    }
    if let Some(m) = w.lists.t20 {
        if state(w, m) != 0 {
            w.lists.t20 = None;
            rep.mayor_cleared = true;
        } else {
            crate::fix_refs_people::slot54(w, m, &mut rep.people);
        }
    }
    if let Some(p) = w.lists.t21 {
        police_week_fix(w, p, &mut rep);
    }
    if let Some(f) = w.lists.t22 {
        fbi_week_fix(w, f, &mut rep);
    }
    let bosses: Vec<ObjId> = w.gangs.iter().map(|g| g.boss).collect();
    for b in bosses {
        let g = gang_fix(w, b);
        rep.tree.followed += g.tree.followed;
        rep.tree.cleared += g.tree.cleared;
        rep.tree.cases_released += g.tree.cases_released;
        rep.paths_removed += g.paths_removed;
        rep.path_targets_followed += g.path_targets_followed;
        rep.path_entries_dropped += g.path_entries_dropped;
        rep.staff_cleared += g.staff_cleared;
        rep.candidates.add(g.candidates);
        rep.people.add(g.people);
    }
    rep.report = crate::last_week_report::last_week_report_update(w);
    let l = &w.lists;
    let walk: Vec<ObjId> = [&l.actors, &l.t24, &l.t15, &l.t16, &l.t23, &l.hoods, &l.mixed_a]
        .into_iter()
        .flat_map(|v| v.iter().copied())
        .collect();
    for o in walk {
        crate::fix_refs_people::slot54(w, o, &mut rep.people);
    }
    rep
}

/// `Police_week_fix_refs` 0x578690 in full: civilian step (0x5DD6B0), list `+0x70` ([`police_fix`]'s rule), the
/// events `+0xB0` ([`crime_event_cleanup`]), slot `+0x54` of the detectives of the five lists `+0xD0..+0x150`
/// (type 0x12), then list `+0x170` (type 0x11): each member's slot `+0x54`, then the member is taken out of the
/// list (0x57E1C0, list remove by value) when not alive; last the 80 grid lists.
pub fn police_week_fix(w: &mut World, police: ObjId, rep: &mut FixReport) {
    crate::fix_refs_people::civilian_fix(w, police, &mut rep.people);
    rep.police.add(id_list_fix(w, police, "+0x70", 0, false, true));
    cleanup_events(w, police, rep);
    for f in ["type12.0", "type12.1", "type12.2", "type12.3", "type12.4"] {
        for d in w.obj(police).child_list(f).to_vec() {
            crate::fix_refs_people::slot54(w, d, &mut rep.people);
        }
    }
    police_members_fix(w, police, &mut rep.people);
    for i in 0..80 {
        rep.police.add(id_list_fix(w, police, "grid", i, true, false));
    }
}

/// Police list `+0x170` (0x578690 second loop): slot `+0x54` of each type-0x11 member, then 0x57E1C0 removes him
/// from the list when he is not alive (the object itself stays). Decided (run 48 b): reached: a pool policeman
/// retired by the week's copy (`police_week` renew, sadasd.01 soak) is not alive at the next fix; the loop (0x5788D6)
/// tests `+0x24 & 0x38000000` like this port, so either way the result matches.
/// Run 50 b: the stale entries the area patrols left (`World::police_pool_stale`) are walked in their places
/// ([`crate::police_week::pool_with_stale`]) and dropped here.
pub fn police_members_fix(w: &mut World, police: ObjId, r: &mut crate::fix_refs_people::PeopleFix) {
    let all = crate::police_week::pool_with_stale(w, police);
    let stale: Vec<ObjId> = std::mem::take(&mut w.police_pool_stale).into_iter().map(|x| x.1).collect();
    for m in all {
        crate::fix_refs_people::slot54(w, m, r);
        if stale.contains(&m) {
            r.list_dropped += 1;
        } else if state(w, m) != 0 {
            unown(w, police, "type11", m);
            r.list_dropped += 1;
        }
    }
}

/// `Fbi_week_fix_refs` 0x4F7E00 in full: civilian step, list `+0xB0` ([`fbi_fix`]), the events `+0xF0`, then slot
/// `+0x54` of the members of `+0x70` (type 0x14) and `+0x90` (type 0x13).
pub fn fbi_week_fix(w: &mut World, fbi: ObjId, rep: &mut FixReport) {
    crate::fix_refs_people::civilian_fix(w, fbi, &mut rep.people);
    rep.fbi.add(fbi_fix(w, fbi));
    cleanup_events(w, fbi, rep);
    for f in ["type14", "type13"] {
        for m in w.obj(fbi).child_list(f).to_vec() {
            crate::fix_refs_people::slot54(w, m, &mut rep.people);
        }
    }
}

/// What one [`id_list_fix`] changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ListFix {
    /// Entries taken out (not alive, or NULL where the original removes NULL).
    pub dropped: u32,
    /// Successors added (`List_add_unique` 0x434960 / 0x435B60: appended unless present).
    pub followed: u32,
}

impl ListFix {
    fn add(&mut self, o: ListFix) {
        self.dropped += o.dropped;
        self.followed += o.followed;
    }
}

/// The id-list rule of the police / FBI repair: every entry whose target is not alive leaves the list (list
/// remove 0x4A8430 / 0x57E590); when `any_state` (the police grid) or the target is replaced (police `+0x70`, FBI
/// `+0xB0`), the object found by its id (`Game_object_by_id` 0x664E30) is appended when alive and not in the list
/// yet. `drop_null`: a NULL / unresolved entry is removed (police `+0x70`); elsewhere it is kept (the original
/// would read through it). None exist in play (run 49 b3): the loaders of these lists append only ids that
/// 0x664E30 finds (grid lists `Type21_load_refs` 0x571D90 via 0x435B60, FBI `Type22_load_refs` 0x4F5550, 0x1B
/// `+0xAC` `Hood1B_load_refs` 0x75D0F0, which the World load mirrors) and this fix appends only found live
/// objects; a kept unresolved grid / FBI entry here is an id the port's load could not find (the original would
/// have skipped it at load). Links `field` with
/// `at = [list, index, 0]`.
/// EmuCall golden: FBI 0x4F7E00 (`fbi_list_fix_golden`).
pub fn id_list_fix(w: &mut World, owner: ObjId, field: &'static str, list: u32, any_state: bool, drop_null: bool) -> ListFix {
    let mut r = ListFix::default();
    let mut cur: Vec<(u32, Ref)> =
        w.obj(owner).links.iter().filter(|l| l.field == field && l.at[0] == list).map(|l| (l.at[1], l.target)).collect();
    if cur.is_empty() {
        return r;
    }
    cur.sort_by_key(|x| x.0);
    let mut kept: Vec<Ref> = Vec::new();
    let mut added: Vec<ObjId> = Vec::new();
    for (_, t) in cur {
        let Ref::To(p) = t else {
            if drop_null {
                r.dropped += 1;
            } else {
                kept.push(t);
            }
            continue;
        };
        let st = state(w, p);
        if st == 0 {
            kept.push(t);
            continue;
        }
        r.dropped += 1;
        if any_state || st == crate::lifecycle::STATE_REPLACED {
            if let Some(s) = lookup_self(w, p).filter(|&s| state(w, s) == 0) {
                added.push(s);
            }
        }
    }
    for s in added {
        if !kept.contains(&Ref::To(s)) {
            kept.push(Ref::To(s));
            r.followed += 1;
        }
    }
    let o = w.obj_mut(owner);
    o.links.retain(|l| !(l.field == field && l.at[0] == list));
    for (j, t) in kept.into_iter().enumerate() {
        o.links.push(Link { field, at: [list, j as u32, 0], target: t });
    }
    r
}

/// `Fbi_week_fix_refs` 0x4F7E00 (slot `+0x54` of the FBI, type 0x22): after the civilian part
/// (`Civilian_week_fix_refs`, not ported), list `+0xB0` ([`id_list_fix`], replaced → successor), then
/// [`crime_event_cleanup`] on every event of `+0xF0` (done by [`week_fix_references`]), then slot `+0x54` of the
/// members of `+0x70` / `+0x90` (their own rules, not ported).
pub fn fbi_fix(w: &mut World, fbi: ObjId) -> ListFix {
    id_list_fix(w, fbi, "+0xB0", 0, false, false)
}

/// Police 0x578690 (slot `+0x54` of the police, type 0x21): after the civilian part (0x5DD6B0, not ported), list
/// `+0x70` (NULL entries removed too; replaced → successor), the events `+0xB0` ([`week_fix_references`]), slot
/// `+0x54` of the members of `+0xD0..+0x150` (not ported), list `+0x170` (each member's slot `+0x54`, then removed
/// by 0x57E1C0 when not alive: [`police_members_fix`], reached, run 48 b), and the
/// 10 × 8 grid lists `+0x190`: every not-alive entry removed (0x57E590), the object found by its id appended when
/// alive (0x435B60).
pub fn police_fix(w: &mut World, police: ObjId) -> ListFix {
    let mut r = id_list_fix(w, police, "+0x70", 0, false, true);
    for i in 0..80 {
        r.add(id_list_fix(w, police, "grid", i, true, false));
    }
    r
}

/// What one [`gang_fix`] changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GangFix {
    /// Paths (`+0x17C`) whose target `+0x4` became NULL: removed (0x6E8690) and freed.
    pub paths_removed: u32,
    /// Path `+0x4` replaced targets re-looked-up and alive.
    pub path_targets_followed: u32,
    /// Path `+0xC` entries removed.
    pub path_entries_dropped: u32,
    /// Accountant `+0x488` / lawyer `+0x48C` killed (state 1): cleared.
    pub staff_cleared: u32,
    /// Candidates `+0x27C`.
    pub candidates: ListFix,
    pub tree: TreeFix,
    /// Slot `+0x54` of the boss himself (hood-base step), his members and staff (`fix_refs_people`).
    pub people: crate::fix_refs_people::PeopleFix,
}

/// Path `k` of gang `g`'s list `+0x17C` (0x4A7790, EmuCall golden `gang_path_fix_golden`): target `+0x4` alive →
/// kept; killed / state 2 → NULL; replaced → the object found by its id, NULL unless alive. A failed lookup would
/// read `+0x24` through NULL (0x4A77B8) and crash; not met in play (run 49 b4): a replaced object's successor carries
/// its id and stays on a game list until `World_cleanup_week`, dead or not, and a dead one gives NULL as here.
/// List `+0xC`: killed / state 2 → removed;
/// replaced → removed when its id finds an object (the successor is **not** added), kept when not found.
/// Returns whether `+0x4` is NULL.
pub fn path_fix(w: &mut World, g: ObjId, k: u32, r: &mut GangFix) -> bool {
    let target = w.obj(g).links.iter().find(|l| l.field == "paths.+0x4" && l.at[0] == k).map(|l| l.target);
    let new_target = match target {
        Some(Ref::To(t)) => match state(w, t) {
            0 => Some(t),
            crate::lifecycle::STATE_REPLACED => {
                let s = lookup_self(w, t).filter(|&s| state(w, s) == 0);
                r.path_targets_followed += u32::from(s.is_some_and(|s| s != t));
                s
            }
            _ => None,
        },
        _ => None,
    };
    let drop: Vec<usize> = w
        .obj(g)
        .links
        .iter()
        .enumerate()
        .filter(|(_, l)| l.field == "paths.+0xC" && l.at[0] == k)
        .filter_map(|(i, l)| {
            let Ref::To(p) = l.target else { return None };
            match state(w, p) {
                0 => None,
                crate::lifecycle::STATE_REPLACED => lookup_self(w, p).map(|_| i),
                _ => Some(i),
            }
        })
        .collect();
    r.path_entries_dropped += drop.len() as u32;
    let o = w.obj_mut(g);
    for &i in drop.iter().rev() {
        o.links.remove(i);
    }
    let mut j = 0;
    for l in o.links.iter_mut().filter(|l| l.field == "paths.+0xC" && l.at[0] == k) {
        l.at[1] = j;
        j += 1;
    }
    if let Some(l) = o.links.iter_mut().find(|l| l.field == "paths.+0x4" && l.at[0] == k) {
        l.target = new_target.map_or(Ref::Null, Ref::To);
    }
    new_target.is_none()
}

/// `Gang_week_fix_refs` 0x6D9F00 (slot `+0x54` of the gang boss, type 0x1E) on boss `g`:
/// 1. `HoodBase_week_fix_refs` 0x462590 (`fix_refs_people::hoodbase_fix`);
/// 2. the paths `+0x17C` ([`path_fix`]); a path left without target is removed and freed;
/// 3. slot `+0x54` of the members of `+0xFC`, `+0x11C`, `+0x13C`, `+0x15C`, `+0x1BC` (`fix_refs_people::slot54`;
///    = t1f_a, t1f_b, hoods_a, hoods_b, t1c: decided (run 48 b), the save reader's lists sit at `+0x104`, `+0x124`,
///    `+0x144`, `+0x164`, `+0x1C4` = these list heads + 8);
/// 4. lawyer `+0x48C`, then accountant `+0x488`: killed (state exactly 1) → cleared, else his slot `+0x54`;
/// 5. the tree ([`gang_tree_fix`], 0x6787D0);
/// 6. candidates `+0x27C`: every not-alive one leaves; a replaced one's successor (by id) is appended when alive
///    (`List_add_unique` 0x434960). In the World the candidates are owned children: one that leaves loses his
///    owner, a successor is attached to the gang. The save then holds nothing of him unless a game list still has
///    him (run 50 b3, code-read): the original's object stays in memory but is written only by the lists that hold
///    it (recruiting took him out of game list `+0x124`, hoods.md), and the World writes objects only through their
///    owners and its game lists (`World::to_objects`); links to him keep his id, which no longer resolves on load in
///    either.
pub fn gang_fix(w: &mut World, g: ObjId) -> GangFix {
    let mut r = GangFix::default();
    // 2. Paths.
    let n = match &w.obj(g).data {
        crate::world::ObjData::Gang(d) => d.paths.len() as u32,
        _ => return r,
    };
    // 1. Hood-base step.
    crate::fix_refs_people::hoodbase_fix(w, g, &mut r.people);
    let mut gone: Vec<u32> = Vec::new();
    for k in 0..n {
        if path_fix(w, g, k, &mut r) {
            gone.push(k);
        }
    }
    if !gone.is_empty() {
        r.paths_removed = gone.len() as u32;
        let o = w.obj_mut(g);
        o.links.retain(|l| !(l.field.starts_with("paths.") && gone.contains(&l.at[0])));
        for l in o.links.iter_mut().filter(|l| l.field.starts_with("paths.")) {
            l.at[0] -= gone.iter().filter(|&&x| x < l.at[0]).count() as u32;
        }
        if let crate::world::ObjData::Gang(d) = &mut o.data {
            let mut k = 0;
            d.paths.retain(|_| {
                k += 1;
                !gone.contains(&(k - 1))
            });
        }
    }
    // 3. Members.
    for f in ["t1f_a", "t1f_b", "hoods_a", "hoods_b", "t1c"] {
        for m in w.obj(g).child_list(f).to_vec() {
            crate::fix_refs_people::slot54(w, m, &mut r.people);
        }
    }
    // 4. Lawyer, accountant.
    for f in ["t1b", "t1a"] {
        for m in w.obj(g).child_list(f).to_vec() {
            if w.is_removed(m) {
                continue;
            }
            if state(w, m) == 1 {
                unown(w, g, f, m);
                r.staff_cleared += 1;
            } else {
                crate::fix_refs_people::slot54(w, m, &mut r.people);
            }
        }
    }
    // 5. Tree.
    r.tree = gang_tree_fix(w, g);
    // 6. Candidates.
    let mut added: Vec<ObjId> = Vec::new();
    for c in w.obj(g).child_list("any").to_vec() {
        let st = state(w, c);
        if st == 0 {
            continue;
        }
        r.candidates.dropped += 1;
        unown(w, g, "any", c);
        if st == crate::lifecycle::STATE_REPLACED {
            if let Some(s) = lookup_self(w, c).filter(|&s| state(w, s) == 0) {
                added.push(s);
            }
        }
    }
    for s in added {
        if !w.obj(g).child_list("any").contains(&s) {
            crate::actions::attach(w, s, g, "any");
            r.candidates.followed += 1;
        }
    }
    r
}

/// Takes `m` out of the child list `field` of `owner` (the original's list remove; the object itself stays).
fn unown(w: &mut World, owner: ObjId, field: &str, m: ObjId) {
    if let Some(c) = w.obj_mut(owner).children.iter_mut().find(|c| c.field == field) {
        c.ids.retain(|&x| x != m);
    }
    if w.obj(m).owner.is_some_and(|(o, _)| o == owner) {
        w.obj_mut(m).owner = None;
    }
}
