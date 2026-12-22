//! What a search must do whatever its strength: stay legal, stop when told, repeat itself exactly,
//! and claim only mates that exist.
#![no_std]
#![no_main]
#![expect(clippy::large_stack_frames, reason = "test threads have large stacks")]
#![expect(
    clippy::indexing_slicing,
    reason = "a panic in a test is a failed test"
)]

use core::cell::Cell;

use carbyne_alloc::{MapConfig, MemoryMap};
use carbyne_sys::ProcessArgs;
use carbyne_sys::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use rage_core::{Color, KeyHistory, Move, MoveList, Observer as _, Position};
use rage_nnue::MoveDelta;
use rage_search::{
    Answer, CLUSTER_WORDS, Classic, Clock, Evaluator as _, HISTORY_WORDS, HashTable, Histories,
    Host, Limits, Outcome as Found, Report, Root, Shared, Tally, Worker, is_decisive,
    mate_distance, restrict,
};
use rage_testkit::{Failed, Outcome, Rng, Test, Tester, run};

carbyne_sys::entry!(main);

fn main(args: ProcessArgs) -> i32 {
    macro_rules! list {
        ($($name:ident),* $(,)?) => {
            &[$(Test { name: stringify!($name), run: $name }),*]
        };
    }
    run(
        args,
        "search",
        list![
            same_search_same_nodes,
            node_limits_are_exact,
            stops_at_once_when_told,
            finds_short_mates,
            mate_claims_are_true,
            every_line_is_legal,
            several_lines_differ,
            random_positions_are_safe,
            draws_are_seen,
            nothing_to_play,
            evaluation_follows_moves,
            evaluation_is_symmetric,
            clocks_are_sane,
            restricting_moves,
        ],
    )
}

const TABLE_WORDS: usize = CLUSTER_WORDS << 12;

/// Collects what a search reports. Tests run it on one thread; the counters are atomics only
/// because every host must be shareable.
struct Listener {
    /// A clock that advances by this much every time it is read.
    tick: u64,
    now: AtomicU64,
    reports: AtomicU64,
    illegal: AtomicU64,
    root: Position,
}

impl Host for Listener {
    fn nanos(&self) -> u64 {
        self.now.fetch_add(self.tick, Ordering::Relaxed)
    }

