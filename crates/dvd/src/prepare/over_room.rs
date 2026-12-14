//! M6.1031: the clips of a Blu-ray title whose video is more than its sound leaves it of the stream. Video that goes on the
//! disc as it is and cannot be in a player's buffer in time stops the build, as Encore's does ("Total bitrate is too high
//! near time = …"); a bit rate chosen for a clip that is converted is judged by what is made of it.

use disccraft_m2tsmux::{Buffer, MuxConfig, Picture, Room, Sound, StreamKind};
use disccraft_project::{
    AssetId, DiscKind, DiscSettings, Project, Tick, Timeline, TimelineId, VideoStandard,
    format_time,
};

use super::hd_budget::{Title, frame_seconds, goes_as_it_is, sound_in_stream, video_room_kbps};
use super::{asset_path, probe_seconds, title_sound, track_end, track_sound};
use crate::dts_track::{DtsTrack, of_track};

/// How a clip is over the room there is for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverRoom {
    /// It goes on the disc as it is, and is not in time: this stops a build.
    AsItIs,
    /// It goes on the disc as it is, and is so near to that, or may be cut so, that only laying the disc out tells.
    Near,
    /// The bit rate chosen for its conversion is more than there is room for: what is made of it may be less.
    Chosen,
    /// What was made of it at a bit rate of its own is not in time: this stops a build.
    Made,
}

/// A clip of a Blu-ray title that is more than the title's sound leaves the video of the stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipOverRoom {
    /// The title.
    pub timeline: TimelineId,
    /// The clip's name.
    pub clip: String,
    pub over: OverRoom,
    /// Where in the title the first picture is that a player does not have in time.
    pub time: Tick,
    /// The least rate at which the clip's pictures are in time, kilobits a second, or the one chosen for it.
    pub video_kbps: u32,
    /// The title's sound, kilobits a second.
    pub sound_kbps: u32,
    /// What that leaves the video, kilobits a second.
    pub room_kbps: u32,
}

impl ClipOverRoom {
    /// What is wrong with it, to follow the title's name.
    #[must_use]
    pub fn problem(&self, settings: &DiscSettings) -> String {
        // (The window's own words are made of this text's numbers: `ui-egui`'s check window.)
        let time = format_time(self.time, settings);
        let (clip, needed) = (&self.clip, self.video_kbps);
        let room = format!(
            "beside {} kbit/s of sound a Blu-ray's stream has room for {} kbit/s",
            self.sound_kbps, self.room_kbps
        );
        let sound = "use Dolby Digital in place of LPCM, or fewer sounds";
        match self.over {
            OverRoom::AsItIs => format!(
                "cannot send \"{clip}\" in time at {time}: as it is, it takes {needed} kbit/s, and {room}; convert the \
                 clip, give it a lower bit rate, {sound}"
            ),
            OverRoom::Made => format!(
                "cannot send \"{clip}\" in time at {time}: converted at the bit rate chosen for it, it takes {needed} \
                 kbit/s, and {room}; choose a lower bit rate, {sound}"
            ),
            OverRoom::Near => format!(
                "may not send \"{clip}\" in time at {time}: as it is, it takes {needed} kbit/s, and {room}; the build \
                 stops if it does not"
            ),
            OverRoom::Chosen => format!(
                "may not send \"{clip}\" in time: its bit rate of {needed} kbit/s was chosen, and {room}; the build stops \
                 if the video takes that much"
            ),
        }
    }
}

/// The clips of a Blu-ray's titles that are over the room their sound leaves. A title whose sound cannot be read is left
/// out.
#[must_use]
pub fn clips_over_room(project: &Project) -> Vec<ClipOverRoom> {
    if project.settings.kind != DiscKind::BluRay {
        return Vec::new();
    }
    // (With the clips' own sounds, which the build joins.)
    let project = &super::with_clip_sounds(project);
    let timelines = project.timelines.values();
    timelines
        .filter_map(|timeline| of_title(project, timeline))
        .flatten()
        .collect()
}

/// What the sound of `timeline` leaves its video of a Blu-ray's stream, kilobits a second; `None` when it cannot be read.
#[must_use]
pub fn title_room_kbps(project: &Project, timeline: &Timeline) -> Option<u32> {
    // (At its own rate, however long it plays: that of a title without end.)
    let sound = title_sound(project, timeline, f64::INFINITY).ok()?;
    Some(video_room_kbps(sound_in_stream(timeline, sound)))
}

