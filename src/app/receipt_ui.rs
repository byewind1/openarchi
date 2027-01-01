use eframe::egui::{self, Ui};
use openarchi_core::localization::UiLanguage;
use openarchi_core::receipt::{Receipt, ReceiptOperationKind};

fn compact_value(value: &Option<serde_json::Value>) -> String {
    match value {
        None => "-".into(),
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(value) => {
            let raw = serde_json::to_string(value).unwrap_or_default();
            if raw.chars().count() > 40 {
                format!("{}…", raw.chars().take(39).collect::<String>())
            } else {
                raw
            }
        }
    }
}

/// Shared receipt display used by IFC import, CAD import and proposal landing.
pub(super) fn show_receipt(ui: &mut Ui, lang: UiLanguage, receipt: &Receipt) {
    egui::CollapsingHeader::new(lang.translate("Operation receipt"))
        .default_open(true)
        .show(ui, |ui| {
            let kind = match receipt.operation_kind {
                ReceiptOperationKind::Import => lang.translate("Import receipt"),
                ReceiptOperationKind::ProposalApply => lang.translate("Proposal apply receipt"),
            };
            ui.label(format!("{}: {kind}", lang.translate("Operation")));
            if let Some(apply_id) = &receipt.apply_id {
                ui.label(format!("apply_id: {apply_id}"));
            }
            ui.label(format!(
                "{}: {}",
                lang.translate("Input digest"),
                &receipt.input_digest.chars().take(16).collect::<String>()
            ));
            ui.label(format!(
                "{}: {}",
                lang.translate("Replay fingerprint"),
                &receipt
                    .replay_fingerprint
                    .chars()
                    .take(16)
                    .collect::<String>()
            ));
            let (added, modified, removed) = receipt.affected.counts();
            ui.label(format!(
                "{}: {} {} · {} {} · {} {}",
                lang.translate("Affected elements"),
                added,
                lang.translate("Added"),
                modified,
                lang.translate("Modified"),
                removed,
                lang.translate("Removed")
            ));
            if receipt.affected.added.is_empty()
                && receipt.affected.modified.is_empty()
                && receipt.affected.removed.is_empty()
            {
                ui.label(lang.translate("No affected elements"));
            }
            for (items, label) in [
                (&receipt.affected.added, "Added"),
                (&receipt.affected.modified, "Modified"),
                (&receipt.affected.removed, "Removed"),
            ] {
                for item in items {
                    ui.label(format!(
                        "{} #{} · {}",
                        lang.translate(label),
                        item.id,
                        item.description
                    ));
                }
            }
            ui.label(format!(
                "{}: +{} / ~{} / -{}",
                lang.translate("Property changes"),
                receipt.property_diff.added,
                receipt.property_diff.modified,
                receipt.property_diff.removed
            ));
            if receipt.property_diff.changes.is_empty() {
                ui.label(lang.translate("No property changes"));
            }
            for change in receipt.property_diff.changes.iter().take(12) {
                ui.label(format!(
                    "#{} {}: {} → {}",
                    change.element_id,
                    change.field,
                    compact_value(&change.before),
                    compact_value(&change.after)
                ));
            }
            let undo = if receipt.undo_ref.in_undo_stack {
                lang.translate("Recorded")
            } else {
                lang.translate("Not recorded")
            };
            if let Some(command_id) = &receipt.undo_ref.command_id {
                ui.label(format!(
                    "{}: {undo} · {} {command_id}",
                    lang.translate("Undo"),
                    lang.translate("Command ID")
                ));
            } else {
                ui.label(format!("{}: {undo}", lang.translate("Undo")));
            }
            if let Some(loss) = &receipt.loss {
                ui.label(lang.translate("Loss"));
                ui.label(format!(
                    "  {}: {}",
                    lang.translate("Semantic usable"),
                    loss.semantic_usable
                ));
                ui.label(format!(
                    "  {}: {}",
                    lang.translate("Geometry only"),
                    loss.geometry_only
                ));
                ui.label(format!(
                    "  {}: {}",
                    lang.translate("Parameter missing"),
                    loss.parameter_missing
                ));
            } else {
                ui.label(lang.translate("No loss"));
            }
        });
}
