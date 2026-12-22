//! Whole runs with the installed Python against a headless editor: the
//! process, the connection, the command queue and the one undo step.

use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::window::RequestRedraw;
use bevy_egui::egui;
use serde_json::{Value, json};

use super::*;
use crate::commands::tests::editor as headless;
use crate::commands::{Job, Outcome, execute};
use crate::history::{Change, History, HistoryRequest, Transaction};
use crate::scene::ObjectId;

/// The editor with the queue and the runner; `None` without a Python.
fn app() -> Option<App> {
    if std::process::Command::new("py")
        .args(["-3", "-c", ""])
        .status()
        .is_err()
    {
        println!("skipped: no Python on this PC");
        return None;
    }
    let mut app = headless();
    app.init_resource::<Queue>()
        .add_message::<RequestRedraw>()
        .insert_resource(Scripts::in_dir(None))
        .add_systems(Update, (drive, commands::run_queue).chain());
    Some(app)
}

fn start_script(app: &mut App, source: &str) {
    let mut scripts = app.world_mut().resource_mut::<Scripts>();
    scripts.editor.text = source.into();
    scripts.run_requested = true;
    app.update();
}

#[track_caller]
fn until(app: &mut App, done: impl Fn(&mut App) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done(app) {
        assert!(Instant::now() < end, "timed out: {}", printed(app));
        std::thread::sleep(Duration::from_millis(2));
        app.update();
    }
}

fn ended(app: &mut App) -> bool {
    !app.world().resource::<Scripts>().running()
}

#[track_caller]
fn run_script(app: &mut App, source: &str) {
    start_script(app, source);
    until(app, ended);
}

fn command(app: &mut App, name: &str, args: Value) -> Value {
    let outcome = execute(app.world_mut(), name, args).unwrap();
    app.update();
    match outcome {
        Outcome::Done(value) => value,
        Outcome::Wait(_) => panic!("{name} waits"),
    }
}

fn walls(app: &mut App) -> usize {
    command(app, "object.list", json!({ "type": "wall" }))["objects"]
        .as_array()
        .unwrap()
        .len()
}

