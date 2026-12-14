//! Sound coded a sample or a small block at a time, as cameras, voice recorders and programs of the 1990s and 2000s
//! kept it (M6.825): G.711 µ-law and A-law, IMA ADPCM as WAV and AVI files have it and as QuickTime has it, Microsoft
//! ADPCM; and the PCM of an Apple CAF file. From Rec. ITU-T G.711 (11/88), tables 1a to 2b; the IMA Digital Audio
//! Focus and Technical Working Groups' "Recommended Practices for Enhancing Digital Audio Compatibility in Multimedia
//! Systems", revision 3.00 (1992), its ADPCM and its step tables; Microsoft's "New Multimedia Data Types and Data
//! Techniques", revision 3.0 (1994), for the blocks of both ADPCMs in a WAVE file; and the QuickTime File Format
//! specification, "Sound Sample Descriptions", for `ima4`'s packets.
//!
//! Every block of them can be decoded by itself, so any part of a sound is read without what is before it. Only
//! `ima4` gives the start of a packet in fewer bits than it goes on with: [`Coding::QuickTimeIma`].

use std::ops::RangeInclusive;

/// IMA ADPCM's step sizes.
const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
/// How a code's size moves the step.
const STEP_MOVES: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
/// Microsoft ADPCM: how a code changes the step (in 256ths).
const ADAPTION: [i32; 16] = [
    230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230,
];
/// Microsoft ADPCM's predictors (in 256ths of the two samples before) that every file has.
const MS_PREDICTORS: [(i32, i32); 7] = [
    (256, 0),
    (512, -256),
    (0, 0),
    (192, 64),
    (240, 0),
    (460, -208),
    (392, -232),
];
/// The bytes of one channel in an `ima4` packet, and the samples they give.
const IMA4_BYTES: usize = 34;
const IMA4_FRAMES: usize = 64;
/// The most bytes in a block of a WAVE file's ADPCM.
const MOST_BLOCK: usize = 1 << 16;
/// The channels these codings are read with.
const CHANNELS: RangeInclusive<usize> = 1..=8;

/// How a sound's samples are coded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Coding {
    MuLaw,
    ALaw,
    /// IMA ADPCM in a WAVE file's blocks.
    Ima,
    /// QuickTime's `ima4`: a packet of 64 samples for each channel. Its first two bytes are the state it starts from,
    /// with the sample in 9 bits: the packet before ends on that sample in all its 16 bits, which are taken from there.
    QuickTimeIma,
    /// Microsoft ADPCM, with its predictors.
    Microsoft(Vec<(i32, i32)>),
    Pcm(Pcm),
}

/// Plain samples: how many bytes each has, and what they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pcm {
    pub(crate) bytes: usize,
    pub(crate) is_big_endian: bool,
    pub(crate) is_float: bool,
    /// A WAV file's 8-bit samples: 128 is silence.
    pub(crate) is_unsigned: bool,
}

/// A coded sound's format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Format {
    pub(crate) coding: Coding,
    pub(crate) channels: usize,
    pub(crate) rate: u32,
    /// The bytes of a block, and the samples a channel has in it.
    pub(crate) block: usize,
    pub(crate) block_frames: usize,
}

/// Where a channel's `ima4` packet leaves off: its last sample, and the place of its step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct ImaState {
    pub(crate) sample: i16,
    pub(crate) step: u8,
}

impl Format {
    /// A format whose block is a sample of each channel: G.711 or PCM. `None` for one not read here.
    pub(crate) fn plain(coding: Coding, channels: usize, rate: u32) -> Option<Self> {
        let sample = match &coding {
            Coding::MuLaw | Coding::ALaw => 1,
            Coding::Pcm(pcm) => match (pcm.bytes, pcm.is_float) {
                (1..=4, false) | (4 | 8, true) => pcm.bytes,
                _ => return None,
            },
            _ => return None,
        };
        (CHANNELS.contains(&channels) && rate > 0).then_some(Self {
            coding,
            channels,
            rate,
            block: sample * channels,
            block_frames: 1,
        })
    }

    /// QuickTime's `ima4`.
    pub(crate) fn quicktime_ima(channels: usize, rate: u32) -> Option<Self> {
        (CHANNELS.contains(&channels) && rate > 0).then_some(Self {
            coding: Coding::QuickTimeIma,
            channels,
            rate,
            block: IMA4_BYTES * channels,
            block_frames: IMA4_FRAMES,
        })
    }

