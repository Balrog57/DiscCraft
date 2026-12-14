/// MSB-first bit writer with MPEG-2 start-code alignment.
///
/// MPEG-2 has no emulation prevention bytes (that is H.264): the syntax itself avoids start-code emulation.
pub(crate) struct BitWriter {
    output: Vec<u8>,
    /// The last bits written, the newest lowest; the lowest `waiting` of them are not in `output` yet.
    bits: u64,
    /// Fewer than 32 between two calls.
    waiting: u32,
}

impl BitWriter {
    /// Create an empty bit writer.
    pub(crate) fn new() -> Self {
        Self {
            output: Vec::new(),
            bits: 0,
            waiting: 0,
        }
    }

    /// Write one bit.
    pub(crate) fn write_bit(&mut self, bit: bool) {
        self.write_bits(u32::from(bit), 1);
    }

    /// Write the lowest `len` bits (at most 32) of `value`, most significant bit first.
    #[inline]
    pub(crate) fn write_bits(&mut self, value: u32, len: u8) {
        let len = u32::from(len).min(32);
        self.bits = (self.bits << len) | (u64::from(value) & ((1u64 << len) - 1));
        self.waiting += len;
        if self.waiting >= 32 {
            self.waiting -= 32;
            // The oldest 32 bits that wait; `as` leaves out the ones written before them.
            let word = (self.bits >> self.waiting) as u32;
            self.output.extend_from_slice(&word.to_be_bytes());
        }
    }

    /// Stuff zero bits until the next byte boundary.
    pub(crate) fn align_zero(&mut self) {
        let partial = self.waiting % 8;
        if partial != 0 {
            self.bits <<= 8 - partial;
            self.waiting += 8 - partial;
        }
        while self.waiting >= 8 {
            self.waiting -= 8;
            self.output.push((self.bits >> self.waiting) as u8);
        }
    }

    /// Align to a byte boundary and write a raw MPEG-2 start code.
    pub(crate) fn write_start_code(&mut self, code: u8) {
        self.align_zero();
        self.output.extend_from_slice(&[0, 0, 1, code]);
    }

    /// Flush any partial byte and return the encoded bytes.
    pub(crate) fn finish(mut self) -> Vec<u8> {
        self.align_zero();
        self.output
    }
}

#[cfg(test)]
mod tests {
    use super::BitWriter;

    #[test]
    fn writes_msb_first() {
        let mut writer = BitWriter::new();
        writer.write_bits(0b101, 3);
        writer.write_bit(true);
        writer.write_bits(0b10, 2);
        let bytes = writer.finish();
        assert_eq!(bytes, vec![0b10111000]);
    }

    #[test]
    fn aligns_before_start_code() {
        let mut writer = BitWriter::new();
        writer.write_bits(1, 1);
        writer.align_zero();
        writer.write_start_code(0xB3);
        let bytes = writer.finish();
        assert_eq!(bytes, vec![0x80, 0x00, 0x00, 0x01, 0xB3]);
    }

    #[test]
    fn start_code_after_partial_byte() {
        let mut writer = BitWriter::new();
        writer.write_bits(0b11, 2);
        writer.write_start_code(0x00);
        let bytes = writer.finish();
        assert_eq!(bytes, vec![0b11000000, 0x00, 0x00, 0x01, 0x00]);
    }

    #[test]
    fn no_emulation_prevention() {
        let mut writer = BitWriter::new();
        writer.write_bits(0, 8);
        writer.write_bits(0, 8);
        writer.write_bits(1, 8);
        let bytes = writer.finish();
        assert_eq!(bytes, vec![0x00, 0x00, 0x01]);
    }
    /// M6.920: the bits go out in words; the bytes are those of one bit after another, whatever the lengths written
    /// and wherever the stream is aligned in between.
    #[test]
    fn words_are_the_bits_one_after_another() {
        let mut writer = BitWriter::new();
        let mut bits: Vec<bool> = Vec::new();
        let mut state = 1u32;
        for step in 0..4000 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let (value, len) = (state.rotate_left(7), (state >> 24) % 33);
            writer.write_bits(value, len as u8);
            bits.extend((0..len).rev().map(|at| (value >> at) & 1 != 0));
            if step % 97 == 0 {
                writer.write_start_code(step as u8);
                bits.resize(bits.len().next_multiple_of(8), false);
                let code = [0, 0, 1, step as u8];
                bits.extend((0..32).map(|at| code[at / 8] >> (7 - at % 8) & 1 != 0));
            }
        }
        bits.resize(bits.len().next_multiple_of(8), false);
        let plain: Vec<u8> = bits
            .chunks(8)
            .map(|byte| byte.iter().fold(0, |all, bit| all << 1 | u8::from(*bit)))
            .collect();
        assert_eq!(writer.finish(), plain);
    }
}
