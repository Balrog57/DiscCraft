//! 「プロジェクトをチェック」の浮動ウィンドウ（Encore と同じ形。docs/ui-parity.md §3.5）。
//!
//! 上にチェックする項目のチェックボックスと「開始」、下に結果の表（種類 / 問題）と件数を出す。

use crate::DiscCraftApp;
use crate::build_panel::{ProblemView, problem_label};
use crate::i18n::{tl, tlf};
use crate::widgets::CraftTips as _;
use crate::widgets::CraftWidgets as _;

/// The window's size until it is resized: wide enough for the categories' three columns and Start beside them.
const WINDOW_SIZE: egui::Vec2 = egui::vec2(720.0, 400.0);
/// The least it may be resized to.
const WINDOW_MIN: egui::Vec2 = egui::vec2(700.0, 280.0);

/// Kinds of problems the window can look for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CheckCategory {
    /// Button links (Encore: ボタンリンク): targets, links not set, buttons off the frame, the default button.
    ButtonLinks,
    /// First play.
    FirstPlay,
    /// Orphans: items nothing links to.
    Orphans,
    /// End actions.
    EndActions,
    /// Title button.
    TitleButton,
    /// Playlists and slideshows.
    Playlists,
    /// Overrides.
    Overrides,
    /// Remote menus.
    RemoteMenus,
    /// Overlapping buttons (and too many of them).
    OverlappingButtons,
    /// Menu total size: menus without buttons, durations, mixed aspect ratios, Blu-ray menu media.
    MenuSize,
    /// Disc capacity.
    Capacity,
    /// Chapters and trims.
    Chapters,
    /// Timelines whose streams are over the disc's bit rate (Encore: 高すぎるタイムラインビットレート).
    TimelineBitrate,
    /// Subtitles whose text does not fit (Encore: 字幕テキストのオーバーフロー).
    SubtitleOverflow,
    /// Subtitles too close to the one before on a Blu-ray disc (Encore: 字幕の間隔).
    SubtitleSpacing,
    /// A chapter playlist's random or shuffle play that the disc cannot give in full (Encore: 再生の種類, M6.337).
    PlaybackType,
    /// Track and title limits (DiscCraft).
    StreamLimits,
    /// Media files (DiscCraft).
    Media,
    /// Other problems.
    Other,
}

impl CheckCategory {
    /// All categories, in Encore's order (three columns: ボタンリンク / ファーストプレイ / 孤立, エンドアクション /
    /// タイトルボタン / 再生リスト, 上書き / リモートメニュー / 重なったボタン, メニューの合計サイズ / ディスク容量 /
    /// チャプターおよびトリム, 高すぎるタイムラインビットレート / 字幕テキストのオーバーフロー / 字幕の間隔 / 再生の種類),
    /// then DiscCraft's own.
    pub(crate) const ALL: [CheckCategory; 19] = [
        Self::ButtonLinks,
        Self::FirstPlay,
        Self::Orphans,
        Self::EndActions,
        Self::TitleButton,
        Self::Playlists,
        Self::Overrides,
        Self::RemoteMenus,
        Self::OverlappingButtons,
        Self::MenuSize,
        Self::Capacity,
        Self::Chapters,
        Self::TimelineBitrate,
        Self::SubtitleOverflow,
        Self::SubtitleSpacing,
        Self::PlaybackType,
        Self::StreamLimits,
        Self::Media,
        Self::Other,
    ];

    /// Checkbox label for this category.
    #[must_use]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::ButtonLinks => tl!("Button Links"),
            Self::FirstPlay => tl!("First play"),
            Self::Orphans => tl!("Orphans"),
            Self::EndActions => tl!("End actions"),
            Self::TitleButton => tl!("Title Button"),
            Self::Playlists => tl!("Playlists"),
            Self::Overrides => tl!("Overrides"),
            Self::RemoteMenus => tl!("Remote Menus"),
            Self::OverlappingButtons => tl!("Overlapping Buttons"),
            Self::MenuSize => tl!("Menu Total Size"),
            Self::Capacity => tl!("Disc capacity"),
            Self::Chapters => tl!("Chapters and Trims"),
            Self::TimelineBitrate => tl!("Timeline Bitrate Too High"),
            Self::SubtitleOverflow => tl!("Subtitle Text Overflow"),
            Self::SubtitleSpacing => tl!("Subtitle Spacing"),
            Self::PlaybackType => tl!("Playback Type"),
            Self::StreamLimits => tl!("Track and title limits"),
            Self::Media => tl!("Media files"),
            Self::Other => tl!("Other"),
        }
    }

    /// Category of a problem code.
    #[must_use]
    pub(crate) fn of_code(code: &str) -> Self {
        match code {
            "missingTarget" | "missingButton" | "buttonLinkNotSet" | "buttonOutOfFrame"
            | "badDefaultButton" | "buttonUnreachable" | "menuWithoutExit" => Self::ButtonLinks,
            "firstPlayNotSet" => Self::FirstPlay,
            "unreachableMenu" | "unreachableTimeline" => Self::Orphans,
            "endActionNotSet" | "resumeOutsideMenu" => Self::EndActions,
            "resumeUnreachable" => Self::ButtonLinks,
            "titleButtonNotMenu" => Self::TitleButton,
            "emptyPlaylist"
            | "emptySlideshow"
            | "badSlideDuration"
            | "emptyChapterPlaylist"
            | "tooManyEntries" => Self::Playlists,
            "menuRemoteNotMenu" | "popupUnused" => Self::RemoteMenus,
            "buttonsOverlap" | "tooManyButtons" => Self::OverlappingButtons,
            "menuWithoutButtons" | "menuDuration" | "menuAspectMix" | "wideMenuButtons" => {
                Self::MenuSize
            }
            "chapterOrder" | "firstChapter" | "tooManyChapters" | "emptyTimeline"
            | "chapterPastEnd" | "chaptersShareGop" | "trimNotAtGop" => Self::Chapters,
            "timelineBitrateTooHigh" => Self::TimelineBitrate,
            "subtitleTextOverflow" | "subtitleCharacters" => Self::SubtitleOverflow,
            "subtitleSpacing" => Self::SubtitleSpacing,
            "playbackType" => Self::PlaybackType,
            "assetOffline" | "missingAsset" | "unsupportedMedia" | "undecodableVideo"
            | "unreadableFile" | "romContent" => Self::Media,
            "tooManyAudio" | "tooManySubtitles" | "tooManyTitles" | "noTitles" => {
                Self::StreamLimits
            }
            "capacityExceeded" | "lowBitrate" | "layer0TooLarge" | "layer1LargerThanLayer0" => {
                Self::Capacity
            }
            _ => Self::Other,
        }
    }
}

