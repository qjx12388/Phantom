//! Minimal pure-Rust RFC 1950 (zlib) + RFC 1951 (DEFLATE) decompressor
//! used for Kitty Graphics Protocol `o=z` payloads without extra dependencies.

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const CODE_LEN_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];
const MAX_BITS: usize = 15;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ZlibError {
    InvalidData,
    OutputTooLarge,
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit_buf: u64,
    bit_cnt: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bit_buf: 0,
            bit_cnt: 0,
        }
    }

    #[inline]
    fn fill(&mut self, needed: u32) {
        while self.bit_cnt < needed && self.pos < self.data.len() {
            self.bit_buf |= (self.data[self.pos] as u64) << self.bit_cnt;
            self.pos += 1;
            self.bit_cnt += 8;
        }
    }

    #[inline]
    fn read_bits(&mut self, n: u32) -> Result<u32, ZlibError> {
        if n == 0 {
            return Ok(0);
        }
        self.fill(n);
        if self.bit_cnt < n {
            return Err(ZlibError::InvalidData);
        }
        let val = (self.bit_buf & ((1u64 << n) - 1)) as u32;
        self.bit_buf >>= n;
        self.bit_cnt -= n;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let drop = self.bit_cnt % 8;
        self.bit_buf >>= drop;
        self.bit_cnt -= drop;
    }

    fn read_aligned_bytes(&mut self, count: usize) -> Result<Vec<u8>, ZlibError> {
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(self.read_bits(8)? as u8);
        }
        Ok(out)
    }
}

struct HuffmanTable {
    counts: [u16; MAX_BITS + 1],
    symbols: Vec<u16>,
}

impl HuffmanTable {
    fn build(lengths: &[u8]) -> Result<Self, ZlibError> {
        let mut counts = [0u16; MAX_BITS + 1];
        for &len in lengths {
            if len as usize > MAX_BITS {
                return Err(ZlibError::InvalidData);
            }
            if len > 0 {
                counts[len as usize] += 1;
            }
        }
        let mut offsets = [0usize; MAX_BITS + 1];
        let mut left: i32 = 1;
        for bits in 1..=MAX_BITS {
            left <<= 1;
            left -= counts[bits] as i32;
            if left < 0 {
                return Err(ZlibError::InvalidData);
            }
            if bits < MAX_BITS {
                offsets[bits + 1] = offsets[bits] + counts[bits] as usize;
            }
        }
        let total: usize = counts[1..].iter().map(|&c| c as usize).sum();
        let mut symbols = vec![0u16; total];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let idx = offsets[len as usize];
                symbols[idx] = sym as u16;
                offsets[len as usize] = idx + 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, br: &mut BitReader<'_>) -> Result<u16, ZlibError> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0usize;
        for len in 1..=MAX_BITS {
            code |= br.read_bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                return self
                    .symbols
                    .get(index + (code - first) as usize)
                    .copied()
                    .ok_or(ZlibError::InvalidData);
            }
            index += count as usize;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err(ZlibError::InvalidData)
    }
}

