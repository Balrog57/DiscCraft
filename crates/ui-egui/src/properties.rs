//! プロパティパネル（Encore と同じ形のプロパティシート。[docs/ui-parity.md](../../../docs/ui-parity.md) §3.3）。
//!
//! 上に選択中のものの種類（ディスク / アセット / タイムライン / メニュー …）を見出しとして出し、その下に
//! 右寄せのラベルと値を 1 行ずつ並べる。リンク欄はピックウィップを左、選択欄を右に置く。グループの間は区切り線。
//! 何も選んでいないときはディスクのプロパティを出す。

use crate::app::{DiscCraftApp, Selection};
use crate::flowchart::{NodeId, Port};
use crate::i18n::{tl, tlf};
use crate::menu_editor::{link_label, link_targets};
use crate::timeline_view::{chapter_label, frame_rate, set_selected_chapter, ticks_to_seconds};
use crate::widgets::CraftMenuRows as _;
use crate::widgets::CraftTips as _;
use crate::widgets::CraftWidgets as _;

use disccraft_project::{
    AssetId, Capacity, DiscKind, Link, MenuId, TimelineId, VideoStandard, format_time,
};
use egui::{Align, Layout, Ui};
use serde_json::json;

/// The size of the mark drawn on a colour's swatch.
const SWATCH_MARK_TEXT: f32 = 14.0;

/// ラベルの列の幅。
const LABEL_WIDTH: f32 = 130.0;
/// The most of a narrow sheet's width the column of labels takes when its labels are short.
const LABEL_SHARE: f32 = 0.4;
/// 選択欄の幅。
const FIELD_WIDTH: f32 = 130.0;
/// リンクの欄の後ろの ▶ の幅（間を含む）。
const LINK_BUTTON: f32 = 40.0;

/// What the frame of a playlist's list takes beside the list.
const LIST_FRAME: f32 = 8.0;
/// The narrowest a playlist's list gets beside its buttons.
const MIN_LIST: f32 = 110.0;
/// What a color of a color set takes in its row: the well, the opacity and the gaps.
const COLOR_AND_OPACITY: f32 = 95.0;
/// The gap between the wells and the opacities of a color set: two colors fit beside each other in a panel as wide as
/// DiscCraft opens it.
const COLOR_GAP: f32 = 2.0;
/// What a field keeps clear at the sheet's right edge.
const FIELD_MARGIN: f32 = 8.0;
/// The narrowest a field gets in a narrow panel.
const MIN_FIELD: f32 = 64.0;

/// 行の残りをパネルの右端まで埋める欄の幅（Encore の選択欄とリンクの欄は右端まで伸びる。M6.464）。`after` は
/// その後ろに置くもの（リンクの欄の ▶）の幅。狭いパネルでも [`MIN_FIELD`] より狭くしない。
pub(crate) fn field_width(ui: &Ui, after: f32) -> f32 {
    let row = ui.available_width();
    let room = sheet_range(ui).map_or(row, |sheet| row.min(sheet.max - ui.cursor().min.x));
    (room - after - FIELD_MARGIN).max(MIN_FIELD)
}

/// Where a sheet that begins here has its left and right edge. (egui's `available_width` grows with a row that ran out
/// of the panel, and every field after it ran out too: M6.1004.)
pub(crate) fn begin_sheet(ui: &Ui) {
    let sheet = (
        ui.ctx().cumulative_pass_nr(),
        ui.clip_rect(),
        ui.max_rect().x_range(),
    );
    ui.data_mut(|data| data.insert_temp(sheet_key(), sheet));
}

/// How wide a field is beside these buttons: what they leave of the row, and with too little left for the field the whole
/// row (they go under it then, in a [`wrapped_rest`]).
pub(crate) fn field_beside(ui: &Ui, buttons: &[&str]) -> f32 {
    let taken: f32 = buttons
        .iter()
        .map(|text| crate::theme::button_room(ui, text))
        .sum();
    if ui.available_width() - taken < MIN_FIELD {
        ui.available_width()
    } else {
        ui.available_width() - taken
    }
}

/// The rest of a row: controls that go on in another line when the panel is too narrow for them.
pub(crate) fn wrapped_rest(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let size = egui::vec2(field_width(ui, -FIELD_MARGIN), ui.spacing().interact_size.y);
    let layout = Layout::left_to_right(Align::Center).with_main_wrap(true);
    let _ = ui.allocate_ui_with_layout(size, layout, add);
}

/// Begins another line of a [`wrapped_rest`] when a color with its opacity has no room in this one.
fn room_for_color(ui: &mut Ui) {
    if ui.available_size_before_wrap().x < COLOR_AND_OPACITY {
        ui.end_row();
    }
}

fn sheet_key() -> egui::Id {
    egui::Id::unique("property_sheet_range")
}

/// The edges of the sheet `ui` is in ([`begin_sheet`]); `None` outside of one (a dialog's rows).
fn sheet_range(ui: &Ui) -> Option<egui::Rangef> {
    ui.data(|data| data.get_temp::<(u64, egui::Rect, egui::Rangef)>(sheet_key()))
        .filter(|(pass, clip, _)| *pass == ui.ctx().cumulative_pass_nr() && *clip == ui.clip_rect())
        .map(|(_, _, range)| range)
}

/// What a button of a playlist's sheet asks for.
enum PlaylistAct {
    Add(disccraft_project::PlaylistItem),
    Move(usize, usize),
    Remove,
}

impl DiscCraftApp {
    /// プロパティのシート。
    pub(crate) fn property_sheet(&mut self, ui: &mut Ui) {
        begin_sheet(ui);
        match self.selection {
            // 何も選んでいなければディスクの設定。ディスクのパネルが別のグループで見えているときは、同じ欄を
            // 2 つ出さない（欄の id が重なる）。
            Selection::None if self.panel_front(crate::workspace::Panel::Disc) => {
                ui.label(tl!("Nothing selected"));
            }
            Selection::None => self.disc_sheet(ui),
            Selection::Asset(id) => self.asset_sheet(ui, id),
            Selection::Timeline(id) => match (self.focused_chapter(id), self.focused_cue(id)) {
                (Some(index), _) => self.chapter_sheet(ui, id, index),
                (None, Some((track, cue))) => self.cue_sheet(ui, id, track, cue),
                (None, None) => self.timeline_sheet(ui, id),
            },
            Selection::Menu(id) => match (self.selected_menu_text(id), self.focused_button(id)) {
                (Some(index), _) => self.text_sheet(ui, id, index),
                (None, Some(index)) => self.button_sheet(ui, id, index),
                (None, None) => match self.selected_menu_graphic(id) {
                    Some(index) => self.graphic_sheet(ui, id, index),
                    None => self.menu_sheet(ui, id),
                },
            },
            Selection::Slideshow(id) => match self.focused_slide(id) {
                Some(index) => self.slide_sheet(ui, id, index),
                None => self.slideshow_sheet(ui, id),
            },
            Selection::Playlist(id) => self.playlist_sheet(ui, id),
            Selection::ChapterPlaylist(id) => self.chapter_playlist_sheet(ui, id),
        }
    }

