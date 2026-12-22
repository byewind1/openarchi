// GDL cut scopes reuse OA's exact boundary/cap clipping, never an AABB proxy.
struct Cut {
    start: usize,
    line_start: usize,
    shape: CutShape,
}
enum CutShape {
    Plane(crate::cutaway::CuttingPlane),
    Prism(PrismaticCut),
}
impl Vm<'_> {
    fn close_cut(&mut self) -> Result<(), String> {
        if self.cuts.len() <= self.cut_base {
            return Err("GDL_CUT_STACK_UNDERFLOW".into());
        }
        let cut = self.cuts.pop().unwrap();
        if self.output.model_lines_m.len() != cut.line_start {
            return Err("GDL_CUT_WIREFRAME_UNVERIFIED".into());
        }
        let material =
            uniform_material(self.output.triangle_materials[cut.start..].iter().copied())?;
        if let CutShape::Prism(prism) = cut.shape {
            let source = self.output.triangles_m[cut.start..].to_vec();
            let result = if source.is_empty() {
                Vec::new()
            } else {
                if coplanar_surface(&source) {
                    subtract_planar_surface(&prism, &source)?
                } else {
                    let cutter = prism_cut_mesh(&prism, &source)?;
                    self.evaluate_boolean(
                        &source,
                        &cutter,
                        if prism.intersection {
                            manifold_rust::types::OpType::Intersect
                        } else {
                            manifold_rust::types::OpType::Subtract
                        },
                    )?
                }
            };
            self.output.triangles_m.truncate(cut.start);
            self.output.triangle_materials.truncate(cut.start);
            self.output
                .triangle_materials
                .extend(vec![material; result.len()]);
            self.output.triangles_m.extend(result);
            return Ok(());
        }
        let CutShape::Plane(plane) = cut.shape else {
            unreachable!()
        };
        let source = self.output.triangles_m[cut.start..]
            .iter()
            .map(|t| t.map(DVec3::from_array))
            .collect::<Vec<_>>();
        let mut result = Vec::new();
        for (triangles, closed) in surface_components(&source)? {
            let mesh = crate::derived_geometry::SurfaceMesh {
                triangles,
                edges: Vec::new(),
            };
            let clipped = crate::cutaway_geometry::clip_mesh(&mesh, &[plane.clone()], closed)
                .map_err(|e| format!("GDL_CUT_FAILED: {e}"))?;
            result.extend(
                clipped
                    .triangles
                    .into_iter()
                    .map(|t| t.points.map(|p| p.to_array())),
            );
        }
        self.output.triangles_m.truncate(cut.start);
        self.output.triangle_materials.truncate(cut.start);
        for t in result {
            self.push_material_triangle(DMat4::IDENTITY, t, material)?;
        }
        Ok(())
    }
    fn cut_primitive(
        &mut self,
        op: &str,
        args: &str,
        v: &Values,
        t: DMat4,
        plan: bool,
    ) -> Result<bool, String> {
        if ![
            "CUTPLANE",
            "CUTPLANE{2}",
            "CUTPLANE{3}",
            "CUTEND",
            "CUTPOLY",
            "CUTPOLYA",
            "CUTFORM",
            "CUTFORM{2}",
        ]
        .contains(&op)
        {
            return Ok(false);
        }
        if plan || self.script_type != 3 {
            return Err("GDL_CUT_CONTEXT".into());
        }
        if op == "CUTEND" {
            if !args.is_empty() {
                return Err("GDL_CUTEND_ARGUMENTS".into());
            }
            self.close_cut()?;
            return Ok(true);
        }
        if ["CUTPOLY", "CUTPOLYA", "CUTFORM", "CUTFORM{2}"].contains(&op) {
            if self.cuts.len() >= 64 {
                return Err("GDL_CUT_STACK_LIMIT".into());
            }
            let prism = self.parse_prismatic_cut(op, args, v, t)?;
            self.cuts.push(Cut {
                start: self.output.triangles_m.len(),
                line_start: self.output.model_lines_m.len(),
                shape: CutShape::Prism(prism),
            });
            let warning = "GDL_CUT_ATTRIBUTES_BINDING_REQUIRED".to_owned();
            if !self.output.warnings.contains(&warning) {
                self.output.warnings.push(warning);
            }
            return Ok(true);
        }
        let n = if args.trim().is_empty() {
            Vec::new()
        } else {
            self.numeric_arguments(args, v)?
        };
        if n.len() > 5 || self.cuts.len() >= 64 {
            return Err("GDL_CUT_ARGUMENTS".into());
        }
        let (normal, offset) = if n.is_empty() {
            (DVec3::Z, 0.)
        } else if n.len() == 1 || op == "CUTPLANE{2}" && n.len() == 2 {
            let a = n[0].to_radians();
            (DVec3::new(0., -a.sin(), a.cos()), 0.)
        } else if n.len() == 2 {
            let (x, y) = (n[0], n[1]);
            if x == 0. && y == 0. {
                (DVec3::Z, 0.)
            } else if x == 0. {
                (DVec3::new(0., y.signum(), 0.), y.abs())
            } else if y == 0. {
                (DVec3::new(x.signum(), 0., 0.), x.abs())
            } else {
                (DVec3::new(1. / x, 1. / y, 0.), 1.)
            }
        } else {
            let zeros = n[..3].iter().filter(|n| **n == 0.).count();
            if zeros >= 2 {
                return Err("GDL_UNDEFINED_CUTPLANE".into());
            }
            if zeros == 1 {
                let axis = n[..3].iter().position(|n| *n == 0.).unwrap();
                let mut normal = DVec3::ZERO;
                normal[axis] = 1.;
                (normal, 0.)
            } else {
                (DVec3::new(1. / n[0], 1. / n[1], 1. / n[2]), 1.)
            }
        };
        let reverse = n.len() == 4 || op == "CUTPLANE{3}" && n.len() == 5;
        let side = if reverse { n[3] } else { 0. };
        if side != 0. && side != 1. {
            return Err("GDL_CUT_SIDE".into());
        }
        let equation =
            t.inverse().transpose() * glam::DVec4::new(normal.x, normal.y, normal.z, -offset);
        let sign = if side == 0. { 1. } else { -1. };
        let normal = equation.truncate() * sign;
        let plane = crate::cutaway::CuttingPlane::new(
            self.cuts.len() as u64 + 1,
            normal.to_array(),
            -equation.w * sign,
        )?;
        self.cuts.push(Cut {
            start: self.output.triangles_m.len(),
            line_start: self.output.model_lines_m.len(),
            shape: CutShape::Plane(plane),
        });
        Ok(true)
    }
}

