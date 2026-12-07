//! `nura-mcp`: the MCP server other AI apps launch on stdio (spec §9.2). It is a relay and nothing more. It
//! lists the tools MCP offers, which the registry fixes at build time, and sends every call over the socket
//! to the running app, which decides and answers. It never opens the vault, holds no secret and keeps
//! nothing on disk. With the app not running, every call gets `CLOSED`.
//!
//! `rmcp` answers both protocol eras: `server/discover` and per-request `_meta` for 2026-07-28 clients,
//! and the `initialize` handshake for 2025-11-25 clients.

use std::path::PathBuf;

use rmcp::{
    ErrorData, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    },
    service::{RequestContext, RoleServer},
};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::{Hello, Reply, listed, socket::Link};

/// The relay: where the app's socket is, who launched the helper, and the open link.
pub struct Relay {
    socket: Option<PathBuf>,
    hello: Hello,
    link: Mutex<Option<Link>>,
}

impl Relay {
    pub fn new(socket: Option<PathBuf>, hello: Hello) -> Self {
        Relay { socket, hello, link: Mutex::new(None) }
    }

    /// Sends one call to the app. A link the app closed, as when it quit and opened again, is opened once
    /// more; past that the call gets `CLOSED`.
    async fn relay(&self, name: &str, arguments: Value) -> Reply {
        let Some(socket) = &self.socket else { return Reply::closed() };
        let mut link = self.link.lock().await;
        for _ in 0..2 {
            if link.is_none() {
                match Link::open(socket, &self.hello).await {
                    Ok(opened) => *link = Some(opened),
                    Err(_) => return Reply::closed(),
                }
            }
            if let Some(open) = link.as_mut() {
                match open.call(name, arguments.clone()).await {
                    Ok(reply) => return reply,
                    Err(_) => *link = None,
                }
            }
        }
        Reply::closed()
    }
}

fn tools() -> Vec<Tool> {
    listed().into_iter().filter_map(|tool| serde_json::from_value(tool).ok()).collect()
}

impl ServerHandler for Relay {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("nura", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Totals from the user's Medicare book, with groups under 11 hidden, and public CMS plan data. \
                 Nura must be open and unlocked.",
            )
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        tools().into_iter().find(|t| t.name == name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let arguments = request.arguments.map_or_else(|| json!({}), Value::Object);
        let reply = self.relay(&request.name, arguments).await;
        let content = vec![ContentBlock::text(reply.text)];
        Ok(CallToolResponse::Complete(if reply.is_error {
            CallToolResult::error(content)
        } else {
            CallToolResult::success(content)
        }))
    }
}

/// Serves MCP on stdin and stdout until the client hangs up.
pub fn main() {
    let relay =
        Relay::new(super::socket::app_dir().map(|dir| super::socket::path(&dir)), super::signer::hello());
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
    runtime.block_on(async move {
        if let Ok(running) = relay.serve(rmcp::transport::stdio()).await {
            let _ = running.waiting().await;
        }
    });
}
