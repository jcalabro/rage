//! Checks the rules against published counts and an independent implementation.
#![no_std]
#![no_main]
#![expect(
    clippy::indexing_slicing,
    reason = "a panic in a test is a failed test"
)]

use carbyne_sys::ProcessArgs;
use rage_core::{
    Bitboard, Color, FenError, KeyHistory, Kind, Move, MoveKind, MoveList, MoveSink as _, Observer,
    Piece, Position, Square, Stage, Table, attacks, perft,
};
use rage_testkit::positions::{COUNTS, TOO_MANY_QUEENS};
use rage_testkit::reference::{RefBoard, RefMove, RefMoves, Special};
use rage_testkit::{Failed, Outcome, Rng, Test, Tester, run};

carbyne_sys::entry!(main);

macro_rules! tests {
    ($($name:ident),* $(,)?) => {
        &[$(Test { name: stringify!($name), run: $name }),*]
    };
}

fn main(args: ProcessArgs) -> i32 {
    run(
        args,
        "rules",
        tests![
            published_counts,
            reference_counts,
            agrees_with_reference_from_start,
            agrees_with_reference_in_chess960,
            agrees_with_reference_on_random_boards,
            every_move_code_is_judged_correctly,
            stages_split_the_moves,
            observers_see_every_change,
            notation_round_trips,
            san_examples,
            bad_fens_are_refused,
            odd_fens_are_understood,
            fen_fuzzing,
            exchanges_match_brute_force,
            repetitions_are_counted,
            dead_positions,
            passing_the_turn,
            slider_attacks_match_walking,
            keys_ignore_move_order,
        ],
    )
}

fn load(t: &Tester, fen: &str) -> Result<Position, Failed> {
    match Position::from_fen(fen.as_bytes()) {
        Ok(position) => Ok(position),
        Err(why) => {
            t.fail(format_args!("{fen}: {why}"))?;
            Err(Failed)
        }
    }
}

fn published_counts(t: &Tester) -> Outcome {
    // Depths with up to three million leaves; `RAGE_SCALE` raises the limit.
    let limit = 3_000_000 * u64::from(t.scale());
    for entry in COUNTS {
        let position = load(t, entry.fen)?;
        for (depth, &want) in (1..).zip(entry.nodes) {
            if want > limit {
                break;
            }
            let got = perft::perft(&position, depth);
            t.same(&got, &want, format_args!("{} at depth {depth}", entry.name))?;
            if want < 300_000 {
                let got = perft::perft_playing_all(&position, depth);
                t.same(&got, &want, format_args!("{}, playing all", entry.name))?;
            }
        }
    }
    Ok(())
}

fn reference_counts(t: &Tester) -> Outcome {
    for entry in COUNTS {
        let Some(board) = RefBoard::from_fen(entry.fen.as_bytes()) else {
            return t.fail(format_args!("the reference cannot read {}", entry.fen));
        };
        for (depth, &want) in (1..).zip(entry.nodes) {
            if want > 30_000 {
                break;
            }
            t.same(&board.perft(depth), &want, format_args!("{}", entry.name))?;
        }
    }
    Ok(())
}

const fn square((file, rank): (i8, i8)) -> Square {
    Square::at(file.cast_unsigned(), rank.cast_unsigned())
}

/// Sorts both move lists into sets of 64 x 64 squares and compares them.
fn same_moves(t: &Tester, position: &Position, legal: &MoveList, reference: &RefMoves) -> Outcome {
    let mut ours = [0_u32; 256];
    let mut theirs = [0_u32; 256];
    for (slot, m) in ours.iter_mut().zip(legal.as_slice()) {
        *slot = (u32::from(m.from().number()) << 16)
            | (u32::from(m.to().number()) << 8)
            | m.promotion().map_or(0, |k| u32::from(k.letter()));
    }
    for (slot, m) in theirs.iter_mut().zip(reference.iter()) {
        *slot = m.code();
    }
    ours.sort_unstable();
    theirs.sort_unstable();
    t.ensure(
        legal.len() == reference.len() && ours == theirs,
        format_args!(
            "{}: {} moves, not {}",
            position.fen(),
            legal.len(),
            reference.len()
        ),
    )
}

