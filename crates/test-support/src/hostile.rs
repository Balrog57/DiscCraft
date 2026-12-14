//! Hostile variants of a valid sample (AGENTS.md rule 1, M6.678): what a reader of bytes DiscCraft did not write must
//! survive. Deterministic (a fixed seed), so a failure names the same variant every run.

use std::time::Duration;

use crate::effort::Effort;

/// The most of the processor one read of one variant may take before the test calls it a hang ([`Effort`]).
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
    let mut run = |what: &str, variant: &[u8]| timed(what, variant, &mut read);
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

/// Calls `read` on damaged copies of `data`, a file whose parts begin at `cuts` (chunks, boxes, sectors, packets:
/// [`cuts_every`], [`riff_cuts`], [`box_cuts`]), as a broken transfer, a bad sector or a broken writer leaves them
/// (M6.995): the file ends at a part's edge, or a byte before or a few behind it; a part is missing, there twice,
/// changed places with the next one, or only zeros or ones; a 16-, 32- or 64-bit number at the start of a part is 0, 1
/// or the largest there is; the file goes on with itself, zeros or ones behind its end; and `seeds` copies with 1 to 64
/// bits turned over (the same ones every run). Fails when one read takes longer than [`MOST_PER_VARIANT`].
pub fn for_each_damage(
    data: &[u8],
    cuts: &[usize],
    seeds: usize,
    mut read: impl FnMut(&str, &[u8]),
) {
    let len = data.len();
    let mut run = |what: &str, variant: &[u8]| timed(what, variant, &mut read);
    let mut edges: Vec<usize> = cuts.iter().copied().filter(|&at| at < len).collect();
    edges.push(0);
    edges.push(len);
    edges.sort_unstable();
    edges.dedup();
    let part = |from: usize, to: usize| data.get(from..to).unwrap_or(&[]);
    for &edge in &edges {
        for end in [edge.saturating_sub(1), edge, edge + 1, edge + 7] {
            if end < len {
                run(&format!("cut off at {end}"), part(0, end));
            }
        }
    }
    for pair in edges.windows(2) {
        let &[from, to] = pair else { continue };
        let what = format!("the part {from}..{to}");
        run(
            &format!("{what} missing"),
            &[part(0, from), part(to, len)].concat(),
        );
        run(
            &format!("{what} twice"),
            &[part(0, to), part(from, len)].concat(),
        );
        for fill in [0x00u8, 0xFF] {
            let mut variant = data.to_vec();
            if let Some(slot) = variant.get_mut(from..to) {
                slot.fill(fill);
            }
            run(&format!("{what} filled with {fill:#04x}"), &variant);
        }
        for at in (from..to.min(from + 24)).step_by(2) {
            for (name, bytes) in NUMBERS {
                let mut variant = data.to_vec();
                if let Some(slot) = variant.get_mut(at..at + bytes.len()) {
                    slot.copy_from_slice(bytes);
                    run(&format!("{name} at {at}"), &variant);
                }
            }
        }
    }
    for three in edges.windows(3) {
        let &[from, middle, to] = three else { continue };
        run(
            &format!("the parts {from}..{middle} and {middle}..{to} the other way round"),
            &[
                part(0, from),
                part(middle, to),
                part(from, middle),
                part(to, len),
            ]
            .concat(),
        );
    }
    run("the file twice", &[data, data].concat());
    run("zeros behind the end", &[data, &[0x00; 65_536]].concat());
    run("ones behind the end", &[data, &[0xFF; 65_536]].concat());
    let mut state = 0xD1B5_4A32_D192_ED03u64 ^ len as u64;
    for round in 0..seeds {
        let mut variant = data.to_vec();
        for _ in 0..1u64 << (next(&mut state) % 7) {
            let at = usize::try_from(next(&mut state)).unwrap_or(0) % len.max(1);
            if let Some(byte) = variant.get_mut(at) {
                *byte ^= 1 << (next(&mut state) % 8);
            }
        }
        run(&format!("bits turned over {round}"), &variant);
    }
}

