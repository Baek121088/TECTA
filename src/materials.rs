//! Reusable PBR materials (Phase 20): material library with stable IDs, base
//! color, normal, roughness, metallic, AO, emissive and opacity/alpha modes,
//! independent wall exterior/interior and surface top/bottom slots, per-slot
//! UV transform (tiling, rotation, offset, real-world scale in metres per
//! repeat) without geometry regeneration, drag-and-drop and click-to-assign
//! with undo/redo, safe delete-in-use fallback, and TSV persistence.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::VisibilitySystems;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::math::Affine2;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, futures_lite::future};
use bevy::window::{PrimaryWindow, WindowEvent};
use bevy_egui::egui::{self, Color32, pos2, vec2};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};

use crate::camera::{ViewportCamera, ViewportRegion};
use crate::history::{Change, History, Transaction};
use crate::library::import::{load_texture_image, pack_metallic_roughness};
use crate::look::Capture;
use crate::mass::panels::{WallPanels, WallSurface};
use crate::mass::{Mass, MassMesh};
use crate::ornament::joinery::{STUFF, Stuff};
use crate::paint::{Brush, FacePaint, FacePick, Faces, PaintPreview, SourceTriangles};
use crate::paths::{FencePath, PathPieceMesh};
use crate::preview;
use crate::rendering::{DisplaySettings, OriginalMaterial};
use crate::scene::ObjectId;
use crate::selection::{Selected, pointer_buttons};
use crate::surfaces::Surface;
use crate::textures::{self, Map};
use crate::walls::detail::FacePart;
use crate::walls::fixtures::WallFixture;
use crate::walls::openings::OpeningFrame;
use crate::walls::{Face, Wall, WallDetailMesh};
use crate::workspace::chrome;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct MaterialSyncPass;

pub struct MaterialsPlugin;

impl Plugin for MaterialsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MaterialLibrary>()
            .init_resource::<MaterialCache>()
            .add_systems(Startup, restore_library)
            .add_systems(Update, assign_drag.after(crate::walls::WallInputSystems))
            .add_systems(
                PostUpdate,
                (sync_materials, sync_gables)
                    .chain()
                    .in_set(MaterialSyncPass)
                    .after(crate::walls::rebuild_walls)
                    .after(crate::surfaces::rebuild)
                    .after(crate::paths::rebuild_paths)
                    .after(crate::walls::fixtures::sync_fixtures)
                    // New face meshes would be hidden, and missed by the
                    // pointer, for a frame.
                    .before(VisibilitySystems::VisibilityPropagate)
                    .before(VisibilitySystems::CalculateBounds),
            )
            .add_systems(
                EguiPrimaryContextPass,
                panel.after(crate::workspace::WorkspacePass),
            );
    }
}

/// Stable identifier of a reusable [`PbrMaterial`] in [`MaterialLibrary`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MaterialId(pub u64);

/// Alpha transparency mode of a [`PbrMaterial`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AlphaSetting {
    #[default]
    Opaque,
    Mask,
    Blend,
}

impl AlphaSetting {
    pub const ALL: [Self; 3] = [Self::Opaque, Self::Mask, Self::Blend];

    pub fn label(self) -> &'static str {
        match self {
            Self::Opaque => "Solid",
            Self::Mask => "Cut-out",
            Self::Blend => "See-through",
        }
    }

    fn encode(self) -> &'static str {
        match self {
            Self::Opaque => "opaque",
            Self::Mask => "mask",
            Self::Blend => "blend",
        }
    }

    fn decode(s: &str) -> Option<Self> {
        match s {
            "opaque" => Some(Self::Opaque),
            "mask" => Some(Self::Mask),
            "blend" => Some(Self::Blend),
            _ => None,
        }
    }

    fn to_bevy(self, cutoff: f32) -> AlphaMode {
        match self {
            Self::Opaque => AlphaMode::Opaque,
            Self::Mask => AlphaMode::Mask(cutoff.clamp(0.0, 1.0)),
            Self::Blend => AlphaMode::Blend,
        }
    }
}

/// Reusable PBR material definition stored as architectural data in
/// [`MaterialLibrary`]. Editing one entry propagates to every user referencing
/// its [`MaterialId`].
#[derive(Clone, Debug, PartialEq)]
pub struct PbrMaterial {
    pub id: MaterialId,
    pub name: String,
    /// Base color RGB in sRGB `0..=1`.
    pub base_color: [f32; 3],
    pub roughness: f32,
    pub metallic: f32,
    /// Emissive tint RGB in linear `0..=1`.
    pub emissive: [f32; 3],
    pub emissive_strength: f32,
    pub opacity: f32,
    pub alpha_mode: AlphaSetting,
    pub alpha_cutoff: f32,
    /// Default real-world scale (metres per texture repeat) when assigned.
    pub default_scale: Vec2,
    pub base_color_map: Option<PathBuf>,
    pub normal_map: Option<PathBuf>,
    pub roughness_map: Option<PathBuf>,
    pub metallic_map: Option<PathBuf>,
    pub ao_map: Option<PathBuf>,
    pub emissive_map: Option<PathBuf>,
}

impl PbrMaterial {
    pub fn new(id: MaterialId, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            base_color: [0.82, 0.82, 0.80],
            roughness: 0.72,
            metallic: 0.0,
            emissive: [0.0, 0.0, 0.0],
            emissive_strength: 0.0,
            opacity: 1.0,
            alpha_mode: AlphaSetting::Opaque,
            alpha_cutoff: 0.5,
            default_scale: Vec2::ONE,
            base_color_map: None,
            normal_map: None,
            roughness_map: None,
            metallic_map: None,
            ao_map: None,
            emissive_map: None,
        }
    }

    fn encode_row(&self) -> String {
        let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        let path = |p: &Option<PathBuf>| {
            p.as_ref()
                .map(|b| clean(&b.display().to_string()))
                .unwrap_or_default()
        };
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            self.id.0,
            clean(&self.name),
            self.base_color[0],
            self.base_color[1],
            self.base_color[2],
            self.roughness,
            self.metallic,
            self.emissive[0],
            self.emissive[1],
            self.emissive[2],
            self.emissive_strength,
            self.opacity,
            self.alpha_mode.encode(),
            self.alpha_cutoff,
            self.default_scale.x,
            self.default_scale.y,
            path(&self.base_color_map),
            path(&self.normal_map),
            path(&self.roughness_map),
            path(&self.metallic_map),
            path(&self.ao_map),
            path(&self.emissive_map),
        )
    }

    fn decode_row(line: &str) -> Option<Self> {
        let mut f = line.split('\t');
        let id = MaterialId(f.next()?.parse().ok()?);
        let name = f.next()?.to_owned();
        let num = |s: Option<&str>| s?.parse::<f32>().ok().filter(|v| v.is_finite());
        let base_color = [num(f.next())?, num(f.next())?, num(f.next())?];
        let roughness = num(f.next())?.clamp(0.0, 1.0);
        let metallic = num(f.next())?.clamp(0.0, 1.0);
        let emissive = [num(f.next())?, num(f.next())?, num(f.next())?];
        let emissive_strength = num(f.next())?.max(0.0);
        let opacity = num(f.next())?.clamp(0.0, 1.0);
        let alpha_mode = AlphaSetting::decode(f.next()?)?;
        let alpha_cutoff = num(f.next())?.clamp(0.0, 1.0);
        let sx = num(f.next())?.max(0.01);
        let sy = num(f.next())?.max(0.01);
        let opt_path = |s: Option<&str>| {
            s.filter(|v| !v.is_empty())
                .map(|v| PathBuf::from(v.to_owned()))
        };
        let base_color_map = opt_path(f.next());
        let normal_map = opt_path(f.next());
        let roughness_map = opt_path(f.next());
        let metallic_map = opt_path(f.next());
        let ao_map = opt_path(f.next());
        let emissive_map = opt_path(f.next());
        Some(Self {
            id,
            name,
            base_color,
            roughness,
            metallic,
            emissive,
            emissive_strength,
            opacity,
            alpha_mode,
            alpha_cutoff,
            default_scale: Vec2::new(sx, sy),
            base_color_map,
            normal_map,
            roughness_map,
            metallic_map,
            ao_map,
            emissive_map,
        })
    }
}

/// Which surface of an architectural object a material slot targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SurfaceSlot {
    /// Whole object, Wall Exterior (`Face::Left`), Surface Top, or Fixture Frame.
    Primary,
    /// Wall Interior (`Face::Right`), Surface Bottom, Fixture Glass or an ornament's second.
    Secondary,
}

/// Per-assignment material reference and UV transform parameters. Applied via
/// [`StandardMaterial::uv_transform`] so edits never regenerate geometry.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotAssignment {
    pub material: MaterialId,
    /// Texture repeat multiplier `(U, V)`.
    pub tiling: Vec2,
    /// UV rotation in degrees.
    pub rotation_deg: f32,
    /// UV offset `(U, V)`.
    pub offset: Vec2,
    /// Real-world scale: metres per single texture repeat `(U, V)`.
    pub real_world_scale: Vec2,
}

impl SlotAssignment {
    pub fn new(material: MaterialId, real_world_scale: Vec2) -> Self {
        Self {
            material,
            tiling: Vec2::ONE,
            rotation_deg: 0.0,
            offset: Vec2::ZERO,
            real_world_scale: Vec2::new(real_world_scale.x.max(0.01), real_world_scale.y.max(0.01)),
        }
    }

    /// Computes the shader UV transform `offset + scale * rot(uv)` so rotating
    /// a non-uniform real-world texture never skews its aspect ratio.
    pub fn uv_transform(&self) -> Affine2 {
        let sx = if self.real_world_scale.x.is_finite() {
            self.real_world_scale.x.max(0.01)
        } else {
            1.0
        };
        let sy = if self.real_world_scale.y.is_finite() {
            self.real_world_scale.y.max(0.01)
        } else {
            1.0
        };
        let tx = if self.tiling.x.is_finite() {
            self.tiling.x
        } else {
            1.0
        };
        let ty = if self.tiling.y.is_finite() {
            self.tiling.y
        } else {
            1.0
        };
        let ox = if self.offset.x.is_finite() {
            self.offset.x
        } else {
            0.0
        };
        let oy = if self.offset.y.is_finite() {
            self.offset.y
        } else {
            0.0
        };
        let rot = self.turn();
        Affine2::from_translation(Vec2::new(ox, oy))
            * Affine2::from_scale(Vec2::new(tx / sx, ty / sy))
            * Affine2::from_angle(rot)
    }

    /// The turn of the pattern, in radians.
    fn turn(&self) -> f32 {
        if self.rotation_deg.is_finite() {
            self.rotation_deg.to_radians()
        } else {
            0.0
        }
    }

    fn uv_key(&self) -> UvKey {
        let bits = |v: f32| {
            let v = if v.is_finite() { v } else { 0.0 };
            if v == 0.0 {
                0.0f32.to_bits()
            } else {
                v.to_bits()
            }
        };
        UvKey([
            bits(self.tiling.x),
            bits(self.tiling.y),
            bits(self.rotation_deg),
            bits(self.offset.x),
            bits(self.offset.y),
            bits(self.real_world_scale.x.max(0.01)),
            bits(self.real_world_scale.y.max(0.01)),
        ])
    }
}

/// Architectural material assignment component attached to any scene object
/// (walls, surfaces, fence paths, fixtures, masses, imported objects).
#[derive(Component, Clone, Debug, Default, PartialEq)]
pub struct MaterialSlots {
    pub primary: Option<SlotAssignment>,
    pub secondary: Option<SlotAssignment>,
    /// Single faces that have their own.
    pub faces: FacePaint,
}

impl MaterialSlots {
    pub fn get(&self, slot: SurfaceSlot) -> Option<&SlotAssignment> {
        match slot {
            SurfaceSlot::Primary => self.primary.as_ref(),
            SurfaceSlot::Secondary => self.secondary.as_ref(),
        }
    }

    pub fn set(&mut self, slot: SurfaceSlot, assignment: Option<SlotAssignment>) {
        match slot {
            SurfaceSlot::Primary => self.primary = assignment,
            SurfaceSlot::Secondary => self.secondary = assignment,
        }
    }

    /// Covers a slot with another material: also the single faces that
    /// belong to it.
    pub fn cover(&mut self, slot: SurfaceSlot, assignment: Option<SlotAssignment>) {
        if slot == SurfaceSlot::Primary && self.faces.base != STUFF {
            self.faces = FacePaint::default();
        }
        self.set(slot, assignment);
    }

    pub fn is_empty(&self) -> bool {
        self.primary.is_none() && self.secondary.is_none() && self.faces.of.is_empty()
    }
}

/// Catalog of reusable [`PbrMaterial`] definitions, persisted to `materials.tsv`
/// alongside `library.tsv`.
#[derive(Resource)]
pub struct MaterialLibrary {
    pub open: bool,
    pub selected: Option<MaterialId>,
    materials: Vec<PbrMaterial>,
    next_id: u64,
    revision: u64,
    targets: Vec<(egui::Rect, MaterialId)>,
    notice: String,
    /// A definition as it was before the panel's field edit began.
    pending: Option<PbrMaterial>,
}

impl Default for MaterialLibrary {
    fn default() -> Self {
        Self {
            open: false,
            selected: None,
            materials: Vec::new(),
            next_id: 1,
            revision: 0,
            targets: Vec::new(),
            notice: String::new(),
            pending: None,
        }
    }
}

/// A material to start from.
struct Starter {
    name: &'static str,
    group: &'static str,
    color: [f32; 3],
    roughness: f32,
    metallic: f32,
    opacity: f32,
    scale: (f32, f32),
}

