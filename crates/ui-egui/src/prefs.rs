//! 環境設定ダイアログ（Encore と同じ形。編集 ▸ 環境設定、Ctrl+K。[docs/ui-parity.md](../../../docs/ui-parity.md) §3.5）。
//!
//! 左に分類の一覧、右にその設定を置く。「一般」はテレビ方式の初期設定（新規プロジェクトの既定）、
//! 「表示方法」は表示言語。設定は `config.toml` に保存する（M9.62。前は `workspace.json`）。
//!
//! M6.512: 並べ方はほかの Craft アプリの環境設定（FilmCraft）と同じ: 角の丸い枠と上の題名の帯、左は枠のある一覧で
//! 選んだ行を行の幅いっぱいに塗る、右はラベルを右寄せにした列とそろった入力欄、説明は薄く小さい文字で入力欄の列に、
//! まとまりは題名を枠に入れたグループ、長いページはスクロール。分類と項目は Encore のまま。

use crate::DiscCraftApp;
use crate::i18n::{Language, tl, tlf};
use crate::theme::Shade;
use crate::widgets::CraftTips as _;
use crate::widgets::CraftWidgets as _;
use craft_theme::ColorToken;

use disccraft_project::VideoStandard;
use egui::Ui;

/// The height of a setting's row.
const ROW_HEIGHT: f32 = 22.0;
/// The room above a group of settings.
const GROUP_SPACE: f32 = 10.0;
/// The rounding of a group's edge.
const GROUP_RADIUS: u8 = 4;
/// The room inside a group's edge (more on top, under its title).
const GROUP_PADDING: egui::Margin = egui::Margin {
    left: 12,
    right: 12,
    top: 14,
    bottom: 8,
};
/// How far in a group's title (and a category's name in the list) starts.
const TITLE_INSET: f32 = 10.0;
/// The room cleared on each side of a group's title in its edge.
const TITLE_ROOM: egui::Vec2 = egui::vec2(4.0, 0.0);
/// The rounding of the category list.
const LIST_RADIUS: f32 = 3.0;
/// How far in a setting that belongs to the one above stands.
const SUB_SETTING_INDENT: f32 = 22.0;

/// The room between the rows of a page.
const ROW_GAP: f32 = 5.0;

/// 環境設定の分類。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum PrefsCategory {
    /// 一般（テレビ方式の初期設定）。
    #[default]
    General,
    /// Audio/Video Output (the audio output device).
    AudioVideo,
    /// タイムライン（静止画と字幕の長さ、トラックの言語）。
    Timelines,
    /// Preview (the player the previews stand for: TV mode, region, audio language, parental level).
    Preview,
    /// Media (where the library and the media cache are kept; emptying the cache).
    Media,
    /// メニュー（ボタンのルートとボタン同期の初期設定。プロジェクトに保存）。
    Menus,
    /// Memory (the installed RAM, and how many transcodes run at a time).
    Memory,
    /// 表示方法（表示言語）。
    Interface,
}

impl PrefsCategory {
    /// 左の一覧に並べる順。
    pub(crate) const ALL: [PrefsCategory; 8] = [
        PrefsCategory::General,
        PrefsCategory::AudioVideo,
        PrefsCategory::Timelines,
        PrefsCategory::Preview,
        PrefsCategory::Media,
        PrefsCategory::Menus,
        PrefsCategory::Memory,
        PrefsCategory::Interface,
    ];

    /// 表示名。
    pub(crate) fn label(self) -> &'static str {
        match self {
            PrefsCategory::General => tl!("General"),
            PrefsCategory::AudioVideo => tl!("Audio/Video Output"),
            PrefsCategory::Timelines => tl!("Timelines"),
            PrefsCategory::Preview => tl!("Preview"),
            PrefsCategory::Media => tl!("Media"),
            PrefsCategory::Menus => tl!("Menus"),
            PrefsCategory::Memory => tl!("Memory"),
            PrefsCategory::Interface => tl!("Interface"),
        }
    }
}

/// The dialog's width (M6.512: laid out as the other Craft apps' Preferences, FilmCraft's).
const DIALOG_WIDTH: f32 = 760.0;
/// The height of the category list and of the page beside it (a longer page scrolls).
const BODY_HEIGHT: f32 = 330.0;
/// The category list's width.
const LIST_WIDTH: f32 = 176.0;
/// A category's row in the list.
const LIST_ROW: f32 = 24.0;
/// The column of the field labels (right-aligned in it), so that every field starts at the same place.
const LABEL_WIDTH: f32 = 190.0;
/// The width of a field's choice list.
const CHOICE_WIDTH: f32 = 240.0;
/// The width of a choice list of long names (devices, regions).
const WIDE_CHOICE_WIDTH: f32 = 320.0;
/// The space around the dialog's body.
const SIDE: f32 = 20.0;

/// The category list's ground, its selected row and a row under the pointer.
const LIST_GROUND: Shade = Shade::gray(46, 250).role(ColorToken::SurfaceSunken);
const LIST_HOVER: Shade = Shade::gray(64, 236).role(ColorToken::StateHover);
/// The edge of a group of settings.
const GROUP_EDGE: Shade = Shade::gray(92, 196).role(ColorToken::LineBorder);

/// A setting's row: its label right-aligned in the label column, then what sets it.
fn field<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let width = LABEL_WIDTH.min(ui.available_width() * 0.45);
        let _ = ui.allocate_ui_with_layout(
            egui::vec2(width, ROW_HEIGHT),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                if !label.is_empty() {
                    ui.add(egui::Label::new(label).wrap());
                }
            },
        );
        add(ui)
    })
    .inner
}

