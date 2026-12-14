//! M6.1031: whether a title's video, once it is made, is in a player's buffer in time beside its sound. What goes on the
//! disc as it is was asked before the build (`disccraft_dvd::refusal`) where its file tells; here it is certain, and so is
//! what came of a bit rate chosen for a clip. A disc that such a title would be wrong on is not written, and the one that is
//! there stays: Encore's build stops too.

use disccraft_dvd::{ClipOverRoom, OverRoom, TitleAudio, TitleSource, TitleStreams};
use disccraft_m2tsmux::{Buffer, MuxConfig, Picture, Room, Sound, StreamKind};
use disccraft_project::{Asset, Project, Tick, Timeline, TimelineId};
use disccraft_transcode::hd::HdCodec;

use crate::clip::to_90k;
use crate::hd::{HdSource, HdTitle};
use crate::{BdError, invalid};

/// Ticks of the project's time base in one of 90 kHz.
const TICKS: i64 = 254_016_000_000 / 90_000;

/// The sounds `audio` of a title that starts at `start` (90 kHz), as the clip has them, and the bits a second they are.
fn sounds(audio: &[TitleAudio], start: u64) -> Result<(Vec<Sound>, u32), BdError> {
    let mut sounds = Vec::new();
    let mut bits = 0_u32;
    for audio in audio {
        let frames = |kind, frames: &[disccraft_psmux::es::ac3::Ac3Frame]| {
            let units = frames
                .iter()
                .map(|frame| Ok((to_90k(frame.pts)?, frame.len)));
            let units = units.collect::<Result<Vec<_>, BdError>>()?;
            Ok::<_, BdError>(Sound::of_units(kind, units))
        };
        let (sound, rate) = match audio {
            TitleAudio::Lpcm {
                stream, samples, ..
            } => {
                // One of its units, as they are made.
                let sample = usize::from(stream.channels) * usize::from(stream.bits / 8);
                let frames = stream.sample_rate / 200;
                let unit = vec![0; sample.saturating_mul(frames as usize)];
                let units = disccraft_m2tsmux::bd_lpcm_units_of(
                    &unit,
                    stream.channels,
                    stream.channel_mask,
                    (stream.bits, stream.sample_rate),
                    start,
                )
                .map_err(|error| BdError::Mux(error.to_string()))?;
                let bytes = units.first().map_or(0, |unit| unit.data.len());
                let count = samples.len().div_ceil(unit.len().max(1)) as u64;
                let until = start.saturating_add(count.saturating_mul(450));
                let rate = stream.sample_rate.saturating_mul(sample as u32 * 8);
                let sound = Sound::steady(StreamKind::Lpcm, (start, until), bytes, 450);
                ((count > 0).then_some(sound), rate)
            }
            TitleAudio::Ac3 { stream, .. } => (
                frames(StreamKind::Ac3, &stream.frames)?,
                stream.bit_rate_kbps.saturating_mul(1000),
            ),
            TitleAudio::Dts { stream, .. } => (
                frames(StreamKind::Dts, &stream.frames)?,
                stream.bit_rate_kbps.saturating_mul(1000),
            ),
            TitleAudio::Mp2 => continue,
        };
        sounds.extend(sound);
        bits = bits.saturating_add(rate);
    }
    Ok((sounds, bits))
}

/// Which of the titles' videos are made first: those that may stop the build, so that nothing is made before in vain.
pub(crate) fn order(project: &Project, titles: &[TitleSource]) -> Vec<usize> {
    let doubtful: Vec<TimelineId> = disccraft_dvd::clips_over_room(project)
        .iter()
        .map(|clip| clip.timeline)
        .collect();
    let mut order: Vec<usize> = (0..titles.len()).collect();
    order.sort_by_key(|title| {
        let title = titles.get(*title);
        !matches!(title, Some(TitleSource::Timeline(id)) if doubtful.contains(&TimelineId(*id)))
    });
    order
}

