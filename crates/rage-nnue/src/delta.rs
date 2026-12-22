use rage_core::{Observer, Piece, Square};

/// The pieces a move lifted and put down, in order. Castling lifts and puts two.
#[derive(Debug, Clone, Copy, Default)]
pub struct MoveDelta {
    pub lifted: [Option<(Piece, Square)>; 2],
    pub put: [Option<(Piece, Square)>; 2],
}

#[inline]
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
