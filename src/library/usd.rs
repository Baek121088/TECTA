//! Static, single-layer USDA import. Keep file coordinates and declare their
//! units and axis on Model: the library root applies both exactly once.
#[path = "usd/mesh.rs"]
mod mesh;
#[path = "usd/syntax.rs"]
mod syntax;
#[cfg(test)]
#[path = "usd/tests.rs"]
mod tests;

use super::{ImportedMaterial, Importer, Model, Read, dependency, pack_metallic_roughness};
use bevy::prelude::*;
use std::{collections::HashMap, fs, path::Path};
use syntax::{Fields, Prim, Value, atom, list, number, tuple};

pub(super) struct UsdImporter;
const USDC: &str = "USDC binary crates are unsupported. Export a flattened text USDA file.";
const USDZ: &str = "USDZ packages are unsupported. Extract and flatten the stage to text USDA.";

impl Importer for UsdImporter {
    fn extensions(&self) -> &'static [&'static str] {
        &["usd", "usda", "usdc", "usdz"]
    }

    fn load(&self, path: &Path) -> Read<Model> {
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if ext.eq_ignore_ascii_case("usdc") {
            return Err(USDC.into());
        }
        if ext.eq_ignore_ascii_case("usdz") {
            return Err(USDZ.into());
        }
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        if bytes.starts_with(b"PXR-USDC") {
            return Err(USDC.into());
        }
        if bytes.starts_with(b"PK\x03\x04") {
            return Err(USDZ.into());
        }
        let source = std::str::from_utf8(&bytes).map_err(|_| "Expected UTF-8 USDA text")?;
        stage(path, source).map_err(|e| format!("USDA: {e}"))
    }
}

fn op(name: &str, raw: Value<'_>) -> Read<Mat4> {
    let kind = name.split(':').nth(1).ok_or("Malformed xformOp name")?;
    Ok(match kind {
        // USD row-vector storage transposes directly into Bevy's column arrays.
        "transform" => Mat4::from_cols_array_2d(&syntax::matrix(raw)?),
        "translate" => Mat4::from_translation(tuple(raw)?.into()),
        "scale" => Mat4::from_scale(tuple(raw)?.into()),
        "orient" => {
            let [w, x, y, z] = tuple(raw)?;
            let q = Quat::from_xyzw(x, y, z, w);
            if q.length_squared() < 1e-12 {
                return Err("Invalid orientation quaternion".into());
            }
            Mat4::from_quat(q.normalize())
        }
        "rotateXYZ" | "rotateXZY" | "rotateYXZ" | "rotateYZX" | "rotateZXY" | "rotateZYX"
        | "rotateX" | "rotateY" | "rotateZ" => {
            let angles = if kind.len() == 7 {
                [number(raw)?; 3]
            } else {
                tuple(raw)?
            };
            let mut rotation = Mat4::IDENTITY;
            for axis in kind[6..].bytes() {
                let i = (axis - b'X') as usize;
                rotation =
                    Mat4::from_axis_angle([Vec3::X, Vec3::Y, Vec3::Z][i], angles[i].to_radians())
                        * rotation;
            }
            rotation
        }
        _ => return Err(format!("Unsupported transform operation {name}")),
    })
}

fn transform(fields: &Fields<'_>) -> Read<(Transform, bool)> {
    let mut m = Mat4::IDENTITY;
    let mut reset = false;
    if let Some(order) = fields.get("xformOpOrder") {
        for token in list(order, atom)? {
            if token == "!resetXformStack!" {
                m = Mat4::IDENTITY;
                reset = true;
                continue;
            }
            let name = token.strip_prefix("!invert!").unwrap_or(token);
            let matrix = op(name, fields.require(name)?)?;
            if !matrix.is_finite() || matrix.determinant() == 0. {
                return Err(format!("Singular or non-finite {name}"));
            }
            m *= if name == token {
                matrix
            } else {
                matrix.inverse()
            };
        }
    }
    if !m.is_finite() || !m.determinant().is_finite() || m.determinant() == 0. {
        return Err("Invalid transform matrix".into());
    }
    let t = Transform::from_matrix(m);
    if !t.to_matrix().is_finite() || !m.abs_diff_eq(t.to_matrix(), 0.0001) {
        return Err("Sheared or projective transforms are unsupported".into());
    }
    Ok((t, reset))
}

type Paths<'a> = HashMap<&'a str, &'a Prim<'a>>;

fn connection<'a>(fields: &Fields<'a>, key: &str, paths: &Paths<'a>) -> Read<Option<&'a Prim<'a>>> {
    let Some(link) = fields.text(key)? else {
        return Ok(None);
    };
    let (path, _) = link
        .split_once('.')
        .ok_or_else(|| format!("Invalid connection {link}"))?;
    paths
        .get(path)
        .copied()
        .map(Some)
        .ok_or_else(|| format!("Missing shader {path}"))
}

