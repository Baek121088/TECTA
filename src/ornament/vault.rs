//! Rib vaults: webs of stone between arched ribs, in four parts to a bay or
//! in six with a rib across the middle.

use bevy::prelude::*;
use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, PI};

use super::kit::{Kit, v};
use super::shape::{arch, arch_in, band, slab};
use super::{Kind, Piece, part};
use crate::solid::{Solid, newell};

part! {
    /// The origin is the middle of the vault at the height its arches
    /// spring from; the bays follow one another along Z.
    RibVault {
        width: f32 = 4.0, Kind::Metres, 0.5..=40.0, "W", "Width between the walls";
        bay: f32 = 3.4, Kind::Metres, 0.5..=40.0, "Bay", "Length of one bay along the building";
        bays: u32 = 1, Kind::Count, 1..=24, "Bays", "Bays in a row, sharing their ribs";
        six: bool = false, Kind::Switch, 0.0..=1.0, "Six parts", "A rib across the middle of every bay, as over the nave of Notre-Dame; off: four parts";
        crown: f32 = 2.9, Kind::Metres, 0.2..=40.0, "Crown", "Height of the boss above the springing";
        cross: f32 = 2.7, Kind::Metres, 0.2..=40.0, "Cross", "Height of the arches across the vault";
        side: f32 = 2.6, Kind::Metres, 0.2..=40.0, "Side", "Height of the arches along the walls";
        web: f32 = 0.14, Kind::Metres, 0.03..=1.5, "Web", "Thickness of the vault between the ribs";
        rib: f32 = 0.2, Kind::Metres, 0.03..=2.0, "Rib W", "Width of a rib";
        drop: f32 = 0.22, Kind::Metres, 0.03..=2.0, "Rib D", "How far a rib hangs below the vault";
        ends: bool = true, Kind::Switch, 0.0..=1.0, "End ribs", "Ribs across both ends; off where another vault carries on";
        walls: bool = true, Kind::Switch, 0.0..=1.0, "Wall ribs", "Ribs along both walls";
        bosses: bool = true, Kind::Switch, 0.0..=1.0, "Bosses", "A carved stone where the ribs cross";
        corbels: bool = true, Kind::Switch, 0.0..=1.0, "Corbels", "A block under every springing";
        detail: u32 = 14, Kind::Count, 4..=32, "Detail", "Courses from springing to crown";
    }
}

/// How far apart the faces of ribs that meet are, for each level.
const STEP: f32 = 0.0002;

/// The least rise of an arch of half span `a`: flatter ones would fold
/// their ribs over.
fn risen(a: f32, rise: f32) -> f32 {
    rise.max(a * 0.5)
}

impl RibVault {
    fn length(&self) -> f32 {
        self.bay * self.bays.max(1) as f32
    }

    pub(super) fn footprint(&self) -> (Vec<Vec2>, f32) {
        let (x, z) = (self.width * 0.5, self.length() * 0.5);
        let outline = [(-x, -z), (x, -z), (x, z), (-x, z)].map(|(x, z)| Vec2::new(x, z));
        (outline.to_vec(), self.crown + self.web)
    }

    pub(super) fn dragged(self, d: Vec2) -> (Self, f32, f32) {
        // Corner to corner, keeping the pitch of the arches.
        let k = d.x.abs() / self.width;
        let part = Self {
            width: d.x.abs(),
            bay: d.y.abs() / self.bays.max(1) as f32,
            crown: self.crown * k,
            cross: self.cross * k,
            side: self.side * k,
            ..self
        };
        (part, 0.5, 0.0)
    }

