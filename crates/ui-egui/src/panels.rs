use crate::app::{DiscCraftApp, Selection};
use crate::i18n::{tl, tlf};
use crate::menu_editor::link_label;
use crate::widgets::CraftWidgets as _;
use crate::widgets::DialogAnswer;
use craft_ui::sections::DialogRole;

use disccraft_project::{AssetId, AssetKind, MenuId};

use egui::{self, Ui};

impl DiscCraftApp {
    /// フローチャートとリンク一覧。
    pub(crate) fn flowchart_panel(&mut self, ui: &mut Ui) {
        self.flowchart_view(ui);
        ui.divider();
        let _ = crate::widgets::fold(ui, "link_list", tl!("Link list"), (false, None), |ui| {
            self.link_overview(ui);
        });
    }

    pub(crate) fn rename_field(&mut self, ui: &mut Ui) {
        let Some(key) = self.selection_key() else {
            return;
        };

        let current = self.name_of(self.selection).unwrap_or_default();

        // 選択項目が変わったとき、何も打っていないときに入力欄を同期する（入力中の文字を消さない）。M6.595: 取り消しなどで
        // 名前が変わったら欄もそれを見せる（今までは古い名前のままで、次の確定がそれを書き戻した）。
        let typing = matches!(&self.pending_text, Some(crate::app::PendingText::Name { item, .. }) if *item == self.selection);
        if self.rename_key != Some(key) || !typing {
            self.rename_key = Some(key);
            self.rename_value.clone_from(&current);
        }

        // Encore: the name field runs to the panel's right edge (M6.464).
        let width = (ui.available_width() - 8.0).max(200.0);
        let response = crate::widgets::Text::singleline(&mut self.rename_value)
            .label(tl!("Name:"))
            .desired_width(width)
            .request_focus(self.focus_rename)
            .edit_target(key)
            .show(ui);
        if response.has_focus() {
            self.focus_rename = false;
        }

        // M6.593: Enter, Tab or a click elsewhere (a name typed and left with a click was lost).
        let committed = response.committed();

        if committed && self.rename_value.trim() != current.trim() {
            let name = self.rename_value.clone();
            self.rename_selection(&name);
        }
        // M6.593: what is typed is kept with its item until it is committed, so a click that selects something
        // else before this field commits it does not lose it.
        let item = self.selection;
        let for_this = |pending: &Option<crate::app::PendingText>| matches!(pending, Some(crate::app::PendingText::Name { item: typed, .. }) if *typed == item);
        if !committed && response.has_focus() && self.rename_value != current {
            self.pending_text = Some(crate::app::PendingText::Name {
                item,
                text: self.rename_value.clone(),
            });
        } else if for_this(&self.pending_text) {
            self.pending_text = None;
        }
    }

    /// The name of a Project item (the Name row's text).
    pub(crate) fn name_of(&self, item: Selection) -> Option<String> {
        let project = &self.session.project;

        match item {
            Selection::Asset(id) => project.assets.get(&id).map(|asset| asset.name.clone()),
            Selection::Timeline(id) => project.timeline(id).map(|timeline| timeline.name.clone()),
            Selection::Menu(id) => project.menu(id).map(|menu| menu.name.clone()),
            Selection::Slideshow(id) => project.slideshow(id).map(|show| show.name.clone()),
            Selection::Playlist(id) => project.playlist(id).map(|list| list.name.clone()),
            Selection::ChapterPlaylist(id) => {
                project.chapter_playlist(id).map(|list| list.name.clone())
            }
            Selection::None => None,
        }
    }

    /// 「再生リストの名前」ダイアログ（Encore の 新規 ▸ 再生リスト…）: 名前を入れて OK（Enter）で作る。
    pub(crate) fn playlist_name_window(&mut self, ui: &mut Ui) {
        let Some(mut name) = self.playlist_name_dialog.clone() else {
            return;
        };
        let mut submitted = false;
        let answer = crate::widgets::dialog("playlist_name_dialog", tl!("Playlist Name"))
            .button(tl!("OK"), DialogRole::Accept)
            .button(tl!("Cancel"), DialogRole::Cancel)
            .show(ui, |ui| {
                ui.label(tl!("Enter a name for the playlist:"));
                let field = crate::widgets::Text::singleline(&mut name)
                    .label(tl!("Playlist Name"))
                    .desired_width(300.0)
                    .focus_when_none()
                    .show(ui);
                submitted |= field.submitted();
            });
        let done = match answer {
            DialogAnswer::Picked(0) => Some(true),
            DialogAnswer::Picked(_) | DialogAnswer::Closed => Some(false),
            DialogAnswer::Open => submitted.then_some(true),
        };
        match done {
            Some(true) => {
                self.playlist_name_dialog = None;
                self.create_playlist_named(&name);
            }
            Some(false) => self.playlist_name_dialog = None,
            None => self.playlist_name_dialog = Some(name),
        }
    }

    /// リンクの総覧。フローチャート実装までの代替表示。
    fn link_overview(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            let project = &self.session.project;

            ui.label(tlf!(
                "First play: {target}",
                target = link_label(project, &project.settings.first_play)
            ));

            let menus: Vec<(MenuId, String, Vec<(String, String)>)> = project
                .menus
                .iter()
                .map(|(id, menu)| {
                    let buttons = menu
                        .buttons
                        .iter()
                        .map(|button| {
                            (
                                if button.label.is_empty() {
                                    tl!("(unnamed)").to_string()
                                } else {
                                    button.label.clone()
                                },
                                link_label(project, &button.link),
                            )
                        })
                        .collect();

                    (*id, menu.name.clone(), buttons)
                })
                .collect();

            for (_, name, buttons) in menus {
                ui.strong(tlf!("Menu: {name}", name = name));

                for (label, target) in buttons {
                    ui.label(format!("  {label} → {target}"));
                }
            }

            let timelines: Vec<(String, String)> = project
                .timelines
                .values()
                .map(|timeline| {
                    (
                        timeline.name.clone(),
                        link_label(project, &timeline.end_action),
                    )
                })
                .collect();

            for (name, target) in timelines {
                ui.label(tlf!(
                    "Timeline: {name} → end action: {target}",
                    name = name,
                    target = target
                ));
            }
        });
    }

    pub(crate) fn image_assets(&self) -> Vec<(AssetId, String)> {
        self.session
            .project
            .assets
            .iter()
            .filter(|(_, asset)| asset.kind == AssetKind::Image)
            .map(|(id, asset)| (*id, asset.name.clone()))
            .collect()
    }

    pub(crate) fn asset_name(&self, id: AssetId) -> String {
        self.session
            .project
            .assets
            .get(&id)
            .map(|asset| asset.name.clone())
            .unwrap_or_else(|| tl!("Unknown").to_string())
    }
}
