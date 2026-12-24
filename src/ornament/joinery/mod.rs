//! Windows and doors made as a joiner, a mason and a smith would: a design
//! stands in the opening a [`WallFixture`] cuts and is made anew for its
//! size and wall.
//!
//! [`WallFixture`]: crate::walls::fixtures::WallFixture

use bevy::prelude::*;

use super::{Param, Saved, Setting};
use crate::materials::{MaterialLibrary, MaterialSlots, SlotAssignment, SurfaceSlot};
use crate::paint::Target;
use crate::preview;
use crate::walls::geometry::MeshData;
use crate::walls::openings::Opening;

mod casement;
mod make;
pub(crate) mod roof;
mod tracery;

pub use casement::Casement;
pub use make::Stuff;
pub use tracery::{Lights, Rose};

macro_rules! designs {
    ($($case:ident($ty:ident), $key:literal, $label:literal, $size:expr;)+) => {
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub enum Design { $($case($ty),)+ }

        impl Design {
            /// Every design as it comes.
            pub fn all() -> Vec<Self> {
                vec![$(Self::$case(<$ty>::default()),)+]
            }
            /// The name projects and scripts use; never rename one.
            pub fn key(&self) -> &'static str {
                match self { $(Self::$case(_) => $key,)+ }
            }
            pub fn label(&self) -> &'static str {
                match self { $(Self::$case(_) => $label,)+ }
            }
            pub fn params(&self) -> &'static [Param] {
                match self { $(Self::$case(_) => <$ty>::PARAMS,)+ }
            }
            /// The settings, in the order of [`Self::params`].
            pub fn numbers(&self) -> Vec<f32> {
                match self { $(Self::$case(d) => d.numbers(),)+ }
            }
            pub fn with(&self, numbers: &[f32]) -> Self {
                match self { $(Self::$case(_) => Self::$case(<$ty>::from_numbers(numbers)),)+ }
            }
            /// The width, height and sill height it comes in.
            pub fn size(&self) -> [f32; 3] {
                match self { $(Self::$case(_) => $size,)+ }
            }
            /// Gives the opening it stands in its shape.
            pub(crate) fn cut(&self, size: Vec2, opening: &mut Opening) {
                match self { $(Self::$case(d) => d.cut(size, opening),)+ }
            }
            fn build(&self, kit: &mut make::Maker, size: Vec2, depths: [f32; 2], swing: f32) {
                match self { $(Self::$case(d) => d.build(kit, size, depths, swing),)+ }
            }
        }
    };
}
designs! {
    Casement(Casement), "casement", "Casement window", [1.15, 1.9, 0.5];
    Lights(Lights), "tracery", "Tracery window", [1.3, 2.2, 0.4];
    Rose(Rose), "rose", "Rose window", [1.6, 1.6, 0.9];
}

/// A mesh divided by the colours of its triangles.
fn by_colour(mut m: MeshData) -> impl Iterator<Item = (Vec3, MeshData)> {
    let colours = std::mem::take(&mut m.colors);
    let mut out: Vec<(Vec3, MeshData)> = Vec::new();
    if colours.is_empty() {
        out.push((Vec3::ONE, m));
    } else {
        for t in m.indices.as_chunks::<3>().0 {
            let tint = Vec4::from(colours[t[0] as usize]).truncate();
            let at = out.iter().position(|p| p.0 == tint).unwrap_or_else(|| {
                let part = MeshData {
                    indices: Vec::new(),
                    ..m.clone()
                };
                out.push((tint, part));
                out.len() - 1
            });
            out[at].1.indices.extend(t);
        }
    }
    out.into_iter()
}

/// Marks [`FacePaint`] whose faces are the [`Stuff`] of a design.
///
/// [`FacePaint`]: crate::paint::FacePaint
pub(crate) const STUFF: u64 = 1;

impl Stuff {
    /// The part of an object's paint that has it.
    pub(crate) fn target(self) -> Target {
        match self {
            Self::Wood => Target::Slot(SurfaceSlot::Primary),
            Self::Glass => Target::Slot(SurfaceSlot::Secondary),
            _ => Target::Face(self as u32),
        }
    }
}

