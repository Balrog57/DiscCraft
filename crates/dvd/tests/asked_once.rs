//! M6.1011: what the estimate of a disc, its check and the transcode status find out about the media files is known for
//! as long as the files stay as they are: a project of 300 files had them read 230 thousand times, four gigabytes, after
//! every edit, and without a media cache (the command line, the MCP server) a hundred gigabytes.

use std::error::Error;
use std::path::{Path, PathBuf};

use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
use disccraft_project::{AudioTrack, Project};
use disccraft_psmux::mux::{MuxInput, mux_vobs};

/// `frames` NTSC pictures, each of one shade, with a GOP every 15.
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
    let mut stream = Vec::new();
    for frame in 0..frames {
        stream.extend(encoder.encode_frame(&disccraft_mpeg2venc::Frame420 {
            width: 720,
            height: 480,
            y: vec![u8::try_from(40 + frame % 100)?; 720 * 480],
            cb: vec![128; 360 * 240],
            cr: vec![128; 360 * 240],
        })?);
    }
    stream.extend(encoder.finish());
    Ok(stream)
}

/// `stream` as a program stream.
fn packed(stream: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let parsed = disccraft_psmux::es::parse_video(stream, 27_000_000)?;
    let mut sink = disccraft_psmux::sink::MemorySink::default();
    let _ = mux_vobs(
        &MuxInput {
            video: &parsed,
            video_data: &stream.to_vec(),
            audio: Vec::new(),
            audio_start_pts: 27_000_000,
            subpictures: Vec::new(),
            cell_starts: vec![0],
            vob_id: 1,
            ntsc: true,
        },
        &mut sink,
    )?;
    Ok(sink.sectors.concat())
}

/// A WAV file of `seconds` of silence of `rate` samples a second, stereo.
fn wav(seconds: u32, rate: u32) -> Vec<u8> {
    let size = seconds * rate * 4;
    let mut data = b"RIFF".to_vec();
    data.extend((36 + size).to_le_bytes());
    data.extend(b"WAVEfmt ");
    data.extend(16_u32.to_le_bytes());
    data.extend([1_u16, 2].map(u16::to_le_bytes).concat());
    data.extend([rate, rate * 4].map(u32::to_le_bytes).concat());
    data.extend([4_u16, 16].map(u16::to_le_bytes).concat());
    data.extend(b"data");
    data.extend(size.to_le_bytes());
    data.resize(44 + size as usize, 0);
    data
}

/// What the window asks of `project` after an edit, in words.
fn answers(project: &Project) -> String {
    let stops = disccraft_dvd::build_stops(project);
    let texts: Vec<String> = stops.into_iter().map(|stop| stop.text).collect();
    format!(
        "{:?}\n{:?}\n{:?}\n{:?}\n{:?}",
        disccraft_dvd::estimate(project),
        texts,
        disccraft_dvd::undecodable_videos(project),
        disccraft_dvd::timeline_rates(project),
        disccraft_dvd::transcode_status(project, None),
    )
}

/// Puts zeros in `file`, which looks the same as before from outside: its size and its time.
fn empty_it(file: &Path) -> Result<(), Box<dyn Error>> {
    let metadata = std::fs::metadata(file)?;
    let opened = std::fs::OpenOptions::new().write(true).open(file)?;
    opened.set_len(0)?;
    opened.set_len(metadata.len())?;
    opened.set_modified(metadata.modified()?)?;
    Ok(())
}

#[test]
fn a_file_is_not_read_again_for_the_same_question() -> Result<(), Box<dyn Error>> {
    let dir = disccraft_test_support::TempDir::new("asked-once")?;
    let stream = video(60)?;
    let mut project = Project::default();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut add = |project: &mut Project, name: String, data: &[u8]| {
        let file = dir.join(name);
        std::fs::write(&file, data)?;
        files.push(file.clone());
        Ok::<_, Box<dyn Error>>(project.add_asset(&file)?)
    };
    // More videos than are kept open (12 and 12), each with a sound: one that goes on the disc as it is, or one that is
    // converted.
    let program = packed(&stream)?;
    for number in 0..24_u32 {
        let video = if number % 2 == 0 {
            add(&mut project, format!("film{number}.m2v"), &stream)?
        } else {
            add(&mut project, format!("film{number}.mpg"), &program)?
        };
        let rate = if number % 3 == 0 { 44_100 } else { 48_000 };
        let sound = add(&mut project, format!("sound{number}.wav"), &wav(2, rate))?;
        let timeline = project.add_timeline(video, None)?;
        let found = project.timeline_mut(timeline).ok_or("no timeline")?;
        found.audio.push(AudioTrack {
            asset: sound,
            language: String::new(),
            stream: 0,
            start: 0,
            trim_start: 0,
            trim_end: None,
            more: Vec::new(),
        });
        // (A preset of its own converts every fourth one.)
        if number % 4 == 0 {
            let asset = project.assets.get_mut(&video).ok_or("no video")?;
            asset.transcode_kbps = Some(4_000);
        }
    }
    let before = answers(&project);
    assert!(before.starts_with("Ok("), "{before}");
    assert!(before.contains("Unneeded"), "{before}");
    assert!(before.contains("Untranscoded"), "{before}");

    for file in &files {
        empty_it(file)?;
    }
    assert!(answers(&project) == before, "{}", answers(&project));

    // A file that has changed is looked into.
    std::fs::write(files.first().ok_or("no file")?, b"no video")?;
    assert!(answers(&project) != before);
    Ok(())
}
