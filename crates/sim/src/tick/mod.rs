// SPDX-License-Identifier: GPL-3.0-or-later
//! The per-tick simulation (docs/systems/tick.md, docs/systems/object_update.md).
//!
//! `Game_tick` (0x663EF0) runs at most once per 30 ms of real time. This module holds the parts of it that are
//! fully understood: the game clock and the tick schedule (which phases run on which tick, the RNG draw every 256
//! ticks), the small per-object tick rules (animation counters, vehicle facing frames, the carriage flicker, the
//! one-shot effects, the birds, the sound burst), the elevated train ([`train`]) and the map-free parts of the
//! common vehicle tick 0x611300 ([`vehicle`]). The big behaviour methods of people (slot `+0x4C`) and the vehicles'
//! road / junction driving are not here yet.
//!
//! Every function names the original it reproduces; the ones marked "verified" were run in the emulator (EmuCall
//! oracle, see docs/systems/tick.md) and the tests below hold those golden values.

use crate::rng::GameRng;

pub mod accountant_orders;
pub mod actor_message;
pub mod lawyer_orders;
pub mod lod;
pub mod leave_car;
pub mod arrest_marker;
pub mod week_turn;
pub mod attack;
pub mod building_attack;
pub mod captive;
pub mod club_tail;
pub mod crime_commit;
pub mod death_report;
pub mod fight_counts;
pub mod gang_fight;
pub mod gangster_die;
pub mod lt_die;
pub mod gangster_drive;
pub mod gangster_orders;
pub mod goal_pool;
pub mod goal_rebase;
pub mod goals;
pub mod groups;
pub mod hood_goals;
pub mod messages;
pub mod melee;
pub mod officer_die;
pub mod order_business;
pub mod order_chain;
pub mod order_fight;
pub mod order_report;
pub mod order_steps2;
pub mod order_steps;
pub mod order_steps3;
pub mod order_steps4;
#[cfg(test)]
#[path = "bribed_flag_tests.rs"]
mod bribed_flag_tests;
pub mod order_explore;
pub mod pace;
pub mod plan_finish;
pub mod people;
pub mod projectile;
pub mod run;
pub mod sounds;
pub mod squad_enter;
pub mod tile_virtuals;
pub mod hood_fix_refs;
pub mod squad_walk;
pub mod stand_up;
pub mod tail;
pub mod train;
pub mod tram;
pub mod vehicle;
pub mod vehicle_move;
pub mod vehicle_leave;
pub mod vehicle_run;
pub mod vehicle_slots_run;
pub mod vehicle_stop;
pub mod watch_spot;

pub use run::{run_tick, TickReport, TickState};

/// One simulated tick advances the game clock by `speed * 30` (`Game_tick` tail, 0x664D20).
pub const TIME_PER_TICK_AND_SPEED: u32 = 30;

/// The game clock and tick counters kept in the game object (and two globals).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    /// Game time, game `+0x16DC` (starts at `GetTickCount()` when a week is set up; wraps as `u32`).
    pub time: u32,
    /// Game time at the start of the week, game `+0x944`.
    pub week_start: u32,
    /// Week length, game `+0x86E4` (720 000).
    pub week_length: u32,
    /// Game speed, byte game `+0x16D8`: the clock and many per-tick counters advance by this much per tick.
    pub speed: u8,
    /// Tick counter, byte game `+0x504` (wraps).
    pub tick: u8,
    /// End-of-week flag, game `+0x16E8`: while set, `Game_tick` does nothing (the weekly turn runs elsewhere).
    pub end_of_week: bool,
    /// Game `+0x14E4`: while non-zero `Game_tick` does nothing. Writers (run 47 V, field uses): 0 in `Game_ctor`;
    /// `Game_toggle_pause` 0x46AF90 (the pause key); 0x602724 (FUN_00602560); `App_draw_frame` 0x729D2C sets it
    /// around `Palette_load_game` and clears it after (0x729D55). So it is the pause flag.
    pub frozen: bool,
    /// Game `+0x86F8`: the "slow" half of the tick (people, hoods, effects …) runs only when this was set;
    /// it toggles every tick, so that half runs every second tick.
    pub slow_phase: bool,
    /// Global 0x90286C: incremented every 256 ticks.
    pub tick_counter: u32,
    /// Global 0x902710 (`g_tick_random`): the random number drawn every 256 ticks.
    pub tick_random: i32,
}

