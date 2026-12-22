use openarchi_core::{
    automation::ReadService,
    automation_registry::NativeBatch,
    command::ModelCommand,
    editor::Editor,
    model::{Material, Point, Project, Shape},
    schedule::ScheduleDefinition,
};
use serde_json::{Value, json};

fn editor_with_elements() -> Editor {
    let mut p = Project::default();
    // Two walls on story 0 (3 m and 5 m), one wall on story 1.
    for (story, start, end) in [
        (0u32, Point::new(0., 0.), Point::new(3., 0.)),
        (0, Point::new(0., 4.), Point::new(5., 4.)),
        (1, Point::new(0., 8.), Point::new(4., 8.)),
    ] {
        p.add(
            story,
            Material::Plaster,
            Shape::Wall {
                start,
                end,
                height: 3.,
                thickness: 0.2,
            },
        );
    }
    p.add(
        0,
        Material::Concrete,
        Shape::Zone {
            spec: openarchi_core::zones::ZoneSpec {
                surface: Default::default(),
                purpose: "Teaching".into(),
                outline: vec![
                    Point::new(6., 0.),
                    Point::new(14., 0.),
                    Point::new(14., 6.),
                    Point::new(6., 6.),
                ],
                holes: vec![],
                height: 3.2,
                bottom_offset: 0.,
                label_position: None,
            },
        },
    );
    p.add(
        0,
        Material::Timber,
        Shape::ConceptMass {
            spec: openarchi_core::concept_mass::ConceptMassSpec {
                outline: vec![
                    Point::new(16., 0.),
                    Point::new(20., 0.),
                    Point::new(20., 5.),
                    Point::new(16., 5.),
                ],
                height: 6.,
                bottom_offset: 0.5,
                ..Default::default()
            },
        },
    );
    let editor = Editor::new(p);
    assert!(editor.geometry_report().first_error().is_none());
    editor
}

fn edit(schedules: Value) -> Value {
    json!({"operation":"set_schedules","schedules":schedules})
}

fn prepare(
    e: &Editor,
    edits: Vec<Value>,
) -> Result<openarchi_core::model_service::PreparedChange, String> {
    let b: NativeBatch = serde_json::from_value(json!({"version":1,"edits":edits}))
        .map_err(|err| err.to_string())?;
    e.prepare_batch_change(e.revision, &b.lower(e)?)
        .map_err(|err| err.message)
}

#[test]
fn schedule_table_groups_filters_and_sums_live_quantities() {
    let mut e = editor_with_elements();
    let definition = ScheduleDefinition {
        name: "墙明细".into(),
        kinds: vec!["Wall".into()],
        stories: vec![0],
    };
    let mut batch = e
        .geometry_batch(
            &e.project
                .elements
                .iter()
                .map(|el| el.id)
                .collect::<Vec<_>>(),
            None,
        )
        .unwrap();
    let table = openarchi_core::schedule::table(&e.project, &definition, |el| {
        batch
            .source(el.id)
            .map(|h| openarchi_core::schedule::quantities_from_source(h.source.as_ref()))
            .unwrap_or_default()
    });
    assert_eq!(table.rows.len(), 2, "only story-0 walls match");
    assert!(table.rows.iter().all(|r| r.kind == "Wall" && r.story == 0));
    // Inspector convention: walls carry a nominal reference area, not length.
    assert!(
        table
            .rows
            .iter()
            .all(|r| r.area_m2.unwrap_or(0.) > 0. && r.length_m.is_none())
    );
    assert_eq!(table.totals.count, 2);
    assert!(table.totals.area_m2.unwrap() > 0.);
    // Empty filters include every kind; ordering is story, kind, id.
    let all = openarchi_core::schedule::table(&e.project, &ScheduleDefinition::default(), |el| {
        batch
            .source(el.id)
            .map(|h| openarchi_core::schedule::quantities_from_source(h.source.as_ref()))
            .unwrap_or_default()
    });
    assert_eq!(all.rows.len(), 5);
    let kinds: Vec<&str> = all.rows.iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        vec!["Concept mass", "Wall", "Wall", "Zone", "Wall"],
        "story 0 first, kinds alphabetical within the story"
    );
    // Zone area comes from the live boundary; mass volume from the envelope.
    let zone = all.rows.iter().find(|r| r.kind == "Zone").unwrap();
    assert!(
        (zone.area_m2.unwrap() - 48.).abs() < 1e-4,
        "8×6 zone footprint"
    );
    let mass = all.rows.iter().find(|r| r.kind == "Concept mass").unwrap();
    assert!(mass.volume_m3.unwrap() > 20., "20 m² × 6 m envelope");
    assert!(all.totals.area_m2.unwrap() >= 48.);
    assert!(all.totals.volume_m3.unwrap() >= 120.);
}

