//! M6.804: a moving menu's video is coded as a title's, and its later plays start on the picture at its loop point.
//! M6.815: the videos in it move as a title does, and each button plays its own.

use disccraft_dvd::{MotionMenu, build_video_ts, encode_hd_motion_menu, encode_motion_menu};
use disccraft_mpeg2venc::Frame420;
use disccraft_project::{
    Link, MenuBackground, MenuId, Project, Rect, ThumbnailArea, Tick, VideoStandard,
};
use disccraft_psmux::es::{PictureType, VideoStream, parse_video};
use disccraft_test_support::TempDir;
use disccraft_transcode::hd::{H264Frames, HdCodec, HdOptions};
use disccraft_transcode::{Rendering, Standard, TranscodeOptions, encode_frames};
use std::path::Path;

const TICKS_PER_SECOND: i64 = 254_016_000_000;
/// The background before the loop point, and from it on.
const LEVELS: [u8; 2] = [60, 180];

/// A menu of `seconds` over a video whose picture changes on the frame `loops`, the menu's loop point.
fn project(
    dir: &Path,
    standard: VideoStandard,
    seconds: u32,
    loops: u64,
) -> (Project, MenuId, u64) {
    let (video_standard, height, rate) = match standard {
        VideoStandard::Ntsc => (Standard::Ntsc, 480_u16, (30_000_u64, 1001_u64)),
        VideoStandard::Pal => (Standard::Pal, 576, (25, 1)),
    };
    let frames = (f64::from(seconds) * rate.0 as f64 / rate.1 as f64).round() as u64;
    let options = TranscodeOptions {
        standard: video_standard,
        gop_starts: vec![loops],
        ..TranscodeOptions::default()
    };
    let video = encode_frames(
        frames,
        &mut |take| {
            (0..frames).try_for_each(|index| {
                let level = LEVELS[usize::from(index >= loops)];
                let luma = 720 * usize::from(height);
                take(
                    index,
                    &Frame420 {
                        width: 720,
                        height,
                        y: vec![level; luma],
                        cb: vec![128; luma / 4],
                        cr: vec![128; luma / 4],
                    },
                )
            })
        },
        None,
        &options,
    )
    .unwrap();
    let path = dir.join("background.m2v");
    std::fs::write(&path, video).unwrap();

    let mut project = Project::default();
    project.settings.standard = standard;
    let asset = project.add_asset(&path).unwrap();
    let title = project
        .add_timeline(asset, Some("Main".to_string()))
        .unwrap();
    let menu = project.add_menu(Some("Moving".to_string())).unwrap();
    let play = Link::Timeline {
        id: title,
        chapter: 0,
    };
    project
        .add_button(menu, "Play".to_string(), None, play)
        .unwrap();
    let found = project.menu_mut(menu).unwrap();
    found.background = MenuBackground::Video {
        asset,
        seconds,
        layers: None,
    };
    let ticks = loops as i128 * i128::from(TICKS_PER_SECOND) * rate.1 as i128 / rate.0 as i128;
    found.loop_point = Some(Tick(ticks as i64));
    project.settings.first_play = Link::Menu {
        id: menu,
        button: None,
    };
    (project, menu, frames)
}

fn encoded(project: &Project, menu: MenuId, dir: &Path) -> (MotionMenu, VideoStream) {
    let menu = project.menu(menu).unwrap();
    let play = encode_motion_menu(project, menu, &dir.join("cache")).unwrap();
    let video = parse_video(&play.video, 0).unwrap();
    (play, video)
}

/// The corner luma sample of each picture (the buttons are elsewhere), in display order.
fn lumas(video: &[u8]) -> Vec<u8> {
    let mut decoder = craft_video::mpeg2::Decoder::new();
    let mut frames = Vec::new();
    for (at, range) in craft_video::mpeg2::access_units(video)
        .into_iter()
        .enumerate()
    {
        frames.extend(decoder.decode(&video[range], at as i64).unwrap());
    }
    frames.extend(decoder.flush());
    assert_eq!(decoder.errors(), 0, "{:?}", decoder.last_error());
    frames.iter().map(|frame| frame.y[0]).collect()
}

