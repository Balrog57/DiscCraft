use std::fs::File;
use std::io::{BufWriter, Write};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, GopStart};
use disccraft_mpeg2venc::{Standard, rgb_to_frame420, rgb_to_frame420_fields};
use filmcraft_frame::VideoFrame;
use filmcraft_time::{FrameRate, Tick};

use crate::dvd_planes::Wanted;
use crate::resample::Shrink;
use crate::source::Source;
use crate::stream_fields::FieldsFrom;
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

/// What takes the frames of a video one after another in display order, each with its number
/// ([`crate::encode_frames`]).
pub type TakePicture<'a> =
    dyn FnMut(u64, &disccraft_mpeg2venc::Frame420) -> Result<(), TranscodeError> + 'a;

/// What gives the frames of a video to a [`TakePicture`], as much of each as is wanted, each time they are gone over.
pub(crate) type Pictures<'a> =
    dyn FnMut(Wanted, &mut TakePicture<'_>) -> Result<(), TranscodeError> + 'a;

/// Encode all output frames of a video into an MPEG-2 video elementary stream ([`encode_pictures`]).
pub(crate) fn encode_video(
    source: &Source,
    output_path: &Path,
    options: &crate::TranscodeOptions,
    max_bitrate: u32,
    frames: u64,
    progress: &mut dyn FnMut(f32),
) -> Result<(), TranscodeError> {
    let fields = interlaced_output(source, options);
    encode_pictures(
        &mut |wanted, take| each_picture((source, fields), (options, wanted), 0..frames, take),
        fields.map(FieldsFrom::top_first),
        output_path,
        options,
        max_bitrate,
        frames,
        progress,
    )
}

/// [`encode_video`]'s output frames `range` as a stream of their own ([`crate::transcode_pictures`]).
pub(crate) fn encode_part(
    source: &Source,
    range: Range<u64>,
    options: &crate::TranscodeOptions,
    buffer: Option<u64>,
) -> Result<Vec<u8>, TranscodeError> {
    let fields = interlaced_output(source, options);
    let frames = range.end.saturating_sub(range.start);
    let mut data = Vec::new();
    encode_pictures_to(
        &mut |piece| {
            data.extend_from_slice(piece);
            Ok(())
        },
        &mut |wanted, take| each_picture((source, fields), (options, wanted), range.clone(), take),
        fields.map(FieldsFrom::top_first),
        options,
        (options.max_bitrate, buffer),
        frames,
        &mut |_| (),
    )?;
    Ok(data)
}

/// [`encode_pictures_to`] into the file `output_path`.
pub(crate) fn encode_pictures(
    pictures: &mut Pictures<'_>,
    top_first: Option<bool>,
    output_path: &Path,
    options: &crate::TranscodeOptions,
    max_bitrate: u32,
    frames: u64,
    progress: &mut dyn FnMut(f32),
) -> Result<(), TranscodeError> {
    let file = File::create(output_path).map_err(|error| io_error(output_path, error))?;
    let mut writer = BufWriter::new(file);
    encode_pictures_to(
        &mut |data| {
            writer
                .write_all(data)
                .map_err(|error| io_error(output_path, error))
        },
        pictures,
        top_first,
        options,
        (max_bitrate, None),
        frames,
        progress,
    )?;
    writer.flush().map_err(|error| io_error(output_path, error))
}

/// Encodes `frames` frames as an MPEG-2 video elementary stream, given to `write` in pieces. `pictures` gives them to
/// what it is called with, and is called once for each pass, with what that looks at of them. VBR 2 pass ([`crate::RateMode::Vbr2Pass`]) goes over the
/// pictures twice: the first pass only measures them, the second codes them by what it measured. `top_first`: of frames
/// whose two fields are two moments, whether the top one comes first. `buffer`: how many bits of it can have come when the
/// first picture is decoded (`None`: the buffer is full; M6.1036).
pub(crate) fn encode_pictures_to(
    write: &mut dyn FnMut(&[u8]) -> Result<(), TranscodeError>,
    pictures: &mut Pictures<'_>,
    top_first: Option<bool>,
    options: &crate::TranscodeOptions,
    (max_bitrate, buffer): (u32, Option<u64>),
    frames: u64,
    progress: &mut dyn FnMut(f32),
) -> Result<(), TranscodeError> {
    let config = encoder_config(options, max_bitrate);
    let two_pass = options.mode == crate::RateMode::Vbr2Pass && frames > 1;
    let first = if two_pass {
        let mut encoder =
            Encoder::new(config.clone()).map_err(|e| TranscodeError::Encode(e.to_string()))?;
        encoder.set_quality(options.quality);
        encoder.set_b_frames(B_FRAMES);
        // M6.952: as the second pass quantises its macroblocks.
        encoder.set_look_ahead(true);
        // M6.740: the first pass measures with Test Model 5's rate control, as before.
        encoder.set_first_pass();
        encoder.set_open_gops(true);
        if let Some(top_first) = top_first {
            encoder.set_interlaced(top_first);
        }
        let mut stats = Vec::new();
        encode_pass(
            pictures,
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
    // M6.756: a scan kept from a transcode at another bit rate is read instead.
    let kept = scanned
        .then(|| kept_scan(options.scan_file.as_deref(), frames))
        .flatten();
    let measured = scanned && kept.is_none();
    let scan = if measured {
        let scan = scan_pass(pictures, options, frames, &mut |fraction| {
            progress(fraction * SCAN_SHARE)
        })?;
        if let Some(path) = &options.scan_file {
            keep_scan(path, &scan);
        }
        Some(scan)
    } else {
        kept
    };

    let mut encoder = Encoder::new(config).map_err(|e| TranscodeError::Encode(e.to_string()))?;
    encoder.set_quality(options.quality);
    encoder.set_b_frames(B_FRAMES);
    // M6.952: what stays in the picture is quantised finer than what is soon gone.
    encoder.set_look_ahead(true);
    // M6.740: one-pass VBR pays back what it spent beyond the target by the title's last picture.
    encoder.set_frame_count(frames);
    if let Some(scan) = scan {
        encoder.set_scan(scan);
    }
    // M6.658: the regular GOPs open (their leading B pictures predicted from the GOP before too); the GOPs a cell
    // starts on (`gop_starts`: chapters, a layer break) closed.
    encoder.set_open_gops(true);
    // Pictures whose fields are two moments (an interlaced source's, M6.785 a faster progressive one's) with the field
    // tools (M12.36): each macroblock transformed and predicted as a frame or as two fields, the tools kept on the
    // pictures where enough macroblocks take them.
    if let Some(top_first) = top_first {
        encoder.set_interlaced(top_first);
    }
    if let Some(first) = &first {
        encoder.plan_second_pass(first);
    }
    if let Some(bits) = buffer {
        encoder.set_buffer_start(bits);
    }
    let (from, span) = if two_pass {
        (0.5, 0.5)
    } else if measured {
        (SCAN_SHARE, 1.0 - SCAN_SHARE)
    } else {
        (0.0, 1.0)
    };
    encode_pass(
        pictures,
        options,
        frames,
        &mut encoder,
        &mut |picture| write(&picture.data),
        &mut |fraction| progress(from + fraction * span),
    )?;

    write(&encoder.finish())?;

    if frames == 0 {
        progress(1.0);
    }

    Ok(())
}

/// Whether the fields of the DVD made from `source` are two moments, and where they come from ([`FieldsFrom`]):
/// interlaced video (by its MPEG-2 or H.264 headers) at the disc's own frame rate (1080i 59.94 or 480i for NTSC,
/// 1080i 50 or 576i for PAL; M12.26), or video of another rate (59.94p, 50p; M6.785; film; M6.955; interlaced;
/// M6.956), not made as film. The pictures are then marked interlaced; anything else is scaled as whole frames.
fn interlaced_output(source: &Source, options: &crate::TranscodeOptions) -> Option<FieldsFrom> {
    if options.film && options.standard == Standard::Ntsc {
        return None;
    }
    FieldsFrom::of(source, disc_rate(options.standard))
}

/// A DVD's frames a second (numerator, denominator).
pub(crate) fn disc_rate(standard: Standard) -> (u32, u32) {
    match standard {
        Standard::Ntsc => (30_000, 1001),
        Standard::Pal => (25, 1),
    }
}

/// B pictures between the reference pictures of a DVD title's video (M12.33): Encore's GOPs of M = 3 (I B B P …),
/// film under 3:2 pulldown too (M12.34).
pub(crate) const B_FRAMES: u8 = 2;

/// M6.741: the share of one-pass VBR's progress its scan ([`scan_pass`]) takes.
pub(crate) const SCAN_SHARE: f32 = 0.2;

/// One pass over the output frames, as `pictures` gives them (a video's are decoded, scaled and converted on a thread
/// of their own, a few ahead of `encoder`, which runs here, its slices on threads of their own): each coded picture
/// goes to `sink` in decoding order.
fn encode_pass(
    pictures: &mut Pictures<'_>,
    options: &crate::TranscodeOptions,
    frames: u64,
    encoder: &mut Encoder,
    sink: &mut dyn FnMut(&disccraft_mpeg2venc::encoder::CodedPicture) -> Result<(), TranscodeError>,
    progress: &mut dyn FnMut(f32),
) -> Result<(), TranscodeError> {
    let mut gops = gop_planner(options, frames);
    let mut cuts = disccraft_mpeg2venc::encoder::SceneCuts::new();
    pictures(Wanted::Picture, &mut |index, frame420| {
        let look = cuts.look(frame420);
        let start = gops.starts(index, look.new_scene);
        let coded = encoder
            .push_look(frame420, &look, start)
            .map_err(|error| TranscodeError::Encode(error.to_string()))?;
        for picture in &coded {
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

/// Where [`encode_pass`]'s GOPs start ([`GopPlanner`]): the video's end, after its `frames`, as a forced start (M6.889:
/// the last GOP ends there as one before a chapter does).
fn gop_planner(options: &crate::TranscodeOptions, frames: u64) -> GopPlanner {
    let standard = options.standard;
    let film = options.film && standard == Standard::Ntsc;
    let gop_size = u64::from(encoder_config(options, options.max_bitrate).gop_size);
    let most = if film {
        disccraft_mpeg2venc::encoder::MAX_FILM_GOP_FRAMES
    } else {
        disccraft_mpeg2venc::encoder::max_gop_frames(standard)
    };
    // An open GOP takes up to B_FRAMES frames of the GOP before it as its leading B pictures (M6.658): a GOP that ends
    // at a forced start stays that much shorter, so that it is still at most `most` frames. (One that ends at a regular
    // start may be `most`: the encoder leaves enough frames for the next one's leading B pictures, M6.889.)
    let stretch = most.saturating_sub(u64::from(B_FRAMES));
    let mut forced = options.gop_starts.clone();
    forced.push(frames);
    GopPlanner::new(gop_size, stretch, &forced)
}

/// M6.741: one-pass VBR's scan ([`disccraft_mpeg2venc::encoder::Scan`]): the frames [`encode_pass`] will code, made
/// the same way, measured on the encoder's small copies before it codes them.
fn scan_pass(
    pictures: &mut Pictures<'_>,
    options: &crate::TranscodeOptions,
    frames: u64,
    progress: &mut dyn FnMut(f32),
) -> Result<disccraft_mpeg2venc::encoder::Scan, TranscodeError> {
    let mut scan = disccraft_mpeg2venc::encoder::Scan::new();
    // M6.744: its GOPs as the encode's, so that it foretells which pictures the frames are coded as.
    scan.set_open_gops(true);
    let mut gops = gop_planner(options, frames);
    let mut cuts = disccraft_mpeg2venc::encoder::SceneCuts::new();
    // M6.922: on the small copies of their luma.
    pictures(Wanted::Luma, &mut |index, frame420| {
        let look = cuts.look(frame420);
        scan.push_look(&look, gops.starts(index, look.new_scene));
        report_progress(progress, index, frames);
        crate::check_stop()
    })?;
    Ok(scan)
}

/// M6.756: the largest file a kept scan of [`disccraft_mpeg2venc::encoder::Scan`]'s most frames takes (ten hours at 60
/// frames a second, 8 bytes a frame, and its header).
const MAX_SCAN_FILE: u64 = 10 * 60 * 60 * 60 * 8 + 64;

/// M6.756: the scan kept at `path` ([`keep_scan`]), when it is one of `frames` frames.
pub(crate) fn kept_scan(
    path: Option<&Path>,
    frames: u64,
) -> Option<disccraft_mpeg2venc::encoder::Scan> {
    let path = path?;
    if std::fs::metadata(path).ok()?.len() > MAX_SCAN_FILE {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    disccraft_mpeg2venc::encoder::Scan::from_bytes(&bytes)
        .filter(|scan| u64::try_from(scan.frames()).is_ok_and(|kept| kept == frames))
}

/// M6.756: keeps `scan` at `path` for the next transcode of the same frames ([`kept_scan`]), written beside it first
/// and then put in its place. A scan that cannot be kept is made again the next time.
pub(crate) fn keep_scan(path: &Path, scan: &disccraft_mpeg2venc::encoder::Scan) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let Some(bytes) = scan.to_bytes() else {
        return;
    };
    let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut part = path.as_os_str().to_os_string();
    part.push(format!(".{}-{number}.part", std::process::id()));
    let part = std::path::PathBuf::from(part);
    if std::fs::write(&part, bytes).is_err() || std::fs::rename(&part, path).is_err() {
        let _ = std::fs::remove_file(&part);
    }
}

/// The output frames `range` of a pass, as much of each as is `wanted`, in display order, to `picture` with their numbers
/// (from 0): each decoded, scaled and converted on a thread of its own, a few ahead of `picture`.
fn each_picture(
    (source, fields): (&Source, Option<FieldsFrom>),
    (options, wanted): (&crate::TranscodeOptions, Wanted),
    range: Range<u64>,
    picture: &mut TakePicture<'_>,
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

    let _room = crate::decoded_room::DecodedRoom::of(source)?;
    let (decoded_sender, decoded) = std::sync::mpsc::sync_channel::<Stage>(PIPELINE_DEPTH);
    let (sender, receiver) = std::sync::mpsc::sync_channel::<
        Result<Arc<disccraft_mpeg2venc::Frame420>, TranscodeError>,
    >(PIPELINE_DEPTH);
    let size = (out_width, out_height);
    let rendering = options.rendering;
    let frames = range.end.saturating_sub(range.start);
    std::thread::scope(|scope| -> Result<(), TranscodeError> {
        // M6.576: decoding on a thread of its own, and the conversion on another, so that the next frame decodes while
        // this one is converted (each took half of a 1080p source's 3.5 milliseconds a picture, one after the other).
        let _ = scope.spawn(move || {
            // M6.655: an interlaced source whose fields do not stay apart (a film DVD of it, another rate): each picture
            // the moment of one field.
            // M6.662: an interlaced source whose fields stay apart, under "Use Maximum Render Quality": each frame
            // with the frames around it, for the moments of its two fields.
            // M6.956: one of another rate, each field the moment of one of its.
            let moments = fields == Some(FieldsFrom::Moments);
            let mut woven = (fields.is_none() || moments || rendering.max_quality)
                .then(|| crate::deinterlace::Woven::of(source))
                .flatten();
            for index in range {
                let stage = (|| -> Result<Stage, TranscodeError> {
                    let time = rate.tick_of(frame_index_to_i64(index)?);
                    if fields == Some(FieldsFrom::Frames) {
                        // M6.785: each field the picture of a progressive source of another rate shown at its time.
                        let rate = disc_rate(standard);
                        let times = crate::stream_fields::picture_times(source, time, rate);
                        let pair = || frame_pair(source, times, (size, target), rendering);
                        return picture_pool().map_or_else(pair, |pool| pool.install(pair));
                    }
                    if let Some(woven) = woven.as_mut().filter(|_| moments) {
                        let times = crate::stream_fields::moments(
                            time,
                            disc_rate(standard),
                            source.info().duration,
                        );
                        let mut pair =
                            || moment_pair(source, (woven, times), (size, target), rendering);
                        return match picture_pool() {
                            Some(pool) => pool.install(pair),
                            None => pair(),
                        };
                    }
                    if let Some(woven) = woven
                        .as_mut()
                        .filter(|_| fields.is_none() && rendering.frame_blend)
                    {
                        // M6.956: two moments mixed, not two frames of two moments each.
                        let mut make =
                            || mixed_moment(source, (woven, time), (size, target), rendering);
                        return Ok(Stage::Ready(match picture_pool() {
                            Some(pool) => pool.install(make),
                            None => make(),
                        }));
                    }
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
            // M6.922: the last frame and the picture made of it, for a source of fewer frames than the disc: the frame
            // that is shown again was converted again.
            let mut last: Option<(Arc<VideoFrame>, Arc<disccraft_mpeg2venc::Frame420>)> = None;
            // M6.955: the same of the last two pictures fields were taken from: film's is in up to four.
            let mut pair: [Option<MadeFrame>; 2] = [None, None];
            while let Ok(stage) = decoded.recv() {
                let picture = match stage {
                    Stage::Ready(picture) => picture,
                    Stage::Fields(frame, around, top_first) => {
                        let make = || match convert_moments(
                            &frame,
                            [around[0].as_deref(), around[1].as_deref()],
                            top_first,
                            (size, target, wanted),
                        ) {
                            Some(frame420) => Ok(frame420),
                            None => convert_frame(
                                &frame,
                                (size, target, wanted),
                                (rendering.max_quality, true, Shrink::Sharp),
                            ),
                        };
                        picture_pool().map_or_else(make, |pool| pool.install(make))
                    }
                    Stage::Pair(top, bottom) => {
                        let convert = |frame: &Arc<VideoFrame>| {
                            let known = pair.iter().flatten();
                            let mut known = known.filter(|(made, _)| Arc::ptr_eq(made, frame));
                            if let Some((_, picture)) = known.next() {
                                return Ok(Arc::clone(picture));
                            }
                            let whole = (rendering.max_quality, false, Shrink::Whole);
                            convert_frame(frame, (size, target, wanted), whole).map(Arc::new)
                        };
                        let make = || {
                            if Arc::ptr_eq(&top, &bottom) {
                                let picture = convert(&top)?;
                                let both = [Arc::clone(&picture), Arc::clone(&picture)];
                                return Ok((picture, both));
                            }
                            let (top, bottom) = rayon::join(|| convert(&top), || convert(&bottom));
                            let (top, bottom) = (top?, bottom?);
                            weave_pictures(&top, &bottom)
                                .map(|picture| (Arc::new(picture), [top, bottom]))
                        };
                        let made = picture_pool().map_or_else(make, |pool| pool.install(make));
                        let picture = made.map(|(picture, [first, second])| {
                            pair = [Some((top, first)), Some((bottom, second))];
                            picture
                        });
                        let failed = picture.is_err();
                        if sender.send(picture).is_err() || failed {
                            break;
                        }
                        continue;
                    }
                    Stage::Frame(frame) => {
                        let again = last
                            .as_ref()
                            .filter(|(before, _)| Arc::ptr_eq(before, &frame));
                        if let Some((_, made)) = again {
                            if sender.send(Ok(Arc::clone(made))).is_err() {
                                break;
                            }
                            continue;
                        }
                        let make = || {
                            convert_frame(
                                &frame,
                                (size, target, wanted),
                                (rendering.max_quality, fields.is_some(), Shrink::Sharp),
                            )
                        };
                        // M6.575: on threads of its own, not the shared pool the encoder's slices run on: sharing it,
                        // the two waited on each other's work and a 1080p source's DVD went now 100, now 275 frames a
                        // second.
                        let made = picture_pool().map_or_else(make, |pool| pool.install(make));
                        let made = made.map(Arc::new);
                        last = made.as_ref().ok().map(|made| (frame, Arc::clone(made)));
                        if sender.send(made).is_err() || last.is_none() {
                            break;
                        }
                        continue;
                    }
                }
                .map(Arc::new);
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
            picture(index, &frame420)?;
        }
        Ok(())
    })
}

/// A source's picture and what it was converted to.
type MadeFrame = (Arc<VideoFrame>, Arc<disccraft_mpeg2venc::Frame420>);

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
    /// M6.785: the two progressive frames a frame's top field and its bottom one are taken from (M6.955: often the same;
    /// M6.956: or the moments of an interlaced source, made whole pictures).
    Pair(std::sync::Arc<VideoFrame>, std::sync::Arc<VideoFrame>),
    Ready(Result<disccraft_mpeg2venc::Frame420, TranscodeError>),
}

/// M6.785: the frames of a progressive `source` the two fields of a DVD's frame are taken from, the ones shown at
/// `times`; the one picture made of them already where either is two frames mixed (Encore's frame blending).
fn frame_pair(
    source: &Source,
    times: [Tick; 2],
    (size, target): ((u16, u16), Target),
    rendering: crate::Rendering,
) -> Result<Stage, TranscodeError> {
    if rendering.frame_blend && times.iter().any(|time| source.between(*time).is_some()) {
        let [top, bottom] = times.map(|time| {
            let whole = (rendering.max_quality, false);
            mixed_picture(source, time, (size, target), whole)
        });
        return Ok(Stage::Ready(weave_pictures(&top?, &bottom?)));
    }
    let [top, bottom] = times.map(|time| source.video_frame(time));
    Ok(Stage::Pair(top?, bottom?))
}

/// M6.956: the moments of an interlaced source of another rate (`woven`) the two fields of a DVD's frame are taken from,
/// the ones shown at `times`; the one picture made of them already under Encore's frame blending.
fn moment_pair(
    source: &Source,
    (woven, times): (&mut crate::deinterlace::Woven, [Tick; 2]),
    place: ((u16, u16), Target),
    rendering: crate::Rendering,
) -> Result<Stage, TranscodeError> {
    if rendering.frame_blend {
        let [top, bottom] = times.map(|time| mixed_moment(source, (woven, time), place, rendering));
        return Ok(Stage::Ready(weave_pictures(&top?, &bottom?)));
    }
    let [top, bottom] = times.map(|time| woven.moment(source, time));
    let (top, bottom) = (top?, bottom?);
    let (top, bottom) = rayon::join(|| top.frame(), || bottom.frame());
    Ok(Stage::Pair(top, bottom))
}

/// M6.956: the DVD picture at `time` of an interlaced `source`, its moments mixed ([`crate::deinterlace::Woven::mixed`]).
fn mixed_moment(
    source: &Source,
    (woven, time): (&mut crate::deinterlace::Woven, Tick),
    (size, target): ((u16, u16), Target),
    rendering: crate::Rendering,
) -> Result<disccraft_mpeg2venc::Frame420, TranscodeError> {
    let rgb = woven.mixed(source, time, &|frame| {
        render_frame_with(frame, u32::from(size.1), target, rendering.max_quality)
    })?;
    rgb_to_420(size, &rgb, false)
}

/// The picture whose top field is `top`'s and whose bottom field is `bottom`'s, the two of the same size.
fn weave_pictures(
    top: &disccraft_mpeg2venc::Frame420,
    bottom: &disccraft_mpeg2venc::Frame420,
) -> Result<disccraft_mpeg2venc::Frame420, TranscodeError> {
    let (width, height) = (usize::from(top.width), usize::from(top.height));
    let weave = crate::deinterlace::weave_lines;
    let woven = || {
        Some(disccraft_mpeg2venc::Frame420 {
            width: top.width,
            height: top.height,
            y: weave(&top.y, &bottom.y, width, height)?,
            cb: weave(&top.cb, &bottom.cb, width / 2, height / 2)?,
            cr: weave(&top.cr, &bottom.cr, width / 2, height / 2)?,
        })
    };
    woven().ok_or_else(|| TranscodeError::Encode("two fields of different sizes".to_string()))
}

/// M6.662: an interlaced `frame` whose fields stay apart, made a DVD picture of another height through its two fields'
/// moments ([`crate::deinterlace::both_moments`]): each scaled as a progressive picture ("Use Maximum Render Quality"'s
/// filter), the output's top field taken from the top field's moment and its bottom field from the other's. `None`
/// (scaled a field at a time instead): the picture keeps its height in the frame, or its planes are not taken.
/// M6.790: so does a 4:2:2 picture here, where [`crate::hd`]'s go through the moments too: at a DVD's bit rates the finer
/// chroma took as much from the luma as it gave (7 Mbit/s, four clips: VMAF down 0.12 on one, the others level).
fn convert_moments(
    frame: &VideoFrame,
    around: [Option<&VideoFrame>; 2],
    top_first: bool,
    (size, target, wanted): ((u16, u16), Target, Wanted),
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
    // M6.767: by the kernel of the whole scale, as the lines of the two moments are woven.
    let whole = (Shrink::Whole, wanted);
    let (top, bottom) = rayon::join(
        || crate::dvd_planes::plane_frame420_as(&top, size, target, (true, false), whole),
        || crate::dvd_planes::plane_frame420_as(&bottom, size, target, (true, false), whole),
    );
    weave_pictures(&top?, &bottom?).ok()
}

/// `frame` as the DVD's picture of `size` at the display aspect `target`: on the graphics card when the conversion is
/// on (whole frames, M12.52), from the decoded planes (M6.575; made smaller as `shrink` says), or rendered through RGB;
/// fields kept apart with `fields`. The chroma may be left out where only the luma is `wanted`.
fn convert_frame(
    frame: &VideoFrame,
    (size, target, wanted): ((u16, u16), Target, Wanted),
    (max_quality, fields, shrink): (bool, bool, Shrink),
) -> Result<disccraft_mpeg2venc::Frame420, TranscodeError> {
    if !fields && let Some(frame420) = gpu_frame420(frame, size, target) {
        return Ok(frame420);
    }
    let quality = (max_quality, fields);
    let how = (shrink, wanted);
    if let Some(frame420) = crate::dvd_planes::plane_frame420_as(frame, size, target, quality, how)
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
/// start within `max` frames (no needlessly tiny GOP just before a chapter). M6.758: and at a new scene's first frame
/// (an open GOP; the regular count starts again there), but within [`SHORT_GOP`] frames after a new scene's or a
/// forced start or before a forced one. Just after a regular start it does start one: that start's I picture is the
/// scene before's, and the GOP before could not stretch to the scene (a film DVD's GOPs are as long as they may be).
pub(crate) struct GopPlanner {
    /// From a regular start to the next.
    gop: u64,
    /// The most frames from a start to a forced one.
    max: u64,
    forced: Vec<u64>,
    next_forced: usize,
    since_start: u64,
    /// M6.758: the last start was a regular one (not the first frame, a forced start or a new scene).
    regular: bool,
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
            max: max.max(1),
            forced,
            next_forced: 0,
            since_start: 0,
            regular: false,
        }
    }

    /// Whether frame `index` (asked for in order, from 0) starts a GOP, and how: the first frame and a forced start
    /// a closed one (a DVD cell begins there), a regular one an open one (M6.658). `scene`: the frame starts a new
    /// scene ([`disccraft_mpeg2venc::encoder::SceneCuts`]).
    pub(crate) fn starts(&mut self, index: u64, scene: bool) -> GopStart {
        while self
            .forced
            .get(self.next_forced)
            .is_some_and(|&frame| frame < index)
        {
            self.next_forced += 1;
        }
        let next_forced = self.forced.get(self.next_forced).copied();
        // From the last start to the forced one.
        let whole = next_forced.map(|frame| (frame - index).saturating_add(self.since_start));
        let regular = match whole {
            // M6.889: near a forced start, one GOP up to it when that is not too long, else two of about the same length
            // (the first a whole number of I B B P groups), rather than a tiny one before it.
            Some(whole) if whole <= self.max => false,
            Some(whole) if whole <= self.gop.max(self.max).saturating_add(SHORT_GOP) => {
                self.since_start >= whole.div_ceil(2).next_multiple_of(3).min(self.gop)
            }
            _ => self.since_start >= self.gop,
        };
        let start = if index == 0 || next_forced == Some(index) || regular {
            true
        } else {
            // M6.758: a new scene, not just after a new scene's or a forced start nor just before a forced one (just
            // after a regular start too: its I picture is the scene before's, and a GOP cannot stretch to the scene).
            scene
                && (self.regular || self.since_start >= SHORT_GOP)
                && !next_forced.is_some_and(|frame| frame - index <= SHORT_GOP)
        };
        if start {
            self.regular = !(index == 0 || next_forced == Some(index) || scene);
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
pub(crate) const PIPELINE_DEPTH: usize = 8;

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

    if same_frame {
        return Some(Geometry {
            x: 0,
            y: 0,
            width: OUTPUT_WIDTH,
            height: output_height,
        });
    }
    fitted(
        (source_width, source_height),
        (OUTPUT_WIDTH, output_height),
        (left, right),
    )
}

/// Where a picture of `source` pixels goes in a frame of `output` pixels, between black bars where its shape, over the
/// frame's `left` to `right`, leaves them: its share of the frame's width (or height) is its shape over the frame's,
/// whatever the frame's pixels are. M6.836: the width was that share of the frame's height, two thirds of the right one on an
/// NTSC disc and four fifths on a PAL one: a 4:3 video on a 16:9 title, and a phone's upright one on any, was drawn too
/// narrow ([`was_drawn_narrow`]). M6.845: the width to the nearest four pixels, so that both its sides are between two
/// samples of the colour and it is made from the decoded planes. M6.953: the height too, and on a Blu-ray both: 355
/// lines from line 62 (a film of 2.4:1) went through RGB, and its colours came out a little coarser and to one side. A
/// picture that is as many pixels already stays so (nothing is scaled that way), from an even one on.
pub(crate) fn fitted(
    source: (u32, u32),
    output: (u32, u32),
    (left, right): (u128, u128),
) -> Option<Geometry> {
    let size = |source: u32, output: u32, (share, whole): (u128, u128)| {
        // `output * share / whole`, to the nearest pixel and the nearest four of them.
        let nearest = |by: u128| {
            let exact = u128::from(output).checked_mul(share)?;
            let units = exact
                .checked_mul(2)?
                .checked_add(whole.checked_mul(by)?)?
                .checked_div(whole.checked_mul(by)?.checked_mul(2)?)?;
            Some(clamp_u128(units.max(1).checked_mul(by)?, output))
        };
        match nearest(1)? {
            kept if kept == source && kept.is_multiple_of(2) => Some(kept),
            _ => nearest(4),
        }
    };
    let (width, height) = if left > right {
        (output.0, size(source.1, output.1, (right, left))?)
    } else {
        (size(source.0, output.0, (left, right))?, output.1)
    };
    let start = |size: u32, output: u32| (output.saturating_sub(size) / 2) & !1;
    Some(Geometry {
        x: start(width, output.0),
        y: start(height, output.1),
        width,
        height,
    })
}

/// Whether a picture of `size` pixels of the shape `par` stands between black bars at its left and right in the frame
/// of `standard`, shown 16:9 when `wide`: it was drawn too narrow there before M6.836 ([`fitted`]).
pub(crate) fn was_drawn_narrow(
    (width, height): (u32, u32),
    par: (u32, u32),
    (standard, wide): (Standard, bool),
) -> bool {
    let target = if wide { SIXTEEN_NINE } else { FOUR_THREE };
    let lines = output_height(standard);
    let across = u128::from(width) * u128::from(par.0.max(1)) * target.den;
    let frame = u128::from(height) * u128::from(par.1.max(1)) * target.num;
    let fills = (width, height) == (OUTPUT_WIDTH, lines)
        && target_geometry(width, height, par, lines, target)
            .is_some_and(|geometry| geometry.width == OUTPUT_WIDTH);
    across < frame && !fills
}

/// Whether a picture of `size` pixels of the shape `par` is another size in the frame of a disc of `standard`, on a title
/// that is 16:9 when `wide` (M6.951).
pub(crate) fn is_resized(
    (width, height): (u32, u32),
    par: (u32, u32),
    (standard, wide): (Standard, bool),
) -> bool {
    let target = if wide { SIXTEEN_NINE } else { FOUR_THREE };
    target_geometry(width, height, par, output_height(standard), target)
        .is_some_and(|geometry| (geometry.width, geometry.height) != (width, height))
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
        // Film: 12 pictures (half a second, 30 fields), as film DVDs commonly have. M6.889: video the longest GOP a DVD
        // allows, six I B B P groups for NTSC (36 fields) and five for PAL (30): fewer I pictures, the costliest ones. At 4
        // and 7 Mbit/s VMAF rose by 0.23 and 0.12 from 15 on a 29-second NTSC clip of six scenes, by 0.10 and 0.03 on
        // average over seven clips of five seconds; by 0.05 from PAL's 12. Film's longest, 14, is no whole number of groups
        // and measured no better than 12.
        gop_size: match (options.standard, film) {
            (Standard::Ntsc, true) => 12,
            (Standard::Ntsc, false) => 18,
            (Standard::Pal, _) => 15,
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
            let sx = crate::hd::source_coordinate(x, geometry.x, geometry.width, source_width);
            let sy = crate::hd::source_coordinate(y, geometry.y, geometry.height, source_height);
            let pixel = crate::hd::sample_bilinear(rgba, source_width, source_height, sx, sy)?;
            write_rgb(&mut rgb, output_width, y, x, pixel)?;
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

/// The frame at `time` as letterboxed RGB24 at the NTSC DVD frame size (720 x 480, 4:3).
pub(crate) fn rgb_frame_at(source: &Source, time: Tick) -> Result<Vec<u8>, TranscodeError> {
    let frame = source.video_frame(time)?;
    render_source_frame(&frame, output_height(Standard::Ntsc), FOUR_THREE)
}

/// The time of a DVD's frame `index`.
pub(crate) fn dvd_frame_time(index: u64, standard: Standard) -> Result<Tick, TranscodeError> {
    Ok(frame_rate(standard).tick_of(frame_index_to_i64(index)?))
}

/// A DVD's frame in pixels.
pub(crate) fn dvd_frame_size(standard: Standard) -> (u32, u32) {
    (OUTPUT_WIDTH, output_height(standard))
}

/// `frame` in the 720-wide frame of `standard`, letterboxed or pillarboxed for a 16:9 screen when `wide` (an anamorphic
/// widescreen menu, M6.406: it was always for a 4:3 one) or a 4:3 one, by the filter of "Use Maximum Render Quality"; an
/// interlaced one whose `fields` stay apart with each of them scaled on its own.
pub(crate) fn render_dvd_frame(
    frame: &VideoFrame,
    standard: Standard,
    wide: bool,
    fields: bool,
) -> Result<Vec<u8>, TranscodeError> {
    let target = if wide { SIXTEEN_NINE } else { FOUR_THREE };
    let output_height = output_height(standard);
    if fields {
        render_fields(frame, output_height, target)
    } else {
        render_frame_with(frame, output_height, target, true)
    }
}

/// `frame`, a whole picture, without the letterbox or pillarbox bars of [`rgb_frame_at`], as (width, height, RGB24): as
/// large as its part of the 720 x 480 frame, or as `least` where that is larger (an HD menu's button; not larger than
/// the picture itself). M6.815: by the filter of "Use Maximum Render Quality", not two by two pixels.
pub(crate) fn rgb_picture(
    frame: &VideoFrame,
    least: (u32, u32),
) -> Result<(u32, u32, Vec<u8>), TranscodeError> {
    let height = output_height(Standard::Ntsc);
    let geometry = target_geometry(frame.width, frame.height, frame.par, height, FOUR_THREE)
        .ok_or_else(|| TranscodeError::Unsupported("invalid frame geometry".to_string()))?;
    let side = |shown: u32, least: u32, stored: u32| shown.max(least.min(stored));
    let size = (
        side(geometry.width, least.0, frame.width),
        side(geometry.height, least.1, frame.height),
    );
    let rgb = crate::resample::render_rgb_filtered(
        &frame.to_rgba8(),
        (frame.width, frame.height),
        (0, 0, size.0, size.1),
        size,
    )
    .ok_or_else(|| TranscodeError::Unsupported("failed to render frame".to_string()))?;
    Ok((size.0, size.1, rgb))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

    use super::{FOUR_THREE, GopPlanner, SHORT_GOP, SIXTEEN_NINE, output_height, target_geometry};
    use disccraft_mpeg2venc::Standard;
    use disccraft_mpeg2venc::encoder::GopStart;

    fn starts(gop: u64, max: u64, forced: &[u64], frames: u64) -> Vec<u64> {
        let mut planner = GopPlanner::new(gop, max, forced);
        (0..frames)
            .filter(|&index| planner.starts(index, false) != GopStart::Continue)
            .collect()
    }

    /// M6.658: the first frame and the forced starts (chapters, a layer break: a DVD cell begins there) start closed
    /// GOPs; the regular ones open GOPs.
    #[test]
    fn forced_starts_are_closed_and_regular_ones_open() {
        let mut planner = GopPlanner::new(15, 18, &[37]);
        let kinds: Vec<(u64, GopStart)> = (0..60)
            .map(|index| (index, planner.starts(index, false)))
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
        // Too far to stretch within 16 frames: two GOPs of about the same length (M6.889), not one of two frames.
        assert_eq!(starts(15, 16, &[47], 50), vec![0, 15, 30, 39, 47]);
        assert_eq!(starts(15, 18, &[37, 0, 37], 40), vec![0, 15, 30, 37]);
    }

    /// M6.889: GOPs of the longest length a DVD allows (18 from one regular start to the next), but 16 frames at most
    /// up to a forced start, as the frames that lead the GOP's I picture count too; and no GOP of a few frames before one.
    #[test]
    fn the_longest_gops_leave_room_before_a_forced_start() {
        assert_eq!(starts(18, 16, &[90], 90), vec![0, 18, 36, 54, 72, 81]);
        assert_eq!(starts(18, 16, &[88], 88), vec![0, 18, 36, 54, 72]);
        for end in 1..200 {
            let starts = starts(18, 16, &[end], end);
            for (index, start) in starts.iter().enumerate() {
                let next = starts.get(index + 1).copied();
                let most = if next.is_some() { 18 } else { 16 };
                let length = next.unwrap_or(end) - start;
                assert!(length <= most, "{end}: {starts:?}");
                assert!(length > SHORT_GOP || end <= SHORT_GOP, "{end}: {starts:?}");
            }
        }
    }

    /// M6.758: a new scene starts an open GOP and the count starts again from it; not within three frames after a new
    /// scene's or a forced start nor before a forced one (its closed GOP comes anyway).
    #[test]
    fn a_new_scene_starts_a_gop() {
        let kinds = |scenes: &[u64], forced: &[u64], frames: u64| -> Vec<(u64, GopStart)> {
            let mut planner = GopPlanner::new(15, 18, forced);
            (0..frames)
                .map(|index| (index, planner.starts(index, scenes.contains(&index))))
                .filter(|(_, start)| *start != GopStart::Continue)
                .collect()
        };
        use GopStart::{Closed, Open};
        assert_eq!(
            kinds(&[20], &[], 50),
            vec![(0, Closed), (15, Open), (20, Open), (35, Open)]
        );
        // Two frames before a chapter, two after a chapter or another scene: left to them.
        assert_eq!(
            kinds(&[35, 39], &[37], 60),
            vec![
                (0, Closed),
                (15, Open),
                (30, Open),
                (37, Closed),
                (52, Open)
            ]
        );
        assert_eq!(
            kinds(&[20, 22], &[], 40),
            vec![(0, Closed), (15, Open), (20, Open), (35, Open)]
        );
        // Two frames after a regular start: a GOP of its own all the same (that start's I picture is the scene
        // before's).
        assert_eq!(
            kinds(&[17], &[], 40),
            vec![(0, Closed), (15, Open), (17, Open), (32, Open)]
        );
        // A scene on a regular start or a chapter is that start.
        assert_eq!(
            kinds(&[15, 37], &[37], 40),
            vec![(0, Closed), (15, Open), (30, Open), (37, Closed)]
        );
        // Three frames after a start: a GOP of three.
        assert_eq!(
            kinds(&[18], &[], 40),
            vec![(0, Closed), (15, Open), (18, Open), (33, Open)]
        );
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
            (540..560).contains(&g.width) && g.height == 480,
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

    /// M6.836: a picture between black bars at its left and right has its own shape on the screen, on a disc of either
    /// standard and a title of either shape: a 4:3 video on a 16:9 title, a phone's upright one on both, and a square
    /// one. They were two thirds (NTSC) or four fifths (PAL) as wide.
    #[test]
    fn a_picture_between_side_bars_has_its_own_shape() -> Result<(), String> {
        for (size, par, shape) in [
            ((640, 480), (1, 1), 4.0 / 3.0),
            ((720, 480), (8, 9), 4.0 / 3.0),
            ((720, 576), (16, 15), 4.0 / 3.0),
            ((1080, 1920), (1, 1), 9.0 / 16.0),
            ((9, 16), (1, 1), 9.0 / 16.0),
            ((1000, 1000), (1, 1), 1.0),
        ] {
            for standard in [Standard::Ntsc, Standard::Pal] {
                for (wide, target, screen) in [
                    (true, SIXTEEN_NINE, 16.0 / 9.0),
                    (false, FOUR_THREE, 4.0 / 3.0),
                ] {
                    let height = output_height(standard);
                    let g = target_geometry(size.0, size.1, par, height, target)
                        .ok_or("missing geometry")?;
                    let shown = f64::from(g.width) / 720.0 * screen;
                    let name = format!("{size:?} {par:?} on {standard:?}, wide {wide}: {g:?}");
                    assert_eq!((g.y, g.height), (0, height), "{name}");
                    assert!((shown - shape).abs() < 0.005, "{name}: {shown}");
                    // M6.845: its sides are between two samples of the colour.
                    assert_eq!((g.x % 2, g.x * 2 + g.width), (0, 720), "{name}");
                    assert_eq!(
                        super::was_drawn_narrow(size, par, (standard, wide)),
                        shape < screen - 0.01,
                        "{name}"
                    );
                }
            }
        }
        // A hair narrower than 16:9: made again too, also where it fills the frame now.
        let g = target_geometry(848, 480, (1, 1), 480, SIXTEEN_NINE).ok_or("missing geometry")?;
        assert_eq!((g.x, g.width, g.height), (2, 716, 480));
        let g = target_geometry(1918, 1080, (1, 1), 480, SIXTEEN_NINE).ok_or("missing geometry")?;
        assert_eq!((g.x, g.width, g.height), (0, 720, 480));
        for size in [(848, 480), (1918, 1080)] {
            assert!(super::was_drawn_narrow(
                size,
                (1, 1),
                (Standard::Ntsc, true)
            ));
            assert!(!super::was_drawn_narrow(
                size,
                (1, 1),
                (Standard::Ntsc, false)
            ));
        }
        // What fills the frame was right.
        for (size, par, wide) in [
            ((720, 480), (40, 33), true),
            ((720, 480), (32, 27), true),
            ((1920, 1080), (1, 1), true),
            ((640, 480), (1, 1), false),
            ((720, 480), (10, 11), false),
        ] {
            assert!(
                !super::was_drawn_narrow(size, par, (Standard::Ntsc, wide)),
                "{size:?} {par:?}"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod scaler_tests {
    use super::{Geometry, OUTPUT_WIDTH, is_resized, render_rgb, render_rgb_one_by_one};
    use crate::Standard;

    /// M6.951: only a picture of the frame's own size and shape is not scaled.
    #[test]
    fn a_picture_of_the_frames_size_is_not_resized() {
        let ntsc = |wide| (Standard::Ntsc, wide);
        assert!(!is_resized((720, 480), (8, 9), ntsc(false)));
        assert!(!is_resized((720, 480), (32, 27), ntsc(true)));
        assert!(!is_resized((720, 576), (16, 15), (Standard::Pal, false)));
        // Letterboxed or pillarboxed, another size, another standard's.
        assert!(is_resized((720, 480), (32, 27), ntsc(false)));
        assert!(is_resized((720, 480), (8, 9), ntsc(true)));
        assert!(is_resized((1920, 1080), (1, 1), ntsc(true)));
        assert!(is_resized((720, 576), (16, 15), ntsc(false)));
    }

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
///
/// Nothing that runs on them waits for something else that is to run on them. There may be no more than two, so whoever
/// hands pictures on (and waits for a channel) has a thread of its own and gives these only the work on one picture
/// (M6.1095). And one that waits for a part of its work takes up any other work meanwhile, which may want the lock that it
/// holds itself: no lock is held over work that is shared out (M6.869), except that of a picture that is being read, which
/// `disccraft_photo` shares out among threads of its own.
pub(crate) fn picture_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let threads = if cfg!(test) {
            // The fewest, with which the tests find what waits for itself.
            2
        } else {
            std::thread::available_parallelism().map_or(2, |n| (n.get() / 4).clamp(2, 8))
        };
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|index| format!("disccraft-dvd-picture-{index}"))
            .build()
            .ok()
    })
    .as_ref()
}

/// What `work` makes of one picture, on the pictures' threads ([`picture_pool`]).
pub(crate) fn on_the_pictures_threads<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    match picture_pool() {
        Some(pool) => pool.install(work),
        None => work(),
    }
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
    use crate::dvd_planes::{Wanted, plane_frame420, plane_frame420_as};
    use crate::resample::Shrink;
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

    /// M6.953: a picture between black bars above and below it (a film of 2.4:1, 1.85:1) is as many lines high, from such
    /// a line on, that its colour's lines are whole: it is made from the decoded planes (through RGB its colours came out
    /// coarser and to one side), in the middle of the frame, its shape off by less than 1 %.
    #[test]
    fn a_letterboxed_picture_is_made_from_its_planes() {
        for size in [(480, 200), (444, 240), (640, 272), (854, 360), (1366, 768)] {
            for (lines, target, shown) in [
                (480, SIXTEEN_NINE, 16.0 / 9.0),
                (576, SIXTEEN_NINE, 16.0 / 9.0),
                (480, FOUR_THREE, 4.0 / 3.0),
                (576, FOUR_THREE, 4.0 / 3.0),
            ] {
                let g = super::target_geometry(size.0, size.1, (1, 1), lines, target).unwrap();
                let name = format!("{size:?} on {lines} lines: {g:?}");
                assert_eq!((g.x, g.width), (0, 720), "{name}");
                assert_eq!((g.y % 2, g.y * 2 + g.height), (0, lines), "{name}");
                let shape = shown * f64::from(lines) / f64::from(g.height);
                let own = f64::from(size.0) / f64::from(size.1);
                assert!((shape / own - 1.0).abs() < 0.01, "{name}: {shape}");
                let flat = |_: usize, _: usize, _: usize| 128;
                let frame = picture(size, Chroma::C420, Matrix::Bt709, flat);
                let made = plane_frame420(&frame, (720, lines as u16), target, true, false);
                assert!(made.is_some(), "{name} through RGB");
            }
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
                (size, SIXTEEN_NINE, Wanted::Picture),
            )
            .expect("the planes take it");
            // M6.767: by the kernel of the whole scale, as a picture shown as fields is.
            let whole = crate::dvd_planes::plane_frame420_as(
                &frame,
                size,
                SIXTEEN_NINE,
                (true, false),
                (Shrink::Whole, Wanted::Picture),
            )
            .expect("the planes take it");
            assert!(
                out.y == whole.y && out.cb == whole.cb && out.cr == whole.cr,
                "top first {top_first}"
            );
            let progressive = plane_frame420(&frame, size, SIXTEEN_NINE, true, false)
                .expect("the planes take it");
            assert_ne!(
                out.y, progressive.y,
                "a progressive picture is filtered sharper"
            );
        }
        let sd = picture((720, 480), Chroma::C420, Matrix::Bt601, detail);
        assert!(
            convert_moments(
                &sd,
                [Some(&sd), Some(&sd)],
                true,
                (size, FOUR_THREE, Wanted::Picture)
            )
            .is_none()
        );
    }

    /// M6.922: the luma made on its own, for the scan before the encode, is the whole picture's: with its colours moved
    /// before (made larger) or after (made smaller), filtered or bilinear, its fields apart or not.
    #[test]
    fn the_luma_on_its_own_is_the_pictures() {
        let detail = |plane: usize, x: usize, y: usize| -> u8 {
            match plane {
                0 => (16 + (x * 5 + y * 11) % 220) as u8,
                1 => (40 + (x * 3 + y * 2) % 170) as u8,
                _ => (30 + (x * 2 + y * 7) % 190) as u8,
            }
        };
        for (from, matrix) in [
            ((1920, 1080), Matrix::Bt709),
            ((352, 288), Matrix::Bt709),
            ((720, 576), Matrix::Bt601),
        ] {
            for chroma in [Chroma::C420, Chroma::C422, Chroma::C444] {
                let frame = picture(from, chroma, matrix, detail);
                for (max_quality, fields) in
                    [(true, false), (true, true), (false, false), (false, true)]
                {
                    let made = |wanted| {
                        let how = (Shrink::Sharp, wanted);
                        let quality = (max_quality, fields);
                        plane_frame420_as(&frame, (720, 480), SIXTEEN_NINE, quality, how)
                    };
                    let (whole, luma) = (made(Wanted::Picture), made(Wanted::Luma));
                    assert_eq!(whole.is_some(), luma.is_some());
                    assert!(
                        whole.map(|whole| whole.y) == luma.map(|luma| luma.y),
                        "{from:?} {chroma:?}, filtered {max_quality}, fields {fields}"
                    );
                }
            }
        }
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
                ((720, 480), SIXTEEN_NINE, Wanted::Picture),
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

    /// M6.790: a still interlaced picture's colours stay beside its luma when 4:2:2 chroma is made 4:2:0 within the
    /// fields: each 4:2:0 line has the colour of its own place between the two luma lines it belongs to. They had been
    /// half a line off, the top field's one way and the bottom field's the other.
    #[test]
    fn an_interlaced_pictures_colours_stay_where_they_are() {
        // The chroma climbs by 16 every 8 lines.
        let ramp = |plane: usize, _x: usize, y: usize| {
            if plane == 0 {
                100
            } else {
                (2 * (y % 64)) as u8
            }
        };
        let frame = picture((720, 480), Chroma::C422, Matrix::Bt601, ramp);
        let out =
            plane_frame420(&frame, (720, 480), FOUR_THREE, true, true).expect("the planes take it");
        for plane in [&out.cb, &out.cr] {
            for (row, line) in plane.as_chunks::<360>().0.iter().enumerate() {
                // Line `row` is at luma line 2 x row + 0.5 (the ramp's ends left out).
                let at = 2 * (row % 32);
                if (2..61).contains(&at) {
                    let expected = (2 * at + 1) as u8;
                    assert!(
                        line.iter().all(|s| *s == expected),
                        "line {row}: {} not {expected}",
                        line[0]
                    );
                }
            }
        }
    }

    /// What the planes do not take is rendered through RGB: RGB pictures, BT.2020 with its fields kept apart, an
    /// odd width. BT.2020 itself they take (M12.71): grey stays grey.
    #[test]
    fn what_the_planes_do_not_take_goes_through_rgb() {
        let flat = |_: usize, _: usize, _: usize| 128;
        let rgba = VideoFrame {
            data: PixelData::Rgba8(Arc::new(vec![0; 64 * 48 * 4])),
            ..picture((64, 48), Chroma::C420, Matrix::Bt709, flat)
        };
        assert!(plane_frame420(&rgba, (720, 480), FOUR_THREE, false, false).is_none());
        let wide_gamut = VideoFrame {
            color: ColorInfo {
                matrix: Matrix::Bt2020Ncl,
                primaries: Primaries::Bt2020,
                ..colour(Matrix::Bt709)
            },
            ..picture((64, 48), Chroma::C420, Matrix::Bt709, flat)
        };
        assert!(plane_frame420(&wide_gamut, (720, 480), FOUR_THREE, false, true).is_none());
        let grey = plane_frame420(&wide_gamut, (720, 480), FOUR_THREE, false, false).unwrap();
        for plane in [&grey.y, &grey.cb, &grey.cr] {
            assert!(plane.iter().all(|sample| sample.abs_diff(128) <= 1));
        }
        let odd = picture((65, 48), Chroma::C420, Matrix::Bt709, flat);
        assert!(plane_frame420(&odd, (720, 480), FOUR_THREE, false, false).is_none());
    }
}
