use super::*;
use crate::solid::check::{Report, closed_faults, of_solid};
use crate::solid::{Solid, newell};

/// The part the others are varied from. A window is the large one that saved
/// projects have: the library's own is a small one.
fn usual(kind: OrnamentKind) -> Ornament {
    let mut part = kind.part();
    if kind == OrnamentKind::Window {
        for (key, value) in [
            ("kind", 0.0),
            ("width", 6.0),
            ("height", 8.0),
            ("lights", 4.0),
            ("frame", 0.25),
            ("bar", 0.12),
            ("depth", 0.3),
        ] {
            assert!(part.set(key, value), "{key}");
        }
    }
    part
}

/// Every setting of a kind at its least, middle and greatest, the others at
/// their defaults, and a few hundred mixed ones.
fn cases(kind: OrnamentKind) -> Vec<Ornament> {
    let base = usual(kind);
    let params = kind.params();
    let mut out = vec![base];
    for p in params {
        for t in [0.0, 0.5, 1.0] {
            let mut part = base;
            assert!(part.set(p.key, p.min + (p.max - p.min) * t));
            out.push(part);
        }
    }
    let mut seed = 7u32;
    for _ in 0..60 {
        let numbers: Vec<f32> = params
            .iter()
            .zip(base.numbers())
            .map(|(p, v)| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let t = (seed >> 8) as f32 / 16_777_215.0;
                if matches!(p.kind, Kind::Metres) {
                    v * (0.35 + 2.2 * t)
                } else {
                    p.min + (p.max - p.min) * t
                }
            })
            .collect();
        out.push(Ornament::from_numbers(kind, &numbers));
    }
    out
}

fn thinner_than(solid: &Solid, least: f32) -> bool {
    let (lo, hi) = solid.0.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), &p| {
        (lo.min(p), hi.max(p))
    });
    (hi - lo).min_element() < least
}

fn check(kind: OrnamentKind) {
    let mut report = Report::default();
    for part in cases(kind) {
        for piece in part.pieces() {
            // The checks weld points nearer than 0.02 mm.
            if !thinner_than(&piece.solid, 2e-3) {
                report.add(format!("{part:?}"), &[of_solid(&piece.solid)], false);
            }
        }
        let mass = part.build(1);
        assert!(mass.vertices.iter().all(|v| v.is_finite()), "{part:?}");
        for f in &mass.faces {
            let p: Vec<Vec3> = f.iter().map(|&i| mass.vertices[i as usize]).collect();
            let n = newell(&p).normalize_or_zero();
            let flat = p.iter().all(|q| (*q - p[0]).dot(n).abs() < 1e-3);
            assert!(flat, "a face is not flat: {part:?}");
        }
    }
    report.finish();
}

#[test]
fn spires_are_closed() {
    check(OrnamentKind::Spire);
}

#[test]
fn flying_buttresses_are_closed() {
    check(OrnamentKind::Buttress);
}

#[test]
fn vaults_are_closed() {
    check(OrnamentKind::Vault);
}

#[test]
fn tracery_is_closed() {
    check(OrnamentKind::Window);
}

