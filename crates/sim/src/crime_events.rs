// SPDX-License-Identifier: GPL-3.0-or-later
//! Crime events: what the police / FBI know about a crime, from the report to the court (docs/systems/crime_events.md).
//!
//! An event (0x48 bytes, `CrimeEvent_new` 0x722DF0) is created when a hood commits a crime (`Hood_commit_crime`
//! 0x4DB700 / 0x7615F0 → `Police_new_event` 0x573880), when the police find a wanted accountant in custody
//! (tax evasion, 0x25), or by the FBI (raids on a gang boss, laundering, rackets). It is advanced once a week by
//! its owner's weekly method (police 0x56D5E0, FBI 0x4F4340) through `CrimeEvent_week` 0x723DA0 →
//! [`update`] (0x723FC0), and by the investigator's weekly method ([`detective_week`] 0x7425E0,
//! [`fbi_leader_solves`] 0x580DC4).
//!
//! The model here uses indices into a `people` slice instead of pointers; [`Person`] keeps only the fields the
//! crime-event code reads or writes.

use crate::rng::GameRng;

/// Event states (`+0x14` bits 0–4). The weekly report calls them pending, under investigation, dropped,
/// solved, in court and queued for deletion (6 and 7).
pub mod state {
    /// Reported, no investigator yet.
    pub const PENDING: u8 = 1;
    /// An investigator (`+0x2C`) works on it.
    pub const INVESTIGATING: u8 = 2;
    /// Dropped: deleted when the timer `+0x28` runs out (owner's weekly loop).
    pub const DROPPED: u8 = 3;
    /// Solved: the perpetrators are wanted (`+0x84 |= 0x40`), a jury is drawn; goes to court at the first arrest.
    pub const SOLVED: u8 = 4;
    /// In court (a court case with the event's id exists; `sim::court_week`, `sim::trial`).
    pub const IN_COURT: u8 = 5;
    /// The court case is over and removed: the owner deletes the event.
    pub const DELETE: u8 = 6;
    /// Verdict given / case closed; kept until the case is removed.
    pub const CLOSED: u8 = 7;
}

/// Person flag bits used here (`+0x84`).
pub mod flag84 {
    pub const GANG_MASK: u32 = 0x1F;
    pub const WANTED: u32 = 0x40;
    pub const ARRESTED: u32 = 0x80;
}

/// The fields of a person (any class) that crime events touch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Person {
    /// Life state, bits 27–29 of `+0x24` (0 alive, 3 replaced …).
    pub life: u8,
    /// `+0x24` bit 0x8000: sitting on a jury (set by [`CrimeEvent::add_juror`]).
    pub on_jury: bool,
    /// `+0x64` bit 0x10000: a witness of some event.
    pub witness: bool,
    /// `+0x84`: gang bits 0–4 (0xF = none), [`flag84::WANTED`], [`flag84::ARRESTED`].
    pub f84: u32,
    /// `+0x7C` suspicion.
    pub suspicion: i16,
    /// `+0x74 != null`: the person belongs to a gang object.
    pub in_gang: bool,
    /// `Actor_hostility` (byte `+0x18 + g`) / `Actor_fear` (byte `+0x1C + g`) towards gangs 0..3 (0 for g ≥ 4).
    /// Run 82 z: 8 wide (gangs 4..7 of a game of more gangs; 0 in a game of up to four gangs).
    pub hostility: [u8; 8],
    pub fear: [u8; 8],
}

impl Person {
    pub fn gang(&self) -> u8 {
        (self.f84 & flag84::GANG_MASK) as u8
    }
    fn hostility_to(&self, g: u8) -> i32 {
        if g < 8 { i32::from(self.hostility[g as usize]) } else { 0 }
    }
    fn fear_of(&self, g: u8) -> i32 {
        if g < 8 { i32::from(self.fear[g as usize]) } else { 0 }
    }
}

/// A judge (type 0x15, game list `+0xE4`, case counters `+0x70 + 4·g`) or an attorney (type 0x16, list `+0x104`,
/// counters `+0x74 + 4·g`). The load used to pick one is the sum of the four counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Officer {
    /// Run 82 z: [`crate::gang_slots::MAX_GANGS`] wide (gangs past the count of the [`Court`] stay 0).
    pub cases: [i32; crate::gang_slots::MAX_GANGS],
}

impl Officer {
    pub fn load(&self) -> i32 {
        self.cases.iter().sum()
    }
}

/// First officer with the smallest load (start 9999, strict `<`); the scan **stops as soon as the best load is 0**
/// (later officers with a negative load are not seen). Same rule for judges (0x723FC0) and attorneys (also
/// `Judge_pick` 0x7252A0, which trial.md calls the judge — it scans the attorney list `+0x104`).
pub fn pick_officer(list: &[Officer]) -> Option<usize> {
    let mut best = 9999;
    let mut found = None;
    for (i, o) in list.iter().enumerate() {
        if o.load() < best {
            best = o.load();
            found = Some(i);
        }
        if best == 0 {
            break;
        }
    }
    found
}

/// One crime event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrimeEvent {
    /// `+0`, `+2`: tile of the crime (anchor tile of a building).
    pub x: i16,
    pub y: i16,
    /// `+6`: crime type (crime.txt row).
    pub kind: u8,
    /// `+8`: id (global counter 0x7BFC4C).
    pub id: u32,
    /// `+0x0C` / `+0x10`: perpetrators (at most 10).
    pub perps: Vec<usize>,
    /// `+0x14` bits 0–4.
    pub state: u8,
    /// `+0x14` bits 5–6: starts at 2, counted down each week by 0x723DA0; read by the newspaper (0x598140 Crimes
    /// items and the headlines: only events with age != 0, i.e. of the last two weeks).
    pub age: u8,
    /// `+0x14` bit 7: already announced to the gangs that can see the tile (0x6EFB60).
    pub announced: bool,
    /// `+0x18` / `+0x1C`: witnesses (at most 6, 8-byte entries).
    pub witnesses: Vec<usize>,
    /// `+0x20`: 0 police event, 1 FBI event (the court case flag `+2` is `+0x20 == 0`).
    pub owner: i32,
    /// `+0x24`: evidence / seriousness, starts at crime.txt "suspicion".
    pub evidence: i32,
    /// `+0x28`: weeks left (the crime file's investigation column), decremented by every [`update`].
    pub timer: u8,
    /// `+0x2C`: investigator (police detective 0x12 / FBI leader 0x14).
    pub investigator: Option<usize>,
    /// `+0x30`: judge (index into the judge list).
    pub judge: Option<usize>,
    /// `+0x34`: attorney (index into the attorney list).
    pub attorney: Option<usize>,
    /// `+0x38` / `+0x3C`: jurors (at most 12).
    pub jurors: Vec<usize>,
    /// `+0x40`: gang of the last perpetrator added (0xF at creation) — the judge's / attorney's counter index.
    pub room: u8,
    /// `+0x44`: victim.
    pub victim: Option<usize>,
}