/// A loop point that is no multiple of a GOP: the later plays had started at the nearest one, up to seven pictures
/// away.
#[test]
fn later_plays_start_on_the_loop_points_picture() {
    for (standard, loops, frame) in [
        (VideoStandard::Ntsc, 38, 900_900),
        (VideoStandard::Ntsc, 4, 900_900),
        (VideoStandard::Pal, 31, 1_080_000),
    ] {
        let dir = TempDir::new("moving-menus-loop").unwrap();
        let (project, menu, frames) = project(&dir, standard, 3, loops);
        let (play, video) = encoded(&project, menu, &dir);
        assert_eq!(video.pictures.len() as u64, frames);
        // Coded as a title: with B pictures.
        let b = |picture: &&disccraft_psmux::es::Picture| matches!(picture.kind, PictureType::B);
        assert!(video.pictures.iter().filter(b).count() as u64 > frames / 2);

        let first = video.pictures.iter().map(|picture| picture.pts).min();
        let start = play.loop_start.unwrap();
        assert_eq!(start, loops as i64 * frame);
        let gop = video
            .pictures
            .iter()
            .find(|picture| picture.pts == first.unwrap() + start)
            .unwrap();
        assert!(gop.gop_start && gop.closed_gop, "{standard:?}: {gop:?}");
        for (index, luma) in lumas(&play.video).into_iter().enumerate() {
            let level = LEVELS[usize::from(index as u64 >= loops)];
            assert!(
                luma.abs_diff(level) <= 3,
                "{standard:?} at {index}: {luma}, not {level}"
            );
        }
        // A disc is made of it: a loop point in the first quarter of a second had stopped the build.
        build_video_ts(&project, &dir.join("disc")).unwrap();
    }
}

/// M6.890: the buttons' highlight is a subpicture, and a player has none after a jump until it reads one: the cell the
/// later plays start in has its own, for the wide and the letterboxed picture, at the loop point's picture. (VLC showed
/// no selected button from the loop point on.)
#[test]
fn the_highlight_is_read_again_at_the_loop_point() {
    for (wide, streams) in [(false, vec![0x20_u8]), (true, vec![0x20, 0x21])] {
        let dir = TempDir::new("moving-menus-highlight").unwrap();
        let (mut project, menu, _) = project(&dir, VideoStandard::Ntsc, 3, 38);
        project.menu_mut(menu).unwrap().widescreen = wide;
        build_video_ts(&project, &dir.join("disc")).unwrap();
        let video_ts = dir.join("disc").join("VIDEO_TS");
        let ifo = std::fs::read(video_ts.join("VIDEO_TS.IFO")).unwrap();
        let vob = std::fs::read(video_ts.join("VIDEO_TS.VOB")).unwrap();
        let menus = disccraft_ifo::read_vmgi(&ifo).unwrap().menus.unwrap();
        let cells = &menus.pgcs[0].pgc.cells;
        assert_eq!(cells.len(), 2);
        let mut starts = Vec::new();
        for cell in cells {
            let sectors = cell.first_sector as usize..=cell.last_sector as usize;
            let mut found: Vec<(u8, u64)> = sectors
                .filter_map(|sector| subpicture_start(&vob[sector * 2048..][..2048]))
                .collect();
            found.sort_unstable();
            let subs: Vec<u8> = found.iter().map(|(sub, _)| *sub).collect();
            assert_eq!(subs, streams, "wide {wide}, cell {}", cell.cell_id);
            assert!(found.iter().all(|(_, pts)| *pts == found[0].1));
            starts.push(found[0].1);
        }
        assert_eq!(starts[1] - starts[0], 38 * 3003);
    }
}

/// The sub stream and the time stamp (90 kHz) of the subpicture that starts in a VOB sector.
fn subpicture_start(sector: &[u8]) -> Option<(u8, u64)> {
    // A pack of one private stream 1 packet whose header has a time stamp.
    if sector[14..18] != [0, 0, 1, 0xBD] || sector[21] & 0x80 == 0 {
        return None;
    }
    let sub = sector[23 + usize::from(sector[22])];
    let [a, b, c, d, e] = sector[23..28] else {
        return None;
    };
    let pts = (u64::from(a >> 1) & 7) << 30
        | u64::from(b) << 22
        | u64::from(c >> 1) << 15
        | u64::from(d) << 7
        | u64::from(e >> 1);
    (0x20..0x40).contains(&sub).then_some((sub, pts))
}

/// The same menu drawn again gives the same bytes, however its pictures are shared out over the threads.
#[test]
fn a_play_is_the_same_every_time() {
    let dir = TempDir::new("moving-menus-same").unwrap();
    let (project, menu, _) = project(&dir, VideoStandard::Ntsc, 2, 22);
    let (one, _) = encoded(&project, menu, &dir.join("one"));
    let (two, _) = encoded(&project, menu, &dir.join("two"));
    assert!(one.video == two.video);
    // Taken from the cache the third time.
    let (three, _) = encoded(&project, menu, &dir.join("one"));
    assert!(one.video == three.video && three.loop_start == one.loop_start);
}

