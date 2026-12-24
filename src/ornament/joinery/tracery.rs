//! Gothic windows that stand in an opening of their own shape: upright
//! lights under a pointed head, and round roses. The stone and the panes are
//! those of [`super::super::Tracery`].

use bevy::prelude::*;

use super::super::{Kind, Ornament, TraceryKind, part};
use super::make::{Maker, Stuff};
use crate::walls::openings::{Head, Opening};

/// How far the surround reaches into the wall round it.
const LAP: f32 = 0.012;

part! {
    Lights {
        lights: u32 = 2, Kind::Count, 1..=8, "Lights", "Upright lights side by side; an even number is grouped in pairs";
        head: f32 = 0.9, Kind::Ratio, 0.5..=1.5, "Head", "Height of the arched head over the width: 0.5 is round, more is sharper";
        foils: u32 = 4, Kind::Count, 0..=8, "Foils", "Leaves in every small circle: 3 a trefoil, 4 a quatrefoil; below 3 none";
        frame: f32 = 0.1, Kind::Metres, 0.03..=1.0, "Frame", "Width of the surround";
        bar: f32 = 0.055, Kind::Metres, 0.02..=0.5, "Bar", "Width of the bars";
        depth: f32 = 0.2, Kind::Metres, 0.1..=1.0, "Depth", "Depth of the stone, front to back";
        colour: u32 = 1, Kind::Choice(&["Plain", "Blue and red", "Gold and green"]), 0.0..=2.0, "", "Colours of the panes, over their material";
    }
}

part! {
    Rose {
        petals: u32 = 12, Kind::Count, 3..=24, "Petals", "Petals round the hub";
        rings: u32 = 2, Kind::Count, 1..=3, "Rings", "Rings of petals; the outer ones have twice as many";
        hub: f32 = 0.18, Kind::Ratio, 0.05..=0.5, "Hub", "Size of the hub, against the radius";
        foils: u32 = 4, Kind::Count, 0..=8, "Foils", "Leaves in every small circle: 3 a trefoil, 4 a quatrefoil; below 3 none";
        frame: f32 = 0.1, Kind::Metres, 0.03..=1.0, "Frame", "Width of the surround";
        bar: f32 = 0.05, Kind::Metres, 0.02..=0.5, "Bar", "Width of the bars";
        depth: f32 = 0.2, Kind::Metres, 0.1..=1.0, "Depth", "Depth of the stone, front to back";
        colour: u32 = 1, Kind::Choice(&["Plain", "Blue and red", "Gold and green"]), 0.0..=2.0, "", "Colours of the panes, over their material";
    }
}

/// Fills the middle of a wall so thick with a window, its foot at `y`.
fn fill(kit: &mut Maker, window: super::super::Tracery, y: f32, deep: f32) {
    let part = Ornament::from(window);
    let mass = part.build(0);
    let shades = mass.smooth();
    let (first, colours) = part.second_from().unwrap_or((usize::MAX, Vec::new()));
    let shift = Vec3::new(0.0, y, -deep * 0.5);
    for (f, (face, shade)) in mass.faces.iter().zip(&shades).enumerate() {
        let points: Vec<Vec3> = face.iter().map(|&i| mass.vertices[i as usize]).collect();
        let (normal, triangles) = crate::solid::triangles(&points);
        // The stone is the object's own mesh.
        let stuff = if f >= first {
            Stuff::Glass
        } else {
            Stuff::Wood
        };
        let mesh = &mut kit.meshes[stuff as usize];
        for t in triangles {
            let base = mesh.positions.len() as u32;
            for i in t {
                mesh.positions.push((points[i] + shift).to_array());
                mesh.normals.push(shade[i].to_array());
                mesh.uvs
                    .push(crate::uv::project(points[i], normal).to_array());
                if f >= first {
                    mesh.colors.push(colours[f]);
                }
            }
            mesh.indices.extend([base, base + 1, base + 2]);
        }
    }
}

/// Of the wall's depth, what the stone may take.
fn within(depth: f32, deep: f32) -> f32 {
    depth.min(deep - 0.03).max(0.1)
}

impl Lights {
    /// The rise of its head over its width, in an opening of `size`.
    fn rise(&self, size: Vec2) -> f32 {
        self.head.min(size.y / size.x.max(0.01)).max(0.5)
    }

    pub(super) fn cut(&self, size: Vec2, opening: &mut Opening) {
        (opening.head, opening.rise) = (Head::Pointed, self.rise(size));
    }

    pub(super) fn build(&self, kit: &mut Maker, size: Vec2, [deep, _]: [f32; 2], _: f32) {
        // The arcs of the head keep their centres, further out.
        let half = size.x * 0.5;
        let rise = self.rise(size) * size.x;
        let radius = (half * half + rise * rise) / (2.0 * half);
        let wider = ((radius + LAP).powi(2) - (radius - half).powi(2)).sqrt();
        let width = size.x + 2.0 * LAP;
        let window = super::super::Tracery {
            kind: TraceryKind::Lights,
            width,
            height: size.y - rise + wider + LAP,
            head: wider / width,
            lights: self.lights,
            foils: self.foils,
            frame: self.frame + LAP,
            bar: self.bar,
            depth: within(self.depth, deep),
            colour: self.colour,
            ..default()
        };
        fill(kit, window, -LAP, deep);
    }
}

impl Rose {
    pub(super) fn cut(&self, _: Vec2, opening: &mut Opening) {
        opening.head = Head::Circle;
    }

    pub(super) fn build(&self, kit: &mut Maker, size: Vec2, [deep, _]: [f32; 2], _: f32) {
        let window = super::super::Tracery {
            kind: TraceryKind::Rose,
            width: size.x + 2.0 * LAP,
            petals: self.petals,
            rings: self.rings,
            hub: self.hub,
            foils: self.foils,
            frame: self.frame + LAP,
            bar: self.bar,
            depth: within(self.depth, deep),
            colour: self.colour,
            ..default()
        };
        fill(kit, window, -LAP, deep);
    }
}
