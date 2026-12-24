use rage_core::{Bitboard, Kind, Move, MoveSink, Piece, Position, Square, Stage, Table};

use crate::histories::{Histories, QuietContext, piece_goes};
use crate::params as p;

/// A move and how promising it looks, in one number: the score above, the move in the low bits.
/// So the best of many moves is simply the largest number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Scored(i64);

impl Scored {
    pub(crate) const NONE: Self = Self(0);
    /// Worse than any move.
    const NOTHING: Self = Self(i64::MIN);

    #[inline]
    fn new(m: Move, score: i32) -> Self {
        Self((i64::from(score) << 16) | i64::from(m.bits()))
    }

    #[inline]
    #[expect(clippy::cast_possible_truncation, reason = "the move is the low bits")]
    const fn m(self) -> Move {
        Move::from_bits(self.0.cast_unsigned() as u16)
    }

    #[inline]
    #[expect(clippy::cast_possible_truncation, reason = "a score has 32 bits")]
    const fn score(self) -> i32 {
        (self.0 >> 16) as i32
    }
}

/// How many moves are compared at once. As many places behind the last quiet move hold
/// [`Scored::NOTHING`], so that no group of moves is incomplete.
const LANES: usize = 8;

/// One stack of moves for the whole line being searched. Each node uses the part above its
/// parent's, so nothing has to be cleared or copied.
pub(crate) type MoveStack = Table<usize, Scored, MOVE_STACK>;
pub(crate) const MOVE_STACK: usize = 1 << 16;

/// Puts captures and queen promotions on the stack with their scores.
struct NoisySink<'a> {
    stack: &'a mut MoveStack,
    end: usize,
    position: &'a Position,
    histories: &'a Histories<'a>,
}

impl NoisySink<'_> {
    #[inline]
    fn add(&mut self, m: Move, score: i32) {
        self.stack[self.end] = Scored::new(m, score);
        self.end += 1;
    }
}

impl MoveSink for NoisySink<'_> {
    #[inline]
    fn push(&mut self, m: Move) {
        let gain = self.position.captured(m).map_or(0, victim_value)
            + m.promotion().map_or(0, victim_value);
        self.add(
            m,
            gain * 32 + self.histories.capture_score(self.position, m),
        );
    }

    #[inline]
    fn push_all(&mut self, from: Square, targets: Bitboard) {
        let Some(piece) = self.position.piece_on(from) else {
            return;
        };
        for to in targets {
            let victim = self.position.piece_on(to).map(Piece::kind);
            let history = self
                .histories
                .capture_score_of(piece_goes(piece, to), victim);
            let gain = victim.map_or(0, victim_value);
            self.add(Move::normal(from, to), gain * 32 + history);
        }
    }
}

/// Puts quiet moves on the stack with their scores.
struct QuietSink<'a> {
    stack: &'a mut MoveStack,
    end: usize,
    position: &'a Position,
    histories: &'a Histories<'a>,
    context: &'a QuietContext,
}

impl MoveSink for QuietSink<'_> {
    #[inline]
    fn push(&mut self, m: Move) {
        let score = self.histories.quiet_score(self.position, m, self.context);
        self.stack[self.end] = Scored::new(m, score);
        self.end += 1;
    }

    #[inline]
    fn push_all(&mut self, from: Square, targets: Bitboard) {
        if targets.is_empty() {
            return;
        }
        let row = self.histories.quiet_row(self.position, from, self.context);
        for to in targets {
            self.stack[self.end] = Scored::new(Move::normal(from, to), row.score(to));
            self.end += 1;
        }
    }

    #[inline]
    fn danger(&self) -> Option<Bitboard> {
        self.context.knows_threats.then_some(self.context.threats)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    HashMove,
    MakeNoisy,
    GoodNoisy,
    MakeQuiet,
    Quiet,
    BadNoisy,
    Done,
}

/// Hands out the legal moves of a node, the most promising first, generating them only when
/// they are needed.
#[derive(Debug)]
pub(crate) struct Picker {
    step: Step,
    hash_move: Move,
    next: usize,
    end: usize,
    /// Captures that lose material are collected below this and come last.
    bad_end: usize,
    bad_next: usize,
    /// Whether to leave out moves that lose material altogether.
    only_gains: bool,
    want_quiets: bool,
}

const fn victim_value(kind: Kind) -> i32 {
    match kind {
        Kind::Pawn => 100,
        Kind::Knight | Kind::Bishop => 320,
        Kind::Rook => 500,
        Kind::Queen => 950,
        Kind::King => 0,
    }
}

impl Picker {
    /// `base` is the first free slot of the stack.
    pub(crate) const fn new(base: usize, hash_move: Move, quiets: bool) -> Self {
        Self {
            step: Step::HashMove,
            hash_move,
            next: base,
            end: base,
            bad_end: base,
            bad_next: base,
            only_gains: false,
            want_quiets: quiets,
        }
    }

    /// Only captures, and of those only the ones that do not lose material.
    pub(crate) const fn gains(base: usize) -> Self {
        let mut picker = Self::new(base, Move::NONE, false);
        picker.only_gains = true;
        picker
    }

    /// The first slot that child nodes may use.
    pub(crate) const fn end(&self) -> usize {
        self.end + LANES
    }

    /// Leaves out the quiet moves not handed out yet.
    pub(crate) const fn skip_quiets(&mut self) {
        self.want_quiets = false;
    }

