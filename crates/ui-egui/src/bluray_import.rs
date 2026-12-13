//! File ▸ Import ▸ Blu-ray… (M6.429): a timeline from a playlist of a Blu-ray (a disc in a drive, a disc's
//! folder, or an image mounted as a drive), to make a DVD of it or a disc with new menus.
//!
//! The drive or folder is chosen first; the dialog then lists the disc's playlists (length, chapters, clips, sound)
//! with its main one, the longest, chosen, and the engine's `timeline.importBluray` makes the timeline. Its
//! subtitles (M6.491) are taken out of the disc afterwards on a thread of their own, each laid as a subtitle track
//! when it is out.

use crate::widgets::CraftTips as _;
use crate::widgets::CraftWidgets as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use crate::file_dialogs::{Then, ask};
use craft_dialogs::FileDialog;
use disccraft_project::TimelineId;
use serde_json::{Value, json};

use crate::app::{DiscCraftApp, Selection};
use crate::i18n::{tl, tlf};

/// Playlists shorter than this are hidden unless asked for (menus' backgrounds, logos, warnings).
const SHORT_SECONDS: f64 = 60.0;

/// One playlist of the disc as the dialog lists it.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    playlist: u32,
    seconds: f64,
    chapters: u64,
    clips: usize,
    /// The sound streams: "jpn LPCM", with the ones DiscCraft does not read marked (M6.736: and the part of one that
    /// is read, when not all of it is: a Dolby TrueHD stream's Dolby Digital).
    audio: String,
    /// Why it cannot be imported (unreadable, clip files missing).
    problem: Option<String>,
}

/// The dialog's state while it is open.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BlurayDraft {
    /// The drive or folder chosen.
    path: String,
    /// The disc's title, when its metadata names one.
    title: Option<String>,
    rows: Vec<Row>,
    /// The playlist chosen.
    chosen: Option<u32>,
    /// Short playlists are listed too.
    show_short: bool,
    /// The disc's menu is made a DVD menu too (M6.430).
    with_menu: bool,
}

/// The Blu-ray's subtitles being taken out on a thread of their own (M6.491): taking a stream out reads the clips'
/// indexes, which from a disc drive takes minutes the first time, so the window goes on meanwhile and each stream is
/// laid as a subtitle track as it is done. Dropping it (another project opened) stops the thread.
pub(crate) struct SubtitleTaking {
    jobs: Sender<Value>,
    results: Receiver<(Value, Result<(), String>)>,
    stop: Arc<AtomicBool>,
    /// What the status bar said when the last jobs came (the import's summary), kept in front of the progress.
    before: String,
    total: usize,
    done: usize,
    added: usize,
    /// The streams not taken out or not laid.
    failed: Vec<String>,
}

impl Drop for SubtitleTaking {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl SubtitleTaking {
    /// Starts the thread, which takes the jobs out one by one as they come.
    fn start() -> Option<Self> {
        let (jobs, queue) = std::sync::mpsc::channel::<Value>();
        let (send, results) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let _ = std::thread::Builder::new()
            .name("bluray-subtitles".to_owned())
            .spawn(move || {
                for job in queue.iter() {
                    if stopped.load(Ordering::Relaxed) {
                        break;
                    }
                    let go_on = || !stopped.load(Ordering::Relaxed);
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        disccraft_engine::take_bluray_subtitle(&job, &go_on)
                    }))
                    .unwrap_or_else(|_| Err("internal error".to_owned()));
                    if send.send((job, outcome)).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            jobs,
            results,
            stop,
            before: String::new(),
            total: 0,
            done: 0,
            added: 0,
            failed: Vec::new(),
        })
    }
}

