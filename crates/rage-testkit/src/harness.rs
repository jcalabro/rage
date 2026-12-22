use core::fmt::{self, Write as _};
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use carbyne_alloc::{HugePagePolicy, MapConfig, MemoryMap, PrefaultPolicy};
use carbyne_prop::PropRng;
use carbyne_runtime::thread::{ThreadConfig, ThreadStack, scope};
use carbyne_sys::os::linux::get_thread_affinity;
use carbyne_sys::{ProcessArgs, monotonic_nanos, write_stderr_all};

const DEFAULT_SEED: u64 = 0x7261_6765_2026_0001;
/// Address space only: pages count once touched. Searches in unoptimised builds need a lot.
const STACK_BYTES: usize = 64 << 20;
const MAX_WORKERS: usize = 64;

/// A test failed. The reason has already been printed.
#[derive(Debug, Clone, Copy)]
pub struct Failed;

pub type Outcome = Result<(), Failed>;

/// A named test function.
#[derive(Debug, Clone, Copy)]
pub struct Test {
    pub name: &'static str,
    pub run: fn(&Tester) -> Outcome,
}

/// What a running test can ask for: assertions, seeds and a work multiplier.
///
/// `RAGE_SEED`, `RAGE_CASE` and `RAGE_SCALE` in the environment replay or lengthen a run.
#[derive(Debug, Clone, Copy)]
pub struct Tester {
    args: ProcessArgs,
    name: &'static str,
    seed: u64,
    only_case: Option<u32>,
    scale: u32,
    verbose: bool,
}

impl Tester {
    /// What the test program was started with, for tests that start programs themselves.
    #[must_use]
    pub const fn args(&self) -> ProcessArgs {
        self.args
    }

    /// Prints a remark if `RAGE_TIMES` asks for details.
    pub fn note(&self, what: fmt::Arguments<'_>) {
        if self.verbose {
            say(format_args!("     note  {}: {what}\n", self.name));
        }
    }

    /// Fails the test with a message unless `ok` holds.
    pub fn ensure(&self, ok: bool, why: fmt::Arguments<'_>) -> Outcome {
        if ok {
            return Ok(());
        }
        self.fail(why)
    }

    /// Fails the test with a message.
    #[cold]
    pub fn fail(&self, why: fmt::Arguments<'_>) -> Outcome {
        Err(self.failed(why))
    }

    /// Like [`Tester::fail`], for places that need the bare error.
    #[cold]
    #[must_use]
    pub fn failed(&self, why: fmt::Arguments<'_>) -> Failed {
        say(format_args!("FAIL {}: {why}\n", self.name));
        Failed
    }

    /// Checks that two values are equal.
    pub fn same<T: PartialEq + fmt::Debug>(
        &self,
        got: &T,
        want: &T,
        what: fmt::Arguments<'_>,
    ) -> Outcome {
        self.ensure(
            got == want,
            format_args!("{what}: got {got:?}, want {want:?}"),
        )
    }

    /// Runs `body` on `count` seeded random cases, more if `RAGE_SCALE` asks for it.
    pub fn cases<F>(&self, count: u32, mut body: F) -> Outcome
    where
        F: FnMut(&mut PropRng, u32) -> Outcome,
    {
        let range = self.only_case.map_or_else(
            || 0..count.saturating_mul(self.scale),
            |c| c..c.saturating_add(1),
        );
        for case in range {
            let mut rng = PropRng::derive(self.seed, self.name, case);
            if body(&mut rng, case).is_err() {
                say(format_args!(
                    "     replay with RAGE_SEED={:#x} RAGE_CASE={case} and the filter {}\n",
                    self.seed, self.name
                ));
                return Err(Failed);
            }
        }
        Ok(())
    }

    /// The work multiplier from `RAGE_SCALE`, at least one.
    #[must_use]
    pub const fn scale(&self) -> u32 {
        self.scale
    }

    /// The seed of this run.
    #[must_use]
    pub const fn seed(&self) -> u64 {
        self.seed
    }
}

