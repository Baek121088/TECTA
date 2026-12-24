//! Procedural architectural detail on wall faces.
//!
//! Each wall face (A, the left of start → end, and B) can carry mouldings
//! that are swept along the wall path (baseboard, chair rail, crown),
//! frame panelling, and a cladding (brick, ashlar, lap siding or battens).
//! A coping can cap the wall. Only these parameters are stored, in [`Wall`];
//! the geometry is generated with the wall mesh, so it follows every wall
//! edit, curve and undo step. Mouldings meet the next wall in a mitre.

use bevy::prelude::*;

use super::Wall;
use super::geometry::{CONNECT_TOLERANCE, MeshData, signed_area, triangulate};

/// Cross-section shape of a moulding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Square,
    Chamfer,
    Ogee,
    Bead,
    Cove,
    Stepped,
}

impl Profile {
    pub fn label(self) -> &'static str {
        match self {
            Self::Square => "Square",
            Self::Chamfer => "Flat cut",
            Self::Ogee => "Ogee",
            Self::Bead => "Bead",
            Self::Cove => "Cove",
            Self::Stepped => "Stepped",
        }
    }

    /// Points of the section from the wall face at the bottom (0, 0) out
    /// and up to the wall face at the top (0, 1), with whether the surface
    /// is smooth through each point. `d` is the distance out of the face.
    fn points(self) -> Vec<(Vec2, bool)> {
        let sharp = |d: f32, v: f32| (Vec2::new(d, v), false);
        let curve = |n: usize, f: &dyn Fn(f32) -> Vec2| -> Vec<(Vec2, bool)> {
            (0..=n)
                .map(|i| {
                    let t = i as f32 / n as f32;
                    (f(t), i != 0 && i != n)
                })
                .collect()
        };
        let pi = std::f32::consts::PI;
        let mut p = Vec::new();
        match self {
            Self::Square => p.extend([sharp(0., 0.), sharp(1., 0.), sharp(1., 1.), sharp(0., 1.)]),
            Self::Chamfer => p.extend([
                sharp(0., 0.),
                sharp(1., 0.),
                sharp(1., 0.72),
                sharp(0.55, 1.),
                sharp(0., 1.),
            ]),
            Self::Ogee => {
                p.extend([sharp(0., 0.), sharp(1., 0.), sharp(1., 0.55)]);
                p.extend(curve(10, &|t| {
                    let d = 1.0 - 0.62 * (0.5 - 0.5 * (pi * t).cos());
                    Vec2::new(d, 0.58 + 0.34 * t)
                }));
                p.extend([sharp(0.38, 1.), sharp(0., 1.)]);
            }
            Self::Bead => {
                p.extend([sharp(0., 0.), sharp(0.3, 0.)]);
                p.extend(curve(12, &|t| {
                    let a = -pi * 0.5 + pi * t;
                    Vec2::new(0.3 + 0.7 * a.cos(), 0.5 + 0.5 * a.sin())
                }));
                p.push(sharp(0., 1.));
            }
            Self::Cove => {
                p.extend([sharp(0., 0.), sharp(0.1, 0.), sharp(0.1, 0.1)]);
                p.extend(curve(12, &|t| {
                    let a = pi * 0.5 * t;
                    Vec2::new(1.0 - 0.9 * a.cos(), 0.1 + 0.8 * a.sin())
                }));
                p.extend([sharp(1., 0.9), sharp(1., 1.), sharp(0., 1.)]);
            }
            Self::Stepped => p.extend([
                sharp(0., 0.),
                sharp(0.22, 0.),
                sharp(0.22, 0.3),
                sharp(0.48, 0.3),
                sharp(0.48, 0.58),
                sharp(0.76, 0.58),
                sharp(0.76, 0.84),
                sharp(1., 0.84),
                sharp(1., 1.),
                sharp(0., 1.),
            ]),
        }
        // Drop repeated points where a curve joins a straight run.
        p.dedup_by(|b, a| a.0.distance(b.0) < 1e-5);
        p
    }
}

/// A moulding swept along a face. `at` is the centre height of a chair
/// rail above the wall's base; other mouldings sit at the base or the top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moulding {
    pub enabled: bool,
    pub profile: Profile,
    pub height: f32,
    pub depth: f32,
    pub at: f32,
}

impl Moulding {
    const fn new(profile: Profile, height: f32, depth: f32) -> Self {
        Self {
            enabled: false,
            profile,
            height,
            depth,
            at: 0.9,
        }
    }

    fn on(self) -> Self {
        Self {
            enabled: true,
            ..self
        }
    }
}

/// Frame panelling (wainscot) between the baseboard and the chair rail.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panels {
    pub enabled: bool,
    /// Target panel width; panels are fitted to the face.
    pub width: f32,
    /// Top of the panelling above the base when there is no chair rail.
    pub top: f32,
    /// Width of the frame moulding.
    pub frame: f32,
    pub relief: f32,
    /// A bevelled raised field inside each frame.
    pub raised: bool,
}

impl Default for Panels {
    fn default() -> Self {
        Self {
            enabled: false,
            width: 0.7,
            top: 0.85,
            frame: 0.045,
            relief: 0.014,
            raised: true,
        }
    }
}

/// Upright strips on the face at bay spacing: flat pilasters (lesenes) or
/// stepped buttresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PierKind {
    Pilaster,
    Buttress,
}

impl PierKind {
    pub const ALL: [Self; 2] = [Self::Pilaster, Self::Buttress];

    pub fn label(self) -> &'static str {
        match self {
            Self::Pilaster => "Pilaster",
            Self::Buttress => "Buttress",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piers {
    pub enabled: bool,
    pub kind: PierKind,
    /// Target bay width; bays are fitted to the face.
    pub spacing: f32,
    pub width: f32,
    /// How far they stand out of the face (at the foot, for buttresses).
    pub depth: f32,
    /// Also at both ends of the face.
    pub ends: bool,
}

impl Default for Piers {
    fn default() -> Self {
        Self {
            enabled: false,
            kind: PierKind::Pilaster,
            spacing: 4.0,
            width: 0.45,
            depth: 0.12,
            ends: true,
        }
    }
}

/// A band of small round arches on corbels under the top of the face (an
/// arched corbel table, or Lombard band), with a fillet over them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frieze {
    pub enabled: bool,
    /// Target arch span; arches are fitted to the face.
    pub span: f32,
    pub depth: f32,
}

impl Default for Frieze {
    fn default() -> Self {
        Self {
            enabled: false,
            span: 0.6,
            depth: 0.06,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CladdingKind {
    None,
    Brick,
    Ashlar,
    Siding,
    Battens,
}

impl CladdingKind {
    pub const ALL: [Self; 5] = [
        Self::None,
        Self::Brick,
        Self::Ashlar,
        Self::Siding,
        Self::Battens,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Brick => "Brick",
            Self::Ashlar => "Ashlar stone",
            Self::Siding => "Lap siding",
            Self::Battens => "Board and batten",
        }
    }

    /// Unit length, course height, joint and relief typical for the kind.
    pub fn defaults(self) -> Cladding {
        let (length, course, joint, relief) = match self {
            Self::None | Self::Brick => (0.215, 0.065, 0.010, 0.008),
            Self::Ashlar => (0.6, 0.3, 0.012, 0.03),
            Self::Siding => (1.0, 0.16, 0.0, 0.022),
            Self::Battens => (0.4, 0.05, 0.0, 0.02),
        };
        Cladding {
            kind: self,
            length,
            course,
            joint,
            relief,
            variation: 0.5,
            seed: 0,
        }
    }
}

/// Relief cladding over the face. For battens `length` is the spacing and
/// `course` the batten width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cladding {
    pub kind: CladdingKind,
    pub length: f32,
    pub course: f32,
    pub joint: f32,
    pub relief: f32,
    /// 0 is machine-perfect; 1 is irregular, hand-laid work.
    pub variation: f32,
    pub seed: u32,
}

/// Everything on one face of a wall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceDetail {
    pub baseboard: Moulding,
    pub chair_rail: Moulding,
    pub crown: Moulding,
    /// String courses: bands across the face at their `at` heights.
    pub courses: [Moulding; 3],
    pub piers: Piers,
    pub frieze: Frieze,
    pub panels: Panels,
    pub cladding: Cladding,
}

impl Default for FaceDetail {
    fn default() -> Self {
        let course = |at: f32| Moulding {
            at,
            ..Moulding::new(Profile::Square, 0.12, 0.05)
        };
        Self {
            baseboard: Moulding::new(Profile::Chamfer, 0.12, 0.016),
            chair_rail: Moulding::new(Profile::Bead, 0.05, 0.022),
            crown: Moulding::new(Profile::Cove, 0.12, 0.10),
            courses: [course(3.0), course(6.0), course(9.0)],
            piers: Piers::default(),
            frieze: Frieze::default(),
            panels: Panels::default(),
            cladding: CladdingKind::None.defaults(),
        }
    }
}

/// One-click looks for a face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Plain,
    Skirting,
    Classic,
    Panelled,
    Gallery,
    Brick,
    Stone,
    Siding,
    Battens,
    Romanesque,
}

