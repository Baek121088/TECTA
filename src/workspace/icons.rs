//! SVG icons for the editor, cached on a 24-point grid.

use std::collections::HashMap;
use std::sync::OnceLock;

use bevy_egui::egui::{self, Color32, Mesh, Pos2, Rect, Shape, Stroke, Vec2, vec2};

use super::glyphs;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Icon {
    Select,
    Wall,
    Edge,
    Move,
    Rotate,
    Scale,
    Surface,
    Assets,
    Undo,
    Redo,
    Levels,
    Building,
    Panels,
    Search,
    Snap,
    World,
    Local,
    Shadows,
    Grid,
    Locked,
    Unlocked,
    Random,
    Material,
    Shuffle,
    View,
    Object,
    WallObject,
    Floor,
    Ceiling,
    Roof,
    Sun,
    Film,
    Camera,
    Export,
    Sliders,
    Focus,
    ChevronUp,
    ChevronDown,
    ChevronRight,
    Plus,
    Close,
    Eye,
    EyeOff,
    Dormer,
    Mass,
    Prism,
    PushPull,
    Extrude,
    Inset,
    Taper,
    Opening,
    HeadFlat,
    HeadRound,
    HeadSegmental,
    HeadPointed,
    HeadCircle,
    Array,
    Stair,
    Spiral,
    Ornament,
    Bevel,
    LoopCut,
    Fence,
    Vertices,
    Help,
}

impl Icon {
    const ALL: [Icon; 65] = [
        Self::Select,
        Self::Wall,
        Self::Edge,
        Self::Move,
        Self::Rotate,
        Self::Scale,
        Self::Surface,
        Self::Assets,
        Self::Undo,
        Self::Redo,
        Self::Levels,
        Self::Building,
        Self::Panels,
        Self::Search,
        Self::Snap,
        Self::World,
        Self::Local,
        Self::Shadows,
        Self::Grid,
        Self::Locked,
        Self::Unlocked,
        Self::Random,
        Self::Material,
        Self::Shuffle,
        Self::View,
        Self::Object,
        Self::WallObject,
        Self::Floor,
        Self::Ceiling,
        Self::Roof,
        Self::Sun,
        Self::Film,
        Self::Camera,
        Self::Export,
        Self::Sliders,
        Self::Focus,
        Self::ChevronUp,
        Self::ChevronDown,
        Self::ChevronRight,
        Self::Plus,
        Self::Close,
        Self::Eye,
        Self::EyeOff,
        Self::Dormer,
        Self::Mass,
        Self::Prism,
        Self::PushPull,
        Self::Extrude,
        Self::Inset,
        Self::Taper,
        Self::Opening,
        Self::HeadFlat,
        Self::HeadRound,
        Self::HeadSegmental,
        Self::HeadPointed,
        Self::HeadCircle,
        Self::Array,
        Self::Stair,
        Self::Spiral,
        Self::Ornament,
        Self::Bevel,
        Self::LoopCut,
        Self::Fence,
        Self::Vertices,
        Self::Help,
    ];

    pub(crate) fn of_gizmo(mode: crate::gizmo::GizmoMode) -> Self {
        match mode {
            crate::gizmo::GizmoMode::Translate => Self::Move,
            crate::gizmo::GizmoMode::Rotate => Self::Rotate,
            crate::gizmo::GizmoMode::Scale => Self::Scale,
        }
    }

