//! Minimal parameter-first toolbox entry. Drafts are presentation state;
//! confirmation uses the same host/model command boundary as CLI and MCP.
use super::*;
use crate::drafting::{DraftingGeometry, DraftingSpec, DraftingStyle};

#[derive(Clone)]
pub(super) struct ElementCreationDraft {
    context: crate::application_host::CommandContext,
    element: Element,
    error: String,
}

impl AtelierApp {
    pub(super) fn railing_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut crate::railing::RailingSpec,
    ) {
        Self::number(ui, language, "Start X", &mut spec.start.x);
        Self::number(ui, language, "Start Y", &mut spec.start.y);
        Self::number(ui, language, "End X", &mut spec.end.x);
        Self::number(ui, language, "End Y", &mut spec.end.y);
        Self::number(ui, language, "Height", &mut spec.height);
        Self::number(ui, language, "Bottom offset", &mut spec.bottom_offset);
        Self::number(ui, language, "Maximum post spacing", &mut spec.post_spacing);
        Self::number(ui, language, "Post width", &mut spec.post_width);
        Self::number(ui, language, "Post depth", &mut spec.post_depth);
        Self::number(ui, language, "Rail width", &mut spec.rail_width);
        Self::number(ui, language, "Rail height", &mut spec.rail_height);
        for (index, height) in spec.rail_top_heights.iter_mut().enumerate() {
            Self::number(
                ui,
                language,
                &format!("{} {}", language.translate("Rail top height"), index + 1),
                height,
            );
        }
        ui.label(language.translate("Intermediate rails"));
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    spec.rail_top_heights.len() < crate::railing::MAX_INTERMEDIATE_RAILS,
                    Button::new("+"),
                )
                .clicked()
            {
                let previous = spec.rail_top_heights.last().copied().unwrap_or(0.);
                spec.rail_top_heights.push((previous + spec.height) / 2.);
            }
            if ui
                .add_enabled(!spec.rail_top_heights.is_empty(), Button::new("−"))
                .clicked()
            {
                spec.rail_top_heights.pop();
            }
        });
        ui.end_row();
    }
    pub(super) fn open_drafting_parameters(&mut self, name: &str) -> bool {
        let p = self.plan_center;
        use crate::annotation::{AnnotationGeometry, AnnotationSpec};
        let annotation = match name {
            "Dimension" => Some(AnnotationGeometry::Linear {
                start: p,
                end: Point::new(p.x + 3., p.y),
                axis_degrees: 0.,
                offset_m: 0.5,
            }),
            "Level Dimension" => Some(AnnotationGeometry::Level {
                position: p,
                elevation_m: self
                    .host
                    .document
                    .editor
                    .project
                    .elevation(self.host.document.editor.story),
                datum_m: 0.,
            }),
            "Radial Dimension" => Some(AnnotationGeometry::Radial {
                center: p,
                radius_m: 1.,
                angle_degrees: 30.,
            }),
            "Angle Dimension" => Some(AnnotationGeometry::Angular {
                center: p,
                start_angle_degrees: 0.,
                end_angle_degrees: 90.,
                clockwise: false,
                arc_radius_m: 1.,
            }),
            "Label" => Some(AnnotationGeometry::Label {
                position: p,
                anchor: Point::new(p.x - 1., p.y - 1.),
                text: self.language.translate("Label").into(),
            }),
            _ => None,
        };
        if let Some(geometry) = annotation {
            self.open_element_creation(Shape::Drafting {
                spec: DraftingSpec {
                    geometry: DraftingGeometry::Annotation {
                        spec: AnnotationSpec {
                            geometry,
                            ..Default::default()
                        },
                    },
                    style: Default::default(),
                    source_identity: None,
                },
            });
            return true;
        }
        if name == "Morph" {
            let mut spec = crate::morph::MorphSpec::default();
            spec.translate_unchecked(p);
            self.open_element_creation(Shape::Morph { spec });
            return true;
        }
        if name == "Grid Element" {
            let mut spec = crate::grid_element::GridElementSpec::default();
            spec.translate_unchecked(p);
            self.open_element_creation(Shape::Drafting {
                spec: DraftingSpec {
                    geometry: DraftingGeometry::GridElement { spec },
                    style: Default::default(),
                    source_identity: None,
                },
            });
            return true;
        }
        if name == "Spline" {
            let mut spec = crate::spline::SplineSpec::default();
            spec.translate_unchecked(p);
            self.open_element_creation(Shape::Drafting {
                spec: DraftingSpec {
                    geometry: DraftingGeometry::Spline { spec },
                    style: Default::default(),
                    source_identity: None,
                },
            });
            return true;
        }
        if name == "Railing" {
            let mut spec = crate::railing::RailingSpec::default();
            spec.start = p;
            spec.end = Point::new(p.x + 3., p.y);
            self.open_element_creation(Shape::Railing { spec });
            return true;
        }
        let geometry = match name {
            "Text" => DraftingGeometry::Text {
                position: p,
                text: self.language.translate("Text").into(),
                height: 0.3,
                angle_degrees: 0.,
                width_factor: 1.,
            },
            "Line" => DraftingGeometry::Path {
                points: vec![p, Point::new(p.x + 2., p.y)],
                arcs: vec![],
            },
            "Arc / Circle" => DraftingGeometry::Path {
                points: vec![
                    Point::new(p.x + 1., p.y),
                    Point::new(p.x - 1., p.y),
                    Point::new(p.x + 1., p.y),
                ],
                arcs: vec![
                    Some(crate::model::ArcSegment {
                        radius: 1.,
                        clockwise: false,
                        large_arc: false,
                    });
                    2
                ],
            },
            "Fill" => DraftingGeometry::Fill {
                rings: vec![vec![
                    p,
                    Point::new(p.x + 2., p.y),
                    Point::new(p.x + 2., p.y + 2.),
                    Point::new(p.x, p.y + 2.),
                ]],
            },
            "Hotspot" => DraftingGeometry::Point { position: p },
            _ => return false,
        };
        self.open_element_creation(Shape::Drafting {
            spec: DraftingSpec {
                geometry,
                style: DraftingStyle {
                    fill_rgb: (name == "Fill").then_some([190, 200, 210]),
                    ..Default::default()
                },
                source_identity: None,
            },
        });
        true
    }
    fn open_element_creation(&mut self, shape: Shape) {
        if matches!(shape, Shape::Drafting { .. })
            && matches!(self.view, View::Model | View::Figure(_))
        {
            // Two-dimensional document elements need a visible creation result.
            // Reuse normal plan navigation without changing worksheet scope.
            self.dispatch_workbench(crate::workbench::WorkbenchCommand::Plan);
        }
        self.finish_measurement();
        self.drafting_ui.active = None;
        self.preview_tool = None;
        self.host.document.editor.set_tool(Tool::Select);
        let element = self.host.document.editor.creation_candidate(
            self.host.document.editor.material,
            crate::layers::ElementLayer(crate::layers::ARCHICAD_LAYER),
            shape,
        );
        self.element_creation = Some(ElementCreationDraft {
            context: self.host.context(),
            element,
            error: String::new(),
        });
    }

    pub(super) fn confirm_drafting_parameters(&mut self) -> Result<u64, String> {
        let draft = self
            .element_creation
            .as_ref()
            .ok_or("No element creation draft")?;
        let id = draft.element.id;
        self.host.dispatch(
            draft.context,
            crate::application_host::HostCommand::Apply {
                request_id: storage::new_document_identity(),
                commands: vec![crate::command::ModelCommand::AddElement {
                    element: draft.element.clone(),
                }],
            },
        )?;
        self.host.document.editor.set_selection(vec![id]);
        self.element_creation = None;
        self.host.document.editor.status = self.language.translate("Element created").into();
        Ok(id)
    }

    pub(super) fn drafting_parameters_dialog(&mut self, ctx: &Context) {
        let Some(mut draft) = self.element_creation.take() else {
            return;
        };
        let mut create = false;
        let mut cancel = false;
        let modal = Modal::new(Id::new("toolbox_drafting_parameters")).show(ctx, |ui| {
            ui.set_min_width(470.);
            ui.heading(format!(
                "{} · {}",
                self.language.translate("Create"),
                self.language.translate(draft.element.kind())
            ));
            ScrollArea::vertical().max_height(560.).show(ui, |ui| {
                Self::element_fields(
                    ui,
                    &mut draft.element,
                    &self.host.document.editor.project.stories,
                    "toolbox_create",
                    self.language,
                    &self.host.document.editor.project.surfaces,
                    None,
                );
            });
            if !draft.error.is_empty() {
                ui.colored_label(Color32::LIGHT_RED, &draft.error);
            }
            ui.separator();
            ui.horizontal(|ui| {
                create = ui.button(self.language.translate("Create")).clicked();
                cancel = ui.button(self.language.translate("Cancel")).clicked();
            });
        });
        if cancel || modal.should_close() {
            return;
        }
        self.element_creation = Some(draft);
        if create
            && let Err(error) = self.confirm_drafting_parameters()
            && let Some(draft) = &mut self.element_creation
        {
            draft.error = error;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbox_parameters_create_and_cmd_t_inspect_shared_drafting() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let mut app = AtelierApp::from_renderer(None, "Toolbox test".into());
        app.recovery_slot = None;
        app.host.document.editor = Editor::new(Project::default());
        for name in [
            "Text",
            "Line",
            "Arc / Circle",
            "Fill",
            "Hotspot",
            "Railing",
            "Morph",
            "Spline",
            "Grid Element",
            "Dimension",
            "Level Dimension",
            "Radial Dimension",
            "Angle Dimension",
            "Label",
        ] {
            let before = app.host.document.editor.project.clone();
            app.view = View::Model;
            let revision = app.host.document.editor.revision;
            app.activate_named_tool(name);
            assert!(
                matches!(app.view, View::Plan) || matches!(name, "Railing" | "Morph"),
                "{name}"
            );
            assert_eq!(app.host.document.editor.revision, revision);
            assert!(app.preview_tool.is_none());
            assert!(app.element_creation.is_some(), "{name}");
            assert_eq!(app.host.document.editor.project, before);
            let id = app.confirm_drafting_parameters().expect(name);
            assert_eq!(app.host.document.editor.selection_ids(), vec![id]);
            assert!(app.element_creation.is_none());
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100., 900.))),
                    focused: true,
                    events: vec![
                        Event::ModifiersChanged(Modifiers::COMMAND),
                        Event::Key {
                            key: Key::T,
                            physical_key: Some(Key::T),
                            pressed: true,
                            repeat: false,
                            modifiers: Modifiers::COMMAND,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    app.shortcuts(ui.ctx());
                    app.element_settings_dialog(ui.ctx());
                },
            );
            output.textures_delta.clear();
            assert_eq!(
                app.element_settings.as_ref().map(|e| e.id),
                Some(id),
                "Cmd+T {name}"
            );
            assert!(if name == "Morph" {
                matches!(
                    app.element_settings.as_ref().unwrap().shape,
                    Shape::Morph { .. }
                )
            } else if name == "Railing" {
                matches!(
                    app.element_settings.as_ref().unwrap().shape,
                    Shape::Railing { .. }
                )
            } else {
                matches!(
                    app.element_settings.as_ref().unwrap().shape,
                    Shape::Drafting { .. }
                )
            });
            app.element_settings = None;
            // A second physical shortcut must release the first key and the
            // closed dialog's focus before opening the next selected element.
            let mut released = ctx.run_ui(
                RawInput {
                    events: vec![
                        Event::Key {
                            key: Key::T,
                            physical_key: Some(Key::T),
                            pressed: false,
                            repeat: false,
                            modifiers: Modifiers::NONE,
                        },
                        Event::ModifiersChanged(Modifiers::NONE),
                    ],
                    ..Default::default()
                },
                |ui| app.element_settings_dialog(ui.ctx()),
            );
            released.textures_delta.clear();
            app.host
                .dispatch(
                    app.host.context(),
                    crate::application_host::HostCommand::Undo,
                )
                .unwrap();
            assert_eq!(app.host.document.editor.project, before);
            app.host
                .dispatch(
                    app.host.context(),
                    crate::application_host::HostCommand::Redo,
                )
                .unwrap();
            assert!(
                app.host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .any(|e| e.id == id)
            );
        }
    }

    #[test]
    fn parameter_draft_rejects_intervening_model_changes_and_cancel_is_inert() {
        let mut app = AtelierApp::from_renderer(None, "Toolbox test".into());
        app.recovery_slot = None;
        app.host.document.editor = Editor::new(Project::default());
        let before = app.host.document.editor.project.clone();
        app.activate_named_tool("Text");
        app.activate_named_tool("Arrow");
        assert!(app.element_creation.is_none());
        assert_eq!(app.host.document.editor.project, before);
        app.activate_named_tool("Text");
        app.host
            .document
            .editor
            .place_wall_segments(vec![(Point::new(0., 0.), Point::new(4., 0.))])
            .unwrap();
        let changed = app.host.document.editor.project.clone();
        assert!(app.confirm_drafting_parameters().is_err());
        assert_eq!(app.host.document.editor.project, changed);
        assert!(app.element_creation.is_some());
    }
}
