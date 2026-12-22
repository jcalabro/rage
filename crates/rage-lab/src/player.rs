use core::fmt::{self, Write as _};
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use carbyne_sys::ProcessArgs;
use carbyne_sys::os::signal::{Signal, send_to_process};
use carbyne_sys::os::time::OsClockSource;
use rage_core::Text;
use rage_os::{Child, Lines};
use rage_uci::parse_int;

/// How to run an engine: its path, an extra argument, and options as `Name=Value`.
#[derive(Debug, Clone, Copy)]
pub struct Setup<'a> {
    pub path: &'a [u8],
    pub argument: Option<&'a [u8]>,
    pub options: [Option<&'a [u8]>; 16],
    /// Nodes for every move, whatever the other side gets.
    pub nodes: Option<u64>,
}

impl<'a> Setup<'a> {
    #[must_use]
    pub const fn new(path: &'a [u8]) -> Self {
        Self {
            path,
            argument: None,
            options: [None; 16],
            nodes: None,
        }
    }

    /// Adds an option. Returns false if there are too many.
    pub fn add_option(&mut self, option: &'a [u8]) -> bool {
        let free = self.options.iter_mut().find(|slot| slot.is_none());
        free.map(|slot| *slot = Some(option)).is_some()
    }
}

/// Kills engines that do not answer in time, because reading from them cannot time out.
#[derive(Debug)]
pub struct Watchdog {
    pid: AtomicU32,
    /// When to lose patience, on the monotonic clock; zero for never.
    deadline: AtomicU64,
}

impl Default for Watchdog {
    fn default() -> Self {
        Self::new()
    }
}

impl Watchdog {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            pid: AtomicU32::new(0),
            deadline: AtomicU64::new(0),
        }
    }

    fn arm(&self, pid: u32, deadline: u64) {
        self.pid.store(pid, Ordering::Relaxed);
        self.deadline.store(deadline, Ordering::Release);
    }

    fn disarm(&self) {
        self.deadline.store(0, Ordering::Release);
    }

    /// Kills the engine if it is overdue.
    pub fn check(&self, now: u64) {
        let deadline = self.deadline.load(Ordering::Acquire);
        if deadline != 0 && now > deadline {
            self.disarm();
            match send_to_process(self.pid.load(Ordering::Relaxed), Signal::Kill) {
                Ok(()) | Err(_) => {}
            }
        }
    }
}

/// How long an engine may take for anything but thinking.
const PATIENCE: u64 = 20_000_000_000;

/// What an engine said when it moved.
#[derive(Debug, Clone, Copy)]
pub struct Reply {
    /// The move as the engine wrote it; empty if the engine died instead of answering.
    pub text: Text<8>,
    /// Its last score in centipawns, from its own point of view.
    pub score: Option<i32>,
    pub nodes: u64,
    /// How long the answer took by its own account.
    pub millis: u64,
    /// How long we waited for it.
    pub nanos: u64,
}

/// An engine that plays.
pub struct Player<'a> {
    args: ProcessArgs,
    clock: OsClockSource,
    setup: Setup<'a>,
    watchdog: &'a Watchdog,
    child: Option<Child>,
    lines: Lines<{ 16 << 10 }>,
}

impl fmt::Debug for Player<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Player").finish_non_exhaustive()
    }
}

impl<'a> Player<'a> {
    #[must_use]
    pub fn new(args: ProcessArgs, setup: &Setup<'a>, watchdog: &'a Watchdog) -> Self {
        Self {
            args,
            clock: OsClockSource::from_args(args),
            setup: *setup,
            watchdog,
            child: None,
            lines: Lines::new(),
        }
    }

    fn now(&self) -> u64 {
        self.clock.monotonic_nanos().unwrap_or(0)
    }

    /// The engine's own node limit, if it has one.
    #[must_use]
    pub const fn nodes(&self) -> Option<u64> {
        self.setup.nodes
    }

    /// Whether the engine is running.
    #[must_use]
    pub const fn is_up(&self) -> bool {
        self.child.is_some()
    }

    /// Starts the engine if it is not running and gets it ready for a new game.
    pub fn prepare(&mut self) -> bool {
        if self.child.is_none() && !self.start() {
            return false;
        }
        self.tell(b"ucinewgame\n");
        self.sync()
    }

    fn start(&mut self) -> bool {
        self.lines = Lines::new();
        let argument = self.setup.argument.unwrap_or_default();
        let argv = [self.setup.path, argument];
        let argv = if argument.is_empty() {
            &argv[..1]
        } else {
            &argv
        };
        self.child = Child::start(self.args, self.setup.path, argv);
        self.tell(b"uci\n");
        if !self.await_line(b"uciok") {
            return false;
        }
        for option in self.setup.options.iter().flatten() {
            self.set_option(option);
        }
        true
    }

