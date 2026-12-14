//! The running application's control channel (M9.74, M9.82): `disccraft --control <PORT>` lets MCP clients
//! (`disccraft-cli mcp --bridge`), tests and scripts drive the open window, on the control channel the Craft apps
//! share (craft-libs' craft-automation: its loopback server and sign-in, its UI-thread channel and its synthetic
//! input).
//!
//! The server listens on 127.0.0.1 only, and only when `DISCCRAFT_CONTROL_TOKEN` holds a 64-hex-character session
//! token, which a client gives when it connects (craft-automation's `ControlClient`). Requests are JSON objects, one
//! per line; each is queued to the UI thread, which runs it on the next pass against the session the window shows,
//! and the reply goes back on the same connection.
//!
//! Methods (`params` an object):
//! - `ping`: `{app, version}`.
//! - `status`: the project's file, whether it has unsaved changes, the status bar's text, the interface language,
//!   whether the timeline viewer plays (`playing`, M6.711: what a real Space did, seen from outside), and what runs
//!   (`job`: `build`, `writing`, `transcode` or null).
//! - `command` (or the Craft apps' `engine.execute`) `{command, params}`: an engine command, as `disccraft-cli exec`
//!   and the headless MCP run it, but on the window's project (undoable there, and the window shows the change). What
//!   the window's own menus would not do now is refused (M6.965): a change while a build or a disc writing runs,
//!   another project while a transcode runs or over unsaved changes (`discardChanges` drops them).
//! - `inspect`: `project.inspect` and `project.check` of the window's project.
//! - `screenshot`: the main window as a PNG (`{png: base64, width, height}`).
//! - `ui.click`, `ui.move`, `ui.drag`, `ui.wheel`, `ui.key`, `ui.release`, `ui.type`, `ui.focus`, `ui.drop`: input as
//!   the Craft apps take it (craft-automation's synthetic input, screen points); the reply comes once the window
//!   has handled it.
//! - DiscCraft's own (M9.82): `ui.select` `{kind, id}` (a project item, as the Project panel selects it), `ui.show`
//!   `{panel}` (a panel to the front), `ui.action` `{action}` (a menu command, by its name in the code),
//!   `ui.preview` (`preview.open`'s parameters: the Project Preview opens there), `ui.remote` `{key}` (a key of the
//!   Project Preview's remote: Up, Down, Left, Right, Enter, Title, Menu, Popup, Next, Previous) and
//!   `ui.closePreview`.
//!
//! A reply is `{"ok": true, "result": …}` or `{"ok": false, "error": "…"}`.

use crate::i18n::tlf;
use craft_automation::control::{ControlChannel, ControlRequest, Reply};
use craft_automation::server::Listening;
use craft_ui::runtime::windows::WindowHost;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The environment variable that holds the session token (64 hexadecimal characters). An environment variable shares
/// it with the owner's bridge process without putting it on a command line or in a file.
pub const TOKEN_VAR: &str = "DISCCRAFT_CONTROL_TOKEN";

/// How long a screenshot waits for the window's picture.
const SCREENSHOT_WAIT: Duration = Duration::from_secs(10);

/// The window's picture as it arrives: PNG bytes and the size, or why there is none.
type Picture = Arc<Mutex<Option<Result<(Vec<u8>, [usize; 2]), String>>>>;

/// The running control channel: the server, the requests it queued for the window, and the screenshots waiting for
/// the window's picture.
pub struct Control {
    channel: ControlChannel,
    listening: Listening,
    shots: Vec<PendingShot>,
    /// Requests seen while the window was hidden, for its next pass ([`Self::waits`]).
    seen: Vec<ControlRequest>,
}

impl Control {
    /// Where it listens.
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.listening.addr
    }

    /// Whether something waits for a pass of the window: a request, or what an earlier one began.
    pub(crate) fn waits(&mut self) -> bool {
        while let Some(request) = self.channel.next_request() {
            self.seen.push(request);
        }
        !self.seen.is_empty() || !self.shots.is_empty() || self.channel.waiting() > 0
    }
}

/// A screenshot asked for: the request, and where the window's picture arrives.
struct PendingShot {
    request: ControlRequest,
    picture: Picture,
    asked: Instant,
}

