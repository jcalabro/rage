//! Endgame tablebases in the format of Ronald de Man's Syzygy tables, and opening books.
//!
//! For positions with few pieces the tables hold the result of perfect play and the distance to
//! the next capture or pawn move. The format was learned from Fathom (MIT licence); the code is
//! our own. Tables come from outside, so nothing in them is trusted: a damaged file gives no
//! answer or a wrong one, but never a crash.
#![no_std]
#![forbid(unsafe_code)]

mod book;
mod material;
mod order;
mod pairs;
mod probe;
mod table;

pub use book::{BOOK_ENTRY, BOOK_HEADER, Book, BookError, BookMove, book_header};
pub use material::{MAX_MEN, Material};
pub use probe::{Files, Tables, Verdict};
pub use table::{Contents, Table};
