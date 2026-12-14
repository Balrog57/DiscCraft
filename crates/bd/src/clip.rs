use std::convert::TryInto;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Arc;

use disccraft_bdmv::clpi::{self, ClipInfo};
use disccraft_bdmv::mpls::{PlayItem, StnTable};
use disccraft_bdmv::{Stream, StreamCoding};
use disccraft_dvd::{PgSegment, SubtitleTrack, TitleAudio, TitleStreams};
use disccraft_m2tsmux::{
    AUDIO_PID, EsInput, EsUnit, M2tsLayout, MuxConfig, PCR_PID, PG_PID, PMT_PID, StreamKind,
    VIDEO_PID,
};
use disccraft_project::DiscSettings;
use disccraft_psmux::es::{Ac3Frame, Ac3Stream, LpcmStream, PictureType, VideoStream};
use disccraft_psmux::mux::VideoBytes;

use crate::hd::HdTitle;
use crate::{BdError, frame_rate, invalid, io_error, video_format, write_bytes};

/// A clip written to `STREAM` and `CLIPINF`.
#[derive(Clone)]
pub(crate) struct BuiltClip {
    /// Play item referencing this clip.
    pub(crate) play_item: PlayItem,
    /// Absolute chapter marks in 45 kHz units.
    pub(crate) marks: Vec<u32>,
    /// Size in bytes of the M2TS and CLPI files.
    pub(crate) bytes: u64,
    /// Clip duration in 90 kHz units.
    pub(crate) duration_90k: u64,
    /// Where decoding can start: the video's random access points (GOP starts), in 45 kHz units, in order.
    pub(crate) entry_points: Vec<u32>,
}

/// Where the units of a stream come from as the clip is written.
type Reader = Box<dyn disccraft_m2tsmux::UnitData + Send + Sync>;

/// A title clip with its elementary streams ready to multiplex (nothing written yet).
pub(crate) struct PreparedClip {
    number: u16,
    inputs: Vec<EsInput>,
    /// The units of the video and of each audio track, in the order of `inputs`, read from their files as the clip is
    /// written (their inputs hold only times).
    readers: Vec<Reader>,
    /// Audio and PG streams (the video stream is separate).
    streams: Vec<Stream>,
    video_stream: Stream,
    presentation_start: u32,
    presentation_end: u32,
    marks: Vec<u32>,
}

/// M6.1052: the stream of a clip that is not in the disc folder that was built: it is written where a disc image has it
/// ([`crate::build_bdmv_for_image`]). All that the disc says of it is in the folder.
pub struct ClipForImage {
    path: String,
    bytes: u64,
    inputs: Vec<EsInput>,
    readers: Vec<Reader>,
    layout: M2tsLayout,
}

impl ClipForImage {
    /// Its path on the disc (`BDMV/STREAM/00001.m2ts`).
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// How many bytes it has.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Writes it.
    ///
    /// # Errors
    ///
    /// When its streams cannot be read any more, or are not the ones it was planned with, it cannot be written, or the
    /// build is stopped.
    pub fn write(&self, out: &mut dyn Write) -> Result<(), BdError> {
        let layout = muxed(disccraft_m2tsmux::mux_m2ts_stoppable(
            &self.inputs,
            &units_of(&self.readers),
            &MuxConfig::default(),
            disccraft_transcode::stop_requested,
            out,
        ))?;
        if layout == self.layout {
            Ok(())
        } else {
            let what = "its video or its sound changed while the disc was made";
            Err(BdError::Mux(format!("{}: {what}", self.path)))
        }
    }
}

impl PreparedClip {
    /// How many bytes its streams have together, about.
    fn stream_bytes(&self) -> u64 {
        let read = self.inputs.iter().zip(&self.readers);
        read.map(|(input, reader)| {
            let units = 0..input.units.len();
            units.map(|unit| reader.len(unit) as u64).sum::<u64>()
        })
        .sum()
    }

    /// The clip as a playlist would see it before it is written (play item, marks, duration; no bytes yet).
    pub(crate) fn planned(&self) -> Result<BuiltClip, BdError> {
        Ok(BuiltClip {
            play_item: build_play_item(
                self.number,
                self.presentation_start,
                self.presentation_end,
                &self.video_stream,
                &self.streams,
            )?,
            marks: self.marks.clone(),
            bytes: 0,
            duration_90k: duration_90k(self.presentation_start, self.presentation_end)?,
            entry_points: self.entry_points(),
        })
    }

    /// The video's random access points in 45 kHz units, in order.
    fn entry_points(&self) -> Vec<u32> {
        let entries = self.entries().into_iter();
        entries.map(|(_, point)| point).collect()
    }

    /// The groups of pictures of the video ([`entries`]).
    fn entries(&self) -> Vec<(u32, u32)> {
        let video = self.inputs.iter().find(|input| {
            matches!(
                input.kind,
                disccraft_m2tsmux::StreamKind::Mpeg2Video
                    | disccraft_m2tsmux::StreamKind::H264Video
            )
        });
        video.map_or_else(Vec::new, |input| {
            entries(
                input
                    .units
                    .iter()
                    .map(|unit| (unit.pts, unit.random_access)),
            )
        })
    }
}

/// The groups of pictures of a video (`units`, in the order they are decoded: when each is shown, 90 kHz, and whether
/// decoding can start there), in order: when the first of its pictures is shown, and when the one it starts with is, an I
/// or IDR picture (45 kHz). An open group shows some before that one, which are decoded with the group before.
fn entries(units: impl Iterator<Item = (u64, bool)>) -> Vec<(u32, u32)> {
    let mut entries: Vec<(u32, u32)> = Vec::new();
    for (shown, starts) in units {
        let Ok(shown) = u32::try_from(shown / 2) else {
            continue;
        };
        if starts {
            entries.push((shown, shown));
        } else if let Some((first, _)) = entries.last_mut() {
            *first = shown.min(*first);
        }
    }
    entries.sort_unstable_by_key(|(_, point)| *point);
    entries
}

/// Write one M2TS clip and its CLPI file (with `hd`, the title's HD video in place of its SD video). The title's sound
/// is taken from it. With `later`, the M2TS of a clip of so many bytes is put there and not written ([`ClipForImage`]).
pub(crate) fn write_clip(
    title: &mut TitleStreams,
    hd: Option<&HdTitle>,
    number: u16,
    settings: &DiscSettings,
    (stream_dir, clipinf_dir, later): (&Path, &Path, Option<&mut (u64, Vec<ClipForImage>)>),
) -> Result<BuiltClip, BdError> {
    let prepared = prepare_clip(title, hd, number, settings)?;
    let bytes = prepared.stream_bytes();
    let later = later.and_then(|(least, later)| (bytes >= *least).then_some(later));
    write_prepared(prepared, (stream_dir, clipinf_dir), later)
}

/// Assembles a title's streams and timing without writing anything. The title's sound is taken from it.
pub(crate) fn prepare_clip(
    title: &mut TitleStreams,
    hd: Option<&HdTitle>,
    number: u16,
    settings: &DiscSettings,
) -> Result<PreparedClip, BdError> {
    let (presentation_start, presentation_end) = match hd {
        Some(hd) => hd_presentation_times(title, hd)?,
        None => presentation_times(title)?,
    };
    let (mut inputs, streams, sound) = build_inputs(
        title,
        hd,
        number,
        settings.bd_reject_audio_tail,
        u64::from(presentation_end) * 2,
    )?;
    let video_stream = Stream {
        pid: VIDEO_PID,
        coding: match hd {
            Some(hd) => match crate::hd::coding_of(hd.video, hd.codec) {
                Some(coding) => coding,
                // An SD disc's H.264 (M10.41): 480i or 576i, 4:3 or 16:9 as the title is.
                None if hd.codec == disccraft_transcode::hd::HdCodec::H264 => {
                    StreamCoding::H264Video {
                        video_format: video_format(settings.standard),
                        frame_rate: frame_rate(settings.standard),
                        aspect: if title.wide { 3 } else { 2 },
                    }
                }
                None => return Err(invalid("an HD title on an SD disc")),
            },
            None => video_coding(settings, title.wide),
        },
    };
    let rate = match video_stream.coding {
        StreamCoding::Mpeg2Video { frame_rate, .. }
        | StreamCoding::H264Video { frame_rate, .. } => frame_rate,
        _ => frame_rate(settings.standard),
    };
    time_subtitles(&mut inputs, rate, u64::from(presentation_start) * 2);
    let marks = chapter_marks(presentation_start, &title.chapter_starts)?;
    let mut readers: Vec<Reader> = vec![match hd {
        Some(hd) => Box::new(hd.reader()?),
        None => Box::new(picture_reader(title)?),
    }];
    readers.extend(sound);
    let mut prepared = PreparedClip {
        number,
        inputs,
        readers,
        streams,
        video_stream,
        presentation_start,
        presentation_end,
        marks,
    };
    prepared.marks = on_entry_points(&prepared.marks, &prepared.entries());
    prepared.start_at_600()?;
    Ok(prepared)
}

