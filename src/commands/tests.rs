//! The registry on a headless world: every command, its undo and redo, the
//! ways it refuses, and batches.

use std::collections::{BTreeSet, HashSet};

use bevy::prelude::*;
use serde_json::{Value, json};

use super::*;
use crate::history::{HistoryRequest, apply_history_requests};
use crate::levels::Levels;
use crate::materials::MaterialLibrary;
use crate::scene::ObjectIds;
use crate::selection::SelectionCounter;

/// The data and history of the editor, without windows or rendering.
pub(crate) fn editor() -> App {
    let mut app = App::new();
    app.init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<ObjectIds>()
        .init_resource::<SelectionCounter>()
        .init_resource::<History>()
        .init_resource::<Levels>()
        .init_resource::<crate::building::Building>()
        .init_resource::<crate::look::Look>()
        .init_resource::<crate::lighting::HdriEnvironment>()
        .init_resource::<crate::cameras::EditorGuides>()
        .init_resource::<MaterialLibrary>()
        .init_resource::<crate::modules::AssemblyLibrary>()
        .init_resource::<crate::library::Library>()
        .init_resource::<crate::placement::PlacementSettings>()
        .init_resource::<crate::rendering::DisplaySettings>()
        .init_resource::<crate::snapping::Snapping>()
        .init_resource::<crate::export::Export>()
        .init_resource::<crate::project::Project>()
        .add_message::<HistoryRequest>()
        .add_systems(Update, apply_history_requests);
    crate::project::init_test_resources(app.world_mut());
    app
}

fn run(app: &mut App, name: &str, args: Value) -> Result<Value, Error> {
    let outcome = execute(app.world_mut(), name, args);
    app.update();
    match outcome? {
        Outcome::Done(value) => Ok(value),
        Outcome::Wait(_) => panic!("{name} did not finish"),
    }
}

#[track_caller]
fn ok(app: &mut App, name: &str, args: Value) -> Value {
    run(app, name, args).unwrap_or_else(|e| panic!("{name}: {e:?}"))
}

#[track_caller]
fn refused(app: &mut App, name: &str, args: Value) -> Error {
    let before = state(app);
    let steps = undo_steps(app);
    let error = run(app, name, args).expect_err(name);
    assert_eq!(state(app), before, "{name} changed the scene while failing");
    assert_eq!(undo_steps(app), steps, "{name} left an undo step");
    error
}

fn id_of(value: &Value) -> u64 {
    value["id"].as_u64().expect("an id")
}

/// Everything a command can change, without the selection.
fn state(app: &mut App) -> Value {
    let world = app.world_mut();
    let objects: Vec<Value> = scene::all(world)
        .into_iter()
        .map(|(_, e)| {
            let mut d = scene::describe(world, e);
            d.as_object_mut().unwrap().remove("selected");
            d
        })
        .collect();
    let levels = stage::levels_json(world.resource::<Levels>());
    let materials: Vec<String> = world
        .resource::<MaterialLibrary>()
        .list()
        .iter()
        .map(|m| format!("{m:?}"))
        .collect();
    json!({ "objects": objects, "levels": levels, "materials": materials })
}

fn undo_steps(app: &App) -> usize {
    app.world().resource::<History>().undo_labels().len()
}

/// Commands run by [`step`], to check that no edit is left out.
#[derive(Resource, Default)]
struct Ran(BTreeSet<String>);

/// Runs an edit and checks it is one undo step that undo and redo restore.
#[track_caller]
fn step(app: &mut App, name: &str, args: Value) -> Value {
    // The history keeps a limited number of steps; count from none.
    app.insert_resource(History::default());
    let before = state(app);
    let steps = undo_steps(app);
    let result = ok(app, name, args);
    let after = state(app);
    assert_ne!(after, before, "{name} changed nothing");
    assert_eq!(undo_steps(app), steps + 1, "{name} is not one undo step");
    ok(app, "history.undo", json!({}));
    assert_eq!(state(app), before, "{name}: undo");
    ok(app, "history.redo", json!({}));
    assert_eq!(state(app), after, "{name}: redo");
    app.world_mut()
        .get_resource_or_init::<Ran>()
        .0
        .insert(name.to_owned());
    result
}

/// A 6 by 4 m room of four walls, their ids.
fn room(app: &mut App) -> Vec<u64> {
    [
        ([0, 0], [6, 0]),
        ([6, 0], [6, 4]),
        ([6, 4], [0, 4]),
        ([0, 4], [0, 0]),
    ]
    .map(|(a, b)| id_of(&ok(app, "wall.create", json!({ "start": a, "end": b }))))
    .to_vec()
}

#[test]
fn registry_names_and_schemas_are_usable() {
    let mut names = HashSet::new();
    let mut tools = HashSet::new();
    for c in registry() {
        assert!(names.insert(c.name), "{} twice", c.name);
        assert!(tools.insert(crate::connection::mcp::tool_name(c.name)));
        assert!(!c.description.is_empty(), "{}", c.name);
        let mut params = HashSet::new();
        assert!(c.params.iter().all(|p| params.insert(p.name)), "{}", c.name);
        let schema = schema(c);
        assert_eq!(schema["type"], "object", "{}", c.name);
        assert_eq!(schema["additionalProperties"], false);
    }
}

