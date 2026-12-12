// SPDX-License-Identifier: GPL-3.0-or-later
//! The launch block 0x902910 as the organiser reads it after the start (docs/systems/new_game.md "Launch block
//! after the start", run 34 AD): the Quit panel's Restart (`Game_load_dispatch` 0x7047D0) and New City (0x7045F0)
//! and the Load panel's corrupt-save fallback (`Organiser_load_game` 0x703BC0) start again from it.
//!
//! The front end fills it (`FrontEnd_frame` 0x63BD00 copies 0x61 dwords): mode, `+0x04` the 10 set-up dwords,
//! `+0x2C` (0x90293C) a file, `+0x30` (0x902940) a text, `+0x34 + 0x54 g` the player records. Load Scenario
//! (0x63C090 page 7) sets `+0x2C` = "Scenarios\<file>" and `+0x30` = the entry's description of
//! `Data\Scenario.txt`; Load Tutorial `+0x2C` = "Tutorials\<file>", `+0x30` its description. The loaders then
//! rewrite it:
//! - `Game_load` 0x450F80 (scenarios): launch `+0x04` = game `+0x25A8` (the file's chunk 25), game `+0x86D8` = a
//!   copy of launch `+0x30` (the "objective text"), `+0x86DC` = a copy of `+0x2C` (each only when set);
//! - `Game_load_saved` 0x657D90 (saved games, tutorials, the organiser's Load), on success: launch `+0x34..` = the
//!   four gangs' records (0x65D200), `+0x04` = game `+0x25A8`, `+0x30` / `+0x2C` freed and set to copies of game
//!   `+0x86D8` / `+0x86DC` (chunk 25's objective text and next file; `None` in a normal save). The tutorial launch
//!   (`App_start_game` 0x72BA90 mode 6) keeps record 0 across the load.
//!
//! `Launch_record_from_gang` 0x65D200(gang, record) (run 34 AF, disassembly: EBX = the gang object of game
//! `+0x1FC + 4 g`, EBP = the record 0x902944 + 0x54 g): first name vt +0x70(0xF) -> `+0x21`, nickname vt +0x12C ->
//! `+0x3D`, surname vt +0x74(0xF) -> `+0x2F`, `Gang_display_slot` 0x6DDEE0 -> colour `+0x20`, `+0x00` = (`+0x00` &
//! 0x80) | (gang `+0x28` & 1) (sex), `+0x01` = gang `+0x28` >> 1 & 0xF (name group), `+0x02` / `+0x03` / `+0x05` =
//! gang bytes `+0x3C` / `+0x3D` / `+0x70` (the name-pool indices, which `Gang_apply_leader` 0x669210 clears
//! anyway), `+0x0C` bits 0..14 = gang `+0x24` bits 0..14 (the face). The record's other bytes (the front end's
//! face counters) stay. So after a saved-game load, New City / Restart / the corrupt-save fallback build the new
//! city with the loaded game's gang-0 leader ([`leader_from_gang`]).

use crate::session::Session;
use crate::setup::{Leader, Setup};
use formats::GameDir;

/// The launch block fields the organiser reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchBlock {
    /// `+0x2C` (0x90293C).
    pub file: Option<String>,
    /// `+0x30` (0x902940).
    pub text: Option<String>,
    /// `+0x04`: the 10 set-up dwords (game `+0x25A8`).
    pub g25a8: [u32; 10],
    /// Player record 0 (`+0x34`; the single-player front end fills only this one).
    pub leader: Leader,
}

impl Default for LaunchBlock {
    fn default() -> Self {
        LaunchBlock { file: None, text: None, g25a8: Setup::default().to_g25a8(), leader: Leader::default() }
    }
}

/// A NUL-terminated string of chunk 25 / the launch block as text.
fn text(b: &[u8]) -> String {
    b.iter().take_while(|&&c| c != 0).map(|&c| char::from(c)).collect()
}

