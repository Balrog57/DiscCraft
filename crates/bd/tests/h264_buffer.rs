//! M6.931: the H.264 DiscCraft encodes says on a Blu-ray how large a player's buffer has to be, when each picture is taken
//! out of it and when it is shown (the HRD parameters, the buffering period and the picture timing messages), in titles
//! and in menus, and is as it was encoded otherwise. What goes on a disc as it is gets nothing. Needs ffmpeg to make the
//! recording; skipped without.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_bd::{build_bdmv, build_bdmv_with};
use disccraft_project::{
    BdCodec, BdVideo, BlurayTranscode, DiscKind, Link, MenuBackground, Project, Tick, TranscodeMode,
};
use disccraft_test_support::{TempDir, ffmpeg};
use disccraft_transcode::h264_sps;
use disccraft_transcode::hd::{read_h264_index, write_h264_index};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The frames of the recording.
const FRAMES: usize = 45;
/// How long the buffer takes to fill (90 kHz): 30 Mbit at 40 Mbit/s.
const FILLED: u32 = 67_500;

/// 1.5 seconds of moving 1080i with the top field first, as MPEG-2 in a transport stream with AC-3.
fn recording(ffmpeg: &Path, dir: &TempDir) -> PathBuf {
    let video = dir.join("recording.ts");
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=1920x1080:rate=60000/1001,scroll=horizontal=0.01,tinterlace=mode=interleave_top,format=yuv420p")
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .args(["-t", "1.5", "-c:v", "mpeg2video", "-b:v", "35M", "-maxrate", "38M"])
        .args(["-bufsize", "9M", "-g", "15", "-bf", "2", "-flags", "+ildct+ilme"])
        .args(["-aspect", "16:9", "-c:a", "ac3", "-b:a", "192k", "-f", "mpegts"])
        .arg(&video)
        .status();
    assert!(made.is_ok_and(|status| status.success()));
    video
}

/// A 1080i 59.94 disc of `video`, as it is or (`encoded`) made H.264 anew.
fn disc(video: &Path, encoded: bool) -> Project {
    let mut p = Project::default();
    p.settings.kind = DiscKind::BluRay;
    p.settings.bd_video = BdVideo::Hd1080i59;
    p.settings.bd_codec = BdCodec::H264;
    let v = p.add_asset(video).unwrap();
    if encoded {
        p.assets.get_mut(&v).unwrap().bluray_transcode = Some(BlurayTranscode {
            kbps: 20_000,
            max_kbps: 30_000,
            preset: String::new(),
            quality: 5,
            mode: TranscodeMode::Vbr,
        });
    }
    let t = p.add_timeline(v, Some("Main".to_string())).unwrap();
    p.settings.first_play = Link::Timeline { id: t, chapter: 0 };
    p
}

/// The access units of the video of clip `name` on the disc in `out`.
fn units(out: &Path, name: &str) -> Vec<Vec<u8>> {
    let clip = std::fs::read(out.join("BDMV/STREAM").join(name)).unwrap();
    disccraft_m2tsmux::pes_payloads(&clip, 0x1011).unwrap()
}

/// The NAL units of `data` (Annex B), their header byte first.
fn nals(data: &[u8]) -> Vec<&[u8]> {
    let codes: Vec<usize> = data
        .windows(3)
        .enumerate()
        .filter(|(_, code)| *code == [0, 0, 1])
        .map(|(at, _)| at)
        .collect();
    codes
        .iter()
        .enumerate()
        .map(|(number, at)| {
            let end = codes.get(number + 1).copied().unwrap_or(data.len());
            let nal = data.get(at + 3..end).unwrap();
            match nal {
                // The next start code's first byte.
                [nal @ .., 0] if end < data.len() => nal,
                nal => nal,
            }
        })
        .collect()
}

fn kind(nal: &[u8]) -> u8 {
    nal.first().unwrap() & 0x1F
}

/// The bits `from..from + count` of the message in `nal` (without what keeps a start code out of it).
fn bits(nal: &[u8], from: usize, count: usize) -> u32 {
    let mut plain: Vec<u8> = Vec::new();
    let mut zeros = 0;
    for byte in nal {
        if zeros >= 2 && *byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if *byte == 0 { zeros + 1 } else { 0 };
        plain.push(*byte);
    }
    (from + 24..from + 24 + count).fold(0, |value, at| {
        value << 1 | u32::from(plain.get(at / 8).unwrap() >> (7 - at % 8) & 1)
    })
}