/// What the rest of a tick has to run, as decided at its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickPlan {
    /// The slow half (game lists `+0xC4 … +0x2EC4`, the gangs', police's, FBI's and mayor's slot `+0x4C`).
    pub slow: bool,
    /// The tick byte at the start of the tick (some objects use it, e.g. the `+0x2A8` list).
    pub tick: u8,
}

impl Clock {
    /// The state after the game constructor 0x650EE0 (new game or load): tick byte 0 and slow flag 0 (neither is
    /// saved), so the first tick draws the 256-tick random number and runs only the fast half.
    pub fn new(time: u32, week_start: u32, week_length: u32, speed: u8) -> Clock {
        Clock {
            time,
            week_start,
            week_length,
            speed,
            tick: 0,
            end_of_week: false,
            frozen: false,
            slow_phase: false,
            tick_counter: 0,
            tick_random: 0,
        }
    }

    /// Start of `Game_tick` (single player: `Game_tick_gate` 0x672EF0 always returns 1). Returns `None` when the
    /// tick does nothing (end of week or frozen). Draws one random number when the tick byte is 0, before any
    /// object is updated.
    pub fn begin(&mut self, rng: &mut GameRng) -> Option<TickPlan> {
        if self.frozen || self.end_of_week {
            return None;
        }
        if self.tick == 0 {
            self.tick_counter = self.tick_counter.wrapping_add(1);
            self.tick_random = rng.next();
        }
        let slow = self.slow_phase;
        Some(TickPlan { slow, tick: self.tick })
    }

    /// `Week_end` 0x65FA00 step 1 (`docs/systems/weekly_turn_C.md`: `+0x86F8` = 0, after the week counter
    /// `+0x2594` += 1): the slow-phase flag of `Game_tick`. The flag is not saved, and a played week leaves it
    /// **set**: the week's 23,999 ran ticks flip it an odd number of times (the 24,000th call does nothing), so the
    /// week end has to clear it; without that, a second week's first tick takes the slow half where the original's
    /// takes the fast half, and the two programs' slow / fast halves run on opposite ticks all week (the ticked
    /// loop's week-2 divergence).
    pub fn week_end(&mut self) {
        self.slow_phase = false;
    }

    /// End of `Game_tick` (0x664CDF..0x664D40): flips the slow-phase flag, sets the end-of-week flag when less than
    /// 60 time units of the week remain, advances the clock by `speed * 30` and the tick byte by one.
    pub fn end(&mut self) {
        self.end_with_rollover(false);
    }

    fn end_with_rollover(&mut self, fix_gt2: bool) {
        self.slow_phase = !self.slow_phase;
        // 0x664D03 skips the deadline check when the unsigned clock is
        // below its start. GT2 keeps elapsed time across a single wrap.
        let elapsed = self.time.wrapping_sub(self.week_start);
        let advanced = if fix_gt2 { elapsed != 0 } else { self.time > self.week_start };
        if advanced && elapsed >= self.week_length.wrapping_sub(60) {
            self.end_of_week = true;
        }
        self.time = self.time.wrapping_add(u32::from(self.speed) * TIME_PER_TICK_AND_SPEED);
        self.tick = self.tick.wrapping_add(1);
    }
}

/// Objects of the game list `+0x2A8` (save chunk 20; empty in every shipped file) get their slot `+0x10` call
/// only on the slow ticks where this holds (`Game_tick` 0x66471A): every 16th slow tick, staggered by `+0x20`.
pub fn list_2a8_due(tick: u8, f20: u32) -> bool {
    (u32::from(tick >> 1).wrapping_add(f20)) & 0xF == 0
}

/// Actor (type 0x0F) slot `+0x4C` (0x5A40A0): the byte counter `+0x44` goes up by one; every 64th call the actor's
/// slots `+0x48` and `+0x58` run (returns true then).
pub fn actor_counter_step(counter: &mut u8) -> bool {
    *counter = counter.wrapping_add(1);
    *counter & 0x3F == 0
}

