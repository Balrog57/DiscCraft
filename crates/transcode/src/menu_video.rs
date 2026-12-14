//! M6.815: the frames of a moving menu's background video, for the menu to be drawn over. They are made as a title's
//! are: a disc whose frames are two fields keeps the two moments of an interlaced source's fields, or gives each field
//! the picture of a progressive one of another rate shown at its time ([`FieldsFrom`]; M6.955: film's too); any other
//! interlaced source gives each frame the moment of one field; and the pictures are scaled by the filter of "Use Maximum
//! Render Quality". Before, each frame was scaled as it was stored, two by two pixels, so an interlaced video's two
//! fields were mixed, and every second frame of a 59.94p or 50p one left out.

use std::path::Path;
use std::sync::Arc;

use filmcraft_frame::VideoFrame;
use filmcraft_time::Tick;

use crate::deinterlace::{Moment, Woven, both_moments, weave_lines};
use crate::hd::HdOptions;
use crate::source::Source;
use crate::stream_fields::{FieldsFrom, moments, picture_times};
use crate::{Standard, TranscodeError};

/// What the frames are made for.
#[derive(Clone)]
enum Shape {
    /// A DVD's 720-wide frame, on a 16:9 screen or a 4:3 one.
    Dvd(Standard, bool),
    /// The frame of an HD Blu-ray.
    Hd(HdOptions),
}

impl Shape {
    /// Frames a second (numerator, denominator).
    fn rate(&self) -> (u32, u32) {
        match self {
            Self::Dvd(standard, _) => crate::picture::disc_rate(*standard),
            Self::Hd(options) => (options.fps_num, options.fps_den),
        }
    }

    /// The bytes in a line of the frame, and its lines.
    fn size(&self) -> (usize, usize) {
        let (width, height) = match self {
            Self::Dvd(standard, _) => crate::picture::dvd_frame_size(*standard),
            Self::Hd(options) => (options.width, options.height),
        };
        (
            usize::try_from(width).unwrap_or(0).saturating_mul(3),
            usize::try_from(height).unwrap_or(0),
        )
    }

    /// `frame`, a whole picture, in the disc's frame.
    fn render(&self, frame: &VideoFrame) -> Result<Vec<u8>, TranscodeError> {
        match self {
            Self::Dvd(standard, wide) => {
                crate::picture::render_dvd_frame(frame, *standard, *wide, false)
            }
            Self::Hd(options) => crate::hd::render_rgb_frame(frame, options),
        }
    }

    /// `frame`, whose two fields are two moments, in the disc's frame with its fields apart.
    fn render_fields(&self, frame: &VideoFrame) -> Result<Vec<u8>, TranscodeError> {
        match self {
            Self::Dvd(standard, wide) => {
                crate::picture::render_dvd_frame(frame, *standard, *wide, true)
            }
            Self::Hd(options) => crate::hd::render_rgb_fields_frame(frame, options),
        }
    }
}

/// A moving menu's background video, open.
pub struct MenuVideo {
    source: Source,
    shape: Shape,
    fields: Option<FieldsFrom>,
    woven: Option<Woven>,
}

impl MenuVideo {
    /// The video `input` behind a DVD's menu, on a 16:9 screen when `wide`, else a 4:3 one.
    ///
    /// # Errors
    ///
    /// When the video cannot be read.
    pub fn dvd(input: &Path, standard: Standard, wide: bool) -> Result<Self, TranscodeError> {
        // M6.828: with each picture at the time it really has, as in a title.
        let rate = crate::picture::disc_rate(standard);
        let source = Source::open(input)?.on_a_disc_of(rate).with_same_times();
        let fields = FieldsFrom::of(&source, rate);
        Ok(Self::new(source, Shape::Dvd(standard, wide), fields))
    }

    /// The video `input` behind a menu of an HD Blu-ray encoded with `options`.
    ///
    /// # Errors
    ///
    /// When the video cannot be read.
    pub fn hd(input: &Path, options: &HdOptions) -> Result<Self, TranscodeError> {
        let source = Source::open(input)?
            .on_a_disc_of((options.fps_num, options.fps_den))
            .with_same_times();
        let fields = crate::hd::fields_from(&source, options);
        let mut options = options.clone();
        options.rendering.max_quality = true;
        Ok(Self::new(source, Shape::Hd(options), fields))
    }

