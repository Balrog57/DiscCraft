//! M6.827: a project from before the last pictures of an MP4 that holds them back were counted opens with everything
//! where it was: a clip of such a file that another clip is behind gets the out point it had, and so does its sound.
//! The last clip plays to the last picture of its file. A project saved since is opened as it is. ffmpeg makes the
//! file; skipped without it.
//!
//! M6.859: in a project from before AVI files ended with their picture and not with their sound, what is behind a clip of
//! such a file moves up to the picture's end.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use disccraft_engine::Session;
use disccraft_project::{ClipTrim, TimelineId};
use disccraft_test_support::{TempDir, ffmpeg};
use serde_json::{Value, json};
use std::process::Command;

fn run(session: &mut Session, command: &str, params: &Value) -> Value {
    session.execute(command, params).unwrap()
}

#[test]
fn what_is_behind_a_clip_stays_where_it_was() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("old-lengths").unwrap();
    let video = dir.path().join("held_back.mp4");
    // 42 pictures, shown two frames behind the sound.
    let made = Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=320x180:rate=30000/1001")
        .args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=1.6",
        ])
        .args(["-frames:v", "42", "-c:v", "libx264", "-pix_fmt", "yuv420p"])
        .args(["-bf", "2", "-c:a", "aac", "-use_editlist", "0"])
        .arg(&video)
        .status()
        .unwrap();
    assert!(made.success());

    let mut session = Session::new();
    let path = json!({"path": video.to_string_lossy()});
    let asset = run(&mut session, "asset.import", &path)["asset"].clone();
    let timeline =
        run(&mut session, "timeline.create", &json!({"asset": asset}))["timeline"].clone();
    for _ in 0..2 {
        let append = json!({"timeline": timeline, "asset": asset});
        let _ = run(&mut session, "timeline.appendVideo", &append);
    }
    let clips = |session: &mut Session| {
        run(session, "timeline.clips", &json!({"timeline": timeline}))["clips"].clone()
    };
    let frame = session.project.settings.frame_rate().tick_of(1).0;
    let starts = |clips: &Value| -> Vec<i64> {
        clips
            .as_array()
            .unwrap()
            .iter()
            .map(|clip| clip["start"].as_i64().unwrap() / frame)
            .collect()
    };
    assert_eq!(starts(&clips(&mut session)), [0, 44, 88]);
    let project = dir.path().join("now.dcproj");
    let _ = run(
        &mut session,
        "file.save",
        &json!({"path": project.to_string_lossy()}),
    );
    let mut now = Session::open(&project).unwrap();
    assert_eq!(starts(&clips(&mut now)), [0, 44, 88]);
    assert_eq!(now.project.timelines, session.project.timelines);

    // The same project as it was made before: its clips 42 frames apart, and no word of how they are counted.
    let id = TimelineId(timeline.as_u64().unwrap());
    {
        let old = now.project.timeline_mut(id).unwrap();
        let mut chapters = old.chapters.clone();
        for (chapter, at) in chapters.iter_mut().zip([0, 42, 84]) {
            chapter.time.0 = at * frame;
        }
        old.chapters = chapters;
        for (index, clip) in old.audio[0].more.iter_mut().enumerate() {
            clip.start = 42 * (u32::try_from(index).unwrap() + 1);
            clip.trim_end = None;
        }
        old.audio[0].trim_end = None;
        assert!(old.video_trims.is_empty());
    }
    now.project.counts_last_pictures = false;
    let project = dir.path().join("old.dcproj");
    disccraft_project::save(&now.project, &project).unwrap();
    assert!(
        !std::fs::read_to_string(&project)
            .unwrap()
            .contains("countsLastPictures")
    );
    let mut old = Session::open(&project).unwrap();
    assert!(old.project.counts_last_pictures);
    assert_eq!(starts(&clips(&mut old)), [0, 42, 84]);
    let found = old.project.timeline(id).unwrap();
    let kept = ClipTrim {
        start: 0,
        end: Some(42),
    };
    assert_eq!(found.video_trims, [kept, kept]);
    assert_eq!(found.chapters, now.project.timeline(id).unwrap().chapters);
    let sound: Vec<(u32, Option<u32>)> = found.audio[0]
        .clips()
        .iter()
        .map(|(_, clip)| (clip.start, clip.trim_end))
        .collect();
    assert_eq!(sound, [(0, Some(42)), (42, Some(42)), (84, None)]);
    // The last clip has its last pictures.
    let last = clips(&mut old)[2]["duration"].as_i64().unwrap();
    assert_eq!(last / frame, 44);
}