    /// ディスク（何も選んでいないとき、とディスクのタブ）。
    pub(crate) fn disc_sheet(&mut self, ui: &mut Ui) {
        sheet_title(ui, tl!("Disc"));

        // Encore と同じく、いちばん上に名前と説明。名前は ISO のボリュームラベルにもなる。
        let name = self.session.project.settings.name.clone();
        let mut changed_name = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Name:"));
            let (response, text) = committed_text(ui, "disc_name", &name, false);
            let _ = response.tip(tl!(
                "Also the volume label of the ISO image (letters and digits only)"
            ));
            changed_name = text;
        });
        if let Some(name) = changed_name {
            let _ = self.run_command("disc.setName", serde_json::json!({ "name": name }));
        }
        let description = self.session.project.settings.description.clone();
        let mut changed_description = None;
        ui.horizontal_top(|ui| {
            prop_label(ui, tl!("Description:"));
            changed_description = committed_text(ui, "disc_description", &description, true).1;
        });
        if let Some(description) = changed_description {
            let _ = self.run_command(
                "disc.setDescription",
                serde_json::json!({ "description": description }),
            );
        }
        ui.divider();

        let first_play = self.session.project.settings.first_play.clone();
        let targets = link_targets(&self.session.project, true);
        if let Some(link) = self.link_row(
            ui,
            tl!("First Play:"),
            Port::FirstPlay,
            &first_play,
            &targets,
        ) {
            self.set_first_play(&link);
        }
        // 上書き（Encore のディスクの「上書き」）: ファーストプレイの先のタイトルが終わったあとの行き先。
        let can_override = first_play.plays_title();
        let current = self
            .session
            .project
            .settings
            .first_play_override
            .clone()
            .unwrap_or(Link::NotSet);
        let mut chosen = None;
        let _ = ui
            .add_enabled_ui(can_override, |ui| {
                chosen =
                    self.link_row(ui, tl!("Override:"), Port::DiscOverride, &current, &targets);
            })
            .response
            .disabled_tip(tl!(
                "Set the first play to a timeline, slideshow or playlist first"
            ));
        if let Some(link) = chosen {
            let _ =
                self.run_link_command_pub("nav.setFirstPlayOverride", serde_json::json!({}), &link);
        }
        ui.divider();

        let title = self.session.project.settings.title_remote.clone();
        let menus: Vec<(String, Link)> = link_targets(&self.session.project, false)
            .into_iter()
            .filter(|(_, link)| matches!(link, Link::NotSet | Link::Menu { .. }))
            .collect();
        if let Some(link) =
            self.link_row(ui, tl!("Title Button:"), Port::TitleButton, &title, &menus)
        {
            self.set_title_remote(&link);
        }
        ui.divider();
        self.disc_stream_rows(ui);
        ui.divider();
        // Encore と同じく、ディスクのユーザー操作（ファーストプレイと、すべてのタイトルとメニュー）。
        let disc_ops = self.session.project.settings.prohibited_ops.clone();
        self.user_ops_row(ui, crate::user_ops::UserOpsTarget::Disc, &disc_ops);
        ui.divider();

        self.disc_format_rows(ui);
    }

    /// Encore の「オーディオを設定」「字幕を設定」: ディスクが始まるときに選ぶトラック。
    fn disc_stream_rows(&mut self, ui: &mut Ui) {
        let settings = self.session.project.settings.clone();
        if let Some(track) = audio_choice_row(
            ui,
            tl!("Set Audio:"),
            "disc_audio_default",
            settings.audio_default,
        ) {
            let _ = self.run_command("disc.setAudio", serde_json::json!({ "track": track }));
        }
        // 言語を持たない音声（素材の音、スライドショーの音、言語が空のトラック）の言語。初期値は表示言語。
        let display = tlf!(
            "Display language ({code})",
            code = crate::i18n::current().code()
        );
        let own = settings
            .audio_language
            .as_deref()
            .filter(|code| !crate::timeline_view::LANGUAGES.contains(code));
        let mut languages: Vec<(Option<&str>, &str)> = vec![(None, display.as_str())];
        for code in own
            .into_iter()
            .chain(crate::timeline_view::LANGUAGES.iter().copied())
        {
            languages.push((Some(code), code));
        }
        if let Some(language) = choice_row(
            ui,
            tl!("Audio language:"),
            "disc_audio_language",
            settings.audio_language.as_deref(),
            &languages,
        ) {
            let _ = self.run_command(
                "disc.setAudioLanguage",
                serde_json::json!({ "language": language }),
            );
        }
        if let Some(choice) = subtitle_choice_row(
            ui,
            tl!("Set Subtitle:"),
            "disc_subtitle_default",
            settings.subtitle_default,
        ) {
            let _ = self.run_command(
                "disc.setSubtitle",
                serde_json::json!({ "track": subtitle_value(choice) }),
            );
        }
    }

    /// A project changed to SD can still clear its HD-only guards. FLAC applies to both profiles.
    fn bluray_guard_rows(&mut self, ui: &mut Ui, settings: &disccraft_project::DiscSettings) {
        let hd = settings.bd_video.hd().is_some();
        let mut source = settings.bd_source_video_only;
        let mut audio = settings.bd_reject_audio_tail;
        // M6.738: craft-ui's check box (the design system's), greyed where it cannot be turned on.
        let source_changed = ui
            .add_enabled_ui(hd || source, |ui| {
                ui.check(&mut source, tl!("Keep source video")).tip(tl!(
                    "Stop if a title clip cannot be copied at its exact source frame rate. A clip's own transcode preset still applies."
                ))
            })
            .inner
            .changed();
        if source_changed {
            let _ = self.run_command(
                "disc.setBluraySourceVideoOnly",
                serde_json::json!({ "on": source }),
            );
        }
        let audio_changed = ui
            .add_enabled_ui(hd || audio, |ui| {
                ui.check(&mut audio, tl!("Reject audio truncation")).tip(tl!(
                    "Stop if the build would drop audio units at or beyond the end of the video."
                ))
            })
            .inner
            .changed();
        if audio_changed {
            let _ = self.run_command(
                "disc.setBlurayRejectAudioTail",
                serde_json::json!({ "on": audio }),
            );
        }
        let mut flac = settings.bd_require_flac_lpcm;
        if ui.check(&mut flac, tl!("Require LPCM for FLAC")).tip(tl!(
            "Stop if a FLAC file on a timeline audio track would be converted to Dolby Digital. Use a whole compatible file or clear this option to allow conversion."
        )).changed() {
            let _ = self.run_command(
                "disc.setBlurayRequireFlacLpcm",
                serde_json::json!({ "on": flac }),
            );
        }
        if !hd && (source || audio) {
            ui.label(tl!("Turn off the active HD-only options to build in SD."));
        }
    }

    /// オーサリングモード、テレビ方式、縦横比、容量。
    fn disc_format_rows(&mut self, ui: &mut Ui) {
        let settings = self.session.project.settings.clone();

        // Encore と同じく、オーサリングモードと縦横比はラジオボタン（Blu-ray が先）。
        let kinds = [(DiscKind::BluRay, "Blu-ray"), (DiscKind::Dvd, "DVD")];
        if let Some(kind) = radio_row(ui, tl!("Authoring mode:"), settings.kind, &kinds, true) {
            self.set_disc_kind(kind);
        }

        let standards = [(VideoStandard::Ntsc, "NTSC"), (VideoStandard::Pal, "PAL")];
        if let Some(standard) = choice_row(
            ui,
            tl!("TV standard:"),
            "sheet_standard",
            settings.standard,
            &standards,
        ) {
            self.set_disc_standard(standard);
        }

        let aspects = [(false, "4:3"), (true, "16:9")];
        if let Some(wide) = radio_row(
            ui,
            tl!("Aspect ratio:"),
            settings.widescreen,
            &aspects,
            true,
        ) {
            self.set_widescreen(wide);
        }

        // Encore's Blu-ray transcode settings: the titles' video (SD MPEG-2, HD H.264, or 1080i MPEG-2).
        if settings.kind == DiscKind::BluRay {
            let videos: Vec<(disccraft_project::BdVideo, &str)> = disccraft_project::BdVideo::ALL
                .iter()
                .map(|video| (*video, bd_video_name(*video)))
                .collect();
            if let Some(video) = choice_row(
                ui,
                tl!("Blu-ray video:"),
                "sheet_bd_video",
                settings.bd_video,
                &videos,
            ) {
                let _ = self.run_command(
                    "disc.setBlurayVideo",
                    serde_json::json!({ "video": video.id() }),
                );
            }
            // Encore's Codec (M12.28): 1080i as MPEG-2 (the automatic choice) or as H.264; every format as MPEG-2
            // (M10.39).
            let codecs: Vec<(disccraft_project::BdCodec, &str)> = disccraft_project::BdCodec::ALL
                .iter()
                .map(|codec| (*codec, bd_codec_name(*codec)))
                .collect();
            if let Some(codec) = choice_row(
                ui,
                tl!("Blu-ray codec:"),
                "sheet_bd_codec",
                settings.bd_codec,
                &codecs,
            ) {
                let _ = self.run_command(
                    "disc.setBlurayCodec",
                    serde_json::json!({ "codec": codec.id() }),
                );
            }
            self.bluray_guard_rows(ui, &settings);
        }

        let capacities: Vec<(Capacity, &str)> =
            crate::build_view::capacity_list(settings.kind, settings.capacity)
                .into_iter()
                .map(|capacity| (capacity, capacity_name(capacity)))
                .collect();
        if let Some(capacity) = choice_row(
            ui,
            tl!("Disc capacity:"),
            "sheet_capacity",
            settings.capacity,
            &capacities,
        ) {
            self.set_capacity(capacity);
        }
        // Custom: its size beside (Encore's Size ▸ Custom).
        if let Capacity::Custom { bytes } = settings.capacity {
            let mut changed = None;
            ui.horizontal(|ui| {
                prop_label(ui, tl!("Custom size:"));
                changed = crate::build_view::custom_capacity_box(
                    ui,
                    "sheet_custom_capacity",
                    settings.kind,
                    bytes,
                );
            });
            if let Some(bytes) = changed {
                self.set_capacity(Capacity::Custom { bytes });
            }
        }
    }

    /// アセット。
    /// アセット（Encore と同じ並び: 名前、説明、トランスコード、場所と種類、長さや寸法）。
    fn asset_sheet(&mut self, ui: &mut Ui, id: AssetId) {
        sheet_title(ui, tl!("Asset"));
        self.name_row(ui);

        let Some(asset) = self.session.project.assets.get(&id).cloned() else {
            return;
        };
        self.description_row(ui, "asset", id.0, &asset.description);
        ui.divider();
        self.composition_row(ui, id, &asset);

        if let Some((dvd, bluray)) = self.transcode_columns(id) {
            // Encore's sheet: the DVD and Blu-ray quality presets as combos, each with its status, then the two
            // rendering checkboxes.
            let unneeded = crate::project_panel::TranscodeState::Unneeded;
            let applies = |state: crate::project_panel::TranscodeState| {
                state != crate::project_panel::TranscodeState::NotApplicable
            };
            let mut dvd_pick = None;
            let mut bluray_pick = None;
            ui.horizontal(|ui| {
                prop_label(ui, tl!("DVD Transcode:"));
                if applies(dvd) {
                    let fits = self.passes_through_kinds(id).0;
                    dvd_pick = self.dvd_preset_combo(
                        ui,
                        "sheet_dvd_preset",
                        &asset,
                        (fits, field_width(ui, 0.0)),
                    );
                } else {
                    ui.label(dvd.setting_label());
                }
            });
            // Why it is converted rather than going on as it is, on the status's tooltip, as for a Blu-ray below.
            let converted = |state: crate::project_panel::TranscodeState| {
                matches!(
                    state,
                    crate::project_panel::TranscodeState::Untranscoded
                        | crate::project_panel::TranscodeState::Transcoded
                )
            };
            let dvd_reason = converted(dvd)
                .then(|| dvd_reason_text(self.dvd_reasons.get(&id.0)?))
                .flatten();
            ui.horizontal(|ui| {
                prop_label(ui, tl!("DVD Transcode Status:"));
                let status = ui.add(egui::Label::new(dvd.status_label()).wrap());
                if let Some(reason) = dvd_reason {
                    let _ = status.tip(reason);
                }
            });
            ui.horizontal(|ui| {
                prop_label(ui, tl!("Blu-ray Transcode:"));
                if applies(bluray) {
                    // Encore's whole list (M10.42); Transcode Settings… keeps the one of the chosen format.
                    bluray_pick = self.bluray_list_combo(
                        ui,
                        "sheet_bluray_preset",
                        &asset,
                        bluray == unneeded,
                    );
                } else {
                    ui.label(bluray.setting_label());
                }
            });
            // Why it is converted rather than going on as it is (M6.376: what a tester asked), on the status's
            // tooltip: Encore's sheet has no row for it (M6.384).
            let reason = converted(bluray)
                .then(|| {
                    let project = &self.session.project;
                    disccraft_build::plays_other_kinds(project, &asset.media_file())
                        .then_some(disccraft_build::BdMismatch::Changes)
                        .or_else(|| self.bd_mismatch(id, &asset))
                })
                .flatten();
            ui.horizontal(|ui| {
                prop_label(ui, tl!("Blu-ray Transcode Status:"));
                let status = ui.add(egui::Label::new(bluray.status_label()).wrap());
                if let Some(reason) = reason {
                    let _ = status.tip(mismatch_text(reason));
                }
            });
            if asset.transcode_audio != disccraft_project::TranscodeAudio::DolbyDigital {
                text_row(
                    ui,
                    tl!("DVD Transcode Audio:"),
                    crate::transcode_settings::audio_name(asset.transcode_audio),
                );
            }
            // Encore's rendering checkboxes, for either kind of disc (M6.327): shown grey here, as in Encore's sheet,
            // and changed in Transcode Settings (M6.384).
            let mut rendering = (asset.max_render_quality, asset.frame_blend);
            let _ = ui
                .horizontal(|ui| {
                    prop_label(ui, "");
                    ui.add_enabled_ui(false, |ui| {
                        ui.vertical(|ui| {
                            crate::transcode_settings::rendering_checkboxes(ui, &mut rendering)
                        })
                    })
                })
                .response
                .tip(tl!("Changed in Transcode Settings…"));
            if let Some(picked) = dvd_pick {
                self.apply_dvd_pick(id, picked);
            }
            if let Some(picked) = bluray_pick {
                self.apply_bluray_list(id, picked);
            }
            ui.divider();
        }

        text_row(ui, tl!("Location:"), &asset.path);
        let sound = self.asset_probe(id).audio;
        text_row(
            ui,
            tl!("Media category:"),
            media_category(asset.kind, sound),
        );
        text_row(
            ui,
            tl!("Format:"),
            crate::project_panel::asset_kind_label(asset.kind),
        );
        if let Some(secs) = self.asset_probe(id).modified {
            text_row(
                ui,
                tl!("Last modified:"),
                &crate::project_panel::modified_text(secs),
            );
        }
        if asset.offline {
            ui.horizontal(|ui| {
                prop_label(ui, "");
                crate::theme::status_label(ui, crate::theme::Status::Warning, tl!("Offline"));
                if ui.push_button(tl!("Locate Asset…")).clicked() {
                    self.relink_asset(id);
                }
            });
        }
        ui.divider();

        let probe = self.asset_probe(id);
        if let Some(seconds) = probe.seconds {
            text_row(
                ui,
                tl!("Duration:"),
                &self.duration_text_at(seconds, probe.fps),
            );
        }
        if let Some(fps) = probe.fps {
            text_row(ui, tl!("Frame rate:"), &fps_text(fps));
        }
        // Encore's フィールドタイプ, after the frame rate.
        if let Some(field) = probe.field {
            text_row(ui, tl!("Field type:"), field.label());
        }
        if let Ok(metadata) = std::fs::metadata(&asset.path) {
            text_row(
                ui,
                tl!("Size:"),
                &crate::build_panel::format_bytes(metadata.len()),
            );
        }
        if let Some((width, height)) = probe.dimensions {
            text_row(ui, tl!("Dimensions:"), &format!("{width}x{height}"));
        }
    }

    /// タイムライン。
    fn timeline_sheet(&mut self, ui: &mut Ui, id: TimelineId) {
        sheet_title(ui, tl!("Timeline"));
        self.name_row(ui);

        let Some(timeline) = self.session.project.timeline(id).cloned() else {
            return;
        };
        self.description_row(ui, "timeline", id.0, &timeline.description);
        ui.divider();
        let targets = link_targets(&self.session.project, false);
        let port = Port::EndAction(NodeId::Timeline(id));
        if let Some(link) =
            self.link_row(ui, tl!("End Action:"), port, &timeline.end_action, &targets)
        {
            self.set_end_action(id, &link);
        }
        // 上書き: エンドアクションの先のタイトルが終わったあと、その終了アクションの代わりに行く先。
        // エンドアクションがタイトル（タイムライン・スライドショー・再生リスト）のときだけ使える。
        let can_override = timeline.end_action.plays_title();
        let current = timeline.override_link.clone().unwrap_or(Link::NotSet);
        let mut chosen = None;
        let _ = ui
            .add_enabled_ui(can_override, |ui| {
                chosen =
                    self.link_row(ui, tl!("Override:"), Port::Override(id), &current, &targets);
            })
            .response
            .disabled_tip(tl!(
                "Set the end action to a timeline, slideshow or playlist first"
            ));
        if let Some(link) = chosen {
            let _ = self.run_link_command_pub(
                "timeline.setOverride",
                serde_json::json!({ "timeline": id.0 }),
                &link,
            );
        }
        // M6.363: the title's own parental level, and what plays in its place when it is not raised.
        if let Some(level) =
            self.title_parental_level_row(ui, "timeline_parental_level", timeline.parental_level)
        {
            let _ = self.run_command(
                "timeline.setParentalLevel",
                serde_json::json!({ "timeline": id.0, "level": level }),
            );
        }
        let asks = timeline
            .effective_parental_level(self.session.project.settings.parental_level)
            .is_some();
        let mut alternative = None;
        let _ = ui
            .add_enabled_ui(asks, |ui| {
                alternative = self.link_row(
                    ui,
                    tl!("If Not Allowed:"),
                    Port::ParentalAlternative(id),
                    &timeline.parental_alternative,
                    &targets,
                );
            })
            .response
            .tip(tl!(
                "What plays in the title's place on a player below its parental level (not set: it stops)"
            ))
            .disabled_tip(tl!("Set a parental level first"));
        if let Some(link) = alternative {
            let _ = self.run_link_command_pub(
                "timeline.setParentalAlternative",
                serde_json::json!({ "timeline": id.0 }),
                &link,
            );
        }
        // 再生中にリモコンのメニューボタンを押したときの飛び先。未設定なら何も起きない（Blu-ray ではメニューだけ、
        // ポップアップメニューとして）。
        let remote_targets = link_targets(&self.session.project, true);
        if let Some(link) = self.link_row(
            ui,
            tl!("Remote Menu:"),
            Port::MenuRemote(id),
            &timeline.menu_remote,
            &remote_targets,
        ) {
            self.set_menu_remote(id, &link);
        }
        // M6.579: Encore's "Set Pop-up Menu": the pop-up menu the remote's Pop-up Menu key opens over this title on a
        // Blu-ray disc. Only menus set as a Blu-ray pop-up menu are listed (their first pages).
        let mut popups: Vec<(Option<u64>, String)> = vec![(None, tl!("Not set").to_string())];
        popups.extend(
            self.session
                .project
                .menus
                .values()
                .filter(|menu| menu.popup && menu.page_of.is_none())
                .map(|menu| (Some(menu.id.0), menu.name.clone())),
        );
        let current = match timeline.popup_menu {
            disccraft_project::Link::Menu { id: menu, .. } => {
                Some(self.session.project.menu_root(menu).0)
            }
            _ => None,
        };
        let borrowed: Vec<(Option<u64>, &str)> = popups
            .iter()
            .map(|(value, name)| (*value, name.as_str()))
            .collect();
        let popup_field = ui.scope(|ui| {
            choice_row(
                ui,
                tl!("Pop-up Menu:"),
                "timeline_popup_menu",
                current,
                &borrowed,
            )
        });
        let _ = popup_field.response.tip(tl!(
            "The Blu-ray pop-up menu the remote's Pop-up Menu button opens over this timeline (menus set as a Blu-ray pop-up menu)"
        ));
        if let Some(menu) = popup_field.inner {
            let _ = self.run_command(
                "timeline.setPopupMenu",
                serde_json::json!({ "timeline": id.0, "menu": menu }),
            );
        }
        self.user_ops_row(
            ui,
            crate::user_ops::UserOpsTarget::Timeline(id),
            &timeline.prohibited_ops,
        );
        ui.divider();

        let video = self.asset_display_name(timeline.video);
        // The whole timeline: its clips added up.
        let seconds = Some(self.timeline_seconds(timeline.id)).filter(|seconds| *seconds > 0.0);
        let source_fps = self.asset_probe(timeline.video).fps;
        let standard = self.session.project.settings.standard;
        let (width, height) = frame_size(standard);

        // Encore と同じく、エンコード後のサイズ（ディスクの使用量の見積もり。まだなければ --）。
        let size = self
            .usage
            .as_ref()
            .and_then(|usage| usage.timelines.get(&id.0))
            .map_or_else(
                || "--".to_owned(),
                |bytes| crate::build_panel::format_bytes(*bytes),
            );
        // Encore と同じく縦横比のラジオボタン。選ぶとこのタイムラインだけの設定になる。
        let wide = timeline.wide(&self.session.project.settings);
        if let Some(choice) = radio_row(
            ui,
            tl!("Aspect ratio:"),
            wide,
            &[(false, "4:3"), (true, "16:9")],
            true,
        ) {
            let aspect = if choice { "16:9" } else { "4:3" };
            let _ = self.run_command(
                "timeline.setAspect",
                serde_json::json!({ "timeline": id.0, "aspect": aspect }),
            );
        }
        text_row(ui, tl!("Encoded Size:"), &size);
        text_row(ui, tl!("Video:"), &video);
        if let Some(seconds) = seconds {
            text_row(
                ui,
                tl!("Duration:"),
                &self.duration_text_at(seconds, source_fps),
            );
        }
        text_row(ui, tl!("Frame rate:"), &frame_rate_text(standard));
        text_row(ui, tl!("Dimensions:"), &format!("{width}x{height}"));
        text_row(ui, tl!("Audio tracks:"), &timeline.audio.len().to_string());
        text_row(
            ui,
            tl!("Subtitle tracks:"),
            &timeline.subtitles.len().to_string(),
        );
        text_row(ui, tl!("Chapters:"), &timeline.chapters.len().to_string());
        self.subtitle_color_rows(ui, id, &timeline);
    }

    /// Timeline ▸ Edit Timeline Color Set… (Encore: a dialog of the timeline's colour set): the rows the
    /// timeline's Properties have, in a dialog of their own.
    pub(crate) fn timeline_color_set_window(&mut self, ui: &mut Ui) {
        let Some(id) = self.timeline_color_set_dialog else {
            return;
        };
        let Some(timeline) = self.session.project.timeline(id).cloned() else {
            self.timeline_color_set_dialog = None;
            return;
        };
        // The colours apply as they are chosen: Close is the one answer.
        let answer = crate::widgets::dialog("timeline_color_set_dialog", tl!("Timeline Color Set"))
            .button(tl!("Close"), craft_ui::sections::DialogRole::Accept)
            .show(ui, |ui| {
                ui.set_width(460.0);
                ui.label(timeline.name.as_str());
                self.subtitle_color_rows(ui, id, &timeline);
            });
        if answer.accepted().is_some() {
            self.timeline_color_set_dialog = None;
        }
    }

    /// タイムラインカラーセット（Encore の「タイムラインカラーセットを編集」）: 3 つのグループの文字とストロークの色と
    /// 不透明度、字幕トラックごとのグループ。色を選んでいる間は手元に持ち、選び終えたら 1 回のコマンドにする。
    fn subtitle_color_rows(
        &mut self,
        ui: &mut Ui,
        id: TimelineId,
        timeline: &disccraft_project::Timeline,
    ) {
        self.color_set_rows(
            ui,
            ("timeline.setSubtitleColors", "timeline"),
            id.0,
            timeline.subtitle_colors,
        );
        // 字幕トラックごとのグループ。
        for (track, subtitle) in timeline.subtitles.iter().enumerate() {
            let mut chosen = None;
            ui.horizontal(|ui| {
                prop_label(ui, &tlf!("Subtitle {n}:", n = track.saturating_add(1)));
                let group_name = |group: u8| tlf!("Group {n}", n = group.saturating_add(1));
                let width = field_width(ui, 0.0);
                chosen = crate::select::Choice::new(
                    tlf!("Subtitle {n}:", n = track.saturating_add(1)),
                    subtitle.group,
                )
                .options(
                    (0..disccraft_project::SubtitleColorSet::GROUPS)
                        .map(|group| (group, group_name(group))),
                )
                .unlisted(group_name(subtitle.group))
                .width(width)
                .show(ui)
                .picked;
            });
            if let Some(group) = chosen.filter(|group| *group != subtitle.group) {
                let _ = self.run_command(
                    "timeline.setSubtitleGroup",
                    json!({"timeline": id.0, "track": track, "group": group.saturating_add(1)}),
                );
            }
        }
    }

    /// タイムラインビューアで選ばれている、`id` のチャプターポイントの番号。
    fn focused_chapter(&self, id: TimelineId) -> Option<usize> {
        let (timeline, index) = self.chapter_focus?;
        let count = self.session.project.timeline(id)?.chapters.len();
        (timeline == id && index < count).then_some(index)
    }

    /// チャプターポイント（Encore と同じく、名前、チャプター番号、イン）。
    fn chapter_sheet(&mut self, ui: &mut Ui, id: TimelineId, index: usize) {
        sheet_title(ui, tl!("Chapter"));
        let Some(chapter) = self
            .session
            .project
            .timeline(id)
            .and_then(|timeline| timeline.chapters.get(index))
            .cloned()
        else {
            return;
        };
        let name = chapter_label(&chapter.name, index);
        let in_point = format_time(chapter.time, &self.session.project.settings);
        let poster = chapter
            .poster
            .map(|poster| format_time(poster, &self.session.project.settings))
            .unwrap_or_default();

        // 入力中でないときは、取り消しなどで変わった値に入力欄を合わせる。
        let name_id = ui.make_persistent_id("chapter_name");
        let in_id = ui.make_persistent_id("chapter_in");
        let poster_id = ui.make_persistent_id("chapter_poster");
        let key = (id.0, index);
        let changed = self.chapter_key != Some(key);
        self.chapter_key = Some(key);
        if changed || !ui.memory(|memory| memory.has_focus(name_id)) {
            self.chapter_name_value.clone_from(&name);
        }
        if changed || !ui.memory(|memory| memory.has_focus(in_id)) {
            self.chapter_in_value.clone_from(&in_point);
        }
        if changed || !ui.memory(|memory| memory.has_focus(poster_id)) {
            self.chapter_poster_value.clone_from(&poster);
        }

        ui.horizontal(|ui| {
            prop_label(ui, tl!("Name:"));
            let response = crate::widgets::Text::singleline(&mut self.chapter_name_value)
                .label(tl!("Name:"))
                .id_source(name_id)
                .edit_target((id.0, index))
                .desired_width(field_width(ui, 0.0))
                .show(ui);
            if response.committed() && self.chapter_name_value.trim() != name.trim() {
                let typed = self.chapter_name_value.clone();
                let _ = self.run_command(
                    "timeline.renameChapter",
                    json!({"timeline": id.0, "chapter": index, "name": typed}),
                );
            }
        });
        ui.divider();

        text_row(
            ui,
            tl!("Chapter Number:"),
            &index.saturating_add(1).to_string(),
        );
        // 最初のチャプターポイントはタイムラインの先頭から動かせない。
        if index == 0 {
            text_row(ui, tl!("In:"), &in_point);
        } else {
            ui.horizontal(|ui| {
                prop_label(ui, tl!("In:"));
                let response = crate::widgets::Text::singleline(&mut self.chapter_in_value)
                    .label(tl!("In:"))
                    .id_source(in_id)
                    .edit_target((id.0, index))
                    .desired_width(field_width(ui, 0.0).min(FIELD_WIDTH))
                    .show(ui);
                if response.committed() && self.chapter_in_value.trim() != in_point {
                    let typed = self.chapter_in_value.trim().to_owned();
                    let moved = self.run_command(
                        "timeline.moveChapter",
                        json!({"timeline": id.0, "chapter": index, "timecode": typed}),
                    );
                    // 時刻の順に並べ直されるので、移った先の番号を選び直す。
                    let new_index = moved
                        .as_ref()
                        .and_then(|value| value.get("chapter"))
                        .and_then(serde_json::Value::as_u64)
                        .and_then(|value| usize::try_from(value).ok());
                    if let Some(new_index) = new_index {
                        self.chapter_focus = Some((id, new_index));
                        set_selected_chapter(ui.ctx(), id, Some(new_index));
                    }
                }
            });
        }
        // ポスターフレーム（Encore と同じタイムコードの欄。空にするとチャプターの頭に戻る）。
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Poster Frame:"));
            let response = crate::widgets::Text::singleline(&mut self.chapter_poster_value)
                .label(tl!("Poster Frame:"))
                .id_source(poster_id)
                .edit_target((id.0, index))
                .desired_width(field_width(ui, 0.0).min(FIELD_WIDTH))
                .hint_text(in_point.as_str())
                .show(ui);
            if response.committed() && self.chapter_poster_value.trim() != poster {
                let typed = self.chapter_poster_value.trim().to_owned();
                let params = if typed.is_empty() {
                    json!({"timeline": id.0, "chapter": index, "time": serde_json::Value::Null})
                } else {
                    json!({"timeline": id.0, "chapter": index, "timecode": typed})
                };
                let _ = self.run_command("timeline.setPosterFrame", params);
            }
        });
        // M13.18: another video for players below a parental level (a DVD parental block, M13.17; M6.548: a
        // Blu-ray's parental versions too).
        ui.divider();
        self.chapter_parental_rows(ui, id, index);
    }

    /// The chapter's parental alternative (M13.18): the video a player set below the level plays in the chapter's
    /// place, and the level (2 to 8; 8 when a video is first chosen).
    fn chapter_parental_rows(&mut self, ui: &mut Ui, id: TimelineId, index: usize) {
        let current = self.session.project.timeline(id).and_then(|timeline| {
            timeline
                .parental_chapters
                .iter()
                .find(|parental| parental.chapter == index)
                .copied()
        });
        let videos = self.assets_of(disccraft_project::AssetKind::Video);
        let asset = current.map(|parental| parental.alternative);
        let level = current.map_or(8, |parental| parental.level);
        let shown = asset
            .and_then(|asset| videos.iter().find(|(video, _)| *video == asset))
            .map_or_else(|| tl!("None").to_owned(), |(_, name)| name.clone());
        let mut chosen = (asset, level);
        let _ = ui
            .horizontal(|ui| {
                prop_label(ui, tl!("Parental Alternative:"));
                // M6.526: a video dropped here becomes the alternative.
                let slot = crate::pickwhip::AssetSlot::ChapterParental {
                    timeline: id,
                    chapter: index,
                };
                self.asset_pick_whip(ui, slot);
                let width = field_width(ui, 0.0);
                let field = crate::select::Choice::new(tl!("Parental Alternative:"), chosen.0)
                    .option(None, tl!("None"))
                    .options(videos.iter().map(|(video, name)| (Some(*video), name.clone())))
                    .unlisted(shown)
                    .width(width)
                    .show(ui);
                if let Some(video) = field.picked {
                    chosen.0 = video;
                }
                crate::pickwhip::mark_asset_source(ui, slot, field.response.rect);
            })
            .response
            .tip(tl!(
                "The video a player set below the level plays in this chapter's place (a DVD parental block)"
            ));
        let _ = ui
            .add_enabled_ui(chosen.0.is_some(), |ui| {
                ui.horizontal(|ui| {
                    prop_label(ui, tl!("For Levels Below:"));
                    let width = field_width(ui, 0.0);
                    if let Some(level) = crate::select::Choice::new(tl!("For Levels Below:"), chosen.1)
                        .options((2..=8u8).map(|choice| (choice, choice.to_string())))
                        .unlisted(chosen.1.to_string())
                        .width(width)
                        .show(ui)
                        .picked
                    {
                        chosen.1 = level;
                    }
                });
            })
            .response
            .tip(tl!(
                "Players set below this parental level play the alternative; players at it or above, and players with no level set, play the chapter"
            ))
            .disabled_tip(tl!("Choose an alternative video first"));
        if chosen != (asset, level) {
            let params = match chosen.0 {
                Some(video) => json!({
                    "timeline": id.0, "chapter": index, "level": chosen.1, "asset": video.0
                }),
                None => {
                    json!({"timeline": id.0, "chapter": index, "level": serde_json::Value::Null})
                }
            };
            let _ = self.run_command("timeline.setParentalChapter", params);
        }
    }

    /// メニュービューアで選ばれている、`id` のメニューのボタンの番号。
    fn focused_button(&self, id: MenuId) -> Option<usize> {
        let index = self.primary_button()?;
        let count = self.session.project.menu(id)?.buttons.len();
        (index < count).then_some(index)
    }

    /// メニュー（Encore の「基本」タブにあたる項目のうち DiscCraft にあるもの）。
    fn menu_sheet(&mut self, ui: &mut Ui, id: MenuId) {
        sheet_title(ui, tl!("Menu"));
        let Some(menu) = self.session.project.menu(id).cloned() else {
            return;
        };
        // Encore の 基本 / モーション / ポップアップ のタブ。
        let tab_id = egui::Id::unique("menu_sheet_tab");
        let mut tab = ui.data(|data| data.get_temp::<u8>(tab_id)).unwrap_or(0);
        if let Some(picked) = crate::widgets::segmented(
            ui,
            tl!("Menu"),
            tab,
            [(0_u8, tl!("Basic")), (1, tl!("Motion")), (2, tl!("Pop-up"))],
        ) {
            tab = picked;
        }
        ui.data_mut(|data| data.insert_temp(tab_id, tab));
        ui.divider();
        match tab {
            1 => {
                self.menu_motion_rows(ui, &menu);
                return;
            }
            2 => {
                self.menu_popup_rows(ui, &menu);
                return;
            }
            _ => {}
        }
        self.name_row(ui);
        self.description_row(ui, "menu", id.0, &menu.description);
        ui.divider();
        // Encore の「基本」と同じく名前の次にエンドアクション。デュレーションは「モーション」の項目。
        let targets = link_targets(&self.session.project, true);
        let port = Port::EndAction(NodeId::Menu(id));
        // M6.528: a menu can resume the title it was called from (its override cannot, as in Encore).
        let resumable = with_resume(&targets);
        if let Some(link) =
            self.link_row(ui, tl!("End Action:"), port, &menu.end_action, &resumable)
        {
            self.set_menu_end_action(id, &link);
        }
        // 上書き: エンドアクションの先のタイトルが終わったあとの行き先（Encore のメニューの「上書き」）。
        let can_override = menu.end_action.plays_title();
        let current = menu.override_link.clone().unwrap_or(Link::NotSet);
        let mut chosen = None;
        let _ = ui
            .add_enabled_ui(can_override, |ui| {
                chosen = self.link_row(
                    ui,
                    tl!("Override:"),
                    Port::MenuOverride(id),
                    &current,
                    &targets,
                );
            })
            .response
            .disabled_tip(tl!(
                "Set the end action to a timeline, slideshow or playlist first"
            ));
        if let Some(link) = chosen {
            let _ = self.run_link_command_pub(
                "menu.setOverride",
                serde_json::json!({ "menu": id.0 }),
                &link,
            );
        }
        ui.divider();
        let buttons: Vec<(usize, String)> = menu
            .buttons
            .iter()
            .enumerate()
            .map(|(index, button)| (index, button_title(index, &button.label)))
            .collect();
        let current = usize::try_from(menu.default_button).unwrap_or(usize::MAX);
        let current_text = buttons
            .iter()
            .find(|(index, _)| *index == current)
            .map_or_else(|| tl!("None").to_owned(), |(_, text)| text.clone());
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Default button:"));
            let width = field_width(ui, 0.0);
            let chosen = crate::select::Choice::new(tl!("Default button:"), current)
                .options(buttons.iter().cloned())
                .unlisted(current_text)
                .width(width)
                .show(ui)
                .picked;
            if let Some(index) = chosen {
                self.set_default_button(id, index);
            }
        });
        // Encore の「オフセット」: リモコンの数字キーで数えるボタンの番号の始まり（チャプターの 2 ページ目を 7 から、など）。
        let mut offset = menu.button_offset;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Offset:"));
            let response = ui.add(
                crate::widgets::Number::new(&mut offset)
                    .range(0..=disccraft_project::MAX_BUTTON_OFFSET),
            );
            if (response.drag_stopped() || (response.changed() && !response.dragged()))
                && offset != menu.button_offset
            {
                let _ = self.run_command(
                    "menu.setButtonOffset",
                    serde_json::json!({ "menu": id.0, "offset": offset }),
                );
            }
        });
        // Encore の「カラーセット」: 自動（ハイライトの色から）/ メニューの初期設定（このメニューのセット）。
        let own = menu.color_set.is_some();
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Color Set:"));
            let width = field_width(ui, 0.0);
            let chosen = crate::select::Choice::new(tl!("Color Set:"), own)
                .option(false, tl!("Automatic"))
                .option(true, tl!("Menu Default"))
                .width(width)
                .show(ui)
                .picked;
            if let Some(own_set) = chosen {
                let set = if own_set {
                    serde_json::to_value(menu.color_set_or_default())
                        .unwrap_or(serde_json::Value::Null)
                } else {
                    serde_json::Value::Null
                };
                let _ = self.run_command(
                    "menu.replaceColorSet",
                    serde_json::json!({ "menu": id.0, "colorSet": set }),
                );
            }
        });
        // Encore の「ボタンのルートを自動設定」: 外すとボタンのシートで上下左右の行き先を選べる。
        let mut auto_route = menu.auto_route;
        ui.horizontal(|ui| {
            prop_label(ui, "");
            if ui
                .check(&mut auto_route, tl!("Automatically Route Buttons"))
                .changed()
            {
                let _ = self.run_command(
                    "menu.setAutoRoute",
                    serde_json::json!({ "menu": id.0, "on": auto_route }),
                );
            }
        });
        self.user_ops_row(
            ui,
            crate::user_ops::UserOpsTarget::Menu(id),
            &menu.prohibited_ops,
        );
        ui.divider();
        // Encore と同じ 4:3 / 16:9 のラジオボタン。DVD のメニューはすべて最初のメニューの縦横比になる。
        if let Some(wide) = radio_row(
            ui,
            tl!("Aspect ratio:"),
            menu.widescreen,
            &[(false, "4:3"), (true, "16:9")],
            true,
        ) {
            let aspect = if wide { "16:9" } else { "4:3" };
            let _ = self.run_command(
                "menu.setAspect",
                serde_json::json!({ "menu": id.0, "aspect": aspect }),
            );
        }
        ui.divider();
        // Encore の ハイライトをリッチカラーで書き出し（Blu-ray のハイライトを 256 色の絵に）。
        let mut rich = menu.rich_highlights;
        let changed = ui
            .horizontal(|ui| {
                prop_label(ui, "");
                ui.check(&mut rich, tl!("Export Highlights in Rich Color"))
                    .tip(tl!(
                        "When enabled, rich color highlights are exported for Blu-ray as 256-color images."
                    ))
                    .changed()
            })
            .inner;
        if changed {
            let _ = self.run_command(
                "menu.setRichHighlights",
                serde_json::json!({ "menu": id.0, "on": rich }),
            );
        }
        // ここから下は Encore ではレイヤーやパネルで決める DiscCraft の項目（ボタンの文字のフォント、背景、
        // ハイライトの色）。
        ui.divider();
        if let Some(font) = self.font_row(ui, "menu_label_font", menu.label_font.as_deref()) {
            let _ = self.run_command(
                "menu.setLabelFont",
                serde_json::json!({ "menu": id.0, "font": font }),
            );
        }
        self.menu_look_rows(ui, &menu);
        ui.divider();
        text_row(ui, tl!("Buttons:"), &menu.buttons.len().to_string());
    }

    /// The menu sheet's モーション tab (Encore): the background video, its loop, the menu's audio and duration.
    fn menu_motion_rows(&mut self, ui: &mut Ui, menu: &disccraft_project::Menu) {
        use disccraft_project::MenuBackground;
        let videos = self.assets_of(disccraft_project::AssetKind::Video);
        let current = match menu.background {
            MenuBackground::Video { asset, .. } => Some(asset),
            _ => None,
        };
        let shown = current
            .and_then(|asset| videos.iter().find(|(video, _)| *video == asset))
            .map_or_else(|| tl!("None").to_owned(), |(_, name)| name.clone());
        let mut chosen: Option<Option<AssetId>> = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Video:"));
            self.asset_pick_whip(ui, crate::pickwhip::AssetSlot::MenuVideo(menu.id));
            let width = field_width(ui, 0.0);
            let field = crate::select::Choice::new(tl!("Video:"), current)
                .option(None, tl!("None"))
                .options(
                    videos
                        .iter()
                        .map(|(asset, name)| (Some(*asset), name.clone())),
                )
                .unlisted(shown)
                .width(width)
                .show(ui);
            chosen = field.picked;
            crate::pickwhip::mark_asset_source(
                ui,
                crate::pickwhip::AssetSlot::MenuVideo(menu.id),
                field.response.rect,
            );
        });
        match chosen.filter(|choice| *choice != current) {
            Some(Some(asset)) => {
                let seconds = match menu.background {
                    MenuBackground::Video { seconds, .. } => seconds,
                    _ => DEFAULT_LOOP_SECONDS,
                };
                self.set_background_video(menu.id, asset, seconds);
            }
            // なし: 動かない背景に戻す。PSD から作ったメニューは PSD に（M6.402）、ほかは色に。
            Some(None) => match menu.background {
                MenuBackground::Video {
                    layers: Some(document),
                    ..
                } => self.set_background_image(menu.id, document),
                _ => self.set_background_color(menu.id),
            },
            _ => {}
        }
        if let MenuBackground::Video { asset, seconds, .. } = menu.background {
            self.loop_row(ui, menu.id, asset, seconds);
        }
        self.menu_audio_row(ui, menu);
        self.duration_row(ui, menu);
        ui.divider();
        self.motion_buttons_row(ui, menu);
        self.loop_point_row(ui, menu);
        self.loops_row(ui, menu);
    }

    /// Encore の モーションボタン: ビデオサムネールのボタンを動かす（メニューの全部のボタン）。
    fn motion_buttons_row(&mut self, ui: &mut Ui, menu: &disccraft_project::Menu) {
        let mut on = menu.animate_buttons;
        let changed = ui
            .horizontal(|ui| {
                prop_label(ui, "");
                ui.check(&mut on, tl!("Motion Buttons"))
                    .tip(tl!("Set menu buttons to motion buttons"))
                    .changed()
            })
            .inner;
        if changed {
            let _ = self.run_command(
                "menu.setAnimateButtons",
                serde_json::json!({ "menu": menu.id.0, "on": on }),
            );
        }
    }

    /// Encore の ループポイント: 2 回目からはここから流す（空ならはじめから）。ビデオの背景か、モーションボタンの
    /// とき。
    fn loop_point_row(&mut self, ui: &mut Ui, menu: &disccraft_project::Menu) {
        let video = matches!(
            menu.background,
            disccraft_project::MenuBackground::Video { .. }
        ) || menu.animate_buttons;
        let text = menu.loop_point.map_or_else(String::new, |point| {
            disccraft_project::format_time(point, &self.session.project.settings)
        });
        let mut typed = None;
        ui.add_enabled_ui(video, |ui| {
            ui.horizontal(|ui| {
                prop_label(ui, tl!("Loop Point:"));
                typed =
                    committed_text(ui, &format!("menu_loop_point_{}", menu.id.0), &text, false).1;
            });
        });
        if let Some(text) = typed.filter(|typed| typed.trim() != text) {
            let value = if text.trim().is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(text.trim().to_owned())
            };
            let _ = self.run_command(
                "menu.setLoopPoint",
                serde_json::json!({ "menu": menu.id.0, "timecode": value }),
            );
        }
    }

    /// Encore の ループ回数: なし / 2 / 3 / 17 / 20 / 40 / 128 / 1024 / 無限（数は打ち込める）。モーションメニュー
    /// （ビデオか音声のあるメニュー）のときだけ選べる。
    fn loops_row(&mut self, ui: &mut Ui, menu: &disccraft_project::Menu) {
        use disccraft_project::MenuLoops;
        let motion = matches!(
            menu.background,
            disccraft_project::MenuBackground::Video { .. }
        ) || menu.audio.is_some()
            || menu.animate_buttons;
        let current = menu.effective_loops();
        let label = |loops: MenuLoops| match loops {
            MenuLoops::Once => tl!("None").to_owned(),
            MenuLoops::Times(n) => n.to_string(),
            MenuLoops::Forever => tl!("Infinite").to_owned(),
        };
        let mut chosen: Option<MenuLoops> = None;
        ui.add_enabled_ui(motion, |ui| {
            ui.horizontal(|ui| {
                prop_label(ui, tl!("Loop #:"));
                let choices = [
                    MenuLoops::Once,
                    MenuLoops::Times(2),
                    MenuLoops::Times(3),
                    MenuLoops::Times(17),
                    MenuLoops::Times(20),
                    MenuLoops::Times(40),
                    MenuLoops::Times(128),
                    MenuLoops::Times(1024),
                    MenuLoops::Forever,
                ];
                if let Some(choice) = crate::select::Choice::new(tl!("Loop #:"), current)
                    .options(choices.map(|choice| (choice, label(choice))))
                    .unlisted(label(current))
                    .width(90.0)
                    .show(ui)
                    .picked
                {
                    chosen = Some(choice);
                }
                // Encore と同じく、ほかの回数も打ち込める。
                if let MenuLoops::Times(times) = current {
                    let mut value = times;
                    let response = ui.add(
                        crate::widgets::Number::new(&mut value)
                            .range(2..=disccraft_project::MAX_MENU_LOOPS),
                    );
                    if (response.drag_stopped() || (response.changed() && !response.dragged()))
                        && value != times
                    {
                        chosen = Some(MenuLoops::Times(value));
                    }
                }
            });
        });
        if menu.end_action == Link::NotSet && motion {
            ui.weak(tl!(
                "Without an end action the menu repeats (None: it stops on the last picture)."
            ));
        }
        if let Some(loops) = chosen.filter(|loops| *loops != current) {
            let value = match loops {
                MenuLoops::Once => serde_json::json!("once"),
                MenuLoops::Forever => serde_json::json!("forever"),
                MenuLoops::Times(n) => serde_json::json!(n),
            };
            let _ = self.run_command(
                "menu.setLoops",
                serde_json::json!({ "menu": menu.id.0, "loops": value }),
            );
        }
    }

    /// The menu sheet's ポップアップ tab (Encore): "Set as Blu-ray Pop-up Menu".
    fn menu_popup_rows(&mut self, ui: &mut Ui, menu: &disccraft_project::Menu) {
        let mut popup = menu.popup;
        ui.horizontal(|ui| {
            prop_label(ui, "");
            if ui
                .check(&mut popup, tl!("Set as Blu-ray Pop-up Menu"))
                .changed()
            {
                let _ = self.run_command(
                    "menu.setPopup",
                    serde_json::json!({ "menu": menu.id.0, "on": popup }),
                );
            }
        });
        ui.divider();
        // Encore の 背景 タイムライン / 背景フレーム: ビューアでポップアップをそのタイムラインの絵の上に見せる。
        // M6.579: Encore lists only the timelines this pop-up opens over (their Pop-up Menu); one chosen before
        // stays listed.
        let root = self.session.project.menu_root(menu.id);
        let project = &self.session.project;
        let timelines: Vec<(disccraft_project::TimelineId, String)> = project
            .timelines
            .iter()
            .filter(|(id, timeline)| {
                project
                    .timeline_popup(timeline)
                    .is_some_and(|popup| project.menu_root(popup) == root)
                    || menu
                        .popup_background
                        .is_some_and(|background| background.timeline == **id)
            })
            .map(|(id, timeline)| (*id, timeline.name.clone()))
            .collect();
        let current = menu.popup_background.map(|background| background.timeline);
        let shown = current
            .and_then(|id| timelines.iter().find(|(timeline, _)| *timeline == id))
            .map_or_else(|| tl!("None").to_owned(), |(_, name)| name.clone());
        let mut chosen: Option<Option<disccraft_project::TimelineId>> = None;
        let mut typed: Option<String> = None;
        ui.add_enabled_ui(menu.popup, |ui| {
            ui.horizontal(|ui| {
                prop_label(ui, tl!("Background Timeline:"));
                let width = field_width(ui, 0.0);
                chosen = crate::select::Choice::new(tl!("Background Timeline:"), current)
                    .option(None, tl!("None"))
                    .options(
                        timelines
                            .iter()
                            .map(|(timeline, name)| (Some(*timeline), name.clone())),
                    )
                    .unlisted(shown.clone())
                    .width(width)
                    .show(ui)
                    .picked;
            });
            ui.add_enabled_ui(current.is_some(), |ui| {
                ui.horizontal(|ui| {
                    prop_label(ui, tl!("Background Frame:"));
                    let text = menu
                        .popup_background
                        .map_or_else(String::new, |background| {
                            disccraft_project::format_time(
                                background.time,
                                &self.session.project.settings,
                            )
                        });
                    typed = committed_text(
                        ui,
                        &format!("menu_popup_frame_{}", menu.id.0),
                        &text,
                        false,
                    )
                    .1;
                });
            });
        });
        if let Some(timeline) = chosen.filter(|timeline| *timeline != current) {
            let _ = self.run_command(
                "menu.setPopupBackground",
                serde_json::json!({ "menu": menu.id.0, "timeline": timeline.map(|id| id.0) }),
            );
        }
        if let (Some(text), Some(timeline)) = (typed, current) {
            let _ = self.run_command(
                "menu.setPopupBackground",
                serde_json::json!({ "menu": menu.id.0, "timeline": timeline.0, "timecode": text.trim() }),
            );
        }
        ui.label(tl!(
            "A Blu-ray pop-up menu opens over the video of the timelines that choose it as their Pop-up Menu (in the timeline's properties). On a DVD, and when this is off, it is an ordinary menu."
        ));
        ui.label(tl!(
            "To see how the pop-up looks over the video, choose one of those timelines and a frame above (the viewer only)."
        ));
    }

    /// The disc's aspect ratio: every title takes it (the timelines' own aspects are reset to follow it; the
    /// monitor shows the new shape at once). Menus keep theirs.
    fn set_widescreen(&mut self, wide: bool) {
        let aspect = if wide { "16:9" } else { "4:3" };
        let _ = self.run_command("disc.setAspect", serde_json::json!({ "aspect": aspect }));
    }

    /// デュレーション: 静止メニューは「静止」（ボタンが押されるまで）か秒数。過ぎるとエンドアクションへ。
    /// モーションメニューは動画の長さで、1 回流れたらエンドアクションへ（なければ繰り返す）。
    fn duration_row(&mut self, ui: &mut Ui, menu: &disccraft_project::Menu) {
        if let disccraft_project::MenuBackground::Video { seconds, .. } = menu.background {
            text_row(ui, tl!("Duration:"), &tlf!("{n} s (motion)", n = seconds));
            return;
        }
        let key = egui::Id::unique("menu_duration").with(menu.id.0);
        let mut still = menu.duration_seconds.is_none();
        // Encore: モーションボタンにすると デュレーション は 15 秒になり、無限に保持する は選べなくなる（チェックは残る）。
        let animated = menu.animate_buttons;
        // ドラッグ中の値は画面のメモリーに置き、離したときに 1 回だけ確定する（取り消しが 1 回で済むように）。
        let mut seconds = ui
            .ctx()
            .data(|data| data.get_temp::<u32>(key))
            .or(menu.duration_seconds)
            .unwrap_or(if animated {
                disccraft_project::MOTION_BUTTONS_SECONDS
            } else {
                DEFAULT_MENU_SECONDS
            });
        let mut chosen = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Duration:"));
            if ui
                .add_enabled_ui(!animated, |ui| ui.check(&mut still, tl!("Still")))
                .inner
                .changed()
            {
                chosen = Some((!still).then_some(seconds));
            }
            if !still || animated {
                let response = ui.add(
                    crate::widgets::Number::new(&mut seconds)
                        .range(1..=disccraft_project::MAX_MENU_SECONDS)
                        .suffix(tl!(" s")),
                );
                if response.dragged() {
                    ui.ctx().data_mut(|data| data.insert_temp(key, seconds));
                } else if response.drag_stopped() || response.changed() {
                    ui.ctx().data_mut(|data| data.remove::<u32>(key));
                    chosen = Some(Some(seconds));
                }
            }
        });
        // A menu with audio plays again when the time is up (the Loop # row says so).
        if !still && !animated && menu.audio.is_none() && menu.end_action == Link::NotSet {
            ui.weak(tl!(
                "Set an end action to leave the menu when the time is up."
            ));
        }
        if let Some(value) = chosen.filter(|value| *value != menu.duration_seconds) {
            self.set_menu_duration(menu.id, value);
        }
    }

    /// 背景の色と画像、ハイライトの色。
    fn menu_look_rows(&mut self, ui: &mut Ui, menu: &disccraft_project::Menu) {
        self.sync_menu_colors(menu);
        self.background_rows(ui, menu);

        // カラーセット（Encore）: ハイライトグループ 1〜3 の選択時 / アクティベート時の色。グループ 1 の選択時が
        // 従来のハイライトの色。
        let set = menu.color_set_or_default();
        let mut change: Option<(u8, Option<[u8; 3]>, Option<[u8; 3]>)> = None;
        for (index, group) in set.groups.iter().enumerate() {
            let number = u8::try_from(index.saturating_add(1)).unwrap_or(1);
            ui.horizontal(|ui| {
                prop_label(ui, &tlf!("Highlight {n}:", n = number));
                let mut selected = crate::app::rgb_to_f32(group.selected);
                if ui
                    .color_well(tl!("Color:"), &mut selected)
                    .tip(tl!("Selected"))
                    .changed()
                {
                    change = Some((number, Some(crate::app::rgb_from_f32(selected)), None));
                }
                ui.label(tl!("Activated:"));
                let mut activated = crate::app::rgb_to_f32(group.activated);
                if ui
                    .color_well(tl!("Color:"), &mut activated)
                    .tip(tl!("Activated"))
                    .changed()
                {
                    change = Some((number, None, Some(crate::app::rgb_from_f32(activated))));
                }
            });
        }
        if let Some((group, selected, activated)) = change {
            let mut params = serde_json::Map::new();
            let _ = params.insert("menu".to_owned(), serde_json::Value::from(menu.id.0));
            let _ = params.insert("group".to_owned(), serde_json::Value::from(group));
            if let Some([r, g, b]) = selected {
                let _ = params.insert(
                    "selected".to_owned(),
                    serde_json::Value::from(format!("#{r:02X}{g:02X}{b:02X}")),
                );
            }
            if let Some([r, g, b]) = activated {
                let _ = params.insert(
                    "activated".to_owned(),
                    serde_json::Value::from(format!("#{r:02X}{g:02X}{b:02X}")),
                );
            }
            let _ = self.run_command("menu.setColorSet", serde_json::Value::Object(params));
        }
    }

    /// ボタンのシートの 文字 タブ: ボタンの文字のフォントスタイルと書式（Encore の文字パネル）。フォントは
    /// メニューのボタンの文字のフォント（基本 タブ）。
    pub(crate) fn button_character_rows(
        &mut self,
        ui: &mut Ui,
        id: MenuId,
        index: usize,
        button: &disccraft_project::Button,
    ) {
        let family = self
            .session
            .project
            .menu(id)
            .and_then(|menu| menu.label_font.clone());
        if let Some(style) = crate::menu_text::font_style_row(
            ui,
            "button_label_font_style",
            family.as_deref(),
            button.label_font_style.as_deref(),
        ) {
            let _ = self.run_command(
                "button.setLabelFormat",
                serde_json::json!({ "menu": id.0, "button": index, "fontStyle": style }),
            );
        }
        if let Some(fields) = self.format_rows(ui, button.label_format) {
            let mut params = serde_json::json!({ "menu": id.0, "button": index });
            if let (Some(params), Some(fields)) = (params.as_object_mut(), fields.as_object()) {
                for (key, value) in fields {
                    let _ = params.insert(key.clone(), value.clone());
                }
            }
            let _ = self.run_command("button.setLabelFormat", params);
        }
    }

    /// ボタンのシートの トランジション タブ（Encore）: ボタンを押したあと、リンク先の前に再生するビデオ。
    fn button_transition_rows(
        &mut self,
        ui: &mut Ui,
        id: MenuId,
        index: usize,
        button: &disccraft_project::Button,
    ) {
        let videos = self.assets_of(disccraft_project::AssetKind::Video);
        let current = button
            .transition
            .and_then(|asset| videos.iter().find(|(video, _)| *video == asset))
            .map_or_else(|| tl!("None").to_owned(), |(_, name)| name.clone());
        let mut chosen: Option<Option<disccraft_project::AssetId>> = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Asset:"));
            self.asset_pick_whip(
                ui,
                crate::pickwhip::AssetSlot::ButtonTransition { menu: id, index },
            );
            let width = field_width(ui, 0.0);
            let field = crate::select::Choice::new(tl!("Asset:"), button.transition)
                .option(None, tl!("None"))
                .options(
                    videos
                        .iter()
                        .map(|(asset, name)| (Some(*asset), name.clone())),
                )
                .unlisted(current.clone())
                .width(width)
                .show(ui);
            chosen = field.picked;
            crate::pickwhip::mark_asset_source(
                ui,
                crate::pickwhip::AssetSlot::ButtonTransition { menu: id, index },
                field.response.rect,
            );
        });
        if let Some(asset) = chosen.filter(|asset| *asset != button.transition) {
            let _ = self.run_command(
                "button.setTransition",
                serde_json::json!({ "menu": id.0, "button": index, "asset": asset.map(|asset| asset.0) }),
            );
        }
        ui.small(tl!(
            "Played after the button is activated, before its link."
        ));
    }

    /// ボタンの番号（Encore と同じく選んで変えられる。ほかのボタンは詰めて並べ直す）。
    fn number_row(&mut self, ui: &mut Ui, id: MenuId, index: usize) {
        let count = self
            .session
            .project
            .menu(id)
            .map_or(0, |menu| menu.buttons.len());
        let mut chosen = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Number:"));
            chosen = crate::select::Choice::new(tl!("Number:"), index)
                .options((0..count).map(|number| (number, number.saturating_add(1).to_string())))
                .unlisted(index.saturating_add(1).to_string())
                .width(60.0)
                .show(ui)
                .picked;
        });
        if let Some(to) = chosen.filter(|to| *to != index) {
            self.renumber_button(id, index, to);
        }
    }

    /// 背景: 色 / 画像（SVG や PSD も）/ 動画（モーションメニュー。ループの秒数）を選び、その中身を選ぶ。
    fn background_rows(&mut self, ui: &mut Ui, menu: &disccraft_project::Menu) {
        use disccraft_project::MenuBackground;
        let kind = match menu.background {
            MenuBackground::Color { .. } => 0,
            MenuBackground::Image { .. } => 1,
            MenuBackground::Video { .. } => 2,
        };
        let kinds = [tl!("Color"), tl!("Image"), tl!("Video")];
        // ビデオ（モーションメニュー）は モーション タブで選ぶ。ここでは今の状態を見せるだけ。
        let video_tab = kind == 2;
        let images = self.image_assets();
        let videos = self.assets_of(disccraft_project::AssetKind::Video);
        let mut chosen_kind = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Background:"));
            // M6.526: a picture or a video dropped here becomes the background.
            let slot = crate::pickwhip::AssetSlot::MenuBackground(menu.id);
            self.asset_pick_whip(ui, slot);
            let mut choice = crate::select::Choice::new(tl!("Background:"), kind).width(90.0);
            for (index, label) in kinds.iter().enumerate() {
                // 画像と動画は、そのアセットがあるときだけ選べる。
                let available = match index {
                    1 => !images.is_empty(),
                    2 => false,
                    _ => true,
                };
                choice.add_enabled(index, *label, available);
            }
            let field = choice.show(ui);
            chosen_kind = field.picked;
            crate::pickwhip::mark_asset_source(ui, slot, field.response.rect);
            if kind == 0 && ui.color_well(tl!("Color:"), &mut self.bg_color).changed() {
                self.set_background_color(menu.id);
            }
            if video_tab {
                ui.weak(tl!("(Motion tab)"));
            }
        });
        match chosen_kind.filter(|chosen| *chosen != kind) {
            Some(0) => self.set_background_color(menu.id),
            Some(1) => {
                if let Some((asset, _)) = images.first() {
                    self.set_background_image(menu.id, *asset);
                }
            }
            Some(2) => {
                if let Some((asset, _)) = videos.first() {
                    self.set_background_video(menu.id, *asset, DEFAULT_LOOP_SECONDS);
                }
            }
            _ => {}
        }

        match &menu.background {
            MenuBackground::Image { asset } => {
                if let Some(chosen) = asset_choice(
                    ui,
                    "menu_background_image",
                    tl!("Image:"),
                    &images,
                    Some(*asset),
                ) {
                    self.set_background_image(menu.id, chosen);
                }
            }
            MenuBackground::Video { .. } | MenuBackground::Color { .. } => {}
        }
    }

    /// モーションメニューのループの長さ（1〜30 秒）。ドラッグを離したときに 1 回だけ確定する。
    fn loop_row(&mut self, ui: &mut Ui, menu: MenuId, asset: AssetId, seconds: u32) {
        let key = egui::Id::unique("menu_loop_seconds").with(menu.0);
        let mut value = ui
            .ctx()
            .data(|data| data.get_temp::<u32>(key))
            .unwrap_or(seconds);
        let mut chosen = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Loop:"));
            let response = ui.add(
                crate::widgets::Number::new(&mut value)
                    .range(1..=MAX_LOOP_SECONDS)
                    .suffix(tl!(" s")),
            );
            if response.dragged() {
                ui.ctx().data_mut(|data| data.insert_temp(key, value));
            } else if response.drag_stopped() || response.changed() {
                ui.ctx().data_mut(|data| data.remove::<u32>(key));
                chosen = Some(value);
            }
        });
        if let Some(value) = chosen.filter(|value| *value != seconds) {
            self.set_background_video(menu, asset, value);
        }
    }

    /// オーディオ: メニューといっしょに流す音声（なし / 音声のアセット）。静止メニューは音声の長さで繰り返す。
    fn menu_audio_row(&mut self, ui: &mut Ui, menu: &disccraft_project::Menu) {
        let sounds = self.assets_of(disccraft_project::AssetKind::Audio);
        let current = menu
            .audio
            .and_then(|asset| sounds.iter().find(|(id, _)| *id == asset))
            .map_or_else(|| tl!("None").to_owned(), |(_, name)| name.clone());
        let mut chosen: Option<Option<AssetId>> = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Audio:"));
            self.asset_pick_whip(ui, crate::pickwhip::AssetSlot::MenuAudio(menu.id));
            let width = field_width(ui, 0.0);
            let shown = crate::select::Choice::new(tl!("Audio:"), menu.audio)
                .option(None, tl!("None"))
                .options(
                    sounds
                        .iter()
                        .map(|(asset, name)| (Some(*asset), name.clone())),
                )
                .unlisted(current.clone())
                .width(width)
                .show(ui);
            chosen = shown.picked;
            let field = shown.response;
            crate::pickwhip::mark_asset_source(
                ui,
                crate::pickwhip::AssetSlot::MenuAudio(menu.id),
                field.rect,
            );
        });
        if let Some(audio) = chosen.filter(|audio| *audio != menu.audio) {
            self.run_command(
                "menu.setAudio",
                serde_json::json!({ "menu": menu.id.0, "asset": audio.map(|asset| asset.0) }),
            );
        }
    }

    /// ボタン（メニュービューアでボタンを選んだとき）。ボタンテキスト、番号、リンク。
    fn button_sheet(&mut self, ui: &mut Ui, id: MenuId, index: usize) {
        sheet_title(ui, tl!("Button"));
        let count = self.selected_buttons.len();
        if count > 1 {
            // いくつも選んでいるときは、最後に選んだボタンのシートを出す。
            ui.label(tlf!("{n} buttons selected", n = count));
        }
        let Some(button) = self
            .session
            .project
            .menu(id)
            .and_then(|menu| menu.buttons.get(index))
            .cloned()
        else {
            return;
        };

        // Encore の 基本 / トランジション のタブ。文字 は Encore の文字パネル（ボタンの文字のレイヤー）に当たる。
        let tab_id = egui::Id::unique("button_sheet_tab");
        let mut tab = ui.data(|data| data.get_temp::<u8>(tab_id)).unwrap_or(0);
        if let Some(picked) = crate::widgets::segmented(
            ui,
            tl!("Button"),
            tab,
            [
                (0_u8, tl!("Basic")),
                (1, tl!("Transition")),
                (2, tl!("Character")),
            ],
        ) {
            tab = picked;
        }
        ui.data_mut(|data| data.insert_temp(tab_id, tab));
        ui.divider();
        match tab {
            1 => {
                self.button_transition_rows(ui, id, index, &button);
                return;
            }
            2 => {
                self.button_character_rows(ui, id, index, &button);
                // M6.342: the layer effects of the button's text.
                self.effects_row(ui, id, crate::effects_dialog::EffectsTarget::Button(index));
                return;
            }
            _ => {}
        }

        // 名前（Encore の「名前」。ボタンテキストと同期しているときはテキストに従う）。
        let name_key = format!("button_name_{}_{}", id.0, index);
        let mut typed_name = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Name:"));
            ui.add_enabled_ui(!button.sync_name && !button.name_from_link, |ui| {
                ui.set_max_width(208.0);
                typed_name = committed_text(ui, &name_key, &button.name, false).1;
            });
        });
        if let Some(name) = typed_name.filter(|name| !name.trim().is_empty()) {
            let _ = self.run_command(
                "button.setName",
                serde_json::json!({ "menu": id.0, "button": index, "name": name.trim() }),
            );
        }
        self.sync_button_label(id, index, &button.label);
        // M6.595: while nothing is typed, the field shows the button's text as it is now (after an undo too).
        let typing = matches!(&self.pending_text, Some(crate::app::PendingText::ButtonText { menu, button: typed, .. })
            if *menu == id && *typed == index);
        if !typing {
            self.button_label.clone_from(&button.label);
        }
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Button text:"));
            // 編集 ▸ 名前の変更… とキャンバスの右クリックの「名前の変更…」はここに来る。
            let response = crate::widgets::Text::singleline(&mut self.button_label)
                .label(tl!("Button text:"))
                .desired_width(field_width(ui, 0.0))
                .request_focus(self.focus_rename)
                .edit_target((id.0, index))
                .show(ui);
            if response.has_focus() {
                self.focus_rename = false;
            }
            // M6.593: Enter, Tab or a click elsewhere (a text typed and left with a click was lost).
            if response.committed() && self.button_label != button.label {
                self.set_button_label(id, index);
            }
            // M6.593: kept with its button until it is committed (a click that deselects the button runs first).
            let for_this = |pending: &Option<crate::app::PendingText>| {
                matches!(pending, Some(crate::app::PendingText::ButtonText { menu, button, .. })
                    if *menu == id && *button == index)
            };
            if !response.committed() && response.has_focus() && self.button_label != button.label {
                self.pending_text = Some(crate::app::PendingText::ButtonText {
                    menu: id,
                    button: index,
                    text: self.button_label.clone(),
                });
            } else if for_this(&self.pending_text) {
                self.pending_text = None;
            }
        });
        self.number_row(ui, id, index);
        // 種類（Encore のボタンの「種類」）: 標準 / チャプター / 次へ / 前へ / メイン。
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Kind:"));
            let width = field_width(ui, 0.0);
            let chosen = crate::select::Choice::new(tl!("Kind:"), button.kind)
                .options(
                    disccraft_project::ButtonKind::ALL.map(|kind| (kind, button_kind_label(kind))),
                )
                .width(width)
                .show(ui)
                .picked;
            if let Some(kind) = chosen {
                let _ = self.run_command(
                    "button.setKind",
                    serde_json::json!({ "menu": id.0, "button": index, "kind": kind.as_str() }),
                );
            }
        });
        // ハイライト（Encore のボタンの「ハイライト」）: カラーセットのグループ 1〜3。
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Highlight:"));
            let width = field_width(ui, 0.0);
            let chosen = crate::select::Choice::new(tl!("Highlight:"), button.highlight_group)
                .options((1..=3_u8).map(|group| (group, tlf!("Group {n}", n = group))))
                .unlisted(tlf!("Group {n}", n = button.highlight_group))
                .width(width)
                .show(ui)
                .picked;
            if let Some(group) = chosen {
                let _ = self.run_command(
                    "button.setHighlightGroup",
                    serde_json::json!({ "menu": id.0, "button": index, "group": group }),
                );
            }
        });
        self.route_rows(ui, id, index);
        ui.divider();

        let targets = link_targets(&self.session.project, true);
        let port = Port::Button { menu: id, index };
        // M6.528: a button can resume the title its menu was called from (its override cannot, as in Encore).
        let resumable = with_resume(&targets);
        if let Some(link) = self.link_row(ui, tl!("Link:"), port, &button.link, &resumable) {
            self.set_button_link(id, index, &link);
        }
        // 上書き: このボタンで再生したタイトルが終わったあとの行き先（リンクがタイトルのときだけ）。
        let can_override = button.link.plays_title();
        let current = button.override_link.clone().unwrap_or(Link::NotSet);
        let mut chosen = None;
        let _ = ui
            .add_enabled_ui(can_override, |ui| {
                chosen = self.link_row(
                    ui,
                    tl!("Override:"),
                    Port::ButtonOverride { menu: id, index },
                    &current,
                    &targets,
                );
            })
            .response
            .disabled_tip(tl!(
                "Set the link to a timeline, slideshow or playlist first"
            ));
        if let Some(link) = chosen {
            let _ = self.run_link_command_pub(
                "button.setOverride",
                serde_json::json!({ "menu": id.0, "button": index }),
                &link,
            );
        }
        // Encore のリンクの指定の「オーディオ」「字幕」: このボタンで飛ぶときに選ぶトラック。
        if let Some(audio) = audio_choice_row(ui, tl!("Audio:"), "button_audio", button.audio) {
            let _ = self.run_command(
                "button.setStreams",
                serde_json::json!({ "menu": id.0, "button": index, "audio": audio }),
            );
        }
        if let Some(subtitle) =
            subtitle_choice_row(ui, tl!("Subtitle:"), "button_subtitle", button.subtitle)
        {
            let _ = self.run_command(
                "button.setStreams",
                serde_json::json!({ "menu": id.0, "button": index, "subtitle": subtitle_value(subtitle) }),
            );
        }
        // 選んだだけで決定になるボタン（次のページへ、など）。
        let mut auto = button.auto_activate;
        ui.horizontal(|ui| {
            prop_label(ui, "");
            if ui.check(&mut auto, tl!("Auto Activate")).changed() {
                self.run_command(
                    "button.setAutoActivate",
                    crate::gui_params::auto_activate(id.0, index, auto),
                );
            }
        });
        // Encore の「テキストサブピクチャを作成」: ハイライトをボタンの文字の形にする（外すと枠）。
        let mut text_subpicture = button.text_subpicture;
        ui.horizontal(|ui| {
            prop_label(ui, "");
            if ui
                .check(&mut text_subpicture, tl!("Create Text Subpicture"))
                .changed()
            {
                let _ = self.run_command(
                    "button.setTextSubpicture",
                    serde_json::json!({ "menu": id.0, "button": index, "on": text_subpicture }),
                );
            }
        });
        // Encore の「ボタンテキストと名前を同期」「リンク先から名前を設定」。
        let mut sync = button.sync_name;
        let mut from_link = button.name_from_link;
        let mut options: Option<serde_json::Value> = None;
        ui.horizontal(|ui| {
            prop_label(ui, "");
            if ui
                .check(&mut sync, tl!("Sync Button Text and Name"))
                .changed()
            {
                options = Some(serde_json::json!({ "syncName": sync }));
            }
        });
        ui.horizontal(|ui| {
            prop_label(ui, "");
            if ui
                .check(&mut from_link, tl!("Set Name from Link"))
                .changed()
            {
                options = Some(serde_json::json!({ "nameFromLink": from_link }));
            }
        });
        if let Some(mut fields) = options
            && let Some(map) = fields.as_object_mut()
        {
            let _ = map.insert("menu".to_owned(), serde_json::Value::from(id.0));
            let _ = map.insert("button".to_owned(), serde_json::Value::from(index));
            let _ = self.run_command("button.setNameOptions", fields);
        }
    }

    /// ボタンのルート（上 / 下 / 左 / 右の行き先）。メニューが自動で決めているときは出さない。
    fn route_rows(&mut self, ui: &mut Ui, id: MenuId, index: usize) {
        let Some(menu) = self.session.project.menu(id) else {
            return;
        };
        if menu.auto_route {
            return;
        }
        let count = menu.buttons.len();
        let names: Vec<String> = menu
            .buttons
            .iter()
            .enumerate()
            .map(|(i, button)| {
                let text = if button.label.trim().is_empty() {
                    button.name.clone()
                } else {
                    button.label.clone()
                };
                format!("{}: {text}", i.saturating_add(1))
            })
            .collect();
        let current = disccraft_menu::button_routes(menu, &self.session.project.settings.routing)
            .get(index)
            .copied()
            .unwrap_or((0, 0, 0, 0));
        let directions = [
            ("up", tl!("Up:"), current.0),
            ("down", tl!("Down:"), current.1),
            ("left", tl!("Left:"), current.2),
            ("right", tl!("Right:"), current.3),
        ];
        let mut change: Option<(&str, u8)> = None;
        for (key, label, value) in directions {
            ui.horizontal(|ui| {
                prop_label(ui, label);
                let text = usize::from(value)
                    .checked_sub(1)
                    .and_then(|i| names.get(i).cloned())
                    .unwrap_or_else(|| tl!("None").to_owned());
                let width = field_width(ui, 0.0);
                let mut choice = crate::select::Choice::new(label, value)
                    .option(0, tl!("None"))
                    .unlisted(text)
                    .width(width);
                for (i, name) in names.iter().enumerate().take(count) {
                    choice.add(
                        u8::try_from(i.saturating_add(1)).unwrap_or(u8::MAX),
                        name.clone(),
                    );
                }
                if let Some(number) = choice.show(ui).picked {
                    change = Some((key, number));
                }
            });
        }
        if let Some((key, number)) = change {
            let _ = self.run_command(
                "button.setRoutes",
                serde_json::json!({ "menu": id.0, "button": index, key: number }),
            );
        }
    }

    /// スライドショー。
    /// スライドショー（Encore の「基本」: 名前、説明、エンドアクション、スライドのデュレーション、全体のデュレーション）。
    fn slideshow_sheet(&mut self, ui: &mut Ui, id: u64) {
        sheet_title(ui, tl!("Slideshow"));
        self.name_row(ui);

        let Some(slideshow) = self.session.project.slideshow(id).cloned() else {
            return;
        };
        self.description_row(ui, "slideshow", id, &slideshow.description);
        // スライドの字幕（字幕を作成）のカラーセット。
        self.color_set_rows(
            ui,
            ("slideshow.setSubtitleColors", "slideshow"),
            id,
            slideshow.subtitle_colors,
        );
        ui.divider();
        let targets = link_targets(&self.session.project, false);
        let port = Port::EndAction(NodeId::Slideshow(id));
        if let Some(link) = self.link_row(
            ui,
            tl!("End Action:"),
            port,
            &slideshow.end_action,
            &targets,
        ) {
            self.set_slideshow_end_action(id, &link);
        }
        self.slideshow_link_rows(ui, id, &slideshow, &targets);
        if let Some(level) =
            self.title_parental_level_row(ui, "slideshow_parental_level", slideshow.parental_level)
        {
            let _ = self.run_command(
                "slideshow.setParentalLevel",
                serde_json::json!({ "slideshow": id, "level": level }),
            );
        }
        ui.divider();
        ui.horizontal(|ui| {
            prop_label(ui, "");
            ui.scope(|ui| {
                crate::theme::item_gap_x(ui, crate::theme::TIGHT_GAP);
                self.slide_duration_row(ui, id, "sheet");
            });
        });
        ui.horizontal(|ui| {
            prop_label(ui, "");
            self.manual_advance_row(ui, id);
        });
        ui.divider();
        // Encore の「トランジション」タブ: トランジションとデュレーション。
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Transition:"));
            self.transition_combo(ui, id, "sheet");
        });
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Transition duration:"));
            ui.scope(|ui| {
                ui.set_max_width(FIELD_WIDTH + 8.0);
                self.transition_duration_row(ui, id, "sheet");
            });
        });
        ui.divider();

        let ticks = self.slideshow_ticks(id);
        text_row(ui, tl!("Slides:"), &slideshow.slides.len().to_string());
        text_row(
            ui,
            tl!("Total duration:"),
            &self.duration_text(ticks_to_seconds(ticks)),
        );
    }

    /// The slideshow's override and remote menu, and the operations it prohibits (M6.873; as a timeline's).
    fn slideshow_link_rows(
        &mut self,
        ui: &mut Ui,
        id: u64,
        slideshow: &disccraft_project::Slideshow,
        targets: &[(String, Link)],
    ) {
        let current = slideshow.override_link.clone().unwrap_or(Link::NotSet);
        let mut chosen = None;
        let _ = ui
            .add_enabled_ui(slideshow.end_action.plays_title(), |ui| {
                let port = Port::SlideshowOverride(id);
                chosen = self.link_row(ui, tl!("Override:"), port, &current, targets);
            })
            .response
            .disabled_tip(tl!(
                "Set the end action to a timeline, slideshow or playlist first"
            ));
        if let Some(link) = chosen {
            let _ = self.run_link_command_pub(
                "slideshow.setOverride",
                json!({ "slideshow": id }),
                &link,
            );
        }
        let remote_targets = link_targets(&self.session.project, true);
        if let Some(link) = self.link_row(
            ui,
            tl!("Remote Menu:"),
            Port::SlideshowMenuRemote(id),
            &slideshow.menu_remote,
            &remote_targets,
        ) {
            let _ = self.run_link_command_pub(
                "slideshow.setMenuRemote",
                json!({ "slideshow": id }),
                &link,
            );
        }
        self.user_ops_row(
            ui,
            crate::user_ops::UserOpsTarget::Slideshow(id),
            &slideshow.prohibited_ops,
        );
    }

    /// スライドのトランジションの行: 種類（スライドショーの設定と一致 / 各種類）と、独自のときの長さ。
    fn slide_transition_rows(
        &mut self,
        ui: &mut Ui,
        id: u64,
        index: usize,
        slideshow: &disccraft_project::Slideshow,
        slide: &disccraft_project::Slide,
    ) {
        use disccraft_project::TransitionKind;
        let own = slide.transition;
        let mut chosen: Option<Option<TransitionKind>> = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Transition:"));
            let current_text = match own {
                Some(transition) => crate::slideshow_view::transition_label(transition.kind),
                None => tl!("Match slideshow setting"),
            };
            chosen = crate::select::Choice::new(
                tl!("Transition:"),
                own.map(|transition| transition.kind),
            )
            .option(None, tl!("Match slideshow setting"))
            .options(
                TransitionKind::ALL
                    .map(|kind| (Some(kind), crate::slideshow_view::transition_label(kind))),
            )
            .unlisted(current_text)
            .width(field_width(ui, 0.0).min(200.0))
            .show(ui)
            .picked;
        });
        match chosen {
            Some(None) if own.is_some() => {
                let _ = self.run_command(
                    "slideshow.setSlideTransition",
                    json!({"slideshow": id, "slide": index, "kind": serde_json::Value::Null}),
                );
            }
            Some(Some(kind)) if own.map(|transition| transition.kind) != Some(kind) => {
                let _ = self.run_command(
                    "slideshow.setSlideTransition",
                    json!({"slideshow": id, "slide": index, "kind": kind.as_str()}),
                );
            }
            _ => {}
        }
        // 長さ: 独自のトランジションのときだけ変えられる（一致のときはスライドショーの長さを薄く）。
        let duration = format_time(
            own.map_or(slideshow.transition_duration, |transition| {
                transition.duration
            }),
            &self.session.project.settings,
        );
        let mut typed = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Transition duration:"));
            ui.add_enabled_ui(own.is_some(), |ui| {
                ui.set_max_width(FIELD_WIDTH + 8.0);
                typed = committed_text(
                    ui,
                    &format!("slide_transition_duration_{id}_{index}"),
                    &duration,
                    false,
                )
                .1;
            });
        });
        if let (Some(text), Some(transition)) = (typed, own) {
            let _ = self.run_command(
                "slideshow.setSlideTransition",
                json!({"slideshow": id, "slide": index, "kind": transition.kind.as_str(), "timecode": text.trim()}),
            );
        }
    }

    /// スライドショービューアで選んだ、`id` のスライドショーのスライドの番号。
    fn focused_slide(&self, id: u64) -> Option<usize> {
        let (show, index) = self.slide_focus?;
        let count = self.session.project.slideshow(id)?.slides.len();
        (show == id && index < count).then_some(index)
    }

    /// スライド（Encore の「基本」のうち DiscCraft にあるもの: 名前、場所、形式、デュレーション、スライドショーの
    /// 設定と一致、インポイント、アウトポイント）。
    fn slide_sheet(&mut self, ui: &mut Ui, id: u64, index: usize) {
        sheet_title(ui, tl!("Slide"));
        let Some(slideshow) = self.session.project.slideshow(id).cloned() else {
            return;
        };
        let Some(slide) = slideshow.slides.get(index).cloned() else {
            return;
        };
        let settings = self.session.project.settings.clone();
        let asset = self.session.project.assets.get(&slide.asset).cloned();
        let name = self.session.project.slide_name(&slide);
        let mut changed_name = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Name:"));
            changed_name = committed_text(ui, &format!("slide_name_{id}_{index}"), &name, false).1;
        });
        if let Some(name) = changed_name {
            let _ = self.run_command(
                "slideshow.setSlideText",
                json!({"slideshow": id, "slide": index, "name": name}),
            );
        }
        let mut changed_description = None;
        ui.horizontal_top(|ui| {
            prop_label(ui, tl!("Description:"));
            changed_description = committed_text(
                ui,
                &format!("slide_description_{id}_{index}"),
                &slide.description,
                true,
            )
            .1;
        });
        if let Some(description) = changed_description {
            let _ = self.run_command(
                "slideshow.setSlideText",
                json!({"slideshow": id, "slide": index, "description": description}),
            );
        }
        ui.divider();
        if let Some(asset) = &asset {
            text_row(ui, tl!("Location:"), &asset.path);
            text_row(
                ui,
                tl!("Format:"),
                crate::project_panel::asset_kind_label(asset.kind),
            );
            ui.divider();
        }

        // デュレーション（タイムコードで入力）と、スライドショーの設定と一致のチェック。
        let duration = format_time(slide.duration, &settings);
        let mut typed = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Duration:"));
            let (_, committed) = committed_text(
                ui,
                &format!("slide_duration_{id}_{index}"),
                &duration,
                false,
            );
            typed = committed;
        });
        if let Some(text) = typed {
            let _ = self.run_command(
                "slideshow.setSlideDuration",
                json!({"slideshow": id, "slide": index, "timecode": text.trim()}),
            );
        }
        let matches = slide.duration == slideshow.slide_duration;
        let mut wanted = matches;
        ui.horizontal(|ui| {
            prop_label(ui, "");
            let _ = ui.check(&mut wanted, tl!("Match slideshow setting"));
        });
        if wanted && !matches {
            let _ = self.run_command(
                "slideshow.setSlideDuration",
                json!({"slideshow": id, "slide": index, "time": slideshow.slide_duration.0}),
            );
        }
        ui.divider();
        // スケール（Encore と同じ 3 択）。
        let mut chosen_scale = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Scale:"));
            chosen_scale = crate::select::Choice::new(tl!("Scale:"), slide.scale)
                .options(
                    disccraft_project::SlideScale::ALL
                        .map(|scale| (scale, slide_scale_label(scale))),
                )
                .width(field_width(ui, 0.0).min(200.0))
                .show(ui)
                .picked;
        });
        if let Some(scale) = chosen_scale.filter(|scale| *scale != slide.scale) {
            let _ = self.run_command(
                "slideshow.setSlideScale",
                json!({"slideshow": id, "slide": index, "scale": scale.as_str()}),
            );
        }
        ui.divider();
        // 手動で進める（Encore: このスライドは、観る人が次へ進めるまで出したまま）。スライドショー全体が手動なら
        // どのスライドも止まるので、チェックは入ったまま変えられない。
        let whole_show = self
            .session
            .project
            .slideshow(id)
            .is_some_and(|slideshow| slideshow.manual_advance);
        let mut manual = whole_show || slide.manual_advance;
        ui.horizontal(|ui| {
            prop_label(ui, "");
            let _ = ui
                .add_enabled_ui(!whole_show, |ui| {
                    ui.check(&mut manual, tl!("Manual advance"))
                })
                .inner
                .tip(tl!(
                    "This slide holds until the viewer presses Next or Enter"
                ));
        });
        if !whole_show && manual != slide.manual_advance {
            let _ = self.run_command(
                "slideshow.setManualAdvance",
                json!({"slideshow": id, "slide": index, "manual": manual}),
            );
        }
        // 字幕を作成（Encore: スライドの名前や説明を、そのスライドの間だけ字幕として出す）。
        let mut subtitle = slide.subtitle;
        ui.horizontal(|ui| {
            prop_label(ui, "");
            let _ = ui
                .check(&mut subtitle, tl!("Create Subtitle"))
                .tip(tl!("Create a subtitle that matches the slide"));
        });
        if subtitle != slide.subtitle {
            let _ = self.run_command(
                "slideshow.setSlideSubtitle",
                json!({"slideshow": id, "slide": index, "on": subtitle}),
            );
        }
        // 次を含む: 名前 / 説明（「字幕を作成」がオンのときだけ選べる）。
        let mut with_name = !slide.subtitle_without_name;
        let mut with_description = slide.subtitle_description;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Include:"));
            ui.add_enabled_ui(slide.subtitle, |ui| {
                let _ = ui.check(&mut with_name, tl!("Name"));
                let _ = ui.check(&mut with_description, tl!("Description"));
            });
        });
        if with_name == slide.subtitle_without_name
            || with_description != slide.subtitle_description
        {
            let _ = self.run_command(
                "slideshow.setSlideSubtitle",
                json!({"slideshow": id, "slide": index, "name": with_name, "description": with_description}),
            );
        }
        // ハイライト（Encore: 字幕のカラーグループ）。
        let mut chosen_group = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Highlight:"));
            let group_name = |group: u8| tlf!("Group {n}", n = group.saturating_add(1));
            let width = field_width(ui, 0.0);
            chosen_group = crate::select::Choice::new(tl!("Highlight:"), slide.subtitle_group)
                .options(
                    (0..disccraft_project::SubtitleColorSet::GROUPS)
                        .map(|group| (group, group_name(group))),
                )
                .unlisted(group_name(slide.subtitle_group))
                .enabled(slide.subtitle)
                .width(width)
                .show(ui)
                .picked;
        });
        if let Some(group) = chosen_group.filter(|group| *group != slide.subtitle_group) {
            let _ = self.run_command(
                "slideshow.setSlideSubtitle",
                json!({"slideshow": id, "slide": index, "group": group.saturating_add(1)}),
            );
        }
        // ストロークと整列（Encore: 字幕の縁取りと、上からの位置。100 % が下）。
        let mut chosen_stroke = None;
        let mut align = slide.subtitle_align;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Stroke:"));
            let width = field_width(ui, 0.0);
            chosen_stroke = crate::select::Choice::new(tl!("Stroke:"), slide.subtitle_stroke)
                .options(
                    disccraft_project::SlideStroke::ALL
                        .map(|stroke| (stroke, slide_stroke_label(stroke))),
                )
                .enabled(slide.subtitle)
                .width(width)
                .show(ui)
                .picked;
        });
        let mut align_done = false;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Vertical Alignment:"));
            ui.add_enabled_ui(slide.subtitle, |ui| {
                let response = ui.add(
                    crate::widgets::Number::new(&mut align)
                        .range(0..=100)
                        .suffix(" %"),
                );
                align_done = response.drag_stopped() || response.lost_focus();
                // The value while it is being dragged or typed.
                let editing = egui::Id::unique(("slide_align_edit", id, index));
                if response.dragged() || response.has_focus() {
                    ui.data_mut(|data| data.insert_temp(editing, align));
                } else if let Some(pending) = ui.data_mut(|data| data.remove_temp::<u8>(editing)) {
                    align = pending;
                    align_done = true;
                }
            });
        });
        if let Some(stroke) = chosen_stroke.filter(|stroke| *stroke != slide.subtitle_stroke) {
            let _ = self.run_command(
                "slideshow.setSlideSubtitle",
                json!({"slideshow": id, "slide": index, "stroke": stroke.as_str()}),
            );
        }
        if align_done && align != slide.subtitle_align {
            let _ = self.run_command(
                "slideshow.setSlideSubtitle",
                json!({"slideshow": id, "slide": index, "align": align}),
            );
        }
        ui.divider();
        // トランジション（Encore のスライドの「トランジション」タブ）: スライドショーの設定か、このスライドだけの
        // もの。1 枚目には切り替わりがない。
        if index > 0 {
            self.slide_transition_rows(ui, id, index, &slideshow, &slide);
            ui.divider();
        }
        // エフェクト（Encore のスライドの「エフェクト」タブ）: パンとズーム / パン / ズーム。
        let mut effect_on = slide.effect.is_some();
        let effect = slide.effect.unwrap_or_default();
        let (mut pan, mut zoom) = (effect.pan, effect.zoom);
        ui.horizontal(|ui| {
            prop_label(ui, "");
            let _ = ui
                .check(&mut effect_on, tl!("Pan & Zoom"))
                .tip(tl!("The picture moves slowly while the slide is up"));
        });
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Pan:"));
            let width = field_width(ui, 0.0);
            if let Some(choice) = crate::select::Choice::new(tl!("Pan:"), pan)
                .options(
                    disccraft_project::SlidePan::ALL
                        .map(|choice| (choice, slide_pan_label(choice))),
                )
                .enabled(slide.effect.is_some())
                .width(width)
                .show(ui)
                .picked
            {
                pan = choice;
            }
        });
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Zoom:"));
            let width = field_width(ui, 0.0);
            if let Some(choice) = crate::select::Choice::new(tl!("Zoom:"), zoom)
                .options(
                    disccraft_project::SlideZoom::ALL
                        .map(|choice| (choice, slide_zoom_label(choice))),
                )
                .enabled(slide.effect.is_some())
                .width(width)
                .show(ui)
                .picked
            {
                zoom = choice;
            }
        });
        if effect_on != slide.effect.is_some() {
            let _ = self.run_command(
                "slideshow.setSlideEffect",
                json!({"slideshow": id, "slide": index, "on": effect_on}),
            );
        } else if slide.effect.is_some() && (pan != effect.pan || zoom != effect.zoom) {
            let _ = self.run_command(
                "slideshow.setSlideEffect",
                json!({"slideshow": id, "slide": index, "pan": pan.as_str(), "zoom": zoom.as_str()}),
            );
        }
        ui.divider();
        // M6.874: as the disc plays it (a show fitted to its audio).
        let lengths = self.slide_ticks(id);
        let in_point = lengths
            .iter()
            .take(index)
            .fold(0_i64, |sum, length| sum.saturating_add(*length));
        let out_point = in_point.saturating_add(lengths.get(index).copied().unwrap_or(0));
        text_row(
            ui,
            tl!("In point:"),
            &format_time(disccraft_project::Tick(in_point), &settings),
        );
        text_row(
            ui,
            tl!("Out point:"),
            &format_time(disccraft_project::Tick(out_point), &settings),
        );
    }

    /// 再生リスト（Encore のシート: 名前 / タイムライン の一覧（ピックウィップ、▶ の リンクの指定、上へ / 下へ、
    /// 削除）/ エンドアクション。項目はタイムライン・スライドショー・チャプター再生リスト）。
    fn playlist_sheet(&mut self, ui: &mut Ui, id: u64) {
        sheet_title(ui, tl!("Playlist"));
        self.name_row(ui);
        ui.divider();

        let Some(playlist) = self.session.project.playlist(id).cloned() else {
            return;
        };
        self.playlist_items_rows(ui, id, &playlist);
        ui.divider();

        let targets = link_targets(&self.session.project, false);
        let port = Port::EndAction(NodeId::Playlist(id));
        let mut chosen = None;
        let _ = ui
            .add_enabled_ui(!playlist.items.is_empty(), |ui| {
                chosen =
                    self.link_row(ui, tl!("End Action:"), port, &playlist.end_action, &targets);
            })
            .response
            .disabled_tip(tl!("Add an item to the playlist first"));
        if let Some(link) = chosen {
            self.set_playlist_end_action(id, &link);
        }
    }

    /// 「タイムライン:」の一覧と、その右の ピックウィップ / ▶ / 上へ / 下へ / 削除。
    fn playlist_items_rows(
        &mut self,
        ui: &mut Ui,
        id: u64,
        playlist: &disccraft_project::Playlist,
    ) {
        let pick = self
            .playlist_item_pick
            .filter(|(list, index)| *list == id && *index < playlist.items.len())
            .map(|(_, index)| index);
        let mut picked = None;
        let mut removed = None;
        let mut act = None;
        ui.horizontal_top(|ui| {
            prop_label(ui, tl!("Timelines:"));
            // M6.1004: the buttons are beside the list, and under it where there is no room for both (squeezed, they
            // showed "…" instead of ▶ ▲ ▼).
            let buttons = crate::theme::button_room(ui, tl!("Remove"));
            let beside = field_width(ui, buttons) > MIN_LIST;
            let list = field_width(ui, if beside { buttons } else { LIST_FRAME });
            let entries = playlist.items.len();
            ui.vertical(|ui| {
            let frame = egui::Frame::group(ui.style()).inner_margin(crate::theme::TIGHT_GAP);
            frame.show(ui, |ui| {
                ui.set_width(list);
                ui.set_min_height(120.0);
                egui::ScrollArea::vertical()
                    .id_salt(("playlist_items", id))
                    .max_height(160.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                        if playlist.items.is_empty() {
                            ui.weak(tl!("Drag timelines, slideshows or chapter playlists here, or use ▶."));
                        }
                        for (index, item) in playlist.items.iter().enumerate() {
                            let name = item
                                .name_in(&self.session.project)
                                .unwrap_or_else(|| tl!("(missing)").to_string());
                            let text = format!("{} {}", index.saturating_add(1), name);
                            let response = ui.list_row(pick == Some(index), text);
                            if response.clicked() {
                                picked = Some(index);
                            }
                            if response.double_clicked() {
                                removed = Some(index);
                            }
                        }
                        });
                    });
            });
            if !beside {
                wrapped_rest(ui, |ui| act = self.playlist_buttons(ui, id, (pick, entries)));
            }
            });
            if beside {
                ui.vertical(|ui| {
                    crate::theme::item_gap_y(ui, crate::theme::TIGHT_GAP);
                    act = self.playlist_buttons(ui, id, (pick, entries));
                });
            }
        });
        match act {
            Some(PlaylistAct::Add(item)) => self.add_playlist_entry(id, item),
            Some(PlaylistAct::Move(from, to)) => self.move_playlist_item(id, from, to),
            Some(PlaylistAct::Remove) => removed = pick,
            None => {}
        }
        if let Some(index) = picked {
            self.playlist_item_pick = Some((id, index));
        }
        if let Some(index) = removed {
            self.remove_playlist_item(id, index);
        }
    }

    /// The buttons of the playlist's list (pick whip, ▶, ▲, ▼, Remove), with the picked entry and how many there are.
    fn playlist_buttons(
        &mut self,
        ui: &mut Ui,
        id: u64,
        (pick, entries): (Option<usize>, usize),
    ) -> Option<PlaylistAct> {
        let mut act = None;
        self.pick_whip(ui, Port::PlaylistItems(id));
        let _ = crate::widgets::menu_button(ui, "▶", |ui| {
            crate::widgets::submenu(ui, tl!("Specify Link"), |ui| {
                for (name, item) in playlist_candidates(&self.session.project) {
                    if ui.menu_item(name).clicked() {
                        act = Some(PlaylistAct::Add(item));
                    }
                }
            });
            if ui
                .menu_item_enabled(pick.is_some(), tl!("Delete"))
                .clicked()
            {
                act = Some(PlaylistAct::Remove);
            }
        })
        .tip(tl!("Add an item or remove the selected one"));
        let up = pick.filter(|index| *index > 0);
        let down = pick.filter(|index| index.saturating_add(1) < entries);
        if ui
            .add_enabled(up.is_some(), crate::widgets::button("▲"))
            .tip(tl!("Up"))
            .clicked()
            && let Some(index) = up
        {
            act = Some(PlaylistAct::Move(index, index.saturating_sub(1)));
        }
        if ui
            .add_enabled(down.is_some(), crate::widgets::button("▼"))
            .tip(tl!("Down"))
            .clicked()
            && let Some(index) = down
        {
            act = Some(PlaylistAct::Move(index, index.saturating_add(1)));
        }
        if ui
            .add_enabled(pick.is_some(), crate::widgets::button(tl!("Remove")))
            .tip(tl!("Remove the selected entry (or double-click it)"))
            .clicked()
        {
            act = Some(PlaylistAct::Remove);
        }
        act
    }

    /// チャプター再生リスト（Encore のシート: 名前 / 説明 / エンドアクション / 上書き / カラーセット / ユーザー操作 /
    /// 縦横比 / エンコード後のサイズ / デュレーション / オーディオトラック / 字幕トラック。カラーセットはない）。
    fn chapter_playlist_sheet(&mut self, ui: &mut Ui, id: u64) {
        sheet_title(ui, tl!("Chapter Playlist"));
        self.name_row(ui);

        let Some(playlist) = self.session.project.chapter_playlist(id).cloned() else {
            return;
        };
        self.description_row(ui, "chapterPlaylist", id, &playlist.description);
        ui.divider();
        let targets = link_targets(&self.session.project, false);
        let port = Port::EndAction(NodeId::ChapterPlaylist(id));
        if let Some(link) =
            self.link_row(ui, tl!("End Action:"), port, &playlist.end_action, &targets)
        {
            self.set_chapter_playlist_end_action(id, &link);
        }
        if let Some(level) = self.title_parental_level_row(
            ui,
            "chapter_playlist_parental_level",
            playlist.parental_level,
        ) {
            let _ = self.run_command(
                "chapterplaylist.setParentalLevel",
                serde_json::json!({ "chapterPlaylist": id, "level": level }),
            );
        }
        let can_override = playlist.end_action.plays_title();
        let current = playlist.override_link.clone().unwrap_or(Link::NotSet);
        let mut chosen = None;
        let _ = ui
            .add_enabled_ui(can_override, |ui| {
                chosen = self.link_row(
                    ui,
                    tl!("Override:"),
                    Port::ChapterPlaylistOverride(id),
                    &current,
                    &targets,
                );
            })
            .response
            .disabled_tip(tl!(
                "Set the end action to a timeline, slideshow or playlist first"
            ));
        if let Some(link) = chosen {
            let _ = self.run_link_command_pub(
                "chapterplaylist.setOverride",
                serde_json::json!({ "chapterPlaylist": id }),
                &link,
            );
        }
        ui.divider();
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Playback:"));
            self.playback_order_combo(ui, id, playlist.order, "sheet");
        });
        self.user_ops_row(
            ui,
            crate::user_ops::UserOpsTarget::ChapterPlaylist(id),
            &playlist.prohibited_ops,
        );
        ui.divider();

        let master = self.session.project.timeline(playlist.timeline).cloned();
        let seconds = self.chapter_playlist_seconds(id);
        let aspect = master.as_ref().map_or("--", |timeline| {
            if timeline.wide(&self.session.project.settings) {
                "16:9"
            } else {
                "4:3"
            }
        });
        text_row(ui, tl!("Aspect ratio:"), aspect);
        text_row(
            ui,
            tl!("Master timeline:"),
            &master.as_ref().map_or_else(
                || tl!("(missing)").to_string(),
                |timeline| timeline.name.clone(),
            ),
        );
        text_row(ui, tl!("Entries:"), &playlist.chapters.len().to_string());
        if let Some(seconds) = seconds {
            text_row(ui, tl!("Duration:"), &self.duration_text(seconds));
        }
        if let Some(timeline) = &master {
            text_row(
                ui,
                tl!("Audio tracks:"),
                &timeline.audio.len().max(1).to_string(),
            );
            text_row(
                ui,
                tl!("Subtitle tracks:"),
                &timeline.subtitles.len().to_string(),
            );
        }
    }

    /// EffectCraft のプロジェクトのアセット: どのコンポジションを使うか（プロジェクトでアクティブなものか、名前で選ぶ）。
    /// コンポジションの一覧はアセットごとに 1 回だけ読む。
    fn composition_row(&mut self, ui: &mut Ui, id: AssetId, asset: &disccraft_project::Asset) {
        if !std::path::Path::new(&asset.path)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("ecproj"))
        {
            return;
        }
        let list_id = egui::Id::unique(("asset_compositions", id.0));
        let listed = ui.data(|data| data.get_temp::<(Vec<String>, Option<String>)>(list_id));
        let (names, active) = match listed {
            Some(listed) => listed,
            None => {
                let value = self.run_query("asset.compositions", json!({ "asset": id.0 }));
                let names: Vec<String> = value
                    .as_ref()
                    .and_then(|value| value.get("compositions"))
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(|name| name.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                let active = value
                    .as_ref()
                    .and_then(|value| value.get("active"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned);
                let listed = (names, active);
                ui.data_mut(|data| data.insert_temp(list_id, listed.clone()));
                listed
            }
        };
        let active_label = match &active {
            Some(name) => tlf!("Active in the Project ({name})", name = name),
            None => tl!("Active in the Project").to_owned(),
        };
        let mut chosen: Option<Option<String>> = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Composition:"));
            // A composition the file no longer has still shows by its name.
            let shown = asset
                .composition
                .clone()
                .unwrap_or_else(|| active_label.clone());
            chosen = crate::select::Choice::new(tl!("Composition:"), asset.composition.clone())
                .option(None, active_label.clone())
                .options(names.iter().map(|name| (Some(name.clone()), name.clone())))
                .unlisted(shown)
                .width(field_width(ui, 0.0).min(220.0))
                .show(ui)
                .picked;
        });
        if let Some(composition) = chosen.filter(|chosen| *chosen != asset.composition) {
            let done = self.run_command(
                "asset.setComposition",
                json!({ "asset": id.0, "composition": composition }),
            );
            if done.is_some() {
                // Another composition: its pictures and length are read again.
                self.forget_pictures(Some(id));
            }
        }
        ui.divider();
    }

    /// カラーセットの欄（タイムラインとスライドショーで共通）: 3 つのグループの文字とストロークの色と不透明度。色を
    /// 選んでいる間は手元に持ち、選び終えたら 1 回のコマンド（`command` に `{owner: id, groups}`）にする。
    fn color_set_rows(
        &mut self,
        ui: &mut Ui,
        (command, owner): (&'static str, &'static str),
        id: u64,
        own: Option<disccraft_project::SubtitleColorSet>,
    ) {
        ui.divider();
        // カラーセット: 初期設定、プロジェクトの名前付きのセット（Encore のダイアログの一覧）、またはその場の色。
        let current = own.unwrap_or_default();
        let named: Vec<(String, disccraft_project::SubtitleColorSet)> = self
            .session
            .project
            .subtitle_color_sets
            .iter()
            .map(|(name, set)| (name.clone(), *set))
            .collect();
        let matching = own.and_then(|set| {
            named
                .iter()
                .find(|(_, candidate)| *candidate == set)
                .map(|(name, _)| name.clone())
        });
        let shown = match (&matching, own) {
            (Some(name), _) => name.clone(),
            (None, Some(_)) => tl!("Custom").to_owned(),
            (None, None) => tl!("Timeline Default").to_owned(),
        };
        let mut pick: Option<Option<String>> = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Color Set:"));
            // The timeline's default, a named set, or (unlisted) a set of its own: Custom.
            let current = if own.is_none() {
                Some(None)
            } else {
                matching.clone().map(Some)
            };
            let width = field_width(ui, 0.0);
            pick = crate::select::Choice::new(tl!("Color Set:"), current)
                .option(Some(None), tl!("Timeline Default"))
                .options(
                    named
                        .iter()
                        .map(|(name, _)| (Some(Some(name.clone())), name.clone())),
                )
                .unlisted(shown.clone())
                .width(width)
                .show(ui)
                .picked
                .flatten();
        });
        match pick {
            Some(None) if own.is_some() => {
                let _ = self.run_command(command, json!({ owner: id, "groups": null }));
            }
            Some(Some(name)) if matching.as_ref() != Some(&name) => {
                let _ = self.run_command("colorset.apply", json!({ owner: id, "name": name }));
            }
            _ => {}
        }
        // 新規（今の色に名前を付けてプロジェクトに持つ）と 削除。
        let name_id = egui::Id::unique(("color_set_name", command, id));
        let mut new_name = ui
            .data(|data| data.get_temp::<String>(name_id))
            .unwrap_or_default();
        let (mut save, mut delete) = (false, false);
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Name:"));
            wrapped_rest(ui, |ui| {
                let width = field_beside(ui, &[tl!("New"), tl!("Delete")]);
                let _ =
                    ui.add(crate::widgets::Text::singleline(&mut new_name).desired_width(width));
                save = ui
                    .add_enabled(
                        !new_name.trim().is_empty(),
                        crate::widgets::button(tl!("New")),
                    )
                    .clicked();
                delete = ui
                    .add_enabled(matching.is_some(), crate::widgets::button(tl!("Delete")))
                    .clicked();
            });
        });
        if save {
            if self
                .run_command("colorset.save", json!({ owner: id, "name": new_name }))
                .is_some()
            {
                new_name.clear();
            }
        } else if delete && let Some(name) = &matching {
            let _ = self.run_command("colorset.delete", json!({ "name": name }));
        }
        ui.data_mut(|data| data.insert_temp(name_id, new_name));
        let pending_id = egui::Id::unique(("subtitle_colors_edit", command, id));
        let mut edit = ui
            .data(|data| data.get_temp::<disccraft_project::SubtitleColorSet>(pending_id))
            .unwrap_or(current);
        for (index, group) in edit.groups.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                prop_label(ui, &tlf!("Group {n}", n = index.saturating_add(1)));
                // M6.1004: a color that has no room in the row goes to the next line (the third was out of sight).
                wrapped_rest(ui, |ui| {
                    crate::theme::item_gap_x(ui, COLOR_GAP);
                    for color in [&mut group.fill, &mut group.stroke] {
                        room_for_color(ui);
                        let _ = ui.color_well_u8(tl!("Color:"), &mut color.rgb);
                        let _ = ui.add(
                            crate::widgets::Number::new(&mut color.opacity)
                                .range(0..=100)
                                .suffix(" %"),
                        );
                    }
                    // アンチエイリアスの色: 自分の色を持つときだけ変えられる（持たないときは塗りとストロークの中間）。
                    let mut antialias = group.antialias_color();
                    room_for_color(ui);
                    ui.add_enabled_ui(group.antialias.is_some(), |ui| {
                        let _ = ui.color_well_u8(tl!("Color:"), &mut antialias.rgb);
                        let _ = ui.add(
                            crate::widgets::Number::new(&mut antialias.opacity)
                                .range(0..=100)
                                .suffix(" %"),
                        );
                    });
                    if group.antialias.is_some() {
                        group.antialias = Some(antialias);
                    }
                });
            })
            .response
            .tip(tl!("Fill, stroke and anti-alias colors with their opacity"));
        }
        // Encore の「塗りおよびストロークからアンチエイリアスカラーを作成」。外すと今の中間の色から変えられる。
        // M6.1004: from the edge of the sheet (under the fields the end of its text was cut).
        ui.horizontal(|ui| {
            let mut derived = edit.groups.iter().all(|group| group.antialias.is_none());
            if ui
                .check(
                    &mut derived,
                    tl!("Create anti-alias color from fill and stroke"),
                )
                .changed()
            {
                for group in &mut edit.groups {
                    group.antialias = (!derived).then(|| group.antialias_color());
                }
            }
        });
        let busy = egui::Popup::is_any_open(ui.ctx())
            || ui.input(|input| input.pointer.any_down())
            || ui.memory(|memory| memory.focused().is_some());
        if edit == current {
            ui.data_mut(|data| data.remove::<disccraft_project::SubtitleColorSet>(pending_id));
        } else if busy {
            ui.data_mut(|data| data.insert_temp(pending_id, edit));
        } else {
            ui.data_mut(|data| data.remove::<disccraft_project::SubtitleColorSet>(pending_id));
            let groups: Vec<serde_json::Value> = edit
                .groups
                .iter()
                .map(|group| {
                    let mut entry = json!({
                        "fill": group.fill.rgb,
                        "fillOpacity": group.fill.opacity,
                        "stroke": group.stroke.rgb,
                        "strokeOpacity": group.stroke.opacity,
                    });
                    // A set with its own anti-alias colour (from a file or a command) keeps it.
                    if let (Some(color), Some(map)) = (group.antialias, entry.as_object_mut()) {
                        let _ = map.insert("antialias".to_owned(), json!(color.rgb));
                        let _ = map.insert("antialiasOpacity".to_owned(), json!(color.opacity));
                    }
                    entry
                })
                .collect();
            let _ = self.run_command(command, json!({ owner: id, "groups": groups }));
        }
        // 書き出し / 読み込み（Encore のカラーセットのダイアログのボタン）と、初期設定に戻す。
        ui.horizontal(|ui| {
            prop_label(ui, "");
            if ui.push_button(tl!("Export…")).clicked() {
                crate::file_dialogs::ask(
                    craft_dialogs::FileDialog::save()
                        .filter(tl!("Subtitle Color Set"), &["dccolors"])
                        .file_name("colors.dccolors"),
                    crate::file_dialogs::Then::SubtitleColors {
                        owner,
                        id,
                        export: true,
                    },
                );
            }
            if ui.push_button(tl!("Import…")).clicked() {
                crate::file_dialogs::ask(
                    craft_dialogs::FileDialog::open()
                        .filter(tl!("Subtitle Color Set"), &["dccolors"]),
                    crate::file_dialogs::Then::SubtitleColors {
                        owner,
                        id,
                        export: false,
                    },
                );
            }
            if own.is_some() && ui.push_button(tl!("Reset to Default")).clicked() {
                let _ = self.run_command(command, json!({ owner: id, "groups": null }));
            }
        });
    }

    /// Exports (`export`) or imports the subtitle colour set of `owner` `id` to or from the file chosen.
    pub(crate) fn subtitle_colors_file(
        &mut self,
        owner: &'static str,
        id: u64,
        export: bool,
        path: &std::path::Path,
    ) {
        if export {
            let _ = self.run_query(
                "colorset.export",
                json!({ owner: id, "path": path.to_string_lossy() }),
            );
        } else {
            let _ = self.run_command(
                "colorset.import",
                json!({ owner: id, "path": path.to_string_lossy() }),
            );
        }
    }

    /// タイムラインビューアで選んだ字幕（`id` のタイムラインの、字幕トラックと字幕の番号）。
    fn focused_cue(&self, id: TimelineId) -> Option<(usize, usize)> {
        let (timeline, track, cue) = self.cue_focus?;
        (timeline == id).then_some((track, cue))
    }

    /// 字幕クリップのプロパティ（Encore: テキスト / デュレーション / インポイント / アウトポイント / ハイライト /
    /// ストローク / 整列）。ハイライト・ストローク・整列は、その字幕だけの値か、トラックの値（初期設定）。
    fn cue_sheet(&mut self, ui: &mut Ui, id: TimelineId, track: usize, index: usize) {
        sheet_title(ui, tl!("Subtitle Clip"));
        let Some(subtitle) = self
            .session
            .project
            .timeline(id)
            .and_then(|timeline| timeline.subtitles.get(track))
            .cloned()
        else {
            self.cue_focus = None;
            return;
        };
        let cues = self.track_cues(id, track);
        let Some(cue) = cues.get(index).cloned() else {
            self.cue_focus = None;
            return;
        };
        let number = cue.number;
        let set = |app: &mut Self, mut extra: serde_json::Value| {
            if let Some(map) = extra.as_object_mut() {
                let _ = map.insert("cue".to_owned(), json!(number));
            }
            let _ = app.run_track_command("subtitle.setCue", (id, track), &extra);
        };

        let mut changed_text = None;
        if cue.image.is_some() {
            // A picture subtitle (an image script's) is shown as it is drawn: its file instead of a text.
            text_row(ui, tl!("Picture:"), &crate::subtitles::cue_label(&cue));
        } else {
            ui.horizontal_top(|ui| {
                prop_label(ui, tl!("Text:"));
                changed_text = committed_text(
                    ui,
                    &format!("cue_text_{}_{track}_{index}", id.0),
                    &cue.text,
                    true,
                )
                .1;
            });
        }
        if let Some(text) = changed_text {
            set(self, json!({ "text": text }));
        }
        ui.divider();
        text_row(
            ui,
            tl!("Duration:"),
            &self.duration_text((cue.end - cue.start).max(0.0)),
        );
        text_row(ui, tl!("In point:"), &self.duration_text(cue.start));
        text_row(ui, tl!("Out point:"), &self.duration_text(cue.end));
        ui.divider();

        // ハイライト（カラーグループ）: トラックのグループか、この字幕だけのグループ。
        let track_group = tlf!(
            "Track Setting (Group {n})",
            n = subtitle.group.saturating_add(1)
        );
        let mut group_choice: Option<Option<u8>> = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Highlight:"));
            let group_name = |group: u8| tlf!("Group {n}", n = group.saturating_add(1));
            let width = field_width(ui, 0.0);
            group_choice = crate::select::Choice::new(tl!("Highlight:"), cue.look.group)
                .option(None, track_group.clone())
                .options(
                    (0..disccraft_project::SubtitleColorSet::GROUPS)
                        .map(|group| (Some(group), group_name(group))),
                )
                .unlisted(
                    cue.look
                        .group
                        .map_or_else(|| track_group.clone(), group_name),
                )
                .width(width)
                .show(ui)
                .picked;
        });
        if let Some(choice) = group_choice.filter(|choice| *choice != cue.look.group) {
            set(
                self,
                json!({ "group": choice.map(|group| u64::from(group) + 1) }),
            );
        }

        // 画像の字幕は描いてあるとおりに出る（位置もスクリプトのとおり）: ストローク / 揃え / 整列はない。
        if cue.image.is_some() {
            return;
        }

        // ストローク。
        let current_stroke = cue.look.stroke.unwrap_or_default();
        let mut stroke_choice = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Stroke:"));
            let width = field_width(ui, 0.0);
            stroke_choice = crate::select::Choice::new(tl!("Stroke:"), current_stroke)
                .options(
                    disccraft_project::SlideStroke::ALL
                        .map(|stroke| (stroke, slide_stroke_label(stroke))),
                )
                .width(width)
                .show(ui)
                .picked;
        });
        if let Some(stroke) = stroke_choice.filter(|stroke| *stroke != current_stroke) {
            set(self, json!({ "stroke": stroke.as_str() }));
        }

        // 揃え（左 / 中央 / 右。Encore の文字パネルの段落の揃え）。
        let current_justify = cue.look.justify.unwrap_or_default();
        let mut justify_choice = None;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Justify:"));
            let width = field_width(ui, 0.0);
            justify_choice = crate::select::Choice::new(tl!("Justify:"), current_justify)
                .options(
                    disccraft_project::SubtitleJustify::ALL.map(|side| (side, justify_label(side))),
                )
                .width(width)
                .show(ui)
                .picked;
        });
        if let Some(side) = justify_choice.filter(|side| *side != current_justify) {
            set(self, json!({ "justify": side.as_str() }));
        }

        // 整列（上からの位置。100 % が下）。
        let current_align = cue.look.align.unwrap_or(100);
        let mut align = current_align;
        let mut align_done = false;
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Vertical Alignment:"));
            let response = ui.add(
                crate::widgets::Number::new(&mut align)
                    .range(0..=100)
                    .suffix(" %"),
            );
            align_done = response.drag_stopped() || response.lost_focus();
            let editing = egui::Id::unique(("cue_align_edit", id.0, track, index));
            if response.dragged() || response.has_focus() {
                ui.data_mut(|data| data.insert_temp(editing, align));
            } else if let Some(pending) = ui.data_mut(|data| data.remove_temp::<u8>(editing)) {
                align = pending;
                align_done = true;
            }
        });
        if align_done && align != current_align {
            set(self, json!({ "align": align }));
        }
    }

    /// 説明の行（Encore のプロパティの「説明」。フォーカスが外れたときに確定）。
    fn description_row(&mut self, ui: &mut Ui, kind: &str, id: u64, current: &str) {
        let mut changed = None;
        ui.horizontal_top(|ui| {
            prop_label(ui, tl!("Description:"));
            changed = committed_text(ui, &format!("{kind}_description"), current, true).1;
        });
        if let Some(description) = changed {
            let _ = self.run_command(
                "project.setDescription",
                serde_json::json!({ "kind": kind, "id": id, "description": description }),
            );
        }
    }

    /// 名前の行（Enter で確定。名前の変更 Alt+Ctrl+R でここにフォーカスが来る）。
    fn name_row(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            prop_label(ui, tl!("Name:"));
            self.rename_field(ui);
        });
    }

    /// リンクの行: ラベル、ピックウィップ、選択欄。選ばれたリンクを返す。
    /// A title's own parental level (M6.363): the disc's, none, or 1 to 8. The new choice when it changes.
    fn title_parental_level_row(
        &mut self,
        ui: &mut Ui,
        id_source: &str,
        current: Option<u8>,
    ) -> Option<Option<u8>> {
        let disc = self.session.project.settings.parental_level;
        let name = |level: Option<u8>| match level {
            None if (1..=8).contains(&disc) => tlf!("Disc's ({level})", level = disc),
            None => tl!("Disc's (none)").to_owned(),
            Some(0) => tl!("None").to_owned(),
            Some(level) => level.to_string(),
        };
        let mut chosen = current;
        let _ = ui
            .horizontal(|ui| {
                prop_label(ui, tl!("Parental level:"));
                let width = field_width(ui, 0.0);
                if let Some(choice) = crate::select::Choice::new(tl!("Parental level:"), current).id_source(id_source)
                    .options(
                        [None, Some(0)]
                            .into_iter()
                            .chain((1..=8).map(Some))
                            .map(|choice| (choice, name(choice))),
                    )
                    .unlisted(name(current))
                    .width(width)
                    .show(ui)
                    .picked
                {
                    chosen = choice;
                }
            })
            .response
            .tip(
                if self.session.project.settings.kind == disccraft_project::DiscKind::BluRay {
                    // M6.543: a Blu-ray asks the player's age setting.
                    tl!(
                        "A Blu-ray player whose parental age is below the level's does not play the title (levels 1 to 8: all ages, 6, 10, 13, 15, 17, 18 and 21)"
                    )
                } else {
                    tl!("A player set to a lower level asks for its password before the title plays")
                },
            );
        (chosen != current).then_some(chosen)
    }

    /// Why asset `id`'s video is converted for the project's Blu-ray (HD formats), read once per asset and format.
    fn bd_mismatch(
        &mut self,
        id: AssetId,
        asset: &disccraft_project::Asset,
    ) -> Option<disccraft_build::BdMismatch> {
        let video = self.session.project.asset_bd_video(id);
        let format = disccraft_build::BdVideoFormat::of_video(video)?;
        if let Some(known) = self.bd_mismatch_cache.get(&(id.0, video)) {
            return *known;
        }
        let found = disccraft_build::bd_mismatch(&asset.media_file(), format);
        let _ = self.bd_mismatch_cache.insert((id.0, video), found);
        found
    }

    fn link_row(
        &mut self,
        ui: &mut Ui,
        label: &str,
        port: Port,
        current: &Link,
        targets: &[(String, Link)],
    ) -> Option<Link> {
        let mut selected = None;
        let mut current_label = link_label(&self.session.project, current);
        // Encore: the First Play field also names the disc's Set Audio / Set Subtitle (「ntsc:チャプター 1; A2, S1」).
        if matches!(port, Port::FirstPlay) && *current != Link::NotSet {
            current_label.push_str(&first_play_streams(&self.session.project.settings));
        }
        ui.horizontal(|ui| {
            prop_label(ui, label);
            self.pick_whip(ui, port);
            // The targets under a heading for each kind; a long list has the list's filter field (M6.519).
            let mut choice = crate::select::Choice::new(label, current.clone())
                .id_source(("link_row", format!("{port:?}")))
                .unlisted(current_label.clone())
                .width(field_width(ui, LINK_BUTTON));
            if targets.len() > LINK_FILTER_FROM {
                choice = choice.searchable();
            }
            let mut group = None;
            for (name, link) in targets {
                let heading = link_group(link);
                if let Some(text) = heading
                    && heading != group
                {
                    choice.add_entry(craft_ui::contract::Entry::heading(crate::i18n::t(text)));
                }
                group = heading;
                let mut entry = craft_ui::contract::Entry::new(link.clone(), name.clone());
                if link == current {
                    // The field names the First Play's streams too.
                    entry = entry.closed_label(current_label.clone());
                }
                choice.add_entry(entry);
            }
            let field = choice.show(ui);
            if field.picked.is_some() {
                selected = field.picked;
            }
            crate::pickwhip::mark_link_source(ui, port, field.response.rect);
            // Encore のリンクの欄の ▶: コピー / 貼り付け / 削除、項目ごとのサブメニュー（メニューのボタン、
            // タイムラインのチャプター）、前のメニューに戻る / 停止。
            let _ = crate::widgets::menu_button(ui, "▶", |ui| {
                if let Some(link) = self.link_menu(ui, current, targets, link_back_here(&port)) {
                    selected = Some(link);
                }
                ui.divider();
                // Encore の ▶ の最後の「リンクの指定…」: この欄のためのダイアログ。
                if ui.menu_item(tl!("Specify Link…")).clicked() {
                    self.open_link_dialog_for(port, current);
                }
            })
            .tip(tl!("Link"));
        });
        selected
    }

    /// The ▶ menu of a link field. `here` is where "Link Back to Here" goes ([`link_back_here`]). Returns the chosen
    /// link.
    pub(crate) fn link_menu(
        &mut self,
        ui: &mut Ui,
        current: &Link,
        targets: &[(String, Link)],
        here: Option<Link>,
    ) -> Option<Link> {
        let mut chosen = None;
        let allowed = |link: &Link| targets.iter().any(|(_, target)| target == link);
        // Encore's ▶ starts with Cut: the link goes to the clipboard and the field is not set.
        if ui
            .menu_item_enabled(
                *current != Link::NotSet && allowed(&Link::NotSet),
                tl!("Cut"),
            )
            .clicked()
        {
            self.link_clipboard = Some(current.clone());
            chosen = Some(Link::NotSet);
        }
        if ui
            .menu_item_enabled(*current != Link::NotSet, tl!("Copy"))
            .clicked()
        {
            self.link_clipboard = Some(current.clone());
        }
        let paste = self.link_clipboard.clone().filter(|link| allowed(link));
        if ui
            .menu_item_enabled(paste.is_some(), tl!("Paste"))
            .clicked()
        {
            chosen = paste;
        }
        if ui
            .menu_item_enabled(
                *current != Link::NotSet && allowed(&Link::NotSet),
                tl!("Delete"),
            )
            .clicked()
        {
            chosen = Some(Link::NotSet);
        }
        ui.divider();

        let project = self.session.project.clone();
        // メニュー: 初期設定のボタンと、ボタンごと。
        // Encore と同じく、後のページはそのメニューの下に「ページ N ▸」。
        // M6.519: the item the field links to now is marked, and so is the menu or timeline it is in.
        let page_items = |ui: &mut Ui, id: MenuId, menu: &disccraft_project::Menu| {
            let mut picked = None;
            let whole = Link::Menu { id, button: None };
            if ui.menu_check(*current == whole, tl!("Default")).clicked() {
                picked = Some(whole);
            }
            for (index, button) in menu.buttons.iter().enumerate() {
                let Ok(number) = u32::try_from(index) else {
                    continue;
                };
                let text = if button.label.trim().is_empty() {
                    tlf!("Button {n}", n = index.saturating_add(1))
                } else {
                    button.label.clone()
                };
                let link = Link::Menu {
                    id,
                    button: Some(number),
                };
                if ui.menu_check(*current == link, text).clicked() {
                    picked = Some(link);
                }
            }
            picked
        };
        for (id, menu) in &project.menus {
            let whole = Link::Menu {
                id: *id,
                button: None,
            };
            if !allowed(&whole) || project.is_menu_page(*id) {
                continue;
            }
            let pages = project.menu_pages(*id);
            let here = matches!(current, Link::Menu { id: target, .. } if pages.contains(target));
            let _ = sub_menu(ui, menu.name.as_str(), here, |ui| {
                if let Some(link) = page_items(ui, *id, menu) {
                    chosen = Some(link);
                }
                for (number, page) in pages.iter().copied().enumerate().skip(1) {
                    let Some(page_menu) = project.menu(page) else {
                        continue;
                    };
                    let on_page =
                        matches!(current, Link::Menu { id: target, .. } if *target == page);
                    let _ = sub_menu(ui, tlf!("Page {n}", n = number), on_page, |ui| {
                        if let Some(link) = page_items(ui, page, page_menu) {
                            chosen = Some(link);
                        }
                    });
                }
            });
        }
        // タイムライン: チャプターごと（チャプターを選べない欄は 1 つ目だけ）。
        for (id, timeline) in &project.timelines {
            let chapters: Vec<(String, Link)> = targets
                .iter()
                .filter(
                    |(_, link)| matches!(link, Link::Timeline { id: target, .. } if target == id),
                )
                .map(|(_, link)| (link_sub_label(&project, link), link.clone()))
                .collect();
            if chapters.is_empty() {
                continue;
            }
            let here = matches!(current, Link::Timeline { id: target, .. } if target == id);
            let _ = sub_menu(ui, timeline.name.as_str(), here, |ui| {
                for (text, link) in &chapters {
                    if ui.menu_check(current == link, text.as_str()).clicked() {
                        chosen = Some(link.clone());
                    }
                }
            });
        }
        // スライドショーと再生リストはそのまま選ぶ。
        for (text, link) in targets {
            if matches!(link, Link::Slideshow { .. } | Link::Playlist { .. })
                && ui.menu_check(current == link, text.as_str()).clicked()
            {
                chosen = Some(link.clone());
            }
        }
        ui.divider();
        // Encore's "Link Back to Here" (M6.527): the field's own item, so that it comes back to where it is.
        let back = here.filter(|link| allowed(link));
        if ui
            .add_enabled_ui(back.is_some(), |ui| {
                ui.menu_check(back.as_ref() == Some(current), tl!("Link Back to Here"))
            })
            .inner
            .clicked()
        {
            chosen = back;
        }
        // Encore's order: Return to Last Menu, Resume (a menu's buttons and end action only), Stop.
        for link in [Link::LastMenu, Link::Resume, Link::Stop] {
            if ui
                .add_enabled_ui(allowed(&link), |ui| {
                    ui.menu_check(*current == link, link_label(&project, &link))
                })
                .inner
                .clicked()
            {
                chosen = Some(link);
            }
        }
        chosen
    }

    fn asset_display_name(&self, id: AssetId) -> String {
        self.session
            .project
            .assets
            .get(&id)
            .map(|asset| asset.name.clone())
            .unwrap_or_else(|| tl!("Unknown").to_string())
    }
}

