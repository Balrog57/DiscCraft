//! M12.52: RGBA pictures scaled and converted to 4:2:0 on the graphics card. The graphics card's side (craft-libs'
//! craft-gpu-yuv on a wgpu device) is the platform crate's (`disccraft_platform::use_gpu_conversion`), which registers
//! a [`GpuConverter`] here, as the hardware encoders are registered (M12.40): the transcodes stay free of the GPU's
//! crates. Without a converter, for a picture the converter does not take, or after it failed, the transcodes make the
//! picture on the CPU as before.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

/// Scales an RGBA picture to an output size and converts it to I420 (4:2:0, 8 bits) at limited range, on the graphics
/// card.
pub trait GpuConverter: Send + Sync {
    /// `rgba` (`source` wide and high, 4 bytes a pixel) scaled to `output` (both sides even) and converted by the
    /// BT.709 matrix (`bt709`) or BT.601's, as one packed I420 frame: Y', then Cb, then Cr, each row unpadded.
    ///
    /// # Errors
    ///
    /// When the graphics card cannot open or fails; the transcodes then keep to the CPU for the rest of the run.
    fn convert(
        &self,
        rgba: &[u8],
        source: (u32, u32),
        output: (u32, u32),
        bt709: bool,
    ) -> Result<Vec<u8>, String>;
}

static CONVERTER: RwLock<Option<Arc<dyn GpuConverter>>> = RwLock::new(None);

/// After a conversion on the graphics card failed, the run's transcodes keep to the CPU.
static FAILED: AtomicBool = AtomicBool::new(false);

/// Lets the transcodes scale and convert their pictures with `converter` (the graphics card), or not (`None`, the
/// default).
pub fn set_gpu_converter(converter: Option<Arc<dyn GpuConverter>>) {
    let mut slot = CONVERTER.write().unwrap_or_else(PoisonError::into_inner);
    *slot = converter;
    FAILED.store(false, Ordering::Relaxed);
}

/// Whether a converter is set (the transcodes may convert on the graphics card).
pub(crate) fn gpu_conversion() -> bool {
    CONVERTER
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .is_some()
        && !FAILED.load(Ordering::Relaxed)
}

/// The largest side converted on the graphics card (a larger picture stays on the CPU).
const MAX_SIDE: u32 = 8192;

/// `frame` scaled into `(x, y, width, height)` of an output frame of `output` and converted to 4:2:0 at limited range
/// by BT.709 (`bt709`) or BT.601 on the graphics card, black around it (Y' 16, Cb and Cr 128), as its three planes;
/// `None` when no converter is set, the rectangle's sides or position are odd (4:2:0 places it in pairs of pixels) or
/// outside the frame, a side is over [`MAX_SIDE`], or the converter failed (then the run stays on the CPU): the caller
/// makes the picture on the CPU.
pub(crate) fn convert_placed(
    frame: &filmcraft_frame::VideoFrame,
    (x, y, width, height): (u32, u32, u32, u32),
    output: (u32, u32),
    bt709: bool,
) -> Option<[Vec<u8>; 3]> {
    if FAILED.load(Ordering::Relaxed)
        || [x, y, width, height, output.0, output.1]
            .iter()
            .any(|v| v % 2 != 0)
        || [frame.width, frame.height, output.0, output.1]
            .iter()
            .any(|&side| side == 0 || side > MAX_SIDE)
    {
        return None;
    }
    if x.checked_add(width)? > output.0 || y.checked_add(height)? > output.1 {
        return None;
    }
    let converter = CONVERTER
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()?;
    let rgba = frame.to_rgba8();
    match converter.convert(&rgba, (frame.width, frame.height), (width, height), bt709) {
        Ok(packed) => place(&packed, (x, y, width, height), output).or_else(|| {
            FAILED.store(true, Ordering::Relaxed);
            None
        }),
        Err(_) => {
            FAILED.store(true, Ordering::Relaxed);
            None
        }
    }
}

