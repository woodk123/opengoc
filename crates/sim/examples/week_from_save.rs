// SPDX-License-Identifier: GPL-3.0-or-later
// The port's side of the week comparison (`docs/exactness-scoreboard.md` 2c) on an arbitrary save file: load it with the
// seed the original's loader ended with, run the week end (`end`) or the week end and the processing (`proc`), and
// write the save. Omit NG_SEED to keep the port's own post-load RNG state for a port-only chain. The original's side is
// `tools/run_week_oracle.ps1`; both saves are then compared with
// `cargo run --release -q -p sim --example newgame_fields -- show` (same leaf comparison).
//
//   NG_SAVE=<save file> NG_KIND=end|proc [NG_SEED=<loader seed, decimal or 0x hex>] NG_OUT=<file> \
//     cargo run --release -q -p sim --example week_from_save
// Add NG_TRACE_ENDSTATES=1 for per-step election/alive/elimination/ending summaries. `proc` intentionally runs all
// requested steps even after an ending, for long-chain no-panic checks; a real Session hands off at the first ending.
// This calls `sim` directly, not the game-session policy: WeekOptions' bug-fix flags default off, so comparisons use
// original behavior even though interactive game sessions now enable fixes by default.
//
// Needs OPENGOC_GAME_EXE or OPENGOC_GAME_DIR for the rules tables and art. Writes only NG_OUT.
// For a continuous, synchronized original-mode run use tools/parity_replay.py.
#[path = "support/replay.rs"]
mod replay;
use formats::GameDir;
use sim::rng::GameRng;
use sim::tick::TickState;
use sim::world::{GameAssets, World};
use std::path::Path;

fn game_dir() -> Option<GameDir> {
    GameDir::locate(&[]).ok()
}

fn assets(g: &GameDir) -> GameAssets {
    let loc = formats::locations::parse_locations(&g.read("Graphics/Map Graphics/locations.dat").unwrap()).unwrap();
    let heads = formats::heads::parse(&g.read("Graphics/Interface/640/Heads.dat").unwrap()).unwrap();
    let people = formats::people::parse(&g.read("Graphics/PeopleSprites.dat").unwrap()).unwrap();
    let names = formats::names::parse(&formats::pack::unpack(&g.read("Data/Names/Names.dat").unwrap()).unwrap()).unwrap();
    // Match Session::load_assets. Without the scripts a marker expires
    // before 0x51D1A0 can refresh its block and consume the look draws.
    let damage = formats::locations::parse_damage(&g.read("Graphics/Damage.dat").unwrap()).unwrap();
    let vehicles = formats::vehicles::parse(&g.read("Graphics/VehicleAndStreetFurnitureSprites.dat").unwrap()).unwrap();
    GameAssets::from_files(&loc, &heads, &people.look_groups, &names)
        .with_people_anims(&people)
        .with_damage(&damage)
        .with_vehicle_parts(&vehicles)
}

#[test]
#[ignore = "requires the installed simulation assets"]
fn replay_has_the_sessions_marker_scripts_and_vehicle_parts() {
    let g = game_dir().expect("game installation");
    let loaded = assets(&g);
    let damage = formats::locations::parse_damage(&g.read("Graphics/Damage.dat").unwrap()).unwrap();
    let expected = sim::map_markers::MarkerData::from_damage(&damage);
    assert!(!expected.scripts.is_empty());
    assert_eq!(loaded.markers.as_deref().expect("missing marker scripts"), &expected);
    let vehicles = formats::vehicles::parse(&g.read("Graphics/VehicleAndStreetFurnitureSprites.dat").unwrap()).unwrap();
    let parts: Vec<u8> = vehicles.types.iter().map(|v| v.parts.len().min(255) as u8).collect();
    assert_eq!(loaded.vehicle_parts.expect("missing vehicle parts"), parts);
}

fn tick_state(g: &GameDir, w: &World) -> TickState {
    let mut st = TickState::new(w);
    if let Ok(b) = std::fs::read(g.path("Graphics/VehicleScript.vs")) {
        st = st.with_vehicle_scripts(&formats::vehscript::parse(&b).unwrap());
    }
    let ppl = formats::people::parse(&g.read("Graphics/PeopleSprites.dat").unwrap()).unwrap();
    let veh = formats::vehicles::parse(&g.read("Graphics/VehicleAndStreetFurnitureSprites.dat").unwrap()).unwrap();
    st.with_people_sprites(&ppl).with_vehicle_sprites(&veh)
}

fn seed_of(v: &str) -> u32 {
    match v.strip_prefix("0x") {
        Some(h) => u32::from_str_radix(h, 16).expect("NG_SEED hex"),
        None => v.parse().expect("NG_SEED decimal"),
    }
}

