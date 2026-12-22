//! Strength lab command line.
#![no_std]
#![no_main]

use carbyne_sys::{ProcessArgs, write_stderr_all};

carbyne_sys::entry!(main);

fn main(_args: ProcessArgs) -> i32 {
    i32::from(write_stderr_all(b"usage: rage-lab <command>\n").is_err()) + 2
}
