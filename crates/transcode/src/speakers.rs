//! Which speaker each channel of a sound is for, and how the channels go into a disc's stereo and 5.1 (M6.850).
//!
//! The channels were told apart by their count alone, which says what the common layouts are (5.0, 5.1, 6.1 and 7.1 in
//! WAV's order) but not the others: of three or four channels the third was taken as the centre and the fourth left
//! out, so 2.1's LFE came out of both speakers in place of the centre, and of a quad sound the back left came out of
//! both speakers and the back right of none; of five to eight channels, 4.1's LFE went into the left surround, and the
//! back centre of 6.0 and the back left of 7.0 were taken as the LFE. Files do say it: a WAV's and a FLAC's channel
//! mask, an MP4 or Matroska track's codec configuration, the first frame of Dolby Digital and AAC in a stream.

use std::path::Path;
use std::sync::Arc;

use craft_audio::{ChannelLayout, CodecId, Container, Speaker, TrackDecoder};
use craft_media::isobmff;
use craft_media::matroska::{Demuxer, OpenOptions, TrackKind};
use filmcraft_frame::AudioBuffer;
use filmcraft_media::reader::SharedReader;

/// A channel's part of the stereo's side for the centre and for a surround: -3 dB (ITU-R BS.775's Lo / Ro downmix).
const SIDE_WEIGHT: f32 = 0.707;
/// Half the power.
const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// The packets of a Matroska file looked through for a sound's first one.
const MOST_PACKETS: usize = 512;

/// The speaker of each channel of a sound; `None` for a channel that is not heard.
pub(crate) type Speakers = Vec<Option<Speaker>>;

/// The speakers of `channels` channels that a file says nothing of, as WAV files and the decoders order them (6.1 with
/// its back centre before the sides). Past eight only the first three are known.
pub(crate) fn usual(channels: usize) -> Speakers {
    let layout = match channels {
        7 => ChannelLayout::SURROUND_6_1,
        1..=8 => ChannelLayout::default_for(u16::try_from(channels).unwrap_or(0)),
        _ => return counted(channels),
    };
    layout.speakers().into_iter().map(Some).collect()
}

/// The speakers that were taken for `channels` channels before M6.850, by their count alone.
fn counted(channels: usize) -> Speakers {
    if (5..=8).contains(&channels) {
        return usual(channels);
    }
    let front = match channels {
        1 => [Some(Speaker::FrontCenter), None, None],
        _ => [
            Some(Speaker::FrontLeft),
            Some(Speaker::FrontRight),
            Some(Speaker::FrontCenter),
        ],
    };
    front
        .into_iter()
        .chain(std::iter::repeat(None))
        .take(channels)
        .collect()
}

/// How much of a sound's channels goes into each channel of a WAV made of it: for each of these, the source channels
/// heard in it and their gains.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mix(Vec<Vec<(usize, f32)>>);

impl Mix {
    /// The mix of channels for `speakers` into 5.1 in WAV's order (front left, front right, centre, LFE, surround left,
    /// surround right). The fronts, the centre and the LFE stay as they are; a side's surround is its back or its side
    /// channel, or both, each at -3 dB; a back centre goes into both surrounds at -3 dB; a channel between two of the
    /// speakers is shared by them at -3 dB, and one above is heard from below it at -3 dB. Nothing is scaled down for
    /// the rare moment two full-scale channels add up past full scale: the sample is clamped then
    /// ([`crate::audio::sample_to_i16`]).
    pub(crate) fn five_one(speakers: &[Option<Speaker>]) -> Self {
        let parts = parts(speakers);
        Self(
            (0..6)
                .map(|out| {
                    parts
                        .iter()
                        .enumerate()
                        .filter_map(|(channel, part)| Some((channel, *part.get(out)?)))
                        .filter(|(_, gain)| *gain != 0.0)
                        .collect()
                })
                .collect(),
        )
    }

