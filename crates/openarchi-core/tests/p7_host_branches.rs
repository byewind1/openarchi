//! P7-B acceptance: multi-branch overlay wired into [`ApplicationHost`].
//!
//! Run with:
//! `./scripts/cargo.sh test --locked -p openarchi-core --test p7_host_branches -- --nocapture`
//!
//! What this covers:
//! * fork A/B from the base, edit different elements, then bounce
//!   A -> B -> base -> A and read derived geometry each time, proving that
//!   `derivation_cache`/`derived_queries` never serve another branch's wall;
//! * A commits, revision and document session advance, then B is refused with
//!   structured conflict detail and a `fix_hint` while base keeps A's result;
//! * a base-side `manual_lock` added after a fork vetoes the branch commit;
//! * discarding the active branch (and another branch) returns to base with no
//!   residue;
//! * a host that never forks stays byte-for-byte single-trunk.

use openarchi_core::{
    application_host::{ApplicationHost, BranchHostError, BranchTarget},
    column::ColumnSection,
    governance::{ElementGovernanceUpdate, MutationPolicy},
    model::{Material, Point, Project, Shape},
};

const WALL_A: u64 = 1;
const WALL_B: u64 = 2;
const COLUMN: u64 = 3;

/// Base project: two walls at y=0 / y=4 and one square column at (3, 0).
fn trunk() -> Project {
    let mut project = Project::default();
    let wall_a = project.add(
        0,
        Material::Plaster,
        Shape::Wall {
            start: Point::new(0.0, 0.0),
            end: Point::new(6.0, 0.0),
            thickness: 0.2,
            height: 3.0,
        },
    );
    let wall_b = project.add(
        0,
        Material::Plaster,
        Shape::Wall {
            start: Point::new(0.0, 4.0),
            end: Point::new(6.0, 4.0),
            thickness: 0.2,
            height: 3.0,
        },
    );
    let column = project.add(
        0,
        Material::Concrete,
        Shape::Column {
            center: Point::new(3.0, 0.0),
            section: ColumnSection::Rectangular {
                width: 0.4,
                depth: 0.4,
            },
            height: 3.0,
            bottom_offset: 0.0,
            axis_rotation: 0.0,
            inclination: None,
            plan: Default::default(),
        },
    );
    assert_eq!((wall_a, wall_b, column), (WALL_A, WALL_B, COLUMN));
    project
}

fn edit_wall_end(host: &mut ApplicationHost, id: u64, end_x: f64) {
    let editor = &mut host.document.editor;
    let before = editor.project.clone();
    for element in &mut editor.project.elements {
        if element.id == id
            && let Shape::Wall { end, .. } = &mut element.shape
        {
            end.x = end_x;
        }
    }
    assert!(editor.commit_checked(before), "wall edit was rejected");
}

fn add_wall(host: &mut ApplicationHost, end_x: f64) -> u64 {
    let editor = &mut host.document.editor;
    let before = editor.project.clone();
    let id = editor.project.add(
        0,
        Material::Plaster,
        Shape::Wall {
            start: Point::new(0.0, 8.0),
            end: Point::new(end_x, 8.0),
            thickness: 0.2,
            height: 3.0,
        },
    );
    assert!(editor.commit_checked(before), "wall creation was rejected");
    id
}

fn widen_column(host: &mut ApplicationHost, width: f64) {
    let editor = &mut host.document.editor;
    let before = editor.project.clone();
    for element in &mut editor.project.elements {
        if element.id == COLUMN
            && let Shape::Column { section, .. } = &mut element.shape
            && let ColumnSection::Rectangular { width: w, .. } = section
        {
            *w = width;
        }
    }
    assert!(editor.commit_checked(before), "column edit was rejected");
}

/// Derived max-X of one element, read through the editor's derivation cache.
fn derived_max_x(host: &mut ApplicationHost, id: u64) -> f64 {
    let editor = &mut host.document.editor;
    let revision = editor.revision;
    let session = editor.document_session();
    let mut cache = editor.derivation_cache.borrow_mut();
    let mut read = cache
        .read(&editor.project, revision, session)
        .expect("derivation read");
    let handle = read.source(id).expect("derive element");
    let bounds = handle.source.display_bounds().expect("display bounds");
    bounds[1].x
}

