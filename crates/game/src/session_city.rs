// SPDX-License-Identifier: GPL-3.0-or-later
//! A new city from the front end (launch mode 2, `Game_new_city` 0x654C50; docs/systems/new_city.md):
//! `sim::new_city::build::build_with` on the `Scene1.dat` template, single player as 0x46B7C0 sets it up (gang 0
//! human, gangs 1..3 AI, local gang `+0x505` = 0, gang colours `+0x214` from the leader's colour).
//!
//! The whole set-up (Game Options / Short Game: objective and targets, resolution, economy, opponents, money, hoods,
//! businesses) is the launch block's 10 dwords (`Setup::to_g25a8`): the build copies them to game `+0x25A8` and uses
//! economy (`+0xA04`), money (gang cash), hoods (members of 0x6CC190) and businesses (claims near the HQ); the
//! leader of Change Details is launch record 0, which `Gang_init` gives gang 0 (run 26 piece M). The other gangs'
//! names (from their name-pool indices) and every gang's short name (0x46BB10) need `Names.dat`:
//! `sim::new_city::gangs::gang_names` after the build.
//!
//! The generator seed: launch mode 2 of `App_start_game` 0x72BA90 calls 0x46A940 (`srand(GetTickCount())`, kept in
//! game `+0x86D4`), then `ReportKind6_ctor` 0x5A48F0 (no draws), `Net_lobby_setup` 0x46B7C0 (no game `rand`, run 35
//! rand audit) and `Game_new_city` 0x654C50: the front end's earlier draws are overwritten by that `srand`, so the
//! city depends only on the tick count unless an explicit seed was supplied.

use crate::session::Session;
use crate::setup::{Leader, Setup};
use formats::GameDir;
use sim::new_city::build::{build_with_clock, NewGameSettings};
use sim::tick::TickState;

impl Session {
    pub fn new_city(g: &GameDir, setup: &Setup, leader: &Leader, seed: u32) -> Result<Session, String> {
        Session::new_city_with(g, setup, leader, seed, &[])
    }

    /// [`Session::new_city`] with the Fan edition's difficulty per gang slot (`sim::gang_difficulty`; empty: every
    /// gang follows the Opponents choice, as the original).
    pub fn new_city_with(g: &GameDir, setup: &Setup, leader: &Leader, seed: u32, gang_difficulty: &[u8]) -> Result<Session, String> {
        Session::new_city_sized(g, setup, leader, seed, gang_difficulty, sim::map_size::MapSize::ORIGINAL)
    }

    /// [`Session::new_city_with`] at a city size (owner answer Q1, run 82 c): `MapSize::ORIGINAL` is the original's
    /// new city; a Fan large size (`MapSize::HUGE`) takes the generator's Fan layout stage, the street names of
    /// its extra streets from `Data\Street.ver` / `Street.hor`. (No front-end choice yet: `--new-city SEED
    /// --city-size huge`.)
    pub fn new_city_sized(g: &GameDir, setup: &Setup, leader: &Leader, seed: u32, gang_difficulty: &[u8], size: sim::map_size::MapSize) -> Result<Session, String> {
        Session::new_city_gangs(g, setup, leader, seed, gang_difficulty, size, sim::gang_slots::ORIGINAL_GANGS)
    }

    /// [`Session::new_city_sized`] with `gangs` gang slots (run 82 y, Fan "up to 8 gangs": 4..=8; 4 = the
    /// original's new city; `game --new-city SEED --gangs N` or `gangs = N` in opengoc.toml).
    pub fn new_city_gangs(g: &GameDir, setup: &Setup, leader: &Leader, seed: u32, gang_difficulty: &[u8], size: sim::map_size::MapSize, gangs: usize) -> Result<Session, String> {
        Self::new_city_with_clock(g, setup, leader, seed, gang_difficulty, size, gangs, None)
    }

    pub(crate) fn new_city_with_clock(g: &GameDir, setup: &Setup, leader: &Leader, seed: u32, gang_difficulty: &[u8], size: sim::map_size::MapSize, gangs: usize, clock: Option<fn() -> u32>) -> Result<Session, String> {
        Self::build_city(g, setup, leader, seed, gang_difficulty, size, gangs, clock, None)
    }

