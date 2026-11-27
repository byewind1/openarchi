//! Actual native workspace/renderer evaluation fixture; not the final packaged UX check.
use atelier_bim::{app::AtelierApp, editor::Editor, storage};
use eframe::egui;
use serde::Deserialize;
use std::{path::PathBuf, time::Duration};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    #[serde(default)]
    selected_ids: Vec<u64>,
    #[serde(default)]
    story: u32,
}
struct EvalApp {
    app: AtelierApp,
    root: PathBuf,
    closed: bool,
    reported_hidden: bool,
}
impl eframe::App for EvalApp {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.app.logic(ctx, frame);
        if std::env::var_os("OPENARCHI_EVAL_HIDDEN").is_some() {
            // eframe intentionally shows its first frame after white-flash
            // prevention. Apply the fixture policy through the live viewport.
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        if !self.reported_hidden
            && frame.winit_window().and_then(|window| window.is_visible()) == Some(false)
        {
            std::fs::write(
                self.root.join("hidden-logic.json"),
                serde_json::to_vec_pretty(&serde_json::json!({
                    "viewport_visible": false,
                    "same_editor_revision": self.app.host.document.editor.revision,
                    "event": "native_logic_without_visible_viewport"
                }))
                .unwrap(),
            )
            .unwrap();
            self.reported_hidden = true;
        }
        if self.root.join("STOP").exists() && !self.app.host.document.editor.dirty() {
            if !self.closed {
                let record = serde_json::json!({"method":"native_viewport_close","dirty":false,"revision":self.app.host.document.editor.revision,"document_session":self.app.host.document.editor.document_session()});
                std::fs::write(
                    self.root.join("closing.json"),
                    serde_json::to_vec_pretty(&record).unwrap(),
                )
                .unwrap();
                self.closed = true;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(ui, frame);
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(
        std::env::args()
            .nth(1)
            .ok_or("isolated evaluation root required")?,
    )
    .canonicalize()?;
    for (key, path) in [
        ("OPENARCHI_CONFIG_DIR", root.join("config")),
        ("OPENARCHI_AUTOMATION_PROJECT_DIR", root.join("projects")),
        ("OPENARCHI_AUTOMATION_SOCKET", root.join("ipc/app.sock")),
        ("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal")),
    ] {
        if std::env::var_os(key).map(PathBuf::from) != Some(path) {
            return Err(format!("Explicit isolated {key} required").into());
        }
    }
    let project = storage::load(&root.join("fixture.json"))?;
    let start: Start = serde_json::from_slice(&std::fs::read(root.join("start.json"))?)?;
    if !project.stories.iter().any(|s| s.id == start.story)
        || start
            .selected_ids
            .iter()
            .any(|id| !project.elements.iter().any(|e| e.id == *id))
    {
        return Err("Fixture selection/story invalid".into());
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../icon.png"))?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("OpenArchi")
            .with_active(false)
            .with_visible(std::env::var_os("OPENARCHI_EVAL_HIDDEN").is_none())
            .with_icon(icon)
            .with_inner_size([1200., 800.]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    let result = eframe::run_native(
        "OpenArchi",
        options,
        Box::new(move |cc| {
            let mut app = AtelierApp::new(cc);
            app.host.document.editor = Editor::new(project);
            app.host.document.editor.story = start.story;
            app.host.document.editor.selected_ids = start.selected_ids;
            app.host.document.editor.selected =
                app.host.document.editor.selected_ids.first().copied();
            Ok(Box::new(EvalApp {
                app,
                root,
                closed: false,
                reported_hidden: false,
            }))
        }),
    );
    result.map_err(|e| format!("{e}").into())
}
