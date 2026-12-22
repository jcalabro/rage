//! The file format for games.
//!
//! A file starts with a header that says how the games were made. After that come chunks, each
//! with a checksum of its own, so that a file cut short loses only its last chunk:
//!
//! ```text
//! file:  "RAGEGAME"  version u32  text length u32  text  checksum of the text u32
//! chunk: "RGCH"  payload length u32  games u32  plies u32  checksum of the payload u32  payload
//! game:  length u32  result u8  ending u8  random plies u8  FEN length u8  plies u32
//!        FEN  plies (12 bytes each)  room for later additions
//! ply:   move u16  score i16  evaluation i16  depth u8  flags u8  nodes u32
//! ```
//!
//! All numbers are little-endian. Scores are from the side to move's point of view. Readers skip
//! whatever they do not know at the end of a game.

use core::error::Error;
use core::fmt;

use rage_core::{Move, checksum};

const MAGIC: [u8; 8] = *b"RAGEGAME";
const VERSION: u32 = 1;
const CHUNK_MAGIC: [u8; 4] = *b"RGCH";
const CHUNK_HEADER: usize = 20;
const GAME_HEADER: usize = 12;
pub const PLY_BYTES: usize = 12;

/// Why a file of games cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatError {
    NotGames,
    OtherVersion,
    /// The file ends in the middle of something.
    CutShort,
    Damaged,
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotGames => "not a file of games",
            Self::OtherVersion => "a file of games of another version",
            Self::CutShort => "the file ends too early",
            Self::Damaged => "the file is damaged",
        })
    }
}

impl Error for FormatError {}

/// Why a game ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    Mate = 0,
    Stalemate = 1,
    FiftyMoves = 2,
    Repetition = 3,
    DeadPosition = 4,
    /// The search was sure enough for long enough.
    AgreedWin = 5,
    AgreedDraw = 6,
    TooLong = 7,
    /// Written by a later version.
    Unknown = 255,
}

impl Ending {
    const KNOWN: [Self; 8] = [
        Self::Mate,
        Self::Stalemate,
        Self::FiftyMoves,
        Self::Repetition,
        Self::DeadPosition,
        Self::AgreedWin,
        Self::AgreedDraw,
        Self::TooLong,
    ];
}

/// One move and what the engine thought of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ply {
    pub played: Move,
    pub score: i16,
    /// The evaluation of the position without search.
    pub eval: i16,
    pub depth: u8,
    pub flags: u8,
    pub nodes: u32,
}

impl Ply {
    /// The move was drawn at random and the scores mean nothing.
    pub const RANDOM: u8 = 1;
    pub const IN_CHECK: u8 = 2;
    /// The move is a capture or a promotion.
    pub const NOISY: u8 = 4;

    const fn to_bytes(self) -> [u8; PLY_BYTES] {
        let [m0, m1] = self.played.bits().to_le_bytes();
        let [s0, s1] = self.score.to_le_bytes();
        let [e0, e1] = self.eval.to_le_bytes();
        let [n0, n1, n2, n3] = self.nodes.to_le_bytes();
        [
            m0, m1, s0, s1, e0, e1, self.depth, self.flags, n0, n1, n2, n3,
        ]
    }

    const fn from_bytes(bytes: [u8; PLY_BYTES]) -> Self {
        let [m0, m1, s0, s1, e0, e1, depth, flags, n0, n1, n2, n3] = bytes;
        Self {
            played: Move::from_bits(u16::from_le_bytes([m0, m1])),
            score: i16::from_le_bytes([s0, s1]),
            eval: i16::from_le_bytes([e0, e1]),
            depth,
            flags,
            nodes: u32::from_le_bytes([n0, n1, n2, n3]),
        }
    }
}

/// A finished game.
#[derive(Debug, Clone, Copy)]
pub struct Game<'a> {
    /// Half points for White: 0, 1 or 2.
    pub result: u8,
    pub ending: Ending,
    /// How many moves at the start were drawn at random.
    pub random_plies: u8,
    pub fen: &'a [u8],
    /// The moves as they are stored; see [`Game::plies`].
    pub stored: &'a [[u8; PLY_BYTES]],
}

impl<'a> Game<'a> {
    #[must_use]
    pub fn plies(&self) -> Plies<'a> {
        Plies(self.stored.iter())
    }
}

