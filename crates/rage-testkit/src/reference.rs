//! A slow, plain implementation of the rules, written from the FIDE Laws of Chess.
//!
//! It exists to disagree with the fast one. It shares no code, tables or representation with
//! it: the board is 64 letters, attacks are found by walking, and legality is found by playing the
//! move and looking at the king. References are to the Laws in force from January 2023.

use core::fmt;

const EMPTY: u8 = b'.';
const STRAIGHT: [(i8, i8); 4] = [(0, 1), (1, 0), (0, -1), (-1, 0)];
const DIAGONAL: [(i8, i8); 4] = [(1, 1), (1, -1), (-1, -1), (-1, 1)];
const JUMPS: [(i8, i8); 8] = [
    (1, 2),
    (2, 1),
    (2, -1),
    (1, -2),
    (-1, -2),
    (-2, -1),
    (-2, 1),
    (-1, 2),
];

/// A file and a rank, both 0 to 7.
type Place = (i8, i8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Special {
    None,
    Castle,
    EnPassant,
}

/// A move of the reference engine. Castling goes from the king to its rook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefMove {
    pub from: Place,
    pub to: Place,
    /// The lower-case letter of the new piece.
    pub promotion: Option<u8>,
    pub special: Special,
}

impl RefMove {
    /// A number that sorts and compares moves: from, to, promotion letter.
    #[must_use]
    pub fn code(self) -> u32 {
        let number = |(file, rank): Place| u32::from((rank * 8 + file).unsigned_abs());
        (number(self.from) << 16) | (number(self.to) << 8) | u32::from(self.promotion.unwrap_or(0))
    }
}

impl fmt::Display for RefMove {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (file, rank) in [self.from, self.to] {
            let name = [b'a' + file.unsigned_abs(), b'1' + rank.unsigned_abs()];
            write!(f, "{}{}", char::from(name[0]), char::from(name[1]))?;
        }
        self.promotion
            .map_or(Ok(()), |p| write!(f, "{}", char::from(p)))
    }
}

/// Up to 256 moves.
#[derive(Debug, Clone, Copy)]
pub struct RefMoves {
    moves: [Option<RefMove>; 256],
    len: usize,
}

impl RefMoves {
    const fn new() -> Self {
        Self {
            moves: [None; 256],
            len: 0,
        }
    }

    fn add(&mut self, m: RefMove) {
        if let Some(slot) = self.moves.get_mut(self.len) {
            *slot = Some(m);
        }
        self.len += 1;
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = RefMove> + '_ {
        self.moves.iter().take(self.len).filter_map(|m| *m)
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<RefMove> {
        self.moves.get(index).copied().flatten()
    }
}

/// A position as the Laws describe it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefBoard {
    /// The board letters from a1 to h8, `.` for an empty square.
    pub squares: [u8; 64],
    pub white_to_move: bool,
    /// The files of the rooks that may still castle: White's a-side and h-side, then Black's.
    pub castling: [Option<i8>; 4],
    /// The square a pawn has just passed over.
    pub passed: Option<Place>,
    pub quiet_plies: u32,
    pub move_number: u32,
}

const fn on_board((file, rank): Place) -> bool {
    file >= 0 && file < 8 && rank >= 0 && rank < 8
}

const fn step((file, rank): Place, (df, dr): (i8, i8)) -> Place {
    (file + df, rank + dr)
}

const fn is_white(piece: u8) -> bool {
    piece.is_ascii_uppercase()
}

impl RefBoard {
    /// Reads a FEN that is known to be good. Castling letters may be `KQkq` or rook files.
    #[must_use]
    pub fn from_fen(fen: &[u8]) -> Option<Self> {
        let mut board = Self {
            squares: [EMPTY; 64],
            white_to_move: true,
            castling: [None; 4],
            passed: None,
            quiet_plies: 0,
            move_number: 1,
        };
        let mut fields = fen.split(|b| *b == b' ');
        let mut place = (0, 7);
        for &c in fields.next()? {
            match c {
                b'/' => place = (0, place.1 - 1),
                b'1'..=b'8' => place.0 += (c - b'0').cast_signed(),
                _ => {
                    board.set(place, c);
                    place.0 += 1;
                }
            }
        }
        board.white_to_move = fields.next()? == b"w";
        for &c in fields.next()? {
            if c == b'-' {
                break;
            }
            let white = is_white(c);
            let rank = if white { 0 } else { 7 };
            let rook = if white { b'R' } else { b'r' };
            let king = board.king(white)?.0;
            let mut rooks = (0..8).filter(|f| board.get((*f, rank)) == Some(rook));
            let file = match c.to_ascii_lowercase() {
                b'q' => rooks.find(|f| *f < king)?,
                b'k' => rooks.rfind(|f| *f > king)?,
                letter => (letter - b'a').cast_signed(),
            };
            let slot = usize::from(!white) * 2 + usize::from(file > king);
            *board.castling.get_mut(slot)? = Some(file);
        }
        if let [file, rank] = fields.next()? {
            board.passed = Some(((file - b'a').cast_signed(), (rank - b'1').cast_signed()));
        }
        let mut number = || str::from_utf8(fields.next()?).ok()?.parse().ok();
        board.quiet_plies = number().unwrap_or(0);
        board.move_number = number().unwrap_or(1);
        Some(board)
    }

