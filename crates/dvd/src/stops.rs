//! What would stop a build once its conversions have run, found from the project and its files before they begin
//! (M6.867): the build refuses it at its start, and Project Check shows it. (What the project alone tells, such as too
//! many titles, is [`Project::check`]'s.)

mod files;
mod rate;
mod room;
pub use files::sound_left_out;
pub use rate::barely_sent;
pub(crate) use rate::sized_pictures;

use crate::prepare::{self, file_gops};
use disccraft_project::{
    AssetId, DiscKind, MenuId, Project, Tick, Timeline, TimelineId, format_time,
};
use std::path::PathBuf;

/// One thing that stops a build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildStop {
    /// Its code in Project Check.
    pub code: &'static str,
    /// The item it is about.
    pub item: StopItem,
    /// What is wrong with it, to follow the item's name.
    pub text: String,
}

/// What a [`BuildStop`] is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopItem {
    /// The whole disc.
    Disc,
    /// A timeline.
    Timeline(TimelineId),
    /// A slideshow.
    Slideshow(u64),
    /// A menu.
    Menu(MenuId),
    /// A file of the Project panel.
    Asset(AssetId),
}

impl BuildStop {
    /// The problem as Project Check has it: the item by its id ("timeline 3 chapter 2 …").
    #[must_use]
    pub fn message(&self) -> String {
        match self.item {
            StopItem::Disc => self.text.clone(),
            StopItem::Timeline(id) => format!("timeline {} {}", id.0, self.text),
            StopItem::Slideshow(id) => format!("slideshow {id} {}", self.text),
            StopItem::Menu(id) => format!("menu {} {}", id.0, self.text),
            StopItem::Asset(id) => format!("asset {} {}", id.0, self.text),
        }
    }

    /// The problem as a build that refuses it says it: the item by its name.
    fn named(&self, project: &Project) -> String {
        let name = match self.item {
            StopItem::Disc => return self.text.clone(),
            StopItem::Timeline(id) => project.timelines.get(&id).map(|found| &found.name),
            StopItem::Slideshow(id) => project.slideshows.get(&id).map(|found| &found.name),
            StopItem::Menu(id) => project.menus.get(&id).map(|found| &found.name),
            StopItem::Asset(id) => project.assets.get(&id).map(|found| &found.name),
        };
        format!(
            "\"{}\" {}",
            name.map_or("", |name| name.as_str()),
            self.text
        )
    }
}

/// What is wrong with `project` for a build, in one sentence (`None`: nothing).
#[must_use]
pub fn refusal(project: &Project) -> Option<String> {
    let found: Vec<String> = build_stops(project)
        .iter()
        .map(|stop| stop.named(project))
        .collect();
    (!found.is_empty()).then(|| found.join("; "))
}

/// Everything that stops a build of `project` at its files, its clips and chapters, its layer break, or for want of
/// something to play or to press.
#[must_use]
pub fn build_stops(project: &Project) -> Vec<BuildStop> {
    let mut stops = Vec::new();
    nothing_there(project, &mut stops);
    // (The picture's reason first: a file may have one for its sound too.)
    files::too_large(project, &mut stops);
    files::check(project, &mut stops);
    if let Err(text) = project.disc_rom_content() {
        stops.push(BuildStop {
            code: "romContent",
            item: StopItem::Disc,
            text,
        });
    }
    rate::check(project, &mut stops);
    room::check(project, &mut stops);
    for timeline in project.timelines.values() {
        let length = timeline_frames(project, timeline).filter(|frames| *frames > 0);
        if let Some(length) = length {
            past_the_end(project, timeline, length, &mut stops);
        }
        files::parts_of_dts(project, timeline, &mut stops);
        files::flac_not_lpcm(project, timeline, &mut stops);
        if project.settings.kind == DiscKind::Dvd {
            shared_gops(project, timeline, length, &mut stops);
        }
        // (An HD Blu-ray converts a clip that starts elsewhere.)
        if !project.settings.bd_encodes_titles() {
            trims_in_gops(project, timeline, &mut stops);
        }
    }
    stops
}

/// What the disc has nothing of: a title at all, the video of a timeline, the slides of a slideshow, the buttons of a
/// menu. (Project Check warns of these while the project is being made; the disc cannot hold them.)
fn nothing_there(project: &Project, stops: &mut Vec<BuildStop>) {
    let mut stop = |code, item, text: &str| {
        stops.push(BuildStop {
            code,
            item,
            text: text.to_owned(),
        });
    };
    if project.timelines.is_empty() && project.slideshows.is_empty() {
        let text = "the project has no timeline or slideshow to put on a disc";
        stop("noTitles", StopItem::Disc, text);
    }
    for timeline in project.timelines.values() {
        if timeline.is_empty() {
            let item = StopItem::Timeline(timeline.id);
            stop("emptyTimeline", item, "has no video");
        }
    }
    for slideshow in project.slideshows.values() {
        if slideshow.slides.is_empty() {
            let item = StopItem::Slideshow(slideshow.id);
            stop("emptySlideshow", item, "has no slides");
        }
    }
    for menu in project.menus.values() {
        if menu.buttons.is_empty() {
            let item = StopItem::Menu(menu.id);
            stop("menuWithoutButtons", item, "has no buttons");
        }
    }
}

/// How many frames of the disc `timeline` is long. `None` when a clip's length cannot be read.
fn timeline_frames(project: &Project, timeline: &Timeline) -> Option<i64> {
    let mut length = 0_i64;
    for (index, video) in timeline.videos().into_iter().enumerate() {
        let clip = prepare::clip_length(project, video, timeline.video_trim(index))?;
        length = length
            .saturating_add(i64::from(timeline.video_gap(index)))
            .saturating_add(clip);
    }
    Some(length)
}

