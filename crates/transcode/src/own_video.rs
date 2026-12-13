//! Video formats DiscCraft decodes itself besides DV and MPEG (M6.561): what the media readers find in a file but have
//! no decoder for. PNG frames (QuickTime `png `, AVI and Matroska `MPNG`), each frame a whole PNG image decoded with
//! the `png` crate; M6.562: FFV1 (`FFV1`, Matroska `V_FFV1`) with disccraft-ffv1; M6.563: H.263 (QuickTime `h263`,
//! 3GP `s263`, AVI `H263`) with disccraft-h263. M6.567, with craft-libs' craft-video (its public API): Hap (`Hap1`,
//! `Hap5`, `HapY`, `HapM`, `HapA`; decoded to RGBA in software), uncompressed 10-bit RGB (`r210`, `R10k`) and Theora
//! (Matroska `V_THEORA`, and an Ogg file's Theora stream through [`crate::own_source`]). M6.792, with
//! disccraft-lossless: QuickTime Animation (`rle `), HuffYUV (`HFYU`) and UT Video (`ULRG`, `ULY2` and the like).
//!
//! In a MOV / MP4 / 3GP file the media reader asks the registered decoder factories ([`register`]) for each video
//! track's sample entry; in an AVI or a Matroska file it does not, so [`crate::own_source`] reads those frames itself
//! and decodes them with [`decoder`].

use std::sync::{Arc, Once};

use craft_media::isobmff::{CodecConfig, SampleEntry};
use filmcraft_codecs::video::{DecodedFrame, VideoDecoder};
use filmcraft_codecs::{CodecError, Result as CodecResult};
use filmcraft_color::{ColorInfo, Matrix, Primaries, Range, Transfer};
use filmcraft_frame::{Chroma, PixelData, VideoFrame};
use filmcraft_media::VideoStreamInfo;
use filmcraft_time::{FrameRate, Tick};
use rayon::prelude::*;

use disccraft_lossless::{animation, huffyuv, utvideo};

use crate::container_colour::ContainerColour;

/// The most pixels a frame of these formats may have (8192 x 4320): a hostile header asks for no more memory.
const MOST_PIXELS: u64 = 8192 * 4320;

/// A video format DiscCraft decodes itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    /// Each frame a PNG image.
    Png,
    /// FFV1 (RFC 9043).
    Ffv1,
    /// H.263 (ITU-T H.263, the baseline).
    H263,
    /// Hap (Vidvox): GPU texture frames.
    Hap,
    /// Uncompressed 10-bit RGB in 32-bit words, rows padded to 256 bytes (`r210`).
    R210,
    /// Uncompressed 10-bit RGB in 32-bit words, rows not padded (AJA `R10k`).
    R10k,
    /// Theora (Xiph.Org).
    Theora,
    /// QuickTime Animation, in a QuickTime file only (an AVI's `RLE ` is another format).
    Animation,
    /// HuffYUV.
    HuffYuv,
    /// UT Video.
    UtVideo,
}

impl Format {
    /// The format a four-character code names (a QuickTime sample entry, an AVI stream's compression or handler, a
    /// Matroska track's Video for Windows compression), in any case.
    pub(crate) fn of_code(code: &[u8; 4]) -> Option<Self> {
        match &crate::avi::upper(code) {
            b"PNG " | b"MPNG" => Some(Self::Png),
            b"FFV1" => Some(Self::Ffv1),
            b"H263" | b"S263" => Some(Self::H263),
            b"HAP1" | b"HAP5" | b"HAPY" | b"HAPM" | b"HAPA" => Some(Self::Hap),
            b"R210" => Some(Self::R210),
            b"R10K" => Some(Self::R10k),
            b"HFYU" => Some(Self::HuffYuv),
            code if utvideo::is_code(code) => Some(Self::UtVideo),
            _ => None,
        }
    }

    /// The codec's setup data as [`decoder`] takes it: `extra` as the container has it, and before it, for the formats
    /// that need them, the four-character code and the bits a pixel the container says.
    pub(crate) fn setup(self, code: [u8; 4], bit_count: u16, extra: Vec<u8>) -> Vec<u8> {
        match self {
            Self::HuffYuv | Self::UtVideo => {
                let mut setup = crate::avi::upper(&code).to_vec();
                setup.extend(bit_count.to_le_bytes());
                setup.extend(extra);
                setup
            }
            _ => extra,
        }
    }

    /// The format a Matroska track's codec id names: a native id, or Video for Windows with its compression code
    /// (`compression`, from the BITMAPINFOHEADER of the track's private data).
    pub(crate) fn of_matroska(codec_id: &str, compression: Option<[u8; 4]>) -> Option<Self> {
        match codec_id {
            "V_MS/VFW/FOURCC" => compression.and_then(|code| Self::of_code(&code)),
            "V_FFV1" => Some(Self::Ffv1),
            "V_THEORA" => Some(Self::Theora),
            _ => None,
        }
    }

    /// The format's name, as the media information shows it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Ffv1 => "FFV1",
            Self::H263 => "H.263",
            Self::Hap => "Hap",
            Self::R210 => "r210",
            Self::R10k => "R10k",
            Self::Theora => "Theora",
            Self::Animation => "QuickTime Animation",
            Self::HuffYuv => "HuffYUV",
            Self::UtVideo => "UT Video",
        }
    }

    /// Whether every frame is coded on its own (any frame decodes without the ones before it). An FFV1 frame that is
    /// not a key frame carries on the adaptive states of the frames before it.
    pub(crate) fn intra_only(self) -> bool {
        match self {
            Self::Png | Self::Hap | Self::R210 | Self::R10k | Self::HuffYuv | Self::UtVideo => true,
            Self::Ffv1 | Self::H263 | Self::Theora | Self::Animation => false,
        }
    }
}

/// Whether `frame` (coded in `format`) is a key frame: one that decodes without the frames before it.
pub(crate) fn is_key(format: Format, frame: &[u8]) -> bool {
    match format {
        Format::Png
        | Format::Hap
        | Format::R210
        | Format::R10k
        | Format::HuffYuv
        | Format::UtVideo => true,
        // A QuickTime file itself says which frames are whole.
        Format::Animation => false,
        Format::Ffv1 => disccraft_ffv1::is_keyframe(frame),
        Format::H263 => disccraft_h263::is_intra(frame),
        // A data packet (first bit 0) of an intra frame (second bit 0), Theora §7.1.
        Format::Theora => frame.first().is_some_and(|byte| byte & 0xC0 == 0),
    }
}

