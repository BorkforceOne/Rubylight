//! Localhost IPC client for Nightjar Desktop and Rubylight Host MCP bridges.
//!
//! Uses bounded newline-delimited JSON frames ([`MAX_IPC_REQUEST_BYTES`] /
//! [`MAX_IPC_RESPONSE_BYTES`]) with explicit per-request timeouts (5 s for
//! screen capture, 2 s for control and diagnostics).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rubylight_native_api::mcp_ipc::{
    IPC_PROTOCOL_VERSION, MAX_IPC_REQUEST_BYTES, MAX_IPC_RESPONSE_BYTES, McpIpcError,
    McpIpcRequest, McpIpcResponse, McpOp, McpProfile, McpResult,
};
use thiserror_compat::IpcError;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;

/// Timeout for `screen_capture` IPC round-trips.
pub const CAPTURE_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// Timeout for control, input, clipboard, and diagnostic IPC round-trips.
pub const CONTROL_REQUEST_TIMEOUT: Duration = Duration::from_secs(2);

/// Target bridge selection mode for `--target`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum IpcTargetMode {
    /// Try Nightjar Desktop first, then Rubylight Host.
    #[default]
    Auto,
    /// Connect only to Nightjar Desktop.
    Nightjar,
    /// Connect only to Rubylight Host.
    Host,
}

/// Errors produced by [`McpIpcClient`].
mod thiserror_compat {
    use std::fmt;

    use rubylight_native_api::mcp_ipc::McpIpcError;

    /// Structured failure returned by the localhost IPC client.
    #[derive(Debug)]
    pub enum IpcError {
        /// No bridge socket/pipe could be reached.
        Connect(String),
        /// Request or response exceeded framing bounds or failed serialization.
        Framing(String),
        /// Underlying socket/pipe I/O failure.
        Io(std::io::Error),
        /// Request exceeded its per-operation deadline.
        Timeout(std::time::Duration),
        /// Remote bridge returned a structured [`McpIpcError`].
        Remote(McpIpcError),
        /// Remote bridge returned an unexpected result variant or mismatched id.
        Protocol(String),
    }

    impl fmt::Display for IpcError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                Self::Connect(msg) => write!(f, "IPC connect failed: {msg}"),
                Self::Framing(msg) => write!(f, "IPC framing error: {msg}"),
                Self::Io(err) => write!(f, "IPC I/O error: {err}"),
                Self::Timeout(dur) => write!(f, "IPC request timed out after {dur:?}"),
                Self::Remote(err) => write!(f, "{err}"),
                Self::Protocol(msg) => write!(f, "IPC protocol error: {msg}"),
            }
        }
    }

    impl std::error::Error for IpcError {}

    impl From<std::io::Error> for IpcError {
        fn from(err: std::io::Error) -> Self {
            Self::Io(err)
        }
    }
}

pub use thiserror_compat::IpcError as McpClientError;

/// Returns platform default socket or named-pipe paths for the given target mode.
pub fn default_socket_candidates(target: IpcTargetMode) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    match target {
        IpcTargetMode::Auto => {
            if let Some(p) = default_nightjar_socket() {
                paths.push(p);
            }
            if let Some(p) = default_host_socket() {
                paths.push(p);
            }
        }
        IpcTargetMode::Nightjar => {
            if let Some(p) = default_nightjar_socket() {
                paths.push(p);
            }
        }
        IpcTargetMode::Host => {
            if let Some(p) = default_host_socket() {
                paths.push(p);
            }
        }
    }
    paths
}

// POSIX Unix domain socket path resolution for Linux and macOS.
#[cfg(unix)]
fn current_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail on POSIX systems.
    unsafe { libc::geteuid() }
}

// Linux default Nightjar Desktop Unix socket path (matches desktop/src/mcp_bridge.rs).
#[cfg(target_os = "linux")]
fn default_nightjar_socket() -> Option<PathBuf> {
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
        && !runtime.is_empty()
    {
        return Some(PathBuf::from(runtime).join("nightjar-mcp").join("mcp.sock"));
    }
    Some(
        std::env::temp_dir()
            .join(format!("nightjar-mcp-{}", current_uid()))
            .join("mcp.sock"),
    )
}