fn of_title(project: &Project, timeline: &Timeline) -> Option<Vec<ClipOverRoom>> {
    let sound_kbps = title_sound(project, timeline, f64::INFINITY).ok()?.playing / 1000;
    let name = |video: AssetId| Some(project.assets.get(&video)?.name.clone());
    let mut found = as_they_are(project, timeline, sound_kbps).unwrap_or_default();
    // M6.1059: as the video that goes on the disc as it is has it. (What the encoder's own rate is made from,
    // [`title_room_kbps`], may be a little more: what DiscCraft takes by itself is not called too fast.)
    let room_kbps = Room::beside(&sounds(project, timeline, false), &MuxConfig::default()).kbps(0);
    let own = title_room_kbps(project, timeline).unwrap_or(0);
    let most = room_kbps.max(own.min(room_kbps.saturating_add(room_kbps / SURELY)));
    let videos = timeline.videos().into_iter();
    let chosen = videos
        .filter(|_| project.settings.bd_encodes_titles())
        .filter_map(|id| Some((id, super::fixed_video_bitrate(project, id)? / 1000)))
        .filter(|(_, kbps)| *kbps > most)
        .max_by_key(|(_, kbps)| *kbps);
    if let Some((video, video_kbps)) = chosen {
        found.push(ClipOverRoom {
            timeline: timeline.id,
            clip: name(video)?,
            over: OverRoom::Chosen,
            time: Tick(0),
            video_kbps,
            sound_kbps,
            room_kbps,
        });
    }
    Some(found)
}

/// A clip's pictures that go on the disc as they are, where they are in its title.
struct Own {
    video: AssetId,
    sure: bool,
    buffer: Buffer,
    pictures: Vec<Picture>,
}

/// How long the subtitles and whatever else is not counted may need of the stream: one part in a hundred, three with
/// subtitles.
const RESERVE: (u64, u64) = (1, 3);
/// What video that is said to stop the build takes more than there is room for: one part in two hundred.
const SURELY: u32 = 200;
/// Longer than any title (90 kHz: a hundred days).
const WITHOUT_END: u64 = 777_600_000_000;

/// The clips of `timeline` that go on the disc as they are and are not in time, or nearly so.
fn as_they_are(
    project: &Project,
    timeline: &Timeline,
    sound_kbps: u32,
) -> Option<Vec<ClipOverRoom>> {
    let own = own_clips(project, timeline);
    let buffer = own.first()?.buffer;
    // Every picture with the clip it is of.
    let pictures = |sure: bool| -> Vec<Picture> {
        own.iter()
            .flat_map(|clip| {
                clip.pictures.iter().map(move |picture| Picture {
                    bytes: if clip.sure || !sure { picture.bytes } else { 0 },
                    ..*picture
                })
            })
            .collect()
    };
    let clips: Vec<usize> = own
        .iter()
        .enumerate()
        .flat_map(|(at, clip)| clip.pictures.iter().map(move |_| at))
        .collect();
    let config = MuxConfig::default();
    let mut found: Vec<(usize, ClipOverRoom)> = Vec::new();
    for over in [OverRoom::Near, OverRoom::AsItIs] {
        let surely = over == OverRoom::AsItIs;
        let pictures = pictures(surely);
        let mut sounds = sounds(project, timeline, surely);
        let left = Room::beside(&sounds, &config);
        if !surely {
            let share = if timeline.subtitles.is_empty() {
                RESERVE.0
            } else {
                RESERVE.1
            };
            sounds.push(Sound::share(share, 100, (0, WITHOUT_END), &config));
        }
        let room = Room::beside(&sounds, &config);
        let least = if surely {
            left.kbps(0) + left.kbps(0) / SURELY
        } else {
            0
        };
        // (Nothing is near without this, and so nothing is over it.)
        let late: Vec<_> = room.late(pictures.iter().copied(), buffer, least).collect();
        if late.is_empty() {
            break;
        }
        for stretch in late {
            let (first, last) = (
                pictures.get(*stretch.start())?,
                pictures.get(*stretch.end())?,
            );
            let within = *clips.get(*stretch.start())?..=*clips.get(*stretch.end())?;
            // (One of them is named already: it left the buffer empty.)
            if found
                .iter()
                .any(|(clip, other)| within.contains(clip) && other.over == over)
            {
                continue;
            }
            let clip = room.most_over(&pictures, &stretch, |at| clips.get(at).copied())?;
            found.retain(|(other, _)| *other != clip);
            let needed = room.needed(&pictures, buffer, |at| {
                at >= *stretch.start() && clips.get(at) <= Some(within.end())
            });
            let video = own.get(clip)?.video;
            let seconds = last.decoded as f64 / 90_000.0;
            found.push((
                clip,
                ClipOverRoom {
                    timeline: timeline.id,
                    clip: project.assets.get(&video)?.name.clone(),
                    over,
                    time: Tick::from_seconds_f64(seconds),
                    video_kbps: needed,
                    sound_kbps,
                    room_kbps: left.kbps(first.decoded),
                },
            ));
        }
    }
    found.sort_by_key(|(clip, _)| *clip);
    Some(found.into_iter().map(|(_, over)| over).collect())
}