/// Number of sources the cache had to derive from scratch for `ids`. A switch
/// must leave the cache cold, so the first probe derives every requested id and
/// an immediate second probe reports zero derivations.
fn cold_probe_derivations(host: &mut ApplicationHost, ids: &[u64]) -> (usize, usize) {
    let editor = &mut host.document.editor;
    let revision = editor.revision;
    let session = editor.document_session();
    let mut cache = editor.derivation_cache.borrow_mut();
    let mut read = cache
        .read(&editor.project, revision, session)
        .expect("derivation read");
    for id in ids {
        read.source(*id).expect("derive element");
    }
    let cold = read.stats().source_derivations;
    drop(read);
    let mut warm = cache
        .read(&editor.project, revision, session)
        .expect("derivation read");
    for id in ids {
        warm.source(*id).expect("derive element");
    }
    (cold, warm.stats().source_derivations)
}

#[test]
fn branch_switch_recomputes_derived_geometry_without_cache_bleed() {
    let mut host = ApplicationHost::new(trunk());
    let base_wall_max = derived_max_x(&mut host, WALL_A);
    let base_column_max = derived_max_x(&mut host, COLUMN);

    // Forking must not move the host off base.
    let a = host.fork_branch("A").unwrap();
    let b = host.fork_branch("B").unwrap();
    assert!(host.is_on_base_branch());
    assert_eq!(a.changed_element_count, 0);
    assert_eq!(b.changed_element_count, 0);
    assert_eq!(host.list_branches().len(), 2);
    assert_eq!(
        host.list_branches()
            .iter()
            .filter(|summary| summary.is_active)
            .count(),
        0
    );

    // A: push wall A out to 12 m and add a third wall.
    host.switch_branch(BranchTarget::named("A")).unwrap();
    assert_eq!(host.active_branch_name().as_deref(), Some("A"));
    edit_wall_end(&mut host, WALL_A, 12.0);
    let added = add_wall(&mut host, 3.0);
    let a_wall_max = derived_max_x(&mut host, WALL_A);
    assert!(a_wall_max > base_wall_max + 5.0);
    assert_eq!(host.document.editor.project.elements.len(), 4);

    // B: thicken the column only.
    host.switch_branch(BranchTarget::named("B")).unwrap();
    assert_eq!(host.active_branch_name().as_deref(), Some("B"));
    widen_column(&mut host, 1.2);
    let b_column_max = derived_max_x(&mut host, COLUMN);
    assert!(b_column_max > base_column_max);

    for round in 0..3 {
        host.switch_branch(BranchTarget::named("A")).unwrap();
        // A switch must hand over a cold cache, then serve warm hits.
        assert_eq!(
            cold_probe_derivations(&mut host, &[WALL_A, COLUMN]),
            (2, 0),
            "round {round}: derivation cache was not purged on switch to A"
        );
        assert!(
            (derived_max_x(&mut host, WALL_A) - a_wall_max).abs() < 1e-9,
            "round {round}: branch A must keep its own wall"
        );
        assert!(
            (derived_max_x(&mut host, COLUMN) - base_column_max).abs() < 1e-9,
            "round {round}: branch B's column edit leaked into A"
        );
        assert!(
            host.document
                .editor
                .project
                .elements
                .iter()
                .any(|element| element.id == added),
            "round {round}: branch A's created wall disappeared"
        );

        host.switch_branch(BranchTarget::named("B")).unwrap();
        assert_eq!(
            cold_probe_derivations(&mut host, &[WALL_A, COLUMN]),
            (2, 0),
            "round {round}: derivation cache was not purged on switch to B"
        );
        assert!(
            (derived_max_x(&mut host, COLUMN) - b_column_max).abs() < 1e-9,
            "round {round}: branch B must keep its own column"
        );
        assert!(
            (derived_max_x(&mut host, WALL_A) - base_wall_max).abs() < 1e-9,
            "round {round}: branch A's wall edit leaked into B"
        );
        assert_eq!(
            host.document.editor.project.elements.len(),
            3,
            "round {round}: branch B must not see A's created wall"
        );

        host.switch_branch(BranchTarget::Base).unwrap();
        assert!(host.is_on_base_branch());
        assert_eq!(cold_probe_derivations(&mut host, &[WALL_A, COLUMN]), (2, 0));
        assert!(
            (derived_max_x(&mut host, WALL_A) - base_wall_max).abs() < 1e-9,
            "round {round}: base must stay untouched by branches"
        );
        assert!(
            (derived_max_x(&mut host, COLUMN) - base_column_max).abs() < 1e-9,
            "round {round}: base must stay untouched by branches"
        );
    }

    // The passive snapshots report the expected change counts.
    let summaries = host.list_branches();
    let a_summary = summaries
        .iter()
        .find(|summary| summary.name == "A")
        .expect("branch A listed");
    let b_summary = summaries
        .iter()
        .find(|summary| summary.name == "B")
        .expect("branch B listed");
    assert_eq!(a_summary.changed_element_count, 2, "wall A + created wall");
    assert_eq!(b_summary.changed_element_count, 1, "column only");
}

