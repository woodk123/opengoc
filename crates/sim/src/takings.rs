// SPDX-License-Identifier: GPL-3.0-or-later
//! Business takings booked to the gang at the week end (helper run10_ai): the business branch of `Gangster_week`
//! 0x4C3AA0 (gang list `+0x1BC` and the lieutenants' `+0x1C0` gangsters) and the takings part of the lieutenant
//! week 0x48E140 (lists `+0xFC`, `+0x11C`). Both run inside `Gang_week_update` 0x6CFB30 (hood list weeklies)
//! before the finance close, so the week's `+0x4F0` / `+0x4F4` / cash already hold them there.
//!
//! **Verified inside every autosave** (saved right after the week end, `tests/run10_takings.rs`): for both computer
//! gangs of the four saves, legal `+0x4F0` = Σ gangsters on kinds 3 / 9 (`+0x138 − +0x13C`) + the gang's own kind
//! 3 / 9 tiles' profit, and illegal `+0x4F4` = Σ gangsters on kind 2 + own kind-2 tiles + Σ lieutenants' `+0x138`.
//!
//! Gangster_week also: order lists freed, `+0x150` bits 2/3/4; plain gangsters (no business) and their hoods run
//! [`member_week`] (HoodBase_week 0x460300 + Hood_week 0x6F9950 tail); business: life state cleared, pos = home,
//! `+0xC0` = 0 (helper run10_week2, docs/systems/gang_member_week.md).
//! Not done here: the tile vt `+0x34` on leaving his tile, `+0x154` / `+0xC0` of the runtime-only fields; the rest of
//! the lieutenant week (plans, schedule, role changes: business → gangster 0x4D9E10, arrested → Hood copy, his
//! squad's weeklies, vehicles); the weeklies of the gang's own hood lists (`+0x13C` …).

pub mod lt_week;

use crate::world::{ObjData, ObjId, World};

/// What [`book_takings`] did (for reports / tests).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Booked {
    /// Lieutenant week counts ([`lt_week`]).
    pub lt: lt_week::LtCounts,
    /// Gangsters running a business that booked takings.
    pub gangsters: u32,
    /// Gangsters that lost their business (not the controller of a kind 2 / 3 / 9 home tile any more).
    pub lost: u32,
    /// Lieutenants that booked takings.
    pub lieutenants: u32,
    pub legal: i32,
    pub illegal: i32,
    pub cash: i32,
    /// Gangsters without a business (plain `Hood_week` for him and his hoods).
    pub plain: u32,
    /// Members that ran [`member_week`].
    pub members: u32,
    /// Members that left the gang (loyalty / leave flag).
    pub left: u32,
    /// Members moved to the gang's HQ `+0x2D0` by virtual `+4` (run 29: `Civilian_set_pos` 0x5D1E50).
    pub moved_stub: u32,
    /// Gangsters' `+0x114` walks cut short after a hood who left the gang (BUGS.md GW6, `Gangster_week`).
    pub gangster_walks_cut: u32,
}

fn tile_at(w: &World, x: i32, y: i32) -> Option<(u8, Option<ObjId>)> {
    let c = &w.game.city;
    let (bw, bh) = (c.blocks_w as i32, c.blocks_h as i32);
    if x < 0 || y < 0 || x >= bw * 5 || y >= bh * 5 {
        return None;
    }
    let (bi, k) = (((y / 5) * bw + x / 5) as usize, ((y % 5) * 5 + x % 5) as u8);
    let t = c.blocks.get(bi)?.tiles.get(usize::from(k))?;
    // vt +0xA8 = the tile link's controller +0x2C (a linked part would forward to its anchor; not reached: no
    // gangster home of 70 981 in 487 saves is a linked part, run 49 d5)
    let ctrl = w.tile_links.find(bi, usize::from(k)).and_then(|l| l.f_2c.obj());
    Some((t.kind, ctrl))
}

fn byte(v: crate::gang_slots::GangBytes, g: u32) -> u8 {
    v.orig4()[(g & 3) as usize]
}

/// Books the week's business takings of gang `i`'s gangsters and lieutenants into the gang (`+0x4F0`, `+0x4F4`,
/// cash `+0x514`). `fix_stale_skim`: BUGS.md G8 (false = original).
pub fn book_takings(w: &mut World, i: usize, fix_stale_skim: bool, fix_gw6: bool) -> Booked {
    let mut out = Booked::default();
    lt_week::gang_lists_week(w, i, fix_stale_skim, fix_gw6, &mut out);
    out
}

