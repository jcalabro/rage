//! Scores are in internal units, close to centipawns, from the side to move's point of view.

/// The deepest a line may go. Every per-ply array has room for it.
pub const MAX_PLY: usize = 240;
/// The same number as a score.
pub(crate) const DEEPEST: i32 = 240;
const _: () = assert!(MAX_PLY == DEEPEST as usize, "two names for one number");
/// Larger than any score.
pub const INFINITE: i32 = 32_001;
/// Being mated on the spot is `-MATE`; every ply of delay is one point better.
pub const MATE: i32 = 32_000;
/// Scores beyond this mean a forced mate has been found.
const MATE_FOUND: i32 = MATE - DEEPEST;
/// The value of a position that the tablebases call won, before counting plies.
pub(crate) const TABLEBASE_WIN: i32 = MATE_FOUND - 1;
/// Scores beyond this come from mates or tablebases, not from evaluation.
const DECISIVE: i32 = TABLEBASE_WIN - DEEPEST;
/// Evaluations are kept strictly inside this range.
pub const MAX_EVAL: i32 = DECISIVE - 1;
pub const DRAW: i32 = 0;
/// Marks a missing score.
pub const NO_SCORE: i32 = -32_002;

const _: () = assert!(INFINITE < i16::MAX as i32, "scores must fit the hash table");

/// Whether the score is a proven win or loss.
#[must_use]
#[inline]
pub const fn is_decisive(score: i32) -> bool {
    score.abs() >= DECISIVE
}

#[inline]
pub(crate) const fn is_loss(score: i32) -> bool {
    score <= -DECISIVE
}

#[inline]
pub(crate) const fn is_win(score: i32) -> bool {
    score >= DECISIVE
}

/// The number of moves to mate, negative when being mated, if a mate has been found.
#[must_use]
pub const fn mate_distance(score: i32) -> Option<i32> {
    if score > MATE_FOUND {
        Some((MATE - score + 1) / 2)
    } else if score < -MATE_FOUND {
        Some(-(MATE + score + 1) / 2)
    } else {
        None
    }
}

#[inline]
#[expect(clippy::cast_possible_truncation, reason = "plies stay below MAX_PLY")]
#[expect(clippy::cast_possible_wrap, reason = "plies stay below MAX_PLY")]
pub(crate) const fn mated_at(ply: usize) -> i32 {
    -MATE + ply as i32
}

/// Converts a score relative to the root into one relative to this node, as the hash table
/// needs, because the same position can be reached at different depths.
#[inline]
#[expect(clippy::cast_possible_truncation, reason = "plies stay below MAX_PLY")]
#[expect(clippy::cast_possible_wrap, reason = "plies stay below MAX_PLY")]
pub(crate) const fn to_table(score: i32, ply: usize) -> i32 {
    if is_win(score) {
        score + ply as i32
    } else if is_loss(score) {
        score - ply as i32
    } else {
        score
    }
}

#[inline]
#[expect(clippy::cast_possible_truncation, reason = "plies stay below MAX_PLY")]
#[expect(clippy::cast_possible_wrap, reason = "plies stay below MAX_PLY")]
pub(crate) const fn from_table(score: i32, ply: usize) -> i32 {
    if score == NO_SCORE {
        NO_SCORE
    } else if is_win(score) {
        score - ply as i32
    } else if is_loss(score) {
        score + ply as i32
    } else {
        score
    }
}
