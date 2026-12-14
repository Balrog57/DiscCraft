use crate::build_panel::{
    BuildJob, ProblemView, SimulateSummary, Usage, parse_problems, parse_usage,
};
use crate::i18n::{Language, tl, tlf};
use crate::menu_editor::{CanvasDrag, HighlightPreview, MenuTexture};
use crate::menubar::ViewRequest;
use crate::monitor::PreviewState;
use crate::welcome::{Welcome, WelcomeChoice};
use crate::workspace::{Dock, Panel, WorkspaceId, load_language, load_recent, load_workspace};

use disccraft_build::{BuildReport, OutputKind};
use disccraft_engine::{Session, find_command};
use disccraft_project::{
    AssetId, Capacity, DiscKind, Link, MenuId, Rect, TimelineId, VideoStandard,
};

use crate::file_dialogs::{Then, ask};
use craft_dialogs::FileDialog;
use egui::{self, Context, Ui};
use serde_json::{self, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Current central-panel selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Selection {
    None,
    Asset(AssetId),
    Timeline(TimelineId),
    Menu(MenuId),
    Slideshow(u64),
    Playlist(u64),
    /// A chapter playlist.
    ChapterPlaylist(u64),
}

/// M6.593: text typed into a field of the Properties panel and not yet committed, with what it is for. When the
/// selection moves on before the field commits it (a click on the menu or another item, handled before the panel is
/// drawn, so the field is not there to commit), it is committed to that target, as Encore keeps a name typed and
/// left with a click (a tester, 2026-12-02: names and button texts were lost unless Enter was pressed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingText {
    /// An item's name (the Name row).
    Name { item: Selection, text: String },
    /// A button's text.
    ButtonText {
        menu: MenuId,
        button: usize,
        text: String,
    },
}