    fn report(&self, report: &Report<'_>) {
        let _ = self.reports.fetch_add(1, Ordering::Relaxed);
        let mut position = self.root;
        let mut legal = !report.moves.is_empty() && report.nodes > 0;
        for m in report.moves {
            legal &= position.is_legal(*m);
            if legal {
                position = position.play(*m);
            }
        }
        if !legal {
            let _ = self.illegal.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Everything a search needs, with memory of its own.
struct Rig {
    map: MemoryMap,
}

struct Seen {
    found: Found,
    reports: u64,
    illegal: u64,
}

impl Rig {
    fn new(t: &Tester) -> Result<Self, Failed> {
        let bytes = TABLE_WORDS * 8 + HISTORY_WORDS * 2 + 4096;
        match MemoryMap::with_config(bytes, MapConfig::for_page_size(4096)) {
            Ok(map) => Ok(Self { map }),
            Err(error) => Err(t.failed(format_args!("no memory: {error:?}"))),
        }
    }

    /// Runs `body` with a fresh worker and table.
    fn with<R>(
        &mut self,
        t: &Tester,
        body: impl FnOnce(&mut Worker<'_, Classic>, HashTable<'_>) -> Result<R, Failed>,
    ) -> Result<R, Failed> {
        let mut arena = self.map.arena();
        let memory = arena
            .alloc_zeroed::<AtomicU64>(TABLE_WORDS)
            .and_then(|table| Ok((table, arena.alloc_zeroed::<i16>(HISTORY_WORDS)?)));
        let Ok((table, words)) = memory else {
            return Err(t.failed(format_args!("the arena is too small")));
        };
        for word in table.iter() {
            word.store(0, Ordering::Relaxed);
        }
        words.fill(0);
        let Some(histories) = Histories::new(words) else {
            return Err(t.failed(format_args!("the histories do not fit")));
        };
        let mut worker = Worker::new(Classic::new(), histories);
        body(&mut worker, HashTable::new(table))
    }
}

struct Job<'a> {
    position: &'a Position,
    keys: &'a KeyHistory,
    limits: Limits,
    lines: usize,
    stop: bool,
    tick: u64,
}

impl<'a> Job<'a> {
    const fn new(position: &'a Position, keys: &'a KeyHistory, limits: Limits) -> Self {
        Self {
            position,
            keys,
            limits,
            lines: 1,
            stop: false,
            tick: 1000,
        }
    }

    fn run(&self, worker: &mut Worker<'_, Classic>, table: HashTable<'_>) -> Seen {
        let host = Listener {
            tick: self.tick,
            now: AtomicU64::new(0),
            reports: AtomicU64::new(0),
            illegal: AtomicU64::new(0),
            root: *self.position,
        };
        let shared = Shared {
            table,
            host: &host,
            stop: &AtomicBool::new(self.stop),
            pondering: &AtomicBool::new(false),
            tallies: &[Tally::new()],
            answer: &Answer::new(),
            limits: self.limits,
            lines: self.lines,
            proven_men: 0,
            proven_depth: 0,
            proof: None,
        };
        let moves = MoveList::legal(self.position);
        let root = Root {
            position: self.position,
            keys: self.keys,
            moves: &moves,
        };
        let found = worker.think(&shared, &root, 0);
        Seen {
            found,
            reports: host.reports.load(Ordering::Relaxed),
            illegal: host.illegal.load(Ordering::Relaxed),
        }
    }
}

const fn depth(depth: i32) -> Limits {
    Limits {
        depth,
        ..Limits::NONE
    }
}

const fn nodes(nodes: u64) -> Limits {
    Limits {
        nodes,
        ..Limits::NONE
    }
}

fn load(t: &Tester, fen: &str) -> Result<Position, Failed> {
    Position::from_fen(fen.as_bytes()).map_err(|error| t.failed(format_args!("{fen}: {error}")))
}

const POSITIONS: [&str; 8] = [
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    "r2q1rk1/pP1p2pp/Q4n2/bbp1p3/Np6/1B3NBn/pPPP1PPP/R3K2R b KQ - 0 1",
    "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
    "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
    "8/8/8/4k3/8/3K4/4P3/8 w - - 0 1",
    "R6R/3Q4/1Q4Q1/4Q3/2Q4Q/Q4Q2/pp1Q4/kBNN1KB1 w - - 0 1",
];

fn same_search_same_nodes(t: &Tester) -> Outcome {
    let mut rig = Rig::new(t)?;
    for fen in POSITIONS {
        let position = load(t, fen)?;
        let keys = KeyHistory::new();
        let mut results = [(0, 0, Move::NONE); 2];
        for result in &mut results {
            let seen = rig.with(t, |worker, table| {
                Ok(Job::new(&position, &keys, depth(8)).run(worker, table))
            })?;
            *result = (seen.found.nodes, seen.found.score, seen.found.best);
        }
        t.note(format_args!("{fen}: {:?}", results[0]));
        t.same(&results[0], &results[1], format_args!("{fen}"))?;
    }
    Ok(())
}

fn node_limits_are_exact(t: &Tester) -> Outcome {
    let mut rig = Rig::new(t)?;
    for fen in &POSITIONS[..6] {
        let position = load(t, fen)?;
        let keys = KeyHistory::new();
        for limit in [1, 2, 100, 1023, 1024, 1025, 20_000] {
            let seen = rig.with(t, |worker, table| {
                Ok(Job::new(&position, &keys, nodes(limit)).run(worker, table))
            })?;
            t.same(&seen.found.nodes, &limit, format_args!("{fen}: nodes"))?;
            t.ensure(
                position.is_legal(seen.found.best),
                format_args!("{fen}: a legal move"),
            )?;
        }
    }
    Ok(())
}

fn stops_at_once_when_told(t: &Tester) -> Outcome {
    let mut rig = Rig::new(t)?;
    for fen in POSITIONS {
        let position = load(t, fen)?;
        let keys = KeyHistory::new();
        rig.with(t, |worker, table| {
            let mut job = Job::new(&position, &keys, Limits::NONE);
            job.stop = true;
            let seen = job.run(worker, table);
            t.ensure(
                seen.found.nodes <= 4096,
                format_args!("{fen}: {} nodes", seen.found.nodes),
            )?;
            t.ensure(
                position.is_legal(seen.found.best),
                format_args!("{fen}: a legal move"),
            )?;
            // No time at all is the same thing.
            let mut job = Job::new(&position, &keys, Limits::NONE);
            job.limits.clock = Clock::share(0, 0, None, 10);
            let seen = job.run(worker, table);
            t.ensure(
                seen.found.nodes <= 4096,
                format_args!("{fen}: {} nodes", seen.found.nodes),
            )?;
            t.ensure(
                position.is_legal(seen.found.best),
                format_args!("{fen}: a legal move"),
            )
        })?;
    }
    Ok(())
}

fn finds_short_mates(t: &Tester) -> Outcome {
    let mut rig = Rig::new(t)?;
    let cases = [
        ("6k1/5ppp/8/8/8/8/8/K2R4 w - - 0 1", 1),
        ("7k/5Q2/5K2/8/8/8/8/8 w - - 0 1", 1),
        (
            "r1bqkb1r/pppp1ppp/2n2n2/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 0 1",
            1,
        ),
        ("8/8/8/8/8/2k5/1q6/K7 w - - 0 1", 0),
        ("k7/8/2K5/8/8/8/8/1R6 w - - 0 1", 2),
        ("6k1/6pp/8/8/8/8/r7/1r4K1 w - - 0 1", 0),
        // Mate on the hundredth quiet ply counts; one ply later it would be a draw.
        ("7k/8/5K2/6Q1/8/8/8/8 w - - 99 80", 1),
    ];
    for (fen, moves) in cases {
        let position = load(t, fen)?;
        let keys = KeyHistory::new();
        if moves == 0 {
            t.ensure(
                MoveList::legal(&position).is_empty(),
                format_args!("{fen}: mate already"),
            )?;
            continue;
        }
        let seen = rig.with(t, |worker, table| {
            Ok(Job::new(&position, &keys, depth(14)).run(worker, table))
        })?;
        // The search may miss the quickest way if it starts quietly, but whatever it announces
        // has to be there.
        let Some(found) = mate_distance(seen.found.score) else {
            return t.fail(format_args!("{fen}: no mate found"));
        };
        t.ensure(
            found >= moves && found <= 2 * moves && can_mate(&position, found),
            format_args!("{fen}: mate in {found} instead of {moves}"),
        )?;
    }
    Ok(())
}

/// Whether the side to move can force mate within `moves` of its own moves, by trying it all.
fn can_mate(position: &Position, moves: i32) -> bool {
    MoveList::legal(position).as_slice().iter().any(|m| {
        let after = position.play(*m);
        let replies = MoveList::legal(&after);
        if replies.is_empty() {
            return after.in_check();
        }
        moves > 1
            && after.halfmoves() < 100
            && !after.is_dead()
            && replies
                .as_slice()
                .iter()
                .all(|r| can_mate(&after.play(*r), moves - 1))
    })
}

fn mate_claims_are_true(t: &Tester) -> Outcome {
    let mut rig = Rig::new(t)?;
    let checked = Cell::new(0_u32);
    t.cases(400, |rng, _| {
        let Some(position) = few_pieces(rng) else {
            return Ok(());
        };
        let keys = KeyHistory::new();
        let seen = rig.with(t, |worker, table| {
            Ok(Job::new(&position, &keys, nodes(20_000)).run(worker, table))
        })?;
        let fen = position.fen();
        match mate_distance(seen.found.score) {
            Some(moves @ 1..=2) => {
                checked.set(checked.get() + 1);
                t.ensure(
                    can_mate(&position, moves),
                    format_args!("{fen}: no mate in {moves}"),
                )
            }
            Some(moves @ -2..=-1) => {
                checked.set(checked.get() + 1);
                let lost = MoveList::legal(&position)
                    .as_slice()
                    .iter()
                    .all(|m| can_mate(&position.play(*m), -moves));
                t.ensure(lost, format_args!("{fen}: not mated in {}", -moves))
            }
            _ => Ok(()),
        }
    })?;
    t.note(format_args!("{} mate claims checked", checked.get()));
    t.ensure(checked.get() > 8, format_args!("too few mates to judge"))
}

/// A random legal position with the kings and up to four other pieces.
fn few_pieces(rng: &mut Rng) -> Option<Position> {
    let mut squares = [b'1'; 64];
    let mut place = |rng: &mut Rng, piece: u8| {
        let mut at = rng.range_usize(64);
        while squares[at] != b'1' || (matches!(piece, b'p' | b'P') && !(8..56).contains(&at)) {
            at = rng.range_usize(64);
        }
        squares[at] = piece;
    };
    place(rng, b'K');
    place(rng, b'k');
    for _ in 0..=rng.range_u32(4) {
        let piece = b"QRBNPQRqrbnp"[rng.range_usize(12)];
        place(rng, piece);
    }
    let mut text = rage_core::Text::<128>::new();
    for (at, piece) in squares.iter().enumerate() {
        if at > 0 && at % 8 == 0 {
            text.push(b'/');
        }
        text.push(*piece);
    }
    for byte in if rng.next_bool() {
        b" w - - 0 1"
    } else {
        b" b - - 0 1"
    } {
        text.push(*byte);
    }
    let position = Position::from_fen(text.as_bytes()).ok()?;
    (!MoveList::legal(&position).is_empty()).then_some(position)
}

/// A position reached by random moves, with its history.
fn wander(rng: &mut Rng, plies: u32) -> (Position, KeyHistory) {
    let mut position = Position::start();
    let mut keys = KeyHistory::new();
    for _ in 0..rng.range_u32(plies) {
        let moves = MoveList::legal(&position);
        let count = moves.len();
        if count == 0 {
            break;
        }
        keys.push(&position);
        position = position.play(moves.as_slice()[rng.range_usize(count)]);
    }
    (position, keys)
}

fn every_line_is_legal(t: &Tester) -> Outcome {
    let mut rig = Rig::new(t)?;
    t.cases(150, |rng, _| {
        let (position, keys) = wander(rng, 120);
        if MoveList::legal(&position).is_empty() {
            return Ok(());
        }
        let seen = rig.with(t, |worker, table| {
            Ok(Job::new(&position, &keys, nodes(15_000)).run(worker, table))
        })?;
        let fen = position.fen();
        t.same(&seen.illegal, &0, format_args!("{fen}: illegal lines"))?;
        t.ensure(seen.reports > 0, format_args!("{fen}: no reports"))?;
        t.ensure(
            position.is_legal(seen.found.best),
            format_args!("{fen}: best move"),
        )?;
        let next = position.play(seen.found.best);
        t.ensure(
            !seen.found.ponder.is_some() || next.is_legal(seen.found.ponder),
            format_args!("{fen}: ponder move"),
        )
    })
}

fn several_lines_differ(t: &Tester) -> Outcome {
    let mut rig = Rig::new(t)?;
    for fen in POSITIONS {
        let position = load(t, fen)?;
        let keys = KeyHistory::new();
        for lines in [2, 5, 500] {
            rig.with(t, |worker, table| {
                let mut job = Job::new(&position, &keys, depth(4));
                job.lines = lines;
                let seen = job.run(worker, table);
                let wanted = lines.min(MoveList::legal(&position).len());
                t.same(&seen.illegal, &0, format_args!("{fen}: illegal lines"))?;
                t.same(
                    &seen.reports,
                    &(4 * wanted as u64),
                    format_args!("{fen}: reports for {lines} lines"),
                )
            })?;
        }
    }
    Ok(())
}

fn random_positions_are_safe(t: &Tester) -> Outcome {
    // One worker and table for all of them, as in a real session, so stale data is everywhere.
    let mut rig = Rig::new(t)?;
    rig.with(t, |worker, mut table| {
        t.cases(300, |rng, _| {
            let (position, keys) = match rng.range_u32(3) {
                0 => match few_pieces(rng) {
                    Some(position) => (position, KeyHistory::new()),
                    None => return Ok(()),
                },
                _ => wander(rng, 300),
            };
            let moves = MoveList::legal(&position);
            table.next_search();
            let mut job = Job::new(&position, &keys, nodes(u64::from(rng.range_u32(6000)) + 1));
            job.lines = 1 + rng.range_usize(3);
            let seen = job.run(worker, table);
            let fen = position.fen();
            t.same(&seen.illegal, &0, format_args!("{fen}: illegal lines"))?;
            t.same(
                &position.is_legal(seen.found.best),
                &!moves.is_empty(),
                format_args!("{fen}: best move"),
            )
        })
    })
}

fn draws_are_seen(t: &Tester) -> Outcome {
    let mut rig = Rig::new(t)?;
    // White is about to be mated, but the queen can check for ever.
    let position = load(t, "6k1/6p1/8/7Q/8/8/rr6/7K w - - 0 1")?;
    let keys = KeyHistory::new();
    let seen = rig.with(t, |worker, table| {
        Ok(Job::new(&position, &keys, depth(12)).run(worker, table))
    })?;
    t.same(&seen.found.score, &0, format_args!("perpetual check"))?;
    // The last quiet ply before the limit: every move that is not a capture or mate draws.
    let position = load(t, "8/8/8/3k4/8/8/4R3/K7 w - - 99 120")?;
    let keys = KeyHistory::new();
    let seen = rig.with(t, |worker, table| {
        Ok(Job::new(&position, &keys, depth(6)).run(worker, table))
    })?;
    t.same(&seen.found.score, &0, format_args!("the fifty-move rule"))
}

fn nothing_to_play(t: &Tester) -> Outcome {
    let mut rig = Rig::new(t)?;
    for fen in [
        "7k/5Q2/6K1/8/8/8/8/8 b - - 0 1",
        "7k/6Q1/6K1/8/8/8/8/8 b - - 0 1",
    ] {
        let position = load(t, fen)?;
        let keys = KeyHistory::new();
        let seen = rig.with(t, |worker, table| {
            Ok(Job::new(&position, &keys, depth(5)).run(worker, table))
        })?;
        t.ensure(!seen.found.best.is_some(), format_args!("{fen}: no move"))?;
    }
    Ok(())
}

fn evaluation_follows_moves(t: &Tester) -> Outcome {
    t.cases(200, |rng, _| {
        let mut position = Position::start();
        let mut running = Classic::new();
        running.refresh(&position);
        let mut trail = [(position, 0); 200];
        let mut len = 0;
        while len < trail.len() {
            trail[len] = (position, running.evaluate(&position));
            let moves = MoveList::legal(&position);
            let count = moves.len();
            if count == 0 {
                break;
            }
            let m = moves.as_slice()[rng.range_usize(count)];
            let mut delta = MoveDelta::default();
            let mut next = position;
            next.make(m, &mut delta);
            running.push(&position, &delta, &next);
            position = next;
            len += 1;
            let mut fresh = Classic::new();
            fresh.refresh(&position);
            t.same(
                &running.evaluate(&position),
                &fresh.evaluate(&position),
                format_args!("{}", position.fen()),
            )?;
        }
        while len > 0 {
            len -= 1;
            running.pop();
            let (before, value) = trail[len];
            t.same(
                &running.evaluate(&before),
                &value,
                format_args!("taking back"),
            )?;
        }
        Ok(())
    })
}

fn evaluation_is_symmetric(t: &Tester) -> Outcome {
    let start = Position::start();
    let mut eval = Classic::new();
    eval.refresh(&start);
    let white = eval.evaluate(&start);
    let passed = start.pass();
    eval.push(&start, &MoveDelta::default(), &passed);
    t.same(
        &eval.evaluate(&passed),
        &white,
        format_args!("the start is even"),
    )?;
    t.ensure(!is_decisive(white), format_args!("not decisive"))?;
    t.ensure(start.turn() == Color::White, format_args!("white starts"))?;
    let mut delta = MoveDelta::default();
    delta.put(
        rage_core::Piece::new(Color::White, rage_core::Kind::Queen),
        rage_core::Square::at(3, 3),
    );
    eval.refresh(&start);
    eval.push(&start, &delta, &start);
    t.ensure(
        eval.evaluate(&start) > white + 500,
        format_args!("a queen is worth something"),
    )
}

fn clocks_are_sane(t: &Tester) -> Outcome {
    const MILLI: u64 = 1_000_000;
    t.same(
        &Clock::share(-500, 0, None, 10).hard,
        &0,
        format_args!("negative time"),
    )?;
    t.same(
        &Clock::share(5, 0, None, 10).hard,
        &0,
        format_args!("less than the overhead"),
    )?;
    t.same(
        &Clock::fixed(100, 10).hard,
        &(90 * MILLI),
        format_args!("a fixed time"),
    )?;
    t.cases(20_000, |rng, _| {
        let time = i64::from(rng.next_u32() >> rng.range_u32(32));
        let increment = i64::from(rng.next_u32() >> rng.range_u32(32));
        let to_go = rng.next_bool().then(|| rng.range_u32(60));
        let clock = Clock::share(time, increment, to_go, 10);
        t.ensure(
            clock.soft <= clock.hard,
            format_args!("soft is past hard: {clock:?}"),
        )?;
        let left = time.saturating_sub(10).max(0).unsigned_abs() * MILLI;
        t.ensure(
            clock.hard <= left / 10 * 9 + MILLI,
            format_args!("{time}+{increment}, {to_go:?} to go: {clock:?} uses too much"),
        )?;
        // Whoever watches the search steps in while there is still time to send a move.
        let safe = time.saturating_sub(5).max(0).unsigned_abs() * MILLI;
        t.ensure(
            clock.latest > clock.hard && clock.latest <= safe.max(clock.hard + MILLI),
            format_args!("{time}+{increment}, {to_go:?} to go: {clock:?} is rescued too late"),
        )
    })
}

fn restricting_moves(t: &Tester) -> Outcome {
    let start = Position::start();
    let legal = MoveList::legal(&start);
    let wanted = &legal.as_slice()[3..5];
    t.same(
        &restrict(&start, wanted).as_slice(),
        &wanted,
        format_args!("two moves"),
    )?;
    t.same(
        &restrict(&start, &[]).len(),
        &20,
        format_args!("no restriction"),
    )?;
    t.same(
        &restrict(&start, &[Move::NONE]).len(),
        &20,
        format_args!("only illegal moves"),
    )
}
