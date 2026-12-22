//! Games of the engine against itself, played inside one process.

use core::fmt::Write as _;
use core::sync::atomic::{AtomicU64, Ordering};

use carbyne_sys::ProcessArgs;
use carbyne_sys::sync::atomic::{AtomicBool, AtomicU64 as Word};
use rage_core::{Color, KeyHistory, Kind, MoveList, Position, Text};
use rage_lab::{Finish, Random, over};
use rage_os::lazy_map;
use rage_search::{
    Answer, CLUSTER_WORDS, Evaluator, HISTORY_WORDS, HashTable, Histories, Host, Limits, Report,
    Root, Shared, Tally, Worker, is_decisive,
};

use crate::games::{Ending, GameWriter, Ply};

/// A chunk is written once it is this large.
const CHUNK: usize = 256 << 10;
/// Room for the longest game after that.
const CHUNK_ROOM: usize = CHUNK + (16 << 10);
const LONGEST_GAME: u32 = 400;

/// What games to play.
#[derive(Debug, Clone, Copy)]
pub struct Orders {
    /// Every game's randomness comes from this and the game's number.
    pub seed: u64,
    /// Nodes for each move.
    pub nodes: u64,
    /// Stop once there are this many positions.
    pub positions: u64,
    pub hash_bytes: usize,
}

/// How much has been done, by all threads together.
#[derive(Debug, Default)]
pub struct Totals {
    pub begun: AtomicU64,
    pub games: AtomicU64,
    pub plies: AtomicU64,
}

struct Silent;

impl Host for Silent {
    fn nanos(&self) -> u64 {
        0
    }

