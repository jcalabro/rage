//! The commands that make openings.

use core::fmt::Write as _;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use carbyne_sys::ProcessArgs;
use rage_core::{Position, Text};
use rage_data::{Analyst, Grower, Reach, random_line};
use rage_lab::{Random, flag, number};
use rage_nnue::{NETWORK_BYTES, Network, Neural};
use rage_os::{append_file, file_bytes, lazy_map};
use rage_search::{Classic, Evaluator};
use rage_tb::{BOOK_ENTRY, BookMove, book_header};

use crate::{MAX_THREADS, crowd, network, say};

/// Hash for each thread. It is cleared for every position, so it must fit the work.
const SMALL_HASH: usize = 1 << 20;
const LARGE_HASH: usize = 16 << 20;
/// What a thread notes for each move it finds: the entry, and which position it belongs to.
const NOTE: usize = BOOK_ENTRY + 4;

fn new_file(args: ProcessArgs) -> Result<&'static [u8], &'static str> {
    let out = flag(args, b"--out", 0).ok_or("--out is missing")?;
    if file_bytes(out).is_some() {
        return Err("this file exists already");
    }
    Ok(out)
}

fn centipawns(args: ProcessArgs, name: &[u8], default: usize) -> Result<i32, &'static str> {
    i32::try_from(number(args, name, default)?)
        .ok()
        .filter(|n| *n < 10_000)
        .ok_or("too many centipawns")
}

pub(crate) fn openings(args: ProcessArgs) -> Result<(), &'static str> {
    let out = new_file(args)?;
    let count = number(args, b"--count", 10_000)?;
    let threads = number(args, b"--threads", 32)?.clamp(1, MAX_THREADS);
    let seed = number(args, b"--seed", 1)? as u64;
    let reach = Reach {
        low: centipawns(args, b"--low", 80)?,
        high: centipawns(args, b"--high", 140)?,
        plies: number(args, b"--plies", 8)?.clamp(1, 40) as u64,
        nodes: number(args, b"--nodes", 100_000)?.max(100) as u64,
    };
    let page = args.page_size();
    let mut map = lazy_map(2 * NETWORK_BYTES + 4 * page, page, true)
        .ok()
        .ok_or("no memory")?;
    let network = network(args, &mut map.arena())?;
    let (begun, found) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let search = |analyst: &mut dyn FnMut(&mut Random) -> Option<Position>| {
        while found.load(Ordering::Relaxed) < count {
            let number = begun.fetch_add(1, Ordering::Relaxed) as u64;
            let mut random = Random::new(seed ^ number.wrapping_mul(0xd6e8_feb8_6659_fd93));
            let Some(position) = analyst(&mut random) else {
                continue;
            };
            if found.fetch_add(1, Ordering::Relaxed) >= count {
                break;
            }
            let mut line = Text::<128>::new();
            if writeln!(line, "{}", position.fen()).is_err() || !append_file(out, line.as_bytes()) {
                return false;
            }
        }
        true
    };
    let work = |_| {
        with_analyst(page, SMALL_HASH, network, |analyst| match analyst {
            Either::Classic(a) => search(&mut |random| random_line(a, &reach, random)),
            Either::Neural(a) => search(&mut |random| random_line(a, &reach, random)),
        })
    };
    let good = crowd(page, threads, work, || {});
    say(format_args!(
        "{} openings from {} random lines\n",
        found.load(Ordering::Relaxed).min(count),
        begun.load(Ordering::Relaxed)
    ));
    good.then_some(()).ok_or("a thread failed")
}

enum Either<'a, 'n> {
    Classic(&'a mut Analyst<'n, Classic>),
    Neural(&'a mut Analyst<'n, Neural<'n>>),
}

/// Sets up an analyst with the network, or without one.
#[expect(
    clippy::large_stack_frames,
    reason = "runs once per thread, on a large stack"
)]
fn with_analyst<F: FnOnce(Either<'_, '_>) -> bool>(
    page: usize,
    hash: usize,
    network: Option<Network<'_>>,
    work: F,
) -> bool {
    fn set_up<'a, E: Evaluator>(
        arena: &mut carbyne_alloc::Arena<'a>,
        hash: usize,
        evaluator: E,
    ) -> Option<Analyst<'a, E>> {
        Analyst::new(arena, hash, evaluator)
    }
    let Ok(mut memory) = Analyst::<Classic>::memory(hash, page) else {
        return false;
    };
    let mut arena = memory.arena();
    if let Some(network) = network {
        set_up(&mut arena, hash, Neural::new(network))
            .is_some_and(|mut a| work(Either::Neural(&mut a)))
    } else {
        set_up(&mut arena, hash, Classic::new()).is_some_and(|mut a| work(Either::Classic(&mut a)))
    }
}

/// The keys of all positions in the book so far.
struct Seen<'a> {
    slots: &'a mut [u64],
}

impl Seen<'_> {
    /// Returns whether the key is new.
    fn insert(&mut self, key: u64) -> bool {
        let count = self.slots.len();
        let first = usize::try_from(key % count.max(1) as u64).unwrap_or(0);
        for at in (first..count).chain(0..first) {
            match self.slots.get_mut(at) {
                Some(slot) if *slot == 0 => {
                    *slot = key;
                    return true;
                }
                Some(slot) if *slot == key => return false,
                _ => {}
            }
        }
        false
    }
}

