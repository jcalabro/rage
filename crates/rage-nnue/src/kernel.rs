//! The loops that take the time. They are plain Rust in shapes that the compiler turns into
//! vector code for whatever processor the build is for.

use crate::HIDDEN;
use crate::file::Row;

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

/// One input on, in place.
#[inline]
pub(crate) fn add(to: &mut Sums, row: &Row) {
    for (to, row) in to.0.iter_mut().zip(row) {
        *to = to.wrapping_add(i16::from_le_bytes(*row));
    }
}

/// One input off, in place.
#[inline]
pub(crate) fn sub(to: &mut Sums, row: &Row) {
    for (to, row) in to.0.iter_mut().zip(row) {
        *to = to.wrapping_sub(i16::from_le_bytes(*row));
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
