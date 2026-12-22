//! Checks command parsing, options and replies.
#![no_std]
#![no_main]
#![expect(
    clippy::indexing_slicing,
    reason = "a panic in a test is a failed test"
)]

use core::fmt::Write as _;

use carbyne_sys::ProcessArgs;
use rage_core::{Move, Position, Text};
use rage_testkit::{Outcome, Test, Tester, run};
use rage_uci::{
    Bound, Change, Command, Go, Info, OptionError, Options, ParseError, Score, Wdl, parse,
    parse_int, write_best_move, write_info,
};

carbyne_sys::entry!(main);

fn main(args: ProcessArgs) -> i32 {
    let tests = [
        Test {
            name: "commands",
            run: commands,
        },
        Test {
            name: "go_limits",
            run: go_limits,
        },
        Test {
            name: "options_are_set_and_checked",
            run: options_are_set_and_checked,
        },
        Test {
            name: "every_listed_option_can_be_set",
            run: every_listed_option_can_be_set,
        },
        Test {
            name: "replies",
            run: replies,
        },
        Test {
            name: "random_lines_never_panic",
            run: random_lines_never_panic,
        },
    ];
    run(args, "protocol", &tests)
}

fn commands(t: &Tester) -> Outcome {
    let cases: [(&[u8], Result<Command<'_>, ParseError>); 25] = [
        (b"uci", Ok(Command::Uci)),
        (b"  \t isready \r", Ok(Command::IsReady)),
        (b"", Ok(Command::Nothing)),
        (b"   ", Ok(Command::Nothing)),
        (b"joho uci", Ok(Command::Uci)),
        (b"nonsense", Err(ParseError::UnknownCommand)),
        (b"debug on", Ok(Command::Debug(true))),
        (b"debug off", Ok(Command::Debug(false))),
        (b"stop", Ok(Command::Stop)),
        (b"ponderhit", Ok(Command::PonderHit)),
        (b"quit", Ok(Command::Quit)),
        (b"ucinewgame", Ok(Command::NewGame)),
        (
            b"position startpos",
            Ok(Command::Position {
                fen: None,
                moves: b"",
            }),
        ),
        (
            b"position startpos moves e2e4  e7e5",
            Ok(Command::Position {
                fen: None,
                moves: b"e2e4  e7e5",
            }),
        ),
        (
            b"position fen 8/8/8/8/8/8/8/8 w - - 0 1 moves a1a2",
            Ok(Command::Position {
                fen: Some(b"8/8/8/8/8/8/8/8 w - - 0 1"),
                moves: b"a1a2",
            }),
        ),
        (b"position", Err(ParseError::MissingPosition)),
        (b"position fen", Err(ParseError::MissingPosition)),
        (b"position moves e2e4", Err(ParseError::MissingPosition)),
        (
            b"setoption name Clear Hash",
            Ok(Command::SetOption {
                name: b"Clear Hash",
                value: b"",
            }),
        ),
        (
            b"setoption name Move Overhead value 30",
            Ok(Command::SetOption {
                name: b"Move Overhead",
                value: b"30",
            }),
        ),
        (
            b"setoption name SyzygyPath value /a b/c value d",
            Ok(Command::SetOption {
                name: b"SyzygyPath",
                value: b"/a b/c value d",
            }),
        ),
        (b"setoption Hash 5", Err(ParseError::MissingName)),
        (b"setoption name value 5", Err(ParseError::MissingName)),
        (b"go perft 5", Ok(Command::Perft(5))),
        (b"go perft", Ok(Command::Perft(1))),
    ];
    for (line, want) in cases {
        let text = str::from_utf8(line).unwrap_or("?");
        t.same(&parse(line), &want, format_args!("{text:?}"))?;
    }
    Ok(())
}

fn go_limits(t: &Tester) -> Outcome {
    let cases: [(&[u8], Go<'_>); 10] = [
        (b"go", Go::default()),
        (
            b"go infinite",
            Go {
                infinite: true,
                ..Go::default()
            },
        ),
        (
            b"go wtime 1000 btime 2000 winc 10 binc 20 movestogo 40",
            Go {
                time: [Some(1000), Some(2000)],
                increment: [10, 20],
                moves_to_go: Some(40),
                ..Go::default()
            },
        ),
        (
            b"go ponder wtime -5 btime 0",
            Go {
                time: [Some(-5), Some(0)],
                ponder: true,
                ..Go::default()
            },
        ),
        // Any order, unknown words, and missing numbers.
        (
            b"go depth 5 wibble nodes 100 movetime",
            Go {
                depth: Some(5),
                nodes: Some(100),
                ..Go::default()
            },
        ),
        (
            b"go wtime btime 300",
            Go {
                time: [None, Some(300)],
                ..Go::default()
            },
        ),
        (
            b"go searchmoves e2e4 d2d4 a7a8q depth 3",
            Go {
                search_moves: b"e2e4 d2d4 a7a8q",
                depth: Some(3),
                ..Go::default()
            },
        ),
        (
            b"go mate 3",
            Go {
                mate: Some(3),
                ..Go::default()
            },
        ),
        (
            b"go movetime 99999999999999999999999",
            Go {
                move_time: Some(i64::MAX),
                ..Go::default()
            },
        ),
        (
            b"go depth -1 nodes -7",
            Go {
                depth: Some(0),
                nodes: Some(0),
                ..Go::default()
            },
        ),
    ];
    for (line, want) in cases {
        let text = str::from_utf8(line).unwrap_or("?");
        t.same(
            &parse(line),
            &Ok(Command::Go(want)),
            format_args!("{text:?}"),
        )?;
    }
    t.same(&parse_int(b"-"), &None, format_args!("a lone sign"))?;
    t.same(&parse_int(b"1x"), &None, format_args!("trailing junk"))?;
    t.same(&parse_int(b"+7"), &Some(7), format_args!("plus sign"))
}

fn options_are_set_and_checked(t: &Tester) -> Outcome {
    let mut o = Options::default();
    t.same(
        &o.set(b"hash", b"64"),
        &Ok(Change::Resources),
        format_args!("hash"),
    )?;
    t.same(&o.hash_mb, &64, format_args!("hash value"))?;
    t.same(
        &o.set(b"Hash", b"lots"),
        &Err(OptionError::BadValue),
        format_args!("bad hash"),
    )?;
    t.same(&o.hash_mb, &64, format_args!("hash after a bad value"))?;
    t.same(
        &o.set(b"Threads", b"0"),
        &Ok(Change::Resources),
        format_args!("threads"),
    )?;
    t.same(&o.threads, &1, format_args!("threads are clamped"))?;
    t.same(
        &o.set(b"UCI_Chess960", b"TRUE"),
        &Ok(Change::None),
        format_args!("960"),
    )?;
    t.ensure(o.chess960, format_args!("960 is on"))?;
    t.same(
        &o.set(b"Ponder", b"yes"),
        &Err(OptionError::BadValue),
        format_args!("bad flag"),
    )?;
    t.same(
        &o.set(b"Contempt", b"1"),
        &Err(OptionError::Unknown),
        format_args!("unknown"),
    )?;
    t.same(
        &o.set(b"SyzygyPath", b"/tb"),
        &Ok(Change::Syzygy),
        format_args!("path"),
    )?;
    t.same(&o.syzygy_path.as_str(), &"/tb", format_args!("path value"))?;
    let long = [b'x'; 2000];
    t.same(
        &o.set(b"SyzygyPath", &long),
        &Err(OptionError::BadValue),
        format_args!("long path"),
    )?;
    t.same(
        &o.set(b"SyzygyPath", b"<empty>"),
        &Ok(Change::Syzygy),
        format_args!("empty path"),
    )?;
    t.same(
        &o.syzygy_path.as_str(),
        &"",
        format_args!("path is cleared"),
    )
}

fn every_listed_option_can_be_set(t: &Tester) -> Outcome {
    let mut list = Text::<4000>::new();
    t.ensure(
        Options::write_list(&mut list).is_ok(),
        format_args!("the list does not fit"),
    )?;
    let mut lines = 0;
    for line in list.as_str().lines() {
        let Some((name, kind)) = line
            .strip_prefix("option name ")
            .and_then(|rest| rest.split_once(" type "))
        else {
            return t.fail(format_args!("malformed: {line}"));
        };
        let value = kind.split(' ').nth(2).unwrap_or("");
        let mut o = Options::default();
        t.ensure(
            o.set(name.as_bytes(), value.as_bytes()).is_ok(),
            format_args!("{name} refuses its own default {value:?}"),
        )?;
        t.ensure(
            o == Options::default(),
            format_args!("{name} changed by its default"),
        )?;
        lines += 1;
    }
    t.same(&lines, &16, format_args!("number of options"))
}

fn replies(t: &Tester) -> Outcome {
    let position = Position::start();
    let moves = [b"e2e4", b"g1f3"].map(|m| position.parse_uci(m).unwrap_or(Move::NONE));
    let mut info = Info {
        depth: 12,
        selective_depth: 20,
        line: 1,
        score: Score::Centipawns(-31),
        bound: Bound::Exact,
        wdl: None,
        nodes: 5000,
        millis: 10,
        hash_full: 7,
        tablebase_hits: 0,
        moves: &moves,
    };
    let mut text = Text::<300>::new();
    t.ensure(
        write_info(&mut text, &info, false).is_ok(),
        format_args!("too long"),
    )?;
    t.same(
        &text.as_str(),
        &"info depth 12 seldepth 20 multipv 1 score cp -31 nodes 5000 nps 500000 hashfull 7 \
          tbhits 0 time 10 pv e2e4 g1f3\n",
        format_args!("info"),
    )?;
    info.score = Score::Mate(3);
    info.bound = Bound::Lower;
    info.wdl = Some(Wdl {
        win: 1000,
        draw: 0,
        loss: 0,
    });
    info.moves = &moves[..1];
    text.clear();
    t.ensure(
        write_info(&mut text, &info, false).is_ok(),
        format_args!("too long"),
    )?;
    t.ensure(
        text.as_str()
            .contains("score mate 3 lowerbound wdl 1000 0 0 nodes"),
        format_args!("mate: {text}"),
    )?;
    for (best, ponder, want) in [
        (moves[0], moves[1], "bestmove e2e4 ponder g1f3\n"),
        (moves[0], Move::NONE, "bestmove e2e4\n"),
        (Move::NONE, moves[1], "bestmove 0000\n"),
    ] {
        text.clear();
        t.ensure(
            write_best_move(&mut text, best, ponder, false).is_ok(),
            format_args!("long"),
        )?;
        t.same(&text.as_str(), &want, format_args!("best move"))?;
    }
    Ok(())
}

fn random_lines_never_panic(t: &Tester) -> Outcome {
    const WORDS: [&str; 24] = [
        "go",
        "position",
        "startpos",
        "fen",
        "moves",
        "setoption",
        "name",
        "value",
        "Hash",
        "Threads",
        "wtime",
        "btime",
        "searchmoves",
        "e2e4",
        "-1",
        "99999999999999999999",
        "ponder",
        "infinite",
        "\t",
        "",
        "\u{fffd}",
        "O-O",
        "perft",
        "8/8/8/8/8/8/8/8",
    ];
    let mut known = 0_u32;
    t.cases(20_000, |rng, _| {
        let mut line = Text::<400>::new();
        for _ in 0..rng.range_usize(12) {
            let word = WORDS[rng.range_usize(WORDS.len())];
            t.ensure(
                write!(line, "{word} ").is_ok(),
                format_args!("line too long"),
            )?;
        }
        let mut bytes = [0_u8; 400];
        let len = line.as_bytes().len();
        bytes[..len].copy_from_slice(line.as_bytes());
        if len > 0 && rng.chance(1, 3) {
            bytes[rng.range_usize(len)] = rng.next_u8();
        }
        match parse(&bytes[..len]) {
            Ok(Command::SetOption { name, value }) => {
                known += u32::from(Options::default().set(name, value).is_ok());
            }
            Ok(_) => known += 1,
            Err(_) => {}
        }
        Ok(())
    })?;
    t.ensure(known > 1000, format_args!("only {known} lines parsed"))
}
