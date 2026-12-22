//! A fixed amount of searching, to compare speed and to spot unintended changes: on one thread
//! the node count depends on nothing but the code.

use carbyne_sys::ProcessArgs;
use carbyne_sys::os::time::OsClockSource;
use carbyne_sys::sync::atomic::{AtomicBool, AtomicU64};
use rage_core::{MoveList, Position};
use rage_nnue::Neural;
use rage_search::{
    Answer, CLUSTER_WORDS, HISTORY_WORDS, HashTable, Histories, Host, Limits, Report, Root, Shared,
    Tally, Worker,
};

use crate::network::built_in;
use crate::output::say;
use crate::setup::Game;
use rage_os::lazy_map;

const HASH_BYTES: usize = 16 << 20;

/// Middlegames from the CC0 book `UHO_Lichess_4852_v1`, then endgames made up for this list.
const POSITIONS: [&str; 32] = [
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
    "r2qkb1r/ppp2pp1/2n1pnp1/3p4/3P2P1/P3PP2/1PP4P/RNBQK1NR w KQkq - 0 8",
    "rn1qk1nr/pb2ppbp/1ppp2p1/8/3PPP2/2PB4/PP2N1PP/RNBQ1RK1 b kq - 0 7",
    "rnbqk2r/pp3ppp/3bpn2/2pp4/8/1PN1PP2/PBPPN1PP/R2QKB1R b KQkq - 2 6",
    "r1bqk2r/p1pBnpbp/1p1pp1p1/8/3P4/2P1PNB1/PP3PPP/RN1QK2R b KQkq - 0 8",
    "rnbqk2r/pp2b1pp/2ppppn1/8/2PP4/P1N1PN2/1P2BPPP/R1BQ1RK1 b kq - 0 8",
    "r1bqkb1r/ppp1n1pp/5n2/1B1Ppp2/4P3/2N2N2/PPP3PP/R1BQK2R b KQkq - 1 8",
    "rnbq1rk1/1p2bppp/p1pppn2/8/2PPP3/2N1BN2/PP2BPPP/R2QK2R w KQ - 0 8",
    "r1b1k1nr/p2nqppp/1ppbp3/3pN3/3P1B2/2PBP3/PP1N1PPP/R2QK2R b KQkq - 1 8",
    "r1bqkb1r/pp4pp/2n1pn2/8/2PN4/4B3/PP3PPP/RN1QKB1R b KQkq - 0 8",
    "rn1qk2r/pp1bbppp/3p1n2/2pPp3/4P3/2NB4/PPP2PPP/R1BQK1NR w KQkq - 5 7",
    "r1bq1rk1/pppnnpbp/4p1p1/3p4/2PPP3/2N2NP1/PP3PBP/R1BQ1RK1 w - - 0 9",
    "rnbqr1k1/pppp1nbp/5pp1/8/3P4/3B1N2/PPP2PPP/RNBQR1K1 w - - 2 9",
    "rnb1kb1r/ppp3pp/4qn2/5p2/5p2/2NP1N2/PPP1B1PP/R1BQK2R w KQkq - 4 8",
    "rn1qk2r/ppp1bpp1/3p1n1p/8/4PBb1/2NP1N2/PPPQB1PP/R3K2R b KQkq - 1 8",
    "r1b1kbnr/pp1pqppp/8/2p1n3/3pP3/PB3N2/1PP2PPP/RNBQ1RK1 b kq - 0 7",
    "rnbq1rk1/pp1p1ppp/4pn2/b1p5/3P4/2PBPN2/PP1NQPPP/R1B1K2R b KQ - 1 7",
    "r1bqk2r/1p2ppbp/p1np1np1/8/P2PP3/2N2N1P/1P3PP1/R1BQKB1R w KQkq - 1 9",
    "2r3k1/pp3ppp/4b3/3p4/3P4/2N1P3/PP3PPP/2R3K1 w - - 0 22",
    "3r2k1/1p3p1p/p1p3p1/4n3/2P1P3/1P4P1/P4PBP/3R2K1 b - - 2 26",
    "8/5pk1/3p2p1/2pPp2p/2P1P2P/4KPP1/8/8 w - - 0 40",
    "8/1p3k2/p1p2p2/P1P2Pp1/1P1K2P1/8/8/8 b - - 4 45",
    "6k1/5ppp/8/8/1r6/5P2/R5PP/6K1 w - - 0 35",
    "8/8/4kpp1/3p1b2/p6P/2B5/6P1/6K1 b - - 0 47",
    "1r4k1/4Qppp/2q5/p2p4/P2P4/5N1P/5PP1/6K1 w - - 1 31",
    "r4rk1/pp1b1ppp/1qn1pn2/3p4/1b1P1B2/2NBPN2/PP3PPP/R2Q1RK1 w - - 6 12",
    "2kr3r/ppp2ppp/2n1b3/2b1P3/8/2N2N2/PPP2PPP/R1B2RK1 w - - 5 12",
    "8/2k5/4p3/1nb2p2/2K5/8/6B1/8 w - - 0 52",
    "4r1k1/5pp1/p2q3p/1p1P4/1P1Q4/P5P1/5PKP/4R3 w - - 3 33",
    "5rk1/1b3ppp/8/1pP5/8/1P3N2/5PPP/3R2K1 w - - 0 27",
    "r1b2rk1/2q1bppp/p2ppn2/1p6/3BPP2/2NB1Q2/PPP3PP/R4RK1 b - - 3 13",
    "8/8/1p1k4/p1p2p1p/P1P2P1P/1P1K4/8/8 w - - 0 1",
];