fn bounds(mass: &Mass) -> (Vec3, Vec3) {
    mass.vertices
        .iter()
        .fold((Vec3::MAX, Vec3::MIN), |(lo, hi), &p| {
            (lo.min(p), hi.max(p))
        })
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn parts_have_the_sizes_they_are_given() {
    let spire = Spire {
        moulding: 0.0,
        gables: false,
        crockets: 0,
        ..default()
    };
    let (lo, hi) = bounds(&Ornament::from(spire).build(1));
    assert!(near(lo.y, 0.0) && near(hi.y, spire.total()));
    assert!(near(hi.z, spire.width * 0.5), "a flat faces +Z");

    let flyer = FlyingButtress::default();
    let (lo, hi) = bounds(&Ornament::from(flyer).build(1));
    assert!(near(lo.z, 0.0) && near(lo.y, 0.0));
    assert!(hi.y > flyer.pier_height() + flyer.pinnacle);
    assert!(flyer.head() > flyer.spring + flyer.rise);

    let vault = RibVault {
        bays: 3,
        ends: false,
        corbels: false,
        ..default()
    };
    let (lo, hi) = bounds(&Ornament::from(vault).build(1));
    // Only the feet of the outer diagonals pass the ends, by half a rib.
    let length = hi.z - lo.z;
    let three = 3.0 * vault.bay;
    assert!(
        (three..three + vault.rib * 1.5).contains(&length),
        "{length}"
    );
    assert!(hi.x >= vault.width * 0.5 && hi.y > vault.crown);

    for window in [Tracery::rose(9.6, 12), Tracery::lights(3.0, 9.0, 0.9, 4)] {
        let (lo, hi) = bounds(&Ornament::from(window).build(1));
        assert!(near(lo.y, 0.0) && near(hi.y, window.total()), "{window:?}");
        assert!(near(hi.x - lo.x, window.width), "{window:?}");
        assert!(near(hi.z, window.depth * 0.5) && near(lo.z, -window.depth * 0.5));
    }
}

/// Bays share their edges: a longer vault is one closed web.
#[test]
fn a_vault_of_many_bays_is_one_web() {
    let vault = Ornament::from(RibVault {
        bays: 4,
        six: true,
        ..default()
    });
    let web = &vault.pieces()[0].solid;
    let parts = crate::solid::check::parts(&of_solid(web));
    assert_eq!(parts.len(), 1);
}

/// Pieces of the second material come last, and only its triangles are split
/// off for it.
#[test]
fn the_second_material_comes_last() {
    for kind in OrnamentKind::ALL {
        for part in cases(kind) {
            let pieces = part.pieces();
            let first = pieces.iter().position(|p| p.second.is_some());
            assert_eq!(first.is_some(), part.second().is_some(), "{part:?}");
            let Some((from, colours)) = part.second_from() else {
                continue;
            };
            let first = first.unwrap();
            assert!(pieces[first..].iter().all(|p| p.second.is_some()));
            let before: usize = pieces[..first].iter().map(|p| p.solid.1.len()).sum();
            assert_eq!(from, before);
            assert_eq!(colours.len(), part.build(1).faces.len());
        }
    }
}

/// Reflecting the settings and reflecting the mesh give the same shape.
#[test]
fn parts_are_alike_left_and_right() {
    for kind in OrnamentKind::ALL {
        let mut parts = vec![kind.part()];
        if let Ornament::Vault(v) = kind.part() {
            parts.push(RibVault { six: true, ..v }.into());
        }
        if kind == OrnamentKind::Window {
            parts.push(Tracery::lights(3.0, 8.0, 0.9, 4).into());
            parts.push(Tracery::lights(3.0, 8.0, 0.9, 3).into());
        }
        for part in parts {
            let mass = part.build(1);
            for v in &mass.vertices {
                let m = Vec3::new(-v.x, v.y, v.z);
                assert!(
                    mass.vertices.iter().any(|q| q.distance_squared(m) < 1e-4),
                    "{part:?} has nothing at {m}"
                );
            }
        }
    }
}

#[test]
fn settings_go_by_name() {
    for kind in OrnamentKind::ALL {
        let mut part = kind.part();
        assert_eq!(part.clamped(), part, "defaults are in range");
        let params = kind.params();
        for (i, p) in params.iter().enumerate() {
            assert!(params[..i].iter().all(|q| q.key != p.key));
            part.set(p.key, p.max);
        }
        assert_eq!(Ornament::load(&part.save()), Some(part));
        assert!(!part.set("nothing", 1.0));
        assert!(!part.numbers().iter().any(|v| !v.is_finite()));
    }
    let mut newer = OrnamentKind::Spire.part().save();
    newer.settings.push(Setting {
        key: "later".into(),
        value: 1.0,
    });
    assert_eq!(Ornament::load(&newer), None);
}

#[test]
fn a_drag_sets_size_and_direction() {
    let (foot, turn, part) =
        OrnamentKind::Buttress
            .part()
            .drawn(Vec2::new(1.0, 2.0), Vec2::new(9.0, 2.0), false);
    assert_eq!(foot, Vec2::new(1.0, 2.0));
    let reach = Quat::from_rotation_y(turn) * Vec3::Z;
    assert!(reach.distance(Vec3::X) < 1e-4, "{reach}");
    assert!(matches!(part, Ornament::Buttress(b) if near(b.span, 8.0)));

    let (middle, turn, part) =
        OrnamentKind::Window
            .part()
            .drawn(Vec2::ZERO, Vec2::new(0.0, 4.0), false);
    assert!(middle.distance(Vec2::new(0.0, 2.0)) < 1e-4);
    let along = Quat::from_rotation_y(turn) * Vec3::X;
    assert!(along.distance(Vec3::Z) < 1e-4, "{along}");
    assert!(matches!(part, Ornament::Window(w) if near(w.width, 4.0)));

    let (middle, _, part) =
        OrnamentKind::Vault
            .part()
            .drawn(Vec2::new(4.0, 6.0), Vec2::new(-4.0, 1.0), false);
    assert!(middle.distance(Vec2::new(0.0, 3.5)) < 1e-4);
    assert!(matches!(part, Ornament::Vault(v) if near(v.width, 8.0) && near(v.bay, 5.0)));
}

/// A setting dragged in the bar is applied live and recorded once.
#[test]
fn an_edit_in_the_bar_is_one_undo_step() {
    let mut app = App::new();
    app.add_message::<HistoryRequest>()
        .init_resource::<History>()
        .init_resource::<MassEdit>()
        .insert_resource(EditorTool::Mass)
        .init_resource::<OrnamentEdit>()
        .add_systems(Update, apply_requests);
    let before = OrnamentKind::Spire.part();
    let entity = app
        .world_mut()
        .spawn((ObjectId(1), Transform::IDENTITY, before.build(1)))
        .id();
    let mut part = before;
    for width in [3.1, 3.4, 4.0] {
        assert!(part.set("width", width));
        let mut edit = app.world_mut().resource_mut::<OrnamentEdit>();
        edit.requests.push(OrnamentRequest::Set(entity, part));
        app.update();
        let mass = app.world().get::<Mass>(entity).unwrap();
        assert_eq!(*mass, part.build(1));
        assert_eq!(app.world().resource::<History>().undo_label(), None);
    }
    let mut edit = app.world_mut().resource_mut::<OrnamentEdit>();
    edit.requests.push(OrnamentRequest::Commit);
    app.update();
    let history = app.world().resource::<History>();
    assert_eq!(history.undo_label(), Some("Edit ornament"));
}

#[test]
fn balconies_are_sound() {
    check_dressing(OrnamentKind::Balcony);
}

#[test]
fn french_windows_are_sound() {
    check_dressing(OrnamentKind::FrenchWindow);
}

#[test]
fn dormers_are_sound() {
    check_dressing(OrnamentKind::Dormer);
}

#[test]
fn slate_domes_are_sound() {
    check_dressing(OrnamentKind::Dome);
}

#[test]
fn cornices_are_sound() {
    check_dressing(OrnamentKind::Cornice);
}

#[test]
fn consoles_are_sound() {
    check_dressing(OrnamentKind::Console);
}

#[test]
fn garlands_are_sound() {
    check_dressing(OrnamentKind::Garland);
}

#[test]
fn shop_arches_are_sound() {
    check_dressing(OrnamentKind::ShopArch);
}

#[test]
fn awnings_are_sound() {
    check_dressing(OrnamentKind::Awning);
}

#[test]
fn sign_bands_are_sound() {
    check_dressing(OrnamentKind::SignBand);
}

#[test]
fn chimneys_are_sound() {
    check_dressing(OrnamentKind::Chimney);
}

#[test]
fn clocks_are_sound() {
    check_dressing(OrnamentKind::Clock);
}

/// Settings over their whole allowed ranges: every pair of settings at their
/// ends, and random mixes, on flat walls and curved ones.
fn allowed(kind: OrnamentKind) -> Vec<Ornament> {
    let params = kind.params();
    let defaults = usual(kind).numbers();
    let make = |n: &[f32]| Ornament::from_numbers(kind, n);
    let end = |i: usize, top: bool| if top { params[i].max } else { params[i].min };
    let mut out = vec![
        kind.part(),
        make(&params.iter().map(|p| p.min).collect::<Vec<_>>()),
        make(&params.iter().map(|p| p.max).collect::<Vec<_>>()),
    ];
    for i in 0..params.len() {
        for j in i..params.len() {
            for (a, b) in [(false, false), (false, true), (true, false), (true, true)] {
                let mut n = defaults.clone();
                n[i] = end(i, a);
                n[j] = end(j, b);
                out.push(make(&n));
            }
        }
    }
    let mut seed = 12345u64;
    let mut next = move || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 40) as f32 / 16_777_216.0
    };
    for round in 0..150 {
        let numbers: Vec<f32> = params
            .iter()
            .zip(&defaults)
            .map(|(p, &d)| {
                let t = next();
                let v = match round % 3 {
                    0 => p.min + (p.max - p.min) * t,
                    1 => d * (0.35 + 2.2 * t),
                    _ if t < 0.25 => p.min,
                    _ if t < 0.4 => p.max,
                    _ => d * (0.6 + t),
                };
                match p.kind {
                    Kind::Metres | Kind::Degrees | Kind::Ratio => v.clamp(p.min, p.max),
                    _ => (p.min + (p.max - p.min) * next()).round(),
                }
            })
            .collect();
        out.push(make(&numbers));
    }
    if params.iter().any(|p| p.key == "radius") {
        for i in 0..60 {
            let mut part = out[i * 7 % out.len()];
            assert!(part.set("radius", [0.6, 3.0, 13.0, 25.0, 72.0, 90.0][i % 6]));
            out.push(part);
        }
    }
    out
}

