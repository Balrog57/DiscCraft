//! Render slideshows to DVD-compliant MPEG-2 video and LPCM WAV audio.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use disccraft_mpeg2venc::{Frame420, Standard, rgb_to_frame420};
use filmcraft_time::Tick;

use crate::audio;
use crate::moving_slide::MovingSlide;
use crate::picture::{
    PIPELINE_DEPTH, TakePicture, encode_pictures, on_the_pictures_threads, picture_pool,
};
use crate::source::Source;
use crate::{TranscodeError, TranscodeOptions, TranscodeOutput, io_error};

/// How a slide's picture fills the frame (Encore's slide "Scale").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SlideFit {
    /// Scaled to fit inside the frame, the rest black (letterbox / pillarbox).
    #[default]
    ScaleAndMatte,
    /// Scaled to cover the frame, the overflow cut off.
    ScaleAndCrop,
    /// One image pixel per frame pixel, centred; larger pictures are cut, smaller ones get black around.
    NoScale,
}

/// One slideshow slide input.
#[derive(Debug, Clone, PartialEq)]
pub struct SlideInput {
    /// Path to a still image media file.
    pub image: PathBuf,
    /// Display duration in seconds.
    pub seconds: f64,
    /// How the picture fills the frame.
    pub fit: SlideFit,
    /// The transition into this slide when it differs from the show's (ignored on the first slide).
    pub transition: Option<Transition>,
    /// Pan and zoom while the slide is up (Encore's slide effect); `None` holds the picture still.
    pub motion: Option<Motion>,
    /// The picture's alpha channel is ignored (Encore's Interpret Footage ▸ Ignore Alpha Channel): every pixel is
    /// opaque, not composited over black.
    pub opaque: bool,
    /// The disc waits at the slide's end until the viewer moves on (Encore's Manual Advance): the slide ends on its
    /// own picture, and the transition out of it comes whole after the cut (M6.802).
    pub held: bool,
}

/// A slide's pan and zoom: the picture is scaled by up to [`MOTION_SCALE`] and travels across the room that
/// leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Motion {
    /// The way the picture travels across the frame: -1, 0 or 1 horizontally (left / right) and vertically
    /// (up / down).
    pub pan: (i8, i8),
    /// 1 grows the picture (zoom in), -1 shrinks it back to its size (zoom out), 0 keeps its size.
    pub zoom: i8,
}

/// How much a slide's picture is enlarged at the far end of a zoom (and all through a pan without zoom, which
/// needs room to travel in).
const MOTION_SCALE: f32 = 1.12;

impl Motion {
    /// The scale of the picture and where its centre sits (in frame widths and heights from the frame's centre)
    /// at `t` from 0 (the first frame that shows the slide, in the transition into it when there is one) to 1 (the
    /// last, at the end of the transition out of it: [`Show::moment`]). The frame shows the part of the slide (as fitted
    /// into the frame) of `1 / scale` its size around that point.
    #[must_use]
    pub fn at(self, t: f32) -> (f32, f32, f32) {
        let t = t.clamp(0.0, 1.0);
        let scale = match self.zoom.signum() {
            1 => 1.0 + (MOTION_SCALE - 1.0) * t,
            -1 => MOTION_SCALE - (MOTION_SCALE - 1.0) * t,
            // No zoom: enlarged all the way when the picture pans, as it is otherwise.
            _ if self.pan != (0, 0) => MOTION_SCALE,
            _ => 1.0,
        };
        // The part of the picture the frame cannot show, as a share of the frame: the room to travel in.
        let slack = 1.0 - 1.0 / scale;
        // From one side to the other over the slide. The picture moving left means the view moving right.
        let along = (2.0 * t - 1.0) * slack / 2.0;
        (
            scale,
            f32::from(self.pan.0.signum()) * -along,
            f32::from(self.pan.1.signum()) * -along,
        )
    }
}

/// Where a picture lands in the output frame; it may stick out (negative x / y, or a size past the frame) and is
/// then cut to the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Placement {
    x: i64,
    y: i64,
    width: u32,
    height: u32,
}

/// A transition between consecutive slides (Encore's slideshow transitions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SlideTransition {
    /// A hard cut.
    #[default]
    None,
    /// The next slide fades in over the previous one.
    CrossDissolve,
    /// The previous slide fades to black, then the next fades in.
    DipToBlack,
    /// The next slide wipes in from the left.
    Wipe,
}

/// The transition at every cut of a slideshow and its length. The transition is centred on the cut: half of it
/// takes the end of the previous slide, half the start of the next, so the slides keep their in points. After a slide
/// that is held ([`SlideInput::held`]) it takes the start of the next slide only.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transition {
    /// Which transition.
    pub kind: SlideTransition,
    /// Its length in seconds (0 or `None` means a hard cut).
    pub seconds: f64,
}

impl Transition {
    /// A hard cut.
    pub const NONE: Transition = Transition {
        kind: SlideTransition::None,
        seconds: 0.0,
    };
}

/// The longest transition, in seconds (longer requests are cut to this).
const MAX_TRANSITION_SECONDS: f64 = 10.0;

const OUTPUT_WIDTH: u32 = 720;

#[derive(Clone, Copy)]
struct Target {
    num: u128,
    den: u128,
}

