//! Checks the network code against its definition, with networks of random numbers.
#![no_std]
#![no_main]

use carbyne_sys::ProcessArgs;
use rage_core::{MoveList, Position};
use rage_nnue::features::{INPUTS, View};
use rage_nnue::{HIDDEN, MoveDelta, NETWORK_BYTES, Network, NetworkError, Neural, seal, slow};
use rage_testkit::{Outcome, Test, Tester, run};

carbyne_sys::entry!(main);

fn main(args: ProcessArgs) -> i32 {
    let tests = [
        Test {
            name: "fast_code_equals_the_definition",
            run: fast_code_equals_the_definition,
        },
        Test {
            name: "both_sides_see_the_same",
            run: both_sides_see_the_same,
        },
        Test {
            name: "bad_files_are_refused",
            run: bad_files_are_refused,
        },
    ];
    run(args, "network", &tests)
}

const HEADER: usize = 64;
const LAST: usize = HEADER + (INPUTS + 1) * HIDDEN * 2;

/// A small generator, so that a network is the same every time.
const fn next(state: &mut u64) -> i32 {
    *state = state
        .wrapping_mul(0x5851_f42d_4c95_7f2d)
        .wrapping_add(0x1405_7b7e_f767_814f);
    (*state >> 33) as i32
}

/// Fills a file with random weights of the size that training gives.
fn random_network(file: &mut [u8; NETWORK_BYTES], mut state: u64) {
    let (header_and_first, last) = file.split_at_mut(LAST);
    let first = header_and_first.get_mut(HEADER..).unwrap_or_default();
    for number in first.as_chunks_mut::<2>().0 {
        let weight = next(&mut state) % 121 - 60;
        *number = i16::try_from(weight).unwrap_or(0).to_le_bytes();
    }
    let (last, bias) = last.split_at_mut(last.len() - 32);
    for number in last.as_chunks_mut::<2>().0 {
        let weight = next(&mut state) % 41 - 20;
        *number = i16::try_from(weight).unwrap_or(0).to_le_bytes();
    }
    for number in bias.as_chunks_mut::<4>().0 {
        *number = (next(&mut state) % 8001 - 4000).to_le_bytes();
    }
}

/// Random games, with lines played and taken back as a search does.
#[expect(
    clippy::large_stack_arrays,
    clippy::large_stack_frames,
    reason = "test threads have large stacks"
)]
fn fast_code_equals_the_definition(t: &Tester) -> Outcome {
    t.cases(24, |rng, _| {
        let mut file = [0_u8; NETWORK_BYTES];
        random_network(&mut file, rng.next_u64());
        t.ensure(seal(&mut file).is_ok(), format_args!("cannot seal"))?;
        let network = match Network::parse(&file) {
            Ok(network) => network,
            Err(why) => return t.fail(format_args!("{why}")),
        };
        let mut neural = Neural::new(network);
        let mut line = [Position::start(); 64];
        let mut ply = 0;
        neural.refresh(&Position::start());
        for _ in 0..400 {
            let Some(position) = line.get(ply).copied() else {
                break;
            };
            let moves = MoveList::legal(&position);
            let choice = rng.choose(moves.as_slice());
            let back = ply + 1 == line.len() || rng.chance(1, 4);
            match choice {
                Some(m) if !back => {
                    let mut after = position;
                    let mut delta = MoveDelta::default();
                    if !position.in_check() && rng.chance(1, 12) {
                        after = position.pass();
                    } else {
                        after.make(*m, &mut delta);
                    }
                    neural.push(&delta, &after);
                    ply += 1;
                    if let Some(slot) = line.get_mut(ply) {
                        *slot = after;
                    }
                }
                _ if ply > 0 => {
                    neural.pop();
                    ply -= 1;
                }
                _ => {}
            }
            // Evaluating only now and then leaves several moves to catch up with.
            if rng.chance(1, 3)
                && let Some(now) = line.get(ply)
            {
                let (fast, slow) = (neural.evaluate(now), slow(&network, now));
                t.ensure(
                    fast == slow,
                    format_args!("{fast} instead of {slow} in {}", now.fen().as_str()),
                )?;
            }
        }
        Ok(())
    })
}

/// A position and the same one with colours swapped must look identical to the network.
fn both_sides_see_the_same(t: &Tester) -> Outcome {
    for king in rage_core::Square::all() {
        for color in rage_core::Color::ALL {
            let view = View::new(color, king);
            let swapped = View::new(!color, king.flip_rank());
            for square in rage_core::Square::all() {
                for kind in rage_core::Kind::ALL {
                    for owner in rage_core::Color::ALL {
                        let one = view.input(rage_core::Piece::new(owner, kind), square);
                        let other =
                            swapped.input(rage_core::Piece::new(!owner, kind), square.flip_rank());
                        t.ensure(one == other && one < INPUTS, format_args!("{one} {other}"))?;
                    }
                }
            }
        }
    }
    Ok(())
}

#[expect(
    clippy::large_stack_arrays,
    clippy::large_stack_frames,
    reason = "test threads have large stacks"
)]
fn bad_files_are_refused(t: &Tester) -> Outcome {
    let mut file = [0_u8; NETWORK_BYTES];
    random_network(&mut file, 7);
    let refused = |file: &[u8], why| {
        let got = Network::parse(file).err();
        t.ensure(got == Some(why), format_args!("{got:?} instead of {why:?}"))
    };
    refused(&file, NetworkError::NotANetwork)?;
    refused(&[], NetworkError::WrongSize)?;
    let sealed = seal(&mut file).is_ok() && Network::parse(&file).is_ok();
    t.ensure(sealed, format_args!("a good file was refused"))?;
    refused(
        file.get(..NETWORK_BYTES - 1).unwrap_or_default(),
        NetworkError::WrongSize,
    )?;
    // The width of the hidden layer.
    file[12] ^= 1;
    refused(&file, NetworkError::WrongShape)?;
    file[12] ^= 1;
    file[NETWORK_BYTES / 2] ^= 1;
    refused(&file, NetworkError::Damaged)?;
    let huge = 5000_i16.to_le_bytes();
    [file[HEADER], file[HEADER + 1]] = huge;
    t.ensure(seal(&mut file).is_ok(), format_args!("cannot seal"))?;
    refused(&file, NetworkError::TooLarge)
}
