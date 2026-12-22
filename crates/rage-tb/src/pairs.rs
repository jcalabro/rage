//! The compression: values are first joined into pairs, pairs of pairs and so on, and the
//! resulting symbols are written with a canonical Huffman code, in blocks of fixed size.

/// The longest code.
const LONGEST: usize = 32;
/// Symbols have twelve bits; the largest number means "no second half".
const LEAF: usize = 0xfff;
/// Block sizes are remembered for this many blocks at once.
const WINDOW: usize = 32;
/// The same number for block arithmetic.
const REACH: i64 = 32;
const _: () = assert!(
    WINDOW as u64 == REACH.unsigned_abs(),
    "two names for one number"
);

/// Reads from a table file: fills the buffer from an offset, or says that it cannot.
pub(crate) trait Reader {
    fn read(&self, offset: u64, to: &mut [u8]) -> bool;
}

/// A compressed list of small numbers.
#[derive(Debug, Clone, Copy)]
#[expect(
    clippy::large_enum_variant,
    reason = "constant lists are rare, and all tables together are small"
)]
pub(crate) enum Pairs<'a> {
    /// The same number everywhere.
    Constant(u16),
    Coded(Coded<'a>),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Coded<'a> {
    /// Logarithms of the block size and of how many positions share an index entry.
    block_bits: u8,
    index_bits: u8,
    /// How long the shortest code is.
    shortest: u8,
    /// For every code length the first code, at the top of 64 bits.
    first: [u64; LONGEST],
    /// For every code length the symbol of its first code.
    symbols: &'a [[u8; 2]],
    /// The two halves of every symbol, packed into three bytes.
    halves: &'a [[u8; 3]],
    /// How many values a symbol stands for, minus one.
    lengths: &'a [u8],
    blocks: u32,
    /// Blocks with a size entry. A few at the end hold nothing.
    size_entries: u32,
    index_entries: u64,
    /// Where the index, the block sizes and the blocks start in the file.
    index_at: u64,
    sizes_at: u64,
    data_at: u64,
}

/// Takes bytes off the front.
pub(crate) fn take<'a>(bytes: &mut &'a [u8], count: usize) -> Option<&'a [u8]> {
    let (front, rest) = bytes.split_at_checked(count)?;
    *bytes = rest;
    Some(front)
}

fn halves_of([a, b, c]: [u8; 3]) -> (usize, usize) {
    let (a, b, c) = (usize::from(a), usize::from(b), usize::from(c));
    (a | ((b & 15) << 8), (c << 4) | (b >> 4))
}

/// Works out how many values each symbol stands for. Fails if symbols contain themselves.
fn measure(halves: &[[u8; 3]], lengths: &mut [u8]) -> Option<()> {
    // A symbol can be computed once both its halves are. The longest chain has 256 steps,
    // because every step adds at least one value and a symbol has at most 256.
    const UNKNOWN: u8 = u8::MAX;
    lengths.fill(UNKNOWN);
    for _ in 0..=256 {
        let mut missing = false;
        for (at, half) in halves.iter().enumerate() {
            if *lengths.get(at)? != UNKNOWN {
                continue;
            }
            let (first, second) = halves_of(*half);
            let length = if second == LEAF {
                Some(0)
            } else {
                match (*lengths.get(first)?, *lengths.get(second)?) {
                    (UNKNOWN, _) | (_, UNKNOWN) => None,
                    (a, b) => Some(a.checked_add(b)?.checked_add(1)?),
                }
            };
            match length {
                Some(length) => *lengths.get_mut(at)? = length,
                None => missing = true,
            }
        }
        if !missing {
            return Some(());
        }
    }
    None
}

