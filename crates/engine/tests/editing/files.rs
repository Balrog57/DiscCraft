//! The media the sessions import, made here: two DVD-ready videos of known lengths, two sounds, two pictures, subtitles,
//! a colour set and a layered menu.

use std::path::{Path, PathBuf};

use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
use disccraft_mpeg2venc::{Frame420, Standard};
use disccraft_photo::{PsdLayer, write_layered_psd};
use disccraft_psmux::{es, mux, sink::MemorySink};

/// An elementary stream of `pictures` flat pictures, a GOP every 12.
fn video(pictures: usize, luma: u8) -> Vec<u8> {
    let mut encoder = Encoder::new(EncoderConfig {
        standard: Standard::Ntsc,
        gop_size: 12,
        bitrate: 2_000_000,
        max_bitrate: 4_000_000,
        wide: false,
        format: Format::Sd,
        pulldown: false,
    })
    .unwrap();
    let frame = Frame420 {
        width: 720,
        height: 480,
        y: vec![luma; 720 * 480],
        cb: vec![128; 360 * 240],
        cr: vec![128; 360 * 240],
    };
    let mut stream = Vec::new();
    for _ in 0..pictures {
        stream.extend(encoder.encode_frame(&frame).unwrap());
    }
    stream.extend(encoder.finish());
    stream
}

/// A program stream as a DVD holds it: `pictures` flat pictures, and `frames` frames (32 ms each) of silence in Dolby
/// Digital.
fn video_with_sound(pictures: usize, frames: usize) -> Vec<u8> {
    let video = video(pictures, 60);
    let sound = disccraft_ac3enc::silent_frame(2, false, 192)
        .unwrap()
        .repeat(frames);
    // (A title starts 0.3 s in, the first pictures being sent before.)
    let parsed = es::mpeg2v::parse_video(&video, 8_100_000).unwrap();
    let start = parsed.pictures[0].pts;
    let mut out = MemorySink::default();
    mux::mux_vobs(
        &mux::MuxInput {
            video: &parsed,
            video_data: &video,
            audio: vec![mux::AudioSource::Ac3 {
                stream: &es::ac3::parse_ac3(&sound, start).unwrap(),
                data: &sound,
            }],
            audio_start_pts: start,
            subpictures: Vec::new(),
            cell_starts: vec![0],
            vob_id: 1,
            ntsc: true,
        },
        &mut out,
    )
    .unwrap();
    out.sectors.concat()
}

/// `seconds` of silence, 16 bits stereo at 48 kHz.
fn sound(seconds: u32) -> Vec<u8> {
    let bytes = 48_000 * 4 * seconds;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&48_000_u32.to_le_bytes());
    wav.extend_from_slice(&(48_000_u32 * 4).to_le_bytes());
    wav.extend_from_slice(&4_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&bytes.to_le_bytes());
    wav.resize(wav.len() + bytes as usize, 0);
    wav
}

fn picture(path: &Path, (width, height): (u32, u32), shift: u32) {
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    let pixels: Vec<u8> = (0..width * height * 3)
        .map(|n| ((n + shift) % 251) as u8)
        .collect();
    writer.write_image_data(&pixels).unwrap();
}

/// A 720 x 480 menu of two buttons, each a bar.
fn menu(path: &Path) {
    let (w, h) = (720_usize, 480_usize);
    let bar = |top: usize| {
        let mut rgba = vec![0_u8; w * h * 4];
        for y in top..top + 40 {
            for x in 100..300 {
                let at = (y * w + x) * 4;
                rgba[at..at + 4].copy_from_slice(&[240, 200, 40, 255]);
            }
        }
        rgba
    };
    let button = |name: &str, top: usize| PsdLayer::Group {
        name: format!("(+) {name}"),
        id: None,
        children: vec![PsdLayer::Raster {
            name: "bar".to_owned(),
            rgba: bar(top),
            visible: true,
        }],
    };
    write_layered_psd(
        path,
        720,
        480,
        &[
            PsdLayer::Raster {
                name: "Background".to_owned(),
                rgba: [0, 0, 80, 255].repeat(w * h),
                visible: true,
            },
            button("Play", 200),
            button("Next", 300),
        ],
    )
    .unwrap();
}

/// Writes the files into `dir`.
pub fn write(dir: &Path) -> Vec<PathBuf> {
    let at = |name: &str| dir.join(name);
    std::fs::write(at("long.m2v"), video(120, 90)).unwrap();
    std::fs::write(at("short.m2v"), video(50, 150)).unwrap();
    // (Its sound goes on a little longer than its pictures, as sound often does.)
    std::fs::write(at("talk.vob"), video_with_sound(60, 64)).unwrap();
    std::fs::write(at("music.wav"), sound(3)).unwrap();
    std::fs::write(at("voice.wav"), sound(1)).unwrap();
    picture(&at("wide.png"), (320, 180), 0);
    picture(&at("tall.png"), (90, 200), 77);
    std::fs::write(
        at("subtitles.srt"),
        "1\n00:00:00,500 --> 00:00:01,200\nHello\n\n2\n00:00:01,500 --> 00:00:02,500\nSecond line\n\n\
         3\n00:00:02,800 --> 00:00:03,900\nThird\n",
    )
    .unwrap();
    std::fs::write(
        at("colors.json"),
        r##"{"format": "disccraft.subtitleColorSet", "groups": [
            {"fill": [255, 255, 0], "stroke": [0, 0, 0]},
            {"fill": [255, 0, 0], "stroke": [0, 0, 0]},
            {"fill": [0, 0, 255], "stroke": [0, 0, 0]}]}"##,
    )
    .unwrap();
    menu(&at("menu.psd"));
    [
        "long.m2v",
        "short.m2v",
        "talk.vob",
        "music.wav",
        "voice.wav",
        "wide.png",
        "tall.png",
        "subtitles.srt",
        "colors.json",
        "menu.psd",
    ]
    .map(at)
    .to_vec()
}