/// A decoder of one of these formats at work: one coded frame in, its picture out.
pub(crate) trait FrameDecoder: Send {
    /// The picture of `frame`, shown at `pts`.
    ///
    /// # Errors
    ///
    /// When the frame cannot be decoded.
    fn decode(&mut self, frame: &[u8], pts: Tick) -> Result<VideoFrame, String>;
}

/// A decoder of `format`, with the codec's own setup data `extra` (empty when the container has none), the
/// container's picture size (FFV1 takes it from there) and the colours the container says the video is in (M6.664:
/// put over the decoder's own choice where the bitstream says nothing of them: FFV1, H.263, Theora with an undefined
/// colour space).
///
/// # Errors
///
/// When the setup data is not what the format needs.
pub(crate) fn decoder(
    format: Format,
    extra: &[u8],
    (width, height): (u32, u32),
    colour: ContainerColour,
) -> Result<Box<dyn FrameDecoder>, String> {
    match format {
        Format::Png => Ok(Box::new(PngFrames(colour))),
        Format::Ffv1 => {
            disccraft_ffv1::Decoder::new(width, height, (!extra.is_empty()).then_some(extra))
                .map(|decoder| Box::new(Ffv1Frames(decoder, colour)) as Box<dyn FrameDecoder>)
                .map_err(|error| error.to_string())
        }
        Format::H263 => Ok(Box::new(H263Frames(disccraft_h263::Decoder::new(), colour))),
        Format::Hap => {
            check_size(width, height)?;
            craft_video::hap::Decoder::new(width, height)
                .map(|decoder| Box::new(HapFrames(decoder)) as Box<dyn FrameDecoder>)
                .map_err(|error| format!("Hap: {error}"))
        }
        Format::R210 | Format::R10k => {
            check_size(width, height)?;
            let layout = if format == Format::R210 {
                craft_video::rawvideo::Layout::R210
            } else {
                craft_video::rawvideo::Layout::R10k
            };
            Ok(Box::new(RgbFrames {
                layout,
                width,
                height,
                container: colour,
            }))
        }
        Format::Theora => {
            let [identification, comment, setup] = xiph_unlace(extra)
                .ok_or_else(|| "Theora: the stream's three headers are missing".to_string())?;
            craft_video::theora::Decoder::from_headers(&identification, &comment, &setup)
                .map(|decoder| Box::new(TheoraFrames(decoder, colour)) as Box<dyn FrameDecoder>)
                .map_err(|error| format!("Theora: {error}"))
        }
        Format::Animation => {
            // The depth and the colour table in the sample entry's own fields.
            let (depth, palette) = animation_setup(extra)
                .ok_or_else(|| "QuickTime Animation: a sample entry cut short".to_string())?;
            animation::Decoder::new(width, height, depth, &palette)
                .map(|decoder| Box::new(AnimationFrames(decoder)) as Box<dyn FrameDecoder>)
                .map_err(|error| format!("QuickTime Animation: {error}"))
        }
        Format::HuffYuv => {
            let (_, bit_count, extra) = code_and_bits(extra)?;
            huffyuv::Decoder::new(width, height, bit_count, extra)
                .map(|decoder| Box::new(HuffYuvFrames(decoder, colour)) as Box<dyn FrameDecoder>)
                .map_err(|error| format!("HuffYUV: {error}"))
        }
        Format::UtVideo => {
            let (code, _, extra) = code_and_bits(extra)?;
            utvideo::Decoder::new(&code, width, height, extra)
                .map(|decoder| {
                    Box::new(UtVideoFrames {
                        decoder,
                        bt709: utvideo::is_bt709(&code),
                        colour,
                    }) as Box<dyn FrameDecoder>
                })
                .map_err(|error| format!("UT Video: {error}"))
        }
    }
}

/// What [`Format::setup`] puts together, taken apart: the code, the bits a pixel, the codec's own data.
fn code_and_bits(setup: &[u8]) -> Result<([u8; 4], u16, &[u8]), String> {
    let short = || "the codec's setup data is missing".to_string();
    let (code, rest) = setup.split_first_chunk::<4>().ok_or_else(short)?;
    let (bits, extra) = rest.split_first_chunk::<2>().ok_or_else(short)?;
    Ok((*code, u16::from_le_bytes(*bits), extra))
}

/// Entries of a colour table: a number, and its red, green and blue.
type Palette = Vec<(u8, [u8; 3])>;

/// The depth and the colour table (empty when there is none) of a QuickTime visual sample entry's payload `raw` (after
/// its box header): the depth is at byte 74, the colour table's number at 76, and, when that is 0, the table itself
/// after it (QuickTime File Format, "Video sample description" and "Color table atoms": a seed, flags, the last
/// entry's number, then a number and 16 bits each of red, green and blue an entry).
fn animation_setup(raw: &[u8]) -> Option<(u16, Palette)> {
    let word = |at: usize| {
        raw.get(at..)
            .and_then(|bytes| bytes.first_chunk::<2>())
            .map(|bytes| u16::from_be_bytes(*bytes))
    };
    let depth = word(74)?;
    let mut palette = Vec::new();
    if word(76)? == 0 {
        let last = usize::from(word(84)?).min(255);
        for entry in 0..=last {
            let at = 86 + entry * 8;
            let high = |by: usize| Some(u8::try_from(word(at + by)? >> 8).unwrap_or(0));
            // Flag 0x8000: the entries are in order, their own numbers not used.
            let number = if word(82)? & 0x8000 != 0 {
                entry
            } else {
                usize::from(word(at)?)
            };
            palette.push((u8::try_from(number).ok()?, [high(2)?, high(4)?, high(6)?]));
        }
    }
    Some((depth, palette))
}

