//! What stands on a roof: the joinery, leadwork and masonry of dormers,
//! gable windows, roof windows and chimneys.
//!
//! X runs across the slope, Y up and Z out of the front, from the middle of
//! the part's foot; a roof window lies in the XY plane instead.

use bevy::prelude::*;
use std::f32::consts::{PI, TAU};

use super::casement::{self, cornice};
use super::make::{End, Maker, Profile, Stuff, cyma, quarter, v};
use crate::walls::geometry::MeshData;

/// What a piece of a roof part looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    /// As the walls of the part.
    Wall,
    Paint,
    Glass,
    Lead,
    Iron,
    Stone,
    Clay,
    Cloth,
    /// The room behind the glass.
    Dark,
}

pub(crate) type Pieces = Vec<(Tone, MeshData)>;

#[derive(Default)]
struct Site {
    kit: Maker,
    out: Pieces,
}

impl Site {
    /// All made since the last time is of this tone; glass is always glass.
    fn done(&mut self, tone: Tone) {
        for (stuff, mesh) in Stuff::ALL
            .into_iter()
            .zip(std::mem::take(&mut self.kit.meshes))
        {
            if !mesh.indices.is_empty() {
                let tone = match stuff {
                    Stuff::Glass => Tone::Glass,
                    Stuff::Metal if tone == Tone::Paint => Tone::Iron,
                    _ => tone,
                };
                self.out.push((tone, mesh));
            }
        }
    }

    /// A flat sheet between two corners, facing out.
    fn sheet(&mut self, tone: Tone, min: Vec2, max: Vec2, z: f32) {
        let row = |y: f32| {
            [min.x, max.x]
                .map(|x| (Vec3::new(x, y, z), Vec3::Z, v(x, y)))
                .to_vec()
        };
        self.kit.grid(Stuff::Wood, &[row(min.y), row(max.y)], false);
        self.done(tone);
    }

    /// Curtains drawn to the sides, close behind the glass.
    fn curtains(&mut self, min: Vec2, max: Vec2, z: f32) {
        const COLS: usize = 36;
        let wide = (max.x - min.x) * 0.24;
        let folds = (wide / 0.045).round().max(3.0);
        for s in [-1.0f32, 1.0] {
            let edge = if s < 0.0 { min.x } else { max.x };
            let row = |t: f32| -> Vec<(Vec3, Vec3, Vec2)> {
                (0..=COLS)
                    .map(|i| {
                        let u = i as f32 / COLS as f32;
                        let a = TAU * folds * u;
                        let n = Vec3::new(s * a.cos() * 1.3, 0.0, 1.0).normalize();
                        let hang = wide * (0.72 + 0.28 * t);
                        (
                            Vec3::new(
                                edge - s * hang * u,
                                min.y + (max.y - min.y) * t,
                                z + 0.008 * a.sin(),
                            ),
                            n,
                            v(u, t),
                        )
                    })
                    .collect()
            };
            self.kit
                .grid(Stuff::Cloth, &[row(0.0), row(0.5), row(1.0)], false);
        }
        self.done(Tone::Cloth);
    }

    /// Lead over the tiles below a front, dressed down the slope.
    fn apron(&mut self, half: f32, z: f32, out: Vec3, slope: f32, raise: f32) {
        // A place so far down the tiles and over them.
        let k = (1.0 + slope * slope).sqrt();
        let (down, over) = (v(1.0, -slope) / k, v(slope, 1.0) / k);
        let foot = v(z, raise - z * slope);
        let on = |a: f32, up: f32| foot + down * a + over * up;
        let line = [
            v(z - 0.004, raise - z * slope - 0.04 * k),
            v(z - 0.004, raise - z * slope + 0.11),
            v(z + 0.004, raise - z * slope + 0.11),
            on(0.02, 0.014),
            on(0.16, 0.005),
            on(0.165, 0.0),
            on(0.16, -0.005),
        ];
        self.kit.run(
            Stuff::Metal,
            &Profile::new(&line, 0.0015),
            [Vec3::NEG_X * (half + 0.1), Vec3::X * (half + 0.1)],
            [out, Vec3::Y],
            [End::Eased(0.002); 2],
        );
    }

