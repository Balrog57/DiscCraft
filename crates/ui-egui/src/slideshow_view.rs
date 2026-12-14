//! スライドショービューア（Encore と同じ形。[docs/ui-parity.md](../../../docs/ui-parity.md) §3.5）。
//!
//! 左の「スライド」にスライドをタイルで並べ、右の「スライドショーオプション」でオーディオとスライドの
//! デュレーション、スライドの追加を扱う。下端に全体のデュレーションを出す。

use crate::app::DiscCraftApp;
use crate::i18n::{tl, tlf};
use crate::timeline_view::ticks_to_seconds;
use crate::widgets::CraftMenuRows as _;
use crate::widgets::CraftTips as _;
use crate::widgets::CraftWidgets as _;

use disccraft_project::{AssetId, AssetKind, TransitionKind, format_time};
use egui::{Rect, Sense, Ui, vec2};

/// Where a slide's number and length start in its picture.
const SLIDE_TEXT_AT: egui::Vec2 = egui::vec2(4.0, 2.0);
/// The size of a slide's words.
const SLIDE_TEXT: f32 = 11.0;

/// スライドのタイルの大きさ。
const TILE: egui::Vec2 = egui::Vec2::new(132.0, 92.0);
/// 右のオプションの幅。
const OPTIONS_WIDTH: f32 = 290.0;
/// The room of an audio file's name in the options, beside its number, its length and the ×.
const AUDIO_NAME_WIDTH: f32 = 130.0;

impl DiscCraftApp {
    /// スライドショービューア。
    pub(crate) fn slideshow_view(&mut self, ui: &mut Ui, id: u64) {
        let Some(slideshow) = self.session.project.slideshow(id).cloned() else {
            ui.label(tl!("Slideshow not found"));
            return;
        };

        let total = self.slideshow_ticks(id);

        ui.horizontal_top(|ui| {
            let slides_width = (ui.available_width() - OPTIONS_WIDTH - 12.0).max(TILE.x + 16.0);
            ui.allocate_ui(vec2(slides_width, ui.available_height()), |ui| {
                ui.vertical(|ui| {
                    ui.strong(tl!("Slides"));
                    self.slide_tiles(ui, id, &slideshow.slides);
                });
            });
            ui.divider();
            ui.vertical(|ui| {
                ui.set_width(OPTIONS_WIDTH);
                self.slideshow_options(ui, id, slideshow.audio);
            });
        });

        ui.divider();
        ui.label(tlf!(
            "Total duration: {time}",
            time = self.duration_text(ticks_to_seconds(total))
        ));
    }