/// A sub menu of the ▶ menu of a link field, shown selected when the field links into it (M6.519).
fn sub_menu<R>(
    ui: &mut Ui,
    text: impl Into<String>,
    selected: bool,
    mut add_contents: impl FnMut(&mut Ui) -> R,
) -> Option<R> {
    // A Craft submenu row (M9.89); the row that holds the current target shows no mark of its own.
    let _ = selected;
    let mut result = None;
    crate::widgets::submenu(ui, text, |ui| result = Some(add_contents(ui)));
    result
}

/// `targets` with Resume after the last menu (M6.528): the targets of a menu's buttons and end action, the links that
/// run in a menu and can go back to the title the menu was called from.
pub(crate) fn with_resume(targets: &[(String, Link)]) -> Vec<(String, Link)> {
    let mut with = targets.to_vec();
    let at = with
        .iter()
        .position(|(_, link)| *link == Link::LastMenu)
        .map_or(with.len(), |index| index.saturating_add(1));
    with.insert(at, (tl!("Resume").to_string(), Link::Resume));
    with
}

/// Where Encore's "Link Back to Here" sends the field `port` (M6.527): back to the item the field belongs to. A
/// button's own menu with that button highlighted, a timeline from its start, the menu, slideshow, playlist or chapter
/// playlist itself. The disc's fields and a playlist's item list have no item to come back to.
pub(crate) fn link_back_here(port: &Port) -> Option<Link> {
    let node = match port {
        Port::Button { menu, index } | Port::ButtonOverride { menu, index } => {
            return Some(Link::Menu {
                id: *menu,
                button: u32::try_from(*index).ok(),
            });
        }
        Port::EndAction(node) => *node,
        Port::MenuRemote(id) | Port::Override(id) | Port::ParentalAlternative(id) => {
            NodeId::Timeline(*id)
        }
        Port::MenuOverride(id) => NodeId::Menu(*id),
        Port::ChapterPlaylistOverride(id) => NodeId::ChapterPlaylist(*id),
        Port::SlideshowOverride(id) | Port::SlideshowMenuRemote(id) => NodeId::Slideshow(*id),
        Port::FirstPlay | Port::TitleButton | Port::DiscOverride | Port::PlaylistItems(_) => {
            return None;
        }
    };
    Some(match node {
        NodeId::Menu(id) => Link::Menu { id, button: None },
        NodeId::Timeline(id) => Link::Timeline { id, chapter: 0 },
        NodeId::Slideshow(id) => Link::Slideshow { id },
        NodeId::Playlist(id) => Link::Playlist { id },
        NodeId::ChapterPlaylist(id) => Link::ChapterPlaylist { id },
        NodeId::FirstPlay => return None,
    })
}