/// State of the window.
#[derive(Clone, Debug)]
pub(crate) struct CheckWindow {
    /// The window is shown.
    pub(crate) open: bool,
    /// Which categories are checked, in `CheckCategory::ALL` order (all true by default).
    pub(crate) enabled: [bool; 19],
}

/// Default state for the check window.
impl Default for CheckWindow {
    /// Creates a closed window with all categories enabled.
    fn default() -> Self {
        Self {
            open: false,
            enabled: [true; 19],
        }
    }
}

impl CheckWindow {
    /// Whether problems of `category` are shown.
    #[must_use]
    pub(crate) fn shows(&self, category: CheckCategory) -> bool {
        CheckCategory::ALL
            .iter()
            .zip(self.enabled.iter())
            .any(|(&cat, &enabled)| cat == category && enabled)
    }
}

/// Problems whose category is enabled.
#[must_use]
pub(crate) fn visible_problems<'a>(
    window: &CheckWindow,
    problems: &'a [ProblemView],
) -> Vec<&'a ProblemView> {
    problems
        .iter()
        .filter(|problem| window.shows(CheckCategory::of_code(&problem.code)))
        .collect()
}

/// Severity text for the table.
#[must_use]
pub(crate) fn severity_label(severity: &str) -> &'static str {
    // Same matching as `theme::Status::of_severity` (the engine may send "Error" or "error").
    let lower = severity.to_lowercase();
    if lower.contains("error") {
        tl!("Error")
    } else if lower.contains("warn") {
        tl!("Warning")
    } else {
        tl!("Info")
    }
}

impl DiscCraftApp {
    /// Draw the window when open.
    pub(crate) fn check_window(&mut self, ui: &mut egui::Ui) {
        if !self.check_window.open {
            return;
        }
        // M9.90: Craft's modeless dialog (no backdrop: the project stays editable while it is open), sized by its edges.
        let answer = crate::widgets::dialog("check_window", tl!("Check Project"))
            .modeless()
            // Wide enough for the categories' three columns and Start beside them.
            .resizable(WINDOW_SIZE, WINDOW_MIN)
            .show(ui, |ui| self.draw_check_window(ui));
        if answer == crate::widgets::DialogAnswer::Closed {
            self.check_window.open = false;
        }
    }

    /// Draw the contents of the check window.
    fn draw_check_window(&mut self, ui: &mut egui::Ui) {
        let _ = ui.horizontal(|ui| {
            self.draw_category_group(ui);
            self.draw_start_button(ui);
        });

        self.draw_results(ui);
    }

    /// Draw the category checkbox group.
    fn draw_category_group(&mut self, ui: &mut egui::Ui) {
        let enabled = &mut self.check_window.enabled;

        let _ = ui.group(|ui| {
            let _ = ui.label(tl!("Check for"));
            Self::draw_category_grid(ui, enabled);
        });
    }

    /// Draw the category checkboxes in a three-column grid.
    fn draw_category_grid(ui: &mut egui::Ui, enabled: &mut [bool; 19]) {
        let _ = egui::Grid::new("check_categories")
            .num_columns(3)
            .show(ui, |ui| {
                for (index, (category, enabled)) in CheckCategory::ALL
                    .into_iter()
                    .zip(enabled.iter_mut())
                    .enumerate()
                {
                    let _ = ui.check(enabled, category.label());

                    if (index + 1) % 3 == 0 {
                        ui.end_row();
                    }
                }
            });
    }

    /// Draw the start button.
    fn draw_start_button(&mut self, ui: &mut egui::Ui) {
        let _ = ui.vertical(|ui| {
            if ui
                .add_sized([88.0, 28.0], crate::theme::default_button(tl!("Start")))
                .clicked()
            {
                self.check_project();
            }
        });
    }

    /// Draw the results table and footer.
    fn draw_results(&self, ui: &mut egui::Ui) {
        let visible = visible_problems(&self.check_window, &self.problems);
        let rows = check_rows(&self.session.project, &visible);
        let count = rows.len();

        let _ = egui::ScrollArea::vertical()
            .max_height(220.0)
            .show(ui, |ui| {
                Self::draw_results_grid(ui, &rows);
            });

        let _ = ui.label(tlf!("{count} items found.", count = count));
    }

