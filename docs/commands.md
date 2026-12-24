# TECTA command map

Every action of the TECTA user interface, the command that does it, and when
that command arrives. The original map is based on `f7ad279` and includes
the ornament actions introduced by the dev merge `78ced11`. The command
list itself lives in one place, `src/commands/`; this file is the checklist
against which "every feature" is verified. The MCP server and the Python
script editor only translate to that list.

How to read the columns:

- **Command**: registry name. `—` means no command is planned, with the reason.
- **Undo today**: what Ctrl+Z does with the UI action before this work.
  `yes`, `no`, or `n/a` (file output, or state that only changes what the
  screen shows).
- **Stage**: `1` or `2`, the change that added the command; `UI` never a
  command (pure pointer or screen state).

MCP tool names cannot be relied on to contain dots, so the MCP layer offers
`wall.create` as `wall_create` (dots become underscores, nothing else).

## TECTA menu and project files (`src/project.rs`, `src/workspace.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| New | `project.new` | `discard_unsaved` | n/a (clears history) | 1 |
| Open… / Open backup / Recover autosave / Ctrl+O | `project.open` | `path`, `from` (`file`, `backup`, `autosave`), `discard_unsaved` | n/a | 1 |
| Save / Ctrl+S | `project.save` | `overwrite` | n/a | 1 |
| Save as… (incl. "Replace the existing project?") | `project.save_as` | `path`, `overwrite` | n/a | 1 |
| Status: active file, unsaved changes, newer autosave | `project.status` | — | n/a | 1 |
| Missing assets list after open or recovery | `project.missing_assets` | — | n/a | 2 |
| Autosave every 2 minutes (checkbox) | — a user preference, not scene work | | n/a | UI |
| AI connection (new switch) | — a client must not be able to switch its own access on | | n/a | UI |

## Top bar (`src/workspace.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Undo / Ctrl+Z | `history.undo` | `count` | n/a | 1 |
| Redo / Ctrl+Y / Ctrl+Shift+Z | `history.redo` | `count` | n/a | 1 |
| (labels in the Undo/Redo tooltips) | `history.list` | — | n/a | 1 |
| Levels button (opens panel) | — opens a panel; see Levels | | n/a | UI |
| Building button (opens panel) | — opens a panel; see Building | | n/a | UI |
| Surfaces, Assets, Materials, Place, Modules buttons | — open panels; see below | | n/a | UI |
| Camera projection: Perspective, Top, Front, Right (Alt+G/J/H/K) | `view.set_mode` (read: `view.get`) | `mode` | n/a | 2 |
| Camera switcher: editor / scene camera, preview mode, PiP | `view.set_camera` | `id` or `editor`, `preview` (`viewport`, `pip`) | n/a | 2 |
| Shading: shuffle colors, Random, Material, Shadows, Grid | `view.set_display` | `colors`, `shuffle`, `shadows`, `grid` | n/a | 2 |
| Cinematic toggle | `look.set` | `enabled` | no | 2 |
| Capture clean viewport PNG | `view.capture` | `position`, `target`, `width`, `height`, `path`, `overwrite` | n/a | 1 |
| Gizmo mode Move / Rotate / Scale (W/E/R) | — pointer mode; commands take values directly | | n/a | UI |
| Gizmo space World / Local | — pointer mode | | n/a | UI |
| Snapping steps, snap to surfaces, `[` `]` | — snapping only assists the pointer | | n/a | UI |
| Toggle inspector, Outliner / Details / Surfaces visibility | — screen layout | | n/a | UI |

## Tool rail (`src/workspace.rs`)

Select, Wall, Edge, Mass, Opening, Roof, Roof part, Array, Paint, Edit shape
and Fence switch the pointer tool (also `M`, `O`, `U`, `T`, `P`, `B`, `C`, `D`). A command does not need a
tool to be active, so switching has no command (stage `UI`). What each tool
does is listed in its own section.

