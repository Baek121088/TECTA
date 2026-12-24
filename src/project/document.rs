use super::{
    Fallible,
    assets::{Index, Sources, Table},
    codec::{Data, Pixels, cases, record},
};
use crate::ornament::joinery::Design;
use crate::{
    building::Building,
    cameras::{CameraPreview, EditorGuides},
    file_output::server,
    history::{self, History, ObjectSnapshot, SnapshotItem},
    levels::Levels,
    library::{Library, bundled},
    lighting::HdriEnvironment,
    look::Look,
    materials::{MaterialLibrary, PbrMaterial, RestorableMaterial},
    modules::{Assembly, AssemblyId, AssemblyLibrary},
    ornament,
    rendering::DisplaySettings,
    scene::{Ground, ObjectId, ObjectIds},
    snapping::{self, Snapping},
    surfaces::form::{Covering, End, Form},
    uv::OriginalUvMesh,
};
use bevy::{
    ecs::system::{RunSystemOnce, SystemState},
    prelude::*,
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
};

struct Object {
    snapshot: ObjectSnapshot,
    ground: bool,
    mesh: Option<usize>,
    material: Option<usize>,
}
record!(Object {
    snapshot,
    ground,
    mesh,
    material
});

struct CatalogEntry {
    path: PathBuf,
    scale: f32,
    z_up: bool,
}
record!(CatalogEntry { path, scale, z_up });

// Retain optional records even when a newer tool's plugin isn't present.
#[derive(Clone)]
pub(super) struct Section {
    pub name: String,
    pub version: u32,
    pub bytes: Vec<u8>,
}
impl Data for Section {
    fn put(&self, out: &mut Vec<u8>) {
        self.name.put(out);
        self.version.put(out);
        self.bytes.len().put(out);
        out.extend_from_slice(&self.bytes);
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        Ok(Self {
            name: Data::get(input)?,
            version: Data::get(input)?,
            bytes: Pixels::get(input)?.0,
        })
    }
}
#[derive(Resource, Default, Clone)]
pub(super) struct Extensions(pub Vec<Section>);

/// Section with the saved reusable assemblies (Phase 23).
const ASSEMBLIES: &str = "tecta.assemblies";
/// Section with the meshes and materials of smart array sources.
const ARRAY_ASSETS: &str = "tecta.array-assets";
/// Section with the settings of ornaments, which are themselves plain
/// masses, so a build that doesn't know the settings still opens them.
const ORNAMENTS: &str = "tecta.ornaments";
/// Section with how roofs are built up: what covers them and how they end.
/// A build that doesn't know it shows them as plain solids.
const ROOFS: &str = "tecta.roofs";

/// Where a mass is kept: an object, or a source of a smart array or member
/// of an assembly (by the owner's ID and its place in the list).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Place {
    Object(u64),
    Source(u64, u32),
    Member(u64, u32),
}
cases!(Place { Object(id), Source(id, i), Member(id, i) });

struct StoredOrnament {
    place: Place,
    /// Of the mass the settings were saved with.
    fingerprint: u64,
    part: ornament::Saved,
}
record!(StoredOrnament {
    place,
    fingerprint,
    part
});
record!(ornament::Saved { kind, settings });
record!(ornament::Setting { key, value });

fn stored_ornament(place: Place, snapshot: &ObjectSnapshot) -> Option<StoredOrnament> {
    let mass = snapshot.mass.as_ref()?;
    Some(StoredOrnament {
        place,
        fingerprint: ornament::fingerprint(mass),
        part: mass.ornament?.save(),
    })
}

/// Gives a mass its settings back, unless its mesh has changed since: an
/// older build can edit the faces and keep the section as it was.
fn attach_ornament(
    parts: &HashMap<Place, StoredOrnament>,
    place: Place,
    snapshot: &mut ObjectSnapshot,
) {
    if let Some(stored) = parts.get(&place)
        && let Some(mass) = &mut snapshot.mass
        && ornament::fingerprint(mass) == stored.fingerprint
    {
        mass.ornament = ornament::Ornament::load(&stored.part);
    }
}

/// Ornaments are cut finer than they were. One an older build saved is made
/// anew from its settings, unless single faces of it are painted.
fn renew_ornament(snapshot: &mut ObjectSnapshot) {
    let painted = snapshot
        .materials
        .as_ref()
        .is_some_and(|m| !m.faces.of.is_empty());
    if let Some(mass) = &mut snapshot.mass
        && let Some(part) = mass.ornament
        && !painted
    {
        let new = part.build(mass.level);
        if new.faces.len() != mass.faces.len() || new.vertices.len() != mass.vertices.len() {
            *mass = new;
        }
    }
}

/// Section with the materials of single faces. A build that doesn't know it
/// shows the objects in their main materials.
const FACES: &str = "tecta.faces";

