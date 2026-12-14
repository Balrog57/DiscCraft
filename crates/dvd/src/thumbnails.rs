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
                .on_a_disc_of(crate::prepare::disc_rate(project.settings.standard))
                .with_same_times();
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
    /// How many of the disc's frames one play of it is ([`frames_of`]).
    frames: u64,
    /// The disc's frames a second (numerator, denominator).
    rate: (u32, u32),
    /// M6.958: whether the two fields of a disc's frame are two moments of it, as a title's are.
    fields: bool,
    /// How many seconds after a field's time its picture is asked for.
    late: f64,
}

/// Every thumbnail's picture in a frame of the disc, and in the frame's second field where any is another there.
pub(crate) type InFields = (Vec<ThumbnailFrame>, Option<Vec<ThumbnailFrame>>);

/// Whether the video of `thumbnail`, playing from its still picture on, is over before `seconds` and starts again.
pub(crate) fn starts_again(
    project: &Project,
    thumbnail: &disccraft_project::MenuThumbnail,
    seconds: f64,
) -> bool {
    let source = &thumbnail.source;
    let Some(asset) = project.assets.get(&source.asset).filter(|_| !source.still) else {
        return false;
    };
    let probe = disccraft_transcode::probe_video(&asset.media_file());
    let whole = probe.map_or(0.0, |video| video.seconds);
    let end = source.end.map_or(whole, |end| end.seconds().min(whole));
    end - source.start.seconds().max(0.0) < seconds
}

/// The most thumbnails played with a decoder of their own (one of 1080p holds some tens of MB).
const OWN_DECODERS: usize = 12;

impl MovingThumbnails {
    /// Opens the videos of `menu`'s thumbnails for a disc of `rate` (numerator, denominator) frames a second, each two
    /// fields when `interlaced` (a video that cannot be read leaves its thumbnail still and empty).
    pub(crate) fn open(project: &Project, menu: &Menu, rate: (u32, u32), interlaced: bool) -> Self {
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
                let reader = open(&asset.media_file())
                    .ok()?
                    .on_a_disc_of(rate)
                    .with_same_times();
                let start = thumbnail.source.start.seconds().max(0.0);
                // Only the part the timeline plays (M6.863).
                let whole = reader.duration_seconds();
                let end = thumbnail
                    .source
                    .end
                    .map_or(whole, |end| end.seconds().min(whole));
                Some(MovingThumbnail {
                    button: thumbnail.button,
                    fields: interlaced && reader.has_two_moments(rate),
                    late: reader.field_lateness(),
                    reader,
                    least: (u32::from(thumbnail.rect.w), u32::from(thumbnail.rect.h)),
                    start,
                    frames: frames_of(end - start, rate),
                    rate,
                })
            })
            .collect();
        Self { thumbnails, stills }
    }

    /// Whether the two fields of a frame show two moments of any of them.
    pub(crate) fn has_fields(&self) -> bool {
        self.thumbnails.iter().any(|thumbnail| thumbnail.fields)
    }

    /// The thumbnails' pictures in each of the menu's frames `indexes`, in that order. The thumbnails are read beside
    /// each other, each a few pictures at a time.
    pub(crate) fn frames_at(&self, indexes: &[u64]) -> Vec<InFields> {
        let played: Vec<Vec<[Option<ThumbnailFrame>; 2]>> = self
            .thumbnails
            .par_iter()
            .map(|thumbnail| thumbnail.frames_at(indexes))
            .collect();
        let mut pictures: Vec<[Vec<ThumbnailFrame>; 2]> = indexes
            .iter()
            .map(|_| [self.stills.clone(), self.stills.clone()])
            .collect();
        for frames in played {
            for ([first, second], [one, other]) in pictures.iter_mut().zip(frames) {
                first.extend(one);
                second.extend(other);
            }
        }
        pictures
            .into_iter()
            .map(|[first, second]| {
                let moved = first != second;
                (first, moved.then_some(second))
            })
            .collect()
    }
}