    /// Lead along a cheek, up the slope from `z` for `long`.
    fn soaker(&mut self, x: f32, z: f32, long: f32, slope: f32, raise: f32) {
        let side = x.signum();
        let k = (1.0 + slope * slope).sqrt();
        let along = Vec3::new(0.0, slope, -1.0) / k;
        let normal = Vec3::new(0.0, 1.0, slope) / k;
        let r = raise / k;
        let line = [
            v(-0.004, r - 0.08),
            v(-0.004, r + 0.1),
            v(0.004, r + 0.1),
            v(0.006, r + 0.012),
            v(0.09, r + 0.006),
            v(0.096, r + 0.014),
            v(0.104, r + 0.006),
            v(0.104, r - 0.004),
            v(0.02, r - 0.02),
        ];
        let from = Vec3::new(x, -z * slope, z);
        self.kit.run(
            Stuff::Metal,
            &Profile::new(&line, 0.0015),
            [from, from + along * long * k],
            [Vec3::X * side, normal],
            [End::Eased(0.002); 2],
        );
    }

    /// Glazed leaves in an opening; its frame stands back by `INSET`.
    fn leaves(&mut self, light: Rect, fanlight: f32, pane: f32) {
        let at = Vec3::new(light.center().x, light.min.y, 0.0);
        let mut kit = Maker::default();
        casement::leaves(&mut kit, light.size(), INSET, fanlight, pane);
        for m in &mut kit.meshes {
            for p in &mut m.positions {
                *p = (Vec3::from(*p) + at).to_array();
            }
        }
        self.kit.meshes = kit.meshes;
        self.done(Tone::Paint);
        let (min, max) = (light.min + 0.03, light.max - 0.03);
        self.curtains(min, max, -INSET - 0.085);
        self.sheet(Tone::Dark, light.min - 0.02, light.max + 0.02, -BACK);
    }

    /// A sill that throws the rain off, its top at `y`.
    fn sill(&mut self, half: f32, y: f32, out: f32) {
        let mut line = vec![v(-INSET - 0.02, 0.012), v(out - 0.012, -0.002)];
        line.extend(quarter(v(out - 0.012, -0.002), v(out, -0.013), false, 4));
        line.extend([
            v(out, -0.032),
            v(out - 0.014, -0.032),
            v(out - 0.014, -0.027),
            v(out - 0.022, -0.027),
            v(out - 0.022, -0.036),
        ]);
        line.extend(cyma(v(out * 0.45, -0.038), v(0.006, -0.06), true, 5));
        line.push(v(-INSET - 0.02, -0.06));
        self.kit.run(
            Stuff::Wood,
            &Profile::new(&line, 0.002),
            [Vec3::new(-half, y, 0.0), Vec3::new(half, y, 0.0)],
            [Vec3::Z, Vec3::Y],
            [End::Eased(0.003); 2],
        );
    }
}

/// How far a window stands back, and the dark behind it.
const INSET: f32 = 0.022;
pub(crate) const BACK: f32 = 0.125;

/// The sizes of a dormer or cross gable that its joinery is set out from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Front {
    /// Across the walls.
    pub width: f32,
    /// From the roof to the dormer's own eaves; 0 for a cross gable.
    pub wall: f32,
    /// Rise of its roof over a run of one.
    pub pitch: f32,
    /// How far its roof reaches past the walls at the sides and in front.
    pub over: f32,
    pub nose: f32,
    /// Rise of the main roof over a run of one, and how far its covering
    /// stands out of it.
    pub slope: f32,
    pub raise: f32,
}

/// Where the leaves of a dormer window go, if there is room for them.
struct Set {
    light: Rect,
    cornice: f32,
    post: f32,
}

