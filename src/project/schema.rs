//! Editable scene records, in version 1 wire order.
use super::Fallible;
use super::codec::{Data, cases, record};

record!(crate::walls::Wall {
    level,
    start,
    end,
    height,
    thickness,
    elevation,
    bulge,
    segments,
    corner_radius,
    bevel,
    detail,
    openings
});
record!(crate::walls::Bevel {
    enabled,
    width,
    segments,
    profile
});
cases!(crate::walls::Face {
    Left,
    Right,
    Start,
    End
});
cases!(crate::walls::BevelProfile { Chamfer, Round });

cases!(crate::walls::detail::Profile {
    Square,
    Chamfer,
    Ogee,
    Bead,
    Cove,
    Stepped
});
record!(crate::walls::detail::Moulding {
    enabled,
    profile,
    height,
    depth,
    at
});
record!(crate::walls::detail::Panels {
    enabled,
    width,
    top,
    frame,
    relief,
    raised
});
cases!(crate::walls::detail::PierKind { Pilaster, Buttress });
record!(crate::walls::detail::Piers {
    enabled,
    kind,
    spacing,
    width,
    depth,
    ends
});
record!(crate::walls::detail::Frieze {
    enabled,
    span,
    depth
});
cases!(crate::walls::detail::CladdingKind {
    None,
    Brick,
    Ashlar,
    Siding,
    Battens
});
record!(crate::walls::detail::Cladding {
    kind,
    length,
    course,
    joint,
    relief,
    variation,
    seed
});
record!(crate::walls::detail::FaceDetail {
    baseboard,
    chair_rail,
    crown,
    courses,
    piers,
    frieze,
    panels,
    cladding
});
record!(crate::walls::detail::Coping {
    enabled,
    overhang,
    height,
    weathered
});
record!(crate::walls::detail::WallDetail { a, b, coping });

cases!(crate::walls::openings::Head {
    Flat,
    Round,
    Segmental,
    Pointed,
    Circle
});
record!(crate::walls::openings::Opening {
    enabled,
    at,
    width,
    sill,
    height,
    head,
    rise,
    front,
    orders,
    step,
    ring,
    ledge,
    louvres,
    blind,
    depth,
    count,
    spacing,
    balcony,
    balcony_depth,
    balcony_rail
});

cases!(crate::walls::fixtures::FixtureKind { Window, Door });
cases!(crate::walls::fixtures::HingeSide { Left, Right });
record!(crate::walls::fixtures::WallFixture {
    host,
    level,
    kind,
    at,
    width,
    height,
    sill,
    depth,
    align,
    front,
    frame_width,
    hinge,
    swing,
    imported,
    anchor
} skip {design});

cases!(crate::walls::railing::RailStyle {
    None,
    Balusters,
    Bars,
    Parapet
});

cases!(crate::surfaces::profile::Shape {
    Flat,
    Cathedral,
    Barrel,
    Tray,
    Auto,
    Shed,
    Gable,
    Hip,
    Mansard,
    Dome,
    Spire
});
cases!(crate::surfaces::profile::Finial {
    None,
    Ball,
    Cross,
    BallCross
});
record!(crate::surfaces::profile::Profile {
    shape,
    pitch,
    rise,
    overhang,
    extensions,
    turn,
    by_height,
    bulge,
    finial,
    trim
});

cases!(crate::surfaces::parts::PartKind {
    Dormer,
    CrossGable,
    Chimney,
    Skylight
});
record!(crate::surfaces::parts::RoofPart {
    enabled,
    kind,
    at,
    width,
    height,
    depth,
    pitch
});

record!(crate::surfaces::trim::Trim {
    fascia,
    ridge,
    gutters
});

record!(crate::surfaces::Surface {
    level,
    source,
    polygon,
    ceiling,
    roof,
    profile,
    thickness,
    elevation,
    parts,
    holes
} skip {
    // In a section of its own: see `forms` in document.rs.
    form
});

// The two railing switches share the byte that was the single one, which
// meant both: 0 neither, 1 both, 2 the handrail only, 3 the front fence only.
impl Data for crate::mass::design::House {
    fn put(&self, out: &mut Vec<u8>) {
        self.width.put(out);
        self.depth.put(out);
        self.storey.put(out);
        self.floors.put(out);
        self.bays.put(out);
        self.glazing.put(out);
        self.bay.put(out);
        self.rise.put(out);
        self.steps.put(out);
        self.dormers.put(out);
        self.chimneys.put(out);
        out.push(match (self.rail, self.fence) {
            (false, false) => 0,
            (true, true) => 1,
            (true, false) => 2,
            (false, true) => 3,
        });
        self.trim.put(out);
        self.mirror.put(out);
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        let width = Data::get(input)?;
        let depth = Data::get(input)?;
        let storey = Data::get(input)?;
        let floors = Data::get(input)?;
        let bays = Data::get(input)?;
        let glazing = Data::get(input)?;
        let bay = Data::get(input)?;
        let rise = Data::get(input)?;
        let steps = Data::get(input)?;
        let dormers = Data::get(input)?;
        let chimneys = Data::get(input)?;
        let (&switches, rest) = input.split_first().ok_or("Truncated project")?;
        *input = rest;
        let (rail, fence) = match switches {
            0 => (false, false),
            1 => (true, true),
            2 => (true, false),
            3 => (false, true),
            _ => return Err("Invalid railing switches".into()),
        };
        Ok(Self {
            width,
            depth,
            storey,
            floors,
            bays,
            glazing,
            bay,
            rise,
            steps,
            dormers,
            chimneys,
            rail,
            fence,
            trim: Data::get(input)?,
            mirror: Data::get(input)?,
        })
    }
}

