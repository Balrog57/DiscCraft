//! The pictures of a menu's video thumbnails (Encore's `(%)` layers) on a disc: each thumbnail's still picture
//! (its chapter's poster frame), read from its video.

use crate::prepare::video_frames;
use disccraft_menu::ThumbnailPicture;
use disccraft_project::{Menu, Project};
use rayon::prelude::*;

/// One thumbnail's decoded picture (RGB24).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThumbnailFrame {
    /// The button's index.
    pub button: usize,
    /// The pixels.
    pub rgb: Vec<u8>,
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
}

impl ThumbnailFrame {
    /// The picture for the menu renderer.
    pub fn picture(&self) -> ThumbnailPicture<'_> {
        ThumbnailPicture {
            button: self.button,
            rgb: &self.rgb,
            width: self.width,
            height: self.height,
        }
    }
}

/// The still pictures of `menu`'s video thumbnails: the poster frame, or without one the chapter's first bright
/// (non-black) frame (Encore). A video that cannot be read leaves its thumbnail without a picture (the menu's own
/// pixels show there), as a missing picture should not stop a build.
pub fn still_thumbnails(project: &Project, menu: &Menu) -> Vec<ThumbnailFrame> {
    project
        .menu_thumbnails(menu, &|video| video_frames(project, video))
        .into_iter()
        .filter_map(|thumbnail| {
            if thumbnail.source.still {
                return still_frame(project, thumbnail.button, thumbnail.source.asset);
            }
            let asset = project.assets.get(&thumbnail.source.asset)?;
            let reader = disccraft_transcode::FrameReader::open(&asset.media_file())
                .ok()?
                .on_a_disc_of(crate::prepare::disc_rate(project.settings.standard));
            let start = thumbnail.source.start.seconds();
            let time = if thumbnail.source.poster {
                start
            } else {
                reader.first_bright_time(start).ok()?
            };
            // The picture without letterbox bars, stretched over the area (Encore).
            let least = (u32::from(thumbnail.rect.w), u32::from(thumbnail.rect.h));
            let (width, height, rgb) = reader.pictures(&[time], least).pop()?.ok()?;
            Some(ThumbnailFrame {
                button: thumbnail.button,
                rgb,
                width: usize::try_from(width).ok()?,
                height: usize::try_from(height).ok()?,
            })
        })
        .collect()
}

/// A still picture (a slideshow's first slide) for `button`'s thumbnail.
fn still_frame(
    project: &Project,
    button: usize,
    asset: disccraft_project::AssetId,
) -> Option<ThumbnailFrame> {
    let (rgb, width, height) = disccraft_menu::image_rgb(project, asset)?;
    Some(ThumbnailFrame {
        button,
        rgb,
        width,
        height,
    })
}

/// The renderer's view of `frames`.
pub(crate) fn pictures(frames: &[ThumbnailFrame]) -> Vec<ThumbnailPicture<'_>> {
    frames.iter().map(ThumbnailFrame::picture).collect()
}

/// The video thumbnails of a menu whose motion buttons play (Encore's モーションボタン): each one plays its video from
/// its still picture (the poster frame) to the video's end, then starts again from there. A still picture (a
/// slideshow's slide) stays.
pub(crate) struct MovingThumbnails {
    thumbnails: Vec<MovingThumbnail>,
    stills: Vec<ThumbnailFrame>,
}

struct MovingThumbnail {
    button: usize,
    /// M6.815: with a decoder of its own, so that the buttons of one video's chapters do not move one decoder back and
    /// forth for every frame. Past [`OWN_DECODERS`] the one all readers of the file share.
    reader: disccraft_transcode::FrameReader,
    /// The least its pictures are made, in pixels: its place in the menu.
    least: (u32, u32),
    /// Where it starts and loops back to, in seconds of its video.
    start: f64,
    /// How long one play is.
    span: f64,
}

/// The most thumbnails played with a decoder of their own (one of 1080p holds some tens of MB).
const OWN_DECODERS: usize = 12;

