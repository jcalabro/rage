use rage_core::Position;

use crate::random::Random;

/// The opening positions of a match, one FEN on each line.
#[derive(Debug, Clone, Copy)]
pub struct Book<'a> {
    text: &'a [u8],
    lines: usize,
}

impl<'a> Book<'a> {
    #[must_use]
    pub fn new(text: &'a [u8]) -> Self {
        let lines = text
            .split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
            .count();
        Self { text, lines }
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        self.lines
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.lines == 0
    }

    /// The opening of pair number `pair`. Different pairs get different openings until the book
    /// is used up; the seed decides the order.
    #[must_use]
    pub fn opening(&self, pair: usize, seed: u64) -> Option<(Position, &'a [u8])> {
        // Jumping to a random byte and taking the next line favours lines after long ones a
        // little, which does not matter; what matters is that it is quick and repeatable.
        for attempt in 0..100 {
            let mixed = seed ^ (pair as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (attempt << 56);
            let at = usize::try_from(Random::new(mixed).below(self.text.len() as u64)).ok()?;
            let rest = self.text.get(at..)?;
            let next = rest
                .iter()
                .position(|b| *b == b'\n')
                .map_or(0, |n| at + n + 1);
            let line = self.text.get(next..)?.split(|b| *b == b'\n').next()?;
            let line = line.trim_ascii();
            if let Ok(position) = Position::from_fen(line) {
                return Some((position, line));
            }
        }
        None
    }
}
