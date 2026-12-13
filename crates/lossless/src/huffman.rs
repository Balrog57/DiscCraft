//! The Huffman codes HuffYUV and UT Video share: a code length for each of the 256 values, the codes made from the
//! lengths, and bits read from 32-bit little-endian words, the highest bit first.

use crate::Error;

/// How many bits the quick table looks at.
const QUICK_BITS: u32 = 12;

/// The codes of one kind of sample.
pub(crate) struct Codes {
    /// By the next [`QUICK_BITS`] bits: a value and its code's length (0: a longer code, or none).
    quick: Vec<(u8, u8)>,
    /// By code length, the longest first: the length, the first code of it, and where its values are in `values` and
    /// how many they are.
    lengths: Vec<(u32, u32, usize, usize)>,
    /// The values by code, the longest codes first.
    values: Vec<u8>,
}

impl Codes {
    /// The codes of `lengths` (`(value, length)`, values that do not come left out, in the order in which values of one
    /// length take their codes). The longest codes are the lowest numbers: they start at 0, and each shorter length
    /// goes on from half of where the longer one stopped, so that the shortest code is all ones.
    ///
    /// # Errors
    ///
    /// When the lengths make no code (a length over 31 bits, too many codes, or half a code left over).
    pub(crate) fn new(lengths: &[(u8, u8)]) -> Result<Self, Error> {
        const BAD: Error = Error::Corrupt("a Huffman table that makes no code");
        let mut codes = Self {
            quick: vec![(0, 0); 1 << QUICK_BITS],
            lengths: Vec::new(),
            values: Vec::new(),
        };
        let longest = lengths.iter().map(|(_, length)| *length).max();
        let longest = longest.filter(|length| *length < 32).ok_or(BAD)?;
        let mut code = 0_u32;
        for length in (1..=longest).rev() {
            let (first, from) = (code, codes.values.len());
            for (value, _) in lengths.iter().filter(|(_, of)| *of == length) {
                if u64::from(code) >= 1_u64 << length {
                    return Err(BAD);
                }
                let bits = u32::from(length);
                if bits <= QUICK_BITS {
                    let spread = 1_usize << (QUICK_BITS - bits);
                    let at = code as usize * spread;
                    for entry in codes.quick.iter_mut().skip(at).take(spread) {
                        *entry = (*value, length);
                    }
                }
                codes.values.push(*value);
                code += 1;
            }
            let count = codes.values.len() - from;
            if count > 0 {
                codes.lengths.push((u32::from(length), first, from, count));
            }
            if !code.is_multiple_of(2) && length > 1 {
                return Err(BAD);
            }
            code /= 2;
        }
        Ok(codes)
    }
}

/// What the next [`QUICK_BITS`] bits hold of two values one after the other: the codes of the first kind of sample, then of
/// the second.
pub(crate) struct Pairs<'a> {
    /// The two values, and how many bits both codes have (0: more than the table looks at).
    quick: Vec<([u8; 2], u8)>,
    codes: [&'a Codes; 2],
}

impl<'a> Pairs<'a> {
    pub(crate) fn new(first: &'a Codes, second: &'a Codes) -> Self {
        let all = (1_usize << QUICK_BITS) - 1;
        let quick = first
            .quick
            .iter()
            .enumerate()
            .map(|(at, &(one, length))| {
                let rest = (at << length) & all;
                let (two, after) = second.quick.get(rest).copied().unwrap_or_default();
                let both = length + after;
                if length == 0 || after == 0 || u32::from(both) > QUICK_BITS {
                    ([0, 0], 0)
                } else {
                    ([one, two], both)
                }
            })
            .collect();
        Self {
            quick,
            codes: [first, second],
        }
    }

    /// The codes of the first kind.
    pub(crate) fn first(&self) -> &'a Codes {
        let [first, _] = self.codes;
        first
    }
}

