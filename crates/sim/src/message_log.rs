// SPDX-License-Identifier: GPL-3.0-or-later
//! The players' message logs (game `+0x24D4 + 4·gang`, class 0x15's data; docs/systems/message_log.md):
//! `MessageLog_add` 0x481C20 with its duplicate filter 0x481E20 and the message makers 0x480360 (the
//! under-attack line), 0x480700 (the fight-on line) and 0x481000 (the seen-moving-round-here line).
//!
//! Each gang has one log with four lists (0 Combat Messages, 1 Gangsters and Police, 2 Failed Orders,
//! 3 Waiting/Priority). A message keeps *what happened* (kind, who, where); the original's text
//! `From: <name>\nLocation: <place>\nMessage: <text>` is built by [`LogMessage::text`] when it is shown (the names
//! come from `Names.dat`, which the simulation does not hold). Not reproduced: the log window itself, the
//! beep / flashing button (the [`Log::alert`] flags say that one is due), the weekly-report entry 0x4386E0.

use crate::behaviour::Pos;
use crate::news::{self, Ctx, LocInput};
use crate::patrol::point::distance;
use crate::world::{ObjId, World};
use formats::tables::exe_news::News;

/// The kinds the makers above use (byte `+1` of the message). The category of a kind is [`category`].
pub const KIND_UNDER_ATTACK: u8 = 0;
pub const KIND_FIGHT: u8 = 2;
pub const KIND_SEEN: u8 = 7;
/// 0x4808C0 (the kidnapped line), 0x480A90 (the police raid line), 0x480C60 (the F.B.I. raid line), 0x480E30
/// (the arrested line); helper officerdie, strings read from the exe.
pub const KIND_KIDNAPPED: u8 = 3;
pub const KIND_POLICE_RAID: u8 = 4;
pub const KIND_FBI_RAID: u8 = 5;
pub const KIND_ARRESTED: u8 = 6;
/// 0x480530 "DEAD!" (helper crimerep; kind, gate and position checked in the emulator, docs/systems/crime_reports.md).
pub const KIND_DEAD: u8 = 1;
/// 0x481290 "<order> order failed.".
pub const KIND_ORDER_FAILED: u8 = 8;
/// 0x481480 "I'm waiting to do the <order> order." (`Gangster_wait_order` 0x4DC130; the order he had before).
pub const KIND_WAITING: u8 = 9;
/// 0x481670 "I'm about to start the <order> order.".
pub const KIND_ORDER_START: u8 = 10;
/// 0x481860 "I've completed the <order> order.".
pub const KIND_ORDER_DONE: u8 = 11;
/// Fan edition (docs/fan_gang_merger.md): a bankrupt gang joined forces with another gang (`gang_merger`).
pub const KIND_MERGER: u8 = 0x42;

/// `0x481C20`'s switch: 0..=2 → 0, 3..=7 → 1, 8 → 2, 9..=11 → 3, else none (the message is dropped).
pub fn category(kind: u8) -> Option<usize> {
    match kind {
        0..=2 => Some(0),
        3..=7 => Some(1),
        8 => Some(2),
        9..=11 => Some(3),
        KIND_MERGER => Some(1),
        _ => None,
    }
}

/// The list titles (`0x47FE00`).
pub static TITLES: crate::news::NewsList<4> = crate::news::NewsList::new([News::TitleCombat, News::TitleGangsters, News::TitleFailed, News::TitleWaiting]);

/// 0x481E20 skips three lines and compares from the second byte of
/// the next line. For a gang member the skipped byte is the colour
/// escape, leaving the ink and quoted name. An unaffiliated person's
/// name is inline, so the fourth line is empty. Snapshot this when
/// the message arrives, before a promotion or reuse of the object.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sighting {
    Line(Vec<u8>),
    // A bare World in a simulation test may have no Names.dat.
    Indices(u8, u8, u8, u8, u8, u8),
}

fn sighting(w: &World, id: ObjId) -> Option<Sighting> {
    let data = &w.obj(id).data;
    let h = data.hood_base()?;
    let g = gang_number(h.flags);
    if g == 0xF {
        return None;
    }
    let ink = gang_ink(w, slot(w, g));
    let line = |first: &[u8], nick: &[u8], last: &[u8]| {
        let mut bytes = [first, b" \"", nick, b"\" ", last].concat();
        bytes.truncate(bytes.iter().position(|&b| b == b'\n').unwrap_or(bytes.len()));
        bytes.insert(0, ink);
        Sighting::Line(bytes)
    };
    if let crate::world::ObjData::Gang(boss) = data {
        fn field(s: &[u8]) -> &[u8] {
            s.split(|&c| c == 0).next().unwrap_or_default()
        }
        return Some(line(field(&boss.first_name), field(&boss.nick_name), field(&boss.second_name)));
    }
    let a = data.actor()?;
    let (sex, group) = crate::new_game::sex_and_group(w.layout, a).unwrap_or((0, 0));
    if let Some(names) = &w.assets {
        let get = |index, which| names.name_get(index, group, which, sex);
        if let (Some(first), Some(nick), Some(last)) = (get(a.face, 1), get(h.nickname, 3), get(a.face_part, 2)) {
            return Some(line(first, nick, last));
        }
    }
    Some(Sighting::Indices(ink, sex, group, a.face, h.nickname, a.face_part))
}

