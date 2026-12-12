// SPDX-License-Identifier: GPL-3.0-or-later
//! Ambient street sounds (docs/systems/audio.md §5): the moving-object part of the original's scan around the
//! camera (`Sound_scan_street` 0x6A5E40 → 0x6A83D0 / 0x6A89D0), run once per frame while the street view shows,
//! and the one-shot requests the simulation queues (`Sound_queue_at` 0x6AB6B0, list `g_sound +0x2784`).
//!
//! The scan keeps a list of **candidate records** ([`Rec`], 0x38 bytes in the original: priority `+8`, flags
//! `+0xA`, loudness `+0xC`, sample `+0x34`, pan offset `+0x36`), one per sound part of an object in the scan
//! window ([`Key::Part`]) and one per queued request ([`Key::Queued`]). Each frame (run 51 f, 0x6A5E40 /
//! 0x6A7F20 / 0x6A84B0 / 0x6A8580 / 0x6A86A0 code-read):
//! 1. a record whose voice has ended loses its voice flag (0x6A84B0 on the playing copies, copied back by 0x6A8580);
//! 2. every record is evaluated ([`object_sample`], `Sound_object_sample` 0x6A89D0; [`queue_sample`], its type 0x26
//!    case): `Sound_candidate_part` 0x6AB330 ([`Rec::candidate`]) writes the priority, loudness and pan of the
//!    sample at the source's current position and, on a record without a voice, asks for the sample to start; a
//!    record the code does not touch keeps the values it had (a fired car one-shot or a dying cry that still plays:
//!    its volume and pan stay those of the frame it started);
//! 3. the list is sorted by priority (lower first) then loudness (higher first) (0x6A78C0);
//! 4. `Sound_start_top` 0x6A86A0 walks it: up to `Sound.dat` header word 9 (= 5) records with a voice or a start
//!    keep / get a voice (0x6AABD0 applies the record's loudness and pan), records not heard and the rest lose theirs.
//!
//! The records are rebuilt only at the rescan cycle's merge, on a forced rescan and on a listener jump
//! ([`Scan`]): parts of objects that came into the window and queued requests join then; a record that held a voice
//! carries its state into the new one, the others start fresh (flags 0).
//!
//! People (types 0x10..0x22, one part each, 0x6A83D0): the cries of a dying person and the combat noises
//! ([`person_sample`], docs/systems/frontend7.md). The original has **no footsteps**: the samples 0x33..0x3A
//! that audio.md first called footsteps play for a person in life state 1 (dying).
//!
//! Map-object samples use `map_sample`. The modulated loops of the array
//! `g_sound +0x2780` still need separate verification.

use crate::audio::positional;
use crate::street::{map_units, StreetView};
use sim::rng::CrtRng;
use sim::world::{Class, ObjData, ObjId, World};
use std::collections::{HashMap, HashSet};

/// One sound the scan wants to hear: object, sound part, sample index, loudness (0..4999) and pan offset.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cand {
    pub obj: ObjId,
    pub part: u8,
    pub sample: usize,
    pub priority: u8,
    pub loudness: u16,
    pub pan_offset: i16,
}

/// Sample of a vehicle (0x6A89D0, part 0), `None` = silent.
#[cfg(test)]
pub fn vehicle_sample(d: &ObjData) -> Option<usize> {
    vehicle_part_sample(d, 0)
}

/// Number of sound parts of a vehicle (0x6A83D0: tram 2, train 2, truck 1, car 3; the scan keeps one candidate
/// per object part).
pub fn vehicle_parts(d: &ObjData) -> u8 {
    match d {
        ObjData::Truck(_) => 1,
        ObjData::Car(_) => 3,
        _ => match d.vehicle().map(|v| v.base.kind) {
            Some(0x08 | 0x09) => 2,
            _ => 0,
        },
    }
}

/// Sample of part `part` of a vehicle (0x6A89D0), `None` = silent:
/// - tram (0x08): part 0 moving (`+0x4F`) -> 0, part 1 -> 1 (always);
/// - train (0x09): part 0 by the state `+0x174`: 1 -> 0x11, 2 / 3 -> 6, 4 -> 0x12, else silent; part 1 -> 0x10;
/// - truck (0x0C): `+0x4F` = 1 -> 5, other non-zero -> 3;
/// - car (0x0D): part 0 moving -> 2; part 1 moving -> 4 unless it is a police car (`+0x164` = 2, silent here).
///   The loops only: the one-shots 0x0E / 0x15 and the police siren 0x45 need the world and the record,
///   [`object_sample`].
#[cfg(test)]
pub fn vehicle_part_sample(d: &ObjData, part: u8) -> Option<usize> {
    let v = d.vehicle()?;
    let moving = v.f_48[7]; // +0x4F
    match (d, part) {
        (ObjData::Truck(_), 0) => match moving {
            0 => None,
            1 => Some(5),
            _ => Some(3),
        },
        (ObjData::Car(_), 0) => (moving != 0).then_some(2),
        (ObjData::Car(c), 1) => (moving != 0 && c.kind != 2).then_some(4),
        (ObjData::Train(t), 0) => match t.f_174 {
            1 => Some(0x11),
            2 | 3 => Some(6),
            4 => Some(0x12),
            _ => None,
        },
        (ObjData::Train(_), 1) => Some(0x10),
        _ => match (v.base.kind, part) {
            (0x08, 0) => (moving != 0).then_some(0),
            (0x08, 1) => Some(1),
            _ => None,
        },
    }
}

/// Flag bits of a candidate record (`+0xA`).
pub mod flag {
    /// The record holds a voice (a DirectSound channel of its sample).
    pub const VOICE: u8 = 1;
    /// Start the sample `+0x34` (`Sound_candidate_part` 0x6AB330 on a heard record without a voice); cleared when
    /// `Sound_apply_voice` 0x6AABD0 gets a channel.
    pub const START: u8 = 4;
    /// The sample loops (Sound.dat byte 2).
    pub const LOOP: u8 = 8;
    /// A one-shot has fired (car 0x0E / 0x15, a dying cry).
    pub const FIRED: u8 = 0x10;
    /// A tommy-gun burst (looping 0x2A / 0x3C) is on; its end plays the tail.
    pub const BURST: u8 = 0x20;
}

/// Record priority `+8` of a record not heard (or silenced).
pub const UNHEARD: u8 = 0xFF;

/// A candidate record (the fields the port needs of the original's 0x38-byte record).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Rec {
    /// `+8`: the sample's priority when heard, [`UNHEARD`] else (a fresh record: 0).
    pub prio: u8,
    /// `+0xC`: loudness at the listener (0..4999).
    pub loudness: u16,
    /// `+0x36`: pan offset (screen half width − screen x).
    pub pan: i16,
    /// `+0xA`: [`flag`] bits.
    pub flags: u8,
    /// `+0x34`: the sample asked for last.
    pub sample: usize,
    /// Current and previous `Sound_position_volume` distance (`+0x20/+0x24`).
    pub distance: i32,
    pub previous_distance: i32,
    pub doppler_factor: u8,
}

/// A sample as heard from a source (`Sound_position_volume` 0x6AA240 with the sample's Sound.dat values).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hd {
    pub prio: u8,
    pub loudness: u16,
    pub pan: i16,
    pub looping: bool,
    pub distance: i32,
    pub doppler_factor: u8,
}

impl Rec {
    /// `Sound_candidate_part` 0x6AB330 (its `every_nth` check is in the scan's `hear`, [`scan`]): priority, loudness and pan of sample `s`
    /// (priority [`UNHEARD`] beyond its distance); a heard record without a voice asks for `s` (flags 4, 8 when it
    /// loops) and reports `true`. A record with a voice keeps playing its own sample, at the new values.
    pub fn candidate(&mut self, s: usize, hear: &dyn Fn(usize) -> Option<Hd>) -> bool {
        let Some(h) = hear(s) else {
            self.prio = UNHEARD;
            return false;
        };
        self.prio = h.prio;
        self.loudness = h.loudness;
        self.pan = h.pan;
        self.distance = h.distance;
        if self.flags & flag::VOICE != 0 {
            return false;
        }
        self.doppler_factor = h.doppler_factor;
        self.flags |= flag::START | if h.looping { flag::LOOP } else { 0 };
        self.sample = s;
        true
    }

    /// The silencing step of 0x6A89D0: priority [`UNHEARD`], the channel released (`Sound_release_channel`
    /// 0x6AAA50, voice flag off), the loop flag off.
    pub fn release(&mut self) {
        self.prio = UNHEARD;
        self.flags &= !(flag::VOICE | flag::LOOP);
    }
}

/// The record of a candidate: an object's sound part (`+0x28` the object, `+9` the part) or a queued request
/// (`+0x28` the queue entry).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Part(ObjId, u8),
    /// A map tile's own sound object (`Sound_object_count` 0x6A8070 > 0): the tile's column / row, at the tile
    /// centre `x·0x60 + 0x30`, `y·0x60 + 0x30` (0x6A7B50's `local_44` / `local_3c`).
    Map(i32, i32),
    Queued(u64),
}

/// A `Sound_queue_at` 0x6AB6B0 request (0x40 bytes, type byte 0x26): position, priority `+0x20`, sample `+0x22`,
/// end time `+0x24` (`GetTickCount` + the request's time, 0 = none), loudness `+0x28`, distances `+0x2C` / `+0x30`,
/// "has played" `+0x21`, "done" `+0x3C` (freed by `Sound_unqueue` 0x6AB930 at the next rebuild).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Queued {
    pub id: u64,
    pub x: i32,
    pub y: i32,
    pub prio: u8,
    pub sample: usize,
    pub end_ms: Option<u64>,
    pub loudness: u16,
    pub max: i32,
    pub full: i32,
    pub looping: bool,
    pub started: bool,
    pub done: bool,
}

/// A record that holds a voice after the frame's `Sound_start_top`: `start` = a new voice of `sample` (any voice
/// the key had before stops), else the voice goes on with the new loudness / pan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Voice {
    pub key: Key,
    pub sample: usize,
    pub prio: u8,
    pub loudness: u16,
    pub pan: i16,
    pub looping: bool,
    pub start: bool,
    pub frequency_hz: u32,
}

