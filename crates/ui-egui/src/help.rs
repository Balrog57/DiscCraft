//! ヘルプメニュー（FilmCraft のヘルプメニューと同じ並び）: ArtCraft の Discord に参加… / ArtCraft の Web サイト /
//! GitHub の DiscCraft / 問題を報告… / ログファイルを表示… / システム互換性レポート… / アップデートを確認… /
//! DiscCraft について / DiscCraft ヘルプ…（F1）。
//!
//! FilmCraft の「getartcraft.com の FilmCraft」にあたる項目はない（getartcraft.com に DiscCraft のページがない）。
//! 「アップデートを確認…」は、このビルドの版を示して GitHub のリリースを開く（FilmCraft のように自分で確かめて
//! 入れ替えることはしない: DiscCraft は通信の部品を持たず、リリースはインストーラーではなく exe そのもの）。

use crate::actions::Action;
use crate::app::DiscCraftApp;
use crate::i18n::{Language, tl, tlf};
use crate::widgets::CraftTips as _;
use crate::widgets::CraftWidgets as _;

use craft_ui::sections::DialogRole;
use egui::Context;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The ArtCraft community Discord (the same as FilmCraft's Help menu).
pub(crate) const DISCORD: &str = "https://discord.gg/artcraft";
/// The ArtCraft website.
pub(crate) const WEBSITE: &str = "https://getartcraft.com";
/// DiscCraft's public repository.
pub(crate) const GITHUB: &str = "https://github.com/mOqOm/DiscCraft";
/// Where problems are reported.
pub(crate) const ISSUES: &str = "https://github.com/mOqOm/DiscCraft/issues";

/// The user manual in the interface's language.
pub(crate) fn manual_url(language: Language) -> &'static str {
    match language {
        Language::Ja => "https://github.com/mOqOm/DiscCraft/blob/main/docs/manual/ja/README.md",
        Language::En => "https://github.com/mOqOm/DiscCraft/blob/main/docs/manual/en/README.md",
    }
}

/// The release this build was made for: `DISCCRAFT_RELEASE` when the published executables are built (for
/// example `v0.1.0-alpha.5`); `None` for a build from the source.
pub(crate) fn release_tag() -> Option<&'static str> {
    option_env!("DISCCRAFT_RELEASE").filter(|tag| !tag.trim().is_empty())
}