    /// Sets an option given as `Name=Value`.
    pub fn set_option(&self, option: &[u8]) {
        let at = option.iter().position(|b| *b == b'=');
        let (name, value) = at.map_or((Some(option), None), |at| {
            (option.get(..at), option.get(at + 1..))
        });
        self.tell(b"setoption name ");
        self.tell(name.unwrap_or_default());
        if let Some(value) = value {
            self.tell(b" value ");
            self.tell(value);
        }
        self.tell(b"\n");
    }

    /// Sends text to the engine, if it still runs.
    pub fn tell(&self, text: &[u8]) {
        if let Some(child) = &self.child {
            child.send(text);
        }
    }

    /// Waits until the engine has done everything asked so far.
    pub fn sync(&mut self) -> bool {
        self.tell(b"isready\n");
        self.await_line(b"readyok")
    }

    fn await_line(&mut self, wanted: &[u8]) -> bool {
        let deadline = self.now() + PATIENCE;
        let Some(child) = &self.child else {
            return false;
        };
        self.watchdog.arm(child.pid(), deadline);
        let found = loop {
            match self.lines.next(child.output()) {
                Some(line) if line == wanted => break true,
                Some(_) => {}
                None => break false,
            }
        };
        self.watchdog.disarm();
        if !found {
            self.child = None;
        }
        found
    }

    /// Sends the position and the search command, and waits for the move. `limit` is how long
    /// the engine may take before it is killed.
    pub fn think(&mut self, position: &[u8], go: &[u8], limit: u64) -> Reply {
        let mut reply = Reply {
            text: Text::new(),
            score: None,
            nodes: 0,
            millis: 0,
            nanos: 0,
        };
        let Some(child) = &self.child else {
            return reply;
        };
        let start = self.clock.monotonic_nanos().unwrap_or(0);
        self.watchdog.arm(child.pid(), start.saturating_add(limit));
        child.send(position);
        child.send(go);
        let answered = loop {
            let Some(line) = self.lines.next(child.output()) else {
                break false;
            };
            let mut words = line.split(|b| *b == b' ').filter(|w| !w.is_empty());
            match words.next() {
                Some(b"bestmove") => {
                    for byte in words.next().unwrap_or_default().iter().take(8) {
                        reply.text.push(*byte);
                    }
                    break true;
                }
                Some(b"info") => read_info(words, &mut reply),
                _ => {}
            }
        };
        reply.nanos = self
            .clock
            .monotonic_nanos()
            .unwrap_or(0)
            .saturating_sub(start);
        self.watchdog.disarm();
        if !answered {
            self.child = None;
        }
        reply
    }

    /// Asks the engine to leave.
    pub fn quit(&mut self) {
        self.tell(b"quit\n");
        self.child = None;
    }

    /// The default value the engine lists for an option.
    pub fn default_of(&mut self, name: &[u8]) -> Option<Text<32>> {
        self.tell(b"uci\n");
        let output = self.child.as_ref()?.output();
        let mut found = None;
        loop {
            let line = self.lines.next(output)?;
            if line == b"uciok" {
                return found;
            }
            let Some(rest) = line.strip_prefix(b"option name ") else {
                continue;
            };
            let Some(rest) = rest
                .strip_prefix(name)
                .and_then(|r| r.strip_prefix(b" type "))
            else {
                continue;
            };
            let mut words = rest.split(|b| *b == b' ').skip_while(|w| *w != b"default");
            let mut text = Text::new();
            for byte in words.nth(1).unwrap_or_default() {
                text.push(*byte);
            }
            found = Some(text);
        }
    }
}

fn read_info<'l>(mut words: impl Iterator<Item = &'l [u8]>, reply: &mut Reply) {
    while let Some(word) = words.next() {
        match word {
            b"score" => {
                let kind = words.next();
                let value = words.next().and_then(parse_int);
                let value = value.and_then(|v| i32::try_from(v).ok());
                reply.score = match (kind, value) {
                    (Some(b"cp"), Some(v)) => Some(v),
                    (Some(b"mate"), Some(v)) if v > 0 => Some(30_000 - v),
                    (Some(b"mate"), Some(v)) => Some(-30_000 - v),
                    _ => reply.score,
                };
            }
            b"nodes" => {
                let value = words.next().and_then(parse_int).unwrap_or(0);
                reply.nodes = u64::try_from(value).unwrap_or(0);
            }
            b"time" => {
                let value = words.next().and_then(parse_int).unwrap_or(0);
                reply.millis = u64::try_from(value).unwrap_or(0);
            }
            b"pv" | b"string" => return,
            _ => {}
        }
    }
}

/// Writes a limit in the form of a `go` command.
pub(crate) fn write_go(
    out: &mut Text<128>,
    clocks: [i64; 2],
    increment: i64,
    nodes: Option<u64>,
) -> fmt::Result {
    out.clear();
    if let Some(nodes) = nodes {
        return writeln!(out, "go nodes {nodes}");
    }
    let [white, black] = clocks.map(|nanos| nanos.max(0) / 1_000_000);
    let increment = increment / 1_000_000;
    writeln!(
        out,
        "go wtime {white} btime {black} winc {increment} binc {increment}"
    )
}
