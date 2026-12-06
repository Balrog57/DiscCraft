//! M6.575: a DVD's pictures made from the decoded picture's own planes, without turning it into RGB and back. The
//! RGB route turned the whole decoded picture into RGBA at its own size (two million pixels for 1080 lines), scaled
//! that, and made 4:2:0 of it again: four to five milliseconds a picture on the thread that feeds the encoder, which
//! then waited (more than half the time of a 1080p source's DVD). Here, as the HD transcode's planes do (M12.46 to
//! M12.50), the planes are brought to 8-bit 4:2:0, scaled each on its own into the DVD frame (the luma by the same
//! bilinear sampling as the RGB route, or "Use Maximum Render Quality"'s filter; the chroma by the area filter), and
//! their colours moved to BT.601 at 16–235 (the DVD's, as the RGB route's conversion makes them) where there are
//! fewer pixels.
//!
//! An interlaced picture (a DVD that keeps the fields apart, M12.26) keeps them apart here too: each luma line is made
//! of the source lines of its own field at its place in the frame (as the RGB route's fields), 4:2:2 chroma becomes
//! 4:2:0 from two lines of the same field (13818-2 6.1.1.8: a 4:2:0 chroma line of an interlaced frame belongs to one
//! field), the chroma is scaled a field at a time, and the colours are moved a field at a time.
//!
//! What the planes do not take is rendered through RGB as before: RGB pictures, 4:4:4, alpha, BT.2020 or HDR colours,
//! odd sizes or places in the frame.

use std::borrow::Cow;

use filmcraft_color::Matrix;
use filmcraft_frame::{Chroma, PixelData, VideoFrame};

use crate::picture::{Target, target_geometry};
use crate::plane_colour::{ColourMap, PlanePicture, colour_map_to, plane_picture};

/// `frame` as the DVD's `width` x `height` 4:2:0 picture at the display aspect `target`, fields kept apart when
/// `fields`; `None` when the planes do not take it (it is then rendered through RGB).
pub(crate) fn plane_frame420(
    frame: &VideoFrame,
    (width, height): (u16, u16),
    target: Target,
    max_quality: bool,
    fields: bool,
) -> Option<disccraft_mpeg2venc::Frame420> {
    let map = colour_map_to(frame.color, Matrix::Bt601)?;
    let picture = if fields {
        field_picture(frame)?
    } else {
        plane_picture(frame)?
    };
    let (ow, oh) = (usize::from(width), usize::from(height));
    let geometry = target_geometry(
        frame.width,
        frame.height,
        frame.par,
        u32::from(height),
        target,
    )?;
    let place = (
        usize::try_from(geometry.x).ok()?,
        usize::try_from(geometry.y).ok()?,
        usize::try_from(geometry.width).ok()?,
        usize::try_from(geometry.height).ok()?,
    );
    // The chroma's lines are whole: two luma lines each, and with fields two of each field.
    let step = if fields { 4 } else { 2 };
    let fits = |value: usize, by: usize| value.is_multiple_of(by);
    if !(fits(picture.width, 2)
        && fits(picture.height, step)
        && fits(ow, 2)
        && fits(oh, step)
        && fits(place.0, 2)
        && fits(place.2, 2)
        && fits(place.1, step)
        && fits(place.3, step)
        && place.0.checked_add(place.2)? <= ow
        && place.1.checked_add(place.3)? <= oh)
    {
        return None;
    }
    let fills = place == (0, 0, ow, oh) && (picture.width, picture.height) == (ow, oh);
    // The colours moved where there are fewer pixels: before a picture is made larger, after one is made smaller.
    let source_pixels = picture.width.checked_mul(picture.height)?;
    let output_pixels = ow.checked_mul(oh)?;
    let before = map.filter(|_| source_pixels <= output_pixels);
    let mut picture = picture;
    if let Some(map) = before {
        let (mut y, mut u, mut v) = (
            picture.y.into_owned(),
            picture.u.into_owned(),
            picture.v.into_owned(),
        );
        apply(
            &map,
            (&mut y, &mut u, &mut v),
            (picture.width, picture.height),
            fields,
        )?;
        picture = PlanePicture {
            y: Cow::Owned(y),
            u: Cow::Owned(u),
            v: Cow::Owned(v),
            ..picture
        };
    }
    let after = map.filter(|_| before.is_none());
    // A matrix change takes a part of the chroma into each luma sample. Made after the picture is made smaller, that
    // part comes from the source's chroma scaled as the luma is ([`ColourMap::luma_part`]), as the RGB route has it
    // (each pixel's own colour): from the smaller picture's 4:2:0 chroma, colour edges blurred into the luma. Moving
    // the whole source's colours first did the same at a 4K picture's full size (4K to DVD 154 -> 87 frames a
    // second).
    let part = match after {
        Some(map) if map.mixes() && !fills => {
            Some(scaled_part(&map, &picture, (ow, oh), place, fields)?)
        }
        _ => None,
    };
    let (mut y, mut u, mut v) = if fills {
        (
            picture.y.into_owned(),
            picture.u.into_owned(),
            picture.v.into_owned(),
        )
    } else {
        scaled(
            &picture,
            (ow, oh),
            place,
            (max_quality, fields),
            after.map_or(16, |map| map.black),
        )?
    };
    if let Some(map) = after {
        match &part {
            Some(part) => map.apply_with_part((&mut y, &mut u, &mut v), part, (ow, oh))?,
            None => apply(&map, (&mut y, &mut u, &mut v), (ow, oh), fields)?,
        }
    }
    Some(disccraft_mpeg2venc::Frame420 {
        width,
        height,
        y,
        cb: u,
        cr: v,
    })
}

