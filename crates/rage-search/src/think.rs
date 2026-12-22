use rage_core::{KeyHistory, Move, MoveList, MoveSink as _, Position, Table};

use crate::evaluator::Evaluator;
use crate::histories::Histories;
use crate::params as p;
use crate::picker::{MOVE_STACK, MoveStack, Scored};
use crate::score::{DEEPEST, DRAW, INFINITE, NO_SCORE, TABLEBASE_WIN, is_decisive, mate_distance};
use crate::search::{Frame, Line, Search};
use crate::shared::{Host, Proof, Report, Shared};
use crate::table::Bound;

/// Where a search starts.
#[derive(Debug, Clone, Copy)]
pub struct Root<'a> {
    pub position: &'a Position,
    /// The positions that came before, to spot repetitions.
    pub keys: &'a KeyHistory,
    /// The moves to consider; all legal ones unless the user asked for fewer.
    pub moves: &'a MoveList,
}

/// What one thread found.
#[derive(Debug, Clone, Copy)]
pub struct Outcome {
    pub best: Move,
    pub ponder: Move,
    pub score: i32,
    pub depth: i32,
    pub nodes: u64,
}

impl Outcome {
    pub const NOTHING: Self = Self {
        best: Move::NONE,
        ponder: Move::NONE,
        score: 0,
        depth: 0,
        nodes: 0,
    };
}

/// A move at the root and what is known about it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RootMove {
    pub m: Move,
    pub score: i32,
    pub bound: Bound,
    pub selective_depth: usize,
    pub nodes: u64,
    pub line: Line,
}

/// One thread's state. It is large, lives as long as the thread, and carries what was learned
/// from one move of the game to the next.
#[derive(Debug)]
pub struct Worker<'a, E> {
    pub(crate) eval: E,
    pub(crate) histories: Histories<'a>,
    pub(crate) keys: KeyHistory,
    pub(crate) frames: Table<usize, Frame, 256>,
    pub(crate) lines: Table<usize, Line, 256>,
    pub(crate) moves: MoveStack,
    /// Where each ply's part of the move stack begins.
    pub(crate) bases: Table<usize, usize, 256>,
    pub(crate) roots: [RootMove; 256],
    pub(crate) root_count: usize,
}

impl<'a, E: Evaluator> Worker<'a, E> {
    /// Builds the state by value, more than a megabyte of it; call this on a large stack.
    #[must_use]
    #[expect(
        clippy::large_stack_arrays,
        reason = "happens once per thread at startup"
    )]
    #[expect(
        clippy::large_stack_frames,
        reason = "happens once per thread at startup"
    )]
    pub const fn new(eval: E, histories: Histories<'a>) -> Self {
        Self {
            eval,
            histories,
            keys: KeyHistory::new(),
            frames: Table::new([Frame::EMPTY; 256]),
            lines: Table::new([Line::EMPTY; 256]),
            moves: Table::new(
                [Scored {
                    m: Move::NONE,
                    score: 0,
                }; MOVE_STACK],
            ),
            bases: Table::new([0; 256]),
            roots: [RootMove {
                m: Move::NONE,
                score: -INFINITE,
                bound: Bound::None,
                selective_depth: 0,
                nodes: 0,
                line: Line::EMPTY,
            }; 256],
            root_count: 0,
        }
    }

    /// The value of a position without any search.
    pub fn judge(&mut self, position: &Position) -> i32 {
        self.eval.refresh(position);
        self.eval.evaluate(position)
    }

    /// Forgets everything, for a new game.
    pub fn clear(&mut self) {
        self.histories.clear();
    }

    /// One of the best lines of the search that ran last, by rank from zero.
    pub fn line<H: Host>(
        &self,
        shared: &Shared<'_, H>,
        depth: i32,
        rank: usize,
    ) -> Option<Report<'_>> {
        let count = self.root_count.min(shared.lines.max(1));
        let root = self.roots.get(..count)?.get(rank)?;
        let (at_least, at_most) = Report::bounds(root.bound);
        // The search need not see what the tables have proven.
        let score = match shared.proof {
            Some(Proof::Win) => root.score.max(TABLEBASE_WIN - DEEPEST),
            Some(Proof::Loss) => root.score.min(DEEPEST - TABLEBASE_WIN),
            Some(Proof::Draw) => DRAW,
            None => root.score,
        };
        Some(Report {
            depth,
            selective_depth: root.selective_depth,
            line: rank,
            score,
            at_least,
            at_most,
            nodes: shared.nodes(),
            nanos: shared.host.nanos(),
            hash_full: shared.table.fullness(),
            tablebase_hits: shared.hits(),
            moves: root.line.as_slice(),
        })
    }

    /// Searches until a limit is reached or the search is stopped. Thread zero keeps the clock
    /// and reports progress; the others help by filling the shared hash table.
    pub fn think<H: Host>(
        &mut self,
        shared: &Shared<'_, H>,
        root: &Root<'_>,
        id: usize,
    ) -> Outcome {
        self.keys = *root.keys;
        self.eval.refresh(root.position);
        self.root_count = 0;
        for (slot, m) in self.roots.iter_mut().zip(root.moves.as_slice()) {
            *slot = RootMove {
                m: *m,
                score: -INFINITE,
                bound: Bound::None,
                selective_depth: 0,
                nodes: 0,
                line: Line::EMPTY,
            };
            self.root_count += 1;
        }
        let first = root.moves.as_slice().first().copied().unwrap_or(Move::NONE);
        let mut outcome = Outcome {
            best: first,
            ponder: Move::NONE,
            score: 0,
            depth: 0,
            nodes: 0,
        };
        if self.root_count == 0 {
            return outcome;
        }
        if id == 0 {
            shared.answer.publish(first, Move::NONE);
        }
        let mut search = Search::new(self, shared, id);
        search.deepen(root.position, &mut outcome);
        outcome.nodes = search.finish();
        outcome
    }
}