/// Runs every test whose name contains the first command line argument, in parallel, and
/// returns the process exit code.
#[must_use]
pub fn run(args: ProcessArgs, suite: &str, tests: &[Test]) -> i32 {
    let filter = args.args().skip(1).find(|a| !a.starts_with(b"-"));
    let seed = env_number(args, b"RAGE_SEED").unwrap_or(DEFAULT_SEED);
    let only_case = env_number(args, b"RAGE_CASE").and_then(|v| u32::try_from(v).ok());
    let scale = env_number(args, b"RAGE_SCALE")
        .and_then(|v| u32::try_from(v).ok())
        .map_or(1, |v| v.max(1));
    let wanted = |t: &Test| filter.is_none_or(|f| contains(t.name.as_bytes(), f));
    let slow = args.env(b"RAGE_TIMES").is_some();

    let next = AtomicUsize::new(0);
    let failed = AtomicU32::new(0);
    let done = AtomicU32::new(0);
    let worker = || {
        while let Some(test) = tests.get(next.fetch_add(1, Ordering::Relaxed)) {
            if !wanted(test) {
                continue;
            }
            let tester = Tester {
                args,
                name: test.name,
                seed,
                only_case,
                scale,
                verbose: slow,
            };
            let start = monotonic_nanos().unwrap_or(0);
            if (test.run)(&tester).is_err() {
                let _ = failed.fetch_add(1, Ordering::Relaxed);
            }
            let _ = done.fetch_add(1, Ordering::Relaxed);
            if slow {
                let spent = monotonic_nanos().unwrap_or(0).saturating_sub(start) / 1_000_000;
                say(format_args!("{spent:>7} ms  {suite}::{}\n", test.name));
            }
        }
    };

    let begin = monotonic_nanos().unwrap_or(0);
    let cpus = get_thread_affinity().map_or(1, |set| usize::try_from(set.count()).unwrap_or(1));
    let workers = cpus
        .min(tests.iter().filter(|t| wanted(t)).count())
        .clamp(1, MAX_WORKERS);
    let mut stacks: [Option<ThreadStack>; MAX_WORKERS] = [const { None }; MAX_WORKERS];
    for slot in stacks.iter_mut().take(workers) {
        *slot = stack(args.page_size());
    }
    let started = scope(|s| {
        let mut handles = [const { None }; MAX_WORKERS];
        let mut count = 0_usize;
        for (stack, handle) in stacks.iter_mut().flatten().zip(handles.iter_mut()) {
            *handle = s.spawn(stack, ThreadConfig::new(), worker).ok();
            count += usize::from(handle.is_some());
        }
        count
    });
    if started == 0 {
        say(format_args!("{suite}: no thread could be started\n"));
        return 1;
    }

    let spent = monotonic_nanos().unwrap_or(0).saturating_sub(begin) / 1_000_000;
    let (bad, ran) = (failed.load(Ordering::Relaxed), done.load(Ordering::Relaxed));
    say(format_args!(
        "{suite}: {} passed, {bad} failed, {spent} ms\n",
        ran - bad
    ));
    i32::from(bad != 0)
}

/// A large stack whose pages are only filled once they are used.
fn stack(page_size: usize) -> Option<ThreadStack> {
    let config = MapConfig {
        prefault: PrefaultPolicy::Lazy,
        huge_pages: HugePagePolicy::None,
        ..MapConfig::for_page_size(page_size)
    };
    let map = MemoryMap::with_config(STACK_BYTES, config).ok()?;
    ThreadStack::from_memory_map(map).ok()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    needle.is_empty() || haystack.windows(needle.len()).any(|w| w == needle)
}

fn env_number(args: ProcessArgs, key: &[u8]) -> Option<u64> {
    let text = core::str::from_utf8(args.env(key)?).ok()?;
    text.strip_prefix("0x").map_or_else(
        || text.parse().ok(),
        |hex| u64::from_str_radix(hex, 16).ok(),
    )
}

/// Formats into one buffer first, so lines from parallel tests never interleave.
fn say(what: fmt::Arguments<'_>) {
    let mut line = Line {
        bytes: [0; 1024],
        len: 0,
    };
    let cut = line.write_fmt(what).is_err();
    let text = line.bytes.get(..line.len).unwrap_or_default();
    if write_stderr_all(text).is_ok() && cut {
        // Nothing useful can be done if stderr is gone.
        match write_stderr_all(b"...\n") {
            Ok(()) | Err(_) => {}
        }
    }
}

struct Line {
    bytes: [u8; 1024],
    len: usize,
}

impl fmt::Write for Line {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let room = self.bytes.get_mut(self.len..).unwrap_or_default();
        let n = s.len().min(room.len());
        for (dst, src) in room.iter_mut().zip(s.bytes()) {
            *dst = src;
        }
        self.len += n;
        if n == s.len() {
            Ok(())
        } else {
            Err(fmt::Error)
        }
    }
}