impl Preset {
    pub const ALL: [Self; 10] = [
        Self::Plain,
        Self::Skirting,
        Self::Classic,
        Self::Panelled,
        Self::Gallery,
        Self::Brick,
        Self::Stone,
        Self::Siding,
        Self::Battens,
        Self::Romanesque,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Romanesque => "Romanesque",
            Self::Plain => "Plain",
            Self::Skirting => "Skirting",
            Self::Classic => "Classic",
            Self::Panelled => "Panelled",
            Self::Gallery => "Gallery",
            Self::Brick => "Brick",
            Self::Stone => "Stone",
            Self::Siding => "Siding",
            Self::Battens => "Battens",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Plain => "No detail",
            Self::Skirting => "Square skirting board",
            Self::Classic => "Ogee skirting, bead chair rail and cove cornice",
            Self::Panelled => "Raised-panel wainscot under a chair rail, stepped crown",
            Self::Gallery => "Tall skirting and stepped crown, plain walls",
            Self::Brick => "Running-bond brick",
            Self::Stone => "Ashlar blocks with chamfered joints over a plinth",
            Self::Siding => "Horizontal lap boards",
            Self::Battens => "Vertical board and batten",
            Self::Romanesque => {
                "Brick between pilasters, a string course and an arched corbel band"
            }
        }
    }

    pub fn apply(self) -> FaceDetail {
        let base = FaceDetail::default();
        let mut d = base;
        match self {
            Self::Plain => {}
            Self::Skirting => {
                d.baseboard = Moulding::new(Profile::Square, 0.1, 0.014).on();
            }
            Self::Classic => {
                d.baseboard = Moulding::new(Profile::Ogee, 0.16, 0.02).on();
                d.chair_rail = Moulding::new(Profile::Bead, 0.05, 0.022).on();
                d.crown = Moulding::new(Profile::Cove, 0.13, 0.11).on();
            }
            Self::Panelled => {
                d.baseboard = Moulding::new(Profile::Ogee, 0.16, 0.022).on();
                d.chair_rail = Moulding::new(Profile::Ogee, 0.06, 0.028).on();
                d.chair_rail.at = 0.95;
                d.crown = Moulding::new(Profile::Stepped, 0.16, 0.12).on();
                d.panels.enabled = true;
            }
            Self::Gallery => {
                d.baseboard = Moulding::new(Profile::Stepped, 0.22, 0.022).on();
                d.crown = Moulding::new(Profile::Stepped, 0.2, 0.14).on();
            }
            Self::Brick => d.cladding = CladdingKind::Brick.defaults(),
            Self::Stone => {
                d.baseboard = Moulding::new(Profile::Chamfer, 0.45, 0.05).on();
                d.cladding = CladdingKind::Ashlar.defaults();
            }
            Self::Siding => {
                d.baseboard = Moulding::new(Profile::Square, 0.2, 0.03).on();
                d.cladding = CladdingKind::Siding.defaults();
            }
            Self::Battens => d.cladding = CladdingKind::Battens.defaults(),
            Self::Romanesque => {
                d.baseboard = Moulding::new(Profile::Chamfer, 0.45, 0.06).on();
                d.courses[0] = Moulding {
                    at: 1.2,
                    ..Moulding::new(Profile::Chamfer, 0.1, 0.05).on()
                };
                d.piers.enabled = true;
                d.frieze.enabled = true;
                d.cladding = CladdingKind::Brick.defaults();
            }
        }
        d
    }
}

/// A cap over the top of the wall, wider than the wall on both sides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coping {
    pub enabled: bool,
    pub overhang: f32,
    pub height: f32,
    /// Sloped top that sheds water to both sides.
    pub weathered: bool,
}

impl Default for Coping {
    fn default() -> Self {
        Self {
            enabled: false,
            overhang: 0.04,
            height: 0.06,
            weathered: true,
        }
    }
}

/// Detail parameters of a wall: face A (left of start → end), face B and
/// the coping.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct WallDetail {
    pub a: FaceDetail,
    pub b: FaceDetail,
    pub coping: Coping,
}

impl FaceDetail {
    fn is_empty(&self) -> bool {
        !self.baseboard.enabled
            && !self.chair_rail.enabled
            && !self.crown.enabled
            && !self.panels.enabled
            && self.courses.iter().all(|c| !c.enabled)
            && !self.piers.enabled
            && !self.frieze.enabled
            && self.cladding.kind == CladdingKind::None
    }
}

impl WallDetail {
    pub fn is_empty(&self) -> bool {
        self.a.is_empty() && self.b.is_empty() && !self.coping.enabled
    }

    /// How far what covers a face stands out from it, from `foot` up: its
    /// cladding, and the plinth if that reaches so high.
    pub fn cover(&self, face: super::Face, foot: f32) -> f32 {
        let own = match face {
            super::Face::Left => &self.a,
            super::Face::Right => &self.b,
            _ => return 0.0,
        };
        let (c, plinth) = (&own.cladding, &own.baseboard);
        let clad = if c.kind == CladdingKind::None {
            0.0
        } else {
            c.relief.max(0.0)
        };
        if plinth.enabled && plinth.height > foot {
            clad.max(plinth.depth)
        } else {
            clad
        }
    }
}

/// Where a wall end meets exactly one other wall end: the mitre plane
/// (through `point`, normal `normal`) and the end's outward tangent.
#[derive(Clone, Copy, Debug)]
pub struct Join {
    point: Vec2,
    normal: Vec2,
    tangent: Vec2,
}

