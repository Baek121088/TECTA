//! Pure mesh checks and clean-ups on plain vertex arrays, independent of
//! Bevy assets so they are unit-testable and shared by the validator and the
//! export optimizer.

#![allow(clippy::chunks_exact_to_as_chunks)]

use std::collections::HashMap;

use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;

/// Doubled-area threshold (m²) below which a triangle counts as degenerate.
const DEGENERATE_CROSS: f32 = 1e-9;
/// Position quantization (1/m) used to find edges shared between vertices
/// that were split for normals or UVs.
const POSITION_SCALE: f32 = 1.0e5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "Info",
            Self::Warning => "Warning",
            Self::Error => "Error",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    Unsupported,
    Empty,
    AttributeLength,
    BadIndices,
    NonFinite,
    Degenerate,
    MissingNormals,
    BadNormals,
    FlippedNormals,
    InconsistentWinding,
    InsideOut,
    NonManifold,
    MissingUvs,
    DuplicateVertices,
}

/// One kind of problem on a mesh, with how many elements it affects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finding {
    pub code: Code,
    pub severity: Severity,
    pub count: usize,
}

impl Finding {
    fn new(code: Code, severity: Severity, count: usize) -> Self {
        Self {
            code,
            severity,
            count,
        }
    }

    /// Plain-language description with the fix.
    pub fn message(&self) -> String {
        let n = self.count;
        match self.code {
            Code::Unsupported => "Mesh is not a triangle list; it is skipped by export".into(),
            Code::Empty => "Mesh has no vertices or triangles".into(),
            Code::AttributeLength => format!(
                "{n} vertex attribute(s) do not match the position count; they are dropped on export"
            ),
            Code::BadIndices => {
                "Index buffer is not a whole number of triangles or points past the vertices".into()
            }
            Code::NonFinite => format!("{n} vertex value(s) are NaN or infinite"),
            Code::Degenerate => format!(
                "{n} degenerate triangle(s) with zero area; weld and drop them in export optimization"
            ),
            Code::MissingNormals => "No normals; shading and export fall back to flat".into(),
            Code::BadNormals => format!("{n} normal(s) are zero-length, non-unit or non-finite"),
            Code::FlippedNormals => {
                format!("{n} triangle(s) have normals pointing against their winding")
            }
            Code::InconsistentWinding => {
                format!(
                    "{n} edge(s) are shared by triangles with opposite facing (flipped winding)"
                )
            }
            Code::InsideOut => "Closed mesh is inside out (negative volume); flip its faces".into(),
            Code::NonManifold => format!("{n} edge(s) are shared by more than two triangles"),
            Code::MissingUvs => "No UV coordinates; textures cannot map onto this mesh".into(),
            Code::DuplicateVertices => {
                format!("{n} duplicate vertice(s) can be welded in export optimization")
            }
        }
    }
}

/// Plain triangle-list vertex arrays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Option<Vec<[f32; 3]>>,
    pub uvs: Option<Vec<[f32; 2]>>,
    pub tangents: Option<Vec<[f32; 4]>>,
    pub colors: Option<Vec<[f32; 4]>>,
    pub indices: Vec<u32>,
}

