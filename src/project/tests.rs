use super::*;
use crate::{
    building::Building,
    cameras::{CameraAspect, EditorGuides, SceneCamera},
    cloth,
    history::History,
    levels::{Level, Levels},
    library::{Instance, Library},
    lighting::{HdriEnvironment, LightKind, SceneLight},
    look::Look,
    mass::{
        Mass,
        panels::{PanelEdit, WallPanels},
    },
    materials::{MaterialId, MaterialLibrary, MaterialSlots, PbrMaterial, SlotAssignment},
    modules::AssemblyLibrary,
    paths::FencePath,
    placement::{Group, Placement, PlacementMode, PlacementSettings},
    scene::{Ground, ObjectId, ObjectIds},
    surfaces::Surface,
    uv::AutoUv,
    walls::{Wall, fixtures::WallFixture},
};
use std::{collections::HashMap, fs};

fn editor() -> World {
    let mut w = World::new();
    init_editor(&mut w);
    w
}

fn init_editor(w: &mut World) {
    w.init_resource::<Assets<Mesh>>();
    w.init_resource::<Assets<StandardMaterial>>();
    w.init_resource::<Assets<Image>>();
    w.init_resource::<ObjectIds>();
    w.init_resource::<History>();
    w.init_resource::<Levels>();
    w.init_resource::<Building>();
    w.init_resource::<Look>();
    w.init_resource::<HdriEnvironment>();
    w.init_resource::<EditorGuides>();
    w.init_resource::<MaterialLibrary>();
    w.init_resource::<Library>();
    w.init_resource::<PlacementSettings>();
    w.init_resource::<crate::rendering::DisplaySettings>();
    w.init_resource::<crate::snapping::Snapping>();
    w.init_resource::<assets::Sources>();
    w.init_resource::<document::Extensions>();
}

fn objects(w: &mut World) -> HashMap<u64, Entity> {
    w.query::<(&ObjectId, Entity)>()
        .iter(w)
        .map(|(id, e)| (id.0, e))
        .collect()
}

fn encode(w: &mut World, path: &Path) -> Vec<u8> {
    disk::encode(&Document::capture(w, path).unwrap())
}

#[test]
fn editable_scene_round_trip_preserves_links_ids_and_tool_data() {
    let mut w = editor();
    w.resource_mut::<ObjectIds>().reserve_through(98);
    let mut levels = w.resource_mut::<Levels>();
    levels.rows.push(Level {
        id: 20,
        name: "다락".into(),
        height: 2.9,
        elevation: 3.,
        visible: true,
    });
    levels.active = 20;
    w.resource_mut::<Building>().hide_walls = true;
    w.resource_mut::<Look>().azimuth = 13.5;
    w.resource_mut::<PlacementSettings>().rotation_deg = 18.;
    w.resource_mut::<crate::rendering::DisplaySettings>().seed = 4;
    w.resource_mut::<crate::snapping::Snapping>().surface = true;
    w.resource_mut::<EditorGuides>().center = true;
    w.resource_mut::<HdriEnvironment>().rotation_deg = 72.;
    w.resource_mut::<document::Extensions>()
        .0
        .push(document::Section {
            name: "future".into(),
            version: 4,
            bytes: vec![0, 5, 255],
        });
    let mut wall = Wall {
        level: 20,
        end: Vec2::X * 8.,
        ..default()
    };
    wall.detail.a.baseboard.enabled = true;
    wall.openings.0[0].enabled = true;
    let panels = WallPanels(vec![PanelEdit::Inset(1, 0.2)]);
    w.spawn((
        ObjectId(1),
        Name::new("벽"),
        Transform::IDENTITY,
        wall,
        panels.clone(),
    ));
    let fixture = WallFixture::window(ObjectId(1), 20, 2.);
    w.spawn((ObjectId(2), Transform::IDENTITY, fixture.clone()));
    let mut roof = Surface {
        level: 20,
        source: vec![ObjectId(1)],
        polygon: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
        ceiling: false,
        roof: true,
        profile: default(),
        thickness: 0.3,
        elevation: 5.4,
        parts: default(),
        form: default(),
        holes: vec![],
    };
    roof.parts.0[0].enabled = true;
    roof.form = crate::surfaces::form::Form::new(crate::surfaces::form::Covering::Clay);
    roof.form.gabled = true;
    roof.form
        .set_end(Vec2::new(4., -1.), crate::surfaces::form::End::Clipped);
    w.spawn((ObjectId(3), Transform::IDENTITY, roof.clone()));
    let mut house = Mass::block(0, Vec3::ONE);
    house.design = Some(default());
    w.spawn((ObjectId(4), Transform::IDENTITY, house.clone()));
    let stairs = crate::stairs::Stair::default().build(0);
    w.spawn((ObjectId(5), Transform::IDENTITY, stairs.clone()));
    let fence = FencePath {
        points: vec![Vec2::ZERO, Vec2::X],
        spacing: 0.35,
        ..default()
    };
    w.spawn((ObjectId(6), Transform::IDENTITY, fence.clone()));
    let group = w
        .spawn((ObjectId(7), Transform::from_xyz(1., 2., 3.), Group))
        .id();
    let placement = Placement {
        mode: PlacementMode::Wall,
        surface_offset: 0.1,
        rotation_deg: 32.,
        keep_world_up: false,
        anchor: Vec3::Y,
        normal: Vec3::Z,
        bounds_min: -Vec3::ONE,
        bounds_max: Vec3::ONE,
    };
    w.spawn((
        ObjectId(8),
        ChildOf(group),
        Transform::from_rotation(Quat::from_rotation_y(0.3)),
        Instance { level: 20 },
        placement,
        AutoUv(true),
    ));
    let light = SceneLight {
        kind: LightKind::Spot,
        intensity_lumens: 732.,
        ..default()
    };
    w.spawn((ObjectId(9), Transform::IDENTITY, light));
    let camera = SceneCamera {
        aspect: CameraAspect::Custom(2.12),
        aperture_f_stops: 2.3,
        ..default()
    };
    w.spawn((ObjectId(10), Transform::IDENTITY, camera));
    w.spawn((
        ObjectId(11),
        Transform::IDENTITY,
        cloth::Snapshot::project_fixture(),
    ));
    let dir = std::env::temp_dir();
    let saved = encode(&mut w, &dir);
    let mut restored = editor();
    let helper = restored.spawn(Transform::IDENTITY).id();
    let stale = restored.spawn((ObjectId(1), Transform::IDENTITY)).id();
    let warnings = disk::decode(&saved)
        .unwrap()
        .restore(&mut restored, &dir)
        .unwrap();
    assert!(warnings.is_empty());
    assert!(restored.get_entity(stale).is_err());
    assert!(restored.get_entity(helper).is_ok());
    let map = objects(&mut restored);
    assert_eq!(map.len(), 11);
    macro_rules! check {
        ($id:literal,$ty:ty,$value:expr) => {
            assert_eq!(restored.get::<$ty>(map[&$id]), Some(&$value))
        };
    }
    check!(1, Wall, wall);
    check!(1, WallPanels, panels);
    check!(2, WallFixture, fixture);
    check!(3, Surface, roof);
    check!(4, Mass, house);
    check!(5, Mass, stairs);
    check!(6, FencePath, fence);
    check!(7, Group, Group);
    check!(8, Placement, placement);
    assert_eq!(restored.get::<ChildOf>(map[&8]).unwrap().parent(), map[&7]);
    assert_eq!(restored.get::<Instance>(map[&8]).unwrap().level, 20);
    assert!(restored.get::<AutoUv>(map[&8]).unwrap().0);
    check!(9, SceneLight, light);
    check!(10, SceneCamera, camera);
    assert!(
        restored
            .get::<cloth::Cloth>(map[&11])
            .unwrap()
            .snapshot()
            .valid_grid()
    );
    assert!(restored.resource::<Building>().hide_walls);
    assert_eq!(restored.resource::<Look>(), w.resource::<Look>());
    assert_eq!(restored.resource::<Levels>(), w.resource::<Levels>());
    assert_eq!(
        restored.resource::<EditorGuides>(),
        w.resource::<EditorGuides>()
    );
    assert_eq!(restored.resource::<HdriEnvironment>().rotation_deg, 72.);
    assert!(restored.resource::<HdriEnvironment>().reload_requested);
    assert_eq!(restored.resource::<PlacementSettings>().rotation_deg, 18.);
    assert_eq!(
        restored
            .resource::<crate::rendering::DisplaySettings>()
            .seed,
        4
    );
    assert!(restored.resource::<crate::snapping::Snapping>().surface);
    // Includes the deformed cloth points and opaque sections from future plugins.
    assert!(saved == encode(&mut restored, &dir));
    assert_eq!(restored.resource_mut::<ObjectIds>().next(), ObjectId(99));
}