/// A link field's list has a filter box once it has more targets than this (M6.519).
const LINK_FILTER_FROM: usize = 12;

/// The heading a link target is listed under in a link field's list (English, translated when drawn); the actions
/// (Not set, Stop, Last menu, Resume) come first, under none.
fn link_group(link: &Link) -> Option<&'static str> {
    match link {
        Link::NotSet | Link::Stop | Link::LastMenu | Link::Resume => None,
        Link::Timeline { .. } => Some("Timelines"),
        Link::Menu { .. } => Some("Menus"),
        Link::Slideshow { .. } => Some("Slideshows"),
        Link::Playlist { .. } => Some("Playlists"),
        Link::ChapterPlaylist { .. } => Some("Chapter Playlists"),
    }
}

/// Whether a link target's `name` is kept by the filter `filter` (any part of it, case ignored).
pub(crate) fn link_kept(name: &str, filter: &str) -> bool {
    let filter = filter.trim();
    filter.is_empty() || name.to_lowercase().contains(&filter.to_lowercase())
}

/// 入力欄。入力中の文字は欄が持ち、フォーカスが外れたとき（1 行の欄は Enter でも）に、変わっていれば
/// その文字を返す。フォーカスがないときは `current` を映す。
pub(crate) fn committed_text(
    ui: &mut Ui,
    id_source: &str,
    current: &str,
    multiline: bool,
) -> (egui::Response, Option<String>) {
    committed_text_focused(ui, id_source, current, multiline, false)
}

