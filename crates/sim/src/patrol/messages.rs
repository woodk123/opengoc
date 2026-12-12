// SPDX-License-Identifier: GPL-3.0-or-later
//! The message handlers of detectives (`Detective_message` 0x745E70, virtual `+0x5C` of type 0x12) and FBI
//! leaders (0x583400) — docs/systems/patrols.md "Messages". Their squads report through the boss's message
//! stack (`+0x60`, 0x745E30 / 0x5833C0; delivered by virtual `+0x58` 0x745DE0 / 0x583370 every 16th tick); the
//! policemen's / agents' own handlers are [`super::officer::officer_message`].
//!
//! Codes (sender = `from`): 0, 3, 4 attacked / shot at → shoot back at an officer sender's pick, else a **chase
//! order** (type 0x1A) on the sender — unless already chasing; 1 release (his waiting stop goal and every squad
//! member's); 2, 5 count the squad's tail goals with flag 0x40 into the order's `+0x20`; 6 car (getting in /
//! out, escort arrival: not modelled); 7 (detective only) a squad member saw a hood → `Detective_stop` when he
//! escorts no prisoner and the hood is not arrested; 0x14 (detective only) a hood doing a crime (order 0x19,
//! 0x1A, 0x1C) → chase order; anything else → the policeman's / agent's handler. While a detective drives a
//! prisoner (escort order 0x20 in phase 2) only codes 0, 3, 4 (car `+0x40`, unreachable) and 6 are handled.

use super::officer::{self, OfficerOptions, Street};
use crate::tick::people::{self, Person, PeopleRun};
use crate::world::{ObjId, World};

/// `Detective_suspend_order` 0x74A360: the current order is made resumable and put at the front of the queue
/// (`+0x54` = 0): wait (1) and gather (0x1E) lose their done bit; escort (0x20) restarts at phase 0 except from
/// phases 0 and 2 (from phase 3 the prisoner `+0xBC` also stands for 12000 ticks: [`prisoner_stands`]);
/// investigate (0x21) restarts at phase 0, from phase 3 at phase 2, phases 0 and 2 stay; types 0, 3, 0xC, 0xE,
/// 0x10, 0x15, 0x1A, 0x1D, 0x22, 0x23 restart at phase 0, 1 / 0x1E also lose the done bit; other types unchanged.
pub fn suspend_order(p: &mut Person, w: &mut World, r: &mut PeopleRun) {
    let Some(o) = p.order.as_mut() else { return };
    let mut f = people::order_flags(o);
    let phase = (f >> 10) & 0x1F;
    let mut stand = false;
    match o.f_10 {
        // run 35 B2 (0x74A360: the `break` of these cases falls into the phase clear at 0x74A420): the phase bits
        // 10..14 are cleared too (busy week 0 tick 9170: a detective's suspended wait order came back in phase 1)
        0 | 3 | 0xC | 0xE | 0x10 | 0x15 | 0x1A | 0x1D | 0x22 | 0x23 => f &= 0x83FF,
        1 | 0x1E => f &= !1 & 0x83FF,
        0x20 => match phase {
            0 | 2 => {}
            3 => {
                f &= 0x83FF;
                stand = true;
            }
            _ => f &= 0x83FF,
        },
        0x21 => match phase {
            0 | 2 => {}
            3 => f = f & 0x8BFF | 0x800,
            _ => f &= 0x83FF,
        },
        _ => {}
    }
    people::set_order_flags(o, f);
    if stand {
        prisoner_stands(p, w, r);
    }
    officer::queue_push_front(p, w);
}