    fn new(source: Source, shape: Shape, fields: Option<FieldsFrom>) -> Self {
        let woven = Woven::of(&source);
        Self {
            source,
            shape,
            fields,
            woven,
        }
    }

    /// Of frames whose two fields are two moments, whether the top one comes first.
    #[must_use]
    pub fn top_first(&self) -> Option<bool> {
        self.fields.map(FieldsFrom::top_first)
    }

    /// Decodes what the disc's frame `index` is made of.
    ///
    /// # Errors
    ///
    /// When the video cannot be decoded.
    pub fn frame(&mut self, index: u64) -> Result<MenuVideoFrame, TranscodeError> {
        let time = match &self.shape {
            Shape::Dvd(standard, _) => crate::picture::dvd_frame_time(index, *standard)?,
            Shape::Hd(options) => crate::hd::frame_tick(index, options)?,
        };
        let parts = match (self.fields, self.woven.as_mut()) {
            (Some(FieldsFrom::Frames), _) => {
                let [top, bottom] = picture_times(&self.source, time, self.shape.rate())
                    .map(|time: Tick| self.source.video_frame(time));
                Parts::Pair(top?, bottom?)
            }
            (Some(FieldsFrom::Moments), Some(woven)) => {
                let duration = self.source.info().duration;
                let [top, bottom] = moments(time, self.shape.rate(), duration)
                    .map(|time: Tick| woven.moment(&self.source, time));
                Parts::Moments(top?, bottom?)
            }
            (Some(FieldsFrom::Fields(top_first)), Some(woven)) => {
                let (frame, around) = woven.around(&self.source, time)?;
                Parts::Fields(frame, around, top_first)
            }
            (None, Some(woven)) => Parts::Moment(woven.moment(&self.source, time)?),
            (_, None) => Parts::Moment(Moment::whole(self.source.video_frame(time)?)),
        };
        Ok(MenuVideoFrame {
            parts,
            shape: self.shape.clone(),
        })
    }
}

/// One frame of a [`MenuVideo`], decoded but not made yet: making it ([`MenuVideoFrame::rgb`]) can go on on another
/// thread.
pub struct MenuVideoFrame {
    parts: Parts,
    shape: Shape,
}

/// What a frame is made of.
enum Parts {
    /// A picture of one moment.
    Moment(Moment),
    /// An interlaced source's frame whose fields stay apart, with the frames before and after it, and whether its top
    /// field comes first.
    Fields(Arc<VideoFrame>, [Option<Arc<VideoFrame>>; 2], bool),
    /// The frames of a source of another rate the top field and the bottom one are taken from.
    Pair(Arc<VideoFrame>, Arc<VideoFrame>),
    /// M6.956: the same of an interlaced source of another rate: the moments of its fields.
    Moments(Moment, Moment),
}

impl MenuVideoFrame {
    /// The disc's frame as RGB24: the video's picture with its bars.
    ///
    /// # Errors
    ///
    /// When the picture's size is out of range.
    pub fn rgb(&self) -> Result<Vec<u8>, TranscodeError> {
        let shape = &self.shape;
        match &self.parts {
            Parts::Moment(moment) => shape.render(&moment.frame()),
            Parts::Fields(frame, [before, after], top_first) => {
                match both_moments(frame, [before.as_deref(), after.as_deref()], *top_first) {
                    Some([top, bottom]) => woven(&top, &bottom, shape),
                    None => shape.render_fields(frame),
                }
            }
            Parts::Pair(top, bottom) if Arc::ptr_eq(top, bottom) => shape.render(top),
            Parts::Pair(top, bottom) => woven(top, bottom, shape),
            Parts::Moments(top, bottom) => woven(&top.frame(), &bottom.frame(), shape),
        }
    }
}

/// The disc's frame whose top field is of the picture `top` and whose bottom field of `bottom`.
fn woven(top: &VideoFrame, bottom: &VideoFrame, shape: &Shape) -> Result<Vec<u8>, TranscodeError> {
    let (stride, lines) = shape.size();
    weave_lines(&shape.render(top)?, &shape.render(bottom)?, stride, lines)
        .ok_or_else(|| TranscodeError::Encode("two fields of different sizes".to_string()))
}
