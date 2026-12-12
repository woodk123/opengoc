// SPDX-License-Identifier: GPL-3.0-or-later
//! The weekly court-case step `Court_cases_week` 0x484CF0 (docs/systems/court_week.md): court cases (list at
//! game `+0x6F20`) are opened for crime events that reached state 5 ("in court") and closed for events that were
//! dropped (state 3).

/// A court case record (12 bytes, ctor 0x484500).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CourtCase {
    /// `+0`: 0 = waiting, 1 = trial, 2 = squealed, 3 = closed.
    pub state: u8,
    /// `+1`: weeks left in the current state (4 at creation).
    pub weeks: u8,
    /// `+2`: 1 when the crime event's `+0x20` is 0, i.e. a **police** event (police events have `+0x20` = 0, FBI
    /// events 1): the event is then looked up in the police object's list (game `+0x29C`, 0x5785E0), otherwise in
    /// the FBI's (game `+0x2A0`, 0x4F79D0). docs/systems/crime_events.md. (Was called `fbi` before: reversed.)
    pub police: bool,
    /// `+3`: verdict (1 acquitted, 2 convicted, 3 closed without verdict: `trial::ACQUITTED` / `CONVICTED` /
    /// `NO_VERDICT`, decided run 48 b; 0 until the trial ends).
    pub verdict: u8,
    /// `+4`: crime event id (event `+0x08`).
    pub event: u32,
}

impl CourtCase {
    /// A new case for crime event `event` (0x484500).
    pub fn new(event: u32, event_f20_zero: bool) -> Self {
        CourtCase { state: 0, weeks: 4, police: event_f20_zero, verdict: 0, event }
    }

    /// Closing as done by the weekly step for a dropped event: state 3, verdict 3, weeks 1.
    pub fn close(&mut self) {
        self.state = 3;
        self.verdict = 3;
        self.weeks = 1;
    }
}

/// What 0x484CF0 does for one crime event (police object `+0xF8` list, then FBI object `+0x138` list).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sync {
    Nothing,
    /// State 5 and no case with the event's id yet: append a [`CourtCase::new`] to the list.
    Open,
    /// State 3 (dropped) and a case exists: event state := 7 (bits 3–4 cleared, bits 0–2 set) and [`CourtCase::close`].
    Close,
}

/// `state` = bits 0–4 of the event's `+0x14`.
pub fn sync(state: u8, has_case: bool) -> Sync {
    match (state & 0x1F, has_case) {
        (5, false) => Sync::Open,
        (3, true) => Sync::Close,
        _ => Sync::Nothing,
    }
}

/// The event state word after [`Sync::Close`]: `(w & !0x18) | 7`.
pub fn closed_event_word(w: u32) -> u32 {
    (w & 0xFFFF_FFE7) | 7
}

// ---------------------------------------------------------------------------------------------------------------
// The step on a World
// ---------------------------------------------------------------------------------------------------------------

use crate::trial::{self, Accused, Judge, Progress, TrialEvent, VerdictIn};
use crate::world::{Link, ObjData, ObjId, Ref, World};
use formats::save::misc::Chunk16Entry;

/// What [`court_cases_week`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CourtWeek {
    /// Cases before the step.
    pub cases: u32,
    pub opened: u32,
    pub closed: u32,
    pub trials: u32,
    pub verdicts: u32,
    pub convicted: u32,
    pub removed: u32,
    /// Convicted people taken out of their gang (`Gang_remove_member` 0x6D87A0).
    pub left_gang: u32,
    /// Convicted lieutenants / gangsters that left the gang as a new plain hood copy (bug GL3: the old, retired
    /// object is jailed while the copy stays for hire in list `+0x124`; with the fix the copy is jailed instead).
    pub jailed_replaced: u32,
    /// People taken out of the jail list by `CourtCase_remove` 0x4849C0 (and retired).
    pub released: u32,
}