/// [`committed_text`] that takes the keyboard in this pass when `focus` (Edit ▸ Rename… brings a person there).
pub(crate) fn committed_text_focused(
    ui: &mut Ui,
    id_source: &str,
    current: &str,
    multiline: bool,
    focus: bool,
) -> (egui::Response, Option<String>) {
    // The field keeps what is typed until it commits (craft-ui's typing run): Enter in a one-line field or leaving
    // the field.
    let mut buffer = current.to_owned();
    let edit = if multiline {
        // Encore's Description box is 175 high (13 rows at the 11-point text; M6.464).
        crate::widgets::Text::multiline(&mut buffer).desired_rows(13)
    } else {
        crate::widgets::Text::singleline(&mut buffer)
    };
    // Encore と同じく、パネルの右端まで広げる。
    let width = field_width(ui, 0.0);
    let shown = edit
        .id_source(id_source)
        .desired_width(width)
        .request_focus(focus)
        .show(ui);
    // M6.593: when craft-ui commits the typing run (Enter, Tab, a click elsewhere: the click's pass commits, the
    // keyboard is reported lost only in the next, so the two never met for a click).
    let committed = (shown.committed() && buffer != current).then(|| buffer.clone());
    (shown.response, committed)
}

/// The part of a link's label after the item's name: a chapter ("チャプター 1") or a menu's button.
fn link_sub_label(project: &disccraft_project::Project, link: &Link) -> String {
    let label = link_label(project, link);
    match label.split_once(':') {
        Some((_, rest)) => rest.trim().to_owned(),
        None => label,
    }
}

