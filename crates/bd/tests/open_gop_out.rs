//! M6.789 (GitHub #68): a clip of video that goes on a Blu-ray as it is can end in front of an open group of pictures
//! without losing the last pictures before it: those are decoded after the I picture that opens the group, which the clip
//! has no place for. Its out point is on the first of them now; an older project's, on the I picture, has them encoded.
//! Needs ffmpeg (with libx264 for H.264); skipped without.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_bd::build_bdmv;
use disccraft_dvd::CutPoints;
use disccraft_project::{BdCodec, BdVideo, ClipTrim, DiscKind, Link, Project, Tick, VideoStandard};
use disccraft_test_support::{TempDir, ffmpeg};
use disccraft_transcode::hd::read_h264_index;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The pictures of a recording.
const PICTURES: usize = 60;
/// The pictures of a group, and those shown before the I picture that opens one.
const GROUP: usize = 15;
const LEADING: usize = 2;

/// What ffmpeg decodes of `file`'s video with the arguments `args`; a decoding error fails the test.
fn decoded(ffmpeg: &Path, file: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(file)
        .args(["-map", "0:v:0", "-fps_mode", "passthrough"])
        .args(args)
        .arg("-")
        .output()
        .unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{file:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

/// The MD5 of each decoded picture of `file`'s video.
fn pictures(ffmpeg: &Path, file: &Path) -> Vec<String> {
    String::from_utf8_lossy(&decoded(ffmpeg, file, &["-f", "framemd5"]))
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.rsplit(',').next().map(|hash| hash.trim().to_string()))
        .collect()
}

/// The luma of each decoded picture of `file`'s video, 160 x 90. (Its chroma is left out here: ffmpeg gives gray pictures
/// another range when a stream states its colours.)
fn small(ffmpeg: &Path, file: &Path) -> Vec<Vec<u8>> {
    let filter = ["-vf", "scale=160:90,format=yuv420p", "-f", "rawvideo"];
    decoded(ffmpeg, file, &filter)
        .as_chunks::<{ 160 * 90 * 3 / 2 }>()
        .0
        .iter()
        .map(|picture| picture[..160 * 90].to_vec())
        .collect()
}

/// The mean difference of two pictures' samples.
fn difference(one: &[u8], other: &[u8]) -> f64 {
    let sum: u64 = one
        .iter()
        .zip(other)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    sum as f64 / one.len() as f64
}

/// The number of pictures of each encode that the build in `out` made.
fn encodes(out: &Path) -> Vec<usize> {
    std::fs::read_dir(out.join("disccraft-cache"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            name.starts_with("hd-") && name.ends_with(".idx")
        })
        .map(|path| read_h264_index(&path).unwrap().len())
        .collect()
}

/// A recording of 2.4 seconds of 1080i50 in open groups of pictures, in the file `name` of `dir`: H.264, or MPEG-2 when the
/// name says so, with AC-3 but in an elementary stream. `None` when ffmpeg cannot make it.
fn recording(ffmpeg: &Path, dir: &TempDir, name: &str) -> Option<PathBuf> {
    let video = dir.join(name);
    let sound = !name.ends_with(".m2v");
    let mut command = Command::new(ffmpeg);
    let _ = command
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=1920x1080:rate=25");
    if sound {
        let _ = command.args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"]);
    }
    let _ = command.args(["-frames:v", &PICTURES.to_string(), "-t", "2.4"]);
    let coding = if name.starts_with("mpeg2") {
        format!(
            "-c:v mpeg2video -profile:v 4 -level:v 4 -bf {LEADING} -g {GROUP} -sc_threshold 1000000000 -b:v 18M \
             -maxrate 25M -bufsize 9M"
        )
    } else {
        format!(
            "-c:v libx264 -preset veryfast -profile:v high -level 4.1 -crf 24 -x264-params open-gop=1:keyint={GROUP}:\
             min-keyint={GROUP}:bframes={LEADING}:b-adapt=0:ref=2:scenecut=0:tff=1"
        )
    };
    let _ = command
        .args(coding.split(' '))
        .args(["-pix_fmt", "yuv420p", "-flags", "+ildct+ilme"])
        .args(["-aspect", "16:9"]);
    if sound {
        let _ = command.args(["-c:a", "ac3", "-b:a", "192k"]);
    }
    let made = command.arg(&video).status();
    if !made.is_ok_and(|status| status.success()) {
        eprintln!("ffmpeg cannot make {name} (no libx264?); skipping");
        return None;
    }
    Some(video)
}

/// The MP4 `video` without its first `pictures` pictures: they stay in the file, hidden by its edit.
fn cut(ffmpeg: &Path, dir: &TempDir, video: &Path, pictures: usize) -> PathBuf {
    let part = dir.join("part.mp4");
    let copied = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-ss"])
        .arg((pictures as f64 / 25.0).to_string())
        .arg("-i")
        .arg(video)
        .args(["-c", "copy"])
        .arg(&part)
        .status();
    assert!(copied.is_ok_and(|status| status.success()));
    part
}

/// A 1080i50 disc whose titles are of H.264, or of MPEG-2.
fn disc(mpeg2: bool) -> Project {
    let mut p = Project::default();
    p.settings.kind = DiscKind::BluRay;
    p.settings.standard = VideoStandard::Pal;
    p.settings.bd_video = BdVideo::Hd1080i50;
    p.settings.bd_codec = if mpeg2 { BdCodec::Mpeg2 } else { BdCodec::H264 };
    p
}

/// Where the clips of `video` can be cut.
fn cut_points(p: &Project, video: &Path, dir: &TempDir) -> CutPoints {
    disccraft_dvd::bd_cut_points(p, video, dir.path())
        .unwrap()
        .unwrap_or_else(|| panic!("{video:?}: no cut points"))
}

/// The frames on which the groups of pictures of a file of `count` pictures open, but for its start.
fn groups(cuts: &CutPoints, count: usize) -> Vec<usize> {
    let mut groups: Vec<usize> = (0..count)
        .filter_map(|frame| cuts.nearest(frame as i64, true, &|frame| frame > 0))
        .filter_map(|frame| usize::try_from(frame).ok())
        .collect();
    groups.dedup();
    groups
}

/// The title of a disc built anew in `dir`: the pictures of each encode made, the MD5 of each of its pictures and how it
/// looks. Each picture is decoded after the one before it, and shown a frame after it.
fn built(ffmpeg: &Path, p: &Project, dir: &TempDir) -> (Vec<usize>, Vec<String>, Vec<Vec<u8>>) {
    let out = dir.join("disc");
    let _ = build_bdmv(p, &out).unwrap();
    let clip = out.join("BDMV/STREAM/00001.m2ts");
    let (shown, looks) = (pictures(ffmpeg, &clip), small(ffmpeg, &clip));
    let mut encoded = encodes(&out);
    encoded.sort_unstable();
    let (_, index) = disccraft_transcode::ts_index::open(&clip).unwrap();
    for stream in &index.streams {
        let times = stream.units.iter().filter_map(|unit| unit.dts.or(unit.pts));
        let times: Vec<i64> = times.collect();
        assert!(
            times.array_windows().all(|[before, after]| before < after),
            "{times:?}"
        );
    }
    std::fs::remove_dir_all(&out).unwrap();
    (encoded, shown, looks)
}

/// `look` is the picture `own` of `source`, encoded: much more like that one than like the ones beside it.
fn assert_like(look: &[u8], source: &[Vec<u8>], own: usize, name: &str) {
    let like = |other: usize| difference(look, &source[other]);
    for other in [own.checked_sub(1), own.checked_add(1)]
        .into_iter()
        .flatten()
    {
        assert!(
            other >= source.len() || like(own) * 2.0 < like(other),
            "{name}: {:.2} from its own, {:.2} from one beside it",
            like(own),
            like(other)
        );
    }
}

/// Frames of 25 a second.
fn frames(count: usize) -> Tick {
    Tick(i64::try_from(count).unwrap() * (254_016_000_000 / 25))
}

/// A clip from the frame `start` up to `end`.
fn trim(start: usize, end: Option<usize>) -> ClipTrim {
    ClipTrim {
        start: u32::try_from(start).unwrap(),
        end: end.map(|end| u32::try_from(end).unwrap()),
    }
}

#[test]
fn a_clip_that_ends_before_an_open_group_keeps_its_last_pictures() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-open-gop-out").unwrap();
    // (The last one is cut out of the MP4 within its first group of pictures, the pictures before the cut hidden by its edit
    // (M6.788): those up to the second group are encoded too.)
    for (name, hidden) in [
        ("h264.m2ts", 0),
        ("h264.mp4", 0),
        ("h264.mkv", 0),
        ("mpeg2.m2ts", 0),
        ("mpeg2.m2v", 0),
        ("h264-cut.mp4", 5),
    ] {
        let Some(mut video) = recording(&ffmpeg, &dir, name) else {
            continue;
        };
        let (whole, source) = (pictures(&ffmpeg, &video), small(&ffmpeg, &video));
        assert_eq!(whole.len(), PICTURES, "{name}");
        if hidden > 0 {
            video = cut(&ffmpeg, &dir, &video, hidden);
        }
        let (whole, source) = (&whole[hidden..], &source[hidden..]);
        let count = whole.len();

        let mut p = disc(name.starts_with("mpeg2"));
        let v = p.add_asset(&video).unwrap();
        let t = p.add_timeline(v, Some("Main".to_string())).unwrap();
        p.settings.first_play = Link::Timeline { id: t, chapter: 0 };
        let cuts = cut_points(&p, &video, &dir);
        // Its first own group's I picture, and the one the clip ends in front of.
        let groups = groups(&cuts, count);
        let head = if hidden > 0 { groups[0] } else { 0 };
        let opens = *groups.iter().find(|frame| **frame > GROUP).unwrap();
        let last = opens - LEADING;
        let end = cuts.nearest(opens as i64, false, &|_| true).unwrap();
        assert_eq!(usize::try_from(end).unwrap(), last, "{name}");
        if hidden == 0 {
            // The start of the file stays what it is.
            assert_eq!(cuts.nearest(0, false, &|_| true), Some(0), "{name}");
        }

        // The clip, and the whole recording after it.
        let _ = p.append_timeline_video(t, v, frames(opens)).unwrap();
        let mut build = |end: usize, source_only: bool| {
            p.settings.bd_source_video_only = source_only;
            p.timeline_mut(t).unwrap().video_trims = vec![trim(0, Some(end))];
            built(&ffmpeg, &p, &dir)
        };
        // The pictures `shown` (looking as `looks`) are those of the recording up to `end`, then all of them: the very
        // ones, but for those encoded, which look like them and not like the ones beside them.
        let check = |shown: &[String], looks: &[Vec<u8>], end: usize| {
            assert_eq!(shown.len(), end + count, "{name}");
            for (at, own) in (0..end).chain(0..count).enumerate() {
                if own >= head && (at >= end || own < last) {
                    assert_eq!(shown[at], whole[own], "{name}: picture {at}");
                } else {
                    assert_like(&looks[at], source, own, &format!("{name}: picture {at}"));
                }
            }
        };
        let ahead: &[usize] = if head > 0 { &[head] } else { &[] };
        // Up to where the group's pictures begin to be shown: the recording's own pictures.
        let (encoded, shown, looks) = build(last, false);
        assert_eq!(encoded, ahead, "{name}");
        check(&shown, &looks, last);
        // Up to its I picture, as projects were trimmed: those before that one are encoded.
        let (encoded, shown, looks) = build(opens, false);
        assert_eq!(encoded, [&[LEADING], ahead].concat(), "{name}");
        check(&shown, &looks, opens);
        // Where nothing may be encoded they are left out.
        if head == 0 {
            let (encoded, shown, looks) = build(opens, true);
            assert!(encoded.is_empty(), "{name}: {encoded:?}");
            check(&shown, &looks, last);
        }
    }
}

