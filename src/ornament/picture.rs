//! Pictures of ornaments for the asset library.

use bevy::prelude::*;

use super::{Ornament, OrnamentKind, PLAIN};
use crate::preview::{self, Corner, Look, Piece};

/// What stands in for a kind's two materials: linear colour, roughness and
/// how much of what is behind it is covered.
type Stuff = ([f32; 3], f32, f32);

const STONE: Stuff = ([0.62, 0.55, 0.43], 0.85, 1.0);
const LEAD: Stuff = ([0.24, 0.26, 0.29], 0.45, 1.0);
const GLASS: Stuff = ([0.02, 0.032, 0.04], 0.08, 1.0);

/// The first and second material of a kind, as its picture shows them.
fn stuffs(kind: OrnamentKind) -> [Stuff; 2] {
    match kind {
        OrnamentKind::Dome => [([0.1, 0.12, 0.15], 0.6, 1.0), LEAD],
        OrnamentKind::Awning => [
            ([0.3, 0.035, 0.03], 0.95, 1.0),
            ([0.75, 0.7, 0.6], 0.95, 1.0),
        ],
        OrnamentKind::Window => [STONE, ([0.8, 0.8, 0.8], 0.1, 0.9)],
        OrnamentKind::FrenchWindow | OrnamentKind::Dormer | OrnamentKind::ShopArch => {
            [STONE, GLASS]
        }
        _ => [STONE, ([0.75, 0.75, 0.75], 0.6, 1.0)],
    }
}

impl Ornament {
    pub(crate) fn picture(&self, side: usize) -> preview::Picture {
        let mass = self.build(0);
        let shades = mass.smooth();
        let (first, colours) = self.second_from().unwrap_or((mass.faces.len(), Vec::new()));
        let mut pieces: Vec<(usize, [f32; 4], Vec<[Corner; 3]>)> = Vec::new();
        for (f, (face, shade)) in mass.faces.iter().zip(&shades).enumerate() {
            let second = usize::from(f >= first);
            let colour = colours.get(f).copied().unwrap_or(PLAIN);
            let points: Vec<Vec3> = face.iter().map(|&i| mass.vertices[i as usize]).collect();
            let at = match pieces.iter().position(|p| p.0 == second && p.1 == colour) {
                Some(at) => at,
                None => {
                    pieces.push((second, colour, Vec::new()));
                    pieces.len() - 1
                }
            };
            for t in crate::solid::triangles(&points).1 {
                pieces[at].2.push(t.map(|i| Corner {
                    position: points[i],
                    normal: shade[i],
                    uv: Vec2::ZERO,
                }));
            }
        }
        let stuffs = stuffs(self.kind());
        let mut pieces: Vec<Piece> = pieces
            .into_iter()
            .map(|(second, tint, triangles)| {
                let (color, roughness, opacity) = stuffs[second];
                Piece {
                    look: Look {
                        color: Vec3::from(color) * Vec4::from(tint).truncate(),
                        roughness,
                        opacity,
                        ..default()
                    },
                    triangles,
                }
            })
            .collect();
        // Glass last, over what is behind it.
        pieces.sort_by_key(|p| p.look.opacity < 1.0);
        preview::model(side, &pieces)
    }
}
