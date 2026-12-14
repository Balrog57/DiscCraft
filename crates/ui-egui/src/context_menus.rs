//! 右クリックメニュー（Encore と同じ項目の並び。[docs/ui-parity.md](../../../docs/ui-parity.md) §3.5）。
//!
//! プロジェクトの表の行とフローチャートのノードには「開く / 名前の変更… / ファーストプレイに設定」、
//! タイムラインには「ここにチャプターポイントを追加 / チャプターポイントを削除 /
//! 一定間隔でチャプターポイントを追加…」を出す。

use crate::DiscCraftApp;
use crate::app::Selection;
use crate::flowchart::{NodeId, link_to};
use crate::i18n::{tl, tlf};
use crate::widgets::CraftMenuRows as _;
use crate::widgets::CraftTips as _;
use crate::widgets::CraftWidgets as _;

use craft_ui::sections::DialogRole;
use disccraft_project::TimelineId;
use egui::{Context, Ui};

/// 「一定間隔でチャプターポイントを追加」ダイアログの状態。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ChapterInterval {
    /// 対象のタイムライン。
    pub(crate) timeline: TimelineId,
    /// 間隔（分）。
    pub(crate) minutes: f64,
    /// タイムラインの長さ（秒）。
    pub(crate) duration: f64,
}

impl DiscCraftApp {
    /// 項目（アセット、タイムライン、メニュー、スライドショー、再生リスト）の右クリックメニューの中身。Encore CS6 の
    /// プロジェクトパネルと同じ並びで、どの項目でも同じ行が出て、その項目で使えない行は灰色になる（2026-11-17 に
    /// メニュー / タイムライン / ビデオ / オーディオ / スライドショーで確認）。「Bridge で表示」の場所には
    /// 「オリジナルを編集」、ほかに DiscCraft だけの行（フォルダーへ移動、リンクの指定、PhotoCraft で編集）がある。
    pub(crate) fn object_menu_items(&mut self, ui: &mut Ui, selection: Selection) {
        let asset = match selection {
            Selection::Asset(id) => Some(id),
            _ => None,
        };
        let timeline = match selection {
            Selection::Timeline(id) => Some(id),
            _ => None,
        };
        self.transcode_items(ui, asset);
        let settings = &self.session.project.settings;
        if settings.kind == disccraft_project::DiscKind::BluRay
            && !settings.bd_video.is_sd()
            && let Some(id) = asset.filter(|id| self.is_video_asset(*id))
            && ui.menu_item(tl!("Same as Source Frame Rate")).clicked()
            && let Some(result) = self.run_command(
                "disc.matchSourceFrameRate",
                serde_json::json!({"asset": id.0}),
            )
            && let Some(profile) = result.get("video").and_then(serde_json::Value::as_str)
        {
            // M6.701 (GitHub PR #44): the disc's HD format takes the source's exact frame rate at the size it has.
            self.status = tlf!("Blu-ray video set to {profile}", profile = profile);
        }

        ui.divider();
        // 開く: メニュー、タイムライン、スライドショー、再生リスト（アセットは灰色）。
        if ui.menu_item_enabled(asset.is_none(), tl!("Open")).clicked() {
            self.select(selection);
        }
        let path = asset
            .and_then(|id| self.session.project.assets.get(&id))
            .map(|asset| asset.path.clone());
        if ui
            .menu_item_enabled(path.is_some(), tl!("Show in Explorer"))
            .clicked()
            && let Some(path) = path
        {
            self.reveal_in_file_manager(std::path::Path::new(&path));
        }
        // アセットは作ったアプリで開ける（Encore では編集メニューの「オリジナルを編集」）。
        if crate::actions::menu_item(ui, crate::actions::Action::EditOriginal, asset.is_some())
            && let Some(id) = asset
        {
            self.select(selection);
            self.edit_original(id);
        }
        if ui.menu_item(tl!("Rename…")).clicked() {
            self.select(selection);
            self.start_rename();
        }
        if let Selection::Menu(id) = selection
            && crate::actions::menu_item(ui, crate::actions::Action::EditMenuInPhotoCraft, true)
        {
            self.edit_menu_in_photocraft(id);
        }

        // アセットを置き換え… / アセットを検索…（検索はオフラインのときだけ）/ フッテージを変換…（まだない）。
        ui.divider();
        if ui
            .menu_item_enabled(asset.is_some(), tl!("Replace Asset…"))
            .clicked()
            && let Some(id) = asset
        {
            self.relink_asset(id);
        }
        let offline = asset
            .and_then(|id| self.session.project.assets.get(&id))
            .is_some_and(|asset| asset.offline);
        if ui
            .menu_item_enabled(offline, tl!("Locate Asset…"))
            .clicked()
            && let Some(id) = asset
        {
            self.relink_asset(id);
        }
        // Interpret Footage…: the pixel aspect ratio a video asset's pictures are taken to have (M6.252).
        let interpreted = asset.filter(|id| self.can_interpret_footage(*id));
        if ui
            .menu_item_enabled(interpreted.is_some(), tl!("Interpret Footage…"))
            .clicked()
            && let Some(id) = interpreted
        {
            self.open_interpret_footage(id);
        }

        ui.divider();
        crate::widgets::submenu(ui, tl!("New"), |ui| self.new_items(ui, asset, timeline));
        self.move_to_folder_items(ui, selection);

        // Encore と同じく、ファーストプレイの項目は「ファーストプレイを解除」になる。
        ui.divider();
        self.first_play_items(ui, selection, false);

        ui.divider();
        // 切り取りは Encore でも灰色。コピーは項目を覚え、貼り付けはその複製を作る（アセットは複製しない）。
        let _ = ui.menu_item_enabled(false, tl!("Cut"));
        if ui.menu_item_enabled(asset.is_none(), tl!("Copy")).clicked() {
            self.copy_item(ui.ctx(), selection);
        }
        self.paste_item(ui);
        if ui.menu_item(tl!("Clear")).clicked() {
            self.remove_object(selection);
        }

        ui.divider();
        let linked = matches!(
            selection,
            Selection::Menu(_)
                | Selection::Timeline(_)
                | Selection::Slideshow(_)
                | Selection::Playlist(_)
                | Selection::ChapterPlaylist(_)
        );
        // エンドアクションのある項目には「リンクの指定…」（Ctrl+L のダイアログ）。
        if linked && crate::actions::menu_item(ui, crate::actions::Action::SpecifyLink, true) {
            self.select(selection);
            self.open_link_dialog();
        }
        // Encore と同じく最後に「ここからプレビューする」。
        let previews = linked && !matches!(selection, Selection::Playlist(_));
        if ui
            .menu_item_enabled(previews, tl!("Preview from Here"))
            .clicked()
        {
            self.preview_from(selection);
        }
    }