struct StoredPaint {
    place: Place,
    base: u64,
    faces: Vec<StoredFace>,
}
struct StoredFace {
    face: u32,
    material: crate::materials::SlotAssignment,
}
record!(StoredPaint { place, base, faces });
record!(StoredFace { face, material });

fn stored_paint(place: Place, snapshot: &ObjectSnapshot) -> Option<StoredPaint> {
    let paint = &snapshot.materials.as_ref()?.faces;
    (!paint.of.is_empty()).then(|| StoredPaint {
        place,
        base: paint.base,
        faces: paint
            .of
            .iter()
            .map(|(face, material)| StoredFace {
                face: *face,
                material: material.clone(),
            })
            .collect(),
    })
}

fn attach_paint(paint: &HashMap<Place, StoredPaint>, place: Place, snapshot: &mut ObjectSnapshot) {
    if let Some(stored) = paint.get(&place) {
        let faces = &mut snapshot.materials.get_or_insert_default().faces;
        faces.base = stored.base;
        for f in &stored.faces {
            faces.set(f.face, Some(f.material.clone()));
        }
    }
}

/// Section with how masses are drawn, and which are editable copies of what.
/// A build that doesn't know it shows sharp edges, and the originals too.
const SHAPES: &str = "tecta.shapes";

struct StoredShape {
    place: Place,
    round: f32,
    smooth: bool,
    copy_of: u64,
}
record!(StoredShape {
    place,
    round,
    smooth,
    copy_of
});

fn stored_shape(place: Place, snapshot: &ObjectSnapshot) -> Option<StoredShape> {
    let mass = snapshot.mass.as_ref()?;
    let plain = mass.finish == default() && mass.copy_of.is_none();
    (!plain).then(|| StoredShape {
        place,
        round: mass.finish.round,
        smooth: mass.finish.smooth,
        copy_of: mass.copy_of.map_or(0, |id| id.0),
    })
}

fn attach_shape(shapes: &HashMap<Place, StoredShape>, place: Place, snapshot: &mut ObjectSnapshot) {
    if let Some(stored) = shapes.get(&place)
        && let Some(mass) = &mut snapshot.mass
    {
        mass.finish = crate::mass::round::Finish {
            round: if stored.round.is_finite() {
                stored.round.clamp(0.0, 1.0)
            } else {
                0.0
            },
            smooth: stored.smooth,
        };
        mass.copy_of = (stored.copy_of != 0).then_some(ObjectId(stored.copy_of));
    }
}

/// Section with what stands in openings. A build that doesn't know it shows
/// plain windows and doors of the same size.
const FITTINGS: &str = "tecta.fittings";

struct StoredFitting {
    place: Place,
    design: ornament::Saved,
}
record!(StoredFitting { place, design });

fn stored_fitting(place: Place, snapshot: &ObjectSnapshot) -> Option<StoredFitting> {
    Some(StoredFitting {
        place,
        design: snapshot.fixture.as_ref()?.design?.save(),
    })
}

fn attach_fitting(
    fittings: &HashMap<Place, StoredFitting>,
    place: Place,
    snapshot: &mut ObjectSnapshot,
) {
    if let Some(stored) = fittings.get(&place)
        && let Some(fixture) = &mut snapshot.fixture
    {
        fixture.design = Design::load(&stored.design);
    }
}

struct StoredForm {
    place: Place,
    covering: String,
    gabled: bool,
    ends: Vec<StoredEnd>,
}
struct StoredEnd {
    at: Vec2,
    end: String,
}
record!(StoredEnd { at, end });
record!(StoredForm {
    place,
    covering,
    gabled,
    ends
});

fn stored_form(place: Place, snapshot: &ObjectSnapshot) -> Option<StoredForm> {
    let form = &snapshot.surface.as_ref().filter(|s| s.form.layered)?.form;
    Some(StoredForm {
        place,
        covering: form.covering.key().into(),
        gabled: form.gabled,
        ends: form
            .ends
            .iter()
            .map(|(at, end)| StoredEnd {
                at: *at,
                end: end.key().into(),
            })
            .collect(),
    })
}

/// What `stored` keeps of the objects, their array sources and the saved
/// assemblies.
fn every<T>(
    objects: &[Object],
    assemblies: Option<&StoredAssemblies>,
    stored: impl Fn(Place, &ObjectSnapshot) -> Option<T>,
) -> Vec<T> {
    let mut out = Vec::new();
    for Object { snapshot, .. } in objects {
        out.extend(stored(Place::Object(snapshot.id.0), snapshot));
        for (i, s) in snapshot
            .smart_array
            .iter()
            .flat_map(|a| a.source.iter().enumerate())
        {
            out.extend(stored(Place::Source(snapshot.id.0, i as u32), s));
        }
    }
    for a in assemblies.iter().flat_map(|a| &a.assemblies) {
        for (i, s) in a.members.iter().enumerate() {
            out.extend(stored(Place::Member(a.id, i as u32), s));
        }
    }
    out
}

