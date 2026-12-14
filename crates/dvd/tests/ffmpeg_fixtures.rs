use std::env;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use disccraft_dvd::build_video_ts;
use disccraft_ifo::{read_vmgi, read_vtsi};
use disccraft_project::{AudioTrack, DiscKind, Project, Tick, TimelineId, VideoStandard};
use disccraft_test_support::{ffmpeg, ffprobe, fixtures};

const TICKS_PER_SECOND: i64 = 254_016_000_000;
static FIXTURE_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn builds_ntsc_ac3_dvd() -> Result<(), Box<dyn Error>> {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };

    let _guard = FIXTURE_LOCK.lock().map_err(|_| "fixture lock poisoned")?;

    let fixtures = fixtures();
    fs::create_dir_all(&fixtures)?;

    let m2v = fixtures.join("ntsc.m2v");
    let ac3 = fixtures.join("ntsc.ac3");

    if !m2v.is_file() {
        create_m2v(&ffmpeg, &m2v)?;
    }
    if !ac3.is_file() {
        create_ac3(&ffmpeg, &ac3)?;
    }

    let project = build_project(&m2v, &ac3)?;
    let dir = temp_dir("ntsc_ac3");
    let _ = fs::remove_dir_all(&dir);

    let result = run_dvd_test(&project, &dir, &ffprobe, &["mpeg2video", "ac3"]);
    let _ = fs::remove_dir_all(&dir);
    result
}

/// A DTS track (`.dts`) goes on the disc as it is: private stream 1, substream 0x88, coding mode 6 in the title
/// set's audio attributes, and ffmpeg decodes the whole track without an error.
#[test]
fn builds_ntsc_dts_dvd() -> Result<(), Box<dyn Error>> {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };

    let _guard = FIXTURE_LOCK.lock().map_err(|_| "fixture lock poisoned")?;

    let fixtures = fixtures();
    fs::create_dir_all(&fixtures)?;
    let m2v = fixtures.join("ntsc.m2v");
    let dts = fixtures.join("ntsc51.dts");
    if !m2v.is_file() {
        create_m2v(&ffmpeg, &m2v)?;
    }
    if !dts.is_file() {
        // 5.1 at the DVD's full DTS rate (1 509.75 kbit/s: 2 013 bytes a frame).
        run_success(
            &ffmpeg,
            &[
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=1000:sample_rate=48000",
                "-t",
                "20",
                "-ac",
                "6",
                "-c:a",
                "dca",
                "-strict",
                "-2",
                "-b:a",
                "1509750",
                "-f",
                "dts",
            ],
            &dts,
        )?;
    }

    let project = build_project(&m2v, &dts)?;
    let dir = temp_dir("ntsc_dts");
    let _ = fs::remove_dir_all(&dir);
    let result = (|| -> Result<(), Box<dyn Error>> {
        run_dvd_test(&project, &dir, &ffprobe, &["mpeg2video", "dts"])?;
        let video_ts = dir.join("VIDEO_TS");
        // Audio attributes of the title set (0x200: the number of streams, then 8 bytes a stream): coding mode 6,
        // language present, 6 channels, "ja".
        let ifo = fs::read(video_ts.join("VTS_01_0.IFO"))?;
        let attributes = ifo.get(0x202..0x208).ok_or("short IFO")?;
        if attributes != [0x00, 0x01, 0xC4, 0x05, b'j', b'a'] {
            return Err(format!("audio attributes {attributes:02x?}").into());
        }
        let vob = video_ts.join("VTS_01_1.VOB");
        let probe = Command::new(&ffprobe)
            .args([
                "-v",
                "error",
                "-select_streams",
                "a",
                "-show_entries",
                "stream=id,codec_name,sample_rate,channels",
                "-of",
                "csv=p=0",
            ])
            .arg(&vob)
            .output()?;
        let streams = String::from_utf8_lossy(&probe.stdout);
        for wanted in ["dts", "48000", "0x88"] {
            expect_contains(&streams, wanted)?;
        }
        // The whole track decodes: ffmpeg stops at the first error with -xerror.
        let decode = Command::new(&ffmpeg)
            .args(["-v", "error", "-xerror", "-i"])
            .arg(&vob)
            .args(["-map", "0:a", "-f", "null", "-"])
            .output()?;
        if !decode.status.success() || !decode.stderr.is_empty() {
            return Err(format!("DTS decode: {}", String::from_utf8_lossy(&decode.stderr)).into());
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    result
}

#[test]
fn builds_ntsc_lpcm_dvd() -> Result<(), Box<dyn Error>> {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };

    let _guard = FIXTURE_LOCK.lock().map_err(|_| "fixture lock poisoned")?;

    let fixtures = fixtures();
    fs::create_dir_all(&fixtures)?;

    let m2v = fixtures.join("ntsc.m2v");
    let wav = fixtures.join("ntsc.wav");

    if !m2v.is_file() {
        create_m2v(&ffmpeg, &m2v)?;
    }
    if !wav.is_file() {
        create_wav(&ffmpeg, &wav)?;
    }

    let project = build_project(&m2v, &wav)?;
    let dir = temp_dir("ntsc_lpcm");
    let _ = fs::remove_dir_all(&dir);

    let result = run_dvd_test(&project, &dir, &ffprobe, &["mpeg2video", "pcm_dvd"]);
    let _ = fs::remove_dir_all(&dir);
    result
}

/// A video that already fits a DVD and comes packed with its sound (an MPEG-2 program stream, as DVD encoders and
/// a `.vob` give it) is repackaged, not encoded again: the cache holds its video and AC-3 taken out, no transcode,
/// and the disc's pictures are the source's own (the same picture types in the same order).
#[test]
fn a_dvd_compliant_program_stream_is_repackaged() -> Result<(), Box<dyn Error>> {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };
    let _guard = FIXTURE_LOCK.lock().map_err(|_| "fixture lock poisoned")?;
    let fixtures = fixtures();
    fs::create_dir_all(&fixtures)?;
    let mpg = fixtures.join("dvd_compliant.mpg");
    if !mpg.is_file() {
        // ffmpeg's DVD target: MPEG-2 720x480 29.97 with B pictures and AC-3 48 kHz, in a program stream.
        let made = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .args(["testsrc2=size=720x480:rate=30000/1001", "-f", "lavfi", "-i"])
            .args(["sine=frequency=440:sample_rate=48000", "-t", "4"])
            .args(["-target", "ntsc-dvd", "-aspect", "4:3", "-bf", "2"])
            .arg(&mpg)
            .status()?;
        assert!(made.success(), "ffmpeg could not make the fixture");
    }
    let picture_types = |path: &Path| -> Result<String, Box<dyn Error>> {
        let out = Command::new(&ffprobe)
            .args(["-v", "error", "-select_streams", "v:0"])
            .args(["-show_entries", "frame=pict_type", "-of", "csv=p=0"])
            .arg(path)
            .output()?;
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|line| line.trim().trim_end_matches(','))
            .collect::<Vec<_>>()
            .join(""))
    };
    let source_pictures = picture_types(&mpg)?;
    assert!(source_pictures.contains('B'), "{source_pictures}");

    let build = |audio_track: bool, name: &str| -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        project.settings.kind = DiscKind::Dvd;
        project.settings.standard = VideoStandard::Ntsc;
        let video = project.add_asset(&mpg)?;
        let timeline = project.add_timeline(video, Some("Packed".to_string()))?;
        if audio_track {
            // As a new timeline takes its video's sound: the same file as audio track 1.
            project
                .timeline_mut(timeline)
                .ok_or("no timeline")?
                .audio
                .push(disccraft_project::AudioTrack {
                    more: Vec::new(),
                    asset: video,
                    stream: 0,
                    language: "en".to_string(),
                    start: 0,
                    trim_start: 0,
                    trim_end: None,
                });
        }
        let dir = temp_dir(name);
        let _ = fs::remove_dir_all(&dir);
        let result = (|| -> Result<(), Box<dyn Error>> {
            let _ = build_video_ts(&project, &dir)?;
            // The cache: the video and the sound taken out, nothing transcoded.
            let mut cached: Vec<String> = fs::read_dir(dir.join("disccraft-cache"))?
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            cached.sort();
            assert!(
                [("video", ".m2v"), ("ac3", ".ac3")]
                    .iter()
                    .all(|(part, kind)| {
                        cached.iter().any(|name| {
                            name.contains(&format!(".demux-{part}")) && name.ends_with(kind)
                        })
                    }),
                "{cached:?}"
            );
            assert!(
                cached
                    .iter()
                    .all(|name| name.contains(".demux-") || !name.ends_with(".m2v")),
                "a transcode ran: {cached:?}"
            );
            assert!(
                !cached.iter().any(|name| name.ends_with(".wav")),
                "the sound was decoded: {cached:?}"
            );
            let vob = dir.join("VIDEO_TS").join("VTS_01_1.VOB");
            let streams = probe_codecs(&ffprobe, &vob)?;
            expect_contains(&streams, "mpeg2video")?;
            expect_contains(&streams, "ac3")?;
            // The source's own pictures (ours would be I and P only).
            assert_eq!(picture_types(&vob)?, source_pictures);
            let decoded = Command::new(&ffmpeg)
                .args(["-v", "error", "-xerror", "-i"])
                .arg(&vob)
                .args(["-f", "null", "-"])
                .output()?;
            assert!(
                decoded.status.success() && decoded.stderr.is_empty(),
                "{}",
                String::from_utf8_lossy(&decoded.stderr)
            );
            Ok(())
        })();
        let _ = fs::remove_dir_all(&dir);
        result
    };
    build(false, "packed_own_sound")?;
    build(true, "packed_audio_track")
}