/// Decompresses an RFC 1950 zlib stream, rejecting outputs exceeding `max_output`.
pub(crate) fn decompress_zlib(input: &[u8], max_output: usize) -> Result<Vec<u8>, ZlibError> {
    if input.len() < 6 {
        return Err(ZlibError::InvalidData);
    }
    let cmf = input[0];
    let flg = input[1];
    // CM must be 8 (DEFLATE), CINFO <= 7 (<= 32 KiB window), checksum mod 31 == 0, no FDICT.
    if (cmf & 0x0F) != 8
        || (cmf >> 4) > 7
        || !(((cmf as u16) << 8) | flg as u16).is_multiple_of(31)
        || (flg & 0x20) != 0
    {
        return Err(ZlibError::InvalidData);
    }

    let mut br = BitReader::new(&input[2..input.len() - 4]);
    let mut out = Vec::new();

    loop {
        let bfinal = br.read_bits(1)?;
        let btype = br.read_bits(2)?;
        match btype {
            0 => {
                br.align_byte();
                let header = br.read_aligned_bytes(4)?;
                let len = u16::from_le_bytes([header[0], header[1]]) as usize;
                let nlen = u16::from_le_bytes([header[2], header[3]]);
                if (len as u16) != !nlen {
                    return Err(ZlibError::InvalidData);
                }
                if out.len().saturating_add(len) > max_output {
                    return Err(ZlibError::OutputTooLarge);
                }
                let block = br.read_aligned_bytes(len)?;
                out.extend_from_slice(&block);
            }
            1 => {
                let mut litlen = [0u8; 288];
                for slot in &mut litlen[0..=143] {
                    *slot = 8;
                }
                for slot in &mut litlen[144..=255] {
                    *slot = 9;
                }
                for slot in &mut litlen[256..=279] {
                    *slot = 7;
                }
                for slot in &mut litlen[280..=287] {
                    *slot = 8;
                }
                let dist = [5u8; 32];
                let ll_tbl = HuffmanTable::build(&litlen)?;
                let d_tbl = HuffmanTable::build(&dist)?;
                decode_codes(&mut br, &ll_tbl, &d_tbl, &mut out, max_output)?;
            }
            2 => {
                let hlit = br.read_bits(5)? as usize + 257;
                let hdist = br.read_bits(5)? as usize + 1;
                let hclen = br.read_bits(4)? as usize + 4;
                if hlit > 286 || hdist > 30 {
                    return Err(ZlibError::InvalidData);
                }
                let mut cl_lens = [0u8; 19];
                for &slot in CODE_LEN_ORDER.iter().take(hclen) {
                    cl_lens[slot] = br.read_bits(3)? as u8;
                }
                let cl_tbl = HuffmanTable::build(&cl_lens)?;
                let total = hlit + hdist;
                let mut lens = Vec::with_capacity(total);
                while lens.len() < total {
                    let sym = cl_tbl.decode(&mut br)?;
                    match sym {
                        0..=15 => lens.push(sym as u8),
                        16 => {
                            let prev = *lens.last().ok_or(ZlibError::InvalidData)?;
                            let rep = br.read_bits(2)? as usize + 3;
                            if lens.len() + rep > total {
                                return Err(ZlibError::InvalidData);
                            }
                            lens.resize(lens.len() + rep, prev);
                        }
                        17 => {
                            let rep = br.read_bits(3)? as usize + 3;
                            if lens.len() + rep > total {
                                return Err(ZlibError::InvalidData);
                            }
                            lens.resize(lens.len() + rep, 0);
                        }
                        18 => {
                            let rep = br.read_bits(7)? as usize + 11;
                            if lens.len() + rep > total {
                                return Err(ZlibError::InvalidData);
                            }
                            lens.resize(lens.len() + rep, 0);
                        }
                        _ => return Err(ZlibError::InvalidData),
                    }
                }
                let ll_tbl = HuffmanTable::build(&lens[..hlit])?;
                let d_tbl = HuffmanTable::build(&lens[hlit..])?;
                decode_codes(&mut br, &ll_tbl, &d_tbl, &mut out, max_output)?;
            }
            _ => return Err(ZlibError::InvalidData),
        }
        if bfinal == 1 {
            break;
        }
    }

    let expected = u32::from_be_bytes([
        input[input.len() - 4],
        input[input.len() - 3],
        input[input.len() - 2],
        input[input.len() - 1],
    ]);
    if adler32(&out) != expected {
        return Err(ZlibError::InvalidData);
    }
    Ok(out)
}

fn decode_codes(
    br: &mut BitReader<'_>,
    ll_tbl: &HuffmanTable,
    d_tbl: &HuffmanTable,
    out: &mut Vec<u8>,
    max_output: usize,
) -> Result<(), ZlibError> {
    loop {
        let sym = ll_tbl.decode(br)? as usize;
        match sym {
            0..=255 => {
                if out.len() >= max_output {
                    return Err(ZlibError::OutputTooLarge);
                }
                out.push(sym as u8);
            }
            256 => return Ok(()),
            257..=285 => {
                let l_idx = sym - 257;
                let length = LEN_BASE[l_idx] as usize + br.read_bits(LEN_EXTRA[l_idx] as u32)? as usize;
                let d_sym = d_tbl.decode(br)? as usize;
                if d_sym >= DIST_BASE.len() {
                    return Err(ZlibError::InvalidData);
                }
                let dist =
                    DIST_BASE[d_sym] as usize + br.read_bits(DIST_EXTRA[d_sym] as u32)? as usize;
                if dist == 0 || dist > out.len() {
                    return Err(ZlibError::InvalidData);
                }
                if out.len().saturating_add(length) > max_output {
                    return Err(ZlibError::OutputTooLarge);
                }
                for _ in 0..length {
                    let b = out[out.len() - dist];
                    out.push(b);
                }
            }
            _ => return Err(ZlibError::InvalidData),
        }
    }
}

fn adler32(bytes: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &b in bytes {
        s1 = (s1 + b as u32) % MOD;
        s2 = (s2 + s1) % MOD;
    }
    (s2 << 16) | s1
}
