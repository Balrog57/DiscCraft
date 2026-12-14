//! M12.54: an HD transcode kept on the graphics card. NVIDIA's decoder interface (NVDECODE: `nvcuvid.h` and
//! `cuviddec.h` of the Video Codec Interface 13.1.24, MIT, docs/adr/0002-gpu-conversion.md) decodes the source and
//! scales it there to the stream's size, and NVIDIA's encoder ([`crate::nvenc`]) codes the pictures from the card's
//! memory: no picture comes back to the processor. Decoding on the processor was the slow part of a 4K or 10-bit
//! source (a 10-bit 4K HEVC came out at 20 pictures a second).
//!
//! Driven as NVIDIA's NVDECODE Video Decoder API Programming Guide describes, from the headers' declarations only: the
//! driver's `nvcuvid.dll` parses the coded stream (`cuvidCreateVideoParser`, `cuvidParseVideoData`) and calls back with
//! the sequence (the decoder is made then, `cuvidCreateDecoder`: its output cropped to the display area and scaled to
//! the target size, NV12 also from a 10-bit source when the card offers it, `cuvidGetDecoderCaps`), with each picture
//! to decode (`cuvidDecodePicture`) and with each picture to show, in display order. A shown picture is mapped
//! (`cuvidMapVideoFrame64`), copied into a buffer of the CUDA context's (the encoder's registered input) and coded.
//!
//! M12.56: a picture of another shape is scaled into its place in the frame (the decoder's target rectangle), the
//! bands beside or above and below it filled black on the card; each picture is held until the next one's time is
//! known, then coded for each of the stream's frames it shows at (none, one or several: another frame rate); the
//! frames can be coded as their two fields (an interlaced format's H.264).
//!
//! M12.57: a picture its file shows turned (a phone held upright) is scaled by the decoder at its coded orientation
//! and turned into its place in the frame by DiscCraft's own kernels (`nvdec/kernels.ptx`, PTX the driver compiles).
//! M12.58: a picture in colours the planes do not take (HDR: HLG or PQ; BT.2020) is converted by a table of its
//! colours ([`GpuColours`]), which the kernels interpolate, the decoder giving 16-bit samples of a 10-bit source.
//!
//! M12.69: an interlaced picture whose fields do not stay apart (a progressive disc, another frame rate or height) is
//! made the moments of its two fields by DiscCraft's own deinterlacer and scaler in kernels ([`GpuMoments`],
//! `nvdec/moments.rs`), the decoder giving each frame woven and unscaled: each moment a picture at its own time, or the
//! two woven into one frame's fields. M12.70: a progressive picture of another size than its place is scaled by the same
//! kernels ([`GpuScale`], `nvdec/scale.rs`), not by the decoder, after it is turned and its colours are converted.
//!
//! The structures are zeroed blocks with their fields at the headers' offsets ([`layout`], generated from the headers
//! by `scripts/nvenc/nvdec_layout.c`).

use crate::hw_video::{HwPacket, HwVideoConfig};

#[cfg(windows)]
mod layout;
#[cfg(windows)]
#[allow(unsafe_code)]
mod moments;
#[cfg(windows)]
#[allow(unsafe_code)]
mod scale;

/// More decode surfaces than the stream's least (NVIDIA's guide: the least decodes correctly, a few more keep the
/// decoder busy).
#[cfg_attr(not(windows), allow(dead_code))]
const EXTRA_SURFACES: u32 = 4;
/// The most decode surfaces a decoder takes.
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_SURFACES: u32 = 32;

/// The decode surfaces a decoder is made with for a sequence that needs at least `least`.
#[cfg_attr(not(windows), allow(dead_code))]
fn decode_surfaces(least: u8) -> u32 {
    (u32::from(least) + EXTRA_SURFACES).clamp(1, MAX_SURFACES)
}

/// M6.673: what the sequence callback answers for a later sequence header of the same size, the decoder made for the
/// first one with `made` surfaces: `made` itself. An answer above 1 sets the parser's count of decode surfaces
/// (nvcuvid.h, `PFNVIDSEQUENCECALLBACK`), so the picture indices the parser gives `cuvidDecodePicture` stay below it
/// only while the answer is the decoder's own count; a header that needs more than the decoder has is refused (before
/// M6.673 the header's own count went back, and a stream whose later header asked for more surfaces could have
/// pictures decoded into surfaces the decoder does not have).
#[cfg_attr(not(windows), allow(dead_code))]
fn repeated_surfaces(made: u32, least: u8) -> Result<u32, String> {
    if u32::from(least) > made {
        return Err(format!(
            "NVDEC: the stream needs {least} decode surfaces now, the decoder has {made}"
        ));
    }
    Ok(made)
}

/// M6.673: runs a parser callback's `work` (it runs inside the driver's `cuvidParseVideoData`): its answer, or 0 and
/// the error — a returned one, or a panic's message (a panic must not unwind into the driver; AGENTS.md rule 1).
#[cfg_attr(not(windows), allow(dead_code))]
fn guarded(work: impl FnOnce() -> Result<i32, String>) -> (i32, Option<String>) {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
        Ok(Ok(answer)) => (answer, None),
        Ok(Err(error)) => (0, Some(error)),
        Err(payload) => {
            let said = payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a panic".to_owned());
            (0, Some(format!("NVDEC: the decoding stopped ({said})")))
        }
    }
}

/// A coded video NVIDIA's decoder takes here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuSourceCodec {
    /// MPEG-2 video.
    Mpeg2,
    /// H.264.
    H264,
    /// HEVC (8 or 10 bits, 4:2:0).
    Hevc,
}

/// M12.58: a source's colours as a table: for each point of a grid of Y'CbCr code values (`points` a side, spread
/// evenly over the codes of `bits`, Y' slowest and Cr fastest), its BT.709 Y'CbCr at 16–235 (three values a point).
#[derive(Debug, Clone, PartialEq)]
pub struct GpuColours {
    /// The source's bits a sample (8 to 10).
    pub bits: u32,
    /// The grid's points along each axis.
    pub points: u32,
    /// `points`³ x 3 values.
    pub table: Vec<f32>,
}

/// Where a [`GpuTranscoder`]'s pictures go (M12.56).
#[derive(Debug, Clone, PartialEq)]
pub struct GpuPlace {
    /// The size of the source's pictures as they are shown (turned, if [`GpuPlace::turn`] turns them): a stream whose
    /// display area is another size (cropped otherwise than the caller sees it) is refused (`None`: any size).
    pub shown: Option<(u32, u32)>,
    /// The rectangle of the frame they are scaled into: left, top, width and height, each even; the rest is black.
    pub area: [u32; 4],
    /// M12.57: how they are turned to be shown: a, b, c, d of the matrix that takes a coded sample (x, y) to
    /// (a x + c y, b x + d y), each -1, 0 or 1 (ISO/IEC 14496-12's track matrix; [`GpuPlace::UPRIGHT`]: not turned).
    pub turn: [i32; 4],
    /// M12.58: the table that converts their colours, or none (already BT.709 at 16–235).
    pub colours: Option<GpuColours>,
    /// M12.60: an interlaced stream is taken, its two fields kept apart: decoded woven (each frame's lines as the
    /// fields have them), scaled across only (its area as high as the pictures shown) and not turned. M12.69: with
    /// [`GpuPlace::moments`], at another height too: each frame's lines woven from its two fields' moments.
    pub fields: bool,
    /// M6.785: each frame coded is woven of two of a progressive stream's pictures: the times [`GpuTimes`] gives are
    /// its fields', two in turn for each frame (the frame's time both), the top field's lines from the picture given the
    /// first and the bottom field's from the one given the second.
    pub pairs: bool,
    /// M12.70: how the pictures (M12.69: the moments of their fields) are scaled into the area by the kernels, from
    /// the size [`GpuPlace::shown`] (which must be given), turned and their colours converted before. None: by the
    /// decoder, if the area is of another size than they are (the moments' must be of the same).
    pub scale: Option<GpuScale>,
    /// M12.69: an interlaced stream is taken and each frame made the moments of its two fields ([`GpuMoments`]), each
    /// scaled into the area as a whole picture: two pictures a frame, the first field's at the frame's time and the
    /// second's half a frame later; with [`GpuPlace::fields`], one picture a frame, the lines of its top field the top
    /// field's moment's and those of its bottom field the other's ([`GpuPlace::scale`] must be given). Not turned and
    /// its colours not converted; [`GpuPlace::shown`] must be given.
    pub moments: Option<GpuMoments>,
}

impl GpuPlace {
    /// Not turned.
    pub const UPRIGHT: [i32; 4] = [1, 0, 0, 1];
}

/// M12.69: the weights a scaler gives each output sample's source samples along an axis, the same number for each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuTaps {
    /// The weights of each output sample.
    pub count: u32,
    /// Each output sample's first source sample.
    pub first: Vec<u32>,
    /// `count` weights for each output sample in turn (1 << 14 in all a sample).
    pub weights: Vec<i32>,
}

impl GpuTaps {
    /// Whether the taps are those of `outputs` samples, each of samples among `inputs` (the kernels read where they
    /// say).
    #[cfg_attr(not(windows), allow(dead_code))]
    fn fit(&self, inputs: u32, outputs: u32) -> bool {
        let count = usize::try_from(self.count).unwrap_or(usize::MAX);
        outputs > 0
            && self.count > 0
            && usize::try_from(outputs).ok() == Some(self.first.len())
            && self.first.len().checked_mul(count) == Some(self.weights.len())
            && self.first.iter().all(|first| {
                first
                    .checked_add(self.count)
                    .is_some_and(|past| past <= inputs)
            })
    }
}

/// The largest side of a picture the kernels take.
#[cfg_attr(not(windows), allow(dead_code))]
const LARGEST: u32 = 0x7FFF;

/// M12.69 / M12.70: how pictures are scaled into their area ([`GpuPlace::scale`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuScale {
    /// How the luma is scaled from the size shown to the area: across and down.
    pub luma: [GpuTaps; 2],
    /// How the chroma is scaled (half the luma's size each way): across and down.
    pub chroma: [GpuTaps; 2],
}

impl GpuScale {
    /// Whether pictures `shown` large can be scaled to `area`'s size: both even, and the taps those of the two sizes.
    ///
    /// # Errors
    ///
    /// When they cannot.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn check(&self, shown: (u32, u32), area: (u32, u32)) -> Result<(), String> {
        let sizes = [shown.0, shown.1, area.0, area.1];
        let taken = |value: &u32| value.is_multiple_of(2) && (2..=LARGEST).contains(value);
        if !sizes.iter().all(taken) {
            return Err("GPU transcode: pictures of an even size only".to_string());
        }
        let [luma_across, luma_down] = &self.luma;
        let [chroma_across, chroma_down] = &self.chroma;
        if luma_across.fit(shown.0, area.0)
            && luma_down.fit(shown.1, area.1)
            && chroma_across.fit(shown.0 / 2, area.0 / 2)
            && chroma_down.fit(shown.1 / 2, area.1 / 2)
        {
            Ok(())
        } else {
            Err("GPU transcode: the scaler's taps are not of the pictures' sizes".to_string())
        }
    }
}