type Tri = [Vec3; 3];

fn normal(t: &Tri) -> Option<Vec3> {
    (t[1] - t[0]).cross(t[2] - t[0]).try_normalize()
}

/// Area of the overlap of two coplanar triangles, and its least width.
fn overlap(a: &Tri, b: &Tri, n: Vec3) -> (f32, f32) {
    let u = n.any_orthonormal_vector();
    let w = n.cross(u);
    let to = |p: Vec3| Vec2::new((p - a[0]).dot(u), (p - a[0]).dot(w));
    let mut poly: Vec<Vec2> = a.iter().map(|&p| to(p)).collect();
    let clip: Vec<Vec2> = b.iter().map(|&p| to(p)).collect();
    let area2 = |p: &[Vec2]| {
        (0..p.len())
            .map(|i| p[i].perp_dot(p[(i + 1) % p.len()]))
            .sum::<f32>()
    };
    let sign = area2(&clip).signum();
    for k in 0..3 {
        let (c, d) = (clip[k], clip[(k + 1) % 3]);
        let side = |p: Vec2| sign * (d - c).perp_dot(p - c);
        let mut next = Vec::new();
        for i in 0..poly.len() {
            let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
            let (sp, sq) = (side(p), side(q));
            if sp >= 0.0 {
                next.push(p);
            }
            if sp * sq < 0.0 {
                next.push(p.lerp(q, sp / (sp - sq)));
            }
        }
        poly = next;
        if poly.len() < 3 {
            return (0.0, 0.0);
        }
    }
    let area = area2(&poly).abs() * 0.5;
    let around: f32 = (0..poly.len())
        .map(|i| poly[i].distance(poly[(i + 1) % poly.len()]))
        .sum();
    (area, 2.0 * area / around.max(1e-9))
}