/// A picture of one of disccraft-lossless' formats as a media frame, its Y'CbCr in the colours `colour`.
fn lossless_frame(
    picture: disccraft_lossless::Picture,
    colour: ColorInfo,
    pts: Tick,
) -> VideoFrame {
    use disccraft_lossless::Pixels;
    let (data, color) = match picture.pixels {
        Pixels::Rgba(rgba) => (PixelData::Rgba8(Arc::new(rgba)), ColorInfo::SRGB_FULL),
        Pixels::Yuv {
            planes: [y, cb, cr],
            h_shift,
            v_shift,
        } => (
            PixelData::Yuv8 {
                planes: [Arc::new(y), Arc::new(cb), Arc::new(cr)],
                chroma: match (h_shift, v_shift) {
                    (1, 1) => Chroma::C420,
                    (1, _) => Chroma::C422,
                    _ => Chroma::C444,
                },
                alpha: None,
            },
            colour,
        ),
    };
    VideoFrame {
        width: picture.width,
        height: picture.height,
        data,
        color,
        par: (1, 1),
        pts,
    }
}

/// QuickTime Animation frames, each a change to the one before it.
struct AnimationFrames(animation::Decoder);

impl FrameDecoder for AnimationFrames {
    fn decode(&mut self, frame: &[u8], pts: Tick) -> Result<VideoFrame, String> {
        self.0
            .decode(frame)
            .map(|picture| lossless_frame(picture, ColorInfo::SRGB_FULL, pts))
            .map_err(|error| format!("QuickTime Animation: {error}"))
    }
}

/// HuffYUV frames, in the colours the container says (HuffYUV has no colour description of its own).
struct HuffYuvFrames(huffyuv::Decoder, ContainerColour);

impl FrameDecoder for HuffYuvFrames {
    fn decode(&mut self, frame: &[u8], pts: Tick) -> Result<VideoFrame, String> {
        let picture = self
            .0
            .decode(frame)
            .map_err(|error| format!("HuffYUV: {error}"))?;
        let colour = colour_by_height(picture.height as usize);
        let mut frame = lossless_frame(picture, colour, pts);
        self.1.apply(&mut frame);
        Ok(frame)
    }
}

/// UT Video frames: the stream's kind says BT.601 or BT.709.
struct UtVideoFrames {
    decoder: utvideo::Decoder,
    bt709: bool,
    colour: ContainerColour,
}

impl FrameDecoder for UtVideoFrames {
    fn decode(&mut self, frame: &[u8], pts: Tick) -> Result<VideoFrame, String> {
        let picture = self
            .decoder
            .decode(frame)
            .map_err(|error| format!("UT Video: {error}"))?;
        let mut colour = colour_by_height(picture.height as usize);
        colour.matrix = if self.bt709 {
            Matrix::Bt709
        } else {
            Matrix::Bt601
        };
        let mut frame = lossless_frame(picture, colour, pts);
        self.colour.apply(&mut frame);
        Ok(frame)
    }
}

/// A frame size the container gives, within [`MOST_PIXELS`].
fn check_size(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MOST_PIXELS {
        return Err(format!("{width} x {height} is not a frame size"));
    }
    Ok(())
}

/// Codec headers in Xiph lacing (a Matroska track's private data for Theora and Vorbis): the count less one, the
/// sizes of all but the last as runs of 255s and a remainder, then the headers one after another.
pub(crate) fn xiph_lace(headers: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![u8::try_from(headers.len().saturating_sub(1)).unwrap_or(u8::MAX)];
    for header in headers.iter().take(headers.len().saturating_sub(1)) {
        let mut size = header.len();
        while size >= 255 {
            out.push(255);
            size -= 255;
        }
        out.push(u8::try_from(size).unwrap_or(0));
    }
    for header in headers {
        out.extend_from_slice(header);
    }
    out
}

/// The three headers of a Theora stream from their Xiph lacing; `None` when the data is not three laced headers.
fn xiph_unlace(data: &[u8]) -> Option<[Vec<u8>; 3]> {
    if data.first() != Some(&2) {
        return None;
    }
    let mut at = 1usize;
    let mut sizes = [0usize; 2];
    for size in &mut sizes {
        loop {
            let byte = *data.get(at)?;
            at += 1;
            *size += usize::from(byte);
            if byte < 255 {
                break;
            }
        }
    }
    let first = data.get(at..at.checked_add(sizes[0])?)?;
    let second_start = at + sizes[0];
    let second = data.get(second_start..second_start.checked_add(sizes[1])?)?;
    let third = data.get(second_start + sizes[1]..)?;
    Some([first.to_vec(), second.to_vec(), third.to_vec()])
}

/// Hap frames, decoded to straight-alpha RGBA.
struct HapFrames(craft_video::hap::Decoder);

impl FrameDecoder for HapFrames {
    fn decode(&mut self, frame: &[u8], pts: Tick) -> Result<VideoFrame, String> {
        let image = self
            .0
            .decode_rgba(frame)
            .map_err(|error| format!("Hap frame: {error}"))?;
        Ok(VideoFrame {
            width: image.width,
            height: image.height,
            data: PixelData::Rgba8(Arc::new(image.rgba)),
            color: ColorInfo::SRGB_FULL,
            par: (1, 1),
            pts,
        })
    }
}

/// Uncompressed 10-bit RGB frames, in the colours the container says where they are HDR ([`deep_rgb`]).
struct RgbFrames {
    layout: craft_video::rawvideo::Layout,
    width: u32,
    height: u32,
    container: ContainerColour,
}

impl FrameDecoder for RgbFrames {
    fn decode(&mut self, frame: &[u8], pts: Tick) -> Result<VideoFrame, String> {
        let decoded = craft_video::rawvideo::decode(self.layout, self.width, self.height, frame)
            .map_err(|error| format!("RGB frame: {error}"))?;
        let [r, g, b] = &decoded.planes;
        let (data, color) = deep_rgb(
            [r, g, b],
            None,
            u32::from(decoded.bit_depth),
            &self.container,
        );
        Ok(VideoFrame {
            width: decoded.width,
            height: decoded.height,
            data,
            color,
            par: (1, 1),
            pts,
        })
    }
}

