//! M6.418 check: a video file with several sound streams (an MKV with two languages) gives a timeline made of it an
//! audio track for each stream, a track's stream can be changed to another the file has and not to one it lacks,
//! and `asset.probe` counts them. The file is made with ffmpeg; without it the test is skipped.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_engine::Session;
use disccraft_test_support::ffmpeg;
use serde_json::json;
use std::process::Command;

#[test]
fn each_sound_stream_of_a_file_becomes_a_track() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("disccraft-sound-streams-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let video = dir.join("two_languages.mkv");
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
        .args(["-f", "lavfi", "-i", "sine=frequency=880:sample_rate=48000"])
        .args(["-map", "0:v", "-map", "1:a", "-map", "2:a", "-t", "2"])
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"])
        .args([
            "-metadata:s:a:0",
            "language=jpn",
            "-metadata:s:a:1",
            "language=eng",
        ])
        .arg(&video)
        .status()
        .unwrap();
    assert!(made.success());

    let mut session = Session::new();
    let asset = session
        .execute("asset.import", &json!({"path": video.to_string_lossy()}))
        .unwrap()["asset"]
        .as_u64()
        .unwrap();
    let probe = session
        .execute("asset.probe", &json!({"asset": asset}))
        .unwrap();
    assert_eq!(probe["audioStreams"], 2, "{probe}");
    // M6.421: the languages the file names for its streams.
    assert_eq!(probe["audioLanguages"], json!(["ja", "en"]), "{probe}");
    let timeline = session
        .execute("timeline.create", &json!({"asset": asset}))
        .unwrap()["timeline"]
        .as_u64()
        .unwrap();
    let tracks = &session
        .project
        .timeline(disccraft_project::TimelineId(timeline))
        .unwrap()
        .audio;
    let streams: Vec<u32> = tracks.iter().map(|track| track.stream).collect();
    assert_eq!(streams, [0, 1], "a track for each stream");
    let languages: Vec<&str> = tracks.iter().map(|track| track.language.as_str()).collect();
    assert_eq!(
        languages,
        ["ja", "en"],
        "each track in its stream's language"
    );

    // The first track can play the second stream; there is no third.
    session
        .execute(
            "timeline.setAudioStream",
            &json!({"timeline": timeline, "track": 0, "stream": 1}),
        )
        .unwrap();
    let error = session
        .execute(
            "timeline.setAudioStream",
            &json!({"timeline": timeline, "track": 0, "stream": 2}),
        )
        .unwrap_err();
    assert!(error.contains("no stream 2"), "{error}");
    let added = session
        .execute(
            "timeline.addAudioTrack",
            &json!({"timeline": timeline, "asset": asset, "stream": 1}),
        )
        .unwrap()["track"]
        .as_u64()
        .unwrap();
    let tracks = &session
        .project
        .timeline(disccraft_project::TimelineId(timeline))
        .unwrap()
        .audio;
    assert_eq!(tracks[0].stream, 1);
    assert_eq!(tracks[added as usize].stream, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// M6.1075: of a MOV whose stereo sound is two mono tracks, a timeline has one track, not one for each side; the file's
/// streams keep their numbers.
#[test]
fn two_mono_tracks_of_a_mov_become_one_audio_track() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("mono-tracks").unwrap();
    for (coding, streams) in [("pcm_s16le", vec![0]), ("aac", vec![0, 1])] {
        let path = dir.join(format!("{coding}.mov"));
        let made = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("testsrc2=size=320x240:rate=30000/1001:duration=1")
            .args(["-f", "lavfi", "-i", "sine=440:r=48000:d=1"])
            .args(["-f", "lavfi", "-i", "sine=880:r=48000:d=1"])
            .args(["-map", "0:v", "-map", "1:a", "-map", "2:a"])
            .args(["-c:v", "mpeg4", "-c:a", coding])
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success(), "{coding}");
        let mut session = Session::new();
        let import = json!({"path": path.to_string_lossy()});
        let asset = session.execute("asset.import", &import).unwrap()["asset"].clone();
        let asset = json!({"asset": asset});
        let probe = session.execute("asset.probe", &asset).unwrap();
        assert_eq!(probe["audioStreams"], 2, "{coding}");
        let made = session.execute("timeline.create", &asset).unwrap();
        let timeline = disccraft_project::TimelineId(made["timeline"].as_u64().unwrap());
        let tracks = &session.project.timeline(timeline).unwrap().audio;
        let found: Vec<u32> = tracks.iter().map(|track| track.stream).collect();
        assert_eq!(found, streams, "{coding}");
    }
}

