//! Runs a match: many games at once, each on two engine processes of its own.

use core::fmt::Write as _;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use carbyne_runtime::thread::{ThreadConfig, ThreadStack, scope};
use carbyne_sys::os::time::OsClockSource;
use carbyne_sys::{ProcessArgs, write_stderr_all};
use rage_core::{Color, Text};
use rage_os::{Signal, append_file, lazy_stack};

use crate::book::Book;
use crate::game::{Ending, Referee};
use crate::player::{Player, Setup, Watchdog};
use crate::quiet::waited_so_far;
use crate::random::Random;
use crate::stats::{Bounds, Penta, Verdict, decide};

/// How many changes one batch may test.
pub const MAX_FACTORS: usize = 16;
const MAX_SLOTS: usize = 64;
const SLOT_STACK: usize = 1 << 20;
const TICK_NANOS: u64 = 200_000_000;

/// One change under test: an option with the value that turns it on and the one that turns it
/// off.
#[derive(Debug, Clone, Copy)]
pub struct Factor<'a> {
    pub name: &'a [u8],
    pub on: &'a [u8],
    pub off: Text<32>,
}

/// A match to be played.
///
/// Without factors `new` plays `old`. With factors both run the same program, and before every
/// pair of games each change is given at random to one side and withheld from the other. Every
/// game then says something about every change.
#[derive(Debug, Clone, Copy)]
pub struct Plan<'a> {
    pub new: Setup<'a>,
    pub old: Setup<'a>,
    pub book: Book<'a>,
    pub seed: u64,
    pub referee: Referee,
    pub factors: [Option<Factor<'a>>; MAX_FACTORS],
    /// Stop as soon as everything is decided. Without bounds all pairs are played.
    pub bounds: Option<Bounds>,
    pub slots: usize,
    /// Where to describe games that show a fault.
    pub faults: Option<&'a [u8]>,
    /// Seconds between progress reports; zero for none.
    pub progress: u64,
    /// Play a pair again if somebody waited for a processor for more than this many percent of
    /// its time, because then others were using the machine. A hundred or more never does.
    pub disturbed: u64,
}

/// What came out of a match.
#[derive(Debug, Clone, Copy)]
pub struct Report {
    pub results: [Penta; MAX_FACTORS],
    pub verdicts: [Verdict; MAX_FACTORS],
    pub pairs: u32,
    pub faults: u32,
    /// Pairs that were played again because of others, and faults that happened in them.
    pub replayed: u32,
    pub excused: u32,
    pub nanos: u64,
}

/// What the threads share.
struct Board<'a> {
    plan: &'a Plan<'a>,
    /// One word per pair: the half points of `new` plus one in the low byte, above it which
    /// factors were being tested. Zero until the pair is finished.
    pairs: &'a [AtomicU32],
    next: AtomicUsize,
    stop: AtomicBool,
    faults: AtomicU32,
    replayed: AtomicU32,
    excused: AtomicU32,
    /// Factors that are still open, and those that are settled and on for both sides.
    open: AtomicU32,
    kept: AtomicU32,
    signal: Signal,
}

/// Plays the match. `pairs` must be zeroed and as long as the most pairs to play.
pub fn run(args: ProcessArgs, plan: &Plan<'_>, pairs: &[AtomicU32]) -> Option<Report> {
    let clock = OsClockSource::from_args(args);
    let start = clock.monotonic_nanos().ok()?;
    let count = plan.factors.iter().flatten().count();
    let board = Board {
        plan,
        pairs,
        next: AtomicUsize::new(0),
        stop: AtomicBool::new(false),
        faults: AtomicU32::new(0),
        replayed: AtomicU32::new(0),
        excused: AtomicU32::new(0),
        open: AtomicU32::new((1 << count.max(1)) - 1),
        kept: AtomicU32::new(0),
        signal: Signal::new(),
    };
    let watchdogs = [const { [const { Watchdog::new() }; 2] }; MAX_SLOTS];
    let mut stacks: [Option<ThreadStack>; MAX_SLOTS] = [const { None }; MAX_SLOTS];
    let slots = plan.slots.clamp(1, MAX_SLOTS);
    for stack in stacks.iter_mut().take(slots) {
        *stack = lazy_stack(SLOT_STACK, args.page_size());
    }
    let working = AtomicUsize::new(0);
    let mut report = Report {
        results: [Penta::default(); MAX_FACTORS],
        verdicts: [Verdict::Undecided; MAX_FACTORS],
        pairs: 0,
        faults: 0,
        replayed: 0,
        excused: 0,
        nanos: 0,
    };
    scope(|s| {
        let mut handles = [const { None }; MAX_SLOTS];
        let slots = stacks.iter_mut().flatten().zip(&watchdogs);
        for ((stack, watchdog), handle) in slots.zip(&mut handles) {
            let (board, working) = (&board, &working);
            let _ = working.fetch_add(1, Ordering::Relaxed);
            *handle = s
                .spawn(stack, ThreadConfig::new(), move || {
                    play_pairs(args, board, watchdog);
                    let _ = working.fetch_sub(1, Ordering::Release);
                    board.signal.raise();
                })
                .ok();
            if handle.is_none() {
                let _ = working.fetch_sub(1, Ordering::Release);
            }
        }
        let mut shown = 0;
        loop {
            let seen = board.signal.current();
            let done = working.load(Ordering::Acquire) == 0;
            let now = clock.monotonic_nanos().unwrap_or(0);
            for watchdog in watchdogs.iter().flatten() {
                watchdog.check(now);
            }
            board.tally(&mut report, count.max(1));
            report.nanos = now.saturating_sub(start);
            let seconds = report.nanos / 1_000_000_000;
            if plan.progress > 0 && seconds >= shown + plan.progress {
                shown = seconds;
                show_progress(plan, &report, count);
            }
            if done {
                break;
            }
            board.signal.wait(seen, Some(TICK_NANOS));
            // Every finished pair wakes this thread; a short rest keeps it from being busy.
            rage_os::pause(TICK_NANOS / 10);
        }
    });
    report.faults = board.faults.load(Ordering::Relaxed);
    report.replayed = board.replayed.load(Ordering::Relaxed);
    report.excused = board.excused.load(Ordering::Relaxed);
    Some(report)
}

