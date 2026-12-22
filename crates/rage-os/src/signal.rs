use carbyne_sys::os::wait::{wait_on_u32, wake_all};
use carbyne_sys::sync::atomic::{AtomicU32, Ordering};

/// Something happened: a counter that threads can sleep on until it moves.
///
/// Read [`Signal::current`] first, then look at whatever the signal announces, then wait. A signal
/// raised in between makes the wait return at once, so none is ever missed.
#[derive(Debug)]
pub struct Signal(AtomicU32);

impl Default for Signal {
    fn default() -> Self {
        Self::new()
    }
}

impl Signal {
    #[must_use]
    pub const fn new() -> Self {
        Self(AtomicU32::new(0))
    }

    /// Announces something and wakes every thread that waits.
    pub fn raise(&self) {
        let _ = self.0.fetch_add(1, Ordering::Release);
        // Waking only fails for bad addresses, which a reference cannot be.
        match wake_all(self.0.as_raw()) {
            Ok(_) | Err(_) => {}
        }
    }

    #[must_use]
    pub fn current(&self) -> u32 {
        self.0.load(Ordering::Acquire)
    }

    /// Sleeps until the counter differs from `seen` or the time is up. May return early.
    pub fn wait(&self, seen: u32, nanos: Option<u64>) {
        match wait_on_u32(self.0.as_raw(), seen, nanos) {
            Ok(()) | Err(_) => {}
        }
    }
}