const FOUR_THREE: Target = Target { num: 4, den: 3 };
const SIXTEEN_NINE: Target = Target { num: 16, den: 9 };

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Geometry {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

/// Render a slideshow into one MPEG-2 video elementary stream and one WAV file.
///
/// Each slide is opened as a one-frame video source, letterboxed or pillarboxed to
/// the DVD frame, converted once to 4:2:0, and encoded for its time to the nearest
/// frame. A single encoder is used for the whole show; a closed GOP starts on each
/// slide's first frame, where its cell begins (M6.802).
///
/// The audio clips play one after another, transcoded to a 48 kHz stereo 16-bit WAV cut to the show length;
/// with `loop_audio` they start over until the show ends, otherwise silence pads the rest. Without clips a
/// silent WAV of the show's length is written.
#[allow(clippy::too_many_arguments)]
pub fn render_slideshow(
    slides: &[SlideInput],
    transition: Transition,
    audio: &[PathBuf],
    loop_audio: bool,
    video_out: &Path,
    audio_out: &Path,
    options: &TranscodeOptions,
    progress: &mut dyn FnMut(f32),
) -> Result<TranscodeOutput, TranscodeError> {
    if options.video_bitrate == 0 {
        return Err(unsupported("video bitrate must be non-zero"));
    }

    let max_bitrate = if options.max_bitrate == 0 {
        options.video_bitrate
    } else {
        options.max_bitrate.max(options.video_bitrate)
    };

    let (frame_counts, total_frames, total_seconds) =
        validate_slides(slides, fps(options.standard))?;

    let frames = encode_slideshow_video(
        slides,
        &frame_counts,
        transition,
        video_out,
        options,
        max_bitrate,
        total_frames,
        progress,
    )?;

    write_slideshow_audio(audio, loop_audio, audio_out, total_seconds)?;

    Ok(TranscodeOutput {
        video: video_out.to_path_buf(),
        audio: Some(audio_out.to_path_buf()),
        frames,
    })
}

/// A slideshow's sound alone, as [`render_slideshow`] writes it beside the pictures: the clips one after another
/// (or silence) as a 48 kHz stereo 16-bit WAV of the show's length. For a disc whose pictures are made in another
/// format ([`render_slideshow_hd`]).
///
/// # Errors
///
/// When the slides' lengths are out of range or a clip cannot be read.
pub fn render_slideshow_audio(
    slides: &[SlideInput],
    audio: &[PathBuf],
    loop_audio: bool,
    audio_out: &Path,
    standard: Standard,
) -> Result<(), TranscodeError> {
    let (_, _, total_seconds) = validate_slides(slides, fps(standard))?;
    write_slideshow_audio(audio, loop_audio, audio_out, total_seconds)
}

/// Render a slideshow's pictures for an HD Blu-ray disc: H.264 of `options`' size and rate on a 16:9 frame
/// (square pixels) to `es_out`, its access-unit index in `index_out` (as [`crate::hd::transcode_h264`] writes
/// them). The slides are placed, held and mixed as [`render_slideshow`] does; the audio is
/// [`render_slideshow_audio`]'s.
/// Returns the number of frames.
///
/// # Errors
///
/// When a slide cannot be read or the pictures cannot be encoded.
pub fn render_slideshow_hd(
    slides: &[SlideInput],
    transition: Transition,
    (es_out, index_out): (&Path, &Path),
    options: &crate::hd::HdOptions,
    progress: &mut dyn FnMut(f32),
) -> Result<u64, TranscodeError> {
    let rate = (u64::from(options.fps_num), u64::from(options.fps_den));
    let (frame_counts, total_frames, _) = validate_slides(slides, rate)?;
    let canvas = Canvas {
        width: options.width,
        height: options.height,
        target: SIXTEEN_NINE,
        fps: rate,
        beside: false,
    };
    let encode =
        |frames: Range<u64>, encoder: &mut crate::hd::H264Frames, written: &mut dyn FnMut(u64)| {
            let mut done = 0u64;
            let mut shown = None;
            for_each_frame(
                slides,
                &frame_counts,
                transition,
                canvas,
                frames,
                &mut |rgb, still| {
                    // M6.925: a slide's own picture is converted once, not for every frame it is held.
                    if still.is_some() && still == shown {
                        encoder.push_again()?;
                    } else {
                        encoder.push_rgb(rgb)?;
                    }
                    shown = still;
                    done = done.saturating_add(1);
                    written(done);
                    crate::check_stop()
                },
            )
        };
    let mut encoder = crate::hd::H264Frames::new(options)?;
    encoder.set_gop_starts(&slide_starts(&frame_counts))?;
    encode(0..total_frames, &mut encoder, &mut |written| {
        report_progress(progress, written, total_frames);
    })?;
    let (data, units) =
        encoder.finish_in_time(&mut |frames, encoder| encode(frames, encoder, &mut |_| {}))?;
    std::fs::write(es_out, &data).map_err(|error| io_error(es_out, error))?;
    crate::hd::write_h264_index(index_out, &units)?;
    progress(1.0);
    Ok(total_frames)
}

/// Each slide's frames, their sum, and the show's length in seconds. M6.802: a slide starts on the frame nearest to its
/// time, the lengths before it added up, where the disc's cells and chapters start. Each slide's length rounded by
/// itself had drifted from them: 6 seconds are 179.82 frames, and the fortieth slide came a quarter of a second after
/// its time.
fn validate_slides(
    slides: &[SlideInput],
    fps: (u64, u64),
) -> Result<(Vec<u64>, u64, f64), TranscodeError> {
    if slides.is_empty() {
        return Err(unsupported("slideshow has no slides"));
    }

    let mut frame_counts = Vec::with_capacity(slides.len());
    let mut total_frames = 0u64;
    let mut total_seconds = 0f64;

    for slide in slides {
        let own = frames_for_seconds(slide.seconds, fps)
            .ok_or_else(|| unsupported("slide duration out of range"))?;
        if own == 0 {
            return Err(unsupported("slide duration too short"));
        }

        total_seconds += slide.seconds;
        if !total_seconds.is_finite() || total_seconds < 0.0 {
            return Err(unsupported("slideshow duration out of range"));
        }
        // At least one frame, however short the slides are.
        let first_after = total_frames
            .checked_add(1)
            .ok_or_else(|| unsupported("slideshow frame count overflow"))?;
        let end = frames_for_seconds(total_seconds, fps)
            .ok_or_else(|| unsupported("slideshow duration out of range"))?
            .max(first_after);
        frame_counts.push(end.saturating_sub(total_frames));
        total_frames = end;
    }

    if total_frames == 0 {
        return Err(unsupported("slideshow has no output frames"));
    }

    Ok((frame_counts, total_frames, total_seconds))
}

/// The first frame of each slide.
fn slide_starts(frame_counts: &[u64]) -> Vec<u64> {
    frame_counts
        .iter()
        .scan(0_u64, |next, frames| {
            let start = *next;
            *next = next.saturating_add(*frames);
            Some(start)
        })
        .collect()
}

/// The frames a slideshow is drawn on: their size, the shape they are shown at, and their rate.
#[derive(Clone, Copy)]
struct Canvas {
    width: u32,
    height: u32,
    target: Target,
    fps: (u64, u64),
    /// Whether they are drawn on the pictures' threads, away from the slices of an encoder that works at the same time.
    beside: bool,
}

#[allow(clippy::too_many_arguments)]
fn encode_slideshow_video(
    slides: &[SlideInput],
    frame_counts: &[u64],
    transition: Transition,
    video_out: &Path,
    options: &TranscodeOptions,
    max_bitrate: u32,
    total_frames: u64,
    progress: &mut dyn FnMut(f32),
) -> Result<u64, TranscodeError> {
    let standard = options.standard;
    let canvas = Canvas {
        width: OUTPUT_WIDTH,
        height: output_height(standard),
        target: if options.wide {
            SIXTEEN_NINE
        } else {
            FOUR_THREE
        },
        fps: fps(standard),
        beside: true,
    };
    // M6.802: a closed GOP on each slide's first frame, where its cell starts.
    let options = TranscodeOptions {
        gop_starts: slide_starts(frame_counts),
        ..options.clone()
    };
    // M6.803: coded as a title's video is (its GOPs, B pictures and rate control).
    encode_pictures(
        &mut |_, take| each_frame420(slides, frame_counts, transition, canvas, take),
        None,
        video_out,
        &options,
        max_bitrate,
        total_frames,
        progress,
    )?;
    Ok(total_frames)
}

/// Gives every frame of a slideshow on `canvas` to `take` as an encoder wants it, with its number. They are made on a
/// thread of their own, a few ahead of `take`.
fn each_frame420(
    slides: &[SlideInput],
    frame_counts: &[u64],
    transition: Transition,
    canvas: Canvas,
    take: &mut TakePicture<'_>,
) -> Result<(), TranscodeError> {
    let width = u16::try_from(canvas.width).map_err(|_| unsupported("output width too large"))?;
    let height =
        u16::try_from(canvas.height).map_err(|_| unsupported("output height too large"))?;
    let (sender, made) = std::sync::mpsc::sync_channel(PIPELINE_DEPTH);
    std::thread::scope(|scope| {
        // M6.1095: not on the pictures' threads, as it was, but giving them its pictures one by one: it waits for the
        // slides, which are opened there, and for the encoder. Two shows at a time on a PC with two such threads (up to
        // eleven logical processors) had both of them, and their slides were never opened.
        let maker = scope.spawn(move || {
            // A slide's own picture is converted once, not for every frame it is held.
            let mut held: Option<(usize, Arc<Frame420>)> = None;
            for_each_frame(
                slides,
                frame_counts,
                transition,
                canvas,
                0..u64::MAX,
                &mut |rgb, still| {
                    let frame = match (still, &held) {
                        (Some(index), Some((at, frame))) if *at == index => Arc::clone(frame),
                        _ => Arc::new(
                            on_the_pictures_threads(|| rgb_to_frame420(width, height, rgb))
                                .map_err(|error| TranscodeError::Encode(error.to_string()))?,
                        ),
                    };
                    held = still.map(|index| (index, Arc::clone(&frame)));
                    // A closed channel: `take` failed or was stopped, and its error is the one told.
                    sender
                        .send(frame)
                        .map_err(|_| TranscodeError::Encode("the encoder stopped".to_string()))
                },
            )
        });
        // Dropped before the maker is waited for, so that it sees the channel closed when `take` fails.
        let taken = (0_u64..)
            .zip(made)
            .try_for_each(|(number, frame)| take(number, &frame));
        let made = maker
            .join()
            .unwrap_or_else(|_| Err(TranscodeError::Encode("a slide crashed".to_string())));
        taken.and(made)
    })
}

/// The slides opened before they are shown, two at a time: reading a photo of many pixels takes about as long as coding
/// the pictures of a few seconds.
const OPENED_AHEAD: usize = 2;

/// Calls `frame` with every picture of a slideshow on `canvas` that is one of `frames`, in order: each slide held for its
/// frames, the transitions mixed in at the cuts. `frame(rgb, still)` gets `still` = the slide's index when the picture is
/// the slide itself (the same picture as the frame before, unless the slide just started), `None` for a mixed one.
/// M6.925: the slides are opened on threads of their own, [`OPENED_AHEAD`] of the one shown.
fn for_each_frame(
    slides: &[SlideInput],
    frame_counts: &[u64],
    transition: Transition,
    canvas: Canvas,
    frames: Range<u64>,
    frame: &mut dyn FnMut(&[u8], Option<usize>) -> Result<(), TranscodeError>,
) -> Result<(), TranscodeError> {
    let needed = slides_of(frame_counts, &frames);
    std::thread::scope(|scope| {
        // (One waits to be put in while another is in the channel.)
        let (sender, opened) = std::sync::mpsc::sync_channel(OPENED_AHEAD - 1);
        let wanted = slides.get(needed.clone()).unwrap_or_default();
        scope.spawn(move || {
            for slide in wanted {
                let opening = scope.spawn(move || {
                    let _turn = disccraft_photo::Turn::to_read(&slide.image);
                    let open = || OpenSlide::new(slide, canvas);
                    picture_pool().map_or_else(open, |pool| pool.install(open))
                });
                // A closed channel: the show ended early, for an error that is told already.
                if sender.send(opening).is_err() {
                    break;
                }
            }
        });
        // Owned by this closure, so that an early return closes the channel before the threads are waited for.
        let opened = opened;
        let mut open = || {
            opened
                .recv()
                .ok()
                .and_then(|opening| opening.join().ok())
                .unwrap_or_else(|| Err(TranscodeError::Encode("a slide crashed".to_string())))
        };
        let part = (needed, frames);
        show_slides(
            slides,
            frame_counts,
            transition,
            canvas,
            part,
            (&mut open, frame),
        )
    })
}

/// M6.1029: the slides the pictures `frames` are drawn from: those shown then, and the ones beside them, which the
/// transitions mix in.
fn slides_of(frame_counts: &[u64], frames: &Range<u64>) -> Range<usize> {
    let starts = slide_starts(frame_counts);
    let first = starts.partition_point(|start| *start <= frames.start);
    let end = starts.partition_point(|start| *start < frames.end);
    first.saturating_sub(2)..end.saturating_add(1).min(starts.len())
}

/// [`for_each_frame`] with the slides `needed` that `open` gives, each once and in order.
fn show_slides(
    slides: &[SlideInput],
    frame_counts: &[u64],
    transition: Transition,
    canvas: Canvas,
    (needed, wanted): (Range<usize>, Range<u64>),
    (open, frame): (
        &mut dyn FnMut() -> Result<OpenSlide, TranscodeError>,
        &mut dyn FnMut(&[u8], Option<usize>) -> Result<(), TranscodeError>,
    ),
) -> Result<(), TranscodeError> {
    // The transition into each slide: the show's unless the slide has its own.
    let cuts: Vec<Transition> = slides
        .iter()
        .map(|slide| slide.transition.unwrap_or(transition))
        .collect();
    let halves: Vec<u64> = cuts
        .iter()
        .map(|cut| transition_half_frames(*cut, canvas.fps))
        .collect();
    let held: Vec<bool> = slides.iter().map(|slide| slide.held).collect();
    let show = Show {
        cuts: cut_frames(frame_counts, &halves, &held),
        frames: frame_counts,
    };

    // The slide before, kept while the cut into the current slide is still blending, and the next one from the cut
    // out of it on.
    let mut previous: Option<OpenSlide> = None;
    let mut next: Option<OpenSlide> = None;

    let last = needed.end.min(slides.len());
    let starts = slide_starts(frame_counts);
    let shown = frame_counts.iter().zip(&starts).enumerate().take(last);
    for (index, (frames, start)) in shown.skip(needed.start) {
        let current = match next.take() {
            Some(open) => open,
            None => open()?,
        };
        let after = index.saturating_add(1);
        let (into, out) = (show.cut(index), show.cut(after));
        if out.before > 0 && after < last {
            next = Some(open()?);
        }

        for position in 0..*frames {
            if !wanted.contains(&start.saturating_add(position)) {
                continue;
            }
            let now = current.drawn(show.moment(index, position), canvas)?;
            // Position within the transition at the cut before this slide or after it.
            let blend = if position < into.after {
                let before = index.saturating_sub(1);
                let at = into.before.saturating_add(position);
                previous.as_ref().map(|slide| {
                    let moment = show.moment(before, show.length(before).saturating_add(position));
                    Ok::<_, TranscodeError>((slide.drawn(moment, canvas)?, true, at, into, index))
                })
            } else if frames.saturating_sub(position) <= out.before {
                let at = position.saturating_sub(frames.saturating_sub(out.before));
                next.as_ref().map(|slide| {
                    let moment = show.moment_of_lead(after, at);
                    Ok((slide.drawn(moment, canvas)?, false, at, out, after))
                })
            } else {
                None
            };
            match blend.transpose()? {
                Some((other, is_from, at, taken, cut)) => {
                    let (from, to) = if is_from {
                        (&other, &now)
                    } else {
                        (&now, &other)
                    };
                    let kind = cuts.get(cut).map_or(transition.kind, |cut| cut.kind);
                    let alpha = transition_alpha(at, taken.frames());
                    let width = usize::try_from(canvas.width).unwrap_or(0);
                    let mixed = transition_frame(kind, from, to, alpha, width);
                    frame(&mixed, None)?;
                }
                // A moving slide is a new picture every frame; a still one is the same as the frame before.
                None => frame(&now, (!current.moves()).then_some(index))?,
            }
        }
        previous = (out.after > 0).then_some(current);
    }
    Ok(())
}

/// The frames a transition takes on the two sides of its cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct CutFrames {
    before: u64,
    after: u64,
}

