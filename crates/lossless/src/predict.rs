//! What HuffYUV and UT Video predict a sample from: the one before it, and the line above. A plane's samples are one
//! run from its first line on, so the sample before a line's first is the last of the line before. `line` is how far
//! back the sample above is: a line, or two in a picture of two fields.

/// The middle one of three.
fn median(a: u8, b: u8, c: u8) -> u8 {
    a.max(b).min(a.min(b).max(c))
}

/// Each sample from the one before it, the first from `before`.
pub(crate) fn left(samples: &mut [u8], before: u8) {
    let mut last = before;
    for sample in samples {
        last = sample.wrapping_add(last);
        *sample = last;
    }
}

/// Adds to each sample from `from` on what `predicted` makes of the one before it, the one above it and the one above that
/// before it (0 where there is none). `from` is past the first line.
fn each(samples: &mut [u8], from: usize, line: usize, predicted: impl Fn(u8, u8, u8) -> u8) {
    let mut at = from;
    while line > 0 && at >= line && at < samples.len() {
        let (done, rest) = samples.split_at_mut(at);
        // As many samples as have the one above them in what is done.
        let above = done.get(at - line..).unwrap_or_default();
        let mut before = done.last().copied().unwrap_or(0);
        let mut corner = (at - line)
            .checked_sub(1)
            .and_then(|corner| done.get(corner))
            .copied()
            .unwrap_or(0);
        for (sample, above) in rest.iter_mut().zip(above) {
            before = sample.wrapping_add(predicted(before, *above, corner));
            *sample = before;
            corner = *above;
        }
        at += above.len();
    }
}

/// The samples from `from` on from before + above - above before.
pub(crate) fn gradient(samples: &mut [u8], from: usize, line: usize) {
    each(samples, from, line, |before, above, corner| {
        before.wrapping_add(above).wrapping_sub(corner)
    });
}

/// As [`gradient`], a line's first sample from the one above it alone. (A column of samples: the sum of the differences
/// above.) `from` is where a line starts.
pub(crate) fn gradient_by_line(samples: &mut [u8], from: usize, line: usize) {
    let mut at = from;
    while line > 0 && at >= line && at < samples.len() {
        let (done, rest) = samples.split_at_mut(at);
        let above = done.get(at - line..).unwrap_or_default();
        // The sum of the line's differences so far: what each sample is more than the one above it.
        let mut more = 0_u8;
        for (sample, above) in rest.iter_mut().zip(above) {
            more = more.wrapping_add(*sample);
            *sample = above.wrapping_add(more);
        }
        at += above.len();
    }
}

/// The samples from `from` on from the middle one of before, above, and before + above - above before.
pub(crate) fn middle(samples: &mut [u8], from: usize, line: usize) {
    each(samples, from, line, |before, above, corner| {
        median(
            before,
            above,
            before.wrapping_add(above).wrapping_sub(corner),
        )
    });
}

/// The sample at `at` from the one above it.
pub(crate) fn above(samples: &mut [u8], at: usize, line: usize) {
    let above = at
        .checked_sub(line)
        .and_then(|above| samples.get(above))
        .copied();
    if let Some(sample) = samples.get_mut(at) {
        *sample = sample.wrapping_add(above.unwrap_or(0));
    }
}

#[cfg(test)]
mod tests {
    use super::median;

    #[test]
    fn the_middle_of_three() {
        for (a, b, c, middle) in [(1, 2, 3, 2), (3, 1, 2, 2), (2, 3, 1, 2), (5, 5, 1, 5)] {
            assert_eq!(median(a, b, c), middle);
        }
    }
}
