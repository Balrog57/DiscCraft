//! One DiscCraft at a time (M9.72): a later launch (a project double-clicked in Explorer, which the installer
//! associates with DiscCraft) hands its project to the DiscCraft already running and ends, instead of opening a
//! second window; a launch without a file only brings the running window to the front.
//!
//! Through craft-libs' local IPC between Craft apps (craft-ipc): the running DiscCraft publishes an instance record in
//! the user's runtime directory (on Windows `%LOCALAPPDATA%\Craft\run`, a named pipe with an owner-only descriptor;
//! elsewhere a 0600 Unix socket) with a fresh token, and a later launch finds it there, authenticates with the token
//! and sends `app.activate` with the file to open (`{"open": {"path": <absolute path>}}`). The running DiscCraft takes
//! the request on the UI's next pass: the window comes to the front, and the file opens as File ▸ Open would open it
//! (asking about unsaved changes first).
//!
//! Not while the manual's screenshots are taken (`DISCCRAFT_CAPTURE`): such a run neither hands off to the user's
//! DiscCraft nor answers one.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use craft_ipc::client::Client;
use craft_ipc::server::{
    Activate, Activation, ControlSink, FrameOpen, Frames, Server, ServerConfig,
};
use craft_ipc::{Discovery, LinkError, RuntimeDir};
use serde_json::{Value, json};

/// DiscCraft's name in the instance records.
const APP: &str = "disccraft";

/// What a later launch asked of the running DiscCraft: its window in front, and the file to open when it named one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) open: Option<PathBuf>,
}

/// Whether this run takes part: not while the manual's screenshots are taken.
fn enabled() -> bool {
    std::env::var_os("DISCCRAFT_CAPTURE").is_none()
}

/// From `main`, before any window: hands `path` (or, without one, only the request to come forward) to a DiscCraft
/// already running. Whether one took it: this launch then ends.
#[must_use]
pub fn hand_off(path: Option<&Path>) -> bool {
    if !enabled() {
        return false;
    }
    let Ok(dir) = RuntimeDir::resolve() else {
        return false;
    };
    hand_off_in(&dir, path, std::process::id(), |pid| {
        let _ = disccraft_platform::allow_foreground(pid);
    })
}

/// [`hand_off`] with the records of `dir`, from the process `own` (never itself), passing each DiscCraft it tries the
/// right to come to the front (`allow`).
fn hand_off_in(dir: &RuntimeDir, path: Option<&Path>, own: u32, allow: impl Fn(u32)) -> bool {
    let params = match path {
        None => json!({ "from_pid": own }),
        Some(path) => {
            // A path that is not Unicode cannot travel as JSON text: this launch opens it itself.
            let Some(open) = std::path::absolute(path)
                .ok()
                .and_then(|path| path.to_str().map(str::to_owned))
            else {
                return false;
            };
            json!({ "from_pid": own, "open": { "path": open } })
        }
    };
    let Ok(records) = Discovery::scan(dir) else {
        return false;
    };
    records
        .iter()
        .filter(|record| record.app == APP && record.pid != own)
        .any(|record| {
            allow(record.pid);
            Client::connect(record)
                .and_then(|mut client| client.call("app.activate", params.clone()))
                .is_ok()
        })
}

/// The running DiscCraft's end: the requests of later launches, waiting for the UI's next pass.
pub(crate) struct Instance {
    server: Option<Server>,
    requests: Receiver<Request>,
    /// Requests seen while the window was hidden, for its next pass ([`Self::waits`]).
    seen: Vec<Request>,
}

impl Instance {
    /// Starts answering later launches; `None` while the manual's screenshots are taken or when the system has no
    /// place for it (the session log says why).
    pub(crate) fn serve(ctx: &egui::Context) -> Option<Self> {
        if !enabled() {
            return None;
        }
        let dir = RuntimeDir::resolve()
            .map_err(|error| crate::help::log(&format!("no instance directory: {error}")))
            .ok()?;
        Self::serve_in(dir, ctx)
    }

