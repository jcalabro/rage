use core::fmt::{self, Write as _};

use carbyne_sys::write_stdout_all;
use rage_core::Text;

/// Room for the longest reply we send. Pipes deliver writes up to this size in one piece, so
/// lines from different threads never mix.
pub(crate) const REPLY_BYTES: usize = 4096;

/// Text on its way to the GUI.
pub(crate) type Reply = Text<REPLY_BYTES>;

/// Formats one reply and sends it. If nobody is listening any more there is nobody to tell.
pub(crate) fn say(what: fmt::Arguments<'_>) {
    let mut reply = Reply::new();
    // A reply that does not fit is cut; everything of unbounded length is limited by its writer.
    match reply.write_fmt(what) {
        Ok(()) | Err(fmt::Error) => send(&reply),
    }
}

pub(crate) fn send(reply: &Reply) {
    match write_stdout_all(reply.as_bytes()) {
        Ok(()) | Err(_) => {}
    }
}