/// Desktop application state.
pub struct DiscCraftApp {
    pub(crate) session: Session,
    pub(crate) selection: Selection,
    /// The item copied in the Project panel (Copy in its right-click menu), for Paste to make a copy of.
    pub(crate) project_clipboard: Selection,
    pub(crate) status: String,
    pub(crate) language: Language,
    /// The interface's theme, shared with the other Craft apps (M9.81).
    pub(crate) themes: crate::theme_choice::Themes,
    /// 使っているワークスペース。
    pub(crate) workspace: WorkspaceId,
    /// 今のパネルの並び（craft-ui のドッキング。ワークスペースから始まり、ドラッグやウィンドウメニューで変わる）。
    pub(crate) dock: Dock,
    /// 並びが変わって、まだ設定に保存していない。
    pub(crate) dock_dirty: bool,
    /// フレームを最大化 で最大化しているフレームのパネル（Encore と同じく、もう一度選ぶと元の大きさに戻る）。
    pub(crate) maximized_panel: Option<crate::workspace::Panel>,
    /// 前のフレームで描いた各パネルの中身の場所（パネルのメニューの ドッキングを解除 で、浮かべる窓の場所と大きさ）。
    pub(crate) panel_bodies: Vec<(crate::workspace::Panel, egui::Rect)>,
    /// What the docking reads of each panel (its tab's text), kept between frames: it reads them again only when they
    /// change (M9.54).
    pub(crate) dock_specs: craft_ui::contract::Tracked<crate::dock::DiscSpecs>,
    /// The tab menu to show (M9.55): its window, its panel, where it opens, and whether it opens in this frame.
    pub(crate) tab_menu: Option<(egui::ViewportId, crate::workspace::Panel, egui::Pos2, bool)>,
    /// The shortcuts pressed in a panel's own OS window, run by the main window's next pass (M9.55).
    pub(crate) queued_actions: Vec<crate::actions::Action>,
    /// Whether a modal dialog was open in the main window at the end of its last pass: the panels in their own OS
    /// windows take no input meanwhile (M9.55).
    pub(crate) modal_open: bool,
    /// The menu bar's rows chosen since the last frame, as the UI runtime fired them (M9.54).
    pub(crate) fired_menu: Vec<craft_keymap::CommandRef>,
    /// The commands of the menu rows the last frame laid out: a fired row names one of them.
    pub(crate) menu_commands: crate::menu_model::Commands,
    /// The menu bar as last laid out, kept so the bar redraws its last run while nothing changed.
    pub(crate) menu_bar_model: craft_ui::contract::Tracked<craft_menu::MenuBar>,
    /// 名前を付けて保存したワークスペース（作った順）。
    pub(crate) user_workspaces: Vec<String>,
    /// 「新規ワークスペース…」ダイアログの名前の欄（開いているときだけ）。
    pub(crate) new_workspace: Option<String>,
    /// 開いたプロジェクトのタイムラインの波形を、次のフレームで裏で作り始める。
    pub(crate) preload_waveforms: bool,
    /// 次のフレームで名前の入力欄にフォーカスを移す（名前の変更）。
    pub(crate) focus_rename: bool,
    /// タイムラインのビューへの依頼（ズーム、チャプターポイントの追加と消去）。
    pub(crate) view_request: Option<ViewRequest>,
    /// 最後に開いたメニュー / タイムライン / スライドショー（ビューアは選択が変わっても表示を続ける）。
    pub(crate) last_menu: Option<MenuId>,
    pub(crate) last_timeline: Option<TimelineId>,
    pub(crate) last_slideshow: Option<u64>,
    pub(crate) last_chapter_playlist: Option<u64>,
    /// M6.539: ビューアで開いた項目（開いた順に 1 つずつ。Encore のビューアのタブの ▼ の一覧。閉じると外れる）。
    pub(crate) opened: Vec<Selection>,
    /// チャプター再生リストビューアで選んだマスターのチャプター（再生リスト, チャプター番号）とエントリ。
    pub(crate) chapter_playlist_pick: Option<(u64, usize)>,
    /// M6.425: every master chapter picked (Shift / Ctrl+click, Ctrl+A) for the chapter playlist of
    /// `chapter_playlist_pick`, which is the anchor of a Shift+click range.
    pub(crate) chapter_playlist_picks: Vec<usize>,
    pub(crate) chapter_entry_pick: Option<(u64, usize)>,
    /// アセットの `asset.probe` の結果（キーはアセット ID）。
    pub(crate) durations: BTreeMap<u64, crate::project_panel::ProbeInfo>,
    /// The length measured of each timeline shown.
    pub(crate) timeline_lengths: BTreeMap<u64, crate::timeline_view::DurationProbe>,
    /// アセットのサムネール（`asset.thumbnail` の結果。作れなかったものは `None`）。
    pub(crate) thumbnails: BTreeMap<u64, Option<egui::TextureHandle>>,
    /// 映像アセットの最後のフレーム（タイムラインのビデオトラックの末尾に描く）。
    pub(crate) last_frames: BTreeMap<u64, Option<egui::TextureHandle>>,
    /// オーディオトラックの波形（アセットごと、別のスレッドで作る）。
    pub(crate) waveforms: crate::waveforms::Waveforms,
    /// The file each asset had, and the document and revision it was looked at ([`Self::follow_asset_files`]).
    pub(crate) asset_files: BTreeMap<u64, AssetLook>,
    pub(crate) asset_files_at: Option<(u64, u64)>,
    /// Which of the assets' files are there.
    pub(crate) file_watch: crate::file_watch::FileWatch,
    /// The pictures along the video clips in the Timeline viewer (M6.483).
    pub(crate) clip_thumbs: crate::clip_thumbs::ClipThumbs,
    /// 起動時のようこそ画面と新規プロジェクトダイアログ。
    pub(crate) welcome: Welcome,
    /// The file dialogs asked for and their answers (M9.64, [`crate::file_dialogs`]).
    pub(crate) dialogs: craft_dialogs::Dialogs<(FileDialog, Then)>,
    /// 最近使ったプロジェクト（新しい順）。
    pub(crate) recent: Vec<PathBuf>,
    /// 「プロジェクトをチェック」のウィンドウ。
    pub(crate) check_window: crate::check_window::CheckWindow,
    /// 未保存の変更の確認のあとに実行する操作。
    pub(crate) pending_action: Option<crate::confirm::PendingAction>,
    /// M6.688: an action that ends the project, asked while a build, Transcode Now or Render of it runs (Stop / Cancel).
    pub(crate) stop_prompt: Option<crate::confirm::PendingAction>,
    /// M6.688: that action after Stop, run once the job has ended.
    pub(crate) after_stop: Option<crate::confirm::PendingAction>,
    /// ビルドの前のチェックで問題が見つかり、「表示 / 無視して続行 / キャンセル」を出しているか。
    pub(crate) build_prompt: bool,
    /// A build that waits for an answer: a drive has too little room for it (M6.1064).
    pub(crate) room_prompt: Option<disccraft_build::room::RoomShort>,
    /// 失敗したビルドのエラー。OK を押すまでダイアログに出す（M6.503）。
    pub(crate) build_failure: Option<String>,
    /// The dialog of a project that could not be opened or saved (M6.966).
    pub(crate) project_failure: Option<crate::failures::ProjectFailure>,
    /// タイムライン ▸ FilmCraft のマーカーを読み込み… のダイアログ（開いている間だけ）。
    pub(crate) film_marker_dialog: Option<crate::filmcraft::FilmMarkerDialog>,
    /// FilmCraft で書き出している最中のシーケンス（終わるとタイムラインになる）。
    pub(crate) film_export: Option<crate::filmcraft::FilmExport>,
    /// 確認済みで、ウィンドウを閉じてよい。
    pub(crate) allow_close: bool,
    /// 環境設定ダイアログ。
    pub(crate) prefs: crate::prefs::PrefsWindow,
    /// 環境設定 ▸ タイムライン（起動時に読み、変えたら保存する）。
    pub(crate) timeline_prefs: crate::workspace::TimelinePrefs,
    /// Preferences ▸ Preview: the player the previews stand for.
    pub(crate) preview_prefs: crate::workspace::PreviewPrefs,
    /// ライブラリパネルの状態。
    pub(crate) library: crate::library_panel::LibraryState,
    /// ユーザーがライブラリに足した項目（`library.json`）。
    pub(crate) user_library: crate::user_library::UserLibrary,
    /// The characters of the next text typed (Encore: the Character panel with nothing selected), as the fields
    /// `menu.setText` takes; empty: the defaults.
    pub(crate) next_text: serde_json::Map<String, serde_json::Value>,
    /// The clip chosen in the timeline viewer (Edit ▸ Clear and Ripple Delete act on it).
    pub(crate) clip_selection: Option<(TimelineId, crate::timeline_view::ClipPick)>,
    /// The Library's New Set / Rename Set dialog while it is open.
    pub(crate) library_set_dialog: Option<crate::library_panel::SetNameDraft>,
    /// Files being taken into the Library (M6.403: Add Items from Files… / Import Folder…), and the set the files
    /// chosen one by one go into.
    pub(crate) library_import: Option<(crate::library_files::LibraryImport, String)>,
    /// M6.491: the Blu-ray's subtitles being taken out after an import.
    pub(crate) bluray_subtitles: Option<crate::bluray_import::SubtitleTaking>,
    /// The previews of the Library's own files, by file (`None`: it could not be drawn).
    pub(crate) library_previews: std::collections::HashMap<String, Option<egui::TextureHandle>>,
    /// 「一定間隔でチャプターポイントを追加」ダイアログ。
    pub(crate) chapter_interval: Option<crate::context_menus::ChapterInterval>,
    /// モニターに映しているタイムラインのフレーム（アセット ID、フレーム番号、テクスチャ）。
    pub(crate) monitor_frame: Option<(u64, i64, egui::TextureHandle)>,
    /// モニターの静止画を裏のスレッドでデコードする（スクラブで画面を止めない。開いた映像は使い回す）。
    pub(crate) monitor_loader: disccraft_engine::FrameLoader,
    /// いまデコードを頼んでいるモニターのフレーム（アセット ID とフレーム番号、大きさ）。
    pub(crate) monitor_wanted: Option<((u64, i64), (u32, u32))>,
    /// モニターに絵を出せない理由（デコードできない映像。黒い画面の上に出す）。
    pub(crate) monitor_note: Option<String>,
    /// ツールバーの「メニューを PhotoCraft で編集」に描く PhotoCraft のアイコン（初めて描くときに読む）。
    pub(crate) photocraft_icon: Option<egui::TextureHandle>,
    /// 読んだ字幕（ファイルのもの、タイムラインのトラックのもの）。
    pub(crate) subtitle_cache:
        BTreeMap<crate::subtitles::CueSource, std::sync::Arc<Vec<crate::subtitles::SubtitleCue>>>,
    /// Subtitles drawn as on the disc, by what they are drawn from (see `subtitle_texture`).
    pub(crate) drawn_subtitles:
        std::collections::HashMap<u64, Option<(egui::TextureHandle, [f32; 4])>>,
    /// The subtitle tracks of a disc's own pictures read for the Monitor and the preview (M6.830).
    pub(crate) picture_subtitles: crate::picture_subtitles::PictureSubtitles,
    /// タイムライン ▸ 字幕を書き出し で選んだトラック（メニューを閉じてから保存する）。
    pub(crate) subtitle_export: Option<(TimelineId, usize)>,
    /// The macOS menu bar (M16.4: craft-menu's native menus, as the other Crafting Apps have), when installed; the
    /// menus are drawn in the window otherwise.
    pub(crate) native_menu: Option<craft_menu::NativeMenu>,
    /// モニターの拡大率。
    pub(crate) monitor_zoom: crate::monitor::MonitorZoom,
    /// メニュービューアの拡大率。
    pub(crate) menu_zoom: crate::monitor::MonitorZoom,
    /// ツールバーで選んでいるツール（選択 / テキスト / ズーム）。
    pub(crate) tool: crate::menu_text::Tool,
    /// The tool's key held down (the tool before it comes back).
    pub(crate) held_tool: Option<crate::menu_text::HeldTool>,
    /// メニュービューアで選んでいるテキスト（ビューアのメニューのテキストの番号）。
    pub(crate) selected_text: Option<usize>,
    /// ドラッグ中のテキスト。
    pub(crate) text_drag: Option<crate::menu_text::TextDrag>,
    /// メニュービューアで選んでいる画像 / シェイプ（番号）。
    pub(crate) selected_graphic: Option<usize>,
    /// ドラッグ中の画像 / シェイプ。
    pub(crate) graphic_drag: Option<crate::menu_graphic::GraphicDrag>,
    /// ダイレクト選択ツールで選んでいる、選んでいるボタンの中の部品（文字 / ビデオサムネール）。
    pub(crate) selected_part: Option<crate::menu_tools::ButtonPart>,
    /// ダイレクト選択ツールでドラッグ中の部品。
    pub(crate) part_drag: Option<crate::menu_tools::PartDrag>,
    /// 回転ツールで回しているテキスト / 画像。
    pub(crate) rotate_drag: Option<crate::menu_tools::RotateDrag>,
    /// 最後に押したパネル（Encore と同じく、Delete キーなどはこのパネルの選択に効く）。
    pub(crate) active_panel: Option<crate::workspace::Panel>,
    /// レイヤーパネルで閉じているボタンセット（メニューとボタンの番号）。初めは開いている（Encore と同じ）。
    pub(crate) collapsed_layers: std::collections::HashSet<(MenuId, usize)>,
    /// レイヤーパネルで、初めの開き方から開け閉めしたページのフォルダー（`(#) ページ n`）。初めは、ビューアに
    /// 出ているページのフォルダーだけが開いている。
    pub(crate) toggled_pages: std::collections::HashSet<MenuId>,
    /// M10.47: PSD のレイヤーの木で、人が開け閉めしたグループ（ファイルのパスと、上からの番号の道）と、開いているか。
    /// 表示するページが変わってもそのまま（M10.48）。
    pub(crate) psd_groups_open: std::collections::HashMap<(String, Vec<usize>), bool>,
    /// ドラッグ中のボタンのルート（ルートを手で決めるとき）。
    pub(crate) route_drag: Option<crate::route_drag::RouteDrag>,
    /// 開いている「ユーザー操作」ダイアログ。
    pub(crate) user_ops_dialog: Option<crate::user_ops::UserOpsDialog>,
    /// 開いている「再生リストの名前」ダイアログ（Encore の 新規 ▸ 再生リスト…）の入力中の名前。
    pub(crate) playlist_name_dialog: Option<String>,
    /// The Transcode Settings dialog, while it is open.
    pub(crate) transcode_settings_dialog: Option<crate::transcode_settings::TranscodeDraft>,
    /// The user's quality presets (name, kbit/s), and the Edit Quality Presets dialog's copy while it is open.
    pub(crate) quality_presets: Vec<crate::workspace::QualityPreset>,
    pub(crate) quality_presets_dialog: Option<Vec<crate::transcode_settings::PresetRow>>,
    /// Timeline ▸ Edit Timeline Color Set…: the timeline whose dialog is open.
    pub(crate) timeline_color_set_dialog: Option<TimelineId>,
    /// Timeline ▸ Import Subtitles ▸ Image Script / FAB Image Script: the script being imported (Map Colors).
    pub(crate) image_script_import: Option<crate::image_script::ImageScriptImport>,
    /// Where the video goes out (Preferences ▸ Audio/Video Output), and whether it stays up in the background.
    pub(crate) video_output: crate::video_out::VideoOutput,
    pub(crate) video_output_in_background: bool,
    /// Window ▸ Tools: the toolbar under the menu bar is shown (M6.339).
    pub(crate) show_tools: bool,
    /// Preferences ▸ General ▸ Playback quality: how large the Monitor plays a title's pictures (M6.341).
    pub(crate) playback_quality: crate::workspace::PlaybackQuality,
    /// The picture the Monitor showed of a title this frame: what goes out.
    pub(crate) video_out_frame: Option<crate::video_out::VideoFrame>,
    /// The Styles panel: the set shown, the style selected, the user's styles.
    pub(crate) styles: crate::styles_panel::StylesState,
    /// The XMP metadata read of assets' files, for the Metadata panel (by asset).
    pub(crate) metadata_cache:
        std::collections::HashMap<u64, std::sync::Arc<disccraft_engine::metadata::Metadata>>,
    /// What the Metadata panel's search field holds.
    pub(crate) metadata_search: String,
    /// M6.396 / M6.397: the Metadata panel's editable properties of the asset shown: the asset, the values read and
    /// the values being edited, by key (`dc:title`).
    pub(crate) metadata_draft: Option<(
        u64,
        std::collections::HashMap<String, String>,
        std::collections::HashMap<String, String>,
    )>,
    /// The Interpret Footage dialog, while it is open.
    pub(crate) interpret_footage_dialog: Option<crate::interpret_footage::InterpretDraft>,
    /// File ▸ Import ▸ Blu-ray…: the disc's playlists to choose from (M6.429).
    pub(crate) bluray_dialog: Option<crate::bluray_import::BlurayDraft>,
    /// 開いている「リンクの指定」ダイアログ（Ctrl+L）。
    pub(crate) link_dialog: Option<crate::link_dialog::LinkDialog>,
    /// The Drop Shadow dialog while it is open.
    pub(crate) shadow_dialog: Option<crate::shadow_dialog::ShadowDialog>,
    /// The rendered motion menu the project preview is playing (M6.334).
    pub(crate) preview_motion: Option<crate::project_preview::MotionPlay>,
    /// The Layer Effects dialog of an image or a shape, while it is open (M6.332).
    pub(crate) effects_dialog: Option<crate::effects_dialog::EffectsDialog>,
    /// The Menu Color Set dialog while it is open.
    pub(crate) color_set_dialog: Option<crate::color_set_dialog::ColorSetDialog>,
    /// プロジェクトパネルの概要に出すメニューのサムネール（メニューの id → メニューのハッシュとテクスチャ）。
    pub(crate) menu_thumbnails: std::collections::HashMap<u64, (u64, Option<egui::TextureHandle>)>,
    /// ビデオのアセットの最初のフレーム（モーションメニューの背景を絵で見せる。アセットの id → RGB と大きさ）。
    /// このコンピューターのフォントのファミリー（フォントの一覧に使う。初めて使うときに読む）。
    pub(crate) font_families: Option<std::sync::Arc<Vec<String>>>,
    /// PhotoCraft で編集中のメニューの PSD（保存されたらメニューに反映する）。
    pub(crate) external_edits: Vec<crate::photocraft::ExternalEdit>,
    /// M6.750: メニューの PSD を書いているスレッド（書けたら開くか、保存したと出す）。
    pub(crate) psd_writes: Vec<crate::photocraft::PsdWrite>,
    /// M6.753: 裏のスレッドで動いている作業（ライブラリのレイヤーセットのレイヤーの PSD を書く）。
    pub(crate) background: Vec<crate::background::BackgroundJob>,
    /// 最後に PSD を調べた時刻（秒。1 秒ごとに調べる）。
    pub(crate) external_check: f64,
    /// リンクの欄の ▶ ▸ コピー で覚えたリンク。
    pub(crate) link_clipboard: Option<disccraft_project::Link>,
    /// プロジェクトパネルに出す項目の種類（Encore の左下の絞り込み）。
    pub(crate) project_filter: crate::project_panel::ProjectFilter,
    /// プロジェクトの表で隠している列（`ProjectColumn::ALL` の番号）。
    pub(crate) hidden_project_columns: Vec<usize>,
    /// 表の列の幅（見出しの右端をドラッグして決めたもの。設定に保存する）。
    pub(crate) column_widths: crate::theme::ColumnWidths,
    /// 列の幅が変わって、まだ設定に保存していない。
    pub(crate) column_widths_dirty: bool,
    /// プロジェクトの表で畳んでいるフォルダー。
    pub(crate) collapsed_folders: Vec<u64>,
    /// 名前を入力中のフォルダーと、その入力。
    pub(crate) renaming_folder: Option<(u64, String)>,
    /// 新規 ▸ で作る項目を入れるフォルダー（フォルダーの行の右クリックから作っているあいだだけ）。
    pub(crate) new_item_folder: Option<u64>,
    /// フローチャートのノードにサムネールを出す（Encore の「すべてのサムネールを表示」）。
    pub(crate) flow_thumbnails: bool,
    /// フローチャートでボタンを隠しているメニュー（ノードの右クリックの「ボタンを表示」を外したもの）。
    pub(crate) flow_hidden_buttons: Vec<MenuId>,
    /// フローチャートの拡大率（Encore のフローチャートとトレイの間のスライダー。1 で Encore のいつもの大きさ）。
    pub(crate) flow_zoom: f32,
    /// フローチャートのノードに出すチャプターの絵（タイムライン、チャプター、その時刻、クリップの並びごと。M6.432、
    /// 見えなくなったものは捨てる M6.436）。
    pub(crate) flow_frames:
        std::collections::BTreeMap<(u64, u32, i64, u64), Option<egui::TextureHandle>>,
    /// フローチャートで親ごとに揃えるリンク（Encore: 最後にクリックしたボタンの行か子の箱のリンク。選択を外しても残り、
    /// 開き直すと既定の並び。M6.440）。
    pub(crate) flow_focus:
        std::collections::BTreeMap<crate::flowchart::NodeId, crate::flowchart::Port>,
    /// リンクを揃え直したクリックの的（次の描画で画面の同じ位置に留まるようスクロールする）。
    pub(crate) flow_anchor: Option<crate::flowchart::FlowAnchor>,
    /// フローチャートでクリックした場所（項目そのものか、その繰り返しか。Encore はそこだけ青く光らせ、ほかは灰色）。
    pub(crate) flow_clicked: Option<crate::flowchart::AnchorItem>,
    /// フローチャートの箱の絵になるチャプターのポスター（タイムラインはチャプター 1、チャプター再生リストは最初の項目。
    /// M6.439、鍵は `flow_frames` と同じ）。
    pub(crate) flow_node_frames:
        std::collections::BTreeMap<(u64, u32, i64, u64), Option<egui::TextureHandle>>,
    /// メニュービューアでピクセルをテレビ画面の縦横比に補正する（Encore の「テレビ画面に合わせてメニュー
    /// ピクセルを校正」。外すと 720x480 をそのままの比率で出す）。
    pub(crate) correct_pixel_aspect: bool,
    /// 表ごとの並べ替え（表の id → 列と向き）。
    pub(crate) table_sorts: std::collections::HashMap<&'static str, crate::theme::TableSort>,
    /// The first frame of each motion menu's video (asset, for a 16:9 menu: M6.406).
    pub(crate) first_frames:
        std::collections::HashMap<(u64, bool), Option<(std::sync::Arc<Vec<u8>>, usize, usize)>>,
    /// Frames of videos at a time (asset, ticks, for a video thumbnail: whether the first bright frame from there),
    /// for a pop-up menu's background and the video thumbnails in the editor.
    pub(crate) timed_frames: std::collections::HashMap<
        (u64, i64, Option<bool>),
        Option<(std::sync::Arc<Vec<u8>>, usize, usize)>,
    >,
    /// モニターに出す字幕トラック（タイムラインごと）。Encore の字幕トラックの見出しの切り替えと同じく 0 本か 1 本で、
    /// 表示の状態なので保存も取り消しもしない。ないときは 1 本目。
    pub(crate) shown_subtitles: std::collections::HashMap<TimelineId, Option<usize>>,
    /// モニターで聞くオーディオトラック（タイムライン → 選んだときのトラック数と、選んだトラック）。
    pub(crate) heard_audio: std::collections::HashMap<TimelineId, (usize, usize)>,
    /// Which audio tracks are DTS, by their files and their sound stream (M6.1040).
    pub(crate) dts_tracks:
        std::cell::RefCell<std::collections::HashMap<(Vec<std::path::PathBuf>, u32), bool>>,
    /// モニターで入力中の字幕（字幕を追加したあとと、モニターの字幕をダブルクリックしたとき）。
    pub(crate) subtitle_edit: Option<crate::subtitle_edit::SubtitleEdit>,
    /// タイムラインの再生（タイムライン ▸ 再生、Space）。
    pub(crate) playback: Option<crate::playback::Playback>,
    /// How fast the Monitor plays a timeline (M6.427): 1 real time, 2 twice as fast. From the speed menu under
    /// the Monitor and J / K / L.
    pub(crate) playback_speed: f64,
    /// タイムラインのビデオクリップの位置（タイムライン、クリップとトリムのキー、クリップ）。
    pub(crate) clip_cache: Option<(TimelineId, Vec<u64>, Vec<crate::playback::ClipSpan>)>,
    /// Why an asset's video is converted for the project's Blu-ray (M6.376), by asset and Blu-ray format: read from
    /// the file once.
    pub(crate) bd_mismatch_cache: std::collections::HashMap<
        (u64, disccraft_project::BdVideo),
        Option<disccraft_build::BdMismatch>,
    >,
    /// ビルド結果のプレビューで再生しているタイトル。
    pub(crate) preview_playback: Option<crate::preview_playback::PreviewPlayback>,
    /// プロジェクトプレビューの窓（開いているときだけ）。
    pub(crate) project_preview: Option<crate::project_preview::ProjectPreview>,
    /// プレビューのタイトルの再生を一時停止している。
    pub(crate) preview_paused: bool,
    /// A Random or Shuffle chapter playlist's play order in the preview (its title, and the entries still to
    /// play, the one playing first), kept while it plays.
    pub(crate) preview_order: Option<(u8, Vec<u16>)>,
    /// 次にプレビューのタイトルを再生し始める位置（秒。一時停止からの再生、オーディオ / 字幕の切り替え）。
    pub(crate) preview_resume: Option<f64>,
    /// The slides' pictures shown in the preview, by asset (larger than the project's thumbnails).
    pub(crate) preview_slides: std::collections::HashMap<u64, Option<egui::TextureHandle>>,
    pub(crate) menu_texture: Option<MenuTexture>,
    /// M6.694: the menu's picture was asked for while a document of it was still being read: it is drawn again (the
    /// picture before stays until then).
    pub(crate) menu_texture_reading: bool,
    /// プロジェクトプレビューで再生中のタイトルに重ねる Blu-ray のポップアップメニューの絵（透明度つき。M6.624: 裏の
    /// スレッドで、タイトルが再生し始めたときから用意する）。
    pub(crate) popup_pages: crate::popup_prepare::PopupPages,
    /// メニュービューアで選んでいるボタン（選んだ順。最後が主で、プロパティはそのシートを出す）。
    pub(crate) selected_buttons: Vec<usize>,
    /// M6.593: what is being typed in a name or button text field, until it is committed ([`PendingText`]).
    pub(crate) pending_text: Option<PendingText>,
    /// 編集 ▸ コピー / 切り取りしたボタン。
    pub(crate) button_clipboard: crate::button_edit::Clip,
    /// The graphic layer last copied or cut (Edit ▸ Paste as Subpicture makes it a button's subpicture).
    pub(crate) graphic_clipboard: Option<disccraft_project::MenuGraphic>,
    /// このフレームで Ctrl+V されたときのシステムのクリップボードの文字列。
    pub(crate) pasted_text: Option<String>,
    /// オブジェクト ▸ 整列 ▸ セーフエリアに相対的に整列。
    pub(crate) align_to_safe_area: bool,
    /// オブジェクト ▸ 均等配置 ▸ セーフエリアに相対的に均等配置。
    pub(crate) distribute_to_safe_area: bool,
    /// キャンバスの何もないところからのドラッグ（範囲で選ぶ）。
    pub(crate) marquee: Option<crate::menu_editor::Marquee>,
    pub(crate) button_label: String,
    pub(crate) button_label_menu: Option<MenuId>,
    pub(crate) button_label_button: Option<usize>,
    pub(crate) bg_color: [f32; 3],
    pub(crate) color_menu: Option<MenuId>,
    pub(crate) rename_key: Option<(&'static str, u64)>,
    pub(crate) rename_value: String,
    pub(crate) slide_asset: Option<AssetId>,
    /// スライドショービューアで選んだスライド（スライドショーの id, 番号）。プロパティはスライドのシートになる。
    pub(crate) slide_focus: Option<(u64, usize)>,
    /// 再生リストのシートで選んだ項目（再生リストの id, 番号）。
    pub(crate) playlist_item_pick: Option<(u64, usize)>,
    pub(crate) canvas_drag: Option<CanvasDrag>,
    /// ドラッグ中のボタンの今の矩形（番号と矩形）。
    pub(crate) drag_rects: Vec<(usize, Rect)>,
    /// メニュービューアにセーフエリアを重ねるか（Encore のバーのボタン。M6.489 から初めは出さない）。
    pub(crate) show_safe_areas: bool,
    /// モニターにセーフエリアを重ねるか（Encore のモニターのボタン。初めは出さない）。
    pub(crate) show_monitor_safe_areas: bool,
    pub(crate) show_routing: bool,
    /// 表示 ▸ ガイドを表示 / ガイドにスナップ / ガイドをロック（ガイドを表示は M6.489 から初めはオフ。新規ガイドを
    /// 打つとオンになる）。
    pub(crate) show_guides: bool,
    pub(crate) snap_to_guides: bool,
    pub(crate) lock_guides: bool,
    /// 「新規ガイド」ダイアログ。
    pub(crate) guide_dialog: Option<crate::guides::GuideDialog>,
    /// ドラッグ中のガイド。
    pub(crate) guide_drag: Option<crate::guides::GuideDrag>,
    /// タイムラインのチャプターポイントの横に名前を出すか（表示 ▸ チャプター名を表示）。
    pub(crate) show_chapter_names: bool,
    /// タイムライン ▸ オーディオトラックを追加… / 字幕トラックを追加… のダイアログ。
    pub(crate) track_dialog: Option<crate::track_dialog::TrackDialog>,
    /// ヘルプ ▸ DiscCraft について… のダイアログを開いているか。
    pub(crate) about_open: bool,
    /// ヘルプ ▸ システム互換性レポート… が開いている。
    pub(crate) system_report_open: bool,
    /// Help ▸ Check for Updates… and the check at start (M9.65, [`crate::updates`]).
    pub(crate) updates: crate::updates::Updates,
    /// The control channel of `disccraft --control` (M9.74, M9.82: craft-automation's, [`crate::control`]): `None`
    /// unless it was asked for.
    pub(crate) control: Option<crate::control::Control>,
    /// The autosave and the copies an earlier run left (M9.71, [`crate::recovery`]).
    pub(crate) recovery: crate::recovery::Recovery,
    /// M9.72: the requests of later launches (a project double-clicked while DiscCraft runs); `None` until the desktop
    /// app starts answering them ([`Self::serve_later_launches`]), and in tests.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) instance: Option<crate::instance::Instance>,
    /// ログに書いた最後のステータス（同じ文を何度も書かない）。
    pub(crate) logged_status: String,
    /// タイムラインビューアで選んだチャプターポイント。プロパティパネルはこのときチャプターのシートを出す。
    pub(crate) chapter_focus: Option<(TimelineId, usize)>,
    /// タイムラインビューアで選んだ字幕（タイムライン、字幕トラック、字幕の番号）。プロパティはそのシートになる。
    pub(crate) cue_focus: Option<(TimelineId, usize, usize)>,
    /// チャプターのシートの入力欄が表しているチャプター（タイムラインの id, 番号）。
    pub(crate) chapter_key: Option<(u64, usize)>,
    /// チャプターのシートの名前の入力欄。
    pub(crate) chapter_name_value: String,
    /// チャプターのシートのインの入力欄。
    pub(crate) chapter_in_value: String,
    /// チャプターのシートのポスターフレームの入力欄。
    pub(crate) chapter_poster_value: String,
    /// メニュービューアで全部のボタンに重ねるサブピクチャの状態（Encore の 標準 / 選択時 / アクティベート時。
    /// M6.489: 初めはどれでもない。1 つずつで、押しているものをもう一度押すと消える）。
    pub(crate) highlight_preview: Option<HighlightPreview>,
    pub(crate) preview: PreviewState,
    pub(crate) build_output: OutputKind,
    pub(crate) build_path: String,
    pub(crate) build_job: BuildJob,
    /// 「今すぐトランスコード」の裏の仕事（ビルドと同じキャッシュに変換だけを作る）。
    pub(crate) transcode_job: BuildJob,
    pub(crate) last_build: Option<BuildReport>,
    /// The user manual's screenshot script being played (M15.1, `DISCCRAFT_CAPTURE`).
    pub(crate) doc_capture: Option<crate::doc_capture::DocCapture>,
    pub(crate) last_output_kind: Option<OutputKind>,
    pub(crate) simulate: Option<SimulateSummary>,
    /// The structural check of the built disc (M6.716), from the preview or Simulate.
    pub(crate) disc_check: Option<crate::disc_check::DiscCheck>,
    pub(crate) usage: Option<Usage>,
    pub(crate) problems: Vec<ProblemView>,
    /// A media file is still being opened on its own thread (a long file takes seconds): the estimate, the check
    /// and the transcode status wait for it instead of holding up the window.
    pub(crate) media_pending: bool,
    /// The assets whose files are being read, and what the status bar said before that (M6.1062).
    pub(crate) media_waiting: std::collections::BTreeSet<u64>,
    pub(crate) status_before_media: String,
    /// What the last refresh after an edit could not work out, and why (said already).
    pub(crate) refresh_error: Option<String>,
    pub(crate) usage_dirty: bool,
    pub(crate) check_dirty: bool,
    /// The estimate, check and transcode status being worked out after an edit, off this thread (M6.671).
    pub(crate) refresh_job: Option<crate::refresh::Job>,
    /// Waits for [`Self::refresh_job`] in the pass that starts it (the headless test window: what it draws then is
    /// what a pass drew when the work was done on this thread).
    pub(crate) wait_refresh: bool,
    /// A refresh job starts once this is no longer set: nothing (a test holds it, to see that the window goes on).
    pub(crate) refresh_hold: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// M6.694: the window's pass waits for the layered documents (PSDs) it draws, and a command reads its file when
    /// asked, as before (the headless test window); otherwise a document not read yet is read on a thread of its
    /// own and drawn when it is ([`disccraft_photo::NoWait`], [`Self::after_reading`]).
    pub(crate) wait_reads: bool,
    /// M6.694: what waits for its documents to be read on threads of their own ([`Self::after_reading`]).
    pub(crate) pending_reads: Vec<crate::document_reads::PendingRead>,
    /// アセットごとのトランスコードステータス（`asset.transcodeStatus`）。
    pub(crate) transcode: BTreeMap<u64, crate::project_panel::TranscodeState>,
    /// The assets the running build or Transcode Now has to transcode, as they were when it started: the Progress
    /// panel lists those not transcoded yet (Encore's list of the transcodes, M6.340).
    pub(crate) transcode_queue: Vec<u64>,
    /// When the Progress panel last had the transcode status looked at again while a job ran.
    pub(crate) transcode_queue_checked: Option<std::time::Instant>,
    /// Whether each video asset would fit a DVD and a Blu-ray as it is (`asset.transcodeStatus`'s "fitsDvd" and
    /// "fitsBluray"), whether or not a preset of its own transcodes it all the same.
    pub(crate) transcode_fits: BTreeMap<u64, (bool, bool)>,
    /// Why a video that is otherwise a DVD's is converted for one (`asset.transcodeStatus`'s "dvdReason", M6.1033).
    pub(crate) dvd_reasons: BTreeMap<u64, Value>,
    /// トランスコードステータスを問い合わせたときのビルドの出力先。変わったら問い合わせ直す。
    pub(crate) transcode_for: Option<(String, OutputKind)>,
    pub(crate) transcode_dirty: bool,
    /// The Build panel's disc output and the writing of discs (M9.35).
    pub(crate) disc: crate::disc_writer::DiscWriter,
    /// The Build panel's Source (M6.504, M6.754).
    pub(crate) build_source: crate::build_source::BuildSource,
    /// The Build Progress dialog's timing and the taskbar button (M6.505).
    pub(crate) progress_watch: crate::build_progress::ProgressWatch,
    /// File ▸ Create Disc Label…'s dialog while it is open (M6.506).
    pub(crate) disc_label: Option<crate::disc_label::DiscLabelDialog>,
}

/// What an asset's length and pictures come from: its file, and how that is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AssetLook {
    path: String,
    composition: Option<String>,
    pixel_aspect: Option<(u32, u32)>,
    ignore_alpha: bool,
}

