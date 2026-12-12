// SPDX-License-Identifier: GPL-3.0-or-later
//! Port side of tools/parity_endings.py. Read one independent original-layout case per line.
use sim::game_end::{
    check_game_end, check_game_end_with, EndInputs, Ending, GangState, HistoryRow, Objective,
};
use sim::rng::CrtRng;
use std::io::{self, BufRead, BufWriter, Write};

const GANGS: usize = 4;

fn take<T: std::str::FromStr>(words: &mut std::str::SplitWhitespace<'_>) -> T {
    words
        .next()
        .expect("missing input field")
        .parse()
        .ok()
        .expect("invalid input field")
}

fn write_result(
    out: &mut impl Write,
    ending: Ending,
    seed: u32,
    mut bonus: [i32; GANGS],
    player: usize,
) -> io::Result<()> {
    if let Some(value) = ending.gang_4e4 {
        bonus[player] = value;
    }
    write!(out, " {} {seed}", ending.code)?;
    for value in bonus {
        write!(out, " {value}")?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let mut out = BufWriter::new(io::stdout().lock());
    for row in io::stdin().lock().lines() {
        let row = row?;
        let mut words = row.split_whitespace();
        let index: u64 = take(&mut words);
        let seed = take(&mut words);
        let me: usize = take(&mut words);
        assert!(me < GANGS);
        let mut inputs = EndInputs {
            me,
            alive: Vec::with_capacity(GANGS),
            gangs: Vec::with_capacity(GANGS),
            player: Some(me),
            player_override: None,
            objective: Objective::from_byte(take(&mut words)),
            target_blocks: take(&mut words),
            target_money: take(&mut words),
            target_week: take(&mut words),
            week: take(&mut words),
            last_week: Vec::with_capacity(GANGS),
        };
        let mut bonus = [0; GANGS];
        for gang_bonus in &mut bonus {
            inputs.alive.push(take::<u8>(&mut words) != 0);
            let mut gang = GangState {
                out: take::<u8>(&mut words) != 0,
                f_4cc: take::<u8>(&mut words) != 0,
                f_4cd: take::<u8>(&mut words) != 0,
                f_4e8: take(&mut words),
                cash: take(&mut words),
                ..Default::default()
            };
            *gang_bonus = take(&mut words);
            for rival in &mut gang.rival[..GANGS] {
                *rival = take::<u8>(&mut words) != 0;
            }
            inputs.gangs.push(gang);
            inputs.last_week.push(HistoryRow {
                net_worth: take(&mut words),
                blocks: take(&mut words),
                hoods: take(&mut words),
            });
        }
        assert!(words.next().is_none(), "trailing fields in case {index}");
        let mut strict = CrtRng { holdrand: seed };
        let mut fixed = strict;
        let strict_end = check_game_end(&inputs, &mut strict);
        let fixed_end = check_game_end_with(&inputs, &mut fixed, true);
        write!(out, "{index}")?;
        write_result(&mut out, strict_end, strict.holdrand, bonus, me)?;
        write_result(&mut out, fixed_end, fixed.holdrand, bonus, me)?;
        writeln!(out)?;
    }
    out.flush()
}
