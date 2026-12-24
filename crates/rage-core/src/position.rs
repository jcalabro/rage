use crate::attacks::{self, between};
use crate::table::{Key, Table};
use crate::{Bitboard, Color, Kind, Move, MoveKind, Piece, Square, zobrist};

/// Which wing a king castles towards. In Chess960 this names the king's goal, not its direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wing {
    King = 0,
    Queen = 1,
}

impl Wing {
    pub const ALL: [Self; 2] = [Self::King, Self::Queen];

    /// The files the king and the rook end up on.
    #[must_use]
    #[inline]
    pub const fn goal_files(self) -> (u8, u8) {
        match self {
            Self::King => (6, 5),
            Self::Queen => (2, 3),
        }
    }
}

/// The castling rights that remain, one bit for each side and wing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Castling(u8);

impl Castling {
    pub const NONE: Self = Self(0);

    const fn bit(color: Color, wing: Wing) -> u8 {
        1 << (((color as u8) << 1) | wing as u8)
    }

    #[must_use]
    #[inline]
    pub const fn has(self, color: Color, wing: Wing) -> bool {
        self.0 & Self::bit(color, wing) != 0
    }

    #[must_use]
    #[inline]
    pub const fn any(self, color: Color) -> bool {
        (self.0 >> ((color as u8) << 1)) & 3 != 0
    }

    #[must_use]
    pub const fn with(self, color: Color, wing: Wing) -> Self {
        Self(self.0 | Self::bit(color, wing))
    }

    #[inline]
    const fn without(self, color: Color, wing: Wing) -> Self {
        Self(self.0 & !Self::bit(color, wing))
    }

    #[inline]
    const fn without_side(self, color: Color) -> Self {
        Self(self.0 & !(3 << ((color as u8) << 1)))
    }
}

impl Key for Castling {
    #[inline]
    fn index(self) -> usize {
        usize::from(self.0)
    }
}

/// All ones where a piece belongs to a partial key, else zero.
#[derive(Debug, Clone, Copy)]
struct KeyMasks {
    pawn: u64,
    minor: u64,
}

const fn key_masks(kind: Kind) -> KeyMasks {
    match kind {
        Kind::Pawn => KeyMasks { pawn: !0, minor: 0 },
        Kind::Knight | Kind::Bishop | Kind::King => KeyMasks { pawn: 0, minor: !0 },
        Kind::Rook | Kind::Queen => KeyMasks { pawn: 0, minor: 0 },
    }
}

static KEY_MASKS: Table<Piece, KeyMasks, 16> = {
    let [p, n, b, r, q, k] = [
        key_masks(Kind::Pawn),
        key_masks(Kind::Knight),
        key_masks(Kind::Bishop),
        key_masks(Kind::Rook),
        key_masks(Kind::Queen),
        key_masks(Kind::King),
    ];
    Table::new([p, n, b, r, q, k, r, r, p, n, b, r, q, k, r, r])
};

/// Sees every change that a move makes to the board, so that evaluation state can be kept up to
/// date without the board knowing about it.
pub trait Observer {
    /// The moving piece leaves `from` and is on `to` as another piece if it promotes.
    fn go(&mut self, piece: Piece, from: Square, becomes: Piece, to: Square);
    /// A captured piece leaves the board.
    fn take(&mut self, piece: Piece, square: Square);
    /// The rook goes too, when castling.
    fn rook(&mut self, rook: Piece, from: Square, to: Square);
}

/// An observer that compiles to nothing.
#[derive(Debug, Clone, Copy)]
pub struct Ignore;

impl Observer for Ignore {
    #[inline]
    fn go(&mut self, _: Piece, _: Square, _: Piece, _: Square) {}
    #[inline]
    fn take(&mut self, _: Piece, _: Square) {}
    #[inline]
    fn rook(&mut self, _: Piece, _: Square, _: Square) {}
}

