//! メニューのボタンの編集: 複数選択、切り取り / コピー / 貼り付け / 複製、すべてを選択、矢印キーでの移動、
//! オブジェクト ▸ 整列 / 均等配置（[docs/ui-parity.md](../../../docs/ui-parity.md) §3.1）。
//!
//! どの操作も engine のコマンド 1 回で、1 回の取り消しになる。

use crate::DiscCraftApp;
use crate::app::Selection;
use crate::i18n::tl;

use disccraft_project::{
    Align, Arrange, Axis, Link, Menu, MenuId, Project, Rect, arranged_order, bounds, frame_size,
    free_offset, moved_order,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Shift を押しながら矢印キーで動かす量（押さないときは 1）。
const BIG_NUDGE: i32 = 10;

/// クリップボードに置くボタン（`menu.pasteButtons` の要素と同じ形）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct ClipButton {
    /// ボタンテキスト。
    pub(crate) label: String,
    /// 位置と大きさ。
    pub(crate) rect: Rect,
    /// リンク。
    #[serde(default)]
    pub(crate) target: Link,
    /// 自動アクティベート。
    #[serde(default, rename = "autoActivate")]
    pub(crate) auto_activate: bool,
    /// The whole button as it was copied (M6.579): its effects, text format, shadow, subpicture, video thumbnail,
    /// PSD button set and the rest go with it, as Encore's copy of a button set does. Left out by the copies of
    /// versions before, which pasted only the four fields above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) button: Option<Box<disccraft_project::Button>>,
}

/// Buttons copied, and the project they are from. システムのクリップボードには、この JSON を書く。別の DiscCraft の
/// ウィンドウにも貼り付けられる。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Clip {
    /// The buttons.
    #[serde(rename = "disccraftButtons")]
    pub(crate) buttons: Vec<ClipButton>,
    /// The project copied from (the DiscCraft and the document in it); empty from the versions before.
    #[serde(default)]
    document: String,
    /// What the buttons' links and transitions go to: the names of the items and the files, by kind and number
    /// (`timeline 2`). Another project's items have the same numbers.
    #[serde(default)]
    items: BTreeMap<String, String>,
}

impl Clip {
    /// The buttons as `project` (the document `document`) takes them, and whether a link or a transition was left
    /// out. One copied in another project goes where it went only when the item of that number has the same name here
    /// too (the project opened again, a copy of it): else the next project's button played whatever had the number
    /// (M6.1061).
    fn for_project(&self, project: &Project, document: &str) -> (Vec<ClipButton>, bool) {
        if self.document == document {
            return (self.buttons.clone(), false);
        }
        let mut left_out = false;
        let mut holds = |item: Option<(String, String)>, refers: bool| {
            let same =
                !refers || item.is_some_and(|(key, name)| self.items.get(&key) == Some(&name));
            left_out |= !same;
            same
        };
        let mut buttons = self.buttons.clone();
        for copy in &mut buttons {
            if !holds(link_item(project, &copy.target), link_number(&copy.target)) {
                copy.target = Link::NotSet;
            }
            let Some(button) = copy.button.as_deref_mut() else {
                continue;
            };
            // (The button's own link is the copy's `target`.)
            button.link = copy.target.clone();
            if let Some(link) = &button.override_link
                && !holds(link_item(project, link), link_number(link))
            {
                button.override_link = None;
            }
            if let Some(asset) = button.transition
                && !holds(asset_item(project, asset), true)
            {
                button.transition = None;
            }
            // The layer of the PSD its menu was made from.
            button.psd_layer = None;
        }
        (buttons, left_out)
    }
}

/// Whether `link` goes to an item, by its number.
fn link_number(link: &Link) -> bool {
    match link {
        Link::NotSet | Link::Stop | Link::LastMenu | Link::Resume => false,
        Link::Timeline { .. }
        | Link::Menu { .. }
        | Link::Playlist { .. }
        | Link::ChapterPlaylist { .. }
        | Link::Slideshow { .. } => true,
    }
}