    pub(super) fn pieces(&self) -> Vec<Piece> {
        let hw = self.width * 0.5;
        let hb = self.bay * 0.5;
        let bays = self.bays.max(1);
        let start = -self.length() * 0.5;
        let crown = risen(Vec2::new(hw, hb).length(), self.crown);
        let mut web = Web::default();
        let mut out = Vec::new();
        for b in 0..bays {
            let c = Vec2::new(0.0, start + (b as f32 + 0.5) * self.bay);
            for sx in [-1.0, 1.0] {
                let wall = c.x + sx * hw;
                for sz in [-1.0, 1.0] {
                    let p = Vec2::new(wall, c.y + sz * hb);
                    // Toward the end of the bay, then along the wall.
                    let across = risen(hw, self.cross);
                    web.cell(self, p, Vec2::new(c.x, p.y), across, c, crown);
                    let reach = if self.six { hb * 0.5 } else { hb };
                    let m = Vec2::new(wall, p.y - sz * reach);
                    let side = risen(reach, self.side);
                    web.cell(self, p, m, side, c, crown);
                    if self.six {
                        web.cell(self, Vec2::new(wall, c.y), m, side, c, crown);
                    }
                }
                if self.walls {
                    let arches = if self.six { 2 } else { 1 };
                    let span = self.bay / arches as f32;
                    for i in 0..arches {
                        let z = c.y - hb + i as f32 * span;
                        let (from, to) = (Vec2::new(wall, z), Vec2::new(wall, z + span));
                        let side = risen(span * 0.5, self.side);
                        // Only the half inside the wall's face.
                        out.push(self.rib(
                            from,
                            to,
                            side,
                            0.7,
                            Some(sx > 0.0),
                            1 + (b * arches + i) % 4 + 4 * u32::from(sx > 0.0),
                        ));
                    }
                }
                let half = Vec2::new(sx * hw, hb);
                out.push(self.rib(
                    c - half,
                    c + half,
                    crown,
                    1.0,
                    None,
                    16 + u32::from(sx > 0.0),
                ));
            }
            if self.six {
                let half = Vec2::new(hw, 0.0);
                out.push(self.rib(c - half, c + half, crown, 1.0, None, 18));
            }
            if self.bosses {
                out.extend(self.boss(c, crown));
            }
        }
        for b in 0..=bays {
            if !self.ends && (b == 0 || b == bays) {
                continue;
            }
            let c = Vec2::new(0.0, start + b as f32 * self.bay);
            let half = Vec2::new(hw, 0.0);
            out.push(self.rib(
                c - half,
                c + half,
                risen(hw, self.cross),
                1.25,
                None,
                19 + b % 2,
            ));
        }
        if self.corbels {
            let parts = if self.six { 2 } else { 1 };
            for i in 0..=bays * parts {
                for sx in [-1.0, 1.0] {
                    out.extend(self.corbel(
                        sx,
                        start + i as f32 * self.bay / parts as f32,
                        self.bay / parts as f32,
                    ));
                }
            }
        }
        out.insert(0, Piece::stone(web.close(self.web)));
        out
    }

    /// How far ribs hang below the web, kept within the arches they follow.
    fn hang(&self, half_span: f32) -> f32 {
        self.drop.min(half_span * 0.2)
    }

    /// An arched rib between two springings, `scale` times the usual size.
    /// `half` keeps only the part left or right of its line. Ribs that meet
    /// need a `level` each: they sink and widen by that many [`STEP`]s, so
    /// that where they run into one another no faces share a plane.
    fn rib(
        &self,
        from: Vec2,
        to: Vec2,
        rise: f32,
        scale: f32,
        half: Option<bool>,
        level: u32,
    ) -> Piece {
        let a = from.distance(to) * 0.5;
        let along = (to - from).normalize();
        let across = Vec2::new(-along.y, along.x);
        let middle = from.midpoint(to);
        let step = level as f32 * STEP;
        // No wider than the room it has: ribs of one kind stand `bay` apart,
        // and a rib on a wall must stop short of the other wall's.
        let room = if half.is_some() {
            self.width * 0.45
        } else {
            let gap = if self.six && along.y.abs() < 1e-6 {
                0.5
            } else {
                1.0
            };
            self.bay * along.x.abs() * gap * 0.45
        };
        let w = (self.rib * scale * 0.5).min(a * 0.3).min(room) + step;
        let d = self.hang(a) * scale.min(1.1);
        let up = self.web * 0.5;
        // A roll between two hollows.
        let r = (w * 0.46).min(d * 0.26);
        let mut section = vec![v(up, w), v(-d * 0.3, w)];
        section.extend([0.25f32, 0.6, 1.0].map(|t| {
            let (sin, cos) = (FRAC_PI_2 * t).sin_cos();
            v(-d * (0.34 + 0.22 * sin), w - (w - r) * (1.0 - cos) * 0.96)
        }));
        section.extend([100.0f32, 65.0, 38.0, 13.0].map(|a| {
            let (sin, cos) = a.to_radians().sin_cos();
            v(-d + r - r * cos, r * sin)
        }));
        match half {
            None => {
                let other: Vec<Vec2> = section.iter().rev().map(|p| Vec2::new(p.x, -p.y)).collect();
                section.extend(other);
            }
            Some(left) => {
                section.extend([Vec2::new(-d, 0.0), Vec2::new(up, 0.0)]);
                if !left {
                    for p in &mut section {
                        p.y = -p.y;
                    }
                }
            }
        }
        let n = self.detail.max(4) as usize;
        Piece::stone(band(
            &section,
            |o| arch(a, rise, o, n),
            false,
            |p, s| {
                // A half rib's back is flush with the wall's face, as the
                // web's edge is: it lies a little inside the wall instead, by level.
                let s = if half.is_some() && s == 0.0 {
                    -from.x.signum() * (step + STEP)
                } else {
                    s
                };
                let q = middle + along * p.x + across * s;
                Vec3::new(q.x, p.y - step, q.y)
            },
        ))
    }

