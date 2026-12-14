//! DiscCraft's MCP tools (M9.61): the engine's commands for AI agents, served over stdio by craft-libs'
//! `craft-mcp-server` (the MCP machinery the Craft apps share: JSON-RPC 2.0 framing, the lifecycle and protocol
//! version choice, `tools/list` and `tools/call`, the check of a call's arguments against the tool's schema, and
//! bounded reading of request lines). DiscCraft gives it the three tools and their instructions.

use crate::roots::PathGuard;
use craft_mcp_server::{Effect, Info, Server, Tools, object, string, text_result, tool};
use disccraft_engine::{Session, commands};
use serde_json::{Value, json};
use std::io::{BufRead, Write};

/// What every client is told at `initialize`.
const INSTRUCTIONS: &str = "DiscCraft is a disc authoring project editor. Every edit is an engine command; call disccraft_commands first to discover command ids and parameter descriptions, then call disccraft_execute with a command id and params. Numeric ids returned by commands identify assets, timelines, chapters, menus, and other project objects.";

/// The longest request line read (16 MiB): a longer one is refused without holding it in memory.
const MAX_LINE: usize = 16 << 20;

/// Who the server says it is.
const INFO: Info = Info {
    name: "disccraft",
    title: "DiscCraft",
    version: env!("CARGO_PKG_VERSION"),
    max_line: MAX_LINE,
};

/// MCP server that owns one engine session.
pub struct McpServer {
    server: Server<EngineTools>,
}

impl McpServer {
    /// Creates a server with an empty project session whose commands may read and write files only inside the
    /// roots of `guard` (M9.79).
    #[must_use]
    pub fn new(guard: PathGuard) -> Self {
        Self {
            server: Server::new(
                INFO,
                EngineTools {
                    session: Session::default(),
                    guard,
                },
            ),
        }
    }

    /// Handles one JSON-RPC line (a message or a batch) and returns one response line, or `None` when nothing is
    /// answered (notifications).
    #[must_use]
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        self.server.handle_line(line)
    }

    /// Serves JSON-RPC lines from `input` until EOF, writing one response line per request.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if reading input or writing output fails.
    pub fn serve(&mut self, input: impl BufRead, output: impl Write) -> std::io::Result<()> {
        self.server.serve(input, output)
    }
}

/// The engine session behind the tools, and the folders its commands may use.
struct EngineTools {
    session: Session,
    guard: PathGuard,
}

impl Tools for EngineTools {
    fn instructions(&self) -> String {
        roots_instructions(INSTRUCTIONS, &self.guard)
    }

    fn list(&mut self) -> Vec<Value> {
        engine_tools()
    }

    fn call(&mut self, name: &str, args: &Value) -> Value {
        match name {
            "disccraft_commands" => success(&command_list()),
            "disccraft_inspect" => inspect_tool(&mut self.session),
            "disccraft_execute" => execute_tool(&mut self.session, &self.guard, args),
            _ => text_result(format!("unknown tool: {name}"), true),
        }
    }
}

/// The engine's three tools, as the headless server and the bridge (M9.74) list them.
pub(crate) fn engine_tools() -> Vec<Value> {
    vec![
        tool(
            "disccraft_commands",
            "List commands",
            "List all DiscCraft engine commands with ids, labels, menu paths, shortcuts, parameter descriptions, and journal flags.",
            object(json!({}), &[]),
            Effect::ReadOnly,
        ),
        tool(
            "disccraft_execute",
            "Execute a command",
            "Execute one DiscCraft engine command with optional params.",
            object(
                json!({
                    "command": string("The command id, as disccraft_commands lists it (for example timeline.addChapter)."),
                    "params": {
                        "type": "object",
                        "description": "The command's parameters, as disccraft_commands describes them (left out: none).",
                    },
                }),
                &["command"],
            ),
            // A command may save, build, write a disc image or burn a disc.
            Effect::Files,
        ),
        tool(
            "disccraft_inspect",
            "Inspect the project",
            "Inspect the current project and run project validation.",
            object(json!({}), &[]),
            Effect::ReadOnly,
        ),
    ]
}

/// The command list returned by `disccraft_commands`.
pub(crate) fn command_list() -> Value {
    Value::Array(
        commands()
            .iter()
            .map(|spec| {
                json!({
                    "id": spec.id,
                    "label": spec.label,
                    "menu": spec.menu,
                    "shortcut": spec.shortcut,
                    "params": spec.params,
                    "journal": spec.journal,
                })
            })
            .collect(),
    )
}

/// The instructions with the roots the tools may use (M9.79).
pub(crate) fn roots_instructions(instructions: &str, guard: &PathGuard) -> String {
    format!(
        "{instructions} Commands may read files only inside the read roots and write only inside the write roots \
         ({}); a command that names a file elsewhere is refused.",
        guard.describe()
    )
}

/// Runs `disccraft_execute`: its arguments were checked against the tool's schema (a string `command`, `params` an
/// object or left out), and the files its parameters name are checked against the roots (M9.79).
fn execute_tool(session: &mut Session, guard: &PathGuard, args: &Value) -> Value {
    let Some(command) = args.get("command").and_then(Value::as_str) else {
        return text_result("command required", true);
    };
    let params = args.get("params").cloned().unwrap_or(Value::Null);
    let own = session.path.clone();
    let params = match guard.check(command, &params, &mut || Ok(own.clone())) {
        Ok(params) => params,
        Err(message) => return text_result(message, true),
    };
    // (A build may take hours: M6.1092.)
    match disccraft_platform::awake_during(|| session.execute(command, &params)) {
        Ok(value) => success(&value),
        Err(message) => text_result(message, true),
    }
}

/// Runs `disccraft_inspect`: the project's outline and its check.
fn inspect_tool(session: &mut Session) -> Value {
    let inspect = match session.execute("project.inspect", &Value::Null) {
        Ok(value) => value,
        Err(message) => return text_result(message, true),
    };
    let check = match session.execute("project.check", &Value::Null) {
        Ok(value) => value,
        Err(message) => return text_result(message, true),
    };
    success(&json!({ "inspect": inspect, "check": check }))
}

/// A successful tool result: `value` as pretty JSON text, flagged `isError: false` as DiscCraft's results always
/// were.
pub(crate) fn success(value: &Value) -> Value {
    match serde_json::to_string_pretty(value) {
        Ok(text) => {
            let mut result = text_result(text, false);
            if let Some(fields) = result.as_object_mut() {
                fields.insert("isError".to_owned(), Value::Bool(false));
            }
            result
        }
        Err(error) => text_result(error.to_string(), true),
    }
}