fn attach_form(forms: &HashMap<Place, StoredForm>, place: Place, snapshot: &mut ObjectSnapshot) {
    if let Some(stored) = forms.get(&place)
        && let Some(surface) = snapshot.surface.as_mut().filter(|s| s.roof)
    {
        surface.form = Form {
            layered: true,
            covering: Covering::from_key(&stored.covering).unwrap_or_default(),
            gabled: stored.gabled,
            ends: stored
                .ends
                .iter()
                .filter(|e| e.at.is_finite())
                .filter_map(|e| Some((e.at, End::from_key(&e.end)?)))
                .take(64)
                .collect(),
        };
    }
}

/// Mesh and material of a nested snapshot (a smart array source or an
/// assembly member), as indices into the asset table: snapshots never
/// store handles.
#[derive(Clone, Copy, Default)]
struct NestedAssets {
    mesh: Option<usize>,
    material: Option<usize>,
}
record!(NestedAssets { mesh, material });

struct StoredAssembly {
    id: u64,
    name: String,
    members: Vec<ObjectSnapshot>,
    assets: Vec<NestedAssets>,
}
record!(StoredAssembly {
    id,
    name,
    members,
    assets
});

struct StoredAssemblies {
    next_id: u64,
    assemblies: Vec<StoredAssembly>,
}
record!(StoredAssemblies {
    next_id,
    assemblies
});

struct ArrayAssets {
    array: ObjectId,
    sources: Vec<NestedAssets>,
}
record!(ArrayAssets { array, sources });

fn encode<T: Data>(value: &T) -> Vec<u8> {
    let mut out = Vec::new();
    value.put(&mut out);
    out
}

/// Decodes a whole section; `None` if it is missing or unreadable.
fn take_section<T: Data>(sections: &mut Vec<Section>, name: &str) -> Option<Fallible<T>> {
    let i = sections
        .iter()
        .position(|s| s.name == name && s.version == 1)?;
    let section = sections.remove(i);
    let mut input = section.bytes.as_slice();
    Some(T::get(&mut input).and_then(|value| {
        if input.is_empty() {
            Ok(value)
        } else {
            Err(format!("Unreadable {name} section"))
        }
    }))
}

/// Records the materials a snapshot's slots use and the asset indices of
/// its mesh and material. Unavailable assets are left out, not an error.
fn nested_assets(
    world: &World,
    index: &mut Index,
    used: &mut HashSet<crate::materials::MaterialId>,
    snapshots: &[ObjectSnapshot],
) -> Vec<NestedAssets> {
    snapshots
        .iter()
        .map(|s| {
            if let Some(slots) = &s.materials {
                used.extend(slots.all().map(|a| a.material));
            }
            NestedAssets {
                mesh: s.mesh.as_ref().and_then(|h| index.mesh(world, h).ok()),
                material: s
                    .material
                    .as_ref()
                    .and_then(|h| index.material(world, h).ok()),
            }
        })
        .collect()
}

pub(super) struct Document {
    high_water: u64,
    levels: Levels,
    building: Building,
    look: Look,
    hdri: HdriEnvironment,
    guides: EditorGuides,
    placement: crate::placement::PlacementSettings,
    display: DisplaySettings,
    snapping: Snapping,
    materials: Vec<PbrMaterial>,
    catalog: Vec<CatalogEntry>,
    objects: Vec<Object>,
    assets: Table,
    sections: Vec<Section>,
}
record!(crate::placement::PlacementSettings {mode,surface_offset,rotation_deg,keep_world_up} skip {open});
record!(DisplaySettings {
    shadows,
    random,
    seed
});
record!(Snapping {
    translate,
    rotate,
    scale,
    surface
});
record!(Document {
    high_water,
    levels,
    building,
    look,
    hdri,
    guides,
    placement,
    display,
    snapping,
    materials,
    catalog,
    objects,
    assets,
    sections
});

impl Document {
    #[cfg(test)]
    pub fn masses(&mut self) -> impl Iterator<Item = &mut crate::mass::Mass> {
        self.objects
            .iter_mut()
            .filter_map(|o| o.snapshot.mass.as_mut())
    }

    #[cfg(test)]
    pub fn section_names(&self) -> impl Iterator<Item = &str> {
        self.sections.iter().map(|s| s.name.as_str())
    }

