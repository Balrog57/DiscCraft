//! Sound DiscCraft has no decoder for (M6.962): DTS, Dolby TrueHD and MLP (craft-audio decodes none of them). A DTS file
//! goes on a disc as it is, as a whole track of a timeline; wherever else it was chosen (a menu's or a slideshow's
//! sound, the sound of a video), the build stopped at it, at the very end. Here is which sound it is, so that it is said
//! when it is chosen and by Project Check.
//!
//! Whether a file's sound decodes is tried, not guessed from its name. What cannot be decoded is named by its first
//! bytes: the sync words of DTS (ETSI TS 102 114: the core's, in its four forms, and an extension substream's) and of
//! Dolby TrueHD and MLP (Dolby, "Dolby TrueHD (MLP) high-level bitstream description": `format_sync` behind the first
//! four bytes of an access unit).
//!
//! M6.1040: DTS inside a video goes on the disc as it is too, its core frames taken out ([`crate::dts`]). M6.1072: and of a
//! transport stream's Dolby TrueHD, the Dolby Digital beside it is read ([`crate::true_hd_ac3`]).

use std::io::Read;
use std::path::Path;

use craft_media::isobmff;
use filmcraft_media::reader::{FileReader, SharedReader};
use filmcraft_media::{MediaError, MediaSource};
use std::sync::Arc;

use crate::TICKS_PER_SECOND;
use crate::dts::DtsSound;
use crate::source::Source;
use crate::true_hd_ac3::{self, Ac3Sound};
use crate::ts_streams;

const DTS: &str = "DTS";
const TRUE_HD: &str = "Dolby TrueHD";
const MLP: &str = "MLP";
/// How much of a file is looked at for what it is.
const HEAD: u64 = 4096;
/// How many samples are decoded to see whether a sound decodes.
const TRIED: usize = 2_048;
/// How many PES packets of a stream are looked at for what it is (a Blu-ray's Dolby TrueHD has Dolby Digital between).
const TRIED_PES: usize = 8;

/// What the sound that starts with `bytes` is, when it is one DiscCraft has no decoder for.
fn kind_of(bytes: &[u8]) -> Option<&'static str> {
    const DTS_SYNCS: [[u8; 4]; 5] = [
        // 16 bits a word, 14 bits a word, each with either byte first; then an extension substream alone.
        [0x7F, 0xFE, 0x80, 0x01],
        [0xFE, 0x7F, 0x01, 0x80],
        [0x1F, 0xFF, 0xE8, 0x00],
        [0xFF, 0x1F, 0x00, 0xE8],
        [0x64, 0x58, 0x20, 0x25],
    ];
    match bytes.get(4..8) {
        Some([0xF8, 0x72, 0x6F, 0xBA]) => return Some(TRUE_HD),
        Some([0xF8, 0x72, 0x6F, 0xBB]) => return Some(MLP),
        _ => {}
    }
    // (A DTS-HD file has a header of its own in front.)
    (DTS_SYNCS.iter().any(|sync| bytes.starts_with(sync)) || bytes.starts_with(b"DTSHDHDR"))
        .then_some(DTS)
}

/// Whether the file at `path` is named as one of DTS: `.dts`, and (M6.1073) the `.dtshd` and `.dtsma` of DTS-HD, whose core
/// is taken.
#[must_use]
pub fn is_dts_file(path: &Path) -> bool {
    let is_one = |extension: &std::ffi::OsStr| {
        let names = ["dts", "dtshd", "dtsma"];
        names
            .iter()
            .any(|name| extension.eq_ignore_ascii_case(name))
    };
    path.extension().is_some_and(is_one)
}

/// M6.1073: whether the file at `path` is DTS and nothing else: a file named so, or a WAV of it.
#[must_use]
pub fn is_dts_alone(path: &Path) -> bool {
    undecoded_file(path).is_some_and(is_dts_name)
}

