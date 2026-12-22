//! Keeps the engine answering even if it crashes.
//!
//! The process the GUI starts does not search. It runs the real engine as a child, passes text
//! both ways, and remembers just enough to carry on: the options and the last position. If the
//! child dies, the supervisor plays the best move the child had shown, or a sensible legal one,
//! and starts a new child in the same state.

use carbyne_sys::sync::atomic::AtomicU64 as Word;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use carbyne_runtime::thread::{ThreadConfig, scope};
use carbyne_sys::os::fs;
use carbyne_sys::{Fd, ProcessArgs, write_stdout_all};
use rage_core::{MoveList, Text};
use rage_uci::{Command, ParseError, parse, write_best_move};

use crate::output::{Reply, say, send};
use crate::setup::{Game, quick_move, words};
use rage_os::{Child, Signal, ignore_broken_pipes, lazy_map, lazy_stack, pause};
use rage_os::{Inbox, LONGEST_LINE, Line, Read};

const STACK: usize = 256 << 10;
const OPTION_BYTES: usize = 1 << 16;
const BATCH: usize = 1 << 16;
/// How long the child may take to leave after it was told to quit.
const FAREWELL_NANOS: u64 = 2_000_000_000;

/// Runs the engine under supervision. Returns nothing if no child can be started at all, in
/// which case the caller can still run the engine unsupervised.
pub(crate) fn run(args: ProcessArgs) -> Option<i32> {
    let page = args.page_size();
    let mut map = lazy_map(3 * LONGEST_LINE + OPTION_BYTES + 5 * page, page, false).ok()?;
    let mut arena = map.arena();
    let ring = arena.alloc_zeroed::<Word>(LONGEST_LINE / 8).ok()?;
    let line = arena.alloc_zeroed::<u8>(LONGEST_LINE).ok()?;
    let mut journal = Journal {
        options: Memo::new(arena.alloc_zeroed::<u8>(OPTION_BYTES).ok()?),
        position: Memo::new(arena.alloc_zeroed::<u8>(LONGEST_LINE).ok()?),
        chess960: false,
    };
    let mut reader_stack = lazy_stack(STACK, page)?;
    let mut relay_stack = lazy_stack(STACK, page)?;
    // Writing to a dead child must fail, not kill us.
    ignore_broken_pipes();
    let mut child = start(args)?;
    let inbox = Inbox::new(ring);
    scope(|s| {
        let reader = s.spawn(&mut reader_stack, ThreadConfig::new(), || {
            inbox.fill_from(Fd::STDIN);
        });
        if reader.is_err() {
            return None;
        }
        let mut line = Line::new(line);
        let debts = Debts::new();
        let mut failures = 0_u32;
        loop {
            let gone = AtomicBool::new(false);
            let answers = debts.answers.load(Ordering::Relaxed);
            let leaving = scope(|s| {
                let output = child.output();
                let (debts, gone, signal) = (&debts, &gone, inbox.signal());
                let relay = s.spawn(&mut relay_stack, ThreadConfig::new(), move || {
                    relay(output, debts);
                    gone.store(true, Ordering::Release);
                    signal.raise();
                });
                if relay.is_err() {
                    return true;
                }
                let leaving = forward(&inbox, &mut line, &child, &mut journal, debts, gone);
                if leaving {
                    // Closing its input tells the child to stop, answer and leave.
                    child.close_input();
                    await_flag(gone, inbox.signal());
                    if !gone.load(Ordering::Acquire) {
                        carbyne_sys::exit(0);
                    }
                }
                leaving
            });
            if leaving {
                carbyne_sys::exit(0);
            }
            // Slow down if the child keeps dying without ever saying anything useful.
            let useful = debts.answers.load(Ordering::Relaxed) != answers;
            failures = if useful { 0 } else { failures + 1 };
            journal.settle(&debts);
            loop {
                back_off(failures);
                if let Some(next) = start(args) {
                    child = next;
                    break;
                }
                failures += 1;
            }
            journal.replay(&child, &debts);
        }
    })
}

/// Waits a little longer after every failure in a row, up to about a second.
fn back_off(failures: u32) {
    if failures > 1 {
        pause(1_000_000 << failures.min(10));
    }
}

fn start(args: ProcessArgs) -> Option<Child> {
    Child::start(args, b"/proc/self/exe", &[b"rage-chess", b"--worker"])
}