fn same_board(t: &Tester, position: &Position, board: &RefBoard) -> Outcome {
    let letters = Square::all().map(|s| position.piece_on(s).map_or(b'.', Piece::letter));
    let rights = [
        (Color::White, rage_core::Wing::Queen),
        (Color::White, rage_core::Wing::King),
        (Color::Black, rage_core::Wing::Queen),
        (Color::Black, rage_core::Wing::King),
    ];
    let castling = rights.map(|(color, wing)| {
        position
            .castling()
            .has(color, wing)
            .then(|| position.castling_rook(color, wing).file().cast_signed())
    });
    let same = letters.eq(board.squares.iter().copied())
        && castling == board.castling
        && (position.turn() == Color::White) == board.white_to_move
        && position.en_passant() == board.legal_en_passant().map(square)
        && position.halfmoves() == board.quiet_plies
        && position.fullmoves() == board.move_number
        && position.in_check() == board.in_check();
    t.ensure(same, format_args!("{}: boards differ", position.fen()))?;
    t.ensure(
        *position == position.rebuilt(),
        format_args!("{}: incremental state drifted", position.fen()),
    )
}

fn to_ours(m: RefMove) -> Move {
    let kind = match (m.special, m.promotion.and_then(Kind::from_letter)) {
        (Special::Castle, _) => MoveKind::Castle,
        (Special::EnPassant, _) => MoveKind::EnPassant,
        (Special::None, Some(kind)) => MoveKind::Promote(kind),
        (Special::None, None) => MoveKind::Normal,
    };
    Move::new(square(m.from), square(m.to), kind)
}

/// Plays random moves on both boards at once and compares everything after each.
fn walk_together(t: &Tester, rng: &mut Rng, fen: &str, plies: u32) -> Result<u64, Failed> {
    let mut position = load(t, fen)?;
    let Some(mut board) = RefBoard::from_fen(fen.as_bytes()) else {
        t.fail(format_args!("the reference cannot read {fen}"))?;
        return Err(Failed);
    };
    for ply in 0..plies {
        same_board(t, &position, &board)?;
        let legal = MoveList::legal(&position);
        let reference = board.legal_moves();
        same_moves(t, &position, &legal, &reference)?;
        let random = Move::from_bits(rng.next_u16());
        t.same(
            &position.is_legal(random),
            &legal.as_slice().contains(&random),
            format_args!("{}: legality of {random:?}", position.fen()),
        )?;
        // Pawn moves and captures are picked more often, so that games reach strange endings.
        let pick = |rng: &mut Rng| reference.get(rng.range_usize(reference.len()));
        let mut choice = pick(rng);
        for _ in 0..2 {
            let again = pick(rng);
            if again.is_some_and(|m| m.promotion.is_some() || m.special != Special::None) {
                choice = again;
            }
        }
        let Some(choice) = choice else {
            return Ok(u64::from(ply));
        };
        let m = to_ours(choice);
        t.ensure(
            position.is_legal(m),
            format_args!("{}: {m:?} should be legal", position.fen()),
        )?;
        position = position.play(m);
        board = board.play(choice);
    }
    Ok(u64::from(plies))
}

fn agrees_with_reference_from_start(t: &Tester) -> Outcome {
    let mut plies = 0;
    t.cases(120, |rng, case| {
        let fen = COUNTS.get(case as usize % (COUNTS.len() * 2)).map_or(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            |c| c.fen,
        );
        plies += walk_together(t, rng, fen, 250)?;
        Ok(())
    })?;
    t.note(format_args!("{plies} plies compared"));
    Ok(())
}

fn agrees_with_reference_in_chess960(t: &Tester) -> Outcome {
    let mut plies = 0;
    t.cases(120, |rng, _| {
        let fen = random_chess960(rng);
        plies += walk_together(t, rng, fen.as_str(), 250)?;
        Ok(())
    })?;
    t.note(format_args!("{plies} plies compared"));
    Ok(())
}

fn agrees_with_reference_on_random_boards(t: &Tester) -> Outcome {
    let mut plies = 0;
    t.cases(1500, |rng, _| {
        let fen = random_board(rng);
        if Position::from_fen(fen.as_bytes()).is_ok() {
            plies += walk_together(t, rng, fen.as_str(), 12)?;
        }
        Ok(())
    })?;
    t.note(format_args!("{plies} plies compared"));
    t.ensure(plies > 0, format_args!("no random board was usable"))
}

