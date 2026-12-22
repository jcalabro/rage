//! Command line for making and reading training games.
#![no_std]
#![no_main]

mod book_commands;

use core::fmt::Write as _;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use carbyne_alloc::{Align, Arena};
use carbyne_runtime::thread::{ThreadConfig, ThreadStack, scope};
use carbyne_sys::os::time::OsClockSource;
use carbyne_sys::{ProcessArgs, write_stderr_all, write_stdout_all};
use rage_core::Text;
use rage_data::{
    BATCH_HEADER, Chunk, Chunks, Ending, Mixer, Orders, PLY_BYTES, SAMPLE_BYTES, Samples, Totals,
    file_header, generate,
};
use rage_lab::{flag, number};
use rage_nnue::{NETWORK_BYTES, Network, Neural};
use rage_os::{
    append_file, file_bytes, ignore_broken_pipes, lazy_map, lazy_stack, pause, read_file,
};
use rage_search::Classic;

carbyne_sys::entry!(main);

const HELP: &str = "\
rage-data generate --out PREFIX --positions N
      play games against itself and store them in PREFIX-00.games, PREFIX-01.games, ...
      --net FILE    judge positions with this network (default: material and squares)
      --nodes N     nodes for each move (5000)
      --threads N   (32)   --hash MB for each thread (8)   --seed N   --note TEXT
rage-data show FILE...
      check files of games and describe them
rage-data batches FILE...
      write training batches to standard output, for ever or --count times
      --batch N     positions in a batch (16384)
      --pool N      positions to mix (2000000)
      --net FILE    add this network's evaluations
      --seed N
rage-data openings --out FILE --count N
      find openings in which one side is clearly better, to test with; one FEN on a line
      --low N --high N    how much better, in centipawns (80 to 140)
      --plies N     random moves before that (8)   --nodes N   (100000)
      --net FILE   --threads N   --seed N
rage-data book --out FILE
      make an opening book by searching the good moves of each position in turn
      --plies N     how deep (10)            --most N    positions (20000)
      --width N     moves to look at (4)     --margin N  how much worse than the best (25)
      --nodes N     (200000)   --net FILE   --threads N
";
const MAX_THREADS: usize = 128;
const STACK: usize = 64 << 20;
const MAX_FILES: usize = 512;

fn main(args: ProcessArgs) -> i32 {
    ignore_broken_pipes();
    let outcome = match args.arg(1) {
        Some(b"generate") => make(args),
        Some(b"show") => show(args),
        Some(b"batches") => batches(args),
        Some(b"openings") => book_commands::openings(args),
        Some(b"book") => book_commands::book(args),
        _ => Err("see --help"),
    };
    match outcome {
        Ok(()) => 0,
        Err(why) => {
            say(format_args!("{HELP}\n{why}\n"));
            2
        }
    }
}

fn say(what: core::fmt::Arguments<'_>) {
    let mut text = Text::<4096>::new();
    match text
        .write_fmt(what)
        .map(|()| write_stderr_all(text.as_bytes()))
    {
        Ok(_) | Err(_) => {}
    }
}

/// Reads the network after a flag into memory.
fn network<'a>(
    args: ProcessArgs,
    arena: &mut Arena<'a>,
) -> Result<Option<Network<'a>>, &'static str> {
    let Some(path) = flag(args, b"--net", 0) else {
        return Ok(None);
    };
    // One byte more, to notice files that are too long.
    let line = Align::new(64).ok_or("64 is a power of two")?;
    let buffer = arena
        .alloc_zeroed_aligned::<u8>(NETWORK_BYTES + 1, line)
        .ok()
        .ok_or("not enough memory for the network")?;
    let file = read_file(path, buffer).ok_or("cannot read the network")?;
    match Network::parse(file) {
        Ok(network) => Ok(Some(network)),
        Err(why) => {
            say(format_args!("{why}\n"));
            Err("the network cannot be used")
        }
    }
}