impl CrimeEvent {
    /// `CrimeEvent_new` 0x722DF0: state 1, age 2, `evidence` = crime.txt suspicion (byte `+0x0C`), `timer` =
    /// crime.txt investigation (byte `+0x0F`), room 0xF, position (-1, -1).
    pub fn new(kind: u8, id: u32, suspicion: u8, investigation: u8) -> CrimeEvent {
        CrimeEvent {
            x: -1,
            y: -1,
            kind,
            id,
            perps: Vec::new(),
            state: state::PENDING,
            age: 2,
            announced: false,
            witnesses: Vec::new(),
            owner: 0,
            evidence: i32::from(suspicion),
            timer: investigation,
            investigator: None,
            judge: None,
            attorney: None,
            jurors: Vec::new(),
            room: 0xF,
            victim: None,
        }
    }

    /// 0x723A10: append a perpetrator (ignored when 10 are listed); `room` = his gang bits.
    pub fn add_perp(&mut self, p: usize, people: &[Person]) {
        if self.perps.len() < 10 {
            self.perps.push(p);
            self.room = people[p].gang();
        }
    }

    /// 0x723AC0: append a witness (at most 6): `evidence += evidence / 4` (C division), witness flag set.
    pub fn add_witness(&mut self, w: usize, people: &mut [Person]) {
        if self.witnesses.len() < 6 {
            self.witnesses.push(w);
            self.evidence += self.evidence / 4;
            people[w].witness = true;
        }
    }

    /// 0x723BB0: remove a witness: `evidence -= evidence / 5`, witness flag cleared (then 0x5DDD50
    /// `Person_clear_flags_13_15`: `+0x64 &= 0xFFFF1FFF`; this model has no bits 13..15, the World version is
    /// `tick::order_chain::remove_witness` / `unwitnessed`).
    pub fn remove_witness(&mut self, w: usize, people: &mut [Person]) {
        if let Some(i) = self.witnesses.iter().position(|&x| x == w) {
            self.witnesses.remove(i);
            self.evidence -= self.evidence / 5;
            people[w].witness = false;
        }
    }

    /// 0x723C40: append a juror (at most 12) and mark him busy.
    pub fn add_juror(&mut self, c: usize, people: &mut [Person]) {
        if self.jurors.len() < 12 {
            self.jurors.push(c);
            people[c].on_jury = true;
        }
    }

    fn drop_event(&mut self) {
        self.timer = 1;
        self.state = state::DROPPED;
    }

    /// The "lost the case" penalty of several drops: if the first perpetrator belongs to a gang object, every
    /// perpetrator's suspicion goes up by `evidence / 2` (C division, stored as i16).
    fn drop_with_suspicion(&mut self, people: &mut [Person]) {
        self.drop_event();
        if let Some(&p0) = self.perps.first() {
            if people[p0].in_gang {
                let add = (self.evidence / 2) as i16;
                for &p in &self.perps {
                    people[p].suspicion = people[p].suspicion.wrapping_add(add);
                }
            }
        }
    }
}

/// What [`update`] logged (`EventLog.txt` lines, written only when the debug byte 0x7C008C is set).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Log {
    NoPerps,
    GoneToCourt,
    NoJudges,
    NoAttorneys,
    /// "couldn't arrest anyone": the timer ran out in state 4, or fewer than 12 jurors could be found.
    NoArrest,
    /// A case that went to court without a court case object: state 5 without one.
    NotInCourt,
}

/// The city around a crime event's weekly update.
pub struct Court<'a> {
    /// The gangs whose cases are counted (run 82 z: `World::gang_bytes`, 4 in a game of up to four gangs).
    pub gangs: usize,
    pub people: &'a mut [Person],
    /// Game list `+0x27C` (count `+0x288`), in list order: the jury pool.
    pub civilians: &'a [usize],
    /// Game list `+0xE4`.
    pub judges: &'a mut [Officer],
    /// Game list `+0x104`.
    pub attorneys: &'a mut [Officer],
    /// The crime file's investigation count (byte `+0x0F`, game `+0x1707 + 0x20·kind`).
    pub investigation: &'a dyn Fn(u8) -> u8,
}

/// Counter increment for a new judge / attorney. `room` ≥ 4 (no gang) is **bug GP3**: the original adds 1 to the
/// dword at `+0x70 + 4·room` (`+0x74 + …` for attorneys) — past the end of the 0x84-byte object for room 0xF.
/// Here it is not stored anywhere.
fn count_case(o: &mut Officer, room: u8, gangs: usize) {
    if usize::from(room) < gangs.clamp(4, crate::gang_slots::MAX_GANGS) {
        o.cases[room as usize] += 1;
    }
}

