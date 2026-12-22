//! 24×24 SVG bodies. Lucide assets are covered by THIRD-PARTY-LICENSES/lucide.txt.
//! The remaining TECTA glyphs support secondary strokes and translucent fills.

// --- Core Modelling Tools ---

/// Lucide square-mouse-pointer.
pub(super) const SELECT: &str = r#"<path d="M12.034 12.681a.498.498 0 0 1 .647-.647l9 3.5a.5.5 0 0 1-.033.943l-3.444 1.068a1 1 0 0 0-.66.66l-1.067 3.443a.5.5 0 0 1-.943.033z"/><path d="M21 11V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h6"/>"#;

/// Lucide cuboid.
pub(super) const WALL: &str = r#"<path d="M10 22v-8"/><path d="M2.336 8.89 10 14l11.715-7.029"/><path d="M22 14a2 2 0 0 1-.971 1.715l-10 6a2 2 0 0 1-2.138-.05l-6-4A2 2 0 0 1 2 16v-6a2 2 0 0 1 .971-1.715l10-6a2 2 0 0 1 2.138.05l6 4A2 2 0 0 1 22 8z"/>"#;

/// Lucide spline-pointer.
pub(super) const EDGE: &str = r#"<path d="M12.034 12.681a.498.498 0 0 1 .647-.647l9 3.5a.5.5 0 0 1-.033.943l-3.444 1.068a1 1 0 0 0-.66.66l-1.067 3.443a.5.5 0 0 1-.943.033z" /><path d="M5 17A12 12 0 0 1 17 5" />"#;

/// Lucide slice.
pub(super) const MASS: &str = r#"<path d="M11 16.586V19a1 1 0 0 1-1 1H2L18.37 3.63a1 1 0 1 1 3 3l-9.663 9.663a1 1 0 0 1-1.414 0L8 14"/>"#;

/// Lucide grid-2x2-plus.
pub(super) const OPENING: &str = r#"<path d="M12 3v17a1 1 0 0 1-1 1H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v6a1 1 0 0 1-1 1H3"/><path d="M16 19h6"/><path d="M19 22v-6"/>"#;

/// Lucide house.
pub(super) const ROOF: &str = r#"<path d="M 10.709 2.472 A2 2 0 0 1 13.291 2.472" /><path d="M 13.291 2.472 L 20.291 8.472" /><path d="M 3.709 8.472 L 10.709 2.472" /><path d="M17 21 L7 21" /><path d="M19 10 L19 19" /><path d="M19 10 L5 10" /><path d="M19 19 A2 2 0 0 1 17 21" /><path d="M20.291 8.472 A2 2 0 0 1 19 10" /><path d="M5 10 A2 2 0 0 1 3.709 8.472" /><path d="M5 19 L5 10" /><path d="M7 21 A2 2 0 0 1 5 19" />"#;

/// Pitched roof slope crowned by a highlighted projecting gable dormer.
pub(super) const DORMER: &str = r#"<path d="M3.2 17.2L11.4 9.4L20.8 17.2" opacity="0.66"/><path d="M4.8 19.4H19.2" opacity="0.60"/><path d="M10 16.2V10.6L14.5 6.8L19 10.6V16.2Z" fill="glass"/><circle cx="14.5" cy="12.4" r="1.25" fill="solid" stroke="none"/>"#;

/// Lucide layout-arrow-right.
pub(super) const ARRAY: &str = r#"<rect width="7" height="7" x="3" y="3" rx="1"/><rect width="7" height="7" x="14" y="3" rx="1"/><path d="M3 18h18"/><path d="m18 21 3-3-3-3"/>"#;

// --- Top Bar: Project, View, Shading, Cinematic & Transform ---

/// Lucide eclipse.
pub(super) const MATERIAL: &str =
    r#"<circle cx="12" cy="12" r="10"/><path d="M12 2a7 7 0 1 0 10 10"/>"#;

