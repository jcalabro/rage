//! Opening books in our own format: a list of positions with good moves, sorted by position.
//!
//! ```text
//! header: "RAGEBOOK"  version u32  entries u32  key of the start position u64  checksum u32  0 u32
//! entry:  position key u64  move u16  weight u16  score i16  depth u8  0 u8
//! ```
//!
//! All numbers are little-endian. The key of the start position tells whether the book was made
//! with the same position keys as this engine's.

use core::error::Error;
use core::fmt;

use rage_core::{Move, Position, checksum};

const MAGIC: [u8; 8] = *b"RAGEBOOK";
const VERSION: u32 = 1;
pub const BOOK_HEADER: usize = 32;
pub const BOOK_ENTRY: usize = 16;

/// A move that a book suggests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BookMove {
    pub key: u64,
    pub best: Move,
    /// How often to choose this move, relative to the others of the position.
    pub weight: u16,
    /// What the search thought, for the side to move.
    pub score: i16,
    pub depth: u8,
}

impl BookMove {
    /// The entry as it is stored.
    #[must_use]
    pub const fn to_bytes(self) -> [u8; BOOK_ENTRY] {
        let [k0, k1, k2, k3, k4, k5, k6, k7] = self.key.to_le_bytes();
        let [m0, m1] = self.best.bits().to_le_bytes();
        let [w0, w1] = self.weight.to_le_bytes();
        let [s0, s1] = self.score.to_le_bytes();
        [
            k0, k1, k2, k3, k4, k5, k6, k7, m0, m1, w0, w1, s0, s1, self.depth, 0,
        ]
    }

    /// Reads a stored entry.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; BOOK_ENTRY]) -> Self {
        let [
            k0,
            k1,
            k2,
            k3,
            k4,
            k5,
            k6,
            k7,
            m0,
            m1,
            w0,
            w1,
            s0,
            s1,
            depth,
            _,
        ] = bytes;
        Self {
            key: u64::from_le_bytes([k0, k1, k2, k3, k4, k5, k6, k7]),
            best: Move::from_bits(u16::from_le_bytes([m0, m1])),
            weight: u16::from_le_bytes([w0, w1]),
            score: i16::from_le_bytes([s0, s1]),
            depth,
        }
    }
}

/// Why a file is not a usable book.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookError {
    NotABook,
    /// Made with other position keys or in another format.
    OtherVersion,
    Damaged,
}

impl fmt::Display for BookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotABook => "the file is not an opening book of this engine",
            Self::OtherVersion => "the opening book is for another version of this engine",
            Self::Damaged => "the opening book is damaged",
        })
    }
}

impl Error for BookError {}

/// An opening book, read in place.
#[derive(Debug, Clone, Copy)]
pub struct Book<'a> {
    entries: &'a [[u8; BOOK_ENTRY]],
}

/// The header of a book with these entries, which must be sorted by key.
#[must_use]
pub fn book_header(entries: &[u8]) -> [u8; BOOK_HEADER] {
    let count = u32::try_from(entries.len() / BOOK_ENTRY).unwrap_or(u32::MAX);
    let parts = MAGIC
        .into_iter()
        .chain(VERSION.to_le_bytes())
        .chain(count.to_le_bytes())
        .chain(Position::start().key().to_le_bytes())
        .chain(checksum(entries).to_le_bytes());
    let mut header = [0; BOOK_HEADER];
    for (to, from) in header.iter_mut().zip(parts) {
        *to = from;
    }
    header
}

impl<'a> Book<'a> {
    pub fn parse(file: &'a [u8]) -> Result<Self, BookError> {
        if !file.starts_with(&MAGIC) {
            return Err(BookError::NotABook);
        }
        let (header, entries) = file
            .split_at_checked(BOOK_HEADER)
            .ok_or(BookError::Damaged)?;
        let expected = book_header(entries);
        if header == expected {
            Ok(Self {
                entries: entries.as_chunks::<BOOK_ENTRY>().0,
            })
        } else if header.get(8..12) != expected.get(8..12)
            || header.get(16..24) != expected.get(16..24)
        {
            Err(BookError::OtherVersion)
        } else {
            Err(BookError::Damaged)
        }
    }

    /// How many moves the book has, of all positions together.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The moves the book has for a position. Only legal ones, in case two positions share a key.
    pub fn moves(&self, position: &Position) -> impl Iterator<Item = BookMove> {
        let key = position.key();
        let first = self
            .entries
            .partition_point(|e| BookMove::from_bytes(*e).key < key);
        self.entries
            .iter()
            .skip(first)
            .map(|e| BookMove::from_bytes(*e))
            .take_while(move |m| m.key == key)
            .filter(|m| position.is_legal(m.best))
    }

    /// Chooses one of the moves for a position by its weight. `random` is any number.
    #[must_use]
    pub fn pick(&self, position: &Position, random: u64) -> Option<Move> {
        let weights = |m: BookMove| u64::from(m.weight);
        let total: u64 = self.moves(position).map(weights).sum();
        // The high half of the product is a fair number below the total.
        let mut left = u64::try_from((u128::from(random) * u128::from(total)) >> 64).ok()?;
        for m in self.moves(position) {
            let weight = weights(m);
            if left < weight {
                return Some(m.best);
            }
            left -= weight;
        }
        None
    }
}