/// M12.69: how an interlaced stream's frames are made the moments of their fields ([`GpuPlace::moments`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuMoments {
    /// Whether the top field comes first in time (the source's order, as the other paths take it).
    pub top_first: bool,
    /// Half a frame of the source (100 ns): how long after the frame's time its second field's moment is.
    pub half: i64,
    /// The time (100 ns) the pictures wanted start at: the moments of frames well before it are not made (a clip cut
    /// from a long recording).
    pub from: i64,
}

impl GpuMoments {
    /// Whether the frame shown at `time` is neither among the pictures wanted nor beside one: it and the two after it
    /// end before [`GpuMoments::from`].
    #[cfg_attr(not(windows), allow(dead_code))]
    fn passed(&self, time: i64) -> bool {
        time.saturating_add(self.half.max(0).saturating_mul(6)) < self.from
    }

    /// Whether pictures `shown` large can be made the moments of their fields: of an even size, at least two lines of
    /// chroma.
    ///
    /// # Errors
    ///
    /// When they cannot.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn check(shown: (u32, u32)) -> Result<(), String> {
        let even = shown.0.is_multiple_of(2) && shown.1.is_multiple_of(2);
        if even && (2..=LARGEST).contains(&shown.0) && (4..=LARGEST).contains(&shown.1) {
            Ok(())
        } else {
            Err("GPU transcode: interlaced pictures of an even size only".to_string())
        }
    }
}

/// M12.69: the lines of a frame's first field (`second` false) or its second: the top one's (0, 2, 4, …: `0`) or the
/// bottom one's (`1`).
#[cfg_attr(not(windows), allow(dead_code))]
fn field_parity(top_first: bool, second: bool) -> u32 {
    u32::from(top_first == second)
}

/// M12.69: the rows of a plane of `rows` rows that belong to the field of `parity` (0 the top: rows 0, 2, 4, …).
#[cfg_attr(not(windows), allow(dead_code))]
fn field_rows(rows: u32, parity: u32) -> u32 {
    rows.saturating_add(1).saturating_sub(parity.min(1)) / 2
}

/// The times (100 ns) at which to code a picture shown at the first time, the next picture shown at the second
/// (`None`: it is the last): none, one or several. M6.785: with [`GpuPlace::pairs`], the times of the frames whose
/// fields show it, a frame's once for each field.
pub type GpuTimes<'a> = dyn FnMut(i64, Option<i64>) -> Vec<i64> + 'a;

/// A transcode on the graphics card: the source's coded stream in, the stream's access units out (H.264 for a
/// Blu-ray, coded as frames or, M12.56, as their fields).
pub struct GpuTranscoder {
    inner: imp::Transcoder,
}

impl std::fmt::Debug for GpuTranscoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuTranscoder").finish_non_exhaustive()
    }
}

impl GpuTranscoder {
    /// A decoder for `codec` and an encoder for `config` on the first NVIDIA card, the decoder's pictures scaled
    /// into `place`'s area of `config`'s frame.
    ///
    /// # Errors
    ///
    /// When there is no NVIDIA card, decoder or encoder, or one of them refuses.
    pub fn open(
        codec: GpuSourceCodec,
        config: &HwVideoConfig,
        place: &GpuPlace,
    ) -> Result<Self, String> {
        imp::Transcoder::open(codec, config, place).map(|inner| Self { inner })
    }

    /// Gives the decoder `data` (a part of the coded stream: Annex B, or an MPEG-2 elementary stream) shown at `pts`
    /// (100 ns; `None`: the decoder counts on from the last). Each picture the decoder showed before the last is
    /// coded at the times `times` gives it, from its own time and the next picture's: the access units coded.
    ///
    /// # Errors
    ///
    /// When the stream cannot be decoded, its picture size changes, or the encoder fails.
    pub fn push(
        &mut self,
        data: &[u8],
        pts: Option<i64>,
        times: &mut GpuTimes<'_>,
    ) -> Result<Vec<HwPacket>, String> {
        self.inner.push(data, pts, times)
    }

