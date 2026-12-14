//! A JPEG picture read at a half, a quarter or an eighth of its size (M6.1045).
//!
//! A photo of 200 megapixels is shown on at most 1920 x 1080 pixels, but the readers give it whole: two gigabytes of
//! memory and seconds, most of them spent on pixels that are averaged away at once. A JPEG's blocks hold the picture by its
//! frequencies, so the smaller picture is made from the low ones alone (the inverse transform of 4 x 4, 2 x 2 or 1 x 1 of
//! them), and only the smaller picture is ever in memory. The chroma, often stored at half the luma's size, keeps more
//! of its frequencies, so that it has the size of the smaller picture without being enlarged.
//!
//! Read here: Huffman-coded pictures of 8 bits in one (grey) or three components, sequential (baseline and extended)
//! and progressive, in one scan or several, with restart intervals. Everything else (four inks, 12 bits, arithmetic
//! coding), and a damaged file, is `None`: the caller reads it as it did before.
//!
//! From ITU-T T.81 (the markers B.1 and B.2, the decoding A.3 and F.2, the progressive scans G.1 and G.2); the marker
//! that names the colours from ITU-T T.872 6.5.3 (Adobe's APP14: its transform 0 is RGB).

/// The most samples of each reduced plane (8 bits each).
const MOST_SAMPLES: usize = 1 << 28;
/// The most scans of a picture: progressive ones have about ten. (A scan of a few bytes may go through every block.)
const MOST_SCANS: usize = 128;
/// The most blocks all scans of a picture walk through (M6.1078). The largest one read has some 15 million in its three
/// components, a progressive one ten scans or so; a run of blocks without anything costs a file next to nothing, the
/// walk over them does not.
const MOST_WALKED: usize = 1 << 28;
/// The coefficients' places in a block, `row * 8 + column`, in the order they are coded (T.81 figure A.6).
const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, //
    12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, //
    35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, //
    58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
/// The bits a Huffman code is looked up by at once; longer ones are found length by length.
const LOOKUP_BITS: u32 = 9;

/// A picture read: its size, and its pixels, one (grey) or three (red, green, blue) bytes each.
pub(crate) struct Reduced {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) channels: usize,
    pub(crate) pixels: Vec<u8>,
}

/// A Huffman table (T.81 C.2, F.2.2.3).
struct Huffman {
    /// For the next [`LOOKUP_BITS`] bits: the code's length (0: longer than that) and its value.
    fast: Vec<(u8, u8)>,
    /// By the length of the code: the largest code of it, left-aligned in 16 bits and one past it; the first code's and
    /// the first value's difference.
    ends: [u32; 17],
    offsets: [i32; 17],
    values: Vec<u8>,
}

impl Huffman {
    /// The table of `counts` codes of each length 1 to 16 and their `values`.
    fn new(counts: &[u8; 16], values: &[u8]) -> Option<Self> {
        let total: usize = counts.iter().map(|count| usize::from(*count)).sum();
        if total > 256 || values.len() < total {
            return None;
        }
        let mut fast = vec![(0u8, 0u8); 1 << LOOKUP_BITS];
        let mut ends = [0u32; 17];
        let mut offsets = [0i32; 17];
        let mut code = 0u32;
        let mut at = 0usize;
        for (length, count) in (1u32..=16).zip(counts) {
            let index = length as usize;
            *offsets.get_mut(index)? = i32::try_from(at).ok()? - i32::try_from(code).ok()?;
            for _ in 0..*count {
                // More codes than the length has: not a table.
                if code >> length != 0 {
                    return None;
                }
                if length <= LOOKUP_BITS {
                    let first = (code << (LOOKUP_BITS - length)) as usize;
                    let same = 1usize << (LOOKUP_BITS - length);
                    let value = *values.get(at)?;
                    fast.get_mut(first..first + same)?
                        .fill((u8::try_from(length).ok()?, value));
                }
                code += 1;
                at += 1;
            }
            *ends.get_mut(index)? = code << (16 - length);
            code <<= 1;
        }
        Some(Self {
            fast,
            ends,
            offsets,
            values: values.get(..total)?.to_vec(),
        })
    }
}

