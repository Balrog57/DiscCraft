//! M6.802: a slideshow's cells (a Blu-ray's play items) start exactly on their slides, and a slide the disc waits on
//! ends on its own picture.

use disccraft_dvd::{TitleStreams, load_title_streams};
use disccraft_project::{Project, SlideTransition, Tick, TransitionKind, VideoStandard};
use disccraft_test_support::TempDir;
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

/// A show of the four slides, `seconds` long each, with `transition` at its cuts.
fn show(dir: &Path, standard: VideoStandard, seconds: [f64; 4], transition: f64) -> Project {
    let mut project = Project::default();
    project.settings.standard = standard;
    let show = project.add_slideshow(Some("Slides".to_string())).unwrap();
    for (index, (level, seconds)) in LEVELS.into_iter().zip(seconds).enumerate() {
        let path = dir.join(format!("{index}.png"));
        grey_png(&path, level);
        let asset = project.add_asset(&path).unwrap();
        let length = Tick((seconds * TICKS_PER_SECOND as f64) as i64);
        project.add_slide(show, asset, length).unwrap();
        let own = SlideTransition {
            kind: if transition > 0.0 {
                TransitionKind::CrossDissolve
            } else {
                TransitionKind::None
            },
            duration: Tick(((transition.max(0.1)) * TICKS_PER_SECOND as f64) as i64),
        };
        project
            .set_slide_transition(show, index, Some(own))
            .unwrap();
    }
    project
}

fn title(project: &Project, dir: &TempDir) -> TitleStreams {
    load_title_streams(project, &dir.join("cache"), &mut |_, _| {})
        .unwrap()
        .remove(0)
}

/// The middle luma sample of each picture, in display order.
fn lumas(title: &TitleStreams) -> Vec<u8> {
    let mut decoder = craft_video::mpeg2::Decoder::new();
    let mut frames = Vec::new();
    let stream = title.video_data.bytes(0..title.video_data.len()).unwrap();
    for (at, range) in craft_video::mpeg2::access_units(&stream)
        .into_iter()
        .enumerate()
    {
        frames.extend(decoder.decode(&stream[range], at as i64).unwrap());
    }
    frames.extend(decoder.flush());
    assert_eq!(decoder.errors(), 0, "{:?}", decoder.last_error());
    frames
        .iter()
        .map(|frame| frame.y[frame.y.len() / 2 + 360])
        .collect()
}

/// The number (in display order) of the picture each cell starts on: the GOP nearest to the cell's time, which must be
/// a closed one within half a picture of it.
fn cells(title: &TitleStreams) -> Vec<usize> {
    let pictures = &title.video.pictures;
    let mut times: Vec<i64> = pictures.iter().map(|picture| picture.pts).collect();
    times.sort_unstable();
    title
        .chapter_starts
        .iter()
        .map(|start| {
            let time = title.first_pts + start;
            let gop = pictures
                .iter()
                .filter(|picture| picture.gop_start)
                .min_by_key(|picture| picture.pts.abs_diff(time))
                .unwrap();
            assert!(gop.closed_gop, "{start}: {gop:?}");
            assert!(gop.pts.abs_diff(time) <= 27_000_000 / 50, "{start}");
            times.binary_search(&gop.pts).unwrap()
        })
        .collect()
}

/// The level of a grey slide in the video (16 to 235).
fn luma(level: u8) -> u8 {
    (16.0 + f64::from(level) * 219.0 / 255.0).round() as u8
}

/// Lengths that are no multiple of a GOP: each cell had begun at the nearest GOP, and so held the end of one slide or
/// the start of the next.
#[test]
fn each_cell_holds_its_own_slide() {
    for standard in [VideoStandard::Ntsc, VideoStandard::Pal] {
        let dir = TempDir::new("held-slides-lengths").unwrap();
        let mut project = show(&dir, standard, [2.3, 1.7, 2.9, 1.1], 0.0);
        let id = *project.slideshows.keys().next().unwrap();
        project.set_manual_advance(id, true).unwrap();
        let title = title(&project, &dir);
        let (cells, lumas) = (cells(&title), lumas(&title));
        let ends = cells.iter().skip(1).copied().chain([lumas.len()]);
        for ((start, end), level) in cells.iter().zip(ends).zip(LEVELS) {
            for (at, shown) in lumas[*start..end].iter().enumerate() {
                assert!(
                    shown.abs_diff(luma(level)) <= 2,
                    "{standard:?} {level} at {at} of {}: {shown}",
                    end - start
                );
            }
        }
    }
}

