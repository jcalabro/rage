//! Checks the endgame tables against the rules of chess, and that damaged files do no harm.
#![no_std]
#![no_main]

use carbyne_alloc::{Arena, MapConfig, MemoryMap};
use carbyne_sys::ProcessArgs;
use rage_core::{Position, Square, Text};
use rage_tb::{Book, BookMove, Contents, Files, Material, Table, Tables, Verdict};
use rage_testkit::{Outcome, Rng, Test, Tester, run};

carbyne_sys::entry!(main);

fn main(args: ProcessArgs) -> i32 {
    macro_rules! list {
        ($($name:ident),* $(,)?) => {
            &[$(Test { name: stringify!($name), run: $name }),*]
        };
    }
    run(
        args,
        "tables",
        list![
            names_are_the_usual_ones,
            results_follow_from_the_moves,
            known_positions,
            damaged_tables_do_no_harm,
            books,
            damaged_books
        ],
    )
}

type Pair = (&'static str, &'static [u8], &'static [u8]);

macro_rules! table {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!("data/", $name, ".rtbw")).as_slice(),
            include_bytes!(concat!("data/", $name, ".rtbz")).as_slice(),
        )
    };
}

/// All there is with three men, and some with four that have unusual layouts.
static FIXTURES: [Pair; 8] = [
    table!("KQvK"),
    table!("KRvK"),
    table!("KBvK"),
    table!("KNvK"),
    table!("KPvK"),
    table!("KNvKN"),
    table!("KBvKN"),
    table!("KBvKB"),
];

/// Table files in memory, results first.
struct Memory<'a> {
    files: [[&'a [u8]; FIXTURES.len()]; 2],
}

impl Files for Memory<'_> {
    fn read(&self, table: usize, contents: Contents, offset: u64, to: &mut [u8]) -> bool {
        let [results, distances] = &self.files;
        let files = match contents {
            Contents::Results => results,
            Contents::Distances => distances,
        };
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let found = files
            .get(table)
            .and_then(|f| f.get(start..)?.get(..to.len()));
        if let Some(found) = found {
            to.copy_from_slice(found);
        }
        found.is_some()
    }
}

type Listed<'a> = [(u64, Option<Table<'a>>); FIXTURES.len()];

/// Reads the heads of all files, which are sorted by their material's key on the way.
fn load<'a>(files: &mut Memory<'a>, arena: &mut Arena<'a>) -> [Listed<'a>; 2] {
    let material = |name: &str| {
        Material::all(4)
            .find(|m| m.name().as_str() == name)
            .unwrap_or(Material::NONE)
    };
    let mut order = [0_usize; FIXTURES.len()];
    for (at, slot) in order.iter_mut().enumerate() {
        *slot = at;
    }
    let of = |at: usize| FIXTURES.get(at).map_or(Material::NONE, |f| material(f.0));
    order.sort_unstable_by_key(|at| of(*at).key());
    files.files = files
        .files
        .map(|list| order.map(|at| list.get(at).copied().unwrap_or_default()));
    let sorts = [Contents::Results, Contents::Distances];
    let mut nth = 0;
    sorts.map(|contents| {
        let list = files.files.get(nth).copied().unwrap_or_default();
        nth += 1;
        let mut each = order.iter().zip(list);
        [(); FIXTURES.len()].map(|()| {
            let (at, file) = each.next().unwrap_or((&0, &[]));
            let material = of(*at);
            let lengths = arena.alloc_zeroed::<u8>(1 << 13).unwrap_or_default();
            let table = Table::parse(contents, material, file, lengths, file.len() as u64);
            (material.key(), table)
        })
    })
}

fn memory(t: &Tester, bytes: usize) -> Result<MemoryMap, rage_testkit::Failed> {
    MemoryMap::with_config(bytes, MapConfig::for_args(&t.args()))
        .map_err(|_error| t.failed(format_args!("no memory")))
}

