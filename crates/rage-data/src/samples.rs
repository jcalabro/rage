use rage_core::{Color, Position};
use rage_search::is_decisive;

use crate::games::{Game, Plies, Ply};

/// A position to learn from.
#[derive(Debug, Clone, Copy)]
pub struct Sample {
    pub position: Position,
    /// What the search thought, for the side to move.
    pub score: i16,
    /// Half points the side to move got: 0, 1 or 2.
    pub result: u8,
}

/// Replays a game and picks the positions worth learning from.
///
/// Those are the ones whose value an evaluation alone should know. In check, or when the best
/// move is a capture, it takes a search.
#[derive(Debug, Clone)]
pub struct Samples<'a> {
    position: Position,
    plies: Plies<'a>,
    /// Half points for White.
    result: u8,
    /// The game made no sense from here on.
    broken: bool,
}

impl<'a> Samples<'a> {
    /// Starts replaying a game.
    #[must_use]
    pub fn new(game: &Game<'a>) -> Self {
        let position = Position::from_fen(game.fen);
        Self {
            broken: position.is_err(),
            position: position.unwrap_or_else(|_| Position::start()),
            plies: game.plies(),
            result: game.result.min(2),
        }
    }

    /// Whether the replay stopped at a move that was not legal.
    #[must_use]
    pub const fn is_broken(&self) -> bool {
        self.broken
    }
}

impl Iterator for Samples<'_> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        while !self.broken {
            let ply = self.plies.next()?;
            let position = self.position;
            if !position.is_legal(ply.played) {
                self.broken = true;
                return None;
            }
            self.position = position.play(ply.played);
            let quiet = ply.flags & (Ply::RANDOM | Ply::IN_CHECK | Ply::NOISY) == 0;
            if quiet && !is_decisive(i32::from(ply.score)) {
                return Some(Sample {
                    position,
                    score: ply.score,
                    result: match position.turn() {
                        Color::White => self.result,
                        Color::Black => 2 - self.result,
                    },
                });
            }
        }
        None
    }
}
