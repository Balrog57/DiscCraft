//! M6.574: one field of an interlaced frame as a whole picture, for the Project Preview to show an interlaced disc's
//! fields one after the other (59.94 or 50 a second), as a TV does, instead of its frames (29.97 or 25 a second).
//! The field's own rows stay where they are and the rows of the other field are the average of the field's rows above
//! and below them ("bob" with line averaging): the picture keeps its place from one field to the next, so still parts
//! do not jump up and down. In an interlaced 4:2:0 frame the chroma rows too take turns between the fields (ISO/IEC
//! 13818-2 6.1.1.8), so each plane is treated in the same way.

use std::sync::Arc;

use filmcraft_frame::{PixelData, VideoFrame};

/// The rows of `plane` (`height` rows of `stride` samples) of the top field (`top`) or the bottom one, with the other
/// field's rows filled in between them. Rows past the samples given stay as they are.
fn bob_rows<T: Copy>(
    plane: &[T],
    stride: usize,
    height: usize,
    top: bool,
    mean: impl Fn(T, T) -> T,
) -> Vec<T> {
    let mut out = plane.to_vec();
    if stride == 0 || height < 2 {
        return out;
    }
    let own = usize::from(!top);
    let row = |y: usize| {
        let start = y.checked_mul(stride)?;
        plane.get(start..start.checked_add(stride)?)
    };
    for y in (0..height).filter(|y| y % 2 != own) {
        // The field's rows next to this one: above and below (only one at the top or the bottom of the picture).
        let above = y.checked_sub(1).and_then(row);
        let below = row(y + 1);
        let Some(target) = out.get_mut(y * stride..(y + 1) * stride) else {
            continue;
        };
        match (above, below) {
            (Some(above), Some(below)) => {
                for ((sample, a), b) in target.iter_mut().zip(above).zip(below) {
                    *sample = mean(*a, *b);
                }
            }
            (Some(one), None) | (None, Some(one)) => target.copy_from_slice(one),
            (None, None) => {}
        }
    }
    out
}

fn mean8(a: u8, b: u8) -> u8 {
    // At most 255: the average of two bytes.
    u8::try_from((u16::from(a) + u16::from(b)).div_ceil(2)).unwrap_or(u8::MAX)
}

fn mean16(a: u16, b: u16) -> u16 {
    u16::try_from((u32::from(a) + u32::from(b)).div_ceil(2)).unwrap_or(u16::MAX)
}

/// The rows of each plane of a planar Y'CbCr frame: the luma's height, and the chroma's (half of it for 4:2:0).
fn plane_rows(frame: &VideoFrame, chroma: filmcraft_frame::Chroma) -> [(usize, usize); 3] {
    let (width, height) = (frame.width as usize, frame.height as usize);
    let (h_shift, v_shift) = chroma.shifts();
    let chroma_width = width.div_ceil(1 << h_shift);
    let chroma_height = height.div_ceil(1 << v_shift);
    [
        (width, height),
        (chroma_width, chroma_height),
        (chroma_width, chroma_height),
    ]
}

