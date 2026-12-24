//! Editable copies. Walls, roofs, stairs and the like follow their settings,
//! and stay that way: to change them freely point by point, a copy made of
//! plain faces takes their place. The original waits out of sight and comes
//! back when the copy goes.

use std::collections::{HashMap, HashSet};

use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;

use crate::history::ObjectSnapshot;
use crate::mass::Mass;
use crate::mass::round::Finish;
use crate::mass::shape::{Traced, trace};
use crate::materials::{MaterialFaceMesh, MaterialSlots, SlotAssignment, SplitSource};
use crate::paint::{Faces, topology};
use crate::scene::{ObjectId, ObjectIds};
use crate::surfaces::Surface;
use crate::walls::openings::OpeningFrame;
use crate::walls::{Wall, WallDetailMesh};

/// More than this is a model to place, not a shape to edit by hand.
const MOST_TRIANGLES: usize = 40_000;

/// The objects whose editable copies stand in for them.
pub(crate) fn replaced<'a>(masses: impl Iterator<Item = &'a Mass>) -> HashSet<ObjectId> {
    masses.filter_map(|m| m.copy_of).collect()
}

/// Keeps the editable copies of walls joined: where the walls beside the
/// original move its corners, the points of the copy that still stand on
/// them go along.
pub(crate) fn follow_joints(
    walls: Query<(&ObjectId, &Wall, &OpeningFrame), Changed<OpeningFrame>>,
    mut seen: Local<HashMap<ObjectId, [Vec2; 4]>>,
    mut copies: Query<(&mut Mass, &Transform)>,
) {
    const SAME: f32 = 2e-3;
    for (id, wall, frame) in &walls {
        let Some(now) = frame.frame.corners() else {
            continue;
        };
        // Where they were, or would be with no wall beside this one.
        let before = seen.insert(*id, now);
        let along = [
            wall.point_at(1e-3) - wall.start,
            wall.end - wall.point_at(1.0 - 1e-3),
        ];
        let square = [0, 1, 2, 3].map(|k: usize| {
            let half = along[k % 2].normalize_or_zero().perp() * wall.thickness * 0.5;
            let (a, b) = (wall.endpoint(k % 2) + half, wall.endpoint(k % 2) - half);
            if a.distance(now[k]) < b.distance(now[k]) {
                a
            } else {
                b
            }
        });
        let moves: Vec<(Vec2, Vec2)> = before
            .into_iter()
            .chain([square])
            .flat_map(|old| old.into_iter().zip(now))
            .filter(|(old, new)| old.distance(*new) > SAME)
            .collect();
        if moves.is_empty() {
            continue;
        }
        for (mut mass, place) in &mut copies {
            if mass.copy_of != Some(*id) {
                continue;
            }
            let back = place.to_matrix().inverse();
            let moved: Vec<(usize, Vec3)> = mass
                .vertices
                .iter()
                .enumerate()
                .filter_map(|(i, &v)| {
                    let p = place.transform_point(v);
                    let (_, new) = moves.iter().find(|(old, _)| old.distance(p.xz()) < SAME)?;
                    let next = back.transform_point3(Vec3::new(new.x, p.y, new.y));
                    next.is_finite().then_some((i, next))
                })
                .collect();
            for (i, next) in moved {
                mass.vertices[i] = next;
            }
        }
    }
}

/// The shapes an array repeats.
pub(crate) fn repeated(array: &crate::modules::SmartArray) -> impl Iterator<Item = &Mass> {
    array.source.iter().filter_map(|s| s.mass.as_ref())
}

/// Copies of an editable copy stand for the copies of its original, or, where
/// that was not copied along, for nothing.
pub(crate) fn rebind(copies: &mut [ObjectSnapshot], remap: &HashMap<ObjectId, ObjectId>) {
    for mass in copies.iter_mut().filter_map(|s| s.mass.as_mut()) {
        mass.copy_of = mass.copy_of.and_then(|of| remap.get(&of).copied());
    }
}