/// A Chess960 start, each side with its own back rank.
fn random_chess960(rng: &mut Rng) -> rage_core::Text<100> {
    let mut text = rage_core::Text::new();
    let ranks = [back_rank(rng), back_rank(rng)];
    ranks[1]
        .iter()
        .for_each(|b| text.push(b.to_ascii_lowercase()));
    b"/pppppppp/8/8/8/8/PPPPPPPP/"
        .iter()
        .for_each(|b| text.push(*b));
    ranks[0].iter().for_each(|b| text.push(*b));
    b" w ".iter().for_each(|b| text.push(*b));
    for (rank, lower) in [(ranks[0], 0), (ranks[1], 32)] {
        for (file, piece) in (b'A'..).zip(rank) {
            if piece == b'R' {
                text.push(file + lower);
            }
        }
    }
    b" - 0 1".iter().for_each(|b| text.push(*b));
    text
}

fn back_rank(rng: &mut Rng) -> [u8; 8] {
    loop {
        let mut rank = *b"RNBQKBNR";
        rng.shuffle(&mut rank);
        let find = |piece: u8| rank.iter().position(|p| *p == piece).unwrap_or(0);
        let last = |piece: u8| rank.iter().rposition(|p| *p == piece).unwrap_or(0);
        let (king, bishops) = (find(b'K'), (find(b'B'), last(b'B')));
        if find(b'R') < king && king < last(b'R') && bishops.0 % 2 != bishops.1 % 2 {
            return rank;
        }
    }
}

/// Pieces thrown on the board at random; most results are illegal and skipped by the caller.
fn random_board(rng: &mut Rng) -> rage_core::Text<100> {
    let mut squares = [b'.'; 64];
    let mut place = |rng: &mut Rng, piece: u8| {
        let low = if piece.eq_ignore_ascii_case(&b'p') {
            8
        } else {
            0
        };
        let at = low + rng.range_usize(64 - 2 * low);
        if squares[at] == b'.' || !squares[at].eq_ignore_ascii_case(&b'k') {
            squares[at] = piece;
        }
    };
    for _ in 0..rng.range_usize(24) {
        let piece = b"PPPPNBRQpppnbrq"[rng.range_usize(15)];
        place(rng, piece);
    }
    place(rng, b'K');
    place(rng, b'k');
    let mut text = rage_core::Text::new();
    for rank in (0..8).rev() {
        let mut gap = 0;
        for file in 0..8 {
            let piece = squares[rank * 8 + file];
            if piece == b'.' {
                gap += 1;
                continue;
            }
            if gap > 0 {
                text.push(b'0' + gap);
            }
            gap = 0;
            text.push(piece);
        }
        if gap > 0 {
            text.push(b'0' + gap);
        }
        if rank > 0 {
            text.push(b'/');
        }
    }
    let end: &[u8] = if rng.next_bool() {
        b" w - - 0 1"
    } else {
        b" b - - 0 1"
    };
    for b in end {
        text.push(*b);
    }
    text
}

fn every_move_code_is_judged_correctly(t: &Tester) -> Outcome {
    for entry in COUNTS {
        let position = load(t, entry.fen)?;
        let legal = MoveList::legal(&position);
        for bits in 0..=u16::MAX {
            let m = Move::from_bits(bits);
            t.same(
                &position.is_legal(m),
                &legal.as_slice().contains(&m),
                format_args!("{}: legality of code {bits:#x}", entry.name),
            )?;
        }
    }
    Ok(())
}

/// Walks random games from every known position and hands each position to `look`.
fn visit<F>(t: &Tester, games: u32, plies: u32, mut look: F) -> Outcome
where
    F: FnMut(&mut Rng, &Position, &MoveList) -> Outcome,
{
    t.cases(games, |rng, case| {
        let fen = if case % 3 == 2 {
            random_chess960(rng)
        } else {
            load(t, COUNTS[case as usize % COUNTS.len()].fen)?.fen()
        };
        let mut position = load(t, fen.as_str())?;
        for _ in 0..plies {
            let legal = MoveList::legal(&position);
            look(rng, &position, &legal)?;
            let Some(m) = rng.choose(legal.as_slice()) else {
                break;
            };
            position = position.play(*m);
        }
        Ok(())
    })
}

