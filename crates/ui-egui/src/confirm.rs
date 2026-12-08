//! 未保存の変更の確認ダイアログ（Encore と同じ はい / いいえ / キャンセル。[docs/ui-parity.md](../../../docs/ui-parity.md) §3.5）。
//!
//! プロジェクトを捨てる操作（閉じる、終了、別のプロジェクトを開く、新規作成）の前に、未保存の変更が
//! あれば「変更を保存しますか？」を出す。はい = 保存してから続行（保存をやめたら中止）、いいえ = 保存せずに
//! 続行、キャンセル = 中止。ウィンドウの × も同じ確認を通す。

use crate::DiscCraftApp;
use crate::i18n::{tl, tlf};
use crate::new_project::NewProjectForm;

use craft_ui::sections::DialogRole;
use egui::Context;
use std::path::PathBuf;

/// 確認のあとに実行する操作。
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PendingAction {
    /// プロジェクトを閉じて、ようこそ画面に戻る。
    CloseProject,
    /// アプリケーションを終了する。
    Exit,
    /// 「プロジェクトを開く…」のファイルダイアログを出す。
    OpenProject,
    /// 最近使ったプロジェクトを開く。
    OpenRecent(PathBuf),
    /// 新規プロジェクトダイアログの結果で作り直す。
    NewProject(Box<NewProjectForm>),
}

impl DiscCraftApp {
    /// 未保存の変更があれば確認を出してから、なければすぐ `action` を実行する。
    ///
    /// M6.688: while a disc is being written nothing ends the project or DiscCraft (as the window's ×: File ▸ Exit
    /// went around it). While a build, Transcode Now or Render of the project runs, closing, opening or making a
    /// project asks first whether to stop it ([`Self::show_stop_prompt`]); it went on in the background for a
    /// project no longer open. Exit is as the window's ×: a build that is cut short leaves nothing that looks done
    /// (M6.684).
    pub(crate) fn confirm_or_run(&mut self, ctx: &Context, action: PendingAction) {
        if self.disc.is_writing() {
            self.status =
                tl!("A disc is being written. Stop it or wait for it to finish first.").to_owned();
            return;
        }
        if action != PendingAction::Exit && self.jobs_running() {
            self.stop_prompt = Some(action);
            return;
        }
        if self.session.dirty {
            self.pending_action = Some(action);
        } else {
            self.run_pending(ctx, action);
        }
    }

    /// 確認ダイアログを描く（保留中の操作があるときだけ）。
    pub(crate) fn show_confirm(&mut self, ui: &mut egui::Ui) {
        if self.pending_action.is_none() {
            return;
        }

        let name = self
            .session
            .path
            .as_deref()
            .and_then(|path| path.file_name())
            .map_or_else(
                || tl!("Untitled").to_owned(),
                |name| name.to_string_lossy().into_owned(),
            );

        // M9.90: the Craft dialog's footer puts Yes (the default), No and Cancel in the platform's order.
        let answer = crate::widgets::dialog("confirm_save", "DiscCraft")
            .button(tl!("Yes"), DialogRole::Accept)
            .button(tl!("No"), DialogRole::Alternate)
            .button(tl!("Cancel"), DialogRole::Cancel)
            .show(ui, |ui| {
                ui.set_width(360.0);
                ui.label(tlf!("Save changes to {name}?", name = name));
            });
        let choice = match answer {
            crate::widgets::DialogAnswer::Open => return,
            crate::widgets::DialogAnswer::Picked(0) => Choice::Save,
            crate::widgets::DialogAnswer::Picked(1) => Choice::Discard,
            crate::widgets::DialogAnswer::Picked(_) | crate::widgets::DialogAnswer::Closed => {
                Choice::Cancel
            }
        };
        let ctx = &ui.ctx().clone();

        match choice {
            Choice::Cancel => self.pending_action = None,
            Choice::Discard => {
                if let Some(action) = self.pending_action.take() {
                    self.run_pending(ctx, action);
                }
            }
            Choice::Save if self.session.path.is_none() => {
                // The Save dialog answers on a later frame; the close or exit goes on once it is saved (M9.64).
                let after = self.pending_action.take();
                self.save_project_then(false, after);
            }
            Choice::Save => {
                self.save_project(false);
                if self.session.dirty {
                    // 保存できなかった（名前を付けて保存をやめた など）。操作も中止する。
                    self.pending_action = None;
                } else if let Some(action) = self.pending_action.take() {
                    self.run_pending(ctx, action);
                }
            }
        }
    }