/// M6.884: has a player decode the subtitles in `inputs` before they are shown ([`disccraft_pgs::time_display_sets`]),
/// not before the video starts at `start` (90 kHz). Their compositions name its frame rate, of code `rate`, and are
/// counted through the clip (M6.941).
fn time_subtitles(inputs: &mut [EsInput], rate: u8, start: u64) {
    for input in inputs {
        if input.kind != StreamKind::Pgs {
            continue;
        }
        let segments = std::mem::take(&mut input.units)
            .into_iter()
            .map(|unit| disccraft_pgs::TimedSegment {
                pts: unit.pts,
                dts: unit.dts,
                data: unit.data,
            })
            .collect();
        let mut segments = disccraft_pgs::time_display_sets(segments, start);
        disccraft_pgs::number_compositions(segments.iter_mut().map(|segment| &mut segment.data));
        input.units = segments
            .into_iter()
            .map(|mut segment| {
                disccraft_pgs::name_frame_rate(&mut segment.data, rate);
                EsUnit {
                    pts: segment.pts,
                    dts: segment.dts,
                    data: segment.data,
                    random_access: false,
                }
            })
            .collect();
    }
}

/// Where every clip of a Blu-ray starts to be presented, in 45 kHz (a playlist's and a CLPI's times): 600 s, as
/// Encore's clips do (M6.627). DiscCraft's started where the title's streams are timed from (0.3 s, as on a DVD).
pub(crate) const CLIP_START_45K: u32 = 27_000_000;

impl PreparedClip {
    /// Moves the clip's times so it is presented from [`CLIP_START_45K`]: its streams' units (90 kHz), its
    /// presentation start and end and its marks (45 kHz), all by the same amount.
    fn start_at_600(&mut self) -> Result<(), BdError> {
        let shift_45k = CLIP_START_45K
            .checked_sub(self.presentation_start)
            .ok_or_else(|| invalid("a title starts after 600 s"))?;
        let shift_90k = u64::from(shift_45k) * 2;
        let later_45k = |time: u32| {
            time.checked_add(shift_45k)
                .ok_or_else(|| invalid("title too long"))
        };
        for input in &mut self.inputs {
            for unit in &mut input.units {
                unit.pts = unit
                    .pts
                    .checked_add(shift_90k)
                    .ok_or_else(|| invalid("title too long"))?;
                unit.dts = unit
                    .dts
                    .checked_add(shift_90k)
                    .ok_or_else(|| invalid("title too long"))?;
            }
        }
        self.presentation_start = later_45k(self.presentation_start)?;
        self.presentation_end = later_45k(self.presentation_end)?;
        for mark in &mut self.marks {
            *mark = later_45k(*mark)?;
        }
        Ok(())
    }
}

/// The units of a clip's first streams.
fn units_of(readers: &[Reader]) -> Vec<Option<&dyn disccraft_m2tsmux::UnitData>> {
    let units = readers.iter();
    units
        .map(|reader| Some(reader.as_ref() as &dyn disccraft_m2tsmux::UnitData))
        .collect()
}

/// Multiplexes a prepared clip and writes its M2TS and CLPI files; with `later`, its M2TS is only planned, and put there.
pub(crate) fn write_prepared(
    prepared: PreparedClip,
    (stream_dir, clipinf_dir): (&Path, &Path),
    later: Option<&mut Vec<ClipForImage>>,
) -> Result<BuiltClip, BdError> {
    let number = prepared.number;
    let name = format!("{number:05}.m2ts");
    let readers = units_of(&prepared.readers);
    let (layout, m2ts_size) = if later.is_some() {
        let layout = muxed(disccraft_m2tsmux::plan_m2ts(
            &prepared.inputs,
            &readers,
            &MuxConfig::default(),
            disccraft_transcode::stop_requested,
        ))?;
        let packets = u64::from(layout.source_packets);
        (
            layout,
            packets * disccraft_m2tsmux::SOURCE_PACKET_SIZE as u64,
        )
    } else {
        write_m2ts_with(&stream_dir.join(&name), &prepared.inputs, &readers)?
    };

    let clip_info = build_clip_info(
        &layout,
        &prepared.video_stream,
        &prepared.streams,
        prepared.presentation_start,
        prepared.presentation_end,
    )?;

    let clpi_path = clipinf_dir.join(format!("{number:05}.clpi"));
    let clpi_size = write_clpi(&clpi_path, &clip_info)?;

    let mut built = prepared.planned()?;
    built.bytes = m2ts_size
        .checked_add(clpi_size)
        .ok_or_else(|| invalid("clip size overflow"))?;
    if let Some(later) = later {
        later.push(ClipForImage {
            path: format!("BDMV/STREAM/{name}"),
            bytes: m2ts_size,
            inputs: prepared.inputs,
            readers: prepared.readers,
            layout,
        });
    }
    Ok(built)
}

fn build_inputs(
    title: &mut TitleStreams,
    hd: Option<&HdTitle>,
    number: u16,
    reject_audio_tail: bool,
    video_end: u64,
) -> Result<(Vec<EsInput>, Vec<Stream>, Vec<Reader>), BdError> {
    let video = match hd {
        Some(hd) => EsInput {
            pid: VIDEO_PID,
            kind: crate::hd::kind_of(hd.codec),
            units: hd_units(title, hd)?,
        },
        None => EsInput {
            pid: VIDEO_PID,
            kind: StreamKind::Mpeg2Video,
            units: picture_units_of(&title.video, |_| Ok(Vec::new()))?,
        },
    };
    let (mut audio_inputs, mut streams, readers) = audio_inputs(title)?;
    // The title is as long as its video: sound that goes on past the last HD picture is left off (an SD title's
    // was cut when it was loaded).
    if let Some(hd) = hd
        && let Some(last) = video.units.iter().map(|unit| unit.pts).max()
    {
        let end = last.saturating_add(u64::try_from(hd.frame_90k()).unwrap_or(0));
        finish_hd_audio(&mut audio_inputs, end, number, reject_audio_tail)?;
    }
    let (pg_inputs, pg_streams) = match hd {
        Some(hd) => pg_inputs(&hd.subtitles, (hd.width, hd.height), video_end)?,
        None => pg_inputs(
            &title.subtitles,
            (title.video.sequence.width, title.video.sequence.height),
            video_end,
        )?,
    };

    let mut inputs = vec![video];
    inputs.extend(audio_inputs);
    inputs.extend(pg_inputs);
    streams.extend(pg_streams);
    Ok((inputs, streams, readers))
}