/// One message of a log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogMessage {
    /// `+0x14`: a running number (global 0x79B64C); a message that replaces an older one takes the older number.
    pub id: u32,
    pub kind: u8,
    /// The person the message speaks of ("From:"): the one who is under attack / has seen someone.
    pub who: ObjId,
    /// 0x481000: the person who was seen.
    pub seen: Option<ObjId>,
    /// `+0xC`: where it happened.
    pub pos: Pos,
    /// The order type of the order reports (kinds 8 to 11; printed by `Order_name` 0x561450 = the `crime.txt`
    /// record's crime string); 0 for the other kinds.
    pub order: u8,
    sighting: Option<Sighting>,
}

impl LogMessage {
    /// The text as the log shows it ("Location:" is [`place`]). The seen person's name of 0x481000 (run 50 d4,
    /// disassembly): `%s "%s" %s` for a person of gang `0xF`, else `"\n\x02%c%s \"%s\" %s\n\x02%c"` with the gang
    /// colour (table 0x7AF9FC [`GANG_INK`] at game `+0x214 + gang`) and code 1 after it (the text colour again;
    /// the log window's renderer skips the code pair). Both forms take the nickname (vt `+0x12C`) for every
    /// class; here a person without one keeps `first last` ([`quoted_name`]).
    pub fn text(&self, c: &Ctx) -> String {
        let place = place(c, self.pos.x, self.pos.y);
        // The plain messages come from `Data\ReportMessages.xtx` (the index is its read order, comments skipped):
        // the original's text is read from the player's install, not kept in this file.
        let m = |i: usize| c.w.tables.report_messages.lines.get(i).cloned().unwrap_or_default();
        let msg = match self.kind {
            KIND_UNDER_ATTACK => m(35),
            KIND_FIGHT => m(64),
            KIND_SEEN => format!("I've just seen {} moving round here!", self.seen.map_or(String::new(), |s| seen_name(c, s))),
            KIND_KIDNAPPED => m(55),
            KIND_POLICE_RAID => m(6),
            KIND_FBI_RAID => m(8),
            KIND_ARRESTED => m(10),
            KIND_DEAD => "DEAD!".to_string(),
            KIND_ORDER_FAILED => format!("{} order failed.", order_name(c, self.order)),
            KIND_WAITING => format!("I'm waiting to do the {} order.", order_name(c, self.order)),
            KIND_ORDER_START => format!("I'm about to start the {} order.", order_name(c, self.order)),
            KIND_ORDER_DONE => format!("I've completed the {} order.", order_name(c, self.order)),
            KIND_MERGER => format!("The bankrupt gang of {} has joined forces with mine!", self.seen.map_or(String::new(), |s| quoted_name(c, s))),
            _ => String::new(),
        };
        let nl = if self.kind == KIND_SEEN { "\n" } else { "" };
        format!("From: {}\nLocation: {place}\nMessage: {msg}{nl}", quoted_name(c, self.who))
    }
}

/// The gang colours, table 0x7AF9FC (palette indexes; byte per display slot game `+0x214 + gang`).
pub const GANG_INK: [u8; 4] = [0xBC, 0x08, 0xE3, 0xD1];

/// Fan "up to 8 gangs" (run 82 ac): the palette indices of colour slots 4..7 (purple, orange, cyan, white), the
/// entries of `game.pal` nearest to the remapped red ink (`game::gang_colour::ink_index`). The front end sets them
/// once when it loads the palette ([`set_fan_inks`]); without it (the sim alone) the slots read 0 as before.
static FAN_INKS: std::sync::OnceLock<[u8; 4]> = std::sync::OnceLock::new();

/// Sets the inks of colour slots 4..7 (the first call wins; every call passes the same palette's values).
pub fn set_fan_inks(inks: [u8; 4]) {
    let _ = FAN_INKS.set(inks);
}

