use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, GopStart};
use disccraft_mpeg2venc::{Standard, rgb_to_frame420, rgb_to_frame420_fields};
use filmcraft_frame::VideoFrame;
use filmcraft_time::{FrameRate, Tick};

use crate::source::Source;
use crate::{TICKS_PER_SECOND, TranscodeError, io_error};

const OUTPUT_WIDTH: u32 = 720;
/// Display aspect of the output frame: 4:3, or 16:9 when `wide` (set per call through `Target`).
#[derive(Clone, Copy)]
pub(crate) struct Target {
    pub(crate) num: u128,
    pub(crate) den: u128,
}

pub(crate) const FOUR_THREE: Target = Target { num: 4, den: 3 };
/// One over the largest difference between a frame-sized picture's shape and the frame's that still counts as the
/// frame's own (M6.644): 1/30, beyond the 720/704 of the two ways of counting a DVD pixel (2.3 %), far below the
/// difference between 4:3 and 16:9.
const SAME_FRAME_SHARE: u128 = 30;
pub(crate) const SIXTEEN_NINE: Target = Target { num: 16, den: 9 };
#[cfg(test)]
const FIXED_POINT_SHIFT: u32 = 16;
#[cfg(test)]
const FIXED_POINT_ONE: u64 = 1 << FIXED_POINT_SHIFT;

/// Rectangle where source content is placed in the DVD frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Geometry {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Compute the number of output frames for `duration` (film's 23.976 a second with `film`).
pub(crate) fn frame_count(duration: Tick, standard: Standard, film: bool) -> Option<u64> {
    let ticks = u64::try_from(duration.0).ok()?;
    let (fps_num, fps_den) = match (standard, film) {
        (Standard::Ntsc, true) => (24_000u64, 1_001u64),
        (Standard::Ntsc, false) => (30_000u64, 1_001u64),
        (Standard::Pal, _) => (25u64, 1u64),
    };

    let ticks_per_second = u64::try_from(TICKS_PER_SECOND).ok()?;
    let numerator = u128::from(ticks).checked_mul(u128::from(fps_num))?;
    let denominator = u128::from(ticks_per_second).checked_mul(u128::from(fps_den))?;
    if denominator == 0 {
        return None;
    }

    // The nearest frame: a 6.0 s clip is 180 frames at 29.97 (179.82), all of the source, as Encore makes it.
    u64::try_from(numerator.checked_add(denominator / 2)? / denominator).ok()
}

/// Encode all output frames into an MPEG-2 video elementary stream. VBR 2 pass ([`crate::RateMode::Vbr2Pass`])
/// goes over the pictures twice: the first pass only measures them, the second codes them by what it measured.
pub(crate) fn encode_video(
    source: &Source,
    output_path: &Path,
    options: &crate::TranscodeOptions,
    max_bitrate: u32,
    frames: u64,
    progress: &mut dyn FnMut(f32),
) -> Result<(), TranscodeError> {
    let config = encoder_config(options, max_bitrate);
    let fields = interlaced_output(source, options);
    let two_pass = options.mode == crate::RateMode::Vbr2Pass && frames > 1;
    let first = if two_pass {
        let mut encoder =
            Encoder::new(config.clone()).map_err(|e| TranscodeError::Encode(e.to_string()))?;
        encoder.set_quality(options.quality);
        encoder.set_b_frames(B_FRAMES);
        // M6.740: the first pass measures with Test Model 5's rate control, as before.
        encoder.set_first_pass();
        encoder.set_open_gops(true);
        if let Some(top_first) = fields {
            encoder.set_interlaced(top_first);
        }
        let mut stats = Vec::new();
        encode_pass(
            (source, fields),
            options,
            frames,
            &mut encoder,
            &mut |picture| {
                stats.push(picture.stats);
                Ok(())
            },
            &mut |fraction| progress(fraction * 0.5),
        )?;
        Some(stats)
    } else {
        None
    };

    // M6.741: one-pass VBR sees what every frame costs before it codes them (a target at the peak is a constant rate).
    let scanned =
        options.mode == crate::RateMode::Vbr && frames > 1 && config.bitrate < config.max_bitrate;
    let scan = if scanned {
        Some(scan_pass(
            (source, fields),
            options,
            frames,
            &mut |fraction| progress(fraction * SCAN_SHARE),
        )?)
    } else {
        None
    };

    let file = File::create(output_path).map_err(|error| io_error(output_path, error))?;
    let mut writer = BufWriter::new(file);
    let mut encoder = Encoder::new(config).map_err(|e| TranscodeError::Encode(e.to_string()))?;
    encoder.set_quality(options.quality);
    encoder.set_b_frames(B_FRAMES);
    // M6.740: one-pass VBR pays back what it spent beyond the target by the title's last picture.
    encoder.set_frame_count(frames);
    if let Some(scan) = scan {
        encoder.set_scan(scan);
    }
    // M6.658: the regular GOPs open (their leading B pictures predicted from the GOP before too); the GOPs a cell
    // starts on (`gop_starts`: chapters, a layer break) closed.
    encoder.set_open_gops(true);
    // An interlaced source's pictures with the field tools (M12.36): each macroblock transformed and predicted as a
    // frame or as two fields, the tools kept on the pictures where enough macroblocks take them.
    if let Some(top_first) = fields {
        encoder.set_interlaced(top_first);
    }
    if let Some(first) = &first {
        encoder.plan_second_pass(first);
    }
    let (from, span) = if two_pass {
        (0.5, 0.5)
    } else if scanned {
        (SCAN_SHARE, 1.0 - SCAN_SHARE)
    } else {
        (0.0, 1.0)
    };
    encode_pass(
        (source, fields),
        options,
        frames,
        &mut encoder,
        &mut |picture| {
            writer
                .write_all(&picture.data)
                .map_err(|error| io_error(output_path, error))
        },
        &mut |fraction| progress(from + fraction * span),
    )?;

    let tail = encoder.finish();
    writer
        .write_all(&tail)
        .map_err(|error| io_error(output_path, error))?;
    writer
        .flush()
        .map_err(|error| io_error(output_path, error))?;

    if frames == 0 {
        progress(1.0);
    }

    Ok(())
}

/// Whether the DVD made from `source` keeps its fields apart (M12.26), and the field that comes first (`true` for
/// the top one): interlaced video (by its MPEG-2 or H.264 headers) at the disc's own frame rate (1080i 59.94 or
/// 480i for NTSC, 1080i 50 or 576i for PAL), not made as film. Its fields are then scaled each on its own and the
/// pictures marked interlaced; anything else is scaled as whole frames.
fn interlaced_output(source: &Source, options: &crate::TranscodeOptions) -> Option<bool> {
    if options.film && options.standard == Standard::Ntsc {
        return None;
    }
    let top_first = match crate::field_type::field_type(source.path())? {
        crate::field_type::FieldType::UpperFirst => true,
        crate::field_type::FieldType::LowerFirst => false,
        crate::field_type::FieldType::Progressive => return None,
    };
    let rate = source.info().video.as_ref()?.frame_rate;
    let wanted = frame_rate(options.standard);
    let same = i128::from(rate.num) * i128::from(wanted.den)
        == i128::from(wanted.num) * i128::from(rate.den);
    (same && rate.den != 0).then_some(top_first)
}