/// The clips of `timeline` that go on the disc as they are, with their pictures.
fn own_clips(project: &Project, timeline: &Timeline) -> Vec<Own> {
    let frame = frame_seconds(project);
    let rate = match project.settings.standard {
        VideoStandard::Ntsc => (30_000, 1001),
        VideoStandard::Pal => (25, 1),
    };
    let format = crate::BdVideoFormat::of(project);
    let title = format.map(|_| Title::of(project, timeline));
    let videos = timeline.videos();
    let mut own = Vec::new();
    let mut seconds = 0.0_f64;
    let mut clip = 0;
    while let Some(video) = videos.get(clip).copied() {
        seconds += f64::from(timeline.video_gap(clip)) * frame;
        let Ok(path) = asset_path(project, video) else {
            return Vec::new();
        };
        let mut count = 1;
        let found = match (format, &title) {
            (Some(format), Some(title)) => {
                let kept = goes_as_it_is(project, format, &path) && title.keeps(project, &path);
                // (Clips that are one part of the file are cut out of it as one, if that can be: M6.990.)
                let (together, part) = timeline.video_stretch(clip);
                let alone = (together > 1).then(|| (1, timeline.video_trim(clip)));
                let tried = [(together, part)].into_iter().chain(alone);
                let found = tried.filter(|_| kept).find_map(|(together, part)| {
                    Some((
                        together,
                        super::as_it_is::own(&path, part, rate, format.rate)?,
                    ))
                });
                found.map(|(together, found)| {
                    count = together;
                    let buffer = if found.mpeg2 {
                        Buffer::HighLevel
                    } else {
                        Buffer::H264
                    };
                    (found.sure, buffer, found.pictures)
                })
            }
            // SD video: MPEG-2, cut at its groups of pictures.
            _ => super::passes_through(project, &path)
                .then(|| {
                    let trim = timeline.video_trim(clip);
                    crate::stops::sized_pictures(&path, project.settings.standard, trim)
                })
                .flatten()
                .map(|pictures| (true, Buffer::MainLevel, pictures)),
        };
        // `as` saturates.
        let start = (seconds * 90_000.0).round() as u64;
        if let Some((sure, buffer, pictures)) = found {
            let pictures = pictures.into_iter().map(|(decoded, bytes)| Picture {
                decoded: start.saturating_add(decoded),
                bytes: bytes.into(),
            });
            own.push(Own {
                video,
                sure,
                buffer,
                pictures: pictures.collect(),
            });
        }
        let whole = probe_seconds(&path).unwrap_or(0.0).max(0.0);
        for clip in clip..clip.saturating_add(count) {
            let trim = timeline.video_trim(clip);
            let start = (f64::from(trim.start) * frame).min(whole);
            let end = trim.end.map_or(whole, |end| f64::from(end) * frame);
            seconds += end.clamp(start, whole) - start;
        }
        clip = clip.saturating_add(count);
    }
    own
}

