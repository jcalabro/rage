//! Checks the game format, the generator and the batches.
#![no_std]
#![no_main]

use carbyne_sys::ProcessArgs;
use rage_core::{MoveList, Position};
use rage_data::{
    Chunks, Ending, FormatError, GameWriter, Orders, Ply, Samples, Totals, file_header, generate,
};
use rage_search::Classic;
use rage_testkit::{Outcome, Rng, Test, Tester, run};

carbyne_sys::entry!(main);

fn main(args: ProcessArgs) -> i32 {
    let tests = [
        Test {
            name: "games_survive_storage",
            run: games_survive_storage,
        },
        Test {
            name: "damage_is_noticed",
            run: damage_is_noticed,
        },
        Test {
            name: "generated_games_are_legal",
            run: generated_games_are_legal,
        },
    ];
    run(args, "data", &tests)
}

fn ply(rng: &mut Rng, position: &Position) -> Option<Ply> {
    Some(Ply {
        played: *rng.choose(MoveList::legal(position).as_slice())?,
        score: rng.next_u16().cast_signed(),
        eval: rng.next_u16().cast_signed(),
        depth: rng.next_u8(),
        flags: rng.next_u8() & 7,
        nodes: rng.next_u32(),
    })
}

/// Writes random games, some of them abandoned, and reads them back.
fn games_survive_storage(t: &Tester) -> Outcome {
    t.cases(40, |rng, _| {
        let mut file = [0_u8; 1 << 16];
        let mut text = [0_u8; 128];
        let header = file_header(&mut text, b"note=test\n").unwrap_or_default();
        let mut used = header.len();
        file.get_mut(..used)
            .unwrap_or_default()
            .copy_from_slice(header);
        let mut kept = [None::<(u8, [Option<Ply>; 40])>; 32];
        let mut count = 0;
        let mut buffer = [0_u8; 1 << 14];
        let mut writer = GameWriter::new(&mut buffer);
        for _ in 0..rng.range_u32(24) {
            let mut position = Position::start();
            t.ensure(
                writer.begin(position.fen().as_bytes()),
                format_args!("no room"),
            )?;
            let mut plies = [None; 40];
            for slot in plies.iter_mut().take(rng.range_u32(40) as usize) {
                let Some(ply) = ply(rng, &position) else {
                    break;
                };
                t.ensure(writer.add(ply), format_args!("no room"))?;
                position = position.play(ply.played);
                *slot = Some(ply);
            }
            if rng.chance(3, 4) {
                let result = rng.range_u32(3).to_le_bytes()[0];
                writer.finish(result, Ending::Repetition, 5);
                if let Some(slot) = kept.get_mut(count) {
                    *slot = Some((result, plies));
                }
                count += 1;
            }
            if rng.chance(1, 5) || writer.len() > 1 << 13 {
                let _ = writer.flush(|chunk| {
                    let place = file.get_mut(used..used + chunk.len());
                    place.unwrap_or_default().copy_from_slice(chunk);
                    used += chunk.len();
                    true
                });
            }
        }
        let _ = writer.flush(|chunk| {
            let place = file.get_mut(used..used + chunk.len());
            place.unwrap_or_default().copy_from_slice(chunk);
            used += chunk.len();
            true
        });
        let chunks = Chunks::new(file.get(..used).unwrap_or_default());
        let Ok(chunks) = chunks else {
            return t.fail(format_args!("cannot read the header"));
        };
        t.ensure(chunks.text == b"note=test\n", format_args!("wrong text"))?;
        let mut expected = kept.iter().flatten();
        for chunk in chunks {
            let Ok(chunk) = chunk else {
                return t.fail(format_args!("cannot read a chunk"));
            };
            t.ensure(chunk.is_whole(), format_args!("wrong checksum"))?;
            for game in chunk.games() {
                let Some((result, plies)) = expected.next() else {
                    return t.fail(format_args!("too many games"));
                };
                let same = game.result == *result
                    && game.ending == Ending::Repetition
                    && game.random_plies == 5
                    && game.plies().eq(plies.iter().flatten().copied());
                t.ensure(same, format_args!("a game has changed"))?;
                t.ensure(
                    !{
                        let mut replay = Samples::new(&game);
                        let _ = replay.by_ref().count();
                        replay.is_broken()
                    },
                    format_args!("a legal game was called broken"),
                )?;
            }
        }
        t.ensure(expected.next().is_none(), format_args!("games are missing"))
    })
}

