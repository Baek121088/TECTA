//! The assets TECTA comes with, in `assets/library` beside the program.
//! `catalog.tsv` there lists them; each has a picture, so a model is only
//! read once someone reaches for it. Projects name one as `library:<file>`,
//! and its pictures as `library:<file>#<number>`, wherever TECTA is.
use super::{Meta, OpeningMeta, import};
use crate::materials::MaterialCache;
use crate::placement::PlacementMode;
use crate::textures::{self, Map};
use bevy::prelude::*;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

const PREFIX: &str = "library:";
const CATALOG: &str = "catalog.tsv";

/// The folder of the assets TECTA comes with.
pub(crate) fn folder() -> Option<&'static Path> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            #[cfg(test)]
            let beside = [PathBuf::from(env!("CARGO_MANIFEST_DIR"))];
            // A build run in its own project finds them a few folders up.
            #[cfg(not(test))]
            let beside: Vec<PathBuf> = std::env::current_exe()
                .ok()?
                .ancestors()
                .skip(1)
                .take(4)
                .map(Path::to_owned)
                .collect();
            std::env::var_os("TECTA_LIBRARY")
                .map(PathBuf::from)
                .into_iter()
                .chain(beside.into_iter().map(|p| p.join("assets").join("library")))
                .find(|p| p.join(CATALOG).is_file())
        })
        .as_deref()
}

/// The catalog's rows: file, name, category, words to find it by, where it
/// goes, the opening it needs, who made it and the time it belongs to.
pub(super) fn all() -> Vec<Meta> {
    let Some(folder) = folder() else {
        return Vec::new();
    };
    let text = fs::read_to_string(folder.join(CATALOG)).unwrap_or_default();
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|line| {
            let mut f = line.split('\t');
            let mut meta = Meta::new(folder.join(f.next()?));
            meta.label = Some(f.next()?.to_owned());
            meta.category = f.next()?.to_owned();
            meta.tags = f.next()?.to_owned();
            meta.mount = match f.next()? {
                "wall" => PlacementMode::Wall,
                "ceiling" => PlacementMode::Ceiling,
                _ => PlacementMode::Floor,
            };
            meta.opening = OpeningMeta::decode(f.next()?);
            meta.credit = f.next().unwrap_or_default().to_owned();
            meta.era = f.next().unwrap_or_default().to_owned();
            meta.bundled = true;
            Some(meta)
        })
        .collect()
}

/// How projects name `path`, if it is one of these.
pub(crate) fn portable(path: &Path) -> Option<PathBuf> {
    let file = path.strip_prefix(folder()?).ok()?;
    Some(format!("{PREFIX}{}", file.to_str()?.replace('\\', "/")).into())
}

/// The file on this computer a project names, if it names one of these.
pub(crate) fn local(path: &Path) -> Option<PathBuf> {
    let file = path.to_str()?.strip_prefix(PREFIX)?;
    let plain = !file.is_empty() && !file.contains([':', '\\', '/']) && file != "..";
    let folder = folder().unwrap_or(Path::new("assets/library"));
    plain.then(|| folder.join(file))
}

/// Pictures that need not be written into projects, by the name they go by.
#[derive(Resource, Default)]
pub(crate) struct KnownImages {
    names: HashMap<AssetId<Image>, String>,
    /// Materials whose built-in textures are still being drawn.
    waiting: Vec<(AssetId<StandardMaterial>, &'static textures::Texture)>,
}

impl KnownImages {
    pub(crate) fn name(&self, image: &Handle<Image>) -> Option<&str> {
        self.names.get(&image.id()).map(String::as_str)
    }

    pub(crate) fn keep(&mut self, image: &Handle<Image>, name: String) {
        self.names.insert(image.id(), name);
    }

    pub(super) fn note(&mut self, image: &Handle<Image>, file: &Path, number: usize) {
        if let Some(file) = portable(file) {
            let name = format!("{}#{number}", file.display());
            self.names.insert(image.id(), name);
        }
    }

    /// Gives `material` the maps of a built-in texture. They come when they
    /// are drawn; see [`arrive`].
    pub(crate) fn dress(
        &mut self,
        mut material: StandardMaterial,
        texture: &'static textures::Texture,
        cache: &mut MaterialCache,
        images: &mut Assets<Image>,
        materials: &mut Assets<StandardMaterial>,
    ) -> Handle<StandardMaterial> {
        self.put(&mut material, texture, cache, images);
        let drawn = cache.is_drawn(texture);
        let handle = materials.add(material);
        if !drawn {
            self.waiting.push((handle.id(), texture));
        }
        handle
    }