    /// スライドのタイル（番号、絵、Encore と同じくインポイント）。押すと選び、プロパティがスライドのシートになる。
    /// 右クリックの 消去 か Delete で外す。
    fn slide_tiles(&mut self, ui: &mut Ui, id: u64, slides: &[disccraft_project::Slide]) {
        if slides.is_empty() {
            ui.label(tl!("Add images from the options on the right."));
            return;
        }

        let settings = self.session.project.settings.clone();
        let mut start = disccraft_project::Tick::ZERO;
        let lengths = self.slide_ticks(id);
        let tiles: Vec<(String, String, Option<egui::TextureHandle>)> = slides
            .iter()
            .zip(lengths)
            .map(|(slide, length)| {
                let tile = (
                    self.asset_name(slide.asset),
                    format_time(start, &settings),
                    self.asset_thumbnail(ui.ctx(), slide.asset),
                );
                start = disccraft_project::Tick(start.0.saturating_add(length));
                tile
            })
            .collect();

        let focused = self
            .slide_focus
            .filter(|(show, _)| *show == id)
            .map(|(_, index)| index);
        let mut remove = None;
        let mut focus = None;
        let mut places = Vec::with_capacity(tiles.len());
        ui.horizontal_wrapped(|ui| {
            for (index, (name, in_point, texture)) in tiles.iter().enumerate() {
                let response = slide_tile(
                    ui,
                    index,
                    name,
                    in_point,
                    texture.as_ref(),
                    focused == Some(index),
                );
                places.push(response.rect);
                if response.clicked() || response.secondary_clicked() {
                    focus = Some(index);
                }
                crate::widgets::context_menu(ui, &response, tl!("Slideshow"), |ui| {
                    if ui.menu_item(tl!("Clear")).clicked() {
                        remove = Some(index);
                    }
                });
            }
        });
        // M6.1002: the arrows, Home, End, Page Up and Page Down choose a slide, and the viewer scrolls to it.
        if let Some(index) = self.slide_by_key(ui.ctx(), &places, focused) {
            if let Some(place) = places.get(index) {
                ui.scroll_to_rect(*place, None);
            }
            focus = Some(index);
        }
        if let Some(index) = focus {
            self.slide_focus = Some((id, index));
            // The Properties panel follows: a slide clicked in the viewer shows its sheet (as in Encore), also
            // when something else, such as an asset in the Project panel, was selected before.
            self.selection = crate::app::Selection::Slideshow(id);
        }
        // Delete で選んだスライドを外す（入力欄にフォーカスがないとき）。
        if let Some(index) = focused
            && !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace))
        {
            remove = Some(index);
        }

        if let Some(index) = remove {
            self.remove_slide(id, index);
            self.slide_focus = None;
        }
    }

    /// 右のスライドショーオプション。
    fn slideshow_options(&mut self, ui: &mut Ui, id: u64, audio: Option<AssetId>) {
        ui.strong(tl!("Slideshow Options"));
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.label(tl!("Audio"));
            let _ = audio;
            self.slideshow_audio_rows(ui, id);
        });
        ui.add_space(crate::theme::TIGHT_GAP);
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            self.slide_duration_row(ui, id, "options");
            ui.horizontal(|ui| {
                ui.label(tl!("Default transition:"));
                self.transition_combo(ui, id, "options");
            });
            self.manual_advance_row(ui, id);
            self.add_slide_row(ui, id);
        });
    }

    /// 「手動で進める」のチェック（Encore と同じ。DVD では各スライドが次へ / 決定まで止まる）。
    pub(crate) fn manual_advance_row(&mut self, ui: &mut Ui, id: u64) {
        let Some(current) = self
            .session
            .project
            .slideshow(id)
            .map(|slideshow| slideshow.manual_advance)
        else {
            return;
        };
        let mut manual = current;
        if ui
            .check(&mut manual, tl!("Manual advance"))
            .tip(tl!(
                "Each slide holds until the viewer presses Next or Enter (DVD)"
            ))
            .changed()
        {
            let _ = self.run_command(
                "slideshow.setManualAdvance",
                serde_json::json!({ "slideshow": id, "manual": manual }),
            );
        }
        // ランダムにパンとズーム（Encore: すべてのスライドにランダムなパンとズームエフェクトを適用）。
        let random = self
            .session
            .project
            .slideshow(id)
            .is_some_and(|slideshow| slideshow.random_pan_zoom);
        let mut wanted = random;
        if ui
            .check(&mut wanted, tl!("Random Pan & Zoom"))
            .tip(tl!("Apply a random pan and zoom effect to all slides"))
            .changed()
        {
            let _ = self.run_command(
                "slideshow.setRandomPanZoom",
                serde_json::json!({ "slideshow": id, "on": wanted }),
            );
        }
    }

    /// トランジションの種類のコンボ（Encore の「トランジションの初期設定」。`slideshow.setTransition`）。
    pub(crate) fn transition_combo(&mut self, ui: &mut Ui, id: u64, id_source: &str) {
        let Some(current) = self
            .session
            .project
            .slideshow(id)
            .map(|slideshow| slideshow.transition)
        else {
            return;
        };
        let chosen = crate::select::Choice::new(tl!("Transition:"), current)
            .id_source((id_source, id))
            .options(TransitionKind::ALL.map(|kind| (kind, transition_label(kind))))
            .width(150.0)
            .show(ui)
            .picked;
        if let Some(kind) = chosen {
            let _ = self.run_command(
                "slideshow.setTransition",
                serde_json::json!({ "slideshow": id, "kind": kind.as_str() }),
            );
        }
    }

    /// トランジションの長さのタイムコードの欄。
    pub(crate) fn transition_duration_row(&mut self, ui: &mut Ui, id: u64, id_source: &str) {
        let Some(current) = self.session.project.slideshow(id).map(|slideshow| {
            format_time(
                slideshow.transition_duration,
                &self.session.project.settings,
            )
        }) else {
            return;
        };
        let typed = crate::properties::committed_text(
            ui,
            &format!("slideshow_transition_duration_{id_source}_{id}"),
            &current,
            false,
        )
        .1;
        if let Some(text) = typed {
            let _ = self.run_command(
                "slideshow.setTransition",
                serde_json::json!({ "slideshow": id, "timecode": text.trim() }),
            );
        }
    }

    /// 「スライドのデュレーション」のタイムコードの欄（Encore と同じ。変えると、同じ長さだったスライドも変わる）。
    pub(crate) fn slide_duration_row(&mut self, ui: &mut Ui, id: u64, id_source: &str) {
        let Some(current) =
            self.session.project.slideshow(id).map(|slideshow| {
                format_time(slideshow.slide_duration, &self.session.project.settings)
            })
        else {
            return;
        };
        let mut typed = None;
        ui.horizontal(|ui| {
            ui.label(tl!("Slide duration:"));
            // フォーカスが外れたとき（Enter でも）に確定する。
            typed = crate::properties::committed_text(
                ui,
                &format!("slideshow_slide_duration_{id_source}_{id}"),
                &current,
                false,
            )
            .1;
        });
        if let Some(text) = typed {
            let _ = self.run_command(
                "slideshow.setDefaultDuration",
                serde_json::json!({ "slideshow": id, "timecode": text.trim() }),
            );
        }
    }

    /// オーディオの一覧（Encore と同じ 番号 / 名前 / デュレーション）、追加のコンボ、合わせる / ループのチェック。
    fn slideshow_audio_rows(&mut self, ui: &mut Ui, id: u64) {
        let Some(slideshow) = self.session.project.slideshow(id).cloned() else {
            return;
        };
        let clips = slideshow.audio_list();
        let mut remove = None;
        egui::Grid::new(("slideshow_audio_list", id))
            .num_columns(4)
            .spacing([8.0, 2.0])
            .show(ui, |ui| {
                ui.small(tl!("Number"));
                ui.small(tl!("Name"));
                ui.small(tl!("Duration"));
                ui.label("");
                ui.end_row();
                for (index, asset) in clips.iter().enumerate() {
                    ui.label(index.saturating_add(1).to_string());
                    // M6.1004: a long name put the length and the × out of sight.
                    let _ =
                        crate::theme::label_within(ui, &self.asset_name(*asset), AUDIO_NAME_WIDTH);
                    let probe = self.asset_probe(*asset);
                    match probe.seconds {
                        Some(seconds) => ui.label(self.duration_text_at(seconds, probe.fps)),
                        None => ui.label(""),
                    };
                    if crate::icons::icon_button(ui, crate::icons::Icon::Close, false)
                        .tip(tl!("Remove"))
                        .clicked()
                    {
                        remove = Some(index);
                    }
                    ui.end_row();
                }
            });
        if let Some(index) = remove {
            let _ = self.run_command(
                "slideshow.removeAudioClip",
                serde_json::json!({ "slideshow": id, "index": index }),
            );
        }
        // 追加: オーディオアセットを選ぶと末尾に足す。
        let assets = self.assets_of(AssetKind::Audio);
        let mut chosen = None;
        ui.horizontal(|ui| {
            // M6.526 (Encore: a pick whip beside the audio list): an audio dropped from the Project panel is added.
            let slot = crate::pickwhip::AssetSlot::SlideshowAudio(id);
            self.asset_pick_whip(ui, slot);
            // A list that adds what is picked: it shows "Add audio…", never a pick.
            let field = crate::select::Choice::new(tl!("Add audio…"), None)
                .options(
                    assets
                        .iter()
                        .map(|(asset, name)| (Some(*asset), name.clone())),
                )
                .unlisted(tl!("Add audio…"))
                .width(200.0)
                .show(ui);
            chosen = field.picked.flatten();
            crate::pickwhip::mark_asset_source(ui, slot, field.response.rect);
        });
        if let Some(asset) = chosen {
            let _ = self.run_command(
                "slideshow.addAudioClip",
                serde_json::json!({ "slideshow": id, "asset": asset.0 }),
            );
        }
        let mut fit = slideshow.fit_to_audio;
        if ui
            .check(&mut fit, tl!("Fit Slideshow to Audio Duration"))
            .changed()
        {
            let _ = self.run_command(
                "slideshow.setAudioOptions",
                serde_json::json!({ "slideshow": id, "fit": fit }),
            );
        }
        let mut looped = slideshow.loop_audio;
        if ui.check(&mut looped, tl!("Loop Audio")).changed() {
            let _ = self.run_command(
                "slideshow.setAudioOptions",
                serde_json::json!({ "slideshow": id, "loop": looped }),
            );
        }
    }

    /// オーディオの選択（なし / オーディオアセット）。`slideshow.setAudio` を送る。
    #[allow(dead_code)]
    fn slideshow_audio_combo(&mut self, ui: &mut Ui, id: u64, audio: Option<AssetId>) {
        let assets = self.assets_of(AssetKind::Audio);
        let current = audio
            .and_then(|asset| assets.iter().find(|(id, _)| *id == asset))
            .map_or_else(|| tl!("None").to_owned(), |(_, name)| name.clone());

        let chosen: Option<Option<AssetId>> = crate::select::Choice::new(tl!("Audio:"), audio)
            .option(None, tl!("None"))
            .options(
                assets
                    .iter()
                    .map(|(asset, name)| (Some(*asset), name.clone())),
            )
            .unlisted(current)
            .show(ui)
            .picked;

        if let Some(asset) = chosen {
            let value = asset.map_or(serde_json::Value::Null, |asset| {
                serde_json::Value::from(asset.0)
            });
            let _ = self.run_command(
                "slideshow.setAudio",
                serde_json::json!({ "slideshow": id, "asset": value }),
            );
        }
    }

    /// 画像を選んでスライドを足す行。
    fn add_slide_row(&mut self, ui: &mut Ui, id: u64) {
        let images = self.assets_of(AssetKind::Image);
        let current = self
            .slide_asset
            .and_then(|asset| images.iter().find(|(id, _)| *id == asset))
            .map_or_else(|| tl!("Image asset").to_owned(), |(_, name)| name.clone());

        ui.horizontal(|ui| {
            if let Some(asset) = crate::select::Choice::new(tl!("Image asset"), self.slide_asset)
                .options(
                    images
                        .iter()
                        .map(|(asset, name)| (Some(*asset), name.clone())),
                )
                .unlisted(current)
                .width(150.0)
                .show(ui)
                .picked
            {
                self.slide_asset = asset;
            }
            let add = ui.add_enabled(
                self.slide_asset.is_some(),
                crate::widgets::button(tl!("Add Slide")),
            );
            if add.clicked()
                && let Some(asset) = self.slide_asset
            {
                self.add_slide(id, asset);
            }
        });
    }

    /// 種類が `kind` のアセット（ID と名前）。
    pub(crate) fn assets_of(&self, kind: AssetKind) -> Vec<(AssetId, String)> {
        self.session
            .project
            .assets
            .iter()
            .filter(|(_, asset)| asset.kind == kind)
            .map(|(id, asset)| (*id, asset.name.clone()))
            .collect()
    }
}