    /// The mix of channels for `speakers` into stereo: ITU-R BS.775's Lo / Ro of the 5.1 ([`Mix::five_one`]), the centre
    /// and the surrounds at -3 dB, the LFE left out. It is divided by the gain of a full-scale sound in every channel of
    /// one side, so it never clips.
    pub(crate) fn stereo(speakers: &[Option<Speaker>]) -> Self {
        let parts = parts(speakers);
        let side = |front: usize, surround: usize| -> Vec<(usize, f32)> {
            parts
                .iter()
                .enumerate()
                .filter_map(|(channel, part)| {
                    let gain = part.get(front)?
                        + SIDE_WEIGHT * part.get(2)?
                        + SIDE_WEIGHT * part.get(surround)?;
                    (gain != 0.0).then_some((channel, gain))
                })
                .collect()
        };
        let sides = [side(0, 4), side(1, 5)];
        let full = sides
            .iter()
            .map(|side| side.iter().map(|(_, gain)| gain).sum::<f32>())
            .fold(0.0_f32, f32::max);
        Self(
            sides
                .into_iter()
                .map(|side| {
                    side.into_iter()
                        .map(|(channel, gain)| {
                            (channel, if full > 0.0 { gain / full } else { 0.0 })
                        })
                        .collect()
                })
                .collect(),
        )
    }

    /// The mix into `channels` channels: six, else two.
    pub(crate) fn into(channels: u16, speakers: &[Option<Speaker>]) -> Self {
        if channels == 6 {
            Self::five_one(speakers)
        } else {
            Self::stereo(speakers)
        }
    }

    /// M6.853: the mix of channels for `from` into channels for `to`, as loud as they were: each goes where the 5.1's
    /// would, and what has no speaker there to the fronts (the centre and the surrounds at -3 dB; an LFE nowhere).
    /// M6.856: a sound of one channel comes out of both fronts as loud as it is, as a mono file does.
    pub(crate) fn between(from: &[Option<Speaker>], to: &[Option<Speaker>]) -> Self {
        let centre_weight = if from.len() == 1 { 1.0 } else { SIDE_WEIGHT };
        let (from, to) = (parts(from), parts(to));
        // Which channel of `to` each of the 5.1's is, and how much of it goes there.
        let into = |role: usize, channel: &[f32; 6]| channel.get(role).copied().unwrap_or(0.0);
        let has = |role: usize| to.iter().any(|channel| into(role, channel) > 0.0);
        let heard = |channel: &[f32; 6]| -> [f32; 6] {
            let mut heard = *channel;
            let [left, right, centre, _, on_left, on_right] = channel;
            for (role, weight, gains) in [
                (2, centre_weight, [*centre, *centre]),
                (4, SIDE_WEIGHT, [*on_left, 0.0]),
                (5, SIDE_WEIGHT, [0.0, *on_right]),
            ] {
                if !has(role) {
                    for (front, gain) in heard.iter_mut().zip(gains) {
                        *front += weight * gain;
                    }
                }
            }
            // One speaker for both sides.
            if !has(0)
                && let Some(middle) = heard.get_mut(2)
            {
                *middle += HALF * (left + right);
            }
            heard
        };
        let from: Vec<[f32; 6]> = from.iter().map(heard).collect();
        Self(
            to.iter()
                .map(|out| {
                    from.iter()
                        .enumerate()
                        .map(|(channel, part)| {
                            let gain: f32 = (0..6)
                                .filter(|role| into(*role, out) > 0.0)
                                .map(|role| into(role, part))
                                .sum();
                            (channel, gain)
                        })
                        .filter(|(_, gain)| *gain != 0.0)
                        .collect()
                })
                .collect(),
        )
    }

    /// `channels` of `frames` frames, mixed.
    pub(crate) fn planar(&self, channels: &[Vec<f32>], frames: usize) -> Vec<Vec<f32>> {
        self.0
            .iter()
            .map(|parts| {
                let mut mixed = vec![0.0_f32; frames];
                for (channel, gain) in parts {
                    for (into, sample) in mixed
                        .iter_mut()
                        .zip(channels.get(*channel).into_iter().flatten())
                    {
                        *into += gain * sample;
                    }
                }
                mixed
            })
            .collect()
    }