impl RawMesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Reads a Bevy mesh as given, without the export's silent repairs, so
    /// mismatches can be reported. Returns the findings that stop further
    /// checks alongside `None`.
    pub fn read(mesh: &Mesh) -> Result<(Self, Vec<Finding>), Vec<Finding>> {
        if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
            return Err(vec![Finding::new(Code::Unsupported, Severity::Warning, 1)]);
        }
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            return Err(vec![Finding::new(Code::Empty, Severity::Error, 1)]);
        };
        if positions.is_empty() {
            return Err(vec![Finding::new(Code::Empty, Severity::Error, 1)]);
        }
        let n = positions.len();
        let mut findings = Vec::new();
        let mut mismatched = 0;
        let mut normals = None;
        let mut uvs = None;
        let mut tangents = None;
        let mut colors = None;
        if let Some(values) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
            match values {
                VertexAttributeValues::Float32x3(v) if v.len() == n => normals = Some(v.clone()),
                _ => mismatched += 1,
            }
        }
        if let Some(values) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            match values {
                VertexAttributeValues::Float32x2(v) if v.len() == n => uvs = Some(v.clone()),
                _ => mismatched += 1,
            }
        }
        if let Some(values) = mesh.attribute(Mesh::ATTRIBUTE_TANGENT) {
            match values {
                VertexAttributeValues::Float32x4(v) if v.len() == n => tangents = Some(v.clone()),
                _ => mismatched += 1,
            }
        }
        if let Some(values) = mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
            match values {
                VertexAttributeValues::Float32x4(v) if v.len() == n => colors = Some(v.clone()),
                _ => mismatched += 1,
            }
        }
        if mismatched > 0 {
            findings.push(Finding::new(
                Code::AttributeLength,
                Severity::Error,
                mismatched,
            ));
        }
        let indices: Vec<u32> = match mesh.indices() {
            Some(Indices::U16(i)) => i.iter().map(|&v| u32::from(v)).collect(),
            Some(Indices::U32(i)) => i.clone(),
            None => (0..n as u32).collect(),
        };
        if indices.is_empty() {
            return Err(vec![Finding::new(Code::Empty, Severity::Error, 1)]);
        }
        Ok((
            Self {
                positions: positions.clone(),
                normals,
                uvs,
                tangents,
                colors,
                indices,
            },
            findings,
        ))
    }

    fn position(&self, i: u32) -> Vec3 {
        Vec3::from_array(self.positions[i as usize])
    }

    /// Doubled area vector of a triangle, `None` when an index repeats or a
    /// corner is not finite.
    fn cross(&self, t: &[u32]) -> Option<Vec3> {
        if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
            return None;
        }
        let (a, b, c) = (
            self.position(t[0]),
            self.position(t[1]),
            self.position(t[2]),
        );
        let cross = (b - a).cross(c - a);
        cross.is_finite().then_some(cross)
    }

    /// Whether the triangle has real area.
    fn solid(&self, t: &[u32]) -> bool {
        self.cross(t)
            .is_some_and(|c| c.length() >= DEGENERATE_CROSS)
    }

    fn vertex_key(&self, i: usize) -> Vec<u32> {
        let mut key: Vec<u32> = Vec::with_capacity(16);
        let bits = |v: f32| (v + 0.0).to_bits(); // -0.0 and 0.0 are one value
        key.extend(self.positions[i].map(bits));
        if let Some(n) = &self.normals {
            key.extend(n[i].map(bits));
        }
        if let Some(u) = &self.uvs {
            key.extend(u[i].map(bits));
        }
        if let Some(t) = &self.tangents {
            key.extend(t[i].map(bits));
        }
        if let Some(c) = &self.colors {
            key.extend(c[i].map(bits));
        }
        key
    }
}

fn quantized(p: Vec3) -> [i64; 3] {
    [p.x, p.y, p.z].map(|v| (v * POSITION_SCALE).round() as i64)
}

