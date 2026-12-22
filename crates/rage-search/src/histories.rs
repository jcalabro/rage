use rage_core::{Color, Kind, Move, Position};

use crate::params as p;

const QUIET: usize = 2 * 4 * 4096;
const CAPTURE: usize = 16 * 64 * 8;
/// A move seen as "this piece went to this square" has 1024 codes.
pub(crate) const PIECE_TO: usize = 1024;
const CONTINUATION: usize = PIECE_TO * PIECE_TO;
const CORRECTION: usize = 1 << 14;
const PREVIOUS: usize = 2 * PIECE_TO;

/// The memory one thread's histories need, in 16-bit words.
pub const HISTORY_WORDS: usize = QUIET + CAPTURE + CONTINUATION + 2 * CORRECTION * 4 + PREVIOUS;

/// Entries stay within plus or minus this.
pub(crate) const LIMIT: i32 = 1 << 14;
const CORRECTION_LIMIT: i32 = 1024;

/// What a thread has learned about which moves tend to work and where the evaluation errs.
#[derive(Debug)]
pub struct Histories<'a> {
    quiet: &'a mut [i16],
    capture: &'a mut [i16],
    continuation: &'a mut [i16],
    correction: [&'a mut [i16]; 4],
    previous: &'a mut [i16],
}

/// Moves `cell` towards the sign of `bonus`, more slowly the closer it is to the limit.
#[inline]
#[expect(
    clippy::cast_possible_truncation,
    reason = "the result stays within the limit"
)]
fn nudge(cell: Option<&mut i16>, bonus: i32, limit: i32) {
    if let Some(cell) = cell {
        let old = i32::from(*cell);
        let bonus = bonus.clamp(-limit, limit);
        *cell = (old + bonus - old * bonus.abs() / limit) as i16;
    }
}

#[inline]
fn read(table: &[i16], index: usize) -> i32 {
    table.get(index).copied().map_or(0, i32::from)
}

#[inline]
const fn side(color: Color) -> usize {
    color as usize
}

/// The code of the piece on a move's origin going to its target.
#[inline]
pub(crate) fn piece_to(position: &Position, m: Move) -> usize {
    position.piece_on(m.from()).map_or(0, |piece| {
        (rage_core::Key::index(piece) * 64 + usize::from(m.to().number())) % PIECE_TO
    })
}

/// See [`Histories::quiet_rows`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct QuietRows<'a> {
    quiet: &'a [i16],
    turn: Color,
    after: [Option<&'a [i16; PIECE_TO]>; 3],
}

impl QuietRows<'_> {
    #[inline]
    pub(crate) fn score(&self, position: &Position, m: Move, threats: rage_core::Bitboard) -> i32 {
        let mut score = 0;
        if p::use_quiet_history() != 0 {
            score += 2 * read(self.quiet, Histories::quiet_index(self.turn, m, threats));
        }
        if p::use_continuation() != 0 {
            let to = piece_to(position, m);
            for row in self.after.into_iter().flatten() {
                score += read(row, to);
            }
        }
        score
    }
}

impl<'a> Histories<'a> {
    /// Splits zeroed memory of at least [`HISTORY_WORDS`] words into the tables.
    #[must_use]
    pub fn new(words: &'a mut [i16]) -> Option<Self> {
        let (quiet, rest) = words.split_at_mut_checked(QUIET)?;
        let (capture, rest) = rest.split_at_mut_checked(CAPTURE)?;
        let (continuation, rest) = rest.split_at_mut_checked(CONTINUATION)?;
        let (pawn, rest) = rest.split_at_mut_checked(2 * CORRECTION)?;
        let (white, rest) = rest.split_at_mut_checked(2 * CORRECTION)?;
        let (black, rest) = rest.split_at_mut_checked(2 * CORRECTION)?;
        let (minor, rest) = rest.split_at_mut_checked(2 * CORRECTION)?;
        let (previous, _) = rest.split_at_mut_checked(PREVIOUS)?;
        Some(Self {
            quiet,
            capture,
            continuation,
            correction: [pawn, white, black, minor],
            previous,
        })
    }

