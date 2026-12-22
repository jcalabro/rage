//! Move generator speed over the standard perft positions, best of several rounds.
#![no_std]
#![no_main]

use core::hint::black_box;

use carbyne_sys::{ProcessArgs, monotonic_nanos, write_stdout_all};
use rage_core::{Position, Text, perft};
use rage_testkit::positions::COUNTS;

carbyne_sys::entry!(main);

const DEPTHS: [u32; 6] = [5, 4, 6, 4, 4, 4];
const ROUNDS: u32 = 7;

fn main(_: ProcessArgs) -> i32 {
    let mut best = [0.0_f64; 2];
    for _ in 0..ROUNDS {
        for (kind, best) in [perft::perft, perft::perft_playing_all]
            .iter()
            .zip(&mut best)
        {
            let mut nodes = 0;
            let start = monotonic_nanos().unwrap_or(0);
            for (entry, depth) in COUNTS.iter().zip(DEPTHS) {
                if let Ok(position) = Position::from_fen(entry.fen.as_bytes()) {
                    nodes += kind(black_box(&position), depth);
                }
            }
            let spent = monotonic_nanos().unwrap_or(0).saturating_sub(start);
            #[expect(clippy::cast_precision_loss, reason = "a report, not arithmetic")]
            let speed = nodes as f64 * 1000.0 / spent.max(1) as f64;
            *best = best.max(speed);
        }
    }
    let mut line = Text::<100>::new();
    let [bulk, all] = best;
    let written = core::fmt::write(
        &mut line,
        format_args!("Mnps: {bulk:.1} counting the last ply, {all:.1} playing it\n"),
    );
    i32::from(written.is_err() || write_stdout_all(line.as_bytes()).is_err())
}