impl MovingThumbnails {
    /// Opens the videos of `menu`'s thumbnails for a disc of `rate` (numerator, denominator) frames a second (a video
    /// that cannot be read leaves its thumbnail still and empty).
    pub(crate) fn open(project: &Project, menu: &Menu, rate: (u32, u32)) -> Self {
        let all = project.menu_thumbnails(menu, &|video| video_frames(project, video));
        let stills = all
            .iter()
            .filter(|thumbnail| thumbnail.source.still)
            .filter_map(|thumbnail| still_frame(project, thumbnail.button, thumbnail.source.asset))
            .collect();
        let thumbnails = all
            .into_iter()
            .filter(|thumbnail| !thumbnail.source.still)
            .enumerate()
            .filter_map(|(index, thumbnail)| {
                let asset = project.assets.get(&thumbnail.source.asset)?;
                let open = if index < OWN_DECODERS {
                    disccraft_transcode::FrameReader::open_own
                } else {
                    disccraft_transcode::FrameReader::open
                };
                let reader = open(&asset.media_file()).ok()?.on_a_disc_of(rate);
                let start = thumbnail.source.start.seconds().max(0.0);
                // Only the part the timeline plays (M6.863).
                let whole = reader.duration_seconds();
                let end = thumbnail
                    .source
                    .end
                    .map_or(whole, |end| end.seconds().min(whole));
                let span = end - start;
                Some(MovingThumbnail {
                    button: thumbnail.button,
                    reader,
                    least: (u32::from(thumbnail.rect.w), u32::from(thumbnail.rect.h)),
                    start,
                    span,
                })
            })
            .collect();
        Self { thumbnails, stills }
    }

    /// The thumbnails' pictures at each of the moments `elapsed` (seconds into the menu), in that order. The thumbnails
    /// are read beside each other, each a few pictures at a time.
    pub(crate) fn frames_at(&self, elapsed: &[f64]) -> Vec<Vec<ThumbnailFrame>> {
        let played: Vec<Vec<Option<ThumbnailFrame>>> = self
            .thumbnails
            .par_iter()
            .map(|thumbnail| thumbnail.frames_at(elapsed))
            .collect();
        let mut moments: Vec<Vec<ThumbnailFrame>> =
            elapsed.iter().map(|_| self.stills.clone()).collect();
        for frames in played {
            for (moment, frame) in moments.iter_mut().zip(frames) {
                moment.extend(frame);
            }
        }
        moments
    }
}

impl MovingThumbnail {
    /// Its picture at each of the moments `elapsed`; none where it cannot be read.
    fn frames_at(&self, elapsed: &[f64]) -> Vec<Option<ThumbnailFrame>> {
        let times: Vec<f64> = elapsed
            .iter()
            .map(|elapsed| loop_time(self.start, self.span, *elapsed))
            .collect();
        self.reader
            .pictures(&times, self.least)
            .into_iter()
            .map(|picture| {
                let (width, height, rgb) = picture.ok()?;
                Some(ThumbnailFrame {
                    button: self.button,
                    rgb,
                    width: usize::try_from(width).ok()?,
                    height: usize::try_from(height).ok()?,
                })
            })
            .collect()
    }
}

/// The time in a thumbnail's video `elapsed` seconds into the menu: from `start`, looping back to it every `span`
/// seconds (a span too short to play stays on the start).
pub(crate) fn loop_time(start: f64, span: f64, elapsed: f64) -> f64 {
    // Shorter than about a frame: nothing to play.
    const MIN_SPAN: f64 = 0.04;
    if !span.is_finite() || span < MIN_SPAN || !elapsed.is_finite() || elapsed <= 0.0 {
        return start;
    }
    start + elapsed.rem_euclid(span)
}

#[cfg(test)]
mod tests {
    use super::{MovingThumbnails, loop_time, still_thumbnails};
    use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
    use disccraft_project::{Link, Project};