/// Why an object has no editable copy, or what kind of thing it is.
pub(crate) fn kind(world: &World, entity: Entity) -> Result<&'static str, &'static str> {
    let Ok(e) = world.get_entity(entity) else {
        return Err("It is no longer there");
    };
    if e.contains::<crate::modules::ArrayMember>() || e.contains::<crate::modules::SmartArray>() {
        return Err("Part of a repeat: change the repeat, or separate its copies first");
    }
    if let Some(mass) = e.get::<Mass>() {
        return if mass.stair.is_some() {
            Ok("stair")
        } else if mass.ornament.is_some() {
            Ok("ornament")
        } else if mass.generated() {
            Ok("townhouse")
        } else {
            Err("It can be edited as it is")
        };
    }
    if e.contains::<Wall>() {
        return Ok("wall");
    }
    if let Some(s) = e.get::<Surface>() {
        return Ok(match (s.roof, s.ceiling) {
            (true, _) => "roof",
            (_, true) => "ceiling",
            _ => "floor",
        });
    }
    if e.contains::<crate::walls::fixtures::WallFixture>() {
        return Err("Windows and doors belong to their wall: change them by their settings");
    }
    if e.contains::<crate::paths::FencePath>() {
        return Err("Fences are made of repeated pieces: change them by their settings");
    }
    if e.contains::<crate::library::Instance>() && e.contains::<Mesh3d>() {
        return Ok("model");
    }
    Err("This has no faces to edit")
}

/// Triangles of a mesh with the direction each corner is shaded in.
fn triangles(mesh: &Mesh) -> Option<Vec<([Vec3; 3], [Vec3; 3])>> {
    if mesh.primitive_topology() != bevy::mesh::PrimitiveTopology::TriangleList {
        return None;
    }
    let read = |a| match mesh.attribute(a) {
        Some(VertexAttributeValues::Float32x3(v)) => Some(v.as_slice()),
        _ => None,
    };
    let at = read(Mesh::ATTRIBUTE_POSITION)?;
    let normals = read(Mesh::ATTRIBUTE_NORMAL);
    let indices: Vec<usize> = match mesh.indices() {
        Some(i) => i.iter().collect(),
        None => (0..at.len()).collect(),
    };
    indices
        .chunks_exact(3)
        .map(|t| {
            let p = [t[0], t[1], t[2]].map(|i| at.get(i).copied().map(Vec3::from));
            let [Some(a), Some(b), Some(c)] = p else {
                return None;
            };
            let flat = (b - a).cross(c - a).normalize_or_zero();
            let n = [t[0], t[1], t[2]].map(|i| {
                normals
                    .and_then(|n| n.get(i))
                    .map_or(flat, |n| Vec3::from(*n))
            });
            Some(([a, b, c], n))
        })
        .collect()
}

