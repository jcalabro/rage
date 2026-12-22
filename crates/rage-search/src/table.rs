use carbyne_sys::cpu::prefetch_read;
use carbyne_sys::sync::atomic::{AtomicU64, Ordering};
use rage_core::Move;

use crate::score::{NO_SCORE, from_table, to_table};

/// Words in one cluster, which fills one cache line.
pub const CLUSTER_WORDS: usize = 8;

/// What a stored score says about the true one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bound {
    None = 0,
    Upper = 1,
    Lower = 2,
    Exact = 3,
}

impl Bound {
    /// Whether the score settles a search with this window edge.
    #[inline]
    #[must_use]
    pub const fn settles(self, score: i32, beta: i32) -> bool {
        match self {
            Self::None => false,
            Self::Upper => score < beta,
            Self::Lower => score >= beta,
            Self::Exact => true,
        }
    }
}

/// What the table knows about a position.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    pub best: Move,
    pub score: i32,
    pub eval: i32,
    pub depth: i32,
    pub bound: Bound,
    /// Whether the position was ever part of a principal variation.
    pub on_pv: bool,
}

const AGES: u8 = 32;
/// Depths are stored with this offset, so that quiescence entries fit.
const DEPTH_OFFSET: i32 = 8;

/// A shared hash table of positions.
///
/// Each entry is two words: the data, and the key combined with the data by exclusive or. Threads
/// read and write without locks. If two writes interleave, the halves do not match and the
/// entry reads as a miss. The move is still checked before it is played, because different
/// positions can share a key.
#[derive(Debug, Clone, Copy)]
pub struct HashTable<'a> {
    words: &'a [AtomicU64],
    clusters: u64,
    age: u8,
}

impl<'a> HashTable<'a> {
    /// Uses zeroed memory as a table. Words beyond a whole number of clusters are ignored.
    #[must_use]
    pub const fn new(words: &'a [AtomicU64]) -> Self {
        Self {
            words,
            clusters: (words.len() / CLUSTER_WORDS) as u64,
            age: 0,
        }
    }

    /// Marks everything stored so far as older than what comes next.
    pub const fn next_search(&mut self) {
        self.age = (self.age + 1) % AGES;
    }

    /// Empties one part of the table out of `parts`, so that threads can share the work.
    pub fn clear_part(&self, part: usize, parts: usize) {
        let size = self.words.len().div_ceil(parts.max(1)).max(1);
        for word in self.words.chunks(size).nth(part).unwrap_or_default() {
            word.store(0, Ordering::Relaxed);
        }
    }

    #[inline]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the high half of the product"
    )]
    fn cluster(&self, key: u64) -> &'a [AtomicU64] {
        let at = (u128::from(key) * u128::from(self.clusters)) >> 64;
        let start = at as usize * CLUSTER_WORDS;
        self.words
            .get(start..start + CLUSTER_WORDS)
            .unwrap_or_default()
    }

    /// Asks the processor to load a position's cluster ahead of time.
    #[inline]
    pub(crate) fn prefetch(&self, key: u64) {
        if let Some(word) = self.cluster(key).first() {
            prefetch_read(word);
        }
    }

    /// Looks a position up. Scores come back relative to the root.
    #[inline]
    #[must_use]
    pub fn probe(&self, key: u64, ply: usize) -> Option<Entry> {
        for pair in self.cluster(key).as_chunks::<2>().0 {
            let [check, data] = pair;
            let data = data.load(Ordering::Relaxed);
            if check.load(Ordering::Relaxed) ^ data == key && data != 0 {
                let mut entry = unpack(data);
                entry.score = from_table(entry.score, ply);
                return Some(entry);
            }
        }
        None
    }

    /// Stores what a search found. An entry for the same position is only overwritten by
    /// something about as good; otherwise the least useful entry of the cluster goes.
    #[inline]
    pub fn store(&self, key: u64, ply: usize, mut entry: Entry) {
        let mut victim = None;
        let mut least = i32::MAX;
        for pair in self.cluster(key).as_chunks::<2>().0 {
            let [check, data] = pair;
            let old_data = data.load(Ordering::Relaxed);
            let old = unpack(old_data);
            let age = i32::from((AGES + self.age - age_of(old_data)) % AGES);
            if check.load(Ordering::Relaxed) ^ old_data == key && old_data != 0 {
                if !entry.best.is_some() {
                    entry.best = old.best;
                }
                // Captures alone never tell more than a real search did. Between searches a newer
                // bound is worth some depth.
                let worse = if entry.depth <= 0 {
                    old.depth > 0
                } else {
                    entry.bound != Bound::Exact && entry.depth + 4 < old.depth
                };
                if worse && age == 0 {
                    return;
                }
                victim = Some(pair);
                break;
            }
            let worth = if old_data == 0 {
                i32::MIN
            } else {
                old.depth - 4 * age + i32::from(old.on_pv)
            };
            if worth < least {
                least = worth;
                victim = Some(pair);
            }
        }
        if let Some([check, data]) = victim {
            entry.score = to_table(entry.score, ply);
            let packed = pack(&entry, self.age);
            check.store(key ^ packed, Ordering::Relaxed);
            data.store(packed, Ordering::Relaxed);
        }
    }

    /// How full the table is with entries of the current search, per thousand.
    #[must_use]
    pub fn fullness(&self) -> u32 {
        let mut used = 0;
        let mut seen = 0;
        for pair in self.words.as_chunks::<2>().0.iter().take(1000) {
            let data = pair[1].load(Ordering::Relaxed);
            seen += 1;
            used += u32::from(data != 0 && age_of(data) == self.age);
        }
        used * 1000 / seen.max(1)
    }
}

#[inline]
const fn age_of(data: u64) -> u8 {
    (data >> 59) as u8
}

/// Layout from the lowest bit: move 16, score 16, evaluation 16, depth 8, bound 2, PV 1, age 5.
#[inline]
#[expect(
    clippy::cast_possible_truncation,
    reason = "scores fit 16 bits, depths 8"
)]
#[expect(clippy::cast_sign_loss, reason = "the depth offset keeps it positive")]
fn pack(entry: &Entry, age: u8) -> u64 {
    let half = |score: i32| u64::from((score as i16).cast_unsigned());
    let depth = (entry.depth + DEPTH_OFFSET).clamp(1, 255) as u8;
    u64::from(entry.best.bits())
        | (half(entry.score) << 16)
        | (half(entry.eval) << 32)
        | (u64::from(depth) << 48)
        | ((entry.bound as u64) << 56)
        | (u64::from(entry.on_pv) << 58)
        | (u64::from(age) << 59)
}

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    reason = "each field is cut to its own width"
)]
fn unpack(data: u64) -> Entry {
    let half = |shift: u32| i32::from(((data >> shift) as u16).cast_signed());
    Entry {
        best: Move::from_bits(data as u16),
        score: half(16),
        eval: half(32),
        depth: i32::from((data >> 48) as u8) - DEPTH_OFFSET,
        bound: match (data >> 56) & 3 {
            0 => Bound::None,
            1 => Bound::Upper,
            2 => Bound::Lower,
            _ => Bound::Exact,
        },
        on_pv: (data >> 58) & 1 != 0,
    }
}

const _: () = assert!(
    NO_SCORE >= i16::MIN as i32,
    "a missing score must fit the table"
);