    /// The letter on a square, `.` if it is empty, nothing if it is off the board.
    #[must_use]
    pub fn get(&self, place: Place) -> Option<u8> {
        if !on_board(place) {
            return None;
        }
        let index = usize::from((place.1 * 8 + place.0).unsigned_abs());
        self.squares.get(index).copied()
    }

    fn set(&mut self, place: Place, piece: u8) {
        let index = usize::from((place.1 * 8 + place.0).unsigned_abs());
        if let Some(square) = self.squares.get_mut(index) {
            *square = piece;
        }
    }

    fn king(&self, white: bool) -> Option<Place> {
        let letter = if white { b'K' } else { b'k' };
        let index = self.squares.iter().position(|s| *s == letter)?;
        let index = i8::try_from(index).ok()?;
        Some((index % 8, index / 8))
    }

    /// Article 3.1.2: whether a side attacks a square, even with a pinned piece.
    #[must_use]
    pub fn attacked(&self, target: Place, by_white: bool) -> bool {
        let is = |piece: u8, kinds: &[u8]| {
            piece != EMPTY
                && is_white(piece) == by_white
                && kinds.contains(&piece.to_ascii_lowercase())
        };
        let pawn_rank = if by_white { -1 } else { 1 };
        let near = |steps: &[(i8, i8)], kinds: &[u8]| {
            steps
                .iter()
                .any(|s| self.get(step(target, *s)).is_some_and(|p| is(p, kinds)))
        };
        let far = |steps: &[(i8, i8)], kinds: &[u8]| {
            steps.iter().any(|s| {
                let mut place = step(target, *s);
                while self.get(place) == Some(EMPTY) {
                    place = step(place, *s);
                }
                self.get(place).is_some_and(|p| is(p, kinds))
            })
        };
        near(&[(-1, pawn_rank), (1, pawn_rank)], b"p")
            || near(&JUMPS, b"n")
            || near(&STRAIGHT, b"k")
            || near(&DIAGONAL, b"k")
            || far(&STRAIGHT, b"rq")
            || far(&DIAGONAL, b"bq")
    }

    #[must_use]
    pub fn in_check(&self) -> bool {
        self.king(self.white_to_move)
            .is_some_and(|king| self.attacked(king, !self.white_to_move))
    }

    /// Article 3.9: every move that does not leave the mover's own king attacked.
    #[must_use]
    pub fn legal_moves(&self) -> RefMoves {
        let mut legal = RefMoves::new();
        for m in self.candidates().iter() {
            let after = self.play(m);
            let safe = after
                .king(self.white_to_move)
                .is_some_and(|king| !after.attacked(king, !self.white_to_move));
            if safe {
                legal.add(m);
            }
        }
        legal
    }

    fn candidates(&self) -> RefMoves {
        let mut out = RefMoves::new();
        for rank in 0..8 {
            for file in 0..8 {
                let from = (file, rank);
                let Some(piece) = self.get(from) else {
                    continue;
                };
                if piece == EMPTY || is_white(piece) != self.white_to_move {
                    continue;
                }
                match piece.to_ascii_lowercase() {
                    b'p' => self.pawn(from, &mut out),
                    b'n' => self.walk(from, &JUMPS, 1, &mut out),
                    b'b' => self.walk(from, &DIAGONAL, 7, &mut out),
                    b'r' => self.walk(from, &STRAIGHT, 7, &mut out),
                    b'q' => {
                        self.walk(from, &STRAIGHT, 7, &mut out);
                        self.walk(from, &DIAGONAL, 7, &mut out);
                    }
                    _ => {
                        self.walk(from, &STRAIGHT, 1, &mut out);
                        self.walk(from, &DIAGONAL, 1, &mut out);
                        self.castle(from, &mut out);
                    }
                }
            }
        }
        out
    }

    /// Articles 3.2 to 3.6 and 3.8.1.
    fn walk(&self, from: Place, steps: &[(i8, i8)], limit: u32, out: &mut RefMoves) {
        for s in steps {
            let mut to = from;
            for _ in 0..limit {
                to = step(to, *s);
                let Some(piece) = self.get(to) else {
                    break;
                };
                if piece != EMPTY && is_white(piece) == self.white_to_move {
                    break;
                }
                out.add(RefMove {
                    from,
                    to,
                    promotion: None,
                    special: Special::None,
                });
                if piece != EMPTY {
                    break;
                }
            }
        }
    }

