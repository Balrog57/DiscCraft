//! `disccraft-cli mcp --bridge` (M9.74): the MCP tools of [`crate::McpServer`] run on the running application's
//! project through its control channel (`disccraft --control <PORT>`), with a screenshot tool beside them.
//!
//! The channel is the Craft apps' (craft-libs' craft-automation, M9.82): a connection signs in with the session token
//! ([`TOKEN_VAR`], the same variable the application reads), then sends one JSON request a line and reads one reply a
//! line. The address must be a loopback one. One connection is kept; one the application closed (an idle one) is
//! made again before a request, and a request whose connection broke while it waited is not sent again (it may have
//! run).

use crate::mcp::{command_list, roots_instructions, success};
use crate::roots::PathGuard;
use craft_automation::client::{ConnectError, ControlClient};
use craft_mcp_server::{Effect, Info, Server, Tools, object, text_result, tool};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

/// The environment variable that holds the application's session token (as the application reads it).
pub const TOKEN_VAR: &str = "DISCCRAFT_CONTROL_TOKEN";

/// What every client is told at `initialize`.
const INSTRUCTIONS: &str = "DiscCraft is a disc authoring project editor, and these tools drive the DiscCraft window that is open on this computer: edits go to the project it shows, appear there, and can be undone there. Every edit is an engine command; call disccraft_commands first to discover command ids and parameter descriptions, then call disccraft_execute with a command id and params. Numeric ids returned by commands identify assets, timelines, chapters, menus, and other project objects. disccraft_screenshot shows the window.";

/// The longest request line read from the MCP client (16 MiB).
const MAX_LINE: usize = 16 << 20;

/// Who the server says it is.
const INFO: Info = Info {
    name: "disccraft",
    title: "DiscCraft",
    version: env!("CARGO_PKG_VERSION"),
    max_line: MAX_LINE,
};

/// A connection to the running application's control channel.
pub struct Bridge {
    address: SocketAddr,
    token: String,
    connection: Option<ControlClient>,
}

impl Bridge {
    /// A bridge to `address` (`127.0.0.1:<PORT>`, `localhost:<PORT>` or `[::1]:<PORT>`) with `token`.
    ///
    /// # Errors
    /// An address that is not a loopback one, or a token that is not 64 hexadecimal characters.
    pub fn new(address: &str, token: Option<&str>) -> Result<Self, String> {
        let address = loopback_address(address)?;
        let token = token
            .filter(|token| craft_automation::security::is_hex256(token))
            .ok_or_else(|| format!("{TOKEN_VAR} must hold the 64-hexadecimal-character token the application was started with"))?
            .to_owned();
        Ok(Self {
            address,
            token,
            connection: None,
        })
    }

    /// Sends `method` with `params` and returns the reply's result.
    ///
    /// # Errors
    /// The application's error, or why it could not be reached.
    pub fn call(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        // A connection the application closed meanwhile (an idle one) is made again before anything is sent.
        let mut client = match self.connection.take().filter(ControlClient::is_usable) {
            Some(client) => client,
            None => ControlClient::connect(self.address, &self.token).map_err(|error| match error {
                ConnectError::Refused(why) => format!(
                    "DiscCraft at {} refused the connection ({why}); give the {TOKEN_VAR} it was started with",
                    self.address
                ),
                other => format!(
                    "DiscCraft is not reachable at {} ({other}); start it with --control and the same {TOKEN_VAR}",
                    self.address
                ),
            })?,
        };
        let reply = client.call(method, params.clone());
        // A connection that broke while the request waited is dropped; the request is not sent again.
        if !client.is_broken() {
            self.connection = Some(client);
        }
        reply
    }
}

/// `address` as a loopback socket address; `localhost` is 127.0.0.1.
fn loopback_address(address: &str) -> Result<SocketAddr, String> {
    let refused =
        || format!("the bridge address must be a loopback one (127.0.0.1:<PORT>), not `{address}`");
    let parsed = match address.strip_prefix("localhost:") {
        Some(port) => port
            .parse::<u16>()
            .map(|port| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port))
            .map_err(|_| refused())?,
        None => address.parse::<SocketAddr>().map_err(|_| refused())?,
    };
    if parsed.ip().is_loopback() && parsed.port() != 0 {
        Ok(parsed)
    } else {
        Err(refused())
    }
}

/// MCP server whose tools drive the running application.
pub struct McpBridgeServer {
    server: Server<BridgeTools>,
}

impl McpBridgeServer {
    /// A server forwarding its tools through `bridge`, whose commands may read and write files only inside the
    /// roots of `guard` (M9.79).
    #[must_use]
    pub fn new(bridge: Bridge, guard: PathGuard) -> Self {
        Self {
            server: Server::new(INFO, BridgeTools { bridge, guard }),
        }
    }