/// Civilian tick (0x5D26C0), first part: the animation frames `+0x0E` / `+0x10` are reset to 0 / 4 when one of
/// them has reached the frame count of the person's animation (`+0x59`, table game `+0x858`).
pub fn civilian_wrap_frames(frame_e: &mut u8, frame_10: &mut u8, count: u8) {
    if count <= *frame_e {
        *frame_e = 0;
        *frame_10 = 4;
    }
    if count <= *frame_10 {
        *frame_e = 0;
        *frame_10 = 4;
    }
}

/// Civilian tick (0x5D26C0): the periodic check `0x5D8160` (only while game `+0x16F0` is set) runs when this holds.
pub fn civilian_periodic_due(f44: u8) -> bool {
    f44.wrapping_add(4) & 0xF == 0
}

/// Flicker bits of a train (type 0x09, 0x52B8C0 while moving) and of its carriages (type 0x0A, 0x725DB0) —
/// bit 0 is a one-pixel shake: the street draw 0x5C8F80 moves a train / carriage down by `+0x54` bit 0 (0x5C9199 /
/// 0x5C91E4; up when flipped), so "spark" is only the historic name (run 49 f):
/// bit 7 of `+0x54` set → cleared (no random number); else bit 7 = bit 0 of `rand()`, then bit 0 =
/// `rand() % 8 == 0`. So a flickering object draws two random numbers every second call.
pub fn spark_flicker(flags: u32, rng: &mut GameRng) -> u32 {
    if flags & 0x80 != 0 {
        return flags & !0x80;
    }
    let r = rng.next() as u32;
    let flags = (flags & !0x80) | ((r << 7) & 0x80);
    if rng.next() & 7 != 0 { flags & !1 } else { flags | 1 }
}

/// Train carriage (type 0x0A) slot `+0x38` (0x725DB0, **verified**): frame `+0x0F` + 1 modulo the frame count
/// (u8 arithmetic), then [`spark_flicker`]. Called by the train's move code only while the train moves.
pub fn carriage_tick(frame: &mut u8, flags: &mut u32, frame_count: u8, rng: &mut GameRng) {
    *frame = frame.wrapping_add(1) % frame_count;
    *flags = spark_flicker(*flags, rng);
}

/// Trucks (0x0C) / cars (0x0D) slot `+0x38` (0x606050 / 0x5FA320, **verified**) after the common vehicle tick
/// 0x611300 (docs/systems/vehicles.md). Facing `+0x0E` = (`+0x4A` + signed `+0x4B`) modulo the number of directions
/// (first byte of the model template `+0x120`); `+0x10` = `+0x0E` + count / 2 (the opposite direction), minus count
/// once if that is ≥ count — computed in a byte, so it wraps at 256 when count > 170 (count 250, facing 200 gives 69;
/// harmless with the real counts of 1–16). Type 0x0D also clears `+0x0F`. A count of 0 would hang the original
/// (endless loop); here it panics.
pub fn vehicle_frames(base: u8, offset: i8, count: u8) -> (u8, u8) {
    assert!(count != 0, "frame count 0 hangs the original");
    let n = i32::from(count);
    let mut v = i32::from(base) + i32::from(offset);
    while v < 0 {
        v += n;
    }
    while n <= v {
        v -= n;
    }
    let mut e = v as u8;
    if count <= e {
        e -= count;
    }
    let mut f = (count >> 1).wrapping_add(e);
    if count <= f {
        f -= count;
    }
    (e, f)
}

/// One-shot effect step, shared by the type-7 effects of game list `+0x164` (0x43E230) and the 0x30-byte effect
/// entities of game list `+0x84` (0x51DAB0) — both **verified**: frame `+0x0F` + 1 (u8, wraps); when it reaches the
/// frame count the effect is finished and the frame stays at count − 1. Returns true when finished. (0x43E230 then
/// sets `+0x18` and the object is removed on the next slow tick; 0x51DAB0 unlinks it from the map at once and
/// `Game_tick` deletes it.)
pub fn effect_step(frame: &mut u8, count: u8) -> bool {
    let f = frame.wrapping_add(1);
    *frame = f;
    if count <= f {
        *frame = count.wrapping_sub(1);
        return true;
    }
    false
}

