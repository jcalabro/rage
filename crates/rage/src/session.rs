//! The engine proper: one thread that listens and keeps the clock, and the threads that search.
//!
//! The listening thread never searches. It alone decides when time is up, so an answer goes out
//! on time even if a search thread is stuck.

use core::fmt::Write as _;
use core::sync::atomic::AtomicUsize;

use carbyne_alloc::{Align, MemoryMap};
use carbyne_runtime::thread::{ThreadConfig, ThreadStack, scope};
use carbyne_sys::os::time::OsClockSource;
use carbyne_sys::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use carbyne_sys::{Fd, ProcessArgs, exit};
use rage_core::{Move, MoveList, MoveSink as _, Position, Text, perft};
use rage_search::{
    Answer, CLUSTER_WORDS, Clock, HISTORY_WORDS, HashTable, Histories, Host as _, Limits, Outcome,
    Proof, Root, Shared, Tally, Worker, restrict, vote,
};
use rage_uci::{
    Change, Command, Go, MAX_PATH, OptionError, Options, ParseError, parse, write_best_move,
};

use crate::network::built_in;
use crate::output::{Reply, say, send};
use crate::screen::{Endings, Screen};
use crate::setup::{Game, words};
use rage_nnue::{NETWORK_BYTES, Network, Neural};
use rage_os::{Inbox, LONGEST_LINE, Line, Read};
use rage_os::{Shelf, available_bytes, file_bytes, lazy_map, lazy_stack, load_tables, read_file};
use rage_tb::Book;

/// The exit code of a worker whose search would not stop.
/// Larger books are not read.
const LARGEST_BOOK: usize = 1 << 30;
const STUCK: i32 = 70;
const MAX_THREADS: usize = 1024;
const READER_STACK: usize = 256 << 10;
/// Deep lines need room, unoptimised builds most of all. Untouched pages cost nothing.
const SEARCH_STACK: usize = 64 << 20;
/// How long a search may take to notice that it has to stop before it counts as stuck.
const PATIENCE_NANOS: u64 = 3_000_000_000;

type Searcher<'a> = Worker<'a, Neural<'a>>;

/// Runs the engine on standard input and output until told to quit.
pub(crate) fn run(args: ProcessArgs) -> i32 {
    let page = args.page_size();
    let Ok(mut map) = lazy_map(3 * LONGEST_LINE + 4 * page, page, false) else {
        say(format_args!("info string not enough memory to start\n"));
        return 1;
    };
    let mut arena = map.arena();
    let buffers = (
        arena.alloc_zeroed::<AtomicU64>(LONGEST_LINE / 8),
        arena.alloc_zeroed::<u8>(LONGEST_LINE),
        arena.alloc_zeroed::<u8>(LONGEST_LINE),
    );
    let (Ok(ring), Ok(line), Ok(later)) = buffers else {
        return 1;
    };
    let Some(mut stack) = lazy_stack(READER_STACK, page) else {
        return 1;
    };
    let inbox = Inbox::new(ring);
    scope(|s| {
        let reader = s.spawn(&mut stack, ThreadConfig::new(), || {
            inbox.fill_from(Fd::STDIN);
        });
        if reader.is_err() {
            return 1;
        }
        let mut session = Session {
            clock: OsClockSource::from_args(args),
            page,
            ears: Ears {
                inbox: &inbox,
                line: Line::new(line),
                later: Later {
                    bytes: later,
                    start: 0,
                    end: 0,
                },
            },
            options: Options::default(),
            game: Some(Game::start()),
        };
        let code = session.serve();
        // The reader is still waiting for input that will never come.
        exit(code)
    })
}

/// Commands that arrived during a search and have to wait until it ends.
#[derive(Debug)]
struct Later<'a> {
    bytes: &'a mut [u8],
    start: usize,
    end: usize,
}

