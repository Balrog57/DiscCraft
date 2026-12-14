//! M6.422 check: the subtitle tracks inside an MKV (SubRip and ASS here) become a new timeline's subtitle tracks, each
//! taken out as a `.srt` beside the project, in the language the file names, with the file's times and text (ASS
//! override tags taken out). M6.542: an MP4's text track (`mov_text`, 3GPP timed text) the same way, and an MKV's
//! VobSub as a `.idx` + `.sub` with the same subpicture units at the same times (only on a DVD). The files are made
//! with ffmpeg (the outside oracle); without it the tests are skipped.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_engine::Session;
use disccraft_test_support::ffmpeg;
use serde_json::{Value, json};
use std::process::Command;

const JAPANESE: &str = "1\n00:00:00,500 --> 00:00:01,500\nこんにちは\n\n2\n00:00:02,000 --> 00:00:03,250\n二行目の\n字幕です\n\n";
const ENGLISH: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 480\n\n\
[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, \
Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, \
MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,\
1,2,0,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:00.75,0:00:01.75,Default,,0,0,0,,{\\i1}Hello{\\i0}, world\n\
Dialogue: 0,0:00:02.50,0:00:03.50,Default,,0,0,0,,Line one\\NLine two\n";

fn cues(session: &mut Session, asset: u64) -> Vec<(i64, i64, String)> {
    let value = session
        .execute("subtitle.cues", &json!({ "asset": asset }))
        .unwrap();
    value["cues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|cue| {
            // `as` is exact enough for milliseconds.
            let ms = |key: &str| (cue[key].as_f64().unwrap() * 1000.0).round() as i64;
            let text = match &cue["text"] {
                Value::Array(lines) => lines
                    .iter()
                    .map(|line| line.as_str().unwrap().to_owned())
                    .collect::<Vec<_>>()
                    .join("|"),
                other => other.as_str().unwrap_or_default().replace('\n', "|"),
            };
            (ms("start"), ms("end"), text)
        })
        .collect()
}

#[test]
fn an_mkvs_subtitle_tracks_become_the_timelines() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("disccraft-embedded-subs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ja.srt"), JAPANESE).unwrap();
    std::fs::write(dir.join("en.ass"), ENGLISH).unwrap();
    let video = dir.join("subtitled.mkv");
    let made = Command::new(&ffmpeg)
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=30000/1001",
        ])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .arg("-i")
        .arg(dir.join("ja.srt"))
        .arg("-i")
        .arg(dir.join("en.ass"))
        .args([
            "-map", "0:v", "-map", "1:a", "-map", "2:s", "-map", "3:s", "-t", "4",
        ])
        .args([
            "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-c:s", "copy",
        ])
        .args([
            "-metadata:s:s:0",
            "language=jpn",
            "-metadata:s:s:1",
            "language=eng",
        ])
        .arg(&video)
        .status()
        .unwrap();
    assert!(made.success());

    let mut session = Session::new();
    session.path = Some(dir.join("project.dcproj"));
    let asset = session
        .execute("asset.import", &json!({"path": video.to_string_lossy()}))
        .unwrap()["asset"]
        .as_u64()
        .unwrap();
    let timeline = session
        .execute("timeline.create", &json!({"asset": asset}))
        .unwrap()["timeline"]
        .as_u64()
        .unwrap();
    let tracks = session
        .project
        .timeline(disccraft_project::TimelineId(timeline))
        .unwrap()
        .subtitles
        .clone();
    let languages: Vec<&str> = tracks.iter().map(|track| track.language.as_str()).collect();
    assert_eq!(languages, ["ja", "en"]);
    // Each taken out beside the project.
    for track in &tracks {
        let asset = &session.project.assets[&track.asset];
        assert_eq!(asset.kind, disccraft_project::AssetKind::Subtitle);
        assert!(
            std::path::Path::new(&asset.path).starts_with(dir.join("project.subtitles")),
            "{}",
            asset.path
        );
    }
    assert_eq!(
        cues(&mut session, tracks[0].asset.0),
        [
            (500, 1500, "こんにちは".to_owned()),
            (2000, 3250, "二行目の|字幕です".to_owned()),
        ]
    );
    assert_eq!(
        cues(&mut session, tracks[1].asset.0),
        [
            (750, 1750, "Hello, world".to_owned()),
            (2500, 3500, "Line one|Line two".to_owned()),
        ]
    );
    // The probe lists them; the command finds them on the timeline already.
    let probe = session
        .execute("asset.probe", &json!({"asset": asset}))
        .unwrap();
    assert_eq!(
        probe["subtitleStreams"],
        json!([
            {"format": "text", "language": "ja", "name": "", "forced": false},
            {"format": "text", "language": "en", "name": "", "forced": false},
        ]),
        "{probe}"
    );
    let imported = session
        .execute(
            "timeline.importSourceSubtitles",
            &json!({"timeline": timeline}),
        )
        .unwrap();
    let there = json!({"added": 0, "extended": 0, "there": 2, "skipped": 0});
    assert_eq!(imported, there);
    let count = session
        .project
        .timeline(disccraft_project::TimelineId(timeline))
        .unwrap()
        .subtitles
        .len();
    assert_eq!(count, 2);
    // One that was edited keeps its changes, and the file's own come beside it.
    let first = session
        .project
        .timeline(disccraft_project::TimelineId(timeline))
        .unwrap()
        .subtitles[0]
        .asset
        .0;
    session
        .execute(
            "subtitle.setCue",
            &json!({"asset": first, "cue": 0, "text": "こんばんは"}),
        )
        .unwrap();
    let imported = session
        .execute(
            "timeline.importSourceSubtitles",
            &json!({"timeline": timeline}),
        )
        .unwrap();
    let beside = json!({"added": 1, "extended": 0, "there": 1, "skipped": 0});
    assert_eq!(imported, beside);
    assert_eq!(cues(&mut session, first)[0].2, "こんばんは");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs ffmpeg with `args`, quietly; whether it made its output.