    /// Handles one JSON-RPC line, as [`crate::McpServer::handle_line`] does.
    #[must_use]
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        self.server.handle_line(line)
    }

    /// Serves JSON-RPC lines from `input` until EOF.
    ///
    /// # Errors
    /// Returns an I/O error if reading input or writing output fails.
    pub fn serve(&mut self, input: impl BufRead, output: impl Write) -> std::io::Result<()> {
        self.server.serve(input, output)
    }
}

/// The tools, through the bridge, and the folders their commands may use.
struct BridgeTools {
    bridge: Bridge,
    guard: PathGuard,
}

impl Tools for BridgeTools {
    fn instructions(&self) -> String {
        roots_instructions(INSTRUCTIONS, &self.guard)
    }

    fn list(&mut self) -> Vec<Value> {
        let mut tools = crate::mcp::engine_tools();
        tools.push(tool(
            "disccraft_screenshot",
            "Screenshot",
            "The DiscCraft window as it is now, as a PNG picture.",
            object(json!({}), &[]),
            Effect::ReadOnly,
        ));
        tools
    }

    fn call(&mut self, name: &str, args: &Value) -> Value {
        match name {
            // The command list is this program's own: the same engine as the application of the same version.
            "disccraft_commands" => success(&command_list()),
            "disccraft_execute" => {
                let Some(command) = args.get("command").and_then(Value::as_str) else {
                    return text_result("command required", true);
                };
                let params = args.get("params").cloned().unwrap_or(Value::Null);
                let Self { bridge, guard } = self;
                // The window's project file, from its status, when a check needs it.
                let mut project = || {
                    bridge.call("status", &json!({})).map(|status| {
                        status
                            .get("project")
                            .and_then(Value::as_str)
                            .map(std::path::PathBuf::from)
                    })
                };
                let params = match guard.check(command, &params, &mut project) {
                    Ok(params) => params,
                    Err(message) => return text_result(message, true),
                };
                match bridge.call("command", &json!({ "command": command, "params": params })) {
                    Ok(value) => success(&value),
                    Err(message) => text_result(message, true),
                }
            }
            "disccraft_inspect" => match self.bridge.call("inspect", &json!({})) {
                Ok(value) => success(&value),
                Err(message) => text_result(message, true),
            },
            "disccraft_screenshot" => match self.bridge.call("screenshot", &json!({})) {
                Ok(picture) => screenshot_result(&picture),
                Err(message) => text_result(message, true),
            },
            _ => text_result(format!("unknown tool: {name}"), true),
        }
    }
}

/// The MCP image of the application's screenshot reply (`{png: base64, width, height}`), passed on as it came.
fn screenshot_result(picture: &Value) -> Value {
    let Some(png) = picture.get("png").and_then(Value::as_str).filter(|data| {
        !data.is_empty()
            && data
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=')
    }) else {
        return text_result("the application sent no picture", true);
    };
    let size = |key: &str| picture.get(key).and_then(Value::as_u64).unwrap_or(0);
    json!({ "content": [
        { "type": "image", "data": png, "mimeType": "image/png" },
        { "type": "text", "text": format!("The DiscCraft window, {} × {} pixels.", size("width"), size("height")) },
    ]})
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

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn only_loopback_addresses_and_valid_tokens() {
        assert!(Bridge::new("127.0.0.1:9886", Some(TOKEN)).is_ok());
        assert!(Bridge::new("localhost:9886", Some(TOKEN)).is_ok());
        assert!(Bridge::new("[::1]:9886", Some(TOKEN)).is_ok());
        for address in [
            "192.168.1.2:9886",
            "0.0.0.0:9886",
            "example.com:9886",
            "127.0.0.1:0",
            "127.0.0.1",
        ] {
            assert!(Bridge::new(address, Some(TOKEN)).is_err(), "{address}");
        }
        assert!(Bridge::new("127.0.0.1:9886", None).is_err());
        assert!(Bridge::new("127.0.0.1:9886", Some("short")).is_err());
    }

    #[test]
    fn a_screenshot_reply_becomes_an_image() {
        let result = screenshot_result(&json!({ "png": "AQID", "width": 4, "height": 5 }));
        assert_eq!(result["content"][0]["type"], "image");
        assert_eq!(result["content"][0]["data"], "AQID");
        assert_eq!(result["content"][0]["mimeType"], "image/png");
        assert!(
            result["content"][1]["text"]
                .as_str()
                .unwrap()
                .contains("4 × 5")
        );
        assert_eq!(
            screenshot_result(&json!({ "png": "<script>" }))["isError"],
            true
        );
    }
}