impl Later<'_> {
    fn push(&mut self, line: &[u8]) {
        let end = self.end + line.len();
        let Some(room) = self.bytes.get_mut(self.end..=end) else {
            say(format_args!(
                "info string too many commands during a search; one was dropped\n"
            ));
            return;
        };
        for (slot, byte) in room.iter_mut().zip(line.iter().chain(b"\n")) {
            *slot = *byte;
        }
        self.end = end + 1;
    }

    /// Puts a line back at the front.
    fn unpop(&mut self, line: &[u8]) {
        if self.start == 0 && self.end == 0 {
            self.push(line);
        } else {
            // It was popped from here, so stepping back finds it again.
            self.start = self.start.saturating_sub(line.len() + 1);
        }
    }

    /// The commands waiting, oldest first.
    fn commands(&self) -> impl Iterator<Item = Command<'_>> {
        let waiting = self.bytes.get(self.start..self.end).unwrap_or_default();
        waiting
            .split(|b| *b == b'\n')
            .filter_map(|line| parse(line).ok())
    }

    /// Whether another search is waiting to be started.
    fn has_go(&self) -> bool {
        self.commands().any(|c| matches!(c, Command::Go(_)))
    }

    fn pop(&mut self, line: &mut Line<'_>) -> bool {
        let waiting = self.bytes.get(self.start..self.end).unwrap_or_default();
        let Some(len) = waiting.iter().position(|b| *b == b'\n') else {
            self.start = 0;
            self.end = 0;
            return false;
        };
        line.set(waiting.get(..len).unwrap_or_default());
        self.start += len + 1;
        true
    }
}

/// Why the serving loop was left.
enum Next {
    Quit(i32),
    /// The hash size or the number of threads changed.
    Rebuild,
}

/// Where commands come from.
struct Ears<'a> {
    inbox: &'a Inbox<'a>,
    line: Line<'a>,
    later: Later<'a>,
}

struct Session<'a> {
    clock: OsClockSource,
    page: usize,
    ears: Ears<'a>,
    options: Options,
    /// Missing after a `position` command that made no sense.
    game: Option<Game>,
}

/// What a set of search threads owns.
struct Crew<'c, 'm> {
    table: HashTable<'c>,
    workers: &'c mut [Option<Searcher<'m>>],
    stacks: &'c mut [Option<ThreadStack>; MAX_THREADS],
    tallies: &'c [Tally],
    shelves: &'c Shelves<'c>,
}

/// What a line asks the main loop to do. Nothing in it borrows from the line.
#[expect(
    clippy::large_enum_variant,
    reason = "one exists at a time, on the stack"
)]
enum Ask {
    Nothing,
    Go(Job),
    NewGame,
    ClearHash,
    Eval,
    /// The GUI waits until everything set so far is in effect.
    Ready,
    Quit,
}

struct Job {
    limits: Limits,
    moves: MoveList,
    ponder: bool,
    infinite: bool,
}

impl Ears<'_> {
    /// Waits for the next command. Returns false once there will be no more.
    fn next(&mut self) -> bool {
        if self.later.pop(&mut self.line) {
            return true;
        }
        loop {
            let seen = self.inbox.signal().current();
            match self.inbox.read_line(&mut self.line) {
                Read::Line => return true,
                Read::TooLong => say(format_args!("info string line too long\n")),
                Read::Nothing => self.inbox.signal().wait(seen, None),
                Read::Closed => return false,
            }
        }
    }

    /// Obeys commands while the search runs, and returns once it has ended and may be answered.
    fn listen(
        &mut self,
        shared: &Shared<'_, Screen<'_>>,
        watch: &mut Watch,
        done: impl Fn() -> bool,
    ) {
        let clock = shared.limits.clock;
        if !shared.pondering.load(Ordering::Relaxed) && clock.hard != u64::MAX {
            watch.deadline = Some(clock.latest);
        }
        self.recall(shared, watch);
        loop {
            let seen = self.inbox.signal().current();
            self.hear(shared, watch);
            if done() && watch.released {
                return;
            }
            let now = shared.host.nanos();
            let left = watch.deadline.map(|deadline| deadline.saturating_sub(now));
            if left == Some(0) && !done() {
                if watch.answered {
                    say(format_args!("info string the search does not stop\n"));
                    exit(STUCK);
                }
                // Too late to wait for the threads: play the best they have found.
                shared.stop.store(true, Ordering::Relaxed);
                shared.host.mute();
                let (best, ponder) = shared.answer.get();
                let mut reply = Reply::new();
                match write_best_move(&mut reply, best, ponder, shared.host.chess960()) {
                    Ok(()) | Err(_) => send(&reply),
                }
                watch.answered = true;
                watch.deadline = Some(now + PATIENCE_NANOS);
                continue;
            }
            // Once the threads are done only a command can end the wait.
            let left = if done() { None } else { left };
            self.inbox.signal().wait(seen, left);
        }
    }

    /// Finds what was already said about this search before it began.
    ///
    /// A GUI should wait for one answer before it asks for the next. If it does not, `stop` and
    /// `ponderhit` may have come before we got to the `go` they are meant for.
    fn recall(&self, shared: &Shared<'_, Screen<'_>>, watch: &mut Watch) {
        for command in self.later.commands() {
            if matches!(command, Command::Go(_)) {
                // Nothing after this is about us, so nothing could end an endless search.
                if !watch.released {
                    watch.halt(shared);
                }
                return;
            } else if command == Command::Stop {
                watch.halt(shared);
            } else if command == Command::PonderHit {
                watch.ponder_hit(shared);
            }
        }
    }

    /// Reads what has come in during a search.
    fn hear(&mut self, shared: &Shared<'_, Screen<'_>>, watch: &mut Watch) {
        loop {
            match self.inbox.read_line(&mut self.line) {
                Read::Nothing => return,
                Read::TooLong => {
                    say(format_args!("info string line too long\n"));
                    continue;
                }
                Read::Closed => {
                    watch.quitting = true;
                    watch.halt(shared);
                    return;
                }
                Read::Line => {}
            }
            match parse(self.line.as_bytes()) {
                Ok(Command::IsReady) => say(format_args!("readyok\n")),
                Ok(Command::Stop) => {
                    watch.halt(shared);
                    self.keep_for_next();
                }
                Ok(Command::Quit) => {
                    watch.quitting = true;
                    watch.halt(shared);
                }
                Ok(Command::PonderHit) => {
                    watch.ponder_hit(shared);
                    self.keep_for_next();
                }
                Ok(Command::Go(_)) => {
                    self.later.push(self.line.as_bytes());
                    if !watch.released {
                        watch.halt(shared);
                    }
                }
                Ok(Command::Nothing | Command::Debug(_)) => {}
                Ok(_) => self.later.push(self.line.as_bytes()),
                Err(error) => say(format_args!("info string {error}\n")),
            }
        }
    }

    /// The current line may be meant for a search that is still waiting to be started.
    fn keep_for_next(&mut self) {
        if self.later.has_go() {
            self.later.push(self.line.as_bytes());
        }
    }
}

