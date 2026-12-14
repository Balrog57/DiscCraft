//! タイムライン ▸ オーディオトラックを追加… / 字幕トラックを追加… / オーディオトラックを削除 / 字幕トラックを削除
//! （Encore のタイムラインメニューと同じ項目。[docs/ui-parity.md](../../../docs/ui-parity.md) §3.1）。
//!
//! DiscCraft のトラックは必ずアセットを持つので、追加のときにアセットと言語をダイアログで選ぶ。オーディオ
//! トラックには、音声のファイルのほか、音声のある映像のファイル（その音声）も置ける（Encore と同じく、映像と
//! 音声は別のトラック）。

use crate::app::{DiscCraftApp, Selection};
use crate::gui_params;
use crate::i18n::{tl, tlf};

use craft_ui::sections::DialogRole;
use disccraft_project::{AssetId, AssetKind, TimelineId};
use serde_json::Value;

/// トラックの種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackKind {
    /// オーディオトラック。
    Audio,
    /// 字幕トラック。
    Subtitle,
}

impl TrackKind {
    /// ダイアログの見出し。
    fn title(self) -> &'static str {
        match self {
            Self::Audio => tl!("Add Audio Track"),
            Self::Subtitle => tl!("Add Subtitle Track"),
        }
    }

    /// 追加するコマンドとパラメータ。
    fn add_command(self, timeline: u64, asset: u64, language: &str) -> (&'static str, Value) {
        match self {
            Self::Audio => (
                "timeline.addAudioTrack",
                gui_params::add_audio_track(timeline, asset, language),
            ),
            Self::Subtitle => (
                "timeline.addSubtitleTrack",
                gui_params::add_subtitle_track(timeline, asset, language),
            ),
        }
    }

    /// 削除するコマンド。
    fn remove_command(self) -> &'static str {
        match self {
            Self::Audio => "timeline.removeAudioTrack",
            Self::Subtitle => "timeline.removeSubtitleTrack",
        }
    }
}

/// 「トラックを追加」ダイアログの状態。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TrackDialog {
    /// 追加先のタイムライン。
    timeline: TimelineId,
    /// トラックの種類。
    kind: TrackKind,
    /// 選んだアセット。
    asset: Option<AssetId>,
    /// 言語コード（ja、en など）。
    language: String,
}

impl DiscCraftApp {
    /// タイムラインメニューの対象: 選択中のタイムライン、なければタイムラインビューアのタイムライン（Encore と
    /// 同じく、ビューアに出ているタイムラインにトラックを足せる）。
    pub(crate) fn selected_timeline(&self) -> Option<TimelineId> {
        match self.selection {
            Selection::Timeline(id) => Some(id),
            _ => self.viewer_timeline(),
        }
    }

    /// 選択中のタイムラインにある、`kind` のトラックの数。
    pub(crate) fn track_count(&self, kind: TrackKind) -> usize {
        let Some(timeline) = self
            .selected_timeline()
            .and_then(|id| self.session.project.timeline(id))
        else {
            return 0;
        };
        match kind {
            TrackKind::Audio => timeline.audio.len(),
            TrackKind::Subtitle => timeline.subtitles.len(),
        }
    }

    /// 「トラックを追加」ダイアログを開く。最初のアセットを選んでおく。
    pub(crate) fn open_track_dialog(&mut self, kind: TrackKind) {
        let Some(timeline) = self.selected_timeline() else {
            return;
        };
        let asset = self.track_assets(kind).first().map(|(id, _)| *id);
        let language = self.default_track_language(kind);
        self.track_dialog = Some(TrackDialog {
            timeline,
            kind,
            asset,
            language,
        });
    }

