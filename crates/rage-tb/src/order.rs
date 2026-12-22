//! How a position becomes a number, so that a table can be a plain list.
//!
//! The first group of pieces is placed in as few ways as symmetry allows: the board is turned
//! until its first piece is in one corner. Every other group is a combination of equal pieces on
//! the squares that are still free.

use crate::material::{MAX_MEN, Material};

type Squares = [u8; MAX_MEN];

/// `CHOOSE[k][n]`: in how many ways `k` things can be picked from `n`.
const CHOOSE: [[u64; 64]; 8] = choose_table();

#[expect(clippy::indexing_slicing, reason = "evaluated at compile time")]
const fn choose_table() -> [[u64; 64]; 8] {
    let mut table = [[0; 64]; 8];
    let mut n = 0;
    while n < 64 {
        table[0][n] = 1;
        n += 1;
    }
    let mut k = 1;
    while k < 8 {
        let mut n = 1;
        while n < 64 {
            table[k][n] = table[k][n - 1] + table[k - 1][n - 1];
            n += 1;
        }
        k += 1;
    }
    table
}

fn choose(k: usize, n: u8) -> u64 {
    CHOOSE
        .get(k)
        .and_then(|row| row.get(usize::from(n)))
        .copied()
        .unwrap_or(0)
}

/// Rank minus file: zero on the long diagonal, positive above it.
const fn above(square: u8) -> i8 {
    (square >> 3).cast_signed() - (square & 7).cast_signed()
}

/// Swaps ranks and files.
const fn transpose(square: u8) -> u8 {
    ((square & 7) << 3) | (square >> 3)
}

/// The number of a square in the triangle a1-d1-d4: first the six off the diagonal, then the
/// four on it.
const fn triangle(square: u8) -> u8 {
    let (file, rank) = (square & 7, square >> 3);
    if file == rank {
        6 + rank
    } else {
        // b1 c1 d1, c2 d2, d3.
        match rank {
            0 => file - 1,
            1 => file + 1,
            _ => 5,
        }
    }
}

/// The number of a square below the long diagonal, rank by rank.
const fn below(square: u8) -> u64 {
    let (file, rank) = ((square & 7) as u64, (square >> 3) as u64);
    // The ranks before have 7, 6, 5, ... squares below the diagonal.
    rank * (15 - rank) / 2 + file - rank - 1
}

/// Numbers all placements of two kings that do not touch, the first in the triangle. If it is on
/// the diagonal, the second is not above it.
const KINGS: [[u16; 64]; 10] = king_table();

#[expect(clippy::indexing_slicing, reason = "evaluated at compile time")]
const fn king_table() -> [[u16; 64]; 10] {
    const FIRST: [u8; 10] = [1, 2, 3, 10, 11, 19, 0, 9, 18, 27];
    let mut table = [[u16::MAX; 64]; 10];
    let mut number = 0;
    // Placements with both kings on the diagonal come last.
    let mut pass = 0;
    while pass < 2 {
        let mut first = 0;
        while first < 10 {
            let king = FIRST[first];
            let mut other = 0_u8;
            while other < 64 {
                let files = (king & 7).abs_diff(other & 7);
                let ranks = (king >> 3).abs_diff(other >> 3);
                let apart = files > 1 || ranks > 1;
                let on_diagonal = above(king) == 0;
                let allowed = !on_diagonal || above(other) <= 0;
                let last = on_diagonal && above(other) == 0;
                if apart && allowed && last == (pass == 1) {
                    table[first][other as usize] = number;
                    number += 1;
                }
                other += 1;
            }
            first += 1;
        }
        pass += 1;
    }
    assert!(number == 462, "the format has this many");
    table
}

/// Placements of three different pieces: with the first off the diagonal, then with the first,
/// the first two, and all three on it.
const OFF: u64 = 6 * 63 * 62;
const ONE_ON: u64 = 4 * 28 * 62;
const TWO_ON: u64 = 4 * 7 * 28;
const THREE: u64 = OFF + ONE_ON + TWO_ON + 4 * 7 * 6;

/// The file of a pawn counted from the nearer edge, 0 to 3.
const fn edge_file(square: u8) -> u8 {
    let file = square & 7;
    if file < 4 { file } else { 7 - file }
}

/// The order in which pawns after the first are numbered: from the middle of the seventh rank
/// outwards, so that the leading pawn is the one nearest to the edge and to its start.
const fn twist(square: u8) -> u8 {
    let (rank, right) = (square >> 3, (square & 7 >= 4) as u8);
    47 - 12 * edge_file(square) - 2 * (rank - 1) - right
}

