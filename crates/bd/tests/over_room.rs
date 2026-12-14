//! M6.1031: a title converted at a bit rate chosen for its clip that a player cannot have in time beside its sound stops
//! the build as soon as it is made; the disc folder of an earlier build stays.
//! With a target there is room for, the disc is made whatever the highest rate chosen is. ffmpeg makes the files (skipped
//! without it).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_bd::build_bdmv_with;
use disccraft_project::{
    AudioTrack, BEST_QUALITY, BdCodec, BdVideo, BlurayTranscode, Capacity, DiscKind, Project,
    TranscodeMode,
};
use disccraft_test_support::{TempDir, ffmpeg};
use std::process::Command;

/// The sound: 5.1 LPCM at 96 kHz with 24 bits (13.8 Mbit/s), which leaves the video 31.6 Mbit/s.
const SOUND: &str = "anullsrc=channel_layout=5.1:sample_rate=96000";

#[test]
fn a_chosen_rate_that_is_too_much_stops_the_build_once_it_is_made() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-over-room").unwrap();
    let make = |name: &str, source: &str, args: &[&str]| {
        let file = dir.path().join(name);
        let made = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", source])
            .args(args)
            .arg(&file)
            .status();
        assert!(made.is_ok_and(|status| status.success()), "{name}");
        file
    };
    let video = ["-c:v", "mpeg2video", "-q:v", "4", "-g", "1", "-t", "3"];
    let calm = "color=navy:size=1920x1080:rate=30000/1001";
    let snow = format!("{calm},noise=alls=90:allf=t+u");
    let files = [
        make("calm.m2v", calm, &video),
        make("snow.m2v", &snow, &video),
        make("sound.wav", SOUND, &["-c:a", "pcm_s24le", "-t", "3"]),
    ];

    let mut project = Project::default();
    project.settings.kind = DiscKind::BluRay;
    project.settings.capacity = Capacity::Bd25;
    project.settings.bd_video = BdVideo::Hd1080i59;
    project.settings.bd_codec = BdCodec::Mpeg2;
    let [calm, snow, sound] = files.map(|file| project.add_asset(&file).unwrap());
    let first = project
        .add_timeline(calm, Some("Calm".to_string()))
        .unwrap();
    let second = project
        .add_timeline(snow, Some("Snow".to_string()))
        .unwrap();
    for timeline in [first, second] {
        project.timeline_mut(timeline).unwrap().audio = vec![AudioTrack::of(sound)];
    }
    let mut choose = |kbps: u32| {
        let asset = project.assets.get_mut(&snow).unwrap();
        asset.bluray_transcode = Some(BlurayTranscode {
            kbps,
            max_kbps: 40_000,
            preset: String::new(),
            quality: BEST_QUALITY,
            mode: TranscodeMode::Vbr,
        });
        project.clone()
    };
    let (out, cache) = (dir.path().join("bd"), dir.path().join("cache"));
    let before = out.join("BDMV/index.bdmv");
    std::fs::create_dir_all(out.join("BDMV")).unwrap();
    std::fs::write(&before, b"an earlier build").unwrap();

    let error = build_bdmv_with(&choose(38_000), &out, &cache, &mut |_, _| {})
        .unwrap_err()
        .to_string();
    for said in [
        "\"Snow\" cannot send \"snow",
        "in time at 00;00;0",
        "converted at the bit rate chosen for it",
        "beside 13824 kbit/s of sound a Blu-ray's stream has room for 31618 kbit/s",
    ] {
        assert!(error.contains(said), "{said}: {error}");
    }
    assert_eq!(std::fs::read(&before).unwrap(), b"an earlier build");

    let report = build_bdmv_with(&choose(30_000), &out, &cache, &mut |_, _| {});
    assert!(report.is_ok(), "{report:?}");
}