/// The kind of sound the file at `path` holds and nothing else, when it is one DiscCraft has no decoder for: a DTS file
/// (also in a WAV, M6.1073: that says it is PCM too), a Dolby TrueHD (`.thd`) or an MLP (`.mlp`) one.
#[must_use]
pub fn undecoded_file(path: &Path) -> Option<&'static str> {
    if is_dts_file(path) {
        return Some(DTS);
    }
    let mut head = Vec::new();
    let _ = std::fs::File::open(path)
        .ok()?
        .take(HEAD)
        .read_to_end(&mut head)
        .ok()?;
    if let Some(kind) = kind_of(&head) {
        return Some(kind);
    }
    if !matches!(head.get(..4), Some(b"RIFF" | b"RF64" | b"BW64")) {
        return None;
    }
    if crate::coded_words::in_wave(path).is_some_and(|coded| coded.is_dts()) {
        return Some(DTS);
    }
    let reader: SharedReader = Arc::new(FileReader::open(path).ok()?);
    let wave = crate::sound_containers::wave(&reader, &head)?;
    // (DTS's tag is 0x2001.)
    (wave.format.get(..2) == Some(&[0x01, 0x20])).then_some(DTS)
}

/// What sound the file at `path` has in its stream `stream` (from 0), when DiscCraft has no decoder for it: `DTS`,
/// `Dolby TrueHD`, `MLP`, or what the file calls it. `None` when it decodes, and for a file that cannot be read at all. (A
/// file with fewer streams plays its first.)
#[must_use]
pub fn undecoded_sound(path: &Path, stream: usize) -> Option<String> {
    if let Some(kind) = undecoded_file(path) {
        return Some(kind.to_owned());
    }
    let streams = undecoded_streams(path);
    let stream = if stream < streams.len() { stream } else { 0 };
    streams.get(stream).cloned().flatten()
}

/// Whether sound of this `kind`, as it is named here, is DTS (M6.1040).
pub(crate) fn is_dts_name(kind: &str) -> bool {
    kind == DTS
}

/// Whether the sound that starts with `bytes` is DTS.
pub(crate) fn is_dts(bytes: &[u8]) -> bool {
    kind_of(bytes) == Some(DTS)
}

/// [`undecoded_sound`] of every sound stream the media reader lists of a file. The answer is remembered.
#[must_use]
pub fn undecoded_streams(path: &Path) -> Vec<Option<String>> {
    // ("undecoded sound" was told before M6.1040, without the DTS of a transport stream, and "undecoded sound 2" before
    // M6.1072, without the Dolby Digital beside its Dolby TrueHD.)
    const FACT: &str = "undecoded sound 3";
    // (Names have no such character.)
    const BETWEEN: char = '|';
    // A raw Dolby Digital file decodes, and a Craft document is rendered to sound that does.
    let is_known = path.extension().is_some_and(|extension| {
        ["ac3", "eac3", "ec3", "scraft", "ecproj"]
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    });
    if is_known {
        return Vec::new();
    }
    if let Some(told) = crate::media_cache::fact(FACT, path) {
        let names = told.split(BETWEEN);
        return names
            .map(|name| (!name.is_empty()).then(|| name.to_owned()))
            .collect();
    }
    let Ok(source) = Source::open(path).or_else(|_| Source::open_audio_or_extracted(path)) else {
        return Vec::new();
    };
    let media = source.media();
    // (The Dolby Digital beside Dolby TrueHD is known to decode by its check words; to try it, all of the file is read.)
    let own = listed_sound(path);
    let read = source.audio_streams().saturating_sub(own.len());
    let is_checked = |stream: usize| {
        let own = stream.checked_sub(read).and_then(|stream| own.get(stream));
        matches!(own, Some((_, Carried::Ac3(_))))
    };
    let mut may_be_remembered = true;
    let found: Vec<Option<String>> = (0..source.audio_streams())
        .map(|stream| match decodes(path, &*media, stream) {
            _ if is_checked(stream) => None,
            Ok(decodes) => (!decodes).then(|| name_of(path, &*media, stream)),
            // A file that cannot be read now (a network folder) is asked again.
            Err(_) => {
                may_be_remembered = false;
                None
            }
        })
        .collect();
    if may_be_remembered {
        let names: Vec<&str> = found
            .iter()
            .map(|name| name.as_deref().unwrap_or_default())
            .collect();
        crate::media_cache::remember(FACT, path, &names.join(&BETWEEN.to_string()));
    }
    found
}

