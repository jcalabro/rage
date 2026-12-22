//! Development-only helpers: a parallel test harness with seeded randomness, published test
//! positions, and a slow second implementation of the rules that shares no code with the engine.
#![no_std]
#![forbid(unsafe_code)]

mod harness;
pub mod positions;
pub mod reference;

pub use carbyne_prop::PropRng as Rng;
pub use harness::{Failed, Outcome, Test, Tester, run};
