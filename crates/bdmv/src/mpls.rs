//! Movie PlayList (MPLS) files.
//!
//! This module implements the subset of `PLAYLIST/*.mpls` needed by DiscCraft:
//! sequential playlists with one clip per play item, entry marks, and (M6.585)
//! sub-paths of one sub-play item each, such as the interactive graphics menu
//! (a pop-up) that a title's playlist takes from a clip of its own.

use crate::{BdmvError, Reader, Stream, StreamCoding, VERSION, len_u32, patch_u32};

/// One play item: a span of one clip.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlayItem {
    /// Clip_Information_file_name, e.g. `*b"00001"`.
    pub clip: [u8; 5],
    /// Start time in 45 kHz units.
    pub in_time: u32,
    /// End time in 45 kHz units.
    pub out_time: u32,
    /// Streams selectable while the play item plays.
    pub streams: StnTable,
    /// Still at the end of the item: 0 none, 1 for `still_time` seconds, 2 until the user acts (menus).
    pub still_mode: u8,
    /// Still time in seconds when `still_mode` is 1.
    pub still_time: u16,
}

/// Streams selectable while the play item plays (STN table).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StnTable {
    /// Primary video streams.
    pub video: Vec<Stream>,
    /// Primary audio streams.
    pub audio: Vec<Stream>,
    /// Primary presentation graphics streams.
    pub pg: Vec<Stream>,
    /// Primary interactive graphics streams.
    pub ig: Vec<Stream>,
    /// The sub-path whose clip (its first sub-play item) carries the IG streams, instead of the play item's own
    /// clip (M6.585: a pop-up menu preloaded from a clip of its own, as Encore writes it).
    pub ig_sub_path: Option<u8>,
}

/// A sub-path type: an interactive graphics presentation menu (a sub-path's IG, preloaded before the main path
/// plays).
pub const SUB_PATH_IG_MENU: u8 = 3;

/// A sub-path: clips played beside the main path (M6.585).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SubPath {
    /// SubPath_type, for example [`SUB_PATH_IG_MENU`].
    pub kind: u8,
    /// Its sub-play items.
    pub items: Vec<SubPlayItem>,
}

/// A span of a sub-path's clip.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SubPlayItem {
    /// Clip_Information_file_name.
    pub clip: [u8; 5],
    /// Start time in 45 kHz units (on the sub clip's own time line).
    pub in_time: u32,
    /// End time in 45 kHz units.
    pub out_time: u32,
    /// The play item of the main path it is synchronised with.
    pub sync_play_item: u16,
    /// The time on that play item it starts at, in 45 kHz units.
    pub sync_start: u32,
}

/// Entry mark (chapter).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlayListMark {
    /// Zero-based index of the referenced play item.
    pub play_item: u16,
    /// Mark time stamp in 45 kHz units.
    pub time: u32,
}

/// How a playlist plays its play items (the AppInfoPlayList's playback type and count).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Playback {
    /// In order (playback type 1).
    #[default]
    Sequential,
    /// `count` play items picked at random, each time (playback type 2).
    Random {
        /// How many play items play.
        count: u16,
    },
    /// `count` play items in a random order, each once (playback type 3).
    Shuffle {
        /// How many play items play.
        count: u16,
    },
}

impl Playback {
    /// The playback type and count fields.
    fn fields(self) -> (u8, u16) {
        match self {
            Self::Sequential => (1, 0),
            Self::Random { count } => (2, count),
            Self::Shuffle { count } => (3, count),
        }
    }

    fn from_fields(kind: u8, count: u16) -> Self {
        match kind {
            2 => Self::Random { count },
            3 => Self::Shuffle { count },
            _ => Self::Sequential,
        }
    }
}

/// A whole playlist.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlayList {
    /// Play items in playback order.
    pub items: Vec<PlayItem>,
    /// Entry marks.
    pub marks: Vec<PlayListMark>,
    /// The user operations prohibited while the playlist plays (the AppInfoPlayList's UO mask table: bit 63 is
    /// MenuCall, bit 62 TitleSearch, and so on; see `disccraft_bd`).
    pub uo_mask: u64,
    /// In order, random or shuffle.
    pub playback: Playback,
    /// Sub-paths (M6.585).
    pub sub_paths: Vec<SubPath>,
}