/// M6.796: R'G'B' samples of 9 to 16 `bits` (a plane each, and perhaps an alpha one) as 16-bit 4:4:4 Y'CbCr in BT.709's
/// matrix at 16–235, which the conversions bring to the disc's 8 bits in one step. They had been made 8-bit RGBA, their
/// low bits cut off: every colour up to a step of 255 darker, and a gradient's steps as coarse as 8 bits'. `container`'s
/// transfer where it is an HDR one, and its primaries, say what the colours are; its matrix and range are the RGB
/// samples' (none, and full), not these planes'.
fn deep_rgb(
    planes: [&[u16]; 3],
    alpha: Option<&[u16]>,
    bits: u32,
    container: &ContainerColour,
) -> (PixelData, ColorInfo) {
    const KR: f32 = 0.2126;
    const KB: f32 = 0.0722;
    /// The luma's black and its span, and the chroma's middle and span, in 16 bits.
    const LUMA: [f32; 2] = [16.0 * 256.0, 219.0 * 256.0];
    const CHROMA: [f32; 2] = [128.0 * 256.0, 224.0 * 256.0];
    let top = f32::from(u16::MAX >> 16u32.saturating_sub(bits).min(15));
    let [r, g, b] = planes;
    let pixels = r.len().min(g.len()).min(b.len());
    let mut out = [vec![0u16; pixels], vec![0u16; pixels], vec![0u16; pixels]];
    let [y, u, v] = &mut out;
    // (A cast takes what is past either end of 16 bits as that end.)
    let code = |value: f32| (value + 0.5) as u16;
    let share = |value: u16| (f32::from(value) / top).min(1.0);
    y.par_iter_mut()
        .zip(u.par_iter_mut())
        .zip(v.par_iter_mut())
        .zip(r.par_iter().zip(g.par_iter()).zip(b.par_iter()))
        .with_min_len(1 << 14)
        .for_each(|(((y, u), v), ((r, g), b))| {
            let [r, g, b] = [share(*r), share(*g), share(*b)];
            let luma = KR * r + (1.0 - KR - KB) * g + KB * b;
            *y = code(LUMA[0] + LUMA[1] * luma);
            *u = code(CHROMA[0] + CHROMA[1] * (b - luma) / (2.0 * (1.0 - KB)));
            *v = code(CHROMA[0] + CHROMA[1] * (r - luma) / (2.0 * (1.0 - KR)));
        });
    let alpha = alpha.map(|plane| {
        let of = |at: usize| plane.get(at).map_or(1.0, |value| share(*value));
        let opaque = f32::from(u16::MAX);
        Arc::new((0..pixels).map(|at| code(of(at) * opaque)).collect())
    });
    let data = PixelData::Yuv16 {
        planes: out.map(Arc::new),
        chroma: Chroma::C444,
        bits: 16,
        alpha,
    };
    let color = ColorInfo {
        primaries: container.primaries.unwrap_or(Primaries::Bt709),
        transfer: match container.transfer {
            Some(transfer @ (Transfer::Pq | Transfer::Hlg)) => transfer,
            _ => Transfer::Bt709,
        },
        matrix: Matrix::Bt709,
        range: Range::Limited,
    };
    (data, color)
}

/// Theora frames: the picture region of each decoded frame, in the colours the container says when the stream's own
/// colour space is undefined.
struct TheoraFrames(craft_video::theora::Decoder, ContainerColour);

impl FrameDecoder for TheoraFrames {
    fn decode(&mut self, frame: &[u8], pts: Tick) -> Result<VideoFrame, String> {
        let picture = self
            .0
            .decode_packet(frame)
            .map_err(|error| format!("Theora: {error}"))?;
        let info = &self.0.info;
        let par = if info.par_num == 0 || info.par_den == 0 {
            (1, 1)
        } else {
            (info.par_num, info.par_den)
        };
        let mut frame = theora_frame(&picture, par, pts)?;
        if picture.color_space == craft_video::theora::ColorSpace::Undefined {
            self.1.apply(&mut frame);
        }
        Ok(frame)
    }
}

/// A Theora picture's display region as a media frame. The planes come as Theora codes them, bottom row first, and the
/// region is placed from the frame's lower left corner (Theora §2.2): its rows are taken from there and turned over.
fn theora_frame(
    picture: &craft_video::theora::Picture,
    par: (u32, u32),
    pts: Tick,
) -> Result<VideoFrame, String> {
    use craft_video::theora::PixelFormat;
    let (width, height) = (picture.pic_width as usize, picture.pic_height as usize);
    let (h_shift, v_shift, chroma) = match picture.pixel_format {
        PixelFormat::Yuv420 => (1, 1, Chroma::C420),
        PixelFormat::Yuv422 => (1, 0, Chroma::C422),
        PixelFormat::Yuv444 => (0, 0, Chroma::C444),
    };
    let left = picture.pic_x as usize;
    let bottom = picture.pic_y as usize;
    if left + width > picture.width as usize || bottom + height > picture.height as usize {
        return Err("Theora: the picture region is outside the frame".to_string());
    }
    // Rows `y` to `y + h` from the bottom, turned over (top row first).
    let crop = |plane: &[u8], stride: usize, (x, y, w, h): (usize, usize, usize, usize)| {
        let mut out = Vec::with_capacity(w * h);
        for row in (y..y + h).rev() {
            let start = row * stride + x;
            out.extend_from_slice(plane.get(start..start + w).ok_or("Theora: a short plane")?);
        }
        Ok::<_, String>(out)
    };
    let luma = crop(&picture.y, picture.y_stride, (left, bottom, width, height))?;
    let chroma_region = (
        left >> h_shift,
        bottom >> v_shift,
        (width + (1 << h_shift) - 1) >> h_shift,
        (height + (1 << v_shift) - 1) >> v_shift,
    );
    let cb = crop(&picture.u, picture.uv_stride, chroma_region)?;
    let cr = crop(&picture.v, picture.uv_stride, chroma_region)?;
    let color = theora_color(picture.color_space, height);
    Ok(VideoFrame {
        width: picture.pic_width,
        height: picture.pic_height,
        data: PixelData::Yuv8 {
            planes: [Arc::new(luma), Arc::new(cb), Arc::new(cr)],
            chroma,
            alpha: None,
        },
        color,
        par,
        pts,
    })
}

/// H.263 pictures, in the colours the container says (H.263 has no colour description of its own).
struct H263Frames(disccraft_h263::Decoder, ContainerColour);