impl PendingShot {
    /// Answers the request once the picture is there (or the wait is over); gives it back while it is still due.
    fn settle(self, channel: &mut ControlChannel) -> Option<Self> {
        let arrived = self.picture.lock().ok().and_then(|mut slot| slot.take());
        let reply = match arrived {
            Some(Ok((png, [width, height]))) => Ok(json!({
                "png": craft_mcp_server::base64(&png),
                "width": width,
                "height": height,
            })),
            Some(Err(failure)) => Err(failure),
            None if self.asked.elapsed() > SCREENSHOT_WAIT => {
                Err("the window's picture did not come in time".to_owned())
            }
            None => return Some(self),
        };
        channel.settle(self.request, Reply::from_result(reply), None, 0.0);
        None
    }
}

/// What a request gets: a reply (now, or once the input it queued is handled), or the window's picture later.
enum Answer {
    Now(Reply),
    Picture(Picture),
}

impl crate::app::DiscCraftApp {
    /// Starts the control channel on 127.0.0.1:`port` with the token in [`TOKEN_VAR`] (`disccraft --control <PORT>`)
    /// and returns where it listens.
    ///
    /// # Errors
    /// Without a valid token, or when the port cannot be had.
    pub fn start_control(&mut self, ctx: &egui::Context, port: u16) -> Result<SocketAddr, String> {
        let token = std::env::var(TOKEN_VAR).ok();
        let started = start(ctx, port, token.as_deref()).inspect_err(|failure| {
            crate::help::log(&format!("no control channel: {failure}"));
            self.status = tlf!("No control channel: {error}", error = failure);
        })?;
        let address = started.address();
        crate::help::log(&format!("control channel on {address}"));
        self.control = Some(started);
        Ok(address)
    }

    /// Every pass, before the panels: runs the requests that came in.
    pub(crate) fn serve_control(&mut self, ui: &mut egui::Ui) {
        let Some(mut control) = self.control.take() else {
            return;
        };
        let _ = control.waits();
        for request in std::mem::take(&mut control.seen) {
            match self.control_answer(ui, &request) {
                Answer::Now(reply) => control.channel.settle(request, reply, None, 0.0),
                Answer::Picture(picture) => control.shots.push(PendingShot {
                    request,
                    picture,
                    asked: Instant::now(),
                }),
            }
        }
        self.control = Some(control);
    }