/// Write a playlist file.
pub fn write_mpls(playlist: &PlayList) -> Result<Vec<u8>, BdmvError> {
    let mut buf = Vec::new();
    write_header(&mut buf)?;

    write_app_info(&mut buf, playlist.uo_mask, playlist.playback)?;

    let playlist_addr = len_u32(buf.len())?;
    patch_u32(&mut buf, 8, playlist_addr)?;

    write_play_list(&mut buf, &playlist.items, &playlist.sub_paths)?;

    let marks_addr = len_u32(buf.len())?;
    patch_u32(&mut buf, 12, marks_addr)?;

    write_marks(&mut buf, &playlist.marks)?;
    Ok(buf)
}

/// Keep the prepared UHD stream and enhancement-layer descriptors while authoring chapter marks
/// and an optional DiscCraft pop-up. The prepared title is a single, whole clip numbered 00001.
pub fn write_uhd_title(playlist: &PlayList, template: &[u8]) -> Result<Vec<u8>, BdmvError> {
    let bad = || BdmvError("invalid prepared UHD title playlist".to_owned());
    let outline = crate::outline::read_outline(template)?;
    let [item] = playlist.items.as_slice() else {
        return Err(bad());
    };
    let [source] = outline.items.as_slice() else {
        return Err(bad());
    };
    if outline.version != "0300"
        || source.clip.as_bytes() != item.clip
        || source.in_time != item.in_time
        || source.out_time != item.out_time
        || source.multi_angle
        || outline.sub_paths.len() > 1
    {
        return Err(bad());
    }

    let mut header = Reader::at(template, 8);
    let list_addr = usize_from_u32(header.u32()?)?;
    let mark_addr = usize_from_u32(header.u32()?)?;
    let extension_addr = usize_from_u32(header.u32()?)?;
    let mut list = Reader::at(template, list_addr);
    list.skip(10)?;
    let item_len = usize::from(list.u16()?);
    let mut body = list.bytes(item_len)?.to_vec();
    let mut stn = Reader::at(&body, 32);
    let stn_len = usize::from(stn.u16()?);
    let counts = stn.bytes(14)?;
    if stn_len + 34 != item_len || counts[5..9] != [0, 0, 0, 0] {
        return Err(bad());
    }
    let streams = counts[2..5]
        .iter()
        .map(|count| usize::from(*count))
        .sum::<usize>();
    if item.streams.ig.len() > 1 || item.streams.ig.len() != playlist.sub_paths.len() {
        return Err(bad());
    }
    if let Some(stream) = item.streams.ig.first() {
        // The enhancement entry comes after the primary stream entries, including our menu's IG.
        let prefix_len = 34 + 14;
        let mut entries = Reader::at(&body, prefix_len);
        let mut offset = prefix_len;
        for _ in 0..streams {
            for _ in 0..2 {
                let len = usize::from(entries.u8()?);
                entries.skip(len)?;
                offset += len + 1;
            }
        }
        let mut ig = Vec::new();
        write_sub_path_stream(&mut ig, stream, count_u8(outline.sub_paths.len())?)?;
        let new_len = u16::try_from(stn_len + ig.len()).map_err(|_| bad())?;
        body[32..34].copy_from_slice(&new_len.to_be_bytes());
        body[39] = 1;
        body.splice(offset..offset, ig);
    }
    body[20..28].copy_from_slice(&playlist.uo_mask.to_be_bytes());

    let source_subpaths_at = list_addr + 12 + item_len;
    let source_subpaths = template
        .get(source_subpaths_at..mark_addr)
        .ok_or_else(bad)?;
    let mut out = template.get(..list_addr).ok_or_else(bad)?.to_vec();
    out.get_mut(48..56)
        .ok_or_else(bad)?
        .copy_from_slice(&playlist.uo_mask.to_be_bytes());
    let mut list = Vec::new();
    list.extend_from_slice(&[
        0,
        0,
        0,
        1,
        0,
        count_u8(outline.sub_paths.len() + playlist.sub_paths.len())?,
    ]);
    list.extend_from_slice(&u16::try_from(body.len()).map_err(|_| bad())?.to_be_bytes());
    list.extend_from_slice(&body);
    list.extend_from_slice(source_subpaths);
    for sub_path in &playlist.sub_paths {
        write_sub_path(&mut list, sub_path)?;
    }
    out.extend_from_slice(&len_u32(list.len())?.to_be_bytes());
    out.extend_from_slice(&list);
    let mark_at = len_u32(out.len())?;
    patch_u32(&mut out, 12, mark_at)?;
    write_marks(&mut out, &playlist.marks)?;
    if extension_addr != 0 {
        if extension_addr <= mark_addr {
            return Err(bad());
        }
        let ext_at = len_u32(out.len())?;
        patch_u32(&mut out, 16, ext_at)?;
        out.extend_from_slice(template.get(extension_addr..).ok_or_else(bad)?);
    }
    Ok(out)
}

