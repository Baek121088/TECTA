//! Laying a pattern by hand: the Paint tool's second half. A frame shows one
//! repeat of the material on the face. Drag inside it to slide the pattern,
//! a corner to size it, the round handle to turn it; the bar fits it to the
//! face. Nothing here asks for texture coordinates.

use bevy::math::Affine2;
use bevy::mesh::VertexAttributeValues;
use bevy::picking::mesh_picking::ray_cast::RayMeshHit;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, egui};

use super::{Brush, FacePick, Spot};
use crate::camera::{SafeViewport, ViewportCamera};
use crate::ghost::{Fit, Ghosts};
use crate::look::Capture;
use crate::materials::{MaterialLibrary, SlotAssignment};

/// How near the pointer takes a handle, in logical pixels.
const NEAR: f32 = 12.0;
/// How far the turning handle stands off the frame.
const STALK: f32 = 30.0;
/// A frame smaller than this on screen goes round several repeats.
const SMALL: f32 = 90.0;
/// Edges this near catch each other, in metres.
const MAGNET: f32 = 0.04;
const SIZES: std::ops::RangeInclusive<f32> = 0.02..=100.0;

/// The plane of a face with the texture coordinates of its mesh.
#[derive(Clone, Copy, Debug)]
struct Sheet {
    at: Vec3,
    uv: Vec2,
    u: Vec3,
    v: Vec3,
}

impl Sheet {
    /// From a triangle's corners and their coordinates.
    fn new(p: [Vec3; 3], q: [Vec2; 3]) -> Option<Self> {
        let (a, b) = (q[1] - q[0], q[2] - q[0]);
        let area = a.perp_dot(b);
        if area.abs() < 1e-9 {
            return None;
        }
        let (e, f) = (p[1] - p[0], p[2] - p[0]);
        Some(Self {
            at: p[0],
            uv: q[0],
            u: (e * b.y - f * a.y) / area,
            v: (f * a.x - e * b.x) / area,
        })
    }

    fn point(&self, q: Vec2) -> Vec3 {
        let d = q - self.uv;
        self.at + self.u * d.x + self.v * d.y
    }

    /// Where a ray meets the plane.
    fn meet(&self, ray: Ray3d) -> Option<Vec2> {
        let n = self.u.cross(self.v).normalize_or_zero();
        let along = ray.direction.dot(n);
        if along.abs() < 1e-3 {
            return None;
        }
        let far = (self.at - ray.origin).dot(n) / along;
        (far > 0.0).then(|| {
            let d = ray.get_point(far) - self.at;
            let (uu, uv, vv) = (self.u.dot(self.u), self.u.dot(self.v), self.v.dot(self.v));
            let (du, dv) = (d.dot(self.u), d.dot(self.v));
            let det = uu * vv - uv * uv;
            self.uv + Vec2::new(du * vv - dv * uv, dv * uu - du * uv) / det
        })
    }
}

/// The repeats the frame goes round, in the pattern's own coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cell {
    from: Vec2,
    span: f32,
}

impl Cell {
    fn at(&self, x: f32, y: f32) -> Vec2 {
        self.from + Vec2::new(x, y) * self.span
    }
}

const CORNERS: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    Slide,
    /// By this corner, away from the one opposite.
    Size(usize),
    Turn,
}

/// The face whose pattern is being laid.
#[derive(Clone, Debug)]
pub(super) struct Hand {
    sheet: Sheet,
    /// The corners of all the triangles that take the same paint.
    points: Vec<Vec2>,
    cell: Cell,
    held: Option<(Hold, SlotAssignment, Vec2)>,
    hover: Option<Hold>,
}

/// What the bar can do to the pattern at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tidy {
    /// One repeat over the whole face.
    Fit,
    /// Whole repeats only, from a corner on.
    Whole,
    /// A quarter turn.
    Turn,
    /// As the material comes.
    Reset,
}

/// `a` moved so that `at` keeps the part of the pattern it had under `was`.
fn pinned(mut a: SlotAssignment, at: Vec2, was: Vec2) -> SlotAssignment {
    a.offset = Vec2::ZERO;
    a.offset = was - a.uv_transform().transform_point2(at);
    a
}