/// The scan's state kept between frames: the candidate records (list `g_sound +0x2C`, in its sorted order), the
/// queued requests (`+0x2784`), the rescan cycle and the listener cells. The cries' C-runtime `rand` is the main
/// thread's (`crate::crt::with_main`: the scan runs in the street view's update, 0x7093ED, run 50 f6).
#[derive(Debug, Default, Clone)]
pub struct Scan {
    /// Sound manager +0x2800. The constructor (0x6A5690) clears it and
    /// 0x6A57B0 leaves it off even after successful sound initialization.
    doppler_enabled: bool,
    recs: Vec<(Key, Rec)>,
    /// The keys copied to the playing list (`*g_sound`) by the last `Sound_start_top`: the records whose state a
    /// rebuild carries over (0x6A8580).
    held: HashSet<Key>,
    queue: Vec<Queued>,
    next_id: u64,
    /// `g_sound +0x2788`: set by `Sound_bomb` 0x6ABBE0, `Sound_fire` 0x6ABC40 and `Sound_marker` 0x6ABB70 (not by
    /// `Sound_play_kind`): the next frame rebuilds the records at once.
    forced: bool,
    /// The cycle counter `+0x4C` (rows collected so far: +3 a frame from 0, the merge once it reaches 20).
    frames: u32,
    /// Of each person's `World::shots`, the shots the scan has taken (started a sound for): the original decrements
    /// the person's counter, which the World keeps as the count of fire frames.
    taken: HashMap<ObjId, u8>,
    /// The listener's cell (`g_sound +0x44` / `+0x48`) and the cell of the last rebuild (`+0x54` / `+0x58`).
    cell: Option<(i32, i32)>,
    full: (i32, i32),
    /// `g_sound +0x27D8`: the main thread's CRT `rand`, drawn again when the frame's `GetTickCount` has passed
    /// `+0x27D4` (then set to now + 100 ms; 0x6A5E40). A sample with `every_nth` n != 0 (Sound.dat `+0x20`) is
    /// heard only while this value `% n == 0` (`Sound_candidate_part` 0x6AB330 / `Sound_candidate` 0x6AB3E0):
    /// the tram bell (1, n 120), the car horn (4, n 70), the train whistle (0x10, n 60) and the street loops
    /// sound now and then, not on every end of their voice (run 66 c, owner play-test 3 P2).
    nth_rand: u32,
    nth_next: Option<u64>,
    /// The records whose **non-looping** voice lost its record in the last `Sound_start_top` (not heard any more or
    /// beyond the count): 0x6A86A0 only frees the buffer copy's bit then, the sample plays to its end (looping
    /// voices are released, `Sound_release_channel` 0x6AAA50). The caller lets these voices play out.
    play_out: Vec<Key>,
}

/// Frames of one rescan cycle of `Sound_scan_street` 0x6A5E40 while the listener stays in its cell: the object
/// records of the scan window (`g_sound +0x28` = Sound.dat header word 1 = 20 rows, set by 0x6A5E10) are
/// collected again 4 rows a frame, 3 rows further each frame (7 frames, into the list `+0x34`), and on the 8th the
/// merge frees the old object / request records (`+0x28` != 0) and takes the fresh ones and the queue.
///
/// A listener move (0x6A5E40 code-read): to a cell within the window (20 columns `+0x24`, 20 rows `+0x28`) of the
/// last one and within [`SMALL_MOVE`] cells of the last rebuild's cell, the records are kept (only map-tile records of
/// the strips that leave are freed, 0x6A7DB0) and the objects of the strips that come in are added (0x6A7B50);
/// the cycle does not advance that frame. A farther move within the window (or a forced rescan) rebuilds the
/// records keeping the voices (0x6A8580); a move beyond the window releases every voice and rebuilds from fresh
/// records.
#[allow(dead_code)]
pub const RESCAN_FRAMES: u32 = 8;

/// `g_sound +0x279C` = Sound.dat header word 2 (2): the cells a listener may drift from the last rebuild before
/// the window is scanned afresh.
pub const SMALL_MOVE: i32 = 2;

/// The window of the scan in cells (`g_sound +0x24` / `+0x28`, header words 0 / 1 = 20 / 20, set by 0x6A5E10).
pub const SCAN_CELLS: i32 = 20;

/// The listener's cell of 0x6A5E40 (cells of 0x60 world units = map tiles): from the view's scroll position and
/// size and its orientation, as the original computes it from the camera it is given.
pub fn listener_cell(view: &StreetView) -> (i32, i32) {
    let (x, y, w, h) = (view.sx, view.sy, view.w, view.h);
    let (a, b) = if !view.flip {
        let d = (h >> 1) + 0x30 + y;
        let c = (x + (w >> 1)) / 2;
        (c - d, c + d)
    } else {
        let c = (x - (w >> 1)) / 2;
        let d = (y - (h >> 1)) - 0x90;
        (c - d, d + c)
    };
    (a / 0x60, b / 0x60)
}

/// What 0x6A89D0 reads of a person (types 0x10..0x22).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PersonLook {
    /// `+0x0A` type.
    pub class: u8,
    /// `+0x24` bits 27-29: life state (1 = dying).
    pub life: u8,
    /// `+0x0F` animation frame.
    pub frame: u8,
    /// `+0x11` action (7 = firing; hoods also 8, 9 and the close-combat actions 0xB, 0xC, 0xE, 0xF, 0x10).
    pub action: u8,
    /// `+0x58` body set (= weapon: 1 rifle, 2 shotgun, 3 tommy gun, 4 / 5 bat / club, 6 camera, 9 pistol,
    /// 10 two pistols, 0 / 11 hands).
    pub body: u8,
    /// `+0x28` bit 0: a woman.
    pub female: bool,
}

/// `Sound_object_sample` 0x6A89D0 for people, on the person's record. `shots` is the person's shot counter
/// (`+0x74` for 0x11 / 0x13, `+0x7B` for 0x19, `+0xC5` for 0x1C..0x1F): the engine adds 1 on each fire frame, a
/// started shot sound takes 1.
///
/// - Dying cry, every type: life state 1, frame < 5, record without voice and not fired: men `0x33 + rand % 5`,
///   women `0x39 + (rand & 1)` (C-runtime `rand`); flag 0x10 (heard or not).
/// - 0x11 / 0x13 action 7 with shots: body 1 -> 0x3E, 2 -> 0x2C, 9 -> 0x2D, 10 -> 0x29.
/// - 0x19 action 7, body 6 (camera) with shots: 0x3E.
/// - 0x1C..0x1F with shots: actions 7 / 8 / 9 by body: 1 -> 0x3E, 2 -> 0x2C, 3 -> burst 0x3C (even `rand`) /
///   0x2A (both looping; flag 0x20), 4 / 5 (no voice) -> 0x32 (even) / 0x31, 9 -> 0x2D, 10 -> 0x29; action
///   0xB -> 0x30; 0xC -> 0x44 (even) / 0x43; 0xE -> 0x2D; 0xF / 0x10: body 0 -> 0x40 (even) / 0x30, body 11 ->
///   0x42 (even) / 0x41. Any other action with flag 0x20: the burst stops (channel released) and its tail
///   is asked for, 0x2B after 0x2A, else 0x3D; flag 0x20 clears.
///
/// Each ask goes through [`Rec::candidate`], so a record that plays has its loudness / pan moved only by an ask (a
/// shot while a shot plays); a playing cry is not asked again and keeps its values.
pub fn person_sample(look: &PersonLook, rec: &mut Rec, shots: &mut u8, rng: &mut sim::rng::CrtRng, hear: &dyn Fn(usize) -> Option<Hd>) {
    if look.life == 1 && rec.flags & (flag::VOICE | flag::FIRED) == 0 && look.frame < 5 {
        let s = if look.female { 0x39 + (rng.next() & 1) as usize } else { 0x33 + (rng.next() % 5) as usize };
        rec.candidate(s, hear);
        rec.flags |= flag::FIRED;
    }
    fn shot(rec: &mut Rec, shots: &mut u8, s: usize, hear: &dyn Fn(usize) -> Option<Hd>) {
        if *shots != 0 && rec.candidate(s, hear) {
            *shots -= 1;
        }
    }
    match look.class {
        0x19 if look.action == 7 && look.body == 6 => shot(rec, shots, 0x3E, hear),
        0x1C..=0x1F => match look.action {
            7..=9 => match look.body {
                1 => shot(rec, shots, 0x3E, hear),
                2 => shot(rec, shots, 0x2C, hear),
                3 if *shots != 0 => {
                    let s = if rng.next() & 1 == 0 { 0x3C } else { 0x2A };
                    shot(rec, shots, s, hear);
                    rec.flags |= flag::BURST;
                }
                4 | 5 if *shots != 0 && rec.flags & flag::VOICE == 0 => {
                    let s = if rng.next() & 1 == 0 { 0x32 } else { 0x31 };
                    shot(rec, shots, s, hear);
                }
                9 => shot(rec, shots, 0x2D, hear),
                10 => shot(rec, shots, 0x29, hear),
                _ => {}
            },
            0xB => shot(rec, shots, 0x30, hear),
            0xC if *shots != 0 => {
                let s = if rng.next() & 1 == 0 { 0x44 } else { 0x43 };
                shot(rec, shots, s, hear);
            }
            0xE => shot(rec, shots, 0x2D, hear),
            0xF | 0x10 if *shots != 0 && (look.body == 0 || look.body == 0xB) => {
                let even = rng.next() & 1 == 0;
                let s = match (look.body, even) {
                    (0, true) => 0x40,
                    (0, false) => 0x30,
                    (_, true) => 0x42,
                    _ => 0x41,
                };
                shot(rec, shots, s, hear);
            }
            0xC | 0xF | 0x10 => {}
            _ if rec.flags & flag::BURST != 0 => {
                rec.release();
                let s = if rec.sample == 0x2A { 0x2B } else { 0x3D };
                rec.candidate(s, hear);
                rec.flags &= !flag::BURST;
            }
            _ => {}
        },
        _ => {}
    }
}

/// The [`PersonLook`] of object `id`, `None` for objects that are not people 0x10..0x22. The department objects
/// 0x20..0x22 (`Garage` part at `+0`, civilian part at `+0x48`) are on the tile lists by their civilian part (the
/// scan's switch on `+0xA` and `Sound_object_count` 0x6A83D0 see type 0x20..0x22 there, which the `Garage` part's
/// car list at `+8` cannot hold), so 0x6A89D0 reads `+0x24` / `+0x28` / `+0x0F` of that part, as for people
/// (run 51 f): only the dying cry applies to them.
pub fn person_look(w: &World, id: ObjId) -> Option<PersonLook> {
    let d = &w.obj(id).data;
    let e = d.entity()?;
    if !(0x10..=0x22).contains(&e.kind) {
        return None;
    }
    let a = d.actor()?;
    let c = d.civilian()?;
    let female = sim::new_game::sex_and_group(w.layout, a).is_some_and(|(s, _)| s & 1 != 0);
    Some(PersonLook { class: e.kind, life: a.bits_24b & 7, frame: e.f_0f, action: e.f_11, body: c.base.f_58, female })
}