/// Read a playlist file written by [`write_mpls`].
pub fn read_mpls(data: &[u8]) -> Result<PlayList, BdmvError> {
    let mut r = Reader::at(data, 0);
    r.skip(4)?;
    r.skip(4)?;

    let playlist_addr = r.u32()?;
    let marks_addr = r.u32()?;
    let _ext_addr = r.u32()?;
    r.skip(20)?;

    let app_len = usize_from_u32(r.u32()?)?;
    // Reserved, playback type, playback count, then the UO mask table.
    let head = r.u32()?;
    let kind = u8::try_from((head >> 16) & 0xFF).unwrap_or(1);
    let count = u16::try_from(head & 0xFFFF).unwrap_or(0);
    let uo_mask = (u64::from(r.u32()?) << 32) | u64::from(r.u32()?);
    r.skip(app_len.saturating_sub(12))?;

    let (items, sub_paths) = read_playlist(data, playlist_addr)?;
    let marks = read_marks(data, marks_addr)?;
    Ok(PlayList {
        items,
        marks,
        uo_mask,
        playback: Playback::from_fields(kind, count),
        sub_paths,
    })
}

fn write_header(buf: &mut Vec<u8>) -> Result<(), BdmvError> {
    buf.extend_from_slice(b"MPLS");
    buf.extend_from_slice(VERSION);
    buf.extend_from_slice(&[0; 4]);
    buf.extend_from_slice(&[0; 4]);
    buf.extend_from_slice(&[0; 4]);
    buf.extend_from_slice(&[0; 20]);
    Ok(())
}

/// The AppInfoPlayList's flags (random access, audio mix application, lossless may bypass mixer; the BluRay wiki's
/// MPLS page): the audio mix application flag set, as Encore writes it on every playlist (M6.625). It says the
/// playlist's sound is meant to have the menus' sounds mixed into it. A tester saw a title stop for a moment in
/// PowerDVD when its pop-up menu opened, where Encore's disc of the same project plays on; the pop-up itself (its IG
/// clip, sub-path and composition) is built as Encore's, and this flag was the difference left (a player told nothing
/// may change its sound's way out when a menu comes up over the title).
pub const APP_INFO_FLAGS: u16 = 0x4000;

fn write_app_info(buf: &mut Vec<u8>, uo_mask: u64, playback: Playback) -> Result<(), BdmvError> {
    let (kind, count) = playback.fields();
    let mut body = Vec::new();
    body.push(0);
    body.push(kind);
    body.extend_from_slice(&count.to_be_bytes());
    body.extend_from_slice(&uo_mask.to_be_bytes());
    body.extend_from_slice(&APP_INFO_FLAGS.to_be_bytes());

    let len = len_u32(body.len())?;
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(&body);
    Ok(())
}

fn write_play_list(
    buf: &mut Vec<u8>,
    items: &[PlayItem],
    sub_paths: &[SubPath],
) -> Result<(), BdmvError> {
    let mut body = Vec::new();
    body.extend_from_slice(&[0; 2]);

    let n_items =
        u16::try_from(items.len()).map_err(|_| BdmvError("too many play items".to_string()))?;
    body.extend_from_slice(&n_items.to_be_bytes());
    let n_sub_paths =
        u16::try_from(sub_paths.len()).map_err(|_| BdmvError("too many sub-paths".to_string()))?;
    body.extend_from_slice(&n_sub_paths.to_be_bytes());

    for item in items {
        write_play_item(&mut body, item)?;
    }
    for sub_path in sub_paths {
        write_sub_path(&mut body, sub_path)?;
    }

    let len = len_u32(body.len())?;
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(&body);
    Ok(())
}

