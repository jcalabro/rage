use crate::attacks;
use crate::{Bitboard, Kind, Move, MoveKind, Position};

/// Piece values for exchanges. Rough on purpose: only the order and the gaps matter.
const fn value(kind: Kind) -> i32 {
    match kind {
        Kind::Pawn => 100,
        Kind::Knight | Kind::Bishop => 320,
        Kind::Rook => 500,
        Kind::Queen => 950,
        Kind::King => 0,
    }
}

impl Position {
    /// Whether the captures started by `m` on its target square gain at least `threshold` for the
    /// mover, if both sides always recapture with their cheapest piece and stop when it pays.
    /// Pins are ignored.
    #[must_use]
    pub fn exchange_gains(&self, m: Move, threshold: i32) -> bool {
        if m.kind() == MoveKind::Castle {
            return threshold <= 0;
        }
        let (from, to) = (m.from(), m.to());
        let mut standing = self.piece_on(from).map_or(0, |p| value(p.kind()));
        let mut balance = self.captured(m).map_or(0, value) - threshold;
        if let Some(kind) = m.promotion() {
            balance += value(kind) - value(Kind::Pawn);
            standing = value(kind);
        }
        // Not even winning the piece for nothing is enough.
        if balance < 0 {
            return false;
        }
        // Even losing the capturing piece is fine.
        balance -= standing;
        if balance >= 0 {
            return true;
        }

        let mut occupied = (self.occupied() & !from.bit()) | to.bit();
        if m.kind() == MoveKind::EnPassant {
            occupied &= !to.ahead(!self.turn).bit();
        }
        let queens = self.kind(Kind::Queen);
        let diagonal = self.kind(Kind::Bishop) | queens;
        let straight = self.kind(Kind::Rook) | queens;
        let mut attackers = self.attackers(to, occupied) & occupied;
        // Whoever has no good capture left when it is their turn loses the exchange.
        let mut side = !self.turn;
        while let Some((kind, square)) = self.cheapest(attackers & self.side(side)) {
            occupied &= !square;
            if matches!(kind, Kind::Pawn | Kind::Bishop | Kind::Queen) {
                attackers |= attacks::bishop(to, occupied) & diagonal;
            }
            if matches!(kind, Kind::Rook | Kind::Queen) {
                attackers |= attacks::rook(to, occupied) & straight;
            }
            attackers &= occupied;
            side = !side;
            balance = -balance - 1 - value(kind);
            if balance >= 0 {
                // A king cannot capture a defended piece, so that recapture never happened.
                if kind == Kind::King && (attackers & self.side(side)).is_some() {
                    side = !side;
                }
                break;
            }
        }
        side != self.turn
    }

    fn cheapest(&self, own: Bitboard) -> Option<(Kind, Bitboard)> {
        Kind::ALL.into_iter().find_map(|kind| {
            let pieces = own & self.kind(kind);
            pieces.is_some().then(|| (kind, pieces.lowest().bit()))
        })
    }
}
