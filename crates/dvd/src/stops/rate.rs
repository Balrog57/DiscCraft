//! The timelines whose video, which goes on the disc as it is, cannot be sent in time beside their sound (M6.868): the
//! multiplexer stopped at it after all the conversions.

use super::{BuildStop, StopItem};
use crate::prepare::{self, TimelineRate};
use crate::source;
use disccraft_project::{ClipTrim, DiscKind, Project, Timeline, VideoStandard};
use disccraft_psmux::mux::{CodedPicture, Sent, rate_of_packs};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Adds the DVD's timelines whose streams are more than its drive reads.
pub(super) fn check(project: &Project, stops: &mut Vec<BuildStop>) {
    for (timeline, rate) in timelines(project, Sent::Late) {
        stops.push(BuildStop {
            code: "timelineBitrateTooHigh",
            item: StopItem::Timeline(timeline.id),
            text: rate.problem(),
        });
    }
}

/// The DVD's timelines whose streams may be more than its drive reads, by so little that only multiplexing them tells.
#[must_use]
pub fn barely_sent(project: &Project) -> Vec<TimelineRate> {
    let timelines = timelines(project, Sent::Barely);
    timelines.into_iter().map(|(_, rate)| rate).collect()
}

/// The DVD's timelines that are `sent` so. A rate above the limit by the headers is mostly a peak the video never has,
/// and goes on the disc; and where two clips meet, pictures may come closer together than in either, though each keeps
/// to the limit. The pictures' own sizes tell.
fn timelines(project: &Project, sent: Sent) -> Vec<(&Timeline, TimelineRate)> {
    if project.settings.kind != DiscKind::Dvd {
        return Vec::new();
    }
    let mut found = Vec::new();
    for rate in prepare::timeline_rates(project) {
        let timeline = project.timelines.values();
        let timeline = timeline
            .filter(|timeline| timeline.id.0 == rate.timeline)
            .find(|timeline| may_be_late(&rate, timeline) || !timeline.more_video.is_empty());
        if let Some(timeline) = timeline
            && sent_of(project, timeline, rate.packed) == sent
        {
            found.push((timeline, rate));
        }
    }
    found
}

/// Whether the video of `timeline`, by its headers, may be more than the packs of its sound (M6.1037) and its subtitles
/// leave it.
fn may_be_late(rate: &TimelineRate, timeline: &Timeline) -> bool {
    let subtitles = rate_of_packs(prepare::subtitle_packs(timeline));
    let beside = rate.packed.saturating_add(subtitles);
    rate.video.saturating_add(beside) > TimelineRate::LIMIT
}

/// How the clips of `timeline` that go on the disc as they are can be sent beside sound that takes `audio` bits a second
/// in its packs. (A converted clip has a rate that leaves it room.)
fn sent_of(project: &Project, timeline: &Timeline, audio: u32) -> Sent {
    let mut worst = Sent::InTime;
    let beside = (audio, prepare::subtitle_packs(timeline));
    let mut add = |run: &[SizedPicture]| {
        worst = match (worst, run_sent(run, beside, project.settings.standard)) {
            (Sent::Late, _) | (_, Sent::Late) => Sent::Late,
            (Sent::InTime, Sent::InTime) => Sent::InTime,
            _ => Sent::Barely,
        };
    };
    let mut run = Vec::new();
    for (index, video) in timeline.videos().into_iter().enumerate() {
        let kept = project.assets.get(&video).and_then(|asset| {
            let path = asset.media_file();
            prepare::passes_through(project, &path)
                .then(|| pictures(&path, project.settings.standard))
                .flatten()
        });
        match kept {
            Some(pictures) => run.extend(of_clip(&pictures, timeline.video_trim(index))),
            None => {
                add(&run);
                run.clear();
            }
        }
    }
    add(&run);
    worst
}

/// How pictures one after another can be sent.
fn run_sent(
    pictures: &[SizedPicture],
    (audio, subtitles): (u32, u32),
    standard: VideoStandard,
) -> Sent {
    // (27 MHz.)
    let field: i64 = match standard {
        VideoStandard::Ntsc => 450_450,
        VideoStandard::Pal => 540_000,
    };
    let mut dts = source::START_DTS;
    let coded: Vec<CodedPicture> = pictures
        .iter()
        .map(|picture| {
            let coded = CodedPicture {
                bytes: picture.bytes,
                dts,
                gop_start: picture.gop_start,
            };
            dts = dts.saturating_add(picture.fields.saturating_mul(field));
            coded
        })
        .collect();
    disccraft_psmux::mux::sent(&coded, audio, subtitles)
}

