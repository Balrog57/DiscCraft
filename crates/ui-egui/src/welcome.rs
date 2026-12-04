//! Start screen (docs/ui-parity.md §2.1). The New Project dialog it opens lives in [`crate::new_project`].

use crate::widgets::CraftMenuRows as _;
use crate::widgets::CraftTips as _;
use std::path::{Path, PathBuf};

use crate::i18n::tl;
use crate::new_project::{FormAction, NewProjectForm, draw_new_project};
use crate::widgets::DialogAnswer;
use craft_ui::sections::DialogRole;
use egui::{Align2, FontId, ScrollArea, Sense, Ui, vec2};

/// The room inside the recent projects' list.
const LIST_PADDING: f32 = 2.0;
/// The rounding of a recent project's row under the pointer.
const ROW_RADIUS: f32 = 3.0;
/// The size of a recent project's name.
const NAME_TEXT: f32 = 13.5;
/// The size of the date it last changed.
const DATE_TEXT: f32 = 11.5;
/// The size of its folder.
const FOLDER_TEXT: f32 = 11.0;
/// The size of New Project and Open Project.
const START_BUTTON: egui::Vec2 = vec2(160.0, 48.0);

/// State of the start screen and the New Project dialog.
#[derive(Clone, Debug, Default)]
pub(crate) struct Welcome {
    /// The start dialog is shown.
    pub(crate) open: bool,
    /// The New Project dialog is shown with this form.
    pub(crate) new_project: Option<NewProjectForm>,
}

/// What the user chose this frame.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum WelcomeChoice {
    /// OK in the New Project dialog.
    NewProject(Box<NewProjectForm>),
    /// OK in the Project Settings dialog.
    ProjectSettings(Box<NewProjectForm>),
    /// "Open Project…" (the app shows its file dialog).
    Open,
    /// A recent project was clicked.
    OpenRecent(PathBuf),
    /// "Remove from List" on a recent project (the start dialog stays open).
    Forget(PathBuf),
    /// "Exit".
    Exit,
}

impl Welcome {
    /// A welcome state that is open (used at startup).
    pub(crate) fn opened() -> Self {
        Self {
            open: true,
            ..Default::default()
        }
    }

    /// Open the Project Settings dialog for the open project.
    /// The folder chosen with the New Project dialog's Browse… (M9.64: the answer comes on a later frame).
    pub(crate) fn set_location(&mut self, folder: String) {
        if let Some(form) = self.new_project.as_mut() {
            form.location = folder;
        }
    }

    pub(crate) fn start_project_settings(&mut self, form: NewProjectForm) {
        self.new_project = Some(form);
    }

    /// Open the New Project dialog (also used by File ▸ New ▸ Project).
    pub(crate) fn start_new_project(&mut self, recent: &[PathBuf]) {
        self.new_project = Some(NewProjectForm::new(recent));
    }

    /// Draw whichever dialog is open and return the user's choice. The New Project dialog, when open, is drawn
    /// instead of the start dialog. Cancel or Esc in the New Project dialog goes back to the start dialog if it was
    /// open; choosing anything closes both dialogs.
    pub(crate) fn show(&mut self, ui: &mut Ui, recent: &[PathBuf]) -> Option<WelcomeChoice> {
        if self.new_project.is_some() {
            return self.show_new_project(ui);
        }

        if self.open {
            return self.show_start(ui, recent);
        }

        None
    }

    /// Draw the start dialog.
    fn show_start(&mut self, ui: &mut Ui, recent: &[PathBuf]) -> Option<WelcomeChoice> {
        // M9.90: the product's name in the title band with its version after it, Exit in the footer.
        let mut inner = None;
        let answer = crate::widgets::dialog("welcome", "DiscCraft")
            .title_note(env!("CARGO_PKG_VERSION"))
            .button(tl!("Exit"), DialogRole::Other)
            .show(ui, |ui| {
                ui.set_width(DIALOG_WIDTH);
                ui.label(tl!("Recent Projects"));
                inner = draw_recent(ui, recent);
                ui.add_space(crate::theme::WIDE_GAP);
                if let Some(choice) = draw_start_actions(ui, self, recent) {
                    inner = Some(choice);
                }
            });
        match answer {
            DialogAnswer::Picked(_) => inner = Some(WelcomeChoice::Exit),
            DialogAnswer::Closed => {
                self.open = false;
                return None;
            }
            DialogAnswer::Open => {}
        }

        // Taking a project off the list keeps the start dialog.
        if matches!(inner, Some(WelcomeChoice::Forget(_))) {
            return inner;
        }

        if inner.is_some() {
            self.open = false;
            self.new_project = None;
        }

        inner
    }

