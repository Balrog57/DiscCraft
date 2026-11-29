//! The running application's control channel (M9.74): `disccraft --control <PORT>` lets MCP clients
//! (`disccraft-cli mcp --bridge`), tests and scripts drive the open window, as FilmCraft's `--control` does.
//!
//! The server listens on 127.0.0.1 only, and only when `DISCCRAFT_CONTROL_TOKEN` holds a 64-hex-character session
//! token: every request must carry it (compared in constant time), and the first request without it closes the
//! connection. Requests are JSON objects, one per line (craft-libs' craft-control-protocol: bounded lines, a line
//! that is not a request gets one error and the connection closes). Each is queued to the UI thread, which runs it
//! on the next pass, against the session the window shows, and the reply goes back on the same connection. At most
//! [`MAX_CONNECTIONS`] are served at once, and an idle one is closed after [`CONNECTION_TIMEOUT`].
//!
//! Methods (`params` an object):
//! - `ping`: `{app, version}`.
//! - `status`: the project's file, whether it has unsaved changes, the status bar's text, the interface language.
//! - `command` `{command, params}`: an engine command, as `disccraft-cli exec` and the headless MCP run it, but on
//!   the window's project (undoable there, and the window shows the change).
//! - `inspect`: `project.inspect` and `project.check` of the window's project.
//! - `screenshot`: the main window as a PNG (`{png: base64, width, height}`).
//!
//! A reply is `{"ok": true, "result": …}` or `{"ok": false, "error": "…"}`.

use crate::i18n::tlf;
use serde_json::{Value, json};
use std::io::Write;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The environment variable that holds the session token (64 hexadecimal characters). An environment variable shares
/// it with the owner's bridge process without putting it on a command line or in a file.
pub const TOKEN_VAR: &str = "DISCCRAFT_CONTROL_TOKEN";

/// The longest request line (16 MiB, as the headless MCP server's): a longer one is refused and the connection closed.
pub(crate) const MAX_LINE: usize = 16 << 20;

/// Connections served at once; a further one gets an error line and is closed.
pub(crate) const MAX_CONNECTIONS: usize = 16;

/// A peer that stops sending or reading gives back its connection after this long.
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(120);

/// How long a request waits for the window to answer it.
const REPLY_WAIT: Duration = Duration::from_secs(60);

/// How long a screenshot waits for the window's picture.
const SCREENSHOT_WAIT: Duration = Duration::from_secs(10);

/// A request for the window, with the way back to the connection that sent it.
pub(crate) struct ControlRequest {
    pub(crate) method: String,
    pub(crate) params: Value,
    reply: Sender<Value>,
}

impl ControlRequest {
    /// Sends the reply back (the connection may have gone meanwhile).
    pub(crate) fn answer(self, reply: Value) {
        let _ = self.reply.send(reply);
    }
}

/// A successful reply.
pub(crate) fn ok(result: Value) -> Value {
    json!({ "ok": true, "result": result })
}

/// A refused or failed request.
pub(crate) fn error(message: impl Into<String>) -> Value {
    json!({ "ok": false, "error": message.into() })
}

/// The running server: its address, and the requests waiting for the window.
pub struct ControlServer {
    requests: Receiver<ControlRequest>,
    address: SocketAddr,
}

impl ControlServer {
    /// Listens on 127.0.0.1:`port` (0: a free port) with `token`; `wake` asks the window for a pass when a request
    /// comes in.
    ///
    /// # Errors
    /// Without a valid token, or when the port cannot be had (in use).
    pub fn start(
        port: u16,
        token: Option<&str>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let Some(token) = token.filter(|token| craft_control_protocol::valid_token(token)) else {
            return Err(format!(
                "{TOKEN_VAR} must hold 64 hexadecimal characters (a random session token)"
            ));
        };
        let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AddrInUse {
                format!("127.0.0.1:{port} is in use by another program; choose a free port")
            } else {
                format!("127.0.0.1:{port}: {error}")
            }
        })?;
        let address = listener.local_addr().map_err(|error| error.to_string())?;
        let (sender, requests) = channel();
        let token = token.to_owned();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        std::thread::Builder::new()
            .name("control-accept".to_owned())
            .spawn(move || accept(&listener, &sender, &token, &wake))
            .map_err(|error| error.to_string())?;
        Ok(Self { requests, address })
    }

    /// Where it listens.
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The next request waiting for the window, if any.
    pub(crate) fn next(&self) -> Option<ControlRequest> {
        self.requests.try_recv().ok()
    }
}