/// M6.771: one cut out of a longer recording at an open GOP is repackaged too, as a program stream and as an elementary
/// stream: no transcode, its first I picture also shown in place of the B pictures before it, which cannot be decoded,
/// and every picture from it on the recording's own.
#[test]
fn a_compliant_recording_cut_at_an_open_gop_is_repackaged() -> Result<(), Box<dyn Error>> {
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };
    let dir = disccraft_test_support::TempDir::new("dvd-open-gop")?;
    let whole = dir.join("whole.mpg");
    let made = Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .args(["testsrc2=size=720x480:rate=30000/1001", "-f", "lavfi", "-i"])
        .args(["sine=frequency=440:sample_rate=48000", "-t", "4"])
        .args(["-target", "ntsc-dvd", "-aspect", "4:3", "-bf", "2"])
        .args(["-g", "15", "-sc_threshold", "1000000000"])
        .arg(&whole)
        .status()?;
    assert!(made.success(), "ffmpeg could not make the fixture");
    let frames = |path: &Path| -> Result<Vec<String>, Box<dyn Error>> {
        let out = Command::new(&ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-map", "0:v:0", "-fps_mode", "passthrough"])
            .args(["-f", "framemd5", "-"])
            .output()?;
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.rsplit(',').next().map(|hash| hash.trim().to_string()))
            .collect())
    };
    for (name, muxer, sound) in [("cut.mpg", "vob", true), ("cut.m2v", "mpeg2video", false)] {
        let video = dir.join(name);
        let cut = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-ss", "1", "-i"])
            .arg(&whole)
            .args(["-map", "0:v:0"])
            .args(if sound { &["-map", "0:a:0"][..] } else { &[] })
            .args(["-c", "copy", "-f", muxer])
            .arg(&video)
            .status()?;
        assert!(cut.success(), "ffmpeg could not cut {name}");
        let mut project = Project::default();
        project.settings.kind = DiscKind::Dvd;
        project.settings.standard = VideoStandard::Ntsc;
        let asset = project.add_asset(&video)?;
        let _ = project.add_timeline(asset, Some("Cut".to_string()))?;
        assert!(
            disccraft_dvd::estimate(&project)?.transcode_seconds.abs() < 1e-9,
            "{name}"
        );
        let out = dir.join(format!("{name}-out"));
        let _ = build_video_ts(&project, &out)?;
        let cached: Vec<String> = fs::read_dir(out.join("disccraft-cache"))?
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            cached.iter().all(|name| name.contains(".demux-")
                || name.contains(".closed.")
                || !name.ends_with(".m2v")),
            "{name}: a transcode ran: {cached:?}"
        );
        let own = frames(&video)?;
        let disc = frames(&out.join("VIDEO_TS").join("VTS_01_1.VOB"))?;
        let lead = disc
            .len()
            .checked_sub(own.len())
            .ok_or("too few pictures")?;
        assert!((1..=2).contains(&lead), "{name}: {lead}");
        assert_eq!(disc[lead..], own[..], "{name}");
        assert!(
            disc[..lead].iter().all(|hash| *hash == own[0]),
            "{name}: the first picture is held"
        );
    }
    Ok(())
}

/// Four seconds of compliant PAL DVD video with AC-3 in a transport stream (or as `format` says), every GOP after the
/// first an open one: its bytes.
fn pal_recording(ffmpeg: &Path, path: &Path, format: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    recording_of(ffmpeg, path, format, ["5M", "8M", "4:3"])
}

/// [`pal_recording`] at another bit rate, another highest one and in another shape.
fn recording_of(
    ffmpeg: &Path,
    path: &Path,
    format: &str,
    [rate, most, aspect]: [&str; 3],
) -> Result<Vec<u8>, Box<dyn Error>> {
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .args(["testsrc2=size=720x576:rate=25", "-f", "lavfi", "-i"])
        .args(["sine=frequency=440:sample_rate=48000", "-t", "4"])
        .args(["-c:v", "mpeg2video", "-b:v", rate, "-maxrate", most])
        .args(["-bufsize", "1835k", "-aspect", aspect, "-bf", "2"])
        .args(["-g", "12", "-sc_threshold", "1000000000"])
        .args(["-c:a", "ac3", "-b:a", "192k", "-ac", "2", "-f", format])
        .arg(path)
        .status()?;
    assert!(made.success(), "ffmpeg could not make the fixture");
    Ok(fs::read(path)?)
}

/// The hash of each decoded picture of `path`, and what ffmpeg said of them (nothing, when they are whole).
fn picture_hashes(ffmpeg: &Path, path: &Path) -> Result<(Vec<String>, String), Box<dyn Error>> {
    let out = Command::new(ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-map", "0:v:0", "-fps_mode", "passthrough"])
        .args(["-f", "framemd5", "-"])
        .output()?;
    let hashes = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.rsplit(',').next().map(|hash| hash.trim().to_string()))
        .collect();
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    Ok((hashes, said))
}

