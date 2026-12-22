//! The engine binary.
//!
//! Started without arguments it speaks UCI on standard input and output. That process only
//! supervises; the engine itself runs as its child, so a crash never loses a game.
#![no_std]
#![no_main]

mod bench;
mod network;
mod output;
mod processor;
mod screen;
mod session;
mod setup;
mod supervisor;

use carbyne_sys::{ProcessArgs, write_stdout_all};
use rage_uci::parse_int;

use crate::output::say;

carbyne_sys::entry!(main);

const HELP: &str = "\
rage-chess              play over UCI
rage-chess --direct     the same without the supervising process
rage-chess bench [n]    search a fixed set of positions to depth n on one thread
rage-chess --version    show the version
";

const TOO_OLD: &[u8] =
    b"info string this build of rage-chess needs a newer processor; please take another build\n";

fn main(args: ProcessArgs) -> i32 {
    // Nothing before this may be clever: it runs on processors the build is not for.
    if processor::suffices() {
        start(args)
    } else {
        match write_stdout_all(TOO_OLD) {
            Ok(()) | Err(_) => 3,
        }
    }
}

#[inline(never)]
fn start(args: ProcessArgs) -> i32 {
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