struct Scratch(PathBuf);
impl Scratch {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "tecta-test-{}-{}-{:?}",
            std::process::id(),
            name,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn move_project_keep_embedded_mesh_texture_and_remap_conflicting_material() {
    let old = Scratch::new("source");
    let new = Scratch::new("moved");
    let mut w = editor();
    let mesh = w.resource_mut::<Assets<Mesh>>().add(Cuboid::default());
    let img = w.resource_mut::<Assets<Image>>().add(Image::default());
    let material = w
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            base_color_texture: Some(img),
            metallic: 0.4,
            double_sided: true,
            ..default()
        });
    w.resource_mut::<Library>().insert_ready_for_test(
        old.0.join("chair.obj"),
        mesh.clone(),
        material.clone(),
        1.,
    );
    w.resource_mut::<ObjectIds>().reserve_through(6);
    let id = MaterialId(7);
    let mut preset = PbrMaterial::new(id, "Wood");
    preset.base_color_map = Some(old.0.join("tex").join("oak.png"));
    w.resource_mut::<MaterialLibrary>()
        .import_project_material(preset);
    w.resource_mut::<HdriEnvironment>().path = old.0.join("sky.hdr").display().to_string();
    let slots = MaterialSlots {
        primary: Some(SlotAssignment::new(id, Vec2::splat(1.2))),
        ..default()
    };
    w.spawn((
        ObjectId(1),
        Transform::IDENTITY,
        Mesh3d(mesh.clone()),
        MeshMaterial3d(material.clone()),
        slots,
    ));
    w.spawn((
        ObjectId(2),
        Transform::IDENTITY,
        Mesh3d(mesh),
        MeshMaterial3d(material),
        Ground,
    ));
    let mut fence = FencePath::default();
    fence.assets.post = Some(old.0.join("post.glb"));
    w.resource_mut::<Library>().register_project_asset(
        fence.assets.post.as_ref().unwrap(),
        0.01,
        true,
    );
    w.spawn((ObjectId(3), Transform::IDENTITY, fence));
    let bytes = encode(&mut w, &old.0);
    assert!(!String::from_utf8_lossy(&bytes).contains(&*old.0.to_string_lossy()));
    fs::create_dir(new.0.join("assets")).unwrap();
    fs::write(new.0.join("assets/oak.png"), []).unwrap();
    fs::write(new.0.join("sky.hdr"), []).unwrap();
    let mut r = editor();
    r.resource_mut::<MaterialLibrary>()
        .import_project_material(PbrMaterial::new(id, "Other"));
    let missing = disk::decode(&bytes)
        .unwrap()
        .restore(&mut r, &new.0)
        .unwrap();
    assert_eq!(missing.len(), 2);
    assert!(missing.iter().any(|m| m.contains("chair.obj")));
    assert!(missing.iter().any(|m| m.contains("post.glb")));
    assert_eq!(
        r.resource::<Library>()
            .project_units(&new.0.join("post.glb")),
        Some((0.01, true))
    );
    assert_eq!(
        PathBuf::from(&r.resource::<HdriEnvironment>().path),
        new.0.join("sky.hdr")
    );
    let map = objects(&mut r);
    let mesh = r.get::<Mesh3d>(map[&1]).unwrap();
    assert_eq!(mesh.0, r.get::<Mesh3d>(map[&2]).unwrap().0);
    assert_eq!(
        r.resource::<Assets<Mesh>>()
            .get(&mesh.0)
            .unwrap()
            .count_vertices(),
        24
    );
    assert!(r.get::<Ground>(map[&2]).is_some());
    let mat = r.get::<MeshMaterial3d<StandardMaterial>>(map[&1]).unwrap();
    let mat = r
        .resource::<Assets<StandardMaterial>>()
        .get(&mat.0)
        .unwrap();
    assert_eq!(mat.metallic, 0.4);
    assert!(mat.double_sided);
    assert!(
        r.resource::<Assets<Image>>()
            .get(mat.base_color_texture.as_ref().unwrap())
            .is_some()
    );
    let lib = r.resource::<MaterialLibrary>();
    let remapped = r
        .get::<MaterialSlots>(map[&1])
        .unwrap()
        .primary
        .as_ref()
        .unwrap()
        .material;
    assert_ne!(id, remapped);
    assert_eq!(lib.get(id).unwrap().name, "Other");
    assert_eq!(
        lib.get(remapped).unwrap().base_color_map,
        Some(new.0.join("assets/oak.png"))
    );
}

#[test]
fn textures_a_project_asks_for_still_come_after_it_opened() {
    bevy::tasks::AsyncComputeTaskPool::get_or_init(Default::default);
    let texture = crate::textures::named("ashlar").unwrap();
    let dir = Scratch::new("textures");
    let mut w = editor();
    w.init_resource::<crate::materials::MaterialCache>();
    w.init_resource::<crate::library::bundled::KnownImages>();
    w.resource_mut::<ObjectIds>().reserve_through(1);
    let mesh = w.resource_mut::<Assets<Mesh>>().add(Cuboid::default());
    let material = w.resource_scope(|w, mut known: Mut<crate::library::bundled::KnownImages>| {
        w.resource_scope(|w, mut cache: Mut<crate::materials::MaterialCache>| {
            w.resource_scope(|w, mut images: Mut<Assets<Image>>| {
                let mut materials = w.resource_mut::<Assets<StandardMaterial>>();
                let plain = StandardMaterial::default();
                known.dress(plain, texture, &mut cache, &mut images, &mut materials)
            })
        })
    });
    w.spawn((
        ObjectId(1),
        Transform::IDENTITY,
        Mesh3d(mesh),
        MeshMaterial3d(material),
    ));
    let bytes = encode(&mut w, &dir.0);
    // A TECTA just started, which has drawn no texture yet.
    let mut r = editor();
    r.init_resource::<crate::materials::MaterialCache>();
    disk::decode(&bytes)
        .unwrap()
        .restore(&mut r, &dir.0)
        .unwrap();
    let cache = r.resource::<crate::materials::MaterialCache>();
    assert!(cache.is_coming(texture));
}