/// A title of clips of every kind, several times over: an MP4 whose edit hides its start, clips that start and end at open
/// groups (some as an older project has them), whole ones, and one that is converted. Every picture is there once, in its
/// place, and the files' own ones are theirs to the bit.
#[test]
fn clips_of_every_kind_make_one_title() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    const HIDDEN: usize = 5;
    let dir = TempDir::new("bd-mixed-clips").unwrap();
    let names = ["h264.mp4", "h264.m2ts", "h264.mkv", "mpeg2.m2ts"];
    let made: Option<Vec<PathBuf>> = names
        .iter()
        .map(|name| recording(&ffmpeg, &dir, name))
        .collect();
    let Some(made) = made else {
        return;
    };
    let [mp4, ts, mkv, mpeg2] = made.as_array::<4>().unwrap();
    let part = cut(&ffmpeg, &dir, mp4, HIDDEN);
    // Of each file: the MD5s of its pictures, and how they look.
    let seen = |video: &Path, hidden: usize| {
        let (mut whole, mut looks) = (pictures(&ffmpeg, video), small(&ffmpeg, video));
        let _ = (whole.drain(..hidden), looks.drain(..hidden));
        (whole, looks)
    };
    let files = [
        (&part, seen(mp4, HIDDEN)),
        (ts, seen(ts, 0)),
        (mkv, seen(mkv, 0)),
        (mpeg2, seen(mpeg2, 0)),
    ];
    const PART: usize = 0;
    const TS: usize = 1;
    const MKV: usize = 2;
    const MPEG2: usize = 3;

    let mut p = disc(false);
    let assets: Vec<_> = files
        .iter()
        .map(|(video, _)| p.add_asset(video).unwrap())
        .collect();
    let opens: Vec<Vec<usize>> = files[..3]
        .iter()
        .map(|(video, (whole, _))| groups(&cut_points(&p, video, &dir), whole.len()))
        .collect();
    let (first, second) = (opens[PART][0], opens[PART][1]);
    let [start, end] = [opens[TS][0], opens[TS][1]];
    // The clips: the file of each, its trim, and how many of its first and of its last pictures are encoded.
    let round = [
        (PART, trim(0, Some(second)), (first, LEADING)),
        (TS, trim(start, Some(end - LEADING)), (0, 0)),
        (MPEG2, trim(0, Some(20)), (20, 0)),
        (MKV, trim(opens[MKV][1], None), (0, 0)),
        (PART, trim(0, None), (first, 0)),
        (PART, trim(first, Some(second - LEADING)), (0, 0)),
        (TS, trim(start, Some(end)), (0, LEADING)),
    ];
    let clips: Vec<_> = round.iter().cycle().take(round.len() * 3).collect();
    let t = p
        .add_timeline(assets[clips[0].0], Some("Main".to_string()))
        .unwrap();
    p.settings.first_play = Link::Timeline { id: t, chapter: 0 };
    let mut wanted = Vec::new();
    for (number, (file, trim, (head, tail))) in clips.iter().enumerate() {
        if number > 0 {
            let _ = p
                .append_timeline_video(t, assets[*file], frames(wanted.len()))
                .unwrap();
        }
        let count = files[*file].1.0.len();
        let end = trim.end.map_or(count, |end| end as usize);
        let start = trim.start as usize;
        wanted.extend((start..end).map(|own| {
            let encoded = own < start + head || own + tail >= end;
            (number, *file, own, encoded)
        }));
    }
    p.timeline_mut(t).unwrap().video_trims = clips.iter().map(|(_, trim, _)| *trim).collect();

    let (encoded, shown, looks) = built(&ffmpeg, &p, &dir);
    // Each piece is encoded once, however often it is shown.
    let mut pieces = vec![first, LEADING, LEADING, 20];
    pieces.sort_unstable();
    assert_eq!(encoded, pieces);
    assert_eq!(shown.len(), wanted.len());
    for (at, (number, file, own, encoded)) in wanted.into_iter().enumerate() {
        let (_, (whole, source)) = &files[file];
        let name = format!("picture {at} (clip {number}, its file's {own})");
        if encoded {
            assert_like(&looks[at], source, own, &name);
        } else {
            assert_eq!(shown[at], whole[own], "{name}");
        }
    }
}
