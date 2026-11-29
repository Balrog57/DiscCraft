//! DiscCraft automation (L5).
//!
//! This crate provides an MCP stdio server that drives a DiscCraft engine
//! session through JSON-RPC 2.0 messages, on craft-libs' `craft-mcp-server` (M9.61), and the same tools driving the
//! running application through its control channel (`disccraft-cli mcp --bridge`, M9.74), both confined to the
//! read and write roots given on the command line (M9.79).

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable,
    clippy::cognitive_complexity,
    clippy::indexing_slicing
)]

mod bridge;
mod mcp;
mod roots;

pub use bridge::{Bridge, McpBridgeServer, TOKEN_VAR};
pub use mcp::McpServer;
pub use roots::{PathGuard, READ_ROOT_OPTION, WRITE_ROOT_OPTION};