/// B pictures between the reference pictures of a DVD title's video (M12.33): Encore's GOPs of M = 3 (I B B P …),
/// film under 3:2 pulldown too (M12.34).
pub(crate) const B_FRAMES: u8 = 2;

/// M6.741: the share of one-pass VBR's progress its scan ([`scan_pass`]) takes.
pub(crate) const SCAN_SHARE: f32 = 0.2;

/// One pass over the output frames: each is decoded, scaled and converted on a thread of its own, a few ahead of
/// `encoder` (which runs here, its slices on threads of their own), and each coded picture goes to `sink` in
/// decoding order.
/// `fields`: an interlaced source whose fields stay apart ([`interlaced_output`]).
fn encode_pass(
    (source, fields): (&Source, Option<bool>),
    options: &crate::TranscodeOptions,
    frames: u64,
    encoder: &mut Encoder,
    sink: &mut dyn FnMut(&disccraft_mpeg2venc::encoder::CodedPicture) -> Result<(), TranscodeError>,
    progress: &mut dyn FnMut(f32),
) -> Result<(), TranscodeError> {
    let standard = options.standard;
    let film = options.film && standard == Standard::Ntsc;
    let gop_size = u64::from(encoder_config(options, options.max_bitrate).gop_size);
    let most = if film {
        disccraft_mpeg2venc::encoder::MAX_FILM_GOP_FRAMES
    } else {
        disccraft_mpeg2venc::encoder::max_gop_frames(standard)
    };
    // An open GOP takes up to B_FRAMES frames of the GOP before it as its leading B pictures (M6.658): a GOP
    // stretched to a forced start stays that much shorter, so that it is still at most `most` frames.
    let stretch = most.saturating_sub(u64::from(B_FRAMES));
    let mut gops = GopPlanner::new(gop_size, stretch, &options.gop_starts);
    each_picture((source, fields), options, frames, &mut |index, frame420| {
        let pictures = encoder
            .push(&frame420, gops.starts(index))
            .map_err(|error| TranscodeError::Encode(error.to_string()))?;
        for picture in &pictures {
            sink(picture)?;
        }
        report_progress(progress, index, frames);
        crate::check_stop()
    })?;
    // The frames still waiting for a reference picture after them.
    for picture in &encoder
        .flush()
        .map_err(|error| TranscodeError::Encode(error.to_string()))?
    {
        sink(picture)?;
    }
    Ok(())
}

/// M6.741: one-pass VBR's scan ([`disccraft_mpeg2venc::encoder::Scan`]): the frames [`encode_pass`] will code, made
/// the same way, measured on the encoder's small copies before it codes them.
fn scan_pass(
    (source, fields): (&Source, Option<bool>),
    options: &crate::TranscodeOptions,
    frames: u64,
    progress: &mut dyn FnMut(f32),
) -> Result<disccraft_mpeg2venc::encoder::Scan, TranscodeError> {
    let mut scan = disccraft_mpeg2venc::encoder::Scan::new();
    each_picture((source, fields), options, frames, &mut |index, frame420| {
        scan.push(&frame420);
        report_progress(progress, index, frames);
        crate::check_stop()
    })?;
    Ok(scan)
}

/// The output frames of a pass, in display order, to `picture` with their numbers: each decoded, scaled and
/// converted on a thread of its own, a few ahead of `picture`.
fn each_picture(
    (source, fields): (&Source, Option<bool>),
    options: &crate::TranscodeOptions,
    frames: u64,
    picture: &mut dyn FnMut(u64, disccraft_mpeg2venc::Frame420) -> Result<(), TranscodeError>,
) -> Result<(), TranscodeError> {
    let standard = options.standard;
    let target = if options.wide {
        SIXTEEN_NINE
    } else {
        FOUR_THREE
    };
    let output_height = output_height(standard);
    let film = options.film && standard == Standard::Ntsc;
    let rate = if film {
        FrameRate::FPS_23_976
    } else {
        frame_rate(standard)
    };
    let out_width = u16::try_from(OUTPUT_WIDTH)
        .map_err(|_| TranscodeError::Unsupported("output width too large".to_string()))?;
    let out_height = u16::try_from(output_height)
        .map_err(|_| TranscodeError::Unsupported("output height too large".to_string()))?;

    let (decoded_sender, decoded) = std::sync::mpsc::sync_channel::<Stage>(PIPELINE_DEPTH);
    let (sender, receiver) = std::sync::mpsc::sync_channel::<
        Result<disccraft_mpeg2venc::Frame420, TranscodeError>,
    >(PIPELINE_DEPTH);
    let size = (out_width, out_height);
    let rendering = options.rendering;
    std::thread::scope(|scope| -> Result<(), TranscodeError> {
        // M6.576: decoding on a thread of its own, and the conversion on another, so that the next frame decodes while
        // this one is converted (each took half of a 1080p source's 3.5 milliseconds a picture, one after the other).
        let _ = scope.spawn(move || {
            // M6.655: an interlaced source whose fields do not stay apart (a film DVD of it, another rate): each picture
            // the moment of one field.
            // M6.662: an interlaced source whose fields stay apart, under "Use Maximum Render Quality": each frame
            // with the frames around it, for the moments of its two fields.
            let mut woven = (fields.is_none() || rendering.max_quality)
                .then(|| crate::deinterlace::Woven::of(source))
                .flatten();
            for index in 0..frames {
                let stage = (|| -> Result<Stage, TranscodeError> {
                    let time = rate.tick_of(frame_index_to_i64(index)?);
                    if rendering.frame_blend && source.between(time).is_some() {
                        // Two frames mixed (Encore's frame blending): made here, where the source is.
                        let make = || {
                            mixed_picture(
                                source,
                                time,
                                (size, target),
                                (rendering.max_quality, fields.is_some()),
                            )
                        };
                        return Ok(Stage::Ready(
                            picture_pool().map_or_else(make, |pool| pool.install(make)),
                        ));
                    }
                    // On the pictures' threads, as the conversion: what the decoder shares out, it shares out
                    // there, away from the encoder's slices.
                    let mut decode = || match (woven.as_mut(), fields) {
                        (Some(woven), Some(_)) => {
                            let top_first = woven.top_first();
                            let (now, around) = woven.around(source, time)?;
                            Ok(Stage::Fields(now, around, top_first))
                        }
                        (Some(woven), None) => woven.picture(source, time).map(Stage::Frame),
                        (None, _) => source.video_frame(time).map(Stage::Frame),
                    };
                    match picture_pool() {
                        Some(pool) => pool.install(decode),
                        None => decode(),
                    }
                })()
                .unwrap_or_else(|error| Stage::Ready(Err(error)));
                let failed = matches!(stage, Stage::Ready(Err(_)));
                // A closed channel: the conversion stopped; nothing more to do.
                if decoded_sender.send(stage).is_err() || failed {
                    break;
                }
            }
        });
        let _ = scope.spawn(move || {
            // Owned here, so that the decoding thread sees the channel closed when this one stops.
            let decoded = decoded;
            while let Ok(stage) = decoded.recv() {
                let picture = match stage {
                    Stage::Ready(picture) => picture,
                    Stage::Fields(frame, around, top_first) => {
                        let make = || match convert_moments(
                            &frame,
                            [around[0].as_deref(), around[1].as_deref()],
                            top_first,
                            (size, target),
                        ) {
                            Some(frame420) => Ok(frame420),
                            None => {
                                convert_frame(&frame, (size, target), (rendering.max_quality, true))
                            }
                        };
                        picture_pool().map_or_else(make, |pool| pool.install(make))
                    }
                    Stage::Frame(frame) => {
                        let make = || {
                            convert_frame(
                                &frame,
                                (size, target),
                                (rendering.max_quality, fields.is_some()),
                            )
                        };
                        // M6.575: on threads of its own, not the shared pool the encoder's slices run on: sharing it,
                        // the two waited on each other's work and a 1080p source's DVD went now 100, now 275 frames a
                        // second.
                        picture_pool().map_or_else(make, |pool| pool.install(make))
                    }
                };
                let failed = picture.is_err();
                // A closed channel: the encoder stopped (an error); nothing more to do.
                if sender.send(picture).is_err() || failed {
                    break;
                }
            }
        });
        // Owned by this closure, so an early return (an encode or write error) drops it: a decoding thread blocked
        // on a full channel then sees it closed and stops, instead of `scope` waiting for it forever.
        let receiver = receiver;
        for index in 0..frames {
            let frame420 = receiver
                .recv()
                .map_err(|_| TranscodeError::Encode("the decoder stopped early".to_string()))??;
            picture(index, frame420)?;
        }
        Ok(())
    })
}

