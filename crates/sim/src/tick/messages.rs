// SPDX-License-Identifier: GPL-3.0-or-later
//! The people's own message handlers (virtual `+0x5C(from, code)`; helper "officers2", session 4) and the
//! delivery of a pending message (virtual `+0x58`). docs/systems/tick.md "Messages of the people".
//!
//! Handlers by class (vtable slot `+0x5C`):
//! - civilians 0x10, 0x15, 0x16, 0x18, 0x19, 0x23, 0x24 and the gang boss 0x1E: `Person_on_message` 0x5D6B70
//!   ([`person_on_message`]);
//! - plain hoods 0x1D: `Hood_on_message` 0x6F1DD0 ([`hood_on_message`]);
//! - gangsters 0x1C / lieutenants 0x1F: `Gangster_on_message` 0x4C9A60 ([`gangster_on_message`]);
//! - accountants 0x1A / lawyers 0x1B: 0x4C0610 / 0x75F7D0 (the same code, [`staff_on_message`]);
//! - policemen / agents 0x11 / 0x13 and detectives / FBI leaders 0x12 / 0x14: `crate::patrol::officer` /
//!   `crate::patrol::messages` (session 3/4).
//!
//! Codes seen here: 0 / 4 / 10 attacked (4 = shot at), 1 release a waiting stop goal, 2 / 5 count the tail goals,
//! 3 a squad member was attacked, 6 the car arrived (vehicle goal phase 3), 9 / 0xC / 0x14 / 0x15 / 0x16 gang
//! business (gangsters only), 0xD / 0x11 / 0x12 / 0x13 close combat (start, blow, miss, over).
//!
//! Stubs (counted): `Melee_receive` 0x465C20 (combat.md, only emulated), the
//! player's message log (0x480360 the under-attack line, 0x480700, 0x480A90 / 0x480C60), the gangsters' fight
//! decisions (0x4CA5E0 against officers, 0x4CA710 against gangs: ported as pure functions in
//! [`super::gang_fight`], not wired to the world; the spotting roll of codes 9 / 0x14 is drawn; the turf answer
//! of code 0xC) and the car's slot `+0x40`. Code 0x15 (look-around, [`look_fight`]) is wired and verified.

use super::goals::{self, Goal};
use super::people::{self, handle, Person, PeopleRun};
use crate::world::{Link, ObjId, Ref, World};

/// Which handler a class type byte uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handler {
    Person,
    Hood,
    Gangster,
    Staff,
    Officer,
    Boss,
}

pub fn handler(class: u8) -> Handler {
    match class {
        0x1D => Handler::Hood,
        0x1C | 0x1F => Handler::Gangster,
        0x1A | 0x1B => Handler::Staff,
        0x11 | 0x13 => Handler::Officer,
        0x12 | 0x14 => Handler::Boss,
        _ => Handler::Person,
    }
}

// ------------------------------------------------------------------------------------------------------------
// Entry points
// ------------------------------------------------------------------------------------------------------------

/// `to`'s slot `+0x5C(from, code)` on a person stored in the world (not the one being ticked: its copy would
/// overwrite the change). `sender` is the sender's head goal when the caller has it in memory (close-combat
/// codes 0xD / 0x11 read and write it); `None` → it is loaded from the world.
pub fn send(w: &mut World, r: &mut PeopleRun, to: ObjId, from: Option<ObjId>, code: u8) {
    if to.index() >= w.objects.len() || w.is_removed(to) {
        return;
    }
    let Some(mut p) = r.load(w, to) else { return };
    on_message(&mut p, w, r, from, code);
    r.store(w, &p);
}

/// [`send`] from inside a handler that holds `p` in memory: `p` is written back first and read again after, so a
/// change the receiver makes to `p` (the original works in place) is kept. Run 49 e5: a hood shot at (code 4)
/// tells his gangster (code 3), whose `Gangster_attack` gives the hood a shoot goal; the hood's stale copy undid it
/// (hum2 week 7 tick 9972, hood 0x168f of gangster 0x13ed; the walk draw it kept made tick 9974 differ).
fn send_holding(p: &mut Person, w: &mut World, r: &mut PeopleRun, to: ObjId, from: Option<ObjId>, code: u8) {
    r.store(w, p);
    send(w, r, to, from, code);
    // run 64 a: into p (keeps its allocations; p is unchanged when he is no person)
    r.load_into(w, p.id, p);
}

/// Slot `+0x5C` of the person in memory, by class.
pub fn on_message(p: &mut Person, w: &mut World, r: &mut PeopleRun, from: Option<ObjId>, code: u8) {
    match handler(p.body.class) {
        Handler::Person => person_on_message(p, w, r, from, code),
        Handler::Hood => hood_on_message(p, w, r, from, code),
        Handler::Gangster => gangster_on_message(p, w, r, from, code),
        Handler::Staff => staff_on_message(p, w, r, from, code),
        Handler::Officer | Handler::Boss => {
            let Some(f) = from else {
                if matches!(code, 2 | 5) && handler(p.body.class) == Handler::Boss {
                    return crate::patrol::messages::tail_report(p, w);
                }
                if code == 6 && handler(p.body.class) == Handler::Boss {
                    crate::patrol::messages::car_arrived(p, w, r);
                    return;
                }
                r.stubs.hit("officer message without sender");
                return;
            };
            let st = crate::patrol::officer::Street::build(w);
            let o = crate::patrol::officer::OfficerOptions { fix_gb2: r.opts.fix_gb2, fix_gp4: r.opts.fix_gp4, fix_gq10: r.opts.fix_gq10 };
            if handler(p.body.class) == Handler::Boss {
                crate::patrol::messages::boss_message(p, w, r, &st, f, code, o);
            } else {
                crate::patrol::officer::officer_message(p, w, r, &st, f, code, o);
            }
        }
    }
}

/// Slot `+0x58` (the pending message `+0x48` / code `+0x4C`): `Actor_deliver_pending` 0x5A3C70 (civilians and
/// most classes) and 0x6F7680 (plain hoods): alive → handler(`+0x48`, `+0x4C`), `+0x48` = 0. The gangsters'
/// `Gangster_deliver_queue` 0x4C99D0 empties their message stack `+0x158` instead (filled by 0x4C9A20,
/// [`super::squad_enter::post_message`]): only when alive at the start (`+0x24 & 0x38000000`, not re-checked),
/// it pops the newest record (0x514AB0, LIFO) and calls slot `+0x5C(from, code)` until the stack is empty
/// (records pushed meanwhile are delivered in the same loop).
pub fn deliver_pending(p: &mut Person, w: &mut World, r: &mut PeopleRun) {
    if matches!(p.body.class, 0x1C | 0x1F) {
        if p.body.life != 0 {
            return;
        }
        while let Some((from, code)) = r.markers.gangster_msgs.get_mut(&p.id).and_then(Vec::pop) {
            gangster_on_message(p, w, r, Some(from), code);
        }
        r.markers.gangster_msgs.remove(&p.id);
        return;
    }
    if p.body.class == 0x1D && p.body.life != 0 {
        return;
    }
    let pending = w.obj(p.id).link("+0x48").and_then(Ref::obj);
    let Some(from) = pending else { return };
    let code = w.obj(p.id).data.actor().map_or(0, |a| a.f_4c);
    w.obj_mut(p.id).links.retain(|l| l.field != "+0x48");
    on_message(p, w, r, Some(from), code);
}