/// `a` turned by an angle on the face, about `middle`.
fn turned(a: &SlotAssignment, by: f32, middle: Vec2) -> SlotAssignment {
    let was = a.uv_transform().transform_point2(middle);
    let next = SlotAssignment {
        rotation_deg: (a.rotation_deg - by.to_degrees() + 180.0).rem_euclid(360.0) - 180.0,
        ..a.clone()
    };
    pinned(next, middle, was)
}

/// The points seen along the pattern's own directions, in metres.
fn along(a: &SlotAssignment, points: &[Vec2]) -> Option<Rect> {
    let turn = Affine2::from_angle(a.rotation_deg.to_radians());
    points
        .iter()
        .map(|p| turn.transform_point2(*p))
        .map(|p| Rect::from_corners(p, p))
        .reduce(|a, b| a.union(b))
        .filter(|r| r.size().min_element() > 1e-3)
}

pub(super) fn tidied(
    a: &SlotAssignment,
    tidy: Tidy,
    points: &[Vec2],
    default_scale: Vec2,
) -> Option<SlotAssignment> {
    let mut next = a.clone();
    match tidy {
        Tidy::Reset => return Some(SlotAssignment::new(a.material, default_scale)),
        Tidy::Turn => {
            let all = along(
                &SlotAssignment {
                    rotation_deg: 0.0,
                    ..a.clone()
                },
                points,
            )?;
            return Some(turned(a, std::f32::consts::FRAC_PI_2, all.center()));
        }
        Tidy::Fit | Tidy::Whole => {
            let all = along(a, points)?;
            let own = a.real_world_scale / a.tiling.max(Vec2::splat(1e-3));
            let times = if tidy == Tidy::Fit {
                Vec2::ONE
            } else {
                (all.size() / own).round().max(Vec2::ONE)
            };
            next.tiling = Vec2::ONE;
            next.real_world_scale =
                (all.size() / times).clamp(Vec2::splat(*SIZES.start()), Vec2::splat(*SIZES.end()));
            next.offset = -all.min / next.real_world_scale;
        }
    }
    Some(next)
}

impl Hand {
    /// The frame's place on the face for `a`.
    fn frame(&self, a: &SlotAssignment, x: f32, y: f32) -> Vec2 {
        a.uv_transform()
            .inverse()
            .transform_point2(self.cell.at(x, y))
    }

    /// What `a` becomes when the pointer that took `hold` at `from` is at
    /// `to`. `loose` lets nothing catch.
    fn moved(
        &self,
        a: &SlotAssignment,
        hold: Hold,
        from: Vec2,
        to: Vec2,
        loose: bool,
    ) -> SlotAssignment {
        match hold {
            Hold::Slide => {
                let mut by = to - from;
                if !loose && let Some(all) = along(a, &self.points) {
                    // The frame's edges catch those of the face.
                    let turn = Affine2::from_angle(a.rotation_deg.to_radians());
                    let own = |x, y| turn.transform_point2(self.frame(a, x, y));
                    let (low, high) = (own(0.0, 0.0), own(1.0, 1.0));
                    let mut go = turn.transform_vector2(by);
                    for i in 0..2 {
                        let catch = [all.min[i] - low[i], all.max[i] - high[i]]
                            .into_iter()
                            .filter(|d| (d - go[i]).abs() < MAGNET)
                            .min_by(|p, q| (p - go[i]).abs().total_cmp(&(q - go[i]).abs()));
                        go[i] = catch.unwrap_or(go[i]);
                    }
                    by = turn.inverse().transform_vector2(go);
                }
                let was = a.uv_transform().transform_point2(from);
                pinned(a.clone(), from + by, was)
            }
            Hold::Size(i) => {
                let [x, y] = CORNERS[i];
                let (still, corner) = (self.frame(a, 1.0 - x, 1.0 - y), self.frame(a, x, y));
                let arm = corner - still;
                let k = (corner + to - from - still).dot(arm) / arm.length_squared().max(1e-9);
                let least = a.real_world_scale.min_element();
                let most = a.real_world_scale.max_element();
                let k = k.clamp(SIZES.start() / least, SIZES.end() / most);
                let next = SlotAssignment {
                    real_world_scale: a.real_world_scale * k,
                    ..a.clone()
                };
                pinned(next, still, self.cell.at(1.0 - x, 1.0 - y))
            }
            Hold::Turn => {
                let middle = self.frame(a, 0.5, 0.5);
                let mut by = (from - middle).angle_to(to - middle);
                if !loose {
                    // The pattern itself comes to lie at a round angle.
                    let round = 15f32.to_radians();
                    let own = -a.rotation_deg.to_radians();
                    by = ((own + by) / round).round() * round - own;
                }
                turned(a, by, middle)
            }
        }
    }
}