/// `picture`'s planes scaled into `place` of an `ow` x `oh` frame, `black` luma and 128 chroma around it.
fn scaled(
    picture: &PlanePicture<'_>,
    (ow, oh): (usize, usize),
    place: (usize, usize, usize, usize),
    (max_quality, fields): (bool, bool),
    black: u8,
) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let (sw, sh) = (picture.width, picture.height);
    let mut out_y = vec![black; ow.checked_mul(oh)?];
    let mut out_u = vec![128_u8; (ow / 2).checked_mul(oh / 2)?];
    let mut out_v = out_u.clone();
    // Without "Use Maximum Render Quality" fields are scaled bilinearly, as through RGB.
    // M6.648: what "Use Maximum Render Quality" makes larger, the chroma too, by the Lanczos kernel.
    let enlarge = if max_quality && !fields {
        crate::resample::Enlarge::Lanczos
    } else {
        crate::resample::Enlarge::Linear
    };
    if max_quality && !fields {
        crate::resample::scale_plane_filtered(
            &picture.y,
            (sw, sh),
            &mut out_y,
            ow,
            place,
            enlarge,
        )?;
    } else if max_quality {
        // M6.651: an interlaced picture's fields each filtered in its own lines, at its place in the frame.
        crate::resample::scale_plane_fields_filtered(&picture.y, (sw, sh), &mut out_y, ow, place)?;
    } else {
        crate::hd::scale_plane_bilinear_as(&picture.y, (sw, sh), &mut out_y, ow, place, fields)?;
    }
    let (x, y, w, h) = place;
    for (source, out) in [(&*picture.u, &mut out_u), (&*picture.v, &mut out_v)] {
        if fields && max_quality {
            // M6.651: an interlaced picture's chroma lines alternate between its fields as its luma lines do.
            crate::resample::scale_plane_fields_filtered(
                source,
                (sw / 2, sh / 2),
                out,
                ow / 2,
                (x / 2, y / 2, w / 2, h / 2),
            )?;
        } else if fields {
            // Each field's chroma lines on their own: a quarter of the luma's lines each.
            let [top, bottom] = split_fields(source, sw / 2);
            let mut halves = [
                vec![128_u8; (ow / 2).checked_mul(oh / 4)?],
                vec![128_u8; (ow / 2).checked_mul(oh / 4)?],
            ];
            for (field, half) in [top, bottom].iter().zip(halves.iter_mut()) {
                crate::resample::scale_plane_filtered(
                    field,
                    (sw / 2, sh / 4),
                    half,
                    ow / 2,
                    (x / 2, y / 4, w / 2, h / 4),
                    enlarge,
                )?;
            }
            let [top, bottom] = &halves;
            merge_fields([top, bottom], ow / 2, out)?;
        } else {
            crate::resample::scale_plane_filtered(
                source,
                (sw / 2, sh / 2),
                out,
                ow / 2,
                (x / 2, y / 2, w / 2, h / 2),
                enlarge,
            )?;
        }
    }
    Some((out_y, out_u, out_v))
}

/// The luma's part of `picture`'s chroma for `map` ([`ColourMap::luma_part`]) scaled into `place` of an `ow` x `oh`
/// luma plane as the luma is (bilinear; with `fields` from the chroma lines of each line's own field), none (128)
/// around it.
fn scaled_part(
    map: &ColourMap,
    picture: &PlanePicture<'_>,
    (ow, oh): (usize, usize),
    place: (usize, usize, usize, usize),
    fields: bool,
) -> Option<Vec<u8>> {
    let part = map.luma_part(&picture.u, &picture.v);
    let mut out = vec![128_u8; ow.checked_mul(oh)?];
    crate::hd::scale_plane_bilinear_as(
        &part,
        (picture.width / 2, picture.height / 2),
        &mut out,
        ow,
        place,
        fields,
    )?;
    Some(out)
}