impl Session<'_> {
    fn serve(&mut self) -> i32 {
        let mut stacks = [const { None }; MAX_THREADS];
        loop {
            let Some(mut hash) = self.allocate_table() else {
                say(format_args!("info string not enough memory\n"));
                return 1;
            };
            let threads = self.options.threads.clamp(1, MAX_THREADS);
            let each = size_of::<Option<Searcher<'_>>>() + HISTORY_WORDS * 2 + size_of::<Tally>();
            let home = lazy_map(threads * each + 3 * self.page, self.page, true);
            let Some(mut home) = home.ok().filter(|_| self.make_stacks(&mut stacks, threads))
            else {
                if threads == 1 {
                    say(format_args!("info string not enough memory\n"));
                    return 1;
                }
                say(format_args!(
                    "info string not enough memory for {threads} threads; using one\n"
                ));
                self.options.threads = 1;
                continue;
            };
            let mut library = Library::new(self.page);
            let names = Names {
                tables: self.options.syzygy_path,
                book: self.options.book_file,
                network: self.options.eval_file,
            };
            let Some(shelves) = library.open(&names, self.page) else {
                say(format_args!(
                    "info string the engine was built without a network\n"
                ));
                return 1;
            };
            let next = self.serve_crew(&mut hash, &mut home, &mut stacks, threads, &shelves);
            if let Some(endings) = shelves.endings {
                endings.tables.files.close();
            }
            if let Next::Quit(code) = next {
                return code;
            }
        }
    }

    fn make_stacks(&self, stacks: &mut [Option<ThreadStack>; MAX_THREADS], count: usize) -> bool {
        for (at, stack) in stacks.iter_mut().enumerate() {
            if at >= count {
                *stack = None;
            } else if stack.is_none() {
                *stack = lazy_stack(SEARCH_STACK, self.page);
            }
        }
        stacks.iter().flatten().count() == count
    }

    /// Finds memory for the hash table, settling for less than asked if it must.
    fn allocate_table(&self) -> Option<MemoryMap> {
        let asked = self.options.hash_mb.saturating_mul(1 << 20);
        // Leave some memory to others: running the system out of it gets us killed.
        let most = available_bytes().map_or(usize::MAX, |free| free - free / 16);
        let mut bytes = asked.min(most.max(1 << 20));
        while bytes >= 1 << 20 {
            if let Ok(map) = lazy_map(bytes, self.page, true) {
                if bytes < asked {
                    say(format_args!(
                        "info string only {} MB of hash are available\n",
                        bytes >> 20
                    ));
                }
                return Some(map);
            }
            bytes /= 2;
        }
        None
    }

    fn serve_crew(
        &mut self,
        hash: &mut MemoryMap,
        home: &mut MemoryMap,
        stacks: &mut [Option<ThreadStack>; MAX_THREADS],
        threads: usize,
        shelves: &Shelves<'_>,
    ) -> Next {
        let words = hash.capacity() / size_of::<AtomicU64>() / CLUSTER_WORDS * CLUSTER_WORDS;
        let mut arena = home.arena();
        let (Ok(words), Ok(histories), Ok(tallies)) = (
            hash.arena().alloc_zeroed::<AtomicU64>(words),
            arena.alloc_zeroed::<i16>(threads * HISTORY_WORDS),
            arena.alloc_with(threads, |_| Tally::new()),
        ) else {
            return Next::Quit(1);
        };
        let mut parts = histories.as_chunks_mut::<HISTORY_WORDS>().0.iter_mut();
        #[expect(
            clippy::large_stack_frames,
            reason = "runs at startup on the main stack, which has megabytes"
        )]
        let workers = arena.alloc_with(threads, |_| {
            let histories = Histories::new(parts.next()?)?;
            Some(Worker::new(Neural::new(shelves.network), histories))
        });
        let Ok(workers) = workers else {
            return Next::Quit(1);
        };
        let mut crew = Crew {
            table: HashTable::new(words),
            workers,
            stacks,
            tallies,
            shelves,
        };
        // Touching the pages now is cheaper than during the first search.
        crew.clear_table();
        self.obey(&mut crew)
    }

    /// Handles commands until the crew has to be rebuilt or the session ends.
    fn obey(&mut self, crew: &mut Crew<'_, '_>) -> Next {
        let mut stale = false;
        loop {
            if !self.ears.next() {
                return Next::Quit(0);
            }
            let ask = self.understand(&mut stale);
            // Changed resources are built once the GUI needs them, not for every option.
            if stale && matches!(ask, Ask::Go(_) | Ask::Ready | Ask::NewGame | Ask::Eval) {
                self.ears.later.unpop(self.ears.line.as_bytes());
                return Next::Rebuild;
            }
            match ask {
                Ask::Nothing => {}
                Ask::Go(job) => {
                    if let Some(known) = self.book_move(crew.shelves, &job) {
                        say(format_args!(
                            "info string from the opening book\nbestmove {}\n",
                            known.uci(self.options.chess960)
                        ));
                    } else if let Some(code) = self.search(crew, &job) {
                        return Next::Quit(code);
                    }
                }
                Ask::NewGame => crew.forget(),
                Ask::ClearHash => crew.clear_table(),
                Ask::Eval => self.show_eval(crew),
                Ask::Ready => say(format_args!("readyok\n")),
                Ask::Quit => return Next::Quit(0),
            }
        }
    }

    /// Reads the current line and does everything that needs no search threads.
    fn understand(&mut self, stale: &mut bool) -> Ask {
        let command = match parse(self.ears.line.as_bytes()) {
            Ok(command) => command,
            Err(error) => {
                say(format_args!("info string {error}\n"));
                if error == ParseError::MissingPosition {
                    // Whatever was meant, it was not the position we had.
                    self.game = None;
                }
                return Ask::Nothing;
            }
        };
        match command {
            Command::Uci => Self::introduce(),
            Command::IsReady => return Ask::Ready,
            Command::NewGame => return Ask::NewGame,
            Command::Quit => return Ask::Quit,
            Command::SetOption { name, value } => match self.options.set(name, value) {
                Ok(Change::Resources | Change::Syzygy | Change::BookFile | Change::EvalFile) => {
                    *stale = true;
                }
                Ok(Change::ClearHash) => return Ask::ClearHash,
                Ok(Change::None) => {}
                Err(error) => complain(name, value, error),
            },
            Command::Position { fen, moves } => {
                self.game = match Game::read(fen, moves) {
                    Ok(game) => Some(game),
                    Err(error) => {
                        say(format_args!("info string {error}\n"));
                        None
                    }
                };
            }
            Command::Go(go) => match &self.game {
                Some(game) => return Ask::Go(self.plan(&go, &game.position)),
                None => say(format_args!(
                    "info string no position to search\nbestmove 0000\n"
                )),
            },
            Command::Perft(depth) => self.perft(depth),
            Command::Display => self.display(),
            Command::Eval => return Ask::Eval,
            Command::Bench => say(format_args!(
                "info string start the program as `rage-chess bench`\n"
            )),
            // Without a search there is nothing to stop.
            Command::Debug(_) | Command::Stop | Command::PonderHit | Command::Nothing => {}
        }
        Ask::Nothing
    }

    fn introduce() {
        let mut reply = Reply::new();
        let wrote = reply
            .write_str(concat!(
                "id name rage ",
                env!("CARGO_PKG_VERSION"),
                "\nid author jcalabro\n"
            ))
            .and_then(|()| Options::write_list(&mut reply));
        send(&reply);
        #[cfg(feature = "tune")]
        for param in rage_search::params::ALL {
            say(format_args!(
                "option name {} type spin default {} min {} max {}\n",
                param.name, param.default, param.min, param.max
            ));
        }
        if wrote.is_err() {
            say(format_args!("info string the option list was cut short\n"));
        }
        say(format_args!("uciok\n"));
    }

    fn plan(&self, go: &Go<'_>, position: &Position) -> Job {
        let mut wanted = [Move::NONE; 256];
        let mut count = 0;
        for (slot, text) in wanted.iter_mut().zip(words(go.search_moves)) {
            *slot = position.parse_uci(text).unwrap_or(Move::NONE);
            count += 1;
        }
        let us = position.turn() as usize;
        let overhead = self.options.move_overhead_ms;
        let increment = go.increment.get(us).copied().unwrap_or(0);
        let clock = if go.infinite {
            Clock::UNLIMITED
        } else if let Some(millis) = go.move_time {
            Clock::fixed(millis, overhead)
        } else if let Some(left) = go.time.get(us).copied().flatten() {
            Clock::share(left, increment, go.moves_to_go, overhead)
        } else {
            Clock::UNLIMITED
        };
        Job {
            limits: Limits {
                clock,
                depth: go
                    .depth
                    .map_or(i32::MAX, |d| i32::try_from(d.max(1)).unwrap_or(i32::MAX)),
                nodes: go.nodes.map_or(u64::MAX, |n| n.max(1)),
                mate: go.mate.map(|m| i32::try_from(m.max(1)).unwrap_or(i32::MAX)),
            },
            moves: restrict(position, wanted.get(..count).unwrap_or_default()),
            ponder: go.ponder,
            infinite: go.infinite,
        }
    }

    fn perft(&self, depth: u32) {
        let Some(game) = &self.game else {
            return;
        };
        let start = self.clock.monotonic_nanos().unwrap_or(0);
        let mut total = 0;
        for m in MoveList::legal(&game.position).as_slice() {
            let below = depth
                .checked_sub(1)
                .map_or(0, |rest| perft::perft(&game.position.play(*m), rest));
            total += below;
            say(format_args!("{}: {below}\n", m.uci(self.options.chess960)));
        }
        let spent = self
            .clock
            .monotonic_nanos()
            .unwrap_or(0)
            .saturating_sub(start);
        say(format_args!(
            "\n{total} nodes in {} ms\n",
            spent / 1_000_000
        ));
    }

    fn display(&self) {
        let Some(game) = &self.game else {
            return;
        };
        let position = &game.position;
        say(format_args!(
            "fen {}\nkey {:016x}\nlegal moves {}\ncheck {}\nearlier occurrences {}\n",
            position.fen(),
            position.key(),
            MoveList::legal(position).len(),
            position.in_check(),
            game.keys.occurrences(position)
        ));
    }

    fn show_eval(&self, crew: &mut Crew<'_, '_>) {
        let (Some(game), Some(worker)) = (&self.game, crew.workers.iter_mut().flatten().next())
        else {
            return;
        };
        say(format_args!(
            "static evaluation {} for the side to move\n",
            worker.judge(&game.position)
        ));
    }

    /// A move from the opening book, if there is one and the GUI just wants a move.
    fn book_move(&self, shelves: &Shelves<'_>, job: &Job) -> Option<Move> {
        let book = shelves.book.as_ref()?;
        if !self.options.own_book || job.infinite || job.ponder || self.options.analyse {
            return None;
        }
        let nanos = self.clock.monotonic_nanos().unwrap_or(0);
        let known = book.pick(
            &self.game.as_ref()?.position,
            nanos.wrapping_mul(0x9e37_79b9_7f4a_7c15),
        )?;
        job.moves.as_slice().contains(&known).then_some(known)
    }

    /// Searches while listening for commands. Returns an exit code if the session is over.
    fn search(&mut self, crew: &mut Crew<'_, '_>, job: &Job) -> Option<i32> {
        let game = self.game.as_ref()?;
        let options = &self.options;
        let endings = crew.shelves.endings.map(|e| Endings {
            fifty_moves: options.syzygy_fifty_moves,
            ..e
        });
        let endings = endings.as_ref();
        let screen = Screen::new(self.clock, endings, options.chess960, options.show_wdl);
        let limit = u32::try_from(options.syzygy_probe_limit).unwrap_or(0);
        let men = endings.map_or(0, |e| u32::try_from(e.tables.men).unwrap_or(0).min(limit));
        // At the root the tables choose the moves; after that the search is on its own, to find
        // the way to mate.
        let kept = endings
            .filter(|_| game.position.occupied().len() <= men)
            .and_then(|e| best_kept(e, game, &job.moves));
        let (stop, pondering) = (AtomicBool::new(false), AtomicBool::new(job.ponder));
        let answer = Answer::new();
        crew.table.next_search();
        for tally in crew.tallies {
            tally.clear();
        }
        let shared = Shared {
            table: crew.table,
            host: &screen,
            stop: &stop,
            pondering: &pondering,
            tallies: crew.tallies,
            answer: &answer,
            limits: job.limits,
            lines: options.multi_pv,
            proven_men: if kept.is_some() { 0 } else { men },
            proven_depth: i32::try_from(options.syzygy_probe_depth).unwrap_or(1),
            proof: kept.map(|(_, proof)| proof),
        };
        let root = Root {
            position: &game.position,
            keys: &game.keys,
            moves: kept.as_ref().map_or(&job.moves, |(moves, _)| moves),
        };
        // Something to play in case the search threads do not even get to start.
        let known = crew.table.probe(game.position.key(), 0);
        let known = known.map_or(Move::NONE, |entry| entry.best);
        let first = root.moves.as_slice().first().copied();
        let known = first.map(|m| {
            if root.moves.as_slice().contains(&known) {
                known
            } else {
                m
            }
        });
        answer.publish(known.unwrap_or(Move::NONE), Move::NONE);
        let mut watch = Watch {
            released: !(job.infinite || job.ponder),
            infinite: job.infinite,
            deadline: None,
            quitting: false,
            answered: false,
        };
        let mut outcomes = [None; MAX_THREADS];
        let done = AtomicUsize::new(0);
        let signal = self.ears.inbox.signal();
        let ears = &mut self.ears;
        scope(|s| {
            let mut handles = [const { None }; MAX_THREADS];
            let mut started = 0;
            let hands = crew.workers.iter_mut().flatten();
            let hands = hands.zip(crew.stacks.iter_mut().flatten());
            for (id, ((worker, stack), handle)) in hands.zip(&mut handles).enumerate() {
                let (shared, root, done, stop) = (&shared, &root, &done, &stop);
                let work = move || {
                    let outcome = worker.think(shared, root, id);
                    if id == 0 {
                        stop.store(true, Ordering::Relaxed);
                    }
                    let _ = done.fetch_add(1, Ordering::Release);
                    signal.raise();
                    outcome
                };
                *handle = s.spawn(stack, ThreadConfig::new(), work).ok();
                if handle.is_none() {
                    break;
                }
                started += 1;
            }
            ears.listen(&shared, &mut watch, || {
                done.load(Ordering::Acquire) == started
            });
            for (handle, outcome) in handles.into_iter().zip(&mut outcomes) {
                *outcome = handle.and_then(|h| h.join().ok());
            }
        });
        if !watch.answered {
            Self::conclude(crew, &shared, &outcomes);
        }
        watch.quitting.then_some(0)
    }

    /// Shows the final lines and the best move in one piece.
    fn conclude(
        crew: &Crew<'_, '_>,
        shared: &Shared<'_, Screen<'_>>,
        outcomes: &[Option<Outcome>; MAX_THREADS],
    ) {
        let mut found = [Outcome::NOTHING; MAX_THREADS];
        let mut count = 0;
        for (slot, outcome) in found.iter_mut().zip(outcomes.iter().flatten()) {
            *slot = *outcome;
            count += 1;
        }
        let found = found.get(..count).unwrap_or_default();
        let chosen = if shared.lines > 1 { 0 } else { vote(found) };
        let outcome = found.get(chosen).copied().unwrap_or(Outcome::NOTHING);
        let worker = crew.workers.iter().flatten().nth(chosen);
        let mut reply = Reply::new();
        let lines = shared.lines;
        for rank in 0..lines {
            let Some(report) = worker.and_then(|w| w.line(shared, outcome.depth, rank)) else {
                break;
            };
            shared.host.write(&mut reply, &report);
            if lines > 1 {
                // Many lines do not fit one reply, so each goes on its own.
                send(&reply);
                reply = Reply::new();
            }
        }
        let (best, ponder) = if outcome.best.is_some() {
            (outcome.best, outcome.ponder)
        } else {
            shared.answer.get()
        };
        match write_best_move(&mut reply, best, ponder, shared.host.chess960()) {
            Ok(()) | Err(_) => send(&reply),
        }
    }
}

