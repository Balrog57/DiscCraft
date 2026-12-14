//! M6.1074: samples that are somewhere in a file ([`crate::flv`]) shown as an MP4 file: the tables of one are made and put
//! in front of it, and the file itself is their `mdat`, so that nothing is copied and all that is known about MP4 files
//! holds. The boxes are those of ISO/IEC 14496-12, the sample entries of 14496-14 and 14496-1 (`esds`) and of 14496-15
//! (`avcC`).
//!
//! An FLV has its times in whole milliseconds. Those of pictures are put back in step with the frame rate they were
//! rounded from, when all of them are within a millisecond of it.

use std::io;
use std::sync::Arc;

use filmcraft_media::reader::{ByteReader, SharedReader};

use crate::flv::Sound;

/// The clock of the whole file.
const CLOCK: u32 = 90_000;
/// Sound that is said to be this much later than where the frames before end (milliseconds) is put there.
const MOST_OFF: i64 = 100;
/// The most samples a coder of sound puts in front of it: 1105 of MP3 (AAC's 1024 are fewer).
const CODERS_LEAD: i64 = 1105;
/// The frame rates times in milliseconds are taken for.
const RATES: [(u32, u32); 18] = [
    (10, 1),
    (12, 1),
    (15_000, 1001),
    (15, 1),
    (20, 1),
    (24_000, 1001),
    (24, 1),
    (25, 1),
    (30_000, 1001),
    (30, 1),
    (48, 1),
    (50, 1),
    (60_000, 1001),
    (60, 1),
    (100, 1),
    (120_000, 1001),
    (120, 1),
    (240, 1),
];
/// The matrix of a picture shown as it is.
const AS_IT_IS: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];

/// A frame of a stream: where it is in the file, when it is decoded and shown (milliseconds), and whether it can be
/// decoded alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sample {
    pub(crate) place: u64,
    pub(crate) size: u32,
    pub(crate) decoded: i64,
    pub(crate) shown: i64,
    pub(crate) is_key: bool,
}

/// A stream.
pub(crate) struct Track {
    /// The size of its pictures; `None` for sound.
    size: Option<(u32, u32)>,
    /// Its ticks a second.
    clock: u32,
    /// When it is first shown or heard (milliseconds).
    starts: i64,
    /// How much of its sound there is before that, which is not heard (ticks).
    hidden: i64,
    samples: Vec<Sample>,
    /// For each sample, how long it is until the next one is decoded, and how much later than decoded it is shown (ticks).
    times: Vec<(u32, i32)>,
    /// The sample entry: what describes its coding.
    entry: Vec<u8>,
}

/// The frame rate that the times `times` (milliseconds, from 0 on) were rounded from, and the number of the frame each is
/// of: the slowest rate that has a frame within a millisecond of each, and of two as near as 24 and 23.976 the nearer.
fn rate_of(times: &[i64]) -> Option<((u32, u32), Vec<i64>)> {
    let fits = |(frames, seconds): (u32, u32)| {
        let step = f64::from(seconds) * 1000.0 / f64::from(frames);
        let mut off = 0.0;
        let numbers = times.iter().map(|time| {
            let time = *time as f64;
            let number = (time / step).round();
            let own = (time - number * step).abs();
            off += own;
            (own <= 1.01).then_some(number as i64)
        });
        let numbers: Vec<i64> = numbers.collect::<Option<_>>()?;
        Some((off, numbers))
    };
    let nominal = |(frames, seconds): (u32, u32)| frames.div_ceil(seconds);
    let mut best: Option<((u32, u32), f64, Vec<i64>)> = None;
    for rate in RATES {
        let is_settled =
            |(known, ..): &((u32, u32), f64, Vec<i64>)| nominal(*known) < nominal(rate);
        if best.as_ref().is_some_and(is_settled) {
            break;
        }
        if let Some((off, numbers)) = fits(rate)
            && best.as_ref().is_none_or(|(_, least, _)| off < *least)
        {
            best = Some((rate, off, numbers));
        }
    }
    best.map(|(rate, _, numbers)| (rate, numbers))
}

