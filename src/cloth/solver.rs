use super::*;

// Two substeps per 60 Hz frame. Drop excess time after stalls instead of
// increasing the step size or building up an unbounded simulation backlog.
pub(super) const DT: f32 = 1. / 120.;
const ITERATIONS: usize = 6;
pub(super) const REST_STEPS: u32 = 60;
const SKIN: f32 = 0.006;

#[derive(Clone, Copy)]
pub(super) struct Support {
    pub center: Vec3,
    pub half: Vec3,
    pub rotation: Quat,
    pub shape: Shape,
}

impl Support {
    pub fn new(t: &GlobalTransform, bounds: &Aabb, shape: Shape) -> Self {
        let (scale, rotation, _) = t.to_scale_rotation_translation();
        Self {
            center: t.transform_point(bounds.center.into()),
            half: scale.abs() * Vec3::from(bounds.half_extents),
            rotation,
            shape,
        }
    }

    pub(super) fn contact(&self, p: Vec3, previous: Vec3) -> Option<Vec3> {
        let delta = p - self.center;
        if self.shape == Shape::Sphere {
            let radius = self.half.max_element() + SKIN;
            return (delta.length_squared() < radius * radius)
                .then(|| self.center + delta.normalize_or(Vec3::Y) * radius);
        }
        let inverse = self.rotation.inverse();
        let mut q = inverse * delta;
        let h = self.half + Vec3::splat(SKIN);
        let gap = h - q.abs();
        if gap.x <= 0. || gap.z <= 0. || q.y >= h.y {
            return None;
        }
        // Preserve the entry side even when a fast particle crosses a thin slab.
        let old = inverse * (previous - self.center);
        if old.y >= h.y - 1e-5 && old.x.abs() <= h.x && old.z.abs() <= h.z {
            q.y = h.y;
        } else if gap.y <= 0. {
            return None;
        } else {
            let i = if gap.y <= gap.x.min(gap.z) {
                1
            } else if gap.x < gap.z {
                0
            } else {
                2
            };
            q[i] = h[i].copysign(q[i]);
        }
        Some(self.center + self.rotation * q)
    }
}

impl Cloth {
    pub(super) fn new(settings: Settings) -> Self {
        let [nx, ny] = settings.cells.to_array();
        let spacing = settings.size / settings.cells.as_vec2();
        let mut points = Vec::with_capacity(((nx + 1) * (ny + 1)) as usize);
        let mut links = Vec::new();
        for y in 0..=ny {
            for x in 0..=nx {
                let u = x as f32 * spacing.x - settings.size.x * 0.5;
                let v = y as f32 * spacing.y;
                let rest = if settings.curtain {
                    Vec3::new(u, -v, 0.)
                } else {
                    Vec3::new(u, 0., v - settings.size.y * 0.5)
                };
                let edge = x == 0 || x == nx;
                let pinned = match settings.pins {
                    Pins::Top => y == 0,
                    Pins::Ends => y == 0 && edge,
                    Pins::Corners => (y == 0 || y == ny) && edge,
                    Pins::None => false,
                };
                let a = points.len();
                points.push(Point {
                    rest,
                    current: rest,
                    previous: rest,
                    pinned,
                });
                // Warp, weft, both diagonals against shear, and two-hop bend links.
                for (dx, dy, k) in [
                    (1, 0, settings.stretch),
                    (0, 1, settings.stretch),
                    (1, 1, settings.stretch * 0.7),
                    (-1, 1, settings.stretch * 0.7),
                    (2, 0, settings.bend),
                    (0, 2, settings.bend),
                ] {
                    let col = x as i32 + dx;
                    if col < 0 || col > nx as i32 || y + dy > ny || k == 0. {
                        continue;
                    }
                    let b = ((y + dy) * (nx + 1) + col as u32) as usize;
                    let length = (Vec2::new(dx as f32, dy as f32) * spacing).length();
                    links.push(Link {
                        a,
                        b,
                        length,
                        stiffness: k,
                    });
                }
            }
        }
        Self {
            settings,
            points,
            links,
            running: false,
            quiet_steps: 0,
            accumulator: 0.,
        }
    }

    pub(crate) fn start(&mut self) {
        self.running = true;
        self.quiet_steps = 0;
    }

    pub(super) fn advance(&mut self, elapsed: f32, world: Mat4, support: Option<Support>) -> bool {
        if !self.running {
            return false;
        }
        let local = world.inverse();
        if !local.is_finite() {
            self.running = false;
            return false;
        }
        self.accumulator = (self.accumulator + elapsed).min(DT * 8.);
        let mut moved = false;
        while self.running && self.accumulator >= DT {
            self.accumulator -= DT;
            self.step(world, local, support);
            moved = true;
        }
        moved
    }

    fn step(&mut self, world: Mat4, local: Mat4, support: Option<Support>) {
        let s = self.settings;
        // Pressure (N/m²) divided by areal mass (kg/m²) gives acceleration.
        let force = s.wind.normalize_or_zero() * (s.pressure / s.mass) - Vec3::Y * s.gravity;
        let acceleration = local.transform_vector3(force.clamp_length_max(60.));
        let drag = (-s.damping * DT).exp();
        let mut peak: f32 = 0.;
        for point in &mut self.points {
            if !point.pinned {
                let velocity = (point.current - point.previous) * drag;
                point.previous = point.current;
                point.current += (velocity + acceleration * DT * DT).clamp_length_max(8. * DT);
            }
        }
        for iteration in 0..ITERATIONS {
            for link in &self.links {
                let a = &self.points[link.a];
                let b = &self.points[link.b];
                let delta = b.current - a.current;
                let length = delta.length();
                if length < 1e-7 || (a.pinned && b.pinned) {
                    continue;
                }
                let amount = if a.pinned || b.pinned { 1. } else { 0.5 };
                let correction = delta * (amount * link.stiffness * (1. - link.length / length));
                let (left, right) = self.points.split_at_mut(link.b);
                if !left[link.a].pinned {
                    left[link.a].current += correction;
                }
                if !right[0].pinned {
                    right[0].current -= correction;
                }
            }
            for point in &mut self.points {
                if point.pinned {
                    continue;
                }
                let mut p = world.transform_point3(point.current);
                let mut hit = false;
                if let Some(body) = support
                    && let Some(contact) = body.contact(p, world.transform_point3(point.previous))
                {
                    hit = true;
                    p = contact;
                }
                if p.y < s.ground + SKIN {
                    p.y = s.ground + SKIN;
                    hit = true;
                }
                if hit {
                    point.current = local.transform_point3(p);
                }
                if iteration == ITERATIONS - 1 {
                    let displacement = point.current - point.previous;
                    peak = peak.max(displacement.length_squared());
                    if hit {
                        // Dissipate normal velocity and resist sliding on contact.
                        point.previous += displacement * 0.85;
                    }
                }
            }
        }
        // Catch invalid external transforms or numerical failure before meshing.
        if self
            .points
            .iter()
            .any(|p| !p.current.is_finite() || p.current.abs().max_element() > 10000.)
        {
            *self = Self::new(s);
            return;
        }
        self.quiet_steps = if peak < (0.012 * DT).powi(2) {
            self.quiet_steps + 1
        } else {
            0
        };
        if self.quiet_steps >= REST_STEPS {
            self.running = false;
            self.accumulator = 0.;
        }
    }
}