fn originals() -> Memory<'static> {
    let mut files = [[[].as_slice(); FIXTURES.len()]; 2];
    let [results, distances] = &mut files;
    for ((result, distance), fixture) in results.iter_mut().zip(distances).zip(&FIXTURES) {
        *result = fixture.1;
        *distance = fixture.2;
    }
    Memory { files }
}

fn names_are_the_usual_ones(t: &Tester) -> Outcome {
    // How many tables there are, from the set that everybody uses.
    for (men, count) in [(3, 5), (4, 35), (5, 145), (6, 510)] {
        let got = Material::all(men).count();
        t.ensure(got == count, format_args!("{got} tables up to {men} men"))?;
    }
    for name in ["KQvK", "KRPvKR", "KBNvK", "KQQvKQR", "KPPvKPP", "KRvKBN"] {
        // The last one is not how the file is called.
        let known = Material::all(6).any(|m| m.name().as_str() == name);
        t.ensure(known == (name != "KRvKBN"), format_args!("{name}"))?;
    }
    Ok(())
}

/// Runs a check on every legal position of a table with three men, or on every `step`th.
fn every_position<F>(letter: u8, step: usize, mut check: F) -> Outcome
where
    F: FnMut(&Position) -> Outcome,
{
    for number in (0..64_usize * 64 * 64 * 2).step_by(step) {
        let squares = [number & 63, (number >> 6) & 63, (number >> 12) & 63];
        let mut fen = Text::<100>::new();
        for rank in (0..8).rev() {
            for file in 0..8 {
                let here = |at: usize| squares.get(at) == Some(&(rank * 8 + file));
                fen.push(match (here(0), here(1), here(2)) {
                    (true, ..) => b'K',
                    (_, true, _) => b'k',
                    (_, _, true) => letter,
                    _ => b'1',
                });
            }
            if rank > 0 {
                fen.push(b'/');
            }
        }
        let turn = if number >> 18 == 0 { b'w' } else { b'b' };
        for byte in [b' ', turn].into_iter().chain(*b" - - 0 1") {
            fen.push(byte);
        }
        if let Ok(position) = Position::from_fen(fen.as_bytes())
            && position.occupied().len() == 3
        {
            check(&position)?;
        }
    }
    Ok(())
}

/// A position is worth the best of what its moves lead to. With mate and stalemate as the only
/// given values, that proves the tables with three men right.
fn results_follow_from_the_moves(t: &Tester) -> Outcome {
    let mut files = originals();
    let mut map = memory(t, 1 << 20)?;
    let [results, distances] = load(&mut files, &mut map.arena());
    let tables = Tables {
        files,
        results: &results,
        distances: &distances,
        men: 4,
    };
    let mut positions = 0;
    // Everything in the long run, and a sample for the check before every commit.
    let step = if t.scale() > 1 { 1 } else { 509 };
    for letter in *b"QRBNPqrbnp" {
        every_position(letter, step, |position| {
            positions += 1;
            let missing = || t.failed(format_args!("no answer for {}", position.fen()));
            let moves = rage_core::MoveList::legal(position);
            let mut best = if position.in_check() { -2 } else { 0 };
            if !moves.is_empty() {
                best = -2;
            }
            let (mut soonest, mut latest) = (i32::MAX, 0);
            for m in moves.as_slice() {
                let after = position.play(*m);
                best = best.max(-(tables.verdict(&after).ok_or_else(missing)? as i32));
                let distance = tables.distance(&after).ok_or_else(missing)?;
                let pawn = position.pieces(position.turn(), rage_core::Kind::Pawn);
                let resets = pawn.has(m.from()) || position.captured(*m).is_some();
                let distance = if resets { 0 } else { distance.abs() };
                if tables.verdict(&after) == Some(Verdict::Loss) {
                    soonest = soonest.min(distance);
                }
                latest = latest.max(distance);
            }
            let verdict = tables.verdict(position).ok_or_else(missing)? as i32;
            t.ensure(
                verdict == best,
                format_args!("{verdict} instead of {best}: {}", position.fen()),
            )?;
            // One ply more than the best move leaves, or two where the table has rounded.
            let distance = tables.distance(position).ok_or_else(missing)?;
            let good = match verdict {
                2 => (soonest..=soonest + 2).contains(&distance),
                -2 => (latest..=latest + 2).contains(&-distance),
                _ => distance == 0,
            };
            t.ensure(
                good,
                format_args!(
                    "distance {distance}, moves have {soonest} or {latest}: {}",
                    position.fen()
                ),
            )
        })?;
    }
    t.note(format_args!("{positions} positions"));
    t.ensure(
        positions > 5_000,
        format_args!("only {positions} positions"),
    )
}