/// Faces lying in one plane, looking the same way and over one another by
/// more than half a square centimetre: they flicker.
fn flicker(solids: &[Vec<Tri>], same_piece: bool) -> Option<String> {
    let mut planes = Vec::new();
    for (i, tris) in solids.iter().enumerate() {
        for t in tris {
            if let Some(n) = normal(t) {
                planes.push((n.dot(t[0]), i, n, *t));
            }
        }
    }
    planes.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (at, a) in planes.iter().enumerate() {
        for b in planes[at + 1..].iter().take_while(|b| b.0 - a.0 < 2e-3) {
            if (a.1 == b.1) != same_piece
                || a.2.dot(b.2) < 0.99999
                || b.3.iter().any(|&p| (p - a.3[0]).dot(a.2).abs() > 1.5e-4)
            {
                continue;
            }
            let (area, wide) = overlap(&a.3, &b.3, a.2);
            if area > 5e-5 && wide > 1e-3 {
                return Some(format!(
                    "pieces {} and {} share {:.1} cm2 at {} facing {}",
                    a.1,
                    b.1,
                    area * 1e4,
                    a.3[0],
                    a.2
                ));
            }
        }
    }
    None
}

/// Where an edge of one triangle passes through another of the same piece.
fn crossing(tris: &[Tri]) -> Option<Vec3> {
    let boxes: Vec<(Vec3, Vec3)> = tris
        .iter()
        .map(|t| (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2])))
        .collect();
    for (i, a) in tris.iter().enumerate() {
        for (j, b) in tris.iter().enumerate() {
            if i == j
                || boxes[i].0.cmpgt(boxes[j].1).any()
                || boxes[j].0.cmpgt(boxes[i].1).any()
                || a.iter().any(|p| b.iter().any(|q| p.distance(*q) < 1e-4))
            {
                continue;
            }
            let Some(n) = normal(b) else { continue };
            for k in 0..3 {
                let (p, q) = (a[k], a[(k + 1) % 3]);
                let (dp, dq) = ((p - b[0]).dot(n), (q - b[0]).dot(n));
                if !(dp > 5e-4 && dq < -5e-4 || dp < -5e-4 && dq > 5e-4) {
                    continue;
                }
                let x = p.lerp(q, dp / (dp - dq));
                if (0..3).all(|m| {
                    let e = b[(m + 1) % 3] - b[m];
                    n.cross(e).normalize_or_zero().dot(x - b[m]) > 5e-4
                }) {
                    return Some(x);
                }
            }
        }
    }
    None
}

