//! M6.1095: what is made at the same time on the pictures' threads ([`crate::picture::picture_pool`], in the tests two, the
//! fewest there can be) comes to an end.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};

use crate::menu_video::MenuVideo;
use crate::slideshow::{Motion, SlideFit, SlideInput, SlideTransition, Transition};
use crate::{Standard, TranscodeOptions};

/// How long the work of a test may take: many times what a slow PC takes for it.
const LIMIT: Duration = Duration::from_secs(120);

type Job = Box<dyn FnOnce() + Send>;

/// Runs `jobs` at the same time, each on a thread of its own, and fails when they do not all come to their end.
fn all_end(jobs: Vec<Job>) {
    let (done, ended) = mpsc::channel();
    let count = jobs.len();
    for job in jobs {
        let done = done.clone();
        let _ = std::thread::spawn(move || {
            job();
            let _ = done.send(());
        });
    }
    drop(done);
    for number in 0..count {
        let end = ended.recv_timeout(LIMIT);
        assert_eq!(end, Ok(()), "{number} of {count} came to their end");
    }
}

fn options() -> TranscodeOptions {
    TranscodeOptions {
        standard: Standard::Ntsc,
        video_bitrate: 4_000_000,
        ..TranscodeOptions::default()
    }
}

/// A DVD's slideshow of `images`, one of two slides moving, 12 frames each.
fn show(images: Vec<PathBuf>, out: PathBuf) -> Job {
    Box::new(move || {
        let slides: Vec<SlideInput> = images
            .into_iter()
            .enumerate()
            .map(|(number, image)| SlideInput {
                image,
                seconds: 0.4,
                fit: SlideFit::ScaleAndMatte,
                transition: None,
                motion: (number % 2 == 1).then_some(Motion {
                    pan: (1, 0),
                    zoom: 1,
                }),
                opaque: false,
                held: false,
            })
            .collect();
        let transition = Transition {
            kind: SlideTransition::CrossDissolve,
            seconds: 0.2,
        };
        let (video, audio) = (out.with_extension("m2v"), out.with_extension("wav"));
        let made = crate::slideshow::render_slideshow(
            &slides,
            transition,
            &[],
            false,
            &video,
            &audio,
            &options(),
            &mut |_| {},
        );
        assert_eq!(made.unwrap().frames, slides.len() as u64 * 12);
    })
}

/// Four photos of different greys.
fn photos(dir: &Path) -> Vec<PathBuf> {
    (0..4u8)
        .map(|number| {
            let path = dir.join(format!("{number}.png"));
            let file = std::fs::File::create(&path).unwrap();
            let encoder = png::Encoder::new(std::io::BufWriter::new(file), 160, 120);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[60 * number; 160 * 120]).unwrap();
            path
        })
        .collect()
}

/// An MPEG-2 video of `frames` frames.
fn video(path: &Path, frames: u8) {
    let mut encoder = Encoder::new(EncoderConfig {
        standard: disccraft_mpeg2venc::Standard::Ntsc,
        gop_size: 15,
        bitrate: 6_000_000,
        max_bitrate: 8_000_000,
        wide: false,
        format: Format::Sd,
        pulldown: false,
    })
    .unwrap();
    let mut stream = Vec::new();
    for frame in 0..frames {
        let picture = disccraft_mpeg2venc::Frame420 {
            width: 720,
            height: 480,
            y: (0..720 * 480usize)
                .map(|at| 16 + ((at * 7 + at / 720 * 13 + usize::from(frame) * 5) % 200) as u8)
                .collect(),
            cb: vec![128; 360 * 240],
            cr: vec![128; 360 * 240],
        };
        stream.extend(encoder.encode_frame(&picture).unwrap());
    }
    stream.extend(encoder.finish());
    std::fs::write(path, &stream).unwrap();
}

/// More shows at a time than there are threads: a DVD with several is built, one for every core. Each had a thread for as
/// long as it was made and waited there for its slides, which are opened on the same threads, so that none was.
#[test]
fn several_shows_are_made_at_once() {
    let dir = disccraft_test_support::TempDir::new("transcode-shows-at-once").unwrap();
    let photos = photos(dir.path());
    let jobs = (0..5).map(|number| {
        let out = dir.path().join(format!("show{number}"));
        show(photos.clone(), out)
    });
    all_end(jobs.collect());
}

/// Shows, titles (videos, and a photo as one) and a moving menu at the same time, as when a disc is built while what was
/// added to the project is converted.
#[test]
fn shows_titles_and_menus_are_made_at_once() {
    let dir = disccraft_test_support::TempDir::new("transcode-all-at-once").unwrap();
    let photos = photos(dir.path());
    let film = dir.path().join("film.m2v");
    video(&film, 30);
    let mut jobs: Vec<Job> = Vec::new();
    for number in 0..3 {
        let out = dir.path().join(format!("show{number}"));
        jobs.push(show(photos.clone(), out));
        for (kind, source) in [("film", &film), ("photo", &photos[1])] {
            let out = dir.path().join(format!("{kind}{number}.m2v"));
            let source = source.clone();
            jobs.push(Box::new(move || {
                let made = crate::transcode_video(&source, &out, &options(), &mut |_| {});
                assert!(made.unwrap() >= 30);
            }));
        }
        let film = film.clone();
        jobs.push(Box::new(move || {
            let mut pictures = |take: &mut crate::TakePicture<'_>| {
                let mut video = MenuVideo::dvd(&film, Standard::Ntsc, false)?;
                (0..30).try_for_each(|index| {
                    let rgb = video.frame(index)?.rgb()?;
                    let picture = disccraft_mpeg2venc::rgb_to_frame420(720, 480, &rgb).unwrap();
                    take(index, &picture)
                })
            };
            let made = crate::encode_frames(30, &mut pictures, None, &options());
            assert!(!made.unwrap().is_empty());
        }));
    }
    all_end(jobs);
}
