use rage_core::{Bitboard, Color, Kind, Position};

use crate::material::{MAX_MEN, Material};
use crate::order::{Order, put_leader_first};
use crate::pairs::{Pairs, Reader, take};

/// What a file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Contents {
    /// Who wins, in files ending in `rtbw`.
    Results,
    /// How far the next capture or pawn move is, in files ending in `rtbz`.
    Distances,
}

impl Contents {
    #[must_use]
    pub const fn suffix(self) -> &'static str {
        match self {
            Self::Results => ".rtbw",
            Self::Distances => ".rtbz",
        }
    }

    const fn magic(self) -> [u8; 4] {
        match self {
            Self::Results => [0x71, 0xe8, 0x23, 0x5d],
            Self::Distances => [0xd7, 0x66, 0x0c, 0xa5],
        }
    }
}

/// The numbers for one side to move, and with pawns for one file of the leading pawn.
#[derive(Debug, Clone, Copy)]
struct Part<'a> {
    order: Order,
    pairs: Pairs<'a>,
    flags: u8,
    /// Where in the map each result's list of distances starts, in entries.
    maps: [usize; 4],
}

/// Which part of the format a part's flags select.
const STORED_SIDE: u8 = 1;
const MAPPED: u8 = 2;
const WIN_IN_PLIES: u8 = 4;
const LOSS_IN_PLIES: u8 = 8;
const WIDE_MAP: u8 = 16;

/// What is known about a table file without its data.
#[derive(Debug, Clone, Copy)]
pub struct Table<'a> {
    material: Material,
    /// By the leading pawn's file, then by side to move.
    parts: [[Option<Part<'a>>; 2]; 4],
    map: &'a [u8],
    head_bytes: usize,
    symbols: usize,
}

/// What a table says about a position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Found {
    Number(i32),
    /// Only positions with the other side to move are stored.
    OtherSide,
}

const EVERY_FILE: u8 = 4;

impl<'a> Table<'a> {
    /// Reads the start of a file. `head` must hold everything before the index, or as much of
    /// the file as there is; `lengths` is room for one byte per symbol.
    #[must_use]
    pub fn parse(
        contents: Contents,
        material: Material,
        head: &'a [u8],
        mut lengths: &'a mut [u8],
        file_bytes: u64,
    ) -> Option<Self> {
        let room = lengths.len();
        let mut bytes = head;
        let magic = take(&mut bytes, 4)?;
        let flags = *take(&mut bytes, 1)?.first()?;
        // Every whole file ends with sixteen bytes after a multiple of 64.
        if magic != contents.magic() || file_bytes % 64 != 16 || material.men() > MAX_MEN {
            return None;
        }
        let two_sides = contents == Contents::Results && flags & 1 != 0;
        let [first, second] = material.pawns();
        let has_pawns = first + second > 0;
        let files = if has_pawns { EVERY_FILE } else { 1 };
        let sides = if two_sides { 2 } else { 1 };
        let order_bytes = material.men() + 1 + usize::from(first > 0 && second > 0);

        let mut orders = [[None::<Order>; 2]; 4];
        for (file, order) in (0..files).zip(&mut orders) {
            let described = take(&mut bytes, order_bytes)?;
            for (order, shift) in order.iter_mut().zip([0, 4]).take(sides) {
                *order = Some(Order::parse(described, shift, material, file)?);
            }
        }
        let at = |rest: &[u8]| head.len() - rest.len();
        let odd = at(bytes) & 1;
        let _ = take(&mut bytes, odd)?;

        let mut parts = [[None; 2]; 4];
        for (row, orders) in parts.iter_mut().zip(&orders) {
            for (part, order) in row.iter_mut().zip(orders) {
                let Some(order) = order else { continue };
                let constants = contents == Contents::Results;
                let (pairs, flags, rest) =
                    Pairs::parse(&mut bytes, lengths, order.size(), constants)?;
                lengths = rest;
                *part = Some(Part {
                    order: *order,
                    pairs,
                    flags,
                    maps: [0; 4],
                });
            }
        }

        let map = bytes;
        if contents == Contents::Distances {
            for part in parts.iter_mut().flatten().flatten() {
                read_maps(part, map, &mut bytes, head)?;
            }
            let odd = at(bytes) & 1;
            let _ = take(&mut bytes, odd)?;
        }

        // The rest is not read now, only its layout is worked out.
        let head_bytes = at(bytes);
        let mut offset = head_bytes as u64;
        for area in 0..3 {
            for part in parts.iter_mut().flatten().flatten() {
                let size = *part.pairs.bytes().get(area)?;
                // Even an empty list of blocks is aligned.
                if area == 2 && size > 0 {
                    offset = offset.checked_next_multiple_of(64)?;
                }
                part.pairs.put_area(area, offset);
                offset = offset.checked_add(size)?;
            }
        }
        (offset <= file_bytes).then_some(Self {
            material,
            parts,
            map,
            head_bytes,
            symbols: room - lengths.len(),
        })
    }

    /// The pieces of the side named first, then of the other.
    #[must_use]
    pub const fn material(&self) -> Material {
        self.material
    }

