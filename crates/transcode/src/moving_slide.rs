//! M6.801: a slide that pans and zooms, drawn for each frame from a picture with more detail than the frame holds.
//!
//! The slide had been made the frame's size first and that picture enlarged by up to 1.12 for every frame, two by two
//! pixels: a photo of thousands of pixels lost the detail an enlarged part of it could show, and a slow pan grew softer
//! and sharper again as its pixels fell between the frame's and onto them. Here the photo is made at most twice the
//! frame's size once ([`MovingSlide::new`]), and every frame takes its pixels from that in one step with the
//! three-lobed Lanczos kernel the still slides are made with ([`MovingSlide::frame`]). A move is a scale and a shift, so
//! the two axes are filtered one after the other.

use disccraft_photo::taps::{Taps, taps_around};

use crate::resample::{Table, across_value, down_row, in_rows, render_rgb_filtered};

/// The most picture pixels kept for a pixel of the frame, along each axis.
const MOST_DENSE: f64 = 2.0;
/// How much of the frame's surroundings is kept of a picture reaching past it, in frame pixels: more than the kernel
/// reaches.
const MARGIN: f64 = 4.0;
/// A picture made smaller than half its size is filtered by the kernel stretched by this times the scale, as a still
/// slide is (M6.767).
const SHARP: f64 = 0.9;

/// A slide's picture on the frame it moves across.
pub(crate) struct MovingSlide {
    /// RGB, `across.pixels` x `down.pixels`.
    rgb: Vec<u8>,
    across: Axis,
    down: Axis,
    /// The frame's size.
    frame: (usize, usize),
}

/// Where the picture lies along one axis of the frame, before it moves.
#[derive(Debug, Clone, Copy)]
struct Axis {
    /// The picture's pixels.
    pixels: usize,
    /// The frame's pixel edges its first pixel starts at and its last one ends at.
    start: f64,
    end: f64,
    /// How much wider than the scale the kernel is (1, or [`SHARP`]).
    width: f64,
}

impl Axis {
    /// The source pixels `from..to` of a `source` pixels long axis placed at `at`, `placed` frame pixels long, that a
    /// frame of `frame` pixels can show, and where they lie.
    fn of(source: u32, at: i64, placed: u32, frame: u32) -> Option<(std::ops::Range<usize>, Self)> {
        if source == 0 || placed == 0 {
            return None;
        }
        let (source, placed, at) = (f64::from(source), f64::from(placed), at as f64);
        let per_frame_pixel = source / placed;
        // `as` saturates; both are within the source.
        let from = ((-MARGIN - at) * per_frame_pixel)
            .floor()
            .clamp(0.0, source);
        let to = ((f64::from(frame) + MARGIN - at) * per_frame_pixel)
            .ceil()
            .clamp(0.0, source);
        (from < to).then(|| {
            let axis = Self {
                pixels: (to - from) as usize,
                start: at + from / per_frame_pixel,
                end: at + to / per_frame_pixel,
                width: if per_frame_pixel > 2.0 { SHARP } else { 1.0 },
            };
            (from as usize..to as usize, axis)
        })
    }

    /// The size this axis is kept at: [`MOST_DENSE`] pixels a frame pixel, never more than it has.
    fn kept(&self) -> usize {
        let most = ((self.end - self.start) * MOST_DENSE).ceil().max(1.0);
        self.pixels.min(most as usize)
    }

    /// The taps of each of `frame` pixels when the frame shows the part of `1 / scale` its size around `centre` (a place
    /// on it); past the picture's ends there is black, in part for a pixel an end falls in.
    fn taps(&self, frame: usize, scale: f64, centre: f64) -> Vec<Taps> {
        let dense = self.pixels as f64 / (self.end - self.start);
        let half = 0.5 / scale;
        (0..frame)
            .map(|index| {
                let at = centre + (index as f64 + 0.5 - frame as f64 / 2.0) / scale;
                let covered = ((at + half).min(self.end) - (at - half).max(self.start)) * scale;
                let mut taps = taps_around(
                    self.pixels,
                    (at - self.start) * dense - 0.5,
                    dense / scale * self.width,
                );
                // A hair less than whole is the arithmetic's.
                if covered < 0.999 {
                    let covered = covered.max(0.0);
                    for weight in &mut taps.weights {
                        // `as` saturates; a part of a weight fits.
                        *weight = (f64::from(*weight) * covered).round() as i32;
                    }
                }
                taps
            })
            .collect()
    }
}