    /// Draw the New Project dialog.
    fn show_new_project(&mut self, ui: &mut Ui) -> Option<WelcomeChoice> {
        let (title, valid) = match &self.new_project {
            Some(form) if form.settings => (tl!("Project Settings"), form.is_valid()),
            Some(form) => (tl!("New Project"), form.is_valid()),
            None => return None,
        };
        let answer = crate::widgets::dialog("new_project", title)
            .button_if(tl!("OK"), DialogRole::Accept, valid)
            .button(tl!("Cancel"), DialogRole::Cancel)
            .show(ui, |ui| {
                ui.set_width(500.0);
                if let Some(form) = self.new_project.as_mut() {
                    draw_new_project(ui, form);
                }
            });
        let action = match answer.accepted() {
            Some(true) => Some(FormAction::Ok),
            Some(false) => Some(FormAction::Cancel),
            None => None,
        };

        match action {
            Some(FormAction::Ok) => {
                let form = self.new_project.take()?;
                if form.settings {
                    return Some(WelcomeChoice::ProjectSettings(Box::new(form)));
                }
                self.open = false;
                Some(WelcomeChoice::NewProject(Box::new(form)))
            }
            Some(FormAction::Cancel) => {
                self.new_project = None;
                None
            }
            None => None,
        }
    }
}

/// Width of the start dialog.
const DIALOG_WIDTH: f32 = 560.0;
/// Height of one recent project row (name and date on the first line, folder on the second).
const ROW_HEIGHT: f32 = 42.0;
/// Rows shown before the list scrolls.
const VISIBLE_ROWS: f32 = 6.0;
/// Longest folder text in a row, in characters; longer folders keep their last folders after "…".
const FOLDER_CHARS: usize = 60;

/// A recent project as the list shows it.
#[derive(Clone, Debug, PartialEq)]
struct RecentEntry {
    /// The project's name (its file name without `.dcproj`).
    name: String,
    /// The folder it is in, shortened to fit.
    folder: String,
    /// When the file last changed, on this computer's clock; `None` when the file is not there.
    modified: Option<String>,
}

impl RecentEntry {
    fn new(path: &Path) -> Self {
        let modified = std::fs::metadata(path)
            .ok()
            .filter(std::fs::Metadata::is_file)
            .map(|meta| {
                meta.modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .and_then(|since| i64::try_from(since.as_secs()).ok())
                    .map(crate::project_panel::modified_text)
                    .unwrap_or_default()
            });
        Self {
            name: recent_label(path),
            folder: path
                .parent()
                .map(|folder| short_folder(folder, FOLDER_CHARS))
                .unwrap_or_default(),
            modified,
        }
    }
}

/// `folder` in at most `limit` characters: whole, or "…" and as many of its last folders as fit (at least the
/// last one), so projects of the same name are told apart by where they are.
fn short_folder(folder: &Path, limit: usize) -> String {
    let whole = folder.display().to_string();
    if whole.chars().count() <= limit {
        return whole;
    }
    let separator = std::path::MAIN_SEPARATOR.to_string();
    let parts: Vec<String> = folder
        .components()
        .filter_map(|part| match part {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let mut kept: Vec<&str> = Vec::new();
    let mut length = 1usize; // "…"
    for part in parts.iter().rev() {
        let added = part.chars().count() + separator.chars().count();
        if !kept.is_empty() && length + added > limit {
            break;
        }
        kept.push(part);
        length += added;
    }
    kept.reverse();
    format!("…{separator}{}", kept.join(&separator))
}

/// Draw the recent projects list and return a choice when one is clicked, or removed with its context menu.
fn draw_recent(ui: &mut Ui, recent: &[PathBuf]) -> Option<WelcomeChoice> {
    if recent.is_empty() {
        ui.label(tl!("No recent projects"));
        return None;
    }

    let mut choice = None;
    let height = ROW_HEIGHT * VISIBLE_ROWS.min(recent.len() as f32);

    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .inner_margin(LIST_PADDING)
        .show(ui, |ui| {
            ScrollArea::vertical()
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    // Rows touch, so the list shows whole rows until it scrolls.
                    crate::theme::item_gap_y(ui, 0.0);
                    for path in recent {
                        if let Some(picked) = recent_row(ui, path) {
                            choice = Some(picked);
                        }
                    }
                });
        });

    choice
}