/// The chapters and the manual layer break of `timeline` that are not on one of its `length` frames.
fn past_the_end(project: &Project, timeline: &Timeline, length: i64, stops: &mut Vec<BuildStop>) {
    let rate = project.settings.frame_rate();
    let outside = |time: Tick| rate.frame_at(rate.snap_nearest(time)) >= length;
    let clock = |time: Tick| format_time(time, &project.settings);
    let end = clock(rate.tick_of(length));
    for (index, chapter) in timeline.chapters.iter().enumerate().skip(1) {
        if outside(chapter.time) {
            stops.push(BuildStop {
                code: "chapterPastEnd",
                item: StopItem::Timeline(timeline.id),
                text: format!(
                    "chapter {} ({}) is past the end of the video ({end})",
                    index + 1,
                    clock(chapter.time)
                ),
            });
        }
    }
    if let Some(time) = prepare::layer_break_time(project, timeline).filter(|time| outside(*time)) {
        stops.push(BuildStop {
            code: "layerBreakPastEnd",
            item: StopItem::Timeline(timeline.id),
            text: format!(
                "layer break ({}) is past the end of the video ({end})",
                clock(time)
            ),
        });
    }
}

/// The chapters of a DVD's `timeline` that would start at the same picture as the one before: a chapter starts a cell
/// at the GOP shown nearest its time, and video that goes on the disc as it is has the GOPs it has. (Video that is
/// converted gets one at every chapter, and so does the black between clips.)
fn shared_gops(
    project: &Project,
    timeline: &Timeline,
    length: Option<i64>,
    stops: &mut Vec<BuildStop>,
) {
    // (The files are read for their GOPs only when there are chapters to place.)
    if timeline.chapters.len() < 2 {
        return;
    }
    let Some(gops) = timeline_gops(project, timeline) else {
        return;
    };
    let rate = project.settings.frame_rate();
    let inside = |time: Tick| length.is_none_or(|length| rate.frame_at(time) < length);
    let chapters = timeline.chapters.iter().map(|chapter| chapter.time);
    for number in gops_taken_twice(chapters.filter(|time| inside(*time)), &gops) {
        let time = |number: usize| {
            let chapter = timeline.chapters.get(number.saturating_sub(1));
            chapter.map_or_else(String::new, |found| {
                format_time(found.time, &project.settings)
            })
        };
        stops.push(BuildStop {
            code: "chaptersShareGop",
            item: StopItem::Timeline(timeline.id),
            text: format!(
                "chapters {} and {number} ({} and {}) fall in the same GOP of the video, which goes on the disc as it is",
                number - 1,
                time(number - 1),
                time(number)
            ),
        });
    }
}

/// The clips of `timeline` that go on the disc as they are and are trimmed to a frame no GOP of theirs starts on: the
/// trim was made while the video was to be converted, or for another file. (Film used as it is takes the nearest GOP.) A
/// start there stopped the build, and an end there put the rest of the file on the disc.
/// And the title's first one when the GOP it starts with needs the one before it and cannot be closed (MPEG-1 video, or
/// fields coded as pictures).
fn trims_in_gops(project: &Project, timeline: &Timeline, stops: &mut Vec<BuildStop>) {
    for (index, video) in timeline.videos().into_iter().enumerate() {
        let trim = timeline.video_trim(index);
        if trim == disccraft_project::ClipTrim::default() {
            continue;
        }
        let problem = || {
            let media = project.assets.get(&video)?.media_file().into_owned();
            let gops = prepare::passes_through(project, &media)
                .then(|| file_gops(&media, project.settings.standard))
                .flatten()?;
            let start = i64::from(trim.start);
            let (at, frame) = (0_usize..)
                .zip(&gops.starts)
                .min_by_key(|(_, frame)| (*frame - start).abs())?;
            let end = trim.end.map(i64::from);
            let ends = end.is_none_or(|end| end >= gops.frames || gops.starts.contains(&end));
            if !gops.film && (*frame != start || !ends) {
                return Some("is trimmed to a frame that starts no GOP of its video");
            }
            let first = index == 0 && trim.start > 0 && timeline.video_gap(index) == 0;
            let offsets = gops.offsets.first().zip(gops.offsets.get(at));
            let (head, offset) = offsets.filter(|_| first)?;
            (prepare::starts_a_title(&media, *head, *offset) == Some(false))
                .then_some("starts the title at a GOP that needs the one before it, in video")
        };
        if let Some(problem) = problem() {
            stops.push(BuildStop {
                code: "trimNotAtGop",
                item: StopItem::Timeline(timeline.id),
                text: format!(
                    "clip {} {problem}, which goes on the disc as it is",
                    index + 1
                ),
            });
        }
    }
}

/// The numbers (from 1) of the chapters at `times` whose nearest of `gops` (seconds, in order) is the one the chapter
/// before took, or one before it.
fn gops_taken_twice(times: impl Iterator<Item = Tick>, gops: &[f64]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut previous: Option<usize> = None;
    for (index, time) in times.enumerate() {
        let seconds = time.seconds();
        // The first of equally near ones, as the multiplexer picks it.
        let after = gops.partition_point(|gop| *gop < seconds);
        let before = after.checked_sub(1);
        let distance = |gop: usize| gops.get(gop).map(|gop| (gop - seconds).abs());
        let nearest = match (before.and_then(distance), distance(after)) {
            (Some(one), Some(other)) if one <= other => before,
            (Some(_), None) => before,
            (_, Some(_)) => Some(after),
            (None, None) => None,
        };
        if nearest.is_some() && nearest <= previous {
            found.push(index + 1);
        }
        previous = nearest.max(previous);
    }
    found
}

