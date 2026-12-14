//! M6.804: the pictures of one play of a moving menu, drawn: the frames of its background with its buttons over them,
//! for the encoders of a DVD's menus and of a Blu-ray disc's.

use std::ops::Range;
use std::path::Path;

use disccraft_menu::{MenuPictures, RenderedMenu, render_disc_menu};
use disccraft_mpeg2venc::{Frame420, rgb_to_frame420, rgb_to_frame420_fields};
use disccraft_project::{Menu, Project};
use disccraft_transcode::hd::{AccessUnit, H264Frames, HdOptions};
use disccraft_transcode::{
    MenuVideo, MenuVideoFrame, Standard, TranscodeError, TranscodeOptions, encode_frames,
};
use rayon::prelude::*;

use super::MotionSource;
use crate::thumbnails::{MovingThumbnails, ThumbnailFrame, pictures, still_thumbnails};

/// The video of a moving menu on a DVD or a Blu-ray disc with standard-definition menus: bits a second, the average
/// and the peak.
const DVD_BITRATE: (u32, u32) = (6_000_000, 8_000_000);
/// The pictures drawn at once, each on a thread of its own: the drawing (the texts, the shapes, the buttons' videos)
/// takes longer than the encoder.
const DRAWN_AT_ONCE: usize = 16;

/// The most frames of a DVD's play kept for the encoder's second look at them: 30 seconds, the longest a video behind a
/// menu loops (half a megabyte a frame). The ones after them are drawn again.
const KEPT_FRAMES: usize = 900;

/// What a play is drawn for.
#[derive(Clone, Copy)]
pub(super) enum PlayFormat<'a> {
    /// A DVD, or a Blu-ray disc with standard-definition menus.
    Dvd(Standard),
    /// A Blu-ray disc with HD menus.
    Hd(&'a HdOptions),
}

impl PlayFormat<'_> {
    /// Frames a second (numerator, denominator).
    pub(super) fn rate(self) -> (u32, u32) {
        match self {
            Self::Dvd(Standard::Ntsc) => (30_000, 1001),
            Self::Dvd(Standard::Pal) => (25, 1),
            Self::Hd(options) => (options.fps_num, options.fps_den),
        }
    }
}

/// One play of a moving menu.
pub(super) struct Play<'a> {
    project: &'a Project,
    menu: &'a Menu,
    source: MotionSource<'a>,
    format: PlayFormat<'a>,
    /// The motion buttons' videos, when they play.
    moving: Option<MovingThumbnails>,
    /// The buttons' pictures when they do not.
    still: Vec<ThumbnailFrame>,
}

impl<'a> Play<'a> {
    pub(super) fn open(
        project: &'a Project,
        menu: &'a Menu,
        source: MotionSource<'a>,
        format: PlayFormat<'a>,
    ) -> Self {
        let moving = menu
            .plays_buttons()
            .then(|| MovingThumbnails::open(project, menu, format.rate()));
        let still = if moving.is_some() {
            Vec::new()
        } else {
            still_thumbnails(project, menu)
        };
        Self {
            project,
            menu,
            source,
            format,
            moving,
            still,
        }
    }

    /// The first picture (the buttons' places and highlights of the whole menu).
    pub(super) fn first(&self) -> Result<RenderedMenu, TranscodeError> {
        let mut first = None;
        self.each(0..1, &Ok, &mut |_, drawn: &RenderedMenu| {
            first = Some(drawn.clone());
            Ok(())
        })?;
        first.ok_or_else(|| TranscodeError::Encode("motion menu produced no frames".to_string()))
    }

    /// The first `frames` pictures as a DVD's MPEG-2 video, a GOP starting on the frame `loop_frame` (where the later
    /// plays start) as well as regularly.
    pub(super) fn dvd_video(
        &self,
        standard: Standard,
        frames: u64,
        loop_frame: Option<u64>,
    ) -> Result<Vec<u8>, TranscodeError> {
        let (video_bitrate, max_bitrate) = DVD_BITRATE;
        let options = TranscodeOptions {
            standard,
            video_bitrate,
            max_bitrate,
            wide: self.project.menus_wide(),
            gop_starts: loop_frame.into_iter().collect(),
            ..TranscodeOptions::default()
        };
        let top_first = self.top_first()?;
        let convert = if top_first.is_some() {
            rgb_to_frame420_fields
        } else {
            rgb_to_frame420
        };
        let frame420 = |drawn: RenderedMenu| {
            convert(drawn.width, drawn.height, &drawn.rgb)
                .map_err(|error| TranscodeError::Encode(error.to_string()))
        };
        // The frames are gone over twice, and drawn once while they fit.
        let still = self.is_still();
        let mut kept: Vec<Frame420> = Vec::new();
        encode_frames(
            frames,
            &mut |take| {
                for (index, frame) in (0..).zip(&kept) {
                    take(index, frame)?;
                }
                let drawn = u64::try_from(kept.len()).unwrap_or(u64::MAX);
                self.each(drawn..frames, &frame420, &mut |index, frame: &Frame420| {
                    if !still && kept.len() < KEPT_FRAMES {
                        kept.push(frame.clone());
                    }
                    take(index, frame)
                })
            },
            top_first,
            &options,
        )
    }