/// The materials with a texture of their own: name, texture, how much it is
/// metal.
const TEXTURED: &[(&str, &str, f32)] = &[
    ("Sawn Limestone", "limestone", 0.0),
    ("Ashlar Masonry", "ashlar", 0.0),
    ("Rusticated Stone", "rusticated", 0.0),
    ("Rubble Masonry", "rubble", 0.0),
    ("Carrara Marble", "marble", 0.0),
    ("Fine Granite", "granite", 0.0),
    ("Old Red Brick", "red-brick", 0.0),
    ("Stock Brick", "stock-brick", 0.0),
    ("Limewashed Brick", "limewashed-brick", 0.0),
    ("Lime Render", "lime-render", 0.0),
    ("Roughcast", "roughcast", 0.0),
    ("Painted Wood", "painted-wood", 0.0),
    ("Oak Boards", "oak-boards", 0.0),
    ("Oak Herringbone", "oak-herringbone", 0.0),
    ("Weathered Boards", "weathered-boards", 0.0),
    ("Slate Roof", "slates", 0.0),
    ("Clay Tile Roof", "clay-tiles", 0.0),
    ("Standing Seam Zinc", "standing-seam-zinc", 0.75),
    ("Granite Setts", "granite-setts", 0.0),
    ("Stone Flags", "stone-flags", 0.0),
    ("Wrought Iron", "wrought-iron", 0.15),
    ("Verdigris Copper", "verdigris", 0.2),
    ("Fish-Scale Copper", "fishscale-copper", 0.55),
    ("Fish-Scale Slate", "fishscale-slate", 0.0),
    ("Cedar Shakes", "cedar-shakes", 0.0),
    ("Charred Timber", "charred-timber", 0.0),
    ("Board and Batten", "board-batten", 0.0),
    ("Timber Slats", "timber-slats", 0.0),
    ("Oiled Teak", "oiled-teak", 0.0),
    ("Corrugated Metal", "corrugated-metal", 0.6),
    ("Weathering Steel", "weathering-steel", 0.1),
    ("Aged Bronze", "aged-bronze", 0.8),
    ("Board-Marked Concrete", "board-concrete", 0.0),
    ("Concrete Panels", "concrete-panels", 0.0),
    ("Travertine", "travertine", 0.0),
    ("Ledge Stone", "ledge-stone", 0.0),
    ("Long Dark Brick", "long-brick", 0.0),
    ("Glazed Green Tile", "glazed-tile", 0.0),
    ("Trowelled Stucco", "trowelled-stucco", 0.0),
    ("Herringbone Paving", "herringbone-brick", 0.0),
    ("Cobblestones", "cobblestones", 0.0),
    ("Checkered Tiles", "checkered-tiles", 0.0),
    ("Cracked Oak", "aged-oak", 0.0),
    ("Old Planks", "old-planks", 0.0),
    ("Smooth Oak", "oak", 0.0),
    ("Walnut Veneer", "walnut", 0.0),
    ("Dark Oak", "dark-oak", 0.0),
    ("Peeling Paint", "peeling-paint", 0.0),
    ("Worn Stone", "sandstone", 0.0),
    ("Castle Stone", "castle-stone", 0.0),
    ("White Stone Blocks", "white-stone-blocks", 0.0),
    ("Grey Stone Wall", "grey-stone-wall", 0.0),
    ("Old White Plaster", "old-plaster", 0.0),
    ("Clay Plaster", "clay-plaster", 0.0),
    ("Thatch", "thatch", 0.0),
    ("Medieval Brick", "medieval-brick", 0.0),
    ("Old Roof Tiles", "worn-roof-tiles", 0.0),
    ("Dark Red Brick", "dark-red-brick", 0.0),
    ("Crumbling Plaster", "crumbling-plaster", 0.0),
    ("Cast Concrete", "cast-concrete", 0.0),
    ("Painted Iron", "painted-iron", 0.0),
    ("Canvas", "canvas", 0.0),
    ("Forged Iron", "forged-iron", 1.0),
    ("Rusted Iron", "rusted-iron", 1.0),
    ("Lead Sheet", "lead", 1.0),
    ("Scuffed Steel", "brushed-steel", 1.0),
    ("Old Brass", "old-brass", 1.0),
    ("Old Bronze", "bronze", 1.0),
    ("Green Copper", "green-copper", 1.0),
    ("Powder-Coated Steel", "black-steel", 1.0),
];

/// Lines a saved library may start with: each says that the textured materials
/// up to a number were added to it once, so ones the user deleted stay away.
/// The last is what is written now.
const TEXTURED_ADDED: [(&str, usize); 3] = [
    ("# textured 1", 22),
    ("# textured 2", 42),
    ("# textured 3", TEXTURED.len()),
];

/// The built-in materials. A new library starts with the basics; the rest
/// are added from the panel.
const STARTERS: &[Starter] = &[
    Starter {
        name: "Plaster White",
        group: "Basics",
        color: [0.9, 0.89, 0.86],
        roughness: 0.82,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Warm Concrete",
        group: "Basics",
        color: [0.68, 0.66, 0.63],
        roughness: 0.88,
        metallic: 0.0,
        opacity: 1.0,
        scale: (2.0, 2.0),
    },
    Starter {
        name: "Oak Timber",
        group: "Basics",
        color: [0.62, 0.45, 0.28],
        roughness: 0.64,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.5, 1.5),
    },
    Starter {
        name: "Red Brick",
        group: "Basics",
        color: [0.58, 0.26, 0.2],
        roughness: 0.85,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.2, 0.8),
    },
    Starter {
        name: "Brushed Steel",
        group: "Basics",
        color: [0.76, 0.78, 0.8],
        roughness: 0.28,
        metallic: 0.92,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Clear Glass",
        group: "Basics",
        color: [0.74, 0.86, 0.92],
        roughness: 0.08,
        metallic: 0.0,
        opacity: 0.34,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Limestone",
        group: "Stone",
        color: [0.8, 0.75, 0.65],
        roughness: 0.84,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.5, 1.5),
    },
    Starter {
        name: "Sandstone",
        group: "Stone",
        color: [0.74, 0.6, 0.43],
        roughness: 0.88,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.5, 1.5),
    },
    Starter {
        name: "Granite Grey",
        group: "Stone",
        color: [0.47, 0.47, 0.48],
        roughness: 0.55,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.5, 1.5),
    },
    Starter {
        name: "Basalt",
        group: "Stone",
        color: [0.22, 0.23, 0.25],
        roughness: 0.8,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.5, 1.5),
    },
    Starter {
        name: "White Marble",
        group: "Stone",
        color: [0.91, 0.9, 0.88],
        roughness: 0.18,
        metallic: 0.0,
        opacity: 1.0,
        scale: (2.0, 2.0),
    },
    Starter {
        name: "Black Marble",
        group: "Stone",
        color: [0.07, 0.07, 0.08],
        roughness: 0.14,
        metallic: 0.0,
        opacity: 1.0,
        scale: (2.0, 2.0),
    },
    Starter {
        name: "Buff Brick",
        group: "Stone",
        color: [0.76, 0.63, 0.45],
        roughness: 0.86,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.2, 0.8),
    },
    Starter {
        name: "White Brick",
        group: "Stone",
        color: [0.84, 0.82, 0.78],
        roughness: 0.82,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.2, 0.8),
    },
    Starter {
        name: "Dark Brick",
        group: "Stone",
        color: [0.3, 0.17, 0.14],
        roughness: 0.84,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.2, 0.8),
    },
    Starter {
        name: "Slate",
        group: "Roofing",
        color: [0.26, 0.29, 0.33],
        roughness: 0.62,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Terracotta Tile",
        group: "Roofing",
        color: [0.69, 0.33, 0.2],
        roughness: 0.74,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Dark Clay Tile",
        group: "Roofing",
        color: [0.36, 0.21, 0.17],
        roughness: 0.72,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Asphalt Shingle",
        group: "Roofing",
        color: [0.24, 0.23, 0.23],
        roughness: 0.94,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Cedar Shingle",
        group: "Roofing",
        color: [0.5, 0.36, 0.25],
        roughness: 0.86,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Zinc",
        group: "Roofing",
        color: [0.56, 0.6, 0.62],
        roughness: 0.42,
        metallic: 0.75,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Copper",
        group: "Roofing",
        color: [0.78, 0.44, 0.29],
        roughness: 0.34,
        metallic: 0.95,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Copper Patina",
        group: "Roofing",
        color: [0.37, 0.6, 0.52],
        roughness: 0.78,
        metallic: 0.15,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Lead",
        group: "Roofing",
        color: [0.37, 0.39, 0.42],
        roughness: 0.56,
        metallic: 0.55,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Pine",
        group: "Wood",
        color: [0.8, 0.63, 0.42],
        roughness: 0.66,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.5, 1.5),
    },
    Starter {
        name: "Walnut",
        group: "Wood",
        color: [0.32, 0.2, 0.13],
        roughness: 0.52,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.5, 1.5),
    },
    Starter {
        name: "Cherry",
        group: "Wood",
        color: [0.52, 0.27, 0.17],
        roughness: 0.5,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.5, 1.5),
    },
    Starter {
        name: "Weathered Wood",
        group: "Wood",
        color: [0.5, 0.48, 0.45],
        roughness: 0.9,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.5, 1.5),
    },
    Starter {
        name: "Black Timber",
        group: "Wood",
        color: [0.09, 0.08, 0.08],
        roughness: 0.72,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.5, 1.5),
    },
    Starter {
        name: "Black Steel",
        group: "Metal",
        color: [0.1, 0.1, 0.11],
        roughness: 0.42,
        metallic: 0.8,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Bronze",
        group: "Metal",
        color: [0.44, 0.32, 0.2],
        roughness: 0.38,
        metallic: 0.92,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Brass",
        group: "Metal",
        color: [0.82, 0.65, 0.34],
        roughness: 0.26,
        metallic: 0.96,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Gold Leaf",
        group: "Metal",
        color: [0.98, 0.76, 0.36],
        roughness: 0.22,
        metallic: 1.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Aluminium",
        group: "Metal",
        color: [0.86, 0.87, 0.88],
        roughness: 0.34,
        metallic: 0.95,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Rusted Steel",
        group: "Metal",
        color: [0.44, 0.23, 0.13],
        roughness: 0.88,
        metallic: 0.25,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Chalk White",
        group: "Paint",
        color: [0.95, 0.95, 0.94],
        roughness: 0.7,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Cream",
        group: "Paint",
        color: [0.93, 0.87, 0.73],
        roughness: 0.72,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Sage Green",
        group: "Paint",
        color: [0.52, 0.6, 0.48],
        roughness: 0.7,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Navy",
        group: "Paint",
        color: [0.1, 0.16, 0.28],
        roughness: 0.58,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Oxblood",
        group: "Paint",
        color: [0.38, 0.1, 0.1],
        roughness: 0.58,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Charcoal",
        group: "Paint",
        color: [0.17, 0.18, 0.19],
        roughness: 0.66,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Ochre",
        group: "Paint",
        color: [0.8, 0.57, 0.24],
        roughness: 0.74,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Bronze Glass",
        group: "Glass",
        color: [0.4, 0.29, 0.2],
        roughness: 0.08,
        metallic: 0.0,
        opacity: 0.55,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Grey Glass",
        group: "Glass",
        color: [0.26, 0.29, 0.31],
        roughness: 0.08,
        metallic: 0.0,
        opacity: 0.55,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Frosted Glass",
        group: "Glass",
        color: [0.86, 0.9, 0.92],
        roughness: 0.62,
        metallic: 0.0,
        opacity: 0.7,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Stained Glass",
        group: "Glass",
        color: [0.9, 0.94, 0.95],
        roughness: 0.12,
        metallic: 0.0,
        opacity: 0.82,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Dark Glass",
        group: "Glass",
        color: [0.14, 0.17, 0.19],
        roughness: 0.06,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Lawn",
        group: "Ground",
        color: [0.25, 0.39, 0.15],
        roughness: 0.96,
        metallic: 0.0,
        opacity: 1.0,
        scale: (2.0, 2.0),
    },
    Starter {
        name: "Gravel",
        group: "Ground",
        color: [0.58, 0.55, 0.5],
        roughness: 0.96,
        metallic: 0.0,
        opacity: 1.0,
        scale: (1.0, 1.0),
    },
    Starter {
        name: "Asphalt",
        group: "Ground",
        color: [0.17, 0.17, 0.18],
        roughness: 0.92,
        metallic: 0.0,
        opacity: 1.0,
        scale: (2.0, 2.0),
    },
    Starter {
        name: "Paving",
        group: "Ground",
        color: [0.62, 0.6, 0.57],
        roughness: 0.84,
        metallic: 0.0,
        opacity: 1.0,
        scale: (2.0, 2.0),
    },
    Starter {
        name: "Water",
        group: "Ground",
        color: [0.15, 0.3, 0.35],
        roughness: 0.05,
        metallic: 0.0,
        opacity: 0.75,
        scale: (1.0, 1.0),
    },
];

/// Records the panel's finished definition edit as one undo step.
fn record_definition_edit(lib: &mut MaterialLibrary, history: &mut History) {
    let Some(before) = lib.pending.take() else {
        return;
    };
    let Some(after) = lib.get(before.id).filter(|m| **m != before).cloned() else {
        return;
    };
    history.record(Transaction::new(
        "Edit material",
        vec![Change::Material {
            before: Some(Box::new(before)),
            after: Some(Box::new(after)),
        }],
    ));
}

fn catalog_path() -> PathBuf {
    // Tests never touch the user's saved catalog.
    #[cfg(test)]
    return std::env::temp_dir()
        .join(format!("tecta-test-{}", std::process::id()))
        .join("materials.tsv");
    #[allow(unreachable_code)]
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("TECTA")
        .join("materials.tsv")
}

impl MaterialLibrary {
    /// Keep existing user presets intact when a different project uses the same id.
    pub(crate) fn import_project_material(&mut self, mut row: PbrMaterial) -> MaterialId {
        if self.get(row.id).is_some() {
            if let Some(found) = self.materials.iter().find(|m| {
                let mut candidate = row.clone();
                candidate.id = m.id;
                **m == candidate
            }) {
                return found.id;
            }
            row.id = self.alloc_id();
        }
        let id = row.id;
        self.next_id = self.next_id.max(id.0 + 1);
        self.materials.push(row);
        self.bump();
        id
    }

    pub fn seed_defaults(&mut self) {
        if !self.materials.is_empty() {
            return;
        }
        for preset in STARTERS.iter().filter(|p| p.group == "Basics") {
            self.add_starter(preset);
        }
        self.selected = self.materials.first().map(|m| m.id);
        self.bump();
    }

    /// Does something with the library, and says which materials that added,
    /// so that undoing it takes them away again.
    pub(crate) fn noting<T>(&mut self, act: impl FnOnce(&mut Self) -> T) -> (T, Vec<Change>) {
        let known: Vec<MaterialId> = self.materials.iter().map(|m| m.id).collect();
        let out = act(self);
        let added = self
            .materials
            .iter()
            .filter(|m| !known.contains(&m.id))
            .map(|m| Change::Material {
                before: None,
                after: Some(Box::new(m.clone())),
            })
            .collect();
        (out, added)
    }

    /// Any built-in material, added if it is not in the library.
    pub(crate) fn built_in(&mut self, name: &str) -> Option<&PbrMaterial> {
        if !self.materials.iter().any(|m| m.name == name) {
            if let Some(preset) = STARTERS.iter().find(|p| p.name == name) {
                self.add_starter(preset);
            } else {
                let row = self.textured(TEXTURED.iter().find(|t| t.0 == name)?)?;
                self.materials.push(row);
            }
            self.bump();
        }
        self.materials.iter().find(|m| m.name == name)
    }

    /// Puts the textured materials that are missing first in the library, but
    /// for the first `had`.
    fn add_textured(&mut self, had: usize) {
        if had >= TEXTURED.len() {
            return;
        }
        let mut rows = Vec::new();
        for row in &TEXTURED[had..] {
            if self.materials.iter().all(|m| m.name != row.0) {
                rows.extend(self.textured(row));
            }
        }
        self.materials.splice(0..0, rows);
        self.bump();
    }

    fn textured(&mut self, (name, texture, metallic): &(&str, &str, f32)) -> Option<PbrMaterial> {
        let look = textures::named(texture)?;
        let mut m = PbrMaterial::new(self.alloc_id(), *name);
        m.base_color = [1.0; 3];
        m.roughness = 1.0;
        m.metallic = *metallic;
        m.default_scale = Vec2::from(look.tile);
        m.base_color_map = Some(Map::Color.path(texture));
        m.normal_map = Some(Map::Normal.path(texture));
        for map in [&mut m.roughness_map, &mut m.metallic_map, &mut m.ao_map] {
            *map = Some(Map::Surface.path(texture));
        }
        Some(m)
    }

    fn add_starter(&mut self, preset: &Starter) -> MaterialId {
        let id = self.alloc_id();
        let mut m = PbrMaterial::new(id, preset.name);
        m.base_color = preset.color;
        m.roughness = preset.roughness;
        m.metallic = preset.metallic;
        m.opacity = preset.opacity;
        if preset.opacity < 1.0 {
            m.alpha_mode = AlphaSetting::Blend;
        }
        m.default_scale = Vec2::from(preset.scale);
        self.materials.push(m);
        id
    }

    fn alloc_id(&mut self) -> MaterialId {
        let id = MaterialId(self.next_id.max(1));
        self.next_id = id.0 + 1;
        id
    }

    fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn list(&self) -> &[PbrMaterial] {
        &self.materials
    }

    pub fn get(&self, id: MaterialId) -> Option<&PbrMaterial> {
        self.materials.iter().find(|m| m.id == id)
    }

    pub fn create(&mut self, name: impl Into<String>) -> MaterialId {
        let id = self.alloc_id();
        self.materials.push(PbrMaterial::new(id, name));
        self.selected = Some(id);
        self.bump();
        id
    }

    pub fn duplicate(&mut self, id: MaterialId) -> Option<MaterialId> {
        let src = self.get(id)?.clone();
        let new_id = self.alloc_id();
        let mut copy = src;
        copy.id = new_id;
        copy.name = format!("{} copy", copy.name);
        self.materials.push(copy);
        self.selected = Some(new_id);
        self.bump();
        Some(new_id)
    }

    pub fn update(&mut self, id: MaterialId, edit: impl FnOnce(&mut PbrMaterial)) -> bool {
        let Some(mat) = self.materials.iter_mut().find(|m| m.id == id) else {
            return false;
        };
        let before = mat.clone();
        edit(mat);
        if *mat != before {
            self.bump();
            true
        } else {
            false
        }
    }

    pub fn remove(&mut self, id: MaterialId) -> bool {
        let Some(pos) = self.materials.iter().position(|m| m.id == id) else {
            return false;
        };
        self.materials.remove(pos);
        if self.selected == Some(id) {
            self.selected = self.materials.first().map(|m| m.id);
        }
        self.bump();
        true
    }

    /// Replaces one definition as history does: `from` is what is there now
    /// (`None`: nothing), `to` what has to be there (`None`: nothing).
    pub(crate) fn set_definition(&mut self, from: Option<&PbrMaterial>, to: Option<&PbrMaterial>) {
        match (from, to) {
            (_, Some(next)) => {
                if let Some(row) = self.materials.iter_mut().find(|m| m.id == next.id) {
                    *row = next.clone();
                } else {
                    let at = self.materials.partition_point(|m| m.id < next.id);
                    self.materials.insert(at, next.clone());
                    self.next_id = self.next_id.max(next.id.0 + 1);
                }
                self.bump();
            }
            (Some(old), None) => {
                self.remove(old.id);
            }
            (None, None) => {}
        }
    }

    pub(crate) fn allocation_and_selection(&self) -> (u64, Option<MaterialId>) {
        (self.next_id, self.selected)
    }

    pub(crate) fn restore_allocation_and_selection(&mut self, state: (u64, Option<MaterialId>)) {
        (self.next_id, self.selected) = state;
    }

    pub fn encode_tsv(&self) -> String {
        self.materials.iter().map(PbrMaterial::encode_row).collect()
    }

    pub fn decode_tsv(text: &str) -> Self {
        let mut lib = Self::default();
        for row in text.lines().filter_map(PbrMaterial::decode_row) {
            lib.next_id = lib.next_id.max(row.id.0 + 1);
            lib.materials.push(row);
        }
        lib.selected = lib.materials.first().map(|m| m.id);
        lib.bump();
        lib
    }

    /// What the saved catalog holds.
    fn catalog(&self) -> String {
        let (line, _) = TEXTURED_ADDED[TEXTURED_ADDED.len() - 1];
        format!("{line}\n{}", self.encode_tsv())
    }

    pub fn save(&mut self) {
        let path = catalog_path();
        let data = self.catalog();
        if let Some(parent) = path.parent()
            && let Err(e) = fs::create_dir_all(parent).and_then(|_| fs::write(&path, data))
        {
            self.notice = format!("Material library save failed: {e}");
        }
    }
}

fn restore_library(mut lib: ResMut<MaterialLibrary>) {
    lib.load();
}

impl MaterialLibrary {
    /// The library as a fresh app start would have it: the user's saved
    /// catalog, or the built-in materials.
    pub(crate) fn fresh() -> Self {
        let mut lib = Self::default();
        lib.load();
        lib
    }

    fn load(&mut self) {
        self.take_in(&fs::read_to_string(catalog_path()).unwrap_or_default());
    }

    /// Fills the library from a saved catalog, or with the built-in
    /// materials when there is none.
    fn take_in(&mut self, text: &str) {
        let loaded = MaterialLibrary::decode_tsv(text);
        let mut had = 0;
        if loaded.materials.is_empty() {
            self.seed_defaults();
        } else {
            self.materials = loaded.materials;
            self.next_id = loaded.next_id;
            self.selected = loaded.selected;
            self.bump();
            had = TEXTURED_ADDED
                .iter()
                .filter(|(line, _)| text.lines().any(|l| l == *line))
                .map(|t| t.1)
                .max()
                .unwrap_or(0);
        }
        self.add_textured(had);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct UvKey([u32; 7]);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    id: MaterialId,
    uv: UvKey,
}

type PackedMrKey = (Option<PathBuf>, Option<PathBuf>);

#[derive(Resource, Default)]
pub struct MaterialCache {
    handles: HashMap<CacheKey, (Affine2, AssetId<StandardMaterial>)>,
    images: HashMap<(PathBuf, bool), Option<Handle<Image>>>,
    packed_mr: HashMap<PackedMrKey, Option<Handle<Image>>>,
    errors: HashMap<PathBuf, String>,
    /// Built-in textures being drawn, and the maps that are done or stand in.
    drawing: HashMap<&'static str, Task<[Image; 3]>>,
    drawn: HashMap<(&'static str, Map), Handle<Image>>,
    stand_ins: HashMap<(&'static str, Map), Handle<Image>>,
    /// How far the tangents of a mesh are turned to follow a pattern that is.
    turned: HashMap<AssetId<Mesh>, u32>,
    last_revision: u64,
    fallback: Option<Handle<StandardMaterial>>,
}

impl MaterialCache {
    fn fallback_handle(
        &mut self,
        materials: &mut Assets<StandardMaterial>,
    ) -> Handle<StandardMaterial> {
        self.fallback
            .get_or_insert_with(|| {
                materials.add(StandardMaterial {
                    base_color: Color::srgb(0.80, 0.80, 0.78),
                    perceptual_roughness: 0.78,
                    metallic: 0.0,
                    ..default()
                })
            })
            .clone()
    }

    /// Forgets everything of one project. Built-in textures stay: the project
    /// being opened has asked for its own already.
    pub(crate) fn forget_project(&mut self) {
        *self = Self {
            drawing: std::mem::take(&mut self.drawing),
            drawn: std::mem::take(&mut self.drawn),
            stand_ins: std::mem::take(&mut self.stand_ins),
            ..default()
        };
    }

    /// Whether the maps of `texture` are drawn.
    pub(crate) fn is_drawn(&self, texture: &textures::Texture) -> bool {
        self.drawn.contains_key(&(texture.name, Map::Surface))
    }

    /// Whether the maps of `texture` are drawn or being drawn.
    #[cfg(test)]
    pub(crate) fn is_coming(&self, texture: &textures::Texture) -> bool {
        self.is_drawn(texture) || self.drawing.contains_key(texture.name)
    }

    /// A map of a built-in texture; its plain colour until it is drawn.
    pub(crate) fn builtin(
        &mut self,
        texture: &'static textures::Texture,
        map: Map,
        images: &mut Assets<Image>,
    ) -> Handle<Image> {
        let key = (texture.name, map);
        if let Some(done) = self.drawn.get(&key) {
            return done.clone();
        }
        self.drawing.entry(texture.name).or_insert_with(|| {
            AsyncComputeTaskPool::get().spawn(async { textures::draw(texture, textures::SIZE) })
        });
        self.stand_ins
            .entry(key)
            .or_insert_with(|| images.add(textures::placeholder(texture, map)))
            .clone()
    }

    /// Takes in textures that are drawn; whether there were any.
    fn collect_drawn(&mut self, images: &mut Assets<Image>) -> bool {
        let mut done = Vec::new();
        self.drawing.retain(|name, task| {
            let maps = block_on(future::poll_once(task));
            let busy = maps.is_none();
            done.extend(maps.map(|m| (*name, m)));
            busy
        });
        let any = !done.is_empty();
        for (name, maps) in done {
            for (map, image) in [Map::Color, Map::Normal, Map::Surface]
                .into_iter()
                .zip(maps)
            {
                self.drawn.insert((name, map), images.add(image));
                self.stand_ins.remove(&(name, map));
            }
        }
        any
    }

    /// Gives a mesh tangents for a normal map whose pattern is turned by
    /// `turn` radians on it.
    fn orient(&mut self, handle: &Handle<Mesh>, turn: f32, meshes: &mut Assets<Mesh>) {
        let id = handle.id();
        let had = meshes
            .get(id)
            .is_some_and(|m| m.attribute(Mesh::ATTRIBUTE_TANGENT).is_some());
        let turn = turn.rem_euclid(std::f32::consts::TAU);
        let now = self.turned.get(&id).copied().unwrap_or(0f32.to_bits());
        if had && now == turn.to_bits() {
            return;
        }
        let Some(mut mesh) = meshes.get_mut(id) else {
            return;
        };
        if (!had || now != 0f32.to_bits()) && mesh.generate_tangents().is_err() {
            return;
        }
        if turn != 0.0 {
            turn_tangents(&mut mesh, turn);
        }
        if self.turned.len() > 4096 {
            self.turned.clear();
        }
        self.turned.insert(id, turn.to_bits());
    }

    fn load_image(
        &mut self,
        path: &Path,
        is_srgb: bool,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        if let Some((texture, map)) = textures::find(path) {
            return Some(self.builtin(texture, map, images));
        }
        let key = (path.to_path_buf(), is_srgb);
        if let Some(cached) = self.images.get(&key) {
            return cached.clone();
        }
        match load_texture_image(path, is_srgb, true) {
            Ok(img) => {
                self.errors.remove(path);
                let handle = images.add(img);
                self.images.insert(key, Some(handle.clone()));
                Some(handle)
            }
            Err(err) => {
                self.errors.insert(path.to_path_buf(), err);
                self.images.insert(key, None);
                None
            }
        }
    }

    fn load_metallic_roughness(
        &mut self,
        rough: Option<&Path>,
        metal: Option<&Path>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        if rough.is_none() && metal.is_none() {
            return None;
        }
        // Same path supplied for both -> treat as already-packed glTF MR texture.
        if let Some(r) = rough
            && (metal == Some(r) || (metal.is_none() && textures::find(r).is_some()))
        {
            return self.load_image(r, false, images);
        }
        let key = (rough.map(Path::to_path_buf), metal.map(Path::to_path_buf));
        if let Some(cached) = self.packed_mr.get(&key) {
            return cached.clone();
        }
        let rough_img = rough.and_then(|p| match load_texture_image(p, false, true) {
            Ok(img) => {
                self.errors.remove(p);
                Some(img)
            }
            Err(err) => {
                self.errors.insert(p.to_path_buf(), err);
                None
            }
        });
        let metal_img = metal.and_then(|p| match load_texture_image(p, false, true) {
            Ok(img) => {
                self.errors.remove(p);
                Some(img)
            }
            Err(err) => {
                self.errors.insert(p.to_path_buf(), err);
                None
            }
        });
        let packed =
            pack_metallic_roughness(rough_img.as_ref(), metal_img.as_ref()).map(|mut img| {
                img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                    address_mode_u: ImageAddressMode::Repeat,
                    address_mode_v: ImageAddressMode::Repeat,
                    ..ImageSamplerDescriptor::linear()
                });
                images.add(img)
            });
        self.packed_mr.insert(key, packed.clone());
        packed
    }

    fn build_standard(
        &mut self,
        def: &PbrMaterial,
        uv_transform: Affine2,
        images: &mut Assets<Image>,
    ) -> StandardMaterial {
        let base_color_texture = def
            .base_color_map
            .as_deref()
            .and_then(|p| self.load_image(p, true, images));
        let normal_map_texture = def
            .normal_map
            .as_deref()
            .and_then(|p| self.load_image(p, false, images));
        let metallic_roughness_texture = self.load_metallic_roughness(
            def.roughness_map.as_deref(),
            def.metallic_map.as_deref(),
            images,
        );
        let occlusion_texture = def
            .ao_map
            .as_deref()
            .and_then(|p| self.load_image(p, false, images));
        let emissive_texture = def
            .emissive_map
            .as_deref()
            .and_then(|p| self.load_image(p, true, images));

        let strength = def.emissive_strength.max(0.0);
        let alpha_mode = if def.opacity < 0.999 && def.alpha_mode == AlphaSetting::Opaque {
            AlphaMode::Blend
        } else {
            def.alpha_mode.to_bevy(def.alpha_cutoff)
        };
        StandardMaterial {
            base_color: Color::srgba(
                def.base_color[0].clamp(0.0, 1.0),
                def.base_color[1].clamp(0.0, 1.0),
                def.base_color[2].clamp(0.0, 1.0),
                def.opacity.clamp(0.0, 1.0),
            ),
            base_color_texture,
            normal_map_texture,
            perceptual_roughness: def.roughness.clamp(0.0, 1.0),
            metallic: def.metallic.clamp(0.0, 1.0),
            metallic_roughness_texture,
            occlusion_texture,
            emissive: LinearRgba::rgb(
                def.emissive[0].max(0.0) * strength,
                def.emissive[1].max(0.0) * strength,
                def.emissive[2].max(0.0) * strength,
            ),
            emissive_texture,
            alpha_mode,
            uv_transform,
            ..default()
        }
    }

