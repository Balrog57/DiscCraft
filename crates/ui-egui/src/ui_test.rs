//! M6.618: DiscCraft's whole window driven by a test: drawn headless, its painted texts read, a text found and
//! clicked, file dialogs answered by the test. For the paths the UI sweep ([`crate::sweep_tests`]) seldom reaches,
//! tested one by one.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use craft_dialogs::{Answer, Request};
use std::path::PathBuf;

use crate::DiscCraftApp;
use crate::sandbox::Sandbox;

/// The window's size (points).
const SCREEN: egui::Vec2 = egui::vec2(1600.0, 1000.0);

/// A window of DiscCraft with no project's welcome screen, in the sandbox (no program started, no disc written, no
/// sound played, no update asked for); file dialogs are cancelled unless [`Window::answer_dialogs`] says otherwise.
pub(crate) struct Window {
    pub(crate) ctx: egui::Context,
    pub(crate) app: DiscCraftApp,
    time: f64,
    /// What the last pass painted.
    pub(crate) shown: Vec<(String, egui::Rect)>,
    /// The pictures the last pass painted (a texture and where: the menu viewer's canvas is its menu's).
    pub(crate) images: Vec<(egui::TextureId, egui::Rect)>,
    _sandbox: Sandbox,
}

impl Window {
    pub(crate) fn new() -> Self {
        let sandbox = Sandbox::open();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = DiscCraftApp::new(&ctx);
        app.welcome.open = false;
        // M6.671: the estimate and the check of a pass are there when it is drawn, as they were on this thread.
        app.wait_refresh = true;
        // The standard workspace as it starts (the tests share a settings folder: another test's saved layout, the
        // Menu workspace for one, would hide the panels a test uses).
        app.workspace = crate::workspace::WorkspaceId::default();
        app.dock
            .reset(&crate::workspace::reset_layout(&app.workspace));
        app.dialogs
            .set_override(Some(Box::new(|_request: &Request| Answer::Cancelled)));
        Self {
            ctx,
            app,
            time: 0.0,
            shown: Vec::new(),
            images: Vec::new(),
            _sandbox: sandbox,
        }
    }

    /// File and message dialogs answered by `answer` from now on.
    pub(crate) fn answer_dialogs(&mut self, answer: impl Fn(&Request) -> Answer + 'static) {
        self.app.dialogs.set_override(Some(Box::new(answer)));
    }

    /// Runs an engine command as the app does, panicking with its error.
    pub(crate) fn run(&mut self, id: &str, params: serde_json::Value) -> serde_json::Value {
        self.app
            .run_command_for(id, params.clone())
            .unwrap_or_else(|error| panic!("{id} {params}: {error}"))
    }

    /// A timeline of a video whose file is not there (so of a length nobody knows), put into the project; its id.
    pub(crate) fn timeline_with_video(&mut self) -> u64 {
        let project = &mut self.app.session.project;
        let video = project.add_asset(std::path::Path::new("main.m2v")).unwrap();
        project.add_timeline(video, None).unwrap().0
    }

    /// One pass of the window with `events`; what it painted is in [`Self::shown`].
    pub(crate) fn pass(&mut self, events: Vec<egui::Event>) -> &[(String, egui::Rect)] {
        self.pass_with(|input| input.events = events)
    }

    /// One pass with files dragged over the window (not yet dropped).
    pub(crate) fn hover_files(&mut self, files: &[PathBuf]) -> &[(String, egui::Rect)] {
        let hovered = files
            .iter()
            .map(|path| egui::HoveredFile {
                path: Some(path.clone()),
                ..Default::default()
            })
            .collect();
        self.pass_with(|input| input.hovered_files = hovered)
    }

    /// One pass with `files` dropped on the window, then a few to settle.
    pub(crate) fn drop_files(&mut self, files: &[PathBuf]) -> &[(String, egui::Rect)] {
        let dropped = files
            .iter()
            .map(|path| -> egui::DroppedFileHandle { std::sync::Arc::new(Dropped(path.clone())) })
            .collect();
        let _ = self.pass_with(|input| input.dropped_files = dropped);
        self.settle()
    }