    /// The first `frames` pictures as the video of a Blu-ray disc with HD menus, a GOP starting on the frame
    /// `loop_frame`.
    pub(super) fn hd_video(
        &self,
        options: &HdOptions,
        lengths: &[u64],
        loop_frame: Option<u64>,
    ) -> Result<(Vec<u8>, Vec<AccessUnit>), TranscodeError> {
        let mut encoder = H264Frames::of_fields(options, self.top_first()?)?;
        if let Some(frame) = loop_frame {
            encoder.set_gop_starts(&[frame])?;
        }
        for &frames in lengths {
            self.each(
                0..frames,
                &|drawn| Ok(drawn.rgb),
                &mut |_, rgb: &Vec<u8>| encoder.push_rgb(rgb),
            )?;
        }
        encoder.finish()
    }

    /// Draws the pictures `frames` and gives them to `take` one after another as `make` makes them, each with its
    /// number. A picture that does not move is drawn once.
    fn each<T: Send>(
        &self,
        mut frames: Range<u64>,
        make: &(dyn Fn(RenderedMenu) -> Result<T, TranscodeError> + Sync),
        take: &mut dyn FnMut(u64, &T) -> Result<(), TranscodeError>,
    ) -> Result<(), TranscodeError> {
        let (project, menu) = (self.project, self.menu);
        let path = match (self.source, &self.moving) {
            (MotionSource::Video { path, .. }, _) => Some(path),
            (MotionSource::Still { .. }, Some(_)) => None,
            (MotionSource::Still { .. }, None) => {
                let picture = make(draw(project, menu, None, &self.still)?)?;
                return frames.try_for_each(|index| take(index, &picture));
            }
        };
        let mut background = path.map(|path| self.background(path)).transpose()?;
        let rate = self.format.rate();
        let indexes: Vec<u64> = frames.collect();
        for indexes in indexes.chunks(DRAWN_AT_ONCE) {
            if disccraft_transcode::stop_requested() {
                return Err(TranscodeError::Stopped);
            }
            let times: Vec<f64> = indexes
                .iter()
                .map(|index| frame_seconds(*index, rate))
                .collect();
            // The background is decoded while the buttons' videos are.
            let (backgrounds, buttons) = rayon::join(
                || {
                    indexes
                        .iter()
                        .map(|index| {
                            let video = background.as_mut();
                            video.map(|video| video.frame(*index)).transpose()
                        })
                        .collect::<Result<Vec<Option<MenuVideoFrame>>, TranscodeError>>()
                },
                || match &self.moving {
                    Some(moving) => moving.frames_at(&times),
                    None => times.iter().map(|_| Vec::new()).collect(),
                },
            );
            let drawn: Vec<Result<T, TranscodeError>> = backgrounds?
                .into_par_iter()
                .zip(buttons)
                .map(|(background, moving)| {
                    let background = background.map(|frame| frame.rgb()).transpose()?;
                    let buttons = self.moving.as_ref().map_or(&self.still, |_| &moving);
                    make(draw(project, menu, background.as_deref(), buttons)?)
                })
                .collect();
            for (index, picture) in indexes.iter().zip(drawn) {
                take(*index, &picture?)?;
            }
        }
        Ok(())
    }

    /// Whether all its pictures are the same.
    fn is_still(&self) -> bool {
        matches!(self.source, MotionSource::Still { .. }) && self.moving.is_none()
    }

    /// The video `path` behind the menu.
    fn background(&self, path: &Path) -> Result<MenuVideo, TranscodeError> {
        match self.format {
            PlayFormat::Dvd(standard) => MenuVideo::dvd(path, standard, self.project.menus_wide()),
            PlayFormat::Hd(options) => MenuVideo::hd(path, options),
        }
    }

    /// Of a play whose frames are two fields of two moments, whether the top one comes first.
    fn top_first(&self) -> Result<Option<bool>, TranscodeError> {
        match self.source {
            MotionSource::Video { path, .. } => Ok(self.background(path)?.top_first()),
            MotionSource::Still { .. } => Ok(None),
        }
    }
}

/// `menu` drawn over the frame `background` of its video (its own picture without one), with its buttons' pictures.
fn draw(
    project: &Project,
    menu: &Menu,
    background: Option<&[u8]>,
    buttons: &[ThumbnailFrame],
) -> Result<RenderedMenu, TranscodeError> {
    let (width, height) = disccraft_project::frame_size(&project.settings);
    render_disc_menu(
        project,
        menu,
        MenuPictures {
            background: background.map(|rgb| (rgb, usize::from(width), usize::from(height))),
            thumbnails: &pictures(buttons),
        },
    )
    .map_err(|error| TranscodeError::Encode(error.to_string()))
}

/// The time of the frame `index` at `rate` (numerator, denominator), in seconds.
fn frame_seconds(index: u64, (num, den): (u32, u32)) -> f64 {
    // Frame counts of a menu are small; the float holds them exactly.
    index as f64 * f64::from(den) / f64::from(num.max(1))
}

/// The frame of a play of `frames` at `rate` a menu's later plays start on: the one at its loop point, to the nearest.
/// `None` without a loop point, or with one so near an end that no frame is left before or after it.
pub(super) fn loop_frame(menu: &Menu, (num, den): (u32, u32), frames: u64) -> Option<u64> {
    let point = menu.effective_loop_point()?.seconds();
    let frame = (point * f64::from(num) / f64::from(den.max(1))).round();
    // `as`: not negative, and inside `frames` after the check.
    (frame >= 1.0 && frame < frames as f64).then_some(frame as u64)
}

/// The time of the frame `index` at `rate` in units of a `clock`th of a second, rounded down (as a stream's time
/// stamps).
pub(super) fn frame_time(index: u64, (num, den): (u32, u32), clock: u32) -> Option<i64> {
    let ticks = u128::from(index)
        .checked_mul(u128::from(clock))?
        .checked_mul(u128::from(den))?
        .checked_div(u128::from(num))?;
    i64::try_from(ticks).ok()
}