    /// The format a WAVEFORMATEX (a WAV file's `fmt ` chunk, an AVI sound stream's `strf`, a Matroska `A_MS/ACM`
    /// track's private data) describes, when it is one read here: not PCM, which the media reader plays.
    pub(crate) fn of_wave(header: &[u8]) -> Option<Self> {
        let word = |at: usize| {
            header
                .get(at..at + 2)
                .and_then(|bytes| <[u8; 2]>::try_from(bytes).ok())
                .map(u16::from_le_bytes)
        };
        let channels = usize::from(word(2)?);
        let rate = header
            .get(4..8)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            .map(u32::from_le_bytes)?;
        if !CHANNELS.contains(&channels) || rate == 0 {
            return None;
        }
        let block = usize::from(word(12)?);
        // WAVE_FORMAT_EXTENSIBLE: the tag is the start of its sub-format.
        let tag = match word(0)? {
            0xFFFE => word(24)?,
            tag => tag,
        };
        match tag {
            7 => Self::plain(Coding::MuLaw, channels, rate),
            6 => Self::plain(Coding::ALaw, channels, rate),
            0x11 => {
                // A sample and a step for each channel, then eight codes of each channel in turn.
                let codes = block.checked_sub(4 * channels)?;
                let held = 1 + codes / (4 * channels) * 8;
                Some(Self {
                    coding: Coding::Ima,
                    channels,
                    rate,
                    block,
                    block_frames: stated_frames(word(18), held),
                })
            }
            2 if channels <= 2 => {
                let codes = block.checked_sub(7 * channels)?;
                let held = 2 + codes * 2 / channels;
                let count = usize::from(word(20).unwrap_or(0)).min(256);
                let mut predictors = Vec::with_capacity(count);
                for number in 0..count {
                    let (Some(near), Some(far)) = (word(22 + number * 4), word(24 + number * 4))
                    else {
                        break;
                    };
                    predictors.push((i32::from(near as i16), i32::from(far as i16)));
                }
                if predictors.is_empty() {
                    predictors = MS_PREDICTORS.to_vec();
                }
                Some(Self {
                    coding: Coding::Microsoft(predictors),
                    channels,
                    rate,
                    block,
                    block_frames: stated_frames(word(18), held),
                })
            }
            _ => None,
        }
        .filter(|format| format.block > 0 && format.block <= MOST_BLOCK)
    }

    /// The PCM a WAVEFORMATEX describes (M6.961): for a container the media reader does not open. A sample has its bits at
    /// the top of its bytes, so a size that is not whole bytes needs no care.
    pub(crate) fn of_wave_pcm(header: &[u8]) -> Option<Self> {
        let word = |at: usize| {
            let bytes = header.get(at..at + 2)?.first_chunk::<2>()?;
            Some(u16::from_le_bytes(*bytes))
        };
        let rate = u32::from_le_bytes(*header.get(4..8)?.first_chunk::<4>()?);
        let is_float = match word(0)? {
            0xFFFE => word(24)?,
            tag => tag,
        };
        let is_float = match is_float {
            1 => false,
            3 => true,
            _ => return None,
        };
        let channels = usize::from(word(2)?);
        let bytes = usize::from(word(12)?).checked_div(channels)?;
        let pcm = Pcm {
            bytes,
            is_big_endian: false,
            is_float,
            is_unsigned: bytes == 1,
        };
        (bytes * channels == usize::from(word(12)?))
            .then(|| Self::plain(Coding::Pcm(pcm), channels, rate))
            .flatten()
    }