/// Lucide swatch-book.
pub(super) const RANDOM: &str = r#"<path d="M11 17a4 4 0 0 1-8 0V5a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2Z"/><path d="M16.7 13H19a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H7"/><path d="M7 17h.01"/><path d="m11 8 2.3-2.3a2.4 2.4 0 0 1 3.404.004L18.6 7.6a2.4 2.4 0 0 1 .026 3.434L9.9 19.8"/>"#;

pub(super) const LEVELS: &str = WORLD;

/// Lucide castle.
pub(super) const BUILDING: &str = r#"<path d="M10 5V3"/><path d="M14 5V3"/><path d="M15 21v-3a3 3 0 0 0-6 0v3"/><path d="M18 3v8"/><path d="M18 5H6"/><path d="M22 11H2"/><path d="M22 9v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V9"/><path d="M6 3v8"/>"#;

/// Lucide land-plot.
pub(super) const SURFACE: &str = r#"<path d="m12 8 6-3-6-3v10"/><path d="m8 11.99-5.5 3.14a1 1 0 0 0 0 1.74l8.5 4.86a2 2 0 0 0 2 0l8.5-4.86a1 1 0 0 0 0-1.74L16 12"/><path d="m6.49 12.85 11.02 6.3"/><path d="M17.51 12.85 6.5 19.15"/>"#;

/// Lucide library-big.
pub(super) const ASSETS: &str = r#"<rect width="8" height="18" x="3" y="3" rx="1"/><path d="M7 3v18"/><path d="M20.4 18.9c.2.5-.1 1.1-.6 1.3l-1.9.7c-.5.2-1.1-.1-1.3-.6L11.1 5.1c-.2-.5.1-1.1.6-1.3l1.9-.7c.5-.2 1.1.1 1.3.6Z"/>"#;

/// SF Symbols style smooth U-turn undo arrow.
pub(super) const UNDO: &str =
    r#"<path d="M8.5 6.2L4.5 10L8.5 13.8"/><path d="M5.2 10H14.2a4.6 4.6 0 0 1 0 9.2H10.5"/>"#;

/// SF Symbols style smooth U-turn redo arrow.
pub(super) const REDO: &str =
    r#"<path d="M15.5 6.2L19.5 10L15.5 13.8"/><path d="M18.8 10H9.8a4.6 4.6 0 0 0 0 9.2H13.5"/>"#;

/// Lucide scan-eye.
pub(super) const VIEW: &str = r#"<path d="M3 7V5a2 2 0 0 1 2-2h2"/><path d="M17 3h2a2 2 0 0 1 2 2v2"/><path d="M21 17v2a2 2 0 0 1-2 2h-2"/><path d="M7 21H5a2 2 0 0 1-2-2v-2"/><circle cx="12" cy="12" r="1"/><path d="M18.944 12.33a1 1 0 0 0 0-.66 7.5 7.5 0 0 0-13.888 0 1 1 0 0 0 0 .66 7.5 7.5 0 0 0 13.888 0"/>"#;

/// Smooth flowing crossed shuffle ribbons.
pub(super) const SHUFFLE: &str = r#"<path d="M4.2 16.8H7.2C10 16.8 11.4 7.2 14.8 7.2H19.4" opacity="0.68"/><path d="M16.8 4.8L19.6 7.2L16.8 9.6" opacity="0.78"/><path d="M4.2 7.2H7.2C10 7.2 11.4 16.8 14.8 16.8H19.4"/><path d="M16.8 14.4L19.6 16.8L16.8 19.2"/>"#;

/// Lucide ghost.
pub(super) const SHADOWS: &str = r#"<path d="M15 10v1"/><path d="M7.528 20.472a1.6 1.6 0 0 1 2.277 0l1.057 1.056a1.6 1.6 0 0 0 2.276 0l1.057-1.056a1.6 1.6 0 0 1 2.277 0l1.114 1.114a1.4 1.4 0 0 0 2.414-1V10a8 8 0 0 0-16 0v10.586a1.4 1.4 0 0 0 2.414 1z"/><path d="M9 10v1"/>"#;