/// Draws jurors until there are 12 (0x723FC0 case 4): `r = rand() % civilians`, then the first civilian from
/// position r on (wrapping) that is not on a jury. Stops early when every civilian is on a jury.
fn draw_jury(ev: &mut CrimeEvent, c: &mut Court, rng: &mut GameRng) {
    let n = c.civilians.len() as i32;
    while ev.jurors.len() < 12 {
        // The original divides by zero with an empty list: not reachable in play (game list +0x27C holds the
        // city's ~1950 civilians in every shipped save and a new city fills it; run 47 V2).
        let start = rng.below(n) as usize;
        let mut i = start;
        let found = loop {
            let civ = c.civilians[i];
            i += 1;
            if i as i32 >= n {
                i = 0;
            }
            if !c.people[civ].on_jury {
                break Some(civ);
            }
            if i == start {
                break None;
            }
        };
        match found {
            Some(civ) => ev.add_juror(civ, c.people),
            None => break,
        }
    }
}

/// Picks the judge and the attorney if missing (0x723FC0 cases 4 and 5). Either missing list entry drops the
/// event with the suspicion penalty, but the code goes on (the attorney is still picked after a judge drop).
fn staff(ev: &mut CrimeEvent, c: &mut Court, log: &mut Vec<Log>) {
    if ev.judge.is_none() {
        ev.judge = pick_officer(c.judges);
        match ev.judge {
            Some(j) => count_case(&mut c.judges[j], ev.room, c.gangs),
            None => {
                log.push(Log::NoJudges);
                ev.drop_with_suspicion(c.people);
            }
        }
    }
    if ev.attorney.is_none() {
        ev.attorney = pick_officer(c.attorneys);
        match ev.attorney {
            Some(a) => count_case(&mut c.attorneys[a], ev.room, c.gangs),
            None => {
                log.push(Log::NoAttorneys);
                ev.drop_with_suspicion(c.people);
            }
        }
    }
}

/// `CrimeEvent_update` 0x723FC0, once a week (after the clean-up 0x724770, which is not modelled here: it removes
/// dead perpetrators, witnesses and jurors and follows "replaced" hoods to their new object).
/// `has_case`: a court case with this event's id exists (`CourtCases_find` 0x485800; only asked in state 5).
/// `investigator_alive`: `+0x2C` is set and its life state is 0 (state 2 only).
/// Random numbers: one `rand()` per juror drawn (state 4 only).
pub fn update(ev: &mut CrimeEvent, c: &mut Court, rng: &mut GameRng, has_case: bool, investigator_alive: bool) -> Vec<Log> {
    let mut log = Vec::new();
    if let Some(v) = ev.victim {
        if ev.state != state::DROPPED && ev.perps.contains(&v) {
            ev.drop_event();
        }
    }
    if ev.perps.is_empty() && ev.state != state::CLOSED && ev.state != state::DROPPED {
        log.push(Log::NoPerps);
        ev.drop_event();
    }
    match ev.state {
        state::INVESTIGATING => {
            if (ev.owner == 0 || ev.owner == 1) && !investigator_alive {
                ev.state = state::PENDING;
            }
        }
        state::DROPPED => ev.timer = 1,
        state::SOLVED => {
            if ev.timer != 0 {
                draw_jury(ev, c, rng);
            }
            if ev.timer == 0 || ev.jurors.len() != 12 {
                log.push(Log::NoArrest);
                ev.drop_with_suspicion(c.people);
            } else {
                let mut arrested = 0;
                for &p in &ev.perps {
                    let f = c.people[p].f84;
                    c.people[p].f84 = f | flag84::WANTED;
                    if f & flag84::ARRESTED != 0 {
                        arrested += 1;
                    }
                }
                if arrested > 0 {
                    log.push(Log::GoneToCourt);
                    ev.state = state::IN_COURT;
                    staff(ev, c, &mut log);
                    ev.timer = (c.investigation)(ev.kind);
                }
            }
        }
        state::IN_COURT => {
            if !has_case {
                log.push(Log::NotInCourt);
                ev.drop_event();
            } else {
                staff(ev, c, &mut log);
            }
        }
        _ => {}
    }
    ev.timer = ev.timer.wrapping_sub(1);
    log
}

/// Which crime types get the weekly update at all (0x723DA0's switch): 0, 3–0x25, 0x29, 0x2C–0x3C. For 0x2C–0x39
/// (rackets) the business check 0x723E50 runs first ([`racket_still_there`]). Other types (1, 2, 0x26–0x28,
/// 0x2A, 0x2B, ≥ 0x3D) are never updated (their timer never moves).
pub fn is_updated(kind: u8) -> bool {
    matches!(kind, 0 | 3..=0x25 | 0x29 | 0x2C..=0x3C)
}

static FIX_GP8: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `--fix-bug GP8` (docs/BUGS.md): the racket check knows the card game, dice game and grifting events too.
pub fn set_fix_gp8(on: bool) {
    FIX_GP8.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn fix_gp8() -> bool {
    FIX_GP8.load(std::sync::atomic::Ordering::Relaxed)
}

/// The racket events 0x4F7750 makes but 0x723E50 has no entry for (bug GP8): card game 0x2D (business type 0),
/// dice game 0x30 (3), grifting 0x33 (5).
pub fn racket_business_gp8(kind: u8) -> Option<u8> {
    match kind {
        0x2D => Some(0),
        0x30 => Some(3),
        0x33 => Some(5),
        _ => None,
    }
}

/// 0x723E50's table: business type (tile `+0x54` of a kind-2 tile) that a racket event `kind` needs.
pub fn racket_business(kind: u8) -> Option<u8> {
    Some(match kind {
        0x2E => 1,
        0x2F => 2,
        0x32 => 4,
        0x34 => 6,
        0x35 => 7,
        0x31 => 8,
        0x36 => 9,
        0x38 => 11,
        0x39 => 12,
        0x37 => 14,
        _ => return None,
    })
}

/// 0x723E50 for racket events (0x2C–0x39): whether the business at the event's tile is still of the right type.
/// If not, the event is dropped (timer 1). Then a state-2 event without a living investigator goes back to 1;
/// otherwise the timer must not be 0 (else dropped for lack of time) and is decremented — on top of the decrement
/// in [`update`], so racket timers run at double speed. Returns the log flag "dropped, no more time".
/// Types 0x2C, 0x2D, 0x30 and 0x33 have no business type in the table and are dropped on their first update
/// (run 49 d4 probe: 0x2D / 0x30 / 0x33 are created every week for illegal business types 0 / 3 / 5 by
/// `crate::kind2_week::racket_event_type` (0x4F7750) and sit in the emulator saves of re/extract/state; 0x2C has no
/// business type there and is never created).
///
/// Bug GP8: so the FBI never investigates a card game, dice game or grifting business. `--fix-bug GP8` gives
/// those three their business types (0, 3, 5: the inverse of 0x4F7750's switch), so they go on like the others.
pub fn racket_week(ev: &mut CrimeEvent, business_at_tile: Option<u8>, investigator_alive: bool) -> bool {
    let need = racket_business(ev.kind).or(if fix_gp8() { racket_business_gp8(ev.kind) } else { None });
    let ok = matches!((need, business_at_tile), (Some(a), Some(b)) if a == b);
    if !ok {
        ev.drop_event();
    }
    if ev.state == state::INVESTIGATING {
        if !investigator_alive {
            ev.state = state::PENDING;
        }
        return false;
    }
    if ev.timer == 0 {
        ev.drop_event();
        return true;
    }
    ev.timer -= 1;
    false
}

/// Result of an investigator's weekly look at his event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Investigation {
    /// The event names another investigator: dropped.
    NotMine,
    /// Detective on the gang's payroll (`+0x90` bit g, 0x51B2C0): dropped.
    OnPayroll,
    /// State 4: the timer is reset to crime.txt investigation, the investigator is released.
    Solved,
    /// Not solved and the timer is 0: dropped.
    OutOfTime,
    /// Keeps investigating.
    Continue,
    /// The event was already dropped.
    AlreadyDropped,
}

