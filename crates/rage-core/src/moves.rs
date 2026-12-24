use core::fmt;

use crate::table::Key as _;
use crate::{Kind, Square, Text, Wing};

/// What a move does besides going from one square to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveKind {
    Normal,
    /// The king takes its own rook; both end up on their castled squares.
    Castle,
    EnPassant,
    Promote(Kind),
}

/// A move in 16 bits: from, to, and a four-bit tag.
///
/// `Move::NONE` is a1a1, which can never be legal.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Move(u16);

const CASTLE: u16 = 1;
const EN_PASSANT: u16 = 2;
/// Promotions are tagged `PROMOTE + kind`, knight to queen.
const PROMOTE: u16 = 4;

impl Move {
    pub const NONE: Self = Self(0);

    #[must_use]
    #[inline]
    pub const fn new(from: Square, to: Square, kind: MoveKind) -> Self {
        let tag = match kind {
            MoveKind::Normal => 0,
            MoveKind::Castle => CASTLE,
            MoveKind::EnPassant => EN_PASSANT,
            MoveKind::Promote(piece) => PROMOTE + piece as u16,
        };
        Self(from.number() as u16 | ((to.number() as u16) << 6) | (tag << 12))
    }

    #[must_use]
    #[inline]
    pub const fn normal(from: Square, to: Square) -> Self {
        Self::new(from, to, MoveKind::Normal)
    }

    #[must_use]
    #[inline]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "`Square::new` keeps six bits"
    )]
    pub const fn from(self) -> Square {
        Square::new(self.0 as u8)
    }

    #[must_use]
    #[inline]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "`Square::new` keeps six bits"
    )]
    pub const fn to(self) -> Square {
        Square::new((self.0 >> 6) as u8)
    }

    #[must_use]
    #[inline]
    pub const fn kind(self) -> MoveKind {
        match self.0 >> 12 {
            CASTLE => MoveKind::Castle,
            EN_PASSANT => MoveKind::EnPassant,
            5 => MoveKind::Promote(Kind::Knight),
            6 => MoveKind::Promote(Kind::Bishop),
            7 => MoveKind::Promote(Kind::Rook),
            8 => MoveKind::Promote(Kind::Queen),
            _ => MoveKind::Normal,
        }
    }

    /// Whether this is neither castling, en passant nor a promotion.
    #[must_use]
    #[inline]
    pub const fn is_normal(self) -> bool {
        self.0 >> 12 == 0
    }

    /// The piece a pawn becomes, if this is a promotion.
    #[must_use]
    #[inline]
    pub const fn promotion(self) -> Option<Kind> {
        match self.kind() {
            MoveKind::Promote(kind) => Some(kind),
            MoveKind::Normal | MoveKind::Castle | MoveKind::EnPassant => None,
        }
    }

    #[must_use]
    #[inline]
    pub const fn is_some(self) -> bool {
        self.0 != 0
    }

    /// The raw bits, for storage in a table.
    #[must_use]
    #[inline]
    pub const fn bits(self) -> u16 {
        self.0
    }

    /// Rebuilds a move from storage. Any bits are accepted; check the result with
    /// [`crate::Position::is_legal`] before playing it.
    #[must_use]
    #[inline]
    pub const fn from_bits(bits: u16) -> Self {
        Self(bits)
    }

    /// Writes a move in UCI form. In Chess960 castling is the king taking its rook; otherwise it
    /// is the king's own two-square step.
    #[must_use]
    pub fn uci(self, chess960: bool) -> Text<5> {
        let mut text = Text::new();
        if !self.is_some() {
            for byte in *b"0000" {
                text.push(byte);
            }
            return text;
        }
        let from = self.from();
        let to = match self.kind() {
            MoveKind::Castle if !chess960 => self.castled_king(),
            MoveKind::Castle | MoveKind::Normal | MoveKind::EnPassant | MoveKind::Promote(_) => {
                self.to()
            }
        };
        for square in [from, to] {
            text.push(b'a' + square.file());
            text.push(b'1' + square.rank());
        }
        if let Some(kind) = self.promotion() {
            text.push(kind.letter());
        }
        text
    }

    /// Where the king ends up, if this is castling.
    pub(crate) const fn castled_king(self) -> Square {
        let wing = if self.to().file() > self.from().file() {
            Wing::King
        } else {
            Wing::Queen
        };
        Square::at(wing.goal_files().0, self.from().rank())
    }

    /// An index below 4096 made of the two squares.
    #[must_use]
    #[inline]
    pub fn squares(self) -> usize {
        (self.from().index() << 6) | self.to().index()
    }
}

/// Shows the internal form, where castling is the king taking its rook.
impl fmt::Debug for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.from(), self.to())?;
        self.promotion()
            .map_or(Ok(()), |k| write!(f, "{}", char::from(k.letter())))
    }
}