#[test]
fn commit_writes_base_once_and_reports_detailed_conflicts_with_zero_residue() {
    let mut host = ApplicationHost::new(trunk());
    host.fork_branch("A").unwrap();
    host.fork_branch("B").unwrap();

    // A moves wall A and commits.
    host.switch_branch(BranchTarget::named("A")).unwrap();
    edit_wall_end(&mut host, WALL_A, 12.0);
    let a_wall_max = derived_max_x(&mut host, WALL_A);
    let session_before = host.document.editor.document_session();
    let revision_before = host.document.editor.revision;

    let outcome = host.commit_branch("A").unwrap();
    assert_eq!(outcome.updated, vec![WALL_A]);
    assert!(outcome.created.is_empty() && outcome.removed.is_empty());
    assert!(outcome.header_domains.is_empty());
    assert_eq!(outcome.base_revision, 1);
    assert!(
        outcome.editor_revision > revision_before,
        "editor revision must advance monotonically on commit"
    );
    assert_ne!(
        outcome.document_session, session_before,
        "document session must rotate with the reloaded base"
    );
    assert!(host.is_on_base_branch());
    assert_eq!(
        host.document.editor.document_session(),
        outcome.document_session
    );
    assert!(
        (derived_max_x(&mut host, WALL_A) - a_wall_max).abs() < 1e-9,
        "committed base must show A's wall"
    );

    // B edits the same wall: the commit must be refused with detail.
    host.switch_branch(BranchTarget::named("B")).unwrap();
    edit_wall_end(&mut host, WALL_A, 2.0);
    let diff = host.diff_branch("B").unwrap();
    assert_eq!(diff.updated, vec![WALL_A]);
    assert_eq!(diff.conflict_elements, vec![WALL_A]);
    assert!(diff.would_conflict());
    assert!(diff.fix_hint().is_some());

    match host.commit_branch("B").unwrap_err() {
        BranchHostError::Conflict(report) => {
            assert_eq!(report.branch, "B");
            assert_eq!(report.elements, vec![WALL_A]);
            assert_eq!(report.base_revision, 1);
            assert_eq!(report.fork_revision, 0);
            assert!(report.manual_locked.is_empty());
            assert!(
                !report.fix_hint.is_empty(),
                "conflicts must carry a fix_hint"
            );
            assert!(report.domains.is_empty());
        }
        other => panic!("expected a structured conflict, got {other:?}"),
    }

    // Base keeps A's result; B still holds its own rejected edit.
    host.switch_branch(BranchTarget::Base).unwrap();
    assert!(
        (derived_max_x(&mut host, WALL_A) - a_wall_max).abs() < 1e-9,
        "a rejected commit must not touch the base"
    );
    assert_eq!(host.diff_branch("B").unwrap().updated, vec![WALL_A]);
    assert_eq!(host.list_branches().len(), 2, "no branch may be lost");

    // A human locks wall B on the base, then C (forked before the lock) tries
    // to move exactly that wall.
    host.fork_branch("C").unwrap();
    host.switch_branch(BranchTarget::named("C")).unwrap();
    edit_wall_end(&mut host, WALL_B, 9.0);
    host.switch_branch(BranchTarget::Base).unwrap();
    host.document
        .editor
        .set_element_governance(
            &MutationPolicy::human_default(),
            WALL_B,
            ElementGovernanceUpdate {
                manual_lock: Some(true),
                ..Default::default()
            },
        )
        .expect("human may lock an element");

    match host.commit_branch("C").unwrap_err() {
        BranchHostError::Conflict(report) => {
            assert_eq!(report.branch, "C");
            assert!(
                report.manual_locked.contains(&WALL_B),
                "a human lock added after the fork must veto the commit: {report:?}"
            );
            assert!(report.fix_hint.to_lowercase().contains("lock"));
        }
        other => panic!("expected a manual-lock conflict, got {other:?}"),
    }
    assert!(
        (derived_max_x(&mut host, WALL_B) - max_x_of(&trunk(), WALL_B)).abs() < 1e-9,
        "manual_lock veto must leave the locked geometry alone"
    );
    assert!(
        host.document
            .editor
            .project
            .elements
            .iter()
            .find(|element| element.id == WALL_B)
            .is_some_and(|element| element.manual_lock)
    );
    assert_eq!(
        host.diff_branch("C").unwrap().updated,
        vec![WALL_B],
        "the rejected branch keeps its pending edit"
    );
    assert!(
        (derived_max_x(&mut host, WALL_A) - a_wall_max).abs() < 1e-9,
        "the earlier commit must survive every rejection"
    );
}