/// Lieutenant takings booking of 0x48E140 (run at its start without the cash part, and at its end with it):
/// `+0x138 += +0x17C + +0x180 + +0x134`, skim when hostility − fear ≥ 65 and underpaid: attitude × amount >> 8 per
/// part, added to `+0x13C`; `+0x4F0 += +0x17C − skim`, `+0x4F4 += +0x180 − skim`; with `cash`: cash `+= +0x138 −
/// +0x13C`; `+0x17C`, `+0x180`, `+0x134` = 0. (The start sets `+0x138` = the sum; the end adds to it.)
pub(crate) fn lieutenant_booking(w: &mut World, i: usize, l: ObjId, set: bool, cash: bool, out: &mut Booked) {
    let ObjData::T1F(t) = &mut w.obj_mut(l).data else { return };
    let hb = &t.base.base.base;
    let a = &hb.base.base.base;
    let g = hb.flags & 0x1F;
    let (h, f) = (byte(a.hostility, g), byte(a.fear, g));
    let (legal, illegal, own) = (t.f_17c as i32, t.f_180 as i32, t.base.f_134 as i32);
    let sum = legal.wrapping_add(illegal).wrapping_add(own);
    t.base.f_138 = if set { sum as u32 } else { (t.base.f_138 as i32).wrapping_add(sum) as u32 };
    let (mut sl, mut si) = (0, 0);
    if i32::from(h) - i32::from(f) >= 0x41 && (hb.wage_paid as i16) < (hb.wage_demanded as i16) {
        let att = crate::hoods::attitude(h, f) as u32;
        sl = (att.wrapping_mul(legal as u32) as i32) >> 8;
        si = (att.wrapping_mul(illegal as u32) as i32) >> 8;
        t.base.f_13c = (t.base.f_13c as i32).wrapping_add(sl).wrapping_add(si) as u32;
    }
    t.f_17c = 0;
    t.f_180 = 0;
    t.base.f_134 = 0;
    let to_cash = (t.base.f_138 as i32).wrapping_sub(t.base.f_13c as i32);
    out.legal = out.legal.wrapping_add(legal - sl);
    out.illegal = out.illegal.wrapping_add(illegal - si);
    let gd = crate::week::gang_data_mut(w, i);
    gd.legal_income = (gd.legal_income as i32).wrapping_add(legal - sl) as u32;
    gd.illegal_income = (gd.illegal_income as i32).wrapping_add(illegal - si) as u32;
    if cash {
        out.lieutenants += 1;
        out.cash = out.cash.wrapping_add(to_cash);
        gd.cash = (gd.cash as i32).wrapping_add(to_cash) as u32;
    }
}

