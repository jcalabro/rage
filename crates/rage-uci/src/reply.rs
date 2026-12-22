use core::fmt;

use rage_core::Move;

/// A score from the engine's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Score {
    Centipawns(i32),
    /// Mate in this many moves; negative when the engine is being mated.
    Mate(i32),
}

/// Whether a score is exact or only a bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bound {
    Exact,
    Lower,
    Upper,
}

/// Win, draw and loss chances per thousand games.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wdl {
    pub win: u16,
    pub draw: u16,
    pub loss: u16,
}

/// One `info` line about a searched line.
#[derive(Debug, Clone, Copy)]
pub struct Info<'a> {
    pub depth: u32,
    pub selective_depth: u32,
    /// The rank of this line, from one.
    pub line: usize,
    pub score: Score,
    pub bound: Bound,
    pub wdl: Option<Wdl>,
    pub nodes: u64,
    pub millis: u64,
    /// How full the hash is, per thousand.
    pub hash_full: u32,
    pub tablebase_hits: u64,
    pub moves: &'a [Move],
}

/// Writes an `info` line, newline included.
pub fn write_info<W: fmt::Write>(out: &mut W, info: &Info<'_>, chess960: bool) -> fmt::Result {
    write!(
        out,
        "info depth {} seldepth {} multipv {} score ",
        info.depth, info.selective_depth, info.line
    )?;
    match info.score {
        Score::Centipawns(cp) => write!(out, "cp {cp}")?,
        Score::Mate(moves) => write!(out, "mate {moves}")?,
    }
    out.write_str(match info.bound {
        Bound::Exact => "",
        Bound::Lower => " lowerbound",
        Bound::Upper => " upperbound",
    })?;
    if let Some(wdl) = info.wdl {
        write!(out, " wdl {} {} {}", wdl.win, wdl.draw, wdl.loss)?;
    }
    let speed = info.nodes.saturating_mul(1000) / info.millis.max(1);
    write!(
        out,
        " nodes {} nps {speed} hashfull {} tbhits {} time {} pv",
        info.nodes, info.hash_full, info.tablebase_hits, info.millis
    )?;
    for m in info.moves {
        write!(out, " {}", m.uci(chess960))?;
    }
    out.write_str("\n")
}

/// Writes the `bestmove` line, newline included. No move is written as `0000`.
pub fn write_best_move<W: fmt::Write>(
    out: &mut W,
    best: Move,
    ponder: Move,
    chess960: bool,
) -> fmt::Result {
    write!(out, "bestmove {}", best.uci(chess960))?;
    if best.is_some() && ponder.is_some() {
        write!(out, " ponder {}", ponder.uci(chess960))?;
    }
    out.write_str("\n")
}