    /// What it is called.
    pub(crate) fn name(&self) -> &'static str {
        match self.coding {
            Coding::MuLaw => "G.711 µ-law",
            Coding::ALaw => "G.711 A-law",
            Coding::Ima | Coding::QuickTimeIma => "IMA ADPCM",
            Coding::Microsoft(_) => "Microsoft ADPCM",
            Coding::Pcm(_) => "PCM",
        }
    }

    /// The bits a sample is kept in, when it is that many: for PCM.
    pub(crate) fn bits(&self) -> Option<u32> {
        match self.coding {
            Coding::Pcm(pcm) => u32::try_from(pcm.bytes * 8).ok(),
            _ => None,
        }
    }

    /// How many samples a channel has in `bytes` bytes: those of the last block too, when it is cut short.
    pub(crate) fn frames_in(&self, bytes: u64) -> u64 {
        let block = self.block as u64;
        if block == 0 {
            return 0;
        }
        let rest = usize::try_from(bytes % block).unwrap_or(0);
        (bytes / block)
            .saturating_mul(self.block_frames as u64)
            .saturating_add(self.frames_in_part(rest) as u64)
    }

    /// The samples a channel has in the first `bytes` bytes of a block.
    fn frames_in_part(&self, bytes: usize) -> usize {
        let channels = self.channels.max(1);
        let frames = match &self.coding {
            Coding::Ima => bytes
                .checked_sub(4 * channels)
                .map_or(0, |codes| 1 + codes / (4 * channels) * 8),
            Coding::Microsoft(_) => bytes
                .checked_sub(7 * channels)
                .map_or(0, |codes| 2 + codes * 2 / channels),
            _ => usize::from(bytes >= self.block) * self.block_frames,
        };
        frames.min(self.block_frames)
    }

    /// Decodes `bytes` (blocks, the last one perhaps cut short) and adds each channel's samples to `out`. `states` is
    /// where the `ima4` packets before leave off, a channel each, and afterwards where these do; the other codings need
    /// none.
    pub(crate) fn decode(&self, bytes: &[u8], states: &mut [ImaState], out: &mut [Vec<f32>]) {
        if self.block == 0 || self.channels == 0 {
            return;
        }
        for block in bytes.chunks(self.block) {
            let frames = self.frames_in_part(block.len());
            if frames == 0 {
                return;
            }
            match &self.coding {
                Coding::MuLaw => each(block, out, 1, |sample| mu_law(sample.first().copied())),
                Coding::ALaw => each(block, out, 1, |sample| a_law(sample.first().copied())),
                Coding::Pcm(pcm) => each(block, out, pcm.bytes, |sample| pcm_sample(sample, *pcm)),
                Coding::Ima => self.ima_block(block, frames, out),
                Coding::Microsoft(predictors) => {
                    self.microsoft_block(block, frames, predictors, out)
                }
                Coding::QuickTimeIma => {
                    for ((packet, state), out) in block
                        .chunks(IMA4_BYTES)
                        .zip(states.iter_mut())
                        .zip(out.iter_mut())
                    {
                        quicktime_packet(packet, state, |sample| out.push(sample));
                    }
                }
            }
        }
    }

    /// Follows `ima4` packets without keeping their samples: `states` goes from before them to after them.
    pub(crate) fn follow(&self, bytes: &[u8], states: &mut [ImaState]) {
        for block in bytes.chunks_exact(self.block.max(1)) {
            for (packet, state) in block.chunks(IMA4_BYTES).zip(states.iter_mut()) {
                quicktime_packet(packet, state, |_| {});
            }
        }
    }

    fn ima_block(&self, block: &[u8], frames: usize, out: &mut [Vec<f32>]) {
        let turn = 4 * self.channels;
        for (channel, out) in out.iter_mut().enumerate().take(self.channels) {
            let Some(&[low, high, step, _]) = block.get(channel * 4..channel * 4 + 4) else {
                return;
            };
            let mut sample = i32::from(i16::from_le_bytes([low, high]));
            let mut place = i32::from(step).min(STEPS.len() as i32 - 1);
            out.push(as_float(sample));
            let codes = block
                .get(turn..)
                .unwrap_or_default()
                .chunks(turn)
                .filter_map(|codes| codes.get(channel * 4..channel * 4 + 4))
                .flatten()
                .flat_map(|byte| [byte & 15, byte >> 4]);
            for code in codes.take(frames - 1) {
                sample = ima_next(sample, &mut place, code);
                out.push(as_float(sample));
            }
        }
    }

    fn microsoft_block(
        &self,
        block: &[u8],
        frames: usize,
        predictors: &[(i32, i32)],
        out: &mut [Vec<f32>],
    ) {
        let channels = self.channels;
        let word = |at: usize| {
            block
                .get(at..at + 2)
                .and_then(|bytes| <[u8; 2]>::try_from(bytes).ok())
                .map_or(0, |bytes| i32::from(i16::from_le_bytes(bytes)))
        };
        for (channel, out) in out.iter_mut().enumerate().take(channels) {
            let number = block.get(channel).copied().map_or(0, usize::from);
            let (near, far) = predictors.get(number).copied().unwrap_or((0, 0));
            let mut step = word(channels + channel * 2);
            let mut last = word(3 * channels + channel * 2);
            let mut before = word(5 * channels + channel * 2);
            out.push(as_float(before));
            out.push(as_float(last));
            let codes = block
                .get(7 * channels..)
                .unwrap_or_default()
                .iter()
                .flat_map(|byte| [byte >> 4, byte & 15])
                .skip(channel)
                .step_by(channels);
            for code in codes.take(frames - 2) {
                let signed = i32::from(code) - i32::from(code >> 3) * 16;
                let expected = (last
                    .saturating_mul(near)
                    .saturating_add(before.saturating_mul(far)))
                    / 256;
                let sample = signed
                    .saturating_mul(step)
                    .saturating_add(expected)
                    .clamp(i32::from(i16::MIN), i32::from(i16::MAX));
                let adaption = ADAPTION.get(usize::from(code)).copied().unwrap_or(230);
                step = (step.saturating_mul(adaption) / 256).max(16);
                (before, last) = (last, sample);
                out.push(as_float(sample));
            }
        }
    }
}