/// Keeps the moves that preserve the result the tables promise.
fn best_kept(endings: &Endings<'_>, game: &Game, moves: &MoveList) -> Option<(MoveList, Proof)> {
    let position = &game.position;
    let repeated = game.keys.occurrences(position) > 0;
    let proof = endings.prove(position)?;
    let mut best = i32::MIN;
    let mut kept = MoveList::new();
    for m in moves.as_slice() {
        let rank = endings.tables.rank(position, repeated, *m)?;
        if rank > best {
            best = rank;
            kept = MoveList::new();
        }
        if rank == best {
            kept.push(*m);
        }
    }
    Some((kept, proof))
}

/// Memory for what is read from files.
struct Library {
    lists: Option<MemoryMap>,
    heads: Option<MemoryMap>,
    book: Option<MemoryMap>,
    network: Option<MemoryMap>,
}

/// What was read from files.
#[derive(Debug)]
struct Shelves<'a> {
    endings: Option<Endings<'a>>,
    book: Option<Book<'a>>,
    network: Network<'a>,
}

impl Library {
    /// Costs nothing until something is read.
    fn new(page: usize) -> Self {
        Self {
            lists: lazy_map(64 << 20, page, false).ok(),
            heads: lazy_map(256 << 20, page, false).ok(),
            book: None,
            network: None,
        }
    }

