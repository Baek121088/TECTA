//! Local catalog. One asynchronous import per entry, shared mesh and
//! material handles for every placement. Metadata contains no geometry.
mod api;
pub(crate) mod bundled;
pub(crate) mod import;
use crate::ornament::OrnamentKind;
use crate::ornament::joinery::{self, Design};
use crate::{
    camera::{ViewportCamera, ViewportRegion},
    ghost::{Fit, Ghosts, Piece},
    history::{self, Change, History, ObjectSnapshot, Transaction},
    levels::Levels,
    placement::{self, Placement, PlacementPreview, PlacementSettings},
    preview,
    scene::{Ground, ObjectIds},
    snapping::{self, Snapping},
    walls::{
        Face, Wall, build_mesh,
        fixtures::{self, FixtureKind, OpeningMeta, WallFixture},
        openings::{Hole, HolePreview, OpeningFrame, SillLock},
    },
};
pub(crate) use api::{AssetChange, AssetInfo, AssetState};
use bevy::{
    camera::primitives::Aabb,
    picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings},
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, block_on, futures_lite::future},
    window::{FileDragAndDrop, PrimaryWindow},
};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

/// One flattened mesh/material part of a registered library asset, reusing the
/// shared [`Handle<Mesh>`] and [`Handle<StandardMaterial>`] from [`Library`].
#[derive(Clone, Debug)]
pub struct ReusablePart {
    pub transform: Transform,
    pub mesh: Handle<Mesh>,
    pub material: Handle<StandardMaterial>,
}

/// Shared asset handles and normalized X span of a ready [`Library`] entry,
/// used by parametric builders (such as fence/railing paths) without copying
/// mesh data.
#[derive(Clone, Debug)]
pub struct ReusableAsset {
    pub parts: Vec<ReusablePart>,
    /// Natural extent along local +X after unit/axis normalization (metres).
    pub span_x: f32,
}

#[derive(Component, Clone, Copy, Debug)]
pub struct Instance {
    pub level: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Meta {
    path: PathBuf,
    category: String,
    /// The time it belongs to, of [`ERAS`]; empty when unknown.
    era: String,
    tags: String,
    scale: f32,
    z_up: bool,
    scale_override: bool,
    z_up_override: bool,
    opening: Option<OpeningMeta>,
    /// Its name, where that is not the file's.
    label: Option<String>,
    /// Comes with TECTA, and is not in the user's catalog.
    bundled: bool,
    /// Where it goes unless the user says otherwise.
    mount: placement::PlacementMode,
    credit: String,
}
impl Meta {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            category: "General".into(),
            era: String::new(),
            tags: String::new(),
            scale: 1.,
            z_up: false,
            scale_override: false,
            z_up_override: false,
            opening: None,
            label: None,
            bundled: false,
            mount: default(),
            credit: String::new(),
        }
    }
    /// How it is put down: as set in Placement, or else its own way.
    /// Doors and windows TECTA comes with are drawn from the outer face of a
    /// wall, however thick it is; openings are measured from its middle.
    fn flush(&self, mut opening: OpeningMeta, thickness: f32) -> OpeningMeta {
        if self.bundled {
            opening.anchor.z += thickness * 0.5;
        }
        opening
    }

    fn mode(&self, settings: &PlacementSettings) -> placement::PlacementMode {
        if settings.mode == default() {
            self.mount
        } else {
            settings.mode
        }
    }
    fn apply_detected(&mut self, unit_scale: Option<f32>, z_up: Option<bool>) -> bool {
        let mut changed = false;
        if !self.scale_override
            && let Some(scale) = unit_scale
            && scale.is_finite()
            && scale > 0.
            && (self.scale - scale).abs() > 1e-7
        {
            self.scale = scale;
            changed = true;
        }
        if !self.z_up_override
            && let Some(z) = z_up
            && self.z_up != z
        {
            self.z_up = z;
            changed = true;
        }
        changed
    }
    fn name(&self) -> String {
        if let Some(label) = &self.label {
            return label.clone();
        }
        self.path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
    fn matches(&self, query: &str) -> bool {
        let text = format!(
            "{} {} {} {}",
            self.name(),
            self.category,
            self.era,
            self.tags
        )
        .to_lowercase();
        query
            .to_lowercase()
            .split_whitespace()
            .all(|word| text.contains(word))
    }
    fn encode(&self) -> String {
        let opening = self
            .opening
            .as_ref()
            .map(OpeningMeta::encode)
            .unwrap_or_default();
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            self.path.display(),
            self.scale,
            self.z_up,
            self.category.replace(['\t', '\n', '\r'], " "),
            self.tags.replace(['\t', '\n', '\r'], " "),
            self.scale_override,
            self.z_up_override,
            opening,
        )
    }
    fn decode(line: &str) -> Option<Self> {
        let mut f = line.split('\t');
        let path = PathBuf::from(f.next()?);
        let scale = f.next()?.parse::<f32>().ok()?;
        if !scale.is_finite() || scale <= 0. || path.as_os_str().is_empty() {
            return None;
        }
        let z_up = f.next()?.parse().ok()?;
        let category = f.next()?.into();
        let tags = f.next()?.into();
        let scale_override = match f.next() {
            Some(v) => v.parse().ok()?,
            None => true,
        };
        let z_up_override = match f.next() {
            Some(v) => v.parse().ok()?,
            None => true,
        };
        let opening = match f.next() {
            Some(v) if !v.is_empty() => Some(OpeningMeta::decode(v)?),
            _ => None,
        };
        Some(Self {
            path,
            scale,
            z_up,
            category,
            era: String::new(),
            tags,
            scale_override,
            z_up_override,
            opening,
            label: None,
            bundled: false,
            mount: default(),
            credit: String::new(),
        })
    }
    fn transform(&self, translation: Vec3) -> Transform {
        Transform {
            translation,
            scale: Vec3::splat(self.scale),
            rotation: if self.z_up {
                Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)
            } else {
                Quat::IDENTITY
            },
        }
    }
}
/// Drawn with the import, given to egui when it is first shown.
enum Thumbnail {
    Drawn(preview::Picture),
    Shown(egui::TextureHandle),
}
impl Thumbnail {
    fn texture(&mut self, ctx: &egui::Context) -> egui::TextureId {
        if let Self::Drawn(picture) = self {
            let picture = std::mem::take(picture);
            *self = Self::Shown(ctx.load_texture("asset", picture, egui::TextureOptions::LINEAR));
        }
        match self {
            Self::Shown(texture) => texture.id(),
            Self::Drawn(_) => unreachable!("just shown"),
        }
    }
}
struct Prototype {
    nodes: Vec<import::Node>,
    parts: Vec<(Handle<Mesh>, Handle<StandardMaterial>)>,
    preview: Thumbnail,
    warnings: Vec<String>,
    /// Natural X extent after meta scale/axis normalization (metres).
    span_x: f32,
    /// Normalized local bounds `(min, max)` in metres after `meta.transform(0)`.
    bounds_min: Vec3,
    bounds_max: Vec3,
}
impl Prototype {
    fn reusable(&self, meta: &Meta) -> ReusableAsset {
        let root = meta.transform(Vec3::ZERO).to_matrix();
        let mut matrices: Vec<Mat4> = Vec::with_capacity(self.nodes.len());
        let mut parts = Vec::new();
        for node in &self.nodes {
            let matrix = node.parent.map_or(root, |i| matrices[i]) * node.transform.to_matrix();
            matrices.push(matrix);
            if let Some(i) = node.part {
                parts.push(ReusablePart {
                    transform: Transform::from_matrix(matrix),
                    mesh: self.parts[i].0.clone(),
                    material: self.parts[i].1.clone(),
                });
            }
        }
        ReusableAsset {
            parts,
            span_x: self.span_x.max(0.05),
        }
    }

