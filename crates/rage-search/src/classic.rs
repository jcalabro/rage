use rage_core::{Color, Kind, Piece, Position, Square, Table};

use rage_nnue::MoveDelta;

use crate::evaluator::Evaluator;
use crate::score::{MAX_EVAL, MAX_PLY};

/// A pair of scores: one for the middlegame, one for the endgame.
#[derive(Debug, Clone, Copy, Default)]
struct Pair {
    middle: i32,
    end: i32,
    /// How much of the middlegame is left; 24 at the start.
    phase: i32,
}

/// A position's sums, except for the move that led to it.
#[derive(Debug, Clone, Copy)]
struct Step {
    before: Pair,
    delta: MoveDelta,
}

/// A simple evaluation: material and where pieces stand, blended from middlegame to endgame.
///
/// It stands in until there is a network. The numbers come from formulas about the centre,
/// advancement and king safety, not from any other engine's tables.
#[derive(Debug, Clone, Copy)]
pub struct Classic {
    stack: Table<usize, Step, 256>,
    ply: usize,
}

const _: () = assert!(MAX_PLY < 256, "one entry for every ply");

const TEMPO: i32 = 12;
const BISHOP_PAIR: i32 = 28;

/// How far a square is from the edge, 0 to 3, along one axis.
const fn inward(coordinate: i32) -> i32 {
    if coordinate < 4 {
        coordinate
    } else {
        7 - coordinate
    }
}

/// What a white piece is worth on a square, as (middlegame, endgame).
const fn worth(kind: Kind, square: u8) -> (i32, i32) {
    let (file, rank) = ((square & 7) as i32, (square >> 3) as i32);
    let centre = inward(file) + inward(rank);
    match kind {
        Kind::Pawn => {
            let central = if inward(file) == 3 { 10 } else { 0 };
            let step = rank - 1;
            (82 + central * step / 2 + 2 * step, 100 + 3 * step * step)
        }
        Kind::Knight => (300 + 11 * centre, 290 + 8 * centre),
        Kind::Bishop => (330 + 5 * centre, 310 + 4 * centre),
        Kind::Rook => {
            let seventh = if rank == 6 { 18 } else { 0 };
            (480 + 4 * inward(file) + seventh, 530 + seventh / 2)
        }
        Kind::Queen => (990 + 2 * centre, 960 + 7 * centre),
        // The king hides on its own back rank early on and walks to the centre later.
        Kind::King => {
            let walked = if rank < 3 { rank } else { 3 };
            (20 - 18 * walked - 9 * inward(file), 11 * centre - 30)
        }
    }
}

const fn phase_of(kind: Kind) -> i32 {
    match kind {
        Kind::Knight | Kind::Bishop => 1,
        Kind::Rook => 2,
        Kind::Queen => 4,
        Kind::Pawn | Kind::King => 0,
    }
}

/// Values by piece and square, already signed for White's point of view.
static VALUES: Table<Piece, Table<Square, (i32, i32), 64>, 16> = Table::new(values());

#[expect(clippy::indexing_slicing, reason = "evaluated at compile time")]
const fn values() -> [Table<Square, (i32, i32), 64>; 16] {
    let mut all = [Table::new([(0, 0); 64]); 16];
    let mut kind = 0;
    while kind < 6 {
        let mut white = [(0, 0); 64];
        let mut black = [(0, 0); 64];
        let mut square = 0_u8;
        while square < 64 {
            let (middle, end) = worth(Kind::ALL[kind], square);
            white[square as usize] = (middle, end);
            black[(square ^ 0x38) as usize] = (-middle, -end);
            square += 1;
        }
        all[kind] = Table::new(white);
        all[kind + 8] = Table::new(black);
        kind += 1;
    }
    all
}

impl Classic {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            stack: Table::new(
                [Step {
                    before: Pair {
                        middle: 0,
                        end: 0,
                        phase: 0,
                    },
                    delta: MoveDelta::NONE,
                }; 256],
            ),
            ply: 0,
        }
    }

    /// The sums of the position reached.
    fn total(&self) -> Pair {
        let Step {
            before: mut total,
            delta,
        } = self.stack[self.ply];
        for (piece, square) in delta.lifted() {
            total.remove(piece, square);
        }
        for (piece, square) in delta.put() {
            total.add(piece, square);
        }
        total
    }
}

impl Default for Classic {
    fn default() -> Self {
        Self::new()
    }
}

impl Pair {
    #[inline]
    fn add(&mut self, piece: Piece, square: Square) {
        let (middle, end) = VALUES[piece][square];
        self.middle += middle;
        self.end += end;
        self.phase += phase_of(piece.kind());
    }

    #[inline]
    fn remove(&mut self, piece: Piece, square: Square) {
        let (middle, end) = VALUES[piece][square];
        self.middle -= middle;
        self.end -= end;
        self.phase -= phase_of(piece.kind());
    }
}

impl Evaluator for Classic {
    fn refresh(&mut self, position: &Position) {
        self.ply = 0;
        let mut total = Pair::default();
        for square in Square::all() {
            if let Some(piece) = position.piece_on(square) {
                total.add(piece, square);
            }
        }
        self.stack[0] = Step {
            before: total,
            delta: MoveDelta::NONE,
        };
    }

    #[inline]
    fn push(&mut self) -> &mut MoveDelta {
        let total = self.total();
        self.ply += 1;
        let step = &mut self.stack[self.ply];
        *step = Step {
            before: total,
            delta: MoveDelta::NONE,
        };
        &mut step.delta
    }

    #[inline]
    fn pop(&mut self) {
        self.ply = self.ply.saturating_sub(1);
    }

    #[inline]
    fn evaluate(&mut self, position: &Position) -> i32 {
        let total = self.total();
        let phase = total.phase.min(24);
        let mut score = (total.middle * phase + total.end * (24 - phase)) / 24;
        for (color, sign) in [(Color::White, 1), (Color::Black, -1)] {
            if position.pieces(color, Kind::Bishop).many() {
                score += sign * BISHOP_PAIR;
            }
        }
        let score = match position.turn() {
            Color::White => score,
            Color::Black => -score,
        };
        (score + TEMPO).clamp(-MAX_EVAL, MAX_EVAL)
    }
}