impl Join {
    /// Distance to move `p` along the end tangent to reach the mitre plane.
    fn extension(&self, p: Vec2) -> f32 {
        -((p - self.point).dot(self.normal)) / self.tangent.dot(self.normal)
    }
}

/// Outward tangent of a wall at `end` (0 start, 1 end).
fn end_tangent(wall: &Wall) -> [Vec2; 2] {
    let line = wall.polyline();
    let n = line.len() - 1;
    [
        (line[0] - line[1]).normalize_or(Vec2::NEG_X),
        (line[n] - line[n - 1]).normalize_or(Vec2::X),
    ]
}

/// A plan point `depth` in front of the face on `side` (+1 face A, -1
/// face B), at the middle of the wall: used to tell which way a face looks.
pub fn face_probe(wall: &Wall, side: f32, depth: f32) -> Vec2 {
    let line = wall.polyline();
    let k = (line.len() - 2) / 2;
    let (a, b) = (line[k], line[k + 1]);
    let left = (b - a).normalize_or(Vec2::X).perp();
    (a + b) * 0.5 + left * side * (wall.thickness * 0.5 + depth)
}

/// Mitre joins of wall `index` with the other walls of its level.
pub fn joins(index: usize, walls: &[Wall]) -> [Option<Join>; 2] {
    let wall = &walls[index];
    let tangents = end_tangent(wall);
    let tolerance = CONNECT_TOLERANCE * 10.0;
    [0usize, 1].map(|end| {
        let point = wall.endpoint(end);
        let mut found = None;
        let mut count = 0;
        for (j, other) in walls.iter().enumerate() {
            if j == index || other.length() < 1e-4 {
                continue;
            }
            for other_end in [0usize, 1] {
                if other.endpoint(other_end).distance(point) <= tolerance {
                    count += 1;
                    found = Some(end_tangent(other)[other_end]);
                }
            }
        }
        let other = found.filter(|_| count == 1)?;
        let tangent = tangents[end];
        let normal = (tangent - other).try_normalize()?;
        (tangent.dot(normal) > 0.2).then_some(Join {
            point,
            normal,
            tangent,
        })
    })
}

/// One face of the wall as a polyline at the face, with vertex directions
/// out of the face (radial on curves, so it lies on the wall's own face).
struct Face {
    centre: Vec<Vec2>,
    out: Vec<Vec2>,
    /// Arc length along the face at each vertex.
    s: Vec<f32>,
    /// Offset of the face from the centre line.
    offset: f32,
    base: f32,
    top: f32,
    /// Range of the face along `s`, extended or cut by the mitres.
    from: f32,
    to: f32,
}

impl Face {
    fn new(wall: &Wall, side: f32, joins: [Option<Join>; 2]) -> Self {
        let centre = wall.polyline();
        let n = centre.len();
        let left: Vec<Vec2> = centre
            .windows(2)
            .map(|w| (w[1] - w[0]).normalize_or(Vec2::X).perp())
            .collect();
        let out: Vec<Vec2> = (0..n)
            .map(|k| {
                let l = match k {
                    0 => left[0],
                    k if k == n - 1 => left[n - 2],
                    k => (left[k - 1] + left[k]).normalize_or(left[k]),
                };
                l * side
            })
            .collect();
        let offset = wall.thickness * 0.5;
        let mut s = vec![0.0];
        for k in 1..n {
            let a = centre[k - 1] + out[k - 1] * offset;
            let b = centre[k] + out[k] * offset;
            s.push(s[k - 1] + a.distance(b));
        }
        let length = s[n - 1];
        let mut face = Self {
            centre,
            out,
            s,
            offset,
            base: wall.elevation,
            top: wall.elevation + wall.height,
            from: 0.0,
            to: length,
        };
        if let Some(j) = joins[0] {
            face.from = -j.extension(face.plan(0.0, 0.0));
        }
        if let Some(j) = joins[1] {
            face.to = length + j.extension(face.plan(length, 0.0));
        }
        face
    }

    fn segment(&self, s: f32) -> (usize, f32) {
        let last = self.s.len() - 2;
        let k = self
            .s
            .windows(2)
            .position(|w| s <= w[1])
            .unwrap_or(last)
            .min(last);
        let span = (self.s[k + 1] - self.s[k]).max(1e-6);
        (k, (s - self.s[k]) / span)
    }

    /// Plan position at `s` along the face, `d` out of it. Past the ends it
    /// continues along the end segments.
    fn plan(&self, s: f32, d: f32) -> Vec2 {
        let (k, f) = self.segment(s);
        let centre = self.centre[k].lerp(self.centre[k + 1], f);
        let out = self.out[k].lerp(self.out[k + 1], f);
        centre + out * (self.offset + d)
    }

    fn point(&self, s: f32, d: f32, y: f32) -> Vec3 {
        let p = self.plan(s, d);
        Vec3::new(p.x, y, p.y)
    }

    /// Where plan point `p` lies along the face.
    fn locate(&self, p: Vec2) -> f32 {
        let mut best = (f32::INFINITY, 0.0);
        for k in 0..self.centre.len() - 1 {
            let a = self.centre[k] + self.out[k] * self.offset;
            let b = self.centre[k + 1] + self.out[k + 1] * self.offset;
            let d = b - a;
            let f = ((p - a).dot(d) / d.length_squared().max(1e-12)).clamp(0.0, 1.0);
            let distance = p.distance(a + d * f);
            if distance < best.0 {
                best = (distance, self.s[k] + (self.s[k + 1] - self.s[k]) * f);
            }
        }
        best.1
    }

    fn normal(&self, s: f32) -> Vec3 {
        let (k, f) = self.segment(s);
        let n = self.out[k].lerp(self.out[k + 1], f).normalize_or(Vec2::Y);
        Vec3::new(n.x, 0.0, n.y)
    }
}

/// A flat quad facing the side `hint` points to.
fn flat(data: &mut MeshData, q: [Vec3; 4], hint: Vec3) {
    let mut n = (q[2] - q[0]).cross(q[3] - q[1]);
    if n.length_squared() < 1e-14 {
        return;
    }
    if n.dot(hint) < 0.0 {
        n = -n;
    }
    let n = n.normalize();
    data.smooth_quad(q, [n; 4], |p| crate::uv::project(p, n));
}

/// Where a sweep's section stands: a centre-line point, face A's normal
/// there, and the mitre if it is a joined wall end.
type Station = (Vec2, Vec2, Option<Join>);

/// Sweeps a closed section along the wall path. The section is given in
/// (lateral offset from the centre line, height) coordinates; its closing
/// edge (last → first point) is not drawn, it lies against the wall. The
/// ends are mitred to the joined walls and capped.
fn sweep(data: &mut MeshData, wall: &Wall, joins: [Option<Join>; 2], section: &[(Vec2, bool)]) {
    let path = Face::new(wall, 1.0, [None, None]);
    let n = path.centre.len();
    let stations: Vec<Station> = (0..n)
        .map(|k| {
            let join = match k {
                0 => joins[0],
                k if k == n - 1 => joins[1],
                _ => None,
            };
            (path.centre[k], path.out[k], join)
        })
        .collect();
    sweep_along(data, &stations, section);
}