/// The people part of `CourtCase_remove` 0x4849C0 for event `e` (the case node itself is unlinked by the caller;
/// emulator golden `run20_courts`). The event's perpetrator array `+0x10` is walked with a byte offset that grows by 4
/// per visit while every visited perpetrator is taken out of the array (`CrimeEvent_remove_perp` 0x4037EC: memmove
/// of the 10-entry array, count `+0xC` - 1), and the walk stops when the visit count reaches the shrunken count.
/// So only the perpetrators at original positions 0, 2, 4, .. are visited (**bug GL2**); each visited one found in
/// the jail list game `+0x1A4` leaves it and gets vtable `+8` ([`crate::actions::retire`]: life state 3, game list
/// `+0x24`, not freed), then leaves the event. The others stay in the event and in the jail. `fix_gl2` visits all.
/// Returns how many left the jail.
pub fn case_remove_people(w: &mut World, e: ObjId, fix_gl2: bool) -> u32 {
    let mut released = 0;
    let mut j = 0;
    loop {
        let perps = linked(w, e, "+0x10");
        let Some(&p) = perps.get(j) else { break };
        if w.lists.mixed_b.contains(&p) {
            w.lists.mixed_b.retain(|&x| x != p);
            crate::actions::retire(w, p);
            released += 1;
        }
        // CrimeEvent_remove_perp 0x4037EC: the first entry naming him.
        if let Some(i) = w.obj(e).links.iter().position(|l| l.field == "+0x10" && l.target == Ref::To(p)) {
            w.obj_mut(e).links.remove(i);
        }
        if !fix_gl2 {
            j += 1;
        }
    }
    released
}

/// The court-case list is saved: chunk 16 (`Chunk16_read` 0x485C40: `+0` state, `+1` weeks, `+2` police flag,
/// `+3` verdict, `+4` event id, `+8`). Empty in every shipped file.
fn cases_of(w: &World) -> Vec<(CourtCase, u8)> {
    w.game
        .chunk16
        .iter()
        .map(|e| (CourtCase { state: e.b[0], weeks: e.b[1], police: e.b[2] != 0, verdict: e.b[3], event: e.v4 }, e.b8))
        .collect()
}

fn store_cases(w: &mut World, cases: &[(CourtCase, u8)]) {
    w.game.chunk16 = cases
        .iter()
        .map(|(c, b8)| Chunk16Entry { b: [c.state, c.weeks, u8::from(c.police), c.verdict], b8: *b8, v4: c.event })
        .collect();
}

/// The crime event with id `id` of the police (`police`) or FBI object (lookups 0x5785E0 / 0x4F79D0: the first
/// live one in list order).
pub fn find_event(w: &World, police: bool, id: u32) -> Option<ObjId> {
    let owner = if police { w.lists.t21 } else { w.lists.t22 }?;
    w.obj(owner)
        .child_list("events")
        .iter()
        .copied()
        .find(|&e| !w.is_removed(e) && matches!(&w.obj(e).data, ObjData::CrimeEvent(d) if d.event_id == id))
}

