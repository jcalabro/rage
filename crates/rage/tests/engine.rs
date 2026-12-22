//! End-to-end checks: conversations with the engine binary.
//!
//! Many of them replay a failure that some other engine is known to have had.
#![no_std]
#![no_main]

use core::fmt::Write as _;
use core::sync::atomic::{AtomicBool, Ordering};

use carbyne_runtime::thread::{ThreadConfig, scope};
use carbyne_sys::os::signal::{Signal as OsSignal, send_to_process};
use carbyne_sys::{ProcessArgs, monotonic_nanos};
use rage_core::{MoveList, Position, Text};
use rage_os::{Child, Lines, Signal, ignore_broken_pipes, lazy_map, lazy_stack, pause, read_file};
use rage_testkit::{Failed, Outcome, Rng, Test, Tester, run};

carbyne_sys::entry!(main);

fn main(args: ProcessArgs) -> i32 {
    ignore_broken_pipes();
    macro_rules! list {
        ($($name:ident),* $(,)?) => {
            &[$(Test { name: stringify!($name), run: $name }),*]
        };
    }
    run(
        args,
        "engine",
        list![
            introduces_itself,
            game_of_twenty_thousand_plies,
            impossible_positions,
            illegal_moves_in_the_list,
            stop_in_the_same_write_as_go,
            instant_ponderhit,
            pondering_waits_for_the_gui,
            infinite_waits_for_stop,
            hasty_commands,
            no_time_left,
            fixed_time_is_kept,
            finished_games,
            answers_while_searching,
            commands_during_a_search_wait,
            absurd_numbers,
            absurd_options,
            only_the_moves_asked_for,
            chess960_castling,
            many_new_games,
            threads_come_and_go,
            leaves_when_told,
            leaves_when_input_ends,
            endgame_tables_win_the_game,
            folders_without_tables,
            opening_book,
            another_network,
            survives_a_crash_while_searching,
            survives_a_crash_while_idle,
            survives_many_crashes,
            survives_random_sessions,
        ],
    )
}

const ENGINE: &str = env!("CARGO_BIN_EXE_rage-chess");
/// Longer than any test should take, even on a busy machine.
const PATIENCE: u64 = 30_000_000_000;

type Answer = Text<512>;

/// A conversation with one engine process.
struct Talk<'t> {
    t: &'t Tester,
    child: Child,
    lines: Lines<{ 16 << 10 }>,
}