fn run(ffmpeg: &std::path::Path, args: &[&std::ffi::OsStr]) -> bool {
    Command::new(ffmpeg)
        .args(["-v", "error", "-y"])
        .args(args)
        .status()
        .is_ok_and(|status| status.success())
}

/// The timeline made of `video` in a new project beside `dir` (a Blu-ray when `bluray`): its subtitle tracks.
fn timeline_of(dir: &std::path::Path, video: &std::path::Path, bluray: bool) -> (Session, u64) {
    let mut session = Session::new();
    session.path = Some(dir.join("project.dcproj"));
    if bluray {
        session.project.settings.kind = disccraft_project::DiscKind::BluRay;
    }
    let asset = session
        .execute("asset.import", &json!({"path": video.to_string_lossy()}))
        .unwrap()["asset"]
        .as_u64()
        .unwrap();
    let timeline = session
        .execute("timeline.create", &json!({"asset": asset}))
        .unwrap()["timeline"]
        .as_u64()
        .unwrap();
    (session, timeline)
}

/// A short MKV `name` in `folder` (made if need be), whose subtitle tracks say `texts`.
fn mkv_saying(
    ffmpeg: &std::path::Path,
    folder: &std::path::Path,
    name: &str,
    texts: &[&str],
) -> std::path::PathBuf {
    std::fs::create_dir_all(folder).unwrap();
    let video = folder.join(name);
    let mut command = Command::new(ffmpeg);
    command.args(["-v", "error", "-y", "-f", "lavfi", "-i"]);
    command.arg("testsrc2=size=320x240:rate=30000/1001:duration=2");
    for (number, text) in texts.iter().enumerate() {
        let file = folder.join(format!("{name}.{number}.srt"));
        std::fs::write(
            &file,
            format!("1\n00:00:00,500 --> 00:00:01,500\n{text}\n\n"),
        )
        .unwrap();
        command.arg("-i").arg(file);
    }
    for input in 0..=texts.len() {
        command.arg("-map").arg(input.to_string());
    }
    command.args(["-c:v", "mpeg4", "-c:s", "copy"]).arg(&video);
    assert!(command.status().unwrap().success());
    video
}

/// The files of the subtitle tracks of every timeline, and what the first cue of each says.
fn said(session: &mut Session) -> Vec<(std::path::PathBuf, String)> {
    let timelines = session.project.timelines.values();
    let tracks: Vec<_> = timelines
        .flat_map(|timeline| &timeline.subtitles)
        .map(|track| track.asset)
        .collect();
    tracks
        .into_iter()
        .map(|asset| {
            let path = session.project.assets[&asset].path.clone().into();
            (path, cues(session, asset.0)[0].2.clone())
        })
        .collect()
}

/// M6.1015: subtitles that were taken out for a project without a file and edited in another app (Edit Original opens
/// them where they are) stay when the project is let go unsaved; the others go.
#[test]
fn subtitles_edited_in_another_app_are_not_thrown_away() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("embedded-subs-edited").unwrap();
    let video = mkv_saying(&ffmpeg, &dir, "film.mkv", &["One", "Two"]);
    let mut session = Session::new();
    session
        .execute("timeline.import", &json!({ "paths": [video] }))
        .unwrap();
    let files: Vec<_> = said(&mut session)
        .into_iter()
        .map(|(file, _)| file)
        .collect();
    assert_eq!(files.len(), 2);
    std::fs::write(&files[0], "1\n00:00:00,500 --> 00:00:01,500\nCorrected\n").unwrap();
    drop(session);
    assert!(files[0].is_file(), "what was edited is gone");
    assert!(!files[1].exists());
    let folder = files[0].parent().and_then(std::path::Path::parent).unwrap();
    std::fs::remove_dir_all(folder).unwrap();
}

/// M6.1017: videos of one name in different folders (as a tool names every disc's film) each keep their own subtitles:
/// those of the second one took the place of the first one's, whose title showed them too. And a file that was edited in
/// another app is not written over when the video's subtitles are taken out again.
#[test]
fn videos_of_one_name_keep_their_own_subtitles() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("embedded-subs-one-name").unwrap();
    let first = mkv_saying(&ffmpeg, &dir.join("a"), "title_t00.mkv", &["First film"]);
    let second = mkv_saying(&ffmpeg, &dir.join("b"), "title_t00.mkv", &["Second film"]);
    let mut session = Session::new();
    session.path = Some(dir.join("project.dcproj"));
    for video in [&first, &second, &first] {
        session
            .execute("timeline.import", &json!({ "paths": [video] }))
            .unwrap();
    }
    let found = said(&mut session);
    let texts: Vec<&str> = found.iter().map(|(_, text)| text.as_str()).collect();
    assert_eq!(texts, ["First film", "Second film", "First film"]);
    assert_eq!(found[0].0, found[2].0, "the same subtitles are one file");

    // Edited, then the same video once more.
    let edited = "1\n00:00:00,500 --> 00:00:01,500\nCorrected\n";
    std::fs::write(&found[0].0, edited).unwrap();
    session
        .execute("timeline.import", &json!({ "paths": [&first] }))
        .unwrap();
    assert_eq!(std::fs::read_to_string(&found[0].0).unwrap(), edited);
    let found = said(&mut session);
    assert_eq!(found[3].1, "First film");
}