/// How many placements of `count` pawns are led by one on this file and a lower rank.
fn led_below(count: usize, file: u8, rank: u8) -> u64 {
    (1..rank)
        .map(|r| choose(count - 1, twist(r * 8 + file)))
        .sum()
}

/// Pieces that are placed together.
#[derive(Debug, Clone, Copy, Default)]
struct Group {
    size: u8,
    factor: u64,
}

/// How the first group is numbered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lead {
    Kings,
    Three,
    Pawns,
}

/// The numbering of one part of a table.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Order {
    /// The pieces in the order they are numbered: 1 to 6 for the pawn to the king of the side
    /// named first, 9 to 14 for the other.
    pieces: [u8; MAX_MEN],
    men: usize,
    lead: Lead,
    groups: [Group; MAX_MEN],
    size: u64,
}

impl Order {
    /// Reads the description of an order: one or two bytes that say when the special groups are
    /// numbered, then the pieces. Half of each byte is for each side to move.
    pub(crate) fn parse(bytes: &[u8], shift: u32, material: Material, file: u8) -> Option<Self> {
        let men = material.men();
        let [first, second] = material.pawns();
        let (lead, both) = if first + second == 0 {
            let lead = if material.has_single() {
                Lead::Three
            } else {
                Lead::Kings
            };
            (lead, false)
        } else {
            (Lead::Pawns, first > 0 && second > 0)
        };
        let nibble = |at: usize| bytes.get(at).map(|b| (b >> shift) & 15);
        let when_lead = nibble(0)?;
        let when_others = nibble(1)?;
        let mut pieces = [0; MAX_MEN];
        for (at, piece) in pieces.iter_mut().enumerate().take(men) {
            *piece = nibble(1 + usize::from(both) + at)?;
        }
        let pieces_used = pieces.get(..men)?;

        let mut groups = [Group::default(); MAX_MEN];
        let mut sizes = groups.iter_mut();
        // The side with fewer pawns leads, if both have some.
        let (leading, others) = match (first, second) {
            (0, n) | (n, 0) => (n, 0),
            (a, b) => (a.min(b), a.max(b)),
        };
        let special = match lead {
            Lead::Kings => 2,
            Lead::Three => 3,
            Lead::Pawns => {
                sizes.next()?.size = leading;
                if both {
                    sizes.next()?.size = others;
                }
                leading + others
            }
        };
        if lead != Lead::Pawns {
            sizes.next()?.size = special;
        }
        let mut last = None;
        for piece in pieces_used.get(usize::from(special)..)? {
            if last == Some(*piece) {
                // Equal pieces are placed together: the group begun last grows.
                let begun = groups.iter_mut().take_while(|g| g.size > 0).last()?;
                begun.size += 1;
            } else {
                groups.iter_mut().find(|g| g.size == 0)?.size = 1;
            }
            last = Some(*piece);
        }

        let mut size = 1_u64;
        let mut free = 64 - special;
        let mut next = 1 + usize::from(both);
        let count = groups.iter().take_while(|g| g.size > 0).count();
        let (mut led, mut followed) = (false, !both);
        for step in 0..16 {
            let ways = if step == when_lead {
                led = true;
                groups.first_mut()?.factor = size;
                match lead {
                    Lead::Kings => 462,
                    Lead::Three => THREE,
                    Lead::Pawns => led_below(usize::from(leading), file, 7),
                }
            } else if both && step == when_others {
                followed = true;
                groups.get_mut(1)?.factor = size;
                choose(usize::from(others), 48 - leading)
            } else if next < count {
                let group = groups.get_mut(next)?;
                group.factor = size;
                next += 1;
                let ways = choose(usize::from(group.size), free);
                free = free.checked_sub(group.size)?;
                ways
            } else {
                continue;
            };
            size = size.checked_mul(ways)?;
        }
        (led && followed && next == count).then_some(Self {
            pieces,
            men,
            lead,
            groups,
            size,
        })
    }

