// SPDX-License-Identifier: GPL-3.0-or-later
//! Game-session defaults for the implemented original-bug corrections (docs/BUGS.md). Every switch is enabled
//! by default. `--original-bugs` restores original behavior; `--keep-bug ID` restores one bug while other fixes remain enabled.
//!
//! `--fix-bug ID` and `--fix-bugs` remain available to explicitly enable fixes.

//! Config in `opengoc.toml`: `original_bugs = true` (or `fix_bugs = "GU3,GA1"`, or `"all"`).
//!
//! The original-bug switches are edition-independent; `--keep-bugs` (or `keep_bugs = true` in
//! `opengoc.toml`) keeps original behavior and lets explicitly listed fixes be enabled. This policy applies to every edition.
//!
//!
//! IDs are case-insensitive. `K7` is the kind-7 profit quirk at 0x55F540. Only IDs in [`SWITCHES`] do anything; unknown IDs are reported on stderr.

use sim::crime_events::DetectiveFixes;
use sim::gang_ai_turn::AiPlanFixes;
use sim::tick::run::TickOptions;
use sim::week::WeekOptions;
use std::collections::BTreeSet;
use std::sync::OnceLock;

/// Every bug ID with a switch (the others in BUGS.md are fixed only by a function argument in `sim`, not yet
/// reachable from the front end).
pub const SWITCHES: &[&str] = &[
    "GA1", "GN1", "GL1", "G4", "G5", "G7", "GC1", "K7", "GS1", "GT1", "GB2", "GB3", "GO5", "GP4", "GP5", "GP6", "GU3",
    "GA2", "GA3", "GA4", "GA5", "GA6", "GA7", "GA10", "GA12", "GA15", "GA16", "GA17", "GA22",
    "GA23", "GO3", "G8", "GE1", "GP1", "GP2", "GA14", "GA19", "GA21", "GX4", "GX5", "GL2", "GL3",
    "GW5", "OD1", "GU4", "GP7", "GA26", "GU5", "GL4", "GA27", "GM3", "GX7", "GZ1", "GU2", "GU9",
    "GU10", "GU12", "GY1", "GA9", "GX9", "GX10", "GX11", "GL5", "GX12", "NC1", "NC2", "GW10",
    "GU13", "GU14", "GX13", "GU15", "GU16", "GU18", "GU19", "GU20", "GL6", "GP8", "GW12", "GU22",
    "GU23", "GU24", "GU25", "GU27", "GU28", "GZ3", "GA11", "GA13", "GB4", "GB7", "GB8", "GW6",
    "GM2", "GK1", "GX1", "GQ10", "GQ4", "GT2",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FixSet {
    ids: BTreeSet<String>,
}

fn split_ids(v: &str) -> impl Iterator<Item = String> + '_ {
    v.split(|c: char| c == ',' || c == '"' || c == '[' || c == ']' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::to_uppercase)
}

impl FixSet {
    /// Original behavior: no implemented bug corrections are active.
    pub fn original() -> FixSet {
        FixSet::default()
    }

    /// Every implemented correction.
    pub fn all() -> FixSet {
        FixSet {
            ids: SWITCHES.iter().map(|s| s.to_string()).collect(),
        }
    }

    /// From the program arguments and the text of `opengoc.toml` (if any).
    pub fn parse(args: &[String], toml: Option<&str>) -> FixSet {
        let mut ids: BTreeSet<String> = BTreeSet::new();
        if let Some(t) = toml {
            for l in t.lines() {
                if let Some((k, v)) = l.split_once('=') {
                    if k.trim() == "fix_bugs" {
                        ids.extend(split_ids(v));
                    }
                }
            }
        }
        for w in args.windows(2) {
            if w[0] == "--fix-bug" {
                ids.extend(split_ids(&w[1]));
            }
        }
        let all = args.iter().any(|a| a == "--fix-bugs") || ids.remove("ALL");
        if all {
            ids.extend(SWITCHES.iter().map(|s| s.to_string()));
        }
        FixSet { ids }
    }