/// Lucide clapperboard.
pub(super) const FILM: &str = r#"<path d="m12.296 3.464 3.02 3.956"/><path d="M20.2 6 3 11l-.9-2.4c-.3-1.1.3-2.2 1.3-2.5l13.5-4c1.1-.3 2.2.3 2.5 1.3z"/><path d="M3 11h18v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/><path d="m6.18 5.276 3.1 3.899"/>"#;

/// SF Symbols rounded camera with frosted body and concentric glass lens.
pub(super) const CAMERA: &str = r#"<path d="M4.2 9.2a2.2 2.2 0 0 1 2.2-2.2H8.2L9.6 5.1a1.5 1.5 0 0 1 1.2-.6H13.2a1.5 1.5 0 0 1 1.2.6L15.8 7H17.6a2.2 2.2 0 0 1 2.2 2.2V16.8a2.2 2.2 0 0 1-2.2 2.2H6.4a2.2 2.2 0 0 1-2.2-2.2Z" fill="glass"/><circle cx="12" cy="13" r="3.3"/><circle cx="16.8" cy="9.8" r="0.85" fill="solid" stroke="none"/>"#;

/// Lucide move-3-d.
pub(super) const MOVE: &str = r#"<path d="M5 3v16h16"/><path d="m5 19 6-6"/><path d="m2 6 3-3 3 3"/><path d="m18 16 3 3-3 3"/>"#;

/// Lucide rotate-3-d.
pub(super) const ROTATE: &str = r#"<path d="m15.194 13.707 3.814 1.86-1.86 3.814"/><path d="M16.472 7.528A5 10 0 1 0 13 21.798"/><path d="M21.798 11A10 5 0 1 0 19 15.57"/>"#;

/// Lucide scale-3-d.
pub(super) const SCALE: &str = r#"<path d="M5 7v11a1 1 0 0 0 1 1h11"/><path d="M5.293 18.707 11 13"/><circle cx="19" cy="19" r="2"/><circle cx="5" cy="5" r="2"/>"#;

/// Lucide earth.
pub(super) const WORLD: &str = r#"<path d="M21.54 15H17a2 2 0 0 0-2 2v4.54"/><path d="M7 3.34V5a3 3 0 0 0 3 3 2 2 0 0 1 2 2c0 1.1.9 2 2 2a2 2 0 0 0 2-2c0-1.1.9-2 2-2h3.17"/><path d="M11 21.95V18a2 2 0 0 0-2-2 2 2 0 0 1-2-2v-1a2 2 0 0 0-2-2H2.05"/><circle cx="12" cy="12" r="10"/>"#;

/// Lucide axis-3-d.
pub(super) const LOCAL: &str = r#"<path d="M13.5 10.5 15 9"/><path d="M4 4v15a1 1 0 0 0 1 1h15"/><path d="M4.293 19.707 6 18"/><path d="m9 15 1.5-1.5"/>"#;

/// Smooth symmetrical horseshoe magnet with glowing polarity caps.
pub(super) const SNAP: &str = r#"<path d="M6.2 5.2V12.4a5.8 5.8 0 0 0 11.6 0V5.2H14.6V12.4a2.6 2.6 0 0 1-5.2 0V5.2Z" fill="glass"/><path d="M6.2 8.4H9.4M14.6 8.4H17.8" opacity="0.82"/>"#;

/// SF Symbols `sidebar.trailing` — frosted right inspector sheet inside a window.
pub(super) const PANELS: &str = r#"<rect x="3.6" y="4.4" width="16.8" height="15.2" rx="3.2" opacity="0.72"/><path d="M14.2 4.4H17.2a3.2 3.2 0 0 1 3.2 3.2V16.4a3.2 3.2 0 0 1-3.2 3.2H14.2Z" fill="glass" stroke="none"/><path d="M14.2 4.6V19.4"/><path d="M16.4 8.5H18.2M16.4 11.8H18.2M16.4 15.1H18.2" opacity="0.82"/>"#;

// --- Outliner, Tabs, Floor Lift & Utility ---