    /// The first `frames` frames of `buffer`, mixed, interleaved.
    pub(crate) fn interleaved(&self, buffer: &AudioBuffer, frames: usize) -> Vec<f32> {
        let channels = self.0.len();
        let mut mixed = vec![0.0_f32; frames.saturating_mul(channels)];
        for (out, parts) in self.0.iter().enumerate() {
            for &(channel, gain) in parts {
                let Some(samples) = buffer.channels.get(channel) else {
                    continue;
                };
                let into = mixed.iter_mut().skip(out).step_by(channels.max(1));
                for (into, sample) in into.zip(samples) {
                    *into += gain * sample;
                }
            }
        }
        mixed
    }
}

/// What goes of each channel into front left, front right, centre, LFE, surround left and surround right.
fn parts(speakers: &[Option<Speaker>]) -> Vec<[f32; 6]> {
    let has = |speaker: Speaker| speakers.contains(&Some(speaker));
    // A back and a side surround share their side's.
    let pairs = (has(Speaker::BackLeft) || has(Speaker::BackRight))
        && (has(Speaker::SideLeft) || has(Speaker::SideRight));
    let pair = if pairs { HALF } else { 1.0 };
    speakers
        .iter()
        .map(|speaker| {
            let Some(speaker) = speaker else {
                return [0.0; 6];
            };
            match speaker {
                Speaker::FrontLeft => [1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                Speaker::FrontRight => [0.0, 1.0, 0.0, 0.0, 0.0, 0.0],
                Speaker::FrontCenter => [0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
                Speaker::Lfe => [0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                Speaker::BackLeft | Speaker::SideLeft => [0.0, 0.0, 0.0, 0.0, pair, 0.0],
                Speaker::BackRight | Speaker::SideRight => [0.0, 0.0, 0.0, 0.0, 0.0, pair],
                Speaker::BackCenter => [0.0, 0.0, 0.0, 0.0, HALF, HALF],
                Speaker::FrontLeftOfCenter => [HALF, 0.0, HALF, 0.0, 0.0, 0.0],
                Speaker::FrontRightOfCenter => [0.0, HALF, HALF, 0.0, 0.0, 0.0],
                Speaker::TopFrontLeft => [HALF, 0.0, 0.0, 0.0, 0.0, 0.0],
                Speaker::TopFrontRight => [0.0, HALF, 0.0, 0.0, 0.0, 0.0],
                Speaker::TopFrontCenter | Speaker::TopCenter => [0.0, 0.0, HALF, 0.0, 0.0, 0.0],
                Speaker::TopBackLeft => [0.0, 0.0, 0.0, 0.0, HALF, 0.0],
                Speaker::TopBackRight => [0.0, 0.0, 0.0, 0.0, 0.0, HALF],
                Speaker::TopBackCenter => [0.0, 0.0, 0.0, 0.0, 0.5, 0.5],
                _ => [0.0; 6],
            }
        })
        .collect()
}

/// The speakers of the `channels` channels of sound stream `stream` of the file `path`, as the file says them, else the
/// usual ones ([`usual`]). What a file says is remembered.
pub(crate) fn of(path: &Path, stream: usize, channels: usize) -> Speakers {
    // One and two channels have no other order.
    if channels < 3 {
        return usual(channels);
    }
    let kind = format!("speakers{stream}");
    if let Some(known) = crate::media_cache::fact(&kind, path)
        && let Some(speakers) = told(&known)
        && speakers.len() == channels
    {
        return speakers;
    }
    let speakers = said(path, stream)
        .filter(|speakers| speakers.len() == channels)
        .unwrap_or_else(|| usual(channels));
    crate::media_cache::remember(&kind, path, &text(&speakers));
    speakers
}

/// Speakers as the text they are remembered as: the bit of each one's channel mask.
fn text(speakers: &[Option<Speaker>]) -> String {
    let bits: Vec<String> = speakers
        .iter()
        .map(|speaker| speaker.map_or(0, Speaker::mask_bit).to_string())
        .collect();
    bits.join(",")
}

fn told(text: &str) -> Option<Speakers> {
    text.split(',')
        .map(|bit| {
            let bit: u32 = bit.parse().ok()?;
            Some(
                Speaker::ALL
                    .iter()
                    .copied()
                    .find(|speaker| speaker.mask_bit() == bit),
            )
        })
        .collect()
}

/// Whether what was made of the sound of `path` before M6.850 had channels in the wrong places (a stereo one, or a 5.1
/// one, of any of its sound streams): it is made again. The answer is remembered.
#[must_use]
pub fn channels_were_misplaced(path: &Path) -> bool {
    const FACT: &str = "misplaced channels";
    if let Some(known) = crate::media_cache::fact(FACT, path) {
        return known == "1";
    }
    let Ok(source) = crate::source::Source::open_audio_or_extracted(path) else {
        return false;
    };
    let answer = (0..source.audio_streams()).any(|stream| {
        let source = source.clone().with_stream(stream);
        let channels = source.audio_channels();
        let (said, counted) = (source.speakers(), counted(channels));
        Mix::stereo(&said) != Mix::stereo(&counted)
            || ((5..=8).contains(&channels) && Mix::five_one(&said) != Mix::five_one(&counted))
    });
    crate::media_cache::remember(FACT, path, if answer { "1" } else { "0" });
    answer
}

/// M6.853: the layout with the most channels of those a sound has one after another (the first of them).
pub(crate) fn widest(layouts: &[(u64, Speakers)]) -> Speakers {
    let mut widest: &[Option<Speaker>] = &[];
    for (_, speakers) in layouts {
        if speakers.len() > widest.len() {
            widest = speakers;
        }
    }
    widest.to_vec()
}

/// What the file `path` says of the speakers of its sound stream `stream`; `None` when it does not.
fn said(path: &Path, stream: usize) -> Option<Speakers> {
    if crate::raw_ac3::is_raw_ac3(path) {
        return crate::raw_ac3::told(path).map(|told| widest(&told.layouts));
    }
    let mut head = [0u8; 12];
    std::fs::File::open(path)
        .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut head))
        .ok()?;
    if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        in_matroska(path, stream)
    } else if matches!(
        head.get(4..8),
        Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip")
    ) {
        in_mp4(path, stream)
    } else if crate::ts_probe::looks_like_ts(path) || crate::ts_probe::looks_like_ps(path) {
        let (source, file) = crate::ts_index::open(path)?;
        let (number, audio) = file
            .streams
            .iter()
            .enumerate()
            .filter(|(_, stream)| stream.kind() == craft_media::mpegts::Kind::Audio)
            .nth(stream)?;
        let read = |unit: usize| crate::near_units::read_unit(&source, &file, number, unit).ok();
        let first = read(0)?;
        in_packets(&audio.codec_params(), &[&first]).or_else(|| {
            let frames = (0..audio.units.len()).take(crate::aac::MOST_FRAMES);
            let frames = frames.filter_map(read);
            (audio.codec == craft_media::mpegts::Codec::AacAdts)
                .then(|| crate::aac::in_frames(frames))
                .flatten()
        })
    } else {
        in_a_sound_file(path)
    }
}

