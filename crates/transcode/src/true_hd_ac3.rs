//! M6.1072: the Dolby Digital of a transport stream's Dolby TrueHD. DiscCraft has no decoder for TrueHD, but a Blu-ray's
//! carries Dolby Digital on the same PID ([`crate::bd_ac3`]), and the films people copy out of one (`.m2ts`, `.ts`) keep
//! it: its frames are taken out into a file of their own, which is read in the stream's place, so the film has its sound.
//!
//! Which packets carry it only their contents tell, so all of the stream is read for it: once, when the sound is asked for
//! the first time. The file is kept where the other sound taken out of transport streams is ([`crate::ts_audio`]).

use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use craft_media::mpegts::StreamId;

use crate::bd_ac3::{stream_form, unit_frames};
use crate::near_units::NearUnits;
use crate::placed_sound::{FrameLength, PlacedSound, Run, runs};
use crate::undecoded::Carried;
use crate::{Answers, ts_streams};

/// Audio samples of a syncframe.
const SAMPLES: u32 = 1_536;
/// Far more than the bytes of a PES packet with such a frame.
const MOST_PES: usize = 1 << 16;
/// The most bytes taken out: more than three hours at 640 kbit/s.
const MOST_BYTES: u64 = 4 << 30;

/// The Dolby Digital beside a Dolby TrueHD stream, by its first frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ac3Sound {
    pub(crate) sample_rate: u32,
    pub(crate) channels: u8,
    /// Bits a second.
    bit_rate: u32,
}

impl Ac3Sound {
    /// Of the packetized elementary stream packet `pes`, when its payload is Dolby Digital frames.
    fn of_pes(pes: &[u8]) -> Option<Self> {
        let frames = ts_streams::pes_payload(pes)?;
        let (first, _) = unit_frames(frames).into_iter().next()?;
        let header = craft_audio::ac3::parse_header(frames.get(first)?).ok()?;
        let bits = u64::try_from(header.frame_bytes).ok()?.checked_mul(8)?;
        let bits = bits.checked_mul(u64::from(header.sample_rate))?;
        Some(Self {
            sample_rate: header.sample_rate,
            channels: u8::try_from(crate::raw_ac3::speakers(&header).len()).ok()?,
            bit_rate: u32::try_from(bits / u64::from(SAMPLES)).ok()?,
        })
    }

    /// As a remembered fact.
    pub(crate) fn told(self) -> String {
        format!("{},{},{}", self.sample_rate, self.channels, self.bit_rate)
    }

    /// [`told`](Self::told) read back.
    pub(crate) fn heard(told: &str) -> Option<Self> {
        let mut parts = told.split(',');
        Some(Self {
            sample_rate: parts.next()?.parse().ok()?,
            channels: parts.next()?.parse().ok()?,
            bit_rate: parts.next()?.parse().ok()?,
        })
    }
}

/// The Dolby Digital on `pid` in a file's `head` of transport packets laid out as `layout` says.
pub(crate) fn in_head(head: &[u8], layout: (usize, usize), pid: u16) -> Option<Ac3Sound> {
    let mut pes: Option<Vec<u8>> = None;
    for packet in ts_streams::packets(head, layout) {
        let Some((_, bytes)) = ts_streams::payload(packet).filter(|(of, _)| *of == pid) else {
            continue;
        };
        if packet.get(1).is_some_and(|flags| flags & 0x40 != 0) {
            let sound = pes.replace(bytes.to_vec());
            if let Some(sound) = sound.and_then(|pes| Ac3Sound::of_pes(&pes)) {
                return Some(sound);
            }
        } else if let Some(pes) = pes.as_mut().filter(|pes| pes.len() < MOST_PES) {
            pes.extend_from_slice(bytes);
        }
    }
    None
}

/// Frames taken out into a file of their own.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TakenOut {
    path: PathBuf,
    frames: u64,
    /// When they are heard.
    runs: Vec<Run>,
    /// When the video starts (90 kHz).
    video_start: Option<i64>,
    /// Whether they are all made the same way.
    is_one_form: bool,
}

