//! Building proportions in metres. Front is local +Z, up is +Y.
//! Closed architectural parts share a local frame and can be face-edited.
use super::Mass;
use bevy::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct House {
    pub width: f32,
    pub depth: f32,
    pub storey: f32,
    pub floors: usize,
    pub bays: usize,
    pub glazing: f32,
    pub bay: f32,
    pub rise: f32,
    pub steps: usize,
    pub dormers: usize,
    pub chimneys: bool,
    pub rail: bool,
    pub fence: bool,
    pub trim: bool,
    pub mirror: bool,
}
impl Default for House {
    fn default() -> Self {
        Self {
            width: 6.6,
            depth: 7.6,
            storey: 3.05,
            floors: 3,
            bays: 3,
            glazing: 0.51,
            bay: 0.86,
            rise: 1.95,
            steps: 6,
            dormers: 1,
            chimneys: true,
            // A handrail is something the user switches on; the fence in
            // front of the house is not the stair's and stays.
            rail: false,
            fence: true,
            trim: true,
            mirror: false,
        }
    }
}

impl Mass {
    fn attach(&mut self, part: Mass, origin: Vec3, rotation: Quat) {
        let offset = self.vertices.len() as u32;
        self.vertices
            .extend(part.vertices.into_iter().map(|p| origin + rotation * p));
        self.faces.extend(
            part.faces
                .into_iter()
                .map(|ring| ring.into_iter().map(|i| i + offset).collect()),
        );
    }
    // Centre in plan, bottom elevation.
    fn bar(&mut self, x: f32, y: f32, z: f32, w: f32, h: f32, d: f32) {
        self.attach(
            Self::block(self.level, Vec3::new(w, h, d)),
            Vec3::new(x, y, z),
            Quat::IDENTITY,
        );
    }
    fn face_towards(&self, n: Vec3) -> usize {
        (0..self.faces.len())
            .find(|&i| self.normal(i).dot(n) > 0.9999)
            .unwrap()
    }
    fn sash(&mut self, x: f32, y: f32, z: f32, w: f32, h: f32, trim: bool) {
        for s in [-1., 1.] {
            self.bar(x + s * (w * 0.5 - 0.032), y, z, 0.064, h, 0.10);
            if trim {
                self.bar(
                    x + s * (w * 0.5 + 0.044),
                    y - 0.035,
                    z + 0.07,
                    0.088,
                    h + 0.07,
                    0.13,
                );
            }
        }
        for t in [0., 0.48, 0.96] {
            self.bar(x, y + t * h, z + 0.01, w - 0.128, 0.052, 0.075);
        }
        self.bar(x, y - 0.085, z + 0.09, w + 0.32, 0.085, 0.28);
        if trim {
            self.bar(x, y + h, z + 0.06, w + 0.26, 0.12, 0.18);
            self.bar(x, y + h + 0.12, z + 0.10, w + 0.39, 0.063, 0.25);
            for s in [-1., 1.] {
                self.bar(x + s * w * 0.5, y - 0.18, z + 0.07, 0.09, 0.095, 0.13);
            }
        }
    }
    /// Cut a recessed panel into a rectangular cell. The opening shares its
    /// boundary with the face, leaving no uncut backing at the reveal.
    fn recess(&mut self, face: usize, width: f32, height: f32, dy: f32, depth: f32) -> bool {
        let n = self.normal(face);
        let u = Vec3::Y.cross(n).normalize_or_zero();
        if n.y.abs() > 0.0001 || self.faces[face].len() != 4 {
            return false;
        }
        let centre = self.centroid(face);
        let mut corners = Vec::new();
        for &id in &self.faces[face] {
            let p = self.vertices[id as usize] - centre;
            if p.dot(u).abs() <= width * 0.5 + 0.01 || p.y.abs() <= height * 0.5 + dy.abs() + 0.01 {
                return false;
            }
            corners.push(
                centre
                    + u * (width * 0.5).copysign(p.dot(u))
                    + Vec3::Y * (dy + (height * 0.5).copysign(p.y)),
            );
        }
        if self.inset(face, 0.02) == 0. {
            return false;
        }
        for (&i, p) in self.faces[face].iter().zip(corners) {
            self.vertices[i as usize] = p;
        }
        self.push_pull(face, -depth);
        true
    }
    pub fn panels(
        &mut self,
        face: usize,
        cols: usize,
        rows: usize,
        ratio: f32,
        depth: f32,
    ) -> bool {
        if self.normal(face).y.abs() > 0.0001 {
            return false;
        }
        let cells = if cols * rows == 1 {
            vec![face]
        } else if let Some(v) = self.divide(face, cols, rows) {
            v
        } else {
            return false;
        };
        for f in cells {
            if self.faces[f].len() != 4 {
                return false;
            }
            let c = self.centroid(f);
            let u = Vec3::Y.cross(self.normal(f));
            let a = self.vertices[self.faces[f][0] as usize] - c;
            if !self.faces[f].iter().all(|&i| {
                let v = self.vertices[i as usize] - c;
                (v.dot(u).abs() - a.dot(u).abs()).abs() < 0.0001
                    && (v.y.abs() - a.y.abs()).abs() < 0.0001
            }) || !self.recess(f, 2. * a.dot(u).abs() * ratio, 1.32 * a.y.abs(), 0., depth)
            {
                return false;
            }
        }
        true
    }
}