fn await_flag(flag: &AtomicBool, signal: &Signal) {
    let step = FAREWELL_NANOS / 20;
    for _ in 0..20 {
        let seen = signal.current();
        if flag.load(Ordering::Acquire) {
            return;
        }
        signal.wait(seen, Some(step));
    }
}

/// What the child still owes the GUI, and what it has shown so far.
struct Debts {
    moves: AtomicU32,
    ready: AtomicU32,
    uci: AtomicU32,
    /// The first move of the last line shown, as text.
    shown: AtomicU64,
    /// Everything ever answered, to tell a useful child from a hopeless one.
    answers: AtomicU32,
    /// Whether the child's output stopped in the middle of a line.
    torn: AtomicBool,
}

impl Debts {
    const fn new() -> Self {
        Self {
            moves: AtomicU32::new(0),
            ready: AtomicU32::new(0),
            uci: AtomicU32::new(0),
            shown: AtomicU64::new(0),
            answers: AtomicU32::new(0),
            torn: AtomicBool::new(false),
        }
    }

    /// Notes what a line of the child's output settles.
    fn note(&self, line: &[u8]) {
        let owed = match words(line).next() {
            Some(b"info") => {
                if let Some(m) = words(line).skip_while(|w| *w != b"pv").nth(1) {
                    self.shown.store(pack(m), Ordering::Relaxed);
                }
                return;
            }
            Some(b"bestmove") => &self.moves,
            Some(b"readyok") => &self.ready,
            Some(b"uciok") => &self.uci,
            _ => return,
        };
        let less = |n: u32| n.checked_sub(1);
        match owed.try_update(Ordering::AcqRel, Ordering::Acquire, less) {
            Ok(_) | Err(_) => {}
        }
        let _ = self.answers.fetch_add(1, Ordering::Relaxed);
    }
}

fn pack(text: &[u8]) -> u64 {
    let mut bytes = [0; 8];
    for (slot, byte) in bytes.iter_mut().zip(text) {
        *slot = *byte;
    }
    u64::from_le_bytes(bytes)
}

/// Passes everything the child says to the GUI until the child is gone.
fn relay(output: Fd, debts: &Debts) {
    let mut chunk = [0_u8; 16 << 10];
    let mut line = Text::<256>::new();
    while let Ok(got @ 1..) = fs::read(output, &mut chunk) {
        let text = chunk.get(..got).unwrap_or_default();
        for byte in text {
            if *byte == b'\n' {
                debts.note(line.as_bytes());
                line.clear();
            } else {
                // Only the start of a long line matters: the first move of its variation.
                line.push(*byte);
            }
        }
        match write_stdout_all(text) {
            Ok(()) | Err(_) => {}
        }
    }
    debts
        .torn
        .store(!line.as_bytes().is_empty(), Ordering::Release);
}

/// Passes commands to the child until it dies or the GUI is done. Returns whether to leave.
fn forward(
    inbox: &Inbox<'_>,
    line: &mut Line<'_>,
    child: &Child,
    journal: &mut Journal<'_>,
    debts: &Debts,
    gone: &AtomicBool,
) -> bool {
    let mut batch = [0_u8; BATCH];
    let mut len = 0;
    loop {
        let seen = inbox.signal().current();
        if gone.load(Ordering::Acquire) {
            return false;
        }
        match inbox.read_line(line) {
            Read::Line => {}
            Read::TooLong => {
                say(format_args!("info string line too long\n"));
                continue;
            }
            Read::Nothing => {
                child.send(batch.get(..len).unwrap_or_default());
                len = 0;
                inbox.signal().wait(seen, None);
                continue;
            }
            Read::Closed => {
                child.send(batch.get(..len).unwrap_or_default());
                return true;
            }
        }
        let text = line.as_bytes();
        let quit = journal.record(text, debts);
        // Commands that arrive together travel together.
        if len + text.len() >= BATCH {
            child.send(batch.get(..len).unwrap_or_default());
            len = 0;
        }
        if let Some(room) = batch.get_mut(len..=len + text.len()) {
            for (slot, byte) in room.iter_mut().zip(text.iter().chain(b"\n")) {
                *slot = *byte;
            }
            len += text.len() + 1;
        } else {
            child.send(text);
            child.send(b"\n");
        }
        if quit {
            child.send(batch.get(..len).unwrap_or_default());
            return true;
        }
    }
}

/// Text we may have to repeat to a new child.
struct Memo<'a> {
    bytes: &'a mut [u8],
    len: usize,
}

impl<'a> Memo<'a> {
    const fn new(bytes: &'a mut [u8]) -> Self {
        Self { bytes, len: 0 }
    }