impl CutFrames {
    fn frames(self) -> u64 {
        self.before.saturating_add(self.after)
    }
}

/// The frames of a show's slides and what the transitions at its cuts take of them.
struct Show<'a> {
    /// The transition into each slide ([`cut_frames`]).
    cuts: Vec<CutFrames>,
    /// Each slide's frames, from cut to cut.
    frames: &'a [u64],
}

impl Show<'_> {
    fn cut(&self, slide: usize) -> CutFrames {
        self.cuts.get(slide).copied().unwrap_or_default()
    }

    fn length(&self, slide: usize) -> u64 {
        self.frames.get(slide).copied().unwrap_or(0)
    }

    /// How far through the frames that show it slide `slide` is at `position` frames from the cut before it: 0 at the
    /// first, 1 at the last. M6.801: the transitions' parts that show it on the other sides of its cuts count, so a
    /// slide that pans or zooms does it all the time it is seen (it had stood still at the cut until its own frames
    /// began, and again from their end). M6.802: a held slide has done it all when the disc stops on it, and stays so in
    /// the transition the viewer starts.
    fn moment(&self, slide: usize, position: u64) -> f32 {
        self.moment_of_lead(slide, self.cut(slide).before.saturating_add(position))
    }

    /// [`Show::moment`] `position` frames from the first one that shows the slide.
    fn moment_of_lead(&self, slide: usize, position: u64) -> f32 {
        // Only the transition after a held slide lies whole after its cut.
        let out = self.cut(slide.saturating_add(1));
        let seen_after = if out.before == 0 { 0 } else { out.after };
        let shown = self
            .cut(slide)
            .before
            .saturating_add(self.length(slide))
            .saturating_add(seen_after);
        if shown <= 1 {
            return 0.0;
        }
        // Frame counts of a slide are small; the float holds them exactly.
        (position as f32 / (shown - 1) as f32).min(1.0)
    }
}

/// A slide ready to be shown.
enum OpenSlide {
    /// The same picture all the time.
    Still(Vec<u8>),
    /// One that pans or zooms.
    Moving(MovingSlide, Motion),
}

impl OpenSlide {
    fn new(slide: &SlideInput, canvas: Canvas) -> Result<Self, TranscodeError> {
        let size = (canvas.width, canvas.height);
        let picture = slide_picture(&slide.image, size, canvas.target, (slide.fit, slide.opaque))?;
        let moving = slide
            .motion
            .filter(|motion| motion.pan != (0, 0) || motion.zoom != 0);
        if let Some(motion) = moving {
            let at = picture.placement;
            let moving = MovingSlide::new(
                &picture.rgba,
                (picture.width, picture.height),
                (at.x, at.y, at.width, at.height),
                size,
            )
            .ok_or_else(|| unsupported("failed to render slide"))?;
            return Ok(Self::Moving(moving, motion));
        }
        picture.frame(size).map(Self::Still)
    }

    fn moves(&self) -> bool {
        matches!(self, Self::Moving(..))
    }

    /// [`OpenSlide::at`], made where the pictures of `canvas` are.
    fn drawn(&self, t: f32, canvas: Canvas) -> Result<std::borrow::Cow<'_, [u8]>, TranscodeError> {
        if canvas.beside && self.moves() {
            return on_the_pictures_threads(|| self.at(t));
        }
        self.at(t)
    }

    /// The frame that shows it at `t` ([`Show::moment`]).
    fn at(&self, t: f32) -> Result<std::borrow::Cow<'_, [u8]>, TranscodeError> {
        match self {
            Self::Still(rgb) => Ok(rgb.into()),
            Self::Moving(slide, motion) => slide
                .frame(motion.at(t))
                .map(Into::into)
                .ok_or_else(|| unsupported("failed to render slide")),
        }
    }
}

/// A slide's picture and where it goes on the frame.
struct SlidePicture {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    placement: Placement,
}

impl SlidePicture {
    /// The frame (RGB) of `output` pixels with it.
    fn frame(&self, output: (u32, u32)) -> Result<Vec<u8>, TranscodeError> {
        render_rgb(&self.rgba, self.width, self.height, self.placement, output)
            .ok_or_else(|| unsupported("failed to render slide"))
    }
}

/// Whether the picture file `path` can be a slide (M6.867: found out before a build).
///
/// # Errors
///
/// When it cannot be read or decoded.
pub fn slide_decodes(path: &Path) -> Result<(), TranscodeError> {
    let fit = (SlideFit::default(), false);
    slide_picture(path, (720, 480), FOUR_THREE, fit).map(drop)
}

/// One slide's picture, to be letterboxed or cropped on a frame of `output` pixels. A vector drawing (SVG) is rendered
/// at the output size so it stays sharp; a PSD is composited by PhotoCraft; other images are decoded as one-frame video.
fn slide_picture(
    path: &Path,
    output: (u32, u32),
    target: Target,
    (fit, opaque): (SlideFit, bool),
) -> Result<SlidePicture, TranscodeError> {
    let (output_width, output_height) = output;
    let still = if disccraft_photo::is_svg(path) {
        // Render generously (twice the frame) and let the letterbox scale it down.
        Some(disccraft_photo::render_svg_fit(
            path,
            output_width.saturating_mul(2),
            output_height.saturating_mul(2),
        ))
    } else if disccraft_photo::is_document(path) {
        Some(disccraft_photo::load_image(path))
    } else {
        None
    };
    let chosen = crate::pixel_aspect::chosen_pixel_aspect(path);
    let large = if still.is_none() {
        large_photo(path, output, target, (fit, chosen))
    } else {
        None
    };
    if let Some(mut picture) = large {
        if opaque {
            make_opaque(&mut picture.rgba);
        }
        return Ok(picture);
    }
    let (width, height, mut rgba, aspect) = match still {
        Some(still) => {
            let image = still.map_err(|error| TranscodeError::Decode(error.to_string()))?;
            // A document's pixels as chosen, else Encore's for its size; a drawing (rendered at the frame's size)
            // square.
            let aspect = chosen.unwrap_or_else(|| {
                if disccraft_photo::is_svg(path) {
                    (1, 1)
                } else {
                    crate::pixel_aspect::still_default_aspect(image.width, image.height)
                }
            });
            (image.width, image.height, image.rgba, aspect)
        }
        None => {
            let source = Source::open(path)?;
            let frame = source.video_frame(Tick(0))?;
            // A pixel shape the project chose is the frame's already; else the file's, else Encore's for its size (a
            // DVD-sized still has SD pixels).
            let aspect = chosen.unwrap_or_else(|| {
                crate::pixel_aspect::still_own_aspect((frame.width, frame.height), frame.par)
            });
            let pixels = u64::from(frame.width).saturating_mul(u64::from(frame.height));
            if pixels >= disccraft_photo::LARGE_PICTURE {
                crate::media_cache::let_go(path);
            }
            (frame.width, frame.height, frame.to_rgba8(), aspect)
        }
    };
    if opaque {
        make_opaque(&mut rgba);
    }
    let placement = placement(width, height, aspect, output, target, fit)
        .ok_or_else(|| unsupported("invalid image geometry"))?;
    Ok(SlidePicture {
        rgba,
        width,
        height,
        placement,
    })
}

