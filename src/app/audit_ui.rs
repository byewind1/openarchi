//! Read-only BIM audit panel: a traffic light plus the 12-rule finding list and
//! the seven-dimension architectural audit. Every value comes from the existing
//! read-only core services; this UI never mutates the model, history or
//! revision. Locating a finding only changes the read-only selection through
//! the existing `set_selection` path.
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

const SEVEN_DIMENSIONS: [&str; 7] = [
    "geometry",
    "program",
    "topology",
    "circulation",
    "daylight_proportion",
    "rule_pack",
    "structure",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DimensionRow {
    pub dimension: &'static str,
    pub light: AuditLight,
    pub issue_count: u64,
}

/// Parse the seven-dimension architecture report into per-dimension rows.
/// Missing or malformed report data returns `None` so the panel can downgrade
/// to a yellow notice without panicking.
pub(super) fn seven_dimension_rows(
    report: Option<&serde_json::Value>,
) -> Option<Vec<DimensionRow>> {
    let report = report?;
    let issues = report["issues"].as_array()?;
    let by_dimension = report["summary"]["by_dimension"].as_object();
    let mut rows = Vec::with_capacity(SEVEN_DIMENSIONS.len());
    for dimension in SEVEN_DIMENSIONS {
        let mut count = 0_u64;
        let mut has_warning = false;
        let mut has_error = false;
        for issue in issues {
            if issue["dimension"].as_str() != Some(dimension) {
                continue;
            }
            count += 1;
            match issue["severity"].as_str() {
                Some("error") => has_error = true,
                Some("warning") => has_warning = true,
                _ => has_warning = true,
            }
        }
        if let Some(reported) = by_dimension
            .and_then(|map| map.get(dimension))
            .and_then(serde_json::Value::as_u64)
        {
            count = count.max(reported);
        }
        let light = if has_error {
            AuditLight::Red
        } else if count > 0 || has_warning {
            AuditLight::Yellow
        } else {
            AuditLight::Green
        };
        rows.push(DimensionRow {
            dimension,
            light,
            issue_count: count,
        });
    }
    Some(rows)
}

fn dimension_label_key(dimension: &str) -> &'static str {
    match dimension {
        "geometry" => "Geometry",
        "program" => "Program",
        "topology" => "Topology",
        "circulation" => "Circulation",
        "daylight_proportion" => "Daylight proportion",
        "rule_pack" => "Rule pack",
        "structure" => "Structure",
        _ => "",
    }
}