/// What the decoding thread hands the conversion (M6.576): a decoded frame, or a picture made already (frames mixed,
/// or a failure).
enum Stage {
    Frame(std::sync::Arc<VideoFrame>),
    /// M6.662: an interlaced frame whose fields stay apart, with the frames before and after it, and whether the
    /// source's top field comes first.
    Fields(
        std::sync::Arc<VideoFrame>,
        [Option<std::sync::Arc<VideoFrame>>; 2],
        bool,
    ),
    Ready(Result<disccraft_mpeg2venc::Frame420, TranscodeError>),
}

/// M6.662: an interlaced `frame` whose fields stay apart, made a DVD picture of another height through its two fields'
/// moments ([`crate::deinterlace::both_moments`]): each scaled as a progressive picture ("Use Maximum Render Quality"'s
/// filter), the output's top field taken from the top field's moment and its bottom field from the other's. `None`
/// (scaled a field at a time instead): the picture keeps its height in the frame, or its planes are not taken.
fn convert_moments(
    frame: &VideoFrame,
    around: [Option<&VideoFrame>; 2],
    top_first: bool,
    (size, target): ((u16, u16), Target),
) -> Option<disccraft_mpeg2venc::Frame420> {
    let geometry = target_geometry(
        frame.width,
        frame.height,
        frame.par,
        u32::from(size.1),
        target,
    )?;
    if geometry.height == frame.height {
        return None;
    }
    let [top, bottom] = crate::deinterlace::both_moments(frame, around, top_first)?;
    let (top, bottom) = rayon::join(
        || crate::dvd_planes::plane_frame420(&top, size, target, true, false),
        || crate::dvd_planes::plane_frame420(&bottom, size, target, true, false),
    );
    let (top, bottom) = (top?, bottom?);
    let (width, height) = (usize::from(size.0), usize::from(size.1));
    let weave = crate::deinterlace::weave_lines;
    Some(disccraft_mpeg2venc::Frame420 {
        width: size.0,
        height: size.1,
        y: weave(&top.y, &bottom.y, width, height)?,
        cb: weave(&top.cb, &bottom.cb, width / 2, height / 2)?,
        cr: weave(&top.cr, &bottom.cr, width / 2, height / 2)?,
    })
}

/// `frame` as the DVD's picture of `size` at the display aspect `target`: on the graphics card when the conversion is
/// on (whole frames, M12.52), from the decoded planes (M6.575), or rendered through RGB; fields kept apart with
/// `fields`.
fn convert_frame(
    frame: &VideoFrame,
    (size, target): ((u16, u16), Target),
    (max_quality, fields): (bool, bool),
) -> Result<disccraft_mpeg2venc::Frame420, TranscodeError> {
    if !fields && let Some(frame420) = gpu_frame420(frame, size, target) {
        return Ok(frame420);
    }
    if let Some(frame420) =
        crate::dvd_planes::plane_frame420(frame, size, target, max_quality, fields)
    {
        return Ok(frame420);
    }
    let output_height = u32::from(size.1);
    let rgb = if fields {
        render_fields(frame, output_height, target)?
    } else {
        render_frame_with(frame, output_height, target, max_quality)?
    };
    rgb_to_420(size, &rgb, fields)
}

/// The DVD's picture at `time` of `source` mixed from the two frames around it (Encore's frame blending), through RGB.
fn mixed_picture(
    source: &Source,
    time: Tick,
    (size, target): ((u16, u16), Target),
    (max_quality, fields): (bool, bool),
) -> Result<disccraft_mpeg2venc::Frame420, TranscodeError> {
    let output_height = u32::from(size.1);
    let rgb = crate::blend::picture_at(source, time, true, &|frame| {
        if fields {
            render_fields(frame, output_height, target)
        } else {
            render_frame_with(frame, output_height, target, max_quality)
        }
    })?;
    rgb_to_420(size, &rgb, fields)
}

/// RGB24 of `size` as 4:2:0, each field's chroma on its own with `fields`.
fn rgb_to_420(
    (width, height): (u16, u16),
    rgb: &[u8],
    fields: bool,
) -> Result<disccraft_mpeg2venc::Frame420, TranscodeError> {
    if fields {
        rgb_to_frame420_fields(width, height, rgb)
    } else {
        rgb_to_frame420(width, height, rgb)
    }
    .map_err(|error| TranscodeError::Encode(error.to_string()))
}

/// The DVD picture at `time` of `source` scaled and converted on the graphics card (M12.52: BT.601 at limited range,
/// black around it), when [`crate::gpu_yuv::convert_placed`] takes it; `None`: made on the CPU.
fn gpu_frame420(
    frame: &VideoFrame,
    (width, height): (u16, u16),
    target: Target,
) -> Option<disccraft_mpeg2venc::Frame420> {
    if !crate::gpu_yuv::gpu_conversion() {
        return None;
    }
    let geometry = target_geometry(
        frame.width,
        frame.height,
        frame.par,
        u32::from(height),
        target,
    )?;
    crate::gpu_yuv::convert_placed(
        frame,
        (geometry.x, geometry.y, geometry.width, geometry.height),
        (u32::from(width), u32::from(height)),
        false,
    )
    .map(|[y, cb, cr]| disccraft_mpeg2venc::Frame420 {
        width,
        height,
        y,
        cb,
        cr,
    })
}

/// Where the GOPs start: every `gop` frames, and at each frame of `forced` (a chapter or a layer break) so a DVD
/// cell can begin exactly there; the regular count starts again from a forced start. A regular start that would
/// leave a GOP of at most [`SHORT_GOP`] frames before the next forced start is left out when the GOP can reach that
/// start within `max` frames (no needlessly tiny GOP just before a chapter).
pub(crate) struct GopPlanner {
    gop: u64,
    max: u64,
    forced: Vec<u64>,
    next_forced: usize,
    since_start: u64,
}

/// The shortest GOP worth keeping before a forced start, in frames.
const SHORT_GOP: u64 = 3;

