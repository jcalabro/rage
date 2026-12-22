use core::fmt;

use crate::{
    Bitboard, Castling, Color, Ignore, Kind, Move, MoveKind, MoveList, Piece, Position, Square,
    Text, Wing, zobrist,
};

/// The standard starting position.
pub const START_FEN: &[u8] = b"rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

/// Why a position was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FenError {
    /// The board field does not describe eight ranks of eight files.
    Board,
    /// A side does not have exactly one king.
    Kings,
    /// A pawn stands on the first or last rank.
    PawnOnEdge,
    /// A side has more pieces than promotions could explain.
    TooManyPieces,
    SideToMove,
    /// The side that is not to move is in check.
    KingCanBeTaken,
    Castling,
    EnPassant,
    Counter,
}

impl fmt::Display for FenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Board => "the board field is malformed",
            Self::Kings => "each side needs exactly one king",
            Self::PawnOnEdge => "a pawn stands on the first or last rank",
            Self::TooManyPieces => "a side has more pieces than promotion allows",
            Self::SideToMove => "the side to move must be w or b",
            Self::KingCanBeTaken => "the side that just moved is in check",
            Self::Castling => "the castling field is malformed",
            Self::EnPassant => "the en passant field is malformed",
            Self::Counter => "a move counter is not a number",
        })
    }
}

impl core::error::Error for FenError {}

impl Position {
    /// The standard starting position.
    #[must_use]
    pub fn start() -> Self {
        Self::from_fen(START_FEN).unwrap_or_else(|_| Self::vacant())
    }

    /// Reads a FEN, an X-FEN or a Shredder-FEN.
    ///
    /// Trailing fields may be missing. Castling rights without a king and rook to match, and en
    /// passant squares without a legal capture, are dropped rather than refused, because many
    /// programs write them.
    pub fn from_fen(fen: &[u8]) -> Result<Self, FenError> {
        let mut fields = fen
            .split(u8::is_ascii_whitespace)
            .filter(|field| !field.is_empty());
        let mut position = Self::vacant();
        position.read_board(fields.next().ok_or(FenError::Board)?)?;
        position.check_material()?;
        position.turn = match fields.next() {
            Some(b"w") => Color::White,
            Some(b"b") => Color::Black,
            _ => return Err(FenError::SideToMove),
        };
        position.key ^= zobrist::side(position.turn);
        let (us, king) = (position.turn, position.king(!position.turn));
        if (position.attackers(king, position.occupied()) & position.side(us)).is_some() {
            return Err(FenError::KingCanBeTaken);
        }
        position.read_castling(fields.next().unwrap_or(b"-"))?;
        position.key ^= zobrist::castling(position.castling);
        position.castlers = position.find_castlers();
        position.find_checks_and_pins();
        match fields.next().unwrap_or(b"-") {
            b"-" => {}
            name => {
                let square = Square::parse(name).ok_or(FenError::EnPassant)?;
                position.read_en_passant(square)?;
            }
        }
        position.halfmoves = fields.next().map_or(Ok(0), counter)?;
        position.repeatable = position.halfmoves;
        position.fullmoves = fields.next().map_or(Ok(1), counter)?.max(1);
        Ok(position)
    }

    fn read_board(&mut self, field: &[u8]) -> Result<(), FenError> {
        let mut ranks = 0;
        for (row, text) in field.split(|b| *b == b'/').enumerate() {
            let rank = u8::try_from(row)
                .ok()
                .and_then(|row| 7_u8.checked_sub(row))
                .ok_or(FenError::Board)?;
            let mut file = 0;
            for &letter in text {
                if let b'1'..=b'8' = letter {
                    file += letter - b'0';
                } else {
                    let piece = Piece::from_letter(letter).ok_or(FenError::Board)?;
                    if file > 7 {
                        return Err(FenError::Board);
                    }
                    self.put(piece, Square::at(file, rank), &mut Ignore);
                    file += 1;
                }
                if file > 8 {
                    return Err(FenError::Board);
                }
            }
            if file != 8 {
                return Err(FenError::Board);
            }
            ranks += 1;
        }
        if ranks == 8 {
            Ok(())
        } else {
            Err(FenError::Board)
        }
    }

    fn check_material(&self) -> Result<(), FenError> {
        for color in Color::ALL {
            let count = |kind| self.pieces(color, kind).len();
            if count(Kind::King) != 1 {
                return Err(FenError::Kings);
            }
            let promoted = count(Kind::Knight).saturating_sub(2)
                + count(Kind::Bishop).saturating_sub(2)
                + count(Kind::Rook).saturating_sub(2)
                + count(Kind::Queen).saturating_sub(1);
            if count(Kind::Pawn) + promoted > 8 {
                return Err(FenError::TooManyPieces);
            }
        }
        let edges = Bitboard::rank(0) | Bitboard::rank(7);
        if (self.kind(Kind::Pawn) & edges).is_some() {
            return Err(FenError::PawnOnEdge);
        }
        Ok(())
    }

    fn read_castling(&mut self, field: &[u8]) -> Result<(), FenError> {
        if field == b"-" {
            return Ok(());
        }
        for &letter in field {
            let color = if letter.is_ascii_uppercase() {
                Color::White
            } else {
                Color::Black
            };
            let king = self.king(color);
            let home = Bitboard::rank(color.home_rank());
            let rooks = self.pieces(color, Kind::Rook) & home;
            let right_of_king = Bitboard(!0 << king.number());
            let rook = match letter.to_ascii_lowercase() {
                b'k' => (rooks & right_of_king).highest(),
                b'q' => {
                    let left = rooks & !right_of_king;
                    left.is_some().then(|| left.lowest())
                }
                name @ b'a'..=b'h' => {
                    let square = Square::at(name - b'a', color.home_rank());
                    rooks.has(square).then_some(square)
                }
                _ => return Err(FenError::Castling),
            };
            if let Some(rook) = rook.filter(|_| home.has(king)) {
                self.allow_castling(color, king, rook);
            }
        }
        Ok(())
    }