/// One side of the front steps' handrail: a post on each step under one
/// sloped rail. `start` is the top step's x, top and post position. The
/// post tops are cut to the rail's underside, which they only touch.
fn handrail(level: u64, start: Vec3, steps: usize) -> Vec<(Mass, Vec3)> {
    const RISE: f32 = 0.17;
    const GOING: f32 = 0.27;
    const POST: f32 = 0.038;
    let slope = -RISE / GOING;
    // The rail's depth measured straight down.
    let depth = 0.059 * RISE.hypot(GOING) / GOING;
    let height = if steps > 1 { 0.9 - depth * 0.5 } else { 0.9 };
    let mut out = Vec::new();
    for i in 0..steps {
        let mut post = Mass::block(level, Vec3::new(POST, height, POST));
        if steps > 1 {
            for v in post.vertices.iter_mut().filter(|v| v.y > 0.) {
                v.y += slope * v.z;
            }
        }
        out.push((post, start + Vec3::new(0., -RISE, GOING) * i as f32));
    }
    if steps > 1 {
        let run = GOING * (steps - 1) as f32;
        let mut rail = Mass::block(level, Vec3::new(0.058, depth, run + POST));
        for v in &mut rail.vertices {
            v.y += slope * v.z;
        }
        let middle = Vec3::new(0., height + slope * run * 0.5, run * 0.5);
        out.push((rail, start + middle));
    }
    out
}

