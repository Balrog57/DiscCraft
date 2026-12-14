//! HD transcode for Blu-ray.
//!
//! Decodes a supported media file, scales it to an HD frame, and encodes an elementary stream plus an access-unit
//! index: Annex B H.264, or MPEG-2 MP@HL ([`HdCodec::Mpeg2`]: the interlaced 1920 x 1080 formats, 59.94i / 50i,
//! and since M10.39 the progressive ones, 1080p and 720p). The functions and files named `h264` make either, as the
//! options say.

use std::convert::TryFrom;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use craft_video::h264::{
    Encoder, EncoderConfig, Packet, PacketFormat, Pass, PassStats, Preset, Profile, RateControl,
    YuvFrame,
};
use filmcraft_frame::{Chroma, PixelData, VideoFrame};
use filmcraft_time::Tick;

use crate::plane_colour::{PlanePicture, colour_map};
use crate::resample::{Samples, Shrink};
use crate::source::Source;
use crate::stream_fields::FieldsFrom;
use crate::{TICKS_PER_SECOND, TranscodeError, io_error};
use std::borrow::Cow;

mod player_buffer;
mod stretches;

pub use crate::decoded_room::set_installed_memory;
pub use stretches::set_encodes_at_a_time;

/// HD encoding settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HdOptions {
    /// Output width in pixels.
    pub width: u32,
    /// Output height in pixels.
    pub height: u32,
    /// Frame-rate numerator.
    pub fps_num: u32,
    /// Frame-rate denominator.
    pub fps_den: u32,
    /// Target bitrate in kilobits per second.
    pub target_kbps: u32,
    /// Maximum bitrate in kilobits per second.
    pub max_kbps: u32,
    /// The video coding.
    pub codec: HdCodec,
    /// How hard the MPEG-2 encoder searches for motion: Encore's quality (1 to 5; its "Long Form" MPEG-2
    /// presets' 3, the others' 5). The H.264 encoder has no such setting.
    pub quality: u8,
    /// How the pictures are made (Encore's rendering checkboxes).
    pub rendering: crate::Rendering,
    /// How the bit rate is kept: one-pass VBR (Encore's Blu-ray presets), two-pass VBR (the video is gone through
    /// twice, the first time to measure it) or CBR (the target is also the peak).
    pub mode: crate::RateMode,
    /// H.264 of an interlaced format (1080i, M12.28): the frames are coded as interlaced frames, the top field
    /// first (craft-video's `EncoderConfig::interlaced`). MPEG-2 HD is always signalled interlaced.
    pub interlaced: bool,
    /// A standard-definition frame (720 x 480 or 720 x 576: an SD Blu-ray's H.264, M10.41) shown 16:9, else 4:3: the
    /// shape of its pixels ([`output_pixel_aspect`]). An HD frame's is fixed by its size.
    pub wide: bool,
}

/// The video coding of an HD stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HdCodec {
    /// H.264 High Profile, progressive frames.
    #[default]
    H264,
    /// MPEG-2 MP@HL: 1920 x 1080 at 29.97 or 25 frames a second, signalled as interlaced (59.94i / 50i), each frame
    /// coded as one frame picture whose two fields are from the same moment, or (M12.37) from an interlaced source
    /// at that rate, of the source's two moments with the field tools; or (M10.39) a progressive sequence of
    /// 1080 lines at 23.976 or 24, or of 720 lines at 23.976, 24, 50 or 59.94 frames a second.
    Mpeg2,
    /// M12.43: H.265 / HEVC Main 10 (Ultra HD Blu-ray's codec, 3840 x 2160 or 1920 x 1080), progressive frames: I and
    /// P pictures (craft-video's encoder does not reorder), an IDR picture each second at most (the format's 1.001 s),
    /// BT.709 colour, the 8-bit pictures carried at 10 bits. Annex B with an access unit delimiter before every
    /// picture and the parameter sets before every IDR picture. One pass (a two-pass encode is made in one).
    Hevc,
}

/// One coded picture from either encoder, its times counted in frames.
struct Coded {
    data: Vec<u8>,
    pts: i64,
    dts: i64,
    keyframe: bool,
}

impl From<Packet> for Coded {
    fn from(packet: Packet) -> Self {
        Self {
            data: packet.data,
            pts: packet.pts,
            dts: packet.dts,
            keyframe: packet.keyframe,
        }
    }
}

/// M12.40 / M12.44: a hardware video encoder from outside this crate (the system's: the applications register it
/// with [`set_hardware_encoder`], the `platform` crate making it). It takes pictures in its codec's layout
/// ([`HardwareCodec`]) and gives Annex B access units in decoding order, without B pictures.
pub trait HardwareVideo {
    /// Encodes `picture` shown at `pts` (100 ns units): the access units it has ready.
    ///
    /// # Errors
    ///
    /// When the encoder fails.
    fn encode(&mut self, picture: &[u8], pts: i64) -> Result<Vec<HardwarePacket>, String>;

    /// The access units still held back, at the end.
    ///
    /// # Errors
    ///
    /// When the encoder fails.
    fn finish(&mut self) -> Result<Vec<HardwarePacket>, String>;
}

/// One access unit from a [`HardwareVideo`] encoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwarePacket {
    /// The access unit, start code prefixed (H.264: with its access unit delimiter; HEVC: the transcode adds the
    /// delimiter and the parameter sets where they are missing).
    pub data: Vec<u8>,
    /// Its presentation time, 100 ns units, as given.
    pub pts: i64,
    /// Whether it starts a GOP.
    pub key: bool,
}

/// The stream a [`HardwareVideo`] encoder makes, and the pictures it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwareCodec {
    /// Blu-ray's H.264 (High profile, level 4.1) from NV12 pictures: the luma, then the chroma samples interleaved.
    H264,
    /// HEVC Main 10 (M12.44) from P010 pictures: as NV12, but each sample two bytes, little-endian, its 10 bits at
    /// the top.
    HevcMain10,
}

/// What an HD stream asks of a [`HardwareVideo`] encoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareConfig {
    /// The stream to make.
    pub codec: HardwareCodec,
    /// Picture width.
    pub width: u32,
    /// Picture height.
    pub height: u32,
    /// Frame rate numerator.
    pub fps_num: u32,
    /// Frame rate denominator.
    pub fps_den: u32,
    /// Average bit rate, bit/s.
    pub bitrate: u32,
    /// Peak bit rate, bit/s.
    pub max_bitrate: u32,
    /// Constant bit rate (the average is the peak).
    pub cbr: bool,
    /// Frames from one key frame to the next.
    pub gop: u32,
    /// Slices a picture (H.264).
    pub slices: u32,
    /// The shape of a pixel (the VUI's sample aspect ratio).
    pub sar: (u32, u32),
    /// M12.51: `Some(top_first)` for an interlaced format's H.264: each frame (its two fields interleaved) coded as
    /// two field pictures, the top one first or not; `None` for progressive frames.
    pub fields: Option<bool>,
}

/// Makes a [`HardwareVideo`] encoder for an HD stream, or says why it cannot.
pub type HardwareFactory = fn(&HardwareConfig) -> Result<Box<dyn HardwareVideo>, String>;

static HARDWARE: std::sync::RwLock<Option<HardwareFactory>> = std::sync::RwLock::new(None);

/// Uses `factory`'s hardware encoders for the HD H.264 (M12.40) and HEVC (M12.44) the transcodes make, or none
/// (`None`, the default): one pass (VBR or CBR; HEVC is always one pass), and a two-pass H.264 as the encoder's one pass
/// and, when its size came out off the target, once more at a corrected average (M12.47); an interlaced format's H.264
/// as fields (M12.51: [`HardwareConfig::fields`], which only some encoders take); a video whose hardware encode cannot
/// start or fails is encoded again on the CPU.
pub fn set_hardware_encoder(factory: Option<HardwareFactory>) {
    if let Ok(mut slot) = HARDWARE.write() {
        *slot = factory;
    }
}

fn hardware_encoder() -> Option<HardwareFactory> {
    HARDWARE.read().ok().and_then(|slot| *slot)
}

/// The times (100 ns) at which a [`GpuVideo`] codes a picture shown at the first time, the next picture shown at the
/// second (`None`: it is the last): none, one or several (M12.56: another frame rate).
pub type GpuTimes<'a> = dyn FnMut(i64, Option<i64>) -> Vec<i64> + 'a;

/// M12.55: a transcode kept on the graphics card, from outside this crate (the platform's: NVIDIA's decoder scales the
/// source's pictures there and its encoder codes them, no picture coming back to the processor). It takes the
/// source's coded access units with their times (100 ns), asks `times` at what times (100 ns) to code each picture it
/// decodes, once the next one's time is known, and gives the access units it coded, as a [`HardwareVideo`] does.
pub trait GpuVideo {
    /// Takes one access unit (Annex B) shown at `pts`.
    ///
    /// # Errors
    ///
    /// When the decoder or the encoder fails.
    fn push(
        &mut self,
        unit: &[u8],
        pts: i64,
        times: &mut GpuTimes<'_>,
    ) -> Result<Vec<HardwarePacket>, String>;

    /// The pictures held back (the last one's times asked with no next picture) and the last access units, at the
    /// end.
    ///
    /// # Errors
    ///
    /// When the decoder or the encoder fails.
    fn finish(&mut self, times: &mut GpuTimes<'_>) -> Result<Vec<HardwarePacket>, String>;
}

/// The coding of the source a [`GpuVideo`] decodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuSourceCodec {
    /// H.264.
    H264,
    /// HEVC.
    Hevc,
}

/// M12.58: a source's colours as a table the card interpolates (the processor's path's conversion through RGB at a
/// grid of Y'CbCr code values, `crate::colour_table`).
#[derive(Debug, Clone, PartialEq)]
pub struct GpuColours {
    /// The source's bits a sample (8 to 10).
    pub bits: u32,
    /// The grid's points along each axis.
    pub points: u32,
    /// For each point (Y' slowest, Cr fastest), its BT.709 Y'CbCr at 16–235: `points`³ x 3 values.
    pub table: Vec<f32>,
}

/// What a [`GpuVideo`] decodes and where its pictures go in the stream's frame (M12.56).
#[derive(Debug, Clone, PartialEq)]
pub struct GpuSource {
    /// The source's coding.
    pub codec: GpuSourceCodec,
    /// The size its pictures are shown at, as the other paths take them (turned, when they are): a stream whose
    /// decoder shows another size (cropped otherwise) is refused.
    pub shown: (u32, u32),
    /// The rectangle of the frame its pictures are scaled into: left, top, width and height, each even; the rest is
    /// black (the bands of a picture of another shape).
    pub area: [u32; 4],
    /// M12.57: how its pictures are turned to be shown: a, b, c, d of the matrix taking a coded sample (x, y) to
    /// (a x + c y, b x + d y), each -1, 0 or 1 (an MP4 track's; `[1, 0, 0, 1]`: not turned).
    pub turn: [i32; 4],
    /// M12.58: the table that converts its colours (HDR, BT.2020), or none (already BT.709 at 16–235).
    pub colours: Option<GpuColours>,
    /// M12.60: an interlaced source whose two fields stay apart in the frames coded as fields (the same lines, the
    /// same rate, [`fields_from`]): decoded woven and scaled across only. M12.69: with [`GpuSource::moments`], at
    /// another height too: each frame's lines woven from the moments of its two fields.
    pub fields: bool,
    /// M6.785: a progressive source of another rate than the frames coded, each frame woven of two of its pictures, or
    /// (M6.955) both its fields from one ([`FieldsFrom::Frames`]): the times asked for a picture are its fields' then, a
    /// frame's time once for each of its fields, the top one's first. M6.956: with [`GpuSource::moments`], an interlaced
    /// source of another rate, its moments woven so ([`FieldsFrom::Moments`]).
    pub pairs: bool,
    /// M12.69: an interlaced source made the moments of its fields on the card, as the processor's path makes them
    /// ([`crate::deinterlace`]): each moment a picture at its own time (the second field's half a frame after the
    /// frame's), or with [`GpuSource::fields`] the two woven into one frame.
    pub moments: Option<GpuMoments>,
    /// M12.70: how its pictures (or their fields' moments), turned and converted before, are scaled into
    /// [`GpuSource::area`] as the processor's path scales them; none: they have the area's size, or (an odd size) the
    /// decoder scales them.
    pub scale: Option<GpuScale>,
}

/// M12.69: the weights the card's scaler gives each output sample's source samples along an axis, the same number for
/// each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuTaps {
    /// The weights of each output sample.
    pub count: u32,
    /// Each output sample's first source sample.
    pub first: Vec<u32>,
    /// `count` weights for each output sample in turn (1 << 14 in all a sample).
    pub weights: Vec<i32>,
}

/// M12.69: how an interlaced source's frames are made the moments of their fields on the card ([`GpuSource::moments`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuMoments {
    /// Whether the top field comes first in time.
    pub top_first: bool,
    /// Half a frame of the source (100 ns): how long after the frame's time its second field's moment is.
    pub half: i64,
    /// The time (100 ns) the pictures wanted start at.
    pub from: i64,
}

/// M12.69 / M12.70: how a source's pictures are scaled on the card ([`GpuSource::scale`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuScale {
    /// How the luma is scaled from the source's size to the pictures' in the frame: across and down.
    pub luma: [GpuTaps; 2],
    /// How the chroma is scaled (half the luma's size each way): across and down.
    pub chroma: [GpuTaps; 2],
}

impl GpuScale {
    /// Pictures of `shown`'s size scaled to `area`'s with the filters the processor's path takes under "Use Maximum
    /// Render Quality": a progressive picture's, or with `fields` those of a frame whose lines are its fields' (M6.767).
    /// `None`: a size the scaler does not take (an odd one).
    #[must_use]
    pub fn new(shown: (u32, u32), area: (u32, u32), fields: bool) -> Option<Self> {
        let sizes = [shown.0, shown.1, area.0, area.1];
        if !sizes.iter().all(|size| size.is_multiple_of(2)) {
            return None;
        }
        let shrink = if fields { Shrink::Whole } else { Shrink::Sharp };
        let taps = |source: u32, out: u32, samples: Samples| {
            crate::resample::tap_table(
                usize::try_from(source).ok()?,
                usize::try_from(out).ok()?,
                samples,
                shrink,
            )
        };
        let pixels = Samples::Pixels;
        Some(Self {
            luma: [
                taps(shown.0, area.0, pixels)?,
                taps(shown.1, area.1, pixels)?,
            ],
            chroma: [
                taps(shown.0 / 2, area.0 / 2, Samples::Chroma)?,
                taps(shown.1 / 2, area.1 / 2, pixels)?,
            ],
        })
    }
}

/// M12.69 / M12.70: the processor's path's scaling of a picture (its Y', Cb and Cr planes, 8-bit 4:2:0, `shown` large)
/// to `area`'s size: what the card's kernels are checked against (crates/platform). `fields` as for [`GpuScale::new`].
#[doc(hidden)]
#[must_use]
pub fn reference_picture(
    [y, u, v]: [&[u8]; 3],
    shown: (usize, usize),
    area: (usize, usize),
    fields: bool,
) -> Option<[Vec<u8>; 3]> {
    let shrink = if fields { Shrink::Whole } else { Shrink::Sharp };
    let scaled = |plane: &[u8], (sw, sh): (usize, usize), (w, h): (usize, usize), samples| {
        let mut out = vec![0; w.checked_mul(h)?];
        crate::resample::scale_plane_filtered(
            plane,
            (sw, sh),
            &mut out,
            w,
            (0, 0, w, h),
            (samples, crate::resample::Enlarge::Lanczos, shrink),
        )?;
        Some(out)
    };
    let half = |(w, h): (usize, usize)| (w / 2, h / 2);
    Some([
        scaled(y, shown, area, Samples::Pixels)?,
        scaled(u, half(shown), half(area), Samples::Chroma)?,
        scaled(v, half(shown), half(area), Samples::Chroma)?,
    ])
}

/// M12.69: the processor's path's moment of a field of an interlaced picture (`frames`: the frame before it, it and the
/// one after it, each its Y', Cb and Cr planes, 8-bit 4:2:0, `shown` large), its second field's or its first's
/// (`second`), scaled to `area`'s size ([`reference_picture`], `fields` as there): what the card's kernels are checked
/// against (crates/platform).
#[doc(hidden)]
#[must_use]
pub fn reference_moment(
    frames: [Option<[&[u8]; 3]>; 3],
    shown: (usize, usize),
    (top_first, second): (bool, bool),
    area: (usize, usize),
    fields: bool,
) -> Option<[Vec<u8>; 3]> {
    let picture = |[y, u, v]: [&[u8]; 3]| PlanePicture {
        y: Cow::Owned(y.to_vec()),
        u: Cow::Owned(u.to_vec()),
        v: Cow::Owned(v.to_vec()),
        width: shown.0,
        height: shown.1,
    };
    let [before, now, after] = frames.map(|frame| frame.map(picture));
    let keep_top = top_first != second;
    let moment = crate::deinterlace::one_field(
        &now?,
        (keep_top, !second),
        [before.as_ref(), after.as_ref()],
    );
    reference_picture([&moment.y, &moment.u, &moment.v], shown, area, fields)
}

/// Makes a [`GpuVideo`] for a source and an HD stream (H.264, as frames or, M12.56, as fields), or says why it
/// cannot.
pub type GpuFactory = fn(&GpuSource, &HardwareConfig) -> Result<Box<dyn GpuVideo>, String>;

static GPU: std::sync::RwLock<Option<GpuFactory>> = std::sync::RwLock::new(None);

/// M12.55: makes the HD H.264 of the sources it takes on the graphics card with `factory`, or not (`None`, the
/// default): H.264 or HEVC in an MP4 / QuickTime or Matroska file or (M12.59) a transport stream, progressive, its pictures BT.709 at 16–235
/// ([`gpu_pass`]); M12.56: at another frame rate too, of another shape (with black bands), into an interlaced format
/// (each frame as its two fields); M12.60 / M12.69: interlaced too (its fields kept apart, or made the moments of its
/// fields there). Any other source, or one whose transcode there cannot start or fails, goes the hardware encoder's
/// way ([`set_hardware_encoder`]) or the CPU's.
pub fn set_gpu_transcoder(factory: Option<GpuFactory>) {
    if let Ok(mut slot) = GPU.write() {
        *slot = factory;
    }
}

fn gpu_transcoder() -> Option<GpuFactory> {
    GPU.read().ok().and_then(|slot| *slot)
}

/// M12.47: the average a hardware encoder's second pass asks for, or none (the first pass is kept). A hardware
/// encoder takes no new bit rate while it encodes (NVIDIA's says yes and carries on at the first), and given one
/// quantiser a GOP from a first pass's sizes, it came out larger and worse than its own rate control (ADR 0002). So
/// the two passes are its one pass twice: the second at the first's average `first_mean` times how far the first's
/// size (`written`) came from the target (`target`, bytes), within a half and one and a half times, under nine
/// tenths of the peak `max` (bit/s). There is a second pass when the first went more than 2 % over (the disc must
/// hold it) or between 2 % and 30 % under (room for a better picture); further under, the video needs no more (an
/// easy picture takes what it takes) and the first pass is kept.
fn second_pass_mean(first_mean: u32, max: u32, target: u64, written: u64) -> Option<u32> {
    if written == 0 || target == 0 {
        return None;
    }
    let ratio = target as f64 / written as f64;
    let over = ratio < 1.0 / 1.02;
    let room = ratio > 1.02 && ratio < 1.0 / 0.7;
    if !over && !room {
        return None;
    }
    let mean = f64::from(first_mean) * ratio.clamp(0.5, 1.5);
    let ceiling = f64::from(max) * 0.9;
    // `as` saturates; the value is within u32's range.
    Some(mean.min(ceiling).max(1.0) as u32)
}

/// The hardware encoder's settings for `options`: the CPU's GOP, slices and pixel shape; 90 % of the target as the
/// average (a hardware encoder overshot it by about a tenth on detailed pictures, M12.39).
fn hardware_config(
    options: &HdOptions,
    codec: HardwareCodec,
    kept: Option<bool>,
) -> HardwareConfig {
    let cbr = options.mode == crate::RateMode::Cbr;
    let target = options.target_kbps.saturating_mul(1000);
    HardwareConfig {
        codec,
        width: options.width,
        height: options.height,
        fps_num: options.fps_num,
        fps_den: options.fps_den,
        bitrate: if cbr { target } else { target / 10 * 9 },
        max_bitrate: if cbr {
            target
        } else {
            options.max_kbps.saturating_mul(1000)
        },
        cbr,
        gop: keyint(options),
        slices: match codec {
            HardwareCodec::H264 => 4,
            HardwareCodec::HevcMain10 => 1,
        },
        sar: output_pixel_aspect(options.width, options.height, options.wide),
        fields: hardware_fields(options, codec, kept),
    }
}

/// M12.51: an interlaced format's H.264 is coded as fields, the top one first unless the source keeps its bottom field
/// first ([`fields_from`], as the CPU's encoder marks it).
fn hardware_fields(options: &HdOptions, codec: HardwareCodec, kept: Option<bool>) -> Option<bool> {
    (codec == HardwareCodec::H264 && options.interlaced).then_some(kept != Some(false))
}

/// A hardware encoder at work and where it is: one frame in 100 ns units, and the pictures given out so far; for
/// HEVC (M12.44) the last parameter sets it gave (Annex B), to repeat before an IDR picture without them.
struct HardwareState {
    encoder: Box<dyn HardwareVideo>,
    codec: HardwareCodec,
    frame: i64,
    given: i64,
    last_pts: Option<i64>,
    sets: Vec<u8>,
}

impl HardwareState {
    /// `packets` as coded units in frames, decoded in the order they come (no B pictures: each as shown).
    fn coded(&mut self, packets: Vec<HardwarePacket>) -> Result<Vec<Coded>, TranscodeError> {
        packets
            .into_iter()
            .map(|packet| {
                let pts = packet
                    .pts
                    .checked_add(self.frame / 2)
                    .and_then(|time| time.checked_div(self.frame))
                    .ok_or_else(|| TranscodeError::Encode("a hardware picture time".to_string()))?;
                if self.last_pts.is_some_and(|last| pts <= last) {
                    return Err(TranscodeError::Encode(
                        "the hardware encoder reordered the pictures".to_string(),
                    ));
                }
                self.last_pts = Some(pts);
                self.given = self.given.saturating_add(1);
                let data = match self.codec {
                    HardwareCodec::H264 => packet.data,
                    HardwareCodec::HevcMain10 => {
                        hevc_hardware_unit(&packet.data, packet.key, &mut self.sets)?
                    }
                };
                Ok(Coded {
                    data,
                    pts,
                    dts: pts,
                    keyframe: packet.key,
                })
            })
            .collect()
    }
}

/// `planes` as one NV12 picture `width` x `height`.
fn nv12_of(planes: &YuvPlanes, (width, height): (usize, usize)) -> Result<Vec<u8>, TranscodeError> {
    let wrong =
        || TranscodeError::Encode("a picture the wrong size for the hardware encoder".to_string());
    let luma = width.checked_mul(height).ok_or_else(wrong)?;
    let half = width / 2;
    // M6.575: the buffer made at its size and filled row by row (pushing a byte at a time took a millisecond a
    // 1080 picture, on the thread that feeds the hardware encoder).
    let mut nv12 = vec![0u8; luma.saturating_add(width.saturating_mul(height / 2))];
    let (y_out, uv_out) = nv12.split_at_mut(luma);
    for (row, out) in y_out.chunks_exact_mut(width.max(1)).enumerate() {
        let start = row.checked_mul(planes.y_stride).ok_or_else(wrong)?;
        out.copy_from_slice(
            planes
                .y
                .get(start..start.checked_add(width).ok_or_else(wrong)?)
                .ok_or_else(wrong)?,
        );
    }
    for (row, out) in uv_out.chunks_exact_mut(width.max(1)).enumerate() {
        let start = row.checked_mul(planes.uv_stride).ok_or_else(wrong)?;
        let end = start.checked_add(half).ok_or_else(wrong)?;
        let (u, v) = (
            planes.u.get(start..end).ok_or_else(wrong)?,
            planes.v.get(start..end).ok_or_else(wrong)?,
        );
        for (([first, second], cb), cr) in out.as_chunks_mut::<2>().0.iter_mut().zip(u).zip(v) {
            *first = *cb;
            *second = *cr;
        }
    }
    Ok(nv12)
}

/// The encoder of an HD stream: H.264, or MPEG-2 for the interlaced formats (with what each picture took, for a
/// first pass of two), or (M12.40) a hardware H.264 encoder.
enum HdEncoder {
    H264(Box<Encoder>),
    /// M12.43: the encoder, and its parameter sets as Annex B (VPS, SPS, PPS). Only with the `hevc` feature (M12.45).
    #[cfg(feature = "hevc")]
    Hevc(Box<craft_video::hevc::Encoder>, Vec<u8>),
    Hardware(HardwareState),
    Mpeg2(
        Box<disccraft_mpeg2venc::encoder::Encoder>,
        Vec<disccraft_mpeg2venc::encoder::PictureStats>,
        Box<HdGops>,
    ),
}

/// M6.759: where an HD MPEG-2 encode starts its GOPs, all closed: every `gop_size` frames, and on a new scene's first
/// frame ([`disccraft_mpeg2venc::encoder::SceneCuts`], as a DVD's since M6.758), the count starting again there.
struct HdGops {
    planner: crate::picture::GopPlanner,
    cuts: disccraft_mpeg2venc::encoder::SceneCuts,
}

impl HdGops {
    fn new(gop_size: u16) -> Self {
        Self::starting(gop_size, &[])
    }

    /// M6.802: with GOPs on the frames `starts` too.
    fn starting(gop_size: u16, starts: &[u64]) -> Self {
        let gop = u64::from(gop_size.max(1));
        Self {
            planner: crate::picture::GopPlanner::new(gop, gop, starts),
            cuts: disccraft_mpeg2venc::encoder::SceneCuts::new(),
        }
    }

    /// How `frame`, number `index` (each asked for in order, from 0), starts a GOP, and what was seen of it to tell.
    fn starts(
        &mut self,
        index: u64,
        frame: &disccraft_mpeg2venc::Frame420,
    ) -> (
        disccraft_mpeg2venc::encoder::GopStart,
        disccraft_mpeg2venc::encoder::Look,
    ) {
        use disccraft_mpeg2venc::encoder::GopStart;
        let look = self.cuts.look(frame);
        let start = match self.planner.starts(index, look.new_scene) {
            GopStart::Continue => GopStart::Continue,
            GopStart::Open | GopStart::Closed => GopStart::Closed,
        };
        (start, look)
    }
}

/// What a one-pass VBR measured of every frame before coding them ([`scan_range`]): MPEG-2's (M6.741), with the
/// coded size its frames are made at and where its GOPs start (M6.759), or H.264's (M6.751).
enum HdScan {
    Mpeg2(
        Box<disccraft_mpeg2venc::encoder::Scan>,
        (u16, u16),
        Box<HdGops>,
    ),
    H264(Box<craft_video::h264::FrameScan>),
}

impl HdScan {
    /// An empty scan for the encoder of `options` (`fields`: as [`HdEncoder::with_pass`]).
    fn new(options: &HdOptions, fields: Option<bool>) -> Result<Self, TranscodeError> {
        match options.codec {
            HdCodec::H264 => craft_video::h264::FrameScan::new(&h264_config(options, fields))
                .map(|scan| Self::H264(Box::new(scan)))
                .map_err(|error| TranscodeError::Encode(error.to_string())),
            HdCodec::Mpeg2 => {
                let (config, _) = mpeg2_config(options)?;
                Ok(Self::Mpeg2(
                    Box::new(disccraft_mpeg2venc::encoder::Scan::new()),
                    config.format.coded_size(config.standard),
                    Box::new(HdGops::new(config.gop_size)),
                ))
            }
            HdCodec::Hevc => Err(TranscodeError::Encode(
                "HEVC is coded without a scan".to_string(),
            )),
        }
    }

    /// MPEG-2's scan (M6.760: one read from a file instead of made).
    fn kept(
        options: &HdOptions,
        scan: disccraft_mpeg2venc::encoder::Scan,
    ) -> Result<Self, TranscodeError> {
        let (config, _) = mpeg2_config(options)?;
        Ok(Self::Mpeg2(
            Box::new(scan),
            config.format.coded_size(config.standard),
            Box::new(HdGops::new(config.gop_size)),
        ))
    }

    /// Measures frame `index`, made as the encoder will be given it.
    fn push(&mut self, planes: &YuvPlanes, index: u64) -> Result<(), TranscodeError> {
        match self {
            Self::Mpeg2(scan, coded, gops) => {
                // M6.744: the GOPs the encode starts (M6.759: [`HdGops`]), all closed.
                let frame = mpeg2_frame(planes, *coded)?;
                let (start, look) = gops.starts(index, &frame);
                scan.push_look(&look, start);
                Ok(())
            }
            Self::H264(scan) => scan
                .push(&planes.frame())
                .map_err(|error| TranscodeError::Encode(error.to_string())),
        }
    }
}

/// Which pass of a two-pass encode an [`HdEncoder`] makes (M6.328).
enum HdPass {
    /// The only one.
    Single,
    /// The first of two: it measures the pictures; what it writes is not kept.
    First,
    /// The second, from what the first measured.
    Second(HdStats),
}

/// What a first pass measured.
enum HdStats {
    H264(PassStats),
    Mpeg2(Vec<disccraft_mpeg2venc::encoder::PictureStats>),
}