#[test]
fn every_edit_command_is_one_undoable_step() {
    let mut app = editor();
    let app = &mut app;

    let wall = id_of(&step(
        app,
        "wall.create",
        json!({ "start": [0, 0], "end": [8, 0] }),
    ));
    step(
        app,
        "wall.update",
        json!({ "id": wall, "height": 4, "thickness": 0.3 }),
    );
    let opening = step(
        app,
        "opening.create",
        json!({ "wall": wall, "at": 2, "width": 1, "height": 2, "head": "pointed" }),
    );
    let slot = opening["slot"].clone();
    step(
        app,
        "opening.update",
        json!({ "wall": wall, "slot": slot, "width": 1.2, "orders": 2 }),
    );
    step(app, "opening.delete", json!({ "wall": wall, "slot": slot }));
    let window = id_of(&step(
        app,
        "fixture.create",
        json!({ "wall": wall, "kind": "window", "at": 6 }),
    ));
    step(app, "fixture.update", json!({ "id": window, "width": 1.6 }));

    let walls = room(app);
    for kind in ["floor", "ceiling", "roof"] {
        let made = step(app, &format!("{kind}.create"), json!({}));
        step(
            app,
            &format!("{kind}.update"),
            json!({ "id": id_of(&made), "thickness": 0.25 }),
        );
    }

    let block = id_of(&step(
        app,
        "mass.create",
        json!({ "shape": "block", "size": [2, 3], "center": [20, 0] }),
    ));
    let prism = id_of(&step(
        app,
        "mass.create",
        json!({ "shape": "prism", "radius": 1.5, "center": [24, 0] }),
    ));
    let house = id_of(&step(app, "townhouse.create", json!({ "origin": [40, 0] })));
    step(
        app,
        "townhouse.update",
        json!({ "id": house, "floors": 4, "width": 8 }),
    );
    let stair = id_of(&step(app, "stair.create", json!({ "foot": [1, 1] })));
    step(app, "stair.update", json!({ "id": stair, "width": 1.2 }));
    ok(app, "stair.update", json!({ "id": stair, "height": 3.2 }));
    ok(
        app,
        "ceiling.create",
        json!({ "polygon": [[-1, -1], [7, -1], [7, 9], [-1, 9]] }),
    );
    step(app, "stair.cut_floor", json!({ "id": stair }));
    let fence = id_of(&step(
        app,
        "fence.create",
        json!({ "points": [[0, 10], [5, 10]] }),
    ));
    step(app, "fence.update", json!({ "id": fence, "style": "bars" }));

    let light = id_of(&step(app, "light.create", json!({ "kind": "spot" })));
    step(
        app,
        "light.update",
        json!({ "id": light, "intensity": 100, "position": [1, 2, 3] }),
    );
    let camera = id_of(&step(app, "camera.create", json!({})));
    step(
        app,
        "camera.update",
        json!({ "id": camera, "focal_length": 50, "look_at": [0, 0, 0] }),
    );

    // Free editing by points, edges and faces.
    let shape = id_of(&step(
        app,
        "mass.create",
        json!({ "shape": "block", "center": [0, 9], "size": [2, 2], "height": 1 }),
    ));
    let out = step(
        app,
        "mass.transform",
        json!({ "id": shape, "faces": [0], "move": [0, 0.5, 0], "rotate": [0, 45, 0] }),
    );
    assert_eq!(out["bounds"]["max"][1], 1.5);
    assert_eq!(out["picked"]["faces"], json!([0]));
    let out = step(
        app,
        "mass.edit",
        json!({ "id": shape, "op": "extrude", "faces": [0], "distance": 0.25 }),
    );
    assert_eq!(out["faces"], 10);
    step(
        app,
        "mass.edit",
        json!({ "id": shape, "op": "merge", "faces": [0] }),
    );
    let out = step(app, "mass.finish", json!({ "id": shape, "round": 0.02 }));
    assert_eq!(out["finish"]["round"], 0.02);
    refused(
        app,
        "mass.edit",
        json!({ "id": shape, "op": "cut", "edges": [[0, 99]] }),
    );
    let stair = id_of(&step(app, "stair.create", json!({ "foot": [20, 0] })));
    refused(
        app,
        "mass.edit",
        json!({ "id": stair, "op": "remove", "faces": [0] }),
    );
    let copy = step(app, "object.editable_copy", json!({ "id": stair }));
    assert_eq!(copy["copy_of"], stair);
    refused(app, "object.editable_copy", json!({ "id": stair }));
    let copy = id_of(&copy);
    step(
        app,
        "mass.edit",
        json!({ "id": copy, "op": "remove", "faces": [0] }),
    );
    let back = step(app, "object.bring_back", json!({ "id": copy }));
    assert_eq!(id_of(&back), stair);

    let material = id_of(&step(
        app,
        "material.create",
        json!({ "name": "Test brick", "base_color": [0.5, 0.2, 0.1] }),
    ));
    step(app, "material.create", json!({ "copy_of": material }));
    step(
        app,
        "material.update",
        json!({ "id": material, "roughness": 0.2 }),
    );
    step(
        app,
        "material.assign",
        json!({ "ids": [wall, block], "material": material }),
    );
    step(
        app,
        "material.assign",
        json!({ "ids": [wall], "tiling": [2, 2] }),
    );
    step(
        app,
        "material.assign",
        json!({ "ids": [wall], "part": "top", "material": material }),
    );
    step(
        app,
        "material.assign",
        json!({ "ids": [block], "face": 1, "material": material, "rotation_deg": 90 }),
    );
    let faces = &ok(app, "object.get", json!({ "id": block }))["materials"]["faces"];
    assert_eq!(faces[0]["face"], 1);
    assert_eq!(faces[0]["rotation_deg"], 90.0);
    step(app, "material.clear", json!({ "ids": [block], "face": 1 }));
    refused(
        app,
        "material.assign",
        json!({ "ids": [block], "face": 999, "material": material }),
    );
    step(app, "material.clear", json!({ "ids": [wall] }));
    step(app, "material.delete", json!({ "id": material }));

    step(
        app,
        "object.duplicate",
        json!({ "ids": [block], "offset": [0, 0, 6] }),
    );
    step(
        app,
        "object.transform",
        json!({ "ids": [walls[0], walls[1], walls[2], walls[3]], "translate": [0, 0, -20] }),
    );
    step(
        app,
        "object.transform",
        json!({ "ids": [block], "position": [3, 0, 3], "rotation_deg": [0, 30, 0] }),
    );
    let group = id_of(&step(app, "object.group", json!({ "ids": [block, prism] })));
    step(
        app,
        "object.transform",
        json!({ "ids": [group], "rotate_y_deg": 90 }),
    );
    step(app, "object.ungroup", json!({ "ids": [group] }));
    step(app, "object.delete", json!({ "ids": [wall, house] }));

    let upper = id_of(&step(app, "level.create", json!({})));
    step(app, "level.update", json!({ "id": upper, "height": 4 }));
    step(app, "level.set_active", json!({ "id": 0 }));
    step(app, "level.view", json!({ "isolate": true }));
    let copy = id_of(&step(app, "level.create", json!({ "copy_of": 0 })));
    step(app, "level.update", json!({ "id": 0, "elevation": -1 }));
    step(app, "level.delete", json!({ "id": copy }));

    ok(
        app,
        "wall.create",
        json!({ "start": [0, 30], "end": [3, 30] }),
    );
    step(
        app,
        "batch",
        json!({ "commands": [
            { "command": "wall.create", "args": { "start": [0, 40], "end": [3, 40] } },
        ] }),
    );

    stage2_wall_steps(app);
    stage2_face_steps(app);
    stage2_ornament_steps(app);
    stage2_repeat_steps(app);
    stage2_asset_steps(app);
    stage2_view_steps(app);
    stage2_cloth_steps(app);

    let ran = &app.world().resource::<Ran>().0;
    let missed: Vec<&str> = registry()
        .iter()
        .filter(|c| matches!(c.access, Access::Edit | Access::Batch))
        .map(|c| c.name)
        .filter(|n| !ran.contains(*n))
        .collect();
    assert!(missed.is_empty(), "not tested: {missed:?}");
}

#[test]
fn reading_and_selection() {
    let mut app = editor();
    let app = &mut app;
    let walls = room(app);
    let summary = ok(app, "scene.summary", json!({}));
    assert_eq!(summary["objects"]["wall"], 4);
    assert_eq!(summary["rooms"].as_array().unwrap().len(), 1);
    assert_eq!(summary["undo"], "Draw wall");
    let list = ok(app, "object.list", json!({ "type": "wall", "limit": 2 }));
    assert_eq!(list["total"], 4);
    assert_eq!(list["objects"].as_array().unwrap().len(), 2);
    let wall = ok(app, "object.get", json!({ "id": walls[0] }));
    assert_eq!(wall["length"], 6.0);
    ok(app, "selection.set", json!({ "ids": [walls[0], walls[1]] }));
    ok(
        app,
        "selection.set",
        json!({ "ids": [walls[0]], "mode": "remove" }),
    );
    assert_eq!(
        ok(app, "selection.get", json!({}))["ids"],
        json!([walls[1]])
    );
    ok(app, "selection.clear", json!({}));
    assert_eq!(ok(app, "selection.get", json!({}))["ids"], json!([]));
    let history = ok(app, "history.list", json!({}));
    assert_eq!(history["undo"].as_array().unwrap().len(), 4);
    ok(app, "history.undo", json!({ "count": 4 }));
    assert_eq!(ok(app, "object.list", json!({}))["total"], 0);
    assert_eq!(
        refused(app, "history.undo", json!({})).code,
        "nothing_to_do"
    );
    ok(app, "history.redo", json!({ "count": 4 }));
    assert_eq!(ok(app, "object.list", json!({}))["total"], 4);
    assert_eq!(ok(app, "level.list", json!({}))["active"], 0);
    assert!(ok(app, "material.list", json!({}))["materials"].is_array());
}

