//! M6.664: the colours a container says its video is in, for the formats DiscCraft decodes itself whose bitstream
//! carries no colour description of its own (FFV1, H.263, Theora that leaves its colour space undefined). Matroska
//! keeps them in the track's `Colour` element (RFC 9559 §5.1.4.1.28.21: `MatrixCoefficients`, `Range`,
//! `TransferCharacteristics`, `Primaries`), MOV / MP4 in the sample entry's `colr` box (ISO/IEC 14496-12 §12.1.5:
//! `nclx` with the full-range flag, QuickTime `nclc` without one); both give the code points of ITU-T H.273
//! (ISO/IEC 23091-2). A value the container leaves out, or marks unspecified, keeps the decoder's own choice (BT.601
//! up to 576 lines, BT.709 above, studio range).

use craft_media::isobmff::ColorInfo as Colr;
use craft_media::matroska::Color as MatroskaColour;
use filmcraft_color::{ColorInfo, Matrix, Primaries, Range, Transfer};
use filmcraft_frame::{PixelData, VideoFrame};

/// What a container says of its video's colours: each value `None` where it says nothing usable.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ContainerColour {
    pub(crate) matrix: Option<Matrix>,
    pub(crate) transfer: Option<Transfer>,
    pub(crate) primaries: Option<Primaries>,
    pub(crate) range: Option<Range>,
}

impl ContainerColour {
    /// A Matroska track's `Colour` element. `Range` 1 is the broadcast (studio) range, 2 the full range; 0
    /// (unspecified) and 3 (defined by the matrix and transfer) say nothing here.
    pub(crate) fn of_matroska(colour: &MatroskaColour) -> Self {
        Self {
            matrix: colour.matrix_coefficients.and_then(matrix_of),
            transfer: colour.transfer_characteristics.and_then(transfer_of),
            primaries: colour.primaries.and_then(primaries_of),
            range: match colour.range {
                Some(1) => Some(Range::Limited),
                Some(2) => Some(Range::Full),
                _ => None,
            },
        }
    }

    /// A MOV / MP4 sample entry's `colr` box: `nclx` (with the range it flags) or `nclc` (studio range unsaid). An ICC
    /// profile is not read.
    pub(crate) fn of_colr(colr: &Colr) -> Self {
        match colr {
            Colr::Nclx {
                primaries,
                transfer,
                matrix,
                full_range,
            } => Self {
                matrix: matrix_of(u64::from(*matrix)),
                transfer: transfer_of(u64::from(*transfer)),
                primaries: primaries_of(u64::from(*primaries)),
                range: Some(if *full_range {
                    Range::Full
                } else {
                    Range::Limited
                }),
            },
            Colr::Nclc {
                primaries,
                transfer,
                matrix,
            } => Self {
                matrix: matrix_of(u64::from(*matrix)),
                transfer: transfer_of(u64::from(*transfer)),
                primaries: primaries_of(u64::from(*primaries)),
                range: None,
            },
            Colr::Icc { .. } => Self::default(),
        }
    }

    /// `frame`'s colours with what the container says put over the decoder's own choice; a frame of RGB samples (its
    /// colours its own) is left as it is.
    pub(crate) fn apply(&self, frame: &mut VideoFrame) {
        if !matches!(frame.data, PixelData::Yuv8 { .. } | PixelData::Yuv16 { .. }) {
            return;
        }
        frame.color = self.over(frame.color);
    }

    /// `color` with the values the container gives in place of its own.
    pub(crate) fn over(&self, color: ColorInfo) -> ColorInfo {
        ColorInfo {
            matrix: self.matrix.unwrap_or(color.matrix),
            transfer: self.transfer.unwrap_or(color.transfer),
            primaries: self.primaries.unwrap_or(color.primaries),
            range: self.range.unwrap_or(color.range),
        }
    }
}

/// An H.273 `MatrixCoefficients` code DiscCraft converts with: BT.709 (1), BT.601 (5, 6), BT.2020 non-constant (9;
/// 10 converted as 9). 0 (RGB), 2 (unspecified) and the rest say nothing usable.
fn matrix_of(code: u64) -> Option<Matrix> {
    Matrix::from_code(u8::try_from(code).ok()?)
}

/// An H.273 `TransferCharacteristics` code: BT.709 and those curves read as it (1, 6, 14, 15), sRGB (13), linear (8),
/// PQ (16), HLG (18).
fn transfer_of(code: u64) -> Option<Transfer> {
    Transfer::from_code(u8::try_from(code).ok()?)
}