    /// The number of a position, whose pieces stand on `squares` in the order of `pieces`. If
    /// there are pawns, the leading one must come first.
    pub(crate) fn number(&self, mut squares: Squares) -> Option<u64> {
        let placed = squares.get_mut(..self.men)?;
        let mirror = |placed: &mut [u8], with: u8| {
            for square in placed {
                *square ^= with;
            }
        };
        if *placed.first()? & 4 != 0 {
            mirror(placed, 7);
        }
        let mut groups = self.groups.iter().take_while(|g| g.size > 0);
        let lead = groups.next()?;
        let number = match self.lead {
            Lead::Kings | Lead::Three => {
                if *placed.first()? & 32 != 0 {
                    mirror(placed, 56);
                }
                let off = placed.iter().position(|s| above(*s) != 0);
                if let Some(at) = off
                    && at < usize::from(lead.size)
                    && above(*placed.get(at)?) > 0
                {
                    for square in placed.iter_mut() {
                        *square = transpose(*square);
                    }
                }
                if self.lead == Lead::Kings {
                    let [first, second] = *placed.first_chunk()?;
                    let row = KINGS.get(usize::from(triangle(first)))?;
                    let number = *row.get(usize::from(second))?;
                    (number != u16::MAX).then(|| u64::from(number))?
                } else {
                    three(*placed.first_chunk()?)
                }
            }
            Lead::Pawns => {
                let count = usize::from(lead.size);
                let (first, rest) = placed.get_mut(..count)?.split_first_mut()?;
                sort_by(rest, |s| core::cmp::Reverse(twist(s)));
                let mut number = led_below(count, edge_file(*first), *first >> 3);
                for (at, square) in rest.iter().enumerate() {
                    number += choose(count - 1 - at, twist(*square));
                }
                number
            }
        };
        let mut total = number * lead.factor;
        let mut done = usize::from(lead.size);
        for (nth, group) in groups.enumerate() {
            let (before, rest) = placed.split_at_mut_checked(done)?;
            let group_squares = rest.get_mut(..usize::from(group.size))?;
            sort_by(group_squares, |s| s);
            // The other side's pawns cannot stand on the first rank.
            let pawns = self.lead == Lead::Pawns && nth == 0 && self.has_other_pawns();
            let mut number = 0;
            for (k, square) in group_squares.iter().enumerate() {
                let taken = before.iter().filter(|s| *s < square).count();
                let taken = u8::try_from(taken).ok()? + if pawns { 8 } else { 0 };
                number += choose(k + 1, square.checked_sub(taken)?);
            }
            total += number * group.factor;
            done += usize::from(group.size);
        }
        (total < self.size).then_some(total)
    }

    /// How many positions there are.
    pub(crate) const fn size(&self) -> u64 {
        self.size
    }

    /// Whether the second group are pawns.
    fn has_other_pawns(&self) -> bool {
        let second = self.groups.first().map_or(0, |g| usize::from(g.size));
        self.pieces.get(second).is_some_and(|p| p & 7 == 1)
    }

    /// The pieces in use.
    pub(crate) fn pieces(&self) -> &[u8] {
        self.pieces.get(..self.men).unwrap_or_default()
    }
}

/// The file, which on the diagonal is also the rank.
const fn file(square: u8) -> u64 {
    (square & 7) as u64
}

/// The number of three different pieces, the first in the triangle and the first one off the
/// diagonal below it.
const fn three(squares: [u8; 3]) -> u64 {
    let [a, b, c] = squares;
    // Squares that earlier pieces take do not count.
    let skip_b = (b > a) as u64;
    let skip_c = (c > a) as u64 + (c > b) as u64;
    let (second, third) = (b as u64, c as u64);
    if above(a) != 0 {
        triangle(a) as u64 * 63 * 62 + (second - skip_b) * 62 + third - skip_c
    } else if above(b) != 0 {
        OFF + file(a) * 28 * 62 + below(b) * 62 + third - skip_c
    } else if above(c) != 0 {
        OFF + ONE_ON + file(a) * 7 * 28 + (file(b) - skip_b) * 28 + below(c)
    } else {
        OFF + ONE_ON + TWO_ON + file(a) * 7 * 6 + (file(b) - skip_b) * 6 + file(c) - skip_c
    }
}

/// Puts the leading pawn first: the one nearest to the edge, and of those the least advanced.
/// Returns its file, counted from the edge.
pub(crate) fn put_leader_first(pawns: &mut [u8]) -> Option<u8> {
    let rank = |s: u8| (edge_file(s), s >> 3);
    let (first, rest) = pawns.split_first_mut()?;
    for pawn in rest {
        if rank(*pawn) < rank(*first) {
            core::mem::swap(first, pawn);
        }
    }
    Some(edge_file(*first))
}

/// Sorts a handful of squares.
fn sort_by<K: Ord>(squares: &mut [u8], key: impl Fn(u8) -> K) {
    for _ in 1..squares.len() {
        let mut rest = &mut *squares;
        while let [first, second, ..] = rest {
            if key(*second) < key(*first) {
                core::mem::swap(first, second);
            }
            rest = rest.get_mut(1..).unwrap_or_default();
        }
    }
}
