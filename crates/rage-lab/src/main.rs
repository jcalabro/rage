//! Strength lab command line.
#![no_std]
#![no_main]

use core::fmt::Write as _;
use core::sync::atomic::AtomicU32;

use carbyne_sys::{ProcessArgs, write_stderr_all, write_stdout_all};
use rage_core::Text;
use rage_lab::{
    Book, Bounds, Factor, Limit, MAX_FACTORS, Plan, Player, Random, Referee, Report, Setup,
    Verdict, Watchdog, compare_speed, describe_ending, flag, number, percent_busy, random_ending,
    run, simulate,
};
use rage_os::{
    Shelf, append_file, file_bytes, ignore_broken_pipes, lazy_map, load_tables, pause, read_file,
};
use rage_tb::Table;
use rage_uci::parse_int;

carbyne_sys::entry!(main);

const HELP: &str = "\
rage-lab match  --new PATH --old PATH   play one engine against another
rage-lab batch  --engine PATH --try Option=Value [--try ...]
                                        test up to 16 changes in the same games;
                                        Option=On/Off if the default is not Off
rage-lab speed  --new PATH --old PATH   compare the speed of the bench
rage-lab endings --tables FOLDERS        random positions of every endgame table and
                                        what it says about them, --count of each
rage-lab errors                         simulate how often the sequential test is wrong

for match and batch:
  --book FILE           openings, one FEN a line
  --time 1+0.01         seconds for the game and for each move
  --nodes N             nodes for each move instead of a clock; --new-nodes and
                        --old-nodes for one side
  --pairs N             the most pairs of games to play
  --test LOW,HIGH       stop when it is clear which difference in nElo is closer
  --risk ALPHA,BETA     error rates of the test (0.05,0.05)
  --slots N             games at the same time (30)
  --option Name=Value   for both engines; --new-option and --old-option for one
  --new-arg, --old-arg  an argument to start the engine with
  --seed N, --log FILE, --faults FILE, --progress SECONDS, --note TEXT
  --busy N              games on a clock wait until others use at most N percent of
                        the machine (10), but no longer than --patience SECONDS (1800)
  --disturbed N         play a pair again if somebody waited for a processor for more
                        than N percent of its time (20); use 100 with many slots
for speed:
  --depth N (13), --rounds N (64), --lanes N (8)
";
/// More losses on time than this in 1,000 games say that something disturbed the match.
const MOST_FAULTS: u32 = 1;
/// Untouched memory is free, so there is room for the largest books.
const BOOK_BYTES: usize = 512 << 20;

fn main(args: ProcessArgs) -> i32 {
    ignore_broken_pipes();
    let outcome = match args.arg(1) {
        Some(b"match" | b"batch") => play(args),
        Some(b"speed") => speed(args),
        Some(b"errors") => errors(args),
        Some(b"endings") => endings(args),
        _ => Err("see the commands above"),
    };
    match outcome {
        Ok(code) => code,
        Err(why) => {
            if args.arg(1).is_none_or(|a| a == b"--help") {
                say(format_args!("{HELP}"));
            }
            complain(format_args!("{why}\n"));
            2
        }
    }
}

/// Says it where filters for results do not swallow it.
fn complain(what: core::fmt::Arguments<'_>) {
    let mut text = Text::<256>::new();
    match text
        .write_fmt(what)
        .map(|()| write_stderr_all(text.as_bytes()))
    {
        Ok(_) | Err(_) => {}
    }
}

fn say(what: core::fmt::Arguments<'_>) {
    let mut text = Text::<4096>::new();
    match text
        .write_fmt(what)
        .map(|()| write_stdout_all(text.as_bytes()))
    {
        Ok(_) | Err(_) => {}
    }
}

fn decimal(text: &[u8]) -> Result<f64, &'static str> {
    str::from_utf8(text)
        .ok()
        .and_then(|t| t.parse().ok())
        .ok_or("a decimal number is malformed")
}

/// Splits `a,b` or `a+b` into two numbers.
fn two(text: &[u8], mark: u8) -> Result<(f64, f64), &'static str> {
    let at = text.iter().position(|b| *b == mark);
    let at = at.ok_or("two numbers were expected")?;
    let (first, rest) = text
        .split_at_checked(at)
        .ok_or("two numbers were expected")?;
    Ok((decimal(first)?, decimal(rest.get(1..).unwrap_or_default())?))
}

