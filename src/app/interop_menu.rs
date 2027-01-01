use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InteropAction {
    ImportIfc,
    ImportCad,
    ImportSkp,
    Preview(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct InteropMenuItem {
    pub label: &'static str,
    pub action: InteropAction,
}

pub(super) const INTEROP_IMPORT_ITEM_COUNT: usize = 3;

pub(super) const INTEROP_MENU: &[InteropMenuItem] = &[
    InteropMenuItem {
        label: "Import IFC…",
        action: InteropAction::ImportIfc,
    },
    InteropMenuItem {
        label: "Import DWG / DXF…",
        action: InteropAction::ImportCad,
    },
    InteropMenuItem {
        label: "Import SKP…",
        action: InteropAction::ImportSkp,
    },
    InteropMenuItem {
        label: "Merge…",
        action: InteropAction::Preview("Merge…"),
    },
    InteropMenuItem {
        label: "IFC Project Manager…",
        action: InteropAction::Preview("IFC Project Manager…"),
    },
    InteropMenuItem {
        label: "IFC Translators…",
        action: InteropAction::Preview("IFC Translators…"),
    },
    InteropMenuItem {
        label: "SAF Translators…",
        action: InteropAction::Preview("SAF Translators…"),
    },
    InteropMenuItem {
        label: "DXF-DWG Translation Setup…",
        action: InteropAction::Preview("DXF-DWG Translation Setup…"),
    },
    InteropMenuItem {
        label: "Classifications & Properties…",
        action: InteropAction::Preview("Classifications & Properties…"),
    },
    InteropMenuItem {
        label: "Import Point Cloud…",
        action: InteropAction::Preview("Import Point Cloud…"),
    },
    InteropMenuItem {
        label: "Place Mesh from Survey Data…",
        action: InteropAction::Preview("Place Mesh from Survey Data…"),
    },
    InteropMenuItem {
        label: "Grasshopper Connection…",
        action: InteropAction::Preview("Grasshopper Connection…"),
    },
    InteropMenuItem {
        label: "Bimplus Connection…",
        action: InteropAction::Preview("Bimplus Connection…"),
    },
];

pub(super) fn interop_labels() -> Vec<&'static str> {
    INTEROP_MENU.iter().map(|item| item.label).collect()
}

pub(super) fn interop_action_for_label(label: &str) -> Option<InteropAction> {
    INTEROP_MENU
        .iter()
        .find(|item| item.label == label)
        .map(|item| item.action)
}

impl AtelierApp {
    pub(super) fn perform_interop_import(&mut self, action: InteropAction, ctx: Option<&Context>) {
        match action {
            InteropAction::ImportIfc => self.open_ifc_import_dialog_with_context(ctx),
            InteropAction::ImportCad => self.begin_cad_import_drawing_with_context(ctx),
            InteropAction::ImportSkp => self.open_skp_import_dialog_with_context(ctx),
            InteropAction::Preview(label) => self.open_command_preview(label.to_owned()),
        }
    }

    pub(super) fn render_interop_menu(&mut self, ui: &mut Ui, language: UiLanguage, ctx: &Context) {
        for (index, item) in INTEROP_MENU.iter().enumerate() {
            if index == INTEROP_IMPORT_ITEM_COUNT {
                ui.separator();
            }
            if ui.button(language.translate(item.label)).clicked() {
                ui.close();
                self.perform_interop_import(item.action, Some(ctx));
            }
        }
    }
}