/// SubPath(): its length (32 bits), a reserved byte, the type, 15 reserved bits and is_repeat_SubPath (0: played
/// once), a reserved byte, the number of sub-play items, then each SubPlayItem(): its length (16 bits), the clip's
/// name and codec identifier, 27 reserved bits, connection_condition (4 bits, 1 as a title's play item) and
/// is_multi_Clip_entries (0), ref_to_STC_id, IN and OUT times, sync_PlayItem_id and sync_start_PTS_of_PlayItem. The
/// same layout as Encore's pop-up sub-path (`00 03 00 00 00 01`, a 28-byte item).
fn write_sub_path(buf: &mut Vec<u8>, sub_path: &SubPath) -> Result<(), BdmvError> {
    let mut body = vec![0, sub_path.kind, 0, 0, 0];
    body.push(count_u8(sub_path.items.len())?);
    for item in &sub_path.items {
        let mut entry = Vec::new();
        entry.extend_from_slice(&item.clip);
        entry.extend_from_slice(b"M2TS");
        entry.extend_from_slice(&[0, 0, 0, 0x02]);
        entry.push(0);
        entry.extend_from_slice(&item.in_time.to_be_bytes());
        entry.extend_from_slice(&item.out_time.to_be_bytes());
        entry.extend_from_slice(&item.sync_play_item.to_be_bytes());
        entry.extend_from_slice(&item.sync_start.to_be_bytes());
        let len = u16::try_from(entry.len())
            .map_err(|_| BdmvError("sub-play item too large".to_string()))?;
        body.extend_from_slice(&len.to_be_bytes());
        body.extend_from_slice(&entry);
    }
    let len = len_u32(body.len())?;
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(&body);
    Ok(())
}

fn write_play_item(buf: &mut Vec<u8>, item: &PlayItem) -> Result<(), BdmvError> {
    let mut body = Vec::new();
    body.extend_from_slice(&item.clip);
    body.extend_from_slice(b"M2TS");

    // 11 reserved bits, 1 IsMultiAngle bit, 4 ConnectionCondition bits.
    body.extend_from_slice(&0x0001u16.to_be_bytes());
    body.push(0);
    body.extend_from_slice(&item.in_time.to_be_bytes());
    body.extend_from_slice(&item.out_time.to_be_bytes());
    // UO mask, then random access flag (0), still mode and still time.
    body.extend_from_slice(&[0; 8]);
    body.push(0);
    body.push(item.still_mode);
    let still_time = if item.still_mode == 1 {
        item.still_time
    } else {
        0
    };
    body.extend_from_slice(&still_time.to_be_bytes());

    write_stn_table(&mut body, &item.streams)?;

    let len =
        u16::try_from(body.len()).map_err(|_| BdmvError("play item too large".to_string()))?;
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(&body);
    Ok(())
}

fn write_stn_table(buf: &mut Vec<u8>, streams: &StnTable) -> Result<(), BdmvError> {
    let mut body = Vec::new();
    body.extend_from_slice(&[0; 2]);

    body.push(count_u8(streams.video.len())?);
    body.push(count_u8(streams.audio.len())?);
    body.push(count_u8(streams.pg.len())?);
    body.push(count_u8(streams.ig.len())?);
    body.extend_from_slice(&[0; 4]);
    body.extend_from_slice(&[0; 4]);

    for stream in &streams.video {
        write_stream(&mut body, stream)?;
    }
    for stream in &streams.audio {
        write_stream(&mut body, stream)?;
    }
    for stream in &streams.pg {
        write_stream(&mut body, stream)?;
    }
    for stream in &streams.ig {
        match streams.ig_sub_path {
            Some(sub_path) => write_sub_path_stream(&mut body, stream, sub_path)?,
            None => write_stream(&mut body, stream)?,
        }
    }

    let len =
        u16::try_from(body.len()).map_err(|_| BdmvError("STN table too large".to_string()))?;
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(&body);
    Ok(())
}

fn write_stream(buf: &mut Vec<u8>, stream: &Stream) -> Result<(), BdmvError> {
    buf.push(9);
    buf.push(1);
    buf.extend_from_slice(&stream.pid.to_be_bytes());
    buf.extend_from_slice(&[0; 6]);

    write_stream_attributes(buf, &stream.coding)?;
    Ok(())
}

/// A stream entry of type 2 (a stream of a sub-path's clip): ref_to_SubPath_id, ref_to_subClip_entry_id (0, the
/// first), the PID and four reserved bytes (nine bytes, as a type 1 entry), as Encore lists its pop-up's IG.
fn write_sub_path_stream(
    buf: &mut Vec<u8>,
    stream: &Stream,
    sub_path: u8,
) -> Result<(), BdmvError> {
    buf.push(9);
    buf.push(2);
    buf.push(sub_path);
    buf.push(0);
    buf.extend_from_slice(&stream.pid.to_be_bytes());
    buf.extend_from_slice(&[0; 4]);

    write_stream_attributes(buf, &stream.coding)?;
    Ok(())
}