    /// One pass of the window with the input `change` sets.
    fn pass_with(&mut self, change: impl FnOnce(&mut egui::RawInput)) -> &[(String, egui::Rect)] {
        self.time += 0.25;
        let mut input = egui::RawInput {
            time: Some(self.time),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            ..Default::default()
        };
        change(&mut input);
        let app = &mut self.app;
        let mut output = self.ctx.run_ui(input, |ui| app.ui(ui));
        app.dialogs.show_pending(None::<&eframe::Frame>);
        output.textures_delta.clear();
        let mut shown = Vec::new();
        let mut pictures = Vec::new();
        for clipped in &output.shapes {
            texts(&clipped.shape, clipped.clip_rect, &mut shown);
            images(&clipped.shape, &mut pictures);
        }
        self.shown = shown;
        self.images = pictures;
        &self.shown
    }

    /// A few passes with no input (what a gesture opened is laid out and drawn).
    pub(crate) fn settle(&mut self) -> &[(String, egui::Rect)] {
        for _ in 0..3 {
            let _ = self.pass(Vec::new());
        }
        &self.shown
    }

    /// Passes until the media files opened are read (their status line is over), at most 10 s.
    pub(crate) fn settle_media(&mut self) -> &[(String, egui::Rect)] {
        let reading = crate::i18n::tl!("Reading media…");
        let started = std::time::Instant::now();
        while (self.app.media_pending || self.app.status == reading)
            && started.elapsed() < std::time::Duration::from_secs(10)
        {
            let _ = self.pass(Vec::new());
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        self.settle()
    }

    /// Whether the last pass painted `text`.
    pub(crate) fn shows(&self, text: &str) -> bool {
        self.shown.iter().any(|(painted, _)| painted == text)
    }

    /// Clicks the last of the texts `text` the last pass painted (a dialog's button is drawn above the window's),
    /// then lets the window settle.
    pub(crate) fn click(&mut self, text: &str) -> &[(String, egui::Rect)] {
        self.click_with(text, egui::PointerButton::Primary)
    }

    /// Right-clicks the last of the texts `text` (its context menu opens), then lets the window settle.
    pub(crate) fn right_click(&mut self, text: &str) -> &[(String, egui::Rect)] {
        let at = self.text_at(text);
        self.click_at(at, egui::PointerButton::Secondary)
    }

    /// Right-clicks the first of the texts `text` painted (a panel's row before the same name in Properties).
    pub(crate) fn right_click_first(&mut self, text: &str) -> &[(String, egui::Rect)] {
        let at = self
            .shown
            .iter()
            .find(|(painted, _)| painted == text)
            .map(|(_, rect)| rect.center())
            .unwrap_or_else(|| panic!("no {text:?} in the window"));
        self.click_at(at, egui::PointerButton::Secondary)
    }

    fn click_with(&mut self, text: &str, which: egui::PointerButton) -> &[(String, egui::Rect)] {
        let at = self.text_at(text);
        self.click_at(at, which)
    }

    /// Presses `which` at `at` and lets it go (a pass each), then lets the window settle.
    pub(crate) fn click_at(
        &mut self,
        at: egui::Pos2,
        which: egui::PointerButton,
    ) -> &[(String, egui::Rect)] {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: which,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = self.pass(vec![egui::Event::PointerMoved(at), button(true)]);
        let _ = self.pass(vec![button(false)]);
        self.settle()
    }
}

impl Window {
    /// Presses `key` with `modifiers` held (held keys are their own event, as the platform sends them), then lets the
    /// window settle.
    pub(crate) fn press(
        &mut self,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) -> &[(String, egui::Rect)] {
        let event = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        let mut events = Vec::new();
        if modifiers != egui::Modifiers::NONE {
            events.push(egui::Event::ModifiersChanged(modifiers));
        }
        events.extend([event(true), event(false)]);
        if modifiers != egui::Modifiers::NONE {
            events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        }
        let _ = self.pass(events);
        self.settle()
    }

