//! M6.1000: writing a disc gone through in the window as a user does it, with a made-up recorder in place of the
//! computer's ([`crate::disc_writer::Drives`]): its discs, how each writing ends, and what it was asked to write.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use crate::build_source::SourceKind;
use crate::disc_writer::{Drives, WriterPrompt};
use crate::i18n::{tl, tlf};
use crate::ui_test::Window;
use disccraft_platform::burn::{BurnError, BurnRequest, BurnStep, Media, MediaKind, Recorder};
use disccraft_test_support::TempDir;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A recorder that is not there.
#[derive(Default)]
pub(crate) struct MadeUp {
    /// How the writings end, in turn (one past them is written well).
    ends: Mutex<VecDeque<BurnError>>,
    /// The step a writing waits in until it is let go (`go`) or stopped.
    step: Mutex<Option<BurnStep>>,
    go: AtomicBool,
    /// What was written: the request, and the image's bytes at that moment.
    written: Mutex<Vec<(BurnRequest, Vec<u8>)>>,
}

impl Drives for MadeUp {
    fn recorders(&self) -> Result<Vec<Recorder>, BurnError> {
        Ok(vec![Recorder {
            id: "made-up".to_owned(),
            name: "MADE UP BD-RE".to_owned(),
            drives: vec!["X:\\".to_owned()],
        }])
    }

    fn media(&self, recorder: &str) -> Result<Option<Media>, BurnError> {
        assert_eq!(recorder, "made-up");
        Ok(Some(Media {
            kind: MediaKind::DvdMinusR,
            supported: true,
            blank: true,
            free_bytes: 4_707_319_808,
            total_bytes: 4_707_319_808,
            write_speeds: vec![11_080, 5_540],
            layer_boundary: None,
        }))
    }

    fn writes(&self) -> bool {
        true
    }

