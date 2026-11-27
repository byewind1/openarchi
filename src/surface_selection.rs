//! Session-only immutable resource choices. Native controls use opaque display
//! handles; the preparation boundary replaces them with real project IDs in
//! the same transaction as the element edit. Handles never enter a saved Project.
use crate::{
    command::ModelCommand,
    model::{Element, Shape},
    surfaces::{Surface, SurfaceId, SurfaceLibrary, SurfaceRef},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
};

static NEXT_HANDLE: AtomicU32 = AtomicU32::new(u32::MAX);
#[derive(Clone, Default)]
pub struct Choices(
    Arc<Mutex<BTreeMap<SurfaceId, (String, crate::gsm::surface_catalog::Candidate)>>>,
);
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Choice {
    Project { id: SurfaceId },
    Installed { candidate_id: String },
}
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Slot {
    Element,
    WallLeft,
    WallRight,
    WallEnds,
    ObjectMaterial { parameter: String },
    Zone,
    SlabEdge { index: usize },
}
impl Choices {
    pub fn admit(
        &self,
        candidate: crate::gsm::surface_catalog::Candidate,
        library: &SurfaceLibrary,
    ) -> Result<SurfaceId, String> {
        if let Some(s) = library
            .surfaces
            .iter()
            .find(|s| s.imported.as_ref() == Some(&candidate.imported))
        {
            return Ok(s.id);
        }
        let key = crate::gsm::surface_catalog::admit(&candidate)?;
        let mut choices = self.0.lock().map_err(|_| "SURFACE_CHOICES_BUSY")?;
        if let Some((id, _)) = choices.iter().find(|(_, (k, _))| k == &key) {
            return Ok(*id);
        }
        if choices.len() >= 256 {
            return Err("SURFACE_CHOICES_LIMIT".into());
        }
        let id = loop {
            let n = NEXT_HANDLE
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    (n > 0x8000_0000).then(|| n - 1)
                })
                .map_err(|_| "SURFACE_HANDLES_EXHAUSTED")?;
            let id = SurfaceId(n);
            if library.surface(id).is_none() {
                break id;
            }
        };
        choices.insert(id, (key, candidate));
        Ok(id)
    }
    pub fn choose(&self, choice: &Choice, library: &SurfaceLibrary) -> Result<SurfaceId, String> {
        match choice {
            Choice::Project { id } => library
                .surface(*id)
                .map(|_| *id)
                .ok_or("SURFACE_REFERENCE_NOT_FOUND".into()),
            Choice::Installed { candidate_id } => {
                self.admit(crate::gsm::surface_catalog::resolve(candidate_id)?, library)
            }
        }
    }
    pub fn surface(&self, id: SurfaceId) -> Option<Surface> {
        self.0.lock().ok()?.get(&id).map(|(_, c)| Surface {
            id,
            name: c.name.clone(),
            color: c.color,
            transparency: c.transparency,
            texture: None,
            imported: Some(c.imported.clone()),
        })
    }
    pub fn display_surface(&self, id: SurfaceId, library: &SurfaceLibrary) -> Option<Surface> {
        let candidate = self.surface(id)?;
        let mut surface = library
            .surfaces
            .iter()
            .find(|s| s.imported == candidate.imported)
            .cloned()
            .unwrap_or(candidate);
        surface.id = id;
        Some(surface)
    }
    pub fn contains(&self, id: SurfaceId) -> bool {
        self.0.lock().is_ok_and(|m| m.contains_key(&id))
    }
    /// For a derived preview only. Does not replace the authoritative library.
    pub fn preview_library(&self, library: &SurfaceLibrary) -> SurfaceLibrary {
        let mut result = library.clone();
        if let Ok(choices) = self.0.lock() {
            for (id, (_, c)) in choices.iter() {
                if result.surface(*id).is_none() {
                    let existing = library
                        .surfaces
                        .iter()
                        .find(|s| s.imported.as_ref() == Some(&c.imported))
                        .cloned();
                    let mut surface = existing.unwrap_or(Surface {
                        id: *id,
                        name: c.name.clone(),
                        color: c.color,
                        transparency: c.transparency,
                        texture: None,
                        imported: Some(c.imported.clone()),
                    });
                    surface.id = *id;
                    result.surfaces.push(surface);
                }
            }
        }
        result
    }
    pub fn has_command(&self, command: &ModelCommand) -> bool {
        let Ok(choices) = self.0.lock() else {
            return false;
        };
        if choices.is_empty() {
            return false;
        }
        let has = |id: SurfaceId| choices.contains_key(&id);
        let element = |e: &Element| {
            has(e.material)
                || e.wall_settings.as_ref().is_some_and(|s| {
                    [
                        &s.model.left_surface,
                        &s.model.right_surface,
                        &s.model.end_surface,
                    ]
                    .iter()
                    .any(|r| r.id().is_some_and(has))
                })
                || e.slab_contour
                    .as_ref()
                    .is_some_and(|c| c.edge_settings.iter().any(|s| s.surface.is_some_and(has)))
                || match &e.shape {
                    Shape::GsmObject { spec } => spec.material_bindings.values().any(|id| has(*id)),
                    Shape::Zone { spec } => {
                        matches!(spec.surface,crate::zones::surfaces::ZoneSurface::Surface{id} if has(id))
                    }
                    _ => false,
                }
        };
        match command {
            ModelCommand::AddElement { element: e }
            | ModelCommand::UpdateElement { element: e } => element(e),
            ModelCommand::AddElements { elements, .. } => elements.iter().any(element),
            ModelCommand::SetOptions {
                plan: Some(plan), ..
            } => has(plan.cutaway.attributes.surface),
            _ => false,
        }
    }

    pub fn resolve(
        &self,
        library: &SurfaceLibrary,
        mut commands: Vec<ModelCommand>,
    ) -> Result<Vec<ModelCommand>, String> {
        if !commands.iter().any(|c| self.has_command(c)) {
            return Ok(commands);
        }
        // Mixing a hand-authored palette replacement with unresolved resource
        // choices is ambiguous; callers must use one explicit preparation.
        if commands
            .iter()
            .any(|c| matches!(c, ModelCommand::SetSurfaces { .. }))
        {
            return Err("SURFACE_CHOICE_PALETTE_CONFLICT".into());
        }
        let choices = self.0.lock().map_err(|_| "SURFACE_CHOICES_BUSY")?;
        let mut result = library.clone();
        let mut resolved = BTreeMap::new();
        for command in &mut commands {
            visit_command(command, &mut |id| {
                if let Some((_, candidate)) = choices.get(id) {
                    if library.surface(*id).is_some() {
                        return Err("SURFACE_HANDLE_COLLISION".into());
                    }
                    let real = if let Some(real) = resolved.get(id) {
                        *real
                    } else {
                        // Preserve project-authored modifications to an already used asset.
                        let real = result
                            .surfaces
                            .iter()
                            .find(|s| s.imported.as_ref() == Some(&candidate.imported))
                            .map(|s| s.id)
                            .map(Ok)
                            .unwrap_or_else(|| candidate.add_to(&mut result))?;
                        resolved.insert(*id, real);
                        real
                    };
                    *id = real;
                }
                Ok(())
            })?;
        }
        if result != *library {
            commands.insert(0, ModelCommand::SetSurfaces { library: result });
        }
        Ok(commands)
    }
}
pub fn assign(element: &mut Element, slot: &Slot, id: SurfaceId) -> Result<(), String> {
    match slot {
        Slot::Element => element.material = id,
        Slot::WallLeft | Slot::WallRight | Slot::WallEnds => {
            if !matches!(element.shape, Shape::Wall { .. }) || element.wall_contour.is_some() {
                return Err("SURFACE_SLOT_REQUIRES_STRAIGHT_WALL".into());
            }
            let m = &mut element
                .wall_settings
                .get_or_insert_with(Default::default)
                .model;
            m.override_surfaces = true;
            *match slot {
                Slot::WallLeft => &mut m.left_surface,
                Slot::WallRight => &mut m.right_surface,
                _ => &mut m.end_surface,
            } = SurfaceRef::Id(id);
        }
        Slot::ObjectMaterial { parameter } => {
            let Shape::GsmObject { spec } = &mut element.shape else {
                return Err("SURFACE_SLOT_REQUIRES_OBJECT".into());
            };
            spec.material_bindings
                .insert(parameter.to_ascii_lowercase(), id);
            spec.evaluate()?;
        }
        Slot::Zone => {
            let Shape::Zone { spec } = &mut element.shape else {
                return Err("SURFACE_SLOT_REQUIRES_ZONE".into());
            };
            spec.surface = crate::zones::surfaces::ZoneSurface::Surface { id };
        }
        Slot::SlabEdge { index } => {
            if !matches!(element.shape, Shape::Slab { .. }) {
                return Err("SURFACE_SLOT_REQUIRES_SLAB".into());
            }
            let mut contour = crate::slab_geometry::contour(element);
            contour
                .edge_settings
                .get_mut(*index)
                .ok_or("SURFACE_EDGE_NOT_FOUND")?
                .surface = Some(id);
            element.slab_contour = Some(contour);
        }
    }
    Ok(())
}
fn visit_element(
    e: &mut Element,
    f: &mut impl FnMut(&mut SurfaceId) -> Result<(), String>,
) -> Result<(), String> {
    f(&mut e.material)?;
    if let Some(s) = &mut e.wall_settings {
        for r in [
            &mut s.model.left_surface,
            &mut s.model.right_surface,
            &mut s.model.end_surface,
        ] {
            if let SurfaceRef::Id(id) = r {
                f(id)?
            }
        }
    }
    if let Some(c) = &mut e.slab_contour {
        for edge in &mut c.edge_settings {
            if let Some(id) = &mut edge.surface {
                f(id)?
            }
        }
    }
    match &mut e.shape {
        Shape::GsmObject { spec } => {
            for id in spec.material_bindings.values_mut() {
                f(id)?
            }
        }
        Shape::Zone { spec } => {
            if let crate::zones::surfaces::ZoneSurface::Surface { id } = &mut spec.surface {
                f(id)?
            }
        }
        _ => {}
    }
    Ok(())
}
fn visit_command(
    c: &mut ModelCommand,
    f: &mut impl FnMut(&mut SurfaceId) -> Result<(), String>,
) -> Result<(), String> {
    match c {
        ModelCommand::AddElement { element } | ModelCommand::UpdateElement { element } => {
            visit_element(element, f)?
        }
        ModelCommand::AddElements { elements, .. } => {
            for e in elements {
                visit_element(e, f)?
            }
        }
        ModelCommand::SetOptions {
            plan: Some(plan), ..
        } => f(&mut plan.cutaway.attributes.surface)?,
        _ => {}
    }
    Ok(())
}
