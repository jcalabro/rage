//! Training games: how they are stored, played and fed to the trainer.
//!
//! Games are kept whole and unfiltered. What a network learns from is chosen when games are
//! read, so that a new idea about filtering does not need new games.
#![no_std]
#![forbid(unsafe_code)]

mod analyst;
mod batches;
mod games;
mod generate;
mod openings;
mod samples;

pub use analyst::Analyst;
pub use batches::{BATCH_HEADER, Mixer, SAMPLE_BYTES};
pub use games::{
    Chunk, Chunks, Ending, FormatError, Game, GameWriter, Games, PLY_BYTES, Plies, Ply, file_header,
};
pub use generate::{Orders, Totals, generate};
pub use openings::{Grower, Reach, random_line};
pub use samples::{Sample, Samples};