/// Starts the engine and holds a conversation. An engine that falls silent is killed, which
/// fails the test instead of blocking it.
fn talk(t: &Tester, body: impl FnOnce(&mut Talk<'_>) -> Outcome) -> Outcome {
    let started = Child::start(t.args(), ENGINE.as_bytes(), &[ENGINE.as_bytes()]);
    let (Some(child), Some(mut stack)) = (started, lazy_stack(64 << 10, t.args().page_size()))
    else {
        return t.fail(format_args!("the engine does not start"));
    };
    let pid = child.pid();
    let (over, signal) = (AtomicBool::new(false), Signal::new());
    scope(|s| {
        let seen = signal.current();
        let (over, signal) = (&over, &signal);
        let guard = s.spawn(&mut stack, ThreadConfig::new(), move || {
            signal.wait(seen, Some(PATIENCE));
            if !over.load(Ordering::Acquire) {
                kill(pid);
            }
        });
        let mut talk = Talk {
            t,
            child,
            lines: Lines::new(),
        };
        let outcome = body(&mut talk);
        over.store(true, Ordering::Release);
        signal.raise();
        if guard.is_err() {
            t.fail(format_args!("no thread"))
        } else {
            outcome
        }
    })
}

fn kill(pid: u32) {
    match send_to_process(pid, OsSignal::Kill) {
        Ok(()) | Err(_) => {}
    }
}

fn now() -> u64 {
    monotonic_nanos().unwrap_or(0)
}

impl Talk<'_> {
    fn tell(&self, text: &str) {
        self.child.send(text.as_bytes());
    }

    /// The next line.
    fn hear(&mut self) -> Result<Answer, Failed> {
        let mut answer = Answer::new();
        let Some(line) = self.lines.next(self.child.output()) else {
            return Err(self.t.failed(format_args!("the engine fell silent")));
        };
        for byte in line.iter().take(512) {
            answer.push(*byte);
        }
        Ok(answer)
    }

    /// Skips lines until one starts like this.
    fn wait_for(&mut self, start: &str) -> Result<Answer, Failed> {
        loop {
            let line = self.hear()?;
            if line.as_str().starts_with(start) {
                return Ok(line);
            }
        }
    }

    fn ask(&mut self, text: &str, start: &str) -> Result<Answer, Failed> {
        self.tell(text);
        self.wait_for(start)
    }

    /// Asks for a move in a position given as FEN and checks that it is legal there.
    fn move_in(&mut self, fen: &str, go: &str) -> Outcome {
        let mut line = Text::<256>::new();
        self.t.ensure(
            write!(line, "position fen {fen}\n{go}\n").is_ok(),
            format_args!("the line is too long"),
        )?;
        let answer = self.ask(line.as_str(), "bestmove")?;
        self.legal(fen, &answer)
    }

    fn legal(&self, fen: &str, answer: &Answer) -> Outcome {
        let position = Position::from_fen(fen.as_bytes())
            .map_err(|error| self.t.failed(format_args!("{fen}: {error}")))?;
        self.t.ensure(
            position.parse_uci(best(answer).as_bytes()).is_some(),
            format_args!("{fen}: {answer} is not legal"),
        )
    }

    /// Nothing may be waiting: the next thing we hear is the answer to `isready`.
    fn is_quiet(&mut self) -> Outcome {
        self.tell("isready\n");
        loop {
            let line = self.hear()?;
            if line.as_str() == "readyok" {
                return Ok(());
            }
            self.t.ensure(
                !line.as_str().starts_with("bestmove"),
                format_args!("answered without being asked: {line}"),
            )?;
        }
    }

    /// The process that does the work.
    fn worker(&self) -> Result<u32, Failed> {
        let mut path = Text::<64>::new();
        let pid = self.child.pid();
        let mut buffer = [0; 64];
        for _ in 0..1000 {
            path.clear();
            // The kernel lists children by the thread that started them; all are the main one.
            if write!(path, "/proc/{pid}/task/{pid}/children").is_ok()
                && let Some(text) = read_file(path.as_bytes(), &mut buffer)
                && let Ok(text) = str::from_utf8(text)
                && let Some(Ok(worker)) = text.split_ascii_whitespace().next().map(str::parse)
            {
                return Ok(worker);
            }
            pause(1_000_000);
        }
        Err(self.t.failed(format_args!("no worker process")))
    }

    /// Whether the engine has ended on its own accord.
    fn has_left(&mut self) -> Outcome {
        let start = now();
        while self.lines.next(self.child.output()).is_some() {}
        let spent = (now() - start) / 1_000_000;
        self.t
            .ensure(spent < 5000, format_args!("leaving took {spent} ms"))
    }
}

fn best(answer: &Answer) -> &str {
    answer.as_str().split(' ').nth(1).unwrap_or_default()
}

const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

fn introduces_itself(t: &Tester) -> Outcome {
    talk(t, |e| {
        e.tell("uci\n");
        let first = e.hear()?;
        t.ensure(
            first.as_str().starts_with("id name rage"),
            format_args!("{first}"),
        )?;
        let mut options = 0;
        loop {
            let line = e.hear()?;
            if line.as_str() == "uciok" {
                break;
            }
            options += u32::from(line.as_str().starts_with("option name "));
        }
        t.same(&options, &16, format_args!("options"))?;
        e.is_quiet()
    })
}