    fn resolve(
        &mut self,
        lib: &MaterialLibrary,
        slot: &SlotAssignment,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<(Handle<StandardMaterial>, Option<f32>)> {
        let def = lib.get(slot.material)?;
        let uv_transform = slot.uv_transform();
        let key = CacheKey {
            id: def.id,
            uv: slot.uv_key(),
        };
        // The turn of its pattern, where relief has to follow it.
        let needs_tangents = def.normal_map.is_some().then(|| slot.turn());
        // The cache holds weak handles so a material nothing uses any more
        // (a UV scale dragged through many values) is freed, not kept forever.
        if let Some((_, id)) = self.handles.get(&key) {
            if let Some(handle) = materials.get_strong_handle(*id) {
                return Some((handle, needs_tangents));
            }
            self.handles.remove(&key);
        }
        let std_mat = self.build_standard(def, uv_transform, images);
        let handle = materials.add(std_mat);
        self.handles.insert(key, (uv_transform, handle.id()));
        Some((handle, needs_tangents))
    }

    fn refresh_all(
        &mut self,
        lib: &MaterialLibrary,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> bool {
        let mut any_deleted = false;
        let keys: Vec<(CacheKey, Affine2, AssetId<StandardMaterial>)> = self
            .handles
            .iter()
            .map(|(k, (uv, id))| (*k, *uv, *id))
            .collect();
        for (key, uv, id) in keys {
            if let Some(def) = lib.get(key.id) {
                let updated = self.build_standard(def, uv, images);
                if let Some(mut slot) = materials.get_mut(id) {
                    *slot = updated;
                } else {
                    self.handles.remove(&key);
                }
            } else {
                self.handles.remove(&key);
                any_deleted = true;
            }
        }
        any_deleted
    }
}

/// Gables take on the material of the wall they carry on.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn sync_gables(
    mut commands: Commands,
    lib: Res<MaterialLibrary>,
    mut cache: ResMut<MaterialCache>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    assets: Option<Res<crate::walls::WallAssets>>,
    mut gables: Query<(
        Entity,
        &mut crate::surfaces::GableWall,
        &Mesh3d,
        &MeshMaterial3d<StandardMaterial>,
    )>,
    walls: Query<(Entity, &ObjectId, &Wall, Option<&MaterialSlots>)>,
    preview: Option<Res<PaintPreview>>,
) {
    let Some(assets) = assets else {
        return;
    };
    for (entity, mut gable, mesh, current) in &mut gables {
        let host = crate::surfaces::wall_under(
            walls.iter().map(|(_, id, w, _)| (id, w)),
            gable.a,
            gable.b,
            gable.y,
        );
        if gable.host != host {
            gable.host = host;
        }
        let slot = host.and_then(|(id, face)| {
            let (wall, _, _, slots) = walls.iter().find(|(_, key, ..)| **key == id)?;
            let previewed = preview.as_ref().and_then(|p| p.over(wall, slots));
            let slots = previewed.as_ref().or(slots)?;
            match face {
                Face::Right => slots.secondary.clone(),
                _ => slots.primary.clone(),
            }
        });
        let found = slot.and_then(|s| cache.resolve(&lib, &s, &mut materials, &mut images));
        let (handle, tangents) = found.unwrap_or_else(|| (assets.material.clone(), None));
        if let Some(turn) = tangents {
            cache.orient(&mesh.0, turn, &mut meshes);
        }
        if current.0 != handle {
            commands.entity(entity).try_insert(MeshMaterial3d(handle));
        }
    }
}

/// Marker on split secondary-face child meshes (Wall Interior or Surface
/// Bottom). Has no [`ObjectId`]; clicking it selects its parent object.
#[derive(Component)]
pub struct MaterialFaceMesh;

/// Keeps the whole mesh of an object that is drawn in parts, one for each
/// material on it.
#[derive(Component)]
pub(crate) struct SplitSource {
    /// The whole mesh, for outlines and bounds.
    pub original: Handle<Mesh>,
    /// What the object itself still draws, and which of the coats it has.
    main: (Handle<Mesh>, usize),
    /// A child for every other coat that covers something.
    parts: Vec<(Entity, usize)>,
    /// Which faces share a coat.
    layout: u64,
}

/// Remembers an entity's original default material before a library material
/// was assigned, so clearing or deleting a material in use falls back safely.
#[derive(Component, Clone)]
pub(crate) struct RestorableMaterial(pub(crate) Handle<StandardMaterial>);

/// Turns the tangents of a mesh with the pattern laid on it: where the
/// texture's first axis points once its coordinates are turned by `turn`.
fn turn_tangents(mesh: &mut Mesh, turn: f32) {
    let Some(VertexAttributeValues::Float32x3(normals)) =
        mesh.attribute(Mesh::ATTRIBUTE_NORMAL).cloned()
    else {
        return;
    };
    let (sin, cos) = turn.sin_cos();
    if let Some(VertexAttributeValues::Float32x4(tangents)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_TANGENT)
    {
        for (t, n) in tangents.iter_mut().zip(normals) {
            let along = Vec3::new(t[0], t[1], t[2]);
            let second = Vec3::from(n).cross(along) * t[3];
            let turned = (along * cos + second * sin).normalize_or(along);
            *t = turned.extend(t[3]).to_array();
        }
    }
}

/// Classifies a triangle of a [`Wall`] mesh as Interior (`Face::Right`) vs
/// Primary (`Face::Left`, caps, top, bottom, reveals).
pub(crate) fn is_wall_interior_tri(
    wall: &Wall,
    frame: Option<&OpeningFrame>,
    positions: [Vec3; 3],
    normal: Vec3,
) -> bool {
    if normal.y.abs() >= 0.7 {
        return false;
    }
    if let Some(frame) = frame {
        return positions.iter().all(|p| {
            frame
                .frame
                .locate(Vec2::new(p.x, p.z))
                .is_some_and(|(face, _, dist)| face == Face::Right && dist < 0.03)
        });
    }
    // Fallback when OpeningFrame is not attached yet: straight wall normal check.
    let dir = (wall.end - wall.start).normalize_or(Vec2::X);
    let right_normal = Vec2::new(dir.y, -dir.x);
    let n_plan = Vec2::new(normal.x, normal.z).normalize_or_zero();
    n_plan.dot(right_normal) > 0.65
}

/// Takes a triangle mesh apart into `groups` meshes by what `group_of` says
/// of each triangle (its number, corners and normal). Every triangle goes to
/// one group; with each mesh come the numbers its triangles had.
fn split_mesh(
    source: &Mesh,
    groups: usize,
    mut group_of: impl FnMut(usize, [Vec3; 3], Vec3) -> usize,
) -> Option<Vec<Option<(Mesh, Vec<u32>)>>> {
    let VertexAttributeValues::Float32x3(pos) = source.attribute(Mesh::ATTRIBUTE_POSITION)? else {
        return None;
    };
    let VertexAttributeValues::Float32x3(norm) = source.attribute(Mesh::ATTRIBUTE_NORMAL)? else {
        return None;
    };
    let uvs = match source.attribute(Mesh::ATTRIBUTE_UV_0) {
        Some(VertexAttributeValues::Float32x2(u)) => Some(u.as_slice()),
        _ => None,
    };
    let tangents = match source.attribute(Mesh::ATTRIBUTE_TANGENT) {
        Some(VertexAttributeValues::Float32x4(t)) => Some(t.as_slice()),
        _ => None,
    };
    let colors = match source.attribute(Mesh::ATTRIBUTE_COLOR) {
        Some(VertexAttributeValues::Float32x4(c)) => Some(c.as_slice()),
        _ => None,
    };

    let indices: Vec<usize> = match source.indices() {
        Some(Indices::U32(idx)) => idx.iter().map(|&i| i as usize).collect(),
        Some(Indices::U16(idx)) => idx.iter().map(|&i| i as usize).collect(),
        None => (0..pos.len()).collect(),
    };

    #[derive(Default)]
    struct Bucket {
        pos: Vec<[f32; 3]>,
        norm: Vec<[f32; 3]>,
        uv: Vec<[f32; 2]>,
        tan: Vec<[f32; 4]>,
        color: Vec<[f32; 4]>,
        idx: Vec<u32>,
        from: Vec<u32>,
    }
    impl Bucket {
        fn push_tri(
            &mut self,
            tri: [usize; 3],
            pos: &[[f32; 3]],
            norm: &[[f32; 3]],
            uvs: Option<&[[f32; 2]]>,
            [tangents, colors]: [Option<&[[f32; 4]]>; 2],
        ) {
            let base = self.pos.len() as u32;
            for i in tri {
                self.pos.push(pos[i]);
                self.norm.push(norm[i]);
                self.uv.push(uvs.map_or([0.0, 0.0], |u| u[i]));
                if let Some(t) = tangents {
                    self.tan.push(t[i]);
                }
                if let Some(c) = colors {
                    self.color.push(c[i]);
                }
            }
            self.idx.extend_from_slice(&[base, base + 1, base + 2]);
        }

        fn into_mesh(self, has_tangents: bool) -> Mesh {
            let mut m = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::default(),
            )
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.pos)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.norm)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uv)
            .with_inserted_indices(Indices::U32(self.idx));
            if has_tangents && !self.tan.is_empty() {
                m.insert_attribute(Mesh::ATTRIBUTE_TANGENT, self.tan);
            }
            if !self.color.is_empty() {
                m.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.color);
            }
            m
        }
    }

    let mut buckets: Vec<Bucket> = (0..groups).map(|_| Bucket::default()).collect();
    for (t, &[a, b, c]) in indices.as_chunks::<3>().0.iter().enumerate() {
        if a >= pos.len() || b >= pos.len() || c >= pos.len() {
            continue;
        }
        let p = [Vec3::from(pos[a]), Vec3::from(pos[b]), Vec3::from(pos[c])];
        let n =
            (Vec3::from(norm[a]) + Vec3::from(norm[b]) + Vec3::from(norm[c])).normalize_or_zero();
        let bucket = &mut buckets[group_of(t, p, n).min(groups - 1)];
        bucket.push_tri([a, b, c], pos, norm, uvs, [tangents, colors]);
        bucket.from.push(t as u32);
    }
    Some(
        buckets
            .into_iter()
            .map(|mut b| {
                let from = std::mem::take(&mut b.from);
                (!from.is_empty()).then(|| (b.into_mesh(tangents.is_some()), from))
            })
            .collect(),
    )
}

fn apply_handle(
    commands: &mut Commands,
    entity: Entity,
    handle: Handle<StandardMaterial>,
    random_mode: bool,
    has_original: bool,
) {
    if random_mode && has_original {
        commands.entity(entity).insert(OriginalMaterial(handle));
    } else {
        commands.entity(entity).insert(MeshMaterial3d(handle));
    }
}

type SyncTarget<'a> = (
    Entity,
    Option<&'a MaterialSlots>,
    Option<&'a Mesh3d>,
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Option<&'a OriginalMaterial>,
    Option<&'a RestorableMaterial>,
    Option<&'a SplitSource>,
    Option<(&'a Wall, Option<&'a OpeningFrame>)>,
    Option<(&'a WallSurface, &'a WallPanels)>,
    Option<(&'a Surface, Option<&'a crate::surfaces::RoofSecond>)>,
    Option<&'a WallFixture>,
    Option<&'a FencePath>,
    Option<(&'a Mass, &'a MassMesh)>,
    Option<&'a Children>,
);

type ChildMeshItem<'a> = (
    Entity,
    Option<&'a Name>,
    Option<&'a Mesh3d>,
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Option<&'a OriginalMaterial>,
    Option<&'a RestorableMaterial>,
    Option<&'a Children>,
    Option<&'a WallDetailMesh>,
    Has<MaterialFaceMesh>,
    Has<PathPieceMesh>,
    Option<&'a Stuff>,
);