/// A legal chess position.
///
/// The kings exist, the side that just moved is not in check, and the en passant square is set
/// only when the capture is legal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(align(64))]
pub struct Position {
    pub(crate) kinds: Table<Kind, Bitboard, 8>,
    pub(crate) colors: Table<Color, Bitboard, 2>,
    pub(crate) mailbox: Table<Square, u8, 64>,
    pub(crate) key: u64,
    pub(crate) pawn_key: u64,
    pub(crate) piece_keys: Table<Color, u64, 2>,
    pub(crate) minor_key: u64,
    pub(crate) checkers: Bitboard,
    pub(crate) pinned: Bitboard,
    /// The kings and rooks that may still castle. A move that touches none keeps all rights.
    pub(crate) castlers: Bitboard,
    pub(crate) rooks: Table<Color, [Square; 2], 2>,
    pub(crate) turn: Color,
    pub(crate) castling: Castling,
    pub(crate) en_passant: Option<Square>,
    pub(crate) halfmoves: u32,
    pub(crate) fullmoves: u32,
    /// Plies since a move that no later position can repeat across: a capture, a pawn move, or a
    /// passed turn.
    pub(crate) repeatable: u32,
}

impl Position {
    /// A board with nothing on it, to be filled by the FEN parser.
    pub(crate) const fn vacant() -> Self {
        Self {
            kinds: Table::new([Bitboard::EMPTY; 8]),
            colors: Table::new([Bitboard::EMPTY; 2]),
            mailbox: Table::new([Piece::EMPTY; 64]),
            key: 0,
            pawn_key: 0,
            piece_keys: Table::new([0; 2]),
            minor_key: 0,
            checkers: Bitboard::EMPTY,
            pinned: Bitboard::EMPTY,
            castlers: Bitboard::EMPTY,
            rooks: Table::new([[Square::new(0); 2]; 2]),
            turn: Color::White,
            castling: Castling::NONE,
            en_passant: None,
            halfmoves: 0,
            fullmoves: 1,
            repeatable: 0,
        }
    }

    /// The side to move.
    #[must_use]
    #[inline]
    pub const fn turn(&self) -> Color {
        self.turn
    }

    /// The key of the whole position, for the transposition table and repetition.
    #[must_use]
    #[inline]
    pub const fn key(&self) -> u64 {
        self.key
    }

    /// A key of the pawns alone.
    #[must_use]
    #[inline]
    pub const fn pawn_key(&self) -> u64 {
        self.pawn_key
    }

    /// A key of one side's pieces, pawns excluded.
    #[must_use]
    #[inline]
    pub fn piece_key(&self, color: Color) -> u64 {
        self.piece_keys[color]
    }

    /// A key of the knights, bishops and kings.
    #[must_use]
    #[inline]
    pub const fn minor_key(&self) -> u64 {
        self.minor_key
    }

    /// Plies since the last capture or pawn move.
    #[must_use]
    #[inline]
    pub const fn halfmoves(&self) -> u32 {
        self.halfmoves
    }

    /// How many plies back a repetition of this position could be.
    #[must_use]
    #[inline]
    pub const fn repeatable(&self) -> u32 {
        self.repeatable
    }

    /// The move number, counted from one.
    #[must_use]
    #[inline]
    pub const fn fullmoves(&self) -> u32 {
        self.fullmoves
    }

    #[must_use]
    #[inline]
    pub const fn castling(&self) -> Castling {
        self.castling
    }

    /// The square a pawn may capture on en passant, if that capture is legal.
    #[must_use]
    #[inline]
    pub const fn en_passant(&self) -> Option<Square> {
        self.en_passant
    }

    #[must_use]
    #[inline]
    pub fn occupied(&self) -> Bitboard {
        self.colors[Color::White] | self.colors[Color::Black]
    }

    #[must_use]
    #[inline]
    pub fn side(&self, color: Color) -> Bitboard {
        self.colors[color]
    }

    #[must_use]
    #[inline]
    pub fn kind(&self, kind: Kind) -> Bitboard {
        self.kinds[kind]
    }

