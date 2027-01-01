//! Fast review of one frozen agent result: brief, same-scale frozen pair, real
//! diffs and one appended feedback. Transient session state only; every model
//! fact comes from the project's review records, never from this UI.
use super::*;
use crate::design_process::review::{self, Action};
use crate::model::Project;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum DisplayMode {
    #[default]
    SideBySide,
    OverlayDiff,
}
#[derive(Default)]
pub(super) struct ReviewUi {
    pub open: bool,
    pub review_id: Option<String>,
    camera: Camera,
    fit: bool,
    renderers: Option<[SceneRenderer; 2]>,
    pub(super) selection: Vec<u64>,
    pub(super) feedback_text: String,
    pub(super) error: String,
    status: String,
    viewed: std::collections::BTreeSet<String>,
    pub(super) display_mode: DisplayMode,
}
const OVERLAY_ADDED: Color32 = Color32::from_rgb(46, 160, 67);
const OVERLAY_REMOVED: Color32 = Color32::from_rgb(218, 54, 51);
const OVERLAY_MODIFIED: Color32 = Color32::from_rgb(210, 130, 20);
const OVERLAY_UNCHANGED: Color32 = Color32::from_rgb(155, 158, 152);
const OVERLAY_SELECTED: Color32 = Color32::from_rgb(38, 110, 190);
impl ReviewUi {
    fn release(&mut self) {
        self.renderers = None;
    }
}
/// Owned per-frame facts; the window closure never borrows the live project.
struct BranchRow {
    id: String,
    question: String,
    added: usize,
    modified: usize,
    removed: usize,
    unchanged: usize,
    decision: Option<Action>,
    depth: usize,
}
struct Facts {
    record: review::Record,
    before: Option<review::Snapshot>,
    after: Option<review::Snapshot>,
    diff: serde_json::Value,
    pending_next: Option<String>,
    branches: std::collections::BTreeMap<String, Vec<BranchRow>>,
}
impl AtelierApp {
    pub(super) fn open_design_review(&mut self, review_id: Option<String>) {
        self.review_ui.open = true;
        self.review_ui.review_id = review_id.or_else(|| {
            self.host
                .document
                .editor
                .project
                .design_process
                .reviews
                .last()
                .map(|r| r.id.clone())
        });
        self.review_ui.fit = true;
        self.review_ui.selection.clear();
        self.review_ui.error.clear();
        self.review_ui.status.clear();
    }
    pub(super) fn design_review_window(&mut self, ctx: &Context) {
        if !self.review_ui.open {
            self.review_ui.release();
            return;
        }
        let language = self.language;
        let facts = {
            let editor = &self.host.document.editor;
            let journal = &editor.project.design_process;
            let latest = journal
                .reviews
                .iter()
                .filter(|r| journal.tasks.iter().any(|t| t.id == r.task_id))
                .last()
                .map(|r| r.id.clone());
            let chosen = self.review_ui.review_id.clone().or(latest.clone());
            let record = chosen
                .and_then(|id| journal.reviews.iter().find(|r| r.id == id))
                .cloned();
            let facts = record.map(|record| {
                self.review_ui.viewed.insert(record.id.clone());
                let pending_next = journal
                    .reviews
                    .iter()
                    .filter(|r| {
                        r.created_unix > record.created_unix
                            && !self.review_ui.viewed.contains(&r.id)
                    })
                    .last()
                    .map(|r| r.id.clone());
                let before = record
                    .before_sha256
                    .as_ref()
                    .and_then(|k| journal.review_snapshots.get(k))
                    .cloned();
                let after = journal.review_snapshots.get(&record.after_sha256).cloned();
                let diff = review::diff(&editor.project, &record.id).unwrap_or(serde_json::json!({
                    "status": "Review is missing",
                    "elements": [],
                }));
                let mut branches: std::collections::BTreeMap<String, Vec<BranchRow>> =
                    std::collections::BTreeMap::new();
                for row in &journal.reviews {
                    let before = row
                        .before_sha256
                        .as_ref()
                        .and_then(|k| journal.review_snapshots.get(k));
                    let Some(after) = journal.review_snapshots.get(&row.after_sha256) else {
                        continue;
                    };
                    let (added, modified, removed, unchanged) =
                        review::snapshot_counts(before, after);
                    let decision = journal
                        .review_feedbacks
                        .iter()
                        .filter(|f| f.review_id == row.id)
                        .last()
                        .map(|f| f.action);
                    let mut depth = 0;
                    let mut cursor = row.parent_id.clone();
                    while let Some(parent) = cursor {
                        depth += 1;
                        cursor = journal
                            .reviews
                            .iter()
                            .find(|r| r.id == parent)
                            .and_then(|r| r.parent_id.clone());
                        if depth > 16 {
                            break;
                        }
                    }
                    branches
                        .entry(row.task_id.clone())
                        .or_default()
                        .push(BranchRow {
                            id: row.id.clone(),
                            question: row.brief.question.clone(),
                            added,
                            modified,
                            removed,
                            unchanged,
                            decision,
                            depth,
                        });
                }
                Facts {
                    record,
                    before,
                    after,
                    diff,
                    pending_next,
                    branches,
                }
            });
            facts
        };
        let Some(facts) = facts else {
            egui::Window::new(language.translate("Quick review")).show(ctx, |ui| {
                ui.label(language.translate("No agent result to review yet"));
            });
            return;
        };
        let mut close = false;
        let mut open = self.review_ui.open;
        let window = egui::Window::new(format!(
            "{} · {}",
            language.translate("Quick review"),
            facts.record.id[..12.min(facts.record.id.len())].to_string()
        ))
        .open(&mut open)
        .default_width(720.);
        window.show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.strong(language.translate("This round needs your judgment"));
                if facts.pending_next.is_some()
                    && ui
                        .small_button(language.translate("View new result"))
                        .clicked()
                {
                    self.open_design_review(facts.pending_next.clone());
                }
                if ui
                    .small_button(language.translate("Close review"))
                    .clicked()
                {
                    close = true;
                }
            });
            ui.small(
                language.translate("Frozen review · history does not drift with the live model"),
            );
            ui.separator();
            let b = &facts.record.brief;
            ui.strong(&b.question);
            ui.label(format!(
                "{}: {}",
                language.translate("Strategy"),
                b.strategy
            ));
            if !b.expected_effect.is_empty() {
                ui.label(format!(
                    "{}: {}",
                    language.translate("Expected effect"),
                    b.expected_effect
                ));
            }
            if !b.tradeoffs.is_empty() {
                ui.label(format!(
                    "{}: {}",
                    language.translate("Trade-offs"),
                    b.tradeoffs
                ));
            }
            if !b.pending.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(language.translate("Pending items"));
                    for p in &b.pending {
                        ui.small(format!("· {p}"));
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.label(language.translate("Ask"));
                ui.strong(&b.ask);
            });
            ui.separator();
            ui.collapsing(language.translate("Design branches"), |ui| {
                if facts.branches.is_empty() {
                    ui.small(language.translate("No decision"));
                }
                for (task_id, rows) in &facts.branches {
                    ui.small(format!(
                        "{} · {}",
                        language.translate("Task"),
                        &task_id[..12.min(task_id.len())]
                    ));
                    for row in rows {
                        ui.horizontal(|ui| {
                            ui.add_space(row.depth.min(8) as f32 * 12.);
                            let decision = row
                                .decision
                                .map(|action| language.translate(action.label()))
                                .unwrap_or_else(|| language.translate("No decision"));
                            let label = format!(
                                "{}{} · +{} ~{} -{} ={} · {}",
                                if row.depth > 0 { "↳ " } else { "" },
                                row.question,
                                row.added,
                                row.modified,
                                row.removed,
                                row.unchanged,
                                decision
                            );
                            if ui
                                .selectable_label(
                                    self.review_ui.review_id.as_deref() == Some(row.id.as_str()),
                                    label,
                                )
                                .clicked()
                            {
                                self.review_ui.review_id = Some(row.id.clone());
                                self.review_ui.fit = true;
                                self.review_ui.selection.clear();
                            }
                        });
                    }
                }
            });
            ui.separator();
            ui.label(language.translate(facts.diff["status"].as_str().unwrap_or("Unknown status")));
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(
                        self.review_ui.display_mode == DisplayMode::SideBySide,
                        language.translate("Side-by-side"),
                    )
                    .clicked()
                {
                    self.review_ui.display_mode = DisplayMode::SideBySide;
                }
                if ui
                    .selectable_label(
                        self.review_ui.display_mode == DisplayMode::OverlayDiff,
                        language.translate("Overlay diff"),
                    )
                    .clicked()
                {
                    self.review_ui.display_mode = DisplayMode::OverlayDiff;
                }
            });
            Self::review_plan_pair(
                ui,
                language,
                &mut self.review_ui.selection,
                facts.before.as_ref(),
                facts.after.as_ref(),
                self.review_ui.display_mode,
                &facts.diff,
            );
            let sides = [facts.before.as_ref(), facts.after.as_ref()];
            let has_design = sides.iter().flatten().any(|snapshot| {
                snapshot.elements.iter().any(|element| {
                    matches!(
                        element.shape,
                        Shape::ConceptMass { .. } | Shape::Zone { .. }
                    )
                })
            });
            if has_design {
                Self::review_3d_pair(
                    ui,
                    language,
                    &mut self.review_ui,
                    &self.host.document.editor.project,
                    sides,
                    &facts.record,
                    self.renderer.as_ref(),
                );
            }
            ui.collapsing(language.translate("Real differences"), |ui| {
                if let Some(rows) = facts.diff["elements"].as_array() {
                    for row in rows {
                        let name = row["name"].as_str().unwrap_or("");
                        if let Some(fields) = row["fields"].as_array() {
                            for f in fields {
                                ui.label(format!(
                                    "{name} · {}: {}",
                                    language.translate(match f["field"].as_str().unwrap_or("") {
                                        "height" => "Height",
                                        "bottom_offset" => "Bottom offset",
                                        "outline" => "Outline",
                                        _ => "Shape",
                                    }),
                                    match f["field"].as_str() {
                                        Some("outline") | Some("holes") => format!(
                                            "{} → {}",
                                            f["before_points"]
                                                .as_u64()
                                                .unwrap_or(f["before"].as_u64().unwrap_or(0)),
                                            f["after_points"]
                                                .as_u64()
                                                .unwrap_or(f["after"].as_u64().unwrap_or(0)),
                                        ),
                                        _ => format!(
                                            "{:.3} → {:.3} m",
                                            f["before_m"].as_f64().unwrap_or(0.),
                                            f["after_m"].as_f64().unwrap_or(0.),
                                        ),
                                    }
                                ));
                            }
                        } else if row["added"].as_bool().unwrap_or(false) {
                            ui.label(format!("{name} · {}", language.translate("Added")));
                        } else if row["removed"].as_bool().unwrap_or(false) {
                            ui.label(format!("{name} · {}", language.translate("Removed")));
                        }
                    }
                }
                if let (Some(b), Some(a)) = (
                    facts.diff["before_metrics"].as_object(),
                    facts.diff["after_metrics"].as_object(),
                ) {
                    ui.label(format!(
                        "{}: {:.3} → {:.3} m² · {:.3} → {:.3} m³",
                        language.translate("Envelope sums"),
                        b["footprint_sum_m2"].as_f64().unwrap_or(0.),
                        a["footprint_sum_m2"].as_f64().unwrap_or(0.),
                        b["envelope_volume_sum_m3"].as_f64().unwrap_or(0.),
                        a["envelope_volume_sum_m3"].as_f64().unwrap_or(0.),
                    ));
                }
                ui.small(
                    language
                        .translate("Authored snapshot geometry; not statutory area or compliance."),
                );
            });
            ui.separator();
            ui.strong(language.translate("Your response"));
            let text = &mut self.review_ui.feedback_text;
            ui.add(
                egui::TextEdit::singleline(text)
                    .hint_text(language.translate("Feedback note (optional)")),
            );
            let objects = self.review_ui.selection.clone();
            let record = facts.record.clone();
            ui.horizontal_wrapped(|ui| {
                for action in [
                    Action::ContinueDirection,
                    Action::LocalPatch,
                    Action::DeferReview,
                    Action::Supersede,
                ] {
                    if ui.button(language.translate(action.label())).clicked() {
                        self.submit_review_feedback(&record, action, objects.clone());
                    }
                }
            });
            if !self.review_ui.status.is_empty() {
                ui.colored_label(Color32::from_rgb(120, 190, 130), &self.review_ui.status);
            }
            if !self.review_ui.error.is_empty() {
                ui.colored_label(Color32::from_rgb(224, 125, 105), &self.review_ui.error);
            }
            ui.small(
                language.translate("A saved response never restores or extends write authority."),
            );
        });
        if close {
            self.review_ui.open = false;
        }
    }
    pub(super) fn submit_review_feedback(
        &mut self,
        record: &review::Record,
        action: Action,
        objects: Vec<u64>,
    ) {
        let language = self.language;
        let feedback = review::Feedback {
            id: crate::storage::new_document_identity(),
            review_id: record.id.clone(),
            review_sha256: record.content_sha256().unwrap_or_default(),
            action,
            object_ids: objects,
            text: self.review_ui.feedback_text.clone(),
            entry: crate::design_process::Entry::ManualInterface,
            operator_label: "Native review".into(),
            created_unix: crate::design_process::service::now(),
            successor: None,
        };
        let result = review::prepare_feedback_change(&self.host.document.editor, feedback)
            .and_then(|prepared| {
                self.host
                    .document
                    .editor
                    .commit_change(&crate::storage::new_document_identity(), &prepared)
                    .map_err(|e| e.message.clone())
            });
        match result {
            Ok(_receipt) => {
                self.review_ui.error.clear();
                self.review_ui.status = language.translate("Feedback recorded").to_string();
                self.review_ui.feedback_text.clear();
            }
            Err(message) => {
                self.review_ui.status.clear();
                self.review_ui.error = message;
            }
        }
    }
    /// Frozen 2D outlines under one shared transform; click selects the object
    /// for object-bound feedback. Only snapshot data is drawn. The overlay mode
    /// shares the exact classifications from `review::diff`.
    fn review_plan_pair(
        ui: &mut Ui,
        language: UiLanguage,
        selection: &mut Vec<u64>,
        before: Option<&review::Snapshot>,
        after: Option<&review::Snapshot>,
        mode: DisplayMode,
        diff: &serde_json::Value,
    ) {
        let Some(after) = after else { return };
        let mut changes = std::collections::BTreeMap::new();
        if let Some(rows) = diff["elements"].as_array() {
            for row in rows {
                if let (Some(id), Some(change)) = (row["element"].as_u64(), row["change"].as_str())
                {
                    changes.insert(id, change.to_string());
                }
            }
        }
        let mut bounds: Option<(f64, f64, f64, f64)> = None;
        for snapshot in before.into_iter().chain(std::iter::once(after)) {
            for element in &snapshot.elements {
                for ring in review::snapshot_element_plan_paths(element, &snapshot.elements) {
                    for point in ring {
                        bounds = Some(match bounds {
                            None => (point.x, point.y, point.x, point.y),
                            Some((x0, y0, x1, y1)) => (
                                x0.min(point.x),
                                y0.min(point.y),
                                x1.max(point.x),
                                y1.max(point.y),
                            ),
                        });
                    }
                }
            }
        }
        let Some((bx0, by0, bx1, by1)) = bounds else {
            ui.label(language.translate("Nothing to compare in this review"));
            return;
        };
        let height = if mode == DisplayMode::OverlayDiff {
            250.
        } else {
            170.
        };
        let full_width = ui.available_width();
        let panel_width = if mode == DisplayMode::OverlayDiff {
            full_width
        } else {
            (full_width - ui.spacing().item_spacing.x) / 2.
        };
        let scale = ((panel_width - 16.) / ((bx1 - bx0).max(1e-6) as f32))
            .min((height - 16.) / ((by1 - by0).max(1e-6) as f32))
            .min(500.) as f64;
        let to_screen = |p: crate::model::Point, rect: Rect| -> Pos2 {
            pos2(
                rect.left() + 8. + ((p.x - bx0) * scale) as f32,
                rect.bottom() - 8. - ((p.y - by0) * scale) as f32,
            )
        };
        let draw_ring = |ui: &Ui,
                         rect: Rect,
                         ring: &[crate::model::Point],
                         color: Color32,
                         width: f32,
                         dashed: bool,
                         filled: bool| {
            let points: Vec<Pos2> = ring.iter().map(|p| to_screen(*p, rect)).collect();
            if points.len() < 2 {
                return;
            }
            if filled && points.len() >= 3 {
                ui.painter().add(egui::Shape::convex_polygon(
                    points.clone(),
                    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 40),
                    Stroke::new(width, color),
                ));
            } else if dashed {
                for pair in points.windows(2) {
                    dashed_segment(ui.painter(), pair[0], pair[1], color, width);
                }
            } else {
                ui.painter()
                    .add(egui::Shape::line(points, Stroke::new(width, color)));
            }
        };
        let pick = |snapshot: &review::Snapshot, rect: Rect, pointer: Pos2| -> Option<u64> {
            let point = crate::model::Point::new(
                bx0 + ((pointer.x - rect.left() - 8.) as f64) / scale,
                by0 + ((rect.bottom() - 8. - pointer.y) as f64) / scale,
            );
            review::hit_test_elements(&snapshot.elements, point, (6. / scale).max(0.03))
        };
        let hover = ui.input(|i| i.pointer.hover_pos());
        match mode {
            DisplayMode::SideBySide => {
                ui.columns(2, |columns| {
                    for (index, (title, snapshot)) in [
                        (language.translate("Frozen baseline (before)"), before),
                        (language.translate("Frozen result (after)"), Some(after)),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let ui = &mut columns[index];
                        ui.set_width(panel_width);
                        ui.small(title);
                        let (rect, response) =
                            ui.allocate_exact_size(egui::vec2(panel_width, height), Sense::click());
                        ui.painter().rect_filled(rect, 4., PANEL_ALT);
                        if let Some(snapshot) = snapshot {
                            if response.clicked() {
                                selection.clear();
                                if let Some(id) = hover
                                    .filter(|p| rect.contains(*p))
                                    .and_then(|p| pick(snapshot, rect, p))
                                {
                                    selection.push(id);
                                }
                            }
                            for element in &snapshot.elements {
                                for ring in
                                    review::snapshot_element_plan_paths(element, &snapshot.elements)
                                {
                                    let selected = selection.contains(&element.id);
                                    draw_ring(
                                        ui,
                                        rect,
                                        &ring,
                                        if selected {
                                            OVERLAY_SELECTED
                                        } else {
                                            OVERLAY_UNCHANGED
                                        },
                                        if selected { 2. } else { 1. },
                                        false,
                                        !matches!(element.shape, Shape::Opening { .. }),
                                    );
                                }
                            }
                        }
                    }
                });
            }
            DisplayMode::OverlayDiff => {
                ui.small(language.translate("Frozen 2D overlay diff"));
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(panel_width, height), Sense::click());
                ui.painter().rect_filled(rect, 4., Color32::from_gray(248));
                if let Some(before) = before {
                    for element in &before.elements {
                        let change = changes
                            .get(&element.id)
                            .map(String::as_str)
                            .unwrap_or("unchanged");
                        for ring in review::snapshot_element_plan_paths(element, &before.elements) {
                            match change {
                                "removed" => draw_ring(
                                    ui,
                                    rect,
                                    &ring,
                                    OVERLAY_REMOVED,
                                    2.5,
                                    true,
                                    !matches!(element.shape, Shape::Opening { .. }),
                                ),
                                "modified" => {
                                    draw_ring(ui, rect, &ring, OVERLAY_UNCHANGED, 1.5, true, false)
                                }
                                _ => {}
                            }
                        }
                    }
                }
                for element in &after.elements {
                    let change = changes
                        .get(&element.id)
                        .map(String::as_str)
                        .unwrap_or("unchanged");
                    for ring in review::snapshot_element_plan_paths(element, &after.elements) {
                        let selected = selection.contains(&element.id);
                        let (color, width, dashed, filled) = match change {
                            "added" => (OVERLAY_ADDED, 2.5, false, true),
                            "modified" => (OVERLAY_MODIFIED, 3., false, true),
                            "removed" => continue,
                            _ => (OVERLAY_UNCHANGED, 1., false, false),
                        };
                        draw_ring(
                            ui,
                            rect,
                            &ring,
                            if selected { OVERLAY_SELECTED } else { color },
                            if selected { width + 1.5 } else { width },
                            dashed,
                            filled,
                        );
                    }
                }
                if response.clicked() {
                    selection.clear();
                    if let Some(pointer) = hover.filter(|p| rect.contains(*p)) {
                        if let Some(id) = pick(after, rect, pointer)
                            .or_else(|| before.and_then(|before| pick(before, rect, pointer)))
                        {
                            selection.push(id);
                        }
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    for (label, color, dashed) in [
                        ("Added", OVERLAY_ADDED, false),
                        ("Removed", OVERLAY_REMOVED, true),
                        ("Old outline", OVERLAY_UNCHANGED, true),
                        ("Modified", OVERLAY_MODIFIED, false),
                        ("Unchanged", OVERLAY_UNCHANGED, false),
                    ] {
                        let (swatch, _) = ui.allocate_exact_size(vec2(16., 10.), Sense::hover());
                        ui.painter().rect_filled(swatch, 1., color);
                        if dashed {
                            dashed_segment(
                                ui.painter(),
                                swatch.left_center(),
                                swatch.right_center(),
                                Color32::from_gray(240),
                                1.5,
                            );
                        }
                        ui.small(language.translate(label));
                    }
                });
                if let Some(summary) = diff["summary"].as_object() {
                    ui.small(format!(
                        "+{} · ~{} · -{} · ={}",
                        summary["added"].as_u64().unwrap_or(0),
                        summary["modified"].as_u64().unwrap_or(0),
                        summary["removed"].as_u64().unwrap_or(0),
                        summary["unchanged"].as_u64().unwrap_or(0)
                    ));
                }
            }
        }
    }
    /// Frozen 3D pair on one shared camera; the same input mapping as the live
    /// candidate comparison. New results never steal focus or move the camera.
    fn review_3d_pair(
        ui: &mut Ui,
        language: UiLanguage,
        state: &mut ReviewUi,
        project: &Project,
        sides: [Option<&review::Snapshot>; 2],
        record: &review::Record,
        renderer: Option<&SceneRenderer>,
    ) {
        ui.collapsing(language.translate("Frozen 3D pair"), |ui| {
            ui.small(
                language
                    .translate("Shift + middle-drag to orbit · Right-drag to pan · Scroll to zoom"),
            );
            if ui.button(language.translate("Fit both")).clicked() {
                state.fit = true;
            }
            let available = ui.available_width();
            let side_by_side = available >= 420.;
            let width = if side_by_side {
                (available - ui.spacing().item_spacing.x) / 2.
            } else {
                available
            }
            .max(20.);
            let mut views = Vec::new();
            {
                let mut allocate = |ui: &mut Ui, index: usize| {
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(width, 200.), Sense::click_and_drag());
                    views.push((rect, response, index));
                };
                if side_by_side {
                    ui.columns(2, |columns| {
                        allocate(&mut columns[0], 0);
                        allocate(&mut columns[1], 1);
                    });
                } else {
                    allocate(ui, 0);
                    allocate(ui, 1);
                }
            }
            for (rect, response, _) in &views {
                let middle = ui.input(|i| {
                    i.pointer.button_down(PointerButton::Middle)
                        && i.pointer.hover_pos().is_some_and(|p| rect.contains(p))
                });
                let shift_middle = middle
                    && ui.input(|i| {
                        i.modifiers.shift
                            && i.pointer.press_origin().is_some_and(|p| rect.contains(p))
                    });
                let delta = ui.input(|i| i.pointer.delta());
                if shift_middle {
                    state.camera.orbit_pixels(delta.x.into(), delta.y.into());
                }
                if response.dragged_by(PointerButton::Secondary)
                    || (middle && !ui.input(|i| i.modifiers.shift))
                {
                    state.camera.pan_pixels(
                        delta.x.into(),
                        delta.y.into(),
                        rect.width().into(),
                        rect.height().into(),
                    );
                }
                if response.hovered() {
                    let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                    state.camera.zoom_scroll(scroll.into());
                    ui.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
                }
            }
            if state.renderers.is_none()
                && let Some(live) = renderer
            {
                // Siblings of the app's live renderer share the same device
                // and the same rendering code, like the candidate comparison.
                state.renderers = Some([live.sibling(), live.sibling()]);
            }
            let surfaces = &project.surfaces;
            let style = project.plan_options.model_3d_style;
            let selected = state.selection.clone();
            for (index, (rect, _, _)) in views.iter().enumerate() {
                let Some(snapshot) = sides[index] else {
                    ui.painter().rect_filled(*rect, 0., PANEL_ALT);
                    continue;
                };
                let Some(renderers) = &mut state.renderers else {
                    ui.painter().rect_filled(*rect, 0., PANEL_ALT);
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        language.translate("3D GPU preview unavailable"),
                        FontId::proportional(12.),
                        INK,
                    );
                    continue;
                };
                if state.fit && !snapshot.elements.is_empty() {
                    let mut lo = glam::DVec3::splat(f64::INFINITY);
                    let mut hi = glam::DVec3::splat(f64::NEG_INFINITY);
                    for e in &snapshot.elements {
                        if let Ok(source) = match &e.shape {
                            Shape::ConceptMass { .. } => {
                                crate::concept_mass::derive(e, snapshot.base_z)
                            }
                            Shape::Zone { .. } => crate::zones::derive(e, snapshot.base_z),
                            _ => continue,
                        } {
                            let [min, max] = source.bounds;
                            lo = lo.min(min);
                            hi = hi.max(max);
                        }
                    }
                    if lo.x.is_finite() {
                        state.camera.target = (lo + hi) * 0.5;
                        state.camera.span =
                            ((hi - lo).length() / 22.5_f64.to_radians().cos() * 1.1).max(8.);
                    }
                }
                let pixels = ui.ctx().pixels_per_point();
                let key = if index == 0 {
                    record
                        .before_sha256
                        .clone()
                        .unwrap_or_else(|| record.after_sha256.clone())
                } else {
                    record.after_sha256.clone()
                };
                renderers[index].render_review_frozen(
                    &key,
                    &snapshot.elements,
                    snapshot.base_z,
                    &selected,
                    surfaces,
                    style,
                    project.plan_options.line_width_px,
                    &state.camera,
                    [
                        (rect.width() * pixels).round() as u32,
                        (rect.height() * pixels).round() as u32,
                    ],
                );
                ui.painter().image(
                    renderers[index].texture,
                    *rect,
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    Color32::WHITE,
                );
                AtelierApp::show_geometry_diagnostics(
                    ui,
                    *rect,
                    &renderers[index].diagnostics,
                    language,
                );
            }
            state.fit = false;
        });
    }
}

fn dashed_segment(painter: &Painter, a: Pos2, b: Pos2, color: Color32, width: f32) {
    let delta = b - a;
    let length = delta.length();
    if length <= 1e-3 {
        return;
    }
    let direction = delta / length;
    let dash = 6.0;
    let mut start = 0.0;
    while start < length {
        let end = (start + dash).min(length);
        painter.line_segment(
            [a + direction * start, a + direction * end],
            Stroke::new(width, color),
        );
        start += dash * 2.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_display_mode_defaults_to_side_by_side_and_can_switch_to_overlay() {
        let mut state = ReviewUi::default();
        assert_eq!(state.display_mode, DisplayMode::SideBySide);
        state.display_mode = DisplayMode::OverlayDiff;
        assert_eq!(state.display_mode, DisplayMode::OverlayDiff);
        state.display_mode = DisplayMode::SideBySide;
        assert_eq!(state.display_mode, DisplayMode::SideBySide);
    }
}
