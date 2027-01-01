use super::*;

impl AtelierApp {
    fn surface_name(&self, reference: &crate::surfaces::SurfaceRef) -> String {
        if let Some(id) = reference.id() {
            self.host
                .document
                .editor
                .project
                .surfaces
                .name(id)
                .to_owned()
        } else {
            self.language.translate("Use element surface").to_owned()
        }
    }

    fn ifc_semantic_inspector_ui(&self, ui: &mut Ui, element: &Element) {
        let project = &self.host.document.editor.project;
        if project.ifc_semantics.is_empty() {
            return;
        }
        let layer = &project.ifc_semantics;
        let Some(semantic) = element
            .semantic_key
            .as_deref()
            .and_then(|key| layer.element_by_global_id(key))
            .or_else(|| {
                element
                    .semantic_key
                    .as_deref()
                    .and_then(|key| key.parse::<u64>().ok())
                    .and_then(|id| layer.element_by_ifc_id(id))
            })
        else {
            return;
        };
        fn find_spatial<'a>(
            nodes: &'a [crate::ifc_semantic::IfcSpatialNode],
            id: u64,
        ) -> Option<&'a crate::ifc_semantic::IfcSpatialNode> {
            for node in nodes {
                if node.ifc_id == Some(id) {
                    return Some(node);
                }
                if let Some(found) = find_spatial(&node.children, id) {
                    return Some(found);
                }
            }
            None
        }
        let ifc_storey = semantic.ifc_id.and_then(|ifc_id| {
            layer.relationships.iter().find_map(|relation| {
                if relation.kind != "IfcRelContainedInSpatialStructure"
                    || !relation.related_ids.contains(&ifc_id)
                {
                    return None;
                }
                let relating = relation.relating_id?;
                find_spatial(&layer.spatial, relating).map(|node| {
                    node.name
                        .clone()
                        .unwrap_or_else(|| node.entity_type.clone())
                })
            })
        });
        let mut opening_lines = Vec::new();
        if let Some(ifc_id) = semantic.ifc_id {
            for relation in &layer.relationships {
                if relation.kind != "IfcRelVoidsElement" || relation.relating_id != Some(ifc_id) {
                    continue;
                }
                for opening_id in &relation.related_ids {
                    let opening = layer.element_by_ifc_id(*opening_id);
                    let opening_label = opening
                        .map(|record| {
                            format!(
                                "{} #{} {}",
                                record.entity_type,
                                record.ifc_id.unwrap_or_default(),
                                record.name.as_deref().unwrap_or("-")
                            )
                        })
                        .unwrap_or_else(|| format!("IfcOpeningElement #{opening_id}"));
                    let fills: Vec<String> = layer
                        .relationships
                        .iter()
                        .filter(|fill| {
                            fill.kind == "IfcRelFillsElement"
                                && fill.relating_id == Some(*opening_id)
                        })
                        .flat_map(|fill| fill.related_ids.iter())
                        .filter_map(|id| layer.element_by_ifc_id(*id))
                        .map(|record| {
                            format!(
                                "{} #{} {}",
                                record.entity_type,
                                record.ifc_id.unwrap_or_default(),
                                record.name.as_deref().unwrap_or("-")
                            )
                        })
                        .collect();
                    if fills.is_empty() {
                        opening_lines.push(opening_label);
                    } else {
                        for fill in fills {
                            opening_lines.push(format!("{opening_label} → {fill}"));
                        }
                    }
                }
            }
        }
        ui.add_space(14.);
        Self::label(ui, self.language.translate("IFC semantics"));
        Grid::new(("inspector_ifc_semantics", element.id))
            .num_columns(2)
            .spacing([14., 6.])
            .show(ui, |ui| {
                Self::property_row(ui, self.language, "IFC type", &semantic.entity_type);
                Self::property_row(
                    ui,
                    self.language,
                    "IFC GlobalId",
                    semantic.global_id.as_deref().unwrap_or("-"),
                );
                Self::property_row(
                    ui,
                    self.language,
                    "IFC name",
                    semantic.name.as_deref().unwrap_or("-"),
                );
                Self::property_row(
                    ui,
                    self.language,
                    "IFC storey",
                    ifc_storey.as_deref().unwrap_or("-"),
                );
            });
        ui.horizontal_wrapped(|ui| {
            Self::label(ui, self.language.translate("IFC openings"));
            if opening_lines.is_empty() {
                ui.label(self.language.translate("No IFC openings"));
            } else {
                for line in &opening_lines {
                    ui.label(line);
                }
            }
        });
        ui.add_space(4.);
        Self::label(ui, self.language.translate("IFC property sets"));
        if semantic.property_sets.is_empty() {
            ui.label(self.language.translate("No IFC properties"));
        } else {
            for set in &semantic.property_sets {
                CollapsingHeader::new(&set.name)
                    .id_salt(("inspector_ifc_pset", element.id, set.name.as_str()))
                    .default_open(true)
                    .show(ui, |ui| {
                        Grid::new(("inspector_ifc_props", element.id, set.name.as_str()))
                            .num_columns(2)
                            .spacing([14., 4.])
                            .show(ui, |ui| {
                                for property in &set.properties {
                                    ui.label(&property.name);
                                    ui.label(&property.value);
                                    ui.end_row();
                                }
                            });
                    });
            }
        }
        let brep_faces: usize = semantic.breps.iter().map(|brep| brep.faces.len()).sum();
        if brep_faces > 0 {
            ui.label(format!(
                "{}: {}",
                self.language.translate("IFC structured Brep"),
                brep_faces
            ));
        }
    }

    fn compact_concept_inspector(&self) -> bool {
        let editor = &self.host.document.editor;
        crate::design_process::service::selected_space(editor).is_some()
            || editor.selected.is_some_and(|id| {
                editor.project.elements.iter().any(|e| {
                    e.id == id
                        && (matches!(e.shape, Shape::ConceptMass { .. })
                            || (matches!(e.shape, Shape::Zone { .. })
                                && (editor
                                    .project
                                    .design_process
                                    .mass_spaces
                                    .iter()
                                    .any(|link| link.zone == id)
                                    || (editor
                                        .project
                                        .design_process
                                        .task()
                                        .is_some_and(|task| task.is_mass())
                                        && e.design_option
                                            == editor.project.plan_options.active_design_option))))
                })
            })
    }

    fn navigator_contents(&mut self, ui: &mut Ui, layout_header_height: f32) {
        if self.tab != Tab::Assistant {
            Self::label(ui, &Self::t(self.language, "NAVIGATOR"));
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (view, icon, tip) in [
                (NavigatorView::ProjectMap, "Project Map", "Project Map"),
                (NavigatorView::ViewMap, "View Map", "View Map"),
                (NavigatorView::LayoutBook, "Layout Book", "Layout Book"),
                (NavigatorView::Publisher, "Publisher", "Publisher Sets"),
            ] {
                if navigator_icons::tab(
                    ui,
                    icon,
                    &Self::t(self.language, tip),
                    self.navigator_view == view,
                )
                .clicked()
                {
                    self.navigator_view = view;
                }
                if view == NavigatorView::ProjectMap {
                    navigator_icons::separator(ui);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                navigator_icons::tab(
                    ui,
                    "Options",
                    &Self::t(self.language, "Navigator options"),
                    false,
                );
            });
        });
        ui.horizontal(|ui| {
            Self::inline_vector_icon(ui, "Search", MUTED);
            ui.add_sized(
                [ui.available_width(), 25.],
                TextEdit::singleline(&mut self.navigator_search)
                    .hint_text(Self::t(self.language, "Search navigator")),
            );
        });
        ui.separator();
        // Object questions and parameter drafts share this pane with navigation.
        // Reserve editing space even when opening a saved task without a selection.
        let tree_height = if self.tab == Tab::Assistant {
            (ui.available_height() * 0.2).clamp(32., 100.)
        } else if self.compact_concept_inspector() {
            100.
        } else {
            ((ui.available_height() + layout_header_height) * 0.38).clamp(160., 240.)
        };
        let tree_scroll = ScrollArea::vertical()
            .id_salt("navigator_tree_scroll")
            .max_height(tree_height)
            .auto_shrink([false, true]);
        let tree_scroll = if self.tab == Tab::Assistant {
            tree_scroll.min_scrolled_height(0.)
        } else {
            tree_scroll
        };
        let navigator_scroll = tree_scroll.show(ui, |ui| match self.navigator_view {
            NavigatorView::ProjectMap => {
                ui.horizontal(|ui| {
                    Self::inline_vector_icon(ui, "Home", ACCENT);
                    ui.strong(&self.host.document.editor.project.name);
                });
                CollapsingHeader::new(Self::t(self.language, "Stories"))
                    .default_open(true)
                    .show(ui, |ui| {
                        for story in self.host.document.editor.project.stories.clone() {
                            let selected = self.host.document.editor.story == story.id;
                            let text = format!(
                                "{:02}  {}     {:+.2} m",
                                story.id, story.name, story.elevation
                            );
                            if ui
                                .add_sized(
                                    [ui.available_width(), 25.],
                                    Button::new(text).selected(selected),
                                )
                                .clicked()
                            {
                                self.host.document.editor.switch_story(story.id);
                                self.tracker_locked = false;
                                self.tracker_a = 0.;
                                self.tracker_b = 0.;
                                self.draft_id = None;
                            }
                        }
                    });
                CollapsingHeader::new(Self::t(self.language, "Worksheets"))
                    .default_open(true)
                    .show(ui, |ui| {
                        for sheet in self
                            .host
                            .document
                            .editor
                            .project
                            .drawings
                            .worksheets
                            .clone()
                        {
                            if ui
                                .selectable_label(
                                    self.host
                                        .document
                                        .editor
                                        .project
                                        .plan_options
                                        .active_worksheet
                                        == Some(sheet.id),
                                    sheet.name,
                                )
                                .clicked()
                            {
                                self.open_worksheet(sheet.id);
                            }
                        }
                        if ui
                            .button(self.language.translate("New worksheet"))
                            .clicked()
                            && let Err(e) = self.new_worksheet()
                        {
                            self.host.document.editor.status = e;
                        }
                        for page in self
                            .host
                            .document
                            .editor
                            .project
                            .drawings
                            .pages
                            .clone()
                            .into_iter()
                            .filter(|p| p.placement.is_none())
                        {
                            if ui
                                .selectable_label(
                                    self.host
                                        .document
                                        .editor
                                        .project
                                        .plan_options
                                        .active_worksheet
                                        == Some(page.id),
                                    &page.name,
                                )
                                .clicked()
                            {
                                self.open_worksheet(page.id);
                            }
                        }
                        if ui
                            .button(self.language.translate("Place External Drawing…"))
                            .clicked()
                        {
                            self.drawings_ui.open = true;
                        }
                    });
                let has_schedules = !self.host.document.editor.project.schedules.is_empty();
                if has_schedules {
                    CollapsingHeader::new(Self::t(self.language, "Schedules")).show(ui, |ui| {
                        let schedules: Vec<String> = self
                            .host
                            .document
                            .editor
                            .project
                            .schedules
                            .iter()
                            .map(|d| d.name.clone())
                            .collect();
                        for name in &schedules {
                            if Self::navigator_item(ui, "Schedule", name) {
                                self.schedule_ui.selected = Some(name.clone());
                                self.schedule_ui.open = true;
                            }
                        }
                    });
                }
                CollapsingHeader::new(Self::t(self.language, "More views"))
                    .default_open(false)
                    .show(ui, |ui| {
                        for node in [
                            "Sections",
                            "Elevations",
                            "Interior Elevations",
                            "Details",
                            "3D Documents",
                            "3D",
                            "Schedules",
                            "Project Indexes",
                            "Lists",
                            "Info",
                            "Help",
                        ] {
                            if node == "Schedules" && has_schedules {
                                continue;
                            }
                            CollapsingHeader::new(Self::t(self.language, node)).show(ui, |ui| {
                                if node == "Schedules" {
                                    ui.label(Self::t(self.language, "No schedules yet"));
                                    return;
                                }
                                let entries: &[&str] = match node {
                                    "Elevations" => &[
                                        "East Elevation (Auto-rebuild Model)",
                                        "North Elevation (Auto-rebuild Model)",
                                        "South Elevation (Auto-rebuild Model)",
                                        "West Elevation (Auto-rebuild Model)",
                                    ],
                                    "3D" => &["Generic Perspective", "Generic Axonometry"],
                                    "Project Indexes" => {
                                        &["Change List", "Drawing List", "Sheet Index"]
                                    }
                                    _ => &["No saved views"],
                                };
                                for entry in entries {
                                    if Self::navigator_item(
                                        ui,
                                        if node == "3D" {
                                            "Perspective"
                                        } else {
                                            "Elevation View"
                                        },
                                        &Self::t(self.language, entry),
                                    ) {
                                        self.host.document.editor.status =
                                            format!("Navigator item · {entry}");
                                    }
                                }
                            });
                        }
                    });
            }
            NavigatorView::ViewMap => {
                ui.strong(Self::t(self.language, "View Map"));
                let figures: Vec<_> = self
                    .host
                    .document
                    .editor
                    .project
                    .drawings
                    .diagrams
                    .iter()
                    .map(|v| (v.id, v.name.clone()))
                    .collect();
                for (id, name) in figures {
                    if ui
                        .selectable_label(self.view == View::Figure(id), format!("#{id} · {name}"))
                        .clicked()
                    {
                        self.open_figure(id);
                    }
                }
                self.publication_navigator(ui, crate::publication::ItemKind::View);
            }
            NavigatorView::LayoutBook => {
                self.publication_navigator(ui, crate::publication::ItemKind::Layout);
            }
            NavigatorView::Publisher => {
                self.publication_navigator(ui, crate::publication::ItemKind::Set);
            }
        });
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(Id::new("navigator_tree_rect"), navigator_scroll.inner_rect);
            data.insert_temp(
                Id::new("navigator_tree_offset"),
                navigator_scroll.state.offset.y,
            );
        });
        #[cfg(not(test))]
        let _ = navigator_scroll;
        ui.checkbox(
            &mut self.all_stories,
            Self::t(self.language, "Show all stories in 3D"),
        );
        ui.separator();
    }

    pub(super) fn inspector_contents(&mut self, ui: &mut Ui, layout_header_height: f32) {
        if self.tab == Tab::Assistant || self.ai_workspace.enabled {
            // Navigation stays beside the task, available on demand. Its disclosure
            // never changes selection, the parameter draft, or the discussion target.
            CollapsingHeader::new(Self::t(self.language, "NAVIGATOR"))
                .id_salt("assistant_navigation")
                .default_open(false)
                .show(ui, |ui| self.navigator_contents(ui, layout_header_height));
        } else {
            self.navigator_contents(ui, layout_header_height);
        }
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut self.tab,
                Tab::Properties,
                Self::t(self.language, "Properties"),
            );
            ui.selectable_value(
                &mut self.tab,
                Tab::Library,
                Self::t(self.language, "Library"),
            );
            ui.selectable_value(
                &mut self.tab,
                Tab::Assistant,
                Self::t(self.language, "AI Assistant"),
            );
        });
        ui.separator();
        let sticky_apply = self.tab == Tab::Properties && self.compact_concept_inspector();
        let sticky_parameters = self.tab == Tab::Assistant
            && self.research_ui.parameters.is_some()
            && self.research_ui.canvas_move.is_none();
        let body_height = (ui.available_height()
            - if sticky_apply {
                44.
            } else if sticky_parameters {
                56.
            } else {
                0.
            })
        .max(0.);
        let tab_key = match self.tab {
            Tab::Properties => "properties",
            Tab::Library => "library",
            Tab::Assistant => "assistant",
        };
        let context = (self.host.document.editor.document_session(), tab_key);
        let context_id = ui.id().with("inspector_scroll_context");
        let momentum_id = ui.id().with("inspector_old_scroll_momentum");
        let changed = ui.ctx().data_mut(|data| {
            let changed = data.get_temp::<(u64, &'static str)>(context_id) != Some(context);
            data.insert_temp(context_id, context);
            changed
        });
        let focus =
            self.tab == Tab::Assistant && std::mem::take(&mut self.research_ui.focus_question);
        let salt = ("inspector_scroll", context);
        if changed || focus {
            // Stop only this pane's old kinetic scroll. Preserve a tab's position,
            // except when the user explicitly opens an object question or parameters.
            let id = ui.make_persistent_id(salt);
            let mut state = egui::scroll_area::State::default();
            if !focus {
                state.offset = egui::scroll_area::State::load(ui.ctx(), id)
                    .unwrap_or_default()
                    .offset;
            }
            state.store(ui.ctx(), id);
            ui.ctx()
                .data_mut(|data| data.insert_temp(momentum_id, true));
        }
        let new_wheel = ui.input(|input| {
            input
                .events
                .iter()
                .any(|e| matches!(e, egui::Event::MouseWheel { .. }))
        });
        if new_wheel || !ui.input(|input| input.is_scrolling()) {
            ui.ctx()
                .data_mut(|data| data.insert_temp(momentum_id, false));
        }
        let mut scroll = ScrollArea::vertical().id_salt(salt).max_height(body_height);
        if sticky_parameters {
            // egui's default 64pt minimum may exceed the space left below a
            // tall navigator. The body must yield space to its fixed actions.
            scroll = scroll.min_scrolled_height(0.);
        }
        if ui
            .ctx()
            .data(|data| data.get_temp::<bool>(momentum_id).unwrap_or(false))
        {
            // A smoothed wheel tail from the previous view is not a new gesture.
            scroll = scroll.scroll_source(egui::scroll_area::ScrollSource {
                mouse_wheel: false,
                ..Default::default()
            });
        }
        if focus {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let body_scroll = scroll.show(ui, |ui| match self.tab {
            Tab::Properties => self.properties_in_layout(ui, sticky_apply),
            Tab::Library => self.library(ui),
            Tab::Assistant => self.assistant(ui),
        });
        #[cfg(test)]
        ui.ctx().data_mut(|d| {
            d.insert_temp(Id::new("inspector_scroll_rect"), body_scroll.inner_rect);
            d.insert_temp(
                Id::new("inspector_scroll_offset"),
                body_scroll.state.offset.y,
            );
        });
        #[cfg(not(test))]
        let _ = body_scroll;
        if sticky_apply {
            ui.separator();
            if self.property_apply_button(ui) {
                if let Some(element) = self.draft.clone() {
                    self.apply_property_element(element);
                }
            }
        }
        if sticky_parameters && self.research_ui.parameters.is_some() {
            ui.separator();
            let controls = ui.scope(|ui| self.parametric_draft_actions(ui));
            #[cfg(test)]
            ui.ctx().data_mut(|d| {
                d.insert_temp(Id::new("parametric_actions_rect"), controls.response.rect)
            });
            #[cfg(not(test))]
            let _ = controls;
        } else {
            #[cfg(test)]
            ui.ctx()
                .data_mut(|d| d.remove::<Rect>(Id::new("parametric_actions_rect")));
        }
    }
    pub(super) fn properties(&mut self, ui: &mut Ui) {
        self.properties_in_layout(ui, false);
    }
    fn property_apply_button(&self, ui: &mut Ui) -> bool {
        ui.add_sized(
            [ui.available_width(), 34.],
            Button::new(
                RichText::new(Self::t(self.language, "Apply changes")).color(Color32::WHITE),
            )
            .fill(ACCENT),
        )
        .clicked()
    }
    /// Commit guarded governance metadata fields via `set_element_governance`
    /// while keeping `draft_source` and `selection_settings` in sync so unapplied
    /// inspector or dialog edits are never discarded on the next frame.
    pub(super) fn apply_element_governance_fields(
        &mut self,
        element: &mut Element,
        update: openarchi_core::governance::ElementGovernanceUpdate,
    ) -> Result<(), String> {
        let policy = openarchi_core::governance::MutationPolicy::human_default();
        self.host
            .document
            .editor
            .set_element_governance(&policy, element.id, update)
            .map_err(|err| err.to_string())?;
        if let Some(committed) = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|item| item.id == element.id)
            .cloned()
        {
            element.semantic_key = committed.semantic_key.clone();
            element.manual_lock = committed.manual_lock;
            element.scope = committed.scope.clone();
            if let Some(source) = self.draft_source.as_mut()
                && source.id == element.id
            {
                source.semantic_key = committed.semantic_key.clone();
                source.manual_lock = committed.manual_lock;
                source.scope = committed.scope.clone();
            }
            // A Cmd+T governance commit normally happens while the right-hand
            // inspector already holds the same element draft. Refresh that
            // live draft too, otherwise the next inspector "Apply" would write
            // the stale governance fields back over this commit.
            if let Some(draft) = self.draft.as_mut()
                && draft.id == element.id
            {
                draft.semantic_key = committed.semantic_key;
                draft.manual_lock = committed.manual_lock;
                draft.scope = committed.scope;
            }
        }
        if self.selection_settings.is_some() {
            let selected = self.host.document.editor.ordered_selection_ids();
            if selected.contains(&element.id) {
                self.selection_settings = crate::element_settings::SelectionSettings::new(
                    &self.host.document.editor,
                    element.id,
                    &selected,
                )
                .ok();
            }
        }
        Ok(())
    }

    /// Commit a human Manual lock toggle and keep the inspector draft baseline
    /// in step with the committed element. Without re-basing `draft_source`,
    /// the next frame sees `draft_source != source` and silently overwrites the
    /// unsaved name/size edits the user has not applied yet.
    pub(super) fn apply_manual_lock(&mut self, element: &mut Element, locked: bool) {
        match self.apply_element_governance_fields(
            element,
            openarchi_core::governance::ElementGovernanceUpdate {
                manual_lock: Some(locked),
                ..Default::default()
            },
        ) {
            Ok(()) => {
                self.host.document.editor.status = if locked {
                    Self::t(self.language, "Element manually locked").to_owned()
                } else {
                    Self::t(self.language, "Element manual lock cleared").to_owned()
                };
            }
            // A rejected commit leaves both the model and the draft baseline
            // untouched; only the status line reports the failure.
            Err(err) => self.host.document.editor.status = err,
        }
    }

    pub(super) fn apply_property_element(&mut self, element: Element) {
        match self.host.document.editor.replace_element(element) {
            Ok(()) => {
                self.host.document.editor.status =
                    "Properties updated · Both views synchronized".into()
            }
            Err(error) => self.host.document.editor.status = error,
        }
    }
    fn properties_in_layout(&mut self, ui: &mut Ui, sticky_apply: bool) {
        self.mass_space_controls(ui);
        let source = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|e| Some(e.id) == self.host.document.editor.selected);
        if self.draft_id != self.host.document.editor.selected
            || self.host.document.editor.selected.is_none()
            || self.draft_source.as_ref() != source
        {
            self.draft_id = self.host.document.editor.selected;
            self.draft_source = source.cloned();
            self.draft = self.draft_source.clone();
        }
        if let Some(mut e) = self.draft.clone() {
            Self::label(ui, &Self::t(self.language, "ELEMENT SETTINGS"));
            ui.add_space(8.);
            ui.horizontal(|ui| {
                ui.heading(format!("{} {:03}", self.language.translate(e.kind()), e.id));
            });
            use crate::derivation_cache::NominalMeasure;
            let value = if source == Some(&e) {
                self.host
                    .document
                    .editor
                    .geometry_source(e.id)
                    .map(|h| h.source.nominal_measure())
            } else if matches!(e.shape, Shape::Drafting { .. }) {
                crate::drafting::derive(&self.host.document.editor.project, &e).map(|g| {
                    if g.geometry.area_m2 > 0. {
                        NominalMeasure::AreaM2(g.geometry.area_m2)
                    } else {
                        NominalMeasure::LengthM(g.geometry.length_m)
                    }
                })
            } else {
                // A parameter draft is not the committed entity. Keep its
                // existing shared analytic measure until it is accepted.
                Ok(if matches!(e.shape, Shape::Polyline { .. }) {
                    NominalMeasure::LengthM(e.area())
                } else {
                    NominalMeasure::AreaM2(e.area())
                })
            };
            let material = if let Shape::Zone { spec } = &e.shape {
                spec.purpose.as_str()
            } else if matches!(e.shape, Shape::Drafting { .. }) {
                self.language.translate("Drafting primitive")
            } else {
                self.language
                    .translate(self.host.document.editor.project.surfaces.name(e.material))
            };
            let measure = match value {
                Ok(NominalMeasure::LengthM(value)) => format!("{material} · {value:.2} m"),
                Ok(NominalMeasure::AreaM2(value)) => format!("{material} · {value:.2} m²"),
                Err(d) => self.language.geometry_diagnostic_message(&d),
            };
            ui.label(RichText::new(measure).color(MUTED));
            ui.add_space(10.);
            let stories = self.host.document.editor.project.stories.clone();
            if matches!(e.shape, Shape::ConceptMass { .. }) {
                ui.label(
                    self.language
                        .translate("Concept envelope; not space or statutory floor area"),
                );
            }
            let mass_metrics = self
                .host
                .document
                .editor
                .project
                .elements
                .iter()
                .find(|source| {
                    source.id == e.id && source.shape == e.shape && source.story == e.story
                })
                .and_then(|source| self.host.document.editor.geometry_source(source.id).ok())
                .and_then(|h| match h.source.as_ref() {
                    crate::derivation_cache::GeometrySource::ConceptMass(g) => {
                        Some((g.plan_area_m2, g.volume_m3))
                    }
                    _ => None,
                });
            Self::element_fields(
                ui,
                &mut e,
                &stories,
                "inspector",
                self.language,
                &self.host.document.editor.project.surfaces,
                mass_metrics,
                Some(&self.host.document.editor.project),
            );
            ui.add_space(6.);
            // Paint card background directly on the current Ui's painter so
            // widget/AccessKit tree order stays identical to prior releases.
            let card_bg_idx = ui.painter().add(egui::Shape::Noop);
            let card_top = ui.cursor().top();
            let card_left = ui.available_rect_before_wrap().left();
            let card_right = ui.available_rect_before_wrap().right();
            ui.add_space(6.);
            ui.horizontal(|ui| {
                ui.add_space(8.);
                Self::label(ui, &Self::t(self.language, "GOVERNANCE"));
                if e.manual_lock {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(8.);
                        ui.label(
                            RichText::new(Self::t(self.language, "Locked"))
                                .small()
                                .strong()
                                .color(theme::LOCK),
                        );
                    });
                }
            });
            if let Some(key) = e.semantic_key.as_deref() {
                ui.horizontal(|ui| {
                    ui.add_space(8.);
                    Self::label(ui, &Self::t(self.language, "Semantic key"));
                    ui.label(theme::mono_text(key, theme::SIZE_SMALL, theme::INK));
                });
            }
            if let Some(scope) = e.scope.as_deref() {
                ui.horizontal(|ui| {
                    ui.add_space(8.);
                    Self::label(ui, &Self::t(self.language, "Scope"));
                    ui.label(theme::mono_text(scope, theme::SIZE_SMALL, theme::MUTED));
                });
            }
            let mut locked = e.manual_lock;
            ui.horizontal(|ui| {
                ui.add_space(8.);
                if ui
                    .checkbox(&mut locked, Self::t(self.language, "Manual lock"))
                    .changed()
                {
                    self.apply_manual_lock(&mut e, locked);
                }
            });
            ui.add_space(6.);
            let card_rect = Rect::from_min_max(
                pos2(card_left, card_top),
                pos2(card_right, ui.cursor().top()),
            );
            ui.painter().set(
                card_bg_idx,
                egui::Shape::rect_stroke(
                    card_rect,
                    theme::RADIUS_MD,
                    Stroke::new(
                        1.0,
                        if e.manual_lock {
                            theme::LOCK
                        } else {
                            theme::BORDER_SUBTLE
                        },
                    ),
                    StrokeKind::Inside,
                ),
            );
            self.ifc_semantic_inspector_ui(ui, &e);
            if let Shape::Wall {
                thickness, height, ..
            } = e.shape
            {
                let settings: WallSettings = e.wall_settings.clone().unwrap_or_default();
                ui.add_space(14.);
                Self::label(ui, self.language.translate("WALL SETTINGS"));
                Grid::new(("inspector_wall_settings", e.id))
                    .num_columns(2)
                    .spacing([14., 6.])
                    .show(ui, |ui| {
                        Self::property_row(
                            ui,
                            self.language,
                            "Thickness",
                            &format!("{thickness:.3} m"),
                        );
                        Self::property_row(ui, self.language, "Height", &format!("{height:.3} m"));
                        Self::property_row(
                            ui,
                            self.language,
                            "Reference Line",
                            self.language
                                .translate(settings.geometry.reference_line.name()),
                        );
                        Self::property_row(
                            ui,
                            self.language,
                            "Reference Offset",
                            &format!("{:.3} m", settings.geometry.reference_offset),
                        );
                        Self::property_row(
                            ui,
                            self.language,
                            "Top / Bottom Offset",
                            &format!(
                                "{:.3} / {:.3} m",
                                settings.geometry.top_offset, settings.geometry.bottom_offset
                            ),
                        );
                        Self::property_row(ui, self.language, "Structure", &settings.profile.name);
                        Self::property_row(
                            ui,
                            self.language,
                            "Floor Plan Display",
                            self.language
                                .translate(settings.floor_plan.floor_plan_display.name()),
                        );
                        Self::property_row(
                            ui,
                            self.language,
                            "Uncut Lines",
                            self.language
                                .translate(settings.floor_plan.uncut_lines.name()),
                        );
                        Self::property_row(
                            ui,
                            self.language,
                            "Left Surface",
                            &self.surface_name(&settings.model.left_surface),
                        );
                        Self::property_row(
                            ui,
                            self.language,
                            "Right Surface",
                            &self.surface_name(&settings.model.right_surface),
                        );
                        Self::property_row(
                            ui,
                            self.language,
                            "End Surface",
                            &self.surface_name(&settings.model.end_surface),
                        );
                        Self::property_row(
                            ui,
                            self.language,
                            "Structural Function",
                            self.language
                                .translate(settings.structural.structural_function.name()),
                        );
                        Self::property_row(
                            ui,
                            self.language,
                            "Property ID",
                            &settings.classification.property_id,
                        );
                    });
                ui.add_space(8.);
                if ui
                    .add_sized(
                        [ui.available_width(), 32.],
                        Button::new(self.personal_command_label(
                            "edit.tool_settings",
                            "Edit Wall Settings",
                            &Self::t(self.language, "Edit Wall Settings  ⌘T"),
                        )),
                    )
                    .clicked()
                {
                    self.open_element_settings();
                }
            }
            ui.add_space(14.);
            if !sticky_apply && self.property_apply_button(ui) {
                self.apply_property_element(e.clone());
            }
            ui.horizontal(|ui| {
                if ui.button(Self::t(self.language, "Duplicate")).clicked() {
                    self.host.document.editor.duplicate();
                }
                if ui.button(Self::t(self.language, "Delete")).clicked() {
                    self.host.document.editor.delete();
                }
            });
            self.draft = Some(e);
        } else {
            let empty_project = self.host.document.editor.project.elements.is_empty();
            if empty_project {
                Frame::new()
                    .fill(theme::PANEL_ALT)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .corner_radius(theme::RADIUS_MD)
                    .inner_margin(10)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        Self::label(ui, self.language.translate("GETTING STARTED"));
                        ui.add_space(4.);
                        ui.label(
                            RichText::new(self.language.translate(
                                "1. Create walls, slabs, or import CAD/reference drawings",
                            ))
                            .small(),
                        );
                        ui.label(
                            RichText::new(
                                self.language
                                    .translate("2. Lock key skeleton elements with Manual lock"),
                            )
                            .small()
                            .color(theme::MUTED),
                        );
                        ui.label(
                            RichText::new(
                                self.language
                                    .translate("3. Connect AI / MCP or switch to AI collaboration"),
                            )
                            .small()
                            .color(theme::MUTED),
                        );
                        ui.add_space(6.);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .small_button(self.language.translate("Drawing Manager"))
                                .clicked()
                            {
                                self.dispatch_workbench(
                                    crate::workbench::WorkbenchCommand::Drawings,
                                );
                            }
                            if ui
                                .small_button(self.language.translate("MCP Settings…"))
                                .clicked()
                            {
                                self.mcp_settings.open = true;
                            }
                            if ui
                                .small_button(self.language.translate("AI collaboration"))
                                .clicked()
                            {
                                self.set_ai_workspace(true);
                            }
                        });
                    });
                ui.add_space(10.);
            } else {
                ui.add_space(6.);
                ui.heading(self.language.translate("Build with precision."));
                ui.label(
                    RichText::new(self.language.translate(
                        "Select an element in either view to inspect and edit its properties.",
                    ))
                    .small()
                    .color(MUTED),
                );
                ui.add_space(10.);
            }
            let brief = self.cached_design_brief();
            Self::label(ui, self.language.translate("DESIGN BRIEF LEDGER"));
            ui.add_space(6.);
            let coverage_text = brief
                .metrics
                .building_coverage
                .map(theme::fmt_percent)
                .unwrap_or_else(|| "—".to_owned());
            let far_text = brief
                .metrics
                .floor_area_ratio
                .map(theme::fmt_ratio)
                .unwrap_or_else(|| "—".to_owned());
            let audit_color = if brief.audit.error_count > 0 {
                theme::ERROR
            } else if brief.audit.warning_count > 0 {
                theme::WARNING
            } else {
                theme::SUCCESS
            };
            ui.columns(2, |cols| {
                Self::ledger_tile(
                    &mut cols[0],
                    self.language.translate("Gross Floor Area"),
                    &theme::fmt_area_m2(brief.metrics.gross_floor_area_m2),
                    theme::INK,
                );
                Self::ledger_tile(
                    &mut cols[1],
                    self.language.translate("Building Coverage"),
                    &coverage_text,
                    theme::INK,
                );
            });
            ui.add_space(6.);
            ui.columns(2, |cols| {
                Self::ledger_tile(
                    &mut cols[0],
                    self.language.translate("FAR"),
                    &far_text,
                    theme::INK,
                );
                Frame::new()
                    .fill(theme::PANEL_ALT)
                    .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                    .corner_radius(theme::RADIUS_MD)
                    .inner_margin(8)
                    .show(&mut cols[1], |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            RichText::new(self.language.translate("Audit & Locks"))
                                .size(theme::SIZE_MICRO)
                                .color(theme::MUTED),
                        );
                        ui.horizontal(|ui| {
                            let (dot_rect, _) =
                                ui.allocate_exact_size(vec2(8., 8.), Sense::hover());
                            ui.painter()
                                .circle_filled(dot_rect.center(), 4., audit_color);
                            ui.label(theme::mono_text(
                                format!(
                                    "{}E/{}W",
                                    brief.audit.error_count, brief.audit.warning_count
                                ),
                                theme::SIZE_SMALL,
                                audit_color,
                            ));
                            ui.label(theme::mono_text(
                                format!("L:{}", brief.governance.manual_lock_count),
                                theme::SIZE_SMALL,
                                theme::LOCK,
                            ));
                        });
                    });
            });
        }
        ui.add_space(20.);
        ui.separator();
        CollapsingHeader::new(self.language.translate("Elements on current story")).show(
            ui,
            |ui| {
                for e in self
                    .host
                    .document
                    .editor
                    .project
                    .elements
                    .clone()
                    .iter()
                    .filter(|e| e.story == self.host.document.editor.story)
                {
                    if ui
                        .selectable_label(
                            self.host.document.editor.selected == Some(e.id),
                            format!(
                                "{}  ·  {}",
                                e.name,
                                self.host.document.editor.project.surfaces.name(e.material)
                            ),
                        )
                        .clicked()
                    {
                        self.host.document.editor.selected = Some(e.id);
                    }
                }
            },
        );
    }
    pub(super) fn number(ui: &mut Ui, language: UiLanguage, label: &str, n: &mut f64) {
        Self::number_input(ui, language, label, n);
        ui.end_row();
    }
    pub(super) fn number_input(
        ui: &mut Ui,
        language: UiLanguage,
        label: &str,
        n: &mut f64,
    ) -> Response {
        let label = ui.label(language.translate(label));
        // DragValue parses its edit text again on blur, even without typing.
        // Keep the compact idle label, but seed keyboard editing with an exact
        // round-trip value so merely inspecting a coordinate cannot round it.
        let id = ui.next_auto_id();
        let ctx = ui.ctx().clone();
        ui.add(
            DragValue::new(n)
                .speed(0.01)
                .fixed_decimals(3)
                .custom_formatter(move |value, _| {
                    // Tab can grant focus inside DragValue's own layout pass.
                    if ctx.memory(|m| m.has_focus(id)) {
                        value.to_string()
                    } else {
                        format!("{value:.3}")
                    }
                })
                .suffix(" m"),
        )
        .labelled_by(label.id)
    }
    fn bounds_fields(
        ui: &mut Ui,
        language: UiLanguage,
        min: &mut Point,
        max: &mut Point,
        editable: bool,
    ) {
        for (label, value) in [
            ("Min X", &mut min.x),
            ("Min Y", &mut min.y),
            ("Max X", &mut max.x),
            ("Max Y", &mut max.y),
        ] {
            let label = ui.add_enabled(editable, egui::Label::new(language.translate(label)));
            ui.add_enabled(
                editable,
                DragValue::new(value)
                    .speed(0.01)
                    .fixed_decimals(3)
                    .suffix(" m"),
            )
            .labelled_by(label.id);
            ui.end_row();
        }
    }

    pub(super) fn property_row(ui: &mut Ui, language: UiLanguage, label: &str, value: &str) {
        ui.label(RichText::new(language.translate(label)).color(MUTED));
        ui.label(RichText::new(value).color(INK));
        ui.end_row();
    }
    pub(super) fn element_fields(
        ui: &mut Ui,
        element: &mut Element,
        stories: &[Story],
        namespace: &str,
        language: UiLanguage,
        library: &crate::surfaces::SurfaceLibrary,
        mass_metrics: Option<(f64, f64)>,
        project: Option<&crate::model::Project>,
    ) {
        let original_joinery = element.opening_joinery;
        let morph_placeholder = project.is_some_and(|p| {
            crate::ifc_brep_display::is_placeholder_element(&p.ifc_brep_display, element)
        });
        ui.label(language.translate("Element name"));
        ui.text_edit_singleline(&mut element.name);
        ui.add_space(8.);
        Grid::new(("element_settings_fields", namespace, element.id))
            .num_columns(2)
            .spacing([16., 10.])
            .show(ui, |ui| {
                ui.label(language.translate("Home Story"));
                ComboBox::from_id_salt(("element_story", namespace, element.id))
                    .selected_text(
                        stories
                            .iter()
                            .find(|story| story.id == element.story)
                            .map_or_else(
                                || format!("Level {:02}", element.story),
                                |story| story.name.clone(),
                            ),
                    )
                    .width(180.)
                    .show_ui(ui, |ui| {
                        for story in stories {
                            ui.selectable_value(&mut element.story, story.id, &story.name);
                        }
                    });
                ui.end_row();
                if !matches!(element.shape, Shape::Zone { .. } | Shape::Drafting { .. }) {
                    ui.label(language.translate("Surface"));
                    super::surfaces_ui::surface_combo(
                        ui,
                        language,
                        library,
                        &mut element.material,
                        ("element_material", namespace, element.id),
                    );
                    ui.end_row();
                }
                if matches!(element.shape, Shape::Slab { .. }) {
                    let mut elevation = element
                        .slab_contour
                        .as_ref()
                        .map_or(0., |contour| contour.elevation);
                    let label = ui.label(language.translate("Top offset to story"));
                    if ui
                        .add(
                            DragValue::new(&mut elevation)
                                .speed(0.01)
                                .fixed_decimals(3)
                                .suffix(" m"),
                        )
                        .labelled_by(label.id)
                        .on_hover_text(language.translate(
                            "Slab top relative to the home story; thickness extends downward",
                        ))
                        .changed()
                    {
                        let mut contour = crate::slab_geometry::contour(element);
                        contour.elevation = elevation;
                        element.slab_contour = Some(contour);
                    }
                    ui.end_row();
                }
                match &mut element.shape {
                    Shape::GsmObject { spec } => {
                        Self::gsm_instance_fields(ui, language, spec, None, library);
                    }
                    Shape::Drafting { spec } => {
                        Self::drafting_fields(ui, language, spec, namespace, element.id, project);
                    }
                    Shape::ConceptMass { spec } => {
                        let old_height = spec.envelope_height();
                        let old_bottom = spec.envelope_bottom();
                        let mut height = old_height;
                        let mut bottom = old_bottom;
                        Self::number(ui, language, "Height", &mut height);
                        Self::number(ui, language, "Bottom offset", &mut bottom);
                        if spec.polyhedron.is_some() {
                            if height != old_height || bottom != old_bottom {
                                let mut next = spec.clone();
                                match next.set_envelope(height, bottom) {
                                    Ok(()) => *spec = next,
                                    Err(e) => {
                                        ui.colored_label(
                                            Color32::LIGHT_RED,
                                            language.translate(&e),
                                        );
                                        ui.end_row();
                                    }
                                }
                            }
                        } else {
                            spec.height += height - old_height;
                            spec.bottom_offset += bottom - old_bottom;
                        }
                        let (area, volume) = if height == old_height && bottom == old_bottom {
                            mass_metrics.unwrap_or_else(|| spec.derived_measurements())
                        } else {
                            spec.derived_measurements()
                        };
                        let exclude_label = ui.label(language.translate("Exclude from GFA"));
                        ui.checkbox(&mut spec.exclude_from_gfa, "")
                            .labelled_by(exclude_label.id);
                        ui.end_row();
                        ui.label(language.translate("Mass footprint"));
                        ui.label(format!("{:.2} m²", area));
                        ui.end_row();
                        ui.label(language.translate("Concept volume"));
                        ui.label(format!("{:.2} m³", volume));
                        ui.end_row();

                        ui.collapsing(language.translate("Mass footprint"), |ui| {
                            if spec.polyhedron.is_some() {
                                ui.add(
                                    Label::new(
                                        language.translate(
                                            "Use the canvas to edit cut faces and edges",
                                        ),
                                    )
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                );
                                return;
                            }
                            Grid::new(("mass_vertices", namespace, element.id))
                                .num_columns(2)
                                .show(ui, |ui| {
                                    for (ring, points) in std::iter::once(&mut spec.outline)
                                        .chain(spec.holes.iter_mut())
                                        .enumerate()
                                    {
                                        for (i, p) in points.iter_mut().enumerate() {
                                            Self::number(
                                                ui,
                                                language,
                                                &format!("X {ring}.{}", i + 1),
                                                &mut p.x,
                                            );
                                            Self::number(
                                                ui,
                                                language,
                                                &format!("Y {ring}.{}", i + 1),
                                                &mut p.y,
                                            );
                                        }
                                    }
                                });
                        });
                        ui.end_row();
                    }

                    Shape::Zone { spec } => {
                        ui.label(language.translate("3D surface"));
                        super::surfaces_ui::zone_surface_combo(
                            ui,
                            language,
                            library,
                            &mut spec.surface,
                            ("zone_surface", namespace, element.id),
                        );
                        ui.end_row();
                        ui.label(language.translate("Space purpose"));
                        ui.text_edit_singleline(&mut spec.purpose);
                        ui.end_row();
                        Self::number(ui, language, "Clear height", &mut spec.height);
                        ui.label(language.translate("Space area"));
                        ui.label(format!("{:.2} m²", spec.area()));
                        ui.end_row();
                        ui.label(language.translate("Space volume"));
                        ui.label(format!("{:.2} m³", spec.area() * spec.height));
                        ui.end_row();
                        ui.collapsing(language.translate("Advanced space geometry"), |ui| {
                            Grid::new(("zone_advanced", namespace, element.id))
                                .num_columns(2)
                                .show(ui, |ui| {
                                    Self::number(
                                        ui,
                                        language,
                                        "Bottom offset",
                                        &mut spec.bottom_offset,
                                    );
                                    let mut auto = spec.label_position.is_none();
                                    ui.label(language.translate("Automatic label"));
                                    if ui.checkbox(&mut auto, "").changed() {
                                        spec.label_position =
                                            if auto { None } else { Some(spec.label_point()) };
                                    }
                                    ui.end_row();
                                    if let Some(p) = &mut spec.label_position {
                                        Self::number(ui, language, "Label X", &mut p.x);
                                        Self::number(ui, language, "Label Y", &mut p.y);
                                    }
                                    for (i, p) in spec.outline.iter_mut().enumerate() {
                                        Self::number(
                                            ui,
                                            language,
                                            &format!("X {}", i + 1),
                                            &mut p.x,
                                        );
                                        Self::number(
                                            ui,
                                            language,
                                            &format!("Y {}", i + 1),
                                            &mut p.y,
                                        );
                                    }
                                });
                        });
                        ui.end_row();
                    }
                    Shape::Roof { spec } => {
                        Self::number(ui, language, "Pivot start X", &mut spec.pivot_start.x);
                        Self::number(ui, language, "Pivot start Y", &mut spec.pivot_start.y);
                        Self::number(ui, language, "Pivot end X", &mut spec.pivot_end.x);
                        Self::number(ui, language, "Pivot end Y", &mut spec.pivot_end.y);
                        // Keep each label/value pair in the parent Grid. A child
                        // UI here becomes one oversized cell and expands the panel.
                        Self::bounds_fields(
                            ui,
                            language,
                            &mut spec.min,
                            &mut spec.max,
                            spec.contour.is_none(),
                        );
                        let label = ui.label(language.translate("Slope side: left"));
                        ui.checkbox(&mut spec.rise_left, "").labelled_by(label.id);
                        ui.end_row();
                        ui.label(language.translate("Roof pitch"));
                        ui.add(
                            DragValue::new(&mut spec.pitch)
                                .speed(0.1)
                                .fixed_decimals(1)
                                .suffix("°"),
                        );
                        ui.end_row();
                        Self::number(ui, language, "Vertical thickness", &mut spec.thickness);
                        Self::number(ui, language, "Pivot offset", &mut spec.pivot_offset);
                    }
                    Shape::Beam {
                        start,
                        end,
                        width,
                        height,
                        top_offset,
                        slant_angle,
                        ..
                    } => {
                        Self::number(ui, language, "Start X", &mut start.x);
                        Self::number(ui, language, "Start Y", &mut start.y);
                        Self::number(ui, language, "End X", &mut end.x);
                        Self::number(ui, language, "End Y", &mut end.y);
                        Self::number(ui, language, "Width", width);
                        Self::number(ui, language, "Height", height);
                        Self::number(ui, language, "Beam top offset", top_offset);
                        let label = ui.label(language.translate("Slant angle"));
                        ui.add(
                            DragValue::new(slant_angle)
                                .range(-89. ..=89.)
                                .speed(0.5)
                                .fixed_decimals(1)
                                .suffix("°"),
                        )
                        .labelled_by(label.id)
                        .on_hover_text(
                            language.translate(
                                "Angle from the start point; positive rises toward the end",
                            ),
                        );
                        ui.end_row();
                    }
                    Shape::Column {
                        center,
                        section,
                        height,
                        bottom_offset,
                        axis_rotation,
                        inclination,
                        ..
                    } => {
                        Self::number(ui, language, "Center X", &mut center.x);
                        Self::number(ui, language, "Center Y", &mut center.y);
                        match section {
                            crate::column::ColumnSection::Rectangular { width, depth } => {
                                Self::number(ui, language, "Width", width);
                                Self::number(ui, language, "Depth", depth);
                            }
                            crate::column::ColumnSection::Circular { diameter } => {
                                Self::number(ui, language, "Diameter", diameter)
                            }
                        }
                        Self::number(ui, language, "Height", height);
                        Self::number(ui, language, "Bottom offset to story", bottom_offset);
                        let mut slanted = inclination.is_some();
                        let label = ui.label(language.translate("Slanted column"));
                        if ui
                            .checkbox(&mut slanted, "")
                            .labelled_by(label.id)
                            .changed()
                        {
                            *inclination =
                                slanted.then_some(crate::column_inclination::ColumnInclination {
                                    slant_degrees: 90.,
                                    direction_degrees: 0.,
                                });
                        }
                        ui.end_row();
                        if let Some(value) = inclination {
                            for (label, angle) in [
                                ("Column inclination", &mut value.slant_degrees),
                                ("Column direction", &mut value.direction_degrees),
                            ] {
                                let label = ui.label(language.translate(label));
                                ui.add(
                                    DragValue::new(angle)
                                        .speed(1.)
                                        .fixed_decimals(1)
                                        .suffix("°"),
                                )
                                .labelled_by(label.id);
                                ui.end_row();
                            }
                        }
                        if !section.is_circular() {
                            let label = ui.label(language.translate("Axis rotation"));
                            ui.add(
                                DragValue::new(axis_rotation)
                                    .speed(1.)
                                    .fixed_decimals(1)
                                    .suffix("°"),
                            )
                            .labelled_by(label.id);
                            ui.end_row();
                        }
                    }
                    Shape::Wall {
                        start,
                        end,
                        thickness,
                        height,
                    } => {
                        Self::number(ui, language, "Start X", &mut start.x);
                        Self::number(ui, language, "Start Y", &mut start.y);
                        Self::number(ui, language, "End X", &mut end.x);
                        Self::number(ui, language, "End Y", &mut end.y);
                        Self::number(ui, language, "Thickness", thickness);
                        Self::number(ui, language, "Height", height);
                    }
                    Shape::Slab {
                        min,
                        max,
                        thickness,
                        exclude_from_gfa,
                        corner_radius,
                        top_chamfer,
                    } => {
                        Self::bounds_fields(ui, language, min, max, element.slab_contour.is_none());
                        Self::number(ui, language, "Thickness", thickness);
                        Self::number(ui, language, "Corner radius", corner_radius);
                        Self::number(ui, language, "Top chamfer", top_chamfer);
                        let label = ui.label(language.translate("Exclude from GFA"));
                        ui.checkbox(exclude_from_gfa, "").labelled_by(label.id);
                        ui.end_row();
                    }
                    Shape::VoidOpening { spec } => {
                        Self::void_opening_fields(ui, language, spec, namespace, element.id)
                    }
                    Shape::WallEnd { spec } => {
                        Self::wall_end_fields(ui, language, spec, namespace, element.id)
                    }
                    Shape::CornerWindow { spec } => Self::corner_window_fields(ui, language, spec),
                    Shape::Skylight { spec } => Self::skylight_fields(ui, language, spec),
                    Shape::Mesh { spec } => Self::mesh_fields(ui, language, spec),
                    Shape::Shell { spec } => {
                        Self::shell_fields(ui, language, spec, namespace, element.id)
                    }
                    Shape::CurtainWall { spec } => Self::curtain_wall_fields(ui, language, spec),
                    Shape::Lamp { spec } => {
                        Self::lamp_fields(ui, language, spec, namespace, element.id)
                    }
                    Shape::Morph { spec } => Self::morph_fields(
                        ui,
                        language,
                        spec,
                        namespace,
                        element.id,
                        morph_placeholder,
                    ),
                    Shape::Railing { spec } => Self::railing_fields(ui, language, spec),
                    Shape::Stair { spec } => {
                        Self::number(ui, language, "Start X", &mut spec.start.x);
                        Self::number(ui, language, "Start Y", &mut spec.start.y);
                        Self::number(ui, language, "End X", &mut spec.end.x);
                        Self::number(ui, language, "End Y", &mut spec.end.y);
                        Self::number(ui, language, "Width", &mut spec.width);
                        Self::number(ui, language, "Total rise", &mut spec.total_rise);
                        ui.label(language.translate("Risers"));
                        ui.add(DragValue::new(&mut spec.risers).range(2..=100));
                        ui.end_row();
                        Self::number(ui, language, "Slab thickness", &mut spec.slab_thickness);
                        Self::number(ui, language, "Handrail height", &mut spec.handrail_height);
                    }
                    Shape::Ramp { spec } => {
                        Self::number(ui, language, "Start X", &mut spec.start.x);
                        Self::number(ui, language, "Start Y", &mut spec.start.y);
                        Self::number(ui, language, "End X", &mut spec.end.x);
                        Self::number(ui, language, "End Y", &mut spec.end.y);
                        Self::number(ui, language, "Width", &mut spec.width);
                        Self::number(ui, language, "Total rise", &mut spec.total_rise);
                        Self::number(ui, language, "Bottom offset", &mut spec.bottom_offset);
                        Self::number(ui, language, "Slab thickness", &mut spec.slab_thickness);
                    }
                    Shape::Polyline { points, .. } => {
                        ui.label(language.translate("Nodes"));
                        ui.label(points.len().to_string());
                        ui.end_row();
                        for (index, point) in points.iter_mut().enumerate() {
                            Self::number(
                                ui,
                                language,
                                &format!("{} {} X", language.translate("Node"), index + 1),
                                &mut point.x,
                            );
                            Self::number(
                                ui,
                                language,
                                &format!("{} {} Y", language.translate("Node"), index + 1),
                                &mut point.y,
                            );
                        }
                    }
                    Shape::Opening {
                        kind,
                        host_wall,
                        width,
                        height,
                        sill,
                        offset,
                        ..
                    } => {
                        let joinery = element.opening_joinery.get_or_insert_with(Default::default);
                        if *kind == OpeningKind::Door {
                            Self::opening_joinery_controls(ui, language, joinery);
                            ui.end_row();
                        }
                        Self::number(ui, language, "Frame width", &mut joinery.frame_width);
                        Self::number(ui, language, "Frame depth", &mut joinery.frame_depth);
                        if *kind == OpeningKind::Door {
                            Self::number(
                                ui,
                                language,
                                "Leaf thickness",
                                &mut joinery.leaf_thickness,
                            );
                        }
                        ui.label(language.translate("Host Wall"));
                        ui.label(format!("{host_wall:03}"));
                        ui.end_row();
                        Self::number(ui, language, "Width", width);
                        Self::number(ui, language, "Height", height);
                        Self::number(ui, language, "Sill Height", sill);
                        Self::number(ui, language, "Offset", offset);
                    }
                }
            });
        if original_joinery.is_none() && element.opening_joinery == Some(Default::default()) {
            element.opening_joinery = None;
        }
    }
    pub(super) fn library(&mut self, ui: &mut Ui) {
        self.gsm_library_contents(ui);
        Self::label(ui, "PARAMETRIC PRESETS");
        ui.add_space(8.);
        ui.add(
            TextEdit::singleline(&mut self.library_search)
                .hint_text(self.language.translate("Search wall or slab…"))
                .desired_width(f32::INFINITY),
        );
        ui.add_space(10.);
        for (name, desc, tool, material, t, h) in [
            (
                "Exterior / plaster",
                "220 mm · 3.00 m high",
                Tool::Wall,
                Material::Plaster,
                0.22,
                3.,
            ),
            (
                "Partition / plaster",
                "120 mm · 2.80 m high",
                Tool::Wall,
                Material::Plaster,
                0.12,
                2.8,
            ),
            (
                "Structure / concrete",
                "300 mm · 3.20 m high",
                Tool::Wall,
                Material::Concrete,
                0.3,
                3.2,
            ),
            (
                "Floor / concrete",
                "280 mm structural slab",
                Tool::Slab,
                Material::Concrete,
                0.28,
                3.,
            ),
            (
                "Terrace / timber",
                "160 mm deck slab",
                Tool::Slab,
                Material::Timber,
                0.16,
                3.,
            ),
        ] {
            if !format!(
                "{name} {desc} {tool:?} {} {}",
                self.language.translate(name),
                self.language.translate(desc)
            )
            .to_lowercase()
            .contains(&self.library_search.to_lowercase())
            {
                continue;
            }
            Frame::new()
                .fill(PANEL_ALT)
                .corner_radius(6)
                .inner_margin(12)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 48.), Sense::hover());
                    let [red, green, blue] =
                        self.host.document.editor.project.surfaces.rgb(material);
                    let col = Color32::from_rgb(red, green, blue);
                    let r = Rect::from_center_size(
                        r.center(),
                        if tool == Tool::Wall {
                            vec2(96., 32.)
                        } else {
                            vec2(140., 15.)
                        },
                    );
                    ui.painter().rect_filled(r, 1., col);
                    ui.painter()
                        .rect_stroke(r, 1., Stroke::new(1., INK), StrokeKind::Inside);
                    ui.strong(self.language.translate(name));
                    ui.label(
                        RichText::new(self.language.translate(desc))
                            .small()
                            .color(MUTED),
                    );
                    if ui.button(self.language.translate("Use preset")).clicked() {
                        self.host.document.editor.set_tool(tool);
                        self.preview_tool = None;
                        self.host.document.editor.material = material;
                        self.host.document.editor.thickness = t;
                        self.host.document.editor.height = h;
                        self.host.document.editor.status =
                            format!("{name} preset active · Click in plan to place");
                    }
                });
            ui.add_space(8.);
        }
        ui.label(
            RichText::new(
                self.language
                    .translate("Built-in wall / slab presets. GSM objects are available above."),
            )
            .small()
            .color(MUTED),
        );
    }
    pub(super) fn assistant(&mut self, ui: &mut Ui) {
        if self
            .research_ui
            .review
            .as_ref()
            .is_some_and(|r| r.session != self.host.document.editor.document_session())
        {
            self.research_ui.review = None;
        }
        let object_interaction = self.research_ui.draft.is_some()
            || self.research_ui.parameters.is_some()
            || self.research_ui.canvas_move.is_some()
            || self.object_review_active()
            || !self.research_ui.error.is_empty();
        if object_interaction {
            self.object_research_contents(ui);
            self.drawing_input_selector(ui);
        } else {
            self.drawing_input_selector(ui);
            self.object_research_contents(ui);
        }
        ui.collapsing(
            self.language.translate("Global local-demo commands"),
            |ui| self.legacy_assistant(ui),
        );
    }
    fn legacy_assistant(&mut self, ui: &mut Ui) {
        Self::label(
            ui,
            self.language.translate("DESIGN ASSISTANT  /  LOCAL DEMO"),
        );
        ui.add_space(8.);
        let mut prompt = None;
        ui.horizontal_wrapped(|ui| {
            for label in ["Summary", "Quantities", "Check model"] {
                if ui.small_button(self.language.translate(label)).clicked() {
                    prompt = Some(label.to_string());
                }
            }
        });
        ui.add_space(8.);
        for (user, text) in &self.messages {
            Frame::new()
                .fill(if *user {
                    Color32::from_rgb(45, 83, 99)
                } else {
                    PANEL_ALT
                })
                .corner_radius(6)
                .inner_margin(12)
                .show(ui, |ui| {
                    Self::label(
                        ui,
                        if *user {
                            "YOU"
                        } else {
                            self.language.translate("OPENARCHI · LOCAL RULES")
                        },
                    );
                    ui.label(text);
                });
            ui.add_space(8.);
        }
        ui.add(
            TextEdit::multiline(&mut self.assistant_input)
                .desired_rows(3)
                .desired_width(f32::INFINITY)
                .hint_text(self.language.translate("Ask about this model…")),
        );
        if ui.button(self.language.translate("Send")).clicked()
            && !self.assistant_input.trim().is_empty()
        {
            prompt = Some(std::mem::take(&mut self.assistant_input));
        }
        if let Some(q) = prompt {
            let lower = q.to_lowercase();
            let p = &self.host.document.editor.project;
            let answer = if lower.contains("check") || lower.contains("检查") {
                match p.validate() {
                    Ok(()) => format!(
                        "Geometry validation passed for {} elements.\n\nChecks: finite coordinates, positive dimensions, unique IDs and story references.\n\nThis is not a building-code or clash check.",
                        p.elements.len()
                    ),
                    Err(e) => e,
                }
            } else if lower.contains("quant") || lower.contains("数量") {
                let area: f64 = p
                    .elements
                    .iter()
                    .filter(|e| matches!(e.shape, crate::model::Shape::Slab { .. }))
                    .map(Element::area)
                    .sum();
                let length: f64 = p
                    .elements
                    .iter()
                    .map(|e| match e.shape {
                        crate::model::Shape::Wall { start, end, .. } => start.distance(end),
                        _ => 0.,
                    })
                    .sum();
                format!(
                    "Wall centerline length: {length:.2} m\nSlab footprint total: {area:.2} m²\n\nGross quantities; intersections and openings are not deducted."
                )
            } else if lower.contains("summary") || lower.contains("总结") {
                format!(
                    "{}\n{} stories · {} model elements\n\nSelected story: Level {:02}\nBoth views share one in-memory model. Save JSON to preserve this design.",
                    p.name,
                    p.stories.len(),
                    p.elements.len(),
                    self.host.document.editor.story
                )
            } else {
                "Available local commands: Summary, Quantities, Check model.\n\nFree-form AI design and model generation require a future provider connection.".into()
            };
            self.messages.push((true, q));
            self.messages.push((false, answer));
        }
    }

    pub(super) fn cached_design_brief(&mut self) -> openarchi_core::design_brief::DesignBrief {
        let editor = &self.host.document.editor;
        let active_branch = self.host.active_branch_name();
        let branch_count = self.host.list_branches().len();
        let key = (
            editor.document_session(),
            editor.revision,
            active_branch.clone(),
            branch_count,
        );
        if let Some((cached_key, cached)) = &self.design_brief_cache
            && *cached_key == key
        {
            return cached.clone();
        }
        let options = openarchi_core::design_brief::DesignBriefOptions {
            audit_profile: None,
            active_branch,
            branch_count,
            max_bytes: openarchi_core::design_brief::DEFAULT_MAX_BYTES,
        };
        let brief = openarchi_core::design_brief::build_design_brief(
            &editor.project,
            editor.revision,
            &options,
        );
        #[cfg(test)]
        {
            self.design_brief_compute_count += 1;
        }
        self.design_brief_cache = Some((key, brief.clone()));
        brief
    }

    fn ledger_tile(ui: &mut Ui, label: &str, value: &str, color: Color32) {
        Frame::new()
            .fill(theme::PANEL_ALT)
            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
            .corner_radius(theme::RADIUS_MD)
            .inner_margin(8)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    RichText::new(label)
                        .size(theme::SIZE_MICRO)
                        .color(theme::MUTED),
                );
                ui.label(theme::mono_text(value, theme::SIZE_BODY, color).strong());
            });
    }

    /// Readable pitch-to-rise mapping for the roof schematic. A flat `0.0°`
    /// roof must draw as a horizontal slab instead of a misleading minimum
    /// slope; positive pitches use a clamped proportional rise.
    pub(super) fn roof_schematic_rise(pitch: f64) -> f32 {
        if pitch.abs() < 0.05 {
            0.
        } else {
            (pitch.clamp(5., 55.) / 55. * 30.) as f32
        }
    }

    pub(super) fn paint_element_schematic(ui: &mut Ui, element: &Element, language: UiLanguage) {
        let (rect, _) = ui.allocate_exact_size(vec2(168., 116.), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, theme::RADIUS_MD, theme::CHROME);
        painter.rect_stroke(
            rect,
            theme::RADIUS_MD,
            Stroke::new(1., theme::BORDER),
            StrokeKind::Inside,
        );
        let stroke = Stroke::new(1.5, theme::INK);
        let accent = Stroke::new(1.6, theme::ACCENT_BRIGHT);
        let datum = Stroke::new(1.0, theme::MUTED);
        let baseline_y = rect.bottom() - 30.;
        painter.line_segment(
            [
                pos2(rect.left() + 18., baseline_y),
                pos2(rect.right() - 18., baseline_y),
            ],
            datum,
        );
        match &element.shape {
            Shape::Roof { spec } => {
                let (x0, x1) = (rect.left() + 30., rect.right() - 30.);
                let rise = Self::roof_schematic_rise(spec.pitch);
                let eaves_y = baseline_y - 16.;
                let (left_y, right_y, pivot_x) = if spec.rise_left {
                    (eaves_y - rise, eaves_y, x1 - 10.)
                } else {
                    (eaves_y, eaves_y - rise, x0 + 10.)
                };
                let thick = (spec.thickness.clamp(0.1, 0.8) * 18.) as f32;
                let pts = vec![
                    pos2(x0, left_y),
                    pos2(x1, right_y),
                    pos2(x1, right_y + thick),
                    pos2(x0, left_y + thick),
                ];
                painter.add(egui::Shape::closed_line(pts, stroke));
                painter.circle_filled(pos2(pivot_x, eaves_y), 3.2, theme::ACCENT_BRIGHT);
                if rise > 0.5 {
                    let arrow_mid = pos2((x0 + x1) * 0.5, (left_y + right_y) * 0.5 - 10.);
                    let dir = if spec.rise_left { -14. } else { 14. };
                    painter.line_segment(
                        [arrow_mid, pos2(arrow_mid.x + dir, arrow_mid.y - 6.)],
                        accent,
                    );
                }
                painter.text(
                    pos2(rect.left() + 12., rect.top() + 10.),
                    Align2::LEFT_TOP,
                    theme::fmt_angle_deg(spec.pitch),
                    FontId::monospace(theme::SIZE_MICRO),
                    theme::ACCENT_BRIGHT,
                );
                painter.text(
                    pos2(rect.right() - 12., rect.bottom() - 10.),
                    Align2::RIGHT_BOTTOM,
                    format!("t={}", theme::fmt_length_m(spec.thickness)),
                    FontId::monospace(theme::SIZE_MICRO),
                    theme::MUTED,
                );
            }
            Shape::Column {
                section,
                height,
                bottom_offset,
                ..
            } => {
                let cx = rect.center().x - 24.;
                let col_rect = Rect::from_min_max(
                    pos2(cx - 10., rect.top() + 20.),
                    pos2(
                        cx + 10.,
                        baseline_y - (*bottom_offset as f32 * 6.).clamp(-6., 12.),
                    ),
                );
                painter.rect_stroke(col_rect, 1., stroke, StrokeKind::Inside);
                let plan_center = pos2(rect.right() - 38., rect.center().y - 4.);
                match section {
                    crate::column::ColumnSection::Rectangular { .. } => {
                        painter.rect_stroke(
                            Rect::from_center_size(plan_center, vec2(24., 18.)),
                            1.,
                            accent,
                            StrokeKind::Inside,
                        );
                    }
                    crate::column::ColumnSection::Circular { .. } => {
                        painter.circle_stroke(plan_center, 11., accent);
                    }
                }
                painter.text(
                    pos2(rect.left() + 10., rect.top() + 8.),
                    Align2::LEFT_TOP,
                    format!("H {}", theme::fmt_length_m(*height)),
                    FontId::monospace(theme::SIZE_MICRO),
                    theme::ACCENT_BRIGHT,
                );
            }
            Shape::Slab { thickness, .. } => {
                let slab_h = (*thickness as f32 * 24.).clamp(8., 22.);
                let slab_rect = Rect::from_min_max(
                    pos2(rect.left() + 22., baseline_y - slab_h),
                    pos2(rect.right() - 22., baseline_y),
                );
                painter.rect_stroke(slab_rect, 1., stroke, StrokeKind::Inside);
                painter.line_segment(
                    [
                        pos2(slab_rect.left(), slab_rect.top()),
                        pos2(slab_rect.right(), slab_rect.top()),
                    ],
                    accent,
                );
                painter.text(
                    pos2(rect.left() + 10., rect.top() + 8.),
                    Align2::LEFT_TOP,
                    format!("t={}", theme::fmt_length_m(*thickness)),
                    FontId::monospace(theme::SIZE_MICRO),
                    theme::ACCENT_BRIGHT,
                );
            }
            Shape::Beam {
                width,
                height,
                slant_angle,
                ..
            } => {
                let dy = (*slant_angle as f32 / 45. * 14.).clamp(-18., 18.);
                let p0 = pos2(rect.left() + 24., rect.center().y + dy * 0.5);
                let p1 = pos2(rect.right() - 24., rect.center().y - dy * 0.5);
                painter.line_segment([p0, p1], accent);
                painter.line_segment([p0 + vec2(0., 12.), p1 + vec2(0., 12.)], stroke);
                painter.text(
                    pos2(rect.left() + 10., rect.top() + 8.),
                    Align2::LEFT_TOP,
                    format!("{:.2}×{:.2} m", width, height),
                    FontId::monospace(theme::SIZE_MICRO),
                    theme::ACCENT_BRIGHT,
                );
            }
            _ => {
                let box_rect = Rect::from_center_size(
                    pos2(rect.center().x, rect.center().y - 6.),
                    vec2(56., 38.),
                );
                painter.rect_stroke(box_rect, 2., stroke, StrokeKind::Inside);
                painter.text(
                    pos2(rect.left() + 10., rect.top() + 8.),
                    Align2::LEFT_TOP,
                    language.translate(element.kind()),
                    FontId::proportional(theme::SIZE_MICRO),
                    theme::MUTED,
                );
            }
        }
        painter.text(
            pos2(rect.left() + 12., rect.bottom() - 10.),
            Align2::LEFT_BOTTOM,
            language.translate("Story datum"),
            FontId::proportional(theme::SIZE_MICRO),
            theme::MUTED,
        );
    }

    fn coord_pair_row(ui: &mut Ui, label: &str, x: &mut f64, y: &mut f64, id_salt: &str) {
        ui.label(label);
        ui.horizontal(|ui| {
            ui.label(RichText::new("X").small().color(theme::MUTED));
            ui.push_id((id_salt, "x"), |ui| {
                ui.add(DragValue::new(x).speed(0.01).fixed_decimals(3).suffix(" m"));
            });
            ui.label(RichText::new("Y").small().color(theme::MUTED));
            ui.push_id((id_salt, "y"), |ui| {
                ui.add(DragValue::new(y).speed(0.01).fixed_decimals(3).suffix(" m"));
            });
        });
        ui.end_row();
    }

    pub(super) fn uses_two_column_schematic(element: &Element) -> bool {
        matches!(
            &element.shape,
            Shape::Roof { .. }
                | Shape::Column { .. }
                | Shape::Slab { .. }
                | Shape::Beam { .. }
                | Shape::Stair { .. }
                | Shape::Ramp { .. }
                | Shape::Zone { .. }
                | Shape::ConceptMass { .. }
                | Shape::Opening { .. }
        )
    }

    fn readonly_bounds_summary_row(ui: &mut Ui, language: UiLanguage, min: Point, max: Point) {
        ui.label(language.translate("Bounds"));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.label(theme::mono_text("X", theme::SIZE_MICRO, theme::MUTED));
            ui.label(theme::mono_text(
                format!("{:.3}", min.x),
                theme::SIZE_MICRO,
                theme::MUTED,
            ));
            ui.label(theme::mono_text("..", theme::SIZE_MICRO, theme::MUTED));
            ui.label(theme::mono_text(
                format!("{:.3}", max.x),
                theme::SIZE_MICRO,
                theme::MUTED,
            ));
            ui.label(theme::mono_text("m · Y", theme::SIZE_MICRO, theme::MUTED));
            ui.label(theme::mono_text(
                format!("{:.3}", min.y),
                theme::SIZE_MICRO,
                theme::MUTED,
            ));
            ui.label(theme::mono_text("..", theme::SIZE_MICRO, theme::MUTED));
            ui.label(theme::mono_text(
                format!("{:.3}", max.y),
                theme::SIZE_MICRO,
                theme::MUTED,
            ));
            ui.label(theme::mono_text("m", theme::SIZE_MICRO, theme::MUTED));
        });
        ui.end_row();
    }

    pub(super) fn dialog_geometry_fields(
        ui: &mut Ui,
        element: &mut Element,
        language: UiLanguage,
        library: &crate::surfaces::SurfaceLibrary,
        project: &crate::model::Project,
    ) {
        let original_joinery = element.opening_joinery;
        let morph_placeholder =
            crate::ifc_brep_display::is_placeholder_element(&project.ifc_brep_display, element);
        Grid::new(("dialog_geometry_grid", element.id))
            .num_columns(2)
            .spacing([12., 8.])
            .show(ui, |ui| {
                if !matches!(element.shape, Shape::Zone { .. } | Shape::Drafting { .. }) {
                    ui.label(language.translate("Surface"));
                    super::surfaces_ui::surface_combo(
                        ui,
                        language,
                        library,
                        &mut element.material,
                        ("element_material", "dialog", element.id),
                    );
                    ui.end_row();
                }
                if matches!(element.shape, Shape::Slab { .. }) {
                    let mut elevation = element
                        .slab_contour
                        .as_ref()
                        .map_or(0., |contour| contour.elevation);
                    let label = ui.label(language.translate("Top offset to story"));
                    if ui
                        .add(
                            DragValue::new(&mut elevation)
                                .speed(0.01)
                                .fixed_decimals(3)
                                .suffix(" m"),
                        )
                        .labelled_by(label.id)
                        .changed()
                    {
                        let mut contour = crate::slab_geometry::contour(element);
                        contour.elevation = elevation;
                        element.slab_contour = Some(contour);
                    }
                    ui.end_row();
                }
                match &mut element.shape {
                    Shape::Roof { spec } => {
                        Self::coord_pair_row(
                            ui,
                            language.translate("Pivot start"),
                            &mut spec.pivot_start.x,
                            &mut spec.pivot_start.y,
                            "roof_pivot_start",
                        );
                        Self::coord_pair_row(
                            ui,
                            language.translate("Pivot end"),
                            &mut spec.pivot_end.x,
                            &mut spec.pivot_end.y,
                            "roof_pivot_end",
                        );
                        if spec.contour.is_some() {
                            Self::readonly_bounds_summary_row(ui, language, spec.min, spec.max);
                        } else {
                            Self::bounds_fields(ui, language, &mut spec.min, &mut spec.max, true);
                        }
                        let label = ui.label(language.translate("Slope side: left"));
                        ui.checkbox(&mut spec.rise_left, "").labelled_by(label.id);
                        ui.end_row();
                        let pitch_label = ui.label(language.translate("Roof pitch"));
                        ui.add(
                            DragValue::new(&mut spec.pitch)
                                .speed(0.1)
                                .fixed_decimals(1)
                                .suffix("°"),
                        )
                        .labelled_by(pitch_label.id);
                        ui.end_row();
                        Self::number(ui, language, "Vertical thickness", &mut spec.thickness);
                        Self::number(ui, language, "Pivot offset", &mut spec.pivot_offset);
                    }
                    Shape::Slab {
                        min,
                        max,
                        thickness,
                        exclude_from_gfa,
                        corner_radius,
                        top_chamfer,
                    } => {
                        if element.slab_contour.is_some() {
                            Self::readonly_bounds_summary_row(ui, language, *min, *max);
                        } else {
                            Self::bounds_fields(ui, language, min, max, true);
                        }
                        Self::number(ui, language, "Thickness", thickness);
                        Self::number(ui, language, "Corner radius", corner_radius);
                        Self::number(ui, language, "Top chamfer", top_chamfer);
                        let label = ui.label(language.translate("Exclude from GFA"));
                        ui.checkbox(exclude_from_gfa, "").labelled_by(label.id);
                        ui.end_row();
                    }
                    Shape::Column {
                        center,
                        section,
                        height,
                        bottom_offset,
                        axis_rotation,
                        inclination,
                        ..
                    } => {
                        Self::coord_pair_row(
                            ui,
                            language.translate("Center"),
                            &mut center.x,
                            &mut center.y,
                            "col_center",
                        );
                        match section {
                            crate::column::ColumnSection::Rectangular { width, depth } => {
                                Self::number(ui, language, "Width", width);
                                Self::number(ui, language, "Depth", depth);
                            }
                            crate::column::ColumnSection::Circular { diameter } => {
                                Self::number(ui, language, "Diameter", diameter);
                            }
                        }
                        Self::number(ui, language, "Height", height);
                        Self::number(ui, language, "Bottom offset to story", bottom_offset);
                        let mut slanted = inclination.is_some();
                        let label = ui.label(language.translate("Slanted column"));
                        if ui
                            .checkbox(&mut slanted, "")
                            .labelled_by(label.id)
                            .changed()
                        {
                            *inclination =
                                slanted.then_some(crate::column_inclination::ColumnInclination {
                                    slant_degrees: 90.,
                                    direction_degrees: 0.,
                                });
                        }
                        ui.end_row();
                        if let Some(value) = inclination {
                            for (key, angle) in [
                                ("Column inclination", &mut value.slant_degrees),
                                ("Column direction", &mut value.direction_degrees),
                            ] {
                                let l = ui.label(language.translate(key));
                                ui.add(
                                    DragValue::new(angle)
                                        .speed(1.)
                                        .fixed_decimals(1)
                                        .suffix("°"),
                                )
                                .labelled_by(l.id);
                                ui.end_row();
                            }
                        }
                        if !section.is_circular() {
                            let l = ui.label(language.translate("Axis rotation"));
                            ui.add(
                                DragValue::new(axis_rotation)
                                    .speed(1.)
                                    .fixed_decimals(1)
                                    .suffix("°"),
                            )
                            .labelled_by(l.id);
                            ui.end_row();
                        }
                    }
                    Shape::Beam {
                        start,
                        end,
                        width,
                        height,
                        top_offset,
                        slant_angle,
                        ..
                    } => {
                        Self::coord_pair_row(
                            ui,
                            language.translate("Start"),
                            &mut start.x,
                            &mut start.y,
                            "beam_start",
                        );
                        Self::coord_pair_row(
                            ui,
                            language.translate("End"),
                            &mut end.x,
                            &mut end.y,
                            "beam_end",
                        );
                        Self::number(ui, language, "Width", width);
                        Self::number(ui, language, "Height", height);
                        Self::number(ui, language, "Beam top offset", top_offset);
                        let l = ui.label(language.translate("Slant angle"));
                        ui.add(
                            DragValue::new(slant_angle)
                                .range(-89. ..=89.)
                                .speed(0.5)
                                .fixed_decimals(1)
                                .suffix("°"),
                        )
                        .labelled_by(l.id);
                        ui.end_row();
                    }
                    Shape::Zone { spec } => {
                        ui.label(language.translate("3D surface"));
                        super::surfaces_ui::zone_surface_combo(
                            ui,
                            language,
                            library,
                            &mut spec.surface,
                            ("zone_surface", "dialog", element.id),
                        );
                        ui.end_row();
                        ui.label(language.translate("Space purpose"));
                        ui.text_edit_singleline(&mut spec.purpose);
                        ui.end_row();
                        Self::number(ui, language, "Clear height", &mut spec.height);
                        ui.label(language.translate("Space area"));
                        ui.label(theme::mono_text(
                            theme::fmt_area_m2(spec.area()),
                            theme::SIZE_SMALL,
                            theme::INK,
                        ));
                        ui.end_row();
                        ui.label(language.translate("Space volume"));
                        ui.label(theme::mono_text(
                            format!("{:.2} m³", spec.area() * spec.height),
                            theme::SIZE_SMALL,
                            theme::INK,
                        ));
                        ui.end_row();
                    }
                    Shape::ConceptMass { spec } => {
                        let old_height = spec.envelope_height();
                        let old_bottom = spec.envelope_bottom();
                        let mut height = old_height;
                        let mut bottom = old_bottom;
                        Self::number(ui, language, "Height", &mut height);
                        Self::number(ui, language, "Bottom offset", &mut bottom);
                        if spec.polyhedron.is_some() {
                            if height != old_height || bottom != old_bottom {
                                let mut next = spec.clone();
                                if let Ok(()) = next.set_envelope(height, bottom) {
                                    *spec = next;
                                }
                            }
                        } else {
                            spec.height += height - old_height;
                            spec.bottom_offset += bottom - old_bottom;
                        }
                        let (area, volume) = spec.derived_measurements();
                        let exclude_label = ui.label(language.translate("Exclude from GFA"));
                        ui.checkbox(&mut spec.exclude_from_gfa, "")
                            .labelled_by(exclude_label.id);
                        ui.end_row();
                        ui.label(language.translate("Mass footprint"));
                        ui.label(theme::mono_text(
                            theme::fmt_area_m2(area),
                            theme::SIZE_SMALL,
                            theme::INK,
                        ));
                        ui.end_row();
                        ui.label(language.translate("Concept volume"));
                        ui.label(theme::mono_text(
                            format!("{volume:.2} m³"),
                            theme::SIZE_SMALL,
                            theme::INK,
                        ));
                        ui.end_row();
                    }
                    Shape::Stair { spec } => {
                        Self::coord_pair_row(
                            ui,
                            language.translate("Start"),
                            &mut spec.start.x,
                            &mut spec.start.y,
                            "stair_start",
                        );
                        Self::coord_pair_row(
                            ui,
                            language.translate("End"),
                            &mut spec.end.x,
                            &mut spec.end.y,
                            "stair_end",
                        );
                        Self::number(ui, language, "Width", &mut spec.width);
                        Self::number(ui, language, "Total rise", &mut spec.total_rise);
                        ui.label(language.translate("Risers"));
                        ui.add(DragValue::new(&mut spec.risers).range(2..=100));
                        ui.end_row();
                        Self::number(ui, language, "Slab thickness", &mut spec.slab_thickness);
                        Self::number(ui, language, "Handrail height", &mut spec.handrail_height);
                    }
                    Shape::Ramp { spec } => {
                        Self::coord_pair_row(
                            ui,
                            language.translate("Start"),
                            &mut spec.start.x,
                            &mut spec.start.y,
                            "ramp_start",
                        );
                        Self::coord_pair_row(
                            ui,
                            language.translate("End"),
                            &mut spec.end.x,
                            &mut spec.end.y,
                            "ramp_end",
                        );
                        Self::number(ui, language, "Width", &mut spec.width);
                        Self::number(ui, language, "Total rise", &mut spec.total_rise);
                        Self::number(ui, language, "Bottom offset", &mut spec.bottom_offset);
                        Self::number(ui, language, "Slab thickness", &mut spec.slab_thickness);
                    }
                    Shape::Opening {
                        host_wall,
                        width,
                        height,
                        sill,
                        offset,
                        ..
                    } => {
                        ui.label(language.translate("Host Wall"));
                        ui.label(theme::mono_text(
                            format!("{host_wall:03}"),
                            theme::SIZE_SMALL,
                            theme::INK,
                        ));
                        ui.end_row();
                        Self::number(ui, language, "Width", width);
                        Self::number(ui, language, "Height", height);
                        Self::number(ui, language, "Sill Height", sill);
                        Self::number(ui, language, "Offset", offset);
                    }
                    Shape::Polyline { points, .. } => {
                        ui.label(language.translate("Nodes"));
                        ui.label(theme::mono_text(
                            points.len().to_string(),
                            theme::SIZE_SMALL,
                            theme::INK,
                        ));
                        ui.end_row();
                    }
                    Shape::GsmObject { spec } => {
                        Self::gsm_instance_fields(ui, language, spec, None, library);
                    }
                    Shape::Drafting { spec } => {
                        Self::drafting_fields(
                            ui,
                            language,
                            spec,
                            "dialog",
                            element.id,
                            Some(project),
                        );
                    }
                    Shape::Wall {
                        start,
                        end,
                        thickness,
                        height,
                    } => {
                        Self::number(ui, language, "Start X", &mut start.x);
                        Self::number(ui, language, "Start Y", &mut start.y);
                        Self::number(ui, language, "End X", &mut end.x);
                        Self::number(ui, language, "End Y", &mut end.y);
                        Self::number(ui, language, "Thickness", thickness);
                        Self::number(ui, language, "Height", height);
                    }
                    Shape::VoidOpening { spec } => {
                        Self::void_opening_fields(ui, language, spec, "dialog", element.id)
                    }
                    Shape::WallEnd { spec } => {
                        Self::wall_end_fields(ui, language, spec, "dialog", element.id)
                    }
                    Shape::CornerWindow { spec } => Self::corner_window_fields(ui, language, spec),
                    Shape::Skylight { spec } => Self::skylight_fields(ui, language, spec),
                    Shape::Mesh { spec } => Self::mesh_fields(ui, language, spec),
                    Shape::Shell { spec } => {
                        Self::shell_fields(ui, language, spec, "dialog", element.id)
                    }
                    Shape::CurtainWall { spec } => Self::curtain_wall_fields(ui, language, spec),
                    Shape::Lamp { spec } => {
                        Self::lamp_fields(ui, language, spec, "dialog", element.id)
                    }
                    Shape::Morph { spec } => Self::morph_fields(
                        ui,
                        language,
                        spec,
                        "dialog",
                        element.id,
                        morph_placeholder,
                    ),
                    Shape::Railing { spec } => Self::railing_fields(ui, language, spec),
                }
            });
        if original_joinery.is_none() && element.opening_joinery == Some(Default::default()) {
            element.opening_joinery = None;
        }
    }

    pub(super) fn has_advanced_geometry(element: &Element) -> bool {
        matches!(
            &element.shape,
            Shape::Zone { .. } | Shape::Polyline { .. } | Shape::Opening { .. }
        ) || matches!(&element.shape, Shape::ConceptMass { spec } if spec.polyhedron.is_none())
    }

    pub(super) fn dialog_advanced_fields(
        ui: &mut Ui,
        element: &mut Element,
        language: UiLanguage,
        project: &crate::model::Project,
    ) {
        let original_joinery = element.opening_joinery;
        let morph_placeholder =
            crate::ifc_brep_display::is_placeholder_element(&project.ifc_brep_display, element);
        Grid::new(("dialog_advanced_grid", element.id))
            .num_columns(2)
            .spacing([12., 8.])
            .show(ui, |ui| match &mut element.shape {
                Shape::Zone { spec } => {
                    Self::number(ui, language, "Bottom offset", &mut spec.bottom_offset);
                    let mut auto = spec.label_position.is_none();
                    ui.label(language.translate("Automatic label"));
                    if ui.checkbox(&mut auto, "").changed() {
                        spec.label_position = if auto { None } else { Some(spec.label_point()) };
                    }
                    ui.end_row();
                    if let Some(p) = &mut spec.label_position {
                        Self::coord_pair_row(
                            ui,
                            language.translate("Label"),
                            &mut p.x,
                            &mut p.y,
                            "zone_label",
                        );
                    }
                    for (i, p) in spec.outline.iter_mut().enumerate() {
                        Self::coord_pair_row(
                            ui,
                            &format!("{} {}", language.translate("Node"), i + 1),
                            &mut p.x,
                            &mut p.y,
                            &format!("zone_pt_{i}"),
                        );
                    }
                }
                Shape::ConceptMass { spec } => {
                    for (ring, points) in std::iter::once(&mut spec.outline)
                        .chain(spec.holes.iter_mut())
                        .enumerate()
                    {
                        for (i, p) in points.iter_mut().enumerate() {
                            Self::coord_pair_row(
                                ui,
                                &format!("{ring}.{}", i + 1),
                                &mut p.x,
                                &mut p.y,
                                &format!("mass_pt_{ring}_{i}"),
                            );
                        }
                    }
                }
                Shape::Polyline { points, .. } => {
                    for (index, point) in points.iter_mut().enumerate() {
                        Self::coord_pair_row(
                            ui,
                            &format!("{} {}", language.translate("Node"), index + 1),
                            &mut point.x,
                            &mut point.y,
                            &format!("poly_pt_{index}"),
                        );
                    }
                }
                Shape::Opening { kind, .. } => {
                    let joinery = element.opening_joinery.get_or_insert_with(Default::default);
                    if *kind == OpeningKind::Door {
                        Self::opening_joinery_controls(ui, language, joinery);
                        ui.end_row();
                    }
                    Self::number(ui, language, "Frame width", &mut joinery.frame_width);
                    Self::number(ui, language, "Frame depth", &mut joinery.frame_depth);
                    if *kind == OpeningKind::Door {
                        Self::number(ui, language, "Leaf thickness", &mut joinery.leaf_thickness);
                    }
                }
                _ => {}
            });
        if original_joinery.is_none() && element.opening_joinery == Some(Default::default()) {
            element.opening_joinery = None;
        }
    }
}