    #[must_use]
    #[inline]
    pub fn pieces(&self, color: Color, kind: Kind) -> Bitboard {
        self.kinds[kind] & self.colors[color]
    }

    #[must_use]
    #[inline]
    pub fn king(&self, color: Color) -> Square {
        self.pieces(color, Kind::King).lowest()
    }

    #[must_use]
    #[inline]
    pub fn piece_on(&self, square: Square) -> Option<Piece> {
        Piece::from_code(self.mailbox[square])
    }

    #[must_use]
    #[inline]
    pub const fn in_check(&self) -> bool {
        self.checkers.is_some()
    }

    #[must_use]
    #[inline]
    pub const fn checkers(&self) -> Bitboard {
        self.checkers
    }

    /// The side to move's own pieces that are pinned to its king.
    #[must_use]
    #[inline]
    pub const fn pinned(&self) -> Bitboard {
        self.pinned
    }

    /// The square `color`'s rook started on for a castling right it still has.
    #[must_use]
    #[inline]
    pub fn castling_rook(&self, color: Color, wing: Wing) -> Square {
        let [king_side, queen_side] = self.rooks[color];
        match wing {
            Wing::King => king_side,
            Wing::Queen => queen_side,
        }
    }

    /// Whether the side to move has anything besides pawns and its king.
    #[must_use]
    #[inline]
    pub fn has_pieces(&self, color: Color) -> bool {
        (self.colors[color] & !(self.kinds[Kind::Pawn] | self.kinds[Kind::King])).is_some()
    }

    /// What a move captures, en passant included. Castling captures nothing.
    #[must_use]
    #[inline]
    pub fn captured(&self, m: Move) -> Option<Kind> {
        match m.kind() {
            MoveKind::Castle => None,
            MoveKind::EnPassant => Some(Kind::Pawn),
            MoveKind::Normal | MoveKind::Promote(_) => self.piece_on(m.to()).map(Piece::kind),
        }
    }

    /// Whether a move captures or promotes to a queen: the moves quiescence search looks at.
    /// Under-promotions never count, not even when they capture.
    #[must_use]
    #[inline]
    pub fn is_noisy(&self, m: Move) -> bool {
        match m.kind() {
            MoveKind::EnPassant | MoveKind::Promote(Kind::Queen) => true,
            MoveKind::Castle | MoveKind::Promote(_) => false,
            MoveKind::Normal => self.mailbox[m.to()] != Piece::EMPTY,
        }
    }

    /// Every piece of either side that attacks `square`, given these blockers.
    #[must_use]
    #[inline]
    pub fn attackers(&self, square: Square, occupied: Bitboard) -> Bitboard {
        let queens = self.kinds[Kind::Queen];
        attacks::pawn(Color::White, square) & self.pieces(Color::Black, Kind::Pawn)
            | attacks::pawn(Color::Black, square) & self.pieces(Color::White, Kind::Pawn)
            | attacks::knight(square) & self.kinds[Kind::Knight]
            | attacks::king(square) & self.kinds[Kind::King]
            | attacks::bishop(square, occupied) & (self.kinds[Kind::Bishop] | queens)
            | attacks::rook(square, occupied) & (self.kinds[Kind::Rook] | queens)
    }

    /// Every square attacked by `color`, given these blockers.
    #[must_use]
    #[inline]
    pub fn attacked_by(&self, color: Color, occupied: Bitboard) -> Bitboard {
        let own = self.colors[color];
        let queens = self.kinds[Kind::Queen];
        let mut seen = self.pieces(color, Kind::Pawn).pawn_attacks(color);
        for square in self.kinds[Kind::Knight] & own {
            seen |= attacks::knight(square);
        }
        for square in (self.kinds[Kind::Bishop] | queens) & own {
            seen |= attacks::bishop(square, occupied);
        }
        for square in (self.kinds[Kind::Rook] | queens) & own {
            seen |= attacks::rook(square, occupied);
        }
        seen | attacks::king(self.king(color))
    }