impl Track {
    /// The pictures `samples` of H.264 with the decoder's configuration `avcc`.
    pub(crate) fn of_video(samples: Vec<Sample>, avcc: &[u8], size: (u32, u32)) -> Option<Self> {
        // (Counted from the first picture decoded; each is decoded, then shown.)
        let start = samples.first()?.decoded;
        let decoded = samples.iter().map(|sample| sample.decoded);
        let shown = samples.iter().map(|sample| sample.shown);
        let starts = shown.clone().min()?;
        let times = decoded.chain(shown);
        let times: Vec<i64> = times.map(|time| time.saturating_sub(start)).collect();
        let (clock, step, numbers) = match rate_of(&times) {
            Some(((frames, seconds), numbers)) => (frames, i64::from(seconds), numbers),
            None => (1000, 1, times),
        };
        let (decoded, shown) = numbers.split_at_checked(samples.len())?;
        let mut length = step;
        let mut next = decoded.iter().skip(1);
        let mut times = Vec::with_capacity(samples.len());
        for (time, shown) in decoded.iter().zip(shown) {
            // (The last one is as long as the one before it.)
            if let Some(next) = next.next() {
                length = next.saturating_sub(*time).max(0).saturating_mul(step);
            }
            let later = shown.saturating_sub(*time).saturating_mul(step);
            times.push((u32::try_from(length).ok()?, i32::try_from(later).ok()?));
        }
        Some(Self {
            size: Some(size),
            clock,
            starts,
            hidden: 0,
            samples,
            times,
            entry: avc1(avcc, size)?,
        })
    }

    /// The frames `samples` of `sound`, each of so many samples, of which there are so many a second in so many channels.
    pub(crate) fn of_sound(
        samples: Vec<Sample>,
        (length, rate, channels): (u32, u32, u8),
        sound: &Sound,
    ) -> Option<Self> {
        let starts = samples.first()?.decoded;
        let in_samples = |time: i64| time.saturating_mul(i64::from(rate)) / 1000;
        let mut at = 0_i64;
        let mut next = samples.iter().skip(1);
        let mut times = Vec::with_capacity(samples.len());
        for _ in &samples {
            at = at.saturating_add(i64::from(length));
            let stated = next
                .next()
                .map_or(at, |next| in_samples(next.decoded.saturating_sub(starts)));
            let late = stated.saturating_sub(at);
            let gap = if late > in_samples(MOST_OFF) { late } else { 0 };
            at = at.saturating_add(gap);
            let own = i64::from(length).saturating_add(gap);
            times.push((u32::try_from(own).ok()?, 0));
        }
        Some(Self {
            size: None,
            clock: Some(rate).filter(|rate| *rate > 0)?,
            starts,
            hidden: 0,
            samples,
            times,
            entry: mp4a(sound, rate, channels)?,
        })
    }

    /// Sound beside pictures that start at `picture` (milliseconds): when it is ahead of them by no more than its coder
    /// puts in front of it, that is not heard, as in an MP4 file, which says so (an FLV cannot). The pictures would start a
    /// frame late for it otherwise.
    pub(crate) fn beside(&mut self, picture: i64) {
        let clock = i64::from(self.clock.max(1));
        let ahead = picture.saturating_sub(self.starts);
        // (And a millisecond for the rounding of the times.)
        if (1..=CODERS_LEAD * 1000 / clock + 1).contains(&ahead) {
            self.hidden = ahead.saturating_mul(clock) / 1000;
            self.starts = picture;
        }
    }

    /// When it is first shown or heard (milliseconds).
    pub(crate) fn starts(&self) -> i64 {
        self.starts
    }

    /// How long its samples are together (in its ticks).
    fn length(&self) -> u64 {
        let lengths = self.times.iter().map(|(length, _)| u64::from(*length));
        lengths.sum()
    }

    /// When it starts and ends in a file that starts at `start` (milliseconds), as that counts.
    fn span(&self, start: i64) -> (u64, u64) {
        let late = u64::try_from(self.starts.saturating_sub(start)).unwrap_or(0);
        let late = late.saturating_mul(u64::from(CLOCK)) / 1000;
        let heard = self.length().saturating_sub(self.hidden.unsigned_abs());
        let shown = u128::from(heard) * u128::from(CLOCK) / u128::from(self.clock.max(1));
        let shown = u64::try_from(shown).unwrap_or(u64::MAX);
        (late, late.saturating_add(shown))
    }