/// Localized repair guidance keyed by the finding code. Codes without an
/// entry intentionally show only the code itself.
pub(super) fn fix_hint_key(code: &str) -> Option<&'static str> {
    match code {
        "EGRESS_DEAD_END_EXCEEDED" => {
            Some("Open a door or passage so this dead-end corridor has a second exit route.")
        }
        "EGRESS_WALK_DISTANCE_EXCEEDED" => {
            Some("Shorten the route or add an exit/stair closer to this room.")
        }
        "CIRCULATION_UNREACHABLE_ZONE" => Some(
            "Connect this space to the circulation graph with an adjacent door, stair or ramp.",
        ),
        "CIRCULATION_FLOW_CLASS_CONFLICT" => Some(
            "Separate public and service routes or add a second passage so flow classes do not share one choke point.",
        ),
        "PROGRAM_AREA_DEVIATION" => {
            Some("Resize the room or its program target so the floor area matches the brief.")
        }
        "PROGRAM_SPACE_MISSING" => Some(
            "Place the missing program space on a suitable story or remove it from the program.",
        ),
        "TOPOLOGY_ADJACENCY_BROKEN" => {
            Some("Move the two rooms closer or add a connecting opening so they become adjacent.")
        }
        "TOPOLOGY_SEPARATION_VIOLATED" => {
            Some("Separate these adjacent rooms with a buffer, corridor or wall distance.")
        }
        "DAYLIGHT_DEPTH_EXCEEDED" => Some(
            "Add a window or skylight, or split the deep room so daylight reaches its far side.",
        ),
        "DAYLIGHT_WINDOW_MISSING" => {
            Some("Add a window or skylight on an exterior wall to give this room daylight.")
        }
        "DAYLIGHT_ORIENTATION_MISMATCH" => {
            Some("Move the window to the required orientation or adjust the program requirement.")
        }
        "ROOM_ASPECT_RATIO_EXCEEDED" => {
            Some("Re-proportion the room outline closer to the target aspect ratio.")
        }
        "ROOM_MIN_WIDTH_VIOLATED" => {
            Some("Widen the room or merge it with an adjacent space to meet the minimum width.")
        }
        "STRUCTURAL_OFF_GRID" => Some("Snap the column or wall to the structural grid line."),
        "STRUCTURAL_SPAN_EXCEEDED" => {
            Some("Add an intermediate support or reduce the beam/column span below the limit.")
        }
        "STRUCTURAL_VERTICAL_MISALIGNMENT" => {
            Some("Align the vertical member with a supported column or wall below.")
        }
        "ZONING_GFA_EXCEEDED" => {
            Some("Reduce the floor area or story count to stay within the zoning GFA limit.")
        }
        "ZONING_FAR_EXCEEDED" => {
            Some("Reduce gross floor area or enlarge the site plot to meet the FAR limit.")
        }
        "ZONING_COVERAGE_EXCEEDED" => {
            Some("Shrink the footprint or open more of the plot to meet the coverage limit.")
        }
        "SITE_SETBACK_VIOLATION" => {
            Some("Move the building footprint inside the required setback line.")
        }
        "SITE_HEIGHT_EXCEEDED" => {
            Some("Lower the building or reduce the story count to meet the height limit.")
        }
        "OVERLAPPING_ELEMENTS" => Some(
            "Remove the duplicate/nested element or separate the pair until their overlap is below the limit.",
        ),
        "CIRCULATION_WALL_CLASH" => {
            Some("Move the ramp/stair or add a proper door opening where it crosses the wall.")
        }
        "COLUMN_BLOCKS_OPENING" => Some("Move the column out of the door/window opening."),
        "BELOW_STORY_BASE" => {
            Some("Raise the element or adjust its bottom offset so it stays above the story base.")
        }
        "FLOATING_ELEMENT" => Some("Add a slab, beam or wall support below this element."),
        "FRAGMENT_WALL" => Some("Delete the tiny wall fragment or join it to the adjacent wall."),
        "BEAM_PROTRUDES_WALL" => {
            Some("Shorten the beam end or lower its top so it stops inside the wall/slab.")
        }
        "COLUMN_EMBEDDED_IN_WALL" => {
            Some("Move the column clear of the wall body or merge it into the wall.")
        }
        "RAMP_LANDING_STEP" => {
            Some("Match the ramp landing elevation to the adjoining slab or ramp top.")
        }
        "WALL_ENDPOINT_GAP" => {
            Some("Extend or move the wall end to close the small gap with the joined wall.")
        }
        "CURTAIN_BEAM_Z_CLASH" => {
            Some("Adjust the curtain wall or beam elevation so they do not intersect.")
        }
        "ROOF_EDGE_UNPROTECTED" => {
            Some("Add a wall, railing or parapet along the exposed roof/terrace edge.")
        }
        _ => None,
    }
}

