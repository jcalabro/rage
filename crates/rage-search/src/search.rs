use carbyne_sys::sync::atomic::Ordering;
use rage_core::{Bitboard, Move, MoveList, Position, Table};

use rage_nnue::MoveDelta;

use crate::evaluator::Evaluator;
use crate::histories::{LIMIT, piece_to};
use crate::params as p;
use crate::picker::{Picker, QuietContext};
use crate::score::{
    DRAW, INFINITE, MAX_EVAL, MAX_PLY, NO_SCORE, TABLEBASE_WIN, from_table, is_decisive, is_loss,
    is_win, mated_at,
};
use crate::shared::{Host, Proof, Shared};
use crate::table::{Bound, Entry};
use crate::think::Worker;

/// How many nodes pass between looks at the clock.
const POLL: u64 = 1024;
/// Frames before the root, so that looking back a few plies is always possible.
const BEFORE: usize = 8;
/// Quiet and noisy moves remembered per node, to mark down when another move cuts.
const TRIED: usize = 32;

/// What one ply of the current line knows.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    /// The corrected static evaluation, or `NO_SCORE` in check.
    pub eval: i32,
    /// The move being searched, as a piece-to code; zero after a pass.
    pub moved: usize,
    pub passed: bool,
    /// The move left out while testing whether it is the only good one.
    pub excluded: Move,
}

impl Frame {
    pub(crate) const EMPTY: Self = Self {
        eval: NO_SCORE,
        moved: 0,
        passed: false,
        excluded: Move::NONE,
    };
}

/// A sequence of best moves.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Line {
    moves: [Move; MAX_PLY],
    len: usize,
}

impl Line {
    pub(crate) const EMPTY: Self = Self {
        moves: [Move::NONE; MAX_PLY],
        len: 0,
    };

    pub(crate) fn as_slice(&self) -> &[Move] {
        self.moves.get(..self.len).unwrap_or_default()
    }

    pub(crate) const fn second(&self) -> Move {
        if self.len > 1 {
            self.moves[1]
        } else {
            Move::NONE
        }
    }

    /// Becomes `first` followed by `rest`.
    fn set(&mut self, first: Move, rest: &Self) {
        let len = (rest.len + 1).min(MAX_PLY);
        for (at, slot) in self.moves.iter_mut().take(len).enumerate() {
            *slot = at.checked_sub(1).map_or(first, |before| {
                rest.moves.get(before).copied().unwrap_or_default()
            });
        }
        self.len = len;
    }
}

/// Natural logarithms in 1024ths, for the reduction formula.
static LOG: Table<usize, i32, 256> = Table::new(logarithms());

#[expect(clippy::indexing_slicing, reason = "evaluated at compile time")]
#[expect(clippy::cast_possible_truncation, reason = "below 8192")]
const fn logarithms() -> [i32; 256] {
    let mut table = [0; 256];
    let mut n = 1;
    while n < 256 {
        // The base-two logarithm, one binary digit at a time, by repeated squaring.
        let mut x = (n as u64) << 32;
        let whole = x.ilog2() - 32;
        x >>= whole;
        let mut log = (whole as u64) << 10;
        let mut bit = 1 << 9;
        while bit > 0 {
            x = (x >> 16) * (x >> 16);
            if x >= 2 << 32 {
                x >>= 1;
                log |= bit;
            }
            bit >>= 1;
        }
        // Times the natural logarithm of two.
        table[n] = (log * 710 / 1024) as i32;
        n += 1;
    }
    table
}

/// One thread's search in progress.
#[derive(Debug)]
pub(crate) struct Search<'s, 'w, 'm, E, H> {
    pub worker: &'w mut Worker<'m, E>,
    pub shared: &'s Shared<'s, H>,
    pub id: usize,
    pub nodes: u64,
    pub hits: u64,
    pub next_poll: u64,
    /// Set once this search must unwind; every score after that is meaningless.
    pub halted: bool,
    pub selective_depth: usize,
    /// The first root move not yet claimed by a better line.
    pub first_root: usize,
    /// No null move for this ply and beyond while one is being verified.
    pub null_from: usize,
}

impl<'s, 'w, 'm, E: Evaluator, H: Host> Search<'s, 'w, 'm, E, H> {
    pub(crate) fn new(worker: &'w mut Worker<'m, E>, shared: &'s Shared<'s, H>, id: usize) -> Self {
        for before in 0..BEFORE {
            worker.frames[before] = Frame::EMPTY;
        }
        Self {
            worker,
            shared,
            id,
            nodes: 0,
            hits: 0,
            next_poll: POLL.min(shared.limits.nodes),
            halted: false,
            selective_depth: 0,
            first_root: 0,
            null_from: 0,
        }
    }