// ------------------------------------------------------------------------------------------------------------
// Shared pieces
// ------------------------------------------------------------------------------------------------------------

/// Slot `+0x80` (start the head goal) by class: hoods `Hood_start_goal` 0x6F65C0, officers 0x519470 / 0x4279C0,
/// everyone else `Person_start_goal` 0x5D7110.
pub fn start_goal(p: &mut Person, w: &mut World, r: &mut PeopleRun) {
    match p.body.class {
        0x1C | 0x1D | 0x1F => super::hood_goals::start_goal(p, w, r),
        0x11..=0x14 => crate::patrol::officer::start_goal(p, w, r),
        _ => {
            let has = p.has_order();
            let mut ctx = r.ctx(w);
            goals::start_goal(&mut p.body, &mut p.goals, has, &mut ctx);
        }
    }
}

fn head_kind(p: &Person) -> Option<u8> {
    if p.order.is_none() {
        return None;
    }
    p.goals.front().map(Goal::kind)
}

/// Slot `+0xB0` `Person_in_melee` 0x5DE500: an order whose head goal is a close fight (kind 13). Gangsters /
/// lieutenants (0x4E0A60): he or any of his hoods (`+0x114`).
pub fn in_melee(p: &Person, w: &World) -> bool {
    if head_kind(p) == Some(13) {
        return true;
    }
    if matches!(p.body.class, 0x1C | 0x1F) {
        return w.obj(p.id).child_list("hoods").iter().any(|&m| crate::patrol::officer::view(w, m).is_some_and(|v| v.has_order && v.head.is_some_and(|h| h.0 == 13)));
    }
    false
}

/// The vehicle goal of a person: the head goal when of kind 10, or the head of a tail goal's own list.
fn vehicle_goal(goals: &mut goals::GoalQueue) -> Option<&mut Goal> {
    let h = goals.front_mut()?;
    let g = if h.kind() == 6 { h.sub.front_mut()? } else { h };
    (g.kind() == 10).then_some(g)
}

/// Slot `+0xA4` `Person_in_car` 0x5DDD60: his (or his tail goal's) head goal is a vehicle goal not yet in phase
/// 3 (arrived). Emulator golden `tools/tick2cases.py incar`.
pub fn busy_in_car(p: &Person) -> bool {
    in_car(p.order.is_some(), &p.goals)
}

/// [`busy_in_car`] on an order flag and its goal list.
pub fn in_car(has_order: bool, goals: &goals::GoalQueue) -> bool {
    if !has_order {
        return false;
    }
    let Some(h) = goals.front() else { return false };
    let g = if h.kind() == 6 { h.sub.front() } else { Some(h) };
    g.is_some_and(|g| g.kind() == 10 && g.b[0xC] != 3)
}

/// Slot `+0x148` "armed": a hood (0x6F9AA0) when his weapon `+0xC4` is a gun (1, 2, 3, 9, 10); a gangster /
/// lieutenant (0x4E0950) when he is, or else when more than half of the group (him and his hoods `+0x114`)
/// is (`(1 + hoods) / 2 < armed hoods`). Other classes have no slot (only hoods reach it).
pub fn armed(w: &World, id: ObjId) -> bool {
    let wp = |id: ObjId| super::hood_goals::hood(&w.obj(id).data).map_or(0, |h| h.weapon);
    if !matches!(w.obj(id).data.entity().map(|e| e.kind), Some(0x1C | 0x1F)) {
        return is_gun(wp(id));
    }
    let hoods: Vec<u8> = w.obj(id).child_list("hoods").iter().map(|&m| wp(m)).collect();
    armed_group(wp(id), &hoods)
}

/// The hood's 0x6F9AA0: weapon kinds 1, 2, 3, 9, 10.
pub fn is_gun(weapon: u8) -> bool {
    matches!(weapon, 1 | 2 | 3 | 9 | 10)
}

/// `Gangster_armed` 0x4E0950 (verified, `tools/patrolcase.py armed`): his own gun, or `(1 + hoods) / 2 <
/// armed hoods`.
pub fn armed_group(own: u8, hoods: &[u8]) -> bool {
    if is_gun(own) {
        return true;
    }
    let n = 1 + hoods.len() as i32;
    (n / 2) < hoods.iter().filter(|&&x| is_gun(x)).count() as i32
}

/// The sign of `to − from` in sub-units on one axis (0x608010 x / 0x608050 y): 1, 0 or −1.
pub fn sign(d: i32) -> i8 {
    d.signum() as i8
}

/// Slot `+0xF8` `Person_flee_from` 0x5DBF30(scary): unless already fleeing (`+0x64` bit 17), inside a building
/// or with a flee goal (kind 5) at the head: the goals are cleared, the order's phase bits 10–14 cleared, and a
/// flee goal is appended — `+8` the scary object, `+0xC` / `+0xD` the signs of his position minus the scary one
/// (x / y), `+0xE` = 1 — then slot `+0x80`. (The original has no test for a missing order.)
pub fn flee_from(p: &mut Person, w: &mut World, r: &mut PeopleRun, scary: ObjId) {
    if p.body.flags & 0x20000 != 0 {
        return;
    }
    if r.d.map.tile(p.body.pos.x.into(), p.body.pos.y.into()).is_some_and(|t| t.is_building()) {
        return;
    }
    let Some(o) = p.order.as_mut() else {
        r.stubs.hit("Person_flee_from without an order (the original crashes)");
        return;
    };
    if p.goals.front().is_some_and(|g| g.kind() == 5) {
        return;
    }
    super::goal_pool::free_list(p.id, &p.goals);
    p.goals.clear();
    let f = people::order_flags(o);
    people::set_order_flags(o, f & 0x83FF);
    super::goal_pool::alloc(p.id);
    let mut g = Goal::new(5);
    let at = crate::patrol::officer::view(w, scary).map_or(p.body.pos, |v| v.pos);
    g.b[0xC] = sign(goals::sub_dx(at, p.body.pos)) as u8;
    g.b[0xD] = sign(goals::sub_dy(at, p.body.pos)) as u8;
    g.set_u32(8, handle(scary));
    g.b[0xE] = 1;
    p.goals.push_back(g);
    start_goal(p, w, r);
}