/// Preserve Encore's default behavior, but never silently remove a unit in strict mode.
fn finish_hd_audio(
    inputs: &mut [EsInput],
    end_90k: u64,
    title: u16,
    reject_audio_tail: bool,
) -> Result<(), BdError> {
    for (index, input) in inputs.iter_mut().enumerate() {
        if reject_audio_tail {
            let count = input
                .units
                .iter()
                .filter(|unit| unit.pts >= end_90k)
                .count();
            if count > 0 {
                let track = index.saturating_add(1);
                return Err(BdError::Prepare(format!(
                    "title {title}, audio track {track}: {count} audio units would be dropped at or beyond the end of the video; adjust the timeline or disable Reject Blu-ray Audio Truncation"
                )));
            }
        } else {
            input.units.retain(|unit| unit.pts < end_90k);
        }
    }
    Ok(())
}

/// Encode every subtitle track as a presentation graphics stream (PID `PG_PID + i`) for a `width` x `height`
/// video that ends at `end` (90 kHz).
fn pg_inputs(
    subtitles: &[SubtitleTrack],
    (width, height): (u16, u16),
    end: u64,
) -> Result<(Vec<EsInput>, Vec<Stream>), BdError> {
    let mut inputs = Vec::new();
    let mut streams = Vec::new();
    for (index, track) in subtitles.iter().enumerate() {
        let offset = u16::try_from(index)
            .ok()
            .filter(|i| *i < 32)
            .ok_or_else(|| invalid("a Blu-ray title holds at most 32 subtitle tracks"))?;
        let pid = PG_PID
            .checked_add(offset)
            .ok_or_else(|| invalid("PG PID overflow"))?;
        inputs.push(EsInput {
            pid,
            kind: StreamKind::Pgs,
            units: pg_units(track, width, height, end)?,
        });
        streams.push(Stream {
            pid,
            coding: StreamCoding::Pgs {
                language: iso639_2(track.language),
            },
        });
    }
    Ok((inputs, streams))
}

/// Subtitle bitmaps → PGS display sets. Palette: 0 transparent, 1 white text, 2 black outline. What would be shown
/// past the video's `end` is left off (M6.806): the clip would go on past its last picture with it.
fn pg_units(
    track: &SubtitleTrack,
    width: u16,
    height: u16,
    end: u64,
) -> Result<Vec<EsUnit>, BdError> {
    // A PGS file's own segments, as they are (one PES each).
    if !track.segments.is_empty() {
        return segments_until(&track.segments, i64::try_from(end).unwrap_or(i64::MAX))
            .iter()
            .map(|segment| {
                let time = |value: i64| {
                    u64::try_from(value).map_err(|_| invalid("subtitle before the title starts"))
                };
                Ok(EsUnit {
                    pts: time(segment.pts)?,
                    dts: time(segment.dts)?,
                    data: segment.data.clone(),
                    random_access: false,
                })
            })
            .collect();
    }
    let mut subtitles = Vec::with_capacity(track.cues.len());
    for cue in &track.cues {
        let start = to_90k(cue.start)?;
        if start >= end {
            continue;
        }
        subtitles.push(disccraft_pgs::Subtitle {
            forced: false,
            start,
            end: to_90k(cue.end)?.min(end),
            x: cue.bitmap.x,
            y: cue.bitmap.y,
            width: cue.bitmap.width,
            height: cue.bitmap.height,
            pixels: cue.bitmap.pixels.clone(),
            palette: {
                let [[fr, fg, fb, fa], [sr, sg, sb, sa], [ar, ag, ab, aa]] = cue.colors;
                vec![
                    disccraft_pgs::rgba_to_entry(0, [0, 0, 0, 0], height),
                    disccraft_pgs::rgba_to_entry(1, [fr, fg, fb, fa], height),
                    disccraft_pgs::rgba_to_entry(2, [sr, sg, sb, sa], height),
                    disccraft_pgs::rgba_to_entry(3, [ar, ag, ab, aa], height),
                ]
            },
        });
    }
    let segments = disccraft_pgs::encode_subtitles(&subtitles, width, height)
        .map_err(|e| BdError::Unsupported(format!("subtitles: {e}")))?;
    Ok(segments
        .into_iter()
        .map(|s| EsUnit {
            pts: s.pts,
            dts: s.dts,
            data: s.data,
            random_access: false,
        })
        .collect())
}

/// The display sets of a passed-through PGS track that are shown before `end` (90 kHz), a set that takes the last
/// subtitle off the screen at `end` in place of those after it.
fn segments_until(segments: &[PgSegment], end: i64) -> Vec<PgSegment> {
    const PCS: u8 = 0x16;
    const WDS: u8 = 0x17;
    let kind = |segment: &PgSegment| segment.data.first().copied().unwrap_or(0);
    let mut kept: Vec<PgSegment> = Vec::with_capacity(segments.len());
    // A display set is shown at its composition's time; the segments after that belong to it.
    let mut inside = true;
    for segment in segments {
        if kind(segment) == PCS {
            inside = segment.pts < end;
        }
        if inside {
            kept.push(segment.clone());
        }
    }
    if kept.len() == segments.len() {
        return kept;
    }
    // The composition: type, length, width, height, frame rate, number (2), state, palette flag, palette, and how
    // many objects it shows.
    let composition = kept.iter().rev().find(|segment| kind(segment) == PCS);
    if let Some(PgSegment { data, .. }) = composition
        && let (Some(video), Some(number), Some(&palette), Some(&objects)) = (
            data.get(3..8),
            data.get(8..10).and_then(|at| at.first_chunk::<2>()),
            data.get(12),
            data.get(13),
        )
        && objects > 0
    {
        let number = u16::from_be_bytes(*number).wrapping_add(1).to_be_bytes();
        let mut clear = vec![PCS, 0, 11];
        clear.extend_from_slice(video);
        clear.extend_from_slice(&number);
        clear.extend_from_slice(&[0, 0, palette, 0]);
        let windows = kept.iter().rev().find(|segment| kind(segment) == WDS);
        let set: Vec<Vec<u8>> = [Some(clear), windows.map(|segment| segment.data.clone())]
            .into_iter()
            .flatten()
            .chain([disccraft_pgs::end()])
            .collect();
        kept.extend(set.into_iter().map(|data| PgSegment {
            pts: end,
            dts: end,
            data,
        }));
    }
    kept
}

/// The pictures of an SD title or the frames of a sound track, read one at a time as the multiplexer writes them.
struct PartReader {
    stream: Arc<dyn VideoBytes + Send + Sync>,
    /// Where each is in the stream.
    parts: Vec<std::ops::Range<usize>>,
}

impl PartReader {
    /// A reader of the parts of `stream` at `places` (where each starts, and its length).
    fn new(
        stream: &Arc<dyn VideoBytes + Send + Sync>,
        places: impl Iterator<Item = (usize, usize)>,
    ) -> Result<Self, BdError> {
        let parts = places
            .map(|(start, len)| {
                let end = start.checked_add(len).filter(|end| *end <= stream.len());
                end.map(|end| start..end)
                    .ok_or_else(|| invalid("picture or sound data out of range"))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            stream: Arc::clone(stream),
            parts,
        })
    }
}

impl disccraft_m2tsmux::UnitData for PartReader {
    fn read(&self, unit: usize) -> std::io::Result<Vec<u8>> {
        let part = self.parts.get(unit).cloned().ok_or_else(|| no_unit(unit))?;
        self.stream.bytes(part).map_err(unread)
    }

    fn len(&self, unit: usize) -> usize {
        self.parts.get(unit).map_or(0, ExactSizeIterator::len)
    }

    fn size(&self, unit: usize) -> std::io::Result<usize> {
        Ok(self.len(unit))
    }
}

fn no_unit(unit: usize) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("no unit {unit}"))
}

fn unread(error: disccraft_psmux::mux::MuxError) -> std::io::Error {
    std::io::Error::other(error.to_string())
}

/// The samples of a PCM track, made into a Blu-ray's LPCM units one at a time as the multiplexer writes them (M6.1051).
struct LpcmReader {
    samples: Arc<dyn VideoBytes + Send + Sync>,
    units: disccraft_m2tsmux::LpcmUnits,
}

