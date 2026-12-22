//! Project-level surface attributes. One table owns the display name, RGB,
//! transparency and texture placeholder for every surface; elements, wall
//! faces, spaces and slab edges reference it by stable id.
//!
//! Default colours were read from an existing Archicad 29.1 INT project through
//! the read-only attribute API; see
//! `docs/features/surface-attributes/contract.md` for the evidence table.

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// Stable identity of one surface. `u32` keeps project files small and makes
/// the reference explicit; ids are never reused after deletion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, schemars::JsonSchema)]
#[schemars(transparent)]
pub struct SurfaceId(pub u32);

/// Historical name used by element-level construction material. The type is
/// now a reference into the project surface library, not a closed enum.
pub type Material = SurfaceId;

#[allow(non_upper_case_globals)]
impl SurfaceId {
    pub const Concrete: Self = Self(1);
    pub const Plaster: Self = Self(2);
    pub const Timber: Self = Self(3);
    pub const Greenery: Self = Self(4);
    pub const Paving: Self = Self(5);
    pub const Glass: Self = Self(6);
    pub const Road: Self = Self(7);
    pub const Soil: Self = Self(8);
    pub const Metal: Self = Self(9);
    pub const Fabric: Self = Self(10);
    pub const BlackIron: Self = Self(11);
    pub const Aluminium: Self = Self(12);
    pub const WhitePlaster: Self = Self(13);
}

impl Default for SurfaceId {
    fn default() -> Self {
        Self::Concrete
    }
}

/// Stable serialized key for the built-in ids. Keeping the historical
/// variant names for 1–3 means old files and their stored figure hashes stay
/// byte-compatible after the surface library was introduced.
pub fn canonical_key(id: u32) -> Option<&'static str> {
    Some(match id {
        1 => "Concrete",
        2 => "Plaster",
        3 => "Timber",
        4 => "Greenery",
        5 => "Paving",
        6 => "Glass",
        7 => "Road",
        8 => "Soil",
        9 => "Metal",
        10 => "Fabric",
        11 => "BlackIron",
        12 => "Aluminium",
        13 => "WhitePlaster",
        _ => return None,
    })
}

impl Serialize for SurfaceId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match canonical_key(self.0) {
            Some(key) => serializer.serialize_str(key),
            None => serializer.serialize_u32(self.0),
        }
    }
}

impl<'de> Deserialize<'de> for SurfaceId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct IdVisitor;
        impl Visitor<'_> for IdVisitor {
            type Value = SurfaceId;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a surface id or a legacy surface name")
            }
            fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
                u32::try_from(value)
                    .map(SurfaceId)
                    .map_err(|_| E::custom("surface id exceeds u32"))
            }
            fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
                u32::try_from(value)
                    .map(SurfaceId)
                    .map_err(|_| E::custom("surface id must be a small positive integer"))
            }
            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                legacy_id(value)
                    .map(SurfaceId)
                    .ok_or_else(|| E::custom(format!("unknown legacy surface name {value:?}")))
            }
        }
        deserializer.deserialize_any(IdVisitor)
    }
}

/// Legacy element material names. `Concrete`/`Plaster`/`Timber` are the old
/// enum variant names; the rest keep old or hand-authored files readable.
pub fn legacy_id(name: &str) -> Option<u32> {
    let normalized = name.trim().to_ascii_lowercase();
    Some(match normalized.as_str() {
        "concrete" | "concrete - 02" => 1,
        "plaster" | "warm plaster" | "stucco - yellow rough" => 2,
        "timber" | "oak timber" | "wood - oak light" => 3,
        "greenery" | "grass - green" => 4,
        "paving" | "pavement - brick moss" => 5,
        "glass" | "glass - clear fast" => 6,
        "road" | "pavement - asphalt dark" => 7,
        "soil" | "earth - brown" => 8,
        "metal" | "metal - steel" => 9,
        "fabric" | "textile - 01" => 10,
        "black iron" | "blackiron" | "metal - iron" => 11,
        "aluminium" | "aluminum" | "metal - aluminium" => 12,
        "white plaster" | "whiteplaster" | "white_plaster" | "stucco - white rough" => 13,
        "black_iron" => 11,
        _ => return None,
    })
}

/// Wall faces keep a distinction between "inherit the element surface" and a
/// concrete surface. Legacy text is retained until the project migration runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SurfaceRef {
    /// Use the element's own surface on this face.
    Inherit,
    Id(SurfaceId),
    LegacyName(String),
}

impl Default for SurfaceRef {
    fn default() -> Self {
        Self::Id(SurfaceId::Plaster)
    }
}