    /// Reads what the options name.
    fn open<'a>(&'a mut self, names: &'a Names, page: usize) -> Option<Shelves<'a>> {
        let named = |path: &[u8]| !path.is_empty() && path != b"<empty>";
        let folders = names.tables.as_bytes();
        let (book, network) = (names.book.as_bytes(), names.network.as_bytes());
        let mut chosen = built_in()?;
        if named(network)
            && let Some(other) = open_network(&mut self.network, network, page)
        {
            chosen = other;
        }
        Some(Shelves {
            network: chosen,
            endings: named(folders)
                .then(|| open_tables(&mut self.lists, &mut self.heads, folders))
                .flatten(),
            book: named(book)
                .then(|| open_book(&mut self.book, book, page))
                .flatten(),
        })
    }
}

/// The files that the options name.
struct Names {
    tables: Text<MAX_PATH>,
    book: Text<MAX_PATH>,
    network: Text<MAX_PATH>,
}

/// Looks for endgame tables in some folders.
fn open_tables<'a>(
    lists: &'a mut Option<MemoryMap>,
    heads: &'a mut Option<MemoryMap>,
    folders: &'a [u8],
) -> Option<Endings<'a>> {
    let tables = lists
        .as_mut()
        .zip(heads.as_mut())
        .and_then(|(lists, heads)| {
            let mut shelf = Shelf {
                lists: &mut lists.arena(),
                heads: &mut heads.arena(),
            };
            load_tables(folders, &mut shelf).ok()
        });
    let Some(tables) = tables else {
        say(format_args!(
            "info string not enough memory for the tables\n"
        ));
        return None;
    };
    let usable = tables.results.iter().filter(|(_, t)| t.is_some()).count();
    say(format_args!(
        "info string {usable} endgame tables with up to {} men\n",
        tables.men
    ));
    Some(Endings {
        tables,
        fifty_moves: true,
    })
}