/// Derived max-X of an element in a detached project, for comparing against
/// the pristine base without touching the host.
fn max_x_of(project: &Project, id: u64) -> f64 {
    use openarchi_core::derivation_cache::DerivationCache;
    let mut cache = DerivationCache::default();
    let mut read = cache.read(project, 0, 0).expect("derivation read");
    let handle = read.source(id).expect("derive element");
    let bounds = handle.source.display_bounds().expect("display bounds");
    bounds[1].x
}

#[test]
fn discard_active_branch_returns_to_base_with_no_residue() {
    let pristine = trunk();
    let mut host = ApplicationHost::new(pristine.clone());
    let base_wall_b = derived_max_x(&mut host, WALL_B);

    host.fork_branch("A").unwrap();
    host.fork_branch("D").unwrap();
    host.switch_branch(BranchTarget::named("D")).unwrap();
    edit_wall_end(&mut host, WALL_B, 20.0);
    add_wall(&mut host, 4.0);
    assert!(derived_max_x(&mut host, WALL_B) > base_wall_b + 1.0);

    // Discarding the active branch must land back on base, not on a stale view.
    host.discard_branch("D").unwrap();
    assert!(host.is_on_base_branch());
    assert_eq!(host.active_branch_name(), None);
    assert_eq!(host.list_branches().len(), 1, "only A should remain");
    assert_eq!(host.list_branches()[0].name, "A");
    assert_eq!(
        host.document.editor.project, pristine,
        "base must be pristine"
    );
    assert_eq!(
        cold_probe_derivations(&mut host, &[WALL_B]),
        (1, 0),
        "discarding the active branch must purge the derivation cache"
    );
    assert!(
        (derived_max_x(&mut host, WALL_B) - base_wall_b).abs() < 1e-9,
        "discarded branch geometry must not survive in the cache"
    );

    // Discarding a passive branch keeps the current view untouched.
    host.discard_branch("A").unwrap();
    assert!(host.list_branches().is_empty());
    assert_eq!(host.document.editor.project, pristine);
    assert!(matches!(
        host.discard_branch("A").unwrap_err(),
        BranchHostError::UnknownBranch(_)
    ));
}