    /// Game-session policy: all known corrections are enabled unless original behavior is requested.
    /// Explicit `--fix-bug` settings are layered over either base; `--keep-bug` then restores the named bug.
    pub fn for_game(args: &[String], toml: Option<&str>) -> FixSet {
        let explicit_original = args.iter().any(|arg| arg == "--original-bugs");
        let mut fixes = if original_bugs(args, toml) {
            FixSet::original()
        } else {
            FixSet::all()
        };
        // A launcher-selected mode must not be undone by a stale fix_bugs setting in opengoc.toml.
        // Command-line --fix-bug / --fix-bugs can still deliberately opt back in.
        let selected = if explicit_original {
            FixSet::parse(args, None)
        } else {
            FixSet::parse(args, toml)
        };
        fixes.ids.extend(selected.ids);
        for pair in args.windows(2) {
            if pair[0] == "--keep-bug" {
                for id in split_ids(&pair[1]) {
                    if !SWITCHES.contains(&id.as_str()) {
                        fixes.ids.insert(id);
                    } else {
                        fixes.ids.remove(&id);
                    }
                }
            }
        }
        fixes
    }

    pub fn has(&self, id: &str) -> bool {
        self.ids.contains(id)
    }

    /// IDs that are listed but have no switch.
    pub fn unknown(&self) -> Vec<&str> {
        self.ids
            .iter()
            .map(String::as_str)
            .filter(|i| !SWITCHES.contains(i))
            .collect()
    }

    pub fn week_options(&self) -> WeekOptions {
        WeekOptions {
            fix_ga1: self.has("GA1"),
            fix_gn1: self.has("GN1"),
            fix_gl1: self.has("GL1"),
            fix_gl2: self.has("GL2"),
            fix_gl3: self.has("GL3"),
            fix_g4: self.has("G4"),
            fix_g7: self.has("G7"),
            fix_k7_record: self.has("K7"),
            fix_gp5: self.has("GP5"),
            ai: AiPlanFixes {
                go3: self.has("GO3"),
                ga15: self.has("GA15"),
                ga2: self.has("GA2"),
                ga3: self.has("GA3"),
                ga4: self.has("GA4"),
                ga5: self.has("GA5"),
                ga6: self.has("GA6"),
                ga7: self.has("GA7"),
                ga10: self.has("GA10"),
                ga12: self.has("GA12"),
                ga16: self.has("GA16"),
                ga17: self.has("GA17"),
                ga22: self.has("GA22"),
                ga23: self.has("GA23"),
                ga14: self.has("GA14"),
                ga19: self.has("GA19"),
                ga21: self.has("GA21"),
                ga9: self.has("GA9"),
                ga11: self.has("GA11"),
                ga13: self.has("GA13"),
            },
            fix_g8: self.has("G8"),
            fix_ge1: self.has("GE1"),
            detective: DetectiveFixes {
                gp1: self.has("GP1"),
                gp2: self.has("GP2"),
                gp7: self.has("GP7"),
            },
            fix_gw5: self.has("GW5"),
            fix_gw6: self.has("GW6"),
            // week-processing step 8 (sim::goods_ledger), run 35 N6
            goods_ledgers: true,
            ..WeekOptions::default()
        }
    }

    pub fn tick_options(&self) -> TickOptions {
        let mut o = TickOptions::default();
        o.fix_gc1 = self.has("GC1");
        o.fix_gt2 = self.has("GT2");
        o.people.fix_gk1 = self.has("GK1");
        o.people.fix_gs1 = self.has("GS1");
        o.people.fix_gt1 = self.has("GT1");
        o.people.fix_gb2 = self.has("GB2");
        o.people.fix_gb3 = self.has("GB3");
        o.people.fix_gb4 = self.has("GB4");
        o.people.fix_gb7 = self.has("GB7");
        o.people.fix_gb8 = self.has("GB8");
        o.people.fix_go5 = self.has("GO5");
        o.people.fix_gp4 = self.has("GP4");
        o.people.fix_gp6 = self.has("GP6");
        o.people.fix_od1 = self.has("OD1");
        o.people.fix_gy1 = self.has("GY1");
        o.people.fix_gq10 = self.has("GQ10");
        o.people.fix_gq4 = self.has("GQ4");
        o
    }
}

/// `--original-bugs`, or the current and legacy configuration keys.
fn original_bugs(args: &[String], toml: Option<&str>) -> bool {
    let file = toml.is_some_and(|t| {
        t.lines().filter_map(|l| l.split_once('=')).any(|(k, v)| {
            matches!(k.trim(), "original_bugs" | "keep_bugs")
                && v.trim().trim_matches('"').eq_ignore_ascii_case("true")
        })
    });
    file || args
        .iter()
        .any(|a| matches!(a.as_str(), "--original-bugs" | "--keep-bugs"))
}

static GLOBAL: OnceLock<FixSet> = OnceLock::new();

