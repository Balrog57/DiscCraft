use std::convert::TryInto;
use std::io::{BufWriter, Write};
use std::path::Path;

use disccraft_bdmv::clpi::{self, ClipInfo};
use disccraft_bdmv::mpls::{PlayItem, StnTable};
use disccraft_bdmv::{Stream, StreamCoding};
use disccraft_dvd::{SubtitleTrack, TitleAudio, TitleStreams};
use disccraft_m2tsmux::{
    AUDIO_PID, EsInput, EsUnit, M2tsLayout, MuxConfig, PCR_PID, PG_PID, PMT_PID, StreamKind,
    VIDEO_PID,
};
use disccraft_project::DiscSettings;
use disccraft_psmux::es::{Ac3Frame, Ac3Stream, LpcmStream, PictureType, VideoStream};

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

/// A title clip with its elementary streams ready to multiplex (nothing written yet).
pub(crate) struct PreparedClip {
    number: u16,
    inputs: Vec<EsInput>,
    /// The HD video's units, read from its cache as the clip is written (its input holds only their times).
    video_reader: Option<crate::hd::HdReader>,
    /// Audio and PG streams (the video stream is separate).
    streams: Vec<Stream>,
    video_stream: Stream,
    presentation_start: u32,
    presentation_end: u32,
    marks: Vec<u32>,
}

impl PreparedClip {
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
        let video = self.inputs.iter().find(|input| {
            matches!(
                input.kind,
                disccraft_m2tsmux::StreamKind::Mpeg2Video
                    | disccraft_m2tsmux::StreamKind::H264Video
            )
        });
        let mut points: Vec<u32> = video
            .map(|input| {
                input
                    .units
                    .iter()
                    .filter(|unit| unit.random_access)
                    .filter_map(|unit| u32::try_from(unit.pts / 2).ok())
                    .collect()
            })
            .unwrap_or_default();
        points.sort_unstable();
        points
    }
}

/// Write one M2TS clip and its CLPI file (with `hd`, the title's HD video in place of its SD video).
pub(crate) fn write_clip(
    title: &TitleStreams,
    hd: Option<&HdTitle>,
    number: u16,
    settings: &DiscSettings,
    (stream_dir, clipinf_dir): (&Path, &Path),
) -> Result<BuiltClip, BdError> {
    let prepared = prepare_clip(title, hd, number, settings)?;
    write_prepared(prepared, stream_dir, clipinf_dir)
}