/// Reads the moves of a game.
#[derive(Debug, Clone)]
pub struct Plies<'a>(core::slice::Iter<'a, [u8; PLY_BYTES]>);

impl Iterator for Plies<'_> {
    type Item = Ply;

    fn next(&mut self) -> Option<Ply> {
        self.0.next().map(|bytes| Ply::from_bytes(*bytes))
    }
}

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    let word = bytes.get(at..)?.first_chunk::<4>()?;
    Some(u32::from_le_bytes(*word))
}

fn length(bytes: &[u8], at: usize) -> Option<usize> {
    usize::try_from(number(bytes, at)?).ok()
}

fn put(bytes: &mut [u8], at: usize, value: u32) {
    if let Some(place) = bytes.get_mut(at..).and_then(<[u8]>::first_chunk_mut::<4>) {
        *place = value.to_le_bytes();
    }
}

fn small(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Writes the start of a file into `to` and returns it. The text says how the games were made.
pub fn file_header<'b>(to: &'b mut [u8], text: &[u8]) -> Option<&'b [u8]> {
    let total = 20 + text.len();
    to.get_mut(..8)?.copy_from_slice(&MAGIC);
    put(to, 8, VERSION);
    put(to, 12, small(text.len()));
    to.get_mut(16..16 + text.len())?.copy_from_slice(text);
    let end = to.get_mut(16 + text.len()..total)?;
    end.copy_from_slice(&checksum(text).to_le_bytes());
    to.get(..total)
}

/// Collects games until there are enough for a chunk.
#[derive(Debug)]
pub struct GameWriter<'b> {
    buffer: &'b mut [u8],
    used: usize,
    games: u32,
    plies: u32,
    /// Where the game being written starts, if there is one.
    game: Option<usize>,
}

impl<'b> GameWriter<'b> {
    /// The buffer should have room for many games; one that does not fit is dropped.
    pub const fn new(buffer: &'b mut [u8]) -> Self {
        Self {
            buffer,
            used: CHUNK_HEADER,
            games: 0,
            plies: 0,
            game: None,
        }
    }

    fn append(&mut self, bytes: &[u8]) -> bool {
        let end = self.used + bytes.len();
        let Some(place) = self.buffer.get_mut(self.used..end) else {
            return false;
        };
        place.copy_from_slice(bytes);
        self.used = end;
        true
    }

    /// Starts a game. A game that was not finished is dropped.
    pub fn begin(&mut self, fen: &[u8]) -> bool {
        self.drop_game();
        let start = self.used;
        let len = u8::try_from(fen.len()).unwrap_or(0);
        let fits = self.append(&[0, 0, 0, 0, 0, 0, 0, len, 0, 0, 0, 0]) && self.append(fen);
        self.game = Some(start);
        if !fits {
            self.drop_game();
        }
        fits
    }

    pub fn add(&mut self, ply: Ply) -> bool {
        self.game.is_some() && self.append(&ply.to_bytes())
    }

    const fn drop_game(&mut self) {
        if let Some(start) = self.game.take() {
            self.used = start;
        }
    }

    /// Finishes the game that was begun last.
    pub fn finish(&mut self, result: u8, ending: Ending, random_plies: u8) {
        let Some(start) = self.game.take() else {
            return;
        };
        let len = self.used - start;
        let fen = self.buffer.get(start + 7).copied().unwrap_or(0);
        let plies = small((len - GAME_HEADER - usize::from(fen)) / PLY_BYTES);
        put(self.buffer, start, small(len));
        put(self.buffer, start + 8, plies);
        if let Some(place) = self.buffer.get_mut(start + 4..start + 7) {
            place.copy_from_slice(&[result, ending as u8, random_plies]);
        }
        self.games += 1;
        self.plies += plies;
    }

