// SPDX-License-Identifier: GPL-3.0-or-later
//! Trials: the weekly progress of every court case (`Court_progress_week` 0x485030), the squeal test 0x724AD0,
//! the judge choice 0x7252A0 and the verdict 0x484670 (docs/systems/trial.md). Opening and closing cases is in
//! [`crate::court_week`].
//!
//! Only the verdict draws random numbers: one `rand()` when the accused gang has a lawyer, two when not.

use crate::court_week::CourtCase;
use crate::rng::GameRng;

/// Constants from Constants.txt used by the court.
#[derive(Clone, Copy, Debug)]
pub struct CourtConsts {
    /// `g_const_court_investigator_squeal_add` 0x902824 (0 in the shipped file).
    pub squeal_add: i32,
    /// `g_const_court_loyalty_add` 0x902AB0 (100).
    pub loyalty_add: i32,
    /// `g_const_court_case_against_mul` 0x902818 (1).
    pub against_mul: i32,
    /// `g_const_court_case_for_mul` 0x902B40 (1).
    pub for_mul: i32,
}

/// The shipped values.
pub const COURT_CONSTS: CourtConsts = CourtConsts { squeal_add: 0, loyalty_add: 100, against_mul: 1, for_mul: 1 };

/// A judge (game list `+0x104`): hostility bytes `+0x18 + g`, strictness `u8 +0x70`, cases per gang `i32 +0x74 + 4g`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Judge {
    /// One byte per gang slot ([`crate::gang_slots::MAX_GANGS`] wide since run 82 y; past the gangs in play 0).
    pub hostility: [u8; crate::gang_slots::MAX_GANGS],
    pub strictness: u8,
    /// Run 82 z: [`crate::gang_slots::MAX_GANGS`] wide (gangs 4..7 of a game of more gangs; 0 otherwise).
    pub cases: [i32; crate::gang_slots::MAX_GANGS],
}

/// `Judge_pick` 0x7252A0: the first judge in list order with the smallest case total (`+0x7C + +0x80 + +0x74 +
/// +0x78`), searched from 9999 with a strict `<`; the walk stops at a total of 0. `None` for an empty list (or
/// when every total is ≥ 9999).
pub fn pick_judge(judges: &[Judge]) -> Option<usize> {
    let mut best = None;
    let mut min = 9999;
    for (i, j) in judges.iter().enumerate() {
        let total = j.cases[4..].iter().fold(j.cases[2].wrapping_add(j.cases[3]).wrapping_add(j.cases[0]).wrapping_add(j.cases[1]), |a, &c| a.wrapping_add(c));
        if total < min {
            min = total;
            best = Some(i);
        }
        if min == 0 {
            break;
        }
    }
    best
}

/// `Actor_hostility` 0x5A2AB0: byte `+0x18 + g` for g < 4, else 0.
pub fn hostility(h: &[u8], gang: u8) -> u8 {
    h.get(usize::from(gang)).copied().unwrap_or(0)
}

/// What the verdict reads (`this` = the case; event = lookup of case `+4` in game `+0x29C` (0x5785E0) when case
/// `+2` is set, else in game `+0x2A0` (0x4F79D0)).
#[derive(Clone, Debug)]
pub struct VerdictIn<'a> {
    /// The event was found.
    pub found: bool,
    /// Event `+0x14 & 0x1F`.
    pub event_state: u8,
    /// The accused: gang bits (`+0x84 & 0x1F`) of the first involved person, `None` when that slot is null.
    pub accused_gang: Option<u8>,
    /// The jurors' hostility bytes (event `+0x38` count, `+0x3C` array of 8-byte entries).
    pub jury: &'a [[u8; crate::gang_slots::MAX_GANGS]],
    /// The event's judge (`+0x34`), if one is already assigned.
    pub judge: Option<Judge>,
    /// Event `i32 +0x24` (the weight of the crime).
    pub weight: i32,
    /// The skill byte `+0x80` of the accused gang's lawyer (gang `+0x48C`, gang = game `+0x1FC + 4g`); `None`
    /// without lawyer or for g ≥ 4.
    pub lawyer: Option<u8>,
}

/// Verdict codes (case `+3`).
pub const ACQUITTED: u8 = 1;
pub const CONVICTED: u8 = 2;
pub const NO_VERDICT: u8 = 3;