/// M6.1076: `asset.probe` counts the sounds of a sound file too: those of a container, and one of any other.
#[test]
fn the_streams_of_a_sound_file_are_counted() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("sound-file-streams").unwrap();
    let mut session = Session::new();
    for (name, coding, count) in [
        (
            "two.mka",
            &["-map", "0:a", "-map", "1:a", "-c:a", "flac"][..],
            2,
        ),
        ("one.mka", &["-map", "0:a", "-c:a", "flac"], 1),
        ("one.wav", &["-map", "0:a"], 1),
    ] {
        let path = dir.join(name);
        let made = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .args(["sine=440:r=48000:d=1", "-f", "lavfi", "-i"])
            .arg("sine=880:r=48000:d=1")
            .args(coding)
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success(), "{name}");
        let import = json!({"path": path.to_string_lossy()});
        let asset = session.execute("asset.import", &import).unwrap()["asset"].clone();
        let probe = session.execute("asset.probe", &json!({"asset": asset}));
        assert_eq!(probe.unwrap()["audioStreams"], count, "{name}");
    }
}

/// M6.421: an MP4's sound tracks name their languages (`mdhd`) too; a file that names none (a Matroska file's default
/// English on every stream) gives the tracks none, so they take the disc's own.
#[test]
fn a_files_stream_languages_become_its_tracks_languages() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir =
        std::env::temp_dir().join(format!("disccraft-stream-languages-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let make = |name: &str, tags: &[&str]| {
        let path = dir.join(name);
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
            .args(["-f", "lavfi", "-i", "sine=frequency=880:sample_rate=48000"])
            .args(["-map", "0:v", "-map", "1:a", "-map", "2:a", "-t", "1"])
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"])
            .args(tags)
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success());
        path
    };
    let languages_of = |path: &std::path::Path| -> Vec<String> {
        let mut session = Session::new();
        let asset = session
            .execute("asset.import", &json!({"path": path.to_string_lossy()}))
            .unwrap()["asset"]
            .as_u64()
            .unwrap();
        let timeline = session
            .execute("timeline.create", &json!({"asset": asset}))
            .unwrap()["timeline"]
            .as_u64()
            .unwrap();
        session
            .project
            .timeline(disccraft_project::TimelineId(timeline))
            .unwrap()
            .audio
            .iter()
            .map(|track| track.language.clone())
            .collect()
    };
    let mp4 = make(
        "two_languages.mp4",
        &[
            "-metadata:s:a:0",
            "language=fra",
            "-metadata:s:a:1",
            "language=tha",
        ],
    );
    assert_eq!(languages_of(&mp4), ["fr", "th"]);
    // M6.423: a transport stream's PMT names them too.
    let ts = make(
        "two_languages.ts",
        &[
            "-metadata:s:a:0",
            "language=spa",
            "-metadata:s:a:1",
            "language=kor",
        ],
    );
    assert_eq!(languages_of(&ts), ["es", "ko"]);
    let untagged = make("untagged.mkv", &[]);
    assert_eq!(
        languages_of(&untagged),
        ["", ""],
        "no language named: the disc's own"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// M6.962: sound DiscCraft has no decoder for stopped the build at the very end. It is refused where it is chosen, with
/// what it is; a timeline made from a video takes the streams that decode and says what it left out, and so does Project
/// Check. DTS is an audio track, as it was, and never beside other sound on one.
#[test]
fn sound_that_cannot_be_decoded_is_refused_when_it_is_chosen() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("sound-refused").unwrap();
    let make = |name: &str, arguments: &[&str]| {
        let path = dir.join(name);
        let made = Command::new(&ffmpeg)
            .args(["-v", "error", "-nostdin", "-y", "-f", "lavfi"])
            .args(["-i", "testsrc2=size=320x240:rate=30000/1001:duration=2"])
            .args(["-f", "lavfi", "-i", "sine=440:sample_rate=48000:duration=2"])
            .args(arguments)
            .args(["-ac", "2", "-strict", "-2"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success(), "{name}");
        path.to_string_lossy().into_owned()
    };
    let streams = "-map 0:v -map 1:a -map 1:a -c:v mpeg2video -c:a:0 truehd -c:a:1 ac3";
    let video = make("a.mkv", &streams.split(' ').collect::<Vec<_>>());
    let other = make("b.mkv", &streams.split(' ').collect::<Vec<_>>());
    let dts = make("a.dts", &["-map", "1:a", "-c:a", "dca"]);
    let wav = make("a.wav", &["-map", "1:a"]);
    let true_hd = make("a.thd", &["-map", "1:a", "-c:a", "truehd"]);

    let mut session = Session::new();
    let error = session
        .execute("asset.import", &json!({ "path": true_hd }))
        .unwrap_err();
    assert!(error.contains("Dolby TrueHD"), "{error}");
    let mut import = |path: &str| {
        let answer = session.execute("asset.import", &json!({ "path": path }));
        answer.unwrap()["asset"].as_u64().unwrap()
    };
    let (video, other) = (import(&video), import(&other));
    let (dts, wav) = (import(&dts), import(&wav));

    let answer = session
        .execute("timeline.create", &json!({ "asset": video }))
        .unwrap();
    assert_eq!(answer["soundLeftOut"], json!(["Dolby TrueHD"]), "{answer}");
    let timeline = answer["timeline"].as_u64().unwrap();
    let tracks = |session: &Session| -> Vec<u32> {
        let id = disccraft_project::TimelineId(timeline);
        let timeline = session.project.timeline(id).unwrap();
        timeline.audio.iter().map(|track| track.stream).collect()
    };
    assert_eq!(tracks(&session), [1], "the stream that decodes");
    let check = session.execute("project.check", &json!({})).unwrap();
    let said = |code: &str| {
        let problems = check["problems"].as_array().unwrap();
        problems.iter().any(|problem| problem["code"] == code)
    };
    assert!(said("soundLeftOut") && !said("undecodedSound"), "{check}");
    // A second video's sound goes behind it on that track.
    let answer = session
        .execute(
            "timeline.appendVideo",
            &json!({ "timeline": timeline, "asset": other }),
        )
        .unwrap();
    assert_eq!(answer["soundLeftOut"], json!(["Dolby TrueHD"]), "{answer}");
    assert_eq!(answer["audioTrack"], 0, "{answer}");
    // On a track of the stream that does not decode, as earlier versions made, nothing goes.
    let id = disccraft_project::TimelineId(timeline);
    let mut earlier = session.project.clone();
    earlier.timeline_mut(id).unwrap().audio[0].stream = 0;
    let mut earlier = Session::of(earlier, None);
    let answer = earlier
        .execute(
            "timeline.appendVideo",
            &json!({ "timeline": timeline, "asset": other }),
        )
        .unwrap();
    assert!(answer["audioTrack"].is_null(), "{answer}");

    let menu = session.execute("menu.create", &json!({})).unwrap()["menu"].clone();
    let slideshow = session.execute("slideshow.create", &json!({})).unwrap()["slideshow"].clone();
    let whole = session
        .execute(
            "timeline.addAudioTrack",
            &json!({ "timeline": timeline, "asset": dts }),
        )
        .unwrap()["track"]
        .clone();
    let pcm = session
        .execute(
            "timeline.addAudioTrack",
            &json!({ "timeline": timeline, "asset": wav }),
        )
        .unwrap()["track"]
        .clone();
    let before = tracks(&session);
    for (command, params) in [
        ("menu.setAudio", json!({ "menu": menu, "asset": dts })),
        (
            "slideshow.setAudio",
            json!({ "slideshow": slideshow, "asset": dts }),
        ),
        (
            "slideshow.addAudioClip",
            json!({ "slideshow": slideshow, "asset": dts }),
        ),
        (
            "timeline.setAudioStream",
            json!({ "timeline": timeline, "track": 0, "stream": 0 }),
        ),
        (
            "timeline.addAudioTrack",
            json!({ "timeline": timeline, "asset": video, "stream": 0 }),
        ),
        (
            "timeline.addAudioClip",
            json!({ "timeline": timeline, "track": pcm, "asset": dts }),
        ),
        (
            "timeline.addAudioClip",
            json!({ "timeline": timeline, "track": whole, "asset": wav }),
        ),
    ] {
        let error = session.execute(command, &params).unwrap_err();
        let known = disccraft_engine::undecoded_message(&error);
        let named = error.contains("DTS") || error.contains("Dolby TrueHD");
        assert!(known.is_some() && named, "{command}: {error}");
    }
    assert_eq!(tracks(&session), before);
}

/// M6.1040: the DTS of a video gets its audio track like any other sound of it (it was left out), can be moved, trimmed
/// and followed by DTS of the same form, and is never on one track with other sound. What goes on the disc without being
/// heard before, and what could not be joined, is said.
#[test]
fn the_dts_of_a_video_gets_its_track() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("sound-dts-inside").unwrap();
    let mut session = Session::new();
    let mut import = |name: &str, sounds: &[&str]| {
        let path = dir.join(name);
        let mut command = Command::new(&ffmpeg);
        command
            .args(["-v", "error", "-nostdin", "-y", "-f", "lavfi"])
            .args(["-i", "testsrc2=size=320x240:rate=30000/1001:duration=2"])
            .args(["-f", "lavfi", "-i", "sine=440:sample_rate=48000:duration=2"])
            .args([
                "-map",
                "0:v",
                "-c:v",
                "mpeg2video",
                "-ac",
                "2",
                "-strict",
                "-2",
            ]);
        for (number, sound) in sounds.iter().enumerate() {
            command.args(["-map", "1:a", &format!("-c:a:{number}"), sound]);
        }
        assert!(command.arg(&path).status().unwrap().success(), "{name}");
        let params = json!({ "path": path.to_string_lossy() });
        session.execute("asset.import", &params).unwrap()["asset"]
            .as_u64()
            .unwrap()
    };
    let both = import("a.mkv", &["dca", "ac3"]);
    let same = import("b.mkv", &["dca", "ac3"]);
    let recorded = import("c.ts", &["ac3", "dca"]);
    let plain = import("d.mp4", &["ac3"]);
    let dts_only = import("e.mp4", &["dca"]);
    let run = |session: &mut Session, command: &str, params: serde_json::Value| {
        let answer = session.execute(command, &params);
        answer.unwrap_or_else(|error| panic!("{command}: {error}"))
    };

    let answer = run(&mut session, "timeline.create", json!({ "asset": both }));
    assert_eq!(answer["soundAsItIs"], json!(["DTS"]), "{answer}");
    assert!(answer["soundLeftOut"].is_null(), "{answer}");
    let timeline = answer["timeline"].as_u64().unwrap();
    let tracks = |session: &Session, timeline: u64| -> Vec<(u32, usize)> {
        let id = disccraft_project::TimelineId(timeline);
        let tracks = session.project.timeline(id).unwrap().audio.iter();
        tracks
            .map(|track| (track.stream, track.clips().len()))
            .collect()
    };
    assert_eq!(tracks(&session, timeline), [(0, 1), (1, 1)]);
    // The sound of a second clip goes on behind it.
    let append = json!({ "timeline": timeline, "asset": same });
    let answer = run(&mut session, "timeline.appendVideo", append);
    assert_eq!(answer["audioTrack"], 0, "{answer}");
    assert_eq!(answer["soundAsItIs"], json!(["DTS"]), "{answer}");
    assert_eq!(tracks(&session, timeline), [(0, 2), (1, 2)]);
    let check = run(&mut session, "project.check", json!({}));
    let problems = check["problems"].as_array().unwrap();
    let of_sound = |code: &str| ["soundLeftOut", "undecodedSound", "partOfDts"].contains(&code);
    let of_sound = problems
        .iter()
        .find(|problem| of_sound(problem["code"].as_str().unwrap()));
    assert!(of_sound.is_none(), "{check}");

    // A transport stream's comes behind the sound that was listed before.
    let answer = run(
        &mut session,
        "timeline.create",
        json!({ "asset": recorded }),
    );
    let of_recorded = answer["timeline"].as_u64().unwrap();
    assert_eq!(tracks(&session, of_recorded), [(0, 1), (1, 1)]);
    assert_eq!(answer["soundAsItIs"], json!(["DTS"]), "{answer}");

    // A clip with other sound cannot go on: it is said, and the picture has joined.
    let answer = run(
        &mut session,
        "timeline.create",
        json!({ "asset": dts_only }),
    );
    let alone = answer["timeline"].as_u64().unwrap();
    let append = json!({ "timeline": alone, "asset": plain });
    let answer = run(&mut session, "timeline.appendVideo", append);
    assert!(answer["audioTrack"].is_null(), "{answer}");
    assert_eq!(answer["soundNotJoined"], true, "{answer}");
    assert_eq!(tracks(&session, alone), [(0, 1)]);

    // Moved and trimmed; another file's sound is refused beside it, its own kind is not.
    let at = |track: usize, more: serde_json::Value| {
        let mut params = json!({ "timeline": of_recorded, "track": track });
        for (name, value) in more.as_object().unwrap() {
            params[name] = value.clone();
        }
        params
    };
    let trimmed = at(1, json!({ "edge": "out", "timecode": "00:00:01;00" }));
    let _ = run(&mut session, "timeline.trimAudio", trimmed);
    let moved = at(1, json!({ "timecode": "00:00:00;15" }));
    let _ = run(&mut session, "timeline.moveAudio", moved);
    let beside = at(1, json!({ "asset": plain, "timecode": "00:00:01;20" }));
    let error = session
        .execute("timeline.addAudioClip", &beside)
        .unwrap_err();
    let known = disccraft_engine::undecoded_message(&error);
    let mixed = |known| {
        matches!(
            known,
            Some(disccraft_engine::UndecodedMessage::Mixed { .. })
        )
    };
    assert!(mixed(known), "{error}");
    let stream = session.execute("timeline.setAudioStream", &at(1, json!({ "stream": 0 })));
    assert!(stream.is_ok(), "{stream:?}");
}

