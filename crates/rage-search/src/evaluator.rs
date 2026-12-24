use rage_core::Position;
use rage_nnue::{MoveDelta, Neural};

use crate::score::MAX_EVAL;

/// Judges positions. The search tells it about every move it plays and takes back, so that it
/// can keep state up to date instead of starting over.
pub trait Evaluator {
    /// Starts over from a position.
    fn refresh(&mut self, position: &Position);

    /// Follows a move: whoever plays it has to write down here what it changes. Passing the turn
    /// changes nothing.
    fn push(&mut self) -> &mut MoveDelta;

    /// Takes the last move back.
    fn pop(&mut self);

    /// Does the part of the work for [`Self::evaluate`] that is useful anyway, for this position or
    /// for the ones after it.
    fn prepare(&mut self, _: &Position) {}

    /// The value of the position reached, for the side to move.
    fn evaluate(&mut self, position: &Position) -> i32;
}

impl Evaluator for Neural<'_> {
    fn refresh(&mut self, position: &Position) {
        self.refresh(position);
    }

    #[inline]
    fn push(&mut self) -> &mut MoveDelta {
        self.push()
    }

    #[inline]
    fn pop(&mut self) {
        self.pop();
    }

    #[inline]
    fn prepare(&mut self, position: &Position) {
        self.prepare(position);
    }

    #[inline]
    fn evaluate(&mut self, position: &Position) -> i32 {
        self.evaluate(position).clamp(-MAX_EVAL, MAX_EVAL)
    }
}