    /// Its `trak` with the number `number`, in a file that starts at `start` (milliseconds) and has the samples `ahead`
    /// bytes further on than they are.
    fn boxes(&self, number: u32, start: i64, ahead: u64) -> Vec<u8> {
        let (late, end) = self.span(start);
        // How long after its first tick the first picture is shown: it waits for those decoded before they are shown.
        let mut at = 0_i64;
        let shown = self.times.iter().map(|(length, later)| {
            let shown = at.saturating_add(i64::from(*later));
            at = at.saturating_add(i64::from(*length));
            shown
        });
        let waits = shown.min().unwrap_or(0).max(self.hidden);
        let edit = |length: u64, from: i64| {
            let rate = [0, 1, 0, 0];
            [&length.to_be_bytes()[..], &from.to_be_bytes(), &rate].concat()
        };
        let mut edits = vec![edit(end.saturating_sub(late), waits)];
        if late > 0 {
            edits.insert(0, edit(late, -1));
        }
        let elst = table(b"elst", 1, edits.len(), &edits.concat());
        let (width, height) = self.size.unwrap_or_default();
        let loudness: [u8; 4] = [u8::from(self.size.is_none()), 0, 0, 0];
        let tkhd = boxed(
            b"tkhd",
            &[
                // Shown, and part of the film; made at no time.
                &[1, 0, 0, 7],
                &[0; 16],
                &words([number, 0]),
                &end.to_be_bytes(),
                &[0; 12],
                &loudness,
                &words(AS_IT_IS),
                &words([width << 16, height << 16]),
            ],
        );
        let mdhd = boxed(
            b"mdhd",
            &[
                &[1, 0, 0, 0],
                &[0; 16],
                &self.clock.to_be_bytes(),
                &self.length().to_be_bytes(),
                // (Its language is not said.)
                &[0x55, 0xC4, 0, 0],
            ],
        );
        let (kind, about) = match self.size {
            Some(_) => (b"vide", boxed(b"vmhd", &[&[0, 0, 0, 1], &[0; 8]])),
            None => (b"soun", boxed(b"smhd", &[&[0; 8]])),
        };
        let hdlr = boxed(b"hdlr", &[&[0; 8], kind, &[0; 13]]);
        let here = boxed(b"url ", &[&[0, 0, 0, 1]]);
        let dinf = boxed(b"dinf", &[&table(b"dref", 0, 1, &here)]);
        let minf = boxed(b"minf", &[&about, &dinf, &self.tables(ahead)]);
        let mdia = boxed(b"mdia", &[&mdhd, &hdlr, &minf]);
        boxed(b"trak", &[&tkhd, &boxed(b"edts", &[&elst]), &mdia])
    }

    /// Its `stbl`: each sample is a chunk of its own.
    fn tables(&self, ahead: u64) -> Vec<u8> {
        let count = self.samples.len();
        let lengths = counted(self.times.iter().map(|(length, _)| *length));
        let stts = words(lengths.iter().flat_map(|(count, length)| [*count, *length]));
        let later = counted(self.times.iter().map(|(_, later)| *later));
        let ctts = words(
            later
                .iter()
                .flat_map(|(count, later)| [*count, later.cast_unsigned()]),
        );
        let sizes = words(self.samples.iter().map(|sample| sample.size));
        let places = self.samples.iter();
        let places: Vec<u8> = places
            .flat_map(|sample| sample.place.saturating_add(ahead).to_be_bytes())
            .collect();
        let keys: Vec<u32> = (1..)
            .zip(&self.samples)
            .filter_map(|(number, sample)| sample.is_key.then_some(number))
            .collect();
        let mut tables = vec![
            table(b"stsd", 0, 1, &self.entry),
            table(b"stts", 0, lengths.len(), &stts),
            table(b"stsc", 0, 1, &words([1, 1, 1])),
            table(b"co64", 0, count, &places),
            // (No size that all have, then their count.)
            boxed(
                b"stsz",
                &[
                    &[0; 8],
                    &u32::try_from(count).unwrap_or(0).to_be_bytes(),
                    &sizes,
                ],
            ),
        ];
        if later.iter().any(|(_, later)| *later != 0) {
            tables.push(table(b"ctts", 1, later.len(), &ctts));
        }
        if keys.len() < count {
            tables.push(table(b"stss", 0, keys.len(), &words(keys)));
        }
        boxed(b"stbl", &[&tables.concat()])
    }
}