    /// 新しいトラックの言語の初め: 環境設定 ▸ タイムライン の言語、なければディスクのオーディオの言語、なければ
    /// DiscCraft の表示言語（M13.8 と同じ）。
    pub(crate) fn default_track_language(&self, kind: TrackKind) -> String {
        let preferred = match kind {
            TrackKind::Audio => &self.timeline_prefs.audio_language,
            TrackKind::Subtitle => &self.timeline_prefs.subtitle_language,
        };
        if !preferred.is_empty() {
            return preferred.clone();
        }
        self.session
            .project
            .settings
            .audio_language
            .clone()
            .unwrap_or_else(|| crate::i18n::current().code().to_owned())
    }

    /// プロジェクトパネルからタイムラインビューアへドロップされた項目（Encore と同じく、素材をタイムラインへ
    /// ドラッグして足す）: 映像はビデオトラックの最後へ（音はそれに付いて。空のタイムラインでは最初のクリップに）、
    /// 音声は音声トラック、字幕は字幕トラックとして、その場で足す（取り消せる）。
    pub(crate) fn drop_on_timeline(&mut self, timeline: TimelineId, item: u64) {
        let asset = AssetId(item);
        let Some(kind) = self
            .session
            .project
            .assets
            .get(&asset)
            .map(|asset| asset.kind)
        else {
            self.status =
                tl!("Drop audio, a video with sound or subtitles onto a timeline").to_string();
            return;
        };
        // Encore: a video dropped on the timeline is butted on to the end of the clips, with a chapter at the join,
        // and its sound goes with it (M6.579: a video with sound added only its sound as a track before, so an empty
        // timeline got no picture); on an empty timeline it becomes the first clip.
        if kind == disccraft_project::AssetKind::Video {
            if let Some(answer) = self.run_command(
                "timeline.appendVideo",
                serde_json::json!({ "timeline": timeline.0, "asset": item }),
            ) {
                // (M6.1040: what could not be taken of it is said rather.)
                self.status = crate::undecoded::source_words(&answer)
                    .unwrap_or_else(|| tl!("Added a video clip").to_string());
            }
            return;
        }
        let track = match kind {
            disccraft_project::AssetKind::Audio => Some(TrackKind::Audio),
            disccraft_project::AssetKind::Subtitle => Some(TrackKind::Subtitle),
            _ => None,
        };
        let Some(track) = track else {
            self.status =
                tl!("Drop audio, a video with sound or subtitles onto a timeline").to_string();
            return;
        };
        // M6.1000: subtitles whose file name says their language are in it, as through Import Subtitles.
        let named = (track == TrackKind::Subtitle)
            .then(|| self.session.project.assets.get(&asset))
            .flatten()
            .and_then(|found| {
                crate::subtitles::language_from_name(std::path::Path::new(&found.path))
            });
        let language = named.unwrap_or_else(|| self.default_track_language(track));
        let (command, params) = track.add_command(timeline.0, item, &language);
        if self.run_command(command, params).is_some() {
            self.status = match track {
                TrackKind::Audio => tl!("Added an audio track").to_string(),
                TrackKind::Subtitle => tl!("Added a subtitle track").to_string(),
            };
        }
    }

    /// `asset` を選んだ状態でトラックの追加ダイアログを開く（字幕を読み込み… の続き）。
    pub(crate) fn open_track_dialog_with(
        &mut self,
        timeline: TimelineId,
        kind: TrackKind,
        asset: AssetId,
        language: String,
    ) {
        self.track_dialog = Some(TrackDialog {
            timeline,
            kind,
            asset: Some(asset),
            language,
        });
    }

    /// 選択中のタイムラインの、いちばん下の `kind` のトラックを削除する。
    pub(crate) fn remove_last_track(&mut self, kind: TrackKind) {
        let Some(timeline) = self.selected_timeline() else {
            return;
        };
        let Some(track) = self.track_count(kind).checked_sub(1) else {
            return;
        };
        let _ = self.run_command(
            kind.remove_command(),
            gui_params::remove_track(timeline.0, track),
        );
    }