    /// Every pass, at its end: answers the input the requests queued once the window has handled it (the input
    /// this pass carried counts as handled), and the screenshots whose picture is in.
    pub(crate) fn finish_control(&mut self, ctx: &egui::Context) {
        let Some(control) = self.control.as_mut() else {
            return;
        };
        let host = WindowHost::of(ctx);
        control.channel.poll_input(&host);
        let shots = std::mem::take(&mut control.shots);
        control.shots = shots
            .into_iter()
            .filter_map(|shot| shot.settle(&mut control.channel))
            .collect();
        if control.channel.waiting() > 0 || !control.shots.is_empty() {
            // The picture, or the queued input, comes with a later pass.
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    /// One request, run on the window's project.
    fn control_answer(&mut self, ui: &mut egui::Ui, request: &ControlRequest) -> Answer {
        let ctx = ui.ctx().clone();
        let params = &request.params;
        let now = |result: Result<Value, String>| Answer::Now(Reply::from_result(result));
        match request.method.as_str() {
            "ping" => now(Ok(
                json!({ "app": "DiscCraft", "version": crate::help::version_text() }),
            )),
            "status" => now(Ok(json!({
                "project": self.session.path.as_ref().map(|path| path.to_string_lossy().into_owned()),
                "unsaved": self.session.dirty,
                "status": self.status,
                "language": self.language.code(),
                "playing": self.is_playing(),
                "job": self.running_job(),
            }))),
            // (A command that builds may take hours: M6.1092.)
            "command" | "engine.execute" => now(disccraft_platform::awake_during(|| {
                self.control_command(params)
            })),
            "inspect" => {
                // M6.694: the check reads the documents it needs, waiting for them (as a command does).
                let _wait = disccraft_photo::NoWait::begin(false);
                let inspect = self.session.execute("project.inspect", &Value::Null);
                let check = self.session.execute("project.check", &Value::Null);
                now(inspect.and_then(|inspect| {
                    check.map(|check| json!({ "inspect": inspect, "check": check }))
                }))
            }
            "screenshot" => Answer::Picture(screenshot(&ctx)),
            method if method.starts_with("ui.") => {
                if let Some(queued) = craft_automation::synthetic::input_method(
                    method,
                    params,
                    &WindowHost::of(&ctx),
                    egui::ViewportId::ROOT,
                    &|_, _| None,
                ) {
                    return match queued {
                        Ok(()) => Answer::Now(Reply::AfterInput),
                        Err(failure) => now(Err(failure)),
                    };
                }
                now(self.control_window(ui, method, params))
            }
            other => now(Err(format!(
                "unknown method `{other}` (ping, status, command, inspect, screenshot, ui.*)"
            ))),
        }
    }

    /// `command`: an engine command on the window's project.
    fn control_command(&mut self, params: &Value) -> Result<Value, String> {
        let id = params
            .get("command")
            .and_then(Value::as_str)
            .ok_or_else(|| "command: a string `command` is required".to_owned())?
            .to_owned();
        let command_params = params.get("params").cloned().unwrap_or(Value::Null);
        if let Some(why) = self.held_command(&id, &command_params) {
            return Err(format!("{id}: {why}"));
        }
        match (id.as_str(), command_params.get("path")) {
            ("file.open", Some(Value::String(path))) => {
                // As File ▸ Open opens it: the files not found are told, and it is the latest of the recent projects.
                self.open_path(std::path::Path::new(path))
                    .map_err(|error| format!("file.open: {error}"))?;
                Ok(json!({ "path": path }))
            }
            ("file.save" | "file.saveAs", _) => {
                // As File ▸ Save: the panels stay as they are, and a new project takes its transcodes along.
                let unsaved_cache = self.unsaved_cache();
                let value = self.run_command_for(&id, command_params)?;
                self.adopt_cache(unsaved_cache);
                if let Some(path) = self.session.path.clone() {
                    self.remember(&path);
                }
                Ok(value)
            }
            ("file.new", _) => {
                let value = self.run_command_for(&id, command_params)?;
                self.reset_state();
                self.preload_viewers();
                // A project made over the channel takes the start screen's place, as one made from it does.
                self.welcome = crate::welcome::Welcome::default();
                Ok(value)
            }
            _ => self.run_command_for(&id, command_params),
        }
    }

    /// What runs now, for `status`.
    fn running_job(&self) -> Option<&'static str> {
        if self.disc.is_writing() {
            Some("writing")
        } else if self.build_job.is_running() {
            Some("build")
        } else if self.transcode_job.is_running() {
            Some("transcode")
        } else {
            None
        }
    }

    /// Why a command of the channel is not run now; `None` when it is. M6.965: as the window itself goes. While a
    /// build runs or a disc is written, the Build Progress dialog keeps everything from being changed; while
    /// Transcode Now or Render runs, no other project, build or transcode begins; and another project asks about
    /// unsaved changes first, which nobody answers here: the caller saves them, or gives `discardChanges`.
    fn held_command(&self, id: &str, params: &Value) -> Option<String> {
        let replaces = matches!(id, "file.new" | "file.open");
        let converts = matches!(id, "build.start" | "build.transcode" | "build.revert");
        let changes = disccraft_engine::find_command(id).is_some_and(|spec| spec.journal)
            || id.starts_with("edit.")
            || id.starts_with("file.")
            // Written into the media file, which the build reads.
            || id == "asset.setMetadata";
        match self.running_job() {
            Some(job @ ("build" | "writing")) if changes || converts => {
                let what = if job == "build" {
                    "a build is running"
                } else {
                    "a disc is being written"
                };
                return Some(format!(
                    "{what} in the window, so the project cannot be changed now; wait until `status` says `job` is \
                     null"
                ));
            }
            Some("transcode") if replaces || converts => {
                return Some(
                    "a transcode of this project is running in the window; wait until `status` says `job` is null"
                        .to_owned(),
                );
            }
            _ => {}
        }
        let discards = params.get("discardChanges") == Some(&Value::Bool(true));
        (replaces && self.session.dirty && !discards).then(|| {
            "the project in the window has unsaved changes; save them first (file.save, or file.saveAs with a \
             path), or give \"discardChanges\": true to lose them"
                .to_owned()
        })
    }

    /// DiscCraft's own window methods (M9.82), as the manual's capture script takes the same steps.
    fn control_window(
        &mut self,
        ui: &mut egui::Ui,
        method: &str,
        params: &Value,
    ) -> Result<Value, String> {
        let text = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{method}: a string `{key}` is required"))
        };
        match method {
            "ui.select" => {
                let kind = text("kind")?;
                let id = params.get("id").and_then(Value::as_u64).unwrap_or(0);
                let chosen = crate::doc_capture::selection(kind, id)
                    .ok_or_else(|| format!("ui.select: no item kind `{kind}`"))?;
                self.select(chosen);
            }
            "ui.show" => {
                let name = text("panel")?;
                let panel = crate::workspace::Panel::ALL
                    .into_iter()
                    .find(|panel| format!("{panel:?}") == name)
                    .ok_or_else(|| format!("ui.show: no panel `{name}`"))?;
                self.show_panel(panel);
            }
            // M6.965: under the Build Progress dialog, the window's menus cannot be used.
            "ui.action" | "ui.preview" if self.job_running() => {
                return Err(format!(
                    "{method}: a build or a disc writing is running in the window; wait until `status` says `job` is \
                     null"
                ));
            }
            "ui.action" => {
                let name = text("action")?;
                let action = crate::actions::Action::ALL
                    .into_iter()
                    .find(|action| format!("{action:?}") == name)
                    .ok_or_else(|| format!("ui.action: no action `{name}`"))?;
                self.run_action(ui, action);
            }
            "ui.preview" => {
                self.open_project_preview(params.clone());
                if self.project_preview.is_none() {
                    // Why it did not open, as the status bar says it.
                    return Err(format!("ui.preview: {}", self.status));
                }
            }
            "ui.remote" => {
                let name = text("key")?;
                // `None`: the chapter buttons, Next and Previous.
                let key = match name {
                    "Next" | "Previous" => None,
                    _ => Some(
                        crate::doc_capture::remote_key(name)
                            .ok_or_else(|| format!("ui.remote: no remote key `{name}`"))?,
                    ),
                };
                if self.project_preview.is_none() {
                    return Err(
                        "ui.remote: the Project Preview is not open (ui.preview opens it)"
                            .to_owned(),
                    );
                }
                match key {
                    Some(key) => self.send_remote(key),
                    None => self.capture_chapter_key(name == "Next"),
                }
            }
            "ui.closePreview" => self.close_project_preview_window(ui.ctx()),
            other => {
                return Err(format!(
                    "unknown method `{other}` (ui.click, ui.move, ui.drag, ui.wheel, ui.key, ui.release, ui.type, \
                     ui.focus, ui.drop, ui.select, ui.show, ui.action, ui.preview, ui.remote, ui.closePreview)"
                ));
            }
        }
        ui.ctx().request_repaint();
        Ok(json!({}))
    }
}