impl AssetLook {
    fn of(asset: &disccraft_project::Asset) -> Self {
        Self {
            path: asset.path.clone(),
            composition: asset.composition.clone(),
            pixel_aspect: asset.pixel_aspect,
            ignore_alpha: asset.ignore_alpha,
        }
    }
}

impl DiscCraftApp {
    /// Creates a new application state.
    pub fn new(ctx: &Context) -> Self {
        // The settings file (M9.62): a `workspace.json` of the versions before is written to `config.toml` once.
        crate::workspace::open_settings();
        // Preferences that are not the window's own: the audio output device, and how many transcodes run at
        // a time.
        crate::audio_out::choose_device(crate::workspace::load_audio_device());
        disccraft_build::set_parallel_transcodes(
            usize::try_from(crate::workspace::load_parallel_transcodes()).unwrap_or(0),
        );
        disccraft_platform::bound_transcodes_by_memory();
        disccraft_platform::use_for_transcodes(crate::workspace::load_hardware_encoder());
        disccraft_platform::set_hardware_speed(crate::workspace::load_hardware_speed());
        disccraft_platform::use_gpu_conversion(crate::workspace::load_gpu_conversion());
        ctx.request_repaint();

        crate::help::log(&format!(
            "DiscCraft {} started on {} ({})",
            crate::help::version_text(),
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
        let (workspace, dock, user_workspaces) = load_workspace();
        let language = load_language();
        crate::i18n::set_current(language);

        Self {
            session: Session::new(),
            selection: Selection::None,
            project_clipboard: Selection::None,
            status: tl!("DiscCraft started").to_string(),
            language,
            themes: crate::theme_choice::Themes::open(ctx, crate::workspace::load_theme_choice()),
            workspace,
            dock,
            dock_dirty: false,
            maximized_panel: None,
            panel_bodies: Vec::new(),
            dock_specs: craft_ui::contract::Tracked::default(),
            tab_menu: None,
            queued_actions: Vec::new(),
            modal_open: false,
            fired_menu: Vec::new(),
            menu_commands: crate::menu_model::Commands::default(),
            menu_bar_model: craft_ui::contract::Tracked::new(craft_menu::MenuBar::new(Vec::new())),
            user_workspaces,
            new_workspace: None,
            preload_waveforms: false,
            focus_rename: false,
            view_request: None,
            last_menu: None,
            last_timeline: None,
            last_slideshow: None,
            last_chapter_playlist: None,
            opened: Vec::new(),
            chapter_playlist_pick: None,
            chapter_playlist_picks: Vec::new(),
            chapter_entry_pick: None,
            durations: BTreeMap::new(),
            timeline_lengths: BTreeMap::new(),
            thumbnails: BTreeMap::new(),
            last_frames: BTreeMap::new(),
            waveforms: crate::waveforms::Waveforms::default(),
            asset_files: BTreeMap::new(),
            asset_files_at: None,
            file_watch: crate::file_watch::FileWatch::default(),
            clip_thumbs: crate::clip_thumbs::ClipThumbs::default(),
            welcome: Welcome::opened(),
            dialogs: {
                let ctx = ctx.clone();
                craft_dialogs::Dialogs::new(craft_dialogs::Wake::new(move || ctx.request_repaint()))
            },
            recent: load_recent(),
            check_window: crate::check_window::CheckWindow::default(),
            pending_action: None,
            stop_prompt: None,
            after_stop: None,
            build_prompt: false,
            room_prompt: None,
            build_failure: None,
            project_failure: None,
            film_marker_dialog: None,
            film_export: None,
            allow_close: false,
            prefs: crate::prefs::PrefsWindow::default(),
            timeline_prefs: crate::workspace::load_timeline_prefs(),
            preview_prefs: crate::workspace::load_preview_prefs(),
            library: crate::library_panel::LibraryState::default(),
            user_library: crate::user_library::UserLibrary::load(),
            clip_selection: None,
            next_text: serde_json::Map::new(),
            library_set_dialog: None,
            library_import: None,
            bluray_subtitles: None,
            library_previews: std::collections::HashMap::new(),
            chapter_interval: None,
            monitor_frame: None,
            monitor_loader: disccraft_engine::FrameLoader::new(),
            monitor_wanted: None,
            monitor_note: None,
            photocraft_icon: None,
            playback: None,
            playback_speed: 1.0,
            clip_cache: None,
            bd_mismatch_cache: std::collections::HashMap::new(),
            preview_playback: None,
            project_preview: None,
            preview_paused: false,
            preview_order: None,
            preview_resume: None,
            preview_slides: std::collections::HashMap::new(),
            monitor_zoom: crate::monitor::MonitorZoom::Fit,
            menu_zoom: crate::monitor::MonitorZoom::Fit,
            tool: crate::menu_text::Tool::Selection,
            held_tool: None,
            selected_text: None,
            text_drag: None,
            selected_graphic: None,
            graphic_drag: None,
            selected_part: None,
            part_drag: None,
            rotate_drag: None,
            active_panel: None,
            collapsed_layers: std::collections::HashSet::new(),
            toggled_pages: std::collections::HashSet::new(),
            psd_groups_open: std::collections::HashMap::new(),
            route_drag: None,
            user_ops_dialog: None,
            playlist_name_dialog: None,
            transcode_settings_dialog: None,
            quality_presets: crate::workspace::load_quality_presets(),
            quality_presets_dialog: None,
            timeline_color_set_dialog: None,
            image_script_import: None,
            interpret_footage_dialog: None,
            bluray_dialog: None,
            video_output: crate::video_out::VideoOutput::from_setting(
                crate::workspace::load_video_output().0,
            ),
            video_output_in_background: crate::workspace::load_video_output().1,
            show_tools: !crate::workspace::load_hide_tools(),
            playback_quality: crate::workspace::load_playback_quality(),
            video_out_frame: None,
            styles: crate::styles_panel::StylesState {
                user: crate::styles_panel::UserStyles::load(),
                ..Default::default()
            },
            metadata_cache: std::collections::HashMap::new(),
            metadata_search: String::new(),
            metadata_draft: None,
            link_dialog: None,
            shadow_dialog: None,
            preview_motion: None,
            effects_dialog: None,
            color_set_dialog: None,
            menu_thumbnails: std::collections::HashMap::new(),
            first_frames: std::collections::HashMap::new(),
            timed_frames: std::collections::HashMap::new(),
            shown_subtitles: std::collections::HashMap::new(),
            heard_audio: std::collections::HashMap::new(),
            dts_tracks: std::cell::RefCell::default(),
            subtitle_edit: None,
            font_families: None,
            external_edits: Vec::new(),
            psd_writes: Vec::new(),
            background: Vec::new(),
            external_check: 0.0,
            link_clipboard: None,
            table_sorts: std::collections::HashMap::new(),
            project_filter: crate::project_panel::ProjectFilter::default(),
            flow_thumbnails: true,
            collapsed_folders: Vec::new(),
            renaming_folder: None,
            new_item_folder: None,
            flow_hidden_buttons: Vec::new(),
            flow_zoom: 1.0,
            flow_frames: std::collections::BTreeMap::new(),
            flow_node_frames: std::collections::BTreeMap::new(),
            flow_focus: std::collections::BTreeMap::new(),
            flow_anchor: None,
            flow_clicked: None,
            correct_pixel_aspect: true,
            column_widths: crate::workspace::load_settings().column_widths,
            column_widths_dirty: false,
            hidden_project_columns: crate::project_panel::ProjectColumn::ALL
                .iter()
                .enumerate()
                .filter(|(_, column)| !column.shown_by_default())
                .map(|(index, _)| index)
                .collect(),
            subtitle_cache: BTreeMap::new(),
            drawn_subtitles: std::collections::HashMap::new(),
            picture_subtitles: crate::picture_subtitles::PictureSubtitles::default(),
            subtitle_export: None,
            native_menu: None,
            menu_texture: None,
            popup_pages: crate::popup_prepare::PopupPages::default(),
            selected_buttons: Vec::new(),
            pending_text: None,
            button_clipboard: crate::button_edit::Clip::default(),
            graphic_clipboard: None,
            menu_texture_reading: false,
            pasted_text: None,
            align_to_safe_area: false,
            distribute_to_safe_area: false,
            marquee: None,
            button_label: String::new(),
            button_label_menu: None,
            button_label_button: None,
            bg_color: [0.0, 0.0, 0.0],
            color_menu: None,
            rename_key: None,
            rename_value: String::new(),
            slide_asset: None,
            slide_focus: None,
            playlist_item_pick: None,
            canvas_drag: None,
            drag_rects: Vec::new(),
            show_safe_areas: false,
            show_monitor_safe_areas: false,
            show_routing: false,
            show_guides: false,
            snap_to_guides: true,
            lock_guides: false,
            guide_dialog: None,
            guide_drag: None,
            show_chapter_names: false,
            track_dialog: None,
            about_open: false,
            system_report_open: false,
            control: None,
            // Not while the manual's screenshots are taken: their pictures must not depend on GitHub.
            #[cfg(not(target_arch = "wasm32"))]
            instance: None,
            updates: crate::updates::Updates::new(
                crate::workspace::load_check_updates_at_start()
                    && std::env::var_os("DISCCRAFT_CAPTURE").is_none(),
            ),
            // Not asked while the manual's screenshots are taken: their pictures must not depend on an earlier run.
            recovery: crate::recovery::Recovery::new(
                crate::recovery::interval(crate::workspace::load_autosave_minutes()),
                std::env::var_os("DISCCRAFT_CAPTURE").is_none(),
            ),
            logged_status: String::new(),
            chapter_focus: None,
            cue_focus: None,
            chapter_key: None,
            chapter_name_value: String::new(),
            chapter_in_value: String::new(),
            chapter_poster_value: String::new(),
            highlight_preview: None,
            preview: PreviewState::default(),
            build_output: OutputKind::Folder,
            build_path: String::new(),
            build_job: BuildJob::default(),
            transcode_job: BuildJob::default(),
            last_build: None,
            doc_capture: crate::doc_capture::from_env(),
            last_output_kind: None,
            simulate: None,
            disc_check: None,
            usage: None,
            problems: Vec::new(),
            media_pending: false,
            media_waiting: std::collections::BTreeSet::new(),
            status_before_media: String::new(),
            refresh_error: None,
            usage_dirty: true,
            transcode: BTreeMap::new(),
            transcode_queue: Vec::new(),
            transcode_queue_checked: None,
            transcode_fits: BTreeMap::new(),
            dvd_reasons: BTreeMap::new(),
            transcode_for: None,
            transcode_dirty: true,
            disc: crate::disc_writer::DiscWriter::default(),
            build_source: crate::build_source::BuildSource::default(),
            progress_watch: crate::build_progress::ProgressWatch::default(),
            disc_label: None,
            check_dirty: true,
            refresh_job: None,
            // Unit tests drive the window pass by pass and look at what it shows: they wait (M6.671).
            wait_refresh: cfg!(test),
            refresh_hold: None,
            // The same for the documents a pass draws and the commands read (M6.694).
            wait_reads: cfg!(test),
            pending_reads: Vec::new(),
        }
    }

    /// Opens a project file.
    pub fn open_path(&mut self, path: &Path) -> Result<(), String> {
        let session = Session::open(path)?;
        self.session = session;
        self.reset_state();
        self.preload_viewers();
        self.welcome = Welcome::default();
        // M6.885: the files that are gone are told, and what brings them back.
        let mut missing = self
            .session
            .project
            .assets
            .values()
            .filter(|asset| asset.offline);
        self.status = match missing.next() {
            None => tlf!("Opened: {path}", path = path.display()),
            Some(first) => tlf!(
                "Opened: {path}. Files not found: {count} ({name} first). Choose Replace Asset… for one, and the others that moved with it are found too.",
                path = path.display(),
                count = 1 + missing.count(),
                name = first.name
            ),
        };
        self.remember(path);
        Ok(())
    }

    /// Before each frame, from eframe's `raw_input_hook` (M9.54): the UI runtime's input for the frame, in the
    /// interface's language and appearance.
    pub fn framework_input(&mut self, ctx: &egui::Context) {
        // M9.81: the theme the suite's selection and Preferences agree on, its colours set before the frame draws.
        if self.themes.sync()
            && let Err(error) = crate::workspace::save_theme_choice(self.themes.choice())
        {
            crate::help::log(&format!("the theme could not be saved: {error}"));
        }
        self.themes.apply(ctx);
        let fired = crate::framework::before_input(ctx, self.language);
        self.fired_menu.extend(fired);
    }

    /// Draws the whole UI.
    pub fn ui(&mut self, ui: &mut Ui) {
        frame_rate_log();
        // M6.694: the pass does not wait for a layered document (a PSD) to be read: PhotoCraft's reader takes seconds
        // on a busy machine (photocraft#19880). What is not read yet is read on a thread of its own, and the window
        // looks again until it is (the commands the pass runs read what they need, `run_command_for`).
        let _no_wait = disccraft_photo::NoWait::begin(!self.wait_reads);
        let _again = crate::document_reads::AgainWhileReading(ui.ctx().clone());
        self.poll_reads();
        // Strings are looked up per thread; set the language before anything is drawn. The words the project makes up
        // (default names, a menu's PSD and PhotoCraft layers) follow it too (M6.433), whatever project is open.
        crate::i18n::set_current(self.language);
        crate::view_memory::follow(self.session.document());
        self.session
            .set_words(disccraft_project::Words::from_code(self.language.code()));
        // M9.66: the font stack orders its faces for the interface language.
        crate::fonts::follow_language(ui.ctx(), self.language);
        // M9.54: the keys stay DiscCraft's while no field has the focus, and an Escape no framework component took
        // reaches its dialogs, drags and fields as before.
        crate::framework::host_window(ui);
        crate::framework::give_back_escape(ui.ctx());
        // M9.64: the file dialogs' answers go on to what they were asked for.
        self.pump_dialogs(ui.ctx());
        // M9.72: a project a later launch handed over opens here, the window in front.
        #[cfg(not(target_arch = "wasm32"))]
        self.answer_later_launches(ui.ctx());
        // M9.74: the control channel's requests run on this pass, against the project the window shows.
        self.serve_control(ui);
        // M6.593: text typed for something no longer selected is committed to it.
        self.commit_pending_text();
        // M15.1: the user manual's screenshot script, when one runs.
        self.play_capture(ui);

        // M6.697: what the window does on this pass for what the user did (a click, a key, a drop, a drag let go) is
        // one Edit ▸ Undo, however many commands it runs (a menu imported with the Title button and First Play set to
        // it). The control channel's requests and the screenshot script above stay a step each.
        self.session.begin_undo_group();
        if let Some(result) = self.build_job.poll() {
            self.handle_build_result(result);
        }
        self.poll_writing(ui.ctx());
        // M6.505: while the Build Progress dialog is up, no key reaches the window under it.
        self.hold_keys(ui.ctx());

        if self.build_job.is_running() {
            ui.ctx().request_repaint();
        }
        self.poll_transcode_now(ui.ctx());
        // M6.688: a close, open or new project that waited for the job it stopped.
        self.resume_after_stop(ui.ctx());
        self.poll_bluray_subtitles(ui.ctx());
        self.poll_disc_check(ui.ctx());
        // M6.621: every pass, as the other jobs (it was only while the Library's tab was drawn: with another tab of its
        // dock in front, the files copied were not taken in until the tab came back).
        self.poll_library_import(ui.ctx());

        self.validate_selection();
        self.follow_asset_files();
        self.watch_files(ui.ctx());

        let target = (self.build_path.trim().to_owned(), self.build_output);
        let transcode_due = self.transcode_dirty || self.transcode_for.as_ref() != Some(&target);
        if (self.usage_dirty || self.check_dirty || transcode_due || self.media_pending)
            && !self.wait_for_media(ui.ctx())
        {
            // M6.671: on a snapshot of the project, off this thread.
            self.start_refresh(ui.ctx(), transcode_due);
        }
        self.finish_refresh(false);

        // The window's ground under the menu bar, in the look on screen (M6.480).
        ui.painter()
            .rect_filled(ui.max_rect(), 0.0, crate::theme::APP_BG);
        self.menu_bar(ui);
        self.tool_keys(ui.ctx());
        self.start_preloading_waveforms(ui.ctx());
        self.poll_playback(ui.ctx());
        self.poll_preview_playback(ui.ctx());
        // The timeline's pictures wait while something plays (they made the monitor stutter).
        let playing =
            self.is_playing() || self.preview_playback.is_some() || self.project_preview.is_some();
        self.clip_thumbs.set_paused(playing);
        self.poll_psd_writes(ui.ctx());
        self.poll_background(ui.ctx());
        self.poll_picture_subtitles(ui.ctx());
        self.poll_external_edits(ui.ctx());
        self.draw_groups(ui);
        // Files dropped on the window while a build runs are not imported (the window waits for the build).
        if !self.job_running() {
            self.accept_dropped_files(ui.ctx());
        }
        // パネルが矢印キーを使わなかったときだけ（メニュービューアのボタンを動かすのが先）。
        self.step_frames_by_keys(ui.ctx());
        self.check_window(ui);
        self.prefs_window(ui);
        self.chapter_interval_dialog(ui);
        self.disc_label_window(ui);
        self.new_workspace_dialog(ui);
        self.project_preview_window(ui.ctx());
        self.track_dialog_window(ui);
        self.guide_dialog_window(ui);
        self.user_ops_window(ui);
        self.playlist_name_window(ui);
        self.transcode_settings_window(ui);
        self.quality_presets_window(ui);
        self.library_set_window(ui);
        self.timeline_color_set_window(ui);
        self.image_script_window(ui);
        self.video_output_window(ui.ctx());
        // The next frame's picture is whatever the Monitor shows then.
        self.video_out_frame = None;
        self.interpret_footage_window(ui);
        self.bluray_import_window(ui);
        self.link_window(ui);
        self.shadow_window(ui);
        self.effects_window(ui);
        self.color_set_window(ui);
        self.about_window(ui);
        self.system_report_window(ui);
        self.updates_ui(ui);
        self.recovery_ui(ui);
        self.show_welcome(ui);
        self.show_confirm(ui);
        self.show_stop_prompt(ui);
        self.show_build_prompt(ui);
        self.show_room_prompt(ui);
        self.show_build_failure(ui);
        self.show_project_failure(ui);
        self.show_writer_prompt(ui);
        self.show_build_progress(ui);
        self.show_film_marker_dialog(ui);
        self.poll_film_export(ui.ctx());
        // M9.55: the panels in their own OS windows take no input while a modal dialog is open here (egui's or, M9.90,
        // a Craft dialog).
        self.modal_open = ui.ctx().memory(|memory| memory.top_modal_layer().is_some())
            || craft_ui::runtime::overlay::any_open(
                ui.ctx(),
                craft_ui::runtime::overlay::OpenFilter::Modal,
            );
        // M6.518: the pick whip's tether goes over every panel and window, so it is drawn last.
        let _ = crate::pickwhip::draw_tether(ui.ctx());
        // M9.82: the control channel's input this pass carried has run; its replies, and the screenshots', go out.
        self.finish_control(ui.ctx());
        self.session.end_undo_group();
        // What the status bar said, for the session log (Help ▸ Reveal Log Files…).
        if self.status != self.logged_status {
            crate::help::log(&format!("status: {}", self.status));
            self.logged_status.clone_from(&self.status);
        }
    }

    /// ようこそ画面と新規プロジェクトダイアログを描き、選ばれたことを実行する。
    fn show_welcome(&mut self, ui: &mut Ui) {
        let Some(choice) = self.welcome.show(ui, &self.recent) else {
            return;
        };

        use crate::confirm::PendingAction;
        match choice {
            WelcomeChoice::NewProject(form) => {
                self.confirm_or_run(ui.ctx(), PendingAction::NewProject(form));
            }
            WelcomeChoice::ProjectSettings(form) => self.apply_project_settings(&form),
            WelcomeChoice::Open => self.confirm_or_run(ui.ctx(), PendingAction::OpenProject),
            WelcomeChoice::OpenRecent(path) => {
                self.confirm_or_run(ui.ctx(), PendingAction::OpenRecent(path));
            }
            WelcomeChoice::Exit => self.confirm_or_run(ui.ctx(), PendingAction::Exit),
            WelcomeChoice::Forget(path) => match crate::workspace::forget_recent(&path) {
                Ok(recent) => self.recent = recent,
                Err(_) => self.recent.retain(|existing| existing != &path),
            },
        }
    }

    /// 新規プロジェクトダイアログの結果でプロジェクトを作り直す。
    pub(crate) fn apply_new_project(&mut self, form: &crate::new_project::NewProjectForm) {
        self.new_project();
        self.set_disc_kind(form.kind);
        self.set_disc_standard(form.standard);
        // A Blu-ray starts in the format picked in the dialog (HD unless SD was chosen, M6.357).
        if form.kind == DiscKind::BluRay {
            let _ = self.run_command(
                "disc.setBlurayVideo",
                json!({ "video": form.bd_video.id() }),
            );
            // As Encore's New Project dialog (M10.43: a PAL disc's 1080i 25 in H.264).
            let codec = form.bd_codec();
            if !codec.is_auto() {
                let _ = self.run_command("disc.setBlurayCodec", json!({ "codec": codec.id() }));
            }
        }
        if form.wide {
            let _ = self.run_command("disc.setAspect", json!({ "aspect": "16:9" }));
        }
        self.set_capacity(form.capacity);
        if let Some(path) = form.project_path() {
            self.save_to(&path);
        }
    }

    /// プロジェクト設定ダイアログの結果を反映する（変わったものだけコマンドを送る）。
    fn apply_project_settings(&mut self, form: &crate::new_project::NewProjectForm) {
        let settings = self.session.project.settings.clone();
        if form.kind != settings.kind {
            self.set_disc_kind(form.kind);
        }
        if form.kind == DiscKind::BluRay && form.bd_video != settings.bd_video {
            let _ = self.run_command(
                "disc.setBlurayVideo",
                json!({ "video": form.bd_video.id() }),
            );
        }
        if form.wide != settings.widescreen {
            let aspect = if form.wide { "16:9" } else { "4:3" };
            let _ = self.run_command("disc.setAspect", json!({ "aspect": aspect }));
        }
        if form.capacity != self.session.project.settings.capacity {
            self.set_capacity(form.capacity);
        }
    }

    /// プロジェクト設定ダイアログを開く。
    pub(crate) fn open_project_settings(&mut self) {
        let form = crate::new_project::NewProjectForm::for_project(
            self.session.path.as_deref(),
            &self.session.project.settings,
        );
        self.welcome.start_project_settings(form);
    }

    /// プロジェクトを閉じて、ようこそ画面に戻る（Encore と同じ）。
    pub(crate) fn close_project(&mut self) {
        self.new_project();
        self.welcome = Welcome::opened();
    }

    /// 最近使ったプロジェクトに足す（保存できなくても編集は止めない）。
    pub(crate) fn remember(&mut self, path: &Path) {
        match crate::workspace::remember_recent(path) {
            Ok(recent) => self.recent = recent,
            Err(_) => {
                crate::welcome::add_recent(&mut self.recent, path, crate::workspace::RECENT_LIMIT)
            }
        }
    }

    /// 表示言語を切り替えて設定に保存する（次のフレームから新しい言語で描く）。
    pub(crate) fn set_language(&mut self, language: Language) {
        self.language = language;
        crate::i18n::set_current(language);
        self.status = tlf!("Language: {name}", name = language.name());

        if let Err(error) = crate::workspace::save_language(language) {
            self.status = tlf!(
                "Language: {name} (could not save: {error})",
                name = language.name(),
                error
            );
        }
    }

    /// ワークスペースを切り替える。今のワークスペースの並びを覚えてから、切り替え先の覚えている並び（なければ
    /// その初期の並び）にし、設定に保存する。
    pub(crate) fn set_workspace(&mut self, id: WorkspaceId) {
        let mut result =
            crate::workspace::save_workspace(&self.workspace, &self.dock, &self.user_workspaces);
        let settings = crate::workspace::load_settings();
        self.dock.replace(
            crate::workspace::saved_dock(&settings, &id)
                .unwrap_or_else(|| crate::workspace::default_dock(&settings, &id)),
        );
        self.workspace = id;
        if result.is_ok() {
            result = crate::workspace::save_workspace(
                &self.workspace,
                &self.dock,
                &self.user_workspaces,
            );
        }
        self.dock_dirty = false;
        self.workspace_status(result);
    }

    /// ワークスペースをリセットする: 名前を付けたものは保存したときの並び、組み込みのものはその初期の並びへ。
    pub(crate) fn reset_workspace(&mut self) {
        let default = crate::workspace::reset_layout(&self.workspace);
        self.dock.reset(&default);
        let result =
            crate::workspace::save_workspace(&self.workspace, &self.dock, &self.user_workspaces);
        self.dock_dirty = false;
        self.workspace_status(result);
    }

    /// 今の並びに名前を付けて保存し、そのワークスペースに切り替える。同じ名前があれば置き換える。
    pub(crate) fn save_new_workspace(&mut self, name: &str) {
        let name: String = name
            .trim()
            .chars()
            .take(crate::workspace::WORKSPACE_NAME_LIMIT)
            .collect();
        if name.is_empty() {
            return;
        }
        if !self.user_workspaces.contains(&name) {
            if self.user_workspaces.len() >= crate::workspace::USER_WORKSPACE_LIMIT {
                self.status = tl!("Too many workspaces; delete one first.").to_owned();
                return;
            }
            self.user_workspaces.push(name.clone());
        }
        // 離れるワークスペースの並びも覚えておく。
        let mut result =
            crate::workspace::save_workspace(&self.workspace, &self.dock, &self.user_workspaces);
        let mut dock = self.dock.clone();
        dock.saved = Some(dock.layout().clone());
        self.dock = dock;
        self.workspace = WorkspaceId::User(name);
        if result.is_ok() {
            result = crate::workspace::save_workspace(
                &self.workspace,
                &self.dock,
                &self.user_workspaces,
            );
        }
        self.dock_dirty = false;
        self.workspace_status(result);
    }

    /// 名前を付けたワークスペースを消す。使っていたら初期設定のワークスペースに戻る。
    pub(crate) fn delete_workspace(&mut self, name: &str) {
        self.user_workspaces.retain(|other| other != name);
        if self.workspace == WorkspaceId::User(name.to_owned()) {
            self.workspace = WorkspaceId::default();
            let settings = crate::workspace::load_settings();
            self.dock.replace(
                crate::workspace::saved_dock(&settings, &self.workspace)
                    .unwrap_or_else(|| crate::workspace::default_dock(&settings, &self.workspace)),
            );
        }
        let result =
            crate::workspace::save_workspace(&self.workspace, &self.dock, &self.user_workspaces);
        self.dock_dirty = false;
        self.workspace_status(result);
    }

    fn workspace_status(&mut self, result: Result<(), String>) {
        let name = self.workspace.label();
        self.status = match result {
            Ok(()) => tlf!("Workspace: {name}", name = name),
            Err(error) => tlf!(
                "Workspace: {name} (save failed: {error})",
                name = name,
                error = error
            ),
        };
    }

    /// 「新規ワークスペース…」ダイアログ（開いているときだけ描く）。
    fn new_workspace_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(mut name) = self.new_workspace.take() else {
            return;
        };
        let named = !name.trim().is_empty();
        let mut submitted = false;
        let answer = crate::widgets::dialog("new_workspace", tl!("New Workspace"))
            .button_if(tl!("OK"), craft_ui::sections::DialogRole::Accept, named)
            .button(tl!("Cancel"), craft_ui::sections::DialogRole::Cancel)
            .show(ui, |ui| {
                ui.set_width(320.0);
                ui.horizontal(|ui| {
                    ui.label(tl!("Name:"));
                    submitted |= crate::widgets::Text::singleline(&mut name)
                        .label(tl!("Name:"))
                        .focus_when_none()
                        .show(ui)
                        .submitted();
                });
                if self.user_workspaces.contains(&name.trim().to_owned()) {
                    ui.small(tl!("A workspace with this name is replaced."));
                }
            });
        // Enter in the field is the OK, once there is a name.
        let done = answer
            .accepted()
            .or((submitted && !name.trim().is_empty()).then_some(true));
        match done {
            Some(true) => self.save_new_workspace(&name),
            Some(false) => {}
            None => self.new_workspace = Some(name),
        }
    }

    pub(crate) fn new_project(&mut self) {
        self.session = Session::new();
        self.reset_state();
        self.status = tl!("Created a new project").to_string();
    }

    pub(crate) fn open_project(&mut self) {
        ask(
            FileDialog::open().filter(tl!("DiscCraft project"), &["dcproj"]),
            Then::OpenProject,
        );
    }

    /// File ▸ Save / Save As…: a project with a file is saved there; Save As, or a project with no file yet, asks
    /// where first (the save then happens when the answer comes, [`Self::save_project_to`]).
    pub(crate) fn save_project(&mut self, save_as: bool) {
        self.save_project_then(save_as, None);
    }

    /// [`Self::save_project`], then `after` (a close or exit that waited for the save) once it is saved.
    pub(crate) fn save_project_then(
        &mut self,
        save_as: bool,
        after: Option<crate::confirm::PendingAction>,
    ) {
        if save_as || self.session.path.is_none() {
            ask(
                FileDialog::save().filter(tl!("DiscCraft project"), &["dcproj"]),
                Then::SaveProject { save_as, after },
            );
            return;
        }
        let target = self.session.path.clone().unwrap_or_default();
        let result = self.session.save(None);
        self.saved(&target, result);
    }

    /// Saves the project to `path` (the Save dialog's answer), then runs `after` when it was saved.
    pub(crate) fn save_project_to(
        &mut self,
        ctx: &Context,
        path: &Path,
        _save_as: bool,
        after: Option<crate::confirm::PendingAction>,
    ) {
        let unsaved_cache = self.unsaved_cache();
        let result = self.session.save(Some(path));
        self.adopt_cache(unsaved_cache);
        self.saved(path, result);
        if !self.session.dirty
            && let Some(action) = after
        {
            self.run_pending(ctx, action);
        }
    }

    /// Reports the result of a save to `path` and remembers the file.
    fn saved(&mut self, path: &Path, result: Result<PathBuf, String>) {
        match result {
            Ok(saved) => {
                self.status = tlf!("Saved: {path}", path = saved.display());
                self.remember(&saved);
                self.tell_left_behind(&saved);
            }
            Err(error) => self.tell_not_saved(path, &error),
        }
    }

    /// 決まった場所に保存する（新規プロジェクトダイアログで場所を指定したとき）。
    fn save_to(&mut self, path: &Path) {
        if let Some(dir) = path.parent()
            && let Err(error) = std::fs::create_dir_all(dir)
        {
            self.tell_not_saved(path, &error.to_string());
            return;
        }
        let unsaved_cache = self.unsaved_cache();
        let result = self.session.save(Some(path));
        self.adopt_cache(unsaved_cache);
        self.saved(path, result);
    }

    /// M6.636: the cache of a project not saved yet (beside the build's output), before its first save.
    pub(crate) fn unsaved_cache(&self) -> Option<PathBuf> {
        if self.session.path.is_some() {
            return None;
        }
        self.cache_options()
            .map(|options| disccraft_build::cache_dir(&options))
    }

    /// M6.636: once saved, the project takes the transcodes its builds kept beside the output (`unsaved`) into its
    /// own cache beside the project file.
    pub(crate) fn adopt_cache(&self, unsaved: Option<PathBuf>) {
        let (Some(old), Some(new)) = (unsaved, self.project_cache()) else {
            return;
        };
        let _ = disccraft_build::adopt_output_cache(&old, &new);
    }

    pub(crate) fn undo(&mut self) {
        if find_command("edit.undo").is_some() {
            self.run_command("edit.undo", json!({}));
            return;
        }

        match self.session.undo() {
            Ok(()) => {
                self.subtitle_cache.clear();
                self.status = tl!("Undone").to_string();
                self.mark_dirty();
            }
            Err(error) => self.status = error,
        }
    }

    pub(crate) fn redo(&mut self) {
        if find_command("edit.redo").is_some() {
            self.run_command("edit.redo", json!({}));
            return;
        }

        match self.session.redo() {
            Ok(()) => {
                self.subtitle_cache.clear();
                self.status = tl!("Redone").to_string();
                self.mark_dirty();
            }
            Err(error) => self.status = error,
        }
    }

    /// 開いたプロジェクトのタイムラインを、選ばずにタイムラインビューアへ読み込んでおく（スライドショーも
    /// スライドショービューアへ）。ビューアに出たタイムラインは、その映像のフレームとモニターの映像を作り始め、
    /// 次のフレームでほかのタイムラインのオーディオの波形も裏で作り始める（切り替えたときにすぐ出る）。
    pub(crate) fn preload_viewers(&mut self) {
        let project = &self.session.project;
        self.last_timeline = preload_timeline(project);
        self.last_slideshow = project.slideshows.keys().next().copied();
        // ビューアに出ているので、開いた項目（M6.539）。
        let shown = [
            self.last_timeline.map(Selection::Timeline),
            self.last_slideshow.map(Selection::Slideshow),
        ];
        for selection in shown.into_iter().flatten() {
            self.note_opened(selection);
        }
        self.preload_waveforms = true;
    }

    /// プロジェクトのすべてのタイムラインのオーディオトラックの波形を、裏で作り始める（開いた直後に 1 回）。
    fn start_preloading_waveforms(&mut self, ctx: &Context) {
        if !std::mem::take(&mut self.preload_waveforms) {
            return;
        }
        let assets: Vec<(u64, PathBuf)> = self
            .session
            .project
            .timelines
            .values()
            .flat_map(|timeline| timeline.audio.iter().map(|track| track.asset))
            .filter_map(|asset| {
                self.session
                    .project
                    .assets
                    .get(&asset)
                    .map(|found| (asset.0, PathBuf::from(&found.path)))
            })
            .collect();
        for (asset, path) in assets {
            let _ = self.waveforms.get(asset, path, ctx);
        }
    }

    /// Another project is in the window: what was shown, read or begun for the one before goes. Most of it is kept by
    /// the numbers of its items, which another project's items have too.
    pub(crate) fn reset_state(&mut self) {
        crate::view_memory::follow(self.session.document());
        self.forget_begun();
        self.bluray_subtitles = None;
        self.selection = Selection::None;
        self.project_clipboard = Selection::None;
        // (Copied buttons say which project they are from, `button_edit::Clip`.)
        self.link_clipboard = None;
        self.graphic_clipboard = None;
        self.last_menu = None;
        self.last_timeline = None;
        self.last_slideshow = None;
        self.last_chapter_playlist = None;
        self.opened.clear();
        self.chapter_playlist_pick = None;
        self.chapter_playlist_picks.clear();
        self.chapter_entry_pick = None;
        self.durations.clear();
        self.thumbnails.clear();
        self.last_frames.clear();
        self.first_frames.clear();
        self.timed_frames.clear();
        self.menu_thumbnails.clear();
        self.bd_mismatch_cache.clear();
        self.waveforms.clear();
        self.clip_thumbs.clear();
        self.timeline_lengths.clear();
        self.monitor_frame = None;
        self.monitor_wanted = None;
        // A frame it is still decoding is not taken for the new project's.
        self.monitor_loader = disccraft_engine::FrameLoader::new();
        self.asset_files.clear();
        self.file_watch = crate::file_watch::FileWatch::default();
        self.clip_cache = None;
        self.shown_subtitles.clear();
        self.heard_audio.clear();
        self.dts_tracks.borrow_mut().clear();
        self.playback = None;
        self.preview_playback = None;
        self.preview_slides.clear();
        self.flow_frames.clear();
        self.flow_node_frames.clear();
        self.flow_focus.clear();
        self.flow_anchor = None;
        self.flow_clicked = None;
        self.metadata_cache.clear();
        self.subtitle_cache.clear();
        self.drawn_subtitles.clear();
        self.picture_subtitles = crate::picture_subtitles::PictureSubtitles::default();
        self.subtitle_edit = None;
        self.selected_buttons.clear();
        self.button_label_menu = None;
        self.button_label_button = None;
        self.button_label.clear();
        self.color_menu = None;
        self.menu_texture = None;
        self.rename_key = None;
        self.rename_value.clear();
        self.chapter_focus = None;
        self.chapter_key = None;
        self.slide_asset = None;
        self.slide_focus = None;
        self.playlist_item_pick = None;
        self.canvas_drag = None;
        self.drag_rects.clear();
        self.marquee = None;
        self.build_path.clear();
        self.build_job = BuildJob::default();
        self.last_build = None;
        self.last_output_kind = None;
        self.simulate = None;
        self.disc_check = None;
        self.usage = None;
        self.problems.clear();
        self.usage_dirty = true;
        self.check_dirty = true;
        self.transcode.clear();
        self.transcode_dirty = true;
    }

    /// M6.969: what the project that was open had begun does not end in the one that takes its place: files open in
    /// other apps (a save in PhotoCraft went into the new project's menu of the same number), documents being read or
    /// written, dialogs about its items, and what was picked, typed or dragged.
    fn forget_begun(&mut self) {
        // M6.1061: its preview's window closes (it stayed, its remote answering from the new project).
        self.project_preview = None;
        self.preview = PreviewState::default();
        self.preview_motion = None;
        self.preview_order = None;
        self.preview_resume = None;
        self.preview_paused = false;
        self.popup_pages = crate::popup_prepare::PopupPages::default();
        self.build_failure = None;
        self.room_prompt = None;
        self.media_waiting.clear();
        self.status_before_media.clear();
        self.refresh_error = None;
        self.external_edits.clear();
        self.pending_reads.clear();
        self.background.clear();
        // Save Menu as File… still says where the file is.
        self.psd_writes
            .retain(crate::photocraft::PsdWrite::is_saving);
        self.film_export = None;
        self.film_marker_dialog = None;
        self.chapter_interval = None;
        self.subtitle_export = None;
        self.user_ops_dialog = None;
        self.playlist_name_dialog = None;
        self.transcode_settings_dialog = None;
        self.timeline_color_set_dialog = None;
        self.image_script_import = None;
        self.interpret_footage_dialog = None;
        self.bluray_dialog = None;
        self.link_dialog = None;
        self.shadow_dialog = None;
        self.effects_dialog = None;
        self.color_set_dialog = None;
        self.guide_dialog = None;
        self.track_dialog = None;
        self.disc_label = None;
        self.clip_selection = None;
        self.selected_text = None;
        self.selected_graphic = None;
        self.selected_part = None;
        self.pending_text = None;
        self.metadata_draft = None;
        self.cue_focus = None;
        self.text_drag = None;
        self.graphic_drag = None;
        self.part_drag = None;
        self.rotate_drag = None;
        self.route_drag = None;
        self.guide_drag = None;
        self.collapsed_layers.clear();
        self.toggled_pages.clear();
        self.collapsed_folders.clear();
        self.renaming_folder = None;
        self.new_item_folder = None;
        self.flow_hidden_buttons.clear();
    }

    /// M6.969: forgets what was read of an asset whose file is another one now: Edit ▸ Undo of Replace Asset… put the
    /// file back but the length and the pictures stayed the other's, and an asset imported after an undone import has
    /// the number of the one undone.
    fn follow_asset_files(&mut self) {
        let now = (self.session.document(), self.session.revision);
        if self.asset_files_at == Some(now) {
            return;
        }
        self.asset_files_at = Some(now);
        let assets = &self.session.project.assets;
        let changed: Vec<u64> = self
            .asset_files
            .iter()
            .filter(|(id, look)| {
                assets
                    .get(&AssetId(**id))
                    .is_none_or(|asset| AssetLook::of(asset) != **look)
            })
            .map(|(id, _)| *id)
            .collect();
        self.asset_files = assets
            .iter()
            .map(|(id, asset)| (id.0, AssetLook::of(asset)))
            .collect();
        for id in changed {
            self.forget_pictures(Some(AssetId(id)));
        }
    }

    pub(crate) fn mark_dirty(&mut self) {
        self.usage_dirty = true;
        self.check_dirty = true;
        self.transcode_dirty = true;
    }

    fn validate_selection(&mut self) {
        match self.selection {
            Selection::Asset(id) => {
                if !self.session.project.assets.contains_key(&id) {
                    self.selection = Selection::None;
                }
            }
            Selection::Timeline(id) => {
                if self.session.project.timeline(id).is_none() {
                    self.selection = Selection::None;
                }
            }
            Selection::Menu(id) => match self.session.project.menu(id) {
                Some(menu) => {
                    // 取り消しなどでボタンが減ったら、なくなった番号を選択から外す。
                    let count = menu.buttons.len();
                    self.selected_buttons.retain(|index| *index < count);
                }
                None => {
                    self.selection = Selection::None;
                    self.menu_texture = None;
                }
            },
            Selection::Slideshow(id) => {
                if !self.session.project.slideshows.contains_key(&id) {
                    self.selection = Selection::None;
                }
            }
            Selection::Playlist(id) => {
                if !self.session.project.playlists.contains_key(&id) {
                    self.selection = Selection::None;
                }
            }
            Selection::ChapterPlaylist(id) => {
                if !self.session.project.chapter_playlists.contains_key(&id) {
                    self.selection = Selection::None;
                }
            }
            Selection::None => {}
        }
    }

    /// タイムラインビューアでチャプターポイントを選んだ（`None` は選択を外した）。タイムラインを選択し、
    /// プロパティパネルにチャプターのシートを出す。
    pub(crate) fn focus_chapter(&mut self, timeline: TimelineId, index: Option<usize>) {
        match index {
            Some(index) => {
                self.select(Selection::Timeline(timeline));
                self.chapter_focus = Some((timeline, index));
            }
            None => {
                if self
                    .chapter_focus
                    .is_some_and(|(focused, _)| focused == timeline)
                {
                    self.chapter_focus = None;
                }
            }
        }
    }

    pub(crate) fn select(&mut self, selection: Selection) {
        self.select_showing(selection, true);
    }

    /// Bring the viewer of `selection` forward (Encore opens it on a double click).
    pub(crate) fn show_viewer(&mut self, selection: Selection) {
        let panel = match selection {
            Selection::Menu(_) => Panel::MenuViewer,
            Selection::Timeline(_) => Panel::TimelineViewer,
            Selection::Slideshow(_) => Panel::SlideshowViewer,
            Selection::Playlist(_) => Panel::Properties,
            Selection::ChapterPlaylist(_) => Panel::ChapterPlaylist,
            Selection::Asset(_) | Selection::None => return,
        };
        self.show_panel(panel);
    }

    /// [`Self::select`]. `show`: bring the item's viewer forward (the flowchart's click does not, as Encore's: its
    /// double-click opens the item).
    pub(crate) fn select_showing(&mut self, selection: Selection, show: bool) {
        // フローチャートでクリックした場所は、選び直したら忘れる（フローチャートのクリックは選んだ後で覚え直す）。
        self.flow_clicked = None;
        // 項目を選び直したら（同じタイムラインやメニューでも）プロパティはその項目のシートに戻す。
        self.chapter_focus = None;
        self.cue_focus = None;
        self.slide_focus = None;
        self.selected_buttons.clear();
        self.selected_text = None;
        self.selected_graphic = None;
        self.selected_part = None;
        if self.selection == selection {
            return;
        }

        self.selection = selection;

        match selection {
            Selection::Menu(id) => self.last_menu = Some(id),
            Selection::Timeline(id) => self.last_timeline = Some(id),
            Selection::Slideshow(id) => self.last_slideshow = Some(id),
            Selection::ChapterPlaylist(id) => self.last_chapter_playlist = Some(id),
            Selection::Playlist(_) | Selection::Asset(_) | Selection::None => {}
        }
        self.note_opened(selection);
        if show {
            self.show_viewer(selection);
        }

        self.selected_buttons.clear();
        self.button_label_menu = None;
        self.button_label_button = None;
        self.button_label.clear();
        self.color_menu = None;
        self.menu_texture = None;
        self.rename_key = None;
        self.rename_value.clear();
        self.canvas_drag = None;
        self.drag_rects.clear();
        self.marquee = None;
    }

    pub(crate) fn run_command(&mut self, id: &str, params: Value) -> Option<Value> {
        self.run_command_for(id, params).ok()
    }

    /// [`Self::run_command`], with the error's text (M9.74: the control channel passes it on).
    pub(crate) fn run_command_for(&mut self, id: &str, params: Value) -> Result<Value, String> {
        // M6.694: a command reads the documents it needs, waiting for them, inside the window's pass too (a file it
        // reads for the first time is read beforehand on a thread of its own: `after_reading`).
        let _wait = disccraft_photo::NoWait::begin(false);
        match self.session.execute(id, &params) {
            Ok(value) => {
                crate::help::log(id);
                // 字幕の編集と取り消し / やり直しのあとは、覚えている字幕を読み直す（編集した字幕はプロジェクトにある）。
                // タイムラインのクリップの編集も（字幕が一緒に動く。M6.820）、アセットとディスクの設定も。
                if ["subtitle.", "edit.", "timeline.", "asset.", "disc."]
                    .iter()
                    .any(|kind| id.starts_with(kind))
                {
                    self.subtitle_cache.clear();
                }
                self.status = crate::undecoded::source_words(&value)
                    .unwrap_or_else(|| summarize_result(&value));
                self.mark_dirty();
                Ok(value)
            }
            Err(error) => {
                crate::help::log(&format!("{id} failed: {error}"));
                self.status = crate::undecoded::error_words(&error);
                Err(error)
            }
        }
    }

    /// 読み取り専用のクエリを実行する。ステータス欄と dirty フラグを変えない
    /// （モニターのように毎フレーム呼び出しうるコマンド用）。
    /// [`Self::run_query`] for what may fail as a matter of course (a thumbnail or a frame of a video whose
    /// picture does not decode, of a file that is offline): nothing is said in the status bar; the caller shows
    /// the lack of a picture where the picture goes.
    pub(crate) fn run_query_quiet(&mut self, id: &str, params: Value) -> Option<Value> {
        self.session.execute(id, &params).ok()
    }

    pub(crate) fn run_query(&mut self, id: &str, params: Value) -> Option<Value> {
        let misses = disccraft_photo::misses();
        match self.session.execute(id, &params) {
            Ok(value) => Some(value),
            Err(error) => {
                // M6.694: a document still being read (the pass does not wait for it) is no error: the window asks
                // again once it is read.
                if disccraft_photo::misses() == misses {
                    self.status = crate::undecoded::error_words(&error);
                }
                None
            }
        }
    }

    /// Whether a media file of the project is still being opened (each is opened on a thread of its own:
    /// `asset.pending`). While one is, the status bar says so and the window is drawn again shortly; when the
    /// last is open, what was shown without it (lengths, thumbnails) is asked for again.
    fn wait_for_media(&mut self, ctx: &egui::Context) -> bool {
        let answer = self.session.execute("asset.pending", &json!({})).ok();
        let ids = |name: &str| -> Vec<u64> {
            let ids = answer.as_ref().and_then(|value| value.get(name));
            let ids = ids.and_then(Value::as_array).into_iter().flatten();
            ids.filter_map(Value::as_u64).collect()
        };
        let listed = |name: &str| !ids(name).is_empty();
        let pending = listed("pending");
        // A file whose length is known but whose pictures are not open yet holds nothing back; the window is
        // drawn again now and then until its thumbnail and frames can be had.
        if !pending && listed("opening") {
            self.media_pending = true;
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            return false;
        }
        if pending {
            let reading = tl!("Reading media…");
            if !self.media_pending && self.status != reading {
                // M6.1062: what was said before (the files an import or the project is without) is said again once the
                // files are read: it was gone before it could be seen.
                self.status_before_media = std::mem::replace(&mut self.status, reading.to_owned());
            }
            self.media_waiting.extend(ids("pending"));
            self.media_pending = true;
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        } else if self.media_pending {
            self.media_pending = false;
            // What the check says of a file can change once it is open (a picture that does not decode).
            self.check_dirty = true;
            let before = std::mem::take(&mut self.status_before_media);
            if self.status == tl!("Reading media…") {
                self.status = match before.is_empty() {
                    true => tl!("Media read").to_owned(),
                    false => before,
                };
            }
            self.tell_unreadable();
            ctx.request_repaint();
        }
        pending
    }

    /// 編集のたびに自動で走る容量の見積もり。ステータスバーの表示は変えない（失敗したときはエラーを残す）。
    /// 見積もれたかを返す。
    pub(crate) fn refresh_usage(&mut self) -> bool {
        self.cancel_refresh();
        self.usage_dirty = false;
        // A query: through `run_command` it would mark the project edited and start the check, which started
        // this again, on every frame.
        let Some(value) = self.run_query("disc.usage", json!({})) else {
            return false;
        };
        self.usage = parse_usage(&value);
        true
    }

    /// Starts working out what an edit left due (the estimate, the check, the transcode status) on a snapshot of the
    /// project, off this thread (M6.671); after the job running, when one is.
    fn start_refresh(&mut self, ctx: &egui::Context, transcode_due: bool) {
        if self.refresh_job.is_some() {
            return;
        }
        let want = crate::refresh::Want {
            usage: self.usage_dirty,
            check: self.check_dirty,
            transcode: transcode_due.then(|| self.transcode_params()),
            hold: self.refresh_hold.clone(),
        };
        if !want.any() {
            return;
        }
        self.usage_dirty = false;
        self.check_dirty = false;
        self.refresh_job = Some(crate::refresh::start(
            self.session.project.clone(),
            self.session.path.clone(),
            want,
            ctx,
        ));
        if self.wait_refresh {
            self.finish_refresh(true);
        }
    }

    /// Takes the answers of the job started by [`Self::start_refresh`] when they are ready (`block`: waits for
    /// them).
    pub(crate) fn finish_refresh(&mut self, block: bool) {
        let Some(answers) = self.refresh_job.as_ref().and_then(|job| job.answers(block)) else {
            return;
        };
        self.refresh_job = None;
        let Some(answers) = answers else {
            return;
        };
        let mut failed = None;
        match answers.usage {
            Some(Ok(value)) => self.usage = parse_usage(&value),
            Some(Err(error)) => failed = Some(error),
            None => {}
        }
        match answers.check {
            Some(Ok(value)) => self.problems = parse_problems(&value),
            Some(Err(error)) => failed = Some(error),
            None => {}
        }
        match answers.transcode {
            Some(Ok(value)) => self.apply_transcode(&value),
            Some(Err(error)) => failed = Some(error),
            None => {}
        }
        // M6.1062: said once. It came after every edit, in place of what the edit said, for as long as a film's drive
        // was away (and that files are gone or held is told by `file_watch`).
        if failed != self.refresh_error {
            if let Some(error) = &failed
                && !self.files_amiss()
            {
                self.status = crate::undecoded::error_words(error);
            }
            self.refresh_error = failed;
        }
    }

    /// Gives up the job running (what it was to work out is due again): something is worked out at once instead.
    pub(crate) fn cancel_refresh(&mut self) {
        if let Some(job) = self.refresh_job.take() {
            self.usage_dirty |= job.want.usage;
            self.check_dirty |= job.want.check;
            self.transcode_dirty |= job.want.transcode.is_some();
        }
    }

    /// 利用者が頼んだ容量の更新。結果をステータスバーに出す。
    pub(crate) fn update_usage(&mut self) {
        if self.refresh_usage() {
            self.status = tl!("Usage updated").to_string();
        }
    }

    /// 編集のたびに自動で走るチェック。ステータスバーの表示（保存しました など）は変えない。
    pub(crate) fn refresh_check(&mut self) {
        self.cancel_refresh();
        self.check_dirty = false;
        // A query, as `refresh_usage`. When it fails, the error stays in the status bar.
        if let Some(value) = self.run_query("project.check", json!({})) {
            self.problems = parse_problems(&value);
        }
    }

    /// 利用者が頼んだチェック（プロジェクトをチェック、更新ボタン）。結果をステータスバーに出す。
    pub(crate) fn check_project(&mut self) {
        self.refresh_check();
        self.status = tl!("Check updated").to_string();
    }

    pub(crate) fn handle_build_result(&mut self, result: Result<BuildReport, String>) {
        // The image of a disc to write (M9.35): written now, once for each copy.
        if self.disc.building {
            self.disc.building = false;
            match result {
                Ok(_) => {
                    self.disc.copy = 1;
                    self.refresh_media();
                    self.start_writing();
                }
                Err(error) if disccraft_build::was_stopped(&error) => {
                    self.end_writing(tl!("Build stopped").to_owned());
                }
                // M6.1000: in the dialog, as any build that fails (M6.503): a disc's said so in the status bar only.
                Err(error) => {
                    self.end_writing(error.clone());
                    self.build_failure = Some(error);
                }
            }
            return;
        }
        match result {
            Ok(report) => {
                self.status = tlf!("Build finished: {path}", path = report.output.display());
                // M6.515: a DVD image's layer break goes into the project (saved with it).
                if self.build_job.output_kind == Some(disccraft_build::OutputKind::Iso)
                    && self.session.project.settings.kind == disccraft_project::DiscKind::Dvd
                {
                    self.session.note_built_image(
                        &report.output,
                        report.total_bytes,
                        report.layer_break.as_ref(),
                    );
                }
                self.last_build = Some(report);
                self.last_output_kind = self.build_job.output_kind;
                self.simulate = None;
                self.disc_check = None;
                self.transcode_dirty = true;
            }
            Err(error) => {
                if disccraft_build::was_stopped(&error) {
                    self.status = tl!("Build stopped").to_owned();
                } else {
                    // M6.503: said in a dialog, as Encore does. The panel only went back to its settings, with the
                    // error in the status bar and under Result, out of sight at the panel's foot.
                    self.status = error.clone();
                    self.build_failure = Some(error);
                }
                self.simulate = None;
                self.disc_check = None;
            }
        }
    }

    pub(crate) fn import_assets(&mut self) {
        ask(
            FileDialog::open_many().filter(tl!("Media"), &crate::file_drop::MEDIA_EXTENSIONS),
            Then::ImportAssets,
        );
    }

    /// File ▸ Import ▸ Timeline… (Encore's タイムラインとして読み込み): each chosen video becomes an asset and a
    /// timeline named after it, in one undo step. The last one opens in the Timeline panel; the first becomes First
    /// Play when nothing plays first yet (as a new timeline does).
    pub(crate) fn import_timeline_files(&mut self) {
        ask(
            FileDialog::open_many()
                .title(tl!("Import as Timeline"))
                .filter(tl!("Video files"), &crate::file_drop::video_extensions()),
            Then::ImportTimelines,
        );
    }

    /// The videos chosen for File ▸ Import ▸ Timeline….
    pub(crate) fn import_timeline_paths(&mut self, paths: &[PathBuf]) {
        let paths: Vec<Value> = paths
            .iter()
            .map(|path| Value::from(path.to_string_lossy().into_owned()))
            .collect();
        let Some(imported) = self.run_command("timeline.import", json!({ "paths": paths })) else {
            return;
        };
        let ids = |key: &str| -> Vec<u64> {
            imported
                .get(key)
                .and_then(Value::as_array)
                .map(|ids| ids.iter().filter_map(Value::as_u64).collect())
                .unwrap_or_default()
        };
        let (assets, timelines) = (ids("assets"), ids("timelines"));
        for id in assets.iter().chain(&timelines) {
            self.place_new_item(*id);
        }
        if let Some(first) = timelines.first()
            && self.session.project.settings.first_play == Link::NotSet
        {
            self.set_first_play(&Link::Timeline {
                id: TimelineId(*first),
                chapter: 0,
            });
        }
        if let Some(last) = timelines.last() {
            self.select(Selection::Timeline(TimelineId(*last)));
        }
        // (M6.1040: what could not be taken of them is said rather.)
        self.status = crate::undecoded::source_words(&imported)
            .unwrap_or_else(|| tl!("Imported as timelines").to_owned());
    }

    /// File ▸ Import ▸ Slideshow… (Encore's スライドショーとして読み込み): the chosen images become the slides of one
    /// new slideshow (in file name order, named after the first), which opens in the Slideshow panel.
    pub(crate) fn import_slideshow_files(&mut self) {
        ask(
            FileDialog::open_many()
                .title(tl!("Import as Slideshow"))
                .filter(tl!("Image files"), &disccraft_project::IMAGE_EXTENSIONS),
            Then::ImportSlideshow,
        );
    }

    /// The images chosen for File ▸ Import ▸ Slideshow….
    pub(crate) fn import_slideshow_paths(&mut self, paths: &[PathBuf]) {
        let paths: Vec<Value> = paths
            .iter()
            .map(|path| Value::from(path.to_string_lossy().into_owned()))
            .collect();
        let Some(imported) = self.run_command("slideshow.import", json!({ "paths": paths })) else {
            return;
        };
        let assets: Vec<u64> = imported
            .get("assets")
            .and_then(Value::as_array)
            .map(|ids| ids.iter().filter_map(Value::as_u64).collect())
            .unwrap_or_default();
        for id in &assets {
            self.place_new_item(*id);
        }
        if let Some(id) = imported.get("slideshow").and_then(Value::as_u64) {
            self.place_new_item(id);
            self.select(Selection::Slideshow(id));
        }
        self.status = tl!("Imported as a slideshow").to_owned();
    }

    /// Imports `path` as an asset (placed in the Project panel's open folder); its id, or `None` when it could not
    /// be imported (the status bar says why).
    pub(crate) fn import_asset_id(&mut self, path: &Path) -> Option<u64> {
        let imported = self.run_command("asset.import", crate::gui_params::import_asset(path));
        let id = imported.and_then(|value| value.get("asset").and_then(Value::as_u64))?;
        self.place_new_item(id);
        Some(id)
    }

    /// Encore の「アセットを置き換え…」「アセットを検索…」: 別のファイルを選んで差し替える（名前とリンクはそのまま。
    /// 同じ種類の素材だけ）。覚えていた長さやサムネールは取り直す。
    pub(crate) fn relink_asset(&mut self, id: AssetId) {
        let Some(asset) = self.session.project.assets.get(&id).cloned() else {
            return;
        };
        let mut dialog = FileDialog::open().title(tl!("Locate Asset"));
        if let Some(parent) = Path::new(&asset.path).parent().filter(|dir| dir.is_dir()) {
            dialog = dialog.directory(parent);
        }
        ask(dialog, Then::RelinkAsset(id));
    }

    /// The file chosen to replace asset `id`'s.
    pub(crate) fn relink_asset_to(&mut self, id: AssetId, path: &Path) {
        let Some(answer) = self.run_command(
            "asset.setPath",
            serde_json::json!({ "asset": id.0, "path": path.to_string_lossy(), "others": true }),
        ) else {
            return;
        };
        // M6.885: the others that had moved with it.
        let found: Vec<u64> = answer
            .get("found")
            .and_then(Value::as_array)
            .map(|found| found.iter().filter_map(Value::as_u64).collect())
            .unwrap_or_default();
        for id in found.iter().copied().chain(std::iter::once(id.0)) {
            self.forget_pictures(Some(AssetId(id)));
        }
        self.transcode_dirty = true;
        if !found.is_empty() {
            self.status = tlf!(
                "Other files found that had moved with it: {count}",
                count = found.len()
            );
        }
    }

    pub(crate) fn create_timeline(&mut self, asset_id: AssetId) {
        let Some(video) = self.asset_id_value(&asset_id) else {
            return;
        };

        let created =
            self.run_command("timeline.create", crate::gui_params::timeline_create(video));
        let left_out = created.as_ref().and_then(crate::undecoded::source_words);
        let id = created.and_then(|value| value.get("timeline").and_then(Value::as_u64));
        if let Some(id) = id {
            self.place_new_item(id);
        }

        // Like Encore: the first timeline becomes the disc's First Play.
        if let Some(id) = id
            && self.session.project.settings.first_play == Link::NotSet
        {
            self.set_first_play(&Link::Timeline {
                id: TimelineId(id),
                chapter: 0,
            });
        }
        // M6.962: (making it the First Play said something else.)
        if let Some(words) = left_out {
            self.status = words;
        }
    }

    /// M6.579: Encore's New Timeline with no video selected: an empty timeline, shown in the Timeline panel, onto
    /// which videos and sounds are dragged from the Project panel.
    pub(crate) fn create_empty_timeline(&mut self) {
        let created = self.run_command("timeline.create", json!({}));
        let Some(id) = created.and_then(|value| value.get("timeline").and_then(Value::as_u64))
        else {
            return;
        };
        self.place_new_item(id);
        self.select(Selection::Timeline(TimelineId(id)));
        self.status = tl!("Drag a video from the Project panel onto the timeline").to_string();
    }

    pub(crate) fn create_menu(&mut self) {
        let created = self.run_command("menu.create", json!({ "name": tl!("Menu") }));
        let id = created.and_then(|value| value.get("menu").and_then(Value::as_u64));

        // Like Encore: the first menu becomes the disc's Title button (the remote's Title / Top Menu key), and
        // First Play when nothing plays first yet.
        if let Some(id) = id
            && self.session.project.settings.title_remote == Link::NotSet
        {
            self.set_title_remote(&Link::Menu {
                id: MenuId(id),
                button: None,
            });
        }
        if let Some(id) = id
            && self.session.project.settings.first_play == Link::NotSet
        {
            self.set_first_play(&Link::Menu {
                id: MenuId(id),
                button: None,
            });
        }
        // The new menu opens in the menu viewer.
        if let Some(id) = id {
            self.place_new_item(id);
            self.select(Selection::Menu(MenuId(id)));
        }
    }

    /// 新規 ▸ で作った項目を、フォルダーの行から作ったならそのフォルダーへ入れる。
    pub(crate) fn place_new_item(&mut self, id: u64) {
        if let Some(folder) = self.new_item_folder {
            let _ = self.run_command(
                "project.moveToFolder",
                json!({ "id": id, "folder": folder }),
            );
        }
    }

    /// 新規フォルダー（`parent` の中、または root）。名前の入力を始める。
    pub(crate) fn create_folder(&mut self, parent: Option<u64>) {
        let mut params = serde_json::Map::new();
        let _ = params.insert("name".to_owned(), Value::from(tl!("Folder")));
        if let Some(parent) = parent {
            let _ = params.insert("parent".to_owned(), Value::from(parent));
        }
        let id = self
            .run_command("project.createFolder", Value::Object(params))
            .and_then(|value| value.get("folder").and_then(Value::as_u64));
        if let Some(id) = id {
            self.collapsed_folders
                .retain(|folder| Some(*folder) != parent);
            self.renaming_folder = Some((id, tl!("Folder").to_owned()));
        }
    }

    /// 新規 ▸ 再生リスト…: Encore と同じく、まず名前を聞く。
    pub(crate) fn create_playlist(&mut self) {
        self.playlist_name_dialog = Some(tl!("Untitled Playlist").to_string());
    }

    /// 名前の決まった再生リストを作り、選ぶ。
    pub(crate) fn create_playlist_named(&mut self, name: &str) {
        let name = name.trim();
        let name = if name.is_empty() {
            tl!("Untitled Playlist")
        } else {
            name
        };
        let id = self
            .run_command("playlist.create", crate::gui_params::create_named(name))
            .and_then(|value| value.get("playlist").and_then(Value::as_u64));

        if let Some(id) = id {
            self.place_new_item(id);
            self.select(Selection::Playlist(id));
        }
    }

    /// 新規チャプター再生リスト（Encore: タイムラインの右クリック 新規 ▸ チャプター再生リスト）。名前は
    /// 「<タイムライン> チャプター再生リスト」。作るとビューアに開く。
    pub(crate) fn create_chapter_playlist(&mut self, timeline: TimelineId) {
        let name = self
            .session
            .project
            .timeline(timeline)
            .map(|timeline| tlf!("{name} Chapter Playlist", name = timeline.name));
        let mut params = serde_json::json!({ "timeline": timeline.0 });
        if let (Some(name), Some(map)) = (name, params.as_object_mut()) {
            let _ = map.insert("name".to_owned(), Value::from(name));
        }
        let id = self
            .run_command("chapterplaylist.create", params)
            .and_then(|value| value.get("chapterPlaylist").and_then(Value::as_u64));

        if let Some(id) = id {
            self.place_new_item(id);
            self.select(Selection::ChapterPlaylist(id));
        }
    }

    pub(crate) fn create_slideshow(&mut self) {
        let id = self
            .run_command(
                "slideshow.create",
                crate::gui_params::create_slideshow(
                    tl!("Slideshows"),
                    self.timeline_prefs.still_seconds,
                ),
            )
            .and_then(|value| value.get("slideshow").and_then(Value::as_u64));

        if let Some(id) = id {
            self.place_new_item(id);
            self.selection = Selection::Slideshow(id);
        }
    }

    /// M6.593: commits [`PendingText`] when what it was typed for is no longer what the Properties panel shows.
    pub(crate) fn commit_pending_text(&mut self) {
        let Some(pending) = self.pending_text.take() else {
            return;
        };
        match &pending {
            PendingText::Name { item, text } => {
                if self.selection == *item {
                    self.pending_text = Some(pending);
                    return;
                }
                let current = self.name_of(*item);
                if let Some((kind, id)) = selection_key_of(*item)
                    && current.is_some_and(|name| name.trim() != text.trim())
                {
                    let _ = self
                        .run_command("project.rename", crate::gui_params::rename(kind, id, text));
                }
            }
            PendingText::ButtonText { menu, button, text } => {
                if self.selection == Selection::Menu(*menu)
                    && self.selected_buttons.last() == Some(button)
                {
                    self.pending_text = Some(pending);
                    return;
                }
                let current = self
                    .session
                    .project
                    .menu(*menu)
                    .and_then(|found| found.buttons.get(*button))
                    .map(|found| found.label.clone());
                if current.is_some_and(|label| label != *text) {
                    let _ = self.run_command(
                        "button.setLabel",
                        crate::gui_params::button_label(menu.0, *button, text),
                    );
                }
            }
        }
    }

    pub(crate) fn rename_selection(&mut self, name: &str) {
        let Some((kind, id)) = self.selection_key() else {
            self.status = tl!("Choose an item to rename").to_string();
            return;
        };

        self.run_command("project.rename", crate::gui_params::rename(kind, id, name));
    }

    /// 選択中の項目の `project.rename` 用の種別と ID。
    /// 項目を丸ごと削除する（`project.remove`）。リンクは未設定に戻り、取り消しで元に戻せる。
    pub(crate) fn remove_object(&mut self, selection: Selection) {
        let Some((kind, id)) = selection_key_of(selection) else {
            return;
        };
        // 使用中のアセットは消せない。先に分かりやすい言葉で知らせる。
        if let Selection::Asset(asset) = selection
            && let Some(user) = self.session.project.asset_user(asset)
        {
            self.status = tlf!("Cannot delete: {user} uses this asset.", user = user);
            return;
        }
        let removed = self.run_command("project.remove", json!({ "kind": kind, "id": id }));
        if removed.is_some() {
            if self.selection == selection {
                self.select(Selection::None);
            }
            self.status = tl!("Deleted").to_string();
        }
    }

    pub(crate) fn selection_key(&self) -> Option<(&'static str, u64)> {
        selection_key_of(self.selection)
    }

    /// スライドを足す（デュレーションはスライドショーの設定）。
    pub(crate) fn add_slide(&mut self, slideshow: u64, asset: AssetId) {
        let Some(asset) = self.asset_id_value(&asset) else {
            return;
        };

        self.run_command(
            "slideshow.addSlide",
            crate::gui_params::add_slide(slideshow, asset, None),
        );
    }

    pub(crate) fn remove_slide(&mut self, slideshow: u64, index: usize) {
        self.run_command(
            "slideshow.removeSlide",
            crate::gui_params::remove_slide(slideshow, index),
        );
    }

    /// 再生リストに項目（タイムライン / スライドショー / チャプター再生リスト）を足す。足した項目を選ぶ。
    pub(crate) fn add_playlist_entry(
        &mut self,
        playlist: u64,
        item: disccraft_project::PlaylistItem,
    ) {
        let added = self.run_command(
            "playlist.addItem",
            crate::gui_params::playlist_entry(playlist, item),
        );
        if let Some(index) = added
            .as_ref()
            .and_then(|value| value.get("item"))
            .and_then(Value::as_u64)
            .and_then(|index| usize::try_from(index).ok())
        {
            self.playlist_item_pick = Some((playlist, index));
        }
    }

    pub(crate) fn remove_playlist_item(&mut self, playlist: u64, index: usize) {
        let removed = self.run_command(
            "playlist.removeItem",
            crate::gui_params::remove_playlist_item(playlist, index),
        );
        if removed.is_some() {
            let remaining = self
                .session
                .project
                .playlist(playlist)
                .map_or(0, |list| list.items.len());
            self.playlist_item_pick = (remaining > 0).then(|| (playlist, index.min(remaining - 1)));
        }
    }

    pub(crate) fn move_playlist_item(&mut self, playlist: u64, from: usize, to: usize) {
        let moved = self.run_command(
            "playlist.moveItem",
            json!({ "playlist": playlist, "from": from, "to": to }),
        );
        if moved.is_some() {
            self.playlist_item_pick = Some((playlist, to));
        }
    }

    pub(crate) fn set_slideshow_end_action(&mut self, slideshow: u64, link: &Link) {
        self.run_link_command(
            "slideshow.setEndAction",
            json!({ "slideshow": slideshow }),
            link,
        );
    }

    pub(crate) fn set_playlist_end_action(&mut self, playlist: u64, link: &Link) {
        self.run_link_command(
            "playlist.setEndAction",
            json!({ "playlist": playlist }),
            link,
        );
    }

    pub(crate) fn set_chapter_playlist_end_action(&mut self, playlist: u64, link: &Link) {
        self.run_link_command(
            "chapterplaylist.setEndAction",
            json!({ "chapterPlaylist": playlist }),
            link,
        );
    }

    pub(crate) fn set_default_button(&mut self, menu_id: MenuId, index: usize) {
        let Some(menu) = self.menu_id_value(&menu_id) else {
            return;
        };

        self.run_command(
            "menu.setDefaultButton",
            crate::gui_params::set_default_button(menu, index),
        );
    }

    /// ボタンの位置と大きさを変える（`button.setRect`）。
    /// 失敗時は `Session` が自動でロールバックするので、ドラッグ中の表示だけがずれる。
    pub(crate) fn set_button_rect(&mut self, menu_id: MenuId, index: usize, rect: Rect) {
        let Some(menu) = self.menu_id_value(&menu_id) else {
            return;
        };

        self.run_command(
            "button.setRect",
            crate::gui_params::set_button_rect(menu, index, rect),
        );
    }

    pub(crate) fn set_end_action(&mut self, timeline_id: TimelineId, link: &Link) {
        let Some(timeline) = self.timeline_id_value(&timeline_id) else {
            return;
        };

        self.run_link_command(
            "timeline.setEndAction",
            json!({ "timeline": timeline }),
            link,
        );
    }

    /// メニューのエンドアクション（静止メニューのデュレーションが過ぎたとき、モーションメニューが 1 回流れたとき）。
    pub(crate) fn set_menu_end_action(&mut self, menu_id: MenuId, link: &Link) {
        let Some(menu) = self.menu_id_value(&menu_id) else {
            return;
        };
        self.run_link_command("menu.setEndAction", json!({ "menu": menu }), link);
    }

    /// 静止メニューのデュレーション（秒）。`None` はボタンが押されるまで出したまま（静止）。
    pub(crate) fn set_menu_duration(&mut self, menu_id: MenuId, seconds: Option<u32>) {
        let Some(menu) = self.menu_id_value(&menu_id) else {
            return;
        };
        self.run_command(
            "menu.setDuration",
            crate::gui_params::menu_duration(menu, seconds),
        );
    }

    /// タイムラインのリモートメニュー（再生中にリモコンのメニューボタンを押したときの飛び先）。
    pub(crate) fn set_menu_remote(&mut self, timeline_id: TimelineId, link: &Link) {
        let Some(timeline) = self.timeline_id_value(&timeline_id) else {
            return;
        };

        self.run_link_command(
            "timeline.setMenuRemote",
            json!({ "timeline": timeline }),
            link,
        );
    }

    pub(crate) fn add_button(&mut self, menu_id: MenuId) {
        let Some(menu) = self.menu_id_value(&menu_id) else {
            return;
        };

        self.run_command(
            "menu.addButton",
            json!({ "menu": menu, "label": tl!("Button") }),
        );
    }

    pub(crate) fn set_button_label(&mut self, menu_id: MenuId, index: usize) {
        let Some(menu) = self.menu_id_value(&menu_id) else {
            return;
        };

        self.run_command(
            "button.setLabel",
            crate::gui_params::button_label(menu, index, &self.button_label),
        );
    }

    pub(crate) fn set_button_link(&mut self, menu_id: MenuId, index: usize, link: &Link) {
        let Some(menu) = self.menu_id_value(&menu_id) else {
            return;
        };

        let button = u64::try_from(index).unwrap_or(u64::MAX);

        self.run_link_command(
            "button.setLink",
            json!({ "menu": menu, "button": button }),
            link,
        );
    }

    pub(crate) fn set_background_color(&mut self, menu_id: MenuId) {
        let Some(menu) = self.menu_id_value(&menu_id) else {
            return;
        };

        self.run_command(
            "menu.setBackground",
            crate::gui_params::background_color(menu, rgb_from_f32(self.bg_color)),
        );
    }

    /// 動画の背景（モーションメニュー）。`seconds` はループの長さ。
    pub(crate) fn set_background_video(&mut self, menu_id: MenuId, asset: AssetId, seconds: u32) {
        self.run_command(
            "menu.setBackground",
            json!({ "menu": menu_id.0, "video": asset.0, "seconds": seconds }),
        );
    }

    pub(crate) fn set_background_image(&mut self, menu_id: MenuId, asset: AssetId) {
        let Some(menu) = self.menu_id_value(&menu_id) else {
            return;
        };

        let Some(asset) = self.asset_id_value(&asset) else {
            return;
        };

        self.run_command(
            "menu.setBackground",
            crate::gui_params::background_image(menu, asset),
        );
    }

    pub(crate) fn set_first_play(&mut self, link: &Link) {
        self.run_link_command("nav.setFirstPlay", json!({}), link);
    }

    pub(crate) fn set_title_remote(&mut self, link: &Link) {
        self.run_link_command("nav.setTitleRemote", json!({}), link);
    }

    pub(crate) fn set_disc_kind(&mut self, kind: DiscKind) {
        match serde_json::to_value(kind) {
            Ok(value) => {
                self.run_command("disc.setKind", json!({ "kind": value }));
            }
            Err(error) => self.status = error.to_string(),
        }
    }

    pub(crate) fn set_disc_standard(&mut self, standard: VideoStandard) {
        match serde_json::to_value(standard) {
            Ok(value) => {
                self.run_command("disc.setStandard", json!({ "standard": value }));
            }
            Err(error) => self.status = error.to_string(),
        }
    }

    pub(crate) fn set_capacity(&mut self, capacity: Capacity) {
        match serde_json::to_value(capacity) {
            Ok(value) => {
                self.run_command("disc.setCapacity", json!({ "capacity": value }));
            }
            Err(error) => self.status = error.to_string(),
        }
    }

    fn asset_id_value(&mut self, id: &AssetId) -> Option<u64> {
        match asset_id_u64(id) {
            Ok(value) => Some(value),
            Err(error) => {
                self.status = error;
                None
            }
        }
    }

    fn timeline_id_value(&mut self, id: &TimelineId) -> Option<u64> {
        match timeline_id_u64(id) {
            Ok(value) => Some(value),
            Err(error) => {
                self.status = error;
                None
            }
        }
    }

    fn menu_id_value(&mut self, id: &MenuId) -> Option<u64> {
        match menu_id_u64(id) {
            Ok(value) => Some(value),
            Err(error) => {
                self.status = error;
                None
            }
        }
    }

    /// [`Self::run_link_command`] for other modules (a link field that has no setter of its own).
    pub(crate) fn run_link_command_pub(&mut self, id: &str, base: Value, link: &Link) -> bool {
        self.run_link_command(id, base, link)
    }

    fn run_link_command(&mut self, id: &str, base: Value, link: &Link) -> bool {
        let Value::Object(map) = base else {
            self.status = tl!("The command parameters are invalid").to_string();
            return false;
        };

        let params = match crate::gui_params::with_target(map, link) {
            Ok(params) => params,
            Err(error) => {
                self.status = error;
                return false;
            }
        };

        let steps = self.session.undo_depth();
        let done = self.run_command(id, params).is_some();
        self.name_link_step(steps, link);
        done
    }

    /// Names the step a link command just added after the place the link goes to (M6.530: Edit ▸ Undo and History
    /// say "Set Link → Making: Chapter 1"). `steps` is how many steps there were before the command.
    pub(crate) fn name_link_step(&mut self, steps: usize, link: &Link) {
        if self.session.undo_depth() > steps {
            let place = crate::menu_editor::link_label(&self.session.project, link);
            self.session.note_last_step(place);
        }
    }
}

/// 選択の種類と ID（`project.rename` / `project.remove` の kind と id）。
fn selection_key_of(selection: Selection) -> Option<(&'static str, u64)> {
    match selection {
        Selection::Asset(id) => Some(("asset", id.0)),
        Selection::Timeline(id) => Some(("timeline", id.0)),
        Selection::Menu(id) => Some(("menu", id.0)),
        Selection::Slideshow(id) => Some(("slideshow", id)),
        Selection::Playlist(id) => Some(("playlist", id)),
        Selection::ChapterPlaylist(id) => Some(("chapterPlaylist", id)),
        Selection::None => None,
    }
}

fn summarize_result(value: &Value) -> String {
    if let Some(text) = value.as_str() {
        return text.to_string();
    }

    if let Some(message) = value.get("message").and_then(Value::as_str) {
        return message.to_string();
    }

    // M6.992: a chapter in a clip that goes on a Blu-ray as it is, which has no I picture there.
    let text = |name: &str| value.get(name).and_then(Value::as_str);
    if let (Some(time), Some(start)) = (text("timecode"), text("playsFrom")) {
        return tlf!(
            "Chapter at {time}: players start it at {start}, the last I-picture before it (the clip goes on the disc as it is)",
            time = time,
            start = start
        );
    }

    tl!("Command succeeded").to_string()
}

fn value_to_u64(value: Value) -> Result<u64, String> {
    if let Some(number) = value.as_u64() {
        return Ok(number);
    }

    if let Some(text) = value.as_str() {
        return text.parse::<u64>().map_err(|error| error.to_string());
    }

    if let Some(object) = value.as_object() {
        for key in ["id", "value", "raw"] {
            if let Some(inner) = object.get(key) {
                if let Some(number) = inner.as_u64() {
                    return Ok(number);
                }

                if let Some(text) = inner.as_str()
                    && let Ok(number) = text.parse::<u64>()
                {
                    return Ok(number);
                }
            }
        }
    }

    Err(tl!("Cannot convert the ID to a number").to_string())
}

fn asset_id_u64(id: &AssetId) -> Result<u64, String> {
    value_to_u64(serde_json::to_value(id).map_err(|error| error.to_string())?)
}

fn timeline_id_u64(id: &TimelineId) -> Result<u64, String> {
    value_to_u64(serde_json::to_value(id).map_err(|error| error.to_string())?)
}

fn menu_id_u64(id: &MenuId) -> Result<u64, String> {
    value_to_u64(serde_json::to_value(id).map_err(|error| error.to_string())?)
}

/// Converts an RGB byte tuple to a lowercase hex string.
pub(crate) fn rgb_to_hex(rgb: [u8; 3]) -> String {
    let [r, g, b] = rgb;
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Parses a `#rrggbb` or `rrggbb` string into RGB bytes.
pub(crate) fn hex_to_rgb(hex: &str) -> Option<[u8; 3]> {
    let text = hex.trim();
    let text = text.strip_prefix('#').unwrap_or(text);

    let mut chunks = text.as_bytes().chunks(2);
    let r = parse_hex_pair(chunks.next()?)?;
    let g = parse_hex_pair(chunks.next()?)?;
    let b = parse_hex_pair(chunks.next()?)?;

    if chunks.next().is_some() {
        return None;
    }

    Some([r, g, b])
}

fn parse_hex_pair(chunk: &[u8]) -> Option<u8> {
    if chunk.len() != 2 {
        return None;
    }

    let text = std::str::from_utf8(chunk).ok()?;
    u8::from_str_radix(text, 16).ok()
}

pub(crate) fn rgb_to_f32(rgb: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = rgb;
    [u8_to_f32(r), u8_to_f32(g), u8_to_f32(b)]
}

pub(crate) fn rgb_from_f32(rgb: [f32; 3]) -> [u8; 3] {
    let [r, g, b] = rgb;
    [f32_to_u8(r), f32_to_u8(g), f32_to_u8(b)]
}

fn u8_to_f32(value: u8) -> f32 {
    f32::from(value) / 255.0
}

fn f32_to_u8(value: f32) -> u8 {
    let scaled = (value.clamp(0.0, 1.0) * 255.0).round();
    if !scaled.is_finite() {
        return 0;
    }

    u8::try_from(scaled as i32).unwrap_or(0)
}

/// 開いたプロジェクトでタイムラインビューアに読み込むタイムライン: ファーストプレイがタイムラインならそれ、
/// なければいちばん初めに作ったもの。タイムラインがなければ `None`。
pub(crate) fn preload_timeline(
    project: &disccraft_project::Project,
) -> Option<disccraft_project::TimelineId> {
    let first_play = match &project.settings.first_play {
        disccraft_project::Link::Timeline { id, .. } => Some(*id),
        _ => None,
    };
    first_play
        .filter(|id| project.timeline(*id).is_some())
        .or_else(|| project.timelines.keys().next().copied())
}

#[cfg(test)]
mod preload_tests {
    use super::preload_timeline;
    use disccraft_project::{Link, Project};
    use std::path::Path;

    #[test]
    fn the_first_play_timeline_is_preloaded_else_the_first()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        assert_eq!(preload_timeline(&project), None);
        let asset = project.add_asset(Path::new("movie.m2v"))?;
        let main = project.add_timeline(asset, Some("本編".to_owned()))?;
        let extra = project.add_timeline(asset, Some("おまけ".to_owned()))?;
        assert_eq!(preload_timeline(&project), Some(main));
        project.settings.first_play = Link::Timeline {
            id: extra,
            chapter: 0,
        };
        assert_eq!(preload_timeline(&project), Some(extra));
        Ok(())
    }
}

#[cfg(test)]
mod dialog_clash_tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{DiscCraftApp, Selection};
    use crate::actions::Action;
    use disccraft_project::MenuId;
    use serde_json::json;

    fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
            _ => {}
        }
    }

    /// M6.598: the app's own dialogs open and stay with no widget id used twice in a pass (debug builds painted
    /// "Second use of widget ID" over them: on the frame a dialog opened, and on every frame in Preferences).
    #[test]
    fn the_dialogs_show_with_no_id_clash() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = DiscCraftApp::new(&ctx);
        app.welcome.open = false;
        let created = app
            .run_command("menu.create", json!({ "name": "Menu" }))
            .unwrap();
        let menu = MenuId(created["menu"].as_u64().unwrap());
        app.run_command(
            "menu.addButton",
            json!({ "menu": menu.0, "label": "Button" }),
        );
        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let actions = [
            Action::NewProject,
            Action::NewPlaylist,
            Action::ProjectSettings,
            Action::DiscUserOps,
            Action::CheckProject,
            Action::Preferences,
            Action::About,
            Action::EditQualityPresets,
            Action::EditMenuColorSet,
            Action::SetMenuUserOps,
            Action::SpecifyLink,
            Action::DropShadow,
        ];
        for action in actions {
            app.select(Selection::Menu(menu));
            app.selected_buttons = vec![0];
            let mut painted = Vec::new();
            for pass in 0..4 {
                let events = if pass == 3 {
                    vec![escape.clone()]
                } else {
                    Vec::new()
                };
                let input = egui::RawInput {
                    events,
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    if pass == 0 {
                        app.run_action(ui, action);
                    }
                    app.ui(ui);
                });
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
            assert!(clashes.is_empty(), "{action:?}: {clashes:?}");
        }
    }
}

