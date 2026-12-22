use rage_core::Position;
use rage_nnue::{MoveDelta, Neural};

use crate::score::MAX_EVAL;

/// Judges positions. The search tells it about every move it plays and takes back, so that it
/// can keep state up to date instead of starting over.
pub trait Evaluator {
    /// Starts over from a position.
    fn refresh(&mut self, position: &Position);

    /// Follows a move. Passing the turn has an empty delta.
    fn push(&mut self, before: &Position, delta: &MoveDelta, after: &Position);

    /// Takes the last move back.
    fn pop(&mut self);

    /// The value of the position reached, for the side to move.
    fn evaluate(&mut self, position: &Position) -> i32;
}

impl Evaluator for Neural<'_> {
    fn refresh(&mut self, position: &Position) {
        self.refresh(position);
    }

    #[inline]
    fn push(&mut self, _: &Position, delta: &MoveDelta, after: &Position) {
        self.push(delta, after);
    }

    #[inline]
    fn pop(&mut self) {
        self.pop();
    }

    #[inline]
    fn evaluate(&mut self, position: &Position) -> i32 {
        self.evaluate(position).clamp(-MAX_EVAL, MAX_EVAL)
    }
}
