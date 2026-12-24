use rage_core::{Bitboard, Color, Kind, Move, Piece, Position, Square};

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

/// Counters whose number is a power of two. An index that is too large wraps, so no lookup can fail.
#[derive(Debug)]
struct Cells<'a, const N: usize>(&'a mut [i16; N]);

impl<const N: usize> Cells<'_, N> {
    #[inline]
    #[expect(clippy::indexing_slicing, reason = "the mask keeps the index in range")]
    fn get(&self, index: usize) -> i32 {
        const { assert!(N.is_power_of_two(), "the mask needs it") }
        i32::from(self.0[index & (N - 1)])
    }

    /// Moves a counter towards the sign of `bonus`, more slowly the closer it is to the limit.
    #[inline]
    #[expect(clippy::indexing_slicing, reason = "the mask keeps the index in range")]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the result stays within the limit"
    )]
    fn nudge(&mut self, index: usize, bonus: i32, limit: i32) {
        let cell = &mut self.0[index & (N - 1)];
        let old = i32::from(*cell);
        let bonus = bonus.clamp(-limit, limit);
        *cell = (old + bonus - old * bonus.abs() / limit) as i16;
    }

    /// The counters of all 64 squares from `64 * row` on.
    #[inline]
    fn squares(&self, row: usize) -> &[i16; 64] {
        let rows = self.0.as_chunks::<64>().0;
        rows.get(row & (N / 64 - 1)).unwrap_or(&[0; 64])
    }
}

/// What a thread has learned about which moves tend to work and where the evaluation errs.
#[derive(Debug)]
pub struct Histories<'a> {
    quiet: Cells<'a, QUIET>,
    capture: Cells<'a, CAPTURE>,
    continuation: Cells<'a, CONTINUATION>,
    correction: [Cells<'a, { 2 * CORRECTION }>; 4],
    previous: Cells<'a, PREVIOUS>,
}

#[inline]
const fn side(color: Color) -> usize {
    color as usize
}

/// The code of a piece going to a square.
#[inline]
pub(crate) fn piece_goes(piece: Piece, to: Square) -> usize {
    (usize::from(piece.code()) * 64 + usize::from(to.number())) % PIECE_TO
}

/// The code of the piece on a move's origin going to its target.
#[inline]
pub(crate) fn piece_to(position: &Position, m: Move) -> usize {
    position
        .piece_on(m.from())
        .map_or(0, |piece| piece_goes(piece, m.to()))
}

/// What matters for the value of the quiet moves of a node.
#[derive(Debug, Clone, Copy)]
pub(crate) struct QuietContext {
    /// Every square that the opponent attacks.
    pub threats: Bitboard,
    /// Whether anybody worked them out. The capture search does without.
    pub knows_threats: bool,
    /// The moves one, two and four plies earlier, as piece-to codes.
    pub earlier: [usize; 3],
}

impl QuietContext {
    /// Whether the opponent certainly cannot capture on the target of a move, so that no exchange
    /// follows. If a line to the target opens up through the origin, the origin is attacked now.
    #[inline]
    pub(crate) const fn is_unanswered(&self, m: Move) -> bool {
        self.knows_threats
            && m.is_normal()
            && !self.threats.has(m.from())
            && !self.threats.has(m.to())
    }
}

/// How well the quiet moves of the piece on one square have done, by target.
#[derive(Debug, Clone, Copy)]
pub(crate) struct QuietRow<'a> {
    /// To squares that are safe, and to those that the opponent attacks.
    alone: [&'a [i16; 64]; 2],
    after: [&'a [i16; 64]; 3],
    threats: Bitboard,
}

impl QuietRow<'_> {
    #[inline]
    pub(crate) fn score(&self, to: Square) -> i32 {
        let get = |row: &[i16; 64]| {
            row.get(usize::from(to.number()))
                .copied()
                .map_or(0, i32::from)
        };
        let mut score = 0;
        if p::use_quiet_history() != 0 {
            let [safe, attacked] = self.alone;
            let row = if self.threats.has(to) { attacked } else { safe };
            score += 2 * get(row);
        }
        if p::use_continuation() != 0 {
            let [one, two, four] = self.after;
            score += get(one) + get(two) + get(four);
        }
        score
    }
}