## Selection, hierarchy and editing shortcuts

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Outliner list, object count badge | `object.list`, `scene.summary` | `type`, `level`, `name`, `ids`, `selected`, `limit`, `offset` | n/a | 1 |
| Outliner search | `object.list` | `name` | n/a | 1 |
| Details panel values | `object.get` | `id` | n/a | 1 |
| Click / Shift+click / box select / outliner click | `selection.set` | `ids`, `mode` (`replace`, `add`, `remove`) | no | 1 |
| Escape / click empty (deselect) | `selection.clear` | — | no | 1 |
| Selected count in the status pill | `selection.get` | — | n/a | 1 |
| Delete | `object.delete` | `ids` | yes | 1 |
| Ctrl+D duplicate | `object.duplicate` | `ids`, `offset` | yes | 1 |
| Ctrl+G group / Placement panel "Group" | `object.group` | `ids` | yes | 1 |
| Ctrl+Shift+G ungroup / "Ungroup" | `object.ungroup` | `ids` | yes | 1 |
| Gizmo drag, Details Position / Rotation / Scale | `object.transform` | `ids`, `position`, `rotation_deg`, `scale`, `translate`, `rotate_y_deg` | yes | 1 |
| Wall end handles, fence point handles (moving) | `object.transform` (`translate`, `rotate_y_deg`), `wall.update`, `fence.update` | | yes | 1 |
| F (frame selection) and viewport flying / orbit / pan / zoom | — editor camera only; `view.capture` takes its own position | | n/a | UI |

## Walls (Wall tool, wall Details)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Draw straight or curved wall; New wall panel (shape, height, thickness, elevation, corner radius, arc segments) | `wall.create` | `start`, `end`, `height`, `thickness`, `elevation`, `level`, `bulge`, `segments`, `corner_radius` | yes | 1 |
| Details: Length, Height, Thickness, Elevation, Bend, Arc segments, Corner radius; endpoint drag | `wall.update` | `id`, `start`, `end`, `length`, `height`, `thickness`, `elevation`, `bulge`, `segments`, `corner_radius` | yes | 1 |
| Delete / duplicate / move wall | `object.*` | | yes | 1 |
| Detail presets (Inside / Outside / Both), baseboard, chair rail, crown, string courses, piers, frieze, panelling, cladding, coping | `wall.set_detail` | `ids`, `faces`, `preset`, `baseboard`, `chair_rail`, `crown`, `course_1`…`course_3`, `piers`, `frieze`, `panels`, `cladding`, `coping` | yes | 2 |
| Top edge bevel (all four), Edge bevel fields, Edge tool (select edges, B / Ctrl+B bevel, typed offset, wheel segments, P profile) | `wall.edges`, `wall.bevel_edges` | `id`, `edges`, `width`, `segments`, `profile`, `enabled` | yes | 2 |
| Curved-wall draw by pointer, chain drawing, Esc | covered by `wall.create` (`bulge`) | | — | 1 |

## Openings cut into walls (Opening tool, `opening_bar.rs`)

Openings are part of their wall's data (up to 8 slots), so they are addressed
by `wall` + `slot`, not by an object id.

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Click a wall to cut; head 1–5; width, height, sill, rise, count, spacing, orders, step, ring, sill ledge, louvres, balcony (out, rail), niche + depth | `opening.create` | `wall`, `at`, those fields, `face` | yes | 1 |
| Edit the picked opening (bar) / drag to slide it along and up | `opening.update` | `wall`, `slot`, fields | yes | 1 |
| Delete (button or key) | `opening.delete` | `wall`, `slot` | yes | 1 |
| Flip | `opening.update` | `face` | yes | 1 |
| Even (spread the row) | `opening.update` | `even: true` | yes | 1 |
| (read the openings of a wall) | `object.get` on the wall | | n/a | 1 |
| Padlock beside the sill (new openings keep that height) | — a script gives the `sill` itself | | n/a | UI |

## Windows & doors objects (`walls/fixtures.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| + Window / + Door on the selected wall | `fixture.create` | `wall`, `kind`, `at`, `width`, `height`, `sill`, `depth`, `align`, `frame_width`, `face`, `hinge`, `swing` | yes | 1 |
| Kind, Along, Width, Height, Sill, Depth, Align, Frame, Front face, Hinge, Swing; dragging a selected one over its wall | `fixture.update` | `id`, fields | yes | 1 |
| Style list; the settings under it; a window dragged from the Asset library | `fixture.create`, `fixture.update` | `design` (`casement`, `tracery`, `rose`, or `plain`), `settings` (by key, as `object.get` lists them) | yes | 1 |
| Anchor X/Y/Z (imported assets only) | `fixture.update` | `anchor` | yes | 1 |
| Delete / duplicate | `object.*` | | yes | 1 |