impl FrameDecoder for H263Frames {
    fn decode(&mut self, frame: &[u8], pts: Tick) -> Result<VideoFrame, String> {
        let picture = self.0.decode(frame).map_err(|error| error.to_string())?;
        // ITU-R BT.601 (H.263 §4.1), the 625-line primaries for the formats of 288 and 576 lines.
        let lines_625 = picture.height % 288 == 0;
        let mut frame = VideoFrame {
            width: picture.width,
            height: picture.height,
            data: PixelData::Yuv8 {
                planes: [
                    Arc::new(picture.y),
                    Arc::new(picture.cb),
                    Arc::new(picture.cr),
                ],
                chroma: Chroma::C420,
                alpha: None,
            },
            color: ColorInfo {
                matrix: Matrix::Bt601,
                transfer: Transfer::Bt709,
                primaries: if lines_625 {
                    Primaries::Bt601_625
                } else {
                    Primaries::Bt601_525
                },
                range: Range::Limited,
            },
            par: picture.pixel_aspect,
            pts,
        };
        self.1.apply(&mut frame);
        Ok(frame)
    }
}

/// FFV1 frames, in the colours the container says (FFV1 has no colour description of its own; its RGB frames keep
/// theirs).
struct Ffv1Frames(disccraft_ffv1::Decoder, ContainerColour);

impl FrameDecoder for Ffv1Frames {
    fn decode(&mut self, frame: &[u8], pts: Tick) -> Result<VideoFrame, String> {
        let picture = self.0.decode(frame).map_err(|error| error.to_string())?;
        Ok(ffv1_frame(picture, pts, &self.1))
    }
}

/// An FFV1 picture as a media frame: Y'CbCr as 8-bit or (above 8 bits) 16-bit planes, its chroma at 4:2:0, 4:2:2 or
/// 4:4:4 (other subsamplings widened to 4:4:4, grey given neutral chroma), transparency kept; RGB as 8-bit RGBA, or
/// above 8 bits M6.796 as [`deep_rgb`] makes it. The stream does not say its colours: BT.601 up to 576 lines, BT.709
/// above, in the studio range (sRGB for RGB), unless the container says (M6.664, [`ContainerColour`]).
fn ffv1_frame(
    picture: disccraft_ffv1::Picture,
    pts: Tick,
    container: &ContainerColour,
) -> VideoFrame {
    let width = picture.width as usize;
    let height = picture.height as usize;
    let bits = picture.bits.clamp(8, 16);
    let par = picture.sample_aspect.unwrap_or((1, 1));
    let mut planes = picture.planes.into_iter();
    if picture.layout == disccraft_ffv1::Layout::Gbr {
        let (g, b, r) = (
            planes.next().unwrap_or_default(),
            planes.next().unwrap_or_default(),
            planes.next().unwrap_or_default(),
        );
        let alpha = if picture.alpha { planes.next() } else { None };
        if bits > 8 {
            let (data, color) = deep_rgb([&r, &g, &b], alpha.as_deref(), bits, container);
            return VideoFrame {
                width: picture.width,
                height: picture.height,
                data,
                color,
                par,
                pts,
            };
        }
        let down = |value: u16| u8::try_from(value).unwrap_or(u8::MAX);
        let mut rgba = Vec::with_capacity(width * height * 4);
        for at in 0..width * height {
            let sample = |plane: &[u16]| plane.get(at).copied().unwrap_or(0);
            rgba.extend_from_slice(&[
                down(sample(&r)),
                down(sample(&g)),
                down(sample(&b)),
                alpha.as_deref().map_or(255, |alpha| down(sample(alpha))),
            ]);
        }
        return VideoFrame {
            width: picture.width,
            height: picture.height,
            data: PixelData::Rgba8(Arc::new(rgba)),
            color: ColorInfo::SRGB_FULL,
            par,
            pts,
        };
    }
    let luma = planes.next().unwrap_or_default();
    let (shifts, chroma_planes) = match picture.layout {
        disccraft_ffv1::Layout::Yuv { h_shift, v_shift } => (
            (h_shift, v_shift),
            Some((
                planes.next().unwrap_or_default(),
                planes.next().unwrap_or_default(),
            )),
        ),
        _ => ((1, 1), None),
    };
    let alpha = if picture.alpha { planes.next() } else { None };
    let (chroma, (cw, ch)) = match shifts {
        (1, 1) => (Chroma::C420, (width.div_ceil(2), height.div_ceil(2))),
        (1, 0) => (Chroma::C422, (width.div_ceil(2), height)),
        _ => (Chroma::C444, (width, height)),
    };
    let neutral = 1u16 << (bits - 1);
    let (cb, cr) = match chroma_planes {
        // Kept as they are at 4:2:0, 4:2:2 and 4:4:4; widened (each sample repeated) to 4:4:4 otherwise.
        Some((cb, cr)) if matches!(shifts, (1, 1) | (1, 0) | (0, 0)) => (cb, cr),
        Some((cb, cr)) => {
            let (h, v) = shifts;
            let stride = width.div_ceil(1 << h);
            let widen = |plane: &[u16]| -> Vec<u16> {
                (0..width * height)
                    .map(|at| {
                        let (x, y) = (at % width, at / width);
                        plane
                            .get((y >> v) * stride + (x >> h))
                            .copied()
                            .unwrap_or(neutral)
                    })
                    .collect()
            };
            (widen(&cb), widen(&cr))
        }
        None => (vec![neutral; cw * ch], vec![neutral; cw * ch]),
    };
    let color = colour_by_height(height);
    let data = if bits <= 8 {
        let narrow = |plane: Vec<u16>| {
            Arc::new(
                plane
                    .into_iter()
                    .map(|v| u8::try_from(v).unwrap_or(u8::MAX))
                    .collect::<Vec<u8>>(),
            )
        };
        PixelData::Yuv8 {
            planes: [narrow(luma), narrow(cb), narrow(cr)],
            chroma,
            alpha: alpha.map(narrow),
        }
    } else {
        PixelData::Yuv16 {
            planes: [Arc::new(luma), Arc::new(cb), Arc::new(cr)],
            chroma,
            bits,
            alpha: alpha.map(Arc::new),
        }
    };
    let mut frame = VideoFrame {
        width: picture.width,
        height: picture.height,
        data,
        color,
        par,
        pts,
    };
    container.apply(&mut frame);
    frame
}

