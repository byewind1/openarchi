//! P5.5-B acceptance: sharded copy-on-write headers and the in-memory
//! concurrent branch sandbox.
//!
//! Run with:
//! `./scripts/cargo.sh test --locked -p openarchi-core --test p55_cow_branch -- --nocapture`

use openarchi_core::{
    branch_store::{BranchDiff, BranchError, BranchSandbox, HeaderDomain, ShardedHeader},
    command::ProjectHeader,
    model::{Element, Material, Point, Project, Shape},
};
use std::{
    hint::black_box,
    sync::Arc,
    time::{Duration, Instant},
};

fn walls(count: usize) -> Project {
    let mut project = Project::default();
    for index in 0..count {
        let x = (index % 20) as f64 * 3.0;
        let y = (index / 20) as f64 * 3.0;
        project.add(
            0,
            Material::Plaster,
            Shape::Wall {
                start: Point::new(x, y),
                end: Point::new(x + 2.0, y),
                thickness: 0.2,
                height: 3.0,
            },
        );
    }
    project
}

/// A header with every field deliberately distinguishable so a swapped or
/// dropped field cannot hide behind equal defaults.
fn distinctive_project() -> Project {
    let mut project = walls(8);
    project.schema_version += 1;
    project.name = "Shard Roundtrip".to_string();
    project.next_id = 4242;
    project.edit_state.locked.insert(7);
    project.edit_state.suspend_groups = true;
    project.transfer_settings.active = 0;
    project.stories.push(openarchi_core::model::Story {
        id: 1,
        name: "First".to_string(),
        elevation: 3.2,
    });
    project
        .guides
        .push(openarchi_core::guides::PersistentGuide {
            story: 0,
            primitive: openarchi_core::guides::GuidePrimitive::Segment {
                start: Point::new(0.0, 0.0),
                end: Point::new(5.0, 0.0),
            },
        });
    project.grid_settings.main_spacing_x = 1.25;
    project.guide_settings.divisions = 3;
    project.plan_options.orientation_degrees = 17.5;
    project.design_options.create("North wing".to_string());
    project.surfaces.next_id += 9;
    project
        .schedules
        .push(openarchi_core::schedule::ScheduleDefinition::default());
    project
}

fn assert_header_eq(left: &ProjectHeader, right: &ProjectHeader) {
    assert_eq!(left.schema_version, right.schema_version);
    assert_eq!(left.name, right.name);
    assert_eq!(left.next_id, right.next_id);
    assert_eq!(left.edit_state, right.edit_state);
    assert_eq!(left.transfer_settings, right.transfer_settings);
    assert_eq!(left.stories, right.stories);
    assert_eq!(left.site, right.site);
    assert_eq!(left.grid_settings, right.grid_settings);
    assert_eq!(left.guide_settings, right.guide_settings);
    assert_eq!(left.guides, right.guides);
    assert_eq!(left.layers, right.layers);
    assert_eq!(left.surfaces, right.surfaces);
    assert_eq!(left.drawings, right.drawings);
    assert_eq!(left.schedules, right.schedules);
    assert_eq!(left.plan_options, right.plan_options);
    assert_eq!(left.design_options, right.design_options);
    assert_eq!(left.gsm_libraries, right.gsm_libraries);
    assert_eq!(left.script_records, right.script_records);
    assert_eq!(left.design_process, right.design_process);
    assert_eq!(left.evidence, right.evidence);
    assert_eq!(left.rules, right.rules);
    assert_eq!(left.program, right.program);
}

fn moved_wall(element: &Element, delta: f64) -> Element {
    let mut copy = element.clone();
    if let Shape::Wall { start, end, .. } = &mut copy.shape {
        start.x += delta;
        end.x += delta;
    } else {
        panic!("expected wall element");
    }
    copy
}

fn elapsed_ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

#[test]
fn sharded_header_roundtrip_preserves_all_22_fields() {
    let project = distinctive_project();
    let header = ProjectHeader::capture(&project);
    let sharded = ShardedHeader::from_header(&header);

    let restored = sharded.to_header();
    assert_header_eq(&header, &restored);
    assert_eq!(header, restored);

    let mut materialized = project.clone();
    materialized.name = String::new();
    sharded.apply_to_project(&mut materialized);
    assert_eq!(
        ProjectHeader::capture(&materialized),
        header,
        "applying the sharded header back into a Project must restore all 22 fields"
    );

    assert_eq!(
        sharded.changed_domains(&ShardedHeader::from_project(&project)),
        Vec::new()
    );
}