    /// Publishes the counters and returns the number of nodes.
    pub(crate) fn finish(&self) -> u64 {
        self.flush();
        self.nodes
    }

    pub(crate) fn flush(&self) {
        if let Some(tally) = self.shared.tallies.get(self.id) {
            tally.nodes.store(self.nodes, Ordering::Relaxed);
            tally.hits.store(self.hits, Ordering::Relaxed);
        }
    }

    /// Counts a node, and every so often checks whether to go on.
    #[inline]
    fn count_node(&mut self) {
        self.nodes += 1;
        if self.nodes >= self.next_poll {
            self.poll();
        }
    }

    #[cold]
    #[inline(never)]
    fn poll(&mut self) {
        if self.halted {
            // Still unwinding: nothing after the stop counts.
            self.nodes -= 1;
            return;
        }
        self.flush();
        let limits = &self.shared.limits;
        let mut stop = self.shared.stopped();
        if self.id == 0 {
            let used = if self.shared.tallies.len() > 1 {
                self.shared.nodes()
            } else {
                self.nodes
            };
            let late = limits.clock.hard != u64::MAX
                && !self.shared.pondering.load(Ordering::Relaxed)
                && self.shared.host.nanos() >= limits.clock.hard;
            stop |= used >= limits.nodes || late;
            // Poll exactly at the node limit, so that a fixed-node search is exact.
            self.next_poll = self.nodes + POLL.min(limits.nodes.saturating_sub(used)).max(1);
        } else {
            self.next_poll = self.nodes + POLL;
        }
        if stop {
            self.halted = true;
            self.next_poll = 0;
        }
    }

    #[inline]
    fn frame(&self, ply: usize) -> &Frame {
        &self.worker.frames[ply + BEFORE]
    }

    #[inline]
    fn frame_mut(&mut self, ply: usize) -> &mut Frame {
        &mut self.worker.frames[ply + BEFORE]
    }

    /// The piece-to codes of the moves one, two and four plies earlier.
    #[inline]
    fn earlier(&self, ply: usize) -> [usize; 3] {
        let at = ply + BEFORE;
        [1, 2, 4].map(|back| self.worker.frames[at - back].moved)
    }

    /// Plays a move: turns `next`, a copy of `position`, into the position after it.
    #[inline]
    fn enter(&mut self, position: &Position, next: &mut Position, m: Move, ply: usize) {
        let moved = piece_to(position, m);
        let frame = self.frame_mut(ply);
        frame.moved = moved;
        frame.passed = false;
        let mut delta = MoveDelta::default();
        next.make(m, &mut delta);
        self.shared.table.prefetch(next.key());
        self.worker.keys.push(position);
        self.worker.eval.push(position, &delta, next);
    }

    #[inline]
    fn leave(&mut self) {
        self.worker.eval.pop();
        self.worker.keys.pop();
    }

    /// Whether the game is drawn here by rule. Stalemate and mate are found by the move loop.
    #[inline]
    fn is_draw(&self, position: &Position, ply: usize) -> bool {
        if position.halfmoves() >= 100 {
            // Mate on the hundredth ply still counts.
            return !position.in_check() || !MoveList::legal(position).is_empty();
        }
        position.is_dead() || self.worker.keys.repeats(position, ply)
    }

    /// Adjusts a raw evaluation by what the histories know, and towards a draw as the fifty-move
    /// limit comes closer.
    #[inline]
    fn refine(&self, position: &Position, raw: i32, ply: usize) -> i32 {
        let previous = self.worker.frames[ply + BEFORE - 1].moved;
        let correction = self.worker.histories.correction(position, previous);
        let clock = position.halfmoves().min(100).cast_signed();
        (raw * (200 - clock) / 200 + correction).clamp(-MAX_EVAL, MAX_EVAL)
    }