/// A slide's picture when it is a photo of many megapixels, made smaller while it is read (M6.1046): at least twice as
/// large as it is drawn, and placed as the whole one is. A photo of 200 megapixels was refused (the media reader decodes
/// at most 512 MB), and each one of 48 took 600 MB. `None` for any other picture, and for one that is not scaled.
fn large_photo(
    path: &Path,
    output: (u32, u32),
    target: Target,
    (fit, chosen): (SlideFit, Option<(u32, u32)>),
) -> Option<SlidePicture> {
    if fit == SlideFit::NoScale {
        return None;
    }
    let mut placed = None;
    let picture = disccraft_photo::reduced_picture(
        path,
        disccraft_photo::LARGE_PICTURE,
        |(width, height)| {
            let aspect =
                chosen.unwrap_or_else(|| crate::pixel_aspect::still_default_aspect(width, height));
            let place = placement(width, height, aspect, output, target, fit)?;
            placed = Some(place);
            Some((place.width.checked_mul(2)?, place.height.checked_mul(2)?))
        },
    )?;
    Some(SlidePicture {
        width: picture.image.width,
        height: picture.image.height,
        rgba: picture.image.rgba,
        placement: placed?,
    })
}

/// Every pixel of RGBA `rgba` opaque (Interpret Footage ▸ Ignore Alpha Channel).
fn make_opaque(rgba: &mut [u8]) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
}

/// Frames on each side of a cut for `transition` (half its length), 0 for a hard cut.
fn transition_half_frames(transition: Transition, fps: (u64, u64)) -> u64 {
    if transition.kind == SlideTransition::None {
        return 0;
    }
    let seconds = if transition.seconds.is_finite() {
        transition.seconds.clamp(0.0, MAX_TRANSITION_SECONDS)
    } else {
        0.0
    };
    frames_for_seconds(seconds / 2.0, fps).unwrap_or(0)
}

/// For each slide, the frames the transition at the cut before it takes (none for the first slide): the wanted half for
/// that cut on each side of it, cut to half of the shorter neighbour so a transition never swallows a slide. M6.802:
/// after a slide that is `held` both halves come after the cut, at most half of the slide coming in: the disc stops on
/// the held slide's last picture, which had been a mix of the two slides.
fn cut_frames(frame_counts: &[u64], wanted: &[u64], held: &[bool]) -> Vec<CutFrames> {
    let mut cuts = vec![CutFrames::default(); frame_counts.len()];
    for (index, cut) in cuts.iter_mut().enumerate().skip(1) {
        let previous = index.saturating_sub(1);
        let before = frame_counts.get(previous).copied().unwrap_or(0) / 2;
        let after = frame_counts.get(index).copied().unwrap_or(0) / 2;
        let half = wanted.get(index).copied().unwrap_or(0);
        *cut = if held.get(previous).copied().unwrap_or(false) {
            CutFrames {
                before: 0,
                after: half.saturating_mul(2).min(after),
            }
        } else {
            let half = half.min(before).min(after);
            CutFrames {
                before: half,
                after: half,
            }
        };
    }
    cuts
}

/// How far a transition has come at `position` of its `frames` (0 to 1, never exactly either).
fn transition_alpha(position: u64, frames: u64) -> f32 {
    let total = frames.saturating_add(1);
    // Small integers: exact in f32.
    (position.saturating_add(1) as f32 / total as f32).clamp(0.0, 1.0)
}

/// One frame of a transition from `from` to `to` (RGB, `width` pixels per row), `alpha` of the way through.
fn transition_frame(
    kind: SlideTransition,
    from: &[u8],
    to: &[u8],
    alpha: f32,
    width: usize,
) -> Vec<u8> {
    match kind {
        SlideTransition::None => to.to_vec(),
        SlideTransition::CrossDissolve => blend_rgb(from, to, alpha),
        SlideTransition::DipToBlack => {
            let black = vec![0_u8; from.len()];
            if alpha < 0.5 {
                blend_rgb(from, &black, alpha * 2.0)
            } else {
                blend_rgb(&black, to, (alpha - 0.5) * 2.0)
            }
        }
        SlideTransition::Wipe => {
            let stride = width.saturating_mul(3).max(1);
            // `as` saturates; the edge is a column count.
            let edge = ((width as f32 * alpha).round() as usize)
                .min(width)
                .saturating_mul(3);
            from.iter()
                .zip(to)
                .enumerate()
                .map(|(i, (a, b))| if i % stride < edge { *b } else { *a })
                .collect()
        }
    }
}

/// `from` and `to` mixed, `alpha` of `to`.
fn blend_rgb(from: &[u8], to: &[u8], alpha: f32) -> Vec<u8> {
    let alpha = alpha.clamp(0.0, 1.0);
    let rest = 1.0 - alpha;
    from.iter()
        .zip(to)
        .map(|(a, b)| {
            let mixed = f32::from(*a) * rest + f32::from(*b) * alpha;
            // M6.925: 0..=255, rounded (a half up) without a call for every sample; `as` saturates.
            let whole = mixed as i32;
            (whole + i32::from(mixed - whole as f32 >= 0.5)) as u8
        })
        .collect()
}

fn write_slideshow_audio(
    audio: &[PathBuf],
    loop_audio: bool,
    audio_out: &Path,
    total_seconds: f64,
) -> Result<(), TranscodeError> {
    let sample_frames = crate::audio::sample_frames_from_seconds(total_seconds)
        .ok_or_else(|| unsupported("audio duration out of range"))?;
    if audio.is_empty() {
        let frames_usize = usize::try_from(sample_frames)
            .map_err(|_| TranscodeError::Unsupported("slideshow too long".to_string()))?;
        write_silent_wav(audio_out, frames_usize)?;
        return Ok(());
    }
    let sources = audio
        .iter()
        .map(|path| Source::open_audio_or_extracted(path))
        .collect::<Result<Vec<_>, _>>()?;
    let _ = crate::audio::write_audio_sequence(&sources, sample_frames, loop_audio, audio_out)?;
    Ok(())
}

fn frames_for_seconds(seconds: f64, fps: (u64, u64)) -> Option<u64> {
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }

    let (fps_num, fps_den) = fps;
    let value = seconds * fps_num as f64 / fps_den as f64;

    if !value.is_finite() || value < 0.0 {
        return None;
    }

    let rounded = value.round();
    if rounded > u64::MAX as f64 {
        return None;
    }

    Some(rounded as u64)
}

fn fps(standard: Standard) -> (u64, u64) {
    if standard == Standard::Ntsc {
        (30_000, 1_001)
    } else {
        (25, 1)
    }
}

fn output_height(standard: Standard) -> u32 {
    if standard == Standard::Ntsc { 480 } else { 576 }
}

fn report_progress(progress: &mut dyn FnMut(f32), done: u64, total: u64) {
    let fraction = if total == 0 {
        1.0
    } else {
        (done as f64 / total as f64) as f32
    };

    progress(fraction.clamp(0.0, 1.0));
}

fn unsupported(message: &str) -> TranscodeError {
    TranscodeError::Unsupported(message.to_string())
}

/// Where a `source_width` x `source_height` picture (pixel aspect `par`) goes for `fit` on an `output` frame
/// shown at the shape `target`.
fn placement(
    source_width: u32,
    source_height: u32,
    par: (u32, u32),
    output: (u32, u32),
    target: Target,
    fit: SlideFit,
) -> Option<Placement> {
    let (output_width, output_height) = output;
    if source_width == 0 || source_height == 0 || output_height == 0 || output_width == 0 {
        return None;
    }
    match fit {
        SlideFit::ScaleAndMatte => {
            let geometry = target_geometry(source_width, source_height, par, output, target)?;
            Some(Placement {
                x: i64::from(geometry.x),
                y: i64::from(geometry.y),
                width: geometry.width,
                height: geometry.height,
            })
        }
        SlideFit::ScaleAndCrop => {
            let par_num = if par.0 == 0 { 1 } else { par.0 };
            let par_den = if par.1 == 0 { 1 } else { par.1 };
            let aspect_num = u128::from(source_width).checked_mul(u128::from(par_num))?;
            let aspect_den = u128::from(source_height).checked_mul(u128::from(par_den))?;
            let left = aspect_num.checked_mul(target.den)?;
            let right = target.num.checked_mul(aspect_den)?;
            if left == 0 || right == 0 {
                return None;
            }
            // Wider than the frame: as tall as the frame and wider; taller: as wide and taller.
            let (width, height) = if left >= right {
                let width = u128::from(output_width).checked_mul(left)? / right;
                (
                    clamp_u128(width, output_width.saturating_mul(64)),
                    output_height,
                )
            } else {
                let height = u128::from(output_height).checked_mul(right)? / left;
                (
                    output_width,
                    clamp_u128(height, output_height.saturating_mul(64)),
                )
            };
            Some(Placement {
                x: (i64::from(output_width) - i64::from(width)) / 2,
                y: (i64::from(output_height) - i64::from(height)) / 2,
                width: width.max(1),
                height: height.max(1),
            })
        }
        SlideFit::NoScale => Some(Placement {
            x: (i64::from(output_width) - i64::from(source_width)) / 2,
            y: (i64::from(output_height) - i64::from(source_height)) / 2,
            width: source_width,
            height: source_height,
        }),
    }
}