impl Front {
    /// The opening its front wall leaves for a window.
    pub fn light(&self) -> Option<Rect> {
        if self.wall > 0.0 {
            return self.set().map(|s| s.light);
        }
        let rise = self.width * 0.5 * self.pitch;
        let foot = (rise * 0.17).max(0.07 + self.raise + BACK * self.slope);
        let mut wide = (self.width * 0.24).clamp(0.4, 1.15);
        // Under the rakes, with room for the frame round it.
        let mut tall = (rise * 0.5).min(1.7);
        let room = |wide: f32| rise - foot - (wide * 0.5 + CASING * 1.6) * self.pitch - 0.1;
        if room(wide) < tall {
            wide = wide.min(self.width * 0.2);
            tall = tall.min(room(wide));
        }
        (tall > 0.3 && wide > 0.28).then(|| {
            Rect::from_corners(
                Vec2::new(-wide * 0.5, foot),
                Vec2::new(wide * 0.5, foot + tall),
            )
        })
    }

    fn set(&self) -> Option<Set> {
        let k = (self.width / 1.4).clamp(0.55, 1.25);
        let low = self.wall - self.over * self.pitch;
        let cornice = 0.11 * k;
        let post = 0.115 * k;
        let half = self.width * 0.5 - post;
        let foot = (0.075 + self.raise + BACK * self.slope).min(self.wall * 0.42);
        let head = low - cornice - 0.012;
        (head - foot > 0.28 && half > 0.13).then(|| Set {
            light: Rect::from_corners(Vec2::new(-half, foot), Vec2::new(half, head)),
            cornice,
            post,
        })
    }
}

/// Width of the frame round a gable window.
const CASING: f32 = 0.1;