/// The speakers of `layout`, when it has an order.
pub(crate) fn in_order(layout: &ChannelLayout) -> Option<Speakers> {
    layout
        .is_ordered()
        .then(|| layout.speakers().into_iter().map(Some).collect())
}

/// The speakers of the packets `first` of a track that `params` describe.
fn in_packets(params: &craft_audio::CodecParams, first: &[&[u8]]) -> Option<Speakers> {
    // Uncompressed sound in these files says nothing, and of seven channels of Apple Lossless the order is the usual
    // one, whatever the layout is called.
    if matches!(params.codec, CodecId::Pcm | CodecId::Alac) {
        return None;
    }
    let decoder = TrackDecoder::new(params, first).ok()?;
    in_order(&decoder.layout()).or_else(|| {
        // M6.855: AAC of other layouts than those with a number lists its channels.
        matches!(decoder.codec(), CodecId::Aac | CodecId::HeAac)
            .then(|| crate::aac::in_config(&params.extradata))
            .flatten()
    })
}

fn in_mp4(path: &Path, stream: usize) -> Option<Speakers> {
    let source = craft_audio::ReadSeekSource::new(std::fs::File::open(path).ok()?).ok()?;
    let file = isobmff::open(&source).ok()?;
    let (number, track) = file
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| track.kind == isobmff::TrackKind::Audio)
        .nth(stream)?;
    let first = file.read_sample(&source, number, 0).ok()?;
    in_packets(&track.codec_params(), &[&first])
}