/// The item `link` goes to in `project`: its kind and number, and its name.
fn link_item(project: &Project, link: &Link) -> Option<(String, String)> {
    let (kind, id, name) = match link {
        Link::NotSet | Link::Stop | Link::LastMenu | Link::Resume => return None,
        Link::Timeline { id, .. } => ("timeline", id.0, &project.timeline(*id)?.name),
        Link::Menu { id, .. } => ("menu", id.0, &project.menu(*id)?.name),
        Link::Playlist { id } => ("playlist", *id, &project.playlists.get(id)?.name),
        Link::ChapterPlaylist { id } => {
            let list = project.chapter_playlists.get(id)?;
            ("chapter playlist", *id, &list.name)
        }
        Link::Slideshow { id } => ("slideshow", *id, &project.slideshows.get(id)?.name),
    };
    Some((format!("{kind} {id}"), name.clone()))
}

/// The asset `id` of `project`: its kind and number, and its file.
fn asset_item(project: &Project, id: disccraft_project::AssetId) -> Option<(String, String)> {
    let asset = project.assets.get(&id)?;
    Some((format!("asset {}", id.0), asset.path.clone()))
}

/// クリップボードの文字列が DiscCraft のボタンなら取り出す。
pub(crate) fn parse_clipboard(text: &str) -> Option<Clip> {
    serde_json::from_str::<Clip>(text)
        .ok()
        .filter(|clip| !clip.buttons.is_empty())
}

/// クリップボードに書く文字列。
pub(crate) fn clipboard_text(clip: &Clip) -> Option<String> {
    serde_json::to_string(clip).ok()
}

/// 貼り付ける位置。DVD のボタンは重ねられないので、元の位置がふさがっていればいちばん近い空いている場所に
/// まとめて置く（並びは崩さない）。置けるところがなければ `None`。
pub(crate) fn paste_positions(
    clip: &[ClipButton],
    existing: &[Rect],
    frame: (u16, u16),
) -> Option<Vec<ClipButton>> {
    let group: Vec<Rect> = clip.iter().map(|button| button.rect).collect();
    let (dx, dy) = free_offset(&group, existing, frame)?;
    let indexed: Vec<(usize, Rect)> = group.into_iter().enumerate().collect();
    let placed = moved(&indexed, dx, dy, frame);
    Some(
        clip.iter()
            .zip(placed)
            .map(|(button, (_, rect))| ClipButton {
                rect,
                ..button.clone()
            })
            .collect(),
    )
}

/// まとめて `dx`, `dy` だけ動かした矩形。全体が枠からはみ出す手前で止める（並びは崩さない）。
pub(crate) fn moved(
    rects: &[(usize, Rect)],
    dx: i32,
    dy: i32,
    frame: (u16, u16),
) -> Vec<(usize, Rect)> {
    let only: Vec<Rect> = rects.iter().map(|(_, rect)| *rect).collect();
    let Some(group) = bounds(&only) else {
        return Vec::new();
    };
    let dx = dx.clamp(
        -i32::from(group.x),
        (i32::from(frame.0) - i32::from(group.x) - i32::from(group.w)).max(0),
    );
    let dy = dy.clamp(
        -i32::from(group.y),
        (i32::from(frame.1) - i32::from(group.y) - i32::from(group.h)).max(0),
    );
    rects
        .iter()
        .map(|(index, rect)| {
            let x = u16::try_from(i32::from(rect.x).saturating_add(dx)).unwrap_or(rect.x);
            let y = u16::try_from(i32::from(rect.y).saturating_add(dy)).unwrap_or(rect.y);
            (*index, Rect { x, y, ..*rect })
        })
        .collect()
}

/// 選択を足し引きする。あれば外し、なければ加える（加えたものが主になる）。
pub(crate) fn toggled(selection: &[usize], index: usize) -> Vec<usize> {
    if selection.contains(&index) {
        selection
            .iter()
            .copied()
            .filter(|selected| *selected != index)
            .collect()
    } else {
        let mut out = selection.to_vec();
        out.push(index);
        out
    }
}

impl DiscCraftApp {
    /// 主に選んでいるボタン（最後に選んだもの）。プロパティパネルはこのボタンのシートを出す。
    pub(crate) fn primary_button(&self) -> Option<usize> {
        self.selected_buttons.last().copied()
    }

    /// `index` のボタンを選んでいるか。
    pub(crate) fn button_selected(&self, index: usize) -> bool {
        self.selected_buttons.contains(&index)
    }

    /// 編集の対象になるメニュー（メニュービューアが前面で、そのメニューを選んでいるとき）。
    pub(crate) fn edit_menu_target(&self) -> Option<MenuId> {
        match self.selection {
            Selection::Menu(id) if self.panel_front(crate::workspace::Panel::MenuViewer) => {
                Some(id)
            }
            _ => None,
        }
    }

