//! The engine binary.
#![no_std]
#![no_main]

use carbyne_sys::{Fd, ProcessArgs, os::fs, write_stdout_all};

carbyne_sys::entry!(main);

fn main(_args: ProcessArgs) -> i32 {
    let mut buf = [0_u8; 4096];
    let mut len = 0_usize;
    loop {
        let room = buf.get_mut(len..).unwrap_or_default();
        if room.is_empty() {
            len = 0;
            continue;
        }
        let Ok(got @ 1..) = fs::read(Fd::STDIN, room) else {
            return 0;
        };
        len += got;
        while let Some(end) = buf.iter().take(len).position(|b| *b == b'\n') {
            let reply: &[u8] = match buf.get(..end).unwrap_or_default().trim_ascii() {
                b"uci" => b"id name rage\nid author jcalabro\nuciok\n",
                b"isready" => b"readyok\n",
                b"quit" => return 0,
                _ => b"",
            };
            if write_stdout_all(reply).is_err() {
                return 0;
            }
            buf.copy_within(end + 1..len, 0);
            len -= end + 1;
        }
    }
}