#[test]
fn fork_shares_subdomain_and_element_arcs_until_written() {
    let project = walls(240);
    let sandbox = BranchSandbox::new(&project);
    let base_header = sandbox.base_header().unwrap();
    let branch = sandbox.fork("surfaces-only").unwrap();

    let before = sandbox.header(&branch).unwrap();
    assert!(Arc::ptr_eq(before.core(), base_header.core()));
    assert!(Arc::ptr_eq(before.spatial(), base_header.spatial()));
    assert!(Arc::ptr_eq(before.views(), base_header.views()));
    assert!(Arc::ptr_eq(before.governance(), base_header.governance()));

    let untouched_element = sandbox.base_element(200).unwrap().unwrap();
    let branch_element = sandbox.element(&branch, 200).unwrap().unwrap();
    assert!(Arc::ptr_eq(&untouched_element, &branch_element));
    assert_eq!(sandbox.base_element_count().unwrap(), 240);

    sandbox
        .edit_header(&branch, |header| {
            let surfaces = &mut header.spatial_mut().surfaces;
            surfaces.next_id += 1;
        })
        .unwrap();

    let after = sandbox.header(&branch).unwrap();
    assert!(Arc::ptr_eq(after.core(), base_header.core()));
    assert!(
        !Arc::ptr_eq(after.spatial(), base_header.spatial()),
        "editing surfaces must copy-on-write the spatial shard only"
    );
    assert!(Arc::ptr_eq(after.views(), base_header.views()));
    assert!(Arc::ptr_eq(after.governance(), base_header.governance()));

    let element_after = sandbox.element(&branch, 200).unwrap().unwrap();
    assert!(
        Arc::ptr_eq(&branch_element, &element_after),
        "unmodified elements must keep the same Arc address"
    );
    assert!(Arc::ptr_eq(
        &sandbox.base_element(200).unwrap().unwrap(),
        &untouched_element
    ));

    let diff = sandbox.diff_against_base(&branch).unwrap();
    assert_eq!(diff.header_domains, vec![HeaderDomain::SpatialContext]);
    assert!(diff.created.is_empty() && diff.updated.is_empty() && diff.removed.is_empty());
}

#[test]
fn fifty_concurrent_branches_are_isolated_and_conflicts_are_reported() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<BranchSandbox>();

    let project = walls(240);
    let sandbox = Arc::new(BranchSandbox::new(&project));
    let original_far = sandbox.base_element(220).unwrap().unwrap();

    let mut handles = Vec::new();
    for thread in 0..50u64 {
        let sandbox = Arc::clone(&sandbox);
        handles.push(std::thread::spawn(move || {
            let id = thread + 1;
            let branch = sandbox.fork(&format!("trial-{thread}")).unwrap();
            let element = sandbox.element(&branch, id).unwrap().unwrap();
            let edited = moved_wall(&element, 100.0 + thread as f64);
            sandbox.update_element(&branch, edited).unwrap();

            let diff = sandbox.diff_against_base(&branch).unwrap();
            assert_eq!(diff.updated, vec![id], "branch must only see its own wall");
            assert!(diff.created.is_empty() && diff.removed.is_empty());
            assert!(diff.header_domains.is_empty());

            let outcome = sandbox.commit_to_base(&branch).unwrap();
            assert_eq!(outcome.updated, vec![id]);
            id
        }));
    }
    for handle in handles {
        handle.join().expect("branch thread panicked");
    }

    assert_eq!(sandbox.base_revision().unwrap(), 50);
    assert_eq!(sandbox.base_element_count().unwrap(), 240);
    for thread in 0..50u64 {
        let id = thread + 1;
        let element = sandbox.base_element(id).unwrap().unwrap();
        match &element.shape {
            Shape::Wall { start, .. } => {
                let expected = (thread % 20) as f64 * 3.0 + 100.0 + thread as f64;
                assert!(
                    (start.x - expected).abs() < 1e-9,
                    "wall {id} picked up another branch's edit: {} vs {expected}",
                    start.x
                );
            }
            other => panic!("unexpected shape {other:?}"),
        }
    }
    assert!(
        Arc::ptr_eq(&sandbox.base_element(220).unwrap().unwrap(), &original_far),
        "elements untouched by every branch must keep their Arc address"
    );

    let first = sandbox.fork("conflict-a").unwrap();
    let second = sandbox.fork("conflict-b").unwrap();
    let shared = sandbox.base_element(60).unwrap().unwrap();
    sandbox
        .update_element(&first, moved_wall(&shared, 1.0))
        .unwrap();
    sandbox
        .update_element(&second, moved_wall(&shared, 2.0))
        .unwrap();
    sandbox.commit_to_base(&first).unwrap();
    let conflict = sandbox.commit_to_base(&second).unwrap_err();
    match conflict {
        BranchError::Conflict(conflict) => {
            assert_eq!(conflict.branch, second);
            assert_eq!(conflict.elements, vec![60]);
        }
        other => panic!("expected a conflict, got {other:?}"),
    }
    let winner = sandbox.base_element(60).unwrap().unwrap();
    match &winner.shape {
        Shape::Wall { start, .. } => assert!((start.x - 58.0).abs() < 1e-9),
        _ => panic!("unexpected shape"),
    }
    let diff = sandbox.diff_against_base(&second).unwrap();
    assert_ne!(diff, BranchDiff::default());
}