fn setup(
    args: ProcessArgs,
    path: &'static [u8],
    argument: &[u8],
    own: &[u8],
    nodes: &[u8],
) -> Result<Setup<'static>, &'static str> {
    let mut setup = Setup::new(path);
    setup.argument = flag(args, argument, 0);
    for name in [b"--option", own] {
        for nth in 0.. {
            let Some(option) = flag(args, name, nth) else {
                break;
            };
            if !setup.add_option(option) {
                return Err("too many options");
            }
        }
    }
    setup.nodes = match flag(args, nodes, 0) {
        None => None,
        Some(text) => Some(
            parse_int(text)
                .and_then(|n| u64::try_from(n).ok())
                .ok_or("a number of nodes is malformed")?,
        ),
    };
    Ok(setup)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "times are a few hours at most"
)]
fn play(args: ProcessArgs) -> Result<i32, &'static str> {
    let engine = flag(args, b"--engine", 0);
    let new = flag(args, b"--new", 0)
        .or(engine)
        .ok_or("--new is missing")?;
    let old = flag(args, b"--old", 0)
        .or(engine)
        .ok_or("--old is missing")?;
    let mut map = lazy_map(BOOK_BYTES + (8 << 20), args.page_size(), false)
        .map_err(|_error| "not enough memory")?;
    let mut arena = map.arena();
    let buffer = arena
        .alloc_zeroed::<u8>(BOOK_BYTES)
        .map_err(|_error| "not enough memory")?;
    let path = flag(args, b"--book", 0).unwrap_or(b"data/books/UHO_Lichess_4852_v1.epd");
    let book =
        Book::new(read_file(path, buffer).ok_or("the book cannot be read; try `just fetch`")?);
    if book.is_empty() {
        return Err("the book is empty");
    }
    let limit = if let Some(nodes) = flag(args, b"--nodes", 0) {
        Limit::Nodes(
            parse_int(nodes)
                .and_then(|n| u64::try_from(n).ok())
                .ok_or("--nodes needs a number")?,
        )
    } else {
        let (base, increment) = two(flag(args, b"--time", 0).unwrap_or(b"1+0.01"), b'+')?;
        Limit::Clock {
            base: (base * 1e9) as i64,
            increment: (increment * 1e9) as i64,
        }
    };
    let on_clock = matches!(limit, Limit::Clock { .. });
    let (alpha, beta) = two(flag(args, b"--risk", 0).unwrap_or(b"0.05,0.05"), b',')?;
    let bounds = match flag(args, b"--test", 0) {
        None => None,
        Some(text) => {
            let (low, high) = two(text, b',')?;
            Some(Bounds {
                low,
                high,
                alpha,
                beta,
            })
        }
    };
    let new = setup(args, new, b"--new-arg", b"--new-option", b"--new-nodes")?;
    let mut plan = Plan {
        new,
        old: setup(args, old, b"--old-arg", b"--old-option", b"--old-nodes")?,
        book,
        seed: number(args, b"--seed", 1)? as u64,
        referee: Referee::new(limit),
        factors: [None; MAX_FACTORS],
        bounds,
        slots: number(args, b"--slots", 30)?,
        faults: flag(args, b"--faults", 0),
        progress: number(args, b"--progress", 0)? as u64,
        disturbed: if on_clock {
            number(args, b"--disturbed", 20)? as u64
        } else {
            100
        },
    };
    read_factors(args, &mut plan)?;
    let pairs = number(args, b"--pairs", 50_000)?.clamp(1, 1_000_000);
    let allowed = number(args, b"--busy", 10)? as u64;
    if on_clock {
        await_quiet(allowed, number(args, b"--patience", 1800)?)?;
    }
    let words = arena
        .alloc_zeroed::<AtomicU32>(pairs)
        .map_err(|_error| "not enough memory")?;
    // Taken before the match, as somebody may build another engine during it.
    let engines = [plan.new.path, plan.old.path].map(|path| fingerprint(args, path));
    let report = run(args, &plan, words).ok_or("the clock does not work")?;

    let count = plan.factors.iter().flatten().count();
    #[expect(clippy::cast_precision_loss, reason = "shown in whole seconds")]
    let seconds = report.nanos as f64 / 1e9;
    let spoiled = report.faults > 1 && report.faults * 1000 > report.pairs * 2 * MOST_FAULTS;
    let mut accepted = 0;
    for k in 0..count.max(1) {
        let (Some(result), Some(verdict)) = (report.results.get(k), report.verdicts.get(k)) else {
            break;
        };
        accepted += i32::from(*verdict == Verdict::Accept);
        let factor = plan.factors.iter().flatten().nth(k);
        let mut name = Text::<96>::new();
        let named = match factor {
            Some(f) => write!(name, "{}={}", ascii(f.name), ascii(f.on)),
            None => write!(name, "new against old"),
        };
        if named.is_err() {
            name.clear();
        }
        let e = result.estimate();
        let ratio = bounds.map_or(0.0, |b| result.log_ratio(b.low, b.high));
        let mut line = Text::<1024>::new();
        let wrote = writeln!(
            line,
            "{name}: {:+.1} ± {:.1} nElo, {:+.1} ± {:.1} Elo, {} games, pairs {}, llr {ratio:+.2}, {verdict}",
            e.nelo,
            e.nelo_margin,
            e.elo,
            e.elo_margin,
            result.pairs() * 2,
            result.text(),
        );
        if wrote.is_ok() {
            say(format_args!("{line}"));
        }
        if let Some(path) = flag(args, b"--log", 0) {
            log(args, path, name.as_str(), engines, &report, k, spoiled)?;
        }
    }
    say(format_args!(
        "{} games in {seconds:.0} s, {} faults\n",
        report.pairs * 2,
        report.faults
    ));
    if report.replayed > 0 {
        say(format_args!(
            "{} pairs played again because others used the processors, {} faults in them\n",
            report.replayed, report.excused
        ));
    }
    if spoiled {
        say(format_args!(
            "SPOILED: too many faults, do not use these results\n"
        ));
    }
    Ok(if report.faults > 0 {
        3
    } else {
        i32::from(bounds.is_some() && accepted == 0)
    })
}

