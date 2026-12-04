//! M9.74: `disccraft-cli mcp --bridge`'s tools go through a control channel as the running application serves it
//! (here a stand-in window on a free loopback port, behind the same craft-automation server with a session token).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use disccraft_automation::{Bridge, McpBridgeServer, PathGuard};
use disccraft_test_support::TempDir;
use serde_json::{Value, json};
use std::net::{SocketAddr, TcpListener};

const TOKEN: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

/// A stand-in for the application's control channel: `command` echoes what it was asked, `inspect` and `screenshot`
/// answer as the application does, anything else is refused. The server is the application's (craft-automation's);
/// a thread answers its requests in the window's place.
fn control_channel(roots: &Roots) -> SocketAddr {
    let project = roots.project_file().to_string_lossy().into_owned();
    let ctx = egui::Context::default();
    let (requests, listening) = craft_automation::server::listen(
        0,
        TOKEN.to_owned(),
        craft_ui::runtime::windows::WindowHost::of(&ctx),
    )
    .unwrap();
    let address = listening.addr;
    std::thread::spawn(move || {
        // The server stops when `listening` goes; it lives as long as the stand-in window.
        let _listening = listening;
        while let Ok(request) = requests.recv() {
            let params = &request.params;
            let reply = match request.method.as_str() {
                "command" => json!({ "ok": true, "result": { "ran": params } }),
                // The window's project, as the application answers `status`.
                "status" => {
                    json!({ "ok": true, "result": { "project": project, "unsaved": true } })
                }
                "inspect" => json!({ "ok": true, "result": { "inspect": {}, "check": [] } }),
                "screenshot" => {
                    json!({ "ok": true, "result": { "png": "iVBORw0KGgo=", "width": 640, "height": 480 } })
                }
                other => json!({ "ok": false, "error": format!("unknown method `{other}`") }),
            };
            if request.dispatch.start() {
                let _ = request.reply.send(reply);
            }
        }
    });
    address
}

/// The folders the test's tools may read and write, the test's own (M6.629: removed when it ends).
struct Roots {
    read: TempDir,
    write: TempDir,
}

impl Roots {
    fn new() -> Self {
        Self {
            read: TempDir::new("bridge-read").unwrap(),
            write: TempDir::new("bridge-write").unwrap(),
        }
    }

    /// The folder the test's tools may read: the stand-in window's project is there.
    fn read(&self) -> std::path::PathBuf {
        std::fs::canonicalize(&self.read).unwrap()
    }

    /// The folder the test's tools may write.
    fn write(&self) -> std::path::PathBuf {
        std::fs::canonicalize(&self.write).unwrap()
    }

    /// The stand-in window's project file, in the read root only.
    fn project_file(&self) -> std::path::PathBuf {
        shown(&self.read()).join("open.dcproj")
    }
}

/// `path` without Windows' `\\?\` prefix, as the bridge hands paths on.
fn shown(path: &std::path::Path) -> std::path::PathBuf {
    let text = path.to_string_lossy();
    std::path::PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

fn call(server: &mut McpBridgeServer, id: u64, method: &str, params: Value) -> Value {
    let line =
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string();
    serde_json::from_str(&server.handle_line(&line).expect("a reply")).unwrap()
}

fn started(address: SocketAddr, token: &str, roots: &Roots) -> McpBridgeServer {
    let guard = PathGuard::new(&[roots.read()], &[roots.write()]).unwrap();
    let mut server = McpBridgeServer::new(
        Bridge::new(&address.to_string(), Some(token)).unwrap(),
        guard,
    );
    let reply = call(
        &mut server,
        1,
        "initialize",
        json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }),
    );
    assert!(
        reply["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("window")
    );
    let _ = server.handle_line(
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
    );
    server
}

