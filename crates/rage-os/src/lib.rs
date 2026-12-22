//! What both the engine and the lab need from the operating system: memory that costs nothing
//! until used, wake-ups, files, and child processes to talk to.
#![no_std]
#![forbid(unsafe_code)]

mod child;
mod file;
mod inbox;
mod memory;
mod signal;

pub use child::{Child, Lines, ignore_broken_pipes};
pub use file::{append_file, file_bytes, read_file};
pub use inbox::{Inbox, LONGEST_LINE, Line, Read};
pub use memory::{available_bytes, lazy_map, lazy_stack};
pub use signal::Signal;

use carbyne_sys::Fd;
use carbyne_sys::os::fs;

/// Closes a file. There is nothing to be done if that fails.
pub fn close(fd: Fd) {
    match fs::close(fd) {
        Ok(()) | Err(_) => {}
    }
}

/// Sleeps for about this long.
pub fn pause(nanos: u64) {
    let never = Signal::new();
    never.wait(never.current(), Some(nanos));
}