    /// A moulded disc with a flower of leaves and a bud hanging under it.
    fn boss(&self, c: Vec2, crown: f32) -> Vec<Piece> {
        // Clear of the next bay's boss.
        let r = (self.rib * 1.1).min(self.bay.min(self.width) * 0.45);
        let d = self.hang(self.width.min(self.bay) * 0.5) * 1.1;
        let mut kit = Kit::default();
        let line = [
            (0.5, -1.16),
            (0.8, -1.14),
            (0.93, -1.08),
            (0.98, -1.0),
            (0.93, -0.92),
            (0.86, -0.88),
            (0.9, -0.84),
            (1.0, -0.8),
            (1.0, -0.6),
        ];
        let mut line = line.map(|(a, y)| v(a * r, crown + y * d)).to_vec();
        line.push(v(r, crown + self.web * 0.5));
        kit.lathe(c.x, c.y, &line, 24);
        let under = crown - d * 1.16;
        let drop = (d * 0.3).min(r * 0.4);
        for k in 0..8 {
            let q = Vec2::from_angle(FRAC_PI_2 * (k as f32 + 0.5) / 2.0);
            let low = under - (k % 2) as f32 * 0.0008;
            let spine: Vec<Vec3> = (0..=8)
                .map(|i| {
                    let t = i as f32 / 8.0;
                    let p = c + q * r * (0.14 + 0.78 * t);
                    let y = low - drop * (0.2 + 0.7 * (PI * (0.12 + 0.8 * t)).sin());
                    Vec3::new(p.x, y, p.y)
                })
                .collect();
            let side = Vec3::new(q.x, 0.0, q.y).cross(Vec3::Y);
            kit.leaf(&spine, side, r * 0.46, 2);
        }
        kit.lump(
            Vec3::new(c.x, under - drop * 0.7, c.y),
            Vec3::new(r * 0.24, drop * 0.8, r * 0.24),
        );
        kit.done(0.0)
    }

    /// A leaf capital under a springing, its back flush with the wall's face.
    fn corbel(&self, side: f32, z: f32, spacing: f32) -> Vec<Piece> {
        // Short of the other side's corbel, which has the same sides.
        let out = (self.hang(self.width.min(self.bay) * 0.5) * 1.5 + self.rib * 0.5)
            .min(self.width * 0.45);
        // Narrower than the gap to the next, or the two would overlap.
        let (w, tall) = ((self.rib * 0.95).min(spacing * 0.45), out * 1.6);
        let x = |reach: f32| side * (self.width * 0.5 - reach);
        let place = |p: Vec2, t: f32| Vec3::new(p.x, p.y, z + t);
        let abacus = [
            (0.0, 0.0),
            (1.0, 0.0),
            (1.0, -0.07),
            (0.97, -0.085),
            (0.93, -0.11),
            (0.86, -0.13),
            (0.86, -0.155),
            (0.0, -0.155),
        ]
        .map(|(a, y)| v(x(a * out), y * tall));
        let bell = |t: f32| {
            let (sin, cos) = (FRAC_PI_2 * t).sin_cos();
            v(
                0.16 + 0.64 * (1.0 - sin).powf(0.8),
                -0.15 - 0.72 * (1.0 - cos * 0.6 - 0.4 * (1.0 - t)),
            )
        };
        // Its back lies a little deeper than the slab's over it.
        let mut block = vec![v(x(-0.0025), -0.15 * tall)];
        block.extend((0..=8).map(|i| {
            let p = bell(i as f32 / 8.0);
            v(x(p.x * out), p.y * tall)
        }));
        block.extend([
            v(x(out * 0.24), -0.9 * tall),
            v(x(out * 0.24), -0.94 * tall),
            v(x(out * 0.1), -tall),
            v(x(-0.0025), -tall),
        ]);
        let mut kit = Kit::default();
        kit.add(slab(&abacus, -w, w, place));
        kit.add(slab(&block, -w * 0.72, w * 0.72, place));
        // Three leaves up the bell, curling out under the abacus.
        for k in [-1.0f32, 0.0, 1.0] {
            let spine: Vec<Vec3> = (0..=10)
                .map(|i| {
                    let t = i as f32 / 10.0;
                    let p = bell(1.0 - t);
                    let curl = 0.05 + 0.13 * t.powi(3);
                    let y = p.y - 0.1 * t.powi(4);
                    Vec3::new(x((p.x + curl) * out), y * tall, z + k * w * 0.48)
                })
                .collect();
            let wide = w * if k == 0.0 { 0.66 } else { 0.5 };
            // Its rib looks away from the wall.
            kit.leaf(&spine, Vec3::Z * side, wide, 3);
        }
        kit.done(0.0)
    }
}