impl disccraft_m2tsmux::UnitData for LpcmReader {
    fn read(&self, unit: usize) -> std::io::Result<Vec<u8>> {
        let start = unit
            .checked_mul(self.units.samples())
            .filter(|start| *start < self.samples.len())
            .ok_or_else(|| no_unit(unit))?;
        let end = start
            .saturating_add(self.units.samples())
            .min(self.samples.len());
        let samples = self.samples.bytes(start..end).map_err(unread)?;
        Ok(self.units.unit(&samples))
    }

    fn len(&self, _unit: usize) -> usize {
        self.units.unit_len()
    }

    fn size(&self, unit: usize) -> std::io::Result<usize> {
        Ok(self.len(unit))
    }
}

/// A reader of an SD title's pictures for the multiplexer.
fn picture_reader(title: &TitleStreams) -> Result<PartReader, BdError> {
    let pictures = title.video.pictures.iter();
    PartReader::new(
        &title.video_data,
        pictures.map(|picture| (picture.offset, picture.len)),
    )
}

/// The access units of a title's HD video, timed from the title's first picture (where its audio starts too). An
/// IDR picture is a random access point.
fn hd_units(title: &TitleStreams, hd: &HdTitle) -> Result<Vec<EsUnit>, BdError> {
    let start =
        i64::try_from(to_90k(title.first_pts)?).map_err(|_| invalid("timestamp overflow"))?;
    let at = |time: i64| {
        start
            .checked_add(time)
            .and_then(|value| u64::try_from(value).ok())
            .ok_or_else(|| invalid("HD time stamp out of range"))
    };
    // Times only: the data is read from the title's cached stream as the clip is written (`HdTitle::reader`).
    let mut units = Vec::with_capacity(hd.units.len());
    for unit in &hd.units {
        units.push(EsUnit {
            pts: at(unit.pts)?,
            dts: at(unit.dts)?,
            data: Vec::new(),
            random_access: unit.keyframe,
        });
    }
    if units.is_empty() {
        return Err(invalid("HD video has no pictures"));
    }
    Ok(units)
}

/// A title's presentation start and end (45 kHz) with its HD video: from its first picture to the end of the last
/// HD frame.
fn hd_presentation_times(title: &TitleStreams, hd: &HdTitle) -> Result<(u32, u32), BdError> {
    let start = to_45k(title.first_pts)?;
    let last = hd
        .units
        .iter()
        .map(|unit| unit.pts)
        .max()
        .ok_or_else(|| invalid("HD video has no pictures"))?;
    let length = last
        .checked_add(hd.frame_90k())
        .and_then(|end| u32::try_from(end / 2).ok())
        .ok_or_else(|| invalid("HD video too long"))?;
    let end = start
        .checked_add(length)
        .ok_or_else(|| invalid("presentation end overflow"))?;
    Ok((start, end))
}

/// The access units of a parsed MPEG-2 video stream (`video_data` its bytes), for the multiplexer.
pub(crate) fn picture_units(
    video: &VideoStream,
    video_data: &[u8],
) -> Result<Vec<EsUnit>, BdError> {
    picture_units_of(video, |range| {
        video_data
            .get(range)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| invalid("picture data out of range"))
    })
}

/// [`picture_units`] with each picture's bytes as `data` gives them.
fn picture_units_of(
    video: &VideoStream,
    data: impl Fn(std::ops::Range<usize>) -> Result<Vec<u8>, BdError>,
) -> Result<Vec<EsUnit>, BdError> {
    let mut units = Vec::with_capacity(video.pictures.len());

    for picture in video.pictures.iter() {
        let end = picture
            .offset
            .checked_add(picture.len)
            .ok_or_else(|| invalid("picture range overflow"))?;
        let data = data(picture.offset..end)?;
        let pts = to_90k(picture.pts)?;
        let dts = to_90k(picture.dts)?;
        let random_access = matches!(picture.kind, PictureType::I) && picture.has_sequence_header;

        units.push(EsUnit {
            pts,
            dts,
            data,
            random_access,
        });
    }

    Ok(units)
}

/// The title's sound as the multiplexer takes it: the times of its units, and a reader of each track, which reads them
/// from its file as the clip is written (M6.1051). It is taken from the title, whose files are closed as soon as the clip
/// is written (M6.1014).
#[expect(
    clippy::type_complexity,
    reason = "inputs, streams and readers, as build_inputs"
)]
fn audio_inputs(
    title: &mut TitleStreams,
) -> Result<(Vec<EsInput>, Vec<Stream>, Vec<Reader>), BdError> {
    let start_pts = to_90k(title.first_pts)?;
    let mut inputs = Vec::new();
    let mut streams = Vec::new();
    let mut readers: Vec<Reader> = Vec::new();

    for (index, audio) in std::mem::take(&mut title.audio).into_iter().enumerate() {
        let pid = audio_pid(index)?;

        match &audio {
            TitleAudio::Lpcm {
                stream,
                samples,
                language,
            } => {
                let coding = lpcm_coding(stream, *language)?;
                let units = disccraft_m2tsmux::LpcmUnits::new(
                    stream.channels,
                    stream.channel_mask,
                    (stream.bits, stream.sample_rate),
                )
                .map_err(|error| BdError::Mux(error.to_string()))?;
                let times = units
                    .times(samples.len(), start_pts)
                    .map_err(|error| BdError::Mux(error.to_string()))?;
                inputs.push(EsInput {
                    pid,
                    kind: StreamKind::Lpcm,
                    units: times.into_iter().map(sound_unit).collect(),
                });
                readers.push(Box::new(LpcmReader {
                    samples: Arc::clone(samples),
                    units,
                }));
                streams.push(Stream { pid, coding });
            }
            TitleAudio::Ac3 {
                stream,
                data,
                language,
            } => {
                let coding = ac3_coding(stream, *language);
                inputs.push(EsInput {
                    pid,
                    kind: StreamKind::Ac3,
                    units: frame_units(&stream.frames)?,
                });
                readers.push(Box::new(frame_reader(&stream.frames, data)?));
                streams.push(Stream { pid, coding });
            }
            // A DTS track goes on the disc as it is, frame by frame (M6.348).
            TitleAudio::Dts {
                stream,
                data,
                language,
            } => {
                let coding = dts_coding(stream, *language)?;
                inputs.push(EsInput {
                    pid,
                    kind: StreamKind::Dts,
                    units: frame_units(&stream.frames)?,
                });
                readers.push(Box::new(frame_reader(&stream.frames, data)?));
                streams.push(Stream { pid, coding });
            }
            // MPEG audio is passed through only for a PAL DVD; a Blu-ray's is converted before it gets here.
            TitleAudio::Mp2 => {
                return Err(BdError::Unsupported(
                    "an MPEG audio track cannot be put on a Blu-ray disc as it is".to_string(),
                ));
            }
        }
    }

    Ok((inputs, streams, readers))
}

fn audio_pid(index: usize) -> Result<u16, BdError> {
    if index >= 32 {
        return Err(BdError::Unsupported("too many audio tracks".to_string()));
    }

    let offset = u16::try_from(index).map_err(|_| invalid("audio index overflow"))?;
    AUDIO_PID
        .checked_add(offset)
        .ok_or_else(|| invalid("audio PID overflow"))
}

/// A unit of sound heard at `pts` (90 kHz), whose data a reader gives.
fn sound_unit(pts: u64) -> EsUnit {
    EsUnit {
        pts,
        dts: pts,
        data: Vec::new(),
        random_access: true,
    }
}

/// The units of the frames of an AC-3 or DTS track.
fn frame_units(frames: &[Ac3Frame]) -> Result<Vec<EsUnit>, BdError> {
    let units = frames
        .iter()
        .map(|frame| Ok(sound_unit(to_90k(frame.pts)?)));
    units.collect()
}

/// A reader of the frames of an AC-3 or DTS track.
fn frame_reader(
    frames: &[Ac3Frame],
    data: &Arc<dyn VideoBytes + Send + Sync>,
) -> Result<PartReader, BdError> {
    PartReader::new(data, frames.iter().map(|frame| (frame.offset, frame.len)))
}