/// One row of the recent list: the name and when it last changed, the folder below. A project that is no longer
/// there is dimmed and cannot be opened; any can be taken off the list from its context menu.
fn recent_row(ui: &mut Ui, path: &Path) -> Option<WelcomeChoice> {
    let entry = RecentEntry::new(path);
    let exists = entry.modified.is_some();
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    let response = response.tip(path.display().to_string());

    let visuals = ui.visuals();
    if response.hovered() && exists {
        ui.painter()
            .rect_filled(rect, ROW_RADIUS, visuals.widgets.hovered.weak_bg_fill);
    }
    let strong = if exists {
        visuals.strong_text_color()
    } else {
        visuals.weak_text_color()
    };
    let weak = visuals.weak_text_color();
    let left = rect.left() + 10.0;
    let right = rect.right() - 10.0;
    let first = rect.top() + 12.0;
    let second = rect.top() + 29.0;
    let painter = ui.painter();
    painter.text(
        egui::pos2(left, first),
        Align2::LEFT_CENTER,
        &entry.name,
        FontId::proportional(NAME_TEXT),
        strong,
    );
    let when = entry
        .modified
        .clone()
        .unwrap_or_else(|| tl!("Not found").to_owned());
    painter.text(
        egui::pos2(right, first),
        Align2::RIGHT_CENTER,
        when,
        FontId::proportional(DATE_TEXT),
        weak,
    );
    painter.text(
        egui::pos2(left, second),
        Align2::LEFT_CENTER,
        &entry.folder,
        FontId::proportional(FOLDER_TEXT),
        weak,
    );

    let mut choice = None;
    crate::widgets::context_menu(ui, &response, &entry.name, |ui| {
        if ui.menu_item(tl!("Remove from List")).clicked() {
            choice = Some(WelcomeChoice::Forget(path.to_path_buf()));
        }
    });
    if response.clicked() && exists {
        choice = Some(WelcomeChoice::OpenRecent(path.to_path_buf()));
    }
    choice
}

/// Draw the two main start-screen buttons.
fn draw_start_actions(
    ui: &mut Ui,
    welcome: &mut Welcome,
    recent: &[PathBuf],
) -> Option<WelcomeChoice> {
    let mut choice = None;

    ui.horizontal(|ui| {
        if ui
            .add_sized(
                START_BUTTON,
                crate::theme::dialog_button(tl!("New Project")),
            )
            .clicked()
        {
            welcome.start_new_project(recent);
        }

        if ui
            .add_sized(
                START_BUTTON,
                crate::theme::dialog_button(tl!("Open Project…")),
            )
            .clicked()
        {
            choice = Some(WelcomeChoice::Open);
        }
    });

    choice
}

/// Return a short label for a recent project path.
fn recent_label(path: &Path) -> String {
    match path.file_stem() {
        Some(stem) => stem.to_string_lossy().into_owned(),
        None => path.display().to_string(),
    }
}

/// Put `path` at the front of `list`, removing an equal entry, and keep at most `limit` entries.
pub(crate) fn add_recent(list: &mut Vec<PathBuf>, path: &Path, limit: usize) {
    let path = path.to_path_buf();
    list.retain(|existing| existing != &path);
    list.insert(0, path);
    list.truncate(limit);
}