/// Every check on a mesh's geometry and attributes.
pub fn check(mesh: &RawMesh) -> Vec<Finding> {
    let mut out = Vec::new();
    let count = mesh.positions.len() as u32;
    if !mesh.indices.len().is_multiple_of(3) || mesh.indices.iter().any(|&i| i >= count) {
        out.push(Finding::new(Code::BadIndices, Severity::Error, 1));
        return out;
    }
    let non_finite = mesh
        .positions
        .iter()
        .flatten()
        .chain(mesh.normals.iter().flatten().flatten())
        .chain(mesh.uvs.iter().flatten().flatten())
        .filter(|v| !v.is_finite())
        .count();
    if non_finite > 0 {
        out.push(Finding::new(Code::NonFinite, Severity::Error, non_finite));
    }

    let triangles: Vec<&[u32]> = mesh.indices.chunks_exact(3).collect();
    let degenerate = triangles.iter().filter(|t| !mesh.solid(t)).count();
    if degenerate > 0 {
        out.push(Finding::new(
            Code::Degenerate,
            Severity::Warning,
            degenerate,
        ));
    }

    match &mesh.normals {
        None => out.push(Finding::new(Code::MissingNormals, Severity::Warning, 1)),
        Some(normals) => {
            let bad = normals
                .iter()
                .filter(|n| {
                    let v = Vec3::from_array(**n);
                    !v.is_finite() || !(0.9..=1.1).contains(&v.length())
                })
                .count();
            if bad > 0 {
                out.push(Finding::new(Code::BadNormals, Severity::Warning, bad));
            }
            let flipped = triangles
                .iter()
                .filter(|t| {
                    let Some(face) = mesh.cross(t).filter(|c| c.length() >= DEGENERATE_CROSS)
                    else {
                        return false;
                    };
                    let sum: Vec3 = t
                        .iter()
                        .map(|&i| Vec3::from_array(normals[i as usize]))
                        .sum();
                    sum.is_finite() && sum.dot(face) < 0.0
                })
                .count();
            if flipped > 0 {
                out.push(Finding::new(
                    Code::FlippedNormals,
                    Severity::Warning,
                    flipped,
                ));
            }
        }
    }
    if mesh.uvs.is_none() {
        out.push(Finding::new(Code::MissingUvs, Severity::Warning, 1));
    }

    // Edge topology on positions, so vertices split for hard normals or UV
    // seams still share their edges.
    let mut canon: HashMap<[i64; 3], u32> = HashMap::new();
    let ids: Vec<u32> = (0..mesh.positions.len())
        .map(|i| {
            let next = canon.len() as u32;
            *canon
                .entry(quantized(mesh.position(i as u32)))
                .or_insert(next)
        })
        .collect();
    // (uses, uses running low-to-high id)
    let mut edges: HashMap<(u32, u32), (u32, u32)> = HashMap::new();
    let mut volume = 0.0_f64;
    for t in triangles.iter().filter(|t| mesh.solid(t)) {
        let c = [ids[t[0] as usize], ids[t[1] as usize], ids[t[2] as usize]];
        if c[0] == c[1] || c[1] == c[2] || c[0] == c[2] {
            continue;
        }
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            let entry = edges.entry((a.min(b), a.max(b))).or_default();
            entry.0 += 1;
            if a < b {
                entry.1 += 1;
            }
        }
        let (a, b, d) = (
            mesh.position(t[0]),
            mesh.position(t[1]),
            mesh.position(t[2]),
        );
        volume += f64::from(a.dot(b.cross(d))) / 6.0;
    }
    let non_manifold = edges.values().filter(|e| e.0 > 2).count();
    if non_manifold > 0 {
        out.push(Finding::new(
            Code::NonManifold,
            Severity::Warning,
            non_manifold,
        ));
    }
    let inconsistent = edges.values().filter(|e| e.0 == 2 && e.1 != 1).count();
    if inconsistent > 0 {
        out.push(Finding::new(
            Code::InconsistentWinding,
            Severity::Warning,
            inconsistent,
        ));
    }
    let closed = !edges.is_empty() && edges.values().all(|e| e.0 == 2);
    if closed && inconsistent == 0 && volume < -1e-9 {
        out.push(Finding::new(Code::InsideOut, Severity::Warning, 1));
    }

    let duplicates = duplicate_vertices(mesh);
    if duplicates > 0 {
        out.push(Finding::new(
            Code::DuplicateVertices,
            Severity::Info,
            duplicates,
        ));
    }
    out
}

/// Vertices identical in every attribute to an earlier one.
pub fn duplicate_vertices(mesh: &RawMesh) -> usize {
    let mut seen: HashMap<Vec<u32>, ()> = HashMap::new();
    (0..mesh.positions.len())
        .filter(|&i| seen.insert(mesh.vertex_key(i), ()).is_some())
        .count()
}

/// Merges vertices identical in every attribute. Returns how many went.
pub fn weld(mesh: &mut RawMesh) -> usize {
    let before = mesh.positions.len();
    let mut map: HashMap<Vec<u32>, u32> = HashMap::new();
    let mut remap = vec![0u32; before];
    let mut keep: Vec<usize> = Vec::new();
    for (i, slot) in remap.iter_mut().enumerate() {
        *slot = *map.entry(mesh.vertex_key(i)).or_insert_with(|| {
            keep.push(i);
            keep.len() as u32 - 1
        });
    }
    if keep.len() == before {
        return 0;
    }
    select_vertices(mesh, &keep);
    for i in &mut mesh.indices {
        *i = remap[*i as usize];
    }
    before - keep.len()
}

/// Removes triangles without area or with non-finite corners, then vertices
/// no triangle uses. Returns the triangles removed. Indices must be valid.
pub fn drop_degenerate(mesh: &mut RawMesh) -> usize {
    let before = mesh.triangle_count();
    let kept: Vec<u32> = mesh
        .indices
        .chunks_exact(3)
        .filter(|t| mesh.solid(t))
        .flatten()
        .copied()
        .collect();
    let removed = before - kept.len() / 3;
    mesh.indices = kept;
    if removed > 0 {
        compact(mesh);
    }
    removed
}

/// Drops vertices no index refers to.
fn compact(mesh: &mut RawMesh) {
    let mut remap = vec![u32::MAX; mesh.positions.len()];
    let mut keep: Vec<usize> = Vec::new();
    for i in &mut mesh.indices {
        let slot = &mut remap[*i as usize];
        if *slot == u32::MAX {
            *slot = keep.len() as u32;
            keep.push(*i as usize);
        }
        *i = *slot;
    }
    select_vertices(mesh, &keep);
}

