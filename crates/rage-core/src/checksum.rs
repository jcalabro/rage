/// Remainders of all single bytes for the CRC-32 that zip, PNG and Python's `zlib` use.
static BYTES: [u32; 256] = {
    let mut table = [0; 256];
    let mut byte = 0_u32;
    while byte < 256 {
        let mut rest = byte;
        let mut bit = 0;
        while bit < 8 {
            rest = (rest >> 1) ^ if rest & 1 == 1 { 0xedb8_8320 } else { 0 };
            bit += 1;
        }
        #[expect(clippy::indexing_slicing, reason = "evaluated at compile time")]
        {
            table[byte as usize] = rest;
        }
        byte += 1;
    }
    table
};

/// The CRC-32 checksum of some bytes, to notice files that were cut short or damaged.
#[must_use]
pub fn checksum(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |rest, byte| {
        let low = usize::from(rest.to_le_bytes()[0] ^ byte);
        (rest >> 8) ^ BYTES.get(low).copied().unwrap_or(0)
    })
}