/// The version as people see it: the package version and the release, or that it is a build from the source.
pub(crate) fn version_text() -> String {
    match release_tag() {
        Some(tag) => format!("{} ({tag})", env!("CARGO_PKG_VERSION")),
        None => format!(
            "{} ({})",
            env!("CARGO_PKG_VERSION"),
            tl!("development build")
        ),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Session log (Help ▸ Reveal Log Files…)
// ---------------------------------------------------------------------------------------------------------------

/// The log file this run writes (craft-platform's `disccraft.log`, or `disccraft-<pid>.log` beside a running
/// DiscCraft), once it is open.
static LOG_FILE: OnceLock<PathBuf> = OnceLock::new();

/// Adds a line to the log (one line however many lines `text` has): the commands run, their errors and the status
/// messages (M9.73: through the `log` crate into craft-platform's log file).
pub(crate) fn log(text: &str) {
    log::info!("{}", text.replace(['\r', '\n'], " "));
}

/// The folder of the logs: `disccraft.log` of this run, `disccraft.1.log` and `.2.log` of the two before, and
/// `crash-<day>.log` with what went wrong when DiscCraft ended unexpectedly.
pub(crate) fn logs_dir() -> Option<PathBuf> {
    crate::workspace::settings_dir().map(|dir| dir.join("logs"))
}

/// Keeps what media files were found to be (length, picture size, thumbnails) between runs, in a folder beside
/// the settings, so a project with long videos opens without reading them again. Called once by the application
/// at start (not by tests, which leave the user's folders alone).
pub fn enable_media_cache() {
    if let Some(dir) = crate::workspace::media_cache_dir() {
        disccraft_engine::enable_media_cache(&dir);
    }
}

/// The log and the crash log (M9.73, craft-libs' craft-platform as the other Craft apps keep theirs): DiscCraft's
/// records and the libraries' warnings go to `disccraft.log` in [`logs_dir`] from the start of the run (the two runs
/// before stay as `.1` and `.2`), and a panic is written with its backtrace to a crash log there. Called once by the
/// application at start (not by tests).
pub fn install_crash_log() {
    const NAMES: craft_platform::logs::LogNames = craft_platform::logs::LogNames::new("disccraft");
    let logger = craft_platform::logs::install(NAMES);
    let version = env!("CARGO_PKG_VERSION");
    craft_platform::logs::crash::install("DiscCraft", version, None);
    let (Some(logger), Some(dir)) = (logger, logs_dir()) else {
        return;
    };
    match logger.attach_dir(&dir) {
        Ok(path) => {
            log::info!(
                "DiscCraft {} on {} ({})",
                version_text(),
                std::env::consts::OS,
                std::env::consts::ARCH
            );
            let _ = LOG_FILE.set(path);
        }
        Err(error) => log::warn!("no log file: {error}"),
    }
    craft_platform::logs::crash::install("DiscCraft", version, Some(dir));
}

// ---------------------------------------------------------------------------------------------------------------
// System Compatibility Report
// ---------------------------------------------------------------------------------------------------------------

/// The report: (label, value) rows, in order.
pub(crate) fn system_report(language: Language) -> Vec<(&'static str, String)> {
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let mut cpu = tlf!("{n} hardware threads", n = threads);
    if threads < 4 {
        cpu.push_str(tl!(" — 4 or more are recommended for converting video"));
    }
    let folder = |path: Option<PathBuf>| {
        path.map_or_else(|| "-".to_owned(), |path| path.display().to_string())
    };
    let (video, audio, images, subtitles) = readable_files();
    vec![
        (tl!("DiscCraft"), version_text()),
        (
            tl!("Operating system"),
            format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
        ),
        (tl!("CPU"), cpu),
        (
            tl!("System language"),
            sys_locale::get_locale().unwrap_or_else(|| "-".to_owned()),
        ),
        (tl!("Display language"), language.name().to_owned()),
        (
            tl!("Settings folder"),
            folder(crate::workspace::settings_dir()),
        ),
        (tl!("Log folder"), folder(logs_dir())),
        (
            tl!("Cache of Craft documents"),
            disccraft_project::temporary_folder()
                .join("disccraft-sessions")
                .display()
                .to_string(),
        ),
        (tl!("Video"), video),
        (tl!("Audio"), audio),
        (tl!("Images"), images),
        (tl!("Subtitles"), subtitles),
        (
            tl!("DVD output"),
            tl!("VIDEO_TS folder / ISO: MPEG-2, AC-3, LPCM, DTS (as it is), subpictures").to_owned(),
        ),
        (
            tl!("Blu-ray output"),
            tl!("BDMV folder / ISO: MPEG-2 (SD), H.264 1080p / 720p, AC-3, LPCM, PG subtitles, IG menus")
                .to_owned(),
        ),
    ]
}

/// The file types DiscCraft reads, by kind: video, audio, images and subtitles.
fn readable_files() -> (String, String, String, String) {
    let mut kinds: [Vec<&str>; 4] = Default::default();
    for extension in crate::file_drop::MEDIA_EXTENSIONS {
        let kind =
            disccraft_project::AssetKind::guess_from_path(Path::new(&format!("file.{extension}")));
        let slot = match kind {
            disccraft_project::AssetKind::Video => kinds.get_mut(0),
            disccraft_project::AssetKind::Audio => kinds.get_mut(1),
            disccraft_project::AssetKind::Image => kinds.get_mut(2),
            disccraft_project::AssetKind::Subtitle => kinds.get_mut(3),
            _ => None,
        };
        if let Some(slot) = slot {
            slot.push(extension);
        }
    }
    let [video, audio, images, subtitles] = kinds.map(|list| list.join(", "));
    (video, audio, images, subtitles)
}

/// The report as text, for the clipboard (one `label: value` line a row).
pub(crate) fn report_text(rows: &[(&str, String)]) -> String {
    rows.iter()
        .map(|(label, value)| format!("{label}: {value}\n"))
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// The menu and its dialogs
// ---------------------------------------------------------------------------------------------------------------

/// The Help menu's items, in the order of the other Crafting Apps (FilmCraft, VectorCraft): the community links, then
/// DiscCraft's own help, then updates; a `None` is a separator. About goes last (craft-menu's layout puts it there on
/// Windows and Linux, and in the app menu on macOS).
pub(crate) const HELP_ITEMS: [Option<Action>; 11] = [
    Some(Action::JoinDiscord),
    Some(Action::ArtCraftWebsite),
    Some(Action::DiscCraftOnGitHub),
    Some(Action::ReportIssue),
    None,
    Some(Action::Help),
    Some(Action::RevealLogFiles),
    Some(Action::SystemReport),
    None,
    Some(Action::CheckForUpdates),
    Some(Action::About),
];

/// Opens `url` in the web browser. On Linux and macOS through the system's opener, which says when nothing opened it
/// (M6.1067; egui's own way only logs that).
fn open_address(ctx: &Context, url: &str) -> std::io::Result<()> {
    #[cfg(not(windows))]
    if crate::sandbox::allows("open a web page") {
        let opened = disccraft_platform::open_address(url);
        // Without the opener, egui's way knows some browsers by name.
        if opened
            .as_ref()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        {
            ctx.open_url(egui::OpenUrl::new_tab(url));
        }
        return opened;
    }
    ctx.open_url(egui::OpenUrl::new_tab(url));
    Ok(())
}

impl DiscCraftApp {
    /// ヘルプメニュー。
    pub(crate) fn help_menu(&self, m: &mut dyn crate::menu_model::MenuSink) {
        for item in HELP_ITEMS {
            match item {
                Some(action) => m.action(action, true),
                None => m.separator(),
            }
        }
    }

    /// Opens `url` in the web browser and says so in the status bar, or what was in the way.
    pub(crate) fn open_link(&mut self, ctx: &Context, url: &str) {
        self.status = match open_address(ctx, url) {
            Ok(()) => tlf!("Opened {url}", url = url),
            Err(error) => tlf!(
                "Could not open {path}: {reason}",
                path = url,
                reason = error
            ),
        };
    }

    /// ヘルプ ▸ ログファイルを表示…: このセッションのログ（M9.73: 起動から書き続けている `disccraft.log`）を
    /// ファイルマネージャーで見せる。
    pub(crate) fn reveal_log_files(&mut self) {
        log::logger().flush();
        match LOG_FILE.get().cloned().or_else(logs_dir) {
            Some(path) => {
                self.reveal_in_file_manager(&path);
                self.status = tlf!("Saved the log: {path}", path = path.display());
            }
            None => self.status = tl!("Cannot find where to save settings").to_owned(),
        }
    }

    /// ヘルプ ▸ システム互換性レポート…（開いているときだけ描く）。
    pub(crate) fn system_report_window(&mut self, ui: &mut egui::Ui) {
        if !self.system_report_open {
            return;
        }
        let rows = system_report(self.language);
        // Copy stays open (the report goes to the clipboard); Close is the answer.
        let answer = crate::widgets::dialog("system_report", tl!("System Compatibility Report"))
            .button(tl!("Close"), DialogRole::Accept)
            .footer(|ui| {
                if ui
                    .push_button(tl!("Copy"))
                    .tip(tl!("Copies the report, to paste into a problem report."))
                    .clicked()
                {
                    ui.ctx().copy_text(report_text(&rows));
                }
            })
            .show(ui, |ui| {
                ui.set_width(560.0);
                egui::Grid::new("system_report_rows")
                    .num_columns(2)
                    .spacing([12.0, 4.0])
                    .striped(true)
                    .show(ui, |ui| {
                        for (label, value) in &rows {
                            let _ = ui.label(*label);
                            let _ = ui.add(egui::Label::new(value.as_str()).wrap());
                            ui.end_row();
                        }
                    });
            });
        if answer.accepted().is_some() {
            self.system_report_open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DISCORD, HELP_ITEMS, ISSUES, manual_url, readable_files, report_text};
    use crate::actions::Action;
    use crate::i18n::Language;

    /// The menu has the other Crafting Apps' items in their order (without the getartcraft.com page DiscCraft does not
    /// have), About last, and the links point at the ArtCraft community and DiscCraft's repository.
    #[test]
    fn the_help_menu_follows_the_other_crafting_apps() {
        assert_eq!(HELP_ITEMS.first(), Some(&Some(Action::JoinDiscord)));
        assert_eq!(HELP_ITEMS.last(), Some(&Some(Action::About)));
        assert_eq!(DISCORD, "https://discord.gg/artcraft");
        assert!(ISSUES.ends_with("/DiscCraft/issues"));
        assert!(manual_url(Language::Ja).ends_with("docs/manual/ja/README.md"));
        assert!(manual_url(Language::En).ends_with("docs/manual/en/README.md"));
        for action in HELP_ITEMS.into_iter().flatten() {
            assert!(!action.label().is_empty());
        }
    }

    /// The report lists the file types by kind, and its text has one line a row.
    #[test]
    fn the_report_lists_readable_files_by_kind() {
        let (video, audio, images, subtitles) = readable_files();
        assert!(video.contains("mp4") && video.contains("vob") && !video.contains("wav"));
        assert!(audio.contains("wav") && audio.contains("ac3") && audio.contains("opus"));
        assert!(images.contains("png") && images.contains("psd"));
        assert!(subtitles.contains("srt") && subtitles.contains("sup"));
        let text = report_text(&[("A", "1".to_owned()), ("B", "2".to_owned())]);
        assert_eq!(text, "A: 1\nB: 2\n");
    }
}