    #[cfg(test)]
    fn snapshots(
        &self,
        meta: &Meta,
        ids: &mut ObjectIds,
        point: Vec3,
        level: u64,
    ) -> Vec<ObjectSnapshot> {
        let root = ids.next();
        let mut objects = vec![ObjectSnapshot {
            id: root,
            name: Some(Name::new(meta.name())),
            transform: meta.transform(point),
            instance: Some(Instance { level }),
            ..default()
        }];
        for node in &self.nodes {
            let parent = objects[node.parent.map_or(0, |i| i + 1)].id;
            let mut item = ObjectSnapshot {
                id: ids.next(),
                parent: Some(parent),
                name: Some(Name::new(node.name.clone())),
                transform: node.transform,
                ..default()
            };
            if let Some(i) = node.part {
                item.mesh = Some(self.parts[i].0.clone());
                item.material = Some(self.parts[i].1.clone());
            }
            objects.push(item);
        }
        objects
    }

    fn placed_snapshots(
        &self,
        meta: &Meta,
        ids: &mut ObjectIds,
        aligned: Transform,
        placement: Placement,
        level: u64,
    ) -> Vec<ObjectSnapshot> {
        let root = ids.next();
        let meta_root = meta.transform(Vec3::ZERO);
        let mut objects = vec![ObjectSnapshot {
            id: root,
            name: Some(Name::new(meta.name())),
            transform: aligned,
            instance: Some(Instance { level }),
            placement: Some(placement),
            ..default()
        }];
        for node in &self.nodes {
            let parent = objects[node.parent.map_or(0, |i| i + 1)].id;
            let transform = if node.parent.is_none() {
                meta_root.mul_transform(node.transform)
            } else {
                node.transform
            };
            let mut item = ObjectSnapshot {
                id: ids.next(),
                parent: Some(parent),
                name: Some(Name::new(node.name.clone())),
                transform,
                ..default()
            };
            if let Some(i) = node.part {
                item.mesh = Some(self.parts[i].0.clone());
                item.material = Some(self.parts[i].1.clone());
            }
            objects.push(item);
        }
        objects
    }

    #[allow(clippy::too_many_arguments)]
    fn fixture_snapshots(
        &self,
        meta: &Meta,
        opening: OpeningMeta,
        ids: &mut ObjectIds,
        host: crate::scene::ObjectId,
        level: u64,
        at: f32,
        front: Face,
    ) -> Vec<ObjectSnapshot> {
        let root = ids.next();
        let asset_root = ids.next();
        let mut objects = vec![
            ObjectSnapshot {
                id: root,
                name: Some(Name::new(meta.name())),
                transform: Transform::default(),
                fixture: Some(WallFixture::from_meta(host, level, at, front, opening)),
                ..default()
            },
            ObjectSnapshot {
                id: asset_root,
                parent: Some(root),
                name: Some(Name::new("Asset")),
                transform: meta.transform(Vec3::ZERO),
                ..default()
            },
        ];
        for node in &self.nodes {
            let parent = objects[node.parent.map_or(1, |i| i + 2)].id;
            let mut item = ObjectSnapshot {
                id: ids.next(),
                parent: Some(parent),
                name: Some(Name::new(node.name.clone())),
                transform: node.transform,
                ..default()
            };
            if let Some(i) = node.part {
                item.mesh = Some(self.parts[i].0.clone());
                item.material = Some(self.parts[i].1.clone());
            }
            objects.push(item);
        }
        objects
    }
}
/// Side of a stored thumbnail, in pixels.
const PICTURE: usize = 160;

/// A shaded picture of the model with its own materials.
fn thumbnail(model: &import::Model, meta: &Meta) -> preview::Picture {
    let textures: Vec<Option<preview::Texture>> = model
        .images
        .iter()
        .enumerate()
        .map(|(i, image)| {
            model
                .materials
                .iter()
                .any(|m| m.base_color == Some(i))
                .then(|| preview::Texture::new(image, 256))
                .flatten()
        })
        .collect();
    let root = meta.transform(Vec3::ZERO).to_matrix();
    let mut matrices: Vec<Mat4> = Vec::with_capacity(model.nodes.len());
    let mut pieces = Vec::new();
    for node in &model.nodes {
        let matrix = node.parent.map_or(root, |i| matrices[i]) * node.transform.to_matrix();
        matrices.push(matrix);
        let Some(part) = node.part.map(|i| &model.parts[i]) else {
            continue;
        };
        let look =
            model
                .materials
                .get(part.material)
                .map_or_else(preview::Look::default, |imported| {
                    let m = &imported.material;
                    let color = m.base_color.to_linear();
                    let clear = !matches!(m.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_));
                    preview::Look {
                        color: Vec3::new(color.red, color.green, color.blue),
                        roughness: m.perceptual_roughness,
                        metallic: m.metallic,
                        glow: Vec3::new(m.emissive.red, m.emissive.green, m.emissive.blue)
                            .min(Vec3::splat(4.0)),
                        opacity: if clear { color.alpha } else { 1.0 },
                        color_map: imported.base_color.and_then(|i| textures[i].as_ref()),
                        normal_map: None,
                    }
                });
        let turn = Mat3::from_mat4(matrix).inverse().transpose();
        let mesh = &part.mesh;
        let corner = |i: u32| {
            let i = i as usize;
            preview::Corner {
                position: matrix.transform_point3(mesh.positions[i].into()),
                normal: mesh
                    .normals
                    .get(i)
                    .map_or(Vec3::ZERO, |n| (turn * Vec3::from(*n)).normalize_or_zero()),
                uv: mesh.uvs.get(i).map_or(Vec2::ZERO, |uv| Vec2::from(*uv)),
            }
        };
        let triangles = mesh.indices.as_chunks::<3>().0;
        // Glass last, over what is behind it.
        let piece = preview::Piece {
            look,
            triangles: triangles.iter().map(|t| t.map(corner)).collect(),
        };
        if piece.look.opacity < 1.0 {
            pieces.push(piece);
        } else {
            pieces.insert(0, piece);
        }
    }
    preview::model(PICTURE, &pieces)
}
fn model_bounds(model: &import::Model, meta: &Meta) -> (Vec3, Vec3, f32) {
    let root = meta.transform(Vec3::ZERO).to_matrix();
    let mut matrices: Vec<Mat4> = Vec::with_capacity(model.nodes.len());
    let (mut min, mut max) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    for node in &model.nodes {
        let matrix = node.parent.map_or(root, |i| matrices[i]) * node.transform.to_matrix();
        matrices.push(matrix);
        let Some(i) = node.part else { continue };
        for p in &model.parts[i].mesh.positions {
            let v = matrix.transform_point3(Vec3::from(*p));
            if v.is_finite() {
                min = min.min(v);
                max = max.max(v);
            }
        }
    }
    if min.is_finite() && max.is_finite() && (max - min).length_squared() > 1e-8 {
        let span_x = if max.x > min.x + 1e-4 {
            max.x - min.x
        } else {
            1.0
        };
        (min, max, span_x)
    } else {
        (
            Vec3::new(-0.25, 0.0, -0.25),
            Vec3::new(0.25, 0.5, 0.25),
            1.0,
        )
    }
}
type Job = Task<Result<(import::Model, preview::Picture, Vec3, Vec3, f32), String>>;
enum Status {
    Waiting,
    Loading(Job),
    Ready(Prototype),
    Failed(String),
}
struct Entry {
    meta: Meta,
    status: Status,
    /// The picture that comes with it, read when it is first seen.
    picture: Option<Thumbnail>,
}
impl Entry {
    fn new(meta: Meta) -> Self {
        Self {
            meta,
            status: Status::Waiting,
            picture: None,
        }
    }