#[cfg(test)]
mod pending_text_tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{DiscCraftApp, PendingText, Selection};
    use disccraft_project::MenuId;
    use serde_json::json;

    /// M6.593: a name and a button text typed and left by selecting something else are committed to what they were
    /// typed for, once; while that is still selected they wait (the field commits them itself).
    #[test]
    fn typed_text_follows_its_target_when_the_selection_moves() {
        let mut app = DiscCraftApp::new(&egui::Context::default());
        let created = app
            .run_command("menu.create", json!({ "name": "Menu" }))
            .unwrap();
        let menu = MenuId(created["menu"].as_u64().unwrap());
        app.run_command(
            "menu.addButton",
            json!({ "menu": menu.0, "label": "Button" }),
        );
        let label = |app: &DiscCraftApp| {
            app.session.project.menu(menu).unwrap().buttons[0]
                .label
                .clone()
        };

        app.select(Selection::Menu(menu));
        app.selected_buttons = vec![0];
        app.pending_text = Some(PendingText::ButtonText {
            menu,
            button: 0,
            text: "Play".to_owned(),
        });
        app.commit_pending_text();
        assert_eq!(
            label(&app),
            "Button",
            "committed while the button was still selected"
        );
        assert!(app.pending_text.is_some());

        app.selected_buttons.clear();
        app.commit_pending_text();
        assert_eq!(label(&app), "Play");
        assert_eq!(app.pending_text, None);

        app.pending_text = Some(PendingText::Name {
            item: Selection::Menu(menu),
            text: "Main".to_owned(),
        });
        app.commit_pending_text();
        assert_eq!(
            app.session.project.menu(menu).unwrap().name,
            "Menu",
            "renamed while still selected"
        );
        app.select(Selection::None);
        app.commit_pending_text();
        assert_eq!(app.session.project.menu(menu).unwrap().name, "Main");
        assert_eq!(app.pending_text, None);
        // One step each, as a commit in the field makes.
        app.undo();
        assert_eq!(app.session.project.menu(menu).unwrap().name, "Menu");
        assert_eq!(label(&app), "Play");
    }
}