    pub fn capture(world: &mut World, dir: &Path) -> Fallible<Self> {
        let mut state = SystemState::<Query<SnapshotItem>>::new(world);
        let items = state.get(world).map_err(|e| e.to_string())?;
        let mut roots = items
            .iter()
            .filter(|item| item.child_of.is_none_or(|c| !items.contains(c.parent())))
            .map(|item| (*item.id, item.entity))
            .collect::<Vec<_>>();
        roots.sort_unstable();
        let mut snapshots = Vec::new();
        for (_, e) in roots {
            history::snapshot_tree(e, &items, &mut snapshots);
        }
        // Smart array copies regenerate on open and are never stored, so they
        // are not part of the hierarchy check.
        let entities: HashMap<_, _> = items
            .iter()
            .filter(|item| !item.array_member)
            .map(|item| (*item.id, item.entity))
            .collect();
        if entities.len() != snapshots.len() {
            return Err("Invalid scene hierarchy or duplicate object ID".into());
        }
        let mut index = Index::default();
        index.sources.clone_from(&world.resource::<Sources>().0);
        let library = world.resource::<Library>();
        index.sources.extend(library.project_sources());
        let mut objects = Vec::with_capacity(snapshots.len());
        let mut array_assets = Vec::new();
        let mut used = HashSet::new();
        let mut files = BTreeSet::new();
        for mut snapshot in snapshots {
            let e = entities[&snapshot.id];
            if let Some(slots) = &snapshot.materials {
                used.extend(slots.all().map(|a| a.material));
            }
            if let Some(fence) = &snapshot.fence {
                files.extend(fence.assets.iter().cloned());
            }
            // Original handles preserve the ability to undo UV or PBR overrides after reopening.
            let mesh = snapshot
                .mesh
                .take()
                .map(|h| {
                    let source = world.get::<OriginalUvMesh>(e).map_or(&h, |v| &v.0);
                    index.mesh(world, source)
                })
                .transpose()?;
            if snapshot.mass.is_some() {
                snapshot.material = world
                    .get::<crate::rendering::OriginalMaterial>(e)
                    .map(|m| m.0.clone())
                    .or_else(|| {
                        world
                            .get::<MeshMaterial3d<StandardMaterial>>(e)
                            .map(|m| m.0.clone())
                    });
            }
            let material = snapshot
                .material
                .take()
                .map(|h| {
                    let source = world.get::<RestorableMaterial>(e).map_or(&h, |v| &v.0);
                    index.material(world, source)
                })
                .transpose()?;
            if let Some(array) = &snapshot.smart_array {
                array_assets.push(ArrayAssets {
                    array: snapshot.id,
                    sources: nested_assets(world, &mut index, &mut used, &array.source),
                });
            }
            objects.push(Object {
                snapshot,
                ground: world.get::<Ground>(e).is_some(),
                mesh,
                material,
            });
        }
        let assemblies = world
            .get_resource::<AssemblyLibrary>()
            .filter(|lib| !lib.list().is_empty())
            .map(|lib| StoredAssemblies {
                next_id: lib.next_id(),
                assemblies: lib
                    .list()
                    .iter()
                    .map(|a| StoredAssembly {
                        id: a.id.0,
                        name: a.name.clone(),
                        members: a.members.clone(),
                        assets: nested_assets(world, &mut index, &mut used, &a.members),
                    })
                    .collect(),
            });
        let catalog = files
            .into_iter()
            .map(|path| {
                let (scale, z_up) = library.project_units(&path).unwrap_or((1., false));
                CatalogEntry { path, scale, z_up }
            })
            .collect();
        let materials = world
            .resource::<MaterialLibrary>()
            .list()
            .iter()
            .filter(|m| used.contains(&m.id))
            .cloned()
            .collect();
        let mut doc = Self {
            high_water: world.resource::<ObjectIds>().high_water(),
            levels: world.resource::<Levels>().clone(),
            building: world.resource::<Building>().clone(),
            look: *world.resource::<Look>(),
            hdri: world.resource::<HdriEnvironment>().clone(),
            guides: *world.resource::<EditorGuides>(),
            placement: *world.resource::<crate::placement::PlacementSettings>(),
            display: *world.resource::<DisplaySettings>(),
            snapping: *world.resource::<Snapping>(),
            materials,
            catalog,
            objects,
            assets: index.table,
            sections: world.resource::<Extensions>().0.clone(),
        };
        doc.sections.retain(|s| {
            ![
                ASSEMBLIES,
                ARRAY_ASSETS,
                ORNAMENTS,
                ROOFS,
                FACES,
                SHAPES,
                FITTINGS,
            ]
            .contains(&s.name.as_str())
        });
        let parts = every(&doc.objects, assemblies.as_ref(), stored_ornament);
        if !parts.is_empty() {
            doc.sections.push(Section {
                name: ORNAMENTS.into(),
                version: 1,
                bytes: encode(&parts),
            });
        }
        let paint = every(&doc.objects, assemblies.as_ref(), stored_paint);
        if !paint.is_empty() {
            doc.sections.push(Section {
                name: FACES.into(),
                version: 1,
                bytes: encode(&paint),
            });
        }
        let shapes = every(&doc.objects, assemblies.as_ref(), stored_shape);
        if !shapes.is_empty() {
            doc.sections.push(Section {
                name: SHAPES.into(),
                version: 1,
                bytes: encode(&shapes),
            });
        }
        let fittings = every(&doc.objects, assemblies.as_ref(), stored_fitting);
        if !fittings.is_empty() {
            doc.sections.push(Section {
                name: FITTINGS.into(),
                version: 1,
                bytes: encode(&fittings),
            });
        }
        let roofs = every(&doc.objects, assemblies.as_ref(), stored_form);
        if !roofs.is_empty() {
            doc.sections.push(Section {
                name: ROOFS.into(),
                version: 1,
                bytes: encode(&roofs),
            });
        }
        if let Some(assemblies) = assemblies {
            doc.sections.push(Section {
                name: ASSEMBLIES.into(),
                version: 1,
                bytes: encode(&assemblies),
            });
        }
        if !array_assets.is_empty() {
            doc.sections.push(Section {
                name: ARRAY_ASSETS.into(),
                version: 1,
                bytes: encode(&array_assets),
            });
        }
        doc.paths(|p| {
            if p.is_relative()
                && let Ok(path) = std::path::absolute(&*p)
            {
                *p = path;
            }
            if let Some(name) = bundled::portable(p) {
                *p = name;
                return;
            }
            if let Ok(relative) = p.strip_prefix(dir) {
                *p = relative.to_owned();
            }
        });
        doc.validate()?;
        Ok(doc)
    }