/// Like [`sweep`], over the spans (along `face`) a band keeps clear of
/// openings: a span that reaches an end of the face is mitred there, the
/// others end square at the opening.
fn sweep_spans(
    data: &mut MeshData,
    wall: &Wall,
    face: &Face,
    joins: [Option<Join>; 2],
    section: &[(Vec2, bool)],
    spans: &[(f32, f32)],
) {
    let path = Face::new(wall, 1.0, [None, None]);
    let n = path.centre.len();
    let last = face.s[n - 1];
    let at = |s: f32| {
        let (k, f) = face.segment(s.clamp(0.0, last));
        let out = path.out[k]
            .lerp(path.out[k + 1], f)
            .normalize_or(path.out[k]);
        (path.centre[k].lerp(path.centre[k + 1], f), out, None)
    };
    for &(sa, sb) in spans {
        let mut stations: Vec<Station> = Vec::new();
        stations.push(if sa <= face.from + 1e-4 {
            (path.centre[0], path.out[0], joins[0])
        } else {
            at(sa)
        });
        for k in 1..n - 1 {
            if face.s[k] > sa + 1e-4 && face.s[k] < sb - 1e-4 {
                stations.push((path.centre[k], path.out[k], None));
            }
        }
        stations.push(if sb >= face.to - 1e-4 {
            (path.centre[n - 1], path.out[n - 1], joins[1])
        } else {
            at(sb)
        });
        sweep_along(data, &stations, section);
    }
}

fn sweep_along(data: &mut MeshData, stations: &[Station], section: &[(Vec2, bool)]) {
    let n = stations.len();
    if section.len() < 3 || n < 2 {
        return;
    }
    let points: Vec<Vec2> = section.iter().map(|(p, _)| *p).collect();
    // Normals point away from the inside of the section.
    let winding = signed_area(&points).signum();
    let seg_normal = |j: usize| {
        let d = points[j + 1] - points[j];
        Vec2::new(d.y, -d.x).normalize_or(Vec2::Y) * winding
    };
    let point_normal = |j: usize, from_segment: usize| {
        if section[j].1 && j > 0 && j + 1 < points.len() {
            (seg_normal(j - 1) + seg_normal(j)).normalize_or(seg_normal(from_segment))
        } else {
            seg_normal(from_segment)
        }
    };
    // Plan position of a section point at station `k`.
    let place = |k: usize, lateral: f32| -> Vec2 {
        let (centre, out, join) = stations[k];
        let mut p = centre + out * lateral;
        if let Some(j) = join {
            p += j.tangent * j.extension(p);
        }
        p
    };
    let to3 = |p: Vec2, y: f32| Vec3::new(p.x, y, p.y);
    let dir3 = |k: usize, n2: Vec2| {
        let o = stations[k].1;
        Vec3::new(o.x * n2.x, n2.y, o.y * n2.x)
    };
    for j in 0..points.len() - 1 {
        let (a, b) = (points[j], points[j + 1]);
        let (na, nb) = (point_normal(j, j), point_normal(j + 1, j));
        for k in 0..n - 1 {
            let q = [
                to3(place(k, a.x), a.y),
                to3(place(k + 1, a.x), a.y),
                to3(place(k + 1, b.x), b.y),
                to3(place(k, b.x), b.y),
            ];
            let normals = [dir3(k, na), dir3(k + 1, na), dir3(k + 1, nb), dir3(k, nb)];
            let face_n =
                crate::uv::quad_normal(q, (normals[0] + normals[2]).normalize_or(normals[0]));
            data.smooth_quad(q, normals, |p| crate::uv::project(p, face_n));
        }
    }
    // End caps, on the mitre plane where joined.
    // A section given closed (first point repeated) caps without the copy.
    let open = if points.len() > 3 && points[0].distance(points[points.len() - 1]) < 1e-6 {
        &points[..points.len() - 1]
    } else {
        &points[..]
    };
    let tris = triangulate(open);
    for k in [0, n - 1] {
        let tangent = if k == 0 {
            stations[0].0 - stations[1].0
        } else {
            stations[k].0 - stations[k - 1].0
        }
        .normalize_or(Vec2::X);
        let normal = Vec3::new(tangent.x, 0.0, tangent.y);
        for t in &tris {
            let corners = t.map(|i| to3(place(k, points[i].x), points[i].y));
            data.triangle(corners, normal, |p| crate::uv::project(p, normal));
        }
    }
}

/// The extent along the face of an opening outline (face s, height) where
/// it crosses the band of heights `y0..y1`.
fn band_extent(outline: &[Vec2], y0: f32, y1: f32) -> Option<(f32, f32)> {
    let mut range: Option<(f32, f32)> = None;
    let mut take = |x: f32| {
        range = Some(range.map_or((x, x), |(a, b)| (a.min(x), b.max(x))));
    };
    for (&p, &q) in outline.iter().zip(outline.iter().cycle().skip(1)) {
        let dy = q.y - p.y;
        if dy.abs() < 1e-6 {
            if p.y >= y0 && p.y <= y1 {
                take(p.x);
                take(q.x);
            }
            continue;
        }
        let (mut t0, mut t1) = ((y0 - p.y) / dy, (y1 - p.y) / dy);
        if t0 > t1 {
            std::mem::swap(&mut t0, &mut t1);
        }
        let (t0, t1) = (t0.max(0.0), t1.min(1.0));
        if t0 <= t1 {
            take(p.x + (q.x - p.x) * t0);
            take(p.x + (q.x - p.x) * t1);
        }
    }
    range
}

/// A closed section (`d` out of the face, height) extruded along the face
/// from `s0` to `s1`; the edge from the last point back to the first lies
/// on the wall and is not drawn.
fn pier(data: &mut MeshData, face: &Face, [s0, s1]: [f32; 2], section: &[Vec2]) {
    let centre = {
        let c = section.iter().copied().sum::<Vec2>() / section.len() as f32;
        face.point((s0 + s1) * 0.5, c.x, c.y)
    };
    let m = section.len();
    for i in 0..m - 1 {
        let (a, b) = (section[i], section[i + 1]);
        let q = [
            face.point(s0, a.x, a.y),
            face.point(s1, a.x, a.y),
            face.point(s1, b.x, b.y),
            face.point(s0, b.x, b.y),
        ];
        let mid = (q[0] + q[1] + q[2] + q[3]) * 0.25;
        flat(data, q, mid - centre);
    }
    for (s, sign) in [(s0, -1.0), (s1, 1.0)] {
        let tangent = (face.point(s1, 0.0, 0.0) - face.point(s0, 0.0, 0.0)).normalize_or(Vec3::X);
        let cap_n = tangent * sign;
        for t in triangulate(section) {
            let corners = t.map(|i| face.point(s, section[i].x, section[i].y));
            data.triangle(corners, cap_n, |p| crate::uv::project(p, cap_n));
        }
    }
}

/// A flat shape on the face (face s, height), raised `depth` out of it.
fn relief(data: &mut MeshData, face: &Face, outline: &[Vec2], depth: f32) {
    let centre = {
        let c = outline.iter().copied().sum::<Vec2>() / outline.len() as f32;
        face.point(c.x, depth * 0.5, c.y)
    };
    let out = face.normal(outline.iter().map(|p| p.x).sum::<f32>() / outline.len() as f32);
    for t in triangulate(outline) {
        let corners = t.map(|i| face.point(outline[i].x, depth, outline[i].y));
        data.triangle(corners, out, |p| crate::uv::project(p, out));
    }
    for (&a, &b) in outline.iter().zip(outline.iter().cycle().skip(1)) {
        let q = [
            face.point(a.x, 0.0, a.y),
            face.point(b.x, 0.0, b.y),
            face.point(b.x, depth, b.y),
            face.point(a.x, depth, a.y),
        ];
        let mid = (q[0] + q[1] + q[2] + q[3]) * 0.25;
        flat(data, q, mid - centre);
    }
}

