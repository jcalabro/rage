//! Search, transposition table, histories and time management.
//!
//! Nothing here touches the operating system. The caller supplies memory, threads, a clock and
//! somewhere to send reports, so a search with fixed limits is fully deterministic.
#![no_std]
#![forbid(unsafe_code)]

mod classic;
mod evaluator;
mod histories;
mod limits;
pub mod params;
mod picker;
mod score;
mod search;
mod shared;
mod table;
mod think;

pub use classic::Classic;
pub use evaluator::{Evaluator, MoveDelta};
pub use histories::{HISTORY_WORDS, Histories};
pub use limits::{Clock, Limits};
pub use score::{DRAW, INFINITE, MATE, MAX_EVAL, MAX_PLY, NO_SCORE, is_decisive, mate_distance};
pub use shared::{Answer, Host, Report, Shared, Tally};
pub use table::{Bound, CLUSTER_WORDS, Entry, HashTable};
pub use think::{Outcome, Root, Worker, restrict, vote};