/// The escort's prisoner (`+0xBC`) stands for 12000 ticks (0x74A3B9.., run 35 M2, from the disassembly): a gangster
/// (0x1C / 0x1F) through `Gangster_squad_stop` 0x4DB3D0(0, 12000) (on pavement: he and his squad, slot `+0x80`), anyone
/// else gets the stop goal `GoalList_push_stop` 0x565C30(0, 12000) on his order's list, without slot `+0x80` (the
/// original reads his order `+0x54` without a test: none → counted, nothing done). Run 36 F: emulator cases of an
/// escort suspended in phase 3 with a gangster prisoner on pavement and off it (`order_steps4_golden::suspend2_golden`:
/// the stand goal, its 12000 ticks, the extra draw and the seed equal). Run 36 H: the 0x1D hood 0x1D50 given an order
/// (`pord`, sus_15..17 of the same file): `GoalList_push_stop` puts one stop goal (kind 1, mode 0, 12000 ticks) on his
/// order's list, no draw, equal.
fn prisoner_stands(p: &Person, w: &mut World, r: &mut PeopleRun) {
    let Some(pr) = officer::link_obj(w, p.id, "+0xBC") else { return };
    let Some(mut pp) = r.load(w, pr) else { return };
    let class = w.obj(pr).data.entity().map_or(0, |e| e.kind);
    if matches!(class, 0x1C | 0x1F) {
        crate::tick::pace::squad_stop(&mut pp, w, r, 0, 12000);
    } else if pp.order.is_some() {
        officer::push_stop(&mut pp, 0, 12000);
    } else {
        r.stubs.hit("Detective_suspend_order: prisoner without an order +0x54 (the original crashes)");
        return;
    }
    r.store(w, &pp);
}

/// `Detective_take_order` 0x74A4C0 (leader 0x587310): a vehicle head goal is kept aside (the car's `+0x40`:
/// stub), the current order is suspended ([`suspend_order`]), the given order becomes current (no goals), the
/// kept vehicle goal goes back on, the squad copies the order (`+0xC8`) and the head goal starts (`+0x80`).
pub fn take_order(p: &mut Person, w: &mut World, r: &mut PeopleRun, st: &Street, head: formats::save::objects::person::RouteHead, target: Option<ObjId>) {
    let kept = if p.order.is_some() && p.goals.front().is_some_and(|g| g.kind() == 10) {
        r.stubs.hit("Detective_take_order: car slot +0x40 (vehicle goal kept)");
        p.goals.pop_front()
    } else {
        None
    };
    suspend_order(p, w, r);
    // a new order object (`Order_ctor` 0x568670 draws the next order id) gets a copy of the given one
    // (`Order_copy` 0x567220 copies `+0` / `+2`, so the copy keeps the GIVEN order's ids; emulator, spot_order_golden)
    let _fresh = people::new_order(r.next_order_id);
    p.order = Some(head);
    p.goals.clear();
    officer::set_link(w, p.id, "route.+0x1C", target);
    if let Some(g) = kept {
        p.goals.push_front(g);
    }
    super::squad::copy_order_to_squad(p, w, r, st);
    officer::start_goal(p, w, r);
}

/// A chase order (type 0x1A) on `from` at his position, given with [`take_order`].
fn chase(p: &mut Person, w: &mut World, r: &mut PeopleRun, st: &Street, from: ObjId) {
    let Some(v) = officer::view(w, from) else { return };
    let mut head = people::new_order(r.next_order_id);
    head.f_10 = 0x1A;
    head.pos_14.x = v.pos.x;
    head.pos_14.y = v.pos.y;
    head.pos_14.f_4 = v.pos.sx as u8;
    head.pos_14.f_5 = v.pos.sy as u8;
    take_order(p, w, r, st, head, Some(from));
}