/// `Gangster_week` 0x4C3AA0 on a 0x1C (or the 0x1C part of a 0x1F, called from the lieutenant week).
pub(crate) fn gangster_week(w: &mut World, i: usize, c: ObjId, fix_stale_skim: bool, fix_gw6: bool, out: &mut Booked) {
    let (home, running) = match &w.obj(c).data {
        ObjData::T1C(t) => {
            let a = &t.base.base.base.base.base;
            ((i32::from(a.f_3e), i32::from(a.f_3f)), t.b_0 & 1 != 0)
        }
        ObjData::T1F(t) => {
            let a = &t.base.base.base.base.base.base;
            ((i32::from(a.f_3e), i32::from(a.f_3f)), t.base.b_0 & 1 != 0)
        }
        _ => return,
    };
    // both branches: +0x150 bit 4 and bits 2/3 cleared, the order lists and the current order +0x54 freed, the car
    // `+0x154` = 0 (decompile of 0x4C3AA0: before the return of each branch; run 51 m, an emulated played
    // week's gangsters / lieutenants still pointing at their car lose the reference)
    clear_orders(w, c);
    w.obj_mut(c).links.retain(|l| l.field != "+0x154");
    if let Some(t) = t1c_mut(&mut w.obj_mut(c).data) {
        t.b_0 &= !0x1C;
    }
    if !running {
        // Hood_week 0x6F9950 on himself, then the weekly virtual +0x50 of each of his hoods (+0x114)
        out.plain += 1;
        member_week(w, c, out);
        // Run 34 U3, BUGS.md GW6 (the same walk shape as `Lieutenant_week`'s `+0x1A0`): the `+0x114` walk of 0x4C3AA0
        // (loop test 0x4C3B84) keeps the called entry's node and goes on with its `next`; a hood who leaves the gang in his weekly is found
        // by 0x4D94F0 (Gang_remove_member's search of this gangster's `+0x114`, with the list's own cursor) and taken
        // out, his node goes to the free pool with `next` = 0 and the walk ends: the hoods behind him get no weekly.
        // A removed first entry is followed (cursor to the new head, advance flag `+0x130` cleared). Emulator: the
        // second played week of a shipped save, gangster 0x1C3D's walk stops after 0x13A2 (0x154E keeps his gang).
        let mut k = 0usize;
        while let Some(&h) = w.obj(c).child_list("hoods").get(k) {
            member_week(w, h, out);
            match lt_week::next_weekly_member_index(w.obj(c).child_list("hoods"), k, h, fix_gw6) {
                Some(next) => k = next,
                None => {
                    out.gangster_walks_cut += 1;
                    break;
                }
            }
        }
        return;
    }
    // business: life state cleared, off his tile (vt +0x34 of the tile at his position, decompile of 0x4C3AA0) and
    // the position = the home tile (sub-tile kept) without joining its list (run 29): he is listed again by the first
    // move that changes his tile (World::unlink_until_moved, recorded at the home tile)
    w.tile_people.leave(c);
    if let Some(a) = w.obj_mut(c).data.actor_mut() {
        a.bits_24b = 0;
        a.base.pos.x = home.0 as i16;
        a.base.pos.y = home.1 as i16;
    }
    w.unlink_until_moved(c);
    let Some((kind, ctrl)) = tile_at(w, home.0, home.1) else {
        w.obj_mut(c).links.retain(|l| l.field != "+0xC0");
        return;
    };
    let Some(t) = t1c_mut(&mut w.obj_mut(c).data) else { return };
    if kind > 1 && (kind < 4 || kind == 9) && ctrl != Some(c) {
        // returns before +0xC0 = 0
        t.b_0 &= !1;
        out.lost += 1;
        return;
    }
    let hb = &t.base.base;
    let a = &hb.base.base.base;
    let g = hb.flags & 0x1F;
    let r = crate::hoods::gangster_takings(
        byte(a.hostility, g),
        byte(a.fear, g),
        hb.wage_paid as i16,
        hb.wage_demanded as i16,
        t.f_134 as i32,
        t.f_13c as i32,
        fix_stale_skim,
    );
    t.f_138 = r.takings as u32;
    t.f_13c = r.skimmed as u32;
    t.f_134 = 0;
    out.gangsters += 1;
    out.cash = out.cash.wrapping_add(r.to_gang);
    let gd = crate::week::gang_data_mut(w, i);
    match kind {
        2 => {
            gd.illegal_income = (gd.illegal_income as i32).wrapping_add(r.to_gang) as u32;
            out.illegal = out.illegal.wrapping_add(r.to_gang);
        }
        3 | 9 => {
            gd.legal_income = (gd.legal_income as i32).wrapping_add(r.to_gang) as u32;
            out.legal = out.legal.wrapping_add(r.to_gang);
        }
        _ => {}
    }
    gd.cash = (gd.cash as i32).wrapping_add(r.to_gang) as u32;
    // +0xC0 (his lieutenant) = 0 (every saved business gangster has none, tests/run10_week2.rs)
    w.obj_mut(c).links.retain(|l| l.field != "+0xC0");
}

fn t1c_mut(d: &mut ObjData) -> Option<&mut formats::save::objects::person::Type1C> {
    match d {
        ObjData::T1C(t) => Some(t),
        ObjData::T1F(t) => Some(&mut t.base),
        _ => None,
    }
}