impl TakenOut {
    /// When time 0 of the file's sound is: with the first picture (without one: with the sound).
    fn start(&self) -> i64 {
        self.video_start
            .or_else(|| self.runs.first().map(|run| run.at))
            .unwrap_or(0)
    }

    /// As a remembered fact.
    fn told(&self) -> String {
        let runs: Vec<String> = self
            .runs
            .iter()
            .map(|run| format!("{},{}", run.at, run.frame))
            .collect();
        let start = self.video_start.map(|start| start.to_string());
        format!(
            "{};{};{};{}",
            self.frames,
            u8::from(self.is_one_form),
            start.unwrap_or_default(),
            runs.join("|")
        )
    }

    /// [`told`](Self::told) read back, of the file `path`.
    fn heard(told: &str, path: PathBuf) -> Option<Self> {
        let mut parts = told.split(';');
        let frames = parts.next()?.parse().ok()?;
        let is_one_form = parts.next()? == "1";
        let video_start = parts.next()?.parse().ok();
        let runs: Option<Vec<Run>> = parts
            .next()?
            .split('|')
            .map(|run| {
                let (at, frame) = run.split_once(',')?;
                Some(Run {
                    at: at.parse().ok()?,
                    frame: frame.parse().ok()?,
                })
            })
            .collect();
        Some(Self {
            path,
            frames,
            runs: runs?,
            video_start,
            is_one_form,
        })
    }
}

/// The Dolby Digital on `pid` of the transport stream at `path`, taken out. The first time, all of the file is read.
fn taken_out(path: &Path, pid: u16) -> Option<TakenOut> {
    static KNOWN: Answers<u16, TakenOut> = Answers::new();
    /// One at a time, so two callers do not write the same file.
    static TAKING: Mutex<()> = Mutex::new(());
    let _held = TAKING.lock().unwrap_or_else(PoisonError::into_inner);
    let fact = format!("ac3 beside truehd {pid}");
    let out = crate::ts_audio::file_for(path, "true-hd", usize::from(pid), "ac3")?;
    let take = || {
        let told = crate::media_cache::fact(&fact, path).filter(|_| out.is_file());
        if let Some(known) = told.and_then(|told| TakenOut::heard(&told, out.clone())) {
            return Some(known);
        }
        let partial = out.with_extension("ac3.part");
        let written = take_out(path, pid, &partial);
        let Some(written) = written.filter(|_| fs::rename(&partial, &out).is_ok()) else {
            let _ = fs::remove_file(&partial);
            return None;
        };
        let taken = TakenOut {
            path: out.clone(),
            ..written
        };
        crate::media_cache::remember(&fact, path, &taken.told());
        Some(taken)
    };
    // (The file may have been cleared away since.)
    let known = KNOWN.of(path, pid, take)?;
    if known.path.is_file() {
        return Some(known);
    }
    take()
}

/// Writes the frames on `pid` of the transport stream at `path` into `out`, from the one that is heard with the first
/// picture on.
fn take_out(path: &Path, pid: u16, out: &Path) -> Option<TakenOut> {
    let (source, file) = crate::ts_index::open(path)?;
    let stream = file
        .streams
        .iter()
        .position(|stream| matches!(stream.id, StreamId::Pid(found) if found == pid))?;
    let units = &file.streams.get(stream)?.units;
    let video_start = crate::leading::video_start_90k(&file);
    let mut writer = BufWriter::with_capacity(1 << 20, fs::File::create(out).ok()?);
    let mut read = NearUnits::new(&source, &file, stream);
    let mut times = Vec::new();
    let mut form = None;
    let (mut is_one_form, mut bytes, mut next) = (true, 0_u64, None::<i64>);
    let mut length = FrameLength::of_ticks(0);
    for (number, unit) in units.iter().enumerate() {
        // (A unit that cannot be read leaves a gap, as a lost packet does.)
        let payload = read.read(number).unwrap_or_default();
        let frames = unit_frames(&payload);
        if frames.is_empty() {
            continue;
        }
        let mut time = unit.pts.or(next);
        for (place, ticks) in frames {
            let frame = payload.get(place)?;
            let at = time;
            time = at.and_then(|at| at.checked_add(ticks));
            let is_before = |start: i64| at.is_none_or(|at| at < start.saturating_sub(ticks / 2));
            if video_start.is_some_and(is_before) {
                continue;
            }
            if times.is_empty() {
                let header = craft_audio::ac3::parse_header(frame).ok()?;
                length = FrameLength {
                    samples: i64::from(SAMPLES),
                    rate: i64::from(header.sample_rate),
                };
            }
            let own = stream_form(frame);
            is_one_form &= *form.get_or_insert(own) == own;
            bytes = bytes.checked_add(u64::try_from(frame.len()).ok()?)?;
            if bytes > MOST_BYTES {
                return None;
            }
            writer.write_all(frame).ok()?;
            times.push(at);
        }
        next = time;
    }
    writer.flush().ok()?;
    (!times.is_empty()).then(|| TakenOut {
        path: out.to_path_buf(),
        frames: u64::try_from(times.len()).unwrap_or(u64::MAX),
        runs: runs(&times, length),
        video_start,
        is_one_form,
    })
}