/// Extract the element ids referenced by a finding. Supports the 12-rule
/// `element_ids` array and the seven-dimension `entities` ("element:<id>")
/// form; unknown/missing ids yield an empty set.
pub(super) fn finding_element_ids(finding: &serde_json::Value) -> Vec<u64> {
    let mut ids = Vec::new();
    if let Some(elements) = finding["element_ids"].as_array() {
        for id in elements.iter().filter_map(serde_json::Value::as_u64) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    if let Some(entities) = finding["entities"].as_array() {
        for entity in entities.iter().filter_map(serde_json::Value::as_str) {
            if let Some(raw) = entity.strip_prefix("element:")
                && let Ok(id) = raw.parse::<u64>()
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
    }
    ids
}

fn finding_key(finding: &serde_json::Value) -> String {
    let code = finding["code"].as_str().unwrap_or_default();
    let ids = finding_element_ids(finding);
    let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
    format!("{code}|{ids}")
}

/// Read-only selection state for the audit panel. It remembers the selection
/// that existed before the panel opened and applies one finding's highlight at
/// a time without stacking earlier highlights.
#[derive(Default)]
pub(super) struct AuditSelection {
    snapshot: Option<Vec<u64>>,
    active_finding: Option<String>,
}

impl AuditSelection {
    pub(super) fn enter(&mut self, current: Vec<u64>) {
        if self.snapshot.is_none() {
            self.snapshot = Some(current);
        }
        self.active_finding = None;
    }

    /// Returns the next selection to apply, or `None` when the same finding is
    /// clicked again (debounce).
    pub(super) fn locate(&mut self, key: String, ids: Vec<u64>) -> Option<Vec<u64>> {
        if self.active_finding.as_deref() == Some(key.as_str()) {
            return None;
        }
        self.active_finding = Some(key);
        let snapshot = self.snapshot.clone().unwrap_or_default();
        if ids.is_empty() {
            Some(snapshot)
        } else {
            Some(ids)
        }
    }

    /// Clear the current highlight and return the pre-panel selection.
    pub(super) fn reset(&mut self) -> Option<Vec<u64>> {
        self.active_finding = None;
        self.snapshot.clone()
    }

    /// Close the panel: clear the highlight, restore and forget the snapshot.
    pub(super) fn leave(&mut self) -> Option<Vec<u64>> {
        self.active_finding = None;
        self.snapshot.take()
    }
}

#[derive(Default)]
pub(super) struct AuditUi {
    pub open: bool,
    pub report: Option<serde_json::Value>,
    pub arch_report: Option<serde_json::Value>,
    pub error: String,
    pub status: String,
    pub selection: AuditSelection,
}

impl AtelierApp {
    fn restore_audit_selection(&mut self, selection: Option<Vec<u64>>) {
        if let Some(ids) = selection {
            self.host.document.editor.set_selection(ids);
        }
    }

    /// Run the standard 12-rule audit and the seven-dimension architecture
    /// audit against the current confirmed project. Pure read: no command, no
    /// undo entry and no revision change.
    pub(super) fn run_model_audit(&mut self) {
        let restored = self.audit_ui.selection.reset();
        self.restore_audit_selection(restored);
        let (target, revision, project) = {
            let editor = &self.host.document.editor;
            let target = self.host.operations.borrow().current_target(editor);
            (target, editor.revision, editor.project.clone())
        };
        let arch_params = openarchi_core::oadp::audit::AuditArchitectureParams {
            target: target.clone(),
            expected_revision: revision,
            story: None,
            dimensions: None,
            rule_pack: None,
            max_issues: None,
        };
        self.audit_ui.arch_report =
            openarchi_core::oadp::audit::audit_architecture(&project, revision, &arch_params).ok();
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
        let current = self.host.document.editor.selection_ids();
        self.audit_ui.selection.enter(current);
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
        let mut highlight: Option<(String, Vec<u64>)> = None;
        let report = self.audit_ui.report.clone();
        let arch_report = self.audit_ui.arch_report.clone();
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
                    ui.add_space(6.);
                    ui.label(
                        RichText::new(language.translate("Building seven-dimension audit"))
                            .strong()
                            .color(theme::INK),
                    );
                    match seven_dimension_rows(arch_report.as_ref()) {
                        Some(rows) => {
                            for row in rows {
                                ui.horizontal(|ui| {
                                    let (rect, _) = ui.allocate_exact_size(
                                        egui::vec2(12., 12.),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().circle_filled(
                                        rect.center(),
                                        5.,
                                        row.light.color(),
                                    );
                                    ui.label(
                                        RichText::new(
                                            language.translate(dimension_label_key(row.dimension)),
                                        )
                                        .small()
                                        .color(theme::INK),
                                    );
                                    ui.label(theme::mono_text(
                                        format!("{}", row.issue_count),
                                        theme::SIZE_SMALL,
                                        theme::MUTED,
                                    ));
                                });
                            }
                        }
                        None => {
                            ui.horizontal(|ui| {
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(12., 12.),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(
                                    rect.center(),
                                    5.,
                                    AuditLight::Yellow.color(),
                                );
                                ui.label(
                                    RichText::new(
                                        language.translate("Seven-dimension audit unavailable"),
                                    )
                                    .small()
                                    .color(theme::WARNING),
                                );
                            });
                        }
                    }
                    ui.add_space(6.);
                    ui.separator();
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
                                    let ids = finding_element_ids(finding);
                                    let key = finding_key(finding);
                                    let mut locate_clicked = false;
                                    let response = Frame::new()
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
                                                        if !ids.is_empty()
                                                            && ui
                                                                .button(
                                                                    language.translate("Locate"),
                                                                )
                                                                .clicked()
                                                        {
                                                            locate_clicked = true;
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
                                            if let Some(hint_key) = fix_hint_key(
                                                finding["code"].as_str().unwrap_or_default(),
                                            ) {
                                                ui.label(
                                                    RichText::new(language.translate(hint_key))
                                                        .small()
                                                        .color(theme::MUTED),
                                                );
                                            }
                                        });
                                    let row_clicked =
                                        response.response.interact(egui::Sense::click()).clicked();
                                    if (row_clicked || locate_clicked) && !ids.is_empty() {
                                        highlight = Some((key, ids));
                                    }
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
        if let Some((key, ids)) = highlight {
            let next = self.audit_ui.selection.locate(key, ids);
            self.restore_audit_selection(next);
        }
        if !open {
            let restored = self.audit_ui.selection.leave();
            self.restore_audit_selection(restored);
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

    #[test]
    fn seven_dimension_rows_read_lights_and_counts() {
        let report = serde_json::json!({
            "summary": {"by_dimension": {"geometry": 1, "program": 2}},
            "issues": [
                {"code": "FRAGMENT_WALL", "dimension": "geometry", "severity": "warning"},
                {"code": "PROGRAM_AREA_DEVIATION", "dimension": "program", "severity": "error"},
                {"code": "PROGRAM_SPACE_MISSING", "dimension": "program", "severity": "warning"}
            ]
        });
        let rows = seven_dimension_rows(Some(&report)).expect("rows");
        assert_eq!(rows.len(), 7);
        let geometry = rows.iter().find(|r| r.dimension == "geometry").unwrap();
        assert_eq!(
            (geometry.light, geometry.issue_count),
            (AuditLight::Yellow, 1)
        );
        let program = rows.iter().find(|r| r.dimension == "program").unwrap();
        assert_eq!((program.light, program.issue_count), (AuditLight::Red, 2));
        let structure = rows.iter().find(|r| r.dimension == "structure").unwrap();
        assert_eq!(
            (structure.light, structure.issue_count),
            (AuditLight::Green, 0)
        );
        assert!(seven_dimension_rows(None).is_none());
        assert!(seven_dimension_rows(Some(&serde_json::json!({"status": "bad"}))).is_none());
    }

    #[test]
    fn finding_element_ids_supports_both_report_shapes() {
        let legacy = serde_json::json!({"code": "OVERLAPPING_ELEMENTS", "element_ids": [4, 7, 4]});
        assert_eq!(finding_element_ids(&legacy), vec![4, 7]);
        let dim = serde_json::json!({
            "code": "CIRCULATION_UNREACHABLE_ZONE",
            "entities": ["element:12", "zone.a", "element:3"]
        });
        assert_eq!(finding_element_ids(&dim), vec![12, 3]);
        assert!(finding_element_ids(&serde_json::json!({"code": "X"})).is_empty());
    }

    #[test]
    fn switching_finding_clears_previous_highlight_and_restores_on_reset() {
        let mut selection = AuditSelection::default();
        selection.enter(vec![9, 10]);
        assert_eq!(
            selection.locate("A|1,2".into(), vec![1, 2]),
            Some(vec![1, 2])
        );
        // Same finding again is debounced.
        assert_eq!(selection.locate("A|1,2".into(), vec![1, 2]), None);
        // Switching does not stack the earlier ids.
        assert_eq!(selection.locate("B|3".into(), vec![3]), Some(vec![3]));
        assert_eq!(selection.reset(), Some(vec![9, 10]));
        assert_eq!(selection.locate("B|3".into(), vec![3]), Some(vec![3]));
        assert_eq!(selection.leave(), Some(vec![9, 10]));
        assert_eq!(selection.leave(), None);
    }

    #[test]
    fn fix_hints_are_mapped_for_every_high_frequency_code() {
        for code in [
            "EGRESS_DEAD_END_EXCEEDED",
            "PROGRAM_AREA_DEVIATION",
            "TOPOLOGY_ADJACENCY_BROKEN",
            "DAYLIGHT_DEPTH_EXCEEDED",
            "STRUCTURAL_OFF_GRID",
        ] {
            let key = fix_hint_key(code).unwrap_or_else(|| panic!("missing hint for {code}"));
            assert_eq!(UiLanguage::English.translate(key), key);
            assert_ne!(
                UiLanguage::SimplifiedChinese.translate(key),
                key,
                "zh-CN must provide a translated hint for {key}"
            );
        }
        assert!(fix_hint_key("UNKNOWN_CODE").is_none());
    }
}
