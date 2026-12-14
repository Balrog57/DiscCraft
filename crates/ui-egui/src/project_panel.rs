//! 左のグループの中身: プロジェクト（すべての項目の表）、メニューの一覧、タイムラインの一覧、ビルド。
//!
//! Encore のプロジェクトパネルと同じく、上に選択中の項目の概要、その下に「名前 / 種類 / デュレーション」の表、
//! いちばん下に読み込みと新規作成のボタンを置く。表の行はピックウィップの落とし先にもなる。

use crate::DiscCraftApp;
use crate::app::Selection;
use crate::build_panel::format_bytes;
use crate::flowchart::NodeId;
use crate::i18n::{tl, tlf};
use crate::menu_editor::link_label;
use crate::timeline_view::{frame_rate, ticks_to_seconds, timecode};
use crate::widgets::CraftMenuRows as _;
use crate::widgets::CraftTips as _;
use crate::widgets::CraftWidgets as _;

use disccraft_build::OutputKind;
use disccraft_project::{AssetId, AssetKind, DiscKind, MenuId, TimelineId};
use egui::Ui;
use serde_json::{Value, json};

/// The size of a kind's icon before a row's name (a film, a menu, a picture, a folder…).
const KIND_ICON: egui::Vec2 = egui::vec2(14.0, 12.0);
/// How far a kind's icon stands in from its box.
const KIND_ICON_INSET: egui::Vec2 = egui::vec2(0.5, 1.0);
/// The rounding of a kind icon's shapes.
const KIND_ICON_RADIUS: f32 = 1.0;
/// How far the front picture of a slideshow's icon stands from the one behind it.
const KIND_ICON_STACK: egui::Vec2 = egui::vec2(3.0, 3.0);
/// The height of a folder icon's tab.
const KIND_ICON_TAB: egui::Vec2 = egui::vec2(0.0, 3.0);
/// The rounding of that tab.
const KIND_ICON_TAB_RADIUS: f32 = 0.5;

/// アセットの `asset.probe` の結果（アセットごとに 1 回だけ問い合わせて覚える）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ProbeInfo {
    /// 長さ（秒）。分からないときは `None`。
    pub(crate) seconds: Option<f64>,
    /// 映像の寸法（幅, 高さ）。
    pub(crate) dimensions: Option<(u32, u32)>,
    /// 映像のフレームレート。
    pub(crate) fps: Option<f64>,
    /// ファイルの大きさ（バイト）。
    pub(crate) size: Option<u64>,
    /// ファイルの最終変更日時（UNIX 秒）。
    pub(crate) modified: Option<i64>,
    /// 映像に音声があるか（映像のアセットだけ。読めなければ `false`）。
    pub(crate) audio: bool,
    /// How many sound streams its file has, when it has any and they were counted (M6.1076).
    pub(crate) streams: Option<u32>,
    /// How the video's frames are scanned (Encore's フィールドタイプ), when its headers say.
    pub(crate) field: Option<FieldScan>,
}

/// How a video's frames are scanned (`asset.probe`'s "fieldType"; Encore's フィールドタイプ).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldScan {
    /// Whole frames.
    Progressive,
    /// The upper (odd) field first.
    UpperFirst,
    /// The lower (even) field first.
    LowerFirst,
}

impl FieldScan {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "progressive" => Some(Self::Progressive),
            "upperFirst" => Some(Self::UpperFirst),
            "lowerFirst" => Some(Self::LowerFirst),
            _ => None,
        }
    }

    /// Encore's words for it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Progressive => tl!("No Fields (Progressive Scan)"),
            Self::UpperFirst => tl!("Odd Field First"),
            Self::LowerFirst => tl!("Even Field First"),
        }
    }
}

/// プロジェクトの表の列（Encore の「列の表示 / 非表示」の並び。名前は常に出る）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectColumn {
    Name,
    Type,
    Duration,
    Dimensions,
    DvdStatus,
    DvdSettings,
    BlurayStatus,
    BluraySettings,
    Size,
    Category,
    Description,
    Modified,
    Path,
    /// The file's average bitrate (Encore's ビットレート column).
    Bitrate,
}

impl ProjectColumn {
    /// The columns in the order they are shown (the table and Show / Hide Columns): Encore's, with the bitrate
    /// after the size.
    pub(crate) const SHOWN: [ProjectColumn; 14] = [
        ProjectColumn::Name,
        ProjectColumn::Type,
        ProjectColumn::Duration,
        ProjectColumn::Dimensions,
        ProjectColumn::DvdStatus,
        ProjectColumn::DvdSettings,
        ProjectColumn::BlurayStatus,
        ProjectColumn::BluraySettings,
        ProjectColumn::Size,
        ProjectColumn::Bitrate,
        ProjectColumn::Category,
        ProjectColumn::Description,
        ProjectColumn::Modified,
        ProjectColumn::Path,
    ];

    /// 全列。並びは列の番号（保存してある列の幅と並べ替えの列）なので変えず、新しい列は後ろに足す。
    pub(crate) const ALL: [ProjectColumn; 14] = [
        ProjectColumn::Name,
        ProjectColumn::Type,
        ProjectColumn::Duration,
        ProjectColumn::Dimensions,
        ProjectColumn::DvdStatus,
        ProjectColumn::DvdSettings,
        ProjectColumn::BlurayStatus,
        ProjectColumn::BluraySettings,
        ProjectColumn::Size,
        ProjectColumn::Category,
        ProjectColumn::Description,
        ProjectColumn::Modified,
        ProjectColumn::Path,
        ProjectColumn::Bitrate,
    ];

    /// 見出し。
    pub(crate) fn label(self) -> &'static str {
        match self {
            ProjectColumn::Name => tl!("Name"),
            ProjectColumn::Type => tl!("Type"),
            ProjectColumn::Duration => tl!("Duration"),
            ProjectColumn::Dimensions => tl!("Dimensions"),
            ProjectColumn::DvdStatus => tl!("DVD Transcode Status"),
            ProjectColumn::DvdSettings => tl!("DVD Transcode Settings"),
            ProjectColumn::BlurayStatus => tl!("Blu-ray Transcode Status"),
            ProjectColumn::BluraySettings => tl!("Blu-ray Transcode Settings"),
            ProjectColumn::Size => tl!("Size"),
            ProjectColumn::Bitrate => tl!("Bitrate"),
            ProjectColumn::Category => tl!("Media Category"),
            ProjectColumn::Description => tl!("Description"),
            ProjectColumn::Modified => tl!("Last Modified"),
            ProjectColumn::Path => tl!("File Path"),
        }
    }

    /// 初期状態で出す列（Encore と同じ。寸法・メディアカテゴリ・説明・ファイルパスは隠れている）。
    pub(crate) fn shown_by_default(self) -> bool {
        !matches!(
            self,
            ProjectColumn::Dimensions
                | ProjectColumn::Category
                | ProjectColumn::Description
                | ProjectColumn::Path
                | ProjectColumn::Bitrate
        )
    }

    /// `ALL` の中の位置（並べ替えの列番号）。
    fn index(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }

    /// The column's width before it is dragged (M6.469): Encore's (名前 222, 種類 78, デュレーション 78, DVD トランスコード
    /// ステータス 113, DVD トランスコード設定 223, the Blu-ray ones 78, as its Project panel opens) for its 11-pixel text,
    /// grown with the interface's text (M9.68: 12 pixels, so that a duration still fits), less the gap between cells;
    /// the columns Encore hides at first take the width of one of the same sort. The suite's digits are wider than
    /// Encore's font's: the Duration column is a little wider (M6.1004: "00;00;05;00" was cut to "00;00;0...0").
    pub(crate) fn encore_width(self) -> f32 {
        let encore: f32 = match self {
            ProjectColumn::Name | ProjectColumn::DvdSettings => 222.0,
            ProjectColumn::DvdStatus | ProjectColumn::Category | ProjectColumn::Modified => 113.0,
            ProjectColumn::Description | ProjectColumn::Path => 222.0,
            ProjectColumn::Duration => 84.0,
            ProjectColumn::Type
            | ProjectColumn::Dimensions
            | ProjectColumn::BlurayStatus
            | ProjectColumn::BluraySettings
            | ProjectColumn::Size
            | ProjectColumn::Bitrate => 78.0,
        };
        (encore * crate::fonts::body_size() / 11.0).round() - CELL_GAP
    }
}

/// The gap between a table's cells (egui's item spacing in the theme).
const CELL_GAP: f32 = 7.0;
/// The room before an item's mark in the Name column (Encore: the mark 17 in from the column's edge, room for a
/// folder's triangle).
const NAME_LEAD: f32 = 16.0;

/// アセットのトランスコードステータス（`asset.transcodeStatus`）。Encore の「トランスコードステータス」の列に当たる。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TranscodeState {
    /// トランスコードできない素材（画像、字幕など）。
    NotApplicable,
    /// ディスクの形式に合っていて、そのまま使う。
    Unneeded,
    /// ビルドでトランスコードする。
    Untranscoded,
    /// 今の設定でのトランスコードがビルドのキャッシュにある。
    Transcoded,
}

impl TranscodeState {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "n/a" => Some(Self::NotApplicable),
            "unneeded" => Some(Self::Unneeded),
            "untranscoded" => Some(Self::Untranscoded),
            "transcoded" => Some(Self::Transcoded),
            _ => None,
        }
    }

    /// ステータスの列の文字。
    pub(crate) fn status_label(self) -> &'static str {
        match self {
            Self::NotApplicable => tl!("N/A"),
            Self::Unneeded => tl!("Don't Transcode"),
            Self::Untranscoded => tl!("Untranscoded"),
            Self::Transcoded => tl!("Transcoded"),
        }
    }

    /// 設定の列の文字。形式に合わない素材はビルドが自動でトランスコードする。
    pub(crate) fn setting_label(self) -> &'static str {
        match self {
            Self::NotApplicable => tl!("N/A"),
            Self::Unneeded => tl!("Don't Transcode"),
            Self::Untranscoded | Self::Transcoded => tl!("Automatic"),
        }
    }

    /// The settings column (DVD, or Blu-ray when `bluray`) for an asset `asset` (`None`: no asset's row): the name
    /// of its quality preset or rate when it is transcoded (M6.251, M6.307), else as [`Self::setting_label`].
    pub(crate) fn setting_text(
        self,
        asset: Option<&disccraft_project::Asset>,
        bluray: bool,
    ) -> String {
        match (self, asset) {
            (Self::Untranscoded | Self::Transcoded, Some(asset)) if bluray => {
                crate::transcode_settings::bluray_setting_name(asset, None)
            }
            (Self::Untranscoded | Self::Transcoded, Some(asset)) => {
                crate::transcode_settings::dvd_setting_name(asset)
            }
            _ => self.setting_label().to_owned(),
        }
    }

    /// もう一方のディスクの種類での状態。容量が変わるとビットレートも変わるので、キャッシュは使えない。
    fn for_other_kind(self) -> Self {
        match self {
            Self::Transcoded => Self::Untranscoded,
            other => other,
        }
    }

    /// （DVD, Blu-ray）の列に出す状態。キャッシュがあるのは今のディスクの種類だけ。
    pub(crate) fn by_kind(self, kind: DiscKind) -> (Self, Self) {
        match kind {
            DiscKind::Dvd => (self, self.for_other_kind()),
            DiscKind::BluRay => (self.for_other_kind(), self),
        }
    }
}

/// 値がないときの表示（Encore と同じ）。
const NO_VALUE: &str = "--";

/// プロジェクトパネルに出す項目の種類（Encore の「異なる種類の項目の表示を切り替え」）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProjectFilter {
    pub(crate) assets: bool,
    pub(crate) menus: bool,
    pub(crate) timelines: bool,
    pub(crate) slideshows: bool,
    pub(crate) playlists: bool,
    pub(crate) chapter_playlists: bool,
}

impl Default for ProjectFilter {
    fn default() -> Self {
        Self {
            assets: true,
            menus: true,
            timelines: true,
            slideshows: true,
            playlists: true,
            chapter_playlists: true,
        }
    }
}

impl ProjectFilter {
    /// Whether a row of this kind is shown.
    fn shows(self, selection: Selection) -> bool {
        match selection {
            Selection::Asset(_) => self.assets,
            Selection::Menu(_) => self.menus,
            Selection::Timeline(_) => self.timelines,
            Selection::Slideshow(_) => self.slideshows,
            Selection::Playlist(_) => self.playlists,
            Selection::ChapterPlaylist(_) => self.chapter_playlists,
            Selection::None => true,
        }
    }