pub(crate) fn lpcm_coding(
    stream: &LpcmStream,
    language: Option<[u8; 2]>,
) -> Result<StreamCoding, BdError> {
    // The sampling frequency code of the clip's and the playlist's stream attributes.
    let sample_rate = match stream.sample_rate {
        48_000 => 1,
        96_000 => 4,
        192_000 => 5,
        _ => {
            return Err(BdError::Unsupported(
                "LPCM sample rate must be 48, 96 or 192 kHz".to_string(),
            ));
        }
    };
    if stream.bits != 16 && stream.bits != 24 {
        return Err(BdError::Unsupported(
            "LPCM bit depth must be 16 or 24".to_string(),
        ));
    }
    // Up to eight channels on speakers a channel assignment has (M6.347).
    if disccraft_m2tsmux::bd_lpcm_layout(stream.channels, stream.channel_mask).is_none() {
        return Err(BdError::Unsupported(format!(
            "a Blu-ray's LPCM has no channel layout for these {} channels",
            stream.channels
        )));
    }

    // Mono, stereo or multi-channel.
    let audio_format = match stream.channels {
        1 => 1,
        2 => 3,
        _ => 6,
    };
    Ok(StreamCoding::Lpcm {
        audio_format,
        sample_rate,
        language: iso639_2(language),
    })
}

fn ac3_coding(stream: &Ac3Stream, language: Option<[u8; 2]>) -> StreamCoding {
    let audio_format = if stream.channels <= 1 {
        1
    } else if stream.channels == 2 {
        3
    } else {
        6
    };

    StreamCoding::Ac3 {
        audio_format,
        sample_rate: 1,
        language: iso639_2(language),
    }
}

/// The stream attributes of a DTS track (M6.348): 48 kHz (a Blu-ray's DTS is), mono, stereo or multi-channel.
fn dts_coding(
    stream: &disccraft_psmux::es::DtsStream,
    language: Option<[u8; 2]>,
) -> Result<StreamCoding, BdError> {
    if stream.sample_rate != 48_000 {
        return Err(BdError::Unsupported(format!(
            "a Blu-ray's DTS is 48 kHz, not {} Hz",
            stream.sample_rate
        )));
    }
    let audio_format = match stream.channels {
        0 | 1 => 1,
        2 => 3,
        _ => 6,
    };
    Ok(StreamCoding::Dts {
        audio_format,
        sample_rate: 1,
        language: iso639_2(language),
    })
}

pub(crate) fn video_coding(settings: &DiscSettings, wide: bool) -> StreamCoding {
    StreamCoding::Mpeg2Video {
        video_format: video_format(settings.standard),
        frame_rate: frame_rate(settings.standard),
        aspect: if wide { 3 } else { 2 },
    }
}

pub(crate) fn iso639_2(language: Option<[u8; 2]>) -> [u8; 3] {
    disccraft_bdmv::iso639_2(language)
}

pub(crate) fn to_90k(timestamp: i64) -> Result<u64, BdError> {
    if timestamp < 0 {
        return Err(invalid("negative timestamp"));
    }

    let value = timestamp
        .checked_div(300)
        .ok_or_else(|| invalid("timestamp division overflow"))?;
    u64::try_from(value).map_err(|_| invalid("timestamp overflow"))
}

pub(crate) fn to_45k(timestamp: i64) -> Result<u32, BdError> {
    if timestamp < 0 {
        return Err(invalid("negative timestamp"));
    }

    let value = timestamp
        .checked_div(600)
        .ok_or_else(|| invalid("timestamp division overflow"))?;
    u32::try_from(value).map_err(|_| invalid("timestamp overflow"))
}

fn presentation_times(title: &TitleStreams) -> Result<(u32, u32), BdError> {
    let start = to_45k(title.first_pts)?;
    let end = to_45k(video_end(&title.video)?)?;
    if end < start {
        return Err(invalid("presentation end before start"));
    }

    Ok((start, end))
}

/// When the last picture of `video` ends (27 MHz).
pub(crate) fn video_end(video: &VideoStream) -> Result<i64, BdError> {
    let mut max_end: Option<i64> = None;

    for picture in video.pictures.iter() {
        let end = picture
            .pts
            .checked_add(picture.duration)
            .ok_or_else(|| invalid("picture end overflow"))?;
        max_end = Some(match max_end {
            Some(current) if current >= end => current,
            Some(_) => end,
            None => end,
        });
    }

    max_end.ok_or_else(|| invalid("video has no pictures"))
}

fn chapter_marks(presentation_start: u32, chapter_starts: &[i64]) -> Result<Vec<u32>, BdError> {
    let mut marks = Vec::new();

    for chapter in chapter_starts.iter() {
        let offset = to_45k(*chapter)?;
        let mark = presentation_start
            .checked_add(offset)
            .ok_or_else(|| invalid("chapter mark overflow"))?;
        marks.push(mark);
    }

    Ok(marks)
}

/// Half of the longest picture (23.976 a second) in 45 kHz.
const HALF_A_PICTURE_45K: u32 = 938;

/// M6.802: the marks, each on the entry point (an I or IDR picture's time; sorted) at most half a picture from it. A
/// chapter's or a slide's time lies between two pictures, and its GOP starts on the nearer one: a mark just before that
/// made a player start at the GOP before, with the end of the other chapter or slide. M6.992: and one on the pictures that
/// an open group shows before its I picture, where a chapter in MPEG-2 that goes on the disc as it is is put, on that
/// picture, for the same reason. `entries`: the groups of pictures ([`entries`]).
fn on_entry_points(marks: &[u32], entries: &[(u32, u32)]) -> Vec<u32> {
    marks
        .iter()
        .map(|mark| {
            let after = entries.partition_point(|(_, point)| point < mark);
            if let Some((first, point)) = entries.get(after)
                && first < point
                && mark.saturating_add(HALF_A_PICTURE_45K) >= *first
            {
                return *point;
            }
            let before = after.checked_sub(1).and_then(|index| entries.get(index));
            before
                .into_iter()
                .chain(entries.get(after))
                .map(|(_, point)| *point)
                .min_by_key(|point| point.abs_diff(*mark))
                .filter(|point| point.abs_diff(*mark) <= HALF_A_PICTURE_45K)
                .unwrap_or(*mark)
        })
        .collect()
}

pub(crate) fn write_m2ts(path: &Path, inputs: &[EsInput]) -> Result<(M2tsLayout, u64), BdError> {
    write_m2ts_with(path, inputs, &[])
}

/// [`write_m2ts`], the units of each input that has one in `readers` read from it.
fn write_m2ts_with(
    path: &Path,
    inputs: &[EsInput],
    readers: &[Option<&dyn disccraft_m2tsmux::UnitData>],
) -> Result<(M2tsLayout, u64), BdError> {
    let file = std::fs::File::create(path).map_err(|error| io_error(path, error))?;
    // (M6.1010: a megabyte at a time. By 8 KiB, the buffer's own size, a full disc's clips took three million writes.)
    let mut writer = BufWriter::with_capacity(1 << 20, file);
    let layout = muxed(disccraft_m2tsmux::mux_m2ts_stoppable(
        inputs,
        readers,
        &MuxConfig::default(),
        disccraft_transcode::stop_requested,
        &mut writer,
    ))?;
    writer.flush().map_err(|error| io_error(path, error))?;

    drop(writer);
    let size = std::fs::metadata(path)
        .map_err(|error| io_error(path, error))?
        .len();
    Ok((layout, size))
}

