//! Hostile variants of a valid sample (AGENTS.md rule 1, M6.678): what a reader of bytes DiscCraft did not write must
//! survive. Deterministic (a fixed seed), so a failure names the same variant every run.

use std::time::{Duration, Instant};

/// The longest one read of one variant may take before the test calls it a hang.
pub const MOST_PER_VARIANT: Duration = Duration::from_secs(2);

/// Calls `read` on hostile variants of `data`: its prefixes, each byte set to 0x00 and 0xFF and its top bit flipped,
/// big-endian and little-endian 32-bit words set to huge, negative-looking and small values at each place, and
/// `random` seeded corruptions of 1 to 8 bytes each. Long samples are walked with a stride, so a call stays a few
/// thousand variants whatever the size. Fails (panics: a test helper) when one read takes longer than
/// [`MOST_PER_VARIANT`], and gives the variant's description to `read` for its own messages.
pub fn for_each_variant(data: &[u8], random: usize, read: impl FnMut(&str, &[u8])) {
    for_each_variant_at(data, 1500, random, read);
}

/// [`for_each_variant`] at about `places` places of `data` (each kind of change), for a reader slow enough that the
/// usual 1,500 would take long (one that reads a file written for each variant).
pub fn for_each_variant_at(
    data: &[u8],
    places: usize,
    random: usize,
    mut read: impl FnMut(&str, &[u8]),
) {
    let len = data.len();
    let stride = (len / places.max(1)).max(1);
    let mut run = |what: &str, variant: &[u8]| {
        let start = Instant::now();
        read(what, variant);
        let took = start.elapsed();
        assert!(
            took < MOST_PER_VARIANT,
            "reading the variant ({what}) took {took:?}"
        );
    };
    for end in (0..len).step_by(stride) {
        run(
            &format!("the first {end} bytes"),
            data.get(..end).unwrap_or(&[]),
        );
    }
    for at in (0..len).step_by(stride) {
        for value in [0x00u8, 0xFF] {
            let mut variant = data.to_vec();
            if let Some(byte) = variant.get_mut(at) {
                *byte = value;
            }
            run(&format!("byte {at} set to {value:#04x}"), &variant);
        }
        let mut variant = data.to_vec();
        if let Some(byte) = variant.get_mut(at) {
            *byte ^= 0x80;
        }
        run(&format!("byte {at} with its top bit flipped"), &variant);
    }
    let words: [u32; 5] = [
        0xFFFF_FFFF,
        0x7FFF_FFFF,
        0x8000_0000,
        0x0001_0000,
        0x0000_0001,
    ];
    for at in (0..len.saturating_sub(3)).step_by(stride) {
        for word in words {
            for (order, bytes) in [("big", word.to_be_bytes()), ("little", word.to_le_bytes())] {
                let mut variant = data.to_vec();
                if let Some(slot) = variant.get_mut(at..at + 4) {
                    slot.copy_from_slice(&bytes);
                }
                run(&format!("{order}-endian {word:#010x} at {at}"), &variant);
            }
        }
    }
    let mut state = 0x9E37_79B9_7F4A_7C15u64 ^ len as u64;
    for round in 0..random {
        let mut variant = data.to_vec();
        let changes = 1 + next(&mut state) % 8;
        for _ in 0..changes {
            let at = usize::try_from(next(&mut state)).unwrap_or(0) % len.max(1);
            if let Some(byte) = variant.get_mut(at) {
                *byte = next(&mut state).to_le_bytes()[0];
            }
        }
        run(&format!("random corruption {round}"), &variant);
    }
}

/// xorshift64: the seeded corruptions' numbers.
fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[cfg(test)]
mod tests {
    use super::for_each_variant;

    #[test]
    fn variants_cover_prefixes_bytes_words_and_random_changes() {
        let data: Vec<u8> = (0..64u8).collect();
        let mut seen = 0usize;
        let mut prefixes = 0usize;
        let mut differs = 0usize;
        for_each_variant(&data, 50, |what, variant| {
            seen += 1;
            if what.starts_with("the first") {
                prefixes += 1;
                assert!(variant.len() < data.len());
            } else {
                assert_eq!(variant.len(), data.len());
                differs += usize::from(variant != data.as_slice());
            }
        });
        assert_eq!(prefixes, 64);
        // 64 prefixes, 3 x 64 bytes, 5 words x 2 orders x 61 places, 50 random.
        assert_eq!(seen, 64 + 192 + 610 + 50);
        assert!(differs > 800);
    }
}