/// What a setting does, in small dim type under it, in the column of the fields.
fn note(ui: &mut Ui, text: impl Into<String>) {
    ui.horizontal_top(|ui| {
        let width = LABEL_WIDTH.min(ui.available_width() * 0.45);
        ui.add_space(width + ui.spacing().item_spacing.x);
        ui.vertical(|ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(text.into())
                        .small()
                        .color(crate::theme::TEXT_WEAK.get()),
                )
                .wrap(),
            );
        });
    });
    ui.add_space(crate::theme::GAP);
}

/// A group of settings: a thin rounded edge with its title set into the top edge (as FilmCraft's Preferences).
fn group(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    ui.add_space(GROUP_SPACE);
    let framed = egui::Frame::new()
        .stroke(egui::Stroke::new(crate::theme::HAIRLINE, GROUP_EDGE.get()))
        .corner_radius(egui::CornerRadius::same(GROUP_RADIUS))
        .inner_margin(GROUP_PADDING)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    let edge = framed.response.rect;
    let font = egui::TextStyle::Body.resolve(ui.style());
    let color = crate::theme::TEXT_WEAK.get();
    let galley = ui.painter().layout_no_wrap(title.to_owned(), font, color);
    let at = edge.left_top() + egui::vec2(TITLE_INSET, -galley.size().y / 2.0);
    ui.painter().rect_filled(
        egui::Rect::from_min_size(at - TITLE_ROOM, galley.size() + TITLE_ROOM * 2.0),
        0.0,
        ui.visuals().window_fill,
    );
    ui.painter().galley(at, galley, color);
    ui.add_space(crate::theme::HAIR_GAP);
}

/// 環境設定ダイアログの状態。
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PrefsWindow {
    /// 表示中かどうか。
    pub(crate) open: bool,
    /// 選択中の分類。
    pub(crate) category: PrefsCategory,
}

impl DiscCraftApp {
    /// 環境設定ダイアログを描く（開いているときだけ）。
    pub(crate) fn prefs_window(&mut self, ui: &mut Ui) {
        if !self.prefs.open {
            return;
        }

        // As FilmCraft's Preferences (M6.512), now Craft's own dialog (M9.90): the title in the dialog's band, the
        // categories in a list on the left and the page on the right. The settings take effect as they are changed,
        // so the one button closes it (Esc and the close action do too).
        let answer = crate::widgets::dialog("prefs_window", tl!("Preferences"))
            .button(tl!("Close"), craft_ui::sections::DialogRole::Accept)
            .show(ui, |ui| {
                ui.set_width(DIALOG_WIDTH - 2.0 * SIDE);
                self.prefs_contents(ui);
            });
        if answer.accepted().is_some() {
            self.prefs.open = false;
        }
    }

