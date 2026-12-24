//! SVG bodies on a 24×24 grid, or on a 32×32 one where they say so. Lucide
//! assets are covered by THIRD-PARTY-LICENSES/lucide.txt.

// --- Core Modelling Tools ---

/// Pointer.
pub(super) const SELECT: &str =
    r#"<svg viewBox="0 0 32 32"><path d="M8 5.5L25.5 14.5L17.5 17.5L14 26Z"/>"#;

/// Brick wall.
pub(super) const WALL: &str = r#"<svg viewBox="0 0 32 32"><rect x="4" y="7" width="24" height="19" rx="3"/><path d="M4 13.3H28M4 19.7H28M12 7V13.3M21 7V13.3M8 13.3V19.7M16.5 13.3V19.7M24 13.3V19.7M12 19.7V26M21 19.7V26"/>"#;

/// Cube with one edge picked out.
pub(super) const EDGE: &str = r#"<svg viewBox="0 0 32 32"><path d="M16 5L26 10.5V21.5L16 27L6 21.5V10.5Z"/><path d="M6 10.5L16 16L26 10.5"/><path d="M16 16V27" stroke-width="4.2"/>"#;

/// Block pulled upwards.
pub(super) const MASS: &str = r#"<svg viewBox="0 0 32 32"><path d="M6 17L16 12L26 17V23L16 28L6 23Z"/><path d="M6 17L16 22L26 17M16 22V28"/><path d="M16 16V4M12 7.5L16 3.5L20 7.5"/>"#;

/// Window over its sill.
pub(super) const OPENING: &str = r#"<svg viewBox="0 0 32 32"><path d="M7 25V7A3 3 0 0 1 10 4H22A3 3 0 0 1 25 7V25"/><rect x="10.5" y="7.5" width="11" height="14" rx="1"/><path d="M16 7.5V21.5M10.5 14.5H21.5"/><rect x="4.5" y="25" width="23" height="3" rx="1.5"/>"#;

/// House.
pub(super) const ROOF: &str = r#"<svg viewBox="0 0 32 32"><path d="M16 5L28 16H4Z"/><path d="M8 16V25A2 2 0 0 0 10 27H22A2 2 0 0 0 24 25V16M13.5 27V21A1 1 0 0 1 14.5 20H17.5A1 1 0 0 1 18.5 21V27"/>"#;

/// Roof with a chimney and a window in it.
pub(super) const DORMER: &str = r#"<svg viewBox="0 0 32 32"><path d="M21 14V6H25.5V20.3"/><path d="M16 7L29 25.5H3Z"/><rect x="12.5" y="17" width="7" height="8.5" rx="0.8"/><path d="M16 17V25.5"/>"#;

/// A box repeated in a row.
pub(super) const ARRAY: &str = r#"<svg viewBox="0 0 32 32"><rect x="4" y="8" width="7" height="9" rx="2"/><rect x="13" y="8" width="7" height="9" rx="2"/><rect x="22" y="8" width="7" height="9" rx="2"/><path d="M5 24H27M23.5 20.5L27 24L23.5 27.5"/>"#;

// --- Top Bar: Project, View, Shading, Cinematic & Transform ---

/// Paint roller.
pub(super) const MATERIAL: &str = r#"<svg viewBox="0 0 32 32"><path d="M23 9H27.5V16.5H16V20"/><rect x="4.5" y="5" width="18.5" height="8" rx="3"/><rect x="13.5" y="20" width="5" height="8" rx="2"/>"#;

/// Lucide swatch-book.
pub(super) const RANDOM: &str = r#"<path d="M11 17a4 4 0 0 1-8 0V5a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2Z"/><path d="M16.7 13H19a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H7"/><path d="M7 17h.01"/><path d="m11 8 2.3-2.3a2.4 2.4 0 0 1 3.404.004L18.6 7.6a2.4 2.4 0 0 1 .026 3.434L9.9 19.8"/>"#;

/// Building.
pub(super) const LEVELS: &str = r#"<svg viewBox="0 0 32 32"><rect x="6" y="4" width="20" height="24" rx="3"/><rect x="10.4" y="8.2" width="3.8" height="3.8" rx="0.8" fill="solid" stroke="none"/><rect x="10.4" y="14.2" width="3.8" height="3.8" rx="0.8" fill="solid" stroke="none"/><rect x="17.8" y="8.2" width="3.8" height="3.8" rx="0.8" fill="solid" stroke="none"/><rect x="17.8" y="14.2" width="3.8" height="3.8" rx="0.8" fill="solid" stroke="none"/><path d="M13.5 28V22A1 1 0 0 1 14.5 21H17.5A1 1 0 0 1 18.5 22V28"/>"#;

