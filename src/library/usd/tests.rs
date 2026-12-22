use super::super::load;
use super::*;
use crate::library::Meta;

const ATRIUM: &str = include_str!("../../../tests/fixtures/atrium.usda");
const TRI: &str = r#"#usda 1.0
def Mesh "Tile" {
    int[] faceVertexCounts = [3]
    int[] faceVertexIndices = [0, 1, 2]
    point3f[] points = [(0,0,0), (1,0,0), (0,1,0)]
}
"#;

fn read(s: &str) -> Read<Model> {
    stage(Path::new("scene.usda"), s)
}

#[test]
fn openusd_reference_coordinates_uvs_and_binding() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/atrium.usda");
    let m = load(&path).unwrap();
    assert!(m.warnings.is_empty());
    assert_eq!(m.nodes[0].name, "Atrium");
    assert_eq!(m.nodes[1].name, "Panel");
    assert_eq!(m.nodes[1].parent, Some(0));
    let part = &m.parts[m.nodes[1].part.unwrap()];
    let mesh = &part.mesh;
    assert_eq!(mesh.indices.len(), 6);
    assert_eq!(mesh.normals, vec![[0., 0., 1.]; 6]);
    assert_eq!(
        mesh.uvs,
        [[0., 1.], [1., 1.], [1., 0.], [0.2, 0.7], [1., 0.], [0., 0.]]
    );
    let world = m.nodes[0].transform.to_matrix() * m.nodes[1].transform.to_matrix();
    let corner = world.transform_point3(mesh.positions[2].into());
    // Compared to UsdGeom.XformCache.GetLocalToWorldTransform on this file.
    assert!(corner.abs_diff_eq(Vec3::new(50., 310., 320.), 1e-4));
    let mut meta = Meta::new(path);
    meta.apply_detected(m.unit_scale, m.z_up);
    assert!(
        meta.transform(Vec3::ZERO)
            .transform_point(corner)
            .abs_diff_eq(Vec3::new(0.5, 3.2, -3.1), 1e-5)
    );
    let mat = &m.materials[part.material].material;
    assert_eq!(mat.base_color, Color::linear_rgba(0.75, 0.45, 0.12, 0.8));
    assert_eq!(mat.emissive.red, 0.03);
    assert_eq!(mat.alpha_mode, AlphaMode::Blend);
    assert_eq!(mat.metallic, 0.9);
    assert_eq!(mat.perceptual_roughness, 0.26);
    assert!(mat.double_sided && mat.cull_mode.is_none());
}

#[test]
fn concave_left_handed_face_triangulates_with_matching_generated_normals() {
    let m = read(
        r#"#usda 1.0
    # A concave pentagon
    def Mesh "Floor" {
        point3f[] points = [(0,0,0), (2,0,0), (2,2,0), (1,1,0), (0,2,0)]
        int[] faceVertexCounts = [5]
        int[] faceVertexIndices = [0,1,2,3,4]
        uniform token orientation = "leftHanded"
    }"#,
    )
    .unwrap();
    assert_eq!((m.unit_scale, m.z_up), (Some(0.01), Some(false)));
    let mesh = &m.parts[0].mesh;
    assert_eq!(mesh.indices.len(), 9);
    assert!(mesh.normals.iter().all(|&n| n == [0., 0., -1.]));
    let mut area = 0.;
    for tri in mesh.indices.as_chunks::<3>().0 {
        let [a, b, c] = tri.map(|i| Vec3::from(mesh.positions[i as usize]));
        let z = (b - a).cross(c - a).z;
        assert!(z < 0.);
        area -= z * 0.5;
    }
    assert_eq!(area, 3.);
}