    /// Whether a build, Transcode Now or Render runs.
    fn jobs_running(&self) -> bool {
        self.build_job.is_running() || self.transcode_job.is_running()
    }

    /// M6.688: the question before closing, opening or making a project while a job of this one runs: Stop stops
    /// it and the action follows once it has ended ([`Self::resume_after_stop`]); Cancel keeps both as they are.
    pub(crate) fn show_stop_prompt(&mut self, ui: &mut egui::Ui) {
        if self.stop_prompt.is_none() {
            return;
        }
        let answer = crate::widgets::dialog("confirm_stop_jobs", "DiscCraft")
            .button(tl!("Stop"), DialogRole::Accept)
            .button(tl!("Cancel"), DialogRole::Cancel)
            .show(ui, |ui| {
                ui.set_width(360.0);
                ui.label(tl!(
                    "A build or a transcode of this project is running. Stop it?"
                ));
            });
        match answer {
            crate::widgets::DialogAnswer::Open => {}
            crate::widgets::DialogAnswer::Picked(0) => {
                if let Some(action) = self.stop_prompt.take() {
                    self.stop_jobs();
                    self.after_stop = Some(action);
                }
            }
            crate::widgets::DialogAnswer::Picked(_) | crate::widgets::DialogAnswer::Closed => {
                self.stop_prompt = None;
            }
        }
    }

    /// Asks the running build, Transcode Now or Render to stop (as the Progress panel's Stop).
    fn stop_jobs(&mut self) {
        if self.build_job.on_thread() || self.transcode_job.on_thread() {
            disccraft_build::request_stop();
        }
        if self.build_job.is_running() {
            self.build_job.cancelling = true;
        }
        if self.transcode_job.is_running() {
            self.transcode_job.cancelling = true;
        }
        self.status = tl!("Stopping…").to_owned();
    }

    /// M6.688: runs the close, open or new project that waited for the job it stopped, once the job has ended
    /// (asking about unsaved changes then, as always). Every pass.
    pub(crate) fn resume_after_stop(&mut self, ctx: &Context) {
        if self.after_stop.is_none() {
            return;
        }
        if self.jobs_running() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        if let Some(action) = self.after_stop.take() {
            self.confirm_or_run(ctx, action);
        }
    }