/// The colours of Y'CbCr that nothing describes: BT.601 up to 576 lines, BT.709 above, in the studio range.
fn colour_by_height(height: usize) -> ColorInfo {
    if height > 576 {
        return ColorInfo::REC709;
    }
    ColorInfo {
        matrix: Matrix::Bt601,
        transfer: Transfer::Bt709,
        primaries: if height == 576 {
            Primaries::Bt601_625
        } else {
            Primaries::Bt601_525
        },
        range: Range::Limited,
    }
}

/// A Theora stream's colours: the primaries its header names (Rec. 470 M / BG, BT.601's 525 / 625), else BT.601 up to
/// 576 lines and BT.709 above; studio range.
fn theora_color(space: craft_video::theora::ColorSpace, height: usize) -> ColorInfo {
    use craft_video::theora::ColorSpace;
    let primaries = match space {
        ColorSpace::Rec470M => Primaries::Bt601_525,
        ColorSpace::Rec470Bg => Primaries::Bt601_625,
        ColorSpace::Undefined if height == 576 => Primaries::Bt601_625,
        ColorSpace::Undefined if height < 576 => Primaries::Bt601_525,
        ColorSpace::Undefined => return ColorInfo::REC709,
    };
    ColorInfo {
        matrix: Matrix::Bt601,
        transfer: Transfer::Bt709,
        primaries,
        range: Range::Limited,
    }
}

/// The video stream an Ogg file's Theora headers describe (the media reader shows none for it); `None` when they are
/// not three good Theora headers.
pub(crate) fn theora_stream(headers: &[Vec<u8>]) -> Option<VideoStreamInfo> {
    use craft_video::theora::PixelFormat;
    let [identification, comment, setup] = headers else {
        return None;
    };
    let info = craft_video::theora::Decoder::from_headers(identification, comment, setup)
        .ok()?
        .info;
    if info.fps_num == 0 || info.fps_den == 0 {
        return None;
    }
    check_size(info.pic_width, info.pic_height).ok()?;
    Some(VideoStreamInfo {
        width: info.pic_width,
        height: info.pic_height,
        frame_rate: FrameRate {
            num: i64::from(info.fps_num),
            den: i64::from(info.fps_den),
        },
        par: if info.par_num == 0 || info.par_den == 0 {
            (1, 1)
        } else {
            (info.par_num, info.par_den)
        },
        codec: Format::Theora.name().to_owned(),
        pixel_format: match info.pixel_format {
            PixelFormat::Yuv420 => "yuv420p",
            PixelFormat::Yuv422 => "yuv422p",
            PixelFormat::Yuv444 => "yuv444p",
        }
        .to_owned(),
        color: theora_color(info.color_space, info.pic_height as usize),
        has_alpha: false,
        bitrate: None,
        hdr: None,
        color_assumed: None,
    })
}

/// PNG frames: each one a whole image (of 16 bits a channel in the colours the container says where they are HDR,
/// [`deep_rgb`]).
struct PngFrames(ContainerColour);

impl FrameDecoder for PngFrames {
    fn decode(&mut self, frame: &[u8], pts: Tick) -> Result<VideoFrame, String> {
        let (width, height, samples) = decode_png(frame)?;
        let (data, color) = match samples {
            PngSamples::Eight(rgba) => (PixelData::Rgba8(Arc::new(rgba)), ColorInfo::SRGB_FULL),
            PngSamples::Sixteen([r, g, b], alpha) => {
                deep_rgb([&r, &g, &b], alpha.as_deref(), 16, &self.0)
            }
        };
        Ok(VideoFrame {
            width,
            height,
            data,
            color,
            par: (1, 1),
            pts,
        })
    }
}

/// A PNG image's pixels: palettes and grey expanded.
enum PngSamples {
    /// Straight-alpha RGBA, 8 bits a channel.
    Eight(Vec<u8>),
    /// M6.796: 16 bits a channel: red, green and blue, and the alpha where the image has it.
    Sixteen([Vec<u16>; 3], Option<Vec<u16>>),
}

/// A PNG image's size and pixels.
fn decode_png(data: &[u8]) -> Result<(u32, u32, PngSamples), String> {
    let failed = |error: png::DecodingError| format!("PNG frame: {error}");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND);
    decoder.set_limits(png::Limits {
        bytes: usize::try_from(MOST_PIXELS * 4 * 2).unwrap_or(usize::MAX),
    });
    let mut reader = decoder.read_info().map_err(failed)?;
    let (width, height) = {
        let info = reader.info();
        (info.width, info.height)
    };
    if u64::from(width) * u64::from(height) > MOST_PIXELS || width == 0 || height == 0 {
        return Err(format!("PNG frame: {width} x {height} is too large"));
    }
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| "PNG frame: too large".to_string())?;
    let mut buffer = vec![0u8; size];
    let output = reader.next_frame(&mut buffer).map_err(failed)?;
    let (color, depth) = reader.output_color_type();
    let pixels = usize::try_from(u64::from(width) * u64::from(height)).unwrap_or(0);
    let line = output.line_size;
    let channels = match color {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err("PNG frame: a palette left unexpanded".to_string()),
    };
    let sixteen = depth == png::BitDepth::Sixteen;
    let bytes = usize::try_from(width).unwrap_or(0) * channels * if sixteen { 2 } else { 1 };
    let mut rows = Vec::new();
    for row in 0..usize::try_from(height).unwrap_or(0) {
        let start = row * line;
        rows.push(
            buffer
                .get(start..start + bytes)
                .ok_or_else(|| "PNG frame: shorter than its size".to_string())?,
        );
    }
    if sixteen {
        // Which of a pixel's channels the red, green, blue and alpha are.
        let (colours, alpha) = match channels {
            1 => ([0; 3], None),
            2 => ([0; 3], Some(1)),
            3 => ([0, 1, 2], None),
            _ => ([0, 1, 2], Some(3)),
        };
        let channel = |at: usize| -> Vec<u16> {
            let mut out = Vec::with_capacity(pixels);
            for row in &rows {
                let samples = row.as_chunks::<2>().0.iter().skip(at).step_by(channels);
                out.extend(samples.map(|sample| u16::from_be_bytes(*sample)));
            }
            out
        };
        let samples = PngSamples::Sixteen(colours.map(channel), alpha.map(channel));
        return Ok((width, height, samples));
    }
    let mut rgba = Vec::with_capacity(pixels * 4);
    for pixel in rows.iter().flat_map(|row| row.chunks_exact(channels)) {
        match *pixel {
            [grey] => rgba.extend_from_slice(&[grey, grey, grey, 255]),
            [grey, alpha] => rgba.extend_from_slice(&[grey, grey, grey, alpha]),
            [red, green, blue] => rgba.extend_from_slice(&[red, green, blue, 255]),
            [red, green, blue, alpha] => rgba.extend_from_slice(&[red, green, blue, alpha]),
            _ => {}
        }
    }
    Ok((width, height, PngSamples::Eight(rgba)))
}