#[cfg(test)]
mod refresh_tests {
    use super::DiscCraftApp;

    /// The automatic estimate and check leave nothing to do behind them. They used to run through the editing
    /// path, which marked the project edited again, so each started the other (and the transcode status) on
    /// every frame drawn.
    /// M6.671: after an edit the window is drawn again at once; the estimate, the check and the transcode status
    /// are worked out on a snapshot of the project off its thread (they took a few hundred milliseconds of every
    /// edit's pass), come in a later pass, and are what working them out here gives.
    #[test]
    fn an_edit_is_estimated_and_checked_off_the_windows_thread() {
        let mut window = crate::ui_test::Window::new();
        window.app.wait_refresh = false;
        let _ = window.pass(Vec::new());
        window.app.finish_refresh(true);
        // The job does not end (it is held): the passes after the edit do not wait for it, and it is still there.
        let hold = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        window.app.refresh_hold = Some(std::sync::Arc::clone(&hold));
        let _ = window.run("menu.create", serde_json::json!({}));
        let _ = window.pass(Vec::new());
        let _ = window.pass(Vec::new());
        assert!(
            window.app.refresh_job.is_some(),
            "nothing is being worked out, or the window waited for it"
        );
        assert!(!window.app.usage_dirty && !window.app.check_dirty);
        hold.store(false, std::sync::atomic::Ordering::Release);
        window.app.refresh_hold = None;
        window.app.finish_refresh(true);
        assert!(window.app.refresh_job.is_none());
        let (usage, problems) = (
            format!("{:?}", window.app.usage),
            format!("{:?}", window.app.problems),
        );
        // What the window's own session works out now.
        assert!(window.app.refresh_usage());
        window.app.refresh_check();
        assert_eq!(usage, format!("{:?}", window.app.usage));
        assert_eq!(problems, format!("{:?}", window.app.problems));
        assert!(
            problems.contains("code"),
            "the check found nothing to say: {problems}"
        );
    }

