use rage_core::{Color, Kind, Observer, Piece, Square};

/// A piece on a square in one number, or nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Change(u16);

impl Change {
    const NOTHING: Self = Self(u16::MAX);

    #[inline]
    pub(crate) const fn new(piece: Piece, square: Square) -> Self {
        Self(((piece.code() as u16) << 6) | square.number() as u16)
    }

    #[inline]
    pub(crate) const fn bits(self) -> u16 {
        self.0
    }

    #[inline]
    pub(crate) const fn is_some(self) -> bool {
        self.0 != Self::NOTHING.0
    }

    #[inline]
    #[expect(clippy::cast_possible_truncation, reason = "six bits")]
    pub(crate) const fn square(self) -> Square {
        Square::new(self.0 as u8)
    }

    #[expect(clippy::cast_possible_truncation, reason = "four bits")]
    const fn get(self) -> Option<(Piece, Square)> {
        match Piece::from_code((self.0 >> 6) as u8) {
            Some(piece) if self.is_some() => Some((piece, self.square())),
            _ => None,
        }
    }
}

/// The pieces that a move lifted and put down.
///
/// Every part has the same size and is read the way it was written. Reading several parts at once
/// just after they were written would stall the processor.
#[derive(Debug, Clone, Copy)]
pub struct MoveDelta {
    /// Where the moving piece was, and what is there now. Castling moves the king first.
    pub(crate) from: Change,
    pub(crate) to: Change,
    /// What was captured.
    pub(crate) taken: Change,
    /// The rook's move when castling.
    pub(crate) rook_from: Change,
    pub(crate) rook_to: Change,
}

impl MoveDelta {
    /// Nothing moved: passing the turn.
    pub const NONE: Self = Self {
        from: Change::NOTHING,
        to: Change::NOTHING,
        taken: Change::NOTHING,
        rook_from: Change::NOTHING,
        rook_to: Change::NOTHING,
    };

    /// Where the king of `color` came from, if it moved.
    #[inline]
    pub(crate) fn king_from(&self, color: Color) -> Option<Square> {
        let king = Piece::new(color, Kind::King);
        (self.from.0 >> 6 == u16::from(king.code())).then(|| self.from.square())
    }

    /// Everything that left its square.
    pub fn lifted(&self) -> impl Iterator<Item = (Piece, Square)> {
        [self.from, self.taken, self.rook_from]
            .into_iter()
            .filter_map(Change::get)
    }

    /// Everything that is on a new square.
    pub fn put(&self) -> impl Iterator<Item = (Piece, Square)> {
        [self.to, self.rook_to].into_iter().filter_map(Change::get)
    }
}

impl Default for MoveDelta {
    fn default() -> Self {
        Self::NONE
    }
}

impl Observer for MoveDelta {
    #[inline]
    fn go(&mut self, piece: Piece, from: Square, becomes: Piece, to: Square) {
        self.from = Change::new(piece, from);
        self.to = Change::new(becomes, to);
    }

    #[inline]
    fn take(&mut self, piece: Piece, square: Square) {
        self.taken = Change::new(piece, square);
    }

    #[inline]
    fn rook(&mut self, rook: Piece, from: Square, to: Square) {
        self.rook_from = Change::new(rook, from);
        self.rook_to = Change::new(rook, to);
    }
}