#[test]
fn clean_start_and_unchanged_project_do_not_create_autosaves() {
    let mut w = editor();
    w.init_resource::<Time<Real>>();
    w.init_resource::<Project>();
    process(&mut w);
    let hash = w.resource::<Project>().previous.unwrap();
    assert_eq!(w.resource::<Project>().next, INTERVAL);
    let dir = Scratch::new("unchanged");
    let path = dir.0.join("clean.tecta");
    let mut p = Project {
        previous: Some(hash),
        ..default()
    };
    p.execute(&mut w, Action::Auto, &path).unwrap();
    assert!(!disk::sidecar(&path, "autosave").exists());
    p.execute(&mut w, Action::Save, &path).unwrap();
    w.resource_mut::<Look>().azimuth = f32::NAN;
    assert!(p.execute(&mut w, Action::Save, &path).is_err());
    assert_eq!(disk::read(&path).unwrap().1, hash);
    assert!(!disk::sidecar(&path, "bak").exists());
}

#[test]
fn a_file_given_at_start_is_opened() {
    let args = |list: &[&str]| launch_path(list.iter().map(|a| (*a).into()));
    assert_eq!(args(&[]), None);
    assert_eq!(args(&["--flag", "notes.txt"]), None);

    let dir = Scratch::new("launch");
    let path = dir.0.join("my house.TECTA");
    assert_eq!(args(&[path.to_str().unwrap()]), Some(path.clone()));
    let mut w = editor();
    w.init_resource::<Time<Real>>();
    w.resource_mut::<Look>().azimuth = 42.;
    let mut saver = Project::default();
    saver.execute(&mut w, Action::Save, &path).unwrap();
    w.resource_mut::<Look>().azimuth = 7.;

    w.insert_resource(Project {
        launch: Some(path.clone()),
        ..default()
    });
    process(&mut w); // the starter scene's baseline
    assert_eq!(w.resource::<Look>().azimuth, 7.);
    process(&mut w);
    assert_eq!(w.resource::<Look>().azimuth, 42.);
    assert_eq!(w.resource::<Project>().file(), Some(path.as_path()));

    // A file that is gone is reported in the panel, and the scene is kept.
    w.insert_resource(Project {
        launch: Some(dir.0.join("gone.tecta")),
        ..default()
    });
    process(&mut w);
    process(&mut w);
    let project = w.resource::<Project>();
    assert!(project.open && !project.status.is_empty() && project.file().is_none());
    assert_eq!(w.resource::<Look>().azimuth, 42.);
}

#[test]
fn new_project_resets_scene_and_document_and_leaves_files_alone() {
    let mut w = editor();
    w.init_resource::<Time<Real>>();
    w.init_resource::<AssemblyLibrary>();
    let dir = Scratch::new("new");
    let path = dir.0.join("kept.tecta");
    let mut p = Project::default();
    w.resource_mut::<Look>().azimuth = 1.;
    p.execute(&mut w, Action::Save, &path).unwrap();
    w.resource_mut::<Look>().azimuth = 2.;
    p.execute(&mut w, Action::Save, &path).unwrap();
    w.resource_mut::<Look>().azimuth = 3.;
    p.execute(&mut w, Action::Auto, &path).unwrap();
    let files = [
        path.clone(),
        disk::sidecar(&path, "bak"),
        disk::sidecar(&path, "autosave"),
    ];
    let before: Vec<_> = files.iter().map(|f| fs::read(f).unwrap()).collect();

    let stale = w.spawn((ObjectId(9), Transform::IDENTITY)).id();
    w.resource_mut::<ObjectIds>().reserve_through(9);
    w.resource_mut::<Levels>().rows[0].height = 4.5;
    w.resource_mut::<Building>().hide_walls = true;
    w.resource_mut::<HdriEnvironment>().rotation_deg = 72.;
    w.resource_mut::<History>()
        .record(crate::history::Transaction::new(
            "edit",
            vec![crate::history::Change::Materials {
                id: ObjectId(9),
                before: Some(MaterialSlots::default()),
                after: MaterialSlots::default(),
            }],
        ));

    let target = dir.0.join("Untitled.tecta");
    p.request = Some((Action::New, target.clone()));
    p.next = INTERVAL;
    w.insert_resource(p);
    process(&mut w);

    // The scene has unsaved edits: it asks first.
    assert!(w.get_entity(stale).is_ok());
    let mut p = w.resource_mut::<Project>();
    let asked = p.confirm.take();
    assert!(matches!(asked, Some((Action::New, _))));
    p.request = asked;
    p.agreed = true;
    process(&mut w);

    assert!(w.get_entity(stale).is_err());
    let mut ids: Vec<_> = objects(&mut w).into_keys().collect();
    ids.sort_unstable();
    assert_eq!(ids, [1, 2]);
    assert_eq!(*w.resource::<Look>(), Look::default());
    assert_eq!(*w.resource::<Levels>(), Levels::default());
    assert!(!w.resource::<Building>().hide_walls);
    assert_eq!(w.resource::<HdriEnvironment>().rotation_deg, 0.);
    assert!(w.resource::<History>().undo_label().is_none());
    let p = w.resource::<Project>();
    assert!(p.active.is_none());
    assert_eq!(p.path, target.display().to_string());
    assert!(!p.owns_recovery);
    // The next frame only records the clean baseline.
    assert_eq!(p.next, 0.);
    process(&mut w);
    assert!(w.resource::<Project>().previous.is_some());
    assert!(!disk::sidecar(&target, "autosave").exists());
    assert!(!target.exists());
    for (file, bytes) in files.iter().zip(before) {
        assert_eq!(fs::read(file).unwrap(), bytes, "{}", file.display());
    }
}

#[test]
fn atomic_replace_backup_and_explicit_autosave_recovery() {
    let dir = Scratch::new("atomic");
    let path = dir.0.join("my project.tecta");
    let backup = disk::sidecar(&path, "bak");
    let autosave = disk::sidecar(&path, "autosave");
    let mut p = Project::default();
    let mut w = editor();
    w.resource_mut::<Look>().azimuth = 1.;
    p.execute(&mut w, Action::Save, &path).unwrap();
    p.execute(&mut w, Action::Auto, &path).unwrap();
    assert!(!autosave.exists());
    w.resource_mut::<Look>().azimuth = 2.;
    fs::create_dir(&backup).unwrap();
    assert!(p.execute(&mut w, Action::Save, &path).is_err());
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    fs::remove_dir(&backup).unwrap();
    p.execute(&mut w, Action::Save, &path).unwrap();
    w.resource_mut::<Look>().azimuth = 3.;
    p.execute(&mut w, Action::Auto, &path).unwrap();
    p.execute(&mut w, Action::Open, &path).unwrap();
    assert_eq!(w.resource::<Look>().azimuth, 2.);
    p.execute(&mut w, Action::Recover("bak"), &path).unwrap();
    assert_eq!(w.resource::<Look>().azimuth, 1.);
    fs::remove_file(&path).unwrap();
    assert!(disk::pending(&path));
    assert!(p.execute(&mut w, Action::Auto, &path).is_err());
    p.execute(&mut w, Action::Recover("autosave"), &path)
        .unwrap();
    assert_eq!(w.resource::<Look>().azimuth, 3.);
    p.execute(&mut w, Action::Save, &path).unwrap();
    assert!(disk::read(&path).is_ok());
}