/// Assembles a title's streams and timing without writing anything.
pub(crate) fn prepare_clip(
    title: &TitleStreams,
    hd: Option<&HdTitle>,
    number: u16,
    settings: &DiscSettings,
) -> Result<PreparedClip, BdError> {
    let (presentation_start, presentation_end) = match hd {
        Some(hd) => hd_presentation_times(title, hd)?,
        None => presentation_times(title)?,
    };
    let (inputs, streams) = build_inputs(title, hd, number, settings.bd_reject_audio_tail)?;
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
    let marks = chapter_marks(presentation_start, &title.chapter_starts)?;
    let mut prepared = PreparedClip {
        number,
        inputs,
        video_reader: hd.map(HdTitle::reader).transpose()?,
        streams,
        video_stream,
        presentation_start,
        presentation_end,
        marks,
    };
    prepared.start_at_600()?;
    Ok(prepared)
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

/// Multiplexes a prepared clip and writes its M2TS and CLPI files.
pub(crate) fn write_prepared(
    prepared: PreparedClip,
    stream_dir: &Path,
    clipinf_dir: &Path,
) -> Result<BuiltClip, BdError> {
    let number = prepared.number;
    let m2ts_path = stream_dir.join(format!("{number:05}.m2ts"));
    let video: Option<&dyn disccraft_m2tsmux::UnitData> = prepared
        .video_reader
        .as_ref()
        .map(|reader| reader as &dyn disccraft_m2tsmux::UnitData);
    let (layout, m2ts_size) = write_m2ts_with(&m2ts_path, &prepared.inputs, video)?;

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
    Ok(built)
}

fn build_inputs(
    title: &TitleStreams,
    hd: Option<&HdTitle>,
    number: u16,
    reject_audio_tail: bool,
) -> Result<(Vec<EsInput>, Vec<Stream>), BdError> {
    let video = match hd {
        Some(hd) => EsInput {
            pid: VIDEO_PID,
            kind: crate::hd::kind_of(hd.codec),
            units: hd_units(title, hd)?,
        },
        None => EsInput {
            pid: VIDEO_PID,
            kind: StreamKind::Mpeg2Video,
            units: video_units(title)?,
        },
    };
    let (mut audio_inputs, mut streams) = audio_inputs(title)?;
    // The title is as long as its video: sound that goes on past the last HD picture is left off (an SD title's
    // was cut when it was loaded).
    if let Some(hd) = hd
        && let Some(last) = video.units.iter().map(|unit| unit.pts).max()
    {
        let end = last.saturating_add(u64::try_from(hd.frame_90k()).unwrap_or(0));
        finish_hd_audio(&mut audio_inputs, end, number, reject_audio_tail)?;
    }
    let (pg_inputs, pg_streams) = match hd {
        Some(hd) => pg_inputs(&hd.subtitles, (hd.width, hd.height))?,
        None => pg_inputs(
            &title.subtitles,
            (title.video.sequence.width, title.video.sequence.height),
        )?,
    };

    let mut inputs = vec![video];
    inputs.extend(audio_inputs);
    inputs.extend(pg_inputs);
    streams.extend(pg_streams);
    Ok((inputs, streams))
}

/// Whole-track audio must fit the title. Ordinary tracks may be trimmed unless strict mode is enabled.
fn finish_hd_audio(
    inputs: &mut [EsInput],
    end_90k: u64,
    title: u16,
    reject_audio_tail: bool,
) -> Result<(), BdError> {
    for (index, input) in inputs.iter_mut().enumerate() {
        let whole_track = matches!(input.kind, StreamKind::TrueHd | StreamKind::DtsHdMa);
        if reject_audio_tail || whole_track {
            let count = input
                .units
                .iter()
                .filter(|unit| unit.pts >= end_90k)
                .count();
            if count > 0 {
                let track = index.saturating_add(1);
                if whole_track {
                    return Err(BdError::Prepare(format!(
                        "title {title}, audio track {track}: dropping {count} encoded units at or beyond the end of the video would truncate the whole Blu-ray audio track"
                    )));
                }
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
/// video.
fn pg_inputs(
    subtitles: &[SubtitleTrack],
    (width, height): (u16, u16),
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
            units: pg_units(track, width, height)?,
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

/// Subtitle bitmaps → PGS display sets. Palette: 0 transparent, 1 white text, 2 black outline.
fn pg_units(track: &SubtitleTrack, width: u16, height: u16) -> Result<Vec<EsUnit>, BdError> {
    // A PGS file's own segments, as they are (one PES each).
    if !track.segments.is_empty() {
        return track
            .segments
            .iter()
            .map(|segment| {
                let time = |value: i64| {
                    u64::try_from(value).map_err(|_| invalid("subtitle before the title starts"))
                };
                Ok(EsUnit {
                    stream_id_extension: None,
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
        subtitles.push(disccraft_pgs::Subtitle {
            forced: false,
            start: to_90k(cue.start)?,
            end: to_90k(cue.end)?,
            x: cue.bitmap.x,
            y: cue.bitmap.y,
            width: cue.bitmap.width,
            height: cue.bitmap.height,
            pixels: cue.bitmap.pixels.clone(),
            palette: {
                let [[fr, fg, fb, fa], [sr, sg, sb, sa], [ar, ag, ab, aa]] = cue.colors;
                vec![
                    disccraft_pgs::rgba_to_entry(0, 0, 0, 0, 0),
                    disccraft_pgs::rgba_to_entry(1, fr, fg, fb, fa),
                    disccraft_pgs::rgba_to_entry(2, sr, sg, sb, sa),
                    disccraft_pgs::rgba_to_entry(3, ar, ag, ab, aa),
                ]
            },
        });
    }
    let segments = disccraft_pgs::encode_subtitles(&subtitles, width, height)
        .map_err(|e| BdError::Unsupported(format!("subtitles: {e}")))?;
    Ok(segments
        .into_iter()
        .map(|s| EsUnit {
            stream_id_extension: None,
            pts: s.pts,
            dts: s.dts,
            data: s.data,
            random_access: false,
        })
        .collect())
}

fn video_units(title: &TitleStreams) -> Result<Vec<EsUnit>, BdError> {
    picture_units(&title.video, &title.video_data)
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
            stream_id_extension: None,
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
    let mut units = Vec::new();

    for picture in video.pictures.iter() {
        let end = picture
            .offset
            .checked_add(picture.len)
            .ok_or_else(|| invalid("picture range overflow"))?;
        let data = video_data
            .get(picture.offset..end)
            .ok_or_else(|| invalid("picture data out of range"))?
            .to_vec();
        let pts = to_90k(picture.pts)?;
        let dts = to_90k(picture.dts)?;
        let random_access = matches!(picture.kind, PictureType::I) && picture.has_sequence_header;

        units.push(EsUnit {
            stream_id_extension: None,
            pts,
            dts,
            data,
            random_access,
        });
    }

    Ok(units)
}

fn audio_inputs(title: &TitleStreams) -> Result<(Vec<EsInput>, Vec<Stream>), BdError> {
    let start_pts = to_90k(title.first_pts)?;
    let mut inputs = Vec::new();
    let mut streams = Vec::new();

    for (index, audio) in title.audio.iter().enumerate() {
        let pid = audio_pid(index)?;

        match audio {
            TitleAudio::Lpcm { stream, language } => {
                let coding = lpcm_coding(stream, *language)?;
                // 24-bit samples come in a DVD's order: a Blu-ray's are one after another.
                let plain;
                let samples: &[u8] = if stream.bits == 24 {
                    plain = plain_24(&stream.data, stream.channels);
                    &plain
                } else {
                    &stream.data
                };
                let units = disccraft_m2tsmux::bd_lpcm_units_of(
                    samples,
                    stream.channels,
                    stream.channel_mask,
                    (stream.bits, stream.sample_rate),
                    start_pts,
                )
                .map_err(|error| BdError::Mux(error.to_string()))?;
                inputs.push(EsInput {
                    pid,
                    kind: StreamKind::Lpcm,
                    units,
                });
                streams.push(Stream { pid, coding });
            }
            TitleAudio::Ac3 {
                stream,
                data,
                language,
            } => {
                let coding = ac3_coding(stream, *language);
                let units = ac3_units(&stream.frames, data)?;
                inputs.push(EsInput {
                    pid,
                    kind: StreamKind::Ac3,
                    units,
                });
                streams.push(Stream { pid, coding });
            }
            // A DTS track goes on the disc as it is, frame by frame (M6.348).
            TitleAudio::Dts {
                stream,
                data,
                language,
            } => {
                let coding = dts_coding(stream, *language)?;
                let units = ac3_units(&stream.frames, data)?;
                inputs.push(EsInput {
                    pid,
                    kind: StreamKind::Dts,
                    units,
                });
                streams.push(Stream { pid, coding });
            }
            TitleAudio::BluRayHd { units, coding } => {
                let kind = match coding {
                    StreamCoding::TrueHd { .. } => StreamKind::TrueHd,
                    StreamCoding::DtsHdMa { .. } => StreamKind::DtsHdMa,
                    _ => return Err(invalid("invalid HD audio coding type")),
                };
                inputs.push(EsInput {
                    pid,
                    kind,
                    units: units.clone(),
                });
                streams.push(Stream {
                    pid,
                    coding: *coding,
                });
            }
            // MPEG audio is passed through only for a PAL DVD; a Blu-ray's is converted before it gets here.
            TitleAudio::Mp2 => {
                return Err(BdError::Unsupported(
                    "an MPEG audio track cannot be put on a Blu-ray disc as it is".to_string(),
                ));
            }
        }
    }

    Ok((inputs, streams))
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

fn ac3_units(frames: &[Ac3Frame], data: &[u8]) -> Result<Vec<EsUnit>, BdError> {
    let mut units = Vec::new();

    for frame in frames.iter() {
        let end = frame
            .offset
            .checked_add(frame.len)
            .ok_or_else(|| invalid("AC-3 frame range overflow"))?;
        let frame_data = data
            .get(frame.offset..end)
            .ok_or_else(|| invalid("AC-3 frame data out of range"))?
            .to_vec();
        let pts = to_90k(frame.pts)?;

        units.push(EsUnit {
            stream_id_extension: None,
            pts,
            dts: pts,
            data: frame_data,
            random_access: true,
        });
    }

    Ok(units)
}

/// 24-bit samples in a DVD's LPCM order (`LpcmStream::data`: for every two samples a channel, the two high bytes
/// of each sample, then the low byte of each) as plain big-endian samples one after another.
fn plain_24(data: &[u8], channels: u8) -> Vec<u8> {
    let samples = usize::from(channels.max(1)) * 2;
    let mut out = Vec::with_capacity(data.len());
    for group in data.chunks_exact(samples * 3) {
        let (high, low) = group.split_at(samples * 2);
        for (pair, low) in high.as_chunks::<2>().0.iter().zip(low) {
            out.extend_from_slice(pair);
            out.push(*low);
        }
    }
    out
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

pub(crate) fn write_m2ts(path: &Path, inputs: &[EsInput]) -> Result<(M2tsLayout, u64), BdError> {
    write_m2ts_with(path, inputs, None)
}

/// [`write_m2ts`], the first input's (the video's) units read from `video` when given.
fn write_m2ts_with(
    path: &Path,
    inputs: &[EsInput],
    video: Option<&dyn disccraft_m2tsmux::UnitData>,
) -> Result<(M2tsLayout, u64), BdError> {
    let file = std::fs::File::create(path).map_err(|error| io_error(path, error))?;
    let mut writer = BufWriter::new(file);
    // Progress panel ▸ Stop also ends a clip's multiplexing before its next unit (M6.340).
    let layout = disccraft_m2tsmux::mux_m2ts_stoppable(
        inputs,
        &[video],
        &MuxConfig::default(),
        disccraft_transcode::stop_requested,
        &mut writer,
    )
    .map_err(|error| {
        if disccraft_transcode::stop_requested() {
            BdError::Prepare(disccraft_transcode::STOPPED.to_string())
        } else {
            BdError::Mux(error.to_string())
        }
    })?;
    writer.flush().map_err(|error| io_error(path, error))?;

    if layout.late_packets > 0 {
        return Err(BdError::Mux(format!(
            "{} late packets",
            layout.late_packets
        )));
    }

    drop(writer);
    let size = std::fs::metadata(path)
        .map_err(|error| io_error(path, error))?
        .len();
    Ok((layout, size))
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
                    StreamCoding::Lpcm { .. }
                        | StreamCoding::Ac3 { .. }
                        | StreamCoding::Dts { .. }
                        | StreamCoding::TrueHd { .. }
                        | StreamCoding::DtsHdMa { .. }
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
                    stream_id_extension: None,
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

    #[test]
    fn whole_hd_audio_requires_all_units_within_video_even_in_normal_mode() {
        for kind in [StreamKind::TrueHd, StreamKind::DtsHdMa] {
            let mut tracks = [EsInput {
                kind,
                ..track(&[0, 999, 1000])
            }];
            let message = finish_hd_audio(&mut tracks, 1000, 7, false)
                .err()
                .map(|error| error.to_string())
                .unwrap_or_default();
            assert!(
                message.contains("would truncate the whole Blu-ray audio track"),
                "{message}"
            );
            assert_eq!(tracks[0].units.len(), 3);
            assert!(finish_hd_audio(&mut tracks, 1001, 7, false).is_ok());
            assert_eq!(tracks[0].units.len(), 3);
        }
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