/// The pictures of the SD video at `path` that go on a disc of `standard` as they are when its clip is trimmed to `trim`:
/// when each is decoded (90 kHz after the first), and its bytes.
pub(crate) fn sized_pictures(
    path: &Path,
    standard: VideoStandard,
    trim: ClipTrim,
) -> Option<Vec<(u64, u32)>> {
    let frame: i64 = match standard {
        VideoStandard::Ntsc => 3003,
        VideoStandard::Pal => 3600,
    };
    let mut fields = 0_i64;
    let pictures = of_clip(&pictures(path, standard)?, trim).into_iter();
    let sized = pictures.map(|picture| {
        let decoded = fields.saturating_mul(frame) / 2;
        fields = fields.saturating_add(picture.fields);
        let bytes = u32::try_from(picture.bytes).unwrap_or(u32::MAX);
        (u64::try_from(decoded).unwrap_or(0), bytes)
    });
    Some(sized.collect())
}

/// One picture of a video: its bytes, the fields it is shown for, and whether a GOP starts with it.
#[derive(Clone, Copy, Debug)]
struct SizedPicture {
    bytes: u64,
    fields: i64,
    gop_start: bool,
}

/// The pictures of the GOPs that `trim` leaves.
fn of_clip(pictures: &[SizedPicture], trim: ClipTrim) -> Vec<SizedPicture> {
    let (start, end) = (i64::from(trim.start), trim.end.map_or(i64::MAX, i64::from));
    let mut shown = 0_i64;
    let mut inside = false;
    let mut clip = Vec::new();
    for picture in pictures {
        if picture.gop_start {
            let frame = shown.saturating_add(1) / 2;
            inside = (start..end).contains(&frame);
        }
        shown = shown.saturating_add(picture.fields);
        if inside {
            clip.push(*picture);
        }
    }
    clip
}