    /// The first rows of an item's menu, as in Encore: Transcode Settings… / Transcode Now / Revert to Original /
    /// Locate Transcoded File ▸. Transcode Now makes the asset's transcodes ahead of the build, in the background.
    fn transcode_items(&mut self, ui: &mut Ui, asset: Option<disccraft_project::AssetId>) {
        use crate::project_panel::TranscodeState;
        // The asset's own bit rate (M6.251); automatic leaves it to the build.
        let settable = asset.filter(|id| self.has_transcode_settings(*id));
        if ui
            .menu_item_enabled(settable.is_some(), tl!("Transcode Settings…"))
            .clicked()
            && let Some(id) = settable
        {
            self.open_transcode_settings(id);
        }
        let untranscoded = asset
            .and_then(|id| self.transcode_state(id))
            .is_some_and(|state| state == TranscodeState::Untranscoded);
        let idle = !self.build_job.is_running() && !self.transcode_job.is_running();
        if ui
            .menu_item_enabled(untranscoded && idle, tl!("Transcode Now"))
            .clicked()
        {
            self.start_transcode_now(asset);
        }
        // Revert to Original: the asset's transcodes are taken out of the build's cache.
        let transcoded = asset
            .and_then(|id| self.transcode_state(id))
            .is_some_and(|state| state == TranscodeState::Transcoded);
        if ui
            .menu_item_enabled(transcoded && idle, tl!("Revert to Original"))
            .clicked()
            && let Some(id) = asset
        {
            self.revert_to_original(id);
        }
        // Locate Transcoded File ▸ DVD… / Blu-ray…: files transcoded elsewhere (or by an earlier build whose source
        // is gone) take the video's place in a build of that kind.
        let video = asset.filter(|id| self.is_video_asset(*id));
        crate::widgets::submenu(ui, tl!("Locate Transcoded File"), |ui| {
            for (kind, label) in [
                (disccraft_project::DiscKind::Dvd, tl!("DVD…")),
                (disccraft_project::DiscKind::BluRay, tl!("Blu-ray…")),
            ] {
                if ui.menu_item_enabled(video.is_some(), label).clicked()
                    && let Some(id) = video
                {
                    self.locate_transcoded(id, kind);
                }
            }
        });
    }

    /// The right-click menu of the flowchart's background (Encore: すべてのサムネールを表示 / 新規 ▸ / 読み込み ▸ /
    /// プレビュー).
    pub(crate) fn flow_background_menu(&mut self, ui: &mut Ui) {
        // Encore's order: すべて自動レイアウト, then 新規 / 読み込み, then プレビュー (without its shortcut).
        self.flow_thumbnails_item(ui);
        ui.divider();
        self.flow_auto_layout_all_item(ui);
        ui.divider();
        crate::widgets::submenu(ui, tl!("New"), |ui| self.new_items(ui, None, None));
        crate::widgets::submenu(ui, tl!("Import"), |ui| self.import_items(ui));
        ui.divider();
        self.flow_preview_item(ui);
    }

    /// The flowchart's own items of its panel menu (Encore: すべてのサムネールを表示 / すべて自動レイアウト / プレビュー,
    /// each after a separator).
    pub(crate) fn flow_panel_menu(&mut self, ui: &mut Ui) {
        self.flow_thumbnails_item(ui);
        ui.divider();
        self.flow_auto_layout_all_item(ui);
        ui.divider();
        self.flow_preview_item(ui);
    }

    /// すべてのサムネールを表示 (a check).
    fn flow_thumbnails_item(&mut self, ui: &mut Ui) {
        if crate::actions::menu_check(
            ui,
            crate::actions::Action::ShowAllThumbnails,
            self.flow_thumbnails,
        ) {
            self.toggle_flow_thumbnails();
        }
    }