/// Fixed limits on the length of a game ended real games of other engines.
fn game_of_twenty_thousand_plies(t: &Tester) -> Outcome {
    let bytes = 5 * 20_000 + 64;
    let Ok(mut map) = lazy_map(bytes, t.args().page_size(), false) else {
        return t.fail(format_args!("no memory"));
    };
    let Ok(line) = map.arena().alloc_zeroed::<u8>(bytes) else {
        return t.fail(format_args!("no memory"));
    };
    let shuffle = b" g1f3 g8f6 f3g1 f6g8".iter().cycle().take(5 * 20_000);
    let text = b"position startpos moves".iter().chain(shuffle);
    let mut len = 0;
    for (slot, byte) in line.iter_mut().zip(text) {
        *slot = *byte;
        len += 1;
    }
    talk(t, |e| {
        e.child.send(line.get(..len).unwrap_or_default());
        let answer = e.ask("\ngo nodes 5000\n", "bestmove")?;
        e.legal(START, &answer)?;
        e.is_quiet()
    })
}

fn impossible_positions(t: &Tester) -> Outcome {
    talk(t, |e| {
        for fen in [
            "",
            "8/8/8/8/8/8/8/8 w - - 0 1",
            "4k3/8/8/8/8/8/8/8 w - - 0 1",
            "rnbqkbnr/pppppppp/pppppppp/8/8/PPPPPPPP/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "rnbqkbnr/pppppppp/9/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "4k3/8/8/8/8/8/4R3/4K3 w - - 0 1",
            "QQQQQQQQ/Q6Q/Q6Q/Q6Q/Q6Q/QQ5Q/ppQ4Q/kNQQQQQK w - - 0 1",
        ] {
            let mut line = Text::<256>::new();
            t.ensure(
                writeln!(line, "position fen {fen}").is_ok(),
                format_args!("too long"),
            )?;
            let _ = e.ask(line.as_str(), "info string")?;
            let answer = e.ask("go depth 3\n", "bestmove")?;
            t.same(&answer.as_str(), &"bestmove 0000", format_args!("{fen}"))?;
        }
        // It recovers with the next good position.
        e.move_in(START, "go nodes 1000")
    })
}

fn illegal_moves_in_the_list(t: &Tester) -> Outcome {
    talk(t, |e| {
        let _ = e.ask(
            "position startpos moves e2e4 e7e5 e1e3\n",
            "info string illegal move: e1e3",
        )?;
        let answer = e.ask("go depth 3\n", "bestmove")?;
        t.same(&answer.as_str(), &"bestmove 0000", format_args!("no guess"))?;
        e.move_in(START, "go nodes 1000")
    })
}

fn stop_in_the_same_write_as_go(t: &Tester) -> Outcome {
    talk(t, |e| {
        for _ in 0..200 {
            let start = now();
            let answer = e.ask("position startpos\ngo infinite\nstop\n", "bestmove")?;
            e.legal(START, &answer)?;
            let spent = (now() - start) / 1_000_000;
            t.ensure(spent < 2000, format_args!("stopping took {spent} ms"))?;
        }
        e.is_quiet()
    })
}

fn instant_ponderhit(t: &Tester) -> Outcome {
    talk(t, |e| {
        for _ in 0..100 {
            let go = "position startpos\ngo ponder wtime 200 btime 200\nponderhit\n";
            let answer = e.ask(go, "bestmove")?;
            e.legal(START, &answer)?;
        }
        e.is_quiet()
    })
}

fn pondering_waits_for_the_gui(t: &Tester) -> Outcome {
    talk(t, |e| {
        // Mate in one ends the search at once, but not the pondering.
        let mated = "position fen 6k1/5ppp/8/8/8/8/8/K2R4 w - - 0 1\n";
        for ending in ["ponderhit\n", "stop\n"] {
            e.tell(mated);
            e.tell("go ponder depth 4 wtime 60000 btime 60000\n");
            pause(30_000_000);
            e.is_quiet()?;
            let answer = e.ask(ending, "bestmove")?;
            t.same(&best(&answer), &"d1d8", format_args!("after {ending:?}"))?;
        }
        e.is_quiet()
    })
}

