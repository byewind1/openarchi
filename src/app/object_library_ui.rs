// Original native controls informed by observed AC29 Object Settings workflow.
// Host owns accepted defaults/settings; this module only adapts presentation.
struct GsmLibraryManager {
    context: crate::application_host::CommandContext,
    sources: Vec<gsm::catalog::Registration>,
    search: String,
    installed: Vec<gsm::catalog::Registration>,
    accepted_catalogue: Option<Arc<Catalogue>>,
}
impl AtelierApp {
    pub(super) fn gsm_manager_open(&self) -> bool {
        self.gsm_ui.manager.is_some()
    }
    pub(super) fn gsm_activate_object_tool(&mut self) {
        self.drafting_ui.active = None;
        self.finish_measurement();
        if matches!(self.view, View::Figure(_)) {
            self.view = View::Plan;
        }
        self.host
            .object_tool
            .sync_document(self.host.context().session);
        self.preview_tool = None;
        self.host.document.editor.set_tool(Tool::Object);
        self.gsm_ui.parameters = None;
        if self.host.document.editor.tool != Tool::Object {
            self.gsm_ui.active = false;
            return;
        }
        self.gsm_restore_object_defaults();
    }
    pub(super) fn gsm_restore_object_defaults(&mut self) {
        self.gsm_ui.active = false;
        if let Some(defaults) = self.host.object_tool.defaults.clone() {
            self.host.document.editor.story = defaults.story;
            let mut instance = defaults.instance;
            instance.random_seed = gsm::tool::instance_random_seed(
                self.host.document.editor.project_identity(),
                self.host.document.editor.project.next_id,
            );
            self.gsm_ui.draft = Some(instance);
            self.gsm_ui.admitted = true;
            self.gsm_ui.follow_pointer = true;
            self.gsm_ui.session = self.host.context().session;
            self.gsm_evaluate_draft();
            self.gsm_ui.active = self.gsm_ui.error.is_empty();
        }
    }
    pub(super) fn gsm_open_object_settings(&mut self) {
        use gsm::tool::Action;
        if self.host.object_tool.open {
            return;
        }
        if self
            .host
            .document
            .editor
            .project
            .plan_options
            .active_worksheet
            .is_some()
        {
            self.host.document.editor.status = if self.language == UiLanguage::SimplifiedChinese {
                "请切回楼层平面或三维再放置对象。"
            } else {
                "Return to a floor plan or 3D view to place an Object."
            }
            .into();
            return;
        }
        let ids = self.host.document.editor.ordered_selection_ids();
        let action = if self.host.document.editor.tool == Tool::Select
            && !ids.is_empty()
            && self
                .host
                .document
                .editor
                .project
                .elements
                .iter()
                .any(|e| e.id == ids[0] && matches!(e.shape, Shape::GsmObject { .. }))
        {
            Action::OpenSelection { element_id: ids[0] }
        } else {
            self.host.document.editor.tool = Tool::Object;
            Action::OpenDefaults
        };
        if let Err(e) = self.gsm_apply_settings_action(action) {
            self.gsm_ui.error = e;
        }
    }
    pub(super) fn gsm_apply_settings_action(
        &mut self,
        action: gsm::tool::Action,
    ) -> Result<(), String> {
        let defaults_mode = self
            .host
            .object_tool
            .draft
            .as_ref()
            .is_none_or(|d| d.source.is_none());
        let accept = matches!(action, gsm::tool::Action::Accept { .. });
        let close = accept || matches!(action, gsm::tool::Action::Cancel { .. });
        let open_default = matches!(action, gsm::tool::Action::OpenDefaults);
        let opening = matches!(
            action,
            gsm::tool::Action::OpenDefaults | gsm::tool::Action::OpenSelection { .. }
        );
        self.host.object_settings_action(action)?;
        self.host.object_tool.remote_controlled = false;
        self.gsm_ui.active = false;
        self.gsm_ui.parameters = None;
        self.gsm_ui.error.clear();
        if open_default {
            self.host.document.editor.tool = Tool::Object;
        }
        if let Some(d) = &self.host.object_tool.draft {
            match d.value.instance.evaluate() {
                Ok(v) => {
                    let mut instance = d.value.instance.clone();
                    instance.position = Point::new(0., 0.);
                    instance.bottom_offset = 0.;
                    instance.rotation_degrees = 0.;
                    let mut project = Project::default();
                    let mut e = self.host.document.editor.creation_candidate(
                        d.source
                            .as_ref()
                            .map(|e| e.material)
                            .unwrap_or(self.host.document.editor.material),
                        self.host.document.editor.wall_layer,
                        Shape::GsmObject {
                            spec: Box::new(instance),
                        },
                    );
                    e.id = 1;
                    e.worksheet = None;
                    e.design_option = None;
                    e.renovation = Default::default();
                    e.story = project.stories[0].id;
                    e.layer = crate::layers::ElementLayer(crate::layers::ARCHICAD_LAYER);
                    project.elements = vec![e];
                    project.next_id = 2;
                    project.surfaces = self
                        .host
                        .document
                        .editor
                        .surface_choices
                        .preview_library(&self.host.document.editor.project.surfaces);
                    let mut camera = self
                        .gsm_ui
                        .object_preview
                        .as_ref()
                        .map(|p| p.camera.clone())
                        .unwrap_or_default();
                    let points = v
                        .triangles_m
                        .iter()
                        .flatten()
                        .copied()
                        .map(glam::DVec3::from_array)
                        .collect::<Vec<_>>();
                    camera.fit_points(&points, 1.);
                    self.gsm_ui.object_preview = Some(ObjectPreview {
                        project,
                        camera,
                        points,
                        aspect: 0.,
                        cache: Default::default(),
                    });
                    self.gsm_ui.settings_evaluation = Some(v);
                }
                Err(e) => self.gsm_ui.error = e,
            }
        } else {
            self.gsm_ui.settings_evaluation = None;
        }
        if close && (defaults_mode || self.host.document.editor.tool == Tool::Object) {
            self.host.document.editor.set_tool(Tool::Object);
            self.gsm_restore_object_defaults();
        }
        if opening {
            self.gsm_ui.settings_preview_3d = true;
            self.gsm_restore_cached_library();
        }
        Ok(())
    }
    fn gsm_restore_cached_library(&mut self) {
        if self.gsm_ui.catalogue.is_some()
            || self.gsm_ui.worker.is_some()
            || self.gsm_ui.cache_restore.is_some()
        {
            return;
        }
        let Some(source) = self
            .host
            .document
            .editor
            .project
            .gsm_libraries
            .last()
            .cloned()
        else {
            return;
        };
        let session = self.host.context().session;
        if self.gsm_ui.cache_restore_attempt.as_ref() == Some(&(session, source.clone())) {
            return;
        }
        self.gsm_ui.cache_restore_attempt = Some((session, source.clone()));
        let request = source.inspect();
        let (tx, receiver) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = cancelled.clone();
        std::thread::spawn(move || {
            let _ = tx.send(gsm::catalog::restore_cached(&request, &flag));
        });
        self.gsm_ui.cache_restore = Some(CachedLibraryRestore {
            session,
            source,
            cancelled,
            receiver,
        });
    }
    pub(super) fn gsm_open_library_manager(&mut self) {
        self.host.object_tool.remote_controlled = false;
        if self.gsm_ui.manager.is_none() {
            self.gsm_ui.manager = Some(GsmLibraryManager {
                context: self.host.context(),
                sources: self.host.document.editor.project.gsm_libraries.clone(),
                search: String::new(),
                installed: gsm::catalog::list_installed().unwrap_or_default(),
                accepted_catalogue: self.host.gsm_catalogue.lock().ok().and_then(|c| c.clone()),
            });
            self.gsm_ui.error.clear();
        }
        self.gsm_restore_cached_library();
    }
    pub(super) fn gsm_object_info_box(&mut self, ui: &mut Ui) {
        let zh = self.language == UiLanguage::SimplifiedChinese;
        let selected = self.host.document.editor.tool == Tool::Select;
        if ui
            .button(if zh {
                if selected {
                    "对象选择设置…"
                } else {
                    "对象默认设置…"
                }
            } else if selected {
                "Object Selection Settings…"
            } else {
                "Object Default Settings…"
            })
            .clicked()
        {
            self.gsm_open_object_settings();
        }
        let chosen = if selected {
            self.host
                .document
                .editor
                .selected
                .and_then(|id| {
                    self.host
                        .document
                        .editor
                        .project
                        .elements
                        .iter()
                        .find(|e| e.id == id)
                })
                .and_then(|e| {
                    if let Shape::GsmObject { spec } = &e.shape {
                        Some((spec.as_ref(), e.story))
                    } else {
                        None
                    }
                })
        } else {
            self.host
                .object_tool
                .defaults
                .as_ref()
                .map(|d| (&d.instance, d.story))
        };
        if let Some((instance, story)) = chosen {
            ui.label(&instance.bundle.definition().name);
            ui.label(format!(
                "{}: {}  ·  {:.1}°",
                if zh { "楼层" } else { "Story" },
                story,
                instance.rotation_degrees
            ));
        } else {
            ui.label(if zh {
                "双击对象工具选择图库构件"
            } else {
                "Double-click Object to choose a library part"
            });
        }
        if !selected
            && self.gsm_ui.active
            && ui
                .button(if zh {
                    "按设置数值放置"
                } else {
                    "Place at numeric position"
                })
                .clicked()
        {
            self.gsm_confirm();
        }
    }