/// Reads a whole file into fresh memory with room for one byte more, starting on a cache line.
fn whole_file<'a>(
    room: &'a mut Option<MemoryMap>,
    path: &[u8],
    largest: usize,
    page: usize,
) -> Option<&'a [u8]> {
    let bytes = file_bytes(path).filter(|b| *b <= largest)?;
    *room = lazy_map(bytes + 2 * page, page, false).ok();
    let mut arena = room.as_mut()?.arena();
    let buffer = arena.alloc_zeroed_aligned::<u8>(bytes + 1, Align::new(64)?);
    read_file(path, buffer.ok()?)
}

fn open_network<'a>(
    room: &'a mut Option<MemoryMap>,
    path: &[u8],
    page: usize,
) -> Option<Network<'a>> {
    let Some(file) = whole_file(room, path, 2 * NETWORK_BYTES, page) else {
        say(format_args!(
            "info string cannot read the network; using the built-in one\n"
        ));
        return None;
    };
    match Network::parse(file) {
        Ok(network) => {
            say(format_args!("info string using another network\n"));
            Some(network)
        }
        Err(why) => {
            say(format_args!(
                "info string {why}; using the built-in network\n"
            ));
            None
        }
    }
}

fn open_book<'a>(room: &'a mut Option<MemoryMap>, path: &[u8], page: usize) -> Option<Book<'a>> {
    let Some(file) = whole_file(room, path, LARGEST_BOOK, page) else {
        say(format_args!("info string cannot read the opening book\n"));
        return None;
    };
    match Book::parse(file) {
        Ok(book) => {
            say(format_args!(
                "info string an opening book with {} moves\n",
                book.len()
            ));
            Some(book)
        }
        Err(why) => {
            say(format_args!("info string {why}\n"));
            None
        }
    }
}