/// The pictures of a Blu-ray's MPEG-2 GOP of `second` pictures a second (M6.889): an I picture and as many B B P groups as
/// stay under a second, the longest a Blu-ray's GOP may be (the GOPs are closed: each ends with a P picture). Against half a
/// second, as on a DVD, VMAF rose by 0.56 at 18 Mbit/s and 0.25 at 28 on average over seven 1080p clips (at most 0.91), and
/// by 0.37 and 0.32 on a 1080i one.
#[must_use]
pub fn mpeg2_gop(second: u32) -> u32 {
    (second.saturating_sub(2) / 3)
        .saturating_mul(3)
        .saturating_add(1)
}

/// The MPEG-2 encoder's settings for `options`, and the rate of a progressive sequence: 1920 x 1080, or (M6.393)
/// HDV's 1440 x 1080, as 59.94i / 50i (29.97 or 25 frames a second) or (M10.39) progressive at 23.976 or 24, and
/// 1280 x 720 progressive at 23.976, 24, 50 or 59.94.
fn mpeg2_config(
    options: &HdOptions,
) -> Result<
    (
        disccraft_mpeg2venc::encoder::EncoderConfig,
        Option<disccraft_mpeg2venc::encoder::FrameRate>,
    ),
    TranscodeError,
> {
    use disccraft_mpeg2venc::encoder::{Format, FrameRate};
    let unsupported = || {
        TranscodeError::Unsupported(
            "MPEG-2 HD is 1080 lines as 59.94i, 50i, 23.976p or 24p, or 720 lines as 23.976p, 24p, 50p or 59.94p"
                .to_string(),
        )
    };
    let rate = FrameRate::of(options.fps_num, options.fps_den).ok_or_else(unsupported)?;
    let (format, progressive) = match (options.width, options.height, rate) {
        (1920 | 1440, 1080, FrameRate::Fps29_97 | FrameRate::Fps25) => (Format::Hd1080, None),
        (1920 | 1440, 1080, FrameRate::Fps23_976 | FrameRate::Fps24) => {
            (Format::Hd1080, Some(rate))
        }
        (
            1280,
            720,
            FrameRate::Fps23_976 | FrameRate::Fps24 | FrameRate::Fps50 | FrameRate::Fps59_94,
        ) => (Format::Hd720, Some(rate)),
        _ => return Err(unsupported()),
    };
    let format = if options.width == 1440 {
        Format::Hd1440
    } else {
        format
    };
    let standard = if matches!(rate, FrameRate::Fps25 | FrameRate::Fps50) {
        disccraft_mpeg2venc::Standard::Pal
    } else {
        disccraft_mpeg2venc::Standard::Ntsc
    };
    let nominal = match progressive {
        Some(rate) => rate.nominal(),
        None if standard == disccraft_mpeg2venc::Standard::Ntsc => 30,
        None => 25,
    };
    let gop_size = u16::try_from(mpeg2_gop(nominal)).unwrap_or(22);
    let config = disccraft_mpeg2venc::encoder::EncoderConfig {
        standard,
        gop_size,
        bitrate: options.target_kbps.saturating_mul(1000),
        // CBR: the target is also the peak.
        max_bitrate: if options.mode == crate::RateMode::Cbr {
            options.target_kbps.saturating_mul(1000)
        } else {
            options.max_kbps.saturating_mul(1000)
        },
        wide: true,
        format,
        pulldown: false,
    };
    Ok((config, progressive))
}

/// The MPEG-2 encoder for `options` ([`mpeg2_config`]): a progressive sequence at a progressive format's rate.
fn mpeg2_encoder(
    options: &HdOptions,
) -> Result<disccraft_mpeg2venc::encoder::Encoder, TranscodeError> {
    let (config, progressive) = mpeg2_config(options)?;
    let mut encoder = disccraft_mpeg2venc::encoder::Encoder::new(config)
        .map_err(|error| TranscodeError::Encode(error.to_string()))?;
    if let Some(rate) = progressive {
        encoder
            .set_progressive(rate)
            .map_err(|error| TranscodeError::Encode(error.to_string()))?;
    }
    Ok(encoder)
}

/// `planes` (1920 x 1080) as the MPEG-2 encoder's frame of the coded size (1920 x 1088): the last line repeated
/// below the picture, which codes to almost nothing.
fn mpeg2_frame(
    planes: &YuvPlanes,
    coded: (u16, u16),
) -> Result<disccraft_mpeg2venc::Frame420, TranscodeError> {
    let pad = |plane: &[u8], stride: usize, width: usize, height: usize| -> Option<Vec<u8>> {
        if stride == 0 || width > stride {
            return None;
        }
        let mut out = Vec::with_capacity(width.checked_mul(height)?);
        let rows = plane.len() / stride;
        for row in 0..height {
            let from = row.min(rows.checked_sub(1)?).checked_mul(stride)?;
            out.extend_from_slice(plane.get(from..from.checked_add(width)?)?);
        }
        Some(out)
    };
    let (width, height) = (usize::from(coded.0), usize::from(coded.1));
    let planes = (|| {
        Some((
            pad(&planes.y, planes.y_stride, width, height)?,
            pad(&planes.u, planes.uv_stride, width / 2, height / 2)?,
            pad(&planes.v, planes.uv_stride, width / 2, height / 2)?,
        ))
    })();
    let (y, cb, cr) =
        planes.ok_or_else(|| TranscodeError::Unsupported("picture too small".to_string()))?;
    Ok(disccraft_mpeg2venc::Frame420 {
        width: coded.0,
        height: coded.1,
        y,
        cb,
        cr,
    })
}

impl HdEncoder {
    fn new(options: &HdOptions) -> Result<Self, TranscodeError> {
        Self::with_pass(options, HdPass::Single, None)
    }

    /// The registered hardware encoder for a video's H.264 (M12.40; M12.51 an interlaced format's as fields, `kept`
    /// saying which comes first) or HEVC (M12.44) in one pass; `None` when there is none, the stream is not one it
    /// makes, or it cannot start.
    fn hardware(options: &HdOptions, pass: &HdPass, kept: Option<bool>) -> Option<Self> {
        let factory = hardware_encoder()?;
        let codec = match options.codec {
            HdCodec::H264 => HardwareCodec::H264,
            // HEVC only with the `hevc` feature (M12.45).
            HdCodec::Hevc if cfg!(feature = "hevc") => HardwareCodec::HevcMain10,
            HdCodec::Hevc | HdCodec::Mpeg2 => return None,
        };
        if !matches!(pass, HdPass::Single) {
            return None;
        }
        Self::hardware_at(options, codec, None, factory, kept)
    }

    /// The hardware H.264 encoder at the average `mean` (bit/s) instead of [`hardware_config`]'s: the second of two
    /// passes (M12.47, [`second_pass_mean`]).
    fn hardware_at_mean(options: &HdOptions, mean: u32, kept: Option<bool>) -> Option<Self> {
        let factory = hardware_encoder()?;
        if options.codec != HdCodec::H264 {
            return None;
        }
        Self::hardware_at(options, HardwareCodec::H264, Some(mean), factory, kept)
    }

    fn hardware_at(
        options: &HdOptions,
        codec: HardwareCodec,
        mean: Option<u32>,
        factory: HardwareFactory,
        kept: Option<bool>,
    ) -> Option<Self> {
        let mut config = hardware_config(options, codec, kept);
        if let Some(mean) = mean {
            config.bitrate = mean;
        }
        let encoder = factory(&config).ok()?;
        let frame = i64::from(options.fps_den)
            .checked_mul(10_000_000)?
            .checked_div(i64::from(options.fps_num))?;
        Some(Self::Hardware(HardwareState {
            encoder,
            codec,
            frame: frame.max(1),
            given: 0,
            last_pts: None,
            sets: Vec::new(),
        }))
    }

    /// An encoder for `pass` of a two-pass encode; `fields`: of pictures whose two fields were taken at different
    /// moments, the top one first or not ([`fields_from`]), which MPEG-2 codes with its field tools (M12.36) and both
    /// codecs mark in that order (M12.42: a source whose bottom field comes first stays so). H.264 codes the
    /// interlaced formats' frames as interlaced frames either way.
    fn with_pass(
        options: &HdOptions,
        pass: HdPass,
        fields: Option<bool>,
    ) -> Result<Self, TranscodeError> {
        match options.codec {
            HdCodec::H264 => {
                let mut config = h264_config(options, fields);
                config.pass = match pass {
                    HdPass::Single | HdPass::Second(HdStats::Mpeg2(_)) => Pass::Single,
                    HdPass::First => Pass::First,
                    HdPass::Second(HdStats::H264(stats)) => Pass::Second(stats),
                };
                Encoder::new(config)
                    .map(|encoder| Self::H264(Box::new(encoder)))
                    .map_err(|error| TranscodeError::Encode(error.to_string()))
            }
            HdCodec::Hevc => hevc_encoder(options),
            HdCodec::Mpeg2 => {
                let mut encoder = mpeg2_encoder(options)?;
                encoder.set_quality(options.quality);
                encoder.set_b_frames(crate::picture::B_FRAMES);
                // M6.952: what stays in the picture is quantised finer than what is soon gone.
                encoder.set_look_ahead(true);
                if let Some(top_first) = fields {
                    encoder.set_interlaced(top_first);
                }
                match &pass {
                    HdPass::Second(HdStats::Mpeg2(first)) => encoder.plan_second_pass(first),
                    // M6.740: the first pass measures with Test Model 5's rate control, as before.
                    HdPass::First => encoder.set_first_pass(),
                    HdPass::Single | HdPass::Second(_) => {}
                }
                let (config, _) = mpeg2_config(options)?;
                Ok(Self::Mpeg2(
                    Box::new(encoder),
                    Vec::new(),
                    Box::new(HdGops::new(config.gop_size)),
                ))
            }
        }
    }

    /// M6.1027: the H.264 encoder at one `quantiser` (that of the P pictures) instead of a bit rate, of the same stream
    /// otherwise as [`HdEncoder::with_pass`]'s.
    fn at_quantiser(
        options: &HdOptions,
        quantiser: u8,
        fields: Option<bool>,
    ) -> Result<Self, TranscodeError> {
        let mut config = h264_config(options, fields);
        config.rate = RateControl::Qp(quantiser);
        Encoder::new(config)
            .map(|encoder| Self::H264(Box::new(encoder)))
            .map_err(|error| TranscodeError::Encode(error.to_string()))
    }

    /// The sequence parameter set (a NAL unit) of the H.264 encoder's streams.
    fn parameter_set(options: &HdOptions, fields: Option<bool>) -> Result<Vec<u8>, TranscodeError> {
        Encoder::new(h264_config(options, fields))
            .map(|encoder| encoder.sps_pps().0)
            .map_err(|error| TranscodeError::Encode(error.to_string()))
    }

    /// Says how many frames the video has (M6.740): MPEG-2's one-pass VBR then ends on its target.
    fn set_frame_count(&mut self, frames: u64) {
        if let Self::Mpeg2(encoder, ..) = self {
            encoder.set_frame_count(frames);
        }
    }

    /// Gives a one-pass VBR what every frame costs ([`scan_range`]): MPEG-2's (M6.741) and H.264's (M6.751).
    fn set_scan(&mut self, scan: HdScan) -> Result<(), TranscodeError> {
        match (self, scan) {
            (Self::Mpeg2(encoder, ..), HdScan::Mpeg2(scan, ..)) => encoder.set_scan(*scan),
            (Self::H264(encoder), HdScan::H264(scan)) => encoder
                .set_scan(&scan)
                .map_err(|error| TranscodeError::Encode(error.to_string()))?,
            _ => {}
        }
        Ok(())
    }

    /// What a first pass measured.
    fn stats(&self) -> Option<HdStats> {
        match self {
            Self::H264(encoder) => encoder.pass_stats().map(HdStats::H264),
            Self::Hardware(_) => None,
            #[cfg(feature = "hevc")]
            Self::Hevc(..) => None,
            Self::Mpeg2(_, pictures, _) => Some(HdStats::Mpeg2(pictures.clone())),
        }
    }

    /// Encodes picture `index`: the pictures that are ready (H.264 holds some back to reorder them).
    fn encode(
        &mut self,
        planes: &YuvPlanes,
        index: i64,
        options: &HdOptions,
    ) -> Result<Vec<Coded>, TranscodeError> {
        self.encode_packed(planes, None, index, options)
    }

    /// The hardware encoder's picture layout for pictures of `options` (M6.575: [`encode_range`] makes it on the
    /// decoding thread, which has time to spare, instead of the thread that feeds the encoder): NV12 at the size.
    fn packing(&self, options: &HdOptions) -> Option<(usize, usize)> {
        matches!(self, Self::Hardware(_)).then(|| {
            (
                usize::try_from(options.width).unwrap_or(0),
                usize::try_from(options.height).unwrap_or(0),
            )
        })
    }

    /// [`HdEncoder::encode`], with the picture already in the hardware encoder's layout when `packed` (NV12 from
    /// [`HdEncoder::packing`]).
    fn encode_packed(
        &mut self,
        planes: &YuvPlanes,
        packed: Option<&[u8]>,
        index: i64,
        options: &HdOptions,
    ) -> Result<Vec<Coded>, TranscodeError> {
        match self {
            Self::H264(encoder) => Ok(encoder
                .encode(&planes.frame(), index)
                .map_err(|error| TranscodeError::Encode(error.to_string()))?
                .into_iter()
                .map(Coded::from)
                .collect()),
            #[cfg(feature = "hevc")]
            Self::Hevc(encoder, sets) => {
                let (y, u, v) = (ten_bit(&planes.y), ten_bit(&planes.u), ten_bit(&planes.v));
                let packet = encoder
                    .encode(&craft_video::hevc::Frame {
                        y: &y,
                        u: &u,
                        v: &v,
                        y_stride: planes.y_stride,
                        uv_stride: planes.uv_stride,
                    })
                    .map_err(|error| TranscodeError::Encode(error.to_string()))?;
                let data = hevc_annex_b(&packet.data, packet.keyframe.then_some(sets.as_slice()))?;
                Ok(vec![Coded {
                    data,
                    pts: index,
                    dts: index,
                    keyframe: packet.keyframe,
                }])
            }
            Self::Hardware(state) => {
                let size = (
                    usize::try_from(options.width).unwrap_or(0),
                    usize::try_from(options.height).unwrap_or(0),
                );
                let picture = match (state.codec, packed) {
                    (HardwareCodec::H264, Some(nv12)) => std::borrow::Cow::Borrowed(nv12),
                    (HardwareCodec::H264, None) => std::borrow::Cow::Owned(nv12_of(planes, size)?),
                    (HardwareCodec::HevcMain10, Some(nv12)) => {
                        std::borrow::Cow::Owned(p010_of(nv12))
                    }
                    (HardwareCodec::HevcMain10, None) => {
                        std::borrow::Cow::Owned(p010_of(&nv12_of(planes, size)?))
                    }
                };
                let pts = index.saturating_mul(state.frame);
                let packets = state
                    .encoder
                    .encode(&picture, pts)
                    .map_err(TranscodeError::Encode)?;
                state.coded(packets)
            }
            Self::Mpeg2(encoder, pictures, gops) => {
                let (config, _) = mpeg2_config(options)?;
                let frame = mpeg2_frame(planes, config.format.coded_size(config.standard))?;
                let (start, look) = gops.starts(u64::try_from(index).unwrap_or_default(), &frame);
                let coded = encoder
                    .push_look(&frame, &look, start)
                    .map_err(|error| TranscodeError::Encode(error.to_string()))?;
                Ok(mpeg2_coded(coded, pictures))
            }
        }
    }

    /// The pictures still held back.
    fn flush(&mut self) -> Result<Vec<Coded>, TranscodeError> {
        match self {
            Self::H264(encoder) => Ok(encoder.flush().into_iter().map(Coded::from).collect()),
            // No pictures are held back.
            #[cfg(feature = "hevc")]
            Self::Hevc(..) => Ok(Vec::new()),
            Self::Hardware(state) => {
                let packets = state.encoder.finish().map_err(TranscodeError::Encode)?;
                state.coded(packets)
            }
            Self::Mpeg2(encoder, pictures, _) => {
                let coded = encoder
                    .flush()
                    .map_err(|error| TranscodeError::Encode(error.to_string()))?;
                Ok(mpeg2_coded(coded, pictures))
            }
        }
    }
}

/// MPEG-2 pictures in decoding order as coded units (frame numbers): shown at their place in display order, decoded
/// one frame before their place in decoding order (with B pictures a reference picture is decoded a frame before
/// the B pictures shown ahead of it; I and P pictures alone are decoded as shown). Their statistics go to `stats`
/// for a first pass of two.
fn mpeg2_coded(
    coded: Vec<disccraft_mpeg2venc::encoder::CodedPicture>,
    stats: &mut Vec<disccraft_mpeg2venc::encoder::PictureStats>,
) -> Vec<Coded> {
    coded
        .into_iter()
        .map(|picture| {
            let decoding = i64::try_from(stats.len()).unwrap_or(i64::MAX);
            stats.push(picture.stats);
            let pts = i64::try_from(picture.display).unwrap_or(i64::MAX);
            let dts = if crate::picture::B_FRAMES > 0 {
                decoding - 1
            } else {
                pts
            };
            Coded {
                data: picture.data,
                pts,
                dts,
                keyframe: picture.gop_start,
            }
        })
        .collect()
}

/// The HEVC encoder (M12.43) of a transcode, with its parameter sets as Annex B.
#[cfg(feature = "hevc")]
fn hevc_encoder(options: &HdOptions) -> Result<HdEncoder, TranscodeError> {
    let mut config = craft_video::hevc::EncoderConfig::new(
        options.width,
        options.height,
        options.fps_num,
        options.fps_den,
    );
    config.profile = craft_video::hevc::Profile::Main10;
    config.rate = craft_video::hevc::RateControl::Bitrate {
        kbps: options.target_kbps,
    };
    config.keyint = keyint(options);
    let encoder = craft_video::hevc::Encoder::new(config)
        .map_err(|error| TranscodeError::Encode(error.to_string()))?;
    let mut sets = Vec::new();
    for set in encoder.parameter_sets() {
        sets.extend_from_slice(&[0, 0, 0, 1]);
        sets.extend_from_slice(&set);
    }
    Ok(HdEncoder::Hevc(Box::new(encoder), sets))
}

/// Without the `hevc` feature (M12.45: HEVC is left out of the published programs until the patent check of
/// AGENTS.md rule 6) an HEVC transcode is refused.
#[cfg(not(feature = "hevc"))]
fn hevc_encoder(_options: &HdOptions) -> Result<HdEncoder, TranscodeError> {
    Err(TranscodeError::Encode(
        "HEVC is not in this build of DiscCraft".to_string(),
    ))
}

/// 8-bit samples as 10-bit ones (M12.43: the pictures are made at 8 bits; Main 10 carries them shifted up).
#[cfg(feature = "hevc")]
fn ten_bit(samples: &[u8]) -> Vec<u16> {
    samples
        .iter()
        .map(|sample| u16::from(*sample) << 2)
        .collect()
}

/// An HEVC access unit as Annex B (M12.43): an access unit delimiter (H.265 7.3.2.5, pic_type 2: any slice type),
/// `parameter_sets` (already Annex B) before an IDR picture, then each NAL unit of `coded` (each prefixed by a 4-byte
/// length, ISO/IEC 14496-15) after a start code.
#[cfg(feature = "hevc")]
fn hevc_annex_b(coded: &[u8], parameter_sets: Option<&[u8]>) -> Result<Vec<u8>, TranscodeError> {
    let broken = || TranscodeError::Encode("a malformed HEVC access unit".to_string());
    let mut out = Vec::with_capacity(coded.len().saturating_add(64));
    // nal_unit_type 35 (AUD), layer 0, temporal id 1; pic_type 2 and the RBSP stop bit.
    out.extend_from_slice(&[0, 0, 0, 1, 0x46, 0x01, 0x50]);
    if let Some(sets) = parameter_sets {
        out.extend_from_slice(sets);
    }
    let mut at = 0usize;
    while at < coded.len() {
        let length: [u8; 4] = coded
            .get(at..at.checked_add(4).ok_or_else(broken)?)
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(broken)?;
        let start = at.checked_add(4).ok_or_else(broken)?;
        let end = start
            .checked_add(usize::try_from(u32::from_be_bytes(length)).map_err(|_| broken())?)
            .ok_or_else(broken)?;
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(coded.get(start..end).ok_or_else(broken)?);
        at = end;
    }
    Ok(out)
}

/// An NV12 picture as P010 (M12.44): each 8-bit sample carried at 10 bits (shifted up by 2, as the CPU's HEVC
/// takes them), in the top 10 bits of a little-endian 16-bit word.
fn p010_of(nv12: &[u8]) -> Vec<u8> {
    nv12.iter().flat_map(|sample| [0, *sample]).collect()
}

/// The NAL units of an Annex B access unit (each without its start code).
fn annex_b_units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut at = 0usize;
    while let Some(window) = data.get(at..at.saturating_add(3)) {
        if window == [0, 0, 1] {
            starts.push(at.saturating_add(3));
            at = at.saturating_add(3);
        } else {
            at = at.saturating_add(1);
        }
    }
    starts
        .iter()
        .enumerate()
        .filter_map(|(place, start)| {
            let mut end = starts
                .get(place.saturating_add(1))
                .map_or(data.len(), |next| next.saturating_sub(3));
            // A four-byte start code leaves a zero byte before the next one.
            while end > *start && data.get(end.saturating_sub(1)) == Some(&0) {
                end = end.saturating_sub(1);
            }
            data.get(*start..end).filter(|unit| !unit.is_empty())
        })
        .collect()
}

/// A hardware encoder's HEVC access unit as the Blu-ray's (M12.44, as [`hevc_annex_b`]): an access unit delimiter
/// first, then on an IDR picture (`key`) the parameter sets (VPS, SPS, PPS: the picture's own, or else the last ones
/// `sets` keeps), then the rest of its NAL units in their order, each after a four-byte start code.
fn hevc_hardware_unit(
    data: &[u8],
    key: bool,
    sets: &mut Vec<u8>,
) -> Result<Vec<u8>, TranscodeError> {
    let units = annex_b_units(data);
    if units.is_empty() {
        return Err(TranscodeError::Encode(
            "an empty HEVC access unit from the hardware encoder".to_string(),
        ));
    }
    let kind = |unit: &[u8]| unit.first().map_or(0, |byte| (byte >> 1) & 0x3F);
    let mut own = Vec::new();
    for unit in units.iter().filter(|unit| (32..=34).contains(&kind(unit))) {
        own.extend_from_slice(&[0, 0, 0, 1]);
        own.extend_from_slice(unit);
    }
    if !own.is_empty() {
        sets.clone_from(&own);
    }
    if key && sets.is_empty() {
        return Err(TranscodeError::Encode(
            "an HEVC IDR picture without parameter sets from the hardware encoder".to_string(),
        ));
    }
    let mut out = Vec::with_capacity(data.len().saturating_add(sets.len()).saturating_add(8));
    // nal_unit_type 35 (AUD), layer 0, temporal id 1; pic_type 2 and the RBSP stop bit.
    out.extend_from_slice(&[0, 0, 0, 1, 0x46, 0x01, 0x50]);
    if key || !own.is_empty() {
        out.extend_from_slice(sets);
    }
    for unit in units.iter().filter(|unit| !(32..=35).contains(&kind(unit))) {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(unit);
    }
    Ok(out)
}

/// One access unit of the elementary stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessUnit {
    /// Byte offset of the access unit in the elementary stream.
    pub offset: u64,
    /// Byte length of the access unit.
    pub len: u32,
    /// Presentation time in 90 kHz units.
    pub pts: i64,
    /// Decode time in 90 kHz units.
    pub dts: i64,
    /// Whether the access unit starts with a keyframe.
    pub keyframe: bool,
}

/// Magic bytes for the access-unit index file.
const MAGIC: &[u8; 4] = b"DCH1";
/// Size of the index header in bytes.
const INDEX_HEADER_SIZE: usize = 8;
/// Size of one index entry in bytes.
const INDEX_ENTRY_SIZE: usize = 29;
/// Fixed-point shift used for bilinear sampling.
const FIXED_POINT_SHIFT: u32 = 16;
/// Fixed-point representation of one.
const FIXED_POINT_ONE: u64 = 1 << FIXED_POINT_SHIFT;
/// Fixed-point representation of one as u32.
const FIXED_POINT_ONE_U32: u32 = 1 << FIXED_POINT_SHIFT;
/// Maximum supported output dimension.
const MAX_DIMENSION: u32 = 4096;
/// Progress reporting interval in frames.
const PROGRESS_INTERVAL: u64 = 10;

/// Rectangle where source content is placed in the HD frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Geometry {
    /// Left coordinate.
    x: u32,
    /// Top coordinate.
    y: u32,
    /// Content width.
    width: u32,
    /// Content height.
    height: u32,
}

/// Owned YUV 4:2:0 planes for one frame.
struct YuvPlanes {
    /// Luma plane.
    y: Vec<u8>,
    /// Chroma blue plane.
    u: Vec<u8>,
    /// Chroma red plane.
    v: Vec<u8>,
    /// Luma stride.
    y_stride: usize,
    /// Chroma stride.
    uv_stride: usize,
}

impl YuvPlanes {
    /// Borrow the planes as an encoder frame.
    fn frame(&self) -> YuvFrame<'_> {
        YuvFrame {
            y: &self.y,
            u: &self.u,
            v: &self.v,
            y_stride: self.y_stride,
            uv_stride: self.uv_stride,
        }
    }
}

/// Writes elementary-stream packets and collects their index entries.
struct PacketWriter<'a, W: Write> {
    /// Underlying byte writer.
    writer: &'a mut W,
    /// Path used for I/O error reporting.
    path: &'a Path,
    /// Current stream offset.
    offset: u64,
    /// The frames of the stream before the first one written here.
    before: i64,
    /// Collected access-unit entries.
    units: Vec<AccessUnit>,
}

impl<'a, W: Write> PacketWriter<'a, W> {
    /// Create a packet writer.
    fn new(writer: &'a mut W, path: &'a Path) -> Self {
        Self {
            writer,
            path,
            offset: 0,
            before: 0,
            units: Vec::new(),
        }
    }

    /// Write one packet and append its index entry.
    fn write_packet(&mut self, packet: &Coded, options: &HdOptions) -> Result<(), TranscodeError> {
        let len = u32::try_from(packet.data.len())
            .map_err(|_| TranscodeError::Unsupported("packet too large".to_string()))?;
        self.writer
            .write_all(&packet.data)
            .map_err(|error| io_error(self.path, error))?;

        let start = self.offset;
        self.offset = start
            .checked_add(u64::from(len))
            .ok_or_else(|| TranscodeError::Unsupported("stream offset overflow".to_string()))?;

        let pts = frame_time_to_90k(packet.pts.saturating_add(self.before), options)?;
        let dts = frame_time_to_90k(packet.dts.saturating_add(self.before), options)?;
        self.units.push(AccessUnit {
            offset: start,
            len,
            pts,
            dts,
            keyframe: packet.keyframe,
        });
        Ok(())
    }

    /// M6.1050: writes `data`, the next pictures of the stream, whose access units are `units` in it.
    fn append(&mut self, data: &[u8], units: Vec<AccessUnit>) -> Result<(), TranscodeError> {
        self.writer
            .write_all(data)
            .map_err(|error| io_error(self.path, error))?;
        let start = self.offset;
        self.offset = u64::try_from(data.len())
            .ok()
            .and_then(|len| start.checked_add(len))
            .ok_or_else(|| TranscodeError::Unsupported("stream offset overflow".to_string()))?;
        self.units.extend(units.into_iter().map(|unit| AccessUnit {
            offset: unit.offset.saturating_add(start),
            ..unit
        }));
        Ok(())
    }

    /// Flush the underlying writer.
    fn flush(&mut self) -> Result<(), TranscodeError> {
        self.writer
            .flush()
            .map_err(|error| io_error(self.path, error))
    }

    /// Borrow collected index entries.
    fn units(&self) -> &[AccessUnit] {
        &self.units
    }
}

/// Encode the video of `input` to an Annex B H.264 stream and access-unit index.
pub fn transcode_h264(
    input: &Path,
    es_out: &Path,
    index_out: &Path,
    options: &HdOptions,
    progress: &mut dyn FnMut(f32),
) -> Result<u64, TranscodeError> {
    transcode_h264_range(
        input,
        (es_out, index_out),
        options,
        (Tick(0), None),
        None,
        progress,
    )
}

/// The part of a source of `total` length that `range` (a start and an end, `None` = the source's end) names:
/// where it starts and how long it is. A range outside the source is cut to it.
fn source_range(total: Tick, range: (Tick, Option<Tick>)) -> (Tick, Tick) {
    let total = total.0.max(0);
    let start = range.0.0.clamp(0, total);
    let end = range.1.map_or(total, |end| end.0.clamp(start, total));
    (Tick(start), Tick(end.saturating_sub(start)))
}

/// A part of an input to encode ([`transcode_h264_part`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HdPart {
    /// Where it starts and ends in the input's time (`None`: at the input's end).
    pub range: (Tick, Option<Tick>),
    /// M6.810: as how many pictures, from the start on, when not as many as its length makes (the last picture stays on
    /// screen when the input ends before them).
    pub pictures: Option<u64>,
    /// M6.877: it is a second or so between pictures that are there already. The processor encodes it, whatever encodes the
    /// others: the rate control of a graphics card takes longer than that to settle (the first pictures of so short a part
    /// took the bits of the others, 44 dB and then 29).
    pub between: bool,
}

