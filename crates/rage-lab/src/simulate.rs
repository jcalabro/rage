use core::sync::atomic::{AtomicU64, Ordering};

use carbyne_runtime::thread::{ThreadConfig, ThreadStack, scope};
use carbyne_sys::ProcessArgs;
use rage_os::lazy_stack;

use crate::random::Random;
use crate::stats::{Bounds, Penta, Verdict, decide, shares_for};

const WORKERS: usize = 32;
/// Pairs between looks at the result, about what finishes between two looks in a real match.
const STEP: u32 = 16;

/// How a sequential test behaves when the true difference is known.
#[derive(Debug, Clone, Copy)]
pub struct Behaviour {
    /// The share of tests that accepted the change.
    pub accepted: f64,
    pub mean_games: f64,
}

/// Plays `trials` imaginary matches with a true difference of `nelo`.
#[must_use]
#[expect(clippy::cast_precision_loss, reason = "counts stay far below 2^52")]
pub fn simulate(
    args: ProcessArgs,
    bounds: &Bounds,
    nelo: f64,
    trials: u64,
    seed: u64,
) -> Behaviour {
    let shares = shares_for(nelo);
    let (next, accepted, pairs) = (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
    let work = || loop {
        let trial = next.fetch_add(1, Ordering::Relaxed);
        if trial >= trials {
            break;
        }
        let mut random = Random::new(seed.wrapping_add(trial.wrapping_mul(0x2545_f491_4f6c_dd1d)));
        let mut result = Penta::default();
        let verdict = loop {
            for _ in 0..STEP {
                let mut at = random.unit();
                let mut half_points = 0;
                for share in &shares[..4] {
                    if at < *share {
                        break;
                    }
                    at -= share;
                    half_points += 1;
                }
                result.add(half_points);
            }
            let verdict = decide(&result, bounds);
            if verdict != Verdict::Undecided {
                break verdict;
            }
        };
        let _ = accepted.fetch_add(u64::from(verdict == Verdict::Accept), Ordering::Relaxed);
        let _ = pairs.fetch_add(u64::from(result.pairs()), Ordering::Relaxed);
    };
    let mut stacks: [Option<ThreadStack>; WORKERS] = [const { None }; WORKERS];
    for stack in &mut stacks {
        *stack = lazy_stack(256 << 10, args.page_size());
    }
    scope(|s| {
        let mut handles = [const { None }; WORKERS];
        for (stack, handle) in stacks.iter_mut().flatten().zip(&mut handles) {
            *handle = s.spawn(stack, ThreadConfig::new(), work).ok();
        }
        // Whatever could not be started is done here.
        work();
    });
    let trials = trials.max(1) as f64;
    Behaviour {
        accepted: accepted.load(Ordering::Relaxed) as f64 / trials,
        mean_games: pairs.load(Ordering::Relaxed) as f64 * 2.0 / trials,
    }
}