/// What a design is made of as it comes: oil paint, limestone and iron, or
/// stone and stained glass.
pub(crate) fn materials(design: &Design, lib: &mut MaterialLibrary) -> MaterialSlots {
    let mut slots = MaterialSlots::default();
    let made: &[(Stuff, &str)] = match design {
        Design::Casement(_) => &[
            (Stuff::Wood, "Painted Wood"),
            (Stuff::Stone, "Sawn Limestone"),
            (Stuff::Metal, "Wrought Iron"),
        ],
        Design::Lights(_) | Design::Rose(_) => &[
            (Stuff::Wood, "Sawn Limestone"),
            (Stuff::Glass, "Stained Glass"),
        ],
    };
    for &(stuff, name) in made {
        let next = lib
            .built_in(name)
            .map(|m| SlotAssignment::new(m.id, m.default_scale));
        slots.paint(stuff.target(), next, STUFF, false);
    }
    slots.faces.base = STUFF;
    slots
}

impl Design {
    /// Whether it has leaves to open.
    pub fn opens(&self) -> bool {
        matches!(self, Self::Casement(_))
    }

    /// The size it takes when it is given another: a rose is as high as it
    /// is wide, and a pointed head needs room.
    pub fn fit(&self, was: Vec2, size: Vec2) -> Vec2 {
        match self {
            Self::Casement(_) => size,
            Self::Lights(_) => size.with_y(size.y.max(size.x * 0.75)),
            Self::Rose(_) if size.x != was.x => Vec2::splat(size.x),
            Self::Rose(_) => Vec2::splat(size.y),
        }
    }

    pub fn named(key: &str) -> Option<Self> {
        Self::all().into_iter().find(|d| d.key() == key)
    }

    /// The settings by name, for a project.
    pub fn save(&self) -> Saved {
        Saved {
            kind: self.key().into(),
            settings: self
                .params()
                .iter()
                .zip(self.numbers())
                .map(|(p, value)| Setting {
                    key: p.key.into(),
                    value,
                })
                .collect(),
        }
    }

    /// `None` for a design this build doesn't have. Settings it doesn't know
    /// are left out, and those not saved stay as they come.
    pub fn load(saved: &Saved) -> Option<Self> {
        let design = Self::named(&saved.kind)?;
        let mut numbers = design.numbers();
        for (p, n) in design.params().iter().zip(&mut numbers) {
            if let Some(s) = saved.settings.iter().find(|s| s.key == p.key)
                && s.value.is_finite()
            {
                *n = s.value;
            }
        }
        Some(design.with(&numbers))
    }

    /// All of it as one mesh, to show before it is placed.
    pub fn whole(&self, size: Vec2, depths: [f32; 2]) -> MeshData {
        let mut all = MeshData::default();
        for (_, m) in self.meshes(size, depths, 0.0) {
            let base = all.positions.len() as u32;
            all.positions.extend(m.positions);
            all.normals.extend(m.normals);
            all.uvs.extend(m.uvs);
            all.indices.extend(m.indices.iter().map(|i| i + base));
        }
        all
    }

    /// Its picture in the library, in the colours it comes in.
    pub fn picture(&self, side: usize) -> preview::Picture {
        let [w, h, _] = self.size();
        let mut pieces: Vec<preview::Piece> = self
            .meshes(Vec2::new(w, h), [0.35, 0.0], 0.0)
            .into_iter()
            .flat_map(|(stuff, m)| by_colour(m).map(move |(tint, m)| (stuff, tint, m)))
            .map(|(stuff, tint, m)| {
                let corner = |i: u32| {
                    let i = i as usize;
                    preview::Corner {
                        position: m.positions[i].into(),
                        normal: m.normals[i].into(),
                        uv: m.uvs[i].into(),
                    }
                };
                let (color, roughness, opacity) = match stuff {
                    Stuff::Wood if self.opens() => ([0.72, 0.71, 0.66], 0.45, 1.0),
                    Stuff::Glass if self.opens() => ([0.03, 0.05, 0.06], 0.05, 0.45),
                    Stuff::Glass => ([0.9; 3], 0.1, 0.9),
                    Stuff::Wood | Stuff::Stone => ([0.6, 0.53, 0.4], 0.9, 1.0),
                    Stuff::Metal => ([0.01, 0.01, 0.012], 0.5, 1.0),
                    Stuff::Cloth => ([0.6, 0.54, 0.44], 0.95, 1.0),
                };
                preview::Piece {
                    look: preview::Look {
                        color: Vec3::from(color) * tint,
                        roughness,
                        opacity,
                        ..default()
                    },
                    triangles: m
                        .indices
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .map(|t| t.map(corner))
                        .collect(),
                }
            })
            .collect();
        // Glass last, over what is behind it.
        pieces.sort_by_key(|p| p.look.opacity < 1.0);
        preview::model(side, &pieces)
    }