/// The control channel on 127.0.0.1:`port` (0: a free port) with `token`, waking the window through `ctx`'s host;
/// once the last connection has gone, the server releases what its injected input still holds down.
fn start(ctx: &egui::Context, port: u16, token: Option<&str>) -> Result<Control, String> {
    let Some(token) = token.filter(|token| craft_automation::security::is_hex256(token)) else {
        return Err(format!(
            "{TOKEN_VAR} must hold 64 hexadecimal characters (a random session token)"
        ));
    };
    // The server compares a client's token with its lower-case copy (a client may give it in either case).
    let (requests, listening) =
        craft_automation::server::listen(port, token.to_ascii_lowercase(), WindowHost::of(ctx))
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::AddrInUse {
                    format!("127.0.0.1:{port} is in use by another program; choose a free port")
                } else {
                    format!("127.0.0.1:{port}: {error}")
                }
            })?;
    Ok(Control {
        channel: ControlChannel::new(requests),
        listening,
        shots: Vec::new(),
        seen: Vec::new(),
    })
}

/// Asks the window for its picture; it arrives in the returned slot on a later pass.
fn screenshot(ctx: &egui::Context) -> Picture {
    let picture: Picture = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&picture);
    let callback = egui::ScreenshotCallback::new(move |image: Arc<egui::ColorImage>| {
        let png = crate::doc_capture::png_of(&image, None).map(|png| (png, image.size));
        if let Ok(mut slot) = slot.lock() {
            *slot = Some(png);
        }
    });
    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(callback));
    picture
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::*;
    use craft_automation::client::ControlClient;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn no_server_without_a_valid_token() {
        let ctx = egui::Context::default();
        for token in [None, Some("short"), Some(&*"g".repeat(64))] {
            assert!(start(&ctx, 0, token).is_err(), "{token:?}");
        }
    }

    /// A wrong token is refused, the token in capitals is the same token, and the port is free again once the
    /// channel has gone (M9.94: craft-automation's server).
    #[test]
    fn a_connection_signs_in_with_the_token() {
        let ctx = egui::Context::default();
        let mut app = crate::app::DiscCraftApp::new(&ctx);
        app.control = Some(start(&ctx, 0, Some(TOKEN)).unwrap());
        let address = app.control.as_ref().unwrap().address();
        assert!(ControlClient::connect(address, &TOKEN.replace('0', "f")).is_err());
        let client = std::thread::spawn(move || {
            let mut client = ControlClient::connect(address, &TOKEN.to_ascii_uppercase()).unwrap();
            client.call("ping", json!({}))
        });
        let deadline = Instant::now() + Duration::from_secs(120);
        while !client.is_finished() && Instant::now() < deadline {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.serve_control(ui);
                app.finish_control(ui.ctx());
            });
            output.textures_delta.clear();
            std::thread::sleep(Duration::from_millis(5));
        }
        let pong = client.join().unwrap().unwrap();
        assert_eq!(pong["app"], "DiscCraft");
        app.control = None;
        std::net::TcpListener::bind(address).expect("the port is free once the channel has gone");
    }

    /// Runs `calls` from a client thread against `app`'s channel while the window's passes go on.
    fn exchange(
        app: &mut crate::app::DiscCraftApp,
        ctx: &egui::Context,
        calls: Vec<(&'static str, Value)>,
    ) -> Vec<Result<Value, String>> {
        let address = app.control.as_ref().unwrap().address();
        let client = std::thread::spawn(move || {
            let mut client = ControlClient::connect(address, TOKEN).unwrap();
            calls
                .into_iter()
                .map(|(method, params)| client.call(method, params))
                .collect::<Vec<_>>()
        });
        let deadline = Instant::now() + Duration::from_secs(120);
        while !client.is_finished() && Instant::now() < deadline {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.serve_control(ui);
                app.finish_control(ui.ctx());
            });
            output.textures_delta.clear();
            std::thread::sleep(Duration::from_millis(5));
        }
        client.join().unwrap()
    }

    /// A command on the channel runs on the window's project, undoably, and `status` says the project changed.
    #[test]
    fn a_command_runs_on_the_windows_project() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = crate::app::DiscCraftApp::new(&ctx);
        app.control = Some(start(&ctx, 0, Some(TOKEN)).unwrap());
        let menus = app.session.project.menus.len();
        let replies = exchange(
            &mut app,
            &ctx,
            vec![
                (
                    "command",
                    json!({ "command": "menu.create", "params": { "name": "Main" } }),
                ),
                ("status", json!({})),
                ("command", json!({ "command": "no.such" })),
                ("nothing", json!({})),
                (
                    "engine.execute",
                    json!({ "command": "menu.create", "params": { "name": "B" } }),
                ),
            ],
        );
        assert_eq!(replies.len(), 5, "{replies:?}");
        assert!(replies[0].is_ok(), "{replies:?}");
        assert_eq!(app.session.project.menus.len(), menus + 2);
        assert_eq!(replies[1].as_ref().unwrap()["unsaved"], true);
        assert_eq!(replies[1].as_ref().unwrap()["playing"], false);
        assert!(replies[2].is_err());
        assert!(replies[3].as_ref().unwrap_err().contains("unknown method"));
        // The window's own Undo takes them back.
        assert!(app.run_command("edit.undo", json!({})).is_some());
        assert!(app.run_command("edit.undo", json!({})).is_some());
        assert_eq!(app.session.project.menus.len(), menus);
    }

    /// A project made over the channel takes the start screen's place, as one made from it does; a panel comes to
    /// the front and an item is selected as the window's own steps do it.
    #[test]
    fn the_windows_steps_run_on_the_channel() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = crate::app::DiscCraftApp::new(&ctx);
        assert!(app.welcome.open, "the start screen is up at first");
        app.control = Some(start(&ctx, 0, Some(TOKEN)).unwrap());
        let replies = exchange(
            &mut app,
            &ctx,
            vec![
                (
                    "command",
                    json!({ "command": "file.new", "params": { "kind": "dvd", "standard": "ntsc" } }),
                ),
                (
                    "command",
                    json!({ "command": "menu.create", "params": { "name": "M" } }),
                ),
                ("ui.select", json!({ "kind": "none" })),
                ("ui.show", json!({ "panel": "Flowchart" })),
                ("ui.show", json!({ "panel": "Nowhere" })),
                ("ui.remote", json!({ "key": "Sideways" })),
                ("ui.preview", json!({})),
                ("ui.remote", json!({ "key": "Enter" })),
            ],
        );
        assert!(replies[0].is_ok() && replies[1].is_ok(), "{replies:?}");
        assert!(!app.welcome.open);
        assert!(replies[2].is_ok() && replies[3].is_ok(), "{replies:?}");
        assert!(replies[4].as_ref().unwrap_err().contains("no panel"));
        assert!(replies[5].as_ref().unwrap_err().contains("no remote key"));
        // A disc with no title cannot be previewed: the reply says why, and the remote has nothing to press.
        assert!(
            replies[6].as_ref().unwrap_err().starts_with("ui.preview: "),
            "{replies:?}"
        );
        assert!(replies[7].as_ref().unwrap_err().contains("not open"));
        assert!(app.project_preview.is_none());
    }

    /// The errors of `replies`, `None` for one that was answered.
    fn refusals(replies: &[Result<Value, String>]) -> Vec<Option<&str>> {
        replies
            .iter()
            .map(|reply| reply.as_ref().err().map(String::as_str))
            .collect()
    }

    /// M6.965: another project over the channel does not lose the window's unsaved changes: it is refused until they
    /// are saved or given up. It went through without a word. An opened project is the latest of the recent ones, as
    /// from the menu, and saving keeps the panels as they are.
    #[test]
    fn unsaved_changes_are_not_lost_to_the_channel() {
        let dir = disccraft_test_support::TempDir::new("control-unsaved").unwrap();
        let (kept, other) = (dir.join("Kept.dcproj"), dir.join("Other.dcproj"));
        let mut session = disccraft_engine::Session::new();
        let _ = session.save(Some(&other)).unwrap();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = crate::app::DiscCraftApp::new(&ctx);
        app.control = Some(start(&ctx, 0, Some(TOKEN)).unwrap());
        let command =
            |id: &str, params: Value| ("command", json!({ "command": id, "params": params }));
        let replies = exchange(
            &mut app,
            &ctx,
            vec![
                command("file.new", json!({ "kind": "dvd" })),
                command("menu.create", json!({ "name": "Main" })),
                command("file.open", json!({ "path": &other })),
                command("file.new", json!({})),
            ],
        );
        let refused = refusals(&replies);
        assert_eq!(refused[..2], [None, None], "{replies:?}");
        for why in &refused[2..] {
            let why = why.expect("refused");
            assert!(
                why.contains("unsaved changes") && why.contains("discardChanges"),
                "{why}"
            );
        }
        assert_eq!(app.session.project.menus.len(), 1);
        assert!(app.session.dirty);

        app.build_path = "D:/Discs/Here".to_owned();
        let replies = exchange(
            &mut app,
            &ctx,
            vec![command("file.saveAs", json!({ "path": &kept }))],
        );
        assert_eq!(refusals(&replies), [None]);
        assert_eq!(app.build_path, "D:/Discs/Here", "saving resets nothing");

        let replies = exchange(
            &mut app,
            &ctx,
            vec![
                command("file.open", json!({ "path": &other })),
                command("menu.create", json!({ "name": "Given up" })),
                command(
                    "file.open",
                    json!({ "path": &kept, "discardChanges": true }),
                ),
                command("file.open", json!({ "path": dir.join("Gone.dcproj") })),
                ("status", json!({})),
            ],
        );
        assert_eq!(refusals(&replies)[..3], [None, None, None]);
        assert!(replies[3].is_err(), "{replies:?}");
        assert_eq!(app.session.path.as_deref(), Some(kept.as_path()));
        assert_eq!(app.session.project.menus.len(), 1);
        assert_eq!(app.recent.first(), Some(&kept));
        let status = replies[4].as_ref().unwrap();
        assert_eq!(
            (&status["unsaved"], &status["job"]),
            (&json!(false), &Value::Null)
        );
    }

    /// M6.965: while a build runs the window lets nothing be changed, and neither does the channel; while Transcode
    /// Now runs, only another project, a build and another transcode wait.
    #[test]
    fn the_channel_changes_nothing_under_a_running_build() {
        let dir = disccraft_test_support::TempDir::new("control-build").unwrap();
        let path = dir.join("Project.dcproj");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = crate::app::DiscCraftApp::new(&ctx);
        app.control = Some(start(&ctx, 0, Some(TOKEN)).unwrap());
        assert!(
            app.run_command("menu.create", json!({ "name": "Main" }))
                .is_some()
        );
        let command =
            |id: &str, params: Value| ("command", json!({ "command": id, "params": params }));
        let build = json!({ "output": "folder", "path": dir.join("Out") });
        let replaced = vec![
            command("file.new", json!({ "discardChanges": true })),
            command(
                "file.open",
                json!({ "path": &path, "discardChanges": true }),
            ),
            command("build.start", build.clone()),
            command("build.transcode", build),
        ];
        let mut changed = replaced.clone();
        changed.extend([
            command("menu.create", json!({ "name": "B" })),
            command("edit.undo", json!({})),
            command("file.saveAs", json!({ "path": &path })),
            ("ui.action", json!({ "action": "Undo" })),
            ("ui.preview", json!({})),
        ]);

        app.build_job.begin();
        let refused = changed.len();
        changed.extend([command("menu.list", json!({})), ("status", json!({}))]);
        let replies = exchange(&mut app, &ctx, changed);
        for reply in &replies[..refused] {
            assert!(
                reply.as_ref().unwrap_err().contains("running"),
                "{replies:?}"
            );
        }
        assert_eq!(refusals(&replies[refused..]), [None, None]);
        assert_eq!(replies[refused + 1].as_ref().unwrap()["job"], "build");
        assert_eq!(app.session.project.menus.len(), 1);
        assert!(
            app.build_job.is_running(),
            "the window still follows its build"
        );
        app.build_job.finish(Err("stopped".to_owned()));

        app.transcode_job.begin();
        let refused = replaced.len();
        let mut calls = replaced;
        calls.push(command("menu.create", json!({ "name": "B" })));
        let replies = exchange(&mut app, &ctx, calls);
        for reply in &replies[..refused] {
            assert!(
                reply.as_ref().unwrap_err().contains("running"),
                "{replies:?}"
            );
        }
        assert_eq!(refusals(&replies[refused..]), [None]);
        assert_eq!(app.session.project.menus.len(), 2);
        assert!(!path.exists());
    }

    /// Synthetic input goes through the Craft apps' input methods: a malformed request is refused before anything
    /// is queued.
    #[test]
    fn input_is_the_craft_apps() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = crate::app::DiscCraftApp::new(&ctx);
        app.control = Some(start(&ctx, 0, Some(TOKEN)).unwrap());
        let replies = exchange(
            &mut app,
            &ctx,
            vec![
                ("ui.click", json!({ "x": "left" })),
                ("ui.nothing", json!({})),
            ],
        );
        assert!(replies[0].is_err(), "{replies:?}");
        assert!(replies[1].as_ref().unwrap_err().contains("unknown method"));
    }

    /// Input on the channel reaches the window as a person's does: Ctrl+Z (the platform's command key) runs Edit ▸
    /// Undo, and the reply comes once the window has handled the key.
    #[test]
    fn a_key_on_the_channel_reaches_the_windows_shortcuts() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = crate::app::DiscCraftApp::new(&ctx);
        app.control = Some(start(&ctx, 0, Some(TOKEN)).unwrap());
        let address = app.control.as_ref().unwrap().address();
        let client = std::thread::spawn(move || {
            let mut client = ControlClient::connect(address, TOKEN).unwrap();
            let new =
                json!({ "command": "file.new", "params": { "kind": "dvd", "standard": "ntsc" } });
            let probe = json!({ "command": "menu.create", "params": { "name": "Probe" } });
            [
                client.call("command", new),
                client.call("command", probe),
                client.call("ui.key", json!({ "key": "Z", "command": true })),
            ]
        });
        let has_probe = |app: &crate::app::DiscCraftApp| {
            app.session
                .project
                .menus
                .values()
                .any(|menu| menu.name == "Probe")
        };
        let mut probe_seen = false;
        let deadline = Instant::now() + Duration::from_secs(120);
        // The whole window runs, as the desktop app runs it; a few passes more once the client is done.
        let mut after = 0;
        while after < 5 && Instant::now() < deadline {
            if client.is_finished() {
                after += 1;
            }
            app.framework_input(&ctx);
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| app.ui(ui));
            output.textures_delta.clear();
            probe_seen |= has_probe(&app);
            std::thread::sleep(Duration::from_millis(5));
        }
        let replies = client.join().unwrap();
        assert!(replies.iter().all(Result::is_ok), "{replies:?}");
        assert!(probe_seen, "the menu was made");
        assert!(!has_probe(&app), "Ctrl+Z took the menu back");
    }

    /// M6.998: messages no client of DiscCraft's sends (items that are not there, places past any screen, values of
    /// another type, nested and very long ones): each gets its answer, and the window is drawn after it.
    #[test]
    fn odd_messages_are_answered_and_the_window_goes_on() {
        let mut window = crate::ui_test::Window::new();
        let _ = window.timeline_with_video();
        let _ = window.run("menu.create", json!({ "name": "M" }));
        let ctx = window.ctx.clone();
        window.app.control = Some(start(&ctx, 0, Some(TOKEN)).unwrap());
        let address = window.app.control.as_ref().unwrap().address();
        let odd = [
            json!(null),
            json!(-1),
            json!(1e308),
            json!(u64::MAX),
            json!("\u{202e}\0"),
            json!("x".repeat(100_000)),
            json!([[[[[]]]]]),
            json!({ "a": { "b": [1, "c"] } }),
        ];
        let mut calls: Vec<(&str, Value)> = Vec::new();
        for kind in [
            "asset",
            "timeline",
            "menu",
            "slideshow",
            "playlist",
            "chapterPlaylist",
            "thing",
        ] {
            for id in [0, 1, 99, u64::MAX] {
                calls.push(("ui.select", json!({ "kind": kind, "id": id })));
            }
        }
        for value in &odd {
            for method in ["ui.click", "ui.move", "ui.wheel"] {
                calls.push((method, json!({ "x": value, "y": value, "dy": value })));
            }
            calls.push(("ui.select", json!({ "kind": "menu", "id": value })));
            calls.push(("ui.type", json!({ "text": value })));
            calls.push(("ui.key", json!({ "key": value })));
            calls.push(("ui.drop", json!({ "paths": [value], "x": 10, "y": 10 })));
            calls.push((
                "ui.drag",
                json!({ "from": value, "to": value, "steps": value }),
            ));
            calls.push((
                "ui.preview",
                json!({ "menu": value, "title": value, "timeline": value }),
            ));
            for method in ["ui.preview", "ui.show", "ui.remote", "command", "nothing"] {
                calls.push((method, value.clone()));
            }
            calls.push(("command", json!({ "command": value, "params": value })));
            calls.push((
                "command",
                json!({ "command": "menu.create", "params": value }),
            ));
        }
        let sent = calls.len();
        let client = std::thread::spawn(move || {
            let mut client = ControlClient::connect(address, TOKEN).unwrap();
            calls
                .into_iter()
                .filter(|(method, params)| client.call(method, params.clone()).is_ok())
                .count()
        });
        let deadline = Instant::now() + Duration::from_secs(60);
        while !client.is_finished() && Instant::now() < deadline {
            let _ = window.pass(Vec::new());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(client.is_finished(), "an answer did not come");
        let taken = client.join().unwrap();
        assert!(taken > 0 && taken < sent, "{taken} of {sent}");
        let _ = window.settle();
        assert!(window.shows("M"), "{:?}", window.shown);
    }

    /// The window's picture goes out as a PNG.
    #[test]
    fn the_windows_picture_is_a_png() {
        let image = egui::ColorImage::new([3, 2], vec![egui::Color32::RED; 6]);
        let png = crate::doc_capture::png_of(&image, None).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    }
}
