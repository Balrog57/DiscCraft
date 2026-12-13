//! The timelines whose video, which goes on the disc as it is, cannot be sent in time beside their sound (M6.868): the
//! multiplexer stopped at it after all the conversions.

use super::{BuildStop, StopItem};
use crate::prepare::{self, TimelineRate};
use crate::source;
use disccraft_project::{ClipTrim, DiscKind, Project, Timeline, VideoStandard};
use disccraft_psmux::mux::{CodedPicture, Sent};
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
            .find(|timeline| rate.total() > TimelineRate::LIMIT || !timeline.more_video.is_empty());
        if let Some(timeline) = timeline
            && sent_of(project, timeline, rate.audio) == sent
        {
            found.push((timeline, rate));
        }
    }
    found
}

/// How the clips of `timeline` that go on the disc as they are can be sent beside `audio` bits of sound a second. (A
/// converted clip has a rate that leaves it room.)
fn sent_of(project: &Project, timeline: &Timeline, audio: u32) -> Sent {
    let mut worst = Sent::InTime;
    let mut add = |run: &[SizedPicture]| {
        worst = match (worst, run_sent(run, audio, project.settings.standard)) {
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
fn run_sent(pictures: &[SizedPicture], audio: u32, standard: VideoStandard) -> Sent {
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
    disccraft_psmux::mux::sent(&coded, audio)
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
    if !prepare::is_passthrough(path, standard) {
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
        let mut encoder = Encoder::new(EncoderConfig {
            standard: disccraft_mpeg2venc::Standard::Ntsc,
            gop_size: 15,
            bitrate: 9_000_000,
            max_bitrate: 9_000_000,
            wide: false,
            format: Format::Sd,
            pulldown: false,
        })?;
        let mut stream = Vec::new();
        let mut seed = 1_u32;
        for _ in 0..60 {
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
        let data = vec![0_u8; 2 * 48_000 * 4];
        let mut wav = b"RIFF".to_vec();
        wav.extend(u32::try_from(36 + data.len()).unwrap_or(0).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16_u32.to_le_bytes());
        for value in [1_u16, 2] {
            wav.extend(value.to_le_bytes());
        }
        wav.extend(48_000_u32.to_le_bytes());
        wav.extend(192_000_u32.to_le_bytes());
        for value in [4_u16, 16] {
            wav.extend(value.to_le_bytes());
        }
        wav.extend(b"data");
        wav.extend(u32::try_from(data.len()).unwrap_or(0).to_le_bytes());
        wav.extend(data);
        wav
    }

    /// M6.868: video that cannot be sent beside the sound is said before the build, which stopped at it once everything
    /// had been converted; what can be sent is not.
    #[test]
    fn video_that_cannot_be_sent_beside_its_sound_is_found() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("stops-rate")?;
        let (path, wav) = (dir.path().join("a.m2v"), dir.path().join("a.wav"));
        std::fs::write(&path, video(u8::MAX)?)?;
        std::fs::write(&wav, sound())?;
        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let sound = project.add_asset(&wav)?;
        let timeline = project.add_timeline(asset, None)?;
        project.settings.first_play = disccraft_project::Link::Timeline {
            id: timeline,
            chapter: 0,
        };
        for (tracks, said) in [(0, false), (2, true)] {
            let found = project.timeline_mut(timeline).ok_or("no timeline")?;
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
