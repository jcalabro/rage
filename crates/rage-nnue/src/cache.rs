use rage_core::{Bitboard, Color, Kind, Piece, Position};

use crate::features::{KING_BUCKETS, View};
use crate::file::Network;
use crate::kernel::{self, Sums};

/// The sums of a view as they were when its king last lived there, and the pieces they are for.
#[derive(Debug, Clone, Copy)]
struct Entry {
    sums: Sums,
    kinds: [Bitboard; 6],
    sides: [Bitboard; 2],
}

/// Remembers old sums for every place a king can be. When a king moves into another set of
/// inputs, only the pieces that changed since its last visit have to be counted.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cache {
    entries: [[Entry; 2 * KING_BUCKETS]; 2],
}

impl Cache {
    pub(crate) const EMPTY: Self = Self {
        entries: [[Entry {
            sums: Sums::ZERO,
            kinds: [Bitboard::EMPTY; 6],
            sides: [Bitboard::EMPTY; 2],
        }; 2 * KING_BUCKETS]; 2],
    };

    /// Forgets everything, which is the empty board.
    pub(crate) fn clear(&mut self, network: &Network<'_>) {
        for entry in self.entries.as_flattened_mut() {
            kernel::load(&mut entry.sums, network.bias);
            entry.kinds = [Bitboard::EMPTY; 6];
            entry.sides = [Bitboard::EMPTY; 2];
        }
    }

    /// Computes the sums of one side's view of a position.
    pub(crate) fn refresh(
        &mut self,
        network: &Network<'_>,
        position: &Position,
        color: Color,
        to: &mut Sums,
    ) {
        let view = View::of(position, color);
        let [white, black] = &mut self.entries;
        let side = match color {
            Color::White => white,
            Color::Black => black,
        };
        let Some(entry) = side.get_mut(view.slot()) else {
            return;
        };
        for (kind, old_kind) in Kind::ALL.into_iter().zip(&mut entry.kinds) {
            for (owner, old_side) in Color::ALL.into_iter().zip(&entry.sides) {
                let now = position.pieces(owner, kind).0;
                let then = old_kind.0 & old_side.0;
                let piece = Piece::new(owner, kind);
                for square in Bitboard(now & !then) {
                    if let Some(row) = network.rows.get(view.input(piece, square)) {
                        kernel::add(&mut entry.sums, row);
                    }
                }
                for square in Bitboard(then & !now) {
                    if let Some(row) = network.rows.get(view.input(piece, square)) {
                        kernel::sub(&mut entry.sums, row);
                    }
                }
            }
            *old_kind = position.kind(kind);
        }
        entry.sides = Color::ALL.map(|c| position.side(c));
        *to = entry.sums;
    }
}