/// Reads the switches once at start-up; edition selection does not change the bug-fix set.
pub fn init(args: &[String], _edition: crate::edition::Edition) {
    let toml = std::fs::read_to_string("opengoc.toml").ok();
    let f = FixSet::for_game(args, toml.as_deref());
    for u in f.unknown() {
        eprintln!(
            "warning: no switch for bug {u} (have: {})",
            SWITCHES.join(", ")
        );
    }
    sim::building_construct::set_fix_dock_cover(f.has("GX4"));
    sim::building_construct::set_fix_inner_pos(f.has("GX5"));
    sim::election_week::set_fix_gl4(f.has("GL4"));
    sim::gang_ai_turn::set_fix_ga26(f.has("GA26"));
    sim::order_run::set_fix_ga27(f.has("GA27"));
    sim::tick::goals::set_fix_gm3(f.has("GM3"));
    sim::path::set_fix_gm2(f.has("GM2"));
    sim::car_riders::set_fix_gx7(f.has("GX7"));
    sim::captive_week::set_fix_gz1(f.has("GZ1"));
    sim::succession::set_fix_gx1(f.has("GX1"));
    sim::succession::set_fix_gx9(f.has("GX9"));
    sim::police_week::set_fix_gx10(f.has("GX10"));
    sim::world::set_fix_gx11(f.has("GX11"));
    sim::tick::lawyer_orders::set_fix_gl5(f.has("GL5"));
    sim::building_remove::set_fix_gx12(f.has("GX12"));
    sim::election_shares::set_fix_gx13(f.has("GX13"));
    sim::new_city::set_fix_nc1(f.has("NC1"));
    sim::new_city::steps::set_fix_nc2(f.has("NC2"));
    sim::takings::lt_week::set_fix_gw10(f.has("GW10"));
    sim::gang_week_update::set_fix_gl6(f.has("GL6"));
    sim::crime_events::set_fix_gp8(f.has("GP8"));
    sim::actions::set_fix_gw12(f.has("GW12"));
    // the save writer: the chunk-20 markers' people, which the original's own loader cannot read (GZ3)
    sim::world::set_fix_gz3(f.has("GZ3"));
    let _ = GLOBAL.set(f);
}