fn infinite_waits_for_stop(t: &Tester) -> Outcome {
    talk(t, |e| {
        // One legal move and a depth limit: the search ends at once, the answer has to wait.
        e.tell("position fen 7k/8/8/8/8/8/6q1/7K w - - 0 1\ngo infinite depth 3\n");
        pause(30_000_000);
        e.is_quiet()?;
        let answer = e.ask("stop\n", "bestmove")?;
        t.same(&best(&answer), &"h1g2", format_args!("the only move"))?;
        e.is_quiet()
    })
}

/// Commands for a search that has not begun, because another one is still running.
fn hasty_commands(t: &Tester) -> Outcome {
    for (lines, answers) in [
        ("go movetime 20\ngo infinite\nstop\n", 2),
        ("go infinite\ngo infinite\nstop\n", 2),
        ("go infinite\ngo infinite\ngo infinite\nstop\n", 3),
        ("go movetime 20\ngo ponder movetime 20\nponderhit\n", 2),
        (
            "go ponder movetime 20\ngo ponder movetime 20\nponderhit\n",
            2,
        ),
        (
            "go infinite\nposition startpos moves e2e4\ngo infinite\nisready\nstop\n",
            2,
        ),
    ] {
        talk(t, |e| {
            e.tell(lines);
            for _ in 0..answers {
                let _ = e.wait_for("bestmove")?;
            }
            e.is_quiet()
        })?;
    }
    Ok(())
}

fn no_time_left(t: &Tester) -> Outcome {
    talk(t, |e| {
        for go in [
            "go wtime 0 btime 0",
            "go wtime -500 btime 1000",
            "go wtime 1 btime 1",
            "go wtime 5 btime 5 winc 0 binc 0 movestogo 40",
            "go movetime 0",
            "go movetime -7",
            "go movetime 1",
        ] {
            let start = now();
            e.move_in(START, go)?;
            let spent = (now() - start) / 1_000_000;
            t.ensure(spent < 1000, format_args!("{go} took {spent} ms"))?;
        }
        e.is_quiet()
    })
}

fn fixed_time_is_kept(t: &Tester) -> Outcome {
    talk(t, |e| {
        e.tell("isready\n");
        let _ = e.wait_for("readyok")?;
        let start = now();
        e.move_in(START, "go movetime 200")?;
        let spent = (now() - start) / 1_000_000;
        // The machine may be busy, so only the lower limit is tight.
        t.ensure(
            (180..1200).contains(&spent),
            format_args!("200 ms took {spent}"),
        )
    })
}

fn finished_games(t: &Tester) -> Outcome {
    talk(t, |e| {
        for fen in [
            "7k/5Q2/6K1/8/8/8/8/8 b - - 0 1",
            "7k/6Q1/6K1/8/8/8/8/8 b - - 0 1",
        ] {
            for go in ["go depth 5", "go wtime 1000 btime 1000"] {
                let mut line = Text::<256>::new();
                t.ensure(
                    write!(line, "position fen {fen}\n{go}\n").is_ok(),
                    format_args!("too long"),
                )?;
                let answer = e.ask(line.as_str(), "bestmove")?;
                t.same(&answer.as_str(), &"bestmove 0000", format_args!("{fen}"))?;
            }
        }
        // A bare king each, a draw already, still needs a move.
        e.move_in("4k3/8/8/8/8/8/8/4K3 w - - 0 1", "go depth 8")?;
        e.move_in("4k3/8/8/8/8/8/4R3/4K3 b - - 100 150", "go depth 8")
    })
}

fn answers_while_searching(t: &Tester) -> Outcome {
    talk(t, |e| {
        e.tell("position startpos\ngo infinite\n");
        for _ in 0..50 {
            let start = now();
            let _ = e.ask("isready\n", "readyok")?;
            let spent = (now() - start) / 1_000_000;
            t.ensure(spent < 500, format_args!("readyok took {spent} ms"))?;
        }
        let answer = e.ask("stop\n", "bestmove")?;
        e.legal(START, &answer)?;
        e.is_quiet()
    })
}

