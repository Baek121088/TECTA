# TECTA

**English** · [한국어](README.ko.md)

![A clay roof on a two-storey building in TECTA](docs/images/roof.png)

TECTA is a desktop editor for architectural scenes. You draw walls, floors,
roofs, stairs, openings, fences and furnishings in metres, give them PBR
materials and lights, and export the result to GLB, glTF, OBJ, USD or FBX
for game engines and DCC tools. Architectural data (walls, roofs, openings)
stays editable; meshes are generated from it.

- **Walls and floors** that stay linked: raise a storey and everything above
  moves along.
- **Roofs** with real tiles: click a building of any plan, then drag height and
  overhang.
- **Libraries** of models and materials as picture grids, to drag into the view.
- **F1** finds every action and its shortcut.
- **Python scripts and AI clients** (MCP) can use the same commands as you.

![The material library](docs/images/materials.png)

This is an early demo, version 0.0.2: expect rough edges and keep copies of
your work. The interface is in English. Windows 10 or 11, 64-bit, with a GPU that supports
DirectX 12 or Vulkan.

## Run

Get it from [Releases](https://github.com/Baek121088/TECTA/releases):

- **`tecta-0.0.2-setup.exe`** installs TECTA for you alone, without administrator
  rights, adds it to the Start menu and opens `.tecta` files with it. Remove it in
  Windows **Settings › Apps**; your projects stay.
- **`tecta-0.0.2-windows-x64.zip`** needs no installation: unzip it and start
  `tecta.exe`.

When a newer version is out, TECTA offers it at the next start and updates itself
if you agree. Version 0.0.1 could not do this yet: get 0.0.2 by hand once.

The program is not code-signed, so Windows may ask before it starts; see
[SECURITY.md](SECURITY.md).

TECTA keeps your work in `Documents\TECTA` when installed, and in the folder it is
started in when unzipped:

- `projects/` – untitled project autosaves
- `exports/` – default export location
- `captures/` – screenshots

Its catalogues (imported model library, material library, last project) are in
`%LOCALAPPDATA%\TECTA`.

See [docs/user-guide.md](docs/user-guide.md) for the workflow and shortcuts
and [docs/project-files.md](docs/project-files.md) for saving, autosave and
recovery.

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