    /// ボタンを 1 つだけ選ぶ。
    pub(crate) fn select_only_button(&mut self, menu: MenuId, index: usize) {
        self.set_button_selection(menu, vec![index]);
    }

    /// Shift / Ctrl を押しながらのクリック: 選択に加える、選んでいれば外す。
    pub(crate) fn toggle_button(&mut self, menu: MenuId, index: usize) {
        let selection = if self.selection == Selection::Menu(menu) {
            toggled(&self.selected_buttons, index)
        } else {
            vec![index]
        };
        self.set_button_selection(menu, selection);
    }

    /// メニューを選択にして、ボタンの選択を `indexes` にする（最後が主）。
    pub(crate) fn set_button_selection(&mut self, menu: MenuId, indexes: Vec<usize>) {
        // ビューアのメニューを選択にして、プロパティにボタンのシートを出す。select はボタンの選択を外す。
        self.select(Selection::Menu(menu));
        self.selected_buttons = indexes;
        if let Some(index) = self.primary_button() {
            let label = self
                .session
                .project
                .menu(menu)
                .and_then(|menu| menu.buttons.get(index))
                .map(|button| button.label.clone())
                .unwrap_or_default();
            self.button_label_menu = Some(menu);
            self.button_label_button = Some(index);
            self.button_label = label;
        }
    }

    /// 選んでいるボタン（番号順）を、クリップボードの形で。
    fn selected_clip(&self, menu: MenuId) -> Vec<ClipButton> {
        let Some(menu) = self.session.project.menu(menu) else {
            return Vec::new();
        };
        let mut indexes = self.selected_buttons.clone();
        indexes.sort_unstable();
        indexes
            .iter()
            .filter_map(|index| menu.buttons.get(*index))
            .map(|button| ClipButton {
                label: button.label.clone(),
                rect: button.rect,
                target: button.link.clone(),
                auto_activate: button.auto_activate,
                button: Some(Box::new(button.clone())),
            })
            .collect()
    }

    /// 編集 ▸ コピー。DiscCraft の中のクリップボードと、システムのクリップボード（JSON）の両方に置く。
    pub(crate) fn copy_buttons(&mut self, ctx: &egui::Context) -> bool {
        let Some(menu) = self.edit_menu_target() else {
            return false;
        };
        let buttons = self.selected_clip(menu);
        if buttons.is_empty() {
            return false;
        }
        let clip = self.clip_of(buttons);
        if let Some(text) = clipboard_text(&clip) {
            ctx.copy_text(text);
        }
        self.button_clipboard = clip;
        true
    }

    /// The project in the window as a [`Clip`] names it.
    fn clip_document(&self) -> String {
        format!("{}:{}", std::process::id(), self.session.document())
    }

    /// `buttons` with where they are from.
    fn clip_of(&self, buttons: Vec<ClipButton>) -> Clip {
        let project = &self.session.project;
        let items = buttons
            .iter()
            .flat_map(|copy| {
                let button = copy.button.as_deref();
                let links = std::iter::once(&copy.target)
                    .chain(button.and_then(|button| button.override_link.as_ref()));
                links
                    .filter_map(|link| link_item(project, link))
                    .chain(
                        button
                            .and_then(|button| button.transition)
                            .and_then(|asset| asset_item(project, asset)),
                    )
                    .collect::<Vec<_>>()
            })
            .collect();
        Clip {
            buttons,
            document: self.clip_document(),
            items,
        }
    }

    /// 編集 ▸ 切り取り。
    pub(crate) fn cut_buttons(&mut self, ctx: &egui::Context) {
        if self.copy_buttons(ctx) {
            self.remove_selected_buttons();
        }
    }

    /// 編集 ▸ 貼り付け。Ctrl+V でクリップボードに DiscCraft のボタンがあればそれを、なければ中のクリップボードを
    /// 貼る。貼ったボタンを選ぶ。
    pub(crate) fn paste_buttons(&mut self) {
        let pasted = self
            .pasted_text
            .take()
            .and_then(|text| parse_clipboard(&text));
        let clip = pasted.unwrap_or_else(|| self.button_clipboard.clone());
        if clip.buttons.is_empty() {
            return;
        }
        if let Some(menu) = self.edit_menu_target() {
            let (buttons, left_out) =
                clip.for_project(&self.session.project, &self.clip_document());
            if self.add_button_copies(menu, &buttons) && left_out {
                self.status =
                    tl!("Pasted from another project: the links to its items are not set here.")
                        .to_owned();
            }
        }
    }