    /// Article 3.7.
    fn pawn(&self, from: Place, out: &mut RefMoves) {
        let (ahead, first, last) = if self.white_to_move {
            (1, 1, 7)
        } else {
            (-1, 6, 0)
        };
        let mut add = |to: Place, special| {
            if to.1 == last {
                for letter in *b"qrbn" {
                    out.add(RefMove {
                        from,
                        to,
                        promotion: Some(letter),
                        special,
                    });
                }
            } else {
                out.add(RefMove {
                    from,
                    to,
                    promotion: None,
                    special,
                });
            }
        };
        let one = step(from, (0, ahead));
        if self.get(one) == Some(EMPTY) {
            add(one, Special::None);
            let two = step(one, (0, ahead));
            if from.1 == first && self.get(two) == Some(EMPTY) {
                add(two, Special::None);
            }
        }
        for side in [-1, 1] {
            let to = step(from, (side, ahead));
            let Some(piece) = self.get(to) else {
                continue;
            };
            if piece != EMPTY && is_white(piece) != self.white_to_move {
                add(to, Special::None);
            } else if self.passed == Some(to) {
                add(to, Special::EnPassant);
            }
        }
    }

    /// Article 3.8.2 and the Chess960 guideline: all squares between king and rook and their
    /// goals must be empty but for those two, and the king may not leave, cross or reach an
    /// attacked square.
    fn castle(&self, king: Place, out: &mut RefMoves) {
        let offset = if self.white_to_move { 0 } else { 2 };
        for wing in 0..2 {
            let Some(rook) = self.castling.get(offset + wing).copied().flatten() else {
                continue;
            };
            let (king_goal, rook_goal) = if wing == 0 { (2, 3) } else { (6, 5) };
            let rank = king.1;
            let span = |a: i8, b: i8| a.min(b)..=a.max(b);
            let clear = span(king.0, king_goal)
                .chain(span(rook, rook_goal))
                .all(|f| f == king.0 || f == rook || self.get((f, rank)) == Some(EMPTY));
            let mut without_king = *self;
            without_king.set(king, EMPTY);
            let safe = span(king.0, king_goal)
                .all(|f| !without_king.attacked((f, rank), !self.white_to_move));
            if clear && safe {
                out.add(RefMove {
                    from: king,
                    to: (rook, rank),
                    promotion: None,
                    special: Special::Castle,
                });
            }
        }
    }

    /// The position after a move.
    #[must_use]
    pub fn play(&self, m: RefMove) -> Self {
        let mut next = *self;
        let piece = self.get(m.from).unwrap_or(EMPTY);
        let captures = m.special != Special::Castle && self.get(m.to) != Some(EMPTY);
        next.set(m.from, EMPTY);
        if m.special == Special::Castle {
            let rank = m.from.1;
            let rook = self.get(m.to).unwrap_or(EMPTY);
            next.set(m.to, EMPTY);
            let a_side = m.to.0 < m.from.0;
            next.set((if a_side { 2 } else { 6 }, rank), piece);
            next.set((if a_side { 3 } else { 5 }, rank), rook);
        } else {
            let placed = m.promotion.map_or(piece, |letter| {
                if self.white_to_move {
                    letter.to_ascii_uppercase()
                } else {
                    letter
                }
            });
            next.set(m.to, placed);
        }
        if m.special == Special::EnPassant {
            next.set((m.to.0, m.from.1), EMPTY);
        }

        let is_pawn = piece.eq_ignore_ascii_case(&b'p');
        next.passed = (is_pawn && (m.to.1 - m.from.1).abs() == 2)
            .then(|| (m.from.0, i8::midpoint(m.from.1, m.to.1)));
        for (slot, right) in next.castling.iter_mut().enumerate() {
            let white = slot < 2;
            let rook = right.map(|file| (file, if white { 0 } else { 7 }));
            let king_moved = piece.eq_ignore_ascii_case(&b'k') && white == self.white_to_move;
            if king_moved || rook == Some(m.from) || rook == Some(m.to) {
                *right = None;
            }
        }
        next.quiet_plies = if is_pawn || captures {
            0
        } else {
            self.quiet_plies + 1
        };
        next.move_number += u32::from(!self.white_to_move);
        next.white_to_move = !self.white_to_move;
        next
    }

    /// The passed-over square, if some legal move captures there.
    #[must_use]
    pub fn legal_en_passant(&self) -> Option<Place> {
        self.legal_moves()
            .iter()
            .find(|m| m.special == Special::EnPassant)
            .map(|m| m.to)
    }

    /// Counts leaves at `depth` by brute force.
    #[must_use]
    pub fn perft(&self, depth: u32) -> u64 {
        if depth == 0 {
            return 1;
        }
        self.legal_moves()
            .iter()
            .map(|m| self.play(m).perft(depth - 1))
            .sum()
    }
}