    /// The picture that comes with it, shown until the model is read.
    fn picture(&mut self) -> Option<&mut Thumbnail> {
        if !self.meta.bundled {
            return None;
        }
        Some(self.picture.get_or_insert_with(|| {
            let bytes = fs::read(self.meta.path.with_extension("png")).unwrap_or_default();
            let image = Image::from_buffer(
                &bytes,
                bevy::image::ImageType::Extension("png"),
                bevy::image::CompressedImageFormats::NONE,
                true,
                default(),
                default(),
            );
            let picture = image.ok().and_then(|image| {
                let size = [image.width() as usize, image.height() as usize];
                let data = image.data.filter(|d| d.len() == size[0] * size[1] * 4)?;
                Some(egui::ColorImage::from_rgba_unmultiplied(size, &data))
            });
            Thumbnail::Drawn(picture.unwrap_or_default())
        }))
    }
}
/// What TECTA comes with.
#[derive(Clone, Copy, PartialEq)]
enum Make {
    /// Stands in a wall, in an opening of its own.
    Window(Design),
    /// Goes on what is built.
    Ornament(OrnamentKind),
}
impl Make {
    fn all() -> impl Iterator<Item = Self> {
        // Tracery stands in a wall now.
        let ornaments = OrnamentKind::ALL
            .into_iter()
            .filter(|k| *k != OrnamentKind::Window);
        Design::all()
            .into_iter()
            .map(Self::Window)
            .chain(ornaments.map(Self::Ornament))
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Window(d) => d.label(),
            Self::Ornament(k) => k.label(),
        }
    }

    fn category(&self) -> &'static str {
        match self {
            Self::Window(_) => WINDOWS,
            Self::Ornament(_) => ORNAMENTS,
        }
    }

    fn era(&self) -> &'static str {
        match self {
            Self::Window(_) => ERAS[1].0,
            Self::Ornament(_) => ERAS[0].0,
        }
    }

    fn picture(&self, side: usize) -> preview::Picture {
        match self {
            Self::Window(d) => d.picture(side),
            Self::Ornament(k) => k.part().picture(side),
        }
    }

    fn matches(&self, words: &str) -> bool {
        let own = format!("{} {} {}", self.label(), self.category(), self.era()).to_lowercase();
        words.split_whitespace().all(|w| own.contains(w))
    }
}
/// One of them with its picture, drawn when the library is first open.
struct BuiltIn {
    make: Make,
    drawing: Option<Task<preview::Picture>>,
    preview: Option<Thumbnail>,
}
/// What a tile holds: a place in the entries or the built-in designs.
#[derive(Clone, Copy, PartialEq)]
enum Held {
    Entry(usize),
    Design(usize),
}
/// The categories of what TECTA comes with.
const WINDOWS: &str = "Windows";
const ORNAMENTS: &str = "Ornaments";
/// The times assets belong to, and what each means.
const ERAS: [(&str, &str); 3] = [
    (
        "Medieval",
        "Castles, churches and timber houses, up to about 1500",
    ),
    (
        "Classic",
        "Town houses, shops and stations, about 1700 to 1930",
    ),
    ("Modern", "Buildings of today"),
];

#[derive(Resource, Default)]
pub struct Library {
    pub open: bool,
    designs: Vec<BuiltIn>,
    /// The design whose details are shown.
    design: Option<usize>,
    targets: Vec<(egui::Rect, Held)>,
    search: String,
    entries: Vec<Entry>,
    notice: String,
    ready_generation: u64,
    requested: Vec<PathBuf>,
    /// The entry whose details are shown.
    selected: Option<PathBuf>,
    /// The chosen category; empty for all.
    category: String,
    /// The chosen time; empty for any.
    era: String,
    tile: TileSize,
    window: Option<crate::dialog::Pending>,
}
/// Side of a library tile, in points.
pub(crate) struct TileSize(pub f32);
impl Default for TileSize {
    fn default() -> Self {
        Self(96.0)
    }
}
impl TileSize {
    /// The tile width that fills `width` with whole columns, and how many.
    pub(crate) fn fit(&self, width: f32, gap: f32) -> (f32, usize) {
        let columns = (((width + gap) / (self.0 + gap)).floor() as usize).max(1);
        (
            ((width + gap) / columns as f32 - gap).floor().max(32.0),
            columns,
        )
    }