    /// The end of the coded stream: the pictures the decoder held back, the last one's times asked with no next
    /// picture (`times` as in [`GpuTranscoder::push`]), and the encoder's last access units.
    ///
    /// # Errors
    ///
    /// As [`GpuTranscoder::push`].
    pub fn finish(&mut self, times: &mut GpuTimes<'_>) -> Result<Vec<HwPacket>, String> {
        self.inner.finish(times)
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use std::ffi::c_void;

    use windows::core::{s, w};

    use super::layout::{
        CHROMA_FORMAT_420, CODEC_H264, CODEC_HEVC, CODEC_MPEG2, CREATE_PREFER_CUVID,
        CUVID_PKT_ENDOFSTREAM, CUVID_PKT_TIMESTAMP, CUVIDDECODECAPS__BIT_DEPTH_MINUS8,
        CUVIDDECODECAPS__CHROMA_FORMAT, CUVIDDECODECAPS__CODEC_TYPE, CUVIDDECODECAPS__IS_SUPPORTED,
        CUVIDDECODECAPS__MAX_HEIGHT, CUVIDDECODECAPS__MAX_WIDTH,
        CUVIDDECODECAPS__OUTPUT_FORMAT_MASK, CUVIDDECODECAPS_SIZE,
        CUVIDDECODECREATEINFO__BIT_DEPTH_MINUS8, CUVIDDECODECREATEINFO__CHROMA_FORMAT,
        CUVIDDECODECREATEINFO__CODEC_TYPE, CUVIDDECODECREATEINFO__CREATION_FLAGS,
        CUVIDDECODECREATEINFO__DEINTERLACE_MODE, CUVIDDECODECREATEINFO__DISPLAY_AREA_BOTTOM,
        CUVIDDECODECREATEINFO__DISPLAY_AREA_LEFT, CUVIDDECODECREATEINFO__DISPLAY_AREA_RIGHT,
        CUVIDDECODECREATEINFO__DISPLAY_AREA_TOP, CUVIDDECODECREATEINFO__HEIGHT,
        CUVIDDECODECREATEINFO__MAX_HEIGHT, CUVIDDECODECREATEINFO__MAX_WIDTH,
        CUVIDDECODECREATEINFO__NUM_DECODE_SURFACES, CUVIDDECODECREATEINFO__NUM_OUTPUT_SURFACES,
        CUVIDDECODECREATEINFO__OUTPUT_FORMAT, CUVIDDECODECREATEINFO__TARGET_HEIGHT,
        CUVIDDECODECREATEINFO__TARGET_RECT_BOTTOM, CUVIDDECODECREATEINFO__TARGET_RECT_LEFT,
        CUVIDDECODECREATEINFO__TARGET_RECT_RIGHT, CUVIDDECODECREATEINFO__TARGET_RECT_TOP,
        CUVIDDECODECREATEINFO__TARGET_WIDTH, CUVIDDECODECREATEINFO__WIDTH,
        CUVIDDECODECREATEINFO_SIZE, CUVIDEOFORMAT__BIT_DEPTH_LUMA_MINUS8,
        CUVIDEOFORMAT__CHROMA_FORMAT, CUVIDEOFORMAT__CODEC, CUVIDEOFORMAT__CODED_HEIGHT,
        CUVIDEOFORMAT__CODED_WIDTH, CUVIDEOFORMAT__DISPLAY_AREA_BOTTOM,
        CUVIDEOFORMAT__DISPLAY_AREA_LEFT, CUVIDEOFORMAT__DISPLAY_AREA_RIGHT,
        CUVIDEOFORMAT__DISPLAY_AREA_TOP, CUVIDEOFORMAT__MIN_NUM_DECODE_SURFACES,
        CUVIDEOFORMAT__PROGRESSIVE_SEQUENCE, CUVIDEOFORMAT_SIZE,
        CUVIDPARSERDISPINFO__PICTURE_INDEX, CUVIDPARSERDISPINFO__TIMESTAMP,
        CUVIDPARSERDISPINFO_SIZE, CUVIDPARSERPARAMS__CLOCK_RATE, CUVIDPARSERPARAMS__CODEC_TYPE,
        CUVIDPARSERPARAMS__DECODE_PICTURE, CUVIDPARSERPARAMS__DISPLAY_PICTURE,
        CUVIDPARSERPARAMS__MAX_DISPLAY_DELAY, CUVIDPARSERPARAMS__MAX_NUM_DECODE_SURFACES,
        CUVIDPARSERPARAMS__SEQUENCE_CALLBACK, CUVIDPARSERPARAMS__USER_DATA, CUVIDPARSERPARAMS_SIZE,
        CUVIDPROCPARAMS__PROGRESSIVE_FRAME, CUVIDPROCPARAMS_SIZE, CUVIDSOURCEDATAPACKET__FLAGS,
        CUVIDSOURCEDATAPACKET__PAYLOAD, CUVIDSOURCEDATAPACKET__PAYLOAD_SIZE,
        CUVIDSOURCEDATAPACKET__TIMESTAMP, CUVIDSOURCEDATAPACKET_SIZE, DEINTERLACE_MODE_WEAVE,
        SURFACE_FORMAT_NV12, SURFACE_FORMAT_P016,
    };
    use super::moments::Moments;
    use super::scale::{Frames, Scaler};
    use super::{GpuPlace, GpuSourceCodec, GpuTimes, field_rows};
    use crate::cuda::imp::{Context, Library, function};
    use crate::hw_video::{HwPacket, HwVideoConfig};
    use crate::nvenc::{Block, NvencEncoder};

    type Status = i32;
    type CreateParser = unsafe extern "system" fn(*mut *mut c_void, *mut c_void) -> Status;
    type WithPointer = unsafe extern "system" fn(*mut c_void, *mut c_void) -> Status;
    type DestroyOne = unsafe extern "system" fn(*mut c_void) -> Status;
    type MapFrame =
        unsafe extern "system" fn(*mut c_void, i32, *mut u64, *mut u32, *mut c_void) -> Status;
    type UnmapFrame = unsafe extern "system" fn(*mut c_void, u64) -> Status;
    type Callback = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;

    /// The decoder's own output surfaces (each picture is copied out of its surface before the next is mapped).
    const OUTPUT_SURFACES: u32 = 2;
    /// The most pictures held between one hand-over of data and its coding (a picture's buffer each).
    const MAX_HELD: usize = 64;
    /// Black in NV12 at 16–235: the luma's byte and the chroma's (both Cb and Cr).
    const BLACK: (u8, u8) = (16, 128);
    /// DiscCraft's kernels that turn a picture (M12.57) and convert its colours (M12.58), PTX compiled by the driver
    /// when loaded.
    const KERNELS_PTX: &str = include_str!("nvdec/kernels.ptx");
    /// The threads of a block of the kernels (x and y).
    const BLOCK: u32 = 16;
    /// The rows of a turned picture's buffer are this many bytes apart, rounded up from its width.
    const PITCH_ALIGN: u32 = 256;

    /// The decoder interface's functions used here.
    #[derive(Clone, Copy)]
    struct Functions {
        create_parser: CreateParser,
        parse: WithPointer,
        destroy_parser: DestroyOne,
        caps: DestroyOne,
        create_decoder: CreateParser,
        decode: WithPointer,
        destroy_decoder: DestroyOne,
        map: MapFrame,
        unmap: UnmapFrame,
    }

    /// The module of DiscCraft's kernels and its kernels.
    #[derive(Clone, Copy)]
    struct Kernels {
        module: *mut c_void,
        /// Turn a plane of bytes (luma), of pairs of bytes (interleaved chroma).
        turn_bytes: *mut c_void,
        turn_pairs: *mut c_void,
        /// Convert a picture's colours by a table: its luma, its chroma.
        table_luma: *mut c_void,
        table_chroma: *mut c_void,
    }

    /// M12.58: a colour table in device memory.
    struct Table {
        device: u64,
        points: u32,
        bits: u32,
    }

    /// What the parser's callbacks work on: they run inside `cuvidParseVideoData`, on the transcoder's thread, while
    /// the transcoder holds no reference to it.
    struct State {
        functions: Functions,
        /// The transcoder's CUDA context (boxed, so it stays where it is), current while the parser runs.
        context: *const Context,
        codec: u32,
        target: (u32, u32),
        /// Where the pictures go in the target frame, and the size they are shown at in the stream.
        place: GpuPlace,
        /// M12.57: for a turned picture (M12.58: or one whose colours are converted), DiscCraft's kernels.
        kernels: Option<Kernels>,
        /// M12.58: the table that converts the colours.
        table: Option<Table>,
        /// M12.69: for an interlaced picture whose fields are made their moments, what makes them.
        moments: Option<Moments>,
        /// M12.70: what scales the other pictures into their place, when the decoder does not.
        scaler: Option<Scaler>,
        /// M12.70: a picture turned or its colours converted at its own size, before it is scaled (0: none).
        whole: u64,
        /// Whether the decoder gives 16-bit samples (P016: a 10-bit source whose colours are converted).
        wide: bool,
        decoder: *mut c_void,
        /// The coded size the decoder was made for.
        coded: (u32, u32),
        /// M6.673: the decode surfaces the decoder was made with.
        surfaces: u32,
        /// The pictures shown, in display order, taken out of the decoder: their buffers, pitch and times.
        shown: Vec<(u64, u32, i64)>,
        /// Buffers free for the next pictures, and every buffer made (freed at the end).
        free: Vec<u64>,
        made: Vec<u64>,
        error: Option<String>,
    }

    /// Whether `turn` turns a picture a quarter (its width and height change places).
    fn quarter(turn: [i32; 4]) -> bool {
        turn[0] == 0
    }

    /// The bytes a row of `width` samples takes in a frame the kernels write: rounded up to [`PITCH_ALIGN`].
    fn pitch_of(width: u32) -> u32 {
        width.div_ceil(PITCH_ALIGN).saturating_mul(PITCH_ALIGN)
    }

    /// The bytes of an NV12 frame of `pitch` bytes a row and `rows` rows of luma: those and its chroma's.
    fn nv12_bytes(pitch: u32, rows: u32) -> usize {
        let rows = usize::try_from(rows).unwrap_or(0);
        let luma = usize::try_from(pitch).unwrap_or(0).saturating_mul(rows);
        luma.saturating_add(luma / 2)
    }

    impl State {
        /// Whether the decoder's surface is the picture alone (the kernels put it into its place in the frame), not the
        /// whole frame with the picture where it goes.
        fn alone(&self) -> bool {
            self.kernels.is_some() || self.place.moments.is_some() || self.place.scale.is_some()
        }

        /// The size the decoder scales the pictures to: the frame itself when the kernels do nothing to them (the
        /// decoder puts them in their place); their place in the frame when the kernels turn them or convert their
        /// colours; M12.69 / M12.70: the size they are shown at (not scaled) when the kernels scale them or make their
        /// fields' moments. At their coded orientation when the kernels turn them.
        fn surface(&self) -> (u32, u32) {
            if !self.alone() {
                return self.target;
            }
            let (width, height) = self.unplaced();
            if quarter(self.place.turn) {
                (height, width)
            } else {
                (width, height)
            }
        }

        /// The size of the pictures after the kernels turned them and converted their colours, before they are scaled:
        /// the size shown, or when the decoder has scaled them their place's in the frame.
        fn unplaced(&self) -> (u32, u32) {
            let [_, _, width, height] = self.place.area;
            let scaled_here = self.place.moments.is_some() || self.place.scale.is_some();
            match self.place.shown {
                Some(shown) if scaled_here => shown,
                _ => (width, height),
            }
        }

        /// Takes the shown picture in surface `index` out of the decoder into a buffer of the context's: mapped (its
        /// display area scaled to the target size, NV12 at a pitch the decoder picks), copied (M12.57: or turned into
        /// its place), and given back.
        fn take_picture(&mut self, index: i32, time: i64) -> Result<(), String> {
            let moments = self.place.moments.as_ref();
            if moments.is_some_and(|moments| moments.passed(time)) {
                return Ok(());
            }
            // SAFETY: the context is boxed by the transcoder and dropped after its parser.
            let context = unsafe { &*self.context };
            let mut process = Block::new(CUVIDPROCPARAMS_SIZE);
            process.put_u32(CUVIDPROCPARAMS__PROGRESSIVE_FRAME, 1);
            let (mut device, mut pitch) = (0u64, 0u32);
            // SAFETY: the decoder and a surface index the parser shows; valid out-pointers and a block the structure's
            // size; the context is current.
            let status = unsafe {
                (self.functions.map)(
                    self.decoder,
                    index,
                    &raw mut device,
                    &raw mut pitch,
                    process.words.as_mut_ptr().cast(),
                )
            };
            if status != 0 || device == 0 {
                return Err(format!(
                    "NVDEC: a decoded picture could not be read (error {status})"
                ));
            }
            // The copy runs on the card: done before the surface goes back to the decoder.
            let taken = if self.place.moments.is_some() {
                self.take_fields(context, (device, pitch), time)
            } else {
                self.take_whole(context, (device, pitch), time)
            };
            // SAFETY: the picture mapped above, unmapped once, after its copy is done.
            let _ = unsafe { (self.functions.unmap)(self.decoder, device) };
            taken
        }

        /// The frame the kernels write: the pictures' place in it and its size in device memory.
        fn frames(&self) -> Frames {
            Frames {
                area: self.place.area,
                pitch: pitch_of(self.target.0),
                rows: self.target.1,
            }
        }

        /// The bytes of a frame of `pitch` bytes a row: its luma and its chroma.
        fn frame_bytes(&self, pitch: u32) -> usize {
            nv12_bytes(pitch, self.target.1)
        }

        /// A buffer for a frame of `bytes` bytes: one free again, or a new one.
        fn buffer(&mut self, context: &Context, bytes: usize) -> Result<u64, String> {
            match self.free.pop() {
                Some(buffer) => Ok(buffer),
                None if self.made.len() < MAX_HELD => {
                    let buffer = context.alloc(bytes)?;
                    self.made.push(buffer);
                    Ok(buffer)
                }
                None => Err("NVDEC: too many pictures held".to_string()),
            }
        }

        /// The decoder's picture at `device` (`pitch` bytes a row), shown at `time`, copied into its place in a frame
        /// (M12.57: or turned, M12.58: or its colours converted, M12.70: then scaled).
        fn take_whole(
            &mut self,
            context: &Context,
            (device, pitch): (u64, u32),
            time: i64,
        ) -> Result<(), String> {
            // A picture of the kernels goes to a frame of its own pitch; otherwise the frame is the decoder's surface.
            let frames = self.frames();
            let frame_pitch = if self.alone() { frames.pitch } else { pitch };
            let bytes = self.frame_bytes(frame_pitch);
            let buffer = self.buffer(context, bytes)?;
            match (&self.scaler, self.kernels) {
                (None, None) => context.copy(buffer, device, bytes)?,
                (None, Some(kernels)) => {
                    self.apply(context, kernels, (buffer, frames), (device, pitch))?;
                }
                (Some(scaler), None) => scaler.picture(context, (device, pitch), buffer, None)?,
                // As the processor's path does: the whole picture turned or converted, then scaled.
                (Some(scaler), Some(kernels)) => {
                    let whole = self.whole_frame();
                    self.apply(context, kernels, (self.whole, whole), (device, pitch))?;
                    scaler.picture(context, (self.whole, whole.pitch), buffer, None)?;
                }
            }
            self.fill_bands(context, buffer, frame_pitch)?;
            context.synchronize()?;
            self.shown.push((buffer, frame_pitch, time));
            Ok(())
        }

        /// M12.70: the frame of a picture turned or converted at its own size ([`State::whole`]), all of it.
        fn whole_frame(&self) -> Frames {
            let (width, height) = self.unplaced();
            Frames {
                area: [0, 0, width, height],
                pitch: pitch_of(width),
                rows: height,
            }
        }

        /// M12.57: turns the decoder's picture at `surface` (its address and bytes a row) into its place in the frame
        /// `to`; M12.58: its colours converted too when there is a table.
        fn apply(
            &self,
            context: &Context,
            kernels: Kernels,
            to: (u64, Frames),
            surface: (u64, u32),
        ) -> Result<(), String> {
            match &self.table {
                Some(table) => self.convert(context, (kernels, table), to, surface),
                None => self.turn(
                    context,
                    (kernels.turn_bytes, kernels.turn_pairs),
                    to,
                    surface,
                ),
            }
        }

        /// M12.69: the decoder's woven picture at `device` (`pitch` bytes a row), shown at `time`, kept as the frame
        /// after the last, whose moments are made now that it is there.
        fn take_fields(
            &mut self,
            context: &Context,
            surface: (u64, u32),
            time: i64,
        ) -> Result<(), String> {
            let Some(moments) = self.moments.as_mut() else {
                return Err("GPU transcode: no kernels for the fields' moments".to_string());
            };
            moments.take(context, surface, time)?;
            self.make_moments(context)?;
            context.synchronize()
        }

        /// M12.69: the moments of the last picture whose neighbours are known, as pictures of their own (the second
        /// field's half a frame later) or woven into one frame; the next picture's turn then.
        fn make_moments(&mut self, context: &Context) -> Result<(), String> {
            // Out of the state while its buffers are taken, and back.
            let Some(mut moments) = self.moments.take() else {
                return Ok(());
            };
            let made = self.moments_of(context, &moments);
            moments.advance();
            self.moments = Some(moments);
            made
        }

        /// [`State::make_moments`]' pictures.
        fn moments_of(&mut self, context: &Context, moments: &Moments) -> Result<(), String> {
            let Some([first, second]) = moments.next() else {
                return Ok(());
            };
            let pitch = self.frames().pitch;
            let bytes = self.frame_bytes(pitch);
            if self.place.fields {
                let buffer = self.buffer(context, bytes)?;
                moments.make(context, false, true, buffer)?;
                moments.make(context, true, true, buffer)?;
                self.fill_bands(context, buffer, pitch)?;
                self.shown.push((buffer, pitch, first));
                return Ok(());
            }
            for (is_second, time) in [(false, first), (true, second)] {
                let buffer = self.buffer(context, bytes)?;
                moments.make(context, is_second, false, buffer)?;
                self.fill_bands(context, buffer, pitch)?;
                self.shown.push((buffer, pitch, time));
            }
            Ok(())
        }

        /// M12.69: at the end of the stream, the moments of the last picture (nothing after it).
        fn last_moments(&mut self) -> Result<(), String> {
            // SAFETY: the context is boxed by the transcoder and dropped after its parser.
            let context = unsafe { &*self.context };
            self.make_moments(context)?;
            context.synchronize()
        }

        /// M12.57: turns the decoder's picture at `from` (`from_pitch` bytes a row, its chroma after [`State::surface`]'s
        /// rows) into its place in the frame at `to`, its luma and its chroma.
        fn turn(
            &self,
            context: &Context,
            (bytes_kernel, pairs_kernel): (*mut c_void, *mut c_void),
            (to, frames): (u64, Frames),
            (from, from_pitch): (u64, u32),
        ) -> Result<(), String> {
            let [_, _, width, height] = frames.area;
            let surface_rows = u64::from(self.surface().1);
            let from_chroma =
                from.saturating_add(u64::from(from_pitch).saturating_mul(surface_rows));
            // The luma a sample a byte; the chroma a pair of bytes a sample, half as many each way.
            for (kernel, chroma, from, size) in [
                (bytes_kernel, false, from, (width, height)),
                (pairs_kernel, true, from_chroma, (width / 2, height / 2)),
            ] {
                let place = frames.place(to, chroma);
                self.turn_plane(context, kernel, place, (from, from_pitch), size)?;
            }
            Ok(())
        }

        /// The kernels' matrix for an output of `columns` x `rows`: output (x, y) reads the source at the transposed
        /// turn's (a x + b y, c x + d y), moved back into it (m00, m01, o0, m10, m11, o1; 32-bit, wrapping).
        fn matrix(&self, (columns, rows): (u32, u32)) -> [u32; 6] {
            let [a, b, c, d] = self.place.turn;
            let last = |factor: i32, along: u32| {
                if factor < 0 {
                    along.saturating_sub(1)
                } else {
                    0
                }
            };
            [
                a.cast_unsigned(),
                b.cast_unsigned(),
                last(a, columns).wrapping_add(last(b, rows)),
                c.cast_unsigned(),
                d.cast_unsigned(),
                last(c, columns).wrapping_add(last(d, rows)),
            ]
        }

        /// M12.58: converts the decoder's picture at `from` (`from_pitch` bytes a row, its chroma after
        /// [`State::surface`]'s rows) by the table into its place in the frame at `to`, turned as the place says: its
        /// luma, then its chroma.
        fn convert(
            &self,
            context: &Context,
            (kernels, table): (Kernels, &Table),
            (to, frames): (u64, Frames),
            (mut from, mut from_pitch): (u64, u32),
        ) -> Result<(), String> {
            let [_, _, mut width, mut height] = frames.area;
            let mut chroma = from
                .saturating_add(u64::from(from_pitch).saturating_mul(u64::from(self.surface().1)));
            let [mut m00, mut m01, mut o0, mut m10, mut m11, mut o1] = self.matrix((width, height));
            let mut wide = u32::from(self.wide);
            // The samples' values to the table's grid: 16-bit samples hold the source's bits at their top.
            let full = if self.wide {
                ((1u32 << table.bits) - 1) << (16 - table.bits)
            } else {
                255
            };
            let mut scale = (table.points - 1) as f32 / full as f32;
            let (mut device, mut points) = (table.device, table.points);
            for (kernel, (mut place, mut to_pitch), (columns, rows)) in [
                (kernels.table_luma, frames.place(to, false), (width, height)),
                (
                    kernels.table_chroma,
                    frames.place(to, true),
                    (width / 2, height / 2),
                ),
            ] {
                let mut arguments: [*mut c_void; 17] = [
                    (&raw mut place).cast(),
                    (&raw mut to_pitch).cast(),
                    (&raw mut from).cast(),
                    (&raw mut from_pitch).cast(),
                    (&raw mut width).cast(),
                    (&raw mut height).cast(),
                    (&raw mut m00).cast(),
                    (&raw mut m01).cast(),
                    (&raw mut o0).cast(),
                    (&raw mut m10).cast(),
                    (&raw mut m11).cast(),
                    (&raw mut o1).cast(),
                    (&raw mut chroma).cast(),
                    (&raw mut wide).cast(),
                    (&raw mut scale).cast(),
                    (&raw mut device).cast(),
                    (&raw mut points).cast(),
                ];
                let blocks = (columns.div_ceil(BLOCK), rows.div_ceil(BLOCK));
                // SAFETY: `table_luma` and `table_chroma` of `kernels.ptx` take exactly (u64, u32, u64, u32, u32 x 8,
                // u64, u32, f32, u64, u32), as these values are; each thread inside the area (the chroma's: half each
                // way) writes one sample (one pair) of the frame buffer's area, inside the frame as `open` checked
                // (or of the whole of `State::whole`), and reads the mapped surface's samples at the matrix's positions, within its size, and the table's
                // points, clamped to its `points`³ (uploaded whole by `start`).
                unsafe { context.launch(kernel, (blocks, (BLOCK, BLOCK)), &mut arguments)? };
            }
            Ok(())
        }

        /// Runs `kernel` to fill `columns` x `rows` samples at `to` from the source plane at `from`, turned as the
        /// place says.
        fn turn_plane(
            &self,
            context: &Context,
            kernel: *mut c_void,
            (mut to, mut to_pitch): (u64, u32),
            (mut from, mut from_pitch): (u64, u32),
            (mut columns, mut rows): (u32, u32),
        ) -> Result<(), String> {
            let [mut m00, mut m01, mut o0, mut m10, mut m11, mut o1] = self.matrix((columns, rows));
            let mut arguments: [*mut c_void; 12] = [
                (&raw mut to).cast(),
                (&raw mut to_pitch).cast(),
                (&raw mut from).cast(),
                (&raw mut from_pitch).cast(),
                (&raw mut columns).cast(),
                (&raw mut rows).cast(),
                (&raw mut m00).cast(),
                (&raw mut m01).cast(),
                (&raw mut o0).cast(),
                (&raw mut m10).cast(),
                (&raw mut m11).cast(),
                (&raw mut o1).cast(),
            ];
            let blocks = (columns.div_ceil(BLOCK), rows.div_ceil(BLOCK));
            // SAFETY: `turn8` and `turn16` of `kernels.ptx` take exactly (u64, u32, u64, u32, u32 x 8), as these values are; each
            // thread inside `columns` x `rows` writes one sample of the frame buffer's area (inside the frame, as
            // `open` checked) or of `State::whole` and reads one of the mapped surface, the matrix keeping it within
            // the surface's size.
            unsafe { context.launch(kernel, (blocks, (BLOCK, BLOCK)), &mut arguments) }
        }

        /// Fills the frame in `buffer` (`pitch` bytes a row) outside the pictures' area black (nothing when they fill
        /// it).
        fn fill_bands(&self, context: &Context, buffer: u64, pitch: u32) -> Result<(), String> {
            let [x, y, width, height] = self
                .place
                .area
                .map(|value| usize::try_from(value).unwrap_or(0));
            let (frame_width, frame_height) = (
                usize::try_from(self.target.0).unwrap_or(0),
                usize::try_from(self.target.1).unwrap_or(0),
            );
            if (x, y, width, height) == (0, 0, frame_width, frame_height) {
                return Ok(());
            }
            let pitch = usize::try_from(pitch).unwrap_or(0);
            let (right, bottom) = (x.saturating_add(width), y.saturating_add(height));
            if right > frame_width || bottom > frame_height || frame_width > pitch {
                return Err("NVDEC: the pictures' area is outside the frame".to_string());
            }
            let chroma = buffer.saturating_add(
                u64::try_from(pitch.saturating_mul(frame_height)).unwrap_or(u64::MAX),
            );
            // Each plane's bands: above, below, left and right of the area, in its own rows (the chroma's are half as
            // many; a pair of chroma bytes is two pixels wide, so its columns are the luma's).
            for (plane, value, rows) in [(buffer, BLACK.0, 1), (chroma, BLACK.1, 2)] {
                let (top, area_rows, all_rows) = (y / rows, height / rows, frame_height / rows);
                let bands = [
                    (0, 0, frame_width, top),
                    (
                        0,
                        top + area_rows,
                        frame_width,
                        all_rows.saturating_sub(top + area_rows),
                    ),
                    (0, top, x, area_rows),
                    (right, top, frame_width - right, area_rows),
                ];
                for (left, row, band_width, band_rows) in bands {
                    let at = row.saturating_mul(pitch).saturating_add(left);
                    let to = plane.saturating_add(u64::try_from(at).unwrap_or(u64::MAX));
                    context.fill(to, pitch, value, (band_width, band_rows))?;
                }
            }
            Ok(())
        }

        /// The sequence the parser found: makes the decoder for it (once). Gives the decode surfaces it takes.
        fn sequence(&mut self, format: &Block) -> Result<u32, String> {
            let codec = format.u32_at(CUVIDEOFORMAT__CODEC);
            let coded = (
                format.u32_at(CUVIDEOFORMAT__CODED_WIDTH),
                format.u32_at(CUVIDEOFORMAT__CODED_HEIGHT),
            );
            let least = format.byte(CUVIDEOFORMAT__MIN_NUM_DECODE_SURFACES);
            let surfaces = super::decode_surfaces(least);
            if !self.decoder.is_null() {
                return if coded == self.coded {
                    super::repeated_surfaces(self.surfaces, least)
                } else {
                    Err("NVDEC: the picture size changes within the stream".to_string())
                };
            }
            if codec != self.codec {
                return Err("NVDEC: the stream is not of the codec given".to_string());
            }
            if format.u32_at(CUVIDEOFORMAT__CHROMA_FORMAT) != CHROMA_FORMAT_420 {
                return Err("NVDEC: only 4:2:0 pictures are decoded here".to_string());
            }
            let interlaced = format.byte(CUVIDEOFORMAT__PROGRESSIVE_SEQUENCE) == 0;
            if interlaced
                && codec != CODEC_MPEG2
                && !self.place.fields
                && self.place.moments.is_none()
            {
                return Err("NVDEC: interlaced pictures are not decoded here".to_string());
            }
            let depth = u32::from(format.byte(CUVIDEOFORMAT__BIT_DEPTH_LUMA_MINUS8));
            let formats = self.check_caps(codec, depth, coded)?;
            // M12.58: a 10-bit source whose colours the table converts keeps its bits (16-bit samples, P016).
            if let Some(table) = &self.table
                && table.bits != depth + 8
            {
                return Err(format!(
                    "NVDEC: the colour table is for {} bits, the stream has {}",
                    table.bits,
                    depth + 8
                ));
            }
            self.wide =
                self.table.is_some() && depth > 0 && formats & (1 << SURFACE_FORMAT_P016) != 0;
            if !self.wide && formats & (1 << SURFACE_FORMAT_NV12) == 0 {
                return Err("NVDEC: the card gives no 8-bit pictures of the stream".to_string());
            }
            let area = |at: usize| i16::try_from(format.u32_at(at).cast_signed()).unwrap_or(0);
            // The picture shown must be the one the caller sees (not turned, nor cropped otherwise).
            let shown = (
                i32::from(area(CUVIDEOFORMAT__DISPLAY_AREA_RIGHT))
                    - i32::from(area(CUVIDEOFORMAT__DISPLAY_AREA_LEFT)),
                i32::from(area(CUVIDEOFORMAT__DISPLAY_AREA_BOTTOM))
                    - i32::from(area(CUVIDEOFORMAT__DISPLAY_AREA_TOP)),
            );
            if let Some(wanted) = self.place.shown {
                // A picture turned a quarter is coded on its side.
                let wanted = if quarter(self.place.turn) {
                    (wanted.1, wanted.0)
                } else {
                    wanted
                };
                let wanted = (
                    i32::try_from(wanted.0).unwrap_or(-1),
                    i32::try_from(wanted.1).unwrap_or(-1),
                );
                if shown != wanted {
                    return Err(format!(
                        "NVDEC: the stream shows {} x {} pictures, not {} x {}",
                        shown.0, shown.1, wanted.0, wanted.1
                    ));
                }
            }
            // M12.60: woven fields stay apart only at their own height (a scale up or down would mix them) and upright;
            // M12.69: woven from their moments, at any.
            let [_, _, _, area_height] = self.place.area;
            if interlaced
                && self.place.fields
                && self.place.moments.is_none()
                && (i32::try_from(area_height).ok() != Some(shown.1)
                    || self.place.turn != GpuPlace::UPRIGHT)
            {
                return Err(
                    "NVDEC: interlaced pictures are kept only at their own height".to_string(),
                );
            }
            let mut create = Block::new(CUVIDDECODECREATEINFO_SIZE);
            create.put_u32(CUVIDDECODECREATEINFO__WIDTH, coded.0);
            create.put_u32(CUVIDDECODECREATEINFO__HEIGHT, coded.1);
            create.put_u32(CUVIDDECODECREATEINFO__NUM_DECODE_SURFACES, surfaces);
            create.put_u32(CUVIDDECODECREATEINFO__CODEC_TYPE, codec);
            create.put_u32(CUVIDDECODECREATEINFO__CHROMA_FORMAT, CHROMA_FORMAT_420);
            create.put_u32(CUVIDDECODECREATEINFO__CREATION_FLAGS, CREATE_PREFER_CUVID);
            create.put_u32(CUVIDDECODECREATEINFO__BIT_DEPTH_MINUS8, depth);
            create.put_u32(CUVIDDECODECREATEINFO__MAX_WIDTH, coded.0);
            create.put_u32(CUVIDDECODECREATEINFO__MAX_HEIGHT, coded.1);
            // The picture shown is the display area of the coded one (a 1080-line H.264 is coded 1088 high).
            for (to, from) in [
                (
                    CUVIDDECODECREATEINFO__DISPLAY_AREA_LEFT,
                    CUVIDEOFORMAT__DISPLAY_AREA_LEFT,
                ),
                (
                    CUVIDDECODECREATEINFO__DISPLAY_AREA_TOP,
                    CUVIDEOFORMAT__DISPLAY_AREA_TOP,
                ),
                (
                    CUVIDDECODECREATEINFO__DISPLAY_AREA_RIGHT,
                    CUVIDEOFORMAT__DISPLAY_AREA_RIGHT,
                ),
                (
                    CUVIDDECODECREATEINFO__DISPLAY_AREA_BOTTOM,
                    CUVIDEOFORMAT__DISPLAY_AREA_BOTTOM,
                ),
            ] {
                create.put_bytes(to, &area(from).to_le_bytes());
            }
            create.put_u32(
                CUVIDDECODECREATEINFO__OUTPUT_FORMAT,
                if self.wide {
                    SURFACE_FORMAT_P016
                } else {
                    SURFACE_FORMAT_NV12
                },
            );
            create.put_u32(
                CUVIDDECODECREATEINFO__DEINTERLACE_MODE,
                DEINTERLACE_MODE_WEAVE,
            );
            let surface = self.surface();
            create.put_u32(CUVIDDECODECREATEINFO__TARGET_WIDTH, surface.0);
            create.put_u32(CUVIDDECODECREATEINFO__TARGET_HEIGHT, surface.1);
            create.put_u32(CUVIDDECODECREATEINFO__NUM_OUTPUT_SURFACES, OUTPUT_SURFACES);
            // M12.56: scaled into its area of the frame (the whole frame when it fills it); M12.57: a picture of the
            // kernels (turned, or its colours converted; M12.69: made its fields' moments; M12.70: scaled) fills its
            // own surface, put into its area afterwards.
            let [x, y, width, height] = if self.alone() {
                [0, 0, surface.0, surface.1]
            } else {
                self.place.area
            };
            let edge = |value: u32| i16::try_from(value).unwrap_or(0).to_le_bytes();
            for (at, value) in [
                (CUVIDDECODECREATEINFO__TARGET_RECT_LEFT, x),
                (CUVIDDECODECREATEINFO__TARGET_RECT_TOP, y),
                (
                    CUVIDDECODECREATEINFO__TARGET_RECT_RIGHT,
                    x.saturating_add(width),
                ),
                (
                    CUVIDDECODECREATEINFO__TARGET_RECT_BOTTOM,
                    y.saturating_add(height),
                ),
            ] {
                create.put_bytes(at, &edge(value));
            }
            let mut decoder = std::ptr::null_mut();
            // SAFETY: a valid out-pointer and a block the structure's size; the CUDA context is current (the
            // transcoder pushed it before parsing).
            let status = unsafe {
                (self.functions.create_decoder)(&raw mut decoder, create.words.as_mut_ptr().cast())
            };
            if status != 0 || decoder.is_null() {
                return Err(format!("NVDEC: no decoder for the stream (error {status})"));
            }
            self.decoder = decoder;
            self.coded = coded;
            self.surfaces = surfaces;
            Ok(surfaces)
        }

        /// Whether the card decodes `codec` at `depth` bits more than 8 and this size: the output formats it gives
        /// then (a bit for each `cudaVideoSurfaceFormat`).
        fn check_caps(&self, codec: u32, depth: u32, coded: (u32, u32)) -> Result<u32, String> {
            let mut caps = Block::new(CUVIDDECODECAPS_SIZE);
            caps.put_u32(CUVIDDECODECAPS__CODEC_TYPE, codec);
            caps.put_u32(CUVIDDECODECAPS__CHROMA_FORMAT, CHROMA_FORMAT_420);
            caps.put_u32(CUVIDDECODECAPS__BIT_DEPTH_MINUS8, depth);
            // SAFETY: a block the structure's size; the context is current.
            let status = unsafe { (self.functions.caps)(caps.words.as_mut_ptr().cast()) };
            if status != 0 || caps.byte(CUVIDDECODECAPS__IS_SUPPORTED) == 0 {
                return Err(format!(
                    "NVDEC: this card does not decode the stream ({} bits)",
                    depth + 8
                ));
            }
            let mask = u32::from(caps.byte(CUVIDDECODECAPS__OUTPUT_FORMAT_MASK))
                | u32::from(caps.byte(CUVIDDECODECAPS__OUTPUT_FORMAT_MASK + 1)) << 8;
            if coded.0 > caps.u32_at(CUVIDDECODECAPS__MAX_WIDTH)
                || coded.1 > caps.u32_at(CUVIDDECODECAPS__MAX_HEIGHT)
            {
                return Err("NVDEC: the pictures are larger than the card decodes".to_string());
            }
            Ok(mask)
        }
    }

    /// The state behind the parser's user data.
    ///
    /// # Safety
    ///
    /// `user` must be the transcoder's state, alive and not referenced elsewhere while the parser runs.
    unsafe fn state<'a>(user: *mut c_void) -> &'a mut State {
        // SAFETY: as the caller vouches; the transcoder creates no reference to it while it parses.
        unsafe { &mut *user.cast::<State>() }
    }

    /// The structure of `size` bytes at `at`, copied into a block.
    ///
    /// # Safety
    ///
    /// `at` must point at `size` readable bytes.
    unsafe fn copied(at: *const c_void, size: usize) -> Block {
        let mut block = Block::new(size);
        // SAFETY: the caller vouches `at` holds `size` bytes; the block holds at least `size` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(
                at.cast::<u8>(),
                block.words.as_mut_ptr().cast::<u8>(),
                size,
            );
        }
        block
    }

    /// The callback's `work` on the state ([`super::guarded`]: a panic in it stops the parse with its message instead of
    /// unwinding into the driver): its answer, 0 with the error kept for the parse's caller.
    fn answer(state: &mut State, work: impl FnOnce(&mut State) -> Result<i32, String>) -> i32 {
        let (answer, error) = super::guarded(|| work(&mut *state));
        if let Some(error) = error {
            state.error = Some(error);
        }
        answer
    }

    /// The parser's sequence callback: a sequence header (or a change of it).
    unsafe extern "system" fn on_sequence(user: *mut c_void, format: *mut c_void) -> i32 {
        // SAFETY: the parser passes the user data it was given (the transcoder's state, see `state`) and its own
        // CUVIDEOFORMAT, readable for the call.
        let (state, format) = unsafe { (state(user), copied(format, CUVIDEOFORMAT_SIZE)) };
        answer(state, |state| {
            state
                .sequence(&format)
                .map(|surfaces| i32::try_from(surfaces).unwrap_or(1))
        })
    }

    /// The parser's decode callback: a picture to decode.
    unsafe extern "system" fn on_decode(user: *mut c_void, picture: *mut c_void) -> i32 {
        // SAFETY: as in `on_sequence`.
        let state = unsafe { state(user) };
        answer(state, |state| {
            if state.decoder.is_null() {
                return Err("NVDEC: a picture before its sequence".to_string());
            }
            // SAFETY: the parser's own picture parameters for the decoder made for its sequence, its picture index
            // below the decoder's surfaces (the sequence callback answers the decoder's own count, M6.673); the
            // context is current.
            let status = unsafe { (state.functions.decode)(state.decoder, picture) };
            if status != 0 {
                return Err(format!("NVDEC: a picture was not decoded (error {status})"));
            }
            Ok(1)
        })
    }

    /// The parser's display callback: a picture to show (none at the end of the stream).
    unsafe extern "system" fn on_display(user: *mut c_void, info: *mut c_void) -> i32 {
        // SAFETY: as in `on_sequence`.
        let state = unsafe { state(user) };
        if info.is_null() {
            return 1;
        }
        // SAFETY: the parser's CUVIDPARSERDISPINFO, readable for the call.
        let info = unsafe { copied(info, CUVIDPARSERDISPINFO_SIZE) };
        let index = info
            .u32_at(CUVIDPARSERDISPINFO__PICTURE_INDEX)
            .cast_signed();
        let time = info.u64_at(CUVIDPARSERDISPINFO__TIMESTAMP).cast_signed();
        // Taken out now: later pictures of the same data may be decoded into this surface before the parse returns.
        answer(state, |state| state.take_picture(index, time).map(|()| 1))
    }

    /// A function's address as the parameters block holds it.
    fn callback_address(callback: Callback) -> u64 {
        u64::try_from(callback as usize).unwrap_or(0)
    }

    /// A picture taken out of the decoder: its buffer, pitch and time.
    type Picture = (u64, u32, i64);

    /// M6.785: the frame woven of two pictures ([`GpuPlace::pairs`]).
    struct Woven {
        /// Its buffer (freed with the pictures') and its bytes a row.
        buffer: u64,
        pitch: u32,
        /// Whether its top field's lines are there (the bottom one's are to come).
        top: bool,
    }

    pub(crate) struct Transcoder {
        /// From `Box::into_raw`: the parser's user data, used through this pointer only, freed by `Drop`.
        state: *mut State,
        parser: *mut c_void,
        /// The last picture shown, coded once the next one's time is known.
        held: Option<Picture>,
        /// M6.785: the frame being woven.
        woven: Option<Woven>,
        encoder: Option<NvencEncoder>,
        /// Boxed: the state keeps its address.
        context: Box<Context>,
        // Dropped last: the functions live in it.
        _nvcuvid: Library,
    }

    impl Transcoder {
        pub(crate) fn open(
            codec: GpuSourceCodec,
            config: &HwVideoConfig,
            place: &GpuPlace,
        ) -> Result<Self, String> {
            let [x, y, width, height] = place.area;
            let inside = x
                .checked_add(width)
                .is_some_and(|right| right <= config.width)
                && y.checked_add(height)
                    .is_some_and(|bottom| bottom <= config.height);
            let even = [x, y, width, height, config.width, config.height]
                .iter()
                .all(|value| value % 2 == 0);
            if config.width == 0 || width == 0 || height == 0 || !inside || !even {
                return Err("GPU transcode: an area of even size inside the frame only".to_string());
            }
            if config.width > i16::MAX.unsigned_abs().into()
                || config.height > i16::MAX.unsigned_abs().into()
            {
                return Err("GPU transcode: a frame too large".to_string());
            }
            // Turned a quarter, a half or three quarters, or not at all (no mirror).
            let [a, b, c, d] = place.turn;
            let turns = [[1, 0, 0, 1], [0, 1, -1, 0], [-1, 0, 0, -1], [0, -1, 1, 0]];
            if !turns.contains(&[a, b, c, d]) {
                return Err("GPU transcode: pictures turned but not mirrored only".to_string());
            }
            // M12.69: the fields' moments are not turned, nor their colours converted.
            if place.moments.is_some()
                && (place.turn != GpuPlace::UPRIGHT
                    || place.colours.is_some()
                    || place.shown.is_none())
            {
                return Err(
                    "GPU transcode: interlaced pictures upright and in BT.709 only".to_string(),
                );
            }
            // M12.70: from the size the taps are for only.
            if place.pairs && place.fields {
                return Err("GPU transcode: frames woven once only".to_string());
            }
            if place.scale.is_some() && place.shown.is_none() {
                return Err("GPU transcode: pictures of a known size only are scaled".to_string());
            }
            // A whole table of 8 to 10 bits.
            if let Some(colours) = &place.colours {
                let size = usize::try_from(colours.points)
                    .ok()
                    .and_then(|points| points.checked_pow(3)?.checked_mul(3));
                if !(8..=10).contains(&colours.bits)
                    || !(2..=257).contains(&colours.points)
                    || size != Some(colours.table.len())
                {
                    return Err("GPU transcode: a colour table of the wrong size".to_string());
                }
            }
            let nvcuvid = Library::load(w!("nvcuvid.dll"), "nvcuvid.dll (an NVIDIA driver)")?;
            let get = |name, shown: &str| nvcuvid.address(name, shown);
            // SAFETY: (for each `function`) the exports have the headers' signatures named by their types:
            // `cuvidCreateVideoParser(CUvideoparser*, CUVIDPARSERPARAMS*)`, `cuvidParseVideoData(CUvideoparser,
            // CUVIDSOURCEDATAPACKET*)`, `cuvidDestroyVideoParser(CUvideoparser)`, `cuvidGetDecoderCaps(
            // CUVIDDECODECAPS*)`, `cuvidCreateDecoder(CUvideodecoder*, CUVIDDECODECREATEINFO*)`,
            // `cuvidDecodePicture(CUvideodecoder, CUVIDPICPARAMS*)`, `cuvidDestroyDecoder(CUvideodecoder)`,
            // `cuvidMapVideoFrame64(CUvideodecoder, int, unsigned long long*, unsigned int*, CUVIDPROCPARAMS*)` and
            // `cuvidUnmapVideoFrame64(CUvideodecoder, unsigned long long)`, all returning a CUresult (an int).
            let functions = unsafe {
                Functions {
                    create_parser: function(get(
                        s!("cuvidCreateVideoParser"),
                        "cuvidCreateVideoParser",
                    )?),
                    parse: function(get(s!("cuvidParseVideoData"), "cuvidParseVideoData")?),
                    destroy_parser: function(get(
                        s!("cuvidDestroyVideoParser"),
                        "cuvidDestroyVideoParser",
                    )?),
                    caps: function(get(s!("cuvidGetDecoderCaps"), "cuvidGetDecoderCaps")?),
                    create_decoder: function(get(s!("cuvidCreateDecoder"), "cuvidCreateDecoder")?),
                    decode: function(get(s!("cuvidDecodePicture"), "cuvidDecodePicture")?),
                    destroy_decoder: function(get(
                        s!("cuvidDestroyDecoder"),
                        "cuvidDestroyDecoder",
                    )?),
                    map: function(get(s!("cuvidMapVideoFrame64"), "cuvidMapVideoFrame64")?),
                    unmap: function(get(s!("cuvidUnmapVideoFrame64"), "cuvidUnmapVideoFrame64")?),
                }
            };
            let context = Box::new(Context::create()?);
            let codec = match codec {
                GpuSourceCodec::Mpeg2 => CODEC_MPEG2,
                GpuSourceCodec::H264 => CODEC_H264,
                GpuSourceCodec::Hevc => CODEC_HEVC,
            };
            let state = Box::into_raw(Box::new(State {
                functions,
                context: &raw const *context,
                codec,
                target: (config.width, config.height),
                place: place.clone(),
                kernels: None,
                table: None,
                moments: None,
                scaler: None,
                whole: 0,
                wide: false,
                decoder: std::ptr::null_mut(),
                coded: (0, 0),
                surfaces: 0,
                shown: Vec::new(),
                free: Vec::new(),
                made: Vec::new(),
                error: None,
            }));
            // From here on, dropping `transcoder` frees whatever was made (the state among it).
            let mut transcoder = Self {
                state,
                parser: std::ptr::null_mut(),
                held: None,
                woven: None,
                encoder: None,
                context,
                _nvcuvid: nvcuvid,
            };
            // `Context::create` left the context current on this thread.
            let started = transcoder.start(codec, config);
            transcoder.context.pop();
            started?;
            Ok(transcoder)
        }

        /// The parser and the encoder (the context current); M12.57: the kernels for a turned picture (M12.58: or one
        /// whose colours are converted, the table uploaded; M12.69: for an interlaced one, what makes its fields'
        /// moments; M12.70: what scales them, or the pictures of a progressive one).
        fn start(&mut self, codec: u32, config: &HwVideoConfig) -> Result<(), String> {
            // SAFETY: no parse runs; nothing else references the state.
            let place = unsafe { &(*self.state).place };
            let turned = place.turn != GpuPlace::UPRIGHT;
            let colours = place.colours.clone();
            if turned || colours.is_some() {
                let ptx = std::ffi::CString::new(KERNELS_PTX)
                    .map_err(|_| "GPU transcode: the kernels' text".to_string())?;
                let module = self.context.load(&ptx)?;
                let kernels = (|| {
                    Ok::<_, String>(Kernels {
                        module,
                        turn_bytes: self.context.function(module, c"turn8")?,
                        turn_pairs: self.context.function(module, c"turn16")?,
                        table_luma: self.context.function(module, c"table_luma")?,
                        table_chroma: self.context.function(module, c"table_chroma")?,
                    })
                })();
                match kernels {
                    // SAFETY: as above.
                    Ok(kernels) => unsafe { (*self.state).kernels = Some(kernels) },
                    Err(error) => {
                        self.context.unload(module);
                        return Err(error);
                    }
                }
            }
            if let Some(colours) = colours {
                let bytes: Vec<u8> = colours
                    .table
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect();
                let device = self.context.alloc(bytes.len())?;
                // SAFETY: as above; `Drop` frees it.
                unsafe {
                    (*self.state).table = Some(Table {
                        device,
                        points: colours.points,
                        bits: colours.bits,
                    });
                }
                self.context.upload(device, &bytes)?;
            }
            // SAFETY: no parse runs; nothing else references the state.
            let state = unsafe { &mut *self.state };
            let frames = state.frames();
            let scaler = match (&state.place.scale, state.place.shown) {
                (Some(wanted), Some(shown)) => {
                    Some(Scaler::open(&self.context, wanted, shown, frames)?)
                }
                _ => None,
            };
            match (&state.place.moments, state.place.shown) {
                (Some(wanted), Some(shown)) => {
                    let moments = Moments::open(&self.context, wanted, shown, frames, scaler)?;
                    state.moments = Some(moments);
                }
                _ => state.scaler = scaler,
            }
            if state.scaler.is_some() && state.kernels.is_some() {
                let whole = state.whole_frame();
                state.whole = self.context.alloc(nv12_bytes(whole.pitch, whole.rows))?;
            }
            let mut params = Block::new(CUVIDPARSERPARAMS_SIZE);
            params.put_u32(CUVIDPARSERPARAMS__CODEC_TYPE, codec);
            params.put_u32(CUVIDPARSERPARAMS__MAX_NUM_DECODE_SURFACES, 1);
            // The times given are in 100 ns units.
            params.put_u32(CUVIDPARSERPARAMS__CLOCK_RATE, 10_000_000);
            params.put_u32(CUVIDPARSERPARAMS__MAX_DISPLAY_DELAY, 2);
            params.put_u64(
                CUVIDPARSERPARAMS__USER_DATA,
                u64::try_from(self.state.expose_provenance()).unwrap_or(0),
            );
            params.put_u64(
                CUVIDPARSERPARAMS__SEQUENCE_CALLBACK,
                callback_address(on_sequence),
            );
            params.put_u64(
                CUVIDPARSERPARAMS__DECODE_PICTURE,
                callback_address(on_decode),
            );
            params.put_u64(
                CUVIDPARSERPARAMS__DISPLAY_PICTURE,
                callback_address(on_display),
            );
            let mut parser = std::ptr::null_mut();
            // SAFETY: a valid out-pointer and a block the structure's size; the callbacks have the headers'
            // signatures and the user data stays alive (freed only in `Drop`, after the parser).
            let status = unsafe {
                (self.functions().create_parser)(&raw mut parser, params.words.as_mut_ptr().cast())
            };
            if status != 0 || parser.is_null() {
                return Err(format!("NVDEC: no parser (error {status})"));
            }
            self.parser = parser;
            self.encoder = Some(NvencEncoder::open_on_device(config, self.context.raw())?);
            Ok(())
        }

        fn functions(&self) -> Functions {
            // SAFETY: the state is alive (freed only in `Drop`) and nothing else references it outside a parse.
            unsafe { (*self.state).functions }
        }

        /// Hands `data` to the parser (the context current), the decoding and display callbacks running in it.
        fn parse(&mut self, data: &[u8], flags: u32, pts: Option<i64>) -> Result<(), String> {
            let mut packet = Block::new(CUVIDSOURCEDATAPACKET_SIZE);
            let size = u32::try_from(data.len())
                .map_err(|_| "NVDEC: too much data at once".to_string())?;
            let flags = flags
                | if pts.is_some() {
                    CUVID_PKT_TIMESTAMP
                } else {
                    0
                };
            packet.put_u32(CUVIDSOURCEDATAPACKET__FLAGS, flags);
            packet.put_u32(CUVIDSOURCEDATAPACKET__PAYLOAD_SIZE, size);
            packet.put_u64(
                CUVIDSOURCEDATAPACKET__PAYLOAD,
                u64::try_from(data.as_ptr().expose_provenance()).unwrap_or(0),
            );
            packet.put_u64(
                CUVIDSOURCEDATAPACKET__TIMESTAMP,
                pts.unwrap_or(0).cast_unsigned(),
            );
            // SAFETY: a live parser and a block the structure's size; the payload is read during the call only. The
            // callbacks reach the state through the parser's user data, and this function holds no reference to it.
            let status =
                unsafe { (self.functions().parse)(self.parser, packet.words.as_mut_ptr().cast()) };
            // SAFETY: the parse has returned; nothing else references the state now.
            let error = unsafe { (*self.state).error.take() };
            if let Some(error) = error {
                return Err(error);
            }
            if status != 0 {
                return Err(format!(
                    "NVDEC: the stream could not be parsed (error {status})"
                ));
            }
            Ok(())
        }

        /// M6.785: copies the lines of the next field of the frame being woven from the picture in `buffer`: the top
        /// one's first, then the bottom one's, the frame whole then (its buffer).
        fn weave(&mut self, (buffer, pitch): (u64, u32)) -> Result<Option<u64>, String> {
            // SAFETY: outside a parse nothing else references the state.
            let (width, rows) = unsafe { (*self.state).target };
            let woven = match self.woven.take() {
                Some(woven) if woven.pitch == pitch => woven,
                Some(_) => return Err("GPU transcode: pictures of another pitch".to_string()),
                None => {
                    let frame = self.context.alloc(nv12_bytes(pitch, rows))?;
                    // SAFETY: as above; `Drop` frees it.
                    unsafe { (*self.state).made.push(frame) };
                    Woven {
                        buffer: frame,
                        pitch,
                        top: false,
                    }
                }
            };
            let parity = u32::from(woven.top);
            let size = |value: u32| usize::try_from(value).unwrap_or(0);
            // The luma's rows, then the chroma's: each plane's alternate between the fields from the frame's top.
            for (above, plane) in [(0, rows), (rows, rows / 2)] {
                let first = u64::from(pitch)
                    .saturating_mul(u64::from(above).saturating_add(u64::from(parity)));
                self.context.copy_rows(
                    (
                        woven.buffer.saturating_add(first),
                        buffer.saturating_add(first),
                    ),
                    size(pitch).saturating_mul(2),
                    (size(width), size(field_rows(plane, parity))),
                )?;
            }
            let whole = woven.top;
            let frame = woven.buffer;
            self.woven = Some(Woven {
                top: !whole,
                ..woven
            });
            if !whole {
                return Ok(None);
            }
            self.context.synchronize()?;
            Ok(Some(frame))
        }

        /// Codes `picture` at each time `times` gives it (`next`: the next picture's time) into `packets`; M6.785: or
        /// weaves it into the frames of those times.
        fn code(
            &mut self,
            (buffer, pitch, time): Picture,
            next: Option<i64>,
            times: &mut GpuTimes<'_>,
            packets: &mut Vec<HwPacket>,
        ) -> Result<(), String> {
            // SAFETY: outside a parse nothing else references the state.
            let pairs = unsafe { (*self.state).place.pairs };
            for pts in times(time, next) {
                let frame = if pairs {
                    match self.weave((buffer, pitch))? {
                        Some(frame) => frame,
                        None => continue,
                    }
                } else {
                    buffer
                };
                let encoder = self
                    .encoder
                    .as_mut()
                    .ok_or_else(|| "GPU transcode: no encoder".to_string())?;
                packets.extend(encoder.encode_device(frame, pitch, pts)?);
            }
            Ok(())
        }

        /// Codes the pictures shown since the last call, each once the next one's time is known (the last held
        /// back, unless it is the `end`); their buffers are free again.
        fn drain(&mut self, times: &mut GpuTimes<'_>, end: bool) -> Result<Vec<HwPacket>, String> {
            // SAFETY: outside a parse nothing else references the state.
            let shown = unsafe { std::mem::take(&mut (*self.state).shown) };
            let mut packets = Vec::new();
            let mut result = Ok(());
            let mut done = Vec::new();
            for picture in shown {
                if let Some(held) = self.held.replace(picture) {
                    if result.is_ok() {
                        result = self.code(held, Some(picture.2), times, &mut packets);
                    }
                    done.push(held.0);
                }
            }
            if end && let Some(held) = self.held.take() {
                if result.is_ok() {
                    result = self.code(held, None, times, &mut packets);
                }
                done.push(held.0);
            }
            // SAFETY: as above.
            unsafe {
                (*self.state).free.extend(done);
            }
            result.map(|()| packets)
        }

        pub(crate) fn push(
            &mut self,
            data: &[u8],
            pts: Option<i64>,
            times: &mut GpuTimes<'_>,
        ) -> Result<Vec<HwPacket>, String> {
            self.context.push()?;
            let result = self
                .parse(data, 0, pts)
                .and_then(|()| self.drain(times, false));
            self.context.pop();
            result
        }

        pub(crate) fn finish(&mut self, times: &mut GpuTimes<'_>) -> Result<Vec<HwPacket>, String> {
            self.context.push()?;
            let result = (|| {
                self.parse(&[], CUVID_PKT_ENDOFSTREAM, None)?;
                // SAFETY: the parse has returned; nothing else references the state now.
                unsafe { (*self.state).last_moments()? };
                let mut packets = self.drain(times, true)?;
                if let Some(encoder) = self.encoder.as_mut() {
                    packets.extend(encoder.finish()?);
                }
                Ok(packets)
            })();
            self.context.pop();
            result
        }
    }

    impl Drop for Transcoder {
        fn drop(&mut self) {
            let pushed = self.context.push().is_ok();
            let functions = self.functions();
            if !self.parser.is_null() {
                // SAFETY: the parser made in `start`, destroyed once (no parse runs).
                let _ = unsafe { (functions.destroy_parser)(self.parser) };
            }
            // SAFETY: the parser is gone; nothing else references the state.
            let decoder = unsafe { (*self.state).decoder };
            if !decoder.is_null() {
                // SAFETY: the decoder made by the sequence callback, destroyed once, after its parser.
                let _ = unsafe { (functions.destroy_decoder)(decoder) };
            }
            // The encoder lets go of the buffers before they are freed.
            self.encoder = None;
            // SAFETY: the parser is gone; nothing else references the state.
            let (made, kernels, table, moments, scaler, whole) = unsafe {
                (
                    std::mem::take(&mut (*self.state).made),
                    (*self.state).kernels.take(),
                    (*self.state).table.take(),
                    (*self.state).moments.take(),
                    (*self.state).scaler.take(),
                    std::mem::take(&mut (*self.state).whole),
                )
            };
            for buffer in made {
                self.context.free(buffer);
            }
            if let Some(kernels) = kernels {
                self.context.unload(kernels.module);
            }
            if let Some(table) = table {
                self.context.free(table.device);
            }
            if let Some(moments) = moments {
                moments.close(&self.context);
            }
            if let Some(scaler) = scaler {
                scaler.close(&self.context);
            }
            if whole != 0 {
                self.context.free(whole);
            }
            if pushed {
                self.context.pop();
            }
            // SAFETY: the state from `Box::into_raw` in `open`, freed once, after the parser that used it.
            drop(unsafe { Box::from_raw(self.state) });
        }
    }

    #[cfg(test)]
    #[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    mod tests {
        use super::super::scale::tests::{Planes, same};
        use super::{
            CUVID_PKT_ENDOFSTREAM, Context, Frames, GpuPlace, GpuSourceCodec, HwVideoConfig,
            Transcoder, nv12_bytes, pitch_of,
        };
        use crate::hw_video::{HwCodec, scale_of};
        use disccraft_transcode::hd::{GpuScale, reference_picture};

        /// The frames the card's way makes of the H.264 `stream` for its encoder: the bytes a row and the NV12 of each.
        fn made(
            stream: &[u8],
            place: &GpuPlace,
            (width, height): (u32, u32),
        ) -> Vec<(u32, Vec<u8>)> {
            let config = HwVideoConfig {
                codec: HwCodec::H264,
                width,
                height,
                fps_num: 25,
                fps_den: 1,
                bitrate: 4_000_000,
                max_bitrate: 8_000_000,
                buffer_bits: 8_000_000,
                gop: 25,
                b_frames: 0,
                slices: 1,
                sar: (1, 1),
                cbr: false,
                fields: None,
            };
            let mut transcoder = Transcoder::open(GpuSourceCodec::H264, &config, place).unwrap();
            transcoder.context.push().unwrap();
            transcoder.parse(stream, 0, Some(0)).unwrap();
            transcoder.parse(&[], CUVID_PKT_ENDOFSTREAM, None).unwrap();
            // SAFETY: outside a parse nothing else references the state.
            let shown = unsafe { std::mem::take(&mut (*transcoder.state).shown) };
            let frames = shown
                .iter()
                .map(|(buffer, pitch, _)| {
                    let bytes = nv12_bytes(*pitch, height);
                    (*pitch, transcoder.context.download(*buffer, bytes).unwrap())
                })
                .collect();
            transcoder.context.pop();
            frames
        }

        /// `plane` (`width` x `height`) turned as the matrix `turn` of [`GpuPlace::turn`] says, and its size then.
        fn turned(
            plane: &[u8],
            (width, height): (usize, usize),
            [a, b, c, d]: [i32; 4],
        ) -> (Vec<u8>, (usize, usize)) {
            let (columns, rows) = if a == 0 {
                (height, width)
            } else {
                (width, height)
            };
            let mut out = vec![0; plane.len()];
            let at = |along: i32, last: usize| usize::try_from(along).unwrap_or(last);
            for y in 0..height {
                for x in 0..width {
                    let (px, py) = (i32::try_from(x).unwrap(), i32::try_from(y).unwrap());
                    // Moved back into the picture: a negative factor counts from its far end.
                    let (tx, ty) = (a * px + c * py, b * px + d * py);
                    let column = if a + c < 0 {
                        columns - 1 - at(-tx, 0)
                    } else {
                        at(tx, 0)
                    };
                    let row = if b + d < 0 {
                        rows - 1 - at(-ty, 0)
                    } else {
                        at(ty, 0)
                    };
                    out[row * columns + column] = plane[y * width + x];
                }
            }
            (out, (columns, rows))
        }

        /// M12.70: what the encoder gets of a coded progressive stream is the processor's path's picture to the bit: the
        /// decoder's pictures (ffmpeg, the outside oracle, gives the same of an H.264 stream), turned or not, scaled
        /// by the filters of "Use Maximum Render Quality", smaller and larger, black around them; a picture of its
        /// place's own size as decoded. Nothing without an NVIDIA card or ffmpeg.
        #[test]
        fn the_encoders_pictures_are_the_processors() {
            let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
                eprintln!("skipped: no ffmpeg");
                return;
            };
            match Context::create() {
                Ok(context) => context.pop(),
                Err(_) => {
                    eprintln!("skipped: no NVIDIA card");
                    return;
                }
            }
            let dir = disccraft_test_support::TempDir::new("gpu-scale").unwrap();
            let (stream, raw) = (dir.path().join("in.h264"), dir.path().join("in.yuv"));
            let (width, height) = (640usize, 360usize);
            let run = |arguments: &[&str]| {
                let status = std::process::Command::new(&ffmpeg)
                    .args(["-v", "error", "-y"])
                    .args(arguments)
                    .status()
                    .unwrap();
                assert!(status.success(), "ffmpeg {arguments:?}");
            };
            let (stream_name, raw_name) = (stream.to_string_lossy(), raw.to_string_lossy());
            run(&[
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=640x360:rate=25,noise=alls=30:allf=t",
                "-frames:v",
                "6",
                "-pix_fmt",
                "yuv420p",
                "-c:v",
                "libx264",
                "-qp",
                "12",
                &stream_name,
            ]);
            run(&["-i", &stream_name, "-f", "rawvideo", &raw_name]);
            let (stream, raw) = (
                std::fs::read(&stream).unwrap(),
                std::fs::read(&raw).unwrap(),
            );
            let quarter = [0, 1, -1, 0];
            let three_quarters = [0, -1, 1, 0];
            for (turn, area, frame) in [
                (GpuPlace::UPRIGHT, [0, 0, 640, 360], (640, 360)),
                (GpuPlace::UPRIGHT, [0, 0, 426, 240], (426, 240)),
                (GpuPlace::UPRIGHT, [0, 28, 320, 180], (320, 240)),
                (GpuPlace::UPRIGHT, [0, 0, 1280, 720], (1280, 720)),
                ([-1, 0, 0, -1], [0, 0, 426, 240], (426, 240)),
                (quarter, [146, 0, 134, 240], (426, 240)),
                (three_quarters, [146, 0, 134, 240], (426, 240)),
                (three_quarters, [100, 20, 360, 640], (640, 700)),
            ] {
                let [_, _, columns, rows] = area;
                let on_its_side = turn[0] == 0;
                let shown = if on_its_side { (360, 640) } else { (640, 360) };
                let place = GpuPlace {
                    shown: Some(shown),
                    area,
                    turn,
                    colours: None,
                    fields: false,
                    pairs: false,
                    moments: None,
                    scale: (shown != (columns, rows))
                        .then(|| scale_of(&GpuScale::new(shown, (columns, rows), false).unwrap())),
                };
                let pictures = made(&stream, &place, frame);
                assert_eq!(pictures.len(), 6, "{turn:?} {area:?}");
                let luma = width * height;
                for ((pitch, picture), source) in
                    pictures.iter().zip(raw.chunks_exact(luma * 3 / 2))
                {
                    // A picture kept as it is has the decoder's rows, one of the kernels its own.
                    let as_it_is = place.scale.is_none() && turn == GpuPlace::UPRIGHT;
                    assert!(as_it_is || *pitch == pitch_of(frame.0));
                    let frames = Frames {
                        area,
                        pitch: *pitch,
                        rows: frame.1,
                    };
                    let (y, chroma) = source.split_at(luma);
                    let (u, v) = chroma.split_at(luma / 4);
                    let half = (width / 2, height / 2);
                    let ((y, size), (u, _), (v, _)) = (
                        turned(y, (width, height), turn),
                        turned(u, half, turn),
                        turned(v, half, turn),
                    );
                    let reference: Planes = reference_picture(
                        [&y, &u, &v],
                        size,
                        (columns as usize, rows as usize),
                        false,
                    )
                    .unwrap();
                    same(picture, frames, (frame.0, [16, 128]), |_| &reference);
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{GpuPlace, GpuSourceCodec, GpuTimes};
    use crate::hw_video::{HwPacket, HwVideoConfig};

    pub(crate) struct Transcoder;

    impl Transcoder {
        pub(crate) fn open(
            _codec: GpuSourceCodec,
            _config: &HwVideoConfig,
            _place: &GpuPlace,
        ) -> Result<Self, String> {
            Err("GPU transcode: only on Windows here".to_string())
        }

        pub(crate) fn push(
            &mut self,
            _data: &[u8],
            _pts: Option<i64>,
            _times: &mut GpuTimes<'_>,
        ) -> Result<Vec<HwPacket>, String> {
            Err("GPU transcode: only on Windows here".to_string())
        }

        pub(crate) fn finish(
            &mut self,
            _times: &mut GpuTimes<'_>,
        ) -> Result<Vec<HwPacket>, String> {
            Ok(Vec::new())
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::panic)]

    use super::{decode_surfaces, field_parity, field_rows, guarded, repeated_surfaces};

    /// M12.69: which lines a frame's fields have, the top field first and the bottom; every line of a plane belongs to
    /// one of them, of a plane of an odd number of lines too (135 chroma lines of 270).
    #[test]
    fn a_frames_lines_belong_to_its_fields() {
        assert_eq!(field_parity(true, false), 0);
        assert_eq!(field_parity(true, true), 1);
        assert_eq!(field_parity(false, false), 1);
        assert_eq!(field_parity(false, true), 0);
        assert_eq!((field_rows(480, 0), field_rows(480, 1)), (240, 240));
        assert_eq!((field_rows(135, 0), field_rows(135, 1)), (68, 67));
        assert_eq!((field_rows(0, 0), field_rows(0, 1)), (0, 0));
    }

    /// M6.673: a later sequence header of the same size gets the decoder's own count of surfaces back, whatever it
    /// asks for, so the parser's picture indices stay below the decoder's surfaces; one that needs more than the
    /// decoder has is refused rather than decoded into surfaces that are not there. (Before, the header's own count
    /// went back: 10 + 4 for a header asking for 10 from a decoder made with 6.)
    #[test]
    fn a_later_sequence_keeps_the_decoders_surfaces() {
        let made = decode_surfaces(2);
        assert_eq!(made, 6);
        assert_eq!(repeated_surfaces(made, 2), Ok(6));
        assert_eq!(repeated_surfaces(made, 0), Ok(6));
        assert_eq!(repeated_surfaces(made, 6), Ok(6));
        assert!(repeated_surfaces(made, 10).is_err());
        assert_eq!(decode_surfaces(0), 4);
        assert_eq!(decode_surfaces(u8::MAX), 32);
    }

    /// M6.673: a callback's work that panics answers 0 (the parse stops) with the panic's message, instead of
    /// unwinding into the driver; a returned error answers 0 with it, and success its own answer.
    #[test]
    fn a_callback_that_panics_stops_the_parse_with_its_message() {
        assert_eq!(guarded(|| Ok(3)), (3, None));
        assert_eq!(
            guarded(|| Err("no decoder".to_owned())),
            (0, Some("no decoder".to_owned()))
        );
        let (answer, error) = guarded(|| panic!("an index out of range"));
        assert_eq!(answer, 0);
        assert!(error.is_some_and(|error| error.contains("an index out of range")));
        let wanted = 5;
        let (answer, error) = guarded(|| panic!("{wanted} surfaces"));
        assert_eq!(answer, 0);
        assert!(error.is_some_and(|error| error.contains("5 surfaces")));
    }
}