    fn as_bytes(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or_default()
    }

    const fn clear(&mut self) {
        self.len = 0;
    }

    /// Adds a line, newline included, if there is room.
    fn add(&mut self, line: &[u8]) {
        if let Some(room) = self.bytes.get_mut(self.len..=self.len + line.len()) {
            for (slot, byte) in room.iter_mut().zip(line.iter().chain(b"\n")) {
                *slot = *byte;
            }
            self.len += line.len() + 1;
        }
    }

    /// Drops the line that starts at `at`.
    fn cut(&mut self, at: usize, len: usize) {
        self.bytes.copy_within(at + len..self.len, at);
        self.len -= len;
    }
}

/// What a new child has to be told.
struct Journal<'a> {
    options: Memo<'a>,
    position: Memo<'a>,
    chess960: bool,
}

impl Journal<'_> {
    /// Notes a command on its way to the child. Returns whether it ends the session.
    fn record(&mut self, line: &[u8], debts: &Debts) -> bool {
        let owe = |debt: &AtomicU32| {
            let _ = debt.fetch_add(1, Ordering::AcqRel);
        };
        match parse(line) {
            Ok(Command::Go(_)) => {
                debts.shown.store(0, Ordering::Relaxed);
                owe(&debts.moves);
            }
            Ok(Command::IsReady) => owe(&debts.ready),
            Ok(Command::Uci) => owe(&debts.uci),
            Ok(Command::Position { .. }) | Err(ParseError::MissingPosition) => {
                self.position.clear();
                self.position.add(line);
            }
            Ok(Command::SetOption { name, value }) => {
                if name.eq_ignore_ascii_case(b"UCI_Chess960") {
                    self.chess960 = value.eq_ignore_ascii_case(b"true");
                }
                self.remember_option(name, line);
            }
            Ok(Command::Quit) => return true,
            Ok(_) | Err(_) => {}
        }
        false
    }

    /// Keeps only the last value of every option.
    fn remember_option(&mut self, name: &[u8], line: &[u8]) {
        let mut at = 0;
        while let Some(rest) = self.options.as_bytes().get(at..).filter(|r| !r.is_empty()) {
            let len = rest.iter().position(|b| *b == b'\n').unwrap_or(0);
            let old = parse(rest.get(..len).unwrap_or_default());
            let same = matches!(old, Ok(Command::SetOption { name: old, .. })
                if old.eq_ignore_ascii_case(name));
            if same {
                self.options.cut(at, len + 1);
            } else {
                at += len + 1;
            }
        }
        self.options.add(line);
    }

    /// Gives the answers a dead child still owed.
    fn settle(&self, debts: &Debts) {
        if debts.torn.swap(false, Ordering::AcqRel) {
            say(format_args!("\n"));
        }
        say(format_args!(
            "info string the engine failed and was restarted\n"
        ));
        let open = debts.moves.swap(0, Ordering::AcqRel);
        for _ in 0..open {
            self.answer(debts.shown.load(Ordering::Relaxed));
        }
    }

    fn answer(&self, shown: u64) {
        let game = match parse(self.position.as_bytes()) {
            Ok(Command::Position { fen, moves }) => Game::read(fen, moves).ok(),
            // Nothing was ever set up, so it is the starting position. A bad setup has no move.
            _ if self.position.as_bytes().is_empty() => Some(Game::start()),
            _ => None,
        };
        let mut reply = Reply::new();
        let best = game.map(|game| {
            let shown = shown.to_le_bytes();
            let text = shown.split(|b| *b == 0).next().unwrap_or_default();
            let legal = MoveList::legal(&game.position);
            game.position
                .parse_uci(text)
                .filter(|m| legal.as_slice().contains(m))
                .unwrap_or_else(|| quick_move(&game.position))
        });
        let best = best.unwrap_or_default();
        match write_best_move(&mut reply, best, rage_core::Move::NONE, self.chess960) {
            Ok(()) | Err(_) => send(&reply),
        }
    }

    /// Brings a new child to where the old one was, and lets it answer what needs no search.
    fn replay(&self, child: &Child, debts: &Debts) {
        child.send(self.options.as_bytes());
        child.send(self.position.as_bytes());
        for _ in 0..debts.uci.load(Ordering::Acquire) {
            child.send(b"uci\n");
        }
        for _ in 0..debts.ready.load(Ordering::Acquire) {
            child.send(b"isready\n");
        }
    }
}
