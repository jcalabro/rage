//! Makes openings: unbalanced ones to test with, and a book to play from.

use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use rage_core::{KeyHistory, MoveList, Position};
use rage_lab::Random;
use rage_search::Evaluator;
use rage_tb::BookMove;

use crate::analyst::Analyst;

/// How far from equal an opening should be, for the better side.
#[derive(Debug, Clone, Copy)]
pub struct Reach {
    pub low: i32,
    pub high: i32,
    pub plies: u64,
    pub nodes: u64,
}

/// Plays random moves from the start position and returns where they lead, if the search finds
/// that one side is better by as much as wanted, and that taking something does not change it.
pub fn random_line<E: Evaluator>(
    analyst: &mut Analyst<'_, E>,
    reach: &Reach,
    random: &mut Random,
) -> Option<Position> {
    let mut position = Position::start();
    let keys = KeyHistory::new();
    // Either side may be to move.
    for _ in 0..reach.plies + random.below(2) {
        let moves = MoveList::legal(&position);
        let nth = usize::try_from(random.below(moves.len() as u64)).ok()?;
        position = position.play(*moves.as_slice().get(nth)?);
    }
    if position.in_check() {
        return None;
    }
    let moves = MoveList::legal(&position);
    if moves.is_empty() {
        return None;
    }
    // Most lines blunder something, which a glance shows.
    if analyst.judge(&position).abs() > 3 * reach.high {
        return None;
    }
    analyst.forget();
    for part in [16, 1] {
        let found = analyst.think(&position, &keys, &moves, reach.nodes / part);
        let score = found.score.abs();
        // The first look is allowed to be a bit off.
        let slack = if part > 1 { reach.high / 2 } else { 0 };
        if score < reach.low - slack || score > reach.high + slack {
            return None;
        }
        if position.captured(found.best).is_some() {
            return None;
        }
    }
    Some(position)
}

/// Grows a book: searches every position of a level, keeps its good moves, and so finds the
/// positions of the next level. Threads share one of these.
#[derive(Debug)]
pub struct Grower<'a> {
    pub level: &'a [Position],
    /// The next position nobody works on.
    pub next: AtomicUsize,
    /// How many moves were found.
    pub found: AtomicU32,
    /// How many moves to look at in each position, and how much worse than the best they may be.
    pub width: usize,
    pub margin: i32,
    pub nodes: u64,
}

impl Grower<'_> {
    /// Searches positions until none are left, handing over each good move and the number of the
    /// position it was found in.
    pub fn work<E: Evaluator, F: FnMut(BookMove, usize)>(
        &self,
        analyst: &mut Analyst<'_, E>,
        mut keep: F,
    ) {
        let keys = KeyHistory::new();
        loop {
            let nth = self.next.fetch_add(1, Ordering::Relaxed);
            let Some(position) = self.level.get(nth) else {
                return;
            };
            let moves = MoveList::legal(position);
            if moves.is_empty() {
                continue;
            }
            analyst.forget();
            let mut best = None;
            let nodes = self.nodes;
            let _ = analyst.rank(position, &keys, &moves, nodes, self.width, |_, line| {
                let top = *best.get_or_insert(line.score);
                let behind = top - line.score;
                let Some(m) = line.moves.first() else { return };
                if behind > self.margin {
                    return;
                }
                let _ = self.found.fetch_add(1, Ordering::Relaxed);
                // The best moves are played most, those at the margin rarely.
                let weight = 1 + 100 * (self.margin - behind) / self.margin.max(1);
                keep(
                    BookMove {
                        key: position.key(),
                        best: *m,
                        weight: u16::try_from(weight).unwrap_or(1),
                        score: i16::try_from(line.score).unwrap_or(0),
                        depth: u8::try_from(line.depth).unwrap_or(u8::MAX),
                    },
                    nth,
                );
            });
        }
    }
}