/// When the GOPs of `timeline`'s video start on the disc (seconds, in order), when a clip of it goes there as it is;
/// `None` when none does, or the files do not tell.
fn timeline_gops(project: &Project, timeline: &Timeline) -> Option<Vec<f64>> {
    let rate = project.settings.frame_rate();
    let seconds = |frames: i64| rate.tick_of(frames).seconds();
    let videos = timeline.videos();
    let as_it_is = |video: &AssetId| {
        let asset = project.assets.get(video)?;
        let path = asset.media_file().into_owned();
        prepare::passes_through(project, &path).then_some(path)
    };
    let paths: Vec<Option<PathBuf>> = videos.iter().map(as_it_is).collect();
    if paths.iter().all(Option::is_none) {
        return None;
    }
    let mut starts = Vec::new();
    // Where the chapters have GOPs of their own: not in the clips that go as they are.
    let mut kept = Vec::new();
    let mut at = 0_i64;
    for (index, (video, path)) in videos.iter().zip(&paths).enumerate() {
        let trim = timeline.video_trim(index);
        // (The black in front of a clip starts with a GOP too.)
        starts.push(seconds(at));
        at = at.saturating_add(i64::from(timeline.video_gap(index)));
        let begin = seconds(at);
        let clip = prepare::clip_length(project, *video, trim)?;
        at = at.saturating_add(clip);
        starts.push(begin);
        let Some(path) = path else {
            continue;
        };
        let end = seconds(at);
        kept.push((begin, end));
        // Half a frame: the files' times and the timeline's are rounded each its own way.
        let half = seconds(1) / 2.0;
        let gops = file_gops(path, project.settings.standard)?;
        starts.extend(
            gops.starts
                .iter()
                .map(|gop| seconds(gop.saturating_sub(i64::from(trim.start))) + begin)
                .filter(|gop| *gop > begin + half && *gop < end - half),
        );
    }
    let of_their_own = timeline
        .chapters
        .iter()
        .map(|chapter| chapter.time.seconds())
        .filter(|time| !kept.iter().any(|(begin, end)| begin <= time && time < end));
    starts.extend(of_their_own);
    starts.sort_by(f64::total_cmp);
    starts.dedup_by(|a, b| (*a - *b).abs() < 0.001);
    Some(starts)
}

#[cfg(test)]
mod tests {
    use super::{StopItem, build_stops, gops_taken_twice, refusal};
    use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
    use disccraft_project::{
        AssetId, AudioTrack, ClipTrim, DiscKind, Link, MenuBackground, Project, Tick, TimelineId,
    };
    use std::error::Error;

    /// `frames` NTSC pictures of grey with a GOP every 15.
    fn video(frames: usize) -> Result<Vec<u8>, Box<dyn Error>> {
        let mut encoder = Encoder::new(EncoderConfig {
            standard: disccraft_mpeg2venc::Standard::Ntsc,
            gop_size: 15,
            bitrate: 2_000_000,
            max_bitrate: 8_000_000,
            wide: false,
            format: Format::Sd,
            pulldown: false,
        })?;
        let picture = disccraft_mpeg2venc::Frame420 {
            width: 720,
            height: 480,
            y: vec![120; 720 * 480],
            cb: vec![128; 360 * 240],
            cr: vec![128; 360 * 240],
        };
        let mut stream = Vec::new();
        for _ in 0..frames {
            stream.extend(encoder.encode_frame(&picture)?);
        }
        stream.extend(encoder.finish());
        Ok(stream)
    }

