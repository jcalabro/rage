use crate::{Bitboard, Kind, Move, MoveKind, MoveList, Position, Square, Text};

impl Position {
    /// Writes a legal move in standard algebraic notation, such as `Nbd7`, `exd6` or `O-O+`.
    #[must_use]
    pub fn san(&self, m: Move) -> Text<8> {
        let mut text = Text::new();
        let kind = self
            .piece_on(m.from())
            .map_or(Kind::Pawn, crate::Piece::kind);
        if m.kind() == MoveKind::Castle {
            let name: &[u8] = if m.to().file() > m.from().file() {
                b"O-O"
            } else {
                b"O-O-O"
            };
            for b in name {
                text.push(*b);
            }
        } else {
            let captures = self.captured(m).is_some();
            if kind == Kind::Pawn {
                if captures {
                    text.push(b'a' + m.from().file());
                }
            } else {
                text.push(kind.letter().to_ascii_uppercase());
                self.disambiguate(m, kind, &mut text);
            }
            if captures {
                text.push(b'x');
            }
            text.push(b'a' + m.to().file());
            text.push(b'1' + m.to().rank());
            if let Some(promoted) = m.promotion() {
                text.push(b'=');
                text.push(promoted.letter().to_ascii_uppercase());
            }
        }
        let next = self.play(m);
        if next.in_check() {
            let mate = MoveList::legal(&next).is_empty();
            text.push(if mate { b'#' } else { b'+' });
        }
        text
    }

    /// Adds the file, the rank or both when another piece of the same kind could make the move.
    fn disambiguate(&self, m: Move, kind: Kind, text: &mut Text<8>) {
        let mut rivals = Bitboard::EMPTY;
        for other in MoveList::legal(self).as_slice() {
            let same = other.to() == m.to()
                && other.kind() != MoveKind::Castle
                && self.piece_on(other.from()).map(crate::Piece::kind) == Some(kind);
            if same && other.from() != m.from() {
                rivals |= other.from().bit();
            }
        }
        if rivals.is_empty() {
            return;
        }
        let from = m.from();
        let file_shared = (rivals & Bitboard::file(from.file())).is_some();
        let rank_shared = (rivals & Bitboard::rank(from.rank())).is_some();
        if !file_shared || rank_shared {
            text.push(b'a' + from.file());
        }
        if file_shared {
            text.push(b'1' + from.rank());
        }
    }

    /// Reads a move in algebraic notation. Check marks, annotations, `x` and `=` are optional.
    /// Returns nothing if no legal move fits, or more than one.
    #[must_use]
    pub fn parse_san(&self, text: &[u8]) -> Option<Move> {
        let end = text
            .iter()
            .rposition(|b| !matches!(b, b'+' | b'#' | b'!' | b'?'))?;
        let text = text.get(..=end)?;
        if matches!(text, b"O-O" | b"0-0" | b"O-O-O" | b"0-0-0") {
            return self.parse_uci(text);
        }
        let (kind, rest) = match text {
            [first @ (b'N' | b'B' | b'R' | b'Q' | b'K'), rest @ ..] => {
                (Kind::from_letter(*first)?, rest)
            }
            _ => (Kind::Pawn, text),
        };
        let (rest, promotion) = match rest {
            [rest @ .., b'=', letter] | [rest @ .., letter @ (b'N' | b'B' | b'R' | b'Q')] => {
                (rest, Some(Kind::from_letter(*letter)?))
            }
            _ => (rest, None),
        };
        let (hint, target) = rest.split_at_checked(rest.len().checked_sub(2)?)?;
        let to = Square::parse(target)?;
        let hint = hint.strip_suffix(b"x").unwrap_or(hint);
        let from_mask = match hint {
            [] => Bitboard::ALL,
            [file @ b'a'..=b'h'] => Bitboard::file(file - b'a'),
            [rank @ b'1'..=b'8'] => Bitboard::rank(rank - b'1'),
            _ => Square::parse(hint)?.bit(),
        };
        let legal = MoveList::legal(self);
        let mut fitting = legal.as_slice().iter().copied().filter(|m| {
            m.to() == to
                && m.kind() != MoveKind::Castle
                && m.promotion() == promotion
                && from_mask.has(m.from())
                && self.piece_on(m.from()).map(crate::Piece::kind) == Some(kind)
        });
        let found = fitting.next()?;
        fitting.next().is_none().then_some(found)
    }
}