/// Whether any of `stream`'s sound decodes: at its start, or (damage there) further in. M6.1040: silence says nothing when
/// there is sound further in that does not decode: it is what is heard before sound that starts after the picture.
fn decodes(path: &Path, media: &dyn MediaSource, stream: usize) -> Result<bool, MediaError> {
    let info = media.info();
    let Some(rate) = info.audio_streams.get(stream).map(|info| info.sample_rate) else {
        return Ok(false);
    };
    let length =
        i128::from(info.duration.0.max(0)) * i128::from(rate) / i128::from(TICKS_PER_SECOND);
    let length = i64::try_from(length).unwrap_or(0);
    let (mut silent, mut failed) = (false, false);
    for start in [0, length / 4, length / 2] {
        let read = if stream == 0 {
            media.audio(start, TRIED, rate)
        } else {
            media.audio_stream(stream, start, TRIED, rate)
        };
        match read {
            Ok(sound) if sound.peaks().iter().any(|peak| *peak > 0.0) => {
                return Ok(true);
            }
            Ok(_) => silent = true,
            Err(MediaError::Io(error)) => return Err(MediaError::Io(error)),
            Err(_) => failed = true,
        }
    }
    // (Damage further in says nothing either, unless it is what does not decode.)
    let undecoded = || [DTS, TRUE_HD, MLP].contains(&&*name_of(path, media, stream));
    Ok(silent && !(failed && undecoded()))
}

/// What to call the sound of `stream`, which does not decode.
fn name_of(path: &Path, media: &dyn MediaSource, stream: usize) -> String {
    if let Some(kind) = in_mp4(path, stream) {
        return kind.to_owned();
    }
    let codec = media
        .info()
        .audio_streams
        .get(stream)
        .map_or("", |stream| &*stream.codec);
    let name = codec.to_ascii_lowercase();
    if name.contains("dts") {
        DTS.to_owned()
    } else if name.contains("truehd") || name.contains("mlpa") {
        TRUE_HD.to_owned()
    } else if name.contains("mlp") {
        MLP.to_owned()
    } else {
        codec.replace(['|', '\t', '\n', '\r'], " ")
    }
}

/// The kind of the sound `stream` of an MP4 or QuickTime file by its first sample: DTS there is often described as AAC
/// (an `mp4a` entry whose object type says otherwise).
fn in_mp4(path: &Path, stream: usize) -> Option<&'static str> {
    let source = craft_audio::ReadSeekSource::new(std::fs::File::open(path).ok()?).ok()?;
    let file = isobmff::open(&source).ok()?;
    let (track, _) = file
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| track.kind == isobmff::TrackKind::Audio)
        .nth(stream)?;
    kind_of(&file.read_sample(&source, track, 0).ok()?)
}

/// What sound the transport stream at `path` has that is not even listed, so that its video plays without it: Dolby
/// TrueHD without Dolby Digital beside it, or DTS no disc carries; and (M6.1074) what the FLV file there has that is neither
/// AAC nor MP3. `None` for any other file.
#[must_use]
pub fn unlisted_sound(path: &Path) -> Option<&'static str> {
    if let Some(sound) = crate::flv::unread_sound(path) {
        return Some(sound);
    }
    let unlisted = private_sound(path)
        .into_iter()
        .find(|sound| !sound.is_listed());
    unlisted.map(|sound| sound.kind)
}

/// What DiscCraft uses of a sound stream that the media reader does not list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Carried {
    /// The core frames of DTS ([`crate::dts`]).
    Dts(DtsSound),
    /// M6.1072: the Dolby Digital beside Dolby TrueHD ([`crate::true_hd_ac3`]).
    Ac3(Ac3Sound),
}

impl Carried {
    /// Its DTS.
    pub(crate) fn dts(self) -> Option<DtsSound> {
        match self {
            Self::Dts(sound) => Some(sound),
            Self::Ac3(_) => None,
        }
    }

    /// As a remembered fact.
    fn told(self) -> String {
        match self {
            Self::Dts(sound) => format!("dts {}", sound.told()),
            Self::Ac3(sound) => format!("ac3 {}", sound.told()),
        }
    }

    /// [`told`](Self::told) read back.
    fn heard(told: &str) -> Option<Self> {
        match told.split_once(' ')? {
            ("dts", sound) => DtsSound::heard(sound).map(Self::Dts),
            ("ac3", sound) => Ac3Sound::heard(sound).map(Self::Ac3),
            _ => None,
        }
    }
}

/// A sound stream of a transport stream that the media reader does not list ([`crate::ts_sound_pids`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PrivateSound {
    /// The PID of its packets.
    pid: u16,
    /// What it is: DTS, Dolby TrueHD or MLP.
    kind: &'static str,
    /// What can be used of it.
    carried: Option<Carried>,
}