/// The Dolby Digital on `pid` of the transport stream at `path`, each part of it where the stream has it.
pub(crate) fn placed(path: &Path, pid: u16) -> Option<PlacedSound> {
    let taken = taken_out(path, pid)?;
    let media = crate::source::Source::open_audio(&taken.path).ok()?.media();
    PlacedSound::new(media, &taken.runs, taken.frames, taken.start())
}

/// Dolby Digital taken out of a file for a disc, which carries its frames as they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ac3Inside {
    /// The file its frames are in, one after the other.
    pub path: PathBuf,
    /// The bytes of that file.
    pub bytes: u64,
    /// How long after the first picture the first of them starts (90 kHz).
    pub delay: i64,
    /// Bits a second.
    pub bit_rate: u32,
    /// Samples a second.
    pub sample_rate: u32,
}

/// The sound stream `stream` (as DiscCraft numbers them) of the transport stream at `path`, when it is the Dolby Digital of
/// a Dolby TrueHD stream and a disc can take its frames as they are: all alike, and none missing; or (M6.1073) that of a WAV
/// file. The first time, all of the file is read for it.
#[must_use]
pub fn ac3_inside(path: &Path, stream: usize) -> Option<Ac3Inside> {
    if let Some(sound) = crate::coded_words::taken_out(path).filter(|_| stream == 0) {
        return Some(sound);
    }
    let own = crate::undecoded::listed_sound(path);
    if !own
        .iter()
        .any(|(_, carried)| matches!(carried, Carried::Ac3(_)))
    {
        return None;
    }
    let before = crate::audio_stream_count(path).checked_sub(own.len())?;
    let Some((pid, Carried::Ac3(sound))) = own.get(stream.checked_sub(before)?) else {
        return None;
    };
    let taken = taken_out(path, *pid)?;
    let [run] = *taken.runs else {
        return None;
    };
    let delay = run.at.checked_sub(taken.start())?.max(0);
    (taken.is_one_form && run.frame == 0).then_some(())?;
    Some(Ac3Inside {
        bytes: fs::metadata(&taken.path).ok()?.len(),
        path: taken.path,
        delay,
        bit_rate: sound.bit_rate,
        sample_rate: sound.sample_rate,
    })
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
    use disccraft_test_support::TempDir;
    use disccraft_test_support::m2ts::{Pes, m2ts};
    use std::process::Command;

    /// An AC-3 frame of 48 kHz in 90 kHz ticks.
    const FRAME: i64 = 2_880;
    const TRUE_HD: u16 = 0x1100;

    /// Four seconds of a picture with Dolby TrueHD and Dolby Digital (5.1, a tenth of a second of a tone each second) in
    /// streams of their own, as ffmpeg has them in a transport stream: the PES packets of each.
    fn material(dir: &TempDir) -> Option<(Vec<Pes>, Vec<Pes>, Vec<Pes>)> {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("skipped: no ffmpeg");
            return None;
        };
        let tone = "0.5*sin(2*PI*1000*t)*lt(mod(t,1),0.1)";
        let tone = format!("aevalsrc='{}':c=5.1:s=48000:d=4", [tone; 6].join("|"));
        let file = dir.join("two.ts");
        let made = Command::new(ffmpeg)
            .args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i"])
            .args(["testsrc2=s=320x240:r=25:d=4", "-f", "lavfi", "-i", &tone])
            .args(["-map", "0", "-map", "1", "-map", "1", "-c:v", "mpeg2video"])
            .args(["-bf", "0", "-c:a:0", "truehd", "-strict", "-2"])
            .args(["-c:a:1", "ac3", "-b:a:1", "448k"])
            .arg(&file)
            .status()
            .unwrap();
        assert!(made.success());
        let (source, index) = crate::ts_index::open(&file).unwrap();
        let stream = |number: usize, pid: u16, stream_id: u8| -> Vec<Pes> {
            let units = index.streams[number].units.iter().enumerate();
            let mut read = NearUnits::new(&source, &index, number);
            units
                .map(|(unit, about)| Pes {
                    pid,
                    stream_id,
                    extension: None,
                    pts: about.pts.map(|pts| u64::try_from(pts).unwrap()),
                    payload: read.read(unit).unwrap(),
                })
                .collect()
        };
        let sounds = (stream(1, TRUE_HD, 0xBD), stream(2, TRUE_HD, 0xBD));
        Some((stream(0, 0x1011, 0xE0), sounds.0, sounds.1))
    }

    /// The packets of `streams` in the order of their times, as a film's, with these stream types.
    fn film(dir: &TempDir, name: &str, types: &[(u16, u8)], streams: &[&[Pes]]) -> PathBuf {
        let mut packets = streams.concat();
        packets.sort_by_key(|pes| pes.pts);
        let path = dir.join(name);
        fs::write(&path, m2ts(types, &packets)).unwrap();
        path
    }

    /// When the tones of the sound `stream` of `path` start, in seconds.
    fn tones(path: &Path, stream: usize) -> Vec<f64> {
        let source = crate::source::Source::open(path)
            .unwrap()
            .with_stream(stream);
        let sound = source.audio(0, 48_000 * 4, 48_000).unwrap();
        let samples = sound.channels[0].clone();
        let mut starts = Vec::new();
        let mut quiet = 4_800;
        for (number, sample) in samples.iter().enumerate() {
            if sample.abs() < 0.05 {
                quiet += 1;
            } else {
                if quiet >= 4_800 {
                    starts.push(number as f64 / 48_000.0);
                }
                quiet = 0;
            }
        }
        starts
    }

    fn assert_near(found: &[f64], expected: &[f64], what: &str) {
        let is_near = |(found, expected): (&f64, &f64)| (found - expected).abs() < 0.003;
        assert!(
            found.len() == expected.len() && found.iter().zip(expected).all(is_near),
            "{what}: {found:?}, expected {expected:?}"
        );
    }

    /// M6.1072: a film with Dolby TrueHD, as it is copied out of a Blu-ray, has the sound of the Dolby Digital beside it:
    /// it is listed, heard with the picture, and taken out frame by frame for the disc.
    #[test]
    fn a_film_with_dolby_truehd_has_its_dolby_digital() {
        let dir = TempDir::new("true-hd-film").unwrap();
        let Some((video, true_hd, ac3)) = material(&dir) else {
            return;
        };
        let types = [(0x1011, 0x02), (TRUE_HD, 0x83)];
        let path = film(&dir, "film.m2ts", &types, &[&video, &true_hd, &ac3]);
        assert_eq!(crate::unlisted_sound(&path), None);
        assert_eq!(crate::audio_stream_count(&path), 1);
        assert_eq!(crate::undecoded_streams(&path), [None]);
        assert_eq!(crate::converted_channels(&path, 0), 6);
        assert!(crate::probe_video(&path).unwrap().has_audio);
        assert_near(&tones(&path, 0), &[0.0, 1.0, 2.0, 3.0], "whole");
        let whole: Vec<u8> = ac3.iter().flat_map(|pes| pes.payload.clone()).collect();
        let taken = ac3_inside(&path, 0).unwrap();
        assert_eq!((taken.delay, taken.sample_rate), (0, 48_000));
        assert_eq!((taken.bit_rate, taken.bytes), (448_000, whole.len() as u64));
        assert!(fs::read(&taken.path).unwrap() == whole);
        assert_eq!(ac3_inside(&path, 1), None);

        // Sound that starts half a second after the picture, and sound that starts before it.
        let moved = |by: i64| {
            let mut sound = [&true_hd[..], &ac3].concat();
            for pes in &mut sound {
                pes.pts = pes.pts.and_then(|pts| pts.checked_add_signed(by));
            }
            sound
        };
        let late = film(&dir, "late.m2ts", &types, &[&video, &moved(45_000)]);
        assert_near(&tones(&late, 0), &[0.5, 1.5, 2.5, 3.5], "late");
        // (The first 256 samples are what the encoder takes to get going: ffmpeg starts them before time 0.)
        assert_eq!(ac3_inside(&late, 0).unwrap().delay, 45_000 - 480);
        let early = film(&dir, "early.m2ts", &types, &[&video, &moved(-FRAME * 10)]);
        assert_near(&tones(&early, 0), &[0.68, 1.68, 2.68], "early");
        let taken = ac3_inside(&early, 0).unwrap();
        assert_eq!(taken.delay, 0);
        assert!(whole.ends_with(&fs::read(&taken.path).unwrap()));
        assert_eq!(taken.bytes, (ac3.len() as u64 - 10) * 1_792);

        // A second of it is missing: what follows is heard at its time, and the frames do not go on a disc as they are.
        let holed: Vec<Pes> = [&ac3[..10], &ac3[50..]].concat();
        let holed = film(&dir, "holed.m2ts", &types, &[&video, &true_hd, &holed]);
        assert_near(&tones(&holed, 0), &[0.0, 2.0, 3.0], "holed");
        assert_eq!(ac3_inside(&holed, 0), None);
        assert_eq!(crate::undecoded_streams(&holed), [None]);
    }

    /// M6.1072: beside other sound it comes behind it, and Dolby TrueHD alone is still said to be left out.
    #[test]
    fn dolby_digital_beside_truehd_is_listed_behind_other_sound() {
        let dir = TempDir::new("true-hd-beside").unwrap();
        let Some((video, true_hd, ac3)) = material(&dir) else {
            return;
        };
        let mut other = ac3.clone();
        for pes in &mut other {
            pes.pid = 0x1101;
            pes.pts = pes.pts.map(|pts| pts + 90_000 / 4);
        }
        let types = [(0x1011, 0x02), (TRUE_HD, 0x83), (0x1101, 0x81)];
        let path = film(&dir, "both.m2ts", &types, &[&video, &true_hd, &ac3, &other]);
        assert_eq!(crate::audio_stream_count(&path), 2);
        assert_eq!(crate::undecoded_streams(&path), [None, None]);
        assert_near(&tones(&path, 0), &[0.25, 1.25, 2.25, 3.25], "its own");
        assert_near(&tones(&path, 1), &[0.0, 1.0, 2.0, 3.0], "beside TrueHD");
        assert_eq!(ac3_inside(&path, 0), None);

        let alone = film(&dir, "alone.m2ts", &types[..2], &[&video, &true_hd]);
        assert_eq!(crate::unlisted_sound(&alone), Some("Dolby TrueHD"));
        assert_eq!(ac3_inside(&alone, 0), None);
    }

    #[test]
    fn what_is_remembered_is_read_back() {
        let sound = Ac3Sound {
            sample_rate: 48_000,
            channels: 6,
            bit_rate: 640_000,
        };
        assert_eq!(Ac3Sound::heard(&sound.told()), Some(sound));
        for video_start in [None, Some(54_000)] {
            let taken = TakenOut {
                path: PathBuf::from("a.ac3"),
                frames: 10,
                runs: vec![Run { at: -5, frame: 0 }, Run { at: 9, frame: 7 }],
                video_start,
                is_one_form: true,
            };
            let heard = TakenOut::heard(&taken.told(), taken.path.clone());
            assert_eq!(heard, Some(taken));
        }
        assert_eq!(TakenOut::heard("1;1;;", PathBuf::new()), None);
    }
}