impl<'a> Pairs<'a> {
    /// Reads the description of a list of `size` numbers from the front of `bytes`. The flags of
    /// the list come back as well. `lengths` is room for one byte per symbol; what is not needed
    /// comes back.
    pub(crate) fn parse(
        bytes: &mut &'a [u8],
        lengths: &'a mut [u8],
        size: u64,
        constants: bool,
    ) -> Option<(Self, u8, &'a mut [u8])> {
        let [flags, second] = *bytes.first_chunk::<2>()?;
        if flags & 0x80 != 0 {
            let _ = take(bytes, 2)?;
            let value = if constants { u16::from(second) } else { 0 };
            return Some((Self::Constant(value), flags, lengths));
        }
        let head = take(bytes, 10)?;
        let [
            _,
            block_bits,
            index_bits,
            padding,
            b0,
            b1,
            b2,
            b3,
            longest,
            shortest,
        ] = *head.first_chunk::<10>()?;
        let blocks = u32::from_le_bytes([b0, b1, b2, b3]);
        let count = usize::from(longest.checked_sub(shortest)?) + 1;
        let sane = (1..32).contains(&index_bits)
            && (1..=20).contains(&block_bits)
            && shortest > 0
            && usize::from(longest) <= LONGEST;
        if !sane {
            return None;
        }
        let symbols = take(bytes, 2 * count)?.as_chunks::<2>().0;
        let number = usize::from(u16::from_le_bytes(*take(bytes, 2)?.first_chunk()?));
        let halves = take(bytes, 3 * number)?.as_chunks::<3>().0;
        let _ = take(bytes, number & 1)?;
        let (own, rest) = lengths.split_at_mut_checked(number)?;
        measure(halves, own)?;

        // Codes of one length are consecutive, and the first of them follows from the longer
        // ones: every pair of longer codes shares one shorter prefix.
        let mut first = [0; LONGEST];
        let symbol = |at: usize| symbols.get(at).map(|s| u64::from(u16::from_le_bytes(*s)));
        for at in (0..count - 1).rev() {
            let next: u64 = *first.get(at + 1)?;
            *first.get_mut(at)? = (next + symbol(at)?).checked_sub(symbol(at + 1)?)? / 2;
        }
        for (at, code) in first.iter_mut().enumerate().take(count) {
            let length = u32::from(shortest) + u32::try_from(at).ok()?;
            *code = code.checked_shl(64 - length)?;
        }
        Some((
            Self::Coded(Coded {
                block_bits,
                index_bits,
                shortest,
                first,
                symbols,
                halves,
                lengths: own,
                blocks,
                size_entries: blocks.checked_add(u32::from(padding))?,
                index_entries: size.div_ceil(1 << index_bits),
                index_at: 0,
                sizes_at: 0,
                data_at: 0,
            }),
            flags,
            rest,
        ))
    }

    /// Bytes of the index, of the block sizes, and of the blocks.
    pub(crate) fn bytes(&self) -> [u64; 3] {
        match self {
            Self::Constant(_) => [0; 3],
            Self::Coded(c) => [
                c.index_entries * 6,
                u64::from(c.size_entries) * 2,
                u64::from(c.blocks) << c.block_bits,
            ],
        }
    }

    /// Says where one of the three areas starts in the file.
    pub(crate) const fn put_area(&mut self, area: usize, offset: u64) {
        if let Self::Coded(coded) = self {
            match area {
                0 => coded.index_at = offset,
                1 => coded.sizes_at = offset,
                _ => coded.data_at = offset,
            }
        }
    }

    /// The number at a place.
    pub(crate) fn get<R: Reader>(&self, reader: &R, at: u64) -> Option<u16> {
        match self {
            Self::Constant(value) => Some(*value),
            Self::Coded(coded) => coded.get(reader, at),
        }
    }
}