/// `Court_verdict` 0x484670. When the event has no judge yet, `judges` is searched with [`pick_judge`]; the
/// chosen index is returned so the caller can store it in event `+0x34` and add 1 to its `cases[event +0x40]`.
///
/// ```text
/// avg  = ceil(sum of jury hostility toward g / jurors)         ((sum + n - 1) / n)
/// case = (judge hostility(g) + judge strictness + 2 (weight + avg)) * against_mul
/// L    = lawyer skill, or rand() % 40 + 80 without lawyer
/// defence = (L / 2 + rand() % 66 + 255) * for_mul
/// verdict = defence < case ? CONVICTED : ACQUITTED
/// ```
pub fn verdict(v: &VerdictIn, judges: &[Judge], c: &CourtConsts, rng: &mut GameRng) -> (u8, Option<usize>) {
    if !v.found {
        return (ACQUITTED, None);
    }
    let Some(g) = v.accused_gang else { return (NO_VERDICT, None) };
    if v.event_state & 0x1F == 3 || v.jury.is_empty() {
        return (NO_VERDICT, None);
    }
    let n = v.jury.len() as i32;
    let sum: i32 = v.jury.iter().map(|h| i32::from(hostility(h, g))).sum();
    let avg = (sum + n - 1) / n;
    let (judge, picked) = match v.judge {
        Some(j) => (j, None),
        None => match pick_judge(judges) {
            Some(i) => (judges[i], Some(i)),
            None => return (NO_VERDICT, None),
        },
    };
    let bias = i32::from(hostility(&judge.hostility, g)) + i32::from(judge.strictness);
    let case = v.weight.wrapping_add(avg).wrapping_mul(2).wrapping_add(bias);
    let l = match v.lawyer {
        Some(s) => i32::from(s),
        None => rng.below(40) + 80,
    };
    let defence = (l >> 1) + rng.below(66) + 0xFF;
    let r = if defence.wrapping_mul(c.for_mul) < case.wrapping_mul(c.against_mul) { CONVICTED } else { ACQUITTED };
    (r, picked)
}

/// One involved person of a crime event (event `+0x10`, count `+0x0C`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Accused {
    /// `+0x84` bit 0x80 (arrested) and bit 0x40 (set by the squeal test on the people not arrested).
    pub arrested: bool,
    pub squealer: bool,
    /// Life state 2 (`+0x24 & 0x38000000 == 0x10000000`).
    pub dead: bool,
    /// `u8 +0x9C` (loyalty).
    pub loyalty: u8,
    /// The person's gang (`+0x74`) and its index (gang `+0xF8`); `None` for people outside gangs.
    pub gang: Option<u8>,
    /// The person is a gang boss (type 0x1E).
    pub boss: bool,
}

/// `CrimeEvent_squeal_check` 0x724AD0. `kind20` = event `+0x20`, `investigator` = skill `+0x70` of event
/// `+0x2C` (if any). Someone squeals when an arrested person has `loyalty >> 3 < squeal_add + q`, where q =
/// investigator skill >> 3, or 16 without investigator (only for `kind20` 0 or 1; otherwise q stays 0). Then every
/// person not arrested gets the 0x40 flag; returns false again when everybody is arrested.
pub fn squeal_check(people: &mut [Accused], kind20: i32, investigator: Option<u8>, squeal_add: i32) -> bool {
    let mut q = 0;
    let mut found = false;
    for p in people.iter() {
        if p.arrested {
            if kind20 == 0 || kind20 == 1 {
                q = investigator.map_or(0x10, |s| i32::from(s >> 3));
            }
            if i32::from(p.loyalty >> 3) < squeal_add + q {
                found = true;
                break;
            }
        }
    }
    if !found {
        return false;
    }
    let mut arrested = 0;
    for p in people.iter_mut() {
        if p.arrested {
            arrested += 1;
        } else {
            p.squealer = true;
        }
    }
    arrested != people.len()
}

/// The FBI crimes (event type `+6`): a conviction for one of these can make the FBI prosecute the gang.
pub fn fbi_crime(kind: u8) -> bool {
    matches!(kind, 0x25 | 0x29 | 0x2C..=0x3A)
}