/// 字幕の揃えの名前。
fn justify_label(side: disccraft_project::SubtitleJustify) -> &'static str {
    match side {
        disccraft_project::SubtitleJustify::Left => tl!("Left"),
        disccraft_project::SubtitleJustify::Center => tl!("Center"),
        disccraft_project::SubtitleJustify::Right => tl!("Right"),
    }
}

/// スライドの字幕のストロークの名前。
fn slide_stroke_label(stroke: disccraft_project::SlideStroke) -> &'static str {
    match stroke {
        disccraft_project::SlideStroke::None => tl!("None"),
        disccraft_project::SlideStroke::Thin => tl!("Thin"),
        disccraft_project::SlideStroke::Medium => tl!("Medium"),
        disccraft_project::SlideStroke::Thick => tl!("Thick"),
        disccraft_project::SlideStroke::ExtraThick => tl!("Extra Thick"),
    }
}

/// スライドのスケールの名前（Encore の一覧の名前）。
fn slide_scale_label(scale: disccraft_project::SlideScale) -> &'static str {
    match scale {
        disccraft_project::SlideScale::ScaleAndMatte => tl!("Scale and Apply Matte"),
        disccraft_project::SlideScale::ScaleAndCrop => tl!("Scale and Crop"),
        disccraft_project::SlideScale::NoScale => tl!("Do Not Scale"),
    }
}

