//! Derived data only. Every read borrows the authoritative Project, fingerprints
//! its current inputs (including direct legacy edits), and returns immutable data.
//! There is no owned Project, command execution, asynchronous work, or transport.
use crate::{
    derived_geometry::{self, GeometryDiagnostic, GeometryIdentity},
    model::{Element, Project, Shape},
    wall_solid::{self, WallContext},
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(tag = "unit", content = "value", rename_all = "snake_case")]
pub enum NominalMeasure {
    AreaM2(f64),
    LengthM(f64),
}
#[derive(Clone, Debug, PartialEq)]
pub enum GeometrySource {
    VoidOpening(crate::void_opening::DerivedVoidOpening),
    WallEnd(crate::wall_end::DerivedWallEnd),
    CornerWindow(crate::corner_window::DerivedCornerWindow),
    Skylight(crate::skylight::DerivedSkylight),
    Mesh(crate::mesh_element::DerivedMesh),
    Shell(crate::shell_element::DerivedShell),
    CurtainWall(crate::curtain_wall::DerivedCurtainWall),
    Lamp(crate::lamp::DerivedLamp),
    Morph(crate::morph::DerivedMorph),
    GsmObject(crate::gsm::instance::Derived),
    Drafting(crate::drafting::DerivedDrafting),
    ConceptMass(crate::slab_geometry::DerivedSlab),
    Zone(crate::slab_geometry::DerivedSlab),
    Wall(wall_solid::DerivedWall),
    Opening(crate::opening_geometry::DerivedOpening),
    Slab(crate::slab_geometry::DerivedSlab),
    Roof(crate::roof_geometry::DerivedRoof),
    Beam(crate::beam_geometry::DerivedBeam),
    Railing(crate::railing::DerivedRailing),
    Column(crate::column_geometry::DerivedColumn),
    Stair(crate::stair_geometry::DerivedStair),
    Ramp(crate::ramp_geometry::DerivedRamp),
    Polyline(crate::polyline_geometry::DerivedPolyline),
}
impl GeometrySource {
    /// Pure derivation identity. Document context belongs to GeometryHandle.
    pub fn identity(&self) -> &GeometryIdentity {
        match self {
            Self::VoidOpening(g) => &g.identity,
            Self::WallEnd(g) => &g.identity,
            Self::CornerWindow(g) => &g.identity,
            Self::Skylight(g) => &g.identity,
            Self::Mesh(g) => &g.identity,
            Self::Shell(g) => &g.identity,
            Self::CurtainWall(g) => &g.identity,
            Self::Lamp(g) => &g.identity,
            Self::Morph(g) => &g.identity,
            Self::GsmObject(g) => &g.identity,
            Self::Wall(g) => &g.identity,
            Self::Opening(g) => &g.identity,
            Self::ConceptMass(g) | Self::Zone(g) | Self::Slab(g) => &g.identity,
            Self::Roof(g) => &g.identity,
            Self::Beam(g) => &g.identity,
            Self::Railing(g) => &g.identity,
            Self::Column(g) => &g.identity,
            Self::Stair(g) => &g.identity,
            Self::Ramp(g) => &g.identity,
            Self::Drafting(g) => &g.identity,
            Self::Polyline(g) => &g.identity,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct GeometryHandle {
    /// Actual read revision/session; an old handle is never rebound in place.
    pub identity: GeometryIdentity,
    /// Immutable pure geometry, whose inner identity has no document revision.
    pub source: Arc<GeometrySource>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct CacheStats {
    pub context_rebuilds: usize,
    pub hits: usize,
    pub source_derivations: usize,
    pub plan_hits: usize,
    pub plan_derivations: usize,
    pub cutaway_hits: usize,
    pub cutaway_derivations: usize,
    pub retained_entries: usize,
    pub invalidated_ids: Vec<u64>,
    pub read_index_us: u64,
    pub read_wall_ctx_us: u64,
    pub read_keys_us: u64,
    pub read_total_us: u64,
    pub read_snapshot_hits: u64,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DependencyIndex {
    pub story_elements: BTreeMap<u32, Vec<u64>>,
    pub host_openings: BTreeMap<u64, Vec<u64>>,
    pub wall_join_candidates: BTreeMap<u64, Vec<u64>>,
}
#[derive(Clone)]
struct PlanEntry {
    key: [u8; 32],
    result: Result<Arc<crate::column_geometry::DerivedColumnPlan>, GeometryDiagnostic>,
}
#[derive(Clone)]
struct Entry {
    key: [u8; 32],
    result: Result<Arc<GeometrySource>, GeometryDiagnostic>,
    plans: Vec<PlanEntry>,
    cutaways: Vec<CutawayEntry>,
}
#[derive(Clone)]
struct CutawayEntry {
    key: [u8; 32],
    result: Result<Arc<crate::cutaway_geometry::CutawayMesh>, GeometryDiagnostic>,
}
#[derive(Clone)]
struct ReadSnapshot {
    revision: u64,
    session: u64,
    policy: u32,
    element_len: usize,
    story_len: usize,
    layer_len: usize,
    elements: Arc<HashMap<u64, usize>>,
    openings: Arc<HashMap<u64, Vec<usize>>>,
}

#[derive(Clone)]
pub struct DerivationCache {
    enabled: bool,
    preview: bool,
    verified_generation: u64,
    session: Option<u64>,
    policy: u32,
    snapshot: Option<ReadSnapshot>,
    contexts: BTreeMap<u32, Arc<WallContext>>,
    keys: HashMap<u64, [u8; 32]>,
    entries: HashMap<u64, Entry>,
    /// Only preview forks memoize local GDL results. Placement changes still
    /// build and check the actual world snapshot. The authoritative cache does
    /// not retain this additional payload.
    local_gsm: Option<HashMap<u64, (String, Result<Arc<crate::gsm::Evaluation>, String>)>>,
    dependencies: DependencyIndex,
    stats: CacheStats,
}
impl Default for DerivationCache {
    fn default() -> Self {
        Self {
            enabled: true,
            preview: false,
            verified_generation: 0,
            session: None,
            policy: crate::precision::GEOMETRY_POLICY_VERSION,
            snapshot: None,
            contexts: BTreeMap::new(),
            keys: HashMap::new(),
            entries: HashMap::new(),
            local_gsm: None,
            dependencies: DependencyIndex::default(),
            stats: CacheStats::default(),
        }
    }
}
impl DerivationCache {
    /// Internal immutable-baseline preparation may share pure payloads with its
    /// disposable shadow Editor. Every read still verifies the actual inputs.
    pub fn fork_for_session(&self, session: u64) -> Self {
        let mut fork = self.clone();
        fork.session = Some(session);
        fork.snapshot = None;
        fork.stats = Default::default();
        fork
    }
    pub fn fork_for_preview(&self, session: u64) -> Self {
        let mut fork = self.fork_for_session(session);
        fork.preview = true;
        fork.local_gsm = Some(HashMap::new());
        fork
    }
    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled != enabled {
            self.clear();
            self.enabled = enabled;
        }
    }
    pub fn clear(&mut self) {
        self.snapshot = None;
        self.contexts.clear();
        self.keys.clear();
        self.entries.clear();
        if let Some(local) = &mut self.local_gsm {
            local.clear();
        }
        self.dependencies = Default::default();
        self.session = None;
        self.stats = Default::default();
    }
    pub fn stats(&self) -> &CacheStats {
        &self.stats
    }
    pub fn dependencies(&self) -> &DependencyIndex {
        &self.dependencies
    }
    /// Authoritative default: every read rechecks all real inputs and
    /// recomputes fingerprints, even when the revision/session are unchanged.
    /// Direct legacy edits, previews and in-place drafts are therefore visible.
    pub fn read<'a>(
        &'a mut self,
        project: &'a Project,
        revision: u64,
        session: u64,
    ) -> Result<GeometryRead<'a>, GeometryDiagnostic> {
        self.read_impl(project, revision, session, false)
    }
    /// Explicit snapshot reuse for high-frequency reads where the caller has
    /// proven the authoritative model is unchanged: no preview project and no
    /// in-place drag/draft editing `editor.project`. Never call this for a
    /// preview, commit validation, export or audit read.
    pub fn read_reusing_unchanged_snapshot<'a>(
        &'a mut self,
        project: &'a Project,
        revision: u64,
        session: u64,
    ) -> Result<GeometryRead<'a>, GeometryDiagnostic> {
        self.read_impl(project, revision, session, true)
    }
    fn read_impl<'a>(
        &'a mut self,
        project: &'a Project,
        revision: u64,
        session: u64,
        allow_snapshot_reuse: bool,
    ) -> Result<GeometryRead<'a>, GeometryDiagnostic> {
        if !self.enabled
            || self.session != Some(session)
            || self.policy != crate::precision::GEOMETRY_POLICY_VERSION
        {
            self.clear();
            self.policy = crate::precision::GEOMETRY_POLICY_VERSION;
        }
        self.session = Some(session);
        self.stats = Default::default();
        let read_started = std::time::Instant::now();
        let snapshot_matches = allow_snapshot_reuse
            && self.snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.revision == revision
                    && snapshot.session == session
                    && snapshot.policy == crate::precision::GEOMETRY_POLICY_VERSION
                    && snapshot.element_len == project.elements.len()
                    && snapshot.story_len == project.stories.len()
                    && snapshot.layer_len == project.layers.layers.len()
            });
        if snapshot_matches {
            let (elements, openings, retained_entries, preview) = {
                let snapshot = self.snapshot.as_ref().expect("snapshot matched");
                (
                    snapshot.elements.clone(),
                    snapshot.openings.clone(),
                    self.entries.len(),
                    self.preview,
                )
            };
            self.stats.retained_entries = retained_entries;
            self.stats.read_snapshot_hits = 1;
            self.stats.read_total_us = read_started.elapsed().as_micros() as u64;
            return Ok(GeometryRead {
                project,
                revision,
                session,
                cache: self,
                elements,
                openings,
                preview,
                snapshot_reused: true,
            });
        }
        self.snapshot = None;
        let index_started = std::time::Instant::now();
        let mut elements = HashMap::with_capacity(project.elements.len());
        let mut openings = HashMap::<u64, Vec<usize>>::new();
        let mut walls = BTreeMap::<u32, Vec<&Element>>::new();
        let mut dependencies = DependencyIndex::default();
        if project.elements.len() > 100_000 {
            return Err(failure(
                0,
                "INVALID_PROJECT_SIZE",
                "Project exceeds 100000 elements",
            ));
        }
        for (index, e) in project.elements.iter().enumerate() {
            if elements.insert(e.id, index).is_some() {
                return Err(failure(
                    e.id,
                    "DUPLICATE_ELEMENT_ID",
                    "Duplicate element ID",
                ));
            }
            dependencies
                .story_elements
                .entry(e.story)
                .or_default()
                .push(e.id);
            if matches!(e.shape, Shape::Wall { .. }) {
                walls.entry(e.story).or_default();
            }
            if matches!(e.shape, Shape::Wall { .. }) && e.wall_contour.is_none() {
                walls.entry(e.story).or_default().push(e);
            }
            if let Shape::Opening { host_wall, .. } = e.shape {
                openings.entry(host_wall).or_default().push(index);
                dependencies
                    .host_openings
                    .entry(host_wall)
                    .or_default()
                    .push(e.id);
            }
        }
        self.stats.read_index_us = index_started.elapsed().as_micros() as u64;
        let wall_ctx_started = std::time::Instant::now();
        let stories: HashSet<_> = walls.keys().copied().collect();
        self.contexts.retain(|story, _| stories.contains(story));
        for (story, list) in walls {
            let groups = project.layers.wall_groups(&list);
            let fingerprint = wall_solid::context_fingerprint(project, story, &list, &groups)
                .map_err(|m| failure(0, "WALL_CONTEXT_FAILED", m))?;
            if self
                .contexts
                .get(&story)
                .is_none_or(|c| c.input_fingerprint != fingerprint)
            {
                // Existing spatial solver, not a second join algorithm.
                self.contexts.insert(
                    story,
                    Arc::new(
                        wall_solid::context(project, story, None)
                            .map_err(|m| failure(0, "WALL_CONTEXT_FAILED", m))?,
                    ),
                );
                self.stats.context_rebuilds += 1;
            }
        }
        self.stats.read_wall_ctx_us = wall_ctx_started.elapsed().as_micros() as u64;
        let keys_started = std::time::Instant::now();
        let mut keys = HashMap::with_capacity(elements.len());
        for context in self.contexts.values() {
            dependencies
                .wall_join_candidates
                .extend(context.join_candidates.clone());
        }
        for e in &project.elements {
            if matches!(e.shape, Shape::Opening { .. }) {
                continue;
            }
            let base = project.elevation(e.story);
            let key = match &e.shape {
                Shape::Morph { .. } => derived_geometry::input_fingerprint(
                    &(
                        &e.shape,
                        e.story,
                        e.worksheet,
                        crate::morph::MORPH_DERIVATION_VERSION,
                    ),
                    base,
                ),
                Shape::GsmObject { spec } => derived_geometry::input_fingerprint(
                    &(
                        spec.bundle.identity(),
                        &spec.parameters,
                        &spec.material_bindings,
                        spec.random_seed,
                        crate::gsm::EVALUATOR_RULE_VERSION,
                        spec.position,
                        spec.rotation_degrees,
                        spec.bottom_offset,
                    ),
                    base,
                ),
                Shape::Drafting { spec } => {
                    // Associative dimensions must re-derive when any host wall
                    // changes, exactly like openings with their hosts.
                    let hosts: Vec<_> = match &spec.geometry {
                        crate::drafting::DraftingGeometry::Annotation { spec } => {
                            crate::annotation::associative_hosts(spec)
                        }
                        _ => None,
                    }
                    .map(|ids| {
                        ids.iter()
                            .filter_map(|id| project.elements.iter().find(|h| h.id == *id))
                            .map(|h| (h.id, &h.shape, h.wall_contour.as_ref()))
                            .collect()
                    })
                    .unwrap_or_default();
                    derived_geometry::input_fingerprint(
                        &(spec, hosts, crate::drafting::DRAFTING_DERIVATION_VERSION),
                        base,
                    )
                }
                Shape::ConceptMass { spec } => derived_geometry::input_fingerprint(spec, base),
                Shape::Zone { spec } => derived_geometry::input_fingerprint(spec, base),
                Shape::Wall { .. } => {
                    let holes: Vec<_> = openings
                        .get(&e.id)
                        .into_iter()
                        .flatten()
                        .filter_map(|index| project.elements.get(*index))
                        .map(|o| (o.id, &o.shape))
                        .collect();
                    let outline = self
                        .contexts
                        .get(&e.story)
                        .and_then(|c| c.joined_footprints.get(&e.id));
                    derived_geometry::input_fingerprint(
                        &(
                            &e.shape,
                            &e.wall_contour,
                            e.wall_settings
                                .as_ref()
                                .map(|s| (s.body_offset(e.thickness()), s.vertical_offsets())),
                            e.wall_settings.as_ref().and_then(|s| s.validate().err()),
                            outline,
                            holes,
                            wall_solid::WALL_DERIVATION_VERSION,
                        ),
                        base,
                    )
                }
                Shape::Slab { .. } => derived_geometry::input_fingerprint(
                    &(
                        &e.shape,
                        &e.slab_contour,
                        crate::slab_geometry::SLAB_DERIVATION_VERSION,
                    ),
                    base,
                ),
                Shape::Roof { .. } => derived_geometry::input_fingerprint(
                    &(&e.shape, crate::roof_geometry::ROOF_DERIVATION_VERSION),
                    base,
                ),
                Shape::VoidOpening { spec } => {
                    let host = spec
                        .host_element_id
                        .and_then(|id| project.elements.iter().find(|h| h.id == id))
                        .map(|h| (h.id, h.story, &h.shape));
                    derived_geometry::input_fingerprint(
                        &(
                            &e.shape,
                            host,
                            crate::void_opening::VOID_OPENING_DERIVATION_VERSION,
                        ),
                        base,
                    )
                }
                Shape::WallEnd { spec } => {
                    let host = spec
                        .host_wall
                        .and_then(|id| project.elements.iter().find(|h| h.id == id))
                        .map(|h| (h.id, h.story, &h.shape));
                    derived_geometry::input_fingerprint(
                        &(&e.shape, host, crate::wall_end::WALL_END_DERIVATION_VERSION),
                        base,
                    )
                }
                Shape::CornerWindow { .. } => derived_geometry::input_fingerprint(
                    &(
                        &e.shape,
                        crate::corner_window::CORNER_WINDOW_DERIVATION_VERSION,
                    ),
                    base,
                ),
                Shape::Skylight { spec } => {
                    let host = spec
                        .host_roof
                        .and_then(|id| project.elements.iter().find(|h| h.id == id))
                        .map(|h| (h.id, h.story, &h.shape));
                    derived_geometry::input_fingerprint(
                        &(&e.shape, host, crate::skylight::SKYLIGHT_DERIVATION_VERSION),
                        base,
                    )
                }
                Shape::Mesh { .. } => derived_geometry::input_fingerprint(
                    &(
                        &e.shape,
                        crate::mesh_element::MESH_ELEMENT_DERIVATION_VERSION,
                    ),
                    base,
                ),
                Shape::Shell { .. } => derived_geometry::input_fingerprint(
                    &(&e.shape, crate::shell_element::SHELL_DERIVATION_VERSION),
                    base,
                ),
                Shape::CurtainWall { .. } => derived_geometry::input_fingerprint(
                    &(
                        &e.shape,
                        crate::curtain_wall::CURTAIN_WALL_DERIVATION_VERSION,
                    ),
                    base,
                ),
                Shape::Lamp { .. } => derived_geometry::input_fingerprint(
                    &(&e.shape, crate::lamp::LAMP_DERIVATION_VERSION),
                    base,
                ),
                Shape::Railing { .. } => derived_geometry::input_fingerprint(
                    &(&e.shape, crate::railing::RAILING_DERIVATION_VERSION),
                    base,
                ),
                Shape::Beam { .. } => derived_geometry::input_fingerprint(
                    &(&e.shape, crate::beam_geometry::BEAM_DERIVATION_VERSION),
                    base,
                ),
                Shape::Column { .. } => {
                    let identity = crate::column_geometry::input_identity(e, base)?;
                    derived_geometry::input_fingerprint(
                        &(identity.input_fingerprint, identity.algorithm_version),
                        base,
                    )
                }
                Shape::Stair { .. } => derived_geometry::input_fingerprint(
                    &(&e.shape, crate::stair_geometry::STAIR_DERIVATION_VERSION),
                    base,
                ),
                Shape::Ramp { .. } => derived_geometry::input_fingerprint(
                    &(&e.shape, crate::ramp_geometry::RAMP_DERIVATION_VERSION),
                    base,
                ),
                Shape::Polyline { .. } => derived_geometry::input_fingerprint(
                    &(
                        &e.shape,
                        crate::polyline_geometry::POLYLINE_DERIVATION_VERSION,
                    ),
                    base,
                ),
                Shape::Opening { .. } => unreachable!(),
            }
            .map_err(|m| failure(e.id, "GEOMETRY_INPUT_IDENTITY", m))?;
            let key = derived_geometry::input_fingerprint(
                &(
                    e.story,
                    project.stories.iter().any(|s| s.id == e.story),
                    key,
                ),
                0.,
            )
            .map_err(|m| failure(e.id, "GEOMETRY_INPUT_IDENTITY", m))?;
            keys.insert(e.id, key);
        }
        for e in &project.elements {
            if let Shape::Opening { host_wall, .. } = e.shape {
                let key = derived_geometry::input_fingerprint(
                    &(
                        &e.shape,
                        keys.get(&host_wall),
                        e.opening_joinery,
                        crate::opening_geometry::OPENING_DERIVATION_VERSION,
                    ),
                    project.elevation(e.story),
                )
                .map_err(|m| failure(e.id, "GEOMETRY_INPUT_IDENTITY", m))?;
                let key = derived_geometry::input_fingerprint(
                    &(
                        e.story,
                        project.stories.iter().any(|s| s.id == e.story),
                        key,
                    ),
                    0.,
                )
                .map_err(|m| failure(e.id, "GEOMETRY_INPUT_IDENTITY", m))?;
                keys.insert(e.id, key);
            }
        }
        self.stats.invalidated_ids = self
            .keys
            .iter()
            .filter_map(|(id, key)| (keys.get(id) != Some(key)).then_some(*id))
            .collect();
        self.stats.invalidated_ids.sort_unstable();
        self.entries
            .retain(|id, entry| keys.get(id) == Some(&entry.key));
        self.keys = keys;
        if let Some(local) = &mut self.local_gsm {
            local.retain(|id, _| self.keys.contains_key(id));
        }
        self.dependencies = dependencies;
        self.stats.retained_entries = self.entries.len();
        self.stats.read_keys_us = keys_started.elapsed().as_micros() as u64;
        self.stats.read_total_us = read_started.elapsed().as_micros() as u64;
        self.verified_generation = self.verified_generation.wrapping_add(1);
        let elements = Arc::new(elements);
        let openings = Arc::new(openings);
        self.snapshot = Some(ReadSnapshot {
            revision,
            session,
            policy: crate::precision::GEOMETRY_POLICY_VERSION,
            element_len: project.elements.len(),
            story_len: project.stories.len(),
            layer_len: project.layers.layers.len(),
            elements: elements.clone(),
            openings: openings.clone(),
        });
        let preview = self.preview;
        Ok(GeometryRead {
            project,
            revision,
            session,
            cache: self,
            elements,
            openings,
            preview,
            snapshot_reused: false,
        })
    }
}
fn failure(id: u64, code: &str, message: impl Into<String>) -> GeometryDiagnostic {
    GeometryDiagnostic::error(id, code, "geometry", message)
}
/// A read scope owns indexes of borrowed references, never a copied model.
pub struct GeometryRead<'a> {
    project: &'a Project,
    revision: u64,
    session: u64,
    cache: &'a mut DerivationCache,
    elements: Arc<HashMap<u64, usize>>,
    openings: Arc<HashMap<u64, Vec<usize>>>,
    preview: bool,
    snapshot_reused: bool,
}
impl<'a> GeometryRead<'a> {
    /// Current document revision/session for static GPU scene identity reuse.
    pub fn input_revision(&self) -> u64 {
        self.revision
    }
    pub fn document_session_number(&self) -> u64 {
        self.session
    }
    /// Increments whenever real inputs were re-verified instead of reused.
    pub fn scene_generation(&self) -> u64 {
        self.cache.verified_generation
    }
    /// True when this read comes from a preview fork, never the authoritative model.
    pub fn is_preview(&self) -> bool {
        self.preview
    }
    pub fn snapshot_reused(&self) -> bool {
        self.snapshot_reused
    }
    /// Two derived view clips per source, invalidated with that source. Repeated
    /// hover rays and vertex-visibility rays never rebuild the same cap network.
    /// The cache owns no Project and survives neither project nor source change.
    pub fn cutaway_mesh(
        &mut self,
        id: u64,
        polygon: Option<&[crate::model::Point]>,
        range: Option<(f64, f64)>,
        planes: &[crate::cutaway::CuttingPlane],
    ) -> Result<Arc<crate::cutaway_geometry::CutawayMesh>, GeometryDiagnostic> {
        let source = self.source(id)?;
        let key = derived_geometry::input_fingerprint(&(polygon, range, planes), 0.)
            .map_err(|m| failure(id, "CUTAWAY_VIEW_IDENTITY", m))?;
        let entries = &mut self
            .cache
            .entries
            .get_mut(&id)
            .expect("source inserted")
            .cutaways;
        if let Some(entry) = entries.iter().find(|e| e.key == key) {
            self.cache.stats.cutaway_hits += 1;
            return entry.result.clone();
        }
        self.cache.stats.cutaway_derivations += 1;
        let result = source
            .source
            .cutaway_mesh(polygon, range, planes)
            .map(Arc::new);
        if entries.len() >= 2 {
            entries.remove(0);
        }
        entries.push(CutawayEntry {
            key,
            result: result.clone(),
        });
        result
    }
    pub fn project(&self) -> &'a Project {
        self.project
    }
    fn element(&self, id: u64) -> Option<&'a Element> {
        let index = *self.elements.get(&id)?;
        self.project.elements.get(index)
    }
    fn opening_elements(&self, host: u64) -> Vec<&'a Element> {
        self.openings
            .get(&host)
            .into_iter()
            .flatten()
            .filter_map(|index| self.project.elements.get(*index))
            .collect()
    }
    pub fn input_keys(&self) -> Vec<(u64, [u8; 32])> {
        self.project
            .elements
            .iter()
            .map(|e| (e.id, self.cache.keys[&e.id]))
            .collect()
    }
    pub fn matches_project(&self, p: &Project) -> bool {
        std::ptr::eq(self.project, p)
    }
    pub fn wall_context(&self, story: u32) -> Option<&WallContext> {
        self.cache.contexts.get(&story).map(Arc::as_ref)
    }
    pub fn model_includes(
        &mut self,
        id: u64,
        filter: crate::geometry::ModelViewFilter<'_>,
    ) -> Result<bool, GeometryDiagnostic> {
        if let Some(area) = filter.marquee {
            crate::geometry_validation::validate_clip_context(Some(&area.vertices), area.z_range)
                .map_err(|m| failure(id, "INVALID_VIEW_CLIP", m))?;
        }
        self.model_includes_valid_clip(id, filter)
    }
    pub fn model_includes_valid_clip(
        &mut self,
        id: u64,
        filter: crate::geometry::ModelViewFilter<'_>,
    ) -> Result<bool, GeometryDiagnostic> {
        let e = self
            .element(id)
            .ok_or_else(|| failure(id, "ELEMENT_NOT_FOUND", "Element does not exist"))?;
        if filter.story.is_some_and(|story| story != e.story)
            || !crate::view_settings::DesignOptionScope::active(
                self.project.plan_options.active_design_option,
            )
            .contains(e.design_option)
            || !self.project.layers.is_visible(e.layer.0)
            || (filter.selection_only && !filter.selected.contains(&id))
        {
            return Ok(false);
        }
        if let Shape::Opening { host_wall, .. } = e.shape {
            if self
                .element(host_wall)
                .is_none_or(|host| !self.project.layers.is_visible(host.layer.0))
            {
                return Ok(false);
            }
        }
        let Some(area) = filter.marquee else {
            return Ok(true);
        };
        if !area.includes_story(e.story) {
            return Ok(false);
        }
        let handle = self.source(id)?;
        let source = handle.source.as_ref();
        if filter.outside_marquee {
            let inside = source.fully_inside_polygon(&area.vertices)?
                && area.z_range.is_none_or(|(a, b)| {
                    source
                        .display_bounds()
                        .is_none_or(|[lo, hi]| lo.z >= a.min(b) && hi.z <= a.max(b))
                });
            Ok(!inside)
        } else {
            Ok(source.intersects_polygon(&area.vertices)?
                && area.z_range.is_none_or(|(a, b)| {
                    source
                        .display_bounds()
                        .is_some_and(|[lo, hi]| hi.z >= a.min(b) && lo.z <= a.max(b))
                }))
        }
    }
    pub fn stats(&self) -> &CacheStats {
        &self.cache.stats
    }
    pub fn batch(&mut self, ids: &[u64], plan_story: Option<u32>) -> GeometryBatch {
        let mut sources = BTreeMap::new();
        let mut columns = BTreeMap::new();
        for &id in ids {
            let source = self.source(id);
            if source
                .as_ref()
                .is_ok_and(|h| matches!(h.source.as_ref(), GeometrySource::Column(_)))
            {
                if let Some(story) = plan_story {
                    columns.insert(id, self.column_plan(id, story));
                }
            }
            sources.insert(id, source);
        }
        GeometryBatch {
            revision: self.revision,
            document_session: self.session,
            sources,
            columns,
            contexts: self.cache.contexts.clone(),
        }
    }
    pub fn column_plan(
        &mut self,
        id: u64,
        story: u32,
    ) -> Result<crate::column_geometry::DerivedColumnPlan, GeometryDiagnostic> {
        let e = self
            .element(id)
            .ok_or_else(|| failure(id, "ELEMENT_NOT_FOUND", "Column does not exist"))?;
        if !matches!(e.shape, Shape::Column { .. }) {
            return Err(failure(id, "NOT_COLUMN", "Element is not a column"));
        }
        let handle = self.source(id)?;
        let GeometrySource::Column(source) = handle.source.as_ref() else {
            return Err(failure(id, "NOT_COLUMN", "Element is not a column"));
        };
        let context = crate::column_geometry::plan_context(self.project, e, story)?;
        let key = crate::column_geometry::plan_identity(
            self.project,
            e,
            story,
            &source.identity,
            context,
        )?
        .input_fingerprint;
        let found = self.cache.entries[&id]
            .plans
            .iter()
            .position(|p| p.key == key);
        let result = if let Some(index) = found {
            self.cache.stats.plan_hits += 1;
            let entry = self.cache.entries.get_mut(&id).unwrap().plans.remove(index);
            let result = entry.result.clone();
            self.cache.entries.get_mut(&id).unwrap().plans.push(entry);
            result
        } else {
            self.cache.stats.plan_derivations += 1;
            let result =
                crate::column_geometry::derive_plan_with_source(self.project, e, story, source)
                    .map(Arc::new);
            let entries = &mut self.cache.entries.get_mut(&id).unwrap().plans;
            if entries.len() == 2 {
                entries.remove(0);
            }
            entries.push(PlanEntry {
                key,
                result: result.clone(),
            });
            result
        }?;
        let mut result = result.as_ref().clone();
        for identity in [&mut result.identity, &mut result.source_identity] {
            identity.input_revision = Some(self.revision);
            identity.document_session = Some(self.session);
        }
        Ok(result)
    }
    pub fn source(&mut self, id: u64) -> Result<GeometryHandle, GeometryDiagnostic> {
        let e = self
            .element(id)
            .ok_or_else(|| failure(id, "ELEMENT_NOT_FOUND", "Element does not exist"))?;
        let key = self.cache.keys[&id];
        let result = if let Some(entry) = self.cache.entries.get(&id) {
            self.cache.stats.hits += 1;
            entry.result.clone()
        } else {
            self.cache.stats.source_derivations += 1;
            let result = self.derive(e).map(Arc::new);
            self.cache.entries.insert(
                id,
                Entry {
                    key,
                    result: result.clone(),
                    plans: Vec::new(),
                    cutaways: Vec::new(),
                },
            );
            self.cache.stats.retained_entries = self.cache.entries.len();
            result
        }?;
        let mut identity = result.identity().clone();
        identity.input_revision = Some(self.revision);
        identity.document_session = Some(self.session);
        Ok(GeometryHandle {
            identity,
            source: result,
        })
    }
    fn derive(&mut self, e: &Element) -> Result<GeometrySource, GeometryDiagnostic> {
        if !self.project.stories.iter().any(|s| s.id == e.story) {
            return Err(failure(
                e.id,
                "GEOMETRY_STORY_MISSING",
                "Element references a missing story",
            ));
        }
        let base = self.project.elevation(e.story);
        Ok(match &e.shape {
            Shape::GsmObject { spec } => {
                if let Some(local) = &mut self.cache.local_gsm {
                    // Placement failures must not poison a local input key:
                    // moving back into range is a valid recovery without rerun.
                    spec.validate_input().map_err(|m| {
                        GeometryDiagnostic::error(e.id, "GSM_EVALUATION_FAILED", "object", m)
                    })?;
                    let key = crate::automation_journal::canonical_hash(&(
                        spec.bundle.identity(),
                        &spec.parameters,
                        &spec.material_bindings,
                        spec.random_seed,
                        crate::gsm::EVALUATOR_RULE_VERSION,
                    ))
                    .map_err(|m| failure(e.id, "GEOMETRY_INPUT_IDENTITY", m))?;
                    if local.get(&e.id).is_none_or(|(old, _)| *old != key) {
                        // One retained local result per active preview instance;
                        // bad inputs are memoized too, never retried every repaint.
                        local.insert(e.id, (key, spec.evaluate_local_geometry().map(Arc::new)));
                    }
                    let result = local[&e.id].1.clone().map_err(|m| {
                        GeometryDiagnostic::error(e.id, "GSM_EVALUATION_FAILED", "object", m)
                    })?;
                    GeometrySource::GsmObject(
                        spec.snapshot_evaluated(e.id, base, &result).map_err(|m| {
                            GeometryDiagnostic::error(e.id, "GSM_EVALUATION_FAILED", "object", m)
                        })?,
                    )
                } else {
                    GeometrySource::GsmObject(crate::gsm::instance::derive(e, base)?)
                }
            }
            Shape::Drafting { .. } => {
                GeometrySource::Drafting(crate::drafting::derive(self.project, e)?)
            }
            Shape::Wall { .. } => {
                let openings = self.opening_elements(e.id);
                GeometrySource::Wall(wall_solid::derive_from_inputs(
                    self.project,
                    e,
                    &self.cache.contexts[&e.story],
                    &openings,
                )?)
            }
            Shape::Opening { host_wall, .. } => {
                let host = self.element(*host_wall).ok_or_else(|| {
                    failure(e.id, "OPENING_HOST_MISSING", "Opening host does not exist")
                })?;
                if !matches!(host.shape, Shape::Wall { .. }) {
                    return Err(failure(
                        e.id,
                        "OPENING_HOST_MISSING",
                        "Opening host is not a wall",
                    ));
                }
                let handle = self.source(*host_wall)?;
                let GeometrySource::Wall(wall) = handle.source.as_ref() else {
                    return Err(failure(
                        e.id,
                        "OPENING_HOST_MISSING",
                        "Opening host is not a wall",
                    ));
                };
                GeometrySource::Opening(crate::opening_geometry::derive_with_host(
                    host, e, wall, base,
                )?)
            }
            Shape::ConceptMass { .. } => {
                GeometrySource::ConceptMass(crate::concept_mass::derive(e, base)?)
            }
            Shape::Zone { .. } => GeometrySource::Zone(crate::zones::derive(e, base)?),
            Shape::Slab { .. } => GeometrySource::Slab(crate::slab_geometry::derive(e, base)?),
            Shape::Roof { .. } => GeometrySource::Roof(crate::roof_geometry::derive(e, base)?),
            Shape::Beam { .. } => {
                GeometrySource::Beam(crate::beam_geometry::derive(self.project, e)?)
            }
            Shape::VoidOpening { .. } => {
                GeometrySource::VoidOpening(crate::void_opening::derive(self.project, e)?)
            }
            Shape::WallEnd { .. } => {
                GeometrySource::WallEnd(crate::wall_end::derive(self.project, e)?)
            }
            Shape::CornerWindow { .. } => {
                GeometrySource::CornerWindow(crate::corner_window::derive(self.project, e)?)
            }
            Shape::Skylight { .. } => {
                GeometrySource::Skylight(crate::skylight::derive(self.project, e)?)
            }
            Shape::Mesh { .. } => {
                GeometrySource::Mesh(crate::mesh_element::derive(self.project, e)?)
            }
            Shape::Shell { .. } => {
                GeometrySource::Shell(crate::shell_element::derive(self.project, e)?)
            }
            Shape::CurtainWall { .. } => {
                GeometrySource::CurtainWall(crate::curtain_wall::derive(self.project, e)?)
            }
            Shape::Lamp { .. } => GeometrySource::Lamp(crate::lamp::derive(self.project, e)?),
            Shape::Railing { .. } => {
                GeometrySource::Railing(crate::railing::derive(self.project, e)?)
            }
            Shape::Morph { .. } => GeometrySource::Morph(crate::morph::derive(self.project, e)?),
            Shape::Column { .. } => {
                GeometrySource::Column(crate::column_geometry::derive(self.project, e)?)
            }
            Shape::Stair { .. } => {
                GeometrySource::Stair(crate::stair_geometry::derive(self.project, e)?)
            }
            Shape::Ramp { .. } => {
                GeometrySource::Ramp(crate::ramp_geometry::derive(self.project, e)?)
            }
            Shape::Polyline { .. } => {
                GeometrySource::Polyline(crate::polyline_geometry::derive(self.project, e)?)
            }
        })
    }
}