/// What came of multiplexing a clip: its layout, unless it failed, was stopped (Progress panel ▸ Stop also ends it before
/// its next unit, M6.340), or the clip is more than a Blu-ray's stream carries.
fn muxed(layout: Result<M2tsLayout, disccraft_m2tsmux::M2tsError>) -> Result<M2tsLayout, BdError> {
    let layout = layout.map_err(|error| {
        if disccraft_transcode::stop_requested() {
            BdError::Prepare(disccraft_transcode::STOPPED.to_string())
        } else {
            BdError::Mux(error.to_string())
        }
    })?;
    if layout.late_packets > 0 {
        // (M6.1031: where, as Encore says it; a title's clip starts at 600 s.)
        let start = u64::from(CLIP_START_45K) * 2;
        let late = layout.late_at.unwrap_or_default().saturating_sub(start);
        return Err(BdError::Mux(format!(
            "the video, the sound and the subtitles together are more than a Blu-ray's stream carries at {:.2} seconds ({} \
             late packets); lower the video's bit rate, use Dolby Digital in place of LPCM, or fewer sounds",
            late as f64 / 90_000.0,
            layout.late_packets
        )));
    }
    Ok(layout)
}

pub(crate) fn write_clpi(path: &Path, info: &ClipInfo) -> Result<u64, BdError> {
    let bytes = clpi::write_clpi(info).map_err(|error| BdError::Bdmv(error.to_string()))?;
    write_bytes(path, &bytes)
}

pub(crate) fn build_clip_info(
    layout: &M2tsLayout,
    video: &Stream,
    audio: &[Stream],
    presentation_start: u32,
    presentation_end: u32,
) -> Result<ClipInfo, BdError> {
    let mut streams = Vec::new();
    streams.push(*video);
    streams.extend(audio.iter().copied());

    Ok(ClipInfo {
        ts_recording_rate: 6_000_000,
        source_packets: layout.source_packets,
        pcr_pid: PCR_PID,
        pmt_pid: PMT_PID,
        presentation_start,
        presentation_end,
        streams,
        ep_pid: layout.ep_pid,
        ep_map: ep_entries(&layout.ep_map),
        application_type: 1,
    })
}

pub(crate) fn ep_entries(entries: &[disccraft_m2tsmux::EpEntry]) -> Vec<clpi::EpEntry> {
    entries
        .iter()
        .map(|entry| clpi::EpEntry {
            pts: entry.pts,
            spn: entry.spn,
            i_end: clpi::i_end_position(entry.picture_packets),
        })
        .collect()
}

fn build_play_item(
    number: u16,
    presentation_start: u32,
    presentation_end: u32,
    video: &Stream,
    audio: &[Stream],
) -> Result<PlayItem, BdError> {
    let clip = clip_name(number)?;
    let streams = StnTable {
        ig_sub_path: None,
        video: vec![*video],
        audio: audio
            .iter()
            .copied()
            .filter(|s| {
                matches!(
                    s.coding,
                    StreamCoding::Lpcm { .. } | StreamCoding::Ac3 { .. } | StreamCoding::Dts { .. }
                )
            })
            .collect(),
        pg: audio
            .iter()
            .copied()
            .filter(|s| matches!(s.coding, StreamCoding::Pgs { .. }))
            .collect(),
        ig: audio
            .iter()
            .copied()
            .filter(|s| matches!(s.coding, StreamCoding::Igs { .. }))
            .collect(),
    };

    Ok(PlayItem {
        connection: Default::default(),
        clip,
        in_time: presentation_start,
        out_time: presentation_end,
        streams,
        still_mode: 0,
        still_time: 0,
    })
}

pub(crate) fn clip_name(number: u16) -> Result<[u8; 5], BdError> {
    let name = format!("{number:05}");
    name.as_bytes()
        .try_into()
        .map_err(|_| invalid("clip name length"))
}

fn duration_90k(start: u32, end: u32) -> Result<u64, BdError> {
    let delta = end
        .checked_sub(start)
        .ok_or_else(|| invalid("duration underflow"))?;
    u64::from(delta)
        .checked_mul(2)
        .ok_or_else(|| invalid("duration overflow"))
}

#[cfg(test)]
mod audio_tail_tests {
    use super::{AUDIO_PID, EsInput, EsUnit, StreamKind, finish_hd_audio};

    fn track(times: &[u64]) -> EsInput {
        EsInput {
            pid: AUDIO_PID,
            kind: StreamKind::Ac3,
            units: times
                .iter()
                .map(|&pts| EsUnit {
                    pts,
                    dts: pts,
                    data: vec![0x0b, 0x77],
                    random_access: false,
                })
                .collect(),
        }
    }

    #[test]
    fn strict_audio_rejects_units_on_or_after_end() {
        let mut tracks = [track(&[0, 900]), track(&[0, 1000, 1100])];
        let result = finish_hd_audio(&mut tracks, 1000, 7, true);
        let message = result
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default();
        assert!(
            message.contains("title 7, audio track 2: 2 audio units"),
            "{message}"
        );
        assert_eq!(tracks[1].units.len(), 3);
    }

