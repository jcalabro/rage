//! Chess rules: positions, legal moves, keys, exchanges and notation.
//!
//! Every type here holds only valid values, so no lookup can go out of bounds. Chess960 is not a
//! special mode: castling is always stored as the king taking its own rook.
#![no_std]
#![forbid(unsafe_code)]

pub mod attacks;
mod bitboard;
mod checksum;
mod fen;
mod history;
mod movegen;
mod moves;
pub mod perft;
mod position;
mod san;
mod see;
mod table;
mod text;
mod types;
mod zobrist;

pub use bitboard::Bitboard;
pub use checksum::checksum;
pub use fen::{FenError, START_FEN};
pub use history::KeyHistory;
pub use movegen::{Counter, MoveList, MoveSink, Stage};
pub use moves::{Move, MoveKind};
pub use position::{Castling, Ignore, Observer, Placement, Position, Wing};
pub use table::{Key, Table};
pub use text::Text;
pub use types::{Color, Kind, Piece, Square};