/// The samples a block's header says it has, when that is fewer than it has room for (`held`).
fn stated_frames(stated: Option<u16>, held: usize) -> usize {
    match stated.map(usize::from) {
        Some(stated) if stated > 2 => stated.min(held),
        _ => held,
    }
}

/// Adds each sample (`bytes` bytes) of `block`, one of each channel in turn, to its channel.
fn each(block: &[u8], out: &mut [Vec<f32>], bytes: usize, sample: impl Fn(&[u8]) -> f32) {
    for (coded, out) in block.chunks_exact(bytes.max(1)).zip(out) {
        out.push(sample(coded));
    }
}

fn as_float(sample: i32) -> f32 {
    sample as f32 / 32768.0
}

/// G.711's µ-law: 14 bits of sound, here in the upper ones of 16.
fn mu_law(code: Option<u8>) -> f32 {
    let code = !code.unwrap_or(0xFF);
    let size = (((i32::from(code & 15) << 3) + 0x84) << ((code >> 4) & 7)) - 0x84;
    as_float(if code & 0x80 == 0 { size } else { -size })
}

/// G.711's A-law: 13 bits of sound, here in the upper ones of 16.
fn a_law(code: Option<u8>) -> f32 {
    let code = code.unwrap_or(0xD5) ^ 0x55;
    let part = (i32::from(code & 15) << 4) + 8;
    let size = match (code >> 4) & 7 {
        0 => part,
        segment => (part + 0x100) << (segment - 1),
    };
    as_float(if code & 0x80 == 0 { -size } else { size })
}

fn pcm_sample(sample: &[u8], pcm: Pcm) -> f32 {
    // The most significant byte first, in the upper bytes of 8.
    let mut bytes = [0u8; 8];
    if pcm.is_big_endian {
        for (to, from) in bytes.iter_mut().zip(sample) {
            *to = *from;
        }
    } else {
        for (to, from) in bytes.iter_mut().zip(sample.iter().rev()) {
            *to = *from;
        }
    }
    if pcm.is_unsigned
        && let Some(top) = bytes.first_mut()
    {
        *top ^= 0x80;
    }
    let [a, b, c, d, ..] = bytes;
    let value = match (pcm.is_float, pcm.bytes) {
        (true, 8) => f64::from_be_bytes(bytes) as f32,
        (true, _) => f32::from_be_bytes([a, b, c, d]),
        (false, _) => (f64::from(i32::from_be_bytes([a, b, c, d])) / 2_147_483_648.0) as f32,
    };
    if value.is_finite() { value } else { 0.0 }
}

/// The sample after `sample` of IMA ADPCM, and the next step's place.
fn ima_next(sample: i32, place: &mut i32, code: u8) -> i32 {
    let step = usize::try_from(*place)
        .ok()
        .and_then(|place| STEPS.get(place))
        .copied()
        .unwrap_or(7);
    let mut change = step >> 3;
    for (bit, part) in [(4, step), (2, step >> 1), (1, step >> 2)] {
        if code & bit != 0 {
            change += part;
        }
    }
    let moved = STEP_MOVES.get(usize::from(code & 7)).copied().unwrap_or(0);
    *place = (*place + moved).clamp(0, STEPS.len() as i32 - 1);
    let next = if code & 8 == 0 {
        sample + change
    } else {
        sample - change
    };
    next.clamp(i32::from(i16::MIN), i32::from(i16::MAX))
}