/// The raw saved tile at (x, y) (`Sound_map_object_count` reads the tile's own body; `sim::map::Tile` keeps only
/// the fields the simulation needs, `+0x54` of a kind-2 centre is not among them).
fn raw_tile(w: &World, x: i32, y: i32) -> Option<&formats::save::city::Tile> {
    let (bw, bh) = (w.game.city.blocks_w as i32, w.game.city.blocks_h as i32);
    if x < 0 || y < 0 || x >= bw * 5 || y >= bh * 5 {
        return None;
    }
    let b = &w.game.city.blocks[((y / 5) * bw + x / 5) as usize];
    b.tiles.get(((y % 5) * 5 + x % 5) as usize)
}

/// The street kind `+0x29` of a kind-0 tile (`TileBody::Kind0` / `Kind0B`), `None` for other kinds.
fn street_kind(t: &formats::save::city::Tile) -> Option<u8> {
    use formats::save::city::TileBody;
    match &t.body {
        TileBody::Kind0 { b_29, .. } | TileBody::Kind0B { b_29, .. } => Some(*b_29),
        _ => None,
    }
}

/// `Sound_object_count` 0x6A8070: whether the tile at (x, y) is a map object the scan keeps a record for (the
/// sample itself is [`map_sample`]; the record is silent when that finds none, like the original's, which asks for
/// nothing).
pub fn map_object_count(w: &World, x: i32, y: i32) -> bool {
    use formats::save::city::TileBody;
    let Some(t) = raw_tile(w, x, y) else { return false };
    match t.kind {
        // street kind 0x29 (plazas, avenue sides) on cells that are multiples of 4 both ways
        0 => street_kind(t) == Some(0x29) && (x & 3) == 0 && (y & 3) == 0,
        // illegal business / big-building centre: the `+0x54` values with a sample
        2 => matches!(t.body, TileBody::Kind2 { k2, .. } if matches!(k2.b_54, 1 | 2 | 4 | 6 | 7 | 8 | 9 | 11 | 12 | 14)),
        // legal business: only the anchor (`Tile_anchor` 0x5C4610 = 0) of a type the sample table knows
        3 => t.a == -1 && matches!(t.base.path_c, 0 | 7 | 0x11 | 0x8B | 0x8E),
        // kind 7 (charity): type 1 (0x55EBD0) on cells % 5 = (2, 2)
        7 => matches!(&t.body, TileBody::Kind7 { v_44, .. } if v_44[0] == 1) && x % 5 == 2 && y % 5 == 2,
        // kind 8 (municipal): subtype 1 / 5 / 11 (0x6FD860) on cells % 5 = (2, 3)
        8 => matches!(&t.body, TileBody::Kind8 { b_44, .. } if matches!(b_44, 1 | 5 | 11)) && x % 5 == 2 && y % 5 == 3,
        _ => false,
    }
}

/// `Sound_map_object_sample` 0x6A9BD0 (code-read): the sample of the map object at (x, y), `None` = this tile is
/// silent this frame. `nth` is `g_sound +0x27D8` (the 100 ms CRT draw, [`Scan::nth_rand`]) for the pairs the
/// original picks with `nth & 1`; the street loop rolls its own CRT `rand` and only while the record has no voice
/// (`flags`). Decoded from the function: the tables in docs/systems/audio.md §5, checked against the decompile
/// (0x6A9BD0 cases 0 / 2 / 3 / 7 / 8; 0x6A8070's conditions).
pub fn map_sample(w: &World, x: i32, y: i32, flags: u8, nth: u32, rng: &mut CrtRng) -> Option<usize> {
    use formats::save::city::TileBody;
    let t = raw_tile(w, x, y)?;
    match t.kind {
        0 => {
            if street_kind(t) != Some(0x29) || (x & 3) != 0 || (y & 3) != 0 || flags & flag::VOICE != 0 {
                return None;
            }
            Some(match rng.next() & 7 {
                0..=2 => 7,
                3 => 8,
                4 => 9,
                5 => 10,
                _ => 0x0B,
            })
        }
        2 => {
            let TileBody::Kind2 { k2, .. } = &t.body else { return None };
            Some(match k2.b_54 {
                1 => 0x16,
                2 => 0x19,
                4 | 9 => 0x48,
                6 => 0x1D,
                7 => 0x47,
                8 => if nth & 1 == 0 { 0x1E } else { 0x1F },
                11 => 0x21,
                12 => 0x25,
                14 => 0x46,
                _ => return None,
            })
        }
        3 => {
            // the anchor answers +0x11C = 0; a linked part forwards it to its anchor, so only the anchor is asked
            if t.a != -1 {
                return None;
            }
            Some(match t.base.path_c {
                0 | 0x11 => 0x0C,
                7 => 0x0D,
                0x8B => 0x20,
                0x8E => 0x22,
                _ => return None,
            })
        }
        7 => {
            let TileBody::Kind7 { v_44, .. } = &t.body else { return None };
            (v_44[0] == 1 && x % 5 == 2 && y % 5 == 2).then(|| if nth & 1 == 0 { 0x17 } else { 0x18 })
        }
        8 => {
            let TileBody::Kind8 { b_44, .. } = &t.body else { return None };
            if x % 5 != 2 || y % 5 != 3 {
                return None;
            }
            Some(match b_44 {
                1 => 0x1A,
                5 => 0x1C,
                11 => if nth & 1 == 0 { 0x23 } else { 0x24 },
                _ => return None,
            })
        }
        _ => None,
    }
}

/// A police car's siren (0x6A89D0, car part 1, police kind 2): a passenger (list `+0x28`) of type 0x12 (detective)
/// whose current order `+0x54` has the type `+0x10` = 3.
pub fn siren(w: &World, car: ObjId) -> bool {
    sim::car_riders::passengers(w, car).into_iter().any(|p| {
        let o = w.obj(p);
        o.class == Class::T12 && o.data.civilian().and_then(|c| c.base.route.as_ref()).is_some_and(|r| r.head.f_10 == 3)
    })
}

/// `Sound_object_sample` 0x6A89D0 for vehicles, on the record of part `part` of object `id`:
/// - tram: part 0 moving -> 0, standing: silenced; part 1 -> 1;
/// - train: part 0 by `+0x174`: 0 silenced, 1 -> 0x11, 2 / 3 -> 6, 4 -> 0x12, other: untouched; part 1 -> 0x10;
/// - truck: standing silenced, `+0x4F` = 1 -> 5, else 3;
/// - car part 0: standing silenced; moving with `+0x58` in {3, 9}, `+0x54` bit 1, `+0x5A` < 4 and not fired:
///   silenced, then the one-shot 0x0E, fired; else not fired -> engine 2; fired without a voice -> fired off,
///   engine 2; fired with a voice (the one-shot plays): **untouched** (its volume / pan stay those of its start);
/// - car part 1: moving: 4, a police car (`+0x164` = 2) instead 0x45 while [`siren`]; a police car without it and
///   a standing car: **untouched** (a voice it held plays on at the values of its last ask until the record is
///   rebuilt without it or it drops out of the top voices; the original's own behaviour, kept);
/// - car part 2 (doors): `+0x54` bit 1 with (`+0x58` 6, `+0x5A` 3) or (7, 5), not fired: silenced, then 0x15,
///   fired; else without a voice: fired off (untouched otherwise).
pub fn vehicle_rec(w: &World, id: ObjId, part: u8, rec: &mut Rec, hear: &dyn Fn(usize) -> Option<Hd>) {
    let d = &w.obj(id).data;
    let Some(v) = d.vehicle() else { return };
    let moving = v.f_48[7];
    match d {
        ObjData::Truck(_) => match moving {
            0 => rec.release(),
            1 => _ = rec.candidate(5, hear),
            _ => _ = rec.candidate(3, hear),
        },
        ObjData::Train(t) => match (part, t.f_174) {
            (0, 0) => rec.release(),
            (0, 1) => _ = rec.candidate(0x11, hear),
            (0, 2 | 3) => _ = rec.candidate(6, hear),
            (0, 4) => _ = rec.candidate(0x12, hear),
            (1, _) => _ = rec.candidate(0x10, hear),
            _ => {}
        },
        ObjData::Car(c) => {
            let v = &c.base;
            let b1 = sim::tick::vehicle_run::unpack_54(v.b_0) & 2 != 0;
            let (s58, s5a) = (v.f_58 as u16, v.f_5a as u16);
            let fired = rec.flags & flag::FIRED != 0;
            match part {
                0 if moving == 0 => rec.release(),
                0 if (s58 == 3 || s58 == 9) && b1 && s5a < 4 && !fired => {
                    rec.release();
                    rec.candidate(0x0E, hear);
                    rec.flags |= flag::FIRED;
                }
                0 if !fired => _ = rec.candidate(2, hear),
                0 if rec.flags & flag::VOICE == 0 => {
                    rec.flags &= !flag::FIRED;
                    rec.candidate(2, hear);
                }
                1 if moving != 0 => match c.kind {
                    2 => {
                        if siren(w, id) {
                            rec.candidate(0x45, hear);
                        }
                    }
                    _ => _ = rec.candidate(4, hear),
                },
                2 if b1 && ((s58 == 6 && s5a == 3) || (s58 == 7 && s5a == 5)) && !fired => {
                    rec.release();
                    rec.candidate(0x15, hear);
                    rec.flags |= flag::FIRED;
                }
                2 if rec.flags & flag::VOICE == 0 => rec.flags &= !flag::FIRED,
                _ => {}
            }
        }
        _ if v.base.kind == 0x08 => match part {
            0 if moving != 0 => _ = rec.candidate(0, hear),
            0 => rec.release(),
            _ => _ = rec.candidate(1, hear),
        },
        _ => {}
    }
}