fn stages_split_the_moves(t: &Tester) -> Outcome {
    visit(t, 200, 100, |_, position, legal| {
        let mut noisy = MoveList::new();
        let mut quiet = MoveList::new();
        position.generate(Stage::Noisy, &mut noisy);
        position.generate(Stage::Quiet, &mut quiet);
        let split_well = noisy.as_slice().iter().all(|m| position.is_noisy(*m))
            && !quiet.as_slice().iter().any(|m| position.is_noisy(*m));
        let mut both = noisy;
        quiet.as_slice().iter().for_each(|m| both.push(*m));
        let complete = both.len() == legal.len()
            && legal.as_slice().iter().all(|m| both.as_slice().contains(m));
        t.ensure(
            split_well && complete,
            format_args!("{}: stages are wrong", position.fen()),
        )
    })
}

struct Mirror(Table<Square, Option<Piece>, 64>);

impl Observer for Mirror {
    fn put(&mut self, piece: Piece, square: Square) {
        self.0[square] = Some(piece);
    }
    fn lift(&mut self, _: Piece, square: Square) {
        self.0[square] = None;
    }
}

fn observers_see_every_change(t: &Tester) -> Outcome {
    visit(t, 100, 60, |_, position, legal| {
        for m in legal.as_slice() {
            let mut mirror = Mirror(Table::new([None; 64]));
            for s in Square::all() {
                mirror.0[s] = position.piece_on(s);
            }
            let mut next = *position;
            next.make(*m, &mut mirror);
            t.ensure(
                Square::all().all(|s| mirror.0[s] == next.piece_on(s)),
                format_args!("{}: {m:?} was not fully observed", position.fen()),
            )?;
        }
        Ok(())
    })
}

fn notation_round_trips(t: &Tester) -> Outcome {
    visit(t, 60, 80, |_, position, legal| {
        let fen = position.fen();
        let again = load(t, fen.as_str())?;
        t.ensure(
            again.fen() == fen && again.key() == position.key(),
            format_args!("{fen} does not survive a round trip"),
        )?;
        for m in legal.as_slice() {
            for chess960 in [false, true] {
                // The king's own step can also be an ordinary move in Chess960.
                if !chess960 && m.kind() == MoveKind::Castle && m.from().file() != 4 {
                    continue;
                }
                let text = m.uci(chess960);
                t.same(
                    &position.parse_uci(text.as_bytes()),
                    &Some(*m),
                    format_args!("{fen}: {text}"),
                )?;
            }
            let text = position.san(*m);
            t.same(
                &position.parse_san(text.as_bytes()),
                &Some(*m),
                format_args!("{fen}: {text}"),
            )?;
        }
        Ok(())
    })
}

fn san_examples(t: &Tester) -> Outcome {
    let examples = [
        ("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1", "e1g1", "O-O"),
        ("r3k2r/8/8/8/8/8/8/R3K2R b KQkq - 0 1", "e8c8", "O-O-O"),
        ("4k3/8/8/8/8/8/8/R4RK1 w - - 0 1", "f1d1", "Rfd1"),
        ("4k3/8/8/8/R7/8/8/R5K1 w - - 0 1", "a4a2", "R4a2"),
        ("6k1/5ppp/8/8/8/8/8/K2R4 w - - 0 1", "d1d8", "Rd8#"),
        ("4k3/P7/8/8/8/8/8/4K3 w - - 0 1", "a7a8q", "a8=Q+"),
        ("4k3/8/8/2Pp4/8/8/8/4K3 w - d6 0 2", "c5d6", "cxd6"),
        ("8/5k2/8/8/4Q2Q/8/8/K6Q w - - 0 1", "h4e1", "Qh4e1"),
    ];
    for (fen, uci, san) in examples {
        let position = load(t, fen)?;
        let Some(m) = position.parse_uci(uci.as_bytes()) else {
            return t.fail(format_args!("{fen}: {uci} is not legal"));
        };
        t.same(&position.san(m).as_str(), &san, format_args!("{fen}"))?;
    }
    let position = load(t, examples[2].0)?;
    t.same(
        &position.parse_san(b"Rd1"),
        &None,
        format_args!("ambiguous"),
    )?;
    t.same(&position.parse_san(b""), &None, format_args!("empty"))
}