/// M6.1058: a video that was exported once more with other subtitles: taken out again, they take the place of the ones
/// before in the same track, also after the project was saved. They were a second track. One that was edited in another
/// app stays, and the new ones are a track beside it.
#[test]
fn the_subtitles_of_a_new_export_take_the_place_of_the_old_ones() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("embedded-subs-again").unwrap();
    let export = |texts: &[&str]| mkv_saying(&ffmpeg, &dir, "film.mkv", texts);
    let video = export(&["One", "Two"]);
    let mut session = Session::new();
    let timeline = session
        .execute("timeline.import", &json!({ "paths": [video] }))
        .unwrap()["timelines"][0]
        .clone();
    let take_out = |session: &mut Session| {
        let params = json!({ "timeline": timeline });
        let done = session
            .execute("timeline.importSourceSubtitles", &params)
            .unwrap();
        let texts = said(session).into_iter().map(|(_, text)| text);
        (
            [&done["added"], &done["extended"], &done["there"]]
                .map(|count| count.as_u64().unwrap()),
            texts.collect::<Vec<_>>(),
        )
    };
    let is = |counts: [u64; 3], texts: &[&str]| {
        (counts, texts.iter().map(|&text| text.to_owned()).collect())
    };
    assert_eq!(take_out(&mut session), is([0, 0, 2], &["One", "Two"]));
    export(&["One more", "Two"]);
    assert_eq!(take_out(&mut session), is([0, 1, 1], &["One more", "Two"]));
    // Beside the project now.
    session
        .execute("file.save", &json!({ "path": dir.join("project.dcproj") }))
        .unwrap();
    export(&["Once again", "Two"]);
    assert_eq!(
        take_out(&mut session),
        is([0, 1, 1], &["Once again", "Two"])
    );
    let edited = said(&mut session)[0].0.clone();
    assert!(edited.starts_with(dir.join("project.subtitles")));
    std::fs::write(&edited, "1\n00:00:00,500 --> 00:00:01,500\nCorrected\n").unwrap();
    export(&["The last", "Two"]);
    assert_eq!(
        take_out(&mut session),
        is([1, 0, 1], &["Corrected", "Two", "The last"])
    );
}

