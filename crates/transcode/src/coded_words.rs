//! M6.1073: DTS and Dolby Digital in a file of 16-bit stereo samples, as they go to a receiver over S/PDIF or stand on a
//! DTS music CD: a WAV that says PCM (or DTS), and a `.dts` copied out of one. Read as samples it is noise, at full volume.
//!
//! The words are those of the coded stream, each with its low byte first as a WAV has its samples, or the other way
//! round; on a CD each holds 14 bits of it, so that it is quieter noise where nothing decodes it. DTS's sync word says
//! which (ETSI TS 102 114 V1.4.1, 5.3 and Annex C has the 16-bit stream; the 14-bit form is the same bits in the low 14 of
//! each word). In between there may be what S/PDIF puts in front of each frame: the burst preamble of ATSC A/52A (2001),
//! Annex B (the words 0xF872 and 0x4E1F, what it is, and how many bits follow), and zeros up to the next one. What a burst
//! holds is told by the sync word behind the preamble here.

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use disccraft_psmux::es::dts::Cores;
use filmcraft_media::MediaSource;
use filmcraft_media::reader::{ByteReader, FileReader, SharedReader};

use crate::avi::read;
use crate::dts::DtsSound;
use crate::placed_sound::{PlacedSound, Run};
use crate::{Ac3Inside, Answers, TranscodeError};

/// How much of a file's silence is passed over for its first coded word, and how much is looked at from there.
const MOST_SILENCE: u64 = 64 << 20;
const LOOKED: usize = 1 << 17;
/// The frames there must be for samples to be a coded sound (of Dolby Digital fewer when the file ends).
const FRAMES: usize = 3;
/// The preamble of a burst, as words: its two sync words, what it holds, and how many bits.
const PREAMBLE: [u16; 2] = [0xF872, 0x4E1F];
const PREAMBLE_BYTES: u64 = 8;
/// A Dolby Digital burst: its 1,536 samples of 16 bits in stereo.
const AC3_SAMPLES: u64 = 1_536;
const AC3_BURST: u64 = AC3_SAMPLES * 4;
/// The samples a second of the Dolby Digital that is read: that of discs and of films.
const AC3_RATE: u32 = 48_000;

/// How the bits of a coded sound stand in words of 16 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Words {
    /// The low byte of each comes first.
    is_low_first: bool,
    /// Only the low 14 bits of each are its own.
    is_fourteen: bool,
}

/// Each way to write them, and the first two words of a DTS core frame in it.
const WAYS: [(Words, [u16; 2]); 4] = [
    (Words::new(false, false), [0x7FFE, 0x8001]),
    (Words::new(true, false), [0x7FFE, 0x8001]),
    (Words::new(false, true), [0x1FFF, 0xE800]),
    (Words::new(true, true), [0x1FFF, 0xE800]),
];

impl Words {
    const fn new(is_low_first: bool, is_fourteen: bool) -> Self {
        Self {
            is_low_first,
            is_fourteen,
        }
    }

    fn word(self, bytes: [u8; 2]) -> u16 {
        if self.is_low_first {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        }
    }
}

/// The bytes of a coded sound out of its words, piece by piece.
#[derive(Debug)]
pub(crate) struct Unpacked {
    words: Words,
    /// The last two words, each of which is taken when the two behind it are there.
    last: [Option<u16>; 2],
    /// Bits of 14-bit words not given out yet (fewer than 8), and how many.
    bits: u32,
    held: u32,
}

impl Unpacked {
    pub(crate) const fn new(words: Words) -> Self {
        Self {
            words,
            last: [None; 2],
            bits: 0,
            held: 0,
        }
    }

    /// Puts the bytes of `piece`, which starts with a whole word, behind those of `out`. `is_last`: no more comes.
    pub(crate) fn take(&mut self, piece: &[u8], is_last: bool, out: &mut Vec<u8>) {
        for bytes in piece.as_chunks::<2>().0 {
            let word = self.words.word(*bytes);
            if self.words.is_fourteen {
                self.give(Some(word), out);
            } else {
                out.extend_from_slice(&word.to_be_bytes());
            }
        }
        if is_last {
            self.give(None, out);
            self.give(None, out);
        }
    }