/// Building.
pub(super) const BUILDING: &str = r#"<svg viewBox="0 0 32 32"><rect x="6" y="4" width="20" height="24" rx="3"/><rect x="10.4" y="8.2" width="3.8" height="3.8" rx="0.8" fill="solid" stroke="none"/><rect x="10.4" y="14.2" width="3.8" height="3.8" rx="0.8" fill="solid" stroke="none"/><rect x="17.8" y="8.2" width="3.8" height="3.8" rx="0.8" fill="solid" stroke="none"/><rect x="17.8" y="14.2" width="3.8" height="3.8" rx="0.8" fill="solid" stroke="none"/><path d="M13.5 28V22A1 1 0 0 1 14.5 21H17.5A1 1 0 0 1 18.5 22V28"/>"#;

/// Lucide land-plot.
pub(super) const SURFACE: &str = r#"<path d="m12 8 6-3-6-3v10"/><path d="m8 11.99-5.5 3.14a1 1 0 0 0 0 1.74l8.5 4.86a2 2 0 0 0 2 0l8.5-4.86a1 1 0 0 0 0-1.74L16 12"/><path d="m6.49 12.85 11.02 6.3"/><path d="M17.51 12.85 6.5 19.15"/>"#;

/// Armchair.
pub(super) const ASSETS: &str = r#"<svg viewBox="0 0 32 32"><path d="M8 13V11A5 5 0 0 1 13 6H19A5 5 0 0 1 24 11V13M10 16.5H22M10 24H22M8 25V28M24 25V28"/><rect x="4" y="13" width="6" height="12" rx="3"/><rect x="22" y="13" width="6" height="12" rx="3"/>"#;

/// Undo.
pub(super) const UNDO: &str = r#"<svg viewBox="0 0 32 32"><path d="M11 7L5.5 12.5L11 18M6 12.5H19.5A6.3 6.3 0 0 1 19.5 25H13"/>"#;

/// Redo.
pub(super) const REDO: &str = r#"<svg viewBox="0 0 32 32"><path d="M21 7L26.5 12.5L21 18M26 12.5H12.5A6.3 6.3 0 0 0 12.5 25H19"/>"#;

/// Eye.
pub(super) const VIEW: &str = r#"<svg viewBox="0 0 32 32"><path d="M3 16C7 9.5 11 7.5 16 7.5S25 9.5 29 16C25 22.5 21 24.5 16 24.5S7 22.5 3 16Z"/><circle cx="16" cy="16" r="4.5"/>"#;

/// Smooth flowing crossed shuffle ribbons.
pub(super) const SHUFFLE: &str = r#"<path d="M4.2 16.8H7.2C10 16.8 11.4 7.2 14.8 7.2H19.4" opacity="0.68"/><path d="M16.8 4.8L19.6 7.2L16.8 9.6" opacity="0.78"/><path d="M4.2 7.2H7.2C10 7.2 11.4 16.8 14.8 16.8H19.4"/><path d="M16.8 14.4L19.6 16.8L16.8 19.2"/>"#;

/// Ball and its shadow.
pub(super) const SHADOWS: &str = r#"<svg viewBox="0 0 32 32"><ellipse cx="18" cy="26" rx="10" ry="2.4"/><circle cx="14" cy="13" r="8.5"/>"#;

/// Grid.
pub(super) const GRID: &str = r#"<svg viewBox="0 0 32 32"><rect x="5" y="5" width="22" height="22" rx="4"/><path d="M12.3 5V27M19.7 5V27M5 12.3H27M5 19.7H27"/>"#;

/// Lucide lock.
pub(super) const LOCKED: &str = r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"#;

/// Lucide lock-open.
pub(super) const UNLOCKED: &str = r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 9.9-1"/>"#;

/// Clapperboard.
pub(super) const FILM: &str = r#"<svg viewBox="0 0 32 32"><rect x="4" y="13.5" width="24" height="14" rx="3"/><path d="M4.5 8.5L26 4.5L27 8.7L5.3 12.7Z"/><path d="M11 7.5L14 11M18 6L21 9.7"/>"#;

/// Camera.
pub(super) const CAMERA: &str = r#"<svg viewBox="0 0 32 32"><path d="M11 9V7.5A2 2 0 0 1 13 5.5H19A2 2 0 0 1 21 7.5V9"/><rect x="3.5" y="9" width="25" height="18" rx="5"/><circle cx="16" cy="18" r="5.5"/><circle cx="16" cy="18" r="1.6" fill="solid" stroke="none"/>"#;