    /// How many bytes at the start of the file have to be kept in memory.
    #[must_use]
    pub const fn head_bytes(&self) -> usize {
        self.head_bytes
    }

    /// How many symbols all parts have together.
    #[must_use]
    pub const fn symbols(&self) -> usize {
        self.symbols
    }

    /// Looks a position up that has this table's material, on one side or the other. For
    /// distances `result` is the known result, from -2 to 2.
    pub(crate) fn find<R: Reader>(
        &self,
        reader: &R,
        contents: Contents,
        position: &Position,
        result: i32,
    ) -> Option<Found> {
        let white = Material::of(position);
        let symmetric = self.material == self.material.swapped();
        let whites_turn = position.turn() == Color::White;
        // The table is for White having the pieces named first. If both sides have the same,
        // it is for White to move.
        let (flip, side) = if symmetric {
            (!whites_turn, false)
        } else {
            let flip = white != self.material;
            (flip, whites_turn == flip)
        };
        let [first, second] = self.material.pawns();
        let has_pawns = first + second > 0;
        let mirror = if flip && has_pawns { 56 } else { 0 };
        let rows = self.parts.each_ref();

        let [Some(any), _] = rows.first()? else {
            return None;
        };
        let mut squares = [0; MAX_MEN];
        let file = if has_pawns {
            // The leading pawns are first in every part.
            let lead = *any.order.pieces().first()?;
            let pawns = standing(position, lead, flip);
            let count = usize::try_from(pawns.len()).ok()?;
            let places = squares.get_mut(..count)?;
            for (place, square) in places.iter_mut().zip(pawns) {
                *place = square.number() ^ mirror;
            }
            put_leader_first(places)?
        } else {
            0
        };
        let row = rows.get(usize::from(file))?;
        let part = match contents {
            Contents::Results => row.get(usize::from(side))?.as_ref()?,
            Contents::Distances => {
                let part = row.first()?.as_ref()?;
                if !symmetric && (part.flags & STORED_SIDE != 0) != side {
                    return Some(Found::OtherSide);
                }
                part
            }
        };

        let pieces = part.order.pieces();
        let mut at = 0;
        let mut leaders = has_pawns;
        while at < pieces.len() {
            let set = standing(position, *pieces.get(at)?, flip);
            let count = usize::try_from(set.len()).ok()?;
            // The leading pawns are in place already, the leader first.
            if !leaders {
                for (place, square) in squares.get_mut(at..at + count)?.iter_mut().zip(set) {
                    *place = square.number() ^ mirror;
                }
            }
            leaders = false;
            if count == 0 {
                return None;
            }
            at += count;
        }
        let number = part.order.number(squares)?;
        let stored = part.pairs.get(reader, number)?;
        Some(Found::Number(match contents {
            Contents::Results => i32::from(stored) - 2,
            Contents::Distances => self.distance(part, stored, result)?,
        }))
    }

    /// Turns a stored number into plies.
    fn distance(&self, part: &Part<'_>, stored: u16, result: i32) -> Option<i32> {
        let mut distance = i32::from(stored);
        if part.flags & MAPPED != 0 {
            let list = match result {
                2 => 0,
                -2 => 1,
                1 => 2,
                _ => 3,
            };
            let at = part.maps.get(list)? + usize::from(stored);
            distance = if part.flags & WIDE_MAP != 0 {
                i32::from(u16::from_le_bytes(*self.map.as_chunks::<2>().0.get(at)?))
            } else {
                i32::from(*self.map.get(at)?)
            };
        }
        let in_plies = match result {
            2 => part.flags & WIN_IN_PLIES != 0,
            -2 => part.flags & LOSS_IN_PLIES != 0,
            _ => false,
        };
        Some(if in_plies { distance } else { distance * 2 })
    }
}

/// Reads where a part's four lists of distances start. Each list begins with its length.
fn read_maps(part: &mut Part<'_>, map: &[u8], bytes: &mut &[u8], head: &[u8]) -> Option<()> {
    if part.flags & MAPPED == 0 {
        return Some(());
    }
    let wide = part.flags & WIDE_MAP != 0;
    if wide {
        let odd = (head.len() - bytes.len()) & 1;
        let _ = take(bytes, odd)?;
    }
    for start in &mut part.maps {
        let offset = map.len() - bytes.len();
        if wide {
            *start = offset / 2 + 1;
            let count = u16::from_le_bytes(*take(bytes, 2)?.first_chunk()?);
            let _ = take(bytes, 2 * usize::from(count))?;
        } else {
            *start = offset + 1;
            let count = *take(bytes, 1)?.first()?;
            let _ = take(bytes, usize::from(count))?;
        }
    }
    Some(())
}

/// The squares of a piece, given by the table's code for it.
fn standing(position: &Position, code: u8, flip: bool) -> Bitboard {
    let color = if (code & 8 != 0) == flip {
        Color::White
    } else {
        Color::Black
    };
    let kind = usize::from(code & 7).checked_sub(1);
    kind.and_then(|k| Kind::ALL.get(k))
        .map_or(Bitboard::EMPTY, |kind| position.pieces(color, *kind))
}