    /// Puts `word` behind the last two, and gives out what the 14 bits of the first of them complete.
    fn give(&mut self, word: Option<u16>, out: &mut Vec<u8>) {
        let [first, second] = self.last;
        self.last = [second, word];
        let Some(first) = first else {
            return;
        };
        // A frame starts in a word of its own: what is left of the bits before it is none of its. (Its sync word is 32
        // bits, and those of a frame that is not the last have ones behind it: the first 28 alone are also in the sound.)
        let is_start = |word: u16| word & 0x3FF0 == 0x07F0;
        if first == 0x1FFF && second == Some(0xE800) && word.is_some_and(is_start) {
            self.held = 0;
        }
        self.bits = self.bits << 14 | u32::from(first & 0x3FFF);
        self.held += 14;
        while self.held >= 8 {
            self.held -= 8;
            out.push((self.bits >> self.held & 0xFF) as u8);
        }
        self.bits &= (1 << self.held) - 1;
    }
}

/// What a coded sound is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// DTS core frames, whatever is between them.
    Dts,
    /// Dolby Digital in bursts of one length, each frame of so many bytes.
    Ac3(usize),
}

/// A coded sound in words of 16 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Coded {
    pub(crate) kind: Kind,
    pub(crate) words: Words,
    /// Where it starts and ends in the file.
    pub(crate) start: u64,
    pub(crate) end: u64,
    /// When it starts (90 kHz), by the silence in front of it.
    pub(crate) at: i64,
}

impl Coded {
    pub(crate) fn is_dts(self) -> bool {
        self.kind == Kind::Dts
    }
}

/// The coded sound in the WAV file at `path`, whose format says that it is samples or DTS. `None` for any other file.
pub(crate) fn in_wave(path: &Path) -> Option<Coded> {
    static KNOWN: Answers<(), Option<Coded>> = Answers::new();
    let look = || {
        let mut head = Vec::new();
        let _ = File::open(path)
            .ok()?
            .take(4096)
            .read_to_end(&mut head)
            .ok()?;
        if !matches!(head.get(..4), Some(b"RIFF" | b"RF64" | b"BW64")) {
            return Some(None);
        }
        let reader: SharedReader = Arc::new(FileReader::open(path).ok()?);
        Some(in_wave_of(&reader, &head))
    };
    KNOWN.of(path, (), look).flatten()
}

/// Whether the file at `path` is a WAV whose samples are coded sound (DTS or Dolby Digital): they are no PCM, whatever its
/// format says.
#[must_use]
pub fn is_coded_wave(path: &Path) -> bool {
    in_wave(path).is_some()
}

/// [`in_wave`] of the file `reader`, whose first bytes are `head`.
fn in_wave_of(reader: &SharedReader, head: &[u8]) -> Option<Coded> {
    let wave = crate::sound_containers::wave(reader, head)?;
    let number = |at: usize| Some(u16::from_le_bytes(*wave.format.get(at..)?.first_chunk()?));
    // (DTS's tag is 0x2001; PCM's 1, or an extensible format's.)
    let is_stereo = number(2) == Some(2) && number(14) == Some(16);
    let may_be = match number(0)? {
        0x2001 => true,
        1 | 0xFFFE => is_stereo,
        _ => false,
    };
    let (start, length) = wave.sound;
    let found = may_be.then(|| find(reader, start, start.checked_add(length)?))??;
    let rate = wave.format.get(4..8)?.first_chunk::<4>()?;
    let rate = i128::from(u32::from_le_bytes(*rate).max(1));
    let before = i128::from(found.start.saturating_sub(start) / 4);
    Some(Coded {
        at: i64::try_from(before * 90_000 / rate).ok()?,
        ..found
    })
}

/// The DTS in the file at `path` when it is nothing else but not the plain stream: in words with their low byte first, or
/// of 14 bits.
pub(crate) fn in_raw(path: &Path) -> Option<Coded> {
    let reader: SharedReader = Arc::new(FileReader::open(path).ok()?);
    let found = find(&reader, 0, reader.len())?;
    (found.kind == Kind::Dts && found.words != Words::new(false, false)).then_some(found)
}