    #[inline]
    pub(crate) fn put(&mut self, piece: Piece, square: Square) {
        self.toggle(piece, square.bit(), zobrist::piece(piece, square));
        self.mailbox[square] = piece.code();
    }

    /// Moves a piece as far as the sets and keys are concerned.
    #[inline]
    fn slide(&mut self, piece: Piece, from: Square, to: Square) {
        let key = zobrist::piece(piece, from) ^ zobrist::piece(piece, to);
        self.toggle(piece, from.bit() ^ to.bit(), key);
    }

    /// Puts a piece on squares or takes it off them; `key` is the sum of their random numbers.
    #[inline]
    fn toggle(&mut self, piece: Piece, squares: Bitboard, key: u64) {
        self.kinds[piece.kind()] ^= squares;
        self.colors[piece.color()] ^= squares;
        self.key ^= key;
        // Branching on the kind of piece here would be unpredictable, so select with masks.
        let masks = &KEY_MASKS[piece];
        self.pawn_key ^= key & masks.pawn;
        self.minor_key ^= key & masks.minor;
        self.piece_keys[piece.color()] ^= key & !masks.pawn;
    }

    /// Plays a legal move and returns the position after it.
    ///
    /// Hot code should copy into its own storage and use [`Self::make`] instead. Returning a
    /// position copies it once more, and reading fields that were just written in smaller
    /// pieces stalls the processor.
    #[must_use]
    #[inline]
    pub fn play(&self, m: Move) -> Self {
        let mut next = *self;
        next.make(m, &mut Ignore);
        next
    }

    /// Plays a legal move in place and tells `observer` about every piece put down or lifted.
    #[inline]
    pub fn make<O: Observer>(&mut self, m: Move, observer: &mut O) {
        let us = self.turn;
        let (from, to) = (m.from(), m.to());
        let Some(piece) = self.piece_on(from) else {
            debug_assert!(false, "no piece to move");
            return;
        };
        self.key ^= zobrist::en_passant(self.en_passant);
        self.en_passant = None;
        self.halfmoves = self.halfmoves.saturating_add(1);
        self.repeatable = self.repeatable.saturating_add(1);
        self.fullmoves = self.fullmoves.saturating_add(us as u32);

        if m.kind() == MoveKind::Castle {
            self.castle(piece, from, to, observer);
        } else {
            let victim_square = if m.kind() == MoveKind::EnPassant {
                to.ahead(!us)
            } else {
                to
            };
            if let Some(victim) = self.piece_on(victim_square) {
                let key = zobrist::piece(victim, victim_square);
                self.toggle(victim, victim_square.bit(), key);
                self.mailbox[victim_square] = Piece::EMPTY;
                observer.take(victim, victim_square);
                self.halfmoves = 0;
                self.repeatable = 0;
            }
            let placed = if let Some(kind) = m.promotion() {
                let placed = Piece::new(us, kind);
                self.toggle(piece, from.bit(), zobrist::piece(piece, from));
                self.toggle(placed, to.bit(), zobrist::piece(placed, to));
                placed
            } else {
                self.slide(piece, from, to);
                piece
            };
            self.mailbox[from] = Piece::EMPTY;
            self.mailbox[to] = placed.code();
            observer.go(piece, from, placed, to);
            if piece.kind() == Kind::Pawn {
                self.halfmoves = 0;
                self.repeatable = 0;
            }
        }

        if (self.castlers & (from.bit() | to.bit())).is_some() {
            self.update_castling(piece, from, to);
        }
        self.turn = !us;
        self.key ^= zobrist::side(Color::Black);
        self.find_checks_and_pins();
        if piece.kind() == Kind::Pawn && from.number() ^ to.number() == 16 {
            self.offer_en_passant(from.ahead(us));
        }
    }