    /// Whether every kind is shown.
    fn shows_all(self) -> bool {
        self == Self::default()
    }
}

/// タイムラインの表の 1 行。
struct TimelineRow {
    id: TimelineId,
    name: String,
    video: AssetId,
    chapters: usize,
    end_action: String,
    override_link: String,
    remote: String,
    /// 長さ（秒）。分からないときは `None`。
    seconds: Option<f64>,
}

/// プロジェクトの表の 1 行。
struct ProjectRow {
    /// 行を押したときの選択。
    selection: Selection,
    /// ピックウィップの落とし先（アセットは `None`）。
    node: Option<NodeId>,
    /// 名前。
    name: String,
    /// 種類。
    kind: &'static str,
    /// 名前の前の小さな絵。
    icon: RowIcon,
    /// デュレーション（秒）。分からないときは `None`。
    seconds: Option<f64>,
    /// 素材のフレームレート（デュレーションをその素材のタイムコードで出す。Encore と同じ）。
    fps: Option<f64>,
    /// トランスコードステータス（DVD, Blu-ray。アセットとタイムラインの本編。ほかは `None`）。
    transcode: Option<(TranscodeState, TranscodeState)>,
    /// The asset itself, for its transcode settings (`None` for rows that are not assets).
    transcode_asset: Option<disccraft_project::Asset>,
    /// 寸法（映像・画像のアセットは素材の、メニューとタイムラインはディスクの）。
    dimensions: Option<(u32, u32)>,
    /// ファイルの大きさ（アセットだけ）。
    size: Option<u64>,
    /// メディアのカテゴリ（アセットだけ。ほかは ""）。
    category: &'static str,
    /// 説明の 1 行目。
    description: String,
    /// ファイルパス（アセットだけ）。
    path: String,
    /// フォルダーの行ならそのフォルダー（項目の行は `None`）。
    folder: Option<u64>,
    /// 入れ子の深さ（root は 0）。
    depth: usize,
    /// ファイルの最終変更日時（UNIX 秒。アセットだけ）。
    modified: Option<i64>,
}

/// プロジェクトの表の行のドラッグ（項目かフォルダーの id）。フォルダーの行に落とすとその中へ入る。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DragRow(pub(crate) u64);

/// 選択が指す項目の id（アセット・タイムライン・メニュー・スライドショー・再生リスト）。
pub(crate) fn selection_item_id(selection: Selection) -> Option<u64> {
    match selection {
        Selection::Asset(id) => Some(id.0),
        Selection::Timeline(id) => Some(id.0),
        Selection::Menu(id) => Some(id.0),
        Selection::Slideshow(id) | Selection::Playlist(id) | Selection::ChapterPlaylist(id) => {
            Some(id)
        }
        Selection::None => None,
    }
}

/// フォルダーの名前を root からつないだもの（"写真 / 2026"）。
pub(crate) fn folder_path(project: &disccraft_project::Project, folder: u64) -> String {
    let mut parts = Vec::new();
    let mut current = Some(folder);
    for _ in 0..=project.folders.len() {
        let Some(id) = current else {
            break;
        };
        let Some(item) = project.folders.get(&id) else {
            break;
        };
        parts.push(item.name.clone());
        current = item.parent;
    }
    parts.reverse();
    parts.join(" / ")
}

/// The thumbnail of the summary above the Project panel's table.
const SUMMARY_THUMBNAIL: egui::Vec2 = egui::vec2(96.0, 54.0);

