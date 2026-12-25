//! User-facing control of the existing local MCP adapter and native endpoint.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    process::{Child, Command, Stdio},
    time::Duration,
};

/// Ask the adapter to stop, give it a bounded grace period to release its
/// listener, then force-kill. Works on every platform: the POSIX process-group
/// signal is `cfg(unix)` and the portable `Child::kill` covers everything else,
/// so no caller has to fall back to a POSIX-only API.
fn terminate_adapter(child: &mut Child) {
    #[cfg(unix)]
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGTERM);
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => break,
        }
    }
    // Timed out (or the wait failed): force the whole adapter tree down. Every
    // adapter starts in its own process group, so killing only uv would leave
    // its Python descendant listening; never signal the application's group.
    #[cfg(unix)]
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}
fn adapter_error_tail(log: &str) -> String {
    log.lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("No adapter log")
        .chars()
        .take(300)
        .collect()
}

fn short_runtime_path() -> PathBuf {
    std::env::temp_dir().join(format!(
        "oa-mcp-{}",
        &crate::storage::new_document_identity()[..8]
    ))
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    enabled: bool,
    port: u16,
    project_dir: String,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 17890,
            project_dir: crate::platform::documents_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("OpenArchi Projects")
                .display()
                .to_string(),
        }
    }
}
#[derive(Default)]
pub(super) struct McpSettings {
    pub(super) open: bool,
    preferences: Preferences,
    child: Option<Child>,
    runtime: Option<PathBuf>,
    error: String,
    token: String,
    owns_endpoint: bool,
    pub(super) managed: bool,
    pub(super) authorized_project: Option<String>,
    /// One-shot in-memory UI prompt set after a remote read-only write refusal.
    /// Bound to document session + project identity; never persisted.
    pub(super) write_request_pending: Option<(u64, String)>,
    cleanup_status: String,
}
impl Drop for McpSettings {
    fn drop(&mut self) {
        self.shutdown();
    }
}
impl McpSettings {
    /// Terminate the Python MCP adapter we started and wait for it so its
    /// loopback listener is released before the process exits. Returns a
    /// structured, credential-free record for the exit log.
    pub(super) fn shutdown(&mut self) -> serde_json::Value {
        let Some(mut child) = self.child.take() else {
            return serde_json::json!({"adapter_was_running": false});
        };
        let pid = child.id();
        terminate_adapter(&mut child);
        serde_json::json!({
            "adapter_was_running": true,
            "adapter_pid": pid,
            "released_ports": [self.preferences.port],
        })
    }
    fn persist(&self) -> Result<(), String> {
        let directory =
            crate::platform::config_dir().ok_or("Configuration directory unavailable")?;
        fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec_pretty(&self.preferences).map_err(|e| e.to_string())?;
        fs::write(directory.join("mcp-settings.json"), bytes).map_err(|e| e.to_string())
    }
    fn status(&mut self) -> serde_json::Value {
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(Some(status)) => {
                    #[cfg(unix)]
                    unsafe {
                        libc::kill(-(child.id() as i32), libc::SIGKILL);
                    }
                    self.error = format!(
                        "MCP adapter exited: {status}. {}",
                        adapter_error_tail(
                            &self
                                .runtime
                                .as_ref()
                                .and_then(|p| fs::read_to_string(p.join("adapter.log")).ok())
                                .unwrap_or_default()
                        )
                    );
                    self.child = None;
                }
                Err(e) => {
                    self.error = e.to_string();
                    self.child = None;
                }
                _ => {}
            }
        }
        if self.child.is_none() {
            return serde_json::Value::Null;
        }
        self.runtime
            .as_ref()
            .and_then(|p| fs::read(p.join("status.json")).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.preferences.port)
    }
    fn client_config(&self) -> String {
        serde_json::to_string_pretty(&serde_json::json!({"mcpServers":{"openarchi":{"type":"http","url":self.url(),"headers":{"Authorization":format!("Bearer {}", self.token)}}}})).unwrap()
    }
}
impl AtelierApp {
    #[cfg(unix)]
    pub(super) fn mcp_file_scope(&self) -> Option<Result<PathBuf, &'static str>> {
        self.mcp_file_scope_with_endpoint(self.automation.is_some())
    }
    #[cfg(unix)]
    pub(super) fn mcp_file_scope_with_endpoint(
        &self,
        endpoint_active: bool,
    ) -> Option<Result<PathBuf, &'static str>> {
        if !self.mcp_settings.managed {
            return None;
        }
        Some(
            if !endpoint_active
                || self.mcp_settings.authorized_project.as_deref()
                    != Some(self.host.document.editor.project_identity())
            {
                Err("WRITE_NOT_AUTHORIZED")
            } else {
                PathBuf::from(&self.mcp_settings.preferences.project_dir)
                    .canonicalize()
                    .map_err(|_| "FILE_SCOPE_NOT_CONFIGURED")
            },
        )
    }
    /// Human-readable detail for a managed save scope refusal. The error code
    /// and the security gate stay unchanged; only the message/fix_hint explains
    /// which of the three checks refused the write.
    #[cfg(unix)]
    #[allow(dead_code)]
    pub(super) fn mcp_scope_error(&self, code: &str) -> serde_json::Value {
        self.mcp_scope_error_with_endpoint(code, self.automation.is_some())
    }
    #[cfg(unix)]
    pub(super) fn mcp_scope_error_with_endpoint(
        &self,
        code: &str,
        endpoint_active: bool,
    ) -> serde_json::Value {
        use serde_json::json;
        let project_name = &self.host.document.editor.project.name;
        let project_dir = &self.mcp_settings.preferences.project_dir;
        let (message, fix_hint) = match code {
            "WRITE_NOT_AUTHORIZED" => {
                if !self.mcp_settings.preferences.enabled {
                    (
                        "Save refused: the MCP service global write switch is off (write_enabled=false).".to_owned(),
                        "Open MCP Settings, start the MCP service and turn on its write permission.".to_owned(),
                    )
                } else if self.mcp_settings.authorized_project.as_deref()
                    != Some(self.host.document.editor.project_identity())
                {
                    (
                        format!(
                            "Save refused: MCP is running but project {project_name:?} has not been granted AI write access."
                        ),
                        "In MCP Settings enable 'Allow AI to modify this project' for the current project; switching documents revokes it.".to_owned(),
                    )
                } else if !endpoint_active {
                    (
                        "Save refused: no active native automation endpoint is running for this session.".to_owned(),
                        "Open MCP Settings, start the MCP service, or verify the local native socket is alive before retrying.".to_owned(),
                    )
                } else {
                    (
                        "Save refused: the native write gate is closed for this session.".to_owned(),
                        "Re-grant AI write access from MCP Settings and retry without an intervening native edit.".to_owned(),
                    )
                }
            }
            "FILE_SCOPE_NOT_CONFIGURED" => (
                format!(
                    "Save refused: the managed project folder {project_dir:?} is not configured or cannot be resolved."
                ),
                "Choose an existing absolute project folder in MCP Settings. This is a path-scope check, not the write-permission switch.".to_owned(),
            ),
            _ => (
                "Save refused by the managed file-scope check.".to_owned(),
                "Use a plain file name without folders or '..' and confirm the managed project folder.".to_owned(),
            ),
        };
        json!({"error":{"code":code,"message":message,"fix_hint":fix_hint}})
    }
    pub(super) fn initialize_mcp_settings(&mut self, ctx: &Context) {
        if let Some(directory) = crate::platform::config_dir() {
            if let Ok(bytes) = fs::read(directory.join("mcp-settings.json")) {
                match serde_json::from_slice(&bytes) {
                    Ok(preferences) => self.mcp_settings.preferences = preferences,
                    Err(e) => self.mcp_settings.error = e.to_string(),
                }
            }
        }
        if self.mcp_settings.preferences.enabled {
            self.start_mcp_settings(ctx);
        }
    }
    #[cfg(unix)]
    fn start_mcp_settings(&mut self, ctx: &Context) {
        if self.mcp_settings.child.is_some() {
            return;
        }
        let result = (|| -> Result<(), String> {
            use std::io::{Read, Write};
            use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
            self.mcp_settings.managed = true;
            let prefs = &self.mcp_settings.preferences;
            if prefs.port < 1024 {
                return Err("Port must be between 1024 and 65535".into());
            }
            let project_dir = PathBuf::from(&prefs.project_dir);
            if !project_dir.is_absolute() {
                return Err("Choose an absolute project folder".into());
            }
            fs::create_dir_all(&project_dir).map_err(|e| e.to_string())?;
            let directory =
                crate::platform::config_dir().ok_or("Configuration directory unavailable")?;
            fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
            let token_file = directory.join("mcp-token");
            if !token_file.exists() {
                let mut random = [0u8; 32];
                fs::File::open("/dev/urandom")
                    .and_then(|mut f| f.read_exact(&mut random))
                    .map_err(|e| e.to_string())?;
                let token: String = random.iter().map(|b| format!("{b:02x}")).collect();
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&token_file)
                    .map_err(|e| e.to_string())?;
                file.write_all(token.as_bytes())
                    .map_err(|e| e.to_string())?;
            }
            let metadata = fs::symlink_metadata(&token_file).map_err(|e| e.to_string())?;
            if !metadata.is_file()
                || metadata.file_type().is_symlink()
                || metadata.permissions().mode() & 0o077 != 0
            {
                return Err("MCP token must be a private regular file".into());
            }
            self.mcp_settings.token = fs::read_to_string(&token_file).map_err(|e| e.to_string())?;
            // macOS sun_path is only 104 bytes. Preferences may live at a long
            // user-selected path; keep transient IPC below a short private root.
            let runtime = short_runtime_path();
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&runtime)
                .map_err(|e| e.to_string())?;
            fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700))
                .map_err(|e| e.to_string())?;
            if self.automation.is_none() {
                let mut endpoint = crate::automation_ipc::Endpoint::bind_for_host(
                    runtime.join("ipc/app.sock"),
                    false,
                    Some(
                        std::env::var_os("OPENARCHI_AUTOMATION_JOURNAL_DIR")
                            .map(PathBuf::from)
                            .unwrap_or_else(|| directory.join("automation-journal")),
                    ),
                    &mut self.host,
                )
                .map_err(|e| e.to_string())?;
                let wake = ctx.clone();
                endpoint.set_wake(move || wake.request_repaint());
                self.automation = Some(endpoint);
                self.mcp_settings.owns_endpoint = true;
            }
            self.automation
                .as_mut()
                .unwrap()
                .set_write_enabled(false, &self.host.document.editor);
            self.mcp_settings.authorized_project = None;
            self.mcp_settings.write_request_pending = None;
            let socket = self.automation.as_ref().unwrap().socket_path().to_owned();
            let bundle = std::env::current_exe().ok().and_then(|p| {
                p.parent()?
                    .parent()
                    .map(|p| p.join("Resources/OpenArchiMCP"))
            });
            // Packaged builds resolve the adapter from the bundle above; source
            // checkouts resolve it from the working directory so a release
            // binary never embeds the build machine's absolute path.
            let root = bundle
                .filter(|p| p.join("tools/mcp-adapter/server.py").is_file())
                .unwrap_or_else(|| {
                    std::env::current_dir()
                        .ok()
                        .filter(|p| p.join("tools/mcp-adapter/server.py").is_file())
                        .unwrap_or_else(|| PathBuf::from("."))
                });
            let adapter = root.join("tools/mcp-adapter");
            let mut command = if adapter.join(".venv/bin/python").is_file() {
                Command::new(adapter.join(".venv/bin/python"))
            } else {
                let home = std::env::var_os("HOME").map(PathBuf::from);
                let uv = home
                    .map(|h| h.join(".local/bin/uv"))
                    .filter(|p| p.is_file())
                    .unwrap_or_else(|| PathBuf::from("uv"));
                let mut command = Command::new(uv);
                command
                    .args(["run", "--offline", "--locked", "--project"])
                    .arg(&adapter)
                    .args(["python", "-B"]);
                command.env("UV_PROJECT_ENVIRONMENT", directory.join("mcp-python"));
                command
            };
            let log = fs::File::create(runtime.join("adapter.log")).map_err(|e| e.to_string())?;
            use std::os::unix::process::CommandExt;
            command.process_group(0);
            command.arg("-B");
            // uv already supplies python -B; repeated -B is valid for Python.
            command
                .arg(adapter.join("server.py"))
                .arg("--socket")
                .arg(socket)
                .arg("--http-port")
                .arg(prefs.port.to_string())
                .arg("--token-file")
                .arg(token_file)
                .arg("--status-file")
                .arg(runtime.join("status.json"));
            command
                .env("PYTHONDONTWRITEBYTECODE", "1")
                // A private pipe (never written) is the cross-platform parent
                // lifeline: when this process dies the OS closes the write end,
                // the adapter reads EOF on stdin and self-terminates instead of
                // leaving an orphan bound to the loopback port. Never `/dev/null`,
                // which would look like an immediate EOF and quit at startup.
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(log);
            self.mcp_settings.child = Some(
                command
                    .spawn()
                    .map_err(|e| format!("MCP runtime unavailable: {e}"))?,
            );
            self.mcp_settings.runtime = Some(runtime);
            self.mcp_settings.preferences.enabled = true;
            self.mcp_settings.persist()?;
            Ok(())
        })();
        self.mcp_settings.error = result.err().unwrap_or_default();
    }
    #[cfg(not(unix))]
    fn start_mcp_settings(&mut self, _ctx: &Context) {
        self.mcp_settings.error = "MCP local transport is unavailable on this platform".into();
    }
    fn stop_mcp_settings(&mut self) {
        if let Some(mut child) = self.mcp_settings.child.take() {
            terminate_adapter(&mut child);
        }
        #[cfg(unix)]
        {
            if let Some(endpoint) = &mut self.automation {
                endpoint.set_write_enabled(false, &self.host.document.editor);
            }
            if self.mcp_settings.owns_endpoint {
                self.automation = None;
                self.mcp_settings.owns_endpoint = false;
            }
        }
        self.mcp_settings.authorized_project = None;
        self.mcp_settings.write_request_pending = None;
        self.mcp_settings.preferences.enabled = false;
        if let Err(e) = self.mcp_settings.persist() {
            self.mcp_settings.error = e;
        }
    }
    pub(super) fn note_object_task_consent(&mut self, allowed: bool) {
        self.mcp_settings.authorized_project =
            allowed.then(|| self.host.document.editor.project_identity().to_owned());
    }
    pub(super) fn refresh_mcp_permissions(&mut self) {
        let _ = self.mcp_settings.status();
        #[cfg(unix)]
        {
            if let Some((session, project)) = self.mcp_settings.write_request_pending.clone() {
                let session_now = self.host.document.editor.document_session();
                let project_now = self.host.document.editor.project_identity().to_owned();
                let writable = self
                    .automation
                    .as_mut()
                    .is_some_and(|e| e.changes().enabled());
                if self.automation.is_none()
                    || session != session_now
                    || project != project_now
                    || writable
                {
                    self.mcp_settings.write_request_pending = None;
                }
            }
        }
        #[cfg(unix)]
        if self.mcp_settings.managed
            && (self.automation.is_none()
                || self
                    .mcp_settings
                    .authorized_project
                    .as_deref()
                    .is_some_and(|id| id != self.host.document.editor.project_identity()))
        {
            if let Some(endpoint) = &mut self.automation {
                endpoint.set_write_enabled(false, &self.host.document.editor);
            }
            self.mcp_settings.authorized_project = None;
        }
    }
    fn local_stdio_available(&self) -> bool {
        #[cfg(unix)]
        {
            self.automation.is_some()
        }
        #[cfg(not(unix))]
        {
            false
        }
    }
    /// The user may always authorize while the local Unix socket is alive,
    /// even when the optional HTTP adapter process is absent or has exited.
    fn can_authorize_mcp_writes(&self, listening: bool) -> bool {
        listening || self.local_stdio_available()
    }
    /// Same native authorization path used by the MCP settings checkbox.
    pub(super) fn set_ai_project_write_access(&mut self, writable: bool) {
        #[cfg(unix)]
        {
            if let Some(endpoint) = &mut self.automation {
                endpoint.set_write_enabled(writable, &self.host.document.editor);
            }
            self.mcp_settings.authorized_project =
                writable.then(|| self.host.document.editor.project_identity().to_owned());
            self.mcp_settings.write_request_pending = None;
        }
        #[cfg(not(unix))]
        {
            let _ = writable;
        }
    }
    pub(super) fn authorize_ai_project_write(&mut self) {
        self.set_ai_project_write_access(true);
    }
    pub(super) fn ignore_ai_project_write_request(&mut self) {
        self.mcp_settings.write_request_pending = None;
    }
    #[cfg(unix)]
    fn ai_write_enabled(&mut self) -> bool {
        self.automation
            .as_mut()
            .is_some_and(|endpoint| endpoint.changes().enabled())
    }
    /// Small high-contrast chip for the top bar; clicking opens MCP settings.
    pub(super) fn ai_access_chip(&mut self, ui: &mut Ui) {
        #[cfg(unix)]
        {
            let writable = self.ai_write_enabled();
            let (label, ink, border, tip) = if writable {
                (
                    "AI writable",
                    theme::SUCCESS,
                    theme::SUCCESS,
                    "External AI can edit this project (manual locks stay protected). Click to open MCP Settings.",
                )
            } else {
                (
                    "AI read-only",
                    theme::WARNING,
                    theme::WARNING,
                    "External AI is read-only (human editing is unaffected). Click to open MCP Settings.",
                )
            };
            let response = ui.add(
                Button::new(
                    RichText::new(self.language.translate(label))
                        .small()
                        .strong()
                        .color(ink),
                )
                .fill(theme::PANEL_ALT)
                .stroke(Stroke::new(1.0, border))
                .corner_radius(theme::RADIUS_PILL),
            );
            if response
                .on_hover_text(self.language.translate(tip))
                .clicked()
            {
                self.mcp_settings.open = true;
            }
        }
        #[cfg(not(unix))]
        {
            let _ = ui;
        }
    }
    /// Non-blocking top banner: a read-only remote write attempt asks the user
    /// for the current project's write grant. No model or recovery writes.
    pub(super) fn agent_write_request_banner(&mut self, ui: &mut Ui) {
        #[cfg(unix)]
        {
            if self.mcp_settings.write_request_pending.is_none() {
                return;
            }
            let language = self.language;
            egui::Panel::top("agent_write_request_banner")
                .frame(
                    Frame::new()
                        .fill(Color32::from_rgb(125, 74, 12))
                        .inner_margin(Margin::symmetric(12, 6)),
                )
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(
                                language.translate("External agent requests to edit this project"),
                            )
                            .strong()
                            .color(Color32::WHITE),
                        );
                        if ui
                            .add(
                                Button::new(
                                    RichText::new(language.translate("Allow current project"))
                                        .strong()
                                        .color(Color32::BLACK),
                                )
                                .fill(Color32::from_rgb(255, 214, 92))
                                .stroke(Stroke::new(1.0, Color32::WHITE))
                                .corner_radius(4),
                            )
                            .clicked()
                        {
                            self.authorize_ai_project_write();
                        }
                        if ui
                            .add(
                                Button::new(
                                    RichText::new(language.translate("Ignore"))
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(Color32::from_rgb(88, 44, 26))
                                .stroke(Stroke::new(1.0, Color32::WHITE))
                                .corner_radius(4),
                            )
                            .clicked()
                        {
                            self.ignore_ai_project_write_request();
                        }
                    });
                });
        }
        #[cfg(not(unix))]
        {
            let _ = ui;
        }
    }
    pub(super) fn cleanup_expired_automation_logs(&mut self) {
        let result = self
            .host
            .operations
            .borrow_mut()
            .cleanup_expired_journals(&self.host.document.editor);
        match result {
            Ok(summary) => {
                let message = format!(
                    "{}: {} ({}, {}: {}, {}: {})",
                    self.language.translate("Automation logs cleaned"),
                    summary.compacted_records,
                    self.language.translate("compacted"),
                    self.language.translate("archived removed"),
                    summary.cleared_archived_records + summary.removed_archive_files,
                    self.language.translate("reclaimed bytes"),
                    summary.reclaimed_bytes
                );
                self.mcp_settings.cleanup_status = message.clone();
                self.automation_feedback = message;
            }
            Err(error) => {
                let message = format!("{}: {error}", self.language.translate("Log cleanup failed"));
                self.mcp_settings.cleanup_status = message.clone();
                self.automation_feedback = message;
            }
        }
    }
    pub(super) fn mcp_settings_window(&mut self, ctx: &Context) {
        let status = self.mcp_settings.status();
        #[cfg(unix)]
        if self
            .mcp_settings
            .authorized_project
            .as_deref()
            .is_some_and(|id| id != self.host.document.editor.project_identity())
        {
            if let Some(endpoint) = &mut self.automation {
                endpoint.set_write_enabled(false, &self.host.document.editor);
            }
            self.mcp_settings.authorized_project = None;
        }
        if !self.mcp_settings.open {
            return;
        }
        let language = self.language;
        let mut open = true;
        Window::new(language.translate("MCP Settings…")).id(Id::new("mcp_settings")).open(&mut open).default_width(590.).resizable(true).show(ctx, |ui| {
            ui.label(language.translate("Connect an external AI agent to the current project."));
            ui.label(format!("{}: {}", language.translate("Current project"), self.host.document.editor.project.name));
            let running = self.mcp_settings.child.is_some();
            let listening = running && status["listening"] == true;
            let state = if listening { if status["requests"].as_u64().unwrap_or(0)>0 { "Listening · requests received" } else { "Listening · waiting for an agent" } } else if running { "Starting MCP service…" } else if self.local_stdio_available() { "HTTP is off · local stdio available" } else { "MCP service is off" };
            ui.strong(language.translate(state));
            if running { ui.label(format!("{}: {}",language.translate("Authenticated requests"),status["requests"].as_u64().unwrap_or(0))); }
            ui.horizontal(|ui| {
                if !running && ui.button(language.translate("Start MCP service")).clicked() { self.start_mcp_settings(ctx); }
                if (running || self.mcp_settings.preferences.enabled || self.mcp_settings.owns_endpoint) && ui.button(language.translate("Stop MCP service")).clicked() { self.stop_mcp_settings(); }
            });
            ui.separator();
            ui.label(language.translate("Local connection · Streamable HTTP"));
            ui.horizontal_wrapped(|ui| {
                ui.monospace(self.mcp_settings.url());
                if ui.add_enabled(listening, Button::new(language.translate("Copy MCP address"))).clicked() { ctx.copy_text(self.mcp_settings.url()); }
            });
            ui.label(language.translate("Bearer authentication is required. The configuration includes your private connection token."));
            ui.horizontal(|ui| {
                if ui.add_enabled(listening, Button::new(language.translate("Copy MCP configuration"))).clicked() { ctx.copy_text(self.mcp_settings.client_config()); }
                if ui.add_enabled(listening, Button::new(language.translate("Copy connection token"))).clicked() { ctx.copy_text(self.mcp_settings.token.clone()); }
            });
            if ui.add_enabled(listening, Button::new(language.translate("Copy Codex configuration"))).clicked() {
                ctx.copy_text(format!("[mcp_servers.openarchi]\nurl = {:?}\nhttp_headers = {{ Authorization = {:?} }}\n", self.mcp_settings.url(), format!("Bearer {}", self.mcp_settings.token)));
            }
            ui.label(language.translate("In your agent, add a Streamable HTTP MCP server using this address and Bearer token."));
            ui.add_enabled_ui(!running, |ui| {
                ui.horizontal(|ui| { ui.label(language.translate("MCP port")); ui.add(DragValue::new(&mut self.mcp_settings.preferences.port).range(1024..=65535)); });
                ui.label(language.translate("MCP project save folder"));
                ui.horizontal(|ui| {
                    ui.add(TextEdit::singleline(&mut self.mcp_settings.preferences.project_dir).desired_width(420.));
                    if ui.button(language.translate("Choose folder…")).clicked() {
                        if let Some(path) = rfd::FileDialog::new().pick_folder() { self.mcp_settings.preferences.project_dir = path.display().to_string(); }
                    }
                });
            });
            ui.label(language.translate("Stop the service before changing the port or folder. Start it to save these settings."));
            #[cfg(unix)] {
                let can_authorize = self.can_authorize_mcp_writes(listening);
                let mut writable = self.automation.as_mut().is_some_and(|e| e.changes().enabled());
                let task_control=self.host.operations.borrow().requires_object_task_control(&self.host.document.editor);
                if task_control {ui.label(language.translate("Use the original object task controls to resume its scope"));}
                let mut toggled = false;
                Frame::new()
                    .fill(Color32::from_rgb(28, 74, 96))
                    .stroke(Stroke::new(1.5, Color32::from_rgb(132, 208, 244)))
                    .corner_radius(5)
                    .inner_margin(Margin::symmetric(9, 7))
                    .show(ui, |ui| {
                        toggled = ui
                            .add_enabled(
                                can_authorize && (!task_control || writable),
                                Checkbox::new(
                                    &mut writable,
                                    RichText::new(language.translate("Allow AI to modify this project"))
                                        .strong()
                                        .size(15.0)
                                        .color(Color32::WHITE),
                                ),
                            )
                            .changed();
                    });
                if toggled {
                    self.set_ai_project_write_access(writable);
                }
                ui.label(language.translate("Starts read-only. Write permission resets when the app restarts or another project opens."));
                if self.automation.as_mut().is_some_and(|e| { let changes=e.changes(); changes.enabled() && changes.write_authorization(&self.host.document.editor).is_err() }) {
                    ui.label(language.translate("Remote writes paused after a model edit. Reading a new revision does not renew permission."));
                    if ui.add_enabled(can_authorize&&!task_control, Button::new(language.translate("Authorize the current model state"))).clicked() {
                        self.set_ai_project_write_access(true);
                    }
                }

                if let Some(endpoint) = &self.automation {
                    ui.collapsing(language.translate("Advanced · local stdio adapter"), |ui| { ui.monospace(endpoint.socket_path().display().to_string()); ui.label(language.translate("Existing stdio clients can use this native socket through the OpenArchi MCP adapter.")); });
                }
            }
            if !self.mcp_settings.error.is_empty() { ui.separator(); ui.label(language.translate("MCP service error")); ui.label(&self.mcp_settings.error); ui.label(language.translate("Check the port and local Python/uv runtime. No dependencies are downloaded automatically.")); }
            ui.horizontal_wrapped(|ui| {
                if ui.button(language.translate("AI Operations…")).clicked() {
                    self.automation_window = true;
                }
                if ui
                    .button(language.translate("Clean expired automation logs"))
                    .clicked()
                {
                    self.cleanup_expired_automation_logs();
                }
            });
            if !self.mcp_settings.cleanup_status.is_empty() {
                ui.label(
                    RichText::new(&self.mcp_settings.cleanup_status)
                        .small()
                        .color(theme::MUTED),
                );
            }
        });
        self.mcp_settings.open = open;
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(unix)]
    fn stopping_adapter_terminates_its_owned_process_group() {
        use std::os::unix::process::CommandExt;
        let mut child = Command::new("/bin/sh")
            .args(["-c", "sleep 30 & wait"])
            .process_group(0)
            .spawn()
            .unwrap();
        assert_eq!(
            unsafe { libc::getpgid(child.id() as i32) },
            child.id() as i32
        );
        terminate_adapter(&mut child);
        assert!(child.try_wait().unwrap().is_some());
        assert_eq!(
            adapter_error_tail("Traceback\nnoise\nOSError: Address already in use\n"),
            "OSError: Address already in use"
        );
    }
    #[test]
    fn native_socket_stays_below_macos_path_limit() {
        let a = short_runtime_path();
        let b = short_runtime_path();
        assert_ne!(a, b);
        assert!(a.join("ipc/app.sock").as_os_str().len() < 80);
        assert!(!a.to_string_lossy().contains("Application Support"));
    }
    #[test]
    fn mcp_menu_is_bilingual_and_does_not_edit_project() {
        let ctx = Context::default();
        let mut app = AtelierApp::from_renderer(None, "test".into());
        let original = app.host.document.editor.project.clone();
        let session = app.host.document.editor.document_session();
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            app.language = language;
            app.open_command_preview("MCP Settings…".into());
            assert!(app.mcp_settings.open);
            app.mcp_settings.preferences.enabled = true;
            let mut output = None;
            for _ in 0..2 {
                let mut frame = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400., 1000.))),
                        ..Default::default()
                    },
                    |ui| {
                        app.mcp_settings_window(ui.ctx());
                    },
                );
                frame.textures_delta.clear();
                output = Some(frame);
            }
            let mut text = Vec::new();
            super::super::ui_tests::collect_text(&output.unwrap().shapes, &mut text);
            assert!(
                text.iter()
                    .any(|s| s == language.translate("MCP service is off")),
                "{text:?}"
            );
            assert!(
                text.iter()
                    .any(|s| s == language.translate("Start MCP service"))
            );
            assert!(text.iter().any(|s| s.contains("127.0.0.1:17890/mcp")));
            assert!(
                text.iter()
                    .any(|s| s == language.translate("Stop MCP service")),
                "a failed auto-start must remain stoppable"
            );
            assert_eq!(app.host.document.editor.project, original);
            assert_eq!(app.host.document.editor.document_session(), session);
            assert!(!app.host.document.editor.dirty());
        }
    }
    #[test]
    #[cfg(unix)]
    fn managed_stopped_service_cannot_fall_back_to_environment_write_permission() {
        let mut app = AtelierApp::from_renderer(None, "test".into());
        assert!(app.mcp_file_scope().is_none());
        app.mcp_settings.managed = true;
        app.mcp_settings.authorized_project =
            Some(app.host.document.editor.project_identity().to_owned());
        assert!(matches!(
            app.mcp_file_scope(),
            Some(Err("WRITE_NOT_AUTHORIZED"))
        ));
        app.refresh_mcp_permissions();
        assert!(app.mcp_settings.authorized_project.is_none());
        let serialized = serde_json::to_value(&app.mcp_settings.preferences).unwrap();
        assert!(serialized.get("authorized_project").is_none());
        assert!(serialized.get("token").is_none());
    }
    #[test]
    #[cfg(unix)]
    fn http_adapter_down_keeps_local_socket_authorization_and_file_scope_usable() {
        let mut app = AtelierApp::from_renderer(None, "test".into());
        let root = std::env::temp_dir().join(format!(
            "oa-mcp-socket-auth-{}",
            &crate::storage::new_document_identity()[..16]
        ));
        let save = root.join("saves");
        std::fs::create_dir_all(&save).unwrap();
        app.mcp_settings.managed = true;
        app.mcp_settings.preferences.project_dir = save.display().to_string();
        app.mcp_settings.child = None; // HTTP adapter absent or exited.
        app.automation = Some(
            crate::automation_ipc::Endpoint::bind_for_host(
                root.join("ipc/app.sock"),
                false,
                Some(root.join("journal")),
                &mut app.host,
            )
            .unwrap(),
        );
        let identity = app.host.document.editor.project_identity().to_owned();
        app.mcp_settings.authorized_project = None;
        assert!(matches!(
            app.mcp_file_scope(),
            Some(Err("WRITE_NOT_AUTHORIZED"))
        ));
        assert!(app.can_authorize_mcp_writes(false));
        app.set_ai_project_write_access(true);
        assert_eq!(
            app.mcp_settings.authorized_project.as_deref(),
            Some(identity.as_str())
        );
        assert!(app.automation.as_mut().unwrap().changes().enabled());
        app.refresh_mcp_permissions();
        assert_eq!(
            app.mcp_settings.authorized_project.as_deref(),
            Some(identity.as_str()),
            "a missing HTTP child must not clear the native socket grant"
        );
        assert!(app.automation.as_mut().unwrap().changes().enabled());
        let scope = app
            .mcp_file_scope()
            .expect("managed scope")
            .expect("authorized scope");
        assert_eq!(scope, save.canonicalize().unwrap());
        assert!(app.mcp_settings.child.is_none());
        app.automation = None;
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[cfg(unix)]
    fn scope_refusals_distinguish_global_switch_project_grant_and_path_scope() {
        let mut app = AtelierApp::from_renderer(None, "test".into());
        app.mcp_settings.preferences.enabled = false;
        app.mcp_settings.authorized_project = None;
        let global_off = app.mcp_scope_error("WRITE_NOT_AUTHORIZED");
        assert_eq!(global_off["error"]["code"], "WRITE_NOT_AUTHORIZED");
        assert!(
            global_off["error"]["message"]
                .as_str()
                .unwrap()
                .contains("global write switch"),
            "{global_off}"
        );

        app.mcp_settings.preferences.enabled = true;
        let project_off = app.mcp_scope_error("WRITE_NOT_AUTHORIZED");
        assert_eq!(project_off["error"]["code"], "WRITE_NOT_AUTHORIZED");
        assert!(
            project_off["error"]["message"]
                .as_str()
                .unwrap()
                .contains("has not been granted AI write access"),
            "{project_off}"
        );
        assert_ne!(
            global_off["error"]["message"],
            project_off["error"]["message"]
        );

        let scope = app.mcp_scope_error("FILE_SCOPE_NOT_CONFIGURED");
        assert_eq!(scope["error"]["code"], "FILE_SCOPE_NOT_CONFIGURED");
        assert!(
            scope["error"]["message"]
                .as_str()
                .unwrap()
                .contains("project folder"),
            "{scope}"
        );
        assert!(scope["error"]["fix_hint"].as_str().is_some());
        for value in [&global_off, &project_off, &scope] {
            assert!(!value.to_string().contains("Bearer"));
        }
    }
    #[test]
    #[cfg(unix)]
    fn poll_automation_managed_save_project_allows_authorized_base_and_refuses_unauthorized() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixStream;
        use std::thread;
        use std::time::{Duration, Instant};

        fn send_and_pump(
            app: &mut AtelierApp,
            ctx: &Context,
            socket: &std::path::Path,
            payload: serde_json::Value,
        ) -> serde_json::Value {
            let line = format!("{payload}\n");
            let sock = socket.to_owned();
            let handle = thread::spawn(move || {
                let mut stream = UnixStream::connect(&sock).expect("connect automation socket");
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                stream.write_all(line.as_bytes()).unwrap();
                stream.flush().unwrap();
                let mut buf = String::new();
                BufReader::new(stream).read_line(&mut buf).unwrap();
                serde_json::from_str::<serde_json::Value>(&buf).unwrap()
            });
            let deadline = Instant::now() + Duration::from_secs(5);
            while !handle.is_finished() && Instant::now() < deadline {
                app.poll_automation(ctx);
                thread::sleep(Duration::from_millis(5));
            }
            app.poll_automation(ctx);
            handle.join().expect("ipc client thread")
        }

        let ctx = Context::default();
        let mut app = AtelierApp::from_renderer(None, "test".into());
        let root = std::env::temp_dir().join(format!(
            "oa-poll-save-gate-{}",
            &crate::storage::new_document_identity()[..16]
        ));
        let save_dir = root.join("saves");
        std::fs::create_dir_all(&save_dir).unwrap();
        let socket = root.join("ipc/app.sock");
        app.mcp_settings.managed = true;
        app.mcp_settings.preferences.enabled = true;
        app.mcp_settings.preferences.project_dir = save_dir.display().to_string();
        app.automation = Some(
            crate::automation_ipc::Endpoint::bind_for_host(
                socket.clone(),
                false,
                Some(root.join("journal")),
                &mut app.host,
            )
            .unwrap(),
        );
        // Authorize AI writes on the current project & base branch.
        app.set_ai_project_write_access(true);
        let target_resp = send_and_pump(
            &mut app,
            &ctx,
            &socket,
            serde_json::json!({"method":"get_target"}),
        );
        let target = target_resp["result"]["target"].clone();
        let rev = app.host.document.editor.revision;

        // Authorized + base branch MUST succeed even though poll_automation calls .take().
        let saved = send_and_pump(
            &mut app,
            &ctx,
            &socket,
            serde_json::json!({
                "method": "save_project",
                "params": {
                    "target": target,
                    "expected_revision": rev,
                    "filename": "managed-ok.openarchi.json"
                }
            }),
        );
        assert_eq!(saved["result"]["status"], "saved", "{saved}");
        assert!(save_dir.join("managed-ok.openarchi.json").is_file());

        // Revoke authorization: save_project MUST be rejected with Steering Error and write no file.
        app.set_ai_project_write_access(false);
        let denied_rev = app.host.document.editor.revision;
        let denied = send_and_pump(
            &mut app,
            &ctx,
            &socket,
            serde_json::json!({
                "method": "save_project",
                "params": {
                    "target": target,
                    "expected_revision": denied_rev,
                    "filename": "managed-denied.openarchi.json"
                }
            }),
        );
        assert_eq!(denied["error"]["code"], "WRITE_NOT_AUTHORIZED", "{denied}");
        assert!(!save_dir.join("managed-denied.openarchi.json").exists());
        assert!(
            denied["error"]["fix_hint"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "{denied}"
        );

        app.automation = None;
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cleanup_expired_automation_logs_leaves_open_project_untouched() {
        let mut app = AtelierApp::from_renderer(None, "test".into());
        let root = std::env::temp_dir().join(format!(
            "oa-mcp-cleanup-{}",
            &crate::storage::new_document_identity()[..16]
        ));
        std::fs::create_dir_all(&root).unwrap();
        let original = app.host.document.editor.project.clone();
        let session = app.host.document.editor.document_session();
        let journal_dir = root.join("journal");
        std::fs::create_dir_all(&journal_dir).unwrap();
        let stale_archive = journal_dir.join("old-project.archive.jsonl");
        std::fs::write(&stale_archive, "{\"stored_key\":\"old\"}\n").unwrap();

        app.host
            .operations
            .borrow_mut()
            .configure_journal_directory(Some(journal_dir))
            .unwrap();
        app.cleanup_expired_automation_logs();

        assert!(
            !stale_archive.exists(),
            "expired archive file should be removed"
        );
        assert!(!app.mcp_settings.cleanup_status.is_empty());
        assert_eq!(app.host.document.editor.project, original);
        assert_eq!(app.host.document.editor.document_session(), session);
        assert!(!app.host.document.editor.dirty());

        drop(app);
        let _ = std::fs::remove_dir_all(root);
    }
}