fn select_vertices(mesh: &mut RawMesh, keep: &[usize]) {
    fn pick<T: Copy>(v: &mut Vec<T>, keep: &[usize]) {
        *v = keep.iter().map(|&i| v[i]).collect();
    }
    pick(&mut mesh.positions, keep);
    if let Some(v) = &mut mesh.normals {
        pick(v, keep);
    }
    if let Some(v) = &mut mesh.uvs {
        pick(v, keep);
    }
    if let Some(v) = &mut mesh.tangents {
        pick(v, keep);
    }
    if let Some(v) = &mut mesh.colors {
        pick(v, keep);
    }
}

/// Bakes a transform into the vertices. A mirroring transform flips the
/// winding so faces keep facing the same way.
pub fn transform(mesh: &mut RawMesh, t: &Transform) {
    let matrix = t.to_matrix();
    let linear = Mat3::from_mat4(matrix);
    let det = linear.determinant();
    let normal_matrix = if det.abs() > f32::EPSILON {
        linear.inverse().transpose()
    } else {
        linear
    };
    for p in &mut mesh.positions {
        *p = matrix.transform_point3(Vec3::from_array(*p)).to_array();
    }
    if let Some(normals) = &mut mesh.normals {
        for n in normals {
            *n = (normal_matrix * Vec3::from_array(*n))
                .normalize_or_zero()
                .to_array();
        }
    }
    if let Some(tangents) = &mut mesh.tangents {
        for t in tangents {
            let v = (linear * Vec3::new(t[0], t[1], t[2])).normalize_or_zero();
            *t = [v.x, v.y, v.z, if det < 0.0 { -t[3] } else { t[3] }];
        }
    }
    if det < 0.0 {
        for tri in mesh.indices.chunks_exact_mut(3) {
            tri.swap(1, 2);
        }
    }
}