/// The order lists of a person freed (`HoodBase_week` 0x460300: the current order `+0x54` and the queue `+0x88`;
/// `Gangster_week` 0x4C3AA0 also the list `+0x140` of a 0x1C / 0x1F, disassembly 0x4C3AB8..0x4C3ADD) and the links into
/// them. Run 34 U3: the queue `+0x88` (`HoodBase::routes`) was kept, so a hood's queued orders of the last processing
/// (e.g. a home order 0x10 of the reschedule) survived the week end and raised his arming danger in `Gang_ai_arm`
/// 0x6DBFE0 (a second played week: lieutenant 0x1C3D had an extra sort draw).
pub(crate) fn clear_orders(w: &mut World, id: ObjId) {
    let o = w.obj_mut(id);
    match &mut o.data {
        ObjData::T1C(t) => t.routes.clear(),
        ObjData::T1F(t) => t.base.routes.clear(),
        _ => {}
    }
    if let Some(c) = o.data.civilian_mut() {
        c.base.route = None;
    }
    if let Some(hb) = hood_base_mut(&mut o.data) {
        hb.routes.clear();
    }
    o.links.retain(|l| !l.field.starts_with("route.") && !l.field.starts_with("routes_88.") && !l.field.starts_with("routes_140."));
}

/// Virtual `+4` of the gang member classes 0x1A / 0x1B / 0x1C / 0x1D / 0x1F = `Civilian_set_pos` 0x5D1E50 (run 29,
/// VtSlot) to the HQ `+0x2D0` of gang `gang` (`HoodBase_week` 0x460300, `(**(*this + 4))(gang + 0x2D0)`): nothing in
/// life state 3; off the map only `+0x6C` = 0x36; else `+0x6C` = the street kind of a street tile or 0x29, the
/// position (with the sub-tile bytes), and `Entity_set_pos` 0x7125C0 unlinks him from his tile and links him at the
/// head of the HQ tile's list (also when he stands there already). The saves (written right after the week end)
/// have every not-arrested member of a gang on its HQ tile except the business gangsters. Returns whether he moved.
fn move_to_hq(w: &mut World, id: ObjId, gang: ObjId) -> bool {
    let Some(gi) = w.gangs.iter().position(|s| s.boss == gang) else { return false };
    let p = crate::week::gang_data(w, gi).pos_2d0.clone();
    let tile = crate::gang_ai_recruit::saved_tile(w, p.x.into(), p.y.into()).map(|t| {
        let m = crate::map::Tile::from_saved(t);
        if m.kind == 0 { m.street_kind } else { 0x29 }
    });
    let Some(c) = crate::tick::people::civ_mut(&mut w.obj_mut(id).data) else { return false };
    if c.base.base.bits_24b == 3 {
        return false;
    }
    let Some(k) = tile else {
        c.street_kind = 0x36;
        return false;
    };
    c.street_kind = k;
    let e = &mut c.base.base.base.pos;
    (e.x, e.y, e.f_4, e.f_5) = (p.x, p.y, p.f_4, p.f_5);
    w.tile_people.leave(id);
    w.place_on_map(id);
    true
}

