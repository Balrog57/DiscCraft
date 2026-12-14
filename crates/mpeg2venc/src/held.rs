//! M6.780: an MPEG-2 stream that starts in the middle of a group of pictures (a tuner's recording, a file split by its
//! size) made to start as a title does. The pictures up to its first I picture refer to ones that were cut off; nothing
//! can show them. In their place that I picture is shown, as a converted recording and the preview show it, in as many
//! pictures as it takes to keep the sound at its place; from there on the stream is the recording's own.
//!
//! The I picture moves to the front and P pictures that repeat it follow (ISO/IEC 13818-2 7.6.6: skipped macroblocks),
//! in its own group when that stays short enough for the disc, else in groups before it, each with a copy of it.

use super::opening::{
    FRAME_PICTURE, Headers, TYPE_I, close_first_gop, headers, macroblocks, renumber,
    repeat_picture, set_flags,
};

/// The most pictures held: three seconds at 60 a second.
const MOST_HELD: usize = 180;

/// A picture of a start made anew ([`hold_start`]), with the headers before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldPicture {
    /// Its bytes.
    pub data: Vec<u8>,
    /// Whether it is an I picture that starts a group of pictures.
    pub starts_gop: bool,
}

/// The first group of pictures of an MPEG-2 stream, `gop` (decoding order, each picture with the headers before it and
/// one picture after the group's, if there is one), with `held` pictures more shown before it that repeat its I picture.
/// A group is shown for at most `longest` frames, when the stream's are. The pictures are given in decoding order: `held`
/// more than the group's `count`, whose other pictures are as they were.
///
/// `None` when it cannot be done: the group does not start with a sequence header, a group header and an I picture, it
/// is MPEG-1 or codes fields as pictures, it is an open one that cannot be closed ([`crate::close_start`]), too many
/// pictures are held, or the decoder's buffer is not filled fast enough to take the I picture again so soon.
#[must_use]
pub fn hold_start(
    gop: &[&[u8]],
    count: usize,
    held: usize,
    longest: usize,
) -> Option<Vec<HeldPicture>> {
    if held > MOST_HELD || count == 0 || count > gop.len() || longest == 0 {
        return None;
    }
    let mut pictures: Vec<Vec<u8>> = gop.iter().take(count).map(|unit| unit.to_vec()).collect();
    for (picture, made) in pictures.iter_mut().zip(close_first_gop(gop, false)?) {
        *picture = made;
    }
    let intra_unit = pictures.first()?.clone();
    let intra = headers(&intra_unit)?;
    if intra.kind != TYPE_I || intra.structure != FRAME_PICTURE || intra.temporal_reference != 0 {
        return None;
    }
    let size = macroblocks(
        intra_unit.get(intra.sequence?..)?,
        intra_unit.get(intra.sequence_extension?..)?,
    )?;
    let repeat = |number: usize, flags: (bool, bool)| {
        Some(HeldPicture {
            data: repeat_picture(
                u16::try_from(number).ok()?,
                intra.vbv_delay,
                (flags.0, flags.1, intra.progressive_frame),
                size,
            ),
            starts_gop: false,
        })
    };
    // Each held picture is two fields long, the first of them the one the stream's first picture starts with.
    let plain = (intra.top_field_first, false);
    let own = (intra.top_field_first, intra.repeat_first_field);
    let mut first = intra_unit.clone();
    let mut out = Vec::with_capacity(held.saturating_add(count));
    if held > 0 {
        set_flags(&mut first, &intra, plain)?;
    }
    // (M6.1033: in fields, as a disc counts: four pictures of film with pulldown are shown for ten.)
    let fields = pictures.iter().try_fold(0_usize, |fields, unit| {
        let repeated = headers(unit)?.repeat_first_field;
        fields.checked_add(2)?.checked_add(usize::from(repeated))
    })?;
    let together = held.saturating_mul(2).saturating_add(fields);
    if together <= longest.saturating_mul(2) || held == 0 {
        // In the group itself: the I picture first, its pictures numbered on.
        out.push(HeldPicture {
            data: first,
            starts_gop: true,
        });
        for number in 1..=held {
            out.push(repeat(number, if number == held { own } else { plain })?);
        }
        for mut unit in pictures.into_iter().skip(1) {
            let found = headers(&unit)?;
            let number = found
                .temporal_reference
                .checked_add(u16::try_from(held).ok()?)?;
            renumber(&mut unit, &found, number)?;
            out.push(HeldPicture {
                data: unit,
                starts_gop: false,
            });
        }
        return Some(out);
    }
    // Groups of about the same length.
    let groups = held.div_ceil(longest);
    let lengths = (0..groups).map(|group| {
        let end = |group: usize| held.saturating_mul(group) / groups;
        end(group.saturating_add(1)).saturating_sub(end(group))
    });
    let shortest = lengths.clone().min()?;
    if !fits_the_buffer(&intra_unit, &intra, size.0, shortest)? {
        return None;
    }
    for length in lengths {
        out.push(HeldPicture {
            data: first.clone(),
            starts_gop: true,
        });
        for number in 1..length {
            out.push(repeat(number, plain)?);
        }
    }
    out.extend(
        pictures
            .into_iter()
            .enumerate()
            .map(|(number, data)| HeldPicture {
                data,
                starts_gop: number == 0,
            }),
    );
    Some(out)
}

/// Whether a decoder's buffer has the I picture in `unit`, `columns` macroblocks wide, whole again `frames` frames after
/// it took it. The buffer's size and the fastest rate it is filled at are those the sequence header and its extension
/// ask for (6.3.3 and 6.3.5: vbv_buffer_size in units of 16 x 1024 bits, bit_rate in units of 400 bit/s), the rate no
/// faster than a DVD's video beside its sound for a picture of that size.
fn fits_the_buffer(unit: &[u8], found: &Headers, columns: u32, frames: usize) -> Option<bool> {
    /// Pictures of a DVD are at most this many macroblocks wide, and come at this rate at most (bit/s).
    const DVD: (u32, u64) = (45, 9_000_000);
    let byte =
        |at: Option<usize>, offset: usize| Some(u64::from(*unit.get(at?.checked_add(offset)?)?));
    let header = |offset: usize| byte(found.sequence, offset);
    let extension = |offset: usize| byte(found.sequence_extension, offset);
    let size = (extension(4)? << 10) | ((header(6)? & 0x1F) << 5) | (header(7)? >> 3);
    let rate = ((extension(2)? & 0x1F) << 25)
        | ((extension(3)? >> 1) << 18)
        | (header(4)? << 10)
        | (header(5)? << 2)
        | (header(6)? >> 6);
    let rate = rate.saturating_mul(400);
    let rate = if columns <= DVD.0 {
        rate.min(DVD.1)
    } else {
        rate
    };
    // The shortest a frame is, a 1000th of a second: 41.7 at 23.976 a second, 16.6 at 60.
    let milliseconds = match header(3)? & 0x0F {
        1 | 2 => 41,
        3 => 40,
        4 | 5 => 33,
        6 => 20,
        7 | 8 => 16,
        _ => return None,
    };
    let filled = rate
        .checked_mul(milliseconds)?
        .checked_mul(u64::try_from(frames).ok()?)?
        / 8_000;
    let picture = u64::try_from(unit.len()).ok()?;
    let size = size.checked_mul(2048)?;
    let left = size.checked_sub(picture)?;
    // (A tenth more: the pictures that repeat it, and the packets' headers.)
    Some(left.saturating_add(filled).min(size) >= picture.saturating_add(picture / 10))
}