/// M6.542: an MP4's text track (as ffmpeg's `mov_text` writes 3GPP timed text) becomes a subtitle track, taken out
/// as a `.srt` with its times and text, in the language the file names.
#[test]
fn an_mp4s_text_track_becomes_the_timelines() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("disccraft-mp4-text-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ja.srt"), JAPANESE).unwrap();
    let video = dir.join("subtitled.mp4");
    let srt = dir.join("ja.srt");
    let args: Vec<&std::ffi::OsStr> = [
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x240:rate=30000/1001",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000",
        "-i",
    ]
    .iter()
    .map(std::ffi::OsStr::new)
    .chain([srt.as_os_str()])
    .chain(
        [
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map",
            "2:s",
            "-t",
            "4",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-c:s",
            "mov_text",
            "-metadata:s:s:0",
            "language=jpn",
        ]
        .iter()
        .map(std::ffi::OsStr::new),
    )
    .chain([video.as_os_str()])
    .collect();
    assert!(run(&ffmpeg, &args));
    let (mut session, timeline) = timeline_of(&dir, &video, false);
    let tracks = session
        .project
        .timeline(disccraft_project::TimelineId(timeline))
        .unwrap()
        .subtitles
        .clone();
    let languages: Vec<&str> = tracks.iter().map(|track| track.language.as_str()).collect();
    assert_eq!(languages, ["ja"]);
    assert!(
        session.project.assets[&tracks[0].asset]
            .path
            .ends_with(".srt")
    );
    assert_eq!(
        cues(&mut session, tracks[0].asset.0),
        [
            (500, 1500, "こんにちは".to_owned()),
            (2000, 3250, "二行目の|字幕です".to_owned()),
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// M6.542: an MKV's VobSub (here one DiscCraft wrote and ffmpeg put into an MKV) is taken out as a `.idx` + `.sub`
/// holding the same subpicture units at the same times, for a DVD; M6.546: for a Blu-ray too.
#[test]
fn an_mkvs_vobsub_becomes_a_dvds() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("disccraft-mkv-vobsub-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Two subpictures: a white bar, and a larger one spanning packs.
    let unit = |width: u16, height: u16, seconds: u32| {
        let bitmap = disccraft_spu::Bitmap {
            width,
            height,
            pixels: (0..usize::from(width) * usize::from(height))
                .map(|at| u8::try_from(at % 3 + 1).unwrap())
                .collect(),
        };
        let params = disccraft_spu::SpuParams {
            x: 100,
            y: 400,
            colors: [0, 1, 2, 3],
            alpha: [0, 15, 15, 15],
            forced: false,
            stop_delay: Some(disccraft_spu::spu_delay_from_90k(seconds * 90_000)),
        };
        disccraft_spu::encode_spu(&bitmap, &params).unwrap()
    };
    let units = vec![(1.0, unit(40, 10, 1)), (2.5, unit(500, 60, 1))];
    let header = "# VobSub index file, v7 (do not modify this line!)\nsize: 720x480\norg: 0, 0\n\
                  scale: 100%, 100%\nalpha: 100%\nsmooth: OFF\nfadein/out: 0, 0\nalign: OFF at LEFT TOP\n\
                  time offset: 0\nforced subs: OFF\npalette: 000000, ffffff, 808080, 000000, 000000, 000000, \
                  000000, 000000, 000000, 000000, 000000, 000000, 000000, 000000, 000000, 000000\n\
                  custom colors: OFF, tridx: 0000, colors: 000000, 000000, 000000, 000000\n";
    let (idx, sub) = disccraft_transcode::vobsub_files(header, Some("ja"), &units);
    std::fs::write(dir.join("ja.idx"), idx).unwrap();
    std::fs::write(dir.join("ja.sub"), &sub).unwrap();
    let video = dir.join("vobsub.mkv");
    let idx_path = dir.join("ja.idx");
    let args: Vec<&std::ffi::OsStr> = [
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=720x480:rate=30000/1001",
        "-i",
    ]
    .iter()
    .map(std::ffi::OsStr::new)
    .chain([idx_path.as_os_str()])
    .chain(
        [
            "-map",
            "0:v",
            "-map",
            "1:s",
            "-t",
            "4",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:s",
            "copy",
            "-metadata:s:s:0",
            "language=jpn",
        ]
        .iter()
        .map(std::ffi::OsStr::new),
    )
    .chain([video.as_os_str()])
    .collect();
    assert!(run(&ffmpeg, &args));
    let found = disccraft_transcode::embedded_subtitles(&video);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].format, disccraft_transcode::EmbeddedFormat::VobSub);

    let (session, timeline) = timeline_of(&dir, &video, false);
    let tracks = session
        .project
        .timeline(disccraft_project::TimelineId(timeline))
        .unwrap()
        .subtitles
        .clone();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].language, "ja");
    let taken = std::path::PathBuf::from(&session.project.assets[&tracks[0].asset].path);
    assert_eq!(taken.extension().and_then(|ext| ext.to_str()), Some("idx"));
    // The same units at the same times: the `.sub` as DiscCraft writes those units, the times in the `.idx`.
    assert_eq!(std::fs::read(taken.with_extension("sub")).unwrap(), sub);
    let text = std::fs::read_to_string(&taken).unwrap();
    let times: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("timestamp: "))
        .collect();
    assert_eq!(
        times,
        [
            "00:00:01:000, filepos: 000000000",
            "00:00:02:500, filepos: 000000800"
        ]
    );
    assert!(text.contains("palette: 000000, ffffff, 808080"), "{text}");

    // M6.546: a Blu-ray takes it too (its build makes each subpicture PGS).
    let (session, timeline) = timeline_of(&dir.join("bd"), &video, true);
    let tracks = &session
        .project
        .timeline(disccraft_project::TimelineId(timeline))
        .unwrap()
        .subtitles;
    assert_eq!(tracks.len(), 1);
    assert!(
        session.project.assets[&tracks[0].asset]
            .path
            .ends_with(".idx")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// M6.547: an MP4's VobSub (`mp4s`; here one DiscCraft wrote and ffmpeg put into an MP4) is taken out as a `.idx` +
/// `.sub` with the same subpicture units at the same times, and the colours the MP4 keeps as `00 Y Cr Cb`.
#[test]
fn an_mp4s_vobsub_becomes_the_timelines() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("disccraft-mp4-vobsub-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let unit = |width: u16, x: u16| {
        let bitmap = disccraft_spu::Bitmap {
            width,
            height: 10,
            pixels: (0..usize::from(width) * 10)
                .map(|at| u8::try_from(at % 3 + 1).unwrap())
                .collect(),
        };
        let params = disccraft_spu::SpuParams {
            x,
            y: 400,
            colors: [0, 1, 2, 3],
            alpha: [0, 15, 15, 15],
            forced: false,
            stop_delay: Some(disccraft_spu::spu_delay_from_90k(90_000)),
        };
        disccraft_spu::encode_spu(&bitmap, &params).unwrap()
    };
    let units = vec![(1.0, unit(40, 100)), (2.5, unit(600, 20))];
    let header = "# VobSub index file, v7 (do not modify this line!)\nsize: 720x480\npalette: 000000, ffffff, \
                  ff0000, 0000ff, 000000, 000000, 000000, 000000, 000000, 000000, 000000, 000000, 000000, 000000, \
                  000000, 00ff00\n";
    let (idx, sub) = disccraft_transcode::vobsub_files(header, Some("en"), &units);
    std::fs::write(dir.join("en.idx"), idx).unwrap();
    std::fs::write(dir.join("en.sub"), &sub).unwrap();
    let video = dir.join("vobsub.mp4");
    let idx_path = dir.join("en.idx");
    let args: Vec<&std::ffi::OsStr> = [
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=720x480:rate=30000/1001",
        "-i",
    ]
    .iter()
    .map(std::ffi::OsStr::new)
    .chain([idx_path.as_os_str()])
    .chain(
        [
            "-map", "0:v", "-map", "1:s", "-t", "4", "-c:v", "libx264", "-pix_fmt", "yuv420p",
            "-c:s", "copy",
        ]
        .iter()
        .map(std::ffi::OsStr::new),
    )
    .chain([video.as_os_str()])
    .collect();
    assert!(run(&ffmpeg, &args));
    let found = disccraft_transcode::embedded_subtitles(&video);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].format, disccraft_transcode::EmbeddedFormat::VobSub);

    let (session, timeline) = timeline_of(&dir, &video, false);
    let tracks = session
        .project
        .timeline(disccraft_project::TimelineId(timeline))
        .unwrap()
        .subtitles
        .clone();
    assert_eq!(tracks.len(), 1);
    let taken = std::path::PathBuf::from(&session.project.assets[&tracks[0].asset].path);
    assert_eq!(taken.extension().and_then(|ext| ext.to_str()), Some("idx"));
    assert_eq!(std::fs::read(taken.with_extension("sub")).unwrap(), sub);
    let text = std::fs::read_to_string(&taken).unwrap();
    let times: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("timestamp: "))
        .collect();
    assert_eq!(
        times,
        [
            "00:00:01:000, filepos: 000000000",
            "00:00:02:500, filepos: 000000800"
        ]
    );
    // The colours come back within a step or two of rounding.
    let palette: Vec<[i32; 3]> = text
        .lines()
        .find_map(|line| line.strip_prefix("palette: "))
        .unwrap()
        .split(", ")
        .map(|colour| {
            let value = i32::from_str_radix(colour, 16).unwrap();
            [value >> 16, (value >> 8) & 255, value & 255]
        })
        .collect();
    let near =
        |got: [i32; 3], want: [i32; 3]| got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 3);
    assert!(near(palette[1], [255, 255, 255]), "{palette:?}");
    assert!(near(palette[2], [255, 0, 0]), "{palette:?}");
    assert!(near(palette[3], [0, 0, 255]), "{palette:?}");
    assert!(near(palette[15], [0, 255, 0]), "{palette:?}");
    assert!(text.contains("size: 720x480"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// M6.820: the subtitles follow the timeline's clips, as the linked sound and the chapters do: when a clip's head is
/// trimmed (and trimmed back), when a clip is taken off or moved; each clip's own, in the same undo step. Those added
/// after a trim are where the clip plays them, and a project says nothing of them until a clip is edited.
#[test]
fn subtitles_follow_the_timelines_clips() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("subtitles-follow").unwrap();
    let dir = dir.path();
    let srt = dir.join("en.srt");
    std::fs::write(
        &srt,
        "1\n00:00:01,000 --> 00:00:02,000\nOne\n\n2\n00:00:04,000 --> 00:00:07,000\nTwo\n\n\
         3\n00:00:08,000 --> 00:00:09,000\nThree\n",
    )
    .unwrap();
    let video = dir.join("ten.mkv");
    // Ten seconds of 25 pictures a second.
    let args = [
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x240:rate=25:duration=10",
        "-i",
    ];
    let args: Vec<&std::ffi::OsStr> = args
        .iter()
        .map(std::ffi::OsStr::new)
        .chain([srt.as_os_str()])
        .chain(
            [
                "-map", "0:v", "-map", "1:s", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:s",
                "copy",
            ]
            .iter()
            .map(std::ffi::OsStr::new),
        )
        .chain([video.as_os_str()])
        .collect();
    assert!(run(&ffmpeg, &args));

    let mut session = Session::new();
    session.path = Some(dir.join("project.dcproj"));
    session.project.settings.standard = disccraft_project::VideoStandard::Pal;
    let asset = session
        .execute("asset.import", &json!({"path": video.to_string_lossy()}))
        .unwrap()["asset"]
        .as_u64()
        .unwrap();
    let timeline = session
        .execute("timeline.create", &json!({"asset": asset}))
        .unwrap()["timeline"]
        .as_u64()
        .unwrap();
    let id = disccraft_project::TimelineId(timeline);
    // Seconds as ticks, and what a track shows, in milliseconds.
    let at = |seconds: f64| (seconds * 254_016_000_000.0) as i64;
    let shown = |session: &mut Session, track: usize| -> Vec<(i64, i64)> {
        let asset = session.project.timeline(id).unwrap().subtitles[track]
            .asset
            .0;
        session
            .execute(
                "subtitle.cues",
                &json!({"asset": asset, "timeline": timeline, "track": track}),
            )
            .unwrap()["cues"]
            .as_array()
            .unwrap()
            .iter()
            .map(|cue| {
                let ms = |key: &str| (cue[key].as_f64().unwrap() * 1000.0).round() as i64;
                (ms("start"), ms("end"))
            })
            .collect()
    };
    let own = [(1000, 2000), (4000, 7000), (8000, 9000)];
    assert_eq!(shown(&mut session, 0), own);
    let untouched = serde_json::to_string(&session.project).unwrap();
    assert!(!untouched.contains("\"spans\""));

    // Five seconds off the head: the first subtitle goes, the second has two seconds left.
    let trim = |session: &mut Session, clip: usize, edge: &str, seconds: f64| {
        session
            .execute(
                "timeline.trimVideo",
                &json!({"timeline": timeline, "clip": clip, "edge": edge, "time": at(seconds)}),
            )
            .unwrap();
    };
    trim(&mut session, 0, "in", 5.0);
    let trimmed = [(0, 2000), (3000, 4000)];
    assert_eq!(shown(&mut session, 0), trimmed);
    // Taken from the video again, they are the same track (M6.871); those added now are where the clip plays them.
    let take = |session: &mut Session| {
        let params = json!({"timeline": timeline});
        let taken = session.execute("timeline.importSourceSubtitles", &params);
        let taken = taken.unwrap();
        ["added", "extended", "there"].map(|key| taken[key].as_u64().unwrap())
    };
    let before = session.project.clone();
    assert_eq!(take(&mut session), [0, 0, 1]);
    assert_eq!(session.project, before);
    session
        .execute(
            "timeline.removeSubtitleTrack",
            &json!({"timeline": timeline, "track": 0}),
        )
        .unwrap();
    assert_eq!(take(&mut session), [1, 0, 0]);
    assert_eq!(shown(&mut session, 0), trimmed);
    // A saved project keeps them.
    let saved = serde_json::to_string(&session.project).unwrap();
    let opened: disccraft_project::Project = serde_json::from_str(&saved).unwrap();
    assert_eq!(opened, session.project);

    // Two seconds of the head back: from three seconds of the file on.
    trim(&mut session, 0, "in", -2.0);
    assert_eq!(shown(&mut session, 0), [(1000, 4000), (5000, 6000)]);
    // All of it.
    trim(&mut session, 0, "in", -3.0);
    assert_eq!(shown(&mut session, 0), own);
    // One step back is the trim and its subtitles.
    session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(shown(&mut session, 0), [(1000, 4000), (5000, 6000)]);
    session.execute("edit.redo", &json!({})).unwrap();

    // A second clip, with subtitles of its own from a file for the whole timeline.
    session
        .execute(
            "timeline.appendVideo",
            &json!({"timeline": timeline, "asset": asset}),
        )
        .unwrap();
    let whole = dir.join("whole.srt");
    std::fs::write(
        &whole,
        "1\n00:00:08,000 --> 00:00:09,000\nFirst\n\n2\n00:00:12,000 --> 00:00:13,000\nSecond\n\n\
         3\n00:00:15,000 --> 00:00:16,000\nLast\n",
    )
    .unwrap();
    let file = session
        .execute("asset.import", &json!({"path": whole.to_string_lossy()}))
        .unwrap()["asset"]
        .as_u64()
        .unwrap();
    session
        .execute(
            "timeline.addSubtitleTrack",
            &json!({"timeline": timeline, "asset": file}),
        )
        .unwrap();
    // The second clip's head: the first clip's subtitles stay.
    trim(&mut session, 1, "in", 14.0);
    assert_eq!(shown(&mut session, 1), [(8000, 9000), (11000, 12000)]);
    assert_eq!(shown(&mut session, 0), own);
    // Two seconds further along, behind black.
    session
        .execute(
            "timeline.moveVideo",
            &json!({"timeline": timeline, "clip": 1, "time": at(12.0)}),
        )
        .unwrap();
    assert_eq!(shown(&mut session, 1), [(8000, 9000), (13000, 14000)]);
    // The first clip taken off (with the empty stretch after it staying): the second's come forward.
    session
        .execute(
            "timeline.removeVideo",
            &json!({"timeline": timeline, "clip": 0}),
        )
        .unwrap();
    assert_eq!(shown(&mut session, 1), [(3000, 4000)]);
    assert_eq!(shown(&mut session, 0), []);
}

/// What subtitle track `track` of the session's `timeline` shows: each text and when it appears, in tenths of a
/// second.
fn shown_on(session: &mut Session, timeline: u64, track: usize) -> Vec<(String, i64)> {
    let asset = session
        .project
        .timeline(disccraft_project::TimelineId(timeline))
        .unwrap()
        .subtitles[track]
        .asset
        .0;
    let params = json!({"asset": asset, "timeline": timeline, "track": track});
    let cues = session.execute("subtitle.cues", &params).unwrap();
    cues["cues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|cue| {
            let start = cue["start"].as_f64().unwrap() * 10.0;
            (
                cue["text"].as_str().unwrap().to_owned(),
                start.round() as i64,
            )
        })
        .collect()
}

