//! Minimal pure-Rust RFC 1950 (zlib) + RFC 1951 (DEFLATE) decompressor used to
//! decode zlib-compressed property arrays in Binary FBX 7.x files without
//! adding Cargo dependencies.

/// Hard safety cap on decompressed output size (256 MiB) to guard against
/// corrupt length fields or zip-bomb payloads.
const HARD_MAX_OUTPUT: usize = 256 * 1024 * 1024;

/// Decompresses a zlib (RFC 1950) stream into raw bytes, enforcing `max_len`
/// and verifying the trailing Adler-32 checksum.
pub(super) fn decompress_zlib(input: &[u8], max_len: usize) -> Result<Vec<u8>, String> {
    if input.len() < 6 {
        return Err("Truncated zlib stream".into());
    }
    let cmf = input[0];
    let flg = input[1];
    if (cmf & 0x0f) != 8 {
        return Err(format!(
            "Unsupported zlib compression method {}",
            cmf & 0x0f
        ));
    }
    if ((u16::from(cmf) << 8) | u16::from(flg)) % 31 != 0 {
        return Err("Invalid zlib header checksum".into());
    }
    if (flg & 0x20) != 0 {
        return Err("Zlib preset dictionaries are not supported".into());
    }

    let limit = max_len.min(HARD_MAX_OUTPUT);
    let mut reader = BitReader::new(&input[2..input.len() - 4]);
    let mut out = Vec::with_capacity(limit.min(64 * 1024));

    loop {
        let bfinal = reader.read_bits(1)?;
        let btype = reader.read_bits(2)?;
        match btype {
            0 => inflate_stored(&mut reader, &mut out, limit)?,
            1 => {
                let (lit, dist) = fixed_tables();
                inflate_huffman(&mut reader, &lit, &dist, &mut out, limit)?;
            }
            2 => {
                let (lit, dist) = read_dynamic_tables(&mut reader)?;
                inflate_huffman(&mut reader, &lit, &dist, &mut out, limit)?;
            }
            _ => return Err("Invalid DEFLATE block type 3".into()),
        }
        if bfinal != 0 {
            break;
        }
    }

    let expected_adler = u32::from_be_bytes([
        input[input.len() - 4],
        input[input.len() - 3],
        input[input.len() - 2],
        input[input.len() - 1],
    ]);
    let actual_adler = adler32(&out);
    if actual_adler != expected_adler {
        return Err(format!(
            "Zlib Adler-32 checksum mismatch (expected {expected_adler:#010x}, got {actual_adler:#010x})"
        ));
    }
    Ok(out)
}

pub(super) fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &b in data {
        s1 = (s1 + u32::from(b)) % MOD;
        s2 = (s2 + s1) % MOD;
    }
    (s2 << 16) | s1
}

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u64,
    bit_count: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    fn ensure_bits(&mut self, n: u32) -> Result<(), String> {
        while self.bit_count < n {
            if self.byte_pos >= self.data.len() {
                return Err("Unexpected end of DEFLATE bitstream".into());
            }
            self.bit_buf |= u64::from(self.data[self.byte_pos]) << self.bit_count;
            self.byte_pos += 1;
            self.bit_count += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure_bits(n)?;
        let val = (self.bit_buf & ((1u64 << n) - 1)) as u32;
        self.bit_buf >>= n;
        self.bit_count -= n;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let drop = self.bit_count % 8;
        self.bit_buf >>= drop;
        self.bit_count -= drop;
    }

    fn read_u8_aligned(&mut self) -> Result<u8, String> {
        if self.bit_count >= 8 {
            let val = (self.bit_buf & 0xff) as u8;
            self.bit_buf >>= 8;
            self.bit_count -= 8;
            Ok(val)
        } else {
            if self.byte_pos >= self.data.len() {
                return Err("Unexpected end of stored DEFLATE block".into());
            }
            let val = self.data[self.byte_pos];
            self.byte_pos += 1;
            Ok(val)
        }
    }

    fn read_u16_le_aligned(&mut self) -> Result<u16, String> {
        let lo = self.read_u8_aligned()?;
        let hi = self.read_u8_aligned()?;
        Ok(u16::from_le_bytes([lo, hi]))
    }
}

fn inflate_stored(
    reader: &mut BitReader<'_>,
    out: &mut Vec<u8>,
    limit: usize,
) -> Result<(), String> {
    reader.align_byte();
    let len = reader.read_u16_le_aligned()?;
    let nlen = reader.read_u16_le_aligned()?;
    if len != !nlen {
        return Err("Corrupt stored DEFLATE block length".into());
    }
    let len = usize::from(len);
    if out.len().saturating_add(len) > limit {
        return Err("Decompressed FBX array exceeds expected size".into());
    }
    for _ in 0..len {
        out.push(reader.read_u8_aligned()?);
    }
    Ok(())
}

/// Canonical Huffman table supporting up to 15-bit DEFLATE codes.
struct HuffmanTable {
    counts: [u16; 16],
    symbols: Vec<u16>,
    max_bits: u32,
}

