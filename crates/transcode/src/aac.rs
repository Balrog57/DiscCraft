//! What AAC says of its channels (ISO/IEC 13818-7 8.5, ISO/IEC 14496-3 1.6.3.5 and 4.4.1.1): the number of a layout, or
//! (M6.855) a list of its channel elements, a program config element, for layouts with no number of their own (6.0, 6.1,
//! 7.0 and 2.1, or two programmes, one a side). It stands in the codec configuration of an MP4 or Matroska track, and in
//! the frames of a stream, where it may change (M6.856): broadcasts go from stereo to 5.1 and to two programmes.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use craft_audio::Speaker;
use craft_audio::aac::{
    AdtsHeader, AudioSpecificConfig, ElementType, FRAME_LEN, ProgramConfig, SAMPLE_RATES,
};

use crate::speakers::Speakers;

/// The kind of element (the first three bits of it) a program config element is.
const PROGRAM_CONFIG: u8 = 5;
/// The most bytes of one without its comment, and of the comment.
const MOST_CONFIG: usize = 64;
const MOST_COMMENT: usize = 256;
/// The frames of a stream that are looked through for one: a broadcast has it twice a second and more.
pub(crate) const MOST_FRAMES: usize = 512;
/// The bytes of an ADTS header (those with a checksum have two more).
const HEADER: usize = 7;
/// The most parts with channels of their own that a file is read in.
const MOST_PARTS: usize = 1_000;

/// The program config element the ADTS frame `frame` starts with.
pub(crate) fn program_config(frame: &[u8]) -> Option<ProgramConfig> {
    let header = AdtsHeader::parse(frame).ok()?;
    let block = frame.get(header.header_length..)?;
    if header.channel_config != 0 || block.first()? >> 5 != PROGRAM_CONFIG {
        return None;
    }
    // As it stands in an AudioSpecificConfig: after 16 bits (AAC LC, the rate, channel configuration 0 and three flags)
    // in place of the three of the element's kind.
    let start = (2_u16 << 11) | (u16::from(header.sf_index) << 7);
    let mut config = start.to_be_bytes().to_vec();
    let after = block.iter().skip(1).chain(std::iter::once(&0));
    config.extend(
        block
            .iter()
            .zip(after)
            .take(MOST_CONFIG)
            .map(|(byte, next)| (byte << 3) | (next >> 5)),
    );
    // Its comment is aligned to the frame's bytes, not to these: what is taken for it here is of no matter.
    config.resize(config.len().saturating_add(MOST_COMMENT), 0);
    AudioSpecificConfig::parse(&config).ok()?.pce
}

/// The speakers of the channels that `config` lists, in the order they are decoded in (front, side and back elements,
/// the LFE). The front ones are listed from the centre outwards, the back ones from the outside in. `None` when an
/// element is for none of the speakers known here.
pub(crate) fn speakers(config: &ProgramConfig) -> Option<Speakers> {
    use Speaker::*;
    const PAIR: bool = true;
    const ONE: bool = false;
    let elements = |listed: &[(bool, u8)]| -> Vec<bool> {
        listed.iter().map(|(is_pair, _)| *is_pair).collect()
    };
    let front: &[Speaker] = match elements(&config.front)[..] {
        [ONE] => &[FrontCenter],
        // Two programmes, one a side.
        [PAIR] | [ONE, ONE] => &[FrontLeft, FrontRight],
        [ONE, PAIR] => &[FrontCenter, FrontLeft, FrontRight],
        [PAIR, ONE] => &[FrontLeft, FrontRight, FrontCenter],
        [ONE, PAIR, PAIR] => &[
            FrontCenter,
            FrontLeftOfCenter,
            FrontRightOfCenter,
            FrontLeft,
            FrontRight,
        ],
        _ => return None,
    };
    let side: &[Speaker] = match elements(&config.side)[..] {
        [] => &[],
        [PAIR] | [ONE, ONE] => &[SideLeft, SideRight],
        _ => return None,
    };
    let back: &[Speaker] = match elements(&config.back)[..] {
        [] => &[],
        [ONE] => &[BackCenter],
        [PAIR] | [ONE, ONE] => &[BackLeft, BackRight],
        [PAIR, ONE] => &[BackLeft, BackRight, BackCenter],
        [PAIR, PAIR] if side.is_empty() => &[SideLeft, SideRight, BackLeft, BackRight],
        _ => return None,
    };
    let lfe: &[Speaker] = match config.lfe.len() {
        0 => &[],
        1 => &[Lfe],
        _ => return None,
    };
    let all = [front, side, back, lfe].concat();
    Some(all.into_iter().map(Some).collect())
}