/// The type 0x26 case of 0x6A89D0 (a queued request's record): priority / loudness / pan at the request's position
/// (0x6A9AD0, with the request's own priority, loudness and distances). Without a voice: a request that has played
/// or is not heard is done (dropped at the next rebuild, never retried), else it asks for its sample. With a voice:
/// it has played; once the end time (`+0x24`, `GetTickCount` at the request + its time; `Sound_fire`: 10 s) has
/// passed, the voice is released. So the time is the longest a (looping) request plays.
pub fn queue_sample(q: &mut Queued, rec: &mut Rec, now_ms: u64, heard: Option<(u16, i16, i32, u8)>) {
    match heard {
        Some((loud, pan, distance, doppler_factor)) => {
            rec.prio = q.prio;
            rec.loudness = loud;
            rec.pan = pan;
            rec.distance = distance;
            rec.doppler_factor = doppler_factor;
        }
        None => rec.prio = UNHEARD,
    }
    if rec.flags & flag::VOICE == 0 {
        if q.started || rec.prio == UNHEARD {
            q.done = true;
            rec.prio = UNHEARD;
            return;
        }
        rec.sample = q.sample;
        rec.flags |= flag::START | if q.looping { flag::LOOP } else { 0 };
    } else {
        q.started = true;
        if q.end_ms.is_some_and(|e| e <= now_ms) {
            rec.release();
        }
    }
}

impl Scan {
    /// A `Sound_queue_at` 0x6AB6B0 request from the simulation (`Sound_play_kind` 0x6ABCA0: priority 7, loudness =
    /// the sample's − 1000; kind 0, `Sound_bomb` / `Sound_fire` / `Sound_marker`: the sample's own priority and
    /// loudness, and they set the forced-rescan flag `+0x2788`; `Sound_marker` passes sample 0x27's values for both
    /// its samples 0x27 / 0x28). Its end time is `now_ms` + the request's time.
    pub fn queue(&mut self, e: &sim::tick::sounds::SoundEvent, bank: &formats::sound::SoundBank, now_ms: u64) {
        let i = usize::from(e.sample);
        let vals = if e.kind == 0 && i == 0x28 { 0x27 } else { i };
        let (Some(s), Some(own)) = (bank.samples.get(vals), bank.samples.get(i)) else { return };
        let (prio, less) = if e.kind != 0 { (7, 1000) } else { (s.priority(), 0) };
        self.next_id += 1;
        self.queue.push(Queued {
            id: self.next_id,
            x: e.x,
            y: e.y,
            prio,
            sample: i,
            end_ms: (e.delay_ms != 0).then(|| now_ms + u64::from(e.delay_ms)),
            loudness: (s.loudness() as i32 - less).max(0) as u16,
            max: s.max_distance() as i32,
            full: s.full_distance() as i32,
            looping: own.looping(),
            started: false,
            done: false,
        });
        if e.kind == 0 {
            self.forced = true;
        }
    }

    /// `Sound_stop_all` 0x6ABA70: every record and request freed (the voices are the caller's).
    pub fn clear(&mut self) {
        *self = Scan { next_id: self.next_id, taken: std::mem::take(&mut self.taken), nth_rand: self.nth_rand, nth_next: self.nth_next, ..Scan::default() };
    }

    /// The records whose non-looping voice plays out (see the field): the last frame's.
    pub fn play_out(&self) -> &[Key] {
        &self.play_out
    }

    /// The records (sorted order of the last frame).
    #[cfg(test)]
    pub fn records(&self) -> &[(Key, Rec)] {
        &self.recs
    }

    /// The requests still queued (0x6AB930 frees only those `done`).
    #[cfg(test)]
    pub fn queued(&self) -> &[Queued] {
        &self.queue
    }
}

/// One frame of the City Plan's / Rooftop view's `Sound_scan_map` 0x6A6D60 (called by `CityPlanView_update`
/// 0x4EC770's tail, ~0x4EC80E, and the Rooftop view): the listener is the plan's centre turned into a street-view
/// scroll (the caller's `0x737F20`), the window is the same 20 x 20 cells, only **map objects** are scanned (0x6A7B50
/// called with flag 1: no people / vehicles) and the queued one-shots join as in the street view. The records are
/// rebuilt every frame from the current window (the original does the same when the listener moved, and the plan's
/// centre does not drift by itself), carrying the voices of records that stay.
pub fn plan_scan(w: &World, view: &StreetView, bank: &formats::sound::SoundBank, max: usize, st: &mut Scan, now_ms: u64, playing: impl Fn(Key) -> bool) -> Vec<Voice> {
    if st.nth_next.is_none_or(|t| t < now_ms) {
        st.nth_next = Some(now_ms + 100);
        st.nth_rand = crate::crt::with_main(|rng| rng.next()) as u32;
    }
    let nth_rand = st.nth_rand;
    let cell = listener_cell(view);
    st.cell = Some(cell);
    st.queue.retain(|q| !q.done);
    let keys: Vec<Key> = map_on(w, |x, y| in_window(cell, x, y)).into_iter().chain(st.queue.iter().map(|q| Key::Queued(q.id))).collect();
    let want: HashSet<Key> = keys.iter().copied().collect();
    let old: HashMap<Key, Rec> = std::mem::take(&mut st.recs).into_iter().filter(|(k, _)| want.contains(k)).collect();
    st.recs = keys.into_iter().map(|k| (k, old.get(&k).copied().unwrap_or_default())).collect();
    // a voice that ended frees its record's flag (0x6A84B0 / 0x6A8580)
    for (k, r) in &mut st.recs {
        if r.flags & flag::VOICE != 0 && !playing(*k) {
            r.flags &= !flag::VOICE;
        }
    }
    let queue: HashMap<u64, usize> = st.queue.iter().enumerate().map(|(i, q)| (q.id, i)).collect();
    for (k, r) in &mut st.recs {
        match *k {
            Key::Map(x, y) => {
                let flags = r.flags;
                let sample = crate::crt::with_main(|rng| map_sample(w, x, y, flags, nth_rand, rng));
                let Some(sample) = sample else { continue };
                let (wx, wy) = (x * 0x60 + 0x30, y * 0x60 + 0x30);
                let hear = |sample: usize| -> Option<Hd> {
                    let s = bank.samples.get(sample)?;
                    if s.every_nth() != 0 && nth_rand % s.every_nth() != 0 {
                        return None;
                    }
                    positional(wx, wy, view.sx, view.sy, view.flip as u8, view.w, view.h, s.loudness() as u16, s.max_distance() as i32, s.full_distance() as i32)
                        .map(|h| Hd { prio: s.priority(), loudness: h.loudness, pan: h.pan_offset, looping: s.looping(), distance: h.distance, doppler_factor: s.doppler() })
                };
                r.candidate(sample, &hear);
            }
            Key::Queued(qid) => {
                let Some(q) = queue.get(&qid).map(|&i| &mut st.queue[i]) else { continue };
                let h = positional(q.x, q.y, view.sx, view.sy, view.flip as u8, view.w, view.h, q.loudness, q.max, q.full);
                queue_sample(q, r, now_ms, h.map(|h| (h.loudness, h.pan_offset, h.distance, bank.samples.get(q.sample).map_or(0, |s| s.doppler()))));
            }
            Key::Part(_, _) => {}
        }
    }
    st.recs.sort_by(|a, b| a.1.prio.cmp(&b.1.prio).then(b.1.loudness.cmp(&a.1.loudness)));
    start_top(st, bank, max)
}

/// The candidates heard from the street view `view`, best first, at most `max` (0x6A78C0 / 0x6A86A0), with a
/// fresh [`Scan`] and nothing playing.
#[cfg(test)]
pub fn candidates(w: &World, view: &StreetView, bank: &formats::sound::SoundBank, max: usize) -> Vec<Cand> {
    scan(w, view, bank, max, &mut Scan::default(), 0, |_| false)
        .into_iter()
        .filter_map(|v| match v.key {
            Key::Part(obj, part) => Some(Cand { obj, part, sample: v.sample, priority: v.prio, loudness: v.loudness, pan_offset: v.pan }),
            Key::Queued(_) | Key::Map(_, _) => None,
        })
        .collect()
}

/// The sound parts (`Sound_object_count` 0x6A83D0) of the objects on the map tiles `in(x, y)` accepts, in tile
/// order (rows, then columns, as 0x6A7B50 collects them; objects of one tile by index).
fn parts_on(w: &World, inside: impl Fn(i32, i32) -> bool) -> Vec<Key> {
    let mut v = Vec::new();
    for (i, o) in w.objects.iter().enumerate() {
        let id = ObjId(i as u32);
        if w.removed.contains(&id) {
            continue;
        }
        let Some(e) = o.data.entity() else { continue };
        let (x, y) = (i32::from(e.pos.x), i32::from(e.pos.y));
        if e.pos.x < 0 || e.pos.y < 0 || !inside(x, y) {
            continue;
        }
        let n = if (0x10..=0x22).contains(&e.kind) { 1 } else { vehicle_parts(&o.data) };
        for p in 0..n {
            v.push((y, x, i, p));
        }
    }
    v.sort();
    v.into_iter().map(|(_, _, i, p)| Key::Part(ObjId(i as u32), p)).collect()
}

/// The map objects (tiles) in the window `inside`, in cell order (rows then columns, as 0x6A7B50 collects them).
fn map_on(w: &World, inside: impl Fn(i32, i32) -> bool) -> Vec<Key> {
    let mut v = Vec::new();
    let (sw, sh) = (w.game.city.blocks_w as i32 * 5, w.game.city.blocks_h as i32 * 5);
    for y in 0..sh {
        for x in 0..sw {
            if inside(x, y) && map_object_count(w, x, y) {
                v.push(Key::Map(x, y));
            }
        }
    }
    v
}

/// The window's tiles around cell `c` (`c - 10 .. c + 10` on both axes, 0x6A5E40).
fn in_window(c: (i32, i32), x: i32, y: i32) -> bool {
    let (x0, y0) = (c.0 - (SCAN_CELLS >> 1), c.1 - (SCAN_CELLS >> 1));
    (x0..x0 + SCAN_CELLS).contains(&x) && (y0..y0 + SCAN_CELLS).contains(&y)
}