/// The triangles of each piece without those that look into the wall from
/// inside it, which nobody sees.
fn in_sight(part: &Ornament, tris: &[Vec<Tri>]) -> Vec<Vec<Tri>> {
    let params = part.kind().params();
    let at = params.iter().position(|p| p.key == "radius");
    let dormer = part.kind() == OrnamentKind::Dormer;
    if at.is_none() && !dormer {
        return tris.to_vec();
    }
    // The radius `Kit::done` bends with, from the part before it is bent.
    let mut radius = at.map_or(0.0, |at| part.numbers()[at]);
    if radius > 0.0 {
        let mut flat = *part;
        flat.set("radius", 0.0);
        let reach = flat
            .pieces()
            .iter()
            .flat_map(|p| &p.solid.0)
            .fold(0.0f32, |m, p| m.max(p.x.abs()));
        radius = radius.max(reach / (0.75 * std::f32::consts::PI)).max(0.3);
    }
    let buried = |t: &Tri| {
        let Some(n) = normal(t) else { return false };
        let middle = (t[0] + t[1] + t[2]) / 3.0;
        let (out, depth) = if radius > 0.0 {
            let from = Vec3::new(middle.x, 0.0, middle.z + radius);
            (from.normalize_or_zero(), from.length() - radius)
        } else {
            (Vec3::Z, middle.z)
        };
        // A dormer's own back is far behind; only what is in its body counts.
        n.dot(out) < -0.98 && depth < -0.005 && !(dormer && depth < -0.05)
    };
    tris.iter()
        .map(|p| p.iter().filter(|t| !buried(t)).copied().collect())
        .collect()
}

/// The faults of each part, gathered by sort: finite, flat faces, closed
/// pieces that do not cross themselves, and nothing that flickers.
#[track_caller]
fn assert_sound(parts: &[Ornament]) {
    let mut found = std::collections::BTreeMap::<&str, (usize, String)>::new();
    let mut note = |sort: &'static str, detail: String| {
        found.entry(sort).or_insert((0, detail)).0 += 1;
    };
    for (c, part) in parts.iter().enumerate() {
        let mass = part.build(1);
        if !mass.vertices.iter().all(|v| v.is_finite()) {
            note("not finite", format!("{part:?}"));
        }
        for f in &mass.faces {
            let p: Vec<Vec3> = f.iter().map(|&i| mass.vertices[i as usize]).collect();
            let n = newell(&p).normalize_or_zero();
            if !p.iter().all(|q| (*q - p[0]).dot(n).abs() < 1e-3) {
                note("not flat", format!("{part:?}"));
                break;
            }
        }
        let pieces = part.pieces();
        let tris: Vec<Vec<Tri>> = pieces.iter().map(|p| of_solid(&p.solid)).collect();
        let seen = in_sight(part, &tris);
        for (i, piece) in pieces.iter().enumerate() {
            // The checks weld points nearer than 0.02 mm.
            if !thinner_than(&piece.solid, 2e-3) {
                let faults = closed_faults(&tris[i]);
                if !faults.is_empty() {
                    note("open", format!("piece {i} {:?} {part:?}", faults[0]));
                }
            }
            if c % 4 == 0
                && tris[i].len() < 600
                && let Some(x) = crossing(&tris[i])
            {
                note("crosses itself", format!("piece {i} at {x} {part:?}"));
            }
        }
        if tris.iter().map(Vec::len).sum::<usize>() < 40_000 {
            if let Some(f) = flicker(&seen, false) {
                note("flickers between pieces", format!("{f} {part:?}"));
            }
            if let Some(f) = flicker(&seen, true) {
                note("flickers within a piece", format!("{f} {part:?}"));
            }
        }
    }
    let lines: Vec<String> = found
        .iter()
        .map(|(sort, (n, first))| {
            let first: String = first.chars().take(500).collect();
            format!("{sort}: {n} of {} cases, e.g. {first}", parts.len())
        })
        .collect();
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