impl House {
    pub fn build(self, level: u64) -> Mass {
        let (w, d, h) = (self.width, self.depth, self.storey);
        let z = d * 0.5;
        let span = w / self.bays as f32;
        let base = self.steps as f32 * 0.17;
        let top = base + h * self.floors as f32;
        let door = (span - w) * 0.5;
        let mut m = Mass { level, ..default() };
        if base > 0. {
            m.bar(0., 0., 0., w, base, d);
            m.bar(0., base - 0.1, z + 0.04, w + 0.10, 0.10, 0.12);
        }
        let mut body = Mass::block(level, Vec3::new(w, top - base, d));
        let front = body.face_towards(Vec3::Z);

        let cells = body.divide(front, self.bays, self.floors).unwrap();
        for (i, f) in cells.into_iter().enumerate() {
            let c = body.centroid(f);
            let x = c.x;
            let y = base + c.y;
            let ww = span * self.glazing;
            if i == 0 {
                let dw = (span * 0.6).min(1.32);
                let dh = h * 0.84;
                body.recess(f, dw, dh, -h * 0.06, 0.16);
                for side in [-1., 1.] {
                    m.bar(
                        x + side * (dw * 0.5 + 0.09),
                        base,
                        z + 0.11,
                        0.18,
                        dh + 0.12,
                        0.25,
                    );
                    for row in 0..3 {
                        let ph = dh * 0.24;
                        m.bar(
                            x + side * dw * 0.215,
                            base + 0.14 + row as f32 * ph,
                            z - 0.123,
                            dw * 0.35,
                            ph - 0.09,
                            0.075,
                        );
                    }
                }
                m.bar(x, base + dh * 0.81, z - 0.025, dw, 0.09, 0.18);
                m.bar(x, base + dh + 0.12, z + 0.14, dw + 0.55, 0.17, 0.40);
            } else if i >= self.bays || self.bay == 0. {
                let wh = h * 0.63;
                body.recess(f, ww, wh, 0., 0.17);
                m.sash(x, y - wh * 0.5, z - 0.025, ww, wh, self.trim);
            }
        }
        // The return wall has extra vertices from the front grid. Its
        // windows are independent casings on the flank.

        for j in 1..self.floors {
            let mut side = Mass::default();
            side.sash(0., 0., 0., 0.92, h * 0.58, false);
            m.attach(
                side,
                Vec3::new(-w * 0.5, base + (j as f32 + 0.2) * h, -0.12 * d),
                Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2),
            );
        }
        m.attach(body, Vec3::Y * base, Quat::IDENTITY);
        if self.bay > 0. {
            let mid = span * 0.5;
            let r = (w - span) * 0.43;
            let b = self.bay;
            let cut = (b * 0.72).min(r * 0.36);
            let shape = [
                Vec2::new(-r, 0.),
                Vec2::new(r, 0.),
                Vec2::new(r - cut, b),
                Vec2::new(-r + cut, b),
            ];
            let mut bay = Mass::extruded(level, &shape, h * 0.92);
            let face = bay.face_towards(Vec3::Z);
            let ww = (r - cut) * 1.38;
            let wh = h * 0.61;
            bay.recess(face, ww, wh, 0., 0.14);
            m.attach(bay, Vec3::new(mid, base, z), Quat::IDENTITY);
            m.sash(mid, base + 0.155 * h, z + b - 0.02, ww, wh, false);
            for s in [-1., 1.] {
                let mut side = Mass::default();
                let len = b.hypot(cut);
                if len > 0.45 {
                    side.sash(0., 0., 0., len * 0.6, wh, false);
                    m.attach(
                        side,
                        Vec3::new(mid + s * (r - cut * 0.5), base + 0.155 * h, z + b * 0.5),
                        Quat::from_rotation_y(s * b.atan2(cut)),
                    );
                }
            }
            if base > 0. {
                let mut plinth = Mass::extruded(level, &shape, base);
                if base > 0.45 && b > 0.16 {
                    let face = plinth.face_towards(Vec3::Z);
                    let width = (r - cut) * 1.25;
                    plinth.recess(face, width, base * 0.62, 0., 0.10);
                    m.bar(mid, base * 0.79, z + b + 0.045, width + 0.22, 0.08, 0.14);
                    for j in -1..=1 {
                        m.bar(
                            mid + j as f32 * width * 0.25,
                            base * 0.19,
                            z + b - 0.035,
                            0.035,
                            base * 0.62,
                            0.055,
                        );
                    }
                }
                m.attach(plinth, Vec3::new(mid, 0., z), Quat::IDENTITY);
            }
            for (y, thick, scale) in [
                (base, 0.08, 1.04),
                (base + 0.92 * h, 0.12, 1.055),
                (base + 0.92 * h + 0.12, 0.065, 1.1),
            ] {
                let outline = shape.map(|p| p * scale);
                m.attach(
                    Mass::extruded(level, &outline, thick),
                    Vec3::new(mid, y, z),
                    Quat::IDENTITY,
                );
            }
        }
        let stair = (span * 0.83).min(1.85);
        for i in 0..self.steps {
            let y = base - i as f32 * 0.17;
            let run = z + 0.32 + 0.27 * i as f32;
            m.bar(door, 0., run, stair, y, 0.27);
            m.bar(door, y - 0.045, run + 0.15, stair + 0.025, 0.045, 0.03);
        }
        if self.rail {
            for s in [-1., 1.] {
                let x = door + s * (stair * 0.5 - 0.045);
                for (part, at) in handrail(level, Vec3::new(x, base, z + 0.32), self.steps) {
                    m.attach(part, at, Quat::IDENTITY);
                }
            }
        }
        if base > 0. {
            m.bar(door, 0., z + 0.0925, stair, base, 0.185);
        }
        if self.fence {
            let len = w * 0.5 - door - stair * 0.5;
            let start = w * 0.5 - len;
            let fence = z + self.bay + 0.65;
            let count = (len / 0.135).ceil() as usize;
            for i in 0..=count {
                m.bar(
                    start + len * i as f32 / count as f32,
                    0.,
                    fence,
                    0.025,
                    1.08,
                    0.025,
                );
            }
            let side_run = fence - z;
            let bars = (side_run / 0.135).ceil() as usize;
            for j in 0..bars {
                m.bar(
                    w * 0.5,
                    0.,
                    z + side_run * j as f32 / bars as f32,
                    0.025,
                    1.08,
                    0.025,
                );
            }
            for y in [0.12, 0.90, 1.02] {
                m.bar(w * 0.5, y, z + side_run * 0.5, 0.035, 0.032, side_run);
                m.bar(start + len * 0.5, y, fence, len, 0.032, 0.04);
            }
        }
        if self.trim {
            for side in [-1., 1.] {
                m.bar(
                    door + side * ((span * 0.6).min(1.32) * 0.5 + 0.09),
                    base,
                    z + 0.14,
                    0.26,
                    0.18,
                    0.34,
                );
                m.bar(
                    door + side * ((span * 0.6).min(1.32) * 0.5 + 0.09),
                    base + h * 0.84 - 0.01,
                    z + 0.17,
                    0.27,
                    0.13,
                    0.36,
                );
            }
            m.bar(
                door,
                base + h * 0.84 + 0.29,
                z + 0.15,
                (span * 0.6).min(1.32) + 0.65,
                0.06,
                0.48,
            );
            m.bar(door + 0.31, base + 1., z - 0.055, 0.05, 0.16, 0.10);
            for (off, size, depth) in [(-0.40, 0.09, 0.15), (-0.13, 0.13, 0.29), (0., 0.075, 0.36)]
            {
                m.bar(0., top + off, z + depth * 0.5, w + depth, size, depth);
            }
            for i in 0..=self.bays * 3 {
                m.bar(
                    (w - 0.24) * (i as f32 / (self.bays * 3) as f32 - 0.5),
                    top - 0.31,
                    z + 0.10,
                    0.1,
                    0.18,
                    0.20,
                );
            }
        }
        if self.rise > 0. {
            let rise = self.rise;
            // Raised coping follows both roof slopes without relying on an
            // angle preset. The ridge and gable ends stay aligned as depth changes.
            if self.trim {
                let slope = (z * 0.57).hypot(rise);
                for sign in [-1., 1.] {
                    let x = sign * (w * 0.5 - 0.07);
                    for side in [-1., 1.] {
                        let beam = Mass::block(level, Vec3::new(0.18, slope, 0.18));
                        m.attach(
                            beam,
                            Vec3::new(x, top + 0.065, side * z),
                            Quat::from_rotation_x(-side * (z * 0.57).atan2(rise)),
                        );
                    }
                    m.bar(x, top + rise - 0.02, 0., 0.18, 0.17, d * 0.43);
                    m.bar(x, top - 0.03, z + 0.04, 0.24, 0.21, 0.20);
                }
                m.bar(0., top + rise - 0.02, z * 0.43, w, 0.09, 0.12);
            }
            let mut roof = Mass::block(level, Vec3::new(w, rise, d));
            for v in &mut roof.vertices {
                if v.y > 0. {
                    v.z *= 0.43;
                }
            }
            m.attach(roof, Vec3::Y * top, Quat::IDENTITY);
            for i in 0..if rise >= 0.75 { self.dormers } else { 0 } {
                let pitch = w / self.dormers as f32;
                let x = (i as f32 + 0.5) * pitch - w * 0.5;
                let dw = (pitch * 0.73).min(1.54);
                let dh = rise * 0.81;
                let mut dormer = Mass::block(level, Vec3::new(dw, dh, z * 0.57));
                let cap = dormer.face_towards(Vec3::Z);
                dormer.recess(cap, dw * 0.72, dh * 0.77, 0., 0.12);
                m.attach(
                    dormer,
                    Vec3::new(x, top + rise * 0.08, z * 0.715),
                    Quat::IDENTITY,
                );
                m.sash(
                    x,
                    top + rise * 0.08 + dh * 0.115,
                    z - 0.02,
                    dw * 0.72,
                    dh * 0.77,
                    false,
                );
                let half = dw * 0.59;
                let pediment = Mass::extruded(
                    level,
                    &[
                        Vec2::new(-half, 0.),
                        Vec2::new(half, 0.),
                        Vec2::new(0., -0.23 * dw),
                    ],
                    z * 0.57 + 0.13,
                );
                if self.trim {
                    m.bar(
                        x,
                        top + rise * 0.89 - 0.035,
                        z + 0.055,
                        2. * half,
                        0.065,
                        0.21,
                    );
                    for s in [-1., 1.] {
                        let rod = Mass::block(level, Vec3::new(0.06, half.hypot(0.23 * dw), 0.065));
                        m.attach(
                            rod,
                            Vec3::new(x + s * half, top + rise * 0.89, z + 0.145),
                            Quat::from_rotation_z(s * half.atan2(0.23 * dw)),
                        );
                    }
                }
                m.attach(
                    pediment,
                    Vec3::new(x, top + rise * 0.89, z * 0.43),
                    Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
                );
            }
        }
        if self.chimneys {
            for s in [-1., 1.] {
                let x = s * (w * 0.5 - 0.36);
                let y = top + self.rise;
                m.bar(x, y - 0.08, 0., 0.58, 0.62, 0.94);
                m.bar(x, y + 0.54, 0., 0.71, 0.11, 1.05);
                for dz in [-0.21, 0.21] {
                    let ring: Vec<_> = (0..12)
                        .map(|i| Vec2::from_angle(i as f32 * std::f32::consts::TAU / 12.) * 0.135)
                        .collect();
                    m.attach(
                        Mass::extruded(level, &ring, 0.29),
                        Vec3::new(x, y + 0.65, dz),
                        Quat::IDENTITY,
                    );
                }
            }
        }
        if self.mirror {
            for v in &mut m.vertices {
                v.x = -v.x;
            }
            for f in &mut m.faces {
                f.reverse();
            }
        }
        m.design = Some(self);
        m
    }
}