/// A crime event as `Court_progress_week` sees it.
#[derive(Clone, Debug, Default)]
pub struct TrialEvent {
    /// Bits 0–4 of `+0x14`.
    pub state: u8,
    /// Type `+6`.
    pub kind: u8,
    pub people: Vec<Accused>,
    /// `+0x20` and the investigator's skill (see [`squeal_check`]).
    pub kind20: i32,
    pub investigator: Option<u8>,
    /// The judge's strictness `+0x70` (event `+0x34`), once a verdict assigned one.
    pub judge_strictness: Option<u8>,
    /// `i32 +0x24`.
    pub weight: i32,
}

/// What happened to a case this week.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Only the week counter changed (or nothing).
    Wait,
    /// No event any more: case state 3, verdict 3, weeks 1.
    Lost,
    /// Nobody arrested and alive, or the event was dropped (state 3): case closed (3/3/1), event state 7.
    Closed,
    /// Waiting → trial (state 1, 4 weeks).
    Trial,
    /// Waiting → state 2 (4 weeks): someone squealed ([`squeal_check`]).
    Squealed,
    /// The trial ended: case state 3, weeks 1, event state 7, `case.verdict` set. On [`CONVICTED`] the people
    /// listed were jailed (see [`convict`]).
    Verdict(Convictions),
    /// Closed case whose last week ran out: event state 6 (bits 0, 3, 4 cleared, 6 set), case removed
    /// (0x4849C0; its people part, jail list `+0x1A4` and bug GL2, is `court_week::case_remove_people`, emulator
    /// golden `run20_courts`).
    Removed,
}

/// The consequences of a conviction (0x485030, case 1, verdict 2), per involved person in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Convictions {
    /// Indices of the people in a gang: arrest bit cleared, removed from their gang's roles (0x6D87A0, gang bits
    /// kept), moved from game list `+0x124` to the jail list `+0x1A4` (unique append).
    pub jailed: Vec<usize>,
    /// (gang, event type, weight): the FBI records a prosecution (FBI `+0x170 + 8g` = type, `+0x174 + 8g` =
    /// weight) if its stored weight is smaller. Only for [`fbi_crime`] types, with a judge, for a jailed person
    /// whose `loyalty + loyalty_add < judge strictness`.
    pub prosecutions: Vec<(u8, u8, i32)>,
    /// Indices of gang bosses (type 0x1E) among all involved people (jailed or not): their `+0x4CD` = 1, which
    /// makes `gang_must_go` true.
    pub bosses: Vec<usize>,
}

pub(crate) fn prosecutes(kind: u8, strictness: Option<u8>, loyalty: u8, c: &CourtConsts) -> bool {
    fbi_crime(kind) && strictness.is_some_and(|s| i32::from(loyalty) + c.loyalty_add < i32::from(s))
}

/// The conviction step for the people of `ev` (also clears their arrest bits).
/// This isolated model uses the supplied loyalties. The World adapter rechecks
/// prosecution when each member is removed, since removal can change loyalty.
pub fn convict(ev: &mut TrialEvent, c: &CourtConsts) -> Convictions {
    let mut out = Convictions::default();
    for (i, p) in ev.people.iter_mut().enumerate() {
        if let Some(g) = p.gang {
            if prosecutes(ev.kind, ev.judge_strictness, p.loyalty, c) {
                out.prosecutions.push((g, ev.kind, ev.weight));
            }
            p.arrested = false;
            out.jailed.push(i);
        }
        if p.boss {
            out.bosses.push(i);
        }
    }
    out
}