    /// Where `rect` of the menu in the viewer is on the screen: the menu's picture is the canvas (the frame's pixels are
    /// not square, so x and y scale apart).
    pub(crate) fn on_menu_canvas(&self, rect: disccraft_project::Rect) -> egui::Rect {
        let cached = self
            .app
            .menu_texture
            .as_ref()
            .expect("a menu in the viewer");
        let canvas = self
            .images
            .iter()
            .find(|(texture, _)| *texture == cached.handle.id())
            .map(|(_, rect)| *rect)
            .expect("the menu's picture painted");
        crate::menu_editor::to_canvas(rect, (cached.width, cached.height), canvas)
    }

    /// Where the last pass painted the last of the texts `text` (its centre).
    pub(crate) fn text_at(&self, text: &str) -> egui::Pos2 {
        self.shown
            .iter()
            .rev()
            .find(|(painted, _)| painted == text)
            .map(|(_, rect)| rect.center())
            .unwrap_or_else(|| {
                let painted: Vec<&String> = self.shown.iter().map(|(painted, _)| painted).collect();
                panic!("no {text:?} in the window: {painted:?}")
            })
    }

    /// Presses the primary button at `from`, moves to `to` in a few steps (a pass each) and lets go there, then lets
    /// the window settle.
    pub(crate) fn drag(&mut self, from: egui::Pos2, to: egui::Pos2) -> &[(String, egui::Rect)] {
        let button = |at, pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = self.pass(vec![egui::Event::PointerMoved(from), button(from, true)]);
        for step in 1..=4_u8 {
            let at = from + (to - from) * (f32::from(step) / 4.0);
            let _ = self.pass(vec![egui::Event::PointerMoved(at)]);
        }
        let _ = self.pass(vec![button(to, false)]);
        self.settle()
    }

    /// Clicks the field showing `field`, selects what it holds, types `typed` over it and presses Enter.
    pub(crate) fn type_into(&mut self, field: &str, typed: &str) -> &[(String, egui::Rect)] {
        let _ = self.click(field);
        let _ = self.press(egui::Key::A, egui::Modifiers::COMMAND);
        let _ = self.pass(vec![egui::Event::Text(typed.to_owned())]);
        self.press(egui::Key::Enter, egui::Modifiers::NONE)
    }
}

/// A file dropped on the window: its path (as the native integration gives it).
#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|error| error.to_string())
    }
}

/// The pictures painted: a texture and where.
fn images(shape: &egui::Shape, out: &mut Vec<(egui::TextureId, egui::Rect)>) {
    match shape {
        egui::Shape::Mesh(mesh) => out.push((mesh.texture_id, mesh.calc_bounds())),
        egui::Shape::Rect(rect) if rect.brush.is_some() => {
            out.push((rect.fill_texture_id(), rect.rect))
        }
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| images(shape, out)),
        egui::Shape::PaintChunk(shapes) => {
            for clipped in shapes.iter() {
                let mut inner = Vec::new();
                images(&clipped.shape, &mut inner);
                out.extend(
                    inner.into_iter().map(|(texture, rect)| {
                        (texture, clipped.transform_after_tessellation * rect)
                    }),
                );
            }
        }
        _ => {}
    }
}

/// The texts painted (what they say, where they are seen: inside the clip rectangle).
fn texts(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<(String, egui::Rect)>) {
    match shape {
        egui::Shape::Text(text) => {
            let rect = text.visual_bounding_rect().intersect(clip);
            if rect.is_positive() {
                out.push((text.galley.text().to_owned(), rect));
            }
        }
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, clip, out)),
        // The egui fork's paint chunks: their shapes moved by the chunk's transform and clipped by its rectangle.
        egui::Shape::PaintChunk(shapes) => {
            for clipped in shapes.iter() {
                let mut inner = Vec::new();
                texts(&clipped.shape, egui::Rect::EVERYTHING, &mut inner);
                for (text, rect) in inner {
                    let rect = (clipped.transform_after_tessellation * rect)
                        .intersect(clipped.clip_rect)
                        .intersect(clip);
                    if rect.is_positive() {
                        out.push((text, rect));
                    }
                }
            }
        }
        _ => {}
    }
}