fn target_geometry(
    source_width: u32,
    source_height: u32,
    par: (u32, u32),
    output: (u32, u32),
    target: Target,
) -> Option<Geometry> {
    let (output_width, output_height) = output;
    if source_width == 0 || source_height == 0 || output_height == 0 {
        return None;
    }

    let par_num = if par.0 == 0 { 1 } else { par.0 };
    let par_den = if par.1 == 0 { 1 } else { par.1 };

    let aspect_num = u128::from(source_width).checked_mul(u128::from(par_num))?;
    let aspect_den = u128::from(source_height).checked_mul(u128::from(par_den))?;
    if aspect_num == 0 || aspect_den == 0 {
        return None;
    }

    let left = aspect_num.checked_mul(target.den)?;
    let right = target.num.checked_mul(aspect_den)?;

    let (width, height) = if left == right {
        (output_width, output_height)
    } else if left > right {
        let height = scaled_height(output_height, aspect_num, aspect_den, target)?;
        (output_width, height)
    } else {
        let width = scaled_width(output_width, aspect_num, aspect_den, target)?;
        (width, output_height)
    };

    let width = width.clamp(1, output_width.max(1));
    let height = height.clamp(1, output_height.max(1));
    let x = output_width.saturating_sub(width) / 2;
    let y = output_height.saturating_sub(height) / 2;

    Some(Geometry {
        x,
        y,
        width,
        height,
    })
}

fn scaled_height(
    output_height: u32,
    aspect_num: u128,
    aspect_den: u128,
    target: Target,
) -> Option<u32> {
    let numerator = u128::from(output_height)
        .checked_mul(target.num)?
        .checked_mul(aspect_den)?;
    let denominator = target.den.checked_mul(aspect_num)?;
    if denominator == 0 {
        return Some(output_height);
    }

    Some(clamp_u128(numerator / denominator, output_height))
}

/// The width of a picture as tall as the frame: its share of the frame's width is its shape over the frame's
/// shown shape (`target`), whatever the frame's pixels are.
fn scaled_width(
    output_width: u32,
    aspect_num: u128,
    aspect_den: u128,
    target: Target,
) -> Option<u32> {
    let numerator = u128::from(output_width)
        .checked_mul(aspect_num)?
        .checked_mul(target.den)?;
    let denominator = aspect_den.checked_mul(target.num)?;
    if denominator == 0 {
        return Some(output_width);
    }

    Some(clamp_u128(numerator / denominator, output_width))
}

fn clamp_u128(value: u128, max: u32) -> u32 {
    if value > u128::from(max) {
        max
    } else {
        u32::try_from(value).unwrap_or(max)
    }
}

/// Draws the picture into a black frame of `output` at `placement`, cut to the frame: the HD transcode's scaler
/// (the columns' and rows' positions worked out once, the rows shared between the cores; M6.365).
fn render_rgb(
    rgba: &[u8],
    source_width: u32,
    source_height: u32,
    placement: Placement,
    output: (u32, u32),
) -> Option<Vec<u8>> {
    render_rgb_filtered(rgba, (source_width, source_height), placement, output).or_else(|| {
        crate::hd::render_rgb_placed(
            rgba,
            (source_width, source_height),
            (placement.x, placement.y, placement.width, placement.height),
            output,
        )
    })
}

/// The most samples a slide is scaled to before it is cut to the frame: four frames' worth (a picture filling a
/// frame of another shape reaches past it by far less).
const MOST_SCALED_FRAMES: u64 = 4;

/// M6.650: a slide scaled with the filtered scaler (a photo made smaller averaged over the pixels each new one
/// covers, made larger by the Lanczos kernel), not sampled two by two: a 4000-pixel photo on a DVD is made more
/// than five times smaller, and its fine detail shimmered as aliasing. A placement reaching past the frame is
/// scaled whole and cut. `None` (the two-by-two sampling then) when the placement is too large.
fn render_rgb_filtered(
    rgba: &[u8],
    source: (u32, u32),
    placement: Placement,
    (output_width, output_height): (u32, u32),
) -> Option<Vec<u8>> {
    let (x, y) = (placement.x, placement.y);
    let (width, height) = (placement.width, placement.height);
    let inside = x >= 0
        && y >= 0
        && x.checked_add(i64::from(width))? <= i64::from(output_width)
        && y.checked_add(i64::from(height))? <= i64::from(output_height);
    if inside {
        let (x, y) = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
        return crate::resample::render_rgb_filtered(
            rgba,
            source,
            (x, y, width, height),
            (output_width, output_height),
        );
    }
    let frame = u64::from(output_width).checked_mul(u64::from(output_height))?;
    if u64::from(width).checked_mul(u64::from(height))? > frame.checked_mul(MOST_SCALED_FRAMES)? {
        return None;
    }
    let whole =
        crate::resample::render_rgb_filtered(rgba, source, (0, 0, width, height), (width, height))?;
    let (ow, oh) = (
        usize::try_from(output_width).ok()?,
        usize::try_from(output_height).ok()?,
    );
    let mut rgb = vec![0u8; ow.checked_mul(oh)?.checked_mul(3)?];
    let pw = usize::try_from(width).ok()?;
    let left_at = usize::try_from(x.max(0)).ok()?;
    let (left, top) = (x.max(0), y.max(0));
    let right = x
        .checked_add(i64::from(width))?
        .min(i64::from(output_width));
    let bottom = y
        .checked_add(i64::from(height))?
        .min(i64::from(output_height));
    if left >= right || top >= bottom {
        return Some(rgb);
    }
    let columns = usize::try_from(right - left).ok()?;
    let from_x = usize::try_from(left - x).ok()?;
    for row in top..bottom {
        let from_y = usize::try_from(row - y).ok()?;
        let to_y = usize::try_from(row).ok()?;
        let from = (from_y.checked_mul(pw)?.checked_add(from_x)?).checked_mul(3)?;
        let to = to_y.checked_mul(ow)?.checked_add(left_at)?.checked_mul(3)?;
        let line = whole.get(from..from.checked_add(columns * 3)?)?;
        rgb.get_mut(to..to.checked_add(columns * 3)?)?
            .copy_from_slice(line);
    }
    Some(rgb)
}

/// [`render_rgb`] a pixel at a time, as it was before M6.365: what its result is checked against.
#[cfg(test)]
fn render_rgb_one_by_one(
    rgba: &[u8],
    source_width: u32,
    source_height: u32,
    placement: Placement,
    output: (u32, u32),
) -> Option<Vec<u8>> {
    let (output_width, output_height) = output;
    let width_px = output_width as usize;
    let height = output_height as usize;
    let size = width_px.checked_mul(height)?.checked_mul(3)?;
    let mut rgb = vec![0u8; size];

    let start_x = placement.x.max(0);
    let start_y = placement.y.max(0);
    let end_x = placement
        .x
        .checked_add(i64::from(placement.width))?
        .min(i64::from(output_width));
    let end_y = placement
        .y
        .checked_add(i64::from(placement.height))?
        .min(i64::from(output_height));

    for y in start_y..end_y {
        for x in start_x..end_x {
            // Inside the frame and the placement, so these fit.
            let offset_x = u32::try_from(x.saturating_sub(placement.x)).ok()?;
            let offset_y = u32::try_from(y.saturating_sub(placement.y)).ok()?;
            let sx = crate::hd::source_coordinate(offset_x, 0, placement.width, source_width);
            let sy = crate::hd::source_coordinate(offset_y, 0, placement.height, source_height);
            let pixel = crate::hd::sample_bilinear(rgba, source_width, source_height, sx, sy)?;
            write_rgb(
                &mut rgb,
                width_px,
                u32::try_from(y).ok()?,
                u32::try_from(x).ok()?,
                pixel,
            )?;
        }
    }

    Some(rgb)
}

#[cfg(test)]
fn write_rgb(rgb: &mut [u8], output_width: usize, y: u32, x: u32, pixel: [u8; 3]) -> Option<()> {
    let row = usize::try_from(y).ok()?.checked_mul(output_width)?;
    let col = usize::try_from(x).ok()?;
    let index = row.checked_add(col)?.checked_mul(3)?;
    let end = index.checked_add(3)?;
    let slot = rgb.get_mut(index..end)?;
    slot.copy_from_slice(&pixel);
    Some(())
}