/// The ink (palette index) of colour slot `c`, table 0x7AF9FC: [`GANG_INK`] for 0..3; in a game of more than four
/// gangs the Fan inks of slots 4..7 ([`set_fan_inks`]); 0 otherwise (the original's out-of-table read).
pub fn gang_ink(w: &World, c: usize) -> u8 {
    match c {
        0..=3 => GANG_INK[c],
        4..=7 if w.gang_bytes() > crate::gang_slots::ORIGINAL_GANGS => FAN_INKS.get().map_or(0, |t| t[c - 4]),
        _ => 0,
    }
}

/// The seen person's name in 0x481000's message (see [`LogMessage::text`]).
pub fn seen_name(c: &Ctx, id: ObjId) -> String {
    let name = quoted_name(c, id);
    let g = gang_number(c.w.obj(id).data.hood_base().map_or(0xF, |h| h.flags));
    if g == 0xF {
        return name;
    }
    // gangs 4..14 would index the table with game bytes `+0x218..` (no person has one)
    let ink = gang_ink(c.w, slot(c.w, g));
    format!("\n\u{2}{}{name}\n\u{2}\u{1}", char::from(ink))
}

/// The street part of 0x60C590: a copy of the location text 0x70A8A0 ([`news::location`]) without its park cases
/// 0x3E..=0x43 (only 0x20 / 0x21 are parks here), so those blocks take the ordinary-block texts ("the center of ...",
/// "On ... between ...", "On the corner of ..."). `None` = a NULL street name (0x60C590 then writes nothing).
/// **Verified**: `log_place_gold.txt` (run 50 d4, EmuCases on 0x60C590 over the 120 `tools/newscases.py` maps,
/// `tools/logplacecases.py`; 10 of the 89 on-map cases differ from 0x70A8A0, all in a 0x3E..0x43 block).
pub fn log_location(m: &LocInput, x: i32, y: i32) -> Option<String> {
    let kinds: Vec<u32> = m.block_kinds.iter().map(|&k| if (0x3E..=0x43).contains(&k) { 0 } else { k }).collect();
    let m = LocInput { blocks_w: m.blocks_w, blocks_h: m.blocks_h, block_kinds: &kinds, horizontal: m.horizontal, vertical: m.vertical, tram_rows: m.tram_rows };
    news::location(&m, x, y)
}

/// `0x60C590` (this = the position): the "Location:" text of the log makers (run 50 d4, decompile). `Map_tile_at`
/// NULL (off the map): nothing is written, so the makers' uninitialised 0x100-byte stack buffer (`local_21c` of
/// 0x480360 etc., formatted into the text at once) keeps whatever an earlier call left there. Decided run 51 d: not
/// modelled (stack garbage of the moment), empty here; the log is display only (not saved, no rule reads it).
/// Street tiles (kind 0, vt `+0x20`): [`log_location`]. Building tiles: the
/// building's name (vt `+0xF8`, [`news::tile_name`]) for kinds 1, 2, 3, 6..10, except "Unknown" for a kind-2
/// tile and a kind-1 tile whose own position bytes `+4 / +5` are a block centre (x % 5 = y % 5 = 2) when the
/// local player's gang does not know it (vt `+0x90`(game `+0x505`): tile `+0x28` bit `gang`); "Alley" for kind
/// 0xC; "Unknown" for every other kind.
pub fn place(c: &Ctx, x: i16, y: i16) -> String {
    let w = c.w;
    let Some((bi, k)) = crate::building_window::tile_index(w, x, y) else { return String::new() };
    let t = &w.game.city.blocks[bi].tiles[k];
    let known = || {
        let b28 = crate::buildings::building_of(&t.body).map_or(0, |b| b.bits_28);
        crate::gang_bits::knows(w, bi, k, b28, c.player as usize)
    };
    let centre = t.base.b_4 % 5 == 2 && t.base.b_5 % 5 == 2;
    match t.kind {
        0 => log_location(&LocInput::of(w, &c.block_kinds), i32::from(x), i32::from(y)).unwrap_or_default(),
        1 if centre && !known() => "Unknown".into(),
        2 if !known() => "Unknown".into(),
        1 | 2 | 3 | 6..=10 => news::tile_name(w, i32::from(x), i32::from(y)),
        0xC => "Alley".into(),
        _ => "Unknown".into(),
    }
}

/// `Order_name` 0x561450: the crime string (`+0x14`) of the order type's `crime.txt` record.
pub fn order_name(c: &Ctx, order: u8) -> String {
    c.w.tables.crimes.get(usize::from(order)).map_or(String::new(), |t| t.name.clone())
}