fn steps(app: &mut App) -> Vec<String> {
    command(app, "history.list", json!({}))["undo"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect()
}

fn status(app: &App) -> &Status {
    &app.world().resource::<Scripts>().status
}

fn printed(app: &App) -> String {
    process::lock(&app.world().resource::<Scripts>().output).text()
}

#[test]
fn a_run_is_one_undo_step() {
    let Some(mut app) = app() else { return };
    command(
        &mut app,
        "wall.create",
        json!({ "start": [0, 9], "end": [4, 9] }),
    );
    run_script(
        &mut app,
        "import tecta\n\
         for i in range(3):\n\
         \x20   wall = tecta.wall.create(start=[0, i * 2], end=[4, i * 2])\n\
         \x20   tecta.opening.create(wall=wall['id'], at=2, width=1, height=1, sill=1)\n\
         try:\n\
         \x20   tecta.wall.create(start=[0, 0], end=[0, 0])\n\
         except tecta.Error as error:\n\
         \x20   print('refused', error.code)\n\
         result = tecta.batch(commands=[{'command': 'wall.create',\n\
         \x20   'args': {'start': [8, 0], 'end': [12, 0]}}])\n\
         print('한글', len(tecta.object.list(type='wall')['objects']))\n",
    );
    assert!(!status(&app).error, "{:?} {}", status(&app), printed(&app));
    assert!(printed(&app).contains("refused"));
    assert!(printed(&app).contains("한글 5"), "{}", printed(&app));
    assert_eq!(walls(&mut app), 5);
    assert_eq!(steps(&mut app).len(), 2);
    assert_eq!(steps(&mut app)[0], "Script: untitled.py");
    command(&mut app, "history.undo", json!({}));
    assert_eq!(walls(&mut app), 1);
    command(&mut app, "history.redo", json!({}));
    assert_eq!(walls(&mut app), 5);
}

#[test]
fn an_error_names_its_line_and_leaves_the_scene() {
    let Some(mut app) = app() else { return };
    let before = command(&mut app, "scene.summary", json!({}));
    run_script(
        &mut app,
        "import tecta\n\
         tecta.wall.create(start=[0, 0], end=[4, 0])\n\
         def fail():\n\
         \x20   tecta.wall.create(start=[0, 0], end=[0, 0])\n\
         fail()\n",
    );
    assert_eq!(app.world().resource::<Scripts>().error_line, Some(4));
    assert!(
        status(&app)
            .text
            .starts_with("Error on line 4: tecta.Error")
    );
    assert!(status(&app).text.contains("undone"));
    assert!(printed(&app).contains("Traceback") && printed(&app).contains("line 5"));
    assert_eq!(walls(&mut app), 0);
    assert!(steps(&mut app).is_empty());
    // The scene is as before; only Redo now holds the run.
    let mut after = command(&mut app, "scene.summary", json!({}));
    assert_eq!(after["redo"], "Script: untitled.py");
    after["redo"] = before["redo"].clone();
    assert_eq!(after, before);
    // The id it took stays its own.
    let next = command(
        &mut app,
        "wall.create",
        json!({ "start": [0, 0], "end": [4, 0] }),
    );
    assert_eq!(next["id"], 2);

    run_script(&mut app, "x = 1\ny = (\n");
    assert_eq!(app.world().resource::<Scripts>().error_line, Some(2));
    assert!(status(&app).text.contains("SyntaxError"));
    run_script(&mut app, "import sys\nsys.exit(7)\n");
    assert!(status(&app).text.contains("code 7"), "{:?}", status(&app));
}

#[test]
fn a_script_may_not_move_history_or_replace_the_scene() {
    let Some(mut app) = app() else { return };
    run_script(
        &mut app,
        "import tecta\n\
         for name, args in (('history.undo', {}), ('history.redo', {}),\n\
         \x20   ('project.new', {'discard_unsaved': True}),\n\
         \x20   ('project.open', {'path': 'C:/x.tecta', 'discard_unsaved': True})):\n\
         \x20   try:\n\
         \x20       tecta.call(name, **args)\n\
         \x20   except tecta.Error as error:\n\
         \x20       print(name, error.code)\n",
    );
    assert_eq!(
        printed(&app).matches("not_allowed_in_script").count(),
        4,
        "{}",
        printed(&app)
    );
}

#[test]
fn stop_ends_an_endless_loop_and_takes_the_edits_back() {
    let Some(mut app) = app() else { return };
    for source in [
        "import tecta\ntecta.wall.create(start=[0, 0], end=[4, 0])\nprint('go')\nwhile True:\n    pass\n",
        "import tecta, itertools\nfor i in itertools.count():\n    tecta.wall.create(start=[0, i], end=[4, i])\n    print('go')\n",
        "import tecta\ntecta.wall.create(start=[0, 0], end=[4, 0])\nwhile True:\n    print('go' * 100)\n",
        // A process of its own does not outlive the run or keep it open.
        "import tecta, subprocess, sys\ntecta.wall.create(start=[0, 0], end=[4, 0])\nsubprocess.Popen([sys.executable, '-c', 'import time; time.sleep(600)'])\nprint('go', flush=True)\nwhile True:\n    pass\n",
    ] {
        start_script(&mut app, source);
        until(&mut app, |app| printed(app).contains("go"));
        // Anything else is kept out of the run's way.
        let (reply, answer) = std::sync::mpsc::channel();
        let submit = app
            .world()
            .resource::<Queue>()
            .submit(std::sync::Arc::new(|| {}));
        submit.send(Job {
            run: None,
            command: "wall.create".into(),
            args: json!({ "start": [0, 50], "end": [4, 50] }),
            reply,
        });
        let answered = |app: &mut App| {
            app.update();
            answer.try_recv().ok()
        };
        let end = Instant::now() + Duration::from_secs(30);
        let refused = loop {
            if let Some(result) = answered(&mut app) {
                break result;
            }
            assert!(Instant::now() < end);
        };
        assert_eq!(refused.unwrap_err().code, "script_running");
        // Undo keys and buttons wait too.
        assert!(app.world().contains_resource::<commands::ScriptRun>());
        app.world_mut().write_message(HistoryRequest::Undo);

        app.world_mut().resource_mut::<Scripts>().stop_requested = true;
        app.update();
        assert!(ended(&mut app), "stop takes one frame");
        assert!(status(&app).text.starts_with("Stopped"));
        for _ in 0..5 {
            app.update();
        }
        assert_eq!(walls(&mut app), 0, "{source}");
        assert!(steps(&mut app).is_empty());
    }
    run_script(&mut app, "print('next run is fine')\n");
    assert!(!status(&app).error);
    assert!(printed(&app).contains("next run is fine"));
}

#[test]
fn a_failed_run_takes_back_many_kinds_of_edit() {
    let Some(mut app) = app() else { return };
    let wall = command(
        &mut app,
        "wall.create",
        json!({ "start": [0, 0], "end": [6, 0] }),
    )["id"]
        .as_u64()
        .unwrap();
    let block = |app: &mut App, x: i32| {
        command(
            app,
            "mass.create",
            json!({ "shape": "block", "center": [x, 5], "size": [1, 1], "height": 1 }),
        )["id"]
            .as_u64()
            .unwrap()
    };
    let (one, two) = (block(&mut app, 0), block(&mut app, 3));
    let state = |app: &mut App| {
        let objects = command(app, "object.list", json!({}));
        let details: Vec<Value> = [wall, one, two]
            .iter()
            .map(|id| command(app, "object.get", json!({ "id": id })))
            .collect();
        (
            objects,
            details,
            command(app, "material.list", json!({})),
            command(app, "level.list", json!({})),
            steps(app),
        )
    };
    let before = state(&mut app);
    run_script(
        &mut app,
        &format!(
            "import tecta\n\
             tecta.wall.update(id={wall}, height=5.0)\n\
             tecta.opening.create(wall={wall}, at=3, width=1, height=1, sill=1)\n\
             m = tecta.material.create(name='Script brick')\n\
             tecta.material.assign(ids=[{wall}], material=m['id'])\n\
             tecta.level.create(name='Attic')\n\
             tecta.object.group(ids=[{one}, {two}])\n\
             tecta.object.delete(ids=[{wall}])\n\
             raise ValueError('after many edits')\n"
        ),
    );
    assert_eq!(
        app.world().resource::<Scripts>().error_line,
        Some(9),
        "{}",
        printed(&app)
    );
    assert_eq!(state(&mut app), before);
    command(&mut app, "history.redo", json!({}));
    assert_ne!(command(&mut app, "object.list", json!({})), before.0);
    // What the run made keeps its ids; new things get others.
    command(
        &mut app,
        "wall.create",
        json!({ "start": [0, 30], "end": [4, 30] }),
    );
    command(&mut app, "material.create", json!({ "name": "After" }));
    let mut ids: Vec<u64> = app
        .world_mut()
        .query::<&ObjectId>()
        .iter(app.world())
        .map(|id| id.0)
        .collect();
    let count = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), count);
    let mut materials: Vec<String> = command(&mut app, "material.list", json!({}))["materials"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].to_string())
        .collect();
    let count = materials.len();
    materials.sort();
    materials.dedup();
    assert_eq!(materials.len(), count);
    for _ in 0..3 {
        command(&mut app, "history.undo", json!({}));
    }
    assert_eq!(walls(&mut app), 1);
}