    /// 左の分類と右の設定。
    fn prefs_contents(&mut self, ui: &mut Ui) {
        ui.horizontal_top(|ui| {
            self.prefs_categories(ui);
            ui.add_space(SIDE);
            let width = DIALOG_WIDTH - LIST_WIDTH - 3.0 * SIDE;
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.set_height(BODY_HEIGHT);
                egui::ScrollArea::vertical()
                    .id_salt(("prefs_page", self.prefs.category as u8))
                    .auto_shrink([false, false])
                    .max_height(BODY_HEIGHT)
                    .show(ui, |ui| {
                        crate::theme::item_gap_y(ui, ROW_GAP);
                        match self.prefs.category {
                            PrefsCategory::General => self.prefs_general(ui),
                            PrefsCategory::Timelines => self.prefs_timelines(ui),
                            PrefsCategory::Preview => self.prefs_preview(ui),
                            PrefsCategory::AudioVideo => self.prefs_audio_video(ui),
                            PrefsCategory::Media => self.prefs_media(ui),
                            PrefsCategory::Memory => self.prefs_memory(ui),
                            PrefsCategory::Menus => self.prefs_menus(ui),
                            PrefsCategory::Interface => self.prefs_interface(ui),
                        }
                    });
            });
        });
    }

    /// The category list (M6.512, as FilmCraft's): a framed list whose rows fill its width, the chosen one shaded.
    fn prefs_categories(&mut self, ui: &mut Ui) {
        let (list, _) =
            ui.allocate_exact_size(egui::vec2(LIST_WIDTH, BODY_HEIGHT), egui::Sense::hover());
        ui.painter().rect(
            list,
            LIST_RADIUS,
            LIST_GROUND.get(),
            egui::Stroke::new(crate::theme::HAIRLINE, crate::theme::BORDER.get()),
            egui::StrokeKind::Inside,
        );
        let font = egui::TextStyle::Body.resolve(ui.style());
        let mut top = list.min.y + 1.0;
        for category in PrefsCategory::ALL {
            let row = egui::Rect::from_min_size(
                egui::pos2(list.min.x + 1.0, top),
                egui::vec2(LIST_WIDTH - 2.0, LIST_ROW),
            );
            top += LIST_ROW;
            // M6.598: an id of the dialog's scope, as the dialog's measuring run draws the list too (an id of its own
            // there); a global one was a second use on every frame.
            let response = ui.interact(
                row,
                ui.scope_id().with(("prefs_category", category as u8)),
                egui::Sense::click(),
            );
            let chosen = self.prefs.category == category;
            if chosen {
                ui.painter()
                    .rect_filled(row, 0.0, crate::theme::SELECTION_ROW.get());
            } else if response.hovered() {
                ui.painter().rect_filled(row, 0.0, LIST_HOVER.get());
            }
            let color = if chosen {
                crate::theme::TEXT_STRONG.get()
            } else {
                crate::theme::TEXT.get()
            };
            let galley =
                ui.painter()
                    .layout_no_wrap(category.label().to_owned(), font.clone(), color);
            ui.painter().galley(
                row.left_center() + egui::vec2(TITLE_INSET, -galley.size().y / 2.0),
                galley,
                color,
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::ListItem,
                    ui.is_enabled(),
                    chosen,
                    category.label(),
                )
            });
            if response.clicked() {
                self.prefs.category = category;
            }
        }
    }

    /// 「一般」: テレビ方式の初期設定（新規プロジェクトの既定）。
    fn prefs_general(&mut self, ui: &mut Ui) {
        field(ui, tl!("Default TV standard:"), |ui| {
            let current = crate::workspace::load_default_standard();
            let chosen = crate::select::Choice::new(tl!("Default TV standard:"), current)
                .options(
                    [VideoStandard::Ntsc, VideoStandard::Pal]
                        .map(|standard| (standard, standard_label(standard))),
                )
                .width(CHOICE_WIDTH)
                .show(ui)
                .picked;
            if let Some(standard) = chosen
                && let Err(error) = crate::workspace::save_default_standard(standard)
            {
                self.status = error;
            }
        });
        note(ui, tl!("Used as the TV standard of new projects."));
        field(ui, tl!("Playback quality:"), |ui| {
            let quality =
                crate::select::Choice::new(tl!("Playback quality:"), self.playback_quality)
                    .options(
                        crate::workspace::PlaybackQuality::ALL
                            .map(|choice| (choice, choice.label())),
                    )
                    .width(CHOICE_WIDTH)
                    .show(ui)
                    .picked
                    .unwrap_or(self.playback_quality);
            if quality != self.playback_quality {
                self.playback_quality = quality;
                if let Err(error) = crate::workspace::save_playback_quality(quality) {
                    self.status = error;
                }
            }
        });
        note(
            ui,
            tl!(
                "How large the Monitor plays a title's pictures: High at full size, Draft at half, Automatic at half only for HD larger than 1280 × 720."
            ),
        );
        // M9.71: the autosave of a project with unsaved changes.
        let minutes = crate::workspace::load_autosave_minutes().unwrap_or(10);
        let mut chosen = None;
        field(ui, tl!("Autosave:"), |ui| {
            let label = |minutes: u32| {
                if minutes == 0 {
                    tl!("Off").to_owned()
                } else {
                    tlf!("Every {n} minutes", n = minutes)
                }
            };
            chosen = crate::select::Choice::new(tl!("Autosave:"), minutes)
                .options(crate::recovery::interval_choices().map(|choice| (choice, label(choice))))
                .unlisted(label(minutes))
                .width(CHOICE_WIDTH)
                .show(ui)
                .picked;
        });
        note(
            ui,
            tl!(
                "Keeps a copy of a project with unsaved changes. If DiscCraft ends unexpectedly, the next start offers to recover it."
            ),
        );
        if let Some(choice) = chosen {
            match crate::workspace::save_autosave_minutes(choice) {
                Ok(()) => self
                    .recovery
                    .set_interval(crate::recovery::interval(Some(choice))),
                Err(error) => self.status = error,
            }
        }
        // M9.65: off until the user turns it on; Help ▸ Check for Updates… asks at any time.
        let mut at_start = crate::workspace::load_check_updates_at_start();
        let toggled = field(ui, "", |ui| {
            ui.check(&mut at_start, tl!("Check for updates at startup"))
                .changed()
        });
        note(
            ui,
            tl!(
                "Asks GitHub for a newer release each time DiscCraft starts. Off: DiscCraft asks only when you choose Help ▸ Check for Updates…."
            ),
        );
        if toggled {
            match crate::workspace::save_check_updates_at_start(at_start) {
                Ok(()) => self.updates.set_startup_check(at_start),
                Err(error) => self.status = error,
            }
        }
    }

    /// 「タイムライン」（Encore: 静止画デュレーション / 字幕デュレーション / オーディオの言語 / 字幕の言語）。
    fn prefs_timelines(&mut self, ui: &mut Ui) {
        let mut prefs = self.timeline_prefs.clone();
        field(ui, tl!("Still duration:"), |ui| {
            let _ = ui.add(
                crate::widgets::Number::new(&mut prefs.still_seconds)
                    .range(1..=3600)
                    .suffix(tl!(" s")),
            );
        });
        note(ui, tl!("The slide duration of new slideshows."));
        field(ui, tl!("Subtitle duration:"), |ui| {
            let _ = ui.add(
                crate::widgets::Number::new(&mut prefs.subtitle_seconds)
                    .range(1..=60)
                    .suffix(tl!(" s")),
            );
        });
        note(ui, tl!("The length of a subtitle added in the Monitor."));
        field(ui, tl!("Audio language:"), |ui| {
            let _ = ui.add(
                crate::widgets::Text::singleline(&mut prefs.audio_language)
                    .char_limit(3)
                    .desired_width(48.0),
            );
        });
        field(ui, tl!("Subtitle language:"), |ui| {
            let _ = ui.add(
                crate::widgets::Text::singleline(&mut prefs.subtitle_language)
                    .char_limit(3)
                    .desired_width(48.0),
            );
        });
        note(
            ui,
            tl!(
                "The language of new tracks (a code such as ja or en). Empty uses the disc's audio language."
            ),
        );
        field(ui, "", |ui| {
            let _ = ui.check(&mut prefs.snap_subtitles, tl!("Snap subtitle clips"));
        });
        note(
            ui,
            tl!(
                "A subtitle clip dragged in a timeline snaps to the edges of the subtitle clips, the chapter points and the playhead near it."
            ),
        );
        if prefs != self.timeline_prefs {
            // What is typed is kept as typed; the saved copy is tidied (a single letter is no language yet).
            if let Err(error) = crate::workspace::save_timeline_prefs(&prefs) {
                self.status = error;
            }
            self.timeline_prefs = prefs;
        }
    }

    /// "Audio/Video Output" (Encore: the audio output device, and video out to DV or another monitor): the device
    /// playback sounds on. Video goes to DiscCraft's own Monitor only.
    fn prefs_audio_video(&mut self, ui: &mut Ui) {
        let current = crate::workspace::load_audio_device();
        let names = crate::audio_out::device_names();
        let mut chosen: Option<Option<String>> = None;
        field(ui, tl!("Audio output device:"), |ui| {
            // A device that is not there now still shows by its name.
            let shown = current
                .clone()
                .unwrap_or_else(|| tl!("System default").to_string());
            chosen = crate::select::Choice::new(tl!("Audio output device:"), current.clone())
                .option(None, tl!("System default"))
                .options(names.iter().map(|name| (Some(name.clone()), name.clone())))
                .unlisted(shown)
                .width(WIDE_CHOICE_WIDTH)
                .show(ui)
                .picked;
        });
        note(
            ui,
            tl!(
                "Where playback in the Monitor and the previews sounds, from the next time it starts. A device that is no longer there gives way to the system's default."
            ),
        );
        if let Some(name) = chosen {
            match crate::workspace::save_audio_device(name.as_deref()) {
                Ok(()) => crate::audio_out::choose_device(name),
                Err(error) => self.status = error,
            }
        }

        // Video output (Encore: Video Devices, a tick for each connected monitor).
        use crate::video_out::VideoOutput;
        let displays = disccraft_platform::displays();
        let label = |output: VideoOutput| match output {
            VideoOutput::Off => tl!("Off").to_string(),
            VideoOutput::Window => tl!("A window of its own").to_string(),
            VideoOutput::Display(number) => {
                let found = usize::try_from(number)
                    .ok()
                    .and_then(|number| number.checked_sub(1))
                    .and_then(|index| displays.get(index));
                match found {
                    Some(display) => tlf!(
                        "Display {n}: {w} x {h}",
                        n = number,
                        w = display.width,
                        h = display.height
                    ),
                    None => tlf!("Display {n} (not connected)", n = number),
                }
            }
        };
        let current = self.video_output;
        let mut output = current;
        field(ui, tl!("Video output:"), |ui| {
            let displays = 1..=u32::try_from(displays.len()).unwrap_or(0);
            if let Some(picked) = crate::select::Choice::new(tl!("Video output:"), current)
                .options(
                    [VideoOutput::Off, VideoOutput::Window]
                        .into_iter()
                        .chain(displays.map(VideoOutput::Display))
                        .map(|choice| (choice, label(choice))),
                )
                .unlisted(label(current))
                .width(WIDE_CHOICE_WIDTH)
                .show(ui)
                .picked
            {
                output = picked;
            }
        });
        let mut background_off = !self.video_output_in_background;
        let toggled = field(ui, "", |ui| {
            ui.check(
                &mut background_off,
                tl!("Disable video output when in the background"),
            )
            .changed()
        });
        note(
            ui,
            tl!(
                "The picture of the title the Monitor or a preview plays, shown full screen on another display or in a window of its own. Esc in that window turns it off."
            ),
        );
        if toggled {
            self.video_output_in_background = !background_off;
        }
        if output != current || toggled {
            self.set_video_output(output);
        }
    }

    /// "Media" (Encore: Library Content / Media Cache Files / Media Cache Database with Clean): where DiscCraft
    /// keeps its library and what it remembers of media files (each can be put elsewhere), and emptying that.
    fn prefs_media(&mut self, ui: &mut Ui) {
        // One place, in a group of its own: where it is, Browse… to choose another, Default to go back, Show in
        // Explorer (and `more`, the group's other buttons). Returns the change asked for: `Some(None)` is back to
        // the default. Browse… asks for the folder, which comes to `browse` on a later frame (M9.64).
        let folder_group = |app: &mut Self,
                            ui: &mut Ui,
                            title: &str,
                            (folder, is_default): (Option<std::path::PathBuf>, bool),
                            browse: crate::file_dialogs::Then,
                            more: &mut dyn FnMut(&mut Self, &mut Ui)|
         -> Option<Option<std::path::PathBuf>> {
            let mut change = None;
            // In the group the place and its buttons start at its left edge: the label column would leave no room
            // for four buttons.
            group(ui, title, |ui| {
                ui.horizontal(|ui| {
                    ui.label(tl!("Location:"));
                    match &folder {
                        Some(folder) => {
                            ui.add(
                                egui::Label::new(folder.display().to_string())
                                    .truncate()
                                    .selectable(true),
                            );
                        }
                        None => {
                            ui.weak(tl!("Unknown"));
                        }
                    }
                });
                ui.add_space(crate::theme::HAIR_GAP);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(crate::theme::dialog_button(tl!("Browse…")))
                        .clicked()
                    {
                        let mut dialog = craft_dialogs::FileDialog::folder();
                        if let Some(folder) = folder.as_ref().filter(|folder| folder.is_dir()) {
                            dialog = dialog.directory(folder);
                        }
                        crate::file_dialogs::ask(dialog, browse.clone());
                    }
                    if ui
                        .add_enabled(!is_default, crate::theme::dialog_button(tl!("Default")))
                        .clicked()
                    {
                        change = Some(None);
                    }
                    if ui
                        .add_enabled(
                            folder.as_ref().is_some_and(|folder| folder.is_dir()),
                            crate::theme::dialog_button(tl!("Show in Explorer")),
                        )
                        .clicked()
                        && let Some(folder) = &folder
                    {
                        app.reveal_in_file_manager(folder);
                    }
                    more(app, ui);
                });
            });
            change
        };

        let library = crate::workspace::library_dir();
        let default = crate::workspace::default_library_dir();
        let is_default = library == default;
        if let Some(chosen) = folder_group(
            self,
            ui,
            tl!("Library Content"),
            (library, is_default),
            crate::file_dialogs::Then::LibraryContentFolder,
            &mut |_, _| {},
        ) {
            self.move_library(chosen.as_deref());
        }
        let cache = crate::workspace::media_cache_dir();
        let default = crate::workspace::default_media_cache_dir();
        let is_default = cache == default;
        let has_cache = cache.is_some();
        let mut clean = |app: &mut Self, ui: &mut Ui| {
            if ui
                .add_enabled(has_cache, crate::theme::dialog_button(tl!("Clean")))
                .tip(tl!(
                    "Forgets the lengths, sizes and thumbnails remembered of media files; they are read again when needed"
                ))
                .clicked()
            {
                let removed = disccraft_engine::clear_media_cache();
                app.durations.clear();
                app.thumbnails.clear();
                app.status = tlf!("Media cache cleaned: {n} files", n = removed);
            }
        };
        if let Some(chosen) = folder_group(
            self,
            ui,
            tl!("Media Cache Database"),
            (cache, is_default),
            crate::file_dialogs::Then::MediaCacheFolder,
            &mut clean,
        ) {
            self.set_media_cache_dir(chosen.as_deref());
        }
    }

    /// Keeps what is learnt of media files in `folder` (`None`: the default place).
    pub(crate) fn set_media_cache_dir(&mut self, folder: Option<&std::path::Path>) {
        match crate::workspace::save_media_cache_dir(folder) {
            Ok(()) => {
                // From now on what is learnt of media files is kept there (what the folder already holds
                // is used; the old folder is left as it is).
                if let Some(dir) = crate::workspace::media_cache_dir() {
                    disccraft_engine::enable_media_cache(&dir);
                }
            }
            Err(error) => self.status = error,
        }
    }

    /// Puts the library content in `folder` (`None`: back beside the settings). A folder that has a library
    /// already is opened as it is; an empty one gets what the library has now: its items, their files (M6.1000: the
    /// items of files came without them, and could not be placed any more) and the user's styles (which stayed in the
    /// old folder, and were gone at the next start). The files are copied on a thread of their own, and the library
    /// changes its place once they are there.
    pub(crate) fn move_library(&mut self, folder: Option<&std::path::Path>) {
        if self.library_busy() {
            return;
        }
        let old = crate::workspace::library_dir();
        let chosen = folder.filter(|folder| folder.is_absolute());
        let new = chosen
            .map(std::path::Path::to_path_buf)
            .or_else(crate::workspace::default_library_dir);
        let setting = folder.map(std::path::Path::to_path_buf);
        let has_library = new.as_ref().is_some_and(|dir| {
            ["library.json", "styles.json"]
                .iter()
                .any(|file| dir.join(file).is_file())
        });
        let (Some(old), Some(new)) = (old, new) else {
            self.library_is_in(setting.as_deref(), has_library, &[]);
            return;
        };
        if has_library || old == new {
            self.library_is_in(setting.as_deref(), has_library, &[]);
            return;
        }
        let copies = self.user_library.files_into(&old, &new);
        let writes = copies.iter().map(|copy| copy.to.clone()).collect();
        let files = copies.clone();
        self.in_background(
            writes,
            move || crate::user_library::copy_files(&files),
            move |app| app.library_is_in(setting.as_deref(), false, &copies),
        );
    }

    /// The library's place is `folder` from now on (`None`: beside the settings): what the folder holds is opened
    /// (`open`), else the library (its files there as `copies`) and the styles as they are now are written there.
    fn library_is_in(
        &mut self,
        folder: Option<&std::path::Path>,
        open: bool,
        copies: &[crate::user_library::FileCopy],
    ) {
        if let Err(error) = crate::workspace::save_library_dir(folder) {
            self.status = error;
            return;
        }
        self.user_library.files_are_in(copies);
        // The pictures of files of the same names in the folder before.
        self.library_previews.clear();
        if open {
            self.user_library = crate::user_library::UserLibrary::load();
            self.styles.user = crate::styles_panel::UserStyles::load();
            self.library.set = crate::library_panel::LibrarySet::default();
            self.library.selected = None;
            self.styles.selected = None;
        } else if let Err(error) = self
            .user_library
            .save()
            .and_then(|()| self.styles.user.save())
        {
            self.status = error;
        }
    }

    /// "Memory" (Encore: Installed RAM / RAM reserved for other applications): the installed RAM, and how many
    /// transcodes run at a time (each takes memory of its own, so fewer at a time leaves more for other
    /// applications).
    fn prefs_memory(&mut self, ui: &mut Ui) {
        let installed = disccraft_platform::installed_memory_bytes().map_or_else(
            || tl!("Unknown").to_string(),
            // `as`: a size shown to one decimal.
            |bytes| format!("{:.1} GiB", bytes as f64 / (1u64 << 30) as f64),
        );
        field(ui, tl!("Installed RAM:"), |ui| {
            ui.label(installed);
        });
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let cores = u32::try_from(cores).unwrap_or(1);
        let current = crate::workspace::load_parallel_transcodes().min(cores);
        let label = |most: u32| match most {
            0 => tlf!("Automatic ({n})", n = cores),
            most => most.to_string(),
        };
        let mut chosen = None;
        field(ui, tl!("Transcodes at a time:"), |ui| {
            chosen = crate::select::Choice::new(tl!("Transcodes at a time:"), current)
                .options((0..=cores).map(|most| (most, label(most))))
                .unlisted(label(current))
                .width(CHOICE_WIDTH)
                .show(ui)
                .picked;
        });
        note(
            ui,
            tl!(
                "A build and Transcode Now convert several titles at once, one for every processor core. Each takes memory of its own: choose fewer to leave more for other applications."
            ),
        );
        if let Some(most) = chosen {
            match crate::workspace::save_parallel_transcodes(most) {
                Ok(()) => {
                    disccraft_build::set_parallel_transcodes(usize::try_from(most).unwrap_or(0));
                }
                Err(error) => self.status = error,
            }
        }
        // M12.40: HD H.264 on the system's hardware encoder.
        let mut hardware = crate::workspace::load_hardware_encoder();
        let encoders = disccraft_platform::hardware_h264_encoders();
        let toggled = field(ui, "", |ui| {
            ui.add_enabled_ui(!encoders.is_empty(), |ui| {
                ui.check(&mut hardware, tl!("Use the hardware encoder for HD H.264"))
            })
            .inner
            .disabled_tip(tl!("This computer has no hardware H.264 encoder"))
            .changed()
        });
        note(
            ui,
            match encoders.first() {
                Some(name) => tlf!(
                    "{name}: the Blu-ray's 1080p and 720p H.264, several times as fast. Interlaced H.264 (1080i, standard definition) too, when the graphics card can encode fields. MPEG-2 stays on the processor, as does a video the encoder fails on.",
                    name = name
                ),
                None => tl!("No hardware H.264 encoder was found.").to_string(),
            },
        );
        if toggled {
            match crate::workspace::save_hardware_encoder(hardware) {
                Ok(()) => disccraft_platform::use_for_transcodes(hardware),
                Err(error) => self.status = error,
            }
        }
        // M12.53: how the hardware encoder weighs speed against quality.
        let speed = crate::workspace::load_hardware_speed();
        let speed_label = |speed: disccraft_platform::HardwareSpeed| match speed {
            disccraft_platform::HardwareSpeed::Quality => tl!("Best Quality"),
            disccraft_platform::HardwareSpeed::Balanced => tl!("Balanced"),
            disccraft_platform::HardwareSpeed::Speed => tl!("Fastest"),
        };
        let mut chosen_speed = None;
        field(ui, tl!("Hardware encoding:"), |ui| {
            chosen_speed = crate::select::Choice::new(tl!("Hardware encoding:"), speed)
                .options(
                    disccraft_platform::HardwareSpeed::ALL
                        .map(|choice| (choice, speed_label(choice))),
                )
                .enabled(hardware && !encoders.is_empty())
                .width(CHOICE_WIDTH)
                .show(ui)
                .picked;
        });
        note(
            ui,
            tl!(
                "How the hardware encoder weighs speed against picture quality. On NVIDIA's encoder Balanced is about 1.4 times as fast as Best Quality with the same pictures; other makers' encoders weigh it their own way."
            ),
        );
        if let Some(choice) = chosen_speed {
            match crate::workspace::save_hardware_speed(choice) {
                Ok(()) => disccraft_platform::set_hardware_speed(choice),
                Err(error) => self.status = error,
            }
        }
        // M12.52: the pictures that go through RGB scaled and converted on the graphics card.
        let mut gpu = crate::workspace::load_gpu_conversion();
        let toggled = field(ui, "", |ui| {
            ui.check(
                &mut gpu,
                tl!("Use the graphics card to scale and convert pictures"),
            )
            .changed()
        });
        note(
            ui,
            tl!(
                "Pictures that cannot be passed on as they are (RGB sources, stills, a DVD's pictures) are scaled and converted on the graphics card, filtered much as Use Maximum Render Quality does. Faster mainly when small pictures are enlarged for a Blu-ray. Without a graphics card the processor does it."
            ),
        );
        if toggled {
            match crate::workspace::save_gpu_conversion(gpu) {
                Ok(()) => disccraft_platform::use_gpu_conversion(gpu),
                Err(error) => self.status = error,
            }
        }
    }

    /// "Preview" (Encore: TV Mode / Player Region Code / Audio Language; the parental level is DiscCraft's): the
    /// player the Project Preview and the Monitor stand for.
    fn prefs_preview(&mut self, ui: &mut Ui) {
        let mut prefs = self.preview_prefs.clone();
        field(ui, tl!("TV mode:"), |ui| {
            // (4:3 television, pan and scan).
            let label = |mode: (bool, bool)| match mode {
                (false, _) => tl!("16:9 Widescreen"),
                (true, false) => tl!("4:3 Letterbox"),
                (true, true) => tl!("4:3 Pan & Scan"),
            };
            let current = (prefs.tv_4x3, prefs.pan_scan);
            if let Some(mode) = crate::select::Choice::new(tl!("TV mode:"), current)
                .options(
                    [(false, false), (true, false), (true, true)].map(|mode| (mode, label(mode))),
                )
                .unlisted(label(current))
                .width(CHOICE_WIDTH)
                .show(ui)
                .picked
            {
                (prefs.tv_4x3, prefs.pan_scan) = mode;
            }
        });
        field(ui, tl!("Player region code:"), |ui| {
            let label = |region: u8| match region {
                0 => tl!("All regions"),
                region => crate::build_view::region_label(region),
            };
            if let Some(region) =
                crate::select::Choice::new(tl!("Player region code:"), prefs.region)
                    .options((0..=8).map(|region| (region, label(region))))
                    .unlisted(label(prefs.region))
                    .width(WIDE_CHOICE_WIDTH)
                    .show(ui)
                    .picked
            {
                prefs.region = region;
            }
        });
        field(ui, tl!("Audio language:"), |ui| {
            let _ = ui.add(
                crate::widgets::Text::singleline(&mut prefs.audio_language)
                    .char_limit(3)
                    .desired_width(48.0),
            );
        });
        field(ui, tl!("Subtitle language:"), |ui| {
            let _ = ui.add(
                crate::widgets::Text::singleline(&mut prefs.subtitle_language)
                    .char_limit(3)
                    .desired_width(48.0),
            );
        });
        field(ui, tl!("Player parental level:"), |ui| {
            let label = |level: u8| match level {
                0 => tl!("None").to_string(),
                level => level.to_string(),
            };
            if let Some(level) =
                crate::select::Choice::new(tl!("Player parental level:"), prefs.parental_level)
                    .options((0..=8).map(|level| (level, label(level))))
                    .unlisted(label(prefs.parental_level))
                    .width(CHOICE_WIDTH)
                    .show(ui)
                    .picked
            {
                prefs.parental_level = level;
            }
        });
        field(ui, tl!("Preview playback quality:"), |ui| {
            let current = prefs.quality();
            let quality = crate::select::Choice::new(tl!("Preview playback quality:"), current)
                .options(
                    crate::workspace::PlaybackQuality::ALL.map(|choice| (choice, choice.label())),
                )
                .width(CHOICE_WIDTH)
                .show(ui)
                .picked
                .unwrap_or(current);
            prefs.quality = (quality != crate::workspace::PlaybackQuality::High).then_some(quality);
        });
        note(
            ui,
            tl!(
                "The player the previews stand for. A disc that is not for its region, or whose parental level is above the player's, does not play."
            ),
        );
        if prefs != self.preview_prefs {
            if let Err(error) = crate::workspace::save_preview_prefs(&prefs) {
                self.status = error;
            }
            self.preview_prefs = prefs;
        }
    }

    /// 「メニュー」（Encore と同じ並び）: ボタンのルートと、ボタン同期の初期設定。DiscCraft はプロジェクトに保存する
    /// （どのパソコンでビルドしても同じルートになるように）。
    fn prefs_menus(&mut self, ui: &mut Ui) {
        let settings = &self.session.project.settings;
        let mut routing = settings.routing;
        let mut defaults = settings.button_defaults;
        let mut change: Option<serde_json::Value> = None;
        group(ui, tl!("Button Routing"), |ui| {
            for vertical in [true, false] {
                let (moves, wraps, mode) = if vertical {
                    (
                        &mut routing.vertical,
                        &mut routing.vertical_wrap,
                        &mut routing.vertical_wrap_mode,
                    )
                } else {
                    (
                        &mut routing.horizontal,
                        &mut routing.horizontal_wrap,
                        &mut routing.horizontal_wrap_mode,
                    )
                };
                let (move_label, wrap_label, key) = if vertical {
                    (
                        tl!("Route Buttons Up / Down"),
                        tl!("Wrap Up / Down"),
                        "vertical",
                    )
                } else {
                    (
                        tl!("Route Buttons Left / Right"),
                        tl!("Wrap Left / Right"),
                        "horizontal",
                    )
                };
                if ui.check(moves, move_label).changed() {
                    change = Some(serde_json::json!({ key: *moves }));
                }
                ui.add_enabled_ui(*moves, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(SUB_SETTING_INDENT);
                        if ui.check(wraps, wrap_label).changed() {
                            change = Some(serde_json::json!({ format!("{key}Wrap"): *wraps }));
                        }
                        let name = |mode: disccraft_project::WrapMode| match (mode, vertical) {
                            (disccraft_project::WrapMode::SameLine, true) => {
                                tl!("Wrap within Same Column")
                            }
                            (disccraft_project::WrapMode::NextLine, true) => {
                                tl!("Wrap to Next Column")
                            }
                            (disccraft_project::WrapMode::SameLine, false) => {
                                tl!("Wrap within Same Row")
                            }
                            (disccraft_project::WrapMode::NextLine, false) => {
                                tl!("Wrap to Next Row")
                            }
                        };
                        let modes = [
                            disccraft_project::WrapMode::SameLine,
                            disccraft_project::WrapMode::NextLine,
                        ];
                        if let Some(choice) = crate::select::Choice::new(wrap_label, *mode)
                            .options(modes.map(|choice| (choice, name(choice))))
                            .enabled(*wraps)
                            .width(CHOICE_WIDTH)
                            .show(ui)
                            .picked
                        {
                            change = Some(serde_json::json!({
                                format!("{key}WrapMode"): choice.as_str()
                            }));
                        }
                    });
                });
                ui.add_space(crate::theme::TIGHT_GAP);
            }
            if ui
                .check(
                    &mut routing.exclude_next_previous,
                    tl!("Exclude Next and Previous Buttons"),
                )
                .changed()
            {
                change = Some(
                    serde_json::json!({ "excludeNextPrevious": routing.exclude_next_previous }),
                );
            }
        });
        group(ui, tl!("Button Sync Defaults"), |ui| {
            if ui
                .check(&mut defaults.sync_name, tl!("Sync Button Text and Name"))
                .changed()
            {
                change = Some(serde_json::json!({ "syncButtonNames": defaults.sync_name }));
            }
            if ui
                .check(&mut defaults.name_from_link, tl!("Set Name from Link"))
                .changed()
            {
                change =
                    Some(serde_json::json!({ "nameButtonsFromLinks": defaults.name_from_link }));
            }
        });
        ui.add_space(crate::theme::TIGHT_GAP);
        ui.add(
            egui::Label::new(
                egui::RichText::new(tl!(
                    "Saved with this project, so every computer builds the same routes."
                ))
                .small()
                .color(crate::theme::TEXT_WEAK.get()),
            )
            .wrap(),
        );
        if let Some(params) = change {
            let _ = self.run_command("disc.setMenuOptions", params);
        }
    }

    /// 「表示方法」: 表示言語。
    fn prefs_interface(&mut self, ui: &mut Ui) {
        field(ui, tl!("Language:"), |ui| {
            let chosen = crate::select::Choice::new(tl!("Language:"), self.language)
                .options(Language::ALL.map(|language| (language, language.name())))
                .width(CHOICE_WIDTH)
                .show(ui)
                .picked;
            if let Some(language) = chosen {
                self.set_language(language);
            }
        });
        // M9.81: the appearance and a theme for each look, as the other Craft apps choose them (shared with them).
        let current = self.themes.choice().clone();
        let mut chosen = None;
        field(ui, tl!("Appearance:"), |ui| {
            let modes: Vec<_> = crate::theme_choice::ModeSetting::ALL
                .into_iter()
                .map(|mode| (mode, mode.label().to_owned()))
                .collect();
            let name = tl!("Appearance:").trim_end_matches(':');
            let shown = crate::select::Choice::new(name, current.mode)
                .options(modes)
                .width(CHOICE_WIDTH)
                .show(ui);
            if let Some(mode) = shown.picked {
                chosen = Some(crate::theme_choice::ThemeChoice {
                    mode,
                    ..current.clone()
                });
            }
        });
        for dark in [true, false] {
            let label = if dark {
                tl!("Dark Theme:")
            } else {
                tl!("Light Theme:")
            };
            let options = self.themes.options(dark);
            let id = if dark { &current.dark } else { &current.light };
            field(ui, label, |ui| {
                let name = label.trim_end_matches(':');
                let shown = crate::select::Choice::new(name, id.clone())
                    .options(options)
                    .width(CHOICE_WIDTH)
                    .show(ui);
                if let Some(option) = shown.picked {
                    let mut next = current.clone();
                    if dark {
                        next.dark = option;
                    } else {
                        next.light = option;
                    }
                    chosen = Some(next);
                }
            });
        }
        if let Some(choice) = chosen.filter(|choice| *choice != current) {
            self.set_theme_choice(choice);
        }
    }

    /// Takes the interface's theme choice (shared with the other Craft apps) and saves it; the next frame draws in
    /// it.
    pub(crate) fn set_theme_choice(&mut self, choice: crate::theme_choice::ThemeChoice) {
        self.themes.choose(choice.clone());
        self.status = tl!("The interface's theme changed").to_owned();
        if let Err(error) = crate::workspace::save_theme_choice(&choice) {
            self.status = tlf!(
                "The interface's theme changed (it could not be saved: {error})",
                error
            );
        }
    }
}

fn standard_label(standard: VideoStandard) -> &'static str {
    match standard {
        VideoStandard::Ntsc => "NTSC",
        VideoStandard::Pal => "PAL",
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::PrefsCategory;

    /// M6.598: the Preferences dialog shows each page with no id used twice (its category list used global ids, which
    /// the dialog's measuring run used again on every frame).
    #[test]
    fn preferences_show_with_no_id_clash() {
        fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = crate::app::DiscCraftApp::new(&ctx);
        app.welcome.open = false;
        app.prefs.open = true;
        for category in PrefsCategory::ALL {
            app.prefs.category = category;
            let mut painted = Vec::new();
            for _ in 0..3 {
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| app.ui(ui));
                output.textures_delta.clear();
                output
                    .shapes
                    .iter()
                    .for_each(|clipped| texts(&clipped.shape, &mut painted));
            }
            let clashes: Vec<_> = painted
                .iter()
                .filter(|text| text.contains("use of"))
                .collect();
            assert!(clashes.is_empty(), "{category:?}: {clashes:?}");
        }
    }
}