## Floors, ceilings, roofs (Surfaces panel, Roof tool)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Floor tab: Wall boundary (room) or Manual polygon, thickness, elevation offset, Add | `floor.create` | `level`, `room` or `polygon`, `thickness`, `offset` | yes | 1 |
| Ceiling tab: section Flat / Cathedral / Barrel / Tray, height, rise, axis, edge extensions, Flush | `ceiling.create` | `level`, `room` or `polygon`, `shape`, `height`, `rise`, `turn`, `extensions`, `thickness` | yes | 1 |
| Roof tab, Roof tool click or drag: all roof shapes (incl. dome, onion, spire, finial, cross facing), covering, gables, overhang, pitch or height, axis, trim (fascia, ridge, gutters) | `roof.create` | `level`, `room` or `polygon`, `shape`, `overhang`, `pitch` or `rise`, `bulge`, `finial`, `turn`, `fascia`, `ridge`, `gutters`, `thickness`, `offset`, `style` (`built` or `solid`), `covering`, `gabled` | yes | 1 |
| Click an end label; height and overhang badges | `roof.update` | `id`, `end_at` ([x, z] on the edge) with `end` (`gable`, `clipped`, `hip`); `pitch` or `rise`; `overhang` | yes | 1 |
| Apply (edit selected) | `floor.update`, `ceiling.update`, `roof.update` | `id`, the fields above | yes | 1 |
| Add copy | `floor.create` … with `polygon`, or `object.duplicate` | | yes | 1 |
| Remove on Apply (stair openings) | `floor.update`, `ceiling.update` | `drop_holes` | yes | 1 |
| Room / building outline list with areas | `scene.summary` (`rooms`, `outlines`) | | n/a | 1 |
| Live preview, Cancel, Close, Roof tool "Drag on" and "Fit to matching wall outline" | — panel preview and pointer aids | | n/a | UI |
| Roof height handle drag | `roof.update` | `id`, `offset` | yes | 1 |

## Roof parts (Roof part tool, `roof_part_bar.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Place dormer, cross gable, chimney, skylight; width, wall height, depth/length, over, pitch | `roof_part.create`, `roof_part.update` | `roof`, `at` or `slot`, `kind`, `width`, `height`, `depth`, `pitch` | yes | 2 |
| Delete part | `roof_part.delete` | `roof`, `slot` | yes | 2 |

## Masses (Mass tool, `mass_bar.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Draw block or prism; H, sides | `mass.create` | `shape`, `center`, `size` or `radius`, `sides`, `rotation_deg`, `height`, `level` | yes | 1 |
| Townhouse "Create + frame" | `townhouse.create` | `origin`, width, depth, storeys, floor height, bays, window ratio, bay window, roof rise, dormers, steps, trim, railings, front fence, chimneys, mirror | yes | 1 |
| Townhouse "Update" | `townhouse.update` | `id`, fields | yes | 1 |
| Townhouse "Reset" | `townhouse.create` defaults | | n/a | 1 |
| Move / rotate / scale / delete / duplicate a mass | `object.*` | | yes | 1 |
| Push/pull (1), Extrude (2), Inset (3), Taper (4), Bevel (5), Loop cut (6, Ctrl+R), Apply, on masses and wall faces | `mass.push_pull`, `mass.extrude`, `mass.inset`, `mass.taper`, `mass.bevel`, `mass.loop_cut` | `id`; `face` (mass face or wall panel) or `side` (whole wall face); `edge`; `distance`, `amount`, `factor`, `width`, `segments`, `cuts`, `at` | yes | 2 |
| Face grid: Divide, Recess array | `mass.face_grid` | `id`, `face`, `mode` (`divide`, `recess`), `cols`, `rows`, `ratio`, `depth` | yes | 2 |
| Inspect (I), face measurements | `mass.inspect` | `id`, `face`, `offset`, `limit` | n/a | 2 |
| Frame mass | — moves the editor camera only | | n/a | UI |

## Editing a shape (Edit shape tool, `shape_bar.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Drag points, edges or faces; gizmo W / E / R | `mass.transform` | `id`; `points`, `edges`, `faces`; `move`, `rotate`, `scale`, `pivot` | yes | 1 |
| Pull out, Cut, Merge, Round, Flatten, Fill, Remove | `mass.edit` | `id`, `op` (`extrude`, `cut`, `merge`, `round`, `flatten`, `fill`, `remove`); `points`, `edges`, `faces`; `distance`, `width`, `segments` | yes | 1 |
| Soft edges, Smooth | `mass.finish` | `id`, `round`, `smooth` | yes | 1 |
| Make an editable copy | `object.editable_copy` | `id` | yes | 1 |
| Bring original back | `object.bring_back` | `id` | yes | 1 |

Numbers of points, edges and faces come from `mass.inspect`. An edit can
renumber them: the answer names what is picked afterwards under `picked`.

