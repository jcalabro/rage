//! The engine binary.
//!
//! Started without arguments it speaks UCI on standard input and output. That process only
//! supervises; the engine itself runs as its child, so a crash never loses a game.
#![no_std]
#![no_main]

mod bench;
mod inbox;
mod memory;
mod output;
mod screen;
mod session;
mod setup;
mod supervisor;
mod sync;

use carbyne_sys::ProcessArgs;
use rage_uci::parse_int;

use crate::output::say;

carbyne_sys::entry!(main);

const HELP: &str = "\
rage-chess              play over UCI
rage-chess --direct     the same without the supervising process
rage-chess bench [n]    search a fixed set of positions to depth n on one thread
rage-chess --version    show the version
";

fn main(args: ProcessArgs) -> i32 {
    match args.arg(1) {
        None => supervisor::run(args).unwrap_or_else(|| session::run(args)),
        Some(b"--worker" | b"--direct") => session::run(args),
        Some(b"bench") => {
            let depth = args.arg(2).and_then(parse_int).unwrap_or(13);
            bench::run(args, i32::try_from(depth).unwrap_or(13).max(1))
        }
        Some(b"--version") => {
            say(format_args!("rage {}\n", env!("CARGO_PKG_VERSION")));
            0
        }
        Some(first) => {
            say(format_args!("{HELP}"));
            i32::from(first != b"--help")
        }
    }
}