    fn paths(&mut self, mut visit: impl FnMut(&mut PathBuf)) {
        for row in &mut self.materials {
            for path in [
                &mut row.base_color_map,
                &mut row.normal_map,
                &mut row.roughness_map,
                &mut row.metallic_map,
                &mut row.ao_map,
                &mut row.emissive_map,
            ]
            .into_iter()
            .flatten()
            .filter(|p| !crate::textures::is_builtin(p))
            {
                visit(path);
            }
        }
        for row in &mut self.catalog {
            visit(&mut row.path);
        }
        for shape in &mut self.assets.shapes {
            if let Some(p) = &mut shape.source {
                visit(p);
            }
        }
        for obj in &mut self.objects {
            if let Some(fence) = &mut obj.snapshot.fence {
                let a = &mut fence.assets;
                for path in [&mut a.post, &mut a.panel, &mut a.corner, &mut a.end]
                    .into_iter()
                    .flatten()
                {
                    visit(path);
                }
            }
        }
        if !self.hdri.path.is_empty() {
            let mut p = PathBuf::from(&self.hdri.path);
            visit(&mut p);
            self.hdri.path = p.to_string_lossy().into_owned();
        }
    }

    pub fn validate(&self) -> Fallible<()> {
        self.assets.validate()?;
        if self
            .snapping
            .translate
            .is_some_and(|i| i >= snapping::TRANSLATE_STEPS.len())
            || self
                .snapping
                .rotate
                .is_some_and(|i| i >= snapping::ROTATE_STEPS.len())
            || self
                .snapping
                .scale
                .is_some_and(|i| i >= snapping::SCALE_STEPS.len())
        {
            return Err("Invalid snapping increment".into());
        }
        let mut levels = HashSet::new();
        for l in &self.levels.rows {
            if !levels.insert(l.id) || l.height <= 0. || l.id > self.high_water {
                return Err("Invalid or duplicate level".into());
            }
        }
        if !levels.contains(&self.levels.active) || self.high_water >= u64::MAX - 1 {
            return Err("Invalid active level or ID counter".into());
        }
        let mut materials = HashSet::new();
        if self
            .materials
            .iter()
            .any(|m| !materials.insert(m.id) || m.id.0 >= u64::MAX - 1)
            || self.catalog.iter().any(|e| e.scale <= 0.)
        {
            return Err("Invalid material or asset catalog".into());
        }
        let mut depths = HashMap::new();
        for obj in &self.objects {
            let s = &obj.snapshot;
            let depth = match s.parent {
                Some(id) => {
                    depths
                        .get(&id)
                        .ok_or("Missing parent or cyclic hierarchy")?
                        + 1
                }
                None => 0,
            };
            if depth > 128
                || s.id.0 == 0
                || s.id.0 > self.high_water
                || depths.insert(s.id, depth).is_some()
                || !s.transform.rotation.is_normalized()
                || !self.assets.contains(obj.mesh, obj.material)
            {
                return Err(format!("Invalid object or asset index for #{}", s.id.0));
            }
            let kinds = [
                s.wall.is_some(),
                s.surface.is_some(),
                s.mass.is_some(),
                s.fixture.is_some(),
                s.fence.is_some(),
                s.light.is_some(),
                s.camera.is_some(),
                s.cloth.is_some(),
                obj.mesh.is_some(),
            ];
            if kinds.iter().filter(|&&v| v).count() > 1 {
                return Err("Conflicting object types".into());
            }
            let object_levels = [
                s.wall.map(|w| w.level),
                s.surface.as_ref().map(|v| v.level),
                s.mass.as_ref().map(|m| m.level),
                s.fence.as_ref().map(|f| f.level),
                s.fixture.as_ref().map(|f| f.level),
                s.instance.map(|i| i.level),
            ];
            if object_levels
                .into_iter()
                .flatten()
                .any(|l| !levels.contains(&l))
            {
                return Err("Missing object level".into());
            }
            if s.cloth.as_ref().is_some_and(|c| !c.valid_grid())
                || s.wall.is_some_and(|w| {
                    !crate::walls::geometry::is_valid(&w)
                        || w.openings
                            .iter()
                            .any(|(_, o)| o.count > 4096 || o.orders > 4096)
                })
                || s.mass.as_ref().is_some_and(|m| {
                    m.faces
                        .iter()
                        .any(|f| f.len() < 3 || f.iter().any(|&i| i as usize >= m.vertices.len()))
                })
            {
                return Err(format!("Invalid geometry for #{}", s.id.0));
            }
        }
        Ok(())
    }