/// The bits of a scan's data: the zero byte after a 0xFF taken out, zeros after its end (T.81 F.2.2.5).
struct Bits<'a> {
    data: &'a [u8],
    /// Where the next byte is.
    at: usize,
    held: u64,
    count: u32,
    /// The bits given that the data did not have.
    missing: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8], at: usize) -> Self {
        Self {
            data,
            at,
            held: 0,
            count: 0,
            missing: 0,
        }
    }

    /// Holds at least 32 bits.
    #[inline]
    fn fill(&mut self) {
        while self.count <= 56 {
            let byte = match self.data.get(self.at) {
                Some(0xff) => match self.data.get(self.at + 1) {
                    Some(0) => {
                        self.at += 2;
                        0xff
                    }
                    // A marker, or the end: no more data.
                    _ => {
                        self.missing += 8;
                        0
                    }
                },
                Some(byte) => {
                    self.at += 1;
                    *byte
                }
                None => {
                    self.missing += 8;
                    0
                }
            };
            self.held |= u64::from(byte) << (56 - self.count);
            self.count += 8;
        }
    }

    /// Whether bits were taken that the data does not have.
    fn ran_out(&self) -> bool {
        self.missing > self.count
    }

    #[inline]
    fn drop_bits(&mut self, count: u32) {
        self.held <<= count;
        self.count = self.count.saturating_sub(count);
    }

    /// The next `count` bits (0 to 16).
    #[inline]
    fn take(&mut self, count: u32) -> i32 {
        if count == 0 {
            return 0;
        }
        if self.count < count {
            self.fill();
        }
        let bits = (self.held >> (64 - count)) as i32;
        self.drop_bits(count);
        bits
    }

    /// The next `size` bits as the value they stand for (T.81 F.2.2.1, EXTEND).
    #[inline]
    fn value(&mut self, size: u32) -> i32 {
        if size == 0 {
            return 0;
        }
        let bits = self.take(size);
        if bits < 1 << (size - 1) {
            bits - (1 << size) + 1
        } else {
            bits
        }
    }

    /// The next Huffman code's value.
    #[inline]
    fn code(&mut self, table: &Huffman) -> Option<u8> {
        if self.count < 32 {
            self.fill();
        }
        let (length, value) = *table.fast.get((self.held >> (64 - LOOKUP_BITS)) as usize)?;
        if length != 0 {
            self.drop_bits(u32::from(length));
            return Some(value);
        }
        let next = (self.held >> 48) as u32;
        for length in LOOKUP_BITS + 1..=16 {
            if next < *table.ends.get(length as usize)? {
                let code = i32::try_from(next >> (16 - length)).ok()?;
                self.drop_bits(length);
                let at = usize::try_from(code + table.offsets.get(length as usize)?).ok()?;
                return table.values.get(at).copied();
            }
        }
        None
    }

    /// Goes on after the next restart marker, whose number is `number` (T.81 F.2.1.3.1, E.2.4).
    fn restart(&mut self, number: u8) -> Option<()> {
        let mut at = self.at;
        // Fill bytes before the marker.
        while self.data.get(at) == Some(&0xff) && self.data.get(at + 1) == Some(&0xff) {
            at += 1;
        }
        if self.data.get(at..at + 2)? != [0xff, 0xd0 | number] || self.ran_out() {
            return None;
        }
        *self = Self::new(self.data, at + 2);
        Some(())
    }
}

/// A component of the picture (T.81 B.2.2) and what is kept of it.
struct Component {
    id: u8,
    /// Its blocks in an MCU, across and down.
    across: usize,
    down: usize,
    quantizer: usize,
    /// The samples each of its blocks gives in the smaller picture, across and down (1, 2, 4 or 8).
    wide: usize,
    high: usize,
    /// Its blocks in whole MCUs, across and down; those of its own samples, which a scan of it alone has (A.2.2).
    blocks: (usize, usize),
    own_blocks: (usize, usize),
    /// Its samples in the smaller picture, `blocks.0 * wide` a row.
    plane: Vec<u8>,
    /// Of a progressive picture: each block's coefficients that are kept (`wide` x `high` of them), and which of all its
    /// coefficients are not zero so far (a bit each, in coding order).
    coefficients: Vec<i16>,
    nonzero: Vec<u64>,
    /// The inverse transforms across and down ([`basis`]).
    bases: (Vec<[f32; 8]>, Vec<[f32; 8]>),
    /// The quantizer's steps in coding order, taken from its table at its first scan.
    steps: Option<[u16; 64]>,
}

/// A frame header's progressive scan (T.81 G.1.1.1).
#[derive(Clone, Copy)]
struct Part {
    /// The first and the last coefficient of it, in coding order.
    first: usize,
    last: usize,
    /// The bit before (0 at the first scan of the coefficients) and the one it ends at.
    before: u32,
    low: u32,
}

