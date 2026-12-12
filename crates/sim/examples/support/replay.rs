// SPDX-License-Identifier: GPL-3.0-or-later
//! The live side of tools/parity_replay.py. A save is an input to both runs:
//! Game_save mutates the world, so never save a clone or add an extra checkpoint.
use formats::chunks::Chunk;
use sim::tick::{run_tick, week_turn, TickState};
use sim::week::{self, WeekOptions, WeekReport};
use sim::world::World;
use std::path::Path;

fn state(op: &str, w: &World, st: &TickState) {
    println!(
        "replay {op} seed={:x} crt={:x} time={} end={} ids={}",
        w.rng.seed,
        w.crt.holdrand,
        st.clock.time,
        u8::from(st.clock.end_of_week),
        w.game.city.g_16f4
    );
}

fn coverage(report: &WeekReport) {
    for step in report.stubs() {
        eprintln!("partial {:#x} {:?} {:?}", step.addr, step.gang, step.status);
    }
}

pub fn run(mut w: World, mut st: TickState, raw: Vec<Chunk>, out: &Path) {
    st.markers = sim::tick::arrest_marker::Markers::from_saved(&w.game.chunk20);
    let save = |w: &mut World, st: &mut TickState, name: String| {
        for (name, count) in &st.stubs.0 {
            eprintln!("stub counter {name} {count}");
        }
        let s = w.game_save_with(raw.clone(), Some(st));
        let chunks = formats::save::write_chunks::chunks(&s);
        let path = out.join(name);
        std::fs::write(&path, formats::save::write::container(&chunks)).unwrap();
        println!("gamesave {} reached=true run=true", path.display());
    };
    state("load", &w, &st);
    if let Ok(points) = std::env::var("NG_POINTS") {
        let mut last = 0;
        for point in points.split(',') {
            let n = point.parse::<u32>().unwrap();
            assert!(n > last);
            for _ in last..n {
                assert!(run_tick(&mut w, &mut st).ran, "past week end");
                state("663ef0", &w, &st);
            }
            save(&mut w, &mut st, format!("tick{n}.bin"));
            last = n;
        }
        return;
    }

    let speed: u8 = std::env::var("NG_SPEED").unwrap().parse().unwrap();
    let weeks: u32 = std::env::var("NG_STEPS").unwrap().parse().unwrap();
    assert!(speed <= 10 && weeks > 0);
    let gangs = w.gang_count();
    assert!((1..=4).contains(&gangs));
    for i in 0..gangs {
        assert_eq!(
            week::gang_is_ai(&w, i),
            i != 0,
            "requires human gang zero only"
        );
    }
    let opts = WeekOptions {
        ai_turn: false,
        news_build: false,
        ..Default::default()
    };
    for n in 1..=weeks {
        for _ in 0..25_000 {
            if speed != 0 {
                w.game.city.g_16d8 = speed;
            }
            let report = run_tick(&mut w, &mut st);
            state("663ef0", &w, &st);
            if report.end_of_week {
                break;
            }
        }
        assert!(st.clock.end_of_week, "no week boundary");
        let report = week_turn::end_week(&mut w, &mut st, &opts);
        coverage(&report);
        state("65fa00", &w, &st);
        save(&mut w, &mut st, format!("end{n}.bin"));
        if let Some(code) = report.ending {
            println!("replay ending {code}");
            return;
        }
        st.clock.week_start = st.clock.time;
        w.game.city.g_944 = st.clock.time;
        st.clock.end_of_week = false;
        let mut marks = None;
        let steps = week::week_processing_steps(&w);
        for step in 0..steps {
            let (report, go) =
                week_turn::week_processing_step(&mut w, &mut st, &opts, step, &mut marks);
            assert!(go, "interrupted processing");
            coverage(&report);
            if step == 0 {
                // This step includes the event, FBI and police setup routines.
                state("6d6860", &w, &st);
            } else if step > steps / 2 && step - steps / 2 < gangs as u32 {
                state("6d6070", &w, &st);
            }
        }
        save(&mut w, &mut st, format!("proc{n}.bin"));
    }
}
