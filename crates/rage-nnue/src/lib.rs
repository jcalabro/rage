//! The neural network that judges positions.
//!
//! Everything that depends on the shape of the network is in this crate and in the trainer: the
//! features, the layers and the file format. The search only plays and takes back moves and asks
//! for a value.
#![no_std]
#![forbid(unsafe_code)]

mod cache;
mod delta;
pub mod features;
mod file;
mod kernel;
mod neural;

pub use delta::MoveDelta;
pub use file::{NETWORK_BYTES, Network, NetworkError, seal};
pub use neural::{Neural, slow};

/// Neurons of the first layer, for each side's view of the board.
pub const HIDDEN: usize = 512;
/// The last layer has its own weights for each of these ranges of piece counts.
pub const OUTPUT_BUCKETS: usize = 8;
/// The number that stands for 1.0 in the first layer.
pub const HIDDEN_ONE: i32 = 255;
pub(crate) const HIDDEN_ONE_16: i16 = 255;
const _: () = assert!(HIDDEN_ONE_16 as i32 == HIDDEN_ONE, "the same number");
/// The number that stands for 1.0 in the weights of the last layer.
pub const OUTPUT_ONE: i32 = 64;
/// The score at which the network expects 73% of the points, one unit of the logistic curve.
pub const SCALE: i32 = 400;
