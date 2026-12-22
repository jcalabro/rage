//! Attack sets for every piece, from small tables built at compile time.
//!
//! Sliders use hyperbola quintessence: subtracting the slider from the blockers on its line flips
//! exactly the bits up to the first blocker, and a byte swap does the same in the other
//! direction. Ranks cannot be byte swapped, so they have a small table of their own. This was
//! 3.7% slower than PEXT in move generation, needs no unsafe code, and fits in 2 KB.

use crate::{Bitboard, Color, Kind, Square, Table};

type BySquare<T> = Table<Square, T, 64>;

#[derive(Debug, Clone, Copy)]
struct Lines {
    file: u64,
    diagonal: u64,
    anti: u64,
}

/// Everything visible from `square` going one way over an empty or occupied board.
const fn ray(square: u8, file_step: i8, rank_step: i8, occupied: u64) -> u64 {
    let mut file = (square & 7).cast_signed() + file_step;
    let mut rank = (square >> 3).cast_signed() + rank_step;
    let mut seen = 0;
    while file >= 0 && file < 8 && rank >= 0 && rank < 8 {
        let bit = 1_u64 << (rank * 8 + file);
        seen |= bit;
        if occupied & bit != 0 {
            break;
        }
        file += file_step;
        rank += rank_step;
    }
    seen
}

const fn line(square: u8, file_step: i8, rank_step: i8) -> u64 {
    ray(square, file_step, rank_step, 0) | ray(square, -file_step, -rank_step, 0)
}

#[expect(clippy::indexing_slicing, reason = "evaluated at compile time")]
const fn leaper(square: u8, steps: [(i8, i8); 8]) -> Bitboard {
    let mut seen = 0;
    let mut n = 0;
    while n < 8 {
        // A ray over a full board stops after one step.
        seen |= ray(square, steps[n].0, steps[n].1, !0);
        n += 1;
    }
    Bitboard(seen)
}

/// Builds a table by evaluating an expression for every square at compile time.
macro_rules! by_square {
    ($type:ty, $empty:expr, $square:ident => $value:expr) => {{
        #[expect(clippy::indexing_slicing, reason = "evaluated at compile time")]
        const ITEMS: [$type; 64] = {
            let mut items = [$empty; 64];
            let mut $square = 0_u8;
            while $square < 64 {
                items[$square as usize] = $value;
                $square += 1;
            }
            items
        };
        Table::new(ITEMS)
    }};
}

const KNIGHT_STEPS: [(i8, i8); 8] = [
    (1, 2),
    (2, 1),
    (2, -1),
    (1, -2),
    (-1, -2),
    (-2, -1),
    (-2, 1),
    (-1, 2),
];
const KING_STEPS: [(i8, i8); 8] = [
    (0, 1),
    (1, 1),
    (1, 0),
    (1, -1),
    (0, -1),
    (-1, -1),
    (-1, 0),
    (-1, 1),
];

static KNIGHT: BySquare<Bitboard> =
    by_square!(Bitboard, Bitboard::EMPTY, s => leaper(s, KNIGHT_STEPS));
static KING: BySquare<Bitboard> = by_square!(Bitboard, Bitboard::EMPTY, s => leaper(s, KING_STEPS));
static LINES: BySquare<Lines> = by_square!(
    Lines,
    Lines { file: 0, diagonal: 0, anti: 0 },
    s => Lines { file: line(s, 0, 1), diagonal: line(s, 1, 1), anti: line(s, 1, -1) }
);
/// Attacks along a rank: indexed by the occupancy of its six inner files, one byte per file.
static RANK: BySquare<u64> = by_square!(u64, 0, inner => rank_attacks(inner));
static BETWEEN: BySquare<BySquare<Bitboard>> = by_square!(
    BySquare<Bitboard>,
    Table::new([Bitboard::EMPTY; 64]),
    from => between_row(from)
);

const fn rank_attacks(inner: u8) -> u64 {
    let occupied = (inner as u64) << 1;
    let mut packed = 0;
    let mut file = 0;
    while file < 8 {
        packed |= (ray(file, 1, 0, occupied) | ray(file, -1, 0, occupied)) << (file * 8);
        file += 1;
    }
    packed
}