/// Takes connections until the listener fails, each on a thread of its own, at most [`MAX_CONNECTIONS`] at once.
fn accept(
    listener: &TcpListener,
    sender: &Sender<ControlRequest>,
    token: &str,
    wake: &Arc<dyn Fn() + Send + Sync>,
) {
    let open = Arc::new(AtomicUsize::new(0));
    for mut stream in listener.incoming().flatten() {
        if open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            open.fetch_sub(1, Ordering::SeqCst);
            let _ = writeln!(stream, "{}", error("too many control connections"));
            continue;
        }
        let slot = Slot(Arc::clone(&open));
        let sender = sender.clone();
        let token = token.to_owned();
        let wake = Arc::clone(wake);
        let spawned = std::thread::Builder::new()
            .name("control-connection".to_owned())
            .spawn(move || {
                let _slot = slot;
                if let Err(failure) = serve(stream, &sender, &token, &wake) {
                    crate::help::log(&format!("control connection: {failure}"));
                }
            });
        if let Err(failure) = spawned {
            crate::help::log(&format!("control connection not served: {failure}"));
        }
    }
}

/// One counted connection: the count goes down when it is dropped (served, failed, or never started).
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Serves one connection's requests until it closes, sends something that is not a request, or idles too long.
fn serve(
    stream: TcpStream,
    sender: &Sender<ControlRequest>,
    token: &str,
    wake: &Arc<dyn Fn() + Send + Sync>,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(CONNECTION_TIMEOUT))?;
    stream.set_write_timeout(Some(CONNECTION_TIMEOUT))?;
    let read = stream.try_clone()?;
    craft_control_protocol::serve_lines(read, stream, token, MAX_LINE, |method, params| {
        let (reply, answer) = channel();
        sender
            .send(ControlRequest {
                method,
                params,
                reply,
            })
            .ok()?;
        wake();
        Some(
            answer
                .recv_timeout(REPLY_WAIT)
                .unwrap_or_else(|_| error("DiscCraft did not answer in time")),
        )
    });
    Ok(())
}

/// A screenshot asked for: the request, and where the window's picture arrives (as PNG bytes and its size).
pub(crate) struct PendingShot {
    pub(crate) request: ControlRequest,
    pub(crate) picture: Arc<Mutex<Option<Result<(Vec<u8>, [usize; 2]), String>>>>,
    pub(crate) asked: Instant,
}

impl PendingShot {
    /// Answers the request once the picture is there (or the wait is over); gives it back while it is still due.
    pub(crate) fn settle(self) -> Option<Self> {
        let arrived = self.picture.lock().ok().and_then(|mut slot| slot.take());
        match arrived {
            Some(Ok((png, [width, height]))) => {
                self.request.answer(ok(json!({
                    "png": craft_mcp_server::base64(&png),
                    "width": width,
                    "height": height,
                })));
                None
            }
            Some(Err(failure)) => {
                self.request.answer(error(failure));
                None
            }
            None if self.asked.elapsed() > SCREENSHOT_WAIT => {
                self.request
                    .answer(error("the window's picture did not come in time"));
                None
            }
            None => Some(self),
        }
    }
}

impl crate::app::DiscCraftApp {
    /// Starts the control channel on 127.0.0.1:`port` with the token in [`TOKEN_VAR`] (`disccraft --control <PORT>`)
    /// and returns where it listens.
    ///
    /// # Errors
    /// Without a valid token, or when the port cannot be had.
    pub fn start_control(&mut self, ctx: &egui::Context, port: u16) -> Result<SocketAddr, String> {
        let token = std::env::var(TOKEN_VAR).ok();
        let wake = ctx.clone();
        let server = ControlServer::start(port, token.as_deref(), move || wake.request_repaint())
            .inspect_err(|failure| {
            crate::help::log(&format!("no control channel: {failure}"));
            self.status = tlf!("No control channel: {error}", error = failure);
        })?;
        let address = server.address();
        crate::help::log(&format!("control channel on {address}"));
        self.control = Some(server);
        Ok(address)
    }