#[test]
fn pivot_quaternion_reset_stack_and_finite_transforms() {
    let m = read(
        r#"#usda 1.0
    (metersPerUnit = 1)
    def Xform "Parent" {
        def Xform "Leaf" {
            double3 xformOp:translate:pivot = (1,0,0)
            quatf xformOp:orient = (0,0,0,1)
            uniform token[] xformOpOrder = [
                "!resetXformStack!", "xformOp:translate:pivot",
                "xformOp:orient", "!invert!xformOp:translate:pivot"
            ]
        }
    }"#,
    )
    .unwrap();
    assert_eq!(m.nodes[1].parent, None);
    assert_eq!(m.nodes[1].transform.transform_point(Vec3::X * 3.), -Vec3::X);
    assert_eq!(m.unit_scale, Some(1.));
}

#[test]
fn subsets_override_inherited_bindings_and_holes_remove_faces() {
    let source = ATRIUM.replace(
        "uniform bool doubleSided = true",
        r#"
        def GeomSubset "Coating" {
            uniform token elementType = "face"
            int[] indices = [1]
            rel material:binding = </Paint>
        }"#,
    );
    let source = format!(
        r#"{source}
        def Material "Paint" {{
            token outputs:surface.connect = </Paint/Surface.outputs:surface>
            def Shader "Surface" {{
                uniform token info:id = "UsdPreviewSurface"
                float inputs:roughness = 0.8
                token outputs:surface
            }}
        }}"#
    );
    let m = read(&source).unwrap();
    assert_eq!(m.parts.len(), 2);
    assert!(m.parts.iter().all(|p| p.mesh.indices.len() == 3));
    assert_eq!(
        m.materials[m.parts[1].material]
            .material
            .perceptual_roughness,
        0.8
    );
    assert_eq!(
        m.nodes
            .iter()
            .filter(|n| n.part.is_some() && n.parent == Some(1))
            .count(),
        2
    );
    let hole = source.replace(
        "int[] faceVertexCounts",
        "int[] holeIndices = [1]\nint[] faceVertexCounts",
    );
    assert_eq!(read(&hole).unwrap().parts.len(), 1);
}

#[test]
fn vertex_and_indexed_face_varying_primvars() {
    let s = TRI.replace("[0, 1, 2]", "[2, 0, 1]").replace(
        "}",
        r#"
        texCoord2f[] primvars:st = [(0,0), (1,0), (0,1)] (interpolation = "vertex")
        normal3f[] primvars:normals = [(0,0,2),(0,3,0)] (interpolation = "faceVarying")
        int[] primvars:normals:indices = [1,0,1]
    }"#,
    );
    let m = read(&s).unwrap();
    assert_eq!(m.parts[0].mesh.uvs, [[0., 0.], [0., 1.], [1., 1.]]);
    assert_eq!(
        m.parts[0].mesh.normals,
        [[0., 1., 0.], [0., 0., 1.], [0., 1., 0.]]
    );
}

#[test]
fn bad_input_fails_without_panics_or_partial_meshes() {
    for s in [
        TRI.replace("#usda 1.0", "not a stage"),
        TRI.replace("Tile", "9bad"),
        TRI.replace("Tile", "bad/name"),
        TRI.replace("}", ""),
        TRI.replace("[3]", "[4]"),
        TRI.replace("[3]", "[18446744073709551615]"),
        TRI.replace("[0, 1, 2]", "[-1, 1, 2]"),
        TRI.replace("[0, 1, 2]", "[0, 1, 100]"),
        TRI.replace("[0, 1, 2]", "[0, 1, 1]"),
        TRI.replace("(0,1,0)", "(0,inf,0)"),
        TRI.replace("(0,1,0)", "(0,1)"),
        ATRIUM.replace("upAxis = \"Z\"", "upAxis = \"X\""),
        ATRIUM.replace("0.01", "-1"),
        ATRIUM.replace("4, 2, 3", "9, 2, 3"),
        ATRIUM.replace("uniform\"", "vertex\""),
        ATRIUM.replace("0, 0, 1, 0", "0, 0, 0, 0"),
        ATRIUM.replace("0, 1, 0, 0", "1, 1, 0, 0"),
        ATRIUM.replace("</Atrium/Looks/Brass>", "</Absent>"),
        format!(
            "{TRI}\n{}",
            TRI.lines().skip(1).collect::<Vec<_>>().join("\n")
        ),
        format!("{TRI}\n{}", "def Xform \"A\" {".repeat(110)),
    ] {
        assert!(read(&s).is_err(), "Expected failure for {s}");
    }
}

