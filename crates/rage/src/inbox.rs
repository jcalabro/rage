use carbyne_sys::Fd;
use carbyne_sys::os::fs;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};

use rage_os::Signal;

/// Lines longer than this are refused. A game of 100,000 moves still fits.
pub(crate) const LONGEST_LINE: usize = 1 << 20;
const READ_BYTES: usize = 1 << 16;

/// Standard input, read by a thread of its own so that a running search never misses a command.
///
/// One thread fills the ring and one empties it.
#[derive(Debug)]
pub(crate) struct Inbox<'a> {
    ring: &'a [AtomicU8],
    /// Bytes ever written and ever taken.
    written: AtomicUsize,
    taken: AtomicUsize,
    closed: AtomicBool,
    signal: Signal,
    space: Signal,
}

impl<'a> Inbox<'a> {
    pub(crate) const fn new(ring: &'a [AtomicU8]) -> Self {
        Self {
            ring,
            written: AtomicUsize::new(0),
            taken: AtomicUsize::new(0),
            closed: AtomicBool::new(false),
            signal: Signal::new(),
            space: Signal::new(),
        }
    }

    /// Raised when there is something new to look at. The search raises it too, when it ends.
    pub(crate) const fn signal(&self) -> &Signal {
        &self.signal
    }

    /// Reads until the other side closes. Never returns while input is open.
    pub(crate) fn fill_from(&self, input: Fd) {
        let mut chunk = [0_u8; READ_BYTES];
        while let Ok(got @ 1..) = fs::read(input, &mut chunk) {
            self.push(chunk.get(..got).unwrap_or_default());
            self.signal.raise();
        }
        self.closed.store(true, Ordering::Release);
        self.signal.raise();
    }

    fn cell(&self, at: usize) -> Option<&AtomicU8> {
        self.ring.get(at.checked_rem(self.ring.len())?)
    }

    fn push(&self, bytes: &[u8]) {
        let mut at = self.written.load(Ordering::Relaxed);
        for byte in bytes {
            loop {
                let seen = self.space.current();
                if at - self.taken.load(Ordering::Acquire) < self.ring.len() {
                    break;
                }
                self.written.store(at, Ordering::Release);
                self.signal.raise();
                self.space.wait(seen, None);
            }
            if let Some(cell) = self.cell(at) {
                cell.store(*byte, Ordering::Relaxed);
            }
            at += 1;
        }
        self.written.store(at, Ordering::Release);
    }

    /// Moves input into `line` until it holds a whole line.
    pub(crate) fn read_line(&self, line: &mut Line<'_>) -> Read {
        line.start();
        let closed = self.closed.load(Ordering::Acquire);
        let end = self.written.load(Ordering::Acquire);
        let mut at = self.taken.load(Ordering::Relaxed);
        let mut complete = false;
        while at < end && !complete {
            let byte = self
                .cell(at)
                .map_or(b'\n', |cell| cell.load(Ordering::Relaxed));
            at += 1;
            complete = byte == b'\n';
            if !complete {
                line.add(byte);
            }
        }
        self.taken.store(at, Ordering::Release);
        self.space.raise();
        if complete {
            line.finish()
        } else if !closed {
            Read::Nothing
        } else if line.is_empty() {
            Read::Closed
        } else {
            line.finish()
        }
    }
}

/// The result of looking for a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Read {
    Line,
    TooLong,
    Nothing,
    Closed,
}

/// A line being put together.
#[derive(Debug)]
pub(crate) struct Line<'a> {
    bytes: &'a mut [u8],
    len: usize,
    too_long: bool,
    done: bool,
}

impl<'a> Line<'a> {
    pub(crate) const fn new(bytes: &'a mut [u8]) -> Self {
        Self {
            bytes,
            len: 0,
            too_long: false,
            done: false,
        }
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or_default()
    }

    /// Replaces the content with a line from elsewhere.
    pub(crate) fn set(&mut self, text: &[u8]) {
        self.done = true;
        self.start();
        for byte in text {
            self.add(*byte);
        }
        self.done = true;
    }

    const fn is_empty(&self) -> bool {
        self.len == 0 && !self.too_long
    }

    const fn start(&mut self) {
        if self.done {
            self.len = 0;
            self.too_long = false;
            self.done = false;
        }
    }

    fn add(&mut self, byte: u8) {
        match self.bytes.get_mut(self.len) {
            Some(slot) => {
                *slot = byte;
                self.len += 1;
            }
            None => self.too_long = true,
        }
    }

    const fn finish(&mut self) -> Read {
        self.done = true;
        if self.too_long {
            Read::TooLong
        } else {
            Read::Line
        }
    }
}