impl DiscCraftApp {
    /// プロジェクトのタブ。
    pub(crate) fn project_tab(&mut self, ui: &mut Ui) {
        egui::Panel::bottom("project_tools").show(ui, |ui| self.project_tools(ui));

        self.project_summary(ui);
        ui.divider();

        let mut rows = self.project_rows();
        // Encore と同じく、見出しで並べ替える（初めは名前の昇順）。
        let sort = self.table_sort("project_grid");
        crate::theme::sort_rows(&mut rows, sort, project_sort_key);
        let filter = self.project_filter;
        rows.retain(|row| filter.shows(row.selection));
        let rows = self.folder_tree(rows);
        egui::ScrollArea::both()
            .id_salt(crate::view_memory::key("project_table"))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                crate::pickwhip::scroll_near_edges(ui);
                // M6.1002: the arrows go up and down the rows, Home and End to the first and last.
                let items: Vec<Selection> = rows.iter().map(|row| row.selection).collect();
                let listed = self.listed_selection();
                let stepped = self.project_row_by_key(ui.ctx(), &items, listed);
                if let Some(row) = stepped {
                    self.select(row);
                    // What the viewers show of it does not take the keys from the list.
                    self.active_panel = Some(crate::workspace::Panel::Project);
                }
                self.project_table(ui, &rows, stepped);
                // 表の下の何もないところ: 押すと選択を外し、右クリックで 読み込み ▸ / 新規 ▸（Encore と同じ）。
                let rest = ui.available_size().max(egui::vec2(1.0, 1.0));
                let response = ui.allocate_response(rest, egui::Sense::click());
                if response.clicked() {
                    self.select(Selection::None);
                }
                crate::widgets::context_menu(ui, &response, tl!("Project"), |ui| {
                    self.project_background_menu(ui)
                });
            });
    }

    /// 上の概要（選択中の項目のサムネール、名前、種類、デュレーション、場所）。高さは 4 行ぶんで固定し（何を選んでも
    /// 下の表が動かない）、長い名前や場所は省略してマウスを重ねると全体を出す。
    fn project_summary(&mut self, ui: &mut Ui) {
        let row = ui.text_style_height(&egui::TextStyle::Body);
        let small = ui.text_style_height(&egui::TextStyle::Small);
        let gap = ui.spacing().item_spacing.y;
        let height = (row * 3.0 + small + gap * 3.0).max(SUMMARY_THUMBNAIL.y);
        let width = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2(width, height),
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
                ui.set_min_size(egui::vec2(width, height));
                ui.set_max_height(height);
                self.project_summary_contents(ui);
            },
        );
    }

    fn project_summary_contents(&mut self, ui: &mut Ui) {
        let texture = match self.selection {
            // メニューはメニューの絵を縮めて出す。
            Selection::Menu(id) => self.menu_thumbnail(ui.ctx(), id),
            _ => self
                .summary_asset()
                .and_then(|id| self.asset_thumbnail(ui.ctx(), id)),
        };

        {
            let (rect, _) = ui.allocate_exact_size(SUMMARY_THUMBNAIL, egui::Sense::hover());
            let visuals = ui.visuals();
            ui.painter()
                .rect_filled(rect, crate::theme::FRAME_RADIUS, visuals.extreme_bg_color);
            if let Some(texture) = &texture {
                draw_fitted(ui.painter(), rect, texture);
            }
            ui.painter().rect_stroke(
                rect,
                crate::theme::FRAME_RADIUS,
                visuals.widgets.noninteractive.bg_stroke,
                egui::StrokeKind::Inside,
            );

            ui.vertical(|ui| {
                let Some(row) = self.selected_row() else {
                    ui.label(tl!("Nothing selected"));
                    return;
                };
                let _ = ui
                    .add(
                        egui::Label::new(egui::RichText::new(row.name.clone()).strong()).truncate(),
                    )
                    .tip(row.name.clone());

                // 種類と寸法（例: ビデオ, 1280x720）、デュレーションとフレームレート（例: 00:00:06:00 24 fps）。
                let probe = match row.selection {
                    Selection::Asset(id) => self.asset_probe(id),
                    // タイムラインはディスクに書く映像の寸法とフレームレート（素材のものではなく）。
                    Selection::Timeline(_) => {
                        let standard = self.session.project.settings.standard;
                        let (num, den) = crate::timeline_view::frame_rate(standard);
                        ProbeInfo {
                            dimensions: Some(crate::properties::frame_size(standard)),
                            fps: Some(f64::from(num) / f64::from(den.max(1))),
                            ..ProbeInfo::default()
                        }
                    }
                    _ => ProbeInfo::default(),
                };
                let kind_line = match probe.dimensions {
                    Some((width, height)) => format!("{}, {width}x{height}", row.kind),
                    None => row.kind.to_owned(),
                };
                let _ = ui.add(egui::Label::new(kind_line).truncate());

                if let Some(seconds) = row.seconds {
                    let mut line = self.duration_text_at(seconds, row.fps);
                    if let Some(fps) = probe.fps {
                        line.push(' ');
                        line.push_str(&crate::properties::fps_text(fps));
                    }
                    let _ = ui.add(egui::Label::new(line).truncate());
                }
                if let Selection::Asset(id) = row.selection
                    && let Some(asset) = self.session.project.assets.get(&id)
                {
                    let _ = ui
                        .add(
                            egui::Label::new(egui::RichText::new(asset.path.clone()).small())
                                .truncate(),
                        )
                        .tip(asset.path.clone());
                }
            });
        }
    }

    /// 項目の行をフォルダーの木に並べ直す: 各階層でフォルダー（名前順）とその中身、そのあとに項目。畳んだフォルダーの
    /// 中は出さない。
    fn folder_tree(&self, items: Vec<ProjectRow>) -> Vec<ProjectRow> {
        let project = &self.session.project;
        if project.folders.is_empty() {
            return items;
        }
        let mut by_folder: std::collections::HashMap<Option<u64>, Vec<ProjectRow>> =
            std::collections::HashMap::new();
        for row in items {
            let folder = selection_item_id(row.selection).and_then(|id| project.folder_of(id));
            by_folder.entry(folder).or_default().push(row);
        }
        let mut children: std::collections::HashMap<Option<u64>, Vec<(String, u64)>> =
            std::collections::HashMap::new();
        for folder in project.folders.values() {
            let parent = folder
                .parent
                .filter(|parent| project.folders.contains_key(parent));
            children
                .entry(parent)
                .or_default()
                .push((folder.name.to_lowercase(), folder.id));
        }
        for list in children.values_mut() {
            list.sort();
        }
        let mut seen = std::collections::HashSet::new();
        let mut out = self.folder_level(None, 0, &mut by_folder, &children, &mut seen);
        // どのフォルダーにも出なかった項目（輪になったフォルダーの中など）は root に。
        for (_, mut rows) in by_folder.drain() {
            for row in &mut rows {
                row.depth = 0;
            }
            out.extend(rows);
        }
        out
    }

    /// `parent` の階層: 子フォルダー（名前順。畳んでいなければその中身が続く）、そのあとに項目。
    fn folder_level(
        &self,
        parent: Option<u64>,
        depth: usize,
        by_folder: &mut std::collections::HashMap<Option<u64>, Vec<ProjectRow>>,
        children: &std::collections::HashMap<Option<u64>, Vec<(String, u64)>>,
        seen: &mut std::collections::HashSet<u64>,
    ) -> Vec<ProjectRow> {
        let project = &self.session.project;
        let mut out = Vec::new();
        if let Some(kids) = children.get(&parent) {
            for (_, id) in kids {
                // 訪れたフォルダーを覚えて、壊れたファイルの輪でも止まる。
                if !seen.insert(*id) {
                    continue;
                }
                let name = project
                    .folders
                    .get(id)
                    .map(|folder| folder.name.clone())
                    .unwrap_or_default();
                out.push(ProjectRow {
                    selection: Selection::None,
                    node: None,
                    name,
                    kind: tl!("Folder"),
                    icon: RowIcon::Folder,
                    seconds: None,
                    fps: None,
                    transcode: None,
                    transcode_asset: None,
                    dimensions: None,
                    size: None,
                    category: "",
                    description: String::new(),
                    path: String::new(),
                    folder: Some(*id),
                    depth,
                    modified: None,
                });
                if !self.collapsed_folders.contains(id) {
                    let mut inner = self.folder_level(
                        Some(*id),
                        depth.saturating_add(1),
                        by_folder,
                        children,
                        seen,
                    );
                    out.append(&mut inner);
                } else {
                    // 畳んだフォルダーの中身は出さない（root に落とさないよう取り除く）。
                    self.drop_hidden(Some(*id), by_folder, children, seen);
                }
            }
        }
        if let Some(mut rows) = by_folder.remove(&parent) {
            for row in &mut rows {
                row.depth = depth;
            }
            out.extend(rows);
        }
        out
    }

    /// 畳んだフォルダーの中の項目と子フォルダーを（出さずに）片づける。
    fn drop_hidden(
        &self,
        parent: Option<u64>,
        by_folder: &mut std::collections::HashMap<Option<u64>, Vec<ProjectRow>>,
        children: &std::collections::HashMap<Option<u64>, Vec<(String, u64)>>,
        seen: &mut std::collections::HashSet<u64>,
    ) {
        let _ = by_folder.remove(&parent);
        if let Some(kids) = children.get(&parent) {
            for (_, id) in kids {
                if seen.insert(*id) {
                    self.drop_hidden(Some(*id), by_folder, children, seen);
                }
            }
        }
    }

    /// 表の本体。`stepped` はキーで選んだばかりの行（見えるところまでスクロールする）。
    fn project_table(&mut self, ui: &mut Ui, rows: &[ProjectRow], stepped: Option<Selection>) {
        let selected = rows.iter().position(|row| {
            row.selection != Selection::None && row.selection == self.listed_selection()
        });
        let fill = crate::theme::TableFill::new(ui, "project_grid");
        let mut sort = self.table_sort("project_grid");
        let columns: Vec<ProjectColumn> = ProjectColumn::SHOWN
            .into_iter()
            .filter(|column| self.project_column_shown(*column))
            .collect();
        // 見出しの右端をドラッグして決めた列の幅（ない列は Encore の初めの幅。M6.469）。
        let widths: Vec<Option<f32>> = columns
            .iter()
            .map(|column| {
                Some(
                    self.column_width("project_grid", column.index())
                        .unwrap_or_else(|| column.encore_width()),
                )
            })
            .collect();
        let mut edges = Vec::new();
        let table = crate::theme::table_selecting("project_grid", selected)
            .num_columns(columns.len().saturating_add(1))
            .min_col_width(32.0)
            .show(ui, |ui| {
                for (column, width) in columns.iter().zip(&widths) {
                    let (response, edge) = crate::theme::resizable_header(
                        ui,
                        &mut sort,
                        column.index(),
                        column.label(),
                        *width,
                    );
                    if let Some(edge) = edge {
                        edges.push((column.index(), edge));
                    }
                    // Encore の見出しの右クリック: 表示しない / 列の表示 / 非表示 ▸。
                    crate::widgets::context_menu(ui, &response, tl!("Project"), |ui| {
                        self.column_menu(ui, *column)
                    });
                }
                fill.cell(ui);
                ui.end_row();

                for (index, row) in rows.iter().enumerate() {
                    if let Some(folder) = row.folder {
                        self.folder_row(ui, &fill, (&columns, &widths), row, folder, index);
                        continue;
                    }
                    // 行のどこを押しても選べる（名前の文字だけでなく、種類やデュレーションの列も）。
                    // Encore と同じく、名前の前に種類の小さな絵。フォルダーの中は字下げ。
                    let first =
                        crate::theme::fixed_cell(ui, widths.first().copied().flatten(), |ui| {
                            ui.horizontal(|ui| {
                                ui.add_space(indent(row.depth) + NAME_LEAD);
                                row_glyph(ui, row.icon);
                                let _ = crate::theme::elided_label(ui, &row.name);
                            });
                        })
                        .1;
                    let mut last = first;
                    for (column, width) in columns.iter().zip(&widths).skip(1) {
                        last = self.project_cell(ui, row, *column, *width);
                    }
                    let id = egui::Id::unique("project_row").with(index);
                    let response =
                        crate::theme::table_row_draggable(ui, id, first, fill.row_end(first, last));
                    if stepped == Some(row.selection) {
                        // Down the list only: the row reaches over the table's whole width.
                        let at = ui.clip_rect().left();
                        let left = egui::Rect::from_x_y_ranges(at..=at, response.rect.y_range());
                        ui.scroll_to_rect(left, None);
                    }
                    // 行はフォルダーへドラッグできる（Encore と同じ）。
                    if let Some(item) = selection_item_id(row.selection) {
                        response.dnd_set_drag_payload(DragRow(item));
                    }
                    // 右クリックでもその行を選ぶ（Encore と同じ）。
                    if response.clicked() || response.secondary_clicked() {
                        self.select(row.selection);
                    }
                    crate::widgets::context_menu(ui, &response, tl!("Project"), |ui| {
                        self.object_menu_items(ui, row.selection)
                    });
                    if let Some(node) = row.node {
                        let _ = self.pick_whip_target(ui, &response, node);
                    }
                    if let Selection::Asset(asset) = row.selection {
                        let _ = self.asset_whip_target(ui, &response, asset);
                    }
                    ui.end_row();
                }
            });
        fill.store(ui, table.response.rect);
        let _ = self.table_sorts.insert("project_grid", sort);
        for (column, edge) in edges {
            self.set_column_width("project_grid", column, edge);
        }
        self.save_column_widths_when_idle(ui.ctx());
    }

    /// 表 `table` の `count` 列の、幅を変えられる列。
    pub(crate) fn table_columns(&self, table: &str, count: usize) -> crate::theme::Columns {
        crate::theme::Columns::new(
            (0..count)
                .map(|column| self.column_width(table, column))
                .collect(),
        )
    }

    /// 表を描いたあとで、見出しの右端の操作を当てて保存する。
    pub(crate) fn finish_columns(&mut self, ui: &Ui, table: &str, columns: crate::theme::Columns) {
        for (column, edge) in columns.edges {
            self.set_column_width(table, column, edge);
        }
        self.save_column_widths_when_idle(ui.ctx());
    }

    /// 表 `table` の列 `column` の決めた幅（なければ中身に合わせる）。
    pub(crate) fn column_width(&self, table: &str, column: usize) -> Option<f32> {
        self.column_widths
            .get(&format!("{table}:{column}"))
            .copied()
    }

    /// 見出しの右端の操作を当てる。
    pub(crate) fn set_column_width(
        &mut self,
        table: &str,
        column: usize,
        edge: crate::theme::ColumnEdge,
    ) {
        let key = format!("{table}:{column}");
        match edge {
            crate::theme::ColumnEdge::Width(width) => {
                let _ = self.column_widths.insert(key, width);
            }
            crate::theme::ColumnEdge::Fit => {
                let _ = self.column_widths.remove(&key);
            }
        }
        self.column_widths_dirty = true;
    }

    /// 列の幅が変わっていれば設定に保存する（ドラッグを離してから 1 回）。
    pub(crate) fn save_column_widths_when_idle(&mut self, ctx: &egui::Context) {
        if !self.column_widths_dirty || ctx.input(|input| input.pointer.any_down()) {
            return;
        }
        self.column_widths_dirty = false;
        if let Err(error) = crate::workspace::save_column_widths(&self.column_widths) {
            self.status = error;
        }
    }

    /// フォルダーの行: ▸ / ▾ で畳む、名前（入力中なら欄）、右クリックで 新規 ▸ / 新規フォルダー / 名前の変更… / 消去。
    fn folder_row(
        &mut self,
        ui: &mut Ui,
        fill: &crate::theme::TableFill,
        (columns, widths): (&[ProjectColumn], &[Option<f32>]),
        row: &ProjectRow,
        folder: u64,
        index: usize,
    ) {
        let collapsed = self.collapsed_folders.contains(&folder);
        let mut toggle = false;
        let mut committed_name: Option<String> = None;
        let mut cancel_rename = false;
        let first = crate::theme::fixed_cell(ui, widths.first().copied().flatten(), |ui| {
            ui.horizontal(|ui| {
                ui.add_space(indent(row.depth));
                // The folder's triangle stands in the room an item keeps before its mark (NAME_LEAD).
                let arrow = if collapsed { "▸" } else { "▾" };
                if ui
                    .add(egui::Label::new(arrow).sense(egui::Sense::click()))
                    .clicked()
                {
                    toggle = true;
                }
                row_glyph(ui, RowIcon::Folder);
                match self.renaming_folder.as_mut() {
                    Some((renaming, text)) if *renaming == folder => {
                        // The field takes the keyboard while nothing has it; Enter or a click elsewhere names the
                        // folder, Escape leaves the name as it was.
                        let response = crate::widgets::Text::singleline(text)
                            .label(tl!("Name:"))
                            .desired_width(160.0)
                            .id_source(("folder_rename", folder))
                            .focus_when_none()
                            .show(ui);
                        // M6.1002: an Escape before anything was typed too (the field reports only an edit it gave up).
                        let escaped = response.escaped()
                            || (response.has_focus() && crate::framework::escape_arrived(ui.ctx()));
                        if response.lost_focus() || escaped {
                            if escaped {
                                cancel_rename = true;
                            } else {
                                committed_name = Some(text.clone());
                            }
                        }
                    }
                    _ => {
                        ui.label(&row.name);
                    }
                }
            });
        })
        .1;
        let mut last = first;
        for width in widths.iter().take(columns.len()).skip(1) {
            last = crate::theme::fixed_cell(ui, *width, |ui| ui.label("")).1;
        }
        if let Some(name) = committed_name {
            self.renaming_folder = None;
            if !name.trim().is_empty() && name.trim() != row.name {
                let _ = self.run_command(
                    "project.renameFolder",
                    json!({ "folder": folder, "name": name.trim() }),
                );
            }
        }
        if cancel_rename {
            self.renaming_folder = None;
        }
        let id = egui::Id::unique("project_folder_row").with(index);
        let response = crate::theme::table_row_draggable(ui, id, first, fill.row_end(first, last));
        // フォルダー自身もドラッグでほかのフォルダーへ入れられる。
        response.dnd_set_drag_payload(DragRow(folder));
        // 行をこのフォルダーに落とす。
        if response
            .dnd_hover_payload::<DragRow>()
            .is_some_and(|payload| payload.0 != folder)
        {
            let _ = ui.painter().rect_stroke(
                response.rect,
                0.0,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Inside,
            );
        }
        if let Some(payload) = crate::pickwhip::released::<DragRow>(&response)
            && payload.0 != folder
        {
            let _ = self.run_command(
                "project.moveToFolder",
                json!({ "id": payload.0, "folder": folder }),
            );
        }
        if response.double_clicked() {
            self.renaming_folder = Some((folder, row.name.clone()));
        } else if response.clicked() {
            toggle = true;
        }
        if toggle {
            if collapsed {
                self.collapsed_folders.retain(|id| *id != folder);
            } else {
                self.collapsed_folders.push(folder);
            }
        }
        crate::widgets::context_menu(ui, &response, tl!("Project"), |ui| {
            // ここで作った項目はこのフォルダーに入る。
            self.new_item_folder = Some(folder);
            let timeline = match self.selection {
                Selection::Timeline(id) => Some(id),
                _ => None,
            };
            crate::widgets::submenu(ui, tl!("New"), |ui| self.new_items(ui, None, timeline));
            self.new_item_folder = None;
            ui.divider();
            if ui.menu_item(tl!("Rename…")).clicked() {
                self.renaming_folder = Some((folder, row.name.clone()));
            }
            if ui.menu_item(tl!("Clear")).clicked() {
                let _ = self.run_command("project.removeFolder", json!({ "folder": folder }));
            }
        });
        ui.end_row();
    }

    /// 名前以外の 1 セル。描いた範囲を返す（行の右端を知るため）。
    fn project_cell(
        &mut self,
        ui: &mut Ui,
        row: &ProjectRow,
        column: ProjectColumn,
        width: Option<f32>,
    ) -> egui::Rect {
        let transcode = row.transcode;
        let text = match column {
            ProjectColumn::Name => row.name.clone(),
            ProjectColumn::Type => row.kind.to_owned(),
            ProjectColumn::Duration => row
                .seconds
                .map(|seconds| self.duration_text_at(seconds, row.fps))
                .unwrap_or_default(),
            ProjectColumn::Dimensions => row
                .dimensions
                .map(|(width, height)| format!("{width}x{height}"))
                .unwrap_or_default(),
            ProjectColumn::DvdStatus => transcode
                .map(|(dvd, _)| dvd.status_label().to_owned())
                .unwrap_or_default(),
            ProjectColumn::DvdSettings => transcode
                .map(|(dvd, _)| dvd.setting_text(row.transcode_asset.as_ref(), false))
                .unwrap_or_default(),
            ProjectColumn::BlurayStatus => transcode
                .map(|(_, bluray)| bluray.status_label().to_owned())
                .unwrap_or_default(),
            ProjectColumn::BluraySettings => transcode
                .map(|(_, bluray)| bluray.setting_text(row.transcode_asset.as_ref(), true))
                .unwrap_or_default(),
            ProjectColumn::Size => row
                .size
                .map(crate::build_panel::format_bytes)
                .unwrap_or_default(),
            ProjectColumn::Bitrate => row_bitrate(row).map(bitrate_text).unwrap_or_default(),
            ProjectColumn::Category => row.category.to_owned(),
            ProjectColumn::Description => row.description.clone(),
            ProjectColumn::Modified => row.modified.map(modified_text).unwrap_or_default(),
            ProjectColumn::Path => row.path.clone(),
        };
        crate::theme::fixed_cell(ui, width, |ui| crate::theme::elided_label(ui, &text)).1
    }

    /// その列を出しているか（名前は常に）。
    pub(crate) fn project_column_shown(&self, column: ProjectColumn) -> bool {
        column == ProjectColumn::Name || !self.hidden_project_columns.contains(&column.index())
    }

    /// 列を出す / 隠す。
    fn set_project_column_shown(&mut self, column: ProjectColumn, shown: bool) {
        if column == ProjectColumn::Name {
            return;
        }
        let index = column.index();
        if shown {
            self.hidden_project_columns
                .retain(|hidden| *hidden != index);
        } else if !self.hidden_project_columns.contains(&index) {
            self.hidden_project_columns.push(index);
        }
    }

    /// 見出しの右クリック: 表示しない / 列の表示 / 非表示 ▸（Encore と同じ）。
    fn column_menu(&mut self, ui: &mut Ui, column: ProjectColumn) {
        if ui
            .menu_item_enabled(column != ProjectColumn::Name, tl!("Hide"))
            .clicked()
        {
            self.set_project_column_shown(column, false);
        }
        crate::widgets::submenu(ui, tl!("Show / Hide Columns"), |ui| {
            for candidate in ProjectColumn::SHOWN {
                let mut shown = self.project_column_shown(candidate);
                if ui
                    .add_enabled_ui(candidate != ProjectColumn::Name, |ui| {
                        ui.check(&mut shown, candidate.label())
                    })
                    .inner
                    .changed()
                {
                    self.set_project_column_shown(candidate, shown);
                }
            }
        });
    }

    /// 表の並べ替え（まだ押していなければ名前の昇順）。
    fn table_sort(&self, table: &'static str) -> crate::theme::TableSort {
        self.table_sorts.get(table).copied().unwrap_or_default()
    }

    /// What `asset.transcodeStatus` is asked with now; notes the build target it is for and that it is asked.
    pub(crate) fn transcode_params(&mut self) -> Value {
        self.transcode_dirty = false;
        let path = self.build_path.trim().to_owned();
        let output = match self.build_output {
            OutputKind::Folder => "folder",
            OutputKind::Iso => "iso",
            OutputKind::Ddp => "ddp",
        };
        self.transcode_for = Some((path.clone(), self.build_output));
        // The cache is where the build puts it: in the folder the build writes (inside the Location).
        let path = crate::build_panel::build_target(
            self.build_output,
            std::path::Path::new(&path),
            &self.session.project.settings.name,
        )
        .map_or(path, |target| target.to_string_lossy().into_owned());
        json!({ "output": output, "path": path })
    }

    /// Takes the answer of `asset.transcodeStatus`.
    pub(crate) fn apply_transcode(&mut self, value: &Value) {
        let assets = value.get("assets").and_then(Value::as_array);
        self.dvd_reasons = assets
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let asset = entry.get("asset").and_then(Value::as_u64)?;
                let reason = entry.get("dvdReason").filter(|reason| !reason.is_null())?;
                Some((asset, reason.clone()))
            })
            .collect();
        self.transcode_fits = value
            .get("assets")
            .and_then(Value::as_array)
            .map(|assets| {
                assets
                    .iter()
                    .filter_map(|entry| {
                        let flag =
                            |key: &str| entry.get(key).and_then(Value::as_bool) == Some(true);
                        let asset = entry.get("asset").and_then(Value::as_u64)?;
                        Some((asset, (flag("fitsDvd"), flag("fitsBluray"))))
                    })
                    .filter(|(_, (dvd, bluray))| *dvd || *bluray)
                    .collect()
            })
            .unwrap_or_default();
        self.transcode = value
            .get("assets")
            .and_then(Value::as_array)
            .map(|assets| {
                assets
                    .iter()
                    .filter_map(|entry| {
                        let asset = entry.get("asset").and_then(Value::as_u64)?;
                        let state = entry
                            .get("status")
                            .and_then(Value::as_str)
                            .and_then(TranscodeState::parse)?;
                        Some((asset, state))
                    })
                    .collect()
            })
            .unwrap_or_default();
    }

    /// アセットのトランスコードステータス。
    pub(crate) fn transcode_state(&self, id: AssetId) -> Option<TranscodeState> {
        self.transcode.get(&id.0).copied()
    }

    /// The (DVD, Blu-ray) statuses of an asset: the disc's own kind's as the build tells it; for a video the other
    /// kind's by whether it would fit that disc as it is (and has no preset of its own for it, M6.315 / M6.324), as
    /// the engine tells (its cache there is not looked at); for other media the same as the disc's.
    pub(crate) fn transcode_columns(
        &self,
        id: AssetId,
    ) -> Option<(TranscodeState, TranscodeState)> {
        let state = self.transcode_state(id)?;
        let kind = self.session.project.settings.kind;
        let asset = self.session.project.assets.get(&id);
        if !asset.is_some_and(|asset| asset.kind == AssetKind::Video) {
            return Some(state.by_kind(kind));
        }
        let (fits_dvd, fits_bluray) = self.video_fits(id);
        let dvd_preset = asset.is_some_and(|asset| asset.transcode_kbps.is_some());
        let bluray_preset = asset.is_some_and(|asset| asset.bluray_transcode.is_some());
        let other = |fits: bool, preset: bool| {
            if fits && !preset {
                TranscodeState::Unneeded
            } else {
                TranscodeState::Untranscoded
            }
        };
        Some(match kind {
            DiscKind::Dvd => (state, other(fits_bluray, bluray_preset)),
            DiscKind::BluRay => (other(fits_dvd, dvd_preset), state),
        })
    }

    /// Whether video asset `id` would fit a DVD and a Blu-ray as it is (`asset.transcodeStatus`'s "fitsDvd" and
    /// "fitsBluray").
    pub(crate) fn video_fits(&self, id: AssetId) -> (bool, bool) {
        self.transcode_fits
            .get(&id.0)
            .copied()
            .unwrap_or((false, false))
    }

    /// いちばん下のボタン（読み込み、新規作成）。
    fn project_tools(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            // Encore の左下の絞り込み: 出す項目の種類を選ぶ（何か外していると印を付ける）。
            let filter_label = if self.project_filter.shows_all() {
                "▽".to_owned()
            } else {
                "▼".to_owned()
            };
            // M9.91: a Craft menu of the kinds, each a row with a check mark that turns it on or off.
            let mut filter = self.project_filter;
            let _ = crate::widgets::menu_button(ui, filter_label, |ui| {
                for (shown, label) in [
                    (&mut filter.assets, tl!("Assets")),
                    (&mut filter.menus, tl!("Menus")),
                    (&mut filter.timelines, tl!("Timelines")),
                    (&mut filter.slideshows, tl!("Slideshows")),
                    (&mut filter.playlists, tl!("Playlists")),
                    (&mut filter.chapter_playlists, tl!("Chapter Playlists")),
                ] {
                    if ui.menu_check(*shown, label).clicked() {
                        *shown = !*shown;
                    }
                }
            })
            .tip(tl!("Toggle the kinds of items shown"));
            self.project_filter = filter;
            if ui.push_button(tl!("Import…")).clicked() {
                self.import_assets();
            }
            let selection = self.selection;
            let delete = ui
                .add_enabled(selection != Selection::None, crate::widgets::button(tl!("Delete")))
                .tip(tl!(
                    "Delete the selected item. Links to it become not set. An asset that is in use cannot be deleted."
                ));
            if delete.clicked() {
                self.remove_object(selection);
            }
            let asset = match self.selection {
                Selection::Asset(id) => Some(id),
                _ => None,
            };
            let _ = crate::widgets::menu_button(ui, tl!("New"), |ui| self.new_items(ui, asset, None));
        });
    }

    /// 表の行（アセット、タイムライン、メニュー、再生リスト、スライドショーの順）。
    fn project_rows(&mut self) -> Vec<ProjectRow> {
        let mut rows = Vec::new();
        self.asset_rows(&mut rows);
        self.timeline_rows(&mut rows);

        let project = &self.session.project;
        let (frame_w, frame_h) = disccraft_project::frame_size(&project.settings);
        let frame = (u32::from(frame_w), u32::from(frame_h));
        // Encore と同じく、ページのあるメニューは 1 行（後のページは出さない）。
        for (id, menu) in project
            .menus
            .iter()
            .filter(|(id, _)| !project.is_menu_page(**id))
        {
            rows.push(ProjectRow {
                selection: Selection::Menu(*id),
                node: Some(NodeId::Menu(*id)),
                name: menu.name.clone(),
                kind: tl!("Menu"),
                icon: RowIcon::Menu,
                seconds: None,
                fps: None,
                transcode: None,
                transcode_asset: None,
                dimensions: Some(frame),
                size: None,
                category: "",
                description: first_line(&menu.description),
                path: String::new(),
                folder: None,
                depth: 0,
                modified: None,
            });
        }
        for (id, playlist) in &project.playlists {
            rows.push(ProjectRow {
                selection: Selection::Playlist(*id),
                node: Some(NodeId::Playlist(*id)),
                name: playlist.name.clone(),
                kind: tl!("Playlist"),
                icon: RowIcon::Playlist,
                seconds: None,
                fps: None,
                transcode: None,
                transcode_asset: None,
                dimensions: None,
                size: None,
                category: "",
                description: String::new(),
                path: String::new(),
                folder: None,
                depth: 0,
                modified: None,
            });
        }
        let chapter_playlists: Vec<(u64, String, String)> = project
            .chapter_playlists
            .values()
            .map(|list| (list.id, list.name.clone(), first_line(&list.description)))
            .collect();
        for (id, name, description) in chapter_playlists {
            let seconds = self.chapter_playlist_seconds(id);
            rows.push(ProjectRow {
                selection: Selection::ChapterPlaylist(id),
                node: Some(NodeId::ChapterPlaylist(id)),
                name,
                kind: tl!("Chapter Playlist"),
                icon: RowIcon::ChapterPlaylist,
                seconds,
                fps: None,
                transcode: None,
                transcode_asset: None,
                dimensions: None,
                size: None,
                category: "",
                description,
                path: String::new(),
                folder: None,
                depth: 0,
                modified: None,
            });
        }
        let shows: Vec<u64> = self.session.project.slideshows.keys().copied().collect();
        let lengths: Vec<i64> = shows.iter().map(|id| self.slideshow_ticks(*id)).collect();
        let project = &self.session.project;
        for ((id, slideshow), ticks) in project.slideshows.iter().zip(lengths) {
            rows.push(ProjectRow {
                selection: Selection::Slideshow(*id),
                node: Some(NodeId::Slideshow(*id)),
                name: slideshow.name.clone(),
                kind: tl!("Slideshow"),
                icon: RowIcon::Slideshow,
                seconds: Some(ticks_to_seconds(ticks)),
                fps: None,
                transcode: None,
                transcode_asset: None,
                dimensions: Some(frame),
                size: None,
                category: "",
                description: String::new(),
                path: String::new(),
                folder: None,
                depth: 0,
                modified: None,
            });
        }
        rows
    }

    fn asset_rows(&mut self, rows: &mut Vec<ProjectRow>) {
        let assets: Vec<(AssetId, String, AssetKind, bool, String, String)> = self
            .session
            .project
            .assets
            .iter()
            // A menu's own file (a PSD imported as a menu or saved from an image editor) is part of its menu, as
            // in Encore (M6.399).
            .filter(|(_, asset)| !asset.menu_file)
            .map(|(id, asset)| {
                (
                    *id,
                    asset.name.clone(),
                    asset.kind,
                    asset.offline,
                    first_line(&asset.description),
                    asset.path.clone(),
                )
            })
            .collect();

        for (id, name, kind, offline, description, path) in assets {
            // Encore と同じく、ファイル名は拡張子まで（名前を変えた素材は名前に拡張子を足す）。
            let mut name = name_with_extension(&name, &path);
            if offline {
                name.push_str(tl!(" [offline]"));
            }
            let probe = self.asset_probe(id);
            rows.push(ProjectRow {
                selection: Selection::Asset(id),
                node: None,
                name,
                kind: asset_kind_label(kind),
                icon: RowIcon::of_asset(kind),
                seconds: probe.seconds,
                fps: probe.fps,
                transcode: self.transcode_columns(id),
                transcode_asset: self.session.project.assets.get(&id).cloned(),
                dimensions: probe.dimensions,
                size: probe.size,
                category: crate::properties::media_category(kind, probe.audio),
                description,
                path,
                folder: None,
                depth: 0,
                modified: probe.modified,
            });
        }
    }

    fn timeline_rows(&mut self, rows: &mut Vec<ProjectRow>) {
        let timelines: Vec<(TimelineId, String, AssetId, String)> = self
            .session
            .project
            .timelines
            .iter()
            .map(|(id, timeline)| {
                (
                    *id,
                    timeline.name.clone(),
                    timeline.video,
                    first_line(&timeline.description),
                )
            })
            .collect();
        let (frame_w, frame_h) = disccraft_project::frame_size(&self.session.project.settings);
        let frame = (u32::from(frame_w), u32::from(frame_h));

        for (id, name, video, description) in timelines {
            rows.push(ProjectRow {
                selection: Selection::Timeline(id),
                node: Some(NodeId::Timeline(id)),
                name,
                kind: tl!("Timeline"),
                icon: RowIcon::Timeline,
                // The whole timeline: its clips added up.
                seconds: Some(self.timeline_seconds(id)).filter(|seconds| *seconds > 0.0),
                fps: self.asset_probe(video).fps,
                transcode: self.transcode_columns(video),
                transcode_asset: None,
                dimensions: Some(frame),
                size: None,
                category: "",
                description,
                path: String::new(),
                folder: None,
                depth: 0,
                modified: None,
            });
        }
    }

    /// 表の行としての選択: メニューの後のページを開いているときは、そのメニュー（最初のページ）の行。
    fn listed_selection(&self) -> Selection {
        match self.selection {
            Selection::Menu(menu) => Selection::Menu(self.session.project.menu_root(menu)),
            other => other,
        }
    }

    /// 選択中の項目の行。
    fn selected_row(&mut self) -> Option<ProjectRow> {
        let selection = self.listed_selection();
        if selection == Selection::None {
            return None;
        }
        self.project_rows()
            .into_iter()
            .find(|row| row.selection == selection)
    }

    /// アセットの長さ（秒）。
    pub(crate) fn asset_seconds(&mut self, id: AssetId) -> Option<f64> {
        self.asset_probe(id).seconds
    }

    /// The lengths of a slideshow's slides as the disc plays them: their own, or, with "Fit Slideshow to Audio
    /// Duration" and the sound's length known, equal ones that end with the sound.
    pub(crate) fn slide_ticks(&mut self, show: u64) -> Vec<i64> {
        let Some(found) = self.session.project.slideshow(show) else {
            return Vec::new();
        };
        let clips = if found.fit_to_audio {
            found.audio_list()
        } else {
            Vec::new()
        };
        let sound: Option<f64> = clips.into_iter().map(|clip| self.asset_seconds(clip)).sum();
        let Some(found) = self.session.project.slideshow(show) else {
            return Vec::new();
        };
        let lengths = found.lengths_shown(sound);
        lengths.iter().map(|length| length.0.max(0)).collect()
    }

    /// The length of a slideshow as the disc plays it ([`Self::slide_ticks`]).
    pub(crate) fn slideshow_ticks(&mut self, show: u64) -> i64 {
        self.slide_ticks(show)
            .into_iter()
            .fold(0_i64, i64::saturating_add)
    }

    /// 概要のサムネールに使うアセット（映像か画像のアセット、またはタイムラインの本編）。
    fn summary_asset(&self) -> Option<AssetId> {
        match self.selection {
            Selection::Asset(id) => self
                .session
                .project
                .assets
                .get(&id)
                .filter(|asset| matches!(asset.kind, AssetKind::Video | AssetKind::Image))
                .map(|_| id),
            Selection::Timeline(id) => self
                .session
                .project
                .timeline(id)
                .map(|timeline| timeline.video),
            // スライドショーは 1 枚目のスライド。
            Selection::Slideshow(id) => self
                .session
                .project
                .slideshow(id)
                .and_then(|show| show.slides.first())
                .map(|slide| slide.asset),
            // チャプター再生リストはマスタータイムラインの本編。
            Selection::ChapterPlaylist(id) => self
                .session
                .project
                .chapter_playlist(id)
                .and_then(|list| self.session.project.timeline(list.timeline))
                .map(|timeline| timeline.video),
            _ => None,
        }
    }

    /// メニューの絵のサムネール（メニューが変わったときだけ描き直す）。描けないメニューは `None`。
    /// プロジェクトパネルとフローチャートのノードに出す。表示の縦横比（DVD の 720x480 は 4:3）の小さな絵に縮めて覚える
    /// （メニューの多いプロジェクトでも、メニューの大きさの絵を何枚も持たない。M6.408）。
    pub(crate) fn menu_thumbnail(
        &mut self,
        ctx: &egui::Context,
        id: MenuId,
    ) -> Option<egui::TextureHandle> {
        if let Some(kept) = self.kept_menu_thumbnail(id) {
            return kept;
        }
        let menu = self.session.project.menu(id)?.clone();
        let hash = self.picture_hash(&menu);
        // A pop-up's checkerboard with cells of 8 thumbnail pixels: the editor's 16-pixel ones became a flat grey that
        // looked like a white background once made small.
        let (_, frame_height) = disccraft_project::frame_size(&self.session.project.settings);
        let cell = usize::from(frame_height) * 8 / MENU_THUMBNAIL_HEIGHT;
        // A picture of the menu while one of its videos is still opening would lack it (a motion menu's background
        // came out black and stayed so): drawn again once the files are open, not kept until then.
        let pending_before = std::mem::replace(&mut self.media_pending, false);
        let misses = disccraft_photo::misses();
        let rendered = self.render_menu_picture_checked(&menu, cell);
        let pending = self.media_pending;
        self.media_pending = pending || pending_before;
        if pending {
            ctx.request_repaint();
            return None;
        }
        // M6.694: a PSD of the menu still being read on a thread of its own: not kept, drawn when it is read (the
        // window looks again while it is being read).
        if disccraft_photo::misses() != misses {
            return None;
        }
        let texture = rendered.ok().and_then(|rendered| {
            let frame = (rendered.width, rendered.height);
            let to = menu_thumbnail_size(crate::menu_editor::menu_aspect(&menu, frame));
            let small = shrink_rgb(
                &rendered.rgb,
                (usize::from(frame.0), usize::from(frame.1)),
                to,
            )?;
            Some(ctx.load_texture(
                format!("menu_thumbnail_{}", id.0),
                egui::ColorImage::from_rgb([to.0, to.1], &small),
                egui::TextureOptions::LINEAR,
            ))
        });
        let _ = self.menu_thumbnails.insert(id.0, (hash, texture.clone()));
        texture
    }

    /// The menu's thumbnail when it is drawn already and the menu has not changed since (`Some(None)`: it cannot be
    /// drawn); `None` when [`Self::menu_thumbnail`] is to draw it.
    pub(crate) fn kept_menu_thumbnail(&self, id: MenuId) -> Option<Option<egui::TextureHandle>> {
        let menu = self.session.project.menu(id)?;
        let hash = self.picture_hash(menu);
        self.menu_thumbnails
            .get(&id.0)
            .filter(|(kept, _)| *kept == hash)
            .map(|(_, texture)| texture.clone())
    }

    /// アセットのサムネール（`asset.thumbnail` の結果をテクスチャにして覚えておく）。
    pub(crate) fn asset_thumbnail(
        &mut self,
        ctx: &egui::Context,
        id: AssetId,
    ) -> Option<egui::TextureHandle> {
        if let Some(cached) = self.thumbnails.get(&id.0) {
            return cached.clone();
        }

        // Not waited for: a long file is opened on a thread of its own, and asked about again once it is open.
        let value = self.run_query_quiet(
            "asset.thumbnail",
            serde_json::json!({ "asset": id.0, "wait": false }),
        );
        if is_pending(value.as_ref()) {
            self.media_pending = true;
            return None;
        }
        let texture = value
            .as_ref()
            .and_then(|value| decode_thumbnail(ctx, id.0, value));
        let _ = self.thumbnails.insert(id.0, texture.clone());
        texture
    }

    /// アセットの `asset.probe` の結果（長さ、寸法、フレームレート）。アセットごとに覚えておく。
    pub(crate) fn asset_probe(&mut self, id: AssetId) -> ProbeInfo {
        if let Some(probe) = self.durations.get(&id.0) {
            return *probe;
        }
        // M6.579: an empty timeline's video (no asset) has nothing to probe.
        if !self.session.project.assets.contains_key(&id) {
            return ProbeInfo::default();
        }

        let value = self.run_query(
            "asset.probe",
            serde_json::json!({ "asset": id.0, "wait": false }),
        );
        let pending = is_pending(value.as_ref());
        let metadata = self
            .session
            .project
            .assets
            .get(&id)
            .and_then(|asset| std::fs::metadata(&asset.path).ok());
        let size = metadata.as_ref().map(std::fs::Metadata::len);
        let modified = metadata
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok());
        let get_u32 = |value: &serde_json::Value, key: &str| {
            value
                .get(key)
                .and_then(serde_json::Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
        };
        let probe = match &value {
            Some(value) => ProbeInfo {
                seconds: value
                    .get("seconds")
                    .and_then(serde_json::Value::as_f64)
                    .filter(|seconds| seconds.is_finite() && *seconds > 0.0),
                dimensions: get_u32(value, "width").zip(get_u32(value, "height")),
                fps: value
                    .get("fps")
                    .and_then(serde_json::Value::as_f64)
                    .filter(|fps| fps.is_finite() && *fps > 0.0),
                size,
                modified,
                audio: value
                    .get("audio")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                streams: get_u32(value, "audioStreams"),
                field: value
                    .get("fieldType")
                    .and_then(serde_json::Value::as_str)
                    .and_then(FieldScan::parse),
            },
            None => ProbeInfo {
                size,
                modified,
                ..ProbeInfo::default()
            },
        };
        if pending {
            // Still being opened: shown without its length for now, and asked again.
            self.media_pending = true;
            return ProbeInfo {
                size,
                modified,
                ..ProbeInfo::default()
            };
        }
        let _ = self.durations.insert(id.0, probe);
        probe
    }

    /// 秒をタイムコード（プロジェクトのテレビ方式のフレームレート）で表す。
    pub(crate) fn duration_text(&self, seconds: f64) -> String {
        let (num, den) = frame_rate(self.session.project.settings.standard);
        timecode(seconds, num, den)
    }

    /// デュレーションを素材のフレームレートのタイムコードで（Encore と同じく、24 fps の素材は "00:00:06:00"、
    /// 29.97 の素材はドロップフレームの "00;00;06;00"）。フレームレートが分からなければディスクのもの。
    pub(crate) fn duration_text_at(&self, seconds: f64, fps: Option<f64>) -> String {
        match fps.filter(|fps| fps.is_finite() && *fps > 0.0) {
            Some(fps) => {
                let rate = disccraft_project::FrameRate::from_f64(fps).sane();
                // The nearest frame; `as` saturates.
                let frame = (seconds * rate.as_f64()).round() as i64;
                disccraft_project::format_frames(frame, rate)
            }
            None => self.duration_text(seconds),
        }
    }

    /// メニューのタブ: メニューの表と、選んだメニューのボタンの表。
    pub(crate) fn menus_tab(&mut self, ui: &mut Ui) {
        let project = &self.session.project;
        // One row a menu, as in Encore (M6.579: the rows of its later pages, M6.276, read as menus of their own); a
        // page is reached with the viewer's page buttons and the Layers panel's page groups, and its menu's row stays
        // selected while it is shown.
        let listed: Vec<MenuId> = project
            .menus
            .keys()
            .filter(|id| !project.is_menu_page(**id))
            .copied()
            .collect();
        let menus: Vec<MenuRow> = listed
            .iter()
            .filter_map(|id| project.menu(*id).map(|menu| (id, menu)))
            .map(|(id, menu)| MenuRow {
                id: *id,
                name: menu.name.clone(),
                end_action: link_label(project, &menu.end_action),
                override_link: menu.override_link.as_ref().map_or_else(
                    || tl!("Not set").to_owned(),
                    |link| link_label(project, link),
                ),
                description: first_line(&menu.description),
                aspect: if menu.widescreen { "16:9" } else { "4:3" },
            })
            .collect();

        let mut menus = menus;
        let sort = self.table_sort("menus_grid");
        crate::theme::sort_rows(&mut menus, sort, |row, column| match column {
            0 => crate::theme::SortKey::Text(row.name.clone()),
            1 => crate::theme::SortKey::Text(row.end_action.clone()),
            2 => crate::theme::SortKey::Text(row.override_link.clone()),
            3 => crate::theme::SortKey::Text(row.aspect.to_owned()),
            _ => crate::theme::SortKey::Text(row.description.clone()),
        });
        let selected = menus.iter().position(|row| match self.selection {
            Selection::Menu(menu) => self.session.project.menu_root(menu) == row.id,
            _ => false,
        });
        // Encore と同じく、上にメニューの表、下に選んだメニューのボタンの表（境目はドラッグで動かせる）。
        let half = ui.available_height() * 0.5;
        let _ = egui::Panel::top("menus_split")
            .resizable(true)
            .default_size(half)
            .min_size(60.0)
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                egui::ScrollArea::both()
                    .id_salt(crate::view_memory::key("menus_table"))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        crate::pickwhip::scroll_near_edges(ui);
                        self.menus_table(ui, &menus, selected)
                    });
            });
        let _ = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                egui::ScrollArea::both()
                    .id_salt("menu_buttons_table")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        crate::pickwhip::scroll_near_edges(ui);
                        self.menu_buttons_table(ui)
                    });
            });
    }

    fn menus_table(&mut self, ui: &mut Ui, menus: &[MenuRow], selected: Option<usize>) {
        let fill = crate::theme::TableFill::new(ui, "menus_grid");
        let mut sort = self.table_sort("menus_grid");
        let mut columns = self.table_columns("menus_grid", 5);
        // Encore と同じ 名前 / エンドアクション / 上書き / 縦横比 / 説明。
        let table = crate::theme::table_selecting("menus_grid", selected)
            .num_columns(6)
            .show(ui, |ui| {
                for (column, label) in [
                    tl!("Name"),
                    tl!("End Action"),
                    tl!("Override"),
                    tl!("Aspect ratio"),
                    tl!("Description"),
                ]
                .into_iter()
                .enumerate()
                {
                    let _ = columns.header(ui, &mut sort, column, label);
                }
                fill.cell(ui);
                ui.end_row();

                for row in menus {
                    let id = &row.id;
                    let first = columns.label(ui, 0, row.name.as_str());
                    let _ = columns.label(ui, 1, row.end_action.as_str());
                    let _ = columns.label(ui, 2, row.override_link.as_str());
                    let _ = columns.label(ui, 3, row.aspect);
                    let last = columns.label(ui, 4, row.description.as_str());
                    let row_id = egui::Id::unique("menus_row").with(id.0);
                    let response =
                        crate::theme::table_row(ui, row_id, first, fill.row_end(first, last));
                    // 右クリックでもその行を選ぶ（Encore と同じ）。
                    if response.clicked() || response.secondary_clicked() {
                        self.select(Selection::Menu(*id));
                    }
                    // Encore's own right-click menu for this panel (M6.338).
                    crate::widgets::context_menu(ui, &response, tl!("Project"), |ui| {
                        self.tab_item_menu(ui, Selection::Menu(*id))
                    });
                    let _ = self.pick_whip_target(ui, &response, NodeId::Menu(*id));
                    ui.end_row();
                }
            });
        fill.store(ui, table.response.rect);
        let _ = self.table_sorts.insert("menus_grid", sort);
        self.finish_columns(ui, "menus_grid", columns);
    }

    fn menu_buttons_table(&mut self, ui: &mut Ui) {
        let Some(id) = self.viewer_menu() else {
            return;
        };
        let project = &self.session.project;
        let root = project.menu_root(id);
        // M6.579: as in Encore, every page's buttons, each with its page's number (Encore's ページ番号, 0 for the
        // first page); a row picks its page in the viewer.
        let pages: Vec<(MenuId, usize, disccraft_project::Menu)> = project
            .menu_pages(root)
            .into_iter()
            .filter_map(|page| {
                project
                    .menu(page)
                    .map(|menu| (page, project.menu_page_number(page), menu.clone()))
            })
            .collect();

        let fill = crate::theme::TableFill::new(ui, "menu_buttons_grid");
        // 行の中身を先に作り、見出しで並べ替える（Encore と同じ。初めは番号順）。
        struct ButtonRow {
            page: MenuId,
            page_number: usize,
            index: usize,
            name: String,
            kind: &'static str,
            link: String,
            override_link: String,
            label: String,
        }
        let mut rows: Vec<ButtonRow> = pages
            .iter()
            .flat_map(|(page, page_number, menu)| {
                menu.buttons
                    .iter()
                    .enumerate()
                    .map(move |(index, button)| (*page, *page_number, index, button))
            })
            .map(|(page, page_number, index, button)| ButtonRow {
                page,
                page_number,
                index,
                name: if button.name.is_empty() {
                    tlf!("Button {n}", n = index.saturating_add(1))
                } else {
                    button.name.clone()
                },
                kind: crate::properties::button_kind_label(button.kind),
                link: link_label(project, &button.link),
                override_link: button.override_link.as_ref().map_or_else(
                    || tl!("Not set").to_owned(),
                    |link| link_label(project, link),
                ),
                label: button.label.clone(),
            })
            .collect();
        let menu_name = crate::menu_editor::menu_title(project, root);
        let mut sort = self
            .table_sorts
            .get("menu_buttons_grid")
            .copied()
            .unwrap_or(crate::theme::TableSort {
                column: 1,
                ascending: true,
            });
        // Small integers are exact; a page's buttons stay together by number.
        let numbered = |row: &ButtonRow| {
            row.page_number
                .saturating_mul(1000)
                .saturating_add(row.index) as f64
        };
        crate::theme::sort_rows(&mut rows, sort, |row, column| match column {
            0 => crate::theme::SortKey::Text(row.name.clone()),
            3 => crate::theme::SortKey::Text(row.kind.to_owned()),
            4 => crate::theme::SortKey::Text(menu_name.clone()),
            5 => crate::theme::SortKey::Text(row.link.clone()),
            6 => crate::theme::SortKey::Text(row.override_link.clone()),
            7 => crate::theme::SortKey::Text(row.label.clone()),
            _ => crate::theme::SortKey::Number(numbered(row)),
        });
        let primary = self.primary_button();
        let selected_row = rows
            .iter()
            .position(|row| row.page == id && Some(row.index) == primary);
        // Encore の 名前 / 番号 / ページ番号 / … / メニュー / リンク / 上書き / … / ボタンテキスト のうち DiscCraft に
        // ある列。
        let mut columns = self.table_columns("menu_buttons_grid", 8);
        let table = crate::theme::table_selecting("menu_buttons_grid", selected_row)
            .num_columns(9)
            .show(ui, |ui| {
                for (column, label) in [
                    tl!("Name"),
                    tl!("Number"),
                    tl!("Page Number"),
                    tl!("Button Kind"),
                    tl!("Menu"),
                    tl!("Link"),
                    tl!("Override"),
                    tl!("Button text"),
                ]
                .into_iter()
                .enumerate()
                {
                    let _ = columns.header(ui, &mut sort, column, label);
                }
                fill.cell(ui);
                ui.end_row();

                for row in &rows {
                    let (page, index) = (row.page, row.index);
                    let selected =
                        self.selection == Selection::Menu(page) && self.button_selected(index);
                    // 名前の欄は選択の表示だけ（いくつも選んだときも分かるように）。押すのは行全体。
                    let first = columns
                        .cell(ui, 0, |ui| ui.list_row(selected, row.name.as_str()))
                        .1;
                    let _ = columns.label(ui, 1, index.saturating_add(1).to_string());
                    let _ = columns.label(ui, 2, row.page_number.to_string());
                    let _ = columns.label(ui, 3, row.kind);
                    let _ = columns.label(ui, 4, menu_name.as_str());
                    let _ = columns.label(ui, 5, row.link.as_str());
                    let _ = columns.label(ui, 6, row.override_link.as_str());
                    let last = columns.label(ui, 7, row.label.as_str());
                    let row_id = egui::Id::unique("menu_buttons_row").with((page.0, index));
                    let response =
                        crate::theme::table_row(ui, row_id, first, fill.row_end(first, last));
                    if response.clicked() {
                        let modifiers = ui.input(|i| i.modifiers);
                        if (modifiers.shift || modifiers.command) && page == id {
                            self.toggle_button(page, index);
                        } else {
                            self.select_only_button(page, index);
                        }
                    }
                    // Right click selects the button too, and shows Encore's menu for it (M6.338).
                    if response.secondary_clicked() && !selected {
                        self.select_only_button(page, index);
                    }
                    crate::widgets::context_menu(ui, &response, tl!("Project"), |ui| {
                        self.tab_button_menu(ui, page, index)
                    });
                    ui.end_row();
                }
            });
        fill.store(ui, table.response.rect);
        let _ = self.table_sorts.insert("menu_buttons_grid", sort);
        self.finish_columns(ui, "menu_buttons_grid", columns);
    }

    /// タイムラインのタブ: タイムラインの表（Encore と同じ 名前 / エンドアクション / 上書き / デュレーション /
    /// エンコード後のサイズ / リモートメニュー の順。最後にチャプターの数）。
    pub(crate) fn timelines_tab(&mut self, ui: &mut Ui) {
        let rows: Vec<TimelineRow> = self
            .session
            .project
            .timelines
            .iter()
            .map(|(id, timeline)| {
                let project = &self.session.project;
                TimelineRow {
                    id: *id,
                    name: timeline.name.clone(),
                    video: timeline.video,
                    chapters: timeline.chapters.len(),
                    end_action: link_label(project, &timeline.end_action),
                    override_link: timeline.override_link.as_ref().map_or_else(
                        || tl!("Not set").to_owned(),
                        |link| link_label(project, link),
                    ),
                    remote: link_label(project, &timeline.menu_remote),
                    seconds: None,
                }
            })
            .collect();
        let mut rows = rows;
        for row in &mut rows {
            // The whole timeline: its clips added up.
            row.seconds = Some(self.timeline_seconds(row.id)).filter(|seconds| *seconds > 0.0);
        }
        let sort = self.table_sort("timelines_grid");
        let usage = self.usage.clone();
        crate::theme::sort_rows(&mut rows, sort, |row, column| match column {
            0 => crate::theme::SortKey::Text(row.name.clone()),
            1 => crate::theme::SortKey::Text(row.end_action.clone()),
            2 => crate::theme::SortKey::Text(row.override_link.clone()),
            3 => row
                .seconds
                .map_or(crate::theme::SortKey::None, crate::theme::SortKey::Number),
            4 => usage
                .as_ref()
                .and_then(|usage| usage.timelines.get(&row.id.0))
                .map_or(crate::theme::SortKey::None, |bytes| {
                    crate::theme::SortKey::Number(*bytes as f64)
                }),
            5 => crate::theme::SortKey::Text(row.remote.clone()),
            _ => crate::theme::SortKey::Number(row.chapters as f64),
        });

        // Encore と同じく、上にタイムラインの表、下に選んだタイムラインのチャプターの表（M6.338。境目はドラッグで
        // 動かせる）。
        let half = ui.available_height() * 0.5;
        let _ = egui::Panel::top("timelines_split")
            .resizable(true)
            .default_size(half)
            .min_size(60.0)
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                egui::ScrollArea::both()
                    .id_salt(crate::view_memory::key("timelines_table"))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        crate::pickwhip::scroll_near_edges(ui);
                        self.timelines_table(ui, &rows)
                    });
            });
        let _ = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                egui::ScrollArea::both()
                    .id_salt("timeline_chapters_table")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        crate::pickwhip::scroll_near_edges(ui);
                        self.timeline_chapters_table(ui)
                    });
            });
    }

    /// The Timelines panel's upper table: the timelines.
    fn timelines_table(&mut self, ui: &mut Ui, rows: &[TimelineRow]) {
        let selected = rows
            .iter()
            .position(|row| self.selection == Selection::Timeline(row.id));
        let fill = crate::theme::TableFill::new(ui, "timelines_grid");
        let mut sort = self.table_sort("timelines_grid");
        let mut columns = self.table_columns("timelines_grid", 7);
        let table = crate::theme::table_selecting("timelines_grid", selected)
            .num_columns(8)
            .show(ui, |ui| {
                for (column, label) in [
                    tl!("Name"),
                    tl!("End Action"),
                    tl!("Override"),
                    tl!("Duration"),
                    tl!("Encoded Size"),
                    tl!("Remote Menu"),
                    tl!("Chapters"),
                ]
                .into_iter()
                .enumerate()
                {
                    let _ = columns.header(ui, &mut sort, column, label);
                }
                fill.cell(ui);
                ui.end_row();

                for row in rows {
                    let selection = Selection::Timeline(row.id);
                    let first = columns.label(ui, 0, row.name.as_str());
                    let _ = columns.label(ui, 1, row.end_action.as_str());
                    let _ = columns.label(ui, 2, row.override_link.as_str());
                    let duration = match row.seconds {
                        Some(seconds) => {
                            let fps = self.asset_probe(row.video).fps;
                            self.duration_text_at(seconds, fps)
                        }
                        None => NO_VALUE.to_owned(),
                    };
                    let _ = columns.label(ui, 3, duration);
                    let size = self
                        .usage
                        .as_ref()
                        .and_then(|usage| usage.timelines.get(&row.id.0))
                        .map_or_else(|| NO_VALUE.to_owned(), |bytes| format_bytes(*bytes));
                    let _ = columns.cell(ui, 4, |ui| {
                        ui.label(size)
                            .tip(tl!("Estimated size on the disc after the build"))
                    });
                    let _ = columns.label(ui, 5, row.remote.as_str());
                    let last = columns.label(ui, 6, row.chapters.to_string());
                    let row_id = egui::Id::unique("timelines_row").with(row.id.0);
                    let response =
                        crate::theme::table_row(ui, row_id, first, fill.row_end(first, last));
                    // 右クリックでもその行を選ぶ（Encore と同じ）。
                    if response.clicked() || response.secondary_clicked() {
                        self.select(selection);
                    }
                    // Encore's own right-click menu for this panel (M6.338).
                    crate::widgets::context_menu(ui, &response, tl!("Project"), |ui| {
                        self.tab_item_menu(ui, selection)
                    });
                    let _ = self.pick_whip_target(ui, &response, NodeId::Timeline(row.id));
                    ui.end_row();
                }
            });
        fill.store(ui, table.response.rect);
        let _ = self.table_sorts.insert("timelines_grid", sort);
        self.finish_columns(ui, "timelines_grid", columns);
    }

    /// The Timelines panel's lower table (Encore, M6.338): the selected timeline's chapters — number, name,
    /// timeline, chapter in and poster frame. A click selects the chapter (its sheet in the properties); the right
    /// click has Encore's Clear / Open / Preview from Here.
    fn timeline_chapters_table(&mut self, ui: &mut Ui) {
        let Selection::Timeline(id) = self.selection else {
            return;
        };
        let Some(timeline) = self.session.project.timeline(id).cloned() else {
            return;
        };
        let fps = self.asset_probe(timeline.video).fps;
        // (index, name, in, poster), sorted by the header the user picked (number first, as in Encore).
        let mut rows: Vec<(usize, String, f64, f64)> = timeline
            .chapters
            .iter()
            .enumerate()
            .map(|(index, chapter)| {
                (
                    index,
                    crate::timeline_view::chapter_label(&chapter.name, index),
                    chapter.time.seconds(),
                    chapter.poster.unwrap_or(chapter.time).seconds(),
                )
            })
            .collect();
        let mut sort = self.table_sort("timeline_chapters_grid");
        crate::theme::sort_rows(&mut rows, sort, |row, column| match column {
            1 => crate::theme::SortKey::Text(row.1.clone()),
            3 => crate::theme::SortKey::Number(row.2),
            4 => crate::theme::SortKey::Number(row.3),
            // Small integers are exact.
            _ => crate::theme::SortKey::Number(row.0 as f64),
        });
        let focused = self
            .chapter_focus
            .filter(|(focused, _)| *focused == id)
            .map(|(_, chapter)| chapter);
        let selected = rows.iter().position(|row| Some(row.0) == focused);
        let fill = crate::theme::TableFill::new(ui, "timeline_chapters_grid");
        let mut columns = self.table_columns("timeline_chapters_grid", 5);
        let table = crate::theme::table_selecting("timeline_chapters_grid", selected)
            .num_columns(6)
            .show(ui, |ui| {
                for (column, label) in [
                    tl!("Chapter"),
                    tl!("Name"),
                    tl!("Timeline"),
                    tl!("Chapter In"),
                    tl!("Poster"),
                ]
                .into_iter()
                .enumerate()
                {
                    let _ = columns.header(ui, &mut sort, column, label);
                }
                fill.cell(ui);
                ui.end_row();

                for (index, name, start, poster) in &rows {
                    let index = *index;
                    let first = columns.label(ui, 0, index.saturating_add(1).to_string());
                    let _ = columns.label(ui, 1, name.as_str());
                    let _ = columns.label(ui, 2, timeline.name.as_str());
                    let _ = columns.label(ui, 3, self.duration_text_at(*start, fps));
                    let last = columns.label(ui, 4, self.duration_text_at(*poster, fps));
                    let row_id = egui::Id::unique("timeline_chapters_row").with((id.0, index));
                    let response =
                        crate::theme::table_row(ui, row_id, first, fill.row_end(first, last));
                    if response.clicked() || response.secondary_clicked() {
                        self.focus_chapter(id, Some(index));
                        crate::timeline_view::set_selected_chapter(ui.ctx(), id, Some(index));
                    }
                    if response.double_clicked() {
                        self.open_chapter(ui.ctx(), id, index);
                    }
                    crate::widgets::context_menu(ui, &response, tl!("Project"), |ui| {
                        self.tab_chapter_menu(ui, id, index)
                    });
                    ui.end_row();
                }
            });
        fill.store(ui, table.response.rect);
        let _ = self.table_sorts.insert("timeline_chapters_grid", sort);
        self.finish_columns(ui, "timeline_chapters_grid", columns);
    }

    /// ビルドのタブ: 出力、容量、チェック。
    pub(crate) fn build_tab(&mut self, ui: &mut Ui) {
        self.build_view(ui);
    }
}