    fn svg(self) -> &'static str {
        match self {
            Self::Select => glyphs::SELECT,
            Self::Wall => glyphs::WALL,
            Self::WallObject => glyphs::WALL_OBJECT,
            Self::Edge => glyphs::EDGE,
            Self::Move => glyphs::MOVE,
            Self::Rotate => glyphs::ROTATE,
            Self::Scale => glyphs::SCALE,
            Self::Surface => glyphs::SURFACE,
            Self::Assets => glyphs::ASSETS,
            Self::Undo => glyphs::UNDO,
            Self::Redo => glyphs::REDO,
            Self::Levels => glyphs::LEVELS,
            Self::Building => glyphs::BUILDING,
            Self::Panels => glyphs::PANELS,
            Self::Search => glyphs::SEARCH,
            Self::Snap => glyphs::SNAP,
            Self::World => glyphs::WORLD,
            Self::Local => glyphs::LOCAL,
            Self::Random => glyphs::RANDOM,
            Self::Material => glyphs::MATERIAL,
            Self::Shadows => glyphs::SHADOWS,
            Self::Grid => glyphs::GRID,
            Self::Locked => glyphs::LOCKED,
            Self::Unlocked => glyphs::UNLOCKED,
            Self::Shuffle => glyphs::SHUFFLE,
            Self::View => glyphs::VIEW,
            Self::Object => glyphs::OBJECT,
            Self::Floor => glyphs::FLOOR,
            Self::Ceiling => glyphs::CEILING,
            Self::Roof => glyphs::ROOF,
            Self::Sun => glyphs::SUN,
            Self::Film => glyphs::FILM,
            Self::Camera => glyphs::CAMERA,
            Self::Export => glyphs::EXPORT,
            Self::Sliders => glyphs::SLIDERS,
            Self::Focus => glyphs::FOCUS,
            Self::ChevronUp => glyphs::CHEVRON_UP,
            Self::ChevronDown => glyphs::CHEVRON_DOWN,
            Self::ChevronRight => glyphs::CHEVRON_RIGHT,
            Self::Plus => glyphs::PLUS,
            Self::Close => glyphs::CLOSE,
            Self::Eye => glyphs::EYE,
            Self::EyeOff => glyphs::EYE_OFF,
            Self::Dormer => glyphs::DORMER,
            Self::Mass => glyphs::MASS,
            Self::Prism => glyphs::PRISM,
            Self::PushPull => glyphs::PUSH_PULL,
            Self::Extrude => glyphs::EXTRUDE,
            Self::Inset => glyphs::INSET,
            Self::Taper => glyphs::TAPER,
            Self::Opening => glyphs::OPENING,
            Self::HeadFlat => glyphs::HEAD_FLAT,
            Self::HeadRound => glyphs::HEAD_ROUND,
            Self::HeadSegmental => glyphs::HEAD_SEGMENTAL,
            Self::HeadPointed => glyphs::HEAD_POINTED,
            Self::HeadCircle => glyphs::HEAD_CIRCLE,
            Self::Array => glyphs::ARRAY,
            Self::Stair => glyphs::STAIR,
            Self::Spiral => glyphs::SPIRAL,
            Self::Ornament => glyphs::ORNAMENT,
            Self::Bevel => glyphs::BEVEL,
            Self::LoopCut => glyphs::LOOP_CUT,
            Self::Fence => glyphs::FENCE,
            Self::Vertices => glyphs::VERTICES,
            Self::Help => glyphs::HELP,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum FillStyle {
    None,
    /// Crisp opaque accent fill (dots, center cores).
    Solid,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Style {
    fill: FillStyle,
    stroke: bool,
    opacity: f32,
    stroke_width: f32,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            fill: FillStyle::None,
            stroke: true,
            opacity: 1.0,
            stroke_width: STROKE,
        }
    }
}

/// Line width on the 24-point grid.
const STROKE: f32 = 1.75;

#[derive(Debug, PartialEq)]
enum Mark {
    Line {
        points: Vec<Vec2>,
        closed: bool,
        style: Style,
    },
    Circle {
        centre: Vec2,
        radius: f32,
        style: Style,
    },
}

struct Glyph {
    marks: Vec<Mark>,
    centre: Vec2,
}

impl Glyph {
    fn new(icon: Icon) -> Self {
        let marks = parse(icon.svg());
        // Centre the visible artwork once, preserving each glyph's scale.
        let mut bounds = Rect::NOTHING;
        for mark in &marks {
            match mark {
                Mark::Line { points, .. } => {
                    for p in points {
                        bounds.extend_with(p.to_pos2());
                    }
                }
                Mark::Circle { centre, radius, .. } => {
                    bounds = bounds.union(Rect::from_center_size(
                        centre.to_pos2(),
                        Vec2::splat(2.0 * radius),
                    ));
                }
            }
        }
        Self {
            marks,
            centre: bounds.center().to_vec2(),
        }
    }
}

pub(crate) fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    static PARSED: OnceLock<HashMap<Icon, Glyph>> = OnceLock::new();
    let cache = PARSED.get_or_init(|| Icon::ALL.iter().map(|&i| (i, Glyph::new(i))).collect());
    let Some(glyph) = cache.get(&icon) else {
        return;
    };
    let unit = rect.width().min(rect.height()) / 24.0;
    let at = |p: Vec2| -> Pos2 { rect.center() + (p - glyph.centre) * unit };
    let glyph_marks = &glyph.marks;