/// Code 6 ("the car arrived", sender 0) of the detective's handler 0x745E70 (the FBI leader's 0x583400 is the same, with his prisoner at `+0xB8`).
/// Not busy in a car (slot `+0xA4`): an escort (0x20) in phase 2 ignores it; without an order he leaves the car's
/// passenger list; an escort in another phase goes to phase 2 and loses its head goal (the 12000-tick wait of
/// phase 1). Busy in a car (a vehicle goal not yet in phase 3, at the head or in a tail goal): the vehicle goal
/// (his and every member's) goes to phase 3, he leaves the car's list and a prisoner (`+0xBC`) gets the message
/// himself. The car's re-send each tick while he stays on board is the original's too.
pub fn car_arrived(p: &mut Person, w: &mut World, r: &mut PeopleRun) {
    if p.body.life != 0 {
        return;
    }
    let car = w.obj(p.id).child_list("vehicle").first().copied();
    if !crate::tick::messages::busy_in_car(p) {
        let Some(o) = p.order.as_ref() else {
            if let Some(c) = car {
                crate::car_riders::remove_passenger(w, c, p.id);
            }
            return;
        };
        if o.f_10 == 0x20 {
            if super::squad::phase(p) == 2 {
                return;
            }
            super::squad::set_phase(p, 2);
            p.goals.pop_front();
        }
        return;
    }
    let set3 = |gl: &mut crate::tick::goals::GoalQueue| {
        if let Some(h) = gl.front_mut() {
            let g = if h.kind() == 6 { h.sub.front_mut() } else { Some(h) };
            if let Some(g) = g.filter(|g| g.kind() == 10) {
                g.b[0xC] = 3;
            }
        }
    };
    set3(&mut p.goals);
    if let Some(c) = car {
        crate::car_riders::remove_passenger(w, c, p.id);
    }
    for m in w.obj(p.id).child_list("members").to_vec() {
        if let Some(mut mp) = Person::load(w, m) {
            if mp.order.is_some() {
                set3(&mut mp.goals);
                mp.store(w);
            }
        }
    }
    if let Some(pr) = officer::link_obj(w, p.id, if p.body.class == 0x14 { "+0xB8" } else { "+0xBC" }) {
        crate::tick::messages::send(w, r, pr, None, 6);
    }
}

/// What a detective / FBI leader busy in a car (slot `+0xA4`) does with a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusyAnswer {
    /// Car slot `+0x40` (`Vehicle_park` 0x615730).
    Park,
    /// The busy path of [`car_arrived`].
    Arrived,
    Ignore,
}

/// The busy branch of 0x745E70 / 0x583400 (jump table of codes 0..6): codes 0 / 3 / 4 park the car unless his
/// order (type, flags) is an escort (0x20) in phase 2 or 3; code 6 is the car's arrival; any other code is
/// ignored. Emulator golden `tools/tick2cases.py busy`.
pub fn busy_answer(code: u8, order: Option<(u8, u16)>) -> BusyAnswer {
    match code {
        0 | 3 | 4 => {
            let phase = order.filter(|o| o.0 == 0x20).map(|o| (o.1 >> 10) & 0x1F);
            if matches!(phase, Some(2 | 3)) {
                BusyAnswer::Ignore
            } else {
                BusyAnswer::Park
            }
        }
        6 => BusyAnswer::Arrived,
        _ => BusyAnswer::Ignore,
    }
}

/// 0x745E70 and 0x583400 count each tailing member once, including
/// the leader. The reported target can be null when sight is lost.
/// Neither handler reads the target for codes 2 and 5.
pub(crate) fn tail_report(p: &mut Person, w: &World) {
    if p.body.life != 0 || crate::tick::messages::busy_in_car(p) {
        return;
    }
    let Some(order) = p.order.as_mut() else { return };
    if order.f_10 == 0x20 && (people::order_flags(order) >> 10) & 0x1F == 2 {
        return;
    }
    let tails = |gl: &crate::tick::goals::GoalQueue| gl.iter().any(|g| g.kind() == 6 && g.u32(0x18) & 0x40 != 0);
    let mut n = u32::from(tails(&p.goals));
    for &m in w.obj(p.id).child_list("members") {
        if let Some(mp) = Person::load(w, m) {
            n += u32::from(tails(&mp.goals));
        }
    }
    order.f_20 = formats::save::objects::Wide(n);
}