/// M6.1043: every sound track goes on when a video is joined behind another: only the first did, and the second language
/// was silent from the join on. A file with fewer streams plays its first on the others; one with more gets its track.
#[test]
fn every_sound_of_a_joined_video_goes_on() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("sound-joined").unwrap();
    let make = |name: &str, sounds: usize| {
        let path = dir.join(name);
        let mut command = Command::new(&ffmpeg);
        command.args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i"]);
        command.args(["testsrc2=size=320x240:rate=30000/1001:duration=1"]);
        command.args(["-f", "lavfi", "-i", "sine=440:sample_rate=48000:duration=1"]);
        command.args(["-map", "0:v", "-c:v", "mpeg2video", "-c:a", "ac3"]);
        for number in 0..sounds {
            let language = ["jpn", "eng", "fra"][number];
            command.args(["-map", "1:a", &format!("-metadata:s:a:{number}")]);
            command.arg(format!("language={language}"));
        }
        assert!(command.arg(&path).status().unwrap().success(), "{name}");
        path
    };
    let files = [
        make("none.mkv", 0),
        make("one.mkv", 1),
        make("two.mkv", 2),
        make("three.mkv", 3),
    ];
    // The files joined, by how many sound streams they have; then each track: its stream, its language, its clips' files.
    type Track<'a> = (u32, &'a str, &'a [usize]);
    let cases: [(&[usize], &[Track<'_>]); 6] = [
        (&[2, 2], &[(0, "ja", &[2, 2]), (1, "en", &[2, 2])]),
        (&[2, 1], &[(0, "ja", &[2, 1]), (1, "en", &[2, 1])]),
        (&[1, 2], &[(0, "ja", &[1, 2]), (1, "en", &[1, 2])]),
        (&[0, 2], &[(0, "ja", &[2]), (1, "en", &[2])]),
        (&[2, 0, 2], &[(0, "ja", &[2, 2]), (1, "en", &[2, 2])]),
        (
            &[2, 3],
            &[(0, "ja", &[2, 3]), (1, "en", &[2, 3]), (2, "fr", &[2, 3])],
        ),
    ];
    for (joined, expected) in cases {
        let mut session = Session::new();
        let mut timeline = None;
        let mut asset_of = std::collections::BTreeMap::new();
        for number in joined {
            let params = json!({ "path": files[*number].to_string_lossy() });
            let asset = session.execute("asset.import", &params).unwrap()["asset"].clone();
            let _ = asset_of.insert(asset.as_u64().unwrap(), *number);
            let (command, params) = match &timeline {
                None => ("timeline.create", json!({ "asset": asset })),
                Some(timeline) => (
                    "timeline.appendVideo",
                    json!({ "timeline": timeline, "asset": asset }),
                ),
            };
            let answer = session.execute(command, &params).unwrap();
            let _ = timeline.get_or_insert_with(|| answer["timeline"].clone());
        }
        let id = disccraft_project::TimelineId(timeline.unwrap().as_u64().unwrap());
        let made = session.project.timeline(id).unwrap();
        let tracks: Vec<(u32, &str, Vec<usize>)> = made
            .audio
            .iter()
            .map(|track| {
                let clips = track.clips().into_iter();
                let files = clips.map(|(_, clip)| asset_of[&clip.asset.0]);
                (track.stream, track.language.as_str(), files.collect())
            })
            .collect();
        let expected: Vec<(u32, &str, Vec<usize>)> = expected
            .iter()
            .map(|(stream, language, files)| (*stream, *language, files.to_vec()))
            .collect();
        assert_eq!(tracks, expected, "{joined:?}");
    }
}

/// M6.1044: a file of sound alone in a container made for video (an "audio only" download in a `.webm`) is a sound file:
/// it was a video that no title could be made of, and whose sound nothing took.
#[test]
fn sound_alone_in_a_videos_container_is_a_sound_file() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("sound-alone-file").unwrap();
    let make = |name: &str, has_video: bool, has_sound: bool| {
        let path = dir.join(name);
        let mut command = Command::new(&ffmpeg);
        command.args(["-v", "error", "-nostdin", "-y"]);
        if has_video {
            command.args(["-f", "lavfi", "-i"]);
            command.args(["testsrc2=size=320x240:rate=30000/1001:duration=1"]);
            command.args(["-c:v", "mpeg2video"]);
        }
        if has_sound {
            command.args(["-f", "lavfi", "-i", "sine=440:sample_rate=48000:duration=1"]);
            let codec = if name.ends_with("webm") {
                "libopus"
            } else {
                "ac3"
            };
            command.args(["-c:a", codec]);
        }
        assert!(command.arg(&path).status().unwrap().success(), "{name}");
        path.to_string_lossy().into_owned()
    };
    let (webm, mkv) = (make("a.webm", false, true), make("b.mkv", false, true));
    let (silent, film) = (make("c.mkv", true, false), make("d.mkv", true, true));

    let mut session = Session::new();
    session.path = Some(dir.join("project.dcproj"));
    let mut import = |path: &str| {
        let answer = session.execute("asset.import", &json!({ "path": path }));
        answer.unwrap()["asset"].as_u64().unwrap()
    };
    let (sound, video) = (import(&webm), import(&silent));
    let kind = |session: &Session, asset: u64| {
        let asset = &session.project.assets[&disccraft_project::AssetId(asset)];
        asset.kind
    };
    use disccraft_project::AssetKind;
    assert_eq!(kind(&session, sound), AssetKind::Audio);
    assert_eq!(kind(&session, video), AssetKind::Video);
    let answer = session.execute("timeline.create", &json!({ "asset": video }));
    let timeline = answer.unwrap()["timeline"].clone();
    let track = json!({ "timeline": timeline, "asset": sound });
    let added = session.execute("timeline.addAudioTrack", &track);
    assert!(added.is_ok(), "{added:?}");
    let error = session
        .execute("timeline.import", &json!({ "paths": [webm] }))
        .unwrap_err();
    assert!(error.contains("not a video file"), "{error}");
    // Another file of its kind takes its place, a film does not.
    let replace = |path: &str| json!({ "asset": sound, "path": path });
    let replaced = session.execute("asset.setPath", &replace(&mkv));
    assert!(replaced.is_ok(), "{replaced:?}");
    assert_eq!(kind(&session, sound), AssetKind::Audio);
    let error = session
        .execute("asset.setPath", &replace(&film))
        .unwrap_err();
    assert!(error.contains("same kind"), "{error}");
}