    /// Decode and validate every record before replacing any scene entities.
    pub fn restore(mut self, world: &mut World, dir: &Path) -> Fallible<Vec<String>> {
        self.validate()?;
        let mut missing = BTreeSet::new();
        // A project from someone else must not make this computer sign in to
        // theirs: only servers the user already works with are looked at.
        let mut servers: HashSet<_> = [server(dir)].into_iter().flatten().collect();
        servers.extend(
            world
                .resource::<Library>()
                .catalog_entries()
                .iter()
                .filter_map(|(path, ..)| server(path)),
        );
        self.paths(|p| {
            if let Some(file) = bundled::local(p) {
                *p = file;
                if !p.is_file() {
                    missing.insert(format!("Missing library asset · {}", p.display()));
                }
                return;
            }
            if p.is_relative() {
                *p = dir.join(&*p);
            }
            if server(p).is_some_and(|s| !servers.contains(&s)) {
                missing.insert(format!(
                    "Network file not opened · {}. Copy it next to the project, or add it to \
                     the library first.",
                    p.display()
                ));
                *p = dir
                    .join("assets")
                    .join(p.file_name().unwrap_or("missing".as_ref()));
                return;
            }
            if !p.is_file() {
                if let Some(name) = p.file_name()
                    && dir.join("assets").join(name).is_file()
                {
                    *p = dir.join("assets").join(name);
                } else {
                    missing.insert(format!("Missing asset · {}", p.display()));
                }
            }
        });
        let assets = self.assets.restore(world)?;
        let mut ids = HashMap::new();
        let mut lib = world.resource_mut::<MaterialLibrary>();
        for row in self.materials {
            ids.insert(row.id, lib.import_project_material(row));
        }
        let mut library = world.resource_mut::<Library>();
        for entry in self.catalog {
            if library
                .project_units(&entry.path)
                .is_some_and(|units| units != (entry.scale, entry.z_up))
            {
                missing.insert(format!(
                    "Library units differ for {}. Check scale and up axis.",
                    entry.path.display()
                ));
            }
            library.register_project_asset(&entry.path, entry.scale, entry.z_up);
        }
        despawn_objects(world);
        world
            .resource_mut::<ObjectIds>()
            .reserve_through(self.high_water);
        world.insert_resource(self.levels);
        world.insert_resource(self.building);
        world.insert_resource(self.look);
        self.hdri.reload_requested = true;
        world.insert_resource(self.hdri);
        world.insert_resource(self.guides);
        world.insert_resource(self.placement);
        world.insert_resource(self.display);
        world.insert_resource(self.snapping);
        world.insert_resource(assets.sources);
        let mut sections = self.sections;
        let mut array_assets: HashMap<ObjectId, Vec<NestedAssets>> = HashMap::new();
        match take_section::<Vec<ArrayAssets>>(&mut sections, ARRAY_ASSETS) {
            Some(Ok(rows)) => array_assets.extend(rows.into_iter().map(|r| (r.array, r.sources))),
            Some(Err(e)) => {
                missing.insert(e.to_string());
            }
            None => {}
        }
        let mut parts = HashMap::new();
        match take_section::<Vec<StoredOrnament>>(&mut sections, ORNAMENTS) {
            Some(Ok(rows)) => parts.extend(rows.into_iter().map(|r| (r.place, r))),
            Some(Err(e)) => {
                missing.insert(e.to_string());
            }
            None => {}
        }
        let mut paint = HashMap::new();
        match take_section::<Vec<StoredPaint>>(&mut sections, FACES) {
            Some(Ok(rows)) => paint.extend(rows.into_iter().map(|r| (r.place, r))),
            Some(Err(e)) => {
                missing.insert(e.to_string());
            }
            None => {}
        }
        let mut shapes = HashMap::new();
        match take_section::<Vec<StoredShape>>(&mut sections, SHAPES) {
            Some(Ok(rows)) => shapes.extend(rows.into_iter().map(|r| (r.place, r))),
            Some(Err(e)) => {
                missing.insert(e.to_string());
            }
            None => {}
        }
        let mut fittings = HashMap::new();
        match take_section::<Vec<StoredFitting>>(&mut sections, FITTINGS) {
            Some(Ok(rows)) => fittings.extend(rows.into_iter().map(|r| (r.place, r))),
            Some(Err(e)) => {
                missing.insert(e.to_string());
            }
            None => {}
        }
        let mut roofs = HashMap::new();
        match take_section::<Vec<StoredForm>>(&mut sections, ROOFS) {
            Some(Ok(rows)) => roofs.extend(rows.into_iter().map(|r| (r.place, r))),
            Some(Err(e)) => {
                missing.insert(e.to_string());
            }
            None => {}
        }
        let stored = take_section::<StoredAssemblies>(&mut sections, ASSEMBLIES);
        world.insert_resource(Extensions(sections));
        reset_editors(world);
        let mut assemblies = Vec::new();
        let mut next_assembly = 0;
        match stored {
            Some(Ok(stored)) => {
                next_assembly = stored.next_id;
                for a in stored.assemblies {
                    let mut members = a.members;
                    for (i, m) in members.iter_mut().enumerate() {
                        attach_ornament(&parts, Place::Member(a.id, i as u32), m);
                        attach_form(&roofs, Place::Member(a.id, i as u32), m);
                        attach_shape(&shapes, Place::Member(a.id, i as u32), m);
                        attach_fitting(&fittings, Place::Member(a.id, i as u32), m);
                        attach_paint(&paint, Place::Member(a.id, i as u32), m);
                        renew_ornament(m);
                        let nested = a.assets.get(i).copied().unwrap_or_default();
                        fix_nested(
                            m,
                            nested,
                            (&assets.meshes, &assets.materials),
                            &ids,
                            &mut missing,
                        );
                    }
                    assemblies.push(Assembly {
                        id: AssemblyId(a.id),
                        name: a.name,
                        members,
                    });
                }
            }
            Some(Err(e)) => {
                missing.insert(e.to_string());
            }
            None => {}
        }
        if let Some(mut lib) = world.get_resource_mut::<AssemblyLibrary>() {
            lib.replace(assemblies, next_assembly);
        }

        // A ground from before its pattern had a true size gets it now, unless
        // a material was already laid on it: that keeps the look it was saved with.
        let ground = self.objects.iter().position(|obj| {
            obj.ground
                && obj
                    .snapshot
                    .materials
                    .as_ref()
                    .is_none_or(|slots| slots.all().next().is_none())
                && obj
                    .mesh
                    .and_then(|i| world.resource::<Assets<Mesh>>().get(&assets.meshes[i]))
                    .is_some_and(crate::scene::is_stretched_ground)
        });
        let new_ground = ground.map(|_| {
            world
                .resource_mut::<Assets<Mesh>>()
                .add(crate::scene::ground_mesh())
        });

        let mut spawned = HashMap::new();
        let existing = HashMap::new();
        let mut commands = world.commands();
        for (nth, obj) in self.objects.into_iter().enumerate() {
            let mut s = obj.snapshot;
            s.mesh = obj.mesh.map(|i| assets.meshes[i].clone());
            if ground == Some(nth) {
                s.mesh = new_ground.clone();
            }
            s.material = obj.material.map(|i| assets.materials[i].clone());
            attach_ornament(&parts, Place::Object(s.id.0), &mut s);
            attach_form(&roofs, Place::Object(s.id.0), &mut s);
            attach_shape(&shapes, Place::Object(s.id.0), &mut s);
            attach_fitting(&fittings, Place::Object(s.id.0), &mut s);
            attach_paint(&paint, Place::Object(s.id.0), &mut s);
            renew_ornament(&mut s);
            remap_slots(&mut s, &ids, &mut missing);
            if let Some(array) = &mut s.smart_array {
                let nested = array_assets.remove(&s.id).unwrap_or_default();
                for (i, source) in array.source.iter_mut().enumerate() {
                    attach_ornament(&parts, Place::Source(s.id.0, i as u32), source);
                    attach_form(&roofs, Place::Source(s.id.0, i as u32), source);
                    attach_shape(&shapes, Place::Source(s.id.0, i as u32), source);
                    attach_fitting(&fittings, Place::Source(s.id.0, i as u32), source);
                    attach_paint(&paint, Place::Source(s.id.0, i as u32), source);
                    renew_ornament(source);
                    let n = nested.get(i).copied().unwrap_or_default();
                    fix_nested(
                        source,
                        n,
                        (&assets.meshes, &assets.materials),
                        &ids,
                        &mut missing,
                    );
                }
            }
            let e = history::spawn_snapshot(&mut commands, &s, &mut spawned, &existing);
            if obj.ground {
                commands.entity(e).insert(Ground);
            }
        }
        world.flush();
        Ok(missing.into_iter().collect())
    }
}

