//! USD corners can reference positions, normals and UVs independently.
//! Expand each face once, keeping split normals and seams through triangulation.
use super::super::{MeshData, Part, triangulate, validate};
use super::{Fields, Prim, Read, Value, atom, list, tuple};
use bevy::prelude::*;
use std::collections::BTreeMap;

fn indices(raw: Value<'_>) -> Read<Vec<usize>> {
    list(raw, |v| {
        atom(v)?
            .parse()
            .map_err(|_| "Invalid non-negative USD index or count".into())
    })
}

struct Attribute<const N: usize> {
    values: Vec<[f32; N]>,
    indices: Option<Vec<usize>>,
    mode: Mode,
}

enum Mode {
    Constant,
    Face,
    Vertex,
    Corner,
}

impl<const N: usize> Attribute<N> {
    fn read(
        fields: &Fields<'_>,
        name: &str,
        vertices: usize,
        faces: usize,
        corners: usize,
    ) -> Read<Option<Self>> {
        let Some(data) = fields.get(name) else {
            return Ok(None);
        };
        let values = list(data, tuple)?;
        let indices = fields
            .get(&format!("{name}:indices"))
            .map(indices)
            .transpose()?;
        let count = indices.as_ref().map_or(values.len(), Vec::len);
        let (mode, expected) = match fields.interpolation.get(name).copied() {
            Some("constant") => (Mode::Constant, 1),
            Some("uniform") => (Mode::Face, faces),
            Some("vertex" | "varying") => (Mode::Vertex, vertices),
            Some("faceVarying") => (Mode::Corner, corners),
            Some(other) => return Err(format!("Unsupported {name} interpolation {other}")),
            None if count == 1 => (Mode::Constant, 1),
            None if count == vertices => (Mode::Vertex, vertices),
            None => (Mode::Corner, corners),
        };
        if count != expected
            || indices
                .as_ref()
                .is_some_and(|v| v.iter().any(|&i| i >= values.len()))
        {
            return Err(format!("Invalid {name} count or index"));
        }
        Ok(Some(Self {
            values,
            indices,
            mode,
        }))
    }

    fn sample(&self, face: usize, vertex: usize, corner: usize) -> [f32; N] {
        let i = match self.mode {
            Mode::Constant => 0,
            Mode::Face => face,
            Mode::Vertex => vertex,
            Mode::Corner => corner,
        };
        self.values[self.indices.as_ref().map_or(i, |ids| ids[i])]
    }
}

pub(super) fn parts<'a>(
    fields: &Fields<'a>,
    subsets: &[&Prim<'a>],
    binding: Option<&'a str>,
    resolve: &mut impl FnMut(Option<&'a str>) -> Read<usize>,
) -> Read<Vec<Part>> {
    let points = list(fields.require("points")?, |v| tuple::<3>(v).map(Vec3::from))?;
    let counts = indices(fields.require("faceVertexCounts")?)?;
    let ids = indices(fields.require("faceVertexIndices")?)?;
    if counts.is_empty()
        || counts.iter().any(|n| !(3..=4096).contains(n))
        || counts.iter().sum::<usize>() != ids.len()
        || ids.iter().any(|&i| i >= points.len())
    {
        return Err("Invalid faceVertexCounts or faceVertexIndices".into());
    }
    let normal_name = if fields.get("primvars:normals").is_some() {
        "primvars:normals"
    } else {
        "normals"
    };
    let normals = Attribute::<3>::read(fields, normal_name, points.len(), counts.len(), ids.len())?;
    let uv_name = if fields.get("primvars:st").is_some() {
        "primvars:st"
    } else {
        "primvars:uv"
    };
    let uv = Attribute::<2>::read(fields, uv_name, points.len(), counts.len(), ids.len())?;
    let reverse = match fields.text("orientation")? {
        Some("leftHanded") => true,
        None | Some("rightHanded") => false,
        _ => return Err("Invalid mesh orientation".into()),
    };
    let mut holes = vec![false; counts.len()];
    if let Some(raw) = fields.get("holeIndices") {
        for i in indices(raw)? {
            *holes.get_mut(i).ok_or("Invalid hole index")? = true;
        }
    }
    let mut overrides = vec![None; counts.len()];
    for subset in subsets {
        let Some(key) = subset.fields.text("material:binding")? else {
            continue;
        };
        if subset
            .fields
            .text("elementType")?
            .is_some_and(|ty| ty != "face")
        {
            return Err("Only face material subsets are supported".into());
        }
        for face in indices(subset.fields.require("indices")?)? {
            if overrides
                .get_mut(face)
                .ok_or("Invalid subset face index")?
                .replace(key)
                .is_some()
            {
                return Err("Overlapping material subsets".into());
            }
        }
    }
    let mut groups = BTreeMap::<usize, MeshData>::new();
    let mut start = 0;
    for (face, &n) in counts.iter().enumerate() {
        let first = start;
        start += n;
        if holes[face] {
            continue;
        }
        let corners = &ids[first..start];
        let data = groups
            .entry(resolve(overrides[face].or(binding))?)
            .or_default();
        let base = u32::try_from(data.positions.len()).map_err(|_| "Mesh too large")?;
        let origin = points[corners[0]];
        let mut normal = corners
            .windows(2)
            .map(|w| (points[w[0]] - origin).cross(points[w[1]] - origin))
            .sum::<Vec3>()
            .try_normalize()
            .ok_or_else(|| format!("Degenerate face {face}"))?;
        if reverse {
            normal = -normal;
        }
        let u = normal.any_orthonormal_vector();
        let v = normal.cross(u);
        let mut plane = Vec::with_capacity(n);
        for (i, &index) in corners.iter().enumerate() {
            let p = points[index];
            if n > 3 {
                plane.push(Vec2::new((p - origin).dot(u), (p - origin).dot(v)));
            }
            let normal = match &normals {
                Some(attr) => Vec3::from(attr.sample(face, index, first + i))
                    .try_normalize()
                    .ok_or("Invalid zero normal")?,
                None => normal,
            };
            let st = uv.as_ref().map_or([0.; 2], |attr| {
                let [s, t] = attr.sample(face, index, first + i);
                [s, 1. - t]
            });
            data.positions.push(p.to_array());
            data.normals.push(normal.to_array());
            data.uvs.push(st);
        }
        let mut emit = |[a, b, c]: [usize; 3]| {
            let triangle = if reverse { [a, c, b] } else { [a, b, c] };
            data.indices.extend(triangle.map(|i| base + i as u32));
        };
        if n == 3 {
            emit([0, 1, 2]);
        } else {
            let triangles = triangulate(&plane);
            if triangles.len() != n - 2 {
                return Err(format!("Invalid polygon on face {face}"));
            }
            for tri in triangles {
                emit(tri);
            }
        }
    }
    groups
        .into_iter()
        .map(|(material, mut mesh)| {
            validate(&mut mesh)?;
            Ok(Part {
                mesh,
                material,
                tangents: None,
            })
        })
        .collect()
}