/// M6.832: "Subtitles in the Video" takes those of every clip on the timeline (before, of the first one only), each
/// language on one track. The track made with the timeline takes the other clips' too, and all of them follow their
/// clips when these are trimmed, trimmed back or taken off, and undo; they are written out where they are shown.
#[test]
fn the_subtitles_of_every_clip_are_taken() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("subtitles-every-clip").unwrap();
    let dir = dir.path();
    let text = |name: &str, lines: &[(u32, &str)]| {
        let lines: String = lines
            .iter()
            .map(|(at, text)| format!("1\n00:00:0{at},000 --> 00:00:0{at},800\n{text}\n\n"))
            .collect();
        std::fs::write(dir.join(name), lines).unwrap();
        dir.join(name)
    };
    let first = text("first.srt", &[(1, "One"), (5, "Two")]);
    let second = text("second.srt", &[(0, "Three"), (3, "Four"), (5, "Five")]);
    let japanese = text("japanese.srt", &[(3, "四")]);
    // Six seconds of 25 pictures a second with the subtitles of `files`.
    let video = |name: &str, files: &[(&std::path::Path, &str)]| {
        let video = dir.join(name);
        let mut command = Command::new(&ffmpeg);
        command.args(["-v", "error", "-y", "-f", "lavfi", "-i"]);
        command.arg("testsrc2=size=320x240:rate=25:duration=6");
        for (file, _) in files {
            command.arg("-i").arg(file);
        }
        command.args(["-map", "0:v", "-c:v", "libx264", "-pix_fmt", "yuv420p"]);
        for (number, (_, language)) in files.iter().enumerate() {
            command.args(["-map", &format!("{}:s", number + 1)]);
            command.arg(format!("-metadata:s:s:{number}"));
            command.arg(format!("language={language}"));
        }
        command.args(["-c:s", "srt"]).arg(&video);
        assert!(command.status().unwrap().success());
        video
    };
    let videos = [
        video("first.mkv", &[(&first, "eng")]),
        video("none.mkv", &[]),
        video("second.mkv", &[(&japanese, "jpn"), (&second, "eng")]),
    ];

    let mut session = Session::new();
    session.path = Some(dir.join("project.dcproj"));
    session.project.settings.standard = disccraft_project::VideoStandard::Pal;
    let assets = videos.map(|path| {
        let params = json!({"path": path.to_string_lossy()});
        session.execute("asset.import", &params).unwrap()["asset"].clone()
    });
    let run = |session: &mut Session, id: &str, mut params: Value, timeline: u64| {
        params["timeline"] = json!(timeline);
        session.execute(id, &params).unwrap()
    };
    let params = json!({"asset": assets[0]});
    let timeline = session.execute("timeline.create", &params).unwrap()["timeline"]
        .as_u64()
        .unwrap();
    for asset in &assets[1..] {
        let params = json!({"asset": asset});
        run(&mut session, "timeline.appendVideo", params, timeline);
    }
    let seconds = |seconds: i64| seconds * 254_016_000_000;
    // Two seconds off the head of the third clip, before its subtitles are there.
    let trim = |session: &mut Session, by: i64| {
        let params = json!({"clip": 2, "edge": "in", "time": seconds(12 + by)});
        run(session, "timeline.trimVideo", params, timeline);
    };
    trim(&mut session, 2);
    let expect = |session: &mut Session, track: usize, want: &[(&str, i64)]| {
        let want: Vec<(String, i64)> = want.iter().map(|(a, b)| ((*a).to_owned(), *b)).collect();
        assert_eq!(shown_on(session, timeline, track), want, "track {track}");
    };
    expect(&mut session, 0, &[("One", 10), ("Two", 50)]);

    let take = |session: &mut Session| {
        let taken = run(
            session,
            "timeline.importSourceSubtitles",
            json!({}),
            timeline,
        );
        (
            taken["added"].clone(),
            taken["extended"].clone(),
            taken["skipped"].clone(),
        )
    };
    assert_eq!(take(&mut session), (json!(1), json!(1), json!(0)));
    let all = [("One", 10), ("Two", 50), ("Four", 130), ("Five", 150)];
    expect(&mut session, 0, &all);
    expect(&mut session, 1, &[("四", 130)]);
    let id = disccraft_project::TimelineId(timeline);
    let languages: Vec<String> = session
        .project
        .timeline(id)
        .unwrap()
        .subtitles
        .iter()
        .map(|track| track.language.clone())
        .collect();
    assert_eq!(languages, ["en", "ja"]);
    // One step back is as it was, and a saved project opens with them.
    run(&mut session, "edit.undo", json!({}), timeline);
    expect(&mut session, 0, &[("One", 10), ("Two", 50)]);
    assert_eq!(session.project.timeline(id).unwrap().subtitles.len(), 1);
    run(&mut session, "edit.redo", json!({}), timeline);
    expect(&mut session, 0, &all);
    let saved = serde_json::to_string(&session.project).unwrap();
    let opened: disccraft_project::Project = serde_json::from_str(&saved).unwrap();
    assert_eq!(opened, session.project);
    assert!(!disccraft_project::has_errors(&session.project.check()));

    // The head of the third clip back: the subtitle the trim had cut off with it.
    trim(&mut session, -2);
    let whole = [
        ("One", 10),
        ("Two", 50),
        ("Three", 120),
        ("Four", 150),
        ("Five", 170),
    ];
    expect(&mut session, 0, &whole);
    expect(&mut session, 1, &[("四", 150)]);
    // What is written out is what the timeline shows.
    let out = dir.join("out.srt");
    let asset = session.project.timeline(id).unwrap().subtitles[0].asset.0;
    let params = json!({"asset": asset, "track": 0, "path": out.to_string_lossy()});
    run(&mut session, "subtitle.exportSrt", params, timeline);
    let written = std::fs::read_to_string(&out).unwrap();
    assert!(
        written.contains("00:00:15,000 --> 00:00:15,800\r\nFour"),
        "{written}"
    );
    // The clip without subtitles taken off: the third's six seconds earlier.
    run(
        &mut session,
        "timeline.removeVideo",
        json!({"clip": 1, "ripple": true}),
        timeline,
    );
    expect(&mut session, 1, &[("四", 90)]);

    // Taken again with nothing new: the tracks stay as they are, from the same files.
    let files = std::fs::read_dir(dir.join("project.subtitles"))
        .unwrap()
        .count();
    let before = session.project.clone();
    assert_eq!(take(&mut session), (json!(0), json!(0), json!(0)));
    assert_eq!(session.project, before);
    let now = std::fs::read_dir(dir.join("project.subtitles"))
        .unwrap()
        .count();
    assert_eq!(now, files);
}

