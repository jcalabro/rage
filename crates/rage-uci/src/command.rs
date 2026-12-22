use core::fmt;

/// One line from the GUI. Text fields borrow from that line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command<'a> {
    Uci,
    Debug(bool),
    IsReady,
    SetOption {
        name: &'a [u8],
        value: &'a [u8],
    },
    NewGame,
    /// `fen` is `None` for the starting position; `moves` still has to be split.
    Position {
        fen: Option<&'a [u8]>,
        moves: &'a [u8],
    },
    Go(Go<'a>),
    /// `go perft <depth>`, not part of UCI.
    Perft(u32),
    Stop,
    PonderHit,
    Quit,
    /// The commands below are not part of UCI.
    Bench,
    Display,
    Eval,
    /// An empty line.
    Nothing,
}

/// The limits of a `go` command. Times are in milliseconds and may be negative, because some
/// GUIs send negative clocks when time has run out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Go<'a> {
    /// The clocks of White and Black.
    pub time: [Option<i64>; 2],
    pub increment: [i64; 2],
    pub moves_to_go: Option<u32>,
    pub depth: Option<u32>,
    pub nodes: Option<u64>,
    pub mate: Option<u32>,
    pub move_time: Option<i64>,
    pub infinite: bool,
    pub ponder: bool,
    /// The moves the search is restricted to, still to be split; empty for no restriction.
    pub search_moves: &'a [u8],
}

/// Why a line was not understood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    UnknownCommand,
    /// `position` without `startpos` or `fen`.
    MissingPosition,
    /// `setoption` without a name.
    MissingName,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnknownCommand => "unknown command",
            Self::MissingPosition => "position needs startpos or fen",
            Self::MissingName => "setoption needs a name",
        })
    }
}

impl core::error::Error for ParseError {}

/// Splits off the first word. Both parts come back without surrounding space.
fn word(text: &[u8]) -> (&[u8], &[u8]) {
    let text = text.trim_ascii();
    let end = text
        .iter()
        .position(u8::is_ascii_whitespace)
        .unwrap_or(text.len());
    let (first, rest) = text.split_at_checked(end).unwrap_or((text, b""));
    (first, rest.trim_ascii())
}

/// Splits `text` around the first whole word equal to `key`.
fn around<'a>(text: &'a [u8], key: &[u8]) -> Option<(&'a [u8], &'a [u8])> {
    let mut rest = text;
    while !rest.is_empty() {
        let (first, after) = word(rest);
        if first == key {
            let before = text.len().checked_sub(rest.len())?;
            return Some((text.get(..before)?.trim_ascii(), after));
        }
        rest = after;
    }
    None
}

/// Parses one line. As the UCI specification asks, unknown words before a known command are
/// skipped.
pub fn parse(line: &[u8]) -> Result<Command<'_>, ParseError> {
    let mut rest = line.trim_ascii();
    if rest.is_empty() {
        return Ok(Command::Nothing);
    }
    while !rest.is_empty() {
        let (first, after) = word(rest);
        rest = after;
        return Ok(match first {
            b"uci" => Command::Uci,
            b"debug" => Command::Debug(word(after).0 != b"off"),
            b"isready" => Command::IsReady,
            b"setoption" => return parse_option(after),
            b"ucinewgame" => Command::NewGame,
            b"position" => return parse_position(after),
            b"go" => parse_go(after),
            b"stop" => Command::Stop,
            b"ponderhit" => Command::PonderHit,
            b"quit" => Command::Quit,
            b"bench" => Command::Bench,
            b"d" => Command::Display,
            b"eval" => Command::Eval,
            _ => continue,
        });
    }
    Err(ParseError::UnknownCommand)
}

fn parse_option(text: &[u8]) -> Result<Command<'_>, ParseError> {
    let (first, rest) = word(text);
    if first != b"name" || rest.is_empty() {
        return Err(ParseError::MissingName);
    }
    let (name, value) = around(rest, b"value").unwrap_or((rest, b""));
    if name.is_empty() {
        return Err(ParseError::MissingName);
    }
    Ok(Command::SetOption { name, value })
}

fn parse_position(text: &[u8]) -> Result<Command<'_>, ParseError> {
    let (setup, moves) = around(text, b"moves").unwrap_or((text, b""));
    match word(setup) {
        (b"startpos", _) => Ok(Command::Position { fen: None, moves }),
        (b"fen", fen) if !fen.is_empty() => Ok(Command::Position {
            fen: Some(fen),
            moves,
        }),
        _ => Err(ParseError::MissingPosition),
    }
}

fn parse_go(text: &[u8]) -> Command<'_> {
    let mut go = Go::default();
    let mut rest = text;
    while !rest.is_empty() {
        let (key, after) = word(rest);
        let (number, beyond) = word(after);
        // A missing or malformed number leaves the limit unset and is read as the next key.
        let number = parse_int(number);
        rest = if number.is_some() { beyond } else { after };
        let count = number.map(|n| u64::try_from(n).unwrap_or(0));
        let small = count.map(|n| u32::try_from(n).unwrap_or(u32::MAX));
        match key {
            b"wtime" => go.time[0] = number,
            b"btime" => go.time[1] = number,
            b"winc" => go.increment[0] = number.unwrap_or(0),
            b"binc" => go.increment[1] = number.unwrap_or(0),
            b"movestogo" => go.moves_to_go = small,
            b"depth" => go.depth = small,
            b"nodes" => go.nodes = count,
            b"mate" => go.mate = small,
            b"movetime" => go.move_time = number,
            b"perft" => return Command::Perft(small.unwrap_or(1)),
            b"infinite" => {
                go.infinite = true;
                rest = after;
            }
            b"ponder" => {
                go.ponder = true;
                rest = after;
            }
            b"searchmoves" => {
                let end = move_list_len(after);
                go.search_moves = after.get(..end).unwrap_or_default().trim_ascii();
                rest = after.get(end..).unwrap_or_default().trim_ascii();
            }
            _ => rest = after,
        }
    }
    Command::Go(go)
}

/// The length of the leading run of words that look like moves.
fn move_list_len(text: &[u8]) -> usize {
    let mut rest = text;
    while !rest.is_empty() {
        let (first, after) = word(rest);
        let is_move = matches!(
            first,
            [b'a'..=b'h', b'1'..=b'8', b'a'..=b'h', b'1'..=b'8', ..]
        ) || matches!(first, [b'O' | b'0' | b'o', b'-', ..]);
        if !is_move {
            break;
        }
        rest = after;
    }
    text.len() - rest.len()
}

/// Reads a whole number with an optional sign. Values out of range are clamped.
#[must_use]
pub fn parse_int(text: &[u8]) -> Option<i64> {
    let (negative, digits) = match text {
        [b'-', digits @ ..] => (true, digits),
        [b'+', digits @ ..] | digits => (false, digits),
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let value = digits.iter().fold(0_i64, |value, digit| {
        value
            .saturating_mul(10)
            .saturating_add(i64::from(digit - b'0'))
    });
    Some(if negative { -value } else { value })
}