    /// Draw the results grid: the item's name and its problem; several problems fold under "n errors" (Encore).
    fn draw_results_grid(ui: &mut egui::Ui, rows: &[CheckRow]) {
        let column_width = (ui.available_width() - 12.0) * 0.5;
        let _ = crate::theme::table("check_results")
            .max_col_width(column_width)
            .num_columns(2)
            .show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                let _ = ui.strong(tl!("Name"));
                let _ = ui.strong(tl!("Problem"));
                ui.end_row();

                for (index, row) in rows.iter().enumerate() {
                    let _ = ui.label(row.name.as_str());
                    match row.problems.as_slice() {
                        [(severity, text)] => {
                            let _ = problem_label(ui, severity, text.as_str())
                                .tip(severity_label(severity));
                        }
                        problems => {
                            let count = problems.len();
                            let _ = crate::widgets::fold(
                                ui,
                                ("check_row", index),
                                tlf!("{count} errors", count = count),
                                (false, None),
                                |ui| {
                                    for (severity, text) in problems {
                                        let _ = problem_label(ui, severity, text.as_str())
                                            .tip(severity_label(severity));
                                    }
                                },
                            );
                        }
                    }
                    ui.end_row();
                }
            });
    }
}

/// One line of the results: an item of the project and what is wrong with it (Encore: 名前 / 問題, one line per item).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CheckRow {
    /// The item's name (the disc for problems that belong to no item).
    pub(crate) name: String,
    /// Severity and text of each problem.
    pub(crate) problems: Vec<(String, String)>,
}

/// The item a problem message starts with: its kind, its id, and the button's index for `menu N button M`.
fn problem_subject(message: &str) -> Option<(&'static str, u64, Option<usize>)> {
    const KINDS: [&str; 6] = [
        "chapter playlist",
        "timeline",
        "menu",
        "playlist",
        "slideshow",
        "asset",
    ];
    let (kind, rest) = KINDS.iter().find_map(|kind| {
        let rest = message.strip_prefix(kind)?.strip_prefix(' ')?;
        Some((*kind, rest))
    })?;
    let mut words = rest.split(' ');
    let id = words.next()?.parse().ok()?;
    let button = match (kind, words.next(), words.next()) {
        ("menu", Some("button"), Some(index)) => index.parse().ok(),
        _ => None,
    };
    Some((kind, id, button))
}

/// The name of the item a problem is about (`None`: the disc, or an item that no longer exists).
fn subject_name(project: &disccraft_project::Project, message: &str) -> Option<String> {
    let (kind, id, button) = problem_subject(message)?;
    match kind {
        "timeline" => project
            .timeline(disccraft_project::TimelineId(id))
            .map(|timeline| timeline.name.clone()),
        "menu" => {
            let menu = project.menu(disccraft_project::MenuId(id))?;
            Some(match button.and_then(|index| menu.buttons.get(index)) {
                Some(button) => format!("{}: {}", menu.name, button.name),
                None => menu.name.clone(),
            })
        }
        "playlist" => project.playlist(id).map(|playlist| playlist.name.clone()),
        "slideshow" => project
            .slideshow(id)
            .map(|slideshow| slideshow.name.clone()),
        "chapter playlist" => project
            .chapter_playlist(id)
            .map(|playlist| playlist.name.clone()),
        "asset" => project
            .assets
            .get(&disccraft_project::AssetId(id))
            .map(|asset| asset.name.clone()),
        _ => None,
    }
}