/// The coded sound from `start` to `end` in `reader`, when the first thing there that is not silence is one.
fn find(reader: &SharedReader, start: u64, end: u64) -> Option<Coded> {
    let end = end.min(reader.len());
    let mut at = start;
    let looked = loop {
        let length = usize::try_from(end.checked_sub(at)?.min(LOOKED as u64)).ok()?;
        let piece = read(reader, at, length)?;
        if let Some(first) = piece.iter().position(|byte| *byte != 0) {
            at = at.checked_add(first as u64 & !1)?;
            let length = end.checked_sub(at)?.min(LOOKED as u64);
            break read(reader, at, usize::try_from(length).ok()?)?;
        }
        at = at.checked_add(length as u64)?;
        if length < 2 || at.saturating_sub(start) > MOST_SILENCE {
            return None;
        }
    };
    let is_all = at.saturating_add(looked.len() as u64) >= end;
    WAYS.iter().find_map(|(words, sync)| {
        let place = |wanted: [u16; 2]| {
            let mut pairs = looked.as_chunks::<2>().0.windows(2);
            let is_it = |pair: &[[u8; 2]]| {
                let mut each = pair.iter().zip(wanted);
                each.all(|(bytes, word)| words.word(*bytes) == word)
            };
            pairs.position(is_it).map(|word| word * 2)
        };
        let coded = |kind: Kind, place: usize| Coded {
            kind,
            words: *words,
            start: at.saturating_add(place as u64),
            end,
            at: 0,
        };
        let place_of_dts = || {
            let place = place(*sync)?;
            let mut bytes = Vec::new();
            Unpacked::new(*words).take(looked.get(place..)?, is_all, &mut bytes);
            let frames = Cores::default().take(&bytes, None);
            let (_, first) = frames.first()?;
            let _ = DtsSound::of(first)?;
            (frames.len() >= FRAMES).then(|| coded(Kind::Dts, place))
        };
        let place_of_ac3 = || {
            let place = place(PREAMBLE)?;
            let bursts = Bursts {
                reader: reader.clone(),
                start: at.checked_add(place as u64)?,
                words: *words,
                frame: 0,
                count: u64::MAX,
            };
            let head = bursts.payload(0, 8)?;
            let header = craft_audio::ac3::parse_header(&head).ok()?;
            let follows = |number: u64| {
                let start = number
                    .checked_mul(AC3_BURST)
                    .and_then(|far| far.checked_add(bursts.start));
                // (Behind the end of the file: none is expected there.)
                start.is_none_or(|start| start.saturating_add(PREAMBLE_BYTES + 8) > end)
                    || bursts
                        .payload(number, 2)
                        .is_some_and(|sync| sync == [0x0B, 0x77])
            };
            let is_one = header.sample_rate == AC3_RATE
                && !header.is_eac3()
                && (header.frame_bytes as u64) <= AC3_BURST - PREAMBLE_BYTES;
            (is_one && (1..FRAMES as u64).all(follows))
                .then(|| coded(Kind::Ac3(header.frame_bytes), place))
        };
        place_of_dts().or_else(|| (!words.is_fourteen).then(place_of_ac3)?)
    })
}

/// The WAV file at `path`, called `name`, when its samples are Dolby Digital: that sound. `None` for any other file.
///
/// # Errors
///
/// When they are DTS, which is not decoded.
pub(crate) fn open(
    name: &str,
    path: &Path,
    reader: &SharedReader,
) -> Result<Option<Arc<dyn MediaSource>>, TranscodeError> {
    let Some(coded) = in_wave(path) else {
        return Ok(None);
    };
    let Some(bursts) = Bursts::of(reader, coded) else {
        let message = format!("{}: its DTS sound is not decoded", path.display());
        return Err(TranscodeError::Unsupported(message));
    };
    let count = bursts.count;
    let opened = crate::sound_file::open_part(name, Arc::new(bursts), "ac3")
        .map_err(|error| TranscodeError::Decode(format!("{}: {error}", path.display())))?;
    let runs = [Run {
        at: coded.at,
        frame: 0,
    }];
    let placed = PlacedSound::new(opened.0, &runs, count, 0);
    Ok(placed.map(|sound| Arc::new(sound) as Arc<dyn MediaSource>))
}

