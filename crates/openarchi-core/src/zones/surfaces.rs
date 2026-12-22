//! Surface presentation for authored spaces now references the project's
//! single surface table. The legacy `Solid` variant is accepted while loading
//! old documents and migrated into a library entry before validation.
use crate::model::Shape;
use crate::surfaces::{SurfaceId, SurfaceLibrary};
use crate::{command::ModelCommand, editor::Editor, model::Element};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ZoneSurface {
    #[default]
    Inherit,
    /// A reference into `Project.surfaces`.
    Surface { id: SurfaceId },
    /// Legacy inline colour, migrated on load; never created by current UI.
    Solid { name: String, color: [u8; 3] },
}
impl ZoneSurface {
    pub fn is_inherit(&self) -> bool {
        matches!(self, Self::Inherit)
    }
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Solid { name, .. } => {
                if name.trim().is_empty() || name.len() > 256 {
                    return Err("Surface name must contain 1–256 bytes".into());
                }
            }
            Self::Surface { id } if id.0 == 0 => {
                return Err("Surface reference must be non-zero".into());
            }
            _ => {}
        }
        Ok(())
    }
    pub fn color(&self, library: &SurfaceLibrary, fallback: [f32; 3]) -> [f32; 3] {
        match self {
            Self::Inherit => fallback,
            Self::Surface { id } => library.color(*id),
            Self::Solid { color, .. } => color.map(|v| f32::from(v) / 255.),
        }
    }
}
pub fn element_color(project: &crate::model::Project, e: &Element) -> [f32; 3] {
    let fallback = project.surfaces.color(e.material);
    match &e.shape {
        Shape::Zone { spec } => spec.surface.color(&project.surfaces, fallback),
        _ => fallback,
    }
}
/// Assign distinct library surfaces on explicit request. Actual ids are
/// persisted; no per-frame randomness and no geometry/identity changes.
pub fn random_commands(
    editor: &Editor,
    ids: &[u64],
    seed: &str,
) -> Result<Vec<ModelCommand>, String> {
    use sha2::{Digest, Sha256};
    if ids.is_empty() || ids.len() > 4096 {
        return Err("Select 1–4096 spaces for surface assignment".into());
    }
    let available: Vec<SurfaceId> = editor.project.surfaces.ids().collect();
    if available.is_empty() {
        return Err("Surface library is empty".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut used = std::collections::BTreeSet::new();
    let mut commands = Vec::with_capacity(ids.len());
    for &id in ids {
        if !seen.insert(id) {
            return Err("Duplicate space in surface assignment".into());
        }
        let mut e = editor
            .project
            .elements
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .ok_or("Space is missing")?;
        let Shape::Zone { spec } = &mut e.shape else {
            return Err("Surface assignment supports spaces only".into());
        };
        let digest = Sha256::digest(format!("{seed}/{id}/{}", available.len()));
        let mut index = usize::from(digest[0]) % available.len();
        while used.contains(&available[index]) && used.len() < available.len() {
            index = (index + 1) % available.len();
        }
        let surface = available[index];
        used.insert(surface);
        spec.surface = ZoneSurface::Surface { id: surface };
        commands.push(ModelCommand::UpdateElement { element: e });
    }
    Ok(commands)
}