/// The birds of game list `+0xC4` ("Junction" in save_objects.md) and their two "Marker" parts:
/// `Bird_wobble` 0x624020 (**verified**), the first step of their slow-tick slot `+0x30`. Frame `+0x0F` +=
/// speed (u8), modulo the frame count once it reaches it; wobble `+0x1C` += speed × `+0x20`; then
/// `if rand() % 16 != 0 { +0x20 = rand() % 3 - 1 }` (one or two random numbers); finally `+0x20` = 1 when the
/// wobble is below −10, −1 when above 10.
pub fn bird_wobble(frame: &mut u8, wobble: &mut i32, wobble_v: &mut i32, count: u8, speed: u8, rng: &mut GameRng) {
    let f = frame.wrapping_add(speed);
    *frame = if count <= f { f % count } else { f };
    let w = i32::from(speed).wrapping_mul(*wobble_v).wrapping_add(*wobble);
    *wobble = w;
    if rng.next() & 0xF != 0 {
        *wobble_v = rng.next() % 3 - 1;
    }
    if w < -10 {
        *wobble_v = 1;
    }
    if 10 < w {
        *wobble_v = -1;
    }
}

/// The 0x1C-byte objects of game list `+0x184` (`SoundBurst_tick` 0x6725A0, **verified**): a timed sequence of
/// positional sounds: the gunfight noise of a squad fighting its way into a building. Run 50 a, raw xref scan: the
/// ctor 0x672540 has one caller (through its thunk 0x40654B), 0x6669A4 in `Squad_enter` 0x665A90 (ported:
/// [`squad_enter::enter`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoundBurst {
    /// `+0x00`: finished; `Game_tick` then unlinks and frees the object.
    pub done: bool,
    /// `+0x04`: sounds of phase 1 left.
    pub count: i32,
    /// `+0x08`: 0 = lead-in, 1 = burst, other = idle (only the timer runs).
    pub phase: i32,
    /// `+0x0C`.
    pub timer: i32,
    /// `+0x10`: the phase ends when `timer` exceeds this.
    pub period: i32,
    /// `+0x14`, `+0x18`: where the sound plays.
    pub x: i32,
    pub y: i32,
}

