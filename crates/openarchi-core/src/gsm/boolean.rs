//! Bounded f64 adapter to the independent Rust solid kernel. No project state,
//! files, global engine configuration, or Archicad runtime is involved.
use manifold_rust::{
    cancel::CancelToken,
    manifold::Manifold,
    progress::ProgressReporter,
    types::{BooleanEngine, Error, MeshGL64, OpType},
};
use std::{collections::BTreeMap, time::Instant};

pub(super) type Triangles = Vec<[[f64; 3]; 3]>;
fn import(triangles: &[[[f64; 3]; 3]]) -> Result<Manifold, String> {
    if triangles.len() > 20000 {
        return Err("GDL_BOOLEAN_INPUT_BUDGET".into());
    }
    let mut mesh = MeshGL64 {
        num_prop: 3,
        ..Default::default()
    };
    let mut vertices = BTreeMap::new();
    for tri in triangles {
        let mut indices = [0; 3];
        for (i, p) in tri.iter().enumerate() {
            if p.iter().any(|x| !x.is_finite()) {
                return Err("GDL_BOOLEAN_NONFINITE".into());
            }
            let key = p.map(|x| if x == 0. { 0 } else { x.to_bits() });
            let index = *vertices.entry(key).or_insert_with(|| {
                let i = mesh.vert_properties.len() / 3;
                mesh.vert_properties.extend(p);
                i as u64
            });
            indices[i] = index;
        }
        if indices[0] == indices[1] || indices[1] == indices[2] || indices[2] == indices[0] {
            continue;
        }
        mesh.tri_verts.extend(indices);
    }
    let solid = Manifold::from_mesh_gl64_robust(&mesh);
    if solid.status() != Error::NoError {
        return Err(format!("GDL_BOOLEAN_INVALID_SOLID: {:?}", solid.status()));
    }
    Ok(solid)
}

#[cfg(test)]
fn boolean(
    a: &[[[f64; 3]; 3]],
    b: &[[[f64; 3]; 3]],
    operation: OpType,
) -> Result<Triangles, String> {
    boolean_limited(
        a,
        b,
        operation,
        Instant::now() + std::time::Duration::from_secs(3),
    )
}
pub(super) fn boolean_limited(
    a: &[[[f64; 3]; 3]],
    b: &[[[f64; 3]; 3]],
    operation: OpType,
    deadline: Instant,
) -> Result<Triangles, String> {
    if Instant::now() >= deadline {
        return Err("GDL_TIME_BUDGET".into());
    }
    let a = import(a)?;
    let b = import(b)?;
    let token = CancelToken::new();
    let interrupt = token.clone();
    let reporter = ProgressReporter::new(move |_, _| {
        if Instant::now() >= deadline {
            interrupt.cancel();
        }
    });
    let result = a.boolean_with_engine_and_progress(
        &b,
        operation,
        BooleanEngine::Auto,
        Some(&token),
        Some(&reporter),
    );
    if Instant::now() >= deadline {
        return Err("GDL_TIME_BUDGET".into());
    }
    if result.status() != Error::NoError {
        return Err(format!("GDL_BOOLEAN_FAILED: {:?}", result.status()));
    }
    if result.num_tri() > 100000 {
        return Err("GDL_GEOMETRY_BUDGET".into());
    }
    let mesh = result.get_mesh_gl64(-1);
    Ok(mesh
        .tri_verts
        .chunks_exact(3)
        .map(|t| {
            [
                mesh.get_vert_pos(t[0] as usize),
                mesh.get_vert_pos(t[1] as usize),
                mesh.get_vert_pos(t[2] as usize),
            ]
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use manifold_rust::linalg::Vec3;
    fn cube(size: f64) -> Triangles {
        let mesh = Manifold::cube(Vec3::new(size, size, size), false).get_mesh_gl64(-1);
        mesh.tri_verts
            .chunks_exact(3)
            .map(|i| {
                [
                    mesh.get_vert_pos(i[0] as usize),
                    mesh.get_vert_pos(i[1] as usize),
                    mesh.get_vert_pos(i[2] as usize),
                ]
            })
            .collect()
    }
    fn volume(t: &Triangles) -> f64 {
        t.iter()
            .map(|p| {
                let [a, b, c] = p.map(glam::DVec3::from_array);
                a.dot(b.cross(c)) / 6.
            })
            .sum()
    }
    #[test]
    fn subtracts_closed_solids_and_rejects_open_input_without_fake_empty_success() {
        let outer = cube(2.);
        let mut hole = cube(1.);
        for p in hole.iter_mut().flatten() {
            for c in p {
                *c += 0.5;
            }
        }
        let cut = boolean(&outer, &hole, OpType::Subtract).unwrap();
        assert!((volume(&cut) - 7.).abs() < 1e-10);
        assert!(boolean(&outer[..11], &hole, OpType::Subtract).is_err());
        assert!(
            boolean(&outer, &outer, OpType::Subtract)
                .unwrap()
                .is_empty()
        );
        assert!((volume(&boolean(&outer, &hole, OpType::Intersect).unwrap()) - 1.).abs() < 1e-10);
    }
}
