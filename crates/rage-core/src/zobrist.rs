//! Random keys that identify positions.

use crate::position::Castling;
use crate::{Color, Piece, Square, Table};

/// `SplitMix64`, a public domain generator by Sebastiano Vigna.
const fn mix(seed: u64) -> u64 {
    let mut z = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[expect(clippy::indexing_slicing, reason = "evaluated at compile time")]
const fn keys<const N: usize>(first: u64) -> [u64; N] {
    let mut keys = [0; N];
    let mut n = 0;
    while n < N {
        keys[n] = mix(first + n as u64);
        n += 1;
    }
    keys
}

#[expect(clippy::indexing_slicing, reason = "evaluated at compile time")]
const fn piece_keys() -> [Table<Square, u64, 64>; 16] {
    let mut keys_by_piece = [Table::new([0; 64]); 16];
    let mut n = 0;
    while n < 16 {
        // An empty square counts as a piece without numbers.
        if n != Piece::EMPTY as usize {
            keys_by_piece[n] = Table::new(keys(1000 + 64 * n as u64));
        }
        n += 1;
    }
    keys_by_piece
}

static PIECES: Table<Piece, Table<Square, u64, 64>, 16> = Table::new(piece_keys());
static CASTLING: Table<Castling, u64, 16> = Table::new(keys(100));
static EN_PASSANT: [u64; 8] = keys(200);
const SIDE: u64 = mix(300);

#[inline]
pub(crate) fn piece(piece: Piece, square: Square) -> u64 {
    PIECES[piece][square]
}

/// The same for a square's code in the mailbox: zero if it is empty.
#[inline]
pub(crate) fn occupant(code: u8, square: Square) -> u64 {
    PIECES
        .as_array()
        .get(usize::from(code % 16))
        .map_or(0, |keys| keys[square])
}

#[inline]
pub(crate) fn castling(rights: Castling) -> u64 {
    CASTLING[rights]
}

#[inline]
pub(crate) fn en_passant(square: Option<Square>) -> u64 {
    square.map_or(0, |s| {
        EN_PASSANT
            .get(usize::from(s.file()))
            .copied()
            .unwrap_or_default()
    })
}

#[inline]
pub(crate) const fn side(color: Color) -> u64 {
    match color {
        Color::White => 0,
        Color::Black => SIDE,
    }
}
