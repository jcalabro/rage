use rage_core::{Color, Position, Square};
use rage_lab::Random;
use rage_nnue::Neural;
use rage_nnue::features::{INPUTS, MAX_ACTIVE, View, output_bucket};

use crate::games::{Chunk, Games};
use crate::samples::{Sample, Samples};

/// The inputs of both views, the score, the evaluation, the result and the output bucket.
pub const SAMPLE_BYTES: usize = 4 * MAX_ACTIVE + 2 + 4 + 1 + 1;
pub const BATCH_HEADER: usize = 8;

type Packed = [u8; SAMPLE_BYTES];

/// Where each part of a sample is, and how many bytes it has. A batch holds all samples' first
/// parts, then all second parts, and so on.
const PARTS: [usize; 6] = [2 * MAX_ACTIVE, 2 * MAX_ACTIVE, 4, 2, 1, 1];

/// The numbers of the inputs that are on, padded with one that means nothing.
fn inputs(position: &Position, color: Color, to: &mut [u8]) {
    let view = View::of(position, color);
    let (places, _) = to.as_chunks_mut::<2>();
    let mut on = position.occupied();
    for place in places {
        let input = on
            .next()
            .and_then(|square: Square| Some(view.input_of(position.piece_on(square)?, square)))
            .unwrap_or(INPUTS);
        *place = u16::try_from(input).unwrap_or(u16::MAX).to_le_bytes();
    }
}

fn pack(sample: &Sample, eval: i32) -> Packed {
    let mut packed = [0; SAMPLE_BYTES];
    let position = &sample.position;
    let (views, rest) = packed.split_at_mut(4 * MAX_ACTIVE);
    let (ours, theirs) = views.split_at_mut(2 * MAX_ACTIVE);
    inputs(position, position.turn(), ours);
    inputs(position, !position.turn(), theirs);
    let bucket = u8::try_from(output_bucket(position)).unwrap_or(0);
    let numbers = eval
        .to_le_bytes()
        .into_iter()
        .chain(sample.score.to_le_bytes())
        .chain([sample.result, bucket]);
    for (to, from) in rest.iter_mut().zip(numbers) {
        *to = from;
    }
    packed
}

/// Draws positions from many games at once, in random order.
///
/// Neighbouring positions of a game are nearly the same, so learning from them in order would
/// go in circles. A large pool is kept full of positions from chunks all over the files, and
/// every position handed out is a random one of the pool.
#[derive(Debug)]
pub struct Mixer<'a, 'n> {
    chunks: &'a mut [Chunk<'a>],
    next: usize,
    games: Option<Games<'a>>,
    samples: Option<Samples<'a>>,
    pool: &'a mut [Packed],
    filled: usize,
    random: Random,
    /// Adds this network's evaluation to every sample.
    judge: Option<Neural<'n>>,
}

impl<'a, 'n> Mixer<'a, 'n> {
    #[must_use]
    #[expect(clippy::large_stack_frames, reason = "happens once at startup")]
    pub const fn new(
        chunks: &'a mut [Chunk<'a>],
        pool: &'a mut [Packed],
        seed: u64,
        judge: Option<Neural<'n>>,
    ) -> Self {
        Self {
            chunks,
            next: usize::MAX,
            games: None,
            samples: None,
            pool,
            filled: 0,
            random: Random::new(seed),
            judge,
        }
    }

    /// The next position in the order of the files. Starts over at the end, with the chunks in
    /// a new order. Gives up if there is not a single good position.
    fn read(&mut self) -> Option<Sample> {
        let mut barren = 0;
        loop {
            if let Some(sample) = self.samples.as_mut().and_then(Iterator::next) {
                return Some(sample);
            }
            if let Some(game) = self.games.as_mut().and_then(Iterator::next) {
                self.samples = Some(Samples::new(&game));
                continue;
            }
            if self.next >= self.chunks.len() {
                self.shuffle();
                self.next = 0;
            }
            if barren > self.chunks.len() {
                return None;
            }
            barren += 1;
            let chunk = self.chunks.get(self.next)?;
            self.next += 1;
            self.games = Some(chunk.games());
        }
    }

    fn shuffle(&mut self) {
        for at in (1..self.chunks.len()).rev() {
            let other = self.random.below(at as u64 + 1);
            self.chunks.swap(at, usize::try_from(other).unwrap_or(0));
        }
    }

    fn read_packed(&mut self) -> Option<Packed> {
        let sample = self.read()?;
        let eval = self.judge.as_mut().map_or(0, |judge| {
            judge.refresh(&sample.position);
            judge.evaluate(&sample.position)
        });
        Some(pack(&sample, eval))
    }

    /// Fills `batch`, which has room for a whole number of samples after its header.
    pub fn fill(&mut self, batch: &mut [u8]) -> Option<()> {
        while self.filled < self.pool.len() {
            let packed = self.read_packed()?;
            *self.pool.get_mut(self.filled)? = packed;
            self.filled += 1;
        }
        let (header, body) = batch.split_at_mut_checked(BATCH_HEADER)?;
        let count = body.len() / SAMPLE_BYTES;
        let (magic, number) = header.split_at_mut_checked(4)?;
        magic.copy_from_slice(b"BTCH");
        number.copy_from_slice(&u32::try_from(count).ok()?.to_le_bytes());
        for at in 0..count {
            let place = usize::try_from(self.random.below(self.pool.len() as u64)).ok()?;
            let fresh = self.read_packed()?;
            let drawn = core::mem::replace(self.pool.get_mut(place)?, fresh);
            let (mut from, mut start) = (drawn.as_slice(), 0);
            for size in PARTS {
                let (part, rest) = from.split_at_checked(size)?;
                let begin = start + at * size;
                body.get_mut(begin..begin + size)?.copy_from_slice(part);
                from = rest;
                start += count * size;
            }
        }
        Some(())
    }
}
