//! Standalone dual-mode MCP server (`rubylight-mcp`) for Rubylight Host and
//! Nightjar Desktop.
//!
//! Exposes Profile A (`computer-use`, 9 tools) by default and opts into
//! Profile B (`diagnostics`, 6 additional `dev_*` tools) only when `--dev` is
//! explicitly enabled. Communicates with the running Nightjar Desktop or
//! Rubylight Host bridge over bounded localhost IPC using the shared
//! [`rubylight_native_api::mcp_ipc`] wire protocol.

pub mod http;
pub mod image_util;
pub mod ipc;
pub mod process;
pub mod tools;

pub use http::{
    DEFAULT_MAX_HTTP_BODY_BYTES, HttpServerConfig, build_http_router, generate_bearer_token,
    validate_loopback_addr,
};
pub use ipc::{
    CAPTURE_REQUEST_TIMEOUT, CONTROL_REQUEST_TIMEOUT, IpcTargetMode, McpIpcClient,
    default_socket_candidates,
};
pub use tools::RubylightMcpServer;
