// SPDX-License-Identifier: GPL-3.0-or-later
//! Strict-mode routine adapter for tools/parity_legal.py, one synthetic case per line.
use sim::crime_events::{
    detective_week, fbi_leader_solves, fbi_starts_investigation, CrimeEvent, DetectiveFixes, Person,
};
use sim::rng::GameRng;
use sim::tick::order_chain::unwitnessed;
use sim::trial::{self, Judge, VerdictIn, COURT_CONSTS};
use std::io::{self, BufRead};

fn detective(args: &[u32]) {
    let &[seed, g, skill, payroll, timer, evidence, investigation, ref pairs @ ..] = args else {
        panic!("incomplete investigation");
    };
    assert_eq!(pairs.len() % 2, 0);
    let mut rng = GameRng::new(seed);
    let mut event = CrimeEvent::new(0x12, 1, 0, timer as u8);
    event.state = 2;
    event.evidence = evidence as i32;
    let mut people = vec![Person {
        f84: g,
        ..Default::default()
    }];
    event.perps.push(0);
    for pair in pairs.chunks_exact(2) {
        let mut p = Person {
            witness: true,
            ..Default::default()
        };
        p.hostility[g as usize] = pair[0] as u8;
        p.fear[g as usize] = pair[1] as u8;
        event.witnesses.push(people.len());
        people.push(p);
    }
    let officer = people.len();
    event.investigator = Some(officer);
    detective_week(
        &mut event,
        &mut people,
        officer,
        skill as u8,
        |gang| payroll & (1 << gang) != 0,
        investigation as u8,
        &mut rng,
        DetectiveFixes::default(),
    );
    print!(
        "{} {} {} {}",
        rng.seed, event.state, event.timer, event.evidence as u32
    );
    for p in &people[1..] {
        let flags = if p.witness {
            0x1e011
        } else {
            unwitnessed(0x1e011)
        };
        print!(" {flags}");
    }
    for id in event.witnesses {
        print!(" {}", id - 1);
    }
    println!();
}

fn verdict(args: &[u32]) {
    let &[seed, _police, g, state, weight, lawyer, assigned, count, ref fields @ ..] = args else {
        panic!("incomplete verdict");
    };
    let mut rng = GameRng::new(seed);
    let mut judges = Vec::new();
    let (staff, jury) = fields.split_at(count as usize * 3);
    for rec in staff.chunks_exact(3) {
        let mut j = Judge::default();
        j.cases[0] = rec[0] as i32;
        j.strictness = rec[1] as u8;
        j.hostility[g as usize] = rec[2] as u8;
        judges.push(j);
    }
    let jury: Vec<_> = jury
        .iter()
        .map(|&h| {
            let mut hostility = [0; sim::gang_slots::MAX_GANGS];
            hostility[g as usize] = h as u8;
            hostility
        })
        .collect();
    let input = VerdictIn {
        found: true,
        event_state: state as u8,
        accused_gang: Some(g as u8),
        jury: &jury,
        judge: assigned.checked_sub(1).map(|j| judges[j as usize]),
        weight: weight as i32,
        lawyer: u8::try_from(lawyer).ok(),
    };
    let (code, picked) = trial::verdict(&input, &judges, &COURT_CONSTS, &mut rng);
    println!(
        "{} {} {}",
        rng.seed,
        code,
        picked.map_or(assigned, |i| i as u32 + 1)
    );
}

fn fbi(args: &[u32]) {
    let &[seed, pending, racket, skill, evidence, inc, af, b5] = args else {
        panic!("incomplete FBI operation");
    };
    let mut rng = GameRng::new(seed);
    let test = if pending == 1 {
        fbi_starts_investigation
    } else {
        fbi_leader_solves
    };
    let kind = if racket == 1 { 0x2e } else { 0x25 };
    let runner = (racket == 1).then_some((inc as i32, af as u8, b5 as u8));
    let pass = test(kind, skill as u8, evidence as i32, runner, &mut rng);
    println!("{} {}", rng.seed, u8::from(pass));
}

fn main() {
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut words = line.split_whitespace();
        let name = words.next().expect("routine");
        let args: Vec<_> = words.map(|x| x.parse().unwrap()).collect();
        match name {
            "detective" => detective(&args),
            "verdict" => verdict(&args),
            "fbi" => fbi(&args),
            _ => panic!("unknown routine {name}"),
        }
    }
}
