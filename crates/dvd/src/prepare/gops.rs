//! The GOPs of the videos that fit a DVD, and those longer than DVD-Video allows (36 fields in NTSC, 30 in PAL, as they are
//! shown). M6.1033: a video is converted when its titles play one of those, as Encore does it and as any other video that
//! does not fit is. (M6.946: it went on the disc as it was, with a warning, up to what the multiplexer puts in a VOBU; one
//! of more than a second stopped the build.)
//!
//! M6.1034: and those longer than a Blu-ray's, of the videos that go on one as they are ([`bd_long_gops`]). What Encore does
//! with those is not known, so they are told of and not converted.

use super::{DvdMisfit, asset_goes_as_is, container_video, is_passthrough, played_parts};
use crate::h264_cut::TICKS_PER_SECOND;
use disccraft_project::{AssetId, AssetKind, ClipTrim, DiscKind, Project, Tick, VideoStandard};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// The GOPs of a video file that goes on the disc as it is.
#[derive(Debug)]
pub(crate) struct FileGops {
    /// The frames they start on.
    pub(crate) starts: Vec<i64>,
    /// How many fields each is shown for.
    pub(crate) fields: Vec<i64>,
    /// Where they are in the file, for an elementary stream.
    pub(crate) offsets: Vec<u64>,
    /// How many frames the video is shown for.
    pub(crate) frames: i64,
    /// It is film with soft pulldown.
    pub(crate) film: bool,
}

/// The GOPs of the MPEG-2 video at `path`, which fits a DVD of `standard`: an elementary stream and an ordinary program
/// stream are read through for them, once ([`disccraft_transcode::groups`], ahead when a project is opened); those of a
/// transport stream, and of a program stream that starts in the middle of a GOP or is of several recordings, are in its
/// index. (M6.946: a program stream was read as if it were the video alone, sound and all, so that its GOPs were elsewhere
/// and every trim of it stopped the build.)
pub(crate) fn file_gops(path: &Path, standard: VideoStandard) -> Option<FileGops> {
    let plan = (!is_passthrough(path, standard)).then(|| container_video(path, standard));
    let Some(plan) = plan.flatten() else {
        // (Also one of a smaller picture size, and MPEG-1 video, whose index is not looked into.)
        return read_through(path);
    };
    let mut fields: Vec<i64> = Vec::with_capacity(plan.starts.len());
    for &(_, shown, starts_gop) in plan.pictures.iter() {
        match fields.last_mut() {
            Some(last) if !starts_gop => *last = last.saturating_add(shown),
            _ => fields.push(shown),
        }
    }
    Some(FileGops {
        starts: plan.starts,
        fields,
        offsets: Vec::new(),
        frames: plan.frames,
        film: plan.pulldown,
    })
}

/// The GOPs of the MPEG-2 video at `path`, an elementary stream or (without their offsets) a program stream, read through.
pub(crate) fn read_through(path: &Path) -> Option<FileGops> {
    let groups = disccraft_transcode::groups(path)?;
    let frames = |fields: &i64| fields / 2 + fields % 2;
    Some(FileGops {
        starts: groups.before.iter().map(frames).collect(),
        fields: groups.lengths().collect(),
        offsets: groups.offsets.clone(),
        frames: groups.gops.frames,
        film: groups.has_pulldown(),
    })
}

/// A GOP longer than DVD-Video allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LongGop {
    /// The fields it is shown for.
    pub fields: i64,
    /// The frame of the video it starts on.
    pub start: i64,
    /// The TV standard of the disc.
    pub standard: VideoStandard,
}

impl LongGop {
    /// The most fields a DVD's GOP is shown for.
    fn most(standard: VideoStandard) -> i64 {
        match standard {
            VideoStandard::Ntsc => 36,
            VideoStandard::Pal => 30,
        }
    }

    /// The frames it is shown for (half a one counts as one).
    #[must_use]
    pub fn frames(&self) -> i64 {
        self.fields.saturating_add(1) / 2
    }

    /// The most frames a DVD's GOP is shown for.
    #[must_use]
    pub fn most_frames(&self) -> i64 {
        Self::most(self.standard) / 2
    }
}

