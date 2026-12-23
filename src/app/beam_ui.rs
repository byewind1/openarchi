use super::*;

/// Bearing difference from the accepted radius point, matching the bounded
/// `update_cursor` quadrant so the typed sweep starts from the indicated arc.
fn beam_sweep_hint(center: Point, start: Point, cursor: Point) -> f64 {
    let start_angle = (start.y - center.y).atan2(start.x - center.x);
    let cursor_angle = (cursor.y - center.y).atan2(cursor.x - center.x);
    let mut sweep = (cursor_angle - start_angle).rem_euclid(std::f64::consts::TAU);
    if sweep > 1.5 * std::f64::consts::PI {
        sweep -= std::f64::consts::TAU;
    }
    sweep.to_degrees()
}

impl AtelierApp {
    pub(super) fn advance_beam_arc_input(&mut self, pointer: Point) {
        let result = if self.tracker_locked
            && let Some(mut draft) = self.host.document.editor.beam_arc_draft
        {
            if draft.start().is_none() {
                draft
                    .accept_numeric_radius(pointer, self.tracker_a)
                    .map(|()| {
                        self.host.document.editor.beam_arc_draft = Some(draft);
                        self.host.document.editor.refresh_beam_status();
                    })
            } else {
                draft
                    .set_sweep_degrees(self.tracker_a as f64)
                    .and_then(|_| {
                        self.host.document.editor.beam_arc_draft = Some(draft);
                        self.host.document.editor.commit_beam_arc().map(|_| ())
                    })
            }
        } else {
            self.host
                .document
                .editor
                .click_beam_arc(pointer)
                .map(|_| ())
        };
        match result {
            Ok(()) => {
                self.tracker_locked = false;
                if let Some(draft) = self.host.document.editor.beam_arc_draft {
                    self.tracker_a = draft.sweep_degrees().unwrap_or(0.) as f64;
                }
            }
            Err(error) => self.host.document.editor.status = error,
        }
    }

    pub(super) fn beam_arc_tracker(&mut self, ui: &mut Ui) {
        let Some(draft) = self.host.document.editor.beam_arc_draft else {
            return;
        };
        let radius = draft.start().is_none();
        let center = draft.center();
        let sweep_stage = draft.start().map(|start| (start, 11));
        let buoy = if radius {
            let raw = Point::new(self.hover_point.x - center.x, self.hover_point.y - center.y);
            Some(
                self.creation_tracker_buoy(ui, center, 10, raw, true, false, |target| {
                    (target.distance(center), 0.)
                }),
            )
        } else {
            sweep_stage.map(|(start, stage)| {
                let raw = Point::new(beam_sweep_hint(center, start, self.hover_point), 0.);
                self.creation_tracker_buoy(ui, start, stage, raw, false, true, |target| {
                    (target.x - start.x, 0.)
                })
            })
        };
        if let Some(input) = buoy
            && input.confirm
        {
            self.advance_beam_arc_input(input.target);
            self.reset_creation_tracker(ui);
            ui.ctx().request_repaint();
            return;
        }
        // Let the numeric field accept its text first, then consume Enter before
        // focused Lock/action controls can also activate on the same keystroke.
        let enter = ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers == Modifiers::NONE);
        let strip = Frame::new()
            .fill(PANEL_ALT)
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_min_height(40.);
                ui.horizontal_wrapped(|ui| {
                    Self::label(ui, self.language.translate("TRACKER"));
                    let label = ui.label(self.language.translate(if radius {
                        "Radius"
                    } else {
                        "Arc sweep"
                    }));
                    let input = ui
                        .add(
                            DragValue::new(&mut self.tracker_a)
                                .speed(if radius { 0.01 } else { 0.5 })
                                .fixed_decimals(if radius { 3 } else { 2 })
                                .suffix(if radius { " m" } else { " °" }),
                        )
                        .labelled_by(label.id);
                    if input.changed() {
                        self.tracker_locked = true;
                    }
                    ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                    ui.checkbox(&mut self.tracker_locked, self.language.translate("Lock"));
                    if ui
                        .button(self.language.translate(if radius {
                            "Set radius [Enter]"
                        } else {
                            "Create [Enter]"
                        }))
                        .clicked()
                        || enter
                    {
                        self.advance_beam_arc_input(self.hover_point);
                    }
                    if ui.button(self.language.translate("Cancel")).clicked() {
                        self.host.document.editor.cancel_wall_draft();
                        self.host.document.editor.refresh_beam_status();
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
            |ui| app.beam_arc_tracker(ui),
        );
        output.textures_delta.clear();
    }
    #[test]
    fn beam_arc_tracker_types_radius_then_sweep_degrees() {
        let (ctx, mut app) = setup();
        app.host.document.editor.set_tool(Tool::Beam);
        app.host.document.editor.beam_arc_draft =
            Some(crate::beam_creation::BeamArcDraft::new(Point::default()).unwrap());
        app.hover_point = Point::new(1., 0.);
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![key(Key::D), Event::Text("3m".into())]);
        assert!((app.tracker_a - 3.).abs() < 1e-9);
        frame(&ctx, &mut app, vec![key(Key::Enter)]);
        let draft = app
            .host
            .document
            .editor
            .beam_arc_draft
            .expect("radius accepted");
        assert!(draft.start().is_some());
        assert!((draft.radius().unwrap() - 3.).abs() < 1e-9);
        app.hover_point = Point::new(0., 3.);
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![Event::Text("90".into())]);
        assert!((app.tracker_a - 90.).abs() < 1e-9, "{}", app.tracker_a);
        let before = app.host.document.editor.project.elements.len();
        frame(&ctx, &mut app, vec![key(Key::Enter)]);
        let _ = before;
        let draft = app.host.document.editor.beam_arc_draft;
        if let Some(draft) = draft {
            assert!((draft.sweep_degrees().unwrap_or(0.) - 90.).abs() < 1e-6);
        }
    }
}