fn write_stream_attributes(buf: &mut Vec<u8>, coding: &StreamCoding) -> Result<(), BdmvError> {
    buf.push(5);
    buf.push(coding.coding_type());

    match coding {
        StreamCoding::Mpeg2Video {
            video_format,
            frame_rate,
            aspect,
        }
        | StreamCoding::H264Video {
            video_format,
            frame_rate,
            aspect,
        } => {
            buf.push(pack_nibble_pair(*video_format, *frame_rate)?);
            // The aspect is not part of a playlist's video attributes (it is in the clip information): the
            // three bytes behind are reserved and stay 0. (Until M11.9 the aspect was kept in the first of
            // them so the value read back; a reader that checks reserved fields would not take the playlist.)
            let _ = aspect;
            buf.extend_from_slice(&[0; 3]);
        }
        StreamCoding::Lpcm {
            audio_format,
            sample_rate,
            language,
        }
        | StreamCoding::Ac3 {
            audio_format,
            sample_rate,
            language,
        }
        | StreamCoding::Dts {
            audio_format,
            sample_rate,
            language,
        } => {
            buf.push(pack_nibble_pair(*audio_format, *sample_rate)?);
            buf.extend_from_slice(language);
        }
        StreamCoding::Pgs { language } | StreamCoding::Igs { language } => {
            buf.extend_from_slice(language);
            buf.push(0);
        }
    }

    Ok(())
}

fn write_marks(buf: &mut Vec<u8>, marks: &[PlayListMark]) -> Result<(), BdmvError> {
    let mut body = Vec::new();
    let n_marks =
        u16::try_from(marks.len()).map_err(|_| BdmvError("too many marks".to_string()))?;
    body.extend_from_slice(&n_marks.to_be_bytes());

    for mark in marks {
        body.push(0);
        body.push(1);
        body.extend_from_slice(&mark.play_item.to_be_bytes());
        body.extend_from_slice(&mark.time.to_be_bytes());
        body.extend_from_slice(&0xFFFFu16.to_be_bytes());
        body.extend_from_slice(&0u32.to_be_bytes());
    }

    let len = len_u32(body.len())?;
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(&body);
    Ok(())
}

fn read_playlist(data: &[u8], addr: u32) -> Result<(Vec<PlayItem>, Vec<SubPath>), BdmvError> {
    let mut r = Reader::at(data, usize_from_u32(addr)?);
    let _len = r.u32()?;
    r.skip(2)?;

    let n_items = r.u16()?;
    let n_subpaths = r.u16()?;

    let mut items = Vec::new();
    for _ in 0..u32::from(n_items) {
        items.push(read_play_item(&mut r)?);
    }
    let mut sub_paths = Vec::new();
    for _ in 0..u32::from(n_subpaths) {
        sub_paths.push(read_sub_path(&mut r)?);
    }
    Ok((items, sub_paths))
}

/// A sub-path as [`write_sub_path`] writes it (sub-play items of one clip each).
fn read_sub_path(r: &mut Reader<'_>) -> Result<SubPath, BdmvError> {
    let _len = r.u32()?;
    r.skip(1)?;
    let kind = r.u8()?;
    r.skip(3)?;
    let count = r.u8()?;
    let mut items = Vec::new();
    for _ in 0..count {
        let _len = r.u16()?;
        let clip = read_clip_name(r)?;
        r.skip(4)?;
        let flags = r.u32()?;
        if flags & 1 != 0 {
            return Err(BdmvError(
                "sub-play items of several clips are not supported".to_string(),
            ));
        }
        r.skip(1)?;
        let in_time = r.u32()?;
        let out_time = r.u32()?;
        let sync_play_item = r.u16()?;
        let sync_start = r.u32()?;
        items.push(SubPlayItem {
            clip,
            in_time,
            out_time,
            sync_play_item,
            sync_start,
        });
    }
    Ok(SubPath { kind, items })
}

fn read_play_item(r: &mut Reader<'_>) -> Result<PlayItem, BdmvError> {
    let _len = r.u16()?;
    let clip = read_clip_name(r)?;
    r.skip(4)?;

    let flags = r.u16()?;
    if (flags >> 4) & 1 != 0 {
        return Err(BdmvError(
            "multi-angle play items are not supported".to_string(),
        ));
    }

    r.skip(1)?;
    let in_time = r.u32()?;
    let out_time = r.u32()?;
    r.skip(8)?;
    r.skip(1)?;
    let still_mode = r.u8()?;
    let still_time = r.u16()?;

    let streams = read_stn_table(r)?;
    Ok(PlayItem {
        clip,
        in_time,
        out_time,
        streams,
        still_mode,
        still_time,
    })
}