/// An AVI whose sound runs on for two seconds after its 120 pictures, three times on a timeline.
#[test]
fn what_is_behind_an_avi_moves_up_to_its_picture_s_end() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("old-lengths-avi").unwrap();
    let video = dir.path().join("long_sound.avi");
    let made = Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=320x180:rate=30000/1001:duration=4.004")
        .args(["-f", "lavfi", "-i"])
        .arg("sine=frequency=440:sample_rate=48000:duration=6.006")
        .args(["-c:v", "mjpeg", "-pix_fmt", "yuvj420p", "-c:a"])
        .arg("pcm_s16le")
        .arg(&video)
        .status()
        .unwrap();
    assert!(made.success());

    let mut session = Session::new();
    let path = json!({"path": video.to_string_lossy()});
    let asset = run(&mut session, "asset.import", &path)["asset"].clone();
    let timeline =
        run(&mut session, "timeline.create", &json!({"asset": asset}))["timeline"].clone();
    for _ in 0..2 {
        let append = json!({"timeline": timeline, "asset": asset});
        let _ = run(&mut session, "timeline.appendVideo", &append);
    }
    let id = TimelineId(timeline.as_u64().unwrap());
    let frame = session.project.settings.frame_rate().tick_of(1).0;
    // The chapters, and where each clip of the sound starts and ends (frames of the timeline).
    let places = |project: &disccraft_project::Project| {
        let found = project.timeline(id).unwrap();
        let chapters: Vec<i64> = found.chapters.iter().map(|at| at.time.0 / frame).collect();
        let sound: Vec<(u32, Option<u32>)> = found.audio[0]
            .clips()
            .iter()
            .map(|(_, clip)| (clip.start, clip.trim_end.map(|end| clip.start + end)))
            .collect();
        (chapters, sound)
    };
    let (chapters, sound) = places(&session.project);
    assert_eq!(chapters, [0, 120, 240]);
    assert_eq!(sound, [(0, None), (120, None), (240, None)]);

    // The same project as it was made before: its clips 180 frames long, a chapter in the held picture of the second.
    let mut before = session.project.clone();
    {
        let old = before.timeline_mut(id).unwrap();
        let mut held = old.chapters[1].clone();
        for (chapter, at) in old.chapters.iter_mut().zip([0, 180, 360]) {
            chapter.time.0 = at * frame;
        }
        held.time.0 = 330 * frame;
        old.chapters.insert(2, held);
        for (index, clip) in old.audio[0].more.iter_mut().enumerate() {
            clip.start = 180 * (u32::try_from(index).unwrap() + 1);
        }
    }
    before.ends_with_pictures = false;
    let project = dir.path().join("old.dcproj");
    disccraft_project::save(&before, &project).unwrap();
    let old = Session::open(&project).unwrap();
    assert!(old.project.ends_with_pictures);
    let (chapters, sound) = places(&old.project);
    assert_eq!(chapters, [0, 120, 240]);
    assert_eq!(
        sound,
        [(0, Some(120)), (120, Some(240)), (240, Some(360))],
        "the sound goes with its clips"
    );
    // Saved since, it is opened as it is.
    let project = dir.path().join("new.dcproj");
    disccraft_project::save(&old.project, &project).unwrap();
    let again = Session::open(&project).unwrap();
    assert_eq!(again.project.timelines, old.project.timelines);
}