    // Pass 1: solid fills beneath all strokes.
    for mark in glyph_marks {
        match mark {
            Mark::Line {
                points,
                closed: true,
                style,
            } if style.fill != FillStyle::None && points.len() >= 3 => {
                let fill_alpha = match style.fill {
                    FillStyle::Solid => 0.96 * style.opacity,
                    FillStyle::None => 0.0,
                };
                let fill_color = color.gamma_multiply(fill_alpha);
                let screen_pts: Vec<Pos2> = points.iter().map(|p| at(*p)).collect();
                paint_filled_polygon(painter, &screen_pts, fill_color);
            }
            Mark::Circle {
                centre,
                radius,
                style,
            } if style.fill != FillStyle::None => {
                let fill_alpha = match style.fill {
                    FillStyle::Solid => 0.96 * style.opacity,
                    FillStyle::None => 0.0,
                };
                painter.circle_filled(at(*centre), radius * unit, color.gamma_multiply(fill_alpha));
            }
            _ => {}
        }
    }

    // Pass 2 & 3: Secondary strokes first, then crisp primary strokes on top.
    for primary_pass in [false, true] {
        for mark in glyph_marks {
            let style = match mark {
                Mark::Line { style, .. } | Mark::Circle { style, .. } => style,
            };
            if !style.stroke {
                continue;
            }
            let is_primary = style.opacity >= 0.99;
            if is_primary != primary_pass {
                continue;
            }
            let stroke_color = if is_primary {
                color
            } else {
                color.gamma_multiply(style.opacity)
            };
            let width = (style.stroke_width * unit).max(1.15);
            let stroke = Stroke::new(width, stroke_color);
            match mark {
                Mark::Line { points, closed, .. } => {
                    let screen_pts: Vec<Pos2> = points.iter().map(|p| at(*p)).collect();
                    if *closed {
                        painter.add(Shape::closed_line(screen_pts, stroke));
                    } else {
                        let ends = [screen_pts[0], screen_pts[screen_pts.len() - 1]];
                        painter.add(Shape::line(screen_pts, stroke));
                        for end in ends {
                            painter.circle_filled(end, width * 0.5, stroke_color);
                        }
                    }
                }
                Mark::Circle { centre, radius, .. } => {
                    painter.circle_stroke(at(*centre), radius * unit, stroke);
                }
            }
        }
    }
}

/// Seamless ear-clipped polygon fill via `egui::Mesh` (handles concave icons
/// cleanly with zero internal anti-aliasing seams).
fn paint_filled_polygon(painter: &egui::Painter, pts: &[Pos2], color: Color32) {
    let tris = triangulate_2d(pts);
    if tris.is_empty() {
        return;
    }
    let mut mesh = Mesh::default();
    for &p in pts {
        mesh.colored_vertex(p, color);
    }
    for [a, b, c] in tris {
        mesh.add_triangle(a as u32, b as u32, c as u32);
    }
    painter.add(Shape::mesh(mesh));
}