/// The rates (target and peak, kilobits a second) that `asset` is converted at in `timeline`: those chosen for it, whose
/// peak is no more than the title's sound leaves room for when the target is not. (The peak is a limit: less is made of the
/// same target, and the title can be sent.)
pub(crate) fn chosen_rates(
    project: &Project,
    timeline: &Timeline,
    asset: &Asset,
    (target, peak): (u32, u32),
) -> (u32, u32) {
    let room = asset
        .bluray_transcode
        .as_ref()
        .and_then(|_| disccraft_dvd::title_room_kbps(project, timeline));
    // (What a picture's headers and its last packet take is not the encoder's.)
    let room = room.map_or(peak, |room| room - room / 100);
    (target, peak.min(room.max(target)))
}

/// The pictures of a converted clip as its chosen peak allows them: one that an encoder made larger is not the choice's.
struct Allowed {
    /// Bytes: what the buffer it was made for holds, and how much of that there is.
    size: f64,
    held: f64,
    before: u64,
}

impl Allowed {
    fn new(codec: HdCodec) -> Self {
        let bits = match codec {
            HdCodec::Mpeg2 => 9_781_248.0,
            HdCodec::H264 | HdCodec::Hevc => f64::from(disccraft_transcode::h264_hrd::CPB_SIZE),
        };
        Self {
            size: bits / 8.0,
            held: bits / 8.0,
            before: 0,
        }
    }

    /// The bytes of a picture of `bytes` decoded at `time` (90 kHz), at `peak` kilobits a second.
    fn of(&mut self, time: u64, bytes: u64, peak: u32) -> u64 {
        let passed = time.saturating_sub(self.before) as f64 / 90_000.0;
        self.before = time;
        self.held = (self.held + passed * f64::from(peak) * 125.0).min(self.size);
        let bytes = (bytes as f64).min(self.held);
        self.held -= bytes;
        // `as` saturates.
        bytes as u64
    }
}

/// Whether the video `hd` of `title` can be sent in time.
///
/// # Errors
///
/// [`BdError::Invalid`] when it cannot, with where and why. Not for video that DiscCraft converts at a rate of its own.
pub(crate) fn check(project: &Project, title: &TitleStreams, hd: &HdTitle) -> Result<(), BdError> {
    let TitleSource::Timeline(id) = title.source else {
        return Ok(());
    };
    let Some(timeline) = project.timelines.get(&TimelineId(id)) else {
        return Ok(());
    };
    let start = to_90k(title.first_pts)?;
    let sounds = sounds(&title.audio, start)?;
    let Some(over) = over(project, timeline, (&sounds.0, sounds.1, start), hd) else {
        return Ok(());
    };
    let problem = over.problem(&project.settings);
    Err(invalid(&format!("\"{}\" {problem}", timeline.name)))
}