/// An HD Blu-ray's: MPEG-2 starts a GOP on the loop point's picture, H.264 has an interval that comes to it.
#[test]
fn an_hd_menu_can_be_entered_at_its_loop_point() {
    for codec in [HdCodec::Mpeg2, HdCodec::H264] {
        let dir = TempDir::new("moving-menus-hd").unwrap();
        let (mut project, menu, _) = project(&dir, VideoStandard::Ntsc, 3, 40);
        project.settings.kind = disccraft_project::DiscKind::BluRay;
        project.settings.bd_video = disccraft_project::BdVideo::Hd1080p23;
        let options = HdOptions {
            width: 1920,
            height: 1080,
            fps_num: 24_000,
            fps_den: 1001,
            target_kbps: 12_000,
            max_kbps: 20_000,
            codec,
            quality: 3,
            rendering: Rendering::default(),
            mode: disccraft_transcode::RateMode::Vbr,
            interlaced: false,
            wide: true,
        };
        let found = project.menu(menu).unwrap();
        let play = encode_hd_motion_menu(&project, found, &dir.join("cache"), &options).unwrap();
        // 40 / 29.97 s is the frame 32 of 23.976 a second.
        let start = play.loop_start.unwrap();
        assert_eq!(start, 32 * 90_000 * 1001 / 24_000);
        assert!(
            play.units
                .iter()
                .any(|unit| unit.keyframe && unit.pts == start),
            "{codec:?}"
        );
    }
}

/// An HD MPEG-2 video with a white bar going right, one field or (`fields` false) one frame at a time.
fn moving_bar(path: &Path, (width, height): (u32, u32), rate: (u32, u32), fields: bool) {
    const STEP: usize = 24;
    let options = HdOptions {
        width,
        height,
        fps_num: rate.0,
        fps_den: rate.1,
        target_kbps: 20_000,
        max_kbps: 30_000,
        codec: HdCodec::Mpeg2,
        quality: 1,
        rendering: Rendering::default(),
        mode: disccraft_transcode::RateMode::Vbr,
        interlaced: fields,
        wide: true,
    };
    let mut encoder = H264Frames::of_fields(&options, fields.then_some(true)).unwrap();
    let (width, height) = (width as usize, height as usize);
    for index in 0..32 {
        let mut rgb = vec![16_u8; width * height * 3];
        for (y, row) in rgb.chunks_exact_mut(width * 3).enumerate() {
            // The bottom field is shown half a frame later.
            let moment = if fields { 2 * index + y % 2 } else { index };
            let left = STEP * moment;
            row[left * 3..(left + 320) * 3].fill(235);
        }
        encoder.push_rgb(&rgb).unwrap();
    }
    std::fs::write(path, encoder.finish().unwrap().0).unwrap();
}

/// 1080i and 720p of twice a DVD's frames behind a menu: the two fields of each of the menu's frames are two moments, the
/// bottom one's bar further on than the top one's. They had been mixed, or every second frame left out. M6.955: film's
/// pictures are shown for three fields and two in turn (one in four had been shown for four).
#[test]
fn a_background_moves_as_smoothly_as_its_video() {
    for (size, rate, fields) in [
        ((1920, 1080), (30_000, 1001), true),
        ((1280, 720), (60_000, 1001), false),
        ((1280, 720), (24_000, 1001), false),
    ] {
        let dir = TempDir::new("moving-menus-fields").unwrap();
        let (mut project, menu, _) = project(&dir, VideoStandard::Ntsc, 1, 4);
        let path = dir.join("bar.m2v");
        moving_bar(&path, size, rate, fields);
        let asset = project.add_asset(&path).unwrap();
        let found = project.menu_mut(menu).unwrap();
        found.widescreen = true;
        found.loop_point = None;
        found.background = MenuBackground::Video {
            asset,
            seconds: 1,
            layers: None,
        };
        let (play, _) = encoded(&project, menu, &dir);
        each_field_has_its_moment(&play.video, size, rate, fields);
    }
}