    pub(crate) fn slider(&mut self, ui: &mut egui::Ui) {
        crate::workspace::chrome::size_slider(ui, &mut self.0, 64.0..=180.0, "Thumbnail size")
            .on_hover_text("Thumbnail size");
    }
}
fn catalog() -> PathBuf {
    // Tests never touch the user's saved catalog.
    #[cfg(test)]
    return std::env::temp_dir()
        .join(format!("tecta-test-{}", std::process::id()))
        .join("library.tsv");
    #[allow(unreachable_code)]
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("TECTA")
        .join("library.tsv")
}
impl Library {
    pub(crate) fn project_sources(&self) -> impl Iterator<Item = (AssetId<Mesh>, PathBuf)> + '_ {
        self.entries
            .iter()
            .filter_map(|entry| match &entry.status {
                Status::Ready(model) => Some(
                    model
                        .parts
                        .iter()
                        .map(move |(mesh, _)| (mesh.id(), entry.meta.path.clone())),
                ),
                _ => None,
            })
            .flatten()
    }

    pub(crate) fn project_units(&self, path: &Path) -> Option<(f32, bool)> {
        self.entries
            .iter()
            .find(|e| e.meta.path == path)
            .map(|e| (e.meta.scale, e.meta.z_up))
    }

    pub(crate) fn register_project_asset(&mut self, path: &Path, scale: f32, z_up: bool) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.meta.path == path)
        {
            if matches!(entry.status, Status::Failed(_)) && path.is_file() {
                entry.status = Status::Waiting;
            }
        } else {
            let mut meta = Meta::new(path.to_owned());
            meta.scale = scale;
            meta.z_up = z_up;
            meta.scale_override = true;
            meta.z_up_override = true;
            self.entries.push(Entry::new(meta));
        }
        self.request_load(path);
    }

    pub fn ready_generation(&self) -> u64 {
        self.ready_generation
    }

    /// Catalog entries that are either ready or registered, as `(path, label, ready)`.
    pub fn catalog_entries(&self) -> Vec<(PathBuf, String, bool)> {
        self.entries
            .iter()
            .map(|e| {
                (
                    e.meta.path.clone(),
                    e.meta.name(),
                    matches!(e.status, Status::Ready(_)),
                )
            })
            .collect()
    }

    /// Ask `Library` to load a registered path even while the Asset Library drawer is closed.
    pub fn request_load(&mut self, path: &Path) {
        if self
            .entries
            .iter()
            .any(|e| e.meta.path == path && matches!(e.status, Status::Waiting))
            && !self.requested.iter().any(|p| p == path)
        {
            self.requested.push(path.to_path_buf());
        }
    }

    /// Shared mesh/material handles for a ready catalog entry, without copying meshes.
    pub fn reusable(&self, path: &Path) -> Option<ReusableAsset> {
        let entry = self.entries.iter().find(|e| e.meta.path == path)?;
        match &entry.status {
            Status::Ready(proto) => Some(proto.reusable(&entry.meta)),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn insert_ready_for_test(
        &mut self,
        path: PathBuf,
        mesh: Handle<Mesh>,
        material: Handle<StandardMaterial>,
        span_x: f32,
    ) {
        let proto = Prototype {
            nodes: vec![import::Node {
                name: "Piece".into(),
                parent: None,
                transform: Transform::IDENTITY,
                part: Some(0),
            }],
            parts: vec![(mesh, material)],
            preview: Thumbnail::Drawn(default()),
            warnings: vec![],
            span_x,
            bounds_min: Vec3::new(-span_x * 0.5, 0.0, -0.25),
            bounds_max: Vec3::new(span_x * 0.5, 1.0, 0.25),
        };
        if let Some(entry) = self.entries.iter_mut().find(|e| e.meta.path == path) {
            entry.status = Status::Ready(proto);
        } else {
            let mut entry = Entry::new(Meta::new(path));
            entry.status = Status::Ready(proto);
            self.entries.push(entry);
        }
        self.ready_generation = self.ready_generation.wrapping_add(1);
    }

    fn register(&mut self, path: PathBuf) {
        if self.entries.iter().any(|e| e.meta.path == path) {
            self.notice = "Already registered.".into();
            return;
        }
        self.entries.push(Entry::new(Meta::new(path)));
        self.search.clear();
        self.notice.clear();
    }
    fn save(&mut self) {
        let path = catalog();
        let data: String = self
            .entries
            .iter()
            .filter(|e| !e.meta.bundled)
            .map(|e| e.meta.encode())
            .collect();
        if let Err(e) =
            fs::create_dir_all(path.parent().unwrap()).and_then(|_| fs::write(&path, data))
        {
            self.notice = format!("Catalog save failed: {e}");
        }
    }
}
pub struct LibraryPlugin;
impl Plugin for LibraryPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Library>()
            .init_resource::<bundled::KnownImages>()
            .add_systems(Update, bundled::arrive)
            .add_systems(Startup, restore)
            .add_systems(
                Update,
                (imports, place.before(crate::ornament::carry)).chain(),
            )
            .add_systems(
                EguiPrimaryContextPass,
                panel.after(crate::workspace::WorkspacePass),
            );
    }
}
fn restore(mut lib: ResMut<Library>) {
    lib.designs = Make::all()
        .map(|make| BuiltIn {
            make,
            drawing: None,
            preview: None,
        })
        .collect();
    lib.entries = bundled::all().into_iter().map(Entry::new).collect();
    if let Ok(text) = fs::read_to_string(catalog()) {
        // Projects dropped on TECTA once were taken for models.
        let models = |m: &Meta| !crate::project::is_project(&m.path);
        for meta in text.lines().filter_map(Meta::decode).filter(models) {
            lib.entries.push(Entry::new(meta));
        }
    }
}
fn imports(
    mut lib: ResMut<Library>,
    mut files: MessageReader<FileDragAndDrop>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut known: ResMut<bundled::KnownImages>,
    mut cache: ResMut<crate::materials::MaterialCache>,
) {
    for event in files.read() {
        if let FileDragAndDrop::DroppedFile { path_buf, .. } = event
            // Those open instead.
            && !crate::project::is_project(path_buf)
        {
            lib.open = true;
            lib.register(path_buf.clone());
            lib.save();
        }
    }
    if lib.open {
        for b in lib.designs.iter_mut().filter(|b| b.preview.is_none()) {
            let make = b.make;
            let task = b.drawing.get_or_insert_with(|| {
                AsyncComputeTaskPool::get().spawn(async move { make.picture(PICTURE) })
            });
            if let Some(picture) = block_on(future::poll_once(task)) {
                b.preview = Some(Thumbnail::Drawn(picture));
                b.drawing = None;
            }
        }
    }
    let has_loading = lib
        .entries
        .iter()
        .any(|e| matches!(e.status, Status::Loading(_)));
    if !lib.open && !has_loading && lib.requested.is_empty() {
        return;
    }
    let mut busy = false;
    let mut save_catalog = false;
    let mut any_ready = false;
    for e in &mut lib.entries {
        if let Status::Loading(task) = &mut e.status {
            busy = true;
            if let Some(result) = block_on(future::poll_once(task)) {
                e.status = match result {
                    Err(message) => Status::Failed(message),
                    Ok((model, preview, bounds_min, bounds_max, span_x)) => {
                        save_catalog |= e.meta.apply_detected(model.unit_scale, model.z_up);
                        let textures: Vec<_> = model
                            .images
                            .into_iter()
                            .enumerate()
                            .map(|(i, image)| {
                                let image = images.add(image);
                                known.note(&image, &e.meta.path, i);
                                image
                            })
                            .collect();
                        let mut has_normal = Vec::with_capacity(model.materials.len());
                        let mats: Vec<_> = model
                            .materials
                            .into_iter()
                            .map(|mut imported| {
                                if let Some(texture) = imported.builtin {
                                    has_normal.push(true);
                                    return known.dress(
                                        imported.material,
                                        texture,
                                        &mut cache,
                                        &mut images,
                                        &mut materials,
                                    );
                                }
                                has_normal.push(imported.normal.is_some());
                                imported.material.base_color_texture =
                                    imported.base_color.map(|i| textures[i].clone());
                                imported.material.normal_map_texture =
                                    imported.normal.map(|i| textures[i].clone());
                                imported.material.metallic_roughness_texture =
                                    imported.metallic_roughness.map(|i| textures[i].clone());
                                imported.material.occlusion_texture =
                                    imported.occlusion.map(|i| textures[i].clone());
                                imported.material.emissive_texture =
                                    imported.emissive.map(|i| textures[i].clone());
                                materials.add(imported.material)
                            })
                            .collect();
                        let parts = model
                            .parts
                            .into_iter()
                            .map(|part| {
                                let mut mesh = build_mesh(part.mesh);
                                if let Some(tangents) = part.tangents {
                                    mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
                                } else if has_normal[part.material] {
                                    let _ = mesh.generate_tangents();
                                }
                                (meshes.add(mesh), mats[part.material].clone())
                            })
                            .collect();
                        any_ready = true;
                        Status::Ready(Prototype {
                            nodes: model.nodes,
                            parts,
                            preview: Thumbnail::Drawn(preview),
                            warnings: model.warnings,
                            span_x,
                            bounds_min,
                            bounds_max,
                        })
                    }
                };
            }
        }
    }
    if any_ready {
        lib.ready_generation = lib.ready_generation.wrapping_add(1);
    }
    if save_catalog {
        lib.save();
    }
    if !busy {
        let next_idx = if !lib.requested.is_empty() {
            let mut found = None;
            while let Some(req) = lib.requested.pop() {
                if let Some(i) = lib
                    .entries
                    .iter()
                    .position(|e| e.meta.path == req && matches!(e.status, Status::Waiting))
                {
                    found = Some(i);
                    break;
                }
            }
            found
        } else if lib.open {
            lib.entries
                .iter()
                .position(|e| !e.meta.bundled && matches!(e.status, Status::Waiting))
        } else {
            None
        };
        if let Some(i) = next_idx {
            let meta = lib.entries[i].meta.clone();
            lib.entries[i].status =
                Status::Loading(AsyncComputeTaskPool::get().spawn(async move {
                    std::panic::catch_unwind(|| {
                        let mut model = import::load(&meta.path)?;
                        let mut effective = meta;
                        effective.apply_detected(model.unit_scale, model.z_up);
                        let preview = thumbnail(&model, &effective);
                        let (bounds_min, bounds_max, span_x) = model_bounds(&model, &effective);
                        model.add_picture_copies();
                        Ok((model, preview, bounds_min, bounds_max, span_x))
                    })
                    .unwrap_or_else(|_| Err("Invalid model data.".to_owned()))
                }));
        }
    }
}
/// The entries as pictures in columns. Records where each can be dragged
/// from.
fn grid(ui: &mut egui::Ui, lib: &mut Library, floor: &str, height: f32) {
    use crate::workspace::chrome;
    let words = lib.search.to_lowercase();
    let made = lib.designs.iter().enumerate().filter(|(_, b)| {
        (lib.category.is_empty() || lib.category == b.make.category())
            && (lib.era.is_empty() || lib.era == b.make.era())
            && b.make.matches(&words)
    });
    let mut shown: Vec<Held> = made.map(|(i, _)| Held::Design(i)).collect();
    shown.extend(
        lib.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.meta.matches(&lib.search)
                    && (lib.category.is_empty() || e.meta.category == lib.category)
                    && (lib.era.is_empty() || e.meta.era == lib.era)
            })
            .map(|(i, _)| Held::Entry(i)),
    );
    if shown.is_empty() {
        ui.weak("Nothing matches.");
        return;
    }
    ui.weak(format!("Drag into the scene, onto {floor}"));
    const GAP: f32 = 8.0;
    const NAME: f32 = 18.0;
    egui::ScrollArea::vertical()
        .id_salt("asset_grid")
        .auto_shrink([false, true])
        .max_height(height)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
            let (tile, columns) = lib.tile.fit(ui.available_width() - 4.0, GAP);
            for row in shown.chunks(columns) {
                ui.horizontal(|ui| {
                    for &held in row {
                        let (rect, response) = ui.allocate_exact_size(
                            egui::vec2(tile, tile + NAME),
                            egui::Sense::click_and_drag(),
                        );
                        let i = match held {
                            Held::Entry(i) => i,
                            Held::Design(i) => {
                                if response.clicked() {
                                    (lib.design, lib.selected) = (Some(i), None);
                                }
                                if !ui.is_rect_visible(rect) {
                                    continue;
                                }
                                let made = &mut lib.designs[i];
                                let picture =
                                    egui::Rect::from_min_size(rect.min, egui::Vec2::splat(tile));
                                let state = chrome::Tile {
                                    selected: lib.design == Some(i),
                                    hovered: response.hovered(),
                                };
                                let label = made.make.label();
                                let place = match made.make {
                                    Make::Window(_) => "a wall",
                                    Make::Ornament(kind) => kind.place(),
                                };
                                chrome::tile(ui.painter(), rect, picture, label, state);
                                if let Some(preview) = &mut made.preview {
                                    egui::Image::new((
                                        preview.texture(ui.ctx()),
                                        egui::Vec2::splat(tile),
                                    ))
                                    .paint_at(ui, picture.shrink(4.0));
                                }
                                lib.targets.push((rect.intersect(ui.clip_rect()), held));
                                if response.dragged() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                                    // R turns it now, instead of writing.
                                    ui.memory_mut(|m| {
                                        if let Some(field) = m.focused() {
                                            m.surrender_focus(field);
                                        }
                                    });
                                }
                                response.on_hover_text(format!("{label}\nDrag it onto {place}"));
                                continue;
                            }
                        };
                        let entry = &mut lib.entries[i];
                        // Read ahead of the drag it may become.
                        if entry.meta.bundled
                            && response.hovered()
                            && matches!(entry.status, Status::Waiting)
                            && !lib.requested.contains(&entry.meta.path)
                        {
                            lib.requested.push(entry.meta.path.clone());
                        }
                        if response.clicked() {
                            lib.design = None;
                            lib.selected = Some(entry.meta.path.clone());
                        }
                        if !ui.is_rect_visible(rect) {
                            continue;
                        }
                        let picture = egui::Rect::from_min_size(rect.min, egui::Vec2::splat(tile));
                        let state = chrome::Tile {
                            selected: lib.selected.as_ref() == Some(&entry.meta.path),
                            hovered: response.hovered(),
                        };
                        chrome::tile(ui.painter(), rect, picture, &entry.meta.name(), state);
                        let failed = matches!(entry.status, Status::Failed(_));
                        if let Some(own) = entry.picture().filter(|_| !failed) {
                            egui::Image::new((own.texture(ui.ctx()), egui::Vec2::splat(tile)))
                                .paint_at(ui, picture.shrink(4.0));
                            lib.targets.push((rect.intersect(ui.clip_rect()), held));
                            if response.dragged() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                            }
                            let how = if entry.meta.opening.is_some() {
                                "Drag it onto a wall; it cuts its own opening"
                            } else if entry.meta.mount == placement::PlacementMode::Wall {
                                "Drag it onto a wall"
                            } else {
                                "Drag it into the scene"
                            };
                            response.on_hover_text(format!("{}\n{how}", entry.meta.name()));
                            continue;
                        }
                        match &mut entry.status {
                            Status::Ready(model) => {
                                egui::Image::new((
                                    model.preview.texture(ui.ctx()),
                                    egui::Vec2::splat(tile),
                                ))
                                .paint_at(ui, picture.shrink(4.0));
                                lib.targets.push((rect.intersect(ui.clip_rect()), held));
                                if response.dragged() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                                }
                            }
                            Status::Failed(_) => {
                                ui.painter().text(
                                    picture.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "!",
                                    egui::FontId::proportional(28.0),
                                    egui::Color32::from_rgb(245, 130, 120),
                                );
                            }
                            _ => {
                                egui::Spinner::new().paint_at(
                                    ui,
                                    egui::Rect::from_center_size(
                                        picture.center(),
                                        egui::Vec2::splat(20.0),
                                    ),
                                );
                            }
                        }
                        let tip = match &entry.status {
                            Status::Failed(e) => format!("{}\n{e}", entry.meta.name()),
                            _ if entry.meta.tags.is_empty() => entry.meta.name(),
                            _ => format!("{}\n{}", entry.meta.name(), entry.meta.tags),
                        };
                        response.on_hover_text(tip);
                    }
                });
            }
        });
}