/// The first clip of `timeline` that is not in time, of those it is asked of, in its video `hd` beside `sounds` (`bits` a
/// second), all from `start` on (90 kHz).
fn over(
    project: &Project,
    timeline: &Timeline,
    (sounds, bits, start): (&[Sound], u32, u64),
    hd: &HdTitle,
) -> Option<ClipOverRoom> {
    let videos = timeline.videos();
    let asset = |clip: usize| project.assets.get(videos.get(clip)?);
    // The peak of each clip that is converted at a rate chosen for it.
    let peaks: Vec<Option<u32>> = (0..videos.len())
        .map(|clip| {
            let asset = asset(clip).filter(|asset| asset.bluray_transcode.is_some())?;
            let rates = crate::hd::clip_rates(asset, (0, 0));
            Some(chosen_rates(project, timeline, asset, rates).1)
        })
        .collect();
    let buffer = match hd.codec {
        HdCodec::Mpeg2 => Buffer::HighLevel,
        HdCodec::H264 | HdCodec::Hevc => Buffer::H264,
    };
    let from = i64::try_from(start).ok()?;
    let mut allowed = Allowed::new(hd.codec);
    let mut sources = hd.streams.iter().peekable();
    let mut own = false;
    let mut pictures = Vec::with_capacity(hd.units.len());
    let mut clips = Vec::with_capacity(hd.units.len());
    for (at, unit) in hd.units.iter().enumerate() {
        while let Some((_, _, source)) = sources.next_if(|(_, first, _)| *first <= at) {
            own = !matches!(source, HdSource::Encoded(_));
        }
        // (The first ones are decoded before any is shown, at less than 0.)
        let decoded = u64::try_from(from.saturating_add(unit.dts)).unwrap_or(0);
        let clip = hd.clips.partition_point(|from| *from <= unit.pts);
        let clip = clip.saturating_sub(1);
        let bytes = match peaks.get(clip).copied().flatten() {
            _ if own => unit.len.into(),
            Some(peak) => allowed.of(decoded, unit.len.into(), peak),
            None => 0,
        };
        pictures.push(Picture { decoded, bytes });
        clips.push((clip, own));
    }
    let room = Room::beside(sounds, &MuxConfig::default());
    let stretch = room.late(pictures.iter().copied(), buffer, 0).next()?;
    let (until, _) = *clips.get(*stretch.end())?;
    let clip = room.most_over(&pictures, &stretch, |at| Some(clips.get(at)?.0))?;
    let own = clips.contains(&(clip, true));
    let (from, late) = (
        pictures.get(*stretch.start())?,
        pictures.get(*stretch.end())?,
    );
    let time = i64::try_from(late.decoded.saturating_sub(start)).ok()?;
    Some(ClipOverRoom {
        timeline: timeline.id,
        clip: asset(clip)?.name.clone(),
        over: if own {
            OverRoom::AsItIs
        } else {
            OverRoom::Made
        },
        time: Tick(time.saturating_mul(TICKS)),
        video_kbps: room.needed(&pictures, buffer, |at| {
            at >= *stretch.start() && clips.get(at).is_some_and(|(clip, _)| *clip <= until)
        }),
        sound_kbps: bits / 1000,
        room_kbps: room.kbps(from.decoded),
    })
}

#[cfg(test)]
mod tests {
    use super::{order, over, sounds};
    use crate::hd::{HdSource, HdTitle};
    use disccraft_dvd::{ClipOverRoom, OverRoom, TitleAudio, TitleSource};
    use disccraft_m2tsmux::{Sound, StreamKind};
    use disccraft_project::{AudioTrack, BdVideo, BlurayTranscode, DiscKind, Project, TimelineId};
    use disccraft_psmux::es::LpcmStream;
    use disccraft_transcode::hd::{AccessUnit, HdCodec};
    use std::path::{Path, PathBuf};

    /// When the titles start (27 MHz: 0.3 s).
    const START: u64 = 8_100_000;

    /// `seconds` of 5.1 LPCM at 96 kHz with 24 bits: 13.8 Mbit/s.
    fn large_sound(seconds: usize) -> TitleAudio {
        TitleAudio::Lpcm {
            stream: LpcmStream {
                sample_rate: 96_000,
                channels: 6,
                bits: 24,
                data: Vec::new(),
                frame_bytes: 0,
                channel_mask: 0x3F,
            },
            samples: std::sync::Arc::new(vec![0; seconds * 96_000 * 18]),
            language: None,
        }
    }

    /// A WAV of that sound, a hundredth of a second of it.
    fn wav(dir: &Path) -> std::io::Result<PathBuf> {
        let [rate, second, bytes] = [96_000_u32, 1_728_000, 17_280].map(u32::to_le_bytes);
        let head = [b"RIFF", &[0xFF; 4][..], b"WAVEfmt \x10\0\0\0\x01\0\x06\0"].concat();
        let format = [&rate[..], &second, &[18, 0, 24, 0], b"data", &bytes].concat();
        let file = dir.join("sound.wav");
        std::fs::write(&file, [head, format, vec![0; 17_280]].concat())?;
        Ok(file)
    }