// ------------------------------------------------------------------------------------------------------------
// Person_on_message 0x5D6B70
// ------------------------------------------------------------------------------------------------------------

/// The close-combat codes on the receiver's goals (shared by the world path and the goal context): returns what
/// is left for the caller (slot calls). `sender` = the sender's head goal (codes 0xD / 0x11), when available.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeleeAfter {
    Nothing,
    /// Code 0x11: `Melee_receive` 0x465C20(cart, receiver, goal + 8) has to run, then the sender's head `+0xE` =
    /// the receiver's goal `+0xE`.
    Receive,
    /// Code 0x13 with a close fight at the head: popped; re-plan to the first walk (0x565E40), slot `+0xB8`,
    /// slot `+0x80`.
    Ended,
    /// Code 0x13 without one: slot `+0x80` only.
    Start,
}

/// Codes 0xD, 0x11, 0x12, 0x13 of `Person_on_message` on the goal list (`has_order` = `+0x54` ≠ 0):
/// - 0xD (he attacks me): a close fight at my head gets `+8` = the sender, phase `+0xC` = 3, and the sender's
///   head goal's `+0xD`, `+0xE`, `+0xF` and flag bits 0, 2, 8, 9 of `+0x10`;
/// - 0x11 (the blow): phase 4, then `Melee_receive` ([`MeleeAfter::Receive`]);
/// - 0x12 (a miss): phase 0;
/// - 0x13 (the fight is over): goals are popped until a close fight is at the head; it gets `+8` = 0, phase 7,
///   its stance bits 14–15 go to `+0x64` bits 20–21, and it is popped.
pub fn melee_codes(has_order: bool, flags64: &mut u32, goals: &mut goals::GoalQueue, sender: Option<&Goal>, from: u32, code: u8) -> MeleeAfter {
    if !has_order {
        return MeleeAfter::Nothing;
    }
    match code {
        0xD | 0x11 | 0x12 => {
            let Some(g) = goals.front_mut().filter(|g| g.kind() == 13) else { return MeleeAfter::Nothing };
            match code {
                0xD => {
                    g.set_u32(8, from);
                    g.b[0xC] = 3;
                    if let Some(s) = sender {
                        g.b[0xD] = s.b[0xD];
                        g.b[0xE] = s.b[0xE];
                        g.b[0xF] = s.b[0xF];
                        let m = 0x200 | 1 | 0x100 | 4;
                        g.set_u32(0x10, (g.u32(0x10) & !m) | (s.u32(0x10) & m));
                    }
                    MeleeAfter::Nothing
                }
                0x11 => {
                    g.b[0xC] = 4;
                    MeleeAfter::Receive
                }
                _ => {
                    g.b[0xC] = 0;
                    MeleeAfter::Nothing
                }
            }
        }
        0x13 => {
            while goals.front().is_some_and(|g| g.kind() != 13) {
                goals.pop_front();
            }
            match goals.front_mut() {
                Some(g) => {
                    g.set_u32(8, 0);
                    g.b[0xC] = 7;
                    let fl = g.u32(0x10);
                    *flags64 = ((fl << 6) ^ *flags64) & 0x30_0000 ^ *flags64;
                    goals.pop_front();
                    MeleeAfter::Ended
                }
                None => MeleeAfter::Start,
            }
        }
        _ => MeleeAfter::Nothing,
    }
}

/// `Person_on_message` 0x5D6B70. Ignored when the sender is himself, he is not alive (`+0x24` life bits) or
/// fleeing (`+0x64` bit 17). Codes 0, 4, 10 (attacked): unless in a close fight (slot `+0xB0`), he flees from
/// the sender (slot `+0xF8`, [`flee_from`]). 6 (the car arrived): his head goal's phase `+0xC` = 3 (no test of
/// the goal). 0xD, 0x11, 0x12, 0x13: [`melee_codes`].
pub fn person_on_message(p: &mut Person, w: &mut World, r: &mut PeopleRun, from: Option<ObjId>, code: u8) {
    if from == Some(p.id) || p.body.life != 0 || p.body.flags & 0x20000 != 0 {
        return;
    }
    match code {
        0 | 4 | 10 => {
            if !in_melee(p, w) {
                match from {
                    Some(f) => flee_from(p, w, r, f),
                    None => r.stubs.hit("slot +0xF8 with no sender (the original crashes)"),
                }
            }
        }
        6 => {
            if let Some(g) = p.goals.front_mut() {
                g.b[0xC] = 3;
            }
        }
        0xD | 0x11 | 0x12 | 0x13 => {
            let mut sender = from.and_then(|f| r.load(w, f));
            let sh = sender.as_ref().and_then(|s| s.goals.front().cloned());
            let has = p.order.is_some();
            let after = melee_codes(has, &mut p.body.flags, &mut p.goals, sh.as_ref(), from.map_or(0, handle), code);
            match after {
                MeleeAfter::Nothing => {}
                MeleeAfter::Receive => {
                    // Melee_receive 0x465C20 with the attacker = the receiver's +8 (normally the sender)
                    let att = p.goals.front().map_or(0, |g| g.u32(8));
                    let mut other = if from.map(handle) == Some(att) { None } else { people::obj_of(att).and_then(|id| r.load(w, id)) };
                    {
                        let a = match other.as_mut() {
                            Some(o) => o.order.is_some().then(|| o.goals.front_mut()).flatten(),
                            None => sender.as_mut().filter(|s| s.order.is_some()).and_then(|s| s.goals.front_mut()),
                        };
                        if let Some(rg) = p.goals.front_mut() {
                            super::melee::receive(r.d, &w.tables.cart, &mut w.rng, &mut p.body, rg, a);
                        }
                    }
                    if let Some(o) = other.as_ref() {
                        r.store(w, o);
                    }
                    let e = p.goals.front().map_or(0, |g| g.b[0xE]);
                    if let Some(s) = sender.as_mut() {
                        if let Some(g) = s.goals.front_mut() {
                            g.b[0xE] = e;
                        }
                        r.store(w, s);
                    }
                }
                MeleeAfter::Ended => {
                    crate::patrol::officer::replan_to_first_walk(p, w, r);
                    super::stand_up::slot_b8(p, w, r);
                    start_goal(p, w, r);
                }
                MeleeAfter::Start => start_goal(p, w, r),
            }
        }
        _ => {}
    }
}