/// [`transcode_h264`] of a part of the input: from `range.0` to `range.1` of its time (`None`: to its end). The
/// stream's times start at zero. M6.760: `scan_file`, where MPEG-2's one-pass VBR keeps its scan of the frames
/// (as a DVD's, [`crate::TranscodeOptions::scan_file`]): one there of as many frames is read instead of decoding the
/// source once more (an encode at only another bit rate).
pub fn transcode_h264_range(
    input: &Path,
    out: (&Path, &Path),
    options: &HdOptions,
    range: (Tick, Option<Tick>),
    scan_file: Option<&Path>,
    progress: &mut dyn FnMut(f32),
) -> Result<u64, TranscodeError> {
    let part = HdPart {
        range,
        ..HdPart::default()
    };
    transcode_h264_part(input, out, options, &part, scan_file, progress)
}

/// [`transcode_h264_range`] of the part `part` of the input.
pub fn transcode_h264_part(
    input: &Path,
    out: (&Path, &Path),
    options: &HdOptions,
    part: &HdPart,
    scan_file: Option<&Path>,
    progress: &mut dyn FnMut(f32),
) -> Result<u64, TranscodeError> {
    validate_options(options)?;
    let source = Source::open(input)?
        .on_a_disc_of((options.fps_num, options.fps_den))
        .with_same_times();
    let (start, length) = source_range(source.info().duration, part.range);
    let frames = match part.pictures {
        Some(pictures) => pictures.max(1),
        None => frame_count(length, options)?,
    };
    transcode_part(
        &source,
        out,
        options,
        (start, frames, !part.between),
        scan_file,
        progress,
    )
}

/// The `frames` pictures of `source` from `range_start` on, encoded ([`transcode_h264_range`]), by the registered hardware
/// encoder if there is one and `hardware` says so.
fn transcode_part(
    source: &Source,
    (es_out, index_out): (&Path, &Path),
    options: &HdOptions,
    (range_start, frames, hardware): (Tick, u64, bool),
    scan_file: Option<&Path>,
    progress: &mut dyn FnMut(f32),
) -> Result<u64, TranscodeError> {
    let fields = fields_from(source, options);
    let kept = fields.map(FieldsFrom::top_first);

    // M12.40: the registered hardware encoder first, for the streams it makes (H.264 in one pass; HEVC, M12.44, is
    // always one); a failure (but a stop) encodes the video again on the CPU. M12.47: a two-pass H.264 on the
    // hardware is its one pass, then (when the size came out off the target) once more at a corrected average
    // ([`second_pass_mean`]).
    let hardware_two_pass = hardware
        && options.mode == crate::RateMode::Vbr2Pass
        && options.codec == HdCodec::H264
        && frames > 1;
    // M12.55: on the graphics card first, for the sources it takes; one that it cannot make (but for a stop) goes on.
    // M12.60: an interlaced source whose fields stay apart too ([`gpu_pass`] takes it at its own height); M12.69: any
    // other interlaced source, made the moments of its fields.
    if hardware && (options.mode != crate::RateMode::Vbr2Pass || hardware_two_pass) {
        let first_span = if hardware_two_pass { 0.5 } else { 1.0 };
        match gpu_pass(
            (source, range_start, frames),
            options,
            None,
            (es_out, index_out),
            &mut |fraction| progress(fraction * first_span),
        ) {
            Ok(Some(written)) => {
                if hardware_two_pass {
                    second_gpu_pass(
                        (source, range_start, frames),
                        options,
                        written,
                        (es_out, index_out),
                        &mut |fraction| progress(0.5 + fraction * 0.5),
                    )?;
                }
                progress(1.0);
                return Ok(frames);
            }
            Ok(None) => {}
            Err(error) if crate::stop_requested() => return Err(error),
            Err(_) => {}
        }
    }
    if hardware
        && (options.mode != crate::RateMode::Vbr2Pass
            || options.codec == HdCodec::Hevc
            || hardware_two_pass)
        && let Some(mut encoder) = HdEncoder::hardware(options, &HdPass::Single, kept)
    {
        let first_span = if hardware_two_pass { 0.5 } else { 1.0 };
        let made = hardware_pass(
            (source, range_start, frames),
            (options, fields),
            &mut encoder,
            (es_out, index_out),
            &mut |fraction| progress(fraction * first_span),
        );
        match made {
            Ok(written) => {
                if hardware_two_pass {
                    second_hardware_pass(
                        (source, range_start, frames),
                        (options, fields),
                        written,
                        (es_out, index_out),
                        &mut |fraction| progress(0.5 + fraction * 0.5),
                    )?;
                }
                progress(1.0);
                return Ok(frames);
            }
            Err(error) if crate::stop_requested() => return Err(error),
            Err(_) => {}
        }
    }

    // M6.1050: the processor's H.264 in stretches, several at a time, unless it is as short as one.
    let stretches = stretches::of(frames, options);
    if !stretches.is_empty() {
        let video = stretches::Video {
            source,
            start: range_start,
            options,
            fields,
        };
        let file = File::create(es_out).map_err(|error| io_error(es_out, error))?;
        let mut writer = BufWriter::new(file);
        let mut packets = PacketWriter::new(&mut writer, es_out);
        video.encode(&stretches, &mut packets, progress)?;
        packets.flush()?;
        let mut units = packets.units;
        drop(writer);
        keep_to_the_buffer(
            (source, range_start, frames),
            (options, fields),
            es_out,
            &mut units,
        )?;
        write_h264_index(index_out, &units)?;
        progress(1.0);
        return Ok(frames);
    }

    // VBR 2 pass (M6.328): the video is gone through once to measure it, writing nothing, then encoded by what
    // was measured; the progress runs once over both passes. HEVC is encoded in one (M12.43).
    let two_pass =
        options.mode == crate::RateMode::Vbr2Pass && frames > 1 && options.codec != HdCodec::Hevc;
    let pass = if two_pass {
        let mut first = HdEncoder::with_pass(options, HdPass::First, kept)?;
        let mut nowhere = std::io::sink();
        let mut discarded = PacketWriter::new(&mut nowhere, es_out);
        encode_range(
            (source, range_start, frames),
            (options, fields),
            &mut first,
            &mut discarded,
            &mut |fraction| progress(fraction * 0.5),
        )?;
        let stats = first
            .stats()
            .ok_or_else(|| TranscodeError::Encode("the first pass measured nothing".to_string()))?;
        HdPass::Second(stats)
    } else {
        HdPass::Single
    };
    // M6.741: MPEG-2's one-pass VBR sees what every frame costs before it codes them (a target at the peak is a
    // constant rate); M6.751: H.264's too.
    let scanned = !two_pass
        && options.mode == crate::RateMode::Vbr
        && frames > 1
        && match options.codec {
            HdCodec::Mpeg2 => {
                mpeg2_config(options).is_ok_and(|(config, _)| config.bitrate < config.max_bitrate)
            }
            HdCodec::H264 => options.target_kbps < options.max_kbps,
            HdCodec::Hevc => false,
        };
    // M6.760: MPEG-2's scan kept from an encode at another bit rate is read instead (H.264's is measured each time).
    let kept_scan = (scanned && options.codec == HdCodec::Mpeg2)
        .then(|| crate::picture::kept_scan(scan_file, frames))
        .flatten()
        .map(|scan| HdScan::kept(options, scan))
        .transpose()?;
    let measured = scanned && kept_scan.is_none();
    let scan = if measured {
        let scan = scan_range(
            (source, range_start, frames),
            (options, fields),
            &mut |fraction| progress(fraction * crate::picture::SCAN_SHARE),
        )?;
        if let (Some(path), HdScan::Mpeg2(mpeg2, ..)) = (scan_file, &scan) {
            crate::picture::keep_scan(path, mpeg2);
        }
        Some(scan)
    } else {
        kept_scan
    };
    let (from, span) = if two_pass {
        (0.5, 0.5)
    } else if measured {
        (crate::picture::SCAN_SHARE, 1.0 - crate::picture::SCAN_SHARE)
    } else {
        (0.0, 1.0)
    };

    let file = File::create(es_out).map_err(|error| io_error(es_out, error))?;
    let mut writer = BufWriter::new(file);
    let mut encoder = HdEncoder::with_pass(options, pass, kept)?;
    encoder.set_frame_count(frames);
    if let Some(scan) = scan {
        encoder.set_scan(scan)?;
    }
    let mut packets = PacketWriter::new(&mut writer, es_out);
    encode_range(
        (source, range_start, frames),
        (options, fields),
        &mut encoder,
        &mut packets,
        &mut |fraction| progress(from + fraction * span),
    )?;
    packets.flush()?;
    let mut units = packets.units;
    drop(writer);
    keep_to_the_buffer(
        (source, range_start, frames),
        (options, fields),
        es_out,
        &mut units,
    )?;
    write_h264_index(index_out, &units)?;
    progress(1.0);
    Ok(frames)
}

/// M6.1027: whether a Blu-ray player's buffer holds the H.264 access units `units`, encoded with `options`, at their maximum
/// bit rate: the ones that come late otherwise are encoded again ([`keep_h264_to_the_buffer`]).
#[must_use]
pub fn fits_the_buffer(units: &[AccessUnit], options: &HdOptions) -> bool {
    options.codec != HdCodec::H264 || player_buffer::fits(units, buffer_of(options))
}

/// M6.1030: pictures of a title that a player's buffer does not hold in time ([`late_groups`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LateGroups {
    /// The last access unit the buffer was full for.
    pub since: usize,
    /// The one that is not all there when it is decoded.
    pub unit: usize,
    /// The groups of pictures that have to get smaller for it to be, as the units they are.
    pub groups: Range<usize>,
}

/// M6.1030: the first of a title's access units `units`, from the one `from` on, that a player's buffer does not hold at the
/// maximum bit rate of `options`. (Each of a title's clips does by itself, as its encoder kept to the buffer: but one starts
/// as if it were full, and the clip before it may have left it empty.)
#[must_use]
pub fn late_groups(units: &[AccessUnit], options: &HdOptions, from: usize) -> Option<LateGroups> {
    player_buffer::late_groups(units, title_buffer(options)?, from)
}

/// M6.1030: how much of their size (1: all of it) the access units `range` of `units` may have for a player's buffer to hold
/// them in time, and for those behind them to be in time too.
#[must_use]
pub fn share_in_time(units: &[AccessUnit], options: &HdOptions, range: &Range<usize>) -> f64 {
    title_buffer(options).map_or(1.0, |buffer| {
        player_buffer::share_in_time(units, buffer, range)
    })
}

/// The buffer of a player for video encoded with `options`.
fn title_buffer(options: &HdOptions) -> Option<player_buffer::Buffer> {
    match options.codec {
        HdCodec::H264 => Some(buffer_of(options)),
        HdCodec::Mpeg2 => {
            let (config, _) = mpeg2_config(options).ok()?;
            let bits = config.format.vbv_bits();
            Some(player_buffer::Buffer::of_mpeg2(bits, most_kbps(options)))
        }
        HdCodec::Hevc => None,
    }
}

/// The most kilobits that come a second of video encoded with `options`.
fn most_kbps(options: &HdOptions) -> u32 {
    if options.mode == crate::RateMode::Cbr {
        options.target_kbps
    } else {
        options.max_kbps.max(options.target_kbps)
    }
}

/// The buffer of a player for H.264 encoded with `options`.
fn buffer_of(options: &HdOptions) -> player_buffer::Buffer {
    let field = options
        .interlaced
        .then(|| i64::from(options.fps_den) * 45_000 / i64::from(options.fps_num.max(1)));
    player_buffer::Buffer::new(most_kbps(options), field)
}

/// M6.1028: what [`transcode_h264_part`] does to its own encodes since M6.1027, to one in the files `out` from before:
/// encodes the pictures again that a player's buffer does not hold. `options` and `part` are those it was made with. Whether
/// there were any. The files say the same thing as each other after an error, too. Nothing is done to a stream of another
/// encoder than the processor's.
///
/// # Errors
///
/// When the input or the files cannot be read, or the files cannot be written.
pub fn keep_h264_to_the_buffer(
    input: &Path,
    (es, index): (&Path, &Path),
    options: &HdOptions,
    part: &HdPart,
) -> Result<bool, TranscodeError> {
    validate_options(options)?;
    let mut units = read_h264_index(index)?;
    if fits_the_buffer(&units, options) {
        return Ok(false);
    }
    let source = Source::open(input)?
        .on_a_disc_of((options.fps_num, options.fps_den))
        .with_same_times();
    let (start, _) = source_range(source.info().duration, part.range);
    let frames = u64::try_from(units.len()).unwrap_or(u64::MAX);
    let fields = fields_from(&source, options);
    let before = units.clone();
    let kept = keep_to_the_buffer((&source, start, frames), (options, fields), es, &mut units);
    if units != before {
        write_h264_index(index, &units)?;
    }
    kept
}

/// Encodes the pictures again that a player's buffer does not hold of the H.264 stream of `units` in `es`, made of `frames`
/// pictures of `source` from `range_start` on ([`player_buffer`]), when the processor's encoder made it. Whether there were
/// any; `units` says what is in the file, after an error too.
fn keep_to_the_buffer(
    (source, range_start, frames): (&Source, Tick, u64),
    (options, fields): (&HdOptions, Option<FieldsFrom>),
    es: &Path,
    units: &mut Vec<AccessUnit>,
) -> Result<bool, TranscodeError> {
    use std::io::{Read, Seek, SeekFrom};
    if fits_the_buffer(units, options) || u64::try_from(units.len()) != Ok(frames) {
        return Ok(false);
    }
    let wrong = |error: std::io::Error| io_error(es, error);
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(es)
        .map_err(wrong)?;
    let kept = fields.map(FieldsFrom::top_first);
    let set = {
        let mut first = vec![0; units.first().map_or(0, |unit| unit.len as usize)];
        file.read_exact(&mut first).map_err(wrong)?;
        crate::h264_hrd::parameter_set(&first)
    };
    if set.is_none() || set != Some(HdEncoder::parameter_set(options, kept)?) {
        return Ok(false);
    }
    player_buffer::keep(
        units,
        buffer_of(options),
        &mut |pictures, quantiser| {
            let first = u64::try_from(pictures.start).unwrap_or(u64::MAX);
            let start = range_start.0.saturating_add(frame_tick(first, options)?.0);
            let count = u64::try_from(pictures.len()).unwrap_or(u64::MAX);
            let mut encoder = HdEncoder::at_quantiser(options, quantiser, kept)?;
            let mut data = Vec::new();
            let mut packets = PacketWriter::new(&mut data, es);
            packets.before = i64::try_from(first).unwrap_or(i64::MAX);
            encode_range(
                (source, Tick(start), count),
                (options, fields),
                &mut encoder,
                &mut packets,
                &mut |_| {},
            )?;
            let units = packets.units;
            Ok(Some(player_buffer::Made { data, units }))
        },
        &mut |place, data| {
            let rest = place.end.saturating_sub(place.start);
            let rest = rest.saturating_sub(u64::try_from(data.len()).unwrap_or(u64::MAX));
            file.seek(SeekFrom::Start(place.start))
                .and_then(|_| file.write_all(data))
                .and_then(|()| std::io::copy(&mut std::io::repeat(0).take(rest), &mut file))
                .map_err(wrong)?;
            Ok(())
        },
    )
}

/// One pass of the hardware encoder `encoder` over the video into `es_out` and its index: the bytes of the stream.
fn hardware_pass(
    (source, range_start, frames): (&Source, Tick, u64),
    (options, fields): (&HdOptions, Option<FieldsFrom>),
    encoder: &mut HdEncoder,
    (es_out, index_out): (&Path, &Path),
    progress: &mut dyn FnMut(f32),
) -> Result<u64, TranscodeError> {
    let file = File::create(es_out).map_err(|error| io_error(es_out, error))?;
    let mut writer = BufWriter::new(file);
    let mut packets = PacketWriter::new(&mut writer, es_out);
    encode_range(
        (source, range_start, frames),
        (options, fields),
        encoder,
        &mut packets,
        progress,
    )?;
    packets.flush()?;
    write_h264_index(index_out, packets.units())?;
    Ok(packets.units().iter().map(|unit| u64::from(unit.len)).sum())
}

/// M12.47: the second hardware pass of a two-pass H.264 ([`second_pass_mean`]), when the first's `written` bytes came
/// out off the target: written beside the first and put in its place when it is done; a second pass that fails
/// (but for a stop) leaves the first, a whole stream a little off its size.
fn second_hardware_pass(
    (source, range_start, frames): (&Source, Tick, u64),
    (options, fields): (&HdOptions, Option<FieldsFrom>),
    written: u64,
    (es_out, index_out): (&Path, &Path),
    progress: &mut dyn FnMut(f32),
) -> Result<(), TranscodeError> {
    let target =
        u128::from(frames) * u128::from(options.target_kbps) * 1000 * u128::from(options.fps_den)
            / u128::from(options.fps_num.max(1))
            / 8;
    let kept = fields.map(FieldsFrom::top_first);
    let first = hardware_config(options, HardwareCodec::H264, kept);
    let Some(mean) = second_pass_mean(
        first.bitrate,
        first.max_bitrate,
        u64::try_from(target).unwrap_or(u64::MAX),
        written,
    ) else {
        return Ok(());
    };
    let Some(mut encoder) = HdEncoder::hardware_at_mean(options, mean, kept) else {
        return Ok(());
    };
    let with = |path: &Path, ending: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(ending);
        std::path::PathBuf::from(name)
    };
    let (es_second, index_second) = (with(es_out, ".second"), with(index_out, ".second"));
    if let Err(error) = hardware_pass(
        (source, range_start, frames),
        (options, fields),
        &mut encoder,
        (&es_second, &index_second),
        progress,
    ) {
        let _ = fs::remove_file(&es_second);
        let _ = fs::remove_file(&index_second);
        return if crate::stop_requested() {
            Err(error)
        } else {
            Ok(())
        };
    }
    // The index first: if it cannot be put in place, the first pass is still whole; once it is, the stream must
    // follow (an error otherwise, rather than an index of one pass beside the stream of the other).
    if fs::rename(&index_second, index_out).is_err() {
        let _ = fs::remove_file(&es_second);
        let _ = fs::remove_file(&index_second);
        return Ok(());
    }
    fs::rename(&es_second, es_out).map_err(|error| io_error(es_out, error))
}

/// The average bit rate of a pass on the graphics card: the target (NVIDIA's encoder keeps to it, M12.54), or the
/// second pass's `mean`.
fn gpu_config(options: &HdOptions, mean: Option<u32>, kept: Option<bool>) -> HardwareConfig {
    let mut config = hardware_config(options, HardwareCodec::H264, kept);
    if options.mode != crate::RateMode::Cbr {
        config.bitrate = mean.unwrap_or_else(|| options.target_kbps.saturating_mul(1000));
    }
    config
}

/// `ticks` as 100 ns units.
fn ticks_to_100ns(ticks: Tick) -> i64 {
    i64::try_from(i128::from(ticks.0) * 10_000_000 / i128::from(TICKS_PER_SECOND))
        .unwrap_or(i64::MAX)
}

/// How much earlier than its time a picture counts as shown (100 ns): a millisecond, for times rounded in the file
/// (Matroska's are milliseconds).
const GPU_TIME_SLACK: i64 = 10_000;

/// M12.56: where a picture of `geometry` goes in a frame of `width` x `height` on the graphics card: its rectangle with
/// each edge on an even pixel (the chroma's), within the frame.
fn gpu_area(geometry: Geometry, width: u32, height: u32) -> [u32; 4] {
    let even = |value: u32| value & !1;
    let (x, y) = (even(geometry.x), even(geometry.y));
    let right = even(geometry.x.saturating_add(geometry.width).saturating_add(1)).min(even(width));
    let bottom =
        even(geometry.y.saturating_add(geometry.height).saturating_add(1)).min(even(height));
    [
        x,
        y,
        right.saturating_sub(x).max(2),
        bottom.saturating_sub(y).max(2),
    ]
}

/// M12.56: the stream's frames a picture is coded as, on the graphics card: as on the CPU's path, each frame shows
/// the source's picture at its time (the last one shown by then, [`GPU_TIME_SLACK`] early), so a picture is each frame
/// from its own time to the next picture's (none, one or several, at another frame rate), the first picture also the
/// frames before it and the last one every frame left. M6.785: with [`GpuSource::pairs`] the same of the stream's fields,
/// two a frame ([`GpuFrames::shows`]).
struct GpuFrames {
    /// The stream's first frame's time in the source (100 ns).
    start: i64,
    frames: u64,
    /// The frame rate, a frame being `den / num` seconds.
    rate: (u32, u32),
    /// A frame in whole 100 ns units: frame `n` is coded at `n` of them (the packets' times are divided by it again).
    frame: i64,
    /// How many of the [`GpuFrames::frames`] a coded one is made of: 1, or 2 when they are its fields.
    shows: u64,
    /// The frames given a picture so far.
    produced: u64,
}

impl GpuFrames {
    /// Frame `index`'s time in the source (100 ns).
    fn time(&self, index: u64) -> i64 {
        let offset = i128::from(index) * i128::from(self.rate.1) * 10_000_000
            / i128::from(self.rate.0.max(1));
        i64::try_from(i128::from(self.start) + offset).unwrap_or(i64::MAX)
    }

    /// The frames (their times in the stream, in [`GpuFrames::frame`]s) a picture is coded as, the next one shown at
    /// `next`.
    fn times(&mut self, next: Option<i64>) -> Vec<i64> {
        let mut times = Vec::new();
        while self.produced < self.frames
            && next
                .is_none_or(|next| self.time(self.produced).saturating_add(GPU_TIME_SLACK) < next)
        {
            times.push(
                i64::try_from(self.produced / self.shows.max(1))
                    .unwrap_or(i64::MAX)
                    .saturating_mul(self.frame),
            );
            self.produced += 1;
        }
        times
    }
}

/// M12.55: `frames` pictures of `source` from `range_start` made on the graphics card ([`set_gpu_transcoder`]) into
/// `es_out` and its index, when the source goes there: H.264 or HEVC in an MP4 / QuickTime or Matroska file or (M12.59) a transport stream
/// ([`crate::coded_video`]; M12.57: turned as its file says, by the card), progressive, its first picture BT.709 at
/// 16–235 (M12.58: or in colours the processor's path renders through RGB, converted by a table of that conversion).
/// M12.56: scaled into its place in the frame (M12.70: by the processor's path's filters, [`GpuScale`]), the rest
/// black, as [`target_geometry`] fits it; each frame the source's picture shown at its time ([`GpuFrames`]:
/// another frame rate, but for mixed pictures, `frame_blend`); an interlaced format's frames coded as their two fields
/// (top first, as the CPU's path codes a progressive source). M12.60: an interlaced source whose fields stay apart, at
/// its own lines; M12.69: at others, or into a stream that does not keep its fields apart (a progressive one, another
/// rate), its frames made the moments of their fields there as the processor's path makes them ([`gpu_fields`]). Gives
/// the bytes written; `Ok(None)`: not a source for it. An error (the decoder or the encoder failing) leaves the video
/// to the other paths.
fn gpu_pass(
    (source, range_start, frames): (&Source, Tick, u64),
    options: &HdOptions,
    mean: Option<u32>,
    (es_out, index_out): (&Path, &Path),
    progress: &mut dyn FnMut(f32),
) -> Result<Option<u64>, TranscodeError> {
    let Some(factory) = gpu_transcoder() else {
        return Ok(None);
    };
    if options.codec != HdCodec::H264 || frames == 0 {
        return Ok(None);
    }
    let Some(rate) = source.info().video.as_ref().map(|video| video.frame_rate) else {
        return Ok(None);
    };
    let same_rate = rate.den != 0
        && i128::from(rate.num) * i128::from(options.fps_den)
            == i128::from(options.fps_num) * i128::from(rate.den);
    // Pictures mixed between two of the source's (Encore's frame blending) are made on the CPU.
    if !same_rate && options.rendering.frame_blend {
        return Ok(None);
    }
    // The first picture says the colours and the shape. M12.58: colours the processor's path renders through RGB
    // (HDR, BT.2020) go by a table of that conversion; those it converts in the planes stay there.
    let first = source.video_frame(range_start)?;
    let colours = match colour_map(first.color) {
        Some(None) => None,
        Some(Some(_)) => return Ok(None),
        None => {
            let bits = match &first.data {
                PixelData::Yuv8 {
                    chroma: Chroma::C420,
                    alpha: None,
                    ..
                } => 8,
                PixelData::Yuv16 {
                    chroma: Chroma::C420,
                    alpha: None,
                    bits,
                    ..
                } => *bits,
                _ => return Ok(None),
            };
            let Some(table) = crate::colour_table::colour_table(first.color, bits) else {
                return Ok(None);
            };
            Some(GpuColours {
                bits,
                points: crate::colour_table::TABLE_POINTS,
                table,
            })
        }
    };
    let Some(geometry) = target_geometry(
        first.width,
        first.height,
        first.par,
        options.width,
        (options.height, options.wide),
    ) else {
        return Ok(None);
    };
    let Some(mut coded) = crate::coded_video::CodedVideo::open(source.path()) else {
        return Ok(None);
    };
    // M12.60: an interlaced source whose fields stay apart goes as it is high (scaled across only), upright. M12.69:
    // at another height its fields are woven from their moments; one whose fields do not stay apart is made one moment
    // a picture, both as the processor's path does (M6.655, M6.662).
    let from = fields_from(source, options);
    let kept = from.map(FieldsFrom::top_first);
    // M6.785: a progressive source, two of whose frames are woven into each coded; M6.956: or two moments of an
    // interlaced one of another rate.
    let pairs = matches!(from, Some(FieldsFrom::Frames | FieldsFrom::Moments));
    let area = gpu_area(geometry, options.width, options.height);
    let Some((fields, order)) = gpu_fields(
        (
            from.is_some() && !pairs,
            crate::deinterlace::field_order(source),
        ),
        (
            area[1] == 0 && area[3] == options.height && first.height == options.height,
            coded.turn == [1, 0, 0, 1],
            colours.is_some(),
        ),
    ) else {
        return Ok(None);
    };
    let moments = match (order, half_frame(rate)) {
        (Some(top_first), Some(half)) => Some(GpuMoments {
            top_first,
            half,
            from: ticks_to_100ns(range_start),
        }),
        (Some(_), None) => return Ok(None),
        (None, _) => None,
    };
    let shown = (first.width, first.height);
    let Some(scale) = gpu_scale(
        shown,
        (area[2], area[3]),
        (fields || pairs, moments.is_some()),
    ) else {
        return Ok(None);
    };
    let place = GpuSource {
        codec: match coded.codec {
            crate::coded_video::CodedCodec::H264 => GpuSourceCodec::H264,
            crate::coded_video::CodedCodec::Hevc => GpuSourceCodec::Hevc,
        },
        shown,
        area,
        turn: coded.turn,
        colours,
        fields,
        pairs,
        moments,
        scale,
    };
    let Ok(mut gpu) = factory(&place, &gpu_config(options, mean, kept)) else {
        return Ok(None);
    };
    let frame =
        (i64::from(options.fps_den) * 10_000_000 / i64::from(options.fps_num.max(1))).max(1);
    let start = ticks_to_100ns(range_start);
    let shows = if pairs { 2 } else { 1 };
    let mut planned = GpuFrames {
        start,
        frames: frames.saturating_mul(shows.into()),
        rate: (options.fps_num.saturating_mul(shows), options.fps_den),
        frame,
        shows: shows.into(),
        produced: 0,
    };
    let end = planned.time(planned.frames);
    let mut times = |_: i64, next: Option<i64>| planned.times(next);
    let file = File::create(es_out).map_err(|error| io_error(es_out, error))?;
    let mut writer = BufWriter::new(file);
    let mut packets = PacketWriter::new(&mut writer, es_out);
    let failed = |error: String| TranscodeError::Encode(format!("GPU transcode: {error}"));
    // The frames coded so far: one access unit each (no B pictures; a frame's two fields come in one).
    let written = |packets: &PacketWriter<'_, BufWriter<File>>| {
        u64::try_from(packets.units().len()).unwrap_or(u64::MAX)
    };
    let write = |made: Vec<HardwarePacket>,
                 packets: &mut PacketWriter<'_, BufWriter<File>>|
     -> Result<(), TranscodeError> {
        for packet in made {
            let pts = packet.pts.saturating_add(frame / 2) / frame;
            packets.write_packet(
                &Coded {
                    data: packet.data,
                    pts,
                    dts: pts,
                    keyframe: packet.key,
                },
                options,
            )?;
        }
        Ok(())
    };
    // Past the last frame's time, with a second for the pictures decoded ahead of their showing.
    let stop = end.saturating_add(10_000_000);
    while written(&packets) < frames {
        let Some((unit, time)) = coded.next().map_err(failed)? else {
            break;
        };
        if time > stop {
            break;
        }
        // M6.813: as the processor's path takes it.
        let time = source.own_time(time);
        let made = gpu.push(&unit, time, &mut times).map_err(failed)?;
        write(made, &mut packets)?;
        report_progress(progress, written(&packets), frames);
        crate::check_stop()?;
    }
    let made = gpu.finish(&mut times).map_err(failed)?;
    write(made, &mut packets)?;
    if written(&packets) != frames {
        return Err(failed(format!(
            "{} of {frames} pictures",
            written(&packets)
        )));
    }
    packets.flush()?;
    write_h264_index(index_out, packets.units())?;
    Ok(Some(
        packets.units().iter().map(|unit| u64::from(unit.len)).sum(),
    ))
}

