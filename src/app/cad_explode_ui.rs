// Review an immutable conversion candidate; all writes use the existing host transaction.
struct CadExplodeUi {
    context: crate::application_host::CommandContext,
    original: Underlay,
    options: crate::cad_explode::ExplodeOptions,
    pending: Option<Receiver<Result<crate::cad_explode::PreparedExplode, String>>>,
    prepared: Option<crate::cad_explode::PreparedExplode>,
    reviewed: bool,
    error: String,
}
impl AtelierApp {
    fn cad_explode_begin(&mut self) {
        let Some(original) = self.cad_canvas_selected().cloned() else {
            return;
        };
        if original.locked {
            self.host.document.editor.status = "CAD placement is locked".into();
            return;
        }
        self.cad_ui.explode = Some(CadExplodeUi {
            context: self.host.context(),
            original,
            options: crate::cad_explode::ExplodeOptions {
                story: self.host.document.editor.story,
                ..Default::default()
            },
            pending: None,
            prepared: None,
            reviewed: false,
            error: String::new(),
        });
        self.cad_explode_prepare();
    }
    fn cad_explode_prepare(&mut self) {
        let Some(mut review) = self.cad_ui.explode.take() else {
            return;
        };
        if review.pending.is_some() {
            self.cad_ui.explode = Some(review);
            return;
        }
        // One immutable preparation snapshot, never cloned or persisted during mouse motion.
        let project = self.host.document.editor.project.clone();
        let expected = review.original.clone();
        let options = review.options.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::cad_explode::prepare_explode(
                &project,
                expected.id,
                &expected,
                &options,
            ));
        });
        review.pending = Some(rx);
        review.prepared = None;
        review.reviewed = false;
        review.error.clear();
        self.cad_ui.explode = Some(review);
    }
    pub(super) fn cad_explode_window(&mut self, ctx: &Context) {
        let Some(mut review) = self.cad_ui.explode.take() else {
            return;
        };
        if review.context != self.host.context() {
            review.error = "CAD edit context changed; preview cancelled".into();
            review.prepared = None;
        }
        if let Some(rx) = review.pending.as_ref() {
            match rx.try_recv() {
                Ok(Ok(prepared)) => {
                    review.prepared = Some(prepared);
                    review.pending = None;
                }
                Ok(Err(error)) => {
                    review.error = error;
                    review.pending = None;
                }
                Err(TryRecvError::Disconnected) => {
                    review.error = "CAD conversion worker stopped".into();
                    review.pending = None;
                }
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(60)),
            }
        }
        let language = self.language;
        let mut open = true;
        let mut refresh = false;
        let mut confirm = false;
        let mut cancel = false;
        Window::new(language.translate("Explode into Current View")).id(Id::new("cad_explode_review"))
            .open(&mut open).collapsible(false).resizable(true).default_width(480.)
            .show(ctx, |ui| {
                ui.set_max_width(580.);
                ui.label(language.translate("Convert visible CAD content to editable 2D elements"));
                ui.label(language.translate("Exploded elements are grouped together"));
                let mut changed = false;
                ui.add_enabled_ui(review.pending.is_none(), |ui| {
                    changed |= ui.checkbox(&mut review.options.keep_original, language.translate("Keep Original Elements After Exploding")).changed();
                    ui.label(language.translate("Attribute Conversion Options: Layers"));
                    let embedded = matches!(review.options.layers, crate::cad_explode::LayerMode::ImportEmbeddedLayers);
                    if ui.radio(!embedded, language.translate("Use Drawing's Layer")).clicked() {
                        changed |= embedded;
                        review.options.layers = crate::cad_explode::LayerMode::DrawingLayer { layer: crate::layers::ARCHICAD_LAYER };
                    }
                    if let crate::cad_explode::LayerMode::DrawingLayer { layer } = &mut review.options.layers {
                        let previous = *layer;
                        let layers = &self.host.document.editor.project.layers;
                        ui.label(language.translate("Destination layer"));
                        ComboBox::from_id_salt("cad_explode_destination_layer")
                            .selected_text(layers.layers.iter().find(|l| l.id == *layer).map_or("", |l| l.name.as_str()))
                            .show_ui(ui, |ui| {
                                for candidate in &layers.layers {
                                    if layers.is_visible(candidate.id) && !layers.is_locked(candidate.id) {
                                        ui.selectable_value(layer, candidate.id, &candidate.name);
                                    }
                                }
                            });
                        changed |= previous != *layer;
                    }
                    if ui.radio(embedded, language.translate("Import Embedded Layers")).clicked() {
                        changed |= !embedded; review.options.layers = crate::cad_explode::LayerMode::ImportEmbeddedLayers;
                    }
                });
                if changed { review.prepared = None; review.reviewed = false; }
                if review.pending.is_some() { ui.spinner(); ui.label(language.translate("Preparing CAD conversion…")); }
                if let Some(prepared) = &review.prepared {
                    ui.label(format!("{}: {} → {}", language.translate("Exact candidates / editable elements"), prepared.source_count, prepared.created_count));
                    if review.original.frame.is_some() {
                        ui.label(format!("{}: {}", language.translate("Outside frame (excluded)"), prepared.clipped_out_count));
                        ui.label(format!("{}: {}", language.translate("Clipped source elements"), prepared.clipped_source_count));
                        ui.label(language.translate("The visible frame is applied before exploding; the frozen source is preserved"));
                    }
                    ui.collapsing(language.translate("Conversion diagnostics"), |ui| {
                        ScrollArea::vertical().max_height(220.).show(ui, |ui| {
                            for (kind, count) in &prepared.omitted { ui.colored_label(Color32::from_rgb(160,70,30), format!("{}: {count}", language.translate(kind))); }
                            for warning in &prepared.warnings { ui.label(language.translate(warning)); }
                        });
                    });
                    if prepared.source_coverage_unknown {
                        ui.label(language.translate("DWG conversion coverage is unverified; keep the original drawing"));
                    }
                    if !prepared.source_display_diagnostics.omitted.is_empty() || !prepared.source_display_diagnostics.warnings.is_empty() {
                        ui.collapsing(language.translate("Original drawing display diagnostics"), |ui| {
                            ui.label(language.translate("Display diagnostics do not describe losses in this conversion"));
                            for (kind, count) in &prepared.source_display_diagnostics.omitted { ui.label(format!("{kind}: {count}")); }
                            for warning in &prepared.source_display_diagnostics.warnings { ui.label(warning); }
                        });
                    }
                    if prepared.requires_review {
                        ui.label(language.translate("Unsupported content remains in the original drawing; keep the original to avoid loss"));
                    }
                    ui.checkbox(&mut review.reviewed, language.translate("I reviewed the conversion coverage"));
                }
                if !review.error.is_empty() { ui.colored_label(Color32::RED, language.translate(&review.error)); }
                ui.separator();
                ui.horizontal(|ui| {
                    refresh = ui.add_enabled(review.pending.is_none() && review.context == self.host.context(), Button::new(language.translate("Preview conversion"))).clicked();
                    confirm = ui.add_enabled(review.reviewed && review.prepared.as_ref().is_some_and(|p| p.created_count > 0) && review.context == self.host.context(), Button::new(language.translate("Explode"))).clicked();
                    cancel = ui.button(language.translate("Cancel")).clicked();
                });
            });
        if cancel || !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
            return;
        }
        if confirm {
            review
                .prepared
                .as_mut()
                .unwrap()
                .accept_partial_review(review.reviewed);
            let result = review
                .prepared
                .as_ref()
                .unwrap()
                .confirm_commands(&self.host.document.editor.project)
                .and_then(|commands| {
                    self.host
                        .dispatch(
                            self.host.context(),
                            crate::application_host::HostCommand::Apply {
                                request_id: storage::new_document_identity(),
                                commands,
                            },
                        )
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                });
            match result {
                Ok(()) => {
                    let ids = review.prepared.as_ref().unwrap().created_ids.clone();
                    self.cad_ui.canvas_selected = false;
                    self.host.document.editor.set_selection(ids);
                    self.host.document.editor.status =
                        "CAD drawing exploded into editable 2D elements".into();
                    return;
                }
                Err(error) => review.error = error,
            }
        }
        self.cad_ui.explode = Some(review);
        if refresh {
            self.cad_explode_prepare();
        }
    }
}