/// A text as the game keeps it (with its NUL, as chunk 25 of the tutorials holds it).
fn bytes(s: &str) -> Vec<u8> {
    let mut v: Vec<u8> = s.chars().map(|c| if (c as u32) < 256 { c as u8 } else { b'?' }).collect();
    v.push(0);
    v
}

/// 0x65D200 for gang slot `g` of `w` into a copy of `prev` (the record's bytes it does not write stay).
pub fn leader_from_gang(w: &sim::world::World, g: usize, prev: &Leader) -> Leader {
    let mut l = prev.clone();
    let Some(slot) = w.gangs.get(g) else { return l };
    let sim::world::ObjData::Gang(gd) = &w.obj(slot.boss).data else { return l };
    l.first = text(&gd.first_name);
    l.nick = text(&gd.nick_name);
    l.last = text(&gd.second_name);
    l.colour = w.values.g_214[w.gang_slot_index(usize::from(gd.gang_index))];
    let a = &gd.base.base.base.base;
    if let Some((sex, group)) = sim::new_game::sex_and_group(w.layout, a) {
        l.female = sex != 0;
        l.name_group = group;
    }
    // `+0x24` bits 0..14 from the saved form's bytes 0..=4 (the inverse of `sim::new_game::apply_leader`)
    let b = &a.bits_24.0;
    if b.len() >= 5 {
        l.face_bits = u32::from(b[0] & 0x3F) | u32::from(b[1] & 3) << 6 | u32::from(b[2] & 7) << 8 | u32::from(b[3] & 1) << 11 | u32::from(b[4] & 7) << 12;
    }
    l
}

impl LaunchBlock {
    /// What `Game_load_saved` 0x657D90 leaves in the block after a successful load of `s`: record 0 from gang 0
    /// (0x65D200, [`leader_from_gang`]; `prev` the record before the load).
    pub fn after_saved_load(s: &Session, prev: Leader) -> LaunchBlock {
        let leader = if s.world.layout == formats::save::header::Layout::Scenario { prev } else { leader_from_gang(&s.world, 0, &prev) };
        LaunchBlock::after_saved_load_keep(s, leader)
    }

    /// The block after a load with record 0 as given (the tutorial launch: `App_start_game` 0x72BA90 mode 6 keeps
    /// record 0 across `Game_load_saved`).
    pub fn after_saved_load_keep(s: &Session, leader: Leader) -> LaunchBlock {
        let st = &s.world.game.settings;
        LaunchBlock { file: st.next_scenario.as_deref().map(text), text: st.objective.as_deref().map(text), g25a8: st.g_25a8, leader }
    }
}

impl Setup {
    /// The set-up of the 10 dwords of game `+0x25A8` / launch `+0x04` (the inverse of [`Setup::to_g25a8`]).
    pub fn from_g25a8(v: &[u32; 10]) -> Setup {
        Setup {
            objective: v[0] as u8,
            territory: v[1] as i32,
            wealth: v[2] as i32,
            power: v[3] as i32,
            res: v[4] as i32,
            economy: v[5] as u8,
            opponents: (v[5] >> 8) as u8,
            money: v[6] as i32,
            hoods: v[7] as i32,
            businesses: v[8] as i32,
        }
    }
}

impl Session {
    /// App_start_game calls Game_reset_clock (0x5C3C50) before and after its loading
    /// delay (0x72C224, 0x72C362). The second sample replaces both timestamps.
    pub(crate) fn launch_time(now: fn() -> u32) -> u32 {
        let _ = now();
        now()
    }

    /// Modes 3, 4 and 6 share the same handoff. Keep it outside Session::load so
    /// in-game loads and headless replays can start at the file's own clock.
    pub(crate) fn finish_file_launch(&mut self, clock: Option<fn() -> u32>) {
        self.clock = clock;
        if let Some(now) = clock {
            let t = Self::launch_time(now);
            self.tick.clock.time = t;
            self.tick.clock.week_start = t;
            self.world.game.city.g_16dc = t;
            self.world.game.city.g_944 = t;
        }
    }