/// The frame in logical pixels: its corners, and the turning handle.
struct Seen {
    corners: [Vec2; 4],
    knob: Vec2,
}

impl Seen {
    fn new(
        hand: &Hand,
        a: &SlotAssignment,
        camera: &Camera,
        view: &GlobalTransform,
    ) -> Option<Self> {
        let on = |x: f32, y: f32| {
            camera
                .world_to_viewport(view, hand.sheet.point(hand.frame(a, x, y)))
                .ok()
        };
        let mut corners = [Vec2::ZERO; 4];
        for (c, [x, y]) in corners.iter_mut().zip(CORNERS) {
            *c = on(x, y)?;
        }
        let middle = corners.iter().sum::<Vec2>() / 4.0;
        // Over whichever side is uppermost.
        let top = (0..4)
            .map(|i| (corners[i] + corners[(i + 1) % 4]) * 0.5)
            .min_by(|a, b| a.y.total_cmp(&b.y))?;
        let knob = top + (top - middle).normalize_or(Vec2::NEG_Y) * STALK;
        Some(Self { corners, knob })
    }

    fn grab(&self, p: Vec2) -> Option<Hold> {
        if self.knob.distance(p) < NEAR {
            return Some(Hold::Turn);
        }
        if let Some(i) = (0..4)
            .filter(|&i| self.corners[i].distance(p) < NEAR)
            .min_by(|&a, &b| {
                let d = |i: usize| self.corners[i].distance_squared(p);
                d(a).total_cmp(&d(b))
            })
        {
            return Some(Hold::Size(i));
        }
        let side = |i: usize| {
            let (a, b) = (self.corners[i], self.corners[(i + 1) % 4]);
            (b - a).perp_dot(p - a)
        };
        let all: Vec<f32> = (0..4).map(side).collect();
        (all.iter().all(|s| *s > 0.0) || all.iter().all(|s| *s < 0.0)).then_some(Hold::Slide)
    }
}

/// What the pointer does this frame.
pub(super) struct Pointer<'a> {
    pub at: Option<Vec2>,
    pub ray: Option<Ray3d>,
    pub press: bool,
    pub release: bool,
    pub loose: bool,
    pub camera: &'a Camera,
    pub view: &'a GlobalTransform,
}

/// The mesh triangles of `entity` that take the same paint as `spot`.
fn same_paint(
    pick: &FacePick,
    meshes: &Assets<Mesh>,
    (entity, handle, at): (Entity, &Mesh3d, &GlobalTransform),
    spot: Spot,
    hit: &RayMeshHit,
) -> Option<(Sheet, Vec<Vec2>)> {
    let mesh = meshes.get(&handle.0)?;
    let Some(VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
        return None;
    };
    let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else {
        return None;
    };
    let index: Vec<usize> = match mesh.indices() {
        Some(i) => i.iter().collect(),
        None => (0..p.len()).collect(),
    };
    let corners = |t: usize| -> Option<([Vec3; 3], [Vec2; 3])> {
        let i = index.get(t * 3..t * 3 + 3)?;
        let at = |i: usize| at.transform_point(Vec3::from(p[i]));
        let uv = |i: usize| Vec2::from(uv[i]);
        Some((
            [at(i[0]), at(i[1]), at(i[2])],
            [uv(i[0]), uv(i[1]), uv(i[2])],
        ))
    };
    let (own, q) = corners(hit.triangle_index?)?;
    let sheet = Sheet::new(own, q)?;
    let n = (own[1] - own[0]).cross(own[2] - own[0]).normalize_or_zero();
    let mut points = Vec::new();
    for t in 0..index.len() / 3 {
        let Some((p, q)) = corners(t) else { continue };
        // Only what lies the same way: the coordinates of others do not
        // carry on from these.
        let m = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        if m.dot(n) < 0.99 {
            continue;
        }
        let there = RayMeshHit {
            point: (p[0] + p[1] + p[2]) / 3.0,
            normal: m,
            triangle_index: Some(t),
            ..hit.clone()
        };
        if pick.target(entity, &there).is_some_and(|s| s == spot) {
            points.extend(q);
        }
    }
    Some((sheet, points))
}