// ------------------------------------------------------------------------------------------------------------
// Hood_on_message 0x6F1DD0, the staff 0x4C0610 / 0x75F7D0
// ------------------------------------------------------------------------------------------------------------

fn link(w: &World, id: ObjId, field: &str) -> Option<ObjId> {
    crate::patrol::officer::link_obj(w, id, field)
}

/// A "stand" order (type 0 with order flag 0x100): the hoods and gangsters ignore messages (but code 6 for
/// gangsters).
fn standing(p: &Person) -> bool {
    p.order.as_ref().is_some_and(|o| o.f_10 == 0 && people::order_flags(o) & 0x100 != 0)
}

/// `Hood_on_message` 0x6F1DD0 (plain hoods 0x1D; also the default of the gangsters' handler). Not alive or from
/// himself: ignored; a hood for hire (gang bits 0xF): [`person_on_message`]; a stand order: ignored. In a close
/// fight: only 0xD, 0x11, 0x12, 0x13 (→ [`person_on_message`]). In a car: code 4 tells the player (0x480360) and,
/// not arrested and armed, his gangster `+0xBC` gets code 3. Otherwise: 1 releases a waiting stop goal (kind 1
/// or 12: `+8` = 1); 4 tells the player, then as 0: not arrested, idle or with a head goal of kind 1, 2, 6, 7,
/// and the sender a hood 0x1C / 0x1D / 0x1F: of the same gang (`+0x74`) → his gangster `+0xBC` gets code 0
/// (no test that he has one); else a plain hood shot at (4) with a gangster → the gangster gets code 3.
/// Run 49 a5 (BUGS.md GQ5, emulator): gang hoods that lost their gangster keep their order (Week 25.011: 3 at
/// (77, 92), order type 4 with a stop goal, the "lost his gangster" branch of `Hood_tick`; Week 26.012 / sds.02:
/// one walking on order 14) and deliver posted messages in their tick (slot `+0x58`); a same-gang hood shooting
/// within 10 tiles (`Person_alarm_area`, code 0) makes the original call through the NULL `+0xBC` (crash, at the
/// same delivery tick as here). The port does nothing for that message (a counted stub), the only sensible
/// behaviour, no `--fix-bug` switch; `tests/run49_a5_saves.rs`.
pub fn hood_on_message(p: &mut Person, w: &mut World, r: &mut PeopleRun, from: Option<ObjId>, code: u8) {
    if p.body.life != 0 || from == Some(p.id) {
        return;
    }
    if p.body.f_84 & 0x1F == 0xF {
        person_on_message(p, w, r, from, code);
        return;
    }
    if standing(p) {
        return;
    }
    if in_melee(p, w) {
        if matches!(code, 0xD | 0x11 | 0x12 | 0x13) {
            person_on_message(p, w, r, from, code);
        }
        return;
    }
    let gangster = link(w, p.id, "+0xBC");
    if busy_in_car(p) {
        if code == 4 {
            if p.body.f_84 & 0x1F != 0xF {
                crate::message_log::under_attack(w, p.id, p.body.f_84, p.body.pos);
            }
            if p.body.f_84 & 0x80 == 0 && armed(w, p.id) {
                if let Some(g) = gangster {
                    send_holding(p, w, r, g, from, 3);
                }
            }
        }
        return;
    }
    match code {
        1 => {
            if let Some(g) = p.goals.front_mut().filter(|g| matches!(g.kind(), 1 | 12)) {
                g.set_i16(8, 1);
            }
        }
        0 | 4 => {
            if code == 4 && p.body.f_84 & 0x1F != 0xF {
                crate::message_log::under_attack(w, p.id, p.body.f_84, p.body.pos);
            }
            if p.body.f_84 & 0x80 != 0 {
                return;
            }
            let ok = head_kind(p).is_none_or(|k| matches!(k, 1 | 2 | 6 | 7));
            let Some(f) = from else { return };
            let fc = w.obj(f).data.entity().map_or(0, |e| e.kind);
            if !ok || !matches!(fc, 0x1C | 0x1D | 0x1F) {
                return;
            }
            let same_gang = link(w, p.id, "+0x74") == link(w, f, "+0x74");
            if same_gang {
                match gangster {
                    Some(g) => send_holding(p, w, r, g, from, 0),
                    None => r.stubs.hit("Hood_on_message: gangster +0xBC missing (the original crashes)"),
                }
            } else if let (Some(g), true, 4) = (gangster, p.body.class == 0x1D, code) {
                send_holding(p, w, r, g, from, 3);
            }
        }
        0xD | 0x11 | 0x12 | 0x13 => person_on_message(p, w, r, from, code),
        _ => {}
    }
}

/// Accountants 0x4C0610 / lawyers 0x75F7D0: code 6 (the car arrived) sets phase 3 on a vehicle goal at the
/// head (kind 10, with an order); everything else goes to [`person_on_message`].
pub fn staff_on_message(p: &mut Person, w: &mut World, r: &mut PeopleRun, from: Option<ObjId>, code: u8) {
    if from == Some(p.id) {
        return;
    }
    if code == 6 {
        if p.order.is_some() {
            if let Some(g) = p.goals.front_mut().filter(|g| g.kind() == 10) {
                g.b[0xC] = 3;
            }
        }
        return;
    }
    person_on_message(p, w, r, from, code);
}

// ------------------------------------------------------------------------------------------------------------
// Gangster_on_message 0x4C9A60
// ------------------------------------------------------------------------------------------------------------

/// `+0x150` of a gangster / lieutenant (bits 0–4 saved: bit 0 running a business, 2–3 order mode, 4 "car
/// handled by the order").
fn flags_150(w: &World, id: ObjId) -> u8 {
    match &w.obj(id).data {
        crate::world::ObjData::T1C(t) => t.b_0,
        crate::world::ObjData::T1F(t) => t.base.b_0,
        _ => 0,
    }
}

/// Codes 2 / 5 (also the detectives' handler): the order's `+0x20` = the number of goal lists — his and his
/// hoods' (`+0x114`) — that hold a tail goal with flag 0x40 (each list counts once).
fn count_tails(p: &mut Person, w: &World) {
    if p.order.is_none() {
        return;
    }
    let tails = |gl: &goals::GoalQueue| gl.iter().any(|g| g.kind() == 6 && g.u32(0x18) & 0x40 != 0);
    let mut n = u32::from(tails(&p.goals));
    for &m in w.obj(p.id).child_list("hoods") {
        if let Some(mp) = Person::load(w, m) {
            n += u32::from(tails(&mp.goals));
        }
    }
    if let Some(o) = p.order.as_mut() {
        o.f_20 = formats::save::objects::Wide(n);
    }
}