    /// `kind` のトラックに置けるアセット（id と名前、プロジェクトの順）。オーディオトラックには音声のファイルと、
    /// 音声のある映像のファイル（名前に「の音声」を添える）。
    fn track_assets(&mut self, kind: TrackKind) -> Vec<(AssetId, String)> {
        let candidates: Vec<(AssetId, AssetKind, String)> = self
            .session
            .project
            .assets
            .values()
            .map(|asset| (asset.id, asset.kind, asset.name.clone()))
            .collect();
        let mut out = Vec::new();
        for (id, asset_kind, name) in candidates {
            match (kind, asset_kind) {
                (TrackKind::Audio, AssetKind::Audio)
                | (TrackKind::Subtitle, AssetKind::Subtitle) => {
                    out.push((id, name));
                }
                (TrackKind::Audio, AssetKind::Video) if self.asset_probe(id).audio => {
                    out.push((id, tlf!("{name} (sound)", name = name)));
                }
                _ => {}
            }
        }
        out
    }

    /// 「トラックを追加」ダイアログ（開いているときだけ描く）。
    pub(crate) fn track_dialog_window(&mut self, ui: &mut egui::Ui) {
        let Some(mut state) = self.track_dialog.clone() else {
            return;
        };
        let assets = self.track_assets(state.kind);

        let has_asset = state.asset.is_some();
        let answer = crate::widgets::dialog("track_dialog", state.kind.title())
            .button_if(tl!("OK"), DialogRole::Accept, has_asset)
            .button(tl!("Cancel"), DialogRole::Cancel)
            .show(ui, |ui| {
                ui.set_width(340.0);
                egui::Grid::new("track_dialog_grid")
                    .num_columns(2)
                    .spacing([8.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(tl!("Asset:"));
                        let current = assets
                            .iter()
                            .find(|(id, _)| Some(*id) == state.asset)
                            .map_or_else(|| tl!("None").to_owned(), |(_, name)| name.clone());
                        if let Some(asset) = crate::select::Choice::new(tl!("Asset:"), state.asset)
                            .options(assets.iter().map(|(id, name)| (Some(*id), name.clone())))
                            .unlisted(current)
                            .width(220.0)
                            .show(ui)
                            .picked
                        {
                            state.asset = asset;
                        }
                        ui.end_row();

                        ui.label(tl!("Language:"));
                        ui.add(
                            crate::widgets::Text::singleline(&mut state.language)
                                .desired_width(80.0),
                        );
                        ui.end_row();
                    });
                if assets.is_empty() {
                    ui.small(match state.kind {
                        TrackKind::Audio => {
                            tl!("Import an audio file or a video with sound first.")
                        }
                        TrackKind::Subtitle => tl!("Import a subtitle file (.srt) first."),
                    });
                }
            });

        match answer.accepted() {
            Some(true) => {
                self.track_dialog = None;
                if let Some(asset) = state.asset {
                    let (command, params) =
                        state
                            .kind
                            .add_command(state.timeline.0, asset.0, state.language.trim());
                    let added = self.run_command(command, params);
                    // Encore と同じく、足した字幕トラックをモニターに出す。
                    if state.kind == TrackKind::Subtitle
                        && let Some(track) = added
                            .and_then(|value| value.get("track").and_then(Value::as_u64))
                            .and_then(|track| usize::try_from(track).ok())
                    {
                        let _ = self.shown_subtitles.insert(state.timeline, Some(track));
                    }
                }
            }
            Some(false) => self.track_dialog = None,
            None => self.track_dialog = Some(state),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::TrackKind;
    use crate::app::Selection;
    use crate::i18n::tl;
    use disccraft_project::{AssetId, TimelineId};
    use serde_json::json;

    /// M6.623: Project panel rows dropped on the Timeline Viewer (Encore): a sound becomes an audio track, subtitles
    /// a subtitle track, a picture says what can be dropped there; the Add Track dialog's OK adds the track it shows.
    #[test]
    fn items_dropped_on_a_timeline_become_tracks() {
        let dir =
            std::env::temp_dir().join(format!("disccraft-timeline-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = crate::sweep_tests::write_files(&dir, false);
        let mut window = crate::ui_test::Window::new();
        let mut import = |path: &std::path::Path| {
            AssetId(
                window.run("asset.import", json!({ "path": path }))["asset"]
                    .as_u64()
                    .unwrap(),
            )
        };
        let sound = import(&files[1]);
        let _ = import(&files[2]);
        let _ = import(&files[3]);
        let made = window.run("timeline.create", json!({ "name": "Feature Film" }));
        let timeline = TimelineId(made["timeline"].as_u64().unwrap());
        window.app.select(Selection::Timeline(timeline));
        window
            .app
            .show_panel(crate::workspace::Panel::TimelineViewer);
        window.app.show_panel(crate::workspace::Panel::Project);
        let _ = window.settle_media();
        let tracks = |window: &crate::ui_test::Window| {
            let found = window.app.session.project.timeline(timeline).unwrap();
            (found.audio.len(), found.subtitles.len())
        };
        let (audio, subtitles) = tracks(&window);
        // A point in the viewer (its ruler; the ruler's times change once a track makes the timeline longer).
        let onto = window.text_at("00;00;27;22");
        let drop_on_viewer = |window: &mut crate::ui_test::Window, row: &str| {
            let from = window.text_at(row);
            let _ = window.drag(from, onto);
            let _ = window.settle_media();
        };

        drop_on_viewer(&mut window, "sound.wav");
        assert_eq!(tracks(&window).0, audio + 1, "{}", window.app.status);
        drop_on_viewer(&mut window, "subtitles.srt");
        assert_eq!(tracks(&window).1, subtitles + 1, "{}", window.app.status);
        let from = window.text_at("picture.png");
        let _ = window.drag(from, onto);
        assert_eq!(
            window.app.status,
            tl!("Drop audio, a video with sound or subtitles onto a timeline")
        );

        window
            .app
            .open_track_dialog_with(timeline, TrackKind::Audio, sound, "en".to_owned());
        let _ = window.settle();
        let _ = window.click(tl!("OK"));
        assert!(window.app.track_dialog.is_none());
        assert_eq!(tracks(&window).0, audio + 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// M6.1040: the sound of a video that its timeline did not get is named, however the video came there. (Its drop on an
    /// empty timeline and File ▸ Import ▸ Timeline… said over it that all went well.)
    #[test]
    fn sound_left_out_of_a_dropped_video_is_said() {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("ffmpeg not found; skipping");
            return;
        };
        let dir = disccraft_test_support::TempDir::new("drop-true-hd").unwrap();
        let video = dir.join("a.mkv");
        let made = std::process::Command::new(ffmpeg)
            .args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i"])
            .args(["testsrc2=size=320x240:rate=30000/1001:duration=1", "-f"])
            .args(["lavfi", "-i", "sine=sample_rate=48000:duration=1"])
            .args(["-c:v", "mpeg2video", "-c:a", "truehd", "-strict", "-2"])
            .arg(&video)
            .status();
        assert!(made.unwrap().success());
        let mut window = crate::ui_test::Window::new();
        let asset = window.run("asset.import", json!({ "path": video }))["asset"].clone();
        let made = window.run("timeline.create", json!({ "name": "Feature Film" }));
        let timeline = TimelineId(made["timeline"].as_u64().unwrap());
        let is_said = |status: &str| status.contains("Dolby TrueHD");
        window
            .app
            .drop_on_timeline(timeline, asset.as_u64().unwrap());
        assert!(is_said(&window.app.status), "{}", window.app.status);
        window.app.status.clear();
        window.app.import_timeline_paths(&[video]);
        assert!(is_said(&window.app.status), "{}", window.app.status);
    }
}