/// The speakers of the channels of the layout numbered `number` (a channel configuration), as they are decoded: in WAV's
/// order, but for the seventh's.
fn numbered(number: u8) -> Option<Speakers> {
    use Speaker::*;
    let speakers: &[Speaker] = match number {
        1 => &[FrontCenter],
        2 => &[FrontLeft, FrontRight],
        3 => &[FrontLeft, FrontRight, FrontCenter],
        4 => &[FrontLeft, FrontRight, FrontCenter, BackCenter],
        5 => &[FrontLeft, FrontRight, FrontCenter, BackLeft, BackRight],
        6 => &[FrontLeft, FrontRight, FrontCenter, Lfe, BackLeft, BackRight],
        7 => &[
            FrontCenter,
            FrontLeftOfCenter,
            FrontRightOfCenter,
            FrontLeft,
            FrontRight,
            BackLeft,
            BackRight,
            Lfe,
        ],
        _ => return None,
    };
    Some(speakers.iter().copied().map(Some).collect())
}

/// The speakers of the codec configuration `config` (an AudioSpecificConfig).
pub(crate) fn in_config(config: &[u8]) -> Option<Speakers> {
    let config = AudioSpecificConfig::parse(config).ok()?;
    match &config.pce {
        Some(listed) => speakers(listed),
        None => numbered(config.channel_config),
    }
}

/// The speakers of the first of the ADTS frames `frames` that tells them.
pub(crate) fn in_frames(mut frames: impl Iterator<Item = Vec<u8>>) -> Option<Speakers> {
    frames.find_map(
        |frame| match AdtsHeader::parse(&frame).ok()?.channel_config {
            0 => program_config(&frame).map(|listed| speakers(&listed)),
            number => Some(numbered(number)),
        },
    )?
}

/// Frames of an ADTS file that follow each other and have the same channels and the same rate.
pub(crate) struct Part {
    /// Where they are in the file.
    pub(crate) at: u64,
    pub(crate) length: u64,
    /// How many samples a channel has in them, and how many there are a second.
    pub(crate) samples: u64,
    pub(crate) rate: u32,
    /// The speakers of their channels, when they tell, in the order of the elements (a decoder may put those of a common
    /// layout in WAV's).
    pub(crate) speakers: Option<Speakers>,
}

/// The samples a second of a frame with the header `header`; 0 when it names none.
fn rate_of(header: &AdtsHeader) -> u32 {
    let rate = SAMPLE_RATES.get(usize::from(header.sf_index));
    rate.copied().unwrap_or(0)
}

/// The parts of the ADTS file `path`: one for most files, more where its channels or its rate change. Empty when it has
/// no frames, or parts past counting.
pub(crate) fn parts(path: &Path) -> Vec<Part> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut file = BufReader::with_capacity(1 << 16, file);
    let mut parts: Vec<Part> = Vec::new();
    // What the last frame's header said, and the list of channels its part has.
    let mut before: Option<((u8, u8), Option<Vec<ElementType>>)> = None;
    let (mut at, mut frame) = (0_u64, Vec::new());
    frame.resize(HEADER, 0);
    let mut held = 0_usize;
    // Each step passes a byte at least, so this ends with the file.
    while frame
        .get_mut(held..)
        .is_some_and(|rest| file.read_exact(rest).is_ok())
    {
        held = 0;
        let header = AdtsHeader::parse(&frame)
            .ok()
            .filter(|header| header.frame_length > HEADER && rate_of(header) > 0);
        let Some(header) = header else {
            // Damage: on to the next frame.
            frame.rotate_left(1);
            held = HEADER - 1;
            at = at.saturating_add(1);
            continue;
        };
        frame.resize(header.frame_length, 0);
        let is_whole = frame
            .get_mut(HEADER..)
            .is_some_and(|rest| file.read_exact(rest).is_ok());
        if !is_whole {
            break;
        }
        let config = program_config(&frame);
        let listed = config.as_ref().map(|config| {
            let elements = config.layout().into_iter();
            elements.map(|(element, _)| element).collect::<Vec<_>>()
        });
        let speakers = match &config {
            Some(config) => speakers(config),
            None => numbered(header.channel_config),
        };
        let told = (header.sf_index, header.channel_config);
        // A list is not in every frame: it goes on for those without one, and may come after the first.
        let goes_on = before.as_ref().is_some_and(|(last, lists)| {
            *last == told && (listed.is_none() || lists.is_none() || *lists == listed)
        });
        if !goes_on {
            if parts.len() >= MOST_PARTS {
                return Vec::new();
            }
            parts.push(Part {
                at,
                length: 0,
                samples: 0,
                rate: rate_of(&header),
                speakers,
            });
            before = Some((told, listed));
        } else if let (Some((_, lists)), Some(part)) = (&mut before, parts.last_mut())
            && lists.is_none()
            && listed.is_some()
        {
            (*lists, part.speakers) = (listed, speakers);
        }
        at = at.saturating_add(u64::try_from(header.frame_length).unwrap_or(0));
        if let Some(part) = parts.last_mut() {
            part.length = at.saturating_sub(part.at);
            let samples = FRAME_LEN.saturating_mul(usize::from(header.raw_data_blocks));
            part.samples = part.samples.saturating_add(samples as u64);
        }
        frame.resize(HEADER, 0);
    }
    parts
}