/// The pictures of the MPEG-2 video at `path`, which goes on a DVD of `standard` as it is: a program or transport
/// stream's index has them, an elementary stream is read through for them, once.
fn pictures(path: &Path, standard: VideoStandard) -> Option<Arc<Vec<SizedPicture>>> {
    type Known =
        Mutex<HashMap<(PathBuf, u64, Option<std::time::SystemTime>), Arc<Vec<SizedPicture>>>>;
    static KNOWN: OnceLock<Known> = OnceLock::new();
    // (M6.946: a program stream too. Read as if it were the video alone, its sound counted as the pictures'.)
    if prepare::is_program_stream_file(path) || !prepare::is_passthrough(path, standard) {
        let plan = prepare::container_video(path, standard)?;
        let pictures = plan.pictures.iter();
        let sized = pictures.map(|&(bytes, fields, gop_start)| SizedPicture {
            bytes,
            fields,
            gop_start,
        });
        return Some(Arc::new(sized.collect()));
    }
    let metadata = std::fs::metadata(path).ok()?;
    let key = (path.to_path_buf(), metadata.len(), metadata.modified().ok());
    let known = KNOWN.get_or_init(Mutex::default);
    if let Some(found) = known.lock().ok()?.get(&key) {
        return Some(Arc::clone(found));
    }
    let (video, _) = source::load_video(path).ok()?;
    let sized = video.pictures.iter().map(|picture| SizedPicture {
        bytes: picture.len as u64,
        fields: 2 + i64::from(picture.repeat_first_field),
        gop_start: picture.gop_start,
    });
    let found: Arc<Vec<_>> = Arc::new(sized.collect());
    let _ = known.lock().ok()?.insert(key, Arc::clone(&found));
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::super::{build_stops, refusal};
    use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
    use disccraft_project::{AudioTrack, Project};
    use std::error::Error;

    /// Two seconds of NTSC noise of `levels` levels, at up to 9 Mbps.
    fn video(levels: u8) -> Result<Vec<u8>, Box<dyn Error>> {
        noise(levels, 60, 9_000_000)
    }

    /// `frames` NTSC frames of noise of `levels` levels, at up to `rate` bits a second.
    fn noise(levels: u8, frames: u32, rate: u32) -> Result<Vec<u8>, Box<dyn Error>> {
        let mut encoder = Encoder::new(EncoderConfig {
            standard: disccraft_mpeg2venc::Standard::Ntsc,
            gop_size: 15,
            bitrate: rate,
            max_bitrate: rate,
            wide: false,
            format: Format::Sd,
            pulldown: false,
        })?;
        let mut stream = Vec::new();
        let mut seed = 1_u32;
        for _ in 0..frames {
            let mut noise = || {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 16).to_le_bytes()[0] % levels
            };
            stream.extend(encoder.encode_frame(&disccraft_mpeg2venc::Frame420 {
                width: 720,
                height: 480,
                y: (0..720 * 480).map(|_| noise()).collect(),
                cb: vec![128; 360 * 240],
                cr: vec![128; 360 * 240],
            })?);
        }
        stream.extend(encoder.finish());
        Ok(stream)
    }

    /// Two seconds of silence: 16 bits, 48 kHz, stereo (1.5 Mbps on the disc).
    fn sound() -> Vec<u8> {
        silence(2, 2)
    }

    /// `seconds` of silence: 16 bits, 48 kHz, `channels` channels.
    fn silence(seconds: u32, channels: u16) -> Vec<u8> {
        let block = channels * 2;
        let data = vec![0_u8; (seconds * 48_000 * u32::from(block)) as usize];
        let mut wav = b"RIFF".to_vec();
        wav.extend(u32::try_from(36 + data.len()).unwrap_or(0).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16_u32.to_le_bytes());
        for value in [1_u16, channels] {
            wav.extend(value.to_le_bytes());
        }
        wav.extend(48_000_u32.to_le_bytes());
        wav.extend((48_000 * u32::from(block)).to_le_bytes());
        for value in [block, 16] {
            wav.extend(value.to_le_bytes());
        }
        wav.extend(b"data");
        wav.extend(u32::try_from(data.len()).unwrap_or(0).to_le_bytes());
        wav.extend(data);
        wav
    }

    /// M6.868: video that cannot be sent beside the sound is said before the build, which stopped at it once everything
    /// had been converted; what can be sent is not. M6.986: also that of a program stream.
    #[test]
    fn video_that_cannot_be_sent_beside_its_sound_is_found() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("stops-rate")?;
        let (path, wav) = (dir.path().join("a.m2v"), dir.path().join("a.wav"));
        let coded = video(u8::MAX)?;
        std::fs::write(&path, &coded)?;
        std::fs::write(&wav, sound())?;
        let packed = dir.path().join("a.mpg");
        std::fs::write(&packed, super::super::tests::packed(&coded, 2000)?)?;
        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let packed = project.add_asset(&packed)?;
        let sound = project.add_asset(&wav)?;
        let timeline = project.add_timeline(asset, None)?;
        project.settings.first_play = disccraft_project::Link::Timeline {
            id: timeline,
            chapter: 0,
        };
        for (video, tracks, said) in [
            (asset, 0, false),
            (asset, 2, true),
            (packed, 0, false),
            (packed, 2, true),
        ] {
            let found = project.timeline_mut(timeline).ok_or("no timeline")?;
            found.video = video;
            found.audio = vec![AudioTrack::of(sound); tracks];
            let codes: Vec<&str> = build_stops(&project).iter().map(|stop| stop.code).collect();
            let expected = if said {
                vec!["timelineBitrateTooHigh"]
            } else {
                Vec::new()
            };
            assert_eq!(codes, expected, "{tracks}");
            assert_eq!(refusal(&project).is_some(), said);
        }
        Ok(())
    }

    /// The project of a timeline of the video `coded`, beside `channels` channels of PCM as long as `frames` frames.
    fn beside_pcm(
        dir: &std::path::Path,
        coded: &[u8],
        frames: u32,
        channels: u16,
    ) -> Result<(Project, disccraft_project::AssetId), Box<dyn Error>> {
        let (path, wav) = (dir.join("a.m2v"), dir.join(format!("{channels}.wav")));
        std::fs::write(&path, coded)?;
        std::fs::write(&wav, silence(frames.div_ceil(30), channels))?;
        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let sound = project.add_asset(&wav)?;
        let timeline = project.add_timeline(asset, None)?;
        project.settings.first_play = disccraft_project::Link::Timeline {
            id: timeline,
            chapter: 0,
        };
        let found = project.timeline_mut(timeline).ok_or("no timeline")?;
        found.audio = vec![AudioTrack::of(sound)];
        Ok((project, asset))
    }

    /// M6.1037: the packs of a DVD hold whole frames of PCM, which leaves some of them empty: a video with the room for
    /// its sound's bit rate, but not for its packs, was refused only at the end of the build.
    #[test]
    fn video_without_the_room_for_the_packs_of_its_pcm_is_found() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("stops-packs")?;
        let coded = noise(u8::MAX, 150, 5_900_000)?;
        // 6.4 Mbps of it; of five channels 3.84 Mbps, 4.8 in its packs; of six 4.6 and 4.8.
        for (channels, said) in [(2, false), (4, false), (5, true)] {
            let (project, _) = beside_pcm(dir.path(), &coded, 150, channels)?;
            let rates = crate::timeline_rates(&project);
            let rate = rates.first().ok_or("no rate")?;
            assert!(rate.total() <= crate::TimelineRate::LIMIT, "{rate:?}");
            assert_eq!(refusal(&project).is_some(), said, "{channels}: {rate:?}");
            let out = dir.path().join(format!("disc{channels}"));
            let cache = dir.path().join("cache");
            let built = crate::build_video_ts_with(&project, &out, &cache, &mut |_, _| {});
            assert_eq!(built.is_err(), said, "{channels}");
        }
        Ok(())
    }

    /// M6.1037: a disc's estimate has what the packs of PCM leave empty: with five or eight channels, a fifth to a third
    /// of them, it was that much too small.
    #[test]
    fn the_empty_part_of_pcms_packs_is_in_the_estimate() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("stops-pcm-size")?;
        let coded = noise(1, 150, 2_000_000)?;
        for channels in [2, 5, 8] {
            let (project, _) = beside_pcm(dir.path(), &coded, 150, channels)?;
            let estimate = crate::estimate(&project)?;
            let (_, said) = estimate.timelines.first().ok_or("no timeline")?;
            let out = dir.path().join(format!("disc{channels}"));
            let cache = dir.path().join("cache");
            let _ = crate::build_video_ts_with(&project, &out, &cache, &mut |_, _| {})?;
            let vob = std::fs::metadata(out.join("VIDEO_TS/VTS_01_1.VOB"))?.len();
            let off = said.abs_diff(vob);
            assert!(off * 25 < vob, "{channels}: {said} said, {vob} made");
        }
        Ok(())
    }

    /// M6.1037: DTS counts with what its packs leave empty, as a file beside a video and as the sound inside one (M6.1040):
    /// only one frame of 768 kbit/s goes in each.
    #[test]
    fn dts_inside_a_video_counts_with_its_packs() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("stops-dts-size")?;
        let (video, sound) = (dir.path().join("a.m2v"), dir.path().join("a.dts"));
        std::fs::write(&video, noise(1, 150, 2_000_000)?)?;
        // Five seconds of it: 48 kHz, 512 samples, 2.0, 1,024 bytes.
        let mut frame = vec![
            0x7F, 0xFE, 0x80, 0x01, 0xFC, 0x3C, 0x3F, 0xF0, 0xB5, 0xE0, 0x00,
        ];
        frame.resize(1024, 0);
        std::fs::write(&sound, frame.repeat(469))?;
        let film = dir.path().join("film.vob");
        for (name, video) in [("beside", &video), ("inside", &film)] {
            let mut project = Project::default();
            let video = project.add_asset(video)?;
            let timeline = project.add_timeline(video, None)?;
            project.settings.first_play = disccraft_project::Link::Timeline {
                id: timeline,
                chapter: 0,
            };
            if name == "beside" {
                let sound = project.add_asset(&sound)?;
                let found = project.timeline_mut(timeline).ok_or("no timeline")?;
                found.audio = vec![AudioTrack::of(sound)];
            }
            let rates = crate::timeline_rates(&project);
            let rate = rates.first().ok_or("no rate")?;
            assert_eq!((rate.audio, rate.packed), (1_512_000, 1_512_000), "{name}");
            let estimate = crate::estimate(&project)?;
            let (_, said) = estimate.timelines.first().ok_or("no timeline")?;
            let project = crate::with_clip_sounds(&project);
            let (out, cache) = (dir.path().join(name), dir.path().join("cache"));
            let _ = crate::build_video_ts_with(&project, &out, &cache, &mut |_, _| {})?;
            let vob = out.join("VIDEO_TS/VTS_01_1.VOB");
            let made = std::fs::metadata(&vob)?.len();
            assert!(
                said.abs_diff(made) * 25 < made,
                "{name}: {said} said, {made} made"
            );
            // The title made of the two is the video with sound of its own.
            let _ = std::fs::copy(&vob, dir.path().join("film.vob"))?;
        }
        Ok(())
    }

    /// M6.1037: a converted video that cannot be sent beside the packs of its sound is converted again for what they
    /// leave it. It was made at 85 % of its rate.
    #[test]
    fn a_video_is_made_again_for_the_room_its_sound_leaves() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("packs-room")?;
        let coded = noise(u8::MAX, 150, 9_000_000)?;
        // 5.1: 4.6 Mbps, which leaves 5.2 of 9.8; and 4.8 in its packs, beside which a DVD has 5.07.
        let (mut project, asset) = beside_pcm(dir.path(), &coded, 150, 6)?;
        let found = project.assets.get_mut(&asset).ok_or("no asset")?;
        found.transcode_kbps = Some(8_000);
        assert_eq!(refusal(&project), None);
        let cache = dir.path().join("cache");
        let out = dir.path().join("disc");
        let _ = crate::build_video_ts_with(&project, &out, &cache, &mut |_, _| {})?;
        let mut rates = Vec::new();
        for file in std::fs::read_dir(&cache)? {
            let path = file?.path();
            if path.extension().is_some_and(|extension| extension == "m2v") {
                let (video, _) = crate::source::load_video(&path)?;
                rates.push(video.sequence.bit_rate_400 * 400);
            }
        }
        rates.sort_unstable();
        assert_eq!(rates.len(), 2, "{rates:?}");
        assert!(
            rates
                .first()
                .is_some_and(|rate| (4_950_000..5_070_000).contains(rate)),
            "{rates:?}"
        );
        Ok(())
    }

    /// M6.868: converted clips whose large pictures come one after another where they are cut and joined, more than the
    /// disc is read in time for, are converted again with lower peaks: the build ended at them, after all the conversions.
    #[test]
    fn clips_that_cannot_be_sent_where_they_are_joined_are_made_again() -> Result<(), Box<dyn Error>>
    {
        let dir = disccraft_test_support::TempDir::new("joined-peaks")?;
        let (path, wav) = (dir.path().join("a.m2v"), dir.path().join("a.wav"));
        std::fs::write(&path, video(120)?)?;
        std::fs::write(&wav, sound())?;
        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let sound = project.add_asset(&wav)?;
        let timeline = project.add_timeline(asset, None)?;
        project.settings.first_play = disccraft_project::Link::Timeline {
            id: timeline,
            chapter: 0,
        };
        let found = project.assets.get_mut(&asset).ok_or("no asset")?;
        found.transcode_kbps = Some(8_000);
        // Two seconds, its first picture five times, and the two seconds.
        let whole = disccraft_project::ClipTrim::default();
        let first = disccraft_project::ClipTrim {
            start: 0,
            end: Some(1),
        };
        let found = project.timeline_mut(timeline).ok_or("no timeline")?;
        found.audio = vec![AudioTrack::of(sound)];
        found.more_video = vec![asset; 6];
        found.video_trims = vec![whole, first, first, first, first, first, whole];
        assert_eq!(refusal(&project), None);
        let cache = dir.path().join("cache");
        let out = dir.path().join("disc");
        let _ = crate::build_video_ts_with(&project, &out, &cache, &mut |_, _| {})?;
        // (At the usual rate first.)
        let names =
            std::fs::read_dir(&cache)?.filter_map(|file| file.ok()?.file_name().into_string().ok());
        assert_eq!(
            names.filter(|name| name.ends_with(".joined.m2v")).count(),
            2
        );
        Ok(())
    }
}