/// Applies [`MaterialLibrary`] edits and [`MaterialSlots`] assignments across
/// walls, surfaces, paths, fixtures, and imported objects. Editing a material
/// or UV transform updates [`StandardMaterial`] in-place without regenerating
/// geometry.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn sync_materials(
    mut commands: Commands,
    lib: Res<MaterialLibrary>,
    mut cache: ResMut<MaterialCache>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    display: Option<Res<DisplaySettings>>,
    mut removed_slots: RemovedComponents<MaterialSlots>,
    targets: Query<SyncTarget, With<ObjectId>>,
    child_meshes: Query<ChildMeshItem>,
    preview: Option<Res<PaintPreview>>,
) {
    let random_mode = display.as_deref().is_some_and(|d| d.random);
    let drawn = !cache.drawing.is_empty() && cache.collect_drawn(&mut images);
    let lib_changed = drawn || cache.last_revision != lib.revision;
    let mut any_deleted = false;
    if lib_changed {
        any_deleted = cache.refresh_all(&lib, &mut materials, &mut images);
        cache.last_revision = lib.revision;
    }

    let removed_list: Vec<Entity> = removed_slots.read().collect();

    for (
        entity,
        slots,
        mesh_3d,
        mat_3d,
        original_color,
        restorable,
        split_source,
        wall,
        panels,
        surface,
        fixture,
        fence,
        mass,
        children,
    ) in &targets
    {
        let was_removed = removed_list.contains(&entity);
        let previewed = preview.as_ref().and_then(|p| p.over(entity, slots));
        let slots = previewed.as_ref().or(slots);
        if slots.is_none() && !was_removed && split_source.is_none() && restorable.is_none() {
            continue;
        }
        let slots = slots.cloned().unwrap_or_default();

        // Save original default material once so clearing/deleting restores safely.
        let restored_default = if let Some(saved) = restorable {
            saved.0.clone()
        } else if let Some(orig) = original_color {
            let h = orig.0.clone();
            commands
                .entity(entity)
                .insert(RestorableMaterial(h.clone()));
            h
        } else if let Some(mat) = mat_3d {
            let h = mat.0.clone();
            commands
                .entity(entity)
                .insert(RestorableMaterial(h.clone()));
            h
        } else {
            cache.fallback_handle(&mut materials)
        };

        let resolved_primary = slots
            .primary
            .as_ref()
            .and_then(|s| cache.resolve(&lib, s, &mut materials, &mut images));
        let resolved_secondary = slots
            .secondary
            .as_ref()
            .and_then(|s| cache.resolve(&lib, s, &mut materials, &mut images));

        let primary_handle = resolved_primary
            .as_ref()
            .map_or_else(|| restored_default.clone(), |(h, _)| h.clone());
        let primary_needs_tangents = resolved_primary.as_ref().and_then(|(_, t)| *t);

        // Ornaments with a second material: its triangles come last.
        let ornament = mass.and_then(|(m, mesh)| Some((m.ornament?.second()?, mesh.second?)));
        let supports_face_split = wall.is_some()
            || surface.is_some()
            || ornament.is_some()
            || (!slots.faces.of.is_empty() && fixture.is_none())
            || split_source.is_some();

        // Cladding and mouldings cut from a wall face's own material.
        for child in children
            .into_iter()
            .flatten()
            .filter(|_| wall.is_some() || surface.is_some())
            .copied()
        {
            let Ok((_, _, Some(mesh), current, .., Some(WallDetailMesh(Some(face))), _, _, _)) =
                child_meshes.get(child)
            else {
                continue;
            };
            let resolved = match face {
                FacePart::A => &resolved_primary,
                FacePart::B => &resolved_secondary,
            };
            if let Some((handle, tangents)) = resolved
                && current.is_none_or(|m| m.0 != *handle)
            {
                if let Some(turn) = tangents {
                    cache.orient(&mesh.0, *turn, &mut meshes);
                }
                commands
                    .entity(child)
                    .try_insert(MeshMaterial3d(handle.clone()));
            }
        }

        // 1. Objects with more than one material on their own mesh: the two
        // slots of walls, surfaces and some ornaments, and painted faces.
        if supports_face_split {
            let Some(current_mesh) = mesh_3d else {
                continue;
            };
            // What covers each part: the main slot, the second, then paint.
            let mut coats = vec![(primary_handle.clone(), primary_needs_tangents, "Main")];
            let second = resolved_secondary
                .clone()
                .filter(|_| wall.is_some() || surface.is_some() || ornament.is_some());
            let has_second = second.is_some();
            let (handle, tangents) = second.unwrap_or_else(|| (primary_handle.clone(), None));
            let label = if wall.is_some() {
                "Interior"
            } else if let Some((name, _)) = ornament {
                name
            } else {
                "Bottom"
            };
            coats.push((handle, tangents, label));
            let mut painted: HashMap<u32, usize> = HashMap::new();
            for (face, assignment) in &slots.faces.of {
                if let Some((handle, tangents)) =
                    cache.resolve(&lib, assignment, &mut materials, &mut images)
                {
                    let same = coats.iter().skip(2).position(|(h, ..)| *h == handle);
                    let coat = same.map_or(coats.len(), |i| i + 2);
                    if same.is_none() {
                        coats.push((handle, tangents, "Painted"));
                    }
                    painted.insert(*face, coat);
                }
            }
            if has_second || !painted.is_empty() {
                let layout = {
                    use std::hash::{Hash, Hasher};
                    let mut hash = std::collections::hash_map::DefaultHasher::new();
                    (has_second, slots.faces.base, coats.len()).hash(&mut hash);
                    for (face, _) in &slots.faces.of {
                        (face, painted.get(face)).hash(&mut hash);
                    }
                    hash.finish()
                };
                let stands =
                    split_source.filter(|s| s.main.0 == current_mesh.0 && s.layout == layout);
                if let Some(split) = stands {
                    let (handle, tangents, _) = &coats[split.main.1];
                    if let Some(turn) = tangents {
                        cache.orient(&split.main.0, *turn, &mut meshes);
                    }
                    let shown = original_color.map(|o| &o.0).or(mat_3d.map(|m| &m.0));
                    if shown != Some(handle) {
                        apply_handle(
                            &mut commands,
                            entity,
                            handle.clone(),
                            random_mode,
                            original_color.is_some(),
                        );
                    }
                    for (child, coat) in &split.parts {
                        let (handle, tangents, _) = &coats[*coat];
                        let Ok((_, _, Some(mesh), current, ..)) = child_meshes.get(*child) else {
                            continue;
                        };
                        if let Some(turn) = tangents {
                            cache.orient(&mesh.0, *turn, &mut meshes);
                        }
                        if current.is_none_or(|m| m.0 != *handle) {
                            commands
                                .entity(*child)
                                .try_insert(MeshMaterial3d(handle.clone()));
                        }
                    }
                    continue;
                }
                // Another mesh or other faces: take the whole one apart.
                let source = match split_source {
                    Some(old) if old.main.0 == current_mesh.0 => old.original.clone(),
                    _ => current_mesh.0.clone(),
                };
                for (child, _) in split_source.iter().flat_map(|s| &s.parts) {
                    commands.entity(*child).try_despawn();
                }
                let faces = Faces {
                    mass: mass.map(|(_, mesh)| mesh),
                    wall,
                    panels: panels.filter(|(_, p)| !p.0.is_empty()).map(|(s, _)| s),
                };
                let beyond = match (ornament, surface) {
                    (Some((_, from)), _) => Some(from),
                    (_, Some((_, Some(second)))) => Some(second.0),
                    _ => None,
                };
                let coat_of = |t: usize, p: [Vec3; 3], n: Vec3| {
                    if !painted.is_empty()
                        && let Some((face, _)) = faces.paint(&slots.faces, t, &p, n)
                        && let Some(coat) = painted.get(&face)
                    {
                        return *coat;
                    }
                    let second = has_second
                        && match (wall, beyond) {
                            (Some((w, frame)), _) => is_wall_interior_tri(w, frame, p, n),
                            (None, Some(from)) => t >= from,
                            (None, None) => surface.is_some() && n.y < -0.25,
                        };
                    usize::from(second)
                };
                let bounds = meshes
                    .get(&source)
                    .and_then(bevy::camera::primitives::MeshAabb::get_aabb);
                let groups = meshes
                    .get(&source)
                    .and_then(|mesh| split_mesh(mesh, coats.len(), coat_of))
                    .unwrap_or_default();
                let mut main = None;
                let mut parts = Vec::new();
                let whole = groups.iter().flatten().count() == 1;
                for (coat, group) in groups.into_iter().enumerate() {
                    let Some((mesh, from)) = group else {
                        continue;
                    };
                    let (handle, tangents, name) = &coats[coat];
                    if whole {
                        // One coat covers it all: nothing to take apart.
                        if let Some(turn) = tangents {
                            cache.orient(&source, *turn, &mut meshes);
                        }
                        main = Some((source.clone(), coat));
                        commands
                            .entity(entity)
                            .remove::<SourceTriangles>()
                            .insert(Mesh3d(source.clone()));
                        break;
                    }
                    let mesh = meshes.add(mesh);
                    if let Some(turn) = tangents {
                        cache.orient(&mesh, *turn, &mut meshes);
                    }
                    if main.is_none() {
                        main = Some((mesh.clone(), coat));
                        commands
                            .entity(entity)
                            .insert((Mesh3d(mesh), SourceTriangles(from)));
                        continue;
                    }
                    let child = commands
                        .spawn((
                            MaterialFaceMesh,
                            SourceTriangles(from),
                            ChildOf(entity),
                            Name::new(*name),
                            Transform::IDENTITY,
                            Visibility::Inherited,
                            Mesh3d(mesh),
                            MeshMaterial3d(handle.clone()),
                        ))
                        .id();
                    parts.push((child, coat));
                }
                let main = main.unwrap_or_else(|| (source.clone(), 0));
                apply_handle(
                    &mut commands,
                    entity,
                    coats[main.1].0.clone(),
                    random_mode,
                    original_color.is_some(),
                );
                // Its size is that of the whole, not of the part it draws.
                if let Some(bounds) = bounds {
                    commands
                        .entity(entity)
                        .insert((bounds, bevy::camera::visibility::NoAutoAabb));
                }
                commands.entity(entity).insert(SplitSource {
                    original: source,
                    main,
                    parts,
                    layout,
                });
                continue;
            }
            // One material only: whole again.
            let mut whole = current_mesh.0.clone();
            if let Some(split) = split_source {
                for (child, _) in &split.parts {
                    commands.entity(*child).try_despawn();
                }
                if split.main.0 == whole {
                    whole = split.original.clone();
                    commands.entity(entity).insert(Mesh3d(whole.clone()));
                }
                commands.entity(entity).remove::<(
                    SplitSource,
                    SourceTriangles,
                    bevy::camera::visibility::NoAutoAabb,
                    bevy::camera::primitives::Aabb,
                )>();
            }
            if let Some(turn) = primary_needs_tangents {
                cache.orient(&whole, turn, &mut meshes);
            }
            if mat_3d.is_none_or(|m| m.0 != primary_handle)
                || any_deleted
                || was_removed
                || lib_changed
            {
                apply_handle(
                    &mut commands,
                    entity,
                    primary_handle.clone(),
                    random_mode,
                    original_color.is_some(),
                );
            }
            if wall.is_some() || surface.is_some() || ornament.is_some() {
                continue;
            }
        }

        // 2. Non-split objects (FencePath, WallFixture, Mass, Imported Instances, generic meshes).
        if let Some(m) = mesh_3d {
            if let Some(turn) = primary_needs_tangents {
                // An imported mesh is shared with copies that may turn it otherwise.
                let turn = if mass.is_some() { turn } else { 0.0 };
                cache.orient(&m.0, turn, &mut meshes);
            }
            if mat_3d.is_none_or(|cur| cur.0 != primary_handle) || any_deleted || was_removed {
                apply_handle(
                    &mut commands,
                    entity,
                    primary_handle.clone(),
                    random_mode,
                    original_color.is_some(),
                );
            }
        }

        // Propagate cleanly to descendant meshes (imported hierarchies, fixture leaf/glass, fence pieces).
        let is_fixture = fixture.is_some();
        let is_fence = fence.is_some();
        let mut stack: Vec<Entity> = children.into_iter().flatten().copied().collect();
        while let Some(child) = stack.pop() {
            let Ok((
                ce,
                cname,
                cmesh,
                cmat,
                corig,
                crestorable,
                cchildren,
                is_detail,
                is_face,
                is_piece,
                stuff,
            )) = child_meshes.get(child)
            else {
                continue;
            };
            if is_detail.is_some() || is_face {
                continue;
            }
            if let Some(sub) = cchildren {
                stack.extend(sub.iter());
            }
            let Some(cmesh) = cmesh else {
                continue;
            };
            // On a fence path with library piece children, only override if a primary material is set (or restore if cleared).
            let _ = is_fence;
            let _ = is_piece;
            let is_glass_child =
                is_fixture && cname.is_some_and(|n| n.as_str().eq_ignore_ascii_case("Glass"));
            let saved = if let Some(r) = crestorable {
                r.0.clone()
            } else if let Some(o) = corig {
                let h = o.0.clone();
                commands.entity(ce).insert(RestorableMaterial(h.clone()));
                h
            } else if let Some(m) = cmat {
                let h = m.0.clone();
                commands.entity(ce).insert(RestorableMaterial(h.clone()));
                h
            } else {
                cache.fallback_handle(&mut materials)
            };
            let target = if let Some(stuff) = stuff {
                let own = match stuff.target() {
                    crate::paint::Target::Face(f) => slots
                        .faces
                        .get(f)
                        .and_then(|s| cache.resolve(&lib, s, &mut materials, &mut images)),
                    _ => resolved_secondary.clone(),
                };
                own.unwrap_or((saved, None))
            } else if is_glass_child {
                resolved_secondary
                    .as_ref()
                    .map(|(h, t)| (h.clone(), *t))
                    .unwrap_or((saved, None))
            } else {
                resolved_primary
                    .as_ref()
                    .map(|(h, t)| (h.clone(), *t))
                    .unwrap_or((saved, None))
            };
            // Its mesh may be shared: other copies may turn the pattern otherwise.
            if target.1.is_some() {
                cache.orient(&cmesh.0, 0.0, &mut meshes);
            }
            if cmat.is_none_or(|cur| cur.0 != target.0) || any_deleted || was_removed {
                apply_handle(&mut commands, ce, target.0, random_mode, corig.is_some());
            }
        }
    }
}

/// Drops a material held over the viewport on what the brush would cover.
#[allow(clippy::too_many_arguments)]
fn assign_drag(
    mut lib: ResMut<MaterialLibrary>,
    mut events: MessageReader<WindowEvent>,
    mut pointer: Local<Option<Vec2>>,
    mut dragging: Local<Option<MaterialId>>,
    mut commands: Commands,
    mut history: ResMut<History>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    window: Single<(Entity, &Window), With<PrimaryWindow>>,
    region: Res<ViewportRegion>,
    keys: Res<ButtonInput<KeyCode>>,
    mut ray_cast: MeshRayCast,
    pick: FacePick,
    brush: Res<Brush>,
    mut preview: ResMut<PaintPreview>,
    panels: Res<crate::glass::GlassSurfaces>,
) {
    let (window_id, window) = *window;
    let buttons = pointer_buttons(window_id, &mut pointer, events.read());
    if !lib.open || !window.focused || keys.just_pressed(KeyCode::Escape) {
        *dragging = None;
        return;
    }
    if let Some(p) = buttons.press {
        *dragging = lib
            .targets
            .iter()
            .find(|(rect, _)| rect.contains(pos2(p.x, p.y)))
            .map(|(_, id)| *id);
    }
    let Some(mat_id) = *dragging else {
        return;
    };
    let dropped = buttons.release.is_some();
    if dropped {
        *dragging = None;
    }
    let Some(p) = buttons.release.or(window.cursor_position()) else {
        return;
    };
    if !region
        .0
        .is_some_and(|r| r.as_rect().contains(p * window.scale_factor()))
        || panels.over_panel(p * window.scale_factor())
    {
        return;
    }
    let (camera, view) = *camera;
    let Ok(ray) = camera.viewport_to_world(view, p) else {
        return;
    };
    let filter = |e: Entity| pick.owner(e).is_some();
    let settings = MeshRayCastSettings::default()
        .with_filter(&filter)
        .always_early_exit();
    let spot = ray_cast
        .cast_ray(ray, &settings)
        .first()
        .and_then(|(e, hit)| pick.target(*e, hit));
    let Some(spot) = spot else {
        if dropped {
            lib.notice = "Drop a material onto an object in the view.".into();
        }
        return;
    };
    let Some(next) = lib
        .get(mat_id)
        .map(|def| SlotAssignment::new(mat_id, def.default_scale))
    else {
        return;
    };
    let spots = pick.reach(spot, brush.reach);
    if !dropped {
        preview.on = spots
            .iter()
            .map(|&(entity, _, target)| {
                let (base, sides) = pick.base(entity);
                (entity, target, base, sides)
            })
            .collect();
        preview.next = Some(next);
        return;
    }
    let mut after: HashMap<Entity, (ObjectId, Option<MaterialSlots>, MaterialSlots)> =
        HashMap::new();
    for (entity, id, target) in spots {
        let current = pick.objects.get(entity).ok().and_then(|o| o.1);
        let (_, _, slots) = after
            .entry(entity)
            .or_insert_with(|| (id, current.cloned(), current.cloned().unwrap_or_default()));
        let (base, sides) = pick.base(entity);
        // The pattern keeps the size and turn it had there.
        let laid = match slots.at(target) {
            Some(there) => SlotAssignment {
                material: mat_id,
                ..there.clone()
            },
            None => next.clone(),
        };
        slots.paint(target, Some(laid), base, sides);
    }
    let mut changes = Vec::new();
    for (entity, (id, before, after)) in after {
        if before.as_ref() != Some(&after) {
            commands.entity(entity).insert(after.clone());
            changes.push(Change::Materials { id, before, after });
        }
    }
    let name = lib.get(mat_id).map_or("material", |m| m.name.as_str());
    history.record(Transaction::new(format!("Assign {name}"), changes));
    lib.notice.clear();
}

#[derive(Default)]
struct OpenUvEdit {
    active: Option<(ObjectId, MaterialSlots)>,
}

/// Pictures of the materials as balls, drawn on background threads.
#[derive(Default)]
struct Balls {
    of: HashMap<MaterialId, Ball>,
    tile: crate::library::TileSize,
    search: String,
}

struct Ball {
    /// What the picture, or the one being drawn, shows.
    of: PbrMaterial,
    texture: Option<egui::TextureHandle>,
    drawing: Option<Task<preview::Picture>>,
}

/// Side of a ball's picture, in pixels.
const BALL: usize = 144;
/// Pictures drawn at the same time.
const DRAWING: usize = 4;

fn draw_ball(mat: &PbrMaterial) -> preview::Picture {
    let load = |path: &Option<PathBuf>, srgb| {
        let image = load_texture_image(path.as_deref()?, srgb, true).ok()?;
        preview::Texture::new(&image, 256)
    };
    // Both maps of a built-in texture come from one drawing.
    let of = |path: &Option<PathBuf>| textures::find(path.as_deref()?).map(|(t, _)| t);
    let (color, normal) = match (of(&mat.base_color_map), of(&mat.normal_map)) {
        (Some(a), Some(b)) if a.name == b.name => {
            let [color, normal, _] = textures::draw(a, 512);
            (
                preview::Texture::new(&color, 256),
                preview::Texture::new(&normal, 256),
            )
        }
        _ => (
            load(&mat.base_color_map, true),
            load(&mat.normal_map, false),
        ),
    };
    let base = Color::srgb_from_array(mat.base_color).to_linear();
    preview::ball(
        BALL,
        &preview::Look {
            color: Vec3::new(base.red, base.green, base.blue),
            roughness: mat.roughness,
            metallic: mat.metallic,
            glow: (Vec3::from(mat.emissive) * mat.emissive_strength).min(Vec3::splat(4.0)),
            opacity: mat.opacity,
            color_map: color.as_ref(),
            normal_map: normal.as_ref(),
        },
    )
}

impl Balls {
    /// The picture of `mat`, or the last one while a new one is drawn.
    fn picture(&mut self, ctx: &egui::Context, mat: &PbrMaterial) -> Option<egui::TextureId> {
        let busy = self.of.values().filter(|b| b.drawing.is_some()).count();
        let draw = |mat: &PbrMaterial| {
            let mat = mat.clone();
            AsyncComputeTaskPool::get().spawn(async move { draw_ball(&mat) })
        };
        let ball = self.of.entry(mat.id).or_insert_with(|| Ball {
            of: PbrMaterial::new(MaterialId(0), ""),
            texture: None,
            drawing: None,
        });
        if let Some(task) = &mut ball.drawing {
            if let Some(picture) = block_on(future::poll_once(task)) {
                ball.drawing = None;
                let options = egui::TextureOptions::LINEAR;
                match &mut ball.texture {
                    Some(texture) => texture.set(picture, options),
                    None => ball.texture = Some(ctx.load_texture("material", picture, options)),
                }
            } else {
                ctx.request_repaint();
            }
        } else if busy < DRAWING {
            // A name does not show.
            let same = PbrMaterial {
                name: String::new(),
                ..mat.clone()
            };
            if ball.of != same {
                ball.drawing = Some(draw(mat));
                ball.of = same;
                ctx.request_repaint();
            }
        } else {
            ctx.request_repaint();
        }
        ball.texture.as_ref().map(egui::TextureHandle::id)
    }
}