fn ascii(text: &[u8]) -> &str {
    str::from_utf8(text).unwrap_or("?")
}

/// Games on a clock measure the machine if others use it too.
fn await_quiet(percent: u64, patience: usize) -> Result<(), &'static str> {
    for second in 0..=patience {
        if percent_busy().is_none_or(|now| now <= percent) {
            return Ok(());
        }
        if second == 0 {
            complain(format_args!(
                "waiting, because something else is using the processors\n"
            ));
        }
        pause(600_000_000);
    }
    Err("something else is using the processors, so games on a clock would lie")
}

/// Says which engine it was, network included: the 64-bit FNV-1a hash of its file, or 0 if that
/// cannot be read.
fn fingerprint(args: ProcessArgs, path: &[u8]) -> u64 {
    let hash = || {
        let (bytes, page) = (file_bytes(path)?, args.page_size());
        let mut map = lazy_map(bytes + 2 * page, page, false).ok()?;
        let mut arena = map.arena();
        let file = read_file(path, arena.alloc_zeroed::<u8>(bytes).ok()?)?;
        Some(file.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        }))
    };
    hash().unwrap_or(0)
}

/// Appends one line of JSON for each result.
fn log(
    args: ProcessArgs,
    path: &[u8],
    name: &str,
    [new, old]: [u64; 2],
    report: &Report,
    k: usize,
    spoiled: bool,
) -> Result<(), &'static str> {
    let result = report.results.get(k).ok_or("no such result")?;
    let mut verdict = Text::<16>::new();
    let decided = report.verdicts.get(k).ok_or("no such result")?;
    let wrote = if spoiled {
        write!(verdict, "spoiled")
    } else {
        write!(verdict, "{decided}")
    };
    wrote.map_err(|_error| "a verdict is too long")?;
    let e = result.estimate();
    let text = |name: &[u8]| ascii(flag(args, name, 0).unwrap_or_default());
    let mut line = Text::<2048>::new();
    writeln!(
        line,
        "{{\"note\":\"{}\",\"change\":\"{name}\",\"time\":\"{}\",\"nodes\":\"{}\",\"test\":\"{}\",\"nelo\":{:.2},\"margin\":{:.2},\"elo\":{:.2},\"pairs\":{},\"verdict\":\"{}\",\"faults\":{},\"replayed\":{},\"seconds\":{},\"new\":\"{new:016x}\",\"old\":\"{old:016x}\"}}",
        text(b"--note"),
        text(b"--time"),
        text(b"--nodes"),
        text(b"--test"),
        e.nelo,
        e.nelo_margin,
        e.elo,
        result.text(),
        verdict.as_str(),
        report.faults,
        report.replayed,
        report.nanos / 1_000_000_000,
    )
    .map_err(|_error| "a log line is too long")?;
    if append_file(path, line.as_bytes()) {
        Ok(())
    } else {
        Err("the log cannot be written")
    }
}