    /// Every pass: runs the requests that came in, and answers the screenshots whose picture is in.
    pub(crate) fn serve_control(&mut self, ctx: &egui::Context) {
        while let Some(request) = self.control.as_ref().and_then(ControlServer::next) {
            self.control_request(ctx, request);
        }
        if !self.control_shots.is_empty() {
            self.control_shots = std::mem::take(&mut self.control_shots)
                .into_iter()
                .filter_map(PendingShot::settle)
                .collect();
            // The picture comes with a later pass.
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    /// One request, run on the window's project.
    fn control_request(&mut self, ctx: &egui::Context, request: ControlRequest) {
        let reply = match request.method.as_str() {
            "ping" => ok(json!({ "app": "DiscCraft", "version": crate::help::version_text() })),
            "status" => ok(json!({
                "project": self.session.path.as_ref().map(|path| path.to_string_lossy().into_owned()),
                "unsaved": self.session.dirty,
                "status": self.status,
                "language": self.language.code(),
            })),
            "command" => {
                let Some(id) = request.params.get("command").and_then(Value::as_str) else {
                    request.answer(error("command: a string `command` is required"));
                    return;
                };
                let params = request.params.get("params").cloned().unwrap_or(Value::Null);
                let id = id.to_owned();
                match self.run_command_for(&id, params) {
                    Ok(value) => {
                        if id.starts_with("file.") {
                            // Another project, or the same one saved elsewhere: the panels follow it.
                            self.reset_state();
                            self.preload_viewers();
                            // A project made or opened over the channel takes the start screen's place, as one
                            // opened from it does.
                            self.welcome = crate::welcome::Welcome::default();
                        }
                        ok(value)
                    }
                    Err(failure) => error(failure),
                }
            }
            "inspect" => {
                let inspect = self.session.execute("project.inspect", &Value::Null);
                let check = self.session.execute("project.check", &Value::Null);
                match (inspect, check) {
                    (Ok(inspect), Ok(check)) => ok(json!({ "inspect": inspect, "check": check })),
                    (Err(failure), _) | (_, Err(failure)) => error(failure),
                }
            }
            "screenshot" => {
                let picture = Arc::new(Mutex::new(None));
                let slot = Arc::clone(&picture);
                let callback =
                    egui::ScreenshotCallback::new(move |image: Arc<egui::ColorImage>| {
                        let png =
                            crate::doc_capture::png_of(&image, None).map(|png| (png, image.size));
                        if let Ok(mut slot) = slot.lock() {
                            *slot = Some(png);
                        }
                    });
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(callback));
                self.control_shots.push(PendingShot {
                    request,
                    picture,
                    asked: Instant::now(),
                });
                return;
            }
            other => error(format!(
                "unknown method `{other}` (ping, status, command, inspect, screenshot)"
            )),
        };
        request.answer(reply);
    }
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
    use std::io::{BufRead, BufReader};

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// A server on a free port whose window answers every request with `answer` (on a thread standing in for the UI).
    fn server(answer: fn(&str, &Value) -> Value) -> SocketAddr {
        let server = ControlServer::start(0, Some(TOKEN), || {}).unwrap();
        let address = server.address();
        std::thread::spawn(move || {
            loop {
                match server.requests.recv() {
                    Ok(request) => {
                        let reply = answer(&request.method, &request.params);
                        request.answer(reply);
                    }
                    Err(_) => return,
                }
            }
        });
        address
    }

    /// Sends `lines` on one connection and reads the replies until it closes or `count` came.
    fn exchange(address: SocketAddr, lines: &[String], count: usize) -> Vec<Value> {
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        for line in lines {
            stream.write_all(line.as_bytes()).unwrap();
        }
        let mut reader = BufReader::new(stream);
        let mut replies = Vec::new();
        let mut line = String::new();
        while replies.len() < count && reader.read_line(&mut line).unwrap_or(0) > 0 {
            replies.push(serde_json::from_str(line.trim()).unwrap());
            line.clear();
        }
        replies
    }

    fn request(id: u64, token: Option<&str>, method: &str) -> String {
        craft_control_protocol::request_line(id, token, method, &json!({}))
    }

    #[test]
    fn no_server_without_a_valid_token() {
        assert!(ControlServer::start(0, None, || {}).is_err());
        assert!(ControlServer::start(0, Some("short"), || {}).is_err());
        assert!(ControlServer::start(0, Some(&"g".repeat(64)), || {}).is_err());
    }

    #[test]
    fn a_request_with_the_token_reaches_the_window_and_one_without_closes_the_connection() {
        let address = server(|method, _| ok(json!({ "method": method })));
        let replies = exchange(
            address,
            &[
                request(1, Some(TOKEN), "ping"),
                request(2, None, "ping"),
                request(3, Some(TOKEN), "ping"),
            ],
            3,
        );
        assert_eq!(replies.len(), 2, "{replies:?}");
        assert_eq!(replies[0]["ok"], true);
        assert_eq!(replies[0]["id"], 1);
        assert_eq!(replies[0]["result"]["method"], "ping");
        assert_eq!(replies[1]["ok"], false);
        // A wrong token is refused as a missing one is.
        let wrong = TOKEN.replace('0', "1");
        let replies = exchange(address, &[request(4, Some(&wrong), "ping")], 1);
        assert_eq!(replies[0]["ok"], false);
    }

    #[test]
    fn junk_and_oversize_lines_are_refused() {
        let address = server(|_, _| panic!("nothing reaches the window"));
        let replies = exchange(address, &["GET / HTTP/1.1\r\n".to_owned()], 1);
        assert_eq!(replies[0]["ok"], false);
        let mut long = "x".repeat(MAX_LINE + 1);
        long.push('\n');
        let replies = exchange(address, &[long], 1);
        assert_eq!(replies[0]["ok"], false);
    }

    #[test]
    fn a_screenshot_answers_once_its_picture_is_in() {
        let (reply, answer) = channel();
        let picture = Arc::new(Mutex::new(None));
        let pending = PendingShot {
            request: ControlRequest {
                method: "screenshot".to_owned(),
                params: json!({}),
                reply,
            },
            picture: Arc::clone(&picture),
            asked: Instant::now(),
        };
        let pending = pending.settle().expect("still waiting");
        *picture.lock().unwrap() = Some(Ok((vec![1, 2, 3], [4, 5])));
        assert!(pending.settle().is_none());
        let reply = answer.recv().unwrap();
        assert_eq!(reply["result"]["png"], "AQID");
        assert_eq!(reply["result"]["width"], 4);
    }

    /// A command on the channel runs on the window's project, undoably, and `status` says the project changed.
    #[test]
    fn a_command_runs_on_the_windows_project() {
        let ctx = egui::Context::default();
        let mut app = crate::app::DiscCraftApp::new(&ctx);
        app.control = Some(ControlServer::start(0, Some(TOKEN), || {}).unwrap());
        let address = app.control.as_ref().unwrap().address();
        let menus = app.session.project.menus.len();
        let client = std::thread::spawn(move || {
            let line = |id, method, params: Value| {
                craft_control_protocol::request_line(id, Some(TOKEN), method, &params)
            };
            exchange(
                address,
                &[
                    line(
                        1,
                        "command",
                        json!({ "command": "menu.create", "params": { "name": "Main" } }),
                    ),
                    line(2, "status", json!({})),
                    line(3, "command", json!({ "command": "no.such" })),
                    line(4, "nothing", json!({})),
                ],
                4,
            )
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        while !client.is_finished() && Instant::now() < deadline {
            app.serve_control(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        let replies = client.join().unwrap();
        assert_eq!(replies.len(), 4, "{replies:?}");
        assert_eq!(replies[0]["ok"], true, "{replies:?}");
        assert_eq!(app.session.project.menus.len(), menus + 1);
        assert_eq!(replies[1]["result"]["unsaved"], true);
        assert_eq!(replies[2]["ok"], false);
        assert!(
            replies[3]["error"]
                .as_str()
                .unwrap()
                .contains("unknown method")
        );
        // The window's own Undo takes it back.
        assert!(app.run_command("edit.undo", json!({})).is_some());
        assert_eq!(app.session.project.menus.len(), menus);
    }

    /// A project made over the channel takes the start screen's place, as one made from it does.
    #[test]
    fn a_project_made_on_the_channel_closes_the_start_screen() {
        let ctx = egui::Context::default();
        let mut app = crate::app::DiscCraftApp::new(&ctx);
        assert!(app.welcome.open, "the start screen is up at first");
        app.control = Some(ControlServer::start(0, Some(TOKEN), || {}).unwrap());
        let address = app.control.as_ref().unwrap().address();
        let client = std::thread::spawn(move || {
            let params =
                json!({ "command": "file.new", "params": { "kind": "dvd", "standard": "ntsc" } });
            exchange(
                address,
                &[craft_control_protocol::request_line(
                    1,
                    Some(TOKEN),
                    "command",
                    &params,
                )],
                1,
            )
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        while !client.is_finished() && Instant::now() < deadline {
            app.serve_control(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        let replies = client.join().unwrap();
        assert_eq!(
            replies.first().map(|reply| reply["ok"].clone()),
            Some(json!(true)),
            "{replies:?}"
        );
        assert!(!app.welcome.open);
    }

    /// The window's picture goes out as a PNG.
    #[test]
    fn the_windows_picture_is_a_png() {
        let image = egui::ColorImage::new([3, 2], vec![egui::Color32::RED; 6]);
        let png = crate::doc_capture::png_of(&image, None).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    }
}