/// The sounds of `timeline` as they are on a Blu-ray, up to where they end; one whose end is not known for as long as the
/// title plays, or (`surely`) not at all.
fn sounds(project: &Project, timeline: &Timeline, surely: bool) -> Vec<Sound> {
    let until = |end: Option<f64>| match end {
        // `as` saturates.
        Some(end) => Some((end.max(0.0) * 90_000.0) as u64),
        None => (!surely).then_some(WITHOUT_END),
    };
    if timeline.audio.is_empty() {
        let has = |path: &std::path::Path| {
            disccraft_transcode::probe_video(path).is_ok_and(|probe| probe.has_audio)
        };
        let sound = title_sound(project, timeline, f64::INFINITY).ok();
        let there = asset_path(project, timeline.video).is_ok_and(|path| !surely || has(&path));
        let sound = sound.filter(|_| there);
        return sound
            .map(|sound| steady(sound.playing, false, WITHOUT_END))
            .into_iter()
            .collect();
    }
    let tracks = timeline.audio.iter().filter_map(|track| {
        let sound = track_sound(project, track, f64::INFINITY).ok()?;
        // (M6.1073, M6.1085: DTS of a video, of a WAV and of several clips too.)
        let dts = matches!(of_track(project, track), DtsTrack::All(_));
        Some(steady(
            sound.playing,
            dts,
            until(track_end(project, track))?,
        ))
    });
    tracks.collect()
}

/// A sound of `rate` bits a second up to `until` (90 kHz), in the units a Blu-ray has it in: 200 of LPCM a second, each
/// with its header of four bytes; frames of Dolby Digital (1536 samples at 48 kHz) and of DTS (512).
fn steady(rate: u32, dts: bool, until: u64) -> Sound {
    let bytes = |units: f64| (f64::from(rate) / 8.0 / units).round() as usize;
    let of = |kind, bytes, ticks| Sound::steady(kind, (0, until), bytes, ticks);
    match rate {
        _ if dts => of(StreamKind::Dts, bytes(93.75), 960),
        super::LPCM_STEREO_BITRATE.. => of(StreamKind::Lpcm, bytes(200.0) + 4, 450),
        _ => of(StreamKind::Ac3, bytes(31.25), 2_880),
    }
}

#[cfg(test)]
mod tests {
    use super::super::hd_budget::tests::wav;
    use super::{ClipOverRoom, OverRoom, clips_over_room};
    use crate::{build_stops, refusal};
    use disccraft_project::{AudioTrack, BdVideo, ClipTrim, DiscKind, Link, Project, TimelineId};
    use std::error::Error;
    use std::path::Path;

    /// The pictures of half a second of flat 1080i 59.94 in MPEG-2.
    fn flat_pictures() -> Result<Vec<Vec<u8>>, Box<dyn std::error::Error>> {
        use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
        let mut encoder = Encoder::new(EncoderConfig {
            standard: disccraft_mpeg2venc::Standard::Ntsc,
            gop_size: 15,
            bitrate: 10_000_000,
            max_bitrate: 20_000_000,
            wide: true,
            format: Format::Hd1080,
            pulldown: false,
        })?;
        let frame = disccraft_mpeg2venc::Frame420 {
            width: 1920,
            height: 1088,
            y: vec![90; 1920 * 1088],
            cb: vec![128; 960 * 544],
            cr: vec![128; 960 * 544],
        };
        let mut stream = Vec::new();
        for _ in 0..15 {
            stream.extend(encoder.encode_frame(&frame)?);
        }
        stream.extend(encoder.finish());
        // Each with the headers before it.
        let mut starts = Vec::new();
        let mut coded = true;
        for (at, code) in stream.windows(4).enumerate() {
            let header = match *code {
                [0, 0, 1, kind] if matches!(kind, 0 | 0xB3 | 0xB8) => kind != 0,
                _ => continue,
            };
            if coded {
                starts.push(at);
            }
            coded = !header;
        }
        starts.push(stream.len());
        let pictures = starts.array_windows().filter_map(|[from, to]| {
            let picture = stream.get(*from..*to)?;
            Some(picture.to_vec())
        });
        Ok(pictures.collect())
    }

    /// `frames` pictures of 28.8 Mbit/s at `path`, and of 36 for those in `fast`: the bytes after a picture are stuffing.
    fn video(
        path: &Path,
        frames: usize,
        fast: std::ops::Range<usize>,
    ) -> Result<(), Box<dyn Error>> {
        let mut stream = Vec::new();
        for (at, picture) in flat_pictures()?.iter().cycle().take(frames).enumerate() {
            let size = if fast.contains(&at) { 150_150 } else { 120_120 };
            let end = stream.len() + size;
            stream.extend_from_slice(picture);
            stream.resize(end, 0);
        }
        Ok(std::fs::write(path, stream)?)
    }

