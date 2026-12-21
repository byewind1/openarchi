use super::*;

fn perspective() -> CameraSpec {
    CameraSpec {
        eye_m: [0., 0., 10.],
        target_m: [0., 0., 0.],
        up: [0., 1., 0.],
        projection: Projection::Perspective {
            vertical_fov_degrees: 90.,
        },
        near_m: 1.,
        far_m: 101.,
    }
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} != {b}");
}

fn vector(a: [f64; 3], b: [f64; 3]) {
    for (a, b) in a.into_iter().zip(b) {
        close(a, b);
    }
}

#[test]
fn perspective_known_planes_and_sizing() {
    let camera = perspective();
    vector(camera.world_to_view([2., 3., 0.]).unwrap(), [2., 3., -10.]);
    vector(camera.project([0., 0., 9.], 2.).unwrap().ndc, [0., 0., 0.]);
    vector(
        camera.project([0., 0., -91.], 2.).unwrap().ndc,
        [0., 0., 1.],
    );
    let p = camera.project([10., 5., 0.], 2.).unwrap();
    close(p.ndc[0], 0.5);
    close(p.ndc[1], 0.5);
    assert!(p.inside_frustum);
    assert!(!camera.project([0., 0., 11.], 2.).unwrap().inside_frustum);
    assert!(!camera.project([0., 0., -92.], 2.).unwrap().inside_frustum);
    assert!(camera.project([0., 0., 10.], 2.).is_err());
    close(camera.project([10., 0., -10.], 2.).unwrap().ndc[0], 0.25);
}

#[test]
fn perspective_rays_use_near_and_far_not_eye_or_infinity() {
    let camera = perspective();
    for ndc in [[0., 0.], [-1., -1.], [1., -1.], [1., 1.], [-1., 1.]] {
        let ray = camera.ray(ndc, 2.).unwrap();
        let origin = DVec3::from_array(ray.origin_m);
        let direction = DVec3::from_array(ray.direction);
        close(direction.length(), 1.);
        let end = origin + direction * ray.t_max_m;
        vector(
            camera.project(origin.to_array(), 2.).unwrap().ndc,
            [ndc[0], ndc[1], 0.],
        );
        vector(
            camera.project(end.to_array(), 2.).unwrap().ndc,
            [ndc[0], ndc[1], 1.],
        );
    }
    vector(camera.ray([0., 0.], 1.).unwrap().origin_m, [0., 0., 9.]);
    close(camera.ray([0., 0.], 1.).unwrap().t_max_m, 100.);
}

#[test]
fn orthographic_rays_are_parallel_and_sizing_is_depth_independent() {
    let mut camera = perspective();
    camera.projection = Projection::Orthographic {
        vertical_span_m: 8.,
    };
    let a = camera.project([4., 2., 0.], 2.).unwrap();
    let b = camera.project([4., 2., -10.], 2.).unwrap();
    close(a.ndc[0], 0.5);
    close(a.ndc[1], 0.5);
    close(a.ndc[0], b.ndc[0]);
    close(a.ndc[1], b.ndc[1]);
    let ray = camera.ray([1., 1.], 2.).unwrap();
    vector(ray.origin_m, [8., 4., 9.]);
    vector(ray.direction, [0., 0., -1.]);
    close(ray.t_max_m, 100.);
    vector(
        camera.project([8., 4., -91.], 2.).unwrap().ndc,
        [1., 1., 1.],
    );
}

#[test]
fn view_and_projection_matrices_match_independent_point_mapping() {
    let mut camera = perspective();
    camera.eye_m = [30., -20., 15.];
    camera.target_m = [2., 4., 6.];
    camera.up = [0., 0., 1.];
    for projection in [
        Projection::Perspective {
            vertical_fov_degrees: 56.,
        },
        Projection::Orthographic {
            vertical_span_m: 40.,
        },
    ] {
        camera.projection = projection;
        let snapshot = camera.snapshot(1.7).unwrap();
        let v = DMat4::from_cols_array_2d(&snapshot.view);
        let vp = DMat4::from_cols_array_2d(&snapshot.view_projection);
        for p in [[2., 4., 6.], [4., 8., 9.], [0., 0., 0.]] {
            vector(
                v.transform_point3(DVec3::from_array(p)).to_array(),
                camera.world_to_view(p).unwrap(),
            );
            vector(
                vp.project_point3(DVec3::from_array(p)).to_array(),
                camera.project(p, 1.7).unwrap().ndc,
            );
        }
    }
}

