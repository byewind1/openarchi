use super::{
    Definition,
    expr::{Value, Values, arguments, expression, value},
    program::{Program, keyword, parts},
};
use glam::{DMat4, DVec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type Library = BTreeMap<String, Definition>;
#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static EVALUATION_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
#[cfg(any(test, feature = "test-support"))]
pub fn evaluation_calls() -> usize {
    EVALUATION_CALLS.get()
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Evaluation {
    pub triangles_m: Vec<[[f64; 3]; 3]>,
    #[serde(default)]
    pub triangle_materials: Vec<Option<crate::surfaces::SurfaceId>>,
    pub plan_lines_m: Vec<[[f64; 2]; 2]>,
    pub hotspots_m: Vec<[f64; 3]>,
    pub effective_parameters: BTreeMap<String, f64>,
    #[serde(default)]
    pub effective_material_bindings: BTreeMap<String, crate::surfaces::SurfaceId>,
    #[serde(default)]
    pub parameter_rules: BTreeMap<String, ParameterRule>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub plan_hotlines_m: Vec<[[f64; 2]; 2]>,
    #[serde(default)]
    pub model_lines_m: Vec<[[f64; 3]; 2]>,
    /// Evaluation-local `DEFINE MATERIAL "<name>"` palette. Each entry owns a
    /// synthetic `SurfaceId` (see [`CUSTOM_SURFACE_BASE`]) so the existing
    /// `triangle_materials` channel keeps per-face colour provenance without a
    /// second parallel array.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom_materials: Vec<crate::gsm::instance::CustomMaterial>,
}

impl Evaluation {
    /// Resolve a script-defined material by its synthetic surface id.
    pub fn custom_material(
        &self,
        id: crate::surfaces::SurfaceId,
    ) -> Option<&crate::gsm::instance::CustomMaterial> {
        self.custom_materials.iter().find(|m| m.surface == id)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ParameterRule {
    pub hidden: bool,
    pub locked: bool,
    pub choices: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choice_labels: Vec<String>,
    pub custom: bool,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub minimum_inclusive: bool,
    pub maximum_inclusive: bool,
}

/// A deliberately strict first kernel: no unsupported command is silently ignored.
/// Geometry is regenerated from scripts, never scaled from an old mesh.
pub fn evaluate(
    library: &Library,
    definition: &Definition,
    overrides: &BTreeMap<String, f64>,
) -> Result<Evaluation, String> {
    evaluate_with_seed(library, definition, overrides, 0)
}

/// Independent deterministic random context. The seed belongs to the caller's
/// instance identity, never to global process state or wall-clock time.
pub fn evaluate_with_seed(
    library: &Library,
    definition: &Definition,
    overrides: &BTreeMap<String, f64>,
    seed: u64,
) -> Result<Evaluation, String> {
    evaluate_with_materials(library, definition, overrides, &BTreeMap::new(), seed)
}

pub fn evaluate_with_materials(
    library: &Library,
    definition: &Definition,
    overrides: &BTreeMap<String, f64>,
    bindings: &BTreeMap<String, crate::surfaces::SurfaceId>,
    seed: u64,
) -> Result<Evaluation, String> {
    #[cfg(any(test, feature = "test-support"))]
    EVALUATION_CALLS.set(EVALUATION_CALLS.get() + 1);
    if definition.version != 46 {
        return Err(format!("GDL_UNSUPPORTED_VERSION: {}", definition.version));
    }
    let mut values = defaults(definition);
    values.reset_random(seed);
    let mut seen = std::collections::BTreeSet::new();
    for (key, value) in overrides {
        if !seen.insert(key.to_ascii_lowercase()) {
            return Err(format!("GDL_DUPLICATE_PARAMETER: {key}"));
        }
        let p = definition
            .parameters
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(key))
            .ok_or_else(|| format!("GDL_UNKNOWN_PARAMETER: {key}"))?;
        if p.value.is_none() || !value.is_finite() {
            return Err(format!("GDL_UNSUPPORTED_PARAMETER: {key}"));
        }
        if p.kind == "Integer" && value.fract() != 0. {
            return Err(format!("GDL_EXPECTED_INTEGER: {key}"));
        }
        if p.kind == "Boolean" && *value != 0. && *value != 1. {
            return Err(format!("GDL_EXPECTED_BOOLEAN: {key}"));
        }
        values.insert(key.to_ascii_lowercase(), Value::Number(*value));
    }
    let mut material_indices = BTreeMap::new();
    for (key, id) in bindings {
        let p = definition
            .parameters
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(key))
            .ok_or_else(|| format!("GDL_UNKNOWN_MATERIAL_PARAMETER: {key}"))?;
        if key != &key.to_ascii_lowercase()
            || p.kind != "Material"
            || p.array.is_some()
            || id.0 == 0
        {
            return Err(format!("GDL_INVALID_MATERIAL_BINDING: {key}"));
        }
        // Explicit VM-only namespace, disjoint from AC's signed 16-bit indices.
        // Neither the stored AC default nor an OA id is interpreted as the other.
        let token = -1_000_000i64 - i64::from(id.0);
        material_indices.insert(token, *id);
        values.insert(key.clone(), Value::Number(token as f64));
    }
    if overrides.len() == 1 {
        if let Some(key) = overrides.keys().next() {
            if let Some(p) = definition
                .parameters
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(key))
            {
                values.insert("glob_modpar_name".into(), Value::Text(p.name.clone()));
            }
        }
    }
    let mut vm = Vm {
        library,
        output: Evaluation::default(),
        steps: 0,
        buffer: Vec::new(),
        resolution: Default::default(),
        script_type: 5,
        returned: Vec::new(),
        parameter_writes: BTreeMap::new(),
        brep: Brep::default(),
        cuts: Vec::new(),
        cut_base: 0,
        boolean_operations: 0,
        groups: BTreeMap::new(),
        group_names: BTreeMap::new(),
        next_group_id: 1,
        model_wire: false,
        current_material: None,
        material_indices,
        local_materials: BTreeMap::new(),
        polygon_channels: BTreeMap::new(),
        next_polygon_channel: 1,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(10),
    };
    let mut parameter_values = values.clone();
    vm.script(
        definition,
        "Script_1D",
        &mut parameter_values,
        &mut vec![DMat4::IDENTITY],
        0,
        false,
    )?;
    vm.script(
        definition,
        "Script_VL",
        &mut parameter_values,
        &mut vec![DMat4::IDENTITY],
        0,
        false,
    )?;
    for (key, n) in overrides {
        if let Some(rule) = vm.output.parameter_rules.get(&key.to_ascii_lowercase()) {
            if rule.locked {
                return Err(format!("GDL_PARAMETER_LOCKED: {key}"));
            }
            if rule
                .minimum
                .is_some_and(|min| *n < min || *n == min && !rule.minimum_inclusive)
                || rule
                    .maximum
                    .is_some_and(|max| *n > max || *n == max && !rule.maximum_inclusive)
            {
                return Err(format!("GDL_PARAMETER_OUT_OF_RANGE: {key}"));
            }
            if !rule.custom
                && !rule.choices.is_empty()
                && rule.choices.iter().all(|c| c.as_f64() != Some(*n))
            {
                return Err(format!("GDL_PARAMETER_NOT_IN_VALUES: {key}"));
            }
        }
    }
    for key in bindings.keys() {
        if vm.output.parameter_rules.get(key).is_some_and(|r| {
            r.locked || !r.choices.is_empty() || r.minimum.is_some() || r.maximum.is_some()
        }) {
            return Err(format!("GDL_MATERIAL_PARAMETER_RULE_UNVERIFIED: {key}"));
        }
        let expected = values.get(key).ok_or("GDL_MATERIAL_BINDING_LOST")?;
        if parameter_values.get(key) != Some(expected) {
            return Err(format!("GDL_MATERIAL_PARAMETER_REWRITTEN: {key}"));
        }
    }
    let mut random_used = parameter_values.random_used();
    // Master runs separately before each representation. Locals cannot leak 3D→2D.
    for (kind, plan) in [("Script_3D", false), ("Script_2D", true)] {
        vm.script_type = if plan { 2 } else { 3 };
        vm.buffer.clear();
        vm.resolution = Default::default();
        vm.groups.clear();
        vm.group_names.clear();
        vm.model_wire = false;
        vm.current_material = None;
        vm.polygon_channels.clear();
        let mut local = parameter_values.clone();
        local.reset_random(seed);
        let mut stack = vec![DMat4::IDENTITY];
        vm.script(definition, "Script_1D", &mut local, &mut stack, 0, plan)?;
        vm.script(definition, kind, &mut local, &mut stack, 0, plan)?;
        random_used |= local.random_used();
        while !vm.cuts.is_empty() {
            vm.close_cut()?;
            vm.output.warnings.push("GDL_UNCLOSED_CUT_APPLIED".into());
        }
    }
    if random_used {
        vm.output
            .warnings
            .push("GDL_RANDOM_SEQUENCE_IMPLEMENTATION_DEFINED".into());
    }
    vm.output.effective_material_bindings = bindings.clone();
    vm.output.effective_parameters = parameter_values
        .into_iter()
        .filter_map(|(k, v)| {
            if let Value::Number(n) = v {
                if bindings.contains_key(&k) {
                    return None;
                }
                Some((k, n))
            } else {
                None
            }
        })
        .collect();
    if vm.output.triangles_m.is_empty() && vm.output.plan_lines_m.is_empty() {
        return Err("GDL_NO_SUPPORTED_REPRESENTATION".into());
    }
    if vm
        .output
        .triangles_m
        .iter()
        .flatten()
        .flatten()
        .chain(vm.output.plan_lines_m.iter().flatten().flatten())
        .chain(vm.output.hotspots_m.iter().flatten())
        .chain(vm.output.model_lines_m.iter().flatten().flatten())
        .chain(vm.output.plan_hotlines_m.iter().flatten().flatten())
        .any(|v| !v.is_finite())
    {
        return Err("GDL_NONFINITE_GEOMETRY".into());
    }
    Ok(vm.output)
}
fn dictionary_default(v: &serde_json::Value) -> Value {
    match v {
        serde_json::Value::Object(o) => Value::Dictionary(
            o.iter()
                .map(|(k, v)| (k.to_ascii_lowercase(), dictionary_default(v)))
                .collect(),
        ),
        serde_json::Value::Array(a) => Value::Array {
            dimensions: vec![a.len()],
            cells: a
                .iter()
                .enumerate()
                .filter(|(_, v)| !v.is_null())
                .map(|(i, v)| (vec![i + 1], dictionary_default(v)))
                .collect(),
        },
        serde_json::Value::String(s) => Value::Text(s.clone()),
        serde_json::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(f64::NAN)),
        _ => Value::Number(f64::NAN),
    }
}
fn defaults(d: &Definition) -> Values {
    let mut values = Values::new();
    for p in &d.parameters {
        let raw = p.raw_value.trim();
        if p.kind == "Dictionary" {
            values.insert(
                p.name.to_ascii_lowercase(),
                p.dictionary
                    .as_ref()
                    .map(dictionary_default)
                    .unwrap_or(Value::Dictionary(BTreeMap::new())),
            );
            continue;
        }

        if let Some(a) = &p.array {
            let cells = a
                .cells
                .iter()
                .map(|c| {
                    let v = if p.kind == "String" {
                        Value::Text(c.raw_value.trim_matches('"').into())
                    } else {
                        Value::Number(c.raw_value.parse().unwrap_or(f64::NAN))
                    };
                    (c.indices.clone(), v)
                })
                .collect();
            values.insert(
                p.name.to_ascii_lowercase(),
                Value::Array {
                    dimensions: a.dimensions.clone(),
                    cells,
                },
            );
            continue;
        }

        if p.kind == "String" {
            values.insert(
                p.name.to_ascii_lowercase(),
                Value::Text(raw.trim_matches('"').into()),
            );
        } else if let Some(n) = p.value.or_else(|| raw.parse::<f64>().ok()) {
            values.insert(p.name.to_ascii_lowercase(), Value::Number(n));
        }
    }
    values.insert("glob_modpar_name".into(), Value::Text(String::new()));
    values
}
struct Vm<'a> {
    library: &'a Library,
    output: Evaluation,
    steps: usize,
    buffer: Vec<f64>,
    resolution: super::tessellation::Resolution,
    script_type: u8,
    returned: Vec<Value>,
    // PARAMETERS requests address the caller, unlike ordinary macro locals.
    parameter_writes: BTreeMap<String, Value>,
    brep: Brep,
    cuts: Vec<Cut>,
    cut_base: usize,
    boolean_operations: usize,
    groups: BTreeMap<u64, GroupGeometry>,
    group_names: BTreeMap<String, u64>,
    next_group_id: u64,
    model_wire: bool,
    current_material: Option<crate::surfaces::SurfaceId>,
    material_indices: BTreeMap<i64, crate::surfaces::SurfaceId>,
    /// `DEFINE MATERIAL "<name>"` registry for this evaluation, keyed lowercase.
    local_materials: BTreeMap<String, crate::surfaces::SurfaceId>,
    polygon_channels: BTreeMap<u64, PolygonChannel>,
    next_polygon_channel: u64,
    deadline: std::time::Instant,
}
impl Vm<'_> {
    fn statement(
        &mut self,
        caller: &Definition,
        line: &str,
        kind: &str,
        v: &mut Values,
        stack: &mut Vec<DMat4>,
        depth: usize,
        plan: bool,
    ) -> Result<bool, String> {
        let start = self.output.triangles_m.len();
        let result = self.statement_inner(caller, line, kind, v, stack, depth, plan);
        let (op, _) = parts(line);
        if result.is_ok()
            && !op.eq_ignore_ascii_case("CALL")
            && !op.eq_ignore_ascii_case("SET")
            && self.model_wire
            && self.output.triangles_m.len() > start
        {
            let triangles = self.output.triangles_m[start..]
                .iter()
                .map(|tri| tri.map(DVec3::from_array))
                .collect::<Vec<_>>();
            let edges = super::instance::feature_edges(&triangles);
            if self.output.model_lines_m.len() + edges.len() > 100000 {
                return Err("GDL_GEOMETRY_BUDGET".into());
            }
            self.output.triangles_m.truncate(start);
            self.output.triangle_materials.truncate(start);
            self.output
                .model_lines_m
                .extend(edges.into_iter().map(|e| e.map(|p| p.to_array())));
        }
        result
    }
    fn statement_inner(
        &mut self,
        caller: &Definition,
        line: &str,
        kind: &str,
        v: &mut Values,
        stack: &mut Vec<DMat4>,
        depth: usize,
        plan: bool,
    ) -> Result<bool, String> {
        let (op, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let op = op.to_ascii_uppercase();
        if op == "END" {
            self.returned = if args.is_empty() {
                Vec::new()
            } else {
                arguments(args)?
                    .iter()
                    .map(|s| value(s, v))
                    .collect::<Result<_, _>>()?
            };
            return Ok(true);
        }
        if op == "CALL" {
            let q = args.strip_prefix('"').ok_or("GDL_EXPECTED_MACRO_NAME")?;
            let (name, tail) = q.split_once('"').ok_or("GDL_EXPECTED_MACRO_NAME")?;
            let d = resolve_macro(self.library, caller, name)?;
            let mut local = defaults(d);
            local.inherit_random(v);
            for (key, value) in v
                .iter()
                .filter(|(k, _)| k.starts_with("glob_") || k.starts_with("symb_"))
            {
                local.insert(key.clone(), value.clone());
            }
            let tail = tail.trim().trim_start_matches(',').trim();
            let rest = tail
                .get(..10)
                .filter(|s| s.eq_ignore_ascii_case("PARAMETERS"))
                .map(|_| tail[10..].trim())
                .ok_or("GDL_EXPECTED_PARAMETERS")?;
            let returned = keyword(rest, "returned_parameters");
            let output_names = returned.map(|at| &rest[at + 19..]).unwrap_or("");
            let rest = returned
                .map(|at| rest[..at].trim().trim_end_matches(',').trim())
                .unwrap_or(rest);
            let all = rest.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("ALL"))
                && rest
                    .as_bytes()
                    .get(3)
                    .is_none_or(|c| c.is_ascii_whitespace() || *c == b',');
            if all {
                for p in &caller.parameters {
                    let key = p.name.to_ascii_lowercase();
                    if local.contains_key(&key) {
                        if let Some(val) = v.get(&key) {
                            local.insert(key, val.clone());
                        }
                    }
                }
            }
            let assignments = if all {
                rest[3..].trim().trim_start_matches(',').trim()
            } else {
                rest
            };
            if !assignments.is_empty() {
                for assignment in arguments(assignments)? {
                    let (key, expr) = assignment
                        .split_once('=')
                        .ok_or("GDL_EXPECTED_MACRO_PARAMETER")?;
                    let key = key.trim().to_ascii_lowercase();
                    let p = d
                        .parameters
                        .iter()
                        .find(|p| p.name.eq_ignore_ascii_case(&key))
                        .ok_or_else(|| format!("GDL_UNKNOWN_MACRO_PARAMETER: {key}"))?;
                    let val = value(expr, v)?;
                    let valid = if p.array.is_some() {
                        matches!(val, Value::Array { .. })
                    } else if p.kind == "String" {
                        matches!(val, Value::Text(_))
                    } else if p.kind == "Dictionary" {
                        matches!(val, Value::Dictionary(_))
                    } else {
                        matches!(val, Value::Number(_))
                    };
                    if !valid {
                        return Err(format!("GDL_MACRO_PARAMETER_TYPE: {key}"));
                    }
                    local.insert(key, val);
                }
            }
            let mut child_stack = vec![*stack.last().unwrap()];
            let saved_cut_base = self.cut_base;
            self.cut_base = self.cuts.len();
            let saved_brep = std::mem::take(&mut self.brep);
            let saved_resolution = self.resolution;
            let saved_model_wire = self.model_wire;
            let saved_material = self.current_material;
            let saved_buffer = std::mem::take(&mut self.buffer);
            let saved_returned = std::mem::take(&mut self.returned);
            let saved_parameter_writes = std::mem::take(&mut self.parameter_writes);
            let saved_groups = std::mem::take(&mut self.groups);
            let saved_group_names = std::mem::take(&mut self.group_names);
            let result = (|| -> Result<(), String> {
                self.script(
                    d,
                    "Script_1D",
                    &mut local,
                    &mut child_stack,
                    depth + 1,
                    plan,
                )?;
                if self.returned.is_empty() {
                    // A CALL in a master script inherits the active evaluation
                    // context. Returning only the child's master omits its
                    // corresponding 2D/3D/parameter result.
                    let child_kind = if kind == "Script_1D" {
                        match self.script_type {
                            2 => "Script_2D",
                            3 => "Script_3D",
                            5 => "Script_VL",
                            _ => kind,
                        }
                    } else {
                        kind
                    };
                    if child_kind != "Script_1D" {
                        self.script(d, child_kind, &mut local, &mut child_stack, depth + 1, plan)?;
                    }
                }
                while self.cuts.len() > self.cut_base {
                    self.close_cut()?;
                    self.output
                        .warnings
                        .push("GDL_UNCLOSED_MACRO_CUT_APPLIED".into());
                }
                if !output_names.trim().is_empty() {
                    let names = arguments(output_names)?;
                    let mut offset = 0;
                    for (index, name) in names.iter().enumerate() {
                        let dynamic = matches!(v.get(&name.trim().to_ascii_lowercase()),Some(Value::Array{dimensions,..}) if dimensions.as_slice()==[0]);
                        if dynamic {
                            if index + 1 != names.len() {
                                return Err("GDL_MACRO_DYNAMIC_RETURN_NOT_LAST".into());
                            }
                            let remaining = &self.returned[offset.min(self.returned.len())..];
                            set_variable(
                                v,
                                name,
                                Value::Array {
                                    dimensions: vec![remaining.len()],
                                    cells: remaining
                                        .iter()
                                        .cloned()
                                        .enumerate()
                                        .map(|(i, x)| (vec![i + 1], x))
                                        .collect(),
                                },
                            )?;
                            offset = self.returned.len();
                        } else {
                            let computed = self
                                .returned
                                .get(offset)
                                .cloned()
                                .unwrap_or(Value::Number(0.));
                            set_variable(v, name, computed)?;
                            offset += 1;
                        }
                    }
                    if offset < self.returned.len() {
                        return Err("GDL_MACRO_RETURN_COUNT".into());
                    }
                }
                Ok(())
            })();
            self.cut_base = saved_cut_base;
            self.brep = saved_brep;
            self.resolution = saved_resolution;
            self.model_wire = saved_model_wire;
            self.current_material = saved_material;
            self.buffer = saved_buffer;
            self.returned = saved_returned;
            let requested = std::mem::replace(&mut self.parameter_writes, saved_parameter_writes);
            self.groups = saved_groups;
            self.group_names = saved_group_names;
            result?;
            for (key, value) in requested {
                if caller
                    .parameters
                    .iter()
                    .any(|p| p.name.eq_ignore_ascii_case(&key))
                {
                    set_variable(v, &key, value.clone())?;
                    self.parameter_writes.insert(key, value);
                } else {
                    return Err(format!("GDL_UNKNOWN_CALLER_PARAMETER: {key}"));
                }
            }
            return Ok(false);
        }
        if op == "SET" {
            return self.statement(caller, args, kind, v, stack, depth, plan);
        }
        if op == "MODEL" {
            if plan || self.script_type != 3 {
                return Err("GDL_MODEL_CONTEXT".into());
            }
            if args.eq_ignore_ascii_case("wire") {
                self.model_wire = true;
            } else if args.eq_ignore_ascii_case("solid") {
                self.model_wire = false;
            } else {
                return Err("GDL_MODEL_MODE_UNVERIFIED".into());
            }
            return Ok(false);
        }
        if op == "PREPAREFUNCTION" || op == "CLOSEADDONSCOPE" {
            self.polygon_statement(&op, args, v)?;
            return Ok(false);
        }
        if op == "PLACEGROUP" || op == "KILLGROUP" {
            if plan || self.script_type != 3 {
                return Err("GDL_GROUP_CONTEXT".into());
            }
            let group = self.group_value(args, v, 0)?;
            let id = self.group_id(group)?;
            if op == "KILLGROUP" {
                self.groups.insert(id, GroupGeometry::default());
            } else {
                let geometry = self.groups.get(&id).ok_or("GDL_GROUP_EXPIRED")?.clone();
                let t = *stack.last().unwrap();
                for (tri, material) in geometry.triangles.iter().zip(geometry.materials.iter()) {
                    self.push_material_triangle(t, *tri, *material)?;
                }
                for edge in geometry.lines.iter() {
                    self.output
                        .model_lines_m
                        .push(edge.map(|p| t.transform_point3(DVec3::from_array(p)).to_array()));
                }
            }
            return Ok(false);
        }
        if self.metadata(caller, &op, args, kind, v)? {
            return Ok(false);
        }
        if self.drawing_primitive(&op, args, kind, v, stack, plan)? {
            return Ok(false);
        }
        if self.cut_primitive(&op, args, v, *stack.last().unwrap(), plan)? {
            return Ok(false);
        }
        if self.brep_primitive(&op, args, v, *stack.last().unwrap(), plan)? {
            return Ok(false);
        }
        if self.solid_primitive(&op, args, v, *stack.last().unwrap(), plan)? {
            return Ok(false);
        }
        if self.profile_primitive(&op, args, v, *stack.last().unwrap(), plan)? {
            return Ok(false);
        }
        if op == "BPRISM_" {
            if plan {
                return Err("GDL_3D_COMMAND_IN_2D".into());
            }
            self.bent_prism(args, v, *stack.last().unwrap())?;
            return Ok(false);
        }
        if self.swept_primitive(&op, args, v, *stack.last().unwrap(), plan)? {
            return Ok(false);
        }
        if op == "PUT" {
            let data = self.numeric_arguments(args, v)?;
            if self.buffer.len() + data.len() > 65536 {
                return Err("GDL_BUFFER_LIMIT".into());
            }
            self.buffer.extend(data);
            return Ok(false);
        }
        if op == "RESOL" {
            let n = expression(args, v)?;
            if n < 3. || n > 2048. || n.fract() != 0. {
                return Err("GDL_RESOLUTION_LIMIT".into());
            }
            self.resolution = super::tessellation::Resolution::Sides(n as usize);
            return Ok(false);
        }
        if op == "TOLER" {
            let error = expression(args, v)?;
            if !error.is_finite() || error <= 0. {
                return Err("GDL_TOLERANCE_ARGUMENTS".into());
            }
            self.resolution = super::tessellation::Resolution::Tolerance(error);
            return Ok(false);
        }
        if op == "RADIUS" {
            let n = self.numeric_arguments(args, v)?;
            if n.len() != 2 || n[0] < 0. || n[1] < n[0] {
                return Err("GDL_RADIUS_ARGUMENTS".into());
            }
            self.resolution = super::tessellation::Resolution::Radius {
                minimum: n[0],
                maximum: n[1],
            };
            return Ok(false);
        }
        if op == "DEL" && args.eq_ignore_ascii_case("TOP") {
            stack.truncate(1);
            return Ok(false);
        }
        let arity = match op.as_str() {
            "BLOCK" | "BRICK" | "ADD" | "MUL" | "HOTSPOT" => 3,
            "ADD2" | "MUL2" | "HOTSPOT2" => 2,
            "LINE2" | "RECT2" => 4,
            "ROTX" | "ROTY" | "ROTZ" | "ROT2" | "DEL" | "ADDX" | "ADDY" | "ADDZ" | "MULX"
            | "MULY" | "MULZ" => 1,
            _ => {
                if line.contains('=') {
                    let assignment = if op == "PARAMETERS" || op == "LET" {
                        args
                    } else {
                        line
                    };
                    for assignment in arguments(assignment)? {
                        let (key, expr) =
                            assignment.split_once('=').ok_or("GDL_INVALID_ASSIGNMENT")?;
                        let computed = self.runtime_value(expr, v)?;
                        if op == "PARAMETERS" {
                            self.parameter_writes
                                .insert(key.trim().to_ascii_lowercase(), computed.clone());
                        }
                        set_variable(v, key, computed)?;
                    }
                    return Ok(false);
                }
                return Err(format!("GDL_UNSUPPORTED_COMMAND: {op}"));
            }
        };
        if ["Script_1D", "Script_VL"].contains(&kind)
            && ["BLOCK", "BRICK", "LINE2", "RECT2", "HOTSPOT", "HOTSPOT2"].contains(&op.as_str())
        {
            return Err("GDL_GEOMETRY_IN_PARAMETER_CONTEXT".into());
        }
        let n = self.numeric_arguments(args, v)?;
        if n.len() != arity {
            return Err(format!("GDL_ARGUMENT_COUNT: {op}"));
        }
        let current = *stack.last().unwrap();
        match op.as_str() {
            "ADD" => stack.push(current * DMat4::from_translation(DVec3::new(n[0], n[1], n[2]))),
            "ADDX" | "ADDY" | "ADDZ" => {
                let mut delta = DVec3::ZERO;
                delta[if op == "ADDX" {
                    0
                } else if op == "ADDY" {
                    1
                } else {
                    2
                }] = n[0];
                stack.push(current * DMat4::from_translation(delta));
            }
            "MUL2" => {
                if n.contains(&0.) {
                    return Err("GDL_SINGULAR_TRANSFORM".into());
                }
                stack.push(current * DMat4::from_scale(DVec3::new(n[0], n[1], 1.)));
            }
            "MUL" => {
                if n.contains(&0.) {
                    return Err("GDL_SINGULAR_TRANSFORM".into());
                }
                stack.push(current * DMat4::from_scale(DVec3::new(n[0], n[1], n[2])));
            }
            "MULX" | "MULY" | "MULZ" => {
                if n[0] == 0. {
                    return Err("GDL_SINGULAR_TRANSFORM".into());
                }
                let mut scale = DVec3::ONE;
                scale[if op == "MULX" {
                    0
                } else if op == "MULY" {
                    1
                } else {
                    2
                }] = n[0];
                stack.push(current * DMat4::from_scale(scale));
            }
            "ADD2" => stack.push(current * DMat4::from_translation(DVec3::new(n[0], n[1], 0.))),
            "ROTX" => stack.push(current * DMat4::from_rotation_x(n[0].to_radians())),
            "ROTY" => stack.push(current * DMat4::from_rotation_y(n[0].to_radians())),
            "ROTZ" | "ROT2" => stack.push(current * DMat4::from_rotation_z(n[0].to_radians())),
            "DEL" => {
                if n[0] < 0. || n[0].fract() != 0. || n[0] as usize >= stack.len() {
                    return Err("GDL_TRANSFORM_STACK_UNDERFLOW".into());
                }
                stack.truncate(stack.len() - n[0] as usize);
            }
            "BLOCK" | "BRICK" => {
                if plan {
                    return Err("GDL_3D_COMMAND_IN_2D".into());
                }
                if n.iter().any(|x| *x <= 0.) {
                    return Err("GDL_NONPOSITIVE_BODY_SIZE".into());
                }
                let points = [
                    [0., 0., 0.],
                    [n[0], 0., 0.],
                    [n[0], n[1], 0.],
                    [0., n[1], 0.],
                    [0., 0., n[2]],
                    [n[0], 0., n[2]],
                    [n[0], n[1], n[2]],
                    [0., n[1], n[2]],
                ]
                .map(|p| current.transform_point3(DVec3::from_array(p)).to_array());
                for [a, b, c] in [
                    [0, 2, 1],
                    [0, 3, 2],
                    [4, 5, 6],
                    [4, 6, 7],
                    [0, 1, 5],
                    [0, 5, 4],
                    [1, 2, 6],
                    [1, 6, 5],
                    [2, 3, 7],
                    [2, 7, 6],
                    [3, 0, 4],
                    [3, 4, 7],
                ] {
                    let mut triangle = [points[a], points[b], points[c]];
                    if current.determinant() < 0. {
                        triangle.swap(1, 2);
                    }
                    self.push_triangle(DMat4::IDENTITY, triangle)?;
                }
            }
            "HOTSPOT" => self.output.hotspots_m.push(
                current
                    .transform_point3(DVec3::new(n[0], n[1], n[2]))
                    .to_array(),
            ),
            "HOTSPOT2" => self.output.hotspots_m.push(
                current
                    .transform_point3(DVec3::new(n[0], n[1], 0.))
                    .to_array(),
            ),
            "LINE2" | "RECT2" => {
                if !plan {
                    return Err("GDL_2D_COMMAND_IN_3D".into());
                }
                let transform = |x, y| {
                    let p = current.transform_point3(DVec3::new(x, y, 0.));
                    [p.x, p.y]
                };
                if op == "LINE2" {
                    self.output
                        .plan_lines_m
                        .push([transform(n[0], n[1]), transform(n[2], n[3])]);
                } else {
                    let p = [
                        transform(n[0], n[1]),
                        transform(n[2], n[1]),
                        transform(n[2], n[3]),
                        transform(n[0], n[3]),
                    ];
                    for i in 0..4 {
                        self.output.plan_lines_m.push([p[i], p[(i + 1) % 4]]);
                    }
                }
            }
            _ => unreachable!(),
        }
        if stack.len() > 1024 || self.output.triangles_m.len() > 100_000 {
            return Err("GDL_GEOMETRY_BUDGET".into());
        }
        Ok(false)
    }
}

