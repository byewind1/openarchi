#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("non-string panic payload");
        let location = info
            .location()
            .map(|location| {
                format!(
                    "{}:{}:{}",
                    location.file(),
                    location.line(),
                    location.column()
                )
            })
            .unwrap_or_else(|| "unknown location".into());
        let log_path = std::env::var_os("OPENARCHI_PANIC_LOG")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                atelier_bim::platform::config_dir()
                    .map(|dir| dir.join("panic-journal").join("panic.log"))
            })
            .unwrap_or_else(|| atelier_bim::runtime_temp::runtime_dir("panic").join("panic.log"));
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let entry = format!("PANIC {message} at {location}\n");
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            use std::io::Write;
            let _ = file.write_all(entry.as_bytes());
        }
        eprintln!("{entry}");
        default_hook(info);
    }));
}

fn main() -> eframe::Result {
    install_panic_hook();
    if let Some(code) = atelier_bim::plugins::worker::main_if_requested() {
        std::process::exit(code);
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../icon.png"))
        .expect("failed to load OpenArchi application icon");
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            // eframe derives the macOS application-menu label from this
            // initial title. Keep it language-neutral; the localized window
            // title is applied from the first frame below.
            .with_title("OpenArchi")
            .with_icon(icon)
            .with_inner_size([1512., 960.])
            .with_min_inner_size([320., 240.]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "OpenArchi",
        options,
        Box::new(|cc| {
            let app = atelier_bim::app::AtelierApp::new(cc);
            if let Some(path) = std::env::var_os("OPENARCHI_NATIVE_SMOKE_REPORT") {
                let adapter = cc.wgpu_render_state.as_ref().map(|state| {
                    let info = state.adapter.get_info();
                    serde_json::json!({"name":info.name,"backend":format!("{:?}",info.backend)})
                });
                Ok(Box::new(NativeSmoke {
                    app,
                    report: path.into(),
                    frames: 0,
                    adapter,
                }))
            } else {
                Ok(Box::new(app))
            }
        }),
    )
}

/// Explicit QA mode: exercise the packaged executable's real window/GPU loop.
/// The report is intentionally narrower than interactive feature acceptance.
struct NativeSmoke {
    app: atelier_bim::app::AtelierApp,
    report: std::path::PathBuf,
    frames: u32,
    adapter: Option<serde_json::Value>,
}
impl eframe::App for NativeSmoke {
    fn logic(&mut self, ctx: &eframe::egui::Context, frame: &mut eframe::Frame) {
        self.app.logic(ctx, frame);
    }
    fn ui(&mut self, ui: &mut eframe::egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(ui, frame);
        self.frames += 1;
        if self.frames == 30 {
            let value = serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"os":std::env::consts::OS,
                "arch":std::env::consts::ARCH,"frames":self.frames,"adapter":self.adapter,
                "scope":"Packaged native window and GPU startup only; interaction acceptance is separate"});
            use std::io::Write;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&self.report)
                .and_then(|mut file| file.write_all(value.to_string().as_bytes()))
                .expect("write native smoke report");
            ui.ctx()
                .send_viewport_cmd(eframe::egui::ViewportCommand::Close);
        }
        ui.ctx().request_repaint();
    }

    fn on_exit(&mut self) {
        eframe::App::on_exit(&mut self.app);
    }
}