/// Removes `id` from the list links `field` of `owner` (indices `at[1]` renumbered).
fn remove_from_links(w: &mut World, owner: ObjId, field: &'static str, id: ObjId) {
    let o = w.obj_mut(owner);
    let mut left: Vec<Link> = o.links.iter().filter(|l| l.field == field && l.target.obj() != Some(id)).cloned().collect();
    left.sort_by_key(|l| l.at[1]);
    for (k, l) in left.iter_mut().enumerate() {
        l.at[1] = k as u32;
    }
    o.links.retain(|l| l.field != field);
    o.links.extend(left);
}

/// Code 6 of a gangster in a car (the car arrived): the order's target (`+0x1C`) hears code 6 (sender 0) when
/// the order is in phase 6; then, unless `+0x150` bit 4 (then his goals are just cleared): with a vehicle goal at
/// the head (or at the head of a tail goal's list) every hood's vehicle goal and his own get phase 3, and he
/// leaves his car's (`+0x154`) passenger list `+0x28`.
fn gangster_car_arrived(p: &mut Person, w: &mut World, r: &mut PeopleRun) {
    let Some(o) = p.order.as_ref() else { return };
    let phase = (people::order_flags(o) >> 10) & 0x1F;
    if phase == 6 {
        if let Some(t) = link(w, p.id, "route.+0x1C") {
            send(w, r, t, None, 6);
        }
    }
    if flags_150(w, p.id) & 0x10 != 0 {
        p.goals.clear();
        return;
    }
    if vehicle_goal(&mut p.goals).is_none() {
        return;
    }
    for m in w.obj(p.id).child_list("hoods").to_vec() {
        if let Some(mut mp) = r.load(w, m) {
            if mp.order.is_some() {
                if let Some(g) = vehicle_goal(&mut mp.goals) {
                    g.b[0xC] = 3;
                    r.store(w, &mp);
                }
            }
        }
    }
    if let Some(g) = vehicle_goal(&mut p.goals) {
        g.b[0xC] = 3;
    }
    if let Some(car) = link(w, p.id, "+0x154") {
        remove_from_links(w, car, "+0x28", p.id);
    }
}

/// The gate of the fight-on log message in `Gangster_on_message` 0x4C9A60 code 0 (disassembly
/// 0x4C9F2D..0x4C9F87, run 82 l): my gang is not 0xF, the sender's slot `+0xB4` (the gang he is shooting at) is
/// neither −1 (not shooting) nor my gang, a sender of a hood class (0x712D30) is not of my gang, and I have the line
/// of sight (0x609200, flag 0) to him. The port posted it for every code 0 (a person merely seen nearby), so most
/// sightings showed up as fights (player report, run 82 l).
pub fn code0_fight_report(p: &Person, w: &mut World, r: &mut PeopleRun, from: ObjId) -> bool {
    let mine = p.body.f_84 & 0x1F;
    if mine == 0xF {
        return false;
    }
    let sh = crate::patrol::officer::shooting_at(w, from);
    if sh == -1 || sh == mine as i32 {
        return false;
    }
    let Some(v) = crate::patrol::officer::view(w, from) else { return false };
    if (0x1A..=0x1F).contains(&v.class) && v.flags_84 & 0x1F == mine {
        return false;
    }
    let ctx = r.ctx(w);
    goals::line_of_sight(&ctx, p.body.pos, v.pos, false)
}

/// `Gangster_on_message` 0x4C9A60 (0x1C / 0x1F). Ignored when not alive, from himself (but 2 / 5) or under a
/// stand order (but 6). Running a business (`+0x150` bit 0): only 0x16 (a visit, by a detective 0x480A90 or
/// someone else 0x480C60: the player's log). In a close fight (he or a hood): 0xD, 0x11–0x13 →
/// [`hood_on_message`]. In a car: 2 / 5 [`count_tails`]; 4 (log) and 3 → the car's slot `+0x40` when not arrested
/// and armed; 6 [`gangster_car_arrived`]. Otherwise: 2 / 5 count; 0, 3, 4, 9, 0xC, 0x14, 0x15 the gang's fight
/// decisions (0x4CA5E0 / 0x4CA710 through `gangster_orders`; 9 and 0x14 draw random numbers; 0x15 [`look_fight`]);
/// 10, 0x17–0x19 nothing; anything else → [`hood_on_message`].
pub fn gangster_on_message(p: &mut Person, w: &mut World, r: &mut PeopleRun, from: Option<ObjId>, code: u8) {
    if gangster_ignores(p.body.life != 0, from == Some(p.id), code, standing(p)) {
        return;
    }
    if flags_150(w, p.id) & 1 != 0 {
        if code == 0x16 && p.body.f_84 & 0x1F != 0xF {
            // a detective's visit 0x480A90 (police raid), anyone else's 0x480C60 (F.B.I. raid)
            if let Some(f) = from {
                let police = w.obj(f).data.entity().is_some_and(|e| e.kind == 0x12);
                let kind = if police { crate::message_log::KIND_POLICE_RAID } else { crate::message_log::KIND_FBI_RAID };
                crate::message_log::simple(w, kind, p.id, p.body.f_84, p.body.pos);
            }
        }
        return;
    }
    if in_melee(p, w) {
        if matches!(code, 0xD | 0x11 | 0x12 | 0x13) {
            hood_on_message(p, w, r, from, code);
        }
        return;
    }
    let arrested = p.body.f_84 & 0x80 != 0;
    if busy_in_car(p) {
        match code {
            2 | 5 => count_tails(p, w),
            3 | 4 => {
                if code == 4 && p.body.f_84 & 0x1F != 0xF {
                    crate::message_log::under_attack(w, p.id, p.body.f_84, p.body.pos);
                }
                if !arrested && armed(w, p.id) {
                    // run 35 M (0x4C9C9F): his car `+0x154`, its slot +0x40 = `Vehicle_park` 0x615730 (the car stops
                    // near itself); emulator: tests/melee_golden.rs gangster_car_park_golden (run 35 M2)
                    if let Some(car) = crate::patrol::officer::link_obj(w, p.id, "+0x154") {
                        super::officer_die::park_car(w, r, car);
                    }
                }
            }
            6 => gangster_car_arrived(p, w, r),
            _ => {}
        }
        return;
    }
    match code {
        2 | 5 => count_tails(p, w),
        0 | 3 | 4 => {
            if arrested || (code == 0 && p.order.as_ref().is_some_and(|o| o.f_10 == 1)) {
                return;
            }
            if code == 4 && p.body.f_84 & 0x1F != 0xF {
                crate::message_log::under_attack(w, p.id, p.body.f_84, p.body.pos);
            }
            if code == 0 {
                if let Some(f) = from {
                    if code0_fight_report(p, w, r, f) {
                        if let Some(pos) = crate::message_log::pos_of(w, f) {
                            crate::message_log::fight(w, p.id, p.body.f_84, pos);
                        }
                    }
                }
            }
            match from.and_then(|f| w.obj(f).class.type_id()) {
                Some(0x11..=0x14) => super::gangster_orders::fight_officers(p, w, r, from.expect("sender")),
                Some(0x1C | 0x1F) => super::gangster_orders::fight_gang(p, w, r, from.expect("sender"), 0, code),
                // A plain hood without a gangster `+0xBC` passes 0: 0x4CA710 tests `other` first (0x4CA737 JZ to
                // the end) and does nothing (run 31 E; the emulator does not crash there).
                Some(0x1D) => {
                    if let Some(g) = from.and_then(|f| link(w, f, "+0xBC")) {
                        super::gangster_orders::fight_gang(p, w, r, g, 0, code);
                    }
                }
                _ => {}
            }
        }
        9 | 0x14 => gangster_spotted(p, w, r, from, code),
        0xC => {
            if let Some(f) = from {
                super::attack::turf_answer(p, w, r, f);
            }
        }
        0x15 => look_around_message(p, w, r, from),
        10 | 0x17..=0x19 => {}
        _ => hood_on_message(p, w, r, from, code),
    }
}

