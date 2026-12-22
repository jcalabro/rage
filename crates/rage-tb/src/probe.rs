use rage_core::{Kind, Move, MoveKind, MoveList, Position};

use crate::material::Material;
use crate::pairs::Reader;
use crate::table::{Contents, Found, Table};

/// Where the table files are.
pub trait Files {
    /// Fills `to` with the bytes at an offset of the file with this material and contents.
    /// Returns false if that is not possible.
    fn read(&self, table: usize, contents: Contents, offset: u64, to: &mut [u8]) -> bool;
}

/// The result of perfect play for the side to move, by the rules with the 50-move draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    Loss = -2,
    /// Lost without the 50-move rule, but a draw with it.
    SavedLoss = -1,
    Draw = 0,
    /// Won without the 50-move rule, but a draw with it.
    SpoiltWin = 1,
    Win = 2,
}

const LOSS: i32 = -2;
const WIN: i32 = 2;

impl Verdict {
    const fn new(value: i32) -> Self {
        match value {
            ..=-2 => Self::Loss,
            -1 => Self::SavedLoss,
            0 => Self::Draw,
            1 => Self::SpoiltWin,
            2.. => Self::Win,
        }
    }
}

/// All tables that were found.
#[derive(Debug, Clone, Copy)]
pub struct Tables<'a, F> {
    pub files: F,
    /// Sorted by the key of the material. Tables that could not be read are `None`.
    pub results: &'a [(u64, Option<Table<'a>>)],
    pub distances: &'a [(u64, Option<Table<'a>>)],
    /// The most men any table has.
    pub men: usize,
}

struct At<'f, F> {
    files: &'f F,
    table: usize,
    contents: Contents,
}

impl<F: Files> Reader for At<'_, F> {
    #[inline]
    fn read(&self, offset: u64, to: &mut [u8]) -> bool {
        self.files.read(self.table, self.contents, offset, to)
    }
}

/// The distance if the next move captures or moves a pawn.
const fn at_once(verdict: i32) -> i32 {
    match verdict {
        2 => 1,
        1 => 101,
        -1 => -101,
        -2 => -1,
        _ => 0,
    }
}

fn is_en_passant(m: Move) -> bool {
    m.kind() == MoveKind::EnPassant
}