/// トランジションの名前（Encore の一覧の名前）。
pub(crate) fn transition_label(kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::None => tl!("None"),
        TransitionKind::CrossDissolve => tl!("Cross Dissolve"),
        TransitionKind::DipToBlack => tl!("Dip to Black"),
        TransitionKind::Wipe => tl!("Wipe"),
    }
}

/// 1 枚のスライドのタイル（Encore と同じく番号、絵、下にインポイント。選んでいるものは明るい枠）。
fn slide_tile(
    ui: &mut Ui,
    index: usize,
    name: &str,
    in_point: &str,
    texture: Option<&egui::TextureHandle>,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(TILE, Sense::click());
    let visuals = ui.visuals();
    let painter = ui.painter();
    let picture = Rect::from_min_size(rect.min, vec2(TILE.x, TILE.y - 34.0));
    painter.rect_filled(
        picture,
        crate::theme::FRAME_RADIUS,
        visuals.extreme_bg_color,
    );
    if let Some(texture) = texture {
        crate::project_panel::draw_fitted(painter, picture.shrink(1.0), texture);
    }
    let frame_stroke = if selected {
        egui::Stroke::new(crate::theme::THICK_LINE, visuals.selection.stroke.color)
    } else if response.hovered() {
        visuals.widgets.hovered.bg_stroke
    } else {
        visuals.widgets.noninteractive.bg_stroke
    };
    painter.rect_stroke(
        rect,
        crate::theme::FRAME_RADIUS,
        frame_stroke,
        egui::StrokeKind::Inside,
    );
    painter.rect_stroke(
        picture,
        crate::theme::FRAME_RADIUS,
        visuals.widgets.noninteractive.bg_stroke,
        egui::StrokeKind::Inside,
    );
    painter.text(
        picture.left_top() + SLIDE_TEXT_AT,
        egui::Align2::LEFT_TOP,
        index.saturating_add(1).to_string(),
        egui::FontId::proportional(SLIDE_TEXT),
        visuals.weak_text_color(),
    );
    if texture.is_none() {
        // M6.1004: within its tile (a long name lay over the tiles beside it).
        let font = egui::FontId::proportional(SLIDE_TEXT);
        let mut text =
            egui::text::LayoutJob::simple_singleline(name.to_owned(), font, visuals.text_color());
        text.wrap = egui::text::TextWrapping::truncate_at_width(
            picture.width() - 2.0 * crate::theme::TIGHT_GAP,
        );
        let galley = painter.layout_job(text);
        let at = picture.center() - galley.size() / 2.0;
        painter.galley(at, galley, visuals.text_color());
    }
    painter.text(
        egui::pos2(rect.center().x, picture.max.y + 4.0),
        egui::Align2::CENTER_TOP,
        in_point,
        egui::FontId::proportional(SLIDE_TEXT),
        visuals.text_color(),
    );
    response
}

