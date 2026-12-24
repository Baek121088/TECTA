# TECTA project files

## Save and open

Click **TECTA** in the viewport header for the project menu:

| Item | Shortcut | Action |
|---|---|---|
| New | Ctrl+N | Starts an empty project |
| Open… | Ctrl+O | Opens the Windows file window |
| Save | Ctrl+S | Saves the active project; an untitled scene asks where |
| Save as… | Ctrl+Shift+S | Opens the Windows file window |
| Recent projects | | Opens one of the last projects |
| Autosave and backups… | | Recovery, backups, autosave and missing files |

New and Open ask first when the scene has unsaved edits: **Save first**,
**Don't save** or **Cancel**. A note at the bottom of the view tells how saving
or opening went. In **Autosave and backups…** a path can also be typed. A filename
without an extension gets `.tecta`.

**New** restores the starter scene, default levels, lighting and cameras, your
material library, no assemblies and an empty undo history. It does not change
any saved project, autosave or backup, and an untouched new scene writes no
autosave.

Opening a file replaces the scene and clears undo history after confirmation
and validation. Scene cameras, light settings, level and building filters,
placement defaults, snapping and display settings belong to the project.
Selection, camera preview, viewport navigation and tool gestures stay local
to the session. Cloth reopens paused at its saved pose.

## Recovery

- Manual saves use a temporary file in the destination directory. The previous
  readable version is copied to `<project>.tecta.bak` before replacement.
- Every two minutes, autosave checks for changes and writes a separate
  `<project>.tecta.autosave`. Untitled scenes use
  `projects/Untitled.tecta.autosave` under the working directory.
- After an interruption, click **TECTA** ▸ **Autosave and backups…** and enter
  the original project path, even if the main file is missing. Choose **Recover autosave** or **Open
  backup**. Review the scene and save explicitly to keep it. Use a new
  filename if the original has an unreadable header or incompatible version.

## Move a project

Keep source assets under the project directory and copy the whole directory
to preserve relative paths. Outside paths remain absolute. Imported and baked
triangle meshes share embedded geometry and supported material textures.
Editable material maps, modular fence assets and HDRI files are linked.
If a link breaks, place the file in an `assets` subdirectory beside the project
using the original filename and reopen. Check for duplicate filenames first.

## Format and compatibility

Version 1 has an eight-byte TECTA signature, a little-endian 32-bit version,
the document and a 64-bit FNV-1a checksum covering the header and document.
The checksum detects accidental damage. It provides no authenticity guarantee.
The field order lives in `src/project/schema.rs`, `document.rs`, `assets.rs`
and the owning modules for private types. Relationships use stable object IDs.
Meshes, materials and images use file-local indices.

Keep the version 1 field order fixed. For optional plugin data, use a named
section with its own version and length-prefixed bytes, referencing objects
by stable ID. Unknown sections survive a load/save cycle. A change to required
records needs a new format version and a reader for the older layout.

Sections in use besides the main ones: `tecta.assemblies`,
`tecta.array-assets`, `tecta.ornaments`, `tecta.roofs`, `tecta.faces` (the
materials of single faces), `tecta.shapes` (soft edges, smooth shading, and
which mass is an editable copy of which object) and `tecta.fittings` (the
designs of crafted windows and their settings by name). An older build shows
painted faces in the main material, edges sharp, an original next to its copy,
and plain windows of the same size.
Ornaments are stored by their settings: a project saved by an older build shows
them with today's shapes, unless single faces of one were painted or edited.
Built-in textures are stored by name (`builtin:<name>/color` and so on), never
as files or pixels.