    pub(crate) fn build_city(g: &GameDir, setup: &Setup, leader: &Leader, seed: u32, gang_difficulty: &[u8], size: sim::map_size::MapSize, gangs: usize, clock: Option<fn() -> u32>, replacing: Option<&Session>) -> Result<Session, String> {
        // run 82 k (gate P9): only the base's world, source and chunk list are used; its tick state goes at once
        let Session { world: mut base_world, source: base_source, raw: base_raw, .. } = Session::load(g, "Scene1.dat")?;
        // the vehicle sprite table's direction counts: the street furniture's directions (run 32 I)
        let vehicles = g.read("Graphics/VehicleAndStreetFurnitureSprites.dat").ok().and_then(|b| formats::vehicles::parse(&b).ok());
        if let Some(v) = &vehicles {
            base_world.assets = base_world.assets.take().map(|a| a.with_vehicle_dirs(v));
        }
        // the street name pools (`Data\Street.ver` / `.hor`, one name per line): the original's own pick (`0x6548A0`
        // through `0x654AD0`) on a city of the original size, and the Fan large city's extra streets ([`extend`])
        let pool = |f: &str| g.read(f).map(|b| sim::new_city::streets::parse_pool(&b)).unwrap_or_default();
        let pools = (pool("Data/Street.ver"), pool("Data/Street.hor"));
        // `Game_new_city` step 3 loads the illegal-business records too (`illegal economics.txt`, reader 0x4FB0E0):
        // the original starts them from the table (with `+0x6C` zeroed), the port kept the template Scene1's, whose
        // `+0x6C` holds a racket column (measured: `game.economy.illegal[10].u_6c` 512 against the original's 256, the
        // first divergence of every generated city)
        if let Ok(b) = formats::tables::load(g, "Data\\illegal economics.txt") {
            if let Ok(list) = formats::tables::economics::IllegalBusiness::parse_all(&b) {
                if list.len() == base_world.game.economy.illegal.len() {
                    for (r, t) in base_world.game.economy.illegal.iter_mut().zip(&list) {
                        let mapped = t.to_save();
                        r.b_41 = mapped.b_41;
                        r.b_50 = mapped.b_50;
                        r.u_68 = mapped.u_68;
                        r.u_6c = mapped.u_6c;
                        // `+0x56` / `+0x5E` are the weekly tallies (`Business_tally_week`), not table data: the
                        // template's stand (the emulated original's record 10 holds 1 there)
                    }
                }
            }
        }
        let settings = NewGameSettings {
            leaders: [Some(leader.details()), None, None, None],
            colour: Some(leader.colour),
            gang_difficulty: gang_difficulty.to_vec(),
            size,
            street_pool: if size.is_large() { pools.clone() } else { Default::default() },
            gangs,
            ..NewGameSettings::single_player(0, 0)
        }
        .with_launch(setup.to_g25a8());
        let nc = build_with_clock(base_world, seed, &settings, clock).map_err(|e| format!("new city: {e:?}"))?;
        let mut world = nc.world;
        // `Game_new_city` step 3: `Cart_load` 0x464A80 on `Data\Cart.txt` (the template's records are cleared by the
        // map, `new_city::template::set_city`); without the file the city keeps none, as before
        if let Ok(b) = formats::tables::load(g, "Data\\Cart.txt") {
            if let Ok(cart) = formats::tables::cart::parse(&b) {
                world.game.city.cart = cart;
            }
        }
        // run 83 n: `StreetNames_assign` 0x654AD0(`Data\street.ver`, `Data\street.hor`) runs after `Game_new_city`
        // (App_start_game mode 2) and draws: this is the blow-up of the 76 draws the original spends here, so the
        // seed the first tick starts from is the same as the original's
        if !settings.size.is_large() {
            sim::new_city::streets::assign(&mut world.game.street_names, (world.game.city.blocks_w, world.game.city.blocks_h), &mut world.rng, &pools);
            // 0x654AD0's tail: each tram avenue's name is copied to the next street (the column avenues for the
            // vertical names, the rows for the horizontal ones)
            let avenues = world.game.city.per_player;
            sim::new_city::streets::copy_avenue_names(&mut world.game.street_names, &avenues);
        }
        crate::names::init(g);
        sim::new_city::gangs::gang_names(&mut world, &settings, &|i, grp, which, sex| crate::names::get(i, grp, which, sex).map(str::to_string));
        // Game_new_city leaves both times alone. The in-place paths (0x7045F0 and
        // 0x7047D0) retain them. App_start_game 0x72BA90 calls Game_reset_clock
        // 0x5C3C50 twice after the gang constructors. The last sample sets both
        // times. Headless launches use the same fixed uptime as Gang_ctor.
        let (time, week_start) = if let Some(old) = replacing {
            (old.tick.clock.time, old.tick.clock.week_start)
        } else {
            let t = Self::launch_time(clock.unwrap_or(|| 1000));
            (t, t)
        };
        world.game.city.g_16dc = time;
        world.game.city.g_944 = week_start;
        let mut tick = TickState::new(&world);
        if let Ok(p) = g.read("Graphics/PeopleSprites.dat").map_err(|e| e.to_string()).and_then(|b| formats::people::parse(&b).map_err(|e| e.to_string())) {
            tick = tick.with_people_sprites(&p);
        }
        if let Ok(v) = g.read("Graphics/VehicleAndStreetFurnitureSprites.dat").map_err(|e| e.to_string()).and_then(|b| formats::vehicles::parse(&b).map_err(|e| e.to_string())) {
            tick = tick.with_vehicle_sprites(&v);
        }
        if let Ok(v) = g.read("Graphics/VehicleScript.vs").map_err(|e| e.to_string()).and_then(|b| formats::vehscript::parse(&b).map_err(|e| e.to_string())) {
            tick = tick.with_vehicle_scripts(&v);
        }
        let fixes = crate::fixes::global();
        tick.opts = fixes.tick_options();
        // 0x46A940 (before mode 2's Game_new_city): `srand(start)` and the start seed kept in game +0x86D4, which
        // the organiser's Restart (0x7047D0) seeds from again
        world.game.city.g_86d4 = seed;
        let launch = crate::session_launch::LaunchBlock { file: None, text: None, g25a8: setup.to_g25a8(), leader: leader.clone() };
        // a generated city's territory edge planes are the ones `Game_new_city` 0x654C50 allocated, all zero
        // (`new_city::template::set_city`): the start runs neither `Plan_territory_edges` 0x5C3C80 nor
        // `Organiser_open` 0x5FD8A0 before its first save (the emulator's generated-city save has them zero), so the
        // first organiser open keeps them, as a scenario start keeps its file's (`Session::file_planes`)
        Ok(Session { world, tick, opts: fixes.week_options(), week_box: None, last_report: None, source: base_source, file_planes: true, file_milestones: false, raw: base_raw, game_over: None, hof_rank: None, clock, processing_due: true, proc_step: None, proc_marks: None, paper: None, launch_leader: None, launch })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires OPENGOC_GAME_DIR and OPENGOC_GAME_EXE"]
    fn new_city_in_place_keeps_the_live_clock_pair() {
        let g = GameDir::locate(&[]).expect("game installation");
        let mut s = Session::new_city_with_clock(&g, &Setup::default(), &Leader::default(), 1, &[], sim::map_size::MapSize::ORIGINAL, 4, Some(|| 97)).unwrap();
        s.world.game.city.g_16dc = 4200;
        s.world.game.city.g_944 = 4100;
        s.tick.clock.time = 4200;
        s.tick.clock.week_start = 4100;
        let fresh = s.new_city_in_place(&g, 41).unwrap();
        let city = &fresh.world.game.city;
        assert_eq!((city.g_16dc, city.g_944), (4200, 4100));
        assert_eq!((fresh.tick.clock.time, fresh.tick.clock.week_start), (4200, 4100));
        assert_eq!(sim::week::gang_data(&fresh.world, 0).f_824, 97);
        assert_eq!(city.g_86d4, s.world.game.city.g_86d4);
    }

    #[test]
    #[ignore = "requires OPENGOC_GAME_DIR and OPENGOC_GAME_EXE"]
    fn new_city_samples_the_launch_clock_unless_seeded() {
        use crate::mainmenu::{start, Launch};
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(41);
        fn clock() -> u32 { NEXT.fetch_add(1, Ordering::SeqCst) }
        let g = GameDir::locate(&[]).expect("game installation");
        let launch = || Launch::NewCity { setup: Setup::default(), leader: Leader::default() };
        let live = start(&g, launch(), None, Some(clock)).unwrap().unwrap();
        assert_eq!(live.world.game.city.g_86d4, 41);
        assert_eq!(sim::week::gang_data(&live.world, 0).f_824, 42);
        let seeded = start(&g, launch(), Some(41), Some(clock)).unwrap().unwrap();
        assert_eq!(seeded.world.game.city.g_86d4, 41);
        assert_eq!(seeded.world.rng.seed, live.world.rng.seed);
        assert_eq!(sim::week::gang_data(&seeded.world, 0).f_824, 48);
    }

    /// 0x72BA90 resets the clock twice after the new gangs have taken their constructor times.
    #[test]
    #[ignore = "requires OPENGOC_GAME_DIR and OPENGOC_GAME_EXE"]
    fn new_city_resets_the_template_clock_before_the_first_tick() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(73);
        fn clock() -> u32 { NEXT.fetch_add(1, Ordering::SeqCst) }
        let g = GameDir::locate(&[]).expect("game installation");
        let s = Session::new_city_with_clock(&g, &Setup::default(), &Leader::default(), 1, &[], sim::map_size::MapSize::ORIGINAL, 4, Some(clock)).unwrap();
        let ids: Vec<_> = (0..4).map(|i| sim::week::gang_data(&s.world, i).f_824).collect();
        assert_eq!(ids, [73, 74, 75, 76]);
        let city = &s.world.game.city;
        assert_eq!((city.g_16dc, city.g_944), (78, 78));
        assert_eq!((s.tick.clock.time, s.tick.clock.week_start), (78, 78));
        assert_eq!(NEXT.load(Ordering::SeqCst), 79);
    }