#[cfg(test)]
mod tests {
    use super::{Welcome, add_recent};
    use std::path::{Path, PathBuf};

    /// M6.621: the welcome screen's recent projects: one that is there opens with a click; one that is gone says "Not
    /// found", does not open, and its context menu takes it off the list.
    #[test]
    fn a_recent_project_opens_and_a_gone_one_is_taken_off_the_list() {
        #![allow(clippy::unwrap_used)]
        use crate::i18n::tl;
        let dir = std::env::temp_dir().join(format!("disccraft-welcome-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let kept = dir.join("Kept Disc.dcproj");
        let gone = dir.join("Gone Disc.dcproj");
        let mut window = crate::ui_test::Window::new();
        let _ = window.run("file.saveAs", serde_json::json!({ "path": kept }));
        // File ▸ Close Project: the welcome screen.
        window.app.close_project();
        window.app.recent = vec![gone.clone(), kept.clone()];
        let _ = window.settle();
        assert!(
            window.shows("Kept Disc") && window.shows("Gone Disc"),
            "{:?}",
            window.shown
        );
        assert!(window.shows(tl!("Not found")));

        let _ = window.click("Gone Disc");
        assert!(
            window.app.welcome.open,
            "a project that is gone does not open"
        );
        let _ = window.right_click("Gone Disc");
        let _ = window.click(tl!("Remove from List"));
        assert!(
            !window.app.recent.contains(&gone),
            "{:?}",
            window.app.recent
        );

        // (Taking one off goes through the settings file, which the test's list was never in.)
        window.app.recent = vec![kept.clone()];
        let _ = window.settle();
        let _ = window.click("Kept Disc");
        assert_eq!(window.app.session.path.as_deref(), Some(kept.as_path()));
        assert!(!window.app.welcome.open);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn add_recent_moves_to_front_and_truncates() {
        let mut list = vec![PathBuf::from("b"), PathBuf::from("a")];
        add_recent(&mut list, Path::new("a"), 10);
        assert_eq!(list, vec![PathBuf::from("a"), PathBuf::from("b")]);

        let mut list = vec![PathBuf::from("a"), PathBuf::from("b")];
        add_recent(&mut list, Path::new("c"), 2);
        assert_eq!(list, vec![PathBuf::from("c"), PathBuf::from("a")]);
    }

    #[test]
    fn long_folders_keep_their_last_folders() {
        use super::short_folder;
        let sep = std::path::MAIN_SEPARATOR;
        let short = Path::new("C:/discs");
        assert_eq!(short_folder(short, 60), short.display().to_string());

        let long: PathBuf = ["C:", "work", "DiscCraft", "target", "demo", "bluray-wide"]
            .iter()
            .collect();
        // "…/target/demo/bluray-wide" is 25 characters; one fewer drops "target".
        let shown = short_folder(&long, 25);
        assert_eq!(shown, format!("…{sep}target{sep}demo{sep}bluray-wide"));
        assert_eq!(
            short_folder(&long, 24),
            format!("…{sep}demo{sep}bluray-wide")
        );
        // The last folder stays even when it alone is too long.
        let deep: PathBuf = ["C:", "a", "a-very-long-folder-name-indeed"]
            .iter()
            .collect();
        assert_eq!(
            short_folder(&deep, 10),
            format!("…{sep}a-very-long-folder-name-indeed")
        );
    }

    #[test]
    fn a_missing_project_has_no_date() {
        use super::RecentEntry;
        let entry = RecentEntry::new(Path::new("Z:/nowhere/名称未設定.dcproj"));
        assert_eq!(entry.name, "名称未設定");
        assert_eq!(entry.modified, None);
    }

    #[test]
    fn opened_is_open() {
        assert!(Welcome::opened().open);
    }

    #[test]
    fn start_new_project_opens_the_form() {
        let mut welcome = Welcome::default();
        welcome.start_new_project(&[PathBuf::from("C:/discs/a/a.dcproj")]);
        let location = welcome.new_project.map(|form| form.location);
        assert_eq!(
            location.map(PathBuf::from),
            Some(PathBuf::from("C:/discs/a"))
        );
    }
}
