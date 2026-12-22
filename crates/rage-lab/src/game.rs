use core::fmt::{self, Write as _};

use rage_core::{Color, KeyHistory, MoveList, Position, Text};

use crate::player::{Player, write_go};

/// The time or effort each side gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// Nanoseconds for the game and for each move.
    Clock { base: i64, increment: i64 },
    /// Nodes for every move.
    Nodes(u64),
}

/// How a game ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    Mate,
    Stalemate,
    Repetition,
    FiftyMoves,
    DeadPosition,
    /// Both engines agreed for several moves.
    AgreedDraw,
    AgreedWin,
    TooLong,
    /// The endings below should never happen and are reported.
    TimeLoss,
    IllegalMove,
    Crash,
}

impl Finish {
    /// Whether the game shows a fault in an engine.
    #[must_use]
    pub const fn is_fault(self) -> bool {
        matches!(self, Self::TimeLoss | Self::IllegalMove | Self::Crash)
    }
}

impl fmt::Display for Finish {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Mate => "mate",
            Self::Stalemate => "stalemate",
            Self::Repetition => "repetition",
            Self::FiftyMoves => "fifty-move rule",
            Self::DeadPosition => "dead position",
            Self::AgreedDraw => "agreed draw",
            Self::AgreedWin => "agreed win",
            Self::TooLong => "too long",
            Self::TimeLoss => "loss on time",
            Self::IllegalMove => "illegal move",
            Self::Crash => "crash",
        })
    }
}

/// The result of one game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ending {
    /// Who won, if anyone.
    pub winner: Option<Color>,
    pub finish: Finish,
    pub plies: u32,
}

/// The rules of ending games early, the same as in the matches that shaped the plan.
#[derive(Debug, Clone, Copy)]
pub struct Referee {
    pub limit: Limit,
    /// Extra time before a loss on time is called.
    pub margin: i64,
    /// Draws are agreed after this move, if both scores stay within `draw_score` for
    /// `draw_moves` moves each.
    pub draw_from: u32,
    pub draw_moves: u32,
    pub draw_score: i32,
    /// Wins are agreed if both scores show one side ahead by this much for `win_moves` moves.
    pub win_score: i32,
    pub win_moves: u32,
}

const LONGEST_GAME: u32 = 600;
const MILLI: i64 = 1_000_000;
/// The room for `position fen ... moves ...` of the longest game.
const LINE: usize = 4096;

impl Referee {
    #[must_use]
    pub const fn new(limit: Limit) -> Self {
        Self {
            limit,
            margin: 0,
            draw_from: 34,
            draw_moves: 8,
            draw_score: 20,
            win_score: 600,
            win_moves: 3,
        }
    }

    /// Plays one game from `position`, whose FEN is `fen`. The moves are left in `record`, for
    /// games that need explaining.
    pub fn play(
        &self,
        fen: &[u8],
        start: &Position,
        mut players: [&mut Player<'_>; 2],
        record: &mut Text<LINE>,
    ) -> Ending {
        let mut position = *start;
        let mut keys = KeyHistory::new();
        record.clear();
        let fen = str::from_utf8(fen).unwrap_or_default();
        let (base, increment, nodes) = match self.limit {
            Limit::Clock { base, increment } => (base, increment, None),
            Limit::Nodes(nodes) => (0, 0, Some(nodes)),
        };
        let mut clocks = [base; 2];
        let mut go = Text::<128>::new();
        let mut agreement = Agreement::default();
        let mut wrote = write!(record, "position fen {fen} moves");
        let mut plies = 0;
        let end = |winner, finish, plies| Ending {
            winner,
            finish,
            plies,
        };
        loop {
            let us = position.turn();
            if let Some((winner, finish)) = over(&position, &keys) {
                return end(winner, finish, plies);
            }
            if plies >= LONGEST_GAME || wrote.is_err() {
                return end(None, Finish::TooLong, plies);
            }
            let mut line = *record;
            line.push(b'\n');
            let [white, black] = &mut players;
            let player = match us {
                Color::White => &mut **white,
                Color::Black => &mut **black,
            };
            let nodes = player.nodes().or(nodes);
            wrote = write_go(&mut go, clocks, increment, nodes);
            let own = clocks.get_mut(us as usize);
            let left = own.as_ref().map_or(0, |c| **c);
            let patience = if nodes.is_some() {
                60_000 * MILLI
            } else {
                left + 5000 * MILLI
            };
            let reply = player.think(line.as_bytes(), go.as_bytes(), patience.unsigned_abs());
            if !player.is_up() {
                return end(Some(!us), Finish::Crash, plies);
            }
            if let Some(clock) = own
                && nodes.is_none()
            {
                *clock -= i64::try_from(reply.nanos).unwrap_or(i64::MAX);
                if *clock < -self.margin {
                    // If the engine thinks it was quick, the computer kept one of us waiting.
                    let (passed, own) = (reply.nanos / 1000, reply.millis);
                    let left = left / 1000;
                    match write!(
                        record,
                        " # {left} us left, {passed} us passed, {own} ms by the engine's clock"
                    ) {
                        Ok(()) | Err(_) => {}
                    }
                    return end(Some(!us), Finish::TimeLoss, plies);
                }
                *clock = (*clock).max(0) + increment;
            }
            let Some(m) = position.parse_uci(reply.text.as_bytes()) else {
                return end(Some(!us), Finish::IllegalMove, plies);
            };
            wrote = wrote.and_then(|()| write!(record, " {}", reply.text));
            keys.push(&position);
            position = position.play(m);
            plies += 1;
            if let Some((winner, finish)) = agreement.note(self, &position, us, reply.score) {
                return end(winner, finish, plies);
            }
        }
    }
}

/// Whether the rules end the game here, and for whom.
#[must_use]
pub fn over(position: &Position, keys: &KeyHistory) -> Option<(Option<Color>, Finish)> {
    if MoveList::legal(position).is_empty() {
        return Some(if position.in_check() {
            (Some(!position.turn()), Finish::Mate)
        } else {
            (None, Finish::Stalemate)
        });
    }
    let finish = if position.halfmoves() >= 100 {
        Finish::FiftyMoves
    } else if position.is_dead() {
        Finish::DeadPosition
    } else if keys.occurrences(position) >= 2 {
        Finish::Repetition
    } else {
        return None;
    };
    Some((None, finish))
}

/// For how many plies in a row the scores have pointed the same way.
#[derive(Debug, Default)]
struct Agreement {
    even: u32,
    white_ahead: u32,
    black_ahead: u32,
}

impl Agreement {
    fn note(
        &mut self,
        rules: &Referee,
        position: &Position,
        mover: Color,
        score: Option<i32>,
    ) -> Option<(Option<Color>, Finish)> {
        let score = score.unwrap_or(0);
        let white = match mover {
            Color::White => score,
            Color::Black => -score,
        };
        let count = |old: u32, holds: bool| if holds { old + 1 } else { 0 };
        self.even = count(self.even, score.abs() <= rules.draw_score);
        self.white_ahead = count(self.white_ahead, white >= rules.win_score);
        self.black_ahead = count(self.black_ahead, white <= -rules.win_score);
        if self.even >= 2 * rules.draw_moves && position.fullmoves() >= rules.draw_from {
            return Some((None, Finish::AgreedDraw));
        }
        if self.white_ahead >= 2 * rules.win_moves {
            return Some((Some(Color::White), Finish::AgreedWin));
        }
        if self.black_ahead >= 2 * rules.win_moves {
            return Some((Some(Color::Black), Finish::AgreedWin));
        }
        None
    }
}