/// Between held slides the dissolve comes whole after the cut; between the others half before, half after.
#[test]
fn a_held_slide_ends_on_its_own_picture() {
    let dir = TempDir::new("held-slides-dissolve").unwrap();
    let mut project = show(&dir, VideoStandard::Ntsc, [2.0; 4], 0.8);
    let id = *project.slideshows.keys().next().unwrap();
    project.set_slide_manual_advance(id, 0, true).unwrap();
    project.set_slide_manual_advance(id, 2, true).unwrap();
    let title = title(&project, &dir);
    let (cells, lumas) = (cells(&title), lumas(&title));
    for (slide, held) in [(0, true), (1, false), (2, true)] {
        let cut = cells[slide + 1];
        let (from, to) = (luma(LEVELS[slide]), luma(LEVELS[slide + 1]));
        // The picture the disc stops on, or the dissolve's middle.
        let last = lumas[cut - 1];
        if held {
            assert!(last.abs_diff(from) <= 2, "{slide}: {last}");
            // A quarter through 6 frames later, three quarters 18 frames later, done after 24.
            assert!((from + 10..to - 30).contains(&lumas[cut + 5]), "{slide}");
            assert!((from + 30..to - 5).contains(&lumas[cut + 17]), "{slide}");
        } else {
            let middle = from.midpoint(to);
            assert!(last.abs_diff(middle) <= 5, "{slide}: {last}");
        }
        assert!(lumas[cut + 25].abs_diff(to) <= 2, "{slide}");
    }
}

/// The fortieth slide starts where its cell does: each is 29.97 frames, and had been rounded to 30 by itself.
#[test]
fn many_slides_stay_on_their_times() {
    let dir = TempDir::new("held-slides-many").unwrap();
    let mut project = show(&dir, VideoStandard::Ntsc, [1.0; 4], 0.0);
    let id = *project.slideshows.keys().next().unwrap();
    let assets: Vec<_> = project.assets.keys().copied().collect();
    for index in 4..40 {
        project
            .add_slide(id, assets[index % 4], Tick(TICKS_PER_SECOND))
            .unwrap();
    }
    let title = title(&project, &dir);
    let (cells, lumas) = (cells(&title), lumas(&title));
    assert_eq!(cells.len(), 40);
    assert_eq!(lumas.len(), 1199);
    for (index, start) in cells.iter().enumerate().skip(1) {
        let level = luma(LEVELS[index % 4]);
        let before = luma(LEVELS[(index - 1) % 4]);
        assert!(lumas[*start].abs_diff(level) <= 2, "{index}");
        assert!(lumas[*start - 1].abs_diff(before) <= 2, "{index}");
    }
}

/// A silent sound of `seconds` seconds.
fn silent_wav(path: &Path, seconds: u32) {
    let data = seconds * 192_000;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + data).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16_u32.to_le_bytes());
    out.extend([1, 0, 2, 0]);
    out.extend(48_000_u32.to_le_bytes());
    out.extend(192_000_u32.to_le_bytes());
    out.extend([4, 0, 16, 0]);
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    out.resize(out.len() + data as usize, 0);
    std::fs::write(path, out).unwrap();
}

/// M6.1047: the pictures of a fitted show, counted: every slide is up for the same time, whatever its own length is.
#[test]
fn a_fitted_shows_slides_are_up_equally_long() {
    let dir = TempDir::new("held-slides-equal").unwrap();
    let mut project = show(&dir, VideoStandard::Ntsc, [1.0, 2.0, 5.0, 2.0], 0.0);
    let id = *project.slideshows.keys().next().unwrap();
    let sound = dir.join("music.wav");
    silent_wav(&sound, 6);
    let sound = project.add_asset(&sound).unwrap();
    project.add_slideshow_audio(id, sound).unwrap();
    project.slideshows.get_mut(&id).unwrap().fit_to_audio = true;
    let title = title(&project, &dir);
    let lumas = lumas(&title);
    let up = LEVELS.map(|level| {
        let shown = lumas.iter();
        shown
            .filter(|luma_| luma_.abs_diff(luma(level)) <= 2)
            .count()
    });
    assert_eq!(up, [45, 45, 45, 45]);
}

/// M6.874: in a show stretched (or shrunk) to its music, the last slide's subtitle had stayed for as long as the slide
/// was before, so it went away in the middle of the slide. (M6.1047: the slides of 1, 2, 1 and 2 seconds are then all of
/// one length.)
#[test]
fn a_fitted_slides_subtitle_stays_as_long_as_the_slide() {
    for seconds in [12_u32, 3] {
        let dir = TempDir::new("held-slides-fitted").unwrap();
        let mut project = show(&dir, VideoStandard::Ntsc, [1.0, 2.0, 1.0, 2.0], 0.0);
        let id = *project.slideshows.keys().next().unwrap();
        let sound = dir.join("music.wav");
        silent_wav(&sound, seconds);
        let sound = project.add_asset(&sound).unwrap();
        project.add_slideshow_audio(id, sound).unwrap();
        project.slideshows.get_mut(&id).unwrap().fit_to_audio = true;
        for slide in [0, 3] {
            project.set_slide_subtitle(id, slide, true).unwrap();
        }
        let title = title(&project, &dir);
        let shown: Vec<(f64, f64)> = title.subtitles[0]
            .cues
            .iter()
            .map(|cue| {
                let at = |time: i64| (time - title.first_pts) as f64 / 27_000_000.0;
                (at(cue.start), at(cue.end))
            })
            .collect();
        let quarter = f64::from(seconds) / 4.0;
        let wanted = [(0.0, quarter), (3.0 * quarter, 4.0 * quarter)];
        assert_eq!(shown.len(), 2);
        for (found, wanted) in shown.iter().zip(wanted) {
            assert!(
                (found.0 - wanted.0).abs() < 0.04 && (found.1 - wanted.1).abs() < 0.04,
                "{seconds} s: {shown:?}"
            );
        }
    }
}