/// M6.780: a recording that starts in the middle of a GOP (a tuner's, or a file split by its size) is repackaged
/// wherever it starts: no transcode, the first I picture is shown in place of the pictures that cannot be decoded, and
/// every picture from it on is the recording's own. Trimmed to start at an open GOP, as its GOPs are, it is too.
#[test]
fn a_compliant_recording_that_starts_in_a_gop_is_repackaged() -> Result<(), Box<dyn Error>> {
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };
    let dir = disccraft_test_support::TempDir::new("dvd-in-a-gop")?;
    let packets = pal_recording(&ffmpeg, &dir.join("whole.ts"), "mpegts")?;
    let frames = |path: &Path| picture_hashes(&ffmpeg, path);
    let count = packets.len() / 188;
    let mut held = Vec::new();
    for part in [5, 8, 12, 15, 18, 22, 30] {
        let name = format!("cut{part}.ts");
        let video = dir.join(&name);
        let rest = packets.get(count * part / 100 * 188..).ok_or("no cut")?;
        fs::write(&video, rest)?;
        let mut project = Project::default();
        project.settings.kind = DiscKind::Dvd;
        project.settings.standard = VideoStandard::Pal;
        let asset = project.add_asset(&video)?;
        let timeline = project.add_timeline(asset, Some("Cut".to_string()))?;
        assert!(
            disccraft_dvd::estimate(&project)?.transcode_seconds.abs() < 1e-9,
            "{name}"
        );
        let (starts, pictures) = disccraft_dvd::container_gop_starts(&video, VideoStandard::Pal)
            .ok_or("no GOPs found")?;
        let own = frames(&video)?.0;
        // Whole, then from its third GOP on (an open one).
        let third = usize::try_from(*starts.get(2).ok_or("too few GOPs")?)?;
        for (kind, from) in [("whole", 0), ("trimmed", third)] {
            let name = format!("{name} {kind}");
            if from > 0 {
                let trim = disccraft_project::ClipTrim {
                    start: u32::try_from(from)?,
                    end: None,
                };
                project.trim_timeline_video(timeline, 0, trim, None)?;
            }
            let out = dir.join(format!("{kind}{part}"));
            let _ = build_video_ts(&project, &out)?;
            let (disc, said) = frames(&out.join("VIDEO_TS").join("VTS_01_1.VOB"))?;
            assert!(said.is_empty(), "{name}: {said}");
            assert_eq!(i64::try_from(disc.len() + from)?, pictures, "{name}");
            // The first picture that is the recording's own, shown from the start on.
            let same = disc
                .iter()
                .rev()
                .zip(own.iter().rev())
                .take_while(|(disc, own)| disc == own)
                .count();
            let lead = disc.len() - same;
            let first = disc.get(lead).ok_or("no picture of its own")?;
            assert!(
                disc.iter().take(lead).all(|hash| hash == first),
                "{name}: the first picture is held"
            );
            if from == 0 {
                assert_eq!(same, own.len(), "{name}");
                held.push(lead);
            } else {
                assert_eq!(lead, 2, "{name}");
            }
        }
    }
    assert!(
        held.iter().any(|held| *held > 5) && held.iter().any(|held| *held > 2 && *held < 6),
        "{held:?}"
    );
    Ok(())
}

/// M6.783: recordings cut in the middle of a picture at their end, at their start, and joined end to end (the clock
/// starts again at each joint) are repackaged: no transcode, no damaged picture, each one's own pictures one after the
/// other, its first whole one held for those that cannot be decoded.
#[test]
fn compliant_recordings_cut_anywhere_and_joined_are_repackaged() -> Result<(), Box<dyn Error>> {
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };
    // In the packets of a transport stream, and in the packs of a program stream.
    for (name, format, packet) in [("ts", "mpegts", 188), ("mpg", "vob", 2048)] {
        cut_and_joined(&ffmpeg, (name, format, packet))?;
    }
    Ok(())
}

/// M6.993: so are recordings whose sequence headers differ in what may change on a disc, the bit rate; one of another shape
/// is not.
#[test]
fn compliant_recordings_of_two_bit_rates_joined_are_repackaged() -> Result<(), Box<dyn Error>> {
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };
    let dir = disccraft_test_support::TempDir::new("dvd-joined-rates")?;
    let first = pal_recording(&ffmpeg, &dir.join("first.ts"), "mpegts")?;
    let mut own = picture_hashes(&ffmpeg, &dir.join("first.ts"))?.0;
    for (kind, fits) in [(["3M", "6M", "4:3"], true), (["5M", "8M", "16:9"], false)] {
        let second = recording_of(&ffmpeg, &dir.join("second.ts"), "mpegts", kind)?;
        own.truncate(100);
        own.extend(picture_hashes(&ffmpeg, &dir.join("second.ts"))?.0);
        let video = dir.join(format!("joined{fits}.ts"));
        fs::write(&video, [&first[..], &second].concat())?;
        let mut project = Project::default();
        project.settings.kind = DiscKind::Dvd;
        project.settings.standard = VideoStandard::Pal;
        let asset = project.add_asset(&video)?;
        project.add_timeline(asset, Some("Joined".to_string()))?;
        let seconds = disccraft_dvd::estimate(&project)?.transcode_seconds;
        assert_eq!(seconds.abs() < 1e-9, fits, "{kind:?}: {seconds}");
        if fits {
            let out = dir.join("out");
            let _ = build_video_ts(&project, &out)?;
            let (disc, said) = picture_hashes(&ffmpeg, &out.join("VIDEO_TS/VTS_01_1.VOB"))?;
            assert!(said.is_empty(), "{said}");
            assert_eq!(disc, own);
        }
    }
    Ok(())
}