    fn put(
        &mut self,
        material: &mut StandardMaterial,
        texture: &'static textures::Texture,
        cache: &mut MaterialCache,
        images: &mut Assets<Image>,
    ) {
        let [color, normal, surface] = [Map::Color, Map::Normal, Map::Surface].map(|map| {
            let image = cache.builtin(texture, map, images);
            let name = map.path(texture.name).display().to_string();
            self.names.insert(image.id(), name);
            Some(image)
        });
        material.base_color_texture = color;
        material.normal_map_texture = normal;
        material.occlusion_texture.clone_from(&surface);
        material.metallic_roughness_texture = surface;
    }
}

/// Puts textures on what waited for them once they are drawn.
pub(super) fn arrive(
    mut known: ResMut<KnownImages>,
    mut cache: ResMut<MaterialCache>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if known.waiting.is_empty() {
        return;
    }
    let known = &mut *known;
    let (done, waiting) = std::mem::take(&mut known.waiting)
        .into_iter()
        .partition(|(_, texture)| cache.is_drawn(texture));
    known.waiting = waiting;
    let done: Vec<_> = done;
    for (id, texture) in done {
        if let Some(mut material) = materials.get_mut(id) {
            known.put(&mut material, texture, &mut cache, &mut images);
        }
    }
}

/// Reads the pictures projects name instead of holding them. Each model is
/// read once.
#[derive(Default)]
pub(crate) struct Pictures(HashMap<PathBuf, Vec<Option<Image>>>);

impl Pictures {
    /// The picture called `name`, or a plain one if it is gone.
    pub(crate) fn get(&mut self, name: &str) -> Image {
        let found = name.rsplit_once('#').and_then(|(file, number)| {
            let file = local(Path::new(file))?;
            let of = self.0.entry(file).or_insert_with_key(|file| {
                let model = import::load(file).ok();
                let images = model.map(|mut m| {
                    m.add_picture_copies();
                    m.images
                });
                let images = images.unwrap_or_default();
                images.into_iter().map(Some).collect()
            });
            of.get(number.parse::<usize>().ok()?)?.clone()
        });
        found.unwrap_or_default()
    }
}

/// Whether projects may name a picture so.
pub(crate) fn is_name(name: &str) -> bool {
    let library = name
        .rsplit_once('#')
        .is_some_and(|(file, n)| local(Path::new(file)).is_some() && n.parse::<usize>().is_ok());
    library || textures::find(Path::new(name)).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_asset_that_comes_with_tecta_reads() {
        let all = all();
        assert!(!all.is_empty(), "no catalog");
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    while let Some(meta) =
                        all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                    {
                        let name = meta.name();
                        let known = super::super::ERAS.iter().any(|e| e.0 == meta.era);
                        assert!(known, "{name}: time {:?}", meta.era);
                        let model =
                            import::load(&meta.path).unwrap_or_else(|e| panic!("{name}: {e}"));
                        assert!(meta.path.with_extension("png").is_file(), "{name}: picture");
                        let triangles: usize =
                            model.parts.iter().map(|p| p.mesh.indices.len() / 3).sum();
                        assert!(triangles < 200_000, "{name}: {triangles} triangles");
                        let (min, max, _) = super::super::model_bounds(&model, meta);
                        let size = max - min;
                        assert!(size.max_element() < 12.0, "{name}: {size}");
                        if let Some(o) = meta.opening {
                            // Origin in the middle of the opening.
                            assert!(size.x > o.width - 0.05, "{name}: {size}");
                            assert!(min.y > -o.height / 2.0 - 0.8, "{name}: {min}");
                        }
                    }
                });
            }
        });
    }

    #[test]
    fn projects_name_them_wherever_tecta_is() {
        let file = folder().unwrap().join("door.glb");
        let name = portable(&file).unwrap();
        assert_eq!(name, Path::new("library:door.glb"));
        assert_eq!(local(&name).unwrap(), file);
        for bad in ["library:", "library:../x.glb", "library:C:\\x.glb", "x.glb"] {
            assert!(local(Path::new(bad)).is_none(), "{bad}");
        }
    }
}