fn triangulate_2d(pts: &[Pos2]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let signed_area: f32 = (0..n)
        .map(|i| {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            a.x * b.y - b.x * a.y
        })
        .sum();
    let ccw = signed_area >= 0.0;
    let mut idx: Vec<usize> = (0..n).collect();
    if !ccw {
        idx.reverse();
    }

    let cross = |a: Pos2, b: Pos2, c: Pos2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let inside_tri = |p: Pos2, a: Pos2, b: Pos2, c: Pos2| {
        cross(a, b, p) >= -1e-5 && cross(b, c, p) >= -1e-5 && cross(c, a, p) >= -1e-5
    };

    let mut tris = Vec::with_capacity(n - 2);
    let mut guard = 0usize;
    while idx.len() > 3 && guard < n * n {
        guard += 1;
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let prev = idx[(i + m - 1) % m];
            let curr = idx[i];
            let next = idx[(i + 1) % m];
            let (a, b, c) = (pts[prev], pts[curr], pts[next]);
            if cross(a, b, c) <= 1e-5 {
                continue;
            }
            let any_inside = idx
                .iter()
                .any(|&k| k != prev && k != curr && k != next && inside_tri(pts[k], a, b, c));
            if !any_inside {
                tris.push([prev, curr, next]);
                idx.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            // Degenerate or collinear fallback: fan from the first vertex.
            for i in 1..(idx.len() - 1) {
                tris.push([idx[0], idx[i], idx[i + 1]]);
            }
            return tris;
        }
    }
    if idx.len() == 3 {
        tris.push([idx[0], idx[1], idx[2]]);
    }
    tris
}

/// The small chevron that marks a menu button.
pub(crate) fn caret(painter: &egui::Painter, center: Pos2, color: Color32) {
    paint(
        painter,
        Rect::from_center_size(center, vec2(11.0, 11.0)),
        Icon::ChevronDown,
        color,
    );
}

/// The value of `name="…"` among an element's attributes.
fn attribute<'a>(attributes: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attributes;
    loop {
        let (key, after) = rest.split_once("=\"")?;
        let (value, tail) = after.split_once('"')?;
        if key.trim() == name {
            return Some(value);
        }
        rest = tail;
    }
}

fn parse_style(attributes: &str) -> Style {
    let mut style = Style::default();
    if let Some(fill) = attribute(attributes, "fill") {
        style.fill = match fill.trim() {
            "solid" => FillStyle::Solid,
            _ => FillStyle::None,
        };
    }
    if let Some(stroke) = attribute(attributes, "stroke")
        && stroke.trim() == "none"
    {
        style.stroke = false;
    }
    if let Some(op) = attribute(attributes, "opacity").and_then(|v| v.trim().parse::<f32>().ok()) {
        style.opacity = op.clamp(0.0, 1.0);
    }
    if let Some(sw) =
        attribute(attributes, "stroke-width").and_then(|v| v.trim().parse::<f32>().ok())
    {
        style.stroke_width = sw.clamp(0.8, 4.5);
    }
    style
}