impl Board<'_> {
    /// Counts all finished pairs and settles what can be settled.
    fn tally(&self, report: &mut Report, factors: usize) {
        let mut results = [Penta::default(); MAX_FACTORS];
        let mut total = 0;
        let begun = self.next.load(Ordering::Relaxed).min(self.pairs.len());
        for (pair, word) in self.pairs.iter().take(begun).enumerate() {
            let word = word.load(Ordering::Acquire);
            if word == 0 {
                continue;
            }
            total += 1;
            let half_points = (word & 0xff) as usize - 1;
            let signs = self.signs(pair);
            for (k, result) in results.iter_mut().enumerate().take(factors) {
                if (word >> (8 + k)) & 1 != 0 {
                    let on = (signs >> k) & 1 != 0;
                    result.add(if on { half_points } else { 4 - half_points });
                }
            }
        }
        report.results = results;
        report.pairs = total;
        let Some(bounds) = &self.plan.bounds else {
            return;
        };
        for k in 0..factors {
            let (Some(verdict), Some(result)) = (report.verdicts.get_mut(k), results.get(k)) else {
                break;
            };
            if *verdict == Verdict::Undecided {
                *verdict = decide(result, bounds);
                if *verdict != Verdict::Undecided {
                    let _ = self.open.fetch_and(!(1 << k), Ordering::Relaxed);
                    if *verdict == Verdict::Accept {
                        let _ = self.kept.fetch_or(1 << k, Ordering::Relaxed);
                    }
                }
            }
        }
        if self.open.load(Ordering::Relaxed) == 0 {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Which factors `new` has turned on in a pair; `old` has the others. A plain match is one
    /// factor that `new` always has.
    fn signs(&self, pair: usize) -> u32 {
        if self.plan.factors.iter().flatten().count() == 0 {
            return u32::MAX;
        }
        let mixed = self.plan.seed ^ (pair as u64).wrapping_mul(0xd6e8_feb8_6659_fd93);
        (Random::new(mixed).next() >> 32) as u32
    }
}

/// One slot of the match: plays pairs until there are no more.
fn play_pairs(args: ProcessArgs, board: &Board<'_>, watchdogs: &[Watchdog; 2]) {
    let plan = board.plan;
    let [first, second] = watchdogs;
    let mut new = Player::new(args, &plan.new, first);
    let mut old = Player::new(args, &plan.old, second);
    let mut record = Text::new();
    let clock = OsClockSource::from_args(args);
    let mut again = None;
    while !board.stop.load(Ordering::Relaxed) {
        let pair = again
            .take()
            .unwrap_or_else(|| board.next.fetch_add(1, Ordering::Relaxed));
        let before = Look::now(clock, plan.disturbed);
        let (Some(word), Some((start, fen))) =
            (board.pairs.get(pair), plan.book.opening(pair, plan.seed))
        else {
            break;
        };
        let open = board.open.load(Ordering::Relaxed);
        let kept = board.kept.load(Ordering::Relaxed);
        let signs = board.signs(pair);
        let (mut half_points, mut faults) = (0, 0);
        for color in Color::ALL {
            if !(new.prepare() && old.prepare()) {
                say(format_args!("an engine does not start\n"));
                board.stop.store(true, Ordering::Relaxed);
                return;
            }
            for (k, factor) in plan.factors.iter().flatten().enumerate() {
                let active = (open >> k) & 1 != 0;
                let both = (kept >> k) & 1 != 0;
                let on = (signs >> k) & 1 != 0;
                give(&new, factor, if active { on } else { both });
                give(&old, factor, if active { !on } else { both });
            }
            let players = match color {
                Color::White => [&mut new, &mut old],
                Color::Black => [&mut old, &mut new],
            };
            let ending = plan.referee.play(fen, &start, players, &mut record);
            if ending.finish.is_fault() {
                faults += 1;
                describe(plan, ending, color, record.as_str());
            }
            half_points += match ending.winner {
                None => 1,
                Some(winner) if winner == color => 2,
                Some(_) => 0,
            };
        }
        // Whether a pair counts depends only on the machine, never on who won.
        if before.is_some_and(|look| look.disturbed(clock, plan.disturbed)) {
            let _ = board.replayed.fetch_add(1, Ordering::Relaxed);
            let _ = board.excused.fetch_add(faults, Ordering::Relaxed);
            again = Some(pair);
            continue;
        }
        let _ = board.faults.fetch_add(faults, Ordering::Relaxed);
        word.store((open << 8) | (half_points + 1), Ordering::Release);
        board.signal.raise();
    }
    new.quit();
    old.quit();
}

/// How long somebody has waited for a processor up to a moment.
#[derive(Debug, Clone, Copy)]
struct Look {
    waited: u64,
    nanos: u64,
}

impl Look {
    /// Nothing if nobody wants to know, or the system does not tell.
    fn now(clock: OsClockSource, limit: u64) -> Option<Self> {
        if limit >= 100 {
            return None;
        }
        Some(Self {
            waited: waited_so_far()?,
            nanos: clock.monotonic_nanos().ok()?,
        })
    }

    /// Whether the share of time since then was larger than so many percent.
    fn disturbed(self, clock: OsClockSource, percent: u64) -> bool {
        Self::now(clock, percent).is_some_and(|now| {
            let waited = now.waited.saturating_sub(self.waited).saturating_mul(1000);
            let passed = now.nanos.saturating_sub(self.nanos);
            waited.saturating_mul(100) > passed.saturating_mul(percent)
        })
    }
}

fn give(player: &Player<'_>, factor: &Factor<'_>, on: bool) {
    let mut option = Text::<96>::new();
    let name = str::from_utf8(factor.name).unwrap_or_default();
    let on_value = str::from_utf8(factor.on).unwrap_or_default();
    let value = if on { on_value } else { factor.off.as_str() };
    if write!(option, "{name}={value}").is_ok() {
        player.set_option(option.as_bytes());
    }
}

fn describe(plan: &Plan<'_>, ending: Ending, new_plays: Color, record: &str) {
    let side = |color| match color {
        Color::White => "white",
        Color::Black => "black",
    };
    let mut text = Text::<4608>::new();
    let wrote = writeln!(
        text,
        "{}, won by {}, new plays {}, after {} plies: {record}",
        ending.finish,
        ending.winner.map_or("nobody", side),
        side(new_plays),
        ending.plies
    );
    if wrote.is_ok() {
        say(format_args!("fault: {text}"));
        if let Some(path) = plan.faults
            && !append_file(path, text.as_bytes())
        {
            say(format_args!("cannot write the fault log\n"));
        }
    }
}

#[expect(clippy::cast_precision_loss, reason = "shown with few digits")]
fn show_progress(plan: &Plan<'_>, report: &Report, factors: usize) {
    let hours = report.nanos as f64 / 3.6e12;
    let games = report.pairs * 2;
    let rate = f64::from(games) / hours.max(1e-9);
    say(format_args!("{games} games, {rate:.0} an hour\n"));
    let names = plan.factors.iter().flatten();
    for k in 0..factors.max(1) {
        let (Some(result), Some(verdict)) = (report.results.get(k), report.verdicts.get(k)) else {
            break;
        };
        let name = names.clone().nth(k).map_or("new against old", |f| {
            str::from_utf8(f.name).unwrap_or_default()
        });
        let e = result.estimate();
        let ratio = plan.bounds.map_or(0.0, |b| result.log_ratio(b.low, b.high));
        say(format_args!(
            "  {name:28} {:+6.1} ± {:4.1} nElo  llr {ratio:+5.2}  {verdict}\n",
            e.nelo, e.nelo_margin
        ));
    }
}

fn say(what: core::fmt::Arguments<'_>) {
    let mut line = Text::<5120>::new();
    match line
        .write_fmt(what)
        .map(|()| write_stderr_all(line.as_bytes()))
    {
        Ok(_) | Err(_) => {}
    }
}