    /// Bytes of finished and unfinished games so far.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.used - CHUNK_HEADER
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.games == 0
    }

    /// Hands the finished games to `write` as a chunk and starts a new one.
    pub fn flush<F: FnOnce(&[u8]) -> bool>(&mut self, write: F) -> bool {
        self.drop_game();
        if self.games == 0 {
            return true;
        }
        let sum = checksum(self.buffer.get(CHUNK_HEADER..self.used).unwrap_or_default());
        if let Some(place) = self.buffer.first_chunk_mut::<4>() {
            *place = CHUNK_MAGIC;
        }
        put(self.buffer, 4, small(self.used - CHUNK_HEADER));
        put(self.buffer, 8, self.games);
        put(self.buffer, 12, self.plies);
        put(self.buffer, 16, sum);
        let done = write(self.buffer.get(..self.used).unwrap_or_default());
        self.used = CHUNK_HEADER;
        self.games = 0;
        self.plies = 0;
        done
    }
}

/// Reads the chunks of a file.
#[derive(Debug, Clone)]
pub struct Chunks<'a> {
    /// How the games were made.
    pub text: &'a [u8],
    /// What has not been read yet.
    pub rest: &'a [u8],
}

impl<'a> Chunks<'a> {
    pub fn new(file: &'a [u8]) -> Result<Self, FormatError> {
        if !file.starts_with(&MAGIC) {
            return Err(FormatError::NotGames);
        }
        if number(file, 8) != Some(VERSION) {
            return Err(FormatError::OtherVersion);
        }
        let len = length(file, 12).ok_or(FormatError::CutShort)?;
        let rest = file.get(16..).ok_or(FormatError::CutShort)?;
        let (text, rest) = rest.split_at_checked(len).ok_or(FormatError::CutShort)?;
        let (sum, rest) = rest.split_at_checked(4).ok_or(FormatError::CutShort)?;
        if sum != checksum(text).to_le_bytes() {
            return Err(FormatError::Damaged);
        }
        Ok(Self { text, rest })
    }
}

impl<'a> Iterator for Chunks<'a> {
    type Item = Result<Chunk<'a>, FormatError>;

    /// The next chunk. After an error there is nothing more.
    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        let chunk = Chunk::split(self.rest);
        self.rest = chunk.map_or(&[], |(_, rest)| rest);
        Some(chunk.map(|(chunk, _)| chunk))
    }
}

/// A run of games.
#[derive(Debug, Clone, Copy)]
pub struct Chunk<'a> {
    pub games: u32,
    pub plies: u32,
    /// The checksum that `payload` should have.
    pub sum: u32,
    pub payload: &'a [u8],
}

impl<'a> Chunk<'a> {
    fn split(bytes: &'a [u8]) -> Result<(Self, &'a [u8]), FormatError> {
        let (header, rest) = bytes
            .split_at_checked(CHUNK_HEADER)
            .ok_or(FormatError::CutShort)?;
        if !header.starts_with(&CHUNK_MAGIC) {
            return Err(FormatError::Damaged);
        }
        let len = length(header, 4).ok_or(FormatError::CutShort)?;
        let (payload, rest) = rest.split_at_checked(len).ok_or(FormatError::CutShort)?;
        let chunk = Self {
            games: number(header, 8).unwrap_or(0),
            plies: number(header, 12).unwrap_or(0),
            sum: number(header, 16).unwrap_or(0),
            payload,
        };
        Ok((chunk, rest))
    }

    /// Whether the games are as they were written.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        checksum(self.payload) == self.sum
    }

    /// The games, up to the first that makes no sense.
    #[must_use]
    pub const fn games(&self) -> Games<'a> {
        Games { rest: self.payload }
    }
}

/// Reads the games of a chunk.
#[derive(Debug, Clone)]
pub struct Games<'a> {
    rest: &'a [u8],
}

impl<'a> Iterator for Games<'a> {
    type Item = Game<'a>;

    fn next(&mut self) -> Option<Game<'a>> {
        let len = length(self.rest, 0)?;
        let (game, rest) = self.rest.split_at_checked(len)?;
        self.rest = rest;
        let [_, _, _, _, result, ending, random_plies, fen] = *game.first_chunk::<8>()?;
        let plies = length(game, 8)?;
        let (fen, rest) = game
            .get(GAME_HEADER..)?
            .split_at_checked(usize::from(fen))?;
        Some(Game {
            result,
            ending: Ending::KNOWN
                .get(usize::from(ending))
                .copied()
                .unwrap_or(Ending::Unknown),
            random_plies,
            fen,
            stored: rest.as_chunks::<PLY_BYTES>().0.get(..plies)?,
        })
    }
}
