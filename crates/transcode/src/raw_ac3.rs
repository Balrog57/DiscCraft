//! What a raw Dolby Digital file (`.ac3`, the sound a DVD carries as it is) says of itself: its length and the layouts
//! its frames have. For the monitor, the waveform and a conversion it is read as the other sound files are
//! (`crate::sound_file`); M6.853: before, it was decoded once to a stereo WAV that was opened in its place, so a 5.1
//! one became stereo on a disc where it is not used as it is. The disc gets the file itself where it can.
//!
//! A raw Dolby Digital Plus file (E-AC-3, `.eac3` / `.ec3`, M6.565) goes the same way: craft-audio's decoder reads
//! its independent substream 0 (A/52 Annex E); the frames of dependent substreams (the channels beyond 5.1) and of
//! further programs are left out. A disc never gets it as it is: a DVD cannot carry it, so it is converted to Dolby
//! Digital like the other sound files.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use craft_audio::Speaker;
use craft_audio::ac3::{Header, parse_header};

use crate::speakers::Speakers;

/// How many frames over the file are looked at to tell that they are all alike.
const LOOKS: u64 = 256;
/// The bytes of a frame its header is in.
const HEAD: usize = 8;

/// Whether `path` is named as a raw AC-3 or E-AC-3 file.
pub(crate) fn is_raw_ac3(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["ac3", "eac3", "ec3"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

/// What the frames of a raw AC-3 or E-AC-3 file say.
pub(crate) struct Told {
    /// Its length in samples, and how many there are a second.
    pub(crate) samples: u64,
    pub(crate) rate: u32,
    /// The samples from which on its channels are for these speakers: from 0, and wherever that changes (a broadcast
    /// has films in 5.1 with stereo between them).
    pub(crate) layouts: Vec<(u64, Speakers)>,
}

/// The length in seconds of a raw AC-3 or E-AC-3 file; `None` when it does not start with a syncframe.
pub(crate) fn seconds(path: &Path) -> Option<f64> {
    let told = told(path)?;
    Some(told.samples as f64 / f64::from(told.rate))
}

/// What the raw AC-3 or E-AC-3 file `path` says of itself; `None` when it does not start with a syncframe. Where frames
/// over the whole of an AC-3 file are alike, its first one and its size tell it; else (an E-AC-3 stream's may change size
/// and interleave dependent substreams, a recording's may change their channels and their rate, M6.853) the headers of
/// all are walked.
pub(crate) fn told(path: &Path) -> Option<Told> {
    let file = File::open(path).ok()?;
    let bytes = file.metadata().ok()?.len();
    told_in(file, bytes)
}

/// [`told`] of `bytes` bytes of such frames that `file` reads (M6.991: within another file).
pub(crate) fn told_in(mut file: impl Read + Seek, bytes: u64) -> Option<Told> {
    let first = header_at(&mut file, 0)?;
    if !first.is_eac3() {
        let size = first.frame_bytes as u64;
        let frames = bytes / size;
        let last = frames.saturating_sub(1);
        let alike = (1..=LOOKS).all(|look| {
            let frame = (u128::from(last) * u128::from(look) / u128::from(LOOKS)) as u64;
            header_at(&mut file, frame.saturating_mul(size)).is_some_and(|header| {
                header.frame_bytes == first.frame_bytes
                    && header.sample_rate == first.sample_rate
                    && (header.acmod, header.lfeon) == (first.acmod, first.lfeon)
            })
        });
        if alike {
            return Some(Told {
                samples: frames.saturating_mul(first.samples() as u64),
                rate: first.sample_rate,
                layouts: vec![(0, speakers(&first))],
            });
        }
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    walked(BufReader::with_capacity(1 << 16, file), first.sample_rate)
}

/// The header of the frame at `at`.
fn header_at(file: &mut (impl Read + Seek), at: u64) -> Option<Header> {
    let mut head = [0u8; HEAD];
    file.seek(SeekFrom::Start(at)).ok()?;
    file.read_exact(&mut head).ok()?;
    parse_header(&head).ok().filter(|header| {
        header.frame_bytes >= HEAD && header.sample_rate > 0 && header.samples() > 0
    })
}

/// [`told`] from the headers of all frames of the file `reader` reads.
fn walked(mut reader: BufReader<impl Read + Seek>, rate: u32) -> Option<Told> {
    let mut told = Told {
        samples: 0,
        rate,
        layouts: Vec::new(),
    };
    let mut head = [0u8; HEAD];
    let mut held = 0usize;
    // Each step passes a byte at least, so the walk ends with the file.
    while head
        .get_mut(held..)
        .is_some_and(|rest| reader.read_exact(rest).is_ok())
    {
        held = 0;
        let header = parse_header(&head)
            .ok()
            .filter(|header| header.frame_bytes >= HEAD);
        let Some(header) = header else {
            // Damage: on to the next frame.
            head.rotate_left(1);
            held = HEAD - 1;
            continue;
        };
        if header.is_primary() && header.sample_rate == rate {
            let speakers = speakers(&header);
            if told
                .layouts
                .last()
                .is_none_or(|(_, before)| *before != speakers)
            {
                told.layouts.push((told.samples, speakers));
            }
            told.samples = told.samples.saturating_add(header.samples() as u64);
        }
        let rest = i64::try_from(header.frame_bytes - HEAD).ok()?;
        if reader.seek_relative(rest).is_err() {
            break;
        }
    }
    Some(told)
}

/// The speakers of a frame's channels as they are decoded, in WAV's order (A/52 Table 5.8: front channels / surrounds;
/// 1+1 is two programmes, one a side).
pub(crate) fn speakers(header: &Header) -> Speakers {
    use Speaker::{BackCenter, FrontCenter, FrontLeft, FrontRight, Lfe, SideLeft, SideRight};
    let (front, surround): (&[Speaker], &[Speaker]) = match header.acmod {
        1 => (&[FrontCenter], &[]),
        3 => (&[FrontLeft, FrontRight, FrontCenter], &[]),
        4 => (&[FrontLeft, FrontRight], &[BackCenter]),
        5 => (&[FrontLeft, FrontRight, FrontCenter], &[BackCenter]),
        6 => (&[FrontLeft, FrontRight], &[SideLeft, SideRight]),
        7 => (
            &[FrontLeft, FrontRight, FrontCenter],
            &[SideLeft, SideRight],
        ),
        _ => (&[FrontLeft, FrontRight], &[]),
    };
    front
        .iter()
        .chain(header.lfeon.then_some(&Lfe))
        .chain(surround)
        .copied()
        .map(Some)
        .collect()
}

/// Whether what was made of the sound of `path` before M6.853 had a Dolby Digital sound of three channels or more folded
/// to stereo because it was decoded from a raw file: a raw one, and one that was taken out of a stream into a file
/// (`crate::ts_audio`). It is made again. The answer is remembered.
#[must_use]
pub fn surrounds_were_folded(path: &Path) -> bool {
    const FACT: &str = "folded surrounds";
    let is_raw = is_raw_ac3(path);
    if !is_raw && !crate::ts_probe::looks_like_ts(path) && !crate::ts_probe::looks_like_ps(path) {
        return false;
    }
    if let Some(known) = crate::media_cache::fact(FACT, path) {
        return known == "1";
    }
    // Opened, its sound is taken out where it is read that way.
    let Ok(source) = crate::source::Source::open_audio_or_extracted(path) else {
        return false;
    };
    let surrounds = |file: &Path| {
        told(file).is_some_and(|told| told.layouts.iter().any(|(_, speakers)| speakers.len() > 2))
    };
    let answer = if is_raw {
        surrounds(path)
    } else {
        crate::ts_audio::dolby_digital_of(path, source.audio_streams())
            .iter()
            .any(|file| surrounds(file))
    };
    crate::media_cache::remember(FACT, path, if answer { "1" } else { "0" });
    answer
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

    use super::{is_raw_ac3, seconds, told};
    use craft_audio::ChannelLayout;
    use std::path::Path;

    #[test]
    fn a_file_that_is_no_ac3_is_refused() {
        let dir = disccraft_test_support::TempDir::new("rawac3").unwrap();
        let junk = dir.join("junk.ac3");
        std::fs::write(&junk, b"this is not dolby digital at all").unwrap();
        assert!(is_raw_ac3(&junk) && !is_raw_ac3(Path::new("a.wav")));
        assert!(is_raw_ac3(Path::new("a.EAC3")) && is_raw_ac3(Path::new("a.ec3")));
        assert!(seconds(&junk).is_none());
        assert!(crate::AudioReader::open(&junk).is_err());
    }

    /// A silent sound of `seconds` as Dolby Digital: stereo at 192 kbps, 5.1 at 448.
    fn coded(dir: &Path, channels: u16, seconds: u32) -> Vec<u8> {
        let wav = dir.join("made.wav");
        let data = 48_000 * seconds * u32::from(channels) * 2;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&(36 + data).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&48_000_u32.to_le_bytes());
        bytes.extend_from_slice(&(96_000 * u32::from(channels)).to_le_bytes());
        bytes.extend_from_slice(&(channels * 2).to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data.to_le_bytes());
        bytes.resize(bytes.len() + data as usize, 0);
        std::fs::write(&wav, bytes).unwrap();
        let out = dir.join("made.ac3");
        disccraft_ac3enc::encode_wav(&wav, &out).unwrap();
        std::fs::read(out).unwrap()
    }

    /// The length and the layouts of files of one kind of frame, and of one that changes from stereo to 5.1 and to
    /// another rate in the middle: its frames are counted, not its size divided by the first one's.
    #[test]
    fn a_files_frames_say_how_long_it_is_and_what_its_channels_are() {
        let dir = disccraft_test_support::TempDir::new("rawac3-told").unwrap();
        let stereo = coded(dir.path(), 2, 4);
        let five_one = coded(dir.path(), 6, 4);
        let path = dir.join("told.ac3");
        let speakers =
            |layout: ChannelLayout| -> Vec<_> { layout.speakers().into_iter().map(Some).collect() };
        let (two, six) = (
            speakers(ChannelLayout::STEREO),
            speakers(ChannelLayout::SURROUND_5_1_SIDE),
        );
        std::fs::write(&path, &five_one).unwrap();
        let alone = told(&path).unwrap();
        assert_eq!(alone.layouts, [(0, six.clone())]);
        assert_eq!(alone.samples, (five_one.len() / 1792 * 1536) as u64);
        std::fs::write(&path, [&stereo[..], &five_one, &stereo].concat()).unwrap();
        let changing = told(&path).unwrap();
        let part = (stereo.len() / 768 * 1536) as u64;
        assert_eq!(
            changing.layouts,
            [(0, two.clone()), (part, six), (part * 2, two)]
        );
        assert_eq!(changing.samples, part * 3);
        assert!((seconds(&path).unwrap() - part as f64 * 3.0 / 48_000.0).abs() < 1e-9);
    }
}