fn known_positions(t: &Tester) -> Outcome {
    let mut files = originals();
    let mut map = memory(t, 1 << 20)?;
    let [results, distances] = load(&mut files, &mut map.arena());
    let tables = Tables {
        files,
        results: &results,
        distances: &distances,
        men: 4,
    };
    let known = [
        ("8/8/8/8/8/2k5/8/K6Q w - - 0 1", Some(Verdict::Win)),
        ("8/8/8/8/8/2k5/8/K6R b - - 0 1", Some(Verdict::Loss)),
        // The queen is lost, or the defender is stalemated.
        ("8/8/8/8/8/8/1qk5/K7 w - - 0 1", Some(Verdict::Loss)),
        ("8/8/8/8/8/1q6/8/K1k5 w - - 0 1", Some(Verdict::Draw)),
        ("8/8/8/3k4/8/8/3P4/3K4 b - - 0 1", Some(Verdict::Draw)),
        ("8/8/8/8/8/8/8/K1k5 w - - 0 1", Some(Verdict::Draw)),
        // Four men without a table, five men, and castling.
        ("8/8/8/8/2k5/8/r7/4K2Q w - - 0 1", None),
        ("8/8/8/4p3/2k5/8/r7/4K2Q w - - 0 1", None),
        ("4k3/8/8/8/8/8/8/4K2R w K - 0 1", None),
    ];
    for (fen, expected) in known {
        let Ok(position) = Position::from_fen(fen.as_bytes()) else {
            return t.fail(format_args!("bad position {fen}"));
        };
        let got = tables.verdict(&position);
        t.ensure(
            got == expected,
            format_args!("{got:?} instead of {expected:?}: {fen}"),
        )?;
    }
    // Moves that keep the win rank above those that do not.
    let position = Position::from_fen(b"8/8/8/8/8/1k6/7R/K7 w - - 0 1");
    let Ok(position) = position else {
        return t.fail(format_args!("bad position"));
    };
    for m in rage_core::MoveList::legal(&position).as_slice() {
        let rank = tables.rank(&position, false, *m);
        // Only on c2 can the rook be taken.
        let expected = if m.to() == Square::at(2, 1) { 0 } else { 1000 };
        t.ensure(rank == Some(expected), format_args!("{rank:?} for {m:?}"))?;
    }
    Ok(())
}

/// Flips bits, cuts files short, and swaps them. The answers may be wrong, but nothing may
/// break and every probe has to end.
fn damaged_tables_do_no_harm(t: &Tester) -> Outcome {
    t.cases(50, |rng, _| {
        let mut map = memory(t, 1 << 21)?;
        let mut arena = map.arena();
        let mut files = originals();
        for file in files.files.iter_mut().flatten() {
            let mut from = file.iter();
            let copy = arena.alloc_with(file.len(), |_| from.next().copied().unwrap_or(0));
            let Ok(copy) = copy else {
                return t.fail(format_args!("no memory"));
            };
            let len = damage(rng, copy);
            *file = copy.get(..len).unwrap_or_default();
        }
        let [results, distances] = load(&mut files, &mut arena);
        let tables = Tables {
            files,
            results: &results,
            distances: &distances,
            men: 4,
        };
        for _ in 0..200 {
            let mut fen = Text::<100>::new();
            let squares = [(); 4].map(|()| rng.range_u32(64));
            let last = *rng.choose(b"QRBNPqrbnp1").unwrap_or(&b'1');
            let other = *rng.choose(b"1111bn").unwrap_or(&b'1');
            for rank in (0..8).rev() {
                for file in 0..8 {
                    let at = squares.iter().position(|s| *s == rank * 8 + file);
                    let letters = [b'K', b'k', last, other];
                    fen.push(at.and_then(|at| letters.get(at)).copied().unwrap_or(b'1'));
                }
                if rank > 0 {
                    fen.push(b'/');
                }
            }
            for byte in *b" w - - 0 1" {
                fen.push(byte);
            }
            if let Ok(position) = Position::from_fen(fen.as_bytes()) {
                let _ = tables.verdict(&position);
                let _ = tables.distance(&position);
            }
        }
        Ok(())
    })
}