/// Picks which thread's outcome to play: moves collect votes weighted by how deep and how well
/// their thread rates them, unless someone has found a forced win or loss.
#[must_use]
pub fn vote(outcomes: &[Outcome]) -> usize {
    let lowest = outcomes.iter().map(|o| o.score).min().unwrap_or(0);
    let weight = |o: &Outcome| i64::from(o.score - lowest + 14) * i64::from(o.depth);
    let votes = |m: Move| {
        outcomes
            .iter()
            .filter(|o| o.best == m)
            .map(weight)
            .sum::<i64>()
    };
    let mut chosen = 0;
    let mut best: Option<&Outcome> = None;
    for (at, o) in outcomes.iter().enumerate() {
        let better = best.is_none_or(|b| {
            if is_decisive(o.score) || is_decisive(b.score) {
                o.score > b.score
            } else {
                (votes(o.best), weight(o)) > (votes(b.best), weight(b))
            }
        });
        if better && o.best.is_some() {
            chosen = at;
            best = Some(o);
        }
    }
    chosen
}

impl<E: Evaluator, H: Host> Search<'_, '_, '_, E, H> {
    /// Searches deeper and deeper until something says stop.
    fn deepen(&mut self, position: &Position, outcome: &mut Outcome) {
        let limits = self.shared.limits;
        let lines = self.shared.lines.clamp(1, self.worker.root_count);
        let mut settled = 0;
        let mut average = NO_SCORE;
        let mut depth = 1;
        while depth <= limits.depth.min(DEEPEST - 1) {
            for line in 0..lines {
                self.first_root = line;
                self.selective_depth = 0;
                self.aspire(position, depth);
                self.sort_roots(line);
                if self.halted {
                    break;
                }
                if self.id == 0 {
                    self.report(depth, line);
                }
            }
            let Some(top) = self.worker.roots.first().copied() else {
                return;
            };
            // A move that finished with a real score is worth having even if time ran out.
            if top.score != -INFINITE {
                if self.halted && top.m != outcome.best && self.id == 0 {
                    self.report(depth, 0);
                }
                settled = if top.m == outcome.best {
                    settled + 1
                } else {
                    0
                };
                outcome.best = top.m;
                outcome.ponder = top.line.second();
                if !self.halted {
                    outcome.score = top.score;
                    outcome.depth = depth;
                }
                if self.id == 0 {
                    self.shared.answer.publish(outcome.best, outcome.ponder);
                }
            }
            if self.halted || self.shared.stopped() {
                return;
            }
            if self.id == 0 && self.may_stop(&top, settled, average) {
                return;
            }
            average = if average == NO_SCORE {
                top.score
            } else {
                i32::midpoint(average, top.score)
            };
            depth += 1;
        }
        // With no depth left the main thread still has to wait for permission to answer, which
        // is the caller's business.
    }

    /// Whether another iteration is pointless or unaffordable.
    fn may_stop(&self, top: &RootMove, settled: i32, average: i32) -> bool {
        let limits = &self.shared.limits;
        if let (Some(wanted), Some(found)) = (limits.mate, mate_distance(top.score))
            && found > 0
            && found <= wanted
        {
            return true;
        }
        if self
            .shared
            .pondering
            .load(carbyne_sys::sync::atomic::Ordering::Relaxed)
        {
            return false;
        }
        let clock = limits.clock;
        if clock.soft == u64::MAX {
            return false;
        }
        let mut soft = clock.soft;
        if clock.flexible {
            // Only one legal move: nothing to think about.
            if self.worker.root_count == 1 {
                return true;
            }
            if p::use_soft_time() != 0 {
                let mut scale =
                    1000 + i64::from(p::time_stability()) * (3 - i64::from(settled.min(8)));
                // Effort: how much of the search went into the move we would play.
                let share = top.nodes.saturating_mul(1000) / self.nodes.max(1);
                let share = i64::try_from(share).unwrap_or(1000);
                scale = scale * (i64::from(p::time_effort()) - share) / 1000 * 14 / 10;
                // A falling score is worth a longer look.
                let falling = if average == NO_SCORE {
                    0
                } else {
                    i64::from((average - top.score).clamp(-20, 60))
                };
                scale = scale * (1000 + 10 * falling) / 1000;
                let scale = scale.clamp(250, 3000).unsigned_abs();
                soft = (soft / 1000).saturating_mul(scale);
            }
        }
        self.shared.host.nanos() >= soft
    }

    /// Searches the root with a window around the last score, widening it until the score fits.
    fn aspire(&mut self, position: &Position, depth: i32) {
        let last = self
            .worker
            .roots
            .get(self.first_root)
            .map_or(-INFINITE, |r| r.score);
        let (mut alpha, mut beta) = (-INFINITE, INFINITE);
        let mut window = p::aspiration_window();
        if p::use_aspiration() != 0 && depth >= 5 && last != -INFINITE && !is_decisive(last) {
            alpha = (last - window).max(-INFINITE);
            beta = (last + window).min(INFINITE);
        }
        let mut lowered = 0;
        loop {
            let score =
                self.node::<true>(position, alpha, beta, (depth - lowered).max(1), 0, false);
            if self.halted {
                return;
            }
            self.sort_roots(self.first_root);
            if score <= alpha && alpha > -INFINITE {
                beta = i32::midpoint(alpha, beta);
                alpha = (score - window).max(-INFINITE);
                lowered = 0;
            } else if score >= beta && beta < INFINITE {
                beta = (score + window).min(INFINITE);
                lowered = (lowered + 1).min(3);
            } else {
                return;
            }
            window += window * p::aspiration_grow() / 100;
            if window > 600 {
                alpha = -INFINITE;
                beta = INFINITE;
            }
        }
    }

    /// Orders the root moves from `first` on by score, keeping equals in place.
    fn sort_roots(&mut self, first: usize) {
        let end = self.worker.root_count;
        let roots = self.worker.roots.get_mut(first..end).unwrap_or_default();
        for at in 1..roots.len() {
            let mut back = at;
            while back > 0
                && roots.get(back).map(|r| r.score) > roots.get(back - 1).map(|r| r.score)
            {
                roots.swap(back, back - 1);
                back -= 1;
            }
        }
    }

    fn report(&self, depth: i32, line: usize) {
        self.flush();
        if let Some(report) = self.worker.line(self.shared, depth, line) {
            self.shared.host.report(&report);
        }
    }
}

/// Collects the moves of a `searchmoves` list that are legal; every legal move if none are.
#[must_use]
pub fn restrict(position: &Position, wanted: &[Move]) -> MoveList {
    let legal = MoveList::legal(position);
    let mut chosen = MoveList::new();
    for m in legal.as_slice().iter().filter(|m| wanted.contains(m)) {
        chosen.push(*m);
    }
    if chosen.is_empty() { legal } else { chosen }
}