/// The editable copy of an object, ready to be created.
pub(crate) fn plan(world: &mut World, id: ObjectId) -> Result<ObjectSnapshot, String> {
    let entity = world
        .query::<(Entity, &ObjectId)>()
        .iter(world)
        .find_map(|(e, i)| (*i == id).then_some(e))
        .ok_or("It is no longer there")?;
    let kind = kind(world, entity)?;
    if replaced(world.query::<&Mass>().iter(world)).contains(&id) {
        return Err("It has an editable copy already".into());
    }
    let name = world
        .get::<Name>(entity)
        .map_or_else(|| kind.to_owned(), |n| n.to_string());
    let parent = world
        .get::<ChildOf>(entity)
        .and_then(|c| world.get::<ObjectId>(c.parent()).copied());
    let transform = world.get::<Transform>(entity).copied().unwrap_or_default();
    let slots = world.get::<MaterialSlots>(entity).cloned();
    let mut copy = ObjectSnapshot {
        name: Some(Name::new(format!("{name} (editable)"))),
        parent,
        transform,
        ..default()
    };

    // Stairs, ornaments and houses are made of faces already.
    if let Some(mass) = world.get::<Mass>(entity) {
        let mut slots = slots.unwrap_or_default();
        let mut mass = mass.clone();
        let second = mass.ornament.and_then(|part| part.second_in(&mass));
        if let Some((from, _)) = second
            && let Some(material) = slots.secondary.take()
        {
            let base = topology(&mass.faces);
            for f in from as u32..mass.faces.len() as u32 {
                if slots.faces.base != base || slots.faces.get(f).is_none() {
                    slots.faces.set(f, Some(material.clone()));
                }
            }
            slots.faces.base = base;
        }
        mass.finish.smooth |= mass.ornament.is_some();
        mass.free();
        mass.copy_of = Some(id);
        copy.materials = (!slots.is_empty()).then_some(slots);
        copy.mass = Some(mass);
        copy.id = world.resource_mut::<ObjectIds>().next();
        return Ok(copy);
    }

    let mut coats: Vec<Option<SlotAssignment>> = vec![None];
    let mut coat = |a: Option<&SlotAssignment>| {
        let i = coats.iter().position(|c| c.as_ref() == a);
        i.unwrap_or_else(|| {
            coats.push(a.cloned());
            coats.len() - 1
        }) as u32
    };
    let slots = slots.unwrap_or_default();
    let surface = world.get::<Surface>(entity);
    // Slates and tiles are far too fine to edit: a material stands for them.
    let covering = surface
        .filter(|s| s.roof && s.form.layered && slots.primary.is_none())
        .and_then(|s| {
            use crate::surfaces::form::Covering;
            let name = match s.form.covering {
                Covering::Slate => "Slate Roof",
                Covering::Clay => "Clay Tile Roof",
                Covering::Shingle => "Weathered Boards",
                Covering::Seam => "Standing Seam Zinc",
                Covering::Smooth => return None,
            };
            let lib = world.get_resource::<crate::materials::MaterialLibrary>()?;
            let m = lib.list().iter().find(|m| m.name == name)?;
            Some(SlotAssignment::new(m.id, m.default_scale))
        });
    let meshes = world.resource::<Assets<Mesh>>();
    let mut soup: Vec<([Vec3; 3], u32)> = Vec::new();
    let mut smooth = false;
    let whole = world
        .get::<SplitSource>(entity)
        .map(|s| s.original.clone())
        .or_else(|| world.get::<Mesh3d>(entity).map(|m| m.0.clone()))
        .ok_or("It has no shape yet")?;
    {
        let wall = world
            .get::<Wall>(entity)
            .map(|w| (w, world.get::<OpeningFrame>(entity)));
        let faces = Faces {
            mass: None,
            wall,
            panels: world
                .get::<crate::mass::panels::WallPanels>(entity)
                .filter(|p| !p.0.is_empty())
                .and_then(|_| world.get(entity)),
        };
        let second = world
            .get::<crate::surfaces::RoofSecond>(entity)
            .map(|s| s.0);
        let own = meshes
            .get(&whole)
            .and_then(triangles)
            .ok_or("Its shape cannot be read")?;
        for (t, (p, n)) in own.into_iter().enumerate() {
            let flat = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
            smooth |= n.iter().any(|n| n.dot(flat) < 0.9999);
            let below = if let Some((w, frame)) = wall {
                crate::materials::is_wall_interior_tri(w, frame, p, flat)
            } else {
                surface.is_some() && second.map_or(flat.y < -0.25, |from| t >= from)
            };
            let painted = faces.paint(&slots.faces, t, &p, flat).map(|(_, a)| a);
            let main = if below {
                slots.secondary.as_ref()
            } else {
                let slope = covering.as_ref().filter(|_| flat.y > 0.1);
                slots.primary.as_ref().or(slope)
            };
            soup.push((p, coat(painted.or(main))));
        }
    }
    // Mouldings, ridges and gables are meshes of their own.
    let children: Vec<Entity> = world
        .get::<Children>(entity)
        .map_or_else(Vec::new, |c| c.iter().collect());
    for child in children {
        let c = world.entity(child);
        let fine = c
            .get::<Name>()
            .is_some_and(|n| n.as_str() == "Roof covering");
        if c.contains::<ObjectId>() || c.contains::<MaterialFaceMesh>() || fine {
            continue;
        }
        let (Some(part), Some(mesh)) = (c.get::<WallDetailMesh>(), c.get::<Mesh3d>()) else {
            continue;
        };
        use crate::walls::detail::FacePart;
        let material = coat(match part.0 {
            Some(FacePart::A) => slots.primary.as_ref(),
            Some(FacePart::B) => slots.secondary.as_ref(),
            None => None,
        });
        let place = c.get::<Transform>().copied().unwrap_or_default();
        for (p, _) in meshes.get(&mesh.0).and_then(triangles).unwrap_or_default() {
            soup.push((p.map(|p| place.transform_point(p)), material));
        }
    }
    if soup.len() > MOST_TRIANGLES {
        return Err(format!(
            "Too detailed to edit by hand: {} triangles",
            soup.len()
        ));
    }
    let level = world
        .get::<Wall>(entity)
        .map(|w| w.level)
        .or(surface.map(|s| s.level))
        .or(world
            .get::<crate::library::Instance>(entity)
            .map(|i| i.level))
        .unwrap_or_default();

    let positions: Vec<Vec3> = soup.iter().flat_map(|(p, _)| *p).collect();
    let corners: Vec<([u32; 3], u32)> = soup
        .iter()
        .enumerate()
        .map(|(i, (_, group))| ([0, 1, 2].map(|k| (i * 3 + k) as u32), *group))
        .collect();
    let Traced { mut mass, groups } = trace(&positions, &corners);
    if mass.faces.is_empty() || !mass.sound() {
        return Err("Its shape cannot be edited".into());
    }
    if kind != "model" {
        // Walls and roofs lie in world space; the copy turns about its foot.
        let (min, max) = mass
            .vertices
            .iter()
            .fold((Vec3::MAX, Vec3::MIN), |(a, b), p| (a.min(*p), b.max(*p)));
        let foot = Vec3::new((min.x + max.x) * 0.5, min.y, (min.z + max.z) * 0.5);
        for p in &mut mass.vertices {
            *p -= foot;
        }
        copy.transform.translation = copy.transform.transform_point(foot);
    }
    mass.level = level;
    mass.copy_of = Some(id);
    mass.finish = Finish { round: 0.0, smooth };

    let mut out = MaterialSlots::default();
    // Whatever has none keeps none, so then the main slot stays empty.
    let mut count = vec![0; coats.len()];
    for g in &groups {
        count[*g as usize] += 1;
    }
    let main = if count[0] > 0 {
        0
    } else {
        (0..count.len()).max_by_key(|&i| count[i]).unwrap_or(0)
    };
    out.primary = coats[main].clone();
    for (f, g) in groups.iter().enumerate() {
        if *g as usize != main {
            out.faces.set(f as u32, coats[*g as usize].clone());
        }
    }
    out.faces.base = topology(&mass.faces);
    copy.materials = (!out.is_empty()).then_some(out);
    copy.mass = Some(mass);
    copy.id = world.resource_mut::<ObjectIds>().next();
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{Change, apply_changes};
    use crate::materials::tests::{spawn_wall, test_app};
    use crate::materials::{MaterialId, SurfaceSlot};

    fn volume(m: &Mass) -> f32 {
        (0..m.faces.len())
            .map(|f| {
                let p: Vec<Vec3> = m.faces[f].iter().map(|&i| m.vertices[i as usize]).collect();
                (1..p.len() - 1)
                    .map(|i| p[0].dot(p[i].cross(p[i + 1])) / 6.0)
                    .sum::<f32>()
            })
            .sum()
    }

    #[test]
    fn a_wall_gives_way_to_its_copy_and_comes_back() {
        let mut app = test_app();
        let (wall, id) = spawn_wall(&mut app, Vec2::ZERO, Vec2::new(4.0, 0.0));
        let [a, b] = [1, 2].map(|i| SlotAssignment::new(MaterialId(i), Vec2::ONE));
        let mut slots = MaterialSlots::default();
        slots.set(SurfaceSlot::Primary, Some(a.clone()));
        slots.set(SurfaceSlot::Secondary, Some(b.clone()));
        app.world_mut().entity_mut(wall).insert(slots);
        app.update();
        app.update();
        let copy = plan(app.world_mut(), id).unwrap();
        let mass = copy.mass.clone().unwrap();
        let w = *app.world().get::<Wall>(wall).unwrap();
        assert_eq!(mass.faces.len(), 6);
        assert!(mass.sound() && mass.holes().is_empty());
        let expected = w.start.distance(w.end) * w.height * w.thickness;
        assert!((volume(&mass) - expected).abs() < 1e-3);
        // Its foot is on the wall's own.
        assert!((copy.transform.translation.y - w.elevation).abs() < 1e-5);
        // Outside and inside keep their materials.
        let slots = copy.materials.clone().unwrap();
        assert_eq!(slots.primary, Some(a));
        assert_eq!(slots.faces.of.len(), 1);
        assert_eq!(slots.faces.of[0].1, b);

        let there = |app: &mut App| replaced(app.world_mut().query::<&Mass>().iter(app.world()));
        let change = [Change::Create(vec![copy])];
        apply_changes(app.world_mut(), &change, true);
        assert!(there(&mut app).contains(&id));
        // One copy at a time.
        assert!(plan(app.world_mut(), id).is_err());
        apply_changes(app.world_mut(), &change, false);
        assert!(there(&mut app).is_empty());
    }

    #[test]
    fn a_copied_wall_meets_a_wall_joined_later() {
        let mut app = test_app();
        app.init_resource::<crate::walls::WallLines>()
            .init_resource::<crate::walls::WallRebuilds>()
            .insert_resource(crate::walls::WallAssets {
                pane: default(),
                material: default(),
                detail: default(),
            })
            .add_systems(
                PostUpdate,
                (crate::walls::rebuild_walls, follow_joints).chain(),
            );
        let (_, id) = spawn_wall(&mut app, Vec2::new(4.0, 0.0), Vec2::ZERO);
        app.update();
        let copy = plan(app.world_mut(), id).unwrap();
        let place = copy.transform;
        apply_changes(app.world_mut(), &[Change::Create(vec![copy])], true);
        app.update();
        // The corners of its foot at the end that is joined.
        let corners = |app: &mut App| {
            let mass = app
                .world_mut()
                .query::<&Mass>()
                .single(app.world())
                .unwrap();
            let mut c: Vec<Vec2> = mass
                .vertices
                .iter()
                .map(|&v| place.transform_point(v))
                .filter(|p| p.y < 0.1 && p.x < 2.0)
                .map(|p| p.xz())
                .collect();
            c.sort_by(|a, b| a.y.total_cmp(&b.y));
            assert!(mass.sound() && mass.faces.len() == 6);
            c
        };
        let square = [Vec2::new(0.0, -0.1), Vec2::new(0.0, 0.1)];
        let near = |c: &[Vec2], to: [Vec2; 2]| {
            c.len() == 2 && c.iter().zip(to).all(|(a, b)| a.distance(b) < 1e-3)
        };
        assert!(near(&corners(&mut app), square));
        let (other, _) = spawn_wall(&mut app, Vec2::ZERO, Vec2::new(4.0, 4.0));
        app.update();
        // Mitred along the line that halves the corner.
        let out = 0.1 / (22.5f32).to_radians().tan();
        let mitred = [Vec2::new(-out, -0.1), Vec2::new(out, 0.1)];
        let now = corners(&mut app);
        assert!(near(&now, mitred), "{now:?} {mitred:?}");
        app.world_mut().despawn(other);
        app.update();
        assert!(near(&corners(&mut app), square));
    }

    #[test]
    fn copies_of_a_copy_do_not_hold_the_original_back() {
        let of = |i| Mass {
            copy_of: Some(ObjectId(i)),
            ..default()
        };
        let snapshot = |i| ObjectSnapshot {
            mass: Some(of(i)),
            ..default()
        };
        let mut copies = [snapshot(1), snapshot(2)];
        rebind(&mut copies, &HashMap::from([(ObjectId(1), ObjectId(9))]));
        let held = copies.map(|s| s.mass.unwrap().copy_of);
        assert_eq!(held, [Some(ObjectId(9)), None]);
    }
}