/// Registers the decoders of these formats with the media readers (once; later calls do nothing).
pub(crate) fn register() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| filmcraft_codecs::register_video_decoder(factory));
}

/// A decoder for a MOV / MP4 / 3GP track whose sample entry is one of these formats.
fn factory(entry: &SampleEntry) -> Option<CodecResult<Box<dyn VideoDecoder>>> {
    let format = if entry.format.0 == *b"rle " {
        Format::Animation
    } else {
        Format::of_code(&entry.format.0)?
    };
    let extra = match &entry.codec {
        CodecConfig::Unknown { raw, .. } if format == Format::Animation => raw.clone(),
        CodecConfig::Unknown { raw, .. } => {
            let depth = raw.get(74..).and_then(|bytes| bytes.first_chunk::<2>());
            let depth = depth.map_or(0, |bytes| u16::from_be_bytes(*bytes));
            format.setup(entry.format.0, depth, sample_entry_extra(raw))
        }
        _ => Vec::new(),
    };
    let size = entry.video.as_ref().map_or((0, 0), |video| {
        (u32::from(video.width), u32::from(video.height))
    });
    // M6.664: the sample entry's `colr` box, for the formats that say nothing of their colours themselves.
    let colour = entry
        .video
        .as_ref()
        .and_then(|video| video.color.as_ref())
        .map(ContainerColour::of_colr)
        .unwrap_or_default();
    Some(
        decoder(format, &extra, size, colour)
            .map(|inner| Box::new(ForReader { inner, format }) as Box<dyn VideoDecoder>)
            .map_err(CodecError::Decode),
    )
}

/// The codec's setup data in a QuickTime visual sample entry's payload (`raw`, after its box header): the payload of
/// its `glbl` box, after the 78 bytes of the entry's own fields (empty when there is none).
pub(crate) fn sample_entry_extra(raw: &[u8]) -> Vec<u8> {
    let mut at = 78usize;
    while let Some(head) = raw.get(at..at + 8) {
        let size = head
            .get(..4)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            .map_or(0, u32::from_be_bytes) as usize;
        if size < 8 {
            break;
        }
        if head.get(4..8) == Some(b"glbl") {
            return raw
                .get(at + 8..at + size)
                .map(<[u8]>::to_vec)
                .unwrap_or_default();
        }
        at = at.saturating_add(size);
    }
    Vec::new()
}

/// One of these decoders as the media readers take one.
struct ForReader {
    inner: Box<dyn FrameDecoder>,
    format: Format,
}

impl VideoDecoder for ForReader {
    fn decode(&mut self, sample: &[u8], pts: i64) -> CodecResult<Vec<DecodedFrame>> {
        let frame = self
            .inner
            .decode(sample, Tick(0))
            .map_err(CodecError::Decode)?;
        Ok(vec![DecodedFrame {
            pts,
            frame,
            draft: false,
        }])
    }

    fn flush(&mut self) -> Vec<DecodedFrame> {
        Vec::new()
    }

    fn reset(&mut self) {}

    fn name(&self) -> &str {
        self.format.name()
    }