// A stair saved by a build with a faulty generator comes back sound: it is
// built afresh when its saved mesh is recognisably what its settings make,
// and otherwise kept as saved without them (see `Stair::restore`). So after
// loading, a mass with stair settings is exactly what they generate. The
// stored wire order is unchanged.
impl Data for crate::mass::Mass {
    fn put(&self, out: &mut Vec<u8>) {
        self.level.put(out);
        self.vertices.put(out);
        self.faces.put(out);
        self.design.put(out);
        self.stair.put(out);
    }
    fn get(input: &mut &[u8]) -> Fallible<Self> {
        let mass = Self {
            level: Data::get(input)?,
            vertices: Data::get(input)?,
            faces: Data::get(input)?,
            design: Data::get(input)?,
            stair: Data::get(input)?,
            // In a section of its own: see `ornaments` in document.rs.
            ornament: None,
            // Also apart: see `StoredShape` there.
            ..Default::default()
        };
        Ok(match mass.stair {
            Some(stair) => stair.restore(mass),
            None => mass,
        })
    }
}

cases!(crate::stairs::StairKind { Straight, Spiral });
record!(crate::stairs::Stair {
    kind,
    width,
    height,
    steps,
    tread,
    solid,
    rail,
    left,
    right,
    clockwise
});

cases!(crate::placement::PlacementMode {
    Floor,
    Wall,
    Ceiling,
    Surface
});
record!(crate::placement::Placement {
    mode,
    surface_offset,
    rotation_deg,
    keep_world_up,
    anchor,
    normal,
    bounds_min,
    bounds_max
});

record!(crate::materials::SlotAssignment {
    material,
    tiling,
    rotation_deg,
    offset,
    real_world_scale
});
cases!(crate::materials::AlphaSetting {
    Opaque,
    Mask,
    Blend
});
record!(crate::materials::MaterialSlots { primary, secondary } skip { faces });
record!(crate::materials::PbrMaterial {
    id,
    name,
    base_color,
    roughness,
    metallic,
    emissive,
    emissive_strength,
    opacity,
    alpha_mode,
    alpha_cutoff,
    default_scale,
    base_color_map,
    normal_map,
    roughness_map,
    metallic_map,
    ao_map,
    emissive_map
});

cases!(crate::lighting::LightKind { Point, Spot, Area });
record!(crate::lighting::SceneLight {
    kind,
    enabled,
    color_source,
    temperature_k,
    color_srgb,
    intensity_lumens,
    unit,
    range,
    radius,
    inner_angle_deg,
    outer_angle_deg,
    width,
    height,
    shadows
});
cases!(crate::lighting::ColorSource {
    Temperature,
    Custom
});
cases!(crate::lighting::IntensityUnit {
    Lumens,
    Candela,
    WattsLed,
    WattsIncandescent
});

cases!(crate::cameras::SensorPreset {
    FullFrame,
    Super35,
    ApsC,
    MicroFourThirds,
    MediumFormat,
    Custom
});
record!(crate::cameras::SceneCamera {
    sensor_preset,
    sensor_width_mm,
    sensor_height_mm,
    focal_length_mm,
    aspect,
    near,
    far,
    depth_of_field,
    focus_distance,
    aperture_f_stops,
    guides
});
record!(crate::cameras::EditorGuides {
    golden_ratio,
    center,
    safe_areas
});

record!(crate::cameras::guides::CompositionGuides {
    rule_of_thirds,
    golden_ratio,
    center,
    safe_areas
});

record!(crate::look::Look {
    enabled,
    time,
    azimuth,
    sun,
    sun_disk,
    exposure,
    tone,
    bloom,
    ambient_occlusion,
    contact_shadows,
    haze,
    light_shafts,
    shaft_density,
    focal_length,
    depth_of_field,
    f_stop,
    focus,
    vignette,
    aberration,
    temperature,
    tint,
    saturation,
    contrast,
    aspect,
    thirds
});
cases!(crate::look::Aspect {
    Free,
    Wide,
    Scope,
    Square,
    Portrait
});
cases!(crate::look::Tone {
    AgX,
    Aces,
    TonyMcMapface,
    Filmic
});

record!(crate::paths::FencePath {
    level,
    elevation,
    points,
    closed,
    style,
    height,
    spacing,
    assets
});
record!(crate::paths::PathAssets {
    post,
    panel,
    corner,
    end
});

record!(crate::levels::Level {
    id,
    name,
    elevation,
    height,
    visible
});
record!(crate::levels::Levels {
    rows,
    active,
    isolate,
    show_above
});

record!(crate::library::Instance { level });

record!(crate::history::ObjectSnapshot {id, name, transform, parent, wall, panels, surface, instance, mass, fixture, fence, cloth, materials, auto_uv, placement, group, light, camera, smart_array} skip {mesh, material});
record!(crate::modules::SmartArray {
    kind,
    count,
    spacing,
    vertical_spacing,
    mirror_axis,
    mirror_offset,
    source
});
cases!(crate::modules::RepetitionKind {
    Linear,
    Vertical,
    Mirrored
});
cases!(crate::modules::MirrorAxis { X, Z });

cases!(crate::mass::panels::PanelEdit {Inset(face,amount),Push(face,amount),Extrude(face,amount),Cut(a,b,cuts),Together(faces,ends,amount)});
cases!(crate::cameras::CameraAspect {Free,Wide16x9,Scope239,Cinema185,Classic4x3,Square1x1,Portrait4x5,Sensor,Custom(ratio)});
record!(crate::lighting::HdriEnvironment {enabled,path,rotation_deg,intensity,sky_visible} skip {status,reload_requested,browse_requested});