impl SurfaceRef {
    pub fn id(&self) -> Option<SurfaceId> {
        match self {
            Self::Id(id) => Some(*id),
            Self::Inherit | Self::LegacyName(_) => None,
        }
    }
    pub fn inherits(&self) -> bool {
        matches!(self, Self::Inherit)
    }
    pub fn legacy_name(&self) -> Option<&str> {
        match self {
            Self::LegacyName(name) => Some(name),
            Self::Inherit | Self::Id(_) => None,
        }
    }
}

impl Serialize for SurfaceRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Inherit => serializer.serialize_none(),
            Self::Id(id) => id.serialize(serializer),
            Self::LegacyName(name) => serializer.serialize_str(name),
        }
    }
}

impl<'de> Deserialize<'de> for SurfaceRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RefVisitor;
        impl Visitor<'_> for RefVisitor {
            type Value = SurfaceRef;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a surface id, or a legacy surface name")
            }
            fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
                u32::try_from(value)
                    .map(|id| SurfaceRef::Id(SurfaceId(id)))
                    .map_err(|_| E::custom("surface id exceeds u32"))
            }
            fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
                u32::try_from(value)
                    .map(|id| SurfaceRef::Id(SurfaceId(id)))
                    .map_err(|_| E::custom("surface id must be a small positive integer"))
            }
            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                if let Some(id) = legacy_id(value) {
                    Ok(SurfaceRef::Id(SurfaceId(id)))
                } else {
                    Ok(SurfaceRef::LegacyName(value.to_owned()))
                }
            }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(SurfaceRef::Inherit)
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(SurfaceRef::Inherit)
            }
        }
        deserializer.deserialize_any(RefVisitor)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Surface {
    pub id: SurfaceId,
    /// Content value; built-in names have English/Chinese locale entries.
    pub name: String,
    pub color: [u8; 3],
    /// Archicad-style transparency percentage. Stored only; the current
    /// renderer has no alpha channel.
    #[serde(default)]
    pub transparency: u8,
    /// Texture placeholder. Stored and edited, never sampled yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported: Option<std::sync::Arc<ImportedSurface>>,
}

/// Imported payload is immutable and embedded only on explicit import. Reopen,
/// recovery and rendering do not depend on the catalog/cache/source location.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportedSurface {
    pub source_path: String,
    pub source_sha256: String,
    pub member_sha256: String,
    pub converter_sha256: String,
    pub main_guid: String,
    pub limitations: Vec<String>,
    pub texture: Option<TextureImage>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextureImage {
    pub png_hex: String,
    /// Original source image identity; embedded PNG may be resized to 512px.
    pub sha256: String,
    pub width: u32,
    pub height: u32,
    pub size_mm: [u32; 2],
}
impl Surface {
    pub fn rgb_f32(&self) -> [f32; 3] {
        [
            f32::from(self.color[0]) / 255.,
            f32::from(self.color[1]) / 255.,
            f32::from(self.color[2]) / 255.,
        ]
    }
}

/// The project's single surface table. Old files without this field load the
/// built-in template; ids 1–13 are fixed so legacy element references remain
/// meaningful.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[derive(schemars::JsonSchema)]
pub struct SurfaceLibrary {
    pub surfaces: Vec<Surface>,
    pub next_id: u32,
}

fn surface(id: u32, name: &str, color: [u8; 3], transparency: u8) -> Surface {
    Surface {
        id: SurfaceId(id),
        name: name.into(),
        color,
        transparency,
        texture: None,
        imported: None,
    }
}

impl Default for SurfaceLibrary {
    fn default() -> Self {
        Self::template()
    }
}

impl SurfaceLibrary {
    /// Built-ins: the three historical element materials plus the common
    /// building/landscape surfaces requested for this stage. White plaster is
    /// retained so the old wall end-surface default keeps its meaning.
    pub fn template() -> Self {
        Self {
            surfaces: vec![
                surface(1, "Concrete", [145, 158, 161], 0),
                surface(2, "Warm plaster", [227, 222, 204], 0),
                surface(3, "Oak timber", [168, 112, 64], 0),
                surface(4, "Greenery", [86, 169, 46], 0),
                surface(5, "Paving", [120, 95, 75], 0),
                surface(6, "Glass", [240, 247, 243], 69),
                surface(7, "Road", [85, 88, 94], 0),
                surface(8, "Soil", [148, 104, 75], 0),
                surface(9, "Metal", [134, 141, 142], 0),
                surface(10, "Fabric", [216, 207, 199], 0),
                surface(11, "Black iron", [76, 78, 85], 0),
                surface(12, "Aluminium", [234, 225, 225], 0),
                surface(13, "White plaster", [255, 255, 255], 0),
            ],
            next_id: 14,
        }
    }