    /// Encore の「すべて自動レイアウト」: 手で動かしたノードを、すべて自動の配置に戻す（動かしていなければ選べない）。
    fn flow_auto_layout_all_item(&mut self, ui: &mut Ui) {
        let moved = !self.session.project.flowchart.is_empty();
        let label = tl!("Auto Layout All").to_owned();
        if ui.menu_item_enabled(moved, label).clicked() {
            let _ = self.run_command("flowchart.arrange", serde_json::json!({}));
        }
    }

    /// プレビュー (without its shortcut, behind the check mark column).
    fn flow_preview_item(&mut self, ui: &mut Ui) {
        if ui.menu_item(tl!("Preview").to_owned()).clicked() {
            self.run_action(ui, crate::actions::Action::Preview);
        }
    }

    /// Encore の「自動レイアウト」: 手で動かしたノードを自動の配置に戻す（動かしていなければ選べない）。
    fn flow_auto_layout_item(&mut self, ui: &mut Ui, node: NodeId) {
        let key = crate::flowchart::node_key(node);
        let moved = self.session.project.flowchart.contains_key(&key);
        let label = tl!("Auto Layout").to_owned();
        if ui.menu_item_enabled(moved, label).clicked() {
            let _ = self.run_command("flowchart.arrange", serde_json::json!({ "node": key }));
        }
    }

    /// The right-click menu of a flowchart node (Encore: 開く / 自動レイアウト / ボタンを表示 / メニューを Photoshop
    /// で編集 / リンクの指定… / ここからプレビューする). The disc node gets 自動レイアウト and リンクの指定 (the
    /// first play).
    pub(crate) fn flow_node_menu(&mut self, ui: &mut Ui, node: NodeId) {
        let selection = node_selection(node);
        // Encore shows no shortcuts in this menu (a Craft menu lines its labels up behind the mark column).
        if selection != Selection::None {
            if ui.menu_item(tl!("Open")).clicked() {
                self.select(selection);
            }
            self.flow_auto_layout_item(ui, node);
            if ui.menu_item(tl!("Rename…")).clicked() {
                self.select(selection);
                self.start_rename();
            }
            if let Selection::Menu(id) = selection {
                // Encore の「ボタンを表示」: 外すとノードのボタンのポートを畳む。
                let shown = !self.flow_hidden_buttons.contains(&id);
                if crate::actions::menu_check_label(ui, tl!("Show Buttons").to_owned(), shown) {
                    if shown {
                        self.flow_hidden_buttons.push(id);
                    } else {
                        self.flow_hidden_buttons.retain(|menu| *menu != id);
                    }
                }
                ui.divider();
                let edit = crate::actions::Action::EditMenuInPhotoCraft.label();
                if ui.menu_item(edit).clicked() {
                    self.edit_menu_in_photocraft(id);
                }
            }
            ui.divider();
        }
        if selection == Selection::None {
            self.flow_auto_layout_item(ui, node);
            ui.divider();
        }
        // リンクの指定: ディスクはファーストプレイ、ほかはエンドアクション。
        let project = &self.session.project;
        let (current, targets) = match node {
            NodeId::FirstPlay => (
                project.settings.first_play.clone(),
                crate::menu_editor::link_targets(project, false),
            ),
            NodeId::Menu(id) => (
                project
                    .menu(id)
                    .map(|menu| menu.end_action.clone())
                    .unwrap_or(disccraft_project::Link::NotSet),
                crate::menu_editor::link_targets(project, true),
            ),
            NodeId::Timeline(id) => (
                project
                    .timeline(id)
                    .map(|timeline| timeline.end_action.clone())
                    .unwrap_or(disccraft_project::Link::NotSet),
                crate::menu_editor::link_targets(project, false),
            ),
            NodeId::Slideshow(id) => (
                project
                    .slideshow(id)
                    .map(|slideshow| slideshow.end_action.clone())
                    .unwrap_or(disccraft_project::Link::NotSet),
                crate::menu_editor::link_targets(project, false),
            ),
            NodeId::Playlist(id) => (
                project
                    .playlist(id)
                    .map(|playlist| playlist.end_action.clone())
                    .unwrap_or(disccraft_project::Link::NotSet),
                crate::menu_editor::link_targets(project, false),
            ),
            NodeId::ChapterPlaylist(id) => (
                project
                    .chapter_playlist(id)
                    .map(|playlist| playlist.end_action.clone())
                    .unwrap_or(disccraft_project::Link::NotSet),
                crate::menu_editor::link_targets(project, false),
            ),
        };
        let mut chosen = None;
        crate::widgets::submenu(ui, tl!("Specify Link"), |ui| {
            let port = if node == NodeId::FirstPlay {
                crate::flowchart::Port::FirstPlay
            } else {
                crate::flowchart::Port::EndAction(node)
            };
            chosen = self.link_menu(
                ui,
                &current,
                &targets,
                crate::properties::link_back_here(&port),
            );
            if chosen.is_some() {}
        });
        if let Some(link) = chosen {
            match node {
                NodeId::FirstPlay => self.set_first_play(&link),
                NodeId::Menu(id) => self.set_menu_end_action(id, &link),
                NodeId::Timeline(id) => self.set_end_action(id, &link),
                NodeId::Slideshow(id) => self.set_slideshow_end_action(id, &link),
                NodeId::Playlist(id) => self.set_playlist_end_action(id, &link),
                NodeId::ChapterPlaylist(id) => self.set_chapter_playlist_end_action(id, &link),
            }
        }
        if selection == Selection::None {
            return;
        }
        ui.divider();
        self.first_play_items(ui, selection, true);
        ui.divider();
        if ui.menu_item(tl!("Clear")).clicked() {
            self.remove_object(selection);
        }
        ui.divider();
        if ui.menu_item(tl!("Preview from Here")).clicked() {
            self.preview_from(selection);
        }
    }