impl PrivateSound {
    /// What can be used of it, when a disc takes that: it is listed then (M6.1040).
    fn listed(&self) -> Option<Carried> {
        self.carried.filter(|carried| match carried {
            Carried::Dts(sound) => sound.problem().is_none(),
            Carried::Ac3(_) => true,
        })
    }

    fn is_listed(&self) -> bool {
        self.listed().is_some()
    }

    /// As a remembered fact.
    fn told(&self) -> String {
        let carried = self.carried.map(Carried::told).unwrap_or_default();
        format!("{}:{}:{carried}", self.pid, self.kind)
    }

    /// [`told`](Self::told) read back.
    fn heard(told: &str) -> Option<Self> {
        let mut parts = told.split(':');
        let pid = parts.next()?.parse().ok()?;
        let name = parts.next()?;
        let kind = [DTS, TRUE_HD, MLP].into_iter().find(|kind| *kind == name)?;
        let carried = parts.next().and_then(Carried::heard);
        Some(Self { pid, kind, carried })
    }
}

/// The sound streams of the transport stream at `path` that the media reader does not list and DiscCraft does, behind
/// those it lists ([`crate::listed`]): their PIDs, and what they are. None for any other file.
pub(crate) fn listed_sound(path: &Path) -> Vec<(u16, Carried)> {
    private_sound(path)
        .iter()
        .filter_map(|sound| Some((sound.pid, sound.listed()?)))
        .collect()
}

/// The sound streams of the transport stream at `path` that the media reader does not list, in its programme's order.
/// None for any other file. Only the file's head is read (a Blu-ray's clips have many gigabytes); the answer is
/// remembered.
fn private_sound(path: &Path) -> Vec<PrivateSound> {
    // ("private sound" was told before M6.1072, without the Dolby Digital beside Dolby TrueHD.)
    const FACT: &str = "private sound 2";
    const BETWEEN: char = '|';
    let read = |length: u64| {
        let mut head = Vec::new();
        let file = std::fs::File::open(path).ok()?;
        let _ = file.take(length).read_to_end(&mut head).ok()?;
        Some(head)
    };
    if !read(HEAD).is_some_and(|head| ts_streams::packet_layout(&head).is_some()) {
        return Vec::new();
    }
    if let Some(told) = crate::media_cache::fact(FACT, path) {
        return told
            .split(BETWEEN)
            .filter_map(PrivateSound::heard)
            .collect();
    }
    let Some(head) = read(ts_streams::HEAD_BYTES) else {
        return Vec::new();
    };
    let found = private(&head);
    let told: Vec<String> = found.iter().map(PrivateSound::told).collect();
    crate::media_cache::remember(FACT, path, &told.join(&BETWEEN.to_string()));
    found
}