fn bad_fens_are_refused(t: &Tester) -> Outcome {
    use FenError as E;
    let cases: [(&[u8], E); 24] = [
        (b"", E::Board),
        (b"   ", E::Board),
        (b"8/8/8/8/8/8/8 w - - 0 1", E::Board),
        (b"8/8/8/8/8/8/8/8/8 w - - 0 1", E::Board),
        (
            b"rnbqkbnr/pppppppp/9/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            E::Board,
        ),
        (
            b"rnbqkbnr/pppppppp/8/8/8/7/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            E::Board,
        ),
        (
            b"rnbqkbnrr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            E::Board,
        ),
        (
            b"rnbqkbnr/ppppXppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            E::Board,
        ),
        (b"8/8/8/8/8/8/8/8 w - - 0 1", E::Kings),
        (b"4k3/8/8/8/8/8/8/8 w - - 0 1", E::Kings),
        (b"4k3/8/8/8/8/8/8/3KK3 w - - 0 1", E::Kings),
        (b"4k2P/8/8/8/8/8/8/4K3 w - - 0 1", E::PawnOnEdge),
        (b"4k3/8/8/8/8/8/8/p3K3 w - - 0 1", E::PawnOnEdge),
        (b"4k3/8/8/8/8/P7/PPPPPPPP/4K3 w - - 0 1", E::TooManyPieces),
        (b"4k3/8/8/8/8/QQ6/PPPPPPPP/4K3 w - - 0 1", E::TooManyPieces),
        (TOO_MANY_QUEENS.as_bytes(), E::TooManyPieces),
        (b"4k3/8/8/8/8/8/8/4K3", E::SideToMove),
        (b"4k3/8/8/8/8/8/8/4K3 x - - 0 1", E::SideToMove),
        (b"4k3/8/8/8/8/8/8/4RK2 w - - 0 1", E::KingCanBeTaken),
        (b"8/8/8/3kK3/8/8/8/8 w - - 0 1", E::KingCanBeTaken),
        (b"4k3/8/8/8/8/8/8/4K3 w xyz - 0 1", E::Castling),
        (b"4k3/8/8/8/8/8/8/4K3 w - e9 0 1", E::EnPassant),
        (b"4k3/8/8/8/8/8/8/4K3 w - e3 0 1", E::EnPassant),
        (b"4k3/8/8/8/8/8/8/4K3 w - - -1 1", E::Counter),
    ];
    for (fen, want) in cases {
        let text = str::from_utf8(fen).unwrap_or("?");
        t.same(
            &Position::from_fen(fen).map(|p| p.key()),
            &Err(want),
            format_args!("{text:?}"),
        )?;
    }
    Ok(())
}

fn odd_fens_are_understood(t: &Tester) -> Outcome {
    let cases = [
        // Missing and impossible fields.
        ("4k3/8/8/8/8/8/8/4K3 w", "4k3/8/8/8/8/8/8/4K3 w - - 0 1"),
        (
            "4k3/8/8/8/8/8/8/4K3 w KQkq - 0 0",
            "4k3/8/8/8/8/8/8/4K3 w - - 0 1",
        ),
        (
            "  4k3/8/8/8/8/8/8/4K3   b  -  - 3 9 ",
            "4k3/8/8/8/8/8/8/4K3 b - - 3 9",
        ),
        // No pawn can capture, or the capture would expose the king.
        (
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1",
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1",
        ),
        (
            "8/8/8/8/k2Pp2Q/8/8/3K4 b - d3 0 1",
            "8/8/8/8/k2Pp2Q/8/8/3K4 b - - 0 1",
        ),
        // Shredder letters come back as KQkq when the rook is the outermost one.
        (
            "4k3/8/8/8/8/8/8/R3K2R w HA - 0 1",
            "4k3/8/8/8/8/8/8/R3K2R w KQ - 0 1",
        ),
        (
            "4k3/8/8/8/8/8/8/RR2K3 w B - 0 1",
            "4k3/8/8/8/8/8/8/RR2K3 w B - 0 1",
        ),
        (
            "4k3/8/8/8/8/8/8/4K3 w - - 99999999 99999999",
            "4k3/8/8/8/8/8/8/4K3 w - - 99999 99999",
        ),
    ];
    for (fen, want) in cases {
        t.same(
            &load(t, fen)?.fen().as_str(),
            &want,
            format_args!("{fen:?}"),
        )?;
    }
    Ok(())
}