#[test]
fn aspect_changes_projection_without_moving_authoritative_pose() {
    let camera = perspective();
    let a = camera.snapshot(0.5).unwrap();
    let b = camera.snapshot(2.).unwrap();
    assert_eq!(a.eye_m, b.eye_m);
    assert_eq!(a.target_m, b.target_m);
    assert_eq!(a.view, b.view);
    close(a.projection[0][0], b.projection[0][0] * 4.);
    assert_eq!(a.projection[1], b.projection[1]);
}

#[test]
fn up_can_roll_camera_and_top_view_is_not_a_degenerate_pose() {
    let mut camera = perspective();
    camera.up = [1., 0., 0.];
    let snapshot = camera.snapshot(1.).unwrap();
    vector(snapshot.right, [0., -1., 0.]);
    vector(snapshot.up, [1., 0., 0.]);
    vector(camera.world_to_view([2., 3., 0.]).unwrap(), [-3., 2., -10.]);
    camera.up = [0., 0., 1.];
    assert!(camera.validate().is_err());
}

#[test]
fn large_translation_preserves_local_projection_and_ray_direction() {
    let base = perspective();
    let shift = DVec3::new(900_000., -900_000., 500_000.);
    let mut shifted = base.clone();
    shifted.eye_m = (DVec3::from_array(base.eye_m) + shift).to_array();
    shifted.target_m = (DVec3::from_array(base.target_m) + shift).to_array();
    vector(
        shifted
            .project((shift + DVec3::new(1., 2., 0.)).to_array(), 2.)
            .unwrap()
            .ndc,
        base.project([1., 2., 0.], 2.).unwrap().ndc,
    );
    vector(
        shifted.ray([0.25, -0.5], 2.).unwrap().direction,
        base.ray([0.25, -0.5], 2.).unwrap().direction,
    );
}

#[test]
fn legacy_capture_matches_current_matrix_but_fixes_the_eye_on_resize() {
    let legacy = crate::geometry::Camera::default();
    for aspect in [0.3, 1., 2.5] {
        let saved = CameraSpec::from_legacy(&legacy, aspect).unwrap();
        vector(saved.eye_m, legacy.eye(aspect).to_array());
        let actual = saved.snapshot(aspect).unwrap().view_projection;
        for (a, b) in actual
            .into_iter()
            .flatten()
            .zip(legacy.matrix(aspect).to_cols_array())
        {
            close(a, b);
        }
        assert_eq!(
            saved.snapshot(0.5).unwrap().eye_m,
            saved.snapshot(2.).unwrap().eye_m
        );
    }
    assert_ne!(legacy.eye(0.5), legacy.eye(2.));
}