/// The text of a problem: Encore's wording for the problems Encore reports, the engine's message for the rest.
fn problem_text(problem: &ProblemView) -> String {
    match problem.code.as_str() {
        "buttonLinkNotSet" => tl!("The link is not set.").to_owned(),
        "endActionNotSet" => tl!("The end action is not set.").to_owned(),
        // M6.528, M6.529: Resume where it cannot go back to a title.
        "resumeOutsideMenu" => {
            tl!("The end action is Resume, which only a menu can do: playback stops here.").to_owned()
        }
        "resumeUnreachable" => tl!(
            "Resume does nothing here: no title's Menu button nor the Title button shows this menu."
        )
        .to_owned(),
        // M6.498: a DVD9's layers at a manual layer break.
        "layer0TooLarge" => {
            tl!("More comes before the layer break than layer 0 holds.").to_owned()
        }
        "layer1LargerThanLayer0" => tl!(
            "More comes after the layer break than before it (layer 1 holds no more than layer 0)."
        )
        .to_owned(),
        // M6.579: a pop-up menu no timeline chooses as its Pop-up Menu.
        "popupUnused" => tl!(
            "No timeline opens this pop-up menu: choose it as the Pop-up Menu in a timeline's properties."
        )
        .to_owned(),
        // M6.579: a timeline made empty (New Timeline with no video) that has no video yet.
        "emptyTimeline" => {
            tl!("The timeline has no video: drag a video from the Project panel onto it.").to_owned()
        }
        "unreachableTimeline" => tl!("Orphaned timeline").to_owned(),
        "unreachableMenu" => tl!("Orphaned menu").to_owned(),
        // M6.867: what stopped the build without a word here.
        "noTitles" => tl!("There is no timeline or slideshow to put on the disc.").to_owned(),
        "chapterPastEnd" => tlf!(
            "Chapter {n} is past the end of the video.",
            n = number_after(&problem.message, "chapter ")
        ),
        "chaptersShareGop" => tlf!(
            "Chapters {a} and {b} fall in the same GOP of the video, which goes on the disc as it is.",
            a = number_after(&problem.message, "chapters "),
            b = number_after(&problem.message, " and ")
        ),
        "trimNotAtGop" => tlf!(
            "Clip {n} is trimmed inside a GOP of its video, which goes on the disc as it is.",
            n = number_after(&problem.message, "clip ")
        ),
        "layerBreakPastEnd" => tl!("The layer break is past the end of the video.").to_owned(),
        "unreadableFile" => {
            let reason = problem.message.split_once("cannot be read: ");
            tlf!(
                "The file cannot be read: {message}",
                message = reason.map_or("", |(_, reason)| reason)
            )
        }
        "romContent" => tlf!(
            "The ROM content cannot go on the disc: {message}",
            message = problem.message
        ),
        "firstPlayNotSet" => tl!("First Play is not set.").to_owned(),
        "menuWithoutButtons" => tl!("The menu has no buttons.").to_owned(),
        "buttonsOverlap" => tl!("Buttons overlap.").to_owned(),
        "buttonOutOfFrame" => tl!("The button lies outside the frame.").to_owned(),
        "badDefaultButton" => tl!("The default button does not exist.").to_owned(),
        // M6.698: a button no starting button leads to by the arrow keys.
        "buttonUnreachable" => tl!(
            "The arrow keys cannot reach this button from the button the menu opens on."
        )
        .to_owned(),
        // M6.699: a menu whose links stay among menus for good.
        "menuWithoutExit" => tl!(
            "This menu's links lead only to other menus: nothing goes on to a title, stops, or returns."
        )
        .to_owned(),
        "tooManyButtons" => tl!("There are too many buttons.").to_owned(),
        "wideMenuButtons" => tl!(
            "The 16:9 menu has more than 18 buttons, so on a 4:3 television the highlights are not on the buttons."
        )
        .to_owned(),
        "graphicOutOfFrame" => tl!("A layer lies outside the frame.").to_owned(),
        "emptySlideshow" => tl!("The slideshow has no slides.").to_owned(),
        "emptyPlaylist" => tl!("The playlist has no items.").to_owned(),
        "emptyChapterPlaylist" => tl!("The chapter playlist has no entries.").to_owned(),
        "assetOffline" => tl!("The file is offline.").to_owned(),
        "undecodableVideo" => {
            tl!("The picture cannot be decoded, so the video cannot be converted for this disc.")
                .to_owned()
        }
        "tooManyChapters" => tl!("There are more than 99 chapters.").to_owned(),
        "tooManyAudio" => tl!("There are more than 8 audio tracks.").to_owned(),
        "tooManySubtitles" => tl!("There are more than 32 subtitle tracks.").to_owned(),
        "firstChapter" => tl!("The first chapter is not at the start.").to_owned(),
        "chapterOrder" => tl!("The chapters are out of order.").to_owned(),
        "timelineBitrateTooHigh" => bitrate_text(&problem.message),
        "subtitleTextOverflow" => overflow_text(&problem.message),
        "subtitleSpacing" => spacing_text(&problem.message),
        "subtitleCharacters" => characters_text(&problem.message),
        "menuCharacters" => {
            let characters = problem.message.split_once("without a font: ");
            tlf!(
                "No font was found on this computer for some characters of the menu: {text}",
                text = characters.map_or("", |(_, characters)| characters)
            )
        }
        "playbackType" => {
            tl!("On a DVD, random and shuffle play pick from the first 64 entries only.").to_owned()
        }
        // M15.30: the engine's other problems in the window's language (they showed its English message).
        "capacityExceeded" => match numbers(&problem.message)[..] {
            [needed, capacity] if problem.message.starts_with("estimated") => tlf!(
                "The project needs about {needed}, more than the disc holds ({capacity}).",
                needed = crate::build_panel::format_bytes(needed),
                capacity = crate::build_panel::format_bytes(capacity)
            ),
            // The estimate itself failed for want of room: its reason.
            _ => tlf!(
                "The project does not fit on the disc: {message}",
                message = problem.message
            ),
        },
        "unsupportedMedia" => tlf!(
            "The disc's size cannot be estimated: {message}",
            message = problem.message
        ),
        "lowBitrate" => match numbers(&problem.message)[..] {
            [rate, least] => tlf!(
                "The video's bit rate ({rate}) is below {least}: the picture may be poor. Shorten the titles or choose a larger disc.",
                rate = bits_text(rate),
                least = bits_text(least)
            ),
            _ => tl!("The video's bit rate is low: the picture may be poor.").to_owned(),
        },
        "menuAspectMix" => match problem.message.rsplit_once(" as ") {
            Some((_, aspect)) => tlf!(
                "The menus mix 4:3 and 16:9: the disc shows every menu as {aspect}.",
                aspect = aspect
            ),
            None => tl!("The menus mix 4:3 and 16:9.").to_owned(),
        },
        "menuDuration" => tlf!(
            "The menu's duration must be from 1 to {most} seconds.",
            most = disccraft_project::MAX_MENU_SECONDS
        ),
        "missingAsset" => tl!("A file it uses is missing, or is not of the kind it needs.").to_owned(),
        "missingTarget" => tl!("A link goes to an item that no longer exists.").to_owned(),
        // M6.892: every link but a button's own; First Play's and the Title Button's are in no item's row.
        "missingButton" => {
            let text = tl!(
                "The link chooses a button the menu does not have: the menu opens on its default button."
            );
            if problem.message.starts_with("First Play") {
                format!("{}: {text}", tl!("First Play"))
            } else if problem.message.starts_with("the Title Button") {
                format!("{}: {text}", tl!("Title Button"))
            } else {
                text.to_owned()
            }
        }
        "layerBreakTimeline" => tl!("The layer break's timeline no longer exists.").to_owned(),
        "layerBreakTime" => tl!("The layer break is before the timeline's start.").to_owned(),
        "layerBreakUnused" => {
            tl!("The manual layer break is used only on a dual-layer DVD (DVD9).").to_owned()
        }
        "tooManyTitles" => tl!("A DVD holds at most 99 titles.").to_owned(),
        "tooManyEntries" => tl!("There are more than 99 entries.").to_owned(),
        "badSlideDuration" => {
            tl!("A slide's duration must be from 0.5 seconds to 1 hour.").to_owned()
        }
        "badParentalLevel" => tl!("The parental level is out of range.").to_owned(),
        "badParentalChapter" => tlf!(
            "A chapter's parental alternative cannot be used: the chapter must exist, its level be 2 to 8 and the alternative a video, at most {most} in a timeline.",
            most = disccraft_project::MAX_PARENTAL_CHAPTERS
        ),
        "badRegion" => tl!("The DVD region is not one of 1 to 8.").to_owned(),
        "subtitleCues" => tl!(
            "The subtitles cannot be used: each must start before it ends and after the one before, and a picture subtitle needs its file and a place in the frame."
        )
        .to_owned(),
        "idMismatch" | "nextId" => tl!(
            "The project file does not hold together: it was changed outside DiscCraft."
        )
        .to_owned(),
        _ => problem.message.clone(),
    }
}