    /// The right-click menu of a row of the Menus or Timelines panel, as Encore has it (M6.338): ファーストプレイに
    /// 設定 (を解除) / コピー / 消去 / 名前の変更… / (a menu: メニューを PhotoCraft で編集) / 開く / ここからプレビューする.
    pub(crate) fn tab_item_menu(&mut self, ui: &mut Ui, selection: Selection) {
        self.first_play_items(ui, selection, false);
        ui.divider();
        if ui.menu_item(tl!("Copy")).clicked() {
            self.copy_item(ui.ctx(), selection);
        }
        if ui.menu_item(tl!("Clear")).clicked() {
            self.remove_object(selection);
        }
        if ui.menu_item(tl!("Rename…")).clicked() {
            self.select(selection);
            self.start_rename();
        }
        ui.divider();
        if let Selection::Menu(id) = selection
            && crate::actions::menu_item(ui, crate::actions::Action::EditMenuInPhotoCraft, true)
        {
            self.edit_menu_in_photocraft(id);
        }
        if ui.menu_item(tl!("Open")).clicked() {
            self.select(selection);
        }
        ui.divider();
        if ui.menu_item(tl!("Preview from Here")).clicked() {
            self.preview_from(selection);
        }
    }

    /// The right-click menu of a button in the Menus panel's lower table (Encore, M6.338): 消去 / メニュービューアで
    /// 開く / リンクを開く / ここからプレビューする (the menu with that button selected).
    pub(crate) fn tab_button_menu(
        &mut self,
        ui: &mut Ui,
        menu: disccraft_project::MenuId,
        index: usize,
    ) {
        if ui.menu_item(tl!("Clear")).clicked() {
            self.select_only_button(menu, index);
            self.remove_selected_buttons();
        }
        ui.divider();
        if ui.menu_item(tl!("Open in Menu Viewer")).clicked() {
            self.select_only_button(menu, index);
            self.show_panel(crate::workspace::Panel::MenuViewer);
        }
        let link = self
            .session
            .project
            .menu(menu)
            .and_then(|found| found.buttons.get(index))
            .map(|button| button.link.clone())
            .filter(|link| link_to_item(link).is_some());
        if ui
            .menu_item_enabled(link.is_some(), tl!("Open Link"))
            .clicked()
            && let Some(link) = link
        {
            self.follow_link(ui.ctx(), &link);
        }
        ui.divider();
        if ui.menu_item(tl!("Preview from Here")).clicked() {
            self.preview_from_button(menu, index);
        }
    }

    /// The right-click menu of a chapter in the Timelines panel's lower table (Encore, M6.338): 消去 / 開く /
    /// ここからプレビューする (the title from that chapter). The first chapter cannot be removed.
    pub(crate) fn tab_chapter_menu(&mut self, ui: &mut Ui, timeline: TimelineId, chapter: usize) {
        if ui.menu_item_enabled(chapter > 0, tl!("Clear")).clicked() {
            let _ = self.run_command(
                "timeline.removeChapter",
                serde_json::json!({"timeline": timeline.0, "chapter": chapter}),
            );
        }
        ui.divider();
        if ui.menu_item(tl!("Open")).clicked() {
            self.open_chapter(ui.ctx(), timeline, chapter);
        }
        ui.divider();
        if ui.menu_item(tl!("Preview from Here")).clicked() {
            self.chapter_focus = Some((timeline, chapter));
            self.preview_from(Selection::Timeline(timeline));
        }
    }

    /// Opens a chapter: its timeline in the Timeline viewer with the playhead on it, and its sheet in the
    /// properties.
    pub(crate) fn open_chapter(&mut self, ctx: &Context, timeline: TimelineId, chapter: usize) {
        let Some(time) = self
            .session
            .project
            .timeline(timeline)
            .and_then(|found| found.chapters.get(chapter))
            .map(|point| point.time.seconds())
        else {
            return;
        };
        self.focus_chapter(timeline, Some(chapter));
        crate::timeline_view::set_selected_chapter(ctx, timeline, Some(chapter));
        crate::timeline_view::set_playhead_seconds(ctx, timeline, time);
        self.show_panel(crate::workspace::Panel::TimelineViewer);
    }

