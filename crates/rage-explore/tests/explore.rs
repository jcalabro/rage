//! The lock-free parts under every thread schedule that can change the outcome, including loads
//! that return older values where the memory model allows it.
#![no_std]
#![no_main]

use core::fmt::Write as _;

use carbyne_alloc::{Arena, MapConfig, MemoryMap};
use carbyne_sim::concur::{Config, Execution, MemoryModel, Strategy, explore};
use carbyne_sys::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use carbyne_sys::{ProcessArgs, write_stderr_all};
use rage_core::{Move, Square, Text};
use rage_os::{Inbox, Line, Read, Signal};
use rage_search::{Answer, Bound, CLUSTER_WORDS, Entry, HashTable};

carbyne_sys::entry!(main);

type Scenario = fn(&mut Execution<'_>) -> Result<(), &'static str>;

fn main(args: ProcessArgs) -> i32 {
    let config = MapConfig::for_args(&args);
    let Ok(mut map) = MemoryMap::with_config(64 << 20, config) else {
        return 1;
    };
    let scenarios: &[(&'static str, &[&'static str], Scenario)] = &[
        (
            "entries are never mixed up",
            &["first", "second", "reader"],
            mixed_entries,
        ),
        (
            "two writers of one position",
            &["first", "second", "reader"],
            same_position,
        ),
        (
            "the answer is one that was given",
            &["search", "clock"],
            published_answer,
        ),
        ("no wake-up is lost", &["search", "clock"], no_lost_wake_up),
        ("input arrives", &["reader", "engine"], |exec| {
            input(exec, b"a\n")
        }),
    ];
    // The largest cases take many seconds, too long for the check before every commit.
    let every = args.arg(1) == Some(b"all");
    let mut failed = 0;
    for (name, threads, scenario) in scenarios {
        for model in [MemoryModel::SeqCst, MemoryModel::Weak] {
            let large = name.starts_with("entries") || name.starts_with("input");
            if large && model == MemoryModel::Weak && !every {
                continue;
            }
            failed += i32::from(!run(
                &mut map.arena(),
                name,
                threads,
                (model, Strategy::Dpor),
                *scenario,
            ));
        }
    }
    // Longer than the ring, so that both sides have to wait for each other. That has too many
    // schedules to try them all.
    let some = Strategy::Pct {
        seed: 1,
        executions: 20_000,
        depth: 4,
    };
    failed += i32::from(!run(
        &mut map.arena(),
        "input goes round the ring",
        &["reader", "engine"],
        (MemoryModel::Weak, some),
        |exec| input(exec, b"position startpos\n"),
    ));
    failed.min(1)
}