#[derive(Clone, Copy)]
pub enum Action {
    Create,
    Update,
    Divide,
    Panels,
    Frame,
}

#[derive(Resource)]
pub struct Desk {
    pub house: House,
    pub cols: usize,
    pub rows: usize,
    pub ratio: f32,
    pub depth: f32,
    pub action: Option<Action>,
    pub note: String,
    pub origin: Vec2,
    pub loaded: Option<(Entity, House)>,
    pub frame: Option<(Vec3, Vec3)>,
}
impl Default for Desk {
    fn default() -> Self {
        Self {
            house: default(),
            cols: 3,
            rows: 2,
            ratio: 0.55,
            depth: 0.18,
            action: None,
            note: String::new(),
            origin: Vec2::new(-8., 4.),
            loaded: None,
            frame: None,
        }
    }
}

pub fn focus(
    mut desk: ResMut<Desk>,
    mut camera: Single<
        (
            &mut Transform,
            &mut crate::navigation::FlyCamera,
            &mut Projection,
        ),
        With<crate::camera::ViewportCamera>,
    >,
) {
    let Some((center, size)) = desk.frame.take() else {
        return;
    };
    let (view, fly, projection) = &mut *camera;
    match &mut **projection {
        Projection::Perspective(p) => {
            let direction =
                Vec3::new(-0.47, if size.y > size.z { -0.075 } else { 0.35 }, 1.).normalize();
            let ideal = (size.y + size.z * direction.y.abs())
                .max((size.x + size.z * direction.x.abs()) / p.aspect_ratio.max(0.2));
            let distance = ideal * 0.61 / (p.fov * 0.5).tan() + size.z * 0.5;
            **view = Transform::from_translation(center + direction * distance)
                .looking_at(center, Vec3::Y);
            **fly = crate::navigation::FlyCamera::new(view, fly.speed);
        }
        Projection::Orthographic(p) => {
            let forward = *view.forward();
            view.translation = center - forward * 20.;
            p.scaling_mode = bevy::camera::ScalingMode::FixedVertical {
                viewport_height: size.length() * 1.15,
            };
        }
        _ => {}
    }
}