    fn report(&self, _: &Report<'_>) {}
}

/// Rules for ending games that are clearly decided.
#[derive(Default)]
struct Certainty {
    ahead: u32,
    behind: u32,
    even: u32,
}

impl Certainty {
    /// Takes the score from White's point of view after each move.
    const fn note(&mut self, score: i32, ply: u32) -> Option<(u8, Ending)> {
        const fn count(old: u32, holds: bool) -> u32 {
            if holds { old + 1 } else { 0 }
        }
        self.ahead = count(self.ahead, score >= 1500);
        self.behind = count(self.behind, score <= -1500);
        self.even = count(self.even, score.abs() <= 5);
        let proven = is_decisive(score);
        if self.ahead >= 6 || (proven && score > 0) {
            Some((2, Ending::AgreedWin))
        } else if self.behind >= 6 || (proven && score < 0) {
            Some((0, Ending::AgreedWin))
        } else if self.even >= 12 && ply >= 80 {
            Some((1, Ending::AgreedDraw))
        } else {
            None
        }
    }
}

const fn ending_of(finish: Finish) -> Ending {
    match finish {
        Finish::Mate => Ending::Mate,
        Finish::Stalemate => Ending::Stalemate,
        Finish::FiftyMoves => Ending::FiftyMoves,
        Finish::Repetition => Ending::Repetition,
        Finish::DeadPosition => Ending::DeadPosition,
        // The rules never give these reasons.
        Finish::AgreedDraw
        | Finish::AgreedWin
        | Finish::TooLong
        | Finish::TimeLoss
        | Finish::IllegalMove
        | Finish::Crash => Ending::Unknown,
    }
}

/// A random Chess960 start position.
fn shuffled_start(random: &mut Random) -> Position {
    let mut back = [None; 8];
    let mut place = |kind, wanted: u64, random: &mut Random| {
        // The `wanted`th empty file.
        let nth = usize::try_from(random.below(wanted)).unwrap_or(0);
        if let Some(slot) = back.iter_mut().filter(|s| s.is_none()).nth(nth) {
            *slot = Some(kind);
        }
    };
    place(Kind::Queen, 8, random);
    place(Kind::Knight, 7, random);
    place(Kind::Knight, 6, random);
    let mut royal = [Kind::Rook, Kind::King, Kind::Rook].into_iter();
    // The bishops take two of the five files left, on squares of different colours; the king
    // stands between the rooks.
    loop {
        let mut try_back = back;
        let first = random.below(8);
        let second = random.below(8);
        let mut free = |file: u64| {
            usize::try_from(file)
                .ok()
                .and_then(|f| try_back.get_mut(f))
                .filter(|s| s.is_none())
                .map(|s| *s = Some(Kind::Bishop))
        };
        if (first ^ second) & 1 == 1 && free(first).is_some() && free(second).is_some() {
            back = try_back;
            break;
        }
    }
    for slot in back.iter_mut().filter(|s| s.is_none()) {
        *slot = royal.next();
    }
    let mut fen = Text::<100>::new();
    for kind in back.into_iter().flatten() {
        fen.push(kind.letter());
    }
    let mut white = fen;
    white.clear();
    for kind in back.into_iter().flatten() {
        white.push(kind.letter().to_ascii_uppercase());
    }
    match write!(fen, "/pppppppp/8/8/8/8/PPPPPPPP/{white} w KQkq - 0 1") {
        Ok(()) | Err(_) => Position::from_fen(fen.as_bytes()).unwrap_or_else(|_| Position::start()),
    }
}

/// Plays games until there are enough positions, handing finished chunks to `write`. Runs on
/// one thread; start it on several with the same totals. Returns whether everything was written.
pub fn generate<E: Evaluator, F: FnMut(&[u8]) -> bool>(
    args: ProcessArgs,
    orders: &Orders,
    totals: &Totals,
    evaluator: E,
    mut write: F,
) -> bool {
    let page = args.page_size();
    let bytes = orders.hash_bytes + HISTORY_WORDS * 2 + CHUNK_ROOM + 4 * page;
    let Ok(mut map) = lazy_map(bytes, page, true) else {
        return false;
    };
    let mut arena = map.arena();
    let words = orders.hash_bytes / size_of::<Word>() / CLUSTER_WORDS * CLUSTER_WORDS;
    let (Ok(words), Ok(histories), Ok(buffer)) = (
        arena.alloc_zeroed::<Word>(words),
        arena.alloc_zeroed::<i16>(HISTORY_WORDS),
        arena.alloc_zeroed::<u8>(CHUNK_ROOM),
    ) else {
        return false;
    };
    let Some(histories) = Histories::new(histories) else {
        return false;
    };
    let mut worker = Worker::new(evaluator, histories);
    let table = HashTable::new(words);
    let mut writer = GameWriter::new(buffer);
    while totals.plies.load(Ordering::Relaxed) < orders.positions {
        let number = totals.begun.fetch_add(1, Ordering::Relaxed);
        table.clear_part(0, 1);
        worker.clear();
        let random = Random::new(orders.seed ^ number.wrapping_mul(0xd6e8_feb8_6659_fd93));
        if let Some(plies) = play(orders, random, &mut worker, table, &mut writer) {
            let _ = totals.games.fetch_add(1, Ordering::Relaxed);
            let _ = totals.plies.fetch_add(plies, Ordering::Relaxed);
        }
        if writer.len() >= CHUNK && !writer.flush(&mut write) {
            return false;
        }
    }
    writer.flush(&mut write)
}

/// Plays one game. Returns the number of moves the engine chose, or nothing if the random
/// opening was not worth playing.
fn play<E: Evaluator>(
    orders: &Orders,
    mut random: Random,
    worker: &mut Worker<'_, E>,
    table: HashTable<'_>,
    writer: &mut GameWriter<'_>,
) -> Option<u64> {
    let mut position = if random.below(8) == 0 {
        shuffled_start(&mut random)
    } else {
        Position::start()
    };
    let mut keys = KeyHistory::new();
    if !writer.begin(position.fen().as_bytes()) {
        return None;
    }
    let opening = u8::try_from(7 + random.below(3)).unwrap_or(8);
    let mut certainty = Certainty::default();
    let mut ply = 0;
    let (result, ending) = loop {
        if let Some((winner, finish)) = over(&position, &keys) {
            break (points(winner), ending_of(finish));
        }
        if ply >= LONGEST_GAME {
            break (1, Ending::TooLong);
        }
        let moves = MoveList::legal(&position);
        let in_check = if position.in_check() {
            Ply::IN_CHECK
        } else {
            0
        };
        let step = if ply < u32::from(opening) {
            let nth = usize::try_from(random.below(moves.len() as u64)).ok()?;
            Ply {
                played: *moves.as_slice().get(nth)?,
                score: 0,
                eval: 0,
                depth: 0,
                flags: Ply::RANDOM | in_check,
                nodes: 0,
            }
        } else {
            let eval = worker.judge(&position);
            let shared = Shared {
                table,
                host: &Silent,
                stop: &AtomicBool::new(false),
                pondering: &AtomicBool::new(false),
                tallies: &[Tally::new()],
                answer: &Answer::new(),
                limits: Limits {
                    nodes: orders.nodes,
                    ..Limits::NONE
                },
                lines: 1,
                proven_men: 0,
                proven_depth: 0,
                proof: None,
            };
            let root = Root {
                position: &position,
                keys: &keys,
                moves: &moves,
            };
            let found = worker.think(&shared, &root, 0);
            // Openings that lose at once teach little.
            if ply == u32::from(opening) && found.score.abs() > 500 {
                return None;
            }
            Ply {
                played: found.best,
                score: i16::try_from(found.score).unwrap_or(0),
                eval: i16::try_from(eval).unwrap_or(0),
                depth: u8::try_from(found.depth).unwrap_or(u8::MAX),
                flags: in_check,
                nodes: u32::try_from(found.nodes).unwrap_or(u32::MAX),
            }
        };
        let noisy = if position.is_noisy(step.played) {
            Ply::NOISY
        } else {
            0
        };
        let step = Ply {
            flags: step.flags | noisy,
            ..step
        };
        if !position.is_legal(step.played) || !writer.add(step) {
            return None;
        }
        ply += 1;
        let white = match position.turn() {
            Color::White => i32::from(step.score),
            Color::Black => -i32::from(step.score),
        };
        keys.push(&position);
        position = position.play(step.played);
        if step.flags & Ply::RANDOM == 0
            && let Some(decided) = certainty.note(white, ply)
        {
            break decided;
        }
    };
    if ply <= u32::from(opening) {
        return None;
    }
    writer.finish(result, ending, opening);
    Some(u64::from(ply) - u64::from(opening))
}

const fn points(winner: Option<Color>) -> u8 {
    match winner {
        Some(Color::White) => 2,
        Some(Color::Black) => 0,
        None => 1,
    }
}
