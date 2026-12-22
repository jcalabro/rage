//! Random positions with few pieces and what our tables say about them, for comparison with
//! another program that reads the same tables.

use core::fmt::Write as _;

use rage_core::{Position, Text};
use rage_tb::{Files, Material, Tables};

use crate::random::Random;

/// Puts the pieces of a table on random squares.
///
/// The result is often not legal; then there is none. If it could have come from a double step
/// of a pawn, it often says so.
#[must_use]
pub fn random_ending(material: Material, random: &mut Random) -> Option<Position> {
    let mut board = [None::<u8>; 64];
    let mut white = true;
    // The table's first side may play either colour.
    let swap = random.below(2) == 1;
    let whites_turn = random.below(2) == 1;
    // En passant is rare among random positions, so put two pawns where it may be possible.
    let first_moves = whites_turn != swap;
    let beside = (random.below(2) == 1).then(|| {
        let rank = if first_moves { 32 } else { 24 };
        let file = random.below(7);
        let right = random.below(2);
        [rank + file + right, rank + file + 1 - right]
    });
    let name = material.name();
    let pawns = |side: &[u8]| side.contains(&b'P');
    let mut sides = name.as_bytes().split(|b| *b == b'v');
    let both = sides.next().is_some_and(pawns) && sides.next().is_some_and(pawns);
    let mut beside = beside.filter(|_| both).map(|places| places.map(Some));
    for letter in name.as_bytes() {
        if *letter == b'v' {
            white = false;
            continue;
        }
        let pawn = *letter == b'P';
        let (low, count) = if pawn { (8, 48) } else { (0, 64) };
        let place = low + random.below(count);
        let arranged = beside
            .as_mut()
            .filter(|_| pawn)
            .and_then(|places| places.get_mut(usize::from(!white))?.take());
        let place = usize::try_from(arranged.unwrap_or(place)).ok()?;
        let square = board.get_mut(place)?;
        if square.is_some() {
            return None;
        }
        *square = Some(if white {
            *letter
        } else {
            letter.to_ascii_lowercase()
        });
    }
    let at = |file: usize, rank: usize| {
        let rank = if swap { 7 - rank } else { rank };
        let letter = board.get(rank * 8 + file).copied().flatten()?;
        Some(if swap { letter ^ 0x20 } else { letter })
    };
    // Every pawn that may just have made a double step.
    let (rank, behind, before, theirs) = if whites_turn {
        (4, 5, 6, b'p')
    } else {
        (3, 2, 1, b'P')
    };
    let stepped = |file: &usize| {
        at(*file, rank) == Some(theirs)
            && at(*file, behind).is_none()
            && at(*file, before).is_none()
    };
    let passing = (0..8)
        .filter(stepped)
        .nth(usize::try_from(random.below(2)).ok()?);

    let mut fen = Text::<100>::new();
    for rank in (0..8).rev() {
        for file in 0..8 {
            fen.push(at(file, rank).unwrap_or(b'1'));
        }
        if rank > 0 {
            fen.push(b'/');
        }
    }
    let turn = if whites_turn { 'w' } else { 'b' };
    write!(fen, " {turn} - ").ok()?;
    match passing {
        Some(file) => {
            fen.push(b"abcdefgh".get(file).copied()?);
            fen.push(if whites_turn { b'6' } else { b'3' });
        }
        None => fen.push(b'-'),
    }
    write!(fen, " 0 1").ok()?;
    Position::from_fen(fen.as_bytes()).ok()
}

/// Describes a position the way the comparison expects it: the position, the result from -2 to
/// 2, and the distance; or just the position and `none` if a table that is needed is missing.
pub fn describe_ending<F: Files>(tables: &Tables<'_, F>, position: &Position) -> Option<Text<160>> {
    let mut line = Text::new();
    let fen = position.fen();
    match (tables.verdict(position), tables.distance(position)) {
        (Some(result), Some(distance)) => writeln!(line, "{fen};{};{distance}", result as i32),
        (_, None) | (None, _) => writeln!(line, "{fen};none"),
    }
    .ok()?;
    Some(line)
}