impl GopPlanner {
    pub(crate) fn new(gop: u64, max: u64, forced: &[u64]) -> Self {
        let mut forced = forced.to_vec();
        forced.sort_unstable();
        forced.dedup();
        Self {
            gop: gop.max(1),
            max: max.max(gop.max(1)),
            forced,
            next_forced: 0,
            since_start: 0,
        }
    }

    /// Whether frame `index` (asked for in order, from 0) starts a GOP, and how: the first frame and a forced start
    /// a closed one (a DVD cell begins there), a regular one an open one (M6.658).
    pub(crate) fn starts(&mut self, index: u64) -> GopStart {
        while self
            .forced
            .get(self.next_forced)
            .is_some_and(|&frame| frame < index)
        {
            self.next_forced += 1;
        }
        let next_forced = self.forced.get(self.next_forced).copied();
        let start = if index == 0 || next_forced == Some(index) {
            true
        } else if self.since_start >= self.gop {
            // Stretch the GOP to a forced start a few frames away, rather than start a tiny one.
            !next_forced.is_some_and(|frame| {
                frame - index <= SHORT_GOP && self.since_start + (frame - index) <= self.max
            })
        } else {
            false
        };
        if start {
            self.since_start = 1;
        } else {
            self.since_start += 1;
        }
        if index == 0 || next_forced == Some(index) {
            GopStart::Closed
        } else if start {
            GopStart::Open
        } else {
            GopStart::Continue
        }
    }
}

/// How many converted pictures the decoding thread keeps ready ahead of the encoder.
const PIPELINE_DEPTH: usize = 8;