/// Four-way arrow.
pub(super) const MOVE: &str = r#"<svg viewBox="0 0 32 32"><path d="M16 4.5V27.5M4.5 16H27.5M12.5 8L16 4.5L19.5 8M12.5 24L16 27.5L19.5 24M8 12.5L4.5 16L8 19.5M24 12.5L27.5 16L24 19.5"/>"#;

/// Turning arrow.
pub(super) const ROTATE: &str =
    r#"<svg viewBox="0 0 32 32"><path d="M25.5 11.5A10.5 10.5 0 1 0 26.5 17.5M26.5 5V12H19.5"/>"#;

/// Box growing along an arrow.
pub(super) const SCALE: &str = r#"<svg viewBox="0 0 32 32"><rect x="5" y="17" width="10" height="10" rx="2"/><path d="M18.5 13.5L27 5M20 5H27V12"/>"#;

/// Globe.
pub(super) const WORLD: &str = r#"<svg viewBox="0 0 32 32"><circle cx="16" cy="16" r="11.5"/><ellipse cx="16" cy="16" rx="5" ry="11.5"/><path d="M4.5 16H27.5"/>"#;

/// Lucide axis-3-d.
pub(super) const LOCAL: &str = r#"<path d="M13.5 10.5 15 9"/><path d="M4 4v15a1 1 0 0 0 1 1h15"/><path d="M4.293 19.707 6 18"/><path d="m9 15 1.5-1.5"/>"#;

/// Magnet.
pub(super) const SNAP: &str = r#"<svg viewBox="0 0 32 32"><path d="M6 6H12V16A4 4 0 0 0 20 16V6H26V16A10 10 0 0 1 6 16Z"/><path d="M6 10.5H12M20 10.5H26"/>"#;

/// Window with a side panel.
pub(super) const PANELS: &str = r#"<svg viewBox="0 0 32 32"><rect x="4" y="6" width="24" height="20" rx="4"/><path d="M19 6V26"/>"#;

// --- Outliner, Tabs, Floor Lift & Utility ---

/// SF Symbols magnifying glass.
pub(super) const SEARCH: &str =
    r#"<circle cx="10.8" cy="10.8" r="6.4"/><path d="M15.6 15.6L19.8 19.8" stroke-width="1.95"/>"#;

/// Cube.
pub(super) const OBJECT: &str = r#"<svg viewBox="0 0 32 32"><path d="M16 5L26 10.5V21.5L16 27L6 21.5V10.5Z"/><path d="M6 10.5L16 16L26 10.5M16 16V27"/>"#;

/// Brick wall.
pub(super) const WALL_OBJECT: &str = r#"<svg viewBox="0 0 32 32"><rect x="4" y="7" width="24" height="19" rx="3"/><path d="M4 13.3H28M4 19.7H28M12 7V13.3M21 7V13.3M8 13.3V19.7M16.5 13.3V19.7M24 13.3V19.7M12 19.7V26M21 19.7V26"/>"#;

/// Floor slab.
pub(super) const FLOOR: &str = r#"<svg viewBox="0 0 32 32"><path d="M16 9L29 16L16 23L3 16Z"/>"#;

/// Highlighted top ceiling slab above a subtle room frame.
pub(super) const CEILING: &str = r#"<path d="M5 10.6V15.6L12 19L19 15.6V10.6" opacity="0.60"/><path d="M12 5.4L19.2 9L12 12.6L4.8 9Z"/>"#;

/// Two sliders.
pub(super) const SLIDERS: &str = r#"<svg viewBox="0 0 32 32"><path d="M5 10H8.6M15.4 10H27M5 22H17.6M24.4 22H27"/><circle cx="12" cy="10" r="3.4"/><circle cx="21" cy="22" r="3.4"/>"#;

/// Sun.
pub(super) const SUN: &str = r#"<svg viewBox="0 0 32 32"><circle cx="16" cy="16" r="5.5"/><path d="M16 4V6M16 26V28M4 16H6M26 16H28M7.5 7.5L9 9M23 23L24.5 24.5M24.5 7.5L23 9M9 23L7.5 24.5"/>"#;

/// Arrow out of a tray.
pub(super) const EXPORT: &str = r#"<svg viewBox="0 0 32 32"><path d="M6 18V23A4 4 0 0 0 10 27H22A4 4 0 0 0 26 23V18M16 20V5M10.5 10L16 4.5L21.5 10"/>"#;