/// The underside of the webs, shared by all bays.
#[derive(Default)]
struct Web {
    points: Vec<Vec3>,
    near: HashMap<(i32, i32), Vec<u32>>,
    triangles: Vec<[u32; 3]>,
}

impl Web {
    fn point(&mut self, p: Vec3) -> u32 {
        const CELL: f32 = 0.01;
        let key = |v: f32| (v / CELL).floor() as i32;
        let (kx, kz) = (key(p.x), key(p.z));
        for dx in -1..=1 {
            for dz in -1..=1 {
                if let Some(ids) = self.near.get(&(kx + dx, kz + dz))
                    && let Some(&i) = ids
                        .iter()
                        .find(|&&i| self.points[i as usize].distance_squared(p) < 1e-8)
                {
                    return i;
                }
            }
        }
        let i = self.points.len() as u32;
        self.points.push(p);
        self.near.entry((kx, kz)).or_default().push(i);
        i
    }

    /// Half a web: from the springing `p` up, between the arch toward `m`
    /// on the bay's edge and the rib toward the boss `c`. Level courses run
    /// straight from one to the other.
    fn cell(&mut self, vault: &RibVault, p: Vec2, m: Vec2, rise: f32, c: Vec2, crown: f32) {
        let n = vault.detail.max(4);
        let at = |to: Vec2, rise: f32, s: f32| {
            let a = p.distance(to);
            let q = if s >= 1.0 {
                to
            } else {
                p + (to - p) * (arch_in(a, rise, s) / a)
            };
            Vec3::new(q.x, rise * s, q.y)
        };
        let row: Vec<(u32, u32)> = (0..=n)
            .map(|i| {
                let s = if i == n {
                    1.0
                } else {
                    (FRAC_PI_2 * i as f32 / n as f32).sin()
                };
                (self.point(at(m, rise, s)), self.point(at(c, crown, s)))
            })
            .collect();
        for w in row.windows(2) {
            let ((a0, b0), (a1, b1)) = (w[0], w[1]);
            self.triangle([a0, a1, b1]);
            if a0 != b0 {
                self.triangle([a0, b1, b0]);
            }
        }
    }

    /// Adds a triangle facing down.
    fn triangle(&mut self, t: [u32; 3]) {
        let n = newell(&t.map(|i| self.points[i as usize]));
        self.triangles
            .push(if n.y > 0.0 { [t[2], t[1], t[0]] } else { t });
    }

    /// The web `thick` metres through, square to its surface. The top lies
    /// straight above the underside, so the two never cross however steep
    /// the web is; over a springing it fills up, as the solid stone there
    /// does.
    fn close(self, thick: f32) -> Solid {
        let count = self.points.len() as u32;
        let mut normals = vec![Vec3::ZERO; self.points.len()];
        let mut edges = HashSet::new();
        for t in &self.triangles {
            let n = newell(&t.map(|i| self.points[i as usize]));
            for k in 0..3 {
                normals[t[k] as usize] += n;
                edges.insert((t[k], t[(k + 1) % 3]));
            }
        }
        let mut vertices = self.points;
        for (i, n) in normals.iter().enumerate() {
            let level = (-n.normalize_or_zero().y).max(0.2);
            vertices.push(vertices[i] + Vec3::Y * (thick / level));
        }
        let mut faces: Vec<Vec<u32>> = Vec::new();
        for t in &self.triangles {
            faces.push(t.to_vec());
            faces.push(t.iter().rev().map(|i| i + count).collect());
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                if !edges.contains(&(b, a)) {
                    faces.push(vec![b, a, a + count, b + count]);
                }
            }
        }
        (vertices, faces)
    }
}