    /// M6.671: a check asked for at once gives up the job running, and what that job was to work out is due again.
    #[test]
    fn a_check_asked_for_gives_up_the_job_running() {
        let mut window = crate::ui_test::Window::new();
        window.app.wait_refresh = false;
        let hold = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        window.app.refresh_hold = Some(std::sync::Arc::clone(&hold));
        let _ = window.run("menu.create", serde_json::json!({}));
        let _ = window.pass(Vec::new());
        assert!(window.app.refresh_job.is_some());
        window.app.refresh_check();
        hold.store(false, std::sync::atomic::Ordering::Release);
        assert!(window.app.refresh_job.is_none());
        assert!(
            window.app.usage_dirty,
            "the estimate the job was to make is due again"
        );
        assert!(!window.app.check_dirty);
    }

    #[test]
    fn the_automatic_estimate_and_check_do_not_start_each_other() {
        let mut app = DiscCraftApp::new(&egui::Context::default());
        app.usage_dirty = true;
        app.check_dirty = true;
        app.transcode_dirty = false;
        assert!(app.refresh_usage());
        app.refresh_check();
        assert!(!app.usage_dirty, "the check asked for the estimate again");
        assert!(!app.check_dirty, "the estimate asked for the check again");
        assert!(
            !app.transcode_dirty,
            "the transcode status was asked for again"
        );
    }