/// SF Symbols `viewfinder.circle` — corner brackets + frosted center target.
pub(super) const FOCUS: &str = r#"<path d="M4.2 8.2V6a1.8 1.8 0 0 1 1.8-1.8H8.2M15.8 4.2H18a1.8 1.8 0 0 1 1.8 1.8V8.2M19.8 15.8V18a1.8 1.8 0 0 1-1.8 1.8H15.8M8.2 19.8H6a1.8 1.8 0 0 1-1.8-1.8V15.8" opacity="0.68"/><circle cx="12" cy="12" r="3.4"/><circle cx="12" cy="12" r="1.2" fill="solid" stroke="none"/>"#;

pub(super) const CHEVRON_UP: &str = r#"<path d="M6.8 14.6L12 9.4L17.2 14.6" stroke-width="1.9"/>"#;
pub(super) const CHEVRON_DOWN: &str = r#"<path d="M6.8 9.4L12 14.6L17.2 9.4" stroke-width="1.9"/>"#;
pub(super) const CHEVRON_RIGHT: &str = r#"<path d="M9.4 6.8L14.6 12L9.4 17.2"/>"#;
pub(super) const CLOSE: &str = r#"<path d="M7 7L17 17M17 7L7 17"/>"#;
pub(super) const PLUS: &str = r#"<path d="M12 5.4V18.6M5.4 12H18.6" stroke-width="1.9"/>"#;

/// Eye.
pub(super) const EYE: &str = r#"<svg viewBox="0 0 32 32"><path d="M3 16C7 9.5 11 7.5 16 7.5S25 9.5 29 16C25 22.5 21 24.5 16 24.5S7 22.5 3 16Z"/><circle cx="16" cy="16" r="4.5"/>"#;

/// Eye struck through.
pub(super) const EYE_OFF: &str = r#"<svg viewBox="0 0 32 32"><path d="M3 16C7 9.5 11 7.5 16 7.5S25 9.5 29 16C25 22.5 21 24.5 16 24.5S7 22.5 3 16Z"/><circle cx="16" cy="16" r="4.5"/><path d="M6 5L26 27"/>"#;

// --- Massing, Stairs & Opening Head Profiles ---

/// 3D architectural drum / cylindrical prism with frosted top ellipse.
pub(super) const PRISM: &str = r#"<ellipse cx="12" cy="7.2" rx="6.8" ry="3.0"/><path d="M5.2 7.2V16.8a6.8 3.0 0 0 0 13.6 0V7.2"/>"#;

/// Frosted slab face with bi-directional push/pull normal arrow.
pub(super) const PUSH_PULL: &str = r#"<path d="M4.2 13.8L12 10.6L19.8 13.8L12 17Z" opacity="0.78"/><path d="M12 4.2V13.8M12 17V20.2"/><path d="M9.2 6.8L12 4.2L14.8 6.8M9.6 18.2L12 20.4L14.4 18.2"/>"#;

/// Clean lifted 3D block rising from a base plane with an unmistakable upward arrow.
pub(super) const EXTRUDE: &str = r#"<path d="M5.4 12.2L12 9.2L18.6 12.2L12 15.2Z"/><path d="M5.4 12.2V17.4L12 20.4L18.6 17.4V12.2" opacity="0.74"/><path d="M12 15.2V20.4" opacity="0.68"/><path d="M12 3.2V10.4" stroke-width="1.85"/><path d="M9.2 6L12 3.2L14.8 6" stroke-width="1.85"/>"#;

/// Rounded outer face with luminous frosted inset inner pane and miter lines.
pub(super) const INSET: &str = r#"<rect x="3.8" y="3.8" width="16.4" height="16.4" rx="3" opacity="0.66"/><rect x="8" y="8" width="8" height="8" rx="1.6"/><path d="M4.8 4.8L8 8M19.2 4.8L16 8M4.8 19.2L8 16M19.2 19.2L16 16" opacity="0.58"/>"#;

/// Sculpted 3D tapered pyramidal frustum / spire.
pub(super) const TAPER: &str =
    r#"<path d="M9.2 5.4H14.8L19.4 18.6H4.6Z"/><path d="M12 5.4V18.6" opacity="0.66"/>"#;

/// Architectural corner block with a luminous frosted bevel strip.
pub(super) const BEVEL: &str = r#"<path d="M4.6 19.4V5.6a1 1 0 0 1 1-1H13.4L19.4 10.6V18.4a1 1 0 0 1-1 1Z" opacity="0.68"/><path d="M12.6 4.6L19.4 11.4L16.6 14.2L9.8 7.4Z" stroke="none"/><path d="M12.6 4.6L19.4 11.4" stroke-width="2.0"/><path d="M9.6 7.4L16.4 14.2" opacity="0.74"/>"#;

