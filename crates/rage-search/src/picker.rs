use rage_core::{Bitboard, Kind, Move, MoveSink, Position, Stage, Table};

use crate::histories::Histories;
use crate::params as p;

/// A move and how promising it looks, in one number: the score above, the move in the low bits.
/// So the best of many moves is simply the largest number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Scored(i64);

impl Scored {
    pub(crate) const NONE: Self = Self(0);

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

/// One stack of moves for the whole line being searched. Each node uses the part above its
/// parent's, so nothing has to be cleared or copied.
pub(crate) type MoveStack = Table<usize, Scored, MOVE_STACK>;
pub(crate) const MOVE_STACK: usize = 1 << 16;

struct Pusher<'a> {
    stack: &'a mut MoveStack,
    end: usize,
}

impl MoveSink for Pusher<'_> {
    #[inline]
    fn push(&mut self, m: Move) {
        self.stack[self.end] = Scored::new(m, 0);
        self.end += 1;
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
    /// What a capture must gain to count as good.
    threshold: i32,
    want_quiets: bool,
}

/// Where the quiet moves' scores come from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct QuietContext {
    pub threats: Bitboard,
    pub earlier: [usize; 3],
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
    pub(crate) const fn new(base: usize, hash_move: Move, threshold: i32, quiets: bool) -> Self {
        Self {
            step: Step::HashMove,
            hash_move,
            next: base,
            end: base,
            bad_end: base,
            bad_next: base,
            threshold,
            want_quiets: quiets,
        }
    }

    /// The first slot that child nodes may use.
    pub(crate) const fn end(&self) -> usize {
        self.end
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
                    self.generate(stack, position, Stage::Noisy);
                    for slot in stack.range_mut(self.next..self.end) {
                        let m = slot.m();
                        let gain = position.captured(m).map_or(0, victim_value)
                            + m.promotion().map_or(0, victim_value);
                        let score = gain * 32 + histories.capture_score(position, m);
                        *slot = Scored::new(m, score);
                    }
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
                    let good = p::use_exchange() == 0
                        || position.exchange_gains(best.m(), self.threshold - best.score() / 1024);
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
                        self.generate(stack, position, Stage::Quiet);
                        let rows = histories.quiet_rows(position, &quiet.earlier);
                        for slot in stack.range_mut(self.next..self.end) {
                            let m = slot.m();
                            *slot = Scored::new(m, rows.score(position, m, quiet.threats));
                        }
                        self.step = Step::Quiet;
                    }
                }
                Step::Quiet => {
                    if !self.want_quiets {
                        self.step = Step::BadNoisy;
                        continue;
                    }
                    match self.take_best(stack) {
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

    fn generate(&mut self, stack: &mut MoveStack, position: &Position, stage: Stage) {
        let mut pusher = Pusher {
            stack,
            end: self.end,
        };
        position.generate(stage, &mut pusher);
        self.end = pusher.end;
    }

    /// Swaps the best remaining move to the front and takes it.
    #[inline]
    fn take_best(&mut self, stack: &mut MoveStack) -> Option<Scored> {
        let (first, rest) = stack.range_mut(self.next..self.end).split_first_mut()?;
        // Swapping through the whole list needs no branch that the processor could guess wrong.
        for other in rest {
            let (low, high) = (*other.min(first), *other.max(first));
            *other = low;
            *first = high;
        }
        self.next += 1;
        Some(*first)
    }
}