    /// Searches `depth` plies and more, and returns a score within or beyond the window.
    ///
    /// `PV` is set for nodes that may turn out to be on the best line; `cut` marks nodes that are
    /// expected to fail high.
    pub(crate) fn node<const PV: bool>(
        &mut self,
        position: &Position,
        mut alpha: i32,
        mut beta: i32,
        mut depth: i32,
        ply: usize,
        cut: bool,
    ) -> i32 {
        if depth <= 0 {
            return self.quiesce::<PV>(position, alpha, beta, ply, self.stack_base(ply), true);
        }
        self.count_node();
        if self.halted {
            return DRAW;
        }
        let is_root = ply == 0;
        if PV {
            self.worker.lines[ply].len = 0;
            self.selective_depth = self.selective_depth.max(ply + 1);
        }
        if !is_root {
            if self.is_draw(position, ply) {
                return DRAW;
            }
            if ply >= MAX_PLY - 1 {
                return if position.in_check() {
                    DRAW
                } else {
                    let raw = self.worker.eval.evaluate(position);
                    self.refine(position, raw, ply)
                };
            }
            // Even mating at once, or being mated at once, cannot reach the window.
            alpha = alpha.max(mated_at(ply));
            beta = beta.min(-mated_at(ply + 1));
            if alpha >= beta {
                return alpha;
            }
        }

        let excluded = self.frame(ply).excluded;
        let is_singular_test = excluded.is_some();
        let us = position.turn();
        let in_check = position.in_check();
        let hit = if is_singular_test {
            None
        } else {
            self.shared.table.probe(position.key(), ply)
        };
        let hash_move = match hit {
            _ if is_root => self.root_move(),
            Some(entry) if p::use_hash_move() != 0 => entry.best,
            _ => Move::NONE,
        };
        let on_pv = PV || hit.is_some_and(|e| e.on_pv);
        if !PV
            && p::use_hash_cutoffs() != 0
            && let Some(entry) = hit
            && entry.depth >= depth
            && entry.bound.settles(entry.score, beta)
            && position.halfmoves() < 90
        {
            return entry.score;
        }

        let (mut least, mut most) = (-INFINITE, INFINITE);
        if !is_root
            && !is_singular_test
            && let Some((score, bound)) = self.proven(position, depth, ply)
        {
            if !PV || bound.settles(score, beta) || (bound == Bound::Upper && score <= alpha) {
                return score;
            }
            // On the best line go on, for a shorter win or a longer defence.
            if bound == Bound::Lower {
                least = score;
                alpha = alpha.max(score);
            } else {
                most = score;
            }
        }

        // The static evaluation, and whether the side to move has been doing better lately.
        let mut raw = NO_SCORE;
        let mut eval = NO_SCORE;
        if !in_check {
            raw = match hit {
                _ if is_singular_test => NO_SCORE,
                Some(entry) if entry.eval != NO_SCORE => entry.eval,
                _ => self.worker.eval.evaluate(position),
            };
            eval = if is_singular_test {
                self.frame(ply).eval
            } else {
                self.refine(position, raw, ply)
            };
        }
        let static_eval = eval;
        self.frame_mut(ply).eval = eval;
        let improving = !in_check && {
            let two = self.worker.frames[ply + BEFORE - 2].eval;
            let four = self.worker.frames[ply + BEFORE - 4].eval;
            let before = if two == NO_SCORE { four } else { two };
            p::use_improving() != 0 && before != NO_SCORE && eval > before
        };
        // A search result is a better estimate than the evaluation, if it bounds the right way.
        if let Some(entry) = hit
            && !in_check
            && entry.score != NO_SCORE
            && !is_decisive(entry.score)
            && entry.bound.settles(entry.score, eval + 1)
        {
            eval = entry.score;
        }

        if !PV && !in_check && !is_singular_test {
            if let Some(score) = self.prune(position, alpha, beta, depth, ply, eval, improving, cut)
            {
                return score;
            }
            if let Some(score) = self.probcut(position, beta, depth, ply, static_eval, hit, cut) {
                return score;
            }
            if self.halted {
                return DRAW;
            }
        }

        // Without a move to try first, a shallower search will find one for next time.
        if p::use_internal_reduction() != 0
            && depth >= p::internal_reduction_depth()
            && !hash_move.is_some()
            && !is_singular_test
            && (PV || cut)
        {
            depth -= 1;
        }

        let score = self.try_moves::<PV>(&Node {
            position,
            alpha,
            beta,
            depth,
            ply,
            cut,
            hit,
            hash_move,
            on_pv,
            in_check,
            raw,
            static_eval,
            improving,
            excluded,
            threats: position.attacked_by(!us, position.occupied()),
        });
        score.max(least).min(most)
    }