fn material(
    path: &Path,
    prim: &Prim<'_>,
    paths: &Paths<'_>,
    model: &mut Model,
) -> Read<ImportedMaterial> {
    let Some(shader) = connection(&prim.fields, "outputs:surface.connect", paths)? else {
        model
            .warnings
            .push(format!("{} has no universal surface shader", prim.path));
        return Ok(default());
    };
    let f = &shader.fields;
    if f.text("info:id")? != Some("UsdPreviewSurface") {
        model
            .warnings
            .push(format!("{} is not a UsdPreviewSurface shader", shader.path));
        return Ok(default());
    }
    let scalar = |key, fallback| -> Read<f32> {
        Ok(f.get(key)
            .map(number)
            .transpose()?
            .unwrap_or(fallback)
            .clamp(0., 1.))
    };
    let mut texture = |key: &str, srgb: bool| -> Read<Option<usize>> {
        let Some(tex) = connection(f, key, paths)? else {
            return Ok(None);
        };
        if tex.fields.text("info:id")? != Some("UsdUVTexture") {
            model.warnings.push(format!(
                "Unsupported shader input {} on {}",
                key, shader.path
            ));
            return Ok(None);
        }
        let file = atom(tex.fields.require("inputs:file")?)?;
        let ext = Path::new(file)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let srgb = match tex.fields.text("inputs:sourceColorSpace")? {
            Some("sRGB") => true,
            Some("raw") => false,
            _ => srgb,
        };
        match dependency(path, file).and_then(|data| model.texture(&data, ext, srgb)) {
            Ok(index) => Ok(Some(index)),
            Err(e) => {
                model
                    .warnings
                    .push(format!("Missing or invalid USD texture {file}: {e}"));
                Ok(None)
            }
        }
    };
    let base_color = texture("inputs:diffuseColor.connect", true)?;
    let normal = texture("inputs:normal.connect", false)?;
    let emissive = texture("inputs:emissiveColor.connect", true)?;
    let occlusion = texture("inputs:occlusion.connect", false)?;
    let rough = texture("inputs:roughness.connect", false)?;
    let metal = texture("inputs:metallic.connect", false)?;
    let metallic_roughness = pack_metallic_roughness(
        rough.map(|i| &model.images[i]),
        metal.map(|i| &model.images[i]),
    )
    .map(|img| {
        model.images.push(img);
        model.images.len() - 1
    });
    let [r, g, b] = if base_color.is_some() {
        [1.; 3]
    } else {
        f.get("inputs:diffuseColor")
            .map(tuple)
            .transpose()?
            .unwrap_or([0.18; 3])
    };
    let emission = if emissive.is_some() {
        [1.; 3]
    } else {
        f.get("inputs:emissiveColor")
            .map(tuple)
            .transpose()?
            .unwrap_or([0.; 3])
    };
    let alpha = scalar("inputs:opacity", 1.)?;
    let cutoff = scalar("inputs:opacityThreshold", 0.)?;
    let alpha_mode = if cutoff > 0. {
        AlphaMode::Mask(cutoff)
    } else if alpha < 1. || f.get("inputs:opacity.connect").is_some() {
        AlphaMode::Blend
    } else {
        AlphaMode::Opaque
    };
    Ok(ImportedMaterial {
        builtin: None,
        material: StandardMaterial {
            base_color: Color::linear_rgba(r, g, b, alpha),
            emissive: LinearRgba::from_f32_array_no_alpha(emission),
            metallic: if metal.is_some() {
                1.
            } else {
                scalar("inputs:metallic", 0.)?
            },
            perceptual_roughness: if rough.is_some() {
                1.
            } else {
                scalar("inputs:roughness", 0.5)?
            },
            alpha_mode,
            ..default()
        },
        base_color,
        normal,
        emissive,
        occlusion,
        metallic_roughness,
    })
}