fn read_stn_table(r: &mut Reader<'_>) -> Result<StnTable, BdmvError> {
    let _len = r.u16()?;
    r.skip(2)?;

    let n_video = r.u8()?;
    let n_audio = r.u8()?;
    let n_pg = r.u8()?;
    let n_ig = r.u8()?;
    let n_sec_audio = r.u8()?;
    let n_sec_video = r.u8()?;
    let n_pip_pg = r.u8()?;
    let n_dv = r.u8()?;

    if n_sec_audio != 0 || n_sec_video != 0 || n_pip_pg != 0 || n_dv != 0 {
        return Err(BdmvError("secondary streams are not supported".to_string()));
    }

    r.skip(4)?;

    let mut video = Vec::new();
    let mut audio = Vec::new();
    let mut pg = Vec::new();
    let mut ig = Vec::new();

    for _ in 0..u32::from(n_video) {
        video.push(read_stream(r)?);
    }
    for _ in 0..u32::from(n_audio) {
        audio.push(read_stream(r)?);
    }
    for _ in 0..u32::from(n_pg) {
        pg.push(read_stream(r)?);
    }
    let mut ig_sub_path = None;
    for _ in 0..u32::from(n_ig) {
        let (stream, sub_path) = read_any_stream(r)?;
        ig_sub_path = ig_sub_path.or(sub_path);
        ig.push(stream);
    }

    Ok(StnTable {
        video,
        audio,
        pg,
        ig,
        ig_sub_path,
    })
}

/// A stream entry of type 1 (the play item's clip) or 2 (a sub-path's clip, with that sub-path's id).
fn read_any_stream(r: &mut Reader<'_>) -> Result<(Stream, Option<u8>), BdmvError> {
    let entry_len = r.u8()?;
    if entry_len != 9 {
        return Err(BdmvError("unexpected StreamEntry length".to_string()));
    }
    let (pid, sub_path) = match r.u8()? {
        1 => {
            let pid = r.u16()?;
            r.skip(6)?;
            (pid, None)
        }
        2 => {
            let sub_path = r.u8()?;
            let _sub_clip = r.u8()?;
            let pid = r.u16()?;
            r.skip(4)?;
            (pid, Some(sub_path))
        }
        _ => return Err(BdmvError("unsupported StreamEntry type".to_string())),
    };
    let attr_len = r.u8()?;
    if attr_len != 5 {
        return Err(BdmvError("unexpected StreamAttributes length".to_string()));
    }
    let coding_type = r.u8()?;
    let coding = read_stream_attributes(r, coding_type)?;
    Ok((Stream { pid, coding }, sub_path))
}

fn read_stream(r: &mut Reader<'_>) -> Result<Stream, BdmvError> {
    let entry_len = r.u8()?;
    if entry_len != 9 {
        return Err(BdmvError("unexpected StreamEntry length".to_string()));
    }

    let stream_type = r.u8()?;
    if stream_type != 1 {
        return Err(BdmvError("unsupported StreamEntry type".to_string()));
    }

    let pid = r.u16()?;
    r.skip(6)?;

    let attr_len = r.u8()?;
    if attr_len != 5 {
        return Err(BdmvError("unexpected StreamAttributes length".to_string()));
    }

    let coding_type = r.u8()?;
    let coding = read_stream_attributes(r, coding_type)?;
    Ok(Stream { pid, coding })
}

fn read_stream_attributes(r: &mut Reader<'_>, coding_type: u8) -> Result<StreamCoding, BdmvError> {
    match coding_type {
        0x02 => {
            let b0 = r.u8()?;
            let b1 = r.u8()?;
            r.skip(2)?;
            Ok(StreamCoding::Mpeg2Video {
                video_format: b0 >> 4,
                frame_rate: b0 & 0x0F,
                aspect: b1 >> 4,
            })
        }
        0x1B => {
            let b0 = r.u8()?;
            let b1 = r.u8()?;
            r.skip(2)?;
            Ok(StreamCoding::H264Video {
                video_format: b0 >> 4,
                frame_rate: b0 & 0x0F,
                aspect: b1 >> 4,
            })
        }
        0x80 => {
            let b = r.u8()?;
            let language = read_lang(r)?;
            Ok(StreamCoding::Lpcm {
                audio_format: b >> 4,
                sample_rate: b & 0x0F,
                language,
            })
        }
        0x81 => {
            let b = r.u8()?;
            let language = read_lang(r)?;
            Ok(StreamCoding::Ac3 {
                audio_format: b >> 4,
                sample_rate: b & 0x0F,
                language,
            })
        }
        0x82 => {
            let b = r.u8()?;
            let language = read_lang(r)?;
            Ok(StreamCoding::Dts {
                audio_format: b >> 4,
                sample_rate: b & 0x0F,
                language,
            })
        }
        0x90 => {
            let language = read_lang(r)?;
            r.skip(1)?;
            Ok(StreamCoding::Pgs { language })
        }
        0x91 => {
            let language = read_lang(r)?;
            r.skip(1)?;
            Ok(StreamCoding::Igs { language })
        }
        _ => Err(BdmvError("unsupported stream coding type".to_string())),
    }
}