    /// A 1080i title of three clips of five seconds, the first two of one file, and its video in MPEG-2: 24 Mbit/s, the
    /// second clip's `fast` pictures from its start on 37.
    fn title(fast: usize, second: &HdSource) -> (Project, TimelineId, HdTitle) {
        let mut project = Project::default();
        project.settings.kind = DiscKind::BluRay;
        project.settings.bd_video = BdVideo::Hd1080i59;
        let [first, other] =
            ["first.mp4", "other.mp4"].map(|name| project.add_asset(Path::new(name)).unwrap());
        let title = project.add_timeline(first, None).unwrap();
        let timeline = project.timeline_mut(title).unwrap();
        timeline.more_video = vec![other, first];
        let units = (0..450_usize).map(|at| AccessUnit {
            offset: 0,
            len: if (150..150 + fast).contains(&at) {
                154_000
            } else {
                100_000
            },
            pts: at as i64 * 3003 + 3003,
            dts: at as i64 * 3003,
            keyframe: at % 15 == 0,
        });
        let made = |name: &str| HdSource::Encoded(PathBuf::from(name));
        let hd = HdTitle {
            video: BdVideo::Hd1080i59,
            codec: HdCodec::Mpeg2,
            streams: vec![
                (0, 0, made("a.m2v")),
                (0, 150, second.clone()),
                (0, 300, made("a.m2v")),
            ],
            units: units.collect(),
            width: 1920,
            height: 1080,
            rate: (30_000, 1001),
            subtitles: Vec::new(),
            places: None,
            clips: [0, 150, 300].map(|first| first * 3003).to_vec(),
        };
        (project, title, hd)
    }

    fn judged(
        (project, title, hd): &(Project, TimelineId, HdTitle),
        seconds: usize,
    ) -> Option<ClipOverRoom> {
        let start = START / 300;
        let (sounds, bits) = sounds(&[large_sound(seconds)], start).unwrap();
        assert_eq!(bits, 13_824_000);
        let timeline = project.timelines.get(title).unwrap();
        over(project, timeline, (&sounds, bits, start), hd)
    }

    fn at_a_rate(kbps: u32, max_kbps: u32) -> BlurayTranscode {
        BlurayTranscode {
            kbps,
            max_kbps,
            preset: String::new(),
            quality: disccraft_project::BEST_QUALITY,
            mode: disccraft_project::TranscodeMode::Vbr,
        }
    }

    /// The titles that may stop the build are made before the others, each in its turn.
    #[test]
    fn doubtful_titles_are_made_first() -> Result<(), Box<dyn std::error::Error>> {
        let dir = disccraft_test_support::TempDir::new("bd-doubtful-titles")?;
        let wav = wav(&dir)?;
        let mut project = Project::default();
        project.settings.kind = DiscKind::BluRay;
        project.settings.bd_video = BdVideo::Hd1080i59;
        let sound = project.add_asset(&wav)?;
        let mut titles = Vec::new();
        for kbps in [None, Some(30_000), Some(38_000), None, Some(36_000)] {
            let video = project.add_asset(Path::new(&format!("{}.mp4", titles.len())))?;
            project
                .assets
                .get_mut(&video)
                .ok_or("no asset")?
                .bluray_transcode = kbps.map(|kbps| at_a_rate(kbps, 40_000));
            let title = project.add_timeline(video, None)?;
            project.timeline_mut(title).ok_or("no title")?.audio = vec![AudioTrack::of(sound)];
            titles.push(TitleSource::Timeline(title.0));
        }
        assert_eq!(order(&project, &titles), [2, 4, 0, 1, 3]);
        Ok(())
    }

    /// The sounds are counted as the clip has them.
    #[test]
    fn the_sounds_are_those_of_the_clip() {
        let TitleAudio::Lpcm {
            stream, samples, ..
        } = large_sound(1)
        else {
            return;
        };
        let units = disccraft_m2tsmux::bd_lpcm_units_of(
            &samples.bytes(0..samples.len()).unwrap(),
            stream.channels,
            stream.channel_mask,
            (stream.bits, stream.sample_rate),
            27_000,
        )
        .unwrap();
        let units = units.iter().map(|unit| (unit.dts, unit.data.len()));
        let (found, _) = sounds(&[large_sound(1)], 27_000).unwrap();
        assert_eq!(found, [Sound::of_units(StreamKind::Lpcm, units).unwrap()]);
    }