pub(crate) fn book(args: ProcessArgs) -> Result<(), &'static str> {
    let out = new_file(args)?;
    let threads = number(args, b"--threads", 32)?.clamp(1, MAX_THREADS);
    let plies = number(args, b"--plies", 10)?;
    let most = number(args, b"--most", 20_000)?.clamp(1, 1 << 22);
    let width = number(args, b"--width", 4)?.clamp(1, 64);
    let margin = centipawns(args, b"--margin", 25)?;
    let nodes = number(args, b"--nodes", 200_000)?.max(100) as u64;
    let page = args.page_size();

    // Memory is only taken when it is used, so every thread may have room for everything.
    let notes = most * width * NOTE;
    let bytes = 2 * NETWORK_BYTES
        + most * size_of::<Position>()
        + 4 * most * size_of::<u64>()
        + most * width * BOOK_ENTRY
        + 16 * page;
    let mut map = lazy_map(bytes, page, true).ok().ok_or("no memory")?;
    let mut arena = map.arena();
    let network = network(args, &mut arena)?;
    let none = "not enough memory";
    let positions = arena
        .alloc_with(most, |_| Position::start())
        .ok()
        .ok_or(none)?;
    let mut seen = Seen {
        slots: arena.alloc_zeroed(4 * most).ok().ok_or(none)?,
    };
    let entries = arena
        .alloc_zeroed::<u8>(most * width * BOOK_ENTRY)
        .ok()
        .ok_or(none)?
        .as_chunks_mut::<BOOK_ENTRY>()
        .0;

    let _ = seen.insert(Position::start().key());
    let (mut from, mut to, mut stored) = (0, 1, 0);
    for ply in 0..plies {
        if from == to {
            break;
        }
        let mut memory = lazy_map(threads * (notes + page) + page, page, false)
            .ok()
            .ok_or(none)?;
        let mut arena = memory.arena();
        let counts = [const { AtomicU32::new(0) }; MAX_THREADS];
        let grower = Grower {
            level: positions.get(from..to).unwrap_or_default(),
            next: AtomicUsize::new(0),
            found: AtomicU32::new(0),
            width,
            margin,
            nodes,
        };
        // Each thread writes to its own part, as single bytes that threads may share.
        let shared = arena
            .alloc_zeroed::<carbyne_sys::sync::atomic::AtomicU32>(threads * notes / 4)
            .ok()
            .ok_or(none)?;
        let shared = &*shared;
        let work = |thread: usize| {
            let mine = shared
                .get(thread * notes / 4..(thread + 1) * notes / 4)
                .unwrap_or_default();
            let mut slots = mine.as_chunks::<{ NOTE / 4 }>().0.iter();
            let mut count = 0;
            let mut keep = |entry: BookMove, nth: usize| {
                let words = entry.to_bytes();
                let words = words
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|w| u32::from_le_bytes(*w));
                let nth = u32::try_from(nth).unwrap_or(u32::MAX);
                if let Some(slot) = slots.next() {
                    for (to, word) in slot.iter().zip(words.chain([nth])) {
                        to.store(word, Ordering::Relaxed);
                    }
                    count += 1;
                }
            };
            let good = with_analyst(page, LARGE_HASH, network, |analyst| {
                match analyst {
                    Either::Classic(a) => grower.work(a, &mut keep),
                    Either::Neural(a) => grower.work(a, &mut keep),
                }
                true
            });
            if let Some(slot) = counts.get(thread) {
                slot.store(count, Ordering::Release);
            }
            good
        };
        if !crowd(page, threads, work, || {}) {
            return Err("a thread failed");
        }
        // Collect the entries, and the positions they lead to.
        let mut end = to;
        for (thread, count) in counts.iter().enumerate().take(threads) {
            let count = usize::try_from(count.load(Ordering::Acquire)).unwrap_or(0);
            let mine = shared.get(thread * notes / 4..).unwrap_or_default();
            for note in mine.as_chunks::<{ NOTE / 4 }>().0.iter().take(count) {
                let mut bytes = [0; BOOK_ENTRY];
                for (to, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(note) {
                    *to = word.load(Ordering::Relaxed).to_le_bytes();
                }
                let nth = note.last().map_or(0, |n| n.load(Ordering::Relaxed));
                let nth = from + usize::try_from(nth).unwrap_or(0);
                if let Some(slot) = entries.get_mut(stored) {
                    *slot = bytes;
                    stored += 1;
                }
                let entry = BookMove::from_bytes(bytes);
                let Some(child) = positions.get(nth).map(|p| p.play(entry.best)) else {
                    continue;
                };
                if let Some(slot) = positions.get_mut(end)
                    && seen.insert(child.key())
                {
                    *slot = child;
                    end += 1;
                }
            }
        }
        say(format_args!(
            "ply {ply}: {} positions, {stored} moves so far\n",
            to - from
        ));
        (from, to) = (to, end);
    }
    let entries = entries.get_mut(..stored).unwrap_or_default();
    entries.sort_unstable_by_key(|e| {
        let entry = BookMove::from_bytes(*e);
        (
            entry.key,
            core::cmp::Reverse(entry.weight),
            entry.best.bits(),
        )
    });
    let body = entries.as_flattened();
    if append_file(out, &book_header(body)) && append_file(out, body) {
        Ok(())
    } else {
        Err("cannot write the book")
    }
}