/// The top field of `frame` (`top`) or its bottom field, as a whole frame of the same size. A frame in another form
/// (floating point RGBA) comes back as it is.
#[must_use]
pub(crate) fn field_picture(frame: &VideoFrame, top: bool) -> VideoFrame {
    let data = match &frame.data {
        PixelData::Yuv8 {
            planes,
            chroma,
            alpha,
        } => {
            let [luma, chroma_rows, _] = plane_rows(frame, *chroma);
            let bob = |plane: &Arc<Vec<u8>>, (stride, height): (usize, usize)| {
                Arc::new(bob_rows(plane, stride, height, top, mean8))
            };
            let [y, cb, cr] = planes;
            PixelData::Yuv8 {
                planes: [bob(y, luma), bob(cb, chroma_rows), bob(cr, chroma_rows)],
                chroma: *chroma,
                alpha: alpha.as_ref().map(|alpha| bob(alpha, luma)),
            }
        }
        PixelData::Yuv16 {
            planes,
            chroma,
            bits,
            alpha,
        } => {
            let [luma, chroma_rows, _] = plane_rows(frame, *chroma);
            let bob = |plane: &Arc<Vec<u16>>, (stride, height): (usize, usize)| {
                Arc::new(bob_rows(plane, stride, height, top, mean16))
            };
            let [y, cb, cr] = planes;
            PixelData::Yuv16 {
                planes: [bob(y, luma), bob(cb, chroma_rows), bob(cr, chroma_rows)],
                chroma: *chroma,
                bits: *bits,
                alpha: alpha.as_ref().map(|alpha| bob(alpha, luma)),
            }
        }
        PixelData::Rgba8(pixels) => PixelData::Rgba8(Arc::new(bob_rows(
            pixels,
            (frame.width as usize).saturating_mul(4),
            frame.height as usize,
            top,
            mean8,
        ))),
        other @ PixelData::RgbaF32(_) => other.clone(),
    };
    VideoFrame {
        data,
        ..frame.clone()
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

    use super::{bob_rows, field_picture, mean8};
    use filmcraft_frame::{Chroma, PixelData, VideoFrame};
    use std::sync::Arc;

    #[test]
    fn a_fields_rows_stay_and_the_others_are_filled_in_between() {
        // Six rows of two samples: the top field's rows are 10, 30, 50; the bottom field's 20, 40, 60.
        let plane: Vec<u8> = [10, 20, 30, 40, 50, 60]
            .iter()
            .flat_map(|value| [*value, *value])
            .collect();
        let rows = |plane: Vec<u8>| -> Vec<u8> { plane.chunks(2).map(|row| row[0]).collect() };
        // The top field: its rows where they were, the bottom field's places the average of the rows around them,
        // the last one the row above it.
        assert_eq!(
            rows(bob_rows(&plane, 2, 6, true, mean8)),
            [10, 20, 30, 40, 50, 50]
        );
        // The bottom field: the first row is the one below it.
        assert_eq!(
            rows(bob_rows(&plane, 2, 6, false, mean8)),
            [20, 20, 30, 40, 50, 60]
        );
        // A picture of one row, or no samples, stays.
        assert_eq!(bob_rows(&[7_u8, 8], 2, 1, true, mean8), [7, 8]);
        assert_eq!(bob_rows::<u8>(&[], 2, 4, true, mean8), Vec::<u8>::new());
    }

    #[test]
    fn a_frame_of_two_moments_shows_each_in_its_field() {
        // A 4:2:0 frame whose top field is black (16) and bottom field white (235), as a moving edge across the two
        // fields' moments: the top field's picture is black, the bottom field's white, in luma and in chroma rows.
        let (width, height) = (4_u32, 4_u32);
        let luma: Vec<u8> = (0..height)
            .flat_map(|y| [if y % 2 == 0 { 16 } else { 235 }; 4])
            .collect();
        let chroma: Vec<u8> = (0..height / 2)
            .flat_map(|y| [if y % 2 == 0 { 100 } else { 160 }; 2])
            .collect();
        let frame = VideoFrame {
            width,
            height,
            data: PixelData::Yuv8 {
                planes: [Arc::new(luma), Arc::new(chroma.clone()), Arc::new(chroma)],
                chroma: Chroma::C420,
                alpha: None,
            },
            color: filmcraft_color::ColorInfo::default(),
            par: (1, 1),
            pts: filmcraft_time::Tick(0),
        };
        let planes = |picture: VideoFrame| match picture.data {
            PixelData::Yuv8 { planes, .. } => planes,
            _ => panic!("the picture's form changed"),
        };
        let top = planes(field_picture(&frame, true));
        assert!(top[0].iter().all(|sample| *sample == 16), "{:?}", top[0]);
        assert!(top[1].iter().all(|sample| *sample == 100), "{:?}", top[1]);
        let bottom = planes(field_picture(&frame, false));
        assert!(
            bottom[0].iter().all(|sample| *sample == 235),
            "{:?}",
            bottom[0]
        );
        assert!(
            bottom[2].iter().all(|sample| *sample == 160),
            "{:?}",
            bottom[2]
        );
    }
}
