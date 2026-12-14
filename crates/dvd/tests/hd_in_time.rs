//! M6.1029: the moving menus and the slideshows of an HD Blu-ray are in the player's buffer in time, at the maximum bit rate:
//! a picture that comes out of black took twice what the buffer holds. Those of earlier versions in a cache are made again.

use disccraft_dvd::{encode_hd_motion_menu, encode_hd_slideshow};
use disccraft_project::{
    BdVideo, DiscKind, Link, MenuBackground, Project, SlideTransition, Tick, TransitionKind,
};
use disccraft_test_support::TempDir;
use disccraft_transcode::hd::{
    AccessUnit, H264Frames, HdCodec, HdOptions, fits_the_buffer, read_h264_index, write_h264_index,
};
use disccraft_transcode::{RateMode, Rendering};
use std::path::{Path, PathBuf};

const TICKS_PER_SECOND: i64 = 254_016_000_000;
const SIZE: (usize, usize) = (1920, 1080);

/// 1080p 23.976 at `target` Mbit/s, `max` at the most.
fn options(codec: HdCodec, target: u32, max: u32) -> HdOptions {
    HdOptions {
        width: 1920,
        height: 1080,
        fps_num: 24_000,
        fps_den: 1001,
        target_kbps: target * 1000,
        max_kbps: max * 1000,
        codec,
        quality: 1,
        rendering: Rendering::default(),
        mode: RateMode::Vbr,
        interlaced: false,
        wide: true,
    }
}

/// A picture (RGB) with much in it: coarse and fine noise.
fn photo() -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 56) as u8
    };
    let coarse: Vec<u8> = (0..240 * 135).map(|_| random()).collect();
    (0..SIZE.0 * SIZE.1)
        .flat_map(|at| {
            let (x, y) = (at % SIZE.0, at / SIZE.0);
            let level = 40 + coarse[y / 8 * 240 + x / 8] / 2 + random() / 5;
            [level; 3]
        })
        .collect()
}

/// The most bits of `units` that wait in a player for their time when `max` Mbit come a second: no more than its buffer of
/// 30 Mbit holds may come before a picture is decoded.
fn waiting(units: &[AccessUnit], max: u32) -> f64 {
    let (mut held, mut most) = (0_f64, 0_f64);
    let mut before = units[0].dts;
    for unit in units {
        let came = (unit.dts - before) as f64 / 90_000.0 * f64::from(max) * 1e6;
        held = (held - came).max(0.0) + f64::from(unit.len) * 8.0;
        most = most.max(held);
        before = unit.dts;
    }
    most
}

/// Each unit's times, and whether it starts a group.
fn times(units: &[AccessUnit]) -> Vec<(i64, i64, bool)> {
    let time = |unit: &AccessUnit| (unit.pts, unit.dts, unit.keyframe);
    units.iter().map(time).collect()
}

/// The units follow one another through all of `data`, and each starts with a start code.
fn check(data: &[u8], units: &[AccessUnit], pictures: usize) {
    assert_eq!(units.len(), pictures);
    let mut next = 0;
    for unit in units {
        assert_eq!(unit.offset as usize, next);
        assert!(data[next..].starts_with(&[0, 0, 0, 1]) || data[next..].starts_with(&[0, 0, 1]));
        next += unit.len as usize;
    }
    assert_eq!(next, data.len());
}

/// Makes the index of an encode in `cache` say that its pictures come a hundred times as fast, too fast for any buffer.
fn hurried(cache: &Path) -> PathBuf {
    let index = std::fs::read_dir(cache)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|end| end == "idx"))
        .unwrap();
    let mut units = read_h264_index(&index).unwrap();
    for unit in &mut units {
        (unit.pts, unit.dts) = (unit.pts / 100, unit.dts / 100);
    }
    write_h264_index(&index, &units).unwrap();
    index
}