/// M6.1048: a show fitted to a sound that is too short for its slides (these would be up for less than a picture each)
/// can be built: each is up for a tenth of a second. The build stopped at two chapters in one GOP.
#[test]
fn a_show_fitted_to_a_short_sound_is_built() {
    let dir = TempDir::new("held-slides-short").unwrap();
    let mut project = show(&dir, VideoStandard::Ntsc, [0.5; 4], 0.0);
    let id = *project.slideshows.keys().next().unwrap();
    let assets: Vec<_> = project.assets.keys().copied().collect();
    for index in 4..40 {
        project
            .add_slide(id, assets[index % 4], Tick(TICKS_PER_SECOND / 2))
            .unwrap();
    }
    let sound = dir.join("click.wav");
    silent_wav(&sound, 1);
    let sound = project.add_asset(&sound).unwrap();
    project.add_slideshow_audio(id, sound).unwrap();
    project.slideshows.get_mut(&id).unwrap().fit_to_audio = true;
    project.settings.first_play = disccraft_project::Link::Slideshow { id };
    let found = title(&project, &dir);
    assert_eq!((cells(&found).len(), lumas(&found).len()), (40, 120));
    let out = dir.join("disc");
    disccraft_dvd::build_video_ts(&project, &out).unwrap();
    let disc = disccraft_vm::load_video_ts(&out.join("VIDEO_TS")).unwrap();
    assert_eq!(disc.titles[0].chapters, 40);
}

/// M6.1048: a DVD title has at most 99 chapters, and a show could not have more slides. The slides from the 99th on
/// are in the last chapter (as Encore has it), each still up for its own time; those of them that were to wait for the
/// viewer play on, and only the show's last one waits.
#[test]
fn the_slides_after_the_99th_are_in_its_chapter() {
    const SLIDES: usize = 103;
    let dir = TempDir::new("held-slides-hundred").unwrap();
    let mut project = show(&dir, VideoStandard::Ntsc, [0.5; 4], 0.0);
    let id = *project.slideshows.keys().next().unwrap();
    let assets: Vec<_> = project.assets.keys().copied().collect();
    for index in 4..SLIDES {
        project
            .add_slide(id, assets[index % 4], Tick(TICKS_PER_SECOND / 2))
            .unwrap();
    }
    project.set_manual_advance(id, true).unwrap();
    project.settings.first_play = disccraft_project::Link::Slideshow { id };
    let found = title(&project, &dir);
    let (cells, lumas) = (cells(&found), lumas(&found));
    assert_eq!(cells.len(), 99);
    // 103 halves of a second at 29.97 pictures each second.
    assert_eq!(lumas.len(), 1543);
    let at = |slide: usize| (slide as f64 * 0.5 * 30_000.0 / 1001.0).round() as usize;
    for slide in 0..SLIDES {
        if slide < 99 {
            assert!(cells[slide].abs_diff(at(slide)) <= 1, "{slide}");
        }
        for picture in [at(slide) + 1, at(slide + 1).min(lumas.len()) - 2] {
            let (shown, level) = (lumas[picture], luma(LEVELS[slide % 4]));
            assert!(shown.abs_diff(level) <= 2, "{slide}: {shown} for {level}");
        }
    }
    // And the disc: what a player finds in its files is what the preview plays.
    let out = dir.join("disc");
    disccraft_dvd::build_video_ts(&project, &out).unwrap();
    let disc = disccraft_vm::load_video_ts(&out.join("VIDEO_TS")).unwrap();
    assert_eq!(disc, disccraft_dvd::preview_model(&project).unwrap());
    assert_eq!(disc.titles[0].chapters, 99);
    // Its program chain: 99 programs of a cell each, every one a still until the viewer goes on.
    let ifo = std::fs::read(out.join("VIDEO_TS/VTS_01_0.IFO")).unwrap();
    let number = |at: usize| u32::from_be_bytes(ifo[at..at + 4].try_into().unwrap()) as usize;
    let chains = number(0xcc) * 2048;
    let chain = chains + number(chains + 12);
    assert_eq!((ifo[chain + 2], ifo[chain + 3]), (99, 99));
    let cells = chain + usize::from(u16::from_be_bytes([ifo[chain + 0xe8], ifo[chain + 0xe9]]));
    for cell in 0..99 {
        assert_eq!(ifo[cells + cell * 24 + 2], 0xff, "{cell}");
    }
}