/// The number an engine message has after the first `words`.
fn number_after(message: &str, words: &str) -> u64 {
    message
        .split_once(words)
        .and_then(|(_, rest)| numbers(rest).first().copied())
        .unwrap_or_default()
}

/// A bit rate chosen for a clip of a Blu-ray that is more than the sound leaves it (M6.909), with the most there is room
/// for; or a DVD's streams over what its drive reads.
fn bitrate_text(message: &str) -> String {
    // (The last of them: the clip's name is in front, and may say anything.)
    let room = message.rsplit_once(" room for ");
    match room.map_or(0, |(_, room)| number_after(room, "")) {
        0 => tl!("The timeline's bit rate is too high.").to_owned(),
        // (Cut to a tenth, not rounded: a rate there is room for.)
        room => tlf!(
            "A clip's bit rate is too high for a Blu-ray beside the timeline's sound: {rate} Mbps at most.",
            rate = format!("{}.{}", room / 1000, room % 1000 / 100)
        ),
    }
}

/// The whole numbers in an engine message, in order (the bytes and bit rates of the capacity problems).
fn numbers(message: &str) -> Vec<u64> {
    message
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|digits| digits.parse().ok())
        .collect()
}

/// A bit rate in bits per second, as megabits.
fn bits_text(bits: u64) -> String {
    let kbps = u32::try_from(bits / 1000).unwrap_or(u32::MAX);
    crate::transcode_settings::mbps_text(kbps)
}

/// Encore's wording of a subtitle that overflows its text frame: the subtitle track with the in and out points
/// (字幕のオーバーフロー: 字幕トラック 1、00;00;04;00 から 00;00;06;01 まで), or the slide of a slideshow.
fn overflow_text(message: &str) -> String {
    let place = message
        .split_once("subtitle overflow: ")
        .map(|(_, place)| place);
    let track = place.and_then(|place| {
        let (track, span) = place.strip_prefix("subtitle track ")?.split_once(", ")?;
        let (start, end) = span.split_once(" to ")?;
        Some(tlf!(
            "Subtitle overflow: subtitle track {n}, {a} to {b}",
            n = track,
            a = start,
            b = end
        ))
    });
    let slide = place.and_then(|place| {
        let slide = place.strip_prefix("slide ")?;
        Some(tlf!("Subtitle overflow: slide {n}", n = slide))
    });
    track
        .or(slide)
        .unwrap_or_else(|| tl!("Subtitle text does not fit.").to_owned())
}

/// The wording of subtitles with characters that no font has: the track with the first one's time, or the slide, and
/// the characters.
fn characters_text(message: &str) -> String {
    let found = message
        .split_once("without a font: ")
        .and_then(|(_, place)| place.split_once(": "));
    let track = found.and_then(|(place, characters)| {
        let (track, start) = place.strip_prefix("subtitle track ")?.split_once(", ")?;
        Some(tlf!(
            "No font was found on this computer for some characters of subtitle track {n} (the first at {a}): {text}",
            n = track,
            a = start,
            text = characters
        ))
    });
    let slide = found.and_then(|(place, characters)| {
        let slide = place.strip_prefix("slide ")?;
        Some(tlf!(
            "No font was found on this computer for some characters of the subtitle of slide {n}: {text}",
            n = slide,
            text = characters
        ))
    });
    track.or(slide).unwrap_or_else(|| {
        tl!("No font was found on this computer for some characters of the subtitles.").to_owned()
    })
}

/// The wording of two subtitles that are too close on a Blu-ray disc: the track and where the gap is.
fn spacing_text(message: &str) -> String {
    message
        .split_once(": subtitle track ")
        .and_then(|(_, place)| {
            let (track, span) = place.split_once(", ")?;
            let (start, end) = span.split_once(" to ")?;
            Some(tlf!(
                "Subtitles are less than 5 frames apart: subtitle track {n}, {a} to {b}",
                n = track,
                a = start,
                b = end
            ))
        })
        .unwrap_or_else(|| tl!("Subtitles are less than 5 frames apart.").to_owned())
}