/// Bug fixes for [`detective_week`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DetectiveFixes {
    /// GP1: a witness withdraws when `hostility - fear + skill/4 <= 0` (the original removes the others).
    pub gp1: bool,
    /// GP2: do not skip the witness after one that was removed.
    pub gp2: bool,
    /// GP7: the police weekly's walk of a detective list goes on after a dissolved detective
    /// (`police_week::detectives_week_with`).
    pub gp7: bool,
}

/// The crime-event part of the police detective's weekly method (type 0x12, vtable `+0x50` = 0x7425E0, block
/// 0x742FE4..0x74325F). `det` is the detective (index into `people` as stored in `+0x2C`), `skill` his byte
/// `+0x70`, `payroll(g)` his `+0x90` bit for gang g (0 for g ≥ 4). One `rand()` when witnesses remain.
#[allow(clippy::too_many_arguments)]
pub fn detective_week(
    ev: &mut CrimeEvent,
    people: &mut [Person],
    det: usize,
    skill: u8,
    payroll: impl Fn(u8) -> bool,
    investigation: u8,
    rng: &mut GameRng,
    fixes: DetectiveFixes,
) -> Investigation {
    let mut res = Investigation::Continue;
    if ev.investigator != Some(det) {
        ev.drop_event();
        res = Investigation::NotMine;
    }
    if ev.state == state::DROPPED {
        return if res == Investigation::NotMine { res } else { Investigation::AlreadyDropped };
    }
    let g = ev.perps.first().map_or(0xF, |&p| people[p].gang());
    if payroll(g) {
        ev.drop_event();
        return Investigation::OnPayroll;
    }
    let mut i = 0;
    while i < ev.witnesses.len() {
        let w = ev.witnesses[i];
        let v = people[w].hostility_to(g) - people[w].fear_of(g) + i32::from(skill >> 2);
        let withdraws = if fixes.gp1 { v <= 0 } else { v > 0 };
        if withdraws {
            ev.remove_witness(w, people);
            ev.evidence = ev.evidence.wrapping_mul(20) / 100;
            if fixes.gp2 {
                continue;
            }
        }
        i += 1;
    }
    let solved = !ev.witnesses.is_empty() && ev.evidence.wrapping_add(i32::from(skill) + rng.below(50)) > 300;
    if solved {
        ev.state = state::SOLVED;
        ev.timer = investigation;
        Investigation::Solved
    } else if ev.timer == 0 {
        ev.drop_event();
        Investigation::OutOfTime
    } else {
        Investigation::Continue
    }
}

/// When a solved event is a killing (kind 0x1A) of a policeman / FBI agent (victim type 0x11..0x14), every
/// perpetrator's `+0xA0` bits 0–4 go up by 4 (wrapping in 5 bits); at deletion they go down by 1. A hood with
/// 11 or more is flagged `+0x84 |= 0x20` by the FBI's weekly sweep instead of being made wanted.
pub fn cop_killer_add(a0: u32, n: u32) -> u32 {
    (a0 & !0x1F) | (a0.wrapping_add(n) & 0x1F)
}

/// FBI leader (type 0x14) weekly solve test (0x580DC4..0x580ED9; no witnesses involved).
/// Non-rackets (kind < 0x2C): `(rand() & 0x1F) + skill + evidence > 255`.
/// Rackets: the business at the tile is run by a gangster (type 0x1C) and
/// `fbi_week_inc[runner gang] + skill + evidence > runner +0xAF + runner +0xB5 + 180` (no random number; false
/// when there is no such runner). On success: state 4, timer reset to crime.txt investigation; otherwise dropped
/// when the timer is 0. Emulator (run 35 H, `tests/run35_fbi_leader.rs`): non-racket solved / kept / out of time in
/// states 1 and 2 (one draw), racket solved with evidence 0x400 / at another gangster's business, not solved with the
/// save's evidence 0x50 (213 <= 226) or off a business tile (no draw).
pub fn fbi_leader_solves(kind: u8, skill: u8, evidence: i32, racket: Option<(i32, u8, u8)>, rng: &mut GameRng) -> bool {
    if kind < 0x2C {
        evidence.wrapping_add((rng.next() & 0x1F) + i32::from(skill)) > 255
    } else {
        match racket {
            Some((inc, s_af, s_b5)) => inc.wrapping_add(i32::from(skill)).wrapping_add(evidence)
                > i32::from(s_af) + i32::from(s_b5) + 180,
            None => false,
        }
    }
}

