use carbyne_sys::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use rage_core::Move;

use crate::limits::Limits;
use crate::table::{Bound, HashTable};

/// What the search needs from the outside world.
pub trait Host: Sync {
    /// Nanoseconds since this search was asked for.
    fn nanos(&self) -> u64;

    /// Receives progress from the main thread.
    fn report(&self, report: &Report<'_>);
}

/// One line of analysis.
#[derive(Debug, Clone, Copy)]
pub struct Report<'a> {
    pub depth: i32,
    pub selective_depth: usize,
    /// The rank of this line, from zero.
    pub line: usize,
    pub score: i32,
    /// Whether the true score may be higher, or lower, than reported.
    pub at_least: bool,
    pub at_most: bool,
    pub nodes: u64,
    pub nanos: u64,
    pub hash_full: u32,
    pub tablebase_hits: u64,
    pub moves: &'a [Move],
}

impl Report<'_> {
    pub(crate) const fn bounds(bound: Bound) -> (bool, bool) {
        match bound {
            Bound::Lower => (true, false),
            Bound::Upper => (false, true),
            Bound::None | Bound::Exact => (false, false),
        }
    }
}

/// One thread's counters, alone on its cache lines so that threads do not slow each other.
#[derive(Debug)]
#[repr(align(128))]
pub struct Tally {
    pub(crate) nodes: AtomicU64,
    pub(crate) hits: AtomicU64,
}

impl Tally {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            nodes: AtomicU64::new(0),
            hits: AtomicU64::new(0),
        }
    }

    /// Starts counting from zero.
    pub fn clear(&self) {
        self.nodes.store(0, Ordering::Relaxed);
        self.hits.store(0, Ordering::Relaxed);
    }

    #[must_use]
    pub fn nodes(&self) -> u64 {
        self.nodes.load(Ordering::Relaxed)
    }
}

impl Default for Tally {
    fn default() -> Self {
        Self::new()
    }
}

/// The best move so far, readable by another thread at any moment.
#[derive(Debug)]
pub struct Answer(AtomicU64);

impl Answer {
    #[must_use]
    pub const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    pub fn clear(&self) {
        self.0.store(0, Ordering::Release);
    }

    /// Makes a move the answer unless something better comes along.
    pub fn publish(&self, best: Move, ponder: Move) {
        let packed = u64::from(best.bits()) | (u64::from(ponder.bits()) << 16);
        self.0.store(packed, Ordering::Release);
    }

    /// The best move and the reply expected to it; either may be missing.
    #[must_use]
    #[expect(clippy::cast_possible_truncation, reason = "each move is 16 bits")]
    pub fn get(&self) -> (Move, Move) {
        let packed = self.0.load(Ordering::Acquire);
        (
            Move::from_bits(packed as u16),
            Move::from_bits((packed >> 16) as u16),
        )
    }
}

impl Default for Answer {
    fn default() -> Self {
        Self::new()
    }
}

/// Everything the threads of one search share.
#[derive(Debug)]
pub struct Shared<'a, H> {
    pub table: HashTable<'a>,
    pub host: &'a H,
    pub stop: &'a AtomicBool,
    /// While set, the clock does not count: the opponent is still thinking.
    pub pondering: &'a AtomicBool,
    /// One entry for every thread.
    pub tallies: &'a [Tally],
    pub answer: &'a Answer,
    pub limits: Limits,
    /// How many of the best lines to report.
    pub lines: usize,
}

impl<H> Shared<'_, H> {
    pub(crate) fn nodes(&self) -> u64 {
        self.tallies.iter().map(Tally::nodes).sum()
    }

    pub(crate) fn hits(&self) -> u64 {
        self.tallies
            .iter()
            .map(|t| t.hits.load(Ordering::Relaxed))
            .sum()
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}