    /// 保留していた操作を実行する。
    pub(crate) fn run_pending(&mut self, ctx: &Context, action: PendingAction) {
        match action {
            PendingAction::CloseProject => self.close_project(),
            PendingAction::Exit => {
                // M6.688: not over a disc being written (the answer to Save may come after it began).
                if self.disc.is_writing() {
                    self.status =
                        tl!("A disc is being written. Stop it or wait for it to finish first.")
                            .to_owned();
                    return;
                }
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            PendingAction::OpenProject => self.open_project(),
            PendingAction::OpenRecent(path) => {
                if let Err(error) = self.open_path(&path) {
                    self.status = error;
                }
            }
            PendingAction::NewProject(form) => self.apply_new_project(&form),
        }
    }

    /// ウィンドウの ×（Alt+F4）で閉じてよいか（M9.54: UI のランタイムの閉じる道筋から、`logic` で聞かれる）。確認済み
    /// なら閉じる。ディスクの書き込み中は閉じない（M9.35: 書きかけのディスクは使えない）。保存していない変更があれば
    /// 閉じずに確認ダイアログに回す。
    pub fn close_decision(&mut self) -> craft_ui::shell::embed::CloseDecision {
        use craft_ui::shell::embed::CloseDecision;
        if self.allow_close {
            // M9.71: DiscCraft quits; the autosaved copy goes (a crash leaves it for the next start).
            self.recovery_exiting();
            return CloseDecision::Close;
        }
        if self.disc.is_writing() {
            self.status = crate::i18n::tl!(
                "A disc is being written. Stop it or wait for it to finish first."
            )
            .to_owned();
            return CloseDecision::Hold;
        }
        if self.session.dirty {
            self.pending_action = Some(PendingAction::Exit);
            return CloseDecision::Hold;
        }
        self.recovery_exiting();
        CloseDecision::Close
    }
}

/// ダイアログのボタン。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    /// 保存してから続行。
    Save,
    /// 保存せずに続行。
    Discard,
    /// 中止。
    Cancel,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::PendingAction;
    use crate::i18n::{tl, tlf};
    use crate::ui_test::Window;
    use craft_dialogs::{Answer, Request};
    use craft_ui::shell::embed::CloseDecision;
    use disccraft_test_support::TempDir;
    use serde_json::json;
    use std::path::Path;

    /// A folder of its own for test `name`, removed with the value (M6.629).
    fn folder(name: &str) -> TempDir {
        TempDir::new(&format!("confirm-{name}")).unwrap()
    }

    /// A window with an unsaved change (a timeline made), its project saved at `path` first when given.
    fn changed(path: Option<&Path>) -> Window {
        let mut window = Window::new();
        if let Some(path) = path {
            let _ = window.run("file.saveAs", json!({ "path": path }));
        }
        let _ = window.run("timeline.create", json!({ "name": "Changed" }));
        assert!(window.app.session.dirty);
        window
    }

    /// Asks before `action` and shows the question.
    fn ask(window: &mut Window, action: PendingAction, name: &str) {
        let ctx = window.ctx.clone();
        window.app.confirm_or_run(&ctx, action);
        let _ = window.settle();
        let question = tlf!("Save changes to {name}?", name = name);
        assert!(window.shows(&question), "{question}: {:?}", window.shown);
    }

    /// M6.618: No closes the project without saving it; Cancel keeps it as it is.
    #[test]
    fn no_closes_without_saving_and_cancel_keeps_the_project() {
        let mut window = changed(None);
        ask(&mut window, PendingAction::CloseProject, tl!("Untitled"));
        let _ = window.click(tl!("Cancel"));
        assert!(window.app.pending_action.is_none());
        assert!(window.app.session.dirty);
        assert_eq!(window.app.session.project.timelines.len(), 1);

        ask(&mut window, PendingAction::CloseProject, tl!("Untitled"));
        let _ = window.click(tl!("No"));
        assert!(window.app.pending_action.is_none());
        assert!(!window.app.session.dirty);
        assert!(window.app.session.project.timelines.is_empty());
    }