/// `first "nick" last` for the hood types 0x1A..=0x1F (0x712D30), `first last` for the others.
pub fn quoted_name(c: &Ctx, id: ObjId) -> String {
    let n = c.person_name(id);
    let hood = c.w.obj(id).class.type_id().is_some_and(|t| (0x1A..0x20).contains(&t));
    if !hood {
        return n.replace('`', "").replace('\'', "");
    }
    // News names print `nick'; the log prints "nick".
    match (n.find('`'), n.rfind('\'')) {
        (Some(a), Some(b)) if b > a => format!("{}\"{}\"{}", &n[..a], &n[a + 1..b], &n[b + 1..]),
        _ => n,
    }
}

/// One gang's log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Log {
    /// The four lists, oldest first (at most 10 entries each).
    pub lists: [Vec<LogMessage>; 4],
    /// `+0x88 + list`: a new message is waiting in this list (cleared when the list is opened / by the week clear).
    pub alert: [bool; 4],
    /// `+0x90`: muted (set at each week end for all but the local player's log).
    pub muted: bool,
    /// Messages added per list (front-end aid: 0x481C20 sets the button's blink deadline `+0xAC + 4·list` =
    /// GetTickCount() + 5000 for each message added to the local log; the front end keeps the time).
    pub added: [u32; 4],
}

/// The four logs plus the message counter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageLogs {
    /// One per gang slot ([`crate::gang_slots::MAX_GANGS`] wide since run 82 y; not saved).
    pub logs: [Log; crate::gang_slots::MAX_GANGS],
    /// Global 0x79B64C (the next message number).
    pub next_id: u32,
    /// Pending local notification (0x6ABA50). The front end clears it after playback.
    pub beep: bool,
}

/// The local log's option flags as `MessageLog_save_flags` 0x482BC0 writes them into chunk 9 (`World::values
/// .option_flags`) and 0x482C50 reads them back: the dword `+0x8C` (the list filters `+0x8C + k`, bytes 0..3 of
/// the dword; byte 0 keeps only bit 0) with the gang filters `+0x92 + j` (Red, Green, Blue, Orange, Police, FBI) in
/// bits 1..6. Only the local player's log (game `+0x24D0`, the loader's `this`) has them; every other log's bytes
/// stay 0 (nothing else writes them).
pub mod option_flags {
    /// List filter k (`+0x8C + k`: the list does not slow accelerated time).
    pub fn list_filter(flags: u32, k: usize) -> bool {
        match k {
            0 => flags & 1 != 0,
            1..=3 => (flags >> (8 * k)) & 0xFF != 0,
            _ => false,
        }
    }

    /// Gang filter j (`+0x92 + j`: the makers' gate, see [`super::MessageLogs`]).
    pub fn gang_filter(flags: u32, j: usize) -> bool {
        j < 6 && (flags >> (1 + j)) & 1 != 0
    }

    pub fn set_list_filter(flags: u32, k: usize, on: bool) -> u32 {
        let bit = match k {
            0 => 1,
            1..=3 => 1 << (8 * k),
            _ => return flags,
        };
        let mask = if k == 0 { 1 } else { 0xFF << (8 * k) };
        (flags & !mask) | if on { bit } else { 0 }
    }

    pub fn set_gang_filter(flags: u32, j: usize, on: bool) -> u32 {
        if j >= 6 {
            return flags;
        }
        let bit = 1 << (1 + j);
        if on {
            flags | bit
        } else {
            flags & !bit
        }
    }
}

/// The gang colour (game byte `+0x214 + g`) of gang g = 0..=3.
/// Fan, more than four gangs (run 82 aa): colour slots 4..7 have no filter byte of their own (the log's `+0x96` /
/// `+0x97` are the police / F.B.I. filters). Run 82 am: they answer the Fan gate slots [`FAN_FILTER_SLOT`] + 0..3
/// (filters kept in `World::fan_log_filters`, [`fan_filter`]); a slot past 7 answers `usize::MAX` (never gated).
fn colour(w: &World, g: u8) -> usize {
    let c = slot(w, g);
    if w.gang_bytes() > crate::gang_slots::ORIGINAL_GANGS && c >= 4 {
        if c < 8 {
            FAN_FILTER_SLOT + (c - 4)
        } else {
            usize::MAX
        }
    } else {
        c
    }
}

/// Fan "up to 8 gangs" (run 82 am): the gate slot of colour slot 4 (slots 0..3 are the colours 0..3, 4 / 5 the
/// police / F.B.I. filters of the original's `+0x92 + j`); colour slots 4..7 gate through slots 6..9.
pub const FAN_FILTER_SLOT: usize = 6;

/// Fan save record of the message log filters of colour slots 4..7 (one byte: bit c − 4 = `World::fan_log_filters`).
/// Written only when a filter is on (so a game of up to four gangs, which has none, writes no record).
pub const TAG_LOG_FILTERS: u8 = 0x23;