    /// The king on `from` castles with the rook on `to`. In Chess960 either may already be where it
    /// is going.
    #[cold]
    #[inline(never)]
    fn castle<O: Observer>(&mut self, king: Piece, from: Square, to: Square, observer: &mut O) {
        let wing = if to.file() > from.file() {
            Wing::King
        } else {
            Wing::Queen
        };
        let (king_file, rook_file) = wing.goal_files();
        let rook = Piece::new(self.turn, Kind::Rook);
        let king_to = Square::at(king_file, from.rank());
        let rook_to = Square::at(rook_file, from.rank());
        self.slide(king, from, king_to);
        self.slide(rook, to, rook_to);
        self.mailbox[from] = Piece::EMPTY;
        self.mailbox[to] = Piece::EMPTY;
        self.mailbox[king_to] = king.code();
        self.mailbox[rook_to] = rook.code();
        observer.go(king, from, king, king_to);
        observer.rook(rook, to, rook_to);
    }

    /// The key of the position after a move, as far as it can be told in a few steps. It is wrong
    /// for special moves and when castling or en passant changes, but good enough to have the
    /// memory for that position fetched ahead of time.
    #[must_use]
    #[inline]
    pub fn likely_key_after(&self, m: Move) -> u64 {
        let (from, to) = (m.from(), m.to());
        let piece = self.mailbox[from];
        self.key
            ^ zobrist::occupant(piece, from)
            ^ zobrist::occupant(piece, to)
            ^ zobrist::occupant(self.mailbox[to], to)
            ^ zobrist::en_passant(self.en_passant)
            ^ zobrist::side(Color::Black)
    }

    /// Passes the turn. Only legal when not in check.
    #[must_use]
    #[inline]
    pub fn pass(&self) -> Self {
        let mut next = *self;
        next.key ^= zobrist::en_passant(self.en_passant) ^ zobrist::side(Color::Black);
        next.en_passant = None;
        next.halfmoves = self.halfmoves.saturating_add(1);
        next.repeatable = 0;
        next.fullmoves = self.fullmoves.saturating_add(self.turn as u32);
        next.turn = !self.turn;
        next.find_checks_and_pins();
        next
    }

    fn update_castling(&mut self, piece: Piece, from: Square, to: Square) {
        let mut rights = self.castling;
        if piece.kind() == Kind::King {
            rights = rights.without_side(piece.color());
        }
        for color in Color::ALL {
            for wing in Wing::ALL {
                let rook = self.castling_rook(color, wing);
                if rook == from || rook == to {
                    rights = rights.without(color, wing);
                }
            }
        }
        self.key ^= zobrist::castling(self.castling) ^ zobrist::castling(rights);
        self.castling = rights;
        self.castlers = self.find_castlers();
    }

    pub(crate) fn find_castlers(&self) -> Bitboard {
        let mut squares = Bitboard::EMPTY;
        for color in Color::ALL {
            for wing in Wing::ALL {
                if self.castling.has(color, wing) {
                    squares |= self.castling_rook(color, wing).bit() | self.king(color).bit();
                }
            }
        }
        squares
    }

    /// Records the en passant square if the side to move can legally capture on it.
    pub(crate) fn offer_en_passant(&mut self, square: Square) {
        let us = self.turn;
        let mut capturers = attacks::pawn(!us, square) & self.pieces(us, Kind::Pawn);
        if capturers.any(|from| self.en_passant_is_safe(from, square)) {
            self.en_passant = Some(square);
            self.key ^= zobrist::en_passant(self.en_passant);
        }
    }

    /// Whether the king is safe once the pawn on `from` has captured en passant on `square`. Two
    /// pawns leave the board at once, so ordinary pin detection does not cover this.
    pub(crate) fn en_passant_is_safe(&self, from: Square, square: Square) -> bool {
        let us = self.turn;
        let victim = square.ahead(!us).bit();
        let after = (self.occupied() ^ from.bit() ^ victim) | square.bit();
        let enemies = self.colors[!us] & !victim;
        (self.attackers(self.king(us), after) & enemies).is_empty()
    }