/// Compute letterbox/pillarbox geometry for a source frame.
pub(crate) fn target_geometry(
    source_width: u32,
    source_height: u32,
    par: (u32, u32),
    output_height: u32,
    target: Target,
) -> Option<Geometry> {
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
    // M6.644: a picture the size of the frame whose shape is the frame's up to how its pixels are counted fills it as
    // it is: ITU-R BT.601 takes 704 of the 720 pixels as the 4:3 or 16:9 picture (Adobe's and DV's 10:11 and 40:33,
    // PAL's 59:54 and 118:81), DiscCraft all 720 (8:9, 32:27). Such a 16:9 clip had been made 2 % narrower in
    // height, scaled down and letterboxed by a few lines; Encore keeps it as it is too.
    let same_frame = source_width == OUTPUT_WIDTH
        && source_height == output_height
        && left.abs_diff(right).checked_mul(SAME_FRAME_SHARE)? <= right;

    let (width, height) = if left == right || same_frame {
        (OUTPUT_WIDTH, output_height)
    } else if left > right {
        let height = scaled_height(output_height, aspect_num, aspect_den, target)?;
        (OUTPUT_WIDTH, height)
    } else {
        let width = scaled_width(output_height, aspect_num, aspect_den, target)?;
        (width, output_height)
    };

    let width = width.clamp(1, OUTPUT_WIDTH.max(1));
    let height = height.clamp(1, output_height.max(1));
    let x = OUTPUT_WIDTH.saturating_sub(width) / 2;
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

fn scaled_width(
    output_height: u32,
    aspect_num: u128,
    aspect_den: u128,
    target: Target,
) -> Option<u32> {
    let numerator = u128::from(output_height)
        .checked_mul(aspect_num)?
        .checked_mul(target.den)?;
    let denominator = aspect_den.checked_mul(target.num)?;
    if denominator == 0 {
        return Some(OUTPUT_WIDTH);
    }

    Some(clamp_u128(numerator / denominator, OUTPUT_WIDTH))
}

fn clamp_u128(value: u128, max: u32) -> u32 {
    if value > u128::from(max) {
        max
    } else {
        u32::try_from(value).unwrap_or(max)
    }
}

fn output_height(standard: Standard) -> u32 {
    if standard == Standard::Ntsc { 480 } else { 576 }
}

fn frame_rate(standard: Standard) -> FrameRate {
    if standard == Standard::Ntsc {
        FrameRate::FPS_29_97
    } else {
        FrameRate::FPS_25
    }
}

fn encoder_config(options: &crate::TranscodeOptions, max_bitrate: u32) -> EncoderConfig {
    // CBR: the target is also the maximum.
    let max_bitrate = if options.mode == crate::RateMode::Cbr {
        options.video_bitrate.clamp(1, max_bitrate.max(1))
    } else {
        max_bitrate
    };
    let film = options.film && options.standard == Standard::Ntsc;
    EncoderConfig {
        standard: options.standard,
        // Film: 12 pictures (half a second, 30 fields), as film DVDs commonly have.
        gop_size: match (options.standard, film) {
            (Standard::Ntsc, true) => 12,
            (Standard::Ntsc, false) => 15,
            (Standard::Pal, _) => 12,
        },
        bitrate: options.video_bitrate,
        max_bitrate,
        wide: options.wide,
        format: disccraft_mpeg2venc::encoder::Format::Sd,
        pulldown: film,
    }
}

fn frame_index_to_i64(index: u64) -> Result<i64, TranscodeError> {
    i64::try_from(index)
        .map_err(|_| TranscodeError::Unsupported("frame index too large".to_string()))
}

fn report_progress(progress: &mut dyn FnMut(f32), index: u64, frames: u64) {
    let done = index.checked_add(1).unwrap_or(frames);
    let fraction = if frames == 0 {
        1.0
    } else {
        (done as f64 / frames as f64) as f32
    };

    progress(fraction.clamp(0.0, 1.0));
}

fn render_source_frame(
    frame: &VideoFrame,
    output_height: u32,
    target: Target,
) -> Result<Vec<u8>, TranscodeError> {
    render_frame_with(frame, output_height, target, false)
}

/// `frame` in the DVD frame: scaled bilinearly, or with `max_quality` (Encore's "Use Maximum Render Quality")
/// by [`crate::resample`]'s filters.
fn render_frame_with(
    frame: &VideoFrame,
    output_height: u32,
    target: Target,
    max_quality: bool,
) -> Result<Vec<u8>, TranscodeError> {
    let geometry = target_geometry(frame.width, frame.height, frame.par, output_height, target)
        .ok_or_else(|| TranscodeError::Unsupported("invalid frame geometry".to_string()))?;
    let rgba = frame.to_rgba8();

    let rendered = if max_quality {
        crate::resample::render_rgb_filtered(
            &rgba,
            (frame.width, frame.height),
            (geometry.x, geometry.y, geometry.width, geometry.height),
            (OUTPUT_WIDTH, output_height),
        )
    } else {
        render_rgb(&rgba, frame.width, frame.height, geometry, output_height)
    };
    rendered.ok_or_else(|| TranscodeError::Unsupported("failed to render frame".to_string()))
}

/// `frame` (interlaced) in the DVD frame, each of its fields scaled on its own (M12.26): the bilinear scaler, also
/// with Encore's "Use Maximum Render Quality" (the filtered scaler takes whole frames).
fn render_fields(
    frame: &VideoFrame,
    output_height: u32,
    target: Target,
) -> Result<Vec<u8>, TranscodeError> {
    let geometry = target_geometry(frame.width, frame.height, frame.par, output_height, target)
        .ok_or_else(|| TranscodeError::Unsupported("invalid frame geometry".to_string()))?;
    let rgba = frame.to_rgba8();
    crate::hd::render_rgb_fields_at(
        &rgba,
        (frame.width, frame.height),
        (geometry.x, geometry.y, geometry.width, geometry.height),
        (OUTPUT_WIDTH, output_height),
    )
    .ok_or_else(|| TranscodeError::Unsupported("failed to render frame".to_string()))
}

/// The source picture scaled into `geometry` of the DVD frame, black around it. The work is the HD transcode's
/// scaler's (the same arithmetic as [`render_rgb_one_by_one`], with the columns' and rows' positions worked out
/// once and the rows shared between the cores): scaling was most of the time of a transcode to DVD.
fn render_rgb(
    rgba: &[u8],
    source_width: u32,
    source_height: u32,
    geometry: Geometry,
    output_height: u32,
) -> Option<Vec<u8>> {
    crate::hd::render_rgb_at(
        rgba,
        (source_width, source_height),
        (geometry.x, geometry.y, geometry.width, geometry.height),
        (OUTPUT_WIDTH, output_height),
    )
}

/// [`render_rgb`] a pixel at a time: what its result is checked against.
#[cfg(test)]
fn render_rgb_one_by_one(
    rgba: &[u8],
    source_width: u32,
    source_height: u32,
    geometry: Geometry,
    output_height: u32,
) -> Option<Vec<u8>> {
    let output_width = OUTPUT_WIDTH as usize;
    let height = output_height as usize;
    let size = output_width.checked_mul(height)?.checked_mul(3)?;
    let mut rgb = vec![0u8; size];

    let end_x = geometry.x.checked_add(geometry.width)?;
    let end_y = geometry.y.checked_add(geometry.height)?;

    for y in geometry.y..end_y {
        for x in geometry.x..end_x {
            let sx = source_coordinate(x, geometry.x, geometry.width, source_width);
            let sy = source_coordinate(y, geometry.y, geometry.height, source_height);
            let pixel = sample_bilinear(rgba, source_width, source_height, sx, sy)?;
            write_rgb(&mut rgb, output_width, y, x, pixel)?;
        }
    }

    Some(rgb)
}

#[cfg(test)]
fn source_coordinate(output_pos: u32, origin: u32, content_size: u32, source_size: u32) -> u64 {
    if content_size <= 1 || source_size <= 1 {
        return 0;
    }

    let offset = output_pos.saturating_sub(origin);
    let max_source = source_size.saturating_sub(1);
    let denom = content_size.checked_sub(1).unwrap_or(1);
    if max_source == 0 || denom == 0 {
        return 0;
    }

    let scaled = u64::from(offset)
        .checked_mul(u64::from(max_source))
        .and_then(|value| value.checked_mul(FIXED_POINT_ONE))
        .unwrap_or(0);

    scaled / u64::from(denom)
}

#[cfg(test)]
fn sample_bilinear(
    rgba: &[u8],
    source_width: u32,
    source_height: u32,
    sx: u64,
    sy: u64,
) -> Option<[u8; 3]> {
    let width = usize::try_from(source_width).ok()?;
    let height = usize::try_from(source_height).ok()?;
    if width == 0 || height == 0 {
        return None;
    }

    let x0 = usize::try_from(sx >> FIXED_POINT_SHIFT)
        .ok()?
        .min(width.saturating_sub(1));
    let y0 = usize::try_from(sy >> FIXED_POINT_SHIFT)
        .ok()?
        .min(height.saturating_sub(1));
    let x1 = x0.checked_add(1).unwrap_or(x0).min(width.saturating_sub(1));
    let y1 = y0
        .checked_add(1)
        .unwrap_or(y0)
        .min(height.saturating_sub(1));

    let fx = u32::try_from(sx & (FIXED_POINT_ONE - 1)).ok()?;
    let fy = u32::try_from(sy & (FIXED_POINT_ONE - 1)).ok()?;

    let p00 = pixel_at(rgba, width, x0, y0)?;
    let p01 = pixel_at(rgba, width, x1, y0)?;
    let p10 = pixel_at(rgba, width, x0, y1)?;
    let p11 = pixel_at(rgba, width, x1, y1)?;

    let c00 = composite_pixel(p00);
    let c01 = composite_pixel(p01);
    let c10 = composite_pixel(p10);
    let c11 = composite_pixel(p11);

    Some(interpolate_rgb(c00, c01, c10, c11, fx, fy))
}

#[cfg(test)]
fn pixel_at(rgba: &[u8], width: usize, x: usize, y: usize) -> Option<[u8; 4]> {
    let index = y.checked_mul(width)?.checked_add(x)?.checked_mul(4)?;
    let end = index.checked_add(4)?;
    let slice = rgba.get(index..end)?;
    if slice.len() != 4 {
        return None;
    }

    let mut pixel = [0u8; 4];
    pixel.copy_from_slice(slice);
    Some(pixel)
}

#[cfg(test)]
fn composite_pixel(pixel: [u8; 4]) -> [u8; 3] {
    let [r, g, b, a] = pixel;
    [
        composite_channel(r, a),
        composite_channel(g, a),
        composite_channel(b, a),
    ]
}

#[cfg(test)]
fn composite_channel(color: u8, alpha: u8) -> u8 {
    let value = (u32::from(color) * u32::from(alpha) + 127) / 255;
    u8::try_from(value).unwrap_or(255)
}

#[cfg(test)]
fn interpolate_rgb(
    c00: [u8; 3],
    c01: [u8; 3],
    c10: [u8; 3],
    c11: [u8; 3],
    fx: u32,
    fy: u32,
) -> [u8; 3] {
    let [r00, g00, b00] = c00;
    let [r01, g01, b01] = c01;
    let [r10, g10, b10] = c10;
    let [r11, g11, b11] = c11;

    [
        interpolate_channel(r00, r01, r10, r11, fx, fy),
        interpolate_channel(g00, g01, g10, g11, fx, fy),
        interpolate_channel(b00, b01, b10, b11, fx, fy),
    ]
}

#[cfg(test)]
fn interpolate_channel(c00: u8, c01: u8, c10: u8, c11: u8, fx: u32, fy: u32) -> u8 {
    let top =
        (u32::from(c00) * (FIXED_POINT_ONE as u32 - fx) + u32::from(c01) * fx) >> FIXED_POINT_SHIFT;
    let bottom =
        (u32::from(c10) * (FIXED_POINT_ONE as u32 - fx) + u32::from(c11) * fx) >> FIXED_POINT_SHIFT;
    let value = (top * (FIXED_POINT_ONE as u32 - fy) + bottom * fy) >> FIXED_POINT_SHIFT;

    u8::try_from(value).unwrap_or(255)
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

/// Calls `f(index, rgb)` for the first `frames` output frames of `source` (RGB24, 720 × 480 / 576, 4:3 letterboxed), at the DVD frame rate.
/// The frame at `time` as letterboxed RGB24 at the NTSC DVD frame size (720 x 480, 4:3).
pub(crate) fn rgb_frame_at(source: &Source, time: Tick) -> Result<Vec<u8>, TranscodeError> {
    let frame = source.video_frame(time)?;
    render_source_frame(&frame, output_height(Standard::Ntsc), FOUR_THREE)
}

/// The picture at `time` without the letterbox or pillarbox bars of [`rgb_frame_at`]: its part of the 720 x 480
/// frame, as (width, height, RGB24).
pub(crate) fn rgb_picture_at(
    source: &Source,
    time: Tick,
) -> Result<(u32, u32, Vec<u8>), TranscodeError> {
    let frame = source.video_frame(time)?;
    let height = output_height(Standard::Ntsc);
    let geometry = target_geometry(frame.width, frame.height, frame.par, height, FOUR_THREE)
        .ok_or_else(|| TranscodeError::Unsupported("invalid frame geometry".to_string()))?;
    let rgb = render_source_frame(&frame, height, FOUR_THREE)?;
    let crop = || -> Option<Vec<u8>> {
        let stride = usize::try_from(OUTPUT_WIDTH).ok()?.checked_mul(3)?;
        let left = usize::try_from(geometry.x).ok()?.checked_mul(3)?;
        let row_bytes = usize::try_from(geometry.width).ok()?.checked_mul(3)?;
        let mut out =
            Vec::with_capacity(row_bytes.checked_mul(usize::try_from(geometry.height).ok()?)?);
        for row in geometry.y..geometry.y.checked_add(geometry.height)? {
            let start = usize::try_from(row)
                .ok()?
                .checked_mul(stride)?
                .checked_add(left)?;
            out.extend_from_slice(rgb.get(start..start.checked_add(row_bytes)?)?);
        }
        Some(out)
    };
    let picture = crop()
        .ok_or_else(|| TranscodeError::Unsupported("failed to crop the picture".to_string()))?;
    Ok((geometry.width, geometry.height, picture))
}

/// Each of the first `frames` frames of `source` as the 720-wide frame of `standard`, letterboxed or pillarboxed for
/// a 16:9 screen when `wide` (an anamorphic widescreen menu, M6.406: it was always for a 4:3 one) or a 4:3 one.
pub(crate) fn for_each_rgb_frame(
    source: &Source,
    standard: Standard,
    frames: u64,
    wide: bool,
    f: &mut dyn FnMut(u64, &[u8]) -> Result<(), String>,
) -> Result<(), TranscodeError> {
    let output_height = output_height(standard);
    let rate = frame_rate(standard);
    let target = if wide { SIXTEEN_NINE } else { FOUR_THREE };
    for index in 0..frames {
        let time = rate.tick_of(frame_index_to_i64(index)?);
        let frame = source.video_frame(time)?;
        let rgb = render_source_frame(&frame, output_height, target)?;
        f(index, &rgb).map_err(TranscodeError::Encode)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

    use super::{FOUR_THREE, GopPlanner, SIXTEEN_NINE, target_geometry};
    use disccraft_mpeg2venc::encoder::GopStart;

    fn starts(gop: u64, max: u64, forced: &[u64], frames: u64) -> Vec<u64> {
        let mut planner = GopPlanner::new(gop, max, forced);
        (0..frames)
            .filter(|&index| planner.starts(index) != GopStart::Continue)
            .collect()
    }

    /// M6.658: the first frame and the forced starts (chapters, a layer break: a DVD cell begins there) start closed
    /// GOPs; the regular ones open GOPs.
    #[test]
    fn forced_starts_are_closed_and_regular_ones_open() {
        let mut planner = GopPlanner::new(15, 18, &[37]);
        let kinds: Vec<(u64, GopStart)> = (0..60)
            .map(|index| (index, planner.starts(index)))
            .filter(|(_, start)| *start != GopStart::Continue)
            .collect();
        assert_eq!(
            kinds,
            vec![
                (0, GopStart::Closed),
                (15, GopStart::Open),
                (30, GopStart::Open),
                (37, GopStart::Closed),
                (52, GopStart::Open),
            ]
        );
    }

    /// M14.1: GOPs every 15 frames, a forced start (a chapter) wherever it is with the count starting again from
    /// it, no tiny GOP just before a forced start when the GOP can stretch to it, and forced starts out of order or
    /// repeated are taken once.
    #[test]
    fn gops_start_at_the_forced_frames() {
        assert_eq!(starts(15, 18, &[], 46), vec![0, 15, 30, 45]);
        assert_eq!(starts(15, 18, &[37], 70), vec![0, 15, 30, 37, 52, 67]);
        // 47 is two frames after the regular start at 45: GOP 30 stretches to 17 frames instead.
        assert_eq!(starts(15, 18, &[47], 70), vec![0, 15, 30, 47, 62]);
        // Too far to stretch within 18 frames: the regular start stays.
        assert_eq!(starts(15, 16, &[47], 50), vec![0, 15, 30, 45, 47]);
        assert_eq!(starts(15, 18, &[37, 0, 37], 40), vec![0, 15, 30, 37]);
    }

    #[test]
    fn geometry_16_9_ntsc() -> Result<(), String> {
        let geometry =
            target_geometry(1920, 1080, (1, 1), 480, FOUR_THREE).ok_or("missing geometry")?;
        assert_eq!(geometry.width, 720);
        assert_eq!(geometry.height, 360);
        assert_eq!(geometry.x, 0);
        assert_eq!(geometry.y, 60);
        Ok(())
    }

    #[test]
    fn geometry_16_9_pal() -> Result<(), String> {
        let geometry =
            target_geometry(1920, 1080, (1, 1), 576, FOUR_THREE).ok_or("missing geometry")?;
        assert_eq!(geometry.width, 720);
        assert_eq!(geometry.height, 432);
        assert_eq!(geometry.x, 0);
        assert_eq!(geometry.y, 72);
        Ok(())
    }

    #[test]
    fn geometry_16_9_into_wide_frame_fills_it() -> Result<(), String> {
        let g = target_geometry(1920, 1080, (1, 1), 480, SIXTEEN_NINE).ok_or("missing geometry")?;
        assert_eq!((g.x, g.y, g.width, g.height), (0, 0, 720, 480));
        Ok(())
    }

    /// M6.644: a DVD-sized picture whose pixels are counted the ITU-R BT.601 way (704 of 720 the picture: Adobe's 40:33
    /// and 10:11, PAL's 118:81 and 59:54) or DiscCraft's (all 720) fills the frame as it is; one of the other shape is
    /// still letterboxed or pillarboxed.
    #[test]
    fn a_dvd_sized_picture_fills_the_frame_however_its_pixels_are_counted() -> Result<(), String> {
        for (height, par, target) in [
            (480, (40, 33), SIXTEEN_NINE),
            (480, (32, 27), SIXTEEN_NINE),
            (480, (10, 11), FOUR_THREE),
            (480, (8, 9), FOUR_THREE),
            (576, (118, 81), SIXTEEN_NINE),
            (576, (64, 45), SIXTEEN_NINE),
            (576, (59, 54), FOUR_THREE),
            (576, (16, 15), FOUR_THREE),
        ] {
            let g = target_geometry(720, height, par, height, target).ok_or("missing geometry")?;
            assert_eq!(
                (g.x, g.y, g.width, g.height),
                (0, 0, 720, height),
                "{par:?}"
            );
        }
        // A 4:3 picture on a 16:9 frame is pillarboxed, a 16:9 one on a 4:3 frame letterboxed.
        let g = target_geometry(720, 480, (10, 11), 480, SIXTEEN_NINE).ok_or("missing geometry")?;
        assert!(
            g.width < 560 && g.height == 480,
            "{:?}",
            (g.width, g.height)
        );
        let g = target_geometry(720, 480, (40, 33), 480, FOUR_THREE).ok_or("missing geometry")?;
        assert!(
            g.height < 380 && g.width == 720,
            "{:?}",
            (g.width, g.height)
        );
        // Another size is still fitted exactly.
        let g = target_geometry(704, 480, (40, 33), 480, SIXTEEN_NINE).ok_or("missing geometry")?;
        assert_eq!((g.width, g.height), (720, 480));
        Ok(())
    }

    #[test]
    fn geometry_4_3_full() -> Result<(), String> {
        let geometry =
            target_geometry(640, 480, (1, 1), 480, FOUR_THREE).ok_or("missing geometry")?;
        assert_eq!(geometry.width, 720);
        assert_eq!(geometry.height, 480);
        assert_eq!(geometry.x, 0);
        assert_eq!(geometry.y, 0);
        Ok(())
    }

    #[test]
    fn geometry_9_16_pillarbox() -> Result<(), String> {
        let geometry = target_geometry(9, 16, (1, 1), 480, FOUR_THREE).ok_or("missing geometry")?;
        assert_eq!(geometry.height, 480);
        assert!((i64::from(geometry.width) - 202).abs() <= 1);
        assert_eq!(geometry.x, (720 - geometry.width) / 2);
        assert_eq!(geometry.y, 0);
        Ok(())
    }
}

#[cfg(test)]
mod scaler_tests {
    use super::{Geometry, OUTPUT_WIDTH, render_rgb, render_rgb_one_by_one};

    /// M12.24: the scaler the DVD transcode uses now gives, byte for byte, what the one-pixel-at-a-time scaler
    /// gave: enlarged, reduced, letterboxed, pillarboxed, with see-through pixels, and one pixel large.
    #[test]
    fn the_shared_scaler_gives_the_same_picture() {
        let mut seed = 0x2545_F491_u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 24) as u8
        };
        for (sw, sh, height, geometry) in [
            (
                1920_u32,
                1080_u32,
                480_u32,
                (0_u32, 60_u32, 720_u32, 360_u32),
            ),
            (720, 480, 480, (0, 0, 720, 480)),
            (640, 480, 576, (0, 0, 720, 576)),
            (352, 240, 480, (90, 0, 540, 480)),
            (3, 2, 480, (10, 20, 700, 440)),
            (1, 1, 576, (0, 0, 720, 576)),
            (1440, 1080, 480, (0, 0, 720, 480)),
        ] {
            let pixels = usize::try_from(sw * sh * 4).unwrap_or(0);
            let rgba: Vec<u8> = (0..pixels).map(|_| next()).collect();
            let (x, y, width, height_in) = geometry;
            let geometry = Geometry {
                x,
                y,
                width,
                height: height_in,
            };
            let fast = render_rgb(&rgba, sw, sh, geometry, height);
            let slow = render_rgb_one_by_one(&rgba, sw, sh, geometry, height);
            assert!(fast.is_some(), "{sw}x{sh}");
            assert_eq!(
                fast.as_ref().map(Vec::len),
                usize::try_from(OUTPUT_WIDTH * height * 3).ok()
            );
            assert!(fast == slow, "{sw}x{sh} into 720x{height} at {geometry:?}");
        }
    }
}

/// The threads the DVD's pictures are made on (M6.575): a quarter of the processor's, two to eight; `None` when they
/// cannot be started (the shared pool is used then).
fn picture_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism().map_or(2, |n| (n.get() / 4).clamp(2, 8));
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|index| format!("disccraft-dvd-picture-{index}"))
            .build()
            .ok()
    })
    .as_ref()
}