/// Whether the local log filters colour slot `c` (4..7; false for any other slot).
pub fn fan_filter(w: &World, c: usize) -> bool {
    (4..8).contains(&c) && w.fan_log_filters >> (c - 4) & 1 != 0
}

/// Sets the local log's filter of colour slot `c` (4..7; other slots ignored).
pub fn set_fan_filter(w: &mut World, c: usize, on: bool) {
    if (4..8).contains(&c) {
        let bit = 1u8 << (c - 4);
        w.fan_log_filters = if on { w.fan_log_filters | bit } else { w.fan_log_filters & !bit };
    }
}

/// The Fan block record of [`TAG_LOG_FILTERS`] (None while no filter of colour slots 4..7 is on).
pub fn fan_records(w: &World) -> Option<Vec<u8>> {
    (w.fan_log_filters != 0).then(|| vec![TAG_LOG_FILTERS, 1, 0, 0, 0, w.fan_log_filters])
}

/// Reads [`fan_records`] from a save's Fan block (other records skipped).
pub fn load_fan_records(w: &mut World, b: &[u8]) {
    let mut p = 0usize;
    while p + 5 <= b.len() {
        let tag = b[p];
        let n = u32::from_le_bytes(b[p + 1..p + 5].try_into().unwrap()) as usize;
        let Some(d) = b.get(p + 5..p + 5 + n) else { return };
        p += 5 + n;
        if tag == TAG_LOG_FILTERS {
            if let Some(&v) = d.first() {
                w.fan_log_filters = v & 0xF;
            }
        }
    }
}

/// The colour slot byte (game `+0x214 + g`) of gang g (its ink: [`gang_ink`]).
fn slot(w: &World, g: u8) -> usize {
    usize::from(w.values.g_214[w.gang_slot_index(usize::from(g))])
}

impl MessageLogs {
    /// The gate of the makers: the log's byte `+0x92 + slot` set drops the message (Fan, colour slots 4..7: the
    /// Fan filters, slots 6..9, [`FAN_FILTER_SLOT`]). `slot` = the colour of the
    /// person's gang (`+0x214`; the person: the one who speaks, for 0x481000 the seen one; no gate for a person of
    /// gang > 3), 4 for the police raid maker 0x480A90 (`+0x96`), 5 for the F.B.I. one 0x480C60 (`+0x97`).
    fn wanted(&self, w: &World, log_gang: u8, slot: usize) -> bool {
        if log_gang != w.values.g_505 {
            return true;
        }
        if slot >= FAN_FILTER_SLOT {
            return !fan_filter(w, slot - FAN_FILTER_SLOT + 4);
        }
        !option_flags::gang_filter(w.values.option_flags.unwrap_or(0), slot)
    }

    /// `MessageLog_add` 0x481C20 + 0x481E20 on gang `gang`'s log. Returns whether the message was added.
    pub fn add(&mut self, w: &World, gang: u8, mut m: LogMessage) -> bool {
        let Some(cat) = category(m.kind) else { return false };
        // (the original's four logs: no log for the GX9 breakaway gang 4 in a game of up to four gangs)
        if usize::from(gang) >= w.gang_bytes() {
            return false;
        }
        let Some(log) = self.logs.get_mut(usize::from(gang)) else { return false };
        // 0x481E20: the same kind (kinds 0 and 7 also compare text) within
        // 1000 sub-units drops the new message; farther away it replaces the old one (taking its number).
        let list = &mut log.lists[cat];
        let mut i = 0;
        while i < list.len() {
            let o = &list[i];
            let same = o.kind == m.kind
                && match m.kind {
                    KIND_SEEN => o.sighting == m.sighting,
                    KIND_UNDER_ATTACK => o.who == m.who && same_place(w, o.pos, m.pos),
                    _ => true,
                };
            // 0x481E20's second switch has cases 0, 2 and 7 only (kind 1 "DEAD!" is never filtered)
            if matches!(m.kind, KIND_UNDER_ATTACK | KIND_FIGHT | KIND_SEEN) {
                if same {
                    if distance(o.pos, m.pos) < 1000 {
                        return false;
                    }
                    m.id = o.id;
                    list.remove(i);
                    continue;
                }
            }
            i += 1;
        }
        if list.len() > 9 {
            list.remove(0);
        }
        list.push(m);
        let local = usize::from(w.values.g_505) == usize::from(gang);
        // 0x481C20 checks the list filter at +0x8C, not the unread bit at +0x88.
        if local && !log.muted && !option_flags::list_filter(w.values.option_flags.unwrap_or(0), cat) {
            self.beep = true;
        }
        log.alert[cat] = true;
        log.added[cat] = log.added[cat].wrapping_add(1);
        true
    }

