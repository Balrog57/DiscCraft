//! M6.1077: a slideshow of more slides than a Blu-ray title may have chapters, built and read back: its play items, its
//! marks, its pictures, and what the preview's interpreter makes of it.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use disccraft_bd::build_bdmv;
use disccraft_bdmv::mpls::{PlayList, read_mpls};
use disccraft_project::{DiscKind, Link, Project, SlideTransition, Tick, TransitionKind};
use disccraft_test_support::TempDir;
use disccraft_vm::{BdLocation, BdVm, load_bdmv};
use std::path::Path;

const TICKS_PER_SECOND: i64 = 254_016_000_000;

/// Four plain slides' luma levels, far enough apart to be told in a coded picture.
const LEVELS: [u8; 4] = [40, 100, 160, 220];

fn grey_png(path: &Path, level: u8) {
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut encoder = png::Encoder::new(file, 64, 48);
    encoder.set_color(png::ColorType::Grayscale);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&vec![level; 64 * 48]).unwrap();
}

/// A wave file of `tenths` of a second of silence (8 kHz, 16 bits, mono).
fn silent_wav(path: &Path, tenths: u32) {
    let bytes = tenths * 1_600;
    let mut file = b"RIFF".to_vec();
    file.extend((36 + bytes).to_le_bytes());
    file.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    file.extend(8_000u32.to_le_bytes());
    file.extend(16_000u32.to_le_bytes());
    file.extend(b"\x02\0\x10\0data");
    file.extend(bytes.to_le_bytes());
    file.resize(file.len() + bytes as usize, 0);
    std::fs::write(path, file).unwrap();
}

/// A Blu-ray of one show of `slides` slides, a tenth of a second each (fitted to a sound of that length).
fn disc(dir: &TempDir, slides: usize) -> (Project, u64) {
    let mut project = Project::default();
    project.settings.kind = DiscKind::BluRay;
    let show = project.add_slideshow(Some("Slides".to_string())).unwrap();
    let pictures = LEVELS.map(|level| {
        let path = dir.join(format!("{level}.png"));
        grey_png(&path, level);
        project.add_asset(&path).unwrap()
    });
    let cut = SlideTransition {
        kind: TransitionKind::None,
        duration: Tick(TICKS_PER_SECOND),
    };
    for index in 0..slides {
        let slide = project
            .add_slide(show, pictures[index % 4], Tick(TICKS_PER_SECOND))
            .unwrap();
        project
            .set_slide_transition(show, slide, Some(cut))
            .unwrap();
    }
    let sound = dir.join(format!("{slides}.wav"));
    silent_wav(&sound, u32::try_from(slides).unwrap());
    let sound = project.add_asset(&sound).unwrap();
    project.add_slideshow_audio(show, sound).unwrap();
    project.slideshow_mut(show).unwrap().fit_to_audio = true;
    project.settings.first_play = Link::Slideshow { id: show };
    (project, show)
}

/// The middle luma sample of each picture of the clip `stream`, in display order.
fn lumas(stream: &Path) -> Vec<u8> {
    let clip = std::fs::read(stream).unwrap();
    let video = disccraft_m2tsmux::pes_payloads(&clip, 0x1011)
        .unwrap()
        .concat();
    let mut decoder = craft_video::mpeg2::Decoder::new();
    let mut frames = Vec::new();
    for (at, range) in craft_video::mpeg2::access_units(&video)
        .into_iter()
        .enumerate()
    {
        frames.extend(decoder.decode(&video[range], at as i64).unwrap());
    }
    frames.extend(decoder.flush());
    assert_eq!(decoder.errors(), 0, "{:?}", decoder.last_error());
    let middle = |y: &[u8]| y[y.len() / 2 + 360];
    frames.iter().map(|frame| middle(&frame.y)).collect()
}

/// The playlist of the show, and the levels its clip shows for each slide of it.
fn built(project: &Project, out: &Path, slides: usize) -> PlayList {
    let _ = build_bdmv(project, out).unwrap();
    let list = read_mpls(&std::fs::read(out.join("BDMV/PLAYLIST/00001.mpls")).unwrap()).unwrap();
    let shown = lumas(&out.join("BDMV/STREAM/00001.m2ts"));
    // A tenth of a second is three pictures, one fewer once in 33 seconds.
    let at = |slide: usize| (slide as f64 * 3000.0 / 1001.0).round() as usize;
    assert!(
        shown.len().abs_diff(at(slides)) <= 1,
        "{} pictures",
        shown.len()
    );
    for slide in 0..slides {
        // Video's 16 to 235.
        let level = 16 + u32::from(LEVELS[slide % 4]) * 219 / 255;
        let found = u32::from(shown[at(slide) + 1]);
        assert!(
            found.abs_diff(level) <= 2,
            "slide {slide}: {found} for {level}"
        );
    }
    // The marks are the slides' times (45 kHz), each on its slide's first picture.
    let start = list.marks[0].time;
    for (slide, mark) in list.marks.iter().enumerate() {
        let time = at(slide) as f64 * 1001.0 * 1.5;
        assert!(
            (f64::from(mark.time - start) - time).abs() < 2.0,
            "mark {slide}: {mark:?}"
        );
    }
    list
}

/// More than a DVD title's 99 slides, one after another: a play item with a mark a slide.
#[test]
fn a_show_of_more_than_99_slides_has_a_mark_each() {
    let dir = TempDir::new("bd-many-slides").unwrap();
    let slides = 120;
    let (project, _) = disc(&dir, slides);
    let list = built(&project, &dir.join("out"), slides);
    assert_eq!((list.items.len(), list.marks.len()), (1, slides));
    assert_eq!(list.items[0].still_mode, 0);
}

/// More than the 999 a title can have, advanced by hand: the slides past the last chapter are in it.
#[test]
fn slides_past_the_last_chapter_are_in_it() {
    let dir = TempDir::new("bd-most-slides").unwrap();
    let (slides, chapters) = (1003, 999);
    let (mut project, show) = disc(&dir, slides);
    project.set_manual_advance(show, true).unwrap();
    let out = dir.join("out");
    // A play item for each chapter, each held until the viewer goes on, and one after another.
    let list = built(&project, &out, slides);
    assert_eq!((list.items.len(), list.marks.len()), (chapters, chapters));
    for (index, (item, mark)) in list.items.iter().zip(&list.marks).enumerate() {
        assert_eq!(item.still_mode, 2, "{index}");
        assert_eq!(
            (usize::from(mark.play_item), mark.time),
            (index, item.in_time)
        );
        if let Some(next) = list.items.get(index + 1) {
            assert_eq!(item.out_time, next.in_time, "{index}");
        }
    }
    // The last one has all the slides that are left.
    let last = &list.items[chapters - 1];
    let tenths = f64::from(last.out_time - last.in_time) / 4_500.0;
    assert!((tenths - 5.0).abs() < 0.5, "{tenths}");

    // The preview's interpreter goes to every one of them.
    let disc = load_bdmv(&out).unwrap();
    let mut vm = BdVm::start(&disc).unwrap();
    for (mark, at) in [(1, 1), (500, 500), (998, 998), (999, 998)] {
        vm.jump_mark(mark).unwrap();
        let playing = BdLocation::Playing {
            playlist: 1,
            mark: at,
        };
        assert_eq!(vm.state().location, playing);
    }
}