/// Checks what the access units `units` say, and gives how many of them are a frame's two fields.
fn check(units: &[Vec<u8>], name: &str) -> usize {
    let sps = h264_sps::first_in_annex_b(units.first().unwrap()).unwrap();
    assert_eq!(sps.pic_timing, Some((18, 18)), "{name}");
    let (mut pairs, mut period, mut last) = (0, 0, 0);
    let mut shown = Vec::new();
    for (number, unit) in units.iter().enumerate() {
        let nals = nals(unit);
        let first_slice = nals.iter().position(|nal| kind(nal) < 6).unwrap();
        let start = kind(nals.get(first_slice).unwrap()) == 5;
        let messages = |kind: u8| {
            let found = nals.iter().enumerate();
            found
                .filter(|(_, nal)| nal.starts_with(&[6, kind]))
                .map(|(at, nal)| (at, *nal))
                .collect::<Vec<_>>()
        };
        let periods = messages(0);
        assert_eq!(periods.len(), usize::from(start), "{name}: {number}");
        for (at, message) in periods {
            assert!(at < first_slice);
            // The delays of the NAL units, and of the slices alone.
            for from in [1, 65] {
                let (delay, offset) = (bits(message, from, 32), bits(message, from + 32, 32));
                assert!((1..=FILLED).contains(&delay), "{name}: {delay}");
                assert_eq!(delay + offset, FILLED, "{name}");
            }
        }
        // Taken out: a frame after the one before it, counted from the last period's start.
        let timings = messages(1);
        let removed = if number == 0 { 0 } else { last + 2 - period };
        let coded: Vec<(u32, u32, u32)> = timings
            .iter()
            .map(|(_, nal)| (bits(nal, 0, 18), bits(nal, 18, 18), bits(nal, 36, 4)))
            .collect();
        match *coded.as_slice() {
            // A frame, or its two fields, the top one shown first.
            [(taken, _, 3)] => assert_eq!(taken, removed, "{name}: {number}"),
            // (The second one is counted from the first when that starts a period.)
            [(first, _, 1), (second, _, 2)] => {
                let after = if start { 1 } else { removed + 1 };
                assert_eq!((first, second), (removed, after), "{name}: {number}");
                pairs += 1;
            }
            _ => panic!("{name}: {number}: {coded:?}"),
        }
        assert!(timings.first().unwrap().0 < first_slice);
        last = period + removed;
        shown.push(last + coded.first().unwrap().1);
        if start {
            period = last;
        }
        // DiscCraft reads the same order of the fields again.
        assert_eq!(
            h264_sps::top_field_first_in_annex_b(unit, &sps),
            Some(true),
            "{name}: {number}"
        );
    }
    // Shown one after the other.
    shown.sort_unstable();
    let first = *shown.first().unwrap();
    assert!(
        shown
            .iter()
            .zip((first..).step_by(2))
            .all(|(shown, even)| *shown == even),
        "{name}: {shown:?}"
    );
    pairs
}

#[test]
fn encoded_h264_says_what_buffer_it_needs() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-h264-buffer").unwrap();
    let mut p = disc(&recording(&ffmpeg, &dir), true);
    let video = p.assets.keys().next().copied().unwrap();
    let title = p.settings.first_play.clone();
    // A menu that stands still, and one that moves for a second.
    for (name, background) in [
        ("Still", None),
        (
            "Moving",
            Some(MenuBackground::Video {
                asset: video,
                seconds: 1,
                layers: None,
            }),
        ),
    ] {
        let menu = p.add_menu(Some(name.to_string())).unwrap();
        p.add_button(menu, "Play".to_string(), None, title.clone())
            .unwrap();
        if let Some(background) = background {
            p.menu_mut(menu).unwrap().background = background;
        }
    }
    let out = dir.join("encoded");
    let _ = build_bdmv(&p, &out).unwrap();

    let first = units(&out, "00001.m2ts");
    assert_eq!(first.len(), FRAMES);
    assert!(check(&first, "title") > FRAMES / 2);
    assert_eq!(check(&units(&out, "00002.m2ts"), "still menu"), 0);
    let moving = units(&out, "00003.m2ts");
    assert!((29..=31).contains(&moving.len()), "{}", moving.len());
    let _ = check(&moving, "moving menu");

    // All else is the encode's in the cache, which has none of it.
    let cached = std::fs::read_dir(out.join("disccraft-cache"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "h264"))
        .map(|path| std::fs::read(path).unwrap())
        .collect::<Vec<_>>();
    let coded = |data: &[u8]| {
        let kept = |nal: &&[u8]| kind(nal) != 7 && !matches!(nal, [6, 0 | 1, ..]);
        let nals = nals(data);
        nals.into_iter()
            .filter(kept)
            .map(<[u8]>::to_vec)
            .collect::<Vec<_>>()
    };
    let whole = coded(&first.concat());
    let own = cached.iter().find(|own| coded(own) == whole).unwrap();
    let sps = h264_sps::first_in_annex_b(own).unwrap();
    assert_eq!(sps.pic_timing, Some((0, 0)));

    // The title's clip goes on another disc as it is.
    let clip = dir.join("clip.m2ts");
    std::fs::copy(out.join("BDMV/STREAM/00001.m2ts"), &clip).unwrap();
    let again = dir.join("again");
    let _ = build_bdmv(&disc(&clip, false), &again).unwrap();
    assert!(units(&again, "00001.m2ts") == first);
}

