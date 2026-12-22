use rage_core::{Observer, Piece, Position, Square};

/// The pieces a move lifted and put down, in order. Castling lifts and puts two.
#[derive(Debug, Clone, Copy, Default)]
pub struct MoveDelta {
    pub lifted: [Option<(Piece, Square)>; 2],
    pub put: [Option<(Piece, Square)>; 2],
}

const fn record(slots: &mut [Option<(Piece, Square)>; 2], change: (Piece, Square)) {
    let [first, second] = slots;
    if first.is_none() {
        *first = Some(change);
    } else {
        *second = Some(change);
    }
}

impl Observer for MoveDelta {
    #[inline]
    fn put(&mut self, piece: Piece, square: Square) {
        record(&mut self.put, (piece, square));
    }

    #[inline]
    fn lift(&mut self, piece: Piece, square: Square) {
        record(&mut self.lifted, (piece, square));
    }
}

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