    fn new_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// 0x480360: the under-attack line from `who` (gang `gang`), at his own position.
    pub fn under_attack(&mut self, w: &World, gang: u8, who: ObjId, pos: Pos) -> bool {
        if usize::from(gang) >= w.gang_bytes() || !self.wanted(w, gang, colour(w, gang)) {
            return false;
        }
        let id = self.new_id();
        self.add(w, gang, LogMessage { sighting: None, id, kind: KIND_UNDER_ATTACK, who, seen: None, pos, order: 0 })
    }

    /// Fan edition (`gang_merger`): "The bankrupt gang of <seen> has joined forces with mine!" from `who` (the gang
    /// that took it over), at `pos` (no gate: every gang hears of it).
    pub fn merger(&mut self, w: &World, gang: u8, who: ObjId, seen: ObjId, pos: Pos) -> bool {
        let id = self.new_id();
        self.add(w, gang, LogMessage { sighting: None, id, kind: KIND_MERGER, who, seen: Some(seen), pos, order: 0 })
    }

    /// 0x480700: the fight-on line told by `who`, at the other's position `pos`.
    pub fn fight(&mut self, w: &World, gang: u8, who: ObjId, pos: Pos) -> bool {
        if usize::from(gang) >= w.gang_bytes() || !self.wanted(w, gang, colour(w, gang)) {
            return false;
        }
        let id = self.new_id();
        self.add(w, gang, LogMessage { sighting: None, id, kind: KIND_FIGHT, who, seen: None, pos, order: 0 })
    }

    /// 0x481000: "I've just seen <seen> moving round here!" told by `who`, at the seen person's position.
    pub fn seen(&mut self, w: &World, gang: u8, who: ObjId, seen: ObjId, pos: Pos) -> bool {
        // the gate tests the seen person's gang (0x481000's third argument)
        let sg = gang_number(w.obj(seen).data.hood_base().map_or(0xF, |h| h.flags));
        if usize::from(gang) >= w.gang_bytes() || (usize::from(sg) < w.gang_bytes() && !self.wanted(w, gang, colour(w, sg))) {
            return false;
        }
        let id = self.new_id();
        self.add(w, gang, LogMessage { sighting: sighting(w, seen), id, kind: KIND_SEEN, who, seen: Some(seen), pos, order: 0 })
    }

    /// One of the makers 0x4808C0 / 0x480A90 / 0x480C60 / 0x480E30 (`kind` = its `KIND_*`): about `who`, at his
    /// position. The raid makers are skipped when the log's byte `+0x96` / `+0x97` (Police / FBI filter) is set,
    /// the other two by the `+0x92 + colour` gate.
    pub fn simple(&mut self, w: &World, gang: u8, kind: u8, who: ObjId, pos: Pos) -> bool {
        let slot = match kind {
            KIND_POLICE_RAID => 4,
            KIND_FBI_RAID => 5,
            _ => colour(w, gang),
        };
        if usize::from(gang) >= w.gang_bytes() || !self.wanted(w, gang, slot) {
            return false;
        }
        let id = self.new_id();
        self.add(w, gang, LogMessage { sighting: None, id, kind, who, seen: None, pos, order: 0 })
    }

    /// One of the order reports 0x481290 / 0x481670 / 0x481860 (`kind` = [`KIND_ORDER_FAILED`] /
    /// [`KIND_ORDER_START`] / [`KIND_ORDER_DONE`]) about `who`'s order of type `order`, at his position. Same gate
    /// as the other makers (emulator: the `+0x92 + colour` byte set drops the message; a gang above 3 skips the
    /// gate).
    pub fn order_report(&mut self, w: &World, gang: u8, kind: u8, who: ObjId, pos: Pos, order: u8) -> bool {
        if usize::from(gang) >= w.gang_bytes() || !self.wanted(w, gang, colour(w, gang)) {
            return false;
        }
        let id = self.new_id();
        self.add(w, gang, LogMessage { sighting: None, id, kind, who, seen: None, pos, order })
    }

    /// `MessageLog_week_clear` 0x482450 (×4, in the weekly turn): all four lists (`+8`, `+0x28`, `+0x48`, `+0x68`)
    /// are emptied and their alerts `+0x88..+0x8B` cleared, `muted` (`+0x90`) is set unless it is the local player's
    /// log (game `+0x24D0`). Run 50 d, full decompile of 0x482450 (an earlier reading stopped after list 1); it also
    /// zeroes the byte `+0xA4` and the dwords `+0xBC..+0xCC`, which the port does not keep (front-end state).
    pub fn week_clear(&mut self, local_gang: u8) {
        for (g, log) in self.logs.iter_mut().enumerate() {
            log.muted = g != usize::from(local_gang);
            log.alert = [false; 4];
            for l in log.lists.iter_mut() {
                l.clear();
            }
        }
    }
}

