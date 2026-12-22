use core::num::NonZeroUsize;

use rage_core::{Color, Kind, Position, Text};

/// The most pieces a table can have, kings included.
pub const MAX_MEN: usize = 7;

/// Every kind but the king, from the strongest down, as file names list them.
const KINDS: [Kind; 5] = [
    Kind::Queen,
    Kind::Rook,
    Kind::Bishop,
    Kind::Knight,
    Kind::Pawn,
];

/// Which pieces each side has besides its king.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Material {
    /// How many of each kind, from the queen down, first for the side named first.
    sides: [[u8; 5]; 2],
}

impl Material {
    /// Two bare kings.
    pub const NONE: Self = Self { sides: [[0; 5]; 2] };

    /// The pieces of a position, White's first.
    #[must_use]
    pub fn of(position: &Position) -> Self {
        let count = |color| {
            KINDS.map(|kind| u8::try_from(position.pieces(color, kind).len()).unwrap_or(u8::MAX))
        };
        Self {
            sides: Color::ALL.map(count),
        }
    }

    /// The same with the sides exchanged.
    #[must_use]
    pub const fn swapped(self) -> Self {
        let [first, second] = self.sides;
        Self {
            sides: [second, first],
        }
    }

    /// A number that no other material has.
    #[must_use]
    pub fn key(self) -> u64 {
        self.sides
            .iter()
            .flatten()
            .fold(0, |key, count| (key << 4) | u64::from(*count & 15))
    }

    /// The number of pieces, kings included.
    #[must_use]
    pub fn men(self) -> usize {
        2 + self
            .sides
            .iter()
            .flatten()
            .map(|n| usize::from(*n))
            .sum::<usize>()
    }

    /// How many pawns each side has.
    pub(crate) const fn pawns(self) -> [u8; 2] {
        let [[.., first], [.., second]] = self.sides;
        [first, second]
    }

    /// Whether some piece other than the kings is the only one of its kind and colour.
    pub(crate) fn has_single(self) -> bool {
        self.sides.iter().flatten().any(|n| *n == 1)
    }

    /// The name of its table, such as `KRPvKR`.
    #[must_use]
    pub fn name(self) -> Text<16> {
        let mut name = Text::new();
        for (nth, side) in self.sides.iter().enumerate() {
            if nth == 1 {
                name.push(b'v');
            }
            name.push(b'K');
            for (kind, count) in KINDS.iter().zip(side) {
                for _ in 0..*count {
                    name.push(kind.letter().to_ascii_uppercase());
                }
            }
        }
        name
    }

    /// Everything that has a table of its own, up to `men` pieces. The stronger side is named
    /// first: the one with more pieces, or with the first better piece. They come in the order of
    /// their keys.
    pub fn all(men: usize) -> impl Iterator<Item = Self> {
        let most = men.min(MAX_MEN).saturating_sub(2);
        let total = |side: &[u8; 5]| side.iter().map(|n| usize::from(*n)).sum::<usize>();
        sides(most).flat_map(move |first| {
            sides(most)
                .filter(move |second| {
                    let (a, b) = (total(&first), total(second));
                    a + b > 0 && a + b <= most && (a, first) >= (b, *second)
                })
                .map(move |second| Self {
                    sides: [first, second],
                })
        })
    }
}

/// Every way to have up to `most` pieces, in the order of the counts.
fn sides(most: usize) -> impl Iterator<Item = [u8; 5]> {
    // The counts are the digits of a number.
    let base = NonZeroUsize::MIN.saturating_add(most);
    (0..base.get().pow(5)).filter_map(move |number| {
        let mut rest = number;
        let mut digits = [0; 5];
        for digit in digits.iter_mut().rev() {
            *digit = u8::try_from(rest % base).unwrap_or(0);
            rest /= base;
        }
        let total: usize = digits.iter().map(|d| usize::from(*d)).sum();
        (total <= most).then_some(digits)
    })
}