/// Section of a moulding on face `side` (+1 face A, -1 face B), between
/// heights `y0` and `y0 + height`; `flip` hangs it from the top.
fn moulding_section(
    m: &Moulding,
    side: f32,
    offset: f32,
    y0: f32,
    flip: bool,
) -> Vec<(Vec2, bool)> {
    m.profile
        .points()
        .into_iter()
        .map(|(p, smooth)| {
            let v = if flip { 1.0 - p.y } else { p.y };
            (
                Vec2::new(side * (offset + p.x * m.depth), y0 + v * m.height),
                smooth,
            )
        })
        .collect()
}

/// Deterministic noise in [0, 1) for irregular masonry.
fn hash(a: u32, b: u32, seed: u32) -> f32 {
    let mut h = a
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(b.wrapping_mul(0x85EB_CA77))
        .wrapping_add(seed.wrapping_mul(0xC2B2_AE3D));
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// A raised block on the face over `[s0, s1] × [y0, y1]`: straight sides up
/// to `relief - bevel_depth`, then a bevel inset by `bevel` to the front.
#[allow(clippy::too_many_arguments)]
fn block(
    data: &mut MeshData,
    face: &Face,
    [s0, s1]: [f32; 2],
    [y0, y1]: [f32; 2],
    relief: f32,
    bevel: f32,
    bevel_depth: f32,
) {
    let bevel = bevel.min((s1 - s0) * 0.45).min((y1 - y0) * 0.45).max(0.0);
    let shoulder = (relief - bevel_depth).max(0.0);
    let out = face.normal((s0 + s1) * 0.5);
    let centre = face.point((s0 + s1) * 0.5, relief * 0.5, (y0 + y1) * 0.5);
    let rect = |inset: f32, d: f32| {
        [
            face.point(s0 + inset, d, y0 + inset),
            face.point(s1 - inset, d, y0 + inset),
            face.point(s1 - inset, d, y1 - inset),
            face.point(s0 + inset, d, y1 - inset),
        ]
    };
    let foot = rect(0.0, 0.0);
    let shoulder_ring = rect(0.0, shoulder);
    let front = rect(bevel, relief);
    flat(data, front, out);
    for i in 0..4 {
        let k = (i + 1) % 4;
        let side = [foot[i], foot[k], shoulder_ring[k], shoulder_ring[i]];
        let mid = (side[0] + side[1] + side[2] + side[3]) * 0.25;
        if shoulder > 1e-5 {
            flat(data, side, mid - centre);
        }
        if bevel > 1e-5 || shoulder < relief {
            let slope = [shoulder_ring[i], shoulder_ring[k], front[k], front[i]];
            let mid = (slope[0] + slope[1] + slope[2] + slope[3]) * 0.25;
            flat(data, slope, (mid - centre).normalize_or_zero() + out);
        }
    }
}

/// A frame moulding around `[s0, s1] × [y0, y1]`, bevelled in and out.
fn frame(data: &mut MeshData, face: &Face, s: [f32; 2], y: [f32; 2], width: f32, relief: f32) {
    let [s0, s1] = s;
    let [y0, y1] = y;
    // Subdivide along the face so frames follow curved walls.
    let steps = (((s1 - s0) / 0.15).ceil() as usize).max(1);
    let lip = width * 0.3;
    let ring = |inset: f32, d: f32| -> Vec<Vec3> {
        let (a, b) = (s0 + inset, s1 - inset);
        let (c, e) = (y0 + inset, y1 - inset);
        let mut pts = Vec::new();
        for i in 0..steps {
            pts.push(face.point(a + (b - a) * i as f32 / steps as f32, d, c));
        }
        pts.push(face.point(b, d, c));
        for i in 0..steps {
            pts.push(face.point(b - (b - a) * i as f32 / steps as f32, d, e));
        }
        pts.push(face.point(a, d, e));
        pts
    };
    let rings = [
        ring(0.0, 0.0),
        ring(lip, relief),
        ring(width - lip, relief),
        ring(width, 0.0),
    ];
    let out = face.normal((s0 + s1) * 0.5);
    for pair in rings.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let m = a.len();
        for i in 0..m {
            let k = (i + 1) % m;
            flat(data, [a[i], a[k], b[k], b[i]], out);
        }
    }
}