/// The FBI's weekly look at a pending (state 1) FBI event (0x4F5AE0): whether it starts an investigation (a
/// random agent of list `+0xD8` becomes a leader, event state 2, 0x4F6BC0). `fbi_b4` is the FBI object's byte
/// `+4` (the F.B.I. head's skill, `rand() % 80 - 0x80` = 128..207 at `Type22_init` 0x4F3EA0, saved as
/// `Garage::f_4`; the leaders use their own `+0x70`). Same tests as [`fbi_leader_solves`] but with `fbi_b4` instead of the leader's
/// skill. For non-rackets 0x4F5F0B subtracts 255 before testing the sign and zero flags,
/// unlike the direct signed comparison at 0x580ED4. The difference matters across signed wrap.
pub fn fbi_starts_investigation(kind: u8, fbi_b4: u8, evidence: i32, racket: Option<(i32, u8, u8)>, rng: &mut GameRng) -> bool {
    if kind < 0x2C {
        evidence.wrapping_add((rng.next() & 0x1F) + i32::from(fbi_b4)).wrapping_sub(255) > 0
    } else {
        fbi_leader_solves(kind, fbi_b4, evidence, racket, rng)
    }
}

/// The weekly custody check of the police (list `+0xB8`) and FBI (list `+0xF8`) for a prisoner who is not an
/// accountant (0x56D5E0 / 0x4F4340): kept while he is wanted and some event of the same owner names him
/// (0x578A30 / 0x4F7FC0, the event with the lowest state); otherwise `+0x84` loses 0x40 and 0x80 and he is put
/// back on the map (released).
pub fn custody_keeps(f84: u32, has_event: bool) -> bool {
    f84 & flag84::WANTED != 0 && has_event
}

/// The FBI's weekly sweep (end of 0x4F5AE0) over the people of the four gangs (0x6D93B0, gang order starting at a
/// random one): a person with fewer than 11 cop kills (`+0xA0 & 0x1F`) becomes wanted when
/// `(rand() & 0x3F) + 200 < suspicion`; one with 11 or more gets `+0x84 |= 0x20` (no random number).
pub fn fbi_sweep(p: &mut Person, a0: u32, rng: &mut GameRng) {
    if a0 & 0x1F < 0xB {
        if (rng.next() & 0x3F) + 200 < i32::from(p.suspicion) {
            p.f84 |= flag84::WANTED;
        }
    } else {
        p.f84 |= 0x20;
    }
}

/// Duplicate test of the owner's weekly loop for a pending event `a` against any other event `b` of the same
/// list: same type, same victim, same perpetrators in the same order (FBI: and `Pos_equal` 0x6090F0 on the event
/// positions, x / y / sub bytes, tested by the caller `crate::week` with `pos6`; run 24 G). The pending one is deleted.
pub fn is_duplicate(a: &CrimeEvent, b: &CrimeEvent) -> bool {
    a.id != b.id && a.kind == b.kind && a.victim == b.victim && a.perps == b.perps
}

/// Suspicion a hood gets for committing a crime (0x4DB700): crime.txt suspicion `s` if `s >= 60`, halved against
/// police (victim type 0x11/0x12) and divided by 10 against hoods (0x1C, 0x1D, 0x1F); the same amount goes to
/// each hood of his group (`+0x114`). Below 60 nothing. (0x7615F0, the bribe-refused path, adds `s` unchanged.)
pub fn crime_suspicion(s: u8, victim_type: Option<u8>) -> i16 {
    if s < 60 {
        return 0;
    }
    let s = i16::from(s);
    match victim_type {
        Some(0x11) | Some(0x12) => s >> 1,
        Some(0x1C) | Some(0x1D) | Some(0x1F) => s / 10,
        _ => s,
    }
}

/// Number of witnesses a hood "loses" after a crime (0x4DB700): `(stealth byte +0xB0 · witnesses) >> 6`, each a
/// random one (`rand() % count`); then random ones are removed until at most 4 are left. (0x7615F0 uses
/// `(+0x80 >> 2) · witnesses >> 6`.) Returns the number of `rand()` calls made.
pub fn thin_witnesses(ev: &mut CrimeEvent, people: &mut [Person], stealth: u8, rng: &mut GameRng) -> u32 {
    let mut draws = 0;
    let mut n = (i32::from(stealth) * ev.witnesses.len() as i32) >> 6;
    while n != 0 && !ev.witnesses.is_empty() {
        n -= 1;
        let i = rng.below(ev.witnesses.len() as i32) as usize;
        draws += 1;
        let w = ev.witnesses[i];
        ev.remove_witness(w, people);
        if n <= 0 {
            break;
        }
    }
    while ev.witnesses.len() > 4 {
        let i = rng.below(ev.witnesses.len() as i32) as usize;
        draws += 1;
        let w = ev.witnesses[i];
        ev.remove_witness(w, people);
    }
    draws
}

