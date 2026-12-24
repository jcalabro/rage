use core::fmt;
use core::ops::Not;

use crate::Bitboard;
use crate::table::Key;

/// The side to move, or the owner of a piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Color {
    White = 0,
    Black = 1,
}

impl Color {
    pub const ALL: [Self; 2] = [Self::White, Self::Black];

    /// The rank this side's pieces start on.
    #[must_use]
    #[inline]
    pub const fn home_rank(self) -> u8 {
        match self {
            Self::White => 0,
            Self::Black => 7,
        }
    }
}

impl Not for Color {
    type Output = Self;

    #[inline]
    fn not(self) -> Self {
        match self {
            Self::White => Self::Black,
            Self::Black => Self::White,
        }
    }
}

impl Key for Color {
    #[inline]
    fn index(self) -> usize {
        self as usize
    }
}

/// What a piece is, whoever owns it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Pawn = 0,
    Knight = 1,
    Bishop = 2,
    Rook = 3,
    Queen = 4,
    King = 5,
}

impl Kind {
    pub const ALL: [Self; 6] = [
        Self::Pawn,
        Self::Knight,
        Self::Bishop,
        Self::Rook,
        Self::Queen,
        Self::King,
    ];

    #[inline]
    const fn from_bits(bits: u8) -> Self {
        match bits & 7 {
            0 => Self::Pawn,
            1 => Self::Knight,
            2 => Self::Bishop,
            3 => Self::Rook,
            4 => Self::Queen,
            _ => Self::King,
        }
    }

    /// The lower-case letter used in FEN and UCI.
    #[must_use]
    pub const fn letter(self) -> u8 {
        match self {
            Self::Pawn => b'p',
            Self::Knight => b'n',
            Self::Bishop => b'b',
            Self::Rook => b'r',
            Self::Queen => b'q',
            Self::King => b'k',
        }
    }

    /// Reads a letter of either case.
    #[must_use]
    pub const fn from_letter(letter: u8) -> Option<Self> {
        match letter.to_ascii_lowercase() {
            b'p' => Some(Self::Pawn),
            b'n' => Some(Self::Knight),
            b'b' => Some(Self::Bishop),
            b'r' => Some(Self::Rook),
            b'q' => Some(Self::Queen),
            b'k' => Some(Self::King),
            _ => None,
        }
    }
}

impl Key for Kind {
    #[inline]
    fn index(self) -> usize {
        self as usize
    }
}

/// A piece with its owner, packed as `kind | color << 3`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Piece(u8);

impl Piece {
    /// The code of an empty square in [`Self::from_code`].
    pub(crate) const EMPTY: u8 = 7;

    #[must_use]
    #[inline]
    pub const fn new(color: Color, kind: Kind) -> Self {
        Self(((color as u8) << 3) | kind as u8)
    }

    #[must_use]
    #[inline]
    pub const fn color(self) -> Color {
        if self.0 & 8 == 0 {
            Color::White
        } else {
            Color::Black
        }
    }

    #[must_use]
    #[inline]
    pub const fn kind(self) -> Kind {
        Kind::from_bits(self.0)
    }

    /// The FEN letter: upper case for White.
    #[must_use]
    pub const fn letter(self) -> u8 {
        match self.color() {
            Color::White => self.kind().letter().to_ascii_uppercase(),
            Color::Black => self.kind().letter(),
        }
    }

    #[must_use]
    pub const fn from_letter(letter: u8) -> Option<Self> {
        let color = if letter.is_ascii_uppercase() {
            Color::White
        } else {
            Color::Black
        };
        match Kind::from_letter(letter) {
            Some(kind) => Some(Self::new(color, kind)),
            None => None,
        }
    }

    /// The piece as a number below 16.
    #[must_use]
    #[inline]
    pub const fn code(self) -> u8 {
        self.0
    }

    /// The piece that [`Self::code`] gave this number.
    #[must_use]
    #[inline]
    pub const fn from_code(code: u8) -> Option<Self> {
        if code == Self::EMPTY {
            None
        } else {
            Some(Self(code))
        }
    }
}

impl Key for Piece {
    #[inline]
    fn index(self) -> usize {
        usize::from(self.0)
    }
}

impl fmt::Debug for Piece {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", char::from(self.letter()))
    }
}

/// A board square, numbered from a1 = 0 along the ranks to h8 = 63.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Square(u8);

impl Square {
    /// Builds a square from its number; only the low six bits count.
    #[must_use]
    #[inline]
    pub const fn new(number: u8) -> Self {
        Self(number & 63)
    }

    /// Builds a square from a file and a rank, both 0 to 7.
    #[must_use]
    #[inline]
    pub const fn at(file: u8, rank: u8) -> Self {
        Self::new(((rank & 7) << 3) | file & 7)
    }

    #[must_use]
    #[inline]
    pub const fn number(self) -> u8 {
        self.0
    }

    #[must_use]
    #[inline]
    pub const fn file(self) -> u8 {
        self.0 & 7
    }

    #[must_use]
    #[inline]
    pub const fn rank(self) -> u8 {
        self.0 >> 3
    }

    /// The same square with the board flipped top to bottom.
    #[must_use]
    #[inline]
    pub const fn flip_rank(self) -> Self {
        Self(self.0 ^ 0x38)
    }

    /// The same square with the board mirrored left to right.
    #[must_use]
    #[inline]
    pub const fn flip_file(self) -> Self {
        Self(self.0 ^ 0x7)
    }

    /// The square as seen from `color`'s side of the board.
    #[must_use]
    #[inline]
    pub const fn seen_by(self, color: Color) -> Self {
        match color {
            Color::White => self,
            Color::Black => self.flip_rank(),
        }
    }

    /// The square one rank ahead for `color`, wrapping at the edge of the board.
    #[must_use]
    #[inline]
    pub const fn ahead(self, color: Color) -> Self {
        match color {
            Color::White => Self::new(self.0.wrapping_add(8)),
            Color::Black => Self::new(self.0.wrapping_sub(8)),
        }
    }

    #[must_use]
    #[inline]
    pub const fn bit(self) -> Bitboard {
        Bitboard(1 << self.0)
    }

    /// Reads a name such as `e4`.
    #[must_use]
    pub const fn parse(name: &[u8]) -> Option<Self> {
        match name {
            [file @ b'a'..=b'h', rank @ b'1'..=b'8'] => Some(Self::at(*file - b'a', *rank - b'1')),
            _ => None,
        }
    }

    /// Every square from a1 to h8.
    pub fn all() -> impl Iterator<Item = Self> {
        (0..64).map(Self)
    }
}

impl Key for Square {
    #[inline]
    fn index(self) -> usize {
        usize::from(self.0)
    }
}

impl fmt::Display for Square {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (file, rank) = (b'a' + self.file(), b'1' + self.rank());
        write!(f, "{}{}", char::from(file), char::from(rank))
    }
}

impl fmt::Debug for Square {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