/// Generates the detail of one face.
fn face_detail(
    out: &mut DetailMesh,
    wall: &Wall,
    detail: &FaceDetail,
    side: f32,
    joins: [Option<Join>; 2],
    clear: &[(f32, Vec<(Vec2, f32)>)],
) {
    let face = Face::new(wall, side, joins);
    // Openings in this face, along it: panels and cladding keep clear.
    let holes: Vec<Vec<Vec2>> = clear
        .iter()
        .filter(|(s, _)| *s == side)
        .map(|(_, outline)| {
            outline
                .iter()
                .map(|(p, y)| Vec2::new(face.locate(*p), *y))
                .collect()
        })
        .collect();
    let open = |s: [f32; 2], y: [f32; 2]| {
        holes
            .iter()
            .any(|h| super::openings::overlaps(h, s[0], s[1], y[0], y[1]))
    };
    // Along the face, the stretches a band of heights keeps clear of
    // openings: mouldings stop at an opening instead of running across it.
    let spans = |y0: f32, y1: f32| -> Vec<(f32, f32)> {
        let mut blocked: Vec<(f32, f32)> = holes
            .iter()
            .filter_map(|h| band_extent(h, y0, y1))
            .map(|(a, b)| (a - 0.005, b + 0.005))
            .collect();
        blocked.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut kept = Vec::new();
        let mut s = face.from;
        for (a, b) in blocked {
            if a > s {
                kept.push((s, a.min(face.to)));
            }
            s = s.max(b);
        }
        if s < face.to {
            kept.push((s, face.to));
        }
        kept.retain(|(a, b)| b - a > 0.02);
        kept
    };
    let (base, top) = (face.base, face.top);
    if face.to - face.from < 0.05 || top - base < 0.05 {
        return;
    }
    let mut floor = base;
    let mut ceiling = top;
    // Mouldings are painted joinery, or stone on a masonry face.
    let trim = match detail.cladding.kind {
        CladdingKind::Brick | CladdingKind::Ashlar => STONE,
        _ => PAINT,
    };
    let data = &mut out.data;
    let m = &detail.baseboard;
    if m.enabled && m.height > 0.0 {
        let h = m.height.min(top - base);
        let mm = Moulding { height: h, ..*m };
        sweep_spans(
            data,
            wall,
            &face,
            joins,
            &moulding_section(&mm, side, face.offset, base, false),
            &spans(base, base + h),
        );
        floor = base + h;
    }
    let m = &detail.crown;
    if m.enabled && m.height > 0.0 {
        let h = m.height.min(top - floor);
        let mm = Moulding { height: h, ..*m };
        sweep_spans(
            data,
            wall,
            &face,
            joins,
            &moulding_section(&mm, side, face.offset, top - h, true),
            &spans(top - h, top),
        );
        ceiling = top - h;
    }
    let mut dado = None;
    let m = &detail.chair_rail;
    if m.enabled && m.height > 0.0 {
        let y0 = (base + m.at - m.height * 0.5).clamp(floor, (ceiling - m.height).max(floor));
        sweep_spans(
            data,
            wall,
            &face,
            joins,
            &moulding_section(m, side, face.offset, y0, false),
            &spans(y0, y0 + m.height),
        );
        dado = Some((y0, y0 + m.height));
    }
    for m in detail
        .courses
        .iter()
        .filter(|m| m.enabled && m.height > 0.0)
    {
        let h = m.height.min(ceiling - floor);
        if h <= 0.0 {
            break;
        }
        let y0 = (base + m.at - h * 0.5).clamp(floor, (ceiling - h).max(floor));
        let mm = Moulding { height: h, ..*m };
        sweep_spans(
            data,
            wall,
            &face,
            joins,
            &moulding_section(&mm, side, face.offset, y0, false),
            &spans(y0, y0 + h),
        );
    }
    let p = &detail.panels;
    let mut cladding_from = floor;
    if p.enabled {
        let gap = 0.07;
        let panel_top = dado.map_or((base + p.top).min(ceiling), |(y0, _)| y0);
        let (y0, y1) = (floor + gap, panel_top - gap);
        let (s0, s1) = (
            face.from.max(0.0) + gap,
            face.to.min(face.s[face.s.len() - 1]) - gap,
        );
        if y1 - y0 > 0.1 && s1 - s0 > 0.1 {
            let count = ((s1 - s0) / p.width.max(0.2)).round().max(1.0) as usize;
            let width = (s1 - s0 - gap * (count as f32 - 1.0)) / count as f32;
            for i in 0..count {
                let a = s0 + i as f32 * (width + gap);
                if open([a, a + width], [y0, y1]) {
                    continue;
                }
                let frame_width = p.frame.min(width * 0.3).min((y1 - y0) * 0.3);
                frame(data, &face, [a, a + width], [y0, y1], frame_width, p.relief);
                if p.raised {
                    let inset = frame_width + 0.025;
                    if width - 2.0 * inset > 0.05 && y1 - y0 - 2.0 * inset > 0.05 {
                        block(
                            data,
                            &face,
                            [a + inset, a + width - inset],
                            [y0 + inset, y1 - inset],
                            p.relief * 0.8,
                            0.045,
                            p.relief * 0.6,
                        );
                    }
                }
            }
        }
        cladding_from = dado.map_or(panel_top, |(_, y1)| y1);
    }
    let part = if side > 0.0 { FacePart::A } else { FacePart::B };
    if trim == STONE {
        out.paint_face(part, STONE, 1.0);
    } else {
        out.paint(trim);
    }
    // Piers and the corbel band are of the face's own material.
    let masonry = match detail.cladding.kind {
        CladdingKind::Brick => BRICK,
        CladdingKind::Ashlar => STONE,
        _ => PAINT,
    };
    let length = face.to - face.from;
    let mut pier_top = ceiling;
    let f = &detail.frieze;
    if f.enabled && f.depth > 0.0 {
        let count = (length / f.span.max(0.2)).round().max(1.0) as usize;
        let span = length / count as f32;
        let ring = (span * 0.12).max(0.02);
        let fillet = ring * 1.2;
        let r = span * 0.5;
        let spring = ceiling - fillet - r;
        let (corbel_width, corbel_drop) = (ring * 1.6, ring * 2.2);
        let bottom = spring - corbel_drop;
        if bottom > floor + 0.1 {
            let data = &mut out.data;
            for i in 0..count {
                let a = face.from + i as f32 * span;
                if !open([a, a + span], [ceiling - fillet, ceiling]) {
                    block(
                        data,
                        &face,
                        [a, a + span],
                        [ceiling - fillet, ceiling],
                        f.depth,
                        0.0,
                        0.0,
                    );
                }
                let c = a + span * 0.5;
                if open([a, a + span], [spring, ceiling - fillet]) {
                    continue;
                }
                const STEPS: usize = 12;
                let arc = |radius: f32, k: usize| {
                    let t = std::f32::consts::PI * k as f32 / STEPS as f32;
                    Vec2::new(c + radius * t.cos(), spring + radius * t.sin())
                };
                let mut outline: Vec<Vec2> = (0..=STEPS).map(|k| arc(r, STEPS - k)).collect();
                outline.extend((0..=STEPS).map(|k| arc(r - ring, k)));
                relief(data, &face, &outline, f.depth);
            }
            for i in 0..=count {
                let s = face.from + i as f32 * span;
                let (a, b) = (
                    (s - corbel_width * 0.5).max(face.from),
                    (s + corbel_width * 0.5).min(face.to),
                );
                let y = [bottom, spring + ring * 0.5];
                if b - a > 0.01 && !open([a, b], y) {
                    block(
                        data,
                        &face,
                        [a, b],
                        y,
                        f.depth * 1.15,
                        ring * 0.2,
                        ring * 0.2,
                    );
                }
            }
            out.paint_face(part, masonry, 1.0);
            pier_top = bottom;
        }
    }
    let pr = &detail.piers;
    if pr.enabled && pr.depth > 0.0 && pier_top - base > 0.2 {
        let w = pr.width.clamp(0.05, length * 0.5);
        let count = ((length - w) / pr.spacing.max(0.5)).round().max(1.0) as usize;
        let step = (length - w) / count as f32;
        let (y0, y1) = (base, pier_top);
        let d = pr.depth;
        let section: Vec<Vec2> = match pr.kind {
            PierKind::Pilaster => vec![
                Vec2::new(0.0, y0),
                Vec2::new(d, y0),
                Vec2::new(d, y1),
                Vec2::new(0.0, y1),
            ],
            PierKind::Buttress => {
                // Two stages, each set back under a sloped weathering.
                let height = y1 - y0;
                let upper = d * 0.6;
                let (a, b) = (y0 + height * 0.45, y0 + height * 0.85);
                let lean = (d - upper).min(height * 0.1);
                vec![
                    Vec2::new(0.0, y0),
                    Vec2::new(d, y0),
                    Vec2::new(d, a),
                    Vec2::new(upper, a + lean),
                    Vec2::new(upper, b),
                    Vec2::new(0.0, (b + upper).min(y1)),
                ]
            }
        };
        let data = &mut out.data;
        for i in 0..=count {
            if !pr.ends && (i == 0 || i == count) {
                continue;
            }
            let a = face.from + i as f32 * step;
            if !open([a, a + w], [y0, y1]) {
                pier(data, &face, [a, a + w], &section);
            }
        }
        out.paint_face(part, masonry, 1.0);
    }
    cladding(
        out,
        wall,
        &face,
        &detail.cladding,
        side,
        [cladding_from, ceiling],
        joins,
        (&open, &spans),
    );
}

