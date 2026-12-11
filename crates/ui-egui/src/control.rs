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
//!   whether the timeline viewer plays (`playing`, M6.711: what a real Space did, seen from outside).
//! - `command` (or the Craft apps' `engine.execute`) `{command, params}`: an engine command, as `disccraft-cli exec`
//!   and the headless MCP run it, but on the window's project (undoable there, and the window shows the change).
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
}

impl Control {
    /// Where it listens.
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.listening.addr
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
        while let Some(request) = control.channel.next_request() {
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
            }))),
            "command" | "engine.execute" => now(self.control_command(params)),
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
        let value = self.run_command_for(&id, command_params)?;
        if id.starts_with("file.") {
            // Another project, or the same one saved elsewhere: the panels follow it.
            self.reset_state();
            self.preload_viewers();
            // A project made or opened over the channel takes the start screen's place, as one opened from it does.
            self.welcome = crate::welcome::Welcome::default();
        }
        Ok(value)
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
        let deadline = Instant::now() + Duration::from_secs(30);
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
        let deadline = Instant::now() + Duration::from_secs(30);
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
        let deadline = Instant::now() + Duration::from_secs(30);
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

    /// The window's picture goes out as a PNG.
    #[test]
    fn the_windows_picture_is_a_png() {
        let image = egui::ColorImage::new([3, 2], vec![egui::Color32::RED; 6]);
        let png = crate::doc_capture::png_of(&image, None).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    }
}