// Classify connected components by shared edges. Open surfaces receive no
// invented cap; closed bodies retain solid cut faces even in a mixed scope.
fn surface_components(triangles: &[[DVec3; 3]]) -> Result<Vec<(Vec<[DVec3; 3]>, bool)>, String> {
    let mut vertices = BTreeMap::new();
    let mut edges = BTreeMap::<(usize, usize), Vec<usize>>::new();
    let mut parent = (0..triangles.len()).collect::<Vec<_>>();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for (i, triangle) in triangles.iter().enumerate() {
        let mut ids = [0; 3];
        for (j, p) in triangle.iter().enumerate() {
            if !p.is_finite() {
                return Err("GDL_NONFINITE_GEOMETRY".into());
            }
            let key = p.to_array().map(|n| (n * 1e9).round() as i64);
            let next = vertices.len();
            ids[j] = *vertices.entry(key).or_insert(next);
        }
        for (a, b) in [(ids[0], ids[1]), (ids[1], ids[2]), (ids[2], ids[0])] {
            if a == b {
                continue;
            }
            let touching = edges.entry((a.min(b), a.max(b))).or_default();
            if let Some(&other) = touching.first() {
                let a = root(&mut parent, i);
                let b = root(&mut parent, other);
                parent[a] = b;
            }
            touching.push(i);
        }
    }
    let mut components = BTreeMap::<usize, (Vec<[DVec3; 3]>, bool)>::new();
    for (i, triangle) in triangles.iter().enumerate() {
        components
            .entry(root(&mut parent, i))
            .or_insert_with(|| (Vec::new(), true))
            .0
            .push(*triangle);
    }
    for touching in edges.values() {
        // Distinct closed bodies may share a coincident edge in one cut scope.
        if touching.len() % 2 != 0 {
            components
                .get_mut(&root(&mut parent, touching[0]))
                .unwrap()
                .1 = false;
        }
    }
    Ok(components.into_values().collect())
}
