//! Read-only BIM audit panel: a traffic light plus the 12-rule finding list.
//! Every value comes from the existing `model_audit` core service; this UI never
//! mutates the model, history or revision. Locating a finding only changes the
//! read-only selection through the existing `set_selection` path.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AuditLight {
    Green,
    Yellow,
    Red,
}

impl AuditLight {
    fn color(self) -> Color32 {
        match self {
            AuditLight::Green => theme::SUCCESS,
            AuditLight::Yellow => theme::WARNING,
            AuditLight::Red => theme::ERROR,
        }
    }
}

/// Classify the aggregate audit summary into a traffic light. Errors are red,
/// warning-only is amber, a clean model is green; anything unparseable stays
/// amber so the operator looks at the report instead of trusting a stub.
pub(super) fn audit_light(report: &serde_json::Value) -> AuditLight {
    let errors = report["summary"]["error_count"].as_u64().unwrap_or(0);
    let warnings = report["summary"]["warning_count"].as_u64().unwrap_or(0);
    if errors > 0 {
        AuditLight::Red
    } else if warnings > 0 {
        AuditLight::Yellow
    } else if report["status"].as_str() == Some("ok") {
        AuditLight::Green
    } else {
        AuditLight::Yellow
    }
}

#[derive(Default)]
pub(super) struct AuditUi {
    pub open: bool,
    pub report: Option<serde_json::Value>,
    pub error: String,
    pub status: String,
}

impl AtelierApp {
    /// Run the standard 12-rule audit against the current confirmed project.
    /// Pure read: no command, no undo entry and no revision change.
    pub(super) fn run_model_audit(&mut self) {
        let (target, revision, project) = {
            let editor = &self.host.document.editor;
            let target = self.host.operations.borrow().current_target(editor);
            (target, editor.revision, editor.project.clone())
        };
        let request = openarchi_core::model_audit::Request {
            target,
            expected_revision: revision,
            story: None,
            max_findings: Some(openarchi_core::model_audit::DEFAULT_MAX_FINDINGS),
            highlight_findings: false,
            profile: Some(openarchi_core::model_audit::AuditProfile::Standard),
        };
        match openarchi_core::model_audit::audit(&project, &request) {
            Ok(report) => {
                self.audit_ui.error.clear();
                self.audit_ui.status = "Model audit finished".into();
                self.audit_ui.report = Some(report);
            }
            Err(err) => {
                self.audit_ui.report = None;
                self.audit_ui.error = err.message;
            }
        }
    }

    pub(super) fn open_model_audit(&mut self) {
        self.audit_ui.open = true;
        self.run_model_audit();
    }

    pub(super) fn audit_ui_window(&mut self, ctx: &Context) {
        if !self.audit_ui.open {
            return;
        }
        let language = self.language;
        let mut open = self.audit_ui.open;
        let mut refresh = false;
        let mut highlight: Option<Vec<u64>> = None;
        let report = self.audit_ui.report.clone();
        let error = self.audit_ui.error.clone();
        Window::new(language.translate("Model Audit"))
            .open(&mut open)
            .default_width(460.)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button(language.translate("Re-run audit")).clicked() {
                        refresh = true;
                    }
                    ui.label(
                        RichText::new(
                            language.translate(
                                "Read-only: audits the current model without changing it.",
                            ),
                        )
                        .small()
                        .color(theme::MUTED),
                    );
                });
                ui.separator();
                if let Some(report) = &report {
                    let light = audit_light(report);
                    let errors = report["summary"]["error_count"].as_u64().unwrap_or(0);
                    let warnings = report["summary"]["warning_count"].as_u64().unwrap_or(0);
                    ui.horizontal(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(14., 14.), egui::Sense::hover());
                        ui.painter().circle_filled(rect.center(), 6., light.color());
                        let label = match light {
                            AuditLight::Green => "Model is clean",
                            AuditLight::Yellow => "Warnings only",
                            AuditLight::Red => "Errors found",
                        };
                        ui.label(
                            RichText::new(language.translate(label))
                                .strong()
                                .color(light.color()),
                        );
                        ui.label(theme::mono_text(
                            format!(
                                "{} {} · {} {}",
                                errors,
                                language.translate("errors"),
                                warnings,
                                language.translate("warnings"),
                            ),
                            theme::SIZE_SMALL,
                            theme::MUTED,
                        ));
                    });
                    let findings = report["findings"].as_array().cloned().unwrap_or_default();
                    if findings.is_empty() {
                        ui.add_space(6.);
                        ui.label(
                            RichText::new(language.translate("No findings.")).color(theme::SUCCESS),
                        );
                    } else {
                        egui::ScrollArea::vertical()
                            .max_height(420.)
                            .show(ui, |ui| {
                                for finding in &findings {
                                    let severity =
                                        finding["severity"].as_str().unwrap_or("warning");
                                    let color = if severity == "error" {
                                        theme::ERROR
                                    } else {
                                        theme::WARNING
                                    };
                                    Frame::new()
                                        .fill(theme::CHROME)
                                        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                                        .corner_radius(theme::RADIUS_SM)
                                        .inner_margin(8)
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(
                                                        finding["code"]
                                                            .as_str()
                                                            .unwrap_or_default(),
                                                    )
                                                    .strong()
                                                    .color(color),
                                                );
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        let ids: Vec<u64> = finding["element_ids"]
                                                            .as_array()
                                                            .map(|values| {
                                                                values
                                                                    .iter()
                                                                    .filter_map(
                                                                        serde_json::Value::as_u64,
                                                                    )
                                                                    .collect()
                                                            })
                                                            .unwrap_or_default();
                                                        if !ids.is_empty()
                                                            && ui
                                                                .button(
                                                                    language.translate("Locate"),
                                                                )
                                                                .clicked()
                                                        {
                                                            highlight = Some(ids);
                                                        }
                                                    },
                                                );
                                            });
                                            ui.label(
                                                RichText::new(
                                                    finding["message"].as_str().unwrap_or_default(),
                                                )
                                                .small()
                                                .color(theme::INK),
                                            );
                                            if let Some(hint) = finding["fix_hint"].as_str() {
                                                ui.label(
                                                    RichText::new(hint).small().color(theme::MUTED),
                                                );
                                            }
                                        });
                                    ui.add_space(4.);
                                }
                            });
                    }
                } else {
                    ui.label(
                        RichText::new(language.translate("Run the audit to see findings."))
                            .color(theme::MUTED),
                    );
                }
                if !error.is_empty() {
                    ui.colored_label(theme::ERROR, &error);
                }
            });
        self.audit_ui.open = open;
        if refresh {
            self.run_model_audit();
        }
        if let Some(ids) = highlight {
            self.host.document.editor.set_selection(ids);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_light_maps_summary_to_colours() {
        let clean =
            serde_json::json!({"status":"ok","summary":{"error_count":0,"warning_count":0}});
        assert_eq!(audit_light(&clean), AuditLight::Green);
        let warn = serde_json::json!({"status":"issues_found","summary":{"error_count":0,"warning_count":2}});
        assert_eq!(audit_light(&warn), AuditLight::Yellow);
        let err = serde_json::json!({"status":"issues_found","summary":{"error_count":1,"warning_count":0}});
        assert_eq!(audit_light(&err), AuditLight::Red);
    }
}