/// Encore の「メディアのカテゴリ」: 素材の中身の種類。
/// Encore's メディアのカテゴリ: a video with sound (`sound`) is "Video and audio", one without "Video".
pub(crate) fn media_category(kind: disccraft_project::AssetKind, sound: bool) -> &'static str {
    use disccraft_project::AssetKind;
    match kind {
        AssetKind::Video if sound => tl!("Video and audio"),
        AssetKind::Video => tl!("Video"),
        AssetKind::Audio => tl!("Audio"),
        AssetKind::Image => tl!("Still image"),
        AssetKind::Subtitle => tl!("Subtitles"),
        AssetKind::Other => tl!("Other"),
    }
}

/// シートの見出し（選択中のものの種類）。
/// What a playlist can hold, with Encore's names: every timeline, slideshow and chapter playlist.
fn playlist_candidates(
    project: &disccraft_project::Project,
) -> Vec<(String, disccraft_project::PlaylistItem)> {
    use disccraft_project::PlaylistItem;
    let mut out = Vec::new();
    for (id, timeline) in &project.timelines {
        out.push((
            tlf!("Timeline: {name}", name = timeline.name),
            PlaylistItem::Timeline(*id),
        ));
    }
    for (id, slideshow) in &project.slideshows {
        out.push((
            tlf!("Slideshow: {name}", name = slideshow.name),
            PlaylistItem::Slideshow(*id),
        ));
    }
    for (id, playlist) in &project.chapter_playlists {
        out.push((
            tlf!("Chapter Playlist: {name}", name = playlist.name),
            PlaylistItem::ChapterPlaylist(*id),
        ));
    }
    out
}

pub(crate) fn sheet_title(ui: &mut Ui, title: &str) {
    let height = ui.spacing().interact_size.y + 4.0;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    ui.painter()
        .rect_filled(rect, crate::theme::FRAME_RADIUS, crate::theme::HEADER);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        title,
        egui::FontId::proportional(SWATCH_MARK_TEXT),
        crate::theme::TEXT_STRONG.get(),
    );
    ui.add_space(crate::theme::TIGHT_GAP);
}

/// A button kind as Encore shows it.
pub(crate) fn button_kind_label(kind: disccraft_project::ButtonKind) -> &'static str {
    use disccraft_project::ButtonKind;
    match kind {
        ButtonKind::Normal => tl!("Normal"),
        ButtonKind::Chapter => tl!("Chapter"),
        ButtonKind::Next => tl!("Next"),
        ButtonKind::Previous => tl!("Previous"),
        ButtonKind::Main => tl!("Main"),
    }
}

/// 右寄せのラベル（幅をそろえる）。
pub(crate) fn prop_label(ui: &mut Ui, text: &str) {
    // 長いラベル（DVD トランスコードステータス: など）は左に切れないよう、その幅まで広げる。
    let text_width = egui::WidgetText::from(text)
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
        .size()
        .x;
    // 同じシートのいちばん長いラベルに幅をそろえる（Encore と同じく右寄せの列になる）。幅は前のフレームで
    // 測ったもの。
    let gap = ui.spacing().item_spacing.x;
    // M6.1004: in a narrow panel the column is only as wide as its labels, and leaves the fields the room they need at
    // least (a longer label ends in "…").
    let (least, most) = sheet_range(ui).map_or((LABEL_WIDTH, f32::INFINITY), |sheet| {
        let least = LABEL_WIDTH.min(sheet.span() * LABEL_SHARE);
        let field = MIN_FIELD + FIELD_MARGIN + gap;
        (least, (sheet.span() - field).max(least))
    });
    let wanted = (text_width + gap).min(most);
    let key = egui::Id::unique("prop_label_column");
    let pass = ui.ctx().cumulative_pass_nr();
    let (seen_pass, column, growing) = ui
        .data(|data| data.get_temp::<(u64, f32, f32)>(key))
        .unwrap_or((pass, least, least));
    let (column, growing) = if seen_pass == pass {
        (column, growing.max(wanted))
    } else {
        (growing, wanted.max(least))
    };
    ui.data_mut(|data| data.insert_temp(key, (pass, column, growing)));
    if wanted > column {
        ui.ctx().request_repaint();
    }
    let size = egui::vec2(column.max(wanted), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        if text_width > size.x {
            ui.add(egui::Label::new(text).truncate());
        } else {
            ui.label(text);
        }
    });
}