/// The first guard of `Gangster_on_message` 0x4C9A60: not alive (`+0x24 & 0x38000000`), from himself (but codes
/// 2 / 5) or under a stand order (type 0, flag 0x100; but code 6) → the message is ignored.
pub fn gangster_ignores(dead: bool, from_self: bool, code: u8, standing: bool) -> bool {
    dead || (from_self && code != 2 && code != 5) || (code != 6 && standing)
}

/// What code 0x15 of `Gangster_on_message` does after its look-around, by the enemy `Hood_find_enemy(0)` found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookFight<T> {
    /// No enemy, or one of another class: nothing.
    Nothing,
    /// `Gangster_fight_officers` 0x4CA5E0 — on the **sender** of the message, not on the officer found (the
    /// original pushes the sender, ESI, again: BUGS.md GB8).
    Officers(T),
    /// `Gangster_fight_gang` 0x4CA710(other, 0, 0): the enemy gangster / lieutenant, or a plain hood's gangster
    /// `+0xBC` (`None`: no gangster, the original passes 0 and 0x4CA710 does nothing).
    Gang(Option<T>),
}

/// The dispatch of code 0x15 (0x4CA464..0x4CA4D1) by the found enemy `(class, enemy, his gangster +0xBC)`:
/// 0x11–0x14 → [`LookFight::Officers`] with the sender; 0x1C / 0x1F → the enemy; 0x1D → his gangster; else nothing.
pub fn look_fight<T: Copy>(sender: T, enemy: Option<(u8, T, Option<T>)>) -> LookFight<T> {
    look_fight_with(sender, enemy, false)
}

/// `fix_gb8` passes the officer found by the look-around to the officer-fight routine.
pub fn look_fight_with<T: Copy>(sender: T, enemy: Option<(u8, T, Option<T>)>, fix_gb8: bool) -> LookFight<T> {
    match enemy {
        Some((0x11..=0x14, officer, _)) => LookFight::Officers(if fix_gb8 { officer } else { sender }),
        Some((0x1C | 0x1F, e, _)) => LookFight::Gang(Some(e)),
        Some((0x1D, _, g)) => LookFight::Gang(g),
        _ => LookFight::Nothing,
    }
}

/// Code 0x15 of `Gangster_on_message` (sent to the gangster by a hood of his that died): slot `+0x48`
/// (`Actor_drop_dead_links` 0x5A3F10), `Hood_look` 0x6F6E20, `Hood_find_enemy(0)` (which prunes and looks once
/// more), then [`look_fight`]. No arrest test (unlike codes 0 / 3 / 4). Verified: `look_golden` (40 emulator
/// cases, tools/lookcases.py).
fn look_around_message(p: &mut Person, w: &mut World, r: &mut PeopleRun, from: Option<ObjId>) {
    super::hood_goals::prune_and_look(p, w, r);
    let enemy = super::hood_goals::find_enemy(p, w, r, None);
    let enemy = enemy.and_then(|e| w.obj(e).class.type_id().map(|c| (c, Some(e), link(w, e, "+0xBC").map(Some))));
    match look_fight_with(from, enemy, r.opts.fix_gb8) {
        LookFight::Nothing => {}
        LookFight::Officers(Some(s)) => super::gangster_orders::fight_officers(p, w, r, s),
        LookFight::Officers(None) => r.stubs.hit("Gangster_fight_officers with no sender (the original crashes)"),
        LookFight::Gang(Some(Some(g))) => super::gangster_orders::fight_gang(p, w, r, g, 0, 0),
        // No gangster `+0xBC`: 0x4CA710 with other = 0 returns at once (0x4CA737).
        LookFight::Gang(_) => {}
    }
}

fn gb7_other(self_id: ObjId, sender: ObjId, fix_gb7: bool) -> ObjId {
    if fix_gb7 { sender } else { self_id }
}

#[cfg(test)]
mod gang_fight_fix_tests {
    use super::*;

    #[test]
    fn gb7_uses_self_in_original_mode_and_sender_when_fixed() {
        assert_eq!(gb7_other(ObjId(2), ObjId(9), false), ObjId(2));
        assert_eq!(gb7_other(ObjId(2), ObjId(9), true), ObjId(9));
    }

    #[test]
    fn gb8_fights_the_officer_only_when_fixed() {
        assert_eq!(look_fight_with(ObjId(2), Some((0x11, ObjId(9), None)), false), LookFight::Officers(ObjId(2)));
        assert_eq!(look_fight_with(ObjId(2), Some((0x11, ObjId(9), None)), true), LookFight::Officers(ObjId(9)));
    }
}