/// `HoodBase_week` 0x460300 for a gang member (`+0x74` set), then the tail of `Hood_week` 0x6F9950 for a hood /
/// gangster (weapon `+0xC4` = 0, `+0xB8` bit 0 cleared). Code-read at 0x460300; the
/// numbers (`hoods::member_week`) are golden-checked in `hoods.rs`. Marks every saved member carries after the week
/// end (`+0x84 & 0x200000`, `+0x11` = 2, `+0x5C` = 0) are checked in tests/run10_week2.rs.
///
/// 1. `+0x5C..+0x5F` = 0; `+0x84` bits 0x20, 0x40000, 0x800000 cleared; the week counter in bits 5-7 of `+0xA0`
///    ([`crate::hoods::age_a0`]) and `+0x28` bits 5/6, escort link `+0xA4` cleared; the current order and the route list freed.
/// 2. With a gang: life state `+0x24` cleared, `+0x11` = 2, anim `+0x59` = `Sprite_anim_index(+0x58, 2)`,
///    `+0x0E` = `+0x10` = 0; not arrested → virtual `+4` (gang `+0x2D0`, [`move_to_hq`]).
/// 3. `+0x9D` + 1 up to 255; suspicion −10 %; `+0x84 |= 0x200000`; wage demand / loyalty; underpaid → hostility
///    +4 (vt `+0x6C`); loyalty < 16 or `+0x84 & 0x100000` and not arrested → `Gang_remove_member` 0x6D87A0
///    (`actions::sack`; then `LastWeekReport_add_recruit` 0x438580 on the object with his id when alive: report
///    entry kind 1, run 30 EmuWeek golden `run30_weekly::member_leaves_golden`);
///    `+0x84 &= !0x100000`.
pub fn member_week(w: &mut World, id: ObjId, out: &mut Booked) {
    let Some(gang) = w.obj(id).link("+0x74").and_then(crate::world::Ref::obj) else {
        // 0x4603A9: an unlinked hood still takes the civilian weekly, even from a gang's pool list.
        if let Some(kit) = w.person_kit() {
            crate::objects_week::hood_week_no_gang(w, id, &kit.map, &kit.territory);
        }
        return;
    };
    let actions = w.tables.actions.clone();
    clear_orders(w, id);
    // `HoodBase_week` 0x460300 step 1 clears `+0x28` bits 5-6 (the seen-list count) as well: the list is empty from
    // here on, so its `+0x2C` links go (see `objects_week::hood_week_before`).
    crate::patrol::officer::week_clears_seen_links(&mut w.obj_mut(id).links);
    let o = w.obj_mut(id);
    // 0x460326 clears the escort even for a member who stays under arrest.
    o.links.retain(|l| l.field != "+0xA4");
    let Some(hb) = hood_base_mut(&mut o.data) else { return };
    hb.base.seen_by_gang = crate::gang_slots::GangBytes::ZERO;
    hb.flags &= !(0x20 | 0x4_0000 | 0x80_0000);
    hb.bits_a0 = crate::hoods::age_a0(hb.bits_a0);
    let c = &mut hb.base;
    c.base.base.bits_24b = 0;
    c.base.base.base.f_11 = 2;
    c.base.anim = crate::tick::people::anim_index(&actions, c.base.f_58, 2);
    c.base.base.base.f_0e = 0;
    c.base.base.base.f_10 = 0;
    let move_home = hb.flags & 0x80 == 0;
    if hb.f_9d != 0xFF {
        hb.f_9d += 1;
    }
    hb.suspicion = crate::hoods::decay_suspicion(hb.suspicion as i16) as u16;
    hb.flags |= 0x20_0000;
    let g = (hb.flags & 0x1F) as u8;
    let arrested = hb.flags & 0x80 != 0;
    let leave_flag = hb.flags & 0x10_0000 != 0;
    let state = crate::hoods::WageState { paid: hb.wage_paid as i16, demanded: hb.wage_demanded as i16, loyalty: hb.loyalty };
    // not arrested: virtual +4 to the gang's HQ +0x2D0 (before the +0x9D / suspicion / wage part in the original;
    // those do not read the position)
    if move_home && move_to_hq(w, id, gang) {
        out.moved_stub += 1;
    }
    let Some(inputs) = crate::actions::wage_inputs(w, id, g) else { return };
    let r = crate::hoods::wage_week(state, crate::hoods::wage_demand(&inputs));
    if let Some(hb) = hood_base_mut(&mut w.obj_mut(id).data) {
        hb.wage_demanded = r.state.demanded as u16;
        hb.loyalty = r.state.loyalty;
    }
    if r.hostility_up {
        crate::actions::change_hostility(w, id, g, 4);
    }
    if crate::hoods::leaves_gang(r.state.loyalty, arrested, leave_flag) {
        out.left += 1;
        let gid = w.obj(id).game_id;
        crate::actions::sack(w, gang, id);
        // 0x664E30 on his id (a released lieutenant / gangster is a new hood object); alive → 0x438580
        w.refresh_index();
        let now = gid.and_then(|g| w.lookup(g)).unwrap_or(id);
        if !w.is_removed(now) && w.obj(now).data.life_state().unwrap_or(0) == 0 {
            crate::tick::order_steps4::add_found_report(w, now);
        }
    }
    let o = w.obj_mut(id);
    if let Some(hb) = hood_base_mut(&mut o.data) {
        hb.flags &= !0x10_0000;
    }
    match &mut o.data {
        ObjData::Hood(h) => {
            h.weapon = 0;
            h.bits_b8 &= !1;
        }
        ObjData::T1C(t) => {
            t.base.weapon = 0;
            t.base.bits_b8 &= !1;
        }
        // run 51 m: a lieutenant's `Gangster_week` 0x4C3AA0 part reaches `Hood_week` 0x6F9950 too (an emulated save:
        // the lieutenants' weapon 9 / `+0xB8` bit 0 of the played week's last order are cleared)
        ObjData::T1F(t) => {
            t.base.base.weapon = 0;
            t.base.base.bits_b8 &= !1;
        }
        _ => {}
    }
    out.members += 1;
}

