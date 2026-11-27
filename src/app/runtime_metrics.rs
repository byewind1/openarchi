//! Opt-in local QA measurements. Samples stay in memory until normal teardown;
//! no input or redraw causes metric file I/O. Not a project or recovery store.
use super::*;

#[derive(serde::Serialize)]
struct Sample {
    kind: &'static str,
    cpu_ms: f64,
    active_input: bool,
    revision: u64,
    cutaway_enabled: bool,
    cutaway_planes: usize,
    draft: bool,
}
pub(super) struct RuntimeMetrics {
    path: PathBuf,
    samples: Vec<Sample>,
    dropped_samples: usize,
    recovery_started: usize,
    recovery_completed: usize,
    recovery_failed: usize,
    recovery_payloads: Vec<serde_json::Value>,
}
impl RuntimeMetrics {
    #[cfg(test)]
    pub(super) fn for_test(path: PathBuf) -> Self {
        Self {
            path,
            samples: Vec::new(),
            dropped_samples: 0,
            recovery_started: 0,
            recovery_completed: 0,
            recovery_failed: 0,
            recovery_payloads: Vec::new(),
        }
    }
    #[cfg(test)]
    pub(super) fn recovery_counts(&self) -> (usize, usize, usize) {
        (
            self.recovery_started,
            self.recovery_completed,
            self.recovery_failed,
        )
    }
    pub(super) fn from_env() -> Option<Self> {
        let path = PathBuf::from(std::env::var_os("OPENARCHI_QA_RUNTIME_METRICS")?);
        if !path.is_absolute() {
            return None;
        }
        Some(Self {
            path,
            samples: Vec::new(),
            dropped_samples: 0,
            recovery_started: 0,
            recovery_completed: 0,
            recovery_failed: 0,
            recovery_payloads: Vec::new(),
        })
    }
    pub(super) fn recovery_start(
        &mut self,
        session: u64,
        revision: u64,
        cutaway: &crate::cutaway::CutawayDocument,
    ) {
        self.recovery_started += 1;
        self.recovery_payloads
            .push(serde_json::json!({"session":session,"revision":revision,"cutaway":cutaway}));
    }
    pub(super) fn recovery_finish(&mut self, ok: bool) {
        if ok {
            self.recovery_completed += 1;
        } else {
            self.recovery_failed += 1;
        }
    }
    fn finish(&self) {
        let summary = |kind: &str, active_only: bool| {
            let mut ms: Vec<_> = self
                .samples
                .iter()
                .filter(|s| s.kind == kind && (!active_only || s.active_input))
                .map(|s| s.cpu_ms)
                .collect();
            ms.sort_by(f64::total_cmp);
            let percentile = |p: f64| {
                ms.get(((ms.len().saturating_sub(1)) as f64 * p).round() as usize)
                    .copied()
            };
            serde_json::json!({"count":ms.len(),"p50_ms":percentile(0.5),"p95_ms":percentile(0.95),"max_ms":ms.last()})
        };
        let value = serde_json::json!({"kind":"native_runtime_cpu_and_recovery","version":1,
            "limits":"CPU event/UI submission only. GPU duration and device-to-photon latency are not measured.",
            "summary":{"ui":summary("ui",false),"active_ui":summary("ui",true),
                "model":summary("model",false),"active_model":summary("model",true),
                "cutaway_input":summary("cutaway_input",false),"active_cutaway_input":summary("cutaway_input",true)},
            "recovery_started":self.recovery_started,"recovery_completed":self.recovery_completed,
            "recovery_pending_observed":self.recovery_started.saturating_sub(self.recovery_completed+self.recovery_failed),
            "recovery_failed":self.recovery_failed,"recovery_payloads":self.recovery_payloads,
            "dropped_samples":self.dropped_samples,"samples":self.samples});
        let result = (|| -> Result<(), String> {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&self.path)
                .map_err(|e| e.to_string())?;
            file.write_all(&serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())
        })();
        if let Err(e) = result {
            eprintln!("Runtime QA report unavailable: {e}");
        }
    }
}
impl AtelierApp {
    pub(super) fn runtime_sample(
        &mut self,
        kind: &'static str,
        started: Option<Instant>,
        ctx: &Context,
    ) {
        let Some(started) = started else {
            return;
        };
        let cpu_ms = started.elapsed().as_secs_f64() * 1000.;
        let active_input = ctx
            .input(|i| i.pointer.any_down() || i.is_scrolling() || i.pointer.delta() != Vec2::ZERO);
        let draft = self.cutaway_active();
        let editor = &self.host.document.editor;
        let sample = Sample {
            kind,
            cpu_ms,
            active_input,
            revision: editor.revision,
            cutaway_enabled: editor.project.plan_options.cutaway.enabled,
            cutaway_planes: editor.project.plan_options.cutaway.planes.len(),
            draft,
        };
        if let Some(metrics) = &mut self.runtime_metrics {
            if metrics.samples.len() < 30_000 {
                metrics.samples.push(sample);
            } else {
                metrics.dropped_samples += 1;
            }
        }
    }
    pub(super) fn measured_model_view(&mut self, ui: &mut Ui) {
        let started = self.runtime_metrics.as_ref().map(|_| Instant::now());
        self.model_view(ui);
        self.runtime_sample("model", started, ui.ctx());
    }
    pub(super) fn measured_cutaway_input(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        response: &Response,
        model: bool,
    ) -> bool {
        let started = self.runtime_metrics.as_ref().map(|_| Instant::now());
        let busy = self.cutaway_canvas_input(ui, r, response, model);
        self.runtime_sample("cutaway_input", started, ui.ctx());
        busy
    }
}
impl Drop for RuntimeMetrics {
    fn drop(&mut self) {
        self.finish();
    }
}