/// `asset.thumbnail` の結果をテクスチャにする。
/// Whether an `asset.probe` / `asset.thumbnail` answer says the file is still being opened.
pub(crate) fn is_pending(value: Option<&serde_json::Value>) -> bool {
    value
        .and_then(|value| value.get("pending"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

fn decode_thumbnail(
    ctx: &egui::Context,
    id: u64,
    value: &serde_json::Value,
) -> Option<egui::TextureHandle> {
    decode_rgb_texture(ctx, &format!("asset_thumbnail_{id}"), value)
}

/// `{"width", "height", "rgb": [u8]}`（asset.thumbnail / asset.frame の結果）をテクスチャにする。
pub(crate) fn decode_rgb_texture(
    ctx: &egui::Context,
    name: &str,
    value: &serde_json::Value,
) -> Option<egui::TextureHandle> {
    let width = usize::try_from(value.get("width")?.as_u64()?).ok()?;
    let height = usize::try_from(value.get("height")?.as_u64()?).ok()?;
    let rgb: Vec<u8> = value
        .get("rgb")?
        .as_array()?
        .iter()
        .map(|byte| byte.as_u64().and_then(|byte| u8::try_from(byte).ok()))
        .collect::<Option<Vec<u8>>>()?;
    if width == 0 || height == 0 || rgb.len() != width.checked_mul(height)?.checked_mul(3)? {
        return None;
    }

    let image = egui::ColorImage::from_rgb([width, height], &rgb);
    Some(ctx.load_texture(name, image, egui::TextureOptions::LINEAR))
}

/// `rect` に収まるように縦横比を保ってテクスチャを描く。
pub(crate) fn draw_fitted(
    painter: &egui::Painter,
    rect: egui::Rect,
    texture: &egui::TextureHandle,
) {
    draw_fitted_tinted(painter, rect, texture, crate::theme::NO_TINT);
}

/// [`draw_fitted`] の色を掛けたもの（フローチャートの薄い繰り返しのノード）。
pub(crate) fn draw_fitted_tinted(
    painter: &egui::Painter,
    rect: egui::Rect,
    texture: &egui::TextureHandle,
    tint: egui::Color32,
) {
    let size = texture.size_vec2();
    if size.x <= 0.0 || size.y <= 0.0 {
        return;
    }
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    let fitted = egui::Rect::from_center_size(rect.center(), size * scale);
    painter.image(
        texture.id(),
        fitted,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        tint,
    );
}

/// Height of a menu's thumbnail picture (pixels; twice the Project panel's, so it stays sharp on a large display).
const MENU_THUMBNAIL_HEIGHT: usize = 108;

/// The size of a menu's thumbnail picture for a menu shown at `aspect` (width over height).
fn menu_thumbnail_size(aspect: f32) -> (usize, usize) {
    let width = (MENU_THUMBNAIL_HEIGHT as f32 * aspect).round();
    let width = if width.is_finite() {
        width.clamp(1.0, 1024.0) as usize
    } else {
        MENU_THUMBNAIL_HEIGHT
    };
    (width, MENU_THUMBNAIL_HEIGHT)
}

/// `rgb` (`size`, 3 bytes a pixel) brought to `to` by averaging the pixels each new pixel covers, stretched to its
/// shape (a DVD menu's 720x480 to 4:3). `None` when the bytes do not match the size or a size is empty.
pub(crate) fn shrink_rgb(
    rgb: &[u8],
    (width, height): (usize, usize),
    (to_width, to_height): (usize, usize),
) -> Option<Vec<u8>> {
    if width == 0
        || height == 0
        || to_width == 0
        || to_height == 0
        || rgb.len() != width.checked_mul(height)?.checked_mul(3)?
    {
        return None;
    }
    // The source rows / columns a new pixel covers: at least one.
    let span = |index: usize, from: usize, to: usize| {
        let start = index * from / to;
        (start, ((index + 1) * from / to).clamp(start + 1, from))
    };
    let mut out = Vec::with_capacity(to_width.checked_mul(to_height)?.checked_mul(3)?);
    for y in 0..to_height {
        let (top, bottom) = span(y, height, to_height);
        for x in 0..to_width {
            let (left, right) = span(x, width, to_width);
            let mut sum = [0_u64; 3];
            let mut count = 0_u64;
            for row in top..bottom {
                let pixels = rgb.get((row * width + left) * 3..(row * width + right) * 3)?;
                for pixel in pixels.as_chunks::<3>().0 {
                    for (total, value) in sum.iter_mut().zip(pixel) {
                        *total += u64::from(*value);
                    }
                    count += 1;
                }
            }
            out.extend(sum.map(|total| u8::try_from(total / count.max(1)).unwrap_or(u8::MAX)));
        }
    }
    Some(out)
}

/// The average bitrate of a row's file, bits a second: its size over its length (`None` for what has no file or
/// no length: stills, menus, timelines).
fn row_bitrate(row: &ProjectRow) -> Option<f64> {
    let seconds = row.seconds.filter(|seconds| *seconds > 0.0)?;
    Some(row.size? as f64 * 8.0 / seconds)
}

/// A bitrate as "8.25 Mbps" or "192 kbps".
fn bitrate_text(bits_per_second: f64) -> String {
    if bits_per_second >= 1_000_000.0 {
        format!("{:.2} Mbps", bits_per_second / 1_000_000.0)
    } else {
        format!("{:.0} kbps", bits_per_second / 1000.0)
    }
}

/// プロジェクトの表の並べ替えの鍵（列は `ProjectColumn::ALL` の番号）。
fn project_sort_key(row: &ProjectRow, column: usize) -> crate::theme::SortKey {
    use crate::theme::SortKey;
    let transcode = row.transcode;
    let text = |text: String| {
        if text.is_empty() {
            SortKey::None
        } else {
            SortKey::Text(text)
        }
    };
    match ProjectColumn::ALL.get(column).copied() {
        Some(ProjectColumn::Type) => SortKey::Text(row.kind.to_owned()),
        Some(ProjectColumn::Duration) => row.seconds.map_or(SortKey::None, SortKey::Number),
        Some(ProjectColumn::Dimensions) => row.dimensions.map_or(SortKey::None, |(w, h)| {
            SortKey::Number(f64::from(w) * f64::from(h))
        }),
        Some(ProjectColumn::DvdStatus) => {
            transcode.map_or(SortKey::None, |(dvd, _)| SortKey::Text(format!("{dvd:?}")))
        }
        Some(ProjectColumn::DvdSettings) => transcode.map_or(SortKey::None, |(dvd, _)| {
            SortKey::Text(dvd.setting_text(row.transcode_asset.as_ref(), false))
        }),
        Some(ProjectColumn::BlurayStatus) => transcode.map_or(SortKey::None, |(_, bluray)| {
            SortKey::Text(format!("{bluray:?}"))
        }),
        Some(ProjectColumn::BluraySettings) => transcode.map_or(SortKey::None, |(_, bluray)| {
            SortKey::Text(bluray.setting_text(row.transcode_asset.as_ref(), true))
        }),
        Some(ProjectColumn::Size) => row.size.map_or(SortKey::None, |size| {
            // Sizes fit in f64 well enough for ordering.
            SortKey::Number(size as f64)
        }),
        Some(ProjectColumn::Bitrate) => row_bitrate(row).map_or(SortKey::None, SortKey::Number),
        Some(ProjectColumn::Category) => text(row.category.to_owned()),
        Some(ProjectColumn::Description) => text(row.description.clone()),
        // Seconds since 1970: exact in f64 for any file date.
        Some(ProjectColumn::Modified) => row
            .modified
            .map_or(SortKey::None, |secs| SortKey::Number(secs as f64)),
        Some(ProjectColumn::Path) => text(row.path.clone()),
        Some(ProjectColumn::Name) | None => SortKey::Text(row.name.clone()),
    }
}

/// プロジェクトパネルの素材の名前: 名前に、ファイルの拡張子がまだ付いていなければ足す（`bd_long` と
/// `C:/x/bd_long.m2v` で `bd_long.m2v`）。
pub(crate) fn name_with_extension(name: &str, path: &str) -> String {
    let Some(extension) = std::path::Path::new(path)
        .extension()
        .map(|extension| extension.to_string_lossy().into_owned())
        .filter(|extension| !extension.is_empty())
    else {
        return name.to_owned();
    };
    let suffix = format!(".{extension}");
    if name.to_lowercase().ends_with(&suffix.to_lowercase()) {
        name.to_owned()
    } else {
        format!("{name}{suffix}")
    }
}

/// ファイルの最終変更日時を、このコンピューターの時刻で（Encore の「最終変更日」）。
pub(crate) fn modified_text(secs: i64) -> String {
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y/%m/%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// 説明の 1 行目（表のセルに出す分）。
fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or("").trim().to_owned()
}

/// メニューの表の 1 行。
struct MenuRow {
    id: MenuId,
    name: String,
    end_action: String,
    /// 上書き（なければ「設定なし」）。
    override_link: String,
    /// 説明の 1 行目。
    description: String,
    /// 4:3 か 16:9。
    aspect: &'static str,
}

/// フォルダーの深さごとの字下げ（ピクセル）。
fn indent(depth: usize) -> f32 {
    // 深さは小さい整数。
    (depth.min(16) as f32) * 14.0
}

/// プロジェクトの表の行の、名前の前の小さな絵の種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowIcon {
    Video,
    Audio,
    Image,
    Subtitle,
    Other,
    Timeline,
    Menu,
    Playlist,
    ChapterPlaylist,
    Slideshow,
    Folder,
}

impl RowIcon {
    fn of_asset(kind: AssetKind) -> Self {
        match kind {
            AssetKind::Video => Self::Video,
            AssetKind::Audio => Self::Audio,
            AssetKind::Image => Self::Image,
            AssetKind::Subtitle => Self::Subtitle,
            AssetKind::Other => Self::Other,
        }
    }

    /// 絵の色（種類ごとに少しずつ違う色）。
    pub(crate) fn color(self) -> egui::Color32 {
        match self {
            Self::Video | Self::Timeline => crate::theme::rgb(120, 170, 225),
            Self::Audio => crate::theme::rgb(130, 200, 140),
            Self::Image | Self::Slideshow => crate::theme::rgb(220, 190, 110),
            Self::Subtitle => crate::theme::rgb(190, 150, 220),
            Self::Menu => crate::theme::rgb(230, 140, 100),
            Self::Playlist | Self::ChapterPlaylist => crate::theme::rgb(200, 200, 200),
            Self::Folder => crate::theme::rgb(225, 190, 120),
            Self::Other => crate::theme::gray(150),
        }
    }
}

/// 名前の前の 14 x 12 の絵（DiscCraft の簡単な図形。種類ごとに形と色を変える）。
fn row_glyph(ui: &mut Ui, icon: RowIcon) {
    let (rect, _) = ui.allocate_exact_size(KIND_ICON, egui::Sense::hover());
    paint_glyph(ui.painter(), rect, icon, 1.0);
}

/// [`row_glyph`] の絵を `rect`（14 x 12）に描く。`fade` は濃さ（1 でそのまま。フローチャートのノードの隅にも使う）。
pub(crate) fn paint_glyph(painter: &egui::Painter, rect: egui::Rect, icon: RowIcon, fade: f32) {
    let color = icon.color().gamma_multiply(fade);
    let stroke = egui::Stroke::new(crate::theme::HAIRLINE, color);
    let r = rect.shrink2(KIND_ICON_INSET);
    match icon {
        // フィルムの帯: 枠と上下の穴。
        RowIcon::Video => {
            painter.rect_stroke(r, KIND_ICON_RADIUS, stroke, egui::StrokeKind::Inside);
            for i in 0..3_u8 {
                let x = r.left() + 2.5 + f32::from(i) * 4.0;
                painter.vline(x, r.top()..=r.top() + 2.0, stroke);
                painter.vline(x, r.bottom() - 2.0..=r.bottom(), stroke);
            }
        }
        // 波形。
        RowIcon::Audio => {
            let heights = [3.0_f32, 7.0, 4.0, 9.0, 5.0, 2.0];
            for (i, h) in heights.iter().enumerate() {
                let x = r.left() + 1.5 + 2.0 * f32::from(u8::try_from(i).unwrap_or(0));
                let c = r.center().y;
                painter.vline(x, (c - h / 2.0)..=(c + h / 2.0), stroke);
            }
        }
        // 枠の中の山。
        RowIcon::Image => {
            painter.rect_stroke(r, KIND_ICON_RADIUS, stroke, egui::StrokeKind::Inside);
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(r.left() + 2.0, r.bottom() - 1.5),
                    egui::pos2(r.left() + 6.0, r.top() + 4.0),
                    egui::pos2(r.right() - 2.0, r.bottom() - 1.5),
                ],
                color,
                egui::Stroke::NONE,
            ));
        }
        // 吹き出しの中の 2 行。
        RowIcon::Subtitle => {
            painter.rect_stroke(
                r,
                crate::theme::FRAME_RADIUS,
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.hline(
                (r.left() + 2.5)..=(r.right() - 2.5),
                r.center().y - 1.5,
                stroke,
            );
            painter.hline(
                (r.left() + 2.5)..=(r.right() - 5.0),
                r.center().y + 1.5,
                stroke,
            );
        }
        // 帯と区切り（タイムライン）。
        RowIcon::Timeline => {
            let band = egui::Rect::from_min_max(
                egui::pos2(r.left(), r.center().y - 2.5),
                egui::pos2(r.right(), r.center().y + 2.5),
            );
            painter.rect_filled(band, KIND_ICON_RADIUS, color);
            painter.vline(r.left() + 5.0, r.top()..=r.bottom(), stroke);
        }
        // 枠の中の 3 つのボタン（メニュー）。
        RowIcon::Menu => {
            painter.rect_stroke(r, KIND_ICON_RADIUS, stroke, egui::StrokeKind::Inside);
            for i in 0..3_u8 {
                let y = r.top() + 2.5 + f32::from(i) * 3.0;
                painter.hline((r.left() + 4.0)..=(r.right() - 4.0), y, stroke);
            }
        }
        // 3 行の一覧と、チャプターの印（チャプター再生リスト）。
        RowIcon::ChapterPlaylist => {
            for i in 0..3_u8 {
                let y = r.top() + 2.0 + f32::from(i) * 3.5;
                painter.hline((r.left() + 3.0)..=(r.left() + 8.0), y, stroke);
                painter.circle_filled(egui::pos2(r.left() + 1.0, y), 1.0, color);
            }
            painter.vline(r.right() - 2.0, r.top()..=r.bottom(), stroke);
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(r.right() - 4.5, r.top()),
                    egui::pos2(r.right() + 0.5, r.top()),
                    egui::pos2(r.right() - 2.0, r.top() + 3.5),
                ],
                color,
                egui::Stroke::NONE,
            ));
        }
        // 3 行の一覧と再生の三角（再生リスト）。
        RowIcon::Playlist => {
            for i in 0..3_u8 {
                let y = r.top() + 2.0 + f32::from(i) * 3.5;
                painter.hline(r.left()..=(r.left() + 7.0), y, stroke);
            }
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(r.right() - 4.5, r.top() + 2.0),
                    egui::pos2(r.right(), r.center().y),
                    egui::pos2(r.right() - 4.5, r.bottom() - 2.0),
                ],
                color,
                egui::Stroke::NONE,
            ));
        }
        // 重なった 2 枚（スライドショー）。
        RowIcon::Slideshow => {
            let back = egui::Rect::from_min_max(r.min, r.max - KIND_ICON_STACK);
            let front = egui::Rect::from_min_max(r.min + KIND_ICON_STACK, r.max);
            painter.rect_stroke(back, KIND_ICON_RADIUS, stroke, egui::StrokeKind::Inside);
            painter.rect_filled(front, KIND_ICON_RADIUS, crate::theme::PANEL);
            painter.rect_stroke(front, KIND_ICON_RADIUS, stroke, egui::StrokeKind::Inside);
        }
        RowIcon::Other => {
            painter.rect_stroke(
                r.shrink(1.5),
                KIND_ICON_RADIUS,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        // フォルダー: タブ付きの箱。
        RowIcon::Folder => {
            let body = egui::Rect::from_min_max(r.min + KIND_ICON_TAB, r.max);
            painter.rect_filled(body, KIND_ICON_RADIUS, color.gamma_multiply(0.35));
            painter.rect_stroke(body, KIND_ICON_RADIUS, stroke, egui::StrokeKind::Inside);
            let tab = egui::Rect::from_min_max(r.min, egui::pos2(r.min.x + 6.0, r.min.y + 3.0));
            painter.rect_filled(tab, KIND_ICON_TAB_RADIUS, color);
        }
    }
}

