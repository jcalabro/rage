use crate::attacks::{self, between, line_through};
use crate::{Bitboard, Color, Kind, Move, MoveKind, Piece, Position, Square, Wing};

/// Which moves to generate. `Noisy` and `Quiet` split `All` in two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    All,
    /// Captures and queen promotions, as [`Position::is_noisy`] defines them.
    Noisy,
    /// Everything else, under-promotions and castling included.
    Quiet,
}

/// Receives generated moves.
pub trait MoveSink {
    fn push(&mut self, m: Move);

    /// Every square that the side not to move attacks, if the receiver happens to know. That
    /// saves working it out for the king's moves.
    #[inline]
    fn danger(&self) -> Option<Bitboard> {
        None
    }

    /// Receives ordinary moves of one piece to many squares.
    #[inline]
    fn push_all(&mut self, from: Square, targets: Bitboard) {
        for to in targets {
            self.push(Move::normal(from, to));
        }
    }
}

/// Counts moves without storing them.
#[derive(Debug, Clone, Copy, Default)]
pub struct Counter(pub u32);

impl MoveSink for Counter {
    #[inline]
    fn push(&mut self, _: Move) {
        self.0 += 1;
    }

    #[inline]
    fn push_all(&mut self, _: Square, targets: Bitboard) {
        self.0 += targets.len();
    }
}

/// A fixed list of moves.
///
/// No position with possible material has more than 218 moves, and positions with impossible
/// material are refused, so 256 is enough. Past that, moves are dropped rather than written
/// out of bounds.
#[derive(Debug, Clone, Copy)]
pub struct MoveList {
    moves: [Move; 256],
    len: usize,
}

impl MoveList {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            moves: [Move::NONE; 256],
            len: 0,
        }
    }

    /// Every legal move in `position`.
    #[must_use]
    pub fn legal(position: &Position) -> Self {
        let mut list = Self::new();
        position.generate(Stage::All, &mut list);
        list
    }

    #[must_use]
    #[inline]
    pub fn as_slice(&self) -> &[Move] {
        self.moves.get(..self.len).unwrap_or_default()
    }

    #[must_use]
    #[inline]
    pub const fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Default for MoveList {
    fn default() -> Self {
        Self::new()
    }
}

impl MoveSink for MoveList {
    #[inline]
    fn push(&mut self, m: Move) {
        if let Some(slot) = self.moves.get_mut(self.len) {
            *slot = m;
            self.len += 1;
        } else {
            debug_assert!(false, "move list is full");
        }
    }
}

const PROMOTIONS: [Kind; 3] = [Kind::Knight, Kind::Rook, Kind::Bishop];

impl Position {
    /// Generates legal moves into `sink`.
    #[inline]
    pub fn generate<S: MoveSink>(&self, stage: Stage, sink: &mut S) {
        let us = self.turn;
        let occupied = self.occupied();
        let targets = match stage {
            Stage::All => !self.colors[us],
            Stage::Noisy => self.colors[!us],
            Stage::Quiet => !occupied,
        };
        let king = self.king(us);
        self.king_moves(stage, king, targets, sink);
        if self.checkers.many() {
            return;
        }
        let answers = if self.checkers.is_empty() {
            Bitboard::ALL
        } else {
            between(king, self.checkers.lowest()) | self.checkers
        };
        self.pawn_moves(stage, king, answers, sink);

        let targets = targets & answers;
        if targets.is_empty() {
            return;
        }
        let own = self.colors[us];
        for from in self.kinds[Kind::Knight] & own & !self.pinned {
            sink.push_all(from, attacks::knight(from) & targets);
        }
        let queens = self.kinds[Kind::Queen];
        for from in (self.kinds[Kind::Bishop] | queens) & own {
            let reach = attacks::bishop(from, occupied) & targets;
            sink.push_all(from, self.unless_pinned(king, from, reach));
        }
        for from in (self.kinds[Kind::Rook] | queens) & own {
            let reach = attacks::rook(from, occupied) & targets;
            sink.push_all(from, self.unless_pinned(king, from, reach));
        }
    }

    /// The moves of a piece, cut down to its pin line if it is pinned.
    #[inline]
    fn unless_pinned(&self, king: Square, from: Square, reach: Bitboard) -> Bitboard {
        if self.pinned.has(from) {
            reach & line_through(king, from)
        } else {
            reach
        }
    }

    #[inline]
    fn king_moves<S: MoveSink>(&self, stage: Stage, king: Square, targets: Bitboard, sink: &mut S) {
        let us = self.turn;
        let steps = attacks::king(king) & targets;
        let castling = stage != Stage::Noisy && self.castling.any(us) && self.checkers.is_empty();
        if steps.is_empty() && !castling {
            return;
        }
        // A king in check must not step back along the line of the check, so it cannot count as a
        // blocker. Otherwise no line reaches it and it makes no difference.
        let danger = match sink.danger() {
            Some(danger) if self.checkers.is_empty() => danger,
            _ => self.attacked_by(!us, self.occupied() ^ king.bit()),
        };
        sink.push_all(king, steps & !danger);
        if castling {
            for wing in Wing::ALL {
                if self.may_castle(wing, king, danger) {
                    sink.push(Move::new(
                        king,
                        self.castling_rook(us, wing),
                        MoveKind::Castle,
                    ));
                }
            }
        }
    }