/// [`private_sound`] of the bytes of a file's head.
fn private(head: &[u8]) -> Vec<PrivateSound> {
    let Some((layout, streams)) = ts_streams::programme(head) else {
        return Vec::new();
    };
    // Private data as DVB has it, and a Blu-ray's DTS, Dolby TrueHD and DTS-HD (its secondary sound too): what a stream
    // of such a type is, its own first bytes say.
    let private = streams
        .into_iter()
        .filter(|(kind, _)| matches!(kind, 0x06 | 0x82 | 0x83 | 0x85 | 0x86 | 0x8A | 0xA2));
    let sound = |(stream_type, pid): (u8, u16)| {
        let found = ts_streams::packets(head, layout)
            .filter(|packet| packet.get(1).is_some_and(|flags| flags & 0x40 != 0))
            .filter_map(ts_streams::payload)
            .filter(|(of, _)| *of == pid)
            .take(TRIED_PES)
            .find_map(|(_, pes)| {
                let payload = ts_streams::pes_payload(pes)?;
                Some((kind_of(payload)?, DtsSound::of(payload).map(Carried::Dts)))
            });
        let may_be_true_hd = found.map_or(stream_type == 0x83, |(kind, _)| kind == TRUE_HD);
        let beside = may_be_true_hd
            .then(|| true_hd_ac3::in_head(head, layout, pid))
            .flatten()
            .map(|sound| (TRUE_HD, Some(Carried::Ac3(sound))));
        let (kind, carried) = beside.or(found)?;
        Some(PrivateSound { pid, kind, carried })
    };
    private.filter_map(sound).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use std::process::Command;

    #[test]
    fn sound_is_known_by_its_sync_word() {
        for (bytes, kind) in [
            (&[0x7F, 0xFE, 0x80, 0x01, 0xFC][..], Some(DTS)),
            (&[0xFF, 0x1F, 0x00, 0xE8, 0xF1], Some(DTS)),
            (b"DTSHDHDR\0\0", Some(DTS)),
            (&[0xC1, 0x08, 0, 0, 0xF8, 0x72, 0x6F, 0xBA], Some(TRUE_HD)),
            (&[0xC1, 0x08, 0, 0, 0xF8, 0x72, 0x6F, 0xBB], Some(MLP)),
            (&[0x0B, 0x77, 0, 0, 0x1E, 0x40], None),
            (b"RIFF\0\0\0\0WAVEfmt ", None),
            (&[], None),
        ] {
            assert_eq!(kind_of(bytes), kind, "{bytes:X?}");
        }
    }

    /// M6.962: what the streams of a file are that DiscCraft cannot decode, in the files ffmpeg makes of them; the ones
    /// beside them decode.
    #[test]
    fn undecoded_streams_are_named() {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("skipped: no ffmpeg");
            return;
        };
        let dir = disccraft_test_support::TempDir::new("undecoded").unwrap();
        // A file, the coding of its sounds, and what is said of each; what a transport stream does not even list.
        type Case<'a> = (
            &'a str,
            &'a [&'a str],
            &'a [Option<&'a str>],
            Option<&'a str>,
        );
        let cases: &[Case<'_>] = &[
            ("a.mkv", &["dca", "ac3"], &[Some(DTS), None], None),
            ("b.mkv", &["aac", "truehd"], &[None, Some(TRUE_HD)], None),
            ("c.mp4", &["dca"], &[Some(DTS)], None),
            ("d.vob", &["dca"], &[Some(DTS)], None),
            ("e.ts", &["dca"], &[Some(DTS)], None),
            ("f.ts", &["ac3"], &[None], None),
            ("g.mka", &["truehd"], &[Some(TRUE_HD)], None),
            ("h.dts", &["dca"], &[Some(DTS)], None),
            ("i.wav", &["dca"], &[Some(DTS)], None),
            ("j.thd", &["truehd"], &[Some(TRUE_HD)], None),
            ("k.mlp", &["mlp"], &[Some(MLP)], None),
            ("l.wav", &["pcm_s16le"], &[None], None),
        ];
        for &(name, codecs, expected, unlisted) in cases {
            let file = dir.join(name);
            let mut command = Command::new(&ffmpeg);
            command.args(["-v", "error", "-nostdin", "-y"]);
            let has_video = matches!(name.rsplit('.').next(), Some("mkv" | "mp4" | "vob" | "ts"));
            command.args(["-f", "lavfi", "-i", "sine=440:r=48000:d=1"]);
            if has_video {
                command.args(["-f", "lavfi", "-i", "testsrc2=s=320x240:r=25:d=1"]);
                command.args(["-map", "1:v", "-c:v", "mpeg2video"]);
            }
            for (index, codec) in codecs.iter().enumerate() {
                command.args(["-map", "0:a", &format!("-c:a:{index}"), codec]);
            }
            let made = command
                .args(["-ac", "2", "-strict", "-2"])
                .arg(&file)
                .status()
                .unwrap();
            assert!(made.success(), "{name}");
            let found: Vec<Option<String>> = (0..codecs.len())
                .map(|stream| undecoded_sound(&file, stream))
                .collect();
            let found: Vec<Option<&str>> = found.iter().map(Option::as_deref).collect();
            assert_eq!(found.get(..expected.len()), Some(expected), "{name}");
            assert_eq!(unlisted_sound(&file), unlisted, "{name}");
        }
    }

    /// Transport packets of noise say nothing, and never panic.
    #[test]
    fn hostile_heads_say_nothing() {
        let mut noise = 5u32;
        for length in 0..600usize {
            let mut head: Vec<u8> = (0..length * 3)
                .map(|_| {
                    noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (noise >> 24) as u8
                })
                .collect();
            for sync in head.iter_mut().step_by(188) {
                *sync = 0x47;
            }
            let _ = (private(&head), kind_of(&head));
        }
    }
}