    /// Encore's リンクを開く: what a link leads to, opened (a chapter of a timeline, a menu with its button, a
    /// slideshow, a playlist or a chapter playlist).
    pub(crate) fn follow_link(&mut self, ctx: &Context, link: &disccraft_project::Link) {
        match link {
            disccraft_project::Link::Timeline { id, chapter } => {
                self.open_chapter(ctx, *id, usize::try_from(*chapter).unwrap_or(0));
            }
            disccraft_project::Link::Menu { id, button } => {
                match button.and_then(|button| usize::try_from(button).ok()) {
                    Some(index) => self.select_only_button(*id, index),
                    None => self.select(Selection::Menu(*id)),
                }
                self.show_panel(crate::workspace::Panel::MenuViewer);
            }
            other => {
                if let Some(selection) = link_to_item(other) {
                    self.select(selection);
                }
            }
        }
    }

    /// 「フォルダーへ移動 ▸」: プロジェクトのルートと各フォルダー（今いる所には印）。
    fn move_to_folder_items(&mut self, ui: &mut Ui, selection: Selection) {
        let Some(item) = crate::project_panel::selection_item_id(selection) else {
            return;
        };
        let current = self.session.project.folder_of(item);
        let folders: Vec<(u64, String)> = self
            .session
            .project
            .folders
            .values()
            .map(|folder| {
                (
                    folder.id,
                    crate::project_panel::folder_path(&self.session.project, folder.id),
                )
            })
            .collect();
        crate::widgets::submenu(ui, tl!("Move to Folder"), |ui| {
            let mut target: Option<Option<u64>> = None;
            if ui
                .menu_check(current.is_none(), tl!("Project root"))
                .clicked()
            {
                target = Some(None);
            }
            for (id, name) in &folders {
                if ui.menu_check(current == Some(*id), name).clicked() {
                    target = Some(Some(*id));
                }
            }
            if let Some(folder) = target {
                let _ = self.run_command(
                    "project.moveToFolder",
                    serde_json::json!({ "id": item, "folder": folder }),
                );
            }
        });
    }

    /// 「ファーストプレイに設定」（ファーストプレイの項目では「ファーストプレイを解除」。Encore と同じ）。
    /// ファーストプレイに設定 / を解除 (`indent`: behind the check mark column, in a menu that has one).
    fn first_play_items(&mut self, ui: &mut Ui, selection: Selection, indent: bool) {
        let link = selection_node(selection).and_then(link_to);
        let is_first_play = link
            .as_ref()
            .is_some_and(|link| same_target(link, &self.session.project.settings.first_play));
        let _ = indent;
        if is_first_play {
            if ui.menu_item(tl!("Clear First Play")).clicked() {
                self.set_first_play(&disccraft_project::Link::NotSet);
            }
        } else if ui
            .menu_item_enabled(link.is_some(), tl!("Set as First Play"))
            .clicked()
            && let Some(link) = link
        {
            self.set_first_play(&link);
        }
    }

    /// 読み込み ▸ の項目（Encore のプロジェクトパネル・フローチャート: アセット… / メニュー… / ポップアップメニュー…）。
    fn import_items(&mut self, ui: &mut Ui) {
        if ui.menu_item(tl!("Asset…")).clicked() {
            self.import_assets();
        }
        if ui.menu_item(tl!("Menu…")).clicked() {
            self.import_menu_file(crate::menu_commands::MenuImport::Menu);
        }
        if ui.menu_item(tl!("Pop-up Menu…")).clicked() {
            self.import_menu_file(crate::menu_commands::MenuImport::Popup);
        }
        if ui.menu_item(tl!("Timeline…")).clicked() {
            self.import_timeline_files();
        }
        if ui.menu_item(tl!("Slideshow…")).clicked() {
            self.import_slideshow_files();
        }
    }

    /// The right-click menu of an empty part of the Project panel (Encore: 読み込み ▸ / 新規 ▸ / 切り取り / コピー /
    /// 貼り付け / 消去).
    pub(crate) fn project_background_menu(&mut self, ui: &mut Ui) {
        crate::widgets::submenu(ui, tl!("Import"), |ui| self.import_items(ui));
        ui.divider();
        crate::widgets::submenu(ui, tl!("New"), |ui| self.new_items(ui, None, None));
        // Encore: 切り取り / コピー / 貼り付け / 消去 follow, all grey where nothing is chosen.
        ui.divider();
        for label in [tl!("Cut"), tl!("Copy")] {
            let _ = ui.menu_item_enabled(false, label);
        }
        self.paste_item(ui);
        let _ = ui.menu_item_enabled(false, tl!("Clear"));
    }

    /// 貼り付け: コピーしてある項目（メニュー、タイムライン、スライドショー、再生リスト、チャプター再生リスト）の
    /// 複製を作って選ぶ。コピーした項目がもうなければ灰色。
    fn paste_item(&mut self, ui: &mut Ui) {
        let copied = self.copyable_item(self.project_clipboard).is_some();
        if ui.menu_item_enabled(copied, tl!("Paste")).clicked() {
            self.duplicate_item(self.project_clipboard);
        }
    }