#[test]
fn corrupt_incompatible_and_invalid_scenes_leave_current_scene_intact() {
    let dir = Scratch::new("errors");
    let path = dir.0.join("broken.tecta");
    let mut w = editor();
    let id = w.resource_mut::<ObjectIds>().next();
    let original = w.spawn((id, Transform::IDENTITY)).id();
    let mut p = Project::default();
    let mut data = encode(&mut w, &dir.0);
    for n in [0, 8, 12, 15, data.len() - 1] {
        assert!(disk::decode(&data[..n]).is_err());
    }
    data[21] ^= 1;
    fs::write(&path, &data).unwrap();
    assert!(p.execute(&mut w, Action::Open, &path).is_err());
    data[8] = 5;
    fs::write(&path, &data).unwrap();
    assert!(
        p.execute(&mut w, Action::Open, &path)
            .unwrap_err()
            .contains("version")
    );
    assert!(p.execute(&mut w, Action::Save, &path).is_err());
    assert_eq!(fs::read(&path).unwrap(), data);
    assert_eq!(w.get::<ObjectId>(original), Some(&id));
    w.spawn((id, Transform::IDENTITY));
    assert!(Document::capture(&mut w, &dir.0).is_err());
}

#[test]
fn smart_arrays_round_trip_with_their_sources() {
    use crate::history::ObjectSnapshot;
    use crate::modules::{MirrorAxis, RepetitionKind, SmartArray};
    use codec::Data;
    let array = ObjectSnapshot {
        id: ObjectId(40),
        smart_array: Some(Box::new(SmartArray {
            kind: RepetitionKind::Mirrored,
            count: 3,
            spacing: Vec3::new(2.5, 0., -1.),
            vertical_spacing: 3.2,
            mirror_axis: MirrorAxis::Z,
            mirror_offset: -4.,
            source: vec![ObjectSnapshot {
                id: ObjectId(41),
                transform: Transform::from_xyz(1., 0., 2.),
                ..default()
            }],
        })),
        ..default()
    };
    let mut bytes = Vec::new();
    array.put(&mut bytes);
    let mut input = bytes.as_slice();
    let back = ObjectSnapshot::get(&mut input).unwrap();
    assert!(input.is_empty());
    let a = back.smart_array.unwrap();
    assert_eq!(a.kind, RepetitionKind::Mirrored);
    assert_eq!(
        (a.count, a.vertical_spacing, a.mirror_offset),
        (3, 3.2, -4.)
    );
    assert_eq!(a.mirror_axis, MirrorAxis::Z);
    assert_eq!(a.spacing, Vec3::new(2.5, 0., -1.));
    assert_eq!(a.source.len(), 1);
    assert_eq!(a.source[0].id, ObjectId(41));
    assert_eq!(a.source[0].transform.translation, Vec3::new(1., 0., 2.));
}

/// An app running the same generators the tools use: walls with junctions and
/// openings, fixtures, roofs and smart arrays regenerate their own meshes.
fn scene_app() -> App {
    use crate::walls::{WallAssets, WallLines, WallRebuilds, fixtures::FixtureAssets};
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::transform::TransformPlugin));
    init_editor(app.world_mut());
    let material = app
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::default());
    app.init_resource::<WallLines>()
        .init_resource::<WallRebuilds>()
        .init_resource::<FixtureAssets>()
        .init_resource::<crate::surfaces::Rooms>()
        .init_resource::<crate::surfaces::Preview>()
        .init_resource::<crate::modules::SmartArrayRebuilds>()
        .init_resource::<crate::paths::FencePathRebuilds>()
        .insert_resource(crate::paths::FenceAssets {
            material: default(),
        })
        .init_resource::<crate::export::Export>()
        .insert_resource(WallAssets {
            pane: default(),
            material: material.clone(),
            detail: material,
        })
        .add_systems(
            PostUpdate,
            (
                crate::modules::sync_smart_arrays,
                crate::walls::rebuild_walls,
                crate::walls::fixtures::sync_fixtures,
                crate::surfaces::rebuild,
                crate::mass::rebuild,
                crate::cloth::simulate,
                crate::paths::rebuild_paths,
            )
                .chain()
                .before(TransformSystems::Propagate),
        );
    app.update();
    app
}

fn build_representative_scene(app: &mut App) {
    use crate::history::ObjectSnapshot;
    use crate::modules::{MirrorAxis, RepetitionKind, SmartArray};
    let w = app.world_mut();
    w.resource_mut::<ObjectIds>().reserve_through(100);
    let plaster = w.resource_mut::<MaterialLibrary>().create("Plaster");
    let colour = w
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            base_color: Color::srgb(0.8, 0.7, 0.6),
            ..default()
        });
    let corners = [
        Vec2::new(0., 0.),
        Vec2::new(8., 0.),
        Vec2::new(8., 5.),
        Vec2::new(0., 5.),
    ];
    for i in 0..4 {
        let mut wall = Wall {
            start: corners[i],
            end: corners[(i + 1) % 4],
            ..default()
        };
        wall.openings.0[0].enabled = i == 1;
        wall.detail.a.baseboard.enabled = i == 0;
        w.spawn((
            ObjectId(1 + i as u64),
            Name::new(format!("Wall {i}")),
            Transform::IDENTITY,
            wall,
            MeshMaterial3d(colour.clone()),
            MaterialSlots {
                primary: Some(SlotAssignment::new(plaster, Vec2::splat(1.))),
                ..default()
            },
        ));
    }
    w.spawn((
        ObjectId(5),
        Transform::IDENTITY,
        WallFixture::window(ObjectId(1), 0, 3.),
    ));
    w.spawn((
        ObjectId(6),
        Transform::IDENTITY,
        WallFixture::door(ObjectId(3), 0, 4.),
    ));
    let mut roof = Surface {
        level: 0,
        source: (1..=4).map(ObjectId).collect(),
        polygon: vec![],
        ceiling: false,
        roof: true,
        profile: default(),
        thickness: 0.3,
        elevation: 3.,
        parts: default(),
        form: default(),
        holes: vec![],
    };
    roof.parts.0[0].enabled = true;
    w.spawn((ObjectId(7), Transform::IDENTITY, roof));
    let floor = Surface {
        level: 0,
        source: (1..=4).map(ObjectId).collect(),
        polygon: vec![],
        ceiling: false,
        roof: false,
        profile: default(),
        thickness: 0.2,
        elevation: 0.,
        parts: default(),
        form: default(),
        holes: vec![],
    };
    w.spawn((ObjectId(8), Transform::IDENTITY, floor));
    let stair = crate::stairs::Stair::default().build(0);
    w.spawn((
        ObjectId(9),
        Name::new("Stair"),
        Transform::from_xyz(1., 0., 1.),
        stair,
    ));
    let cloth = cloth::Snapshot::project_fixture();
    w.spawn((
        ObjectId(10),
        Name::new("Curtain"),
        Transform::from_xyz(2., 1., 2.),
        cloth,
    ));
    let fence = FencePath {
        points: vec![Vec2::new(-2., -2.), Vec2::new(10., -2.)],
        spacing: 0.35,
        ..default()
    };
    w.spawn((ObjectId(11), Transform::IDENTITY, fence));
    w.spawn((
        ObjectId(12),
        Transform::from_xyz(4., 3., 2.),
        SceneLight {
            kind: LightKind::Point,
            ..default()
        },
        PointLight::default(),
    ));
    w.spawn((
        ObjectId(13),
        Transform::from_xyz(4., 2., 9.),
        SceneCamera::default(),
        Camera3d::default(),
        Projection::Perspective(default()),
    ));
    // A smart array repeating a wall; its copies come from the array system.
    w.spawn((
        ObjectId(14),
        Transform::from_xyz(20., 0., 0.),
        SmartArray {
            kind: RepetitionKind::Linear,
            count: 3,
            spacing: Vec3::new(0., 0., 4.),
            vertical_spacing: 3.,
            mirror_axis: MirrorAxis::X,
            mirror_offset: 0.,
            source: vec![ObjectSnapshot {
                id: ObjectId(15),
                wall: Some(Wall {
                    start: Vec2::ZERO,
                    end: Vec2::new(4., 0.),
                    ..default()
                }),
                ..default()
            }],
        },
    ));
}