// Linux default Rubylight Host Unix socket path (matches session/src/mcp_bridge.rs).
#[cfg(target_os = "linux")]
fn default_host_socket() -> Option<PathBuf> {
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
        && !runtime.is_empty()
    {
        return Some(PathBuf::from(runtime).join("rubylight").join("mcp.sock"));
    }
    Some(
        std::env::temp_dir()
            .join(format!("rubylight-mcp-{}", current_uid()))
            .join("mcp.sock"),
    )
}

// macOS default Nightjar Desktop Unix socket path (matches desktop/src/mcp_bridge.rs).
#[cfg(target_os = "macos")]
fn default_nightjar_socket() -> Option<PathBuf> {
    Some(
        std::env::temp_dir()
            .join(format!("nightjar-mcp-{}", current_uid()))
            .join("mcp.sock"),
    )
}

// macOS default Rubylight Host Unix socket path (matches session/src/mcp_bridge.rs).
#[cfg(target_os = "macos")]
fn default_host_socket() -> Option<PathBuf> {
    Some(
        std::env::temp_dir()
            .join(format!("rubylight-mcp-{}", current_uid()))
            .join("mcp.sock"),
    )
}

// Windows named-pipe path for Nightjar Desktop (matches desktop/src/mcp_bridge.rs).
#[cfg(windows)]
fn default_nightjar_socket() -> Option<PathBuf> {
    Some(PathBuf::from(r"\\.\pipe\nightjar-mcp"))
}

// Windows named-pipe path for Rubylight Host (matches host/stream/src/mcp_bridge.rs).
#[cfg(windows)]
fn default_host_socket() -> Option<PathBuf> {
    Some(PathBuf::from(r"\\.\pipe\Rubylight.Mcp.default"))
}

// Fallback for non-Linux/macOS Unix platforms (e.g. BSDs).
#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn default_nightjar_socket() -> Option<PathBuf> {
    Some(
        std::env::temp_dir()
            .join(format!("nightjar-mcp-{}", current_uid()))
            .join("mcp.sock"),
    )
}

// Fallback for non-Linux/macOS Unix platforms (e.g. BSDs).
#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn default_host_socket() -> Option<PathBuf> {
    Some(
        std::env::temp_dir()
            .join(format!("rubylight-mcp-{}", current_uid()))
            .join("mcp.sock"),
    )
}

trait AsyncIpcStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncIpcStream for T {}

struct FramedConn {
    reader: BufReader<Box<dyn AsyncIpcStream>>,
    _path: PathBuf,
}

// Unix domain socket transport for Linux/macOS localhost IPC.
#[cfg(unix)]
async fn connect_path(path: &Path) -> std::io::Result<Box<dyn AsyncIpcStream>> {
    let stream = tokio::net::UnixStream::connect(path).await?;
    Ok(Box::new(stream))
}

// Windows named-pipe transport for localhost IPC.
#[cfg(windows)]
async fn connect_path(path: &Path) -> std::io::Result<Box<dyn AsyncIpcStream>> {
    use tokio::net::windows::named_pipe::ClientOptions;
    let client = ClientOptions::new().open(path)?;
    Ok(Box::new(client))
}

/// Persistent localhost IPC client with bounded framing and auto-reconnect.
pub struct McpIpcClient {
    candidates: Vec<PathBuf>,
    next_id: AtomicU64,
    conn: Mutex<Option<FramedConn>>,
}

impl McpIpcClient {
    /// Creates a client using either an explicit socket/pipe path override or
    /// platform defaults derived from `target`.
    pub fn new(target: IpcTargetMode, socket_override: Option<PathBuf>) -> Self {
        let candidates = match socket_override {
            Some(path) => vec![path],
            None => default_socket_candidates(target),
        };
        Self {
            candidates,
            next_id: AtomicU64::new(1),
            conn: Mutex::new(None),
        }
    }

    /// Returns the ordered socket/pipe candidate list this client will try.
    pub fn candidates(&self) -> &[PathBuf] {
        &self.candidates
    }