    /// Copy of a Project panel item: it is what Paste then makes a copy of. Its name goes to the system clipboard,
    /// which also makes Ctrl+V reach DiscCraft (the system sends no paste without text to paste).
    pub(crate) fn copy_item(&mut self, ctx: &Context, selection: Selection) {
        self.project_clipboard = selection;
        // What was copied last is what Paste makes.
        self.button_clipboard.buttons.clear();
        let project = &self.session.project;
        let name = match selection {
            Selection::Timeline(id) => project.timeline(id).map(|item| item.name.clone()),
            Selection::Menu(id) => project.menu(id).map(|item| item.name.clone()),
            Selection::Slideshow(id) => project.slideshows.get(&id).map(|item| item.name.clone()),
            Selection::Playlist(id) => project.playlists.get(&id).map(|item| item.name.clone()),
            Selection::ChapterPlaylist(id) => project
                .chapter_playlists
                .get(&id)
                .map(|item| item.name.clone()),
            Selection::None | Selection::Asset(_) => None,
        };
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            ctx.copy_text(name);
        }
    }

    /// The kind and id `project.duplicate` takes for `selection`, when it is an item that can be copied and is
    /// still there (a menu, a timeline, a slideshow, a playlist or a chapter playlist; not an asset).
    pub(crate) fn copyable_item(&self, selection: Selection) -> Option<(&'static str, u64)> {
        let project = &self.session.project;
        match selection {
            Selection::Timeline(id) => project.timeline(id).is_some().then_some(("timeline", id.0)),
            Selection::Menu(id) => project.menu(id).is_some().then_some(("menu", id.0)),
            Selection::Slideshow(id) => project
                .slideshows
                .contains_key(&id)
                .then_some(("slideshow", id)),
            Selection::Playlist(id) => project
                .playlists
                .contains_key(&id)
                .then_some(("playlist", id)),
            Selection::ChapterPlaylist(id) => project
                .chapter_playlists
                .contains_key(&id)
                .then_some(("chapterPlaylist", id)),
            Selection::None | Selection::Asset(_) => None,
        }
    }

    /// Makes a copy of the item `selection` names and selects it (Encore: Paste after Copy, or Duplicate, in the
    /// Project panel).
    pub(crate) fn duplicate_item(&mut self, selection: Selection) {
        let Some((kind, id)) = self.copyable_item(selection) else {
            return;
        };
        let made = self
            .run_command(
                "project.duplicate",
                serde_json::json!({ "kind": kind, "id": id }),
            )
            .and_then(|value| value.get("id").and_then(serde_json::Value::as_u64));
        if let Some(copy) = made {
            self.select(match kind {
                "timeline" => Selection::Timeline(TimelineId(copy)),
                "menu" => Selection::Menu(disccraft_project::MenuId(copy)),
                "slideshow" => Selection::Slideshow(copy),
                "playlist" => Selection::Playlist(copy),
                _ => Selection::ChapterPlaylist(copy),
            });
        }
    }

    /// The items of 新規 ▸ (the Project panel's right-click menus and its New button): Menu, Timeline, Slideshow,
    /// Playlist, Chapter Playlist, Folder. A timeline needs a video: the chosen video asset, or one picked from the
    /// list. A chapter playlist needs a timeline: the right-clicked one, or one picked from the list.
    pub(crate) fn new_items(
        &mut self,
        ui: &mut Ui,
        asset: Option<disccraft_project::AssetId>,
        timeline: Option<TimelineId>,
    ) {
        // Encore の並び: フォルダーが先頭。
        if ui.menu_item(tl!("Folder")).clicked() {
            self.create_folder(self.new_item_folder);
        }
        if ui.menu_item(tl!("Menu")).clicked() {
            self.create_menu();
        }
        let videos: Vec<(disccraft_project::AssetId, String)> = self
            .session
            .project
            .assets
            .values()
            .filter(|asset| asset.kind == disccraft_project::AssetKind::Video)
            .map(|asset| (asset.id, asset.name.clone()))
            .collect();
        let chosen_video = asset.filter(|id| videos.iter().any(|(video, _)| video == id));
        match chosen_video {
            Some(video) => {
                if ui.menu_item(tl!("Timeline")).clicked() {
                    self.create_timeline(video);
                }
            }
            // M6.579: with no video chosen, an empty timeline (Encore), to drag videos onto.
            None => {
                if ui.menu_item(tl!("Timeline")).clicked() {
                    self.create_empty_timeline();
                }
            }
        }
        if ui.menu_item(tl!("Slideshow")).clicked() {
            self.create_slideshow();
        }
        if ui.menu_item(tl!("Playlist")).clicked() {
            self.create_playlist();
        }
        self.new_chapter_playlist_item(ui, timeline);
    }

    /// 新規 ▸ チャプター再生リスト: マスターになるタイムライン（右クリックしたもの、または一覧から）。
    pub(crate) fn new_chapter_playlist_item(&mut self, ui: &mut Ui, timeline: Option<TimelineId>) {
        let timelines: Vec<(TimelineId, String)> = self
            .session
            .project
            .timelines
            .values()
            .map(|timeline| (timeline.id, timeline.name.clone()))
            .collect();
        match timeline.filter(|id| timelines.iter().any(|(timeline, _)| timeline == id)) {
            Some(timeline) => {
                if ui.menu_item(tl!("Chapter Playlist")).clicked() {
                    self.create_chapter_playlist(timeline);
                }
            }
            None if timelines.is_empty() => {
                let _ = ui
                    .menu_item_enabled(false, tl!("Chapter Playlist"))
                    .disabled_tip(tl!("Create a timeline first"));
            }
            None => {
                crate::widgets::submenu(ui, tl!("Chapter Playlist"), |ui| {
                    ui.label(tl!("Master timeline:"));
                    for (timeline, name) in &timelines {
                        if ui.menu_item(name).clicked() {
                            self.create_chapter_playlist(*timeline);
                        }
                    }
                });
            }
        }
    }

    /// Show a file in the system's file manager (Explorer selects it; elsewhere its folder opens).
    pub(crate) fn reveal_in_file_manager(&mut self, path: &std::path::Path) {
        if !crate::sandbox::allows("show a file in the file manager") {
            return;
        }
        #[cfg(windows)]
        let result = std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn();
        #[cfg(target_os = "macos")]
        let result = std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn();
        #[cfg(not(any(windows, target_os = "macos")))]
        let result = disccraft_platform::open_with_default_app(path.parent().unwrap_or(path));
        if let Err(error) = result {
            self.status = error.to_string();
        }
    }

    /// 「一定間隔でチャプターポイントを追加」ダイアログ（開いているときだけ描く）。
    pub(crate) fn chapter_interval_dialog(&mut self, ui: &mut Ui) {
        let Some(mut state) = self.chapter_interval else {
            return;
        };

        let answer =
            crate::widgets::dialog("chapter_interval", tl!("Add Chapter Points at Interval"))
                .button(tl!("OK"), DialogRole::Accept)
                .button(tl!("Cancel"), DialogRole::Cancel)
                .show(ui, |ui| {
                    ui.set_width(320.0);
                    ui.horizontal(|ui| {
                        ui.label(tl!("Interval:"));
                        ui.add(
                            crate::widgets::Number::new(&mut state.minutes)
                                .range(0.5..=120.0)
                                .speed(0.5)
                                .suffix(tl!(" min")),
                        );
                    });
                    let count = interval_times(state.duration, state.minutes).len();
                    ui.small(tl!(
                        "Chapter points are added at every interval from the start."
                    ));
                    ui.label(tlf!("{count} chapter points will be added.", count = count));
                });

        match answer.accepted() {
            Some(true) => {
                self.chapter_interval = None;
                self.add_chapters_at_interval(state);
            }
            Some(false) => self.chapter_interval = None,
            None => self.chapter_interval = Some(state),
        }
    }

    /// 間隔ごとにチャプターポイントを足す（既にある時刻は飛ばす）。
    fn add_chapters_at_interval(&mut self, state: ChapterInterval) {
        let existing: Vec<i64> = self
            .session
            .project
            .timeline(state.timeline)
            .map(|timeline| {
                timeline
                    .chapters
                    .iter()
                    .map(|chapter| chapter.time.0)
                    .collect()
            })
            .unwrap_or_default();

        // M6.992: what is said of a chapter that players start earlier stays to be read.
        let mut early = None;
        for seconds in interval_times(state.duration, state.minutes) {
            let ticks = crate::timeline_view::seconds_to_ticks(seconds);
            if existing.contains(&ticks) {
                continue;
            }
            let added = self.run_command(
                "timeline.addChapter",
                serde_json::json!({ "timeline": state.timeline.0, "time": ticks }),
            );
            if added.is_some_and(|added| added.get("playsFrom").is_some()) {
                early = Some(self.status.clone());
            }
        }
        if let Some(early) = early {
            self.status = early;
        }
    }
}