/// Old roots own all their generated children. Leave viewport helpers alone.
fn despawn_objects(world: &mut World) {
    let old: Vec<_> = world
        .query_filtered::<(Entity, Option<&ChildOf>), With<ObjectId>>()
        .iter(world)
        .filter(|(_, parent)| parent.is_none_or(|p| world.get::<ObjectId>(p.parent()).is_none()))
        .map(|(e, _)| e)
        .collect();
    for e in old {
        world.despawn(e);
    }
}

/// Replaces the scene and document state with what a fresh app start has.
/// Touches no files. The user's material and asset libraries are kept.
pub(super) fn new_scene(world: &mut World) -> Fallible<()> {
    despawn_objects(world);
    world.insert_resource(ObjectIds::default());
    world.insert_resource(Levels::default());
    world.insert_resource(Building::default());
    world.insert_resource(Look::default());
    world.insert_resource(HdriEnvironment {
        reload_requested: true,
        ..default()
    });
    world.insert_resource(EditorGuides::default());
    world.insert_resource(crate::placement::PlacementSettings::default());
    world.insert_resource(DisplaySettings::default());
    world.insert_resource(Snapping::default());
    world.insert_resource(Sources::default());
    world.insert_resource(Extensions::default());
    let materials_open = world.resource::<MaterialLibrary>().open;
    let mut materials = MaterialLibrary::fresh();
    materials.open = materials_open;
    world.insert_resource(materials);
    reset_editors(world);
    if let Some(mut assemblies) = world.get_resource_mut::<AssemblyLibrary>() {
        assemblies.replace(Vec::new(), 0);
    }
    world
        .run_system_once(crate::scene::spawn_starter_objects)
        .map_err(|e| e.to_string())?;
    world.flush();
    Ok(())
}

