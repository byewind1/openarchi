use super::*;

pub(super) struct SelectionWindow {
    session: u64,
    revision: u64,
    view: View,
    worksheet: Option<u64>,
    story: u32,
    option: Option<u32>,
    owner: Id,
    ids: Vec<u64>,
}

impl AtelierApp {
    pub(super) fn remember_selection_window(&mut self, owner: Id, ids: &[u64]) {
        self.select_all_window = Some(SelectionWindow {
            session: self.host.document.editor.document_session(),
            revision: self.host.document.editor.revision,
            view: self.view,
            worksheet: self
                .host
                .document
                .editor
                .project
                .plan_options
                .active_worksheet,
            story: self.host.document.editor.story,
            option: self
                .host
                .document
                .editor
                .project
                .plan_options
                .active_design_option,
            owner,
            ids: if owner == Id::new("plan_canvas_selection")
                || owner == Id::new("model_canvas_selection")
            {
                Vec::new()
            } else {
                ids.to_vec()
            },
        });
    }

    pub(super) fn select_all_for_tool(&mut self) {
        let e = &self.host.document.editor;
        let tool = e.tool;
        let secondary = self.select_all_window.as_ref().filter(|w| {
            w.session == e.document_session()
                && w.revision == e.revision
                && w.view == self.view
                && w.worksheet == e.project.plan_options.active_worksheet
                && w.story == e.story
                && w.option == e.project.plan_options.active_design_option
                && w.owner != Id::new("plan_canvas_selection")
                && w.owner != Id::new("model_canvas_selection")
        });
        let ids = if tool == Tool::Marquee && e.marquee.is_some() {
            e.elements_in_marquee()
                .into_iter()
                .filter(|id| {
                    e.project.elements.iter().any(|element| {
                        element.id == *id
                            && e.project
                                .plan_options
                                .element_visible(element, &e.project.layers)
                    })
                })
                .collect()
        } else if let Some(window) = secondary {
            window.ids.clone()
        } else if matches!(self.view, View::Figure(_)) {
            // Never substitute the plan behind an unavailable/stale figure.
            Vec::new()
        } else if self.navigation_pane() == viewport_navigation::Pane::Model {
            let selected = e.selection_ids();
            let filter = self.model_view_filter(&selected);
            let result = e.with_geometry_read(|read| {
                e.project
                    .elements
                    .iter()
                    .filter_map(|element| match read.model_includes(element.id, filter) {
                        Ok(true) => Some(Ok(element.id)),
                        Ok(false) => None,
                        Err(error) => Some(Err(error)),
                    })
                    .collect::<Result<Vec<_>, _>>()
            });
            match result.and_then(|r| r) {
                Ok(ids) => ids,
                Err(error) => {
                    self.host.document.editor.status =
                        self.language.geometry_diagnostic_message(&error);
                    return;
                }
            }
        } else {
            e.project
                .elements
                .iter()
                .filter(|element| {
                    geometry::element_on_plan_story(&e.project, element, e.story)
                        && e.project
                            .plan_options
                            .element_visible(element, &e.project.layers)
                })
                .map(|e| e.id)
                .collect()
        };
        let ids = self
            .canvas_selection_scope(&ids)
            .into_iter()
            .filter(|id| {
                let element = self
                    .host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .find(|e| e.id == *id)
                    .unwrap();
                self.drafting_selection_type().map_or_else(
                    || tool_matches(tool, element),
                    |kind| crate::transfer::TransferType::of(element) == Some(kind),
                )
            })
            .collect::<Vec<_>>();
        let ids = if tool == Tool::Marquee && self.host.document.editor.marquee.is_some() {
            self.host
                .document
                .editor
                .elements_in_marquee()
                .into_iter()
                .filter(|id| ids.contains(id))
                .collect()
        } else {
            ids
        };
        // The filtered allowed set also constrains group expansion.
        self.host
            .document
            .editor
            .set_scoped_selection(ids.clone(), &ids);
    }

    pub(super) fn selection_settings_notice(&self, ui: &mut Ui) {
        if let Some(settings) = &self.selection_settings
            && self.host.document.editor.selection_ids().len() > 1
        {
            ui.label(self.language.translate("Editing {count} elements of the first selected type; only changed fields apply.")
                .replace("{count}", &settings.count().to_string()));
        }
    }
}

fn tool_matches(tool: Tool, element: &Element) -> bool {
    use crate::model::OpeningKind;
    matches!(
        (tool, &element.shape),
        (Tool::Select | Tool::Marquee, _)
            | (Tool::Wall, Shape::Wall { .. })
            | (Tool::Slab, Shape::Slab { .. })
            | (Tool::Column, Shape::Column { .. })
            | (Tool::Beam, Shape::Beam { .. })
            | (Tool::Roof, Shape::Roof { .. })
            | (Tool::Stair, Shape::Stair { .. })
            | (Tool::ConceptMass, Shape::ConceptMass { .. })
            | (Tool::Zone, Shape::Zone { .. })
            | (Tool::Polyline, Shape::Polyline { .. })
            | (
                Tool::Door,
                Shape::Opening {
                    kind: OpeningKind::Door,
                    ..
                }
            )
            | (
                Tool::Window,
                Shape::Opening {
                    kind: OpeningKind::Window,
                    ..
                }
            )
    )
}
