use rage_core::{Color, Placement, Position};

use crate::delta::Change;
use crate::features::{KING_BUCKETS, MAX_ACTIVE, View};
use crate::file::{Network, Row};
use crate::kernel::{self, Sums};

/// The sums of a view as they were when its king last lived there, and the pieces they are for.
#[derive(Debug, Clone, Copy)]
struct Entry {
    sums: Sums,
    pieces: Placement,
}

/// Remembers old sums for every place a king can be. When a king moves into another set of
/// inputs, only the pieces that changed since its last visit have to be counted.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cache {
    entries: [[Entry; 2 * KING_BUCKETS]; 2],
}

/// Rows to add or to subtract.
struct Rows<'a> {
    rows: [&'a Row; MAX_ACTIVE],
    len: usize,
}

impl<'a> Rows<'a> {
    #[inline]
    const fn new(filler: &'a Row) -> Self {
        Self {
            rows: [filler; MAX_ACTIVE],
            len: 0,
        }
    }

    #[inline]
    fn push(&mut self, row: Option<&'a Row>) {
        if let (Some(row), Some(slot)) = (row, self.rows.get_mut(self.len)) {
            *slot = row;
            self.len += 1;
        }
    }

    #[inline]
    fn as_slice(&self) -> &[&'a Row] {
        self.rows.get(..self.len).unwrap_or_default()
    }
}

impl Cache {
    pub(crate) const EMPTY: Self = Self {
        entries: [[Entry {
            sums: Sums::ZERO,
            pieces: Placement::EMPTY,
        }; 2 * KING_BUCKETS]; 2],
    };

    /// Forgets everything, which is the empty board.
    pub(crate) fn clear(&mut self, network: &Network<'_>) {
        for entry in self.entries.as_flattened_mut() {
            kernel::load(&mut entry.sums, network.bias);
            entry.pieces = Placement::EMPTY;
        }
    }

    /// Computes the sums of one side's view of a position.
    #[inline(never)]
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
        // No more pieces than fit on a board can have come or gone.
        let (mut on, mut off) = (Rows::new(network.bias), Rows::new(network.bias));
        for square in position.changed_since(&entry.pieces) {
            if let Some(piece) = position.piece_on(square) {
                on.push(network.rows.get(view.input(Change::new(piece, square))));
            }
            if let Some(piece) = entry.pieces.piece_on(square) {
                off.push(network.rows.get(view.input(Change::new(piece, square))));
            }
        }
        entry.pieces = position.placement();
        kernel::many(&mut entry.sums, to, on.as_slice(), off.as_slice());
    }
}