/// M6.874: a show fitted to its sound is shown as long as the disc plays it, M6.1047: each slide for the same time.
#[cfg(test)]
#[test]
fn a_fitted_show_is_as_long_as_its_sound() {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use serde_json::json;
    use std::path::Path;
    const SECOND: i64 = 254_016_000_000;
    let mut window = crate::ui_test::Window::new();
    let show = window.run("slideshow.create", json!({}))["slideshow"]
        .as_u64()
        .unwrap();
    let project = &mut window.app.session.project;
    let slide = project.add_asset(Path::new("slide.png")).unwrap();
    let sound = project.add_asset(Path::new("music.mp3")).unwrap();
    for seconds in [2, 4] {
        let length = disccraft_project::Tick(seconds * SECOND);
        project.add_slide(show, slide, length).unwrap();
    }
    project.add_slideshow_audio(show, sound).unwrap();
    let probe = crate::project_panel::ProbeInfo {
        seconds: Some(60.0),
        ..Default::default()
    };
    window.app.durations.insert(sound.0, probe);
    assert_eq!(window.app.slideshow_ticks(show), 6 * SECOND);
    let project = &mut window.app.session.project;
    project.slideshow_mut(show).unwrap().fit_to_audio = true;
    assert_eq!(window.app.slide_ticks(show), [30 * SECOND, 30 * SECOND]);
    assert_eq!(window.app.slideshow_ticks(show), 60 * SECOND);
}