    #[test]
    fn strict_audio_leaves_valid_units_and_normal_mode_keeps_existing_trim() {
        let mut good = [track(&[0, 999])];
        assert!(finish_hd_audio(&mut good, 1000, 1, true).is_ok());
        assert_eq!(good[0].units.len(), 2);

        let mut normal = [track(&[0, 999, 1000])];
        assert!(finish_hd_audio(&mut normal, 1000, 1, false).is_ok());
        assert_eq!(normal[0].units.len(), 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso639_maps_known_languages() {
        assert_eq!(iso639_2(Some(*b"ja")), *b"jpn");
        assert_eq!(iso639_2(Some(*b"en")), *b"eng");
        assert_eq!(iso639_2(Some(*b"xy")), *b"und");
        assert_eq!(iso639_2(None), *b"und");
    }

    #[test]
    fn timestamp_conversion() -> Result<(), BdError> {
        assert_eq!(to_90k(300)?, 1);
        assert_eq!(to_45k(600)?, 1);
        Ok(())
    }

    #[test]
    fn negative_timestamp_is_invalid() {
        assert!(to_90k(-1).is_err());
        assert!(to_45k(-1).is_err());
    }

    /// A stream's bytes, and how many of them were asked for at once at the most.
    #[derive(Debug)]
    struct Asked(Vec<u8>, std::sync::atomic::AtomicUsize);

    impl VideoBytes for Asked {
        fn len(&self) -> usize {
            self.0.len()
        }

        fn bytes(
            &self,
            range: std::ops::Range<usize>,
        ) -> Result<Vec<u8>, disccraft_psmux::mux::MuxError> {
            self.1
                .fetch_max(range.len(), std::sync::atomic::Ordering::Relaxed);
            self.0.bytes(range)
        }
    }

    /// M6.1014: an SD title's pictures are read one at a time as its clip is written (the whole disc's were in memory
    /// before the first clip was), and the clip is the one they make from memory. M6.1051: so is its sound, a unit at a time.
    #[test]
    fn a_titles_pictures_are_read_one_at_a_time() {
        use disccraft_psmux::es::{Picture, SequenceInfo};
        let dir = disccraft_test_support::TempDir::new("bd-pictures").unwrap();
        // (What is in the pictures does not matter to the multiplexer.)
        let (mut stream, mut pictures) = (Vec::new(), Vec::new());
        for number in 0..45_u16 {
            let intra = number % 15 == 0;
            let offset = stream.len();
            let len = if intra { 30_000 } else { 4_000 } + usize::from(number);
            stream.extend((0..len).map(|byte| (byte * 7 + usize::from(number)) as u8 | 1));
            let dts = 8_100_000 + i64::from(number) * 900_900;
            pictures.push(Picture {
                offset,
                len,
                kind: if intra {
                    PictureType::I
                } else {
                    PictureType::P
                },
                temporal_reference: number % 15,
                gop_start: intra,
                closed_gop: intra,
                broken_link: false,
                has_sequence_header: intra,
                top_field_first: true,
                repeat_first_field: false,
                progressive_frame: false,
                duration: 900_900,
                pts: dts + 900_900,
                dts,
            });
        }
        let asked = |bytes: &[u8]| {
            Arc::new(Asked(
                bytes.to_vec(),
                std::sync::atomic::AtomicUsize::new(0),
            ))
        };
        let pictures_asked = asked(&stream);
        // Three and a half units more than half the video's LPCM, and the AC-3 of all of it.
        let samples: Vec<u8> = (0..291_360_u32).map(|byte| (byte * 3) as u8).collect();
        let frames: Vec<u8> = (0..62 * 768_u32).map(|byte| (byte * 5) as u8).collect();
        let (samples_asked, frames_asked) = (asked(&samples), asked(&frames));
        let mut title = TitleStreams {
            source: disccraft_dvd::TitleSource::Timeline(1),
            video: VideoStream {
                sequence: SequenceInfo {
                    width: 720,
                    height: 480,
                    aspect_code: 2,
                    frame_rate_code: 4,
                    bit_rate_400: 20_000,
                    vbv_buffer_size: 112,
                    progressive_sequence: false,
                    profile_level: 0x48,
                },
                pictures,
                has_sequence_end: false,
            },
            video_data: pictures_asked.clone(),
            audio: vec![
                TitleAudio::Lpcm {
                    stream: LpcmStream {
                        sample_rate: 48_000,
                        channels: 2,
                        bits: 16,
                        data: Vec::new(),
                        frame_bytes: 320,
                        channel_mask: 0,
                    },
                    samples: samples_asked.clone(),
                    language: None,
                },
                TitleAudio::Ac3 {
                    stream: Ac3Stream {
                        sample_rate: 48_000,
                        bit_rate_kbps: 192,
                        channels: 2,
                        lfe: false,
                        acmod: 2,
                        frames: (0..62)
                            .map(|frame| Ac3Frame {
                                offset: frame * 768,
                                len: 768,
                                pts: 9_000_900 + i64::try_from(frame).unwrap() * 864_000,
                            })
                            .collect(),
                    },
                    data: frames_asked.clone(),
                    language: None,
                },
            ],
            chapter_starts: vec![0],
            first_pts: 9_000_900,
            wide: false,
            subtitles: Vec::new(),
        };
        let prepared = prepare_clip(&mut title, None, 1, &DiscSettings::default()).unwrap();
        assert!(title.audio.is_empty());

        let mut in_memory = prepared.inputs.clone();
        let units = picture_units(&title.video, &stream).unwrap();
        for (input, unit) in in_memory[0].units.iter_mut().zip(units) {
            input.data = unit.data;
        }
        let lpcm = disccraft_m2tsmux::bd_lpcm_units(&samples, 2, 0).unwrap();
        assert_eq!(in_memory[1].units.len(), lpcm.len());
        for (input, unit) in in_memory[1].units.iter_mut().zip(lpcm) {
            assert!(input.data.is_empty(), "in memory");
            input.data = unit.data;
        }
        assert_eq!(in_memory[2].units.len(), 62);
        for (input, frame) in in_memory[2].units.iter_mut().zip(frames.chunks(768)) {
            assert!(input.data.is_empty(), "in memory");
            input.data = frame.to_vec();
        }
        let path = dir.path().join("memory.m2ts");
        write_m2ts(&path, &in_memory).unwrap();

        write_prepared(prepared, (dir.path(), dir.path()), None).unwrap();
        assert!(
            std::fs::read(dir.path().join("00001.m2ts")).unwrap() == std::fs::read(&path).unwrap()
        );
        let most = [pictures_asked, samples_asked, frames_asked]
            .map(|asked| asked.1.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(most, [30_030, 960, 768], "the largest picture, one unit");
    }

    /// M6.1089 (GitHub PR #138): 24-bit sound of an odd number of samples, read from its file as the clip is written, has
    /// its last one on the disc, with silence behind it. It was left out, and here the last unit with it.
    #[test]
    fn the_last_odd_sample_of_24_bit_sound_is_on_the_disc() -> Result<(), Box<dyn std::error::Error>>
    {
        use disccraft_psmux::es::{SequenceInfo, open_wav};
        let dir = disccraft_test_support::TempDir::new("bd-odd-sample")?;
        for channels in [1_u8, 2, 6] {
            // Two units of 240 samples a channel, and one sample.
            let samples = [0x56, 0x34, 0x12].repeat(481 * usize::from(channels));
            let length = u32::try_from(samples.len())?;
            let mut wav = b"RIFF".to_vec();
            wav.extend((36 + length).to_le_bytes());
            wav.extend(b"WAVEfmt \x10\0\0\0\x01\0");
            wav.extend([channels, 0, 0x80, 0xBB, 0, 0]);
            wav.extend((144_000 * u32::from(channels)).to_le_bytes());
            wav.extend([channels * 3, 0, 24, 0]);
            wav.extend([&b"data"[..], &length.to_le_bytes(), &samples].concat());
            let path = dir.path().join("sound.wav");
            std::fs::write(&path, wav)?;
            let (stream, samples) = open_wav(disccraft_psmux::mux::FileBytes::open(&path)?, true)?;
            let mut title = TitleStreams {
                source: disccraft_dvd::TitleSource::Timeline(1),
                video: VideoStream {
                    sequence: SequenceInfo {
                        width: 720,
                        height: 480,
                        aspect_code: 2,
                        frame_rate_code: 4,
                        bit_rate_400: 20_000,
                        vbv_buffer_size: 112,
                        progressive_sequence: false,
                        profile_level: 0x48,
                    },
                    pictures: Vec::new(),
                    has_sequence_end: false,
                },
                video_data: Arc::new(Vec::new()),
                audio: vec![TitleAudio::Lpcm {
                    stream,
                    samples: Arc::new(samples),
                    language: None,
                }],
                chapter_starts: vec![0],
                first_pts: 0,
                wide: false,
                subtitles: Vec::new(),
            };
            let (inputs, _, readers) = audio_inputs(&mut title)?;
            let times: Vec<u64> = inputs[0].units.iter().map(|unit| unit.pts).collect();
            assert_eq!(times, [0, 450, 900], "{channels} channels");
            let (first, last) = (readers[0].read(0)?, readers[0].read(2)?);
            let heard = [0x12, 0x34, 0x56].repeat(usize::from(channels));
            assert_eq!((first.len(), &first[..4]), (last.len(), &last[..4]));
            assert_eq!(first[4..4 + heard.len()], heard);
            assert_eq!(last[4..4 + heard.len()], heard, "{channels} channels");
            assert!(last[4 + heard.len()..].iter().all(|byte| *byte == 0));
        }
        Ok(())
    }

    /// M6.802: a mark within half a picture of a GOP's start is moved onto it, from either side; others stay.
    #[test]
    fn marks_go_onto_the_gops_they_are_next_to() {
        let entries = [13_500, 36_023, 58_545].map(|point| (point, point));
        assert_eq!(
            on_entry_points(&[13_500, 36_000, 37_000, 58_546, 90_000], &entries),
            [13_500, 36_023, 37_000, 58_545, 90_000]
        );
        assert_eq!(on_entry_points(&[1, 2_000], &[]), [1, 2_000]);
    }

    /// M6.992: a mark on the pictures that an open group shows before its I picture is moved onto that one: a player that
    /// went there started at the group before, up to a second early.
    #[test]
    fn marks_go_past_the_pictures_shown_before_an_i_picture() {
        // Frames of 3000 (90 kHz): I0 P3 B1 B2, then I6 B4 B5 P9 B7 B8 twice.
        let frames = [0, 3, 1, 2, 6, 4, 5, 9, 7, 8, 12, 10, 11];
        let units = frames.map(|frame: u64| (frame * 3_000, frame.is_multiple_of(6)));
        let entries = super::entries(units.into_iter());
        assert_eq!(entries, [(0, 0), (6_000, 9_000), (15_000, 18_000)]);
        let frame = |frame: u32| frame * 1_500;
        assert_eq!(
            on_entry_points(&[0, 3, 4, 5, 6, 7, 9, 10].map(frame), &entries),
            [0, 3, 6, 6, 6, 7, 9, 12].map(frame)
        );
        // A little before the first of them, as times are rounded.
        assert_eq!(on_entry_points(&[5_999, 4_500], &entries), [9_000, 4_500]);
    }

    /// M6.1031: a clip with more at once than the stream carries is refused with where that is, counted from the title's
    /// start: six megabytes of subtitles to be decoded at its second 2 take the whole second before.
    #[test]
    fn what_is_too_much_is_told_with_its_time() -> std::io::Result<()> {
        let dir = disccraft_test_support::TempDir::new("bd-late-packets")?;
        let start = u64::from(CLIP_START_45K) * 2;
        let unit = |at: u64, bytes: usize, random_access: bool| EsUnit {
            pts: start + at,
            dts: start + at,
            data: vec![0x16; bytes],
            random_access,
        };
        let clip = |sets: usize| {
            let inputs = [
                EsInput {
                    pid: VIDEO_PID,
                    kind: StreamKind::H264Video,
                    units: (0..100).map(|at| unit(at * 3600, 5_000, true)).collect(),
                },
                EsInput {
                    pid: PG_PID,
                    kind: StreamKind::Pgs,
                    units: (0..sets).map(|_| unit(180_000, 60_000, true)).collect(),
                },
            ];
            write_m2ts(&dir.join("00001.m2ts"), &inputs).map_err(|error| error.to_string())
        };
        assert!(clip(1).is_ok());
        let problem = clip(100).err().unwrap_or_default();
        assert!(
            problem.contains("more than a Blu-ray's stream carries at 1."),
            "{problem}"
        );
        Ok(())
    }

    /// M6.806: subtitles end with the video, drawn ones and a PGS file's own display sets.
    #[test]
    fn subtitles_end_with_the_video() -> Result<(), BdError> {
        let bitmap = || disccraft_menu::subtitle::CueBitmap {
            x: 10,
            y: 20,
            width: 4,
            height: 2,
            pixels: vec![1; 8],
        };
        let cue = |start: i64, end: i64| disccraft_dvd::SubtitleCue {
            start: start * 27_000_000,
            end: end * 27_000_000,
            bitmap: bitmap(),
            colors: [[255; 4]; 3],
        };
        let drawn = SubtitleTrack {
            language: None,
            cues: vec![cue(1, 3), cue(8, 25), cue(30, 31)],
            segments: Vec::new(),
        };
        // When each composition is shown (seconds), and how many objects it has.
        let shown = |units: &[EsUnit]| -> Vec<(u64, u8)> {
            units
                .iter()
                .filter(|unit| unit.data.first() == Some(&0x16))
                .map(|unit| (unit.pts / 90_000, unit.data.get(13).copied().unwrap_or(9)))
                .collect()
        };
        let whole = pg_units(&drawn, 720, 480, u64::MAX)?;
        assert_eq!(
            shown(&whole),
            [(1, 1), (3, 0), (8, 1), (25, 0), (30, 1), (31, 0)]
        );
        let cut = pg_units(&drawn, 720, 480, 900_000)?;
        assert_eq!(shown(&cut), [(1, 1), (3, 0), (8, 1), (10, 0)]);

        // The same subtitles as a `.sup` would bring them: cut to the same display sets.
        let passed = SubtitleTrack {
            language: None,
            cues: Vec::new(),
            segments: whole
                .iter()
                .map(|unit| PgSegment {
                    pts: i64::try_from(unit.pts).unwrap_or(0),
                    dts: i64::try_from(unit.dts).unwrap_or(0),
                    data: unit.data.clone(),
                })
                .collect(),
        };
        let same = |units: &[EsUnit]| -> Vec<(u64, Vec<u8>)> {
            units
                .iter()
                .map(|unit| (unit.pts, unit.data.clone()))
                .collect()
        };
        assert_eq!(same(&pg_units(&passed, 720, 480, 900_000)?), same(&cut));
        assert_eq!(same(&pg_units(&passed, 720, 480, u64::MAX)?), same(&whole));
        Ok(())
    }

    /// M6.884: a subtitle's decoding starts before it is shown (the plane of 720 x 480 takes 972 ticks to clear, what
    /// is as small as this one to decode and to draw takes one each), not before the video does; what is shown and
    /// when stays; and its composition names the video's frame rate.
    #[test]
    fn subtitles_are_decoded_before_they_are_shown() -> Result<(), BdError> {
        let cue = |start: i64, end: i64| disccraft_dvd::SubtitleCue {
            start,
            end,
            bitmap: disccraft_menu::subtitle::CueBitmap {
                x: 10,
                y: 20,
                width: 4,
                height: 2,
                pixels: vec![1; 8],
            },
            colors: [[255; 4]; 3],
        };
        let second = 27_000_000;
        let drawn = SubtitleTrack {
            language: None,
            cues: vec![cue(0, second), cue(2 * second, 3 * second)],
            segments: Vec::new(),
        };
        let units = pg_units(&drawn, 720, 480, u64::MAX)?;
        let mut inputs = [super::EsInput {
            pid: super::PG_PID,
            kind: super::StreamKind::Pgs,
            units: units.clone(),
        }];
        super::time_subtitles(&mut inputs, 7, 0);
        let [input] = inputs;
        assert_eq!(input.units.len(), units.len());
        let compositions: Vec<(u64, u64, u8)> = input
            .units
            .iter()
            .filter(|unit| unit.data.first() == Some(&0x16))
            .map(|unit| (unit.dts, unit.pts, unit.data.get(7).copied().unwrap_or(0)))
            .collect();
        assert_eq!(
            compositions,
            [
                (0, 0, 0x70),
                (90_000 - 1, 90_000, 0x70),
                (180_000 - 973, 180_000, 0x70),
                (270_000 - 1, 270_000, 0x70),
            ]
        );
        assert!(input.units.iter().all(|unit| unit.dts <= unit.pts));
        Ok(())
    }

    /// M6.941: the subtitles of two files joined on a timeline, each with its own count, are counted through: the last set
    /// of the first and the first one of the second had the same number, which says that nothing has changed.
    #[test]
    fn joined_subtitles_are_counted_through() -> Result<(), BdError> {
        // Each composition's time, number, state and objects.
        let set = |pts: u64, number: u8, state: u8, objects: u8| {
            let mut data = vec![0x16, 0, 11, 2, 0xD0, 1, 0xE0, 0x10, 0, number];
            data.extend([state, 0, 0, objects]);
            data.extend([0, 0, 0, 0, 0, 10, 0, 10].repeat(usize::from(objects)));
            EsUnit {
                pts,
                dts: pts,
                data,
                random_access: false,
            }
        };
        let units = vec![
            set(90_000, 0, 0x80, 1),
            // What is shown again, for a player that starts here: the same number.
            set(135_000, 0, 0x40, 1),
            set(180_000, 1, 0x00, 0),
            // The second file.
            set(270_000, 1, 0x80, 1),
            set(360_000, 2, 0x00, 0),
        ];
        let mut inputs = [super::EsInput {
            pid: super::PG_PID,
            kind: super::StreamKind::Pgs,
            units,
        }];
        super::time_subtitles(&mut inputs, 4, 0);
        let numbers: Vec<u8> = inputs[0].units.iter().map(|unit| unit.data[9]).collect();
        assert_eq!(numbers, [0, 0, 1, 2, 3]);

        // M6.805 had mended what the clip's own count did past 65,536 sets: it starts again.
        let mut many: Vec<Vec<u8>> = (0..65_538).map(|_| set(0, 7, 0x80, 1).data).collect();
        disccraft_pgs::number_compositions(&mut many);
        assert_eq!(many[65_535][8..10], [0xFF, 0xFF]);
        assert_eq!(many[65_537][8..10], [0, 1]);
        Ok(())
    }

    #[test]
    fn clip_name_formats() -> Result<(), BdError> {
        assert_eq!(clip_name(7)?, *b"00007");
        Ok(())
    }

    #[test]
    fn chapter_marks_are_absolute() -> Result<(), BdError> {
        let marks = chapter_marks(10, &[0, 600])?;
        assert_eq!(marks, vec![10, 11]);
        Ok(())
    }
}
