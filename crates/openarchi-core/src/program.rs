//! Functional requirements with immutable source baselines; independent of drawing worksheets.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
pub mod workbook;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AreaUnit {
    SquareMetre,
    SquareFoot,
}
impl AreaUnit {
    pub fn square_metres(self) -> f64 {
        match self {
            Self::SquareMetre => 1.,
            Self::SquareFoot => 0.09290304,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AreaBasis {
    RowTotal,
    PerUnit,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub sheet: String,
    pub first_row: u32,
    pub last_row: u32,
    pub key_column: u16,
    pub label_column: u16,
    pub area_column: Option<u16>,
    pub quantity_column: Option<u16>,
    #[serde(default)]
    pub scope_column: Option<u16>,
    #[serde(default)]
    pub note_column: Option<u16>,
    pub area_unit: AreaUnit,
    pub area_basis: AreaBasis,
}
impl Mapping {
    pub fn validate(&self) -> Result<(), String> {
        if self.sheet.trim().is_empty()
            || self.sheet.len() > 256
            || self.first_row == 0
            || self.last_row < self.first_row
            || self.last_row > 1_048_576
            || self.last_row - self.first_row >= 10000
        {
            return Err("Choose a named sheet and at most 10000 consecutive rows".into());
        }
        for c in [
            Some(self.key_column),
            Some(self.label_column),
            self.area_column,
            self.quantity_column,
            self.scope_column,
            self.note_column,
        ]
        .into_iter()
        .flatten()
        {
            if c == 0 || c > 16384 {
                return Err("Invalid program column".into());
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum Area {
    Known { m2: f64 },
    Unknown { reason: String },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Values {
    pub label: String,
    pub scope: String,
    pub note: String,
    pub quantity: u32,
    pub area: Area,
}
impl Values {
    pub fn validate(&self) -> Result<(), String> {
        if self.scope.trim().is_empty()
            || self.scope.len() > 256
            || self.note.len() > 4096
            || self.label.trim().is_empty()
            || self.label.len() > 1024
            || self.quantity == 0
            || self.quantity > 1_000_000
        {
            return Err("Program name or quantity is invalid".into());
        }
        match &self.area {
            Area::Known { m2 } if !m2.is_finite() || *m2 < 0. || *m2 > 1e9 => {
                Err("Program area is invalid".into())
            }
            Area::Unknown { reason } if reason.trim().is_empty() || reason.len() > 4096 => {
                Err("Explain the unknown program area".into())
            }
            _ => Ok(()),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub key: String,
    pub source_row: u32,
    pub values: Values,
    pub imported: Values,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgramSheet {
    pub id: String,
    pub name: String,
    pub source_sha256: String,
    pub mapping: Mapping,
    pub rows: Vec<Requirement>,
    pub blank_rows: Vec<u32>,
}
impl ProgramSheet {
    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty()
            || self.id.len() > 256
            || self.name.trim().is_empty()
            || self.name.len() > 256
            || !crate::storage::valid_document_identity(&self.source_sha256)
            || self.rows.is_empty()
            || self.rows.len() > 10000
        {
            return Err("Invalid program sheet identity or size".into());
        }
        self.mapping.validate()?;
        let mut keys = BTreeSet::new();
        let mut rows = BTreeSet::new();
        for row in &self.rows {
            if row.key.trim().is_empty()
                || row.key.len() > 256
                || !keys.insert(&row.key)
                || row.source_row < self.mapping.first_row
                || row.source_row > self.mapping.last_row
                || !rows.insert(row.source_row)
            {
                return Err("Invalid or duplicate requirement key or source row".into());
            }
            row.values.validate()?;
            row.imported.validate()?;
        }
        for row in &self.blank_rows {
            if *row < self.mapping.first_row || *row > self.mapping.last_row || !rows.insert(*row) {
                return Err("Invalid blank program row".into());
            }
        }
        if rows.len() != (self.mapping.last_row - self.mapping.first_row + 1) as usize {
            return Err("Every mapped source row must be accounted for".into());
        }
        Ok(())
    }
    pub fn user_modified(&self) -> bool {
        self.rows.iter().any(|r| r.values != r.imported)
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Program {
    pub sheets: Vec<ProgramSheet>,
}
impl Program {
    pub fn is_empty(&self) -> bool {
        self.sheets.is_empty()
    }
    pub fn validate(&self) -> Result<(), String> {
        let mut ids = BTreeSet::new();
        if self.sheets.len() > 100 {
            return Err("Program exceeds 100 sheets".into());
        }
        for sheet in &self.sheets {
            sheet.validate()?;
            if !ids.insert(&sheet.id) {
                return Err("Duplicate program sheet identity".into());
            }
        }
        Ok(())
    }
    pub fn summary(&self) -> serde_json::Value {
        let mut known = 0.;
        let mut unknown = 0;
        let mut rows = 0;
        let mut by_scope: std::collections::BTreeMap<String, f64> = Default::default();
        for s in &self.sheets {
            for r in &s.rows {
                rows += 1;
                match r.values.area {
                    Area::Known { m2 } => {
                        known += m2;
                        *by_scope.entry(r.values.scope.clone()).or_default() += m2;
                    }
                    Area::Unknown { .. } => unknown += 1,
                }
            }
        }
        serde_json::json!({"requirement_rows":rows,"known_area_m2":known,"known_area_by_scope_m2":by_scope,"unknown_area_rows":unknown,"all_areas_known":unknown==0,"approval":"unverified declarations; not statutory area"})
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportProposal {
    pub sheet: ProgramSheet,
    pub expected_previous: Option<ProgramSheet>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProgramEdit {
    Import {
        proposal: ImportProposal,
    },
    UpdateRow {
        sheet_id: String,
        key: String,
        expected: Values,
        values: Values,
    },
    RemoveSheet {
        expected: ProgramSheet,
    },
}
pub fn apply(program: &Program, edit: &ProgramEdit) -> Result<Program, String> {
    let mut next = program.clone();
    match edit {
        ProgramEdit::Import { proposal } => {
            proposal.sheet.validate()?;
            if proposal.sheet.user_modified() {
                return Err("Import must retain exact source values".into());
            }
            let index = next.sheets.iter().position(|s| s.id == proposal.sheet.id);
            if index.map(|i| &next.sheets[i]) != proposal.expected_previous.as_ref() {
                return Err("Program changed after preview".into());
            }
            if let Some(i) = index {
                let old = &next.sheets[i];
                if old.user_modified() {
                    return Err("Reimport refused: program contains user edits".into());
                }
                let next_keys = proposal
                    .sheet
                    .rows
                    .iter()
                    .map(|r| r.key.as_str())
                    .collect::<BTreeSet<_>>();
                if old.rows.iter().any(|r| !next_keys.contains(r.key.as_str())) {
                    return Err(
                        "Reimport would remove requirements; review the missing keys".into(),
                    );
                }
                next.sheets[i] = proposal.sheet.clone();
            } else {
                next.sheets.push(proposal.sheet.clone());
            }
        }
        ProgramEdit::UpdateRow {
            sheet_id,
            key,
            expected,
            values,
        } => {
            values.validate()?;
            let row = next
                .sheets
                .iter_mut()
                .find(|s| &s.id == sheet_id)
                .and_then(|s| s.rows.iter_mut().find(|r| &r.key == key))
                .ok_or("Requirement no longer exists")?;
            if &row.values != expected {
                return Err("Requirement changed after editing began".into());
            }
            row.values = values.clone();
        }
        ProgramEdit::RemoveSheet { expected } => {
            let i = next
                .sheets
                .iter()
                .position(|s| s.id == expected.id)
                .ok_or("Program sheet no longer exists")?;
            if &next.sheets[i] != expected {
                return Err("Program changed after preview".into());
            }
            next.sheets.remove(i);
        }
    }
    next.validate()?;
    Ok(next)
}

// ---------------------------------------------------------------------------
// OADP Phase 1A: strongly-typed architectural ProgramGraph (design intent).
// Persisted inside `Project` via `ProjectStorage` (never a loose sidecar file).
// ---------------------------------------------------------------------------

fn default_area_tolerance_pct() -> f64 {
    15.0
}

fn valid_orientation(value: &str) -> bool {
    matches!(value, "N" | "S" | "E" | "W" | "NE" | "NW" | "SE" | "SW")
}

/// Story target for a program space: either a specific story id or `"all"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoryScope {
    Story(u32),
    All,
}

impl Default for StoryScope {
    fn default() -> Self {
        Self::Story(0)
    }
}

impl Serialize for StoryScope {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Story(id) => serializer.serialize_u32(*id),
            Self::All => serializer.serialize_str("all"),
        }
    }
}

impl<'de> Deserialize<'de> for StoryScope {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        match value {
            serde_json::Value::Number(num) => num
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .map(Self::Story)
                .ok_or_else(|| serde::de::Error::custom("story must be a non-negative u32")),
            serde_json::Value::String(s) if s == "all" => Ok(Self::All),
            _ => Err(serde::de::Error::custom("story must be a u32 or \"all\"")),
        }
    }
}

impl JsonSchema for StoryScope {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "StoryScope".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "oneOf": [
                {"type": "integer", "minimum": 0},
                {"const": "all"}
            ]
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DaylightRequirement {
    Required,
    Preferred,
    #[default]
    Optional,
    None,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgramSpace {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub story: StoryScope,
    pub category: String,
    pub area_target_m2: f64,
    #[serde(default = "default_area_tolerance_pct")]
    pub area_tolerance_pct: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_width_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_aspect_ratio: Option<f64>,
    #[serde(default)]
    pub daylight: DaylightRequirement,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preferred_orientation: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ceiling_min_m: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    Adjacent,
    Separated,
    Flow,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgramRelation {
    pub from: String,
    pub to: String,
    #[serde(rename = "type")]
    pub kind: RelationKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_walk_m: Option<f64>,
    #[serde(default)]
    pub required: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgramZoningBudget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_total_area_m2: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_far: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_coverage: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circulation_allowance_pct: Option<f64>,
}

/// Quantitative failure returned when a `ProgramGraph` contradicts itself or
/// exceeds declared zoning area limits.
#[derive(Clone, Debug, PartialEq)]
pub struct ProgramValidationError {
    pub code: &'static str,
    pub message: String,
    pub constraint: &'static str,
    pub entities: Vec<String>,
    pub measured: Option<String>,
    pub limit: Option<String>,
    pub suggested_fix: String,
}

/// Quantitative summary produced by [`ProgramGraph::validate_consistency`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProgramConsistencySummary {
    pub space_count: usize,
    pub relation_count: usize,
    pub target_area_sum_m2: f64,
    pub circulation_allowance_pct: f64,
    pub effective_gross_demand_m2: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area_limit_m2: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area_surplus_m2: Option<f64>,
}

/// Structural system intent declared inside `ProgramGraph`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StructuralSystem {
    Frame,
    ShearWall,
    Hybrid,
    Timber,
    Steel,
}

/// Optional structural grid and span design intent persisted with `ProgramGraph`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StructuralIntent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<StructuralSystem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_module_x_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_module_y_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_span_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cantilever_m: Option<f64>,
}

impl StructuralIntent {
    pub fn is_empty(&self) -> bool {
        self.system.is_none()
            && self.grid_module_x_m.is_none()
            && self.grid_module_y_m.is_none()
            && self.max_span_m.is_none()
            && self.max_cantilever_m.is_none()
    }

    pub fn validate(&self) -> Result<(), ProgramValidationError> {
        let check = |name: &str,
                     value: Option<f64>,
                     lo: f64,
                     hi: f64,
                     example: &str|
         -> Result<(), ProgramValidationError> {
            if let Some(v) = value
                && (!v.is_finite() || v <= lo || v > hi)
            {
                return Err(ProgramValidationError {
                    code: "PROGRAM_STRUCTURAL_INTENT_INVALID",
                    message: format!(
                        "structural_intent.{name}={v} must be finite and within ({lo}, {hi}]"
                    ),
                    constraint: "structural_intent finite range",
                    entities: vec![format!("structural_intent.{name}")],
                    measured: Some(format!("{v:.2}m")),
                    limit: Some(format!("({lo}, {hi}]m")),
                    suggested_fix: format!(
                        "Set structural_intent.{name} to a realistic value such as {example}"
                    ),
                });
            }
            Ok(())
        };
        check("grid_module_x_m", self.grid_module_x_m, 0.5, 100.0, "8.4")?;
        check("grid_module_y_m", self.grid_module_y_m, 0.5, 100.0, "8.4")?;
        check("max_span_m", self.max_span_m, 0.5, 200.0, "9.0")?;
        check("max_cantilever_m", self.max_cantilever_m, 0.0, 50.0, "3.0")?;
        if let (Some(span), Some(cant)) = (self.max_span_m, self.max_cantilever_m)
            && cant > span
        {
            return Err(ProgramValidationError {
                code: "PROGRAM_STRUCTURAL_INTENT_INVALID",
                message: format!(
                    "structural_intent.max_cantilever_m={cant:.2}m exceeds max_span_m={span:.2}m"
                ),
                constraint: "max_cantilever_m <= max_span_m",
                entities: vec![
                    "structural_intent.max_cantilever_m".into(),
                    "structural_intent.max_span_m".into(),
                ],
                measured: Some(format!("{cant:.2}m")),
                limit: Some(format!("<= {span:.2}m")),
                suggested_fix: format!(
                    "Lower max_cantilever_m to <= {span:.2}m or increase max_span_m"
                ),
            });
        }
        Ok(())
    }
}

/// Architectural program topology persisted inside `Project`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgramGraph {
    #[serde(default)]
    pub spaces: Vec<ProgramSpace>,
    #[serde(default)]
    pub relations: Vec<ProgramRelation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoning_limits: Option<ProgramZoningBudget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structural_intent: Option<StructuralIntent>,
}

impl ProgramGraph {
    pub fn is_empty(&self) -> bool {
        self.spaces.is_empty()
            && self.relations.is_empty()
            && self.zoning_limits.is_none()
            && self
                .structural_intent
                .as_ref()
                .is_none_or(StructuralIntent::is_empty)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.validate_consistency(0, None)
            .map(|_| ())
            .map_err(|err| format!("{} [{}] fix: {}", err.message, err.code, err.suggested_fix))
    }

    /// Run structural + quantitative consistency validation against optional
    /// story count and site area.
    pub fn validate_consistency(
        &self,
        story_count: usize,
        site_area_m2: Option<f64>,
    ) -> Result<ProgramConsistencySummary, ProgramValidationError> {
        if self.spaces.len() > 256 {
            return Err(ProgramValidationError {
                code: "PROGRAM_GRAPH_TOO_LARGE",
                message: format!("ProgramGraph has {} spaces (limit 256)", self.spaces.len()),
                constraint: "spaces.len <= 256",
                entities: vec![],
                measured: Some(self.spaces.len().to_string()),
                limit: Some("256".into()),
                suggested_fix: "Group small repeating rooms or split into fewer program spaces"
                    .into(),
            });
        }
        if self.relations.len() > 1024 {
            return Err(ProgramValidationError {
                code: "PROGRAM_GRAPH_TOO_LARGE",
                message: format!(
                    "ProgramGraph has {} relations (limit 1024)",
                    self.relations.len()
                ),
                constraint: "relations.len <= 1024",
                entities: vec![],
                measured: Some(self.relations.len().to_string()),
                limit: Some("1024".into()),
                suggested_fix: "Keep only essential adjacency, separation, and flow relations"
                    .into(),
            });
        }

        let mut seen_keys: BTreeSet<String> = BTreeSet::new();
        let mut total_target_area = 0.0_f64;
        let multiplier_all = story_count.max(1) as f64;

        for space in &self.spaces {
            let key = crate::governance::validate_semantic_key(&space.key).map_err(|e| {
                ProgramValidationError {
                    code: "PROGRAM_SPACE_KEY_INVALID",
                    message: e.message,
                    constraint: "space.key format",
                    entities: vec![space.key.clone()],
                    measured: None,
                    limit: Some("1-96 ASCII [A-Za-z0-9_.:/-]".into()),
                    suggested_fix: e.fix_hint,
                }
            })?;
            if !seen_keys.insert(key.clone()) {
                return Err(ProgramValidationError {
                    code: "PROGRAM_DUPLICATE_SPACE_KEY",
                    message: format!("Duplicate program space key {key:?}"),
                    constraint: "unique space.key",
                    entities: vec![key.clone()],
                    measured: None,
                    limit: Some("1".into()),
                    suggested_fix: format!("Rename or merge the duplicate entries for {key:?}"),
                });
            }
            if space.label.trim().is_empty() || space.label.len() > 256 {
                return Err(ProgramValidationError {
                    code: "PROGRAM_SPACE_INVALID",
                    message: format!("Space {key:?} must have a non-empty label (<=256 bytes)"),
                    constraint: "1 <= label.len <= 256",
                    entities: vec![key],
                    measured: Some(space.label.len().to_string()),
                    limit: Some("1..=256".into()),
                    suggested_fix: "Provide a concise human-readable room label".into(),
                });
            }
            if space.category.trim().is_empty() || space.category.len() > 64 {
                return Err(ProgramValidationError {
                    code: "PROGRAM_SPACE_INVALID",
                    message: format!("Space {key:?} must have a non-empty category (<=64 bytes)"),
                    constraint: "1 <= category.len <= 64",
                    entities: vec![key],
                    measured: Some(space.category.len().to_string()),
                    limit: Some("1..=64".into()),
                    suggested_fix: "Use a category such as public, work, private, or circulation"
                        .into(),
                });
            }
            if !space.area_target_m2.is_finite()
                || space.area_target_m2 <= 0.0
                || space.area_target_m2 > 1e7
            {
                return Err(ProgramValidationError {
                    code: "PROGRAM_AREA_INVALID",
                    message: format!(
                        "Space {key:?} area_target_m2={} must be finite and > 0",
                        space.area_target_m2
                    ),
                    constraint: "0 < area_target_m2 <= 1e7",
                    entities: vec![key],
                    measured: Some(format!("{:.2}m2", space.area_target_m2)),
                    limit: Some("> 0m2".into()),
                    suggested_fix: "Set a positive target area in square metres".into(),
                });
            }
            if !space.area_tolerance_pct.is_finite()
                || !(0.0..=100.0).contains(&space.area_tolerance_pct)
            {
                return Err(ProgramValidationError {
                    code: "PROGRAM_TOLERANCE_INVALID",
                    message: format!(
                        "Space {key:?} area_tolerance_pct={} must be within 0..=100",
                        space.area_tolerance_pct
                    ),
                    constraint: "0 <= area_tolerance_pct <= 100",
                    entities: vec![key],
                    measured: Some(format!("{:.1}%", space.area_tolerance_pct)),
                    limit: Some("0..=100%".into()),
                    suggested_fix: "Use a percentage such as 15.0".into(),
                });
            }
            if let Some(w) = space.min_width_m
                && (!w.is_finite() || w <= 0.0 || w > 500.0)
            {
                return Err(ProgramValidationError {
                    code: "PROGRAM_MIN_WIDTH_INVALID",
                    message: format!("Space {key:?} min_width_m={w} must be in (0, 500]"),
                    constraint: "0 < min_width_m <= 500",
                    entities: vec![key],
                    measured: Some(format!("{w:.2}m")),
                    limit: Some("(0, 500]m".into()),
                    suggested_fix: "Set min_width_m to a realistic room width such as 3.0".into(),
                });
            }
            if let Some(r) = space.max_aspect_ratio
                && (!r.is_finite() || r < 1.0 || r > 50.0)
            {
                return Err(ProgramValidationError {
                    code: "PROGRAM_ASPECT_INVALID",
                    message: format!("Space {key:?} max_aspect_ratio={r} must be in [1.0, 50.0]"),
                    constraint: "1.0 <= max_aspect_ratio <= 50.0",
                    entities: vec![key],
                    measured: Some(format!("{r:.2}")),
                    limit: Some("1.0..=50.0".into()),
                    suggested_fix: "Use max_aspect_ratio >= 1.0 (typically 2.0 to 3.5)".into(),
                });
            }
            if let Some(w) = space.min_width_m {
                let min_feasible_area = w * w;
                if min_feasible_area
                    > space.area_target_m2 * (1.0 + space.area_tolerance_pct / 100.0) + 1e-6
                {
                    return Err(ProgramValidationError {
                        code: "PROGRAM_GEOMETRY_IMPOSSIBLE",
                        message: format!(
                            "Space {key:?} requires min_width_m={w:.2}m (minimum square area {min_feasible_area:.1}m2) exceeding target {:.1}m2 (+{:.0}%)",
                            space.area_target_m2, space.area_tolerance_pct
                        ),
                        constraint: "min_width_m^2 <= area_target_m2 * (1 + tolerance)",
                        entities: vec![key.clone()],
                        measured: Some(format!("{min_feasible_area:.1}m2")),
                        limit: Some(format!(
                            "{:.1}m2",
                            space.area_target_m2 * (1.0 + space.area_tolerance_pct / 100.0)
                        )),
                        suggested_fix: format!(
                            "Reduce min_width_m for {key:?} to <= {:.2}m or increase area_target_m2 to >= {min_feasible_area:.1}m2",
                            (space.area_target_m2 * (1.0 + space.area_tolerance_pct / 100.0))
                                .sqrt()
                        ),
                    });
                }
            }
            if let Some(c) = space.ceiling_min_m
                && (!c.is_finite() || c < 1.8 || c > 50.0)
            {
                return Err(ProgramValidationError {
                    code: "PROGRAM_CEILING_INVALID",
                    message: format!("Space {key:?} ceiling_min_m={c} must be in [1.8, 50.0]"),
                    constraint: "1.8 <= ceiling_min_m <= 50.0",
                    entities: vec![key],
                    measured: Some(format!("{c:.2}m")),
                    limit: Some("1.8..=50.0m".into()),
                    suggested_fix: "Set ceiling_min_m between 2.4m and 6.0m".into(),
                });
            }
            for orient in &space.preferred_orientation {
                if !valid_orientation(orient) {
                    return Err(ProgramValidationError {
                        code: "PROGRAM_ORIENTATION_INVALID",
                        message: format!(
                            "Space {key:?} has invalid preferred_orientation {orient:?}"
                        ),
                        constraint: "orientation in {N,S,E,W,NE,NW,SE,SW}",
                        entities: vec![key],
                        measured: Some(orient.clone()),
                        limit: Some("N|S|E|W|NE|NW|SE|SW".into()),
                        suggested_fix: "Use compass tokens such as S, E, SE, N".into(),
                    });
                }
            }
            total_target_area += match space.story {
                StoryScope::Story(_) => space.area_target_m2,
                StoryScope::All => space.area_target_m2 * multiplier_all,
            };
        }

        // Validate relations and detect self-loops, unknown endpoints, and
        // adjacent/required-flow vs separated contradictions.
        let mut positive_pairs: BTreeSet<(String, String)> = BTreeSet::new();
        let mut separated_pairs: BTreeSet<(String, String)> = BTreeSet::new();

        for rel in &self.relations {
            let from = rel.from.trim();
            let to = rel.to.trim();
            if from.is_empty() || to.is_empty() {
                return Err(ProgramValidationError {
                    code: "PROGRAM_RELATION_INVALID",
                    message: "Relation endpoints must be non-empty keys".into(),
                    constraint: "non-empty from/to",
                    entities: vec![from.to_owned(), to.to_owned()],
                    measured: None,
                    limit: None,
                    suggested_fix: "Reference defined space keys or 'site_entry'".into(),
                });
            }
            if from == to {
                return Err(ProgramValidationError {
                    code: "PROGRAM_SELF_LOOP",
                    message: format!("Relation references the same space {from:?} on both ends"),
                    constraint: "from != to",
                    entities: vec![from.to_owned()],
                    measured: None,
                    limit: None,
                    suggested_fix: format!("Remove the self-relation on {from:?}"),
                });
            }
            for endpoint in [from, to] {
                if endpoint != "site_entry" && !seen_keys.contains(endpoint) {
                    return Err(ProgramValidationError {
                        code: "PROGRAM_UNKNOWN_ENDPOINT",
                        message: format!("Relation references undefined space key {endpoint:?}"),
                        constraint: "endpoint in spaces or 'site_entry'",
                        entities: vec![endpoint.to_owned()],
                        measured: None,
                        limit: None,
                        suggested_fix: format!(
                            "Add space {endpoint:?} to spaces or fix the relation endpoint"
                        ),
                    });
                }
            }
            if let Some(w) = rel.weight
                && (!w.is_finite() || w <= 0.0 || w > 100.0)
            {
                return Err(ProgramValidationError {
                    code: "PROGRAM_RELATION_INVALID",
                    message: format!("Relation weight {w} must be in (0, 100]"),
                    constraint: "0 < weight <= 100",
                    entities: vec![from.to_owned(), to.to_owned()],
                    measured: Some(format!("{w:.2}")),
                    limit: Some("(0, 100]".into()),
                    suggested_fix: "Use a positive weight such as 1.0".into(),
                });
            }
            if let Some(mw) = rel.max_walk_m
                && (!mw.is_finite() || mw <= 0.0 || mw > 500.0)
            {
                return Err(ProgramValidationError {
                    code: "PROGRAM_RELATION_INVALID",
                    message: format!("Relation max_walk_m {mw} must be in (0, 500]"),
                    constraint: "0 < max_walk_m <= 500",
                    entities: vec![from.to_owned(), to.to_owned()],
                    measured: Some(format!("{mw:.2}m")),
                    limit: Some("(0, 500]m".into()),
                    suggested_fix: "Set max_walk_m to a realistic walking distance (e.g. 18.0)"
                        .into(),
                });
            }
            let pair = if from <= to {
                (from.to_owned(), to.to_owned())
            } else {
                (to.to_owned(), from.to_owned())
            };
            match rel.kind {
                RelationKind::Adjacent => {
                    positive_pairs.insert(pair.clone());
                }
                RelationKind::Flow if rel.required => {
                    positive_pairs.insert(pair.clone());
                }
                RelationKind::Separated => {
                    separated_pairs.insert(pair.clone());
                }
                RelationKind::Flow => {}
            }
            if positive_pairs.contains(&pair) && separated_pairs.contains(&pair) {
                return Err(ProgramValidationError {
                    code: "PROGRAM_RELATION_CONTRADICTION",
                    message: format!(
                        "Spaces {:?} and {:?} are declared both adjacent/required-flow and separated",
                        pair.0, pair.1
                    ),
                    constraint: "no pair both adjacent/required-flow and separated",
                    entities: vec![pair.0.clone(), pair.1.clone()],
                    measured: None,
                    limit: None,
                    suggested_fix: format!(
                        "Remove either the adjacent/required-flow relation or the separated relation between {:?} and {:?}",
                        pair.0, pair.1
                    ),
                });
            }
        }

        let circulation_pct = self
            .zoning_limits
            .as_ref()
            .and_then(|z| z.circulation_allowance_pct)
            .unwrap_or(0.0);
        if !circulation_pct.is_finite() || !(0.0..=100.0).contains(&circulation_pct) {
            return Err(ProgramValidationError {
                code: "PROGRAM_BUDGET_INVALID",
                message: format!(
                    "circulation_allowance_pct={circulation_pct} must be within 0..=100"
                ),
                constraint: "0 <= circulation_allowance_pct <= 100",
                entities: vec![],
                measured: Some(format!("{circulation_pct:.1}%")),
                limit: Some("0..=100%".into()),
                suggested_fix: "Use a percentage such as 15.0".into(),
            });
        }
        let effective_demand = total_target_area * (1.0 + circulation_pct / 100.0);
        let mut area_limit: Option<f64> = None;
        if let Some(z) = &self.zoning_limits {
            if let Some(max_total) = z.max_total_area_m2 {
                if !max_total.is_finite() || max_total <= 0.0 {
                    return Err(ProgramValidationError {
                        code: "PROGRAM_BUDGET_INVALID",
                        message: "max_total_area_m2 must be finite and > 0".into(),
                        constraint: "max_total_area_m2 > 0",
                        entities: vec![],
                        measured: Some(format!("{max_total:.1}m2")),
                        limit: Some("> 0m2".into()),
                        suggested_fix: "Set a positive maximum total floor area".into(),
                    });
                }
                area_limit = Some(area_limit.map_or(max_total, |cur| cur.min(max_total)));
            }
            if let Some(max_far) = z.max_far {
                if !max_far.is_finite() || max_far <= 0.0 {
                    return Err(ProgramValidationError {
                        code: "PROGRAM_BUDGET_INVALID",
                        message: "max_far must be finite and > 0".into(),
                        constraint: "max_far > 0",
                        entities: vec![],
                        measured: Some(format!("{max_far:.2}")),
                        limit: Some("> 0".into()),
                        suggested_fix: "Set a positive FAR limit (e.g. 2.4)".into(),
                    });
                }
                if let Some(site_area) = site_area_m2.filter(|a| a.is_finite() && *a > 0.0) {
                    let far_limit = site_area * max_far;
                    area_limit = Some(area_limit.map_or(far_limit, |cur| cur.min(far_limit)));
                }
            }
            if let Some(max_cov) = z.max_coverage
                && (!max_cov.is_finite() || !(0.0..=1.0).contains(&max_cov))
            {
                return Err(ProgramValidationError {
                    code: "PROGRAM_BUDGET_INVALID",
                    message: format!("max_coverage={max_cov} must be in (0, 1.0]"),
                    constraint: "0 < max_coverage <= 1.0",
                    entities: vec![],
                    measured: Some(format!("{max_cov:.2}")),
                    limit: Some("0..=1.0".into()),
                    suggested_fix: "Use a ratio such as 0.45".into(),
                });
            }
        }
        if let Some(limit) = area_limit
            && effective_demand > limit + 1e-6
        {
            let deficit = effective_demand - limit;
            return Err(ProgramValidationError {
                code: "PROGRAM_AREA_OVER_BUDGET",
                message: format!(
                    "Program area demand {effective_demand:.1}m2 (spaces {total_target_area:.1}m2 + {circulation_pct:.1}% circulation) exceeds limit {limit:.1}m2 by {deficit:.1}m2"
                ),
                constraint: "effective_gross_demand_m2 <= area_limit_m2",
                entities: self.spaces.iter().map(|s| s.key.clone()).collect(),
                measured: Some(format!("{effective_demand:.1}m2")),
                limit: Some(format!("{limit:.1}m2")),
                suggested_fix: format!(
                    "Reduce space area_target_m2 total by at least {:.1}m2, lower circulation_allowance_pct, or raise the area limit",
                    deficit / (1.0 + circulation_pct / 100.0)
                ),
            });
        }
        if let Some(si) = &self.structural_intent {
            si.validate()?;
        }
        let area_surplus_m2 =
            area_limit.map(|limit| ((limit - effective_demand) * 1000.0).round() / 1000.0);
        Ok(ProgramConsistencySummary {
            space_count: self.spaces.len(),
            relation_count: self.relations.len(),
            target_area_sum_m2: (total_target_area * 1000.0).round() / 1000.0,
            circulation_allowance_pct: circulation_pct,
            effective_gross_demand_m2: (effective_demand * 1000.0).round() / 1000.0,
            area_limit_m2: area_limit.map(|v| (v * 1000.0).round() / 1000.0),
            area_surplus_m2,
        })
    }
}
