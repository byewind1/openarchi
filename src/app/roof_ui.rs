use super::*;

/// Numeric roof stages keep their own display origin: the pivot/baseline start
/// for angular modes, the first contour corner for deltas.
fn roof_numeric_anchor(draft: crate::roof::RoofDraft) -> Option<(Point, u8)> {
    match draft {
        crate::roof::RoofDraft::PivotEnd { start } => Some((start, 2)),
        crate::roof::RoofDraft::RotatedContour { rectangle, .. } => match rectangle {
            crate::slab_creation::SlabDraft::BaselineEnd { start } => Some((start, 3)),
            crate::slab_creation::SlabDraft::Width { start, .. } => Some((start, 4)),
        },
        crate::roof::RoofDraft::ContourEnd { first, .. } => Some((first, 5)),
        _ => None,
    }
}

impl AtelierApp {
    pub(super) fn advance_roof_input(&mut self, pointer: Point) {
        let before = self.host.document.editor.roof_draft;
        let point = if self.tracker_locked
            && let Some(draft) = before
        {
            match draft.numeric_target(self.tracker_a, self.tracker_b) {
                Ok(point) => point,
                Err(error) => {
                    self.host.document.editor.status = error;
                    return;
                }
            }
        } else {
            pointer
        };
        self.host.document.editor.click(point, 0.);
        if self.host.document.editor.roof_draft != before {
            self.tracker_locked = false;
            self.tracker_a = 0.;
            self.tracker_b = 0.;
        }
    }
    pub(super) fn roof_tracker(&mut self, ui: &mut Ui) {
        if self.host.document.editor.roof_polygon_draft.is_some() {
            return;
        }
        let draft = self.host.document.editor.roof_draft;
        let pivot = matches!(draft, Some(crate::roof::RoofDraft::PivotEnd { .. }));
        let baseline = matches!(
            draft,
            Some(crate::roof::RoofDraft::RotatedContour {
                rectangle: crate::slab_creation::SlabDraft::BaselineEnd { .. },
                ..
            })
        );
        let width = matches!(
            draft,
            Some(crate::roof::RoofDraft::RotatedContour {
                rectangle: crate::slab_creation::SlabDraft::Width { .. },
                ..
            })
        );
        let angular = pivot || baseline;
        let numeric =
            angular || width || matches!(draft, Some(crate::roof::RoofDraft::ContourEnd { .. }));
        if let Some(draft) = draft
            && numeric
            && let Some((anchor, stage)) = roof_numeric_anchor(draft)
        {
            let raw = Point::new(self.hover_point.x - anchor.x, self.hover_point.y - anchor.y);
            let input = self.creation_tracker_buoy(ui, anchor, stage, raw, true, false, |target| {
                draft.numeric_values(target).unwrap_or((0., 0.))
            });
            if input.confirm {
                self.advance_roof_input(input.target);
                self.reset_creation_tracker(ui);
                ui.ctx().request_repaint();
                return;
            }
        }
        let enter =
            numeric && ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers == Modifiers::NONE);
        let strip = Frame::new()
            .fill(PANEL_ALT)
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_min_height(40.);
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    if numeric {
                        Self::label(ui, self.language.translate("TRACKER"));
                        let label = ui.label(self.language.translate(if angular {
                            "Length"
                        } else if width {
                            "Signed width"
                        } else {
                            "ΔX"
                        }));
                        if ui
                            .add(
                                DragValue::new(&mut self.tracker_a)
                                    .speed(0.01)
                                    .fixed_decimals(3)
                                    .suffix(" m"),
                            )
                            .labelled_by(label.id)
                            .changed()
                        {
                            self.tracker_locked = true;
                        }
                        if !width {
                            let label = ui.label(self.language.translate(if angular {
                                "Angle"
                            } else {
                                "ΔY"
                            }));
                            if ui
                                .add(
                                    DragValue::new(&mut self.tracker_b)
                                        .speed(0.1)
                                        .fixed_decimals(if angular { 2 } else { 3 })
                                        .suffix(if angular { " °" } else { " m" }),
                                )
                                .labelled_by(label.id)
                                .changed()
                            {
                                self.tracker_locked = true;
                            }
                        }
                        ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                        ui.checkbox(&mut self.tracker_locked, self.language.translate("Lock"));
                        if ui
                            .button(self.language.translate(if pivot {
                                "Set pivot [Enter]"
                            } else if baseline {
                                "Set baseline [Enter]"
                            } else {
                                "Create [Enter]"
                            }))
                            .clicked()
                            || enter
                        {
                            self.advance_roof_input(self.hover_point);
                        }
                    } else {
                        self.tracker_locked = false;
                        ui.label(self.language.translate(match draft {
                            Some(crate::roof::RoofDraft::RiseSide { .. }) => {
                                "Roof · Click the slope side"
                            }
                            Some(crate::roof::RoofDraft::ContourStart { .. }) => {
                                "Roof · Click the first rectangle corner"
                            }
                            _ => "Tracker · click a start node",
                        }));
                    }
                    if draft.is_some() && ui.button(self.language.translate("Cancel")).clicked() {
                        self.host.document.editor.cancel_wall_draft();
                        self.tracker_locked = false;
                    }
                });
            });
        self.remember_creation_strip(ui, strip.response.rect);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (Context, AtelierApp) {
        let ctx = Context::default();
        AtelierApp::style(&ctx);
        let mut app = AtelierApp::from_renderer(None, "test".into());
        app.host.document.editor = Editor::new(Project::default());
        app.host.document.editor.snap = false;
        app.plan_center = Point::default();
        app.plan_scale = 50.;
        (ctx, app)
    }
    fn key(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }
    fn frame(ctx: &Context, app: &mut AtelierApp, events: Vec<Event>) {
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.))),
                events,
                ..Default::default()
            },
            |ui| app.roof_tracker(ui),
        );
        output.textures_delta.clear();
    }
    #[test]
    fn roof_tracker_types_pivot_length_angle_with_units() {
        let (ctx, mut app) = setup();
        app.host.document.editor.set_tool(Tool::Roof);
        app.host.document.editor.roof_draft = Some(crate::roof::RoofDraft::PivotEnd {
            start: Point::new(2., 2.),
        });
        app.hover_point = Point::new(3., 2.);
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![key(Key::D), Event::Text("4m".into())]);
        frame(&ctx, &mut app, vec![key(Key::A), Event::Text("90".into())]);
        assert!((app.tracker_a - 4.).abs() < 1e-9);
        assert!((app.tracker_b - 90.).abs() < 1e-9);
        frame(&ctx, &mut app, vec![key(Key::Enter)]);
        assert!(!matches!(
            app.host.document.editor.roof_draft,
            Some(crate::roof::RoofDraft::PivotEnd { .. })
        ));
    }
}