fn commands_during_a_search_wait(t: &Tester) -> Outcome {
    let other = "4k3/8/8/8/8/8/3R4/4K3 w - - 0 1";
    talk(t, |e| {
        e.tell("position startpos\ngo infinite\n");
        e.tell("setoption name Hash value 2\nposition fen 4k3/8/8/8/8/8/3R4/4K3 w - - 0 1\n");
        e.tell("go nodes 2000\n");
        let first = e.ask("stop\n", "bestmove")?;
        e.legal(START, &first)?;
        let second = e.wait_for("bestmove")?;
        e.legal(other, &second)?;
        e.is_quiet()
    })
}

fn absurd_numbers(t: &Tester) -> Outcome {
    talk(t, |e| {
        for go in [
            "go depth 99999999999999999999 nodes 3000",
            "go depth -3",
            "go depth 0",
            "go nodes 0",
            "go nodes -1",
            "go movestogo 0 wtime 50 btime 50",
            "go movestogo 4000000000 wtime 50 btime 50",
            "go wtime 9223372036854775807 btime 9223372036854775807 nodes 3000",
            "go wtime 50 btime 50 winc 9223372036854775807 binc 9223372036854775807 nodes 3000",
            "go mate 0 nodes 3000",
            "go mate 1000000 nodes 3000",
            "go depth nodes 3000",
            "go wtime btime winc nodes 3000",
        ] {
            e.move_in(START, go)?;
        }
        e.is_quiet()
    })
}

fn absurd_options(t: &Tester) -> Outcome {
    talk(t, |e| {
        // More memory than any machine has: whatever is there is used, and it still plays.
        e.tell("setoption name Hash value 33554432\nsetoption name Hash value 0\n");
        e.tell("setoption name Hash value -5\nsetoption name Threads value 0\n");
        e.tell("setoption name MultiPV value 1000\nsetoption name Move Overhead value 99999\n");
        e.move_in(START, "go wtime 100 btime 100")?;
        let _ = e.ask("setoption name Hash value many\n", "info string")?;
        let _ = e.ask("setoption name Nonsense value 3\n", "info string")?;
        let _ = e.ask("setoption\n", "info string")?;
        let _ = e.ask("setoption name\n", "info string")?;
        e.move_in(START, "go nodes 1000")
    })
}

fn only_the_moves_asked_for(t: &Tester) -> Outcome {
    talk(t, |e| {
        let answer = e.ask(
            "position startpos\ngo depth 6 searchmoves a2a3 h2h4\n",
            "bestmove",
        )?;
        t.ensure(
            matches!(best(&answer), "a2a3" | "h2h4"),
            format_args!("{answer}"),
        )?;
        // Nonsense restrictions are no restriction.
        let answer = e.ask("go depth 3 searchmoves e2e5\n", "bestmove")?;
        e.legal(START, &answer)
    })
}

fn chess960_castling(t: &Tester) -> Outcome {
    let fen = "4k3/8/8/8/8/8/8/R3K2R w KQ - 0 1";
    talk(t, |e| {
        let ask = "go depth 1 searchmoves e1g1\n";
        e.tell("position fen 4k3/8/8/8/8/8/8/R3K2R w KQ - 0 1\n");
        t.same(
            &best(&e.ask(ask, "bestmove")?),
            &"e1g1",
            format_args!("standard"),
        )?;
        e.tell("setoption name UCI_Chess960 value true\n");
        t.same(
            &best(&e.ask(ask, "bestmove")?),
            &"e1h1",
            format_args!("Chess960"),
        )?;
        e.move_in(fen, "go nodes 1000")
    })
}

fn many_new_games(t: &Tester) -> Outcome {
    talk(t, |e| {
        for _ in 0..50 {
            let _ = e.ask("ucinewgame\nisready\n", "readyok")?;
            e.move_in(START, "go nodes 200")?;
        }
        Ok(())
    })
}