/// Bits of a stream of 32-bit little-endian words (what does not fill a word at its end reads as if zeros followed).
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// The bits read ahead, the next one highest, and how many there are.
    held: u64,
    count: u32,
    /// How many of those are zeros past the end of the data.
    past: u32,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            held: 0,
            count: 0,
            past: 0,
        }
    }

    fn fill(&mut self) {
        while self.count <= 32 {
            let word = if let Some((word, rest)) = self.data.split_first_chunk::<4>() {
                self.data = rest;
                *word
            } else {
                let mut word = [0_u8; 4];
                for (to, from) in word.iter_mut().zip(self.data) {
                    *to = *from;
                }
                if self.data.is_empty() {
                    self.past += 32;
                }
                self.data = &[];
                word
            };
            self.held |= u64::from(u32::from_le_bytes(word)) << (32 - self.count);
            self.count += 32;
        }
    }

    /// The next value coded by `codes`.
    #[inline]
    pub(crate) fn value(&mut self, codes: &Codes) -> Result<u8, Error> {
        if self.count < 32 {
            self.fill();
        }
        let quick = usize::try_from(self.held >> (64 - QUICK_BITS)).unwrap_or(0);
        let (value, length) = match codes.quick.get(quick) {
            Some(&(value, length)) if length > 0 => (value, u32::from(length)),
            _ => self.long_value(codes)?,
        };
        self.held <<= length;
        self.count -= length;
        if self.past > self.count {
            return Err(Error::Corrupt("a frame that ends in the middle"));
        }
        Ok(value)
    }

    /// The next two values, coded by `pairs`' two kinds of codes.
    #[inline]
    pub(crate) fn two(&mut self, pairs: &Pairs<'_>) -> Result<[u8; 2], Error> {
        if self.count < 32 {
            self.fill();
        }
        let quick = usize::try_from(self.held >> (64 - QUICK_BITS)).unwrap_or(0);
        match pairs.quick.get(quick) {
            Some(&(values, length)) if length > 0 => {
                self.held <<= length;
                self.count -= u32::from(length);
                if self.past > self.count {
                    return Err(Error::Corrupt("a frame that ends in the middle"));
                }
                Ok(values)
            }
            _ => {
                let [first, second] = pairs.codes;
                Ok([self.value(first)?, self.value(second)?])
            }
        }
    }

    /// The value and length of a code longer than the quick table.
    fn long_value(&self, codes: &Codes) -> Result<(u8, u32), Error> {
        for &(length, first, from, count) in &codes.lengths {
            let code = u32::try_from(self.held >> (64 - length)).unwrap_or(u32::MAX);
            let index = code.wrapping_sub(first) as usize;
            if code >= first && index < count {
                let value = codes.values.get(from + index).copied();
                return Ok((value.unwrap_or(0), length));
            }
        }
        Err(Error::Corrupt("a code that stands for nothing"))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use super::{Bits, Codes, Pairs};

    /// `bits` ("0110...") as the words of a stream.
    fn coded(bits: &str) -> Vec<u8> {
        bits.as_bytes()
            .chunks(32)
            .flat_map(|word| {
                let value = word
                    .iter()
                    .enumerate()
                    .filter(|(_, bit)| **bit == b'1')
                    .fold(0_u32, |value, (at, _)| value | 1 << (31 - at));
                value.to_le_bytes()
            })
            .collect()
    }

    #[test]
    fn the_longest_codes_are_the_lowest_numbers() {
        // 3 bits: 000 for 9, 001 for 4; 2 bits: 01 for 7; 1 bit: 1 for 2.
        let codes = Codes::new(&[(9, 3), (4, 3), (7, 2), (2, 1)]).unwrap();
        let data = coded("000001011");
        let mut bits = Bits::new(&data);
        let values: Vec<u8> = (0..5).map(|_| bits.value(&codes).unwrap()).collect();
        assert_eq!(values, [9, 4, 7, 2, 9]);
    }

    /// Two values at a time are those read one by one, whether the quick table holds both, one or none, to the end.
    #[test]
    fn two_values_at_a_time() {
        let lengths: Vec<(u8, u8)> = (1..=15).map(|n| (n, n)).chain([(0, 15)]).collect();
        let (one, other) = (
            Codes::new(&lengths).unwrap(),
            Codes::new(&[(9, 3), (4, 3), (7, 2), (2, 1)]).unwrap(),
        );
        let mut seed = 0x2545_F491_u32;
        let data: Vec<u8> = (0..4096)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                // (More zeros than ones, for long codes.)
                seed.to_le_bytes()[0] & seed.to_le_bytes()[1]
            })
            .collect();
        let pairs = Pairs::new(&one, &other);
        let (mut single, mut double) = (Bits::new(&data), Bits::new(&data));
        let mut count = 0;
        loop {
            let want = single
                .value(&one)
                .and_then(|first| Ok([first, single.value(&other)?]));
            let got = double.two(&pairs);
            assert_eq!(got, want);
            if want.is_err() {
                break;
            }
            count += 1;
        }
        assert!(count > 4000, "{count}");
    }

    /// Codes longer than the quick table, and data that stops: an error, not zeros without end.
    #[test]
    fn long_codes_and_the_end_of_the_data() {
        let lengths: Vec<(u8, u8)> = (1..=20).map(|n| (n, n)).chain([(0, 20)]).collect();
        let codes = Codes::new(&lengths).unwrap();
        // Value 20 is the first code of 20 bits (0), value 0 the second (1), value 1 is "1".
        let data = coded(&format!("{}{}1", "0".repeat(20), "0".repeat(19) + "1"));
        let mut bits = Bits::new(&data);
        assert_eq!(bits.value(&codes), Ok(20));
        assert_eq!(bits.value(&codes), Ok(0));
        assert_eq!(bits.value(&codes), Ok(1));
        // 23 zeros are left: one more code of 20, then the end.
        assert_eq!(bits.value(&codes), Ok(20));
        assert!(bits.value(&codes).is_err());
        assert!(Bits::new(&[]).value(&codes).is_err());
    }

    #[test]
    fn lengths_that_make_no_code_are_refused() {
        for lengths in [
            &[(0, 1), (1, 1), (2, 1)][..],
            &[(0, 2), (1, 1)],
            &[(0, 32), (1, 32)],
            &[],
        ] {
            assert!(Codes::new(lengths).is_err(), "{lengths:?}");
        }
    }
}