/// The results by item, in the order the items first appear.
#[must_use]
pub(crate) fn check_rows(
    project: &disccraft_project::Project,
    visible: &[&ProblemView],
) -> Vec<CheckRow> {
    let mut rows: Vec<CheckRow> = Vec::new();
    for problem in visible {
        let name =
            subject_name(project, &problem.message).unwrap_or_else(|| tl!("Disc").to_owned());
        let entry = (problem.severity.clone(), problem_text(problem));
        match rows.iter_mut().find(|row| row.name == name) {
            Some(row) => row.problems.push(entry),
            None => rows.push(CheckRow {
                name,
                problems: vec![entry],
            }),
        }
    }
    rows
}

/// Tests for the check window.
#[cfg(test)]
mod tests {
    use super::{CheckCategory, CheckWindow, overflow_text, severity_label, visible_problems};
    use crate::build_panel::ProblemView;
    use crate::i18n::{Language, set_current};

    /// The overflow of a timeline's subtitle names its track and times; a slide's names the slide (whatever the
    /// language of the words around them).
    #[test]
    fn overflow_names_the_subtitle() {
        let text = overflow_text(
            "timeline 3 subtitle overflow: subtitle track 1, 00;00;04;00 to 00;00;06;01",
        );
        assert!(
            text.contains(" 1") && text.contains("00;00;04;00") && text.contains("00;00;06;01"),
            "{text}"
        );
        assert!(!text.contains("timeline 3"), "{text}");
        let text = overflow_text("slideshow 9 subtitle overflow: slide 2");
        assert!(text.contains(" 2") && !text.contains('9'), "{text}");
        assert!(!overflow_text("something else").contains("something"));
    }

    /// M6.909: a clip whose chosen bit rate leaves no room for the sound is shown with the most there is room for.
    #[test]
    fn a_clips_rate_over_the_room_names_the_room() {
        let text = super::bitrate_text(
            "timeline 3 cannot send room for 2 at its bit rate of 40000 kbit/s beside 13824 kbit/s of sound: a Blu-ray's \
             stream has room for 31686 kbit/s",
        );
        assert!(text.contains("31.6 Mbps"), "{text}");
        let dvd = super::bitrate_text(
            "timeline 7 bit rate 10536000 exceeds 9800000 bits per second (video 9000000, audio 1536000)",
        );
        assert!(!dvd.is_empty() && !dvd.contains("Mbps"), "{dvd}");
    }

    /// Every problem the engine reports shows in the window's words, not its English message (M15.30); the
    /// capacity problems keep their sizes.
    #[test]
    fn the_engines_problems_are_in_the_windows_words() {
        set_current(Language::Ja);
        let view = |code: &str, message: &str| ProblemView {
            severity: "error".to_owned(),
            code: code.to_owned(),
            message: message.to_owned(),
        };
        for (code, message) in [
            (
                "missingTarget",
                "menu 1 button 0 targets missing timeline 4",
            ),
            (
                "missingButton",
                "First Play chooses button 4 of menu 1, which has 3: the menu opens on its default button",
            ),
            (
                "missingAsset",
                "timeline 2 references missing video asset 7",
            ),
            ("menuDuration", "menu 3 must stay between 1 and 254 seconds"),
            (
                "menuAspectMix",
                "menus mix 4:3 and 16:9; the disc shows every menu as 16:9",
            ),
            (
                "layerBreakTimeline",
                "the layer break's timeline 5 does not exist",
            ),
            (
                "layerBreakTime",
                "the layer break time is before the timeline's start",
            ),
            (
                "layerBreakUnused",
                "the manual layer break is used only for a dual-layer DVD (DVD9)",
            ),
            ("tooManyTitles", "DVD supports at most 99 titles, found 120"),
            (
                "tooManyEntries",
                "chapter playlist 1 has more than 99 entries",
            ),
            (
                "badSlideDuration",
                "slideshow 1 slide 0 duration is outside 0.5s..=1h",
            ),
            ("badParentalLevel", "parental level 9 is outside 1..=8"),
            (
                "badParentalChapter",
                "a parental alternative of \"Main\": level 1 is outside 2..=8",
            ),
            ("badRegion", "DVD region 9 is outside 1..=8"),
            (
                "subtitleCues",
                "subtitle asset 3: subtitle 2 is out of order",
            ),
            (
                "subtitleCharacters",
                "timeline 3 subtitles have characters without a font: subtitle track 1, 00;00;01;00: \u{e000} (U+E000)",
            ),
            (
                "subtitleCharacters",
                "slideshow 3 subtitles have characters without a font: slide 2: \u{e000} (U+E000)",
            ),
            (
                "menuCharacters",
                "menu 3 has characters without a font: \u{e000} (U+E000)",
            ),
            (
                "noTitles",
                "the project has no timeline or slideshow to put on a disc",
            ),
            (
                "chapterPastEnd",
                "timeline 2 chapter 3 (00;00;05;00) is past the end of the video (00;00;04;00)",
            ),
            (
                "chaptersShareGop",
                "timeline 2 chapters 1 and 2 (00;00;00;00 and 00;00;00;03) fall in the same GOP of the video, which goes on the disc as it is",
            ),
            (
                "trimNotAtGop",
                "timeline 2 clip 1 is trimmed to a frame that starts no GOP of its video, which goes on the disc as it is",
            ),
            (
                "layerBreakPastEnd",
                "timeline 2 layer break (00;00;05;00) is past the end of the video (00;00;04;00)",
            ),
            (
                "unreadableFile",
                "asset 1 cannot be read: unsupported media: unrecognised format",
            ),
            ("idMismatch", "asset key 3 does not match id 4"),
            ("nextId", "menu id 9 is not below next_id 4"),
            (
                "capacityExceeded",
                "estimated 5000000000 bytes exceeds capacity 4700000000 bytes",
            ),
            (
                "lowBitrate",
                "video bitrate 1500000 is below 2000000 bits per second",
            ),
        ] {
            let text = super::problem_text(&view(code, message));
            assert!(
                !text.is_empty() && !text.contains(message) && !text.is_ascii(),
                "{code}: {text}"
            );
        }
        let text = super::problem_text(&view(
            "capacityExceeded",
            "estimated 5000000000 bytes exceeds capacity 4700000000 bytes",
        ));
        assert!(
            text.contains("4.66 GiB") && text.contains("4.38 GiB"),
            "{text}"
        );
        // (The estimate itself failed: its numbers are seconds and a bit rate.)
        let text = super::problem_text(&view(
            "capacityExceeded",
            "invalid: the timelines are too long for the disc capacity (36000 s at 900 kbit/s)",
        ));
        assert!(text.contains("36000 s") && !text.contains('B'), "{text}");
        // M6.867: the numbers of the chapters, not of the timeline.
        for (code, message, numbers) in [
            (
                "chaptersShareGop",
                "timeline 7 chapters 4 and 5 (00;00;00;00 and 00;00;00;03) fall in the same GOP of the video, which goes on the disc as it is",
                ["4", "5"],
            ),
            (
                "chapterPastEnd",
                "timeline 7 chapter 12 (00;00;05;00) is past the end of the video (00;00;04;00)",
                ["12", ""],
            ),
        ] {
            let text = super::problem_text(&view(code, message));
            assert!(
                numbers.iter().all(|number| text.contains(number)) && !text.contains('7'),
                "{text}"
            );
        }
        let text = super::problem_text(&view(
            "lowBitrate",
            "video bitrate 1500000 is below 2000000 bits per second",
        ));
        assert!(
            text.contains("1.5 Mbps") && text.contains("2 Mbps"),
            "{text}"
        );
        set_current(Language::En);
    }