/// A box of `parts`.
fn boxed(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let length: usize = parts.iter().map(|part| part.len()).sum();
    let size = u32::try_from(length.saturating_add(8)).unwrap_or(u32::MAX);
    let mut bytes = Vec::with_capacity(length.saturating_add(8));
    bytes.extend_from_slice(&size.to_be_bytes());
    bytes.extend_from_slice(name);
    for part in parts {
        bytes.extend_from_slice(part);
    }
    bytes
}

/// A box of a table: a version, and how many entries there are in front of them.
fn table(name: &[u8; 4], version: u8, count: usize, entries: &[u8]) -> Vec<u8> {
    let count = u32::try_from(count).unwrap_or(u32::MAX).to_be_bytes();
    boxed(name, &[&[version, 0, 0, 0], &count, entries])
}

/// The bytes of 32-bit numbers one behind the other.
fn words(values: impl IntoIterator<Item = u32>) -> Vec<u8> {
    values.into_iter().flat_map(u32::to_be_bytes).collect()
}

/// Runs of `values` that are alike: how many, and the value.
fn counted<T: PartialEq>(values: impl Iterator<Item = T>) -> Vec<(u32, T)> {
    let mut runs: Vec<(u32, T)> = Vec::new();
    for value in values {
        match runs.last_mut() {
            Some((count, last)) if *last == value => *count = count.saturating_add(1),
            _ => runs.push((1, value)),
        }
    }
    runs
}

/// The sample entry of H.264.
fn avc1(avcc: &[u8], (width, height): (u32, u32)) -> Option<Vec<u8>> {
    let [width, height] = [u16::try_from(width).ok()?, u16::try_from(height).ok()?];
    Some(boxed(
        b"avc1",
        &[
            // Reserved, which data (the first), and reserved again.
            &[0, 0, 0, 0, 0, 0, 0, 1],
            &[0; 16],
            &width.to_be_bytes(),
            &height.to_be_bytes(),
            // 72 dpi both ways, reserved, one frame a sample, no name, 24 bits, and no colour table.
            &words([0x0048_0000, 0x0048_0000, 0]),
            &[0, 1],
            &[0; 32],
            &[0, 24, 0xFF, 0xFF],
            &boxed(b"avcC", &[avcc]),
        ],
    ))
}

/// The sample entry of AAC or MP3: an `esds` with the descriptors of 14496-1 7.2.6.
fn mp4a(sound: &Sound, rate: u32, channels: u8) -> Option<Vec<u8>> {
    let descriptor = |tag: u8, body: &[u8]| -> Option<Vec<u8>> {
        // (The length in four groups of seven bits.)
        let length = u32::try_from(body.len())
            .ok()
            .filter(|length| *length < 1 << 28)?;
        let group = |by: u32| (length >> by & 0x7F) as u8;
        let length = [
            0x80 | group(21),
            0x80 | group(14),
            0x80 | group(7),
            group(0),
        ];
        Some([&[tag][..], &length, body].concat())
    };
    let (kind, specific) = match sound {
        Sound::Aac(config) => (0x40, descriptor(5, config)?),
        // MPEG-1's, or of MPEG-2's lower rates.
        Sound::Mp3 if rate >= 32_000 => (0x6B, Vec::new()),
        Sound::Mp3 => (0x69, Vec::new()),
    };
    // What it is, that it is sound, and no buffer size or bit rates.
    let config = [&[kind, 0x15][..], &[0; 11], &specific].concat();
    let parts = [descriptor(4, &config)?, descriptor(6, &[2])?].concat();
    let es = descriptor(3, &[&[0, 1, 0][..], &parts].concat())?;
    Some(boxed(
        b"mp4a",
        &[
            &[0, 0, 0, 0, 0, 0, 0, 1],
            &[0; 8],
            // Channels of 16 bits, reserved, and the rate (0 when it does not fit).
            &[0, channels, 0, 16, 0, 0, 0, 0],
            &u16::try_from(rate).unwrap_or(0).to_be_bytes(),
            &[0, 0],
            &boxed(b"esds", &[&[0; 4], &es]),
        ],
    ))
}