## Ornaments (Asset library, Ornament panel, `ornament_bar.rs`, `ornament/place.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Drag a part (kinds below) from the Asset library onto a wall, roof or floor | `ornament.kinds`, `ornament.create` | `kind`, `at`, `to`, `rotation_deg`, `lift`, `level`, `settings` | yes (placement) | 2 |
| Ornament panel: the selected one's dimensions, profiles and pattern | `ornament.update` | `id`, `settings` | yes | 2 |
| Assign main or secondary ornament material | `material.assign` | `ids`, `material`, `slot` | yes | 1 |
| Drag it over surfaces; From floor, Size; move, rotate, scale, delete or duplicate | `object.*` | see Selection and hierarchy | yes | 1 |
| Edit ornament faces and convert to a free mass | mass face edit commands above | `id`, face or edge, amount | yes | 2 |

The kinds are read from the parts' own tables, so `ornament.kinds` is the full
and current list, with every setting's key, range and default. A kind's name is
given in lower case. "Second material" is what `material.assign` with
`slot: "secondary"` paints, where the part's settings give it one. A part made
by `ornament.create` gets materials that suit it. Tracery and rose windows
belong in a wall: use `fixture.create` with `design`. The kind `window` makes
the same stonework standing by itself, as in older projects.

| `kind` | In the library | Second material |
|---|---|---|
| `spire` | Spire | — |
| `buttress` | Flying buttress | — |
| `vault` | Rib vault | — |
| `window` | — (commands only) | Glass (when glazed) |
| `balcony` | Balcony (`style` iron or stone) | Iron (iron style) |
| `frenchwindow` | French window | Glass (when glazed) |
| `dormer` | Stone dormer | Glass (when glazed) |
| `dome` | Slate dome | Lead |
| `cornice` | Cornice | — |
| `console` | Console | — |
| `garland` | Garland | — |
| `shoparch` | Shop arch | Glass (when glazed) |
| `awning` | Awning | Stripes (when striped) |
| `signband` | Sign band | Board |
| `chimney` | Chimney stack | Pots (when it has pots) |
| `clock` | Clock | Clock face |

`radius` curves a balcony, French window, cornice, garland, shop arch, awning
or sign band onto a curved wall.

To mirror a part, use `array.create` with `kind: "mirrored"` (or + Mirrored
in the Modules & Arrays window).

## Stairs (stair bar, `stair_bar.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Draw straight or spiral stair | `stair.create` | `kind`, `foot`, `direction_deg`, `level`, `width`, `height`, `steps`, `tread`, `solid`, `rail`, `left`, `right`, `clockwise` | yes | 1 |
| Kind, width, height, steps, tread, solid, rail style, Left, Right / Outer, Clockwise | `stair.update` | `id`, fields | yes | 1 |
| Fit storey | `stair.update` | `fit_storey: true` | yes | 1 |
| Cut floor above | `stair.cut_floor` | `id` | yes | 1 |

## Fences and railings (Fence tool and "Fence & railing" window)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Draw a path; Finish | `fence.create` | `points`, `style`, `height`, `spacing`, `closed`, `elevation`, `level` | yes | 1 |
| Style, height, spacing, elevation, closed loop, point X/Z, insert (+) and remove (×) point | `fence.update` | `id`, fields, `points` | yes | 1 |
| Post / Panel / Corner / End library pieces | `fence.set_pieces` | `id`, `post`, `panel`, `corner`, `end` (asset paths; empty clears) | yes | 2 |
| Cancel draft | — pointer draft only | | n/a | UI |

## Arrays and modules (Array tool, "Modules & Arrays" panel)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Array tool: Line / Ring / Along wall, count, step, turn, rise, full circle, spacing, fill, Make copies | `array.make` | `ids`, `mode`, `count`, `step`, `centre`, `angle`, `rise`, `full_circle`, `path`, `spacing`, `fill` | yes | 2 |
| Editable arrays: + Linear / Vertical / Mirrored, edit, Make real | `array.create`, `array.update`, `array.dissolve` | `ids` or `id`, `kind`, `count`, `spacing`, `vertical_spacing`, `mirror_axis`, `mirror_offset` | yes | 2 |
| Modules: save selection, place, place as array, delete | `module.list`, `module.save`, `module.place`, `module.delete` | `ids`, `name`; `module`, `at`, `level`, `as_array`; `confirm` | placing yes, library no | 2 |