/// M6.933: encodes in the cache from before NVIDIA's encoder was told to say nothing of the buffer: what it said (here: the
/// periods that start with the later groups of pictures are missing) is replaced, or taken out beside a clip that goes on
/// the disc as it is.
#[test]
fn what_an_encode_said_of_its_buffer_is_replaced() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-h264-card-buffer").unwrap();
    let mut p = disc(&recording(&ffmpeg, &dir), true);
    let cache = dir.join("cache");
    let build = |p: &Project, name: &str| {
        let out = dir.join(name);
        let _ = build_bdmv_with(p, &out, &cache, &mut |_, _| {}).unwrap();
        units(&out, "00001.m2ts")
    };
    let first = build(&p, "first");
    assert_eq!(first.len(), FRAMES);

    // The encode as a card's that says a buffer.
    let encode = |kind: &str| {
        let mut found = std::fs::read_dir(&cache)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|end| end == kind));
        let path = found.next().unwrap();
        assert_eq!(found.next(), None);
        path
    };
    let (es, index) = (encode("h264"), encode("idx"));
    let mut places = read_h264_index(&index).unwrap();
    let mut coded = Vec::new();
    for (number, (unit, place)) in first.iter().zip(&mut places).enumerate() {
        place.offset = coded.len() as u64;
        for nal in nals(unit) {
            if number == 0 || !nal.starts_with(&[6, 0]) {
                coded.extend([0, 0, 0, 1]);
                coded.extend(nal);
            }
        }
        place.len = u32::try_from(coded.len() as u64 - place.offset).unwrap();
    }
    std::fs::write(&es, &coded).unwrap();
    write_h264_index(&index, &places).unwrap();
    assert!(build(&p, "again") == first);

    // With the first disc's clip behind it.
    let clip = dir.join("clip.m2ts");
    std::fs::copy(dir.join("first/BDMV/STREAM/00001.m2ts"), &clip).unwrap();
    let clip = p.add_asset(&clip).unwrap();
    let timeline = p.timelines.keys().next().copied().unwrap();
    let frame = 254_016_000_000 * 1001 / 30_000;
    p.append_timeline_video(timeline, clip, Tick(FRAMES as i64 * frame))
        .unwrap();
    let both = build(&p, "both");
    assert_eq!(both.len(), 2 * FRAMES);
    assert!(both.get(FRAMES..).unwrap() == first);
    let own = both.get(..FRAMES).unwrap();
    let sps = h264_sps::first_in_annex_b(own.first().unwrap()).unwrap();
    assert_eq!(sps.pic_timing, Some((0, 0)));
    let periods = |units: &[Vec<u8>]| {
        let nals = units.iter().flat_map(|unit| nals(unit));
        nals.filter(|nal| nal.starts_with(&[6, 0])).count()
    };
    assert_eq!(periods(own), 0);
    assert!(periods(&first) > 1);
    assert!(
        own.iter()
            .all(|unit| h264_sps::top_field_first_in_annex_b(unit, &sps) == Some(true))
    );
}