fn fen_fuzzing(t: &Tester) -> Outcome {
    let mut accepted = 0_u32;
    t.cases(60_000, |rng, case| {
        let mut bytes = [0_u8; 120];
        let source = COUNTS[case as usize % COUNTS.len()].fen.as_bytes();
        bytes[..source.len()].copy_from_slice(source);
        let len = if rng.chance(1, 8) {
            rng.range_usize(source.len())
        } else {
            source.len()
        };
        for _ in 0..rng.range_inclusive_u64(1, 4) {
            let at = rng.range_usize(source.len());
            bytes[at] = if rng.next_bool() {
                b"/12345678KQRBNPkqrbnp -wabcdefgh"[rng.range_usize(32)]
            } else {
                rng.next_u8()
            };
        }
        let Ok(position) = Position::from_fen(&bytes[..len]) else {
            return Ok(());
        };
        accepted += 1;
        let legal = MoveList::legal(&position);
        t.ensure(
            position == position.rebuilt() && legal.len() <= 218,
            format_args!("{}: accepted but broken", position.fen()),
        )?;
        for m in legal.as_slice() {
            let next = position.play(*m);
            t.ensure(
                next == next.rebuilt(),
                format_args!("{}: broken by {m:?}", position.fen()),
            )?;
        }
        Ok(())
    })?;
    t.ensure(
        accepted > 100,
        format_args!("only {accepted} mutants were accepted"),
    )
}

/// The value of a capture sequence by plain recursion, with the same rule of using the cheapest
/// piece and never taking a defended piece with the king.
fn exchange_value(position: &Position, m: Move) -> i32 {
    let value = |kind: Kind| [100, 320, 320, 500, 950, 0][kind as usize];
    let to = m.to();
    let us = position.turn();
    let mut occupied = (position.occupied() & !m.from().bit()) | to.bit();
    if m.kind() == MoveKind::EnPassant {
        occupied &= !to.ahead(!us).bit();
    }
    let victim = position.captured(m).map_or(0, value);
    let mover = position.piece_on(m.from()).map_or(0, |p| value(p.kind()));
    let (won, standing) = m.promotion().map_or((victim, mover), |kind| {
        (victim + value(kind) - value(Kind::Pawn), value(kind))
    });
    won - recapture(position, to, occupied, !us, standing, &value)
}

fn recapture(
    position: &Position,
    to: Square,
    occupied: Bitboard,
    side: Color,
    standing: i32,
    value: &dyn Fn(Kind) -> i32,
) -> i32 {
    let attackers = position.attackers(to, occupied) & occupied;
    let own = attackers & position.side(side);
    let Some(kind) = Kind::ALL
        .into_iter()
        .find(|kind| (own & position.kind(*kind)).is_some())
    else {
        return 0;
    };
    let from = (own & position.kind(kind)).lowest();
    let left = occupied & !from.bit();
    if kind == Kind::King {
        let enemies = position.attackers(to, left) & left & position.side(!side);
        if enemies.is_some() {
            return 0;
        }
    }
    (standing - recapture(position, to, left, !side, value(kind), value)).max(0)
}

fn exchanges_match_brute_force(t: &Tester) -> Outcome {
    visit(t, 300, 80, |rng, position, legal| {
        for m in legal.as_slice() {
            if m.kind() == MoveKind::Castle {
                continue;
            }
            let want = exchange_value(position, *m);
            for threshold in [
                want,
                want + 1,
                want - 1,
                0,
                rng.range_u32(2000).cast_signed() - 1000,
            ] {
                t.same(
                    &position.exchange_gains(*m, threshold),
                    &(want >= threshold),
                    format_args!(
                        "{}: {m:?} is worth {want}, asked {threshold}",
                        position.fen()
                    ),
                )?;
            }
        }
        Ok(())
    })
}

fn repetitions_are_counted(t: &Tester) -> Outcome {
    let mut position = Position::start();
    let mut history = KeyHistory::new();
    let shuffle: [&[u8]; 4] = [b"g1f3", b"g8f6", b"f3g1", b"f6g8"];
    for ply in 1..=5000_usize {
        let Some(m) = position.parse_uci(shuffle[(ply - 1) % 4]) else {
            return t.fail(format_args!("the shuffle is not legal"));
        };
        history.push(&position);
        position = position.play(m);
        // The first shuffle returns to the starting position after four plies.
        let before = ply / 4;
        let counted = history.occurrences(&position).min(3);
        t.same(
            &counted,
            &before.min(3),
            format_args!("occurrences at ply {ply}"),
        )?;
        t.same(
            &history.repeats(&position, 0),
            &(before >= 2),
            format_args!("game, ply {ply}"),
        )?;
        t.same(
            &history.repeats(&position, ply + 1),
            &(before >= 1),
            format_args!("search, {ply}"),
        )?;
    }
    Ok(())
}

