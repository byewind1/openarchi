// Original GDL vertex/edge/face assembly. Buffers are local to a macro frame.
#[derive(Default)]
struct Brep {
    vertices: Vec<DVec3>,
    edges: Vec<[usize; 2]>,
    faces: Vec<Vec<i64>>,
    materials: Vec<Option<crate::surfaces::SurfaceId>>,
    vectors: Vec<DVec3>,
}
impl Vm<'_> {
    fn brep_primitive(
        &mut self,
        op: &str,
        args: &str,
        v: &Values,
        t: DMat4,
        plan: bool,
    ) -> Result<bool, String> {
        if ![
            "VERT", "TEVE", "EDGE", "PGON", "VECT", "BODY", "COOR", "COOR{2}", "COOR{3}", "BASE",
        ]
        .contains(&op)
        {
            return Ok(false);
        }
        if plan {
            return Err("GDL_3D_COMMAND_IN_2D".into());
        }
        let n = if args.trim().is_empty() {
            Vec::new()
        } else {
            self.numeric_arguments(args, v)?
        };
        match op {
            "BASE" => {
                if !n.is_empty() {
                    return Err("GDL_BASE_ARGUMENTS".into());
                }
                if !self.brep.faces.is_empty() {
                    return Err("GDL_BASE_PENDING_BODY".into());
                }
                self.brep = Brep::default();
            }
            "VERT" | "TEVE" => {
                if n.len() != if op == "VERT" { 3 } else { 5 } {
                    return Err("GDL_VERTEX_ARGUMENTS".into());
                }
                if self.brep.vertices.len() >= 65536 {
                    return Err("GDL_BREP_BUDGET".into());
                }
                self.brep
                    .vertices
                    .push(t.transform_point3(DVec3::new(n[0], n[1], n[2])));
            }
            "VECT" => {
                if n.len() != 3 {
                    return Err("GDL_VECTOR_ARGUMENTS".into());
                }
                self.brep.vectors.push(DVec3::new(n[0], n[1], n[2]));
            }
            "EDGE" => {
                if n.len() != 5
                    || n[..2].iter().any(|i| {
                        *i < 1. || i.fract() != 0. || *i as usize > self.brep.vertices.len()
                    })
                {
                    return Err("GDL_EDGE_ARGUMENTS".into());
                }
                if self.brep.edges.len() >= 100000 {
                    return Err("GDL_BREP_BUDGET".into());
                }
                self.brep.edges.push([n[0] as usize - 1, n[1] as usize - 1]);
            }
            "PGON" => {
                if n.len() < 6
                    || n[0] < 3.
                    || n[0].fract() != 0.
                    || n.len() != 3 + n[0] as usize
                    || n[3..].iter().any(|e| {
                        e.fract() != 0. || *e == 0. || e.abs() as usize > self.brep.edges.len()
                    })
                {
                    return Err("GDL_FACE_ARGUMENTS".into());
                }
                self.brep.materials.push(self.current_material);
                self.brep
                    .faces
                    .push(n[3..].iter().map(|v| *v as i64).collect());
            }
            "COOR{3}" => {
                if n.len() != 14 || n[0].fract() != 0. || n[1].fract() != 0. {
                    return Err("GDL_TEXTURE_COORDINATES".into());
                }
                let origin = DVec3::new(n[2], n[3], n[4]);
                let x = DVec3::new(n[5], n[6], n[7]) - origin;
                let y = DVec3::new(n[8], n[9], n[10]) - origin;
                let z = DVec3::new(n[11], n[12], n[13]) - origin;
                if x.cross(y).dot(z).abs() < 1e-18 {
                    return Err("GDL_TEXTURE_COORDINATE_FRAME_SINGULAR".into());
                }
                let warning = "GDL_TEXTURE_BINDING_REQUIRED".to_owned();
                if !self.output.warnings.contains(&warning) {
                    self.output.warnings.push(warning);
                }
            }
            "COOR" | "COOR{2}" => {
                if n.len() < 5 {
                    return Err("GDL_TEXTURE_COORDINATES".into());
                }
                let warning = "GDL_TEXTURE_BINDING_REQUIRED".to_owned();
                if !self.output.warnings.contains(&warning) {
                    self.output.warnings.push(warning);
                }
            }
            "BODY" => {
                if n.len() != 1 || n[0].fract() != 0. {
                    return Err("GDL_BODY_ARGUMENTS".into());
                }
                let body = std::mem::take(&mut self.brep);
                for (face, material) in body.faces.into_iter().zip(body.materials) {
                    let mut indices = Vec::new();
                    let mut end = None;
                    for edge in face {
                        let mut e = body.edges[edge.unsigned_abs() as usize - 1];
                        if edge < 0 {
                            e.swap(0, 1);
                        }
                        if end.is_some_and(|prev| prev != e[0]) {
                            return Err("GDL_DISCONNECTED_FACE".into());
                        }
                        indices.push(e[0]);
                        end = Some(e[1]);
                    }
                    if end != indices.first().copied() {
                        return Err("GDL_OPEN_FACE".into());
                    }
                    let points = indices
                        .into_iter()
                        .map(|i| body.vertices[i])
                        .collect::<Vec<_>>();
                    let origin = points[0];
                    let u = (points[1] - origin)
                        .try_normalize()
                        .ok_or("GDL_DEGENERATE_FACE")?;
                    let normal = points
                        .iter()
                        .skip(2)
                        .find_map(|p| u.cross(*p - origin).try_normalize())
                        .ok_or("GDL_DEGENERATE_FACE")?;
                    let y = normal.cross(u);
                    if points
                        .iter()
                        .any(|p| (*p - origin).dot(normal).abs() > 1e-7)
                    {
                        return Err("GDL_NONPLANAR_FACE".into());
                    }
                    let ring = geo::LineString::from(
                        points
                            .iter()
                            .map(|p| {
                                let d = *p - origin;
                                (d.dot(u), d.dot(y))
                            })
                            .collect::<Vec<_>>(),
                    );
                    let poly = geo::Polygon::new(ring, Vec::new());
                    use geo::Validation;
                    if !poly.is_valid() {
                        return Err("GDL_INVALID_FACE".into());
                    }
                    for tri in crate::derived_geometry::triangulate_with_boundary(&poly) {
                        let mut tri = tri.map(|p| (origin + u * p.x + y * p.y).to_array());
                        let a = DVec3::from_array(tri[0]);
                        if (DVec3::from_array(tri[1]) - a)
                            .cross(DVec3::from_array(tri[2]) - a)
                            .dot(normal)
                            < 0.
                        {
                            tri.swap(1, 2);
                        }
                        self.push_material_triangle(DMat4::IDENTITY, tri, material)?;
                    }
                }
            }
            _ => unreachable!(),
        }
        Ok(true)
    }
}