impl MovingSlide {
    /// The picture `rgba` of `source` pixels, placed on a frame of `frame` pixels at `(x, y)`, `(width, height)` large
    /// (it may reach past the frame). `None` when the sizes do not fit.
    pub(crate) fn new(
        rgba: &[u8],
        source: (u32, u32),
        (x, y, width, height): (i64, i64, u32, u32),
        frame: (u32, u32),
    ) -> Option<Self> {
        let (columns, mut across) = Axis::of(source.0, x, width, frame.0)?;
        let (rows, mut down) = Axis::of(source.1, y, height, frame.1)?;
        let stride = usize::try_from(source.0).ok()?;
        let (pixels, _) = rgba.as_chunks::<4>();
        // The part a frame can show.
        let cut: Vec<[u8; 4]> = if columns.len() == stride {
            let from = rows.start.checked_mul(stride)?;
            pixels.get(from..rows.end.checked_mul(stride)?)?.to_vec()
        } else {
            let mut cut = Vec::with_capacity(columns.len().checked_mul(rows.len())?);
            for row in rows {
                let line = row.checked_mul(stride)?;
                cut.extend_from_slice(
                    pixels.get(line.checked_add(columns.start)?..line.checked_add(columns.end)?)?,
                );
            }
            cut
        };
        let size = |axis: &Axis| u32::try_from(axis.pixels).ok();
        let shown = (size(&across)?, size(&down)?);
        (across.pixels, down.pixels) = (across.kept(), down.kept());
        let kept = (size(&across)?, size(&down)?);
        let rgb = render_rgb_filtered(cut.as_flattened(), shown, (0, 0, kept.0, kept.1), kept)?;
        Some(Self {
            rgb,
            across,
            down,
            frame: (
                usize::try_from(frame.0).ok()?,
                usize::try_from(frame.1).ok()?,
            ),
        })
    }

    /// The frame (RGB) that shows the part of `1 / scale` its size around `centre`, in frame widths and heights from its
    /// middle ([`crate::slideshow::Motion::at`]).
    pub(crate) fn frame(&self, (scale, x, y): (f32, f32, f32)) -> Option<Vec<u8>> {
        let (width, height) = self.frame;
        let scale = f64::from(scale).max(1.0);
        let centre = |size: usize, from_middle: f32| size as f64 * (0.5 + f64::from(from_middle));
        let columns = self.across.taps(width, scale, centre(width, x));
        let columns = Table::new(&columns, self.across.pixels)?;
        let mut rows = self.down.taps(height, scale, centre(height, y));
        let stride = width.checked_mul(3)?;

        // Across: the picture's rows the frame takes something of.
        let top = rows.iter().map(|taps| taps.first).min()?;
        let bottom = rows
            .iter()
            .map(|taps| taps.first + taps.weights.len())
            .max()?;
        for taps in &mut rows {
            taps.first -= top;
        }
        let line = self.across.pixels.checked_mul(3)?;
        let mut across = vec![0i32; bottom.checked_sub(top)?.checked_mul(stride)?];
        in_rows(&mut across, stride, |row, out| {
            let from = (top + row) * line;
            let (pixels, _) = self
                .rgb
                .get(from..from + line)
                .unwrap_or_default()
                .as_chunks::<3>();
            let (out, _) = out.as_chunks_mut::<3>();
            for (slot, (first, weights)) in out.iter_mut().zip(columns.samples()) {
                let mut sum = [0i32; 3];
                let pixels = pixels.get(first..first + weights.len()).unwrap_or_default();
                for (pixel, weight) in pixels.iter().zip(weights) {
                    for (total, value) in sum.iter_mut().zip(pixel) {
                        *total += i32::from(*value) * i32::from(*weight);
                    }
                }
                *slot = sum.map(across_value);
            }
        });

        // Down, into the frame.
        let mut rgb = vec![0u8; stride.checked_mul(height)?];
        in_rows(&mut rgb, stride, |index, out| {
            if let Some(taps) = rows.get(index) {
                down_row(&across, stride, taps, out);
            }
        });
        Some(rgb)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::{MovingSlide, SHARP};
    use crate::resample::render_rgb_filtered;
    use disccraft_photo::taps::{ONE, taps_around};

    /// A photo's stand-in: rings ever finer towards the right, and a colour that changes slowly down.
    fn rings(width: u32, height: u32) -> Vec<u8> {
        let at = |x: u32, y: u32| {
            let (x, y) = (
                f64::from(x) / f64::from(width),
                f64::from(y) / f64::from(height),
            );
            let wave = (x * x * f64::from(width) * 0.6 + y * 40.0).sin();
            let level = 128.0 + 90.0 * wave;
            [level, 128.0 + 60.0 * wave, 40.0 + 150.0 * y].map(|value| value.round() as u8)
        };
        (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let [r, g, b] = at(x, y);
                [r, g, b, 255]
            })
            .collect()
    }