fn run(
    arena: &mut Arena<'_>,
    name: &'static str,
    threads: &[&'static str],
    (model, strategy): (MemoryModel, Strategy<'_>),
    scenario: Scenario,
) -> bool {
    let exhaustive = matches!(strategy, Strategy::Dpor);
    let mut config = Config::new(name, threads, model, strategy);
    config.max_branches = 4096;
    let mut text = Text::<4096>::new();
    let passed = match explore(arena, &config, |_, exec| scenario(exec)) {
        Ok(summary) => {
            let wrote = writeln!(
                text,
                "explore: {name}, {}: {} schedules, {} stale reads, {} ms",
                model.name(),
                summary.executions,
                summary.stale_reads,
                summary.elapsed_ns / 1_000_000
            );
            (summary.exhausted || !exhaustive) && wrote.is_ok()
        }
        Err(failure) => {
            // The explanation can be longer than the buffer; its start says what went wrong.
            match write!(text, "FAIL {name}, {}: {failure}", model.name()) {
                Ok(()) | Err(_) => false,
            }
        }
    };
    match write_stderr_all(text.as_bytes()) {
        Ok(()) | Err(_) => passed,
    }
}

const fn entry(depth: i32, score: i32, from: u8) -> Entry {
    Entry {
        best: Move::normal(Square::at(from, 1), Square::at(from, 3)),
        score,
        eval: score + 1,
        depth,
        bound: Bound::Exact,
        on_pv: false,
    }
}

fn same(found: &Entry, stored: &Entry) -> bool {
    (found.best, found.score, found.eval, found.depth)
        == (stored.best, stored.score, stored.eval, stored.depth)
}

/// A table of one cluster in which all but one slot are worth more than what the threads store,
/// so that both writers fight for the last slot.
fn crowded(words: &[AtomicU64]) -> HashTable<'_> {
    let table = HashTable::new(words);
    for key in 1..=3 {
        table.store(key, 0, entry(90, 7, 0));
    }
    table
}

fn mixed_entries(exec: &mut Execution<'_>) -> Result<(), &'static str> {
    let words = [const { AtomicU64::new(0) }; CLUSTER_WORDS];
    let table = crowded(&words);
    let (first, second) = (entry(5, 100, 1), entry(6, -200, 2));
    exec.run(&mut [
        &mut || {
            table.store(10, 0, first);
            Ok(())
        },
        &mut || {
            table.store(11, 0, second);
            Ok(())
        },
        // By symmetry it is enough to look for one of the two.
        &mut || match table.probe(10, 0) {
            Some(found) if !same(&found, &first) => {
                Err("an entry of one position was returned for another")
            }
            _ => Ok(()),
        },
    ])
}

fn same_position(exec: &mut Execution<'_>) -> Result<(), &'static str> {
    let words = [const { AtomicU64::new(0) }; CLUSTER_WORDS];
    let table = crowded(&words);
    let (first, second) = (entry(5, 100, 1), entry(6, -200, 2));
    exec.run(&mut [
        &mut || {
            table.store(10, 0, first);
            Ok(())
        },
        &mut || {
            table.store(10, 0, second);
            Ok(())
        },
        &mut || match table.probe(10, 0) {
            Some(found) if !same(&found, &first) && !same(&found, &second) => {
                Err("an entry that nobody stored")
            }
            _ => Ok(()),
        },
    ])
}

fn published_answer(exec: &mut Execution<'_>) -> Result<(), &'static str> {
    let answer = Answer::new();
    let given = [
        entry(1, 0, 1).best,
        entry(1, 0, 2).best,
        entry(1, 0, 3).best,
    ];
    let [a, b, c] = given;
    answer.publish(a, b);
    exec.run(&mut [
        &mut || {
            answer.publish(b, c);
            answer.publish(c, a);
            Ok(())
        },
        &mut || match answer.get() {
            pair if pair == (a, b) || pair == (b, c) || pair == (c, a) => Ok(()),
            _ => Err("half of one answer and half of another"),
        },
    ])
}

/// How the clock thread waits for the search to end. A lost wake-up shows as a deadlock.
fn no_lost_wake_up(exec: &mut Execution<'_>) -> Result<(), &'static str> {
    let (signal, done) = (Signal::new(), AtomicBool::new(false));
    exec.run(&mut [
        &mut || {
            done.store(true, Ordering::Release);
            signal.raise();
            Ok(())
        },
        &mut || {
            loop {
                let seen = signal.current();
                if done.load(Ordering::Acquire) {
                    return Ok(());
                }
                signal.wait(seen, None);
            }
        },
    ])
}

/// One line of input followed by the end.
fn input(exec: &mut Execution<'_>, sent: &[u8]) -> Result<(), &'static str> {
    let ring = [const { AtomicU64::new(0) }; 1];
    let inbox = Inbox::new(&ring);
    let mut bytes = [0_u8; 32];
    let mut line = Line::new(&mut bytes);
    exec.run(&mut [
        &mut || {
            inbox.push(sent);
            inbox.close();
            Ok(())
        },
        &mut || {
            let mut lines = 0;
            loop {
                let seen = inbox.signal().current();
                match inbox.read_line(&mut line) {
                    Read::Line if line.as_bytes() == sent.trim_ascii_end() => lines += 1,
                    Read::Line | Read::TooLong => return Err("a line that was never sent"),
                    Read::Nothing => inbox.signal().wait(seen, None),
                    Read::Closed if lines == 1 => return Ok(()),
                    Read::Closed => return Err("the line was lost"),
                }
            }
        },
    ])
}