/// [`compliant_recordings_cut_anywhere_and_joined_are_repackaged`] for a recording in packets of `packet` bytes.
fn cut_and_joined(
    ffmpeg: &Path,
    (name, format, packet): (&str, &str, usize),
) -> Result<(), Box<dyn Error>> {
    let dir = disccraft_test_support::TempDir::new("dvd-joined")?;
    let whole = dir.join(format!("whole.{name}"));
    let packets = pal_recording(ffmpeg, &whole, format)?;
    let own = picture_hashes(ffmpeg, &whole)?.0;
    assert_eq!(own.len(), 100);
    let at = |part: usize| packets.len() / packet * part / 100 * packet;
    let cases: [&[(usize, usize)]; 4] = [
        &[(0, 58)],
        &[(0, 71)],
        &[(13, 63)],
        &[(0, 66), (20, 83), (37, 100)],
    ];
    for (number, parts) in cases.into_iter().enumerate() {
        let video = dir.join(format!("cut{number}.{name}"));
        let mut joined = Vec::new();
        for &(from, until) in parts {
            joined.extend_from_slice(packets.get(at(from)..at(until)).ok_or("no cut")?);
        }
        fs::write(&video, joined)?;
        let mut project = Project::default();
        project.settings.kind = DiscKind::Dvd;
        project.settings.standard = VideoStandard::Pal;
        let asset = project.add_asset(&video)?;
        let timeline = project.add_timeline(asset, Some("Cut".to_string()))?;
        assert!(
            disccraft_dvd::estimate(&project)?.transcode_seconds.abs() < 1e-9,
            "{name} {parts:?}"
        );
        let out = dir.join(format!("out{number}"));
        let _ = build_video_ts(&project, &out)?;
        let (disc, said) = picture_hashes(ffmpeg, &out.join("VIDEO_TS").join("VTS_01_1.VOB"))?;
        assert!(said.is_empty(), "{name} {parts:?}: {said}");
        let mut numbers = disc
            .iter()
            .map(|hash| own.iter().position(|own| own == hash))
            .collect::<Option<Vec<usize>>>()
            .ok_or("a picture that is not the recording's")?
            .into_iter()
            .peekable();
        for &(from, until) in parts {
            let first = numbers.next().ok_or("too few pictures")?;
            let mut held = 0;
            while numbers.next_if_eq(&first).is_some() {
                held += 1;
            }
            let mut last = first;
            while numbers.next_if_eq(&(last + 1)).is_some() {
                last += 1;
            }
            assert!(
                (from == 0 && first == 0 && held == 0)
                    || (from > 0
                        && (first - held).abs_diff(from) <= 12
                        && (2..=14).contains(&held)),
                "{parts:?}: from {first}, held {held}"
            );
            assert!(
                (until == 100 && last == 99) || (until < 100 && last.abs_diff(until) <= 12),
                "{parts:?}: to {last}"
            );
        }
        assert_eq!(numbers.next(), None, "{parts:?}");
        // Trimmed to start at a GOP in each half: the same pictures from there on, but for the first two of an open GOP.
        let (starts, pictures) = disccraft_dvd::container_gop_starts(&video, VideoStandard::Pal)
            .ok_or("no GOPs found")?;
        assert_eq!(usize::try_from(pictures)?, disc.len(), "{name} {parts:?}");
        for from in [starts.len() / 3, starts.len() * 2 / 3] {
            let from = *starts.get(from).ok_or("too few GOPs")?;
            let trim = disccraft_project::ClipTrim {
                start: u32::try_from(from)?,
                end: None,
            };
            project.trim_timeline_video(timeline, 0, trim, None)?;
            let out = dir.join(format!("trimmed{number}-{from}"));
            let _ = build_video_ts(&project, &out)?;
            let trimmed = out.join("VIDEO_TS").join("VTS_01_1.VOB");
            let (trimmed, said) = picture_hashes(ffmpeg, &trimmed)?;
            assert!(said.is_empty(), "{name} {parts:?} from {from}: {said}");
            let rest = disc.get(usize::try_from(from)?..).ok_or("no pictures")?;
            assert_eq!(trimmed.len(), rest.len(), "{name} {parts:?} from {from}");
            assert!(
                trimmed.get(2..) == rest.get(2..),
                "{name} {parts:?} from {from}"
            );
        }
    }
    Ok(())
}

