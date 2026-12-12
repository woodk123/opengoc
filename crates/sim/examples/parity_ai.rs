// SPDX-License-Identifier: GPL-3.0-or-later
//! Rust half of tools/parity_ai.py. One generated, independent input per line.
use sim::gang_ai::{diplomacy_week, job_manpower, suits_failed_orders, AiGang, Personality};
use sim::gang_ai_plan::job_min_men;
use sim::gang_ai_tree::GoalTree;
use sim::gang_ai_turn::{goal_tree, store_goal_tree, tree_turn};
use sim::gang_slots::MAX_GANGS;
use sim::rng::{draw_trace_begin, draw_trace_end, GameRng};
use sim::world::World;
use std::io::{self, BufRead};

fn scenario() -> World {
    let dir = formats::GameDir::locate(&[]).expect("game installation");
    let tables = formats::tables::Tables::load(&dir).unwrap();
    let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
    World::from_save(save, tables)
}

fn main() {
    let mut world = None;
    for (i, line) in io::stdin().lock().lines().enumerate() {
        let line = line.unwrap();
        let mut words = line.split_whitespace();
        let case = words.next().unwrap();
        let mut numbers = words.map(|s| s.parse::<i64>().unwrap());
        let mut next = || numbers.next().unwrap();
        match case {
            "diplomacy" => {
                let mut rng = GameRng::new(next() as u32);
                let mut gang = AiGang {
                    index: next() as usize,
                    personality: Personality::from_bytes(std::array::from_fn(|_| next() as u8)),
                    ..Default::default()
                };
                let mut rows = [[0; MAX_GANGS]; 4];
                for row in [&mut gang.hostility, &mut gang.last_hostility]
                    .into_iter()
                    .chain(&mut rows)
                {
                    for b in &mut row[..4] {
                        *b = next() as u8;
                    }
                }
                gang.stance = rows[gang.index];
                draw_trace_begin(i as u32, 0);
                diplomacy_week(&mut gang, &rows, &mut rng);
                draw_trace_end(rng.seed);
                print!("{}", rng.seed);
                for row in [
                    gang.hostility,
                    gang.last_hostility,
                    gang.stance,
                    gang.prev_stance,
                    gang.stance_weight,
                ] {
                    for b in &row[..4] {
                        print!(" {b}");
                    }
                }
                println!();
            }
            "job" => {
                let plans: Vec<_> = (0..next()).map(|_| (next() as u8, next() as u8)).collect();
                let (men, mask) = job_manpower(0, &plans);
                println!("{men} {} {mask}", job_min_men(&plans));
            }
            "hire" => {
                let failed = next() as u32;
                let intelligence = next() as u8;
                let skills = std::array::from_fn(|_| next() as u8);
                println!(
                    "{}",
                    u8::from(suits_failed_orders(intelligence, &skills, failed))
                );
            }
            "node" => {
                let kind = next() as u8;
                let mut t = GoalTree {
                    root: None,
                    present: [0; 61],
                    next_id: next() as u32,
                    counts: [0; 61],
                };
                let k = usize::from(kind);
                t.counts[k] = next() as i32;
                let n = t.new_node(kind);
                print!(
                    "{} {} {} {} {}",
                    n.id,
                    t.next_id,
                    t.counts[k],
                    t.present[k],
                    u64::from_le_bytes(n.data)
                );
                t.delete(n);
                println!(" {} {}", t.counts[k], t.present[k]);
            }
            "tree" => {
                let w = world.get_or_insert_with(scenario);
                let mut t = GoalTree {
                    root: None,
                    present: [0; 61],
                    next_id: 0,
                    counts: [0; 61],
                };
                let mut root = t.new_node(next() as u8);
                root.expanded = next() != 0;
                root.rerun = next() != 0;
                for _ in 0..next() {
                    let mut child = t.new_node(next() as u8);
                    child.expanded = next() != 0;
                    child.rerun = next() != 0;
                    root.children.push(child);
                }
                t.root = Some(root);
                store_goal_tree(w, 1, &t);
                let turn = tree_turn(w, 1);
                assert!(turn.unported.is_empty(), "{:?}", turn.unported);
                let t = goal_tree(w, 1);
                let root = t.root.unwrap();
                print!(
                    "{} {} {}",
                    turn.result,
                    u8::from(root.expanded),
                    root.children.len()
                );
                for c in root.children {
                    print!(" {}", c.kind);
                }
                for (p, c) in t.present.into_iter().zip(t.counts) {
                    print!(" {p} {c}");
                }
                println!();
            }
            _ => panic!("unknown input: {line}"),
        }
        assert!(numbers.next().is_none(), "trailing input: {line}");
    }
}