/// M12.55: [`second_hardware_pass`] on the graphics card: once more at a corrected average when the first pass's
/// `written` bytes came out off the target, put in its place when it is done.
fn second_gpu_pass(
    (source, range_start, frames): (&Source, Tick, u64),
    options: &HdOptions,
    written: u64,
    (es_out, index_out): (&Path, &Path),
    progress: &mut dyn FnMut(f32),
) -> Result<(), TranscodeError> {
    let target =
        u128::from(frames) * u128::from(options.target_kbps) * 1000 * u128::from(options.fps_den)
            / u128::from(options.fps_num.max(1))
            / 8;
    let first = gpu_config(options, None, None);
    let Some(mean) = second_pass_mean(
        first.bitrate,
        first.max_bitrate,
        u64::try_from(target).unwrap_or(u64::MAX),
        written,
    ) else {
        return Ok(());
    };
    let with = |path: &Path, ending: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(ending);
        std::path::PathBuf::from(name)
    };
    let (es_second, index_second) = (with(es_out, ".second"), with(index_out, ".second"));
    let made = gpu_pass(
        (source, range_start, frames),
        options,
        Some(mean),
        (&es_second, &index_second),
        progress,
    );
    if !matches!(made, Ok(Some(_))) {
        let _ = fs::remove_file(&es_second);
        let _ = fs::remove_file(&index_second);
        return match made {
            Err(error) if crate::stop_requested() => Err(error),
            _ => Ok(()),
        };
    }
    if fs::rename(&index_second, index_out).is_err() {
        let _ = fs::remove_file(&es_second);
        let _ = fs::remove_file(&index_second);
        return Ok(());
    }
    fs::rename(&es_second, es_out).map_err(|error| io_error(es_out, error))
}

/// M12.69: how an interlaced source's pictures go on the graphics card ([`gpu_pass`]), from whether its fields stay
/// apart in the stream (`kept`, [`fields_from`]) and its field order (`order`: the top field first or not, none for a
/// progressive source); whether its pictures fill the frame's lines as they are (`same_lines`: as high as the frame
/// and placed at its top), are `upright` and have their colours `converted` by a table (M12.58). Gives whether the
/// frames keep their fields ([`GpuSource::fields`]) and, where the fields' moments are made ([`GpuSource::moments`]),
/// the field order: a progressive source as it is; fields that stay apart at their own lines woven as decoded
/// (M12.60), at others woven from their two moments ([`moment_planes`]); fields that do not stay apart one moment a
/// picture ([`crate::deinterlace::Woven`]). `None`: not on the card (fields turned, or made their moments in colours a
/// table converts).
fn gpu_fields(
    (kept, order): (bool, Option<bool>),
    (same_lines, upright, converted): (bool, bool, bool),
) -> Option<(bool, Option<bool>)> {
    match (kept, order) {
        (false, None) => Some((false, None)),
        _ if !upright => None,
        (true, _) if same_lines => Some((true, None)),
        (_, Some(top_first)) if !converted => Some((kept, Some(top_first))),
        _ => None,
    }
}

/// M12.70: how pictures `shown` large go into a place of `placed`'s size on the graphics card ([`GpuSource::scale`]): as
/// they are when they have its size (none), else scaled as the processor's path scales them, and so are the `moments` of
/// fields that stay apart (`fields`) at any size, their lines being woven. A picture of an odd size, which that path
/// renders through RGB, is left to the decoder's scaler (none too), but not a field's moment: `None`, not on the card.
fn gpu_scale(
    shown: (u32, u32),
    placed: (u32, u32),
    (fields, moments): (bool, bool),
) -> Option<Option<GpuScale>> {
    if shown == placed && !(fields && moments) {
        return Some(None);
    }
    let scale = GpuScale::new(shown, placed, fields);
    (scale.is_some() || !moments).then_some(scale)
}

/// M12.69: half a frame of `rate` in 100 ns (rounded down; none for a rate of no frames).
fn half_frame(rate: filmcraft_time::FrameRate) -> Option<i64> {
    let half = i128::from(rate.den) * 10_000_000 / (2 * i128::from(rate.num)).max(1);
    (rate.num > 0 && rate.den > 0)
        .then(|| i64::try_from(half).ok())
        .flatten()
}

impl HdOptions {
    /// Whether the stream's frames are two fields, shown one after the other: MPEG-2 at 29.97 or 25 frames a second, or
    /// H.264 coded as interlaced frames.
    #[must_use]
    pub fn has_fields(&self) -> bool {
        match self.codec {
            HdCodec::Mpeg2 => matches!(mpeg2_config(self), Ok((_, None))),
            HdCodec::H264 => self.interlaced,
            HdCodec::Hevc => false,
        }
    }
}

/// Whether the two fields of an HD stream's frames are two moments, and where they come from ([`FieldsFrom`]): the output
/// is interlaced (MPEG-2 at 29.97 or 25 frames a second, or H.264 coded as interlaced frames) and the source is
/// interlaced at the output's frame rate (M12.37, as a DVD's since M12.26; M12.42: one whose bottom field comes first,
/// DV's and some camcorders', too, the stream then marked so: each field is scaled from the lines of its own parity,
/// whichever comes first) or of another rate (progressive with about twice as many frames: M6.785; film and others whose
/// pictures fill no whole number of frames: M6.955; interlaced: M6.956); `None`: the frames are scaled whole.
pub(crate) fn fields_from(source: &Source, options: &HdOptions) -> Option<FieldsFrom> {
    options
        .has_fields()
        .then(|| FieldsFrom::of(source, (options.fps_num, options.fps_den)))
        .flatten()
}

/// One pass over `frames` pictures of `source` from `range_start`: each decoded, scaled and converted on a thread of
/// its own, a few ahead of `encoder`, whose packets go to `packets` (the encoder flushed at the end). `fields`: where the
/// two fields of a frame come from when they are two moments ([`fields_from`]).
fn encode_range<W: Write>(
    (source, range_start, frames): (&Source, Tick, u64),
    (options, fields): (&HdOptions, Option<FieldsFrom>),
    encoder: &mut HdEncoder,
    packets: &mut PacketWriter<'_, W>,
    progress: &mut dyn FnMut(f32),
) -> Result<(), TranscodeError> {
    // M6.575: the hardware encoder's NV12 is packed on the decoding thread too.
    let packing = encoder.packing(options);
    each_planes(
        (source, range_start, frames),
        (options, fields),
        packing,
        &mut |frame_index, planes, packed| {
            encode_planes(
                encoder,
                (planes, packed.as_deref()),
                frame_index,
                options,
                packets,
            )?;
            report_progress(progress, frame_index, frames);
            crate::check_stop()
        },
    )?;
    finish_encoder(encoder, options, packets)
}

/// M6.741: a one-pass VBR's scan ([`HdScan`]: MPEG-2's, M6.751 H.264's): the pictures [`encode_range`] will code,
/// made the same way, measured on small copies before the encoder codes them.
fn scan_range(
    (source, range_start, frames): (&Source, Tick, u64),
    (options, fields): (&HdOptions, Option<FieldsFrom>),
    progress: &mut dyn FnMut(f32),
) -> Result<HdScan, TranscodeError> {
    let mut scan = HdScan::new(options, fields.map(FieldsFrom::top_first))?;
    each_planes(
        (source, range_start, frames),
        (options, fields),
        None,
        &mut |frame_index, planes, _| {
            scan.push(planes, frame_index)?;
            report_progress(progress, frame_index, frames);
            crate::check_stop()
        },
    )?;
    Ok(scan)
}

/// `frames` pictures of `source` from `range_start` to `picture`, in display order with their numbers: each decoded,
/// scaled and converted on a thread of its own, a few ahead of `picture`, and packed as `packing` asks (the hardware
/// encoder's NV12).
fn each_planes(
    (source, range_start, frames): (&Source, Tick, u64),
    (options, fields): (&HdOptions, Option<FieldsFrom>),
    packing: Option<(usize, usize)>,
    picture: &mut dyn FnMut(u64, &YuvPlanes, Option<Vec<u8>>) -> Result<(), TranscodeError>,
) -> Result<(), TranscodeError> {
    let _room = crate::decoded_room::DecodedRoom::of(source)?;
    // The pictures are decoded, scaled and converted on a thread of their own, a few ahead of the encoder, so the
    // two overlap.
    let (sender, receiver) = std::sync::mpsc::sync_channel::<
        Result<(Arc<YuvPlanes>, Option<Vec<u8>>), TranscodeError>,
    >(PIPELINE_DEPTH);
    std::thread::scope(|scope| -> Result<(), TranscodeError> {
        let _ = scope.spawn(move || {
            // M6.655: an interlaced source whose fields do not stay apart: each picture one field's moment. M6.662: one
            // whose fields stay apart, under "Use Maximum Render Quality": each frame with the frames around it, for
            // the moments of its two fields.
            // M6.956: one of another rate, each field the moment of one of its.
            let moments = fields == Some(FieldsFrom::Moments);
            let mut woven = (fields.is_none() || moments || options.rendering.max_quality)
                .then(|| crate::deinterlace::Woven::of(source))
                .flatten();
            let mut pair = [None, None];
            for frame_index in 0..frames {
                let planes = (|| {
                    let time = frame_tick(frame_index, options)?;
                    let time = Tick(time.0.saturating_add(range_start.0));
                    let planes = if fields == Some(FieldsFrom::Frames) {
                        frame_pair_planes(source, time, options, &mut pair)?
                    } else if let Some(woven) = woven.as_mut().filter(|_| moments) {
                        Arc::new(moment_pair_planes(source, (woven, time), options)?)
                    } else {
                        let kept = fields.is_some();
                        Arc::new(picture_planes(
                            source,
                            time,
                            options,
                            (kept, woven.as_mut(), Shrink::Sharp),
                        )?)
                    };
                    let packed = packing.map(|size| nv12_of(&planes, size)).transpose()?;
                    Ok((planes, packed))
                })();
                let failed = planes.is_err();
                // A closed channel: the encoder stopped (an error); nothing more to do.
                if sender.send(planes).is_err() || failed {
                    break;
                }
            }
        });
        // Owned by this closure, so an early return (an encode or write error, a stop) drops it: the decoding thread
        // blocked on a full channel then sees it closed and stops, instead of `scope` waiting for it forever (a
        // hang seen in the HD tests, M6.348).
        let receiver = receiver;
        for frame_index in 0..frames {
            let (planes, packed) = receiver
                .recv()
                .map_err(|_| TranscodeError::Encode("the decoder stopped early".to_string()))??;
            picture(frame_index, &planes, packed)?;
        }
        Ok(())
    })
}

/// A source's picture and the stream's planes it was made.
type MadePlanes = (Arc<VideoFrame>, Arc<YuvPlanes>);

/// M6.785: the interlaced stream's picture at `time` whose fields are those of a progressive `source` of another rate
/// ([`FieldsFrom::Frames`]): each made the stream's planes as a progressive picture (two frames mixed under Encore's
/// frame blending), the top field from the one shown at `time`, the bottom field from the one shown half a frame later.
/// `made`: the last two, which the next fields show again (M6.955: film's pictures are in up to four).
fn frame_pair_planes(
    source: &Source,
    time: Tick,
    options: &HdOptions,
    made: &mut [Option<MadePlanes>; 2],
) -> Result<Arc<YuvPlanes>, TranscodeError> {
    let rate = (options.fps_num, options.fps_den);
    let times = crate::stream_fields::picture_times(source, time, rate);
    let mut planes = |time: Tick| {
        if options.rendering.frame_blend && source.between(time).is_some() {
            return picture_planes(source, time, options, (false, None, Shrink::Whole))
                .map(Arc::new);
        }
        let frame = source.video_frame(time)?;
        let known = made.iter().flatten();
        if let Some((_, planes)) = known.into_iter().find(|made| Arc::ptr_eq(&made.0, &frame)) {
            return Ok(Arc::clone(planes));
        }
        let planes = Arc::new(whole_planes(&frame, options, Shrink::Whole)?);
        made.rotate_left(1);
        made[1] = Some((frame, Arc::clone(&planes)));
        Ok(planes)
    };
    let (top, bottom) = (planes(times[0])?, planes(times[1])?);
    if Arc::ptr_eq(&top, &bottom) {
        return Ok(top);
    }
    woven_planes(&top, &bottom, options)
        .map(Arc::new)
        .ok_or_else(|| TranscodeError::Encode("two fields of different sizes".to_string()))
}

/// M6.956: the interlaced stream's picture at `time` whose fields are the moments of an interlaced source of another
/// rate (`woven`; [`FieldsFrom::Moments`]), each made the stream's planes as a progressive picture: the top field from
/// the one shown at `time`, the bottom field from the one shown half a frame later.
fn moment_pair_planes(
    source: &Source,
    (woven, time): (&mut crate::deinterlace::Woven, Tick),
    options: &HdOptions,
) -> Result<YuvPlanes, TranscodeError> {
    let rate = (options.fps_num, options.fps_den);
    let times = crate::stream_fields::moments(time, rate, source.info().duration);
    let [top, bottom] = if options.rendering.frame_blend {
        times.map(|time| mixed_moment_planes(source, (woven, time), options))
    } else {
        let [top, bottom] = times.map(|time| woven.moment(source, time));
        let (top, bottom) = (top?, bottom?);
        let planes = |moment: &crate::deinterlace::Moment| {
            whole_planes(&moment.frame(), options, Shrink::Whole)
        };
        let (top, bottom) = rayon::join(|| planes(&top), || planes(&bottom));
        [top, bottom]
    };
    woven_planes(&top?, &bottom?, options)
        .ok_or_else(|| TranscodeError::Encode("two fields of different sizes".to_string()))
}

/// M6.956: the stream's picture at `time` of an interlaced `source`, its moments mixed (Encore's frame blending,
/// [`crate::deinterlace::Woven::mixed`]).
fn mixed_moment_planes(
    source: &Source,
    (woven, time): (&mut crate::deinterlace::Woven, Tick),
    options: &HdOptions,
) -> Result<YuvPlanes, TranscodeError> {
    let rgb = woven.mixed(source, time, &|frame| render_rgb_frame(frame, options))?;
    rgb_to_yuv_as(&rgb, options, false)
}

/// `frame`, a whole picture, made the stream's: from its own planes ([`plane_planes_as`]), else on the graphics card or
/// rendered and converted.
fn whole_planes(
    frame: &VideoFrame,
    options: &HdOptions,
    shrink: Shrink,
) -> Result<YuvPlanes, TranscodeError> {
    if let Some(planes) = plane_planes_as(frame, options, (false, shrink)) {
        return Ok(planes);
    }
    if let Some(planes) = gpu_planes(frame, options) {
        return Ok(planes);
    }
    let rgb = render_rgb_frame(frame, options)?;
    rgb_to_yuv_as(&rgb, options, false)
}

/// The stream's picture at `time` of `source`: made from the decoded frame's own planes when it is not mixed with
/// the next one ([`plane_planes_as`]: as they are, scaled, smaller as `shrink` says, their colours moved), otherwise
/// rendered (frames mixed, fields kept apart, or what the planes do not take) and converted.
fn picture_planes(
    source: &Source,
    time: Tick,
    options: &HdOptions,
    (fields, mut woven, shrink): (bool, Option<&mut crate::deinterlace::Woven>, Shrink),
) -> Result<YuvPlanes, TranscodeError> {
    if options.rendering.frame_blend
        && !fields
        && let Some(woven) = woven.as_deref_mut()
    {
        // M6.956: two moments mixed, not two frames of two moments each.
        return mixed_moment_planes(source, (woven, time), options);
    }
    let mixed = options.rendering.frame_blend && source.between(time).is_some();
    // M6.653: an interlaced picture whose fields stay apart, scaled in its planes field by field; M6.662: through its
    // two fields' moments where its height changes.
    if fields && !mixed && options.rendering.max_quality {
        let frame = match woven.as_deref_mut() {
            Some(woven) => {
                let top_first = woven.top_first();
                let (frame, around) = woven.around(source, time)?;
                if let Some(planes) = moment_planes(
                    &frame,
                    [around[0].as_deref(), around[1].as_deref()],
                    top_first,
                    options,
                ) {
                    return Ok(planes);
                }
                frame
            }
            None => source.video_frame(time)?,
        };
        if let Some(planes) = plane_planes_as(&frame, options, (true, Shrink::Whole)) {
            return Ok(planes);
        }
    }
    if !fields && !mixed {
        // M6.655: an interlaced picture whose fields do not stay apart, made the moment of the field shown at `time`.
        let frame = match woven {
            Some(woven) => woven.picture(source, time)?,
            None => source.video_frame(time)?,
        };
        return whole_planes(&frame, options, shrink);
    }
    let rgb = crate::blend::picture_at(source, time, options.rendering.frame_blend, &|frame| {
        if fields {
            render_rgb_fields_frame(frame, options)
        } else {
            render_rgb_frame(frame, options)
        }
    })?;
    rgb_to_yuv_as(&rgb, options, fields)
}

/// M6.662: an interlaced `frame` whose fields stay apart, made the stream's picture of another height through its two
/// fields' moments ([`crate::deinterlace::both_moments`]): each made the stream's planes as a progressive picture
/// ([`plane_planes_as`], "Use Maximum Render Quality"'s filter), the output's top field from the top field's moment and its
/// bottom field from the other's. `None` (scaled a field at a time instead): the picture keeps its height in the frame,
/// or its planes are not taken. M6.790: a 4:2:2 picture (NTSC DV's too) at its own height too: its luma comes out as it
/// was, and its chroma lines are halved in each moment's whole picture, not in each field's lines alone.
fn moment_planes(
    frame: &VideoFrame,
    around: [Option<&VideoFrame>; 2],
    top_first: bool,
    options: &HdOptions,
) -> Option<YuvPlanes> {
    let geometry = target_geometry(
        frame.width,
        frame.height,
        frame.par,
        options.width,
        (options.height, options.wide),
    )?;
    if geometry.height == frame.height && !crate::plane_colour::has_full_chroma(frame) {
        return None;
    }
    let [top, bottom] = crate::deinterlace::both_moments(frame, around, top_first)?;
    // M6.767: by the kernel of the whole scale, as the lines of the two moments are woven.
    let (top, bottom) = rayon::join(
        || plane_planes_as(&top, options, (false, Shrink::Whole)),
        || plane_planes_as(&bottom, options, (false, Shrink::Whole)),
    );
    woven_planes(&top?, &bottom?, options)
}

/// The stream's picture whose top field is `top`'s and whose bottom field is `bottom`'s; none when the two are not
/// alike.
fn woven_planes(top: &YuvPlanes, bottom: &YuvPlanes, options: &HdOptions) -> Option<YuvPlanes> {
    if (top.y_stride, top.uv_stride) != (bottom.y_stride, bottom.uv_stride) {
        return None;
    }
    let lines = usize::try_from(options.height).ok()?;
    Some(YuvPlanes {
        y: crate::deinterlace::weave_lines(&top.y, &bottom.y, top.y_stride, lines)?,
        u: crate::deinterlace::weave_lines(&top.u, &bottom.u, top.uv_stride, lines / 2)?,
        v: crate::deinterlace::weave_lines(&top.v, &bottom.v, top.uv_stride, lines / 2)?,
        y_stride: top.y_stride,
        uv_stride: top.uv_stride,
    })
}

/// The most black pictures one stream holds (three hours at 60 frames a second).
const MAX_BLACK_FRAMES: u64 = 60 * 60 * 60 * 3;

/// `frames` black pictures of `options`' size and rate as an H.264 stream with its index, as [`transcode_h264`]
/// writes them (what plays in a gap between video clips).
///
/// # Errors
///
/// When there are no or too many frames, or the stream cannot be encoded or written.
pub fn encode_h264_black(
    frames: u64,
    es_out: &Path,
    index_out: &Path,
    options: &HdOptions,
) -> Result<u64, TranscodeError> {
    validate_options(options)?;
    if frames == 0 || frames > MAX_BLACK_FRAMES {
        return Err(TranscodeError::Unsupported(
            "a gap must be between one frame and three hours".to_string(),
        ));
    }
    let pixels = usize::try_from(options.width)
        .ok()
        .and_then(|width| width.checked_mul(usize::try_from(options.height).ok()?))
        .and_then(|pixels| pixels.checked_mul(3))
        .ok_or_else(|| TranscodeError::Unsupported("picture too large".to_string()))?;
    let planes = rgb_to_yuv(&vec![0_u8; pixels], options)?;
    let file = File::create(es_out).map_err(|error| io_error(es_out, error))?;
    let mut writer = BufWriter::new(file);
    let mut encoder = HdEncoder::new(options)?;
    let mut packets = PacketWriter::new(&mut writer, es_out);
    for frame_index in 0..frames {
        encode_planes(
            &mut encoder,
            (&planes, None),
            frame_index,
            options,
            &mut packets,
        )?;
    }
    finish_encoder(&mut encoder, options, &mut packets)?;
    packets.flush()?;
    write_h264_index(index_out, packets.units())?;
    Ok(frames)
}

/// One RGB24 picture of `options`' size as an H.264 stream of a single IDR picture (an HD menu's still), at a
/// constant quantiser fine enough for text. With [`HdCodec::Mpeg2`], an MPEG-2 sequence of one I picture, ended by
/// its sequence end code.
pub fn encode_h264_still(rgb: &[u8], options: &HdOptions) -> Result<Vec<u8>, TranscodeError> {
    validate_options(options)?;
    let expected = usize::try_from(options.width)
        .ok()
        .and_then(|width| width.checked_mul(usize::try_from(options.height).ok()?))
        .and_then(|pixels| pixels.checked_mul(3));
    if expected != Some(rgb.len()) {
        return Err(TranscodeError::Unsupported(
            "still picture size mismatch".to_string(),
        ));
    }
    if options.codec == HdCodec::Mpeg2 {
        let (config, _) = mpeg2_config(options)?;
        let frame = mpeg2_frame(
            &rgb_to_yuv(rgb, options)?,
            config.format.coded_size(config.standard),
        )?;
        return mpeg2_encoder(options)?
            .encode_still(&frame, usize::MAX)
            .map_err(|error| TranscodeError::Encode(error.to_string()));
    }
    let mut config = encoder_config(options);
    config.rate = RateControl::Qp(STILL_QP);
    config.intra_only = true;
    config.bframes = 0;
    let mut encoder =
        Encoder::new(config).map_err(|error| TranscodeError::Encode(error.to_string()))?;
    let planes = rgb_to_yuv(rgb, options)?;
    let mut data = Vec::new();
    for packet in encoder
        .encode(&planes.frame(), 0)
        .map_err(|error| TranscodeError::Encode(error.to_string()))?
    {
        data.extend_from_slice(&packet.data);
    }
    for packet in encoder.flush() {
        data.extend_from_slice(&packet.data);
    }
    if data.is_empty() {
        return Err(TranscodeError::Encode("no picture was encoded".to_string()));
    }
    Ok(data)
}

/// An H.264 encoder fed RGB24 pictures one by one (an HD motion menu): the Annex B stream and its access units
/// (time stamps in 90 kHz from 0).
pub struct H264Frames {
    encoder: HdEncoder,
    options: HdOptions,
    /// Of pictures whose two fields are two moments, whether the top one comes first.
    top_first: Option<bool>,
    data: Vec<u8>,
    units: Vec<AccessUnit>,
    next: i64,
    /// The frame the encoder was started on.
    first: i64,
    /// The frames to start it again on, the next one last ([`H264Frames::set_gop_starts`]).
    restarts: Vec<i64>,
    /// All of them, the first one first.
    starts: Vec<i64>,
    /// The last picture pushed, as the encoder takes it.
    last: Option<YuvPlanes>,
    /// M6.1029: the quantiser of a part that is encoded again ([`H264Frames::finish_in_time`]).
    quantiser: Option<u8>,
}

/// The fewest frames between two starts of an encoder: two IDR pictures next to each other must tell themselves apart
/// (`idr_pic_id`), which two encoders' do not.
const RESTART_FRAMES: i64 = 2;

impl H264Frames {
    /// A new encoder for pictures of `options`' size and rate.
    ///
    /// # Errors
    ///
    /// When the options are out of range or the encoder cannot start.
    pub fn new(options: &HdOptions) -> Result<Self, TranscodeError> {
        Self::of_fields(options, None)
    }

    /// M6.815: [`H264Frames::new`] for pictures whose two fields are two moments, the top one first or not
    /// (`top_first`; `None`: whole pictures).
    ///
    /// # Errors
    ///
    /// When the options are out of range or the encoder cannot start.
    pub fn of_fields(options: &HdOptions, top_first: Option<bool>) -> Result<Self, TranscodeError> {
        validate_options(options)?;
        let encoder = HdEncoder::with_pass(options, HdPass::Single, top_first)?;
        Ok(Self {
            encoder,
            top_first,
            options: options.clone(),
            data: Vec::new(),
            units: Vec::new(),
            next: 0,
            first: 0,
            restarts: Vec::new(),
            starts: Vec::new(),
            last: None,
            quantiser: None,
        })
    }

    /// M6.802: starts a GOP on each of the frames `starts` (the slides of a slideshow, where a play item begins; a
    /// moving menu's loop point) as well as regularly. Before the first picture. An H.264 encoder starts its GOPs at
    /// their interval only: M6.875, it is started again on each of `starts`, as on each clip of a title (M6.804 had
    /// taken the interval that met the most of them; the other slides began up to a second early, with the end of the
    /// slide before, and after one shorter than that the whole slide came twice).
    ///
    /// # Errors
    ///
    /// When the options are out of range.
    pub fn set_gop_starts(&mut self, starts: &[u64]) -> Result<(), TranscodeError> {
        match &mut self.encoder {
            HdEncoder::Mpeg2(_, _, gops) => {
                let (config, _) = mpeg2_config(&self.options)?;
                **gops = HdGops::starting(config.gop_size, starts);
            }
            _ => {
                let mut starts: Vec<i64> = starts
                    .iter()
                    .filter_map(|start| i64::try_from(*start).ok())
                    .collect();
                starts.sort_unstable();
                let mut before = 0_i64;
                starts.retain(|start| {
                    let kept = *start >= before.saturating_add(RESTART_FRAMES);
                    if kept {
                        before = *start;
                    }
                    kept
                });
                self.restarts = starts.iter().rev().copied().collect();
                self.starts = starts;
            }
        }
        Ok(())
    }

    /// Ends the encoder's stream and starts another one on the next frame.
    fn restart(&mut self) -> Result<(), TranscodeError> {
        for packet in &self.encoder.flush()? {
            self.add(packet)?;
        }
        self.encoder = match self.quantiser {
            Some(quantiser) => HdEncoder::at_quantiser(&self.options, quantiser, self.top_first)?,
            None => HdEncoder::with_pass(&self.options, HdPass::Single, self.top_first)?,
        };
        self.first = self.next;
        Ok(())
    }

    /// Encodes the next picture (RGB24 of the encoder's size).
    ///
    /// # Errors
    ///
    /// When the picture has the wrong size or cannot be encoded.
    pub fn push_rgb(&mut self, rgb: &[u8]) -> Result<(), TranscodeError> {
        let expected = usize::try_from(self.options.width)
            .ok()
            .and_then(|width| width.checked_mul(usize::try_from(self.options.height).ok()?))
            .and_then(|pixels| pixels.checked_mul(3));
        if expected != Some(rgb.len()) {
            return Err(TranscodeError::Unsupported(
                "picture size mismatch".to_string(),
            ));
        }
        self.last = Some(rgb_to_yuv_as(rgb, &self.options, self.top_first.is_some())?);
        self.push_again()
    }

    /// M6.925: encodes the last picture given to [`H264Frames::push_rgb`] once more (a slide held for its time).
    ///
    /// # Errors
    ///
    /// When there has been none or it cannot be encoded.
    pub fn push_again(&mut self) -> Result<(), TranscodeError> {
        if self.restarts.pop_if(|start| *start <= self.next).is_some() {
            self.restart()?;
        }
        let frame = self.next.saturating_sub(self.first);
        let planes = self
            .last
            .as_ref()
            .ok_or_else(|| TranscodeError::Encode("no picture to encode again".to_string()))?;
        let packets = self.encoder.encode(planes, frame, &self.options)?;
        self.next = self.next.saturating_add(1);
        for packet in &packets {
            self.add(packet)?;
        }
        Ok(())
    }

    /// Flushes the encoder: the stream and its access units.
    ///
    /// # Errors
    ///
    /// When a time stamp is out of range.
    pub fn finish(mut self) -> Result<(Vec<u8>, Vec<AccessUnit>), TranscodeError> {
        for packet in &self.encoder.flush()? {
            self.add(packet)?;
        }
        Ok((self.data, self.units))
    }

    /// M6.1029: [`H264Frames::finish`], with the pictures encoded again that a Blu-ray player's buffer does not hold at the
    /// maximum bit rate ([`fits_the_buffer`]): `again` pushes those of a range of frames once more, into the encoder it is
    /// given. It may be asked several times.
    ///
    /// # Errors
    ///
    /// When a time stamp is out of range, or `again` fails.
    pub fn finish_in_time(
        self,
        again: &mut dyn FnMut(Range<u64>, &mut H264Frames) -> Result<(), TranscodeError>,
    ) -> Result<(Vec<u8>, Vec<AccessUnit>), TranscodeError> {
        let (options, top_first, starts) =
            (self.options.clone(), self.top_first, self.starts.clone());
        let (mut data, mut units) = self.finish()?;
        if fits_the_buffer(&units, &options) {
            return Ok((data, units));
        }
        let _ = player_buffer::keep(
            &mut units,
            buffer_of(&options),
            &mut |pictures, quantiser| {
                let frame = |picture: usize| i64::try_from(picture).unwrap_or(i64::MAX);
                let (first, end) = (frame(pictures.start), frame(pictures.end));
                let mut part = Self::of_fields(&options, top_first)?;
                part.encoder = HdEncoder::at_quantiser(&options, quantiser, top_first)?;
                part.quantiser = Some(quantiser);
                (part.first, part.next) = (first, first);
                let inside = starts
                    .iter()
                    .filter(|start| **start > first && **start < end);
                part.restarts = inside.rev().copied().collect();
                again(first.unsigned_abs()..end.unsigned_abs(), &mut part)?;
                let (data, units) = part.finish()?;
                Ok(Some(player_buffer::Made { data, units }))
            },
            &mut |place, made| {
                let start = usize::try_from(place.start).ok();
                let old = start
                    .zip(usize::try_from(place.end).ok())
                    .and_then(|(start, end)| data.get_mut(start..end))
                    .ok_or_else(|| TranscodeError::Unsupported("stream too large".to_string()))?;
                for (old, new) in old.iter_mut().zip(made) {
                    *old = *new;
                }
                Ok(())
            },
        )?;
        // The units one after another again, without what is left of the old ones behind the new.
        let mut whole = Vec::with_capacity(data.len());
        for unit in &mut units {
            let start = usize::try_from(unit.offset).unwrap_or(usize::MAX);
            let end = start.saturating_add(usize::try_from(unit.len).unwrap_or(usize::MAX));
            unit.offset = u64::try_from(whole.len()).unwrap_or(u64::MAX);
            whole.extend_from_slice(data.get(start..end).unwrap_or_default());
        }
        Ok((whole, units))
    }