/// A part of a street front with these settings, the rest as they come.
fn with(kind: OrnamentKind, settings: &[(&str, f32)]) -> Ornament {
    let mut part = usual(kind);
    for &(key, value) in settings {
        assert!(part.set(key, value), "{key}");
    }
    part
}

/// The parts of a street front, over all they allow.
#[track_caller]
fn check_dressing(kind: OrnamentKind) {
    assert_sound(&allowed(kind));
}

/// Many thin stones on a small flat arch: the joints must not eat them.
#[test]
fn narrow_shop_arches_keep_whole_stones() {
    let mut parts = Vec::new();
    for width in [0.8, 0.9, 1.0, 1.2, 1.4, 2.0] {
        for arch in [0.08, 0.1, 0.2, 0.5] {
            for stones in [11.0, 15.0, 19.0, 21.0, 25.0, 31.0] {
                for ring in [0.15, 0.45] {
                    parts.push(with(
                        OrnamentKind::ShopArch,
                        &[
                            ("width", width),
                            ("arch", arch),
                            ("stones", stones),
                            ("ring", ring),
                        ],
                    ));
                }
            }
        }
    }
    assert_sound(&parts);
}

/// The settings a review found open when bent.
#[test]
fn a_large_cornice_bends_closed() {
    let mut parts = Vec::new();
    for radius in [71.79681, 90.0] {
        parts.push(with(
            OrnamentKind::Cornice,
            &[
                ("width", 38.65668),
                ("height", 1.5817294),
                ("out", 1.4355657),
                ("frieze", 1.1799167),
                ("brackets", 1.384377),
                ("dentils", 0.0),
                ("radius", radius),
            ],
        ));
    }
    for i in 0..400 {
        let t = |k: u32| ((i * k) % 97) as f32 / 97.0;
        parts.push(with(
            OrnamentKind::Cornice,
            &[
                ("width", 10.0 + 40.0 * t(13)),
                ("height", 0.4 + 1.6 * t(29)),
                ("out", 0.2 + 1.3 * t(41)),
                ("frieze", 1.5 * t(53)),
                ("radius", 20.0 + 80.0 * t(71)),
            ],
        ));
    }
    assert_sound(&parts);
}

/// The building parts through the command registry: one undo step each, a
/// refused setting or a failed batch leaves nothing, and Glass and the like
/// take a second material.
/// A frame wider than half the band would fold through itself over the board.
#[test]
fn a_sign_band_keeps_its_board() {
    let mut parts = Vec::new();
    for width in [0.5, 0.6, 0.8, 1.0, 1.4, 3.6, 30.0] {
        for height in [0.2, 0.55, 1.0, 2.0] {
            for frame in [0.02, 0.08, 0.16, 0.24, 0.26, 0.4] {
                for switches in 0..4 {
                    for (out, radius) in [(0.03, 0.0), (0.6, 0.0), (0.1, 3.0), (0.6, 100.0)] {
                        parts.push(with(
                            OrnamentKind::SignBand,
                            &[
                                ("width", width),
                                ("height", height),
                                ("frame", frame),
                                ("out", out),
                                ("hood", (switches & 1) as f32),
                                ("ends", (switches >> 1) as f32),
                                ("radius", radius),
                            ],
                        ));
                    }
                }
            }
        }
    }
    for part in &parts {
        let n = part.numbers();
        let get = |key| {
            n[part
                .kind()
                .params()
                .iter()
                .position(|p| p.key == key)
                .unwrap()]
        };
        if get("radius") > 0.0 {
            continue;
        }
        let pieces = part.pieces();
        let board = pieces.iter().find(|p| p.second.is_some()).unwrap();
        let reach = |of: fn(Vec3) -> f32| board.solid.0.iter().fold(0.0f32, |m, &p| m.max(of(p)));
        let x = reach(|p| p.x.abs());
        let low = board.solid.0.iter().fold(f32::MAX, |m, p| m.min(p.y));
        let high = reach(|p| p.y);
        assert!(x > get("width") * 0.19, "{part:?}");
        assert!(high - low > get("height") * 0.39, "{part:?}");
        // The moulding, the first piece, stays round the board.
        assert!(
            !pieces[0].solid.0.iter().any(|p| p.x.abs() < x - 1e-3),
            "{part:?}"
        );
    }
    assert_sound(&parts);
}