/// The woodwork and lead of a dormer: pilasters under a cornice that turns
/// the corner, a pediment, and a pair of leaves over a weathered sill.
pub(crate) fn dormer(f: &Front) -> Pieces {
    let mut site = Site::default();
    let half = f.width * 0.5;
    let low = f.wall - f.over * f.pitch;
    let wood = Stuff::Wood;
    let set = f.set();
    // Where its eaves run into the roof.
    let back = low / f.slope + 0.04;
    if let Some(Set {
        light,
        cornice: tall,
        post,
        ..
    }) = set
    {
        let foot = low - tall;
        site.kit.follow(
            wood,
            &Profile::new(&cornice(tall, (f.over * 0.82).max(0.035), 0.03), 0.0015),
            &[
                Vec3::new(-half, foot, -back),
                Vec3::new(-half, foot, 0.0),
                Vec3::new(half, foot, 0.0),
                Vec3::new(half, foot, -back),
            ],
            &[Vec3::NEG_X, Vec3::Z, Vec3::X],
            Vec3::Y,
            [End::Cut; 2],
        );
        for s in [-1.0f32, 1.0] {
            let x = s * (half - post * 0.5);
            // Fluted, and round the corner a plain face.
            let w = post * 0.5;
            let mut line = vec![v(-w, -0.06), v(-w, 0.02), v(-w * 0.62, 0.02)];
            const FLUTES: usize = 3;
            let pitch = w * 1.24 / FLUTES as f32;
            for i in 0..FLUTES {
                let from = -w * 0.62 + pitch * i as f32;
                line.extend((1..8).map(|j| {
                    let t = j as f32 / 8.0;
                    v(
                        from + pitch * (0.08 + 0.84 * t),
                        0.02 - 0.011 * (PI * t).sin(),
                    )
                }));
                line.push(v(from + pitch, 0.02));
            }
            line.extend([v(w, 0.02), v(w, -0.06)]);
            let deep = -0.25;
            let axes = [Vec3::X, Vec3::Z];
            site.kit.run(
                wood,
                &Profile::new(&line, 0.0012),
                [Vec3::new(x, deep, 0.0), Vec3::new(x, foot + 0.01, 0.0)],
                axes,
                [End::Cut; 2],
            );
            let block = |kit: &mut Maker, y: [f32; 2], out: f32, ease: f32| {
                // Wraps the corner of the cheek.
                let inner = half - post - out * 0.3;
                let (a, b) = (s * inner, s * (half + out));
                kit.block(
                    wood,
                    Vec3::new(a.min(b), y[0], -post * 0.9 - out),
                    Vec3::new(a.max(b), y[1], 0.02 + out),
                    ease,
                );
            };
            // The return on the cheek.
            let (a, b) = (s * (half - 0.02), s * (half + 0.012));
            site.kit.block(
                wood,
                Vec3::new(a.min(b), deep, -post * 0.9),
                Vec3::new(a.max(b), foot + 0.01, 0.0195),
                0.002,
            );
            let base = (light.min.y * 0.9).max(0.1);
            block(&mut site.kit, [deep, base], 0.012, 0.003);
            block(&mut site.kit, [base, base + 0.018], 0.007, 0.004);
            let k = tall / 0.11;
            block(
                &mut site.kit,
                [foot - 0.075 * k, foot - 0.06 * k],
                0.007,
                0.003,
            );
            block(
                &mut site.kit,
                [foot - 0.028 * k, foot - 0.01 * k],
                0.01,
                0.003,
            );
            block(
                &mut site.kit,
                [foot - 0.012 * k, foot + 0.004],
                0.018,
                0.003,
            );
        }
        site.sill(light.max.x + 0.012, light.min.y, 0.05);
        // A raised field below it.
        let (a, b) = (0.05 + f.raise, light.min.y - 0.075);
        if b - a > 0.04 {
            site.kit.block(
                wood,
                Vec3::new(light.min.x + 0.05, a, -0.02),
                Vec3::new(light.max.x - 0.05, b, 0.012),
                0.005,
            );
        }
        site.done(Tone::Paint);
        let tall = light.height();
        site.leaves(light, if tall > 1.25 { 0.24 } else { 0.0 }, 0.36);
    }
    rakes(&mut site, half + f.over, low, f.pitch, f.nose * 0.88, 0.085);
    // The field of the pediment, with a boss.
    let rise = (half + f.over) * f.pitch;
    let field = rise - 0.2 - 0.05 * f.pitch;
    if field > 0.08 {
        let (y, w) = (low + 0.055, field / f.pitch);
        let line = [v(-w, y), v(w, y), v(0.0, y + field)];
        site.kit.run(
            wood,
            &Profile::new(&line, 0.0),
            [Vec3::Z * -0.02, Vec3::Z * 0.014],
            [Vec3::X, Vec3::Y],
            [End::Cut, End::Eased(0.007)],
        );
        let r = (field * 0.24).min(0.11);
        if r > 0.025 {
            boss(&mut site.kit, Vec3::new(0.0, y + field * 0.36, 0.012), r);
        }
    }
    site.done(Tone::Paint);
    site.apron(half, 0.02, Vec3::Z, f.slope, f.raise);
    for s in [-1.0f32, 1.0] {
        site.soaker(s * half, 0.02, low / f.slope, f.slope, f.raise);
    }
    if f.width > 0.95 {
        let ridge = low + rise + 0.05;
        let line = [
            v(0.03, -0.03),
            v(0.034, 0.05),
            v(0.045, 0.056),
            v(0.045, 0.066),
            v(0.022, 0.078),
            v(0.017, 0.1),
            v(0.022, 0.118),
            v(0.036, 0.134),
            v(0.041, 0.152),
            v(0.035, 0.171),
            v(0.02, 0.186),
            v(0.012, 0.2),
            v(0.008, 0.25),
            v(0.0, 0.3),
        ];
        site.kit.turned(
            Stuff::Metal,
            Vec3::new(0.0, ridge, f.nose - 0.05),
            Vec3::Y,
            &line,
            20,
        );
    }
    site.done(Tone::Lead);
    site.out
}

/// Mouldings under both verges of a gable, `half` wide to the outside, its
/// roof beginning at `low`; `out` is how far they reach.
fn rakes(site: &mut Site, half: f32, low: f32, pitch: f32, out: f32, deep: f32) {
    let k = out / 0.105;
    let mut line = vec![v(-deep, -0.03), v(-deep, 0.012 * k)];
    line.extend(cyma(
        v(-deep, 0.014 * k),
        v(-deep * 0.6, 0.045 * k),
        true,
        5,
    ));
    line.extend([
        v(-deep * 0.55, 0.048 * k),
        v(-deep * 0.55, 0.078 * k),
        v(-deep * 0.22, 0.078 * k),
    ]);
    line.extend(cyma(
        v(-deep * 0.2, 0.08 * k),
        v(-0.006, 0.103 * k),
        true,
        5,
    ));
    line.extend([v(0.002, 0.105 * k), v(0.002, -0.03)]);
    let n = Vec2::new(-pitch, 1.0).normalize();
    site.kit.follow(
        Stuff::Wood,
        &Profile::new(&line, 0.0015),
        &[
            Vec3::new(-half, low, 0.0),
            Vec3::new(0.0, low + half * pitch, 0.0),
            Vec3::new(half, low, 0.0),
        ],
        &[Vec3::new(n.x, n.y, 0.0), Vec3::new(-n.x, n.y, 0.0)],
        Vec3::Z,
        [End::Cut; 2],
    );
}