fn complain(name: &[u8], value: &[u8], error: OptionError) {
    #[cfg(feature = "tune")]
    if let (OptionError::Unknown, Some(param), Some(value)) = (
        error,
        rage_search::params::find(name),
        rage_uci::parse_int(value),
    ) {
        param.set(i32::try_from(value).unwrap_or(param.default));
        return;
    }
    #[cfg(not(feature = "tune"))]
    let _ = value;
    say(format_args!(
        "info string {error}: {}\n",
        str::from_utf8(name.get(..64).unwrap_or(name)).unwrap_or("not ASCII")
    ));
}

/// How far a search is from being answered.
#[expect(clippy::struct_excessive_bools, reason = "independent facts")]
struct Watch {
    /// Whether the answer may be given as soon as there is one. Infinite and pondering searches
    /// have to wait for the GUI.
    released: bool,
    infinite: bool,
    /// When to stop waiting for the threads.
    deadline: Option<u64>,
    quitting: bool,
    answered: bool,
}

impl Watch {
    /// The move that was pondered on has been played: from now on time counts.
    fn ponder_hit(&mut self, shared: &Shared<'_, Screen<'_>>) {
        if !shared.pondering.load(Ordering::Relaxed) {
            return;
        }
        shared.pondering.store(false, Ordering::Relaxed);
        self.released |= !self.infinite;
        let (now, clock) = (shared.host.nanos(), shared.limits.clock);
        if now >= clock.soft {
            self.halt(shared);
        } else if clock.hard != u64::MAX {
            self.deadline = Some(clock.latest);
        }
    }