#[test]
fn degenerate_and_over_budget_inputs_refuse_without_clamping() {
    let mut candidates = Vec::new();
    let base = perspective();
    let mut c = base.clone();
    c.target_m = c.eye_m;
    candidates.push(c);
    let mut c = base.clone();
    c.eye_m[0] = f64::NAN;
    candidates.push(c);
    let mut c = base.clone();
    c.eye_m[0] = MAX_COORDINATE_M + 1.;
    candidates.push(c);
    let mut c = base.clone();
    c.up = [0., 0., 0.];
    candidates.push(c);
    let mut c = base.clone();
    c.up = [0., 2., 0.];
    candidates.push(c);
    let mut c = base.clone();
    c.up = [0., 1e-8, 1.];
    candidates.push(c);
    let mut c = base.clone();
    c.near_m = 0.;
    candidates.push(c);
    let mut c = base.clone();
    c.far_m = c.near_m;
    candidates.push(c);
    let mut c = base.clone();
    c.far_m = f64::INFINITY;
    candidates.push(c);
    let mut c = base.clone();
    c.near_m = 0.0001;
    c.far_m = 100_000.;
    candidates.push(c);
    let mut c = base.clone();
    c.projection = Projection::Perspective {
        vertical_fov_degrees: 180.,
    };
    candidates.push(c);
    let mut c = base.clone();
    c.projection = Projection::Orthographic {
        vertical_span_m: 0.,
    };
    candidates.push(c);
    for camera in candidates {
        assert!(camera.validate().is_err(), "accepted {camera:?}");
        assert!(camera.snapshot(1.).is_err());
        assert!(camera.ray([0., 0.], 1.).is_err());
    }
    for aspect in [0., 0.001, 101., f64::NAN] {
        assert!(base.snapshot(aspect).is_err());
    }
    assert!(base.ray([1.001, 0.], 1.).is_err());
    assert!(base.ray([f64::NAN, 0.], 1.).is_err());
}

#[test]
fn authoritative_parameters_roundtrip_and_reject_unknown_fields() {
    let camera = perspective();
    let json = serde_json::to_value(&camera).unwrap();
    assert_eq!(
        serde_json::from_value::<CameraSpec>(json.clone()).unwrap(),
        camera
    );
    let mut unknown = json.clone();
    unknown["span"] = serde_json::json!(10);
    assert!(serde_json::from_value::<CameraSpec>(unknown).is_err());
    let mut mixed = json;
    mixed["projection"]["vertical_span_m"] = serde_json::json!(10);
    assert!(serde_json::from_value::<CameraSpec>(mixed).is_err());
}

#[test]
fn pathological_thin_depth_slabs_refuse_instead_of_returning_misleading_frustum_results() {
    let mut camera = perspective();
    camera.eye_m = [0., 0., 0.];
    camera.target_m = [0., 0., -1.];
    for projection in [
        Projection::Perspective {
            vertical_fov_degrees: 90.,
        },
        Projection::Orthographic {
            vertical_span_m: 8.,
        },
    ] {
        camera.projection = projection;
        for (near, far) in [
            (0.1_f64, 0.1_f64.next_up()),
            (0.1, 0.1000005),
            (1000., 1000.0005),
        ] {
            camera.near_m = near;
            camera.far_m = far;
            let original = camera.clone();
            assert!(camera.validate().is_err());
            assert!(camera.snapshot(1.).is_err());
            assert!(camera.project([0., 0., -far], 1.).is_err());
            assert!(camera.ray([0., 0.], 1.).is_err());
            assert_eq!(
                camera, original,
                "Rejection must not silently widen the saved slab"
            );
        }
    }
}

#[test]
fn supported_thin_depth_slabs_keep_matrix_and_ray_endpoints_consistent() {
    let mut camera = perspective();
    camera.eye_m = [0., 0., 0.];
    camera.target_m = [0., 0., -1.];
    for projection in [
        Projection::Perspective {
            vertical_fov_degrees: 56.,
        },
        Projection::Orthographic {
            vertical_span_m: 8.,
        },
    ] {
        camera.projection = projection;
        for (near, far) in [(0.1, 0.100002), (1000., 1000.01)] {
            camera.near_m = near;
            camera.far_m = far;
            camera.validate().unwrap();
            let matrix = DMat4::from_cols_array_2d(&camera.snapshot(1.7).unwrap().view_projection);
            close(matrix.project_point3(DVec3::new(0., 0., -near)).z, 0.);
            close(matrix.project_point3(DVec3::new(0., 0., -far)).z, 1.);
            let ray = camera.ray([0.2, -0.3], 1.7).unwrap();
            let origin = DVec3::from_array(ray.origin_m);
            let end = origin + DVec3::from_array(ray.direction) * ray.t_max_m;
            close(-origin.z, near);
            close(-end.z, far);
            vector(
                camera.project(end.to_array(), 1.7).unwrap().ndc,
                [0.2, -0.3, 1.],
            );
        }
    }
}
