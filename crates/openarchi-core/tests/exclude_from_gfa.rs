use openarchi_core::design_process::MassMetrics;
use openarchi_core::model::{Material, Point, Project, Shape, Story};
use openarchi_core::oadp::audit::{AuditArchitectureParams, audit_architecture};
use openarchi_core::program::{ProgramGraph, ProgramZoningBudget};

fn target() -> openarchi_core::automation::Target {
    openarchi_core::automation::Target {
        instance_id: "exclude-gfa-test".into(),
        project_id: "a".repeat(64),
        document_session_id: 1,
    }
}

fn slab_project(excluded: bool) -> (Project, u64) {
    let mut project = Project::default();
    project.stories.push(Story {
        id: 0,
        name: "Ground".into(),
        elevation: 0.0,
    });
    let id = project.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0., 0.),
            max: Point::new(12., 12.),
            thickness: 0.2,
            exclude_from_gfa: excluded,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    project.program_graph = ProgramGraph {
        spaces: vec![],
        relations: vec![],
        zoning_limits: Some(ProgramZoningBudget {
            max_total_area_m2: Some(100.0),
            max_far: None,
            max_coverage: None,
            circulation_allowance_pct: None,
        }),
        structural_intent: None,
    };
    (project, id)
}

fn issue_codes(project: &Project, revision: u64) -> Vec<String> {
    let params = AuditArchitectureParams {
        target: target(),
        expected_revision: revision,
        story: None,
        dimensions: Some(vec!["program".into()]),
        rule_pack: None,
        max_issues: Some(100),
    };
    let report = audit_architecture(project, revision, &params).unwrap();
    report["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|issue| issue["code"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn excluded_from_gfa_slab_is_deducted_from_audit_kpis_and_gfa_rule() {
    let (project, slab_id) = slab_project(false);
    let codes = issue_codes(&project, 1);
    assert!(
        codes.iter().any(|code| code == "ZONING_GFA_EXCEEDED"),
        "144 m2 slab must trigger GFA limit before exclusion: {codes:?}"
    );
    let params = AuditArchitectureParams {
        target: target(),
        expected_revision: 1,
        story: None,
        dimensions: Some(vec!["program".into()]),
        rule_pack: None,
        max_issues: Some(100),
    };
    let before = audit_architecture(&project, 1, &params).unwrap();
    assert_eq!(before["kpis"]["gfa_m2"], 144.0);
    assert_eq!(before["kpis"]["footprint_m2"], 144.0);

    let (mut excluded, _) = slab_project(false);
    if let Shape::Slab {
        exclude_from_gfa, ..
    } = &mut excluded.elements[0].shape
    {
        *exclude_from_gfa = true;
    }
    let codes_after = issue_codes(&excluded, 2);
    assert!(
        !codes_after.iter().any(|code| code == "ZONING_GFA_EXCEEDED"),
        "excluded site/water slab must not count toward GFA: {codes_after:?}"
    );
    let after = audit_architecture(&excluded, 2, &params).unwrap();
    assert_eq!(after["kpis"]["gfa_m2"], 0.0);
    assert_eq!(after["kpis"]["footprint_m2"], 0.0);
    // Geometry is still visible and editable, only area statistics are isolated.
    let element = excluded.elements.iter().find(|e| e.id == slab_id).unwrap();
    assert!(element.is_excluded_from_gfa());
    assert!(matches!(element.shape, Shape::Slab { .. }));
}

#[test]
fn excluded_concept_mass_is_deducted_from_mass_area_statistics() {
    let mut spec = openarchi_core::concept_mass::ConceptMassSpec::default();
    spec.outline = vec![
        Point::new(0., 0.),
        Point::new(4., 0.),
        Point::new(4., 3.),
        Point::new(0., 3.),
    ];
    spec.height = 3.0;
    let mut project = Project::default();
    project.stories.push(Story {
        id: 0,
        name: "Ground".into(),
        elevation: 0.0,
    });
    project.add(
        0,
        Material::Concrete,
        Shape::ConceptMass { spec: spec.clone() },
    );
    let mut excluded = spec;
    excluded.exclude_from_gfa = true;
    project.add(0, Material::Concrete, Shape::ConceptMass { spec: excluded });
    let metrics = MassMetrics::from_elements(&project.elements).unwrap();
    assert_eq!(metrics.masses, 1);
    assert!((metrics.footprint_sum_m2 - 12.0).abs() < 1e-6);
}