impl<F: Files> Tables<'_, F> {
    /// The result of perfect play from a position. Nothing if there is no table for it, or if
    /// somebody may still castle, which the tables do not know about.
    pub fn verdict(&self, position: &Position) -> Option<Verdict> {
        self.resolve(position).map(|(value, _)| Verdict::new(value))
    }

    /// The number of plies to the next capture or pawn move on the way to the result, negative
    /// if the side to move loses, zero if the position is drawn. More than 100 means that the
    /// 50-move rule comes first. It can be one too small.
    pub fn distance(&self, position: &Position) -> Option<i32> {
        let (value, at_once_best) = self.resolve(position)?;
        if value == 0 {
            return Some(0);
        }
        if at_once_best {
            return Some(at_once(value));
        }
        let moves = MoveList::legal(position);
        let pawn_move = |m: Move| position.pieces(position.turn(), Kind::Pawn).has(m.from());
        if value > 0 {
            for m in moves.as_slice() {
                if pawn_move(*m) && position.captured(*m).is_none() {
                    let (reply, _) = self.resolve(&position.play(*m))?;
                    if -reply == value {
                        return Some(at_once(value));
                    }
                }
            }
        }
        match self.look_up(position, Contents::Distances, value)? {
            Found::Number(plies) => Some(at_once(value) + if value > 0 { plies } else { -plies }),
            Found::OtherSide => self.distance_by_moves(position, &moves, value, pawn_move),
        }
    }

    /// The distance for the side that the table leaves out, from the positions after its moves.
    fn distance_by_moves(
        &self,
        position: &Position,
        moves: &MoveList,
        value: i32,
        pawn_move: impl Fn(Move) -> bool,
    ) -> Option<i32> {
        // A lost position gets worse with every capture or pawn move, which ends the count.
        let mut best = (value < 0).then(|| at_once(value));
        for m in moves.as_slice() {
            if pawn_move(*m) || position.captured(*m).is_some() {
                continue;
            }
            let after = position.play(*m);
            let distance = -self.distance(&after)?;
            let mated = after.in_check() && MoveList::legal(&after).is_empty();
            if distance == 1 && mated {
                best = Some(1);
            } else if value > 0 {
                if distance > 0 && best.is_none_or(|b| distance + 1 < b) {
                    best = Some(distance + 1);
                }
            } else if best.is_none_or(|b| distance - 1 < b) {
                best = Some(distance - 1);
            }
        }
        best
    }

    fn look_up(&self, position: &Position, contents: Contents, value: i32) -> Option<Found> {
        let material = Material::of(position);
        let tables = match contents {
            Contents::Results => self.results,
            Contents::Distances => self.distances,
        };
        let find = |key: u64| tables.binary_search_by_key(&key, |(k, _)| *k).ok();
        let table = find(material.key()).or_else(|| find(material.swapped().key()))?;
        let reader = At {
            files: &self.files,
            table,
            contents,
        };
        tables
            .get(table)?
            .1
            .as_ref()?
            .find(&reader, contents, position, value)
    }

    /// The stored result. It is only right if no capture is better.
    fn stored(&self, position: &Position) -> Option<i32> {
        if position.occupied().len() == 2 {
            return Some(0);
        }
        match self.look_up(position, Contents::Results, 0)? {
            Found::Number(value) => Some(value),
            Found::OtherSide => None,
        }
    }

    /// The result, trying captures first: where one of them is best, the table may hold
    /// anything that made it smaller.
    fn with_captures(&self, position: &Position, mut alpha: i32, beta: i32) -> Option<i32> {
        for m in MoveList::legal(position).as_slice() {
            if position.captured(*m).is_none() {
                continue;
            }
            let value = -self.with_captures(&position.play(*m), -beta, -alpha)?;
            if value >= beta {
                return Some(value);
            }
            alpha = alpha.max(value);
        }
        Some(alpha.max(self.stored(position)?))
    }

    /// The result, and whether a capture or nothing but an en passant capture achieves it.
    fn resolve(&self, position: &Position) -> Option<(i32, bool)> {
        let men = usize::try_from(position.occupied().len()).ok()?;
        let castling = rage_core::Color::ALL
            .iter()
            .any(|c| position.castling().any(*c));
        if men > self.men || castling {
            return None;
        }
        let moves = MoveList::legal(position);
        let (mut best, mut best_passing) = (LOSS - 1, LOSS - 1);
        for m in moves.as_slice() {
            if position.captured(*m).is_none() {
                continue;
            }
            let value = -self.with_captures(&position.play(*m), -WIN, -best.max(LOSS - 1))?;
            if value == WIN {
                return Some((WIN, true));
            }
            // The table does not know about en passant, so those captures are kept apart.
            if is_en_passant(*m) {
                best_passing = best_passing.max(value);
            } else {
                best = best.max(value);
            }
        }
        let stored = self.stored(position)?;
        if best_passing > best {
            if best_passing > stored {
                return Some((best_passing, true));
            }
            best = best_passing;
        }
        if best >= stored {
            return Some((best, best > 0));
        }
        // To the table a position whose only moves are en passant captures is stalemate.
        let only_passing = best_passing >= LOSS
            && stored == 0
            && !position.in_check()
            && moves.as_slice().iter().all(|m| is_en_passant(*m));
        if only_passing {
            return Some((best_passing, true));
        }
        Some((stored, false))
    }

    /// Ranks the moves of a position with a table by how well they keep the result: the best
    /// ones have the highest number. A winning move that makes progress before the 50-move rule
    /// strikes gets 1000, a move that loses at once -1000.
    ///
    /// `repeated` says that a position has occurred twice since the last capture or pawn move,
    /// so the side that wins has to be in a hurry.
    pub fn rank(&self, position: &Position, repeated: bool, m: Move) -> Option<i32> {
        let after = position.play(m);
        let used = i32::try_from(position.halfmoves()).ok()?;
        let distance = if after.halfmoves() == 0 {
            at_once(-self.resolve(&after)?.0)
        } else {
            let distance = -self.distance(&after)?;
            distance + distance.signum()
        };
        let mated = after.in_check() && MoveList::legal(&after).is_empty();
        let distance = if distance == 2 && mated { 1 } else { distance };
        Some(match distance {
            1.. if distance + used <= 99 && !repeated => 1000,
            1.. => 1000 - (distance + used),
            0 => 0,
            // As long as there is hope for the 50-move rule, the longest resistance is best.
            _ if used - 2 * distance < 100 => -1000,
            _ => used - distance - 1000,
        })
    }
}