#[derive(Debug)]
pub struct GeometryRef<'a, T> {
    pub identity: &'a GeometryIdentity,
    pub geometry: &'a T,
}
#[derive(Debug)]
pub struct OpeningRef<'a> {
    pub identity: &'a GeometryIdentity,
    pub host_identity: GeometryIdentity,
    pub geometry: &'a crate::opening_geometry::OpeningSnapshot,
}
/// An immutable, finite collection of derived handles, never a Project copy.
pub struct GeometryBatch {
    pub revision: u64,
    pub document_session: u64,
    sources: BTreeMap<u64, Result<GeometryHandle, GeometryDiagnostic>>,
    columns: BTreeMap<u64, Result<crate::column_geometry::DerivedColumnPlan, GeometryDiagnostic>>,
    contexts: BTreeMap<u32, Arc<WallContext>>,
}
impl GeometryBatch {
    pub fn failed(
        ids: &[u64],
        revision: u64,
        document_session: u64,
        error: GeometryDiagnostic,
    ) -> Self {
        Self {
            revision,
            document_session,
            sources: ids.iter().map(|&id| (id, Err(error.clone()))).collect(),
            columns: BTreeMap::new(),
            contexts: BTreeMap::new(),
        }
    }

    pub fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.sources.keys().copied()
    }
    pub fn plan_outline(&self, id: u64) -> Result<Vec<crate::model::Point>, GeometryDiagnostic> {
        if self.columns.contains_key(&id) {
            return Ok(self.column_plan(id)?.view.visible_outline());
        }
        Ok(self.source(id)?.source.plan_outer_outline()?.into_owned())
    }
    pub fn source(&self, id: u64) -> Result<&GeometryHandle, GeometryDiagnostic> {
        self.sources
            .get(&id)
            .ok_or_else(|| {
                failure(
                    id,
                    "ELEMENT_NOT_REQUESTED",
                    "Element was not requested in this read batch",
                )
            })?
            .as_ref()
            .map_err(Clone::clone)
    }
    pub fn wall(
        &self,
        id: u64,
    ) -> Result<GeometryRef<'_, wall_solid::WallSnapshot>, GeometryDiagnostic> {
        let handle = self.source(id)?;
        match handle.source.as_ref() {
            GeometrySource::Wall(g) => Ok(GeometryRef {
                identity: &handle.identity,
                geometry: &g.geometry,
            }),
            _ => Err(failure(id, "NOT_WALL", "Element is not a wall")),
        }
    }
    pub fn opening(&self, id: u64) -> Result<OpeningRef<'_>, GeometryDiagnostic> {
        let handle = self.source(id)?;
        match handle.source.as_ref() {
            GeometrySource::Opening(g) => {
                let mut host_identity = g.host_identity.clone();
                host_identity.input_revision = Some(self.revision);
                host_identity.document_session = Some(self.document_session);
                Ok(OpeningRef {
                    identity: &handle.identity,
                    host_identity,
                    geometry: &g.geometry,
                })
            }
            _ => Err(failure(id, "NOT_OPENING", "Element is not an opening")),
        }
    }
    pub fn context(&self, story: u32) -> Result<&WallContext, String> {
        self.contexts
            .get(&story)
            .map(Arc::as_ref)
            .ok_or_else(|| "Wall story context is unavailable".into())
    }
    pub fn column_plan(
        &self,
        id: u64,
    ) -> Result<&crate::column_geometry::DerivedColumnPlan, GeometryDiagnostic> {
        self.columns
            .get(&id)
            .ok_or_else(|| failure(id, "ELEMENT_NOT_REQUESTED", "Column plan was not requested"))?
            .as_ref()
            .map_err(Clone::clone)
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    use crate::{
        editor::Editor,
        model::{ArcSegment, Material, Point, Shape},
    };

    fn wall_project(end_x: f64) -> Project {
        let mut project = Project::default();
        project.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(0., 0.),
                end: Point::new(end_x, 0.),
                thickness: 0.3,
                height: 3.,
            },
        );
        project
    }

    fn wall_span(handle: &GeometryHandle) -> f64 {
        let bounds = handle.source.display_bounds().expect("wall bounds");
        bounds[1][0] - bounds[0][0]
    }

    #[test]
    fn same_revision_read_reuses_snapshot_without_reindex_or_fingerprinting() {
        let editor = Editor::new(wall_project(4.));
        let id = editor.project.elements[0].id;
        editor
            .with_geometry_read(|read| {
                assert_eq!(read.stats().read_snapshot_hits, 0);
                assert!(read.source(id).is_ok());
            })
            .unwrap();
        // The default entry never trusts a snapshot, even with the same revision.
        editor
            .with_geometry_read(|read| {
                assert_eq!(read.stats().read_snapshot_hits, 0);
                assert!(!read.snapshot_reused());
            })
            .unwrap();
        let first = editor.geometry_source(id).unwrap();
        editor
            .with_unchanged_geometry_read(|read| {
                assert_eq!(read.stats().read_snapshot_hits, 1);
                assert!(read.snapshot_reused());
                assert_eq!(read.stats().read_index_us, 0);
                assert_eq!(read.stats().read_wall_ctx_us, 0);
                assert_eq!(read.stats().read_keys_us, 0);
                let next = read.source(id).unwrap();
                assert!(Arc::ptr_eq(&first.source, &next.source));
            })
            .unwrap();
    }

    #[test]
    fn normal_revision_change_rebuilds_snapshot_and_derives_new_geometry() {
        let mut editor = Editor::new(wall_project(4.));
        let id = editor.project.elements[0].id;
        editor
            .with_geometry_read(|read| {
                assert!(read.source(id).is_ok());
            })
            .unwrap();
        editor
            .with_unchanged_geometry_read(|read| {
                assert_eq!(read.stats().read_snapshot_hits, 1);
            })
            .unwrap();
        let before = editor.project.clone();
        if let Shape::Wall { end, .. } = &mut editor.project.elements[0].shape {
            end.x = 8.;
        }
        editor.commit(before);
        let revision = editor.revision;
        editor
            .with_unchanged_geometry_read(|read| {
                assert_eq!(read.stats().read_snapshot_hits, 0);
                assert_eq!(read.input_revision(), revision);
                let handle = read.source(id).unwrap();
                assert!(wall_span(&handle) > 7.);
            })
            .unwrap();
        editor
            .with_unchanged_geometry_read(|read| {
                assert_eq!(read.stats().read_snapshot_hits, 1);
            })
            .unwrap();
    }

    #[test]
    fn highlight_selection_and_hover_changes_do_not_invalidate_snapshot() {
        let mut editor = Editor::new(wall_project(4.));
        let id = editor.project.elements[0].id;
        editor.set_selection(vec![id]);
        editor
            .with_unchanged_geometry_read(|read| {
                assert_eq!(read.stats().read_snapshot_hits, 0);
            })
            .unwrap();
        editor.set_selection(Vec::new());
        editor
            .with_unchanged_geometry_read(|read| {
                assert_eq!(read.stats().read_snapshot_hits, 1);
            })
            .unwrap();
        assert_eq!(editor.revision, 0);
    }

    #[test]
    fn element_count_change_invalidates_even_without_revision_change() {
        let mut editor = Editor::new(wall_project(4.));
        editor
            .with_unchanged_geometry_read(|read| assert_eq!(read.stats().read_snapshot_hits, 0))
            .unwrap();
        editor
            .with_unchanged_geometry_read(|read| assert_eq!(read.stats().read_snapshot_hits, 1))
            .unwrap();
        editor.project.add(
            0,
            Material::Timber,
            Shape::Wall {
                start: Point::new(0., 5.),
                end: Point::new(4., 5.),
                thickness: 0.3,
                height: 3.,
            },
        );
        editor
            .with_unchanged_geometry_read(|read| {
                assert_eq!(read.stats().read_snapshot_hits, 0);
                assert_eq!(read.input_keys().len(), 2);
            })
            .unwrap();
    }

    #[test]
    fn preview_reads_distinct_projects_with_the_same_revision() {
        let editor = Editor::new(wall_project(4.));
        let id = editor.project.elements[0].id;
        let mut six = editor.project.clone();
        if let Shape::Wall { end, .. } = &mut six.elements[0].shape {
            end.x = 6.;
        }
        let mut eight = editor.project.clone();
        if let Shape::Wall { end, .. } = &mut eight.elements[0].shape {
            end.x = 8.;
        }
        let span_six = editor
            .with_preview_geometry_read(&six, |read| wall_span(&read.source(id).unwrap()))
            .unwrap();
        let span_eight = editor
            .with_preview_geometry_read(&eight, |read| wall_span(&read.source(id).unwrap()))
            .unwrap();
        assert!(span_six > 5.5 && span_six < 6.5, "{span_six}");
        assert!(span_eight > 7.5 && span_eight < 8.5, "{span_eight}");
        assert_eq!(editor.revision, 0);
    }

    #[test]
    fn in_place_edit_without_revision_is_read_from_the_current_project() {
        let mut editor = Editor::new(wall_project(4.));
        let id = editor.project.elements[0].id;
        editor
            .with_geometry_read(|read| {
                assert!(wall_span(&read.source(id).unwrap()) > 3.5);
            })
            .unwrap();
        if let Shape::Wall { end, .. } = &mut editor.project.elements[0].shape {
            end.x = 8.;
        }
        let revision = editor.revision;
        editor
            .with_geometry_read(|read| {
                assert_eq!(read.input_revision(), revision);
                assert_eq!(read.stats().read_snapshot_hits, 0);
                assert!(wall_span(&read.source(id).unwrap()) > 7.5);
            })
            .unwrap();
    }

    #[test]
    fn commit_checked_rejects_invalid_derivation_after_a_warmed_cache() {
        let mut project = Project::default();
        project.add(
            0,
            Material::Concrete,
            Shape::Morph {
                spec: Default::default(),
            },
        );
        let id = project.elements[0].id;
        let mut cached = Editor::new(project.clone());
        let mut uncached = Editor::new(project);
        uncached.set_source_cache_enabled(false);
        for editor in [&mut cached, &mut uncached] {
            editor
                .with_geometry_read(|read| {
                    assert!(read.source(id).is_ok());
                })
                .unwrap();
        }
        let before = cached.project.clone();
        for editor in [&mut cached, &mut uncached] {
            if let Shape::Morph { spec } = &mut editor.project.elements[0].shape {
                // Duplicate vertex: passes cheap input admission, fails shell derivation.
                spec.vertices[1] = spec.vertices[0];
            }
            assert!(
                editor.project.validate_input_diagnostic().is_ok(),
                "basic input gate must still accept this candidate: {:?}",
                editor.project.validate_input_diagnostic().err()
            );
            assert!(!editor.commit_checked(before.clone()));
            assert_eq!(editor.project, before);
        }
        assert_eq!(cached.status, uncached.status);
    }
}