fn export_to(app: &mut App, dir: &Path, format: crate::export::ExportFormat) -> String {
    use bevy::ecs::system::RunSystemOnce;
    let mut export = app.world_mut().resource_mut::<crate::export::Export>();
    export.format = format;
    export.path = dir
        .join(format!("scene.{}", format.extension()))
        .display()
        .to_string();
    export.requested = true;
    app.world_mut()
        .run_system_once(crate::export::run_export)
        .unwrap();
    app.world_mut()
        .resource::<crate::export::Export>()
        .status
        .clone()
        .unwrap_or_default()
}

/// The written file must exist and hold no non-finite numbers.
fn check_export_file(dir: &Path, format: crate::export::ExportFormat) {
    use crate::export::ExportFormat::*;
    let path = dir.join(format!("scene.{}", format.extension()));
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    assert!(bytes.len() > 64, "{format:?} file is empty");
    let text = String::from_utf8_lossy(&bytes);
    match format {
        Glb => {
            assert_eq!(&bytes[..4], b"glTF");
            let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
            let json = std::str::from_utf8(&bytes[20..20 + json_len]).unwrap();
            assert!(!json.contains("NaN") && !json.contains("inf"), "{json}");
            assert!(!json.contains(r#""rotation":[0.0,0.0,0.0,0.0]"#), "{json}");
        }
        Gltf => {
            assert!(!text.contains("NaN") && !text.contains("inf"));
            assert!(!text.contains(r#""rotation":[0.0,0.0,0.0,0.0]"#));
        }
        Obj | Usd => {
            let lower = text.to_lowercase();
            let bad = lower
                .lines()
                .filter(|l| {
                    l.split(|c: char| !c.is_alphanumeric())
                        .any(|t| matches!(t, "nan" | "inf" | "infinity"))
                })
                .take(3)
                .collect::<Vec<_>>();
            assert!(bad.is_empty(), "{format:?}: {bad:?}");
        }
        Fbx => assert!(text.starts_with("Kaydara FBX Binary")),
    }
}

#[test]
fn representative_scene_saves_reopens_and_exports_in_every_format() {
    use crate::export::ExportFormat;
    let scratch = Scratch::new("release");
    let mut app = scene_app();
    build_representative_scene(&mut app);
    app.update();
    let saved = encode(app.world_mut(), &scratch.0);
    let before = objects(app.world_mut());
    // Generated copies (array members) are never stored.
    assert!(before.len() > 15, "array copies exist in the live scene");

    let mut reopened = scene_app();
    let warnings = disk::decode(&saved)
        .unwrap()
        .restore(reopened.world_mut(), &scratch.0)
        .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    reopened.update();
    reopened.update();
    // The reopened scene saves again (array copies get fresh IDs, so the
    // bytes differ only in the ID counter).
    let again = encode(reopened.world_mut(), &scratch.0);
    assert_eq!(again.len(), saved.len());
    assert_eq!(objects(reopened.world_mut()).len(), before.len());

    for format in ExportFormat::ALL {
        let mut statuses = Vec::new();
        for (name, scene) in [("live", &mut app), ("reopened", &mut reopened)] {
            let dir = scratch.0.join(format!("{format:?}-{name}"));
            let status = export_to(scene, &dir, format);
            assert!(
                status.starts_with("Exported"),
                "{format:?} {name}: {status}"
            );
            check_export_file(&dir, format);
            // "Exported N objects, M triangles, ..." must match across reopening.
            statuses.push(
                status
                    .split(" MB")
                    .next()
                    .unwrap()
                    .rsplit_once(',')
                    .unwrap()
                    .0
                    .to_owned(),
            );
        }
        assert_eq!(statuses[0], statuses[1], "{format:?}");
    }
}

#[test]
fn export_handles_empty_unselected_and_zero_scale_scenes() {
    use crate::export::ExportFormat;
    let scratch = Scratch::new("edge");
    let mut app = scene_app();
    for format in ExportFormat::ALL {
        let status = export_to(&mut app, &scratch.0.join("empty"), format);
        assert_eq!(status, "Nothing to export", "{format:?}");
    }
    build_representative_scene(&mut app);
    let mesh = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::default());
    app.world_mut().spawn((
        ObjectId(30),
        Name::new("Flat"),
        Transform::from_scale(Vec3::ZERO),
        Mesh3d(mesh.clone()),
    ));
    app.world_mut().spawn((
        ObjectId(31),
        Name::new("Squashed"),
        Transform::from_scale(Vec3::new(1., 0., 1.)),
        Mesh3d(mesh),
    ));
    let mut broken = Mesh::from(Cuboid::default());
    broken.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        vec![[f32::NAN, 0., 0.], [1., 0., 0.], [0., 1., 0.]],
    );
    broken.insert_indices(bevy::mesh::Indices::U32(vec![0, 1, 2]));
    let broken = app.world_mut().resource_mut::<Assets<Mesh>>().add(broken);
    app.world_mut().spawn((
        ObjectId(32),
        Name::new("Broken"),
        Transform::IDENTITY,
        Mesh3d(broken),
    ));
    app.update();
    app.world_mut()
        .resource_mut::<crate::export::Export>()
        .selected_only = true;
    for format in ExportFormat::ALL {
        let status = export_to(&mut app, &scratch.0.join("none"), format);
        assert!(
            status.starts_with("Nothing to export"),
            "{format:?}: {status}"
        );
    }
    app.world_mut()
        .resource_mut::<crate::export::Export>()
        .selected_only = false;
    for format in ExportFormat::ALL {
        let dir = scratch.0.join(format!("{format:?}-flat"));
        let status = export_to(&mut app, &dir, format);
        assert!(status.starts_with("Exported"), "{format:?}: {status}");
        assert!(status.contains("1 unsupported meshes skipped"), "{status}");
        check_export_file(&dir, format);
    }
}

/// Saved assemblies and smart array sources keep their meshes, materials
/// and material slots through save and open (their snapshots store no
/// handles themselves).
#[test]
fn assemblies_and_array_sources_keep_meshes_and_materials() {
    use crate::history::ObjectSnapshot;
    use crate::modules::{AssemblyLibrary, SmartArray};
    let dir = Scratch::new("assemblies");
    let mut w = editor();
    w.init_resource::<AssemblyLibrary>();
    let mesh = w.resource_mut::<Assets<Mesh>>().add(Cuboid::default());
    let material = w
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            metallic: 0.25,
            ..default()
        });
    let id = MaterialId(7);
    w.resource_mut::<MaterialLibrary>()
        .import_project_material(PbrMaterial::new(id, "Oak"));
    let member = ObjectSnapshot {
        id: ObjectId(5),
        mesh: Some(mesh.clone()),
        material: Some(material.clone()),
        materials: Some(MaterialSlots {
            primary: Some(SlotAssignment::new(id, Vec2::ONE)),
            faces: crate::paint::FacePaint {
                base: 42,
                of: vec![(3, SlotAssignment::new(id, Vec2::splat(0.5)))],
            },
            ..default()
        }),
        ..default()
    };
    let worlds = HashMap::from([(ObjectId(5), Transform::from_xyz(1., 0., 0.))]);
    w.resource_mut::<AssemblyLibrary>()
        .save_from_snapshots("Chair", std::slice::from_ref(&member), &worlds)
        .unwrap();
    w.resource_mut::<ObjectIds>().reserve_through(9);
    w.spawn((
        ObjectId(8),
        Transform::IDENTITY,
        SmartArray {
            kind: default(),
            count: 3,
            spacing: Vec3::X,
            vertical_spacing: 3.,
            mirror_axis: default(),
            mirror_offset: 0.,
            source: vec![member],
        },
    ));
    let bytes = encode(&mut w, &dir.0);

    let mut r = editor();
    r.init_resource::<AssemblyLibrary>();
    let missing = disk::decode(&bytes)
        .unwrap()
        .restore(&mut r, &dir.0)
        .unwrap();
    assert!(missing.is_empty(), "{missing:?}");
    let check = |r: &World, s: &ObjectSnapshot| {
        let mesh = s.mesh.as_ref().expect("mesh kept");
        assert_eq!(
            r.resource::<Assets<Mesh>>()
                .get(mesh)
                .unwrap()
                .count_vertices(),
            24
        );
        let material = s.material.as_ref().expect("material kept");
        assert_eq!(
            r.resource::<Assets<StandardMaterial>>()
                .get(material)
                .unwrap()
                .metallic,
            0.25
        );
        let slots = s.materials.as_ref().unwrap();
        let slot = slots.primary.as_ref().unwrap();
        assert_eq!((slots.faces.base, slots.faces.of.len()), (42, 1));
        let painted = slots.faces.get(3).expect("paint kept");
        assert_eq!(painted.material, slot.material);
        assert_eq!(painted.real_world_scale, Vec2::splat(0.5));
        assert_eq!(
            r.resource::<MaterialLibrary>()
                .get(slot.material)
                .map(|m| m.name.as_str()),
            Some("Oak")
        );
    };
    let lib = r.resource::<AssemblyLibrary>();
    assert_eq!(lib.list().len(), 1);
    assert_eq!(lib.list()[0].name, "Chair");
    check(&r, &lib.list()[0].members[0]);
    let array = r
        .query::<&SmartArray>()
        .single(&r)
        .expect("one smart array");
    check(&r, &array.source[0]);
    // Saving again writes each section once.
    let again = Document::capture(&mut r, &dir.0).unwrap();
    let names: Vec<_> = again.section_names().collect();
    assert_eq!(
        names.iter().filter(|n| **n == "tecta.assemblies").count(),
        1
    );
    assert_eq!(
        names.iter().filter(|n| **n == "tecta.array-assets").count(),
        1
    );
}