/// Damages a file in one of several ways and returns its new length.
fn damage(rng: &mut Rng, file: &mut [u8]) -> usize {
    let len = file.len();
    // The head decides where everything else is, so it gets most of the damage.
    let place = |rng: &mut Rng| {
        let reach = if rng.next_bool() { len } else { len.min(80) };
        rng.range_u32(u32::try_from(reach).unwrap_or(1)) as usize
    };
    match rng.range_u32(8) {
        0..=4 => {
            for _ in 0..=rng.range_u32(6) {
                let at = place(rng);
                if let Some(byte) = file.get_mut(at) {
                    *byte ^= 1 << rng.range_u32(8);
                }
            }
            len
        }
        5 => {
            let at = place(rng);
            let byte = rng.next_u8();
            file.get_mut(at..).unwrap_or_default().fill(byte);
            len
        }
        6 => place(rng),
        _ => len,
    }
}

static BOOK: &[u8] = include_bytes!("data/tiny.book");

fn books(t: &Tester) -> Outcome {
    let book = Book::parse(BOOK).map_err(|e| t.failed(format_args!("{e}")))?;
    let start = Position::start();
    let moves = book.moves(&start).count();
    t.ensure(moves > 1, format_args!("only {moves} moves"))?;
    // Every suggestion comes up as often as its weight says.
    let total: u32 = book.moves(&start).map(|m| u32::from(m.weight)).sum();
    let rounds = 1000 * total;
    let random = |n: u32| u64::MAX / u64::from(rounds) * u64::from(n) + 1;
    for m in book.moves(&start) {
        let picked = (0..rounds).filter(|n| book.pick(&start, random(*n)) == Some(m.best));
        let (picked, wanted) = (picked.count(), usize::from(m.weight) * 1000);
        t.ensure(
            picked.abs_diff(wanted) < 10,
            format_args!("{picked} times instead of {wanted}"),
        )?;
    }
    // A position the book does not know.
    let mut lost = start;
    for m in [b"a2a4", b"h7h5", b"a4a5", b"h5h4"] {
        let Some(m) = lost.parse_uci(m) else {
            return t.fail(format_args!("a legal move is missing"));
        };
        lost = lost.play(m);
    }
    t.same(
        &book.pick(&lost, 1),
        &None,
        format_args!("an unknown position"),
    )?;
    // An entry is the same after a round trip.
    for entry in book.moves(&start) {
        t.same(
            &BookMove::from_bytes(entry.to_bytes()),
            &entry,
            format_args!("entry"),
        )?;
    }
    Ok(())
}

/// Any change to a book is noticed.
fn damaged_books(t: &Tester) -> Outcome {
    let mut copy = [0; 16 << 10];
    let Some(copy) = copy.get_mut(..BOOK.len()) else {
        return t.fail(format_args!("the test book has grown"));
    };
    let size = u32::try_from(BOOK.len()).unwrap_or(1);
    t.cases(2000, |rng, _| {
        copy.copy_from_slice(BOOK);
        let at = rng.range_u32(size) as usize;
        if let Some(byte) = copy.get_mut(at) {
            *byte ^= 1 << rng.range_u32(8);
        }
        t.ensure(
            Book::parse(copy).is_err(),
            format_args!("byte {at} differs"),
        )?;
        let short = copy.get(..rng.range_u32(size) as usize).unwrap_or_default();
        t.ensure(Book::parse(short).is_err(), format_args!("cut short"))
    })
}