/// Moves an object as the Details panel or the gizmo does: the scene first,
/// then a transaction of its own.
fn drag_by_hand(app: &mut App, id: u64, x: f32) {
    let world = app.world_mut();
    let (entity, before) = world
        .query::<(Entity, &ObjectId, &Transform)>()
        .iter(world)
        .find(|(_, object, _)| object.0 == id)
        .map(|(entity, _, transform)| (entity, *transform))
        .unwrap();
    let mut after = before;
    after.translation.x = x;
    *world.get_mut::<Transform>(entity).unwrap() = after;
    world.resource_mut::<History>().record(Transaction::new(
        "Edit transform",
        vec![Change::Transform {
            id: ObjectId(id),
            before,
            after,
        }],
    ));
}

fn x_of(app: &mut App, id: u64) -> f64 {
    command(app, "object.get", json!({ "id": id }))["transform"]["position"][0]
        .as_f64()
        .unwrap()
}

#[test]
fn hand_edits_during_a_run_belong_to_its_step() {
    let Some(mut app) = app() else { return };
    let block = command(
        &mut app,
        "mass.create",
        json!({ "shape": "block", "center": [0, 0], "size": [1, 1], "height": 1 }),
    )["id"]
        .as_u64()
        .unwrap();
    let before = steps(&mut app);
    let flag = std::env::temp_dir().join(format!("tecta-hand-{}", std::process::id()));
    let _ = std::fs::remove_file(&flag);
    let source = format!(
        "import tecta, os, time\n\
         tecta.object.transform(ids=[{block}], position=[3, 0.5, 0])\n\
         print('go', flush=True)\n\
         while not os.path.exists(r'{}'):\n\
         \x20   time.sleep(0.01)\n",
        flag.display()
    );

    // Ending well: one step, and undoing it is the scene before the run.
    start_script(&mut app, &source);
    until(&mut app, |app| printed(app).contains("go"));
    drag_by_hand(&mut app, block, 3.6);
    app.world_mut().write_message(HistoryRequest::Undo);
    app.update();
    assert_eq!(x_of(&mut app, block), 3.6);
    std::fs::write(&flag, "").unwrap();
    until(&mut app, ended);
    app.update();
    assert_eq!(steps(&mut app).len(), before.len() + 1);
    command(&mut app, "history.undo", json!({}));
    assert_eq!(x_of(&mut app, block), 0.0);
    command(&mut app, "history.redo", json!({}));
    assert_eq!(x_of(&mut app, block), 3.6);
    command(&mut app, "history.undo", json!({}));

    // Stopped, with the mouse still down: the script ends at once, the scene
    // is settled once the drag is recorded.
    std::fs::remove_file(&flag).unwrap();
    app.init_resource::<ButtonInput<MouseButton>>();
    start_script(&mut app, &source);
    until(&mut app, |app| printed(app).contains("go"));
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.world_mut().resource_mut::<Scripts>().stop_requested = true;
    app.update();
    assert!(!ended(&mut app));
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    app.update();
    drag_by_hand(&mut app, block, 3.6);
    until(&mut app, ended);
    assert_eq!(x_of(&mut app, block), 0.0);
    assert_eq!(steps(&mut app), before);
    assert!(status(&app).text.contains("by hand too"));
    // Not thrown away.
    command(&mut app, "history.redo", json!({}));
    assert_eq!(x_of(&mut app, block), 3.6);
}

