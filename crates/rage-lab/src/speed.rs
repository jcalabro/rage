#![expect(
    clippy::cast_precision_loss,
    reason = "round counts and speeds stay far below 2^52"
)]

use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use carbyne_math::libm::{exp, ln, sqrt};
use carbyne_runtime::thread::{ThreadConfig, ThreadStack, scope};
use carbyne_sys::ProcessArgs;
use rage_os::{Child, Lines, lazy_stack};
use rage_uci::parse_int;

const MAX_LANES: usize = 16;
const MAX_ROUNDS: usize = 4096;

/// How much faster one program is than another.
#[derive(Debug, Clone, Copy)]
pub struct Speedup {
    /// Relative, so 0.02 is two per cent faster.
    pub gain: f64,
    /// The 95 % error margin of `gain`.
    pub margin: f64,
    pub rounds: usize,
    /// Nodes of each bench. They differ if the two do not search the same tree.
    pub nodes: [u64; 2],
}

/// Runs the bench of both programs in turn, in the order new, old, old, new, so that a slow drift
/// hits both alike. Every lane has a core of its own.
pub fn compare_speed(
    args: ProcessArgs,
    new: &[u8],
    old: &[u8],
    depth: &[u8],
    rounds: usize,
    lanes: usize,
) -> Option<Speedup> {
    let rounds = rounds.clamp(2, MAX_ROUNDS);
    let gains = [const { AtomicU64::new(0) }; MAX_ROUNDS];
    let nodes = [const { AtomicU64::new(0) }; 2];
    let next = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let mut stacks: [Option<ThreadStack>; MAX_LANES] = [const { None }; MAX_LANES];
    for stack in stacks.iter_mut().take(lanes.clamp(1, MAX_LANES)) {
        *stack = lazy_stack(256 << 10, args.page_size());
    }
    scope(|s| {
        let mut handles = [const { None }; MAX_LANES];
        for (lane, (stack, handle)) in stacks.iter_mut().flatten().zip(&mut handles).enumerate() {
            let work = || {
                // One round to warm up the caches of this core does not count.
                let _ = bench(args, new, depth);
                loop {
                    let round = next.fetch_add(1, Ordering::Relaxed);
                    let Some(slot) = gains.get(round).filter(|_| round < rounds) else {
                        break;
                    };
                    let (a, b) = (bench(args, new, depth), bench(args, old, depth));
                    let (c, d) = (bench(args, old, depth), bench(args, new, depth));
                    let (Some(a), Some(b), Some(c), Some(d)) = (a, b, c, d) else {
                        let _ = failed.fetch_add(1, Ordering::Relaxed);
                        break;
                    };
                    nodes[0].store(a.nodes, Ordering::Relaxed);
                    nodes[1].store(b.nodes, Ordering::Relaxed);
                    let gain = (ln(a.speed) + ln(d.speed) - ln(b.speed) - ln(c.speed)) / 2.0;
                    slot.store(gain.to_bits(), Ordering::Relaxed);
                }
            };
            let core = u16::try_from(lane).ok().and_then(ThreadConfig::pinned);
            *handle = s.spawn(stack, core.unwrap_or_default(), work).ok();
        }
    });
    if failed.load(Ordering::Relaxed) > 0 {
        return None;
    }
    let mut sorted = [0.0; MAX_ROUNDS];
    let sorted = sorted.get_mut(..rounds)?;
    for (slot, gain) in sorted.iter_mut().zip(&gains) {
        *slot = f64::from_bits(gain.load(Ordering::Relaxed));
    }
    sorted.sort_unstable_by(f64::total_cmp);
    // Interruptions only ever slow a run down, so the extremes say little: drop a tenth of the
    // rounds at each end and correct the error for it.
    let cut = rounds / 10;
    let kept = sorted.get(cut..rounds - cut)?;
    let count = kept.len() as f64;
    let mean = kept.iter().sum::<f64>() / count;
    let (low, high) = (*kept.first()?, *kept.last()?);
    let spread: f64 = sorted
        .iter()
        .map(|g| {
            let g = g.clamp(low, high) - mean;
            g * g
        })
        .sum::<f64>()
        / (rounds - 1) as f64;
    let error = sqrt(spread) / ((1.0 - 2.0 * cut as f64 / rounds as f64) * sqrt(rounds as f64));
    Some(Speedup {
        gain: exp(mean) - 1.0,
        margin: 2.0 * error * exp(mean),
        rounds,
        nodes: [
            nodes[0].load(Ordering::Relaxed),
            nodes[1].load(Ordering::Relaxed),
        ],
    })
}

struct Bench {
    nodes: u64,
    speed: f64,
}

/// Runs `program bench depth` and reads `N nodes S nps`.
fn bench(args: ProcessArgs, program: &[u8], depth: &[u8]) -> Option<Bench> {
    let child = Child::start(args, program, &[program, b"bench", depth])?;
    let mut lines = Lines::<4096>::new();
    let line = lines.next(child.output())?;
    let mut words = line.split(|b| *b == b' ');
    let nodes = words.next().and_then(parse_int)?;
    let speed = words.nth(1).and_then(parse_int)?;
    Some(Bench {
        nodes: u64::try_from(nodes).ok()?,
        speed: speed.max(1) as f64,
    })
}