    /// Sends an [`McpOp`] over localhost IPC with the specified `profile` and
    /// enforces the appropriate per-operation timeout.
    pub async fn call(&self, profile: McpProfile, op: McpOp) -> Result<McpResult, IpcError> {
        let timeout = match op {
            McpOp::ScreenCapture { .. } => CAPTURE_REQUEST_TIMEOUT,
            _ => CONTROL_REQUEST_TIMEOUT,
        };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = McpIpcRequest {
            id,
            version: IPC_PROTOCOL_VERSION,
            profile,
            op,
        };

        let mut encoded =
            serde_json::to_vec(&req).map_err(|err| IpcError::Framing(err.to_string()))?;
        if encoded.len() > MAX_IPC_REQUEST_BYTES {
            return Err(IpcError::Framing(format!(
                "request exceeds {MAX_IPC_REQUEST_BYTES} bytes ({} bytes)",
                encoded.len()
            )));
        }
        if encoded.contains(&b'\n') {
            return Err(IpcError::Framing(
                "serialized request unexpectedly contains newline".to_owned(),
            ));
        }
        encoded.push(b'\n');

        let mut guard = self.conn.lock().await;
        if guard.is_none() {
            let conn = self.connect_any().await?;
            *guard = Some(conn);
        }

        let Some(conn) = guard.as_mut() else {
            return Err(IpcError::Connect("no active IPC connection".to_owned()));
        };

        let exchange = tokio::time::timeout(timeout, exchange_frame(&mut conn.reader, &encoded));
        let line = match exchange.await {
            Ok(Ok(line)) => line,
            Ok(Err(err)) => {
                // Drop broken connection so the next request reconnects cleanly.
                *guard = None;
                return Err(err);
            }
            Err(_) => {
                // Drop timed-out connection so stale responses cannot desync ids.
                *guard = None;
                return Err(IpcError::Timeout(timeout));
            }
        };

        let resp: McpIpcResponse = serde_json::from_slice(&line)
            .map_err(|err| IpcError::Framing(format!("invalid response JSON: {err}")))?;
        if resp.id != id {
            *guard = None;
            return Err(IpcError::Protocol(format!(
                "response id mismatch (expected {id}, got {})",
                resp.id
            )));
        }
        if !resp.ok {
            let err = resp.error.unwrap_or_else(|| {
                McpIpcError::new(
                    rubylight_native_api::mcp_ipc::McpErrorCode::Internal,
                    "bridge returned ok=false without an error payload",
                )
            });
            return Err(IpcError::Remote(err));
        }
        resp.result.ok_or_else(|| {
            IpcError::Protocol("bridge returned ok=true without a result payload".to_owned())
        })
    }

    async fn connect_any(&self) -> Result<FramedConn, IpcError> {
        if self.candidates.is_empty() {
            return Err(IpcError::Connect(
                "no IPC socket candidates configured for this platform".to_owned(),
            ));
        }
        let mut errors = Vec::new();
        for path in &self.candidates {
            match connect_path(path).await {
                Ok(stream) => {
                    return Ok(FramedConn {
                        reader: BufReader::new(stream),
                        _path: path.clone(),
                    });
                }
                Err(err) => {
                    errors.push(format!("{}: {err}", path.display()));
                }
            }
        }
        Err(IpcError::Connect(errors.join("; ")))
    }
}

async fn exchange_frame(
    reader: &mut BufReader<Box<dyn AsyncIpcStream>>,
    request_line: &[u8],
) -> Result<Vec<u8>, IpcError> {
    reader.get_mut().write_all(request_line).await?;
    reader.get_mut().flush().await?;
    read_bounded_line(reader, MAX_IPC_RESPONSE_BYTES).await
}

async fn read_bounded_line<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Vec<u8>, IpcError> {
    let mut out = Vec::new();
    loop {
        let buf = reader.fill_buf().await?;
        if buf.is_empty() {
            if out.is_empty() {
                return Err(IpcError::Io(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "IPC bridge closed connection",
                )));
            }
            return Err(IpcError::Framing(
                "IPC bridge closed connection mid-frame".to_owned(),
            ));
        }

        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            if out.len() + pos > max_bytes {
                reader.consume(pos + 1);
                return Err(IpcError::Framing(format!(
                    "response exceeds {max_bytes} bytes"
                )));
            }
            out.extend_from_slice(&buf[..pos]);
            reader.consume(pos + 1);
            if out.last() == Some(&b'\r') {
                out.pop();
            }
            return Ok(out);
        }

        let chunk_len = buf.len();
        if out.len() + chunk_len > max_bytes {
            return Err(IpcError::Framing(format!(
                "response exceeds {max_bytes} bytes"
            )));
        }
        out.extend_from_slice(buf);
        reader.consume(chunk_len);
    }
}