fn main() {
    let (Some(save), Some(kind), seed, Some(out)) =
        (std::env::var("NG_SAVE").ok(), std::env::var("NG_KIND").ok(), std::env::var("NG_SEED").ok(), std::env::var("NG_OUT").ok())
    else {
        eprintln!("NG_SAVE, NG_KIND (end|proc) and NG_OUT are needed (NG_SEED is optional)");
        std::process::exit(2);
    };
    let g = game_dir().expect("no game folder (OPENGOC_GAME_DIR)");
    let file = std::fs::read(&save).unwrap_or_else(|e| panic!("{}: {e}", Path::new(&save).display()));
    let s = formats::save::parse(&file).unwrap_or_else(|e| panic!("{}: {e}", Path::new(&save).display()));
    let raw = s.raw.clone();
    let mut w = World::from_save(s, formats::tables::Tables::load(&g).expect("tables")).after_game_load().with_assets(assets(&g));
    if kind == "replay" {
        assert!(seed.is_none(), "compare the loader's own RNG state");
        let st = tick_state(&g, &w);
        return replay::run(w, st, raw, Path::new(&out));
    }
    if std::env::var_os("NG_TRACE_RNG").is_some() {
        eprintln!("COUNTER after load: {}", w.game.city.g_16f4);
    }
    let seed = seed.as_deref().map(seed_of).unwrap_or(w.rng.seed);
    if std::env::var_os("NG_SEED").is_some() {
        w.rng = GameRng::new(seed);
    }
    // the running game saves through `Game_save` 0x65D320 *with* its live tick state: the map's street-tile flags
    // (`+0x2C`: the vehicles' lane counters and stop marks the ticks set) reach the World's tiles through
    // `sync_tick_map` only then, so a save without it loses them (measured: 1 718 tiles' lane counters and 133 stop
    // marks after 1 000 ticks against the original's save)
    let mut tick: Option<sim::tick::TickState> = None;
    if kind == "ticks" {
        let n: u32 = std::env::var("NG_TICKS").ok().and_then(|v| v.parse().ok()).unwrap_or(1000);
        let mut st = tick_state(&g, &w);
        for _ in 0..n {
            sim::tick::run_tick(&mut w, &mut st);
        }
        tick = Some(st);
    } else if kind == "end" {
        // `NG_STEPS` (default 1): the emulator's chains carry the state over in memory from week to week; several
        // steps in one process reproduce that side of the comparison (a chain that re-loads a save does not)
        let steps: u32 = std::env::var("NG_STEPS").ok().and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
        let mut st = tick_state(&g, &w);
        let opts = sim::week::WeekOptions { ai_turn: false, news_build: false, ..sim::week::WeekOptions::default() };
        for k in 0..steps {
            let _ = sim::tick::week_turn::end_week(&mut w, &mut st, &opts);
            if std::env::var_os("NG_TRACE_RNG").is_some() {
                eprintln!("COUNTER after step {}: {}", k + 1, w.game.city.g_16f4);
            }
            if std::env::var_os("NG_REFRESH_MAP").is_some() {
                // experiment: the original has one map, the port's tick map is a copy that the week's placements move
                // on; rebuild it from the World between weeks
                st.map = sim::map::Map::from_world(&w);
            }
        }
        tick = Some(st);
    } else {
        let steps: u32 = std::env::var("NG_STEPS").ok().and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
        let opts = sim::week::WeekOptions { news_build: false, ..sim::week::WeekOptions::default() };
        let trace_endstates = std::env::var_os("NG_TRACE_ENDSTATES").is_some();
        for k in 0..steps {
            let before_week = w.week();
            let before_election = sim::election_week::load(&w);
            let report = sim::week::run_week(&mut w, &opts);
            if trace_endstates {
                let after_election = sim::election_week::load(&w);
                let alive: Vec<bool> = (0..w.gang_count()).map(|g| sim::week::gang_alive(&w, g)).collect();
                let succession: Vec<_> = report.steps.iter().filter(|s| s.name.starts_with("Gang_succession"))
                    .map(|s| (s.gang, format!("{:?}", s.status))).collect();
                eprintln!(
                    "ENDSTATE step={} week={}->{} election={}->{} count={}->{} alive={alive:?} eliminations={} succession={succession:?} ending={:?}",
                    k + 1, before_week, w.week(), before_election.week, after_election.week,
                    before_election.count, after_election.count, report.counts.eliminations_pending, report.ending
                );
            }
        }
    }
    if std::env::var_os("NG_TRACE_RNG").is_some() {
        // the two pieces of live state a save does not compare: the generator's state (the original prints it after
        // each `Game_save` too, "gamesave ... seed=...") and the object id counter `+0x16F4` (a chain's steps must
        // start from the same values as the emulator's memory, not from a reload)
        eprintln!("RNG state after the step: {:#010x} (initial {:#010x}), id counter {}", w.rng.seed, w.rng.initial_seed, w.game.city.g_16f4);
    }
    let saved = w.game_save_with(raw, tick.as_mut());
    let chunks = formats::save::write_chunks::chunks(&saved);
    let packed = formats::save::write::write_packed(&chunks).expect("pack");
    std::fs::write(&out, &packed).unwrap_or_else(|e| panic!("{}: {e}", Path::new(&out).display()));
    println!("{}: {kind} from {} (seed {seed:#x}), {} bytes", Path::new(&out).display(), Path::new(&save).display(), packed.len());
}