impl<'a> Histories<'a> {
    /// Splits zeroed memory of at least [`HISTORY_WORDS`] words into the tables.
    #[must_use]
    pub const fn new(words: &'a mut [i16]) -> Option<Self> {
        let Some((quiet, rest)) = words.split_first_chunk_mut() else {
            return None;
        };
        let Some((capture, rest)) = rest.split_first_chunk_mut() else {
            return None;
        };
        let Some((continuation, rest)) = rest.split_first_chunk_mut() else {
            return None;
        };
        let Some((pawn, rest)) = rest.split_first_chunk_mut() else {
            return None;
        };
        let Some((white, rest)) = rest.split_first_chunk_mut() else {
            return None;
        };
        let Some((black, rest)) = rest.split_first_chunk_mut() else {
            return None;
        };
        let Some((minor, rest)) = rest.split_first_chunk_mut() else {
            return None;
        };
        let Some((previous, _)) = rest.split_first_chunk_mut() else {
            return None;
        };
        Some(Self {
            quiet: Cells(quiet),
            capture: Cells(capture),
            continuation: Cells(continuation),
            correction: [Cells(pawn), Cells(white), Cells(black), Cells(minor)],
            previous: Cells(previous),
        })
    }

    /// Forgets everything, for a new game.
    pub fn clear(&mut self) {
        self.quiet.0.fill(0);
        self.capture.0.fill(0);
        self.continuation.0.fill(0);
        for table in &mut self.correction {
            table.0.fill(0);
        }
        self.previous.0.fill(0);
    }

    /// Which 64 counters of the first table belong to the moves of a piece.
    #[inline]
    fn quiet_row_index(color: Color, from: Square, threatened: bool, to_threat: bool) -> usize {
        let threat = usize::from(threatened) * 2 + usize::from(to_threat);
        ((side(color) * 4 + threat) << 6) | usize::from(from.number())
    }

    /// The parts of the tables for the quiet moves of the piece on one square.
    #[inline]
    pub(crate) fn quiet_row(
        &self,
        position: &Position,
        from: Square,
        context: &QuietContext,
    ) -> QuietRow<'_> {
        let threatened = context.threats.has(from);
        let alone = |to_threat| {
            let row = Self::quiet_row_index(position.turn(), from, threatened, to_threat);
            self.quiet.squares(row)
        };
        let piece = position.piece_on(from).map_or(0, |p| usize::from(p.code()));
        let after = |before: usize| {
            self.continuation
                .squares(before * (PIECE_TO / 64) + piece % 16)
        };
        let [one, two, four] = context.earlier;
        QuietRow {
            alone: [alone(false), alone(true)],
            after: [after(one), after(two), after(four)],
            threats: context.threats,
        }
    }

    /// How well a quiet move has done, on its own and after the moves before it.
    #[inline]
    pub(crate) fn quiet_score(&self, position: &Position, m: Move, context: &QuietContext) -> i32 {
        self.quiet_row(position, m.from(), context).score(m.to())
    }

    #[inline]
    pub(crate) fn update_quiet(
        &mut self,
        position: &Position,
        m: Move,
        context: &QuietContext,
        bonus: i32,
    ) {
        let (from, to) = (m.from(), m.to());
        let (threatened, to_threat) = (context.threats.has(from), context.threats.has(to));
        let row = Self::quiet_row_index(position.turn(), from, threatened, to_threat);
        let index = row * 64 + usize::from(to.number());
        self.quiet.nudge(index, bonus, LIMIT);
        let to = piece_to(position, m);
        for before in context.earlier {
            self.continuation
                .nudge(before * PIECE_TO + to, bonus, LIMIT);
        }
    }

    #[inline]
    fn capture_index(piece_to: usize, victim: Option<Kind>) -> usize {
        piece_to * 8 + victim.unwrap_or(Kind::King) as usize
    }

    /// How well a capture has done.
    #[inline]
    pub(crate) fn capture_score(&self, position: &Position, m: Move) -> i32 {
        self.capture_score_of(piece_to(position, m), position.captured(m))
    }

    /// The same for a piece-to code and what is captured.
    #[inline]
    pub(crate) fn capture_score_of(&self, piece_to: usize, victim: Option<Kind>) -> i32 {
        if p::use_capture_history() == 0 {
            return 0;
        }
        self.capture.get(Self::capture_index(piece_to, victim))
    }

    #[inline]
    pub(crate) fn update_capture(&mut self, position: &Position, m: Move, bonus: i32) {
        let index = Self::capture_index(piece_to(position, m), position.captured(m));
        self.capture.nudge(index, bonus, LIMIT);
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
            sum += table.get(index) * weight;
        }
        sum += self
            .previous
            .get(side(position.turn()) * PIECE_TO + previous)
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
            table.nudge(index, bonus, CORRECTION_LIMIT);
        }
        let index = side(position.turn()) * PIECE_TO + previous;
        self.previous.nudge(index, bonus, CORRECTION_LIMIT);
    }
}
