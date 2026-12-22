//! Desktop (egui) shortcut bindings and input matching.
//!
//! The GUI-free shortcut data, reservation policy and validation live in
//! `openarchi_core::workbench::shortcuts`. This module owns only the
//! egui-typed binding table and the mapping from egui key events, so the
//! kernel never depends on eframe/egui.
use eframe::egui::{Key, Modifiers};
pub use openarchi_core::workbench::shortcuts::{
    Binding, Chord, assign, default_keys, hint, keys, overridden, validate,
};

#[derive(Clone, Copy)]
pub struct EditShortcut {
    pub command: &'static str,
    pub key: Key,
    // 1 = platform command, 2 = option/alt, 4 = shift.
    pub modifiers: u8,
    pub hint: &'static str,
}
macro_rules! binding {
    ($name:literal, $key:ident, $mods:expr, $hint:literal) => {
        EditShortcut {
            command: $name,
            key: Key::$key,
            modifiers: $mods,
            hint: $hint,
        }
    };
}
pub const EDIT_SHORTCUTS: &[EditShortcut] = &[
    binding!("Undo", Z, 1, "⌘Z"),
    binding!("Redo", Z, 3, "⌥⌘Z"),
    // Existing OpenArchi/macOS convention retained as an explicit alias.
    binding!("Redo", Z, 5, "⇧⌘Z"),
    binding!("Repeat Last Command", B, 1, "⌘B"),
    binding!("Cut", X, 1, "⌘X"),
    binding!("Copy", C, 1, "⌘C"),
    binding!("Paste", V, 1, "⌘V"),
    binding!("Select All", A, 1, "⌘A"),
    binding!("Find & Select…", F, 1, "⌘F"),
    binding!("Group", G, 1, "⌘G"),
    binding!("Ungroup", G, 3, "⌥⌘G"),
    // The installed AC29 profile uses Option; its official help also documents
    // Shift. Keep the observed profile binding and accept the documented alias.
    binding!("Ungroup", G, 5, "⇧⌘G"),
    binding!("Suspend Groups", G, 2, "⌥G"),
    binding!("Drag", D, 1, "⌘D"),
    binding!("Rotate", E, 1, "⌘E"),
    binding!("Quick Rotate Clockwise", R, 5, "⇧⌘R"),
    binding!("Quick Rotate Counter-Clockwise", R, 1, "⌘R"),
    binding!("Mirror", M, 1, "⌘M"),
    binding!("Elevate…", Num9, 1, "⌘9"),
    binding!("Drag a Copy", D, 3, "⌥⌘D"),
    binding!("Rotate a Copy", E, 3, "⌥⌘E"),
    binding!("Rotate a Copy", R, 3, "⌥⌘R"),
    binding!("Mirror a Copy", M, 3, "⌥⌘M"),
    binding!("Multiply…", U, 1, "⌘U"),
    binding!("Resize…", K, 1, "⌘K"),
    binding!("Adjust", Minus, 1, "⌘−"),
    binding!("Explode into Current View", Equals, 1, "⌘="),
    binding!("Tool Settings", T, 1, "⌘T"),
    // Reserved even though the backend is currently unavailable. Must never
    // fall through into the less-specific Tool Settings binding.
    binding!("Edit Selection Set…", T, 3, "⌥⌘T"),
    binding!("Pick Up Parameters", C, 2, "⌥C"),
    binding!("Inject Parameters", C, 3, "⌥⌘C"),
];
impl EditShortcut {
    pub fn matches(self, key: Key, mods: Modifiers) -> bool {
        self.key == key
            && mods.command == (self.modifiers & 1 != 0)
            && mods.alt == (self.modifiers & 2 != 0)
            && mods.shift == (self.modifiers & 4 != 0)
            && !(mods.ctrl && mods.mac_cmd)
            && (mods.command || (!mods.ctrl && !mods.mac_cmd))
    }
}

pub fn chord_from_event(key: Key, mods: Modifiers) -> Option<Chord> {
    if mods.ctrl && mods.mac_cmd || !mods.command && (mods.ctrl || mods.mac_cmd) {
        return None;
    }
    let chord = Chord::new(key.name(), mods.command, mods.alt, mods.shift);
    chord.validate().ok().map(|_| chord)
}

/// Compare a core chord with an egui key event using the same rules as the
/// previous in-crate `Chord::matches`.
pub fn chord_matches(chord: &Chord, key: Key, mods: Modifiers) -> bool {
    chord_from_event(key, mods).as_ref() == Some(chord)
}
