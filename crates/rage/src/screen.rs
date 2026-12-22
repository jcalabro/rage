use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use carbyne_sys::os::time::OsClockSource;
use rage_core::Position;
use rage_os::Disk;
use rage_search::{Host, Proof, Report, mate_distance};
use rage_tb::{Tables, Verdict};
use rage_uci::{Bound, Info, Score, Wdl, write_info};

use crate::output::{Reply, send};

/// Progress is shown at most this often, so that fast games do not drown in text.
const PAUSE_NANOS: u64 = 3_000_000;
/// Longer lines are cut when shown.
const SHOWN_MOVES: usize = 64;

/// Endgame tables and how to read them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Endings<'a> {
    pub tables: Tables<'a, Disk<'a>>,
    /// Whether a win that takes too long is a draw.
    pub fifty_moves: bool,
}

impl Endings<'_> {
    pub(crate) fn prove(&self, position: &Position) -> Option<Proof> {
        Some(match self.tables.verdict(position)? {
            Verdict::Win => Proof::Win,
            Verdict::SpoiltWin if !self.fifty_moves => Proof::Win,
            Verdict::Loss => Proof::Loss,
            Verdict::SavedLoss if !self.fifty_moves => Proof::Loss,
            Verdict::Draw | Verdict::SpoiltWin | Verdict::SavedLoss => Proof::Draw,
        })
    }
}

/// The clock of one search, where its progress goes, and what it can look up.
#[derive(Debug)]
pub(crate) struct Screen<'a> {
    endings: Option<&'a Endings<'a>>,
    clock: OsClockSource,
    start: u64,
    chess960: bool,
    show_wdl: bool,
    next: AtomicU64,
    showing: AtomicBool,
    /// Once set nothing more is shown: the answer has been given.
    muted: AtomicBool,
}

impl<'a> Screen<'a> {
    /// The clock starts now.
    pub(crate) fn new(
        clock: OsClockSource,
        endings: Option<&'a Endings<'a>>,
        chess960: bool,
        show_wdl: bool,
    ) -> Self {
        Self {
            endings,
            clock,
            start: clock.monotonic_nanos().unwrap_or(0),
            chess960,
            show_wdl,
            next: AtomicU64::new(PAUSE_NANOS),
            showing: AtomicBool::new(false),
            muted: AtomicBool::new(false),
        }
    }

    /// How to write castling.
    pub(crate) const fn chess960(&self) -> bool {
        self.chess960
    }

    pub(crate) fn mute(&self) {
        self.muted.store(true, Ordering::Release);
    }

    /// Adds one line of analysis to a reply.
    pub(crate) fn write(&self, reply: &mut Reply, report: &Report<'_>) {
        let bound = match (report.at_least, report.at_most) {
            (true, _) => Bound::Lower,
            (_, true) => Bound::Upper,
            _ => Bound::Exact,
        };
        let moves = report.moves;
        let info = Info {
            depth: report.depth.unsigned_abs(),
            selective_depth: u32::try_from(report.selective_depth).unwrap_or(0),
            line: report.line + 1,
            score: mate_distance(report.score).map_or(Score::Centipawns(report.score), Score::Mate),
            bound,
            wdl: self.show_wdl.then(|| chances(report.score)),
            nodes: report.nodes,
            millis: report.nanos / 1_000_000,
            hash_full: report.hash_full,
            tablebase_hits: report.tablebase_hits,
            moves: moves.get(..SHOWN_MOVES).unwrap_or(moves),
        };
        // One line always fits; when many are collected the last ones may not, and are left out.
        match write_info(reply, &info, self.chess960) {
            Ok(()) | Err(_) => {}
        }
    }
}

impl Host for Screen<'_> {
    fn prove(&self, position: &Position) -> Option<Proof> {
        self.endings?.prove(position)
    }

    fn nanos(&self) -> u64 {
        // The clock cannot fail once it has worked; if it does, time is up.
        self.clock
            .monotonic_nanos()
            .unwrap_or(u64::MAX)
            .saturating_sub(self.start)
    }

    fn report(&self, report: &Report<'_>) {
        if report.line == 0 {
            let due = report.nanos >= self.next.load(Ordering::Relaxed);
            self.showing.store(due, Ordering::Relaxed);
            if due {
                self.next
                    .store(report.nanos + PAUSE_NANOS, Ordering::Relaxed);
            }
        }
        if self.showing.load(Ordering::Relaxed) && !self.muted.load(Ordering::Acquire) {
            let mut reply = Reply::new();
            self.write(&mut reply, report);
            send(&reply);
        }
    }
}

/// A rough guess at the chances until there are games to fit a model to: a smooth curve through
/// even chances at zero.
fn chances(score: i32) -> Wdl {
    let curve = |shift: i32| {
        let x = score - shift;
        let half = 500 * x / (x.abs() + 150);
        u16::try_from((500 + half).clamp(0, 1000)).unwrap_or(0)
    };
    let win = curve(120);
    let loss = 1000 - curve(-120);
    Wdl {
        win,
        draw: 1000 - win - loss,
        loss,
    }
}