    fn psnr(left: &[u8], right: &[u8]) -> f64 {
        assert_eq!(left.len(), right.len());
        let squares: f64 = left
            .iter()
            .zip(right)
            .map(|(left, right)| (f64::from(*left) - f64::from(*right)).powi(2))
            .sum();
        10.0 * (255.0 * 255.0 * left.len() as f64 / squares.max(1e-9)).log10()
    }

    /// The frame that shows `rgba` at `scale` around `centre` (frame pixels), each pixel made of the photo's own in
    /// floating point: what there is to show.
    fn ideal(
        rgba: &[u8],
        (sw, sh): (usize, usize),
        (width, height): (usize, usize),
        scale: f64,
        (cx, cy): (f64, f64),
    ) -> Vec<u8> {
        let taps = |source: usize, out: usize, centre: f64| {
            let dense = source as f64 / out as f64;
            (0..out)
                .map(|index| {
                    let at = centre + (index as f64 + 0.5 - out as f64 / 2.0) / scale;
                    taps_around(source, at * dense - 0.5, dense / scale * SHARP)
                })
                .collect::<Vec<_>>()
        };
        let (columns, rows) = (taps(sw, width, cx), taps(sh, height, cy));
        let one = f64::from(ONE);
        let across: Vec<f64> = (0..sh)
            .flat_map(|y| columns.iter().map(move |taps| (y, taps)))
            .flat_map(|(y, taps)| {
                [0, 1, 2].map(|channel| {
                    taps.weights
                        .iter()
                        .enumerate()
                        .map(|(at, weight)| {
                            f64::from(rgba[(y * sw + taps.first + at) * 4 + channel])
                                * f64::from(*weight)
                                / one
                        })
                        .sum()
                })
            })
            .collect();
        rows.iter()
            .flat_map(|taps| (0..width * 3).map(move |x| (taps, x)))
            .map(|(taps, x)| {
                let sum: f64 = taps
                    .weights
                    .iter()
                    .enumerate()
                    .map(|(at, weight)| {
                        across[(taps.first + at) * width * 3 + x] * f64::from(*weight) / one
                    })
                    .sum();
                sum.round().clamp(0.0, 255.0) as u8
            })
            .collect()
    }