/// The materials as balls in columns. Returns the one that was clicked, and
/// whether twice.
fn ball_grid(
    ui: &mut egui::Ui,
    lib: &MaterialLibrary,
    balls: &mut Balls,
    targets: &mut Vec<(egui::Rect, MaterialId)>,
    height: f32,
) -> Option<(MaterialId, bool)> {
    const GAP: f32 = 8.0;
    const NAME: f32 = 18.0;
    let words = balls.search.to_lowercase();
    let shown: Vec<&PbrMaterial> = lib
        .list()
        .iter()
        .filter(|m| {
            let name = m.name.to_lowercase();
            words.split_whitespace().all(|w| name.contains(w))
        })
        .collect();
    if shown.is_empty() {
        ui.weak("Nothing matches.");
    }
    let mut clicked = None;
    egui::ScrollArea::vertical()
        .id_salt("material_swatches")
        .auto_shrink([false, true])
        .max_height(height)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(GAP, GAP);
            let (tile, columns) = balls.tile.fit(ui.available_width() - 4.0, GAP);
            for row in shown.chunks(columns) {
                ui.horizontal(|ui| {
                    for mat in row {
                        let (rect, response) = ui.allocate_exact_size(
                            vec2(tile, tile + NAME),
                            egui::Sense::click_and_drag(),
                        );
                        if response.clicked() {
                            clicked = Some((mat.id, response.double_clicked()));
                        }
                        if !ui.is_rect_visible(rect) {
                            continue;
                        }
                        let picture = egui::Rect::from_min_size(rect.min, vec2(tile, tile));
                        chrome::tile(
                            ui.painter(),
                            rect,
                            picture,
                            &mat.name,
                            chrome::Tile {
                                selected: lib.selected == Some(mat.id),
                                hovered: response.hovered(),
                            },
                        );
                        if let Some(texture) = balls.picture(ui.ctx(), mat) {
                            egui::Image::new((texture, vec2(tile, tile)))
                                .paint_at(ui, picture.shrink(5.0));
                        }
                        targets.push((rect.intersect(ui.clip_rect()), mat.id));
                        if response.dragged() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                        }
                        response.on_hover_text(format!(
                            "{}\nClick, then click faces to paint them. Double-click to use it on all that is selected.",
                            mat.name
                        ));
                    }
                });
            }
        });
    clicked
}

