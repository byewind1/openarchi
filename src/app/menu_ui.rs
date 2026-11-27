//! Shared toolbar disclosure. Never depend on an arrow glyph in a UI font.
use super::*;

pub(super) fn dropdown<R>(
    ui: &mut Ui,
    label: &str,
    contents: impl FnOnce(&mut Ui) -> R,
) -> Response {
    let (response, _) = egui::containers::menu::MenuButton::from_button(
        Button::new("").min_size(vec2(24., ui.spacing().interact_size.y)),
    )
    .ui(ui, contents);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, response.enabled(), label));
    let center = response.rect.center();
    ui.painter().add(egui::Shape::line(
        vec![
            center + vec2(-4., -2.),
            center + vec2(0., 2.),
            center + vec2(4., -2.),
        ],
        Stroke::new(1.5, ui.style().interact(&response).fg_stroke.color),
    ));
    response.on_hover_text(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_and_cutaway_disclosures_keep_localized_accessible_names_and_do_not_edit() {
        use egui::accesskit::{Action, ActionRequest, TreeId};
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            for key in ["Trace Options", "3D Cutting Planes"] {
                let ctx = Context::default();
                AtelierApp::style(&ctx);
                ctx.enable_accesskit();
                let mut app = AtelierApp::from_renderer(None, "Disclosure test".into());
                app.recovery_slot = None;
                app.language = language;
                let before = app.host.document.editor.project.clone();
                let revision = app.host.document.editor.revision;
                let mut frame = |events| {
                    let mut output = ctx.run_ui(
                        RawInput {
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            CentralPanel::default().show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    app.trace_toolbar_menu(ui);
                                    app.cutaway_toolbar(ui);
                                });
                            });
                        },
                    );
                    output.textures_delta.clear();
                    output
                };
                let output = frame(vec![]);
                let id = output
                    .platform_output
                    .accesskit_update
                    .unwrap()
                    .nodes
                    .into_iter()
                    .find(|(_, n)| {
                        n.supports_action(Action::Click)
                            && n.label() == Some(language.translate(key))
                    })
                    .expect("each arrow has its own localized action name")
                    .0;
                frame(vec![Event::AccessKitActionRequest(ActionRequest {
                    action: Action::Click,
                    target_tree: TreeId::ROOT,
                    target_node: id,
                    data: None,
                })]);
                assert!(egui::Popup::is_any_open(&ctx));
                assert_eq!(app.host.document.editor.project, before);
                assert_eq!(app.host.document.editor.revision, revision);
            }
        }
    }
}
