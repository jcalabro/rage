//! Playing engines against each other and deciding what the results mean.
#![no_std]
#![forbid(unsafe_code)]

mod arguments;
mod book;
mod endings;
mod game;
mod player;
mod quiet;
mod random;
mod run;
mod simulate;
mod speed;
mod stats;

pub use arguments::{flag, number};
pub use book::Book;
pub use endings::{describe_ending, random_ending};
pub use game::{Ending, Finish, Limit, Referee, over};
pub use player::{Player, Reply, Setup, Watchdog};
pub use quiet::{percent_busy, ticks, waited, waited_so_far};
pub use random::Random;
pub use run::{Factor, MAX_FACTORS, Plan, Report, run};
pub use simulate::{Behaviour, simulate};
pub use speed::{Speedup, compare_speed};
pub use stats::{Bounds, Estimate, Penta, Verdict, decide};