/// The boss's handler (0x745E70 for detectives, 0x583400 for FBI leaders) on the boss in memory.
pub fn boss_message(p: &mut Person, w: &mut World, r: &mut PeopleRun, st: &Street, from: ObjId, code: u8, o: OfficerOptions) {
    let Some(force) = officer::force_of(p.body.class) else { return };
    let detective = p.body.class == 0x12;
    if matches!(code, 2 | 5) {
        return tail_report(p, w);
    }
    if p.body.life != 0 || from == p.id {
        return;
    }
    // slot +0xA4 = `Person_in_car` 0x5DDD60 (VtSlot, run 9). Busy in a car: codes 0 / 3 / 4 park the car (car
    // slot +0x40 = `Vehicle_park` 0x615730; detective +0xB8, leader +0xB4) unless he escorts in phase 2 or 3,
    // code 6 is the car's arrival (busy path of [`car_arrived`]), everything else is ignored.
    if crate::tick::messages::busy_in_car(p) {
        match busy_answer(code, p.order.as_ref().map(|o| (o.f_10, people::order_flags(o)))) {
            BusyAnswer::Park => {
                if let Some(c) = w.obj(p.id).child_list("vehicle").first().copied() {
                    crate::tick::officer_die::park_car(w, r, c);
                }
            }
            BusyAnswer::Arrived => car_arrived(p, w, r),
            BusyAnswer::Ignore => {}
        }
        return;
    }
    let order_type = p.order.as_ref().map(|o| o.f_10);
    let escorting = p.order.as_ref().is_some_and(|o| o.f_10 == 0x20 && (people::order_flags(o) >> 10) & 0x1F == 2);
    let sv = officer::view(w, from);
    let sclass = sv.map_or(0, |v| v.class);
    if escorting {
        return;
    }
    match code {
        0 | 3 | 4 => {
            if matches!(sclass, 0x11..=0x14) {
                let t = officer::pick_target(p, w, r, st, None, force, o);
                officer::fire_slot(p, w, r, t);
            } else if order_type != Some(0x1A) {
                chase(p, w, r, st, from);
            }
        }
        1 => {
            if let Some(g) = p.goals.front_mut() {
                if g.kind() == 1 || g.kind() == 12 {
                    g.set_i16(8, 1);
                }
            }
            for m in w.obj(p.id).child_list("members").to_vec() {
                if let Some(mut mp) = Person::load(w, m) {
                    // the members' handler with sender 0: only the release itself
                    if mp.body.life == 0 {
                        if let Some(g) = mp.goals.front_mut() {
                            if g.kind() == 1 || g.kind() == 12 {
                                g.set_i16(8, 1);
                            }
                        }
                    }
                    mp.store(w);
                }
            }
        }
        6 => car_arrived(p, w, r),
        7 if detective => {
            let free = officer::link_obj(w, p.id, "+0xBC").is_none();
            if free && sv.is_some_and(|v| v.flags_84 & 0x80 == 0) {
                officer::detective_stop(p, w, r, st, from);
            }
        }
        7 => {
            // FBI leader 0x583400: code 7 with no prisoner (+0xB8) and the hood not arrested → slot +0x104
            // (`FbiLeader_stop` 0x5867D0)
            let free = officer::link_obj(w, p.id, "+0xB8").is_none();
            if free && sv.is_some_and(|v| v.flags_84 & 0x80 == 0) {
                officer::fbi_leader_stop(p, w, r, st, from);
            }
        }
        0x14 if detective => {
            let crime = sv.is_some_and(|v| (0x1A..0x20).contains(&v.class))
                && w.obj(from).data.civilian().and_then(|c| c.base.route.as_ref()).is_some_and(|rt| matches!(rt.head.f_10, 0x19 | 0x1A | 0x1C));
            if crime && order_type != Some(0x1A) {
                chase(p, w, r, st, from);
            }
        }
        _ => officer::officer_message(p, w, r, st, from, code, o),
    }
}