/// One frame of `Sound_scan_street` 0x6A5E40 on the state `st` kept between frames: `playing(key)` tells whether
/// the voice of a record still plays (0x6A84B0); `now_ms` is the frame's `GetTickCount` (`+0x60`). Returns the
/// records that hold a voice after `Sound_start_top`, in list order.
pub fn scan(w: &World, view: &StreetView, bank: &formats::sound::SoundBank, max: usize, st: &mut Scan, now_ms: u64, playing: impl Fn(Key) -> bool) -> Vec<Voice> {
    enum Path {
        Cycle,
        Merge,
        Small((i32, i32)),
        Rebuild,
        Jump,
    }
    // 0x6A5E40: every 100 ms a new CRT `rand` for `every_nth` (`+0x27D4` starts at 0, so the first frame draws)
    if st.nth_next.is_none_or(|t| t < now_ms) {
        st.nth_next = Some(now_ms + 100);
        st.nth_rand = crate::crt::with_main(|rng| rng.next()) as u32;
    }
    let nth_rand = st.nth_rand;
    let cell = listener_cell(view);
    let path = match st.cell {
        Some(c) if c == cell && !st.forced => {
            if st.frames < SCAN_CELLS as u32 {
                st.frames += 3;
                Path::Cycle
            } else {
                Path::Merge
            }
        }
        Some(c) if (cell.0 - c.0).abs() <= SCAN_CELLS && (cell.1 - c.1).abs() <= SCAN_CELLS => {
            if (cell.0 - st.full.0).abs() <= SMALL_MOVE && (cell.1 - st.full.1).abs() <= SMALL_MOVE && !st.forced {
                Path::Small(c)
            } else {
                Path::Rebuild
            }
        }
        _ => Path::Jump,
    };
    st.cell = Some(cell);
    // 0x6A84B0 / 0x6A8580: a voice that has ended frees its record's flag (a jump releases them all)
    for (k, r) in &mut st.recs {
        if r.flags & flag::VOICE != 0 && (matches!(path, Path::Jump) || !playing(*k)) {
            r.flags &= !flag::VOICE;
        }
    }
    // records of objects that left the world go (their voices stop)
    st.recs.retain(|(k, _)| !matches!(k, Key::Part(id, _) if w.removed.contains(id) || id.0 as usize >= w.objects.len()));
    match path {
        Path::Cycle => {}
        Path::Small(old) => {
            // 0x6A7DB0 frees only the tile records of the strips that leave the window
            st.recs.retain(|(k, _)| !matches!(k, Key::Map(x, y) if !in_window(cell, *x, *y)));
            let have: HashSet<Key> = st.recs.iter().map(|(k, _)| *k).collect();
            let incoming = |x: i32, y: i32| in_window(cell, x, y) && !in_window(old, x, y);
            for k in map_on(w, incoming).into_iter().chain(parts_on(w, incoming)) {
                if !have.contains(&k) {
                    st.recs.push((k, Rec::default()));
                }
            }
        }
        Path::Merge | Path::Rebuild | Path::Jump => {
            let keep = !matches!(path, Path::Jump);
            let old: HashMap<Key, Rec> = std::mem::take(&mut st.recs).into_iter().filter(|(k, _)| keep && st.held.contains(k)).collect();
            st.queue.retain(|q| !q.done);
            let keys = map_on(w, |x, y| in_window(cell, x, y))
                .into_iter()
                .chain(parts_on(w, |x, y| in_window(cell, x, y)))
                .chain(st.queue.iter().map(|q| Key::Queued(q.id)));
            st.recs = keys.map(|k| (k, old.get(&k).copied().unwrap_or_default())).collect();
            st.frames = 0;
            st.full = cell;
            if matches!(path, Path::Rebuild) {
                st.forced = false;
            }
        }
    }
    // the evaluation (0x6A7F20): every record
    let queue: HashMap<u64, usize> = st.queue.iter().enumerate().map(|(i, q)| (q.id, i)).collect();
    for (k, r) in &mut st.recs {
        match *k {
            Key::Part(id, part) => {
                let o = w.obj(id);
                let Some(e) = o.data.entity() else { continue };
                if e.pos.x < 0 || e.pos.y < 0 {
                    // off the map (in a building or a car): no position to hear it from
                    r.release();
                    continue;
                }
                let (x, y) = (map_units(e.pos.x, e.pos.f_4), map_units(e.pos.y, e.pos.f_5));
                let hear = |sample: usize| -> Option<Hd> {
                    let s = bank.samples.get(sample)?;
                    // 0x6AB330: `every_nth` first (priority 0xFF, no start), then the position
                    if s.every_nth() != 0 && nth_rand % s.every_nth() != 0 {
                        return None;
                    }
                    positional(x, y, view.sx, view.sy, view.flip as u8, view.w, view.h, s.loudness() as u16, s.max_distance() as i32, s.full_distance() as i32)
                        .map(|h| Hd { prio: s.priority(), loudness: h.loudness, pan: h.pan_offset, looping: s.looping(), distance: h.distance, doppler_factor: s.doppler() })
                };
                if let Some(look) = person_look(w, id) {
                    let total = w.shots.get(&id).copied().unwrap_or(0);
                    let mut shots = total.wrapping_sub(st.taken.get(&id).copied().unwrap_or(0));
                    crate::crt::with_main(|rng| person_sample(&look, r, &mut shots, rng, &hear));
                    if total != 0 {
                        st.taken.insert(id, total.wrapping_sub(shots));
                    }
                } else {
                    vehicle_rec(w, id, part, r, &hear);
                }
            }
            Key::Map(x, y) => {
                // 0x6A9BD0: the record's own flags decide the street loop's re-roll; the tile centre is the source
                let flags = r.flags;
                let sample = crate::crt::with_main(|rng| map_sample(w, x, y, flags, nth_rand, rng));
                let Some(sample) = sample else { continue };
                let (wx, wy) = (x * 0x60 + 0x30, y * 0x60 + 0x30);
                let hear = |sample: usize| -> Option<Hd> {
                    let s = bank.samples.get(sample)?;
                    if s.every_nth() != 0 && nth_rand % s.every_nth() != 0 {
                        return None;
                    }
                    positional(wx, wy, view.sx, view.sy, view.flip as u8, view.w, view.h, s.loudness() as u16, s.max_distance() as i32, s.full_distance() as i32)
                        .map(|h| Hd { prio: s.priority(), loudness: h.loudness, pan: h.pan_offset, looping: s.looping(), distance: h.distance, doppler_factor: s.doppler() })
                };
                r.candidate(sample, &hear);
            }
            Key::Queued(qid) => {
                let Some(q) = queue.get(&qid).map(|&i| &mut st.queue[i]) else { continue };
                let h = positional(q.x, q.y, view.sx, view.sy, view.flip as u8, view.w, view.h, q.loudness, q.max, q.full);
                queue_sample(q, r, now_ms, h.map(|h| (h.loudness, h.pan_offset, h.distance, bank.samples.get(q.sample).map_or(0, |s| s.doppler()))));
            }
        }
    }
    // 0x6A78C0: priority, then loudness
    st.recs.sort_by(|a, b| a.1.prio.cmp(&b.1.prio).then(b.1.loudness.cmp(&a.1.loudness)));
    start_top(st, bank, max)
}