/// The linked objects of a list field of `o` (`+0x10` perpetrators, `+0x1C` witnesses, `+0x3C` jurors), in slot order.
pub fn linked(w: &World, o: ObjId, field: &str) -> Vec<ObjId> {
    let mut v: Vec<(u32, ObjId)> =
        w.obj(o).links.iter().filter(|l| l.field == field).filter_map(|l| l.target.obj().map(|t| (l.at[0], t))).collect();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

fn one(w: &World, o: ObjId, field: &str) -> Option<ObjId> {
    w.obj(o).link(field).and_then(|r| r.obj())
}

fn set_link(w: &mut World, o: ObjId, field: &'static str, v: Option<ObjId>) {
    let target = v.map_or(Ref::Null, Ref::To);
    let ob = w.obj_mut(o);
    match ob.links.iter_mut().find(|l| l.field == field) {
        Some(l) => l.target = target,
        None => ob.links.push(Link { field, at: [0; 3], target }),
    }
}

fn event_state(w: &World, e: ObjId) -> u8 {
    match &w.obj(e).data {
        ObjData::CrimeEvent(d) => d.bits_14a,
        _ => 0,
    }
}

fn set_event_state(w: &mut World, e: ObjId, s: u8) {
    if let ObjData::CrimeEvent(d) = &mut w.obj_mut(e).data {
        d.bits_14a = s;
    }
}

fn i32s(b: &[u8]) -> [i32; crate::gang_slots::MAX_GANGS] {
    std::array::from_fn(|k| i32::from_le_bytes(b[4 * k..4 * k + 4].try_into().unwrap()))
}

/// An attorney (type 0x16, game list `+0x104`) as the verdict's "judge" (trial.md).
fn judge_of(w: &World, o: ObjId) -> Judge {
    let hostility = w.obj(o).data.actor().map_or([0; crate::gang_slots::MAX_GANGS], |a| a.hostility.bytes());
    match &w.obj(o).data {
        ObjData::T16(t) => Judge { hostility, strictness: t.f_70, cases: i32s(&t.f_74[..]) },
        _ => Judge { hostility, ..Judge::default() },
    }
}

fn gang_index_of(w: &World, id: ObjId) -> Option<u8> {
    w.gangs.iter().position(|g| g.boss == id).map(|i| i as u8)
}

fn accused(w: &World, p: ObjId) -> Accused {
    let d = &w.obj(p).data;
    let hb = d.hood_base();
    let flags = hb.map_or(0, |h| h.flags);
    let gang = one(w, p, "+0x74").map(|g| gang_index_of(w, g).unwrap_or((flags & 0x1F) as u8));
    Accused {
        arrested: flags & 0x80 != 0,
        squealer: flags & 0x40 != 0,
        dead: d.life_state() == Some(2),
        loyalty: hb.map_or(0, |h| h.loyalty),
        gang,
        boss: matches!(d, ObjData::Gang(_)),
    }
}

/// 0x485030 checks each member immediately before 0x6D87A0. Sacking an
/// earlier defendant can lower the loyalty of others in the same gang.
fn check_prosecution(w: &mut World, p: ObjId, ev: &TrialEvent, c: &trial::CourtConsts) {
    let member = accused(w, p);
    let (Some(g), Some(f)) = (member.gang, w.lists.t22) else { return };
    if !trial::prosecutes(ev.kind, ev.judge_strictness, member.loyalty, c) {
        return;
    }
    let ObjData::T22(t) = &mut w.obj_mut(f).data else { return };
    let o = 8 * usize::from(g);
    if let Some(slot) = t.f_170.get_mut(o..o + 8) {
        if i32::from_le_bytes(slot[4..].try_into().unwrap()) < ev.weight {
            slot[0] = ev.kind; // The three padding bytes are untouched.
            slot[4..].copy_from_slice(&ev.weight.to_le_bytes());
        }
    }
}

/// `+0x84` of a hood-based person.
pub fn hood_flags_mut(d: &mut ObjData) -> Option<&mut u32> {
    use ObjData::*;
    Some(match d {
        T1A(p) => &mut p.base.flags,
        T1B(p) => &mut p.base.flags,
        T1C(p) => &mut p.base.base.flags,
        Hood(p) => &mut p.base.flags,
        Gang(p) => &mut p.base.flags,
        T1F(p) => &mut p.base.base.base.flags,
        _ => return None,
    })
}

/// `Court_cases_week` 0x484CF0 on the World: `Court_progress_week` 0x485030 for every case in list order
/// ([`trial::progress_case`], verdict [`trial::verdict`], one or two draws per verdict), then cases are opened for
/// state-5 events and closed for dropped (state-3) ones (police list, then FBI list; [`sync`]).
///
/// A convicted gang member leaves his gang (`Gang_remove_member` 0x6D87A0 = [`crate::actions::sack`]: loyalty −2
/// for all when he had `+0x84 & 0x200000`, out of the accountant / lawyer slot or the lists, released with
/// hostility +64), keeps his gang bits and moves from list `+0x124` to the jail `+0x1A4`. A lieutenant / gangster
/// leaves as a new plain hood copy (for hire in `+0x124`); his old, retired object is what is jailed (bug GL3,
/// [`court_cases_week_opts`]; emulator golden `run20_courts_convict`).
/// A case whose closing countdown ends is removed by `CourtCase_remove` 0x4849C0 ([`case_remove_people`], bug GL2).
pub fn court_cases_week(w: &mut World, fix_gl1: bool) -> CourtWeek {
    court_cases_week_with(w, fix_gl1, false)
}

/// [`court_cases_week`] with the switch for bug GL2 ([`case_remove_people`]).
pub fn court_cases_week_with(w: &mut World, fix_gl1: bool, fix_gl2: bool) -> CourtWeek {
    court_cases_week_opts(w, fix_gl1, fix_gl2, false)
}

/// [`court_cases_week_with`] with the switch for bug GL3 (a convicted lieutenant / gangster: his old, retired
/// object goes to the jail, his new plain-hood copy stays for hire). `fix_gl3` jails the copy instead: it leaves
/// list `+0x124`, goes to the jail `+0x1A4` and takes the old object's place in the event's perpetrators (so
/// `CourtCase_remove` 0x4849C0 later releases it).
pub fn court_cases_week_opts(w: &mut World, fix_gl1: bool, fix_gl2: bool, fix_gl3: bool) -> CourtWeek {
    let mut rep = CourtWeek::default();
    let mut cases = cases_of(w);
    rep.cases = cases.len() as u32;
    let consts = trial::COURT_CONSTS;
    let attorneys = w.lists.t16.clone();
    let mut k = 0;
    while k < cases.len() {
        let ev = find_event(w, cases[k].0.police, cases[k].0.event);
        let mut te = ev.map(|e| {
            let ObjData::CrimeEvent(d) = &w.obj(e).data else { unreachable!() };
            let investigator = one(w, e, "+0x2C").and_then(|i| match &w.obj(i).data {
                ObjData::T12(t) => Some(t.base.f_70),
                ObjData::T14(t) => Some(t.base.f_70),
                _ => None,
            });
            TrialEvent {
                state: d.bits_14a,
                kind: d.crime_type,
                people: linked(w, e, "+0x10").iter().map(|&p| accused(w, p)).collect(),
                kind20: d.owner as i32,
                investigator,
                judge_strictness: one(w, e, "+0x34").map(|j| judge_of(w, j).strictness),
                weight: d.evidence as i32,
            }
        });
        let mut rng = w.rng;
        let mut picked: Option<usize> = None;
        let res = {
            let wr: &World = w;
            trial::progress_case(&mut cases[k].0, te.as_mut(), &consts, fix_gl1, |t| {
                let e = ev.expect("verdict needs the event");
                let p0 = linked(wr, e, "+0x10").first().copied();
                let jury: Vec<[u8; crate::gang_slots::MAX_GANGS]> = linked(wr, e, "+0x3C")
                    .iter()
                    .map(|&j| wr.obj(j).data.actor().map_or([0; crate::gang_slots::MAX_GANGS], |a| a.hostility.bytes()))
                    .collect();
                let g = p0.map(|p| (wr.obj(p).data.hood_base().map_or(0xF, |h| h.flags) & 0x1F) as u8);
                let lawyer = g.filter(|&g| usize::from(g) < wr.gang_bytes()).and_then(|g| {
                    let boss = wr.gangs.get(usize::from(g))?.boss;
                    let l = wr.obj(boss).child_list("t1b").first().copied()?;
                    wr.obj(l).data.hood_base().map(|h| h.intelligence)
                });
                let judges: Vec<Judge> = attorneys.iter().map(|&a| judge_of(wr, a)).collect();
                let vin = VerdictIn {
                    found: true,
                    event_state: t.state,
                    accused_gang: g,
                    jury: &jury,
                    judge: one(wr, e, "+0x34").map(|j| judge_of(wr, j)),
                    weight: t.weight,
                    lawyer,
                };
                let (v, pk) = trial::verdict(&vin, &judges, &consts, &mut rng);
                picked = pk;
                if let Some(i) = pk {
                    t.judge_strictness = Some(judges[i].strictness);
                }
                v
            })
        };
        w.rng = rng;
        let (Some(e), Some(te)) = (ev, te) else {
            rep.closed += 1;
            k += 1;
            continue;
        };
        // The picked judge: event +0x34 and its counter +0x74 + 4·room.
        if let Some(i) = picked {
            let room = match &w.obj(e).data {
                ObjData::CrimeEvent(d) => usize::from(d.room),
                _ => 0,
            };
            set_link(w, e, "+0x34", Some(attorneys[i]));
            if let ObjData::T16(t) = &mut w.obj_mut(attorneys[i]).data {
                // Room 0xF writes past the counters in the original (bug GP3, docs/BUGS.md: heap corruption, latent):
                // decided run 48 b, not reproduced (nothing is written for rooms >= 4).
                if room < 4 {
                    let v = i32::from_le_bytes(t.f_74[4 * room..4 * room + 4].try_into().unwrap()) + 1;
                    t.f_74[4 * room..4 * room + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        set_event_state(w, e, te.state);
        let perps = linked(w, e, "+0x10");
        for (p, a) in perps.iter().zip(&te.people) {
            if let Some(f) = hood_flags_mut(&mut w.obj_mut(*p).data) {
                *f = (*f & !0xC0) | if a.arrested { 0x80 } else { 0 } | if a.squealer { 0x40 } else { 0 };
            }
        }
        match res {
            Progress::Closed | Progress::Lost => rep.closed += 1,
            Progress::Trial => rep.trials += 1,
            Progress::Verdict(conv) => {
                rep.verdicts += 1;
                rep.convicted += conv.jailed.len() as u32;
                for &i in &conv.jailed {
                    let mut p = perps[i];
                    // Gang_remove_member 0x6D87A0 (arrest bit already cleared, so 0x668AD0 is not reached), then
                    // the person's gang bits +0x84 & 0x1F are put back (0x485030 keeps them for the jail).
                    if let Some(g) = one(w, p, "+0x74") {
                        check_prosecution(w, p, &te, &consts);
                        let bits = w.obj(p).data.hood_base().map_or(0xF, |h| h.flags & 0x1F);
                        let before = w.lists.mixed_a.clone();
                        if crate::actions::sack(w, g, p) {
                            rep.left_gang += 1;
                        }
                        // A lieutenant (0x48D500) / gangster (0x4D93F0) leaves as a new plain hood copy released to
                        // list +0x124 and his old object is retired (vtable +8, not freed). 0x485030 keeps working
                        // on the old pointer of the event's array: its bits are put back, it is not in +0x124, and
                        // it is jailed; the copy stays for hire (bug GL3; emulator golden run20_courts_convict).
                        let copy = w.lists.mixed_a.iter().copied().find(|q| *q != p && !before.contains(q));
                        if let (Some(c), true) = (copy, matches!(w.obj(p).class, crate::world::Class::T1F | crate::world::Class::T1C)) {
                            rep.jailed_replaced += 1;
                            if fix_gl3 {
                                if let Some(l) = w.obj_mut(e).links.iter_mut().find(|l| l.field == "+0x10" && l.target == Ref::To(p)) {
                                    l.target = Ref::To(c);
                                }
                                p = c;
                            }
                        }
                        if let Some(f) = hood_flags_mut(&mut w.obj_mut(p).data) {
                            *f = (*f & !0x1F) | bits;
                        }
                    }
                    w.lists.mixed_a.retain(|&x| x != p);
                    if !w.lists.mixed_b.contains(&p) {
                        w.lists.mixed_b.push(p);
                    }
                }
                for &i in &conv.bosses {
                    if let ObjData::Gang(g) = &mut w.obj_mut(perps[i]).data {
                        g.out_of_game = 1;
                    }
                }
            }
            Progress::Removed => {
                rep.removed += 1;
                rep.released += case_remove_people(w, e, fix_gl2);
                cases.remove(k);
                // `CourtCase_remove` 0x4849C0 resets the list cursor to the head for its own work. On return,
                // `List_remove` 0x4A1740 has put that cursor on the removed node's successor, and the outer
                // `Court_progress_week` 0x485030 advances once more: the successor is skipped after *every*
                // removal, not only after a removed head. Measured: a shipped save's week 8, case ids 610 and
                // 161 removed -> ids 53 and 495 remain; id 495 must not be processed.
                k = next_case_after_removal(k);
                continue;
            }
            _ => {}
        }
        k += 1;
    }
    // Opening / closing cases.
    for police in [true, false] {
        let Some(owner) = (if police { w.lists.t21 } else { w.lists.t22 }) else { continue };
        let events: Vec<ObjId> = w.obj(owner).child_list("events").to_vec();
        for e in events {
            if w.is_removed(e) {
                continue;
            }
            let ObjData::CrimeEvent(d) = &w.obj(e).data else { continue };
            let (id, owner_f) = (d.event_id, d.owner);
            let pos = cases.iter().position(|(c, _)| c.event == id);
            match sync(event_state(w, e), pos.is_some()) {
                Sync::Open => {
                    cases.push((CourtCase::new(id, owner_f == 0), 0));
                    rep.opened += 1;
                }
                Sync::Close => {
                    set_event_state(w, e, 7);
                    cases[pos.unwrap()].0.close();
                    rep.closed += 1;
                }
                Sync::Nothing => {}
            }
        }
    }
    store_cases(w, &cases);
    rep
}

/// The court cases of the World (chunk 16, game `+0x6F20`) in list order, with the "handled by Court Cases" byte
/// `+8` (gang_ai_handlers2.md).
pub fn court_cases(w: &World) -> Vec<(CourtCase, u8)> {
    cases_of(w)
}

/// Sets byte `+8` of case `k` (Court Cases 0x4B2E90 marks the cases it made an A Case for).
pub fn set_case_handled(w: &mut World, k: usize) {
    if let Some(e) = w.game.chunk16.get_mut(k) {
        e.b8 = 1;
    }
}

/// The crime event of case `k` (0x485BD0: looked up in the police or FBI list by case `+2` / `+4`).
pub fn case_event(w: &World, k: usize) -> Option<ObjId> {
    let (c, _) = cases_of(w).get(k).copied()?;
    find_event(w, c.police, c.event)
}

/// `Court_verdict` 0x484670 on case `k` of the World as called from Court Cases through 0x485B10 (one or two
/// draws, the judge picked and stored: event `+0x34`, its `+0x74 + 4 room` counter + 1). No event → 1 (acquitted,
/// as [`trial::verdict`] when the event is not found). Emulator golden on a real case (run 49 b4,
/// tests/run49_b4_verdict.rs, tools/run49_b4_verdict.py): police event 181 of `Week 25.011` with three arrested
/// perpetrators and a juror, convicted with a lawyer (one draw) and acquitted with no gang (two draws); verdict,
/// draws, the judge picked and his counter match. The run35_chain week goldens (draw-exact) also meet it twice on a
/// found case (probe, run 49 b4).
pub fn case_verdict(w: &mut World, k: usize) -> u8 {
    let Some(e) = case_event(w, k) else { return trial::ACQUITTED };
    let consts = trial::COURT_CONSTS;
    let attorneys = w.lists.t16.clone();
    let (state, weight, room) = match &w.obj(e).data {
        ObjData::CrimeEvent(d) => (d.bits_14a, d.evidence as i32, usize::from(d.room)),
        _ => return trial::ACQUITTED,
    };
    let p0 = linked(w, e, "+0x10").first().copied();
    let jury: Vec<[u8; crate::gang_slots::MAX_GANGS]> = linked(w, e, "+0x3C")
        .iter()
        .map(|&j| w.obj(j).data.actor().map_or([0; crate::gang_slots::MAX_GANGS], |a| a.hostility.bytes()))
        .collect();
    let g = p0.map(|p| (w.obj(p).data.hood_base().map_or(0xF, |h| h.flags) & 0x1F) as u8);
    let lawyer = g.filter(|&g| usize::from(g) < w.gang_bytes()).and_then(|g| {
        let boss = w.gangs.get(usize::from(g))?.boss;
        let l = w.obj(boss).child_list("t1b").first().copied()?;
        w.obj(l).data.hood_base().map(|h| h.intelligence)
    });
    let judges: Vec<Judge> = attorneys.iter().map(|&a| judge_of(w, a)).collect();
    let vin = VerdictIn { found: true, event_state: state, accused_gang: g, jury: &jury, judge: one(w, e, "+0x34").map(|j| judge_of(w, j)), weight, lawyer };
    let mut rng = w.rng;
    let (v, picked) = trial::verdict(&vin, &judges, &consts, &mut rng);
    w.rng = rng;
    if let Some(i) = picked {
        set_link(w, e, "+0x34", Some(attorneys[i]));
        if let ObjData::T16(t) = &mut w.obj_mut(attorneys[i]).data {
            if room < 4 {
                let v = i32::from_le_bytes(t.f_74[4 * room..4 * room + 4].try_into().unwrap()) + 1;
                t.f_74[4 * room..4 * room + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
    }
    v
}

/// Whether a court case exists for event id `id` (`CourtCases_find` 0x485800; [`crate::crime_events::update`]'s
/// `has_case`).
pub fn has_case(w: &World, id: u32) -> bool {
    w.game.chunk16.iter().any(|e| e.v4 == id)
}

/// The outer walk's next index after `List_remove` and its own one-step advance.
fn next_case_after_removal(k: usize) -> usize {
    k + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0x485030 calls 0x6D87A0 between defendants. The latter can lower the next
    /// member's loyalty, changing the FBI referral even within a single verdict.
    #[test]
    #[ignore = "requires the installed Scene1 scenario"]
    fn conviction_tests_loyalty_after_the_previous_sacking() {
        use crate::world::Class;
        use formats::save::objects::person::CrimeEvent;

        let dir = formats::GameDir::locate(&[]).expect("game installation");
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let mut base = World::from_save(save, tables);
        let boss = base.gangs[0].boss;
        let fbi = base.lists.t22.unwrap();
        let judge = base.lists.t16[0];
        let ObjData::T16(t) = &mut base.obj_mut(judge).data else { unreachable!() };
        t.f_70 = 160;
        let ObjData::T22(t) = &mut base.obj_mut(fbi).data else { unreachable!() };
        t.f_170[..8].fill(0);
        let id = base.event_counter;
        let ev = CrimeEvent {
            pos: base.obj(boss).data.entity().unwrap().pos.clone(), crime_type: 0x2e, event_id: id,
            bits_14a: 5, bits_14b: 0, bits_14c: 0, evidence: 255, weeks_left: 4, owner: 1, f_07: 0, room: 0,
        };
        let e = base.add_object(Class::CrimeEvent, ObjData::CrimeEvent(Box::new(ev)), Some((fbi, "events")));
        set_link(&mut base, e, "+0x34", Some(judge));
        let jurors: Vec<_> = base.objects.iter().enumerate().filter(|(_, o)| o.class == Class::Civilian)
            .take(12).map(|(i, _)| ObjId(i as u32)).collect();
        assert_eq!(jurors.len(), 12);
        for (i, j) in jurors.into_iter().enumerate() {
            base.obj_mut(e).links.push(Link { field: "+0x3C", at: [i as u32, 0, 0], target: Ref::To(j) });
        }
        let template = base.objects.iter().find(|o| o.class == Class::Hood).unwrap().data.clone();
        let perps = [0, 1].map(|i| {
            let mut data = template.clone();
            data.actor_mut().unwrap().game_id = base.new_game_id();
            let p = base.add_object(Class::Hood, data, Some((boss, "hoods_a")));
            set_link(&mut base, p, "+0x74", Some(boss));
            base.obj_mut(e).links.push(Link { field: "+0x10", at: [i, 0, 0], target: Ref::To(p) });
            p
        });
        base.game.chunk16.push(Chunk16Entry { b: [1, 1, 0, 0], b8: 0, v4: id });
        for fixed in [false, true] {
            for (penalty, loyalty, referral) in [(false, 60, false), (true, 62, false), (true, 60, true)] {
                let mut w = base.clone();
                for (i, p) in perps.into_iter().enumerate() {
                    let h = crate::actions::hb_mut(&mut w.obj_mut(p).data).unwrap();
                    h.flags = 0xc0 | if penalty && i == 0 { 0x200000 } else { 0 };
                    h.loyalty = if i == 0 { 180 } else { loyalty };
                }
                let result = court_cases_week_opts(&mut w, fixed, fixed, fixed);
                assert_eq!((result.convicted, result.left_gang), (2, 2));
                assert_eq!(w.obj(perps[1]).data.hood_base().unwrap().loyalty, loyalty - 2 * u8::from(penalty));
                let ObjData::T22(t) = &w.obj(fbi).data else { unreachable!() };
                let weight = i32::from_le_bytes(t.f_170[4..8].try_into().unwrap());
                assert_eq!((t.f_170[0], weight), if referral { (0x2e, 255) } else { (0, 0) });
            }
        }
    }

    /// GL3's original jailed lieutenant cannot be read by the mixed-hood loader. The game defaults enable
    /// fix_gl3; that mode must jail the released plain-hood copy and produce a reloadable save instead.
    #[test]
    fn gl3_fixed_conviction_saves_and_reloads_the_plain_hood_copy() {
        use crate::world::Class;
        use formats::save::objects::person::CrimeEvent;
        let Ok(dir) = formats::GameDir::locate(&[]) else { return };
        let Ok(tables) = formats::tables::Tables::load(&dir) else { return };
        let Ok(files) = std::fs::read_dir(dir.path("Saved Games")) else { return };
        let fixture = files.flatten().find_map(|f| {
            let save = formats::save::parse(&std::fs::read(f.path()).ok()?).ok()?;
            let raw = save.raw.clone();
            let w = World::from_save(save, tables.clone());
            let boss = w.gangs.first()?.boss;
            let lt = *w.obj(boss).child_list("t1f_a").first()?;
            let police = w.lists.t21?;
            let jurors: Vec<_> = w.objects.iter().enumerate().filter(|(_,o)| matches!(o.data, ObjData::Civilian(_)))
                .take(12).map(|(i,_)| ObjId(i as u32)).collect();
            (jurors.len() == 12).then_some((w, raw, lt, police, jurors))
        });
        let Some((mut base, raw, lt, police, jurors)) = fixture else { return };
        let game_id = base.obj(lt).game_id.unwrap();
        *hood_flags_mut(&mut base.obj_mut(lt).data).unwrap() |= 0x80;
        // After loading, the counter is the number of events. An existing
        // police event can already have that ID and win the first-match
        // lookup at 0x5785E0. Give this synthetic trial an unambiguous ID.
        let mut id = base.event_counter;
        while find_event(&base, true, id).is_some() || has_case(&base, id) {
            id = id.wrapping_add(1);
        }
        base.event_counter = id.wrapping_add(1);
        let ev = CrimeEvent { pos: base.obj(lt).data.entity().unwrap().pos.clone(), crime_type: 17,
            event_id: id, bits_14a: 5, bits_14b: 0, bits_14c: 0, evidence: 255, weeks_left: 4,
            owner: 0, f_07: 0, room: 0 };
        let e = base.add_object(Class::CrimeEvent, ObjData::CrimeEvent(Box::new(ev)), Some((police,"events")));
        base.obj_mut(e).links.push(crate::world::Link { field: "+0x10", at: [0;3], target: Ref::To(lt) });
        for (i,j) in jurors.into_iter().enumerate() {
            base.obj_mut(j).data.actor_mut().unwrap().hostility[0] = 255;
            base.obj_mut(e).links.push(crate::world::Link { field: "+0x3C", at: [i as u32,0,0], target: Ref::To(j) });
        }
        base.game.chunk16.push(formats::save::misc::Chunk16Entry { b: [1,1,1,255], b8: 0, v4: id });
        assert_eq!(case_event(&base, base.game.chunk16.len() - 1), Some(e));
        for fixed in [false,true] {
            let mut w = base.clone();
            let result = court_cases_week_opts(&mut w,false,false,fixed);
            assert!(result.jailed_replaced > 0, "the fixture must convict the lieutenant");
            let prisoner = *w.lists.mixed_b.iter().find(|&&p| w.obj(p).game_id == Some(game_id)).unwrap();
            assert_eq!(w.obj(prisoner).class, if fixed { Class::Hood } else { Class::T1F });
            if fixed {
                assert!(linked(&w,e,"+0x10").contains(&prisoner));
                assert!(!w.lists.mixed_a.contains(&prisoner), "the fixed prisoner cannot remain for hire");
            }
            let saved = w.game_save(raw.clone());
            let packed = formats::save::write::write_packed(&formats::save::write_chunks::chunks(&saved)).unwrap();
            let parsed = formats::save::parse(&packed);
            let reloaded = World::from_save(parsed.expect("GL7 save safety must keep both policies reloadable"), tables.clone());
            if fixed {
                assert!(reloaded.lists.mixed_b.iter().any(|&p| reloaded.obj(p).class == Class::Hood && reloaded.obj(p).game_id == Some(game_id)));
            } else {
                // Original GL3 gameplay remains selectable, but GL7 never writes an unreadable mixed list.
                assert!(!reloaded.lists.mixed_b.iter().any(|&p| reloaded.obj(p).game_id == Some(game_id)));
            }
        }
    }

    #[test]
    fn every_removal_skips_its_successor() {
        let mut cases = vec![610, 53, 161, 495];
        let mut removed = Vec::new();
        let mut k = 0;
        // The measured week-8 sequence: remove ids 610 and 161; ids 53 and 495 must survive.
        for _ in 0..2 {
            removed.push(cases[k]);
            cases.remove(k);
            k = next_case_after_removal(k);
        }
        assert_eq!(removed, [610, 161]);
        assert_eq!(k, 2);
        assert_eq!(cases, [53, 495]);
    }

    #[test]
    fn sync_rules() {
        assert_eq!(sync(5, false), Sync::Open);
        assert_eq!(sync(5, true), Sync::Nothing);
        assert_eq!(sync(3, true), Sync::Close);
        assert_eq!(sync(3, false), Sync::Nothing);
        assert_eq!(sync(0x25, false), Sync::Open); // only bits 0-4 count
        assert_eq!(closed_event_word(0x1B), 0x07);
        assert_eq!(closed_event_word(0xFFFF_FF1D), 0xFFFF_FF07);
        let mut c = CourtCase::new(42, true);
        assert_eq!((c.state, c.weeks, c.police, c.event), (0, 4, true, 42));
        c.close();
        assert_eq!((c.state, c.weeks, c.verdict), (3, 1, 3));
    }
}