/// The weights of `size` samples' first `size` frequencies, scaled so that the sum of two such passes over a block of
/// 8 x 8 coefficients gives the samples' levels: `size / 8` of the orthonormal inverse transform (T.81 A.3.3 has it for
/// 8).
fn basis(size: usize) -> Vec<[f32; 8]> {
    (0..size)
        .map(|x| {
            let mut row = [0f32; 8];
            for (u, weight) in row.iter_mut().take(size).enumerate() {
                let scale = if u == 0 {
                    1.0
                } else {
                    std::f64::consts::SQRT_2
                };
                let angle =
                    (2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / (2 * size) as f64;
                // sqrt(size / 8) for the level, sqrt(1 / size) of the transform: 1 / sqrt(8) whatever the size.
                *weight = (scale * angle.cos() / 8f64.sqrt()) as f32;
            }
            row
        })
        .collect()
}

impl Component {
    /// Draws the block at (`x`, `y`) blocks into the plane from `kept`, its `wide` x `high` coefficients (multiplied by
    /// the quantizer's steps).
    fn draw(&mut self, (x, y): (usize, usize), kept: &[f32; 64]) -> Option<()> {
        let (wide, high) = (self.wide, self.high);
        let stride = self.blocks.0 * wide;
        let start = (y * high).checked_mul(stride)?.checked_add(x * wide)?;
        // Most blocks of a smooth part have a level and nothing else.
        if kept.iter().skip(1).all(|value| *value == 0.0) {
            let level = sample(kept[0] / 8.0);
            for row in 0..high {
                let at = start + row * stride;
                self.plane.get_mut(at..at + wide)?.fill(level);
            }
            return Some(());
        }
        let (across, down) = &self.bases;
        // Across each kept row of frequencies, then down.
        let mut rows = [[0f32; 8]; 8];
        for (out, coefficients) in rows.iter_mut().zip(kept.as_chunks::<8>().0).take(high) {
            for (out, weights) in out.iter_mut().zip(across) {
                *out = weights.iter().zip(coefficients).map(|(a, b)| a * b).sum();
            }
        }
        for (row, weights) in down.iter().enumerate() {
            let mut line = [0f32; 8];
            for (values, weight) in rows.iter().zip(weights).take(high) {
                for (sum, value) in line.iter_mut().zip(values) {
                    *sum += value * weight;
                }
            }
            let at = start + row * stride;
            for (out, value) in self.plane.get_mut(at..at + wide)?.iter_mut().zip(line) {
                *out = sample(value);
            }
        }
        Some(())
    }
}

/// A sample from its level around 128.
#[inline]
fn sample(level: f32) -> u8 {
    // `as` saturates.
    (level + 128.5) as u8
}

/// The state of a scan's decoding for one of its components.
struct Coded {
    component: usize,
    dc: usize,
    ac: usize,
    /// The level of the block before.
    level: i32,
}

/// The picture whose file is `file`, its sides divided by `step` (2, 4 or 8) and rounded; `None` when it is not read here.
pub(crate) fn read(file: &[u8], step: usize) -> Option<Reduced> {
    if !matches!(step, 2 | 4 | 8) || file.get(..2)? != [0xff, 0xd8] {
        return None;
    }
    let mut picture = Picture::default();
    let mut at = 2usize;
    loop {
        // Fill bytes before a marker.
        while file.get(at) == Some(&0xff) && file.get(at + 1) == Some(&0xff) {
            at += 1;
        }
        let &[0xff, marker] = file.get(at..at + 2)? else {
            return None;
        };
        at += 2;
        match marker {
            0xd9 => break,
            0x01 | 0xd0..=0xd7 => continue,
            _ => {}
        }
        let length = usize::from(u16::from_be_bytes(file.get(at..at + 2)?.try_into().ok()?));
        let body = file.get(at + 2..at.checked_add(length)?)?;
        at += length;
        match marker {
            0xdb => picture.quantizers(body)?,
            0xc4 => picture.huffman_tables(body)?,
            0xdd => picture.interval = usize::from(u16::from_be_bytes(body.try_into().ok()?)),
            0xee if body.starts_with(b"Adobe") => picture.transform = body.get(11).copied(),
            0xc0..=0xc2 => picture.frame(body, marker == 0xc2, step, file.len())?,
            // Lossless, hierarchical or arithmetic coding.
            0xc3 | 0xc5..=0xcf => return None,
            0xda => at = picture.scan(file, at, body)?,
            _ => {}
        }
        // Encoders that leave out the end marker.
        if at >= file.len() {
            break;
        }
    }
    picture.finish(step)
}

/// What has been read of a picture.
#[derive(Default)]
struct Picture {
    tables: [Option<[u16; 64]>; 4],
    dc: [Option<Huffman>; 4],
    ac: [Option<Huffman>; 4],
    interval: usize,
    /// Adobe's marker's transform: 0 the components are red, green and blue.
    transform: Option<u8>,
    size: (usize, usize),
    /// The MCUs across and down.
    mcus: (usize, usize),
    progressive: bool,
    components: Vec<Component>,
    /// Whether a scan gave each component its level.
    seen: [bool; 3],
    scans: usize,
    /// The blocks its scans walked through.
    walked: usize,
}

impl Picture {
    /// Quantization tables (T.81 B.2.4.1).
    fn quantizers(&mut self, mut body: &[u8]) -> Option<()> {
        while let Some((kind, rest)) = body.split_first() {
            let mut table = [0u16; 64];
            let wide = kind >> 4 != 0;
            let bytes = if wide { 128 } else { 64 };
            let steps = rest.get(..bytes)?;
            if wide {
                for (step, pair) in table.iter_mut().zip(steps.as_chunks::<2>().0) {
                    *step = u16::from_be_bytes(*pair);
                }
            } else {
                for (step, byte) in table.iter_mut().zip(steps) {
                    *step = u16::from(*byte);
                }
            }
            *self.tables.get_mut(usize::from(kind & 15))? = Some(table);
            body = rest.get(bytes..)?;
        }
        Some(())
    }

    /// Huffman tables (T.81 B.2.4.2).
    fn huffman_tables(&mut self, mut body: &[u8]) -> Option<()> {
        while let Some((kind, rest)) = body.split_first() {
            let counts: &[u8; 16] = rest.get(..16)?.try_into().ok()?;
            let total: usize = counts.iter().map(|count| usize::from(*count)).sum();
            let values = rest.get(16..16 + total)?;
            let tables = if kind >> 4 == 0 {
                &mut self.dc
            } else {
                &mut self.ac
            };
            *tables.get_mut(usize::from(kind & 15))? = Some(Huffman::new(counts, values)?);
            body = rest.get(16 + total..)?;
        }
        Some(())
    }

    /// The frame header (T.81 B.2.2) of a file of `length` bytes.
    fn frame(&mut self, body: &[u8], progressive: bool, step: usize, length: usize) -> Option<()> {
        let &[precision, h0, h1, w0, w1, count, ..] = body else {
            return None;
        };
        let (width, height) = (
            usize::from(u16::from_be_bytes([w0, w1])),
            usize::from(u16::from_be_bytes([h0, h1])),
        );
        if precision != 8
            || width == 0
            || height == 0
            || !matches!(count, 1 | 3)
            || !self.components.is_empty()
        {
            return None;
        }
        let described = body.get(6..6 + usize::from(count) * 3)?.as_chunks::<3>().0;
        // A picture of one component has blocks of it alone, whatever its factors say (A.2.2).
        let factors = |part: &[u8; 3]| {
            if count == 1 {
                (1, 1)
            } else {
                (usize::from(part[1] >> 4), usize::from(part[1] & 15))
            }
        };
        let widest = described.iter().map(|part| factors(part).0).max()?;
        let highest = described.iter().map(|part| factors(part).1).max()?;
        if widest == 0 || highest == 0 || widest > 4 || highest > 4 {
            return None;
        }
        self.mcus = (width.div_ceil(8 * widest), height.div_ceil(8 * highest));
        let mut coded = 0usize;
        for part in described {
            let (across, down) = factors(part);
            // The samples a block gives, so that every component has the smaller picture's size.
            let samples = |most: usize, own: usize| {
                let divisor = step.checked_mul(own)?;
                (divisor != 0 && (8 * most).is_multiple_of(divisor))
                    .then(|| 8 * most / divisor)
                    .filter(|samples| matches!(samples, 1 | 2 | 4 | 8))
            };
            let (wide, high) = (samples(widest, across)?, samples(highest, down)?);
            let blocks = (self.mcus.0 * across, self.mcus.1 * down);
            let own =
                |length: usize, own: usize, most: usize| (length * own).div_ceil(most).div_ceil(8);
            let samples = (blocks.0 * wide).checked_mul(blocks.1 * high)?;
            if samples > MOST_SAMPLES {
                return None;
            }
            let count = blocks.0.checked_mul(blocks.1)?;
            let own_blocks = (own(width, across, widest), own(height, down, highest));
            // M6.1078: a block's level takes a bit of the file or more. One that is shorter says a size it does not have:
            // a file of a few bytes would ask for gigabytes.
            coded += own_blocks.0.checked_mul(own_blocks.1)?;
            if coded / 8 > length {
                return None;
            }
            self.components.push(Component {
                id: part[0],
                across,
                down,
                quantizer: usize::from(part[2]),
                wide,
                high,
                blocks,
                own_blocks,
                plane: vec![0; samples],
                coefficients: if progressive {
                    vec![0; samples]
                } else {
                    Vec::new()
                },
                nonzero: if progressive {
                    vec![0; count]
                } else {
                    Vec::new()
                },
                bases: (basis(wide), basis(high)),
                steps: None,
            });
        }
        self.size = (width, height);
        self.progressive = progressive;
        Some(())
    }

    /// Reads the scan whose header is `body` and whose data begins at `at` of `file` (T.81 B.2.3); where its data ends.
    fn scan(&mut self, file: &[u8], at: usize, body: &[u8]) -> Option<usize> {
        self.scans += 1;
        if self.scans > MOST_SCANS {
            return None;
        }
        let (&count, rest) = body.split_first()?;
        let parts = rest.get(..usize::from(count) * 2)?.as_chunks::<2>().0;
        let &[first, last, bits] = rest.get(usize::from(count) * 2..)?.first_chunk::<3>()?;
        let mut coded = Vec::with_capacity(parts.len());
        for [id, tables] in parts {
            let component = self.components.iter().position(|part| part.id == *id)?;
            if coded
                .iter()
                .any(|before: &Coded| before.component == component)
            {
                return None;
            }
            coded.push(Coded {
                component,
                dc: usize::from(tables >> 4),
                ac: usize::from(tables & 15),
                level: 0,
            });
        }
        let part = self.progressive.then_some(Part {
            first: usize::from(first),
            last: usize::from(last),
            before: u32::from(bits >> 4),
            low: u32::from(bits & 15),
        });
        if let Some(part) = part {
            let levels = part.first == 0;
            if part.first > part.last
                || part.last > 63
                || (levels && part.last != 0)
                || (!levels && coded.len() != 1)
                || part.low > 13
                || (part.before != 0 && part.before != part.low + 1)
            {
                return None;
            }
        }
        for scan in &coded {
            let component = self.components.get_mut(scan.component)?;
            if component.steps.is_none() {
                component.steps = Some((*self.tables.get(component.quantizer)?)?);
            }
            let seen = self.seen.get_mut(scan.component)?;
            if part.is_none_or(|part| part.first == 0) {
                *seen = true;
            } else if !*seen {
                // The levels come before the other coefficients (T.81 G.1.1.1.1).
                return None;
            }
        }
        let mut bits = Bits::new(file, at);
        self.blocks(&mut coded, part, &mut bits)?;
        if bits.ran_out() {
            return None;
        }
        // The next marker that is none of the data's.
        let mut end = bits.at;
        loop {
            match file.get(end..end + 2) {
                Some(&[0xff, marker]) if !matches!(marker, 0 | 0xff | 0xd0..=0xd7) => {
                    return Some(end);
                }
                Some(_) => end += 1,
                None => return Some(file.len()),
            }
        }
    }

    /// Reads the blocks of a scan of the components `coded` (T.81 A.2, E.2.3).
    fn blocks(
        &mut self,
        coded: &mut [Coded],
        part: Option<Part>,
        bits: &mut Bits<'_>,
    ) -> Option<()> {
        let alone = coded.len() == 1;
        let (across, down) = if alone {
            self.components.get(coded.first()?.component)?.own_blocks
        } else {
            self.mcus
        };
        // (Counted by MCUs: at most ten blocks each, B.2.3, but for one component one.)
        let own = |scan: &Coded| {
            let component = self.components.get(scan.component);
            component.map_or(1, |part| part.across * part.down)
        };
        let each = if alone {
            1
        } else {
            coded.iter().map(own).sum()
        };
        self.walked += across.checked_mul(down)?.checked_mul(each)?;
        if self.walked > MOST_WALKED {
            return None;
        }
        // The blocks left of a run of blocks without any more coefficients (progressive scans).
        let mut run = 0u32;
        let mut number = 0u8;
        let mut until = self.interval;
        for y in 0..down {
            for x in 0..across {
                if self.interval != 0 {
                    if until == 0 {
                        bits.restart(number)?;
                        number = (number + 1) & 7;
                        until = self.interval;
                        run = 0;
                        for scan in coded.iter_mut() {
                            scan.level = 0;
                        }
                    }
                    until -= 1;
                }
                for scan in coded.iter_mut() {
                    let component = self.components.get_mut(scan.component)?;
                    let (wide, high) = if alone {
                        (1, 1)
                    } else {
                        (component.across, component.down)
                    };
                    for row in 0..high {
                        for column in 0..wide {
                            let place = (x * wide + column, y * high + row);
                            match part {
                                None => {
                                    let dc = self.dc.get(scan.dc)?.as_ref()?;
                                    let ac = self.ac.get(scan.ac)?.as_ref()?;
                                    whole_block(component, place, (dc, ac), &mut scan.level, bits)?;
                                }
                                Some(part) if part.first == 0 => {
                                    let dc = self.dc.get(scan.dc);
                                    let dc = dc.and_then(Option::as_ref);
                                    level_part(
                                        component,
                                        place,
                                        (dc, part),
                                        &mut scan.level,
                                        bits,
                                    )?;
                                }
                                Some(part) => {
                                    let ac = self.ac.get(scan.ac)?.as_ref()?;
                                    if part.before == 0 {
                                        first_part(component, place, (ac, part), &mut run, bits)?;
                                    } else {
                                        refine_part(component, place, (ac, part), &mut run, bits)?;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // A file cut short: the rest would be grey.
            if bits.ran_out() {
                return None;
            }
        }
        Some(())
    }

    /// The smaller picture from the components' planes.
    fn finish(mut self, step: usize) -> Option<Reduced> {
        let count = self.components.len();
        if count == 0 || self.seen.iter().take(count).any(|seen| !seen) {
            return None;
        }
        if self.progressive {
            for component in &mut self.components {
                draw_coefficients(component)?;
            }
        }
        let (width, height) = (
            ((self.size.0 + step / 2) / step).max(1),
            ((self.size.1 + step / 2) / step).max(1),
        );
        // A picture whose last pixels are fewer than half a step is cut there; the planes have whole blocks.
        let rgb = self.transform == Some(0)
            || self.transform.is_none() && self.components.iter().map(|part| part.id).eq(*b"RGB");
        let mut pixels = vec![0u8; width.checked_mul(height)?.checked_mul(count)?];
        let mut rows = Vec::with_capacity(count);
        for component in &self.components {
            rows.push(
                component
                    .plane
                    .chunks_exact((component.blocks.0 * component.wide).max(1)),
            );
        }
        for line in pixels.chunks_exact_mut(width * count) {
            if let [only] = rows.as_mut_slice() {
                line.copy_from_slice(only.next()?.get(..width)?);
                continue;
            }
            let [first, second, third] = rows.as_mut_slice() else {
                return None;
            };
            let (first, second, third) = (
                first.next()?.get(..width)?,
                second.next()?.get(..width)?,
                third.next()?.get(..width)?,
            );
            let samples = first.iter().zip(second).zip(third);
            for (out, ((a, b), c)) in line.as_chunks_mut::<3>().0.iter_mut().zip(samples) {
                *out = if rgb {
                    [*a, *b, *c]
                } else {
                    from_ycc(*a, *b, *c)
                };
            }
        }
        Some(Reduced {
            width,
            height,
            channels: count,
            pixels,
        })
    }
}

/// Red, green and blue from luma and chroma (ITU-T T.871 7: BT.601's, the full range).
#[inline]
fn from_ycc(y: u8, cb: u8, cr: u8) -> [u8; 3] {
    let (y, cb, cr) = (f32::from(y), f32::from(cb) - 128.0, f32::from(cr) - 128.0);
    // `as` saturates.
    [
        (y + 1.402 * cr + 0.5) as u8,
        (y - 0.344_136_3 * cb - 0.714_136_3 * cr + 0.5) as u8,
        (y + 1.772 * cb + 0.5) as u8,
    ]
}

/// Reads a block of a sequential scan and draws it (T.81 F.2.2).
fn whole_block(
    component: &mut Component,
    place: (usize, usize),
    (dc, ac): (&Huffman, &Huffman),
    level: &mut i32,
    bits: &mut Bits<'_>,
) -> Option<()> {
    let steps = component.steps.as_ref()?;
    let (wide, high) = (component.wide, component.high);
    let mut kept = [0f32; 64];
    let size = bits.code(dc)?;
    if size > 11 {
        return None;
    }
    *level = level.wrapping_add(bits.value(u32::from(size)));
    kept[0] = (*level as f32) * f32::from(steps[0]);
    let mut at = 1usize;
    while at < 64 {
        let code = bits.code(ac)?;
        let (zeros, size) = (usize::from(code >> 4), u32::from(code & 15));
        if size == 0 {
            if zeros != 15 {
                break;
            }
            at += 16;
            continue;
        }
        at += zeros;
        let place = usize::from(*ZIGZAG.get(at)?);
        let value = bits.value(size);
        if place % 8 < wide && place / 8 < high {
            *kept.get_mut(place)? = value as f32 * f32::from(*steps.get(at)?);
        }
        at += 1;
    }
    component.draw(place, &kept)
}

/// Reads a block's level, or a bit more of it, in a progressive scan (T.81 G.1.2.1).
fn level_part(
    component: &mut Component,
    (x, y): (usize, usize),
    (dc, part): (Option<&Huffman>, Part),
    level: &mut i32,
    bits: &mut Bits<'_>,
) -> Option<()> {
    let block = y * component.blocks.0 + x;
    let slot = component
        .coefficients
        .get_mut(block * component.wide * component.high)?;
    if part.before == 0 {
        let size = bits.code(dc?)?;
        if size > 11 {
            return None;
        }
        *level = level.wrapping_add(bits.value(u32::from(size)));
        // `as` keeps the low bits of a level no picture has.
        *slot = (*level << part.low) as i16;
    } else if bits.take(1) == 1 {
        *slot |= 1 << part.low;
    }
    Some(())
}

/// Where the coefficient `at` (in coding order) of a block is kept, if it is.
#[inline]
fn kept_at(at: usize, (wide, high): (usize, usize)) -> Option<usize> {
    let place = usize::from(*ZIGZAG.get(at)?);
    (place % 8 < wide && place / 8 < high).then_some(place / 8 * wide + place % 8)
}

/// Reads a block's coefficients in their first progressive scan (T.81 G.1.2.2).
fn first_part(
    component: &mut Component,
    (x, y): (usize, usize),
    (ac, part): (&Huffman, Part),
    run: &mut u32,
    bits: &mut Bits<'_>,
) -> Option<()> {
    if *run > 0 {
        *run -= 1;
        return Some(());
    }
    let shape = (component.wide, component.high);
    let block = y * component.blocks.0 + x;
    let kept = shape.0 * shape.1;
    let mut at = part.first;
    while at <= part.last {
        let code = bits.code(ac)?;
        let (zeros, size) = (usize::from(code >> 4), u32::from(code & 15));
        if size == 0 {
            if zeros == 15 {
                at += 16;
                continue;
            }
            // This block and so many more have nothing left.
            *run = (1 << zeros) - 1 + u32::try_from(bits.take(zeros as u32)).ok()?;
            break;
        }
        at += zeros;
        let value = bits.value(size);
        if at > part.last {
            return None;
        }
        *component.nonzero.get_mut(block)? |= 1 << at;
        if let Some(slot) = kept_at(at, shape) {
            *component.coefficients.get_mut(block * kept + slot)? = (value << part.low) as i16;
        }
        at += 1;
    }
    Some(())
}

/// Reads one more bit of a block's coefficients (T.81 G.1.2.3).
fn refine_part(
    component: &mut Component,
    (x, y): (usize, usize),
    (ac, part): (&Huffman, Part),
    run: &mut u32,
    bits: &mut Bits<'_>,
) -> Option<()> {
    let shape = (component.wide, component.high);
    let block = y * component.blocks.0 + x;
    let kept = shape.0 * shape.1;
    let from = block * kept;
    let coefficients = component.coefficients.get_mut(from..from + kept)?;
    let nonzero = component.nonzero.get_mut(block)?;
    let mut at = part.first;
    if *run == 0 {
        while at <= part.last {
            let code = bits.code(ac)?;
            let (mut zeros, size) = (u32::from(code >> 4), code & 15);
            let mut value = 0i16;
            match size {
                0 if zeros < 15 => {
                    *run = (1 << zeros) + u32::try_from(bits.take(zeros)).ok()?;
                    break;
                }
                0 => {}
                1 => {
                    let bit = 1i16 << part.low;
                    value = if bits.take(1) == 1 { bit } else { -bit };
                }
                _ => return None,
            }
            // Past so many coefficients that are still zero, the ones that are not read their bit on the way.
            while at <= part.last {
                if *nonzero >> at & 1 == 1 {
                    one_more_bit(coefficients, (at, shape), part.low, bits);
                } else if zeros == 0 {
                    break;
                } else {
                    zeros -= 1;
                }
                at += 1;
            }
            if value != 0 {
                if at > part.last {
                    return None;
                }
                *nonzero |= 1 << at;
                if let Some(slot) = kept_at(at, shape) {
                    *coefficients.get_mut(slot)? = value;
                }
                at += 1;
            } else if size == 0 {
                // Sixteen zeros: the one the loop stopped at is the sixteenth.
                at += 1;
            }
        }
    }
    if *run > 0 {
        // (Nothing to look at is the rule here: `at` is 64 at most, past the last.)
        let mut left = nonzero.checked_shr(at as u32).unwrap_or(0);
        while left != 0 {
            at += left.trailing_zeros() as usize;
            if at > part.last {
                break;
            }
            one_more_bit(coefficients, (at, shape), part.low, bits);
            at += 1;
            left = nonzero.checked_shr(at as u32).unwrap_or(0);
        }
        *run -= 1;
    }
    Some(())
}

/// Reads one more bit of the coefficient `at` of a block, which is not zero, whether it is kept or not.
#[inline]
fn one_more_bit(
    coefficients: &mut [i16],
    (at, shape): (usize, (usize, usize)),
    low: u32,
    bits: &mut Bits<'_>,
) {
    if bits.take(1) == 1
        && let Some(slot) = kept_at(at, shape)
        && let Some(value) = coefficients.get_mut(slot)
    {
        let bit = 1i16 << low;
        *value = value.saturating_add(if *value < 0 { -bit } else { bit });
    }
}

/// Draws a progressive picture's component from its coefficients, all of them read.
fn draw_coefficients(component: &mut Component) -> Option<()> {
    let steps = component.steps?;
    let (wide, high) = (component.wide, component.high);
    let mut scale = [0f32; 64];
    for (step, place) in steps.iter().zip(ZIGZAG) {
        *scale.get_mut(usize::from(place))? = f32::from(*step);
    }
    let coefficients = std::mem::take(&mut component.coefficients);
    let blocks = coefficients.chunks_exact(wide * high);
    for (block, values) in blocks.enumerate() {
        let mut kept = [0f32; 64];
        for ((out, scale), values) in kept
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(scale.as_chunks::<8>().0)
            .zip(values.chunks_exact(wide))
        {
            for ((out, scale), value) in out.iter_mut().zip(scale).zip(values) {
                *out = f32::from(*value) * scale;
            }
        }
        component.draw(
            (block % component.blocks.0, block / component.blocks.0),
            &kept,
        )?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{MOST_WALKED, Picture, read};

    /// The pictures of `tests/data/jpeg` (97 x 61), made with Pillow from a formula.
    const PICTURES: [&str; 8] = [
        "ycc444",
        "ycc422",
        "ycc420_restart",
        "progressive420",
        "progressive444",
        "one",
        "one_progressive",
        "rgb",
    ];

    fn file(name: &str) -> PathBuf {
        let name = format!("{name}.jpg");
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/jpeg")
            .join(name)
    }

    /// M6.1045: a JPEG of each kind read at a half, a quarter and an eighth is the averages of what the other reader
    /// gives whole.
    #[test]
    fn a_jpeg_read_smaller_is_the_averages_of_the_whole_one() {
        for name in PICTURES {
            let path = file(name);
            let whole = crate::load_image(&path).unwrap();
            let (width, height) = (whole.width as usize, whole.height as usize);
            assert_eq!((width, height), (97, 61));
            let bytes = std::fs::read(&path).unwrap();
            for step in [2, 4, 8] {
                let read = read(&bytes, step).unwrap_or_else(|| panic!("{name} at 1/{step}"));
                let size = ((width + step / 2) / step, (height + step / 2) / step);
                assert_eq!((read.width, read.height), size, "{name} at 1/{step}");
                assert_eq!(read.channels, if name.starts_with("one") { 1 } else { 3 });
                let mut sum = 0f64;
                let mut count = 0f64;
                for y in 0..height / step {
                    for x in 0..width / step {
                        for channel in 0..3 {
                            let mut average = 0f64;
                            for row in y * step..(y + 1) * step {
                                for column in x * step..(x + 1) * step {
                                    let at = (row * width + column) * 4 + channel;
                                    average += f64::from(whole.rgba[at]);
                                }
                            }
                            average /= (step * step) as f64;
                            let at = (y * read.width + x) * read.channels;
                            let got = read.pixels[at + channel.min(read.channels - 1)];
                            sum += (f64::from(got) - average).abs();
                            count += 1.0;
                        }
                    }
                }
                let off = sum / count;
                assert!(off < 4.0, "{name} at 1/{step}: {off:.2} levels off");
            }
        }
    }

    /// A blank progressive JPEG of one component: a bit a block for the levels, `scans` scans of the other coefficients
    /// that say in some bytes that no block has any (the first one before the levels, with `early`).
    fn blank((width, height): (usize, usize), scans: usize, early: bool) -> Vec<u8> {
        let blocks = width.div_ceil(8) * height.div_ceil(8);
        let part = |marker: u8, body: &[u8]| {
            let length = (body.len() as u16 + 2).to_be_bytes();
            [&[0xff, marker], &length[..], body].concat()
        };
        let table = |class: u8, value: u8| {
            let mut counts = [0u8; 16];
            counts[0] = 1;
            part(0xc4, &[&[class], &counts[..], &[value]].concat())
        };
        let size = [height, width].map(|side| (side as u16).to_be_bytes());
        let frame = [&[8], size.as_flattened(), &[1, 1, 0x11, 0]].concat();
        let levels = [part(0xda, &[1, 1, 0, 0, 0, 0]), vec![0; blocks.div_ceil(8)]];
        // The code 0 and fourteen more bits: a run of 2^14 blocks and so many more.
        let mut data = vec![0u8; (blocks.div_ceil(1 << 14) * 15).div_ceil(8)];
        data.push(0);
        let other = [part(0xda, &[1, 1, 0, 1, 63, 0]), data].concat();
        let mut file = [
            vec![0xff, 0xd8],
            part(0xdb, &[&[0], &[1; 64][..]].concat()),
            part(0xc2, &frame),
            table(0x00, 0x00),
            table(0x10, 0xe0),
        ]
        .concat();
        if early {
            file.extend(&other);
        }
        file.extend(levels.concat());
        for _ in usize::from(early)..scans {
            file.extend(&other);
        }
        file.extend([0xff, 0xd9]);
        file
    }

    /// M6.1078: a file that says more than it can hold is refused before anything is made for it.
    #[test]
    fn a_jpeg_larger_than_its_file_is_refused_at_once() {
        // 37,500 blocks: 4,688 bytes of levels.
        let honest = blank((2_000, 1_200), 3, false);
        let given = read(&honest, 8).unwrap();
        assert_eq!((given.width, given.height), (250, 150));
        assert!(given.pixels.iter().all(|value| *value == 128));
        // The same one with a side that asks for forty times as much.
        let frame = honest.windows(2).position(|two| two == [0xff, 0xc2]);
        let mut lying = honest.clone();
        let sides = frame.unwrap() + 5;
        lying[sides..sides + 4].copy_from_slice(&[0xff, 0xff, 0x07, 0xd0]);
        let body = lying[frame.unwrap() + 4..].to_vec();
        let mut picture = Picture::default();
        let length = lying.len();
        assert!(picture.frame(&body, true, 8, length).is_none());
        assert!(picture.components.is_empty(), "nothing is made for it");
        assert!(read(&lying, 8).is_none());
    }

    /// M6.1078: scans that cost nothing in the file are not walked through without an end, and the levels come first.
    #[test]
    fn a_jpeg_s_scans_have_their_order_and_their_bound() {
        assert!(read(&blank((640, 400), 120, false), 8).is_some());
        assert!(read(&blank((640, 400), 3, true), 8).is_none());
        let file = blank((640, 400), 3, false);
        let scan = file.windows(2).position(|two| two == [0xff, 0xda]).unwrap();
        let frame = file.windows(2).position(|two| two == [0xff, 0xc2]).unwrap();
        for (walked, taken) in [(MOST_WALKED - 4_000, true), (MOST_WALKED - 3_999, false)] {
            let mut picture = Picture {
                walked,
                ..Picture::default()
            };
            picture.quantizers(&[&[0], &[1; 64][..]].concat()).unwrap();
            let table = [&[0u8, 1][..], &[0; 16]].concat();
            picture.huffman_tables(&table).unwrap();
            let body = &file[frame + 4..];
            picture.frame(body, true, 8, file.len()).unwrap();
            let read = picture.scan(&file, scan + 10, &file[scan + 4..scan + 10]);
            assert_eq!(read.is_some(), taken, "after {walked} blocks");
        }
    }

    /// M6.1078: a frame header that comes after the data, or a second one, is not believed when it asks for gigabytes: the
    /// reader of whole pictures made room for them.
    #[test]
    fn a_jpeg_is_refused_for_any_frame_header_in_it() {
        let path = std::path::Path::new("photo.jpg");
        let file = blank((640, 400), 3, false);
        let frame = file.windows(2).position(|two| two == [0xff, 0xc2]).unwrap();
        // (The marker, the length of 11 bytes, the precision, the sides, the one component.)
        let (before, header) = file.split_at(frame);
        let (header, after) = header.split_at(13);
        let with_sides = |sides: [u8; 4]| [&header[..5], &sides, &header[9..]].concat();
        for (sides, taken) in [([0xff; 4], false), ([0x28, 0, 0x28, 0], true)] {
            let other = with_sides(sides);
            for file in [
                [before, after, &other].concat(),
                [&file[..], &other].concat(),
                [before, &other, header, after].concat(),
            ] {
                let answer = crate::refuse_a_lying_jpeg(path, &file);
                assert_eq!(answer.is_ok(), taken, "{sides:?}");
            }
        }
        for name in PICTURES {
            let bytes = std::fs::read(super::tests::file(name)).unwrap();
            assert!(crate::refuse_a_lying_jpeg(path, &bytes).is_ok(), "{name}");
        }
    }

    /// M6.1045: a file cut short or damaged anywhere is an answer, not a crash; a sequential one cut short in its data is
    /// left to the other reader.
    #[test]
    fn a_damaged_jpeg_is_no_crash() {
        for name in PICTURES {
            let bytes = std::fs::read(file(name)).unwrap();
            for length in 0..bytes.len() - 2 {
                let read = read(&bytes[..length], 8);
                assert!(
                    name.contains("progressive") || read.is_none(),
                    "{name} cut to {length} bytes"
                );
            }
            for at in 0..bytes.len() {
                for value in [0, 0x7f, 0xff, bytes[at] ^ 0x11] {
                    let mut damaged = bytes.clone();
                    damaged[at] = value;
                    let _ = read(&damaged, 4);
                }
            }
        }
    }
}