fn cladding(
    out: &mut DetailMesh,
    wall: &Wall,
    face: &Face,
    c: &Cladding,
    side: f32,
    [y0, y1]: [f32; 2],
    joins: [Option<Join>; 2],
    (open, spans): (
        &dyn Fn([f32; 2], [f32; 2]) -> bool,
        &dyn Fn(f32, f32) -> Vec<(f32, f32)>,
    ),
) {
    let height = y1 - y0;
    if height < 0.02 || c.relief <= 0.0 {
        return;
    }
    let (from, to) = (face.from, face.to);
    let part = if side > 0.0 { FacePart::A } else { FacePart::B };
    let var = c.variation.clamp(0.0, 1.0);
    match c.kind {
        CladdingKind::None => {}
        CladdingKind::Brick | CladdingKind::Ashlar => {
            let ashlar = c.kind == CladdingKind::Ashlar;
            let pitch = (c.course + c.joint).max(0.02);
            let courses = (height / pitch).round().max(1.0) as u32;
            let pitch = height / courses as f32;
            let unit = (c.length + c.joint).max(0.05);
            for course in 0..courses {
                let cy0 = y0 + course as f32 * pitch + c.joint * 0.5;
                let cy1 = cy0 + pitch - c.joint;
                // Running bond: every other course starts half a unit on.
                let mut s = from - if course % 2 == 1 { unit * 0.5 } else { 0.0 };
                let mut i = 0u32;
                while s < to {
                    let length = if ashlar {
                        unit * (0.7 + 0.6 * hash(course, i, c.seed) * var.max(0.3))
                    } else {
                        unit
                    };
                    let a = s.max(from);
                    let b = (s + length - c.joint).min(to);
                    if b - a > 0.02 && !open([a, b], [cy0, cy1]) {
                        let jitter = hash(i, course, c.seed ^ 0x51ED);
                        let relief = c.relief * (1.0 - 0.35 * var * jitter);
                        let (bevel, depth) = if ashlar {
                            (relief * 0.6, relief * 0.5)
                        } else {
                            (0.002 + 0.002 * var, 0.0025)
                        };
                        block(
                            &mut out.data,
                            face,
                            [a, b],
                            [cy0, cy1],
                            relief,
                            bevel,
                            depth,
                        );
                        let tone = hash(course ^ 0xA5, i, c.seed) - 0.5;
                        let shade = 1.0 + tone * if ashlar { 0.16 } else { 0.4 } * var.max(0.15);
                        let base = if ashlar { STONE } else { BRICK };
                        let warm = if ashlar {
                            0.0
                        } else {
                            (hash(i, course ^ 0x3C, c.seed) - 0.5) * 0.08 * var
                        };
                        let base = base.to_srgba();
                        let color = Color::srgb(
                            (base.red * shade + warm).clamp(0.0, 1.0),
                            (base.green * shade).clamp(0.0, 1.0),
                            (base.blue * shade - warm).clamp(0.0, 1.0),
                        );
                        out.paint_face(part, color, shade);
                    }
                    s += length;
                    i += 1;
                }
            }
        }
        CladdingKind::Siding => {
            let board = c.course.max(0.04);
            let count = (height / board).round().max(1.0) as u32;
            let board = height / count as f32;
            let thin = c.relief * 0.25;
            let whole = spans(y0, y1);
            if whole.len() == 1 && whole[0] == (face.from, face.to) {
                let mut section = vec![(Vec2::new(side * face.offset, y0), false)];
                for i in 0..count {
                    let b0 = y0 + i as f32 * board;
                    let lap = c.relief * (1.0 - 0.15 * var * hash(i, 7, c.seed));
                    section.push((Vec2::new(side * (face.offset + lap), b0), false));
                    section.push((Vec2::new(side * (face.offset + thin), b0 + board), false));
                }
                section.push((Vec2::new(side * face.offset, y1), false));
                sweep(&mut out.data, wall, joins, &section);
            } else {
                // Around openings: each board on its own, stopping at them.
                for i in 0..count {
                    let b0 = y0 + i as f32 * board;
                    let lap = c.relief * (1.0 - 0.15 * var * hash(i, 7, c.seed));
                    let section = [
                        (Vec2::new(side * face.offset, b0), false),
                        (Vec2::new(side * (face.offset + lap), b0), false),
                        (Vec2::new(side * (face.offset + thin), b0 + board), false),
                        (Vec2::new(side * face.offset, b0 + board), false),
                    ];
                    sweep_spans(
                        &mut out.data,
                        wall,
                        face,
                        joins,
                        &section,
                        &spans(b0, b0 + board),
                    );
                }
            }
            out.paint_face(part, SIDING, 1.0);
        }
        CladdingKind::Battens => {
            let width = c.course.clamp(0.02, 0.3);
            let spacing = c.length.max(width + 0.02);
            let count = ((to - from) / spacing).floor().max(1.0) as u32;
            let start = from + ((to - from) - (count as f32 - 1.0) * spacing) * 0.5;
            for i in 0..count {
                let s = start + i as f32 * spacing;
                if open([s - width * 0.5, s + width * 0.5], [y0, y1]) {
                    continue;
                }
                block(
                    &mut out.data,
                    face,
                    [s - width * 0.5, s + width * 0.5],
                    [y0, y1],
                    c.relief,
                    0.003,
                    0.003,
                );
            }
            out.paint_face(part, SIDING, 1.0);
        }
    }
}

/// Generated detail geometry with a colour per vertex.
#[derive(Default)]
pub struct DetailMesh {
    pub data: MeshData,
    /// Linear RGBA per vertex.
    pub colors: Vec<[f32; 4]>,
    /// Per vertex, the wall face whose material it is made of and how light
    /// it is next to that material. Joinery and ironwork have no entry: the
    /// list may be shorter than the mesh.
    pub of_face: Vec<Option<(FacePart, f32)>>,
}

/// The wall face a piece of detail belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FacePart {
    A,
    B,
}

/// One mesh of a wall's detail: what it is made of, its geometry and its
/// colour per vertex.
pub type DetailPart = (Option<FacePart>, MeshData, Vec<[f32; 4]>);

impl DetailMesh {
    /// Colours every vertex added since the last call.
    fn paint(&mut self, color: Color) {
        let c = color.to_linear().to_f32_array();
        self.colors.resize(self.data.positions.len(), c);
    }

    /// As [`Self::paint`], for pieces cut from the face's own material:
    /// `color` until the face has a material, then `shade` times that.
    fn paint_face(&mut self, face: FacePart, color: Color, shade: f32) {
        self.of_face.resize(self.colors.len(), None);
        self.paint(color);
        self.of_face
            .resize(self.colors.len(), Some((face, shade.max(0.0).powf(2.2))));
    }

    /// Splits off what is made of the material of each face that has one.
    pub fn parts(self, assigned: [bool; 2]) -> Vec<DetailPart> {
        let owner = |i: u32| {
            self.of_face
                .get(i as usize)
                .copied()
                .flatten()
                .filter(|(face, _)| assigned[*face as usize])
        };
        let mut out: Vec<DetailPart> = Vec::new();
        for tri in self.data.indices.as_chunks::<3>().0 {
            let face = owner(tri[0]).map(|(face, _)| face);
            let k = out.iter().position(|p| p.0 == face).unwrap_or_else(|| {
                out.push((face, MeshData::default(), Vec::new()));
                out.len() - 1
            });
            let (_, data, colors) = &mut out[k];
            for &i in tri {
                data.indices.push(data.positions.len() as u32);
                let i = i as usize;
                data.positions.push(self.data.positions[i]);
                data.normals.push(self.data.normals[i]);
                data.uvs.push(self.data.uvs[i]);
                colors.push(match owner(i as u32) {
                    Some((_, shade)) => [shade, shade, shade, 1.0],
                    None => self.colors[i],
                });
            }
        }
        out
    }
}