fn write_silent_wav(path: &Path, sample_frames: usize) -> Result<(), TranscodeError> {
    let channels: u16 = 2;
    let bits: u16 = 16;

    let block_align = channels
        .checked_mul(bits / 8)
        .ok_or_else(|| unsupported("WAV block align overflow"))?;
    let byte_rate = audio::SAMPLE_RATE
        .checked_mul(u32::from(block_align))
        .ok_or_else(|| unsupported("WAV byte rate overflow"))?;

    let data_size = sample_frames
        .checked_mul(usize::from(block_align))
        .ok_or_else(|| unsupported("WAV data size overflow"))?;
    let data_size_u32 =
        u32::try_from(data_size).map_err(|_| unsupported("WAV data size too large"))?;
    let file_size = data_size_u32
        .checked_add(36)
        .ok_or_else(|| unsupported("WAV file size too large"))?;

    let file = File::create(path).map_err(|error| io_error(path, error))?;
    let mut writer = BufWriter::new(file);

    writer
        .write_all(b"RIFF")
        .map_err(|error| io_error(path, error))?;
    write_u32_le(path, &mut writer, file_size)?;
    writer
        .write_all(b"WAVE")
        .map_err(|error| io_error(path, error))?;
    writer
        .write_all(b"fmt ")
        .map_err(|error| io_error(path, error))?;
    write_u32_le(path, &mut writer, 16)?;
    write_u16_le(path, &mut writer, 1)?;
    write_u16_le(path, &mut writer, channels)?;
    write_u32_le(path, &mut writer, audio::SAMPLE_RATE)?;
    write_u32_le(path, &mut writer, byte_rate)?;
    write_u16_le(path, &mut writer, block_align)?;
    write_u16_le(path, &mut writer, bits)?;
    writer
        .write_all(b"data")
        .map_err(|error| io_error(path, error))?;
    write_u32_le(path, &mut writer, data_size_u32)?;

    let zeros = [0u8; 8192];
    let mut remaining = data_size;

    while remaining > 0 {
        let n = remaining.min(zeros.len());
        let chunk = zeros
            .get(..n)
            .ok_or_else(|| unsupported("zero chunk out of range"))?;
        writer
            .write_all(chunk)
            .map_err(|error| io_error(path, error))?;
        remaining -= n;
    }

    writer.flush().map_err(|error| io_error(path, error))?;
    Ok(())
}

fn write_u32_le<W: Write>(path: &Path, writer: &mut W, value: u32) -> Result<(), TranscodeError> {
    writer
        .write_all(&value.to_le_bytes())
        .map_err(|error| io_error(path, error))
}

fn write_u16_le<W: Write>(path: &Path, writer: &mut W, value: u16) -> Result<(), TranscodeError> {
    writer
        .write_all(&value.to_le_bytes())
        .map_err(|error| io_error(path, error))
}

#[cfg(test)]
mod tests {
    use super::{FOUR_THREE, Placement, SIXTEEN_NINE, SlideFit, placement, slide_picture};

    /// An RGB PNG at `path` of `size` pixels, `pixel` giving each one's bytes: all of them.
    #[allow(clippy::unwrap_used)]
    fn png(
        path: &std::path::Path,
        size: (u32, u32),
        pixel: impl Fn(u32, u32) -> Vec<u8>,
    ) -> Vec<u8> {
        let mut data = Vec::new();
        for y in 0..size.1 {
            for x in 0..size.0 {
                data.extend(pixel(x, y));
            }
        }
        let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        let mut encoder = png::Encoder::new(file, size.0, size.1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&data).unwrap();
        data
    }

    /// M6.1046: a photo of many megapixels, made smaller while it is read, is placed as the whole one is and drawn with
    /// its detail, in every fit and as a still and a moving slide's picture; one shown pixel for pixel is read whole.
    #[test]
    fn a_large_photo_is_drawn_as_the_whole_one() {
        #![allow(clippy::unwrap_used)]
        let dir = disccraft_test_support::TempDir::new("slide-large-photo").unwrap();
        for (name, size) in [("wide.png", (6400u32, 3900u32)), ("tall.png", (3900, 6400))] {
            let path = dir.join(name);
            // Rings growing finer to the outside (down to 5 of a frame's pixels), over a slope.
            let rgb = png(&path, size, |x, y| {
                let (x, y) = (f64::from(x) - 3000.0, f64::from(y) - 2000.0);
                let ring = (x.mul_add(x, y * y) / 60_000.0).sin() * 60.0;
                let level = |slope: f64| (128.0 + ring + slope).clamp(0.0, 255.0) as u8;
                vec![level(x / 80.0), level(y / 80.0), level(-x / 80.0)]
            });
            let pixels = rgb.as_chunks::<3>().0.iter();
            let whole: Vec<u8> = pixels.flat_map(|&[r, g, b]| [r, g, b, 255]).collect();
            for (output, target) in [((720, 480), FOUR_THREE), ((1920, 1080), SIXTEEN_NINE)] {
                for fit in [SlideFit::ScaleAndMatte, SlideFit::ScaleAndCrop] {
                    let slide = slide_picture(&path, output, target, (fit, false)).unwrap();
                    let place = placement(size.0, size.1, (1, 1), output, target, fit).unwrap();
                    assert_eq!(slide.placement, place);
                    let least = |side: u32, whole: u32| (side * 2).min(whole);
                    assert!(slide.width >= least(place.width, size.0));
                    assert!(slide.height >= least(place.height, size.1));
                    if output.0 == 720 {
                        assert!(slide.width <= size.0 / 2, "{}", slide.width);
                    }
                    let drawn = slide.frame(output).unwrap();
                    let expected = super::render_rgb(&whole, size.0, size.1, place, output);
                    let expected = expected.unwrap();
                    let squares: u64 = drawn
                        .iter()
                        .zip(&expected)
                        .map(|(a, b)| u64::from(a.abs_diff(*b)).pow(2))
                        .sum();
                    let mean = squares as f64 / drawn.len() as f64;
                    let psnr = 10.0 * (255.0 * 255.0 / mean.max(1e-6)).log10();
                    assert!(psnr > 40.0, "{name} {output:?} {fit:?}: {psnr:.1} dB");
                }
            }
            let fit = (SlideFit::NoScale, false);
            let slide = slide_picture(&path, (720, 480), FOUR_THREE, fit).unwrap();
            assert_eq!((slide.width, slide.height), size);
        }
    }

    /// M6.1046: a photo that takes more than 512 MB decoded (179 megapixels, 134 with an alpha channel), which the media
    /// reader refuses, is a slide.
    #[test]
    fn a_photo_of_140_megapixels_is_a_slide() {
        #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
        use std::io::Write as _;
        let dir = disccraft_test_support::TempDir::new("slide-huge-photo").unwrap();
        let path = dir.join("huge.png");
        let file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        let mut encoder = png::Encoder::new(file, 14_000, 10_000);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().unwrap();
        let mut rows = writer.stream_writer().unwrap();
        let half = |level: u8| [level, level, level, 255].repeat(7000);
        let row = [half(60), half(190)].concat();
        for _ in 0..10_000 {
            rows.write_all(&row).unwrap();
        }
        rows.finish().unwrap();
        writer.finish().unwrap();
        let fit = (SlideFit::ScaleAndMatte, false);
        let slide = slide_picture(&path, (720, 480), FOUR_THREE, fit).unwrap();
        let frame = slide.frame((720, 480)).unwrap();
        let middle = &frame[240 * 720 * 3..][..720 * 3];
        assert_eq!((middle[100 * 3], middle[600 * 3]), (60, 190));
        // And wherever else a picture is shown, as a title's still.
        let (_, _, rgb) = crate::first_frame(&path).unwrap();
        let middle = &rgb[240 * 720 * 3..][..720 * 3];
        assert_eq!((middle[100 * 3], middle[600 * 3]), (60, 190));
    }