    fn intra_only(&self) -> bool {
        self.format.intra_only()
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::{Format, PngSamples, decode_png, deep_rgb, sample_entry_extra};
    use crate::container_colour::ContainerColour;
    use filmcraft_color::{ColorInfo, Matrix, Primaries, Range, Transfer};
    use filmcraft_frame::VideoFrame;
    use filmcraft_time::Tick;

    #[test]
    fn the_codes_name_the_formats_in_any_case() {
        assert_eq!(Format::of_code(b"png "), Some(Format::Png));
        assert_eq!(Format::of_code(b"MPNG"), Some(Format::Png));
        assert_eq!(Format::of_code(b"mpng"), Some(Format::Png));
        assert_eq!(Format::of_code(b"avc1"), None);
        assert_eq!(
            Format::of_matroska("V_MS/VFW/FOURCC", Some(*b"MPNG")),
            Some(Format::Png)
        );
        assert_eq!(Format::of_matroska("V_MPEG4/ISO/AVC", None), None);
        assert_eq!(Format::of_code(b"Hap1"), Some(Format::Hap));
        assert_eq!(Format::of_code(b"r210"), Some(Format::R210));
        assert_eq!(Format::of_code(b"R10k"), Some(Format::R10k));
        assert_eq!(Format::of_matroska("V_THEORA", None), Some(Format::Theora));
        assert_eq!(Format::of_code(b"HFYU"), Some(Format::HuffYuv));
        assert_eq!(Format::of_code(b"ULY2"), Some(Format::UtVideo));
        // An AVI's RLE is Microsoft's, not QuickTime Animation.
        assert_eq!(Format::of_code(b"RLE "), None);
    }

    /// M6.792: the depth and the colour table of a QuickTime sample entry; one cut short has neither.
    #[test]
    fn a_colour_table_is_read_from_the_sample_entry() {
        let mut raw = vec![0u8; 74];
        raw.extend_from_slice(&[0, 8, 0xFF, 0xFF]);
        assert_eq!(super::animation_setup(&raw), Some((8, Vec::new())));
        // Table 0: the entries follow (a seed, flags, the last number, then number, red, green, blue).
        raw[76..78].copy_from_slice(&[0, 0]);
        raw.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        raw.extend_from_slice(&[0, 0, 0xFF, 0xFF, 0, 0, 0x12, 0x34]);
        assert_eq!(super::animation_setup(&raw), None);
        raw.extend_from_slice(&[0, 7, 1, 1, 2, 2, 3, 3]);
        let palette = vec![(0, [255, 0, 0x12]), (7, [1, 2, 3])];
        assert_eq!(super::animation_setup(&raw), Some((8, palette)));
        assert_eq!(super::animation_setup(&raw[..70]), None);
    }

    /// Three headers go through Xiph lacing and back, a size of 255 and more included; broken lacing is `None`.
    #[test]
    fn xiph_lacing_goes_both_ways() {
        let headers = vec![vec![1u8; 300], vec![2u8; 255], vec![3u8; 7]];
        let laced = super::xiph_lace(&headers);
        assert_eq!(&laced[..5], &[2, 255, 45, 255, 0]);
        assert_eq!(super::xiph_unlace(&laced).map(Vec::from), Some(headers));
        assert!(super::xiph_unlace(&laced[..100]).is_none());
        assert!(super::xiph_unlace(&[1, 2, 3]).is_none());
        assert!(super::xiph_unlace(&[]).is_none());
    }

    /// A `glbl` box after the entry's fields gives its payload; other boxes are passed over.
    #[test]
    fn the_setup_data_is_the_glbl_box() {
        let mut raw = vec![0u8; 78];
        raw.extend_from_slice(&[0, 0, 0, 10, b'f', b'i', b'e', b'l', 1, 0]);
        raw.extend_from_slice(&[0, 0, 0, 11, b'g', b'l', b'b', b'l', 7, 8, 9]);
        assert_eq!(sample_entry_extra(&raw), vec![7, 8, 9]);
        assert!(sample_entry_extra(&raw[..80]).is_empty());
    }

    /// A PNG frame comes out as RGBA; a damaged one is an error, not a panic.
    #[test]
    fn a_png_frame_decodes_to_rgba() {
        let mut encoded = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut encoded, 2, 1);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[255, 0, 0, 0, 0, 255]).unwrap();
        }
        let (width, height, samples) = decode_png(&encoded).unwrap();
        assert_eq!((width, height), (2, 1));
        let PngSamples::Eight(rgba) = samples else {
            panic!("not 8 bits");
        };
        assert_eq!(rgba, vec![255, 0, 0, 255, 0, 0, 255, 255]);
        assert!(decode_png(&encoded[..encoded.len() / 2]).is_err());
        assert!(decode_png(b"not a png").is_err());
    }

    /// M6.796: a 16-bit PNG frame keeps its samples whole, grey and alpha too; half of one is an error.
    #[test]
    fn a_16_bit_png_frame_keeps_its_samples() {
        for (color, samples, wanted) in [
            (
                png::ColorType::Rgb,
                vec![1u16, 300, 65_535, 128, 127, 40_000],
                ([vec![1, 128], vec![300, 127], vec![65_535, 40_000]], None),
            ),
            (
                png::ColorType::GrayscaleAlpha,
                vec![1000, 65_535, 2000, 5],
                (
                    [vec![1000, 2000], vec![1000, 2000], vec![1000, 2000]],
                    Some(vec![65_535, 5]),
                ),
            ),
        ] {
            let mut encoded = Vec::new();
            let mut encoder = png::Encoder::new(&mut encoded, 2, 1);
            encoder.set_color(color);
            encoder.set_depth(png::BitDepth::Sixteen);
            let mut writer = encoder.write_header().unwrap();
            let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_be_bytes()).collect();
            writer.write_image_data(&bytes).unwrap();
            writer.finish().unwrap();
            let (width, height, samples) = decode_png(&encoded).unwrap();
            assert_eq!((width, height), (2, 1));
            let PngSamples::Sixteen(colours, alpha) = samples else {
                panic!("not 16 bits");
            };
            assert_eq!((colours, alpha), wanted, "{color:?}");
            assert!(decode_png(&encoded[..encoded.len() / 2]).is_err());
        }
    }

    /// M6.796: every grey of 10 bits comes out as the 8-bit luma nearest to it (cut to 8 bits first, three of four
    /// had come out from a darker one), and a saturated colour as BT.709 has it; the container's HDR transfer is kept,
    /// its matrix, range and other transfers are not.
    #[test]
    fn deep_rgb_is_rounded_once() {
        let greys: Vec<u16> = (0..1024).collect();
        let container = ContainerColour {
            matrix: Some(Matrix::Bt601),
            range: Some(Range::Full),
            ..ContainerColour::default()
        };
        let frame = |planes: [&[u16]; 3], container: &ContainerColour| {
            let (data, color) = deep_rgb(planes, None, 10, container);
            VideoFrame {
                width: u32::try_from(planes[0].len() / 2).unwrap(),
                height: 2,
                data,
                color,
                par: (1, 1),
                pts: Tick(0),
            }
        };
        let grey = frame([&greys, &greys, &greys], &container);
        assert_eq!(grey.color, ColorInfo::default());
        let planes = crate::plane_colour::plane_picture(&grey).unwrap();
        for (value, luma) in planes.y.iter().enumerate() {
            let exact = 16.0 + 219.0 * value as f64 / 1023.0;
            assert!((f64::from(*luma) - exact).abs() <= 0.503, "{value}: {luma}");
        }
        assert!(planes.u.iter().chain(planes.v.iter()).all(|c| *c == 128));
        let red = frame([&[1023; 4], &[0; 4], &[0; 4]], &container);
        let planes = crate::plane_colour::plane_picture(&red).unwrap();
        assert_eq!((planes.y[0], planes.u[0], planes.v[0]), (63, 102, 240));
        for (transfer, wanted) in [
            (Transfer::Pq, Transfer::Pq),
            (Transfer::Hlg, Transfer::Hlg),
            (Transfer::Srgb, Transfer::Bt709),
        ] {
            let container = ContainerColour {
                transfer: Some(transfer),
                primaries: Some(Primaries::Bt2020),
                ..ContainerColour::default()
            };
            let color = frame([&[512; 4], &[512; 4], &[512; 4]], &container).color;
            assert_eq!(
                (color.transfer, color.primaries, color.matrix, color.range),
                (wanted, Primaries::Bt2020, Matrix::Bt709, Range::Limited)
            );
        }
    }
}