    /// 編集 ▸ 複製。選んでいるボタンを少しずらして複製する。
    pub(crate) fn duplicate_buttons(&mut self) {
        let Some(menu) = self.edit_menu_target() else {
            return;
        };
        let clip = self.selected_clip(menu);
        if !clip.is_empty() {
            let _ = self.add_button_copies(menu, &clip);
        }
    }

    /// `clip` を `menu` の最後に足して、足したボタンを選ぶ。足したら `true`。
    fn add_button_copies(&mut self, menu: MenuId, clip: &[ClipButton]) -> bool {
        let existing: Vec<Rect> = self
            .session
            .project
            .menu(menu)
            .map(|menu| menu.buttons.iter().map(|button| button.rect).collect())
            .unwrap_or_default();
        let frame = frame_size(&self.session.project.settings);
        let Some(placed) = paste_positions(clip, &existing, frame) else {
            self.status = tl!("There is no room for the buttons on this menu").to_string();
            return false;
        };
        let added = self.run_command(
            "menu.pasteButtons",
            crate::gui_params::paste_buttons(menu.0, &placed),
        );
        self.explain_overlap();
        let indexes: Vec<usize> = added
            .as_ref()
            .and_then(|value| value.get("buttons"))
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(|value| {
                        value.as_u64().and_then(|index| usize::try_from(index).ok())
                    })
                    .collect()
            })
            .unwrap_or_default();
        let added = !indexes.is_empty();
        if added {
            self.set_button_selection(menu, indexes);
        }
        added
    }

    /// 編集 ▸ すべてを選択。
    pub(crate) fn select_all_buttons(&mut self) {
        let Some(menu) = self.edit_menu_target() else {
            return;
        };
        let count = self
            .session
            .project
            .menu(menu)
            .map_or(0, |menu| menu.buttons.len());
        if count > 0 {
            self.set_button_selection(menu, (0..count).collect());
        }
    }

    /// 編集 ▸ すべてを選択を解除。
    pub(crate) fn deselect_all_buttons(&mut self) {
        self.selected_buttons.clear();
    }

    /// 選んでいるボタンを消す（編集 ▸ 消去、切り取り、キャンバスの右クリック）。
    pub(crate) fn remove_selected_buttons(&mut self) {
        let Some(menu) = self.edit_menu_target() else {
            return;
        };
        if self.selected_buttons.is_empty() {
            return;
        }
        let indexes = std::mem::take(&mut self.selected_buttons);
        self.run_command(
            "menu.removeButtons",
            crate::gui_params::button_indexes(menu.0, &indexes),
        );
    }

    /// 動かしたボタンの位置を確定する（1 つなら `button.setRect`、いくつもなら `button.setRects`）。
    pub(crate) fn commit_button_rects(&mut self, menu: MenuId, rects: &[(usize, Rect)]) {
        match rects {
            [] => {}
            [(index, rect)] => self.set_button_rect(menu, *index, *rect),
            _ => {
                self.run_command(
                    "button.setRects",
                    crate::gui_params::set_button_rects(menu.0, rects),
                );
            }
        }
        self.explain_overlap();
    }

    /// ボタンを動かした / 広げた / 回した結果、メニューのボタンが重なったら（Encore と同じく重ねられる）、
    /// ステータスバーで知らせる。DVD はビルドの前に直す必要がある（プロジェクトをチェックの「重なったボタン」）。
    pub(crate) fn explain_overlap(&mut self) {
        let Selection::Menu(menu) = self.selection else {
            return;
        };
        if self
            .session
            .project
            .menu(menu)
            .is_some_and(disccraft_project::has_overlapping_buttons)
        {
            self.status =
                tl!("Buttons overlap: fix them before building a DVD (Check Project)").to_string();
        }
    }

    /// メニュービューアで、選んでいるボタンを矢印キーで動かす（Shift で 10 ピクセルずつ）。
    pub(crate) fn nudge_buttons(&mut self, ctx: &egui::Context, menu: &Menu, frame: (u16, u16)) {
        // M6.519: an open list or menu (a link field's) takes the arrow keys.
        if self.selected_buttons.is_empty()
            || ctx.egui_wants_keyboard_input()
            || egui::Popup::is_any_open(ctx)
        {
            return;
        }
        let (mut dx, mut dy) = (0_i32, 0_i32);
        ctx.input_mut(|input| {
            let step = if input.modifiers.shift { BIG_NUDGE } else { 1 };
            for (key, x, y) in [
                (egui::Key::ArrowLeft, -1, 0),
                (egui::Key::ArrowRight, 1, 0),
                (egui::Key::ArrowUp, 0, -1),
                (egui::Key::ArrowDown, 0, 1),
            ] {
                let modifiers = input.modifiers;
                if input.consume_key(modifiers, key) {
                    dx += x * step;
                    dy += y * step;
                }
            }
        });
        if dx == 0 && dy == 0 {
            return;
        }
        let rects: Vec<(usize, Rect)> = self
            .selected_buttons
            .iter()
            .filter_map(|index| menu.buttons.get(*index).map(|button| (*index, button.rect)))
            .collect();
        let moved = moved(&rects, dx, dy, frame);
        if moved != rects {
            self.commit_button_rects(menu.id, &moved);
        }
    }

    /// 整列と均等配置に要るだけボタンを選んでいるか（セーフエリアに相対的なら 1 つ、そうでなければ 2 つ）。
    pub(crate) fn can_arrange(&self, to_safe_area: bool) -> bool {
        let needed = if to_safe_area { 1 } else { 2 };
        self.edit_menu_target().is_some() && self.selected_buttons.len() >= needed
    }

    /// オブジェクト ▸ アレンジ。DiscCraft ではボタンの重ね順は番号なので、番号を並べ替える。
    pub(crate) fn arrange_selected(&mut self, arrange: Arrange) {
        let Some(menu) = self.edit_menu_target() else {
            return;
        };
        let count = self
            .session
            .project
            .menu(menu)
            .map_or(0, |menu| menu.buttons.len());
        if self.selected_buttons.is_empty() {
            return;
        }
        let order = arranged_order(count, &self.selected_buttons, arrange);
        self.apply_order(menu, &order);
    }

    /// ボタンのシートの「番号」: 主のボタンを `to` 番目（0 始まり）に移す。
    pub(crate) fn renumber_button(&mut self, menu: MenuId, from: usize, to: usize) {
        let count = self
            .session
            .project
            .menu(menu)
            .map_or(0, |menu| menu.buttons.len());
        self.apply_order(menu, &moved_order(count, from, to));
    }

    /// 番号を並べ替え、同じボタンを選んだままにする（番号は新しいものに読み替える）。
    fn apply_order(&mut self, menu: MenuId, order: &[usize]) {
        if order.iter().enumerate().all(|(new, old)| new == *old) {
            return;
        }
        let done = self.run_command(
            "menu.reorderButtons",
            crate::gui_params::reorder_buttons(menu.0, order),
        );
        if done.is_some() {
            let selection: Vec<usize> = self
                .selected_buttons
                .iter()
                .filter_map(|old| order.iter().position(|index| index == old))
                .collect();
            self.set_button_selection(menu, selection);
        }
    }

    /// オブジェクト ▸ 整列。
    pub(crate) fn align_selected(&mut self, align: Align) {
        let Some(menu) = self.edit_menu_target() else {
            return;
        };
        if !self.can_arrange(self.align_to_safe_area) {
            self.status = tl!("Select two or more buttons").to_string();
            return;
        }
        self.run_command(
            "menu.alignButtons",
            crate::gui_params::align_buttons(
                menu.0,
                &self.selected_buttons,
                align,
                self.align_to_safe_area,
            ),
        );
        self.explain_overlap();
    }

    /// オブジェクト ▸ 均等配置。
    pub(crate) fn distribute_selected(&mut self, axis: Axis) {
        let Some(menu) = self.edit_menu_target() else {
            return;
        };
        if !self.can_arrange(self.distribute_to_safe_area) {
            self.status = tl!("Select two or more buttons").to_string();
            return;
        }
        self.run_command(
            "menu.distributeButtons",
            crate::gui_params::distribute_buttons(
                menu.0,
                &self.selected_buttons,
                axis,
                self.distribute_to_safe_area,
            ),
        );
        self.explain_overlap();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Clip, ClipButton, clipboard_text, moved, parse_clipboard, paste_positions, toggled,
    };
    use disccraft_project::{Link, Rect};

    /// M6.519: while a list or a menu is open (a link field's), the arrow keys move through it and leave the
    /// menu's selected buttons where they are (they moved the button a pixel); once it is closed they move the
    /// buttons again.
    #[test]
    fn arrow_keys_go_to_an_open_list_not_the_selected_buttons()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::app::DiscCraftApp;
        use serde_json::json;
        let ctx = egui::Context::default();
        let mut app = DiscCraftApp::new(&ctx);
        let created = app
            .session
            .execute("menu.create", &json!({ "name": "M" }))?;
        let id = created
            .get("menu")
            .and_then(serde_json::Value::as_u64)
            .ok_or("no menu id")?;
        let _ = app
            .session
            .execute("menu.addButton", &json!({ "menu": id, "label": "Play" }))?;
        let menu = disccraft_project::MenuId(id);
        app.selected_buttons = vec![0];
        let rect = |app: &DiscCraftApp| {
            app.session
                .project
                .menu(menu)
                .and_then(|menu| menu.buttons.first())
                .map(|button| button.rect)
        };
        let before = rect(&app);
        assert!(before.is_some());
        let press = |app: &mut DiscCraftApp, list_open: bool| {
            let key = egui::Event::Key {
                key: egui::Key::ArrowDown,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            let input = egui::RawInput {
                events: vec![key],
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                if list_open {
                    egui::Popup::open_id(ui.ctx(), egui::Id::unique("a link field's list"));
                }
                if let Some(shown) = app.session.project.menu(menu).cloned() {
                    app.nudge_buttons(ui.ctx(), &shown, (720, 480));
                }
            });
            // No renderer here: the font atlas upload is dropped on purpose.
            output.textures_delta.clear();
        };
        press(&mut app, true);
        assert_eq!(
            rect(&app),
            before,
            "the open list's arrow key moved the button"
        );
        egui::Popup::close_all(&ctx);
        press(&mut app, false);
        assert_eq!(
            rect(&app).map(|moved| moved.y),
            before.map(|rect| rect.y.saturating_add(1))
        );
        Ok(())
    }

    fn rect(x: u16, y: u16, w: u16, h: u16) -> Rect {
        Rect { x, y, w, h }
    }

    fn clip(rect: Rect) -> ClipButton {
        ClipButton {
            label: "Play".to_string(),
            rect,
            target: Link::Stop,
            auto_activate: true,
            button: None,
        }
    }

    #[test]
    fn clipboard_round_trips_and_ignores_other_text() {
        let copied = Clip {
            buttons: vec![clip(rect(10, 20, 100, 40))],
            ..Clip::default()
        };
        let text = clipboard_text(&copied).unwrap_or_default();
        assert_eq!(parse_clipboard(&text), Some(copied));
        assert_eq!(parse_clipboard("hello"), None);
        assert_eq!(parse_clipboard(r#"{"disccraftButtons": []}"#), None);
    }

    #[test]
    fn paste_moves_off_the_buttons_it_would_cover() {
        let existing = [rect(160, 120, 400, 48), rect(160, 184, 400, 48)];
        let placed = paste_positions(&[clip(rect(160, 120, 400, 48))], &existing, (720, 480));
        let rects: Vec<Rect> = placed
            .unwrap_or_default()
            .iter()
            .map(|button| button.rect)
            .collect();
        // Right above the first button is the nearest room.
        assert_eq!(rects, vec![rect(160, 72, 400, 48)]);

        let free = paste_positions(&[clip(rect(300, 300, 100, 40))], &existing, (720, 480));
        assert_eq!(
            free.and_then(|buttons| buttons.first().map(|button| button.rect)),
            Some(rect(300, 300, 100, 40))
        );
    }

    #[test]
    fn a_group_stops_at_the_frame_edge_together() {
        let rects = [(0, rect(10, 100, 100, 40)), (2, rect(200, 100, 100, 40))];
        let left = moved(&rects, -50, 0, (720, 480));
        assert_eq!(
            left,
            vec![(0, rect(0, 100, 100, 40)), (2, rect(190, 100, 100, 40))]
        );
        let down = moved(&rects, 0, 1000, (720, 480));
        assert_eq!(
            down,
            vec![(0, rect(10, 440, 100, 40)), (2, rect(200, 440, 100, 40))]
        );
    }

    #[test]
    fn toggling_adds_and_removes() {
        assert_eq!(toggled(&[1, 3], 2), vec![1, 3, 2]);
        assert_eq!(toggled(&[1, 3], 1), vec![3]);
    }
}