/// The speakers of the one of `parts` with the most channels, in WAV's order.
pub(crate) fn widest(parts: &[Part]) -> Speakers {
    let told = parts.iter().filter_map(|part| part.speakers.as_ref());
    let layouts: Vec<(u64, Speakers)> = told.map(|speakers| (0, speakers.clone())).collect();
    let mut widest = crate::speakers::widest(&layouts);
    widest.sort_by_key(|speaker| speaker.map_or(u32::MAX, Speaker::mask_bit));
    widest
}

#[cfg(test)]
mod tests {
    use super::{program_config, speakers};
    use craft_audio::Speaker::{self, *};
    use craft_audio::aac::AdtsHeader;

    /// An ADTS frame that starts with a program config element of these front, side and back elements (`1`: a pair) and
    /// LFE.
    fn frame(parts: [&str; 3], lfe: usize) -> Vec<u8> {
        let count = |part: &str| format!("{:04b}", part.len());
        let mut bits = "101".to_string() + "0000" + "01" + "0011";
        bits.extend(parts.map(count));
        bits += &format!("{lfe:02b}");
        // No data nor coupling elements, no mixdowns.
        bits += &"0".repeat(3 + 4 + 3);
        let pairs = parts.iter().flat_map(|part| part.chars());
        bits.extend(pairs.map(|pair| format!("{pair}0000")));
        bits += &"0000".repeat(lfe);
        bits += &"0".repeat(bits.len().next_multiple_of(8) - bits.len());
        // A comment of two bytes, and the start of the sound.
        bits += "00000010";
        bits += &"01010101".repeat(8);
        let block: Vec<u8> = bits
            .as_bytes()
            .chunks(8)
            .map(|byte| byte.iter().fold(0, |byte, bit| byte << 1 | (bit & 1)))
            .collect();
        let header = AdtsHeader::write(2, 3, 0, block.len(), 0x7FF).unwrap_or_default();
        [&header[..], &block].concat()
    }

    #[test]
    fn elements_are_for_the_speakers_of_their_place() {
        let cases: [([&str; 3], usize, &[Speaker]); 8] = [
            // Two programmes of a broadcast.
            (["00", "", ""], 0, &[FrontLeft, FrontRight]),
            (["1", "", ""], 1, &[FrontLeft, FrontRight, Lfe]),
            (
                ["1", "", "1"],
                0,
                &[FrontLeft, FrontRight, BackLeft, BackRight],
            ),
            (
                ["1", "1", ""],
                0,
                &[FrontLeft, FrontRight, SideLeft, SideRight],
            ),
            (
                ["01", "1", "0"],
                1,
                &[
                    FrontCenter,
                    FrontLeft,
                    FrontRight,
                    SideLeft,
                    SideRight,
                    BackCenter,
                    Lfe,
                ],
            ),
            (
                ["01", "1", "1"],
                0,
                &[
                    FrontCenter,
                    FrontLeft,
                    FrontRight,
                    SideLeft,
                    SideRight,
                    BackLeft,
                    BackRight,
                ],
            ),
            (
                ["01", "", "11"],
                0,
                &[
                    FrontCenter,
                    FrontLeft,
                    FrontRight,
                    SideLeft,
                    SideRight,
                    BackLeft,
                    BackRight,
                ],
            ),
            (
                ["011", "", "1"],
                0,
                &[
                    FrontCenter,
                    FrontLeftOfCenter,
                    FrontRightOfCenter,
                    FrontLeft,
                    FrontRight,
                    BackLeft,
                    BackRight,
                ],
            ),
        ];
        for (parts, lfe, wanted) in cases {
            let found = program_config(&frame(parts, lfe)).and_then(|config| speakers(&config));
            let wanted: Vec<_> = wanted.iter().copied().map(Some).collect();
            assert_eq!(found, Some(wanted), "{parts:?} {lfe}");
        }
        // Not told: an element alone at the side, three pairs in front, two LFEs.
        for (parts, lfe) in [
            (["10", "0", "1"], 0),
            (["111", "", ""], 0),
            (["1", "", ""], 2),
        ] {
            let config = program_config(&frame(parts, lfe));
            assert!(
                config.is_some_and(|config| speakers(&config).is_none()),
                "{parts:?}"
            );
        }
    }

    #[test]
    fn other_frames_list_nothing() {
        let mut numbered = frame(["1", "", ""], 0);
        // Channel configuration 2.
        if let Some(byte) = numbered.get_mut(3) {
            *byte |= 0x80;
        }
        assert!(program_config(&numbered).is_none());
        let whole = frame(["1", "", ""], 0);
        for length in 0..whole.len().min(12) {
            let _ = program_config(whole.get(..length).unwrap_or_default());
        }
        assert!(program_config(&[]).is_none());
        assert!(program_config(&[0xFF; 32]).is_none());
    }
}
