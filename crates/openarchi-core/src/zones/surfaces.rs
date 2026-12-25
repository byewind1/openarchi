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
/// Architectural pastel fallback palette for custom zone purposes, inspired by
/// Archicad Zone Categories so rooms stay clearly distinguishable without
/// colliding with concrete/stone/timber structural materials.
const FALLBACK_CATEGORY_PALETTE: [[f32; 3]; 12] = [
    [0.32, 0.62, 0.84],
    [0.88, 0.62, 0.30],
    [0.84, 0.45, 0.38],
    [0.62, 0.52, 0.82],
    [0.24, 0.70, 0.72],
    [0.44, 0.72, 0.48],
    [0.82, 0.72, 0.34],
    [0.40, 0.76, 0.60],
    [0.78, 0.52, 0.70],
    [0.48, 0.68, 0.84],
    [0.76, 0.64, 0.44],
    [0.54, 0.62, 0.76],
];

/// Map a Zone's semantic `purpose` (English or Chinese) to a crisp, low-glare
/// architectural category colour shared by 2D floor plans and 3D volumes.
pub fn zone_category_color(purpose: &str) -> [f32; 3] {
    let key = purpose.trim().to_lowercase();
    if key.contains("living")
        || key.contains("lounge")
        || key.contains("起居")
        || key.contains("客厅")
    {
        [0.30, 0.62, 0.86]
    } else if key.contains("dining") || key.contains("餐厅") {
        [0.90, 0.64, 0.28]
    } else if key.contains("kitchen") || key.contains("厨房") {
        [0.86, 0.44, 0.36]
    } else if key.contains("bedroom")
        || key.contains("master")
        || key.contains("suite")
        || key.contains("卧")
    {
        [0.64, 0.52, 0.84]
    } else if key.contains("bath")
        || key.contains("wc")
        || key.contains("toilet")
        || key.contains("restroom")
        || key.contains("卫")
        || key.contains("浴")
    {
        [0.22, 0.72, 0.74]
    } else if key.contains("study")
        || key.contains("office")
        || key.contains("work")
        || key.contains("书房")
        || key.contains("办公")
    {
        [0.42, 0.72, 0.48]
    } else if key.contains("gallery")
        || key.contains("corridor")
        || key.contains("hall")
        || key.contains("entry")
        || key.contains("foyer")
        || key.contains("circulation")
        || key.contains("走廊")
        || key.contains("门厅")
        || key.contains("交通")
        || key.contains("画廊")
    {
        [0.84, 0.74, 0.34]
    } else if key.contains("terrace")
        || key.contains("balcony")
        || key.contains("deck")
        || key.contains("patio")
        || key.contains("porch")
        || key.contains("courtyard")
        || key.contains("露台")
        || key.contains("阳台")
        || key.contains("庭院")
    {
        [0.38, 0.76, 0.58]
    } else if key.contains("storage")
        || key.contains("utility")
        || key.contains("service")
        || key.contains("mech")
        || key.contains("储藏")
        || key.contains("设备")
    {
        [0.58, 0.64, 0.72]
    } else {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(key.as_bytes());
        FALLBACK_CATEGORY_PALETTE[usize::from(digest[0]) % FALLBACK_CATEGORY_PALETTE.len()]
    }
}

/// Shared 2D/3D Zone display colour: explicit `ZoneSurface::Surface` or legacy
/// `Solid` overrides win; default `Inherit` uses the semantic category colour
/// instead of structural concrete/stone material colours.
pub fn zone_display_color(project: &crate::model::Project, e: &Element) -> [f32; 3] {
    match &e.shape {
        Shape::Zone { spec } => match &spec.surface {
            ZoneSurface::Surface { id } => project.surfaces.color(*id),
            ZoneSurface::Solid { color, .. } => color.map(|v| f32::from(v) / 255.),
            ZoneSurface::Inherit => zone_category_color(&spec.purpose),
        },
        _ => element_color(project, e),
    }
}

pub fn element_color(project: &crate::model::Project, e: &Element) -> [f32; 3] {
    let fallback = project.surfaces.color(e.material);
    match &e.shape {
        Shape::Zone { spec } => spec.surface.color(&project.surfaces, fallback),
        _ => fallback,
    }
}

/// Reset explicit surface overrides on Zones back to `ZoneSurface::Inherit` so
/// they display using the shared semantic category palette.
pub fn reset_to_category_commands(
    editor: &Editor,
    ids: &[u64],
) -> Result<Vec<ModelCommand>, String> {
    if ids.is_empty() || ids.len() > 4096 {
        return Err("Select 1–4096 spaces for surface assignment".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut commands = Vec::new();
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
        if !spec.surface.is_inherit() {
            spec.surface = ZoneSurface::Inherit;
            commands.push(ModelCommand::UpdateElement { element: e });
        }
    }
    if commands.is_empty() {
        return Err("Spaces already use category colors".into());
    }
    Ok(commands)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Material, Point, Project};
    use crate::zones::ZoneSpec;

    fn zone_with(purpose: &str, surface: ZoneSurface) -> Element {
        let mut project = Project::default();
        let id = project.add(
            0,
            Material::Concrete,
            Shape::Zone {
                spec: ZoneSpec {
                    surface,
                    purpose: purpose.into(),
                    outline: vec![
                        Point::new(0., 0.),
                        Point::new(4., 0.),
                        Point::new(4., 3.),
                        Point::new(0., 3.),
                    ],
                    holes: vec![],
                    height: 3.,
                    bottom_offset: 0.,
                    label_position: None,
                },
            },
        );
        project.elements.into_iter().find(|e| e.id == id).unwrap()
    }

    #[test]
    fn category_palette_distinguishes_common_purposes_and_respects_overrides() {
        let purposes = [
            "living", "dining", "kitchen", "bedroom", "bathroom", "study", "gallery", "terrace",
        ];
        let colors: std::collections::BTreeSet<_> = purposes
            .iter()
            .map(|p| zone_category_color(p).map(|c| (c * 1000.) as i32))
            .collect();
        assert_eq!(colors.len(), purposes.len());
        assert_eq!(zone_category_color("起居室"), zone_category_color("living"));
        assert_eq!(zone_category_color("露台"), zone_category_color("terrace"));

        let mut project = Project::default();
        let living = zone_with("living", ZoneSurface::Inherit);
        assert_eq!(
            zone_display_color(&project, &living),
            zone_category_color("living")
        );
        let override_el = zone_with(
            "living",
            ZoneSurface::Surface {
                id: Material::Metal,
            },
        );
        assert_eq!(
            zone_display_color(&project, &override_el),
            project.surfaces.color(Material::Metal)
        );
        let id = override_el.id;
        project.elements.push(override_el);
        let editor = Editor::new(project);
        let cmds = reset_to_category_commands(&editor, &[id]).unwrap();
        assert_eq!(cmds.len(), 1);
        let ModelCommand::UpdateElement { element } = &cmds[0] else {
            panic!("expected UpdateElement");
        };
        let Shape::Zone { spec } = &element.shape else {
            panic!("expected Zone");
        };
        assert!(spec.surface.is_inherit());
    }
}
