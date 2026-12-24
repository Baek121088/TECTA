//! The catalog's entries and actions as the Asset Library panel has them,
//! for the command registry.

use std::path::{Path, PathBuf};

use bevy::prelude::*;

use super::{Entry, Library, Meta, Status};
use crate::history::ObjectSnapshot;
use crate::placement::Placement;
use crate::scene::{ObjectId, ObjectIds};
use crate::walls::fixtures::OpeningMeta;
use crate::walls::{Face, Wall};

pub(crate) struct AssetInfo {
    pub path: PathBuf,
    pub name: String,
    pub category: String,
    pub tags: String,
    pub scale: f32,
    pub z_up: bool,
    pub overridden: bool,
    pub opening: Option<OpeningMeta>,
    pub state: AssetState,
}

pub(crate) enum AssetState {
    Waiting,
    Loading,
    Ready {
        meshes: usize,
        warnings: Vec<String>,
        bounds: (Vec3, Vec3),
    },
    Failed(String),
}

/// What the panel's Properties change. `None` leaves a value alone.
#[derive(Default)]
pub(crate) struct AssetChange {
    pub category: Option<String>,
    pub tags: Option<String>,
    pub scale: Option<f32>,
    pub z_up: Option<bool>,
    /// The Auto button: the units and axis the file declares.
    pub auto: bool,
    pub opening: Option<Option<OpeningMeta>>,
}

fn info(entry: &Entry) -> AssetInfo {
    let meta = &entry.meta;
    AssetInfo {
        path: meta.path.clone(),
        name: meta.name(),
        category: meta.category.clone(),
        tags: meta.tags.clone(),
        scale: meta.scale,
        z_up: meta.z_up,
        overridden: meta.scale_override || meta.z_up_override,
        opening: meta.opening,
        state: match &entry.status {
            Status::Waiting => AssetState::Waiting,
            Status::Loading(_) => AssetState::Loading,
            Status::Ready(model) => AssetState::Ready {
                meshes: model.parts.len(),
                warnings: model.warnings.clone(),
                bounds: (model.bounds_min, model.bounds_max),
            },
            Status::Failed(message) => AssetState::Failed(message.clone()),
        },
    }
}

impl Library {
    pub(crate) fn infos(&self) -> Vec<AssetInfo> {
        self.entries.iter().map(info).collect()
    }

    pub(crate) fn info(&self, path: &Path) -> Option<AssetInfo> {
        self.entries.iter().find(|e| e.meta.path == path).map(info)
    }

    /// The Register button; false if the path is already in the catalog.
    pub(crate) fn add(&mut self, path: PathBuf) -> bool {
        if self.info(&path).is_some() {
            return false;
        }
        self.register(path);
        self.save();
        true
    }

    pub(crate) fn change(&mut self, path: &Path, change: AssetChange) -> bool {
        let own = |e: &&mut Entry| e.meta.path == path && !e.meta.bundled;
        let Some(entry) = self.entries.iter_mut().find(own) else {
            return false;
        };
        let Meta {
            category,
            tags,
            scale,
            z_up,
            scale_override,
            z_up_override,
            opening,
            ..
        } = &mut entry.meta;
        let mut reload = false;
        if change.auto {
            (*scale, *z_up, *scale_override, *z_up_override) = (1.0, false, false, false);
            reload = true;
        }
        if let Some(value) = change.category {
            *category = value;
        }
        if let Some(value) = change.tags {
            *tags = value;
        }
        if let Some(value) = change.scale {
            *scale = value;
            *scale_override = true;
        }
        if let Some(value) = change.z_up {
            *z_up = value;
            *z_up_override = true;
            reload = true;
        }
        if let Some(value) = change.opening {
            *opening = value;
        }
        if reload {
            entry.status = Status::Waiting;
        }
        self.save();
        true
    }

    /// The Reload button.
    pub(crate) fn reload(&mut self, path: &Path) -> bool {
        let found = self.entries.iter_mut().find(|e| e.meta.path == path);
        let Some(entry) = found else {
            return false;
        };
        entry.status = Status::Waiting;
        true
    }

    /// The Unregister button: the source file and placed copies stay.
    pub(crate) fn forget(&mut self, path: &Path) -> bool {
        let count = self.entries.len();
        self.entries
            .retain(|e| e.meta.path != path || e.meta.bundled);
        self.targets.clear();
        if self.entries.len() == count {
            return false;
        }
        self.save();
        true
    }

    /// The objects a drop of a ready asset makes, at `aligned`.
    pub(crate) fn placed(
        &self,
        path: &Path,
        ids: &mut ObjectIds,
        aligned: Transform,
        placement: Placement,
        level: u64,
    ) -> Option<Vec<ObjectSnapshot>> {
        let entry = self.entries.iter().find(|e| e.meta.path == path)?;
        match &entry.status {
            Status::Ready(model) => {
                Some(model.placed_snapshots(&entry.meta, ids, aligned, placement, level))
            }
            _ => None,
        }
    }

    /// The objects a drop of a window or door asset on a wall makes.
    pub(crate) fn attached(
        &self,
        path: &Path,
        ids: &mut ObjectIds,
        (host, wall): (ObjectId, &Wall),
        at: f32,
        front: Face,
    ) -> Option<Vec<ObjectSnapshot>> {
        let entry = self.entries.iter().find(|e| e.meta.path == path)?;
        match &entry.status {
            Status::Ready(model) => Some(model.fixture_snapshots(
                &entry.meta,
                entry.meta.flush(entry.meta.opening?, wall.thickness),
                ids,
                host,
                wall.level,
                at,
                front,
            )),
            _ => None,
        }
    }
}