/// Codes 9 / 0x14 (another gang's gangster / lieutenant `from` is near): code 9 only without an order or with
/// order type 1; code 0x14 only when `from` has an order. A game `rand()` spotting roll (0x712500; run 35 B, was the CRT)
/// ([`super::gang_fight::spots`]: draw & 0x3F + my intelligence `+0x80` > his stealth `+0xB0`); when spotted
/// the original calls `Gangster_fight_gang` 0x4CA710 with **himself** as the other (BUGS.md GB7: the same gang,
/// so at most slot `+0x14C` on `Hood_find_enemy(0)`), and for 0x14 (in a gang) the player's log 0x481000 and
/// 0x4386E0 at the other's order ([`super::hood_goals::report_spotted`]). The roll is reproduced (random order
/// kept). Code 0x14 also requires the receiver's `+0x150` bit 0 clear (not running a business; tested before the
/// draw, decompile 0x4C9A60). Code 9 for a receiver running a business takes another branch: the same roll, then
/// (`+0x28 & 0x60 < 0x80`, vt `+0x40(him)` = 0) `him` goes into the receiver's slot list `+0x2C` and his vt `+0x98`
/// is called; that branch is a counted stub (no fight).
fn gangster_spotted(p: &mut Person, w: &mut World, r: &mut PeopleRun, from: Option<ObjId>, code: u8) {
    let Some(f) = from else { return };
    if !matches!(w.obj(f).class.type_id(), Some(0x1C | 0x1F)) {
        return;
    }
    let his_flags = people::hood_base_mut(&mut w.obj_mut(f).data).map_or(0, |h| h.flags);
    if (his_flags ^ p.body.f_84) & 0x1F == 0 {
        return;
    }
    let business = match &w.obj(p.id).data {
        crate::world::ObjData::T1C(t) => t.b_0 & 1 != 0,
        crate::world::ObjData::T1F(t) => t.base.b_0 & 1 != 0,
        _ => false,
    };
    if code == 0x14 && business {
        return;
    }
    let his_order = Person::load(w, f).and_then(|q| q.order);
    if code == 9 && p.order.as_ref().is_some_and(|o| o.f_10 != 1) {
        return;
    }
    let intel = people::hood_base_mut(&mut w.obj_mut(p.id).data).map_or(0, |h| h.intelligence);
    let stealth = crate::patrol::officer::hood_skills(&w.obj(f).data).map_or(0, |s| s[4]);
    // the game rand 0x712500 (thunk 0x408D96 at 0x4CA143 / 0x4CA197 / 0x4CA3DB; run 35 B, emulator: busy week
    // sadasd.01 tick 11506 draws it here), not the CRT rand
    let draw = w.rng.next();
    if !super::gang_fight::spots(draw, intel, stealth) || (code == 0x14 && his_order.is_none()) {
        return;
    }
    if business {
        // code 9 only (0x14 returned above)
        r.stubs.hit("Gangster_on_message 9, business runner spotted: slot list +0x2C / vt +0x98 not ported");
        return;
    }
    // BUGS.md GB7: the original passes *himself* as the other gang's man; the table type is the sender's order type
    let typ = his_order.as_ref().map_or(0, |o| o.f_10);
    let other = gb7_other(p.id, f, r.opts.fix_gb7);
    super::gangster_orders::fight_gang(p, w, r, other, typ, code);
    if code == 0x14 && p.body.f_84 & 0x1F != 0xF {
        // 0x481000, then 0x4386E0(me, him, his order head)
        if let Some(f) = from {
            crate::message_log::seen(w, p.id, p.body.f_84, f);
            super::hood_goals::report_spotted(w, r.next_order_id, p.id, f, his_order.as_ref());
        }
    }
}

// ------------------------------------------------------------------------------------------------------------
// From the goal code (the close-combat messages of `goals::melee_tick`)
// ------------------------------------------------------------------------------------------------------------

/// [`super::goals::GoalCtx::message`] on the world: the close-combat codes the fighting person sends to his
/// opponent (a person stored in the world). The guards of the handlers are applied (alive, not fleeing, not
/// from himself; a stand order for hoods / gangsters, a business for gangsters; officers ignore all
/// four codes). 0x12 and 0x13 are reproduced (0x13: re-plan to the first walk, slot `+0xB8` ([`super::stand_up`]),
/// then the receiver's slot `+0x80` by class, the hoods' `Hood_start_goal` 0x6F65C0 included: run 51 a); 0xD and
/// 0x11 need the sender's head goal, which is in the ticked person's copy: [`ctx_message_with`].
pub fn ctx_message(ctx: &mut people::WorldCtx, to: u32, from: u32, code: u32) {
    ctx_message_with(ctx, to, from, code, None);
}

/// [`ctx_message`] with the sender's head fight goal (`goals::melee_tick`): 0xD copies from it, 0x11 runs
/// `Melee_receive` ([`super::melee::receive_in_ctx`]), which changes it.
/// The receiver's slot `+0x80` on the message path, by class as [`start_goal`] (run 51 a: hoods 0x1C / 0x1D / 0x1F
/// `Hood_start_goal` 0x6F65C0 with its drop of a shoot goal without a gun; before, every class took
/// `Person_start_goal`): [`goals::slot_80`] with the context's own-order answer set to the receiver's.
fn receiver_slot_80(ctx: &mut people::WorldCtx, p: &mut Person) {
    let own = ctx.own;
    ctx.own = Some(p.order.is_some());
    goals::slot_80(&mut p.body, &mut p.goals, ctx);
    ctx.own = own;
}