#[expect(clippy::indexing_slicing, reason = "evaluated at compile time")]
const fn between_row(from: u8) -> BySquare<Bitboard> {
    let mut row = [Bitboard::EMPTY; 64];
    let mut s = 0;
    while s < 8 {
        let (file_step, rank_step) = KING_STEPS[s];
        let mut left = ray(from, file_step, rank_step, 0);
        while left != 0 {
            let to = left.trailing_zeros() as usize;
            let up_to = ray(from, file_step, rank_step, 1 << to);
            row[to] = Bitboard(up_to & !(1 << to));
            left &= left - 1;
        }
        s += 1;
    }
    Table::new(row)
}

#[inline]
const fn along(square: Square, mask: u64, occupied: u64) -> u64 {
    let slider = square.bit().0;
    let blockers = occupied & mask;
    let up = blockers.wrapping_sub(slider);
    let down = blockers
        .swap_bytes()
        .wrapping_sub(slider.swap_bytes())
        .swap_bytes();
    (up ^ down) & mask
}

#[must_use]
#[inline]
pub fn knight(square: Square) -> Bitboard {
    KNIGHT[square]
}

#[must_use]
#[inline]
pub fn king(square: Square) -> Bitboard {
    KING[square]
}

/// The squares a `color` pawn on `square` attacks.
#[must_use]
#[inline]
pub const fn pawn(color: Color, square: Square) -> Bitboard {
    square.bit().pawn_attacks(color)
}

#[must_use]
#[inline]
pub fn bishop(square: Square, occupied: Bitboard) -> Bitboard {
    let lines = &LINES[square];
    Bitboard(along(square, lines.diagonal, occupied.0) | along(square, lines.anti, occupied.0))
}

#[must_use]
#[inline]
#[expect(
    clippy::cast_possible_truncation,
    reason = "`Square::new` keeps six bits"
)]
pub fn rook(square: Square, occupied: Bitboard) -> Bitboard {
    let shift = square.rank() * 8;
    let inner = Square::new((occupied.0 >> (shift + 1)) as u8);
    let row = (RANK[inner] >> (square.file() * 8)) & 0xff;
    Bitboard(along(square, LINES[square].file, occupied.0) | (row << shift))
}

#[must_use]
#[inline]
pub fn queen(square: Square, occupied: Bitboard) -> Bitboard {
    bishop(square, occupied) | rook(square, occupied)
}

/// What a bishop would attack on an empty board.
#[must_use]
#[inline]
pub fn diagonals(square: Square) -> Bitboard {
    let lines = &LINES[square];
    Bitboard(lines.diagonal | lines.anti)
}

/// What a rook would attack on an empty board.
#[must_use]
#[inline]
pub fn straights(square: Square) -> Bitboard {
    (Bitboard(LINES[square].file) | Bitboard::rank(square.rank())) & !square.bit()
}

/// The squares a piece attacks from `square`; for pawns, captures only.
#[must_use]
#[inline]
pub fn of(kind: Kind, color: Color, square: Square, occupied: Bitboard) -> Bitboard {
    match kind {
        Kind::Pawn => pawn(color, square),
        Kind::Knight => knight(square),
        Kind::Bishop => bishop(square, occupied),
        Kind::Rook => rook(square, occupied),
        Kind::Queen => queen(square, occupied),
        Kind::King => king(square),
    }
}

/// The squares strictly between two squares on a shared line, else nothing.
#[must_use]
#[inline]
pub fn between(a: Square, b: Square) -> Bitboard {
    BETWEEN[a][b]
}

/// The whole line through two squares, or nothing if they share none.
#[must_use]
#[inline]
pub fn line_through(a: Square, b: Square) -> Bitboard {
    let lines = &LINES[a];
    let rank = Bitboard::rank(a.rank()).0;
    for line in [lines.file, lines.diagonal, lines.anti, rank] {
        if a != b && Bitboard(line).has(b) {
            return Bitboard(line) | a.bit();
        }
    }
    Bitboard::EMPTY
}