    fn codes(project: &Project) -> Vec<&'static str> {
        build_stops(project).iter().map(|stop| stop.code).collect()
    }

    /// A FLAC file of 16-bit stereo at `rate`: one frame of silence (RFC 9639, 8.2 and 9).
    fn silent_flac(rate: u32) -> Vec<u8> {
        const FRAME: [u8; 14] = [
            0xFF, 0xF8, 0xC0, 0x10, 0, 0x50, 0, 0, 0, 0, 0, 0, 0x70, 0x70,
        ];
        let mut file = b"fLaC\x80\0\0\x22".to_vec();
        file.extend([0x10, 0, 0x10, 0, 0, 0, 0, 0, 0, 0]);
        // 20 bits of rate, 3 of channels less one, 5 of bits a sample less one, 36 of samples.
        let form = u64::from(rate) << 44 | 1 << 41 | 15 << 36 | 4096;
        file.extend(form.to_be_bytes());
        file.extend([0; 16]);
        file.extend(FRAME);
        file
    }

    /// M6.1089 (GitHub PR #138): with Require LPCM for FLAC, every FLAC file that a Blu-ray's timeline would have made
    /// Dolby Digital is found, whichever clip of the track it is; not one that goes on as LPCM, one that is not there (an
    /// error of its own), nor any on a DVD.
    #[test]
    fn flac_that_would_be_converted_is_found_on_a_blu_ray_only() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("stops-flac")?;
        let files = [
            ("music.FLAC", 48_000),
            ("old.flac", 44_100),
            ("renamed.bin", 44_100),
            ("lossless.bin", 48_000),
        ];
        for (name, rate) in files {
            std::fs::write(dir.join(name), silent_flac(rate))?;
        }
        let mut project = Project::default();
        let video = project.add_asset(&dir.join("video.m2v"))?;
        let wav = project.add_asset(&dir.join("intro.wav"))?;
        let music = project.add_asset(&dir.join("music.FLAC"))?;
        let old = project.add_asset(&dir.join("old.flac"))?;
        let gone = project.add_asset(&dir.join("gone.flac"))?;
        // By what is in them, as they are imported: their names do not tell.
        let renamed = project.add_asset(&dir.join("renamed.bin"))?;
        let lossless = project.add_asset(&dir.join("lossless.bin"))?;
        let timeline = project.add_timeline(video, None)?;
        let mut joined = AudioTrack::of(wav);
        joined.more.push(AudioTrack::of(music).first_clip());
        let mut moved = AudioTrack::of(music);
        moved.start = 10;
        let mut tracks = [music, old, gone, wav].map(AudioTrack::of).to_vec();
        tracks.extend([joined, moved, AudioTrack::of(renamed)]);
        tracks.push(AudioTrack::of(lossless));
        project
            .timeline_mut(timeline)
            .ok_or("no timeline")?
            .audio
            .extend(tracks);
        let found = |project: &Project| -> Vec<String> {
            let stops = build_stops(project).into_iter();
            let stops = stops.filter(|stop| stop.code == "flacLpcm");
            stops.map(|stop| stop.text).collect()
        };
        project.settings.kind = DiscKind::BluRay;
        project.settings.bd_reject_audio_tail = true;
        assert_eq!(found(&project), [""; 0]);
        project.settings.bd_require_flac_lpcm = true;
        let stops = found(&project);
        let [form, second, late, renamed] = stops.as_slice() else {
            return Err(format!("{stops:?}").into());
        };
        for (text, start) in [
            (form, "audio track 2: \"old\""),
            (renamed, "audio track 7: \"renamed\""),
        ] {
            assert!(
                text.starts_with(start) && text.contains("16 or 24 bits"),
                "{text}"
            );
        }
        for (text, track) in [(second, "audio track 5: "), (late, "audio track 6: ")] {
            assert!(
                text.starts_with(track)
                    && text.contains("\"music\"")
                    && text.contains("used whole"),
                "{text}"
            );
        }
        project.settings.kind = DiscKind::Dvd;
        assert_eq!(found(&project), [""; 0]);
        Ok(())
    }

    fn set_chapters(
        project: &mut Project,
        timeline: TimelineId,
        frames: &[i64],
    ) -> Result<(), Box<dyn Error>> {
        let rate = project.settings.frame_rate();
        let found = project.timeline_mut(timeline).ok_or("no timeline")?;
        found.chapters = frames
            .iter()
            .map(|frame| disccraft_project::Chapter {
                time: rate.tick_of(*frame),
                name: String::new(),
                poster: None,
            })
            .collect();
        Ok(())
    }

    #[test]
    fn chapters_take_the_nearest_gop() {
        let time = |seconds: f64| Tick((seconds * 254_016_000_000.0) as i64);
        let gops: Vec<f64> = (0..10).map(|index| f64::from(index) * 0.5).collect();
        let twice = |times: &[f64]| gops_taken_twice(times.iter().map(|at| time(*at)), &gops);
        assert!(twice(&[0.0, 1.0, 1.5, 2.1]).is_empty());
        // 1.25 s is as near to 1 s as to 1.5 s: the first takes it.
        assert_eq!(twice(&[0.0, 1.0, 1.25]), [3]);
        assert!(twice(&[0.0, 1.0, 1.26]).is_empty());
        assert_eq!(twice(&[0.0, 0.1, 9.0, 9.5]), [2, 4]);
    }

    /// M6.867: the chapters that cannot have a cell each are found on the timeline as the disc has it: its clips
    /// trimmed, with black between them, each with the GOPs of its own file.
    #[test]
    fn chapters_share_no_gop_of_the_clips_they_are_in() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("stops-gops")?;
        let path = dir.path().join("a.m2v");
        std::fs::write(&path, video(60)?)?;
        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let timeline = project.add_timeline(asset, None)?;
        let found = project.timeline_mut(timeline).ok_or("no timeline")?;
        // Frames 15 to 45 of the file; 8 of black; all 60 (GOPs at 38, 53, 68 and 83 of 98).
        found.more_video = vec![asset];
        found.video_trims = vec![
            ClipTrim {
                start: 15,
                end: Some(45),
            },
            ClipTrim::default(),
        ];
        found.video_gaps = vec![0, 8];
        set_chapters(&mut project, timeline, &[0, 15, 30, 33, 38, 53, 80, 97])?;
        assert_eq!(codes(&project), ["chaptersShareGop"; 1]);
        set_chapters(&mut project, timeline, &[0, 15, 30, 33, 38, 53, 70, 97])?;
        assert_eq!(refusal(&project), None);
        // Two in the black, which has a GOP at each; two in one GOP of the second clip.
        set_chapters(&mut project, timeline, &[0, 31, 32, 54, 57])?;
        let message = refusal(&project).ok_or("nothing")?;
        assert!(message.contains("chapters 4 and 5"), "{message}");
        // Converted, each chapter has its own.
        let found = project.assets.get_mut(&asset).ok_or("no asset")?;
        found.transcode_kbps = Some(5000);
        assert_eq!(refusal(&project), None);
        Ok(())
    }

    /// M6.867: a chapter or the layer break of a DVD9 at the end or past it (a project made before the commands kept
    /// them inside).
    #[test]
    fn what_is_past_the_end_is_found() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("stops-end")?;
        let path = dir.path().join("a.m2v");
        std::fs::write(&path, video(60)?)?;
        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let timeline = project.add_timeline(asset, Some("Film".to_owned()))?;
        set_chapters(&mut project, timeline, &[0, 59])?;
        let rate = project.settings.frame_rate();
        let layer_break = |time| Some(disccraft_project::LayerBreakPoint { timeline, time });
        project.settings.capacity = disccraft_project::Capacity::Dvd9;
        project.settings.layer_break = layer_break(rate.tick_of(59));
        assert_eq!(refusal(&project), None);
        set_chapters(&mut project, timeline, &[0, 60, 75])?;
        project.settings.layer_break = layer_break(rate.tick_of(60));
        let past = ["chapterPastEnd", "chapterPastEnd", "layerBreakPastEnd"];
        assert_eq!(codes(&project), past);
        let message = refusal(&project).ok_or("nothing")?;
        let first = "\"Film\" chapter 2 (00;00;02;00) is past the end of the video (00;00;02;00)";
        assert!(message.starts_with(first), "{message}");
        // (A single-layer disc has no layer break.)
        project.settings.capacity = disccraft_project::Capacity::Dvd5;
        assert_eq!(codes(&project), past[..2]);
        // A Blu-ray's chapters are there as well.
        project.settings.kind = DiscKind::BluRay;
        assert_eq!(codes(&project), past[..2]);
        Ok(())
    }

    /// M6.867: files that are there but nothing, and files that are gone: the build stopped at them, some of them after
    /// the conversions, and Project Check said nothing.
    #[test]
    fn files_that_cannot_be_read_are_found() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("stops-files")?;
        let mut project = Project::default();
        let png = picture()?;
        let cut = png.get(..png.len() / 2).ok_or("short")?;
        let mut add = |name: &str, bytes: &[u8]| -> Result<AssetId, Box<dyn Error>> {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes)?;
            Ok(project.add_asset(&path)?)
        };
        let good = add("a.m2v", &video(15)?)?;
        let sounds = [
            add("a.wav", b"hello")?,
            add("a.ac3", b"hello")?,
            add("a.dts", b"hello")?,
        ];
        let empty = add("b.m2v", b"")?;
        let slides = [add("a.png", &png)?, add("b.png", cut)?];
        let (menu_picture, menu_sound) = (add("c.jpg", b"hello")?, add("b.wav", b"")?);
        let subtitles = add("a.srt", b"1\n00:00:00,000 --> 00:00:00,400\nHello\n")?;
        let unused = add("c.mp4", b"hello")?;
        let timeline = project.add_timeline(good, None)?;
        assert_eq!(refusal(&project), None);

        let found = project.timeline_mut(timeline).ok_or("no timeline")?;
        found.audio = sounds.map(AudioTrack::of).to_vec();
        found.subtitles = vec![disccraft_project::SubtitleTrack {
            asset: subtitles,
            stream: 0,
            language: "en".to_owned(),
            group: 0,
            spans: Vec::new(),
        }];
        let _ = project.add_timeline(empty, None)?;
        let slideshow = project.add_slideshow(None)?;
        for slide in slides {
            let _ = project.add_slide(slideshow, slide, Tick(508_032_000_000))?;
        }
        let menu = project.add_menu(None)?;
        let _ = project.add_button(menu, "Play".to_owned(), None, Link::NotSet)?;
        let found = project.menu_mut(menu).ok_or("no menu")?;
        found.background = MenuBackground::Image {
            asset: menu_picture,
        };
        found.audio = Some(menu_sound);
        let unreadable = [
            sounds[0],
            sounds[1],
            sounds[2],
            empty,
            slides[1],
            menu_picture,
            menu_sound,
        ];
        let of_assets = |code: &'static str, assets: &[AssetId]| -> Vec<(&'static str, StopItem)> {
            assets
                .iter()
                .map(|id| (code, StopItem::Asset(*id)))
                .collect()
        };
        let found = |project: &Project| -> Vec<(&'static str, StopItem)> {
            let stops = build_stops(project);
            stops.iter().map(|stop| (stop.code, stop.item)).collect()
        };
        for kind in [DiscKind::Dvd, DiscKind::BluRay] {
            project.settings.kind = kind;
            assert_eq!(found(&project), of_assets("unreadableFile", &unreadable));
        }

        // The used files are gone; an unused one is no matter, nor are subtitles the project keeps itself.
        for name in ["a.m2v", "a.png", "a.srt", "c.mp4"] {
            std::fs::remove_file(dir.path().join(name))?;
        }
        let offline = |project: &Project| {
            let mut found = found(project);
            found.retain(|(code, _)| *code == "assetOffline");
            found
        };
        let gone = [good, slides[0], subtitles];
        assert_eq!(offline(&project), of_assets("assetOffline", &gone));
        let edited = project.assets.get_mut(&subtitles).ok_or("no asset")?;
        edited.cues = Some(Vec::new());
        assert_eq!(offline(&project), of_assets("assetOffline", &gone[..2]));
        assert!(project.assets.contains_key(&unused));
        Ok(())
    }

    /// M6.962: sound DiscCraft has no decoder for: a build stopped at it in the middle ("transcode audio"), and Project
    /// Check said nothing. DTS goes on the disc as it is: not beside other sound on one track.
    #[test]
    fn sound_that_cannot_be_decoded_is_found() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("stops-undecoded")?;
        let mut project = Project::default();
        let mut add = |name: &str, bytes: &[u8]| -> Result<AssetId, Box<dyn Error>> {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes)?;
            Ok(project.add_asset(&path)?)
        };
        let video = add("a.m2v", &video(30)?)?;
        // An access unit of Dolby TrueHD, as far as its sync word; and frames of DTS: 48 kHz, 512 samples, 2.0, 768 kbit/s.
        let true_hd = add(
            "a.wav",
            &[0xC1, 8, 0, 0, 0xF8, 0x72, 0x6F, 0xBA, 0, 0, 0, 0],
        )?;
        let mut frame = vec![
            0x7F, 0xFE, 0x80, 0x01, 0xFC, 0x3C, 0x3E, 0xD0, 0xB5, 0xE0, 0x00,
        ];
        frame.resize(1006, 0);
        let dts = add("a.dts", &frame.repeat(60))?;
        // A second of 16-bit stereo silence.
        let mut wav =
            b"RIFF\x24\xEE\x02\0WAVEfmt \x10\0\0\0\x01\0\x02\0\x80\xBB\0\0\0\xEE\x02\0".to_vec();
        wav.extend_from_slice(b"\x04\0\x10\0data\0\xEE\x02\0");
        wav.resize(44 + 192_000, 0);
        let sound = add("b.wav", &wav)?;
        // The same frames at a CD's 44.1 kHz, and as the samples of a WAV.
        let _ = frame.splice(8..9, [0xA1]);
        let frames = frame.repeat(60);
        let swapped = frames.as_chunks::<2>().0.iter();
        let swapped: Vec<u8> = swapped.flat_map(|[high, low]| [*low, *high]).collect();
        let _ = wav.splice(44..44 + swapped.len(), swapped);
        let of_cd = [add("c.dtshd", &frames)?, add("cd.wav", &wav)?];
        let slide = add("a.png", &picture()?)?;
        let timeline = project.add_timeline(video, None)?;
        let slideshow = project.add_slideshow(None)?;
        let _ = project.add_slide(slideshow, slide, Tick(508_032_000_000))?;
        let menu = project.add_menu(None)?;
        let _ = project.add_button(menu, "Play".to_owned(), None, Link::NotSet)?;
        let set_track = |project: &mut Project, track: AudioTrack| {
            if let Some(found) = project.timeline_mut(timeline) {
                found.audio = vec![track];
            }
        };
        set_track(&mut project, AudioTrack::of(dts));
        assert_eq!(refusal(&project), None, "a whole DTS track is no matter");

        // As a menu's and a slideshow's sound neither can be had.
        for sound in [dts, true_hd] {
            let mut project = project.clone();
            project.menu_mut(menu).ok_or("no menu")?.audio = Some(sound);
            let of_asset = [("undecodedSound", StopItem::Asset(sound))];
            let found = |project: &Project| -> Vec<(&'static str, StopItem)> {
                let stops = build_stops(project);
                stops.iter().map(|stop| (stop.code, stop.item)).collect()
            };
            assert_eq!(found(&project), of_asset);
            project.menu_mut(menu).ok_or("no menu")?.audio = None;
            let _ = project.add_slideshow_audio(slideshow, sound)?;
            assert_eq!(found(&project), of_asset);
        }
        let mut other = project.clone();
        set_track(&mut other, AudioTrack::of(true_hd));
        assert_eq!(codes(&other), ["undecodedSound"]);
        // M6.1073: DTS that no disc takes is refused with the reason, also as DTS-HD and in a WAV.
        for dts in of_cd {
            set_track(&mut other, AudioTrack::of(dts));
            assert_eq!(codes(&other), ["unreadableFile"]);
            let said = refusal(&other).unwrap_or_default();
            assert!(said.contains("its DTS is at 44100 Hz"), "{said}");
        }
        // M6.1040: a part of it, and two of them, are no matter.
        let mut moved = AudioTrack::of(dts);
        moved.start = 15;
        moved.trim_end = Some(10);
        let clip = |asset| disccraft_project::AudioClip {
            asset,
            start: 30,
            trim_start: 0,
            trim_end: None,
        };
        moved.more = vec![clip(dts)];
        set_track(&mut project, moved.clone());
        assert_eq!(refusal(&project), None);
        moved.more = vec![clip(sound)];
        set_track(&mut project, moved);
        assert_eq!(codes(&project), ["partOfDts"]);
        Ok(())
    }

    /// M6.907: a disc's own subtitles (a `.sup`, a VobSub) that cannot be read: the build stopped at them after the
    /// conversions, and Project Check, which looked whether the files are there, said nothing.
    #[test]
    fn a_discs_own_subtitles_that_cannot_be_read_are_found() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("stops-discsubs")?;
        let mut project = Project::default();
        let film = dir.path().join("a.m2v");
        std::fs::write(&film, video(15)?)?;
        let film = project.add_asset(&film)?;
        let timeline = project.add_timeline(film, None)?;
        // One segment, the end of a set, 1 second in.
        let mut sup = b"PG".to_vec();
        sup.extend_from_slice(&90_000_u32.to_be_bytes());
        sup.extend_from_slice(&[0, 0, 0, 0, 0x80, 0, 0]);
        let unit = disccraft_spu::encode_spu(
            &disccraft_spu::Bitmap {
                width: 8,
                height: 8,
                pixels: vec![1; 64],
            },
            &disccraft_spu::SpuParams {
                x: 100,
                y: 100,
                colors: [0, 1, 2, 3],
                alpha: [0, 15, 15, 0],
                forced: false,
                stop_delay: None,
            },
        )?;
        let header = format!("size: 720x480\npalette: ffffff{}\n", ", 000000".repeat(15));
        let (idx, sub) = disccraft_transcode::vobsub_files(&header, Some("en"), &[(1.0, unit)]);
        let files: [(&str, &[u8], Option<&[u8]>, &str); 7] = [
            ("good.sup", &sup, None, ""),
            ("cut.sup", &sup[..9], None, "not a whole PGS (.sup) file"),
            ("empty.sup", b"", None, "not a whole PGS (.sup) file"),
            ("good.idx", idx.as_bytes(), Some(&sub), ""),
            ("alone.idx", idx.as_bytes(), None, "alone.sub"),
            ("text.idx", b"hello", Some(&sub), "palette"),
            (
                "other.idx",
                idx.as_bytes(),
                Some(&[0x55; 4096]),
                "no subpicture at 0x0",
            ),
        ];
        for (name, bytes, beside, expected) in files {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes)?;
            if let Some(beside) = beside {
                std::fs::write(path.with_extension("sub"), beside)?;
            }
            let asset = project.add_asset(&path)?;
            let found = project.timeline_mut(timeline).ok_or("no timeline")?;
            found.subtitles = vec![disccraft_project::SubtitleTrack {
                asset,
                stream: 0,
                language: "en".to_owned(),
                group: 0,
                spans: Vec::new(),
            }];
            for kind in [DiscKind::Dvd, DiscKind::BluRay] {
                project.settings.kind = kind;
                let stops = build_stops(&project);
                if expected.is_empty() {
                    assert_eq!(stops, [], "{name}");
                    continue;
                }
                let [stop] = stops.as_slice() else {
                    return Err(format!("{name}: {stops:?}").into());
                };
                assert_eq!(
                    (stop.code, stop.item),
                    ("unreadableFile", StopItem::Asset(asset))
                );
                assert!(stop.text.contains(expected), "{name}: {}", stop.text);
            }
        }
        Ok(())
    }

    /// An RGB picture of 64 x 64 as a PNG.
    fn picture() -> Result<Vec<u8>, Box<dyn Error>> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 64, 64);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let pixels: Vec<u8> = (0..64_u32 * 64 * 3)
            .map(|index| (index.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        encoder.write_header()?.write_image_data(&pixels)?;
        Ok(bytes)
    }

    /// M6.867: a disc of nothing: no title at all, a timeline, a slideshow and a menu left empty.
    #[test]
    fn what_is_empty_is_found() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        assert_eq!(codes(&project), ["noTitles"]);
        let _ = project.add_menu(None)?;
        assert_eq!(codes(&project), ["noTitles", "menuWithoutButtons"]);
        let _ = project.add_slideshow(Some("Trip".to_owned()))?;
        let _ = project.add_empty_timeline(None)?;
        let empty = ["emptyTimeline", "emptySlideshow", "menuWithoutButtons"];
        assert_eq!(codes(&project), empty);
        let message = refusal(&project).ok_or("nothing")?;
        assert!(message.contains("\"Trip\" has no slides; "), "{message}");
        Ok(())
    }

    /// M6.867: a trim made while the video was converted, which starts no GOP of the video as it is.
    #[test]
    fn a_trim_inside_a_gop_is_found() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("stops-trim")?;
        let path = dir.path().join("a.m2v");
        std::fs::write(&path, video(60)?)?;
        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let timeline = project.add_timeline(asset, None)?;
        for (start, end, kbps, stops) in [
            (20, None, None, 1),
            (20, None, Some(5000), 0),
            (15, None, None, 0),
            // An end there, which put the rest of the file on the disc.
            (0, Some(20), None, 1),
            (0, Some(20), Some(5000), 0),
            (0, Some(30), None, 0),
            (15, Some(60), None, 0),
        ] {
            let found = project.timeline_mut(timeline).ok_or("no timeline")?;
            found.video_trims = vec![ClipTrim { start, end }];
            let found = project.assets.get_mut(&asset).ok_or("no asset")?;
            found.transcode_kbps = kbps;
            let expected = vec!["trimNotAtGop"; stops];
            assert_eq!(codes(&project), expected, "{start} {end:?}");
        }
        Ok(())
    }

    /// M6.946: the GOPs of a program stream are those of its video. Its packs' headers, and sound that looks like the
    /// headers of GOPs and pictures, are no part of it: they were counted as such, so that trims of a `.mpg` or a `.vob`
    /// were told not to start a GOP, which stopped the build.
    #[test]
    fn the_gops_of_a_program_stream_are_those_of_its_video() -> Result<(), Box<dyn Error>> {
        use disccraft_psmux::mux::{AudioSource, MuxInput, mux_vobs};
        let stream = video(90)?;
        let parsed = disccraft_psmux::es::parse_video(&stream, crate::source::START_DTS)?;
        let like_headers = [
            0, 0, 1, 0xB8, 0, 8, 0, 0x40, 0, 0, 1, 0, 0, 0x0F, 0xFF, 0xF8,
        ];
        let sound = disccraft_psmux::es::LpcmStream {
            sample_rate: 48_000,
            channels: 2,
            bits: 16,
            data: like_headers.repeat(20 * 1800),
            frame_bytes: 320,
            channel_mask: 0,
        };
        let mut sink = disccraft_psmux::sink::MemorySink::default();
        let _ = mux_vobs(
            &MuxInput {
                video: &parsed,
                video_data: &stream,
                audio: vec![AudioSource::Lpcm(&sound)],
                audio_start_pts: crate::source::START_DTS + 900_900,
                subpictures: Vec::new(),
                cell_starts: vec![0],
                vob_id: 1,
                ntsc: true,
            },
            &mut sink,
        )?;
        let dir = disccraft_test_support::TempDir::new("stops-packed")?;
        let path = dir.path().join("a.vob");
        std::fs::write(&path, sink.sectors.concat())?;
        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let timeline = project.add_timeline(asset, None)?;
        assert!(crate::asset_goes_as_is(&project, asset));
        for (start, stops) in [(0, 0), (15, 0), (30, 0), (45, 0), (60, 0), (75, 0), (20, 1)] {
            let found = project.timeline_mut(timeline).ok_or("no timeline")?;
            found.video_trims = vec![ClipTrim { start, end: None }];
            assert_eq!(codes(&project), vec!["trimNotAtGop"; stops], "{start}");
        }
        let gops = super::file_gops(&path, project.settings.standard).ok_or("no GOPs")?;
        assert_eq!(gops.fields, [30; 6]);
        assert_eq!(gops.frames, 90);
        let read = crate::prepare::read_through(&path).ok_or("not read")?;
        assert_eq!((&read.starts, &read.fields), (&gops.starts, &gops.fields));
        Ok(())
    }

    /// `video` in a program stream of packets of 2 KB, the last one up to byte `cut` shorter.
    pub(super) fn packed(video: &[u8], cut: usize) -> Result<Vec<u8>, Box<dyn Error>> {
        let mut packed = Vec::new();
        let (before, after) = video.split_at(cut);
        for part in before.chunks(2000).chain(after.chunks(2000)) {
            packed.extend_from_slice(&[0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8]);
            packed.extend_from_slice(&[0, 0, 1, 0xE0]);
            packed.extend_from_slice(&u16::try_from(3 + part.len())?.to_be_bytes());
            packed.extend_from_slice(&[0x81, 0, 0]);
            packed.extend_from_slice(part);
        }
        Ok(packed)
    }

    /// M6.986: M6.946 with open GOPs, a trim's end, and a GOP whose start code is cut in two by the packs.
    #[test]
    fn a_program_stream_is_trimmed_at_its_videos_gops() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("stops-program-stream")?;
        let mut encoder = Encoder::new(EncoderConfig {
            standard: disccraft_mpeg2venc::Standard::Ntsc,
            gop_size: 15,
            bitrate: 2_000_000,
            max_bitrate: 8_000_000,
            wide: false,
            format: Format::Sd,
            pulldown: false,
        })?;
        encoder.set_b_frames(2);
        encoder.set_open_gops(true);
        let mut coded = Vec::new();
        for index in 0..60_u32 {
            use disccraft_mpeg2venc::encoder::GopStart;
            let start = match index {
                0 => GopStart::Closed,
                _ if index % 15 == 0 => GopStart::Open,
                _ => GopStart::Continue,
            };
            let luma = |at: u32| u8::try_from(40 + (at / 5 + index * 3 + at / 720 * 7) % 150);
            let picture = disccraft_mpeg2venc::Frame420 {
                width: 720,
                height: 480,
                y: (0..720 * 480).map(luma).collect::<Result<_, _>>()?,
                cb: vec![120; 360 * 240],
                cr: vec![130; 360 * 240],
            };
            coded.extend(encoder.push(&picture, start)?);
        }
        coded.extend(encoder.flush()?);
        let stream: Vec<u8> = coded.into_iter().flat_map(|picture| picture.data).collect();
        let alone = dir.path().join("a.m2v");
        std::fs::write(&alone, &stream)?;
        let gops = crate::prepare::read_through(&alone).ok_or("no GOPs")?;
        // (An open GOP starts with the two pictures shown before its I picture.)
        assert_eq!(
            (gops.starts.as_slice(), gops.frames),
            (&[0, 13, 28, 43][..], 60)
        );

        // In packets of 2 KB, the first of which ends in the middle of the second GOP's start code.
        let cut = usize::try_from(gops.offsets[1])? + 2;
        let path = dir.path().join("a.mpg");
        std::fs::write(&path, packed(&stream, cut)?)?;
        let found = crate::prepare::read_through(&path).ok_or("no GOPs")?;
        assert_eq!(found.starts, gops.starts);
        assert_eq!(found.frames, gops.frames);

        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let timeline = project.add_timeline(asset, None)?;
        for (start, end, stops) in [
            (0, Some(13), 0),
            (13, None, 0),
            (43, None, 0),
            (28, Some(43), 0),
            (30, None, 1),
        ] {
            let found = project.timeline_mut(timeline).ok_or("no timeline")?;
            found.video_trims = vec![ClipTrim { start, end }];
            let expected = vec!["trimNotAtGop"; stops];
            assert_eq!(codes(&project), expected, "{start} {end:?}");
        }
        Ok(())
    }

    /// M6.867: a title that starts with the last pictures of a file, whose GOP needs the one before it, is built (the
    /// GOP is closed although nothing follows it), also where a cache has what was made of it before; one whose GOP
    /// cannot be closed is said beforehand.
    #[test]
    fn a_title_starts_with_the_last_pictures_of_a_file() -> Result<(), Box<dyn Error>> {
        use disccraft_mpeg2venc::encoder::GopStart;
        let mut encoder = Encoder::new(EncoderConfig {
            standard: disccraft_mpeg2venc::Standard::Ntsc,
            gop_size: 15,
            bitrate: 5_000_000,
            max_bitrate: 8_000_000,
            wide: false,
            format: Format::Sd,
            pulldown: false,
        })?;
        encoder.set_b_frames(2);
        encoder.set_open_gops(true);
        let mut pictures = Vec::new();
        for index in 0..16_u32 {
            let start = match index {
                0 => GopStart::Closed,
                15 => GopStart::Open,
                _ => GopStart::Continue,
            };
            let luma = |at: u32| u8::try_from(40 + (at / 5 + index * 3 + at / 720 * 7) % 150);
            let picture = disccraft_mpeg2venc::Frame420 {
                width: 720,
                height: 480,
                y: (0..720 * 480).map(luma).collect::<Result<_, _>>()?,
                cb: vec![120; 360 * 240],
                cr: vec![130; 360 * 240],
            };
            pictures.extend(encoder.push(&picture, start)?);
        }
        pictures.extend(encoder.flush()?);
        // Its I picture (15) and the two B pictures shown before it.
        assert!(pictures[13].gop_start && pictures.len() == 16);
        let bytes = |pictures: &[disccraft_mpeg2venc::encoder::CodedPicture]| -> Vec<u8> {
            let data = pictures.iter().map(|picture| picture.data.clone());
            data.collect::<Vec<_>>().concat()
        };

        let dir = disccraft_test_support::TempDir::new("stops-last-pictures")?;
        let path = dir.path().join("a.m2v");
        std::fs::write(&path, bytes(&pictures))?;
        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let timeline = project.add_timeline(asset, None)?;
        project.settings.first_play = Link::Timeline {
            id: timeline,
            chapter: 0,
        };
        let trim = ClipTrim {
            start: 13,
            end: None,
        };
        let found = project.timeline_mut(timeline).ok_or("no timeline")?;
        found.video_trims = vec![trim];
        assert_eq!(codes(&project), Vec::<&str>::new());
        let cache = dir.path().join("cache");
        let build = |name: &str| {
            crate::build_video_ts_with(&project, &dir.path().join(name), &cache, &mut |_, _| {})
        };
        let _ = build("first")?;
        for file in std::fs::read_dir(&cache)? {
            let file = file?.path();
            if file.to_string_lossy().ends_with(".joined.m2v") {
                std::fs::write(&file, bytes(&pictures[13..]))?;
            }
        }
        let _ = build("second")?;

        // Its B picture numbered as no other stream has it.
        let picture = pictures[14]
            .data
            .windows(4)
            .position(|at| at == [0, 0, 1, 0]);
        let number = picture.ok_or("no picture")? + 4;
        pictures[14].data[number] = 9;
        std::fs::write(&path, bytes(&pictures))?;
        assert_eq!(codes(&project), ["trimNotAtGop"]);
        Ok(())
    }
}