fn hood_base_mut(d: &mut ObjData) -> Option<&mut formats::save::objects::person::HoodBase> {
    match d {
        ObjData::T1A(p) => Some(&mut p.base),
        ObjData::T1B(p) => Some(&mut p.base),
        ObjData::T1C(p) => Some(&mut p.base.base),
        ObjData::Hood(p) => Some(&mut p.base),
        ObjData::T1F(p) => Some(&mut p.base.base.base),
        _ => None,
    }
}

#[cfg(test)]
mod unlinked_week_tests {
    use super::*;

    #[test]
    #[ignore = "requires the installed scenario and tables"]
    fn linked_member_drops_escort_at_the_weekly_reset() {
        use crate::patrol::officer::{link_obj, set_link};
        let dir = formats::GameDir::locate(&[]).unwrap();
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let original = World::from_save(save, tables);
        for arrested in [false, true] {
            let mut w = original.clone();
            let boss = w.gangs[0].boss;
            let member = w.obj(boss).child_list("t1f_a")[0];
            let officer = w.lists.t21.unwrap();
            set_link(&mut w, member, "+0x74", Some(boss));
            set_link(&mut w, member, "+0xA4", Some(officer));
            let hb = hood_base_mut(&mut w.obj_mut(member).data).unwrap();
            hb.flags = if arrested { 0x80 } else { 0 };
            hb.loyalty = 200;
            member_week(&mut w, member, &mut Booked::default());
            assert_eq!(link_obj(&w, member, "+0xA4"), None);
            assert_eq!(link_obj(&w, member, "+0x74"), Some(boss));
            assert_eq!(w.obj(member).data.hood_base().unwrap().flags & 0x80 != 0, arrested);
        }
    }

    /// Fabricated hood fields and seed; the copied world supplies the map and class scaffolding.
    #[test]
    #[ignore = "requires an install and a copied save selected through WF_SAVEDIR and WF_SAVE"]
    fn unlinked_pool_hood_still_runs_weekly() {
        use formats::GameDir;
        use crate::rng::GameRng;
        let game = GameDir::locate(&[]).unwrap_or_else(|_| GameDir::new(std::path::PathBuf::new()));
        let file = std::path::PathBuf::from(std::env::var_os("WF_SAVEDIR").expect("WF_SAVEDIR")).join(std::env::var_os("WF_SAVE").expect("WF_SAVE"));
        let tables = formats::tables::Tables::load(&game).expect("tables");
        let save = formats::save::parse(&std::fs::read(file).unwrap()).expect("save");
        let assets = crate::world::GameAssets { doors: vec![[0; 4]; 4096], ..Default::default() };
        let mut w = World::from_save(save, tables).after_game_load().with_assets(assets);
        let map = w.place_map_shared();
        let home = (0..map.tiles_h()).find_map(|y| (0..map.tiles_w()).find_map(|x| {
            let mut rng = GameRng::new(1);
            crate::behaviour::building_enterable(&mut rng, &crate::objects_week::Streets(&map), x as i16, y as i16).then_some((x as u8, y as u8))
        })).expect("enterable home scaffold");
        let template = w.objects.iter().find_map(|o| match &o.data {
            ObjData::Hood(h) => Some(h.clone()), _ => None,
        }).expect("hood scaffold");
        let gang = w.gangs[0].boss;
        let id = w.add_object(crate::world::Class::Hood, ObjData::Hood(template), Some((gang, "hoods_a")));
        let hb = hood_base_mut(&mut w.obj_mut(id).data).unwrap();
        hb.flags = 0x84_0020;
        hb.f_9d = 7;
        hb.bits_a0 = 0;
        hb.base.base.base.f_3e = formats::save::objects::Coord(home.0.into());
        hb.base.base.base.f_3f = formats::save::objects::Coord(home.1.into());
        w.rng = GameRng::new(1);
        member_week(&mut w, id, &mut Booked::default());
        let mut expected = GameRng::new(1);
        expected.next();
        assert_eq!(w.rng, expected, "the unlinked hood's home entrance test draws once");
        let hb = w.obj(id).data.hood_base().unwrap();
        assert_eq!(hb.f_9d, 8);
        assert_eq!(hb.bits_a0, 0x20);
        assert_eq!(hb.flags & 0x84_0020, 0);
        assert_eq!(hb.base.base.base.base.f_11, 2);
    }
}
