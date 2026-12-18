//! Native review of an immutable script candidate, never a second live Editor.
use super::*;
impl AtelierApp {
    pub(super) fn script_preview_window(&mut self, ctx: &Context) {
        let Some(id) = self.script_preview_id.clone() else {
            return;
        };
        let candidate = self
            .host
            .operations
            .borrow()
            .script_preview(&self.host.document.editor, &id);
        let mut close = false;
        let mut confirm = false;
        let mut cancel = false;
        Window::new(self.language.translate("Script modeling"))
            .id(Id::new("script_modeling_review")).default_width(700.).resizable(true).show(ctx,|ui|{
                let Some(prepared)=candidate.as_ref() else{
                    ui.label(self.language.translate("Script preview expired; inspect the original run before preparing again."));
                    if ui.button(self.language.translate("Close")).clicked(){close=true;}
                    return;
                };
                let record=prepared.project().script_records.last().expect("script preview record");
                let base=record.source.base_run_id.as_ref().and_then(|id|prepared.project().script_records.iter().find(|r|&r.source.run_id==id));
                let mut added=0usize;
                let mut updated=0usize;
                for key in record.outputs.keys() {
                    if record.skipped_user_modified.contains(key){continue;}
                    if base.is_some_and(|b|b.outputs.contains_key(key)){updated+=1;}else{added+=1;}
                }
                ui.label(self.language.translate("Script output is a proposal. Confirm to create editable elements in one transaction."));
                ui.label(format!("{}: {}",self.language.translate("Script version"),record.source.version));
                ui.label(format!("{}: {}",self.language.translate("Added elements"),added));
                ui.label(format!("{}: {}",self.language.translate("Updated elements"),updated));
                ui.label(format!("{}: {}",self.language.translate("Preserved user-modified"),record.skipped_user_modified.len()));
                ui.label(format!("{}: {}",self.language.translate("Removed elements"),record.removed_keys.len()));
                if let Some(base)=record.source.base_run_id.as_ref(){ui.label(format!("{}: {}",self.language.translate("Re-run base run"),base));}
                ui.monospace(&record.source.run_id);
                ui.collapsing(self.language.translate("Script parameters and source"),|ui|{
                    ui.monospace(serde_json::to_string_pretty(&record.source.parameters).unwrap_or_default());
                    ScrollArea::vertical().max_height(160.).show(ui,|ui|{ui.monospace(&record.source.source);});
                });
                for text in &record.source.assumptions {ui.label(text);}
                for isometric in [false,true] {
                    ui.label(self.language.translate(if isometric {"3D proposal preview"} else {"Floor plan proposal preview"}));
                    draw_proposal(ui,prepared.project(),record,isometric);
                }
                ui.horizontal(|ui|{
                    if ui.button(self.language.translate("Confirm script proposal")).clicked(){confirm=true;}
                    if ui.button(self.language.translate("Cancel preview")).clicked(){cancel=true;}
                    if ui.button(self.language.translate("Close")).clicked(){close=true;}
                });
            });
        if confirm {
            let response = self
                .host
                .operations
                .borrow_mut()
                .confirm_script(&mut self.host.document.editor, &id);
            self.automation_feedback = super::automation_ui::automation_result(&response);
            if response.get("error").is_none() {
                if let Some(prepared) = candidate {
                    let ids = prepared
                        .project()
                        .script_records
                        .last()
                        .unwrap()
                        .outputs
                        .values()
                        .copied()
                        .collect::<Vec<_>>();
                    self.locate_changed_objects(&ids);
                }
                close = true;
            }
        }
        if cancel {
            let response = self
                .host
                .operations
                .borrow_mut()
                .cancel_current(&self.host.document.editor, id);
            self.automation_feedback = super::automation_ui::automation_result(&response);
            close = response.get("error").is_none();
        }
        if close {
            self.script_preview_id = None;
        }
    }
}
fn draw_proposal(
    ui: &mut Ui,
    project: &Project,
    record: &crate::scripting::Record,
    isometric: bool,
) {
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width().max(100.), 150.), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4., Color32::from_gray(242));
    let mut lines: Vec<([f64; 2], [f64; 2])> = vec![];
    let project_point = |x: f64, y: f64, z: f64| {
        if isometric {
            [(x - y) * 0.707, (x + y) * 0.35 - z]
        } else {
            [x, -y]
        }
    };
    // Draw actual ring vertices, holes, and vertical envelope, not display bounds.
    // Script v1 creates only undeformed straight-edged ConceptMass geometry.
    for element in project
        .elements
        .iter()
        .filter(|e| record.outputs.values().any(|id| *id == e.id))
    {
        if let Shape::ConceptMass { spec } = &element.shape {
            let elevation = project
                .stories
                .iter()
                .find(|s| s.id == element.story)
                .map_or(0., |s| s.elevation)
                + spec.bottom_offset;
            for ring in std::iter::once(&spec.outline).chain(&spec.holes) {
                for (a, b) in ring
                    .iter()
                    .zip(ring.iter().cycle().skip(1))
                    .take(ring.len())
                {
                    for z in if isometric {
                        vec![elevation, elevation + spec.height]
                    } else {
                        vec![elevation]
                    } {
                        lines.push((project_point(a.x, a.y, z), project_point(b.x, b.y, z)));
                    }
                    if isometric {
                        lines.push((
                            project_point(a.x, a.y, elevation),
                            project_point(a.x, a.y, elevation + spec.height),
                        ));
                    }
                }
            }
        }
    }
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    for (a, b) in &lines {
        for point in [a, b] {
            for axis in 0..2 {
                min[axis] = min[axis].min(point[axis]);
                max[axis] = max[axis].max(point[axis]);
            }
        }
    }
    if lines.is_empty() {
        return;
    }
    let scale = ((rect.width() - 24.) as f64 / (max[0] - min[0]).max(0.01))
        .min((rect.height() - 24.) as f64 / (max[1] - min[1]).max(0.01));
    let pos = |p: [f64; 2]| {
        rect.center()
            + vec2(
                ((p[0] - (min[0] + max[0]) * 0.5) * scale) as f32,
                ((p[1] - (min[1] + max[1]) * 0.5) * scale) as f32,
            )
    };
    for (a, b) in lines {
        painter.line_segment(
            [pos(a), pos(b)],
            Stroke::new(1.5, Color32::from_rgb(38, 110, 190)),
        );
    }
}