/// Settings of ornaments come back on objects, array sources and assembly
/// members; the mesh stays a plain mass, as older builds read it.
#[test]
fn ornaments_keep_their_settings() {
    use crate::history::ObjectSnapshot;
    use crate::modules::{AssemblyLibrary, SmartArray};
    use crate::ornament::{FlyingButtress, Ornament, RibVault, Tracery};
    let dir = Scratch::new("ornament");
    let mut w = editor();
    w.init_resource::<AssemblyLibrary>();
    let vault: Ornament = RibVault {
        six: true,
        width: 12.0,
        ..default()
    }
    .into();
    let window: Ornament = Tracery::rose(9.6, 12).into();
    let flyer: Ornament = FlyingButtress::default().into();
    let member = |id: u64, part: Ornament| ObjectSnapshot {
        id: ObjectId(id),
        mass: Some(part.build(0)),
        ..default()
    };
    w.spawn((ObjectId(3), Transform::IDENTITY, vault.build(0)));
    let worlds = HashMap::from([(ObjectId(5), Transform::IDENTITY)]);
    w.resource_mut::<AssemblyLibrary>()
        .save_from_snapshots("Buttress", &[member(5, flyer)], &worlds)
        .unwrap();
    w.resource_mut::<ObjectIds>().reserve_through(9);
    w.spawn((
        ObjectId(8),
        Transform::IDENTITY,
        SmartArray {
            kind: default(),
            count: 3,
            spacing: Vec3::X,
            vertical_spacing: 3.,
            mirror_axis: default(),
            mirror_offset: 0.,
            source: vec![member(6, vault), member(7, window)],
        },
    ));
    let bytes = encode(&mut w, &dir.0);

    let mut r = editor();
    r.init_resource::<AssemblyLibrary>();
    let missing = disk::decode(&bytes)
        .unwrap()
        .restore(&mut r, &dir.0)
        .unwrap();
    assert!(missing.is_empty(), "{missing:?}");
    let single = r.query::<&Mass>().single(&r).unwrap().clone();
    assert_eq!(single, vault.build(0));
    let array = r.query::<&SmartArray>().single(&r).unwrap();
    let parts: Vec<_> = array
        .source
        .iter()
        .map(|s| s.mass.as_ref().unwrap().ornament)
        .collect();
    assert_eq!(parts, [Some(vault), Some(window)]);
    let lib = r.resource::<AssemblyLibrary>();
    let kept = lib.list()[0].members[0].mass.as_ref().unwrap().ornament;
    assert_eq!(kept, Some(flyer));
    let again = Document::capture(&mut r, &dir.0).unwrap();
    let sections = again.section_names().filter(|n| *n == "tecta.ornaments");
    assert_eq!(sections.count(), 1);

    // An older build edited the faces and kept the section: the mesh wins.
    let mut edited = disk::decode(&bytes).unwrap();
    edited.masses().for_each(|m| m.vertices[0].y += 0.25);
    let mut r = editor();
    r.init_resource::<AssemblyLibrary>();
    edited.restore(&mut r, &dir.0).unwrap();
    let mass = r.query::<&Mass>().single(&r).unwrap().clone();
    assert_eq!(mass.ornament, None);
    assert_eq!(mass.vertices.len(), single.vertices.len());

    // Without any part there is no section.
    let mut plain = editor();
    plain.spawn((ObjectId(1), Transform::IDENTITY, Mass::block(0, Vec3::ONE)));
    plain.resource_mut::<ObjectIds>().reserve_through(1);
    let doc = Document::capture(&mut plain, &dir.0).unwrap();
    assert_eq!(doc.section_names().count(), 0);
}

/// An ornament an older build cut into other faces is made anew, but not
/// one whose single faces are painted: the paint goes by their numbers.
#[test]
fn older_ornaments_are_made_anew() {
    use crate::materials::{MaterialId, MaterialSlots, SlotAssignment};
    use crate::ornament::OrnamentKind;
    let dir = Scratch::new("older-ornament");
    let part = OrnamentKind::Console.part();
    let mut old = part.build(0);
    old.faces.truncate(old.faces.len() / 2);
    let mut paint = MaterialSlots::default();
    paint.faces.base = crate::paint::topology(&old.faces);
    paint.faces.set(
        1,
        Some(SlotAssignment::new(MaterialId(1), bevy::math::Vec2::ONE)),
    );
    let mut w = editor();
    w.resource_mut::<ObjectIds>().reserve_through(2);
    w.spawn((ObjectId(1), Transform::IDENTITY, old.clone()));
    w.spawn((ObjectId(2), Transform::IDENTITY, old.clone(), paint));
    let bytes = encode(&mut w, &dir.0);
    let mut r = editor();
    disk::decode(&bytes)
        .unwrap()
        .restore(&mut r, &dir.0)
        .unwrap();
    let mut masses: Vec<_> = r
        .query::<(&ObjectId, &Mass)>()
        .iter(&r)
        .map(|(id, m)| (id.0, m.clone()))
        .collect();
    masses.sort_by_key(|m| m.0);
    assert_eq!(masses[0].1, part.build(0));
    assert_eq!(masses[1].1, old);
}