/// Blu-ray のタイトルの映像の表示名。
pub(crate) fn bd_video_name(video: disccraft_project::BdVideo) -> &'static str {
    match video {
        disccraft_project::BdVideo::Sd => tl!("SD (MPEG-2)"),
        // Each HD format is MPEG-2 or H.264 as the codec asks (M12.28, M10.39).
        disccraft_project::BdVideo::Hd1080p23 => "1920x1080 23.976p",
        disccraft_project::BdVideo::Hd1080p24 => "1920x1080 24p",
        disccraft_project::BdVideo::Hd1080i59 => "1920x1080 59.94i",
        disccraft_project::BdVideo::Hd1080i50 => "1920x1080 50i",
        disccraft_project::BdVideo::Hd1440p23 => "1440x1080 23.976p",
        disccraft_project::BdVideo::Hd1440p24 => "1440x1080 24p",
        disccraft_project::BdVideo::Hd1440i59 => "1440x1080 59.94i",
        disccraft_project::BdVideo::Hd1440i50 => "1440x1080 50i",
        disccraft_project::BdVideo::Hd720p59 => "1280x720 59.94p",
        disccraft_project::BdVideo::Hd720p50 => "1280x720 50p",
        disccraft_project::BdVideo::Hd720p23 => "1280x720 23.976p",
        disccraft_project::BdVideo::Hd720p24 => "1280x720 24p",
    }
}

/// Blu-ray の映像のコーデックの表示名（M12.28。MPEG-2 はすべての形式: M10.39、H.264 は SD も: M10.41）。
pub(crate) fn bd_codec_name(codec: disccraft_project::BdCodec) -> &'static str {
    match codec {
        disccraft_project::BdCodec::Auto => tl!("Automatic (MPEG-2 for SD and 1080i)"),
        disccraft_project::BdCodec::H264 => tl!("H.264 (every format)"),
        disccraft_project::BdCodec::Mpeg2 => tl!("MPEG-2 (every format)"),
    }
}

/// Why a video that is otherwise a DVD's is converted for one, in words (`asset.transcodeStatus`'s "dvdReason").
fn dvd_reason_text(reason: &serde_json::Value) -> Option<String> {
    let number = |key: &str| reason.get(key).and_then(serde_json::Value::as_i64);
    Some(match reason.get("code")?.as_str()? {
        "longGop" => tlf!(
            "A GOP of {n} frames at {time}: a DVD takes up to {most}",
            n = number("frames")?,
            time = reason.get("timecode")?.as_str()?,
            most = number("most")?
        ),
        "shape" => {
            tl!("Another shape (4:3 or 16:9) than its timeline's: black bars keep it").to_owned()
        }
        "changes" => mismatch_text(disccraft_build::BdMismatch::Changes),
        "cut" => {
            tl!("Trimmed inside a GOP: with its clips cut at GOPs, it would go on the DVD as it is")
                .to_owned()
        }
        _ => return None,
    })
}

/// Why `mismatch` keeps a video from going on a Blu-ray as it is, in words (M6.376).
fn mismatch_text(mismatch: disccraft_build::BdMismatch) -> String {
    use disccraft_build::BdMismatch;
    match mismatch {
        BdMismatch::Codec => tl!("Not H.264 (nor HD MPEG-2 that fits the format)").to_owned(),
        BdMismatch::Profile(profile) => tlf!(
            "H.264 profile {profile}: a Blu-ray takes Main or High",
            profile = match profile {
                66 => "Baseline".to_owned(),
                110 => "High 10".to_owned(),
                122 => "High 4:2:2".to_owned(),
                244 => "High 4:4:4".to_owned(),
                other => other.to_string(),
            }
        ),
        BdMismatch::Chroma => tl!("Not 4:2:0 at 8 bits (10-bit or 4:2:2)").to_owned(),
        BdMismatch::Level(level) => tlf!(
            "H.264 level {level}: a Blu-ray takes up to 4.1",
            level = format!("{}.{}", level / 10, level % 10)
        ),
        BdMismatch::Size(width, height) => tlf!(
            "{width} x {height}: not the Blu-ray video's size",
            width = width,
            height = height
        ),
        BdMismatch::Scan(true) => {
            tl!("Interlaced, and the Blu-ray video is progressive").to_owned()
        }
        BdMismatch::Scan(false) => {
            tl!("Progressive, and the Blu-ray video is interlaced").to_owned()
        }
        BdMismatch::Rate(fps) => tlf!(
            "{rate} fps: not the Blu-ray video's frame rate",
            rate = format!("{fps:.3}")
        ),
        BdMismatch::Bitrate(mbps) => tlf!(
            "{rate} Mbps on average: a Blu-ray takes up to 40",
            rate = format!("{mbps:.1}")
        ),
        BdMismatch::Gaps => {
            tl!("Pictures are missing in the middle (lost packets or a pause)").to_owned()
        }
        BdMismatch::Start => {
            tl!(
                "The pictures start more than a second after the sound, or at a place a disc cannot start at"
            )
            .to_owned()
        }
        BdMismatch::Turned => {
            tl!("Shown turned (a phone held upright): turned as it is transcoded").to_owned()
        }
        BdMismatch::Mirrored => {
            tl!("Shown mirrored (a phone's front camera): mirrored as it is transcoded").to_owned()
        }
        BdMismatch::Changes => {
            tl!("The pictures change their size, shape, frame rate or scanning on the way").to_owned()
        }
    }
}

/// ディスク容量の表示名（BDXL は層の数も）。
fn capacity_name(capacity: Capacity) -> &'static str {
    match capacity {
        Capacity::Dvd5 => "DVD5 (4.7 GB)",
        Capacity::Dvd9 => "DVD9 (8.5 GB)",
        Capacity::Bd25 => "BD25 (25 GB)",
        Capacity::Bd50 => "BD50 (50 GB)",
        Capacity::Bd100 => tl!("BD100 (100 GB, BDXL 3 layers)"),
        Capacity::Bd128 => tl!("BD128 (128 GB, BDXL 4 layers)"),
        Capacity::Custom { .. } => tl!("Custom"),
    }
}

/// 動画の背景にしたときのループの初めの長さ（秒）。
pub(crate) const DEFAULT_LOOP_SECONDS: u32 = 10;
/// モーションメニューのループの最長（秒。検査と同じ）。
const MAX_LOOP_SECONDS: u32 = 30;

/// アセットを 1 つ選ぶ行。選び直したらそのアセットを返す。
fn asset_choice(
    ui: &mut Ui,
    id: &str,
    label: &str,
    assets: &[(AssetId, String)],
    current: Option<AssetId>,
) -> Option<AssetId> {
    let mut chosen = None;
    ui.horizontal(|ui| {
        prop_label(ui, label);
        let width = field_width(ui, 0.0);
        chosen = crate::select::Choice::new(label, current)
            .id_source(id)
            .options(
                assets
                    .iter()
                    .map(|(asset, name)| (Some(*asset), name.clone())),
            )
            .unlisted(tl!("None"))
            .width(width)
            .show(ui)
            .picked
            .flatten();
    });
    chosen
}

/// デュレーションを静止から秒数にしたときの初めの値（秒）。
const DEFAULT_MENU_SECONDS: u32 = 30;

/// ボタンの一覧での表示（「1: 本編を再生」。テキストがなければ「ボタン 1」）。
fn button_title(index: usize, label: &str) -> String {
    let number = index.saturating_add(1);
    if label.trim().is_empty() {
        tlf!("Button {n}", n = number)
    } else {
        format!("{number}: {label}")
    }
}

/// 読み取り専用の行。
pub(crate) fn text_row(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        prop_label(ui, label);
        // 値が長いとき（場所のパス、トランスコードステータス）はパネルの幅で折り返す。
        ui.add(egui::Label::new(value).wrap());
    });
}

/// 選択欄の行。選ばれた値を返す。
/// A row of radio buttons (Encore's 4:3 / 16:9 and authoring mode). Returns the choice when it changes.
fn radio_row<T: Copy + PartialEq + Send + Sync + 'static>(
    ui: &mut Ui,
    label: &str,
    current: T,
    choices: &[(T, &str)],
    enabled: bool,
) -> Option<T> {
    let mut selected = None;
    ui.horizontal(|ui| {
        prop_label(ui, label);
        ui.add_enabled_ui(enabled, |ui| {
            selected = crate::widgets::radio_group(ui, label, current, |ui| {
                ui.horizontal(|ui| {
                    for (value, text) in choices {
                        let _ = crate::widgets::radio(ui, *value, *text);
                    }
                });
            });
        })
        .response
        .disabled_tip(tl!("Not available here."));
    });
    selected
}

/// An audio track combo: 変更なし と 1 … 8。
pub(crate) fn audio_choice_row(
    ui: &mut Ui,
    label: &str,
    id: &str,
    current: Option<u8>,
) -> Option<Option<u8>> {
    let numbers: Vec<String> = (1..=8).map(|n| n.to_string()).collect();
    let mut audio: Vec<(Option<u8>, &str)> = vec![(None, tl!("No Change"))];
    for (index, text) in numbers.iter().enumerate() {
        if let Ok(n) = u8::try_from(index + 1) {
            audio.push((Some(n), text.as_str()));
        }
    }
    choice_row(ui, label, id, current, &audio)
}

/// A subtitle combo: 変更なし / オフ と 1 … 32。
pub(crate) fn subtitle_choice_row(
    ui: &mut Ui,
    label: &str,
    id: &str,
    current: disccraft_project::SubtitleDefault,
) -> Option<disccraft_project::SubtitleDefault> {
    use disccraft_project::SubtitleDefault;
    let numbers: Vec<String> = (1..=32).map(|n| n.to_string()).collect();
    let mut subtitles: Vec<(SubtitleDefault, &str)> = vec![
        (SubtitleDefault::NoChange, tl!("No Change")),
        (SubtitleDefault::Off, tl!("Off")),
    ];
    for (index, text) in numbers.iter().enumerate() {
        if let Ok(n) = u8::try_from(index + 1) {
            subtitles.push((SubtitleDefault::Stream(n), text.as_str()));
        }
    }
    choice_row(ui, label, id, current, &subtitles)
}

/// The command value of a subtitle choice (`null` / `"off"` / the track number).
pub(crate) fn subtitle_value(choice: disccraft_project::SubtitleDefault) -> serde_json::Value {
    use disccraft_project::SubtitleDefault;
    match choice {
        SubtitleDefault::NoChange => serde_json::Value::Null,
        SubtitleDefault::Off => serde_json::Value::from("off"),
        SubtitleDefault::Stream(n) => serde_json::Value::from(n),
    }
}

fn choice_row<T: Copy + PartialEq>(
    ui: &mut Ui,
    label: &str,
    id: &str,
    current: T,
    choices: &[(T, &str)],
) -> Option<T> {
    // The field chooses among the choices' places (a value may borrow, which the field cannot keep).
    let at = choices.iter().position(|(value, _)| *value == current);
    let mut selected = None;
    ui.horizontal(|ui| {
        prop_label(ui, label);
        let width = field_width(ui, 0.0);
        selected = crate::select::Choice::new(label, at)
            .id_source(id)
            .options(
                choices
                    .iter()
                    .enumerate()
                    .map(|(index, (_, text))| (Some(index), *text)),
            )
            .unlisted("")
            .width(width)
            .show(ui)
            .picked
            .flatten()
            .and_then(|index| choices.get(index))
            .map(|(value, _)| *value);
    });
    selected
}

/// テレビ方式の画面サイズ（今のトランスコードの出力）。
pub(crate) fn frame_size(standard: VideoStandard) -> (u32, u32) {
    match standard {
        VideoStandard::Ntsc => (720, 480),
        VideoStandard::Pal => (720, 576),
    }
}

/// フレームレートの表示（29.97 fps など）。
fn frame_rate_text(standard: VideoStandard) -> String {
    let (num, den) = frame_rate(standard);
    fps_text(f64::from(num) / f64::from(den.max(1)))
}

/// fps の値の表示（24 fps、29.97 fps など）。
pub(crate) fn fps_text(fps: f64) -> String {
    if (fps - fps.round()).abs() < 0.001 {
        format!("{fps:.0} fps")
    } else {
        format!("{fps:.2} fps")
    }
}

#[cfg(test)]
mod tests {
    use super::{frame_rate_text, frame_size};
    use disccraft_project::VideoStandard;

    #[test]
    fn bluray_guards_can_be_saved_undone_and_cleared_on_sd() {
        #![allow(clippy::unwrap_used)]
        use crate::i18n::tl;
        use crate::workspace::{DockLayout, Panel};
        use craft_behavior::dock::Node;
        use disccraft_project::BdVideo;
        use serde_json::json;

        let dir = disccraft_test_support::TempDir::new("disc-guards").unwrap();
        let path = dir.join("test.dcproj");
        let mut window = crate::ui_test::Window::new();
        window.run("file.new", json!({ "kind": "bluRay" }));
        window.run("disc.setBlurayVideo", json!({ "video": "1080p24" }));
        // Maximise the Disc panel so the test need not depend on the default dock's scroll offset.
        window.app.dock.reset(&DockLayout::new(
            Some(Node::tabs(vec![Panel::Disc], 0)),
            Vec::new(),
        ));
        let _ = window.settle();

        let flags = |window: &crate::ui_test::Window| {
            let s = &window.app.session.project.settings;
            (s.bd_source_video_only, s.bd_reject_audio_tail)
        };
        let flac = |w: &crate::ui_test::Window| w.app.session.project.settings.bd_require_flac_lpcm;
        assert!(!flac(&window));
        let _ = window.click(tl!("Require LPCM for FLAC"));
        assert!(flac(&window));
        assert_eq!(flags(&window), (false, false));
        window.app.undo();
        assert!(!flac(&window));
        let _ = window.settle();
        let _ = window.click(tl!("Require LPCM for FLAC"));
        let undo_depth = window.app.session.undo_depth();
        assert_eq!(flags(&window), (false, false));
        let _ = window.click(tl!("Keep source video"));
        let _ = window.click(tl!("Reject audio truncation"));
        assert_eq!(flags(&window), (true, true));
        assert_eq!(window.app.session.undo_depth(), undo_depth + 2);
        window.app.undo();
        assert_eq!(flags(&window), (true, false));
        let _ = window.settle();
        let _ = window.click(tl!("Reject audio truncation"));
        window.run("file.saveAs", json!({ "path": path }));
        window.app.open_path(&path).unwrap();
        assert_eq!(flags(&window), (true, true));
        assert!(flac(&window));

        window.app.show_panel(Panel::Disc);
        let _ = window.settle();
        let _ = window.click("1920x1080 24p");
        let _ = window.click(tl!("SD (MPEG-2)"));
        assert_eq!(window.app.session.project.settings.bd_video, BdVideo::Sd);
        assert_eq!(flags(&window), (true, true));
        assert!(window.shows(tl!("Turn off the active HD-only options to build in SD.")));
        let _ = window.click(tl!("Keep source video"));
        let _ = window.click(tl!("Reject audio truncation"));
        assert_eq!(flags(&window), (false, false));
        let _ = window.click(tl!("Keep source video"));
        let _ = window.click(tl!("Reject audio truncation"));
        assert_eq!(flags(&window), (false, false));
        assert!(flac(&window));
        let _ = window.click(tl!("Require LPCM for FLAC"));
        assert!(!flac(&window));
        window.run("file.save", json!({}));
        window.app.open_path(&path).unwrap();
        assert_eq!(flags(&window), (false, false));
        assert_eq!(window.app.session.project.settings.bd_video, BdVideo::Sd);
    }

    /// M6.527: "Link Back to Here" goes back to the field's own item: a button's menu with that button, a timeline
    /// from its start, a menu or a list itself; the disc's fields have none.
    #[test]
    fn link_back_here_is_the_fields_own_item() {
        use super::link_back_here;
        use crate::flowchart::{NodeId, Port};
        use disccraft_project::{Link, MenuId, TimelineId};
        assert_eq!(
            link_back_here(&Port::Button {
                menu: MenuId(2),
                index: 3
            }),
            Some(Link::Menu {
                id: MenuId(2),
                button: Some(3)
            })
        );
        assert_eq!(
            link_back_here(&Port::EndAction(NodeId::Timeline(TimelineId(4)))),
            Some(Link::Timeline {
                id: TimelineId(4),
                chapter: 0
            })
        );
        assert_eq!(
            link_back_here(&Port::MenuRemote(TimelineId(4))),
            Some(Link::Timeline {
                id: TimelineId(4),
                chapter: 0
            })
        );
        assert_eq!(
            link_back_here(&Port::MenuOverride(MenuId(5))),
            Some(Link::Menu {
                id: MenuId(5),
                button: None
            })
        );
        assert_eq!(
            link_back_here(&Port::EndAction(NodeId::Playlist(7))),
            Some(Link::Playlist { id: 7 })
        );
        assert_eq!(link_back_here(&Port::FirstPlay), None);
        assert_eq!(link_back_here(&Port::DiscOverride), None);
        assert_eq!(link_back_here(&Port::PlaylistItems(7)), None);
    }

    /// M6.519: a link field's list puts its targets under a heading for each kind (the actions first, under none),
    /// and its filter keeps a target when any part of its name matches, case ignored.
    #[test]
    fn link_targets_are_listed_by_kind_and_filtered_by_name() {
        use super::{link_group, link_kept};
        use disccraft_project::{Link, MenuId, TimelineId};
        assert_eq!(link_group(&Link::Stop), None);
        assert_eq!(
            link_group(&Link::Timeline {
                id: TimelineId(1),
                chapter: 2
            }),
            Some("Timelines")
        );
        assert_eq!(
            link_group(&Link::Menu {
                id: MenuId(1),
                button: None
            }),
            Some("Menus")
        );
        assert!(link_kept("Menu: Main", ""));
        assert!(link_kept("Menu: Main", "  main "));
        assert!(link_kept("メイキング: チャプター 1", "メイキ"));
        assert!(!link_kept("Menu: Main", "trip"));
    }

    #[test]
    fn frame_rates_read_like_the_standard() {
        assert_eq!(frame_rate_text(VideoStandard::Ntsc), "29.97 fps");
        assert_eq!(frame_rate_text(VideoStandard::Pal), "25 fps");
        assert_eq!(frame_size(VideoStandard::Pal), (720, 576));
    }
}

/// What Encore CS6 appends to the First Play field for the disc's Set Audio / Set Subtitle: 「; A2, S1」 for audio
/// track 2 and subtitle track 1, only the parts that are set (nothing when both are "no change").
pub(crate) fn first_play_streams(settings: &disccraft_project::DiscSettings) -> String {
    use disccraft_project::SubtitleDefault;
    let mut parts = Vec::new();
    if let Some(track) = settings.audio_default {
        parts.push(format!("A{track}"));
    }
    match settings.subtitle_default {
        SubtitleDefault::NoChange => {}
        SubtitleDefault::Off => parts.push("S-".to_owned()),
        SubtitleDefault::Stream(track) => parts.push(format!("S{track}")),
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("; {}", parts.join(", "))
    }
}

#[cfg(test)]
mod first_play_tests {
    use super::first_play_streams;
    use disccraft_project::{DiscSettings, SubtitleDefault};

    #[test]
    fn the_first_play_field_names_the_set_streams() {
        let mut settings = DiscSettings::default();
        assert_eq!(first_play_streams(&settings), "");
        settings.audio_default = Some(2);
        settings.subtitle_default = SubtitleDefault::Stream(1);
        // As read in Encore CS6: 「ntsc:チャプター 1; A2, S1」.
        assert_eq!(first_play_streams(&settings), "; A2, S1");
        settings.audio_default = None;
        assert_eq!(first_play_streams(&settings), "; S1");
    }
}

/// スライドのパン（Encore のエフェクトの「パン」）の表示名。
fn slide_pan_label(pan: disccraft_project::SlidePan) -> &'static str {
    match pan {
        disccraft_project::SlidePan::None => tl!("None"),
        disccraft_project::SlidePan::Left => tl!("Pan Left"),
        disccraft_project::SlidePan::Right => tl!("Pan Right"),
        disccraft_project::SlidePan::Up => tl!("Pan Up"),
        disccraft_project::SlidePan::Down => tl!("Pan Down"),
    }
}

/// スライドのズーム（Encore のエフェクトの「ズーム」）の表示名。
fn slide_zoom_label(zoom: disccraft_project::SlideZoom) -> &'static str {
    match zoom {
        disccraft_project::SlideZoom::In => tl!("Zoom In"),
        disccraft_project::SlideZoom::Out => tl!("Zoom Out"),
        disccraft_project::SlideZoom::None => tl!("None"),
    }
}

#[cfg(test)]
mod category_tests {
    use super::media_category;
    use crate::i18n::tl;
    use disccraft_project::AssetKind;

    /// M6.319: Encore's media category: a video file with sound is "Video and audio" (h264_aac.mp4: ビデオと
    /// オーディオ), one without "Video" (ntsc.m2v: ビデオ); the other kinds whatever their sound.
    #[test]
    fn a_video_without_sound_is_video() {
        assert_eq!(
            media_category(AssetKind::Video, true),
            tl!("Video and audio")
        );
        assert_eq!(media_category(AssetKind::Video, false), tl!("Video"));
        assert_eq!(tl!("Video"), "ビデオ");
        assert_eq!(media_category(AssetKind::Audio, false), tl!("Audio"));
        assert_eq!(media_category(AssetKind::Image, true), tl!("Still image"));
    }
}