/// The numbers [`for_each_damage`] writes at the start of a part: 0, 1 and the largest, in both orders of their bytes.
const NUMBERS: [(&str, &[u8]); 14] = [
    ("a 16-bit 0", &[0; 2]),
    ("a big-endian 16-bit 1", &[0, 1]),
    ("a little-endian 16-bit 1", &[1, 0]),
    ("the largest 16-bit number", &[0xFF; 2]),
    ("a 32-bit 0", &[0; 4]),
    ("a big-endian 32-bit 1", &[0, 0, 0, 1]),
    ("a little-endian 32-bit 1", &[1, 0, 0, 0]),
    ("the largest 32-bit number", &[0xFF; 4]),
    (
        "the largest big-endian signed 32-bit number",
        &[0x7F, 0xFF, 0xFF, 0xFF],
    ),
    (
        "the largest little-endian signed 32-bit number",
        &[0xFF, 0xFF, 0xFF, 0x7F],
    ),
    ("a 64-bit 0", &[0; 8]),
    ("the largest 64-bit number", &[0xFF; 8]),
    (
        "the largest big-endian signed 64-bit number",
        &[0x7F, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
    ),
    (
        "the largest little-endian signed 64-bit number",
        &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F],
    ),
];

/// The edges of parts of `step` bytes (sectors, packets, or any part of a file without parts of its own) in `len`
/// bytes, at most `most` of them, evenly spread.
#[must_use]
pub fn cuts_every(len: usize, step: usize, most: usize) -> Vec<usize> {
    let parts = len / step.max(1);
    let skip = parts.div_ceil(most.max(1)).max(1);
    (0..=parts)
        .step_by(skip)
        .map(|n| n * step)
        .filter(|&at| at < len)
        .collect()
}

/// The edges of a RIFF or AIFF file's chunks, and those in its lists: each chunk and each chunk's contents.
#[must_use]
pub fn riff_cuts(data: &[u8]) -> Vec<usize> {
    let big = data.starts_with(b"FORM");
    let mut edges = vec![0, 12];
    let mut open = vec![(12usize, data.len())];
    while let Some((mut at, end)) = open.pop() {
        while at + 8 <= end {
            let Some(&[a, b, c, d]) = data.get(at + 4..at + 8) else {
                break;
            };
            let size = if big {
                u32::from_be_bytes([a, b, c, d])
            } else {
                u32::from_le_bytes([a, b, c, d])
            } as usize;
            edges.extend([at, at + 8]);
            let next = at.saturating_add(8 + size + size % 2).min(end);
            if data.get(at..at + 4) == Some(b"LIST") {
                open.push((at + 12, next));
            }
            at = next;
        }
    }
    edges
}

/// The edges of an MP4 or QuickTime file's boxes and their contents, at every depth.
#[must_use]
pub fn box_cuts(data: &[u8]) -> Vec<usize> {
    const HOLDERS: [&[u8; 4]; 11] = [
        b"moov", b"trak", b"mdia", b"minf", b"dinf", b"stbl", b"edts", b"udta", b"moof", b"traf",
        b"mvex",
    ];
    let mut edges = Vec::new();
    let mut open = vec![(0usize, data.len())];
    while let Some((mut at, end)) = open.pop() {
        while at + 8 <= end {
            let Some(&[a, b, c, d]) = data.get(at..at + 4) else {
                break;
            };
            edges.extend([at, at + 8]);
            let size = u32::from_be_bytes([a, b, c, d]) as usize;
            let next = match size {
                0 => end,
                _ => at.saturating_add(size.max(8)).min(end),
            };
            if HOLDERS
                .iter()
                .any(|&kind| data.get(at + 4..at + 8) == Some(kind))
            {
                open.push((at + 8, next));
            }
            at = next;
        }
    }
    edges
}