/// A mirrored part is built from its settings again and must stand exactly
/// where the reflection of its mesh would.
#[test]
fn a_mirrored_stored_ornament_is_its_reflection() {
    use crate::history::ObjectSnapshot;
    use crate::modules::{MirrorAxis, mirror_snapshot};
    use crate::ornament::OrnamentKind;
    for kind in OrnamentKind::ALL {
        for (axis, sign) in [
            (MirrorAxis::X, Vec3::new(-1.0, 1.0, 1.0)),
            (MirrorAxis::Z, Vec3::new(1.0, 1.0, -1.0)),
        ] {
            let transform =
                Transform::from_xyz(3.0, 1.0, -2.0).with_rotation(Quat::from_rotation_y(0.6));
            let mass = kind.part().build(1);
            let mut snap = ObjectSnapshot {
                transform,
                mass: Some(mass.clone()),
                ..default()
            };
            mirror_snapshot(&mut snap, axis, 0.0);
            let after = snap.mass.unwrap();
            assert_eq!(after.ornament, Some(kind.part()));
            let at: Vec<Vec3> = after
                .vertices
                .iter()
                .map(|v| snap.transform.transform_point(*v))
                .collect();
            for v in mass.vertices.iter().step_by(7) {
                let want = transform.transform_point(*v) * sign;
                assert!(
                    at.iter().any(|p| p.distance_squared(want) < 1e-4),
                    "{kind:?} {axis:?}: nothing at {want}"
                );
            }
        }
    }
}

#[test]
fn a_saved_stair_keeps_its_railing_and_is_built_afresh() {
    use super::codec::{Data, text};
    use crate::stairs::{Stair, StairKind};
    use crate::walls::railing::RailStyle;
    let load = |bytes: &[u8]| {
        let mut input = bytes;
        let mass = crate::mass::Mass::get(&mut input).unwrap();
        assert!(input.is_empty());
        mass
    };

    // Stair settings as every earlier build wrote them, field by field, with
    // the railing that was then the default, over an outdated mesh: here
    // the steps alone.
    let stair = Stair {
        kind: StairKind::Spiral,
        steps: 35,
        tread: 0.18,
        rail: RailStyle::Balusters,
        ..default()
    };
    let outdated = Stair {
        rail: RailStyle::None,
        ..stair
    }
    .build(0);
    let mut old = Vec::new();
    0u64.put(&mut old);
    outdated.vertices.put(&mut old);
    outdated.faces.put(&mut old);
    false.put(&mut old); // no townhouse
    true.put(&mut old); // a stair
    text("Spiral", &mut old);
    for value in [1.0f32, 3.0] {
        value.put(&mut old);
    }
    35u32.put(&mut old);
    0.18f32.put(&mut old);
    true.put(&mut old);
    text("Balusters", &mut old);
    for flag in [false, true, false] {
        flag.put(&mut old);
    }
    let mass = load(&old);
    assert_eq!(mass.stair, Some(stair));
    assert_eq!(mass, stair.build(0));

    // Without the stair field's value the mass is left as it was saved.
    let plain = crate::mass::Mass::block(0, Vec3::ONE);
    let mut bytes = Vec::new();
    plain.put(&mut bytes);
    assert_eq!(load(&bytes), plain);

    // The format has no optional fields: a record cut short is refused
    // rather than filled in with today's default.
    let mut cut = &old[..old.len() - 20];
    assert!(crate::mass::Mass::get(&mut cut).is_err());
}