/// The Dolby Digital of the WAV file at `path`, its frames one after the other in a file of their own. `None` for any other
/// file, and when they are not all alike.
pub(crate) fn taken_out(path: &Path) -> Option<Ac3Inside> {
    static KNOWN: Answers<(), Option<Ac3Inside>> = Answers::new();
    /// One at a time, so two callers do not write the same file.
    static TAKING: Mutex<()> = Mutex::new(());
    let coded = in_wave(path).filter(|coded| !coded.is_dts())?;
    let _held = TAKING.lock().unwrap_or_else(PoisonError::into_inner);
    let take = || {
        let reader: SharedReader = Arc::new(FileReader::open(path).ok()?);
        let bursts = Bursts::of(&reader, coded)?;
        let out = crate::ts_audio::file_for(path, "wave", 0, "ac3")?;
        let partial = out.with_extension("ac3.part");
        let written = bursts.write(&partial);
        if written != Some(true) || fs::rename(&partial, &out).is_err() {
            let _ = fs::remove_file(&partial);
            return written.map(|_| None);
        }
        let bits = (bursts.frame as u64).checked_mul(8 * u64::from(AC3_RATE))? / AC3_SAMPLES;
        Some(Some(Ac3Inside {
            path: out,
            bytes: bursts.len(),
            delay: coded.at,
            bit_rate: u32::try_from(bits).ok()?,
            sample_rate: AC3_RATE,
        }))
    };
    let known = KNOWN.of(path, (), take)??;
    // (The file may have been cleared away since.)
    if known.path.is_file() {
        return Some(known);
    }
    take()?
}

/// The frames of Dolby Digital in bursts, one after the other.
struct Bursts {
    reader: SharedReader,
    /// Where the first burst is.
    start: u64,
    words: Words,
    /// The bytes of a frame, and how many there are.
    frame: usize,
    count: u64,
}

impl Bursts {
    /// Those of `coded` in `reader`; `None` when it is DTS.
    fn of(reader: &SharedReader, coded: Coded) -> Option<Self> {
        let Kind::Ac3(frame) = coded.kind else {
            return None;
        };
        // (The last burst may end with its frame.)
        let least = PREAMBLE_BYTES.checked_add(frame as u64)?;
        let length = coded.end.checked_sub(coded.start)?;
        Some(Self {
            reader: reader.clone(),
            start: coded.start,
            words: coded.words,
            frame,
            count: length.checked_sub(least)? / AC3_BURST + 1,
        })
    }

    /// Writes its frames into `out`. Whether they are all there and made the same way; `None` when they cannot be read or
    /// written.
    fn write(&self, out: &Path) -> Option<bool> {
        let mut writer = BufWriter::with_capacity(1 << 20, File::create(out).ok()?);
        let mut form = None;
        for number in 0..self.count {
            let Some(frame) = self.payload(number, self.frame) else {
                return Some(false);
            };
            let is_whole = crate::bd_ac3::unit_frames(&frame).len() == 1;
            let own = crate::bd_ac3::stream_form(&frame);
            if !is_whole || *form.get_or_insert(own) != own {
                return Some(false);
            }
            writer.write_all(&frame).ok()?;
        }
        writer.flush().ok()?;
        Some(true)
    }

    /// The first `length` bytes behind the preamble of the burst `number`; `None` where there is none.
    fn payload(&self, number: u64, length: usize) -> Option<Vec<u8>> {
        let at = number.checked_mul(AC3_BURST)?.checked_add(self.start)?;
        let whole = length
            .checked_next_multiple_of(2)?
            .checked_add(PREAMBLE_BYTES as usize)?;
        let burst = read(&self.reader, at, whole)?;
        let mut words = burst
            .as_chunks::<2>()
            .0
            .iter()
            .map(|bytes| self.words.word(*bytes));
        let starts = words.next() == Some(PREAMBLE[0]) && words.next() == Some(PREAMBLE[1]);
        starts.then(|| {
            words
                .skip(2)
                .flat_map(u16::to_be_bytes)
                .take(length)
                .collect()
        })
    }
}