/// The place text of a position (same text ⇒ same place).
fn same_place(w: &World, a: Pos, b: Pos) -> bool {
    let kinds: Vec<u32> = w.game.city.blocks.iter().map(|b| b.v_64).collect();
    let l = LocInput::of(w, &kinds);
    news::location(&l, i32::from(a.x), i32::from(a.y)) == news::location(&l, i32::from(b.x), i32::from(b.y))
}

/// Convenience for the tick code: the person's gang number (`+0x84 & 0x1F`) and a log message call.
pub fn gang_number(flags_84: u32) -> u8 {
    (flags_84 & 0x1F) as u8
}

fn with_logs(w: &mut World, f: impl FnOnce(&mut MessageLogs, &World)) {
    let mut l = std::mem::take(&mut w.message_log);
    let pending = std::mem::take(&mut l.beep);
    f(&mut l, w);
    // 0x481DDA returns from 0x74E470 before the rest of this tick runs.
    // A notification awaiting playback must not reset speed a second time.
    if l.beep {
        w.game.city.g_16d8 = 1;
    }
    l.beep |= pending;
    w.message_log = l;
}

/// 0x480360 on the log of `who`'s gang (`flags_84` = his `+0x84`).
pub fn under_attack(w: &mut World, who: ObjId, flags_84: u32, pos: Pos) {
    with_logs(w, |l, w| {
        l.under_attack(w, gang_number(flags_84), who, pos);
    });
}

/// 0x480700 on the log of `who`'s gang, at `pos` (the other's position).
pub fn fight(w: &mut World, who: ObjId, flags_84: u32, pos: Pos) {
    with_logs(w, |l, w| {
        l.fight(w, gang_number(flags_84), who, pos);
    });
}

/// 0x481000 on the log of `who`'s gang: `seen` is moving round here (at his position).
pub fn seen(w: &mut World, who: ObjId, flags_84: u32, seen: ObjId) {
    let Some(pos) = pos_of(w, seen) else { return };
    with_logs(w, |l, w| {
        l.seen(w, gang_number(flags_84), who, seen, pos);
    });
}

/// 0x4808C0 / 0x480A90 / 0x480C60 / 0x480E30 (`kind`) on the log of `who`'s gang, at `pos` (his position).
pub fn simple(w: &mut World, kind: u8, who: ObjId, flags_84: u32, pos: Pos) {
    with_logs(w, |l, w| {
        l.simple(w, gang_number(flags_84), kind, who, pos);
    });
}

/// 0x480530 "DEAD!" on the log of `who`'s gang, at his position. Callers (`Hood_tick` 0x6F22D0 die goal,
/// `Civilian_behave` 0x5D2740 die goal) skip a person of no gang (0xF).
pub fn dead(w: &mut World, who: ObjId, flags_84: u32, pos: Pos) {
    if gang_number(flags_84) == 0xF {
        return;
    }
    simple(w, KIND_DEAD, who, flags_84, pos);
}

/// 0x481290 / 0x481670 / 0x481860 (`kind`) on the log of `who`'s gang about his order of type `order`, at `pos`.
/// The callers' gates (gang not 0xF, order flags) are the caller's business.
pub fn order_report(w: &mut World, kind: u8, who: ObjId, flags_84: u32, pos: Pos, order: u8) {
    with_logs(w, |l, w| {
        l.order_report(w, gang_number(flags_84), kind, who, pos, order);
    });
}