/// SF Symbols magnifying glass with subtle glass lens sheen.
pub(super) const SEARCH: &str = r#"<circle cx="10.8" cy="10.8" r="6.4" fill="glass"/><path d="M15.6 15.6L19.8 19.8" stroke-width="1.95"/>"#;

/// Clean isometric 3D object cube for Outliner rows.
pub(super) const OBJECT: &str = r#"<path d="M12 4.2L19 8.2L12 12.2L5 8.2Z" fill="glass" stroke="none"/><path d="M12 4.2L19 8.2V15.8L12 19.8L5 15.8V8.2Z"/><path d="M5 8.2L12 12.2L19 8.2M12 12.2V19.8" opacity="0.76"/>"#;

/// Upright architectural wall segment for Outliner wall rows.
pub(super) const WALL_OBJECT: &str = r#"<path d="M5 10L15 5.2L19 7.2L9 12Z" fill="glass"/><path d="M5 10V17L9 19V12" opacity="0.72"/><path d="M9 12V19L19 14.2V7.2"/>"#;

/// Highlighted bottom floor slab inside a subtle room frame.
pub(super) const FLOOR: &str = r#"<path d="M5 9.2L12 5.6L19 9.2V14.4" opacity="0.60"/><path d="M5 9.2V14.4" opacity="0.60"/><path d="M12 11.4L19.2 15L12 18.6L4.8 15Z" fill="glass"/>"#;

/// Highlighted top ceiling slab above a subtle room frame.
pub(super) const CEILING: &str = r#"<path d="M5 10.6V15.6L12 19L19 15.6V10.6" opacity="0.60"/><path d="M12 5.4L19.2 9L12 12.6L4.8 9Z" fill="glass"/>"#;

/// SF Symbols `slider.horizontal.3` — generously spaced tracks with crisp frosted thumbs.
pub(super) const SLIDERS: &str = r#"<path d="M3.8 5.8H7.8M12.6 5.8H20.2M3.8 12H13.2M18 12H20.2M3.8 18.2H6.4M11.2 18.2H20.2" opacity="0.72" stroke-width="1.65"/><circle cx="10.2" cy="5.8" r="1.85" fill="glass" stroke-width="1.65"/><circle cx="15.6" cy="12" r="1.85" fill="glass" stroke-width="1.65"/><circle cx="8.8" cy="18.2" r="1.85" fill="glass" stroke-width="1.65"/>"#;

/// SF Symbols `sun.max` — frosted solar disk with 8 crisp short rays.
pub(super) const SUN: &str = r#"<circle cx="12" cy="12" r="4.2" fill="glass"/><path d="M12 3.6V5.5M12 18.5V20.4M3.6 12H5.5M18.5 12H20.4M6.1 6.1L7.4 7.4M16.6 16.6L17.9 17.9M17.9 6.1L16.6 7.4M7.4 16.6L6.1 17.9"/>"#;

/// SF Symbols `square.and.arrow.up` — rounded frosted tray with upward export arrow.
pub(super) const EXPORT: &str = r#"<path d="M5.4 12.6V17.4a2.2 2.2 0 0 0 2.2 2.2H16.4a2.2 2.2 0 0 0 2.2-2.2V12.6" fill="glass" opacity="0.76"/><path d="M12 14.8V4.6"/><path d="M8.4 8.2L12 4.6L15.6 8.2"/>"#;

/// SF Symbols `viewfinder.circle` — corner brackets + frosted center target.
pub(super) const FOCUS: &str = r#"<path d="M4.2 8.2V6a1.8 1.8 0 0 1 1.8-1.8H8.2M15.8 4.2H18a1.8 1.8 0 0 1 1.8 1.8V8.2M19.8 15.8V18a1.8 1.8 0 0 1-1.8 1.8H15.8M8.2 19.8H6a1.8 1.8 0 0 1-1.8-1.8V15.8" opacity="0.68"/><circle cx="12" cy="12" r="3.4" fill="glass"/><circle cx="12" cy="12" r="1.2" fill="solid" stroke="none"/>"#;