    /// [`Self::serve`] with the records in `dir`.
    fn serve_in(dir: RuntimeDir, ctx: &egui::Context) -> Option<Self> {
        let (sender, requests) = channel();
        let config = ServerConfig {
            app: APP.to_owned(),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            instance: None,
            runtime: Some(dir),
            tcp_port: None,
            sink: Arc::new(OnlyActivate),
            activate: Arc::new(Inbox {
                sender: Mutex::new(sender),
                ctx: ctx.clone(),
            }),
            frames: Arc::new(NoFrames),
        };
        match Server::start(config) {
            Ok(server) => Some(Self {
                server: Some(server),
                requests,
                seen: Vec::new(),
            }),
            Err(error) => {
                crate::help::log(&format!(
                    "later launches cannot hand their projects over: {error}"
                ));
                None
            }
        }
    }

    /// The requests that came since the last pass.
    pub(crate) fn take(&mut self) -> Vec<Request> {
        let mut requests = std::mem::take(&mut self.seen);
        requests.extend(self.requests.try_iter());
        requests
    }

    /// Whether a later launch asked for something (kept for [`Self::take`]).
    pub(crate) fn waits(&mut self) -> bool {
        self.seen.extend(self.requests.try_iter());
        !self.seen.is_empty()
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        if let Some(server) = self.server.take() {
            let _ = server.shutdown();
        }
    }
}

impl crate::app::DiscCraftApp {
    /// From the desktop app's start: answers later launches from now on (not in tests, nor while the manual's
    /// screenshots are taken).
    pub fn serve_later_launches(&mut self, ctx: &egui::Context) {
        self.instance = Instance::serve(ctx);
    }

    /// The requests later launches made since the last pass: the window comes to the front, and a file they named
    /// opens as a recent project does (after the question about unsaved changes). The project that is open already stays
    /// as it is (M6.1000: it was read again, without its undo steps, or asked to be saved first).
    pub(crate) fn answer_later_launches(&mut self, ctx: &egui::Context) {
        let requests = match &mut self.instance {
            Some(instance) => instance.take(),
            None => return,
        };
        for request in requests {
            crate::hidden_window::come_forward(ctx);
            if let Some(path) = request.open
                && !self.is_open(&path)
            {
                self.confirm_or_run(ctx, crate::confirm::PendingAction::OpenRecent(path));
            }
        }
    }

    /// Whether `path` is the project in the window (by the file, however its path is written).
    fn is_open(&self, path: &Path) -> bool {
        let same = |open: &Path| match (open.canonicalize(), path.canonicalize()) {
            (Ok(open), Ok(path)) => open == path,
            _ => false,
        };
        self.session.path.as_deref().is_some_and(same)
    }
}

/// `app.activate` from a later launch: its request goes to the UI, which is woken for it. The window comes forward on
/// that pass, so the system decides whether it takes the focus ("requested").
struct Inbox {
    sender: Mutex<Sender<Request>>,
    ctx: egui::Context,
}

impl Activate for Inbox {
    fn activate(
        &self,
        _token: Option<String>,
        _from_pid: Option<u32>,
        open: Option<Value>,
    ) -> Activation {
        let open = open
            .as_ref()
            .and_then(|open| open.get("path"))
            .and_then(Value::as_str)
            .map(PathBuf::from);
        // Only an absolute path: the launch made it so, and a relative one would be read against this process's folder.
        if open.as_ref().is_some_and(|path| !path.is_absolute()) {
            return Activation::No;
        }
        let sent = self
            .sender
            .lock()
            .is_ok_and(|sender| sender.send(Request { open }).is_ok());
        if !sent {
            return Activation::No;
        }
        self.ctx.request_repaint();
        Activation::Requested
    }
}

/// DiscCraft answers no other method of the protocol.
struct OnlyActivate;

impl ControlSink for OnlyActivate {
    fn submit(&self, method: String, _params: Value) -> Option<Receiver<Value>> {
        let (sender, receiver) = channel();
        let _ = sender.send(json!({
            "ok": false,
            "error": format!("DiscCraft does not answer {method}"),
        }));
        Some(receiver)
    }
}

/// DiscCraft serves no frames to other apps.
struct NoFrames;

impl Frames for NoFrames {
    fn open(&self, _params: &serde_json::Map<String, Value>) -> Result<FrameOpen, LinkError> {
        Err(LinkError::NotReady("DiscCraft serves no frames".to_owned()))
    }

    fn render(&self, _ticket: &str, _header: &Value) -> Result<(Value, Vec<u8>), LinkError> {
        Err(LinkError::NotReady("DiscCraft serves no frames".to_owned()))
    }

    fn close_ticket(&self, _ticket: &str) {}
}