/// M6.934: a title of clips whose encodes have different parameter sets (a graphics card's clip and the processor's groups
/// of pictures; here, one was made to keep a frame more) says one buffer, whose times go on from clip to clip, and one
/// number of frames to keep.
#[test]
fn clips_encoded_differently_have_one_buffer() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-h264-two-encoders").unwrap();
    let video = recording(&ffmpeg, &dir);
    let other = dir.join("other.ts");
    std::fs::copy(&video, &other).unwrap();
    let mut p = disc(&video, true);
    let timeline = p.timelines.keys().next().copied().unwrap();
    let coded = p.assets.values().next().unwrap().bluray_transcode.clone();
    let other = p.add_asset(&other).unwrap();
    p.assets.get_mut(&other).unwrap().bluray_transcode = coded;
    let frame = 254_016_000_000 * 1001 / 30_000;
    p.append_timeline_video(timeline, other, Tick(FRAMES as i64 * frame))
        .unwrap();
    let cache = dir.join("cache");
    let build = |name: &str| {
        let out = dir.join(name);
        let _ = build_bdmv_with(&p, &out, &cache, &mut |_, _| {}).unwrap();
        units(&out, "00001.m2ts")
    };
    let alike = build("alike");
    assert_eq!(alike.len(), 2 * FRAMES);
    assert!(check(&alike, "alike") > FRAMES);

    // One of the two encodes, its max_dec_frame_buffering 4 in place of 3.
    let encodes: Vec<PathBuf> = std::fs::read_dir(&cache)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|end| end == "h264"))
        .collect();
    assert_eq!(encodes.len(), 2);
    let encode = encodes.first().unwrap();
    let mut coded = std::fs::read(encode).unwrap();
    let ends: Vec<usize> = coded
        .windows(5)
        .enumerate()
        .filter(|(_, bytes)| *bytes == [0x60, 0xC4, 0x48, 0, 0])
        .map(|(at, _)| at + 2)
        .collect();
    assert!(ends.len() > 1);
    for at in ends {
        *coded.get_mut(at).unwrap() = 0x58;
    }
    std::fs::write(encode, &coded).unwrap();

    let mixed = build("mixed");
    assert!(check(&mixed, "mixed") > FRAMES);
    let split = |units: &[Vec<u8>]| {
        let whole = units.concat();
        let (mut sets, rest): (Vec<_>, Vec<_>) = nals(&whole)
            .into_iter()
            .map(<[u8]>::to_vec)
            .partition(|nal| kind(nal) == 7);
        sets.dedup();
        (sets, rest)
    };
    let ((before, pictures), (sets, same)) = (split(&alike), split(&mixed));
    assert!(pictures == same);
    assert_eq!((before.len(), sets.len()), (1, 1));
    assert_ne!(before, sets);
}

/// M6.1028: an encode in the cache from before M6.1027 with pictures a player gets late (here, they were made larger with
/// zeros) is put right when the disc is built, and says its buffer then: only the groups of pictures that were too large
/// are encoded again.
#[test]
fn a_late_encode_in_the_cache_is_put_right() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-h264-late").unwrap();
    let p = disc(&recording(&ffmpeg, &dir), true);
    let cache = dir.join("cache");
    let build = |name: &str| {
        let out = dir.join(name);
        let _ = build_bdmv_with(&p, &out, &cache, &mut |_, _| {}).unwrap();
        units(&out, "00001.m2ts")
    };
    let first = build("first");
    let _ = check(&first, "first");

    let files = || {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&cache)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.is_file())
            .collect();
        files.sort();
        files
    };
    let before = files();
    let of = |kind: &str| {
        let end = |path: &&PathBuf| path.extension().is_some_and(|end| end == kind);
        before.iter().find(end).unwrap().clone()
    };
    let (es, index) = (of("h264"), of("idx"));
    let (own, mut places) = (
        std::fs::read(&es).unwrap(),
        read_h264_index(&index).unwrap(),
    );
    let groups = places
        .iter()
        .enumerate()
        .filter(|(_, place)| place.keyframe);
    let start = groups.map(|(number, _)| number).nth(1).unwrap();
    assert!((5..35).contains(&start), "{start}");
    let mut late = Vec::new();
    for (number, place) in places.iter_mut().enumerate() {
        let from = usize::try_from(place.offset).unwrap();
        let coded = own.get(from..from + place.len as usize).unwrap();
        place.offset = late.len() as u64;
        late.extend(coded);
        if number >= start {
            late.resize(late.len().max(coded.len()) + 1_500_000, 0);
        }
        place.len = u32::try_from(late.len() as u64 - place.offset).unwrap();
    }
    std::fs::write(&es, &late).unwrap();
    write_h264_index(&index, &places).unwrap();

    let again = build("again");
    assert_eq!(again.len(), FRAMES);
    let _ = check(&again, "again");
    assert!(again.get(..start).unwrap() == first.get(..start).unwrap());
    assert!(again.concat().len() < 4 * first.concat().len());
    // No file of it is left over, and there is nothing to do the next time.
    assert_eq!(files(), before);
    let kept = std::fs::read(&es).unwrap();
    assert!(kept != late && build("last") == again);
    assert!(std::fs::read(&es).unwrap() == kept);
}
