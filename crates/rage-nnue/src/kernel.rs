//! The loops that take the time. They are plain Rust in shapes that the compiler turns into
//! vector code for whatever processor the build is for.

use crate::HIDDEN;
use crate::file::{Row, Stored};

/// The sums of the first layer for one view.
#[derive(Debug, Clone, Copy)]
#[repr(align(64))]
pub(crate) struct Sums(pub [i16; HIDDEN]);

impl Sums {
    pub(crate) const ZERO: Self = Self([0; HIDDEN]);
}

/// Copies the starting values.
#[inline]
pub(crate) fn load(to: &mut Sums, from: &Row) {
    for (to, from) in to.0.iter_mut().zip(from) {
        *to = i16::from_le_bytes(*from);
    }
}

/// A move: one input on, one off.
#[inline]
pub(crate) fn add_sub(to: &mut Sums, from: &Sums, add: &Row, sub: &Row) {
    for (((to, from), add), sub) in to.0.iter_mut().zip(&from.0).zip(add).zip(sub) {
        *to = from
            .wrapping_add(i16::from_le_bytes(*add))
            .wrapping_sub(i16::from_le_bytes(*sub));
    }
}

/// A capture: one input on, two off.
#[inline]
pub(crate) fn add_sub_sub(to: &mut Sums, from: &Sums, add: &Row, sub: [&Row; 2]) {
    let [first, second] = sub;
    let inputs = from.0.iter().zip(add).zip(first).zip(second);
    for (to, (((from, add), first), second)) in to.0.iter_mut().zip(inputs) {
        *to = from
            .wrapping_add(i16::from_le_bytes(*add))
            .wrapping_sub(i16::from_le_bytes(*first))
            .wrapping_sub(i16::from_le_bytes(*second));
    }
}

/// How many sums [`many`] works on at a time: as many as fit the registers.
const BLOCK: usize = 128;
const _: () = assert!(HIDDEN.is_multiple_of(BLOCK), "blocks must cover all sums");

/// Any number of inputs on and off, into `kept` and a copy of it. Each block of sums stays in
/// registers while all the rows are applied to it.
#[inline]
pub(crate) fn many(kept: &mut Sums, copy: &mut Sums, on: &[&Row], off: &[&Row]) {
    let kept = kept.0.as_chunks_mut::<BLOCK>().0;
    let copy = copy.0.as_chunks_mut::<BLOCK>().0;
    for (at, (kept, copy)) in kept.iter_mut().zip(copy).enumerate() {
        let part =
            |row: &Row| -> Option<[Stored; BLOCK]> { row.as_chunks::<BLOCK>().0.get(at).copied() };
        let mut sums = *kept;
        for row in on {
            if let Some(row) = part(row) {
                for (sum, row) in sums.iter_mut().zip(&row) {
                    *sum = sum.wrapping_add(i16::from_le_bytes(*row));
                }
            }
        }
        for row in off {
            if let Some(row) = part(row) {
                for (sum, row) in sums.iter_mut().zip(&row) {
                    *sum = sum.wrapping_sub(i16::from_le_bytes(*row));
                }
            }
        }
        *kept = sums;
        *copy = sums;
    }
}

/// The part of the last layer that belongs to one view: each sum is clipped to 0..=1, squared
/// and weighted.
///
/// The clipped value times the weight fits 16 bits, so multiplying that by the clipped value
/// again is the "multiply and add pairs" instruction that every vector unit has.
#[inline]
pub(crate) fn activate(sums: &Sums, weights: &Row) -> i32 {
    let mut total = 0_i32;
    for (sum, weight) in sums.0.iter().zip(weights) {
        let clipped = (*sum).clamp(0, crate::HIDDEN_ONE_16);
        let weighted = clipped.wrapping_mul(i16::from_le_bytes(*weight));
        total = total.wrapping_add(i32::from(weighted) * i32::from(clipped));
    }
    total
}