/// Calls `read` on damaged copies of the text file `text` (M6.995): each line missing, there twice, changed places with
/// the next and cut off in its middle; each number 0, negative, far too large, a fraction or no number; bytes that are
/// no text (a zero, half a UTF-8 character, a carriage return) at the edges of lines; and, for a reader that looks from
/// each place to the end of the line or the file, `run_length` times the same mark that means something in a text file
/// (`<`, `&`, `{`, `[`, a digit, ...) in place of a line. Fails when one read takes longer than [`MOST_PER_VARIANT`].
pub fn for_each_text_damage(text: &str, run_length: usize, mut read: impl FnMut(&str, &[u8])) {
    let mut run = |what: &str, variant: &[u8]| timed(what, variant, &mut read);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let around = |at: usize, middle: &str| -> Vec<u8> {
        let before = lines.get(..at).unwrap_or(&[]).concat();
        let behind = lines.get(at + 1..).unwrap_or(&[]).concat();
        [before.as_str(), middle, behind.as_str()]
            .concat()
            .into_bytes()
    };
    for (at, line) in lines.iter().enumerate() {
        let number = at + 1;
        run(&format!("line {number} missing"), &around(at, ""));
        run(
            &format!("line {number} twice"),
            &around(at, &line.repeat(2)),
        );
        if number < lines.len() {
            let mut swapped = lines.clone();
            swapped.swap(at, at + 1);
            run(
                &format!("lines {number} and {} the other way round", number + 1),
                swapped.concat().as_bytes(),
            );
            run(
                &format!("line {number} without its end"),
                &around(at, line.trim_end_matches(['\r', '\n'])),
            );
        }
        let half: String = line.chars().take(line.chars().count() / 2).collect();
        run(&format!("line {number} cut in half"), &around(at, &half));
        let half_file = [lines.get(..at).unwrap_or(&[]).concat(), half].concat();
        run(
            &format!("the file cut off in line {number}"),
            half_file.as_bytes(),
        );
        for odd in ["\0", "\r", "\u{feff}", "\u{202e}"] {
            run(
                &format!("{odd:?} before line {number}"),
                &around(at, &[odd, line].concat()),
            );
        }
        let mut broken = lines.get(..at).unwrap_or(&[]).concat().into_bytes();
        broken.extend([0xE3, 0x81]);
        broken.extend(lines.get(at..).unwrap_or(&[]).concat().bytes());
        run(&format!("half a character before line {number}"), &broken);
    }
    let bytes = text.as_bytes();
    let mut at = 0usize;
    while let Some(start) = bytes
        .get(at..)
        .and_then(|rest| rest.iter().position(u8::is_ascii_digit))
        .map(|found| at + found)
    {
        let end = bytes
            .get(start..)
            .and_then(|rest| rest.iter().position(|byte| !byte.is_ascii_digit()))
            .map_or(bytes.len(), |found| start + found);
        for number in [
            "",
            "0",
            "-1",
            "4294967295",
            "9223372036854775807",
            "99999999999999999999999",
            "0.00000001",
            "1e308",
            "NaN",
            "\u{ff11}",
        ] {
            let variant = [
                bytes.get(..start).unwrap_or(&[]),
                number.as_bytes(),
                bytes.get(end..).unwrap_or(&[]),
            ]
            .concat();
            run(&format!("{number:?} for the number at {start}"), &variant);
        }
        at = end;
    }
    let places = [lines.len() / 2, lines.len().saturating_sub(1)];
    for (at, mark) in places
        .into_iter()
        .flat_map(|at| MARKS.map(|mark| (at, mark)))
    {
        let long = mark.repeat(run_length / mark.len().max(1));
        let line = lines.get(at).copied().unwrap_or_default();
        for (how, middle) in [
            ("in place of", [long.as_str(), "\n"].concat()),
            ("before", [long.as_str(), line].concat()),
        ] {
            run(
                &format!("a run of {mark:?} {how} line {}", at + 1),
                &around(at, &middle),
            );
        }
    }
}

/// What a text file's readers look for, repeated by [`for_each_text_damage`].
const MARKS: [&str; 22] = [
    "<", "<a", "</", "<!--", "&", "&#", "{", "{\\", "[", "(", "\"", "\\", ",", ":", ";", "=", "0",
    "a", " ", "\n", "-", "\u{3042}",
];