impl MovingThumbnail {
    /// Its picture in the two fields of each of the menu's frames `indexes`; none where it cannot be read.
    fn frames_at(&self, indexes: &[u64]) -> Vec<[Option<ThumbnailFrame>; 2]> {
        let half = f64::from(self.rate.1) / f64::from(self.rate.0.max(1)) / 2.0;
        let times: Vec<f64> = indexes
            .iter()
            .flat_map(|index| {
                let frame = self.start + loop_time(*index, self.frames, self.rate);
                if self.fields {
                    vec![frame + self.late, frame + half + self.late]
                } else {
                    vec![frame]
                }
            })
            .collect();
        let mut pictures = self
            .reader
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
            });
        indexes
            .iter()
            .map(|_| {
                let first = pictures.next().flatten();
                let second = if self.fields {
                    pictures.next().flatten()
                } else {
                    first.clone()
                };
                [first, second]
            })
            .collect()
    }
}

/// How many frames of a disc of `rate` (numerator, denominator) frames a second a thumbnail plays that has `span`
/// seconds of its video to show, at least one. M6.957: a whole number of them, the nearest: gone back by the seconds, a
/// play that was not one was now a frame longer, now one shorter, and one that was showed now and then, by a rounding
/// of the seconds, the picture after its last.
fn frames_of(span: f64, (num, den): (u32, u32)) -> u64 {
    let frames = (span * f64::from(num) / f64::from(den.max(1))).round();
    // `as`: from 1 to 2^32.
    if frames >= 1.0 {
        frames.min(f64::from(u32::MAX)) as u64
    } else {
        1
    }
}

/// How far in its video a thumbnail that plays `frames` frames, again and again, is in the menu's frame `index`, in
/// seconds.
fn loop_time(index: u64, frames: u64, (num, den): (u32, u32)) -> f64 {
    // (Small numbers: the float holds them exactly.)
    let frame = index.checked_rem(frames).unwrap_or(0) as f64;
    frame * f64::from(den) / f64::from(num.max(1))
}

#[cfg(test)]
mod tests {
    use super::{MovingThumbnails, frames_of, loop_time, still_thumbnails};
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
        let moving = MovingThumbnails::open(&project, &menu, (30_000, 1001), false);
        let last: Vec<f64> = moving
            .frames_at(&[0, 5, 6])
            .iter()
            .filter_map(|(first, second)| {
                assert!(second.is_none());
                Some(luma(&first.iter().find(|found| found.button == 2)?.rgb))
            })
            .collect();
        near(last, &[188.0, 198.0, 188.0]);
        Ok(())
    }

    #[test]
    fn a_thumbnail_loops_back_to_its_poster_frame() {
        let (pal, ntsc) = ((25, 1), (30_000, 1001));
        // 13 s to play, then its start again.
        assert_eq!(frames_of(13.0, pal), 325);
        for (index, seconds) in [(0, 0.0), (125, 5.0), (324, 12.96), (325, 0.0), (327, 0.08)] {
            let found = loop_time(index, 325, pal);
            assert!((found - seconds).abs() < 1e-9, "{index}: {found}");
        }
        // A poster frame at the very end, or a broken length, stays still.
        for span in [0.0, -3.0, 0.01, f64::NAN, f64::NEG_INFINITY] {
            assert_eq!(frames_of(span, pal), 1, "{span}");
        }
        assert_eq!(frames_of(f64::INFINITY, pal), u64::from(u32::MAX));
        assert!(loop_time(70, 1, ntsc).abs() < 1e-9 && loop_time(70, 0, ntsc).abs() < 1e-9);
    }

    /// M6.957: every play of a button's video is as long as the others and has the same pictures, whether or not the
    /// video's length is a whole number of the disc's frames.
    #[test]
    fn every_play_of_a_thumbnail_is_the_same() {
        for rate in [(30_000, 1001), (25, 1), (24_000, 1001)] {
            let frame = f64::from(rate.1) / f64::from(rate.0);
            for pictures in [2_u64, 7, 10, 71, 449] {
                for more in [0.0, 1e-9, -1e-9, 0.02, 0.3, -0.3] {
                    let frames = frames_of((pictures as f64 + more) * frame, rate);
                    assert_eq!(frames, pictures, "{pictures} and {more} at {rate:?}");
                    for index in 0..3 * pictures + 2 {
                        let found = loop_time(index, frames, rate) / frame;
                        let expected = (index % pictures) as f64;
                        assert!(
                            (found - expected).abs() < 1e-6,
                            "{pictures} and {more} at {rate:?}: frame {index} shows {found}"
                        );
                    }
                }
            }
        }
    }
}