    fn halt(&mut self, shared: &Shared<'_, Screen<'_>>) {
        shared.stop.store(true, Ordering::Relaxed);
        self.released = true;
        let limit = shared.host.nanos().saturating_add(PATIENCE_NANOS / 6);
        self.deadline = Some(self.deadline.map_or(limit, |old| old.min(limit)));
    }
}

impl Crew<'_, '_> {
    /// Empties the hash table, all threads sharing the work.
    fn clear_table(&mut self) {
        let parts = self.workers.len().min(16);
        let table = self.table;
        scope(|s| {
            let mut left = [const { None }; 16];
            for (part, (stack, slot)) in self
                .stacks
                .iter_mut()
                .flatten()
                .zip(&mut left)
                .enumerate()
                .take(parts)
                .skip(1)
            {
                *slot = s
                    .spawn(stack, ThreadConfig::new(), move || {
                        table.clear_part(part, parts);
                    })
                    .ok();
            }
            table.clear_part(0, parts);
            // A part whose thread could not start is done here.
            for (part, slot) in left.iter().enumerate().take(parts).skip(1) {
                if slot.is_none() {
                    table.clear_part(part, parts);
                }
            }
        });
    }

    /// Starts over for a new game.
    fn forget(&mut self) {
        self.clear_table();
        for worker in self.workers.iter_mut().flatten() {
            worker.clear();
        }
    }
}
