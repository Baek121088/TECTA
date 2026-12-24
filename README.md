<h1 align="center">TECTA</h1>

<p align="center">
  <b>Draw a building in metres. Light it like a film set. Take it into your game engine.</b><br>
  A free, open-source architectural editor for Windows, written in Rust.
</p>

<p align="center">
  <a href="https://github.com/Baek121088/TECTA/releases/latest"><img alt="download" src="https://img.shields.io/github/v/release/Baek121088/TECTA?label=download&color=2f6fd0"></a>
  <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-444">
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-444"></a>
  <a href="https://discord.gg/YERpe9RBXU"><img alt="Discord" src="https://img.shields.io/badge/Discord-join-5865F2?logo=discord&logoColor=white"></a>
  <a href="https://www.youtube.com/@BAEK_19nm"><img alt="YouTube" src="https://img.shields.io/badge/YouTube-BAEK__19nm-FF0000?logo=youtube&logoColor=white"></a>
</p>

<p align="center"><b>English</b> · <a href="README.ko.md">한국어</a></p>

![A round corner building with a slate dome, lit at dusk, made in TECTA](docs/images/hero-night.jpg)

<p align="center"><sub>Built with TECTA's own commands and photographed in its viewport. See <a href="#this-building">how it was made</a>.</sub></p>

## Why TECTA

**A building stays a building.** Walls, storeys, roofs and openings are kept as what
they are, not as loose triangles. Make a storey taller and everything above moves
along. Move a window and the wall closes behind it.

**Roofs that work on any plan.** Click a building and it gets one roof with proper
ridges, hips and valleys, real tiles or slates, and handles for height and overhang.

**162 finished pieces included.** Doors, windows, signs, railings, lamps and street
furniture in medieval, classic and modern European styles, with scanned materials.
Drag a door onto a wall and the wall opens for it.

**What you see is the picture.** Time of day, sky, lamps, exposure and cameras are
all in the viewport. Press F9 to capture it.

**People, scripts and AI share the same commands.** 114 tools over MCP for AI
clients such as Claude Code or Codex, the same ones from Python, and Ctrl+Z works
on what they did.

**It is yours.** MIT licence, no account, no data collected. Projects are files on
your own PC.

![The TECTA editor with the building open](docs/images/editor.jpg)

| A clay roof with real tiles | The material library |
| --- | --- |
| ![A clay roof with real tiles](docs/images/roof.png) | ![The material library](docs/images/materials.png) |

## Who it is for

| You are | TECTA helps you |
| --- | --- |
| **A game or environment artist** | make a street of believable buildings and export GLB, glTF, FBX, USD or OBJ to Unreal, Unity, Godot or Blender |
| **An indie developer** | get real doors, windows and roofs without modelling each one |
| **An architect or student** | try out a massing or a façade in metres and show it in good light |
| **A film or animation maker** | build a set, place cameras and find the shot early |
| **A tinkerer** | generate buildings from Python, or let an AI client build beside you |

TECTA is not a BIM or construction drawing program: no plans to scale, no
quantities, no IFC.

## This building

<p align="center">
  <img src="docs/images/hero-day.jpg" width="49%" alt="The whole building by day">
  <img src="docs/images/dome.jpg" width="49%" alt="The slate dome and dormers">
  <img src="docs/images/balconies.jpg" width="49%" alt="Half-round stone balconies between paired columns">
  <img src="docs/images/street.jpg" width="49%" alt="The café on the ground floor">
</p>

A French corner building rebuilt from a single photograph. An AI client worked out
the camera of the photo and placed every wall, column, balcony and lamp through
TECTA's commands: more than 6,500 objects in one project, with
the street around it. The pictures are captures of the
TECTA viewport; only a few specks in the sky were retouched.

## Download

**[Get the latest version](https://github.com/Baek121088/TECTA/releases/latest)**

- **`tecta-<version>-setup.exe`** (recommended) installs TECTA for you alone, without
  administrator rights, adds it to the Start menu and opens `.tecta` files with it.
  Remove it in Windows **Settings › Apps**; your projects stay.
- **`tecta-<version>-windows-x64.zip`** needs no installation: unzip it and start
  `tecta.exe`.

You need Windows 10 or 11, 64-bit, and a GPU that supports DirectX 12 or Vulkan.

> [!NOTE]
> This is an early demo: expect rough edges and keep copies of your work. The
> interface is in English. The program is not code-signed, so Windows may ask before
> it starts; see [SECURITY.md](SECURITY.md).

When a newer version is out, TECTA offers it at the next start and updates itself if
you agree. Version 0.0.1 could not do this yet: get the latest one by hand once.

## First building in six steps

1. **L** – draw the walls.
2. **O** – cut windows and doors.
3. **G** – click the building to put a roof on.
4. **C** – paint on materials.
5. **Ctrl+Space** – drag in doors, lamps and furniture.
6. **F7** – set the light, then **F9** to take the picture.

**F1** finds every action and its shortcut.

| Guide | What is in it |
| --- | --- |
| [User guide](docs/user-guide.md) | the whole workflow, libraries, AI connection, Python, shortcuts |
| [Command map](docs/commands.md) | every action and its command for scripts and AI clients |
| [Project files](docs/project-files.md) | saving, autosave and recovery |

When installed, TECTA keeps your work in `Documents\TECTA`; unzipped, in the folder
it is started in: `projects/`, `exports/` and `captures/`. Its libraries are in
`%LOCALAPPDATA%\TECTA`.

## Community

- **[Discord](https://discord.gg/YERpe9RBXU)** – questions, ideas, show what you built
- **[YouTube](https://www.youtube.com/@BAEK_19nm)** – videos
- **[Issues](https://github.com/Baek121088/TECTA/issues)** – bugs and requests

## Build from source

Requires Rust 1.95 or newer (MSVC toolchain) and the Visual Studio C++ build
tools.

```
cargo run --locked                 # development build
cargo test --locked                # tests
cargo build --release --locked     # target\release\tecta.exe
```

To build, test and package a release (the installer needs
[Inno Setup 6](https://jrsoftware.org/isinfo.php)):

```
powershell -ExecutionPolicy Bypass -File scripts\package.ps1
```

This writes `dist\tecta-<version>-setup.exe`, `SHA256SUMS.txt` and
`dist\tecta-<version>-windows-x64.zip` containing `tecta.exe`,
this README, the license, the guides, `THIRD-PARTY-LICENSES` and `BUILD-INFO.txt`
(commit, toolchain and SHA-256 hashes). A rebuild from the same commit,
toolchain and `Cargo.lock` uses identical dependencies.

Pushing a tag such as `v0.0.2` that matches the version in `Cargo.toml` makes
GitHub test, build and publish the release (`.github/workflows/release.yml`).

## License

TECTA is free and open source under the [MIT License](LICENSE). The licenses of
the libraries, fonts and icons it is built with are in `THIRD-PARTY-LICENSES`;
`python scripts/licenses.py` updates the list of crates.