pub(super) const CHEVRON_UP: &str = r#"<path d="M6.8 14.6L12 9.4L17.2 14.6" stroke-width="1.9"/>"#;
pub(super) const CHEVRON_DOWN: &str = r#"<path d="M6.8 9.4L12 14.6L17.2 9.4" stroke-width="1.9"/>"#;
pub(super) const PLUS: &str = r#"<path d="M12 5.4V18.6M5.4 12H18.6" stroke-width="1.9"/>"#;

/// SF Symbols graceful eye with frosted iris.
pub(super) const EYE: &str = r#"<path d="M3.2 12C5.4 7.8 8.4 6 12 6C15.6 6 18.6 7.8 20.8 12C18.6 16.2 15.6 18 12 18C8.4 18 5.4 16.2 3.2 12Z" fill="glass"/><circle cx="12" cy="12" r="2.8"/><circle cx="12" cy="12" r="1.0" fill="solid" stroke="none"/>"#;

/// SF Symbols `eye.slash` — eye split cleanly around a crisp diagonal slash.
pub(super) const EYE_OFF: &str = r#"<path d="M10.2 6.3C10.8 6.1 11.4 6 12 6C15.6 6 18.6 7.8 20.8 12C20.0 13.5 19.0 14.8 17.8 15.8" opacity="0.82"/><path d="M14.4 17.6C13.6 17.9 12.8 18 12 18C8.4 18 5.4 16.2 3.2 12C4.2 10.1 5.5 8.6 7.0 7.6" opacity="0.82"/><circle cx="12" cy="12" r="2.6" fill="glass" opacity="0.72"/><path d="M4.2 4.2L19.8 19.8" stroke-width="1.95"/>"#;

// --- Massing, Stairs & Opening Head Profiles ---

/// 3D architectural drum / cylindrical prism with frosted top ellipse.
pub(super) const PRISM: &str = r#"<ellipse cx="12" cy="7.2" rx="6.8" ry="3.0" fill="glass"/><path d="M5.2 7.2V16.8a6.8 3.0 0 0 0 13.6 0V7.2"/>"#;

/// Frosted slab face with bi-directional push/pull normal arrow.
pub(super) const PUSH_PULL: &str = r#"<path d="M4.2 13.8L12 10.6L19.8 13.8L12 17Z" fill="glass" opacity="0.78"/><path d="M12 4.2V13.8M12 17V20.2"/><path d="M9.2 6.8L12 4.2L14.8 6.8M9.6 18.2L12 20.4L14.4 18.2"/>"#;

/// Clean lifted 3D block rising from a base plane with an unmistakable upward arrow.
pub(super) const EXTRUDE: &str = r#"<path d="M5.4 12.2L12 9.2L18.6 12.2L12 15.2Z" fill="glass"/><path d="M5.4 12.2V17.4L12 20.4L18.6 17.4V12.2" opacity="0.74"/><path d="M12 15.2V20.4" opacity="0.68"/><path d="M12 3.2V10.4" stroke-width="1.85"/><path d="M9.2 6L12 3.2L14.8 6" stroke-width="1.85"/>"#;

/// Rounded outer face with luminous frosted inset inner pane and miter lines.
pub(super) const INSET: &str = r#"<rect x="3.8" y="3.8" width="16.4" height="16.4" rx="3" opacity="0.66"/><rect x="8" y="8" width="8" height="8" rx="1.6" fill="glass"/><path d="M4.8 4.8L8 8M19.2 4.8L16 8M4.8 19.2L8 16M19.2 19.2L16 16" opacity="0.58"/>"#;

/// Sculpted 3D tapered pyramidal frustum / spire.
pub(super) const TAPER: &str = r#"<path d="M9.2 5.4H14.8L19.4 18.6H4.6Z" fill="glass"/><path d="M12 5.4V18.6" opacity="0.66"/>"#;

/// Architectural corner block with a luminous frosted bevel strip.
pub(super) const BEVEL: &str = r#"<path d="M4.6 19.4V5.6a1 1 0 0 1 1-1H13.4L19.4 10.6V18.4a1 1 0 0 1-1 1Z" opacity="0.68"/><path d="M12.6 4.6L19.4 11.4L16.6 14.2L9.8 7.4Z" fill="glass" stroke="none"/><path d="M12.6 4.6L19.4 11.4" stroke-width="2.0"/><path d="M9.6 7.4L16.4 14.2" opacity="0.74"/>"#;

