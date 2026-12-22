use carbyne_sys::os::wait::{wait_on_u32, wake_all};
use core::sync::atomic::{AtomicU32, Ordering};

/// Something happened: a counter that threads can sleep on until it moves.
///
/// Read [`Signal::current`] first, then look at whatever the signal announces, then wait. A signal
/// raised in between makes the wait return at once, so none is ever missed.
#[derive(Debug)]
pub(crate) struct Signal(AtomicU32);

impl Signal {
    pub(crate) const fn new() -> Self {
        Self(AtomicU32::new(0))
    }

    pub(crate) fn raise(&self) {
        let _ = self.0.fetch_add(1, Ordering::Release);
        // Waking only fails for bad addresses, which a reference cannot be.
        match wake_all(&self.0) {
            Ok(_) | Err(_) => {}
        }
    }

    pub(crate) fn current(&self) -> u32 {
        self.0.load(Ordering::Acquire)
    }

    /// Sleeps until the counter differs from `seen` or the time is up. May return early.
    pub(crate) fn wait(&self, seen: u32, nanos: Option<u64>) {
        match wait_on_u32(&self.0, seen, nanos) {
            Ok(()) | Err(_) => {}
        }
    }
}
