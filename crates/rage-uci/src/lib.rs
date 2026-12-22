//! The Universal Chess Interface: bytes to commands, options, and replies to text.
//!
//! Nothing here touches the operating system or the board beyond formatting moves. Input is
//! treated as hostile: any bytes parse to a command or a precise complaint, never a panic.
#![no_std]
#![forbid(unsafe_code)]

mod command;
mod options;
mod reply;

pub use command::{Command, Go, ParseError, parse, parse_int};
pub use options::{Change, MAX_PATH, OptionError, Options};
pub use reply::{Bound, Info, Score, Wdl, write_best_move, write_info};