/// Appends `other` to `mesh`; both must have the same attributes.
pub fn append(mesh: &mut RawMesh, other: &RawMesh) {
    let base = mesh.positions.len() as u32;
    mesh.positions.extend_from_slice(&other.positions);
    if let (Some(a), Some(b)) = (&mut mesh.normals, &other.normals) {
        a.extend_from_slice(b);
    }
    if let (Some(a), Some(b)) = (&mut mesh.uvs, &other.uvs) {
        a.extend_from_slice(b);
    }
    if let (Some(a), Some(b)) = (&mut mesh.tangents, &other.tangents) {
        a.extend_from_slice(b);
    }
    if let (Some(a), Some(b)) = (&mut mesh.colors, &other.colors) {
        a.extend_from_slice(b);
    }
    mesh.indices.extend(other.indices.iter().map(|i| i + base));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unit cube, one vertex per corner per face (24 vertices), outward.
    fn cube() -> RawMesh {
        let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
            ([0., 0., 1.], [1., 0., 0.], [0., 1., 0.]),
            ([0., 0., -1.], [0., 1., 0.], [1., 0., 0.]),
            ([1., 0., 0.], [0., 1., 0.], [0., 0., 1.]),
            ([-1., 0., 0.], [0., 0., 1.], [0., 1., 0.]),
            ([0., 1., 0.], [0., 0., 1.], [1., 0., 0.]),
            ([0., -1., 0.], [1., 0., 0.], [0., 0., 1.]),
        ];
        let mut m = RawMesh {
            normals: Some(vec![]),
            uvs: Some(vec![]),
            ..default()
        };
        for (n, u, v) in faces {
            let (n, u, v) = (Vec3::from(n), Vec3::from(u), Vec3::from(v));
            let base = m.positions.len() as u32;
            for (a, b) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
                let p = n * 0.5 + u * 0.5 * a + v * 0.5 * b;
                m.positions.push(p.to_array());
                m.normals.as_mut().unwrap().push(n.to_array());
                m.uvs.as_mut().unwrap().push([a * 0.5 + 0.5, b * 0.5 + 0.5]);
            }
            m.indices
                .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        m
    }

    fn has(findings: &[Finding], code: Code) -> bool {
        findings.iter().any(|f| f.code == code)
    }

    #[test]
    fn clean_cube_has_no_problems() {
        // Faces were built so winding follows the normal; verify the fixture.
        let findings = check(&cube());
        assert!(
            findings.iter().all(|f| f.severity == Severity::Info),
            "{findings:?}"
        );
    }

    #[test]
    fn detects_flipped_winding_and_inside_out() {
        let mut m = cube();
        for t in m.indices.chunks_exact_mut(3) {
            t.swap(1, 2);
        }
        let f = check(&m);
        assert!(has(&f, Code::FlippedNormals));
        assert!(has(&f, Code::InsideOut));
    }

    #[test]
    fn detects_one_flipped_face_as_inconsistent_winding() {
        let mut m = cube();
        for t in m.indices.chunks_exact_mut(3).take(2) {
            t.swap(1, 2);
        }
        let f = check(&m);
        assert!(has(&f, Code::InconsistentWinding));
        assert!(has(&f, Code::FlippedNormals));
    }

    #[test]
    fn detects_degenerate_and_non_finite() {
        let mut m = cube();
        m.indices.extend([0, 0, 1]);
        m.positions.push([f32::NAN, 0.0, 0.0]);
        m.normals.as_mut().unwrap().push([0.0, 1.0, 0.0]);
        m.uvs.as_mut().unwrap().push([0.0, 0.0]);
        let n = m.positions.len() as u32 - 1;
        m.indices.extend([n, 0, 1]);
        let f = check(&m);
        assert!(has(&f, Code::NonFinite));
        let d = f.iter().find(|f| f.code == Code::Degenerate).unwrap();
        assert_eq!(d.count, 2);
    }

    #[test]
    fn detects_missing_attributes_and_bad_normals() {
        let mut m = cube();
        m.uvs = None;
        m.normals.as_mut().unwrap()[3] = [0.0; 3];
        let f = check(&m);
        assert!(has(&f, Code::MissingUvs));
        assert!(has(&f, Code::BadNormals));
        m.normals = None;
        assert!(has(&check(&m), Code::MissingNormals));
    }

    #[test]
    fn detects_non_manifold_edge() {
        // Three triangles sharing one edge.
        let m = RawMesh {
            positions: vec![
                [0., 0., 0.],
                [1., 0., 0.],
                [0., 1., 0.],
                [0., -1., 0.],
                [0., 0., 1.],
            ],
            indices: vec![0, 1, 2, 0, 3, 1, 0, 1, 4],
            ..default()
        };
        assert!(has(&check(&m), Code::NonManifold));
    }

    #[test]
    fn bad_indices_stop_the_checks() {
        let mut m = cube();
        m.indices[0] = 999;
        let f = check(&m);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].code, Code::BadIndices);
    }

    #[test]
    fn weld_merges_identical_vertices_and_keeps_triangles() {
        let mut m = RawMesh {
            positions: vec![
                [0., 0., 0.],
                [1., 0., 0.],
                [0., 1., 0.],
                [0., 0., 0.],
                [0., 1., 0.],
                [-1., 0., 0.],
            ],
            indices: vec![0, 1, 2, 3, 4, 5],
            ..default()
        };
        assert_eq!(duplicate_vertices(&m), 2);
        assert_eq!(weld(&mut m), 2);
        assert_eq!(m.positions.len(), 4);
        assert_eq!(m.triangle_count(), 2);
        assert_eq!(weld(&mut m), 0);
    }

    #[test]
    fn weld_keeps_vertices_that_differ_in_uv() {
        let mut m = cube();
        let before = m.positions.len();
        assert_eq!(weld(&mut m), 0);
        assert_eq!(m.positions.len(), before);
    }

    #[test]
    fn drop_degenerate_removes_triangles_and_orphan_vertices() {
        let mut m = RawMesh {
            positions: vec![
                [0., 0., 0.],
                [1., 0., 0.],
                [0., 1., 0.],
                [5., 5., 5.],
                [5., 5., 5.],
            ],
            indices: vec![0, 1, 2, 3, 4, 3, 0, 1, 1],
            ..default()
        };
        assert_eq!(drop_degenerate(&mut m), 2);
        assert_eq!(m.positions.len(), 3);
        assert_eq!(m.indices, vec![0, 1, 2]);
    }

    #[test]
    fn mirroring_transform_flips_winding() {
        let mut m = cube();
        transform(&mut m, &Transform::from_scale(Vec3::new(-1.0, 1.0, 1.0)));
        let f = check(&m);
        assert!(!has(&f, Code::FlippedNormals), "{f:?}");
        assert!(!has(&f, Code::InsideOut));
    }

    #[test]
    fn append_offsets_indices() {
        let mut a = cube();
        let b = cube();
        append(&mut a, &b);
        assert_eq!(a.positions.len(), 48);
        assert_eq!(a.triangle_count(), 24);
        assert_eq!(*a.indices.last().unwrap(), 47);
    }

    #[test]
    fn reads_a_bevy_mesh() {
        let mesh: Mesh = Cuboid::new(1.0, 1.0, 1.0).into();
        let (raw, findings) = RawMesh::read(&mesh).unwrap();
        assert!(findings.is_empty());
        assert!(
            check(&raw).iter().all(|f| f.severity == Severity::Info),
            "{:?}",
            check(&raw)
        );
    }
}