fn stage(path: &Path, source: &str) -> Read<Model> {
    let tokens = syntax::lex(source)?;
    let (meta, prims) = syntax::parse(&tokens)?;
    let scale = meta
        .get("metersPerUnit")
        .map(number)
        .transpose()?
        .unwrap_or(0.01);
    if scale <= 0. {
        return Err("metersPerUnit must be positive".into());
    }
    let z_up = match meta.text("upAxis")? {
        Some("Z") => true,
        Some("Y") | None => false,
        _ => return Err("Expected Y or Z upAxis".into()),
    };
    let mut model = Model {
        unit_scale: Some(scale),
        z_up: Some(z_up),
        ..default()
    };
    let mut paths = HashMap::new();
    for prim in &prims {
        if paths.insert(prim.path.as_str(), prim).is_some() {
            return Err(format!("Duplicate USD prim {}", prim.path));
        }
    }
    let mut materials = HashMap::new();
    let mut nodes = vec![None; prims.len()];
    let mut bindings = vec![None; prims.len()];
    let mut references = Vec::new();
    let mut subsets: HashMap<usize, Vec<&Prim>> = HashMap::new();
    for p in &prims {
        if p.kind == "GeomSubset"
            && let Some(parent) = p.parent
        {
            subsets.entry(parent).or_default().push(p);
        }
    }
    for (index, prim) in prims.iter().enumerate() {
        if matches!(
            prim.kind,
            "Shader" | "Material" | "GeomSubset" | "NodeGraph"
        ) {
            continue;
        }
        if prim.meta.text("active")? == Some("false")
            || prim.parent.is_some_and(|p| nodes[p].is_none())
        {
            continue;
        }
        let fields = &prim.fields;
        if fields.has_suffix(".timeSamples") {
            model.warnings.push(format!(
                "{}: using static defaults, ignoring animation",
                prim.path
            ));
        }
        let (local, reset) = transform(fields).map_err(|e| format!("{}: {e}", prim.path))?;
        let parent = if reset {
            None
        } else {
            prim.parent.and_then(|p| nodes[p])
        };
        let name = prim.path.rsplit('/').next().unwrap_or_default();
        let node = model.node(name.into(), parent, local, None);
        nodes[index] = Some(node);
        if let Some(target) = prim.meta.text("references")? {
            if !fields.transforms_only()
                || prims
                    .get(index + 1)
                    .is_some_and(|child| child.parent == Some(index))
            {
                return Err(format!(
                    "{}: flatten references with local overrides before importing",
                    prim.path
                ));
            }
            references.push((node, target, fields.get("xformOpOrder").is_some()));
            continue;
        }
        let binding = fields
            .text("material:binding")?
            .or_else(|| prim.parent.and_then(|p| bindings[p]));
        bindings[index] = binding;
        if prim.kind != "Mesh" {
            if !matches!(prim.kind, "" | "Xform" | "Scope") {
                model.warnings.push(format!(
                    "{}: imported {} as a transform only",
                    prim.path, prim.kind
                ));
            }
            continue;
        }
        let double = fields.text("doubleSided")? == Some("true");
        let mut resolve = |key| -> Read<usize> {
            if let Some(i) = materials.get(&(key, double)) {
                return Ok(*i);
            }
            let mut mat = match key {
                Some(target) => {
                    let p = paths
                        .get(target)
                        .filter(|p| p.kind == "Material")
                        .ok_or_else(|| format!("Missing material {target}"))?;
                    material(path, p, &paths, &mut model)?
                }
                None => default(),
            };
            if double {
                mat.material.double_sided = true;
                mat.material.cull_mode = None;
            }
            let i = model.materials.len();
            model.materials.push(mat);
            materials.insert((key, double), i);
            Ok(i)
        };
        let parts = mesh::parts(
            fields,
            subsets.get(&index).map_or(&[], Vec::as_slice),
            binding,
            &mut resolve,
        )
        .map_err(|e| format!("{}: {e}", prim.path))?;
        let multiple = parts.len() > 1;
        for part in parts {
            let i = model.parts.len();
            if multiple {
                model.node(
                    format!("{name} part {}", part.material),
                    Some(node),
                    default(),
                    Some(i),
                );
            } else {
                model.nodes[node].part = Some(i);
            }
            model.parts.push(part);
        }
    }
    if !references.is_empty() {
        let targets: HashMap<_, _> = prims
            .iter()
            .zip(nodes)
            .filter_map(|(p, n)| Some((p.path.as_str(), n?)))
            .collect();
        expand_references(&mut model, &references, &targets)?;
    }
    Ok(model)
}

/// Resolve simple local references after all targets exist. Only copy node
/// transforms and indices: all instances share the prototype's mesh parts.
fn expand_references(
    model: &mut Model,
    references: &[(usize, &str, bool)],
    targets: &HashMap<&str, usize>,
) -> Read<()> {
    let mut children = vec![Vec::new(); model.nodes.len()];
    for (i, node) in model.nodes.iter().enumerate() {
        if let Some(parent) = node.parent {
            children[parent].push(i);
        }
    }
    let aliases: std::collections::HashSet<_> = references.iter().map(|r| r.0).collect();
    let mut expanded = 0;
    for &(alias, path, has_transform) in references {
        let &root = targets
            .get(path)
            .ok_or_else(|| format!("Missing reference {path}"))?;
        if !has_transform {
            model.nodes[alias].transform = model.nodes[root].transform;
        }
        model.nodes[alias].part = model.nodes[root].part;
        let mut stack = vec![(root, alias)];
        while let Some((original, copy)) = stack.pop() {
            if aliases.contains(&original) {
                return Err(format!(
                    "Nested or cyclic reference at {path}. Flatten the stage before importing."
                ));
            }
            for &child in &children[original] {
                expanded += 1;
                // Prevent tiny input layers from expanding to unbounded scene trees.
                if expanded > 1_000_000 {
                    return Err("Too many expanded USD instance nodes".into());
                }
                let n = &model.nodes[child];
                let id = model.node(n.name.clone(), Some(copy), n.transform, n.part);
                stack.push((child, id));
            }
        }
    }
    Ok(())
}