    /// Maps one code for every category and an unknown code.
    #[test]
    fn of_code_maps_each_category() {
        assert_eq!(
            CheckCategory::of_code("missingTarget"),
            CheckCategory::ButtonLinks
        );
        assert_eq!(
            CheckCategory::of_code("buttonUnreachable"),
            CheckCategory::ButtonLinks
        );
        // M6.699: a loop of menus is about the links between them (GitHub PR #40 filed it under End Actions).
        assert_eq!(
            CheckCategory::of_code("menuWithoutExit"),
            CheckCategory::ButtonLinks
        );
        assert_eq!(
            CheckCategory::of_code("endActionNotSet"),
            CheckCategory::EndActions
        );
        assert_eq!(
            CheckCategory::of_code("firstPlayNotSet"),
            CheckCategory::FirstPlay
        );
        assert_eq!(
            CheckCategory::of_code("unreachableMenu"),
            CheckCategory::Orphans
        );
        assert_eq!(
            CheckCategory::of_code("chapterOrder"),
            CheckCategory::Chapters
        );
        assert_eq!(CheckCategory::of_code("assetOffline"), CheckCategory::Media);
        assert_eq!(
            CheckCategory::of_code("tooManyAudio"),
            CheckCategory::StreamLimits
        );
        assert_eq!(
            CheckCategory::of_code("capacityExceeded"),
            CheckCategory::Capacity
        );
        assert_eq!(
            CheckCategory::of_code("buttonsOverlap"),
            CheckCategory::OverlappingButtons
        );
        assert_eq!(
            CheckCategory::of_code("menuWithoutButtons"),
            CheckCategory::MenuSize
        );
        assert_eq!(
            CheckCategory::of_code("emptySlideshow"),
            CheckCategory::Playlists
        );
        assert_eq!(CheckCategory::of_code("unknown"), CheckCategory::Other);
    }

    /// Hides problems from disabled categories.
    #[test]
    fn visible_problems_hides_disabled_category() {
        let mut window = CheckWindow::default();

        for (enabled, category) in window.enabled.iter_mut().zip(CheckCategory::ALL) {
            *enabled = category != CheckCategory::ButtonLinks;
        }

        let problems = vec![
            ProblemView {
                severity: "error".to_owned(),
                code: "missingTarget".to_owned(),
                message: "link".to_owned(),
            },
            ProblemView {
                severity: "warning".to_owned(),
                code: "unknown".to_owned(),
                message: "other".to_owned(),
            },
        ];

        let visible = visible_problems(&window, &problems);

        assert_eq!(visible.len(), 1);
        assert!(visible.iter().any(|problem| problem.message == "other"));
    }

    /// Uses the current language for severity labels.
    #[test]
    fn severity_label_uses_current_language() {
        set_current(Language::En);

        assert_eq!(severity_label("error"), "Error");
        assert_eq!(severity_label("warning"), "Warning");
        assert_eq!(severity_label("info"), "Info");

        set_current(Language::Ja);
    }

    /// Default window is closed and has every category enabled.
    #[test]
    fn default_window_is_closed_with_all_categories_enabled() {
        let window = CheckWindow::default();

        assert!(!window.open);
        assert!(window.enabled.iter().all(|enabled| *enabled));
    }