fn read_marks(data: &[u8], addr: u32) -> Result<Vec<PlayListMark>, BdmvError> {
    let mut r = Reader::at(data, usize_from_u32(addr)?);
    let _len = r.u32()?;
    let n_marks = r.u16()?;

    let mut marks = Vec::new();
    for _ in 0..u32::from(n_marks) {
        r.skip(1)?;
        let mark_type = r.u8()?;
        if mark_type != 1 {
            return Err(BdmvError("unsupported mark type".to_string()));
        }

        let play_item = r.u16()?;
        let time = r.u32()?;
        r.skip(6)?;
        marks.push(PlayListMark { play_item, time });
    }

    Ok(marks)
}

fn read_clip_name(r: &mut Reader<'_>) -> Result<[u8; 5], BdmvError> {
    r.bytes(5)?
        .try_into()
        .map_err(|_| BdmvError("clip name truncated".to_string()))
}

fn read_lang(r: &mut Reader<'_>) -> Result<[u8; 3], BdmvError> {
    r.bytes(3)?
        .try_into()
        .map_err(|_| BdmvError("language code truncated".to_string()))
}

fn count_u8(len: usize) -> Result<u8, BdmvError> {
    u8::try_from(len).map_err(|_| BdmvError("stream count too large".to_string()))
}

fn pack_nibble_pair(high: u8, low: u8) -> Result<u8, BdmvError> {
    let value = (u32::from(high) << 4) | u32::from(low);
    u8::try_from(value).map_err(|_| BdmvError("4-bit field overflow".to_string()))
}