/// `Sound_start_top` 0x6A86A0: walks the sorted records while fewer than `max` voices are counted: a record not
/// heard loses its voice; one with a voice keeps it at the record's loudness / pan; one asking for a start gets a
/// voice unless every copy of its sample (1 + Sound.dat byte 1, 0x6AA940) already sounds. The records after the
/// count lose their voices. (A sample whose buffer failed to load, buffer record `+7` bit 2 set by `Sound_preload`
/// 0x6AA630, is not counted; the port loads every sample.)
fn start_top(st: &mut Scan, bank: &formats::sound::SoundBank, max: usize) -> Vec<Voice> {
    let mut out = Vec::new();
    let mut busy: HashMap<usize, u32> = HashMap::new();
    for (_, r) in &st.recs {
        if r.flags & flag::VOICE != 0 {
            *busy.entry(r.sample).or_default() += 1;
        }
    }
    st.held.clear();
    st.play_out.clear();
    let mut n = 0;
    for (k, r) in &mut st.recs {
        if n < max {
            if r.prio == UNHEARD {
                if r.flags & flag::VOICE != 0 {
                    r.flags &= !flag::VOICE;
                    *busy.entry(r.sample).or_default() -= 1;
                    if r.flags & flag::LOOP == 0 {
                        st.play_out.push(*k);
                    }
                }
                continue;
            }
            let start = r.flags & flag::START != 0;
            if start {
                let copies = bank.samples.get(r.sample).map_or(1, |s| 1 + u32::from(s.extra_copies()));
                let b = busy.entry(r.sample).or_default();
                if *b >= copies {
                    continue;
                }
                *b += 1;
                r.flags = (r.flags & !flag::START) | flag::VOICE;
            } else if r.flags & flag::VOICE == 0 {
                continue;
            }
            st.held.insert(*k);
            // 0x6AABD0 only updates +0x24 when both gates are on.
            let frequency_hz = if st.doppler_enabled && r.doppler_factor != 0 {
                let hz = crate::audio::doppler_frequency(r.doppler_factor, r.previous_distance, r.distance);
                r.previous_distance = r.distance;
                hz
            } else {
                formats::sound::SAMPLE_RATE
            };
            out.push(Voice { key: *k, sample: r.sample, prio: r.prio, loudness: r.loudness, pan: r.pan, looping: r.flags & flag::LOOP != 0, start, frequency_hz });
            n += 1;
        } else if r.flags & flag::VOICE != 0 {
            r.flags &= !flag::VOICE;
            if r.flags & flag::LOOP == 0 {
                st.play_out.push(*k);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(s: usize) -> Option<Hd> {
        Some(Hd { prio: 3, loudness: 1000 + s as u16, pan: 0, looping: false, distance: 0, doppler_factor: 0 })
    }

    fn deaf(_: usize) -> Option<Hd> {
        None
    }

    fn game() -> Option<formats::GameDir> {
        let g = formats::GameDir::locate(&["--game-dir".into(), concat!(env!("CARGO_MANIFEST_DIR"), "/../../re/original").into()]).ok()?;
        g.has_executable().then_some(g)
    }

    /// On a shipped save, the scan around the headquarters finds moving vehicles in the original's order and
    /// keeps at most the header's count; the rescan cycle keeps the voices and merges on the 8th frame (skips
    /// without an install).
    #[test]
    fn scan_around_the_headquarters() {
        let Some(g) = game() else { return };
        let Some(s) = crate::testdata::session(&g, "Week 25.011") else { return; };
        let mut st = crate::street_ui::Street::new(&g, &s, 800, 575).unwrap();
        let bank = formats::sound::parse_bank(&g.read("Sound/Sound.dat").unwrap()).unwrap();
        let max = bank.header.raw[9] as usize;
        assert_eq!(max, 5);
        let c = candidates(&s.world, &st.view, &bank, max);
        println!("{c:?}");
        // Next to a running tram (+0x4F = 4) its sample 0 is heard.
        let tram = s.world.objects.iter().position(|o| o.data.vehicle().is_some_and(|v| v.base.kind == 8 && v.f_48[7] != 0 && v.base.pos.x >= 0)).unwrap();
        let p = s.world.obj(ObjId(tram as u32)).data.entity().unwrap().pos.clone();
        st.centre_on_tile(&s, i32::from(p.x), i32::from(p.y));
        let c = candidates(&s.world, &st.view, &bank, max);
        println!("at the tram {tram}: {c:?}");
        assert!(c.iter().any(|x| x.sample == 0));
        assert!(c.len() <= max);
        assert!(c.windows(2).all(|p| (p[0].priority, std::cmp::Reverse(p[0].loudness)) <= (p[1].priority, std::cmp::Reverse(p[1].loudness))));
        for x in &c {
            let d = &s.world.obj(x.obj).data;
            if d.vehicle().is_some() {
                assert!((0..vehicle_parts(d)).any(|p| vehicle_part_sample(d, p) == Some(x.sample)) || x.sample == 0x0E);
            }
        }
        // The rescan cycle: the same view keeps the voices (no restarts) and the merge comes on the 8th frame.
        let mut sc = Scan::default();
        let first = scan(&s.world, &st.view, &bank, max, &mut sc, 0, |_| false);
        assert!(!first.is_empty() && first.iter().all(|v| v.start));
        let held: HashSet<Key> = first.iter().map(|v| v.key).collect();
        for f in 1..=8u64 {
            let v = scan(&s.world, &st.view, &bank, max, &mut sc, f * 30, |k| held.contains(&k));
            assert!(v.iter().all(|v| !(v.start && held.contains(&v.key))), "frame {f}");
            assert_eq!(sc.frames, if f < RESCAN_FRAMES as u64 { 3 * f as u32 } else { 0 }, "frame {f}");
        }
        // A play_kind request waits for the merge; a Sound_fire request forces a rebuild at once.
        let shot = sim::tick::sounds::SoundEvent { x: map_units(p.x, p.f_4), y: map_units(p.y, p.f_5), kind: 3, sample: 0x2D, delay_ms: 0 };
        sc.queue(&shot, &bank, 300);
        scan(&s.world, &st.view, &bank, max, &mut sc, 330, |k| held.contains(&k));
        assert!(sc.records().iter().all(|(k, _)| !matches!(k, Key::Queued(_))));
        sc.queue(&sim::tick::sounds::SoundEvent { kind: 0, sample: 0x2E, delay_ms: 10_000, ..shot }, &bank, 360);
        let v = scan(&s.world, &st.view, &bank, max, &mut sc, 390, |k| held.contains(&k));
        assert_eq!(sc.records().iter().filter(|(k, _)| matches!(k, Key::Queued(_))).count(), 2);
        println!("after the forced rebuild: {v:?}");
        assert!(v.iter().any(|v| matches!(v.key, Key::Queued(_)) && v.start));
    }

    /// The car one-shots of 0x6A89D0 on the record (flag 0x10 kept, the record untouched while the one-shot plays),
    /// and the siren test on the save's police cars (skips without an install).
    #[test]
    fn car_one_shots_and_siren() {
        use sim::tick::vehicle_run::{pack_54, unpack_54};
        let Some(g) = game() else { return };
        let Some(s) = crate::testdata::session(&g, "Week 25.011") else { return; };
        let mut w = s.world.clone();
        let police: Vec<ObjId> = (0..w.objects.len() as u32).map(ObjId).filter(|&id| matches!(&w.obj(id).data, ObjData::Car(c) if c.kind == 2)).collect();
        let sirens = police.iter().filter(|&&id| siren(&w, id)).count();
        println!("police cars {}, with the siren condition {sirens}", police.len());
        let car = (0..w.objects.len() as u32).map(ObjId).find(|&id| matches!(&w.obj(id).data, ObjData::Car(c) if c.kind == 0)).unwrap();
        let set = |w: &mut World, moving: u8, b1: bool, s58: i16, s5a: i16| {
            if let ObjData::Car(c) = &mut w.obj_mut(car).data {
                c.base.f_48[7] = moving;
                let f = unpack_54(c.base.b_0) & !2 | if b1 { 2 } else { 0 };
                c.base.b_0 = pack_54(f);
                (c.base.f_58, c.base.f_5a) = (s58, s5a);
            }
        };
        let voice = |r: &mut Rec| r.flags = (r.flags & !flag::START) | flag::VOICE;
        // Part 0: the one-shot 0x0E once; while it plays the record is not touched (old loudness kept), then the
        // engine again.
        let mut r = Rec::default();
        set(&mut w, 1, true, 3, 2);
        vehicle_rec(&w, car, 0, &mut r, &heard);
        assert_eq!((r.sample, r.flags), (0x0E, flag::START | flag::FIRED));
        voice(&mut r);
        let before = r;
        vehicle_rec(&w, car, 0, &mut r, &|s| Some(Hd { loudness: 1, ..heard(s).unwrap() }));
        assert_eq!(r, before);
        r.flags &= !flag::VOICE; // the one-shot ended
        vehicle_rec(&w, car, 0, &mut r, &heard);
        assert_eq!((r.sample, r.flags & flag::FIRED), (2, 0));
        set(&mut w, 0, true, 3, 2);
        vehicle_rec(&w, car, 0, &mut r, &heard);
        assert_eq!(r.prio, UNHEARD);
        // Part 2: the door 0x15 for (6, 3) and (7, 5) only.
        let mut r = Rec::default();
        set(&mut w, 0, true, 6, 3);
        vehicle_rec(&w, car, 2, &mut r, &heard);
        assert_eq!((r.sample, r.flags), (0x15, flag::START | flag::FIRED));
        voice(&mut r);
        vehicle_rec(&w, car, 2, &mut r, &heard);
        assert!(r.flags & flag::FIRED != 0);
        r.flags &= !flag::VOICE;
        vehicle_rec(&w, car, 2, &mut r, &heard);
        assert_eq!(r.flags & flag::FIRED, 0);
        let mut r = Rec::default();
        set(&mut w, 0, true, 7, 3);
        vehicle_rec(&w, car, 2, &mut r, &heard);
        assert_eq!(r.flags, 0);
        set(&mut w, 0, true, 7, 5);
        vehicle_rec(&w, car, 2, &mut r, &heard);
        assert_eq!(r.sample, 0x15);
        // Part 1: engine 4 while moving; a standing car leaves the record (and a voice it holds) as it is.
        let mut r = Rec::default();
        set(&mut w, 1, false, 0, 0);
        vehicle_rec(&w, car, 1, &mut r, &heard);
        assert_eq!(r.sample, 4);
        voice(&mut r);
        set(&mut w, 0, false, 0, 0);
        let before = r;
        vehicle_rec(&w, car, 1, &mut r, &deaf);
        assert_eq!(r, before);
        for &p in &police {
            if w.obj(p).data.vehicle().is_some_and(|v| v.f_48[7] != 0) {
                let mut r = Rec::default();
                vehicle_rec(&w, p, 1, &mut r, &heard);
                assert_eq!(r.sample == 0x45, siren(&w, p));
            }
        }
    }

    /// 0x6A89D0 / 0x6A83D0 on the shipped save's vehicles: parts per type and the per-part samples; the department
    /// objects 0x20..0x22 have a look (cry only).
    #[test]
    fn vehicle_parts_and_samples() {
        let Some(g) = game() else { return };
        let Some(s) = crate::testdata::session(&g, "Week 25.011") else { return; };
        let mut seen = 0;
        for o in &s.world.objects {
            let d = &o.data;
            match d {
                ObjData::Train(t) => {
                    assert_eq!(vehicle_parts(d), 2);
                    assert_eq!(vehicle_part_sample(d, 1), Some(0x10));
                    let want = match t.f_174 {
                        1 => Some(0x11),
                        2 | 3 => Some(6),
                        4 => Some(0x12),
                        _ => None,
                    };
                    assert_eq!(vehicle_part_sample(d, 0), want);
                    seen += 1;
                }
                ObjData::Tram(_) => {
                    assert_eq!(vehicle_parts(d), 2);
                    assert_eq!(vehicle_part_sample(d, 1), Some(1));
                    seen += 1;
                }
                ObjData::Car(c) => {
                    assert_eq!(vehicle_parts(d), 3);
                    let moving = d.vehicle().unwrap().f_48[7] != 0;
                    assert_eq!(vehicle_part_sample(d, 1), (moving && c.kind != 2).then_some(4));
                    assert_eq!(vehicle_part_sample(d, 2), None);
                }
                _ => {}
            }
        }
        println!("trains / trams checked: {seen}");
        assert!(seen > 0);
        let mut depts = 0;
        for (i, o) in s.world.objects.iter().enumerate() {
            if o.data.entity().is_some_and(|e| (0x20..=0x22).contains(&e.kind)) {
                let l = person_look(&s.world, ObjId(i as u32)).unwrap();
                println!("department {i}: {l:?}");
                depts += 1;
            }
        }
        assert!(depts >= 3);
    }

    /// 0x6A89D0 for people (code-read): the dying cry once until the record is rebuilt, the shot sounds only
    /// while the counter lasts and only when heard and without a voice, the tommy-gun burst and its tail.
    #[test]
    fn people_cries_and_shots() {
        let mut rng = sim::rng::CrtRng::default();
        let man = PersonLook { class: 0x10, life: 1, frame: 0, action: 0, body: 0, female: false };
        let mut r = Rec::default();
        let mut n = 0;
        // CRT rand starts 41: 41 % 5 = 1 -> 0x34.
        person_sample(&man, &mut r, &mut n, &mut rng, &heard);
        assert_eq!((r.sample, r.flags), (0x34, flag::START | flag::FIRED));
        r.flags &= !flag::START;
        let before = r;
        person_sample(&man, &mut r, &mut n, &mut rng, &heard);
        assert_eq!(r, before);
        // Frame 5 or alive: no cry; a woman 0x39 / 0x3A; the department objects cry too.
        for look in [PersonLook { frame: 5, ..man }, PersonLook { life: 0, ..man }] {
            let mut r = Rec::default();
            person_sample(&look, &mut r, &mut n, &mut rng, &heard);
            assert_eq!(r, Rec::default());
        }
        let mut r = Rec::default();
        person_sample(&PersonLook { female: true, ..man }, &mut r, &mut n, &mut rng, &heard);
        assert!(matches!(r.sample, 0x39 | 0x3A));
        let mut r = Rec::default();
        person_sample(&PersonLook { class: 0x21, ..man }, &mut r, &mut n, &mut rng, &heard);
        assert!((0x33..=0x37).contains(&r.sample));
        // Not heard: the flag is set all the same.
        let mut r = Rec::default();
        person_sample(&man, &mut r, &mut n, &mut rng, &deaf);
        assert_eq!((r.prio, r.flags), (UNHEARD, flag::FIRED));

        // A hood with a pistol (body 9) on action 7: one 0x2D per counted shot, none while a voice plays (but the
        // ask moves its loudness).
        let hood = PersonLook { class: 0x1D, life: 0, frame: 1, action: 7, body: 9, female: false };
        let mut r = Rec { flags: flag::VOICE, sample: 0x2D, ..Rec::default() };
        let mut n = 1;
        person_sample(&hood, &mut r, &mut n, &mut rng, &heard);
        assert_eq!((n, r.flags, r.loudness), (1, flag::VOICE, 1000 + 0x2D));
        let mut r = Rec::default();
        person_sample(&hood, &mut r, &mut n, &mut rng, &deaf);
        assert_eq!(n, 1);
        person_sample(&hood, &mut r, &mut n, &mut rng, &heard);
        assert_eq!((n, r.sample), (0, 0x2D));

        // Tommy gun (body 3): burst 0x2A / 0x3C, then the tail when the action changes.
        let tg = PersonLook { body: 3, ..hood };
        let mut r = Rec::default();
        let mut n = 1;
        person_sample(&tg, &mut r, &mut n, &mut rng, &heard);
        let s = r.sample;
        assert!(s == 0x2A || s == 0x3C);
        assert!(r.flags & flag::BURST != 0);
        r.flags = (r.flags & !flag::START) | flag::VOICE;
        person_sample(&PersonLook { action: 0, ..tg }, &mut r, &mut n, &mut rng, &heard);
        assert_eq!(r.sample, if s == 0x2A { 0x2B } else { 0x3D });
        assert_eq!(r.flags & (flag::BURST | flag::VOICE | flag::START), flag::START);

        // The camera-bearing official (0x19) emits sample 0x3E; civilians never shoot.
        let mut n = 1;
        let mut r = Rec::default();
        person_sample(&PersonLook { class: 0x19, body: 6, ..hood }, &mut r, &mut n, &mut rng, &heard);
        assert_eq!((r.sample, n), (0x3E, 0));
        let mut n = 2;
        for look in [PersonLook { class: 0x19, body: 9, ..hood }, PersonLook { class: 0x10, ..hood }] {
            let mut r = Rec::default();
            person_sample(&look, &mut r, &mut n, &mut rng, &heard);
            assert_eq!(r, Rec::default());
        }
        // Fists (body 0) on action 0xF: 0x40 / 0x30.
        let mut r = Rec::default();
        person_sample(&PersonLook { action: 0xF, body: 0, ..hood }, &mut r, &mut n, &mut rng, &heard);
        assert!(matches!(r.sample, 0x40 | 0x30));
    }

    /// A queued request's record (type 0x26 case): asks while heard, is done once played or unheard, and its voice
    /// is released at the end time.
    #[test]
    fn queued_requests() {
        let q0 = Queued { id: 1, x: 0, y: 0, prio: 7, sample: 0x2E, end_ms: Some(10_000), loudness: 3000, max: 1000, full: 500, looping: true, started: false, done: false };
        let mut q = q0;
        let mut r = Rec::default();
        queue_sample(&mut q, &mut r, 0, Some((2500, -40, 0, 0)));
        assert_eq!((r.prio, r.loudness, r.pan, r.sample, r.flags), (7, 2500, -40, 0x2E, flag::START | flag::LOOP));
        r.flags = (r.flags & !flag::START) | flag::VOICE;
        queue_sample(&mut q, &mut r, 9_999, Some((2400, -30, 0, 0)));
        assert!(q.started && !q.done);
        assert_eq!((r.loudness, r.flags & flag::VOICE), (2400, flag::VOICE));
        queue_sample(&mut q, &mut r, 10_000, Some((2400, -30, 0, 0)));
        assert_eq!((r.prio, r.flags & flag::VOICE), (UNHEARD, 0));
        queue_sample(&mut q, &mut r, 10_030, Some((2400, -30, 0, 0)));
        assert!(q.done);
        // Not heard at its first look: done, never retried.
        let mut q = q0;
        let mut r = Rec::default();
        queue_sample(&mut q, &mut r, 0, None);
        assert!(q.done && r.flags == 0);
    }

    #[test]
    fn initialized_sound_manager_keeps_the_sample_rate() {
        let sample = formats::sound::Sample { offset: 0, len: 0, id: 0, flags: 0, params: [0, 0, 0, 8, 0] };
        let bank = formats::sound::SoundBank {
            header: formats::sound::Header { raw: [0; 13] },
            samples: vec![sample],
            records: Vec::new(),
        };
        let mut scan = Scan::default();
        scan.recs.push((Key::Part(ObjId(1), 0), Rec {
            flags: flag::START, prio: 1, distance: 100, doppler_factor: sample.doppler(), ..Default::default()
        }));
        for distance in [100, 200, 100] {
            scan.recs[0].1.distance = distance;
            let voices = start_top(&mut scan, &bank, 1);
            assert_eq!(voices[0].frequency_hz, formats::sound::SAMPLE_RATE);
            assert_eq!(scan.recs[0].1.previous_distance, 0);
        }
        // Exercise the non-default manager state separately.
        scan.doppler_enabled = true;
        assert_eq!(start_top(&mut scan, &bank, 1)[0].frequency_hz, formats::sound::SAMPLE_RATE);
        scan.recs[0].1.distance = 200;
        assert_eq!(start_top(&mut scan, &bank, 1)[0].frequency_hz, 22_069);
        assert_eq!(scan.recs[0].1.previous_distance, 200);
        scan.recs[0].1.doppler_factor = 0;
        scan.recs[0].1.distance = 500;
        assert_eq!(start_top(&mut scan, &bank, 1)[0].frequency_hz, formats::sound::SAMPLE_RATE);
        assert_eq!(scan.recs[0].1.previous_distance, 200);
    }

    /// `Sound_start_top`: at most `max` voices counted, a start fails while every copy of its sample sounds, the
    /// records after the count lose their voices.
    #[test]
    fn start_top_limits() {
        let one = formats::sound::Sample { offset: 0, len: 0, id: 0, flags: 0, params: [0; 5] };
        let two = formats::sound::Sample { flags: 1 << 8, ..one };
        let bank = formats::sound::SoundBank { header: formats::sound::Header { raw: [0; 13] }, samples: vec![one, two, one], records: Vec::new() };
        let key = |i: u32| Key::Part(ObjId(i), 0);
        let want = |sample: usize, loud: u16| Rec { prio: 1, loudness: loud, flags: flag::START, sample, ..Rec::default() };
        let mut st = Scan::default();
        st.recs = vec![(key(0), want(0, 900)), (key(1), want(0, 800)), (key(2), want(1, 700)), (key(3), want(1, 600)), (key(4), want(1, 500))];
        st.recs.push((key(5), Rec { prio: 2, flags: flag::VOICE, sample: 2, ..Rec::default() }));
        let v = start_top(&mut st, &bank, 3);
        // sample 0 has one copy: the second start fails; sample 1 two copies; the count stops at 3.
        assert_eq!(v.iter().map(|v| v.key).collect::<Vec<_>>(), [key(0), key(2), key(3)]);
        assert_eq!(st.recs[1].1.flags, flag::START);
        assert_eq!(st.recs[5].1.flags, 0);
        assert_eq!(st.held.len(), 3);
        // a non-looping voice that falls beyond the count plays out; a looping one is released
        assert_eq!(st.play_out, [key(5)]);
        st.recs = vec![(key(0), want(0, 900)), (key(1), Rec { prio: 1, loudness: 1, flags: flag::VOICE, sample: 2, ..Rec::default() })];
        st.recs.push((key(2), Rec { prio: UNHEARD, flags: flag::VOICE, sample: 1, ..Rec::default() }));
        st.recs.push((key(3), Rec { prio: UNHEARD, flags: flag::VOICE | flag::LOOP, sample: 1, ..Rec::default() }));
        start_top(&mut st, &bank, 1);
        assert_eq!(st.play_out, [key(1), key(2)]);
    }

    /// Owner play-test 3 P2 (run 66 c): the tram bell (sample 1, `every_nth` 120) is asked for only while the 100-ms
    /// CRT value `% 120 == 0` (0x6AB330); in between the record is not heard, so a bell that ended does not ring
    /// again at once. The tram's running sound (sample 0, `every_nth` 0) is heard either way (skips without an
    /// install).
    #[test]
    fn tram_bell_every_nth() {
        let Some(g) = game() else { return };
        let Some(s) = crate::testdata::session(&g, "Week 25.011") else { return; };
        let mut st = crate::street_ui::Street::new(&g, &s, 800, 575).unwrap();
        let bank = formats::sound::parse_bank(&g.read("Sound/Sound.dat").unwrap()).unwrap();
        assert_eq!((bank.samples[1].every_nth(), bank.samples[4].every_nth(), bank.samples[0].every_nth()), (120, 70, 0));
        let tram = s.world.objects.iter().position(|o| o.data.vehicle().is_some_and(|v| v.base.kind == 8 && v.f_48[7] != 0 && v.base.pos.x >= 0)).unwrap();
        let p = s.world.obj(ObjId(tram as u32)).data.entity().unwrap().pos.clone();
        st.centre_on_tile(&s, i32::from(p.x), i32::from(p.y));
        let rec = |sc: &Scan, part: u8| sc.records().iter().find(|(k, _)| *k == Key::Part(ObjId(tram as u32), part)).map(|(_, r)| *r).unwrap();
        for (rand, bell) in [(1u32, false), (119, false), (0, true), (240, true)] {
            let mut sc = Scan { nth_rand: rand, nth_next: Some(u64::MAX), ..Scan::default() };
            let v = scan(&s.world, &st.view, &bank, 5, &mut sc, 0, |_| false);
            assert_eq!(rec(&sc, 1).prio != UNHEARD, bell, "rand {rand}");
            assert_eq!(v.iter().any(|v| v.key == Key::Part(ObjId(tram as u32), 1) && v.sample == 1), bell, "rand {rand}");
            assert_ne!(rec(&sc, 0).prio, UNHEARD);
        }
        // the 100-ms draw: the first frame draws, the next draw comes once 100 ms have passed
        let mut sc = Scan::default();
        scan(&s.world, &st.view, &bank, 5, &mut sc, 1000, |_| false);
        assert_eq!(sc.nth_next, Some(1100));
        scan(&s.world, &st.view, &bank, 5, &mut sc, 1100, |_| false);
        assert_eq!(sc.nth_next, Some(1100));
        scan(&s.world, &st.view, &bank, 5, &mut sc, 1101, |_| false);
        assert_eq!(sc.nth_next, Some(1201));
    }
}

#[cfg(test)]
mod map_tests {
    use super::*;
    use formats::save::city::TileBody;

    fn game() -> Option<formats::GameDir> {
        let g = formats::GameDir::locate(&["--game-dir".into(), concat!(env!("CARGO_MANIFEST_DIR"), "/../../re/original").into()]).ok()?;
        g.has_executable().then_some(g)
    }

    /// `Sound_object_count` 0x6A8070 / `Sound_map_object_sample` 0x6A9BD0, code-read from the decompile this round
    /// (`re/notes` handover had the tables; the variant rules were checked against 0x6A9BD0):
    /// - kind 0 street 0x29 on cells 4-aligned: a CRT `rand & 7` roll (7,7,7,8,9,10,11,11), only without a voice;
    /// - kind 2 by `+0x54`: 1→0x16, 2→0x19, 4/9→0x48, 6→0x1D, 7→0x47, 8→0x1E/0x1F by `+0x27D8 & 1`, 11→0x21,
    ///   12→0x25, 14→0x46;
    /// - kind 3 anchor (`+0x11C` = 0) by business type `+0x12C`: 0/0x11→0x0C, 7→0x0D, 0x8B→0x20, 0x8E→0x22;
    /// - kind 7 type 1 on cells % 5 = (2,2): 0x17/0x18 by `+0x27D8 & 1`;
    /// - kind 8 subtype 1/5/11 on cells % 5 = (2,3): 0x1A / 0x1C / 0x23/0x24 by `+0x27D8 & 1`.
    #[test]
    fn map_object_samples_match_the_decoded_tables() {
        let Some(g) = game() else { return };
        let Some(s) = crate::testdata::session(&g, "Week 10.012") else { return; };
        let w = &s.world;
        let mut rng = CrtRng::default();
        let mut seen = std::collections::HashMap::<&'static str, usize>::new();
        let (sw, sh) = (w.game.city.blocks_w as i32 * 5, w.game.city.blocks_h as i32 * 5);
        for y in 0..sh {
            for x in 0..sw {
                let Some(t) = raw_tile(w, x, y) else { continue };
                let nth = 0u32;
                let got = map_sample(w, x, y, 0, nth, &mut rng);
                let count = map_object_count(w, x, y);
                match t.kind {
                    0 => {
                        if let TileBody::Kind0 { b_29, .. } | TileBody::Kind0B { b_29, .. } = &t.body {
                            let want = *b_29 == 0x29 && (x & 3) == 0 && (y & 3) == 0;
                            assert_eq!(count, want, "street {x},{y}");
                            if want {
                                assert!((7..=0x0B).contains(&got.unwrap()), "the street roll {got:?}");
                                *seen.entry("street").or_default() += 1;
                            } else {
                                assert!(got.is_none(), "a street tile without the plaza kind");
                            }
                        }
                    }
                    2 => {
                        if let TileBody::Kind2 { k2, .. } = &t.body {
                            let want = match k2.b_54 {
                                1 => Some(0x16),
                                2 => Some(0x19),
                                4 | 9 => Some(0x48),
                                6 => Some(0x1D),
                                7 => Some(0x47),
                                8 => Some(0x1E),
                                11 => Some(0x21),
                                12 => Some(0x25),
                                14 => Some(0x46),
                                _ => None,
                            };
                            assert_eq!(count, want.is_some(), "illegal {x},{y} type {}", k2.b_54);
                            assert_eq!(got, want, "illegal {x},{y} type {}", k2.b_54);
                            if let Some(v) = want {
                                *seen.entry(match v { 0x1E => "illegal 8", 0x48 => "illegal 4/9", _ => "illegal" }).or_default() += 1;
                            }
                        }
                    }
                    3 => {
                        let want = if t.a == -1 {
                            match t.base.path_c {
                                0 | 0x11 => Some(0x0C),
                                7 => Some(0x0D),
                                0x8B => Some(0x20),
                                0x8E => Some(0x22),
                                _ => None,
                            }
                        } else {
                            None // a linked part forwards +0x11C to its anchor: no record of its own
                        };
                        assert_eq!(count, want.is_some(), "business {x},{y} type {}", t.base.path_c);
                        assert_eq!(got, want, "business {x},{y} type {}", t.base.path_c);
                        if want.is_some() {
                            *seen.entry("biz_obj").or_default() += 1;
                        }
                    }
                    7 => {
                        let ty = matches!(&t.body, TileBody::Kind7 { v_44, .. } if v_44[0] == 1);
                        let want = (ty && x % 5 == 2 && y % 5 == 2).then_some(0x17);
                        assert_eq!(count, want.is_some(), "kind 7 {x},{y}");
                        assert_eq!(got, want, "kind 7 {x},{y}");
                        if want.is_some() {
                            *seen.entry("kind 7").or_default() += 1;
                        }
                    }
                    8 => {
                        let want = match &t.body {
                            TileBody::Kind8 { b_44, .. } if x % 5 == 2 && y % 5 == 3 => match b_44 {
                                1 => Some(0x1A),
                                5 => Some(0x1C),
                                11 => Some(0x23),
                                _ => None,
                            },
                            _ => None,
                        };
                        assert_eq!(count, want.is_some(), "kind 8 {x},{y}");
                        assert_eq!(got, want, "kind 8 {x},{y}");
                        if want.is_some() {
                            *seen.entry("kind 8").or_default() += 1;
                        }
                    }
                    _ => assert!(!count && got.is_none(), "other kind {} at {x},{y}", t.kind),
                }
                // the pairs' other half: `+0x27D8 & 1` = 1 takes the second sample (not for the street roll,
                // which draws its own rand each call)
                let odd = if t.kind == 0 { got } else { map_sample(w, x, y, 0, 1, &mut rng) };
                match (got, odd) {
                    (Some(0x1E), Some(0x1F)) | (Some(0x17), Some(0x18)) | (Some(0x23), Some(0x24)) => {}
                    (a, b) => assert_eq!(a, b, "a pair at {x},{y}"),
                }
            }
        }
        println!("map objects found: {seen:?}");
        assert!(seen.contains_key("biz_obj") || seen.contains_key("illegal"), "the seed save has map objects: {seen:?}");
    }

    /// The street loop re-rolls only while the record has no voice (0x6A9BD0's `flags & 1` check) and draws the
    /// C-runtime generator: a voice record gives no sample and draws nothing.
    #[test]
    fn the_street_loop_rolls_only_without_a_voice() {
        let Some(g) = game() else { return };
        let Some(s) = crate::testdata::session(&g, "Week 10.012") else { return; };
        let w = &s.world;
        let (sw, sh) = (w.game.city.blocks_w as i32 * 5, w.game.city.blocks_h as i32 * 5);
        let mut plaza = None;
        for y in (0..sh).step_by(4) {
            for x in (0..sw).step_by(4) {
                if map_object_count(w, x, y) && raw_tile(w, x, y).is_some_and(|t| t.kind == 0) {
                    plaza = Some((x, y));
                }
            }
        }
        let Some((x, y)) = plaza else { eprintln!("no plaza in the seed save"); return; };
        let mut rng = CrtRng::default();
        let before = rng;
        assert!(map_sample(w, x, y, flag::VOICE, 0, &mut rng).is_none(), "with a voice: untouched");
        assert_eq!(rng, before, "and no draw");
        let first = map_sample(w, x, y, 0, 0, &mut rng).unwrap();
        assert!((7..=0x0B).contains(&first));
    }

/// `Sound_scan_map` 0x6A6D60: the City Plan's scan hears map objects around the view's centre (no people / vehicles)
/// and takes the queued one-shots like the street view. A tile with a decoded sample is centred; a request queued at
/// the same place is heard too; the plan's walk of the same window sees no object records.
#[test]
fn the_city_plan_scan_hears_map_objects_and_requests() {
    let Some(g) = game() else { return };
    let Some(s) = crate::testdata::session(&g, "Week 10.012") else { return; };
    let w = &s.world;
    let (sw, sh) = (w.game.city.blocks_w as i32 * 5, w.game.city.blocks_h as i32 * 5);
    let mut at = None;
    for y in 0..sh {
        for x in 0..sw {
            match map_sample(w, x, y, 0, 0, &mut CrtRng::default()) {
                Some(v @ (0x0C | 0x0D | 0x20 | 0x22 | 0x16 | 0x19 | 0x48 | 0x1D | 0x47 | 0x1E | 0x1F | 0x21 | 0x25 | 0x46)) => {
                    at = Some((x, y, v));
                    break;
                }
                _ => {}
            }
        }
        if at.is_some() {
            break;
        }
    }
    let Some((x, y, sample)) = at else { eprintln!("no map object with a sample in the seed save"); return; };
    let (cx, cy) = (x * 0x60 + 0x30, y * 0x60 + 0x30);
    let (sx, sy) = crate::street::StreetView::scroll_for(cx, cy, 792, 551, false);
    let view = crate::street::StreetView { sx, sy, w: 792, h: 551, flip: false };
    let bank = formats::sound::parse_bank(&g.read("Sound/Sound.dat").unwrap()).unwrap();
    let max = bank.header.raw[9] as usize;
    let mut st = Scan::default();
    // the 100 ms `every_nth` draw: 0 lets every throttled sample through (0 % n == 0), as some frames of the original
    st.nth_next = Some(u64::MAX);
    st.nth_rand = 0;
    st.queue(&sim::tick::sounds::SoundEvent { x: cx, y: cy, kind: 6, sample: 0x2D, delay_ms: 0 }, &bank, 0);
    let v = plan_scan(w, &view, &bank, max, &mut st, 0, |_| false);
    println!("plan scan at {x},{y}: {v:?}");
    assert!(v.iter().any(|r| r.sample == sample), "the map object at {x},{y} ({sample:#x}) is heard: {v:?}");
    assert!(v.iter().any(|r| r.sample == 0x2D), "the queued one-shot is heard too: {v:?}");
    assert!(v.iter().all(|r| !matches!(r.key, Key::Part(_, _))), "no moving objects in the plan's scan");
    assert!(v.len() <= max);
}
}