fn threads_come_and_go(t: &Tester) -> Outcome {
    talk(t, |e| {
        for threads in [4, 1, 16, 2] {
            let mut line = Text::<64>::new();
            t.ensure(
                writeln!(line, "setoption name Threads value {threads}").is_ok(),
                format_args!("too long"),
            )?;
            e.tell(line.as_str());
            e.move_in(START, "go movetime 30")?;
            e.move_in(
                "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
                "go depth 7",
            )?;
        }
        e.is_quiet()
    })
}

fn leaves_when_told(t: &Tester) -> Outcome {
    talk(t, |e| {
        e.tell("quit\n");
        e.has_left()
    })?;
    talk(t, |e| {
        e.tell("position startpos\ngo infinite\nquit\n");
        e.has_left()
    })
}

fn leaves_when_input_ends(t: &Tester) -> Outcome {
    talk(t, |e| {
        e.child.close_input();
        e.has_left()
    })?;
    talk(t, |e| {
        e.tell("position startpos\ngo infinite\n");
        e.child.close_input();
        e.has_left()
    })
}

const TABLES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../rage-tb/tests/data");

/// With tables the engine has to mate from any won position before the 50-move rule strikes,
/// however little it searches.
fn endgame_tables_win_the_game(t: &Tester) -> Outcome {
    talk(t, |e| {
        let mut line = Text::<4096>::new();
        let good = write!(line, "setoption name SyzygyPath value {TABLES}\nisready\n").is_ok();
        t.ensure(good, format_args!("the path is too long"))?;
        let found = e.ask(line.as_str(), "info string")?;
        t.ensure(
            found.as_str().starts_with("info string 8 endgame tables"),
            format_args!("{found}"),
        )?;
        for fen in [
            "8/8/8/8/8/2k5/8/K6R w - - 0 1",
            "8/8/8/3k4/8/8/8/K6Q b - - 0 1",
            "8/8/8/4k3/8/4K3/4P3/8 b - - 0 1",
        ] {
            let Ok(mut position) = Position::from_fen(fen.as_bytes()) else {
                return t.fail(format_args!("bad position {fen}"));
            };
            let mut game = Text::<4096>::new();
            let mut wrote = write!(game, "position fen {fen} moves");
            while !MoveList::legal(&position).is_empty() {
                t.ensure(
                    position.halfmoves() < 100 && wrote.is_ok(),
                    format_args!("no progress: {game}"),
                )?;
                e.tell(game.as_str());
                let answer = e.ask("\ngo nodes 30\n", "bestmove")?;
                let Some(m) = position.parse_uci(best(&answer).as_bytes()) else {
                    return t.fail(format_args!("{answer} is not legal: {game}"));
                };
                wrote = write!(game, " {}", best(&answer));
                position = position.play(m);
            }
            t.ensure(position.in_check(), format_args!("not won: {game}"))?;
        }
        Ok(())
    })
}

fn opening_book(t: &Tester) -> Outcome {
    talk(t, |e| {
        let mut line = Text::<4096>::new();
        let good = write!(
            line,
            "setoption name BookFile value {TABLES}/tiny.book\nsetoption name OwnBook value true\n"
        );
        t.ensure(good.is_ok(), format_args!("the path is too long"))?;
        e.tell(line.as_str());
        let from_book = "info string from the opening book";
        // The book answers when a move is wanted, and never when something else is.
        let _ = e.ask("isready\n", "readyok")?;
        let answer = e.ask("position startpos\ngo movetime 10\n", "info")?;
        t.same(&answer.as_str(), &from_book, format_args!("known"))?;
        let _ = e.wait_for("bestmove")?;
        for go in ["go infinite\nstop\n", "go nodes 10 searchmoves a2a3\n"] {
            let answer = e.ask(go, "info")?;
            t.ensure(answer.as_str() != from_book, format_args!("{go}"))?;
            let _ = e.wait_for("bestmove")?;
        }
        e.is_quiet()?;
        // Not a book, and no file at all.
        for path in ["README.md", "nothing"] {
            line.clear();
            let good = write!(
                line,
                "setoption name BookFile value {TABLES}/{path}\nisready\n"
            );
            t.ensure(good.is_ok(), format_args!("the path is too long"))?;
            let _ = e.ask(line.as_str(), "info string")?;
            let answer = e.ask("position startpos\ngo nodes 10\n", "info")?;
            t.ensure(answer.as_str() != from_book, format_args!("{path}"))?;
            let _ = e.wait_for("bestmove")?;
        }
        Ok(())
    })
}