    fn allow_castling(&mut self, color: Color, king: Square, rook: Square) {
        let wing = if rook.file() > king.file() {
            Wing::King
        } else {
            Wing::Queen
        };
        let [king_side, queen_side] = &mut self.rooks[color];
        match wing {
            Wing::King => *king_side = rook,
            Wing::Queen => *queen_side = rook,
        }
        self.castling = self.castling.with(color, wing);
    }

    fn read_en_passant(&mut self, square: Square) -> Result<(), FenError> {
        let them = !self.turn;
        if square.seen_by(them).rank() != 2 {
            return Err(FenError::EnPassant);
        }
        // The pawn must have just passed: it stands ahead, with both squares behind it empty.
        let pawn = square.ahead(them);
        let start = square.ahead(self.turn);
        let passed = self.pieces(them, Kind::Pawn).has(pawn)
            && !self.occupied().has(square)
            && !self.occupied().has(start);
        if passed {
            self.offer_en_passant(square);
        }
        Ok(())
    }

    /// Writes the position as X-FEN, which is plain FEN whenever plain FEN is enough.
    #[must_use]
    pub fn fen(&self) -> Text<100> {
        let mut text = Text::new();
        // A FEN has at most 95 characters, so this always fits.
        match self.write_fen(&mut text) {
            Ok(()) | Err(fmt::Error) => text,
        }
    }

    fn write_fen<W: fmt::Write>(&self, out: &mut W) -> fmt::Result {
        for rank in (0..8).rev() {
            let mut gap = 0;
            for file in 0..8 {
                if let Some(piece) = self.piece_on(Square::at(file, rank)) {
                    if gap > 0 {
                        write!(out, "{gap}")?;
                    }
                    gap = 0;
                    out.write_char(char::from(piece.letter()))?;
                } else {
                    gap += 1;
                }
            }
            if gap > 0 {
                write!(out, "{gap}")?;
            }
            if rank > 0 {
                out.write_char('/')?;
            }
        }
        out.write_str(match self.turn {
            Color::White => " w ",
            Color::Black => " b ",
        })?;
        if self.castling == Castling::NONE {
            out.write_char('-')?;
        }
        for color in Color::ALL {
            for wing in Wing::ALL {
                if self.castling.has(color, wing) {
                    let letter = self.castling_letter(color, wing);
                    out.write_char(char::from(match color {
                        Color::White => letter.to_ascii_uppercase(),
                        Color::Black => letter,
                    }))?;
                }
            }
        }
        match self.en_passant {
            Some(square) => write!(out, " {square}")?,
            None => out.write_str(" -")?,
        }
        write!(out, " {} {}", self.halfmoves, self.fullmoves)
    }

    /// `k` or `q` if the rook is the outermost one, else the letter of its file.
    fn castling_letter(&self, color: Color, wing: Wing) -> u8 {
        let rook = self.castling_rook(color, wing);
        let rooks = self.pieces(color, Kind::Rook) & Bitboard::rank(color.home_rank());
        match wing {
            Wing::King if rooks.highest() == Some(rook) => b'k',
            Wing::Queen if rooks.lowest() == rook => b'q',
            Wing::King | Wing::Queen => b'a' + rook.file(),
        }
    }

    /// Reads a UCI move and returns it if it is legal. Castling may be written as the king's
    /// step, as the king taking its rook, or as `O-O` and `O-O-O`.
    #[must_use]
    pub fn parse_uci(&self, text: &[u8]) -> Option<Move> {
        let legal = MoveList::legal(self);
        let find =
            |wanted: &dyn Fn(Move) -> bool| legal.as_slice().iter().copied().find(|m| wanted(*m));
        let castle = |wing: Wing| {
            find(&|m| {
                m.kind() == MoveKind::Castle
                    && (m.to().file() > m.from().file()) == (wing == Wing::King)
            })
        };
        match text {
            b"O-O" | b"o-o" | b"0-0" => return castle(Wing::King),
            b"O-O-O" | b"o-o-o" | b"0-0-0" => return castle(Wing::Queen),
            _ => {}
        }
        let (squares, promotion) = text.split_at_checked(4)?;
        let (from, to) = squares.split_at_checked(2)?;
        let (from, to) = (Square::parse(from)?, Square::parse(to)?);
        let promotion = match promotion {
            [] => None,
            [letter] => Some(Kind::from_letter(*letter)?),
            _ => return None,
        };
        find(&|m| m.from() == from && m.to() == to && m.promotion() == promotion).or_else(|| {
            find(&|m| {
                m.kind() == MoveKind::Castle
                    && m.from() == from
                    && m.castled_king() == to
                    && promotion.is_none()
            })
        })
    }
}

/// Reads a number, capped far below overflow.
fn counter(field: &[u8]) -> Result<u32, FenError> {
    let mut value = 0_u32;
    for &digit in field {
        if !digit.is_ascii_digit() {
            return Err(FenError::Counter);
        }
        value = (value * 10 + u32::from(digit - b'0')).min(99_999);
    }
    Ok(value)
}