#[test]
fn a_menu_that_fades_in_from_black_is_in_time() {
    let dir = TempDir::new("hd-menu-in-time").unwrap();
    // Two seconds of black, then the picture comes out of it in half a second.
    let photo = photo();
    let background = options(HdCodec::Mpeg2, 38, 40);
    let mut encoder = H264Frames::new(&background).unwrap();
    for picture in 0..72_u32 {
        let shown = picture.saturating_sub(48).min(12);
        let level = |value: &u8| (u32::from(*value) * shown / 12) as u8;
        encoder
            .push_rgb(&photo.iter().map(level).collect::<Vec<u8>>())
            .unwrap();
    }
    let path = dir.join("background.m2v");
    std::fs::write(&path, encoder.finish().unwrap().0).unwrap();

    let mut project = Project::default();
    project.settings.kind = DiscKind::BluRay;
    project.settings.bd_video = BdVideo::Hd1080p23;
    let asset = project.add_asset(&path).unwrap();
    let title = project.add_timeline(asset, None).unwrap();
    let menu = project.add_menu(None).unwrap();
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
        seconds: 3,
        layers: None,
    };
    // (The frame 60: a group starts there besides the regular ones.)
    found.loop_point = Some(Tick(TICKS_PER_SECOND / 1000 * 2503));

    let options = options(HdCodec::H264, 25, 40);
    let cache = dir.join("cache");
    let encoded = || {
        let menu = project.menu(menu).unwrap();
        encode_hd_motion_menu(&project, menu, &cache, &options).unwrap()
    };
    let first = encoded();
    check(&first.data, &first.units, 72);
    let held = waiting(&first.units, 40);
    assert!(held <= 30e6 && held > 20e6, "{held}");
    assert!(fits_the_buffer(&first.units, &options));
    let start = first.loop_start.unwrap();
    let enters = |unit: &AccessUnit| unit.keyframe && unit.pts == start;
    assert!(first.units.iter().any(enters));
    let shown = |units: &[AccessUnit]| {
        let mut shown: Vec<i64> = units.iter().map(|unit| unit.pts).collect();
        shown.sort_unstable();
        shown
    };
    let every = (0..72).map(|picture| picture * 90_000 * 1001 / 24_000);
    assert!(shown(&first.units).into_iter().eq(every));

    // From the cache, unless the one there is late.
    let index = hurried(&cache);
    let again = encoded();
    assert!(again.data == first.data && times(&again.units) == times(&first.units));
    assert_eq!(read_h264_index(&index).unwrap(), first.units);
}

#[test]
fn a_photo_after_a_title_on_black_is_in_time() {
    let dir = TempDir::new("hd-slides-in-time").unwrap();
    let mut project = Project::default();
    project.settings.kind = DiscKind::BluRay;
    project.settings.bd_video = BdVideo::Hd1080p23;
    let show = project.add_slideshow(None).unwrap();
    let second = |seconds: f64| Tick((seconds * TICKS_PER_SECOND as f64) as i64);
    for (name, picture, seconds) in [
        ("black.png", vec![0; SIZE.0 * SIZE.1 * 3], 2.5),
        ("photo.png", photo(), 1.0),
    ] {
        let path = dir.join(name);
        let file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        let mut encoder = png::Encoder::new(file, SIZE.0 as u32, SIZE.1 as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&picture)
            .unwrap();
        let asset = project.add_asset(&path).unwrap();
        project.add_slide(show, asset, second(seconds)).unwrap();
    }
    let dissolve = SlideTransition {
        kind: TransitionKind::CrossDissolve,
        duration: second(1.0),
    };
    project
        .set_slide_transition(show, 1, Some(dissolve))
        .unwrap();

    let options = options(HdCodec::H264, 25, 40);
    let cache = dir.join("cache");
    let encoded = || {
        let show = project.slideshow(show).unwrap();
        let (es, index) =
            encode_hd_slideshow(&project, show, &cache, &options, &mut |_, _| {}).unwrap();
        (std::fs::read(es).unwrap(), read_h264_index(&index).unwrap())
    };
    let (data, units) = encoded();
    check(&data, &units, 84);
    let held = waiting(&units, 40);
    assert!(held <= 30e6 && held > 20e6, "{held}");
    assert!(fits_the_buffer(&units, &options));
    // The second slide starts a group.
    assert!(units[60].keyframe && units[60].pts == 60 * 90_000 * 1001 / 24_000);

    let _ = hurried(&cache);
    let again = encoded();
    assert!(again.0 == data && times(&again.1) == times(&units));
}