/// Vertical block cleanly bisected by a glowing horizontal loop cut.
pub(super) const LOOP_CUT: &str = r#"<rect x="6" y="4" width="12" height="16" rx="2.2" opacity="0.70"/><path d="M2.8 12H21.2" stroke-width="2.0"/><circle cx="6" cy="12" r="1.25" fill="solid" stroke="none"/><circle cx="18" cy="12" r="1.25" fill="solid" stroke="none"/>"#;

/// Clean 3-step architectural flight with frosted solid body and rise arrow.
pub(super) const STAIR: &str = r#"<path d="M4 19.6H20V6.6H14.8V11.2H9.6V15.6H4Z"/><path d="M4.4 12.6L12.2 4.8" opacity="0.86"/><path d="M9 4.8H12.4V8.2" opacity="0.86"/>"#;

/// Architectural circular spiral stair in plan around a solid central newel.
pub(super) const SPIRAL: &str = r#"<circle cx="12" cy="12" r="8.4" opacity="0.76"/><circle cx="12" cy="12" r="2.2" fill="solid"/><path d="M12 3.6V9.8M17.9 6.1L13.6 10.4M20.4 12H14.2M17.9 17.9L13.6 13.6M12 20.4V14.2" opacity="0.88"/>"#;

/// A pointed window of two lights under a circle.
pub(super) const ORNAMENT: &str = r#"<path d="M5.4 20.4V12.4A13 13 0 0 1 12 3.6A13 13 0 0 1 18.6 12.4V20.4Z"/><path d="M12 20.4V14.4M5.4 14.4A6 6 0 0 1 8.7 11.2A6 6 0 0 1 12 14.4A6 6 0 0 1 15.3 11.2A6 6 0 0 1 18.6 14.4" opacity="0.86"/><circle cx="12" cy="9.4" r="1.9" opacity="0.86"/>"#;

/// Architectural opening head profiles (unified sill & frosted glazing).
pub(super) const HEAD_FLAT: &str =
    r#"<path d="M4 20H20" opacity="0.66"/><path d="M7.2 20V5.6H16.8V20Z"/>"#;
pub(super) const HEAD_ROUND: &str =
    r#"<path d="M4 20H20" opacity="0.66"/><path d="M7.2 20V10.4a4.8 4.8 0 0 1 9.6 0V20Z"/>"#;
pub(super) const HEAD_SEGMENTAL: &str =
    r#"<path d="M4 20H20" opacity="0.66"/><path d="M7.2 20V8.2a9 9 0 0 1 9.6 0V20Z"/>"#;
pub(super) const HEAD_POINTED: &str = r#"<path d="M4 20H20" opacity="0.66"/><path d="M7.2 20V11.2a7.8 7.8 0 0 1 4.8-6.6a7.8 7.8 0 0 1 4.8 6.6V20Z"/>"#;
pub(super) const HEAD_CIRCLE: &str =
    r#"<circle cx="12" cy="12" r="7.8"/><circle cx="12" cy="12" r="3.8" opacity="0.72"/>"#;

/// Pickets on two rails.
pub(super) const FENCE: &str = r#"<svg viewBox="0 0 32 32"><path d="M3 14.5H5.3M10.7 14.5H13.3M18.7 14.5H21.3M26.7 14.5H29M3 21.5H5.3M10.7 21.5H13.3M18.7 21.5H21.3M26.7 21.5H29"/><path d="M5.3 10.5L8 7L10.7 10.5V26H5.3Z"/><path d="M13.3 10.5L16 7L18.7 10.5V26H13.3Z"/><path d="M21.3 10.5L24 7L26.7 10.5V26H21.3Z"/>"#;

/// Square of linked points.
pub(super) const VERTICES: &str = r#"<svg viewBox="0 0 32 32"><path d="M11 8H21M24 11V21M21 24H11M8 21V11"/><circle cx="8" cy="8" r="3"/><circle cx="24" cy="8" r="3" fill="solid"/><circle cx="24" cy="24" r="3"/><circle cx="8" cy="24" r="3"/>"#;

/// Question mark.
pub(super) const HELP: &str = r#"<svg viewBox="0 0 32 32"><circle cx="16" cy="16" r="11.5"/><path d="M12.7 12.7A3.4 3.4 0 1 1 16 16.5V18.3"/><circle cx="16" cy="22.4" r="1.5" fill="solid" stroke="none"/>"#;