const PAINT: Color = Color::srgb(0.9, 0.89, 0.86);
const STONE: Color = Color::srgb(0.78, 0.75, 0.69);
const BRICK: Color = Color::srgb(0.55, 0.29, 0.21);
const SIDING: Color = Color::srgb(0.86, 0.87, 0.85);

/// Generates the detail of `walls[index]`.
#[cfg(test)]
pub fn build(walls: &[Wall], index: usize) -> DetailMesh {
    build_clear(walls, index, &[])
}

/// Like [`build`], with panels and cladding kept clear of `clear`: opening
/// outlines as plan points and heights, by face (+1 face A, -1 face B).
pub fn build_clear(walls: &[Wall], index: usize, clear: &[(f32, Vec<(Vec2, f32)>)]) -> DetailMesh {
    let mut out = DetailMesh::default();
    append(&mut out, walls, index, clear);
    out
}

fn append(out: &mut DetailMesh, walls: &[Wall], index: usize, clear: &[(f32, Vec<(Vec2, f32)>)]) {
    let wall = &walls[index];
    if wall.detail.is_empty() || wall.length() < 0.05 || wall.height <= 0.0 {
        return;
    }
    let joins = joins(index, walls);
    let detail = wall.detail;
    face_detail(out, wall, &detail.a, 1.0, joins, clear);
    face_detail(out, wall, &detail.b, -1.0, joins, clear);
    let c = &detail.coping;
    if c.enabled && c.height > 0.0 {
        let w = wall.thickness * 0.5 + c.overhang.max(0.0);
        let y = wall.elevation + wall.height;
        let h = c.height;
        let mut section = vec![(Vec2::new(-w, y), false), (Vec2::new(w, y), false)];
        if c.weathered {
            section.extend([
                (Vec2::new(w, y + h * 0.55), false),
                (Vec2::new(0.0, y + h), false),
                (Vec2::new(-w, y + h * 0.55), false),
            ]);
        } else {
            section.extend([(Vec2::new(w, y + h), false), (Vec2::new(-w, y + h), false)]);
        }
        // The closing edge is drawn too: the underside shows past the wall.
        let closed: Vec<_> = section
            .iter()
            .copied()
            .chain(std::iter::once(section[0]))
            .collect();
        sweep(&mut out.data, wall, joins, &closed);
        out.paint_face(FacePart::A, STONE, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(x0: f32, z0: f32, x1: f32, z1: f32) -> Wall {
        Wall {
            start: Vec2::new(x0, z0),
            end: Vec2::new(x1, z1),
            ..Wall::default()
        }
    }

    fn valid(out: &DetailMesh) {
        let data = &out.data;
        assert_eq!(out.colors.len(), data.positions.len());
        assert_eq!(data.positions.len(), data.normals.len());
        assert_eq!(data.positions.len(), data.uvs.len());
        assert!(
            data.indices
                .iter()
                .all(|&i| (i as usize) < data.positions.len())
        );
        assert!(data.positions.iter().flatten().all(|v| v.is_finite()));
        assert!(data.normals.iter().flatten().all(|v| v.is_finite()));
    }

    #[test]
    fn cladding_takes_the_material_of_its_own_face() {
        let mut w = wall(0., 0., 5., 0.);
        for face in [&mut w.detail.a, &mut w.detail.b] {
            face.cladding = CladdingKind::Brick.defaults();
        }
        let all = build(&[w], 0);
        let corners = all.data.indices.len();
        let parts = all.parts([true, false]);
        assert_eq!(
            parts.iter().map(|p| p.1.indices.len()).sum::<usize>(),
            corners
        );
        let keys: Vec<_> = parts.iter().map(|p| p.0).collect();
        assert!(keys.contains(&Some(FacePart::A)), "{keys:?}");
        // The other face has no material: it stays with the rest.
        assert!(!keys.contains(&Some(FacePart::B)), "{keys:?}");
        for (key, data, colors) in &parts {
            assert_eq!(colors.len(), data.positions.len());
            if key.is_some() {
                // Shading only, so the material shows its own colour.
                assert!(colors.iter().all(|c| c[0] == c[1] && c[1] == c[2]));
            }
        }
        let bare = build(&[w], 0).parts([false; 2]);
        assert_eq!(bare.len(), 1);
    }

    #[test]
    fn every_preset_builds_valid_geometry() {
        for preset in Preset::ALL {
            let mut w = wall(0., 0., 4., 0.);
            w.detail.a = preset.apply();
            w.detail.b = preset.apply();
            w.detail.coping.enabled = true;
            let out = build(&[w], 0);
            valid(&out);
            assert!(!out.data.positions.is_empty(), "{preset:?}");
        }
    }

    #[test]
    fn mouldings_and_siding_stop_at_openings() {
        let mut w = wall(0., 0., 6., 0.);
        w.height = 6.0;
        let mut d = Preset::Siding.apply();
        d.courses[0].enabled = true;
        d.courses[0].at = 1.0;
        w.detail.a = d;
        // A door on face A from x 2 to 3, 2.1 m tall.
        let z = face_probe(&w, 1.0, 0.0).y;
        let door = vec![
            (Vec2::new(2., z), 0.),
            (Vec2::new(3., z), 0.),
            (Vec2::new(3., z), 2.1),
            (Vec2::new(2., z), 2.1),
        ];
        let out = build_clear(&[w], 0, &[(1.0, door)]);
        valid(&out);
        let covers_door = |mesh: &DetailMesh| {
            mesh.data.indices.as_chunks::<3>().0.iter().any(|tri| {
                let pts = tri.map(|i| mesh.data.positions[i as usize]);
                let on_face = pts.iter().all(|p| (p[2] - z).abs() < 0.2);
                let min_x = pts.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
                let max_x = pts.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max);
                let min_y = pts.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
                on_face && max_x > 2.05 && min_x < 2.95 && min_y < 2.0
            })
        };
        assert!(!covers_door(&out), "detail runs across the door");
        let plain = build(&[w], 0);
        assert!(
            covers_door(&plain),
            "plain wall detail should cover the door range"
        );
    }

    #[test]
    fn piers_and_corbel_bands_build_on_straight_and_curved_walls() {
        for bulge in [0.0, 1.2] {
            for kind in PierKind::ALL {
                let mut w = wall(0., 0., 12., 0.);
                w.height = 8.0;
                w.bulge = bulge;
                let mut d = Preset::Romanesque.apply();
                d.piers.kind = kind;
                w.detail.a = d;
                let out = build(&[w], 0);
                valid(&out);
                assert!(!out.data.positions.is_empty());
            }
        }
    }

    #[test]
    fn curved_wall_detail_is_valid() {
        let mut w = wall(0., 0., 4., 0.);
        w.bulge = 1.2;
        w.detail.a = Preset::Panelled.apply();
        w.detail.b = Preset::Stone.apply();
        let out = build(&[w], 0);
        valid(&out);
    }

    #[test]
    fn corner_mitres_meet_on_the_bisector() {
        let walls = [wall(0., 0., 3., 0.), wall(3., 0., 3., 3.)];
        let a = joins(0, &walls)[1].expect("joined");
        let b = joins(1, &walls)[0].expect("joined");
        // Both walls clip to the same plane.
        assert!((a.normal + b.normal).length() < 1e-4);
        assert!(joins(0, &walls)[0].is_none());
    }

    #[test]
    fn plain_walls_add_nothing() {
        let out = build(&[wall(0., 0., 2., 0.)], 0);
        assert!(out.data.positions.is_empty());
    }
}
