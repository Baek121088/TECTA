# TECTA user guide

All lengths are metres. Y is up. Every object has a stable ID, so undo,
saving and export keep track of it.

## Workflow

New here? The card on an empty scene lists the first steps. **F1** opens a
list of every action with its keys: type what you want to do and press Enter.

1. **Floors.** Use the **Floors** panel at the left (+ adds one, Page Up /
   Page Down step through them) to move between storeys; walls and openings snap to the active floor's height.
2. **Walls.** Pick **Wall** and click or drag endpoints; Esc ends the run.
   Straight and arc walls join automatically. Select a wall to edit its
   thickness, height, layers and details in the inspector.

   *Height:* the badge above a selected wall shows its height. Drag it up or
   down, or click it to type a number and choose what follows: **Selected
   walls**, **Joined walls**, or **Whole floor and above**, which also moves
   the floors above with their walls, windows and roofs.
   Ctrl+Up / Ctrl+Down does the same in steps of the snap setting.
3. **Blocks.** **Block** (M) draws solid shapes; **Push/Pull** (1), **Inner
   frame** (3) and **Cut across** (Ctrl+R) shape them into panels, on straight
   and on curved walls.
   Shift+click takes several faces and works on all of them at once; Alt+click
   takes every face that carries on from the one clicked.
4. **Openings.** **Opening** (O) cuts windows, doors, niches and oculi into
   walls; the row above the tools sets the type and head shape. An opening goes where the
   pointer is, at any height, also above another one, and catches the height of
   the others on the wall. Set a height and close the **padlock** beside it to
   have all new ones at that height.
