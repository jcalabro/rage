use rage_core::{Color, Position, Table};

use crate::cache::Cache;
use crate::delta::{Change, MoveDelta};
use crate::features::{View, output_bucket};
use crate::file::{Network, Row};
use crate::kernel::{self, Sums};
use crate::{HIDDEN_ONE, OUTPUT_ONE, SCALE};

/// How many moves deep a line may go.
const PLIES: usize = 256;

/// Evaluates positions with a network and keeps the first layer's sums up to date along the line
/// being searched.
#[derive(Debug)]
pub struct Neural<'a> {
    network: Network<'a>,
    sums: Table<Color, Table<usize, Sums, PLIES>, 2>,
    /// Whether the sums are for the ply they are at. They are computed only when somebody asks.
    ready: Table<Color, Table<usize, bool, PLIES>, 2>,
    /// The move that led to each ply.
    deltas: Table<usize, MoveDelta, PLIES>,
    ply: usize,
    cache: Cache,
}

impl<'a> Neural<'a> {
    /// More than half a megabyte by value; call this where there is stack for it.
    #[must_use]
    #[expect(
        clippy::large_stack_arrays,
        clippy::large_stack_frames,
        reason = "happens once per thread at startup"
    )]
    pub fn new(network: Network<'a>) -> Self {
        let mut new = Self {
            network,
            sums: Table::new([Table::new([Sums::ZERO; PLIES]); 2]),
            ready: Table::new([Table::new([false; PLIES]); 2]),
            deltas: Table::new([MoveDelta::NONE; PLIES]),
            ply: 0,
            cache: Cache::EMPTY,
        };
        new.cache.clear(&network);
        new
    }

    /// Switches to another network. The next call must be [`Neural::refresh`].
    pub fn load(&mut self, network: Network<'a>) {
        self.network = network;
        self.cache.clear(&network);
    }

    /// Starts over from a position.
    pub fn refresh(&mut self, position: &Position) {
        self.ply = 0;
        for color in Color::ALL {
            self.compute(position, color);
        }
    }

    /// Follows a move: whoever plays it has to write down here what it changes. Passing the turn
    /// changes nothing.
    #[inline]
    pub fn push(&mut self) -> &mut MoveDelta {
        self.ply += 1;
        for color in Color::ALL {
            self.ready[color][self.ply] = false;
        }
        let delta = &mut self.deltas[self.ply];
        *delta = MoveDelta::NONE;
        delta
    }

    /// Takes the last move back.
    #[inline]
    pub const fn pop(&mut self) {
        self.ply = self.ply.saturating_sub(1);
    }

    /// Makes the sums current.
    #[inline]
    pub fn prepare(&mut self, position: &Position) {
        for color in Color::ALL {
            if !self.ready[color][self.ply] {
                self.catch_up(position, color);
            }
        }
    }

    /// The value of the position reached, for the side to move.
    #[must_use]
    pub fn evaluate(&mut self, position: &Position) -> i32 {
        self.prepare(position);
        let turn = position.turn();
        let (us, them) = (&self.sums[turn][self.ply], &self.sums[!turn][self.ply]);
        let bucket = output_bucket(position);
        let (Some([ours, theirs]), Some(bias)) = (
            self.network.last.as_chunks::<2>().0.get(bucket),
            self.network.last_bias.get(bucket),
        ) else {
            return 0;
        };
        let total = kernel::activate(us, ours).wrapping_add(kernel::activate(them, theirs));
        output(total, i32::from_le_bytes(*bias))
    }

    /// Makes the sums of one view current. One copy of this code serves both sides: it is large,
    /// and the processor can only keep so many instructions at hand.
    #[inline(never)]
    fn catch_up(&mut self, position: &Position, color: Color) {
        let view = View::of(position, color);
        let ready = &mut self.ready[color];
        // The nearest ply with sums in the same view.
        let mut from = self.ply;
        while !ready[from] {
            let turned = self.deltas[from]
                .king_from(color)
                .is_some_and(|king| View::new(color, king) != view);
            if from == 0 || turned {
                self.compute(position, color);
                return;
            }
            from -= 1;
        }
        let sums = &mut self.sums[color];
        while from < self.ply {
            from += 1;
            ready[from] = true;
            // There always is a previous ply here.
            if let Some((before, after)) = sums.after_previous(from) {
                follow(&self.network, view, &self.deltas[from], before, after);
            }
        }
    }

    /// Computes the sums of one view without the line that led here.
    fn compute(&mut self, position: &Position, color: Color) {
        self.ready[color][self.ply] = true;
        let sums = &mut self.sums[color][self.ply];
        self.cache.refresh(&self.network, position, color, sums);
    }
}

/// Applies one move to the sums of a view.
#[inline]
fn follow(network: &Network<'_>, view: View, delta: &MoveDelta, from: &Sums, to: &mut Sums) {
    let row = |change: Change| network.rows.get(view.input(change));
    if !delta.from.is_some() {
        *to = *from;
        return;
    }
    let (Some(on), Some(off)) = (row(delta.to), row(delta.from)) else {
        return;
    };
    if delta.taken.is_some() {
        if let Some(taken) = row(delta.taken) {
            kernel::add_sub_sub(to, from, on, [off, taken]);
        }
    } else {
        kernel::add_sub(to, from, on, off);
        if delta.rook_to.is_some() {
            follow_rook(row(delta.rook_to), row(delta.rook_from), to);
        }
    }
}

/// The second half of castling.
#[cold]
#[inline(never)]
fn follow_rook(on: Option<&Row>, off: Option<&Row>, sums: &mut Sums) {
    if let (Some(on), Some(off)) = (on, off) {
        let king_moved = *sums;
        kernel::add_sub(sums, &king_moved, on, off);
    }
}

/// Turns the last layer's sum into a score.
#[inline]
const fn output(total: i32, bias: i32) -> i32 {
    let total = total as i64 / HIDDEN_ONE as i64 + bias as i64;
    let score = total * SCALE as i64 / (HIDDEN_ONE as i64 * OUTPUT_ONE as i64);
    #[expect(clippy::cast_possible_truncation, reason = "far smaller than 32 bits")]
    {
        score as i32
    }
}

/// The value of a position computed step by step from its definition, to check the fast code.
#[must_use]
pub fn slow(network: &Network<'_>, position: &Position) -> i32 {
    let mut total = 0_i64;
    let bucket = output_bucket(position);
    for (color, row) in [(position.turn(), 0), (!position.turn(), 1)] {
        let view = View::of(position, color);
        for neuron in 0..crate::HIDDEN {
            let number = |row: Option<&Row>| {
                row.and_then(|r| r.get(neuron))
                    .map_or(0, |n| i64::from(i16::from_le_bytes(*n)))
            };
            let mut sum = number(Some(network.bias));
            for square in rage_core::Square::all() {
                if let Some(piece) = position.piece_on(square) {
                    sum += number(network.rows.get(view.input(Change::new(piece, square))));
                }
            }
            let clipped = sum.clamp(0, i64::from(HIDDEN_ONE));
            total += clipped * clipped * number(network.last.get(bucket * 2 + row));
        }
    }
    let bias = network
        .last_bias
        .get(bucket)
        .map_or(0, |b| i32::from_le_bytes(*b));
    let total = total / i64::from(HIDDEN_ONE) + i64::from(bias);
    let score = total * i64::from(SCALE) / i64::from(HIDDEN_ONE * OUTPUT_ONE);
    i32::try_from(score).unwrap_or(i32::MAX)
}