/// Reads the changes of a batch and asks the engine for the value each option has without them.
fn read_factors(args: ProcessArgs, plan: &mut Plan<'_>) -> Result<(), &'static str> {
    if flag(args, b"--try", 0).is_none() {
        return Ok(());
    }
    let watchdog = Watchdog::new();
    let mut player = Player::new(args, &plan.new, &watchdog);
    if !player.prepare() {
        return Err("the engine does not start");
    }
    for (nth, slot) in plan.factors.iter_mut().enumerate() {
        let Some(change) = flag(args, b"--try", nth) else {
            break;
        };
        let at = change
            .iter()
            .position(|b| *b == b'=')
            .ok_or("--try needs Option=Value")?;
        let (name, values) = change
            .split_at_checked(at)
            .ok_or("--try needs Option=Value")?;
        let values = values.get(1..).unwrap_or_default();
        let mut parts = values.splitn(2, |b| *b == b'/');
        let on = parts.next().unwrap_or_default();
        let off = match parts.next() {
            Some(value) => {
                let mut off = Text::new();
                for byte in value {
                    off.push(*byte);
                }
                off
            }
            None => player
                .default_of(name)
                .ok_or("the engine has no such option")?,
        };
        *slot = Some(Factor { name, on, off });
    }
    player.quit();
    if flag(args, b"--try", MAX_FACTORS).is_some() {
        return Err("too many changes in one batch");
    }
    Ok(())
}

fn speed(args: ProcessArgs) -> Result<i32, &'static str> {
    let result = compare_speed(
        args,
        flag(args, b"--new", 0).ok_or("--new is missing")?,
        flag(args, b"--old", 0).ok_or("--old is missing")?,
        flag(args, b"--depth", 0).unwrap_or(b"13"),
        number(args, b"--rounds", 64)?,
        number(args, b"--lanes", 8)?,
    )
    .ok_or("a bench failed")?;
    let [new, old] = result.nodes;
    say(format_args!(
        "{:+.2} % ± {:.2} % ({} rounds){}\n",
        result.gain * 100.0,
        result.margin * 100.0,
        result.rounds,
        if new == old { "" } else { ", different trees" }
    ));
    Ok(0)
}

fn endings(args: ProcessArgs) -> Result<i32, &'static str> {
    let folders = flag(args, b"--tables", 0).ok_or("--tables is missing")?;
    let count = number(args, b"--count", 1000)?;
    let seed = number(args, b"--seed", 1)? as u64;
    let (part, parts) = (number(args, b"--part", 0)?, number(args, b"--parts", 1)?);
    let page = args.page_size();
    let mut lists = lazy_map(64 << 20, page, false).map_err(|_e| "not enough memory")?;
    let mut heads = lazy_map(256 << 20, page, false).map_err(|_e| "not enough memory")?;
    let mut shelf = Shelf {
        lists: &mut lists.arena(),
        heads: &mut heads.arena(),
    };
    let tables = load_tables(folders, &mut shelf).map_err(|_e| "not enough memory")?;
    let usable = |list: &[(u64, Option<Table<'_>>)]| list.iter().filter(|t| t.1.is_some()).count();
    let mut note = Text::<128>::new();
    let wrote = writeln!(
        note,
        "{} tables of results and {} of distances, up to {} men",
        usable(tables.results),
        usable(tables.distances),
        tables.men
    );
    match wrote.map(|()| write_stderr_all(note.as_bytes())) {
        Ok(_) | Err(_) => {}
    }
    for (nth, (_, table)) in tables.results.iter().enumerate() {
        let Some(table) = table.as_ref().filter(|_| nth % parts.max(1) == part) else {
            continue;
        };
        let mut random = Random::new(seed ^ ((nth as u64) << 40));
        let mut left = count;
        for _ in 0..count.saturating_mul(100) {
            let Some(position) = random_ending(table.material(), &mut random) else {
                continue;
            };
            let line = describe_ending(&tables, &position).ok_or("a line is too long")?;
            if write_stdout_all(line.as_bytes()).is_err() {
                return Err("nobody listens");
            }
            left -= 1;
            if left == 0 {
                break;
            }
        }
    }
    tables.files.close();
    Ok(0)
}

fn errors(args: ProcessArgs) -> Result<i32, &'static str> {
    let trials = number(args, b"--trials", 20_000)? as u64;
    let (low, high) = two(flag(args, b"--test", 0).unwrap_or(b"0,8"), b',')?;
    let (alpha, beta) = two(flag(args, b"--risk", 0).unwrap_or(b"0.05,0.05"), b',')?;
    let bounds = Bounds {
        low,
        high,
        alpha,
        beta,
    };
    for truth in [low, f64::midpoint(low, high), high] {
        let seen = simulate(args, &bounds, truth, trials, 1);
        say(format_args!(
            "true difference {truth:+.1} nElo: accepted {:.2} %, {:.0} games on average\n",
            seen.accepted * 100.0,
            seen.mean_games
        ));
    }
    Ok(0)
}