/// Parses the elements of an SVG body into hierarchical marks.
fn parse(svg: &str) -> Vec<Mark> {
    let mut marks = Vec::new();
    let mut grid = 24.0;
    for element in svg.split('<') {
        let element = element.trim().trim_end_matches('>').trim_end_matches('/');
        let (tag, attributes) = element.split_once(' ').unwrap_or((element, ""));
        let number =
            |name: &str| attribute(attributes, name).and_then(|v| v.trim().parse::<f32>().ok());
        let style = parse_style(attributes);
        match tag {
            "svg" => {
                grid = attribute(attributes, "viewBox")
                    .and_then(|v| v.split_whitespace().last()?.parse().ok())
                    .unwrap_or(grid);
            }
            "path" => {
                if let Some(d) = attribute(attributes, "d") {
                    path(d, style, &mut marks);
                }
            }
            "circle" => {
                if let (Some(x), Some(y), Some(r)) = (number("cx"), number("cy"), number("r")) {
                    marks.push(Mark::Circle {
                        centre: vec2(x, y),
                        radius: r,
                        style,
                    });
                }
            }
            "ellipse" => {
                if let (Some(x), Some(y), Some(rx), Some(ry)) =
                    (number("cx"), number("cy"), number("rx"), number("ry"))
                {
                    let points = (0..48)
                        .map(|i| {
                            let a = std::f32::consts::TAU * i as f32 / 48.0;
                            vec2(x + rx * a.cos(), y + ry * a.sin())
                        })
                        .collect();
                    marks.push(Mark::Line {
                        points,
                        closed: true,
                        style,
                    });
                }
            }
            "rect" => {
                let (Some(w), Some(h)) = (number("width"), number("height")) else {
                    continue;
                };
                let (x, y) = (number("x").unwrap_or(0.0), number("y").unwrap_or(0.0));
                let r = number("rx")
                    .or(number("ry"))
                    .unwrap_or(0.0)
                    .clamp(0.0, w.min(h) * 0.5);
                marks.push(Mark::Line {
                    points: rounded_rect(vec2(x, y), vec2(w, h), r),
                    closed: true,
                    style,
                });
            }
            "line" => {
                if let (Some(x1), Some(y1), Some(x2), Some(y2)) =
                    (number("x1"), number("y1"), number("x2"), number("y2"))
                {
                    marks.push(Mark::Line {
                        points: vec![vec2(x1, y1), vec2(x2, y2)],
                        closed: false,
                        style,
                    });
                }
            }
            "polyline" | "polygon" => {
                let Some(list) = attribute(attributes, "points") else {
                    continue;
                };
                let mut tokens = Tokens::new(list);
                let mut points = Vec::new();
                while let Some(p) = tokens.point() {
                    points.push(p);
                }
                if points.len() >= 2 {
                    marks.push(Mark::Line {
                        points,
                        closed: tag == "polygon",
                        style,
                    });
                }
            }
            _ => {}
        }
    }
    // Everything ends up on the 24-point grid; plain strokes keep their width.
    let scale = 24.0 / grid;
    if scale != 1.0 {
        for mark in &mut marks {
            let style = match mark {
                Mark::Line { points, style, .. } => {
                    points.iter_mut().for_each(|p| *p *= scale);
                    style
                }
                Mark::Circle {
                    centre,
                    radius,
                    style,
                } => {
                    *centre *= scale;
                    *radius *= scale;
                    style
                }
            };
            if style.stroke_width != STROKE {
                style.stroke_width *= scale;
            }
        }
    }
    marks
}

fn rounded_rect(min: Vec2, size: Vec2, r: f32) -> Vec<Vec2> {
    let max = min + size;
    if r <= 0.0 {
        return vec![min, vec2(max.x, min.y), max, vec2(min.x, max.y)];
    }
    let corners = [
        (vec2(max.x - r, min.y + r), -90.0f32),
        (vec2(max.x - r, max.y - r), 0.0),
        (vec2(min.x + r, max.y - r), 90.0),
        (vec2(min.x + r, min.y + r), 180.0),
    ];
    let mut points = Vec::new();
    for (centre, from) in corners {
        for i in 0..=6 {
            let a = (from + 90.0 * i as f32 / 6.0).to_radians();
            points.push(centre + vec2(a.cos(), a.sin()) * r);
        }
    }
    points
}

/// Numbers, flags and commands of path data.
struct Tokens<'a> {
    text: &'a [u8],
    at: usize,
}

impl<'a> Tokens<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text: text.as_bytes(),
            at: 0,
        }
    }

    fn skip(&mut self) {
        while self
            .text
            .get(self.at)
            .is_some_and(|c| c.is_ascii_whitespace() || *c == b',')
        {
            self.at += 1;
        }
    }

    fn command(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.text.get(self.at)?;
        c.is_ascii_alphabetic().then(|| {
            self.at += 1;
            c
        })
    }

    fn at_number(&mut self) -> bool {
        self.skip();
        self.text
            .get(self.at)
            .is_some_and(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.'))
    }

    fn number(&mut self) -> Option<f32> {
        if !self.at_number() {
            return None;
        }
        let start = self.at;
        if matches!(self.text[self.at], b'-' | b'+') {
            self.at += 1;
        }
        let mut dot = false;
        while let Some(&c) = self.text.get(self.at) {
            if c.is_ascii_digit() {
                self.at += 1;
            } else if c == b'.' && !dot {
                dot = true;
                self.at += 1;
            } else {
                break;
            }
        }
        if matches!(self.text.get(self.at), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.text.get(self.at), Some(b'-' | b'+')) {
                self.at += 1;
            }
            while self.text.get(self.at).is_some_and(u8::is_ascii_digit) {
                self.at += 1;
            }
        }
        std::str::from_utf8(&self.text[start..self.at])
            .ok()?
            .parse()
            .ok()
    }

    fn point(&mut self) -> Option<Vec2> {
        let x = self.number()?;
        let y = self.number()?;
        Some(vec2(x, y))
    }

    /// An arc flag, which may be written without a separator.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.text.get(self.at)?;
        matches!(c, b'0' | b'1').then(|| {
            self.at += 1;
            c == b'1'
        })
    }
}