#[test]
fn the_tools_reach_the_running_application() {
    let roots = Roots::new();
    let address = control_channel(&roots);
    let mut server = started(address, TOKEN, &roots);
    let tools = call(&mut server, 2, "tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "disccraft_commands",
            "disccraft_execute",
            "disccraft_inspect",
            "disccraft_screenshot"
        ]
    );
    // A command goes to the application with its parameters.
    let ran = call(
        &mut server,
        3,
        "tools/call",
        json!({ "name": "disccraft_execute", "arguments": { "command": "menu.create", "params": { "name": "Main" } } }),
    );
    assert_eq!(ran["result"]["isError"], false, "{ran}");
    let text = ran["result"]["content"][0]["text"].as_str().unwrap();
    let echoed: Value = serde_json::from_str(text).unwrap();
    assert_eq!(
        echoed["ran"],
        json!({ "command": "menu.create", "params": { "name": "Main" } })
    );
    // The command list is the bridge's own.
    let commands = call(
        &mut server,
        4,
        "tools/call",
        json!({ "name": "disccraft_commands", "arguments": {} }),
    );
    assert!(
        commands["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("menu.create")
    );
    let inspected = call(
        &mut server,
        5,
        "tools/call",
        json!({ "name": "disccraft_inspect", "arguments": {} }),
    );
    assert_eq!(inspected["result"]["isError"], false, "{inspected}");
    // The window's picture comes as an MCP image.
    let shot = call(
        &mut server,
        6,
        "tools/call",
        json!({ "name": "disccraft_screenshot", "arguments": {} }),
    );
    assert_eq!(shot["result"]["content"][0]["type"], "image", "{shot}");
    assert_eq!(shot["result"]["content"][0]["mimeType"], "image/png");
    assert_eq!(shot["result"]["content"][0]["data"], "iVBORw0KGgo=");
}

#[test]
fn a_wrong_token_or_no_application_is_a_tool_error() {
    let roots = Roots::new();
    let address = control_channel(&roots);
    let wrong = TOKEN.replace('f', "0");
    let mut server = started(address, &wrong, &roots);
    let refused = call(
        &mut server,
        2,
        "tools/call",
        json!({ "name": "disccraft_inspect", "arguments": {} }),
    );
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    assert!(
        refused["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("authentication")
    );
    // Nothing listening there any more.
    let gone = {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.local_addr().unwrap()
    };
    let mut server = started(gone, TOKEN, &roots);
    let unreachable = call(
        &mut server,
        2,
        "tools/call",
        json!({ "name": "disccraft_inspect", "arguments": {} }),
    );
    assert_eq!(unreachable["result"]["isError"], true);
    assert!(
        unreachable["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("not reachable")
    );
}

/// M9.79: the bridge checks a command's files before it reaches the window: a path outside the roots is refused,
/// one inside goes on resolved, and saving without a path checks the window's project file (from its status).
#[test]
fn the_bridge_keeps_commands_inside_the_roots() {
    let roots = Roots::new();
    let address = control_channel(&roots);
    let mut server = started(address, TOKEN, &roots);
    let execute = |server: &mut McpBridgeServer, id: u64, command: &str, params: Value| {
        call(
            server,
            id,
            "tools/call",
            json!({ "name": "disccraft_execute", "arguments": { "command": command, "params": params } }),
        )
    };
    let outside = std::env::temp_dir().join("disccraft-bridge-elsewhere.png");
    let refused = execute(&mut server, 2, "asset.import", json!({ "path": outside }));
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    let target = shown(&roots.write()).join("copy.dcproj");
    let saved = execute(&mut server, 3, "file.saveAs", json!({ "path": target }));
    assert_eq!(saved["result"]["isError"], false, "{saved}");
    let echoed: Value =
        serde_json::from_str(saved["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        echoed["ran"]["params"]["path"],
        json!(target.to_string_lossy())
    );
    // The window's project is in the read root only.
    let refused = execute(&mut server, 4, "file.save", json!({}));
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    assert!(
        refused["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("open.dcproj")
    );
}