impl Coded<'_> {
    fn get<R: Reader>(&self, reader: &R, at: u64) -> Option<u16> {
        let (block, left) = self.find(reader, at)?;
        let start = self.data_at + (u64::from(block) << self.block_bits);
        let mut bits = Bits::new(reader, start, 1_usize << self.block_bits);
        let mut left = left;
        let symbol = loop {
            let symbol = self.next_symbol(&mut bits)?;
            let values = u32::from(*self.lengths.get(symbol)?) + 1;
            if left < values {
                break symbol;
            }
            left -= values;
        };
        self.expand(symbol, left)
    }

    /// Finds the block with a place, and how many values come before it there.
    fn find<R: Reader>(&self, reader: &R, at: u64) -> Option<(u32, u32)> {
        let entry = at >> self.index_bits;
        if entry >= self.index_entries {
            return None;
        }
        let mut bytes = [0; 6];
        if !reader.read(self.index_at + entry * 6, &mut bytes) {
            return None;
        }
        let [b0, b1, b2, b3, o0, o1] = bytes;
        let block = u32::from_le_bytes([b0, b1, b2, b3]);
        // An entry describes the place in the middle of those that share it.
        let share = 1_i64 << self.index_bits;
        let within = i64::try_from(at).ok()? & (share - 1);
        let mut left = within - share / 2 + i64::from(u16::from_le_bytes([o0, o1]));

        let mut sizes = Sizes::new(self.sizes_at, self.size_entries);
        let mut block = i64::from(block);
        while left < 0 {
            block -= 1;
            left += i64::from(sizes.get(reader, block)?) + 1;
        }
        loop {
            let size = i64::from(sizes.get(reader, block)?);
            if left <= size {
                break;
            }
            left -= size + 1;
            block += 1;
        }
        let block = u32::try_from(block).ok()?;
        (block < self.blocks).then_some((block, u32::try_from(left).ok()?))
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "at most 32 bits are left after the shift"
    )]
    fn next_symbol<R: Reader>(&self, bits: &mut Bits<'_, R>) -> Option<usize> {
        let code = bits.peek()?;
        let step = self
            .first
            .iter()
            .take(self.symbols.len())
            .position(|first| code >= *first)?;
        let length = u32::from(self.shortest) + u32::try_from(step).ok()?;
        let nth = (code - self.first.get(step)?) >> (64 - length);
        bits.skip(length);
        let first = u16::from_le_bytes(*self.symbols.get(step)?);
        Some(usize::from(first) + nth as usize)
    }

    /// Splits a symbol until the wanted value is left.
    fn expand(&self, mut symbol: usize, mut left: u32) -> Option<u16> {
        // Halves are shorter than the whole, so this ends.
        while *self.lengths.get(symbol)? != 0 {
            let (first, second) = halves_of(*self.halves.get(symbol)?);
            let values = u32::from(*self.lengths.get(first)?) + 1;
            if left < values {
                symbol = first;
            } else {
                left -= values;
                symbol = second;
            }
        }
        let (value, _) = halves_of(*self.halves.get(symbol)?);
        u16::try_from(value).ok()
    }
}

/// Reads block sizes a few at a time.
struct Sizes {
    at: u64,
    count: u32,
    start: i64,
    window: [[u8; 2]; WINDOW],
    filled: bool,
}

impl Sizes {
    const fn new(at: u64, count: u32) -> Self {
        Self {
            at,
            count,
            start: 0,
            window: [[0; 2]; WINDOW],
            filled: false,
        }
    }

    fn get<R: Reader>(&mut self, reader: &R, block: i64) -> Option<u16> {
        if block < 0 || block >= i64::from(self.count) {
            return None;
        }
        let place = block - self.start;
        if !self.filled || !(0..REACH).contains(&place) {
            // Around the wanted block, because the search may go either way.
            self.start = (block - REACH / 2).max(0);
            let room = i64::from(self.count) - self.start;
            let len = usize::try_from(room).ok()?.min(WINDOW);
            let window = self.window.get_mut(..len)?.as_flattened_mut();
            if !reader.read(self.at + self.start.unsigned_abs() * 2, window) {
                return None;
            }
            self.filled = true;
        }
        let place = usize::try_from(block - self.start).ok()?;
        self.window.get(place).map(|s| u16::from_le_bytes(*s))
    }
}

/// Reads a block bit by bit, from the top of each byte down.
struct Bits<'r, R> {
    reader: &'r R,
    offset: u64,
    /// How many bytes to read at once: a part of the block, so never beyond the last one.
    step: usize,
    /// How many bytes of the block have not been read.
    left: usize,
    buffer: [u8; 64],
    next: usize,
    /// The next bits, at the top.
    bits: u64,
    have: u32,
}

impl<'r, R: Reader> Bits<'r, R> {
    fn new(reader: &'r R, offset: u64, block: usize) -> Self {
        let step = block.min(64);
        Self {
            reader,
            offset,
            step,
            left: block,
            buffer: [0; 64],
            next: step,
            bits: 0,
            have: 0,
        }
    }

    /// At least the next 32 bits.
    fn peek(&mut self) -> Option<u64> {
        while self.have <= 56 {
            if self.next == self.step {
                let part = self.buffer.get_mut(..self.step)?;
                if self.left == 0 {
                    // Codes end inside their block, so these bits only fill up the buffer.
                    part.fill(0);
                } else if !self.reader.read(self.offset, part) {
                    return None;
                }
                self.left = self.left.saturating_sub(self.step);
                self.offset += self.step as u64;
                self.next = 0;
            }
            let byte = u64::from(*self.buffer.get(self.next)?);
            self.next += 1;
            self.bits |= byte << (56 - self.have);
            self.have += 8;
        }
        Some(self.bits)
    }

    const fn skip(&mut self, count: u32) {
        self.bits <<= count;
        self.have -= count;
    }
}