5. **Floors, ceilings and roofs.** Pick **Roof** (G) and click a building:
   the roof shows under the pointer first and goes on its top storey. It
   follows the walls from then on. See [Roofs](#roofs). **Roof part** (U)
   adds dormers, cross gables, chimneys and skylights; each shows see-through
   on the roof before you click.
6. **Stairs, fences and furnishings.** Stairs fit the storey height and have
   no railing until you choose one in the stair bar. **Fence** (P) draws railing
   paths. Import models into the library and place them on floors, walls or
   ceilings.
7. **Repeat.** **Repeat** (T) repeats the selection in a line, a ring or along
   a wall; the copies stay together, can be changed later and can be mirrored or stacked.
8. **Materials, lights and cameras.** Pick materials from a grid of rendered
   balls and drag them onto objects. See [Libraries](#libraries). Add sun, point and spot lights or a sky picture, and save
   cameras with composition guides.
9. **Check.** **Output › Problems** lists shapes with empty or inside-out triangles
   or doubled points, and missing materials or pictures. Click an
   issue to select the object.
10. **Export.** Open **Output › Export**, choose a format and a path, then
    export. Optional clean-up joins doubled points, drops empty
    triangles and merges parts by material, in the exported copy only.

Click **TECTA** at the top left for **New**, **Open…**, **Save**, **Save as…**
and recent projects. Open and Save as use the Windows file window; a `.tecta`
file can also be dropped on TECTA. If something is not saved yet, TECTA asks
first. See
`project-files.md` for saving and recovery.

## Updates

When TECTA starts it looks on GitHub for a newer version. If there is one, a
window asks what to do:

- **Update now** downloads it while you go on working. Then **Restart and
  update** closes TECTA, puts the new version in place and opens your project
  again. If something is not saved yet, TECTA asks first.
- **Later** asks again at the next start.
- **Skip this version** stays quiet until the version after it.

**TECTA** menu > **Check for updates…** looks at once; **Check at every start**
turns the question at the start off. Projects, exports and captures are never
touched. If an update fails, the version you have stays.

## Roofs

One roof covers a whole building, also an L, T, U or irregular plan: its
slopes meet in proper ridges, hips and valleys, so no separate roofs have to
be laid over each other.

With a roof selected:

- **Height** (badge at the top): drag up or down. It changes the pitch, or the
  rise when the roof is set by height or is a mansard.
- **Overhang** (badge at the eaves): drag away from the wall.
- **Ends** (a label at each end): click to go through gable, clipped gable
  and sloped. **Reset changed ends** in the panel puts them back.

Hold Ctrl for free movement. Each drag or click is one undo step.

**Edit roof** opens the panel: shape, covering (slate, clay tile, shingle,
standing seam or smooth), ends, dimensions and trim. **Automatic** suits any
plan. **Mansard** with **Gables** makes a barn roof.

- The primary material lies on the roof, the secondary on its boards, soffits
  and dormer walls. Without materials it has the colours of its covering.
- A gable is made of the wall below it and takes that wall's outside material,
  but not its cladding relief.
- Tiles get larger on very large roofs to keep the view fast, and roofs over
  250 m² show without them while a handle is dragged.
- Drag from corner to corner to draw a roof where there are no walls.
- Roofs of older projects stay plain solids. **Rebuild with tiles and boards**
  in the panel turns one into a built-up roof.
- Flat roofs, domes and spires are plain solids.

## Libraries

**Asset library** (Ctrl+Space) shows your models as pictures drawn from their
meshes. **+ Add models…** picks files; drag a tile into the view to place it.
Filter by category or search, and change the size of the tiles.

It also has TECTA's own crafted windows: a casement window with its surround,
a tracery window and a rose window with stained glass. Drag one onto a wall: a
preview shows where it goes, and the wall opens for it in its own shape. To
move a window later, select it and drag it along or up the wall. A crafted window is made anew for
every size and wall, so panes, stones, mouldings and railings are divided
again and never stretched, and its stone stands in front of the wall's
cladding. The **Windows & doors** panel sets its size, how far it is open, and
what it has: surround, cornice, sill, fanlight, panes, guard and curtains. The
list at the top of that panel changes a plain window into a crafted one and
back. Frame, stone, iron and curtains each take a material of their own: paint
them with **Paint** (C).

**Doors, windows, signs, railings, lighting, garden and fittings** for the
outside of a building come with TECTA: 162 finished models in European styles.
**Medieval**, **Classic** (1700s to early 1900s) and **Modern** at the top of
the library show one time only. Drag a door or a window onto a wall and the
wall opens for it; signs, lamps and shutters stay on the wall, and railing
panels can fill a **Fence**. 29 of them are made from CC0 models by Poly Haven,
and four from works in the Cleveland Museum of Art (see
`library-models.txt` and `library-textures.txt` in `THIRD-PARTY-LICENSES`); all
may be used commercially. They belong to TECTA: a project keeps only their names,
so give it to others who have TECTA too, or export it.

**Ornaments** are in the same library: spire, flying buttress, vault, balcony,
French window, stone dormer, dome, cornice, console, garland, shop arch,
awning, sign band, chimney stack and clock. Drag one into the view. Those for a
wall stand on the wall under the pointer and catch the middle of windows and
walls, the top of the wall and the height of others like them; a chimney or
spire sinks into the slope of a roof; the rest stand on the floor, and R turns
them. Drag a selected ornament to move it the same way, with Ctrl for free
movement. The **Ornament** panel sets how high it is, its size and its parts.

**Materials** (Ctrl+M) shows each material on a ball. Drag one onto an object,
or double-click it for the selection. **Ready-made** adds stone, roofing, wood,
metal, paint, glass and ground materials to start from; those under **With
texture** have real joints, grain and relief, and 28 of them are photographed
and measured from real wood, stone, plaster, brick, cloth and metal (CC0). A
wall's cladding takes the material of the side it is on.

**Paint** (C) puts the picked material on single faces: click one, or hold and
drag over several. Choose how far a click reaches: **Face** (1), **Connected**
(2, for example a building's whole outside) or **Object** (3). The pointer
shows the result first. **Remove** (N) takes paint off, Alt+click picks up the
material under the pointer, and R turns its pattern by 90°; **Size** and
**Turn** in the bar set it exactly. Paint stays on its faces when you go on
shaping them.

**Move pattern** (V, in the same bar) lays a texture where you want it. Click
a painted face, then drag the pattern itself to slide it, the corner of its
frame to size it, and the round handle to turn it. **Fit to face** puts one
repeat over the whole face, **No cut tiles** makes the repeats come out even,
**Turn 90°** and **Reset** do what they say.

## Light and view

**Cinematic** (F10) starts as a clear, sunny morning; the **Look** page has
other times of day and all its settings. With **Shadows** (Shift+S) off
everything shows flat in its own colours, with no dark side. The **grid**
(Shift+G) is as large as what you have built and turns off with the button
beside Shadows.

**+ Cam** places a camera. While you look through it, every tool works on what
you see; moving the view waits until you return to the editor's own. **PiP**
shows the camera in a corner instead, beside the view you work in.

## Editing a shape

**Edit shape** (D) moves the corners, edges and faces of a block. Pick
**Points** (1), **Edges** (2) or **Faces** (3), then drag what you click, or
use the handles to move (W), turn (E) or size it (R). Shift+click picks more, a
box takes all it covers, the far side too, and Alt+click or a double click
takes everything that carries on. Ctrl+A picks everything. The buttons in the bar work on what is picked:

- **Pull out** draws a new part out of faces. Shift+dragging the handles does
  the same by hand.
- **Cut** divides: all the way round from one edge, or across the faces
  between several edges or points.
- **Merge**, **Flatten**, **Fill** (closes holes), **Remove** (Delete) and
  **Round** (rounds edges for good).
- **Soft edges** rounds every sharp edge a little, as real edges are, and
  **Smooth** shades slight turns as one curve. Both can be changed at any time.

Walls, roofs, floors, stairs, ornaments and placed models follow their own
settings, so the tool first offers **Make an editable copy** (Enter). The copy
takes their place with the same shape and materials; the original is kept, out
of sight, and **Bring original back** returns it. The fine slates and tiles of
a roof become a slate or tile material on the copy. Windows, doors and fences
are changed by their settings only.

## Export formats

| Format | Contents |
| --- | --- |
| GLB / glTF | Object hierarchy, PBR materials and textures, cameras and lights. Best for Unreal, Unity, Godot and Blender. |
| OBJ + MTL | Meshes and materials with texture PNGs; objects separate or merged. |
| USD (.usda) | UsdPreviewSurface materials, textures, cameras and lights. For Omniverse, Houdini, Maya and Blender. |
| FBX 7.4 | Object hierarchy, Phong materials with texture PNGs, cameras and lights. For Maya, 3ds Max, Unreal, Unity and Blender. |

Textures are written as PNG files next to the exported file (in
`<name>_textures/`), except GLB, which embeds them.

## AI connection (MCP)

An AI client on the same computer can read and edit the running scene, look
at it through viewport captures and undo what it did.

1. Start TECTA.
2. Click **TECTA** at the top left and turn on **AI connection**. It is off
   by default and remembered. Off means TECTA listens on nothing.
3. Register `tecta.exe --mcp` in the client, once, with the full path of your
   `tecta.exe`. The client starts it; it opens no window and passes the calls
   to the running TECTA.

**Claude Code**

```
claude mcp add --scope user tecta -- "C:\path\to\tecta.exe" --mcp
```

**Codex** (`~/.codex/config.toml`)

```toml
[mcp_servers.tecta]
command = 'C:\path\to\tecta.exe'
args = ["--mcp"]
```

**Antigravity** (`~/.gemini/config/mcp_config.json`; in the app or IDE, open
it from the MCP Servers settings)

```json
{
  "mcpServers": {
    "tecta": { "command": "C:\\path\\to\\tecta.exe", "args": ["--mcp"] }
  }
}
```

The tools are listed even when TECTA is closed or the switch is off; a call
then answers that TECTA has to be started or the switch turned on.

What to know:

- While the switch is on, any program running under your Windows account can
  drive TECTA, including saving and exporting files. TECTA listens on
  `127.0.0.1` only, requires a secret kept in
  `%LOCALAPPDATA%\TECTA\mcp.json`, and drops web browser requests.
- Every edit is one undo step (Ctrl+Z works on it), and a `batch` call is one
  step, all or nothing. Opening, saving, exporting and new projects are not
  undoable. Use `overwrite: true` to replace an existing output, including
  the active project when calling `project_save` or `project_save_as`.
  Those save commands also require confirmation when a recovery autosave
  is pending for the destination, even if the primary file is missing.
  Use `discard_unsaved: true` to open or start a project over unsaved
  changes. The [command map](commands.md) lists supported actions.
- Commands wait while you hold the left mouse button in TECTA.
- Relative paths are relative to TECTA's working folder; give full paths.
- Captures use the draft viewport rendering without the editor's helpers.
- [commands.md](commands.md) maps every action in the UI to its command.

## Python scripts

**TECTA** menu > **Python script…** opens an editor for scripts that build and
edit the scene with the same commands AI clients use (see
[commands.md](commands.md)).

Scripts run with your own Windows permissions: they can read, change and delete
your files like any program. Run only scripts you wrote or trust.

TECTA does not include Python. It uses Python 3.8 or newer installed on this PC
(the `py` launcher, else `python` on `PATH`; set the `TECTA_PYTHON`
environment variable to a `python.exe` to choose another). Without one, Run
says so. Installed packages can be imported.

```python
import tecta

for i in range(4):
    wall = tecta.wall.create(start=[0, i * 3], end=[6, i * 3], height=3)
    tecta.opening.create(wall=wall["id"], at=3, width=1.2, height=1.4, sill=0.9)
print(tecta.scene.summary()["objects"])
```

A command is called by its name with its parameters as keyword arguments, and
returns its result. One that fails raises `tecta.Error` (`code`, `message`,
`param`) and changes nothing; catch it to go on.

- **Run** (F5, or Ctrl+Enter in the text) starts the script in a process of its
  own, so TECTA stays usable. `print` and errors appear under **Output**.
- An error shows its line number and the line is marked.
- **Stop** (Shift+F5) ends the script at once, also in an endless loop, along
  with any process it started.

**One run is one undo step.** When a script ends normally, Ctrl+Z undoes all
of it. When it ends with an error or a non-zero exit code, or is stopped, its
scene edits are undone at once, as a failed `batch` is: the scene is as before
the run. Redo (Ctrl+Y) brings them back as one step, in place of older steps
Redo still held; any new edit drops it. What is not on the undo stack is not taken back: files written
(project save, export, capture, the script's own files), Look and HDRI
settings, view and building filters, cloth simulation, the asset library and
saved modules. A project saved by a script before it failed holds what the
scene had then.

What you edit by hand while a script runs (gizmo, tools, panels, Delete)
belongs to that run: it is part of the same undo step, and if the run fails or
is stopped it is **undone too**, along with the script's edits. The script
window says so while it runs, and Redo brings both back together. A number
still being typed when a run fails or is stopped is taken as entered and goes
with it. Wait for the script to end if you want to keep your work apart.

While a script runs, Undo and Redo do nothing, New, Open and Save are refused until it
ends, autosave pauses, and AI clients can only read. A script cannot use
`history.undo`, `history.redo`, `project.new` or `project.open`; its own
`project.save` writes the scene as it is at that moment.

**Where files go.** A saved script runs in its own folder, so a relative path
such as `open("list.csv", "w")` writes beside it. A script that has not been
saved runs in the `scripts` folder next to TECTA's `projects` folder (the one
the path field suggests), or in `tecta-scripts` in the Windows temporary folder
if that one cannot be made.

**Files.** Type a path (a `.py` file) and press **Open** or **Save as**;
**Save** (Ctrl+S in the text) writes the current file. Replacing another file,
or one changed outside the editor, asks first, and so does dropping unsaved
text for **New** or **Open**. Text not yet saved is also kept while you type
(in `%LOCALAPPDATA%\TECTA\script-drafts`) and comes back when TECTA starts
again. A saved script can import files beside it.

**Outside TECTA.** `python\tecta.py` in the package is the module scripts
import. Put it beside your own script to drive a running TECTA from any Python;
this needs **AI connection** on, and each command is then its own undo step.

## Shortcuts

**F1** shows and searches all of them, and runs the one you click.

| Keys | Action |
| --- | --- |
| Q, L, G, O, U | Select, Wall, Roof, Opening, Roof part |
| M, S, P, B, T | Block, Stair, Fence, Round edges, Repeat |
| C, D | Paint materials, Edit shape |
| 1 – 6 | Choose the kind in the current tool |
| Enter / right-click, Esc | Finish; end or cancel |
| W / E / R | Move, turn or size with the handles |
| X, V | The world's directions or the object's own, snap to surfaces |
| [ / ], Ctrl (hold) | Change the snap step, move without snapping |
| Arrows, Ctrl+Up / Ctrl+Down | Nudge; raise, or make walls taller or shorter |
| Ctrl+Z / Ctrl+Y | Undo / redo |
| Ctrl+C / Ctrl+X / Ctrl+V | Copy / cut / paste, also onto another floor |
| Ctrl+D, Ctrl+Shift+D | Duplicate, duplicate and place (Shift+click to stamp) |
| Ctrl+G / Ctrl+Shift+G | Group / ungroup |
| Delete | Delete the selection or the picked part |
| Click, drag, Shift+click | Select, box select, add or remove; also faces, edges and points in Block, Round edges and Edit shape |
| Alt+click | There: everything that carries on from it |
| Ctrl+A / Ctrl+Shift+A | Select all / similar |
| Ctrl+I / Ctrl+Q | Invert the selection / select nothing |
| H / Shift+H / Ctrl+H | Hide / hide everything else / show all |
| Right mouse drag | Fly around (WASD to move, Q / E down / up) |
| F / Home | Frame the selection / everything |
| Alt+G / Alt+J / Alt+H / Alt+K | 3D view / top / front / right view |
| Page Up / Page Down | Next / previous floor |
| Shift+V, Shift+S, Shift+G | Floors above, shadows, grid |
| F9 / F10 | Capture a picture / cinematic look |
| Ctrl+Space, Ctrl+M | Asset library, Materials |
| Ctrl+L, Ctrl+F | Building levels; floors, ceilings and roofs |
| Ctrl+Shift+B / P / M | Building view / placement / saved groups |
| F4, F6 / F7 / F8 | Inspector, its Details / Look / Output pages |
| F5 | Python script; in its window F5 / Shift+F5 run / stop |
| Ctrl+N / Ctrl+O | New / open |
| Ctrl+S / Ctrl+Shift+S | Save / save as |

The footer shows the keys of the tool in hand.

**The window.** Tools are along the bottom, with the options of the chosen tool
in a row above them. **Building** (levels, visibility, surfaces) and **Library**
(assets, materials, saved groups, placement) in the header open a drawer on the left.
The inspector on the right lists the scene by floor and holds the settings of
what is selected, the look and the export; drag its left edge to resize it, or
hide it with F4 or the button at the top right.