pub fn ctx_message_with(ctx: &mut people::WorldCtx, to: u32, from: u32, code: u32, mut sender: Option<&mut Goal>) {
    let Some(id) = people::obj_of(to) else { return };
    if id.index() >= ctx.w.objects.len() || ctx.w.is_removed(id) {
        return;
    }
    let code = code as u8;
    if !matches!(code, 0xD | 0x11 | 0x12 | 0x13) {
        ctx.stubs.hit("slot +0x5C from the goal code (not a close-combat code)");
        return;
    }
    let Some(mut p) = Person::load(ctx.w, id) else { return };
    p.body.flags |= ctx.unsaved.get(&id).copied().unwrap_or(0);
    if to == from || p.body.life != 0 || p.body.flags & 0x20000 != 0 {
        return;
    }
    match handler(p.body.class) {
        // Officers ignore every close-combat code: 0x516450 (police) / 0x4255A0 (FBI agent) switch on codes 0..10
        // only (`cmp eax, 0xA; ja return`), and the bosses' 0x745E70 / 0x583400 pass these codes to them as their
        // default (not in a car, not escorting) or drop them (in a car / escorting). No field, no draw (run 21
        // piece E, emulator cases `msg_*` in `melee_golden`). An officer never has a fight goal of his own, so
        // `goals::melee_tick` reaches him only through a hand-made goal.
        Handler::Officer | Handler::Boss => return,
        Handler::Hood | Handler::Gangster if p.body.f_84 & 0x1F != 0xF && standing(&p) => return,
        Handler::Gangster if flags_150(ctx.w, id) & 1 != 0 => return,
        _ => {}
    }
    if matches!(code, 0xD | 0x11) && sender.is_none() {
        ctx.stubs.hit("close-combat message 0xD / 0x11 (needs the sender's head goal)");
        return;
    }
    let has = p.order.is_some();
    match melee_codes(has, &mut p.body.flags, &mut p.goals, sender.as_deref(), from, code) {
        MeleeAfter::Receive => {
            if let Some(s) = sender.as_deref_mut() {
                super::melee::receive_in_ctx(ctx, &mut p, from, s);
            }
        }
        MeleeAfter::Ended => {
            let mut dest = None;
            for g in &p.goals {
                if g.kind() == 2 {
                    dest = Some((g.pos(0xA), g.b[0x10]));
                    break;
                }
                if let Some(s) = g.sub.iter().find(|s| g.kind() == 6 && s.kind() == 2) {
                    dest = Some((s.pos(0xA), s.b[0x10]));
                    break;
                }
            }
            if let Some((t, run)) = dest {
                let fp = p.body.pos;
                people::plan_path(ctx.d.map, &mut ctx.w.rng, &mut p.goals, fp, t, run, 0);
            }
            // slot +0xB8 (run 50 a2, tick::stand_up): Person_stand_up 0x5DE580 / Gangster_stand_up 0x4E1C90
            super::stand_up::in_ctx(ctx, &mut p);
            receiver_slot_80(ctx, &mut p);
        }
        MeleeAfter::Start => receiver_slot_80(ctx, &mut p),
        _ => {}
    }
    p.store(ctx.w);
    let v = p.body.flags & people::UNSAVED_FLAGS;
    if v == 0 {
        ctx.unsaved.remove(&id);
    } else {
        ctx.unsaved.insert(id, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs the installed scenario and tables"]
    fn lost_tail_with_no_target_still_recounts_the_squad() {
        use super::super::{people::TickData, TickState};
        let dir = formats::GameDir::locate(&[]).unwrap();
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let mut w = World::from_save(save, tables);
        let id = w.objects.iter().enumerate().find(|(_, o)| o.class == crate::world::Class::T12)
            .map(|(i, _)| ObjId(i as u32)).unwrap();
        let mut p = Person::load(&w, id).unwrap();
        p.body.life = 0;
        let mut serial = 0;
        let mut order = people::new_order(&mut serial);
        order.f_10 = 0x1A;
        p.order = Some(order);
        let mut st = TickState::new(&w);
        let TickState { map, anims, actions, sin, vehicle_anims, stubs, next_order_id, opts, unsaved, markers, .. } = &mut st;
        let d = TickData { map, anims, actions, sin, vehicle_anims };
        let mut r = PeopleRun { d: &d, opts: opts.people, stubs, next_order_id, g_16f0: false, unsaved, markers };
        for class in [0x12, 0x14] {
            p.body.class = class;
            for code in [2, 5] {
                p.goals.clear();
                p.order.as_mut().unwrap().f_20.0 = 17;
                on_message(&mut p, &mut w, &mut r, None, code);
                assert_eq!(p.order.as_ref().unwrap().f_20.0, 0);
                let mut tail = Goal::new(6);
                tail.set_u32(0x18, 0x40);
                p.goals.push_back(tail.clone());
                p.goals.push_back(tail);
                on_message(&mut p, &mut w, &mut r, None, code);
                assert_eq!(p.order.as_ref().unwrap().f_20.0, 1);
                p.goals.push_front(Goal::new(10));
                p.order.as_mut().unwrap().f_20.0 = 17;
                on_message(&mut p, &mut w, &mut r, None, code);
                assert_eq!(p.order.as_ref().unwrap().f_20.0, 17);
            }
        }
        assert!(r.stubs.0.is_empty());
    }

    fn melee(phase: u8, target: u32, fl: u32) -> Goal {
        let mut g = Goal::new(13);
        g.b[0xC] = phase;
        g.set_u32(8, target);
        g.set_u32(0x10, fl);
        g
    }

    #[test]
    fn handlers_by_class() {
        assert_eq!(handler(0x10), Handler::Person);
        assert_eq!(handler(0x1E), Handler::Person);
        assert_eq!(handler(0x1D), Handler::Hood);
        assert_eq!(handler(0x1F), Handler::Gangster);
        assert_eq!(handler(0x1B), Handler::Staff);
        assert_eq!(handler(0x14), Handler::Boss);
    }

    #[test]
    fn melee_start_copies_the_senders_goal() {
        let mut gl: goals::GoalQueue = [melee(6, 0, 0x3C00)].into_iter().collect();
        let mut s = melee(1, 0, 0x3C00 | 0x200 | 4 | 2);
        s.b[0xD] = 5;
        s.b[0xE] = 7;
        s.b[0xF] = 9;
        let mut f = 0;
        assert_eq!(melee_codes(true, &mut f, &mut gl, Some(&s), 0x1234, 0xD), MeleeAfter::Nothing);
        let g = &gl[0];
        assert_eq!((g.u32(8), g.b[0xC], g.b[0xD], g.b[0xE], g.b[0xF]), (0x1234, 3, 5, 7, 9));
        // bits 9 and 2 copied, bit 1 (not in the mask) not
        assert_eq!(g.u32(0x10), 0x3C00 | 0x200 | 4);
    }

    #[test]
    fn melee_over_pops_to_the_fight() {
        let mut gl: goals::GoalQueue = [Goal::new(1), Goal::new(2), melee(3, 7, 0x8000), Goal::new(2)].into_iter().collect();
        let mut f = 0x0010_0001;
        assert_eq!(melee_codes(true, &mut f, &mut gl, None, 7, 0x13), MeleeAfter::Ended);
        assert_eq!(gl.len(), 1);
        assert_eq!(gl[0].kind(), 2);
        // stance 2 (bits 14-15) → +0x64 bits 20-21 = 2
        assert_eq!(f, 0x0020_0001);
        let mut gl: goals::GoalQueue = [Goal::new(1)].into_iter().collect();
        assert_eq!(melee_codes(true, &mut f, &mut gl, None, 7, 0x13), MeleeAfter::Start);
        assert!(gl.is_empty());
        let mut gl: goals::GoalQueue = [melee(3, 7, 0)].into_iter().collect();
        assert_eq!(melee_codes(false, &mut f, &mut gl, None, 7, 0x13), MeleeAfter::Nothing);
        assert_eq!(melee_codes(true, &mut f, &mut gl, None, 7, 0x12), MeleeAfter::Nothing);
        assert_eq!(gl[0].b[0xC], 0);
        assert_eq!(melee_codes(true, &mut f, &mut gl, None, 7, 0x11), MeleeAfter::Receive);
        assert_eq!(gl[0].b[0xC], 4);
    }

    #[test]
    fn signs() {
        assert_eq!((sign(-5), sign(0), sign(96)), (-1, 0, 1));
    }
}