    pub(super) fn gsm_object_dialogs(&mut self, ctx: &Context) {
        super::surface_picker_ui::bind(
            ctx,
            &self.host.document.editor,
            self.host.object_tool.generation,
        );
        self.gsm_poll(ctx);
        if self
            .gsm_ui
            .manager
            .as_ref()
            .is_some_and(|m| m.context.session != self.host.context().session)
        {
            self.gsm_ui.manager = None;
        }
        if self.host.object_tool.open && self.gsm_ui.manager.is_none() {
            self.gsm_object_settings_dialog(ctx);
        }
        if self.gsm_ui.manager.is_some() {
            self.gsm_library_manager_dialog(ctx);
        }
    }
    fn gsm_detect_libraries(&mut self) {
        if self.gsm_ui.detection.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(gsm::catalog::detect());
        });
        self.gsm_ui.detection = Some(rx);
    }
    fn gsm_object_settings_dialog(&mut self, ctx: &Context) {
        let zh = self.language == UiLanguage::SimplifiedChinese;
        let tr = |cn: &str, en: &str| if zh { cn.to_owned() } else { en.to_owned() };
        let mut choose = None;
        let load: Option<Inspect> = None;
        let mut changed = false;
        let mut cancel = false;
        let mut accept = false;
        let mut manager = false;
        let mut draft = self
            .host
            .object_tool
            .draft
            .as_ref()
            .map(|d| d.value.clone());
        let selected = self
            .host
            .object_tool
            .draft
            .as_ref()
            .and_then(|d| d.source.as_ref())
            .is_some();
        let width = (ctx.content_rect().width() - 48.).clamp(440., 1160.);
        let height = (ctx.content_rect().height() - 180.).clamp(240., 660.);
        let narrow = width < 850.;
        let modal=Modal::new(Id::new("gsm_object_settings")).show(ctx,|ui|{
            ui.set_width(width);
            ui.heading(if selected{tr("对象选择设置","Object Selection Settings")}else{tr("对象默认设置","Object Default Settings")});
            if let Some(s)=self.host.object_tool.draft.as_ref().and_then(|d|d.selection.as_ref()){ui.label(format!("{}: {}",tr("选中对象","Selected objects"),s.count()));}
            if narrow{ui.horizontal(|ui|{for(i,label)in [tr("图库","Library"),tr("预览","Preview"),tr("设置","Settings")].iter().enumerate(){ui.selectable_value(&mut self.gsm_ui.settings_tab,i,label);}});}
            let full=ui.allocate_space(vec2(width,height)).1;
            let widths=if narrow{[width,width,width]}else{[width*0.28,width*0.35,width*0.34]};
            for section in 0..3{
                if narrow&&self.gsm_ui.settings_tab!=section{continue}
                let x=if narrow{0.}else{match section{0=>0.,1=>width*0.29,_=>width*0.65}};
                let rect=Rect::from_min_size(full.min+vec2(x,0.),vec2(widths[section],height));
                ui.scope_builder(UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)),|ui|{
                    ui.set_width(widths[section]);
                    match section {
                    0=>{
                        ui.horizontal(|ui|{ui.strong(tr("图库部件","Library parts"));manager=ui.small_button(tr("管理…","Manage…")).clicked();});
                        let search=ui.add(TextEdit::singleline(&mut self.gsm_ui.search).hint_text(tr("搜索对象名称","Search object names")));search.widget_info(||WidgetInfo::labeled(WidgetType::TextEdit,true,"Search Library Parts"));
                        ui.checkbox(&mut self.gsm_ui.show_auxiliary,tr("显示辅助宏","Show auxiliary macros"));
                        if let Some(c)=self.gsm_ui.catalogue.clone(){
                            ScrollArea::vertical().id_salt("object_library_browser").max_height(height-100.).show(ui,|ui|{
                                for(i,e)in c.entries.iter().enumerate().filter(|(_,e)|(!e.is_auxiliary()||self.gsm_ui.show_auxiliary)&&e.name.to_lowercase().contains(&self.gsm_ui.search.to_lowercase())).collect::<Vec<_>>(){
                                    ui.horizontal(|ui|{
                                        self.object_thumbnail_ui(ui,e.instance.as_ref());
                                        let is_selected=draft.as_ref().is_some_and(|d|e.instance.as_ref().is_some_and(|v|v.bundle.identity()==d.instance.bundle.identity()));
                                        let row=ui.selectable_label(is_selected,&e.name).on_hover_text(e.error.as_deref().unwrap_or_else(||if e.is_auxiliary(){"Auxiliary dependency"}else{""}));
                                        #[cfg(test)]if let Some(instance)=&e.instance{ui.ctx().data_mut(|d|d.insert_temp(Id::new(("gsm_object_choice",instance.bundle.identity())),row.rect));}
                                        if row.clicked(){choose=Some(i);}
                                    });
                                    if e.is_auxiliary(){ui.small(tr("辅助依赖","Auxiliary dependency"));}else if e.error.is_some(){ui.small(tr("当前不可用，点击查看原因","Unavailable; select for details"));}
                                }
                            });
                        }else{ui.label(tr("请从管理入口添加图库。","Add a library using Manage."));}
                    }
                    1=>{if draft.is_some(){self.object_preview_ui(ui,height-100.);}else{ui.label(tr("选择一个对象查看效果","Select an object to preview"));}}
                    _=>{if let Some(d)=&mut draft{
                        ui.strong(&d.instance.bundle.definition().name);
                        ui.horizontal_wrapped(|ui|{for(i,label)in [tr("尺寸","Dimensions"),tr("选项","Options"),tr("材质","Surfaces"),tr("更多","More")].iter().enumerate(){ui.selectable_value(&mut self.gsm_ui.settings_group,i,label);}});
                        ScrollArea::vertical().id_salt("object_settings_parameters").max_height(height-130.).show(ui,|ui|{
                            Grid::new("object_settings_values").num_columns(2).max_col_width((widths[section]-110.).max(130.)).show(ui,|ui|{
                                changed|=Self::gsm_object_parameter_group(ui,self.language,&mut d.instance,self.gsm_ui.settings_evaluation.as_ref(),&self.host.document.editor.project.surfaces,Some(self.gsm_ui.settings_group));
                            });
                            ui.separator();ui.collapsing(tr("放置","Positioning"),|ui|Self::gsm_settings_position(ui,self.language,&self.host.document.editor.project.stories,d,&mut changed));
                            ui.collapsing(tr("来源与兼容信息","Source and compatibility"),|ui|{ui.label(format!("{} · v{}",d.instance.bundle.definition().main_guid,d.instance.bundle.definition().version));ui.label(tr("自定义图形设置尚未支持，使用已验证的原生参数。","Custom scripted panels are unavailable; verified native parameters are shown."));});
                        });
                    }else{ui.label(tr("在图库中选择对象","Choose an object from the library"));}}
                    }
                });
            }
            if self.gsm_ui.settings_evaluation.as_ref().is_some_and(|e|!e.warnings.is_empty()){ui.colored_label(Color32::YELLOW,tr("部分外观或项目环境尚未适配","Some appearance or project context remains unsupported"));}
            if !self.gsm_ui.error.is_empty(){ui.colored_label(Color32::LIGHT_RED,&self.gsm_ui.error);ui.small(tr("当前参数无效，预览保留上次有效结果。","Invalid parameters; preview retains the last valid result."));}
            ui.separator();ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                let ok=ui.add_enabled(draft.is_some()&&self.gsm_ui.error.is_empty(),Button::new(if selected{tr("确定","OK")}else{tr("开始放置","Start placing")}).fill(ACCENT));ui.ctx().data_mut(|d|d.insert_temp(Id::new("gsm_settings_ok"),ok.rect));accept=ok.clicked();
                let button=ui.button(tr("取消","Cancel"));ui.ctx().data_mut(|d|d.insert_temp(Id::new("gsm_settings_cancel"),button.rect));cancel=button.clicked();
            });
        });
        if let Some(request) = load {
            self.gsm_start_request(request, None);
        }
        if let Some(i) = choose {
            let entry = &self.gsm_ui.catalogue.as_ref().unwrap().entries[i];
            if let Some(definition_id) = entry
                .instance
                .as_ref()
                .filter(|_| entry.can_insert())
                .map(|i| i.bundle.identity().to_owned())
            {
                let action = gsm::tool::Action::ChooseDefinition {
                    expected_generation: self.host.object_tool.generation,
                    definition_id,
                };
                if let Err(error) = self.gsm_apply_settings_action(action) {
                    self.gsm_ui.error = error;
                }
                changed = false;
            } else {
                self.gsm_ui.error = entry
                    .error
                    .clone()
                    .unwrap_or_else(|| "GSM_OBJECT_UNAVAILABLE".into());
            }
        }
        if changed && let Some(d) = draft {
            let generation = self.host.object_tool.generation;
            let action = gsm::tool::Action::Set {
                expected_generation: generation,
                instance: gsm::instance::Input::Embedded(d.instance),
                story: d.story,
            };
            if let Err(e) = self.gsm_apply_settings_action(action) {
                self.gsm_ui.error = e;
            }
        }
        if accept || cancel || modal.should_close() {
            let generation = self.host.object_tool.generation;
            let action = if accept {
                gsm::tool::Action::Accept {
                    expected_generation: generation,
                }
            } else {
                gsm::tool::Action::Cancel {
                    expected_generation: generation,
                }
            };
            if let Err(e) = self.gsm_apply_settings_action(action) {
                self.gsm_ui.error = e;
            }
        }
        if manager {
            self.gsm_open_library_manager();
        }
    }
    fn gsm_settings_position(
        ui: &mut Ui,
        language: UiLanguage,
        stories: &[Story],
        d: &mut gsm::tool::Defaults,
        changed: &mut bool,
    ) {
        let zh = language == UiLanguage::SimplifiedChinese;
        ui.horizontal(|ui| {
            ui.label(if zh { "所属楼层" } else { "Home Story" });
            ComboBox::from_id_salt("object_home_story")
                .selected_text(
                    stories
                        .iter()
                        .find(|s| s.id == d.story)
                        .map_or_else(|| d.story.to_string(), |s| s.name.clone()),
                )
                .show_ui(ui, |ui| {
                    for s in stories {
                        *changed |= ui.selectable_value(&mut d.story, s.id, &s.name).changed();
                    }
                });
        });
        Grid::new("object_settings_placement")
            .num_columns(2)
            .show(ui, |ui| {
                *changed |= Self::gsm_placement_fields(ui, language, &mut d.instance);
            });
    }
    fn gsm_settings_preview(
        ui: &mut Ui,
        result: Option<&gsm::Evaluation>,
        three_d: bool,
        size: Vec2,
    ) {
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter()
            .rect_filled(rect, 3., Color32::from_rgb(34, 39, 46));
        let Some(result) = result else {
            return;
        };
        let lines: Vec<[[f64; 2]; 2]> = if three_d {
            let project = |p: [f64; 3]| [p[0] - p[1], (p[0] + p[1]) * 0.45 - p[2]];
            let triangles = result
                .triangles_m
                .iter()
                .map(|tri| tri.map(glam::DVec3::from_array))
                .collect::<Vec<_>>();
            gsm::instance::feature_edges(&triangles)
                .iter()
                .map(|edge| edge.map(|p| project(p.to_array())))
                .chain(result.model_lines_m.iter().map(|line| line.map(project)))
                .collect()
        } else {
            result
                .plan_lines_m
                .iter()
                .map(|line| line.map(|p| [p[0], -p[1]]))
                .collect()
        };
        let lo = lines
            .iter()
            .flatten()
            .fold([f64::INFINITY; 2], |a, p| [a[0].min(p[0]), a[1].min(p[1])]);
        let hi = lines.iter().flatten().fold([f64::NEG_INFINITY; 2], |a, p| {
            [a[0].max(p[0]), a[1].max(p[1])]
        });
        let scale = ((f64::from(rect.width()) - 20.) / (hi[0] - lo[0]).max(1e-8))
            .min((f64::from(rect.height()) - 20.) / (hi[1] - lo[1]).max(1e-8));
        let screen = |p: [f64; 2]| {
            rect.center()
                + vec2(
                    ((p[0] - (lo[0] + hi[0]) * 0.5) * scale) as f32,
                    ((p[1] - (lo[1] + hi[1]) * 0.5) * scale) as f32,
                )
        };
        for [a, b] in lines {
            ui.painter()
                .line_segment([screen(a), screen(b)], Stroke::new(1.2, ACCENT));
        }
    }
    fn gsm_library_manager_dialog(&mut self, ctx: &Context) {
        let zh = self.language == UiLanguage::SimplifiedChinese;
        let tr = |cn: &str, en: &str| if zh { cn.to_owned() } else { en.to_owned() };
        let mut manager = self.gsm_ui.manager.take().unwrap();
        let mut detect = false;
        let mut load = None;
        let mut add_directory = None;
        let mut add_file = false;
        let mut add_folder = false;
        let mut remove = None;
        let mut relocate = None;
        let mut apply = false;
        let mut accept = false;
        let mut cancel = false;
        let width = (ctx.content_rect().width() - 70.).clamp(470., 860.);
        let height = (ctx.content_rect().height() - 220.).clamp(180., 470.);
        let modal=Modal::new(Id::new("gsm_library_manager")).show(ctx,|ui|{
            ui.set_width(width);ui.heading(tr("图库管理器","Library Manager"));ui.separator();
            ui.strong(tr("项目图库","Libraries in Project"));
            ui.add(TextEdit::singleline(&mut manager.search).hint_text(tr("搜索图库","Search Libraries")));
            ScrollArea::vertical().id_salt("library_manager_sources").max_height(height).show(ui,|ui|{
                if manager.sources.is_empty(){ui.label(tr("尚未添加图库。点击“检测本机图库”或添加本地文件。","No library added. Detect installed libraries or add a local file."));}
                for (i,source) in manager.sources.iter().enumerate().filter(|(_,s)|s.path.to_string_lossy().to_lowercase().contains(&manager.search.to_lowercase())){
                    ui.group(|ui|{
                        ui.strong(source.path.file_name().unwrap_or_default().to_string_lossy());
                        ui.add(Label::new(RichText::new(source.path.display().to_string()).small()).wrap());
                        let loaded=self.gsm_ui.catalogue.as_ref().filter(|c|c.source==source.path);
                        if let Some(c)=loaded{
                            let objects=c.entries.iter().filter(|e|e.placeable()==Some(true)).count();
                            let failures=c.entries.iter().filter(|e|e.placeable()==Some(true)&&e.error.is_some()).count();
                            let auxiliary=c.entries.iter().filter(|e|e.is_auxiliary()).count();
                            let unknown=c.entries.iter().filter(|e|e.placeable().is_none()).count();
                            ui.label(format!("{} {} · {} {} · {} {} · {} {}",tr("对象","Objects"),objects,tr("对象求值失败","Object evaluation failures"),failures,tr("辅助宏","Auxiliary macros"),auxiliary,tr("解析未确认","Unclassified"),unknown));
                        }
                        else{ui.small(tr("已登记；载入后检查对象与依赖。","Registered; load to inspect objects and dependencies."));}
                        ui.horizontal(|ui|{
                            if ui.add_enabled(self.gsm_ui.worker.is_none(),Button::new(tr("使用已导入库","Use imported library"))).clicked(){load=Some((source.inspect(),None));}
                            if ui.add_enabled(self.gsm_ui.worker.is_none(),Button::new(tr("从源更新","Update from source"))).clicked(){let mut request=source.inspect();request.refresh=true;load=Some((request,None));}
                            if ui.add_enabled(self.gsm_ui.worker.is_none(),Button::new(tr("重新定位…","Relocate…"))).clicked(){relocate=Some(i);}
                            if ui.add_enabled(self.gsm_ui.worker.is_none(),Button::new(tr("移除","Remove"))).clicked(){remove=Some(i);}
                        });
                    });
                }
                if !manager.installed.is_empty() {ui.separator();ui.strong(tr("OA 已导入的本机图库","OA installed local libraries"));}
                for source in &manager.installed {
                    if !manager.sources.iter().any(|s|s==source) && ui.add_enabled(self.gsm_ui.worker.is_none() && manager.sources.len()<32,Button::new(source.path.file_name().unwrap_or_default().to_string_lossy())).clicked(){load=Some((source.inspect(),None));}
                }
                for installation in &self.gsm_ui.installations {
                    ui.separator();ui.label(installation.root.display().to_string());
                    for folder in &installation.libraries{
                        if ui.add_enabled(self.gsm_ui.worker.is_none(),Button::new(format!("{} {}",tr("从此处添加图库包…","Add library package here…"),folder.file_name().unwrap_or_default().to_string_lossy()))).clicked(){
                            add_file=true;add_directory=Some(folder.clone());
                        }
                    }
                }
            });
            ui.horizontal_wrapped(|ui|{
                detect=ui.add_enabled(self.gsm_ui.detection.is_none(),Button::new(tr("检测本机图库","Detect installed libraries"))).clicked();
                let enabled=self.gsm_ui.worker.is_none()&&!self.gsm_ui.installations.is_empty();
                add_file|=ui.add_enabled(enabled,Button::new(tr("添加图库文件…","Add Library File…"))).clicked();
                add_folder=ui.add_enabled(enabled,Button::new(tr("添加本地文件夹…","Add Local Folder…"))).clicked();
            });
            if self.gsm_ui.detection.is_some(){ui.spinner();}
            if self.gsm_ui.worker.is_some(){ui.horizontal(|ui|{ui.spinner();ui.label(tr("正在载入并检查依赖…","Loading and checking dependencies…"));if ui.button(tr("取消加载","Cancel loading")).clicked()&&let Some(c)=&self.gsm_ui.cancel{c.store(true,Ordering::Release);}});}
            ui.small(tr("OA 独立求值，无须打开 Archicad；初次读取使用本机 LP_XMLConverter。","OA evaluates independently; Archicad need not be open. Initial reading uses installed LP_XMLConverter."));
            if !self.gsm_ui.error.is_empty(){ScrollArea::vertical().id_salt("library_manager_errors").max_height(65.).show(ui,|ui|{ui.colored_label(Color32::LIGHT_RED,&self.gsm_ui.error);});}
            ui.separator();ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                let ready=self.gsm_ui.worker.is_none();
                accept=ui.add_enabled(ready,Button::new(tr("确定","OK")).fill(ACCENT)).clicked();
                cancel=ui.button(tr("取消","Cancel")).clicked();
                apply=ui.add_enabled(ready,Button::new(tr("应用","Apply"))).clicked();
            });
        });
        if let Some(i) = remove {
            manager.sources.remove(i);
        }
        if detect {
            self.gsm_detect_libraries();
        }
        if let Some(i) = relocate
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("GSM / LCF / Libpack", &["gsm", "lcf", "libpack"])
                .pick_file()
        {
            let mut request = manager.sources[i].inspect();
            request.path = path;
            load = Some((request, Some(manager.sources[i].path.clone())));
        }
        if add_file || add_folder {
            let mut dialog = rfd::FileDialog::new()
                .add_filter("GSM / LCF / Libpack", &["gsm", "lcf", "libpack"]);
            if let Some(directory) = add_directory {
                dialog = dialog.set_directory(directory);
            }
            let path = if add_folder {
                dialog.pick_folder()
            } else {
                dialog.pick_file()
            };
            if let Some(path) = path {
                // Detection was explicit. Reuse the converter identity and dependency roots.
                if let Some(tool) = self.gsm_ui.installations.first() {
                    load = Some((
                        Inspect {
                            path,
                            converter: tool.converter.clone(),
                            converter_sha256: tool.converter_sha256.clone(),
                            dependency_roots: tool.shared_dependencies.clone(),
                            offset: 0,
                            limit: 20,
                            include_instance: false,
                            refresh: false,
                        },
                        None,
                    ));
                }
            }
        }
        if let Some((request, old)) = load {
            self.gsm_start_request(request, old);
        }
        let cancelled = cancel || modal.should_close();
        let mut close = cancelled;
        if apply || accept {
            let result = if self.host.context() != manager.context {
                Err("图库设置期间项目已修改，请取消后重新打开图库管理器。".into())
            } else if manager.sources == self.host.document.editor.project.gsm_libraries {
                Ok(())
            } else {
                self.host
                    .dispatch(
                        manager.context,
                        crate::application_host::HostCommand::Apply {
                            request_id: crate::storage::new_document_identity(),
                            commands: vec![crate::command::ModelCommand::SetGsmLibraries {
                                sources: manager.sources.clone(),
                            }],
                        },
                    )
                    .map(|_| ())
            };
            match result {
                Ok(()) => {
                    let new_context = self.host.context();
                    if let Some(draft) = &mut self.host.object_tool.draft {
                        if draft.context == manager.context {
                            draft.context = new_context;
                        }
                    }
                    manager.accepted_catalogue = self.gsm_ui.catalogue.clone();
                    manager.context = self.host.context();
                    close = accept;
                    self.gsm_ui.error.clear();
                }
                Err(e) => self.gsm_ui.error = e,
            }
        }
        if close {
            if cancelled {
                if let Some(job) = self.gsm_ui.cache_restore.take() {
                    job.cancelled.store(true, Ordering::Release);
                    self.gsm_ui.cache_restore_attempt = None;
                }
                self.gsm_ui.catalogue = manager.accepted_catalogue.clone();
                if let Ok(mut shared) = self.host.gsm_catalogue.lock() {
                    *shared = manager.accepted_catalogue;
                }
            }
            if let Some(c) = &self.gsm_ui.cancel {
                c.store(true, Ordering::Release);
            }
            self.gsm_ui.pending_source = None;
        } else {
            self.gsm_ui.manager = Some(manager);
        }
    }
}