    /// Asks the endgame tables. They count from the last capture or pawn move, so they are only
    /// right at the moment of one.
    #[inline]
    fn proven(&mut self, position: &Position, depth: i32, ply: usize) -> Option<(i32, Bound)> {
        let most = self.shared.proven_men;
        if most == 0 || position.halfmoves() != 0 {
            return None;
        }
        let men = position.occupied().len();
        if men > most || (men == most && depth < self.shared.proven_depth) {
            return None;
        }
        let proof = self.shared.host.prove(position)?;
        self.hits += 1;
        // Wins found sooner are better.
        let win = from_table(TABLEBASE_WIN, ply);
        Some(match proof {
            Proof::Win => (win, Bound::Lower),
            Proof::Loss => (-win, Bound::Upper),
            Proof::Draw => (DRAW, Bound::Exact),
        })
    }

    /// Ways to leave a node early on the strength of its evaluation.
    #[inline]
    fn prune(
        &mut self,
        position: &Position,
        alpha: i32,
        beta: i32,
        depth: i32,
        ply: usize,
        eval: i32,
        improving: bool,
        cut: bool,
    ) -> Option<i32> {
        // So far below alpha that only a capture could help: look at captures only.
        if p::use_razoring() != 0
            && depth <= p::razor_depth()
            && eval + p::razor_base() + p::razor_margin() * depth < alpha
        {
            let base = self.stack_base(ply);
            let score = self.quiesce::<false>(position, alpha, alpha + 1, ply, base, true);
            if score <= alpha && !is_decisive(score) {
                return Some(score);
            }
        }
        // So far above beta that a shallow search will not change it.
        let margin =
            p::static_cutoff_margin() * depth - p::static_cutoff_improving() * i32::from(improving);
        if p::use_static_cutoff() != 0
            && depth <= p::static_cutoff_depth()
            && eval - margin >= beta
            && !is_loss(beta)
            && !is_win(eval)
        {
            return Some(i32::midpoint(eval, beta));
        }
        // If passing still fails high, a real move will too. Not with bare pawns, where having to
        // move can be the problem.
        if p::use_null_move() != 0
            && depth >= p::null_depth()
            && eval >= beta
            && cut
            && ply >= self.null_from
            && !self.worker.frames[ply + BEFORE - 1].passed
            && position.has_pieces(position.turn())
            && !is_loss(beta)
        {
            let bonus = ((eval - beta) / p::null_eval_divisor()).min(p::null_eval_max());
            let less = p::null_base() + depth / p::null_divisor() + bonus;
            let next = position.pass();
            self.shared.table.prefetch(next.key());
            let frame = self.frame_mut(ply);
            frame.moved = 0;
            frame.passed = true;
            self.claim_stack(ply, self.stack_base(ply));
            self.worker.keys.push(position);
            self.worker
                .eval
                .push(position, &MoveDelta::default(), &next);
            let score = -self.node::<false>(&next, -beta, 1 - beta, depth - less, ply + 1, false);
            self.leave();
            if self.halted {
                return Some(DRAW);
            }
            if score >= beta {
                let score = if is_decisive(score) { beta } else { score };
                if depth < p::null_verify_depth() || self.null_from > 0 {
                    return Some(score);
                }
                let guarded = (depth - less).max(1).unsigned_abs() as usize * 3 / 4;
                self.null_from = ply + guarded;
                let check = self.node::<false>(position, beta - 1, beta, depth - less, ply, false);
                self.null_from = 0;
                if check >= beta {
                    return Some(score);
                }
            }
        }
        None
    }

    /// If a capture clearly beats beta in a shallow search, the full search would too.
    #[inline]
    fn probcut(
        &mut self,
        position: &Position,
        beta: i32,
        depth: i32,
        ply: usize,
        static_eval: i32,
        hit: Option<Entry>,
        cut: bool,
    ) -> Option<i32> {
        let raised = beta + p::probcut_margin();
        if p::use_probcut() == 0
            || depth < p::probcut_depth()
            || is_decisive(beta)
            || hit.is_some_and(|e| e.depth >= depth - 3 && e.score < raised)
        {
            return None;
        }
        let first = hit.map_or(Move::NONE, |e| e.best);
        let mut picker = Picker::new(self.stack_base(ply), first, raised - static_eval, false);
        let context = QuietContext {
            threats: Bitboard::EMPTY,
            earlier: [0; 3],
        };
        while let Some(m) = picker.next(
            &mut self.worker.moves,
            position,
            &self.worker.histories,
            &context,
        ) {
            if !position.exchange_gains(m, raised - static_eval) {
                continue;
            }
            self.claim_stack(ply, picker.end());
            let mut next = *position;
            self.enter(position, &mut next, m, ply);
            let mut score =
                -self.quiesce::<false>(&next, -raised, 1 - raised, ply + 1, picker.end(), true);
            if score >= raised {
                score = -self.node::<false>(&next, -raised, 1 - raised, depth - 4, ply + 1, !cut);
            }
            self.leave();
            if self.halted {
                return None;
            }
            if score >= raised {
                self.shared.table.store(
                    position.key(),
                    ply,
                    Entry {
                        best: m,
                        score,
                        eval: NO_SCORE,
                        depth: depth - 3,
                        bound: Bound::Lower,
                        on_pv: false,
                    },
                );
                return Some(if is_decisive(score) {
                    score
                } else {
                    score - p::probcut_margin()
                });
            }
        }
        None
    }
}