    /// The meshes for an opening of `size` in a wall so thick, whose cladding
    /// stands so far out of its front, about the middle of the opening; Z
    /// points out of the front.
    pub fn meshes(&self, size: Vec2, depths: [f32; 2], swing: f32) -> Vec<(Stuff, MeshData)> {
        let mut kit = make::Maker::default();
        self.build(&mut kit, size, depths, swing);
        let shift = Vec3::new(0.0, -size.y * 0.5, depths[0] * 0.5);
        Stuff::ALL
            .into_iter()
            .zip(kit.meshes)
            .filter(|(_, m)| !m.indices.is_empty())
            .map(|(stuff, mut m)| {
                for p in &mut m.positions {
                    *p = (Vec3::from(*p) + shift).to_array();
                }
                (stuff, m)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Every edge of a mesh is used as often one way as the other, seen by
    /// position: nothing is open or turned inside out.
    fn open_edges(m: &MeshData) -> usize {
        let key = |i: u32| m.positions[i as usize].map(|c| (c * 2e4).round() as i64);
        let mut edges: HashMap<_, i32> = HashMap::new();
        for t in m.indices.chunks_exact(3) {
            for k in 0..3 {
                let (a, b) = (key(t[k]), key(t[(k + 1) % 3]));
                if a < b {
                    *edges.entry((a, b)).or_default() += 1;
                } else if b < a {
                    *edges.entry((b, a)).or_default() -= 1;
                }
            }
        }
        edges.values().filter(|n| **n != 0).count()
    }

    #[test]
    fn designs_are_sound_at_every_size() {
        for design in Design::all() {
            let [w, h, _] = design.size();
            for (size, depths, swing) in [
                (Vec2::new(w, h), [0.4, 0.0], 0.0),
                (Vec2::new(w * 0.45, h * 0.5), [0.15, 0.03], 0.0),
                (Vec2::new(w * 2.2, h * 1.5), [0.7, 0.1], -60.0),
            ] {
                for (stuff, m) in design.meshes(size, depths, swing) {
                    let what = format!("{} {stuff:?} {size}", design.key());
                    println!("{what}: {} triangles", m.indices.len() / 3);
                    assert!(m.indices.len() / 3 < 120_000, "{what}: too heavy");
                    assert!(
                        m.positions.iter().flatten().all(|c| c.is_finite()),
                        "{what}"
                    );
                    assert!(m.normals.iter().flatten().all(|c| c.is_finite()), "{what}");
                    let mut against = Vec::new();
                    for t in m.indices.chunks_exact(3) {
                        let p = [t[0], t[1], t[2]].map(|i| Vec3::from(m.positions[i as usize]));
                        let n = [t[0], t[1], t[2]]
                            .map(|i| Vec3::from(m.normals[i as usize]))
                            .iter()
                            .sum::<Vec3>();
                        let face = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
                        if face.dot(n) < -0.2 {
                            against.push((p[0], face, n));
                        }
                    }
                    assert!(
                        against.is_empty(),
                        "{what}: {} turned against their shading: {:.3?}",
                        against.len(),
                        &against[..against.len().min(6)]
                    );
                    if !matches!(stuff, Stuff::Glass | Stuff::Cloth) {
                        assert_eq!(open_edges(&m), 0, "{what}: open");
                    }
                }
            }
        }
    }

    #[test]
    fn settings_come_back_as_they_were() {
        for d in Design::all() {
            assert_eq!(Design::named(d.key()), Some(d));
            assert_eq!(d.with(&d.numbers()), d);
            assert_eq!(Design::load(&d.save()), Some(d));
        }
    }
}