include!("control.rs");

include!("metadata.rs");

include!("primitives.rs");

include!("solids.rs");

include!("runtime_values.rs");

pub(super) fn resolve_macro<'a>(
    library: &'a Library,
    caller: &Definition,
    name: &str,
) -> Result<&'a Definition, String> {
    let expected = caller
        .macros
        .iter()
        .find(|m| m.name.eq_ignore_ascii_case(name))
        .and_then(|m| m.main_guid.as_deref());
    let mut candidates = library
        .values()
        .filter(|d| d.name.eq_ignore_ascii_case(name))
        .filter(|d| expected.is_none_or(|id| id.eq_ignore_ascii_case(&d.main_guid)))
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        if expected.is_some() && library.values().any(|d| d.name.eq_ignore_ascii_case(name)) {
            return Err(format!("GDL_MACRO_IDENTITY_MISMATCH: {name}"));
        }
        return Err(format!("GDL_MACRO_UNRESOLVED_OR_AMBIGUOUS: {name}"));
    }
    candidates.sort_by_key(|d| (&d.main_guid, &d.xml_sha256));
    candidates.dedup_by(|a, b| {
        a.main_guid.eq_ignore_ascii_case(&b.main_guid) && a.xml_sha256 == b.xml_sha256
    });
    if candidates.len() != 1 {
        return Err(format!("GDL_MACRO_UNRESOLVED_OR_AMBIGUOUS: {name}"));
    }
    Ok(candidates[0])
}

include!("brep.rs");

include!("cuts.rs");

include!("swept.rs");

include!("revolved.rs");

include!("tube.rs");

include!("prismatic_cuts.rs");

include!("groups.rs");

include!("profiled.rs");

include!("polyoperations.rs");

include!("bent_prism.rs");