/// What the library knows about an entry and the file does not say.
fn properties(ui: &mut egui::Ui, entry: &mut Entry, save: &mut bool) {
    ui.label("Category");
    *save |= ui
        .add(
            egui::TextEdit::singleline(&mut entry.meta.category)
                .margin(egui::Margin::symmetric(8, 5)),
        )
        .lost_focus();
    ui.label("Tags");
    *save |= ui
        .add(egui::TextEdit::singleline(&mut entry.meta.tags).margin(egui::Margin::symmetric(8, 5)))
        .lost_focus();
    ui.horizontal(|ui| {
        ui.label("Metres per unit");
        if ui
            .add(
                egui::DragValue::new(&mut entry.meta.scale)
                    .range(0.000001..=1000.)
                    .speed(0.001),
            )
            .changed()
        {
            entry.meta.scale_override = true;
            *save = true;
        }
        if crate::workspace::chrome::checkbox(ui, &mut entry.meta.z_up, "Z up").changed() {
            entry.meta.z_up_override = true;
            entry.status = Status::Waiting;
            *save = true;
        }
        if (entry.meta.scale_override || entry.meta.z_up_override)
            && ui
                .button("Auto")
                .on_hover_text("Use the units and the up direction in the file")
                .clicked()
        {
            entry.meta.scale = 1.;
            entry.meta.z_up = false;
            entry.meta.scale_override = false;
            entry.meta.z_up_override = false;
            entry.status = Status::Waiting;
            *save = true;
        }
    });
    let mut has_opening = entry.meta.opening.is_some();
    if crate::workspace::chrome::checkbox(ui, &mut has_opening, "Wall opening (window / door)")
        .changed()
    {
        entry.meta.opening = has_opening.then(OpeningMeta::default);
        *save = true;
    }
    if let Some(opening) = &mut entry.meta.opening {
        ui.horizontal(|ui| {
            for kind in FixtureKind::ALL {
                if ui
                    .selectable_label(opening.kind == kind, kind.label())
                    .clicked()
                    && opening.kind != kind
                {
                    opening.kind = kind;
                    if kind == FixtureKind::Door {
                        opening.sill = 0.0;
                    }
                    *save = true;
                }
            }
        });
        for (label, value, range) in [
            ("Opening width", &mut opening.width, 0.2..=20.0),
            ("Opening height", &mut opening.height, 0.2..=20.0),
            ("Sill", &mut opening.sill, 0.0..=20.0),
            ("Depth (0=wall)", &mut opening.depth, 0.0..=2.0),
        ] {
            ui.horizontal(|ui| {
                ui.label(label);
                if ui
                    .add(
                        egui::DragValue::new(value)
                            .range(range)
                            .speed(0.02)
                            .suffix(" m"),
                    )
                    .changed()
                {
                    *save = true;
                }
            });
        }
        ui.horizontal(|ui| {
            ui.label("Shift");
            for c in [
                &mut opening.anchor.x,
                &mut opening.anchor.y,
                &mut opening.anchor.z,
            ] {
                if ui
                    .add(
                        egui::DragValue::new(c)
                            .range(-5.0..=5.0)
                            .speed(0.01)
                            .suffix(" m"),
                    )
                    .changed()
                {
                    *save = true;
                }
            }
        });
    }
}
#[allow(clippy::too_many_arguments)]
fn panel(
    mut ctx: EguiContexts,
    mut lib: ResMut<Library>,
    levels: Res<Levels>,
    capture: Res<crate::look::Capture>,
) -> Result {
    if !lib.open || capture.hiding() {
        return Ok(());
    }
    let lib = &mut *lib;
    lib.targets.clear();
    let egui_ctx = ctx.ctx_mut()?;
    let (mut save, mut remove) = (false, None);
    let start = lib
        .selected
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_owned)
        .unwrap_or_default();
    if let Some(files) = crate::dialog::take(&mut lib.window) {
        for file in files {
            lib.selected = Some(file.clone());
            lib.register(file);
            save = true;
        }
    }
    crate::workspace::docks::drawer(egui_ctx, "asset_library", false, |ui| {
        ui.horizontal(|ui| {
            if ui
                .button("+  Add models…")
                .on_hover_text("GLB, glTF, OBJ, FBX or USD. Files can also be dropped on TECTA")
                .clicked()
            {
                lib.window = crate::dialog::show(
                    crate::dialog::Kind::OpenMany,
                    "Add models to the library",
                    crate::dialog::MODELS,
                    &start,
                );
            }
        });
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut lib.search)
                    .margin(egui::Margin::symmetric(9, 6))
                    .hint_text("Search assets")
                    .desired_width((ui.available_width() - 112.0).max(80.0)),
            );
            lib.tile.slider(ui);
        });
        if !lib.notice.is_empty() {
            ui.label(&lib.notice);
        }
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut lib.era, String::new(), "Any time");
            for (era, about) in ERAS {
                ui.selectable_value(&mut lib.era, era.to_owned(), era)
                    .on_hover_text(about);
            }
        });
        let mut categories: Vec<String> = lib
            .entries
            .iter()
            .map(|e| e.meta.category.clone())
            .filter(|c| !c.is_empty())
            .chain(lib.designs.iter().map(|b| b.make.category().to_owned()))
            .collect();
        categories.sort();
        categories.dedup();
        if !categories.contains(&lib.category) {
            lib.category.clear();
        }
        if categories.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut lib.category, String::new(), "All");
                for c in categories {
                    ui.selectable_value(&mut lib.category, c.clone(), c);
                }
            });
        }
        ui.separator();
        // What is chosen shows below the pictures.
        let chosen = lib.selected.is_some() || lib.design.is_some();
        let height = ui.available_height() * if chosen { 0.62 } else { 1.0 } - 30.0;
        grid(ui, lib, &levels.current().name, height.max(120.0));
        egui::ScrollArea::vertical()
            .id_salt("asset_details")
            .show(ui, |ui| {
                if let Some(made) = lib.design.and_then(|i| lib.designs.get(i)) {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.strong(made.make.label());
                        if let Make::Window(design) = made.make {
                            let [w, h, _] = design.size();
                            ui.weak(format!("{w:.2} × {h:.2} m"));
                        }
                    });
                    ui.weak(match made.make {
                        Make::Window(_) => {
                            "Any size: panes, stones and mouldings are made anew for it.".to_owned()
                        }
                        Make::Ornament(kind) => {
                            format!("Goes on {}. Set its size once it is placed.", kind.place())
                        }
                    });
                }
                let chosen = lib.selected.clone();
                if let Some(i) = lib
                    .entries
                    .iter()
                    .position(|e| Some(&e.meta.path) == chosen.as_ref())
                {
                    ui.separator();
                    let entry = &mut lib.entries[i];
                    ui.horizontal(|ui| {
                        ui.strong(entry.meta.name())
                            .on_hover_text(entry.meta.path.display().to_string());
                        match &entry.status {
                            Status::Ready(m) => {
                                let size = m.bounds_max - m.bounds_min;
                                ui.weak(format!("{:.2} × {:.2} × {:.2} m", size.x, size.y, size.z))
                                    .on_hover_text("Width, height and depth");
                            }
                            Status::Failed(_) => {}
                            Status::Waiting if entry.meta.bundled => {}
                            _ => {
                                ui.spinner();
                            }
                        }
                    });
                    if !entry.meta.credit.is_empty() {
                        ui.weak(&entry.meta.credit);
                    }
                    match &entry.status {
                        Status::Ready(m) => {
                            for warning in &m.warnings {
                                ui.weak(format!("!  {warning}"));
                            }
                        }
                        Status::Failed(e) => {
                            ui.strong(format!("!  {e}"));
                        }
                        _ => {}
                    }
                    if entry.meta.bundled {
                        return;
                    }
                    ui.collapsing("Properties", |ui| {
                        properties(ui, entry, &mut save);
                    });
                    ui.horizontal(|ui| {
                        if ui.button("Reload").clicked() {
                            entry.status = Status::Waiting;
                        }
                        if ui
                            .button("Remove from library")
                            .on_hover_text("The file and what is placed in the scene stay")
                            .clicked()
                        {
                            remove = Some(i);
                        }
                    });
                }
            });
    });
    if let Some(i) = remove {
        lib.entries.remove(i);
        lib.targets.clear();
        save = true;
    }
    if save {
        lib.save();
    }
    Ok(())
}