    /// A scenario launch (`App_start_game` 0x72BA90 mode 4, single player) with the menu's leader record:
    /// `Game_load` 0x450F80 of the scenario, then `Launch_apply_leaders` 0x669190 puts `leader` at the head of
    /// gang 0 (`sim::new_game::start_scenario`). `name` is a title of `Data\Scenario.txt` (any case) or a file
    /// ([`crate::session::find_save`]). For a title the launch block holds "Scenarios\<file>" and the entry's
    /// description, which the loader copies to game `+0x86D8` (the objective text: the objectives window, New City
    /// back to the Scenarios page, Restart loads the scenario again) and `+0x86DC`.
    pub fn new_game_with(g: &GameDir, name: &str, leader: &Leader) -> Result<Session, String> {
        let entry = formats::tables::Tables::load(g).ok().and_then(|t| t.scenarios.iter().find(|e| e.title.eq_ignore_ascii_case(name)).cloned());
        let file = entry.as_ref().map_or_else(|| name.to_string(), |e| e.file.clone());
        let mut s = Session::load(g, &file)?;
        if s.world.layout != formats::save::header::Layout::Scenario {
            return Err(format!("{}: not a scenario file", s.source.display()));
        }
        let launch_file = entry.as_ref().map(|e| format!("Scenarios\\{}", e.file));
        let launch_text = entry.as_ref().map(|e| e.description.clone());
        // Game_load: game +0x86D8 / +0x86DC = copies of launch +0x30 / +0x2C (each only when set)
        if let Some(t) = &launch_text {
            s.world.game.settings.objective = Some(bytes(t));
        }
        if let Some(f) = &launch_file {
            s.world.game.settings.next_scenario = Some(bytes(f));
        }
        // The informer draws (0x444940) run in `App_start_game` on the main thread, so they take the main thread's C
        // runtime generator (crate::crt::with_main: the last portrait the front end built reseeded it, 0x53D690 /
        // 0x53DB80 / 0x53E090 `srand`, e.g. the Change Details face; the menu's music pick draws from it too). Run 50
        // f5: the CRT state is per thread (`__getptd()`), and the ticks run on the sim thread `App_start_game` starts
        // after the load (`_beginthreadex`, thread 0x729D90, docs/systems/main_loop.md), whose generator starts at 1:
        // `World::crt` keeps 1 (run 35 D2 had the informer draws advance it, one state for both).
        crate::crt::with_main(|crt| sim::new_game::start_scenario(&mut s.world, &[Some(leader.details())], crt));
        // the start changed the World's street tiles (the gangs' vehicles' stop marks and the retired free vehicles'
        // cleared ones): the session's tick map, built by the load, is rebuilt from the World so the next save's
        // `sync_tick_map` does not write the load-time flags back
        s.tick.map = sim::map::Map::from_world(&s.world);
        // the scenario file's territory edge planes stay as loaded until the first week end (see
        // `Session::file_planes`; measured: the original's start calls neither 0x5C3C80 nor 0x5FD8A0)
        s.file_planes = true;
        // the first organiser opening also keeps the gangs' milestone bits `+0x4EC` (the emulated start runs no
        // `Organiser_open`; docs/newgame-compare.md 7c)
        s.file_milestones = true;
        s.world.crt = sim::rng::CrtRng::default();
        s.launch = LaunchBlock { file: launch_file, text: launch_text, g25a8: s.world.game.settings.g_25a8, leader: leader.clone() };
        s.launch_leader = Some(leader.details());
        Ok(s)
    }

    /// A tutorial launch (mode 6) with the menu's leader record: [`Session::new_tutorial_with`], the launch block
    /// as `Game_load_saved` leaves it (file = the tutorial's next scenario, text = its objective) with record 0 kept.
    pub fn start_tutorial(g: &GameDir, file: &str, leader: &Leader) -> Result<Session, String> {
        let mut s = Session::new_tutorial_with(g, file, leader.details())?;
        s.launch = LaunchBlock::after_saved_load_keep(&s, leader.clone());
        Ok(s)
    }