#[test]
fn internal_references_share_parts_and_reject_cycles_or_external_layers() {
    let reference = r#"def Xform "Copy" (
        instanceable = true
        prepend references = </Atrium>
    ) {
        double3 xformOp:translate = (300, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }"#;
    let source = ATRIUM.replace(
        "def Xform \"Atrium\"",
        &format!("{reference}\ndef Xform \"Atrium\""),
    );
    let m = read(&source).unwrap();
    assert_eq!(m.parts.len(), 1);
    assert_eq!(m.nodes[0].transform.translation, Vec3::X * 300.);
    let panels: Vec<_> = m.nodes.iter().filter(|n| n.name == "Panel").collect();
    assert_eq!(panels.len(), 2);
    assert_eq!(panels[0].part, panels[1].part);
    assert_ne!(panels[0].parent, panels[1].parent);
    assert!(read(&source.replace("</Atrium>", "</Copy>")).is_err());
    assert!(read(&source.replace("</Atrium>", "@other.usda@")).is_err());
}

#[test]
fn preview_surface_texture_connection_and_missing_image_warning() {
    let dir = std::env::temp_dir().join(format!("tecta-usd-texture-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tile.usda");
    let png = dir.join("brass finish.png");
    let source = ATRIUM
        .replace(
            "color3f inputs:diffuseColor = (0.75, 0.45, 0.12)",
            "color3f inputs:diffuseColor.connect = </Atrium/Looks/Brass/Map.outputs:rgb>",
        )
        .replace(
            "def Shader \"PBR\"",
            r#"def Shader "Map" {
            uniform token info:id = "UsdUVTexture"
            asset inputs:file = @brass finish.png@
            float3 outputs:rgb
        }
        def Shader "PBR""#,
        );
    fs::write(&png, super::super::tests::png_1x1([90, 60, 10, 255])).unwrap();
    let m = stage(&path, &source).unwrap();
    assert!(m.warnings.is_empty());
    assert_eq!(m.materials[0].base_color, Some(0));
    assert_eq!(
        m.images[0].data.as_deref(),
        Some([90, 60, 10, 255].as_slice())
    );
    fs::remove_file(png).unwrap();
    let m = stage(&path, &source).unwrap();
    assert!(m.materials[0].base_color.is_none());
    assert!(m.warnings[0].contains("brass finish.png"));
    fs::remove_dir(dir).unwrap();
}

#[test]
fn dispatch_distinguishes_text_crates_packages_and_empty_stages() {
    let dir = std::env::temp_dir().join(format!("tecta-usd-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    for (name, contents, diagnostic) in [
        ("scene.USDC", b"".as_slice(), "USDC"),
        ("scene.usdz", b"", "USDZ"),
        ("crate.usd", b"PXR-USDC", "USDC"),
        ("package.usd", b"PK\x03\x04", "USDZ"),
        ("bad.usda", b"\xff", "UTF-8"),
        (
            "empty.usda",
            b"#usda 1.0\ndef Scope \"Empty\" {}",
            "No triangle meshes",
        ),
    ] {
        let path = dir.join(name);
        fs::write(&path, contents).unwrap();
        let err = load(&path).err().unwrap();
        assert!(err.contains(diagnostic), "{err}");
        fs::remove_file(path).unwrap();
    }
    let path = dir.join("stage.USD");
    fs::write(&path, TRI).unwrap();
    assert_eq!(load(&path).unwrap().parts.len(), 1);
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}