#[test]
fn set_schedules_validates_undoes_and_persists() {
    let mut e = editor_with_elements();
    let before = e.project.clone();
    let definitions = vec![
        ScheduleDefinition {
            name: "全部构件".into(),
            kinds: vec![],
            stories: vec![],
        },
        ScheduleDefinition {
            name: "墙明细".into(),
            kinds: vec!["Wall".into()],
            stories: vec![0, 1],
        },
    ];
    e.apply(ModelCommand::SetSchedules {
        schedules: definitions.clone(),
    })
    .unwrap();
    assert_eq!(e.project.schedules, definitions);
    e.undo();
    assert!(e.project.schedules.is_empty());
    assert_eq!(e.project, before);
    e.redo();
    assert_eq!(e.project.schedules, definitions);
    // Definitions persist with the project.
    assert_eq!(
        openarchi_core::model::ModelAdapter::import(
            &openarchi_core::storage::JsonAdapter,
            &openarchi_core::model::ModelAdapter::export(
                &openarchi_core::storage::JsonAdapter,
                &e.project
            )
            .unwrap()
        )
        .unwrap()
        .schedules,
        definitions
    );
    for invalid in [
        vec![
            ScheduleDefinition {
                name: "同名".into(),
                kinds: vec![],
                stories: vec![],
            },
            ScheduleDefinition {
                name: "同名".into(),
                kinds: vec![],
                stories: vec![],
            },
        ],
        vec![ScheduleDefinition {
            name: "  ".into(),
            kinds: vec![],
            stories: vec![],
        }],
        vec![ScheduleDefinition {
            name: "未知类型".into(),
            kinds: vec!["Rubbish".into()],
            stories: vec![],
        }],
        vec![ScheduleDefinition {
            name: "未知楼层".into(),
            kinds: vec![],
            stories: vec![99],
        }],
    ] {
        assert!(
            e.apply(ModelCommand::SetSchedules { schedules: invalid })
                .is_err()
        );
        assert_eq!(e.project.schedules, definitions);
    }
}

#[test]
fn set_schedules_cli_batch_prepares_commits_and_rejects_atomically() {
    let mut e = editor_with_elements();
    let before = e.project.clone();
    let p = prepare(
        &e,
        vec![edit(json!([
            {"name":"walls","kinds":["Wall"],"stories":[]},
            {"name":"zones","kinds":["Zone"],"stories":[]}
        ]))],
    )
    .unwrap();
    e.commit_change("schedule-cli", &p).unwrap();
    assert_eq!(e.project.schedules.len(), 2);
    for invalid in [
        json!([{"name":"","kinds":[],"stories":[]}]),
        json!([{"name":"duplicated","kinds":[],"stories":[]},{"name":"duplicated","kinds":[],"stories":[]}]),
    ] {
        assert!(prepare(&e, vec![edit(invalid)]).is_err());
        assert_eq!(e.project.schedules.len(), 2);
    }
    e.undo();
    // Header restore: schedules return to the pre-batch state.
    assert_eq!(e.project.schedules, before.schedules);
    assert_eq!(e.project.elements, before.elements);
}

#[test]
fn read_service_query_schedule_is_read_only_and_complete() {
    let mut e = editor_with_elements();
    let definitions = vec![ScheduleDefinition {
        name: "walls".into(),
        kinds: vec!["Wall".into()],
        stories: vec![],
    }];
    e.apply(ModelCommand::SetSchedules {
        schedules: definitions,
    })
    .unwrap();
    let service = ReadService::new("schedule-read".into());
    let target = service.target(&e);
    let before = e.project.clone();
    let undo_len = e.undo.len();
    let revision = e.revision;
    // Definition list without a name.
    let list = service
        .query_schedule(
            &e,
            &openarchi_core::automation::ScheduleQuery {
                target: target.clone(),
                expected_revision: revision,
                name: None,
            },
        )
        .unwrap();
    assert_eq!(list["schedules"][0]["name"], "walls");
    // Full table with live quantities.
    let table = service
        .query_schedule(
            &e,
            &openarchi_core::automation::ScheduleQuery {
                target: target.clone(),
                expected_revision: revision,
                name: Some("walls".into()),
            },
        )
        .unwrap();
    assert_eq!(table["table"]["rows"].as_array().unwrap().len(), 3);
    assert_eq!(table["table"]["totals"]["count"], 3);
    assert!(table["table"]["totals"]["area_m2"].as_f64().unwrap() > 0.);
    // Unknown definition name and stale revisions reject without changes.
    assert!(
        service
            .query_schedule(
                &e,
                &openarchi_core::automation::ScheduleQuery {
                    target: target.clone(),
                    expected_revision: revision,
                    name: Some("missing".into()),
                },
            )
            .is_err()
    );
    assert!(
        service
            .query_schedule(
                &e,
                &openarchi_core::automation::ScheduleQuery {
                    target: target.clone(),
                    expected_revision: revision + 1,
                    name: Some("walls".into()),
                },
            )
            .is_err()
    );
    assert_eq!(e.project, before);
    assert_eq!(e.undo.len(), undo_len);
    assert_eq!(e.revision, revision);
}

#[test]
fn set_schedules_schema_and_kind_list_stay_discoverable() {
    let d = openarchi_core::automation_registry::describe("set_schedules").unwrap();
    assert_eq!(
        d["input_schema"]["properties"]["operation"]["const"],
        "set_schedules"
    );
    assert!(
        d["input_schema"]["$defs"]
            .as_object()
            .unwrap()
            .contains_key("ScheduleDefinition")
    );
    // The canonical kind list used by schedules matches query_model's kind
    // filter, so a definition kind is always a queryable kind.
    for kind in ["Wall", "Zone", "Concept mass", "Door", "Window"] {
        assert!(openarchi_core::automation::ELEMENT_KINDS.contains(&kind));
    }
}

#[test]
fn empty_schedules_stay_out_of_serialization_so_old_hashes_stay_valid() {
    // The 2026-11-29 journal regression: an always-serialized empty
    // "schedules" field changed canonical project hashes, making every
    // pre-schedule automation journal record read back as corrupt and
    // blocking manual takeover. Empty must serialize as absent.
    let project = openarchi_core::model::Project::default();
    assert!(project.schedules.is_empty());
    let value = serde_json::to_value(&project).unwrap();
    assert!(
        value.get("schedules").is_none(),
        "empty schedules must not be emitted; canonical journal images would break"
    );
}