## Asset library (Assets panel, `library.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Register / drop a file, search, category, tags, metres per unit, Z up, Auto, wall-opening metadata, anchor, Reload, Unregister | `asset.register`, `asset.list`, `asset.update`, `asset.load`, `asset.unregister` | `path`; `search`; `category`, `tags`, `metres_per_unit`, `z_up`, `auto_units`, `opening`, `width`, `height`, `sill`, `depth`, `anchor`; `reload`; `confirm` | no | 2 |
| Drag a preview onto the level, or onto a wall as a window or door | `asset.place` | `path`; `point`, `mode`, `normal`, `offset`, `rotation_deg`, `keep_world_up`, `level`; or `wall`, `along`, `face` | yes | 2 |

## Materials (Materials panel, `materials.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Swatch list | `material.list` | — | n/a | 1 |
| Assign Exterior / Interior / Top / Bottom / Frame / Glass / to selected; drag a swatch onto an object | `material.assign` | `ids`, `material`, `slot` | yes | 1 |
| Per-assignment Tile, Rotation, Scale, Offset | `material.assign` | `tiling`, `rotation_deg`, `scale`, `offset` | yes | 1 |
| Clear | `material.clear` | `ids`, `slot` | yes | 1 |
| Paint tool: one face, pattern Size and Turn, Remove | `material.assign`, `material.clear` | `ids`, `face` (from `mass.inspect`) or, for walls, `part` (`start`, `end`, `top`, `bottom`, `reveals`); for windows with a design, `part` (`stone`, `metal`, `cloth`) | yes | 1 |
| + New | `material.create` | `name`, properties | **no → added** | 1 |
| Duplicate | `material.create` | `copy_of` | **no → added** | 1 |
| Name, base color, roughness, metallic, opacity, alpha mode, cutoff, emissive, strength, scale, six texture maps | `material.update` | `id`, properties | **no → added** | 1 |
| Delete | `material.delete` | `id` | **no → added** | 1 |
| Regenerate UVs / Restore imported UVs | `asset.set_uv` | `ids`, `auto` | yes | 2 |

## Interior placement panel (`placement.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Placement mode, keep world up, offset, rotate | `placement.update` | `ids`, `mode`, `offset`, `rotation_deg`, `keep_world_up` | yes (on a placed object) | 2 |
| Place at cursor, Duplicate & place (Ctrl+Shift+D), stamp, R rotate, Cancel | `placement.place` (duplicate: `object.duplicate` first) | `id`, `point`, `normal`, `mode`, `offset`, `rotation_deg`, `keep_world_up` | yes | 2 |

## Levels and building (`levels.rs`, `workspace/floors.rs`, `building.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Level list | `level.list` | — | n/a | 1 |
| Select level (panel, lift arrows, Page Up/Down) | `level.set_active` | `id` | panel yes, lift no | 1 |
| On / Off visibility, Isolate, floors above (eye) | `level.update` `visible`; `level.view` `isolate`, `show_above` | | panel yes, eye no | 1 |
| Name, Elevation, Height, Apply level settings | `level.update` | `id`, `name`, `elevation`, `height`, `move_above` (the floors above move along) | yes | 1 |
| + Level, Add floor above, Duplicate level | `level.create` | `name`, `elevation`, `height`, `copy_of` | yes | 1 |
| Delete level and its contents | `level.delete` | `id` | yes | 1 |
| Building filters: Full / Exterior / Partial, interiors per level and room, hide walls / ceilings, hide selected, clear | `building.set_view` | `mode`, `level`, `room`, `show`, `hide_walls`, `hide_ceilings`, `hide`, `clear_hidden` | n/a | 2 |

## Lights (`lighting/ui.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| + Light (all kinds), place lights section | `light.create` | `kind`, `position`, `look_at`, fields below | yes | 1 |
| Kind, enabled, shadows, temperature or color, intensity, unit, range, source radius, inner/outer cone, width, height | `light.update` | `id`, fields | yes | 1 |
| Use HDRI environment, Browse, clear, rotation, intensity, sky backdrop | `environment.set_hdri` | `enabled`, `path`, `clear`, `rotation_deg`, `intensity`, `sky_visible`, `reload` | no | 2 |