/// Flattens SVG path data into strokes/fills.
fn path(d: &str, style: Style, marks: &mut Vec<Mark>) {
    let mut tokens = Tokens::new(d);
    let mut line: Vec<Vec2> = Vec::new();
    let mut current = Vec2::ZERO;
    let mut start = Vec2::ZERO;
    let mut control: Option<(u8, Vec2)> = None;
    let mut command = None;
    let flush = |line: &mut Vec<Vec2>, closed: bool, marks: &mut Vec<Mark>| {
        let mut points = std::mem::take(line);
        if closed && points.len() > 2 && (points[0] - points[points.len() - 1]).length() < 1e-4 {
            points.pop();
        }
        if points.len() >= 2 {
            marks.push(Mark::Line {
                points,
                closed,
                style,
            });
        }
    };
    loop {
        if let Some(c) = tokens.command() {
            command = Some(c);
        } else if !tokens.at_number() {
            break;
        }
        let Some(c) = command else {
            break;
        };
        let relative = c.is_ascii_lowercase();
        let base = if relative { current } else { Vec2::ZERO };
        let kind = c.to_ascii_uppercase();
        if kind != b'M' && kind != b'Z' && line.is_empty() {
            line.push(current);
        }
        let mut curve = None;
        let ok = (|| -> Option<()> {
            match kind {
                b'M' => {
                    let p = base + tokens.point()?;
                    flush(&mut line, false, marks);
                    current = p;
                    start = p;
                    line.push(p);
                    command = Some(if relative { b'l' } else { b'L' });
                }
                b'L' => {
                    current = base + tokens.point()?;
                    line.push(current);
                }
                b'H' => {
                    let x = tokens.number()?;
                    current.x = if relative { current.x + x } else { x };
                    line.push(current);
                }
                b'V' => {
                    let y = tokens.number()?;
                    current.y = if relative { current.y + y } else { y };
                    line.push(current);
                }
                b'C' | b'S' => {
                    let c1 = if kind == b'C' {
                        base + tokens.point()?
                    } else {
                        match control {
                            Some((b'C' | b'S', last)) => current * 2.0 - last,
                            _ => current,
                        }
                    };
                    let c2 = base + tokens.point()?;
                    let end = base + tokens.point()?;
                    for i in 1..=12 {
                        let t = i as f32 / 12.0;
                        let u = 1.0 - t;
                        line.push(
                            current * (u * u * u)
                                + c1 * (3.0 * u * u * t)
                                + c2 * (3.0 * u * t * t)
                                + end * (t * t * t),
                        );
                    }
                    curve = Some((kind, c2));
                    current = end;
                }
                b'Q' | b'T' => {
                    let c1 = if kind == b'Q' {
                        base + tokens.point()?
                    } else {
                        match control {
                            Some((b'Q' | b'T', last)) => current * 2.0 - last,
                            _ => current,
                        }
                    };
                    let end = base + tokens.point()?;
                    for i in 1..=10 {
                        let t = i as f32 / 10.0;
                        let u = 1.0 - t;
                        line.push(current * (u * u) + c1 * (2.0 * u * t) + end * (t * t));
                    }
                    curve = Some((kind, c1));
                    current = end;
                }
                b'A' => {
                    let rx = tokens.number()?;
                    let ry = tokens.number()?;
                    let rotation = tokens.number()?;
                    let large = tokens.flag()?;
                    let sweep = tokens.flag()?;
                    let end = base + tokens.point()?;
                    arc(current, end, rx, ry, rotation, large, sweep, &mut line);
                    current = end;
                }
                b'Z' => {
                    flush(&mut line, true, marks);
                    current = start;
                    command = None;
                }
                _ => return None,
            }
            Some(())
        })();
        control = curve;
        if ok.is_none() {
            break;
        }
    }
    flush(&mut line, false, marks);
}

