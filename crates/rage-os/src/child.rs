use carbyne_runtime::process::{ExecutableSpec, ProcessCommand, SpawnedChild, StdioSpec};
use carbyne_sys::os::{fs, signal};
use carbyne_sys::{Fd, ProcessArgs};

use crate::{close, lazy_map};

/// Room for the arguments and the environment of a child.
const SPAWN_BYTES: usize = 4 << 20;

/// Makes writing to a dead child fail instead of killing us. Threads started later inherit this.
pub fn ignore_broken_pipes() {
    use carbyne_sys::os::linux::{block_signals, sigset_from_signal_set};
    let pipe = signal::SignalSet::empty().with(signal::Signal::Pipe);
    match block_signals(sigset_from_signal_set(pipe)) {
        Ok(_) | Err(_) => {}
    }
}

/// A process we talk to through pipes. It is killed if the thread that started it ends.
#[derive(Debug)]
pub struct Child {
    process: SpawnedChild,
    input: Option<Fd>,
    output: Fd,
}

impl Child {
    /// Starts a program. Its error output goes where ours goes.
    #[must_use]
    pub fn start(args: ProcessArgs, path: &[u8], argv: &[&[u8]]) -> Option<Self> {
        let mut scratch = lazy_map(SPAWN_BYTES, args.page_size(), false).ok()?;
        let (their_input, input) = fs::pipe_cloexec().ok()?;
        let Ok((output, their_output)) = fs::pipe_cloexec() else {
            close(their_input);
            close(input);
            return None;
        };
        let process = ProcessCommand::new(ExecutableSpec::Path(path), argv)
            .inherit_env_from(args)
            .stdin(StdioSpec::Fd(their_input))
            .stdout(StdioSpec::Fd(their_output))
            .kill_on_parent_death(signal::Signal::Kill)
            .spawn_in(&mut scratch.arena());
        close(their_input);
        close(their_output);
        let Ok(process) = process else {
            close(input);
            close(output);
            return None;
        };
        Some(Self {
            process,
            input: Some(input),
            output,
        })
    }

    /// Sends text. If the child no longer listens nothing happens; reading from it will tell.
    pub fn send(&self, mut bytes: &[u8]) {
        while let Some(input) = self.input
            && !bytes.is_empty()
        {
            match fs::write(input, bytes) {
                Ok(sent @ 1..) => bytes = bytes.get(sent..).unwrap_or_default(),
                Ok(0) | Err(_) => return,
            }
        }
    }

    /// Tells the child that nothing more will come.
    pub fn close_input(&mut self) {
        if let Some(input) = self.input.take() {
            close(input);
        }
    }

    /// Where the child's output can be read.
    #[must_use]
    pub const fn output(&self) -> Fd {
        self.output
    }

    #[must_use]
    pub const fn pid(&self) -> u32 {
        self.process.child.pid()
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.close_input();
        close(self.output);
    }
}

/// Splits what a child writes into lines.
#[derive(Debug)]
pub struct Lines<const N: usize> {
    bytes: [u8; N],
    start: usize,
    end: usize,
}

impl<const N: usize> Default for Lines<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> Lines<N> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            bytes: [0; N],
            start: 0,
            end: 0,
        }
    }

    /// Waits for the next line. Returns nothing once the child has closed its output. Lines that
    /// do not fit the buffer come in pieces.
    pub fn next(&mut self, output: Fd) -> Option<&[u8]> {
        let mut scanned = 0;
        let (from, to) = loop {
            let waiting = self.bytes.get(self.start..self.end).unwrap_or_default();
            let found = waiting.iter().skip(scanned).position(|b| *b == b'\n');
            if let Some(at) = found {
                let from = self.start;
                self.start += scanned + at + 1;
                break (from, from + scanned + at);
            }
            scanned = waiting.len();
            if self.start > 0 {
                self.bytes.copy_within(self.start..self.end, 0);
                self.end -= self.start;
                self.start = 0;
            }
            if self.end == N {
                self.end = 0;
                break (0, N);
            }
            match fs::read(output, self.bytes.get_mut(self.end..)?) {
                Ok(got @ 1..) => self.end += got,
                Ok(0) | Err(_) => return None,
            }
        };
        Some(self.bytes.get(from..to)?.trim_ascii_end())
    }
}