/// `Court_progress_week` 0x485030 for one case (cases are processed in list order). `verdict` is called when a
/// trial ends (it is [`verdict`] with the event's data; it may assign the judge, so it gets the event).
///
/// Bug GL1 (docs/BUGS.md): the original convicts on every verdict other than 1, including [`NO_VERDICT`] (no
/// jurors, no judge available). `fix_gl1` treats [`NO_VERDICT`] like an acquittal instead.
pub fn progress_case(
    case: &mut CourtCase,
    ev: Option<&mut TrialEvent>,
    c: &CourtConsts,
    fix_gl1: bool,
    verdict: impl FnOnce(&mut TrialEvent) -> u8,
) -> Progress {
    let Some(ev) = ev else {
        case.state = 3;
        case.weeks = 1;
        case.verdict = NO_VERDICT;
        return Progress::Lost;
    };
    let held = ev.people.iter().any(|p| p.arrested && !p.dead);
    if (!held || ev.state == 3) && case.state != 3 {
        case.state = 3;
        case.verdict = NO_VERDICT;
        case.weeks = 1;
        ev.state = 7;
        return Progress::Closed;
    }
    match case.state {
        0 => {
            let all_arrested = ev.people.iter().all(|p| p.arrested);
            case.weeks = case.weeks.wrapping_sub(1);
            if case.weeks == 0 || all_arrested {
                case.weeks = 4;
                case.state = 1;
                Progress::Trial
            } else if squeal_check(&mut ev.people, ev.kind20, ev.investigator, c.squeal_add) {
                case.weeks = 4;
                case.state = 2;
                Progress::Squealed
            } else {
                Progress::Wait
            }
        }
        1 => {
            case.weeks = case.weeks.wrapping_sub(1);
            if case.weeks != 0 {
                return Progress::Wait;
            }
            case.weeks = 1;
            case.state = 3;
            ev.state = 7;
            case.verdict = verdict(ev);
            if case.verdict == ACQUITTED || (fix_gl1 && case.verdict == NO_VERDICT) {
                for p in ev.people.iter_mut() {
                    p.arrested = false;
                    p.squealer = false;
                }
                Progress::Verdict(Convictions::default())
            } else {
                Progress::Verdict(convict(ev, c))
            }
        }
        2 => {
            case.weeks = case.weeks.wrapping_sub(1);
            if case.weeks == 0 {
                case.weeks = 4;
                case.state = 1;
                return Progress::Trial;
            }
            Progress::Wait
        }
        3 => {
            if case.weeks == 0 {
                ev.state = 6;
                Progress::Removed
            } else {
                case.weeks -= 1;
                ev.state = 7;
                Progress::Wait
            }
        }
        _ => Progress::Wait,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w8(h: [u8; 4]) -> [u8; crate::gang_slots::MAX_GANGS] {
        std::array::from_fn(|g| if g < 4 { h[g] } else { 0 })
    }

    fn judge(h: [u8; 4], s: u8, cases: [i32; 4]) -> Judge {
        Judge { hostility: w8(h), strictness: s, cases: std::array::from_fn(|g| if g < 4 { cases[g] } else { 0 }) }
    }

    #[test]
    fn verdict_full_width_evidence() {
        // 0x484670 wraps the evidence sum, doubling and final addition.
        let jury = [w8([0, 15, 0, 0])];
        for weight in [i32::MAX, 0x40000000, 0x3ffffff0] {
            let input = VerdictIn {
                found: true,
                event_state: 5,
                accused_gang: Some(1),
                jury: &jury,
                judge: Some(judge([0, 8, 0, 0], 50, [0; 4])),
                weight,
                lawyer: None,
            };
            let mut rng = GameRng::new(42);
            assert_eq!(verdict(&input, &[], &COURT_CONSTS, &mut rng), (ACQUITTED, None));
            let mut reference = GameRng::new(42);
            reference.next();
            reference.next();
            assert_eq!(rng, reference);
        }
    }

    /// Golden values: the original 0x484670 run in the emulator (EmuTrace) on a fabricated case, event, jurors,
    /// judges (game list `+0x104`) and gangs (docs/systems/trial.md, "Verification").
    #[test]
    fn golden_verdict() {
        let jury = [w8([10, 20, 30, 40]); 3];
        let base = VerdictIn {
            found: true,
            event_state: 5,
            accused_gang: Some(1),
            jury: &jury,
            judge: None,
            weight: 50,
            lawyer: None,
        };
        let one = [1, 1, 1, 1];
        let run = |v: &VerdictIn, judges: &[Judge], c: &CourtConsts, seed: u32| {
            let mut rng = GameRng::new(seed);
            let r = verdict(v, judges, c, &mut rng);
            (r, rng.seed as i32)
        };
        let k = COURT_CONSTS;
        // V1: judge assigned, lawyer 200: acquitted, one draw
        let v1 = VerdictIn { judge: Some(judge([0, 60, 0, 0], 150, [0; 4])), lawyer: Some(200), ..base.clone() };
        assert_eq!(run(&v1, &[], &k, 12345), ((ACQUITTED, None), -1_650_445_800));
        // V2: judge picked (index 1 of 3: totals 8, 4, 4), no lawyer: two draws
        let j3 = [judge([0, 50, 0, 0], 120, [3, 1, 2, 2]), judge([0, 10, 0, 0], 90, one), judge([0, 99, 0, 0], 200, [0, 2, 2, 0])];
        assert_eq!(run(&base, &j3, &k, 999), ((ACQUITTED, Some(1)), 1_981_909_401));
        // V3: accused gang 5 (no hostility, no lawyer)
        let v3 = VerdictIn { accused_gang: Some(5), judge: Some(judge([1, 2, 3, 4], 100, [0; 4])), ..base.clone() };
        assert_eq!(run(&v3, &[], &k, 4242), ((ACQUITTED, None), -694_455_396));
        // V4: no jury; V5: event state 3; V6: event not found
        let v4 = VerdictIn { jury: &[], judge: Some(judge([0, 60, 0, 0], 150, [0; 4])), ..base.clone() };
        assert_eq!(run(&v4, &[], &k, 7), ((NO_VERDICT, None), 7));
        assert_eq!(run(&VerdictIn { event_state: 0x23, ..base.clone() }, &[], &k, 7), ((NO_VERDICT, None), 7));
        assert_eq!(run(&VerdictIn { found: false, ..base.clone() }, &[], &k, 7), ((ACQUITTED, None), 7));
        // V7: gang 0, jurors 250 / 1, judge 255 / 255, weight -20, lawyer 10, multipliers for 3 / against 2
        let jury7 = [w8([250, 0, 0, 0]), w8([1, 0, 0, 0])];
        let v7 = VerdictIn {
            accused_gang: Some(0),
            jury: &jury7,
            judge: Some(judge([255, 0, 0, 0], 255, [0; 4])),
            weight: -20,
            lawyer: Some(10),
            ..base.clone()
        };
        let k7 = CourtConsts { for_mul: 3, against_mul: 2, ..k };
        assert_eq!(run(&v7, &[], &k7, 31337), ((CONVICTED, None), -1_880_878_200));
        // V8: judge search stops at a total of 0 (index 1); lawyer with skill 0 still counts as a lawyer
        let j8 = [judge([0, 5, 0, 0], 10, [1, 0, 0, 0]), judge([0, 7, 0, 0], 70, [0; 4]), judge([0, 9, 0, 0], 90, [0; 4])];
        let v8 = VerdictIn { lawyer: Some(0), ..base.clone() };
        assert_eq!(run(&v8, &j8, &k, 2024), ((ACQUITTED, Some(1)), 435_693_323));
    }

    fn person(flags: u8, loyalty: u8, in_gang: bool, boss: bool, dead: bool) -> Accused {
        Accused {
            arrested: flags & 0x80 != 0,
            squealer: flags & 0x40 != 0,
            dead,
            loyalty,
            gang: in_gang.then_some(2),
            boss,
        }
    }

    /// Golden values: the original 0x485030 run in the emulator on a one-case list (game `+0x6F20`) with the
    /// event lookups stubbed to a fabricated event and, for the trial end, the verdict stubbed (1 or 2).
    #[test]
    fn golden_progress() {
        let k = COURT_CONSTS;
        let a = |l, g| person(0x80, l, g, false, false);
        let free = |l| person(0, l, true, false, false);
        let ev = |people: Vec<Accused>| TrialEvent { state: 5, kind: 0x30, people, weight: 70, ..TrialEvent::default() };
        let case = |state, weeks| CourtCase { state, weeks, police: false, verdict: 0, event: 77 };
        let no_verdict = |_: &mut TrialEvent| -> u8 { panic!("no verdict expected") };
        // (case before, event) -> (case state, weeks, verdict, event state, progress)
        let check = |c: (u8, u8), mut e: TrialEvent, v: Option<u8>, want: (u8, u8, u8, u8), p: Progress| -> TrialEvent {
            let mut cc = case(c.0, c.1);
            let got = match v {
                Some(v) => progress_case(&mut cc, Some(&mut e), &k, false, |_| v),
                None => progress_case(&mut cc, Some(&mut e), &k, false, no_verdict),
            };
            assert_eq!((cc.state, cc.weeks, cc.verdict, e.state), want, "case {c:?}");
            assert_eq!(got, p, "case {c:?}");
            e
        };
        // P1: waiting, loyalty 200 >> 3 = 25 is not < 16: no squeal
        let e = check((0, 3), ev(vec![a(200, true), free(50)]), None, (0, 2, 0, 5), Progress::Wait);
        assert!(!e.people[1].squealer);
        // P2: loyalty 100 >> 3 = 12 < 16: the free person gets 0x40
        let e = check((0, 3), ev(vec![a(100, true), free(50)]), None, (2, 4, 0, 5), Progress::Squealed);
        assert!(e.people[1].squealer && !e.people[0].squealer);
        // P2b: +0x20 = 1 with an investigator of skill 200: q = 25, 25 < 25 fails
        let mut e2 = ev(vec![a(200, true), free(50)]);
        e2.kind20 = 1;
        e2.investigator = Some(200);
        check((0, 3), e2, None, (0, 2, 0, 5), Progress::Wait);
        // P3: last waiting week -> trial
        check((0, 1), ev(vec![a(200, true), free(50)]), None, (1, 4, 0, 5), Progress::Trial);
        // P4: trial ends, convicted (FBI crime 0x30, judge strictness 250): p0 and p2 jailed (both loyalties + 100
        // below 250 -> prosecution of gang 2 with weight 70; the FBI kept 70 from p0), boss p1 (no gang) flagged
        let mut e4 = ev(vec![a(100, true), person(0xC0, 220, false, true, false), a(140, true)]);
        e4.judge_strictness = Some(250);
        let conv = Convictions { jailed: vec![0, 2], prosecutions: vec![(2, 0x30, 70), (2, 0x30, 70)], bosses: vec![1] };
        let e = check((1, 1), e4, Some(CONVICTED), (3, 1, 2, 7), Progress::Verdict(conv));
        assert_eq!(e.people.iter().map(|p| p.arrested).collect::<Vec<_>>(), [false, true, false]);
        // P5: acquitted: 0x80 and 0x40 cleared for everybody
        let e5 = ev(vec![person(0xC0, 100, true, false, false), person(0xC0, 220, false, true, false)]);
        let e = check((1, 1), e5, Some(ACQUITTED), (3, 1, 1, 7), Progress::Verdict(Convictions::default()));
        assert!(e.people.iter().all(|p| !p.arrested && !p.squealer));
        // P6: closed case, last week: event state 6, case removed; P6b: closed case counting down
        check((3, 0), ev(vec![a(100, true)]), None, (3, 0, 0, 6), Progress::Removed);
        check((3, 2), ev(vec![a(100, true)]), None, (3, 1, 0, 7), Progress::Wait);
        // P7: the only arrested person is dead: closed, verdict 3
        let e7 = ev(vec![person(0x80, 100, true, false, true), free(100)]);
        check((0, 3), e7, None, (3, 1, 3, 7), Progress::Closed);
        // P8: state 2 last week -> trial; P9: event dropped (state 3) during the trial
        check((2, 1), ev(vec![a(100, true)]), None, (1, 4, 0, 5), Progress::Trial);
        let mut e9 = ev(vec![a(100, true)]);
        e9.state = 3;
        check((1, 3), e9, None, (3, 1, 3, 7), Progress::Closed);
        // No event: closed without verdict
        let mut cc = case(1, 3);
        assert_eq!(progress_case(&mut cc, None, &k, false, no_verdict), Progress::Lost);
        assert_eq!((cc.state, cc.weeks, cc.verdict), (3, 1, 3));
    }

    /// GL1: a trial without verdict (3) convicts in the original; with the fix it releases.
    #[test]
    fn no_verdict_conviction() {
        let k = COURT_CONSTS;
        let people = vec![Accused { arrested: true, gang: Some(1), ..Accused::default() }];
        for (fix, jailed) in [(false, vec![0]), (true, vec![])] {
            let mut e = TrialEvent { state: 5, people: people.clone(), ..TrialEvent::default() };
            let mut c = CourtCase { state: 1, weeks: 1, police: false, verdict: 0, event: 1 };
            let p = progress_case(&mut c, Some(&mut e), &k, fix, |_| NO_VERDICT);
            assert_eq!(p, Progress::Verdict(Convictions { jailed, ..Convictions::default() }));
            assert!(!e.people[0].arrested);
        }
    }
}