/// The GOPs of `path` longer than a DVD of `standard` allows, in order. Looked up once while the file stays as it is: it is
/// asked for whenever it is asked whether a video goes on the disc as it is.
fn long_ones(path: &Path, standard: VideoStandard) -> Arc<[LongGop]> {
    type Key = (PathBuf, u64, Option<std::time::SystemTime>, bool);
    static KNOWN: OnceLock<Mutex<HashMap<Key, Arc<[LongGop]>>>> = OnceLock::new();
    let Ok(metadata) = std::fs::metadata(path) else {
        return Arc::from([]);
    };
    let pal = standard == VideoStandard::Pal;
    let key = (
        path.to_path_buf(),
        metadata.len(),
        metadata.modified().ok(),
        pal,
    );
    let known = KNOWN.get_or_init(Mutex::default);
    let found = known.lock().ok().and_then(|known| known.get(&key).cloned());
    if let Some(found) = found {
        return found;
    }
    // (A file that cannot be read now may be the next time.)
    let Some(gops) = file_gops(path, standard) else {
        return Arc::from([]);
    };
    let all = gops.starts.iter().zip(&gops.fields);
    let long = all.filter(|(_, fields)| **fields > LongGop::most(standard));
    let found: Arc<[LongGop]> = long
        .map(|(&start, &fields)| LongGop {
            fields,
            start,
            standard,
        })
        .collect();
    if let Ok(mut known) = known.lock() {
        let _ = known.insert(key, Arc::clone(&found));
    }
    found
}

/// Why the GOPs of the video at `path`, which fits a DVD otherwise, have it converted for one: the longest over what a DVD
/// allows that the titles of `project` play. One outside what is played (a clip trimmed to the rest of the file) does not
/// count; a file that no title plays yet is taken as a whole.
pub(super) fn misfit(project: &Project, path: &Path) -> Option<DvdMisfit> {
    let standard = project.settings.standard;
    let long = long_ones(path, standard);
    if long.is_empty() {
        return None;
    }
    let mut parts = played_parts(project, path);
    if parts.is_empty() {
        parts.push(ClipTrim::default());
    }
    let is_played = |gop: &&LongGop| {
        // (A trim goes to the GOP nearest it.)
        let middle = gop.start.saturating_add(gop.fields / 4);
        parts.iter().any(|part| {
            i64::from(part.start) <= middle && part.end.is_none_or(|end| middle < i64::from(end))
        })
    };
    long.iter()
        .filter(is_played)
        .max_by_key(|gop| (gop.fields, std::cmp::Reverse(gop.start)))
        .map(|gop| DvdMisfit::LongGop(*gop))
        .or_else(|| {
            // One cut inside a GOP while it was converted (and the part with the long one taken away since) stays so: as it
            // is, it could only be cut at its GOPs, and the build would stop.
            let gops = file_gops(path, standard)?;
            let at_a_gop = |frame: u32| {
                let frame = i64::from(frame);
                frame >= gops.frames || gops.starts.binary_search(&frame).is_ok()
            };
            let cut = parts
                .iter()
                .all(|part| at_a_gop(part.start) && part.end.is_none_or(at_a_gop));
            (!gops.film && !cut).then_some(DvdMisfit::Cut)
        })
}

/// The frames a clip of the video at `path` can be cut on once it goes on a DVD as it is (its GOPs and its end), when it has
/// GOPs longer than a DVD allows: a trim that leaves those out goes to one of them.
#[must_use]
pub fn long_gop_cuts(project: &Project, path: &Path) -> Option<Vec<i64>> {
    let standard = project.settings.standard;
    if project.settings.kind != DiscKind::Dvd || long_ones(path, standard).is_empty() {
        return None;
    }
    let gops = file_gops(path, standard)?;
    let mut cuts = gops.starts;
    cuts.push(gops.frames);
    Some(cuts)
}

/// M6.1034: a GOP longer than a Blu-ray's, of a video that goes on the disc as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BdLongGop {
    /// The frames it is shown for.
    pub frames: u32,
    /// The most a Blu-ray's has at the video's frame rate and bit rate.
    pub most: u32,
    /// When it starts, from the start of the file on.
    pub start: Tick,
}

/// The videos that `project`'s titles have on a Blu-ray as they are, and that play a GOP longer than a Blu-ray's there (one
/// second; two when the video is never faster than 15 Mbit/s: docs/formats/bdmv.md), each with its longest one.
#[must_use]
pub fn bd_long_gops(project: &Project) -> Vec<(AssetId, BdLongGop)> {
    if project.settings.kind != DiscKind::BluRay {
        return Vec::new();
    }
    let videos = project.assets.values();
    let videos = videos.filter(|asset| asset.kind == AssetKind::Video);
    let long = videos.filter_map(|asset| {
        let path = asset.media_file();
        let parts = played_parts(project, &path);
        // (The file is not looked into when no title plays it.)
        if parts.is_empty() || !asset_goes_as_is(project, asset.id) {
            return None;
        }
        Some((asset.id, longest_on_bd(project, &path, &parts)?))
    });
    long.collect()
}

