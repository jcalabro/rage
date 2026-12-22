use rage_core::{Color, Position, Table};

use crate::cache::Cache;
use crate::delta::MoveDelta;
use crate::features::{View, output_bucket};
use crate::file::Network;
use crate::kernel::{self, Sums};
use crate::{HIDDEN_ONE, OUTPUT_ONE, SCALE};

/// How many moves deep a line may go.
const PLIES: usize = 256;

/// One view of the board at one ply.
#[derive(Debug, Clone, Copy)]
struct Half {
    sums: Sums,
    view: View,
    /// Whether the sums are for this ply. They are computed only when somebody asks.
    ready: bool,
}

/// Evaluates positions with a network and keeps the first layer's sums up to date along the line
/// being searched.
#[derive(Debug)]
pub struct Neural<'a> {
    network: Network<'a>,
    halves: [Table<usize, Half, PLIES>; 2],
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
        let half = Half {
            sums: Sums::ZERO,
            view: View::new(Color::White, rage_core::Square::at(0, 0)),
            ready: false,
        };
        let mut new = Self {
            network,
            halves: [Table::new([half; PLIES]); 2],
            deltas: Table::new([MoveDelta::default(); PLIES]),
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

    /// Follows a move. Passing the turn has an empty delta.
    #[inline]
    pub fn push(&mut self, delta: &MoveDelta, after: &Position) {
        self.ply += 1;
        self.deltas[self.ply] = *delta;
        for (half, color) in self.halves.iter_mut().zip(Color::ALL) {
            let half = &mut half[self.ply];
            half.view = View::of(after, color);
            half.ready = false;
        }
    }

    /// Takes the last move back.
    #[inline]
    pub const fn pop(&mut self) {
        self.ply = self.ply.saturating_sub(1);
    }

    /// The value of the position reached, for the side to move.
    #[must_use]
    pub fn evaluate(&mut self, position: &Position) -> i32 {
        for color in Color::ALL {
            self.catch_up(position, color);
        }
        let [white, black] = &self.halves;
        let (white, black) = (&white[self.ply].sums, &black[self.ply].sums);
        let (us, them) = match position.turn() {
            Color::White => (white, black),
            Color::Black => (black, white),
        };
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

    /// Makes the sums of one view current.
    fn catch_up(&mut self, position: &Position, color: Color) {
        let [white, black] = &mut self.halves;
        let half = match color {
            Color::White => white,
            Color::Black => black,
        };
        let view = half[self.ply].view;
        // The nearest ply with sums in the same view.
        let mut from = self.ply;
        while !half[from].ready {
            if from == 0 || half[from - 1].view != view {
                self.compute(position, color);
                return;
            }
            from -= 1;
        }
        while from < self.ply {
            from += 1;
            let delta = &self.deltas[from];
            // There always is a previous ply here.
            if let Some((before, half)) = half.after_previous(from) {
                half.ready = true;
                follow(&self.network, view, delta, &before.sums, &mut half.sums);
            }
        }
    }

    /// Computes the sums of one view without the line that led here.
    fn compute(&mut self, position: &Position, color: Color) {
        let [white, black] = &mut self.halves;
        let half = match color {
            Color::White => &mut white[self.ply],
            Color::Black => &mut black[self.ply],
        };
        half.view = View::of(position, color);
        half.ready = true;
        self.cache
            .refresh(&self.network, position, color, &mut half.sums);
    }
}

/// Applies one move to the sums of a view.
#[inline]
fn follow(network: &Network<'_>, view: View, delta: &MoveDelta, from: &Sums, to: &mut Sums) {
    let row = |change: Option<_>| {
        let (piece, square) = change?;
        network.rows.get(view.input(piece, square))
    };
    let [first_on, second_on] = delta.put.map(row);
    let [first_off, second_off] = delta.lifted.map(row);
    match (first_on, second_on, first_off, second_off) {
        (Some(on), None, Some(off), None) => kernel::add_sub(to, from, on, off),
        (Some(on), None, Some(first), Some(second)) => {
            kernel::add_sub_sub(to, from, on, [first, second]);
        }
        // Castling and passing.
        _ => {
            *to = *from;
            for row in [first_on, second_on].into_iter().flatten() {
                kernel::add(to, row);
            }
            for row in [first_off, second_off].into_iter().flatten() {
                kernel::sub(to, row);
            }
        }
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
            let number = |row: Option<&crate::file::Row>| {
                row.and_then(|r| r.get(neuron))
                    .map_or(0, |n| i64::from(i16::from_le_bytes(*n)))
            };
            let mut sum = number(Some(network.bias));
            for square in rage_core::Square::all() {
                if let Some(piece) = position.piece_on(square) {
                    sum += number(network.rows.get(view.input(piece, square)));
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