#[test]
fn level_history_is_shared_with_editor_requests() {
    let mut app = editor();
    let before = ok(&mut app, "level.list", json!({}));
    ok(&mut app, "level.create", json!({}));
    let after = ok(&mut app, "level.list", json!({}));
    app.world_mut().write_message(HistoryRequest::Undo);
    app.update();
    assert_eq!(ok(&mut app, "level.list", json!({})), before);
    assert_eq!(
        ok(&mut app, "history.list", json!({}))["redo"][0],
        "Building level"
    );
    ok(&mut app, "history.redo", json!({}));
    assert_eq!(ok(&mut app, "level.list", json!({})), after);

    // The panel records already-applied levels before sending history requests.
    let world = app.world_mut();
    let levels = world.resource::<Levels>().clone();
    let id = world.resource_mut::<ObjectIds>().next().0;
    let mut edited = levels.clone();
    edited.add_above(id);
    world.insert_resource(edited.clone());
    world.resource_mut::<History>().record(Transaction::new(
        "Building level",
        vec![Change::Levels {
            before: levels,
            after: edited,
        }],
    ));
    let panel_edit = ok(&mut app, "level.list", json!({}));
    ok(&mut app, "history.undo", json!({}));
    assert_eq!(ok(&mut app, "level.list", json!({})), after);
    assert_eq!(
        ok(&mut app, "history.list", json!({}))["redo"][0],
        "Building level"
    );
    app.world_mut().write_message(HistoryRequest::Redo);
    app.update();
    assert_eq!(ok(&mut app, "level.list", json!({})), panel_edit);
}

#[test]
fn bad_ids_types_and_ranges_change_nothing() {
    let mut app = editor();
    let app = &mut app;
    let walls = room(app);
    let e = refused(app, "wall.create", json!({ "start": [0, 0] }));
    assert_eq!((e.code, e.param.as_deref()), ("missing_param", Some("end")));
    let e = refused(app, "wall.create", json!({ "start": "a", "end": [1, 0] }));
    assert_eq!(e.code, "invalid_type");
    let e = refused(
        app,
        "wall.create",
        json!({ "start": [0, 0], "end": [1, 0], "color": 1 }),
    );
    assert_eq!(e.code, "unknown_param");
    let e = refused(app, "wall.update", json!({ "id": walls[0], "height": 0 }));
    assert_eq!(
        (e.code, e.param.as_deref()),
        ("out_of_range", Some("height"))
    );
    assert!(e.allowed.is_some());
    let e = refused(app, "wall.update", json!({ "id": walls[0], "bulge": 400 }));
    assert_eq!(e.param.as_deref(), Some("bulge"));
    let e = refused(app, "wall.update", json!({ "id": 999, "height": 2 }));
    assert_eq!(e.code, "not_found");
    let e = refused(app, "object.delete", json!({ "ids": [walls[0], 999] }));
    assert_eq!(e.code, "not_found");
    let e = refused(app, "light.update", json!({ "id": walls[0] }));
    assert_eq!(e.code, "wrong_type");
    let e = refused(
        app,
        "wall.create",
        json!({ "start": [0, 0], "end": [1, 0], "level": 7 }),
    );
    assert_eq!(e.code, "not_found");
    let e = refused(
        app,
        "opening.create",
        json!({ "wall": walls[0], "width": 20 }),
    );
    assert_eq!(e.code, "does_not_fit");
    let e = refused(
        app,
        "fixture.create",
        json!({ "wall": walls[0], "kind": "door", "at": 0.1 }),
    );
    assert_eq!(e.code, "does_not_fit");
    let e = refused(app, "floor.create", json!({ "room": 3 }));
    assert_eq!(e.code, "not_found");
    ok(app, "floor.create", json!({}));
    let e = refused(app, "floor.create", json!({}));
    assert_eq!(e.code, "already_exists");
    let e = refused(app, "floor.create", json!({ "shape": "dome" }));
    assert_eq!(e.param.as_deref(), Some("shape"));
    let e = refused(app, "townhouse.create", json!({ "width": 5, "bays": 9 }));
    assert_eq!(e.param.as_deref(), Some("bays"));
    let e = refused(app, "level.delete", json!({ "id": 0 }));
    assert_eq!(e.code, "not_allowed");
    let e = refused(app, "nothing.here", json!({}));
    assert_eq!(e.code, "unknown_command");
}

#[test]
fn batch_is_one_step_with_references_and_rolls_back() {
    let mut app = editor();
    let app = &mut app;
    let result = ok(
        app,
        "batch",
        json!({ "label": "House", "commands": [
            { "command": "wall.create", "args": { "start": [0, 0], "end": [6, 0] }, "as": "front" },
            { "command": "wall.create", "args": { "start": [6, 0], "end": [6, 4] } },
            { "command": "wall.create", "args": { "start": [6, 4], "end": [0, 4] } },
            { "command": "wall.create", "args": { "start": [0, 4], "end": [0, 0] } },
            { "command": "fixture.create", "args": { "wall": "$front", "kind": "door" } },
            { "command": "material.create", "args": { "name": "Batch paint" } },
            { "command": "material.assign", "args": { "ids": ["$0", "$1"], "material": "$5" } },
            { "command": "roof.create" },
        ] }),
    );
    assert_eq!(result["results"].as_array().unwrap().len(), 8);
    assert_eq!(undo_steps(app), 1);
    assert_eq!(ok(app, "history.list", json!({}))["undo"][0], "House");
    let built = state(app);
    ok(app, "history.undo", json!({}));
    assert_eq!(ok(app, "object.list", json!({}))["total"], 0);
    ok(app, "history.redo", json!({}));
    assert_eq!(state(app), built);

    // The last step fails: walls, a level, a material and an edit of an
    // earlier step all have to go again.
    let e = refused(
        app,
        "batch",
        json!({ "commands": [
            { "command": "level.create", "as": "upper" },
            { "command": "wall.create", "args": { "start": [0, 9], "end": [3, 9] } },
            { "command": "wall.update", "args": { "id": "$1", "height": 5 } },
            { "command": "material.create" },
            { "command": "wall.create", "args": { "start": [0, 0], "end": [0, 0] } },
        ] }),
    );
    assert_eq!(e.index, Some(4));
    assert_eq!(e.code, "out_of_range");
    assert!(e.message.starts_with("Step 4:"), "{}", e.message);

    let e = refused(
        app,
        "batch",
        json!({ "commands": [{ "command": "history.undo" }] }),
    );
    assert_eq!((e.code, e.index), ("not_allowed_in_batch", Some(0)));
    let e = refused(
        app,
        "batch",
        json!({ "commands": [{ "command": "object.get", "args": { "id": "$3" } }] }),
    );
    assert_eq!(e.code, "bad_reference");
}