fn in_matroska(path: &Path, stream: usize) -> Option<Speakers> {
    let source = craft_audio::ReadSeekSource::new(std::fs::File::open(path).ok()?).ok()?;
    let options = OpenOptions {
        index: false,
        verify_crc: false,
        index_limit: None,
    };
    let mut demuxer = Demuxer::with_options(source, options).ok()?;
    let (number, params) = demuxer
        .tracks()
        .iter()
        .enumerate()
        .filter(|(_, track)| track.kind == TrackKind::Audio)
        .nth(stream)
        .map(|(number, track)| (number, track.codec_params()))?;
    for _ in 0..MOST_PACKETS {
        let packet = demuxer.next_packet().ok()??;
        if packet.track == number {
            return in_packets(&params, &[&packet.data]);
        }
    }
    None
}

/// The speakers of a sound file.
fn in_a_sound_file(path: &Path) -> Option<Speakers> {
    let reader = filmcraft_media::reader::FileReader::open(path).ok()?;
    if let Some(speakers) = crate::sound_containers::speakers(&(Arc::new(reader) as SharedReader)) {
        return Some(speakers);
    }
    let extension = path.extension().and_then(|extension| extension.to_str());
    let decoder = crate::sound_file::open_decoder(path, extension).ok()?;
    let info = decoder.info();
    // Of a CAF file's layouts some are named wrong (5.0 and 7.1), though the channels come in the usual order.
    if info.container == Container::Caf || info.codec == CodecId::Alac {
        return None;
    }
    let told = in_order(&info.layout);
    if info.container != Container::Adts {
        return told;
    }
    // M6.856: AAC whose channels change has those of the part with the most.
    match &crate::aac::parts(path)[..] {
        [] => told,
        [part] => told.or_else(|| part.speakers.clone()),
        parts => Some(crate::aac::widest(parts)),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

    use super::{Mix, Speakers, channels_were_misplaced, counted, of, told, usual};
    use crate::Fold;
    use craft_audio::Speaker;
    use std::path::Path;

    fn of_mask(mask: u32) -> Speakers {
        Speaker::ALL
            .iter()
            .copied()
            .filter(|speaker| mask & speaker.mask_bit() != 0)
            .map(Some)
            .collect()
    }

    /// The masks of the layouts a file can have (the WAVE bits), and whether the count of their channels tells them.
    const MASKS: [(&str, u32, bool); 14] = [
        ("2.1", 0xB, false),
        ("3.0", 0x7, true),
        ("3.0 with a back centre", 0x103, false),
        ("3.1", 0xF, true),
        ("4.0", 0x107, false),
        ("quad", 0x33, false),
        ("quad with side speakers", 0x603, false),
        ("4.1", 0x10F, false),
        ("5.0", 0x37, true),
        ("5.1", 0x3F, true),
        ("5.1 with side speakers", 0x60F, true),
        ("6.0", 0x707, false),
        ("6.1", 0x70F, true),
        ("7.0", 0x637, false),
    ];

    /// Every channel of every layout is heard from its side: a left one in the left only, a right one in the right only,
    /// one between them in both alike, the LFE in the LFE alone; and the stereo never clips.
    #[test]
    fn every_channel_is_heard_where_it_belongs() {
        use Speaker::*;
        for (name, mask, told_by_count) in MASKS {
            let speakers = of_mask(mask);
            let (stereo, five_one) = (Mix::stereo(&speakers), Mix::five_one(&speakers));
            for (channel, speaker) in speakers.iter().copied().enumerate() {
                let gain = |mix: &Mix, out: usize| -> f32 {
                    let part = mix.0[out].iter().find(|(from, _)| *from == channel);
                    part.map_or(0.0, |(_, gain)| *gain)
                };
                let (left, right) = (gain(&stereo, 0), gain(&stereo, 1));
                let all: Vec<f32> = (0..6).map(|out| gain(&five_one, out)).collect();
                let heard = match speaker.unwrap() {
                    FrontLeft => left > 0.2 && right == 0.0 && all[0] == 1.0,
                    FrontRight => right > 0.2 && left == 0.0 && all[1] == 1.0,
                    FrontCenter => left > 0.2 && left == right && all[2] == 1.0,
                    Lfe => left == 0.0 && right == 0.0 && all == [0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                    BackLeft | SideLeft => left > 0.1 && right == 0.0 && all[4] > 0.7,
                    BackRight | SideRight => right > 0.1 && left == 0.0 && all[5] > 0.7,
                    _ => left > 0.1 && left == right && all[4] > 0.7 && all[4] == all[5],
                };
                assert!(heard, "{name} channel {channel}: {left} {right} {all:?}");
            }
            for side in &stereo.0 {
                let full: f32 = side.iter().map(|(_, gain)| gain).sum();
                assert!((full - 1.0).abs() < 1e-5, "{name}: {full}");
            }
            let was = counted(speakers.len());
            let same = Mix::stereo(&was) == stereo
                && (speakers.len() < 5 || Mix::five_one(&was) == five_one);
            assert_eq!(same, told_by_count, "{name}");
        }
        assert_eq!(Mix::stereo(&usual(1)).0, [[(0, 1.0)], [(0, 1.0)]]);
        assert_eq!(Mix::stereo(&usual(2)).0, [[(0, 1.0)], [(1, 1.0)]]);
        assert!(usual(0).is_empty() && usual(40).len() == 40);
        assert_eq!(told("1,2,0,x"), None);
        assert_eq!(
            told("1,2,0"),
            Some(vec![Some(FrontLeft), Some(FrontRight), None])
        );
    }

    /// A 16-bit WAV of one second at 48 kHz, channel `n` a tone of 300 + 200 `n` Hz at 0.3, for the speakers of `mask`.
    fn wav(path: &Path, mask: u32) {
        let channels = mask.count_ones();
        let mut data = Vec::new();
        for frame in 0..48_000_u32 {
            for channel in 0..channels {
                let turns = f64::from((300 + 200 * channel) * frame) / 48_000.0;
                let sample = 0.3 * (std::f64::consts::TAU * turns).sin() * 32_768.0;
                data.extend_from_slice(&(sample.round() as i16).to_le_bytes());
            }
        }
        let block = (channels * 2) as u16;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&(60 + data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&40_u32.to_le_bytes());
        bytes.extend_from_slice(&0xFFFE_u16.to_le_bytes());
        bytes.extend_from_slice(&(channels as u16).to_le_bytes());
        bytes.extend_from_slice(&48_000_u32.to_le_bytes());
        bytes.extend_from_slice(&(48_000 * u32::from(block)).to_le_bytes());
        bytes.extend_from_slice(&block.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(&22_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(&mask.to_le_bytes());
        bytes.extend_from_slice(&[
            1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71,
        ]);
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&data);
        std::fs::write(path, bytes).unwrap();
    }

    /// The level of `frequency` in channel `channel` of `channels` interleaved ones at 48 kHz, 1.0 a full-scale tone.
    fn level(samples: &[f32], (channel, channels): (usize, usize), frequency: u32) -> f64 {
        let step = std::f64::consts::TAU * f64::from(frequency) / 48_000.0;
        let (mut re, mut im, mut count) = (0.0, 0.0, 0_usize);
        for sample in samples.iter().skip(channel).step_by(channels) {
            re += f64::from(*sample) * (step * count as f64).cos();
            im += f64::from(*sample) * (step * count as f64).sin();
            count += 1;
        }
        2.0 * re.hypot(im) / count.max(1) as f64
    }

    /// M6.850: a WAV's channels go to the speakers its mask names, on the disc and in the monitor: 2.1's LFE is not
    /// heard from the stereo and its fronts stay as loud as they were, quad's back speakers are heard from their own
    /// sides, 4.0's back centre from both; 6.0's back centre goes into both surrounds of the 5.1, not the LFE.
    #[test]
    fn a_files_own_layout_is_followed() {
        let dir = disccraft_test_support::TempDir::new("speakers").unwrap();
        let converted = |mask: u32, name: &str| -> (Vec<f32>, usize) {
            let (source, out) = (dir.join(name), dir.join(format!("{name}.out.wav")));
            wav(&source, mask);
            crate::transcode_audio_stream(&source, 0, &out, None, Fold::FiveOne).unwrap();
            let bytes = std::fs::read(&out).unwrap();
            let channels = usize::from(bytes[22]);
            let data = bytes.windows(4).position(|tag| tag == b"data").unwrap() + 8;
            let samples: Vec<f32> = bytes[data..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|sample| f32::from(i16::from_le_bytes(*sample)) / 32_768.0)
                .collect();
            if channels == 2 {
                // The monitor has the same.
                let heard = crate::AudioReader::open(&source)
                    .unwrap()
                    .read_stereo(0, 48_000, 48_000)
                    .unwrap();
                assert!(heard.len() == samples.len(), "{name}");
                assert!(
                    heard
                        .iter()
                        .zip(&samples)
                        .all(|(heard, made)| (heard - made).abs() < 1e-4),
                    "{name}"
                );
            }
            (samples, channels)
        };
        let is = |got: f64, want: f64| (got - want * 0.3).abs() < 0.002;

        let (samples, channels) = converted(0xB, "two-one.wav");
        assert_eq!(channels, 2);
        for (side, own, other) in [(0, 300, 500), (1, 500, 300)] {
            assert!(is(level(&samples, (side, 2), own), 1.0));
            assert!(is(level(&samples, (side, 2), other), 0.0));
            assert!(is(level(&samples, (side, 2), 700), 0.0), "the LFE");
        }
        let (samples, _) = converted(0x33, "quad.wav");
        for (side, front, back, other) in [(0, 300, 700, 900), (1, 500, 900, 700)] {
            assert!(is(level(&samples, (side, 2), front), 1.0 / 1.707));
            assert!(is(level(&samples, (side, 2), back), 0.707 / 1.707));
            assert!(is(level(&samples, (side, 2), other), 0.0));
        }
        let (samples, _) = converted(0x107, "four.wav");
        for side in 0..2 {
            assert!(is(level(&samples, (side, 2), 700), 0.707 / 2.207));
            assert!(is(level(&samples, (side, 2), 900), 0.5 / 2.207));
        }
        let (samples, channels) = converted(0x707, "six.wav");
        assert_eq!(channels, 6);
        for (channel, tone, gain) in [
            (3, 900, 0.0),
            (4, 900, 0.707),
            (5, 900, 0.707),
            (4, 1100, 1.0),
            (5, 1300, 1.0),
            (4, 1300, 0.0),
        ] {
            assert!(
                is(level(&samples, (channel, 6), tone), gain),
                "{channel} {tone}"
            );
        }
        // Only the sounds that came out wrong are made again.
        wav(&dir.join("five-one.wav"), 0x3F);
        for (name, misplaced) in [
            ("two-one.wav", true),
            ("quad.wav", true),
            ("six.wav", true),
            ("five-one.wav", false),
        ] {
            assert_eq!(
                channels_were_misplaced(&dir.join(name)),
                misplaced,
                "{name}"
            );
        }
        assert_eq!(of(&dir.join("missing.wav"), 0, 4), usual(4));
    }
}