struct Silent;

impl Host for Silent {
    fn nanos(&self) -> u64 {
        0
    }

    fn report(&self, _: &Report<'_>) {}
}

/// Searches every position to the same depth on one thread and prints nodes and speed.
#[expect(
    clippy::large_stack_frames,
    reason = "runs once at startup on the main stack, which has megabytes"
)]
pub(crate) fn run(args: ProcessArgs, depth: i32) -> i32 {
    let page = args.page_size();
    let bytes = HASH_BYTES + HISTORY_WORDS * 2 + 2 * page;
    let Ok(mut map) = lazy_map(bytes, page, true) else {
        return 1;
    };
    let mut arena = map.arena();
    let words = HASH_BYTES / size_of::<AtomicU64>() / CLUSTER_WORDS * CLUSTER_WORDS;
    let (Ok(words), Ok(histories)) = (
        arena.alloc_zeroed::<AtomicU64>(words),
        arena.alloc_zeroed::<i16>(HISTORY_WORDS),
    ) else {
        return 1;
    };
    let (Some(histories), Some(network)) = (Histories::new(histories), built_in()) else {
        return 1;
    };
    let mut worker = Worker::new(Neural::new(network), histories);
    let table = HashTable::new(words);
    let clock = OsClockSource::from_args(args);
    let (mut nodes, mut nanos) = (0, 0);
    for fen in POSITIONS {
        let Ok(position) = Position::from_fen(fen.as_bytes()) else {
            say(format_args!("bad position in the bench: {fen}\n"));
            return 1;
        };
        table.clear_part(0, 1);
        worker.clear();
        let game = Game {
            position,
            ..Game::start()
        };
        let moves = MoveList::legal(&position);
        let shared = Shared {
            table,
            host: &Silent,
            stop: &AtomicBool::new(false),
            pondering: &AtomicBool::new(false),
            tallies: &[Tally::new()],
            answer: &Answer::new(),
            limits: Limits {
                depth,
                ..Limits::NONE
            },
            lines: 1,
            proven_men: 0,
            proven_depth: 0,
            proof: None,
        };
        let root = Root {
            position: &game.position,
            keys: &game.keys,
            moves: &moves,
        };
        let start = clock.monotonic_nanos().unwrap_or(0);
        let found = worker.think(&shared, &root, 0);
        nanos += clock.monotonic_nanos().unwrap_or(0).saturating_sub(start);
        nodes += found.nodes;
    }
    let speed = u128::from(nodes) * 1_000_000_000 / u128::from(nanos.max(1));
    say(format_args!("{nodes} nodes {speed} nps\n"));
    0
}