#[test]
fn branch_host_is_inert_until_the_first_fork() {
    let mut host = ApplicationHost::new(trunk());
    assert!(host.branch_sandbox.is_none());
    assert!(host.active_branch.is_none());
    assert!(host.is_on_base_branch());
    assert_eq!(host.active_branch_name(), None);
    assert!(host.list_branches().is_empty());
    assert!(host.base_branch_summary().is_none());
    assert_eq!(host.sync_active_branch().unwrap(), None);

    assert_eq!(
        host.diff_branch("nope").unwrap_err(),
        BranchHostError::NoSandbox
    );
    assert_eq!(
        host.commit_branch("nope").unwrap_err(),
        BranchHostError::NoSandbox
    );
    assert_eq!(
        host.discard_branch("nope").unwrap_err(),
        BranchHostError::NoSandbox
    );
    assert_eq!(
        host.switch_branch(BranchTarget::named("nope")).unwrap_err(),
        BranchHostError::NoSandbox
    );
    assert!(matches!(
        host.fork_branch("   ").unwrap_err(),
        BranchHostError::InvalidName(_)
    ));
    // A rejected fork must not create the sandbox.
    assert!(host.branch_sandbox.is_none());
    assert_eq!(host.document.editor.project, trunk());

    let a = host.fork_branch("A").unwrap();
    assert!(host.is_on_base_branch(), "fork must leave the host on base");
    assert_eq!(a.changed_element_count, 0);
    assert_eq!(a.base_revision, 0);
    assert!(matches!(
        host.switch_branch(BranchTarget::named("missing"))
            .unwrap_err(),
        BranchHostError::UnknownBranch(_)
    ));
    // Switching to base from base is a harmless no-op that still returns a row.
    let base_row = host.switch_branch(BranchTarget::Base).unwrap();
    assert!(base_row.is_active);
    assert_eq!(base_row.name, "base");
    assert_eq!(host.document.editor.project, trunk());
}

#[test]
fn fork_defaults_to_active_branch_and_respects_explicit_from_branch_base() {
    let mut host = ApplicationHost::new(trunk());
    let (v3, src_v3) = host.fork_branch_from("v3", None).unwrap();
    assert_eq!(src_v3, "base");
    assert_eq!(v3.name, "v3");

    host.switch_branch(BranchTarget::named("v3")).unwrap();
    let furniture_id = add_wall(&mut host, 5.0);
    edit_wall_end(&mut host, WALL_A, 11.0);
    assert_eq!(host.document.editor.project.elements.len(), 4);

    // Default fork from non-base active branch `v3` MUST inherit `v3`'s elements.
    let (_v4, src_v4) = host.fork_branch_from("v4", None).unwrap();
    assert_eq!(src_v4, "v3");
    host.switch_branch(BranchTarget::named("v4")).unwrap();
    assert_eq!(host.document.editor.project.elements.len(), 4);
    assert!(
        host.document
            .editor
            .project
            .elements
            .iter()
            .any(|e| e.id == furniture_id),
        "default fork from active branch v3 must preserve newly added elements"
    );
    assert!((derived_max_x(&mut host, WALL_A) - 11.0).abs() < 1e-9);

    // Explicit `from_branch = Some("base")` MUST fork clean base without `v3`/`v4` edits.
    let (_clean, src_clean) = host.fork_branch_from("clean_base", Some("base")).unwrap();
    assert_eq!(src_clean, "base");
    host.switch_branch(BranchTarget::named("clean_base"))
        .unwrap();
    assert_eq!(host.document.editor.project.elements.len(), 3);
    assert!((derived_max_x(&mut host, WALL_A) - 6.0).abs() < 1e-9);

    // Unknown `from_branch` returns `BranchHostError::UnknownBranch`.
    assert!(matches!(
        host.fork_branch_from("bad", Some("nonexistent")),
        Err(BranchHostError::UnknownBranch(name)) if name == "nonexistent"
    ));
}