    /// Video that goes on the disc as it is and is not in time stops the build, whether or not it could be told before; a
    /// short peak does not, nor a long one where the sound is over.
    #[test]
    fn video_as_it_is_that_is_not_in_time_is_told() {
        let own = HdSource::File(PathBuf::from("other.m2v"));
        let found = judged(&title(120, &own), 15).unwrap();
        assert_eq!((found.over, &*found.clip), (OverRoom::AsItIs, "other"));
        // The 10.2 Mbit of a buffer, less a picture, are gone 1.7 s into the second clip: 5.3 Mbit/s more than come.
        assert!((6.6..6.8).contains(&found.time.seconds()), "{found:?}");
        assert_eq!((found.room_kbps, found.sound_kbps), (31_618, 13_824));
        assert!((34_000..37_000).contains(&found.video_kbps), "{found:?}");
        assert_eq!(judged(&title(40, &own), 15), None);
        assert_eq!(judged(&title(120, &own), 4), None);
    }

    /// A title whose pictures are too many from its start on is judged alike however long before they are shown they are
    /// decoded: each counts at its own time, the first ones, decoded before any is shown, too.
    #[test]
    fn the_first_pictures_are_not_decoded_all_at_once() {
        let own = HdSource::File(PathBuf::from("other.m2v"));
        let verdicts = [0, 2].map(|early| {
            let verdict = |fast: usize| {
                let (project, id, mut hd) = title(0, &own);
                hd.streams = vec![(0, 0, own.clone())];
                for (at, unit) in hd.units.iter_mut().enumerate() {
                    unit.len = if at < fast { 154_000 } else { 100_000 };
                    unit.dts = (at as i64 - early) * 3003;
                }
                judged(&(project, id, hd), 15).is_some()
            };
            (40..64).map(verdict).collect::<Vec<_>>()
        });
        assert!(verdicts[0].contains(&true) && verdicts[0].contains(&false));
        assert_eq!(verdicts[0], verdicts[1]);
    }

    /// What DiscCraft converts at a rate of its own never stops the build; at a rate chosen for the clip it does when the
    /// video takes it. A peak over the room with a target under it is lowered to the room, and an encoder that makes
    /// more than it was asked for does not stop the build either.
    #[test]
    fn converted_video_is_told_when_its_rate_was_chosen() {
        let made = HdSource::Encoded(PathBuf::from("other.m2v"));
        let (mut project, title, hd) = title(120, &made);
        let dir = disccraft_test_support::TempDir::new("bd-chosen-rates").unwrap();
        let sound = project.add_asset(&wav(&dir).unwrap()).unwrap();
        project.timeline_mut(title).unwrap().audio = vec![AudioTrack::of(sound)];
        let mut chosen = |kbps: Option<(u32, u32)>, hd: HdTitle| {
            let other = project.timelines.get(&title).unwrap().videos()[1];
            project.assets.get_mut(&other).unwrap().bluray_transcode =
                kbps.map(|(kbps, max_kbps)| at_a_rate(kbps, max_kbps));
            let judge = (project.clone(), title, hd);
            (judged(&judge, 15), judge.2)
        };
        let (none, hd) = chosen(None, hd);
        assert_eq!(none, None);
        let (found, hd) = chosen(Some((36_000, 40_000)), hd);
        let found = found.unwrap();
        assert_eq!((found.over, &*found.clip), (OverRoom::Made, "other"));
        // With a target there is room for, it was asked for no more than that at its peak.
        let (found, hd) = chosen(Some((30_000, 40_000)), hd);
        assert_eq!(found, None);
        // A light picture takes less than was chosen.
        let light = HdTitle {
            units: hd
                .units
                .iter()
                .map(|unit| AccessUnit {
                    len: unit.len.min(100_000),
                    ..unit.clone()
                })
                .collect(),
            ..hd
        };
        assert_eq!(chosen(Some((36_000, 40_000)), light).0, None);
    }
}