/// 選択をフローチャートのノードにする（ファーストプレイにできるものだけ）。
pub(crate) fn selection_node(selection: Selection) -> Option<NodeId> {
    match selection {
        Selection::Timeline(id) => Some(NodeId::Timeline(id)),
        Selection::Menu(id) => Some(NodeId::Menu(id)),
        Selection::Slideshow(id) => Some(NodeId::Slideshow(id)),
        Selection::Playlist(id) => Some(NodeId::Playlist(id)),
        Selection::ChapterPlaylist(id) => Some(NodeId::ChapterPlaylist(id)),
        Selection::Asset(_) | Selection::None => None,
    }
}

/// フローチャートのノードを選択にする。
pub(crate) fn node_selection(node: NodeId) -> Selection {
    match node {
        NodeId::FirstPlay => Selection::None,
        NodeId::Menu(id) => Selection::Menu(id),
        NodeId::Timeline(id) => Selection::Timeline(id),
        NodeId::Slideshow(id) => Selection::Slideshow(id),
        NodeId::Playlist(id) => Selection::Playlist(id),
        NodeId::ChapterPlaylist(id) => Selection::ChapterPlaylist(id),
    }
}

/// 長さ `duration` 秒のタイムラインに `minutes` 分ごとに打つ時刻（0 秒は含めない。最大 99 個）。
pub(crate) fn interval_times(duration: f64, minutes: f64) -> Vec<f64> {
    let step = minutes * 60.0;
    if !duration.is_finite() || !step.is_finite() || step <= 0.0 {
        return Vec::new();
    }

    let mut times = Vec::new();
    let mut time = step;
    while time < duration && times.len() < 99 {
        times.push(time);
        time += step;
    }
    times
}