/// An H.273 `ColourPrimaries` code: BT.709 (1), BT.601's 625 lines (5, BT.470 B/G) and 525 lines (6 SMPTE 170M, 7
/// SMPTE 240M), BT.2020 (9), Display P3 (12, SMPTE EG 432-1).
fn primaries_of(code: u64) -> Option<Primaries> {
    match code {
        1 => Some(Primaries::Bt709),
        5 => Some(Primaries::Bt601_625),
        6 | 7 => Some(Primaries::Bt601_525),
        9 => Some(Primaries::Bt2020),
        12 => Some(Primaries::P3D65),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use filmcraft_frame::Chroma;
    use filmcraft_time::Tick;

    fn matroska(matrix: Option<u64>, range: Option<u64>) -> MatroskaColour {
        MatroskaColour {
            matrix_coefficients: matrix,
            range,
            ..MatroskaColour::default()
        }
    }

    fn yuv_frame(color: ColorInfo) -> VideoFrame {
        VideoFrame {
            width: 2,
            height: 2,
            data: PixelData::Yuv8 {
                planes: [
                    Arc::new(vec![16; 4]),
                    Arc::new(vec![128]),
                    Arc::new(vec![128]),
                ],
                chroma: Chroma::C420,
                alpha: None,
            },
            color,
            par: (1, 1),
            pts: Tick(0),
        }
    }

    const SD: ColorInfo = ColorInfo {
        matrix: Matrix::Bt601,
        transfer: Transfer::Bt709,
        primaries: Primaries::Bt601_525,
        range: Range::Limited,
    };

    /// A Matroska `Colour` of BT.709 and the full range puts both over the decoder's SD choice; the values it leaves
    /// out stay the decoder's.
    #[test]
    fn a_matroska_colour_element_is_put_over_the_decoders_choice() {
        let container = ContainerColour::of_matroska(&matroska(Some(1), Some(2)));
        let mut frame = yuv_frame(SD);
        container.apply(&mut frame);
        assert_eq!(
            frame.color,
            ColorInfo {
                matrix: Matrix::Bt709,
                range: Range::Full,
                ..SD
            }
        );
    }

    /// Unspecified (matrix 2, range 0) and "defined by the matrix and transfer" (range 3) say nothing: the decoder's
    /// choice stays.
    #[test]
    fn unspecified_values_keep_the_decoders_choice() {
        for colour in [
            matroska(Some(2), Some(0)),
            matroska(None, Some(3)),
            matroska(None, None),
        ] {
            let container = ContainerColour::of_matroska(&colour);
            assert_eq!(container, ContainerColour::default());
            assert_eq!(container.over(SD), SD);
        }
    }

    /// `nclx` gives its range always (its flag), `nclc` none; an ICC profile says nothing here.
    #[test]
    fn colr_boxes_give_their_codes() {
        let nclx = ContainerColour::of_colr(&Colr::Nclx {
            primaries: 1,
            transfer: 1,
            matrix: 1,
            full_range: false,
        });
        assert_eq!(nclx.over(SD), ColorInfo::REC709);
        let nclc = ContainerColour::of_colr(&Colr::Nclc {
            primaries: 5,
            transfer: 1,
            matrix: 6,
        });
        assert_eq!(
            nclc,
            ContainerColour {
                matrix: Some(Matrix::Bt601),
                transfer: Some(Transfer::Bt709),
                primaries: Some(Primaries::Bt601_625),
                range: None,
            }
        );
        let icc = ContainerColour::of_colr(&Colr::Icc {
            kind: craft_media::isobmff::FourCc(*b"prof"),
            profile: Vec::new(),
        });
        assert_eq!(icc, ContainerColour::default());
    }

    /// M6.672: any code a container gives (each H.273 field written as a Matroska unsigned integer of any size, or a
    /// `colr` box's 16-bit one) maps to a colour DiscCraft converts with or to nothing, never to one the comments do
    /// not name (0, RGB, among them: a YUV frame tagged so is not read as RGB).
    #[test]
    fn any_code_maps_to_a_known_colour_or_nothing() {
        let mut codes: Vec<u64> = (0..=300).collect();
        codes.extend([
            u64::from(u16::MAX),
            u64::from(u32::MAX),
            1 << 32 | 1,
            1 << 40 | 9,
            u64::MAX,
            u64::MAX - 1,
        ]);
        for &code in &codes {
            let wide = matroska(Some(code), Some(code));
            let colour = ContainerColour::of_matroska(&MatroskaColour {
                transfer_characteristics: Some(code),
                primaries: Some(code),
                ..wide
            });
            let narrow = u16::try_from(code).ok();
            if let Some(matrix) = colour.matrix {
                assert!(
                    [1, 5, 6, 9, 10].contains(&code),
                    "matrix code {code} read as {matrix:?}"
                );
            }
            if let Some(transfer) = colour.transfer {
                assert!(
                    [1, 6, 8, 13, 14, 15, 16, 18].contains(&code),
                    "transfer code {code} read as {transfer:?}"
                );
            }
            if colour.primaries.is_some() {
                assert!([1, 5, 6, 7, 9, 12].contains(&code), "primaries code {code}");
            }
            if colour.range.is_some() {
                assert!([1, 2].contains(&code), "range code {code}");
            }
            if let Some(narrow) = narrow {
                for colr in [
                    Colr::Nclx {
                        primaries: narrow,
                        transfer: narrow,
                        matrix: narrow,
                        full_range: code % 2 == 1,
                    },
                    Colr::Nclc {
                        primaries: narrow,
                        transfer: narrow,
                        matrix: narrow,
                    },
                ] {
                    let boxed = ContainerColour::of_colr(&colr);
                    assert_eq!(boxed.matrix, matrix_of(code));
                    assert_eq!(boxed.transfer, transfer_of(code));
                    assert_eq!(boxed.primaries, primaries_of(code));
                }
            }
            // Put over a frame's colours, whatever they are.
            let mut frame = yuv_frame(SD);
            colour.apply(&mut frame);
        }
    }

    /// An RGB frame's colours are its own: a container's matrix is not put on it.
    #[test]
    fn rgb_frames_are_left_alone() {
        let container = ContainerColour::of_matroska(&matroska(Some(1), Some(1)));
        let mut frame = VideoFrame {
            width: 1,
            height: 1,
            data: PixelData::Rgba8(Arc::new(vec![0, 0, 0, 255])),
            color: ColorInfo::SRGB_FULL,
            par: (1, 1),
            pts: Tick(0),
        };
        container.apply(&mut frame);
        assert_eq!(frame.color, ColorInfo::SRGB_FULL);
    }
}
