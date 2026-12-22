use carbyne_alloc::{Arena, MapError, MemoryMap};
use carbyne_sys::sync::atomic::{AtomicBool, AtomicU64};
use rage_core::{KeyHistory, MoveList, Position};
use rage_os::lazy_map;
use rage_search::{
    Answer, CLUSTER_WORDS, Evaluator, HISTORY_WORDS, HashTable, Histories, Host, Limits, Outcome,
    Report, Root, Shared, Tally, Worker,
};

struct Silent;

impl Host for Silent {
    fn nanos(&self) -> u64 {
        0
    }

    fn report(&self, _: &Report<'_>) {}
}

/// The engine as a function: one thread, a number of nodes, and the same answer every time.
#[derive(Debug)]
pub struct Analyst<'a, E> {
    worker: Worker<'a, E>,
    table: HashTable<'a>,
}

impl<'a, E: Evaluator> Analyst<'a, E> {
    /// Memory for one analyst.
    pub fn memory(hash_bytes: usize, page: usize) -> Result<MemoryMap, MapError> {
        lazy_map(hash_bytes + HISTORY_WORDS * 2 + 4 * page, page, true)
    }

    /// Needs a large stack: the state of a search is more than a megabyte.
    pub fn new(arena: &mut Arena<'a>, hash_bytes: usize, evaluator: E) -> Option<Self> {
        let words = hash_bytes / size_of::<AtomicU64>() / CLUSTER_WORDS * CLUSTER_WORDS;
        let words = arena.alloc_zeroed::<AtomicU64>(words).ok()?;
        let histories = Histories::new(arena.alloc_zeroed::<i16>(HISTORY_WORDS).ok()?)?;
        Some(Self {
            worker: Worker::new(evaluator, histories),
            table: HashTable::new(words),
        })
    }

    /// Forgets everything learned so far.
    pub fn forget(&mut self) {
        self.table.clear_part(0, 1);
        self.worker.clear();
    }

    /// The value of a position without search.
    pub fn judge(&mut self, position: &Position) -> i32 {
        self.worker.judge(position)
    }

    /// Searches for the best of some moves.
    pub fn think(
        &mut self,
        position: &Position,
        keys: &KeyHistory,
        moves: &MoveList,
        nodes: u64,
    ) -> Outcome {
        self.rank(position, keys, moves, nodes, 1, |_, _| {})
    }

    /// Searches for the best `lines` moves and reports the final line of each, best first.
    pub fn rank<F: FnMut(usize, &Report<'_>)>(
        &mut self,
        position: &Position,
        keys: &KeyHistory,
        moves: &MoveList,
        nodes: u64,
        lines: usize,
        mut tell: F,
    ) -> Outcome {
        let shared = Shared {
            table: self.table,
            host: &Silent,
            stop: &AtomicBool::new(false),
            pondering: &AtomicBool::new(false),
            tallies: &[Tally::new()],
            answer: &Answer::new(),
            limits: Limits {
                nodes,
                ..Limits::NONE
            },
            lines,
            proven_men: 0,
            proven_depth: 0,
            proof: None,
        };
        let root = Root {
            position,
            keys,
            moves,
        };
        let outcome = self.worker.think(&shared, &root, 0);
        for rank in 0..lines {
            if let Some(report) = self.worker.line(&shared, outcome.depth, rank) {
                tell(rank, &report);
            }
        }
        outcome
    }
}