    fn add(&mut self, packet: &Coded) -> Result<(), TranscodeError> {
        let offset = u64::try_from(self.data.len())
            .map_err(|_| TranscodeError::Unsupported("stream too large".to_string()))?;
        let len = u32::try_from(packet.data.len())
            .map_err(|_| TranscodeError::Unsupported("packet too large".to_string()))?;
        self.data.extend_from_slice(&packet.data);
        self.units.push(AccessUnit {
            offset,
            len,
            pts: frame_time_to_90k(packet.pts.saturating_add(self.first), &self.options)?,
            dts: frame_time_to_90k(packet.dts.saturating_add(self.first), &self.options)?,
            keyframe: packet.keyframe,
        });
        Ok(())
    }
}

/// Quantiser of an HD still: low, as a menu has text and is looked at for long. M6.816: 14, at which a photograph's luma
/// comes back 3 dB closer than at the 18 of before, in a picture of at most some 0.5 MB.
const STILL_QP: u8 = 14;

/// Read an index written by `transcode_h264`.
pub fn read_h264_index(path: &Path) -> Result<Vec<AccessUnit>, TranscodeError> {
    let metadata = fs::metadata(path).map_err(|error| io_error(path, error))?;
    let file_size = usize::try_from(metadata.len())
        .map_err(|_| TranscodeError::Unsupported("index file too large".to_string()))?;
    if file_size < INDEX_HEADER_SIZE {
        return Err(TranscodeError::Unsupported(
            "index file is truncated".to_string(),
        ));
    }

    let bytes = fs::read(path).map_err(|error| io_error(path, error))?;
    if !bytes.starts_with(MAGIC) {
        return Err(TranscodeError::Unsupported("bad index magic".to_string()));
    }

    let count = read_u32_at(&bytes, 4)?;
    let count_usize = usize::try_from(count)
        .map_err(|_| TranscodeError::Unsupported("index count too large".to_string()))?;
    let expected = INDEX_HEADER_SIZE
        .checked_add(
            count_usize
                .checked_mul(INDEX_ENTRY_SIZE)
                .ok_or_else(|| TranscodeError::Unsupported("index size overflow".to_string()))?,
        )
        .ok_or_else(|| TranscodeError::Unsupported("index size overflow".to_string()))?;
    if bytes.len() != expected {
        return Err(TranscodeError::Unsupported(
            "index size mismatch".to_string(),
        ));
    }

    let mut units = Vec::with_capacity(count_usize);
    let entries = bytes
        .get(INDEX_HEADER_SIZE..)
        .ok_or_else(|| TranscodeError::Unsupported("index entries missing".to_string()))?;
    for entry in entries.as_chunks::<INDEX_ENTRY_SIZE>().0 {
        units.push(parse_entry(entry)?);
    }
    if units.len() != count_usize {
        return Err(TranscodeError::Unsupported(
            "index entry count mismatch".to_string(),
        ));
    }
    Ok(units)
}

/// An access unit an index says is `len` bytes long at `offset` of `file`. M6.997: the bytes are taken as the file gives
/// them; of a damaged index's length of up to 4 GB, so much memory was asked for first.
///
/// # Errors
///
/// When the file cannot be read, or ends before the unit does.
pub fn read_unit(file: &mut File, offset: u64, len: u32) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    /// Longer than nearly every picture on a disc.
    const USUAL: u32 = 1 << 20;
    let _ = file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::with_capacity(len.min(USUAL) as usize);
    let read = file.take(u64::from(len)).read_to_end(&mut bytes)?;
    if read < len as usize {
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            format!("the file ends within the {len} bytes at {offset}"),
        ));
    }
    Ok(bytes)
}

/// Validate HD options.
fn validate_options(options: &HdOptions) -> Result<(), TranscodeError> {
    if options.width == 0
        || options.height == 0
        || !options.width.is_multiple_of(2)
        || !options.height.is_multiple_of(2)
        || options.width > MAX_DIMENSION
        || options.height > MAX_DIMENSION
    {
        return Err(TranscodeError::Unsupported(
            "width and height must be even and <= 4096".to_string(),
        ));
    }
    if options.fps_num == 0 || options.fps_den == 0 {
        return Err(TranscodeError::Unsupported(
            "frame rate must be positive".to_string(),
        ));
    }
    if options.target_kbps == 0 || options.max_kbps == 0 || options.target_kbps > options.max_kbps {
        return Err(TranscodeError::Unsupported(
            "bitrate must be positive and target <= max".to_string(),
        ));
    }
    Ok(())
}

/// Compute output frame count from source duration.
fn frame_count(duration: Tick, options: &HdOptions) -> Result<u64, TranscodeError> {
    let ticks = u128::try_from(duration.0)
        .map_err(|_| TranscodeError::Unsupported("duration is negative".to_string()))?;
    let ticks_per_second = u128::try_from(TICKS_PER_SECOND)
        .map_err(|_| TranscodeError::Unsupported("tick rate is invalid".to_string()))?;
    let numerator = ticks
        .checked_mul(u128::from(options.fps_num))
        .ok_or_else(|| TranscodeError::Unsupported("frame count overflow".to_string()))?;
    let denominator = ticks_per_second
        .checked_mul(u128::from(options.fps_den))
        .ok_or_else(|| TranscodeError::Unsupported("frame count overflow".to_string()))?;
    if denominator == 0 {
        return Err(TranscodeError::Unsupported(
            "frame count denominator is zero".to_string(),
        ));
    }
    // The nearest frame: a 6.0 s clip at 23.976 is 144 frames (143.86), all of the source.
    let count = if numerator == 0 {
        1
    } else {
        numerator.saturating_add(denominator / 2) / denominator
    };
    u64::try_from(count)
        .map_err(|_| TranscodeError::Unsupported("frame count too large".to_string()))
}

/// Compute the source tick for output frame `index`.
pub(crate) fn frame_tick(index: u64, options: &HdOptions) -> Result<Tick, TranscodeError> {
    let ticks_per_second = u128::try_from(TICKS_PER_SECOND)
        .map_err(|_| TranscodeError::Unsupported("tick rate is invalid".to_string()))?;
    let numerator = u128::from(index)
        .checked_mul(ticks_per_second)
        .and_then(|value| value.checked_mul(u128::from(options.fps_den)))
        .ok_or_else(|| TranscodeError::Unsupported("frame time overflow".to_string()))?;
    let denominator = u128::from(options.fps_num);
    if denominator == 0 {
        return Err(TranscodeError::Unsupported(
            "frame rate is zero".to_string(),
        ));
    }
    let ticks = numerator / denominator;
    let ticks_i64 = i64::try_from(ticks)
        .map_err(|_| TranscodeError::Unsupported("frame time too large".to_string()))?;
    Ok(Tick(ticks_i64))
}

/// Convert a frame-count time to 90 kHz units, rounding down.
fn frame_time_to_90k(frames: i64, options: &HdOptions) -> Result<i64, TranscodeError> {
    let numerator = i128::from(frames)
        .checked_mul(90_000)
        .and_then(|value| value.checked_mul(i128::from(options.fps_den)))
        .ok_or_else(|| TranscodeError::Unsupported("90 kHz time overflow".to_string()))?;
    let denominator = i128::from(options.fps_num);
    if denominator == 0 {
        return Err(TranscodeError::Unsupported(
            "frame rate is zero".to_string(),
        ));
    }
    let value = numerator.div_euclid(denominator);
    i64::try_from(value)
        .map_err(|_| TranscodeError::Unsupported("90 kHz time out of range".to_string()))
}

/// M6.751: [`encoder_config`] for pictures whose two fields were taken at different moments, the top one first or not
/// (`fields`, [`fields_from`]).
fn h264_config(options: &HdOptions, fields: Option<bool>) -> EncoderConfig {
    let mut config = encoder_config(options);
    if fields == Some(false) {
        config.interlaced = Some(craft_video::h264::FieldOrder::BottomFirst);
    }
    config
}

/// Build encoder configuration from HD options.
fn encoder_config(options: &HdOptions) -> EncoderConfig {
    let mut config = EncoderConfig::new(
        options.width,
        options.height,
        options.fps_num,
        options.fps_den,
    );
    config.profile = Profile::High;
    config.preset = Preset::Balanced;
    config.rate = if options.mode == crate::RateMode::Cbr {
        // CBR: the target is also the peak.
        RateControl::Cbr {
            kbps: options.target_kbps,
        }
    } else {
        RateControl::Vbr {
            target_kbps: options.target_kbps,
            max_kbps: options.max_kbps,
        }
    };
    config.keyint = keyint(options);
    config.bframes = 2;
    config.slices = 4;
    config.aud = true;
    config.level = Some(41);
    config.format = PacketFormat::AnnexB;
    if options.interlaced {
        config.interlaced = Some(craft_video::h264::FieldOrder::TopFirst);
    }
    // 1440 x 1080 is shown 16:9: its pixels are 4:3 wide (M10.40; the VUI's sample aspect ratio).
    let (wide, tall) = output_pixel_aspect(options.width, options.height, options.wide);
    config.sar = (
        u16::try_from(wide).unwrap_or(1),
        u16::try_from(tall).unwrap_or(1),
    );
    config
}

/// Compute one-second GOP length rounded to nearest frame.
fn keyint(options: &HdOptions) -> u32 {
    let num = u128::from(options.fps_num);
    let den = u128::from(options.fps_den);
    let rounded = num
        .checked_add(den / 2)
        .unwrap_or(num)
        .checked_div(den)
        .unwrap_or(1);
    let value = if rounded == 0 { 1 } else { rounded };
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Encode one output frame.
/// How many converted pictures the decoding thread keeps ready ahead of the encoder.
const PIPELINE_DEPTH: usize = 8;

/// Encodes one converted picture.
fn encode_planes<W: Write>(
    encoder: &mut HdEncoder,
    (planes, packed): (&YuvPlanes, Option<&[u8]>),
    frame_index: u64,
    options: &HdOptions,
    packets: &mut PacketWriter<'_, W>,
) -> Result<(), TranscodeError> {
    let pts = i64::try_from(frame_index)
        .map_err(|_| TranscodeError::Unsupported("frame index too large".to_string()))?;
    let encoded = encoder.encode_packed(planes, packed, pts, options)?;
    for packet in &encoded {
        packets.write_packet(packet, options)?;
    }
    Ok(())
}

/// Flush the encoder and write remaining packets.
fn finish_encoder<W: Write>(
    encoder: &mut HdEncoder,
    options: &HdOptions,
    packets: &mut PacketWriter<'_, W>,
) -> Result<(), TranscodeError> {
    let rest = encoder.flush()?;
    for packet in &rest {
        packets.write_packet(packet, options)?;
    }
    Ok(())
}

/// `frame` as RGB24 at `width` x `height` with square pixels, the picture fitted in with bars: the HD transcode's
/// rendering, for showing a frame at the disc's HD size.
pub(crate) fn render_fit(
    frame: &VideoFrame,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, TranscodeError> {
    render_rgb_frame(
        frame,
        &HdOptions {
            width,
            height,
            fps_num: 1,
            fps_den: 1,
            target_kbps: 0,
            max_kbps: 0,
            codec: HdCodec::H264,
            quality: crate::BEST_QUALITY,
            rendering: crate::Rendering::default(),
            mode: crate::RateMode::Vbr,
            interlaced: false,
            wide: false,
        },
    )
}

/// [`plane_planes_as`] for a progressive picture.
#[cfg(test)]
fn plane_planes(frame: &VideoFrame, options: &HdOptions) -> Option<YuvPlanes> {
    plane_planes_as(frame, options, (false, Shrink::Sharp))
}

/// The stream's planes made from the decoded picture's own, without turning it into RGB and back: brought to 8-bit
/// 4:2:0 ([`crate::plane_colour::plane_picture`], M12.50), as they are when the picture fills the stream's frame ([`direct_planes`],
/// M12.46) or scaled in the planes ([`scaled_planes`], M12.49), and their colours moved to BT.709 at 16–235
/// ([`crate::plane_colour::ColourMap`], M12.50) where there are fewer pixels: before a picture is made larger, after one
/// is made smaller. With `fields` (M6.653, under "Use Maximum Render Quality" only) an interlaced picture whose fields
/// stay apart, each scaled from its own lines ([`crate::resample::scale_plane_fields_filtered`]); made smaller as
/// `shrink` says (M6.767: [`Shrink::Whole`] for a field's moment, whose lines are woven with the other field's). `None`:
/// the picture is rendered through RGB (RGB, odd sizes or places). HDR and BT.2020 colours (4:4:4 too) are
/// BT.709's first, by a table (M12.71, [`crate::colour_table::standard_picture`]), but for `fields`.
fn plane_planes_as(
    frame: &VideoFrame,
    options: &HdOptions,
    (fields, shrink): (bool, Shrink),
) -> Option<YuvPlanes> {
    if fields && !options.rendering.max_quality {
        return None;
    }
    let Some(map) = colour_map(frame.color) else {
        // M12.71: HDR and BT.2020, by a table of the conversion through RGB.
        let standard = (!fields)
            .then(|| crate::colour_table::standard_picture(frame, filmcraft_color::Matrix::Bt709))
            .flatten()?;
        return plane_planes_as(&standard, options, (fields, shrink));
    };
    // M6.790: 4:2:2 chroma made 4:2:0 within each field, not from two lines of the two fields' moments.
    let (mut picture, map) = crate::plane_colour::mapped_picture(frame, map, fields)?;
    let output = usize::try_from(options.width)
        .ok()?
        .checked_mul(usize::try_from(options.height).ok()?)?;
    let before = map.filter(|_| picture.width.saturating_mul(picture.height) <= output);
    if let Some(map) = before {
        let (mut y, mut u, mut v) = (
            picture.y.into_owned(),
            picture.u.into_owned(),
            picture.v.into_owned(),
        );
        let size = (picture.width, picture.height);
        map.apply((&mut y, &mut u, &mut v), size, fields)?;
        picture = PlanePicture {
            y: Cow::Owned(y),
            u: Cow::Owned(u),
            v: Cow::Owned(v),
            ..picture
        };
    }
    let after = map.filter(|_| before.is_none());
    let mut planes = match direct_planes(picture, frame, options) {
        Ok(planes) => planes,
        Err(picture) => scaled_planes(
            &picture,
            frame,
            options,
            (after.map_or(16, |map| map.black), fields, shrink),
        )?,
    };
    if let Some(map) = after {
        let size = (
            usize::try_from(options.width).ok()?,
            usize::try_from(options.height).ok()?,
        );
        map.apply((&mut planes.y, &mut planes.u, &mut planes.v), size, fields)?;
    }
    Some(planes)
}

/// The decoded picture's own planes (8-bit 4:2:0, [`crate::plane_colour::plane_picture`]) when the picture already fills the stream's
/// frame (M12.46): the output's size, edge to edge (no bars). Nothing is then scaled, nor turned into RGB and back:
/// that round trip took 7 of a 1080p frame's 8 milliseconds before the encoder (the hardware encoder waited on it),
/// and lost a little in each direction (the colour averaged again from the RGB). `Err`: the picture, to be scaled.
fn direct_planes<'a>(
    picture: PlanePicture<'a>,
    frame: &VideoFrame,
    options: &HdOptions,
) -> Result<YuvPlanes, PlanePicture<'a>> {
    let full = Geometry {
        x: 0,
        y: 0,
        width: options.width,
        height: options.height,
    };
    let fills = frame.width == options.width
        && frame.height == options.height
        && target_geometry(
            frame.width,
            frame.height,
            frame.par,
            options.width,
            (options.height, options.wide),
        ) == Some(full);
    if !fills {
        return Err(picture);
    }
    let width = picture.width;
    Ok(YuvPlanes {
        y: picture.y.into_owned(),
        u: picture.u.into_owned(),
        v: picture.v.into_owned(),
        y_stride: width,
        uv_stride: width / 2,
    })
}

/// M12.49: the decoded picture's own planes (8-bit 4:2:0, [`crate::plane_colour::plane_picture`]) of another size than the stream's, or
/// another shape, scaled straight in the planes into the stream's: the luma and each chroma plane on their own, the
/// luma by the same scaler as the RGB path ([`render_rgb`]'s bilinear sampling, or "Use Maximum Render Quality"'s
/// area filter), the chroma by the area filter's taps, with bars around the picture where its shape leaves them
/// (`black` luma, 128 chroma: the picture's black, as its colours are moved after). Nothing is turned into RGB and back, and the scaler goes over one luma and two
/// quarter-size chroma planes instead of three full colours: a 4K picture to 1080p took 13 of its 18 milliseconds
/// that way. `None` (rendered through RGB): an odd size or an odd place in the frame (the chroma would fall between
/// samples). Made smaller as `shrink` says (M6.767).
fn scaled_planes(
    picture: &PlanePicture<'_>,
    frame: &VideoFrame,
    options: &HdOptions,
    (black, fields, shrink): (u8, bool, Shrink),
) -> Option<YuvPlanes> {
    let geometry = target_geometry(
        frame.width,
        frame.height,
        frame.par,
        options.width,
        (options.height, options.wide),
    )?;
    let even = |value: u32| value.is_multiple_of(2);
    if ![
        frame.width,
        frame.height,
        options.width,
        options.height,
        geometry.x,
        geometry.y,
        geometry.width,
        geometry.height,
    ]
    .into_iter()
    .all(even)
    {
        return None;
    }
    let size = |value: u32| usize::try_from(value).ok();
    let (sw, sh) = (size(frame.width)?, size(frame.height)?);
    let (ow, oh) = (size(options.width)?, size(options.height)?);
    let place = (
        size(geometry.x)?,
        size(geometry.y)?,
        size(geometry.width)?,
        size(geometry.height)?,
    );
    let half = |(x, y, w, h): (usize, usize, usize, usize)| (x / 2, y / 2, w / 2, h / 2);
    let (y, u, v) = (&*picture.y, &*picture.u, &*picture.v);
    let mut out_y = vec![black; ow.checked_mul(oh)?];
    let mut out_u = vec![128_u8; (ow / 2).checked_mul(oh / 2)?];
    let mut out_v = out_u.clone();
    if fields {
        // M6.653: each field from its own lines (its chroma lines too, which alternate as the luma's do).
        let pixels = Samples::Pixels;
        crate::resample::scale_plane_fields_filtered(y, (sw, sh), &mut out_y, ow, place, pixels)?;
        for (source, out) in [(u, &mut out_u), (v, &mut out_v)] {
            crate::resample::scale_plane_fields_filtered(
                source,
                (sw / 2, sh / 2),
                out,
                ow / 2,
                half(place),
                Samples::Chroma,
            )?;
        }
        return Some(YuvPlanes {
            y: out_y,
            u: out_u,
            v: out_v,
            y_stride: ow,
            uv_stride: ow / 2,
        });
    }
    if options.rendering.max_quality {
        crate::resample::scale_plane_filtered(
            y,
            (sw, sh),
            &mut out_y,
            ow,
            place,
            (Samples::Pixels, crate::resample::Enlarge::Lanczos, shrink),
        )?;
    } else {
        scale_plane_bilinear(y, (sw, sh), &mut out_y, ow, place)?;
    }
    // The chroma, by the area filter's taps (an area average made smaller, a linear interpolation between sample
    // centres made larger) even without "Use Maximum Render Quality". Made smaller (M12.49): through RGB it was
    // averaged, by the 2 x 2 average that made the 4:2:0 planes, and sampled two by two it would alias. Made larger
    // (M12.50): the bilinear sampling's ends met the luma's ends (until M6.951), which at the chroma's spacing puts each chroma
    // sample off its pixels; an SD picture's chroma made HD came out 2 dB further from a filtered reference (720p:
    // 1.4 dB) than with sample centres, and 1.3 dB nearer than through RGB.
    // M6.648: made larger with the luma's Lanczos kernel under "Use Maximum Render Quality".
    let chroma_from = (sw / 2, sh / 2);
    let enlarge = if options.rendering.max_quality {
        crate::resample::Enlarge::Lanczos
    } else {
        crate::resample::Enlarge::Linear
    };
    for (source, out) in [(u, &mut out_u), (v, &mut out_v)] {
        crate::resample::scale_plane_filtered(
            source,
            chroma_from,
            out,
            ow / 2,
            half(place),
            (Samples::Chroma, enlarge, shrink),
        )?;
    }
    Some(YuvPlanes {
        y: out_y,
        u: out_u,
        v: out_v,
        y_stride: ow,
        uv_stride: ow / 2,
    })
}

/// [`render_rgb`]'s bilinear sampling on one plane of 8-bit samples (M12.49): `source` (`sw` x `sh`) into the rectangle
/// `(x, y, width, height)` of `out`, `stride` samples a row, the rest left as it is.
pub(crate) fn scale_plane_bilinear(
    source: &[u8],
    (sw, sh): (usize, usize),
    out: &mut [u8],
    stride: usize,
    place: (usize, usize, usize, usize),
) -> Option<()> {
    scale_plane_bilinear_as(source, (sw, sh), out, stride, place, false)
}

/// [`scale_plane_bilinear`], with `fields` (M6.575) each output line made of the source lines of its own field, at
/// the place the line has in the frame, as [`render_rgb_fields_at`] makes them ([`field_rows`]): an interlaced
/// picture's two moments are not mixed.
pub(crate) fn scale_plane_bilinear_as(
    source: &[u8],
    (sw, sh): (usize, usize),
    out: &mut [u8],
    stride: usize,
    (x, y, width, height): (usize, usize, usize, usize),
    fields: bool,
) -> Option<()> {
    if width == 0 || height == 0 {
        return Some(());
    }
    if sw == 0
        || sh == 0
        || source.len() < sw.checked_mul(sh)?
        || x.checked_add(width)? > stride
        || out.len() < y.checked_add(height)?.checked_mul(stride)?
    {
        return None;
    }
    let axis = |position: usize, content: usize, from: usize| -> Option<(usize, usize, u32)> {
        let at = source_coordinate(
            u32::try_from(position).ok()?,
            0,
            u32::try_from(content).ok()?,
            u32::try_from(from).ok()?,
        );
        let last = from - 1;
        let first = usize::try_from(at >> FIXED_POINT_SHIFT)
            .unwrap_or(last)
            .min(last);
        Some((
            first,
            first.saturating_add(1).min(last),
            u32::try_from(at & (FIXED_POINT_ONE - 1)).unwrap_or(0),
        ))
    };
    let columns: Vec<(usize, usize, u32)> = (0..width)
        .map(|c| axis(c, width, sw))
        .collect::<Option<_>>()?;
    let rows: Vec<(usize, usize, u32)> = if fields {
        (0..height)
            .map(|r| {
                Some(field_rows(
                    u32::try_from(y.checked_add(r)?).ok()?,
                    (u32::try_from(y).ok()?, u32::try_from(height).ok()?),
                    u32::try_from(sh).ok()?,
                    sh,
                ))
            })
            .collect::<Option<_>>()?
    } else {
        (0..height)
            .map(|r| axis(r, height, sh))
            .collect::<Option<_>>()?
    };
    let content = out.get_mut(y * stride..(y + height) * stride)?;
    crate::resample::in_rows(content, stride, |index, row| {
        let (Some(&(r0, r1, fy)), Some(row)) = (rows.get(index), row.get_mut(x..x + width)) else {
            return;
        };
        let (Some(top), Some(bottom)) = (
            source.get(r0 * sw..(r0 + 1) * sw),
            source.get(r1 * sw..(r1 + 1) * sw),
        ) else {
            return;
        };
        for (slot, &(c0, c1, fx)) in row.iter_mut().zip(&columns) {
            let sample = |line: &[u8], at: usize| line.get(at).copied().unwrap_or(0);
            *slot = interpolate_channel(
                sample(top, c0),
                sample(top, c1),
                sample(bottom, c0),
                sample(bottom, c1),
                fx,
                fy,
            );
        }
    });
    Some(())
}

/// `frame` scaled into the stream's frame and converted to BT.709 at 16–235 on the graphics card (M12.52), when
/// [`crate::gpu_yuv::convert_placed`] takes it; `None`: rendered on the CPU.
fn gpu_planes(frame: &VideoFrame, options: &HdOptions) -> Option<YuvPlanes> {
    if !crate::gpu_yuv::gpu_conversion() {
        return None;
    }
    let geometry = target_geometry(
        frame.width,
        frame.height,
        frame.par,
        options.width,
        (options.height, options.wide),
    )?;
    let [y, u, v] = crate::gpu_yuv::convert_placed(
        frame,
        (geometry.x, geometry.y, geometry.width, geometry.height),
        (options.width, options.height),
        true,
    )?;
    let width = usize::try_from(options.width).ok()?;
    Some(YuvPlanes {
        y,
        u,
        v,
        y_stride: width,
        uv_stride: width / 2,
    })
}

/// Render a source frame into an RGB24 HD frame.
pub(crate) fn render_rgb_frame(
    frame: &VideoFrame,
    options: &HdOptions,
) -> Result<Vec<u8>, TranscodeError> {
    let geometry = target_geometry(
        frame.width,
        frame.height,
        frame.par,
        options.width,
        (options.height, options.wide),
    )
    .ok_or_else(|| TranscodeError::Unsupported("invalid frame geometry".to_string()))?;
    let rgba = frame.to_rgba8();
    // Encore's "Use Maximum Render Quality": the filtered scaler.
    let rendered = if options.rendering.max_quality {
        crate::resample::render_rgb_filtered(
            &rgba,
            (frame.width, frame.height),
            (geometry.x, geometry.y, geometry.width, geometry.height),
            (options.width, options.height),
        )
    } else {
        render_rgb(
            &rgba,
            frame.width,
            frame.height,
            geometry,
            options.width,
            options.height,
        )
    };
    rendered.ok_or_else(|| TranscodeError::Unsupported("failed to render frame".to_string()))
}

/// [`render_rgb_frame`] for an interlaced source whose fields stay apart ([`fields_from`]): each output line made of
/// the source lines of its own field ([`render_rgb_fields_at`]). "Use Maximum Render Quality" does not change it,
/// as on a DVD.
pub(crate) fn render_rgb_fields_frame(
    frame: &VideoFrame,
    options: &HdOptions,
) -> Result<Vec<u8>, TranscodeError> {
    let geometry = target_geometry(
        frame.width,
        frame.height,
        frame.par,
        options.width,
        (options.height, options.wide),
    )
    .ok_or_else(|| TranscodeError::Unsupported("invalid frame geometry".to_string()))?;
    render_rgb_rows(
        &frame.to_rgba8(),
        (frame.width, frame.height),
        geometry,
        (options.width, options.height),
        true,
    )
    .ok_or_else(|| TranscodeError::Unsupported("failed to render frame".to_string()))
}

/// The shape of an output frame's pixels: HDV's 1440 x 1080 is shown 16:9, its pixels 4:3 wide (M6.393); a
/// standard-definition frame (M10.41) is shown 4:3 or, `wide`, 16:9 across its whole width, as a DVD's (8:9 and
/// 32:27 for 720 x 480, 16:15 and 64:45 for 720 x 576); the other HD sizes have square pixels.
fn output_pixel_aspect(width: u32, height: u32, wide: bool) -> (u32, u32) {
    match (width, height, wide) {
        (1440, 1080, _) => (4, 3),
        (720, 480, false) => (8, 9),
        (720, 480, true) => (32, 27),
        (720, 576, false) => (16, 15),
        (720, 576, true) => (64, 45),
        _ => (1, 1),
    }
}

/// Compute letterbox/pillarbox geometry for an HD output frame (of pixels shaped as [`output_pixel_aspect`] says).
fn target_geometry(
    source_width: u32,
    source_height: u32,
    par: (u32, u32),
    output_width: u32,
    (output_height, output_wide): (u32, bool),
) -> Option<Geometry> {
    if source_width == 0 || source_height == 0 || output_width == 0 || output_height == 0 {
        return None;
    }
    let (wide, tall) = output_pixel_aspect(output_width, output_height, output_wide);
    // The picture's shape over the frame's, as both are shown.
    let left = u128::from(source_width)
        .checked_mul(u128::from(par.0.max(1)))?
        .checked_mul(u128::from(output_height))?
        .checked_mul(u128::from(tall))?;
    let right = u128::from(source_height)
        .checked_mul(u128::from(par.1.max(1)))?
        .checked_mul(u128::from(output_width))?
        .checked_mul(u128::from(wide))?;
    let placed = crate::picture::fitted(
        (source_width, source_height),
        (output_width, output_height),
        (left, right),
    )?;
    Some(Geometry {
        x: placed.x,
        y: placed.y,
        width: placed.width,
        height: placed.height,
    })
}