    /// A new city in place (0x7045F0 / `Game_load_dispatch` 0x7047D0 without an objective text, the corrupt-save
    /// fallback of 0x703BC0): `Net_lobby_setup` 0x46B7C0 and `Game_new_city` 0x654C50 from the launch block's
    /// set-up and record 0, the game generator at `seed` (0x7047D0: `srand(game +0x86D4)`, the start seed of the
    /// current game; 0x7045F0 / 0x703BC0: no reseed, the generator as it stands). Game `+0x86D4` is written only by
    /// the start (0x46A940) and the loaders, so it keeps the current game's value.
    pub fn new_city_in_place(&self, g: &GameDir, seed: u32) -> Result<Session, String> {
        let l = &self.launch;
        // Fan (run 81 f): the gangs keep their own difficulties (`sim::gang_difficulty`; empty in the Legacy edition)
        let mut ns = Session::build_city(
            g, &Setup::from_g25a8(&l.g25a8), &l.leader, seed, &self.world.gang_difficulty,
            sim::map_size::MapSize::ORIGINAL, sim::gang_slots::ORIGINAL_GANGS, self.clock, Some(self),
        )?;
        ns.world.game.city.g_86d4 = self.world.game.city.g_86d4;
        ns.launch = l.clone();
        ns.launch_leader = self.launch_leader.clone();
        // nothing reseeds the C runtime generator
        ns.world.crt = self.world.crt.clone();
        Ok(ns)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_round_trip() {
        let s = Setup { objective: 2, territory: 300, wealth: 250_000, power: 40, res: 800, economy: 2, opponents: 3, money: 9000, hoods: 8, businesses: 4 };
        assert_eq!(Setup::from_g25a8(&s.to_g25a8()), s);
    }

    /// Load Scenario with the menu's leader (0x669190 with record 0) and the launch strings: the boss of gang 0
    /// is the menu's leader, the objective text is the entry's description, the next file "Scenarios\Scene1.dat".
    #[test]
    fn scenario_launch_applies_the_leader() {
        let Ok(g) = GameDir::locate(&["--game-dir".into(), concat!(env!("CARGO_MANIFEST_DIR"), "/../../re/original").into()]) else { return };
        let Some(entry) = formats::tables::Tables::load(&g).ok().and_then(|t| t.scenarios.first().cloned()) else { return };
        let leader = Leader { first: "Vito".into(), last: "Rizzo".into(), nick: "Knuckles".into(), ..Leader::default() };
        let s = Session::new_game_with(&g, &entry.title, &leader).expect("scenario");
        let boss = sim::week::gang_data(&s.world, 0);
        assert!(boss.first_name.starts_with(b"Vito\0"));
        assert!(boss.second_name.starts_with(b"Rizzo\0"));
        assert!(boss.nick_name.starts_with(b"Knuckles\0"));
        let st = &s.world.game.settings;
        assert_eq!(st.objective.as_deref().map(text), Some(entry.description.clone()));
        assert_eq!(st.next_scenario.as_deref().map(text), Some(format!("Scenarios\\{}", entry.file)));
        assert_eq!(s.launch.file.as_deref(), Some(format!("Scenarios\\{}", entry.file).as_str()));
        assert_eq!(s.launch.leader.first, "Vito");
        // one CRT draw per informer (0x444940) on the main thread; the sim thread's generator starts at 1 (run 50 f5)
        let mut crt = sim::rng::CrtRng::default();
        let levels: Vec<u8> = (0..s.world.lists.t24.len()).map(|_| (crt.next() % 3 + 1) as u8).collect();
        let got: Vec<u8> = s.world.lists.t24.iter().map(|&id| match &s.world.obj(id).data {
            sim::world::ObjData::T24(t) => (t.f_90 >> 16) as u8,
            _ => 0,
        }).collect();
        assert_eq!(got, levels);
        assert_eq!(s.world.crt, sim::rng::CrtRng::default());
        // the default-leader start (`--new`) keeps the install's default leader
        let d = Session::new_game(&g, &entry.title).expect("scenario");
        assert!(sim::week::gang_data(&d.world, 0).first_name.starts_with(format!("{}\0", formats::tables::exe::ExeTexts::install().leader_first).as_bytes()));
    }

    /// The four tutorial save files contain two two-chapter lessons. Keep the objective text and follow-up scenario
    /// from chunk 25, and make sure the tutorial flag can stop each file's starting week (0x65FA00).
    #[test]
    fn four_tutorial_chapters_keep_objective_and_week_end_trigger() {
        let Ok(g) = GameDir::locate(&["--game-dir".into(), concat!(env!("CARGO_MANIFEST_DIR"), "/../../re/original").into()]) else { return };
        let lessons = [(1, 1, 1), (2, 1, 1), (3, 2, 2), (4, 2, 2)];
        let mut objectives = Vec::new();
        for (chapter, next_chapter, week) in lessons {
            let file = format!("Tutorial{chapter}.dat");
            let next = format!("Scenarios\\Scene{next_chapter}.dat");
            let s = Session::start_tutorial(&g, &file, &Leader::default()).expect(&file);
            let settings = &s.world.game.settings;
            assert!(s.world.tutorial, "{file}: Game +0x2EC2");
            assert_eq!(settings.g_25a8[0], 0, "{file}: objective type");
            let objective = settings.objective.as_deref().expect(&file);
            assert!(!objective.is_empty(), "{file}: objective message");
            assert_eq!(text(settings.next_scenario.as_deref().expect(&file)), next, "{file}: next scenario");
            assert_eq!(s.shown_week(), week as u32, "{file}: starting week");
            assert!(sim::game_end::early_stop(week, s.world.tutorial), "{file}: week-end trigger");
            assert!(!sim::game_end::early_stop(week, false), "{file}: flag clear");
            assert_eq!(s.launch.file.as_deref(), Some(next.as_str()), "{file}: restart target");
            objectives.push(objective.to_vec());
        }
        assert_eq!(objectives[0], objectives[1], "chapters 1/2 share their objective");
        assert_eq!(objectives[2], objectives[3], "chapters 3/4 share their objective");
        assert_ne!(objectives[0], objectives[2], "the two lessons have different objectives");
    }

    /// 0x65D200 after a saved-game load: record 0 is gang 0's leader (names, sex, name group, face bits 0..14,
    /// display colour); applying it to a gang (0x669210) gives the same names and face back; the front end's face
    /// counters of the old record stay.
    #[test]
    fn saved_load_rebuilds_record_zero_from_gang_zero() {
        let Ok(g) = GameDir::locate(&["--game-dir".into(), concat!(env!("CARGO_MANIFEST_DIR"), "/../../re/original").into()]) else { return };
        let Some(s) = crate::testdata::session(&g, "Week 25.011") else { return };
        let gd = sim::week::gang_data(&s.world, 0);
        let l = &s.launch.leader;
        assert_eq!(l.first, text(&gd.first_name));
        assert_eq!(l.nick, text(&gd.nick_name));
        assert_eq!(l.last, text(&gd.second_name));
        assert_ne!(l.first, formats::tables::exe::ExeTexts::install().leader_first, "not the default record");
        assert_eq!(l.colour, s.world.values.g_214[s.world.gang_slot_index(usize::from(gd.gang_index))]);
        let prev = Leader { male_face: 7, look: [3, 4], ..Leader::default() };
        let r = leader_from_gang(&s.world, 0, &prev);
        assert_eq!((r.male_face, r.look), (7, [3, 4]));
        // round trip through Gang_apply_leader on another gang
        let mut w = s.world.clone();
        sim::new_game::apply_leader(&mut w, 1, &r.details());
        let back = leader_from_gang(&w, 1, &prev);
        assert_eq!((back.first.as_str(), back.nick.as_str(), back.last.as_str()), (r.first.as_str(), r.nick.as_str(), r.last.as_str()));
        assert_eq!((back.female, back.name_group, back.face_bits), (r.female, r.name_group, r.face_bits));
        // a scenario file (Game_load) keeps the given record
        let t = LaunchBlock::after_saved_load_keep(&s, prev.clone());
        assert_eq!(t.leader, prev);
    }
}