/// M6.834: an `.idx` with several languages becomes a track of each that has subtitles, in the language the file
/// gives it; only the first was taken. `stream` asks for one of them. One undo takes them all off.
#[test]
fn all_languages_of_a_vobsub_become_tracks() {
    let dir = disccraft_test_support::TempDir::new("vobsub-languages").unwrap();
    let idx = dir.path().join("film.idx");
    let colours = ["000000"; 16].join(", ");
    let shows = "timestamp: 00:00:01:000, filepos: 000000000\n";
    let text = format!(
        "# VobSub index file, v7\nsize: 720x480\npalette: {colours}\nid: en, index: 0\n{shows}\
         id: de, index: 1\nid: fr, index: 2\n{shows}id: --, index: 3\n{shows}"
    );
    std::fs::write(&idx, text).unwrap();
    std::fs::write(idx.with_extension("sub"), [0_u8; 2048]).unwrap();
    let mut session = Session::new();
    let asset = session
        .execute("asset.import", &json!({"path": idx.to_string_lossy()}))
        .unwrap()["asset"]
        .as_u64()
        .unwrap();
    let timeline = session.project.add_empty_timeline(None).unwrap();
    let tracks = |session: &Session| -> Vec<(u8, String)> {
        let timeline = &session.project.timelines[&timeline];
        let tracks = timeline.subtitles.iter();
        tracks
            .map(|track| (track.stream, track.language.clone()))
            .collect()
    };
    let add = json!({"timeline": timeline.0, "asset": asset, "language": "ja"});
    let added = session.execute("timeline.addSubtitleTrack", &add).unwrap();
    assert_eq!(added, json!({"track": 0, "tracks": 3}));
    let all = [(0, "en"), (2, "fr"), (3, "ja")].map(|(stream, name)| (stream, name.to_owned()));
    assert_eq!(tracks(&session), all);
    session.execute("edit.undo", &json!({})).unwrap();
    assert!(tracks(&session).is_empty());

    let one = json!({"timeline": timeline.0, "asset": asset, "stream": 2});
    let added = session.execute("timeline.addSubtitleTrack", &one).unwrap();
    assert_eq!(added, json!({"track": 0, "tracks": 1}));
    assert_eq!(tracks(&session), [(2, "fr".to_owned())]);
    let missing = json!({"timeline": timeline.0, "asset": asset, "stream": 1});
    assert!(
        session
            .execute("timeline.addSubtitleTrack", &missing)
            .is_err()
    );
    // The track's stream is kept in the project file, and the first is written as before.
    let saved = serde_json::to_value(&session.project).unwrap();
    let track = &saved["timelines"][timeline.0.to_string()]["subtitles"][0];
    assert_eq!(track["stream"], 2);
}