    /// A 1080i Blu-ray with a title of the clips `videos` and the sound `sound`.
    fn project(videos: &[&Path], sound: &Path) -> Result<(Project, TimelineId), Box<dyn Error>> {
        let mut project = Project::default();
        project.settings.kind = DiscKind::BluRay;
        project.settings.bd_video = BdVideo::Hd1080i59;
        let mut clips = Vec::new();
        for video in videos {
            clips.push(project.add_asset(video)?);
        }
        let sound = project.add_asset(sound)?;
        let title = project.add_timeline(*clips.first().ok_or("no clip")?, None)?;
        project.settings.first_play = Link::Timeline {
            id: title,
            chapter: 0,
        };
        let timeline = project.timeline_mut(title).ok_or("no timeline")?;
        timeline.more_video = clips.split_off(1);
        timeline.audio.push(AudioTrack::of(sound));
        Ok((project, title))
    }

    /// M6.1085: DTS leaves the video the same room out of a video's file as out of a file of its own.
    #[test]
    fn dts_of_a_video_takes_what_a_dts_file_does() -> Result<(), Box<dyn Error>> {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("skipped: no ffmpeg");
            return Ok(());
        };
        let dir = disccraft_test_support::TempDir::new("over-room-dts")?;
        let mut rooms = Vec::new();
        for name in ["sound.dts", "film.mkv"] {
            let path = dir.join(name);
            let mut command = std::process::Command::new(&ffmpeg);
            command.args(["-v", "error", "-nostdin", "-y"]);
            command.args(["-f", "lavfi", "-i", "sine=440:r=48000:d=2"]);
            if name == "film.mkv" {
                command.args(["-f", "lavfi", "-i", "testsrc2=s=320x240:r=25:d=2"]);
                command.args(["-map", "0", "-map", "1", "-c:v", "mpeg4"]);
            }
            command.args(["-c:a", "dca", "-strict", "-2", "-ac", "2", "-b:a", "1509k"]);
            assert!(command.arg(&path).status()?.success(), "{name}");
            let (project, title) = project(&[&path], &path)?;
            let timeline = project.timelines.get(&title).ok_or("no timeline")?;
            let sounds = super::sounds(&project, timeline, false);
            assert_eq!(sounds.len(), 1, "{name}");
            rooms.push(super::Room::beside(&sounds, &super::MuxConfig::default()).kbps(0));
        }
        assert_eq!(rooms.first(), rooms.last());
        Ok(())
    }

    fn kinds(found: &[ClipOverRoom]) -> Vec<OverRoom> {
        found.iter().map(|clip| clip.over).collect()
    }

    /// M6.1073: DTS is counted in its own frames when it is in a WAV too, as that of a `.dts` file.
    #[test]
    fn dts_counts_alike_whatever_it_is_in() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("over-room-dts")?;
        // 48 kHz, 512 samples a frame, 2.0, 768 kbit/s.
        let mut frame = vec![
            0x7F, 0xFE, 0x80, 0x01, 0xFC, 0x3C, 0x3E, 0xD0, 0xB5, 0xE0, 0x00,
        ];
        frame.resize(1006, 0);
        let frames = frame.repeat(60);
        let length = u32::try_from(frames.len())?;
        let mut wave = [b"RIFF", &(length + 36).to_le_bytes()[..], b"WAVEfmt "].concat();
        wave.extend(b"\x10\0\0\0\x01\0\x02\0\x80\xBB\0\0\0\xEE\x02\0\x04\0\x10\0data");
        wave.extend(length.to_le_bytes());
        let swapped = frames.as_chunks::<2>().0.iter();
        wave.extend(swapped.flat_map(|[high, low]| [*low, *high]));
        let (plain, waved) = (dir.join("a.dts"), dir.join("a.wav"));
        std::fs::write(&plain, &frames)?;
        std::fs::write(&waved, &wave)?;
        let mut found = Vec::new();
        for sound in [&plain, &waved] {
            let (project, title) = project(&[&dir.join("a.m2v")], sound)?;
            let timeline = project.timeline(title).ok_or("no timeline")?;
            found.push(super::sounds(&project, timeline, true));
        }
        assert_eq!(found[0].len(), 1);
        assert_eq!(found[0], found[1]);
        // The last of 60 frames, each 512 samples after the one before.
        assert_eq!(found[0][0].last, 59 * 960);
        Ok(())
    }

    /// M6.932, M6.1031: video that goes on the disc as it is and has more than the sound leaves it, for longer than a
    /// player's buffer makes up for, stops the build, which says where and what it takes; a short peak does not, nor a file
    /// whose headers alone say such a rate (they do here), nor one that is converted.
    #[test]
    fn video_that_is_not_in_time_beside_the_sound_stops_the_build() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("hd-as-it-is")?;
        let (short, long) = (dir.join("short.m2v"), dir.join("long.m2v"));
        video(&short, 210, 60..90)?;
        video(&long, 210, 60..210)?;
        let small = wav(&dir.join("small.wav"), (2, 48_000), 1)?;
        let large = wav(&dir.join("large.wav"), (6, 96_000), 7)?;
        for (video, sound, stops) in [
            (&long, &large, true),
            (&short, &large, false),
            (&long, &small, false),
        ] {
            let (mut project, title) = project(&[video], sound)?;
            let movie = project.timeline_mut(title).ok_or("no timeline")?.video;
            assert!(crate::asset_goes_as_is(&project, movie), "{video:?}");
            let found = clips_over_room(&project);
            assert_eq!(found.len(), usize::from(stops), "{video:?}: {found:?}");
            assert_eq!(refusal(&project).is_some(), stops, "{video:?}");
            let Some(clip) = found.first() else {
                continue;
            };
            // Two seconds, and 2.1 of 36 Mbit/s beside room for 31.6: the 10.2 Mbit of the buffer, less a picture.
            let seconds = clip.time.seconds();
            assert!((4.0..4.2).contains(&seconds), "{seconds}");
            assert!((33_000..36_000).contains(&clip.video_kbps), "{clip:?}");
            let time = disccraft_project::format_time(clip.time, &project.settings);
            let text = format!(
                "cannot send \"long\" in time at {time}: as it is, it takes {} kbit/s, and beside 13824 kbit/s of sound a \
                 Blu-ray's stream has room for 31618 kbit/s; convert the clip, give it a lower bit rate, use Dolby \
                 Digital in place of LPCM, or fewer sounds",
                clip.video_kbps
            );
            let stops = build_stops(&project);
            let messages: Vec<_> = stops
                .iter()
                .map(|stop| (stop.code, stop.message()))
                .collect();
            let message = format!("timeline {} {text}", title.0);
            assert_eq!(messages, [("timelineBitrateTooHigh", message)]);
            // Only its first three seconds play: before the fast pictures are too many.
            let timeline = project.timeline_mut(title).ok_or("no timeline")?;
            timeline.video_trims = vec![ClipTrim {
                start: 0,
                end: Some(90),
            }];
            assert_eq!(clips_over_room(&project), []);
            // Converted, it is made to fit.
            let timeline = project.timeline_mut(title).ok_or("no timeline")?;
            timeline.video_trims = Vec::new();
            let asset = project.assets.get_mut(&movie).ok_or("no movie")?;
            asset.bluray_transcode = Some(disccraft_project::BlurayTranscode {
                kbps: 25_000,
                max_kbps: 35_000,
                preset: String::new(),
                quality: disccraft_project::BEST_QUALITY,
                mode: disccraft_project::TranscodeMode::Vbr,
            });
            assert_eq!(clips_over_room(&project), []);
            // (Until the rate chosen for it is more than there is room for: what it takes tells, once it is made.)
            let asset = project.assets.get_mut(&movie).ok_or("no movie")?;
            let chosen = asset.bluray_transcode.as_mut().ok_or("not chosen")?;
            chosen.kbps = 34_000;
            let found = clips_over_room(&project);
            assert_eq!(kinds(&found), [OverRoom::Chosen]);
            // (The same room as above.)
            assert_eq!(found[0].room_kbps, 31_618);
            assert_eq!(refusal(&project), None);
        }
        Ok(())
    }

    /// M6.1031: video that cannot be in time by a little is only a warning: laying the disc out tells. (The window's words are
    /// made of this text.)
    #[test]
    fn video_that_is_nearly_in_time_is_a_warning() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("over-room-near")?;
        let path = dir.join("near.m2v");
        let sound = wav(&dir.join("large.wav"), (6, 96_000), 7)?;
        // The longest stretch that is in time surely, and the shortest that is not.
        let found = (52..72).step_by(4).map(|fast| {
            video(&path, 210, 60..60 + fast)?;
            let (project, _) = project(&[&path], &sound)?;
            let found = clips_over_room(&project);
            assert_eq!(
                refusal(&project).is_some(),
                kinds(&found) == [OverRoom::AsItIs]
            );
            Ok((found.first().cloned(), project))
        });
        let found = found.collect::<Result<Vec<_>, Box<dyn Error>>>()?;
        let kinds: Vec<_> = found
            .iter()
            .map(|(clip, _)| clip.as_ref().map(|clip| clip.over))
            .collect();
        assert!(kinds.is_sorted_by_key(|kind| match kind {
            None => 0,
            Some(OverRoom::Near) => 1,
            _ => 2,
        }));
        assert!(
            kinds.contains(&None) && kinds.contains(&Some(OverRoom::AsItIs)),
            "{kinds:?}"
        );
        let near = found.iter().find_map(|(clip, project)| {
            let clip = clip.as_ref().filter(|clip| clip.over == OverRoom::Near)?;
            Some((clip, &project.settings))
        });
        let (near, settings) = near.ok_or("none is near")?;
        assert_eq!(
            near.problem(settings),
            format!(
                "may not send \"near\" in time at {}: as it is, it takes {} kbit/s, and beside 13824 kbit/s of sound a \
                 Blu-ray's stream has room for 31618 kbit/s; the build stops if it does not",
                disccraft_project::format_time(near.time, settings),
                near.video_kbps
            )
        );
        Ok(())
    }

    /// M6.1031: two clips whose peaks meet where they are joined: each has one a player's buffer makes up for, and the two
    /// together are too long. The one with more of it is named, with what both take. Apart by two seconds of black they are
    /// not too much. After a clip that is too much by itself, only that one is named.
    #[test]
    fn peaks_that_meet_at_a_joint_count_together() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("over-room-joint")?;
        let (ends, starts) = (dir.join("ends.m2v"), dir.join("starts.m2v"));
        video(&ends, 90, 45..90)?;
        video(&starts, 90, 0..45)?;
        let sound = wav(&dir.join("large.wav"), (6, 96_000), 9)?;
        for clips in [[&starts, &ends], [&ends, &starts]] {
            let stops = clips[0] == &ends;
            let (mut project, title) = project(&clips.map(std::path::PathBuf::as_path), &sound)?;
            let found = clips_over_room(&project);
            let names: Vec<_> = found.iter().map(|clip| (clip.over, &*clip.clip)).collect();
            let first = [(OverRoom::AsItIs, "ends")];
            assert_eq!(names, if stops { &first[..] } else { &[] });
            let takes = found.iter().map(|clip| clip.video_kbps);
            assert!(takes.into_iter().all(|kbps| kbps > 32_000), "{found:?}");
            let timeline = project.timeline_mut(title).ok_or("no timeline")?;
            timeline.video_gaps = vec![0, 60];
            assert_eq!(clips_over_room(&project), []);
        }
        let all = dir.join("all.m2v");
        video(&all, 90, 0..90)?;
        let (project, _) = project(&[&all, &starts], &sound)?;
        let found = clips_over_room(&project);
        let names: Vec<_> = found.iter().map(|clip| (clip.over, &*clip.clip)).collect();
        assert_eq!(names, [(OverRoom::AsItIs, "all")]);
        Ok(())
    }

    /// M6.1031: where the sound is over, the video has its part of the stream: what is too much beside it is not after it.
    #[test]
    fn video_after_the_end_of_the_sound_has_its_room() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("over-room-after")?;
        let late = dir.join("late.m2v");
        video(&late, 210, 60..210)?;
        for (seconds, stops) in [(7, true), (2, false)] {
            let sound = wav(&dir.join(format!("{seconds}.wav")), (6, 96_000), seconds)?;
            let (project, _) = project(&[&late], &sound)?;
            assert_eq!(refusal(&project).is_some(), stops, "{seconds}");
            assert_eq!(clips_over_room(&project).len(), usize::from(stops));
        }
        Ok(())
    }
}