/// The longest GOP over a Blu-ray's that `parts` play of the video at `path`.
fn longest_on_bd(project: &Project, path: &Path, parts: &[ClipTrim]) -> Option<BdLongGop> {
    /// The bit rate up to which a GOP may be shown for two seconds.
    const SLOW: f64 = 15e6;
    let long = disccraft_transcode::long_groups(path);
    let clock = project.settings.frame_rate();
    let rate = match crate::BdVideoFormat::of_path(project, path) {
        Some(format) => f64::from(format.rate.0) / f64::from(format.rate.1.max(1)),
        None => clock.tick_of(1).seconds().recip(),
    };
    let most = rate.round() as u32 * if long.rate <= SLOW { 2 } else { 1 };
    let time = |frame: u32| clock.tick_of(i64::from(frame)).seconds();
    let is_played = |(start, length): &&(f64, f64)| {
        // (A clip is cut at the GOPs, or nearly.)
        let middle = start + length / 2.0;
        parts
            .iter()
            .any(|part| time(part.start) <= middle && part.end.is_none_or(|end| middle < time(end)))
    };
    let played = long.groups.iter().filter(is_played);
    let played = played.map(|(start, length)| BdLongGop {
        frames: (length * rate).round() as u32,
        most,
        start: Tick((start * TICKS_PER_SECOND as f64).round() as i64),
    });
    played
        .filter(|gop| gop.frames > most)
        .max_by_key(|gop| (gop.frames, std::cmp::Reverse(gop.start)))
}

#[cfg(test)]
mod tests {
    use super::{LongGop, file_gops};
    use crate::prepare::{
        DvdMisfit, asset_goes_as_is, dvd_mismatch, long_gops, plays_other_kinds, video_fits_as_is,
    };
    use crate::stops::build_stops;
    use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
    use disccraft_project::{
        AssetId, ClipTrim, DiscKind, ParentalChapter, Project, TimelineId, VideoStandard,
    };
    use disccraft_psmux::mux::{MuxInput, mux_vobs};
    use std::error::Error;
    use std::path::Path;

    /// Pictures of one colour in GOPs of `gops` pictures, as another encoder makes them: ours starts one after as many as a
    /// DVD allows, so its pictures are put together here.
    fn video(
        standard: VideoStandard,
        gops: &[usize],
        pulldown: bool,
    ) -> Result<Vec<u8>, Box<dyn Error>> {
        let (standard, height) = match standard {
            VideoStandard::Ntsc => (disccraft_mpeg2venc::Standard::Ntsc, 480),
            VideoStandard::Pal => (disccraft_mpeg2venc::Standard::Pal, 576),
        };
        let lines = usize::from(height);
        let picture = disccraft_mpeg2venc::Frame420 {
            width: 720,
            height,
            y: vec![120; 720 * lines],
            cb: vec![128; 360 * lines / 2],
            cr: vec![128; 360 * lines / 2],
        };
        // Eight pictures: all that start a GOP, and one that does with those behind it. (Pulldown repeats every four.)
        let coded = |gop_size: u16| -> Result<Vec<Vec<u8>>, Box<dyn Error>> {
            let mut encoder = Encoder::new(EncoderConfig {
                standard,
                gop_size,
                bitrate: 2_000_000,
                max_bitrate: 8_000_000,
                wide: false,
                format: Format::Sd,
                pulldown,
            })?;
            let pictures = (0..8).map(|_| encoder.encode_frame(&picture));
            Ok(pictures.collect::<Result<_, _>>()?)
        };
        let (first, behind) = (coded(1)?, coded(8)?);
        let mut stream = Vec::new();
        let places = gops.iter().flat_map(|length| 0..*length);
        for (index, place) in places.enumerate() {
            let mut picture = match place {
                0 => first[index % 4].clone(),
                _ => behind[4 + index % 4].clone(),
            };
            // The picture header's temporal_reference: 10 bits behind its start code.
            let start = picture.windows(4).position(|code| code == [0, 0, 1, 0]);
            let header = start.ok_or("no picture header")? + 4;
            picture[header] = u8::try_from(place >> 2)?;
            picture[header + 1] = (picture[header + 1] & 0x3F) | (u8::try_from(place & 3)? << 6);
            stream.extend(picture);
        }
        stream.extend([0, 0, 1, 0xB7]);
        Ok(stream)
    }

