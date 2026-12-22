//! What the network sees.
//!
//! Each side has its own view, in which it always plays up the board and its king is always on
//! the left half: one input for every piece on every square, in one of several sets chosen by
//! where the king is.

use rage_core::{Color, Piece, Position, Square};

/// Sets of inputs, chosen by the square of the viewer's king.
pub const KING_BUCKETS: usize = 4;
/// Inputs in a set: two owners, six kinds, 64 squares.
pub const SET: usize = 2 * 6 * 64;
/// All inputs of one view.
pub const INPUTS: usize = KING_BUCKETS * SET;
/// The most inputs that can be on at once.
pub const MAX_ACTIVE: usize = 32;

/// How one side sees the board, which changes only when its king moves far enough.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct View {
    color: Color,
    bucket: u8,
    mirrored: bool,
}

impl View {
    /// The view of `color` with its king on `king`.
    #[must_use]
    #[inline]
    pub const fn new(color: Color, king: Square) -> Self {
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
        Self {
            color,
            bucket,
            mirrored,
        }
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
    pub const fn input(self, piece: Piece, square: Square) -> usize {
        let square = square.seen_by(self.color);
        let square = if self.mirrored {
            square.flip_file()
        } else {
            square
        };
        let theirs = piece.color() as usize ^ self.color as usize;
        (self.bucket as usize * 2 + theirs) * (SET / 2)
            + piece.kind() as usize * 64
            + square.number() as usize
    }

    /// A number below `2 * KING_BUCKETS` that tells this view from the others of its side.
    #[must_use]
    #[inline]
    pub const fn slot(self) -> usize {
        self.bucket as usize * 2 + self.mirrored as usize
    }
}

/// Which weights of the last layer a position uses.
#[must_use]
#[inline]
pub fn output_bucket(position: &Position) -> usize {
    (position.occupied().len().saturating_sub(2) / 4) as usize % crate::OUTPUT_BUCKETS
}