/// The file window opened from a map's field: which material and map.
type MapWindow = Option<(MaterialId, &'static str, crate::dialog::Pending)>;

fn map_field(
    ui: &mut egui::Ui,
    label: &'static str,
    of: MaterialId,
    slot: &mut Option<PathBuf>,
    errors: &HashMap<PathBuf, String>,
    window: &mut MapWindow,
) -> bool {
    let mut changed = false;
    let mut text = slot
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label(label);
        let resp = ui.add(
            egui::TextEdit::singleline(&mut text)
                .desired_width(148.0)
                .hint_text("PNG path"),
        );
        if ui
            .small_button("…")
            .on_hover_text("Choose a picture")
            .clicked()
            && window.is_none()
        {
            let start = slot.clone().unwrap_or_default();
            *window = crate::dialog::show(
                crate::dialog::Kind::Open,
                &format!("{label} map"),
                crate::dialog::PICTURES,
                &start,
            )
            .map(|pending| (of, label, pending));
        }
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let trimmed = text.trim().trim_matches('"');
            *slot = (!trimmed.is_empty()).then(|| PathBuf::from(trimmed));
            changed = true;
        }
        if slot.is_some() && ui.small_button("×").on_hover_text("Clear map").clicked() {
            *slot = None;
            changed = true;
        }
    });
    if let Some(p) = slot
        && let Some(err) = errors.get(p)
    {
        ui.colored_label(Color32::from_rgb(245, 130, 120), err);
    }
    changed
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn panel(
    mut ctx: EguiContexts,
    mut lib: ResMut<MaterialLibrary>,
    cache: Res<MaterialCache>,
    capture: Res<Capture>,
    mut commands: Commands,
    mut history: ResMut<History>,
    (mut open_uv, mut balls, mut maps): (Local<OpenUvEdit>, Local<Balls>, Local<MapWindow>),
    (mut brush, mut tool): (ResMut<Brush>, ResMut<crate::walls::EditorTool>),
    selected_objs: Query<(
        Entity,
        &ObjectId,
        &Selected,
        Option<&MaterialSlots>,
        Option<&Wall>,
        Option<&Surface>,
        Option<&WallFixture>,
        Option<&Mass>,
        Option<&crate::library::Instance>,
        Option<&crate::uv::AutoUv>,
    )>,
) -> Result {
    if !lib.open || capture.hiding() {
        if lib.pending.is_some() {
            record_definition_edit(&mut lib, &mut history);
        }
        return Ok(());
    }
    let egui_ctx = ctx.ctx_mut()?;
    lib.targets.clear();

    let mut save_needed = false;
    let mut create_new = false;
    let mut starters: Vec<&Starter> = Vec::new();
    let mut dup_id = None;
    let mut del_id = None;
    let mut textured = false;
    let mut assign_req: Option<(SurfaceSlot, MaterialId)> = None;
    let mut clear_req: Option<SurfaceSlot> = None;
    let mut auto_uv_req: Option<bool> = None;

    let selected_list: Vec<_> = selected_objs
        .iter()
        .map(
            |(e, id, sel, slots, wall, surf, fix, mass, inst, auto_uv)| {
                (
                    sel.0,
                    e,
                    *id,
                    slots.cloned(),
                    wall.is_some(),
                    surf.is_some(),
                    fix.map(|_| ["Frame", "Glass"]).or_else(|| {
                        let second = mass?.ornament?.second()?;
                        Some(["Main", second])
                    }),
                    inst.is_some(),
                    auto_uv.copied().unwrap_or_default(),
                )
            },
        )
        .collect();
    let primary_sel = selected_list.iter().max_by_key(|item| item.0).cloned();

    // Commit any open UV drag if primary selection changed.
    if let Some((active_id, before)) = &open_uv.active
        && primary_sel.as_ref().map(|s| s.2) != Some(*active_id)
    {
        let active_id = *active_id;
        let before = before.clone();
        open_uv.active = None;
        if let Some((_, _, _, cur, ..)) = selected_list.iter().find(|s| s.2 == active_id) {
            let after = cur.clone().unwrap_or_default();
            if after != before {
                history.record(Transaction::new(
                    "Edit pattern",
                    vec![Change::Materials {
                        id: active_id,
                        before: Some(before),
                        after,
                    }],
                ));
            }
        }
    }

    let mut uv_edit: Option<(Entity, ObjectId, MaterialSlots, MaterialSlots, bool)> = None;
    let mut edited_mat: Option<PbrMaterial> = None;
    if let Some((id, label, files)) = maps
        .as_ref()
        .and_then(|(id, label, pending)| Some((*id, *label, pending.poll()?)))
    {
        *maps = None;
        if let (Some(file), Some(mut mat)) = (files.into_iter().next(), lib.get(id).cloned()) {
            let slot = match label {
                "Colour" => &mut mat.base_color_map,
                "Bumps" => &mut mat.normal_map,
                "Matte" => &mut mat.roughness_map,
                "Metal" => &mut mat.metallic_map,
                "Crevices" => &mut mat.ao_map,
                _ => &mut mat.emissive_map,
            };
            *slot = Some(file);
            edited_mat = Some(mat);
        }
    }

    crate::workspace::docks::drawer(egui_ctx, "materials", false, |ui| {
        ui.horizontal(|ui| {
            if ui.button("+ New").clicked() {
                create_new = true;
            }
            ui.menu_button("Ready-made", |ui| {
                let missing = TEXTURED
                    .iter()
                    .any(|(name, ..)| lib.list().iter().all(|m| m.name != *name));
                if ui
                    .add_enabled(missing, egui::Button::new("With texture"))
                    .on_hover_text(TEXTURED.iter().map(|t| t.0).collect::<Vec<_>>().join(", "))
                    .on_disabled_hover_text("Already in the library")
                    .clicked()
                {
                    textured = true;
                }
                let mut group = "";
                for starter in STARTERS {
                    if starter.group != group {
                        group = starter.group;
                        let missing: Vec<_> = STARTERS
                            .iter()
                            .filter(|s| s.group == group)
                            .filter(|s| lib.list().iter().all(|m| m.name != s.name))
                            .collect();
                        let names: Vec<_> = STARTERS
                            .iter()
                            .filter(|s| s.group == group)
                            .map(|s| s.name)
                            .collect();
                        if ui
                            .add_enabled(!missing.is_empty(), egui::Button::new(group))
                            .on_hover_text(names.join(", "))
                            .on_disabled_hover_text("Already in the library")
                            .clicked()
                        {
                            starters = missing;
                        }
                    }
                }
            })
            .response
            .on_hover_text("Add stone, roofing, wood, metal, paint, glass or ground");
            if let Some(sel_id) = lib.selected {
                if ui.button("Duplicate").clicked() {
                    dup_id = Some(sel_id);
                }
                if ui.button("Delete").clicked() {
                    del_id = Some(sel_id);
                }
            }
        });
        if !lib.notice.is_empty() {
            ui.weak(&lib.notice);
        }
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut balls.search)
                    .margin(egui::Margin::symmetric(9, 6))
                    .hint_text("Search materials")
                    .desired_width((ui.available_width() - 112.0).max(80.0)),
            );
            balls.tile.slider(ui);
        });
        ui.separator();
        let mut targets = Vec::new();
        // The chosen material shows below the pictures.
        let share = if lib.selected.is_some() { 0.42 } else { 1.0 };
        let height = (ui.available_height() * share - 12.0).max(120.0);
        if let Some((id, twice)) = ball_grid(ui, &lib, &mut balls, &mut targets, height) {
            lib.selected = Some(id);
            if twice {
                assign_req = Some((SurfaceSlot::Primary, id));
                tool.set_if_neq(crate::walls::EditorTool::Select);
            } else {
                // Taken up with the brush: the next click covers a face.
                brush.material = Some(id);
                brush.erase = false;
                tool.set_if_neq(crate::walls::EditorTool::Paint);
            }
        }
        lib.targets = targets;

        egui::ScrollArea::vertical()
            .id_salt("material_details")
            .show(ui, |ui| {
                // Click-to-assign fallback buttons
                if let Some(mat_id) = lib.selected {
                    ui.separator();
                    let any_wall = selected_list.iter().any(|s| s.4);
                    let any_surface = selected_list.iter().any(|s| s.5);
                    let two_parts = selected_list.iter().find_map(|s| s.6);
                    ui.add_enabled_ui(!selected_list.is_empty(), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if any_wall {
                                if ui.button("Assign Exterior").clicked() {
                                    assign_req = Some((SurfaceSlot::Primary, mat_id));
                                }
                                if ui.button("Assign Interior").clicked() {
                                    assign_req = Some((SurfaceSlot::Secondary, mat_id));
                                }
                            } else if any_surface {
                                if ui.button("Assign Top").clicked() {
                                    assign_req = Some((SurfaceSlot::Primary, mat_id));
                                }
                                if ui.button("Assign Bottom").clicked() {
                                    assign_req = Some((SurfaceSlot::Secondary, mat_id));
                                }
                            } else if let Some([main, second]) = two_parts {
                                if ui.button(format!("Assign {main}")).clicked() {
                                    assign_req = Some((SurfaceSlot::Primary, mat_id));
                                }
                                if ui.button(format!("Assign {second}")).clicked() {
                                    assign_req = Some((SurfaceSlot::Secondary, mat_id));
                                }
                            } else if ui.button("Assign to selected").clicked() {
                                assign_req = Some((SurfaceSlot::Primary, mat_id));
                            }
                        });
                    });
                }

                // Active PBR Material editor
                if let Some(sel_id) = lib.selected
                    && let Some(mat) = lib.get(sel_id).cloned()
                {
                    ui.separator();
                    let mut draft = mat.clone();
                    ui.scope(|ui| {
                        ui.horizontal(|ui| {
                            ui.label("Name");
                            ui.add(
                                egui::TextEdit::singleline(&mut draft.name)
                                    .margin(egui::Margin::symmetric(8, 5)),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("Base color");
                            ui.color_edit_button_rgb(&mut draft.base_color);
                        });
                        chrome::properties("material_sliders").show(ui, |ui| {
                            for (label, value) in [
                                ("Matte", &mut draft.roughness),
                                ("Metal", &mut draft.metallic),
                                ("Opacity", &mut draft.opacity),
                            ] {
                                ui.label(label);
                                ui.add(chrome::slider(value, 0.0..=1.0, chrome::Scale::Number));
                                ui.end_row();
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Transparency");
                            for mode in AlphaSetting::ALL {
                                ui.selectable_value(&mut draft.alpha_mode, mode, mode.label());
                            }
                        });
                        if draft.alpha_mode == AlphaSetting::Mask {
                            chrome::properties("material_cutoff").show(ui, |ui| {
                                ui.label("Cut below");
                                ui.add(chrome::slider(
                                    &mut draft.alpha_cutoff,
                                    0.0..=1.0,
                                    chrome::Scale::Number,
                                ));
                                ui.end_row();
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.label("Glow");
                            ui.color_edit_button_rgb(&mut draft.emissive);
                            ui.add(
                                egui::DragValue::new(&mut draft.emissive_strength)
                                    .range(0.0..=20.0)
                                    .speed(0.05)
                                    .prefix("× "),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("Pattern size (m)");
                            ui.add(
                                egui::DragValue::new(&mut draft.default_scale.x)
                                    .range(0.05..=50.0)
                                    .speed(0.02)
                                    .prefix("↔ "),
                            );
                            ui.add(
                                egui::DragValue::new(&mut draft.default_scale.y)
                                    .range(0.05..=50.0)
                                    .speed(0.02)
                                    .prefix("↕ "),
                            );
                        });
                        ui.collapsing("Pictures for each effect", |ui| {
                            map_field(
                                ui,
                                "Colour",
                                sel_id,
                                &mut draft.base_color_map,
                                &cache.errors,
                                &mut maps,
                            );
                            map_field(
                                ui,
                                "Bumps",
                                sel_id,
                                &mut draft.normal_map,
                                &cache.errors,
                                &mut maps,
                            );
                            map_field(
                                ui,
                                "Matte",
                                sel_id,
                                &mut draft.roughness_map,
                                &cache.errors,
                                &mut maps,
                            );
                            map_field(
                                ui,
                                "Metal",
                                sel_id,
                                &mut draft.metallic_map,
                                &cache.errors,
                                &mut maps,
                            );
                            map_field(
                                ui,
                                "Crevices",
                                sel_id,
                                &mut draft.ao_map,
                                &cache.errors,
                                &mut maps,
                            );
                            map_field(
                                ui,
                                "Glow",
                                sel_id,
                                &mut draft.emissive_map,
                                &cache.errors,
                                &mut maps,
                            );
                        });
                    });
                    if draft != mat {
                        edited_mat = Some(draft);
                    }
                }

                // Explicit UV regeneration action for imported assets (keeps imported UVs by default).
                if let Some((_, _, _, _, _, _, _, true, auto_uv)) = &primary_sel {
                    ui.separator();
                    ui.horizontal(|ui| {
                        if auto_uv.0 {
                        if ui
                            .button("Bring its own pattern layout back")
                            .on_hover_text("Use the pattern layout the file came with")
                            .clicked()
                        {
                            auto_uv_req = Some(false);
                        }
                    } else if ui
                        .button("Lay the pattern out anew")
                        .on_hover_text(
                            "Lay the pattern out evenly in metres on this object (can be undone)",
                        )
                        .clicked()
                    {
                        auto_uv_req = Some(true);
                    }
                    });
                }

                // Per-assignment UV mapping controls for the primary selected object.
                if let Some((_, entity, obj_id, slots_opt, is_wall, is_surf, parts, _, _)) =
                    &primary_sel
                    && let Some(slots) = slots_opt
                    && !slots.is_empty()
                {
                    ui.separator();
                    ui.strong("Pattern on the selected object");
                    let before = slots.clone();
                    let mut next = before.clone();
                    let mut dragging_uv = false;
                    let primary_label = if *is_wall {
                        "Exterior"
                    } else if *is_surf {
                        "Top"
                    } else if let Some([main, _]) = parts {
                        main
                    } else {
                        "Surface"
                    };
                    let secondary_label = if *is_wall {
                        "Interior"
                    } else if *is_surf {
                        "Bottom"
                    } else if let Some([_, second]) = parts {
                        second
                    } else {
                        "Secondary"
                    };

                    for (slot_kind, label) in [
                        (SurfaceSlot::Primary, primary_label),
                        (SurfaceSlot::Secondary, secondary_label),
                    ] {
                        let Some(assign) = (match slot_kind {
                            SurfaceSlot::Primary => next.primary.as_mut(),
                            SurfaceSlot::Secondary => next.secondary.as_mut(),
                        }) else {
                            continue;
                        };
                        let mat_name = lib
                            .get(assign.material)
                            .map_or("Missing (plain grey)", |m| m.name.as_str());
                        ui.horizontal(|ui| {
                            ui.strong(format!("{label}: {mat_name}"));
                            if ui.small_button("Clear").clicked() {
                                clear_req = Some(slot_kind);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Tile");
                            let r1 = ui.add(
                                egui::DragValue::new(&mut assign.tiling.x)
                                    .range(0.05..=100.0)
                                    .speed(0.02)
                                    .prefix("↔ "),
                            );
                            let r2 = ui.add(
                                egui::DragValue::new(&mut assign.tiling.y)
                                    .range(0.05..=100.0)
                                    .speed(0.02)
                                    .prefix("↕ "),
                            );
                            let r3 = ui.add(
                                egui::DragValue::new(&mut assign.rotation_deg)
                                    .range(-360.0..=360.0)
                                    .speed(0.5)
                                    .suffix("°"),
                            );
                            dragging_uv |= r1.dragged()
                                || r1.has_focus()
                                || r2.dragged()
                                || r2.has_focus()
                                || r3.dragged()
                                || r3.has_focus();
                        });
                        ui.horizontal(|ui| {
                            ui.label("Size");
                            let r1 = ui.add(
                                egui::DragValue::new(&mut assign.real_world_scale.x)
                                    .range(0.05..=50.0)
                                    .speed(0.02)
                                    .prefix("↔ ")
                                    .suffix(" m"),
                            );
                            let r2 = ui.add(
                                egui::DragValue::new(&mut assign.real_world_scale.y)
                                    .range(0.05..=50.0)
                                    .speed(0.02)
                                    .prefix("↕ ")
                                    .suffix(" m"),
                            );
                            dragging_uv |=
                                r1.dragged() || r1.has_focus() || r2.dragged() || r2.has_focus();
                        });
                        ui.horizontal(|ui| {
                            ui.label("Shift");
                            let r1 = ui.add(
                                egui::DragValue::new(&mut assign.offset.x)
                                    .range(-100.0..=100.0)
                                    .speed(0.01)
                                    .prefix("↔ "),
                            );
                            let r2 = ui.add(
                                egui::DragValue::new(&mut assign.offset.y)
                                    .range(-100.0..=100.0)
                                    .speed(0.01)
                                    .prefix("↕ "),
                            );
                            dragging_uv |=
                                r1.dragged() || r1.has_focus() || r2.dragged() || r2.has_focus();
                        });
                    }
                    uv_edit = Some((*entity, *obj_id, before, next, dragging_uv));
                }
            });
    });

    // The definition's fields: one undo step per finished drag or typed entry.
    let busy =
        egui_ctx.input(|i| i.pointer.any_down()) || egui_ctx.memory(|m| m.focused().is_some());
    if let Some(draft) = edited_mat {
        let before = lib.get(draft.id).cloned();
        if lib
            .pending
            .as_ref()
            .is_some_and(|pending| pending.id != draft.id)
        {
            record_definition_edit(&mut lib, &mut history);
        }
        if lib.update(draft.id, |m| *m = draft) {
            if lib.pending.is_none() {
                lib.pending = before;
            }
            save_needed = true;
        }
    }
    if lib.pending.is_some() && (!busy || create_new || dup_id.is_some() || del_id.is_some()) {
        record_definition_edit(&mut lib, &mut history);
    }
    if textured {
        let known: std::collections::HashSet<MaterialId> =
            lib.list().iter().map(|m| m.id).collect();
        lib.add_textured(0);
        let changes = lib
            .list()
            .iter()
            .filter(|m| !known.contains(&m.id))
            .map(|m| Change::Material {
                before: None,
                after: Some(Box::new(m.clone())),
            })
            .collect();
        history.record(Transaction::new("Add materials", changes));
        save_needed = true;
    }
    if !starters.is_empty() {
        let mut changes = Vec::new();
        for starter in starters {
            let id = lib.add_starter(starter);
            lib.selected = Some(id);
            changes.push(Change::Material {
                before: None,
                after: lib.get(id).cloned().map(Box::new),
            });
        }
        lib.bump();
        history.record(Transaction::new("Add materials", changes));
        save_needed = true;
    }
    let mut record = |label: &str, before: Option<PbrMaterial>, after: Option<PbrMaterial>| {
        history.record(Transaction::new(
            label,
            vec![Change::Material {
                before: before.map(Box::new),
                after: after.map(Box::new),
            }],
        ));
    };
    if create_new {
        let idx = lib.list().len() + 1;
        let id = lib.create(format!("Material {idx}"));
        record("New material", None, lib.get(id).cloned());
        save_needed = true;
    }
    if let Some(id) = dup_id
        && let Some(copy) = lib.duplicate(id)
    {
        record("Duplicate material", None, lib.get(copy).cloned());
        save_needed = true;
    }
    if let Some(id) = del_id {
        let before = lib.get(id).cloned();
        if lib.remove(id) {
            record("Delete material", before, None);
            save_needed = true;
        }
    }
    if save_needed {
        lib.save();
    }

    if let Some(target_auto) = auto_uv_req {
        let mut changes = Vec::new();
        for &(_, entity, id, _, _, _, _, is_inst, before) in &selected_list {
            if !is_inst {
                continue;
            }
            let after = crate::uv::AutoUv(target_auto);
            if before != after {
                commands.entity(entity).insert(after);
                changes.push(Change::AutoUv { id, before, after });
            }
        }
        if !changes.is_empty() {
            let label = if target_auto {
                "Lay the pattern out anew"
            } else {
                "Bring its own pattern layout back"
            };
            history.record(Transaction::new(label, changes));
        }
    }

    if let Some((slot, mat_id)) = assign_req {
        let mut changes = Vec::new();
        if let Some(def) = lib.get(mat_id) {
            for &(_, entity, id, ref cur, ..) in &selected_list {
                let before = cur.clone().unwrap_or_default();
                let mut after = before.clone();
                let next = match before.get(slot) {
                    Some(existing) => SlotAssignment {
                        material: mat_id,
                        ..existing.clone()
                    },
                    None => SlotAssignment::new(mat_id, def.default_scale),
                };
                after.cover(slot, Some(next));
                if before != after {
                    commands.entity(entity).insert(after.clone());
                    changes.push(Change::Materials {
                        id,
                        before: Some(before),
                        after,
                    });
                }
            }
            if !changes.is_empty() {
                history.record(Transaction::new(format!("Assign {}", def.name), changes));
            }
        }
    }

    if let Some(slot) = clear_req
        && let Some((_, entity, id, cur, ..)) = primary_sel
    {
        let before = cur.unwrap_or_default();
        let mut after = before.clone();
        after.set(slot, None);
        if before != after {
            commands.entity(entity).insert(after.clone());
            history.record(Transaction::new(
                "Clear material",
                vec![Change::Materials {
                    id,
                    before: Some(before),
                    after,
                }],
            ));
        }
        return Ok(());
    }

    if let Some((entity, obj_id, before, next, dragging_uv)) = uv_edit {
        if next != before {
            commands.entity(entity).insert(next.clone());
        }
        if dragging_uv {
            if open_uv.active.is_none() {
                open_uv.active = Some((obj_id, before));
            }
        } else if let Some((active_id, start)) = open_uv.active.take() {
            if active_id == obj_id && next != start {
                history.record(Transaction::new(
                    "Edit pattern",
                    vec![Change::Materials {
                        id: obj_id,
                        before: Some(start),
                        after: next,
                    }],
                ));
            }
        } else if next != before {
            history.record(Transaction::new(
                "Edit pattern",
                vec![Change::Materials {
                    id: obj_id,
                    before: Some(before),
                    after: next,
                }],
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::history::{HistoryPlugin, HistoryRequest};
    use crate::scene::ObjectIds;
    use crate::walls::build_mesh;
    use crate::walls::geometry::Layout;

    pub(crate) fn test_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<ObjectIds>()
            .init_resource::<crate::selection::SelectionCounter>()
            .init_resource::<crate::gizmo::GizmoInteraction>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<bevy_egui::input::EguiWantsInput>()
            .init_resource::<MaterialLibrary>()
            .init_resource::<MaterialCache>()
            .add_plugins(HistoryPlugin)
            .add_systems(PostUpdate, sync_materials.in_set(MaterialSyncPass));
        app.update();
        app
    }

    pub(crate) fn spawn_wall(app: &mut App, start: Vec2, end: Vec2) -> (Entity, ObjectId) {
        let id = app.world_mut().resource_mut::<ObjectIds>().next();
        let wall = Wall {
            start,
            end,
            height: 3.0,
            thickness: 0.2,
            ..default()
        };
        let layout = Layout::new(&[(id, wall)]);
        let mesh_data = layout.mesh(0);
        let mesh = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(build_mesh(mesh_data));
        let default_mat = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let opening_frame = OpeningFrame {
            frame: layout.frame(0).clone(),
            cuts: layout.cuts(0).to_vec(),
        };
        let entity = app
            .world_mut()
            .spawn((
                id,
                wall,
                opening_frame,
                Transform::IDENTITY,
                Visibility::Inherited,
                Mesh3d(mesh),
                MeshMaterial3d(default_mat),
            ))
            .id();
        (entity, id)
    }

    #[test]
    fn material_edit_propagates_to_all_users() {
        let mut app = test_app();
        let mat_id = app
            .world_mut()
            .resource_mut::<MaterialLibrary>()
            .create("Plaster");
        let (w1, _) = spawn_wall(&mut app, Vec2::ZERO, Vec2::new(4.0, 0.0));
        let (w2, _) = spawn_wall(&mut app, Vec2::new(0.0, 4.0), Vec2::new(4.0, 4.0));

        let mesh_id_1 = app.world().get::<Mesh3d>(w1).unwrap().0.id();
        let mesh_id_2 = app.world().get::<Mesh3d>(w2).unwrap().0.id();

        app.world_mut().entity_mut(w1).insert(MaterialSlots {
            primary: Some(SlotAssignment::new(mat_id, Vec2::ONE)),
            secondary: None,
            ..default()
        });
        // Second user uses custom UV tiling & real-world scale.
        app.world_mut().entity_mut(w2).insert(MaterialSlots {
            primary: Some(SlotAssignment {
                material: mat_id,
                tiling: Vec2::new(2.0, 3.0),
                rotation_deg: 45.0,
                offset: Vec2::new(0.1, 0.2),
                real_world_scale: Vec2::new(2.0, 2.0),
            }),
            secondary: None,
            ..default()
        });
        app.update();

        // Edit the single shared PbrMaterial definition.
        assert!(
            app.world_mut()
                .resource_mut::<MaterialLibrary>()
                .update(mat_id, |m| {
                    m.base_color = [0.25, 0.50, 0.75];
                    m.roughness = 0.22;
                    m.metallic = 0.85;
                    m.opacity = 0.6;
                    m.alpha_mode = AlphaSetting::Blend;
                })
        );
        app.update();

        // Both walls reflect the updated PBR properties while keeping distinct UV transforms
        // and without regenerating their meshes.
        assert_eq!(app.world().get::<Mesh3d>(w1).unwrap().0.id(), mesh_id_1);
        assert_eq!(app.world().get::<Mesh3d>(w2).unwrap().0.id(), mesh_id_2);

        let h1 = app
            .world()
            .get::<MeshMaterial3d<StandardMaterial>>(w1)
            .unwrap()
            .0
            .clone();
        let h2 = app
            .world()
            .get::<MeshMaterial3d<StandardMaterial>>(w2)
            .unwrap()
            .0
            .clone();
        let assets = app.world().resource::<Assets<StandardMaterial>>();
        let m1 = assets.get(&h1).unwrap();
        let m2 = assets.get(&h2).unwrap();

        for m in [m1, m2] {
            assert!((m.perceptual_roughness - 0.22).abs() < 1e-5);
            assert!((m.metallic - 0.85).abs() < 1e-5);
            assert_eq!(m.alpha_mode, AlphaMode::Blend);
            let srgba = m.base_color.to_srgba();
            assert!((srgba.red - 0.25).abs() < 1e-4);
            assert!((srgba.green - 0.50).abs() < 1e-4);
            assert!((srgba.blue - 0.75).abs() < 1e-4);
            assert!((srgba.alpha - 0.60).abs() < 1e-4);
        }
        assert_ne!(m1.uv_transform, m2.uv_transform);
    }

    #[test]
    fn wall_interior_exterior_and_surface_top_bottom_are_independent() {
        let mut app = test_app();
        let (ext_id, int_id, top_id, bot_id) = {
            let mut lib = app.world_mut().resource_mut::<MaterialLibrary>();
            let e = lib.create("Exterior Brick");
            lib.update(e, |m| m.base_color = [0.7, 0.2, 0.15]);
            let i = lib.create("Interior Plaster");
            lib.update(i, |m| m.base_color = [0.95, 0.94, 0.92]);
            let t = lib.create("Oak Floor");
            lib.update(t, |m| m.base_color = [0.6, 0.4, 0.2]);
            let b = lib.create("Ceiling White");
            lib.update(b, |m| m.base_color = [0.9, 0.9, 0.95]);
            (e, i, t, b)
        };

        // 1. Wall with distinct Exterior and Interior materials.
        let (wall_ent, _) = spawn_wall(&mut app, Vec2::ZERO, Vec2::new(5.0, 0.0));
        let orig_tri_count = app
            .world()
            .resource::<Assets<Mesh>>()
            .get(&app.world().get::<Mesh3d>(wall_ent).unwrap().0)
            .unwrap()
            .indices()
            .unwrap()
            .len()
            / 3;

        app.world_mut().entity_mut(wall_ent).insert(MaterialSlots {
            primary: Some(SlotAssignment::new(ext_id, Vec2::ONE)),
            secondary: Some(SlotAssignment::new(int_id, Vec2::ONE)),
            ..default()
        });
        app.update();

        let split = app
            .world()
            .get::<SplitSource>(wall_ent)
            .expect("wall should split");
        let sec_ent = split.parts[0].0;
        let p_tris = app
            .world()
            .resource::<Assets<Mesh>>()
            .get(&app.world().get::<Mesh3d>(wall_ent).unwrap().0)
            .unwrap()
            .indices()
            .unwrap()
            .len()
            / 3;
        let s_tris = app
            .world()
            .resource::<Assets<Mesh>>()
            .get(&app.world().get::<Mesh3d>(sec_ent).unwrap().0)
            .unwrap()
            .indices()
            .unwrap()
            .len()
            / 3;
        assert!(p_tris > 0 && s_tris > 0);
        assert_eq!(p_tris + s_tris, orig_tri_count);

        let ext_mat = app
            .world()
            .get::<MeshMaterial3d<StandardMaterial>>(wall_ent)
            .unwrap()
            .0
            .clone();
        let int_mat = app
            .world()
            .get::<MeshMaterial3d<StandardMaterial>>(sec_ent)
            .unwrap()
            .0
            .clone();
        assert_ne!(ext_mat.id(), int_mat.id());
        let assets = app.world().resource::<Assets<StandardMaterial>>();
        assert!((assets.get(&ext_mat).unwrap().base_color.to_srgba().red - 0.7).abs() < 1e-4);
        assert!((assets.get(&int_mat).unwrap().base_color.to_srgba().red - 0.95).abs() < 1e-4);

        // 2. Floor slab (Surface) with distinct Top and Bottom materials.
        let floor_id = app.world_mut().resource_mut::<ObjectIds>().next();
        let slab_mesh = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(Mesh::from(Cuboid::new(4.0, 0.2, 4.0)));
        let def_mat = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let floor_ent = app
            .world_mut()
            .spawn((
                floor_id,
                Surface {
                    level: 0,
                    source: Vec::new(),
                    polygon: Vec::new(),
                    ceiling: false,
                    roof: false,
                    profile: default(),
                    thickness: 0.2,
                    elevation: 0.0,
                    parts: default(),
                    form: default(),
                    holes: Vec::new(),
                },
                Transform::IDENTITY,
                Visibility::Inherited,
                Mesh3d(slab_mesh),
                MeshMaterial3d(def_mat),
                MaterialSlots {
                    primary: Some(SlotAssignment::new(top_id, Vec2::ONE)),
                    secondary: Some(SlotAssignment::new(bot_id, Vec2::ONE)),
                    ..default()
                },
            ))
            .id();
        app.update();

        let floor_split = app
            .world()
            .get::<SplitSource>(floor_ent)
            .expect("surface should split");
        let bot_ent = floor_split.parts[0].0;
        let top_h = app
            .world()
            .get::<MeshMaterial3d<StandardMaterial>>(floor_ent)
            .unwrap()
            .0
            .clone();
        let bot_h = app
            .world()
            .get::<MeshMaterial3d<StandardMaterial>>(bot_ent)
            .unwrap()
            .0
            .clone();
        assert_ne!(top_h.id(), bot_h.id());
        let assets = app.world().resource::<Assets<StandardMaterial>>();
        assert!((assets.get(&top_h).unwrap().base_color.to_srgba().red - 0.6).abs() < 1e-4);
        assert!((assets.get(&bot_h).unwrap().base_color.to_srgba().blue - 0.95).abs() < 1e-4);
    }

    #[test]
    fn uv_transform_applies_tiling_rotation_offset_and_real_world_scale() {
        // Real-world scale: 2m × 0.5m plank texture rotated 90° with 2× U tiling and offset.
        let assign = SlotAssignment {
            material: MaterialId(1),
            tiling: Vec2::new(2.0, 1.0),
            rotation_deg: 90.0,
            offset: Vec2::new(0.25, 0.5),
            real_world_scale: Vec2::new(2.0, 0.5),
        };
        let xf = assign.uv_transform();
        // Origin maps to offset.
        let p0 = xf.transform_point2(Vec2::ZERO);
        assert!((p0 - Vec2::new(0.25, 0.5)).length() < 1e-5);
        // (1, 0) rotated +90° -> (0, 1), scaled by (2/2, 1/0.5) = (1, 2) -> (0, 2) + offset.
        let px = xf.transform_point2(Vec2::X);
        assert!((px - Vec2::new(0.25, 2.5)).length() < 1e-5);
        // (0, 1) rotated +90° -> (-1, 0), scaled by (1, 2) -> (-1, 0) + offset.
        let py = xf.transform_point2(Vec2::Y);
        assert!((py - Vec2::new(-0.75, 0.5)).length() < 1e-5);

        // Changing UV transform on an assigned wall updates StandardMaterial.uv_transform
        // without regenerating the wall mesh.
        let mut app = test_app();
        let mat_id = app
            .world_mut()
            .resource_mut::<MaterialLibrary>()
            .create("Tile");
        let (w, _) = spawn_wall(&mut app, Vec2::ZERO, Vec2::new(4.0, 0.0));
        let original_mesh = app.world().get::<Mesh3d>(w).unwrap().0.id();

        app.world_mut().entity_mut(w).insert(MaterialSlots {
            primary: Some(SlotAssignment::new(mat_id, Vec2::ONE)),
            secondary: None,
            ..default()
        });
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(w).unwrap().0.id(), original_mesh);

        app.world_mut().entity_mut(w).insert(MaterialSlots {
            primary: Some(SlotAssignment {
                material: mat_id,
                ..assign.clone()
            }),
            secondary: None,
            ..default()
        });
        app.update();
        assert_eq!(
            app.world().get::<Mesh3d>(w).unwrap().0.id(),
            original_mesh,
            "UV transform change must not regenerate geometry"
        );
        let handle = app
            .world()
            .get::<MeshMaterial3d<StandardMaterial>>(w)
            .unwrap()
            .0
            .clone();
        let std_mat = app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .get(&handle)
            .unwrap();
        assert_eq!(std_mat.uv_transform, assign.uv_transform());
    }

    #[test]
    fn assignment_and_uv_edit_undo_redo() {
        let mut app = test_app();
        let mat_id = {
            let mut lib = app.world_mut().resource_mut::<MaterialLibrary>();
            let id = lib.create("Slate");
            lib.update(id, |m| m.base_color = [0.2, 0.25, 0.3]);
            id
        };
        let (wall_ent, wall_id) = spawn_wall(&mut app, Vec2::ZERO, Vec2::new(3.0, 0.0));
        let original_mat = app
            .world()
            .get::<MeshMaterial3d<StandardMaterial>>(wall_ent)
            .unwrap()
            .0
            .id();

        let before = MaterialSlots::default();
        let after = MaterialSlots {
            primary: Some(SlotAssignment::new(mat_id, Vec2::splat(2.0))),
            ..default()
        };
        app.world_mut().entity_mut(wall_ent).insert(after.clone());
        app.world_mut()
            .resource_mut::<History>()
            .record(Transaction::new(
                "Assign Slate",
                vec![Change::Materials {
                    id: wall_id,
                    before: Some(before.clone()),
                    after: after.clone(),
                }],
            ));
        app.update();

        let assigned_mat = app
            .world()
            .get::<MeshMaterial3d<StandardMaterial>>(wall_ent)
            .unwrap()
            .0
            .id();
        assert_ne!(assigned_mat, original_mat);

        // Undo restores default material and clears MaterialSlots.
        app.world_mut().write_message(HistoryRequest::Undo);
        app.update();
        assert_eq!(*app.world().get::<MaterialSlots>(wall_ent).unwrap(), before);
        assert_eq!(
            app.world()
                .get::<MeshMaterial3d<StandardMaterial>>(wall_ent)
                .unwrap()
                .0
                .id(),
            original_mat
        );

        // Redo re-applies Slate.
        app.world_mut().write_message(HistoryRequest::Redo);
        app.update();
        assert_eq!(*app.world().get::<MaterialSlots>(wall_ent).unwrap(), after);
        assert_eq!(
            app.world()
                .get::<MeshMaterial3d<StandardMaterial>>(wall_ent)
                .unwrap()
                .0
                .id(),
            assigned_mat
        );
    }

    #[test]
    fn deleting_material_in_use_falls_back_safely() {
        let mut app = test_app();
        let (m1, m2) = {
            let mut lib = app.world_mut().resource_mut::<MaterialLibrary>();
            let a = lib.create("Temp Ext");
            let b = lib.create("Temp Int");
            (a, b)
        };
        let (wall_ent, _) = spawn_wall(&mut app, Vec2::ZERO, Vec2::new(4.0, 0.0));
        let original_mesh = app.world().get::<Mesh3d>(wall_ent).unwrap().0.id();
        let original_mat = app
            .world()
            .get::<MeshMaterial3d<StandardMaterial>>(wall_ent)
            .unwrap()
            .0
            .id();

        app.world_mut().entity_mut(wall_ent).insert(MaterialSlots {
            primary: Some(SlotAssignment::new(m1, Vec2::ONE)),
            secondary: Some(SlotAssignment::new(m2, Vec2::ONE)),
            ..default()
        });
        app.update();
        assert!(app.world().get::<SplitSource>(wall_ent).is_some());

        // Delete both materials while in use.
        {
            let mut lib = app.world_mut().resource_mut::<MaterialLibrary>();
            assert!(lib.remove(m2));
            assert!(lib.remove(m1));
        }
        app.update();

        // Split cleans up cleanly, original mesh and default material are restored safely.
        assert!(app.world().get::<SplitSource>(wall_ent).is_none());
        assert_eq!(
            app.world().get::<Mesh3d>(wall_ent).unwrap().0.id(),
            original_mesh
        );
        assert_eq!(
            app.world()
                .get::<MeshMaterial3d<StandardMaterial>>(wall_ent)
                .unwrap()
                .0
                .id(),
            original_mat
        );
    }

    #[test]
    fn unused_uv_variants_do_not_keep_materials_alive() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<StandardMaterial>()
            .init_asset::<Image>();
        let mut lib = MaterialLibrary::default();
        let id = lib.create("Plaster");
        let mut cache = MaterialCache::default();
        let mut held = None;
        for step in 1..=40 {
            let slot = SlotAssignment::new(id, Vec2::splat(1.0 + step as f32 * 0.01));
            let (materials, images) = {
                let w = app.world_mut();
                (
                    w.remove_resource::<Assets<StandardMaterial>>().unwrap(),
                    w.remove_resource::<Assets<Image>>().unwrap(),
                )
            };
            let (mut materials, mut images) = (materials, images);
            let (handle, _) = cache
                .resolve(&lib, &slot, &mut materials, &mut images)
                .unwrap();
            if step == 40 {
                held = Some(handle.clone());
            }
            drop(handle);
            let w = app.world_mut();
            w.insert_resource(materials);
            w.insert_resource(images);
            app.update();
        }
        let materials = app.world().resource::<Assets<StandardMaterial>>();
        assert_eq!(
            materials.len(),
            1,
            "only the material still in use stays alive"
        );
        drop(held);
    }

    #[test]
    fn material_library_persistence_round_trip() {
        let mut lib = MaterialLibrary::default();
        let id1 = lib.create("Painted Brick");
        lib.update(id1, |m| {
            m.base_color = [0.65, 0.28, 0.22];
            m.roughness = 0.84;
            m.metallic = 0.05;
            m.emissive = [0.1, 0.05, 0.0];
            m.emissive_strength = 1.5;
            m.opacity = 0.92;
            m.alpha_mode = AlphaSetting::Mask;
            m.alpha_cutoff = 0.4;
            m.default_scale = Vec2::new(1.5, 0.75);
            m.base_color_map = Some(PathBuf::from("textures/brick_albedo.png"));
            m.normal_map = Some(PathBuf::from("textures/brick_normal.png"));
            m.roughness_map = Some(PathBuf::from("textures/brick_rough.png"));
            m.metallic_map = Some(PathBuf::from("textures/brick_metal.png"));
            m.ao_map = Some(PathBuf::from("textures/brick_ao.png"));
            m.emissive_map = Some(PathBuf::from("textures/brick_emit.png"));
        });
        let id2 = lib.duplicate(id1).unwrap();
        assert_ne!(id1, id2);

        let encoded = lib.encode_tsv();
        let decoded = MaterialLibrary::decode_tsv(&encoded);
        assert_eq!(decoded.list(), lib.list());
        assert_eq!(decoded.next_id, lib.next_id);
    }

    #[test]
    fn textured_materials_join_an_older_library_once() {
        let mut old = MaterialLibrary::default();
        old.seed_defaults();
        let mine = old.create("Mine");
        let mut lib = MaterialLibrary::default();
        lib.take_in(&old.encode_tsv());
        assert_eq!(lib.list().len(), old.list().len() + TEXTURED.len());
        assert_eq!(lib.get(mine).unwrap().name, "Mine");
        let brick = lib.list().iter().find(|m| m.name == "Old Red Brick");
        let brick = brick.unwrap().clone();
        assert!(textures::find(brick.normal_map.as_ref().unwrap()).is_some());
        // A library from before the later ones gets those alone.
        let mut lib = lib;
        let mut earlier = MaterialLibrary::default();
        earlier.take_in(&format!("# textured 1\n{}", old.encode_tsv()));
        let later = TEXTURED.len() - 22;
        assert_eq!(earlier.list().len(), old.list().len() + later);
        assert!(earlier.list().iter().all(|m| m.name != "Old Red Brick"));
        assert_eq!(earlier.list()[0].name, TEXTURED[22].0);
        // One the user threw away stays away.
        lib.materials.retain(|m| m.id != brick.id);
        let mut again = MaterialLibrary::default();
        again.take_in(&lib.catalog());
        assert_eq!(again.list(), lib.list());
        // A first start has both.
        let mut first = MaterialLibrary::default();
        first.take_in("");
        assert!(first.list().iter().any(|m| m.name == "Plaster White"));
        assert!(first.list().iter().any(|m| m.name == "Ashlar Masonry"));
    }

    #[test]
    fn relief_follows_a_turned_pattern() {
        let quad = |uv: &dyn Fn(Vec2) -> Vec2| {
            let p = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]].map(Vec2::from);
            Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::default(),
            )
            .with_inserted_attribute(
                Mesh::ATTRIBUTE_POSITION,
                p.map(|p| [p.x, p.y, 0.0]).to_vec(),
            )
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4])
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, p.map(|p| uv(p).to_array()).to_vec())
            .with_inserted_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]))
        };
        let tangent = |mesh: &Mesh| match mesh.attribute(Mesh::ATTRIBUTE_TANGENT) {
            Some(VertexAttributeValues::Float32x4(t)) => Vec4::from(t[0]),
            _ => panic!("no tangents"),
        };
        for mirrored in [1.0, -1.0] {
            for degrees in [0.0, 90.0, 30.0, -45.0] {
                let mut slot = SlotAssignment::new(MaterialId(1), Vec2::splat(2.0));
                slot.rotation_deg = degrees;
                let flip = Vec2::new(mirrored, 1.0);
                let laid = slot.uv_transform();
                let mut want = quad(&|p| laid.transform_point2(p * flip));
                want.generate_tangents().unwrap();
                let mut meshes = Assets::<Mesh>::default();
                let mut cache = MaterialCache::default();
                let handle = meshes.add(quad(&|p| p * flip));
                cache.orient(&handle, 1.0, &mut meshes);
                cache.orient(&handle, slot.turn(), &mut meshes);
                let got = tangent(meshes.get(&handle).unwrap());
                let want = tangent(&want);
                assert!(got.distance(want) < 1e-3, "{degrees}: {got} {want}");
            }
        }
    }
}