/// A packed I420 picture of `width × height` placed at `(x, y)` (all even) in planes of `output`, black around it.
fn place(
    packed: &[u8],
    (x, y, width, height): (u32, u32, u32, u32),
    (ow, oh): (u32, u32),
) -> Option<[Vec<u8>; 3]> {
    let [x, y, w, h, ow, oh] =
        [x, y, width, height, ow, oh].map(|v| usize::try_from(v).unwrap_or(usize::MAX));
    if x.checked_add(w)? > ow || y.checked_add(h)? > oh {
        return None;
    }
    let luma = w.checked_mul(h)?;
    let chroma = (w / 2).checked_mul(h / 2)?;
    let source_y = packed.get(..luma)?;
    let source_u = packed.get(luma..luma.checked_add(chroma)?)?;
    let source_v =
        packed.get(luma.checked_add(chroma)?..luma.checked_add(chroma.checked_mul(2)?)?)?;
    let mut planes = [
        vec![16u8; ow.checked_mul(oh)?],
        vec![128u8; (ow / 2).checked_mul(oh / 2)?],
        vec![128u8; (ow / 2).checked_mul(oh / 2)?],
    ];
    let copy = |into: &mut [u8],
                from: &[u8],
                (px, py, pw, ph, stride): (usize, usize, usize, usize, usize)|
     -> Option<()> {
        for row in 0..ph {
            let start = py.checked_add(row)?.checked_mul(stride)?.checked_add(px)?;
            into.get_mut(start..start.checked_add(pw)?)?
                .copy_from_slice(
                    from.get(row.checked_mul(pw)?..row.checked_add(1)?.checked_mul(pw)?)?,
                );
        }
        Some(())
    };
    let [py, pu, pv] = &mut planes;
    copy(py, source_y, (x, y, w, h, ow))?;
    copy(pu, source_u, (x / 2, y / 2, w / 2, h / 2, ow / 2))?;
    copy(pv, source_v, (x / 2, y / 2, w / 2, h / 2, ow / 2))?;
    Some(planes)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::*;

    /// A picture placed in the output frame: its planes at the place, black around it (Y' 16, Cb and Cr 128).
    #[test]
    fn a_placed_picture_has_black_around_it() {
        // 4 × 2: Y' 1..8, Cb 50 51, Cr 60 61.
        let packed = [1, 2, 3, 4, 5, 6, 7, 8, 50, 51, 60, 61];
        let [y, u, v] = place(&packed, (2, 2, 4, 2), (8, 6)).unwrap();
        assert_eq!(y.len(), 48);
        assert_eq!(&y[2 * 8..3 * 8], &[16, 16, 1, 2, 3, 4, 16, 16]);
        assert_eq!(&y[3 * 8..4 * 8], &[16, 16, 5, 6, 7, 8, 16, 16]);
        assert!(y[..16].iter().chain(&y[32..]).all(|&s| s == 16));
        assert_eq!(
            u,
            [128, 128, 128, 128, 128, 50, 51, 128, 128, 128, 128, 128]
        );
        assert_eq!(
            v,
            [128, 128, 128, 128, 128, 60, 61, 128, 128, 128, 128, 128]
        );
        // A picture that does not fit, or a packed frame too short.
        assert!(place(&packed, (6, 2, 4, 2), (8, 6)).is_none());
        assert!(place(&packed[..10], (2, 2, 4, 2), (8, 6)).is_none());
    }

    /// Nothing is converted on the graphics card for odd sides and places, or a place outside the frame (the CPU
    /// makes those pictures), whatever converter is set.
    #[test]
    fn odd_places_keep_the_cpu() {
        let frame = filmcraft_frame::VideoFrame::rgba8(4, 4, vec![128; 64]);
        assert!(convert_placed(&frame, (4, 0, 4, 4), (6, 4), false).is_none());
        for place in [(1, 0, 4, 4), (0, 0, 3, 4), (0, 0, 4, 4)] {
            let output = if place == (0, 0, 4, 4) {
                (5, 4)
            } else {
                (6, 6)
            };
            assert!(
                convert_placed(&frame, place, output, false).is_none(),
                "{place:?}"
            );
        }
    }
}
