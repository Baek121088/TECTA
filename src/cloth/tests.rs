use super::*;
use crate::history::{Change, History, HistoryPlugin, HistoryRequest, Transaction};
use bevy::mesh::VertexAttributeValues;
use solver::DT;

fn curtain() -> Cloth {
    let mut s = Settings::new(true, 0.);
    s.cells = UVec2::new(10, 12);
    Cloth::new(s)
}

fn rail() -> Mat4 {
    Mat4::from_translation(Vec3::Y * 2.4)
}

#[test]
fn wind_moves_fabric_without_moving_pins_and_pause_halts_steps() {
    let mut cloth = curtain();
    cloth.settings.pressure = 0.8;
    cloth.start();
    for _ in 0..180 {
        cloth.advance(DT, rail(), None);
        for p in &cloth.points[..11] {
            assert_eq!(p.rest, p.current);
        }
    }
    assert!(cloth.points.last().unwrap().current.z > 0.1);
    let pose = cloth.snapshot();
    cloth.running = false;
    assert!(!cloth.advance(1., rail(), None));
    assert_eq!(pose.positions, cloth.snapshot().positions);
    let reset = Snapshot::new(cloth.settings).restore();
    assert!(
        reset
            .points
            .iter()
            .all(|p| p.current == p.rest && p.previous == p.rest)
    );
    assert!(!reset.running);
}

#[test]
fn disturbed_curtain_settles_and_stops_stepping() {
    let mut cloth = curtain();
    cloth.points.last_mut().unwrap().previous.z = -0.05;
    cloth.start();
    for _ in 0..2400 {
        cloth.advance(DT, rail(), None);
        assert!(
            cloth
                .points
                .iter()
                .all(|p| p.current.is_finite() && p.current.length() < 4.)
        );
    }
    assert!(!cloth.running);
    assert!(cloth.quiet_steps >= 60);
    assert!(!cloth.advance(0.5, rail(), None));
}

#[test]
fn sustained_wind_stays_finite_with_light_fabric_and_no_damping() {
    let mut cloth = curtain();
    cloth.settings.damping = 0.;
    cloth.settings.pressure = 30.;
    cloth.settings.mass = 0.02;
    cloth.start();
    for i in 0..3000 {
        cloth.settings.wind.z = if i % 120 < 60 { 1. } else { -1. };
        cloth.advance(DT, rail(), None);
        assert!(cloth.running);
        assert!(
            cloth
                .points
                .iter()
                .all(|p| p.current.is_finite() && p.current.length() < 5.)
        );
    }
}

#[test]
fn tablecloth_drapes_around_box_and_does_not_tunnel_through_slab() {
    let mut cloth = Cloth::new(Settings::new(false, 0.));
    let table = Support {
        center: Vec3::Y * 0.5,
        half: Vec3::splat(0.5),
        rotation: Quat::IDENTITY,
        shape: Shape::Box,
    };
    let world = Mat4::from_translation(Vec3::Y * 1.08);
    cloth.start();
    for _ in 0..600 {
        cloth.advance(DT, world, Some(table));
        for point in &cloth.points {
            let p = world.transform_point3(point.current);
            assert!(p.y >= 0.);
            if p.x.abs() <= 0.5 && p.z.abs() <= 0.5 {
                assert!(p.y >= 1.);
            }
        }
    }
    let middle = world.transform_point3(cloth.points[220].current);
    assert!((1.0..1.02).contains(&middle.y), "{middle:?}");
    assert!(cloth.points.iter().any(|p| p.current.y < -0.25));
    let slab = Support {
        half: Vec3::new(0.5, 0.005, 0.5),
        ..table
    };
    assert!(slab.contact(Vec3::Y * 0.48, Vec3::Y * 0.53).unwrap().y > 0.505);
}

#[test]
fn ground_and_sphere_contact_and_bounded_catchup() {
    let sphere = Support {
        center: Vec3::Y,
        half: Vec3::splat(0.5),
        rotation: Quat::IDENTITY,
        shape: Shape::Sphere,
    };
    assert!(sphere.contact(Vec3::Y, Vec3::Y).unwrap().y > 1.5);
    let mut cloth = Cloth::new(Settings::new(false, 0.));
    cloth.start();
    let world = Mat4::from_translation(Vec3::Y * 1.6);
    cloth.advance(20., world, Some(sphere));
    assert!(cloth.points[0].current.y > -0.04);
    for _ in 0..480 {
        cloth.advance(DT, world, Some(sphere));
    }
    for p in &cloth.points {
        let pos = world.transform_point3(p.current);
        assert!(pos.distance(sphere.center) >= 0.5 && pos.y >= 0.);
    }
}