    /// M6.365: the two-by-two scaler gives, byte for byte, what the pixel-at-a-time one gave: inside the frame,
    /// reaching past each edge (pan and zoom), enlarged and reduced, with see-through pixels, and wholly outside.
    /// (M6.650: the slideshow scales with the filtered scaler; this one is what is left when a placement is too
    /// large for it.)
    #[test]
    fn the_slide_scaler_gives_the_pixel_at_a_time_bytes() {
        let (sw, sh) = (37u32, 23u32);
        let mut seed = 77u32;
        let rgba: Vec<u8> = (0..sw * sh * 4)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 16) as u8
            })
            .collect();
        let opaque: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|[r, g, b, _]| [*r, *g, *b, 255])
            .collect();
        for picture in [&opaque, &rgba] {
            for (x, y, width, height) in [
                (10, 8, 700, 460),
                (-40, -30, 800, 540),
                (300, 200, 1000, 900),
                (-500, 100, 600, 50),
                (0, 0, 1, 1),
                (720, 0, 20, 20),
                (-10, -10, 5, 5),
                (5, 3, 20, 11),
            ] {
                let placement = Placement {
                    x,
                    y,
                    width,
                    height,
                };
                assert_eq!(
                    crate::hd::render_rgb_placed(
                        picture,
                        (sw, sh),
                        (x, y, width, height),
                        (720, 480)
                    ),
                    super::render_rgb_one_by_one(picture, sw, sh, placement, (720, 480)),
                    "{x} {y} {width} {height}"
                );
            }
        }
    }

    /// M6.650: a slide is scaled with the filtered scaler: a fine checkerboard photo made smaller averages to grey
    /// (sampled two by two it showed a pattern), inside the frame and reaching past it (cut to the frame, black
    /// around a letterboxed one); a placement too large for it falls back to the two-by-two scaler.
    #[test]
    #[allow(clippy::indexing_slicing)]
    fn a_slide_is_scaled_with_the_filter() {
        let (sw, sh) = (2000u32, 1500u32);
        let rgba: Vec<u8> = (0..sh)
            .flat_map(|y| {
                (0..sw).flat_map(move |x| {
                    let value = if (x + y) % 2 == 0 { 255 } else { 0 };
                    [value, value, value, 255]
                })
            })
            .collect();
        let range = |rgb: &[u8]| {
            rgb.iter()
                .fold((255u8, 0u8), |(low, high), v| (low.min(*v), high.max(*v)))
        };
        // Letterboxed inside the frame.
        let fit = Placement {
            x: 40,
            y: 0,
            width: 640,
            height: 480,
        };
        let rgb = super::render_rgb(&rgba, sw, sh, fit, (720, 480)).unwrap();
        let picture: Vec<u8> = rgb
            .chunks(720 * 3)
            .flat_map(|row| row[40 * 3..680 * 3].to_vec())
            .collect();
        let (low, high) = range(&picture);
        assert!(low >= 100 && high <= 155, "{low}..{high}");
        assert_eq!(&rgb[..3], [0, 0, 0]);
        let bilinear =
            crate::hd::render_rgb_placed(&rgba, (sw, sh), (40, 0, 640, 480), (720, 480)).unwrap();
        let (low, high) = range(&bilinear[40 * 3..680 * 3]);
        assert!(high - low > 150, "{low}..{high}");
        // Filling the frame, reaching past its top and bottom: cut, every pixel grey.
        let fill = Placement {
            x: 0,
            y: -30,
            width: 720,
            height: 540,
        };
        let rgb = super::render_rgb(&rgba, sw, sh, fill, (720, 480)).unwrap();
        assert_eq!(rgb.len(), 720 * 480 * 3);
        let (low, high) = range(&rgb);
        assert!(low >= 100 && high <= 155, "{low}..{high}");
        // Far larger than the frame: the two-by-two scaler.
        let huge = Placement {
            x: -2000,
            y: -2000,
            width: 6000,
            height: 4500,
        };
        assert_eq!(
            super::render_rgb(&rgba, sw, sh, huge, (720, 480)),
            crate::hd::render_rgb_placed(&rgba, (sw, sh), (-2000, -2000, 6000, 4500), (720, 480))
        );
    }

    /// M6.294: a slide whose alpha channel is ignored keeps its colours, every pixel opaque.
    #[test]
    fn an_ignored_alpha_channel_is_opaque() {
        let mut rgba = vec![200, 100, 50, 128, 10, 20, 30, 0];
        super::make_opaque(&mut rgba);
        assert_eq!(rgba, vec![200, 100, 50, 255, 10, 20, 30, 255]);
    }
    use super::{
        SlideTransition, Transition, cut_frames, transition_alpha, transition_frame,
        transition_half_frames,
    };
    use std::error::Error;

    /// A wide (2:1) vector slide is rendered sharp and letterboxed into the 4:3 frame.
    /// A zoom in starts with the picture as it is and ends enlarged about its centre; a pan without zoom keeps the
    /// enlarged size and travels from one side to the other; no motion leaves the picture alone.
    #[test]
    fn pan_and_zoom_move_the_picture() {
        use super::{Motion, MovingSlide};
        // A 16 x 8 frame, black with one white column at x = 12.
        let rgba: Vec<u8> = (0..16 * 8)
            .flat_map(|at| {
                let level = if at % 16 == 12 { 255 } else { 0 };
                [level, level, level, 255]
            })
            .collect();
        let rgb: Vec<u8> = (0..16 * 8 * 4)
            .filter(|at| at % 4 != 3)
            .filter_map(|at| rgba.get(at).copied())
            .collect();
        let slide = MovingSlide::new(&rgba, (16, 8), (0, 0, 16, 8), (16, 8));
        let frame = |motion: Motion, t: f32| {
            slide
                .as_ref()
                .and_then(|slide| slide.frame(motion.at(t)))
                .unwrap_or_default()
        };
        // The x of the brightest pixel in the middle row.
        let bright = |frame: &[u8]| -> usize {
            (0..16)
                .max_by_key(|x| frame.get((4 * 16 + x) * 3).copied().unwrap_or(0))
                .unwrap_or(0)
        };
        let zoom_in = Motion {
            pan: (0, 0),
            zoom: 1,
        };
        assert_eq!(frame(zoom_in, 0.0), rgb);
        // Enlarged about the centre (x = 8): the column moves outwards.
        assert!(bright(&frame(zoom_in, 1.0)) >= 12);
        assert_eq!(zoom_in.at(0.0).0, 1.0);
        assert!((zoom_in.at(1.0).0 - super::MOTION_SCALE).abs() < 1e-6);
        let zoom_out = Motion {
            pan: (0, 0),
            zoom: -1,
        };
        assert_eq!(frame(zoom_out, 1.0), rgb);

        // The picture moving left: the view's centre goes from left of the middle to right of it.
        let left = Motion {
            pan: (-1, 0),
            zoom: 0,
        };
        let (scale, first, _) = left.at(0.0);
        let (_, last, _) = left.at(1.0);
        assert!((scale - super::MOTION_SCALE).abs() < 1e-6);
        assert!(first < 0.0 && last > 0.0 && (first + last).abs() < 1e-6);
        let right = Motion {
            pan: (1, 0),
            zoom: 0,
        };
        assert!(right.at(0.0).1 > 0.0 && right.at(1.0).1 < 0.0);
        let up = Motion {
            pan: (0, -1),
            zoom: 0,
        };
        assert!(up.at(0.0).2 < 0.0 && up.at(1.0).2 > 0.0 && up.at(0.5).1 == 0.0);

        let still = Motion {
            pan: (0, 0),
            zoom: 0,
        };
        assert_eq!(frame(still, 0.7), rgb);
    }

    /// M6.801: a slide moves by the same step in every frame that shows it, through the transitions at its cuts too.
    #[test]
    fn a_slide_moves_through_its_transitions() {
        use super::{CutFrames, Show};
        let both = |half| CutFrames {
            before: half,
            after: half,
        };
        let show = Show {
            cuts: vec![both(0), both(15), both(10)],
            frames: &[60, 90, 40],
        };
        for (slide, shown) in [(0, 75), (1, 115), (2, 50)] {
            let step = 1.0 / (shown - 1) as f32;
            let moments: Vec<f32> = (0..shown)
                .map(|position| show.moment_of_lead(slide, position))
                .collect();
            assert_eq!(moments.first(), Some(&0.0));
            assert_eq!(moments.last(), Some(&1.0));
            for pair in moments.windows(2) {
                let &[from, to] = pair else { continue };
                assert!((to - from - step).abs() < 1e-5, "{slide}: {from} {to}");
            }
        }
        // Its own first frame comes after the transition's first half.
        assert!((show.moment(1, 0) - 15.0 / 114.0).abs() < 1e-6);
        assert_eq!(show.moment(0, 0), 0.0);
        // After its last frame the transition's second half shows it to the end.
        assert_eq!(show.moment(1, 99), 1.0);
        let one = Show {
            cuts: vec![both(0)],
            frames: &[1],
        };
        assert_eq!(one.moment(0, 0), 0.0);
        // M6.802: a held slide has come to its end on its own last frame, and stays there in the transition after it.
        let held = Show {
            cuts: vec![
                both(0),
                CutFrames {
                    before: 0,
                    after: 30,
                },
            ],
            frames: &[60, 90],
        };
        assert!(held.moment(0, 58) < 1.0);
        assert_eq!((held.moment(0, 59), held.moment(0, 89)), (1.0, 1.0));
        assert_eq!((held.moment(1, 0), held.moment(1, 89)), (0.0, 1.0));
    }

    /// M6.925: two pictures mixed without a call for every sample are what rounding each gives.
    #[test]
    fn mixed_samples_are_rounded() {
        let levels = |step: usize| (0..65_536).map(move |at| (at / step % 256) as u8);
        let (from, to): (Vec<u8>, Vec<u8>) = (levels(256).collect(), levels(1).collect());
        for part in 0..=60 {
            let alpha = part as f32 / 60.0;
            let mixed = super::blend_rgb(&from, &to, alpha);
            for ((a, b), mixed) in from.iter().zip(&to).zip(mixed) {
                let plain = (f32::from(*a) * (1.0 - alpha) + f32::from(*b) * alpha).round() as u8;
                assert_eq!(mixed, plain, "{a} to {b}, {alpha}");
            }
        }
    }

    /// M6.801: in a cross dissolve both slides go on moving: a line on each is further along in every frame that shows
    /// it (they had stood still there).
    #[test]
    fn slides_go_on_moving_while_they_dissolve() -> Result<(), Box<dyn Error>> {
        use super::{Canvas, Motion, SlideInput, SlideTransition, Transition, for_each_frame};
        let dir = disccraft_test_support::TempDir::new("transcode-moving-slides")?;
        // A red line on one photo, a blue one on the other, 24 pixels wide in the middle of 960 x 540.
        let mut slides = Vec::new();
        for (name, colour) in [("red.png", [255, 0, 0]), ("blue.png", [0, 0, 255])] {
            let path = dir.path().join(name);
            let file = std::io::BufWriter::new(std::fs::File::create(&path)?);
            let mut encoder = png::Encoder::new(file, 960, 540);
            encoder.set_color(png::ColorType::Rgb);
            let row = (0..960).flat_map(|x| {
                if (468..492).contains(&x) {
                    colour
                } else {
                    [0; 3]
                }
            });
            let picture = row.collect::<Vec<u8>>().repeat(540);
            encoder.write_header()?.write_image_data(&picture)?;
            slides.push(SlideInput {
                image: path,
                seconds: 2.0,
                fit: SlideFit::ScaleAndMatte,
                transition: None,
                motion: Some(Motion {
                    pan: (1, 0),
                    zoom: 0,
                }),
                opaque: false,
                held: false,
            });
        }
        let canvas = Canvas {
            width: 320,
            height: 180,
            target: SIXTEEN_NINE,
            fps: (10, 1),
            beside: true,
        };
        let transition = Transition {
            kind: SlideTransition::CrossDissolve,
            seconds: 1.0,
        };
        // Where each line's middle is in each frame, as the mean column weighed by its colour.
        let mut lines: [Vec<Option<f64>>; 2] = Default::default();
        for_each_frame(
            &slides,
            &[20, 20],
            transition,
            canvas,
            0..40,
            &mut |rgb, still| {
                assert_eq!(still, None);
                let row = rgb.get(90 * 320 * 3..91 * 320 * 3).unwrap_or_default();
                for (channel, line) in [0, 2].into_iter().zip(&mut lines) {
                    let levels = row.iter().skip(channel).step_by(3).map(|v| f64::from(*v));
                    let total: f64 = levels.clone().sum();
                    let places: f64 = levels.enumerate().map(|(x, v)| x as f64 * v).sum();
                    line.push((total > 60.0).then(|| places / total));
                }
                Ok(())
            },
        )?;
        // 25 frames each, five of them past the cut: the same step of the 34 pixels' way in each.
        for (line, shown) in lines.iter().zip([0..25, 15..40]) {
            assert_eq!(line.len(), 40);
            let places: Vec<f64> = line.iter().flatten().copied().collect();
            assert!(places.len().abs_diff(shown.len()) <= 2, "{line:?}");
            for pair in places.windows(2) {
                let &[from, to] = pair else { continue };
                assert!((0.7..2.6).contains(&(to - from)), "{from} {to}: {line:?}");
            }
        }
        Ok(())
    }

    /// M6.1029: the pictures from one on to another are those of the whole show, whatever slides they are drawn from.
    #[test]
    fn a_part_of_a_show_is_the_same_pictures() -> Result<(), Box<dyn Error>> {
        use super::{Canvas, SlideInput, SlideTransition, Transition, for_each_frame};
        let dir = disccraft_test_support::TempDir::new("transcode-part-of-a-show")?;
        let mut slides = Vec::new();
        for level in [0_u8, 50, 100, 150, 200] {
            let path = dir.path().join(format!("{level}.png"));
            let file = std::io::BufWriter::new(std::fs::File::create(&path)?);
            let encoder = png::Encoder::new(file, 16, 9);
            encoder.write_header()?.write_image_data(&[level; 16 * 9])?;
            slides.push(SlideInput {
                image: path,
                seconds: 1.0,
                fit: SlideFit::ScaleAndMatte,
                // (The third slide is cut to.)
                transition: (level == 100).then_some(Transition::NONE),
                motion: None,
                opaque: false,
                held: false,
            });
        }
        let canvas = Canvas {
            width: 32,
            height: 18,
            target: SIXTEEN_NINE,
            fps: (10, 1),
            beside: true,
        };
        let transition = Transition {
            kind: SlideTransition::CrossDissolve,
            seconds: 0.6,
        };
        let counts = [7, 10, 8, 10, 9];
        let drawn = |frames: std::ops::Range<u64>| {
            let mut pictures = Vec::new();
            for_each_frame(
                &slides,
                &counts,
                transition,
                canvas,
                frames,
                &mut |rgb, still| {
                    pictures.push((rgb.to_vec(), still));
                    Ok(())
                },
            )
            .map(|()| pictures)
        };
        let whole = drawn(0..44)?;
        assert_eq!(whole.len(), 44);
        for frames in [
            0..7,
            0..17,
            5..9,
            7..17,
            14..16,
            17..25,
            18..44,
            30..44,
            43..44,
        ] {
            let expected = whole.get(frames.start as usize..frames.end as usize);
            assert!(
                Some(drawn(frames.clone())?.as_slice()) == expected,
                "{frames:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn slides_are_matted_cropped_or_left_alone() {
        // A 2:1 picture in the 4:3 frame (720 anamorphic pixels wide, so 2:1 is 320 of the 480 lines).
        assert_eq!(
            placement(
                1440,
                720,
                (1, 1),
                (720, 480),
                FOUR_THREE,
                SlideFit::ScaleAndMatte
            ),
            Some(Placement {
                x: 0,
                y: 80,
                width: 720,
                height: 320
            })
        );
        // Cropped: as tall as the frame, wider than it, centred (sticks out on both sides).
        assert_eq!(
            placement(
                1440,
                720,
                (1, 1),
                (720, 480),
                FOUR_THREE,
                SlideFit::ScaleAndCrop
            ),
            Some(Placement {
                x: -180,
                y: 0,
                width: 1080,
                height: 480
            })
        );
        // Not scaled: pixel for pixel, centred.
        assert_eq!(
            placement(360, 240, (1, 1), (720, 480), FOUR_THREE, SlideFit::NoScale),
            Some(Placement {
                x: 180,
                y: 120,
                width: 360,
                height: 240
            })
        );
        assert_eq!(
            placement(0, 240, (1, 1), (720, 480), FOUR_THREE, SlideFit::NoScale),
            None
        );
    }

    /// A square picture fills three quarters of a 4:3 frame's width (540 of the 720 anamorphic pixels), and
    /// 1080 of an HD frame's 1920 square ones. (Up to M10.6 the width came from the frame's height: 360.)
    #[test]
    fn a_tall_slide_is_pillarboxed_at_its_shape() {
        assert_eq!(
            placement(
                600,
                600,
                (1, 1),
                (720, 480),
                FOUR_THREE,
                SlideFit::ScaleAndMatte
            ),
            Some(Placement {
                x: 90,
                y: 0,
                width: 540,
                height: 480
            })
        );
        assert_eq!(
            placement(
                600,
                600,
                (1, 1),
                (1920, 1080),
                SIXTEEN_NINE,
                SlideFit::ScaleAndMatte
            ),
            Some(Placement {
                x: 420,
                y: 0,
                width: 1080,
                height: 1080
            })
        );
        // A 4:3 SD frame's own anamorphic picture (8:9 pixels) fills it.
        assert_eq!(
            placement(
                720,
                480,
                (8, 9),
                (720, 480),
                FOUR_THREE,
                SlideFit::ScaleAndMatte
            ),
            Some(Placement {
                x: 0,
                y: 0,
                width: 720,
                height: 480
            })
        );
    }

    #[test]
    fn transitions_blend_towards_the_next_slide() {
        let from = vec![0_u8, 0, 0, 0, 0, 0];
        let to = vec![200_u8, 200, 200, 200, 200, 200];
        assert_eq!(
            transition_frame(SlideTransition::CrossDissolve, &from, &to, 0.5, 2),
            vec![100; 6]
        );
        // The wipe shows the next slide on the left of the edge.
        assert_eq!(
            transition_frame(SlideTransition::Wipe, &from, &to, 0.5, 2),
            vec![200, 200, 200, 0, 0, 0]
        );
        // A dip to black is black in the middle.
        assert_eq!(
            transition_frame(SlideTransition::DipToBlack, &from, &to, 0.5, 2),
            vec![0; 6]
        );
        assert_eq!(
            transition_frame(SlideTransition::DipToBlack, &from, &to, 0.75, 2),
            vec![100; 6]
        );
    }

    #[test]
    fn a_transition_never_swallows_a_slide() {
        // 30 frames each; a 20-frame half is cut to 15 (half of the shorter neighbour), the first slide has none.
        let cuts = |frames: &[u64], wanted: &[u64], held: &[bool]| -> Vec<(u64, u64)> {
            cut_frames(frames, wanted, held)
                .iter()
                .map(|cut| (cut.before, cut.after))
                .collect()
        };
        assert_eq!(
            cuts(&[30, 30, 10], &[20, 20, 20], &[]),
            [(0, 0), (15, 15), (5, 5)]
        );
        // Each cut has its own wanted half (a slide with its own transition).
        assert_eq!(
            cuts(&[30, 30, 30], &[20, 4, 0], &[false; 3]),
            [(0, 0), (4, 4), (0, 0)]
        );
        assert_eq!(cuts(&[30], &[20], &[true]), [(0, 0)]);
        // M6.802: after a held slide it comes whole after the cut, in at most half of the slide coming in.
        assert_eq!(
            cuts(
                &[30, 30, 60, 60],
                &[0, 4, 20, 20],
                &[true, true, false, true]
            ),
            [(0, 0), (0, 8), (0, 30), (20, 20)]
        );
        assert_eq!(transition_half_frames(Transition::NONE, (30_000, 1001)), 0);
        assert_eq!(
            transition_half_frames(
                Transition {
                    kind: SlideTransition::CrossDissolve,
                    seconds: 2.0
                },
                (25, 1)
            ),
            25
        );
        // 23.976 for an HD Blu-ray disc: a one-second half is 24 frames.
        assert_eq!(
            transition_half_frames(
                Transition {
                    kind: SlideTransition::CrossDissolve,
                    seconds: 2.0
                },
                (24_000, 1001)
            ),
            24
        );
        assert!(transition_alpha(0, 30) > 0.0);
        assert!(transition_alpha(29, 30) < 1.0);
    }

    #[test]
    fn a_vector_slide_is_letterboxed() -> Result<(), Box<dyn Error>> {
        let dir = std::env::temp_dir().join(format!("disccraft-slide-svg-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let svg = dir.join("wide.svg");
        std::fs::write(
            &svg,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="#0f0"/></svg>"##,
        )?;
        let rgb = slide_picture(
            &svg,
            (720, 480),
            FOUR_THREE,
            (SlideFit::ScaleAndMatte, false),
        )?
        .frame((720, 480))?;
        assert_eq!(rgb.len(), 720 * 480 * 3);
        let at = |x: usize, y: usize| {
            rgb.get((y * 720 + x) * 3..(y * 720 + x) * 3 + 3)
                .map(<[u8]>::to_vec)
        };
        // Black bars above and below, the drawing in the middle.
        assert_eq!(at(360, 10), Some(vec![0, 0, 0]));
        assert_eq!(at(360, 240), Some(vec![0, 255, 0]));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