/// Where on a wall a window or door held over it goes.
struct WallSpot {
    entity: Entity,
    id: crate::scene::ObjectId,
    at: f32,
    face: Face,
    /// Height of the pointer.
    up: f32,
    plane: (Vec3, Vec3),
}

// Sample press and release in event order, including fast drags that
// start and finish between two egui frames.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn place(
    mut lib: ResMut<Library>,
    mut events: MessageReader<bevy::window::WindowEvent>,
    mut pointer: Local<Option<Vec2>>,
    (mut dragging, mut early): (Local<Option<Held>>, Local<Option<Vec2>>),
    levels: Res<Levels>,
    mut ids: ResMut<ObjectIds>,
    mut commands: Commands,
    mut history: ResMut<History>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    window: Single<(Entity, &Window), With<PrimaryWindow>>,
    region: Res<ViewportRegion>,
    (snap, keys, placement_settings, mut placement_preview, mut ghosts, (mut holes, lock)): (
        Res<Snapping>,
        Res<ButtonInput<KeyCode>>,
        Res<PlacementSettings>,
        ResMut<PlacementPreview>,
        ResMut<Ghosts>,
        (ResMut<HolePreview>, Res<SillLock>),
    ),
    (selected, mut counter): (
        Query<Entity, With<crate::selection::Selected>>,
        ResMut<crate::selection::SelectionCounter>,
    ),
    (mut ray_cast, walls, face_meshes, scene_aabbs, scene_objs, parents): (
        MeshRayCast,
        Query<(Entity, &crate::scene::ObjectId, &Wall, &OpeningFrame)>,
        Query<&ChildOf, With<crate::materials::MaterialFaceMesh>>,
        Query<(Entity, &Aabb, &GlobalTransform), Without<Ground>>,
        Query<(), (With<crate::scene::ObjectId>, Without<Ground>)>,
        Query<&ChildOf>,
    ),
    (mut materials, mut carried, panels): (
        ResMut<crate::materials::MaterialLibrary>,
        ResMut<crate::ornament::Carried>,
        Res<crate::glass::GlassSurfaces>,
    ),
) {
    let (window_id, window) = *window;
    let mut buttons = crate::selection::pointer_buttons(window_id, &mut pointer, events.read());
    if !lib.open || !window.focused || keys.just_pressed(KeyCode::Escape) {
        if dragging.take().is_some() {
            placement_preview.active = false;
        }
        return;
    }
    // A model dropped before it was read goes down once it is.
    if let Some(Held::Entry(i)) = *dragging
        && let Some(e) = lib.entries.get(i)
        && matches!(e.status, Status::Waiting | Status::Loading(_))
        && buttons.press.is_none()
    {
        if let Some(p) = buttons.release {
            *early = Some(p);
        }
        let path = e.meta.path.clone();
        lib.request_load(&path);
        ghosts.say(Fit::Ready, "Loading…");
        return;
    }
    if buttons.press.is_some() {
        *early = None;
    } else if dragging.is_some() && early.is_some() {
        buttons.release = early.take();
    }
    if let Some(p) = buttons.press {
        *dragging = lib
            .targets
            .iter()
            .find(|(rect, _)| rect.contains(egui::pos2(p.x, p.y)))
            .map(|(_, i)| *i);
    }

    let level = levels.current();
    let (camera, view) = *camera;
    let is_scene = |e: Entity| {
        let owner = face_meshes.get(e).map_or(e, ChildOf::parent);
        scene_objs.contains(owner)
    };
    let is_wall_hit = |e: Entity| {
        let owner = face_meshes.get(e).map_or(e, ChildOf::parent);
        walls.contains(owner)
    };

    // Where on which wall a window or door held at `ray` goes.
    let on_wall = |ray: Ray3d, ray_cast: &mut MeshRayCast, holes: &HolePreview| {
        let owner = |e: Entity| face_meshes.get(e).map_or(e, ChildOf::parent);
        let is_wall = |e: Entity| walls.contains(owner(e));
        let settings = MeshRayCastSettings::default()
            .with_filter(&is_wall)
            .always_early_exit();
        let hit = ray_cast
            .cast_ray(ray, &settings)
            .first()
            .map(|(e, hit)| (owner(*e), hit.point, hit.distance));
        // Over the hole the preview cut there is no wall to hit.
        let hole = holes.hit(ray, |e| walls.get(e).ok().map(|w| w.3.clone()));
        let (entity, point, _) = match (hit, hole) {
            (Some(a), Some(b)) => {
                if a.2 < b.2 {
                    a
                } else {
                    b
                }
            }
            (a, b) => a.or(b)?,
        };
        let (_, id, wall, frame) = walls.get(entity).ok()?;
        let (face, t, up) = frame.locate(point)?;
        let mut at = t;
        if let Some(step) = snap.translate_step()
            && !snapping::bypass_held(&keys)
        {
            at = snapping::snap(at, step);
        }
        let at = at.clamp(0.05, (wall.length() - 0.05).max(0.05));
        Some(WallSpot {
            entity,
            id: *id,
            at,
            face,
            up,
            plane: (point, frame.frame.normal(face, t)),
        })
    };

    // Windows go where they are held, or at the height that is set. Doors
    // stand on the floor.
    let step = snap
        .translate_step()
        .filter(|_| !snapping::bypass_held(&keys));
    let raised = |frame: &OpeningFrame, spot: &WallSpot, fixture: &mut WallFixture| {
        if fixture.kind == FixtureKind::Window {
            fixture.sill = frame.sill_at(spot.up, fixture.height, step, *lock);
        }
    };

    // An ornament finds its own place.
    if let Some(Held::Design(i)) = *dragging
        && let Some(Make::Ornament(kind)) = lib.designs.get(i).map(|b| b.make)
    {
        let Some(cursor) = buttons.release.or_else(|| window.cursor_position()) else {
            return;
        };
        let over = region
            .0
            .is_some_and(|r| r.as_rect().contains(cursor * window.scale_factor()))
            && !panels.over_panel(cursor * window.scale_factor());
        if over {
            carried.0 = Some(crate::ornament::Carry {
                kind,
                pointer: cursor,
                dropped: buttons.release.is_some(),
            });
        }
        if buttons.release.is_some() {
            *dragging = None;
        }
        return;
    }

    // A design goes on a wall, and is made for it.
    if let Some(Held::Design(i)) = *dragging
        && let Some(Make::Window(design)) = lib.designs.get(i).map(|b| b.make)
    {
        let Some(cursor) = buttons.release.or_else(|| window.cursor_position()) else {
            return;
        };
        let over = region
            .0
            .is_some_and(|r| r.as_rect().contains(cursor * window.scale_factor()))
            && !panels.over_panel(cursor * window.scale_factor());
        let spot = camera
            .viewport_to_world(view, cursor)
            .ok()
            .filter(|_| over)
            .and_then(|ray| on_wall(ray, &mut ray_cast, &holes));
        let seat = spot.as_ref().and_then(|spot| {
            let (_, _, wall, frame) = walls.get(spot.entity).ok()?;
            let mut fixture =
                WallFixture::designed(spot.id, wall.level, spot.at, spot.face, design);
            raised(frame, spot, &mut fixture);
            let seat = fixtures::seat(frame, wall, &fixture);
            Some((spot, wall, frame, fixture, seat))
        });
        if buttons.release.is_none() {
            let Some((spot, wall, frame, fixture, seat)) = seat else {
                if over {
                    ghosts.say(Fit::Blocked, "Hold it over a wall");
                }
                return;
            };
            let (at, fit, words) = match seat {
                Ok(at) => {
                    holes.want = Some(Hole {
                        wall: spot.entity,
                        opening: fixture.as_opening(),
                        plane: spot.plane,
                    });
                    (at, Fit::Ready, design.label())
                }
                Err(why) => (
                    fixtures::loose_seat(&frame.frame, &fixture, spot.plane),
                    Fit::Blocked,
                    why.label(),
                ),
            };
            let size = Vec2::new(fixture.width, fixture.height);
            let depths = fixture.depths(wall);
            ghosts.show_made("placement", fit, &(design, depths), at, || {
                build_mesh(design.whole(size, depths))
            });
            ghosts.say(fit, words);
            return;
        }
        *dragging = None;
        if !over {
            return;
        }
        match seat {
            None => lib.notice = "Not placed: windows go on a wall".into(),
            Some((.., Err(why))) => lib.notice = format!("Not placed: {}", why.label()),
            Some((.., fixture, Ok(at))) => {
                ghosts.settle("placement");
                let (slots, mut changes) = materials.noting(|lib| joinery::materials(&design, lib));
                let id = ids.next();
                let new = ObjectSnapshot {
                    id,
                    name: Some(Name::new(format!("{} {}", design.label(), id.0))),
                    transform: at,
                    fixture: Some(fixture),
                    materials: Some(slots),
                    ..default()
                };
                for e in &selected {
                    commands.entity(e).remove::<crate::selection::Selected>();
                }
                let e = history::spawn_snapshot(
                    &mut commands,
                    &new,
                    &mut HashMap::new(),
                    &HashMap::new(),
                );
                commands.entity(e).insert(counter.next());
                changes.push(Change::Create(vec![new]));
                history.record(Transaction::new(format!("Add {}", design.label()), changes));
                lib.notice.clear();
            }
        }
        return;
    }

    // Live collision-aware preview while dragging a catalog asset over the viewport.
    if buttons.release.is_none()
        && let Some(Held::Entry(i)) = *dragging
        && let Some(Entry {
            meta,
            status: Status::Ready(model),
            ..
        }) = lib.entries.get(i)
    {
        placement_preview.active = false;
        if let Some(cursor) = window.cursor_position()
            && region
                .0
                .is_some_and(|r| r.as_rect().contains(cursor * window.scale_factor()))
            && !panels.over_panel(cursor * window.scale_factor())
            && let Ok(ray) = camera.viewport_to_world(view, cursor)
        {
            if let Some(opening) = meta.opening
                && let Some(spot) = on_wall(ray, &mut ray_cast, &holes)
                && let Ok((_, _, wall, frame)) = walls.get(spot.entity)
            {
                let opening = meta.flush(opening, frame.frame.thickness);
                let mut fixture =
                    WallFixture::from_meta(spot.id, wall.level, spot.at, spot.face, opening);
                raised(frame, &spot, &mut fixture);
                let (at, fit, words) = match fixtures::seat(frame, wall, &fixture) {
                    Ok(at) => {
                        holes.want = Some(Hole {
                            wall: spot.entity,
                            opening: fixture.as_opening(),
                            plane: spot.plane,
                        });
                        (at, Fit::Ready, meta.name())
                    }
                    Err(why) => (
                        fixtures::loose_seat(&frame.frame, &fixture, spot.plane),
                        Fit::Blocked,
                        why.label().to_owned(),
                    ),
                };
                let at = at.to_matrix();
                let pieces = model
                    .reusable(meta)
                    .parts
                    .into_iter()
                    .map(|p| {
                        let own = at * p.transform.to_matrix();
                        Piece::Shared(p.mesh, Transform::from_matrix(own))
                    })
                    .collect();
                ghosts.show("placement", fit, pieces);
                ghosts.say(fit, words);
                return;
            }
            let mode = meta.mode(&placement_settings);
            let rc_settings = MeshRayCastSettings::default().with_filter(&is_scene);
            let hits = ray_cast.cast_ray(ray, &rc_settings);
            if let Some((raw_anchor, hit_normal)) = placement::resolve_surface_hit(
                mode,
                ray,
                level.elevation,
                level.height,
                hits,
                is_wall_hit,
            ) {
                let anchor = placement::snap_anchor(
                    raw_anchor,
                    hit_normal,
                    snap.translate_step(),
                    snapping::bypass_held(&keys),
                );
                let (aligned, eff_normal) = placement::compute_placement(
                    mode,
                    anchor,
                    hit_normal,
                    placement_settings.surface_offset,
                    placement_settings.rotation_deg,
                    placement_settings.keep_world_up,
                    model.bounds_min,
                    model.bounds_max,
                );
                let ghost = placement::world_aabb(aligned, model.bounds_min, model.bounds_max);
                let obstacles = placement::collect_obstacle_aabbs(
                    &std::collections::HashSet::new(),
                    &scene_aabbs,
                    &parents,
                    &scene_objs,
                );
                placement_preview.active = true;
                placement_preview.transform = aligned;
                placement_preview.anchor = anchor;
                placement_preview.normal = eff_normal;
                placement_preview.bounds_min = model.bounds_min;
                placement_preview.bounds_max = model.bounds_max;
                placement_preview.colliding = placement::check_collision(ghost, obstacles);
                placement_preview.label = meta.name();
                placement_preview.shapes = model
                    .reusable(meta)
                    .parts
                    .into_iter()
                    .map(|p| (p.mesh, p.transform.to_matrix()))
                    .collect();
            } else if mode == placement::PlacementMode::Wall {
                ghosts.say(Fit::Blocked, "Hold it over a wall");
            }
        }
        return;
    }

    if let Some(p) = buttons.release
        && let Some(Held::Entry(i)) = dragging.take()
    {
        placement_preview.active = false;
        if let Some(Entry {
            status: Status::Ready(model),
            ..
        }) = lib.entries.get(i)
            && region
                .0
                .is_some_and(|r| r.as_rect().contains(p * window.scale_factor()))
            && !panels.over_panel(p * window.scale_factor())
            && let Ok(ray) = camera.viewport_to_world(view, p)
        {
            let meta = &lib.entries[i].meta;
            let wall_attachment = meta.opening.and_then(|opening| {
                let spot = on_wall(ray, &mut ray_cast, &holes)?;
                Some((opening, spot))
            });
            if let Some((opening, spot)) = wall_attachment {
                let WallSpot { id, at, face, .. } = spot;
                let Ok((_, _, wall, frame)) = walls.get(spot.entity) else {
                    return;
                };
                let mut opening = meta.flush(opening, frame.frame.thickness);
                let mut fixture = WallFixture::from_meta(id, wall.level, at, face, opening);
                raised(frame, &spot, &mut fixture);
                opening.sill = fixture.sill;
                if let Err(why) = fixtures::seat(frame, wall, &fixture) {
                    lib.notice = format!("Not placed: {}", why.label());
                    return;
                }
                ghosts.settle("placement");
                let snaps =
                    model.fixture_snapshots(meta, opening, &mut ids, id, wall.level, at, face);
                let mut spawned = HashMap::new();
                let existing = HashMap::new();
                for e in &selected {
                    commands.entity(e).remove::<crate::selection::Selected>();
                }
                for obj in &snaps {
                    let e = history::spawn_snapshot(&mut commands, obj, &mut spawned, &existing);
                    if obj.parent.is_none() {
                        commands.entity(e).insert(counter.next());
                    }
                }
                history.record(Transaction::new(
                    "Attach window / door",
                    vec![Change::Create(snaps)],
                ));
                lib.notice.clear();
            } else {
                let mode = meta.mode(&placement_settings);
                let rc_settings = MeshRayCastSettings::default().with_filter(&is_scene);
                let hits = ray_cast.cast_ray(ray, &rc_settings);
                let hit = placement::resolve_surface_hit(
                    mode,
                    ray,
                    level.elevation,
                    level.height,
                    hits,
                    is_wall_hit,
                );
                if let Some((raw_anchor, hit_normal)) = hit {
                    ghosts.settle("placement");
                    let anchor = placement::snap_anchor(
                        raw_anchor,
                        hit_normal,
                        snap.translate_step(),
                        snapping::bypass_held(&keys),
                    );
                    let (aligned, eff_normal) = placement::compute_placement(
                        mode,
                        anchor,
                        hit_normal,
                        placement_settings.surface_offset,
                        placement_settings.rotation_deg,
                        placement_settings.keep_world_up,
                        model.bounds_min,
                        model.bounds_max,
                    );
                    let placed = Placement {
                        mode,
                        surface_offset: placement_settings.surface_offset,
                        rotation_deg: placement_settings.rotation_deg,
                        keep_world_up: placement_settings.keep_world_up,
                        anchor,
                        normal: eff_normal,
                        bounds_min: model.bounds_min,
                        bounds_max: model.bounds_max,
                    };
                    let snaps = model.placed_snapshots(meta, &mut ids, aligned, placed, level.id);
                    let mut spawned = HashMap::new();
                    let existing = HashMap::new();
                    for e in &selected {
                        commands.entity(e).remove::<crate::selection::Selected>();
                    }
                    for obj in &snaps {
                        let e =
                            history::spawn_snapshot(&mut commands, obj, &mut spawned, &existing);
                        if obj.parent.is_none() {
                            commands.entity(e).insert(counter.next());
                        }
                    }
                    history.record(Transaction::new("Place asset", vec![Change::Create(snaps)]));
                    lib.notice.clear();
                } else {
                    lib.notice =
                        "Drop onto a matching surface for the active placement mode.".into();
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_and_shared_instances() {
        let mut meta = Meta::new("Desk.glb".into());
        meta.tags = "wood oak".into();
        meta.category = "Office".into();
        assert!(meta.matches("office OAK"));
        assert_eq!(
            Meta::decode(meta.encode().trim_end_matches('\n')),
            Some(meta.clone())
        );
        let m = Prototype {
            nodes: vec![import::Node {
                name: "Leg".into(),
                parent: None,
                transform: default(),
                part: Some(0),
            }],
            parts: vec![(default(), default())],
            preview: Thumbnail::Drawn(default()),
            warnings: vec![],
            span_x: 1.0,
            bounds_min: Vec3::ZERO,
            bounds_max: Vec3::ONE,
        };
        let mut ids = ObjectIds::default();
        let a = m.snapshots(&meta, &mut ids, Vec3::ZERO, 0);
        let b = m.snapshots(&meta, &mut ids, Vec3::X, 1);
        assert_ne!(a[0].id, b[0].id);
        assert_eq!(a[1].mesh, b[1].mesh);
        assert_eq!(a[1].material, b[1].material);
        assert_eq!(a[1].parent, Some(a[0].id));
    }

    #[test]
    fn auto_normalization_respects_manual_override_and_legacy_catalog() {
        let mut meta = Meta::new("Chair.obj".into());
        assert!(meta.apply_detected(Some(0.01), Some(true)));
        assert_eq!(meta.scale, 0.01);
        assert!(meta.z_up);

        meta.scale = 0.001;
        meta.scale_override = true;
        meta.z_up = false;
        meta.z_up_override = true;
        assert!(!meta.apply_detected(Some(0.01), Some(true)));
        assert_eq!(meta.scale, 0.001);
        assert!(!meta.z_up);

        let legacy = Meta::decode("Desk.obj\t0.01\ttrue\tGeneral\t").unwrap();
        assert_eq!(legacy.scale, 0.01);
        assert!(legacy.z_up);
        assert!(legacy.scale_override);
        assert!(legacy.z_up_override);
        assert!(legacy.opening.is_none());

        let opening = OpeningMeta {
            kind: FixtureKind::Door,
            width: 1.1,
            height: 2.2,
            sill: 0.0,
            depth: 0.25,
            anchor: Vec3::new(0.0, -1.1, 0.05),
        };
        meta.opening = Some(opening);
        assert_eq!(
            Meta::decode(meta.encode().trim_end_matches('\n')),
            Some(meta.clone())
        );
        let proto = Prototype {
            nodes: vec![import::Node {
                name: "Frame".into(),
                parent: None,
                transform: default(),
                part: Some(0),
            }],
            parts: vec![(default(), default())],
            preview: Thumbnail::Drawn(default()),
            warnings: vec![],
            span_x: 1.0,
            bounds_min: Vec3::ZERO,
            bounds_max: Vec3::ONE,
        };
        let mut ids = ObjectIds::default();
        let host = ids.next();
        let snaps = proto.fixture_snapshots(&meta, opening, &mut ids, host, 0, 2.5, Face::Left);
        assert_eq!(snaps.len(), 3);
        let f = snaps[0].fixture.as_ref().unwrap();
        assert!(f.imported);
        assert_eq!(f.host, host);
        assert_eq!((f.width, f.height, f.sill), (1.1, 2.2, 0.0));
        assert_eq!(f.anchor, opening.anchor);
        assert_eq!(snaps[1].parent, Some(snaps[0].id));
        assert_eq!(snaps[2].parent, Some(snaps[1].id));
    }
}