#[test]
fn mesh_has_matching_back_faces_and_metric_uvs() {
    let mut cloth = curtain();
    cloth.start();
    cloth.advance(DT, rail(), None);
    let mesh = cloth.mesh();
    let Some(VertexAttributeValues::Float32x3(n)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) else {
        panic!()
    };
    let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else {
        panic!()
    };
    let count = cloth.points.len();
    assert_eq!(n.len(), count * 2);
    assert_eq!(uv[10][0] - uv[0][0], 2.);
    assert_eq!(uv[0][1] - uv[count - 1][1], 2.);
    for k in 0..count {
        let normal = Vec3::from(n[k]);
        assert!(normal.is_normalized());
        assert_eq!(-normal, Vec3::from(n[count + k]));
        assert_eq!(uv[k], uv[count + k]);
    }
    let indices: Vec<_> = mesh.indices().unwrap().iter().collect();
    assert_eq!(indices.len(), 12 * 10 * 12);
    for pair in indices.as_chunks::<6>().0 {
        assert!(pair[..3].iter().all(|i| *i < count));
        assert_eq!(
            pair[3..],
            [pair[2] + count, pair[1] + count, pair[0] + count]
        );
    }
}

fn test_app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, HistoryPlugin, ClothPlugin))
        .init_resource::<Assets<Mesh>>()
        .init_resource::<crate::scene::ObjectIds>()
        .init_resource::<crate::selection::SelectionCounter>()
        .init_resource::<crate::gizmo::GizmoInteraction>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<bevy_egui::input::EguiWantsInput>();
    app
}

#[test]
fn edit_undo_redo_rebuilds_grid_and_restores_pins() {
    let mut app = test_app();
    let id = ObjectId(23);
    let original = curtain();
    let mut edited = original.settings;
    edited.cells = UVec2::new(8, 6);
    edited.pins = Pins::Corners;
    edited.support = Some(ObjectId(17));
    let entity = app
        .world_mut()
        .spawn((id, Transform::IDENTITY, Cloth::new(edited)))
        .id();
    app.world_mut()
        .resource_mut::<History>()
        .record(Transaction::new(
            "Edit cloth",
            vec![Change::Cloth {
                id,
                before: State::Live(original.snapshot()),
                after: State::Live(Snapshot::new(edited)),
            }],
        ));
    for (request, expected, pins) in [
        (HistoryRequest::Undo, original.settings, 11),
        (HistoryRequest::Redo, edited, 4),
    ] {
        app.world_mut().write_message(request);
        app.update();
        let current = app.world().get::<Cloth>(entity).unwrap();
        assert_eq!(current.settings, expected);
        assert_eq!(current.points.iter().filter(|p| p.pinned).count(), pins);
        let mesh = app.world().get::<Mesh3d>(entity).unwrap();
        assert_eq!(
            app.world()
                .resource::<Assets<Mesh>>()
                .get(mesh.id())
                .unwrap()
                .count_vertices(),
            current.points.len() * 2
        );
    }
}

#[test]
fn bake_undo_restores_pose_and_redo_does_not_share_live_mesh() {
    let mut app = test_app();
    let mut cloth = curtain();
    cloth.settings.pressure = 1.;
    cloth.start();
    cloth.advance(0.04, rail(), None);
    let pose = cloth.snapshot();
    let id = ObjectId(42);
    let mesh = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(cloth.mesh());
    let entity = app
        .world_mut()
        .spawn((id, Transform::IDENTITY, Mesh3d(mesh.clone())))
        .id();
    app.world_mut()
        .resource_mut::<History>()
        .record(Transaction::new(
            "Freeze cloth",
            vec![Change::Cloth {
                id,
                before: State::Live(pose.clone()),
                after: State::Baked(mesh.clone()),
            }],
        ));
    app.world_mut().write_message(HistoryRequest::Undo);
    app.update();
    let restored = app.world().get::<Cloth>(entity).unwrap();
    assert_eq!(restored.snapshot().positions, pose.positions);
    assert!(!restored.running);
    assert_ne!(app.world().get::<Mesh3d>(entity).unwrap().id(), mesh.id());
    app.world_mut().write_message(HistoryRequest::Redo);
    app.update();
    assert!(app.world().get::<Cloth>(entity).is_none());
    assert_eq!(app.world().get::<Mesh3d>(entity).unwrap().id(), mesh.id());
}