#[test]
fn a_field_open_when_a_run_is_stopped_is_left_first() {
    let Some(mut app) = app() else { return };
    let block = command(
        &mut app,
        "mass.create",
        json!({ "shape": "block", "center": [0, 0], "size": [1, 1], "height": 1 }),
    )["id"]
        .as_u64()
        .unwrap();
    let before = steps(&mut app);
    let ctx = egui::Context::default();
    let mut context = EguiContext::default();
    *context.get_mut() = ctx.clone();
    app.world_mut().spawn((context, PrimaryEguiContext));
    // One frame of a panel with a field; true when it loses the keyboard.
    let pass = |id: egui::Id, take: bool| {
        let mut lost = false;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let field = ui.add(egui::TextEdit::singleline(&mut String::new()).id(id));
            if take {
                field.request_focus();
            }
            lost = field.lost_focus();
        });
        output.textures_delta.clear();
        lost
    };
    let source = format!(
        "import tecta\n\
         tecta.object.transform(ids=[{block}], position=[3, 0.5, 0])\n\
         print('go', flush=True)\n\
         while True:\n\
         \x20   pass\n"
    );
    let field = egui::Id::new("details");
    start_script(&mut app, &source);
    until(&mut app, |app| printed(app).contains("go"));
    pass(field, true);
    pass(field, false);
    app.world_mut().resource_mut::<Scripts>().stop_requested = true;
    app.update();
    assert!(!ended(&mut app));
    // The panel sees the loss and records what was typed.
    assert!(pass(field, false));
    drag_by_hand(&mut app, block, 5.0);
    until(&mut app, ended);
    assert_eq!(x_of(&mut app, block), 0.0);
    assert_eq!(steps(&mut app), before);
    command(&mut app, "history.redo", json!({}));
    assert_eq!(x_of(&mut app, block), 5.0);
    command(&mut app, "history.undo", json!({}));

    // The script editor having the keyboard does not delay Stop.
    let generation = app.world().resource::<Scripts>().editor.generation;
    for own in [panel::code_id(generation), panel::path_id()] {
        start_script(&mut app, &source);
        until(&mut app, |app| printed(app).contains("go"));
        pass(own, true);
        pass(own, false);
        app.world_mut().resource_mut::<Scripts>().stop_requested = true;
        app.update();
        assert!(ended(&mut app));
    }
}

#[test]
fn files_an_unsaved_script_writes_stay() {
    let Some(mut app) = app() else { return };
    let home = std::env::temp_dir().join(format!("tecta-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    app.world_mut().resource_mut::<Scripts>().home = home.clone();
    for (name, rest) in [("ok.txt", ""), ("error.txt", "raise ValueError()\n")] {
        run_script(
            &mut app,
            &format!("open('{name}', 'w').write('data')\n{rest}"),
        );
        assert_eq!(std::fs::read_to_string(home.join(name)).unwrap(), "data");
    }
    start_script(
        &mut app,
        "open('stop.txt', 'w').write('data')\nprint('go', flush=True)\nwhile True:\n    pass\n",
    );
    until(&mut app, |app| printed(app).contains("go"));
    app.world_mut().resource_mut::<Scripts>().stop_requested = true;
    until(&mut app, ended);
    assert_eq!(
        std::fs::read_to_string(home.join("stop.txt")).unwrap(),
        "data"
    );
    let _ = std::fs::remove_dir_all(&home);
}