/// One channel's `ima4` packet, from `state` (where the packet before left off) to where this one does.
fn quicktime_packet(packet: &[u8], state: &mut ImaState, mut sample: impl FnMut(f32)) {
    let Some((&[high, low], codes)) = packet.split_first_chunk::<2>() else {
        return;
    };
    let start = i16::from_be_bytes([high, low & 0x80]);
    let step = (low & 0x7F).min(STEPS.len() as u8 - 1);
    // The same sample in fewer bits: the packet before has all of them.
    let goes_on = state.step == step && state.sample & !0x7F == start;
    let mut value = i32::from(if goes_on { state.sample } else { start });
    let mut place = i32::from(step);
    for code in codes.iter().flat_map(|byte| [byte & 15, byte >> 4]) {
        value = ima_next(value, &mut place, code);
        sample(as_float(value));
    }
    *state = ImaState {
        sample: i16::try_from(value).unwrap_or(start),
        step: u8::try_from(place).unwrap_or(step),
    };
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

    use super::{Coding, Format, ImaState, Pcm, a_law, mu_law, pcm_sample};

    /// G.711, tables 1a to 2b: the ends of the scale, and silence.
    #[test]
    fn g_711s_scale_is_the_tables() {
        let sixteen = |value: f32| (value * 32768.0).round() as i32;
        assert_eq!(sixteen(mu_law(Some(0x80))), 32124);
        assert_eq!(sixteen(mu_law(Some(0x00))), -32124);
        assert_eq!(sixteen(mu_law(Some(0xFF))), 0);
        assert_eq!(sixteen(a_law(Some(0xAA))), 32256);
        assert_eq!(sixteen(a_law(Some(0x2A))), -32256);
        assert_eq!(sixteen(a_law(Some(0xD5))), 8);
    }

    #[test]
    fn pcm_is_read_both_ways_round() {
        let pcm = |bytes, is_big_endian, is_float| Pcm {
            bytes,
            is_big_endian,
            is_float,
            is_unsigned: false,
        };
        assert_eq!(pcm_sample(&[0xC0, 0x00], pcm(2, true, false)), -0.5);
        assert_eq!(pcm_sample(&[0x00, 0x00, 0x40], pcm(3, false, false)), 0.5);
        assert_eq!(pcm_sample(&0.25f32.to_be_bytes(), pcm(4, true, true)), 0.25);
        assert_eq!(
            pcm_sample(&0.25f64.to_le_bytes(), pcm(8, false, true)),
            0.25
        );
        assert_eq!(pcm_sample(&f32::NAN.to_be_bytes(), pcm(4, true, true)), 0.0);
    }

    fn wave(tag: u16, channels: u16, block: u16, extra: &[u16]) -> Vec<u8> {
        let mut header = Vec::new();
        for value in [
            tag,
            channels,
            8000,
            0,
            0,
            0,
            block,
            4,
            extra.len() as u16 * 2,
        ] {
            header.extend(value.to_le_bytes());
        }
        header.extend(extra.iter().flat_map(|value| value.to_le_bytes()));
        header
    }

    /// Any header and any bytes decode to as many samples as [`Format::frames_in`] says, without a panic.
    #[test]
    fn hostile_blocks_are_read_safely() {
        let mut noise = 1u32;
        let bytes: Vec<u8> = (0..4_999)
            .map(|_| {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (noise >> 24) as u8
            })
            .collect();
        let mut read = 0;
        for tag in [2u16, 6, 7, 0x11] {
            for channels in 0..10u16 {
                for block in [0u16, 1, 7, 8, 36, 256, 1024, u16::MAX] {
                    for extra in [&[][..], &[505, 1, 0x8000, 0x8000], &[1, 900], &[u16::MAX]] {
                        let Some(format) = Format::of_wave(&wave(tag, channels, block, extra))
                        else {
                            continue;
                        };
                        let mut out = vec![Vec::new(); format.channels];
                        format.decode(&bytes, &mut [], &mut out);
                        let frames = format.frames_in(bytes.len() as u64);
                        assert!(
                            out.iter().all(|channel| channel.len() as u64 == frames),
                            "{format:?}"
                        );
                        read += 1;
                    }
                }
            }
        }
        assert!(read > 100, "{read}");
        let format = Format::quicktime_ima(2, 8000).unwrap();
        let (mut out, mut states) = (vec![Vec::new(); 2], [ImaState::default(); 2]);
        format.decode(&bytes, &mut states, &mut out);
        assert_eq!(out[0].len() as u64, format.frames_in(bytes.len() as u64));
        assert_eq!(Format::of_wave(&[7, 0, 1]), None);
        assert_eq!(Format::plain(Coding::Ima, 1, 8000), None);
    }
}