/// The switches of this run (empty before [`init`], i.e. in tests).
pub fn global() -> &'static FixSet {
    GLOBAL.get_or_init(FixSet::original)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn cli_and_toml_reach_options() {
        let f = FixSet::parse(
            &a(&["x", "--fix-bug", "gu3,ga1", "--fix-bug", "GS1,GK1"]),
            Some("game_dir = \"x\"\nfix_bugs = [\"GP5\", \"GL1\"]\n"),
        );
        assert!(f.has("GU3") && f.has("GP5"));
        let w = f.week_options();
        assert!(w.fix_ga1 && w.fix_gl1 && w.fix_gp5 && !w.fix_gn1);
        let t = f.tick_options();
        assert!(t.people.fix_gs1 && t.people.fix_gk1 && !t.people.fix_gt1);
        assert!(FixSet::parse(&a(&["--fix-bug", "GQ10"]), None).tick_options().people.fix_gq10);
        assert!(!FixSet::original().tick_options().people.fix_gq10);
        assert!(FixSet::parse(&a(&["--fix-bug", "GQ4"]), None).tick_options().people.fix_gq4);
        assert!(!FixSet::original().tick_options().people.fix_gq4);
        assert!(f.unknown().is_empty());
        let g = FixSet::parse(
            &a(&["--fix-bug", "ga2,GA17,go3,g8,ge1,gp2"]),
            Some("fix_bugs = [\"GA23\", \"GP1\"]"),
        )
        .week_options();
        assert!(g.ai.ga2 && g.ai.ga17 && g.ai.go3 && g.ai.ga23 && !g.ai.ga3 && !g.ai.ga15);
        assert!(!FixSet::original().week_options().ai.ga9);
        assert!(
            FixSet::parse(&a(&["--fix-bug", "ga9"]), None)
                .week_options()
                .ai
                .ga9
        );
        assert!(FixSet::all().week_options().ai.ga9);
        assert!(g.fix_g8 && g.fix_ge1 && g.detective.gp1 && g.detective.gp2);
        assert!(
            FixSet::parse(&a(&["--fix-bug", "gw5"]), None)
                .week_options()
                .fix_gw5
                && !g.fix_gw5
        );
        let all = FixSet::all().week_options();
        assert!(all.fix_g7);
        assert!(!FixSet::original().week_options().fix_g7);
        assert!(FixSet::all().tick_options().fix_gc1);
        assert!(!FixSet::original().tick_options().fix_gc1);
        assert!(
            all.ai.ga4
                && all.ai.ga22
                && all.ai.ga12
                && all.ai.ga15
                && all.ai.ga10
                && all.ai.ga16
                && all.ai.ga5
                && all.ai.ga6
                && all.ai.ga7
                && all.ai.ga3
        );
        assert_eq!(
            FixSet::parse(&a(&["--fix-bug", "ZZ9"]), None).unknown(),
            vec!["ZZ9"]
        );
        // the game also runs week-processing step 8 (sim::goods_ledger), off in the sim default
        assert_eq!(
            FixSet::original().week_options(),
            WeekOptions {
                goods_ledgers: true,
                ..WeekOptions::default()
            }
        );
        assert_eq!(FixSet::original().tick_options(), TickOptions::default());
        assert!(
            FixSet::parse(&a(&["--fix-bugs"]), None)
                .week_options()
                .fix_gn1
        );
        assert!(FixSet::parse(&[], Some("fix_bugs = \"all\"")).has("GU3"));
        assert!(
            FixSet::parse(&a(&["--fix-bug", "ga26"]), None).has("GA26")
                && FixSet::all().has("GA26")
        );
        let a2 = FixSet::parse(&a(&["--fix-bug", "ga11,ga13"]), None).week_options();
        assert!(a2.ai.ga11 && a2.ai.ga13);
        assert!(!FixSet::original().week_options().ai.ga11 && !FixSet::original().week_options().ai.ga13);
        let t = FixSet::parse(&a(&["--fix-bug", "gb4,gb7,gb8"]), None).tick_options();
        assert!(t.people.fix_gb4 && t.people.fix_gb7 && t.people.fix_gb8);
        assert!(!FixSet::original().tick_options().people.fix_gb4);
        assert!(FixSet::parse(&a(&["--fix-bug", "gw6"]), None).week_options().fix_gw6);
        assert!(!FixSet::original().week_options().fix_gw6);
        assert!(
            FixSet::parse(&a(&["--fix-bug", "ga27"]), None).has("GA27")
                && FixSet::all().has("GA27")
        );
        assert!(
            FixSet::parse(&a(&["--fix-bug", "gx7"]), None).has("GX7") && FixSet::all().has("GX7")
        );
        assert!(
            FixSet::parse(&a(&["--fix-bug", "gx9"]), None).has("GX9") && FixSet::all().has("GX9")
        );
        assert!(
            FixSet::parse(&a(&["--fix-bug", "gx10"]), None).has("GX10")
                && FixSet::all().has("GX10")
                && !FixSet::original().has("GX10")
        );
        assert!(
            FixSet::parse(&a(&["--fix-bug", "gx11"]), None).has("GX11")
                && FixSet::all().has("GX11")
                && !FixSet::original().has("GX11")
        );
        assert!(
            FixSet::parse(&a(&["--fix-bug", "gl6,gp8,gw12"]), None).has("GW12")
                && FixSet::all().has("GL6")
                && !FixSet::original().has("GL6")
        );
        assert!(
            FixSet::parse(&a(&["--fix-bug", "gy1"]), None)
                .tick_options()
                .people
                .fix_gy1
                && !FixSet::original().tick_options().people.fix_gy1
        );
    }

    #[test]
    #[ignore = "requires the installed scenario and tables"]
    fn week_crossing_the_32_bit_clock_boundary_obeys_gt2() {
        let g = formats::GameDir::locate(&[]).unwrap();
        let save = formats::save::parse(&g.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let mut world = sim::world::World::from_save(save, formats::tables::Tables::load(&g).unwrap());
        let mut tick = sim::tick::TickState::new(&world);
        let start = u32::MAX - 99;
        for (args, ends) in [
            (a(&["game", "--original-bugs"]), false),
            (a(&["game"]), true),
            (a(&["game", "--keep-bug", "GT2"]), false),
            (a(&["game", "--original-bugs", "--fix-bug", "GT2"]), true),
        ] {
            tick.opts = FixSet::for_game(&args, None).tick_options();
            for (elapsed, expected) in [(300, false), (719_939, false), (719_940, ends)] {
                let time = start.wrapping_add(elapsed);
                tick.clock = sim::tick::Clock::new(time, start, 720_000, 10);
                world.game.city.g_16d8 = 10;
                world.game.city.g_16dc = time;
                world.game.city.g_944 = start;
                let r = sim::tick::run_tick(&mut world, &mut tick);
                assert_eq!(r.end_of_week, expected, "{args:?}, elapsed {elapsed}");
            }
        }
    }

    #[test]
    fn every_fix_switch_defaults_on_and_can_be_restored_individually() {
        for id in SWITCHES {
            let fixed = FixSet::for_game(&a(&["game"]), None);
            assert!(fixed.has(id), "{id} is disabled in the game default");

            let original = FixSet::for_game(&a(&["game", "--original-bugs"]), None);
            assert!(
                !original.has(id),
                "{id} remains enabled in original-bugs mode"
            );

            let kept = FixSet::for_game(&a(&["game", "--keep-bug", id]), None);
            assert!(!kept.has(id), "--keep-bug {id} did not restore that bug");
            assert!(
                SWITCHES
                    .iter()
                    .filter(|other| **other != *id)
                    .all(|other| kept.has(other)),
                "--keep-bug {id} disabled another fix"
            );

            let selected =
                FixSet::for_game(&a(&["game", "--original-bugs", "--fix-bug", id]), None);
            assert_eq!(
                selected.ids.len(),
                1,
                "--fix-bug {id} should select only that fix in original mode"
            );
            assert!(selected.has(id), "--fix-bug {id} did not enable that fix");
        }
    }

    #[test]
    fn game_defaults_to_fixes_and_exposes_original_modes() {
        let all = FixSet::all();
        let original = FixSet::original();
        assert_eq!(FixSet::for_game(&a(&["game"]), None), all);
        assert_eq!(
            FixSet::for_game(&a(&["game", "--original-bugs"]), None),
            original
        );
        assert_eq!(
            FixSet::for_game(&a(&["game", "--original-bugs"]), Some("fix_bugs = \"all\"")),
            original
        );
        assert_eq!(
            FixSet::for_game(&[], Some("original_bugs = true")),
            original
        );
        assert_eq!(FixSet::for_game(&[], Some("keep_bugs = true")), original);
        assert_eq!(
            FixSet::for_game(&a(&["game", "--keep-bugs"]), None),
            original
        );

        let one_original = FixSet::for_game(&a(&["game", "--keep-bug", "ga1"]), None);
        assert_eq!(one_original.ids.len(), SWITCHES.len() - 1);
        assert!(!one_original.has("GA1") && one_original.has("GA2"));
        let two_original = FixSet::for_game(&a(&["game", "--keep-bug", "ga1,gp1"]), None);
        assert!(!two_original.has("GA1") && !two_original.has("GP1") && two_original.has("GP2"));

        let explicit_fix =
            FixSet::for_game(&a(&["game", "--original-bugs", "--fix-bug", "GA1"]), None);
        assert_eq!(explicit_fix.ids, ["GA1".to_string()].into_iter().collect());
        let all_explicit = FixSet::for_game(&a(&["game", "--original-bugs", "--fix-bugs"]), None);
        assert_eq!(all_explicit, all);
        assert_eq!(
            FixSet::for_game(&a(&["game", "--keep-bug", "ZZ9"]), None).unknown(),
            vec!["ZZ9"]
        );
        assert_eq!(
            FixSet::for_game(&a(&["game", "--fix-bug", "ZZ9"]), None).unknown(),
            vec!["ZZ9"]
        );
    }

    /// Every switch has exactly one docs/BUGS.md row (`| ID |`) and no ID has two rows (K7 has no ID).
    #[test]
    fn switches_match_bugs_md() {
        let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/BUGS.md");
        let text = String::from_utf8_lossy(&std::fs::read(p).expect("docs/BUGS.md")).into_owned();
        let mut rows: std::collections::BTreeMap<String, usize> = Default::default();
        for l in text.lines() {
            if let Some((id, _)) = l.strip_prefix("| ").and_then(|r| r.split_once(" |")) {
                if id != "ID" && !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()) {
                    *rows.entry(id.to_string()).or_default() += 1;
                }
            }
        }
        let twice: Vec<_> = rows
            .iter()
            .filter(|(_, &n)| n > 1)
            .map(|(k, _)| k.as_str())
            .collect();
        assert!(
            twice.is_empty(),
            "IDs with more than one BUGS.md row: {twice:?}"
        );
        let missing: Vec<_> = SWITCHES
            .iter()
            .filter(|s| **s != "K7" && !rows.contains_key(**s))
            .collect();
        assert!(
            missing.is_empty(),
            "switches without a BUGS.md row: {missing:?}"
        );
        let mut seen = BTreeSet::new();
        assert!(
            SWITCHES.iter().all(|s| seen.insert(*s)),
            "an ID is listed twice in SWITCHES"
        );
    }
}