    /// The video in the packs of a DVD's own program stream.
    fn packed(stream: &[u8], ntsc: bool) -> Result<Vec<u8>, Box<dyn Error>> {
        let video = disccraft_psmux::es::parse_video(stream, crate::source::START_DTS)?;
        let input = MuxInput {
            video: &video,
            video_data: &stream.to_vec(),
            audio: Vec::new(),
            audio_start_pts: 0,
            cell_starts: vec![0],
            vob_id: 1,
            ntsc,
            subpictures: Vec::new(),
        };
        let mut sink = disccraft_psmux::sink::MemorySink::default();
        let _ = mux_vobs(&input, &mut sink)?;
        Ok(sink.sectors.concat())
    }

    /// A DVD project whose one timeline plays the file at `path`.
    fn playing(
        path: &Path,
        standard: VideoStandard,
    ) -> Result<(Project, AssetId, TimelineId), Box<dyn Error>> {
        let mut project = Project::default();
        project.settings.standard = standard;
        let asset = project.add_asset(path)?;
        let timeline = project.add_timeline(asset, None)?;
        Ok((project, asset, timeline))
    }

    /// The frames of the GOP `asset` is converted for.
    fn longest(project: &Project, asset: AssetId) -> Option<(i64, i64)> {
        match dvd_mismatch(project, asset)? {
            DvdMisfit::LongGop(gop) => Some((gop.frames(), gop.start)),
            DvdMisfit::Shape | DvdMisfit::Changes | DvdMisfit::Cut => None,
        }
    }

    /// M6.1033: a video with a longer GOP than DVD-Video allows is converted for a DVD, as any other that does not fit; one
    /// with none goes there as it is. (The longest, of more than a second, stopped the build.)
    #[test]
    fn video_with_gops_a_dvd_does_not_allow_is_converted() -> Result<(), Box<dyn Error>> {
        use VideoStandard::{Ntsc, Pal};
        let dir = disccraft_test_support::TempDir::new("long-gops")?;
        for (standard, gop, pulldown, told) in [
            (Ntsc, 18, false, None),
            (Ntsc, 19, false, Some(19)),
            (Ntsc, 30, false, Some(30)),
            (Ntsc, 90, false, Some(90)),
            (Pal, 15, false, None),
            (Pal, 16, false, Some(16)),
            (Pal, 26, false, Some(26)),
            // Film: 14 pictures are shown for 35 fields, 15 for 37 or 38, 24 for 60.
            (Ntsc, 14, true, None),
            (Ntsc, 15, true, Some(19)),
            (Ntsc, 24, true, Some(30)),
        ] {
            let what = format!("{standard:?} {gop} {pulldown}");
            let path = dir.path().join(format!("{gop}{pulldown}.m2v"));
            std::fs::write(&path, video(standard, &[gop, gop, gop, 2], pulldown)?)?;
            let (mut project, asset, timeline) = playing(&path, standard)?;
            assert_eq!(asset_goes_as_is(&project, asset), told.is_none(), "{what}");
            assert_eq!(video_fits_as_is(&project, asset), told.is_none(), "{what}");
            let found = longest(&project, asset).map(|(frames, _)| frames);
            assert_eq!(found, told, "{what}");
            assert_eq!(long_gops(&project).len(), usize::from(told.is_some()));
            assert_eq!(build_stops(&project), [], "{what}");
            // With a quality preset it is converted for that.
            let found = project.assets.get_mut(&asset).ok_or("no asset")?;
            found.transcode_kbps = Some(5000);
            assert_eq!(long_gops(&project), [], "{what}");
            assert!(!asset_goes_as_is(&project, asset), "{what}");
            // Before a title plays it too (it is said when it comes), and not on a Blu-ray.
            let found = project.assets.get_mut(&asset).ok_or("no asset")?;
            found.transcode_kbps = None;
            let _ = project.timelines.remove(&timeline);
            assert_eq!(asset_goes_as_is(&project, asset), told.is_none(), "{what}");
            assert_eq!(long_gops(&project), [], "{what}");
            project.settings.kind = DiscKind::BluRay;
            project.settings.bd_video = disccraft_project::BdVideo::Sd;
            assert!(asset_goes_as_is(&project, asset), "{what}");
        }
        Ok(())
    }

