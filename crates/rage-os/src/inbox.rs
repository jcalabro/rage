use carbyne_sys::Fd;
use carbyne_sys::os::fs;
use carbyne_sys::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::Signal;

/// Lines longer than this are refused. A game of 100,000 moves still fits.
pub const LONGEST_LINE: usize = 1 << 20;
const READ_BYTES: usize = 1 << 16;

/// Standard input, read by a thread of its own so that a running search never misses a command.
///
/// One thread fills the ring and one empties it.
#[derive(Debug)]
pub struct Inbox<'a> {
    /// Eight bytes to a word. Only the writer changes words.
    ring: &'a [AtomicU64],
    /// Bytes ever written and ever taken.
    written: AtomicUsize,
    taken: AtomicUsize,
    closed: AtomicBool,
    signal: Signal,
    space: Signal,
}

impl<'a> Inbox<'a> {
    pub const fn new(ring: &'a [AtomicU64]) -> Self {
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
    pub const fn signal(&self) -> &Signal {
        &self.signal
    }

    /// Reads until the other side closes. Never returns while input is open.
    pub fn fill_from(&self, input: Fd) {
        let mut chunk = [0_u8; READ_BYTES];
        while let Ok(got @ 1..) = fs::read(input, &mut chunk) {
            self.push(chunk.get(..got).unwrap_or_default());
        }
        self.close();
    }

    /// Says that nothing more will come.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.signal.raise();
    }

    /// How many bytes fit.
    const fn room(&self) -> usize {
        self.ring.len() * 8
    }

    /// The word that holds the byte at `at`, and by how much the byte is shifted in it.
    fn cell(&self, at: usize) -> Option<(&AtomicU64, usize)> {
        let word = (at / 8).checked_rem(self.ring.len())?;
        Some((self.ring.get(word)?, at % 8 * 8))
    }

    /// Adds input, waiting while the ring is full. Only one thread may do this.
    pub fn push(&self, bytes: &[u8]) {
        let mut at = self.written.load(Ordering::Relaxed);
        for byte in bytes {
            loop {
                let seen = self.space.current();
                if at - self.taken.load(Ordering::Acquire) < self.room() {
                    break;
                }
                self.written.store(at, Ordering::Release);
                self.signal.raise();
                self.space.wait(seen, None);
            }
            if let Some((word, shift)) = self.cell(at) {
                let others = word.load(Ordering::Relaxed) & !(0xff << shift);
                word.store(others | (u64::from(*byte) << shift), Ordering::Relaxed);
            }
            at += 1;
        }
        self.written.store(at, Ordering::Release);
        self.signal.raise();
    }

    /// Moves input into `line` until it holds a whole line.
    pub fn read_line(&self, line: &mut Line<'_>) -> Read {
        line.start();
        let closed = self.closed.load(Ordering::Acquire);
        let end = self.written.load(Ordering::Acquire);
        let mut at = self.taken.load(Ordering::Relaxed);
        let mut complete = false;
        while at < end && !complete {
            let byte = self.cell(at).map_or(b'\n', |(word, shift)| {
                (word.load(Ordering::Relaxed) >> shift).to_le_bytes()[0]
            });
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
pub enum Read {
    Line,
    TooLong,
    Nothing,
    Closed,
}

/// A line being put together.
#[derive(Debug)]
pub struct Line<'a> {
    bytes: &'a mut [u8],
    len: usize,
    too_long: bool,
    done: bool,
}

impl<'a> Line<'a> {
    pub const fn new(bytes: &'a mut [u8]) -> Self {
        Self {
            bytes,
            len: 0,
            too_long: false,
            done: false,
        }
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or_default()
    }

    /// Replaces the content with a line from elsewhere.
    pub fn set(&mut self, text: &[u8]) {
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
