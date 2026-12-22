use crate::Position;

const CAPACITY: usize = 2048;

/// The keys of earlier positions, used to spot repetitions.
///
/// Only positions since the last irreversible move matter, so a game of any length fits. If a
/// game somehow shuffles for longer than the capacity, the oldest half is forgotten.
#[derive(Debug, Clone, Copy)]
pub struct KeyHistory {
    keys: [u64; CAPACITY],
    len: usize,
}

impl KeyHistory {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            keys: [0; CAPACITY],
            len: 0,
        }
    }

    pub const fn clear(&mut self) {
        self.len = 0;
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

    /// Remembers a position that is about to be left.
    #[inline]
    pub fn push(&mut self, position: &Position) {
        if self.len >= CAPACITY {
            self.keys.copy_within(CAPACITY / 2.., 0);
            self.len = CAPACITY / 2;
        }
        if let Some(slot) = self.keys.get_mut(self.len) {
            *slot = position.key();
            self.len += 1;
        }
    }

    /// Forgets the position pushed last.
    #[inline]
    pub const fn pop(&mut self) {
        self.len = self.len.saturating_sub(1);
    }

    /// Whether the position counts as drawn by repetition in a search that is `ply` plies deep:
    /// seen once since the root, or twice in all.
    #[must_use]
    #[inline]
    pub fn repeats(&self, position: &Position, ply: usize) -> bool {
        let reach = (position.repeatable() as usize).min(self.len);
        let mut seen = false;
        let mut back = 4;
        while back <= reach {
            if self.keys.get(self.len - back) == Some(&position.key()) {
                if back < ply || seen {
                    return true;
                }
                seen = true;
            }
            back += 2;
        }
        false
    }

    /// How often the position has occurred before.
    #[must_use]
    pub fn occurrences(&self, position: &Position) -> usize {
        let reach = (position.repeatable() as usize).min(self.len);
        (4..=reach)
            .step_by(2)
            .filter(|back| self.keys.get(self.len - back) == Some(&position.key()))
            .count()
    }
}

impl Default for KeyHistory {
    fn default() -> Self {
        Self::new()
    }
}