/// Whether a civilian becomes a witness of a crime by a hood of gang `g` (0x4DBD10): type 0x10, not already a
/// witness, and `hostility(g) - fear(g) > 64` (plus: on a street tile within the radius with line of sight, or in
/// the same building — not modelled).
pub fn becomes_witness(p: &Person, g: u8) -> bool {
    !p.witness && p.hostility_to(g) - p.fear_of(g) > 64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn officers(v: &[[i32; 4]]) -> Vec<Officer> {
        v.iter().map(|&c| Officer { cases: std::array::from_fn(|g| if g < 4 { c[g] } else { 0 }) }).collect()
    }

    struct W {
        people: Vec<Person>,
        civilians: Vec<usize>,
        judges: Vec<Officer>,
        attorneys: Vec<Officer>,
    }

    impl W {
        /// people 0..perps are the perpetrators, then the civilians.
        fn new(perps: &[Person], civ_busy: &[bool], judges: &[[i32; 4]], atts: &[[i32; 4]]) -> W {
            let mut people = perps.to_vec();
            let mut civilians = Vec::new();
            for &b in civ_busy {
                civilians.push(people.len());
                people.push(Person { on_jury: b, ..Person::default() });
            }
            W { people, civilians, judges: officers(judges), attorneys: officers(atts) }
        }
        fn run(&mut self, ev: &mut CrimeEvent, seed: u32, has_case: bool, inv_alive: bool, inv: u8) -> (Vec<Log>, GameRng) {
            let mut rng = GameRng::new(seed);
            let f = move |_k: u8| inv;
            let mut c = Court {
                gangs: 4,
                people: &mut self.people,
                civilians: &self.civilians,
                judges: &mut self.judges,
                attorneys: &mut self.attorneys,
                investigation: &f,
            };
            let log = update(ev, &mut c, &mut rng, has_case, inv_alive);
            (log, rng)
        }
        fn busy(&self) -> Vec<bool> {
            self.civilians.iter().map(|&c| self.people[c].on_jury).collect()
        }
    }

    fn hood(f84: u32, in_gang: bool, suspicion: i16) -> Person {
        Person { f84, in_gang, suspicion, ..Person::default() }
    }

    fn ev(kind: u8, st: u8, nperps: usize, timer: u8, evidence: i32, room: u8) -> CrimeEvent {
        let mut e = CrimeEvent::new(kind, 0x77, 0, timer);
        e.state = st;
        e.perps = (0..nperps).collect();
        e.evidence = evidence;
        e.room = room;
        e
    }

    fn bits(s: &str) -> Vec<bool> {
        s.chars().map(|c| c == '1').collect()
    }

    /// Golden values: `CrimeEvent_update` 0x723FC0 run in the emulator (EmuTrace, -Proj 3) on fabricated
    /// events / civilians / judges / attorneys (scenarios u1..u9 of docs/systems/crime_events.md).
    #[test]
    fn golden_update() {
        // u1: state 4 -> 5, 12 jurors from 20 civilians (2, 5, 6 busy), seed 0x3039
        let mut civ = vec![false; 20];
        for i in [2, 5, 6] {
            civ[i] = true;
        }
        let mut w = W::new(&[hood(1, true, 0), hood(0x81, true, 0), hood(1, false, 0)], &civ,
            &[[1, 0, 0, 0], [0, 2, 0, 0], [0, 0, 0, 1]], &[[0, 1, 0, 0], [0, 0, 0, 0]]);
        let mut e = ev(0x12, 4, 3, 3, 40, 1);
        let (log, rng) = w.run(&mut e, 0x3039, false, true, 2);
        assert_eq!(log, vec![Log::GoneToCourt]);
        assert_eq!((e.state, e.timer, e.judge, e.attorney, e.jurors.len()), (5, 1, Some(0), Some(1), 12));
        assert_eq!(rng.seed as i32, -1_177_495_883);
        assert_eq!(w.busy(), bits("10101111111111010101"));
        assert_eq!([w.people[0].f84, w.people[1].f84, w.people[2].f84], [0x41, 0xC1, 0x41]);
        assert_eq!(w.judges[0].cases[..4], [1, 1, 0, 0]);
        assert_eq!(w.attorneys[1].cases[..4], [0, 1, 0, 0]);

        // u2: timer 0 -> dropped, suspicion += 41 / 2 (first perp in a gang), no random number
        let mut w = W::new(&[hood(2, true, 7), hood(2, false, -3)], &[false; 15], &[[0; 4]], &[[0; 4]]);
        let mut e = ev(0x12, 4, 2, 0, 41, 2);
        let (log, rng) = w.run(&mut e, 0x3039, false, true, 2);
        assert_eq!((log, e.state, e.timer, rng.seed), (vec![Log::NoArrest], 3, 0, 0x3039));
        assert_eq!((w.people[0].suspicion, w.people[1].suspicion), (27, 17));

        // u3: nobody arrested yet: jury drawn, perps wanted, stays in state 4 (seed 1)
        let mut w = W::new(&[hood(0, false, 0), hood(0, false, 0)], &[false; 14], &[[0; 4]], &[[0; 4]]);
        let mut e = ev(0x15, 4, 2, 2, 60, 0);
        let (log, rng) = w.run(&mut e, 1, false, true, 2);
        assert!(log.is_empty());
        assert_eq!((e.state, e.timer, e.jurors.len()), (4, 1, 12));
        assert_eq!(rng.seed as i32, 1_844_513_277);
        assert_eq!(w.busy(), bits("11111111110011"));
        assert_eq!([w.people[0].f84, w.people[1].f84], [0x40, 0x40]);

        // u4: only 8 free civilians -> jury of 8 -> dropped; first perp not in a gang -> no suspicion
        let civ = bits("0100001000");
        let mut w = W::new(&[hood(0x83, false, 5), hood(3, true, 5)], &civ, &[[0; 4]], &[[0; 4]]);
        let mut e = ev(0x12, 4, 2, 5, 33, 3);
        let (log, rng) = w.run(&mut e, 0x3039, false, true, 2);
        assert_eq!((log, e.state, e.timer, e.jurors.len()), (vec![Log::NoArrest], 3, 0, 8));
        assert_eq!(rng.seed as i32, 1_905_301_472);
        assert_eq!([w.people[0].f84, w.people[1].f84], [0x83, 3]);
        assert_eq!((w.people[0].suspicion, w.people[1].suspicion), (5, 5));

        // u5: in court, case found, judge kept, no attorneys -> dropped with suspicion += -9 / 2 = -4
        let mut w = W::new(&[hood(0xC0, true, 100)], &[false; 3], &[[5, 5, 5, 5]], &[]);
        let mut e = ev(0x12, 5, 1, 7, -9, 0);
        e.judge = Some(0);
        let (log, _) = w.run(&mut e, 0x3039, true, true, 2);
        assert_eq!((log, e.state, e.timer, e.attorney), (vec![Log::NoAttorneys], 3, 0, None));
        assert_eq!((w.people[0].suspicion, w.judges[0].cases), (96, [5, 5, 5, 5, 0, 0, 0, 0]));

        // u6: in court without a case -> dropped (no suspicion)
        let mut w = W::new(&[hood(0xC0, true, 1)], &[false; 3], &[[0; 4]], &[[0; 4]]);
        let mut e = ev(0x12, 5, 1, 7, 10, 0);
        e.judge = Some(0);
        e.attorney = Some(0);
        let (log, _) = w.run(&mut e, 0x3039, false, true, 2);
        assert_eq!((log, e.state, e.timer, w.people[0].suspicion), (vec![Log::NotInCourt], 3, 0, 1));

        // u7: the victim is one of the perpetrators -> dropped
        let mut w = W::new(&[hood(1, false, 0), hood(1, false, 0)], &[false; 3], &[[0; 4]], &[[0; 4]]);
        let mut e = ev(0x12, 2, 2, 4, 10, 0xF);
        e.victim = Some(1);
        let (_, _) = w.run(&mut e, 0x3039, false, true, 2);
        assert_eq!((e.state, e.timer), (3, 0));

        // u8: state 2 (FBI owner 1) with a dead investigator -> back to 1
        let mut w = W::new(&[hood(1, false, 0)], &[false; 3], &[[0; 4]], &[[0; 4]]);
        let mut e = ev(0x12, 2, 1, 4, 10, 0xF);
        e.owner = 1;
        let (_, _) = w.run(&mut e, 0x3039, false, false, 2);
        assert_eq!((e.state, e.timer), (1, 3));

        // u9: judge scan stops at load 0 (the -5 judge after it is not seen), attorney load 1 wins
        let mut w = W::new(&[hood(0xC2, true, 0), hood(0x82, true, 0)], &[false; 13],
            &[[3, 0, 0, 0], [0, 0, 0, 0], [-5, 0, 0, 0]], &[[2, 0, 0, 0], [0, 1, 0, 1], [1, 0, 0, 0]]);
        let mut e = ev(0x1A, 4, 2, 1, 100, 2);
        let (log, rng) = w.run(&mut e, 0x3039, false, true, 8);
        assert_eq!(log, vec![Log::GoneToCourt]);
        assert_eq!((e.state, e.timer, e.judge, e.attorney), (5, 7, Some(1), Some(2)));
        assert_eq!(rng.seed as i32, -1_177_495_883);
        assert_eq!((&w.judges[1].cases[..4], &w.judges[2].cases[..4]), (&[0, 0, 1, 0][..], &[-5, 0, 0, 0][..]));
        assert_eq!(w.attorneys[2].cases[..4], [1, 0, 1, 0]);
    }

    #[test]
    fn fbi_start_subtracts_before_the_signed_test() {
        // Seed 42 makes the non-racket draw contribute 15. The two
        // thresholds agree at ordinary values but differ at signed wrap.
        for (weight, solve, start) in [(140, false, false), (141, true, true), (i32::MIN, false, true), (i32::MAX, false, true)] {
            let mut leader = GameRng::new(42);
            let mut pending = leader;
            assert_eq!(fbi_leader_solves(0x25, 100, weight, None, &mut leader), solve);
            assert_eq!(fbi_starts_investigation(0x25, 100, weight, None, &mut pending), start);
            assert_eq!(leader, pending);
            assert_ne!(leader.seed, 42);
            let mut rng = GameRng::new(42);
            let runner = Some((0, 30, 30));
            assert_eq!(fbi_leader_solves(0x30, 100, weight, runner, &mut rng), solve);
            assert_eq!(fbi_starts_investigation(0x30, 100, weight, runner, &mut rng), solve);
            assert_eq!(rng.seed, 42);
        }
    }

    #[test]
    fn detective_full_width_evidence() {
        // 0x7430DD..0x7430EE wraps the product before signed division.
        // 0x743131 also wraps the sum used for the signed solve test.
        for (fear, evidence, after, draws) in [(0, 0x12345678, 5_917_510, 0), (255, i32::MAX, i32::MAX, 1)] {
            let mut people = [hood(1, true, 0), Person { witness: true, fear: [fear; 8], ..Person::default() }];
            let mut e = ev(0x12, 2, 1, 3, evidence, 1);
            e.investigator = Some(2);
            e.witnesses = vec![1];
            let mut rng = GameRng::new(42);
            let result = detective_week(&mut e, &mut people, 2, 100, |_| false, 2, &mut rng, DetectiveFixes::default());
            assert_eq!(result, Investigation::Continue);
            assert_eq!((e.evidence, e.timer, e.witnesses.len()), (after, 3, draws));
            let mut reference = GameRng::new(42);
            for _ in 0..draws { reference.next(); }
            assert_eq!(rng, reference);
        }
    }

    /// Golden values: the detective's weekly 0x7425E0 (its event block, entered at 0x742FE4) in the emulator
    /// (scenarios d1..d5).
    #[test]
    fn golden_detective() {
        // people: 0 = hood of gang 1, 1.. = witnesses; detective = 99 (only compared as an id)
        fn run(wits: &[(u8, u8)], skill: u8, payroll: bool, evidence: i32, timer: u8, seed: u32, fixes: DetectiveFixes)
            -> (Investigation, CrimeEvent, Vec<usize>, GameRng) {
            let mut people = vec![hood(1, false, 0)];
            let mut e = ev(0x12, 2, 1, timer, evidence, 1);
            e.investigator = Some(99);
            for &(h, f) in wits {
                people.push(Person { hostility: [0, h, 0, 0, 0, 0, 0, 0], fear: [0, f, 0, 0, 0, 0, 0, 0], witness: true, ..Person::default() });
                e.witnesses.push(people.len() - 1);
            }
            let mut rng = GameRng::new(seed);
            let r = detective_week(&mut e, &mut people, 99, skill, |g| payroll && g == 1, 2, &mut rng, fixes);
            let still: Vec<usize> = (1..people.len()).filter(|&i| people[i].witness).collect();
            (r, e, still, rng)
        }
        let orig = DetectiveFixes::default();
        // d1: three hostile witnesses: the 1st and 3rd withdraw (the 2nd is skipped, GP2); 100 -> 16 -> 2
        let (r, e, still, rng) = run(&[(0, 0); 3], 100, false, 100, 3, 0x3039, orig);
        assert_eq!((r, e.state, e.timer, e.evidence, still), (Investigation::Continue, 2, 3, 2, vec![2]));
        assert_eq!(rng.seed as i32, -1_650_445_800);
        // d2: two scared witnesses stay; 200 + 34 + 120 > 300 -> solved, timer = investigation
        let (r, e, still, _) = run(&[(10, 120), (0, 200)], 200, false, 120, 3, 0x3039, orig);
        assert_eq!((r, e.state, e.timer, e.evidence, still), (Investigation::Solved, 4, 2, 120, vec![1, 2]));
        // d3: on the gang's payroll -> dropped, no random number
        let (r, e, _, rng) = run(&[(10, 120)], 100, true, 100, 3, 0x3039, orig);
        assert_eq!((r, e.state, e.timer, rng.seed), (Investigation::OnPayroll, 3, 1, 0x3039));
        // d4: no witnesses, timer 0 -> out of time
        let (r, e, _, rng) = run(&[], 100, false, 100, 0, 0x3039, orig);
        assert_eq!((r, e.state, e.timer, rng.seed), (Investigation::OutOfTime, 3, 1, 0x3039));
        // d5: mixed witnesses, seed 7: 1st and 3rd withdraw; 150 + 11 + 2 <= 300
        let (r, e, still, rng) = run(&[(90, 10), (5, 100), (70, 0), (1, 60)], 150, false, 77, 2, 7, orig);
        assert_eq!((r, e.state, e.timer, e.evidence, still), (Investigation::Continue, 2, 2, 2, vec![2, 4]));
        assert_eq!(rng.seed, 4_029_102);

        // With both fixes the hostile witnesses of d1 stay (no withdrawal), d5 keeps 1 and 3, drops 2 and 4.
        let fix = DetectiveFixes { gp1: true, gp2: true, gp7: true };
        let (_, e, still, _) = run(&[(0, 0); 3], 100, false, 100, 3, 0x3039, fix);
        assert_eq!((e.evidence, still), (100, vec![1, 2, 3]));
        let (_, _, still, _) = run(&[(90, 10), (5, 100), (70, 0), (1, 60)], 150, false, 77, 2, 7, fix);
        assert_eq!(still, vec![1, 3]);
    }

    #[test]
    fn gp1_gp2_gl1_path_opens_a_case_and_starts_a_trial() {
        let mut w = W::new(&[hood(flag84::ARRESTED, true, 0)], &[false; 12], &[[0; 4]], &[[0; 4]]);
        w.people[1].fear[0] = 200;
        w.people[2].fear[0] = 200;
        w.people[3].hostility[0] = 100;
        let mut e = ev(0x12, state::INVESTIGATING, 1, 3, 3000, 0);
        e.investigator = Some(99);
        for witness in 1..=3 {
            e.add_witness(witness, &mut w.people);
        }
        let fixes = DetectiveFixes { gp1: true, gp2: true, gp7: false };
        let mut rng = GameRng::new(0x3039);
        let investigation = detective_week(&mut e, &mut w.people, 99, 255, |_| false, 2, &mut rng, fixes);
        assert_eq!(investigation, Investigation::Solved);
        assert_eq!(e.witnesses, vec![3]); // GP1 withdraws the first two; GP2 tests after compaction.

        let (log, _) = w.run(&mut e, 0x3039, false, true, 2);
        assert_eq!(log, vec![Log::GoneToCourt]);
        assert_eq!(e.state, state::IN_COURT);
        assert_eq!(crate::court_week::sync(e.state, false), crate::court_week::Sync::Open);
        let mut case = crate::court_week::CourtCase::new(e.id, true);
        let mut trial_event = crate::trial::TrialEvent {
            state: e.state,
            kind: e.kind,
            people: vec![crate::trial::Accused {
                arrested: w.people[0].f84 & flag84::ARRESTED != 0,
                gang: Some(w.people[0].gang()),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            crate::trial::progress_case(
                &mut case,
                Some(&mut trial_event),
                &crate::trial::COURT_CONSTS,
                true,
                |_| crate::trial::ACQUITTED,
            ),
            crate::trial::Progress::Trial,
        );
        assert_eq!((case.state, case.event), (1, e.id));
    }

    #[test]
    fn small_rules() {
        let mut people = vec![Person::default(); 3];
        let mut e = CrimeEvent::new(0x1A, 1, 100, 8);
        assert_eq!((e.state, e.age, e.room, e.evidence, e.timer), (1, 2, 0xF, 100, 8));
        e.add_witness(1, &mut people);
        e.add_witness(2, &mut people);
        assert_eq!(e.evidence, 156);
        e.remove_witness(1, &mut people);
        assert_eq!((e.evidence, people[1].witness, people[2].witness), (125, false, true));
        e.evidence = -9;
        e.remove_witness(2, &mut people);
        assert_eq!(e.evidence, -8);
        assert_eq!(pick_officer(&officers(&[[2, 0, 0, 0], [1, 0, 0, 0], [1, 0, 0, 0]])), Some(1));
        assert_eq!(pick_officer(&[]), None);
        assert_eq!(crime_suspicion(100, Some(0x12)), 50);
        assert_eq!(crime_suspicion(100, Some(0x1D)), 10);
        assert_eq!(crime_suspicion(59, None), 0);
        assert_eq!(cop_killer_add(0xFFFF_FFFE, 4), 0xFFFF_FFE2);
        assert!(custody_keeps(0xC0, true) && !custody_keeps(0x80, true) && !custody_keeps(0x40, false));
        assert!(is_updated(0x25) && !is_updated(0x26) && is_updated(0x3C) && !is_updated(0x3D));
        let mut r = CrimeEvent::new(0x2D, 2, 20, 5);
        assert!(!racket_week(&mut r, Some(1), true));
        assert_eq!((r.state, r.timer), (3, 0));
        let mut r = CrimeEvent::new(0x2E, 2, 20, 5);
        assert!(!racket_week(&mut r, Some(1), true));
        assert_eq!((r.state, r.timer), (1, 4));
    }
}