#[test]
fn building_parts_answer_to_commands() {
    use crate::commands::{Outcome, execute, tests::editor};
    use crate::history::History;
    use serde_json::{Value, json};

    let mut app = editor();
    let mut run = |name: &str, args: Value| {
        let out = execute(app.world_mut(), name, args);
        app.update();
        let world = app.world_mut();
        let steps = world.resource::<History>().undo_labels().len();
        let objects = world.query::<&crate::mass::Mass>().iter(world).count();
        (
            out.map(|o| match o {
                Outcome::Done(value) => value,
                Outcome::Wait(_) => panic!("{name} did not finish"),
            }),
            steps,
            objects,
        )
    };
    let building = &OrnamentKind::ALL[4..];
    assert_eq!(building.len(), 12);
    for &kind in building {
        let key = kind.key().to_lowercase();
        let (_, steps, objects) = run("scene.describe", json!({}));
        let (made, after, more) = run("ornament.create", json!({ "kind": key, "at": [0, 0] }));
        let id = made.expect(&key)["id"].clone();
        assert_eq!((after, more), (steps + 1, objects + 1), "{key}");
        assert_eq!(run("history.undo", json!({})).2, objects, "{key}: undo");
        assert_eq!(run("history.redo", json!({})).2, objects + 1, "{key}: redo");

        let p = &kind.params()[0];
        let wrong = json!({ p.key: -1.0e6 });
        let update = json!({ "id": id, "settings": wrong });
        let (refused, unchanged, _) = run("ornament.update", update.clone());
        assert_eq!(refused.expect_err(&key).code, "invalid_value", "{key}");
        assert_eq!(unchanged, after, "{key}");

        let (failed, unchanged, same) = run(
            "batch",
            json!({ "commands": [
                { "command": "ornament.create", "args": { "kind": key, "at": [5, 0] } },
                { "command": "ornament.update", "args": update },
            ] }),
        );
        assert_eq!(failed.expect_err(&key).index, Some(1), "{key}");
        assert_eq!((unchanged, same), (after, more), "{key}: rollback");

        if kind.part().second().is_some() {
            let material = run("material.create", json!({})).0.unwrap()["id"].clone();
            let args = json!({ "ids": [id], "material": material, "slot": "secondary" });
            run("material.assign", args).0.expect(&key);
        }
    }
}

#[test]
fn spires_are_sound() {
    assert_sound(&allowed(OrnamentKind::Spire));
}

/// Every third case: a sweep of all of them takes minutes.
#[test]
fn tracery_is_sound() {
    let mut parts: Vec<Ornament> = allowed(OrnamentKind::Window)
        .into_iter()
        .step_by(3)
        .collect();
    // The settings reviews found faults with.
    let lights = |settings: &[(&str, f32)]| {
        let mut all = vec![("kind", 1.0)];
        all.extend_from_slice(settings);
        with(OrnamentKind::Window, &all)
    };
    parts.extend([
        with(OrnamentKind::Window, &[]),
        lights(&[]),
        lights(&[("width", 6.0), ("height", 0.4)]),
        lights(&[
            ("width", 19.41),
            ("height", 1.357),
            ("head", 1.378),
            ("lights", 1.0),
            ("frame", 1.49),
            ("depth", 2.85),
            ("foils", 0.0),
        ]),
    ]);
    assert_sound(&parts);
}

/// No edge of a whole part is shared by more than two triangles.
#[track_caller]
fn assert_one_surface_each(part: Ornament) {
    let mass = part.build(1);
    let faults = closed_faults(&of_solid(&(mass.vertices, mass.faces)));
    assert!(faults.is_empty(), "{faults:?} {part:?}");
}

/// Panes once met edge to edge, and validation warned of every window.
#[test]
fn neighbouring_panes_share_no_edge() {
    for kind in [0.0, 1.0] {
        assert_one_surface_each(with(OrnamentKind::Window, &[("kind", kind)]));
    }
}

/// Leaves opposite one another once stood on one edge on the axis.
#[test]
fn spire_leaves_share_no_edge() {
    assert_one_surface_each(with(OrnamentKind::Spire, &[]));
    for sides in [4.0, 8.0, 16.0] {
        assert_one_surface_each(with(
            OrnamentKind::Spire,
            &[("sides", sides), ("width", 0.4), ("crocket", 1.5)],
        ));
    }
}