fn another_network(t: &Tester) -> Outcome {
    talk(t, |e| {
        let built_in = e.ask("position startpos\neval\n", "static evaluation")?;
        // The same network from a file, something else, nothing, and the built-in one again.
        for (path, reply) in [
            (env!("RAGE_NET"), "info string using another network"),
            (
                concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
                "info string",
            ),
            ("/no/such/file", "info string cannot read"),
            ("/dev/zero", "info string"),
            ("<empty>", "readyok"),
        ] {
            let mut line = Text::<4096>::new();
            let good = write!(line, "setoption name EvalFile value {path}\nisready\n");
            t.ensure(good.is_ok(), format_args!("the path is too long"))?;
            let _ = e.ask(line.as_str(), reply)?;
            let value = e.ask("eval\n", "static evaluation")?;
            t.same(&value.as_str(), &built_in.as_str(), format_args!("{path}"))?;
        }
        e.move_in("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1", "go nodes 1000")
    })
}

fn folders_without_tables(t: &Tester) -> Outcome {
    talk(t, |e| {
        for path in ["/no/such/folder", "/dev/null:::/etc", "<empty>", ""] {
            let mut line = Text::<256>::new();
            let good = write!(line, "setoption name SyzygyPath value {path}\nisready\n").is_ok();
            t.ensure(good, format_args!("the path is too long"))?;
            let _ = e.ask(line.as_str(), "readyok")?;
            e.move_in("8/8/8/8/8/2k5/8/K6R w - - 0 1", "go nodes 100")?;
        }
        Ok(())
    })
}

fn survives_a_crash_while_searching(t: &Tester) -> Outcome {
    let fen = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";
    let mut line = Text::<256>::new();
    t.ensure(
        writeln!(line, "position fen {fen}").is_ok(),
        format_args!("too long"),
    )?;
    talk(t, |e| {
        e.tell("setoption name UCI_Chess960 value true\nsetoption name Hash value 3\n");
        e.tell(line.as_str());
        // With some progress shown, the best move shown is played.
        e.tell("go infinite\n");
        let worker = e.worker()?;
        let shown = e.wait_for("info depth 1")?;
        let _ = shown;
        kill(worker);
        let answer = e.wait_for("bestmove")?;
        e.legal(fen, &answer)?;
        // The new worker has the options and the position.
        let answer = e.ask("go depth 1 searchmoves e1g1\n", "bestmove")?;
        t.same(&best(&answer), &"e1h1", format_args!("after the restart"))?;
        // Without any progress a sensible move is played all the same.
        e.tell("go infinite\n");
        kill(e.worker()?);
        // The worker may have died before it was asked. Then its successor is searching, and
        // rightly does so until it is stopped.
        let answer = e.ask("stop\n", "bestmove")?;
        e.legal(fen, &answer)?;
        e.is_quiet()
    })
}

fn survives_a_crash_while_idle(t: &Tester) -> Outcome {
    talk(t, |e| {
        let _ = e.ask("isready\n", "readyok")?;
        kill(e.worker()?);
        let _ = e.ask("isready\n", "readyok")?;
        kill(e.worker()?);
        let _ = e.ask("uci\n", "uciok")?;
        kill(e.worker()?);
        e.move_in(START, "go nodes 1000")
    })
}