/// [`render_rgb`] for the other transcodes (the DVD's 720 pixel wide frame): the picture at `(x, y)` of the
/// output, `(width, height)` large.
pub(crate) fn render_rgb_at(
    rgba: &[u8],
    source: (u32, u32),
    (x, y, width, height): (u32, u32, u32, u32),
    output: (u32, u32),
) -> Option<Vec<u8>> {
    let geometry = Geometry {
        x,
        y,
        width,
        height,
    };
    render_rgb(rgba, source.0, source.1, geometry, output.0, output.1)
}

/// [`render_rgb_at`] for an interlaced picture (M12.26): each output line is made of the source lines of its own
/// field (the even lines of the top field, the odd ones of the bottom field), at the place the line has in the
/// frame, so the two moments of the picture stay apart when it is scaled.
pub(crate) fn render_rgb_fields_at(
    rgba: &[u8],
    source: (u32, u32),
    (x, y, width, height): (u32, u32, u32, u32),
    output: (u32, u32),
) -> Option<Vec<u8>> {
    let geometry = Geometry {
        x,
        y,
        width,
        height,
    };
    render_rgb_rows(
        rgba,
        (source.0, source.1),
        geometry,
        (output.0, output.1),
        true,
    )
}

/// The two source lines (and the weight of the second, in [`FIXED_POINT_SHIFT`] bits) of output line `position` of an
/// interlaced picture: its place in the frame ([`source_coordinate`]), taken to the lines of its field (the
/// output line's parity), the second line of the field clamped at the field's last.
fn field_rows(
    position: u32,
    (origin, content): (u32, u32),
    source: u32,
    lines: usize,
) -> (usize, usize, u32) {
    let parity = usize::try_from(position % 2).unwrap_or(0);
    let frame = source_coordinate(position, origin, content, source);
    // The field's own coordinate: (frame - parity) / 2 lines.
    let field = frame.saturating_sub(u64::try_from(parity).unwrap_or(0) * FIXED_POINT_ONE) / 2;
    let last_line = lines.saturating_sub(1);
    // The field's last line: the last line of that parity (the other field's when the picture has one line).
    let field_last = if last_line >= parity {
        (last_line - parity) / 2
    } else {
        0
    };
    let line = |index: usize| (index * 2 + parity).min(last_line);
    let first = usize::try_from(field >> FIXED_POINT_SHIFT)
        .unwrap_or(field_last)
        .min(field_last);
    let second = first.saturating_add(1).min(field_last);
    let weight = u32::try_from(field & (FIXED_POINT_ONE - 1)).unwrap_or(0);
    (line(first), line(second), weight)
}

/// Render RGBA source into RGB24 output with bilinear sampling, the picture in `geometry` and black around it.
///
/// The arithmetic is [`sample_bilinear`]'s, pixel for pixel: each source pixel composited onto black once, the
/// columns' and rows' source positions and weights worked out once, and the rows shared out between the CPU's
/// cores (a 1920 x 1080 frame for the HD transcode and the preview's HD titles).
fn render_rgb(
    rgba: &[u8],
    source_width: u32,
    source_height: u32,
    geometry: Geometry,
    output_width: u32,
    output_height: u32,
) -> Option<Vec<u8>> {
    render_rgb_rows(
        rgba,
        (source_width, source_height),
        geometry,
        (output_width, output_height),
        false,
    )
}

/// [`render_rgb`], with `fields` each output line made of its own field's lines ([`render_rgb_fields_at`]).
fn render_rgb_rows(
    rgba: &[u8],
    (source_width, source_height): (u32, u32),
    geometry: Geometry,
    (output_width, output_height): (u32, u32),
    fields: bool,
) -> Option<Vec<u8>> {
    let width = usize::try_from(output_width).ok()?;
    let height = usize::try_from(output_height).ok()?;
    let size = width.checked_mul(height)?.checked_mul(3)?;
    let mut rgb = vec![0u8; size];
    let end_x = geometry.x.checked_add(geometry.width)?;
    let end_y = geometry.y.checked_add(geometry.height)?;
    if geometry.width == 0 || geometry.height == 0 {
        return Some(rgb);
    }
    let sw = usize::try_from(source_width).ok()?;
    let sh = usize::try_from(source_height).ok()?;
    if sw == 0 || sh == 0 || end_x > output_width || end_y > output_height {
        return None;
    }
    let source_pixels = sw.checked_mul(sh)?;
    let (pixels, _) = rgba.as_chunks::<4>();
    let pixels = pixels.get(..source_pixels)?;

    let axis = |position: u32, origin: u32, content: u32, source: u32, last: usize| {
        let at = source_coordinate(position, origin, content, source);
        let first = usize::try_from(at >> FIXED_POINT_SHIFT)
            .unwrap_or(last)
            .min(last);
        let second = first.saturating_add(1).min(last);
        let weight = u32::try_from(at & (FIXED_POINT_ONE - 1)).unwrap_or(0);
        (first, second, weight)
    };
    let columns: Vec<(usize, usize, u32)> = (geometry.x..end_x)
        .map(|x| axis(x, geometry.x, geometry.width, source_width, sw - 1))
        .collect();
    let rows: Vec<(usize, usize, u32)> = (geometry.y..end_y)
        .map(|y| {
            if fields {
                field_rows(y, (geometry.y, geometry.height), source_height, sh)
            } else {
                axis(y, geometry.y, geometry.height, source_height, sh - 1)
            }
        })
        .collect();

    let stride = width.checked_mul(3)?;
    let left = usize::try_from(geometry.x).ok()?.checked_mul(3)?;
    let top = usize::try_from(geometry.y).ok()?;
    let content_rows = rgb.get_mut(top.checked_mul(stride)?..)?;
    let place = Place {
        stride,
        left,
        source_width: sw,
        columns: &columns,
        rows: &rows,
    };
    // A picture without see-through pixels (every video frame) is read as it is: composited onto black, an
    // opaque pixel keeps its colour, so the copy that compositing makes is not needed.
    if pixels.iter().all(|pixel| pixel[3] == 255) {
        fill_rows(content_rows, &place, pixels, |pixel: [u8; 4]| {
            [pixel[0], pixel[1], pixel[2]]
        });
    } else {
        // Composited onto black once.
        let composited: Vec<[u8; 3]> = pixels.iter().map(|pixel| composite_pixel(*pixel)).collect();
        fill_rows(content_rows, &place, &composited, |pixel: [u8; 3]| pixel);
    }
    Some(rgb)
}

/// [`render_rgb`] for a picture placed anywhere (a slideshow's pan and zoom, M6.365): at `(x, y)` of the output,
/// `(width, height)` large, cut where it reaches past the frame. The arithmetic is the same as for a picture inside
/// the frame: each column and row takes its source position from where it lies in the whole picture.
pub(crate) fn render_rgb_placed(
    rgba: &[u8],
    (source_width, source_height): (u32, u32),
    (x, y, width, height): (i64, i64, u32, u32),
    (output_width, output_height): (u32, u32),
) -> Option<Vec<u8>> {
    let out_w = usize::try_from(output_width).ok()?;
    let out_h = usize::try_from(output_height).ok()?;
    let mut rgb = vec![0u8; out_w.checked_mul(out_h)?.checked_mul(3)?];
    // The part of the picture inside the frame.
    let (x0, x1) = (
        x.max(0),
        x.checked_add(i64::from(width))?
            .min(i64::from(output_width)),
    );
    let (y0, y1) = (
        y.max(0),
        y.checked_add(i64::from(height))?
            .min(i64::from(output_height)),
    );
    if width == 0 || height == 0 || x0 >= x1 || y0 >= y1 {
        return Some(rgb);
    }
    let sw = usize::try_from(source_width).ok()?;
    let sh = usize::try_from(source_height).ok()?;
    if sw == 0 || sh == 0 {
        return None;
    }
    let (pixels, _) = rgba.as_chunks::<4>();
    let pixels = pixels.get(..sw.checked_mul(sh)?)?;
    let axis = |offset: i64, content: u32, source: u32, last: usize| {
        let at = source_coordinate(u32::try_from(offset).ok()?, 0, content, source);
        let first = usize::try_from(at >> FIXED_POINT_SHIFT)
            .unwrap_or(last)
            .min(last);
        let second = first.saturating_add(1).min(last);
        let weight = u32::try_from(at & (FIXED_POINT_ONE - 1)).unwrap_or(0);
        Some((first, second, weight))
    };
    let columns = (x0..x1)
        .map(|column| axis(column - x, width, source_width, sw - 1))
        .collect::<Option<Vec<_>>>()?;
    let rows = (y0..y1)
        .map(|row| axis(row - y, height, source_height, sh - 1))
        .collect::<Option<Vec<_>>>()?;
    let stride = out_w.checked_mul(3)?;
    let left = usize::try_from(x0).ok()?.checked_mul(3)?;
    let top = usize::try_from(y0).ok()?;
    let content_rows = rgb.get_mut(top.checked_mul(stride)?..)?;
    let place = Place {
        stride,
        left,
        source_width: sw,
        columns: &columns,
        rows: &rows,
    };
    if pixels.iter().all(|pixel| pixel[3] == 255) {
        fill_rows(content_rows, &place, pixels, |pixel: [u8; 4]| {
            [pixel[0], pixel[1], pixel[2]]
        });
    } else {
        let composited: Vec<[u8; 3]> = pixels.iter().map(|pixel| composite_pixel(*pixel)).collect();
        fill_rows(content_rows, &place, &composited, |pixel: [u8; 3]| pixel);
    }
    Some(rgb)
}

/// Where [`fill_rows`] puts the picture: the output's bytes a row and the picture's first byte in a row, the
/// source's width, and for every column and row of the picture the two source positions it lies between and
/// its weight.
struct Place<'a> {
    stride: usize,
    left: usize,
    source_width: usize,
    columns: &'a [(usize, usize, u32)],
    rows: &'a [(usize, usize, u32)],
}

/// The fewest rows worth a thread of their own: starting one costs about as much as scaling a few dozen rows.
const ROWS_PER_WORKER: usize = 48;

/// Fills the picture's rows of the output (`content`, from the picture's first row on) from `source`, whose
/// pixels `colour` turns into RGB; the rows are shared out between threads.
fn fill_rows<P: Copy + Sync>(
    content: &mut [u8],
    place: &Place<'_>,
    source: &[P],
    colour: impl Fn(P) -> [u8; 3] + Sync,
) {
    let sw = place.source_width;
    let render_row = |row: &mut [u8], (y0, y1, fy): (usize, usize, u32)| {
        let (Some(above), Some(below)) = (
            source.get(y0 * sw..(y0 + 1) * sw),
            source.get(y1 * sw..(y1 + 1) * sw),
        ) else {
            return;
        };
        let Some(out) = row.get_mut(place.left..) else {
            return;
        };
        let (out, _) = out.as_chunks_mut::<3>();
        for (slot, &(x0, x1, fx)) in out.iter_mut().zip(place.columns) {
            let (Some(c00), Some(c01), Some(c10), Some(c11)) =
                (above.get(x0), above.get(x1), below.get(x0), below.get(x1))
            else {
                continue;
            };
            *slot = interpolate_rgb(
                colour(*c00),
                colour(*c01),
                colour(*c10),
                colour(*c11),
                fx,
                fy,
            );
        }
    };
    let rows = place.rows;
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .clamp(1, (rows.len() / ROWS_PER_WORKER).max(1));
    let per_worker = rows.len().div_ceil(workers).max(1);
    if workers == 1 {
        for (row, weights) in content.chunks_mut(place.stride.max(1)).zip(rows) {
            render_row(row, *weights);
        }
        return;
    }
    // M6.499: the blocks on the shared pool of worker threads, not threads started for each picture.
    use rayon::prelude::*;
    content
        .par_chunks_mut(per_worker.saturating_mul(place.stride.max(1)))
        .zip(rows.par_chunks(per_worker))
        .for_each(|(mine, block)| {
            for (row, weights) in mine.chunks_mut(place.stride.max(1)).zip(block) {
                render_row(row, *weights);
            }
        });
}

/// Where in `source_size` pixels the middle of pixel `output_pos` of `content_size` (from `origin` on) lies, in
/// [`FIXED_POINT_SHIFT`] bits from the middle of the first one; at the sides no further out than the outermost. M6.951: the
/// outermost pixels were laid on the outermost ones, which at the sides put the picture up to half a new pixel off its
/// place, and off its colour, which is scaled by the middles ([`crate::resample`]).
pub(crate) fn source_coordinate(
    output_pos: u32,
    origin: u32,
    content_size: u32,
    source_size: u32,
) -> u64 {
    if content_size == 0 || source_size == 0 {
        return 0;
    }
    // (2 p + 1) s / 2 c - 1 / 2, over 2 c. (Of 32-bit numbers: it fits.)
    let (content, source) = (u128::from(content_size), u128::from(source_size));
    let middle = (u128::from(output_pos.saturating_sub(origin)) * 2 + 1) * source;
    let at = middle.saturating_sub(content) * u128::from(FIXED_POINT_ONE) / (content * 2);
    let last = u64::from(source_size - 1) * FIXED_POINT_ONE;
    u64::try_from(at).unwrap_or(u64::MAX).min(last)
}