/// A turned rosette on a front.
fn boss(kit: &mut Maker, at: Vec3, r: f32) {
    let line = [
        v(r, -0.004),
        v(r, 0.008),
        v(r * 0.93, 0.015),
        v(r * 0.8, 0.015),
        v(r * 0.74, 0.006),
        v(r * 0.6, 0.005),
        v(r * 0.48, 0.012),
        v(r * 0.3, 0.021),
        v(0.0, 0.025),
    ];
    kit.turned(Stuff::Wood, at, Vec3::Z, &line, 28);
}

/// The window of a cross gable in a moulded frame under its own cornice,
/// and the mouldings of the verges.
pub(crate) fn gable(f: &Front) -> Pieces {
    let mut site = Site::default();
    let half = f.width * 0.5;
    if let Some(light) = f.light() {
        let k = (light.width() / 0.8).clamp(0.7, 1.15);
        let w = CASING * k;
        let mut line = vec![v(-0.004, -0.08), v(-0.004, 0.014), v(0.03 * k, 0.014)];
        line.extend([v(0.032 * k, 0.02), v(0.064 * k, 0.02)]);
        line.extend(cyma(v(0.066 * k, 0.022), v(0.09 * k, 0.038), true, 5));
        line.extend([v(w, 0.04), v(w, -0.03), v(0.01, -0.03), v(0.01, -0.08)]);
        let (a, b) = (light.min, light.max);
        site.kit.follow(
            Stuff::Wood,
            &Profile::new(&line, 0.0015),
            &[
                Vec3::new(a.x, a.y, 0.0),
                Vec3::new(a.x, b.y, 0.0),
                Vec3::new(b.x, b.y, 0.0),
                Vec3::new(b.x, a.y, 0.0),
            ],
            &[Vec3::NEG_X, Vec3::Y, Vec3::X],
            Vec3::Z,
            [End::Cut; 2],
        );
        let (wide, y) = (b.x + w, b.y + w);
        site.kit.follow(
            Stuff::Wood,
            &Profile::new(&cornice(0.085 * k, 0.085 * k, 0.03), 0.0015),
            &[
                Vec3::new(-wide, y, -0.03),
                Vec3::new(-wide, y, 0.02),
                Vec3::new(wide, y, 0.02),
                Vec3::new(wide, y, -0.03),
            ],
            &[Vec3::NEG_X, Vec3::Z, Vec3::X],
            Vec3::Y,
            [End::Cut; 2],
        );
        site.sill(wide + 0.03, a.y, 0.075);
        site.done(Tone::Paint);
        site.leaves(light, if light.height() > 1.3 { 0.24 } else { 0.0 }, 0.38);
    }
    rakes(&mut site, half, 0.0, f.pitch, 0.045, 0.12);
    site.done(Tone::Paint);
    site.out
}