/// Lays the pattern of the picked face, or picks another.
pub(super) fn arrange(
    brush: &mut Brush,
    pick: &FacePick,
    under: Option<(Spot, Entity, RayMeshHit)>,
    pointer: &Pointer,
    drawn: &Query<(&Mesh3d, &GlobalTransform)>,
    meshes: &Assets<Mesh>,
    lib: &MaterialLibrary,
    ghosts: &mut Ghosts,
) {
    // The bar's buttons.
    if let Some(tidy) = brush.tidy.take()
        && let (Some(hand), Some(a)) = (&mut brush.hand, &brush.pattern)
    {
        let scale = lib.get(a.material).map_or(Vec2::ONE, |m| m.default_scale);
        if let Some(next) = tidied(a, tidy, &hand.points, scale) {
            // Go round the repeat nearest to where the frame was.
            let middle = hand.frame(a, 0.5, 0.5);
            let t = next.uv_transform().transform_point2(middle);
            hand.cell.from = (t - hand.cell.span * 0.5).round();
            if tidy == Tidy::Fit {
                hand.cell = Cell {
                    from: Vec2::ZERO,
                    span: 1.0,
                };
            }
            brush.request = Some((next, true));
        }
        return;
    }
    let pattern = brush.pattern.clone();
    if let (Some(hand), Some(a)) = (&mut brush.hand, &pattern) {
        if let Some((hold, start, from)) = hand.held.clone() {
            let to = pointer.ray.and_then(|r| hand.sheet.meet(r));
            let next = to.map_or(a.clone(), |to| {
                hand.moved(&start, hold, from, to, pointer.loose)
            });
            ghosts.say(
                if pointer.loose {
                    Fit::Ready
                } else {
                    Fit::Snapped
                },
                match hold {
                    Hold::Slide => "Sliding the pattern".to_owned(),
                    Hold::Size(_) => format!("One repeat is {:.2} m", next.real_world_scale.x),
                    Hold::Turn => format!("Turned {:.0}°", -next.rotation_deg),
                },
            );
            if pointer.release {
                hand.held = None;
            }
            if next != *a || pointer.release {
                brush.request = Some((next, pointer.release));
            }
            return;
        }
        hand.hover = pointer
            .at
            .filter(|_| pointer.ray.is_some())
            .zip(Seen::new(hand, a, pointer.camera, pointer.view))
            .and_then(|(p, seen)| seen.grab(p));
        if let (true, Some(hold), Some(from)) = (
            pointer.press,
            hand.hover,
            pointer.ray.and_then(|r| hand.sheet.meet(r)),
        ) {
            hand.held = Some((hold, a.clone(), from));
            return;
        }
    }
    let Some((spot, entity, hit)) = under else {
        return;
    };
    let slots = pick.objects.get(spot.0).ok().and_then(|o| o.1);
    let Some(a) = slots.and_then(|s| super::effective(s, spot.2, pick.base(spot.0).1)) else {
        ghosts.say(Fit::Blocked, "No material here yet: paint it first");
        return;
    };
    if !pointer.press {
        if brush.hand.as_ref().is_none_or(|h| h.hover.is_none()) {
            ghosts.say(Fit::Ready, "Click to lay its pattern");
        }
        return;
    }
    let Ok((mesh, at)) = drawn.get(entity) else {
        return;
    };
    let Some((sheet, points)) = same_paint(pick, meshes, (entity, mesh, at), spot, &hit) else {
        return;
    };
    let Some(from) = pointer.ray.and_then(|r| sheet.meet(r)) else {
        return;
    };
    let mut hand = Hand {
        sheet,
        points,
        cell: Cell {
            from: a.uv_transform().transform_point2(from).floor(),
            span: 1.0,
        },
        held: None,
        hover: None,
    };
    if let Some(seen) = Seen::new(&hand, a, pointer.camera, pointer.view) {
        let c = seen.corners;
        let size = c[0].distance(c[2]).min(c[1].distance(c[3]));
        let span = (SMALL / size.max(1.0)).ceil().clamp(1.0, 64.0);
        hand.cell.from -= ((span - 1.0) * 0.5).floor();
        hand.cell.span = span;
    }
    brush.last = pick.reach(spot, brush.reach);
    brush.pattern = Some(a.clone());
    brush.hand = Some(hand);
}

