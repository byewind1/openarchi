// Script-local immutable group geometry. Group names and opaque values are
// distinct from instance parameters, and never create another project model.
#[derive(Clone, Default)]
struct GroupGeometry {
    materials: std::sync::Arc<Vec<Option<crate::surfaces::SurfaceId>>>,
    triangles: std::sync::Arc<Vec<[[f64; 3]; 3]>>,
    lines: std::sync::Arc<Vec<[[f64; 3]; 2]>>,
}
struct GroupCapture {
    name: String,
    end: usize,
    start: usize,
    line_start: usize,
    hotspot_start: usize,
    stack: Vec<DMat4>,
    cuts: Vec<Cut>,
    cut_base: usize,
}
impl Vm<'_> {
    fn begin_group(
        &mut self,
        name: &str,
        end: usize,
        v: &Values,
        stack: &mut Vec<DMat4>,
    ) -> Result<GroupCapture, String> {
        if self.script_type != 3 {
            return Err("GDL_GROUP_CONTEXT".into());
        }
        let name = value(name, v)?.text()?.to_owned();
        if self.group_names.contains_key(&name) {
            return Err("GDL_GROUP_NAME_REUSED".into());
        }
        Ok(GroupCapture {
            name,
            end,
            start: self.output.triangles_m.len(),
            line_start: self.output.model_lines_m.len(),
            hotspot_start: self.output.hotspots_m.len(),
            stack: std::mem::replace(stack, vec![DMat4::IDENTITY]),
            cuts: std::mem::take(&mut self.cuts),
            cut_base: std::mem::replace(&mut self.cut_base, 0),
        })
    }
    fn end_group(&mut self, capture: GroupCapture, stack: &mut Vec<DMat4>) -> Result<(), String> {
        while !self.cuts.is_empty() {
            self.close_cut()?;
        }
        let geometry = GroupGeometry {
            triangles: self.output.triangles_m.split_off(capture.start).into(),
            materials: self
                .output
                .triangle_materials
                .split_off(capture.start)
                .into(),
            lines: self
                .output
                .model_lines_m
                .split_off(capture.line_start)
                .into(),
        };
        self.output.hotspots_m.truncate(capture.hotspot_start);
        *stack = capture.stack;
        self.cuts = capture.cuts;
        self.cut_base = capture.cut_base;
        let id = self.store_group(geometry)?;
        self.group_names.insert(capture.name, id);
        Ok(())
    }
    fn store_group(&mut self, geometry: GroupGeometry) -> Result<u64, String> {
        if self.groups.len() >= 128
            || self
                .groups
                .values()
                .map(|g| g.triangles.len())
                .sum::<usize>()
                + geometry.triangles.len()
                > 200000
        {
            return Err("GDL_GROUP_MEMORY_BUDGET".into());
        }
        let id = self.next_group_id;
        self.next_group_id += 1;
        self.groups.insert(id, geometry);
        Ok(id)
    }
    fn group_id(&self, v: Value) -> Result<u64, String> {
        let id = match v {
            Value::Group(id) => id,
            Value::Text(name) => *self
                .group_names
                .get(&name)
                .ok_or_else(|| format!("GDL_GROUP_NOT_FOUND: {name}"))?,
            _ => return Err("GDL_EXPECTED_GROUP".into()),
        };
        if !self.groups.contains_key(&id) {
            return Err("GDL_GROUP_EXPIRED".into());
        }
        Ok(id)
    }
    fn group_value(&mut self, source: &str, v: &Values, depth: usize) -> Result<Value, String> {
        if depth > 16 {
            return Err("GDL_GROUP_EXPRESSION_DEPTH".into());
        }
        let source = source.trim();
        let Some(start) = source.find('(').filter(|_| source.ends_with(')')) else {
            return value(source, v);
        };
        let op = source[..start].trim().to_ascii_uppercase();
        let operation = match op.as_str() {
            "ADDGROUP" | "ADDGROUP{2}" | "ADDGROUP{3}" => manifold_rust::types::OpType::Add,
            "SUBGROUP" | "SUBGROUP{2}" | "SUBGROUP{3}" => manifold_rust::types::OpType::Subtract,
            "ISECTGROUP" | "ISECTGROUP{2}" | "ISECTGROUP{3}" => {
                manifold_rust::types::OpType::Intersect
            }
            _ => return value(source, v),
        };
        let args = arguments(&source[start + 1..source.len() - 1])?;
        if args.len() != if op.contains('{') { 5 } else { 2 }
            && !(op.contains('{') && args.len() == 6)
        {
            return Err("GDL_GROUP_ARGUMENTS".into());
        }
        let a = self.group_value(args[0], v, depth + 1)?;
        let a = self.group_id(a)?;
        let b = self.group_value(args[1], v, depth + 1)?;
        let b = self.group_id(b)?;
        if op.contains('{') {
            for arg in &args[2..] {
                expression(arg, v)?;
            }
            let warning = "GDL_GROUP_ATTRIBUTES_BINDING_REQUIRED".to_owned();
            if !self.output.warnings.contains(&warning) {
                self.output.warnings.push(warning);
            }
        }
        let a = self.groups.get(&a).unwrap().clone();
        let b = self.groups.get(&b).unwrap().clone();
        if !a.lines.is_empty() || !b.lines.is_empty() {
            return Err("GDL_GROUP_WIREFRAME_BOOLEAN_UNVERIFIED".into());
        }
        let material = uniform_material(a.materials.iter().chain(b.materials.iter()).copied())?;
        let triangles = self.evaluate_boolean(&a.triangles, &b.triangles, operation)?;
        Ok(Value::Group(self.store_group(GroupGeometry {
            materials: vec![material; triangles.len()].into(),
            triangles: triangles.into(),
            lines: Default::default(),
        })?))
    }
}

// Until kernel face provenance is exposed, refuse mixed attributed booleans.
// Existing unbound geometry remains valid; no guessed nearest-face assignment.
fn uniform_material(
    values: impl Iterator<Item = Option<crate::surfaces::SurfaceId>>,
) -> Result<Option<crate::surfaces::SurfaceId>, String> {
    let mut values = values;
    let first = values.next().flatten();
    if values.any(|v| v != first) {
        return Err("GDL_MIXED_MATERIAL_BOOLEAN_UNVERIFIED".into());
    }
    Ok(first)
}