pub(crate) fn asset_kind_label(kind: AssetKind) -> &'static str {
    match kind {
        AssetKind::Video => tl!("Video file"),
        AssetKind::Audio => tl!("Audio file"),
        AssetKind::Image => tl!("Image file"),
        AssetKind::Subtitle => tl!("Subtitle file"),
        AssetKind::Other => tl!("Other file"),
    }
}

#[cfg(test)]
mod tests {
    use super::{menu_thumbnail_size, name_with_extension, shrink_rgb};

    /// A menu's thumbnail is its picture made small at the shape it is shown at (M6.408): each new pixel the average
    /// of the ones it covers, a DVD menu's 720x480 stretched to 4:3.
    #[test]
    fn a_menu_thumbnail_is_its_picture_made_small() {
        // 4x2: a white and a black half, each 2x2.
        let white_black: Vec<u8> = [255, 255, 0, 0]
            .repeat(2)
            .into_iter()
            .flat_map(|value| [value; 3])
            .collect();
        assert_eq!(
            shrink_rgb(&white_black, (4, 2), (2, 1)),
            Some(vec![255, 255, 255, 0, 0, 0])
        );
        // Every pixel to one: grey.
        assert_eq!(
            shrink_rgb(&white_black, (4, 2), (1, 1)),
            Some(vec![127, 127, 127])
        );
        // Made larger, each pixel is repeated.
        assert_eq!(
            shrink_rgb(&[10, 20, 30], (1, 1), (2, 1)),
            Some(vec![10, 20, 30, 10, 20, 30])
        );
        // Bytes that do not match the size, or an empty size: nothing.
        assert_eq!(shrink_rgb(&white_black, (4, 3), (2, 1)), None);
        assert_eq!(shrink_rgb(&[], (0, 0), (2, 1)), None);
        assert_eq!(shrink_rgb(&white_black, (4, 2), (0, 1)), None);
        // 4:3 and 16:9 at the thumbnail's height.
        assert_eq!(menu_thumbnail_size(4.0 / 3.0), (144, 108));
        assert_eq!(menu_thumbnail_size(16.0 / 9.0), (192, 108));
        assert_eq!(menu_thumbnail_size(f32::NAN), (108, 108));
    }

    #[test]
    fn asset_names_show_their_extension() {
        assert_eq!(
            name_with_extension("bd_long", "C:/x/bd_long.m2v"),
            "bd_long.m2v"
        );
        // Already there (any case), or a renamed asset: the extension is added once.
        assert_eq!(
            name_with_extension("Intro.MP4", "C:/x/intro.mp4"),
            "Intro.MP4"
        );
        assert_eq!(
            name_with_extension("オープニング", "C:/x/op.mov"),
            "オープニング.mov"
        );
        // No extension, no path.
        assert_eq!(name_with_extension("still", "C:/x/still"), "still");
        assert_eq!(name_with_extension("still", ""), "still");
    }
}