/// A map object's position as a [`Pos`].
pub fn pos_of(w: &World, id: ObjId) -> Option<Pos> {
    let e = w.obj(id).data.entity()?;
    Some(Pos { x: e.pos.x, y: e.pos.y, sx: e.pos.f_4 as i8, sy: e.pos.f_5 as i8 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs the installed scenario and tables"]
    fn sightings_compare_the_named_person_at_message_time() {
        let dir = formats::GameDir::locate(&[]).unwrap();
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let mut w = World::from_save(save, tables);
        w.values.g_505 = 0;
        w.values.option_flags = Some(0);
        let (who, a, b) = (w.gangs[0].boss, w.gangs[1].boss, w.gangs[2].boss);
        let pos = pos_of(&w, who).unwrap();
        let mut logs = MessageLogs::default();
        let name = |w: &mut World, i, initial| {
            let g = crate::week::gang_data_mut(w, i);
            g.base.flags = (g.base.flags & !0x1f) | 1;
            g.first_name = [0; 14];
            g.first_name[0] = initial;
            g.second_name = [0; 14];
            g.nick_name = [0; 14];
        };
        name(&mut w, 1, b'A');
        name(&mut w, 2, b'B');
        assert!(logs.seen(&w, 0, who, a, pos));
        assert!(logs.seen(&w, 0, who, b, pos));
        assert!(!logs.seen(&w, 0, who, a, pos));
        // Reusing an object must not rewrite the earlier message.
        name(&mut w, 1, b'C');
        assert!(logs.seen(&w, 0, who, a, pos));
        name(&mut w, 2, b'A');
        assert!(!logs.seen(&w, 0, who, b, pos));
        assert_eq!(logs.logs[0].lists[1].len(), 3);
    }

    #[test]
    #[ignore = "needs the installed scenario and tables"]
    fn local_messages_reset_speed_even_with_an_unread_alert() {
        let dir = formats::GameDir::locate(&[]).expect("game installation");
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let mut w = World::from_save(save, tables);
        w.values.g_505 = 0;
        let who = w.gangs[0].boss;
        let pos = pos_of(&w, who).unwrap();
        for (cat, kind) in [KIND_DEAD, KIND_KIDNAPPED, KIND_ORDER_FAILED, KIND_ORDER_START].into_iter().enumerate() {
            for mask in 0..16 {
                let (unread, muted, filtered) = (mask & 1 != 0, mask & 2 != 0, mask & 4 != 0);
                let gang = usize::from(mask & 8 != 0);
                let reset = gang == 0 && !muted && !filtered;
                w.message_log.beep = false;
                w.game.city.g_16d8 = 10;
                w.values.option_flags = Some(option_flags::set_list_filter(0, cat, filtered));
                let log = &mut w.message_log.logs[gang];
                let before = log.added[cat];
                log.muted = muted;
                log.alert[cat] = unread;
                with_logs(&mut w, |logs, world| {
                    assert!(logs.add(world, gang as u8, LogMessage { sighting: None, id: before, kind, who, seen: None, pos, order: 0 }));
                });
                assert!(w.message_log.logs[gang].alert[cat]);
                assert_eq!(w.message_log.logs[gang].added[cat], before + 1);
                assert_eq!(w.game.city.g_16d8, if reset { 1 } else { 10 }, "list {cat}, mask {mask}");
                assert_eq!(w.message_log.beep, reset);
            }
        }
        // The UI hasn't drained a previous sound. A muted message cannot
        // cancel it or slow the clock again after a manual speed change.
        w.message_log.beep = true;
        w.message_log.logs[0].muted = true;
        w.game.city.g_16d8 = 10;
        dead(&mut w, who, 0, pos);
        assert_eq!((w.message_log.beep, w.game.city.g_16d8), (true, 10));
    }

    /// The original 0x60C590 in the emulator on the `tools/newscases.py` maps (`tools/logplacecases.py`).
    #[test]
    fn log_location_golden() {
        if !formats::test_install_present() {
            eprintln!("skipped: no game install (the text and tables come from it)");
            return;
        }
        let text = include_str!(concat!(env!("OUT_DIR"), "/fixtures/src/log_place_gold.txt"));
        if text.trim().is_empty() {
            eprintln!("skipped: no log-location goldens here (tools/logplacecases.py)");
            return;
        }
        let mut n = 0;
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let (head, want) = line.rsplit_once('|').unwrap();
            let p: Vec<&str> = head.split_whitespace().collect();
            let (bw, bh): (i32, i32) = (p[2].parse().unwrap(), p[3].parse().unwrap());
            let kinds: Vec<u32> = p[4].split(',').map(|v| u32::from_str_radix(v, 16).unwrap()).collect();
            let trams: Vec<i32> = p[5].split(',').map(|v| v.parse().unwrap()).collect();
            let (x, y): (i32, i32) = (p[6].parse().unwrap(), p[7].parse().unwrap());
            if x < 0 || y < 0 || x >= bw * 5 || y >= bh * 5 {
                // Map_tile_at NULL: nothing written
                assert_eq!(want, "#", "{}", p[1]);
                continue;
            }
            let h: Vec<Vec<u8>> = (0..=bh).map(|i| format!("H{i} ST").into_bytes()).collect();
            let v: Vec<Vec<u8>> = (0..=bw).map(|i| format!("V{i} AVE").into_bytes()).collect();
            let m = LocInput { blocks_w: bw, blocks_h: bh, block_kinds: &kinds, horizontal: &h, vertical: &v, tram_rows: std::array::from_fn(|i| trams.get(i).copied().unwrap_or(crate::vehicle_route::NO_AVENUE)) };
            assert_eq!(log_location(&m, x, y).unwrap_or_else(|| "#".into()), want, "{}", p[1]);
            n += 1;
        }
        assert_eq!(n, 89);
    }
}