/// Everything the move loop needs to know about its node.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about the node"
)]
struct Node<'p> {
    position: &'p Position,
    alpha: i32,
    beta: i32,
    depth: i32,
    ply: usize,
    cut: bool,
    hit: Option<Entry>,
    hash_move: Move,
    on_pv: bool,
    in_check: bool,
    raw: i32,
    static_eval: i32,
    improving: bool,
    excluded: Move,
    threats: Bitboard,
}

/// The moves already searched at a node.
struct Tried {
    moves: [Move; TRIED],
    len: usize,
}

impl Tried {
    const fn new() -> Self {
        Self {
            moves: [Move::NONE; TRIED],
            len: 0,
        }
    }

    fn add(&mut self, m: Move) {
        if let Some(slot) = self.moves.get_mut(self.len) {
            *slot = m;
            self.len += 1;
        }
    }

    fn as_slice(&self) -> &[Move] {
        self.moves.get(..self.len).unwrap_or_default()
    }
}

impl<E: Evaluator, H: Host> Search<'_, '_, '_, E, H> {
    /// The move loop: tries each move, best first, and keeps the best score.
    fn try_moves<const PV: bool>(&mut self, node: &Node<'_>) -> i32 {
        let Node {
            position,
            beta,
            depth,
            ply,
            cut,
            ..
        } = *node;
        let mut alpha = node.alpha;
        let is_root = ply == 0;
        let context = QuietContext {
            threats: node.threats,
            earlier: self.earlier(ply),
        };
        let mut picker = Picker::new(self.stack_base(ply), node.hash_move, 0, true);
        let mut best = -INFINITE;
        let mut best_move = Move::NONE;
        let mut count = 0;
        let mut quiets = Tried::new();
        let mut noisies = Tried::new();
        let hash_is_noisy = node.hash_move.is_some() && position.is_noisy(node.hash_move);

        while let Some(m) = picker.next(
            &mut self.worker.moves,
            position,
            &self.worker.histories,
            &context,
        ) {
            if m == node.excluded || (is_root && !self.is_open_root(m)) {
                continue;
            }
            count += 1;
            let noisy = position.is_noisy(m);
            let history = if noisy {
                self.worker.histories.capture_score(position, m)
            } else {
                self.worker
                    .histories
                    .quiet_score(position, m, context.threats, &context.earlier)
            };
            let mut reduction = reduction(depth, count);

            if !is_root && !is_loss(best) && position.has_pieces(position.turn()) {
                let shallow = (depth - reduction / 1024).max(0);
                if !noisy && Self::skips_quiet(node, count, shallow, history, &mut picker, alpha) {
                    continue;
                }
                let margin = if noisy {
                    p::exchange_noisy_margin() * depth
                } else {
                    p::exchange_quiet_margin() * shallow * shallow
                };
                if p::use_exchange() != 0
                    && depth <= p::exchange_depth()
                    && !position.exchange_gains(m, -margin)
                {
                    continue;
                }
            }

            let extension = if m == node.hash_move && !is_root {
                match self.singular(node) {
                    Extension::By(plies) => plies,
                    Extension::Cut(score) => return score,
                }
            } else {
                0
            };
            if self.halted {
                return DRAW;
            }

            self.claim_stack(ply, picker.end());
            let nodes_before = self.nodes;
            let mut next = *position;
            self.enter(position, &mut next, m, ply);
            let full = depth - 1 + extension;
            let mut score = best;

            if p::use_reductions() != 0 && depth >= 2 && count > 1 + usize::from(is_root) {
                reduction -= p::reduction_hash_pv() * i32::from(node.on_pv);
                reduction += p::reduction_not_pv() * i32::from(!PV);
                reduction += p::reduction_cut_node() * i32::from(cut);
                reduction += p::reduction_not_improving() * i32::from(!node.improving);
                reduction -= p::reduction_check() * i32::from(next.in_check());
                reduction += p::reduction_hash_capture() * i32::from(hash_is_noisy);
                reduction -= p::reduction_noisy() * i32::from(noisy);
                reduction -= history * p::reduction_history() / LIMIT;
                let reduced = (full - reduction / 1024).clamp(1, full.max(1));
                score = -self.node::<false>(&next, -alpha - 1, -alpha, reduced, ply + 1, true);
                if score > alpha && reduced < full {
                    // Better than expected: look again, a little deeper if it is much better.
                    let deeper = i32::from(score > best + p::reduction_deeper() + 2 * full);
                    let again = full + deeper - i32::from(score < best + full);
                    if again > reduced {
                        score =
                            -self.node::<false>(&next, -alpha - 1, -alpha, again, ply + 1, !cut);
                    }
                }
            } else if !PV || count > 1 {
                score = -self.node::<false>(&next, -alpha - 1, -alpha, full, ply + 1, !cut);
            }
            if PV && (count == 1 || score > alpha) {
                score = -self.node::<true>(&next, -beta, -alpha, full, ply + 1, false);
            }
            self.leave();
            if self.halted {
                return DRAW;
            }

            if is_root {
                let spent = self.nodes - nodes_before;
                self.note_root(m, score, (alpha, beta), count == 1, spent);
            }
            if score > best {
                best = score;
                if score > alpha {
                    best_move = m;
                    if PV {
                        let rest = self.worker.lines[ply + 1];
                        self.worker.lines[ply].set(m, &rest);
                    }
                    if score >= beta {
                        break;
                    }
                    alpha = score;
                }
            }
            if m != best_move {
                if noisy { noisies.add(m) } else { quiets.add(m) }
            }
        }

        if count == 0 {
            return if node.excluded.is_some() {
                alpha
            } else if node.in_check {
                mated_at(ply)
            } else {
                DRAW
            };
        }
        if best >= beta {
            self.learn(node, best_move, &quiets, &noisies, &context.earlier);
        }
        if !node.excluded.is_some() {
            self.remember::<PV>(node, best, best_move);
        }
        best
    }

    /// Whether a quiet move can be left out because it is unlikely to matter.
    #[inline]
    fn skips_quiet(
        node: &Node<'_>,
        count: usize,
        shallow: i32,
        history: i32,
        picker: &mut Picker,
        alpha: i32,
    ) -> bool {
        let depth = node.depth;
        let limit = (p::move_count_base() + depth * depth * p::move_count_scale() / 100)
            / (2 - i32::from(node.improving));
        if p::use_move_count() != 0 && i32::try_from(count).unwrap_or(i32::MAX) > limit {
            picker.skip_quiets();
            return true;
        }
        if p::use_futility() != 0
            && shallow <= p::futility_depth()
            && !node.in_check
            && node.static_eval
                + p::futility_base()
                + p::futility_margin() * shallow
                + history / p::futility_history().max(1) / 4
                <= alpha
        {
            picker.skip_quiets();
            return true;
        }
        p::use_history_pruning() != 0
            && shallow <= p::history_pruning_depth()
            && history < -p::history_pruning_margin() * depth
    }

    /// Tests whether the hash move is the only good one, by searching the others against a
    /// lowered bar. If all fail it deserves a deeper look; if one beats beta anyway, cut.
    #[inline]
    fn singular(&mut self, node: &Node<'_>) -> Extension {
        let Some(entry) = node.hit else {
            return Extension::By(0);
        };
        let eligible = p::use_singular() != 0
            && node.depth >= p::singular_depth()
            && !node.excluded.is_some()
            && entry.depth >= node.depth - 3
            && matches!(entry.bound, Bound::Lower | Bound::Exact)
            && !is_decisive(entry.score)
            && node.ply < MAX_PLY / 2;
        if !eligible {
            return Extension::By(0);
        }
        let bar = entry.score - node.depth * p::singular_margin() / 16;
        let ply = node.ply;
        let saved = *self.frame(ply);
        self.frame_mut(ply).excluded = node.hash_move;
        let half = (node.depth - 1) / 2;
        let score = self.node::<false>(node.position, bar - 1, bar, half, ply, node.cut);
        *self.frame_mut(ply) = saved;
        if self.halted {
            return Extension::By(0);
        }
        if score < bar {
            let very = !node.on_pv && score < bar - p::singular_double_margin();
            Extension::By(1 + i32::from(very))
        } else if score >= node.beta && !is_decisive(score) {
            Extension::Cut(score)
        } else if entry.score >= node.beta {
            Extension::By(-2)
        } else if node.cut {
            Extension::By(-1)
        } else {
            Extension::By(0)
        }
    }

    /// Rewards the move that cut and marks down those tried before it.
    fn learn(
        &mut self,
        node: &Node<'_>,
        best: Move,
        quiets: &Tried,
        noisies: &Tried,
        earlier: &[usize; 3],
    ) {
        let position = node.position;
        let bonus =
            (p::history_bonus() * node.depth + p::history_bonus_base()).min(p::history_bonus_max());
        let histories = &mut self.worker.histories;
        if position.is_noisy(best) {
            histories.update_capture(position, best, bonus);
        } else {
            histories.update_quiet(position, best, node.threats, earlier, bonus);
            for m in quiets.as_slice() {
                histories.update_quiet(position, *m, node.threats, earlier, -bonus);
            }
        }
        for m in noisies.as_slice() {
            histories.update_capture(position, *m, -bonus);
        }
    }

    /// Stores the result and learns from how far the evaluation was off.
    fn remember<const PV: bool>(&mut self, node: &Node<'_>, best: i32, best_move: Move) {
        let bound = if best >= node.beta {
            Bound::Lower
        } else if PV && best > node.alpha {
            Bound::Exact
        } else {
            Bound::Upper
        };
        if node.ply > 0 || self.first_root == 0 {
            self.shared.table.store(
                node.position.key(),
                node.ply,
                Entry {
                    best: best_move,
                    score: best,
                    eval: node.raw,
                    depth: node.depth,
                    bound,
                    on_pv: node.on_pv,
                },
            );
        }
        let quiet = !best_move.is_some() || !node.position.is_noisy(best_move);
        let informative = !node.in_check
            && quiet
            && !is_decisive(best)
            && match bound {
                Bound::Lower => best > node.static_eval,
                Bound::Upper => best < node.static_eval,
                Bound::Exact | Bound::None => true,
            };
        if informative {
            let previous = self.worker.frames[node.ply + BEFORE - 1].moved;
            self.worker.histories.update_correction(
                node.position,
                previous,
                best - node.static_eval,
                node.depth,
            );
        }
    }

    /// Searches captures until the position is quiet enough to evaluate. `entered` is set when the
    /// main search calls this.
    fn quiesce<const PV: bool>(
        &mut self,
        position: &Position,
        mut alpha: i32,
        beta: i32,
        ply: usize,
        base: usize,
        entered: bool,
    ) -> i32 {
        self.count_node();
        if self.halted {
            return DRAW;
        }
        if PV {
            self.worker.lines[ply].len = 0;
            self.selective_depth = self.selective_depth.max(ply + 1);
        }
        if ply > 0 && self.is_draw(position, ply) {
            return DRAW;
        }
        let in_check = position.in_check();
        if ply >= MAX_PLY - 1 {
            return if in_check {
                DRAW
            } else {
                self.fresh_eval(position, ply)
            };
        }
        // Positions in the middle of an exchange hardly ever come up again.
        let uses_table = p::use_quiescence_hash() > i32::from(!entered);
        let hit = if uses_table {
            self.shared.table.probe(position.key(), ply)
        } else {
            None
        };
        if !PV
            && let Some(entry) = hit
            && entry.score != NO_SCORE
            && entry.bound.settles(entry.score, beta)
        {
            return entry.score;
        }

        let start_alpha = alpha;
        let mut raw = NO_SCORE;
        let mut best = mated_at(ply);
        let mut floor = -INFINITE;
        if !in_check {
            raw = match hit {
                Some(entry) if entry.eval != NO_SCORE => entry.eval,
                _ => self.worker.eval.evaluate(position),
            };
            best = self.refine(position, raw, ply);
            if let Some(entry) = hit
                && entry.score != NO_SCORE
                && !is_decisive(entry.score)
                && entry.bound.settles(entry.score, best + 1)
            {
                best = entry.score;
            }
            if best >= beta {
                return best;
            }
            alpha = alpha.max(best);
            floor = best + p::quiescence_futility();
        }

        let first = hit.map_or(Move::NONE, |e| e.best);
        let mut picker = Picker::new(base, first, 0, in_check);
        let context = QuietContext {
            threats: Bitboard::EMPTY,
            earlier: self.earlier(ply),
        };
        let mut best_move = Move::NONE;
        while let Some(m) = picker.next(
            &mut self.worker.moves,
            position,
            &self.worker.histories,
            &context,
        ) {
            if !is_loss(best) {
                if p::use_quiescence_futility() != 0
                    && !in_check
                    && floor <= alpha
                    && !position.exchange_gains(m, 1)
                {
                    best = best.max(floor);
                    continue;
                }
                if p::use_quiescence_exchange() != 0 && !position.exchange_gains(m, 0) {
                    continue;
                }
                // One way out of check is enough to know it is not mate.
                if in_check && !position.is_noisy(m) {
                    picker.skip_quiets();
                }
            }
            let mut next = *position;
            self.enter(position, &mut next, m, ply);
            let score = -self.quiesce::<PV>(&next, -beta, -alpha, ply + 1, picker.end(), false);
            self.leave();
            if self.halted {
                return DRAW;
            }
            if score > best {
                best = score;
                if score > alpha {
                    best_move = m;
                    if PV {
                        let rest = self.worker.lines[ply + 1];
                        self.worker.lines[ply].set(m, &rest);
                    }
                    if score >= beta {
                        break;
                    }
                    alpha = score;
                }
            }
        }

        if uses_table {
            let bound = if best >= beta {
                Bound::Lower
            } else if PV && best > start_alpha {
                Bound::Exact
            } else {
                Bound::Upper
            };
            self.shared.table.store(
                position.key(),
                ply,
                Entry {
                    best: best_move,
                    score: best,
                    eval: raw,
                    depth: 0,
                    bound,
                    on_pv: hit.is_some_and(|e| e.on_pv),
                },
            );
        }
        best
    }

    /// The first free slot of the move stack for a node at `ply`.
    #[inline]
    fn stack_base(&self, ply: usize) -> usize {
        self.worker.bases[ply]
    }

    /// Reserves the move stack up to `end` before searching a child of the node at `ply`.
    #[inline]
    fn claim_stack(&mut self, ply: usize, end: usize) {
        self.worker.bases[ply + 1] = end;
    }

    /// The best root move that no better line has claimed.
    fn root_move(&self) -> Move {
        self.worker
            .roots
            .get(self.first_root)
            .map_or(Move::NONE, |r| r.m)
    }

    fn is_open_root(&self, m: Move) -> bool {
        self.worker
            .roots
            .get(self.first_root..self.worker.root_count)
            .unwrap_or_default()
            .iter()
            .any(|r| r.m == m)
    }

    /// Records the result of a root move. Only the first move and moves that improve on it have
    /// real scores; for the others all that is known is that they are no better.
    fn note_root(&mut self, m: Move, score: i32, window: (i32, i32), first: bool, nodes: u64) {
        let rest = self.worker.lines[1];
        let selective_depth = self.selective_depth;
        let Some(root) = self.worker.roots.iter_mut().find(|r| r.m == m) else {
            return;
        };
        root.nodes += nodes;
        let (alpha, beta) = window;
        if !first && score <= alpha {
            root.score = -INFINITE;
            return;
        }
        root.score = score;
        root.selective_depth = selective_depth;
        root.bound = if score <= alpha {
            Bound::Upper
        } else if score >= beta {
            Bound::Lower
        } else {
            Bound::Exact
        };
        if score > alpha {
            root.line.set(m, &rest);
        } else if root.line.as_slice().is_empty() {
            root.line.set(m, &Line::EMPTY);
        }
    }

    fn fresh_eval(&mut self, position: &Position, ply: usize) -> i32 {
        let raw = self.worker.eval.evaluate(position);
        self.refine(position, raw, ply)
    }
}

/// How much less deeply to search the `count`th move, in 1024ths of a ply, before adjustments.
#[inline]
#[expect(clippy::cast_sign_loss, reason = "depth is positive here")]
fn reduction(depth: i32, count: usize) -> i32 {
    let product = LOG[depth.min(255) as usize] * LOG[count.min(255)] / 1024;
    p::reduction_base() + product * p::reduction_scale() / 1024
}

/// What the singularity test decided.
enum Extension {
    By(i32),
    Cut(i32),
}