fn make(args: ProcessArgs) -> Result<(), &'static str> {
    let out = flag(args, b"--out", 0).ok_or("--out is missing")?;
    let out = str::from_utf8(out)
        .ok()
        .ok_or("the path must be plain text")?;
    let threads = number(args, b"--threads", 32)?.clamp(1, MAX_THREADS);
    let orders = Orders {
        seed: number(args, b"--seed", 1)? as u64,
        nodes: number(args, b"--nodes", 5000)? as u64,
        positions: number(args, b"--positions", 1_000_000)? as u64,
        hash_bytes: number(args, b"--hash", 8)?.clamp(1, 1024) << 20,
    };
    let page = args.page_size();
    let mut map = lazy_map(2 * NETWORK_BYTES + 4 * page, page, true)
        .ok()
        .ok_or("no memory")?;
    let mut arena = map.arena();
    let network = network(args, &mut arena)?;

    let mut text = Text::<1024>::new();
    let name = |name| flag(args, name, 0).map_or("", |t| str::from_utf8(t).unwrap_or("?"));
    write!(
        text,
        "engine={}\nnet={}\nseed={}\nnodes={}\nhash={}\nopenings=random\nnote={}\n",
        env!("CARGO_PKG_VERSION"),
        name(b"--net".as_slice()),
        orders.seed,
        orders.nodes,
        orders.hash_bytes,
        name(b"--note".as_slice()),
    )
    .ok()
    .ok_or("the note is too long")?;
    let mut header = [0; 1100];
    let header = file_header(&mut header, text.as_bytes()).ok_or("the note is too long")?;
    let path = |thread: usize| {
        let mut path = Text::<1024>::new();
        write!(path, "{out}-{thread:02}.games").map(|()| path)
    };
    for thread in 0..threads {
        let path = path(thread).ok().ok_or("the path is too long")?;
        if file_bytes(path.as_bytes()).is_some() {
            return Err("there are games with this name already");
        }
        if !append_file(path.as_bytes(), header) {
            return Err("cannot write there");
        }
    }

    let clock = OsClockSource::from_args(args);
    let start = clock.monotonic_nanos().unwrap_or(0);
    let totals = Totals::default();
    let mut shown = 0;
    let good = crowd(
        page,
        threads,
        |thread| {
            let write = |chunk: &[u8]| path(thread).is_ok_and(|p| append_file(p.as_bytes(), chunk));
            play(args, &orders, &totals, network, write)
        },
        || {
            let seconds =
                clock.monotonic_nanos().unwrap_or(0).saturating_sub(start) / 1_000_000_000;
            if seconds >= shown + 30 {
                shown = seconds;
                progress(&totals, seconds);
            }
        },
    );
    progress(
        &totals,
        clock.monotonic_nanos().unwrap_or(0).saturating_sub(start) / 1_000_000_000,
    );
    if !good {
        return Err("a thread failed; is the disk full?");
    }
    Ok(())
}

/// Runs the same work on several threads with large stacks, and `meanwhile` now and then on this
/// one. Returns whether all of them succeeded.
fn crowd<W, M>(page: usize, threads: usize, work: W, mut meanwhile: M) -> bool
where
    W: Fn(usize) -> bool + Sync,
    M: FnMut(),
{
    let working = AtomicUsize::new(threads);
    let failed = AtomicBool::new(false);
    let mut stacks = [const { None::<ThreadStack> }; MAX_THREADS];
    for stack in stacks.iter_mut().take(threads) {
        *stack = lazy_stack(STACK, page);
    }
    if stacks.iter().flatten().count() < threads {
        return false;
    }
    scope(|s| {
        let mut handles = [const { None }; MAX_THREADS];
        let slots = stacks.iter_mut().flatten().zip(&mut handles);
        for (thread, (stack, handle)) in slots.enumerate() {
            let (work, working, failed) = (&work, &working, &failed);
            *handle = s
                .spawn(stack, ThreadConfig::new(), move || {
                    if !work(thread) {
                        failed.store(true, Ordering::Relaxed);
                    }
                    let _ = working.fetch_sub(1, Ordering::Release);
                })
                .ok();
            if handle.is_none() {
                failed.store(true, Ordering::Relaxed);
                let _ = working.fetch_sub(1, Ordering::Release);
            }
        }
        while working.load(Ordering::Acquire) > 0 {
            pause(100_000_000);
            meanwhile();
        }
    });
    !failed.load(Ordering::Relaxed)
}

/// The work of one thread.
#[expect(
    clippy::large_stack_frames,
    reason = "runs once per thread, on a large stack"
)]
fn play<F: FnMut(&[u8]) -> bool>(
    args: ProcessArgs,
    orders: &Orders,
    totals: &Totals,
    network: Option<Network<'_>>,
    write: F,
) -> bool {
    if let Some(network) = network {
        generate(args, orders, totals, Neural::new(network), write)
    } else {
        generate(args, orders, totals, Classic::new(), write)
    }
}

fn progress(totals: &Totals, seconds: u64) {
    let plies = totals.plies.load(Ordering::Relaxed);
    let games = totals.games.load(Ordering::Relaxed);
    let rate = plies * 3600 / seconds.max(1) / 1_000_000;
    say(format_args!(
        "{games} games, {plies} positions in {seconds} s, {rate} million an hour\n"
    ));
}

/// The files named after the command, up to the first flag.
fn files(args: ProcessArgs) -> impl Iterator<Item = &'static [u8]> {
    (2..args.argc())
        .map_while(move |at| args.arg(at))
        .take_while(|a| !a.starts_with(b"--"))
}