    /// An NTSC elementary stream of flat pictures of these lumas.
    fn video(lumas: impl Iterator<Item = u8>) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut encoder = Encoder::new(EncoderConfig {
            standard: disccraft_mpeg2venc::Standard::Ntsc,
            gop_size: 1,
            bitrate: 4_000_000,
            max_bitrate: 8_000_000,
            wide: false,
            format: Format::Sd,
            pulldown: false,
        })?;
        let mut stream = Vec::new();
        for luma in lumas {
            stream.extend(encoder.encode_frame(&disccraft_mpeg2venc::Frame420 {
                width: 720,
                height: 480,
                y: vec![luma; 720 * 480],
                cb: vec![128; 360 * 240],
                cr: vec![128; 360 * 240],
            })?);
        }
        stream.extend(encoder.finish());
        Ok(stream)
    }

    /// M6.863: a button's thumbnail shows the clip that plays at its chapter, trimmed and moved, and a moving one plays
    /// no more of its file than the timeline does.
    #[test]
    fn thumbnails_show_the_clips_that_play() -> Result<(), Box<dyn std::error::Error>> {
        let dir = disccraft_test_support::TempDir::new("clip-thumbnails")?;
        let (first, second) = (dir.path().join("a.m2v"), dir.path().join("b.m2v"));
        // Lighter by 2 a picture, the second file where the first is at its lightest.
        std::fs::write(&first, video((0..40).map(|n| 40 + 2 * n))?)?;
        std::fs::write(&second, video((0..40).map(|n| 140 + 2 * n))?)?;
        let mut project = Project::default();
        let (a, b) = (project.add_asset(&first)?, project.add_asset(&second)?);
        let timeline = project.add_timeline(a, None)?;
        let rate = project.settings.frame_rate();
        let found = project.timeline_mut(timeline).ok_or("no timeline")?;
        // a from its picture 10, all of it (30 frames); b behind 5 black frames, its pictures 20 to 30.
        found.more_video = vec![b];
        found.video_trims = vec![
            disccraft_project::ClipTrim {
                start: 10,
                end: None,
            },
            disccraft_project::ClipTrim {
                start: 20,
                end: Some(30),
            },
        ];
        found.video_gaps = vec![0, 5];
        let _ = project.add_chapter(timeline, rate.tick_of(20), None)?;
        let _ = project.add_chapter(timeline, rate.tick_of(35), None)?;
        project.set_poster_frame(timeline, 2, Some(rate.tick_of(39)))?;
        let menu = project.add_menu(None)?;
        for chapter in 0..3 {
            let link = Link::Timeline {
                id: timeline,
                chapter,
            };
            let area = Some(disccraft_project::Rect {
                x: 100,
                y: 60 + 120 * u16::try_from(chapter)?,
                w: 120,
                h: 90,
            });
            let button = project.add_button(menu, String::new(), area, link)?;
            project
                .menu_mut(menu)
                .and_then(|menu| menu.buttons.get_mut(button))
                .ok_or("no button")?
                .thumbnail = Some(disccraft_project::ThumbnailArea {
                x: 0,
                y: 0,
                w: 10_000,
                h: 10_000,
            });
        }
        let menu = project.menu(menu).ok_or("no menu")?.clone();
        // Video levels as full ones: (luma - 16) * 255 / 219.
        let luma = |rgb: &[u8]| -> f64 {
            let sum: f64 = rgb.iter().map(|byte| f64::from(*byte)).sum();
            sum / rgb.len().max(1) as f64 * 219.0 / 255.0 + 16.0
        };
        let near = |found: Vec<f64>, expected: &[f64]| {
            let close = found.len() == expected.len()
                && found.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1.6);
            assert!(close, "{found:?}, not {expected:?}");
        };
        // Pictures 10 and 30 of the first file, 24 of the second.
        let stills = still_thumbnails(&project, &menu);
        near(
            stills.iter().map(|frame| luma(&frame.rgb)).collect(),
            &[60.0, 100.0, 188.0],
        );
        // Moving: the last one's clip ends at picture 30, 6 pictures on; then 24 again.
        let frame = 1001.0 / 30_000.0;
        let moving = MovingThumbnails::open(&project, &menu, (30_000, 1001));
        let at: Vec<f64> = [0.1, 5.1, 6.1].iter().map(|n| n * frame).collect();
        let last: Vec<f64> = moving
            .frames_at(&at)
            .iter()
            .filter_map(|moment| Some(luma(&moment.iter().find(|found| found.button == 2)?.rgb)))
            .collect();
        near(last, &[188.0, 198.0, 188.0]);
        Ok(())
    }

    #[test]
    fn a_thumbnail_loops_back_to_its_poster_frame() {
        // From 7 s in a 20 s video: 13 s to play, then 7 s again.
        assert!((loop_time(7.0, 13.0, 0.0) - 7.0).abs() < 1e-9);
        assert!((loop_time(7.0, 13.0, 5.0) - 12.0).abs() < 1e-9);
        assert!((loop_time(7.0, 13.0, 12.9) - 19.9).abs() < 1e-9);
        assert!((loop_time(7.0, 13.0, 13.1) - 7.1).abs() < 1e-9);
        // A poster frame at the very end, or a broken length, stays still.
        assert!((loop_time(20.0, 0.0, 5.0) - 20.0).abs() < 1e-9);
        assert!((loop_time(3.0, f64::NAN, 5.0) - 3.0).abs() < 1e-9);
    }
}