/// The two fields of each frame of the NTSC menu `video` show [`moving_bar`]'s bar where it is at their times.
fn each_field_has_its_moment(video: &[u8], size: (u32, u32), rate: (u32, u32), fields: bool) {
    let mut decoder = craft_video::mpeg2::Decoder::new();
    let mut frames = Vec::new();
    for range in craft_video::mpeg2::access_units(video) {
        frames.extend(decoder.decode(&video[range], 0).unwrap());
    }
    assert!(frames.len() > 12);
    // The bar's left edge in two lines at the top, above the buttons, one of each field.
    let step = 24.0 * 720.0 / f64::from(size.0);
    let moments = if fields { 2 * rate.0 } else { rate.0 } as usize;
    for (index, frame) in frames.iter().enumerate().take(12) {
        let left = |row: usize| {
            let line = &frame.y[row * 720..(row + 1) * 720];
            line.iter().position(|luma| *luma > 120).unwrap() as f64
        };
        for (row, moment) in [(20, 2 * index), (21, 2 * index + 1)] {
            let expected = step * (moment * moments / 60_000) as f64;
            assert!(
                (left(row) - expected).abs() <= 2.0,
                "{size:?} {index}, line {row}: {} for {expected}",
                left(row)
            );
        }
    }
}

/// M6.958: so does the video of a button that plays in the menu: it had been drawn a whole frame at a time, every second
/// moment of 1080i and 59.94p left out and one picture of film in four shown for four fields.
#[test]
fn a_buttons_video_moves_as_smoothly_as_a_title() {
    for (size, rate, fields) in [
        ((1920, 1080), (30_000, 1001), true),
        ((1280, 720), (60_000, 1001), false),
        ((1280, 720), (24_000, 1001), false),
    ] {
        let dir = TempDir::new("moving-menus-button-fields").unwrap();
        let path = dir.join("bar.m2v");
        moving_bar(&path, size, rate, fields);
        let mut project = Project::default();
        let asset = project.add_asset(&path).unwrap();
        let title = project.add_timeline(asset, None).unwrap();
        let menu = project.add_menu(None).unwrap();
        let play = Link::Timeline {
            id: title,
            chapter: 0,
        };
        let all = Rect {
            x: 0,
            y: 0,
            w: 720,
            h: 480,
        };
        let button = project
            .add_button(menu, String::new(), Some(all), play)
            .unwrap();
        let found = project.menu_mut(menu).unwrap();
        found.buttons[button].thumbnail = Some(ThumbnailArea {
            x: 0,
            y: 0,
            w: 10_000,
            h: 10_000,
        });
        found.animate_buttons = true;
        found.duration_seconds = Some(1);
        let (play, _) = encoded(&project, menu, &dir);
        each_field_has_its_moment(&play.video, size, rate, fields);
    }
}

/// Buttons that play the chapters of one video each show their own part of it.
#[test]
fn each_button_plays_its_own_chapter() {
    let dir = TempDir::new("moving-menus-buttons").unwrap();
    let (mut project, menu, _) = project(&dir, VideoStandard::Ntsc, 4, 60);
    let title = *project.timelines.keys().next().unwrap();
    project
        .add_chapter(title, Tick(5 * TICKS_PER_SECOND / 2), None)
        .unwrap();
    let chapter = Link::Timeline {
        id: title,
        chapter: 1,
    };
    project
        .add_button(menu, String::new(), None, chapter)
        .unwrap();
    let found = project.menu_mut(menu).unwrap();
    found.background = MenuBackground::default();
    found.loop_point = None;
    found.animate_buttons = true;
    found.duration_seconds = Some(1);
    for (index, button) in found.buttons.iter_mut().enumerate() {
        button.label = String::new();
        button.rect = Rect {
            x: 60 + 320 * index as u16,
            y: 100,
            w: 240,
            h: 160,
        };
        button.thumbnail = ThumbnailArea::within(button.rect, button.rect);
        assert!(button.thumbnail.is_some());
    }
    let (play, _) = encoded(&project, menu, &dir);
    let mut decoder = craft_video::mpeg2::Decoder::new();
    let mut frames = Vec::new();
    for range in craft_video::mpeg2::access_units(&play.video) {
        frames.extend(decoder.decode(&play.video[range], 0).unwrap());
    }
    assert!(frames.len() > 20);
    for (index, frame) in frames.iter().enumerate() {
        for (x, level) in [(180, LEVELS[0]), (500, LEVELS[1])] {
            let luma = frame.y[180 * 720 + x];
            assert!(luma.abs_diff(level) <= 4, "{index} at {x}: {luma}");
        }
    }
}