    /// M6.1033: a long GOP at either end of a file that is trimmed off, or in the middle between two clips, is not on the
    /// disc, and the video is not converted for it; as packed as bare video.
    #[test]
    fn only_the_gops_that_play_count() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("long-gops-played")?;
        let stream = video(VideoStandard::Ntsc, &[25, 15, 15, 20, 15, 22], false)?;
        let (bare, pack) = (dir.path().join("a.m2v"), dir.path().join("a.vob"));
        std::fs::write(&bare, &stream)?;
        std::fs::write(&pack, packed(&stream, true)?)?;
        for path in [bare, pack] {
            let gops = file_gops(&path, VideoStandard::Ntsc).ok_or("no GOPs")?;
            assert_eq!(gops.starts, [0, 25, 40, 55, 75, 90]);
            let (mut project, asset, timeline) = playing(&path, VideoStandard::Ntsc)?;
            let trim = |start, end| ClipTrim { start, end };
            for (trims, told) in [
                (vec![], Some((25, 0))),
                (vec![trim(25, None)], Some((22, 90))),
                (vec![trim(25, Some(90))], Some((20, 55))),
                (vec![trim(25, Some(55))], None),
                (vec![trim(75, Some(90))], None),
                (vec![trim(25, Some(55)), trim(75, Some(90))], None),
                (vec![trim(25, Some(55)), trim(75, None)], Some((22, 90))),
            ] {
                let found = project.timeline_mut(timeline).ok_or("no timeline")?;
                found.more_video = vec![asset; trims.len().saturating_sub(1)];
                found.video_trims.clone_from(&trims);
                assert_eq!(longest(&project, asset), told, "{trims:?}");
                assert_eq!(asset_goes_as_is(&project, asset), told.is_none());
                assert_eq!(build_stops(&project), [], "{trims:?}");
            }
            // Cut inside a GOP while it was converted: it stays so, though the long ones are gone.
            for (start, end) in [(30, 55), (25, 50)] {
                let found = project.timeline_mut(timeline).ok_or("no timeline")?;
                found.more_video = Vec::new();
                found.video_trims = vec![trim(start, Some(end))];
                assert_eq!(dvd_mismatch(&project, asset), Some(DvdMisfit::Cut));
                assert!(!asset_goes_as_is(&project, asset));
                assert_eq!(build_stops(&project), []);
                assert_eq!(long_gops(&project), []);
            }
            // In place of a chapter it plays from its start to its end.
            let other = dir.path().join("b.m2v");
            std::fs::write(&other, video(VideoStandard::Ntsc, &[15, 15], false)?)?;
            let other = project.add_asset(&other)?;
            let found = project.timeline_mut(timeline).ok_or("no timeline")?;
            (found.video, found.more_video) = (other, Vec::new());
            found.video_trims.clear();
            let second = project.add_timeline(asset, None)?;
            let found = project.timeline_mut(second).ok_or("no timeline")?;
            found.video_trims = vec![trim(25, Some(55))];
            assert_eq!(longest(&project, asset), None);
            let found = project.timeline_mut(timeline).ok_or("no timeline")?;
            found.parental_chapters = vec![ParentalChapter {
                chapter: 0,
                alternative: asset,
                level: 8,
            }];
            assert_eq!(longest(&project, asset), Some((25, 0)));
            assert!(!plays_other_kinds(&project, &path));
        }
        Ok(())
    }

    /// M6.1033: the smaller picture sizes of a DVD too (the GOPs of 704 x 480 and 352 x 480 were not looked at).
    #[test]
    fn narrower_video_with_long_gops_is_converted_too() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("long-gops-narrow")?;
        for (gop, told) in [(18, None), (25, Some((25, 0)))] {
            let mut stream = video(VideoStandard::Ntsc, &[gop, gop, gop], false)?;
            // 704 wide, by the first 12 bits behind the sequence headers' start codes.
            let headers: Vec<usize> = (0..stream.len().saturating_sub(5))
                .filter(|at| stream[*at..].starts_with(&[0, 0, 1, 0xB3]))
                .collect();
            for at in headers {
                stream[at + 4..at + 6].copy_from_slice(&[0x2C, 0x01]);
            }
            let (bare, pack) = (dir.path().join("a.m2v"), dir.path().join("a.vob"));
            std::fs::write(&bare, &stream)?;
            std::fs::write(&pack, packed(&stream, true)?)?;
            for path in [bare, pack] {
                let (project, asset, _) = playing(&path, VideoStandard::Ntsc)?;
                assert_eq!(longest(&project, asset), told, "{}", path.display());
                assert_eq!(asset_goes_as_is(&project, asset), told.is_none());
            }
        }
        Ok(())
    }

    #[test]
    fn the_reason_tells_the_longest_gop_and_its_place() {
        let gop = LongGop {
            fields: 50,
            start: 120,
            standard: VideoStandard::Ntsc,
        };
        assert_eq!(
            DvdMisfit::LongGop(gop).to_string(),
            "has a GOP of 25 frames at frame 120, more than the 18 a DVD allows"
        );
        let standard = VideoStandard::Pal;
        assert_eq!(LongGop { standard, ..gop }.most_frames(), 15);
    }
}