/// Draws the frame and its handles.
pub(super) fn draw(
    mut contexts: EguiContexts,
    brush: Res<Brush>,
    safe: Res<SafeViewport>,
    capture: Res<Capture>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
) -> Result {
    let (Some(hand), Some(a), Some(clip)) = (&brush.hand, &brush.pattern, safe.0) else {
        return Ok(());
    };
    if capture.hiding() || !brush.arranging {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let (camera, view) = *camera;
    let Some(seen) = Seen::new(hand, a, camera, view) else {
        return Ok(());
    };
    let k = window.scale_factor() / ctx.pixels_per_point();
    let p = |v: Vec2| egui::pos2(v.x * k, v.y * k);
    let painter = ctx
        .layer_painter(egui::LayerId::new(
            egui::Order::Background,
            egui::Id::new("pattern frame"),
        ))
        .with_clip_rect(clip);
    let active = hand.held.as_ref().map(|h| h.0).or(hand.hover);
    let ink = egui::Color32::WHITE;
    let accent = egui::Color32::from_rgb(255, 170, 70);
    let dark = egui::Color32::from_black_alpha(170);
    let colour = |hold: Hold| if active == Some(hold) { accent } else { ink };
    let corners: Vec<_> = seen.corners.iter().map(|c| p(*c)).collect();
    let fill = if active == Some(Hold::Slide) { 26 } else { 10 };
    painter.add(egui::Shape::convex_polygon(
        corners.clone(),
        egui::Color32::from_white_alpha(fill),
        egui::Stroke::NONE,
    ));
    for (width, stroke) in [(3.5, dark), (1.6, colour(Hold::Slide))] {
        painter.add(egui::Shape::closed_line(
            corners.clone(),
            egui::Stroke::new(width, stroke),
        ));
    }
    let foot = (0..4)
        .map(|i| (seen.corners[i] + seen.corners[(i + 1) % 4]) * 0.5)
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap_or(seen.knob);
    painter.line_segment([p(foot), p(seen.knob)], (1.6, ink));
    painter.circle(p(seen.knob), 7.0, colour(Hold::Turn), (1.5, dark));
    for (i, c) in corners.iter().enumerate() {
        painter.rect(
            egui::Rect::from_center_size(*c, egui::vec2(11.0, 11.0)),
            2.0,
            colour(Hold::Size(i)),
            (1.5, dark),
            egui::StrokeKind::Middle,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::materials::MaterialId;

    fn assignment() -> SlotAssignment {
        SlotAssignment {
            offset: Vec2::new(0.3, -0.2),
            rotation_deg: 20.0,
            ..SlotAssignment::new(MaterialId(1), Vec2::new(1.2, 0.8))
        }
    }

    /// A wall 5 by 3 m whose coordinates start at (1, 0).
    fn hand(a: &SlotAssignment) -> Hand {
        let q = [
            Vec2::new(1.0, 0.0),
            Vec2::new(6.0, 0.0),
            Vec2::new(1.0, 3.0),
        ];
        let p = [Vec3::ZERO, Vec3::X * 5.0, Vec3::Y * 3.0];
        let mut points = q.to_vec();
        points.push(Vec2::new(6.0, 3.0));
        Hand {
            sheet: Sheet::new(p, q).unwrap(),
            points,
            cell: Cell {
                from: a
                    .uv_transform()
                    .transform_point2(Vec2::new(3.0, 1.5))
                    .floor(),
                span: 1.0,
            },
            held: None,
            hover: None,
        }
    }

    fn near(a: Vec2, b: Vec2) {
        assert!(a.distance(b) < 1e-3, "{a} {b}");
    }

    #[test]
    fn the_pattern_follows_the_pointer() {
        let a = assignment();
        let hand = hand(&a);
        let (from, to) = (Vec2::new(3.0, 1.5), Vec2::new(3.4, 1.1));
        let under = |a: &SlotAssignment, p: Vec2| a.uv_transform().transform_point2(p);
        // Slid: what was under the pointer still is.
        let next = hand.moved(&a, Hold::Slide, from, to, true);
        near(under(&next, to), under(&a, from));
        assert_eq!(next.rotation_deg, a.rotation_deg);
        // Sized by a corner: that corner is under the pointer when dragged
        // along the diagonal, the opposite one stays, proportions too.
        let (still, corner) = (hand.frame(&a, 0.0, 0.0), hand.frame(&a, 1.0, 1.0));
        let next = hand.moved(
            &a,
            Hold::Size(2),
            corner,
            still + (corner - still) * 1.5,
            true,
        );
        near(hand.frame(&next, 0.0, 0.0), still);
        near(hand.frame(&next, 1.0, 1.0), still + (corner - still) * 1.5);
        near(next.real_world_scale, a.real_world_scale * 1.5);
        // Turned about the middle of the frame, by as much as the pointer.
        let middle = hand.frame(&a, 0.5, 0.5);
        let from = middle + Vec2::Y;
        let to = middle + Vec2::from_angle(0.5).rotate(Vec2::Y);
        let next = hand.moved(&a, Hold::Turn, from, to, true);
        near(hand.frame(&next, 0.5, 0.5), middle);
        let arm = hand.frame(&a, 1.0, 0.5) - middle;
        near(
            hand.frame(&next, 1.0, 0.5),
            middle + Vec2::from_angle(0.5).rotate(arm),
        );
        // Unless it is let loose it comes to a round angle.
        let next = hand.moved(&a, Hold::Turn, from, to, false);
        let off = next.rotation_deg.rem_euclid(15.0);
        assert!(off.min(15.0 - off) < 1e-2, "{}", next.rotation_deg);
    }

    #[test]
    fn a_pattern_is_fitted_to_its_face() {
        let a = SlotAssignment {
            rotation_deg: 0.0,
            ..assignment()
        };
        let hand = hand(&a);
        let scale = Vec2::new(1.2, 0.8);
        let corner =
            |a: &SlotAssignment, x: f32, y: f32| a.uv_transform().transform_point2(Vec2::new(x, y));
        let fit = tidied(&a, Tidy::Fit, &hand.points, scale).unwrap();
        near(corner(&fit, 1.0, 0.0), Vec2::ZERO);
        near(corner(&fit, 6.0, 3.0), Vec2::ONE);
        // Whole repeats: 5 / 1.2 is about 4, 3 / 0.8 about 4.
        let whole = tidied(&a, Tidy::Whole, &hand.points, scale).unwrap();
        near(corner(&whole, 1.0, 0.0), Vec2::ZERO);
        near(corner(&whole, 6.0, 3.0), Vec2::splat(4.0));
        let turn = tidied(&a, Tidy::Turn, &hand.points, scale).unwrap();
        assert!((turn.rotation_deg.abs() - 90.0).abs() < 1e-3);
        near(corner(&turn, 3.5, 1.5), corner(&a, 3.5, 1.5));
        assert_eq!(
            tidied(&a, Tidy::Reset, &hand.points, scale),
            Some(SlotAssignment::new(MaterialId(1), scale))
        );
        // Slid nearly to the corner of the face, the frame catches it.
        let low = hand.frame(&a, 0.0, 0.0);
        let to = Vec2::new(1.0, 0.0) + Vec2::new(0.02, -0.03);
        let next = hand.moved(&a, Hold::Slide, low, to, false);
        near(hand.frame(&next, 0.0, 0.0), Vec2::new(1.0, 0.0));
    }

    #[test]
    fn a_sheet_finds_its_points() {
        let q = [
            Vec2::new(2.0, 1.0),
            Vec2::new(4.0, 1.5),
            Vec2::new(1.5, 3.0),
        ];
        let p = [
            Vec3::new(1.0, 0.0, 2.0),
            Vec3::new(3.0, 0.4, 2.0),
            Vec3::new(1.0, 2.0, 3.0),
        ];
        let sheet = Sheet::new(p, q).unwrap();
        for (p, q) in p.into_iter().zip(q) {
            assert!(sheet.point(q).distance(p) < 1e-4);
            let eye = Vec3::new(1.0, 1.0, 9.0);
            let ray = Ray3d::new(eye, Dir3::new(p - eye).unwrap());
            near(sheet.meet(ray).unwrap(), q);
        }
    }
}