/// Cuts files short and flips bits. Reading must neither fail nor believe what it reads.
fn damage_is_noticed(t: &Tester) -> Outcome {
    let mut file = [0_u8; 4096];
    let mut text = [0_u8; 64];
    let header = file_header(&mut text, b"x").unwrap_or_default();
    let start = header.len();
    file.get_mut(..start)
        .unwrap_or_default()
        .copy_from_slice(header);
    let mut buffer = [0_u8; 2048];
    let mut writer = GameWriter::new(&mut buffer);
    let _ = writer.begin(b"8/8/8/8/8/8/8/8 w - - 0 1");
    writer.finish(1, Ending::Mate, 0);
    let mut end = start;
    let _ = writer.flush(|chunk| {
        file.get_mut(start..start + chunk.len())
            .unwrap_or_default()
            .copy_from_slice(chunk);
        end += chunk.len();
        true
    });
    let good = |file: &[u8]| {
        Chunks::new(file).is_ok_and(|mut chunks| {
            let first = chunks.next();
            first.is_some_and(|c| c.is_ok_and(|c| c.is_whole())) && chunks.next().is_none()
        })
    };
    t.ensure(
        good(file.get(..end).unwrap_or_default()),
        format_args!("a good file was refused"),
    )?;
    for len in 0..end {
        let cut = file.get(..len).unwrap_or_default();
        t.ensure(!good(cut), format_args!("{len} of {end} bytes passed"))?;
    }
    let counts = start + 8..start + 16;
    for at in (0..end).filter(|at| !counts.contains(at)) {
        let mut damaged = file;
        if let Some(byte) = damaged.get_mut(at) {
            *byte ^= 0x10;
        }
        let damaged = damaged.get(..end).unwrap_or_default();
        t.ensure(!good(damaged), format_args!("damage at {at} was missed"))?;
        if let Ok(chunks) = Chunks::new(damaged) {
            for chunk in chunks.flatten() {
                for game in chunk.games() {
                    let _ = Samples::new(&game).count();
                }
            }
        }
    }
    let wrong = Chunks::new(b"PNG").err();
    t.ensure(
        wrong == Some(FormatError::NotGames),
        format_args!("{wrong:?}"),
    )
}

/// Plays a few games and replays them.
fn generated_games_are_legal(t: &Tester) -> Outcome {
    let orders = Orders {
        seed: 3,
        nodes: 300,
        positions: 3000,
        hash_bytes: 1 << 20,
    };
    let (mut games, mut plies, mut samples, mut broken) = (0, 0, 0, 0);
    let totals = Totals::default();
    let mut header = [0_u8; 64];
    let header_bytes = file_header(&mut header, b"").map_or(0, <[u8]>::len);
    let mut file = [0_u8; 3 << 15];
    file.get_mut(..64)
        .unwrap_or_default()
        .copy_from_slice(&header);
    let good = generate(t.args(), &orders, &totals, Classic::new(), |chunk| {
        let end = header_bytes + chunk.len();
        let Some(place) = file.get_mut(header_bytes..end) else {
            return false;
        };
        place.copy_from_slice(chunk);
        let Ok(chunks) = Chunks::new(file.get(..end).unwrap_or_default()) else {
            return false;
        };
        for game in chunks.flatten().flat_map(|c| c.games()) {
            games += 1;
            plies += game.plies().count();
            let mut replay = Samples::new(&game);
            samples += replay.by_ref().count();
            broken += usize::from(replay.is_broken());
        }
        true
    });
    t.ensure(
        good && broken == 0 && plies >= 3000 && samples > plies / 4 && games > 5,
        format_args!("{games} games, {plies} plies, {samples} samples, {broken} broken"),
    )
}