    /// The slide at rest is the still slide's picture, its black bars too; and moved, it is what the whole photo makes
    /// (the frame-sized picture enlarged, as it was before, kept far less).
    #[test]
    fn a_moving_slide_keeps_the_photo_s_detail() {
        let (source, frame) = ((1440u32, 960u32), (180u32, 120u32));
        let rgba = rings(source.0, source.1);
        let slide = MovingSlide::new(&rgba, source, (0, 0, 180, 120), frame).unwrap();
        // Twice the frame, whatever the photo has.
        assert_eq!((slide.across.pixels, slide.down.pixels), (360, 240));
        let still = render_rgb_filtered(&rgba, source, (0, 0, 180, 120), frame).unwrap();
        let rest = slide.frame((1.0, 0.0, 0.0)).unwrap();
        assert!(psnr(&rest, &still) > 40.0, "{}", psnr(&rest, &still));
        for (scale, x, y) in [
            (1.12f32, 0.0f32, 0.0f32),
            (1.12, -0.05, 0.02),
            (1.05, 0.013, 0.0),
        ] {
            let best = ideal(
                &rgba,
                (1440, 960),
                (180, 120),
                f64::from(scale),
                (180.0 * (0.5 + f64::from(x)), 120.0 * (0.5 + f64::from(y))),
            );
            let moved = slide.frame((scale, x, y)).unwrap();
            assert!(
                psnr(&moved, &best) > 38.0,
                "{scale}: {}",
                psnr(&moved, &best)
            );
            let from_the_frame = MovingSlide::new(
                &still
                    .chunks(3)
                    .flat_map(|rgb| [rgb[0], rgb[1], rgb[2], 255])
                    .collect::<Vec<_>>(),
                frame,
                (0, 0, 180, 120),
                frame,
            )
            .unwrap()
            .frame((scale, x, y))
            .unwrap();
            let before = psnr(&from_the_frame, &best);
            assert!(psnr(&moved, &best) > before + 3.0, "{scale}: {before}");
        }
    }

    /// A letterboxed picture's bars are black and move with it; one larger than the frame fills it to its edges, at any
    /// moment; one smaller keeps its own pixels.
    #[test]
    fn bars_and_edges_stay_clean() {
        let (frame, source) = ((90u32, 60u32), (300u32, 100u32));
        let white = vec![255u8; 300 * 100 * 4];
        let slide = MovingSlide::new(&white, source, (0, 15, 90, 30), frame).unwrap();
        let level = |rgb: &[u8], x: usize, y: usize| rgb[(y * 90 + x) * 3];
        let rest = slide.frame((1.0, 0.0, 0.0)).unwrap();
        for y in 0..60 {
            let expected = if (15..45).contains(&y) { 255 } else { 0 };
            assert!((0..90).all(|x| level(&rest, x, y) == expected), "{y}");
        }
        // Enlarged: the bars' edges 15 pixels from the middle are 18.75 from it, a quarter of a pixel into row 11.
        let large = slide.frame((1.25, 0.0, 0.0)).unwrap();
        assert_eq!((level(&large, 45, 10), level(&large, 45, 12)), (0, 255));
        assert!(
            level(&large, 45, 11).abs_diff(191) <= 2,
            "{}",
            level(&large, 45, 11)
        );

        // Reaching past the frame on both sides: no black at its edges, at the ends of the way too.
        for placed in [(-45, 0, 180, 60), (0, 0, 90, 60)] {
            let slide = MovingSlide::new(&white, source, placed, frame).unwrap();
            for x in [-0.0535, 0.0, 0.0535] {
                let moved = slide.frame((1.12, x, 0.0)).unwrap();
                assert!(moved.iter().all(|value| *value == 255), "{placed:?} {x}");
            }
        }
        let small =
            MovingSlide::new(&white[..30 * 20 * 4], (30, 20), (30, 20, 30, 20), frame).unwrap();
        assert_eq!((small.across.pixels, small.down.pixels), (30, 20));
        assert!(MovingSlide::new(&white, source, (200, 0, 90, 60), frame).is_none());
        assert!(MovingSlide::new(&white, (0, 0), (0, 0, 90, 60), frame).is_none());
        assert!(MovingSlide::new(&white[..40], source, (0, 0, 90, 60), frame).is_none());
    }
}