## Cameras (`cameras/ui.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| + Cam / + Add camera | `camera.create` | `position`, `look_at`, fields below | yes | 1 |
| Sensor preset and W × H, focal length / vertical FOV, aspect and custom ratio, near, far, depth of field, focus distance, aperture, composition guides | `camera.update` | `id`, fields | yes | 1 |
| Align to view | `camera.update` | `position`, `look_at` | yes | 1 |
| Look through, PiP preview, Editor view | `view.set_camera` | `id` or `editor`, `preview` | n/a | 2 |
| Capture from a camera | `view.capture` | `camera` | n/a | 1 |
| Editor composition guides (golden ratio, center, safe areas) | `view.set_display` | `golden_ratio`, `center`, `safe_areas` | n/a | 2 |

## Look tab (`panels.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Light presets, time, sun direction / strength / disk, exposure, tonemapper, focal length, depth of field, aperture, focus, "focus on selection", haze, light shafts, bloom, AO, contact shadows, vignette, fringing, temperature, tint, saturation, contrast, frame aspect, thirds | `look.get`, `look.set` | `preset`, one field per control, `focus_on` | no | 2 |

## Output tab: capture, export, validation

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| Capture frame | `view.capture` | | n/a | 1 |
| Export GLB / glTF / OBJ / USD / FBX; selected only, ground, merge, cameras and lights; weld, drop degenerate, merge by material | `export.run` | `format`, `path`, `selected_only`, `include_ground`, `merged`, `include_cameras_lights`, `weld`, `drop_degenerate`, `merge_by_material`, `overwrite` | n/a | 1 |
| Validate scene, click an issue to select | `scene.validate` | | n/a | 2 |

## Cloth ("Architectural cloth", `cloth/panel.rs`)

| UI action | Command | Parameters | Undo today | Stage |
|---|---|---|---|---|
| + Curtain, curtain in an opening, + Tablecloth, size, grid cells, solver values, wind, pins, support, Apply and reset, Discard | `cloth.create`, `cloth.update` | `kind`, `target`, `opening`, `position`; `id`; `size`, `cells`, `pins`, `mass`, `gravity`, `damping`, `stretch`, `bend`, `wind`, `wind_pressure`, `ground`, `support`, `no_support`, `support_shape` | yes | 2 |
| Start / Pause | `cloth.simulate` | `id`, `run`, `wait_seconds` | no | 2 |
| Reset / Bake mesh | `cloth.reset`, `cloth.bake` | `id` | yes | 2 |

## Behaviour of the stage 2 commands

- **Not on the undo stack**, as in the editor: `look.set`,
  `environment.set_hdri`, `building.set_view`, `view.*`, `cloth.simulate`,
  the asset library (`asset.register`, `update`, `load`, `unregister`) and
  `module.save` / `module.delete`. They are session commands, so `batch`
  refuses them. A command-side undo would overwrite later changes made in
  the panels. Removing a library entry or a saved module needs
  `confirm: true`.
- **Face, edge and panel numbers** (`mass.inspect`, `wall.edges`, roof part
  `slot`, opening `slot`) describe the object as it is now; read them again
  after an edit. Distances are world metres whatever the object's scale, and
  a result's `applied` is what the editor's own limits allowed.
- **Wall faces**: `side` changes the whole face (connected walls follow a
  push/pull; extrude grows a new mass); `face` is a panel made by inset or
  loop cut. Panels need a straight wall without openings, bevels or trimmed
  faces, as in the Mass tool.
- **Meshes** follow a command on the next frame. `asset.load` waits for an
  import; `asset.place` answers `not_ready` before it has finished.
  Fitting cloth to a target and `look.set` `focus_on` use what the viewport
  has built.
- **Objects from arrays** get new ids when an editable array is made real;
  the editor gives its generated members new ids on every change as well.

## Only in commands

| Command | Why |
|---|---|
| `batch` | Runs a list of scene edits as one undo step, all or nothing. Later steps can refer to earlier results as `"$0"` (the id made by step 0) or `"$name"` (step given `"as": "name"`). |
| `view.get`, `wall.edges`, `ornament.kinds`, `module.list`, `asset.list` | Read what the panels show. |
| `scene.summary` | One call for levels, object counts, rooms, building outlines and project state. |

## Commands from a Python script

A script calls a command as `tecta.wall.create(start=[0, 0], end=[4, 0])` or
`tecta.call("wall.create", ...)`; a parameter that is a Python keyword takes an
underscore (`from_`). The whole run is one undo step, and a run that fails or
is stopped is taken back like a failed `batch`. Edits to what is not on the
undo stack (see "Behaviour of the stage 2 commands") stay. `history.undo`, `history.redo`, `project.new` and
`project.open` are refused (`not_allowed_in_script`). While a script runs, an
MCP client gets `script_running` for anything but reads and `view.capture`.