/// The item a link leads to, as a selection (`None` for stop, the last menu, or no link).
pub(crate) fn link_to_item(link: &disccraft_project::Link) -> Option<Selection> {
    use disccraft_project::Link;
    match link {
        Link::Timeline { id, .. } => Some(Selection::Timeline(*id)),
        Link::Menu { id, .. } => Some(Selection::Menu(*id)),
        Link::Slideshow { id } => Some(Selection::Slideshow(*id)),
        Link::Playlist { id } => Some(Selection::Playlist(*id)),
        Link::ChapterPlaylist { id } => Some(Selection::ChapterPlaylist(*id)),
        Link::NotSet | Link::Stop | Link::LastMenu | Link::Resume => None,
    }
}

/// Whether two links go to the same place (a menu link with or without a button counts as the menu).
fn same_target(a: &disccraft_project::Link, b: &disccraft_project::Link) -> bool {
    use disccraft_project::Link;
    match (a, b) {
        (Link::Menu { id: x, .. }, Link::Menu { id: y, .. }) => x == y,
        (Link::Timeline { id: x, .. }, Link::Timeline { id: y, .. }) => x == y,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::interval_times;

    /// M6.622: the right-click menus of the lower tables (Encore's, M6.338): a button's in the Menus panel opens its
    /// link (the timeline at its chapter) and the button in the Menu Viewer, and clears it; a chapter's in the
    /// Timelines panel opens it and clears it (not the first).
    #[test]
    fn the_lower_tables_right_click_menus_open_and_clear() {
        #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
        use crate::app::Selection;
        use crate::i18n::tl;
        use crate::workspace::Panel;
        use disccraft_project::{MenuId, TimelineId};
        use serde_json::json;
        let mut window = crate::ui_test::Window::new();
        let made = window.run("timeline.create", json!({ "name": "Feature" }));
        let timeline = TimelineId(made["timeline"].as_u64().unwrap());
        let _ = window.run(
            "timeline.renameChapter",
            json!({ "timeline": timeline.0, "chapter": 0, "name": "Opening Scene" }),
        );
        let made = window.run("menu.create", json!({ "name": "Main" }));
        let menu = MenuId(made["menu"].as_u64().unwrap());
        let _ = window.run(
            "menu.addButton",
            json!({ "menu": menu.0, "label": "Play Feature", "target": { "timeline": timeline.0, "chapter": 0 } }),
        );
        let _ = window.run(
            "menu.addButton",
            json!({ "menu": menu.0, "label": "Spare Button" }),
        );

        window.app.select(Selection::Menu(menu));
        window.app.show_panel(Panel::Menus);
        let _ = window.settle();
        let _ = window.right_click("Play Feature");
        let _ = window.click(tl!("Open Link"));
        assert_eq!(window.app.chapter_focus.map(|(id, _)| id), Some(timeline));

        window.app.select(Selection::Menu(menu));
        window.app.show_panel(Panel::Menus);
        let _ = window.settle();
        let _ = window.right_click("Spare Button");
        let _ = window.click(tl!("Open in Menu Viewer"));
        let spare = window.app.session.project.menu(menu).unwrap().buttons.len() - 1;
        assert_eq!(window.app.selection, Selection::Menu(menu));
        assert_eq!(window.app.selected_buttons, vec![spare]);

        window.app.show_panel(Panel::Menus);
        let _ = window.settle();
        let _ = window.right_click_first("Spare Button");
        let _ = window.click(tl!("Clear"));
        let labels: Vec<String> = window
            .app
            .session
            .project
            .menu(menu)
            .unwrap()
            .buttons
            .iter()
            .map(|button| button.label.clone())
            .collect();
        assert!(!labels.contains(&"Spare Button".to_owned()), "{labels:?}");

        window.app.select(Selection::Timeline(timeline));
        window.app.show_panel(Panel::Timelines);
        let _ = window.settle();
        let _ = window.right_click("Opening Scene");
        let _ = window.click(tl!("Open"));
        assert_eq!(window.app.chapter_focus.map(|(id, _)| id), Some(timeline));
    }

    #[test]
    fn interval_times_skip_the_start_and_end() {
        assert_eq!(interval_times(600.0, 5.0), vec![300.0]);
        assert_eq!(interval_times(601.0, 5.0), vec![300.0, 600.0]);
        assert!(interval_times(60.0, 5.0).is_empty());
        assert!(interval_times(f64::NAN, 5.0).is_empty());
        assert!(interval_times(600.0, 0.0).is_empty());
    }

    /// M6.338: リンクを開く opens what the link leads to; stop and the last menu have nothing to open.
    #[test]
    fn a_link_leads_to_its_item() {
        use crate::app::Selection;
        use disccraft_project::{Link, MenuId, TimelineId};
        let timeline = Link::Timeline {
            id: TimelineId(3),
            chapter: 2,
        };
        assert!(super::link_to_item(&timeline) == Some(Selection::Timeline(TimelineId(3))));
        let menu = Link::Menu {
            id: MenuId(4),
            button: Some(1),
        };
        assert!(super::link_to_item(&menu) == Some(Selection::Menu(MenuId(4))));
        for nothing in [Link::Stop, Link::LastMenu, Link::NotSet] {
            assert!(super::link_to_item(&nothing).is_none());
        }
    }

    #[test]
    fn interval_times_are_bounded() {
        assert_eq!(interval_times(1.0e9, 0.5).len(), 99);
    }
}