impl HuffmanTable {
    fn from_lengths(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; 16];
        let mut max_bits = 0u32;
        for &len in lengths {
            if len > 15 {
                return Err("Invalid Huffman code length > 15".into());
            }
            if len > 0 {
                counts[usize::from(len)] = counts[usize::from(len)]
                    .checked_add(1)
                    .ok_or("Huffman table overflow")?;
                max_bits = max_bits.max(u32::from(len));
            }
        }
        if max_bits == 0 {
            return Ok(Self {
                counts,
                symbols: Vec::new(),
                max_bits: 0,
            });
        }
        let mut offsets = [0usize; 16];
        let mut total = 0usize;
        for bits in 1..=15 {
            offsets[bits] = total;
            total += usize::from(counts[bits]);
        }
        let mut symbols = vec![0u16; total];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let idx = offsets[usize::from(len)];
                symbols[idx] = sym as u16;
                offsets[usize::from(len)] += 1;
            }
        }
        Ok(Self {
            counts,
            symbols,
            max_bits,
        })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, String> {
        if self.max_bits == 0 {
            return Err("Attempted to decode from empty Huffman table".into());
        }
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: usize = 0;
        for bits in 1..=self.max_bits as usize {
            code = (code << 1) | (reader.read_bits(1)? as i32);
            let count = i32::from(self.counts[bits]);
            if code - count < first {
                let sym_idx = index + (code - first) as usize;
                return self
                    .symbols
                    .get(sym_idx)
                    .copied()
                    .ok_or_else(|| "Invalid Huffman symbol index".into());
            }
            index += count as usize;
            first = (first + count) << 1;
        }
        Err("Invalid Huffman code in DEFLATE stream".into())
    }
}

fn fixed_tables() -> (HuffmanTable, HuffmanTable) {
    let mut lit = [0u8; 288];
    for item in &mut lit[0..=143] {
        *item = 8;
    }
    for item in &mut lit[144..=255] {
        *item = 9;
    }
    for item in &mut lit[256..=279] {
        *item = 7;
    }
    for item in &mut lit[280..=287] {
        *item = 8;
    }
    let dist = [5u8; 32];
    (
        HuffmanTable::from_lengths(&lit).expect("valid fixed literal table"),
        HuffmanTable::from_lengths(&dist).expect("valid fixed distance table"),
    )
}

fn read_dynamic_tables(reader: &mut BitReader<'_>) -> Result<(HuffmanTable, HuffmanTable), String> {
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let hlit = reader.read_bits(5)? as usize + 257;
    let hdist = reader.read_bits(5)? as usize + 1;
    let hclen = reader.read_bits(4)? as usize + 4;
    if hlit > 286 || hdist > 30 {
        return Err("Dynamic Huffman header counts out of range".into());
    }

    let mut code_lengths = [0u8; 19];
    for i in 0..hclen {
        code_lengths[ORDER[i]] = reader.read_bits(3)? as u8;
    }
    let cl_table = HuffmanTable::from_lengths(&code_lengths)?;

    let total = hlit + hdist;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let sym = cl_table.decode(reader)?;
        match sym {
            0..=15 => lengths.push(sym as u8),
            16 => {
                let prev = *lengths
                    .last()
                    .ok_or("DEFLATE repeat symbol 16 with no previous length")?;
                let repeat = reader.read_bits(2)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err("DEFLATE code length table overflow (sym 16)".into());
                }
                lengths.resize(lengths.len() + repeat, prev);
            }
            17 => {
                let repeat = reader.read_bits(3)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err("DEFLATE code length table overflow (sym 17)".into());
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            18 => {
                let repeat = reader.read_bits(7)? as usize + 11;
                if lengths.len() + repeat > total {
                    return Err("DEFLATE code length table overflow (sym 18)".into());
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            _ => return Err("Invalid code-length symbol".into()),
        }
    }

    let lit = HuffmanTable::from_lengths(&lengths[..hlit])?;
    let dist = HuffmanTable::from_lengths(&lengths[hlit..])?;
    Ok((lit, dist))
}

fn inflate_huffman(
    reader: &mut BitReader<'_>,
    lit_table: &HuffmanTable,
    dist_table: &HuffmanTable,
    out: &mut Vec<u8>,
    limit: usize,
) -> Result<(), String> {
    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u32; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u32; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];

    loop {
        let sym = lit_table.decode(reader)?;
        match sym {
            0..=255 => {
                if out.len() >= limit {
                    return Err("Decompressed FBX array exceeds expected size".into());
                }
                out.push(sym as u8);
            }
            256 => return Ok(()),
            257..=285 => {
                let len_idx = usize::from(sym - 257);
                let length =
                    usize::from(LEN_BASE[len_idx]) + reader.read_bits(LEN_EXTRA[len_idx])? as usize;
                let dist_sym = usize::from(dist_table.decode(reader)?);
                if dist_sym >= DIST_BASE.len() {
                    return Err("Invalid DEFLATE distance symbol".into());
                }
                let distance = usize::from(DIST_BASE[dist_sym])
                    + reader.read_bits(DIST_EXTRA[dist_sym])? as usize;
                if distance == 0 || distance > out.len() {
                    return Err("DEFLATE back-reference before start of output".into());
                }
                if out.len().saturating_add(length) > limit {
                    return Err("Decompressed FBX array exceeds expected size".into());
                }
                for _ in 0..length {
                    let b = out[out.len() - distance];
                    out.push(b);
                }
            }
            _ => return Err(format!("Invalid DEFLATE literal/length symbol {sym}")),
        }
    }
}