    fn burn(
        &self,
        request: &BurnRequest,
        progress: Arc<dyn Fn(BurnStep, f32) + Send + Sync>,
        cancel: Arc<AtomicBool>,
    ) -> Result<(), BurnError> {
        let bytes =
            std::fs::read(&request.image).map_err(|error| BurnError::Image(error.to_string()))?;
        self.written.lock().unwrap().push((request.clone(), bytes));
        let step = *self.step.lock().unwrap();
        if let Some(step) = step {
            progress(step, 0.25);
            while !self.go.load(Ordering::SeqCst) {
                if cancel.load(Ordering::SeqCst) {
                    return Err(BurnError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        match self.ends.lock().unwrap().pop_front() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

/// A window that writes discs in the made-up recorder, the Build panel in front.
fn window(recorder: &Arc<MadeUp>) -> Window {
    let mut window = Window::new();
    window.app.disc.drives = Arc::clone(recorder) as Arc<dyn Drives>;
    window.app.disc.chosen = true;
    window.app.show_panel(crate::workspace::Panel::Build);
    let _ = window.settle();
    window
}

/// Passes until `done` (two minutes at most).
fn until(window: &mut Window, done: impl Fn(&Window) -> bool) {
    let started = Instant::now();
    while !done(window) {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "{} {:?}",
            window.app.status,
            window.app.disc.prompt
        );
        let _ = window.pass(Vec::new());
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = window.settle();
}

/// The source's own disc image, two sectors of it.
fn image(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("made before.iso");
    std::fs::write(&path, vec![7_u8; 4096]).unwrap();
    path
}

/// The recorder and its disc are shown; each copy is written once its disc is in, verified, and the image of the
/// Source stays; a writing that fails says why and is tried again with the same image.
#[test]
fn copies_are_written_one_after_the_other() {
    let dir = TempDir::new("writer-copies").unwrap();
    let recorder = Arc::new(MadeUp::default());
    let mut window = window(&recorder);
    assert!(window.shows("X: MADE UP BD-RE"), "{:?}", window.shown);
    let free = crate::build_panel::format_bytes(4_707_319_808);
    assert!(window.shows(&tlf!(
        "{kind}, blank, {free} free",
        kind = "DVD-R",
        free = free
    )));

    let source = image(dir.path());
    window.app.build_source.kind = SourceKind::Image;
    window.app.build_source.image = source.display().to_string();
    window.app.disc.copies = 2;
    window.app.disc.speed = Some(5_540);
    window.app.request_build();
    until(&mut window, |window| window.app.disc.prompt.is_some());
    assert_eq!(window.app.disc.prompt, Some(WriterPrompt::NextCopy));
    let ask = tlf!(
        "Insert a blank disc for copy {copy} of {copies}.",
        copy = 2,
        copies = 2
    );
    assert!(window.shows(&ask), "{:?}", window.shown);

    // The second disc is bad, the third is written.
    recorder
        .ends
        .lock()
        .unwrap()
        .push_back(BurnError::Drive("bad disc".to_owned()));
    let _ = window.click(tl!("Write"));
    until(&mut window, |window| {
        matches!(window.app.disc.prompt, Some(WriterPrompt::Failed(_)))
    });
    assert!(window.shows(&tlf!(
        "The recorder failed: {message}",
        message = "bad disc"
    )));
    let _ = window.click(tl!("Try Again"));
    until(&mut window, |window| !window.app.disc.is_busy());
    assert_eq!(
        window.app.status,
        tlf!("{copies} discs written and verified", copies = 2)
    );
    let written = recorder.written.lock().unwrap();
    assert_eq!(written.len(), 3);
    for (request, bytes) in written.iter() {
        assert_eq!(
            (request.image.as_path(), request.speed),
            (source.as_path(), Some(5_540))
        );
        assert!(request.verify && request.eject && !request.erase_rewritable);
        assert_eq!(bytes.len(), 4096);
    }
    assert!(source.is_file());
}

/// While a disc is written the dialog shows how far it is and the keys go nowhere; Stop while it is read back leaves
/// it written and says so.
#[test]
fn a_writing_is_stopped_while_the_disc_is_read_back() {
    let dir = TempDir::new("writer-stop").unwrap();
    let recorder = Arc::new(MadeUp::default());
    *recorder.step.lock().unwrap() = Some(BurnStep::Verifying);
    let mut window = window(&recorder);
    window.app.build_source.kind = SourceKind::Image;
    window.app.build_source.image = image(dir.path()).display().to_string();
    window.app.request_build();
    let shown = format!("{}  25%", tl!("Verifying the disc"));
    until(&mut window, |window| window.shows(&shown));
    let timelines = window.app.session.project.timelines.len();
    let _ = window.press(egui::Key::T, egui::Modifiers::COMMAND);
    let _ = window.press(egui::Key::Escape, egui::Modifiers::NONE);
    assert_eq!(window.app.session.project.timelines.len(), timelines);
    assert!(
        window.app.disc.is_writing(),
        "Escape does not stop a writing"
    );
    let _ = window.click(tl!("Stop"));
    until(&mut window, |window| !window.app.disc.is_busy());
    assert_eq!(
        window.app.status,
        tl!("Verify stopped: the disc is written and closed, but not verified")
    );
}

/// A disc of a folder made before: its image is made, written and removed; closing DiscCraft at the question between
/// two copies removes it too (it stayed beside the project, as large as the disc), and a disc whose image cannot be
/// made says why in the dialog any failed build has (it was only in the status bar).
#[test]
fn a_session_leaves_no_image_and_a_failed_build_says_so() {
    let dir = TempDir::new("writer-image").unwrap();
    let video_ts = dir.join("made").join("VIDEO_TS");
    std::fs::create_dir_all(&video_ts).unwrap();
    for (name, bytes) in disccraft_test_support::dvd_files() {
        std::fs::write(video_ts.join(name), bytes).unwrap();
    }
    let recorder = Arc::new(MadeUp::default());
    let mut window = window(&recorder);
    window.app.session.path = Some(dir.join("Film.dcproj"));
    window.app.build_source.kind = SourceKind::Folder;
    window.app.build_source.folder = video_ts.display().to_string();
    window.app.disc.copies = 2;
    window.app.request_build();
    until(&mut window, |window| window.app.disc.prompt.is_some());
    let made = window.app.disc.image.clone().unwrap();
    assert!(made.is_file() && made.starts_with(dir.path()), "{made:?}");
    assert_eq!(recorder.written.lock().unwrap()[0].0.image, made);
    assert!(
        !window.app.update_may_start(),
        "no update over a disc to come"
    );
    let _ = window.app.close_decision();
    assert!(!made.exists(), "the image stays when DiscCraft closes");
    assert!(!window.app.disc.is_busy());

    // M6.1000: minimized (no pass of the window), the disc of a finished build is written all the same.
    window.app.disc.copies = 1;
    window.app.request_build();
    assert!(window.app.disc.building);
    let started = Instant::now();
    while window.app.disc.is_busy() {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "{}",
            window.app.status
        );
        let _ = window.hidden_pass();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(recorder.written.lock().unwrap().len(), 2);
    assert_eq!(window.app.status, tl!("Disc written and verified"));
    let _ = window.settle();

    window.app.build_source.folder = dir.join("not there").display().to_string();
    window.app.request_build();
    until(&mut window, |window| !window.app.job_running());
    assert!(window.shows(tl!("Build Failed")), "{:?}", window.shown);
    assert!(!window.app.disc.is_busy());
}