/// Stairs whose mirror image differs from themselves.
fn lopsided_stairs() -> [(&'static str, crate::stairs::Stair); 3] {
    use crate::stairs::{Stair, StairKind};
    use crate::walls::railing::RailStyle;
    let flight = Stair {
        rail: RailStyle::Balusters,
        height: 1.4,
        steps: 8,
        ..default()
    };
    [
        ("flight, rail on the right", flight),
        (
            "open flight, rail on the left",
            Stair {
                left: true,
                right: false,
                solid: false,
                ..flight
            },
        ),
        (
            "spiral",
            Stair {
                kind: StairKind::Spiral,
                rail: RailStyle::Balusters,
                steps: 35,
                tread: 0.18,
                ..default()
            },
        ),
    ]
}

fn reloaded(mass: &Mass) -> Mass {
    use super::codec::Data;
    let mut bytes = Vec::new();
    mass.put(&mut bytes);
    let mut input = bytes.as_slice();
    let mass = Mass::get(&mut input).unwrap();
    assert!(input.is_empty());
    mass
}

/// Where the two shapes differ: a point of one with none of the other's near.
#[track_caller]
fn assert_same_shape(a: &[Vec3], b: &[Vec3], case: &str) {
    for (from, to) in [(a, b), (b, a)] {
        for p in from {
            assert!(
                to.iter().any(|q| p.distance(*q) < 2e-4),
                "{case}: nothing at {p}"
            );
        }
    }
}

#[test]
fn a_mirrored_stair_stays_mirrored_through_save_and_load() {
    use crate::history::ObjectSnapshot;
    use crate::modules::{MirrorAxis, mirror_point_3d, mirror_snapshot};
    let at = Transform::from_xyz(2., 0., 3.).with_rotation(Quat::from_rotation_y(0.4));
    let world = |t: &Transform, m: &Mass| -> Vec<Vec3> {
        m.vertices.iter().map(|&v| t.transform_point(v)).collect()
    };
    for (name, stair) in lopsided_stairs() {
        for axis in [MirrorAxis::X, MirrorAxis::Z] {
            let case = format!("{name} across {axis:?}");
            let mut snap = ObjectSnapshot {
                mass: Some(stair.build(0)),
                transform: at,
                ..default()
            };
            // What mirroring has always meant for a mass: its own vertices
            // and its place are reflected, its rotation is not.
            let mut expected = at;
            expected.translation = mirror_point_3d(at.translation, axis, 1.5);
            let flat: Vec<Vec3> = stair
                .build(0)
                .vertices
                .iter()
                .map(|&v| expected.transform_point(mirror_point_3d(v, axis, 0.)))
                .collect();

            mirror_snapshot(&mut snap, axis, 1.5);
            let mass = snap.mass.unwrap();
            let before = world(&snap.transform, &mass);
            assert_same_shape(&before, &flat, &case);
            // It is still a stair, and editing it starts from this shape.
            let settings = mass.stair.expect("still a stair");
            assert_eq!(mass, settings.build(0), "{case}");
            assert_same_shape(&world(&snap.transform, &reloaded(&mass)), &before, &case);
        }
    }
}

#[test]
fn a_stair_saved_mirrored_by_an_earlier_build_loads_mirrored() {
    for (name, stair) in lopsided_stairs() {
        // Across X, across Z, and both.
        for (x, z) in [(-1., 1.), (1., -1.), (-1., -1.)] {
            let case = format!("{name} times ({x}, {z})");
            // Exactly what those builds stored: reflected vertices, faces
            // reversed, the settings untouched.
            let mut saved = stair.build(0);
            for v in &mut saved.vertices {
                v.x *= x;
                v.z *= z;
            }
            if x * z < 0. {
                saved.faces.iter_mut().for_each(|f| f.reverse());
            }
            let mass = reloaded(&saved);
            assert_same_shape(&mass.vertices, &saved.vertices, &case);
            match mass.stair {
                Some(settings) => assert_eq!(mass, settings.build(0), "{case}"),
                None => assert_eq!(
                    mass,
                    Mass {
                        stair: None,
                        ..saved
                    },
                    "{case}"
                ),
            }
        }
    }
}

#[test]
fn what_hangs_from_a_mirrored_stair_stays_put() {
    use crate::history::ObjectSnapshot;
    use crate::modules::{MirrorAxis, RepetitionKind, SmartArray, generate_array_instances};
    let stair = ObjectSnapshot {
        id: ObjectId(1),
        mass: Some(crate::stairs::Stair::default().build(0)),
        ..default()
    };
    let child = ObjectSnapshot {
        id: ObjectId(2),
        parent: Some(ObjectId(1)),
        transform: Transform::from_xyz(1., 2., 3.),
        ..default()
    };
    let array = SmartArray {
        kind: RepetitionKind::Mirrored,
        mirror_axis: MirrorAxis::Z,
        mirror_offset: 4.,
        source: vec![stair, child],
        ..default()
    };
    let mut next = 10;
    let out = generate_array_instances(&array, Vec3::ZERO, &mut || {
        next += 1;
        ObjectId(next)
    });
    let (root, hung) = (&out[2], &out[3]);
    let world = root.transform.mul_transform(hung.transform);
    // Where it went before stairs were turned: the root only moved.
    assert!(world.translation.distance(Vec3::new(1., 2., 11.)) < 1e-4);
    assert!(world.rotation.angle_between(Quat::IDENTITY) < 1e-3);
}

#[test]
fn a_stair_mesh_its_settings_do_not_explain_is_kept() {
    let mut saved = crate::stairs::Stair::default().build(0);
    for v in &mut saved.vertices {
        v.y *= 1.25;
    }
    let mass = reloaded(&saved);
    assert_eq!(
        mass,
        Mass {
            stair: None,
            ..saved
        }
    );
}

#[test]
fn townhouse_railing_switches_read_old_files_as_saved() {
    use super::codec::Data;
    use crate::mass::design::House;
    let bytes = |h: &House| {
        let mut out = Vec::new();
        h.put(&mut out);
        out
    };
    let load = |b: &[u8]| {
        let mut input = b;
        let h = House::get(&mut input).unwrap();
        assert!(input.is_empty());
        h
    };
    // A new townhouse: no handrail on the front steps, a fence in front.
    let new = House::default();
    assert_eq!((new.rail, new.fence), (false, true));
    let all = [(false, false), (true, true), (true, false), (false, true)];
    let records: Vec<_> = all
        .map(|(rail, fence)| bytes(&House { rail, fence, ..new }))
        .into();
    // One byte, where the single switch was, holds both.
    let at = records[0]
        .iter()
        .zip(&records[1])
        .position(|(a, b)| a != b)
        .unwrap();
    // width, depth, storey, floors, bays, glazing, bay, rise, steps,
    // dormers and chimneys come first.
    assert_eq!(at, 3 * 4 + 2 * 8 + 3 * 4 + 2 * 8 + 1);
    for ((rail, fence), record) in all.into_iter().zip(&records) {
        assert_eq!(record.len(), records[0].len());
        // Trim and mirror still follow it.
        assert_eq!(record[at + 1..], records[0][at + 1..]);
        assert_eq!(load(record), House { rail, fence, ..new });
    }
    // Old files: 0 was neither, 1 was both.
    assert_eq!((records[0][at], records[1][at]), (0, 1));
    let mut bad = records[0].clone();
    bad[at] = 4;
    assert!(House::get(&mut bad.as_slice()).is_err());
}

#[test]
fn a_project_reaches_no_unknown_server() {
    let mut w = editor();
    // `invalid` never resolves, so nothing is asked even if this fails.
    w.resource_mut::<HdriEnvironment>().path = r"\\tecta.invalid\share\sky.hdr".into();
    let dir = Path::new(r"C:\projects");
    let bytes = encode(&mut w, &dir.join("a.tecta"));
    let mut r = editor();
    let notes = disk::decode(&bytes).unwrap().restore(&mut r, dir).unwrap();
    assert!(notes.iter().any(|n| n.contains("Network file not opened")));
    let path = &r.resource::<HdriEnvironment>().path;
    assert_eq!(Path::new(path), dir.join("assets").join("sky.hdr"));
}

/// Rounded edges and what an editable copy stands for come along with
/// objects, arrays and saved assemblies.
#[test]
fn the_finish_of_shapes_and_their_originals_are_kept() {
    use crate::mass::Mass;
    let dir = Scratch::new("shapes");
    let mut w = editor();
    w.resource_mut::<ObjectIds>().reserve_through(9);
    let mut mass = Mass::block(0, Vec3::ONE);
    mass.finish.round = 0.01;
    mass.finish.smooth = true;
    mass.copy_of = Some(ObjectId(3));
    w.spawn((ObjectId(8), Transform::IDENTITY, mass.clone()));
    w.spawn((ObjectId(9), Transform::IDENTITY, Mass::block(0, Vec3::ONE)));
    let bytes = encode(&mut w, &dir.0);
    let mut r = editor();
    disk::decode(&bytes)
        .unwrap()
        .restore(&mut r, &dir.0)
        .unwrap();
    let mut found: Vec<(ObjectId, Mass)> = r
        .query::<(&ObjectId, &Mass)>()
        .iter(&r)
        .map(|(id, m)| (*id, m.clone()))
        .collect();
    found.sort_by_key(|(id, _)| id.0);
    assert_eq!(found[0].1, mass);
    assert_eq!(found[1].1, Mass::block(0, Vec3::ONE));
}

#[test]
fn what_stands_in_an_opening_is_kept() {
    use crate::ornament::joinery::{self, Design};
    use crate::walls::Face;
    use crate::walls::fixtures::WallFixture;
    let dir = Scratch::new("fittings");
    let mut w = editor();
    w.resource_mut::<ObjectIds>().reserve_through(9);
    let mut design = Design::named("casement").unwrap();
    let mut numbers = design.numbers();
    numbers[0] = 0.31;
    design = design.with(&numbers);
    let crafted = WallFixture::designed(ObjectId(1), 0, 2.0, Face::Left, design);
    let plain = WallFixture::window(ObjectId(1), 0, 5.0);
    let slots = joinery::materials(
        &design,
        &mut w.resource_mut::<crate::materials::MaterialLibrary>(),
    );
    w.spawn((ObjectId(8), Transform::IDENTITY, crafted.clone(), slots));
    w.spawn((ObjectId(9), Transform::IDENTITY, plain.clone()));
    let bytes = encode(&mut w, &dir.0);
    let mut r = editor();
    disk::decode(&bytes)
        .unwrap()
        .restore(&mut r, &dir.0)
        .unwrap();
    let mut found: Vec<(ObjectId, WallFixture, usize)> = r
        .query::<(
            &ObjectId,
            &WallFixture,
            Option<&crate::materials::MaterialSlots>,
        )>()
        .iter(&r)
        .map(|(id, f, s)| (*id, f.clone(), s.map_or(0, |s| s.faces.of.len())))
        .collect();
    found.sort_by_key(|(id, ..)| id.0);
    assert_eq!(found[0].1, crafted);
    assert_eq!(found[0].2, 2, "stone and iron");
    assert_eq!(found[1].1, plain);
}