    /// Forgets everything, for a new game.
    pub fn clear(&mut self) {
        self.quiet.fill(0);
        self.capture.fill(0);
        self.continuation.fill(0);
        for table in &mut self.correction {
            table.fill(0);
        }
        self.previous.fill(0);
    }

    #[inline]
    fn quiet_index(color: Color, m: Move, threats: rage_core::Bitboard) -> usize {
        let threat = usize::from(threats.has(m.from())) * 2 + usize::from(threats.has(m.to()));
        ((side(color) * 4 + threat) << 12) | m.squares()
    }

    /// The parts of the tables that matter for the quiet moves of one position.
    #[inline]
    pub(crate) fn quiet_rows(&self, position: &Position, earlier: &[usize; 3]) -> QuietRows<'_> {
        let row = |before: usize| self.continuation.as_chunks().0.get(before);
        QuietRows {
            quiet: self.quiet,
            turn: position.turn(),
            after: earlier.map(row),
        }
    }

    /// How well a quiet move has done, on its own and after the moves before it.
    #[inline]
    pub(crate) fn quiet_score(
        &self,
        position: &Position,
        m: Move,
        threats: rage_core::Bitboard,
        earlier: &[usize; 3],
    ) -> i32 {
        self.quiet_rows(position, earlier)
            .score(position, m, threats)
    }

    #[inline]
    pub(crate) fn update_quiet(
        &mut self,
        position: &Position,
        m: Move,
        threats: rage_core::Bitboard,
        earlier: &[usize; 3],
        bonus: i32,
    ) {
        let index = Self::quiet_index(position.turn(), m, threats);
        nudge(self.quiet.get_mut(index), bonus, LIMIT);
        let to = piece_to(position, m);
        for before in earlier {
            nudge(
                self.continuation.get_mut(before * PIECE_TO + to),
                bonus,
                LIMIT,
            );
        }
    }

    #[inline]
    fn capture_index(position: &Position, m: Move) -> usize {
        let victim = position.captured(m).unwrap_or(Kind::King);
        piece_to(position, m) * 8 + victim as usize
    }

    /// How well a capture has done.
    #[inline]
    pub(crate) fn capture_score(&self, position: &Position, m: Move) -> i32 {
        if p::use_capture_history() == 0 {
            return 0;
        }
        read(self.capture, Self::capture_index(position, m))
    }

    #[inline]
    pub(crate) fn update_capture(&mut self, position: &Position, m: Move, bonus: i32) {
        let index = Self::capture_index(position, m);
        nudge(self.capture.get_mut(index), bonus, LIMIT);
    }

    #[inline]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "only the low bits are kept"
    )]
    fn correction_indices(position: &Position) -> [usize; 4] {
        [
            position.pawn_key(),
            position.piece_key(Color::White),
            position.piece_key(Color::Black),
            position.minor_key(),
        ]
        .map(|key| side(position.turn()) * CORRECTION + key as usize % CORRECTION)
    }

    /// How far off the evaluation has been in positions like this one.
    #[inline]
    pub(crate) fn correction(&self, position: &Position, previous: usize) -> i32 {
        if p::use_correction() == 0 {
            return 0;
        }
        let weights = [
            p::correction_pawn(),
            p::correction_pieces(),
            p::correction_pieces(),
            p::correction_minor(),
        ];
        let mut sum = 0;
        let indices = Self::correction_indices(position);
        for ((table, index), weight) in self.correction.iter().zip(indices).zip(weights) {
            sum += read(table, index) * weight;
        }
        sum += read(self.previous, side(position.turn()) * PIECE_TO + previous)
            * p::correction_previous();
        sum / CORRECTION_LIMIT
    }

    #[inline]
    pub(crate) fn update_correction(
        &mut self,
        position: &Position,
        previous: usize,
        error: i32,
        depth: i32,
    ) {
        let quarter = CORRECTION_LIMIT / 4;
        let bonus = (error * depth / 8).clamp(-quarter, quarter);
        let indices = Self::correction_indices(position);
        for (table, index) in self.correction.iter_mut().zip(indices) {
            nudge(table.get_mut(index), bonus, CORRECTION_LIMIT);
        }
        let index = side(position.turn()) * PIECE_TO + previous;
        nudge(self.previous.get_mut(index), bonus, CORRECTION_LIMIT);
    }
}
