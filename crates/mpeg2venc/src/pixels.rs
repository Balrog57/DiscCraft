//! The sums and averages over rows of samples that the motion searches and the predictions are made of (M6.920): each
//! works on whole arrays, so that the compiler makes one or two vector instructions of it.

/// `N` samples of `plane` from index `at` on; `None` when it ends before them.
#[inline(always)]
pub(crate) fn run<const N: usize>(plane: &[u8], at: usize) -> Option<&[u8; N]> {
    plane.get(at..)?.first_chunk()
}

/// The sum of absolute differences.
#[inline(always)]
pub(crate) fn sad<const N: usize>(a: &[u8; N], b: &[u8; N]) -> u32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| u32::from(a.abs_diff(*b)))
        .sum()
}

/// Each pair's average, rounded up (13818-2 7.6.4).
#[inline(always)]
pub(crate) fn average<const N: usize>(a: &[u8; N], b: &[u8; N]) -> [u8; N] {
    let mut out = [0u8; N];
    for ((slot, a), b) in out.iter_mut().zip(a).zip(b) {
        // At most 255.
        *slot = ((u16::from(*a) + u16::from(*b) + 1) >> 1) as u8;
    }
    out
}

/// The average of each four samples beside and below one another, a half rounded up (13818-2 7.6.4).
#[inline(always)]
pub(crate) fn average_of_four<const N: usize>(
    (a, b): (&[u8; N], &[u8; N]),
    (c, d): (&[u8; N], &[u8; N]),
) -> [u8; N] {
    let mut out = [0u8; N];
    for ((slot, (a, b)), (c, d)) in out.iter_mut().zip(a.iter().zip(b)).zip(c.iter().zip(d)) {
        // At most 255.
        *slot = ((u16::from(*a) + u16::from(*b) + u16::from(*c) + u16::from(*d) + 2) >> 2) as u8;
    }
    out
}

/// The `N` samples at index `at` of a plane `width` wide, between whole samples when `half_x` (averaged with the
/// samples to the right) and `half_y` (with the row below); `None` when the plane ends before what that reads.
#[inline(always)]
pub(crate) fn half_run<const N: usize>(
    plane: &[u8],
    width: usize,
    at: usize,
    (half_x, half_y): (bool, bool),
) -> Option<[u8; N]> {
    let here = run::<N>(plane, at)?;
    Some(match (half_x, half_y) {
        (false, false) => *here,
        (true, false) => average(here, run(plane, at + 1)?),
        (false, true) => average(here, run(plane, at + width)?),
        (true, true) => average_of_four(
            (here, run(plane, at + 1)?),
            (run(plane, at + width)?, run(plane, at + width + 1)?),
        ),
    })
}