/// M6.1082: a recording of 60 pictures three times, joined by copying as one that was paused for two seconds between them,
/// whose MPEG-2 goes on a DVD as it is.
#[test]
fn what_is_behind_a_paused_recording_moves_along() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("old-lengths-paused").unwrap();
    let run_ffmpeg = |args: &str, inputs: &[&str], out: &str| {
        let made = Command::new(&ffmpeg)
            .current_dir(dir.path())
            .args(["-v", "fatal", "-y"])
            .args(inputs)
            .args(args.split_whitespace())
            .arg(out)
            .status()
            .unwrap();
        assert!(made.success());
    };
    let picture = "testsrc2=size=720x480:rate=30000/1001:duration=2";
    let sound = "sine=sample_rate=48000:duration=2.002";
    let inputs = ["-f", "lavfi", "-i", picture, "-f", "lavfi", "-i", sound];
    let coded = "-c:v mpeg2video -pix_fmt yuv420p -aspect 4:3 -b:v 4M -maxrate 8M -bufsize 1835k -g 15 -bf 2 -c:a ac3 -f dvd";
    run_ffmpeg(coded, &inputs, "one.mpg");
    std::fs::write(
        dir.path().join("list.txt"),
        "file 'one.mpg'\nduration 4.004\n".repeat(3),
    )
    .unwrap();
    let inputs = ["-f", "concat", "-safe", "0", "-i", "list.txt"];
    run_ffmpeg("-map 0:v -map 0:a -c copy -f dvd", &inputs, "paused.mpg");
    let video = dir.path().join("paused.mpg");

    // It is as long as the recording took, as the monitor has it: 180 pictures, and twice 60 without one.
    let mut session = Session::new();
    let path = json!({"path": video.to_string_lossy()});
    let asset = run(&mut session, "asset.import", &path)["asset"].clone();
    let timeline =
        run(&mut session, "timeline.create", &json!({"asset": asset}))["timeline"].clone();
    let frame = session.project.settings.frame_rate().tick_of(1).0;
    let clips = run(
        &mut session,
        "timeline.clips",
        &json!({"timeline": timeline}),
    );
    assert_eq!(clips["duration"].as_i64().unwrap() / frame, 300);
    let seconds = disccraft_transcode::probe_seconds(&video).unwrap();
    let apart = seconds * 30_000.0 / 1001.0 - 300.0;
    assert!(apart.abs() < 1.0, "{seconds}");
    // A chapter goes to the group it is in, where that is shown: 12 pictures into the third part, whose first is at 240.
    let chapter = json!({"timeline": timeline, "time": 252 * frame});
    let chapter = run(&mut session, "timeline.addChapter", &chapter);
    let at = chapter["time"].as_i64().unwrap() / frame;
    assert!((240..=252).contains(&at), "{at}");

    // Twice on a timeline, in a project made when it was as long as its 180 pictures.
    let append = json!({"timeline": timeline, "asset": asset});
    let _ = run(&mut session, "timeline.appendVideo", &append);
    let id = TimelineId(timeline.as_u64().unwrap());
    let places = |project: &disccraft_project::Project| {
        let found = project.timeline(id).unwrap();
        let chapters: Vec<i64> = found.chapters.iter().map(|at| at.time.0 / frame).collect();
        let sound: Vec<u32> = found.audio[0]
            .clips()
            .iter()
            .map(|(_, clip)| clip.start)
            .collect();
        (chapters, sound)
    };
    let mut now = places(&session.project);
    assert_eq!(now, (vec![0, at, 300], vec![0, 300]));
    let mut before = session.project.clone();
    {
        let old = before.timeline_mut(id).unwrap();
        let mut later = old.chapters[2].clone();
        for (chapter, at) in old.chapters.iter_mut().zip([0, 100, 180]) {
            chapter.time.0 = at * frame;
        }
        later.time.0 = 200 * frame;
        old.chapters.push(later);
        old.audio[0].more[0].start = 180;
    }
    before.ends_with_pictures = false;
    let project = dir.path().join("old.dcproj");
    disccraft_project::save(&before, &project).unwrap();
    let old = Session::open(&project).unwrap();
    // (What is on the first clip stays where the monitor showed it.)
    now.0 = vec![0, 100, 300, 320];
    assert_eq!(places(&old.project), now);
}