    /// Whether castling is legal, given the squares the enemy attacks and no check.
    #[inline]
    fn may_castle(&self, wing: Wing, king: Square, danger: Bitboard) -> bool {
        let us = self.turn;
        if !self.castling.has(us, wing) {
            return false;
        }
        let rook = self.castling_rook(us, wing);
        let (king_file, rook_file) = wing.goal_files();
        let king_to = Square::at(king_file, king.rank());
        let rook_to = Square::at(rook_file, king.rank());
        let king_path = between(king, king_to) | king_to.bit();
        let rook_path = between(rook, rook_to) | rook_to.bit();
        let others = self.occupied() & !king.bit() & !rook.bit();
        // A pinned rook hides an attacker that castling would uncover; only Chess960 has this.
        ((king_path | rook_path) & others).is_empty()
            && (king_path & danger).is_empty()
            && !self.pinned.has(rook)
    }

    #[inline]
    fn pawn_moves<S: MoveSink>(&self, stage: Stage, king: Square, answers: Bitboard, sink: &mut S) {
        let us = self.turn;
        let empty = !self.occupied();
        let enemies = self.colors[!us];
        let (last, third) = match us {
            Color::White => (Bitboard::rank(7), Bitboard::rank(2)),
            Color::Black => (Bitboard::rank(0), Bitboard::rank(5)),
        };
        let pawns = self.pieces(us, Kind::Pawn);

        // Pinned pawns may only push along a file pin or capture along a diagonal one.
        let on_file = Bitboard::file(king.file());
        let pushers = pawns & (!self.pinned | on_file);
        let one = pushers.ahead(us) & empty;
        let two = (one & third).ahead(us) & empty & answers;
        let one = one & answers;
        let back = !us;
        if stage != Stage::Noisy {
            for to in one & !last {
                sink.push(Move::normal(to.ahead(back), to));
            }
            for to in two {
                sink.push(Move::normal(to.ahead(back).ahead(back), to));
            }
        }
        for to in one & last {
            Self::promote(stage, to.ahead(back), to, sink);
        }

        let prey = enemies & answers;
        let takers = pawns & prey.pawn_attacks(back);
        for from in takers {
            let reach = attacks::pawn(us, from) & prey;
            let reach = self.unless_pinned(king, from, reach);
            if (reach & last).is_some() {
                for to in reach {
                    Self::promote(stage, from, to, sink);
                }
            } else if stage != Stage::Quiet {
                sink.push_all(from, reach);
            }
        }
        if let Some(square) = self.en_passant
            && stage != Stage::Quiet
        {
            for from in attacks::pawn(back, square) & pawns {
                if self.en_passant_is_safe(from, square) {
                    sink.push(Move::new(from, square, MoveKind::EnPassant));
                }
            }
        }
    }

    #[inline]
    fn promote<S: MoveSink>(stage: Stage, from: Square, to: Square, sink: &mut S) {
        if stage != Stage::Quiet {
            sink.push(Move::new(from, to, MoveKind::Promote(Kind::Queen)));
        }
        if stage != Stage::Noisy {
            for kind in PROMOTIONS {
                sink.push(Move::new(from, to, MoveKind::Promote(kind)));
            }
        }
    }

    /// Whether `m` is a legal move here. Safe for any bits at all, such as a move read from a
    /// table entry that belongs to another position.
    #[must_use]
    pub fn is_legal(&self, m: Move) -> bool {
        let us = self.turn;
        let (from, to, kind) = (m.from(), m.to(), m.kind());
        if m != Move::new(from, to, kind) {
            return false;
        }
        let Some(piece) = self.piece_on(from).filter(|p| p.color() == us) else {
            return false;
        };
        let king = self.king(us);
        match kind {
            MoveKind::Castle => {
                // The king is not in check, so it shields nothing behind it from a slider.
                let danger = || self.attacked_by(!us, self.occupied());
                from == king
                    && self.checkers.is_empty()
                    && Wing::ALL.into_iter().any(|wing| {
                        self.castling_rook(us, wing) == to
                            && self.castling.has(us, wing)
                            && self.may_castle(wing, king, danger())
                    })
            }
            MoveKind::EnPassant => {
                self.en_passant == Some(to)
                    && piece.kind() == Kind::Pawn
                    && attacks::pawn(us, from).has(to)
                    && self.en_passant_is_safe(from, to)
            }
            MoveKind::Normal | MoveKind::Promote(_) => {
                let promotes = piece.kind() == Kind::Pawn && to.rank() == (!us).home_rank();
                promotes == m.promotion().is_some()
                    && self.can_reach(piece, from, to)
                    && self.keeps_king_safe(piece, king, from, to)
            }
        }
    }

    fn can_reach(&self, piece: Piece, from: Square, to: Square) -> bool {
        let us = piece.color();
        if self.colors[us].has(to) {
            return false;
        }
        let occupied = self.occupied();
        if piece.kind() != Kind::Pawn {
            return attacks::of(piece.kind(), us, from, occupied).has(to);
        }
        if occupied.has(to) {
            return attacks::pawn(us, from).has(to);
        }
        let one = from.ahead(us);
        let doubles = from.seen_by(us).rank() == 1 && !occupied.has(one);
        to == one || (doubles && to == one.ahead(us))
    }

    fn keeps_king_safe(&self, piece: Piece, king: Square, from: Square, to: Square) -> bool {
        if piece.kind() == Kind::King {
            let enemies = self.colors[!piece.color()];
            let after = self.occupied() ^ king.bit();
            return (self.attackers(to, after) & enemies).is_empty();
        }
        if self.checkers.many() {
            return false;
        }
        let answers_check = self.checkers.is_empty()
            || (between(king, self.checkers.lowest()) | self.checkers).has(to);
        answers_check && (!self.pinned.has(from) || line_through(king, from).has(to))
    }
}