    #[inline]
    pub(crate) fn find_checks_and_pins(&mut self) {
        let us = self.turn;
        let king = self.king(us);
        let enemies = self.colors[!us];
        let queens = self.kinds[Kind::Queen];
        self.checkers = (attacks::pawn(us, king) & self.kinds[Kind::Pawn]
            | attacks::knight(king) & self.kinds[Kind::Knight])
            & enemies;
        self.pinned = Bitboard::EMPTY;
        // Every enemy slider that would see the king on an empty board gives check, pins what
        // stands between, or is blocked. That is cheaper than working out slider attacks.
        let snipers = attacks::diagonals(king) & (self.kinds[Kind::Bishop] | queens)
            | attacks::straights(king) & (self.kinds[Kind::Rook] | queens);
        let occupied = self.occupied();
        for sniper in snipers & enemies {
            let blockers = between(king, sniper) & occupied;
            if blockers.is_empty() {
                self.checkers |= sniper.bit();
            } else if !blockers.many() {
                self.pinned |= blockers & self.colors[us];
            }
        }
    }

    /// Whether neither side can ever give mate: bare kings, one minor piece, or bishops that all
    /// stand on one colour.
    #[must_use]
    pub fn is_dead(&self) -> bool {
        let heavy = self.kinds[Kind::Pawn] | self.kinds[Kind::Rook] | self.kinds[Kind::Queen];
        if heavy.is_some() {
            return false;
        }
        let (knights, bishops) = (self.kinds[Kind::Knight], self.kinds[Kind::Bishop]);
        if (knights | bishops).len() <= 1 {
            return true;
        }
        let one_shade =
            (bishops & Bitboard::DARK).is_empty() || (bishops & !Bitboard::DARK).is_empty();
        knights.is_empty() && one_shade
    }

    /// Recomputes every incremental field from the pieces alone, for tests.
    #[must_use]
    pub fn rebuilt(&self) -> Self {
        let mut fresh = Self {
            rooks: self.rooks,
            turn: self.turn,
            castling: self.castling,
            halfmoves: self.halfmoves,
            fullmoves: self.fullmoves,
            repeatable: self.repeatable,
            ..Self::vacant()
        };
        for square in Square::all() {
            if let Some(piece) = self.piece_on(square) {
                fresh.put(piece, square);
            }
        }
        fresh.key ^= zobrist::castling(self.castling) ^ zobrist::side(self.turn);
        fresh.castlers = fresh.find_castlers();
        fresh.find_checks_and_pins();
        if let Some(square) = self.en_passant {
            fresh.offer_en_passant(square);
        }
        fresh
    }
}

/// Which piece stands where, and nothing else about a position.
#[derive(Debug, Clone, Copy)]
pub struct Placement {
    kinds: Table<Kind, Bitboard, 8>,
    white: Bitboard,
    mailbox: Table<Square, u8, 64>,
}

impl Placement {
    pub const EMPTY: Self = Self {
        kinds: Table::new([Bitboard::EMPTY; 8]),
        white: Bitboard::EMPTY,
        mailbox: Table::new([Piece::EMPTY; 64]),
    };

    #[must_use]
    #[inline]
    pub fn piece_on(&self, square: Square) -> Option<Piece> {
        Piece::from_code(self.mailbox[square])
    }
}

impl Position {
    #[must_use]
    #[inline]
    pub const fn placement(&self) -> Placement {
        let [white, _] = *self.colors.as_array();
        Placement {
            kinds: self.kinds,
            white,
            mailbox: self.mailbox,
        }
    }

    /// The squares that have another piece on them than they had, or none, or have one now.
    #[must_use]
    #[inline]
    pub fn changed_since(&self, old: &Placement) -> Bitboard {
        let kinds = self.kinds.as_array().iter().zip(old.kinds.as_array());
        kinds.fold(self.colors[Color::White] ^ old.white, |seen, (new, old)| {
            seen | (*new ^ *old)
        })
    }
}
