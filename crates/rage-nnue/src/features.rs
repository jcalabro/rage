//! What the network sees.
//!
//! Each side has its own view, in which it always plays up the board and its king is always on
//! the left half: one input for every piece on every square, in one of several sets chosen by
//! where the king is.

use rage_core::{Color, Piece, Position, Square, Table};

use crate::delta::Change;

/// Sets of inputs, chosen by the square of the viewer's king.
pub const KING_BUCKETS: usize = 4;
/// Inputs in a set: two owners, six kinds, 64 squares.
pub const SET: usize = SET_STEP as usize;
const SET_STEP: u16 = 2 * 6 * 64;
/// All inputs of one view.
pub const INPUTS: usize = KING_BUCKETS * SET;
/// The most inputs that can be on at once.
pub const MAX_ACTIVE: usize = 32;

/// How one side sees the board, which changes only when its king moves far enough.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct View {
    /// The first input of the set.
    first: u16,
    /// Turns a piece and its square, packed as a [`Change`], into what the viewer sees, by exclusive
    /// or: which way round the board is, and whose pieces are whose.
    turn: u16,
}

/// Bits of a [`Change`]: mirror the board left to right, turn it upside down, swap the owners.
const MIRROR: u16 = 0x07;
const UPSIDE_DOWN: u16 = 0x38;
const OWNER: u16 = 8 << 6;

const fn view(color: Color, king: Square) -> View {
    let king = king.seen_by(color);
    let mirrored = king.file() >= 4;
    let file = if mirrored {
        7 - king.file()
    } else {
        king.file()
    };
    let bucket = match (king.rank(), file) {
        (0, 0 | 1) => 0,
        (0, _) => 1,
        (1, _) => 2,
        _ => 3,
    };
    let turn = match color {
        Color::White => 0,
        Color::Black => UPSIDE_DOWN | OWNER,
    };
    View {
        first: bucket * SET_STEP,
        turn: if mirrored { turn | MIRROR } else { turn },
    }
}

#[expect(clippy::indexing_slicing, reason = "evaluated at compile time")]
const fn views(color: Color) -> Table<Square, View, 64> {
    let mut all = [view(color, Square::new(0)); 64];
    let mut square = 1;
    while square < 64 {
        all[square as usize] = view(color, Square::new(square));
        square += 1;
    }
    Table::new(all)
}

static VIEWS: Table<Color, Table<Square, View, 64>, 2> =
    Table::new([views(Color::White), views(Color::Black)]);

impl View {
    /// The view of `color` with its king on `king`.
    #[must_use]
    #[inline]
    pub fn new(color: Color, king: Square) -> Self {
        VIEWS[color][king]
    }

    /// The current view of `color`.
    #[must_use]
    #[inline]
    pub fn of(position: &Position, color: Color) -> Self {
        Self::new(color, position.king(color))
    }

    /// The input for a piece on a square.
    #[must_use]
    #[inline]
    pub(crate) const fn input(self, change: Change) -> usize {
        let seen = change.bits() ^ self.turn;
        // The kind and the square are in place already. The owner's bit is worth 512 there, but
        // each owner has only six kinds.
        let owner = seen / OWNER % 2;
        (self.first + seen % OWNER + owner * (6 * 64)) as usize
    }

    /// The same for a piece and a square that are not packed yet.
    #[must_use]
    pub const fn input_of(self, piece: Piece, square: Square) -> usize {
        self.input(Change::new(piece, square))
    }

    /// A number below `2 * KING_BUCKETS` that tells this view from the others of its side.
    #[must_use]
    #[inline]
    pub const fn slot(self) -> usize {
        self.first as usize / SET * 2 + (self.turn % 2) as usize
    }
}

/// Which weights of the last layer a position uses.
#[must_use]
#[inline]
pub fn output_bucket(position: &Position) -> usize {
    (position.occupied().len().saturating_sub(2) / 4) as usize % crate::OUTPUT_BUCKETS
}