/// An elliptical arc in SVG endpoint form, appended as points after `from`.
#[allow(clippy::too_many_arguments)]
fn arc(
    from: Vec2,
    to: Vec2,
    rx: f32,
    ry: f32,
    rotation: f32,
    large: bool,
    sweep: bool,
    out: &mut Vec<Vec2>,
) {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if (from - to).length() < 1e-6 {
        return;
    }
    if rx < 1e-6 || ry < 1e-6 {
        out.push(to);
        return;
    }
    let (s, c) = rotation.to_radians().sin_cos();
    let half = (from - to) * 0.5;
    let x1 = c * half.x + s * half.y;
    let y1 = -s * half.x + c * half.y;
    let lambda = x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry);
    if lambda > 1.0 {
        let k = lambda.sqrt();
        rx *= k;
        ry *= k;
    }
    let numerator = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
    let denominator = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let mut k = (numerator / denominator).max(0.0).sqrt();
    if large == sweep {
        k = -k;
    }
    let (cx1, cy1) = (k * rx * y1 / ry, -k * ry * x1 / rx);
    let mid = (from + to) * 0.5;
    let centre = vec2(c * cx1 - s * cy1 + mid.x, s * cx1 + c * cy1 + mid.y);
    let angle = |u: Vec2, v: Vec2| (u.x * v.y - u.y * v.x).atan2(u.dot(v));
    let a = vec2((x1 - cx1) / rx, (y1 - cy1) / ry);
    let b = vec2((-x1 - cx1) / rx, (-y1 - cy1) / ry);
    let theta = angle(vec2(1.0, 0.0), a);
    let mut delta = angle(a, b);
    if !sweep && delta > 0.0 {
        delta -= std::f32::consts::TAU;
    } else if sweep && delta < 0.0 {
        delta += std::f32::consts::TAU;
    }
    let steps = ((delta.abs() / 12f32.to_radians()).ceil() as usize).max(2);
    for i in 1..steps {
        let t = theta + delta * i as f32 / steps as f32;
        let (st, ct) = t.sin_cos();
        let (x, y) = (rx * ct, ry * st);
        out.push(vec2(c * x - s * y, s * x + c * y) + centre);
    }
    out.push(to);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_parses_inside_its_grid() {
        for icon in Icon::ALL {
            let Glyph { marks, centre } = Glyph::new(icon);
            assert!(centre.is_finite(), "{icon:?}");
            assert!(!marks.is_empty(), "{icon:?}");
            for mark in &marks {
                if let Mark::Line { points, .. } = mark {
                    assert!(
                        points
                            .iter()
                            .all(|p| (-1.0..=25.0).contains(&p.x) && (-1.0..=25.0).contains(&p.y)),
                        "{icon:?} leaves its grid"
                    );
                }
            }
        }
    }

    #[test]
    fn arc_ends_on_its_endpoint_and_bulges_the_right_way() {
        let mut out = vec![vec2(0.0, 0.0)];
        // Half circle from (0,0) to (2,0), sweep on: through y = -1 in y-down space.
        arc(
            vec2(0.0, 0.0),
            vec2(2.0, 0.0),
            1.0,
            1.0,
            0.0,
            false,
            true,
            &mut out,
        );
        assert_eq!(*out.last().unwrap(), vec2(2.0, 0.0));
        assert!(out.iter().any(|p| p.y < -0.9));
    }

    #[test]
    fn compact_numbers_and_flags() {
        let marks = parse(r#"<path d="M2 2a1 1 0 011 1l.5.5"/>"#);
        let Mark::Line { points, .. } = &marks[0] else {
            panic!("a line")
        };
        assert_eq!(*points.last().unwrap(), vec2(3.5, 3.5));
    }

    #[test]
    fn concave_polygon_triangulates_to_n_minus_2_triangles() {
        let arrow = [
            egui::pos2(0.0, 0.0),
            egui::pos2(10.0, 4.0),
            egui::pos2(5.0, 5.0),
            egui::pos2(4.0, 10.0),
        ];
        assert_eq!(triangulate_2d(&arrow).len(), 2);
    }
}