fn usize_from_u32(value: u32) -> Result<usize, BdmvError> {
    usize::try_from(value).map_err(|_| BdmvError("address out of range".to_string()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::{Stream, StreamCoding};

    fn sample_playlist() -> PlayList {
        let streams = StnTable {
            ig_sub_path: None,
            video: vec![Stream {
                pid: 0x1011,
                coding: StreamCoding::Mpeg2Video {
                    video_format: 1,
                    frame_rate: 4,
                    aspect: 2,
                },
            }],
            audio: vec![Stream {
                pid: 0x1100,
                coding: StreamCoding::Lpcm {
                    audio_format: 3,
                    sample_rate: 1,
                    language: *b"jpn",
                },
            }],
            pg: vec![Stream {
                pid: 0x1200,
                coding: StreamCoding::Pgs { language: *b"eng" },
            }],
            ig: vec![],
        };

        PlayList {
            sub_paths: Vec::new(),
            items: vec![PlayItem {
                clip: *b"00001",
                in_time: 0,
                out_time: 45_000,
                streams,
                still_mode: 0,
                still_time: 0,
            }],
            marks: vec![
                PlayListMark {
                    play_item: 0,
                    time: 0,
                },
                PlayListMark {
                    play_item: 0,
                    time: 15_000,
                },
                PlayListMark {
                    play_item: 0,
                    time: 30_000,
                },
            ],
            // MenuCall and ChapterSearch prohibited.
            uo_mask: (1 << 63) | (1 << 61),
            playback: Playback::Shuffle { count: 1 },
        }
    }

    /// M6.625: every playlist's AppInfoPlayList has the audio mix application flag set, as Encore's do: after the
    /// header (40 bytes), the AppInfo's length (4), a reserved byte, the playback type, the count (2) and the UO
    /// mask (8).
    #[test]
    fn the_app_info_says_the_sound_is_mixed_with_menu_sounds() {
        let bytes = write_mpls(&sample_playlist()).unwrap();
        let flags = 40 + 4 + 1 + 1 + 2 + 8;
        assert_eq!(&bytes[flags..flags + 2], &[0x40, 0x00]);
        assert_eq!(APP_INFO_FLAGS, 0x4000);
    }

    #[test]
    fn uhd_title_keeps_hdr10_plus_when_altering_chapters_and_adding_a_popup()
    -> Result<(), BdmvError> {
        let mut template = sample_playlist();
        template.items.truncate(1);
        template.sub_paths.clear();
        let item = &mut template.items[0];
        item.streams.audio.clear();
        item.streams.pg.clear();
        item.streams.ig.clear();
        item.streams.video = vec![Stream {
            pid: 0x1011,
            coding: StreamCoding::H264Video {
                video_format: 8,
                frame_rate: 1,
                aspect: 1,
            },
        }];
        template.marks.clear();
        let mut original = write_mpls(&template)?;
        // Change just the synthetic video entry to HEVC/HDR10+ and use the UHD playlist version.
        original[4..8].copy_from_slice(b"0300");
        let playlist_at = usize_from_u32(Reader::at(&original, 8).u32()?)?;
        let coding_at = playlist_at + 12 + 32 + 2 + 14 + 10 + 1;
        original[coding_at..coding_at + 5].copy_from_slice(&[0x24, 0x81, 0x12, 0x40, 0]);
        let extension = len_u32(original.len())?;
        patch_u32(&mut original, 16, extension)?;
        let metadata = [0, 0, 0, 0];
        original.extend_from_slice(&metadata);

        let time = template.items[0].in_time;
        template.marks.push(PlayListMark { play_item: 0, time });
        template.uo_mask = 1 << 63;
        template.items[0].streams.ig = vec![Stream {
            pid: 0x1400,
            coding: StreamCoding::Igs { language: *b"und" },
        }];
        template.sub_paths.push(SubPath {
            kind: SUB_PATH_IG_MENU,
            items: vec![SubPlayItem {
                clip: *b"00002",
                ..SubPlayItem::default()
            }],
        });

        let output = write_uhd_title(&template, &original)?;
        let outline = crate::outline::read_outline(&output)?;
        assert_eq!(
            outline.items[0]
                .video
                .and_then(|video| video.hdr10_plus_flag),
            Some(true)
        );
        assert_eq!(outline.marks[0].time, time);
        assert!(
            outline
                .sub_paths
                .iter()
                .any(|path| path.kind == SUB_PATH_IG_MENU && path.clip == "00002")
        );
        let extension_at = usize_from_u32(Reader::at(&output, 16).u32()?)?;
        assert_eq!(&output[extension_at..], &metadata);
        assert_eq!(&output[48..56], &template.uo_mask.to_be_bytes());
        Ok(())
    }

    #[test]
    fn round_trip() {
        let playlist = sample_playlist();
        let bytes = write_mpls(&playlist).unwrap();
        // The video's aspect is not in a playlist (M11.9: its reserved bytes are 0), so it reads back as 0.
        let mut read_back = playlist.clone();
        for stream in read_back
            .items
            .iter_mut()
            .flat_map(|item| item.streams.video.iter_mut())
        {
            if let StreamCoding::Mpeg2Video { aspect, .. }
            | StreamCoding::H264Video { aspect, .. } = &mut stream.coding
            {
                *aspect = 0;
            }
        }
        assert_eq!(read_mpls(&bytes).unwrap(), read_back);
        // The video attributes: length 5, MPEG-2, 480i at 29.97, and three reserved bytes of 0.
        let at = bytes
            .windows(3)
            .position(|window| window == [0x05, 0x02, 0x14])
            .unwrap();
        assert_eq!(&bytes[at..at + 6], &[0x05, 0x02, 0x14, 0, 0, 0]);
    }

    /// M6.348: a playlist lists a DTS stream with its attributes.
    #[test]
    fn a_dts_stream_reads_back() {
        let mut playlist = sample_playlist();
        playlist.items[0].streams.audio.push(Stream {
            pid: 0x1101,
            coding: StreamCoding::Dts {
                audio_format: 3,
                sample_rate: 1,
                language: *b"fra",
            },
        });
        let bytes = write_mpls(&playlist).unwrap();
        // (The video's aspect is not in a playlist: the audio streams are compared.)
        let read = read_mpls(&bytes).unwrap();
        assert_eq!(read.items[0].streams.audio, playlist.items[0].streams.audio);
    }

    #[test]
    fn header_and_playlist_length() {
        let bytes = write_mpls(&sample_playlist()).unwrap();
        assert_eq!(&bytes[0..8], b"MPLS0200");

        let playlist_addr = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let marks_addr = u32::from_be_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);

        let a = usize::try_from(playlist_addr).unwrap();
        let len = u32::from_be_bytes([bytes[a], bytes[a + 1], bytes[a + 2], bytes[a + 3]]);
        let expected = marks_addr
            .checked_sub(playlist_addr)
            .and_then(|v| v.checked_sub(4))
            .unwrap();

        assert_eq!(len, expected);
    }

    #[test]
    fn truncated_input_is_error() {
        let bytes = write_mpls(&sample_playlist()).unwrap();
        assert!(read_mpls(&bytes[..bytes.len() - 1]).is_err());
    }
}
