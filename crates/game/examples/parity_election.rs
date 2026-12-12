// SPDX-License-Identifier: GPL-3.0-or-later
//! Port side of tools/parity_election.py. Load a private save, run the selected routine,
//! then emit the live counters, candidate identities and complete unpacked save on stdout.

#[allow(dead_code)]
#[path = "../src/edition.rs"]
mod edition;
#[allow(dead_code)]
#[path = "../src/fixes.rs"]
mod fixes;

use formats::GameDir;
use sim::world::{GameAssets, ObjData, ObjId, World};
use std::io::Write;

fn assets(g: &GameDir) -> GameAssets {
    let loc = formats::locations::parse_locations(&g.read("Graphics/Map Graphics/locations.dat").unwrap()).unwrap();
    let heads = formats::heads::parse(&g.read("Graphics/Interface/640/Heads.dat").unwrap()).unwrap();
    let people = formats::people::parse(&g.read("Graphics/PeopleSprites.dat").unwrap()).unwrap();
    let names = formats::names::parse(&formats::pack::unpack(&g.read("Data/Names/Names.dat").unwrap()).unwrap()).unwrap();
    GameAssets::from_files(&loc, &heads, &people.look_groups, &names).with_people_anims(&people)
}

fn prepare(w: &mut World, mayor: ObjId, life: &str, flags: &str) {
    if life == "none" {
        w.lists.t20 = None;
    } else {
        let ObjData::T20(t) = &mut w.obj_mut(mayor).data else {
            panic!("expected mayor")
        };
        t.base.base.base.bits_24b = life.parse().unwrap();
        t.f_b8 = 21;
    }
    let flags: Vec<u8> = flags.split(',').map(|v| v.parse().unwrap()).collect();
    assert_eq!(flags.len(), w.lists.t15.len());
    for (j, flag) in w.lists.t15.clone().into_iter().zip(flags) {
        let ObjData::T15(t) = &mut w.obj_mut(j).data else {
            panic!("expected judge")
        };
        t.f_80 = flag;
    }
    // Stale nonzero fields expose incomplete clearing, even on a save with no previous election.
    let previous = sim::election_week::Race {
        b0: 7,
        week: 3,
        hold: false,
        count: 6,
        civ: [Some(w.lists.t15[0]); 2],
        gangs: std::array::from_fn(|g| Some(w.gangs[g].boss)),
        shares: [11; 6],
    };
    sim::election_week::store(w, &previous);
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let [_, input, mode, routine, life, flags] = args.as_slice() else {
        panic!("expected SAVE MODE ROUTINE LIFE FLAGS")
    };
    let switches = match mode.as_str() {
        "strict" => vec!["--original-bugs".to_string()],
        "default" => vec![],
        _ => panic!("bad mode"),
    };
    fixes::init(&switches, edition::Edition::Legacy);
    let g = GameDir::locate(&[]).unwrap();
    let s = formats::save::parse(&std::fs::read(input).unwrap()).unwrap();
    let raw = s.raw.clone();
    let mut w = World::from_save(s, formats::tables::Tables::load(&g).unwrap())
        .after_game_load()
        .with_assets(assets(&g));
    assert_eq!(w.gang_count(), 4);
    let mayor = w.lists.t20.unwrap();
    if life != "loaded" {
        prepare(&mut w, mayor, life, flags);
    }
    match routine.as_str() {
        "control" => {}
        "week" => {
            let due = sim::police_week::mayor_week_with(&mut w, &mut |w| {
                sim::election_shares::start_world(w).unwrap();
            });
            assert_eq!(due, Some(true));
        }
        "start" => {
            sim::election_shares::start_world(&mut w).unwrap();
        }
        _ => panic!("bad routine"),
    }
    // Only detach the mayor during the direct call so the input's other references still resolve at save.
    if life == "none" {
        w.lists.t20 = Some(mayor);
    }
    let race = sim::election_week::load(&w);
    let picks = race.civ.map(|slot| {
        let Some(id) = slot else {
            assert_eq!(routine, "control");
            return -2;
        };
        if id == mayor {
            -1
        } else {
            w.lists.t15.iter().position(|&j| j == id).unwrap() as i32
        }
    });
    println!(
        "{} {} {} {} {}",
        w.rng.seed,
        w.game.city.g_16f4,
        w.lists.t15.len(),
        picks[0],
        picks[1]
    );
    let saved = w.game_save_with(raw, None);
    let bytes = formats::save::write::container(&formats::save::write_chunks::chunks(&saved));
    std::io::stdout().write_all(&bytes).unwrap();
}
