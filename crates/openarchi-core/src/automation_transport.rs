//! Platform-independent automation transport: one JSON request per line in,
//! one JSON response per line out, over any `Read`/`Write` pair.
//!
//! The transport owns no listener, no thread, no GPU/egui state and no
//! `cfg(unix)` dependency, so the same code serves a local pipe, a container
//! stdin/stdout, or a Windows pipe. Request dispatch, host execution, write
//! grants, Repository coupling and error responses are reused verbatim from
//! [`crate::automation_ipc`]: this module is only the framing loop.

use crate::{
    application_host::ApplicationHost, automation_ipc::Endpoint, project_repository::Repository,
};
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};

/// Largest accepted request frame. Matches the desktop socket contract.
pub const MAX_REQUEST_FRAME_BYTES: usize = 262_144;

/// Headless session configuration. Nothing here is platform specific.
#[derive(Clone, Debug, Default)]
pub struct HeadlessOptions {
    /// Enable the shared write grant. An explicit CLI/MCP invocation is the
    /// local user's authorization; the desktop keeps its own opt-in.
    pub write_enabled: bool,
    /// Absolute durable operation-journal directory (required for writes).
    pub journal_directory: Option<std::path::PathBuf>,
    /// Absolute directory that bounds `save_project`/`reopen_project`.
    pub file_root: Option<std::path::PathBuf>,
}

impl HeadlessOptions {
    /// Local trusted invocation: writes enabled, journal and file scope inside
    /// the caller-provided configuration root.
    pub fn local(root: impl Into<std::path::PathBuf>) -> Self {
        let root = root.into();
        Self {
            write_enabled: true,
            journal_directory: Some(root.join("automation-journal")),
            file_root: Some(root),
        }
    }
}

/// Line-delimited JSON transport bound to one in-memory [`ApplicationHost`].
pub struct HeadlessTransport<'a> {
    host: &'a mut ApplicationHost,
    repository: Option<&'a Repository>,
    endpoint: Endpoint,
    stopped: bool,
    served: u64,
}

impl<'a> HeadlessTransport<'a> {
    /// Attach to an already constructed host. Never opens a window, socket or
    /// worker thread; the caller keeps ownership of the host for the session.
    pub fn attach(
        host: &'a mut ApplicationHost,
        repository: Option<&'a Repository>,
        options: HeadlessOptions,
    ) -> io::Result<Self> {
        let endpoint = Endpoint::attach_headless(
            options.write_enabled,
            options.journal_directory,
            options.file_root,
            host,
        )?;
        Ok(Self {
            host,
            repository,
            endpoint,
            stopped: false,
            served: 0,
        })
    }

    /// Bind the headless file scope to the currently opened document so that a
    /// later `save_project`/`reopen_project` can verify the original file.
    pub fn bind_file(&mut self, path: impl Into<std::path::PathBuf>) {
        self.endpoint.bind_headless_file(path.into());
    }

    /// Mutable host access for native setup between requests.
    pub fn host(&mut self) -> &mut ApplicationHost {
        self.host
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// Number of frames answered so far.
    pub fn served(&self) -> u64 {
        self.served
    }

    /// Dispatch exactly one request frame. Errors are always JSON responses,
    /// never a panic and never a partially written protocol line.
    pub fn handle_line(&mut self, line: &[u8]) -> Value {
        self.served = self.served.saturating_add(1);
        self.endpoint.request(line, self.host, self.repository)
    }

    /// Read request frames until EOF, answering each one. Returns the number of
    /// answered frames after a graceful end of input.
    pub fn serve<R: BufRead, W: Write>(&mut self, mut input: R, mut output: W) -> io::Result<u64> {
        let mut frame = Vec::new();
        loop {
            frame.clear();
            let read = input.read_until(b'\n', &mut frame)?;
            if read == 0 {
                break;
            }
            if frame.iter().all(|b| b.is_ascii_whitespace()) {
                continue;
            }
            let response = if frame.len() > MAX_REQUEST_FRAME_BYTES {
                json!({"error":{"code":"INVALID_FRAME","message":format!(
                    "Request frame exceeds {MAX_REQUEST_FRAME_BYTES} bytes")}})
            } else {
                self.handle_line(&frame)
            };
            write_frame(&mut output, &response)?;
            if self.stopped {
                break;
            }
        }
        self.stopped = true;
        Ok(self.served)
    }

    /// Explicit graceful shutdown: refuse further frames and drop the session.
    /// Pending host work is never killed; it simply stops being polled.
    pub fn shutdown(&mut self) {
        self.stopped = true;
    }
}

/// Serialize one response as a single protocol line and flush it. The stdout
/// protocol stream stays pure: callers must log to stderr only.
pub fn write_frame<W: Write>(output: &mut W, value: &Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    output.write_all(&bytes)?;
    output.write_all(b"\n")?;
    output.flush()
}