impl SoundBurst {
    /// One tick. Returns the sound kind passed to the sound player (`0x6ABCA0` on global 0x7C0040), if any:
    /// 3 every 8th tick of the lead-in, 4 or 5 every 8th tick of the burst.
    pub fn tick(&mut self, rng: &mut GameRng) -> Option<u8> {
        if self.done {
            return None;
        }
        let mut sound = None;
        match self.phase {
            0 => {
                if self.timer & 7 == 0 {
                    sound = Some(3);
                }
                if self.period < self.timer {
                    self.phase = 1;
                    self.timer = 0;
                    self.period = 8;
                }
            }
            1 => {
                let t = self.timer;
                if t & 7 == 0 {
                    sound = Some(if rng.next() & 1 != 0 { 4 } else { 5 });
                    self.count -= 1;
                    if self.count <= 0 {
                        self.done = true;
                    }
                }
                if self.period < t {
                    self.phase = 0;
                    self.timer = 0;
                    self.period = (rng.next() & 3) * 8 + 8;
                }
            }
            _ => {}
        }
        self.timer += 1;
        sound
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(time: u32, week_start: u32, speed: u8, tick: u8, slow: bool) -> Clock {
        Clock { tick, slow_phase: slow, tick_counter: 5, ..Clock::new(time, week_start, 720_000, speed) }
    }

    fn run(c: &mut Clock, rng: &mut GameRng) -> Option<TickPlan> {
        let plan = c.begin(rng);
        if plan.is_some() {
            c.end();
        }
        plan
    }

    /// Golden values: the original `Game_tick` 0x663EF0 run in the emulator (EmuCall oracle) on a fabricated game
    /// object with empty lists (the four per-gang / police / FBI / gang-statistics calls stubbed).
    #[test]
    fn game_tick_clock_matches_the_original() {
        // tick byte 0: one random number; 1 time unit short of the end-of-week threshold
        let mut rng = GameRng::new(12345);
        let mut c = clock(0xB002B, 1000, 2, 0, false);
        assert_eq!(run(&mut c, &mut rng), Some(TickPlan { slow: false, tick: 0 }));
        assert_eq!((c.time, c.tick, c.slow_phase, c.end_of_week), (720_999, 1, true, false));
        assert_eq!((c.tick_counter, c.tick_random, rng.seed as i32), (6, 7584, -1_650_445_800));

        // exactly at the threshold: flag set; speed 0 keeps the time; tick byte 255 wraps without a draw
        let mut rng = GameRng::new(12345);
        let mut c = clock(0xB002C, 1000, 0, 255, true);
        assert_eq!(run(&mut c, &mut rng), Some(TickPlan { slow: true, tick: 255 }));
        assert_eq!((c.time, c.tick, c.slow_phase, c.end_of_week), (720_940, 0, false, true));
        assert_eq!((c.tick_counter, rng.seed), (5, 12345));

        // time below the week start (unsigned): never end of week
        let mut rng = GameRng::new(12345);
        let mut c = clock(0x10, 0xFFFF_FF00, 5, 7, true);
        run(&mut c, &mut rng);
        assert_eq!((c.time, c.tick, c.slow_phase, c.end_of_week), (166, 8, false, false));

        // end-of-week flag already set: nothing happens
        let mut rng = GameRng::new(12345);
        let mut c = clock(0xB002C, 1000, 1, 0, false);
        c.end_of_week = true;
        assert_eq!(run(&mut c, &mut rng), None);
        assert_eq!((c.time, c.tick, c.slow_phase, rng.seed), (720_940, 0, false, 12345));
    }

    /// `Week_end` 0x65FA00 step 1: `+0x86F8` = 0. A week's 23,999 ran ticks (the flag is set by the 23,999th, the
    /// 24,000th call is a no-op) leave it at 1; without the reset week 2's first tick takes the slow half where the
    /// original takes the fast half (measured: the ticked loop's week-2 divergence).
    #[test]
    fn week_end_clears_the_slow_phase() {
        let mut rng = GameRng::new(12345);
        let mut c = Clock::new(1000, 1000, 720_000, 1);
        let mut ran = 0;
        for _ in 0..23_999 {
            if run(&mut c, &mut rng).is_some() {
                ran += 1;
            }
        }
        assert_eq!(ran, 23_999);
        assert!(c.end_of_week);
        assert!(c.slow_phase, "an odd number of ticks leaves +0x86F8 = 1");
        c.week_end();
        assert!(!c.slow_phase);
        // the week-end box (`WeekEndDialog_update` 0x43DE20, `Session::close_week_box`) clears the flag too
        c.end_of_week = false;
        let plan = c.begin(&mut rng).expect("week 2's first tick runs");
        assert!(!plan.slow, "week 2's first tick must take the fast half");
    }

    /// Golden values: 0x725DB0 in the emulator (frame count 7).
    #[test]
    fn carriage_matches_the_original() {
        let cases: [(u8, u32, u32, u8, u32, u32); 4] = [
            // frame, flags, seed -> frame, flags, seed
            (5, 0x80, 12345, 6, 0, 12345),
            (5, 0, 12345, 6, 0, 1_255_958_651),
            (6, 1, 999, 0, 0, 1_981_909_401),
            (2, 0xFFFF_FF00, 0x7FFF_FFFF, 3, 0xFFFF_FF80, (-198_498_703i32) as u32),
        ];
        for (frame, flags, seed, frame2, flags2, seed2) in cases {
            let mut rng = GameRng::new(seed);
            let (mut f, mut fl) = (frame, flags);
            carriage_tick(&mut f, &mut fl, 7, &mut rng);
            assert_eq!((f, fl, rng.seed), (frame2, flags2, seed2), "case {frame} {flags:#x} {seed}");
        }
    }

    /// Golden values: 0x606050 / 0x5FA320 in the emulator (0x611300 stubbed).
    #[test]
    fn vehicle_frames_match_the_original() {
        assert_eq!(vehicle_frames(3, -5, 8), (6, 2));
        assert_eq!(vehicle_frames(200, 100, 5), (0, 2));
        assert_eq!(vehicle_frames(150, 0, 200), (150, 50));
        assert_eq!(vehicle_frames(200, 0, 250), (200, 69));
        assert_eq!(vehicle_frames(255, -128, 7), (1, 4));
    }

    /// Golden values: 0x43E230 (count 7) and 0x51DAB0 (count 5) in the emulator.
    #[test]
    fn effects_match_the_original() {
        for (frame, count, frame2, done) in [(3u8, 7u8, 4u8, false), (6, 7, 6, true), (0xFF, 7, 0, false), (2, 5, 3, false), (4, 5, 4, true)] {
            let mut f = frame;
            assert_eq!(effect_step(&mut f, count), done);
            assert_eq!(f, frame2);
        }
    }

    /// Golden values: 0x6725A0 in the emulator (the sound call 0x6ABCA0 stubbed).
    #[test]
    fn sound_burst_matches_the_original() {
        let sb = |done, count, phase, timer, period| SoundBurst { done, count, phase, timer, period, x: 0, y: 0 };
        // (before, seed) -> (after, seed after, sound)
        let cases = [
            (sb(false, 3, 0, 8, 20), 12345, sb(false, 3, 0, 9, 20), 12345, Some(3)),
            (sb(false, 3, 0, 0x15, 20), 12345, sb(false, 3, 1, 1, 8), 12345, None),
            (sb(false, 1, 1, 0x10, 8), 12345, sb(true, 0, 0, 1, 8), 1_255_958_651, Some(5)),
            (sb(false, 2, 1, 3, 8), 12345, sb(false, 2, 1, 4, 8), 12345, None),
            (sb(false, 2, 1, 8, 0x10), 42, sb(false, 1, 1, 9, 0x10), 11_519_557, Some(4)),
            (sb(false, 2, 2, 8, 0x10), 42, sb(false, 2, 2, 9, 0x10), 42, None),
            (sb(true, 2, 1, 8, 0x10), 42, sb(true, 2, 1, 8, 0x10), 42, None),
        ];
        for (i, (before, seed, after, seed2, sound)) in cases.into_iter().enumerate() {
            let mut rng = GameRng::new(seed);
            let mut s = before;
            let played = s.tick(&mut rng);
            assert_eq!((s, rng.seed, played), (after, seed2, sound), "case {i}");
        }
    }

    /// Golden values: 0x624020 in the emulator (frame count 7).
    #[test]
    fn bird_wobble_matches_the_original() {
        // (speed, frame, wobble, v, seed) -> (frame, wobble, v, seed)
        let cases: [(u8, u8, i32, i32, u32, u8, i32, i32, i32); 5] = [
            (1, 3, 0, 1, 12345, 4, 1, 1, -1_650_445_800),
            (3, 5, 9, 1, 42, 1, 12, -1, 26_255_348),
            (2, 6, -11, -1, 999, 1, -13, 1, 1_981_909_401),
            (2, 6, -11, -1, 0, 1, -13, 1, 505_908_858),
            (1, 0, 0, 0, 3, 1, 0, 0, 3_173_050),
        ];
        for (speed, frame, wobble, v, seed, frame2, wobble2, v2, seed2) in cases {
            let mut rng = GameRng::new(seed);
            let (mut f, mut w, mut vv) = (frame, wobble, v);
            bird_wobble(&mut f, &mut w, &mut vv, 7, speed, &mut rng);
            assert_eq!((f, w, vv, rng.seed as i32), (frame2, wobble2, v2, seed2), "seed {seed}");
        }
    }

    #[test]
    fn small_rules() {
        assert!(list_2a8_due(0, 0) && list_2a8_due(2, 15) && !list_2a8_due(1, 1) && list_2a8_due(1, 16));
        let mut c = 62u8;
        assert!(!actor_counter_step(&mut c));
        assert!(actor_counter_step(&mut c));
        assert_eq!(c, 64);
        let (mut e, mut f) = (3u8, 9u8);
        civilian_wrap_frames(&mut e, &mut f, 8);
        assert_eq!((e, f), (0, 4));
        assert!(civilian_periodic_due(12) && !civilian_periodic_due(0));
    }
}