fn show(args: ProcessArgs) -> Result<(), &'static str> {
    let mut endings = [0_u64; 8];
    let mut results = [0_u64; 3];
    let (mut games, mut plies, mut samples, mut depths) = (0_u64, 0_u64, 0_u64, 0_u64);
    let (mut broken, mut damaged) = (0_u64, 0_u64);
    for (nth, path) in files(args).enumerate() {
        let bytes = file_bytes(path).ok_or("cannot read a file")?;
        let page = args.page_size();
        let mut map = lazy_map(bytes + 2 * page, page, true)
            .ok()
            .ok_or("not enough memory")?;
        let mut arena = map.arena();
        let buffer = arena.alloc_zeroed::<u8>(bytes).ok().ok_or("no memory")?;
        let file = read_file(path, buffer).ok_or("cannot read a file")?;
        let chunks = Chunks::new(file).ok().ok_or("not a file of games")?;
        if nth == 0 {
            say(format_args!(
                "{}",
                str::from_utf8(chunks.text).unwrap_or("?")
            ));
        }
        for chunk in chunks {
            let Some(chunk) = chunk.ok().filter(Chunk::is_whole) else {
                damaged += 1;
                continue;
            };
            for game in chunk.games() {
                games += 1;
                if let Some(count) = endings.get_mut(game.ending as usize) {
                    *count += 1;
                }
                if let Some(count) = results.get_mut(usize::from(game.result)) {
                    *count += 1;
                }
                for ply in game.plies() {
                    plies += 1;
                    depths += u64::from(ply.depth);
                }
                let mut replay = Samples::new(&game);
                samples += replay.by_ref().count() as u64;
                broken += u64::from(replay.is_broken());
            }
        }
    }
    let [lost, drawn, won] = results;
    say(format_args!(
        "{games} games: White won {won}, lost {lost}, drew {drawn}\n\
         {plies} plies ({} a game, {} bytes each), {samples} of them to learn from\n\
         average depth {}\n{broken} games with illegal moves, {damaged} damaged chunks\n",
        plies / games.max(1),
        PLY_BYTES,
        depths / plies.max(1),
    ));
    let names = [
        Ending::Mate,
        Ending::Stalemate,
        Ending::FiftyMoves,
        Ending::Repetition,
        Ending::DeadPosition,
        Ending::AgreedWin,
        Ending::AgreedDraw,
        Ending::TooLong,
    ];
    for (ending, count) in names.iter().zip(endings) {
        say(format_args!("{count:10} {ending:?}\n"));
    }
    if broken + damaged == 0 {
        Ok(())
    } else {
        Err("some games are damaged")
    }
}

#[expect(clippy::large_stack_frames, reason = "runs once, on the main stack")]
fn batches(args: ProcessArgs) -> Result<(), &'static str> {
    let batch = number(args, b"--batch", 1 << 14)?.clamp(1, 1 << 20);
    let pool = number(args, b"--pool", 2_000_000)?.max(1);
    let count = number(args, b"--count", usize::MAX)?;
    let seed = number(args, b"--seed", 1)? as u64;
    let page = args.page_size();
    let mut bytes = 0;
    for path in files(args) {
        bytes += file_bytes(path).ok_or("cannot read a file")?;
    }
    let batch_bytes = BATCH_HEADER + batch * SAMPLE_BYTES;
    // Every chunk has a header, which bounds how many there can be.
    let most_chunks = bytes / 20 + 1;
    let total = bytes
        + pool * SAMPLE_BYTES
        + batch_bytes
        + most_chunks * size_of::<Option<Chunk<'_>>>()
        + 2 * NETWORK_BYTES
        + (MAX_FILES + 8) * page;
    let mut map = lazy_map(total, page, true)
        .ok()
        .ok_or("not enough memory")?;
    let mut arena = map.arena();
    let network = network(args, &mut arena)?;
    let mut opened = [const { None::<Chunks<'_>> }; MAX_FILES];
    for (path, slot) in files(args).zip(&mut opened) {
        let size = file_bytes(path).ok_or("cannot read a file")?;
        let buffer = arena.alloc_zeroed::<u8>(size).ok().ok_or("no memory")?;
        let file = read_file(path, buffer).ok_or("cannot read a file")?;
        *slot = Some(Chunks::new(file).ok().ok_or("not a file of games")?);
    }
    let whole = || {
        opened
            .iter()
            .flatten()
            .flat_map(Clone::clone)
            .filter_map(|chunk| chunk.ok().filter(Chunk::is_whole))
    };
    let usable = whole().count();
    let mut each = whole();
    let first = each.next().ok_or("there are no games in these files")?;
    let mut each = whole();
    let chunks = arena
        .alloc_with(usable, |_| each.next().unwrap_or(first))
        .ok()
        .ok_or("no memory")?;
    let pool = arena.alloc_zeroed(pool).ok().ok_or("no memory")?;
    let buffer = arena
        .alloc_zeroed::<u8>(batch_bytes)
        .ok()
        .ok_or("no memory")?;
    let mut mixer = Mixer::new(chunks, pool, seed, network.map(Neural::new));
    for _ in 0..count {
        mixer.fill(buffer).ok_or("there are no usable positions")?;
        if write_stdout_all(buffer).is_err() {
            // The trainer has had enough.
            break;
        }
    }
    Ok(())
}