/// A narrow swag hanging far folded through itself at the bottom.
#[test]
fn a_deep_garland_does_not_fold() {
    let mut parts = Vec::new();
    for width in [0.4, 0.6, 1.0] {
        for drop in [0.5, 1.0, 2.0] {
            for thick in [0.04, 0.2508644, 0.5] {
                for radius in [0.0, 1.1] {
                    parts.push(with(
                        OrnamentKind::Garland,
                        &[
                            ("width", width),
                            ("drop", drop),
                            ("thick", thick),
                            ("ribbons", 0.0),
                            ("radius", radius),
                        ],
                    ));
                }
            }
        }
    }
    for part in &parts {
        // The swag, whatever its number of triangles.
        let swag = of_solid(&part.pieces()[0].solid);
        assert_eq!(crossing(&swag), None, "{part:?}");
        assert!(closed_faults(&swag).is_empty(), "{part:?}");
    }
    assert_sound(&parts);
}

/// The origin stays the foot of the swag, however far it may hang.
#[test]
fn a_garland_stands_on_its_foot() {
    for part in allowed(OrnamentKind::Garland) {
        let mut flat = part;
        flat.set("radius", 0.0);
        flat.set("ribbons", 0.0);
        let (lo, _) = bounds(&flat.build(1));
        let thick = flat.numbers()[2];
        assert!((-0.02..=thick).contains(&lo.y), "{} {flat:?}", lo.y);
    }
}

#[test]
fn a_narrow_cornice_keeps_its_width() {
    for part in allowed(OrnamentKind::Cornice) {
        let mut flat = part;
        flat.set("radius", 0.0);
        let (lo, hi) = bounds(&flat.build(1));
        let width = flat.numbers()[0];
        assert!(hi.x - lo.x <= width + 1e-3, "{} {flat:?}", hi.x - lo.x);
    }
}

/// A saved project keeps its mesh, and shows its glass only while the mesh
/// has as many faces as these settings give: fixes move points, not add them.
#[test]
fn tracery_is_cut_as_saved_projects_have_it() {
    let faces = |kind| {
        with(OrnamentKind::Window, &[("kind", kind)])
            .build(1)
            .faces
            .len()
    };
    assert_eq!((faces(0.0), faces(1.0)), (9382, 5981));
}

#[test]
fn flying_buttresses_are_sound() {
    assert_sound(&allowed(OrnamentKind::Buttress));
}

#[test]
fn rib_vaults_are_sound() {
    // Every fourth: all of them take minutes, and passed when this was written.
    let some: Vec<_> = allowed(OrnamentKind::Vault)
        .into_iter()
        .step_by(4)
        .collect();
    assert_sound(&some);
}

/// A window saved before low ones were cut into fewer faces keeps its glass:
/// the panes are found from the end of its mesh.
#[test]
fn glass_of_older_meshes_is_found() {
    let low = with(
        OrnamentKind::Window,
        &[("kind", 1.0), ("width", 6.0), ("height", 1.0)],
    );
    let new = low.build(1);
    let (from, colours) = low.second_from().unwrap();
    assert_eq!(low.second_in(&new), Some((from, colours.clone())));

    // As older builds had it: more stone, the same panes, all of one depth.
    let mut old = new.clone();
    for &i in new.faces[from..].iter().flatten() {
        let z = &mut old.vertices[i as usize].z;
        *z = 0.01f32.copysign(*z);
    }
    old.faces.splice(0..0, new.faces[..7].to_vec());
    let (at, found) = low.second_in(&old).unwrap();
    assert_eq!(at, from + 7);
    assert_eq!(found[at..], colours[from..]);
    assert!(found[..at].iter().all(|c| *c == PLAIN));

    // Other panes than its settings give, or none: left alone.
    let mut fewer = old.clone();
    fewer.faces.pop();
    assert_eq!(low.second_in(&fewer), None);
    let mut moved = old.clone();
    moved.vertices.iter_mut().for_each(|v| v.z += 0.001);
    assert_eq!(low.second_in(&moved), None);
    let clock = OrnamentKind::Clock.part();
    let mut other = clock.build(1);
    other.faces.remove(0);
    assert_eq!(clock.second_in(&other), None);
}