    #[test]
    fn successive_cities_get_the_identity_from_their_own_constructor_clock() {
        let Ok(g) = GameDir::locate(&[]) else { return };
        let launch = |clock| Session::new_city_with_clock(&g, &Setup::default(), &Leader::default(), 1, &[], sim::map_size::MapSize::ORIGINAL, 4, Some(clock)).unwrap();
        let first = launch(|| 73);
        let second = launch(|| 79);
        let ids = |s: &Session| (0..s.world.gang_count()).map(|i| sim::week::gang_data(&s.world, i).f_824).collect::<Vec<_>>();
        assert_eq!(ids(&first), [73; 4]);
        assert_eq!(ids(&second), [79; 4]);
    }

    /// `Gang_succession` 0x6D1410 builds its gang through `Gang_ctor`, so `+0x824` comes from the live clock there too.
    #[test]
    fn a_breakaway_gang_takes_its_identity_from_the_session_clock() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        fn clock() -> u32 { NEXT.fetch_add(1, Ordering::SeqCst) + 1 }
        let Ok(g) = GameDir::locate(&[]) else { return };
        let mut s = Session::new_city_with_clock(&g, &Setup::default(), &Leader::default(), 3, &[], sim::map_size::MapSize::ORIGINAL, 4, Some(clock)).unwrap();
        let ids = |s: &Session| (0..s.world.gang_count()).map(|i| sim::week::gang_data(&s.world, i).f_824).collect::<Vec<_>>();
        assert_eq!(ids(&s), [1, 2, 3, 4]);
        sim::week::gang_data_mut(&mut s.world, 0).base.base.base.base.bits_24b = 1;
        s.end_week();
        assert!(ids(&s).iter().any(|&id| id > 4), "no gang took the clock: {:?}", ids(&s));
    }

    /// Start Game of the New Game screen: a new city builds (seed 1, Opponents 1, a Territory short game, the leader
    /// "Earl") and its clock ticks.
    #[test]
    fn new_city_session() {
        let Ok(g) = GameDir::locate(&[]) else { return };
        let setup = Setup { opponents: 1, objective: 1, territory: 300, ..Setup::default() };
        let leader = Leader { first: "Earl".into(), ..Leader::default() };
        let mut s = Session::new_city(&g, &setup, &leader, 1).expect("new city");
        eprintln!("new city: {} gangs, {} objects", s.world.gangs.len(), s.world.objects.len());
        assert_eq!(s.world.gangs.len(), 4);
        // the set-up in game +0x25A8 (objective, territory target) and the leader's name on the local boss
        assert_eq!(s.world.game.settings.g_25a8[..2], [1, 300]);
        assert_eq!(s.world.game.settings.g_25a8[5] >> 8 & 0xFF, 1);
        let boss = s.world.gangs[usize::from(s.world.values.g_505)].boss;
        let sim::world::ObjData::Gang(gd) = &s.world.obj(boss).data else { panic!("boss") };
        assert!(gd.first_name.starts_with(b"Earl\0"));
        // Run 34 G (the play-test's "a new game starts with 1 lieutenant and 1 hood"): the default set-up's 6 hoods
        // give `Gang_new_city_members` 0x6CC190 n = 5: the boss Hood1F (the gang's only lieutenant, list `+0xFC`),
        // the second (his squad, `+0xC0` = the boss) and n − 2 = 3 hoods in the pool (`+0xBC` = `+0xC0` = 0), plus
        // the HQ pass's gangster 0x1C (`t1c`, runs the HQ). The Lieutenants page shows the one lieutenant with one
        // squad hood; the other three are the mode group's Pool (as the original; run33_newcity's emulator golden
        // checks the same structure with 10 hoods).
        let go = s.world.obj(boss);
        let (t1c, lts, pool) = (go.child_list("t1c"), go.child_list("t1f_a"), go.child_list("hoods_a"));
        assert_eq!((t1c.len(), lts.len(), pool.len()), (1, 1, 3), "HQ gangster, lieutenant, pool");
        assert_eq!(s.world.obj(lts[0]).child_list("hoods_a").len(), 1, "the lieutenant's squad");
        for _ in 0..200 {
            s.tick();
        }
    }

    /// Fan large city (run 82 c, docs/fan_large_city_step5.md): a Huge new city (80 x 64 blocks) builds as a
    /// session, its clock ticks, its save is the Fan V2 layout, and the Fan edition loads it back (the Legacy edition
    /// refuses it).
    #[test]
    fn huge_city_session_saves_and_loads() {
        let Ok(g) = GameDir::locate(&[]) else { return };
        let huge = sim::map_size::MapSize::HUGE;
        let mut s = Session::new_city_sized(&g, &Setup::default(), &Leader::default(), 2, &[], huge).expect("new city");
        assert_eq!(s.world.map_size(), huge);
        assert_eq!((s.world.game.street_names.vertical.len(), s.world.game.street_names.horizontal.len()), (81, 65));
        for _ in 0..300 {
            s.tick();
        }
        let bytes = crate::save_out::file_bytes(&mut s).expect("save");
        let (save, fan) = formats::save::parse_fan(&bytes).expect("parse");
        assert!(fan.is_some() && save.game.city.blocks_w == 80 && save.game.city.avenues_more.len() == 2);
        // run 82 v: chunks 0 / 2 under 0x80 / 0x82, so the original exe stops with "corrupt save" instead of crashing
        let ids: Vec<u8> = formats::chunks::load_packed(&bytes).expect("chunks").iter().map(|c| c.id).collect();
        assert!(ids.contains(&formats::save::CHUNK0_V2) && ids.contains(&formats::save::CHUNK2_V2) && !ids.contains(&0) && !ids.contains(&2), "{ids:x?}");
        // the Legacy edition refuses it (`Session::load`), the Fan edition loads it: its load path without the
        // edition check (the edition is a process-wide switch other tests read)
        assert!(crate::session::legacy_refuses(false, fan.as_deref()) && !crate::session::legacy_refuses(true, fan.as_deref()));
        let tables = formats::tables::Tables::load(&g).expect("tables");
        let (assets, people) = crate::session::load_assets(&g).expect("assets");
        let mut w = sim::world::World::from_save(save, tables).after_game_load().with_assets(assets);
        assert_eq!(w.map_size(), huge);
        assert_eq!(w.game.city.avenues_more, s.world.game.city.avenues_more);
        // the tick state as `Session::load` makes it (vehicle sprites and scripts)
        let mut tick = TickState::new(&w).with_people_sprites(&people);
        if let Ok(v) = g.read("Graphics/VehicleAndStreetFurnitureSprites.dat").map_err(|e| e.to_string()).and_then(|b| formats::vehicles::parse(&b).map_err(|e| e.to_string())) {
            tick = tick.with_vehicle_sprites(&v);
        }
        if let Ok(v) = g.read("Graphics/VehicleScript.vs").map_err(|e| e.to_string()).and_then(|b| formats::vehscript::parse(&b).map_err(|e| e.to_string())) {
            tick = tick.with_vehicle_scripts(&v);
        }
        tick.opts = crate::fixes::global().tick_options();
        for _ in 0..100 {
            sim::tick::run::run_tick(&mut w, &mut tick);
        }
    }

    /// Regression (2026-10-31): Start Game from the main menu showed one railway piece repeated over the whole
    /// street view: the new city's tiles had overlay location `+6` = 0 (the constructors set 0xFF) and no location
    /// pieces. Every tile now has its pieces and no overlay, and the street view at the HQ draws buildings and no
    /// overlay item.
    #[test]
    fn new_city_street_view_tiles() {
        let Ok(g) = GameDir::locate(&[]) else { return };
        let s = Session::new_city(&g, &Setup::default(), &Leader::default(), 1).expect("new city");
        let mut n = 0;
        for t in s.world.game.city.blocks.iter().flat_map(|b| &b.tiles) {
            assert_eq!(t.base.b_6, 0xFF, "tile ({}, {}) overlay", t.base.b_4, t.base.b_5);
            assert!(!t.base.path_words.is_empty(), "tile ({}, {}) kind {} has no pieces", t.base.b_4, t.base.b_5, t.kind);
            n += 1;
        }
        assert_eq!(n, s.world.game.city.blocks_w * s.world.game.city.blocks_h * 25);
        let st = crate::street_ui::Street::new(&g, &s, 792, 551).expect("no street map");
        let (cols, rows) = ((st.view.w >> 5) + 7, (st.view.h >> 5) + 5);
        let objs = crate::street::objects_by_tile(&s.world, &st.map.map);
        let items = crate::street::collect(&s.world, &st.map.tiles, &objs, st.view.sx, st.view.sy - 1, cols, rows, false);
        assert!(items.iter().any(|i| i.kind == crate::street::ItemKind::Building));
        assert!(!items.iter().any(|i| i.kind == crate::street::ItemKind::Overlay));
    }
    /// Fan difficulty per gang (run 81 f): a new city with rivals of their own difficulty saves the per-slot list in
    /// the Fan block; loading the save brings it back with the rule on (the personalities are the gang objects' own
    /// bytes either way) and leaves it out with the rule off (the Legacy edition: no crash, every gang the game's).
    #[test]
    fn fan_gang_difficulty_save_round_trip() {
        let Ok(g) = GameDir::locate(&[]) else { return };
        use sim::gang_difficulty::FOLLOW;
        let list = vec![FOLLOW, 0, 2, FOLLOW];
        let mut s = Session::new_city_with(&g, &Setup::default(), &Leader::default(), 1, &list).expect("new city");
        assert_eq!(s.world.gang_difficulty, list);
        let pers: Vec<[u8; 7]> = (0..4).map(|i| sim::week::gang_data(&s.world, i).personality).collect();
        let bytes = crate::save_out::file_bytes(&mut s).expect("save");
        let path = std::env::temp_dir().join(format!("gx_fan_gang_difficulty_{}.01", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        sim::gang_difficulty::set_enabled(true);
        let back = Session::load(&g, &path.to_string_lossy()).expect("load");
        assert_eq!(back.world.gang_difficulty, list);
        let pers_back: Vec<[u8; 7]> = (0..4).map(|i| sim::week::gang_data(&back.world, i).personality).collect();
        assert_eq!(pers_back, pers);
        // the restart (organiser New City / Restart) keeps the gangs' own difficulties
        let again = back.new_city_in_place(&g, 1).expect("new city in place");
        assert_eq!(again.world.gang_difficulty, list);
        sim::gang_difficulty::set_enabled(false);
        let legacy = Session::load(&g, &path.to_string_lossy()).expect("legacy load");
        assert!(legacy.world.gang_difficulty.is_empty());
        let pers_legacy: Vec<[u8; 7]> = (0..4).map(|i| sim::week::gang_data(&legacy.world, i).personality).collect();
        assert_eq!(pers_legacy, pers);
        let _ = std::fs::remove_file(&path);
        // every gang following the game: no Fan record, the same file as before
        let mut d = Session::new_city(&g, &Setup::default(), &Leader::default(), 1).expect("new city");
        assert!(d.world.gang_difficulty.is_empty());
        assert_eq!(sim::gang_difficulty::fan_records(&d.world), None);
        let _ = crate::save_out::file_bytes(&mut d).expect("save");
    }
}