/// `map` applied to 4:2:0 planes of `width` x `height`: as a whole, or with `fields` a field at a time (each field's
/// luma lines with its own chroma lines, a 4:2:0 picture of half the height).
fn apply(
    map: &ColourMap,
    (y, u, v): (&mut Vec<u8>, &mut Vec<u8>, &mut Vec<u8>),
    (width, height): (usize, usize),
    fields: bool,
) -> Option<()> {
    if !fields {
        return map.apply(
            (y.as_mut_slice(), u.as_mut_slice(), v.as_mut_slice()),
            (width, height),
        );
    }
    let [mut y0, mut y1] = split_fields(y, width);
    let [mut u0, mut u1] = split_fields(u, width / 2);
    let [mut v0, mut v1] = split_fields(v, width / 2);
    map.apply((&mut y0, &mut u0, &mut v0), (width, height / 2))?;
    map.apply((&mut y1, &mut u1, &mut v1), (width, height / 2))?;
    merge_fields([&y0, &y1], width, y)?;
    merge_fields([&u0, &u1], width / 2, u)?;
    merge_fields([&v0, &v1], width / 2, v)
}

/// The even lines and the odd lines of a plane `width` samples a row.
fn split_fields(plane: &[u8], width: usize) -> [Vec<u8>; 2] {
    let mut fields = [
        Vec::with_capacity(plane.len() / 2),
        Vec::with_capacity(plane.len() / 2),
    ];
    if width == 0 {
        return fields;
    }
    for (index, line) in plane.chunks_exact(width).enumerate() {
        if let Some(field) = fields.get_mut(index % 2) {
            field.extend_from_slice(line);
        }
    }
    fields
}

/// Two fields' lines interleaved into `out` (the top field's on the even lines).
fn merge_fields([top, bottom]: [&[u8]; 2], width: usize, out: &mut [u8]) -> Option<()> {
    if width == 0 {
        return Some(());
    }
    for (index, line) in out.chunks_exact_mut(width).enumerate() {
        let field = if index % 2 == 0 { top } else { bottom };
        let start = (index / 2).checked_mul(width)?;
        line.copy_from_slice(field.get(start..start.checked_add(width)?)?);
    }
    Some(())
}

/// [`plane_picture`] of an interlaced picture: 4:2:2 chroma made 4:2:0 from two lines of the same field (4:2:0 line
/// `j` belongs to field `j % 2` and is the mean of that field's lines `2·(j / 2)` and the next, which are frame lines
/// `4·(j / 2) + j % 2` and two below). 4:2:0 as decoded (its lines already alternate between the fields).
pub(crate) fn field_picture(frame: &VideoFrame) -> Option<PlanePicture<'_>> {
    let PixelData::Yuv8 {
        planes: [_, u, v],
        chroma: Chroma::C422,
        alpha: None,
    } = &frame.data
    else {
        // 4:2:0, and what the frame-based route turns away; 16-bit 4:2:2 goes through RGB.
        return match &frame.data {
            PixelData::Yuv8 {
                chroma: Chroma::C420,
                ..
            } => plane_picture(frame),
            _ => None,
        };
    };
    let picture = plane_picture(frame)?;
    let half = picture.width / 2;
    let lines = picture.height;
    if half == 0 || lines < 4 || u.len() != half.checked_mul(lines)? || v.len() != u.len() {
        return None;
    }
    let pair = |plane: &[u8]| -> Option<Vec<u8>> {
        let mut out = vec![0_u8; half.checked_mul(lines / 2)?];
        for (j, row) in out.chunks_exact_mut(half).enumerate() {
            let first = 4 * (j / 2) + j % 2;
            let second = (first + 2).min(lines - 2 + j % 2);
            let a = plane.get(first * half..(first + 1) * half)?;
            let b = plane.get(second * half..(second + 1) * half)?;
            for ((out, a), b) in row.iter_mut().zip(a).zip(b) {
                *out = u8::try_from((u16::from(*a) + u16::from(*b)).div_ceil(2)).unwrap_or(u8::MAX);
            }
        }
        Some(out)
    };
    Some(PlanePicture {
        u: Cow::Owned(pair(u)?),
        v: Cow::Owned(pair(v)?),
        ..picture
    })
}