/// M6.1041: the subtitle tracks of a video that its timeline does not get are named, with why: one of a kind that is not
/// read, an empty one, and those past a disc's 32 (the empty one takes no place among them). Nothing was said.
#[test]
fn subtitle_tracks_left_out_are_named() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("subtitles-left-out").unwrap();
    std::fs::write(dir.join("text.srt"), JAPANESE).unwrap();
    std::fs::write(
        dir.join("none.srt"),
        "1\n00:00:09,000 --> 00:00:09,500\nLate\n",
    )
    .unwrap();
    let video = dir.join("video.mkv");
    let mut command = Command::new(&ffmpeg);
    command.args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i"]);
    command.arg("testsrc2=size=160x120:rate=25:duration=4");
    command.arg("-i").arg(dir.join("text.srt"));
    command.arg("-i").arg(dir.join("none.srt"));
    command.args(["-map", "0:v", "-map", "1", "-map", "2"]);
    for _ in 0..33 {
        command.args(["-map", "1"]);
    }
    let made = command
        .args(["-t", "4", "-c:v", "mpeg4", "-c:s", "srt"])
        .args(["-metadata:s:s:0", "language=fra"])
        .args(["-metadata:s:s:1", "language=deu"])
        .arg(&video)
        .status();
    assert!(made.unwrap().success());
    // The first track's codec by a name nobody knows.
    let mut bytes = std::fs::read(&video).unwrap();
    let (known, unknown) = (b"S_TEXT/UTF8", b"S_TEXT/XTF8");
    let at = bytes
        .windows(known.len())
        .position(|window| window == known)
        .unwrap();
    bytes[at..at + known.len()].copy_from_slice(unknown);
    std::fs::write(&video, bytes).unwrap();

    let left_out = |answer: &Value| -> Vec<(String, String, String)> {
        let tracks = answer["subtitlesLeftOut"].as_array();
        let text = |value: &Value| value.as_str().unwrap_or("-").to_owned();
        tracks
            .unwrap()
            .iter()
            .map(|track| {
                let [format, language, why] = ["format", "language", "why"].map(|key| &track[key]);
                (text(format), text(language), text(why))
            })
            .collect()
    };
    let expected = [
        ("XTF8", "fr", "format"),
        ("text", "de", "nothing"),
        ("text", "-", "full"),
    ]
    .map(|(format, language, why)| (format.to_owned(), language.to_owned(), why.to_owned()));
    let mut session = Session::new();
    session.path = Some(dir.join("project.dcproj"));
    let answer = session
        .execute("timeline.import", &json!({ "paths": [video] }))
        .unwrap();
    assert_eq!(left_out(&answer), expected);
    let timeline = answer["timelines"][0].as_u64().unwrap();
    let tracks = |session: &Session| {
        let timeline = disccraft_project::TimelineId(timeline);
        session.project.timeline(timeline).unwrap().subtitles.len()
    };
    assert_eq!(tracks(&session), 32);
    // Taken again: the same ones are missing.
    let again = session
        .execute(
            "timeline.importSourceSubtitles",
            &json!({ "timeline": timeline }),
        )
        .unwrap();
    assert_eq!(left_out(&again), expected, "{again}");
    assert_eq!(tracks(&session), 32);
}