/// `reader`, in which the samples of `tracks` are, as an MP4 file.
pub(crate) fn file(tracks: &[Track], reader: &SharedReader) -> SharedReader {
    /// The bytes of the header of an `mdat` with a 64-bit size.
    const MDAT: usize = 16;
    let start = tracks.iter().map(|track| track.starts).min().unwrap_or(0);
    let ftyp = boxed(b"ftyp", &[b"isom", &[0, 0, 2, 0], b"isomiso2avc1mp41"]);
    let moov = |ahead: usize| {
        let tracks_boxes: Vec<u8> = (1..)
            .zip(tracks)
            .flat_map(|(number, track)| track.boxes(number, start, ahead as u64))
            .collect();
        let end = tracks.iter().map(|track| track.span(start).1).max();
        let next = u32::try_from(tracks.len()).unwrap_or(0).saturating_add(1);
        let mvhd = boxed(
            b"mvhd",
            &[
                &[1, 0, 0, 0],
                &[0; 16],
                &CLOCK.to_be_bytes(),
                &end.unwrap_or(0).to_be_bytes(),
                // At its own speed and loudness.
                &[0, 1, 0, 0, 1, 0],
                &[0; 10],
                &words(AS_IT_IS),
                &[0; 24],
                &next.to_be_bytes(),
            ],
        );
        boxed(b"moov", &[&mvhd, &tracks_boxes])
    };
    // (The tables are as long wherever the samples are.)
    let ahead = ftyp
        .len()
        .saturating_add(moov(0).len())
        .saturating_add(MDAT);
    let size = reader.len().saturating_add(MDAT as u64);
    let mdat = [&[0, 0, 0, 1][..], b"mdat", &size.to_be_bytes()].concat();
    Arc::new(Behind {
        front: [ftyp, moov(ahead), mdat].concat(),
        reader: reader.clone(),
    })
}

/// A file with other bytes in front.
struct Behind {
    front: Vec<u8>,
    reader: SharedReader,
}

impl ByteReader for Behind {
    fn len(&self) -> u64 {
        self.reader.len().saturating_add(self.front.len() as u64)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        if let Some(behind) = offset.checked_sub(self.front.len() as u64) {
            return self.reader.read_at(behind, buf);
        }
        let from = usize::try_from(offset).unwrap_or(usize::MAX);
        let held = self.front.get(from..).unwrap_or_default();
        let (first, rest) = buf.split_at_mut(held.len().min(buf.len()));
        first.copy_from_slice(held.get(..first.len()).unwrap_or_default());
        if rest.is_empty() {
            return Ok(());
        }
        self.reader.read_at(0, rest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// M6.1074: times in whole milliseconds are those of the frame rate they were rounded from, however they were rounded.
    #[test]
    fn rounded_times_are_put_back_on_their_frame_rate() {
        for rate in RATES {
            let step = f64::from(rate.1) * 1000.0 / f64::from(rate.0);
            for up in [0.0, 0.5, 0.999] {
                let times = (0..6000).map(|number| (f64::from(number) * step + up).floor() as i64);
                let times: Vec<i64> = times.collect();
                let (found, numbers) = rate_of(&times).unwrap();
                assert_eq!(found, rate, "rounded by {up}");
                assert!(
                    numbers
                        .iter()
                        .zip(0_i64..)
                        .all(|(found, own)| *found == own)
                );
            }
        }
        // A frame that was left out is still left out, and times of no rate stay as they are.
        assert_eq!(
            rate_of(&[0, 40, 120, 160]),
            Some(((25, 1), vec![0, 1, 3, 4]))
        );
        assert_eq!(rate_of(&[0, 13, 41, 47]), None);
    }
}