/// A roof window: a dark metal sash in a kerb of lead, up the slope along Y.
pub(crate) fn skylight(wide: f32, long: f32, raise: f32) -> Pieces {
    let mut site = Site::default();
    let (x, y) = ([-wide * 0.5, wide * 0.5], [-long * 0.5, long * 0.5]);
    let kerb = 0.085;
    let r = raise;
    // Lead dressed over the tiles all round.
    let line = [
        v(0.0, r - 0.01),
        v(0.0, r + 0.004),
        v(0.008, r + 0.013),
        v(0.016, r + 0.006),
        v(kerb - 0.012, r + 0.009),
        v(kerb - 0.004, r + 0.04),
        v(kerb + 0.006, r + 0.04),
        v(kerb + 0.006, -0.05),
        v(kerb - 0.01, -0.05),
        v(kerb - 0.02, r - 0.012),
    ];
    let grow = |a: [f32; 2], by: f32| [a[0] - by, a[1] + by];
    site.kit.frame(
        Stuff::Metal,
        &Profile::new(&line, 0.0015),
        grow(x, kerb),
        grow(y, kerb),
    );
    site.done(Tone::Lead);
    // The kerb and the sash that shuts over it.
    let stile = (wide.min(long) * 0.075).clamp(0.035, 0.06);
    let mut line = vec![v(0.0, -0.05), v(0.0, r + 0.034), v(-0.006, r + 0.036)];
    line.push(v(-0.006, r + 0.06));
    line.extend(quarter(v(-0.006, r + 0.06), v(0.008, r + 0.072), true, 4));
    line.extend([
        v(stile - 0.012, r + 0.072),
        v(stile, r + 0.062),
        v(stile, r + 0.044),
        v(stile - 0.004, r + 0.044),
        v(stile - 0.004, -0.05),
    ]);
    site.kit
        .frame(Stuff::Metal, &Profile::new(&line, 0.0016), x, y);
    let panes = ((wide / 0.52).round() as usize).max(1);
    let (l, right) = (x[0] + stile, x[1] - stile);
    let (b, t) = (y[0] + stile, y[1] - stile);
    let at = |i: usize| l + (right - l) * i as f32 / panes as f32;
    for i in 1..panes {
        let bar = [
            v(-0.013, r + 0.044),
            v(-0.011, r + 0.062),
            v(-0.005, r + 0.07),
            v(0.005, r + 0.07),
            v(0.011, r + 0.062),
            v(0.013, r + 0.044),
        ];
        site.kit.run(
            Stuff::Metal,
            &Profile::new(&bar, 0.0012),
            [
                Vec3::new(at(i), b - 0.002, 0.0),
                Vec3::new(at(i), t + 0.002, 0.0),
            ],
            [Vec3::X, Vec3::Z],
            [End::Cut; 2],
        );
    }
    // The hood over its head, and two hinges.
    let head = [
        v(y[1] - stile * 1.5, r + 0.066),
        v(y[1] - stile * 1.5, r + 0.08),
        v(y[1] - stile * 1.2, r + 0.088),
        v(y[1] + 0.012, r + 0.084),
        v(y[1] + 0.03, r + 0.06),
        v(y[1] + 0.03, r + 0.02),
        v(y[1] + 0.01, r + 0.02),
    ];
    site.kit.run(
        Stuff::Metal,
        &Profile::new(&head, 0.002),
        [Vec3::X * (x[0] - 0.012), Vec3::X * (x[1] + 0.012)],
        [Vec3::Y, Vec3::Z],
        [End::Eased(0.003); 2],
    );
    for s in [-1.0f32, 1.0] {
        let x = s * (wide * 0.5 - stile * 0.5) * 0.62;
        site.kit.block(
            Stuff::Metal,
            Vec3::new(x - 0.03, y[0] - 0.012, r + 0.03),
            Vec3::new(x + 0.03, y[0] + 0.02, r + 0.078),
            0.004,
        );
    }
    site.done(Tone::Iron);
    // A lining of painted wood shows inside the glass.
    let lining = Profile::new(
        &[
            v(0.0, r + 0.012),
            v(0.0, r + 0.042),
            v(0.012, r + 0.042),
            v(0.022, r + 0.012),
        ],
        0.001,
    );
    site.kit.frame(Stuff::Wood, &lining, [l, right], [b, t]);
    site.done(Tone::Paint);
    for i in 0..panes {
        let z = r + 0.05;
        let row = |y: f32| {
            [at(i), at(i + 1)]
                .map(|x| (Vec3::new(x, y, z), Vec3::Z, v(x, y)))
                .to_vec()
        };
        site.kit.grid(Stuff::Glass, &[row(b), row(t)], false);
    }
    site.sheet(Tone::Dark, Vec2::new(l, b), Vec2::new(right, t), r + 0.012);
    site.out
}