/// Vertical block cleanly bisected by a glowing horizontal loop cut.
pub(super) const LOOP_CUT: &str = r#"<rect x="6" y="4" width="12" height="16" rx="2.2" fill="glass" opacity="0.70"/><path d="M2.8 12H21.2" stroke-width="2.0"/><circle cx="6" cy="12" r="1.25" fill="solid" stroke="none"/><circle cx="18" cy="12" r="1.25" fill="solid" stroke="none"/>"#;

/// Clean 3-step architectural flight with frosted solid body and rise arrow.
pub(super) const STAIR: &str = r#"<path d="M4 19.6H20V6.6H14.8V11.2H9.6V15.6H4Z" fill="glass"/><path d="M4.4 12.6L12.2 4.8" opacity="0.86"/><path d="M9 4.8H12.4V8.2" opacity="0.86"/>"#;

/// Architectural circular spiral stair in plan around a solid central newel.
pub(super) const SPIRAL: &str = r#"<circle cx="12" cy="12" r="8.4" fill="glass" opacity="0.76"/><circle cx="12" cy="12" r="2.2" fill="solid"/><path d="M12 3.6V9.8M17.9 6.1L13.6 10.4M20.4 12H14.2M17.9 17.9L13.6 13.6M12 20.4V14.2" opacity="0.88"/>"#;

/// A pointed window of two lights under a circle.
pub(super) const ORNAMENT: &str = r#"<path d="M5.4 20.4V12.4A13 13 0 0 1 12 3.6A13 13 0 0 1 18.6 12.4V20.4Z" fill="glass"/><path d="M12 20.4V14.4M5.4 14.4A6 6 0 0 1 8.7 11.2A6 6 0 0 1 12 14.4A6 6 0 0 1 15.3 11.2A6 6 0 0 1 18.6 14.4" opacity="0.86"/><circle cx="12" cy="9.4" r="1.9" opacity="0.86"/>"#;

/// Architectural opening head profiles (unified sill & frosted glazing).
pub(super) const HEAD_FLAT: &str =
    r#"<path d="M4 20H20" opacity="0.66"/><path d="M7.2 20V5.6H16.8V20Z" fill="glass"/>"#;
pub(super) const HEAD_ROUND: &str = r#"<path d="M4 20H20" opacity="0.66"/><path d="M7.2 20V10.4a4.8 4.8 0 0 1 9.6 0V20Z" fill="glass"/>"#;
pub(super) const HEAD_SEGMENTAL: &str = r#"<path d="M4 20H20" opacity="0.66"/><path d="M7.2 20V8.2a9 9 0 0 1 9.6 0V20Z" fill="glass"/>"#;
pub(super) const HEAD_POINTED: &str = r#"<path d="M4 20H20" opacity="0.66"/><path d="M7.2 20V11.2a7.8 7.8 0 0 1 4.8-6.6a7.8 7.8 0 0 1 4.8 6.6V20Z" fill="glass"/>"#;
pub(super) const HEAD_CIRCLE: &str = r#"<circle cx="12" cy="12" r="7.8" fill="glass"/><circle cx="12" cy="12" r="3.8" opacity="0.72"/>"#;

/// Architectural fence / railing posts with top and bottom rails.
pub(super) const FENCE: &str = r#"<path d="M5 19V6L6.5 4.6L8 6V19M11 19V6L12.5 4.6L14 6V19M17 19V6L18.5 4.6L20 6V19"/><path d="M4 9.5H20.5M4 15.5H20.5" opacity="0.76"/>"#;

pub(super) const HELP: &str = r#"<circle cx="12" cy="12" r="8.6" fill="glass"/><path d="M9.6 9.6A2.5 2.5 0 1 1 12 12.4V13.6"/><circle cx="12" cy="16.4" r="0.9" fill="solid"/>"#;