/// M6.350: an MPEG-1 system stream as a VCD has it (352x240, 1150 kbit/s constant, MPEG audio at 44.1 kHz) goes on a
/// DVD with its MPEG-1 video as it is: the title set says MPEG-1 at 352x240 (its menus MPEG-2), the VOB holds
/// MPEG-1 video whose pictures are the source's, and the 44.1 kHz sound is converted.
#[test]
fn a_vcd_mpeg1_stream_goes_on_as_it_is() -> Result<(), Box<dyn Error>> {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };
    let _guard = FIXTURE_LOCK.lock().map_err(|_| "fixture lock poisoned")?;
    let fixtures = fixtures();
    fs::create_dir_all(&fixtures)?;
    let mpg = fixtures.join("vcd_mpeg1.mpg");
    if !mpg.is_file() {
        let made = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .args(["testsrc=size=352x240:rate=30000/1001", "-f", "lavfi", "-i"])
            .args(["sine=frequency=440:sample_rate=44100", "-t", "3"])
            .args(["-c:v", "mpeg1video", "-b:v", "1150k", "-maxrate", "1150k"])
            .args(["-minrate", "1150k", "-bufsize", "327680", "-g", "15"])
            .args(["-c:a", "mp2", "-b:a", "224k", "-f", "vcd"])
            .arg(&mpg)
            .status()?;
        assert!(made.success(), "ffmpeg could not make the fixture");
    }
    let frames = |path: &Path| -> Result<Vec<String>, Box<dyn Error>> {
        let out = Command::new(&ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-map", "0:v:0", "-f", "framemd5", "-"])
            .output()?;
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|line| line.starts_with("0,"))
            .filter_map(|line| line.rsplit(',').next().map(|hash| hash.trim().to_string()))
            .collect())
    };

    let mut project = Project::default();
    project.settings.kind = DiscKind::Dvd;
    project.settings.standard = VideoStandard::Ntsc;
    let video = project.add_asset(&mpg)?;
    let _ = project.add_timeline(video, Some("VCD".to_string()))?;
    let dir = temp_dir("vcd_mpeg1");
    let _ = fs::remove_dir_all(&dir);
    let result = (|| -> Result<(), Box<dyn Error>> {
        let _ = build_video_ts(&project, &dir)?;
        let ifo = fs::read(dir.join("VIDEO_TS").join("VTS_01_0.IFO"))?;
        // Menus MPEG-2 (0x43); the title MPEG-1 (coding mode 0), 4:3, 352x240.
        assert_eq!(ifo.get(0x100..0x102), Some(&[0x43, 0x00][..]));
        assert_eq!(ifo.get(0x200..0x202), Some(&[0x03, 0x18][..]));
        let vob = dir.join("VIDEO_TS").join("VTS_01_1.VOB");
        let streams = probe_codecs(&ffprobe, &vob)?;
        expect_contains(&streams, "mpeg1video")?;
        expect_contains(&streams, "ac3")?;
        let (source, disc) = (frames(&mpg)?, frames(&vob)?);
        assert!(source.len() >= 89, "{}", source.len());
        assert_eq!(disc, source);
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    result
}

/// M6.362: an MPEG-1 stream marked variable (bit rate field all ones) goes on a DVD as it is when its measured peak
/// fits (1.856 Mbit/s); a faster one is converted.
#[test]
fn a_variable_mpeg1_stream_is_measured() -> Result<(), Box<dyn Error>> {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };
    let _guard = FIXTURE_LOCK.lock().map_err(|_| "fixture lock poisoned")?;
    let fixtures = fixtures();
    fs::create_dir_all(&fixtures)?;
    let make =
        |path: &Path, source: &str, quality: &str, seconds: &str| -> Result<(), Box<dyn Error>> {
            if path.is_file() {
                return Ok(());
            }
            let made = Command::new(&ffmpeg)
                .args([
                    "-v", "error", "-y", "-f", "lavfi", "-i", source, "-f", "lavfi", "-i",
                ])
                .args(["sine=frequency=440:sample_rate=44100", "-t", seconds])
                .args(["-c:v", "mpeg1video", "-q:v", quality, "-g", "15"])
                .args(["-c:a", "mp2", "-b:a", "224k", "-f", "mpeg"])
                .arg(path)
                .status()?;
            assert!(made.success(), "ffmpeg could not make the fixture");
            Ok(())
        };
    let slow = fixtures.join("vbr_mpeg1.mpg");
    let fast = fixtures.join("vbr_mpeg1_fast.mpg");
    make(&slow, "testsrc=size=352x240:rate=30000/1001", "4", "3")?;
    make(
        &fast,
        "nullsrc=size=352x240:rate=30000/1001,geq=random(1)*255:128:128",
        "2",
        "2",
    )?;
    // Both are marked variable.
    for path in [&slow, &fast] {
        let data = fs::read(path)?;
        let at = data
            .windows(4)
            .position(|window| window == [0, 0, 1, 0xB3])
            .ok_or("no sequence header")?;
        let field = data.get(at + 8..at + 11).ok_or("short header")?;
        let rate =
            (u32::from(field[0]) << 10) | (u32::from(field[1]) << 2) | (u32::from(field[2]) >> 6);
        assert_eq!(rate, 0x3FFFF);
    }

    let mut project = Project::default();
    project.settings.kind = DiscKind::Dvd;
    project.settings.standard = VideoStandard::Ntsc;
    let slow_asset = project.add_asset(&slow)?;
    let fast_asset = project.add_asset(&fast)?;
    let slow_title = project.add_timeline(slow_asset, Some("Slow".to_string()))?;
    let fast_title = project.add_timeline(fast_asset, Some("Fast".to_string()))?;
    // The slow one goes on as it is, at its measured rate; the fast one is converted (no rate of its own).
    let rates = disccraft_dvd::timeline_rates(&project);
    let rate_of = |id: disccraft_project::TimelineId| {
        rates
            .iter()
            .find(|rate| rate.timeline == id.0)
            .map(|rate| rate.video)
    };
    let slow_rate = rate_of(slow_title).ok_or("the slow stream is not as it is")?;
    assert!((100_000..=1_856_000).contains(&slow_rate), "{slow_rate}");
    assert_eq!(rate_of(fast_title), None);

    let _ = project.remove_timeline(fast_title);
    let dir = temp_dir("vbr_mpeg1");
    let _ = fs::remove_dir_all(&dir);
    let result = (|| -> Result<(), Box<dyn Error>> {
        let _ = build_video_ts(&project, &dir)?;
        let ifo = fs::read(dir.join("VIDEO_TS").join("VTS_01_0.IFO"))?;
        assert_eq!(ifo.get(0x200..0x202), Some(&[0x03, 0x18][..]));
        let vob = dir.join("VIDEO_TS").join("VTS_01_1.VOB");
        expect_contains(&probe_codecs(&ffprobe, &vob)?, "mpeg1video")?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    result
}

/// A gap between two video clips (Encore: a clip moved along the track) plays black: the title is as long as the
/// clips and the gap, decodes without errors, and a picture from the gap is black.
#[test]
fn a_gap_between_clips_plays_black() -> Result<(), Box<dyn Error>> {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };
    let _guard = FIXTURE_LOCK.lock().map_err(|_| "fixture lock poisoned")?;
    let fixtures = fixtures();
    fs::create_dir_all(&fixtures)?;
    let m2v = fixtures.join("ntsc.m2v");
    if !m2v.is_file() {
        create_m2v(&ffmpeg, &m2v)?;
    }

    let mut project = Project::default();
    project.settings.kind = DiscKind::Dvd;
    project.settings.standard = VideoStandard::Ntsc;
    let video = project.add_asset(&m2v)?;
    let timeline = project.add_timeline(video, Some("Gap".to_string()))?;
    // The first clip is 599 frames of 1001/30000 s; the second starts 45 frames after it ends.
    let frame = 8_475_667_200_i64;
    let join = Tick(599 * frame);
    assert_eq!(project.append_timeline_video(timeline, video, join)?, 1);
    project.move_timeline_video(
        timeline,
        1,
        (45, None),
        (join, Tick(599 * frame)),
        Tick(45 * frame),
    )?;
    // The chapter at the join went with the clip.
    let chapters: Vec<i64> = project
        .timeline(timeline)
        .ok_or("no timeline")?
        .chapters
        .iter()
        .map(|chapter| chapter.time.0 / frame)
        .collect();
    assert_eq!(chapters, [0, 644]);

    let dir = temp_dir("clip_gap");
    let _ = fs::remove_dir_all(&dir);
    let result = (|| -> Result<(), Box<dyn Error>> {
        let report = build_video_ts(&project, &dir)?;
        let title = report.titles.first().ok_or("missing report title")?;
        assert_eq!(title.chapters, 2);
        let vob = dir.join("VIDEO_TS").join("VTS_01_1.VOB");
        let counted = Command::new(&ffprobe)
            .args(["-v", "error", "-select_streams", "v:0", "-count_frames"])
            .args(["-show_entries", "stream=nb_read_frames", "-of", "csv=p=0"])
            .arg(&vob)
            .output()?;
        assert_eq!(
            String::from_utf8_lossy(&counted.stdout)
                .trim()
                .trim_end_matches(','),
            "1243"
        );
        let decoded = Command::new(&ffmpeg)
            .args(["-v", "error", "-xerror", "-i"])
            .arg(&vob)
            .args(["-f", "null", "-"])
            .output()?;
        assert!(
            decoded.status.success() && decoded.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&decoded.stderr)
        );
        // Frame 620 is in the gap (599..644): every sample of its picture is dark.
        let picture = Command::new(&ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(&vob)
            .args(["-vf", "select=eq(n\\,620)", "-frames:v", "1"])
            .args(["-f", "rawvideo", "-pix_fmt", "gray", "-"])
            .output()?;
        assert_eq!(picture.stdout.len(), 720 * 480);
        let brightest = picture.stdout.iter().copied().max().unwrap_or(255);
        assert!(
            brightest < 40,
            "the gap's picture is not black: {brightest}"
        );
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    result
}

/// A timeline of two video clips (Encore: a second video dropped on the video track is butted on to the first, with
/// a chapter at the join) is one title that plays both: twice the frames, decodable without errors.
#[test]
fn builds_a_timeline_of_two_clips() -> Result<(), Box<dyn Error>> {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };
    let _guard = FIXTURE_LOCK.lock().map_err(|_| "fixture lock poisoned")?;
    let fixtures = fixtures();
    fs::create_dir_all(&fixtures)?;
    let m2v = fixtures.join("ntsc.m2v");
    if !m2v.is_file() {
        create_m2v(&ffmpeg, &m2v)?;
    }

    let mut project = Project::default();
    project.settings.kind = DiscKind::Dvd;
    project.settings.standard = VideoStandard::Ntsc;
    let video = project.add_asset(&m2v)?;
    let timeline = project.add_timeline(video, Some("Two clips".to_string()))?;
    // The first clip is 599 frames of 1001/30000 s.
    let join = Tick(599 * 8_475_667_200);
    assert_eq!(project.append_timeline_video(timeline, video, join)?, 1);

    let dir = temp_dir("two_clips");
    let _ = fs::remove_dir_all(&dir);
    let result = (|| -> Result<(), Box<dyn Error>> {
        let report = build_video_ts(&project, &dir)?;
        let title = report.titles.first().ok_or("missing report title")?;
        assert_eq!(title.chapters, 2);
        // 1198 frames: 39.97 s.
        let expected = 1198_i64 * 3003;
        assert!((i64::from(title.duration_90k) - expected).abs() < 45_000);

        let vob = dir.join("VIDEO_TS").join("VTS_01_1.VOB");
        let counted = Command::new(&ffprobe)
            .args(["-v", "error", "-select_streams", "v:0", "-count_frames"])
            .args(["-show_entries", "stream=nb_read_frames", "-of", "csv=p=0"])
            .arg(&vob)
            .output()?;
        assert_eq!(
            String::from_utf8_lossy(&counted.stdout)
                .trim()
                .trim_end_matches(','),
            "1198"
        );
        let decoded = Command::new(&ffmpeg)
            .args(["-v", "error", "-xerror", "-i"])
            .arg(&vob)
            .args(["-f", "null", "-"])
            .output()?;
        assert!(
            decoded.status.success() && decoded.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&decoded.stderr)
        );
        // Trimmed, as Encore trims: the first clip's out point at frame 546 and the second clip's in point at
        // frame 52 (both GOP starts of the 13-frame GOPs): 546 + 547 frames.
        project.trim_timeline_video(
            timeline,
            0,
            disccraft_project::ClipTrim {
                start: 0,
                end: Some(546),
            },
            None,
        )?;
        project.trim_timeline_video(
            timeline,
            1,
            disccraft_project::ClipTrim {
                start: 52,
                end: None,
            },
            None,
        )?;
        let trimmed_dir = temp_dir("two_clips_trimmed");
        let _ = fs::remove_dir_all(&trimmed_dir);
        let report = build_video_ts(&project, &trimmed_dir)?;
        let title = report.titles.first().ok_or("missing report title")?;
        assert!((i64::from(title.duration_90k) - 1093 * 3003).abs() < 45_000);
        let vob = trimmed_dir.join("VIDEO_TS").join("VTS_01_1.VOB");
        let counted = Command::new(&ffprobe)
            .args(["-v", "error", "-select_streams", "v:0", "-count_frames"])
            .args(["-show_entries", "stream=nb_read_frames", "-of", "csv=p=0"])
            .arg(&vob)
            .output()?;
        assert_eq!(
            String::from_utf8_lossy(&counted.stdout)
                .trim()
                .trim_end_matches(','),
            "1093"
        );
        let decoded = Command::new(&ffmpeg)
            .args(["-v", "error", "-xerror", "-i"])
            .arg(&vob)
            .args(["-f", "null", "-"])
            .output()?;
        let _ = fs::remove_dir_all(&trimmed_dir);
        assert!(
            decoded.status.success() && decoded.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&decoded.stderr)
        );
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    result
}

/// M13.17: a chapter with a parental alternative makes its title a parental block. The timeline of two clips (two
/// chapters) whose second chapter is for level 5, with bars in its place below: one PGC for levels 5 to 8 (the
/// two chapters), one for 1 to 4 (the first chapter and the bars, muxed after the title's last picture); the title's
/// mask and the disc's parental table say so, a player at level 4 plays the second PGC, the VOB decodes whole.
#[test]
fn a_chapter_with_a_parental_alternative_makes_a_parental_block() -> Result<(), Box<dyn Error>> {
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };
    let _guard = FIXTURE_LOCK.lock().map_err(|_| "fixture lock poisoned")?;
    let fixtures = fixtures();
    fs::create_dir_all(&fixtures)?;
    let m2v = fixtures.join("ntsc.m2v");
    if !m2v.is_file() {
        create_m2v(&ffmpeg, &m2v)?;
    }
    // 120 frames of bars, coded as the fixture is.
    let bars = fixtures.join("ntsc_bars.m2v");
    if !bars.is_file() {
        run_success(
            &ffmpeg,
            &[
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "smptebars=size=720x480:rate=30000/1001",
                "-t",
                "4",
                "-vf",
                "setfield=tff",
                "-c:v",
                "mpeg2video",
                "-pix_fmt",
                "yuv420p",
                "-b:v",
                "6000k",
                "-maxrate",
                "8000k",
                "-bufsize",
                "1835k",
                "-g",
                "15",
                "-bf",
                "2",
                "-flags",
                "+cgop+ilme+ildct",
                "-sc_threshold",
                "1000000000",
                "-aspect",
                "4:3",
                "-f",
                "mpeg2video",
            ],
            &bars,
        )?;
    }

    let mut project = Project::default();
    project.settings.kind = DiscKind::Dvd;
    project.settings.standard = VideoStandard::Ntsc;
    let video = project.add_asset(&m2v)?;
    let alternative = project.add_asset(&bars)?;
    let timeline = project.add_timeline(video, Some("Parental".to_string()))?;
    let join = Tick(599 * 8_475_667_200);
    assert_eq!(project.append_timeline_video(timeline, video, join)?, 1);
    project
        .timeline_mut(timeline)
        .ok_or("missing timeline")?
        .parental_chapters = vec![disccraft_project::ParentalChapter {
        chapter: 1,
        level: 5,
        alternative,
    }];

    let dir = temp_dir("parental_block");
    let _ = fs::remove_dir_all(&dir);
    let result = (|| -> Result<(), Box<dyn Error>> {
        let report = build_video_ts(&project, &dir)?;
        let title = report.titles.first().ok_or("missing report title")?;
        assert_eq!(title.chapters, 2);
        assert!((i64::from(title.duration_90k) - 1198 * 3003).abs() < 45_000);

        let video_ts = dir.join("VIDEO_TS");
        let vtsi = read_vtsi(&fs::read(video_ts.join("VTS_01_0.IFO"))?)?;
        assert_eq!(vtsi.pgcs.len(), 2);
        let ids: Vec<u16> = vtsi
            .categories
            .iter()
            .map(|category| category.parental_id)
            .collect();
        assert_eq!(ids, [0x00F0, 0x000F]);
        let (full, cut) = (&vtsi.pgcs[0], &vtsi.pgcs[1]);
        assert_eq!(full.program_entry_cells, [1, 2]);
        assert_eq!(cut.program_entry_cells, [1, 2]);
        let cell_ids = |pgc: &disccraft_ifo::Pgc| {
            pgc.cells
                .iter()
                .map(|cell| cell.cell_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(cell_ids(full), [1, 2]);
        assert_eq!(cell_ids(cut), [1, 3]);
        // The bars follow the title's last picture in the VOB.
        assert!(cut.cells[1].first_sector > full.cells[1].last_sector);

        let vmgi = read_vmgi(&fs::read(video_ts.join("VIDEO_TS.IFO"))?)?;
        assert_eq!(vmgi.titles[0].parental_mask, 0x00FF);
        let table = vmgi.parental.as_ref().ok_or("no parental table")?;
        assert_eq!(table.countries.len(), 249);

        let model = disccraft_vm::load_video_ts(&video_ts)?;
        let japan = u16::from_be_bytes(*b"JP");
        assert_eq!(model.title_variant(1, 8, japan), Some(0));
        assert_eq!(model.title_variant(1, 5, japan), Some(0));
        assert_eq!(model.title_variant(1, 4, japan), Some(1));
        assert_eq!(model.title_variant(1, 15, japan), Some(0));
        // M13.19: the Project Preview's model (no build) chooses the same version at every level.
        let preview = disccraft_dvd::preview_model(&project)?;
        for level in [1, 2, 4, 5, 6, 8, 15] {
            assert_eq!(
                preview.title_variant(1, level, japan),
                model.title_variant(1, level, japan),
                "level {level}"
            );
        }

        let vob = video_ts.join("VTS_01_1.VOB");
        let decoded = Command::new(&ffmpeg)
            .args(["-v", "error", "-xerror", "-i"])
            .arg(&vob)
            .args(["-f", "null", "-"])
            .output()?;
        assert!(
            decoded.status.success() && decoded.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&decoded.stderr)
        );
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    result
}

/// A clip that needs a transcode (an MP4) butted on to an MPEG-2 clip: it is transcoded on its own and joined, so
/// the title plays both.
#[test]
fn joins_a_clip_that_needs_a_transcode() -> Result<(), Box<dyn Error>> {
    let fixtures = fixtures();
    let (m2v, mp4) = (fixtures.join("ntsc.m2v"), fixtures.join("h264_aac.mp4"));
    let (Some(ffmpeg), Some(_)) = (ffmpeg(), ffprobe()) else {
        println!("skipped: ffmpeg or fixtures not found");
        return Ok(());
    };
    if !m2v.is_file() || !mp4.is_file() {
        println!("skipped: ffmpeg or fixtures not found");
        return Ok(());
    }
    let _guard = FIXTURE_LOCK.lock().map_err(|_| "fixture lock poisoned")?;

    let mut project = Project::default();
    project.settings.kind = DiscKind::Dvd;
    project.settings.standard = VideoStandard::Ntsc;
    let first = project.add_asset(&m2v)?;
    let second = project.add_asset(&mp4)?;
    let timeline = project.add_timeline(first, Some("Mixed".to_string()))?;
    let _ = project.append_timeline_video(timeline, second, Tick(599 * 8_475_667_200))?;

    let dir = temp_dir("mixed_clips");
    let _ = fs::remove_dir_all(&dir);
    let result = (|| -> Result<(), Box<dyn Error>> {
        let report = build_video_ts(&project, &dir)?;
        let title = report.titles.first().ok_or("missing report title")?;
        assert_eq!(title.chapters, 2);
        // 599 frames, then six seconds of the MP4 at the disc's 29.97 frames a second (about 180 frames).
        let frames = i64::from(title.duration_90k) / 3003;
        assert!((770..=790).contains(&frames), "{frames} frames");

        let vob = dir.join("VIDEO_TS").join("VTS_01_1.VOB");
        let decoded = Command::new(&ffmpeg)
            .args(["-v", "error", "-xerror", "-i"])
            .arg(&vob)
            .args(["-f", "null", "-"])
            .output()?;
        assert!(
            decoded.status.success() && decoded.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&decoded.stderr)
        );
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    result
}

/// M6.963: the sound of a converted video is made only for a title that plays it. A title with another sound got it all
/// the same (1.4 GB for two hours), and the build stopped at sound DiscCraft cannot decode (DTS) that nothing plays.
#[test]
fn the_sound_of_a_video_is_made_only_when_it_is_played() -> Result<(), Box<dyn Error>> {
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };
    let dir = disccraft_test_support::TempDir::new("dvd-own-sound")?;
    let sources = dir.join("sources");
    fs::create_dir_all(&sources)?;
    let make = |name: &str, codec: &str| -> Result<PathBuf, Box<dyn Error>> {
        let path = sources.join(name);
        let args = [
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x240:r=30000/1001:d=2",
            "-f",
            "lavfi",
            "-i",
            "sine=440:r=48000:d=2",
            "-ac",
            "2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-strict",
            "-2",
            "-c:a",
            codec,
        ];
        run_success(&ffmpeg, &args, &path)?;
        Ok(path)
    };
    let other = sources.join("other.ac3");
    let tone = [
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "sine=880:r=48000:d=2",
    ];
    run_success(
        &ffmpeg,
        &[&tone[..], &["-ac", "2", "-c:a", "ac3"]].concat(),
        &other,
    )?;
    let files = |cache: &Path, extension: &str| -> Result<Vec<String>, Box<dyn Error>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(cache)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if name.ends_with(extension) {
                names.push(name);
            }
        }
        Ok(names)
    };
    let build = |project: &Project, out: &str, cache: &Path| -> Result<Vec<u8>, Box<dyn Error>> {
        let out = dir.join(out);
        let _ = disccraft_dvd::build_video_ts_with(project, &out, cache, &mut |_, _| {})?;
        let titles = project.timelines.len();
        let title = format!("VTS_{titles:02}_1.VOB");
        Ok(fs::read(out.join("VIDEO_TS").join(title))?)
    };

    // DTS beside the picture, and a track of another file.
    let cache = dir.join("dts-cache");
    let mut project = Project::default();
    let video = project.add_asset(&make("dts.mkv", "dca")?)?;
    let sound = project.add_asset(&other)?;
    let timeline = project.add_timeline(video, None)?;
    let found = project.timeline_mut(timeline).ok_or("no timeline")?;
    found.audio.push(AudioTrack::of(sound));
    let _ = build(&project, "dts", &cache)?;
    assert_eq!(files(&cache, ".wav")?, Vec::<String>::new());

    // Sound that could be made is not, and the transcode does not look whole to a version that takes it for one. Two
    // titles of one video, both with the track.
    let cache = dir.join("cache");
    let mut project = Project::default();
    let video = project.add_asset(&make("pcm.mkv", "pcm_s16le")?)?;
    let sound = project.add_asset(&other)?;
    let mut timeline = TimelineId(0);
    for _ in 0..2 {
        timeline = project.add_timeline(video, None)?;
        let found = project.timeline_mut(timeline).ok_or("no timeline")?;
        found.audio.push(AudioTrack::of(sound));
    }
    let _ = build(&project, "with-track", &cache)?;
    let pictures = files(&cache, ".m2v")?;
    let key = pictures.first().and_then(|name| name.split_once('.'));
    let (key, _) = key.ok_or("no picture in the cache")?;
    let file = |extension: &str| cache.join(format!("{key}.{extension}"));
    assert!(!file("wav").exists() && !file("ok").exists());
    assert!(file("video.ok").is_file());
    // Built again, the picture is the one made before.
    let made = fs::metadata(file("m2v"))?.modified()?;
    let _ = build(&project, "with-track-again", &cache)?;
    assert_eq!(fs::metadata(file("m2v"))?.modified()?, made);

    // The second title without the track plays the video's own sound: made now, beside the same picture, and the disc is
    // the one a new cache gives.
    let found = project.timeline_mut(timeline).ok_or("no timeline")?;
    found.audio.clear();
    let own = build(&project, "own", &cache)?;
    assert_eq!(fs::metadata(file("m2v"))?.modified()?, made);
    assert!(file("wav").is_file() && file("ok").is_file() && !file("video.ok").exists());
    assert_eq!(own, build(&project, "own-anew", &dir.join("new-cache"))?);
    Ok(())
}

fn run_dvd_test(
    project: &Project,
    dir: &Path,
    ffprobe: &Path,
    expected_codecs: &[&str],
) -> Result<(), Box<dyn Error>> {
    let report = build_video_ts(project, dir)?;
    let video_ts = dir.join("VIDEO_TS");

    for name in [
        "VIDEO_TS.IFO",
        "VIDEO_TS.BUP",
        "VTS_01_0.IFO",
        "VTS_01_0.BUP",
        "VTS_01_1.VOB",
    ] {
        check_file(&video_ts.join(name))?;
    }

    let vmgi_data = fs::read(video_ts.join("VIDEO_TS.IFO"))?;
    let vmgi = read_vmgi(&vmgi_data)?;
    if vmgi.titles.len() != 1 {
        return Err(format!("expected one VMG title, got {}", vmgi.titles.len()).into());
    }
    let title = vmgi.titles.first().ok_or("missing VMG title")?;
    if title.chapters != 3 {
        return Err(format!("expected 3 chapters, got {}", title.chapters).into());
    }

    let vtsi_data = fs::read(video_ts.join("VTS_01_0.IFO"))?;
    let vtsi = read_vtsi(&vtsi_data)?;
    let cells = vtsi.pgcs.first().map_or(0, |pgc| pgc.cells.len());
    if cells != 3 {
        return Err(format!("expected 3 cells, got {cells}").into());
    }

    if report.titles.len() != 1 {
        return Err(format!("expected one report title, got {}", report.titles.len()).into());
    }
    let report_title = report.titles.first().ok_or("missing report title")?;
    if report_title.chapters != 3 {
        return Err(format!("expected report chapters 3, got {}", report_title.chapters).into());
    }

    let expected = i64::from(20) * 90_000;
    let got = i64::from(report_title.duration_90k);
    let diff = got
        .checked_sub(expected)
        .and_then(|x| x.checked_abs())
        .ok_or("duration overflow")?;
    if diff > 45_000 {
        return Err(format!("duration {got} is not within 0.5 s of {expected}").into());
    }

    let stdout = probe_codecs(ffprobe, &video_ts.join("VTS_01_1.VOB"))?;
    for codec in expected_codecs {
        expect_contains(&stdout, codec)?;
    }

    Ok(())
}

fn build_project(video: &Path, audio: &Path) -> Result<Project, Box<dyn Error>> {
    let mut project = Project::default();
    project.settings.kind = DiscKind::Dvd;
    project.settings.standard = VideoStandard::Ntsc;

    let video_asset = project.add_asset(video)?;
    let audio_asset = project.add_asset(audio)?;
    let timeline = project.add_timeline(video_asset, Some("NTSC".to_string()))?;

    project.add_chapter(
        timeline,
        Tick(5 * TICKS_PER_SECOND),
        Some("Chapter 2".to_string()),
    )?;
    project.add_chapter(
        timeline,
        Tick(10 * TICKS_PER_SECOND),
        Some("Chapter 3".to_string()),
    )?;

    let timeline = project.timeline_mut(timeline).ok_or("missing timeline")?;
    timeline.audio.push(AudioTrack {
        more: Vec::new(),
        asset: audio_asset,
        stream: 0,
        language: "ja".to_string(),
        start: 0,
        trim_start: 0,
        trim_end: None,
    });

    Ok(project)
}

fn probe_codecs(ffprobe: &Path, vob: &Path) -> Result<String, Box<dyn Error>> {
    let output = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "csv=p=0",
        ])
        .arg(vob)
        .output()?;

    if !output.stderr.is_empty() {
        return Err(format!(
            "ffprobe stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    if !output.status.success() {
        return Err("ffprobe failed".into());
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn create_m2v(ffmpeg: &Path, path: &Path) -> Result<(), Box<dyn Error>> {
    run_success(
        ffmpeg,
        &[
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=720x480:rate=30000/1001",
            "-t",
            "20",
            "-vf",
            "setfield=tff",
            "-c:v",
            "mpeg2video",
            "-pix_fmt",
            "yuv420p",
            "-b:v",
            "6000k",
            "-maxrate",
            "8000k",
            "-bufsize",
            "1835k",
            "-g",
            "15",
            "-bf",
            "2",
            "-flags",
            "+cgop+ilme+ildct",
            "-sc_threshold",
            "1000000000",
            "-aspect",
            "4:3",
            "-f",
            "mpeg2video",
        ],
        path,
    )
}

fn create_ac3(ffmpeg: &Path, path: &Path) -> Result<(), Box<dyn Error>> {
    run_success(
        ffmpeg,
        &[
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=1000:sample_rate=48000",
            "-t",
            "20",
            "-ac",
            "2",
            "-c:a",
            "ac3",
            "-b:a",
            "192k",
        ],
        path,
    )
}

fn create_wav(ffmpeg: &Path, path: &Path) -> Result<(), Box<dyn Error>> {
    run_success(
        ffmpeg,
        &[
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            "20",
            "-ac",
            "2",
            "-c:a",
            "pcm_s16le",
        ],
        path,
    )
}

fn run_success(cmd: &Path, args: &[&str], output_path: &Path) -> Result<(), Box<dyn Error>> {
    let output = Command::new(cmd).args(args).arg(output_path).output()?;
    if !output.status.success() {
        return Err(format!(
            "{} failed: {}",
            cmd.display(),
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(())
}

fn temp_dir(name: &str) -> PathBuf {
    env::temp_dir().join(format!("disccraft-dvd-{}-{}", std::process::id(), name))
}

fn check_file(path: &Path) -> Result<(), Box<dyn Error>> {
    if path.is_file() {
        Ok(())
    } else {
        Err(format!("missing file {}", path.display()).into())
    }
}

fn expect_contains(haystack: &str, needle: &str) -> Result<(), Box<dyn Error>> {
    if haystack.contains(needle) {
        Ok(())
    } else {
        Err(format!("expected {needle:?} in ffprobe output {haystack:?}").into())
    }
}

/// M6.376: why a video is converted for a Blu-ray title rather than going on as it is: the first thing that does
/// not fit (H.264 level 5.1, HEVC, another size, interlaced on a progressive format), and nothing for one that fits.
#[test]
fn a_blu_ray_conversion_says_why() -> Result<(), Box<dyn Error>> {
    use disccraft_dvd::{BdMismatch, BdVideoFormat, bd_mismatch};
    use disccraft_project::BdVideo;
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return Ok(());
    };
    let _guard = FIXTURE_LOCK.lock().map_err(|_| "fixture lock poisoned")?;
    let fixtures = fixtures();
    fs::create_dir_all(&fixtures)?;
    let make = |name: &str, codec: &[&str]| -> Result<PathBuf, Box<dyn Error>> {
        let path = fixtures.join(name);
        if !path.is_file() {
            let made = Command::new(&ffmpeg)
                .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
                .arg("testsrc2=size=1920x1080:rate=24000/1001")
                .args(["-t", "1", "-pix_fmt", "yuv420p"])
                .args(codec)
                .arg(&path)
                .status()?;
            assert!(made.success(), "ffmpeg could not make {name}");
        }
        Ok(path)
    };
    let p23 = BdVideoFormat::of_video(BdVideo::Hd1080p23).ok_or("no format")?;
    let fits = make(
        "why_fits.mkv",
        &["-c:v", "libx264", "-profile:v", "high", "-level", "4.1"],
    )?;
    let level = make(
        "why_level51.mkv",
        &["-c:v", "libx264", "-profile:v", "high", "-level", "5.1"],
    )?;
    let hevc = make(
        "why_hevc.mkv",
        &["-c:v", "libx265", "-x265-params", "log-level=error"],
    )?;
    assert_eq!(bd_mismatch(&fits, p23), None);
    assert_eq!(bd_mismatch(&level, p23), Some(BdMismatch::Level(51)));
    assert_eq!(bd_mismatch(&hevc, p23), Some(BdMismatch::Codec));
    // The same file on a 720p disc: another size. Interlaced H.264 on a progressive disc.
    let p720 = BdVideoFormat::of_video(BdVideo::Hd720p23).ok_or("no format")?;
    assert_eq!(bd_mismatch(&fits, p720), Some(BdMismatch::Size(1920, 1080)));
    let interlaced = fixtures.join("h264_1080i.mkv");
    if interlaced.is_file() {
        assert_eq!(bd_mismatch(&interlaced, p23), Some(BdMismatch::Scan(true)));
    }
    Ok(())
}