    /// M6.503: a build that fails says so in a dialog (the error kept until OK); one that was stopped does not.
    #[test]
    fn a_failed_build_opens_the_failure_dialog() {
        let mut app = DiscCraftApp::new(&egui::Context::default());
        let error = "mux error: invalid input: mux rate exceeded at 7302.428 s".to_owned();
        app.handle_build_result(Err(error.clone()));
        assert_eq!(app.build_failure.as_deref(), Some(error.as_str()));
        assert_eq!(app.status, error);

        let mut app = DiscCraftApp::new(&egui::Context::default());
        app.handle_build_result(Err("the transcode was stopped".to_owned()));
        assert_eq!(app.build_failure, None);
    }
}

/// With `DISCCRAFT_FPS_LOG` set, the passes of each second go to the log ("passes 30/s"): to see how playback keeps up
/// (several windows each wait for the display's refresh). Nothing without it.
fn frame_rate_log() {
    use std::sync::Mutex;
    use std::time::Instant;
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static COUNT: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
    if !*ON.get_or_init(|| std::env::var_os("DISCCRAFT_FPS_LOG").is_some()) {
        return;
    }
    let Ok(mut count) = COUNT.lock() else {
        return;
    };
    let now = Instant::now();
    let (start, passes) = count.get_or_insert((now, 0));
    *passes += 1;
    if now.duration_since(*start).as_secs_f32() >= 1.0 {
        let frames = SHOWN_FRAMES.swap(0, std::sync::atomic::Ordering::Relaxed);
        crate::help::log(&format!("passes {passes}/s, preview frames {frames}/s"));
        *count = Some((now, 0));
    }
}

/// The Project Preview's pictures taken from its player since the last line of [`frame_rate_log`].
static SHOWN_FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// One more picture shown by the Project Preview (counted for [`frame_rate_log`]).
pub(crate) fn count_shown_frame() {
    let _ = SHOWN_FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}