pub fn bounds(mass: &Mass, world: &GlobalTransform) -> (Vec3, Vec3) {
    let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
    for &point in &mass.vertices {
        let p = world.transform_point(point);
        lo = lo.min(p);
        hi = hi.max(p);
    }
    ((lo + hi) * 0.5, hi - lo)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn front_step_handrail_is_closed_and_clear_of_itself() {
        let mut report = crate::solid::check::Report::default();
        for steps in [1, 2, 6, 12] {
            let parts: Vec<_> = handrail(0, Vec3::new(1., steps as f32 * 0.17, 2.), steps)
                .into_iter()
                .map(|(part, at)| {
                    let vertices = part.vertices.iter().map(|&v| v + at).collect();
                    crate::solid::check::of_solid(&(vertices, part.faces))
                })
                .collect();
            report.add(format!("{steps} steps"), &parts, true);
        }
        report.finish();
    }
    #[test]
    fn generated_shells_are_closed_and_triangulated() {
        for h in [
            House::default(),
            House {
                floors: 1,
                bays: 2,
                bay: 0.,
                rise: 0.,
                steps: 0,
                mirror: true,
                ..default()
            },
            House {
                bays: 6,
                floors: 5,
                width: 10.,
                dormers: 3,
                ..default()
            },
        ] {
            let m = h.build(4);
            let mut edges = std::collections::HashSet::new();
            for (i, f) in m.faces.iter().enumerate() {
                let n = m.normal(i);
                assert!(n.is_normalized(), "normal {i}");
                for (&a, &b) in f.iter().zip(f.iter().cycle().skip(1)) {
                    assert!(edges.insert((a, b)));
                    assert!(n.dot(m.vertices[a as usize] - m.centroid(i)).abs() < 1e-4);
                }
            }
            assert!(edges.iter().all(|&(a, b)| edges.contains(&(b, a))));
            let (_, map) = super::super::build(&m);
            assert_eq!(
                map.faces.len(),
                m.faces.iter().map(|f| f.len() - 2).sum::<usize>()
            );
        }
    }
}