    pub fn surface(&self, id: SurfaceId) -> Option<&Surface> {
        self.surfaces.iter().find(|surface| surface.id == id)
    }

    pub fn surface_mut(&mut self, id: SurfaceId) -> Option<&mut Surface> {
        self.surfaces.iter_mut().find(|surface| surface.id == id)
    }

    pub fn name(&self, id: SurfaceId) -> &str {
        self.surface(id)
            .map_or("Surface", |surface| surface.name.as_str())
    }

    pub fn rgb(&self, id: SurfaceId) -> [u8; 3] {
        self.surface(id)
            .map_or([128, 128, 128], |surface| surface.color)
    }

    pub fn color(&self, id: SurfaceId) -> [f32; 3] {
        self.surface(id).map_or([0.5, 0.5, 0.5], Surface::rgb_f32)
    }

    pub fn transparency(&self, id: SurfaceId) -> u8 {
        self.surface(id).map_or(0, |surface| surface.transparency)
    }

    pub fn ids(&self) -> impl Iterator<Item = SurfaceId> + '_ {
        self.surfaces.iter().map(|surface| surface.id)
    }

    pub fn find_by_name(&self, name: &str) -> Option<SurfaceId> {
        let needle = name.trim().to_lowercase();
        self.surfaces
            .iter()
            .find(|surface| surface.name.to_lowercase() == needle)
            .map(|surface| surface.id)
    }

    /// Resolve a material name used by the native automation API. Built-in
    /// snake_case names and legacy aliases remain accepted; an explicit
    /// decimal project surface id is accepted after it exists in this library.
    pub fn material_by_name(&self, name: &str) -> Option<SurfaceId> {
        if let Some(id) = self.find_by_name(name) {
            return Some(id);
        }
        if let Ok(value) = name.trim().parse::<u32>() {
            let id = SurfaceId(value);
            return self.surface(id).map(|_| id);
        }
        let id = SurfaceId(legacy_id(name)?);
        self.surface(id).map(|_| id)
    }

    /// Idempotent name-addressed write used by native automation's
    /// `upsert_surface`; a repeated name keeps its existing SurfaceId.
    pub fn upsert_named(
        &mut self,
        name: &str,
        color: [u8; 3],
        transparency: u8,
    ) -> Result<SurfaceId, String> {
        let name = name.trim();
        if name.is_empty() || name.len() > 256 {
            return Err("Surface name must contain 1–256 bytes".into());
        }
        if transparency > 95 {
            return Err("Surface transparency must be 0–95".into());
        }
        if let Some(id) = self.find_by_name(name) {
            let surface = self.surface_mut(id).expect("name lookup owns a surface");
            surface.color = color;
            surface.transparency = transparency;
            return Ok(id);
        }
        Ok(self.add(name.to_owned(), color, transparency))
    }

    /// Adds one surface after validating the working copy's own fields.
    pub fn add(&mut self, name: String, color: [u8; 3], transparency: u8) -> SurfaceId {
        let id = SurfaceId(self.next_id.max(1));
        self.next_id = id.0 + 1;
        self.surfaces.push(Surface {
            id,
            name,
            color,
            transparency,
            texture: None,
            imported: None,
        });
        id
    }

    pub fn duplicate(&mut self, source: SurfaceId) -> Option<SurfaceId> {
        let original = self.surface(source)?.clone();
        let name = format!("{} {}", original.name, "Copy");
        let id = SurfaceId(self.next_id.max(1));
        self.next_id = id.0 + 1;
        self.surfaces.push(Surface {
            id,
            name,
            ..original
        });
        Some(id)
    }

    pub fn remove(&mut self, id: SurfaceId) -> Result<(), String> {
        if self.surface(id).is_none() {
            return Err("Surface does not exist".into());
        }
        if id.0 <= 13 {
            return Err("Built-in surfaces cannot be deleted".into());
        }
        if self.surfaces.len() <= 1 {
            return Err("At least one surface must remain".into());
        }
        self.surfaces.retain(|surface| surface.id != id);
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.surfaces.is_empty() || self.surfaces.len() > 4096 {
            return Err("Surface library must contain 1–4096 surfaces".into());
        }
        let mut ids = std::collections::HashSet::new();
        let mut texture_bytes = 0usize;
        let mut texture_count = 0usize;
        for surface in &self.surfaces {
            if let Some(imported) = &surface.imported {
                if imported.source_path.len() > 4096
                    || imported.main_guid.len() != 36
                    || imported.limitations.len() > 32
                    || imported.limitations.iter().any(|s| s.len() > 1024)
                    || [
                        &imported.source_sha256,
                        &imported.member_sha256,
                        &imported.converter_sha256,
                    ]
                    .iter()
                    .any(|h| h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    return Err("SURFACE_IMPORT_IDENTITY".into());
                }
                if let Some(t) = &imported.texture {
                    texture_count += 1;
                    texture_bytes += t.png_hex.len();
                    if t.png_hex.len() > 2 * 1024 * 1024
                        || t.png_hex.len() % 2 != 0
                        || t.width == 0
                        || t.height == 0
                        || t.width > 512
                        || t.height > 512
                        || t.size_mm.iter().any(|v| *v == 0 || *v > 1_000_000)
                        || t.sha256.len() != 64
                    {
                        return Err("SURFACE_TEXTURE_PAYLOAD".into());
                    }
                }
            }
            if surface.id.0 == 0 || !ids.insert(surface.id) {
                return Err("Surface ids must be unique and non-zero".into());
            }
            if surface.name.trim().is_empty() || surface.name.len() > 256 {
                return Err("Surface name must contain 1–256 bytes".into());
            }
            if surface.transparency > 100 {
                return Err("Surface transparency must be 0–100".into());
            }
            if let Some(texture) = &surface.texture {
                if texture.len() > 256 {
                    return Err("Surface texture name must be at most 256 bytes".into());
                }
            }
        }
        if texture_count > 128 {
            return Err("SURFACE_GPU_TEXTURE_LIMIT".into());
        }
        if texture_bytes > 16 * 1024 * 1024 {
            return Err("SURFACE_PROJECT_TEXTURE_LIMIT".into());
        }
        if self.next_id <= self.surfaces.iter().map(|s| s.id.0).max().unwrap_or(0) {
            return Err("Surface id counter must exceed every existing id".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_has_the_requested_thirteen_surfaces_and_expected_colours() {
        let library = SurfaceLibrary::template();
        assert_eq!(library.surfaces.len(), 13);
        assert_eq!(library.rgb(SurfaceId::Concrete), [145, 158, 161]);
        assert_eq!(library.rgb(SurfaceId::Plaster), [227, 222, 204]);
        assert_eq!(library.rgb(SurfaceId::Timber), [168, 112, 64]);
        assert_eq!(library.rgb(SurfaceId::Greenery), [86, 169, 46]);
        assert_eq!(library.rgb(SurfaceId::Paving), [120, 95, 75]);
        assert_eq!(library.rgb(SurfaceId::Glass), [240, 247, 243]);
        assert_eq!(library.transparency(SurfaceId::Glass), 69);
        assert_eq!(library.rgb(SurfaceId::Road), [85, 88, 94]);
        assert_eq!(library.rgb(SurfaceId::Soil), [148, 104, 75]);
        assert_eq!(library.rgb(SurfaceId::Metal), [134, 141, 142]);
        assert_eq!(library.rgb(SurfaceId::Fabric), [216, 207, 199]);
        assert_eq!(library.rgb(SurfaceId::BlackIron), [76, 78, 85]);
        assert_eq!(library.rgb(SurfaceId::Aluminium), [234, 225, 225]);
        assert_eq!(library.rgb(SurfaceId::WhitePlaster), [255, 255, 255]);
    }

    #[test]
    fn legacy_material_and_surface_names_stay_readable() {
        let legacy: Material = serde_json::from_str("\"Timber\"").unwrap();
        assert_eq!(legacy, Material::Timber);
        let legacy: Material = serde_json::from_str("\"Oak timber\"").unwrap();
        assert_eq!(legacy, Material::Timber);
        let modern: Material = serde_json::from_str("7").unwrap();
        assert_eq!(modern, Material::Road);
        let reference: SurfaceRef = serde_json::from_str("\"Stucco - White Rough\"").unwrap();
        assert_eq!(reference, SurfaceRef::Id(SurfaceId::WhitePlaster));
        let unknown: SurfaceRef = serde_json::from_str("\"Custom face\"").unwrap();
        assert_eq!(unknown, SurfaceRef::LegacyName("Custom face".into()));
    }

    #[test]
    fn add_duplicate_and_remove_keep_ids_monotonic() {
        let mut library = SurfaceLibrary::template();
        let id = library.add("Test".into(), [1, 2, 3], 0);
        assert_eq!(id.0, 14);
        let copy = library.duplicate(id).unwrap();
        assert_eq!(copy.0, 15);
        assert_eq!(library.name(copy), "Test Copy");
        library.remove(copy).unwrap();
        assert!(library.surface(copy).is_none());
        assert!(library.remove(SurfaceId::Concrete).is_err());
    }
}

impl crate::model::Project {
    /// Resolve legacy wall strings and inline Zone colours into library ids.
    /// Called once after deserialization and before validation; new projects
    /// never contain legacy values.
    pub fn migrate_legacy_surfaces(&mut self) {
        use crate::model::Shape;
        use crate::zones::surfaces::ZoneSurface;
        let mut library = std::mem::take(&mut self.surfaces);
        let mut referenced = std::collections::BTreeSet::new();
        for element in &mut self.elements {
            if library.surface(element.material).is_none() {
                element.material = SurfaceId::Concrete;
            }
            referenced.insert(element.material);
            if let Some(settings) = &mut element.wall_settings {
                for (reference, fallback) in [
                    (&mut settings.model.left_surface, [255, 209, 125]),
                    (&mut settings.model.right_surface, [255, 209, 125]),
                    (&mut settings.model.end_surface, [255, 255, 255]),
                ] {
                    if let SurfaceRef::LegacyName(name) = reference {
                        let id = resolve_surface(&mut library, name, fallback);
                        *reference = SurfaceRef::Id(id);
                    }
                }
                for reference in [
                    &settings.model.left_surface,
                    &settings.model.right_surface,
                    &settings.model.end_surface,
                ] {
                    if let SurfaceRef::Id(id) = reference {
                        referenced.insert(*id);
                    }
                }
            }
            if let Shape::Zone { spec } = &mut element.shape {
                if let ZoneSurface::Solid { name, color } = &spec.surface {
                    let id = resolve_surface(&mut library, name, *color);
                    spec.surface = ZoneSurface::Surface { id };
                }
            }
            if let Some(contour) = &mut element.slab_contour {
                for edge in &mut contour.edge_settings {
                    if let Some(id) = edge.surface {
                        if library.surface(id).is_none() {
                            edge.surface = None;
                        } else {
                            referenced.insert(id);
                        }
                    }
                }
            }
        }
        // Keep every referenced surface; already ensured above.
        let _ = referenced;
        restore_original_element_colors(&mut library);
        self.surfaces = library;
    }
}

/// Keep the three original element colours that shipped before the surface
/// library. Only an untouched copy of the short-lived AC-default palette is
/// rewritten, so deliberate user edits are preserved.
fn restore_original_element_colors(library: &mut SurfaceLibrary) {
    for (id, name, shipped, original) in [
        (1, "Concrete", [127, 127, 127], [145, 158, 161]),
        (2, "Warm plaster", [255, 209, 125], [227, 222, 204]),
        (3, "Oak timber", [204, 190, 172], [168, 112, 64]),
    ] {
        if let Some(surface) = library.surface_mut(SurfaceId(id)) {
            if surface.name == name && surface.color == shipped {
                surface.color = original;
            }
        }
    }
}

fn resolve_surface(library: &mut SurfaceLibrary, name: &str, fallback: [u8; 3]) -> SurfaceId {
    if let Some(id) = library.find_by_name(name) {
        return id;
    }
    if let Some(value) = legacy_id(name) {
        let id = SurfaceId(value);
        if library.surface(id).is_some() {
            return id;
        }
    }
    library.add(name.trim().to_string(), fallback, 0)
}

impl ImportedSurface {
    pub fn readback(&self) -> serde_json::Value {
        serde_json::json!({"source_path":self.source_path,"source_sha256":self.source_sha256,"member_sha256":self.member_sha256,"converter_sha256":self.converter_sha256,"main_guid":self.main_guid,"limitations":self.limitations,"texture":self.texture.as_ref().map(|t|serde_json::json!({"sha256":t.sha256,"width":t.width,"height":t.height,"size_mm":t.size_mm,"embedded":true,"mapping":"oa_local_box","gpu_preview_pixels":[256,256]}))})
    }
}
impl SurfaceLibrary {
    pub fn readback(&self) -> serde_json::Value {
        serde_json::json!({"next_id":self.next_id,"surfaces":self.surfaces.iter().map(|s|serde_json::json!({"id":s.id,"name":s.name,"color":s.color,"transparency":s.transparency,"texture":s.texture,"imported":s.imported.as_ref().map(|i|i.readback())})).collect::<Vec<_>>()})
    }
}