fn survives_many_crashes(t: &Tester) -> Outcome {
    talk(t, |e| {
        for _ in 0..30 {
            e.tell("position startpos\ngo wtime 1000 btime 1000\n");
            kill(e.worker()?);
            let answer = e.wait_for("bestmove")?;
            e.legal(START, &answer)?;
        }
        e.is_quiet()
    })
}

/// Random commands, some of them broken, some cut off, in random order and pieces. Every `go` must
/// be answered exactly once and the engine must stay responsive.
fn survives_random_sessions(t: &Tester) -> Outcome {
    t.cases(8, |rng, _| {
        talk(t, |e| {
            let mut searches = 0;
            for _ in 0..40 {
                searches += u32::from(random_exchange(rng, e)?);
            }
            for _ in 0..searches {
                let _ = e.wait_for("bestmove")?;
            }
            e.is_quiet()
        })
    })
}

/// Sends one random command and returns whether it has to be answered with a move.
fn random_exchange(rng: &mut Rng, e: &Talk<'_>) -> Result<bool, Failed> {
    let mut line = Text::<4096>::new();
    let kind = rng.range_u32(16);
    let wrote = match kind {
        0 => {
            for _ in 0..rng.range_u32(300) {
                // Without these two letters nothing in it can be `go` or `quit`.
                let byte = rng.next_u8() & 0x7f;
                line.push(if matches!(byte, b'g' | b'q') {
                    b' '
                } else {
                    byte
                });
            }
            Ok(())
        }
        1 => line.write_str(
            rng.choose(&["uci", "isready", "ucinewgame", "d", "eval", "debug on"])
                .copied()
                .unwrap_or_default(),
        ),
        2 => write!(line, "setoption name Hash value {}", rng.range_u32(40)),
        3 => write!(line, "setoption name Threads value {}", rng.range_u32(5)),
        4 => write!(line, "setoption name MultiPV value {}", rng.range_u32(5)),
        5..=7 => random_game(rng, &mut line),
        // The second line of these ends the search that the first one starts.
        8 => line.write_str("go infinite\nstop"),
        9 => write!(
            line,
            "go ponder wtime {0} btime {0}\n{1}",
            rng.range_u32(60),
            if rng.next_bool() { "ponderhit" } else { "stop" }
        ),
        10 => write!(
            line,
            "setoption name {} value {}",
            rng.choose(&["SyzygyPath", "BookFile", "EvalFile"])
                .copied()
                .unwrap_or_default(),
            rng.choose(&[
                TABLES,
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../rage-tb/tests/data/tiny.book"
                ),
                env!("RAGE_NET"),
                "/no/such/file",
                "<empty>",
            ])
            .copied()
            .unwrap_or_default()
        ),
        11 => write!(line, "setoption name OwnBook value {}", rng.next_bool()),
        _ => write!(
            line,
            "go wtime {} btime {} winc {} nodes {}",
            rng.range_u32(60),
            rng.range_u32(60),
            rng.range_u32(5),
            rng.range_u32(100_000)
        ),
    };
    e.t.ensure(wrote.is_ok(), format_args!("the line is too long"))?;
    if rng.chance(1, 20) {
        kill(e.worker()?);
    }
    e.tell(line.as_str());
    e.tell("\n");
    if rng.chance(1, 3) {
        e.tell("stop\n");
    }
    if rng.chance(1, 4) {
        pause(u64::from(rng.range_u32(10_000_000)));
    }
    Ok(matches!(kind, 8 | 9 | 12..))
}

fn random_game(rng: &mut Rng, line: &mut Text<4096>) -> core::fmt::Result {
    line.write_str("position startpos moves")?;
    let mut position = Position::start();
    for _ in 0..rng.range_u32(100) {
        let moves = MoveList::legal(&position);
        let Some(m) = rng.choose(moves.as_slice()) else {
            break;
        };
        write!(line, " {}", m.uci(false))?;
        position = position.play(*m);
    }
    if rng.chance(1, 10) {
        line.write_str(" e1e8")?;
    }
    Ok(())
}