    /// Encore lists one line per item, and words the common problems its own way.
    #[test]
    fn results_are_grouped_by_item() -> Result<(), Box<dyn std::error::Error>> {
        set_current(Language::En);
        let mut project = disccraft_project::Project::default();
        let video = project.add_asset(std::path::Path::new("a.m2v"))?;
        let timeline = project.add_timeline(video, None)?;
        let name = project
            .timeline(timeline)
            .map(|timeline| timeline.name.clone())
            .unwrap_or_default();
        let problem = |code: &str, message: String| ProblemView {
            severity: "warning".to_owned(),
            code: code.to_owned(),
            message,
        };
        let problems = [
            problem(
                "endActionNotSet",
                format!("timeline {} end action is not set", timeline.0),
            ),
            problem(
                "capacityExceeded",
                "estimated 9 bytes exceeds capacity 1 bytes".to_owned(),
            ),
            problem(
                "unreachableTimeline",
                format!("timeline {} is unreachable", timeline.0),
            ),
        ];
        let visible: Vec<&ProblemView> = problems.iter().collect();
        let rows = super::check_rows(&project, &visible);
        assert_eq!(rows.len(), 2);
        let first = rows.first().ok_or("no rows")?;
        assert_eq!(first.name, name);
        let texts: Vec<&str> = first
            .problems
            .iter()
            .map(|(_, text)| text.as_str())
            .collect();
        assert_eq!(texts, ["The end action is not set.", "Orphaned timeline"]);
        let second = rows.get(1).ok_or("one row")?;
        assert_eq!(second.name, "Disc");
        // A problem with wording of its own, and one that keeps the engine's message.
        let more = [
            problem("menuWithoutButtons", "menu 99 has no buttons".to_owned()),
            problem("navigation", "something else".to_owned()),
        ];
        let visible: Vec<&ProblemView> = more.iter().collect();
        let texts: Vec<String> = super::check_rows(&project, &visible)
            .iter()
            .flat_map(|row| row.problems.iter().map(|(_, text)| text.clone()))
            .collect();
        assert_eq!(texts, ["The menu has no buttons.", "something else"]);
        set_current(Language::Ja);
        Ok(())
    }

    #[test]
    fn long_problem_fits_the_results_grid() {
        let message = "Require LPCM for FLAC stopped Dolby Digital fallback. ".repeat(5);
        let rows = [super::CheckRow {
            name: "Timeline 1".to_owned(),
            problems: vec![("error".to_owned(), message)],
        }];
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        for _ in 0..3 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(680.0);
                crate::DiscCraftApp::draw_results_grid(ui, &rows);
                assert!(ui.min_rect().width() <= 681.0);
            });
            output.textures_delta.clear();
        }
    }

    /// M6.601 (a tester's crash): clicking "n errors" in the results opens the item's problems under it. It panicked:
    /// the fold sits in a cell of the table, which lays out across, and egui indents only a column.
    #[test]
    fn opening_an_items_problems_shows_them() {
        fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(text) => out.push((
                    text.galley.text().to_owned(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                )),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
                _ => {}
            }
        }
        let rows = [super::CheckRow {
            name: "Menu 1".to_owned(),
            problems: vec![
                ("error".to_owned(), "first problem".to_owned()),
                ("warning".to_owned(), "second problem".to_owned()),
            ],
        }];
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let frame = |events: Vec<egui::Event>, time: f64| {
            let input = egui::RawInput {
                events,
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                crate::DiscCraftApp::draw_results_grid(ui, &rows);
            });
            output.textures_delta.clear();
            let mut painted = Vec::new();
            output
                .shapes
                .iter()
                .for_each(|clipped| texts(&clipped.shape, &mut painted));
            painted
        };
        let closed = frame(Vec::new(), 0.0);
        assert!(!closed.iter().any(|(text, _)| text == "first problem"));
        // The fold's heading: the one text with the count (the name has a 1, the problems are hidden).
        let heading = closed
            .iter()
            .find(|(text, _)| text.contains('2'))
            .map(|(_, rect)| rect.center());
        assert!(heading.is_some(), "no heading in {closed:?}");
        let at = heading.unwrap_or_default();
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = frame(vec![egui::Event::PointerMoved(at), press(true)], 0.1);
        let _ = frame(vec![press(false)], 0.2);
        let open = frame(Vec::new(), 0.3);
        for text in ["first problem", "second problem"] {
            assert!(
                open.iter().any(|(shown, _)| shown == text),
                "{text} in {open:?}"
            );
        }
    }

    /// The item is read from the head of the engine's message.
    #[test]
    fn the_subject_is_read_from_the_message() {
        assert_eq!(
            super::problem_subject("menu 4 button 2 has no link"),
            Some(("menu", 4, Some(2)))
        );
        assert_eq!(
            super::problem_subject("chapter playlist 7 has no entries"),
            Some(("chapter playlist", 7, None))
        );
        // M6.698: the arrow-key check's message names the menu and the button (GitHub PR #39 had a colon after the
        // menu, which filed it under the disc).
        assert_eq!(
            super::problem_subject(
                "menu 3 button 0 cannot be reached with the arrow keys from the button the menu opens on"
            ),
            Some(("menu", 3, Some(0)))
        );
        assert_eq!(super::problem_subject("menus mix 4:3 and 16:9"), None);
        assert_eq!(super::problem_subject("timeline x"), None);
    }
}