/// The sizes of a chimney: half across, half down the slope, its foot and
/// its head over the roof at its middle.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stack {
    pub half: Vec2,
    pub low: f32,
    pub high: f32,
    /// The slope it stands on, unless it stands across a ridge.
    pub slope: Option<f32>,
    pub raise: f32,
}

/// A chimney: a stack with a string course and an oversailing head, a
/// weathered cap and clay pots.
pub(crate) fn chimney(s: &Stack) -> Pieces {
    let mut site = Site::default();
    let h = s.half;
    let ring = |y: f32| {
        [
            Vec3::new(-h.x, y, h.y),
            Vec3::new(h.x, y, h.y),
            Vec3::new(h.x, y, -h.y),
            Vec3::new(-h.x, y, -h.y),
        ]
    };
    let sides = [Vec3::Z, Vec3::X, Vec3::NEG_Z, Vec3::NEG_X];
    let k = (h.min_element() / 0.35).clamp(0.4, 1.4);
    site.kit.block(
        Stuff::Stone,
        Vec3::new(-h.x, s.low, -h.y),
        Vec3::new(h.x, s.high, h.y),
        0.004,
    );
    let around = |kit: &mut Maker, y: f32, line: &[Vec2]| {
        let line: Vec<Vec2> = line.iter().map(|p| *p * k).collect();
        kit.follow(
            Stuff::Stone,
            &Profile::new(&line, 0.003),
            &ring(y),
            &sides,
            Vec3::Y,
            [End::Cut; 2],
        );
    };
    // Courses that step out one over the other.
    let head = s.high - 0.24 * k;
    around(
        &mut site.kit,
        head,
        &[
            v(-0.05, 0.0),
            v(0.022, 0.0),
            v(0.022, 0.066),
            v(0.045, 0.069),
            v(0.045, 0.135),
            v(0.068, 0.138),
            v(0.068, 0.205),
            v(0.04, 0.24),
            v(-0.05, 0.24),
        ],
    );
    if s.high > 0.75 {
        around(
            &mut site.kit,
            head - 0.2 * k,
            &[
                v(-0.03, 0.0),
                v(0.02, 0.0),
                v(0.02, 0.062),
                v(0.004, 0.075),
                v(-0.03, 0.075),
            ],
        );
    }
    site.done(Tone::Wall);
    // The cap, its top falling to all sides.
    let out = 0.045 * k;
    site.kit.block(
        Stuff::Stone,
        Vec3::new(-h.x - out, s.high, -h.y - out),
        Vec3::new(h.x + out, s.high + 0.045, h.y + out),
        0.006,
    );
    around(
        &mut site.kit,
        s.high + 0.045 - 0.002,
        &[v(-0.12, 0.0), v(0.03, 0.0), v(-0.12, 0.055)],
    );
    let bed = Vec2::new(h.x - 0.11 * k, h.y - 0.11 * k).max(Vec2::splat(0.01));
    site.kit.block(
        Stuff::Stone,
        Vec3::new(-bed.x, s.high + 0.03, -bed.y),
        Vec3::new(bed.x, s.high + 0.043 + 0.052 * k, bed.y),
        0.004,
    );
    site.done(Tone::Stone);
    // Pots along its longer side.
    let (long, short, dir) = if h.x >= h.y {
        (h.x, h.y, Vec3::X)
    } else {
        (h.y, h.x, Vec3::Z)
    };
    let r = 0.115f32.min(short * 0.5);
    let n = ((long * 2.0 - 0.06) / (r * 2.7)).floor().clamp(1.0, 8.0) as i32;
    for i in 0..n {
        let along = ((i as f32 + 0.5) / n as f32 * 2.0 - 1.0) * long;
        let at = dir * along + Vec3::Y * (s.high + 0.04);
        // No two are quite alike.
        let t = 0.36 + 0.05 * ((i * 7 + 3) % 5) as f32 / 4.0;
        let line = [
            v(r * 1.1, 0.0),
            v(r * 1.1, 0.055),
            v(r * 1.02, 0.07),
            v(r * 0.94, 0.09),
            v(r * 0.85, t * 0.72),
            v(r * 0.87, t * 0.77),
            v(r * 1.0, t * 0.79),
            v(r * 1.02, t * 0.83),
            v(r * 0.92, t * 0.86),
            v(r * 0.94, t * 0.93),
            v(r * 1.06, t * 0.96),
            v(r * 1.04, t),
            v(r * 0.84, t),
            v(r * 0.78, t * 0.9),
            v(r * 0.76, t * 0.7),
        ];
        site.kit.turned(Stuff::Stone, at, Vec3::Y, &line, 24);
        site.done(Tone::Clay);
        site.kit.turned(
            Stuff::Stone,
            at + Vec3::Y * t * 0.7,
            Vec3::Y,
            &[v(r * 0.765, 0.0), v(r * 0.765, 0.004)],
            24,
        );
        site.done(Tone::Dark);
    }
    if let Some(slope) = s.slope {
        site.apron(h.x, h.y, Vec3::Z, slope, s.raise);
        for side in [-1.0f32, 1.0] {
            site.soaker(side * h.x, h.y, h.y * 2.0, slope, s.raise);
        }
        // Behind it the lead runs up under the tiles.
        site.apron(h.x, h.y, Vec3::NEG_Z, -slope, s.raise);
        site.done(Tone::Lead);
    }
    site.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heavy(pieces: &Pieces) -> usize {
        pieces.iter().map(|(_, m)| m.indices.len() / 3).sum()
    }

    /// Finite, shaded the way it is wound, and light enough for a town.
    fn check(what: &str, pieces: &Pieces) {
        assert!(!pieces.is_empty(), "{what}");
        println!("{what}: {} triangles", heavy(pieces));
        assert!(heavy(pieces) < 24_000, "{what}: {}", heavy(pieces));
        for (tone, m) in pieces {
            assert!(
                m.positions.iter().flatten().all(|c| c.is_finite()),
                "{what} {tone:?}"
            );
            let against = m
                .indices
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|t| {
                    let p = t.map(|i| Vec3::from(m.positions[i as usize]));
                    let n: Vec3 = t.iter().map(|&i| Vec3::from(m.normals[i as usize])).sum();
                    (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero().dot(n) < -0.2
                })
                .count();
            assert_eq!(against, 0, "{what} {tone:?}");
        }
    }

    #[test]
    fn roof_parts_are_sound_at_every_size() {
        for width in [0.6, 1.4, 2.6] {
            for slope in [0.5, 1.0, 2.1] {
                for pitch in [0.4f32, 0.84, 1.6] {
                    for wall in [0.7, 1.0, 1.9] {
                        let f = Front {
                            width,
                            wall,
                            pitch,
                            over: 0.1f32.min(width * 0.15),
                            nose: 0.12,
                            slope,
                            raise: 0.04,
                        };
                        check(
                            &format!("dormer {width} {wall} {pitch} {slope}"),
                            &dormer(&f),
                        );
                        if let Some(l) = f.light() {
                            assert!(l.min.y > 0.0 && l.max.y < wall && l.width() < width);
                        }
                    }
                    let f = Front {
                        width: width * 2.2,
                        wall: 0.0,
                        pitch,
                        over: 0.0,
                        nose: 0.02,
                        slope,
                        raise: 0.04,
                    };
                    check(&format!("gable {width} {pitch} {slope}"), &gable(&f));
                    if let Some(l) = f.light() {
                        // Its corners stay under the rakes.
                        let top = (f.width * 0.5 - l.max.x) * pitch;
                        assert!(l.max.y < top, "{f:?} {l:?}");
                    }
                }
            }
        }
        for (w, l) in [(0.45, 0.6), (0.9, 1.2), (2.4, 1.0)] {
            check(&format!("skylight {w} {l}"), &skylight(w, l, 0.034));
        }
        for (x, y, slope) in [
            (0.35, 0.35, Some(1.0)),
            (0.9, 0.3, None),
            (0.15, 0.2, Some(0.4)),
        ] {
            let s = Stack {
                half: Vec2::new(x, y),
                low: -0.9,
                high: 1.2,
                slope,
                raise: 0.034,
            };
            check(&format!("chimney {x} {y}"), &chimney(&s));
        }
    }
}
