use core::error::Error;
use core::fmt;

use rage_core::checksum;

use crate::features::INPUTS;
use crate::{HIDDEN, HIDDEN_ONE, OUTPUT_BUCKETS, OUTPUT_ONE, SCALE};

const MAGIC: [u8; 8] = *b"RAGENET\x01";
const HEADER: usize = 64;
/// Bytes of one row of first-layer weights.
const ROW: usize = 2 * HIDDEN;
const FIRST: usize = INPUTS * ROW;
const LAST: usize = OUTPUT_BUCKETS * 2 * ROW;
const LAST_BIAS: usize = OUTPUT_BUCKETS * 4;
/// The size of a network file.
pub const NETWORK_BYTES: usize = HEADER + FIRST + ROW + LAST + LAST_BIAS;

/// With 32 pieces on the board a neuron's sum has to stay inside 16 bits.
const LARGEST_WEIGHT: i16 = 700;
const LARGEST_BIAS: i16 = 10_000;
/// A clipped neuron times a weight has to stay inside 16 bits.
const LARGEST_OUTPUT_WEIGHT: i16 = 127;

/// One number of 16 bits as it is stored in the file.
pub(crate) type Stored = [u8; 2];
/// The weights that connect one input to all neurons.
pub(crate) type Row = [Stored; HIDDEN];

/// A network, read in place from the bytes of its file.
#[derive(Debug, Clone, Copy)]
pub struct Network<'a> {
    pub(crate) rows: &'a [[Stored; HIDDEN]],
    pub(crate) bias: &'a Row,
    /// Weights of the last layer: a bucket has a row for the side to move and one for the other.
    pub(crate) last: &'a [[Stored; HIDDEN]],
    pub(crate) last_bias: &'a [[u8; 4]],
}

/// Why a file is not a usable network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkError {
    WrongSize,
    NotANetwork,
    /// Made for another version of the engine.
    WrongShape,
    Damaged,
    /// Some numbers are so large that sums could overflow.
    TooLarge,
}

impl fmt::Display for NetworkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::WrongSize => "the network file has the wrong size",
            Self::NotANetwork => "the file is not a network",
            Self::WrongShape => "the network has another shape than this engine expects",
            Self::Damaged => "the network file is damaged",
            Self::TooLarge => "the network has weights that are too large",
        })
    }
}

impl Error for NetworkError {}

#[expect(clippy::cast_possible_truncation, reason = "small constants")]
const fn shape() -> [u8; 24] {
    let numbers = [
        INPUTS as u32,
        HIDDEN as u32,
        OUTPUT_BUCKETS as u32,
        HIDDEN_ONE.cast_unsigned(),
        OUTPUT_ONE.cast_unsigned(),
        SCALE.cast_unsigned(),
    ];
    let mut bytes = [0; 24];
    let (mut chunks, _) = bytes.as_chunks_mut::<4>();
    let mut at = 0;
    while let Some((chunk, rest)) = chunks.split_first_mut() {
        #[expect(clippy::indexing_slicing, reason = "evaluated at compile time")]
        {
            *chunk = numbers[at].to_le_bytes();
        }
        chunks = rest;
        at += 1;
    }
    bytes
}

const SHAPE: [u8; 24] = shape();

/// Writes the header of a network whose weights are in place.
pub fn seal(file: &mut [u8]) -> Result<(), NetworkError> {
    let (header, weights) = file
        .split_first_chunk_mut::<HEADER>()
        .ok_or(NetworkError::WrongSize)?;
    *header = [0; HEADER];
    let sum = checksum(weights).to_le_bytes();
    let parts = MAGIC.iter().chain(&SHAPE).chain(&sum);
    for (to, from) in header.iter_mut().zip(parts) {
        *to = *from;
    }
    Ok(())
}

fn within(numbers: &[Stored], largest: i16) -> bool {
    numbers
        .iter()
        .all(|n| (-largest..=largest).contains(&i16::from_le_bytes(*n)))
}

impl<'a> Network<'a> {
    /// Reads a network without checking its contents. For networks built into the program, which
    /// the tests have checked.
    #[must_use]
    pub fn trusted(file: &'a [u8; NETWORK_BYTES]) -> Option<Self> {
        Self::split(file)
    }

    fn split(file: &'a [u8]) -> Option<Self> {
        let weights = file.get(HEADER..)?;
        let (first, rest) = weights.split_at_checked(FIRST)?;
        let (bias, rest) = rest.split_at_checked(ROW)?;
        let (last, last_bias) = rest.split_at_checked(LAST)?;
        let rows = |bytes: &'a [u8]| bytes.as_chunks::<2>().0.as_chunks::<HIDDEN>().0;
        Some(Self {
            rows: rows(first),
            bias: rows(bias).first()?,
            last: rows(last),
            last_bias: last_bias.as_chunks::<4>().0,
        })
    }

    /// Reads a network file and makes sure that no calculation with it can overflow.
    pub fn parse(file: &'a [u8]) -> Result<Self, NetworkError> {
        let header = file
            .first_chunk::<HEADER>()
            .ok_or(NetworkError::WrongSize)?;
        if !header.starts_with(&MAGIC) {
            return Err(NetworkError::NotANetwork);
        }
        let (shape, sum) = (header.get(8..32), header.get(32..36));
        if shape != Some(&SHAPE) {
            return Err(NetworkError::WrongShape);
        }
        if file.len() != NETWORK_BYTES {
            return Err(NetworkError::WrongSize);
        }
        let weights = file.get(HEADER..).unwrap_or_default();
        if sum != Some(&checksum(weights).to_le_bytes()) {
            return Err(NetworkError::Damaged);
        }
        let network = Self::split(file).ok_or(NetworkError::WrongSize)?;
        if network.is_safe() {
            Ok(network)
        } else {
            Err(NetworkError::TooLarge)
        }
    }

    fn is_safe(&self) -> bool {
        let one = i64::from(HIDDEN_ONE);
        // The largest sum the last layer can reach, whatever the position.
        let bounded = self.last.as_chunks::<2>().0.iter().all(|bucket| {
            let total: i64 = bucket
                .as_flattened()
                .iter()
                .map(|w| i64::from(i16::from_le_bytes(*w)).abs())
                .sum();
            total * one * one <= i64::from(i32::MAX)
        });
        bounded
            && within(self.rows.as_flattened(), LARGEST_WEIGHT)
            && within(self.bias, LARGEST_BIAS)
            && within(self.last.as_flattened(), LARGEST_OUTPUT_WEIGHT)
            && self
                .last_bias
                .iter()
                .all(|b| i32::from_le_bytes(*b).unsigned_abs() <= 1 << 24)
    }
}