#[test]
fn discard_leaves_no_residue_and_commit_writes_back_atomically() {
    let project = walls(200);
    let sandbox = BranchSandbox::new(&project);
    let base_before = sandbox.base_project().unwrap();

    let branch = sandbox.fork("throwaway").unwrap();
    sandbox.remove_element(&branch, 5).unwrap();
    let updated = sandbox.base_element(6).unwrap().unwrap();
    sandbox
        .update_element(&branch, moved_wall(&updated, 7.0))
        .unwrap();
    let mut created = (*sandbox.base_element(7).unwrap().unwrap()).clone();
    created.id = 9_999;
    sandbox.insert_element(&branch, created.clone()).unwrap();
    sandbox
        .edit_header(&branch, |header| {
            header.core_mut().name = "Discarded header".to_string();
        })
        .unwrap();

    let diff = sandbox.diff_against_base(&branch).unwrap();
    assert_eq!(diff.created, vec![9_999]);
    assert_eq!(diff.updated, vec![6]);
    assert_eq!(diff.removed, vec![5]);
    assert_eq!(diff.header_domains, vec![HeaderDomain::CoreMeta]);

    sandbox.discard(&branch).unwrap();
    assert_eq!(sandbox.branch_count().unwrap(), 0);
    assert!(matches!(
        sandbox.diff_against_base(&branch),
        Err(BranchError::UnknownBranch(_))
    ));
    assert_eq!(
        sandbox.base_project().unwrap(),
        base_before,
        "discarding a branch must leave the base byte-identical"
    );

    let commit = sandbox.fork("commit").unwrap();
    sandbox.remove_element(&commit, 5).unwrap();
    sandbox
        .update_element(&commit, moved_wall(&updated, 7.0))
        .unwrap();
    sandbox.insert_element(&commit, created).unwrap();
    sandbox
        .edit_header(&commit, |header| {
            header.core_mut().name = "Committed header".to_string();
        })
        .unwrap();
    let outcome = sandbox.commit_to_base(&commit).unwrap();
    assert_eq!(outcome.revision, 1);
    assert_eq!(outcome.created, vec![9_999]);
    assert_eq!(outcome.updated, vec![6]);
    assert_eq!(outcome.removed, vec![5]);
    assert_eq!(outcome.header_domains, vec![HeaderDomain::CoreMeta]);

    let base_after = sandbox.base_project().unwrap();
    assert_eq!(base_after.elements.len(), 200);
    assert_eq!(base_after.name, "Committed header");
    assert!(base_after.elements.iter().all(|element| element.id != 5));
    assert!(
        base_after
            .elements
            .iter()
            .any(|element| element.id == 9_999)
    );
    assert!(sandbox.diff_against_base(&commit).unwrap().is_empty());
}

#[test]
fn fifty_fork_benchmark_vs_full_project_clone() {
    let project = walls(240);
    let sandbox = BranchSandbox::new(&project);

    let started = Instant::now();
    let mut branches = Vec::with_capacity(50);
    for index in 0..50 {
        branches.push(sandbox.fork(&format!("bench-{index}")).unwrap());
    }
    let fork_total = started.elapsed();
    black_box(&branches);

    let started = Instant::now();
    let mut clones = Vec::with_capacity(50);
    for _ in 0..50 {
        clones.push(black_box(&project).clone());
    }
    let clone_total = started.elapsed();
    black_box(&clones);

    let fork_ms = elapsed_ms(fork_total);
    let clone_ms = elapsed_ms(clone_total);
    println!(
        "p55-cow benchmark: elements={} forks=50 fork_total={fork_ms:.3}ms clone_total={clone_ms:.3}ms speedup={:.2}x",
        project.elements.len(),
        clone_ms / fork_ms.max(f64::MIN_POSITIVE)
    );
    assert_eq!(sandbox.branch_count().unwrap(), 50);
    assert!(
        fork_total < clone_total,
        "50 forks ({fork_ms:.3}ms) should beat 50 full clones ({clone_ms:.3}ms)"
    );
}