type MaterialIds = HashMap<crate::materials::MaterialId, crate::materials::MaterialId>;

/// Points a snapshot's material slots at the materials imported from the
/// project; slots whose material is missing are cleared and reported.
fn remap_slots(s: &mut ObjectSnapshot, ids: &MaterialIds, missing: &mut BTreeSet<String>) {
    if let Some(slots) = &mut s.materials {
        for slot in [&mut slots.primary, &mut slots.secondary] {
            if let Some(assigned) = slot {
                if let Some(&id) = ids.get(&assigned.material) {
                    assigned.material = id;
                } else {
                    missing.insert(format!("Missing material #{}", assigned.material.0));
                    *slot = None;
                }
            }
        }
        slots.faces.of.retain_mut(|(_, assigned)| {
            let known = ids.get(&assigned.material);
            match known {
                Some(&id) => assigned.material = id,
                None => {
                    missing.insert(format!("Missing material #{}", assigned.material.0));
                }
            }
            known.is_some()
        });
    }
}

/// Gives a nested snapshot its handles back and remaps its slots.
fn fix_nested(
    s: &mut ObjectSnapshot,
    a: NestedAssets,
    (meshes, materials): (&[Handle<Mesh>], &[Handle<StandardMaterial>]),
    ids: &MaterialIds,
    missing: &mut BTreeSet<String>,
) {
    s.mesh = a.mesh.and_then(|i| meshes.get(i).cloned());
    s.material = a.material.and_then(|i| materials.get(i).cloned());
    remap_slots(s, ids, missing);
}

fn reset_editors(world: &mut World) {
    use crate::{array, levels, mass, paths, placement, stairs, surfaces, walls};
    macro_rules! reset {
        ($($ty:ty),+) => {$(if world.contains_resource::<$ty>() {world.insert_resource(<$ty>::default());})+}
    }
    reset!(
        History,
        crate::selection::Marquee,
        crate::gizmo::GizmoInteraction,
        crate::gizmo::GizmoGuest,
        crate::shape::ShapeEdit,
        CameraPreview,
        walls::EditorTool,
        walls::WallDraw,
        walls::WallEdit,
        walls::OpeningEdit,
        walls::EdgeSelection,
        walls::EdgeTool,
        mass::MassEdit,
        mass::design::Desk,
        placement::ActivePlaceSession,
        placement::PlacementPreview,
        levels::LevelPanel,
        paths::FenceDraw,
        array::ArrayEdit,
        stairs::StairEdit,
        surfaces::SurfacePanel,
        surfaces::Preview,
        surfaces::PartEdit,
        surfaces::draw::RoofDraw
    );
    if let Some(mut cache) = world.get_resource_mut::<crate::materials::MaterialCache>() {
        cache.forget_project();
    }
}