/// Sample RGBA bilinearly and composite alpha onto black (the reference [`render_rgb`] matches).
#[cfg(test)]
pub(crate) fn sample_bilinear(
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
        .unwrap_or(width.saturating_sub(1))
        .min(width.saturating_sub(1));
    let y0 = usize::try_from(sy >> FIXED_POINT_SHIFT)
        .unwrap_or(height.saturating_sub(1))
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

/// Read one RGBA pixel.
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

/// Composite an RGBA pixel onto black.
fn composite_pixel(pixel: [u8; 4]) -> [u8; 3] {
    let [r, g, b, a] = pixel;
    [
        composite_channel(r, a),
        composite_channel(g, a),
        composite_channel(b, a),
    ]
}

/// Composite one channel onto black.
fn composite_channel(color: u8, alpha: u8) -> u8 {
    let value = (u32::from(color) * u32::from(alpha) + 127) / 255;
    u8::try_from(value).unwrap_or(255)
}

/// Bilinearly interpolate RGB channels.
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

/// Bilinearly interpolate one channel, to the nearest level. M6.951: cut to a whole level across and again down, it came
/// out 1 to 1.5 levels too dark.
fn interpolate_channel(c00: u8, c01: u8, c10: u8, c11: u8, fx: u32, fy: u32) -> u8 {
    // Across with 8 bits past the level, down with 24 (under 2^32).
    let across = |left: u8, right: u8| {
        (u32::from(left) * (FIXED_POINT_ONE_U32 - fx) + u32::from(right) * fx + 128) >> 8
    };
    let (top, bottom) = (across(c00, c01), across(c10, c11));
    let value = (top * (FIXED_POINT_ONE_U32 - fy) + bottom * fy + (1 << 23)) >> 24;
    u8::try_from(value).unwrap_or(255)
}

/// Write one RGB pixel into the output buffer.
#[cfg(test)]
fn write_rgb(rgb: &mut [u8], output_width: u32, y: u32, x: u32, pixel: [u8; 3]) -> Option<()> {
    let width = usize::try_from(output_width).ok()?;
    let row = usize::try_from(y).ok()?.checked_mul(width)?;
    let col = usize::try_from(x).ok()?;
    let index = row.checked_add(col)?.checked_mul(3)?;
    let end = index.checked_add(3)?;
    let slot = rgb.get_mut(index..end)?;
    if slot.len() != 3 {
        return None;
    }
    slot.copy_from_slice(&pixel);
    Some(())
}

/// Convert RGB24 to YUV 4:2:0 BT.709 limited range.
fn rgb_to_yuv(rgb: &[u8], options: &HdOptions) -> Result<YuvPlanes, TranscodeError> {
    rgb_to_yuv_as(rgb, options, false)
}

/// [`rgb_to_yuv`]; `fields`: each chroma line from the two lines of its own field around it (4:2:0 of an interlaced
/// frame: the chroma lines alternate between the fields, 13818-2 6.1.1.8 / H.264 6.2), so the colours of two
/// moments do not mix.
fn rgb_to_yuv_as(
    rgb: &[u8],
    options: &HdOptions,
    fields: bool,
) -> Result<YuvPlanes, TranscodeError> {
    let width = usize::try_from(options.width)
        .map_err(|_| TranscodeError::Unsupported("output width too large".to_string()))?;
    let height = usize::try_from(options.height)
        .map_err(|_| TranscodeError::Unsupported("output height too large".to_string()))?;
    let chroma_width = width / 2;
    let chroma_height = height / 2;
    let y_size = width
        .checked_mul(height)
        .ok_or_else(|| TranscodeError::Unsupported("luma plane too large".to_string()))?;
    let uv_size = chroma_width
        .checked_mul(chroma_height)
        .ok_or_else(|| TranscodeError::Unsupported("chroma plane too large".to_string()))?;

    let mut y = vec![0u8; y_size];
    let mut u = vec![0u8; uv_size];
    let mut v = vec![0u8; uv_size];

    fill_luma(&mut y, rgb, width, height)
        .ok_or_else(|| TranscodeError::Unsupported("failed to build luma plane".to_string()))?;
    fill_chroma(&mut u, &mut v, rgb, (width, height), fields)
        .ok_or_else(|| TranscodeError::Unsupported("failed to build chroma planes".to_string()))?;

    Ok(YuvPlanes {
        y,
        u,
        v,
        y_stride: width,
        uv_stride: chroma_width,
    })
}

/// Rows of a picture each thread of the colour conversion takes at least (M12.41): the conversion runs on the thread
/// that feeds the encoder, so a hardware encoder waits on it unless it uses the other cores too.
const CONVERT_ROWS_PER_WORKER: usize = 64;

/// How many threads convert a picture of `rows` rows.
fn convert_workers(rows: usize) -> usize {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .clamp(1, (rows / CONVERT_ROWS_PER_WORKER).max(1))
}

/// Fill the luma plane (BT.709, [`luma_u8`]), the rows shared out among threads.
fn fill_luma(y: &mut [u8], rgb: &[u8], width: usize, height: usize) -> Option<()> {
    fill_luma_on(y, rgb, (width, height), convert_workers(height))
}

/// [`fill_luma`] on `workers` threads. Each luma value depends on its own pixel only, so the plane is the same
/// however the rows are shared out.
fn fill_luma_on(
    y: &mut [u8],
    rgb: &[u8],
    (width, height): (usize, usize),
    workers: usize,
) -> Option<()> {
    let row_bytes = width.checked_mul(3)?;
    let rgb = rgb.get(..row_bytes.checked_mul(height)?)?;
    let y = y.get_mut(..width.checked_mul(height)?)?;
    if width == 0 || height == 0 {
        return Some(());
    }
    let convert = |out: &mut [u8], input: &[u8]| {
        for (out_row, in_row) in out
            .chunks_exact_mut(width)
            .zip(input.chunks_exact(row_bytes))
        {
            for (value, &[r, g, b]) in out_row.iter_mut().zip(in_row.as_chunks::<3>().0) {
                *value = luma_u8([r, g, b]);
            }
        }
    };
    let per_worker = height.div_ceil(workers.max(1)).max(1);
    if per_worker >= height {
        convert(y, rgb);
        return Some(());
    }
    // M6.499: the blocks on the shared pool of worker threads, not threads started for each picture.
    use rayon::prelude::*;
    y.par_chunks_mut(per_worker.saturating_mul(width))
        .zip(rgb.par_chunks(per_worker.saturating_mul(row_bytes)))
        .for_each(|(out, input)| convert(out, input));
    Some(())
}

/// Fill the chroma planes from the colours around each sample. Down, it lies between two lines next to each other, or
/// (`fields`) two lines of one field (chroma line `cy` of field `cy % 2`: its lines `4 (cy / 2) + cy % 2` and two
/// below), three quarters of the nearer one (M6.795: the top field's first, the bottom field's second). Across, it lies
/// on every second pixel (M6.795; H.264's type 0): half of that one and a quarter of each beside it. The chroma rows are
/// shared out among threads.
fn fill_chroma(
    u: &mut [u8],
    v: &mut [u8],
    rgb: &[u8],
    (width, height): (usize, usize),
    fields: bool,
) -> Option<()> {
    fill_chroma_on(
        (u, v),
        rgb,
        (width, height),
        fields,
        convert_workers(height / 2),
    )
}

/// [`fill_chroma`] on `workers` threads (each chroma value depends on the pixels of its own two lines only).
fn fill_chroma_on(
    (u, v): (&mut [u8], &mut [u8]),
    rgb: &[u8],
    (width, height): (usize, usize),
    fields: bool,
    workers: usize,
) -> Option<()> {
    let chroma_width = width / 2;
    let chroma_height = height / 2;
    let row_bytes = width.checked_mul(3)?;
    let rgb = rgb.get(..row_bytes.checked_mul(height)?)?;
    let size = chroma_width.checked_mul(chroma_height)?;
    let (u, v) = (u.get_mut(..size)?, v.get_mut(..size)?);
    if chroma_width == 0 || chroma_height == 0 {
        return Some(());
    }
    // The two picture lines chroma line `cy` is made from.
    let lines = |cy: usize| -> Option<(&[u8], &[u8])> {
        let (y0, y1) = if fields {
            let first = (cy / 2).checked_mul(4)?.checked_add(cy % 2)?;
            let second = first.checked_add(2)?;
            (first, if second < height { second } else { first })
        } else {
            let first = cy.checked_mul(2)?;
            (first, first.checked_add(1)?)
        };
        let line = |y: usize| {
            rgb.get(y.checked_mul(row_bytes)?..y.checked_add(1)?.checked_mul(row_bytes)?)
        };
        Some((line(y0)?, line(y1)?))
    };
    // Chroma rows from `first_row` on, into `u` / `v` (whole rows).
    let convert = |first_row: usize, u: &mut [u8], v: &mut [u8]| -> Option<()> {
        for (index, (u_row, v_row)) in u
            .chunks_exact_mut(chroma_width)
            .zip(v.chunks_exact_mut(chroma_width))
            .enumerate()
        {
            let row = first_row.checked_add(index)?;
            let (top, bottom) = lines(row)?;
            let parts = line_parts(row, fields);
            // A pixel's colour between the two lines, in quarters.
            let between = |top: [u8; 3], bottom: [u8; 3]| -> [u16; 3] {
                let [r0, g0, b0] = top.map(u16::from);
                let [r1, g1, b1] = bottom.map(u16::from);
                let (a, b) = parts;
                [a * r0 + b * r1, a * g0 + b * g1, a * b0 + b * b1]
            };
            let pairs = top.as_chunks::<6>().0.iter().zip(bottom.as_chunks::<6>().0);
            let mut before = None;
            for (
                (cb_out, cr_out),
                (&[r00, g00, b00, r01, g01, b01], &[r10, g10, b10, r11, g11, b11]),
            ) in u_row.iter_mut().zip(v_row.iter_mut()).zip(pairs)
            {
                let own = between([r00, g00, b00], [r10, g10, b10]);
                let after = between([r01, g01, b01], [r11, g11, b11]);
                let [r, g, b] = around(before.unwrap_or(own), own, after);
                let (cb, cr) = chroma_u8([r, g, b]);
                *cb_out = cb;
                *cr_out = cr;
                before = Some(after);
            }
        }
        Some(())
    };
    let per_worker = chroma_height.div_ceil(workers.max(1)).max(1);
    if per_worker >= chroma_height {
        return convert(0, u, v);
    }
    let block = per_worker.saturating_mul(chroma_width);
    // M6.499: the blocks on the shared pool of worker threads, not threads started for each picture.
    use rayon::prelude::*;
    u.par_chunks_mut(block)
        .zip(v.par_chunks_mut(block))
        .enumerate()
        .map(|(index, (u, v))| convert(index.saturating_mul(per_worker), u, v))
        .collect::<Option<Vec<()>>>()
        .map(|_| ())
}

/// What chroma line `row` of a 4:2:0 picture takes of each of the two lines it lies between, in quarters ([`fill_chroma`]).
fn line_parts(row: usize, fields: bool) -> (u16, u16) {
    match (fields, row % 2) {
        (false, _) => (2, 2),
        (true, 0) => (3, 1),
        (true, _) => (1, 3),
    }
}

/// The colour of a chroma sample on the pixel `own` from it and the pixels `before` and `after` it (each in quarters).
fn around(before: [u16; 3], own: [u16; 3], after: [u16; 3]) -> [f64; 3] {
    let [r0, g0, b0] = before;
    let [r1, g1, b1] = own;
    let [r2, g2, b2] = after;
    [r0 + 2 * r1 + r2, g0 + 2 * g1 + g2, b0 + 2 * b1 + b2].map(|sum| f64::from(sum) / 16.0)
}

/// The luma plane as it was filled before M12.41, one pixel at a time (the reference the faster one is checked
/// against).
#[cfg(test)]
fn fill_luma_reference(y: &mut [u8], rgb: &[u8], width: usize, height: usize) -> Option<()> {
    for row in 0..height {
        for col in 0..width {
            let pixel = get_rgb(rgb, width, col, row)?;
            let value = luma_u8(pixel);
            let index = row.checked_mul(width)?.checked_add(col)?;
            *y.get_mut(index)? = value;
        }
    }
    Some(())
}

/// The chroma planes filled one pixel at a time, as they were before M12.41 (the reference; [`fill_chroma`] says which
/// pixels each sample takes).
#[cfg(test)]
fn fill_chroma_reference(
    u: &mut [u8],
    v: &mut [u8],
    rgb: &[u8],
    (width, height): (usize, usize),
    fields: bool,
) -> Option<()> {
    let chroma_width = width / 2;
    let chroma_height = height / 2;
    for cy in 0..chroma_height {
        let (y0, y1) = if fields {
            let first = (cy / 2).checked_mul(4)?.checked_add(cy % 2)?;
            let second = first.checked_add(2)?;
            (first, if second < height { second } else { first })
        } else {
            let first = cy.checked_mul(2)?;
            (first, first.checked_add(1)?)
        };
        for cx in 0..chroma_width {
            let x0 = cx.checked_mul(2)?;
            let parts = line_parts(cy, fields);
            let mut sums = [0.0_f64; 3];
            for (x, across) in [(x0.saturating_sub(1), 1), (x0, 2), (x0.checked_add(1)?, 1)] {
                for (y, down) in [(y0, parts.0), (y1, parts.1)] {
                    for (sum, value) in sums.iter_mut().zip(get_rgb(rgb, width, x, y)?) {
                        *sum += f64::from(value) * f64::from(across) * f64::from(down) / 16.0;
                    }
                }
            }
            let (cb, cr) = chroma_u8(sums);
            let index = cy.checked_mul(chroma_width)?.checked_add(cx)?;
            *u.get_mut(index)? = cb;
            *v.get_mut(index)? = cr;
        }
    }
    Some(())
}

/// Read one RGB pixel.
#[cfg(test)]
fn get_rgb(rgb: &[u8], width: usize, x: usize, y: usize) -> Option<[u8; 3]> {
    let index = y.checked_mul(width)?.checked_add(x)?.checked_mul(3)?;
    let end = index.checked_add(3)?;
    let slice = rgb.get(index..end)?;
    if slice.len() != 3 {
        return None;
    }
    let mut pixel = [0u8; 3];
    pixel.copy_from_slice(slice);
    Some(pixel)
}

/// Compute BT.709 limited-range luma.
fn luma_u8(pixel: [u8; 3]) -> u8 {
    let [r, g, b] = pixel;
    let luma = 0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
    let value = 16.0 + 219.0 * luma / 255.0;
    round_clamp_u8(value)
}

/// Compute BT.709 limited-range chroma from averaged RGB (0 to 255, not rounded).
fn chroma_u8([rf, gf, bf]: [f64; 3]) -> (u8, u8) {
    let yprime = 0.2126 * rf + 0.7152 * gf + 0.0722 * bf;
    let cb = 128.0 + 224.0 * (bf - yprime) / (1.8556 * 255.0);
    let cr = 128.0 + 224.0 * (rf - yprime) / (1.5748 * 255.0);
    (round_clamp_u8(cb), round_clamp_u8(cr))
}

/// Round a floating-point value and clamp it to u8.
fn round_clamp_u8(value: f64) -> u8 {
    let rounded = value.round();
    if rounded <= 0.0 {
        return 0;
    }
    if rounded >= 255.0 {
        return 255;
    }
    // In range 1..=254 after the checks above, so the conversion is exact.
    rounded as u8
}

/// Write an access-unit index file, as [`read_h264_index`] reads it: an encoded stream's, or one demuxed as it is.
pub fn write_h264_index(path: &Path, units: &[AccessUnit]) -> Result<(), TranscodeError> {
    let file = File::create(path).map_err(|error| io_error(path, error))?;
    let mut writer = BufWriter::new(file);
    writer
        .write_all(MAGIC)
        .map_err(|error| io_error(path, error))?;
    let count = u32::try_from(units.len())
        .map_err(|_| TranscodeError::Unsupported("too many access units".to_string()))?;
    writer
        .write_all(&count.to_le_bytes())
        .map_err(|error| io_error(path, error))?;
    for unit in units {
        write_index_entry(&mut writer, unit).map_err(|error| io_error(path, error))?;
    }
    writer.flush().map_err(|error| io_error(path, error))?;
    Ok(())
}

/// Write one index entry.
fn write_index_entry<W: Write>(writer: &mut W, unit: &AccessUnit) -> std::io::Result<()> {
    writer.write_all(&unit.offset.to_le_bytes())?;
    writer.write_all(&unit.len.to_le_bytes())?;
    writer.write_all(&unit.pts.to_le_bytes())?;
    writer.write_all(&unit.dts.to_le_bytes())?;
    writer.write_all(&[u8::from(unit.keyframe)])?;
    Ok(())
}

/// Parse one index entry.
fn parse_entry(entry: &[u8]) -> Result<AccessUnit, TranscodeError> {
    let offset = read_u64_at(entry, 0)?;
    let len = read_u32_at(entry, 8)?;
    let pts = read_i64_at(entry, 12)?;
    let dts = read_i64_at(entry, 20)?;
    let key = entry
        .get(28)
        .copied()
        .ok_or_else(|| TranscodeError::Unsupported("index entry is truncated".to_string()))?;
    Ok(AccessUnit {
        offset,
        len,
        pts,
        dts,
        keyframe: key != 0,
    })
}

/// Read a little-endian u64 at a byte offset.
fn read_u64_at(bytes: &[u8], start: usize) -> Result<u64, TranscodeError> {
    let end = start
        .checked_add(8)
        .ok_or_else(|| TranscodeError::Unsupported("index offset overflow".to_string()))?;
    let slice = bytes
        .get(start..end)
        .ok_or_else(|| TranscodeError::Unsupported("index entry is truncated".to_string()))?;
    let array = <[u8; 8]>::try_from(slice)
        .map_err(|_| TranscodeError::Unsupported("index entry is truncated".to_string()))?;
    Ok(u64::from_le_bytes(array))
}

/// Read a little-endian u32 at a byte offset.
fn read_u32_at(bytes: &[u8], start: usize) -> Result<u32, TranscodeError> {
    let end = start
        .checked_add(4)
        .ok_or_else(|| TranscodeError::Unsupported("index offset overflow".to_string()))?;
    let slice = bytes
        .get(start..end)
        .ok_or_else(|| TranscodeError::Unsupported("index entry is truncated".to_string()))?;
    let array = <[u8; 4]>::try_from(slice)
        .map_err(|_| TranscodeError::Unsupported("index entry is truncated".to_string()))?;
    Ok(u32::from_le_bytes(array))
}

/// Read a little-endian i64 at a byte offset.
fn read_i64_at(bytes: &[u8], start: usize) -> Result<i64, TranscodeError> {
    let end = start
        .checked_add(8)
        .ok_or_else(|| TranscodeError::Unsupported("index offset overflow".to_string()))?;
    let slice = bytes
        .get(start..end)
        .ok_or_else(|| TranscodeError::Unsupported("index entry is truncated".to_string()))?;
    let array = <[u8; 8]>::try_from(slice)
        .map_err(|_| TranscodeError::Unsupported("index entry is truncated".to_string()))?;
    Ok(i64::from_le_bytes(array))
}

/// Report progress every ten frames.
fn report_progress(progress: &mut dyn FnMut(f32), index: u64, frames: u64) {
    let done = index.checked_add(1).unwrap_or(frames);
    if done == 0 || !done.is_multiple_of(PROGRESS_INTERVAL) {
        return;
    }
    progress(progress_fraction(done, frames));
}

/// Compute a clamped progress fraction.
fn progress_fraction(done: u64, frames: u64) -> f32 {
    if frames == 0 {
        return 1.0;
    }
    let done_f = f64::from(u32::try_from(done).unwrap_or(u32::MAX));
    let frames_f = f64::from(u32::try_from(frames).unwrap_or(u32::MAX));
    let fraction = if frames_f == 0.0 {
        1.0
    } else {
        done_f / frames_f
    };
    fraction.clamp(0.0, 1.0) as f32
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

    use super::{
        AccessUnit, HdOptions, VideoFrame, YuvPlanes, chroma_u8, direct_planes, fill_chroma_on,
        fill_chroma_reference, fill_luma_on, fill_luma_reference, frame_count, moment_planes,
        plane_planes, read_h264_index, render_rgb_frame, rgb_to_yuv, rgb_to_yuv_as, scaled_planes,
        second_pass_mean, target_geometry, write_h264_index,
    };
    use super::{GpuScale, gpu_fields, gpu_scale, half_frame};
    use crate::plane_colour::plane_picture;

    /// [`direct_planes`] of `frame`'s own planes (`None`: not taken, or not filling the stream's frame).
    fn direct(frame: &VideoFrame, options: &HdOptions) -> Option<YuvPlanes> {
        direct_planes(plane_picture(frame)?, frame, options).ok()
    }

    /// [`scaled_planes`] of `frame`'s own planes, the bars black at 16.
    fn scaled(frame: &VideoFrame, options: &HdOptions) -> Option<YuvPlanes> {
        scaled_planes(
            &plane_picture(frame)?,
            frame,
            options,
            (16, false, super::Shrink::Sharp),
        )
    }

    /// A decoded 8-bit Y'CbCr picture of `width` x `height` with chroma `chroma`, its samples counting up.
    fn yuv_frame(
        (width, height): (u32, u32),
        chroma: filmcraft_frame::Chroma,
        color: filmcraft_color::ColorInfo,
        par: (u32, u32),
    ) -> filmcraft_frame::VideoFrame {
        let (w, h) = (width as usize, height as usize);
        let (cw, ch) = match chroma {
            filmcraft_frame::Chroma::C420 => (w / 2, h / 2),
            filmcraft_frame::Chroma::C422 => (w / 2, h),
            filmcraft_frame::Chroma::C444 => (w, h),
        };
        let plane = |len: usize, seed: usize| {
            std::sync::Arc::new(
                (0..len)
                    .map(|i| ((i * 7 + seed) % 220 + 16) as u8)
                    .collect(),
            )
        };
        filmcraft_frame::VideoFrame {
            width,
            height,
            data: filmcraft_frame::PixelData::Yuv8 {
                planes: [plane(w * h, 0), plane(cw * ch, 3), plane(cw * ch, 5)],
                chroma,
                alpha: None,
            },
            color,
            par,
            pts: filmcraft_time::Tick(0),
        }
    }

    fn options_of(width: u32, height: u32) -> HdOptions {
        HdOptions {
            width,
            height,
            fps_num: 24000,
            fps_den: 1001,
            target_kbps: 15_000,
            max_kbps: 40_000,
            codec: super::HdCodec::H264,
            quality: crate::BEST_QUALITY,
            rendering: crate::Rendering::default(),
            mode: crate::RateMode::Vbr,
            interlaced: false,
            wide: false,
        }
    }

    /// M12.47: the hardware's second pass corrects its average by how far the first pass's size came from the target,
    /// only when it was over by more than 2 % or under by 2 % to 30 %, within half and one and a half times, under
    /// nine tenths of the peak.
    #[test]
    fn the_second_hardware_pass_corrects_the_average_by_the_first_size() {
        let (mean, max) = (13_500_000, 40_000_000);
        // Within 2 %: the first pass is kept.
        assert_eq!(second_pass_mean(mean, max, 1000, 1000), None);
        assert_eq!(second_pass_mean(mean, max, 1000, 1015), None);
        assert_eq!(second_pass_mean(mean, max, 1000, 985), None);
        // Over: less (10 % over -> 1000 / 1100 of the average).
        assert_eq!(second_pass_mean(mean, max, 1000, 1100), Some(12_272_727));
        // Under by 2 % to 30 %: more.
        assert_eq!(second_pass_mean(mean, max, 1000, 900), Some(15_000_000));
        // Further under: an easy video, kept.
        assert_eq!(second_pass_mean(mean, max, 1000, 600), None);
        // Far over: at most halved.
        assert_eq!(second_pass_mean(mean, max, 1000, 5000), Some(6_750_000));
        // Never over nine tenths of the peak.
        assert_eq!(
            second_pass_mean(30_000_000, max, 1000, 800),
            Some(36_000_000)
        );
        // Nothing written or no target: nothing to correct.
        assert_eq!(second_pass_mean(mean, max, 1000, 0), None);
        assert_eq!(second_pass_mean(mean, max, 0, 1000), None);
    }

    /// M12.69: an interlaced source goes on the card as the processor's path makes it: fields that stay apart at their
    /// own lines as decoded (M12.60), at other lines woven from their moments, fields that do not stay apart one moment
    /// a picture (both upright and in BT.709 only); a progressive source as it is.
    #[test]
    fn interlaced_sources_go_on_the_card_as_moments_of_their_fields() {
        let (top, bottom) = (Some(true), Some(false));
        // Progressive: as it is, turned or converted too.
        for upright in [true, false] {
            assert_eq!(
                gpu_fields((false, None), (false, upright, true)),
                Some((false, None))
            );
        }
        // Fields kept apart at their own lines (1080i into 1080i): woven as decoded; turned: not on the card.
        assert_eq!(
            gpu_fields((true, top), (true, true, false)),
            Some((true, None))
        );
        assert_eq!(
            gpu_fields((true, top), (true, true, true)),
            Some((true, None))
        );
        assert_eq!(gpu_fields((true, top), (true, false, false)), None);
        // At other lines (1080i onto a 480i or 576i disc): woven from their moments, in the source's order.
        assert_eq!(
            gpu_fields((true, bottom), (false, true, false)),
            Some((true, bottom))
        );
        assert_eq!(gpu_fields((true, top), (false, true, true)), None);
        assert_eq!(gpu_fields((true, top), (false, false, false)), None);
        // Not kept apart (a progressive disc, another rate): one moment a picture.
        assert_eq!(
            gpu_fields((false, top), (true, true, false)),
            Some((false, top))
        );
        assert_eq!(
            gpu_fields((false, bottom), (false, true, false)),
            Some((false, bottom))
        );
        assert_eq!(gpu_fields((false, top), (true, true, true)), None);
        assert_eq!(gpu_fields((false, top), (true, false, false)), None);
        // Half a frame: 29.97 and 25 frames a second; none for a rate of no frames.
        let rate = |num, den| filmcraft_time::FrameRate { num, den };
        assert_eq!(half_frame(rate(30_000, 1001)), Some(166_833));
        assert_eq!(half_frame(rate(25, 1)), Some(200_000));
        assert_eq!(half_frame(rate(0, 1)), None);
        assert_eq!(half_frame(rate(25, 0)), None);
        assert_eq!(half_frame(rate(-25, 1)), None);
    }

    /// M12.70: a picture of another size than its place is scaled on the card by the processor's path's filters (a
    /// progressive one by its sharper one, fields by theirs); one of its place's size is left as it is, one of an odd
    /// size to the decoder; the moments of fields woven into a frame are always scaled, or go another way.
    #[test]
    fn the_cards_pictures_are_scaled_by_the_processors_filters() {
        let (hd, small, odd) = ((1920, 1080), (1280, 720), (1919, 1080));
        let progressive = (false, false);
        for (shown, placed) in [(hd, small), ((3840, 2160), small), (small, hd)] {
            let given = gpu_scale(shown, placed, progressive).unwrap();
            assert_eq!(given, GpuScale::new(shown, placed, false));
            assert!(given.is_some());
        }
        assert_eq!(gpu_scale(hd, hd, progressive), Some(None));
        assert_eq!(gpu_scale(odd, small, progressive), Some(None));
        // Fields that stay apart at their own lines (1440 x 1080 to 1920 x 1080).
        let wider = gpu_scale((1440, 1080), hd, (true, false)).unwrap();
        assert_eq!(wider, GpuScale::new((1440, 1080), hd, true));
        // Their moments: one a picture, or woven.
        assert_eq!(gpu_scale(hd, hd, (false, true)), Some(None));
        assert!(gpu_scale(hd, hd, (true, true)).unwrap().is_some());
        assert_eq!(gpu_scale(odd, small, (false, true)), None);
    }

    /// M12.69: the taps the card's scaler gets for 1080i made 720p and 576i are the processor's, the same number for
    /// every sample, each within the source; at the picture's own size each sample is itself.
    #[test]
    fn the_cards_taps_are_the_processors() {
        use crate::resample::{Samples, Shrink};
        for (shown, area, fields) in [
            ((1920, 1080), (1280, 720), false),
            ((1440, 1080), (720, 576), true),
            ((720, 480), (1440, 1080), false),
            ((1920, 1080), (1920, 1080), false),
        ] {
            let scale = GpuScale::new(shown, area, fields).unwrap();
            let shrink = if fields { Shrink::Whole } else { Shrink::Sharp };
            let [across, down] = &scale.luma;
            let [chroma_across, chroma_down] = &scale.chroma;
            let pixels = Samples::Pixels;
            for (table, source, out, samples) in [
                (across, shown.0, area.0, pixels),
                (down, shown.1, area.1, pixels),
                (chroma_across, shown.0 / 2, area.0 / 2, Samples::Chroma),
                (chroma_down, shown.1 / 2, area.1 / 2, pixels),
            ] {
                let (source, out) = (source as usize, out as usize);
                let count = table.count as usize;
                let taps = crate::resample::line_taps(
                    (source, out),
                    samples,
                    crate::resample::Enlarge::Lanczos,
                    shrink,
                );
                assert_eq!(table.first.len(), out);
                assert_eq!(table.weights.len(), out * count);
                if source == out {
                    assert_eq!(count, 1);
                }
                for (index, taps) in taps.iter().enumerate() {
                    let first = table.first[index] as usize;
                    assert!(first + count <= source);
                    // Weight by weight of the source's samples, the same.
                    for sample in 0..source {
                        let given = sample
                            .checked_sub(first)
                            .filter(|at| *at < count)
                            .map_or(0, |at| table.weights[index * count + at]);
                        let wanted = sample
                            .checked_sub(taps.first)
                            .and_then(|at| taps.weights.get(at).copied())
                            .unwrap_or(0);
                        assert_eq!(given, wanted, "{source} -> {out}: {index}, {sample}");
                    }
                }
            }
        }
        for (shown, area) in [((0, 1080), (1280, 720)), ((1919, 1080), (1280, 720))] {
            assert!(GpuScale::new(shown, area, false).is_none(), "{shown:?}");
        }
    }

    /// M12.49: a decoded BT.709 picture of another size is scaled in its planes: a flat colour stays that colour, a
    /// 4:3 picture in a 16:9 frame gets black bars (16, 128, 128) at the sides, and the luma comes out within 2 of the
    /// RGB path's; an odd place in the frame goes through RGB. M12.50: so does a BT.601 picture, its colours moved.
    #[test]
    fn a_picture_of_another_size_is_scaled_in_its_planes() {
        use filmcraft_color::{ColorInfo, Matrix};
        use filmcraft_frame::{Chroma, PixelData, VideoFrame};
        let hd = ColorInfo::default();
        let flat = |(width, height): (u32, u32), [y, u, v]: [u8; 3]| {
            let (w, h) = (width as usize, height as usize);
            VideoFrame {
                width,
                height,
                data: PixelData::Yuv8 {
                    planes: [
                        std::sync::Arc::new(vec![y; w * h]),
                        std::sync::Arc::new(vec![u; w * h / 4]),
                        std::sync::Arc::new(vec![v; w * h / 4]),
                    ],
                    chroma: Chroma::C420,
                    alpha: None,
                },
                color: hd,
                par: (1, 1),
                pts: filmcraft_time::Tick(0),
            }
        };
        // Half each way (as 3840x2160 to 1920x1080) and twice (as larger): a flat colour stays flat.
        for (from, into) in [((64, 36), (32, 18)), ((32, 18), (64, 36))] {
            for max_quality in [false, true] {
                let options = HdOptions {
                    rendering: crate::Rendering {
                        max_quality,
                        frame_blend: false,
                    },
                    ..options_of(into.0, into.1)
                };
                let planes = scaled(&flat(from, [100, 90, 150]), &options)
                    .unwrap_or_else(|| panic!("{from:?} -> {into:?} not scaled in its planes"));
                assert!(planes.y.iter().all(|value| *value == 100), "{from:?}");
                assert!(planes.u.iter().all(|value| *value == 90));
                assert!(planes.v.iter().all(|value| *value == 150));
            }
        }
        // A 4:3 picture in a 16:9 frame: black bars at the sides, the picture between them.
        let planes = scaled(&flat((64, 48), [100, 90, 150]), &options_of(64, 36)).unwrap();
        let row: Vec<u8> = planes.y[..64].to_vec();
        assert_eq!(row[0], 16);
        assert_eq!(row[63], 16);
        assert_eq!(row[32], 100);
        assert_eq!(planes.u[0], 128);
        assert_eq!(planes.u[16], 90);
        // A gradient: the luma within 2 of what the RGB path makes.
        let (w, h) = (64_usize, 36_usize);
        let gradient = VideoFrame {
            data: PixelData::Yuv8 {
                planes: [
                    std::sync::Arc::new((0..w * h).map(|i| (16 + (i % w) * 3) as u8).collect()),
                    std::sync::Arc::new(vec![128; w * h / 4]),
                    std::sync::Arc::new(vec![128; w * h / 4]),
                ],
                chroma: Chroma::C420,
                alpha: None,
            },
            ..flat((64, 36), [0, 0, 0])
        };
        let options = options_of(96, 54);
        let planes = scaled(&gradient, &options).unwrap();
        let rgb = render_rgb_frame(&gradient, &options).unwrap();
        let through_rgb = rgb_to_yuv_as(&rgb, &options, false).unwrap();
        let worst = planes
            .y
            .iter()
            .zip(&through_rgb.y)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        assert!(worst <= 2, "{worst}");
        // BT.601: in the planes too (M12.50); an odd size: through RGB (an odd place in the frame too, until M6.953 made
        // every place even).
        let sd = VideoFrame {
            color: ColorInfo {
                matrix: Matrix::Bt601,
                ..hd
            },
            ..flat((64, 36), [100, 90, 150])
        };
        assert!(plane_planes(&sd, &options_of(32, 18)).is_some());
        assert!(plane_planes(&flat((62, 48), [100, 90, 150]), &options_of(64, 36)).is_some());
        assert!(scaled(&flat((63, 48), [100, 90, 150]), &options_of(64, 36)).is_none());
        assert!(plane_planes(&flat((63, 48), [100, 90, 150]), &options_of(64, 36)).is_none());
    }

    /// M6.662: a still interlaced SD picture made a 1080i stream's picture through its fields' moments is the picture
    /// scaled whole ([`plane_planes`]); one that keeps its height is left to the field-wise scaling.
    #[test]
    fn a_still_interlaced_picture_is_enlarged_whole() {
        use filmcraft_color::{ColorInfo, Matrix, Range};
        use filmcraft_frame::Chroma;
        let sd = ColorInfo {
            matrix: Matrix::Bt601,
            range: Range::Limited,
            ..ColorInfo::default()
        };
        let frame = yuv_frame((720, 480), Chroma::C420, sd, (8, 9));
        let options = HdOptions {
            wide: false,
            interlaced: true,
            ..options_of(1920, 1080)
        };
        for top_first in [true, false] {
            let out = moment_planes(&frame, [Some(&frame), Some(&frame)], top_first, &options)
                .expect("the planes take it");
            let whole = plane_planes(&frame, &options).expect("the planes take it");
            assert!(
                out.y == whole.y && out.u == whole.u && out.v == whole.v,
                "top first {top_first}"
            );
        }
        let hd = yuv_frame((1920, 1080), Chroma::C420, ColorInfo::default(), (1, 1));
        assert!(moment_planes(&hd, [Some(&hd), Some(&hd)], true, &options).is_none());
    }

    /// M6.790: an interlaced 4:2:2 picture whose fields stay apart at its own height: each 4:2:0 chroma line has the
    /// colour of its own field, made from the two fields' moments (the colours moved to BT.709 too, the luma taking a
    /// part of them) or, without them, within each field.
    #[test]
    fn an_interlaced_four_two_two_pictures_colours_are_its_fields() {
        use filmcraft_color::{ColorInfo, Matrix, Range};
        use filmcraft_frame::{Chroma, PixelData};
        let sd = ColorInfo {
            matrix: Matrix::Bt601,
            range: Range::Limited,
            ..ColorInfo::default()
        };
        let mut options = HdOptions {
            interlaced: true,
            ..options_of(720, 480)
        };
        options.rendering.max_quality = true;
        let lines = |width: usize, values: [u8; 2]| {
            std::sync::Arc::new((0..width * 480).map(|i| values[i / width % 2]).collect())
        };
        let frame = |color: ColorInfo| VideoFrame {
            data: PixelData::Yuv8 {
                planes: [
                    lines(720, [100, 100]),
                    lines(360, [90, 200]),
                    lines(360, [180, 100]),
                ],
                chroma: Chroma::C422,
                alpha: None,
            },
            ..yuv_frame((720, 480), Chroma::C422, color, (8, 9))
        };
        let moments = [ColorInfo::default(), sd].map(|color| {
            moment_planes(&frame(color), [None, None], true, &options).expect("the planes take it")
        });
        let fields = super::plane_planes_as(
            &frame(ColorInfo::default()),
            &options,
            (true, super::Shrink::Whole),
        )
        .expect("the planes take it");
        for (index, out) in moments.iter().chain([&fields]).enumerate() {
            for (plane, width) in [(&out.y, 720), (&out.u, 360), (&out.v, 360)] {
                let [top, bottom] = [0, 1].map(|first| -> Vec<u8> {
                    let lines = plane.chunks(width).skip(first).step_by(2);
                    lines.flatten().copied().collect()
                });
                assert!(
                    top.iter().all(|s| *s == top[0]) && bottom.iter().all(|s| *s == bottom[0]),
                    "{index}: {:?} {:?}",
                    &top[..2],
                    &bottom[..2]
                );
                assert!(width == 720 || top[0].abs_diff(bottom[0]) > 70, "{index}");
            }
        }
    }

    /// M12.46: a decoded picture that already is the stream's size and colours goes to the encoder as it was decoded
    /// (every sample the same, packed rows); anything that needs scaling or bars is scaled (M12.49), other colours and
    /// 4:2:2 are converted in the planes (M12.50), 4:4:4 too (M12.73), and RGB or planes that do not fit the size are rendered.
    #[test]
    fn a_picture_already_in_the_streams_form_goes_through_untouched() {
        use filmcraft_color::{ColorInfo, Matrix, Range};
        use filmcraft_frame::{Chroma, PixelData};
        let hd = ColorInfo::default();
        assert_eq!((hd.matrix, hd.range), (Matrix::Bt709, Range::Limited));
        let frame = yuv_frame((1920, 1080), Chroma::C420, hd, (1, 1));
        let planes = plane_planes(&frame, &options_of(1920, 1080)).unwrap();
        let PixelData::Yuv8 {
            planes: [y, u, v], ..
        } = &frame.data
        else {
            panic!("a Y'CbCr frame")
        };
        assert_eq!((&planes.y, &planes.u, &planes.v), (&**y, &**u, &**v));
        assert_eq!((planes.y_stride, planes.uv_stride), (1920, 960));
        // A 1280x720 stream too.
        let small = yuv_frame((1280, 720), Chroma::C420, hd, (1, 1));
        assert!(direct(&small, &options_of(1280, 720)).is_some());

        // Another size, or bars (an anamorphic picture's shape): scaled, not as it is.
        assert!(direct(&small, &options_of(1920, 1080)).is_none());
        let anamorphic = yuv_frame((1920, 1080), Chroma::C420, hd, (4, 3));
        assert!(direct(&anamorphic, &options_of(1920, 1080)).is_none());
        // BT.601 and full range: their colours moved; 4:2:2: its chroma lines averaged.
        for color in [
            ColorInfo {
                matrix: Matrix::Bt601,
                ..hd
            },
            ColorInfo {
                range: Range::Full,
                ..hd
            },
        ] {
            let other = yuv_frame((1920, 1080), Chroma::C420, color, (1, 1));
            let planes = plane_planes(&other, &options_of(1920, 1080)).unwrap();
            assert_ne!((&planes.y, &planes.u), (&**y, &**u), "{color:?}");
        }
        let four_two_two = yuv_frame((1920, 1080), Chroma::C422, hd, (1, 1));
        let planes = plane_planes(&four_two_two, &options_of(1920, 1080)).unwrap();
        assert_eq!((planes.u.len(), planes.v.len()), (960 * 540, 960 * 540));
        // An alpha plane that is opaque everywhere changes nothing.
        let mut with_alpha = frame.clone();
        if let PixelData::Yuv8 { alpha, .. } = &mut with_alpha.data {
            *alpha = Some(std::sync::Arc::new(vec![255; 1920 * 1080]));
        }
        let planes = plane_planes(&with_alpha, &options_of(1920, 1080)).unwrap();
        assert_eq!((&planes.y, &planes.u, &planes.v), (&**y, &**u, &**v));
        // 4:4:4: its luma as it is, its chroma made 4:2:0.
        let four_four_four = yuv_frame((1920, 1080), Chroma::C444, hd, (1, 1));
        let planes = plane_planes(&four_four_four, &options_of(1920, 1080)).unwrap();
        assert_eq!(&planes.y, &**y);
        assert_eq!((planes.u.len(), planes.v.len()), (960 * 540, 960 * 540));
        // As RGBA, or with planes that do not fit the size: rendered.
        let rgba = filmcraft_frame::VideoFrame::rgba8(1920, 1080, vec![0; 1920 * 1080 * 4]);
        assert!(plane_planes(&rgba, &options_of(1920, 1080)).is_none());
        let mut short = frame;
        if let PixelData::Yuv8 { planes, .. } = &mut short.data {
            planes[1] = std::sync::Arc::new(vec![128; 10]);
        }
        assert!(plane_planes(&short, &options_of(1920, 1080)).is_none());
    }

    /// M12.50: pictures of other colours, 10 bits and 4:2:2 are made the stream's in their planes much as the RGB
    /// path makes them: BT.601 and full range, as they are, made larger (SD to HD: converted first) and made smaller
    /// (converted after, the bars black), and BT.601 primaries as BT.709's; BT.2020 and HDR still go through RGB.
    #[test]
    fn a_picture_of_other_colours_is_converted_in_its_planes() {
        use filmcraft_color::{ColorInfo, Matrix, Primaries, Range, Transfer};
        use filmcraft_frame::{Chroma, PixelData};
        let hd = ColorInfo::default();
        // Smooth colours across the picture (as in a photographed scene), in the picture's own Y'CbCr.
        let smooth = |(width, height): (u32, u32), chroma: Chroma, color: ColorInfo, bits: u32| {
            let (w, h) = (width as usize, height as usize);
            let (cw, ch) = match chroma {
                Chroma::C420 => (w / 2, h / 2),
                Chroma::C422 => (w / 2, h),
                Chroma::C444 => (w, h),
            };
            // Within R'G'B' at either range and matrix (the RGB path clips what is not).
            let luma: Vec<u32> = (0..w * h)
                .map(|i| (60 + (i % w) * 100 / w + (i / w) * 20 / h) as u32)
                .collect();
            let cb: Vec<u32> = (0..cw * ch)
                .map(|i| (98 + (i % cw) * 60 / cw) as u32)
                .collect();
            let cr: Vec<u32> = (0..cw * ch)
                .map(|i| (158 - (i / cw) * 60 / ch) as u32)
                .collect();
            let data = if bits == 8 {
                let eight = |plane: &[u32]| {
                    std::sync::Arc::new(plane.iter().map(|value| *value as u8).collect::<Vec<u8>>())
                };
                PixelData::Yuv8 {
                    planes: [eight(&luma), eight(&cb), eight(&cr)],
                    chroma,
                    alpha: None,
                }
            } else {
                let wide = |plane: &[u32]| {
                    std::sync::Arc::new(
                        plane
                            .iter()
                            .map(|value| (*value << (bits - 8)) as u16)
                            .collect::<Vec<u16>>(),
                    )
                };
                PixelData::Yuv16 {
                    planes: [wide(&luma), wide(&cb), wide(&cr)],
                    chroma,
                    bits,
                    alpha: None,
                }
            };
            VideoFrame {
                width,
                height,
                data,
                color,
                par: (1, 1),
                pts: filmcraft_time::Tick(0),
            }
        };
        let sd = ColorInfo {
            matrix: Matrix::Bt601,
            ..hd
        };
        let full = ColorInfo {
            range: Range::Full,
            ..hd
        };
        let sd_primaries = ColorInfo {
            primaries: Primaries::Bt601_525,
            ..sd
        };
        let full_sd = ColorInfo {
            range: Range::Full,
            ..sd
        };
        let wide = ColorInfo {
            primaries: Primaries::Bt2020,
            matrix: Matrix::Bt2020Ncl,
            ..hd
        };
        let [hlg, pq] =
            [Transfer::Hlg, Transfer::Pq].map(|transfer| ColorInfo { transfer, ..wide });
        for (size, chroma, color, bits, into) in [
            ((96, 54), Chroma::C420, sd, 8, (96, 54)),
            ((96, 54), Chroma::C420, full, 8, (96, 54)),
            ((96, 54), Chroma::C420, full_sd, 8, (96, 54)),
            ((96, 54), Chroma::C420, sd_primaries, 8, (96, 54)),
            ((96, 54), Chroma::C420, hd, 10, (96, 54)),
            ((96, 54), Chroma::C422, hd, 8, (96, 54)),
            ((96, 54), Chroma::C422, full, 10, (96, 54)),
            // SD made larger (converted first), and a 4:3 picture made smaller into a 16:9 frame (converted after,
            // with bars).
            ((64, 48), Chroma::C420, sd, 8, (192, 108)),
            ((128, 96), Chroma::C420, full, 8, (96, 54)),
            // M12.71: by the table, at the picture's own size first.
            ((96, 54), Chroma::C420, hlg, 10, (96, 54)),
            ((96, 54), Chroma::C422, pq, 10, (96, 54)),
            ((96, 54), Chroma::C444, pq, 12, (96, 54)),
            ((96, 54), Chroma::C420, wide, 8, (96, 54)),
            ((192, 108), Chroma::C420, hlg, 10, (96, 54)),
            ((64, 48), Chroma::C420, pq, 10, (192, 108)),
        ] {
            let frame = smooth(size, chroma, color, bits);
            let options = options_of(into.0, into.1);
            let planes = plane_planes(&frame, &options)
                .unwrap_or_else(|| panic!("{color:?} {chroma:?} {bits} not taken in its planes"));
            let rgb = render_rgb_frame(&frame, &options).unwrap();
            let through_rgb = rgb_to_yuv_as(&rgb, &options, false).unwrap();
            let geometry = target_geometry(
                frame.width,
                frame.height,
                frame.par,
                into.0,
                (into.1, false),
            )
            .unwrap();
            // Bars, where the picture leaves them, are black.
            if geometry.x > 0 {
                assert_eq!((planes.y[0], planes.u[0], planes.v[0]), (16, 128, 128));
            }
            for (name, ours, theirs) in [
                ("luma", &planes.y, &through_rgb.y),
                ("cb", &planes.u, &through_rgb.u),
                ("cr", &planes.v, &through_rgb.v),
            ] {
                // The picture's edges aside (two of its chroma samples, as scaled): the RGB path's chroma there is
                // its own (it does not follow the colours' slope; the planes keep the picture's own chroma).
                let unit = if name == "luma" { 1 } else { 2 };
                let stride = ours.len() / (into.1 as usize / unit);
                let margin = 2
                    * (geometry.width as usize)
                        .div_ceil(size.0 as usize / 2)
                        .max(1);
                let (left, top) = (geometry.x as usize / unit, geometry.y as usize / unit);
                let (right, bottom) = (
                    (geometry.x + geometry.width) as usize / unit,
                    (geometry.y + geometry.height) as usize / unit,
                );
                let inner = |index: usize| {
                    let (x, y) = (index % stride, index / stride);
                    x >= left + margin
                        && y >= top + margin
                        && x + margin < right
                        && y + margin < bottom
                };
                let worst = ours
                    .iter()
                    .zip(theirs.iter())
                    .enumerate()
                    .filter(|(index, _)| inner(*index))
                    .map(|(_, (a, b))| a.abs_diff(*b))
                    .max()
                    .unwrap();
                // (Between a table's points PQ's steep curve is a little off.)
                let most = if color.transfer == Transfer::Pq { 4 } else { 2 };
                assert!(
                    worst <= most,
                    "{color:?} {chroma:?} {bits} {size:?} -> {into:?}: {name} off by {worst}"
                );
            }
        }
    }

    /// M12.41: the colour conversion shared out among threads makes the same planes as the one that went one pixel
    /// at a time, for any number of threads, odd sizes and both chroma line orders (frame and fields).
    #[test]
    fn the_parallel_colour_conversion_matches_the_reference() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 24) as u8
        };
        for (width, height) in [(1, 1), (2, 2), (3, 5), (17, 9), (64, 130), (321, 241)] {
            let rgb: Vec<u8> = (0..width * height * 3).map(|_| next()).collect();
            let mut expected = vec![0; width * height];
            fill_luma_reference(&mut expected, &rgb, width, height).unwrap();
            let size = (width / 2) * (height / 2);
            for workers in [1, 2, 3, 7, 64] {
                let mut luma = vec![0; width * height];
                fill_luma_on(&mut luma, &rgb, (width, height), workers).unwrap();
                assert_eq!(luma, expected, "{width}x{height} on {workers}");
                for fields in [false, true] {
                    let (mut u, mut v) = (vec![0; size], vec![0; size]);
                    fill_chroma_reference(&mut u, &mut v, &rgb, (width, height), fields).unwrap();
                    let (mut cb, mut cr) = (vec![0; size], vec![0; size]);
                    fill_chroma_on((&mut cb, &mut cr), &rgb, (width, height), fields, workers)
                        .unwrap();
                    assert_eq!(
                        (cb, cr),
                        (u, v),
                        "{width}x{height} fields {fields} on {workers}"
                    );
                }
            }
        }
        // A picture shorter than its size says is refused, as before.
        let mut luma = vec![0; 4];
        assert!(fill_luma_on(&mut luma, &[0; 9], (2, 2), 2).is_none());
    }
    use crate::TICKS_PER_SECOND;
    use craft_video::h264::{
        Encoder, EncoderConfig, PacketFormat, Preset, Profile, RateControl, YuvFrame,
    };
    use filmcraft_time::Tick;
    use std::fs;
    use std::path::PathBuf;

    /// Create a temporary file path for tests.
    fn temp_path(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "disccraft_hd_{}_{}_{}.bin",
            name,
            std::process::id(),
            nanos
        ))
    }

    /// Default options for small tests.
    fn test_options(width: u32, height: u32) -> HdOptions {
        HdOptions {
            width,
            height,
            fps_num: 24,
            fps_den: 1,
            target_kbps: 1000,
            max_kbps: 2000,
            codec: super::HdCodec::H264,
            quality: crate::BEST_QUALITY,
            rendering: crate::Rendering::default(),
            mode: crate::RateMode::Vbr,
            interlaced: false,
            wide: false,
        }
    }

    /// 16:9 source fills a 16:9 HD frame.
    #[test]
    fn geometry_16_9_full() {
        let geometry = target_geometry(1280, 720, (1, 1), 1920, (1080, false)).unwrap();
        assert_eq!(
            (geometry.x, geometry.y, geometry.width, geometry.height),
            (0, 0, 1920, 1080)
        );
    }

    /// M12.26: scaled as fields, each output line takes only lines of its own field: a picture whose top field is
    /// white and bottom field black gives white even lines and black odd ones (scaled as a frame, every line is a
    /// grey mix of the two).
    #[test]
    fn fields_are_scaled_each_on_its_own() {
        let (sw, sh) = (64_u32, 108_u32);
        let rgba: Vec<u8> = (0..sh)
            .flat_map(|row| {
                let value = if row % 2 == 0 { 255 } else { 0 };
                (0..sw).flat_map(move |_| [value, value, value, 255])
            })
            .collect();
        let fields =
            super::render_rgb_fields_at(&rgba, (sw, sh), (0, 0, 32, 48), (32, 48)).unwrap();
        let frame = super::render_rgb_at(&rgba, (sw, sh), (0, 0, 32, 48), (32, 48)).unwrap();
        for row in 0..48_usize {
            let value = fields[row * 32 * 3];
            if row % 2 == 0 {
                assert_eq!(value, 255, "row {row}");
            } else {
                assert_eq!(value, 0, "row {row}");
            }
        }
        assert!(
            (1..47).any(|row: usize| (20..235).contains(&frame[row * 32 * 3])),
            "scaled as a frame, the fields mix"
        );
        // A letterboxed picture starting on an odd line: the lines keep their field.
        let boxed = super::render_rgb_fields_at(&rgba, (sw, sh), (0, 7, 32, 33), (32, 48)).unwrap();
        for row in 7..40_usize {
            let expected = if row % 2 == 0 { 255 } else { 0 };
            assert_eq!(boxed[row * 32 * 3], expected, "boxed row {row}");
        }
    }

    /// M6.393: HDV's 1440 x 1080 is shown 16:9: a 16:9 source fills it, a 4:3 one is pillarboxed to 1080 pixels
    /// (1440 shown).
    #[test]
    fn geometry_of_the_hdv_frame() {
        let full = target_geometry(1920, 1080, (1, 1), 1440, (1080, false)).unwrap();
        assert_eq!(
            (full.x, full.y, full.width, full.height),
            (0, 0, 1440, 1080)
        );
        let boxed = target_geometry(640, 480, (1, 1), 1440, (1080, false)).unwrap();
        assert_eq!(
            (boxed.x, boxed.y, boxed.width, boxed.height),
            (180, 0, 1080, 1080)
        );
    }

    /// 4:3 source is pillarboxed in a 16:9 HD frame.
    #[test]
    fn geometry_4_3_pillarbox() {
        let geometry = target_geometry(640, 480, (1, 1), 1920, (1080, false)).unwrap();
        assert_eq!(
            (geometry.x, geometry.y, geometry.width, geometry.height),
            (240, 0, 1440, 1080)
        );
    }

    /// M6.953: whatever the picture's shape, its sides are on whole samples of the colour, and it is made from the decoded
    /// planes: a film of 2.4:1 or 1.85:1, a phone's upright video, a shape a hair off the frame's (which fills it), and a
    /// picture as wide as the frame, which keeps its lines (820 of 818 would have scaled them all).
    #[test]
    fn a_picture_between_bars_is_made_from_its_planes() {
        use filmcraft_color::ColorInfo;
        use filmcraft_frame::{Chroma, PixelData, VideoFrame};
        use std::sync::Arc;
        for ((width, height), output, place) in [
            ((1280, 534), 1920, (0, 140, 1920, 800)),
            ((1998, 1080), 1920, (0, 22, 1920, 1036)),
            ((1080, 1920), 1920, (656, 0, 608, 1080)),
            ((1366, 768), 1920, (0, 0, 1920, 1080)),
            ((1920, 818), 1920, (0, 130, 1920, 818)),
            ((1280, 534), 1440, (0, 140, 1440, 800)),
            ((640, 480), 1440, (180, 0, 1080, 1080)),
        ] {
            let g = target_geometry(width, height, (1, 1), output, (1080, false)).unwrap();
            let name = format!("{width} x {height} on {output}");
            assert_eq!((g.x, g.y, g.width, g.height), place, "{name}");
            let (w, h) = (width as usize, height as usize);
            let frame = VideoFrame {
                width,
                height,
                data: PixelData::Yuv8 {
                    planes: [
                        Arc::new(vec![128; w * h]),
                        Arc::new(vec![128; w * h / 4]),
                        Arc::new(vec![128; w * h / 4]),
                    ],
                    chroma: Chroma::C420,
                    alpha: None,
                },
                color: ColorInfo::default(),
                par: (1, 1),
                pts: filmcraft_time::Tick(0),
            };
            let planes = super::plane_planes(&frame, &test_options(output, 1080));
            assert!(planes.is_some(), "{name} through RGB");
        }
    }

    /// Anamorphic DVD 16:9 source fills HD width.
    #[test]
    fn geometry_dvd_16_9_full_width() {
        let geometry = target_geometry(720, 480, (40, 33), 1920, (1080, false)).unwrap();
        assert_eq!(geometry.width, 1920);
        assert!(geometry.height >= 1050 && geometry.height <= 1080);
    }

    /// White RGB maps to BT.709 limited-range white.
    #[test]
    fn yuv_white() {
        let rgb = vec![255u8; 2 * 2 * 3];
        let planes = rgb_to_yuv(&rgb, &test_options(2, 2)).unwrap();
        assert_eq!(planes.y[0], 235);
        assert_eq!(planes.u[0], 128);
        assert_eq!(planes.v[0], 128);
    }

    /// Black RGB maps to BT.709 limited-range black.
    #[test]
    fn yuv_black() {
        let rgb = vec![0u8; 2 * 2 * 3];
        let planes = rgb_to_yuv(&rgb, &test_options(2, 2)).unwrap();
        assert_eq!(planes.y[0], 16);
        assert_eq!(planes.u[0], 128);
        assert_eq!(planes.v[0], 128);
    }

    /// M12.37: the chroma of an interlaced frame whose fields stay apart is subsampled within each field: with the
    /// top field red and the bottom field blue, the chroma lines alternate red and blue, where whole frames mix
    /// them into one purple.
    #[test]
    fn yuv_of_fields_keeps_each_fields_colour() {
        let (width, height) = (4, 8);
        let rgb: Vec<u8> = (0..width * height)
            .flat_map(|index| {
                if (index / width) % 2 == 0 {
                    [255, 0, 0]
                } else {
                    [0, 0, 255]
                }
            })
            .collect();
        let options = test_options(4, 8);
        let fields = rgb_to_yuv_as(&rgb, &options, true).unwrap();
        let (red, blue) = (chroma_u8([255.0, 0.0, 0.0]), chroma_u8([0.0, 0.0, 255.0]));
        for line in 0..4 {
            let expected = if line % 2 == 0 { red } else { blue };
            assert_eq!(
                (fields.u[line * 2], fields.v[line * 2]),
                expected,
                "line {line}"
            );
        }
        let frames = rgb_to_yuv(&rgb, &options).unwrap();
        assert!((0..4).all(|line| (frames.u[line * 2], frames.v[line * 2]) != red));
    }

    /// Index round-trips through write and read.
    #[test]
    fn index_round_trip() {
        let path = temp_path("index");
        let units = vec![
            AccessUnit {
                offset: 0,
                len: 10,
                pts: 0,
                dts: -1,
                keyframe: true,
            },
            AccessUnit {
                offset: 10,
                len: 20,
                pts: 3750,
                dts: 0,
                keyframe: false,
            },
        ];
        write_h264_index(&path, &units).unwrap();
        let read = read_h264_index(&path).unwrap();
        assert_eq!(read, units);
        let _ = fs::remove_file(&path);
    }

    /// M6.997: a length the file does not have is an error, and nothing that long is asked for.
    #[test]
    fn a_unit_is_read_up_to_the_end_of_the_file() {
        let dir = disccraft_test_support::TempDir::new("hd-unit").unwrap();
        let path = dir.path().join("es.264");
        std::fs::write(&path, b"0123456789").unwrap();
        let mut file = std::fs::File::open(&path).unwrap();
        assert_eq!(super::read_unit(&mut file, 2, 3).unwrap(), b"234");
        assert_eq!(super::read_unit(&mut file, 9, 0).unwrap(), b"");
        // Lengths a damaged index has.
        for (offset, len) in [(0, 11), (5, u32::MAX), (1 << 40, 1)] {
            let error = super::read_unit(&mut file, offset, len).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof, "{error}");
        }
    }

    /// Truncated index files are rejected.
    #[test]
    fn index_truncated() {
        let path = temp_path("truncated");
        let units = vec![AccessUnit {
            offset: 0,
            len: 1,
            pts: 0,
            dts: 0,
            keyframe: true,
        }];
        write_h264_index(&path, &units).unwrap();
        let bytes = fs::read(&path).unwrap();
        fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
        let error = read_h264_index(&path).unwrap_err();
        assert!(matches!(error, crate::TranscodeError::Unsupported(_)));
        let _ = fs::remove_file(&path);
    }

    /// Six seconds at 24000/1001 yields 144 frames (143.86, the nearest).
    #[test]
    fn a_range_is_cut_to_the_source() {
        let total = Tick(10 * TICKS_PER_SECOND);
        let at = |seconds: i64| Tick(seconds * TICKS_PER_SECOND);
        assert_eq!(
            super::source_range(total, (Tick(0), None)),
            (Tick(0), total)
        );
        assert_eq!(
            super::source_range(total, (at(2), Some(at(5)))),
            (at(2), at(3))
        );
        assert_eq!(
            super::source_range(total, (at(8), Some(at(20)))),
            (at(8), at(2))
        );
        assert_eq!(super::source_range(total, (at(12), None)), (total, Tick(0)));
        assert_eq!(
            super::source_range(total, (at(5), Some(at(3)))),
            (at(5), Tick(0))
        );
    }

    /// Six seconds at 23.976 are 144 frames.
    #[test]
    fn frame_count_six_seconds() {
        let ticks = 6 * TICKS_PER_SECOND;
        let options = HdOptions {
            width: 1920,
            height: 1080,
            fps_num: 24000,
            fps_den: 1001,
            target_kbps: 1000,
            max_kbps: 2000,
            codec: super::HdCodec::H264,
            quality: crate::BEST_QUALITY,
            rendering: crate::Rendering::default(),
            mode: crate::RateMode::Vbr,
            interlaced: false,
            wide: false,
        };
        assert_eq!(frame_count(Tick(ticks), &options).unwrap(), 144);
    }

    /// Direct encoder smoke test produces at least one keyframe.
    #[test]
    fn encoder_produces_keyframe() {
        let mut config = EncoderConfig::new(64, 64, 24, 1);
        config.profile = Profile::High;
        config.preset = Preset::Balanced;
        config.rate = RateControl::Vbr {
            target_kbps: 1000,
            max_kbps: 2000,
        };
        config.keyint = 24;
        config.bframes = 2;
        config.slices = 4;
        config.aud = true;
        config.level = Some(41);
        config.format = PacketFormat::AnnexB;

        let mut encoder = Encoder::new(config).unwrap();
        let y = vec![16u8; 64 * 64];
        let u = vec![128u8; 32 * 32];
        let v = vec![128u8; 32 * 32];
        let mut keyframes = 0;

        for pts in 0i64..3 {
            let frame = YuvFrame {
                y: &y,
                u: &u,
                v: &v,
                y_stride: 64,
                uv_stride: 32,
            };
            let packets = encoder.encode(&frame, pts).unwrap();
            for packet in packets {
                if packet.keyframe {
                    keyframes += 1;
                }
            }
        }
        for packet in encoder.flush() {
            if packet.keyframe {
                keyframes += 1;
            }
        }
        assert!(keyframes >= 1);
    }

    fn mpeg2_options(fps_num: u32, fps_den: u32) -> HdOptions {
        HdOptions {
            width: 1920,
            height: 1080,
            fps_num,
            fps_den,
            target_kbps: 25_000,
            max_kbps: 35_000,
            codec: super::HdCodec::Mpeg2,
            quality: crate::BEST_QUALITY,
            rendering: crate::Rendering::default(),
            mode: crate::RateMode::Vbr,
            interlaced: false,
            wide: false,
        }
    }

    /// M6.889: a Blu-ray's MPEG-2 GOPs are an I picture and whole B B P groups, as many as stay under a second.
    #[test]
    fn mpeg2_gops_stay_under_a_second() {
        for (num, den, (width, height), gop) in [
            (24_000, 1001, (1920, 1080), 22),
            (24, 1, (1280, 720), 22),
            (25, 1, (1920, 1080), 22),
            (30_000, 1001, (1440, 1080), 28),
            (50, 1, (1280, 720), 49),
            (60_000, 1001, (1280, 720), 58),
        ] {
            let options = HdOptions {
                width,
                height,
                ..mpeg2_options(num, den)
            };
            let (config, _) = super::mpeg2_config(&options).unwrap();
            assert_eq!(config.gop_size, gop, "{num}/{den}");
        }
    }

    /// M10.14: with the MPEG-2 codec the pictures become an MP@HL sequence, one access unit a picture, a key frame
    /// where a GOP starts with its sequence header. M12.33: in decoding order, two B pictures between the reference
    /// pictures (each shown at its place, decoded a frame before its place in decoding order).
    #[test]
    fn mpeg2_frames_are_one_unit_a_picture() {
        let options = mpeg2_options(25, 1);
        let mut frames = super::H264Frames::new(&options).unwrap();
        let mut rgb = vec![40_u8; 1920 * 1080 * 3];
        for index in 0..23_usize {
            // Something moves, so the P pictures are not empty.
            for value in rgb.iter_mut().skip(index * 3000).take(3000) {
                *value = 200;
            }
            frames.push_rgb(&rgb).unwrap();
        }
        let (data, units) = frames.finish().unwrap();
        assert_eq!(units.len(), 23);
        // I0 P3 B1 B2 P6 B4 B5 ... P21 B19 B20 (M6.889: a closed GOP of 22), and I22.
        let mut shown = vec![0];
        shown.extend((1..8).flat_map(|group| [3 * group, 3 * group - 2, 3 * group - 1]));
        shown.push(22);
        for (index, (unit, place)) in units.iter().zip(shown).enumerate() {
            // 25 frames a second: 3600 ticks of 90 kHz a frame.
            assert_eq!(unit.pts, place * 3600, "unit {index}");
            assert_eq!(unit.dts, (index as i64 - 1) * 3600, "unit {index}");
            assert!(unit.dts <= unit.pts);
            assert_eq!(unit.keyframe, place % 22 == 0, "unit {index}");
            let start = unit.offset as usize;
            let bytes = &data[start..start + unit.len as usize];
            let expected: &[u8] = if unit.keyframe {
                // Sequence header: 1920 x 1080, 16:9, 25 frames a second.
                &[0, 0, 1, 0xB3, 0x78, 0x04, 0x38, 0x33]
            } else {
                &[0, 0, 1, 0x00]
            };
            assert!(bytes.starts_with(expected), "unit {index}");
        }
        assert_eq!(
            units.last().map(|unit| unit.offset + u64::from(unit.len)),
            Some(data.len() as u64)
        );
    }

    /// M6.875: an H.264 GOP on each slide's first frame, whatever lies between them, with every frame's time in its
    /// place. A start right after another one is left out (two IDR pictures in a row).
    #[test]
    fn h264_frames_start_a_gop_on_each_slide() {
        let options = super::HdOptions {
            width: 320,
            height: 180,
            target_kbps: 2_000,
            max_kbps: 4_000,
            codec: super::HdCodec::H264,
            ..mpeg2_options(24_000, 1001)
        };
        for fields in [None, Some(true)] {
            let options = super::HdOptions {
                interlaced: fields.is_some(),
                height: if fields.is_some() { 192 } else { 180 },
                ..options.clone()
            };
            let mut frames = super::H264Frames::of_fields(&options, fields).unwrap();
            frames.set_gop_starts(&[0, 1, 16, 19, 52, 53]).unwrap();
            let size = options.width as usize * options.height as usize * 3;
            for index in 0..80_usize {
                let rgb: Vec<u8> = (0..size).map(|at| (at / 7 + index * 5) as u8).collect();
                frames.push_rgb(&rgb).unwrap();
            }
            let (data, units) = frames.finish().unwrap();
            assert!(
                data.starts_with(&[0, 0, 0, 1, 9]),
                "an access unit delimiter"
            );
            let at = |frame: i64| super::frame_time_to_90k(frame, &options).unwrap();
            let mut times: Vec<i64> = units.iter().map(|unit| unit.pts).collect();
            times.sort_unstable();
            assert_eq!(times, (0..80).map(at).collect::<Vec<_>>());
            let keys: Vec<i64> = units
                .iter()
                .filter(|unit| unit.keyframe)
                .map(|unit| unit.pts)
                .collect();
            assert_eq!(keys, [0, 16, 19, 43, 52, 76].map(at));
            for pair in units.windows(2) {
                assert!(pair[0].dts < pair[1].dts, "{pair:?}");
                assert_eq!(pair[0].offset + u64::from(pair[0].len), pair[1].offset);
            }
            assert!(units.iter().all(|unit| unit.dts <= unit.pts));
        }
    }

    #[test]
    fn mpeg2_still_is_one_sequence_with_its_end() {
        let options = mpeg2_options(30_000, 1001);
        let rgb = vec![90_u8; 1920 * 1080 * 3];
        let data = super::encode_h264_still(&rgb, &options).unwrap();
        assert!(data.starts_with(&[0, 0, 1, 0xB3, 0x78, 0x04, 0x38, 0x34]));
        assert!(data.ends_with(&[0, 0, 1, 0xB7]));
        // One picture.
        let pictures = data.windows(4).filter(|w| *w == [0, 0, 1, 0]).count();
        assert_eq!(pictures, 1);
    }

    /// M10.39: MPEG-2 for the progressive formats too, as progressive sequences at their rates; only a Blu-ray's
    /// formats (not 720 lines at 25, nor 1080 at 59.94 frames).
    #[test]
    fn mpeg2_is_a_blu_rays_formats() {
        for (options, code) in [
            (mpeg2_options(24_000, 1001), 1),
            (mpeg2_options(24, 1), 2),
            (
                HdOptions {
                    width: 1280,
                    height: 720,
                    ..mpeg2_options(60_000, 1001)
                },
                7,
            ),
            (
                HdOptions {
                    width: 1280,
                    height: 720,
                    ..mpeg2_options(50, 1)
                },
                6,
            ),
            (
                HdOptions {
                    width: 1440,
                    ..mpeg2_options(24_000, 1001)
                },
                1,
            ),
        ] {
            let rgb = vec![90_u8; options.width as usize * options.height as usize * 3];
            let data = super::encode_h264_still(&rgb, &options).unwrap();
            assert_eq!(data[7] & 0x0F, code, "{options:?}");
            // The sequence extension (after the sequence header and, since M6.739, its non-intra matrix):
            // progressive_sequence.
            let extension = data.windows(4).position(|w| w == [0, 0, 1, 0xB5]).unwrap();
            assert_eq!(extension, 76, "{options:?}");
            assert_eq!(data[extension + 5] & 0x08, 0x08, "{options:?}");
        }
        for options in [
            HdOptions {
                width: 1280,
                height: 720,
                ..mpeg2_options(25, 1)
            },
            mpeg2_options(60_000, 1001),
            mpeg2_options(50, 1),
        ] {
            assert!(super::H264Frames::new(&options).is_err(), "{options:?}");
        }
        // More than a Blu-ray's 40 Mbps of video.
        let fast = HdOptions {
            max_kbps: 45_000,
            ..mpeg2_options(25, 1)
        };
        assert!(super::H264Frames::new(&fast).is_err());
    }
}

