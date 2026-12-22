use core::fmt;

use rage_core::{FenError, KeyHistory, Kind, Move, MoveList, Position, Text};

/// A position together with how it was reached.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Game {
    pub position: Position,
    pub keys: KeyHistory,
}

/// The start of a word from the GUI, to show it back.
type Shown = Text<7>;

/// Why a `position` command was refused: a bad FEN, or else a move that is not legal where it
/// stands in the list.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SetupError {
    fen: Option<FenError>,
    word: Shown,
}

impl fmt::Display for SetupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.fen {
            Some(error) => write!(f, "bad position: {error}"),
            None => write!(f, "illegal move: {}", self.word),
        }
    }
}

impl Game {
    pub(crate) fn start() -> Self {
        Self {
            position: Position::start(),
            keys: KeyHistory::new(),
        }
    }

    /// Sets up the position of a `position` command.
    pub(crate) fn read(fen: Option<&[u8]>, moves: &[u8]) -> Result<Self, SetupError> {
        let mut game = Self::start();
        if let Some(fen) = fen {
            game.position = Position::from_fen(fen).map_err(|error| SetupError {
                fen: Some(error),
                word: Shown::new(),
            })?;
        }
        for text in words(moves) {
            let Some(m) = game.position.parse_uci(text) else {
                let mut word = Shown::new();
                for byte in text.iter().take(7) {
                    word.push(*byte);
                }
                return Err(SetupError { fen: None, word });
            };
            game.keys.push(&game.position);
            game.position = game.position.play(m);
        }
        Ok(game)
    }
}

pub(crate) fn words(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split(u8::is_ascii_whitespace)
        .filter(|word| !word.is_empty())
}

/// A legal move chosen without searching, for when nothing better can be had: mate if there is
/// one, else the best capture that loses nothing, else a move that hangs nothing.
pub(crate) fn quick_move(position: &Position) -> Move {
    let legal = MoveList::legal(position);
    let worth = |m: &Move| {
        let next = position.play(*m);
        if next.in_check() && MoveList::legal(&next).is_empty() {
            return 1000;
        }
        let gain = position.captured(*m).map_or(0, |kind| match kind {
            Kind::Pawn => 1,
            Kind::Knight | Kind::Bishop => 3,
            Kind::Rook => 5,
            Kind::Queen => 9,
            Kind::King => 0,
        });
        if position.exchange_gains(*m, 0) {
            gain
        } else {
            gain - 10
        }
    };
    legal
        .as_slice()
        .iter()
        .copied()
        .max_by_key(worth)
        .unwrap_or(Move::NONE)
}