#[cfg(test)]
mod tests {
    use super::{Instance, Request, RuntimeDir, hand_off_in};
    use std::path::PathBuf;
    use std::sync::Mutex;

    /// The requests of `instance`, waiting a moment for them: the server takes `app.activate` on its own threads.
    fn requests(instance: &mut Instance) -> Vec<Request> {
        for _ in 0..100 {
            let taken = instance.take();
            if !taken.is_empty() {
                return taken;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        Vec::new()
    }

    /// A later launch finds the running DiscCraft in the runtime directory and hands it the project (made absolute),
    /// or only asks it to come forward; the running one is passed the right to take the foreground. Without a running
    /// DiscCraft the launch starts by itself. One server for the whole test: its pipe is named after this process.
    #[test]
    fn a_later_launch_hands_its_project_to_the_running_disccraft() {
        let folder =
            std::env::temp_dir().join(format!("disccraft-instance-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        // The runtime directory itself is made by craft-ipc, its parent is not.
        std::fs::create_dir_all(&folder).unwrap();
        let dir = RuntimeDir::at(folder.join("run")).unwrap();
        let later = std::process::id().wrapping_add(1);
        let allowed = Mutex::new(Vec::new());
        let allow = |pid| allowed.lock().unwrap().push(pid);

        // Nobody is running yet.
        assert!(!hand_off_in(
            &dir,
            Some(&folder.join("a.dcproj")),
            later,
            allow
        ));

        let ctx = egui::Context::default();
        let mut instance = Instance::serve_in(dir.clone(), &ctx).unwrap();
        let project = folder.join("Project.dcproj");
        assert!(hand_off_in(&dir, Some(&project), later, allow));
        assert_eq!(
            requests(&mut instance),
            [Request {
                open: Some(project.clone())
            }]
        );
        assert_eq!(allowed.lock().unwrap().as_slice(), [std::process::id()]);

        // A relative path is made absolute against the launch's folder.
        assert!(hand_off_in(
            &dir,
            Some(&PathBuf::from("Relative.dcproj")),
            later,
            allow
        ));
        let expected = std::env::current_dir().unwrap().join("Relative.dcproj");
        assert_eq!(
            requests(&mut instance),
            [Request {
                open: Some(expected)
            }]
        );

        // Without a file: only to the front.
        assert!(hand_off_in(&dir, None, later, allow));
        assert_eq!(requests(&mut instance), [Request { open: None }]);

        // A launch never hands off to itself.
        assert!(!hand_off_in(
            &dir,
            Some(&project),
            std::process::id(),
            allow
        ));
        assert!(instance.take().is_empty());

        // M6.1000: in DiscCraft's window. Minimized, it has no pass of its own: it comes forward, and the project opens
        // with its next pass.
        let mut window = crate::ui_test::Window::new();
        let film = folder.join("Film.dcproj");
        let _ = window.run("file.saveAs", serde_json::json!({ "path": film }));
        let _ = window.run("file.saveAs", serde_json::json!({ "path": project }));
        let _ = window.run("menu.create", serde_json::json!({ "name": "Kept" }));
        window.app.instance = Some(instance);
        let later_opens = |window: &mut crate::ui_test::Window, path: &std::path::Path| {
            assert!(hand_off_in(&dir, Some(path), later, allow));
            let mut commands = Vec::new();
            for _ in 0..100 {
                commands = window.hidden_pass();
                if !commands.is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let _ = window.settle();
            commands
        };
        // The project that is open stays, with its unsaved change and its undo step.
        let spelt = folder.join(".").join("Project.dcproj");
        let forward = [
            egui::ViewportCommand::Minimized(false),
            egui::ViewportCommand::Focus,
        ];
        assert_eq!(later_opens(&mut window, &spelt), forward);
        assert!(window.app.pending_action.is_none(), "asked to save it");
        assert!(window.app.session.dirty && window.app.session.can_undo());
        // Another one: after the question about the changes.
        assert_eq!(later_opens(&mut window, &film), forward);
        assert!(window.app.pending_action.is_some());
        let _ = window.click(crate::i18n::tl!("No"));
        assert_eq!(window.app.session.path.as_deref(), Some(film.as_path()));
        let instance = window.app.instance.take();

        // Gone: the next launch starts by itself.
        drop(instance);
        assert!(!hand_off_in(&dir, Some(&project), later, allow));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