    pub(crate) fn next(
        &mut self,
        stack: &mut MoveStack,
        position: &Position,
        histories: &Histories<'_>,
        quiet: &QuietContext,
    ) -> Option<Move> {
        loop {
            match self.step {
                Step::HashMove => {
                    self.step = Step::MakeNoisy;
                    let fits = self.want_quiets || position.is_noisy(self.hash_move);
                    if self.hash_move.is_some() && fits && position.is_legal(self.hash_move) {
                        return Some(self.hash_move);
                    }
                    self.hash_move = Move::NONE;
                }
                Step::MakeNoisy => {
                    self.make_noisy(stack, position, histories);
                    self.step = Step::GoodNoisy;
                }
                Step::GoodNoisy => {
                    let Some(best) = self.take_best(stack) else {
                        self.step = Step::MakeQuiet;
                        continue;
                    };
                    if best.m() == self.hash_move {
                        continue;
                    }
                    let bar = -best.score() / 1024;
                    if self.only_gains {
                        // Whatever loses material is of no use at all. The rest clears any lower
                        // bar, and the bar is hardly ever above zero.
                        if !position.exchange_gains(best.m(), 0) {
                            continue;
                        }
                        if bar <= 0 {
                            return Some(best.m());
                        }
                    }
                    let good = p::use_exchange() == 0
                        || quiet.is_unanswered(best.m())
                        || position.exchange_gains(best.m(), bar);
                    if good {
                        return Some(best.m());
                    }
                    stack[self.bad_end] = best;
                    self.bad_end += 1;
                }
                Step::MakeQuiet => {
                    self.step = Step::BadNoisy;
                    if self.want_quiets {
                        self.next = self.end;
                        self.make_quiet(stack, position, histories, quiet);
                        self.step = Step::Quiet;
                    }
                }
                Step::Quiet => {
                    if !self.want_quiets {
                        self.step = Step::BadNoisy;
                        continue;
                    }
                    match self.take_best_of_many(stack) {
                        Some(best) if best.m() == self.hash_move => {}
                        Some(best) => return Some(best.m()),
                        None => self.step = Step::BadNoisy,
                    }
                }
                Step::BadNoisy => {
                    if self.bad_next < self.bad_end {
                        let m = stack[self.bad_next].m();
                        self.bad_next += 1;
                        return Some(m);
                    }
                    self.step = Step::Done;
                }
                Step::Done => return None,
            }
        }
    }

    #[inline(never)]
    fn make_noisy(
        &mut self,
        stack: &mut MoveStack,
        position: &Position,
        histories: &Histories<'_>,
    ) {
        let mut sink = NoisySink {
            stack,
            end: self.end,
            position,
            histories,
        };
        position.generate(Stage::Noisy, &mut sink);
        self.end = sink.end;
    }

    #[inline(never)]
    fn make_quiet(
        &mut self,
        stack: &mut MoveStack,
        position: &Position,
        histories: &Histories<'_>,
        context: &QuietContext,
    ) {
        let mut sink = QuietSink {
            stack,
            end: self.end,
            position,
            histories,
            context,
        };
        position.generate(Stage::Quiet, &mut sink);
        self.end = sink.end;
        if let Some(padding) = stack
            .range_mut(self.end..self.end + LANES)
            .first_chunk_mut::<LANES>()
        {
            *padding = [Scored::NOTHING; LANES];
        }
    }

    /// The same as [`Self::take_best`] for long lists with padding behind them.
    #[inline]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "no position has more than a few hundred moves"
    )]
    fn take_best_of_many(&mut self, stack: &mut MoveStack) -> Option<Scored> {
        if self.next >= self.end {
            return None;
        }
        let moves = stack.range_mut(self.next..self.end + LANES);
        // The best move in each lane, and which group of moves it is in.
        let (mut best, mut group) = ([Scored::NOTHING.0; LANES], [0_i64; LANES]);
        for (at, scores) in (0..).zip(moves.as_chunks::<LANES>().0) {
            let lanes = best.iter_mut().zip(&mut group).zip(scores);
            for ((best, group), score) in lanes {
                let better = score.0 > *best;
                *best = if better { score.0 } else { *best };
                *group = if better { at } else { *group };
            }
        }
        let (mut top, mut found) = (Scored::NOTHING.0, 0);
        for (lane, (best, group)) in best.iter().zip(&group).enumerate() {
            let place = group.cast_unsigned() as usize * LANES + lane;
            let better = *best > top;
            top = if better { *best } else { top };
            found = if better { place } else { found };
        }
        // Its place goes to the first one, whose own is given up.
        let first = moves.first().copied()?;
        if let Some(place) = moves.get_mut(found) {
            *place = first;
        }
        self.next += 1;
        Some(Scored(top))
    }

    /// Swaps the best remaining move to the front and takes it.
    #[inline]
    fn take_best(&mut self, stack: &mut MoveStack) -> Option<Scored> {
        let (first, rest) = stack.range_mut(self.next..self.end).split_first_mut()?;
        // Swapping through the whole list needs no branch that the processor could guess wrong.
        let mut best = *first;
        for other in rest {
            let (low, high) = (best.min(*other), best.max(*other));
            *other = low;
            best = high;
        }
        *first = best;
        self.next += 1;
        Some(best)
    }
}