/// M6.575: the planes' route against the RGB route it stands in for.
#[cfg(test)]
mod plane_route_tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic
    )]

    use super::{FOUR_THREE, SIXTEEN_NINE, Target, convert_moments, render_frame_with};
    use crate::dvd_planes::plane_frame420;
    use filmcraft_color::{ColorInfo, Matrix, Primaries, Range, Transfer};
    use filmcraft_frame::{Chroma, PixelData, VideoFrame};
    use std::sync::Arc;

    fn colour(matrix: Matrix) -> ColorInfo {
        ColorInfo {
            matrix,
            transfer: Transfer::Bt709,
            primaries: if matrix == Matrix::Bt601 {
                Primaries::Bt601_525
            } else {
                Primaries::Bt709
            },
            range: Range::Limited,
        }
    }

    /// A `width` x `height` picture of `chroma` sampling whose samples `sample(plane, x, y)` gives (plane 0 the luma).
    fn picture(
        (width, height): (u32, u32),
        chroma: Chroma,
        matrix: Matrix,
        sample: impl Fn(usize, usize, usize) -> u8,
    ) -> VideoFrame {
        let (w, h) = (width as usize, height as usize);
        let (cw, ch) = match chroma {
            Chroma::C420 => (w / 2, h / 2),
            Chroma::C422 => (w / 2, h),
            Chroma::C444 => (w, h),
        };
        let plane = |index: usize, pw: usize, ph: usize| -> Arc<Vec<u8>> {
            Arc::new(
                (0..ph)
                    .flat_map(|y| (0..pw).map(move |x| (x, y)))
                    .map(|(x, y)| sample(index, x, y))
                    .collect(),
            )
        };
        VideoFrame {
            width,
            height,
            data: PixelData::Yuv8 {
                planes: [plane(0, w, h), plane(1, cw, ch), plane(2, cw, ch)],
                chroma,
                alpha: None,
            },
            color: colour(matrix),
            // An SD picture's pixels make it 4:3 (8:9, as a DVD's or DV's); an HD one's are square.
            par: if width == 720 { (8, 9) } else { (1, 1) },
            pts: filmcraft_time::Tick(0),
        }
    }

    fn psnr(a: &[u8], b: &[u8]) -> f64 {
        let mse = a
            .iter()
            .zip(b)
            .map(|(x, y)| (f64::from(*x) - f64::from(*y)).powi(2))
            .sum::<f64>()
            / a.len() as f64;
        10.0 * (255.0 * 255.0 / mse.max(1e-9)).log10()
    }

    /// Smooth, in-gamut colours (the RGB route clips what lies outside R'G'B', the planes keep it): the planes'
    /// picture is the RGB route's, scaled down from HD (BT.709 to the DVD's BT.601), in the frame as it is (SD), or
    /// letterboxed.
    #[test]
    fn the_planes_make_the_rgb_routes_picture() {
        let smooth = |plane: usize, x: usize, y: usize| -> u8 {
            let wave = |v: usize, period: f64| (v as f64 / period).sin() * 0.5 + 0.5;
            match plane {
                0 => (40.0 + 150.0 * wave(x + 2 * y, 37.0)) as u8,
                1 => (110.0 + 30.0 * wave(x, 23.0)) as u8,
                _ => (115.0 + 25.0 * wave(y, 19.0)) as u8,
            }
        };
        let cases: [((u32, u32), Matrix, Target); 4] = [
            ((1920, 1080), Matrix::Bt709, FOUR_THREE),
            ((1280, 720), Matrix::Bt709, SIXTEEN_NINE),
            ((720, 480), Matrix::Bt601, FOUR_THREE),
            ((3840, 2160), Matrix::Bt709, SIXTEEN_NINE),
        ];
        for (size, matrix, target) in cases {
            let frame = picture(size, Chroma::C420, matrix, smooth);
            let planes = plane_frame420(&frame, (720, 480), target, false, false)
                .expect("the planes take it");
            let rgb = render_frame_with(&frame, 480, target, false).unwrap();
            let old = disccraft_mpeg2venc::rgb_to_frame420(720, 480, &rgb).unwrap();
            let (y, u, v) = (
                psnr(&planes.y, &old.y),
                psnr(&planes.cb, &old.cb),
                psnr(&planes.cr, &old.cr),
            );
            eprintln!("{size:?}: Y {y:.1} U {u:.1} V {v:.1} dB from the RGB route");
            assert!(
                y >= 45.0 && u >= 40.0 && v >= 40.0,
                "{size:?}: Y {y:.1} U {u:.1} V {v:.1} dB"
            );
        }
    }

    /// M6.662: an interlaced picture made a DVD picture of another height through its fields' moments. Where nothing
    /// moves (the frames around it the same) each moment is the frame as it is, so the DVD's picture is the frame scaled
    /// whole, both its fields from every line; a picture that keeps its height is left to the field-wise scaling.
    #[test]
    fn a_still_interlaced_picture_is_scaled_whole() {
        let detail = |plane: usize, x: usize, y: usize| -> u8 {
            match plane {
                0 => (40 + (x * 3 + y * 7) % 170) as u8,
                1 => (100 + (x + y) % 50) as u8,
                _ => (120 + (x * 2 + y) % 40) as u8,
            }
        };
        let frame = picture((1920, 1080), Chroma::C420, Matrix::Bt709, detail);
        let size = (720, 480);
        for top_first in [true, false] {
            let out = convert_moments(
                &frame,
                [Some(&frame), Some(&frame)],
                top_first,
                (size, SIXTEEN_NINE),
            )
            .expect("the planes take it");
            let whole = plane_frame420(&frame, size, SIXTEEN_NINE, true, false)
                .expect("the planes take it");
            assert!(
                out.y == whole.y && out.cb == whole.cb && out.cr == whole.cr,
                "top first {top_first}"
            );
        }
        let sd = picture((720, 480), Chroma::C420, Matrix::Bt601, detail);
        assert!(convert_moments(&sd, [Some(&sd), Some(&sd)], true, (size, FOUR_THREE)).is_none());
    }

    /// M6.662: an interlaced picture whose fields are two moments of different colours, the frames around it with the
    /// colours the other way round (so the difference is motion, not still stripes, which are kept): through the
    /// fields' moments each of the DVD's fields has only its own field's colours, from 4:2:0 and from 4:2:2 (whose
    /// chroma lines are paired within a field).
    #[test]
    fn moving_fields_stay_apart_through_their_moments() {
        let fields = |swap: bool| {
            move |plane: usize, _x: usize, y: usize| -> u8 {
                match (plane, y.is_multiple_of(2) != swap) {
                    (0, true) => 70,
                    (0, false) => 170,
                    (1, true) => 100,
                    (1, false) => 170,
                    (_, true) => 190,
                    (_, false) => 110,
                }
            }
        };
        for chroma in [Chroma::C420, Chroma::C422] {
            let frame = picture((1920, 1080), chroma, Matrix::Bt601, fields(false));
            let around = picture((1920, 1080), chroma, Matrix::Bt601, fields(true));
            let out = convert_moments(
                &frame,
                [Some(&around), Some(&around)],
                true,
                ((720, 480), SIXTEEN_NINE),
            )
            .expect("the planes take it");
            for (plane, data, width, expected) in [
                ("luma", &out.y, 720, [70, 170]),
                ("Cb", &out.cb, 360, [100, 170]),
                ("Cr", &out.cr, 360, [190, 110]),
            ] {
                for (row, line) in data.chunks_exact(width).enumerate() {
                    let want: u8 = expected[row % 2];
                    assert!(
                        line.iter().all(|sample| sample.abs_diff(want) <= 1),
                        "{chroma:?} {plane} line {row}: {:?}",
                        &line[..4]
                    );
                }
            }
        }
    }

    /// An interlaced picture whose two fields are two moments of different colours: kept apart (M12.26), each field
    /// of the DVD's picture has only its own field's luma and chroma, from 4:2:0 (H.264, MPEG-2) and from 4:2:2 (DV,
    /// whose chroma lines are paired within a field).
    #[test]
    fn an_interlaced_pictures_fields_stay_apart() {
        // The top field reddish, the bottom field bluish (BT.601: no matrix change, only placing and scaling).
        // Line `y` of each plane belongs to field `y % 2`: the luma's, a 4:2:2 chroma's (as many lines), and an
        // interlaced 4:2:0 chroma's.
        let fields = |plane: usize, _x: usize, y: usize| -> u8 {
            match (plane, y.is_multiple_of(2)) {
                (0, true) => 70,
                (0, false) => 170,
                (1, true) => 100,
                (1, false) => 170,
                (_, true) => 190,
                (_, false) => 110,
            }
        };
        for (size, chroma) in [((1920, 1080), Chroma::C420), ((720, 480), Chroma::C422)] {
            let frame = picture(size, chroma, Matrix::Bt601, fields);
            let target = if size.0 == 720 {
                FOUR_THREE
            } else {
                SIXTEEN_NINE
            };
            let out = plane_frame420(&frame, (720, 480), target, false, true)
                .expect("the planes take it");
            for (row, line) in out.y.as_chunks::<720>().0.iter().enumerate() {
                let expected = if row % 2 == 0 { 70 } else { 170 };
                assert!(
                    line.iter().all(|sample| sample.abs_diff(expected) <= 1),
                    "{size:?} {chroma:?}: luma line {row} mixes the fields: {:?}",
                    &line[..8]
                );
            }
            for (plane, (top, bottom)) in [(&out.cb, (100, 170)), (&out.cr, (190, 110))] {
                for (row, line) in plane.as_chunks::<360>().0.iter().enumerate() {
                    let expected = if row % 2 == 0 { top } else { bottom };
                    assert!(
                        line.iter().all(|sample| sample.abs_diff(expected) <= 1),
                        "{size:?} {chroma:?}: chroma line {row} mixes the fields: {:?}",
                        &line[..8]
                    );
                }
            }
        }
    }

    /// What the planes do not take is rendered through RGB: RGB pictures, 4:4:4, BT.2020, an odd width.
    #[test]
    fn what_the_planes_do_not_take_goes_through_rgb() {
        let flat = |_: usize, _: usize, _: usize| 128;
        let rgba = VideoFrame {
            data: PixelData::Rgba8(Arc::new(vec![0; 64 * 48 * 4])),
            ..picture((64, 48), Chroma::C420, Matrix::Bt709, flat)
        };
        assert!(plane_frame420(&rgba, (720, 480), FOUR_THREE, false, false).is_none());
        let full = picture((64, 48), Chroma::C444, Matrix::Bt709, flat);
        assert!(plane_frame420(&full, (720, 480), FOUR_THREE, false, false).is_none());
        let wide_gamut = VideoFrame {
            color: ColorInfo {
                matrix: Matrix::Bt2020Ncl,
                primaries: Primaries::Bt2020,
                ..colour(Matrix::Bt709)
            },
            ..picture((64, 48), Chroma::C420, Matrix::Bt709, flat)
        };
        assert!(plane_frame420(&wide_gamut, (720, 480), FOUR_THREE, false, false).is_none());
        let odd = picture((65, 48), Chroma::C420, Matrix::Bt709, flat);
        assert!(plane_frame420(&odd, (720, 480), FOUR_THREE, false, false).is_none());
    }
}