#[test]
fn failed_batch_preserves_saved_document_selection_and_history() {
    use crate::selection::Selected;

    let dir = std::env::temp_dir().join(format!("tecta-batch-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("saved.tecta");
    let mut app = editor();
    let first = id_of(&ok(
        &mut app,
        "mass.create",
        json!({ "shape": "block", "size": [2, 2] }),
    ));
    let second = id_of(&ok(
        &mut app,
        "mass.create",
        json!({ "shape": "block", "size": [1, 1] }),
    ));
    let group = id_of(&ok(
        &mut app,
        "object.group",
        json!({ "ids": [first, second] }),
    ));
    let wall = id_of(&ok(
        &mut app,
        "wall.create",
        json!({ "start": [0, 0], "end": [5, 0] }),
    ));
    let material = id_of(&ok(
        &mut app,
        "material.create",
        json!({ "name": "Rollback paint" }),
    ));
    ok(&mut app, "level.create", json!({}));
    ok(&mut app, "history.undo", json!({}));
    ok(&mut app, "selection.set", json!({ "ids": [first, wall] }));
    ok(&mut app, "project.save_as", json!({ "path": path }));

    let history = ok(&mut app, "history.list", json!({}));
    assert_eq!(history["redo"][0], "Building level");
    let before = ok(&mut app, "selection.get", json!({}));
    let order = |app: &mut App, id| {
        let world = app.world_mut();
        let e = scene::entity(world, id, "id").unwrap();
        world.get::<Selected>(e).unwrap().0
    };
    let order_before = order(&mut app, first);
    let allocator = app.world().resource::<ObjectIds>().high_water();
    for edit in [
        json!({ "command": "wall.create", "args": { "start": [0, 2], "end": [5, 2] } }),
        json!({ "command": "object.delete", "args": { "ids": [first] } }),
        json!({ "command": "object.delete", "args": { "ids": [group] } }),
        json!({ "command": "material.assign", "args": { "ids": [wall], "material": material } }),
    ] {
        let e = refused(
            &mut app,
            "batch",
            json!({ "commands": [
            edit, { "command": "object.get", "args": { "id": 99999 } }
        ] }),
        );
        assert_eq!((e.code, e.index), ("not_found", Some(1)));
        assert_eq!(ok(&mut app, "project.status", json!({}))["unsaved"], false);
        assert_eq!(ok(&mut app, "selection.get", json!({})), before);
        assert_eq!(order(&mut app, first), order_before);
        assert_eq!(ok(&mut app, "history.list", json!({})), history);
        assert_eq!(app.world().resource::<ObjectIds>().high_water(), allocator);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_batch_restores_generated_members_with_their_ids() {
    use crate::modules::{ArrayMember, SmartArray, SmartArrayRebuilds, sync_smart_arrays};
    use crate::scene::ObjectId;
    use crate::selection::Selected;

    let mut app = editor();
    app.init_resource::<SmartArrayRebuilds>()
        .add_systems(Update, sync_smart_arrays);
    let world = app.world_mut();
    let id = world.resource_mut::<ObjectIds>().next();
    world.spawn((
        id,
        Transform::default(),
        SmartArray {
            source: vec![crate::history::ObjectSnapshot {
                id: ObjectId(900),
                ..default()
            }],
            ..default()
        },
    ));
    app.update();
    let world = app.world_mut();
    let mut members: Vec<_> = world
        .query_filtered::<(Entity, &ObjectId), With<ArrayMember>>()
        .iter(world)
        .map(|(e, id)| (e, *id))
        .collect();
    members.sort_by_key(|(_, id)| *id);
    assert_eq!(members.len(), 3);
    world.entity_mut(members[0].0).insert(Selected(77));
    let allocator = world.resource::<ObjectIds>().high_water();

    refused(
        &mut app,
        "batch",
        json!({ "commands": [
        { "command": "object.delete", "args": { "ids": [id.0] } },
        { "command": "object.get", "args": { "id": 99999 } },
    ] }),
    );
    let world = app.world_mut();
    let owner = scene::entity(world, id.0, "id").unwrap();
    let mut restored: Vec<_> = world
        .query::<(&ObjectId, &ArrayMember, Option<&Selected>)>()
        .iter(world)
        .map(|(id, member, selected)| {
            assert_eq!(member.owner, owner);
            (*id, selected.map(|s| s.0))
        })
        .collect();
    restored.sort_unstable();
    assert_eq!(
        restored,
        vec![
            (members[0].1, Some(77)),
            (members[1].1, None),
            (members[2].1, None)
        ]
    );
    assert_eq!(world.resource::<ObjectIds>().high_water(), allocator);
}

#[test]
fn files_refuse_to_discard_or_overwrite_unasked() {
    let dir = std::env::temp_dir().join(format!("tecta-commands-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.tecta");
    let other = dir.join("b.tecta");
    let mut app = editor();
    let app = &mut app;

    assert_eq!(refused(app, "project.save", json!({})).code, "no_file");
    room(app);
    assert_eq!(ok(app, "project.status", json!({}))["unsaved"], true);
    ok(app, "project.save_as", json!({ "path": file }));
    assert_eq!(ok(app, "project.status", json!({}))["unsaved"], false);
    // A second project file that must not be replaced unasked.
    std::fs::copy(&file, &other).unwrap();
    let kept = std::fs::read(&other).unwrap();
    let e = refused(app, "project.save_as", json!({ "path": other }));
    assert_eq!(e.code, "file_exists");
    assert_eq!(std::fs::read(&other).unwrap(), kept);

    ok(
        app,
        "wall.create",
        json!({ "start": [0, 9], "end": [3, 9] }),
    );
    let e = refused(app, "project.new", json!({}));
    assert_eq!(e.code, "unsaved_changes");
    let e = refused(app, "project.open", json!({ "path": file }));
    assert_eq!(e.code, "unsaved_changes");
    let before = std::fs::read(&file).unwrap();
    let backup = file.with_extension("tecta.bak");
    assert_eq!(refused(app, "project.save", json!({})).code, "file_exists");
    assert_eq!(
        refused(
            app,
            "project.save_as",
            json!({ "path": file, "overwrite": false })
        )
        .code,
        "file_exists"
    );
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert!(!backup.exists());
    ok(app, "project.save", json!({ "overwrite": true }));
    assert_eq!(std::fs::read(&backup).unwrap(), before);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let current = std::fs::read(&file).unwrap();
        let locked = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)
            .unwrap();
        assert_eq!(
            refused(app, "project.save", json!({ "overwrite": true })).code,
            "file_error"
        );
        drop(locked);
        assert_eq!(std::fs::read(&file).unwrap(), current);
        assert_eq!(std::fs::read(&backup).unwrap(), before);
    }
    ok(
        app,
        "project.save_as",
        json!({ "path": file, "overwrite": true }),
    );
    ok(app, "project.new", json!({}));
    assert_eq!(
        ok(app, "object.list", json!({ "type": "wall" }))["total"],
        0
    );
    ok(
        app,
        "project.open",
        json!({ "path": file, "discard_unsaved": true }),
    );
    assert_eq!(
        ok(app, "object.list", json!({ "type": "wall" }))["total"],
        5
    );
    assert_eq!(undo_steps(app), 0);
    ok(
        app,
        "project.save_as",
        json!({ "path": other, "overwrite": true }),
    );

    let e = refused(
        app,
        "export.run",
        json!({ "format": "glb", "path": dir.join("empty") }),
    );
    assert_eq!(e.code, "file_error", "walls have no mesh in this world");
    let e = refused(app, "view.capture", json!({}));
    assert_eq!(e.code, "capture_failed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn project_saves_require_confirmation_when_only_recovery_exists() {
    let dir = std::env::temp_dir().join(format!("tecta-recovery-save-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let active = dir.join("active.tecta");
    let other = dir.join("other.tecta");
    let active_recovery = active.with_extension("tecta.autosave");
    let other_recovery = other.with_extension("tecta.autosave");
    let mut app = editor();
    room(&mut app);

    // A clean first save needs no confirmation.
    ok(&mut app, "project.save_as", json!({ "path": active }));
    std::fs::rename(&active, &active_recovery).unwrap();
    std::fs::copy(&active_recovery, &other_recovery).unwrap();
    let recovery = std::fs::read(&active_recovery).unwrap();
    let status = ok(&mut app, "project.status", json!({}));
    assert_eq!(status["newer_autosave"], true);

    for (command, args, primary, autosave) in [
        ("project.save", json!({}), &active, &active_recovery),
        (
            "project.save_as",
            json!({ "path": active, "overwrite": false }),
            &active,
            &active_recovery,
        ),
        (
            "project.save_as",
            json!({ "path": other }),
            &other,
            &other_recovery,
        ),
    ] {
        let error = refused(&mut app, command, args);
        assert_eq!(
            (error.code, error.param.as_deref()),
            ("file_exists", Some("overwrite"))
        );
        assert!(!primary.exists());
        assert_eq!(std::fs::read(autosave).unwrap(), recovery);
        assert_eq!(ok(&mut app, "project.status", json!({})), status);
    }

    ok(&mut app, "project.save", json!({ "overwrite": true }));
    ok(
        &mut app,
        "project.save_as",
        json!({ "path": other, "overwrite": true }),
    );
    for path in [&active, &other, &active_recovery, &other_recovery] {
        assert_eq!(std::fs::read(path).unwrap(), recovery);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn textured_exports_preflight_all_outputs_and_preserve_existing_files() {
    use bevy::asset::RenderAssetUsages;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

    let dir = std::env::temp_dir().join(format!("tecta-textured-export-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut app = editor();
    let world = app.world_mut();
    let texture = world.resource_mut::<Assets<Image>>().add(Image::new_fill(
        Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[255, 128, 64, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    ));
    let material = world
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            base_color_texture: Some(texture),
            ..default()
        });
    let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::default());
    let id = world.resource_mut::<ObjectIds>().next();
    world.spawn((
        id,
        Mesh3d(mesh),
        Transform::default(),
        MeshMaterial3d(material),
    ));

    for (format, extension, sidecar) in [
        ("gltf", "gltf", Some("bin")),
        ("obj", "obj", Some("mtl")),
        ("usda", "usda", None),
        ("fbx", "fbx", None),
    ] {
        let path = dir.join(format!("model_{format}.{extension}"));
        let textures = dir.join(format!("model_{format}_textures"));
        std::fs::create_dir(&textures).unwrap();
        let png = textures.join("t0.png");
        std::fs::write(&png, b"keep this texture").unwrap();
        let args = json!({ "path": path, "format": format });
        let error = refused(&mut app, "export.run", args.clone());
        assert_eq!(
            (error.code, error.param.as_deref()),
            ("file_exists", Some("overwrite"))
        );
        assert_eq!(std::fs::read(&png).unwrap(), b"keep this texture");
        assert!(!path.exists());
        if let Some(sidecar) = sidecar {
            let sidecar = path.with_extension(sidecar);
            assert!(!sidecar.exists());
            std::fs::remove_file(&png).unwrap();
            std::fs::write(&sidecar, b"keep this sidecar").unwrap();
            assert_eq!(
                refused(&mut app, "export.run", args.clone()).code,
                "file_exists"
            );
            assert_eq!(std::fs::read(&sidecar).unwrap(), b"keep this sidecar");
            assert!(!path.exists());
            assert!(!png.exists());
        }
        let mut overwrite = args;
        overwrite["overwrite"] = true.into();
        ok(&mut app, "export.run", overwrite);
        assert!(path.is_file());
        assert!(std::fs::read(&png).unwrap().starts_with(b"\x89PNG"));
    }
    let fresh = dir.join("fresh.glb");
    ok(
        &mut app,
        "export.run",
        json!({ "path": fresh, "format": "glb" }),
    );
    assert!(std::fs::read(&fresh).unwrap().starts_with(b"glTF"));
    assert!(std::fs::read_dir(&dir).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".tecta-output-")
    }));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn capture_validates_aspect_derived_size_before_rendering() {
    let mut app = editor();
    let camera = id_of(&ok(
        &mut app,
        "camera.create",
        json!({ "aspect_ratio": 0.25 }),
    ));
    for (args, param) in [
        (json!({ "camera": camera }), "height"),
        (json!({ "width": 4097 }), "width"),
        (json!({ "height": 63 }), "height"),
        (
            json!({ "camera": camera, "width": 64, "height": 4097 }),
            "height",
        ),
    ] {
        let error = refused(&mut app, "view.capture", args);
        assert_eq!(
            (error.code, error.param.as_deref()),
            ("out_of_range", Some(param))
        );
        let allowed = error.allowed.unwrap();
        assert_eq!(allowed["min"].as_f64(), Some(64.0));
        assert_eq!(allowed["max"].as_f64(), Some(4096.0));
    }
    // The explicit height and ordinary default both get past validation.
    for args in [json!({}), json!({ "camera": camera, "height": 4096 })] {
        assert_eq!(
            refused(&mut app, "view.capture", args).code,
            "capture_failed"
        );
    }
}

#[test]
fn base64_pads() {
    assert_eq!(files::base64(b""), "");
    assert_eq!(files::base64(b"f"), "Zg==");
    assert_eq!(files::base64(b"fo"), "Zm8=");
    assert_eq!(files::base64(b"foo"), "Zm9v");
    assert_eq!(files::base64(b"foobar"), "Zm9vYmFy");
}

/// Stage 2: wall detail, edge bevels and roof parts, on their own walls.
fn stage2_wall_steps(app: &mut App) {
    let walls: Vec<u64> = [
        ([60, 0], [68, 0]),
        ([68, 0], [68, 6]),
        ([68, 6], [60, 6]),
        ([60, 6], [60, 0]),
    ]
    .map(|(a, b)| id_of(&ok(app, "wall.create", json!({ "start": a, "end": b }))))
    .to_vec();
    step(
        app,
        "wall.set_detail",
        json!({ "ids": walls, "faces": "outside", "preset": "classic" }),
    );
    let done = step(
        app,
        "wall.set_detail",
        json!({
            "ids": [walls[0]],
            "faces": "inside",
            "piers": { "enabled": true, "kind": "buttress", "spacing": 2 },
            "coping": { "enabled": true, "weathered": true },
        }),
    );
    let detail = &done["walls"][0]["detail"];
    let faces = [&detail["a"]["piers"], &detail["b"]["piers"]];
    assert!(faces.iter().any(|p| p["depth"] == json!(0.45)), "{faces:?}");

    let edges = ok(app, "wall.edges", json!({ "id": walls[0] }));
    assert!(!edges["edges"].as_array().unwrap().is_empty());
    step(
        app,
        "wall.bevel_edges",
        json!({ "id": walls[0], "width": 0.04, "profile": "round" }),
    );
    let error = refused(app, "wall.set_detail", json!({ "ids": walls }));
    assert_eq!(error.code, "missing_param");
    let error = refused(
        app,
        "wall.set_detail",
        json!({ "ids": walls, "piers": { "spacing": 100 } }),
    );
    assert_eq!(error.param.as_deref(), Some("piers.spacing"));

    let roof = id_of(&ok(
        app,
        "roof.create",
        json!({ "polygon": [[60, 0], [68, 0], [68, 6], [60, 6]], "shape": "gable" }),
    ));
    let part = step(
        app,
        "roof_part.create",
        json!({ "roof": roof, "at": [64, 3], "kind": "chimney" }),
    );
    let slot = part["slot"].clone();
    step(
        app,
        "roof_part.update",
        json!({ "roof": roof, "slot": slot, "width": 0.9 }),
    );
    let error = refused(
        app,
        "roof_part.create",
        json!({ "roof": roof, "at": [500, 500], "kind": "chimney" }),
    );
    assert_eq!(error.code, "does_not_fit");
    let error = refused(
        app,
        "roof_part.update",
        json!({ "roof": roof, "slot": slot, "pitch": 30 }),
    );
    assert_eq!(error.code, "not_allowed");
    step(
        app,
        "roof_part.delete",
        json!({ "roof": roof, "slot": slot }),
    );
}

/// The face of a mass whose normal points `towards`.
fn face_towards(app: &mut App, id: u64, towards: [f32; 3]) -> u64 {
    let seen = ok(app, "mass.inspect", json!({ "id": id, "limit": 500 }));
    let towards = Vec3::from_array(towards);
    seen["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            let n = |i: usize| f["normal"][i].as_f64().unwrap() as f32;
            Vec3::new(n(0), n(1), n(2)).dot(towards) > 0.99
        })
        .map(|f| f["face"].as_u64().unwrap())
        .expect("a face that way")
}

/// Stage 2: the Mass tool's face and edge edits, on masses and walls.
fn stage2_face_steps(app: &mut App) {
    let block = id_of(&ok(
        app,
        "mass.create",
        json!({ "shape": "block", "size": [2, 2], "height": 3, "center": [80, 0] }),
    ));
    let top = face_towards(app, block, [0.0, 1.0, 0.0]);
    let pulled = step(
        app,
        "mass.push_pull",
        json!({ "id": block, "face": top, "distance": 1 }),
    );
    assert_eq!(pulled["applied"], json!(1.0));
    step(
        app,
        "mass.extrude",
        json!({ "id": block, "face": top, "distance": 0.5 }),
    );
    step(
        app,
        "mass.inset",
        json!({ "id": block, "face": top, "amount": 0.2 }),
    );
    step(
        app,
        "mass.taper",
        json!({ "id": block, "face": top, "factor": 0.5 }),
    );
    let side = face_towards(app, block, [0.0, 0.0, 1.0]);
    step(
        app,
        "mass.face_grid",
        json!({ "id": block, "face": side, "mode": "recess", "cols": 1, "rows": 1 }),
    );

    let cube = id_of(&ok(
        app,
        "mass.create",
        json!({ "shape": "block", "size": [2, 2], "height": 2, "center": [84, 0] }),
    ));
    let edge = ok(app, "mass.inspect", json!({ "id": cube }))["edges"][0]["edge"].clone();
    step(
        app,
        "mass.loop_cut",
        json!({ "id": cube, "edge": edge, "cuts": 2 }),
    );
    let edge = ok(app, "mass.inspect", json!({ "id": cube }))["edges"][0]["edge"].clone();
    step(
        app,
        "mass.bevel",
        json!({ "id": cube, "edge": edge, "width": 0.1 }),
    );
    let error = refused(
        app,
        "mass.push_pull",
        json!({ "id": cube, "face": 9999, "distance": 1 }),
    );
    assert_eq!(error.code, "not_found");
    let error = refused(
        app,
        "mass.bevel",
        json!({ "id": cube, "edge": [0, 0], "width": 0.1 }),
    );
    assert_eq!(error.code, "not_found");

    let walls: Vec<u64> = [
        ([90, 0], [96, 0]),
        ([96, 0], [96, 4]),
        ([96, 4], [90, 4]),
        ([90, 4], [90, 0]),
    ]
    .map(|(a, b)| id_of(&ok(app, "wall.create", json!({ "start": a, "end": b }))))
    .to_vec();
    step(
        app,
        "mass.push_pull",
        json!({ "id": walls[0], "side": "top", "distance": 0.5 }),
    );
    step(
        app,
        "mass.extrude",
        json!({ "id": walls[0], "side": "top", "distance": 0.5 }),
    );
    let seen = ok(app, "mass.inspect", json!({ "id": walls[1] }));
    let panel = seen["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["covered"] == json!(false) && f["normal"][0].as_f64().unwrap().abs() > 0.99)
        .expect("a long face")["face"]
        .clone();
    step(
        app,
        "mass.inset",
        json!({ "id": walls[1], "face": panel, "amount": 0.3 }),
    );
    step(
        app,
        "mass.push_pull",
        json!({ "id": walls[1], "face": panel, "distance": -0.05 }),
    );
    let seen = ok(app, "mass.inspect", json!({ "id": walls[2] }));
    let upright = seen["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["from"][1] != e["to"][1])
        .expect("an upright edge")["edge"]
        .clone();
    let cut = step(
        app,
        "mass.loop_cut",
        json!({ "id": walls[2], "edge": upright, "at": 0.5 }),
    );
    assert!(cut["walls_cut"].as_array().unwrap().len() > 1, "{cut}");
    let error = refused(
        app,
        "mass.taper",
        json!({ "id": walls[0], "face": 0, "factor": 0.5 }),
    );
    assert_eq!(error.code, "wrong_type");
}

/// Stage 2: every ornament kind, its settings and its second material.
fn stage2_ornament_steps(app: &mut App) {
    let kinds = ok(app, "ornament.kinds", json!({}));
    for (i, kind) in kinds["kinds"].as_array().unwrap().iter().enumerate() {
        let made = step(
            app,
            "ornament.create",
            json!({ "kind": kind["kind"], "at": [100 + 10 * i, 40] }),
        );
        let setting = kind["settings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["type"] == json!("metres"))
            .expect("a length");
        let (key, default) = (setting["key"].as_str().unwrap(), &setting["default"]);
        let (min, max) = (setting["min"].as_f64(), setting["max"].as_f64());
        let other = if default.as_f64() == max { min } else { max };
        step(
            app,
            "ornament.update",
            json!({ "id": id_of(&made), "settings": { key: other } }),
        );
    }
    let window = id_of(&ok(
        app,
        "ornament.create",
        json!({ "kind": "window", "at": [100, 60], "settings": { "glass": true } }),
    ));
    let seen = ok(app, "object.get", json!({ "id": window }));
    assert_eq!(seen["ornament"]["second_material"], "Glass", "{seen}");
    let library = ok(app, "material.list", json!({}));
    let material = library["materials"][2]["id"].clone();
    step(
        app,
        "material.assign",
        json!({ "ids": [window], "material": material, "slot": "secondary" }),
    );
    let error = refused(
        app,
        "ornament.update",
        json!({ "id": window, "settings": { "no_such": 1 } }),
    );
    assert_eq!(error.code, "unknown_param");
}

/// Stage 2: the Array tool, editable arrays and modules.
fn stage2_repeat_steps(app: &mut App) {
    let block = |app: &mut App, x: i32| {
        id_of(&ok(
            app,
            "mass.create",
            json!({ "shape": "block", "size": [1, 1], "height": 1, "center": [x, 80] }),
        ))
    };
    let a = block(app, 0);
    let made = step(
        app,
        "array.make",
        json!({ "ids": [a], "mode": "line", "count": 3, "step": [2, 0, 0] }),
    );
    assert_eq!(made["ids"].as_array().unwrap().len(), 3);
    step(
        app,
        "array.make",
        json!({ "ids": [a], "mode": "ring", "count": 5, "centre": [0, 90], "full_circle": true }),
    );
    let path = id_of(&ok(
        app,
        "wall.create",
        json!({ "start": [0, 95], "end": [10, 95] }),
    ));
    step(
        app,
        "array.make",
        json!({ "ids": [a], "mode": "wall", "path": path, "spacing": 3 }),
    );
    let error = refused(
        app,
        "array.make",
        json!({ "ids": [a], "mode": "line", "angle": 10 }),
    );
    assert_eq!(error.code, "not_allowed");

    for (i, kind) in ["linear", "vertical", "mirrored"].into_iter().enumerate() {
        let source = block(app, 10 + 5 * i as i32);
        let array = step(
            app,
            "array.create",
            json!({ "ids": [source], "kind": kind }),
        );
        let change = match kind {
            "linear" => json!({ "id": id_of(&array), "count": 4, "spacing": [0, 0, 2] }),
            "vertical" => json!({ "id": id_of(&array), "vertical_spacing": 2.5 }),
            _ => json!({ "id": id_of(&array), "mirror_axis": "z", "mirror_offset": 1 }),
        };
        step(app, "array.update", change);
        let real = step(app, "array.dissolve", json!({ "id": id_of(&array) }));
        assert!(real["ids"].as_array().unwrap().len() > 1, "{real}");
    }

    let source = block(app, 40);
    let saved = ok(
        app,
        "module.save",
        json!({ "ids": [source], "name": "Plinth" }),
    );
    assert_eq!(
        ok(app, "module.list", json!({}))["modules"][0]["name"],
        "Plinth"
    );
    step(
        app,
        "module.place",
        json!({ "module": saved["module"], "at": [44, 80] }),
    );
    step(
        app,
        "module.place",
        json!({ "module": saved["module"], "at": [48, 80], "as_array": true }),
    );
    let error = refused(app, "module.delete", json!({ "module": saved["module"] }));
    assert_eq!(error.code, "confirmation_required");
    ok(
        app,
        "module.delete",
        json!({ "module": saved["module"], "confirm": true }),
    );
}

/// Stage 2: the asset library, placement and fence pieces. Loading a file
/// needs the task pool, so the entry is made ready directly here.
fn stage2_asset_steps(app: &mut App) {
    let dir = std::env::temp_dir().join(format!("tecta-stage2-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("crate.obj");
    std::fs::write(&file, "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
    let path = file.display().to_string();
    let added = ok(app, "asset.register", json!({ "path": path }));
    assert_eq!(added["added"], true);
    let error = refused(
        app,
        "asset.place",
        json!({ "path": path, "point": [0, 0, 0] }),
    );
    assert_eq!(error.code, "not_ready");
    let changed = ok(
        app,
        "asset.update",
        json!({ "path": path, "category": "Props", "metres_per_unit": 0.5 }),
    );
    assert_eq!(changed["category"], "Props");
    let world = app.world_mut();
    let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::default());
    let material = world
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::default());
    world
        .resource_mut::<crate::library::Library>()
        .insert_ready_for_test(file.clone(), mesh, material, 1.0);

    let placed = step(
        app,
        "asset.place",
        json!({ "path": path, "point": [120, 0, 0] }),
    );
    let object = id_of(&placed);
    assert_eq!(placed["placement"]["mode"], "floor", "{placed}");
    step(
        app,
        "placement.update",
        json!({ "ids": [object], "rotation_deg": 45, "offset": 0.2 }),
    );
    step(
        app,
        "placement.place",
        json!({ "id": object, "point": [121, 1, 0], "mode": "wall", "normal": [0, 0, 1] }),
    );
    let block = id_of(&ok(
        app,
        "mass.create",
        json!({ "shape": "block", "size": [1, 1], "height": 1, "center": [124, 0] }),
    ));
    step(
        app,
        "placement.place",
        json!({ "id": block, "point": [126, 0, 0] }),
    );
    step(
        app,
        "asset.set_uv",
        json!({ "ids": [object], "auto": true }),
    );

    ok(
        app,
        "asset.update",
        json!({ "path": path, "opening": "window", "width": 1.2 }),
    );
    let wall = id_of(&ok(
        app,
        "wall.create",
        json!({ "start": [130, 0], "end": [136, 0] }),
    ));
    step(
        app,
        "asset.place",
        json!({ "path": path, "wall": wall, "along": 3 }),
    );

    let fence = id_of(&ok(
        app,
        "fence.create",
        json!({ "points": [[140, 0], [146, 0]] }),
    ));
    step(
        app,
        "fence.set_pieces",
        json!({ "id": fence, "post": path }),
    );
    step(app, "fence.set_pieces", json!({ "id": fence, "post": "" }));

    failed_stage2_batch(app, &path);

    let error = refused(app, "asset.unregister", json!({ "path": path }));
    assert_eq!(error.code, "confirmation_required");
    ok(
        app,
        "asset.unregister",
        json!({ "path": path, "confirm": true }),
    );
    assert_eq!(ok(app, "asset.list", json!({}))["assets"], json!([]));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Stage 2: look, environment and view settings are not undo steps.
fn stage2_view_steps(app: &mut App) {
    let steps = undo_steps(app);
    let look = ok(app, "look.set", json!({ "preset": "noon", "haze": 0.5 }));
    assert_eq!(
        (look["enabled"].clone(), look["haze"].clone()),
        (json!(true), json!(0.5))
    );
    assert_eq!(ok(app, "look.get", json!({}))["time"], json!(12.5));
    let hdri = ok(
        app,
        "environment.set_hdri",
        json!({ "enabled": true, "rotation_deg": 90 }),
    );
    assert_eq!(hdri["rotation_deg"], json!(90.0));
    let shading = ok(
        app,
        "view.set_display",
        json!({ "colors": "random", "shuffle": true, "center": true }),
    );
    assert_eq!(shading["shading"]["colors"], "random", "{shading}");
    let shown = ok(
        app,
        "building.set_view",
        json!({ "mode": "partial", "level": 0, "hide_ceilings": true }),
    );
    assert_eq!(shown["mode"], "partial");
    ok(
        app,
        "building.set_view",
        json!({ "mode": "full", "clear_hidden": true }),
    );
    assert!(ok(app, "scene.validate", json!({}))["issues"].is_array());
    assert_eq!(
        ok(app, "project.missing_assets", json!({}))["missing"],
        json!([])
    );
    assert_eq!(undo_steps(app), steps, "view settings made an undo step");
    let error = refused(app, "look.set", json!({ "time": 30 }));
    assert_eq!(error.param.as_deref(), Some("time"));
    let error = refused(app, "view.set_mode", json!({ "mode": "top" }));
    assert_eq!(error.code, "not_ready");
}

/// Stage 2: cloth. The solver needs rendering, so a moved shape is put in
/// directly to reset from.
fn stage2_cloth_steps(app: &mut App) {
    let curtain = step(app, "cloth.create", json!({ "kind": "curtain" }));
    step(
        app,
        "cloth.create",
        json!({ "kind": "tablecloth", "size": [1, 1], "position": [150, 1, 0] }),
    );
    let id = id_of(&curtain);
    step(
        app,
        "cloth.update",
        json!({ "id": id, "cells": [8, 8], "pins": "ends", "wind_pressure": 2 }),
    );
    let started = ok(app, "cloth.simulate", json!({ "id": id }));
    assert_eq!(started["cloth"]["running"], true, "{started}");
    ok(app, "cloth.simulate", json!({ "id": id, "run": false }));
    let world = app.world_mut();
    let e = scene::entity(world, id, "id").unwrap();
    world
        .entity_mut(e)
        .insert(crate::cloth::Snapshot::project_fixture());
    step(app, "cloth.reset", json!({ "id": id }));
    step(app, "cloth.bake", json!({ "id": id }));
    let error = refused(app, "cloth.reset", json!({ "id": id }));
    assert_eq!(error.code, "wrong_type");
}

/// Every kind of Stage 2 change in one batch that fails at its last step:
/// nothing may stay.
fn failed_stage2_batch(app: &mut App, path: &str) {
    let block = id_of(&ok(
        app,
        "mass.create",
        json!({ "shape": "block", "size": [1, 1], "height": 1, "center": [160, 0] }),
    ));
    let wall = id_of(&ok(
        app,
        "wall.create",
        json!({ "start": [164, 0], "end": [170, 0] }),
    ));
    let fence = id_of(&ok(
        app,
        "fence.create",
        json!({ "points": [[174, 0], [178, 0]] }),
    ));
    let seen = ok(app, "mass.inspect", json!({ "id": wall }));
    let panel = seen["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["covered"] == json!(false) && f["normal"][2].as_f64().unwrap().abs() > 0.99)
        .expect("a long face")["face"]
        .clone();
    let labels = app.world().resource::<History>().undo_labels().len();
    let error = refused(
        app,
        "batch",
        json!({ "commands": [
            { "command": "array.create", "args": { "ids": [block], "kind": "linear" } },
            { "command": "roof.create", "as": "roof", "args": {
                "polygon": [[180, 0], [188, 0], [188, 6], [180, 6]], "shape": "gable" } },
            { "command": "roof_part.create", "args": {
                "roof": "$roof", "at": [184, 3], "kind": "chimney" } },
            { "command": "mass.inset", "args": { "id": wall, "face": panel, "amount": 0.3 } },
            { "command": "cloth.create", "args": { "kind": "curtain" } },
            { "command": "fence.set_pieces", "args": { "id": fence, "post": path } },
            { "command": "mass.push_pull", "args": { "id": wall, "face": 9999, "distance": 1 } },
        ] }),
    );
    assert!(error.message.contains('6'), "{error:?}");
    assert_eq!(
        app.world().resource::<History>().undo_labels().len(),
        labels
    );
}

#[test]
fn register_takes_every_importer_extension() {
    let mut app = editor();
    let dir = std::env::temp_dir().join(format!("tecta-register-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in [
        "a.glb", "b.GLTF", "c.obj", "d.FBX", "e.usd", "f.usda", "g.usdc", "h.usdz",
    ] {
        let file = dir.join(name);
        std::fs::write(&file, "").unwrap();
        ok(&mut app, "asset.register", json!({ "path": file }));
    }
    let text = dir.join("notes.txt");
    std::fs::write(&text, "").unwrap();
    let error = refused(&mut app, "asset.register", json!({ "path": text }));
    assert_eq!(error.code, "invalid_value");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_taller_storey_takes_what_is_above_with_it() {
    let app = &mut editor();
    let walls = room(app);
    let first = ok(app, "level.list", json!({}))["active"].clone();
    ok(app, "level.create", json!({}));
    let upper = room(app);
    let before = ok(app, "object.get", json!({ "id": upper[0] }));
    let from = before["elevation"].as_f64().unwrap();
    let lower = ok(app, "object.get", json!({ "id": walls[0] }));
    let height = lower["height"].as_f64().unwrap();
    ok(
        app,
        "level.update",
        json!({ "id": first, "height": height + 0.8, "move_above": true }),
    );
    let lower = ok(app, "object.get", json!({ "id": walls[0] }));
    let after = ok(app, "object.get", json!({ "id": upper[0] }));
    let close = |v: &Value, want: f64| (v.as_f64().unwrap() - want).abs() < 1e-3;
    assert!(close(&lower["height"], height + 0.8), "{lower}");
    assert!(close(&after["elevation"], from + 0.8), "{after}");
    ok(app, "history.undo", json!({}));
    let back = ok(app, "object.get", json!({ "id": upper[0] }));
    assert_eq!(back["elevation"], before["elevation"]);
}

#[test]
fn a_built_roof_takes_a_covering_and_ends() {
    let app = &mut editor();
    room(app);
    let roof = id_of(&ok(
        app,
        "roof.create",
        json!({ "shape": "hip", "covering": "clay", "gutters": true }),
    ));
    let made = ok(app, "object.get", json!({ "id": roof }));
    assert_eq!(made["style"], "built", "{made}");
    assert_eq!(made["covering"], "clay");
    ok(
        app,
        "roof.update",
        json!({ "id": roof, "end_at": [6, 2], "end": "gable" }),
    );
    let made = ok(app, "object.get", json!({ "id": roof }));
    assert_eq!(made["ends"][0]["end"], "gable", "{made}");
    // A mansard starts steep, and a plain solid is still there to have.
    ok(
        app,
        "roof.update",
        json!({ "id": roof, "shape": "mansard" }),
    );
    let made = ok(app, "object.get", json!({ "id": roof }));
    assert!(made["pitch"].as_f64().unwrap() > 55.0);
    ok(app, "roof.update", json!({ "id": roof, "style": "solid" }));
    refused(app, "roof.update", json!({ "id": roof, "end": "hip" }));
    refused(app, "floor.create", json!({ "covering": "slate" }));
}

#[test]
fn a_window_takes_a_design_and_its_settings() {
    let mut app = editor();
    let app = &mut app;
    let wall = room(app)[0];
    let made = ok(
        app,
        "fixture.create",
        json!({ "wall": wall, "kind": "window", "design": "casement", "settings": { "guard": 0 } }),
    );
    let id = id_of(&made);
    assert_eq!(undo_steps(app), 5);
    let seen = ok(app, "object.get", json!({ "id": id }));
    assert_eq!(seen["design"], "casement", "{seen}");
    assert_eq!(seen["settings"]["guard"], 0.0);
    step(
        app,
        "fixture.update",
        json!({ "id": id, "settings": { "hood": "Cornice" }, "width": 2 }),
    );
    let e = refused(
        app,
        "fixture.update",
        json!({ "id": id, "settings": { "wings": 2 } }),
    );
    assert_eq!(e.code, "unknown_param");
    let paint = ok(app, "material.list", json!({}))["materials"][2]["id"].clone();
    step(
        app,
        "material.assign",
        json!({ "ids": [id], "material": paint, "part": "stone" }),
    );
    let e = refused(
        app,
        "material.assign",
        json!({ "ids": [id], "material": paint, "part": "top" }),
    );
    assert_eq!(e.code, "not_allowed");
    // The brush paints the wood; the stone stays as it is.
    let stone = |app: &mut App| {
        let mut q = app
            .world_mut()
            .query::<(&crate::scene::ObjectId, &crate::materials::MaterialSlots)>();
        let (_, s) = q.iter(app.world()).find(|(k, _)| k.0 == id).unwrap();
        s.faces.of.clone()
    };
    let before = stone(app);
    step(
        app,
        "material.assign",
        json!({ "ids": [id], "material": paint }),
    );
    assert_eq!(stone(app), before);
    step(
        app,
        "fixture.update",
        json!({ "id": id, "design": "plain" }),
    );
    let door = json!({ "wall": wall, "kind": "door", "at": 1, "design": "casement" });
    assert_eq!(refused(app, "fixture.create", door).code, "not_allowed");
}