impl ByteReader for Bursts {
    fn len(&self) -> u64 {
        self.count.saturating_mul(self.frame as u64)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let end = offset.checked_add(buf.len() as u64);
        if end.is_none_or(|end| end > self.len()) {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let frame = self.frame.max(1) as u64;
        let (mut number, mut from) = (offset / frame, (offset % frame) as usize);
        let mut rest = buf;
        while !rest.is_empty() {
            let (piece, behind) =
                rest.split_at_mut(rest.len().min(self.frame.saturating_sub(from)));
            // (A burst that is not there is silence: no frame decodes.)
            let payload = self.payload(number, from.saturating_add(piece.len()));
            match payload.as_deref().and_then(|payload| payload.get(from..)) {
                Some(bytes) if bytes.len() == piece.len() => piece.copy_from_slice(bytes),
                _ => piece.fill(0),
            }
            rest = behind;
            (number, from) = (number.saturating_add(1), 0);
            if self.frame == 0 {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::*;
    use crate::dts::{DtsClip, dts_seconds, dts_sound, write_dts};
    use disccraft_psmux::es::dts;
    use disccraft_test_support::TempDir;
    use std::path::PathBuf;
    use std::process::Command;

    /// A second of noise as DTS at 48 kHz (no two frames are alike) and a second of tones as Dolby Digital (5.1, 448 kbit/s),
    /// each a file of its frames; `None` without ffmpeg.
    fn material(dir: &TempDir) -> Option<(Vec<Vec<u8>>, Vec<u8>)> {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("skipped: no ffmpeg");
            return None;
        };
        let tones = "0.5*sin(2*PI*1000*t)*lt(mod(t,0.5),0.1)";
        let tones = format!("aevalsrc='{}':c=5.1:s=48000:d=1", [tones; 6].join("|"));
        let noise = "anoisesrc=r=48000:d=1:a=0.3:seed=5";
        let codings: [(&str, &str, &[&str]); 2] = [
            (
                "s.dts",
                noise,
                &["-ac", "2", "-c:a", "dca", "-strict", "-2", "-b:a", "768k"],
            ),
            ("s.ac3", &tones, &["-c:a", "ac3", "-b:a", "448k"]),
        ];
        for (name, source, coding) in codings {
            let made = Command::new(&ffmpeg)
                .args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i", source])
                .args(coding)
                .arg(dir.join(name))
                .status()
                .unwrap();
            assert!(made.success(), "{name}");
        }
        let stream = fs::read(dir.join("s.dts")).unwrap();
        let mut frames = Vec::new();
        let mut rest = &stream[..];
        while let Some((_, length)) = dts::frame_form(rest) {
            let (frame, behind) = rest.split_at(length);
            frames.push(frame.to_vec());
            rest = behind;
        }
        assert_eq!(frames.len(), 94);
        Some((frames, fs::read(dir.join("s.ac3")).unwrap()))
    }

    /// `bytes` as words of 16 bits.
    fn in_words(bytes: &[u8], words: Words) -> Vec<u8> {
        let mut out = Vec::new();
        let mut put = |word: u16| {
            out.extend_from_slice(&if words.is_low_first {
                word.to_le_bytes()
            } else {
                word.to_be_bytes()
            });
        };
        if words.is_fourteen {
            // Each group of 14 bits as a signed number.
            let bit = |at: usize| bytes.get(at / 8).map_or(0, |byte| byte >> (7 - at % 8) & 1);
            for first in (0..bytes.len() * 8).step_by(14) {
                let word =
                    (first..first + 14).fold(0u16, |word, at| word << 1 | u16::from(bit(at)));
                put(if word & 0x2000 == 0 {
                    word
                } else {
                    word | 0xC000
                });
            }
        } else {
            for pair in bytes.chunks(2) {
                put(u16::from_be_bytes([
                    pair[0],
                    pair.get(1).copied().unwrap_or(0),
                ]));
            }
        }
        out
    }

    /// `frame` as S/PDIF has it: behind a preamble, and with zeros up to `length` bytes.
    fn burst(frame: &[u8], kind: u16, length: usize) -> Vec<u8> {
        let words = [PREAMBLE[0], PREAMBLE[1], kind, frame.len() as u16 * 8];
        let mut out = in_words(
            &words.map(u16::to_be_bytes).concat(),
            Words::new(true, false),
        );
        out.extend(in_words(frame, Words::new(true, false)));
        out.resize(length, 0);
        out
    }

    /// A WAV file of `samples` at 48 kHz, 16 bits in stereo, whose format has the tag `tag`.
    fn wave(dir: &TempDir, name: &str, tag: u16, samples: &[u8]) -> PathBuf {
        let mut format = Vec::new();
        for word in [tag, 2] {
            format.extend_from_slice(&word.to_le_bytes());
        }
        for number in [48_000_u32, 192_000, 0x0010_0004] {
            format.extend_from_slice(&number.to_le_bytes());
        }
        let size = samples.len() as u32;
        let chunks = [
            b"WAVEfmt ",
            &16_u32.to_le_bytes()[..],
            &format,
            b"data",
            &size.to_le_bytes(),
            samples,
        ];
        let path = dir.join(name);
        fs::write(
            &path,
            [b"RIFF", &(size + 36).to_le_bytes()[..], &chunks.concat()].concat(),
        )
        .unwrap();
        path
    }

    /// M6.1073: DTS in a WAV that says it is PCM is found however its bits stand in the samples, with and without what S/PDIF
    /// puts around it, and its frames come out as they went in, each when it is heard.
    #[test]
    fn dts_in_a_wave_is_dts() {
        let dir = TempDir::new("dts-wave").unwrap();
        let Some((frames, _)) = material(&dir) else {
            return;
        };
        let plain = |words: Words| -> Vec<u8> {
            let each = frames.iter().map(|frame| {
                let mut frame = in_words(frame, words);
                frame.resize(2_048, 0);
                frame
            });
            each.collect::<Vec<_>>().concat()
        };
        let bursts: Vec<Vec<u8>> = frames.iter().map(|frame| burst(frame, 11, 2_048)).collect();
        // Half a second of silence.
        let silence = vec![0; 96_000];
        let forms = [
            ("spdif", 1, bursts.concat(), 0),
            ("tagged", 0x2001, bursts.concat(), 0),
            ("late", 1, [silence, bursts.concat()].concat(), 45_000),
            ("low first", 1, plain(Words::new(true, false)), 0),
            ("high first", 1, plain(Words::new(false, false)), 0),
            ("14 bits", 1, plain(Words::new(true, true)), 0),
            ("14 bits, high first", 1, plain(Words::new(false, true)), 0),
        ];
        for (name, tag, samples, at) in forms {
            let path = wave(&dir, &format!("{name}.wav"), tag, &samples);
            assert!(is_coded_wave(&path), "{name}");
            assert_eq!(crate::undecoded_sound(&path, 0).as_deref(), Some("DTS"));
            assert!(crate::probe_audio_seconds(&path).is_err(), "{name}");
            let sound = dts_sound(&path, 0).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(sound.problem(), None, "{name}");
            assert_eq!(sound.frame_bytes, frames[0].len(), "{name}");
            let seconds = dts_seconds(&path).unwrap();
            let expected = at as f64 / 90_000.0 + 94.0 * 512.0 / 48_000.0;
            assert!((seconds - expected).abs() < 1e-4, "{name}: {seconds}");
            let clip = DtsClip {
                path: &path,
                stream: 0,
                at: 0,
                from: at,
                to: None,
                moved: None,
            };
            let out = dir.join("out.dts");
            // (Behind its preamble: two samples later.)
            assert!(
                (0..=4).contains(&write_dts(&[clip], &out).unwrap()),
                "{name}"
            );
            assert!(fs::read(&out).unwrap() == frames.concat(), "{name}");
        }
        // A DTS file in other words than the plain stream's.
        let path = dir.join("swapped.dts");
        fs::write(&path, plain(Words::new(true, false))).unwrap();
        assert_eq!(dts_sound(&path, 0).map(|sound| sound.problem()), Some(None));
    }

    /// M6.1073: words of 14 bits are put together as they are, also where the sound has the first 28 bits of the sync word
    /// in it; behind a frame that ends inside a word, the next one starts in its own.
    #[test]
    fn words_of_14_bits_are_put_together() {
        let words = Words::new(true, true);
        let frame = [&[0x7F, 0xFE, 0x80, 0x01, 0xFC, 0x3C][..], &[0x5A; 1_000]].concat();
        // (They start a word, and no byte.)
        let mut sound = frame.clone();
        let inside = 14 * 21;
        for (at, bit) in (inside..).zip(
            [0x1FFF_u16, 0x2800, 0x0180]
                .iter()
                .flat_map(|word| (0..14).map(move |bit| word >> (13 - bit) & 1)),
        ) {
            let mask = 0x80 >> (at % 8);
            sound[at / 8] = sound[at / 8] & !mask | if bit == 1 { mask } else { 0 };
        }
        let one = in_words(&sound, words);
        assert_eq!(one[42..48], [0xFF, 0x1F, 0x00, 0xE8, 0x80, 0x01]);
        let file = [&one[..], &one].concat();
        for length in [2, 46, 1 << 20] {
            let mut unpacked = Unpacked::new(words);
            let mut out = Vec::new();
            for piece in file.chunks(length) {
                unpacked.take(piece, false, &mut out);
            }
            unpacked.take(&[], true, &mut out);
            assert!(out.starts_with(&sound), "{length}");
            // (What is left of the last word.)
            let second = sound.len().div_ceil(7) * 7;
            assert!(
                (second - 2..=second + 2).any(|at| out[at..].starts_with(&sound)),
                "{length}"
            );
        }
    }

    /// M6.1073: a DTS-HD file is its core: the frames in it, and as long as they are, whatever else it has.
    #[test]
    fn a_dts_hd_file_is_its_core() {
        let dir = TempDir::new("dts-hd").unwrap();
        let Some((frames, _)) = material(&dir) else {
            return;
        };
        // What says what the file is, and behind each frame an extension, here of other lengths than the frames.
        let mut bytes = [b"DTSHDHDR", &16_u64.to_be_bytes()[..], &[7; 16]].concat();
        bytes.extend_from_slice(b"STRMDATA");
        bytes.extend_from_slice(&1_000_000_u64.to_be_bytes());
        for (number, frame) in frames.iter().enumerate() {
            bytes.extend_from_slice(frame);
            bytes.extend(vec![0x11; 1_000 + number * 4]);
        }
        for name in ["film.dtshd", "film.DTSMA"] {
            let path = dir.join(name);
            fs::write(&path, &bytes).unwrap();
            assert_eq!(crate::undecoded_file(&path), Some("DTS"), "{name}");
            let sound = dts_sound(&path, 0).unwrap();
            assert_eq!(sound.problem(), None, "{name}");
            let seconds = dts_seconds(&path).unwrap();
            assert!(
                (seconds - 94.0 * 512.0 / 48_000.0).abs() < 1e-4,
                "{seconds}"
            );
            let clip = DtsClip {
                path: &path,
                stream: 0,
                at: 0,
                from: 0,
                to: None,
                moved: None,
            };
            let out = dir.join("out.dts");
            assert_eq!(write_dts(&[clip], &out).unwrap(), 0, "{name}");
            assert!(fs::read(&out).unwrap() == frames.concat(), "{name}");
        }
    }

    /// M6.1073: Dolby Digital in a WAV that says it is PCM is decoded, each sound at its time, and goes on a disc frame by
    /// frame.
    #[test]
    fn dolby_digital_in_a_wave_is_decoded() {
        let dir = TempDir::new("ac3-wave").unwrap();
        let Some((_, stream)) = material(&dir) else {
            return;
        };
        let frames: Vec<&[u8]> = stream.chunks(1_792).collect();
        let bursts: Vec<Vec<u8>> = frames.iter().map(|frame| burst(frame, 1, 6_144)).collect();
        let path = wave(
            &dir,
            "late.wav",
            1,
            &[vec![0; 96_000], bursts.concat()].concat(),
        );
        assert!(is_coded_wave(&path));
        assert_eq!(crate::undecoded_sound(&path, 0), None);
        assert_eq!(dts_sound(&path, 0), None);
        assert_eq!(crate::converted_channels(&path, 0), 6);
        let length = 0.5 + frames.len() as f64 * 1_536.0 / 48_000.0;
        let seconds = crate::probe_audio_seconds(&path).unwrap();
        assert!((seconds - length).abs() < 1e-3, "{seconds}");
        // As it decodes from a file of its own, half a second later.
        let source = |path: &Path| crate::source::Source::open_audio(path).unwrap().media();
        let own = source(&dir.join("s.ac3")).audio(0, 40_000, 48_000).unwrap();
        let waved = source(&path).audio(0, 64_000, 48_000).unwrap();
        assert_eq!(waved.channels.len(), 6);
        for (own, waved) in own.channels.iter().zip(&waved.channels) {
            assert!(waved[..24_000].iter().all(|sample| *sample == 0.0));
            assert!(waved[24_000..] == own[..]);
        }
        let taken = crate::ac3_inside(&path, 0).unwrap();
        assert_eq!((taken.delay, taken.bit_rate), (45_000, 448_000));
        assert!(fs::read(&taken.path).unwrap() == stream);
        // A damaged frame: what is there is played, and the disc gets it converted.
        let mut damaged = bursts.concat();
        damaged[3 * 6_144 + 500] ^= 0x55;
        let path = wave(&dir, "damaged.wav", 1, &damaged);
        assert!(is_coded_wave(&path));
        assert!(source(&path).audio(0, 48_000, 48_000).is_ok());
        assert_eq!(crate::ac3_inside(&path, 0), None);
    }

    /// M6.1073: samples are samples: silence, square waves at the sync words' values, and what is no more than the start of
    /// a coded sound.
    #[test]
    fn samples_are_no_coded_sound() {
        let dir = TempDir::new("no-coded-wave").unwrap();
        let square = |values: [i16; 4]| -> Vec<u8> {
            let wave = values.iter().flat_map(|value| value.to_le_bytes());
            wave.collect::<Vec<u8>>().repeat(20_000)
        };
        let mut noise = 1_u32;
        let mut noise = || {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (noise >> 24) as u8
        };
        let forms: [(&str, Vec<u8>); 7] = [
            ("empty", Vec::new()),
            ("silence", vec![0; 300_000]),
            ("loud", square([0x7FFE, -0x7FFF, 0x7FFE, -0x7FFF])),
            ("square", square([0x7FFE, 0x7FFE, -0x7FFF, -0x7FFF])),
            ("quieter", square([0x1FFF, -0x1800, 0x1FFF, -0x1800])),
            ("preamble", square([-0x078E, 0x4E1F, 0x770B, 0x0B77])),
            ("noise", (0..300_000).map(|_| noise()).collect()),
        ];
        for (name, samples) in &forms {
            for tag in [1, 0x2001] {
                let path = wave(&dir, &format!("{name} {tag}.wav"), tag, samples);
                assert!(!is_coded_wave(&path), "{name}");
                assert_eq!(dts_seconds(&path), None, "{name}");
            }
        }
        // Cut anywhere, a burst or a frame does no harm.
        let mut head = burst(&[0x0B, 0x77, 0, 0, 0x1E, 0x40, 0xE1], 1, 6_144);
        head.extend(in_words(&[0x7F, 0xFE, 0x80, 0x01, 0xFC, 0x3C], WAYS[1].0));
        for end in (0..head.len())
            .step_by(97)
            .chain([head.len() - 1, head.len()])
        {
            let path = wave(&dir, &format!("cut {end}.wav"), 1, &head[..end]);
            let _ = (is_coded_wave(&path), dts_seconds(&path));
            let _ = (
                crate::ac3_inside(&path, 0),
                crate::undecoded_sound(&path, 0),
            );
        }
    }
}