/// The name of a subtitle job's stream (`jpn PG`).
fn job_name(job: &Value) -> String {
    job.get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// How the status bar names a stream that was not taken out (`name`, as its job names it): M6.736: with the reason
/// when it is a Dolby TrueHD stream without Dolby Digital in it.
fn not_taken(name: String, outcome: &Result<(), String>) -> String {
    match outcome {
        Err(reason) if reason == disccraft_engine::NO_DOLBY_DIGITAL => {
            tlf!("{stream} (no Dolby Digital in it)", stream = name)
        }
        _ => name,
    }
}

/// How the status bar names a stream the import left out (`text`, as the import does): M6.901: with the clip that has
/// not got it, in the display language.
fn left_out_text(text: &str) -> String {
    match text
        .strip_suffix(')')
        .and_then(|text| text.split_once(disccraft_engine::NOT_IN_CLIP))
    {
        Some((stream, clip)) => {
            tlf!(
                "{stream} (not in clip {clip})",
                stream = stream,
                clip = clip
            )
        }
        None => text.to_owned(),
    }
}

/// `seconds` as `H:MM:SS`.
fn length_text(seconds: f64) -> String {
    // `as` saturates; a playlist is hours long at most.
    let total = seconds.max(0.0).round() as u64;
    format!("{}:{:02}:{:02}", total / 3600, total / 60 % 60, total % 60)
}

/// The rows of a `bluray.playlists` result.
fn rows(found: &Value) -> Vec<Row> {
    found
        .get("playlists")
        .and_then(Value::as_array)
        .map(|playlists| {
            playlists
                .iter()
                .filter_map(|playlist| {
                    let number = u32::try_from(playlist.get("playlist")?.as_u64()?).ok()?;
                    let error = playlist.get("error").and_then(Value::as_str);
                    let missing = playlist
                        .get("missing")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    // M6.721 (GitHub PR #46): an Ultra HD Blu-ray's playlist is not imported.
                    let hevc = playlist
                        .get("hevc")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let audio = playlist
                        .get("audio")
                        .and_then(Value::as_array)
                        .map(|streams| {
                            streams
                                .iter()
                                .map(|stream| {
                                    let text = |key: &str| {
                                        stream.get(key).and_then(Value::as_str).unwrap_or("")
                                    };
                                    let readable = stream
                                        .get("readable")
                                        .and_then(Value::as_bool)
                                        .unwrap_or(false);
                                    let name = format!("{} {}", text("language"), text("format"));
                                    let part = text("part");
                                    if !readable {
                                        tlf!("{stream} (not read)", stream = name)
                                    } else if part.is_empty() {
                                        name
                                    } else {
                                        tlf!("{stream} (its {part})", stream = name, part = part)
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default();
                    Some(Row {
                        playlist: number,
                        seconds: playlist
                            .get("seconds")
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0),
                        chapters: playlist
                            .get("chapters")
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                        clips: playlist
                            .get("clips")
                            .and_then(Value::as_array)
                            .map_or(0, Vec::len),
                        audio,
                        problem: match (error, hevc, missing) {
                            (Some(error), _, _) => Some(error.to_owned()),
                            (None, true, _) => Some(
                                tl!("HEVC video (Ultra HD Blu-ray) is not imported").to_owned(),
                            ),
                            (None, false, true) => Some(tl!("Clip files are missing").to_owned()),
                            (None, false, false) => None,
                        },
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

impl DiscCraftApp {
    /// File ▸ Import ▸ Blu-ray…: asks for the disc's drive or folder, then opens the dialog of its playlists.
    pub(crate) fn import_bluray(&mut self) {
        ask(
            FileDialog::folder().title(tl!(
                "Import from Blu-ray: choose the disc's drive or folder"
            )),
            Then::ImportBluray,
        );
    }

    /// The disc's drive or folder chosen for File ▸ Import ▸ Blu-ray….
    pub(crate) fn import_bluray_from(&mut self, folder: &std::path::Path) {
        let path = folder.to_string_lossy().into_owned();
        let Some(found) = self.run_query("bluray.playlists", json!({ "path": path })) else {
            return;
        };
        let rows = rows(&found);
        if rows.is_empty() {
            self.status = tl!("The Blu-ray has no playlists").to_owned();
            return;
        }
        self.bluray_dialog = Some(BlurayDraft {
            path,
            title: found
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_owned),
            chosen: found
                .get("main")
                .and_then(Value::as_u64)
                .and_then(|main| u32::try_from(main).ok()),
            rows,
            show_short: false,
            with_menu: true,
        });
    }

    /// Draws the dialog while it is open.
    pub(crate) fn bluray_import_window(&mut self, ui: &mut egui::Ui) {
        let Some(mut draft) = self.bluray_dialog.clone() else {
            return;
        };
        let chosen = draft.chosen.is_some();
        let answer = crate::widgets::dialog("bluray_import_dialog", tl!("Import from Blu-ray"))
            .button_if(tl!("Import"), craft_ui::sections::DialogRole::Accept, chosen)
            .button(tl!("Cancel"), craft_ui::sections::DialogRole::Cancel)
            .show(ui, |ui| {
            ui.set_width(620.0);
            if let Some(title) = &draft.title {
                ui.label(title);
            }
            ui.small(&draft.path);
            ui.add_space(crate::theme::GAP);
            let current = draft.chosen;
            let picked = crate::widgets::radio_group(ui, tl!("Blu-ray playlist"), current, |ui| {
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    egui::Grid::new("bluray_playlists")
                        .striped(true)
                        .num_columns(5)
                        .spacing([14.0, 4.0])
                        .show(ui, |ui| {
                            ui.strong(tl!("Blu-ray playlist"));
                            ui.strong(tl!("Length"));
                            ui.strong(tl!("Chapters"));
                            ui.strong(tl!("Clips"));
                            ui.strong(tl!("Sound"));
                            ui.end_row();
                            for row in &draft.rows {
                                let short = row.seconds < SHORT_SECONDS;
                                if short && !draft.show_short && draft.chosen != Some(row.playlist) {
                                    continue;
                                }
                                let usable = row.problem.is_none();
                                let _ = ui.add_enabled_ui(usable, |ui| {
                                    crate::widgets::radio(
                                        ui,
                                        Some(row.playlist),
                                        format!("{:05}", row.playlist),
                                    )
                                });
                                ui.label(length_text(row.seconds));
                                ui.label(row.chapters.to_string());
                                ui.label(row.clips.to_string());
                                match &row.problem {
                                    Some(problem) => crate::theme::status_label(
                                        ui,
                                        crate::theme::Status::Warning,
                                        problem,
                                    ),
                                    None => ui.label(&row.audio),
                                };
                                ui.end_row();
                            }
                        });
                });
            });
            if let Some(chosen) = picked {
                draft.chosen = chosen;
            }
            let _ = ui.check(
                &mut draft.show_short,
                tl!("Show playlists shorter than a minute"),
            );
            let _ = ui
                .check(&mut draft.with_menu, tl!("Make the disc's menu a menu too"))
                .tip(tl!(
                    "The first menu the disc shows becomes a motion menu with a button for each of its buttons that plays something, at the same place, linked to the timelines of what it plays. A draft to arrange further."
                ));
            ui.add_space(crate::theme::TIGHT_GAP);
            ui.small(tl!(
                "The playlist's clips are laid out in order with its chapters, the sound DiscCraft reads (LPCM, AC-3) and its subtitles (PG). Encrypted discs cannot be read; a disc image is read once it is mounted as a drive."
            ));
        });
        match (answer.accepted(), draft.chosen) {
            (Some(true), Some(playlist)) => {
                self.bluray_dialog = None;
                self.finish_bluray_import(&draft.path, playlist);
                if draft.with_menu {
                    self.import_bluray_menu(&draft.path);
                }
            }
            (Some(_), _) => self.bluray_dialog = None,
            (None, _) => self.bluray_dialog = Some(draft),
        }
    }

    /// Makes the first menu the disc at `path` shows a menu of the project (M6.430), and opens it.
    fn import_bluray_menu(&mut self, path: &str) {
        let before = self.status.clone();
        let Some(made) = self.run_command(
            "menu.importBluray",
            json!({ "path": path, "subtitlesLater": true }),
        ) else {
            self.status = format!(
                "{before} {}",
                tlf!(
                    "The disc's menu was not made: {reason}",
                    reason = self.status
                )
            );
            return;
        };
        let ids = |key: &str| -> Vec<u64> {
            made.get(key)
                .and_then(Value::as_array)
                .map(|ids| ids.iter().filter_map(Value::as_u64).collect())
                .unwrap_or_default()
        };
        for id in ids("assets").into_iter().chain(ids("timelines")) {
            self.place_new_item(id);
        }
        let Some(menu) = made.get("menu").and_then(Value::as_u64) else {
            return;
        };
        self.place_new_item(menu);
        self.select(Selection::Menu(disccraft_project::MenuId(menu)));
        self.status = format!(
            "{before} {}",
            tlf!(
                "Its menu: {buttons} buttons.",
                buttons = made.get("buttons").and_then(Value::as_u64).unwrap_or(0)
            )
        );
        self.take_subtitles_later(&made);
    }

    /// Makes the timeline of `playlist` of the disc at `path`, and selects it.
    fn finish_bluray_import(&mut self, path: &str, playlist: u32) {
        let Some(imported) = self.run_command(
            "timeline.importBluray",
            json!({ "path": path, "playlist": playlist, "subtitlesLater": true }),
        ) else {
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
        let Some(timeline) = imported.get("timeline").and_then(Value::as_u64) else {
            return;
        };
        self.place_new_item(timeline);
        self.select(Selection::Timeline(TimelineId(timeline)));
        let count = |key: &str| imported.get(key).and_then(Value::as_u64).unwrap_or(0);
        // The sound and the subtitle streams left out (M6.491: a DVD's PG subtitles, for now).
        let left_out: Vec<String> = ["audioLeftOut", "subtitlesLeftOut"]
            .iter()
            .filter_map(|key| imported.get(*key).and_then(Value::as_array))
            .flatten()
            .filter_map(Value::as_str)
            .map(left_out_text)
            .collect();
        self.status = if left_out.is_empty() {
            tlf!(
                "Imported playlist {playlist} of the Blu-ray: {clips} clips, {chapters} chapters, {tracks} audio tracks",
                playlist = format!("{playlist:05}"),
                clips = count("clips"),
                chapters = count("chapters"),
                tracks = count("audioTracks")
            )
        } else {
            tlf!(
                "Imported playlist {playlist} of the Blu-ray: {clips} clips, {chapters} chapters, {tracks} audio tracks (left out: {streams})",
                playlist = format!("{playlist:05}"),
                clips = count("clips"),
                chapters = count("chapters"),
                tracks = count("audioTracks"),
                streams = left_out.join(", ")
            )
        };
        self.take_subtitles_later(&imported);
    }

    /// Takes the subtitle streams of an import (its `subtitleJobs`) out on a thread of their own (M6.491).
    fn take_subtitles_later(&mut self, imported: &Value) {
        let jobs: Vec<Value> = imported
            .get("subtitleJobs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if jobs.is_empty() {
            return;
        }
        if self.bluray_subtitles.is_none() {
            self.bluray_subtitles = SubtitleTaking::start();
        }
        let before = self.status.clone();
        let Some(taking) = self.bluray_subtitles.as_mut() else {
            let names: Vec<String> = jobs.iter().map(job_name).collect();
            self.status = tlf!(
                "{before} Not taken out of the Blu-ray: {streams}",
                before = before,
                streams = names.join(", ")
            );
            return;
        };
        taking.before = before;
        for job in jobs {
            let name = job_name(&job);
            if taking.jobs.send(job).is_ok() {
                taking.total += 1;
            } else {
                taking.failed.push(name);
            }
        }
    }

    /// Lays each subtitle stream taken out as a subtitle track of its timeline; meanwhile shows how far it is.
    pub(crate) fn poll_bluray_subtitles(&mut self, ctx: &egui::Context) {
        let Some(taking) = self.bluray_subtitles.as_ref() else {
            return;
        };
        let mut finished = Vec::new();
        let gone = loop {
            match taking.results.try_recv() {
                Ok(result) => finished.push(result),
                Err(TryRecvError::Empty) => break false,
                Err(TryRecvError::Disconnected) => break true,
            }
        };
        let mut added = 0usize;
        let mut failed = Vec::new();
        for (job, outcome) in finished {
            let name = job_name(&job);
            let laid = match &outcome {
                Ok(()) => self.run_command("timeline.addBluraySubtitle", json!({ "job": job })),
                Err(_) => None,
            };
            match laid.and_then(|laid| laid.get("asset").and_then(Value::as_u64)) {
                Some(asset) => {
                    self.place_new_item(asset);
                    added += 1;
                }
                None => failed.push(not_taken(name, &outcome)),
            }
        }
        let Some(taking) = self.bluray_subtitles.as_mut() else {
            return;
        };
        taking.done += added + failed.len();
        taking.added += added;
        taking.failed.extend(failed);
        if taking.done < taking.total && !gone {
            self.status = tlf!(
                "{before} Taking the subtitles and sound out of the Blu-ray: {done} of {total}",
                before = taking.before,
                done = taking.done,
                total = taking.total
            );
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
            return;
        }
        if taking.done < taking.total {
            // The thread is gone without the rest.
            taking.failed.push(tl!("the rest").to_owned());
        }
        let before = std::mem::take(&mut taking.before);
        let added = taking.added;
        let failed = std::mem::take(&mut taking.failed);
        self.bluray_subtitles = None;
        self.status = if failed.is_empty() {
            tlf!(
                "{before} Tracks added from the Blu-ray: {count}",
                before = before,
                count = added
            )
        } else {
            tlf!(
                "{before} Tracks added from the Blu-ray: {count} (not taken out: {streams})",
                before = before,
                count = added,
                streams = failed.join(", ")
            )
        };
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::{left_out_text, length_text, not_taken, rows};
    use crate::i18n::{tl, tlf};
    use serde_json::json;

    #[test]
    fn the_playlists_are_listed_from_the_engines_answer() {
        assert_eq!(length_text(11_276.499), "3:07:56");
        assert_eq!(length_text(59.6), "0:01:00");
        let listed = rows(&json!({
            "playlists": [
                {"playlist": 1, "seconds": 11276.5, "chapters": 48, "clips": ["00001", "00002"],
                 "audio": [{"language": "jpn", "format": "LPCM", "readable": true},
                           {"language": "jpn", "format": "DTS-HD MA", "readable": false}],
                 "subtitles": ["jpn"], "missing": false},
                {"playlist": 2, "seconds": 10.0, "chapters": 1, "clips": ["00009"], "audio": [], "missing": true},
                {"playlist": 3, "error": "truncated at byte 12"},
                {"playlist": 4, "seconds": 60.0, "chapters": 1, "clips": ["00004"], "audio": [], "missing": false,
                 "hevc": true},
                {"playlist": 5, "seconds": 600.0, "chapters": 1, "clips": ["00005"],
                 "audio": [{"language": "eng", "format": "Dolby TrueHD", "readable": true, "part": "Dolby Digital"}],
                 "missing": false},
            ]
        }));
        assert_eq!(listed.len(), 5);
        assert_eq!(listed[0].clips, 2);
        assert!(listed[0].audio.starts_with("jpn LPCM, jpn DTS-HD MA"));
        assert!(listed[0].problem.is_none());
        assert!(listed[1].problem.is_some());
        assert_eq!(listed[2].problem.as_deref(), Some("truncated at byte 12"));
        // M6.721: an Ultra HD Blu-ray's playlist says why it is not imported.
        assert_eq!(
            listed[3].problem.as_deref(),
            Some(tl!("HEVC video (Ultra HD Blu-ray) is not imported"))
        );
        // M6.736: a Dolby TrueHD stream is read for its Dolby Digital.
        assert_eq!(
            listed[4].audio,
            tlf!(
                "{stream} (its {part})",
                stream = "eng Dolby TrueHD",
                part = "Dolby Digital"
            )
        );
        assert!(listed[4].problem.is_none());
    }

    /// M6.736: a Dolby TrueHD stream without Dolby Digital in it is named with that reason when it is not taken out;
    /// another stream by its name alone.
    #[test]
    fn a_truehd_stream_without_dolby_digital_says_why() {
        let name = || "jpn Dolby TrueHD".to_owned();
        let none = Err(disccraft_engine::NO_DOLBY_DIGITAL.to_owned());
        assert_eq!(
            not_taken(name(), &none),
            tlf!(
                "{stream} (no Dolby Digital in it)",
                stream = "jpn Dolby TrueHD"
            )
        );
        assert_ne!(not_taken(name(), &none), name());
        assert_eq!(not_taken(name(), &Err("unreadable".to_owned())), name());
        assert_eq!(not_taken(name(), &Ok(())), name());
    }

    /// M6.901: a stream a clip has not got is named with that clip.
    #[test]
    fn a_stream_not_in_a_clip_says_which() {
        let text = format!("jpn DTS{}00002)", disccraft_engine::NOT_IN_CLIP);
        assert_eq!(
            left_out_text(&text),
            tlf!(
                "{stream} (not in clip {clip})",
                stream = "jpn DTS",
                clip = "00002"
            )
        );
        assert_eq!(left_out_text("jpn PG"), "jpn PG");
    }

    /// The texts painted in a frame and where.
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

    /// M6.615: the dialog lists the playlists (a short one only when asked, one that cannot be read marked), a
    /// click chooses one, and Import with a disc that is not there says why in the status bar and closes the dialog
    /// (the disc's menu too). The coverage had never reached the dialog: the sweep has no Blu-ray.
    #[test]
    fn the_dialog_lists_chooses_and_imports_a_playlist() {
        use super::{BlurayDraft, Row};
        use crate::i18n::{tl, tlf};
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = crate::DiscCraftApp::new(&ctx);
        let missing =
            std::env::temp_dir().join(format!("disccraft-no-bluray-{}", std::process::id()));
        let row = |playlist: u32, seconds: f64, problem: Option<&str>| Row {
            playlist,
            seconds,
            chapters: 3,
            clips: 1,
            audio: "jpn LPCM".to_owned(),
            problem: problem.map(str::to_owned),
        };
        app.bluray_dialog = Some(BlurayDraft {
            path: missing.to_string_lossy().into_owned(),
            title: Some("Disc Title".to_owned()),
            rows: vec![
                row(1, 7_200.0, None),
                row(2, 30.0, None),
                row(3, 600.0, Some("truncated at byte 12")),
            ],
            chosen: Some(1),
            show_short: false,
            with_menu: true,
        });
        let time = std::cell::Cell::new(0.0);
        let frame = |app: &mut crate::DiscCraftApp, events: Vec<egui::Event>| {
            time.set(time.get() + 0.1);
            let input = egui::RawInput {
                events,
                time: Some(time.get()),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 900.0),
                )),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.bluray_import_window(ui));
            output.textures_delta.clear();
            let mut painted = Vec::new();
            output
                .shapes
                .iter()
                .for_each(|clipped| texts(&clipped.shape, &mut painted));
            painted
        };
        let press = |at: egui::Pos2, pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let click = |app: &mut crate::DiscCraftApp, shown: &[(String, egui::Rect)], text: &str| {
            let at = shown
                .iter()
                .find(|(painted, _)| painted == text)
                .map(|(_, rect)| rect.center());
            assert!(at.is_some(), "no {text} in {shown:?}");
            let at = at.unwrap_or_default();
            let _ = frame(app, vec![egui::Event::PointerMoved(at), press(at, true)]);
            let _ = frame(app, vec![press(at, false)]);
            frame(app, Vec::new())
        };
        let _ = frame(&mut app, Vec::new());
        let shown = frame(&mut app, Vec::new());
        let has = |shown: &[(String, egui::Rect)], text: &str| {
            shown.iter().any(|(painted, _)| painted == text)
        };
        assert!(has(&shown, "Disc Title"), "{shown:?}");
        assert!(has(&shown, "00001") && has(&shown, "00003"), "{shown:?}");
        assert!(has(&shown, "truncated at byte 12"), "{shown:?}");
        assert!(
            !has(&shown, "00002"),
            "the short playlist is hidden: {shown:?}"
        );
        let shown = click(
            &mut app,
            &shown,
            tl!("Show playlists shorter than a minute"),
        );
        assert!(has(&shown, "00002"), "{shown:?}");
        let shown = click(&mut app, &shown, "00002");
        assert_eq!(
            app.bluray_dialog.as_ref().and_then(|draft| draft.chosen),
            Some(2)
        );
        let _ = click(&mut app, &shown, tl!("Import"));
        assert!(app.bluray_dialog.is_none());
        // The status says why (the words around the reason, in whichever language).
        let said = tlf!("The disc's menu was not made: {reason}", reason = "\u{1}");
        for part in said
            .split('\u{1}')
            .map(str::trim)
            .filter(|part| !part.is_empty())
        {
            assert!(app.status.contains(part), "{part:?} in {}", app.status);
        }
    }

    /// M6.615: the subtitle streams are taken out on a thread of their own; one that cannot be taken out is named in
    /// the status bar when they are all done, and the thread's state is let go.
    #[test]
    fn a_subtitle_stream_not_taken_out_is_named() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = crate::DiscCraftApp::new(&ctx);
        app.status = "Imported.".to_owned();
        app.take_subtitles_later(&json!({ "subtitleJobs": [{ "name": "jpn PG" }] }));
        assert!(app.bluray_subtitles.is_some());
        let started = std::time::Instant::now();
        while app.bluray_subtitles.is_some()
            && started.elapsed() < std::time::Duration::from_secs(30)
        {
            app.poll_bluray_subtitles(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(app.bluray_subtitles.is_none(), "{}", app.status);
        assert!(app.status.starts_with("Imported."), "{}", app.status);
        assert!(app.status.contains("jpn PG"), "{}", app.status);
        // No jobs: nothing starts.
        app.take_subtitles_later(&json!({ "subtitleJobs": [] }));
        assert!(app.bluray_subtitles.is_none());
    }
}