/// Calls `read` and fails when it took longer than [`MOST_PER_VARIANT`].
pub fn timed(what: &str, variant: &[u8], read: &mut impl FnMut(&str, &[u8])) {
    let effort = Effort::start();
    read(what, variant);
    effort.assert_within(MOST_PER_VARIANT, &format!("reading the variant ({what})"));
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
    use super::{box_cuts, cuts_every, for_each_damage, for_each_text_damage, for_each_variant};
    use super::{riff_cuts, timed};
    use crate::Effort;
    use std::collections::HashMap;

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

    #[test]
    fn damage_cuts_repeats_swaps_and_fills_the_parts() {
        let data = b"AAAABBBBBBBBCC";
        let damaged = || {
            let mut variants: HashMap<String, Vec<u8>> = HashMap::new();
            for_each_damage(data, &[4, 12, 99], 20, |what, variant| {
                let _ = variants.insert(what.to_string(), variant.to_vec());
            });
            variants
        };
        let variants = damaged();
        let of = |what: &str| variants.get(what).map(Vec::as_slice);
        assert_eq!(of("cut off at 3"), Some(&b"AAA"[..]));
        assert_eq!(of("cut off at 4"), Some(&b"AAAA"[..]));
        assert_eq!(of("the part 4..12 missing"), Some(&b"AAAACC"[..]));
        assert_eq!(of("the part 12..14 twice"), Some(&b"AAAABBBBBBBBCCCC"[..]));
        assert_eq!(
            of("the part 0..4 filled with 0xff"),
            Some(&b"\xFF\xFF\xFF\xFFBBBBBBBBCC"[..])
        );
        assert_eq!(
            of("the parts 0..4 and 4..12 the other way round"),
            Some(&b"BBBBBBBBAAAACC"[..])
        );
        assert_eq!(
            of("a big-endian 32-bit 1 at 4"),
            Some(&b"AAAA\0\0\0\x01BBBBCC"[..])
        );
        assert_eq!(
            of("the largest 16-bit number at 12"),
            Some(&b"AAAABBBBBBBB\xFF\xFF"[..])
        );
        // No number past the end, and the same damage each run.
        assert_eq!(of("a 64-bit 0 at 12"), None);
        assert_eq!(of("the file twice").map(<[u8]>::len), Some(28));
        assert!((0..20).all(|round| of(&format!("bits turned over {round}")).is_some()));
        assert_eq!(variants, damaged());
    }

    #[test]
    fn cuts_are_the_edges_of_the_parts() {
        assert_eq!(cuts_every(10, 4, 100), [0, 4, 8]);
        assert_eq!(cuts_every(4096, 1, 4), [0, 1024, 2048, 3072]);
        let wave = b"RIFF\x1A\0\0\0WAVEfmt \x02\0\0\0xxdata\x04\0\0\0abcd";
        assert_eq!(riff_cuts(wave), [0, 12, 12, 20, 22, 30]);
        let movie = b"\0\0\0\x18moov\0\0\0\x10trakabcdefgh\0\0\0\x09mdat!";
        assert_eq!(box_cuts(movie), [0, 8, 24, 32, 8, 16, 16, 24]);
        // Sizes that lie end the walk.
        assert!(box_cuts(&[0xFF; 64]).len() < 8);
        assert!(riff_cuts(&[0xFF; 64]).len() < 8);
    }

    #[test]
    fn text_damage_takes_lines_numbers_and_long_runs() {
        let mut variants: HashMap<String, Vec<u8>> = HashMap::new();
        for_each_text_damage("a 12\nb\n", 10, |what, variant| {
            let _ = variants.insert(what.to_string(), variant.to_vec());
        });
        let of = |what: &str| variants.get(what).map(Vec::as_slice);
        assert_eq!(of("line 1 missing"), Some(&b"b\n"[..]));
        assert_eq!(of("line 2 twice"), Some(&b"a 12\nb\nb\n"[..]));
        assert_eq!(
            of("lines 1 and 2 the other way round"),
            Some(&b"b\na 12\n"[..])
        );
        assert_eq!(of("line 1 without its end"), Some(&b"a 12b\n"[..]));
        assert_eq!(of("\"-1\" for the number at 2"), Some(&b"a -1\nb\n"[..]));
        assert_eq!(
            of("a run of \"<a\" in place of line 2"),
            Some(&b"a 12\n<a<a<a<a<a\n"[..])
        );
        assert_eq!(
            of("half a character before line 2"),
            Some(&b"a 12\n\xE3\x81b\n"[..])
        );
    }

    #[test]
    #[should_panic(expected = "reading the variant (slow) took")]
    fn a_read_that_takes_too_long_fails() {
        timed("slow", b"", &mut |_, _| {
            let effort = Effort::start();
            while effort.spent() < super::MOST_PER_VARIANT {
                std::hint::spin_loop();
            }
        });
    }
}