    /// M6.618: Yes saves a saved project where it is, then closes it.
    #[test]
    fn yes_saves_then_closes() {
        let dir = folder("yes");
        let path = dir.join("Kept.dcproj");
        let mut window = changed(Some(&path));
        ask(&mut window, PendingAction::CloseProject, "Kept.dcproj");
        let _ = window.click(tl!("Yes"));
        assert!(window.app.pending_action.is_none());
        assert!(window.app.session.project.timelines.is_empty(), "closed");
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("Changed"), "the change was saved");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// M6.618: Yes on a project never saved asks where (the Save dialog answers on a later pass), saves there, then
    /// goes on; with the Save dialog cancelled, nothing is closed.
    #[test]
    fn yes_on_a_new_project_asks_where_then_goes_on() {
        let dir = folder("new");
        let path = dir.join("Asked.dcproj");
        let mut window = changed(None);
        window.answer_dialogs(|_request: &Request| Answer::Cancelled);
        ask(&mut window, PendingAction::CloseProject, tl!("Untitled"));
        let _ = window.click(tl!("Yes"));
        let _ = window.settle();
        assert!(
            window.app.session.dirty,
            "the Save dialog was cancelled: nothing closed"
        );
        assert_eq!(window.app.session.project.timelines.len(), 1);

        let answer = path.clone();
        window.answer_dialogs(move |_request: &Request| Answer::Saved {
            path: answer.clone(),
            filter: None,
        });
        ask(&mut window, PendingAction::CloseProject, tl!("Untitled"));
        let _ = window.click(tl!("Yes"));
        let _ = window.settle();
        assert!(path.is_file(), "saved where the dialog said");
        assert!(
            window.app.session.project.timelines.is_empty(),
            "closed once saved"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// M6.618: the window's ×: a clean project closes at once; a changed one is held and asks (No lets it close);
    /// once allowed it closes.
    #[test]
    fn the_windows_close_asks_about_changes() {
        let mut clean = Window::new();
        assert!(matches!(clean.app.close_decision(), CloseDecision::Close));

        let mut window = changed(None);
        assert!(matches!(window.app.close_decision(), CloseDecision::Hold));
        assert_eq!(window.app.pending_action, Some(PendingAction::Exit));
        let _ = window.settle();
        let _ = window.click(tl!("No"));
        assert!(window.app.allow_close, "No lets the window close");
        assert!(matches!(window.app.close_decision(), CloseDecision::Close));
    }

    /// M6.618: a recent project that is gone says so in the status bar (with nothing to save, at once).
    #[test]
    fn a_recent_project_that_is_gone_says_so() {
        let mut window = Window::new();
        // The folder goes with the value at the end of the line: the project is gone.
        let gone = folder("gone").join("Gone.dcproj");
        let ctx = window.ctx.clone();
        window
            .app
            .confirm_or_run(&ctx, PendingAction::OpenRecent(gone.clone()));
        assert!(window.app.pending_action.is_none());
        assert!(!window.app.status.is_empty(), "the status says why");
    }

    /// M6.688: closing the project while Transcode Now runs asks first (it closed at once, and the job went on for
    /// a project no longer open). Cancel keeps both; Stop asks the job to stop, and the project closes once it has
    /// ended. Exit is as the window's ×.
    #[test]
    fn closing_the_project_stops_its_job_first() {
        let mut window = Window::new();
        let _ = window.run("timeline.create", json!({ "name": "Kept" }));
        window.app.session.dirty = false;
        window.app.transcode_job.begin();
        let ctx = window.ctx.clone();
        let question = tl!("A build or a transcode of this project is running. Stop it?");

        window.app.confirm_or_run(&ctx, PendingAction::CloseProject);
        let _ = window.settle();
        assert!(window.shows(question), "{:?}", window.shown);
        let _ = window.click(tl!("Cancel"));
        assert!(window.app.stop_prompt.is_none() && window.app.after_stop.is_none());
        assert!(window.app.transcode_job.is_running());
        assert_eq!(window.app.session.project.timelines.len(), 1);

        window.app.confirm_or_run(&ctx, PendingAction::CloseProject);
        let _ = window.settle();
        let _ = window.click(tl!("Stop"));
        assert!(
            window.app.transcode_job.cancelling,
            "the job is asked to stop"
        );
        assert_eq!(window.app.after_stop, Some(PendingAction::CloseProject));
        let _ = window.settle();
        assert_eq!(
            window.app.session.project.timelines.len(),
            1,
            "the project waits for the job to end"
        );
        window.app.transcode_job.finish(Err("stopped".to_owned()));
        let _ = window.settle();
        assert!(window.app.after_stop.is_none());
        assert!(
            window.app.session.project.timelines.is_empty(),
            "then it closes"
        );

        // Exit does not ask: as the window's ×.
        window.app.transcode_job.begin();
        window.app.confirm_or_run(&ctx, PendingAction::Exit);
        assert!(window.app.stop_prompt.is_none());
        assert!(window.app.allow_close);
    }
}