fn dead_positions(t: &Tester) -> Outcome {
    let cases = [
        ("4k3/8/8/8/8/8/8/4K3 w - - 0 1", true),
        ("4k3/8/8/8/8/8/8/4KN2 w - - 0 1", true),
        ("4k3/8/8/8/8/8/8/4KB2 w - - 0 1", true),
        ("4kb2/8/8/8/8/8/8/2B1K3 w - - 0 1", true),
        ("4kb2/8/8/8/8/8/8/4KB2 w - - 0 1", false),
        ("4kn2/8/8/8/8/8/8/4KB2 w - - 0 1", false),
        ("4k3/8/8/8/8/8/8/3NKN2 w - - 0 1", false),
        ("4k3/8/8/8/8/8/P7/4K3 w - - 0 1", false),
        ("4k3/8/8/8/8/8/8/4KR2 w - - 0 1", false),
        ("4k3/8/8/8/8/8/8/4KQ2 w - - 0 1", false),
    ];
    for (fen, want) in cases {
        t.same(&load(t, fen)?.is_dead(), &want, format_args!("{fen}"))?;
    }
    Ok(())
}

fn passing_the_turn(t: &Tester) -> Outcome {
    visit(t, 60, 60, |_, position, _| {
        if position.in_check() {
            return Ok(());
        }
        let passed = position.pass();
        t.ensure(
            passed == passed.rebuilt() && passed.turn() != position.turn(),
            format_args!("{}: passing broke the position", position.fen()),
        )?;
        t.ensure(
            passed.repeatable() == 0,
            format_args!("a pass must end repetition"),
        )
    })
}

fn slider_attacks_match_walking(t: &Tester) -> Outcome {
    t.cases(20_000, |rng, _| {
        let occupied = Bitboard(rng.next_u64() & rng.next_u64());
        let from = Square::new(rng.next_u8());
        let walk = |steps: [(i8, i8); 4]| {
            let mut seen = Bitboard::EMPTY;
            for (df, dr) in steps {
                let (mut file, mut rank) = (from.file().cast_signed(), from.rank().cast_signed());
                loop {
                    file += df;
                    rank += dr;
                    if !(0..8).contains(&file) || !(0..8).contains(&rank) {
                        break;
                    }
                    let s = square((file, rank));
                    seen |= s.bit();
                    if occupied.has(s) {
                        break;
                    }
                }
            }
            seen
        };
        let rook = walk([(0, 1), (1, 0), (0, -1), (-1, 0)]);
        let bishop = walk([(1, 1), (1, -1), (-1, -1), (-1, 1)]);
        t.same(
            &attacks::rook(from, occupied),
            &rook,
            format_args!("rook {from}"),
        )?;
        t.same(
            &attacks::bishop(from, occupied),
            &bishop,
            format_args!("bishop {from}"),
        )?;
        // Two squares see each other over an empty board exactly when a line joins them.
        let to = Square::new(rng.next_u8());
        let joined = attacks::queen(from, Bitboard::EMPTY).has(to);
        let line = attacks::line_through(from, to);
        t.same(&line.is_some(), &joined, format_args!("line {from} {to}"))?;
        t.ensure(
            !joined || (line.has(from) && line.has(to) && !attacks::between(from, to).has(to)),
            format_args!("line {from} {to}"),
        )
    })
}

fn keys_ignore_move_order(t: &Tester) -> Outcome {
    let orders: [[&[u8]; 4]; 2] = [
        [b"e2e3", b"e7e6", b"g1f3", b"b8c6"],
        [b"g1f3", b"b8c6", b"e2e3", b"e7e6"],
    ];
    let ends = orders.map(|order| {
        order.iter().fold(Position::start(), |p, text| {
            p.parse_uci(text).map_or(p, |m| p.play(m))
        })
    });
    t.same(
        &ends[0].key(),
        &ends[1].key(),
        format_args!("transposition"),
    )?;
    t.ensure(
        ends[0].pawn_key() == ends[1].pawn_key(),
        format_args!("pawn keys"),
    )?;
    let quiet = Position::start()
        .parse_uci(b"g1f3")
        .map(|m| Position::start().play(m));
    t.ensure(
        quiet.is_some_and(|p| {
            p.pawn_key() == Position::start().pawn_key() && p.key() != Position::start().key()
        }),
        format_args!("a knight move must not touch the pawn key"),
    )
}