#[cfg(test)]
mod render_tests {
    use super::{Geometry, render_rgb, sample_bilinear, source_coordinate, write_rgb};

    /// The per-pixel renderer [`render_rgb`] replaced, as the reference.
    fn reference_render(
        rgba: &[u8],
        source_width: u32,
        source_height: u32,
        geometry: Geometry,
        output_width: u32,
        output_height: u32,
    ) -> Option<Vec<u8>> {
        let width = usize::try_from(output_width).ok()?;
        let height = usize::try_from(output_height).ok()?;
        let size = width.checked_mul(height)?.checked_mul(3)?;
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

    /// The fast renderer gives the per-pixel one's bytes: scaled up and down, letterboxed and pillarboxed, with
    /// see-through pixels, and with the odd sizes of one row or column.
    #[test]
    fn the_fast_renderer_matches_the_per_pixel_one() {
        let mut seed = 7_u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as u8
        };
        for &(sw, sh, ow, oh, geometry) in &[
            (
                64_u32,
                36_u32,
                192_u32,
                108_u32,
                (0_u32, 0_u32, 192_u32, 108_u32),
            ),
            (200, 150, 96, 54, (12, 0, 72, 54)),
            (50, 20, 80, 60, (0, 14, 80, 32)),
            (1, 1, 7, 5, (1, 1, 5, 3)),
            (9, 1, 3, 3, (0, 1, 3, 1)),
        ] {
            let pixels = usize::try_from(sw * sh * 4).unwrap_or(0);
            let rgba: Vec<u8> = (0..pixels).map(|_| next()).collect();
            let (x, y, width, height) = geometry;
            let geometry = Geometry {
                x,
                y,
                width,
                height,
            };
            let fast = render_rgb(&rgba, sw, sh, geometry, ow, oh);
            let reference = reference_render(&rgba, sw, sh, geometry, ow, oh);
            assert!(fast.is_some());
            assert_eq!(fast, reference, "{sw}x{sh} into {ow}x{oh}");
        }
        // Too little source data is refused, not read past.
        let geometry = Geometry {
            x: 0,
            y: 0,
            width: 4,
            height: 4,
        };
        assert_eq!(render_rgb(&[0; 12], 4, 4, geometry, 4, 4), None);
    }

    /// M6.951: the two-by-two sampling keeps a picture's brightness (each of its two steps cut its result to a whole level,
    /// which made every picture 1 to 1.5 levels darker), through the planes and through RGB, as frames and as fields.
    #[test]
    fn two_by_two_sampling_keeps_the_brightness() {
        let (sw, sh) = (960_usize, 540_usize);
        let mut seed = 11_u32;
        let luma: Vec<u8> = (0..sw * sh)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                60 + (seed >> 16) as u8 % 120
            })
            .collect();
        let mean = |samples: &[u8]| {
            samples.iter().map(|v| f64::from(*v)).sum::<f64>() / samples.len() as f64
        };
        let rgba: Vec<u8> = luma.iter().flat_map(|v| [*v, *v, *v, 255]).collect();
        for (ow, oh) in [(720_usize, 480_usize), (1280, 720)] {
            let size = (ow as u32, oh as u32);
            for fields in [false, true] {
                let mut plane = vec![0_u8; ow * oh];
                let place = (0, 0, ow, oh);
                super::scale_plane_bilinear_as(&luma, (sw, sh), &mut plane, ow, place, fields)
                    .unwrap();
                let source = (sw as u32, sh as u32);
                let place = (0, 0, size.0, size.1);
                let rgb = if fields {
                    super::render_rgb_fields_at(&rgba, source, place, size).unwrap()
                } else {
                    super::render_rgb_at(&rgba, source, place, size).unwrap()
                };
                for made in [&plane, &rgb] {
                    let off = mean(made) - mean(&luma);
                    assert!(off.abs() < 0.1, "{ow} x {oh}, fields {fields}: {off:.2}");
                }
            }
        }
    }

    /// M6.951: the picture's centre stays its centre and its sides its sides: each new pixel is taken from where its middle
    /// lies in the source, as the colour and "Use Maximum Render Quality"'s filter have it (the first and the last pixel
    /// were the source's outermost ones: the sides of 1920 pixels made 720 lay 0.8 of them too far out, off the colour).
    #[test]
    fn two_by_two_sampling_keeps_the_place() {
        // Brighter by 2 a pixel, across or down.
        for (from, to) in [(96_usize, 36_usize), (96, 64), (48, 108)] {
            for (down, fields) in [(false, false), (true, false), (true, true)] {
                let ramp: Vec<u8> = (0..from * from)
                    .map(|at| if down { at / from } else { at % from })
                    .map(|along| 20 + 2 * along as u8)
                    .collect();
                let mut out = vec![0_u8; to * to];
                let place = (0, 0, to, to);
                super::scale_plane_bilinear_as(&ramp, (from, from), &mut out, to, place, fields)
                    .unwrap();
                // (A field's outermost lines have no line of their own beyond them.)
                for along in 2..to - 2 {
                    let at = (along as f64 + 0.5) * from as f64 / to as f64 - 0.5;
                    let got = out.get(if down { along * to } else { along });
                    let off = got.map_or(0.0, |got| f64::from(*got)) - (20.0 + 2.0 * at);
                    assert!(
                        off.abs() < 0.51,
                        "{from} to {to}, down {down}, fields {fields}: {along} off by {off:.2}"
                    );
                }
            }
        }
    }
}
