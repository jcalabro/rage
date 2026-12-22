//! Counting move sequences, the standard check on a move generator.

use crate::{Counter, Ignore, MoveList, Position, Stage};

/// Counts the leaves at `depth`, without playing the last ply.
#[must_use]
pub fn perft(position: &Position, depth: u32) -> u64 {
    if depth == 0 {
        return 1;
    }
    if depth == 1 {
        let mut counter = Counter::default();
        position.generate(Stage::All, &mut counter);
        return u64::from(counter.0);
    }
    MoveList::legal(position)
        .as_slice()
        .iter()
        .map(|m| {
            let mut next = *position;
            next.make(*m, &mut Ignore);
            perft(&next, depth - 1)
        })
        .sum()
}

/// Counts the leaves at `depth`, playing every move, as a search would.
#[must_use]
pub fn perft_playing_all(position: &Position, depth: u32) -> u64 {
    if depth == 0 {
        // Reads the position, so that the work of making it cannot be optimised away.
        return u64::from(position.king(position.turn()).bit().is_some());
    }
    MoveList::legal(position)
        .as_slice()
        .iter()
        .map(|m| {
            let mut next = *position;
            next.make(*m, &mut Ignore);
            perft_playing_all(&next, depth - 1)
        })
        .sum()
}
