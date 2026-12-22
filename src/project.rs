//! Project files. Perform whole-scene transactions at the end of the frame,
//! after editor commands have been applied, outside the egui pass.
mod assets;
pub(crate) mod codec;
mod disk;
mod document;
mod schema;
#[cfg(test)]
mod tests;

use crate::dialog;
use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use document::Document;
use std::path::{Path, PathBuf};

pub(crate) type Fallible<T> = std::result::Result<T, String>;

pub struct ProjectPlugin;
impl Plugin for ProjectPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Project>()
            .init_resource::<assets::Sources>()
            .init_resource::<document::Extensions>()
            .add_systems(
                EguiPrimaryContextPass,
                files.after(crate::workspace::WorkspacePass),
            )
            .add_systems(Last, process.run_if(due));
    }
}

#[derive(Clone, Copy)]
enum Action {
    New,
    Save,
    SaveFromCommand { overwrite: bool },
    Open,
    Recover(&'static str),
    Auto,
}

#[derive(Resource)]
pub(crate) struct Project {
    pub open: bool,
    active: Option<PathBuf>,
    path: String,
    confirm: Option<(Action, PathBuf)>,
    request: Option<(Action, PathBuf)>,
    /// Whether losing unsaved edits to `request` has been agreed to.
    agreed: bool,
    /// What to do once the save asked for before it has succeeded.
    then: Option<(Action, PathBuf)>,
    /// The open file window, and whether it is to save.
    window: Option<(bool, dialog::Pending)>,
    recents: Vec<PathBuf>,
    status: String,
    /// The last thing told over the view, and when.
    told: (String, f64),
    missing: Vec<String>,
    automatic: bool,
    next: f64,
    previous: Option<u64>,
    owns_recovery: bool,
    /// The scene as last written to or read from the project file itself
    /// (not an autosave), and the folder its asset paths are relative to.
    clean: Option<(u64, PathBuf)>,
    /// The file the app was started with, opened once the scene is up.
    launch: Option<PathBuf>,
    /// The TECTA menu's "AI connection" switch.
    pub(crate) ai: bool,
}
const INTERVAL: f64 = 120.;

fn untitled() -> PathBuf {
    std::path::absolute("projects/Untitled.tecta")
        .unwrap_or_else(|_| std::env::temp_dir().join("Untitled.tecta"))
}

impl Default for Project {
    fn default() -> Self {
        let path = disk::last().unwrap_or_else(untitled);
        let open = disk::pending(&path);
        Self {
            open,
            active: None,
            path: path.display().to_string(),
            confirm: None,
            request: None,
            agreed: false,
            then: None,
            window: None,
            recents: disk::recents(),
            status: String::new(),
            told: default(),
            missing: Vec::new(),
            automatic: true,
            next: 0.,
            previous: None,
            owns_recovery: false,
            clean: None,
            launch: None,
            ai: false,
        }
    }
}

impl Project {
    /// Referenced files the last open did not find.
    pub(crate) fn missing(&self) -> &[String] {
        &self.missing
    }

    fn selected(&self) -> Fallible<PathBuf> {
        project_path(&self.path)
    }

    /// Asks for `action` on `path`. Saving over another file is confirmed
    /// first; losing unsaved edits is, when there are any.
    fn choose(&mut self, action: Action, path: PathBuf) {
        self.confirm = None;
        self.agreed = false;
        let replaces = path.exists() || disk::pending(&path);
        if matches!(action, Action::Save) && self.active.as_ref() != Some(&path) && replaces {
            self.confirm = Some((action, path));
            self.open = true;
        } else {
            self.request = Some((action, path));
        }
    }

    /// Ctrl+S and the menu's Save: the active file, or ask where.
    fn save(&mut self) {
        match self.active.clone() {
            Some(path) => self.choose(Action::Save, path),
            None => self.browse(true),
        }
    }

    /// Opens the file window to choose a project to open or a place to save.
    fn browse(&mut self, save: bool) {
        if self.window.is_some() {
            return;
        }
        let start = self
            .active
            .clone()
            .or_else(|| self.selected().ok())
            .unwrap_or_else(untitled);
        let folder = start.parent().map(Path::to_owned).unwrap_or_default();
        if save {
            // Offer a folder that exists; saving creates it anyway.
            let _ = std::fs::create_dir_all(&folder);
        }
        let (kind, title) = if save {
            (dialog::Kind::Save, "Save TECTA project")
        } else {
            (dialog::Kind::Open, "Open TECTA project")
        };
        let from = if save { &start } else { &folder };
        self.window =
            dialog::show(kind, title, dialog::PROJECTS, from).map(|pending| (save, pending));
    }

    /// Takes the answer of the file window once it closes.
    fn answer(&mut self) {
        let Some((save, files)) = self
            .window
            .as_ref()
            .and_then(|(save, pending)| Some((*save, pending.poll()?)))
        else {
            return;
        };
        self.window = None;
        let Some(file) = files.into_iter().next() else {
            self.then = None;
            return;
        };
        match project_path(&file.to_string_lossy()) {
            Ok(path) => {
                self.path = path.display().to_string();
                if save && disk::pending(&path) && self.active.as_ref() != Some(&path) {
                    self.choose(Action::Save, path);
                } else {
                    // The window itself asked about replacing a file.
                    self.confirm = None;
                    self.agreed = false;
                    self.request = Some((if save { Action::Save } else { Action::Open }, path));
                }
            }
            Err(e) => {
                self.status = e;
                self.open = true;
            }
        }
    }

    /// Starts the actions of the project shortcuts.
    pub(crate) fn shortcut(&mut self, command: FileCommand) {
        match command {
            FileCommand::New => self.choose(Action::New, untitled()),
            FileCommand::Open => self.browse(false),
            FileCommand::Save => self.save(),
            FileCommand::SaveAs => self.browse(true),
        }
    }

    /// Items of the menu behind the TECTA wordmark.
    pub(crate) fn menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(210.);
        for (label, keys, command) in [
            ("New", "Ctrl+N", FileCommand::New),
            ("Open…", "Ctrl+O", FileCommand::Open),
            ("Save", "Ctrl+S", FileCommand::Save),
            ("Save as…", "Ctrl+Shift+S", FileCommand::SaveAs),
        ] {
            if ui
                .add(egui::Button::new(label).shortcut_text(keys))
                .clicked()
            {
                self.shortcut(command);
            }
        }
        let recents = std::mem::take(&mut self.recents);
        if !recents.is_empty() {
            ui.menu_button("Recent projects", |ui| {
                for path in &recents {
                    let name = path.file_stem().unwrap_or_default().to_string_lossy();
                    if ui
                        .button(name)
                        .on_hover_text(path.display().to_string())
                        .clicked()
                    {
                        self.path = path.display().to_string();
                        self.choose(Action::Open, path.clone());
                    }
                }
            });
        }
        self.recents = recents;
        if ui
            .button("Autosave and backups…")
            .on_hover_text("Recover an autosave, open a backup or type a path")
            .clicked()
        {
            self.confirm = None;
            self.open = true;
        }
        ui.separator();
        ui.checkbox(&mut self.ai, "AI connection").on_hover_text(
            "Let AI programs on this computer read and edit this scene (tecta.exe --mcp)",
        );
    }

    fn execute(&mut self, world: &mut World, action: Action, path: &Path) -> Fallible<()> {
        if matches!(action, Action::New | Action::Open | Action::Recover(_))
            && world.contains_resource::<crate::commands::ScriptRun>()
        {
            return Err(STOP_FIRST.into());
        }
        // A running script's scene is half built and may yet be taken back.
        // Its own `project.save` is its business.
        if world.contains_resource::<crate::commands::ScriptRun>() {
            match action {
                Action::Auto => return Ok(()),
                Action::Save => return Err(STOP_FIRST.into()),
                _ => {}
            }
        }
        let dir = path.parent().ok_or("Invalid project directory")?;
        match action {
            Action::New => {
                document::new_scene(world)?;
                // Untitled again. Recovery files on disk stay as they are and
                // the autosave rules protect them as they do after a start.
                self.active = None;
                self.path = path.display().to_string();
                self.previous = None;
                self.owns_recovery = false;
                self.automatic = true;
                self.missing.clear();
                self.status = "New project".into();
                self.open = disk::pending(path);
                return Ok(());
            }
            Action::Open | Action::Recover(_) => {
                let source = if let Action::Recover(kind) = action {
                    disk::sidecar(path, kind)
                } else {
                    path.to_owned()
                };
                let (doc, hash) = disk::read(&source)?;
                self.missing = doc.restore(world, dir)?;
                self.status = format!("Opened {}", source.display());
                self.owns_recovery = matches!(action, Action::Recover("autosave"));
                self.previous = Some(hash);
            }
            Action::Auto | Action::Save | Action::SaveFromCommand { .. } => {
                let auto = matches!(action, Action::Auto);
                if auto && !self.owns_recovery && disk::pending(path) {
                    self.automatic = false;
                    return Err("A newer autosave exists. Recover it or save explicitly before resuming autosave.".into());
                }
                let bytes = disk::encode(&Document::capture(world, dir)?);
                let hash = disk::fingerprint(&bytes);
                if auto && self.previous == Some(hash) {
                    return Ok(());
                }
                // Also catches non-finite editor input before replacing a good save.
                disk::decode(&bytes)?;
                if auto {
                    disk::save(&disk::sidecar(path, "autosave"), &bytes, false)?;
                    self.owns_recovery = true;
                    self.status = format!("Autosaved {}", path.display());
                } else {
                    if let Action::SaveFromCommand { overwrite } = action {
                        disk::save_from_command(path, &bytes, overwrite)?;
                    } else {
                        disk::save(path, &bytes, true)?;
                    }
                    self.owns_recovery = false;
                    self.status = format!("Saved {}", path.display());
                }
                self.previous = Some(hash);
            }
        }
        // A recovered autosave or backup is not what the project file holds.
        match action {
            Action::Open | Action::Save | Action::SaveFromCommand { .. } => {
                self.clean = self.previous.map(|hash| (hash, dir.to_owned()));
            }
            Action::Recover(_) => self.clean = None,
            Action::New | Action::Auto => {}
        }
        if !matches!(action, Action::Auto) {
            self.active = Some(path.to_owned());
            self.path = path.display().to_string();
        }
        Ok(())
    }
}

/// The private resources saving and opening need, for headless tests.
#[cfg(test)]
pub(crate) fn init_test_resources(world: &mut World) {
    world.init_resource::<assets::Sources>();
    world.init_resource::<document::Extensions>();
}

/// The project actions with a keyboard shortcut.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FileCommand {
    New,
    Open,
    Save,
    SaveAs,
}

/// What a command asks of the project files.
pub(crate) enum FileRequest {
    New,
    Open(PathBuf),
    Recover(&'static str, PathBuf),
    Save(PathBuf, bool),
}

impl Project {
    /// The project file in use, if any.
    pub(crate) fn file(&self) -> Option<&Path> {
        self.active.as_deref()
    }
}

/// Whether the scene differs from what the project file holds.
pub(crate) fn unsaved(world: &mut World) -> bool {
    let clean = world.resource::<Project>().clean.clone();
    unsaved_since(world, clean.as_ref())
}

fn unsaved_since(world: &mut World, clean: Option<&(u64, PathBuf)>) -> bool {
    clean.is_none_or(|(hash, dir)| {
        Document::capture(world, dir)
            .map_or(true, |doc| disk::fingerprint(&disk::encode(&doc)) != *hash)
    })
}

/// The project among the program's arguments, as Explorer passes the file
/// that was double-clicked.
pub(crate) fn launch_path(mut args: impl Iterator<Item = std::ffi::OsString>) -> Option<PathBuf> {
    args.find_map(|arg| {
        let path = PathBuf::from(arg);
        let project = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tecta"));
        project.then(|| std::path::absolute(&path).unwrap_or(path))
    })
}

/// Where an installed TECTA keeps projects, exports and captures: the user's
/// `Documents\TECTA`. `None` for the unzipped app, which keeps them beside
/// itself. The installer leaves `installed.txt` next to the program.
pub(crate) fn installed_home(program: &Path) -> Option<PathBuf> {
    if !program.join("installed.txt").is_file() {
        return None;
    }
    let home = documents()?.join("TECTA");
    std::fs::create_dir_all(&home).ok()?;
    Some(home)
}

#[cfg(windows)]
fn documents() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetFolderPathW(
            window: isize,
            folder: i32,
            token: isize,
            flags: u32,
            path: *mut u16,
        ) -> i32;
    }
    const DOCUMENTS: i32 = 5;
    // The call writes at most MAX_PATH characters.
    let mut path = [0u16; 260];
    // SAFETY: the buffer has the length the call requires.
    let status = unsafe { SHGetFolderPathW(0, DOCUMENTS, 0, 0, path.as_mut_ptr()) };
    let end = path.iter().position(|c| *c == 0)?;
    (status == 0 && end > 0).then(|| std::ffi::OsString::from_wide(&path[..end]).into())
}

#[cfg(not(windows))]
fn documents() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Opens `path` as soon as the app has started.
pub(crate) fn open_at_start(app: &mut App, path: PathBuf) {
    app.world_mut().resource_mut::<Project>().launch = Some(path);
}

/// A typed path as the Project files panel takes it.
pub(crate) fn project_path(text: &str) -> Fallible<PathBuf> {
    let mut p = PathBuf::from(text.trim());
    if p.file_name().is_none() || p.is_dir() {
        return Err("Enter a project filename".into());
    }
    if p.extension().is_none() {
        p.set_extension("tecta");
    }
    if !p
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("tecta"))
    {
        return Err("Choose a .tecta file".into());
    }
    std::path::absolute(p).map_err(|e| e.to_string())
}

const STOP_FIRST: &str = "Stop the running script first";

/// Takes back the refusal once there is no script left to stop.
pub(crate) fn script_over(world: &mut World) {
    if let Some(mut project) = world.get_resource_mut::<Project>()
        && project.status == STOP_FIRST
    {
        project.status.clear();
    }
}

/// Whether `path` has a newer autosave than its project file.
pub(crate) fn autosave_pending(path: &Path) -> bool {
    disk::pending(path)
}

/// Runs a file operation at once, as the menu does at the end of a frame.
/// The caller has already asked about unsaved work and overwriting.
pub(crate) fn run_file(world: &mut World, request: FileRequest) -> Fallible<String> {
    world.resource_scope(|world, mut project: Mut<Project>| {
        let (action, path) = match request {
            FileRequest::New => (Action::New, untitled()),
            FileRequest::Open(path) => (Action::Open, path),
            FileRequest::Recover(kind, path) => (Action::Recover(kind), path),
            FileRequest::Save(path, overwrite) => (Action::SaveFromCommand { overwrite }, path),
        };
        project.confirm = None;
        project.request = None;
        let result = project.execute(world, action, &path);
        match &result {
            // Baseline the new scene next frame, as after app start.
            Ok(()) if matches!(action, Action::New) => project.next = 0.,
            Ok(()) => {
                if let Err(e) = disk::remember(&path) {
                    project
                        .status
                        .push_str(&format!(" · Could not remember path: {e}"));
                }
            }
            Err(e) => project.status.clone_from(e),
        }
        result.map(|()| project.status.clone())
    })
}

/// An autosave that falls due while a script runs waits for its end, rather
/// than for another interval.
fn due(
    project: Res<Project>,
    time: Res<Time<Real>>,
    script: Option<Res<crate::commands::ScriptRun>>,
) -> bool {
    project.request.is_some()
        || (project.automatic && script.is_none() && time.elapsed_secs_f64() >= project.next)
}

fn process(world: &mut World) {
    world.resource_scope(|world, mut project: Mut<Project>| {
        let elapsed = world.resource::<Time<Real>>().elapsed_secs_f64();
        let startup = project.next == 0.;
        project.next = elapsed + INTERVAL;
        // Establish a clean baseline after startup. An untouched starter scene
        // must not create a recovery file or displace the user's last project.
        if startup && project.request.is_none() {
            if let Some(dir) = untitled().parent()
                && let Ok(doc) = Document::capture(world, dir)
            {
                let hash = disk::fingerprint(&disk::encode(&doc));
                project.previous = Some(hash);
                project.clean = Some((hash, dir.to_owned()));
            }
            if let Some(path) = project.launch.take() {
                // Shown if there is a newer autosave to choose instead.
                project.open = disk::pending(&path);
                project.path = path.display().to_string();
                project.request = Some((Action::Open, path));
                project.agreed = true;
            }
            return;
        }
        let before = project.previous;
        let (action, path) = project.request.take().unwrap_or_else(|| {
            (
                Action::Auto,
                project.active.clone().unwrap_or_else(untitled),
            )
        });
        if matches!(action, Action::New | Action::Open | Action::Recover(_))
            && !std::mem::take(&mut project.agreed)
            && unsaved_since(world, project.clean.as_ref())
        {
            project.confirm = Some((action, path));
            project.open = true;
            return;
        }
        let result = project.execute(world, action, &path);
        if matches!(action, Action::Save)
            && let Some(next) = project.then.take()
            && result.is_ok()
        {
            project.request = Some(next);
            project.agreed = true;
        }
        if result.is_ok() && !matches!(action, Action::Auto | Action::New) {
            project.confirm = None;
        }
        match result {
            // Baseline the new scene next frame, exactly as after app start, so
            // it creates no autosave until edited.
            Ok(()) if matches!(action, Action::New) => project.next = 0.,
            Ok(()) => {
                if (!matches!(action, Action::Auto) || project.previous != before)
                    && let Err(e) = disk::remember(&path)
                {
                    project
                        .status
                        .push_str(&format!(" · Could not remember path: {e}"));
                }
                project.recents = disk::recents();
            }
            Err(e) => {
                project.status = e;
                project.open = true;
            }
        }
    });
}

/// Says over the view for a moment how opening or saving went.
fn tell(ctx: &egui::Context, p: &mut Project, glass: &mut crate::glass::GlassSurfaces) {
    const SECONDS: f64 = 4.;
    let now = ctx.input(|i| i.time);
    if p.told.0 != p.status {
        p.told = (p.status.clone(), now);
    }
    let left = p.told.1 + SECONDS - now;
    if left <= 0. || p.status.is_empty() || p.status.starts_with("Autosaved") {
        return;
    }
    let area = egui::Area::new(egui::Id::new("project status"))
        .order(egui::Order::Foreground)
        .interactable(false)
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0., -96.))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(crate::workspace::chrome::PANEL_FILL)
                .corner_radius(crate::workspace::chrome::CONTROL_RADIUS)
                .inner_margin(egui::Margin::symmetric(14, 8))
                .show(ui, |ui| ui.label(&p.status));
        });
    glass.push_logical(
        area.response.rect,
        f32::from(crate::workspace::chrome::CONTROL_RADIUS),
        crate::glass::GlassKind::Pill,
        ctx.pixels_per_point(),
    );
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
}

fn files(
    mut contexts: EguiContexts,
    mut project: ResMut<Project>,
    capture: Res<crate::look::Capture>,
    mut glass: ResMut<crate::glass::GlassSurfaces>,
) {
    if capture.hiding() {
        return;
    }
    let Ok(ctx) = contexts.ctx_mut() else { return };
    let p = &mut *project;
    // Shift first: a plain Ctrl+S also matches with Shift held.
    let save_as = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
    for (modifiers, key, command) in [
        (save_as, egui::Key::S, FileCommand::SaveAs),
        (egui::Modifiers::COMMAND, egui::Key::S, FileCommand::Save),
        (egui::Modifiers::COMMAND, egui::Key::O, FileCommand::Open),
        (egui::Modifiers::COMMAND, egui::Key::N, FileCommand::New),
    ] {
        if ctx.input_mut(|i| i.consume_key(modifiers, key)) {
            p.shortcut(command);
        }
    }
    p.answer();
    if !p.open {
        tell(ctx, p, &mut glass);
        return;
    }
    p.told.0.clone_from(&p.status);
    let mut open = !crate::workspace::chrome::take_evicted(ctx, "Project files");
    // With an autosave to recover, it is not closed to make room.
    let closable = !p.selected().is_ok_and(|path| disk::pending(&path));
    let frame = crate::workspace::chrome::safe_window(ctx, "Project files", 500.0, closable)
        .open(&mut open)
        .default_width(470.)
        .frame(crate::workspace::chrome::glass_window_frame())
        .show(ctx, |ui| {
            ui.label(
                p.active
                    .as_ref()
                    .map_or("Untitled".into(), |path| path.display().to_string()),
            );
            if ui
                .add(
                    egui::TextEdit::singleline(&mut p.path)
                        .desired_width(f32::INFINITY)
                        .hint_text("Path to .tecta project"),
                )
                .changed()
            {
                p.confirm = None;
            }
            match p.selected() {
                Ok(path) => {
                    if disk::pending(&path) {
                        ui.strong("Newer autosave available");
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Browse…").clicked() {
                            p.browse(false);
                        }
                        if ui.button("Open").clicked() {
                            p.choose(Action::Open, path.clone());
                        }
                        if ui.button("Save here").clicked() {
                            p.choose(Action::Save, path.clone());
                        }
                        for (kind, label) in
                            [("autosave", "Recover autosave"), ("bak", "Open backup")]
                        {
                            if disk::sidecar(&path, kind).is_file() && ui.button(label).clicked() {
                                p.choose(Action::Recover(kind), path.clone());
                            }
                        }
                    });
                }
                Err(e) => {
                    ui.label(e);
                }
            }
            if let Some((action, path)) = p.confirm.clone() {
                ui.label(if matches!(action, Action::Save) {
                    "Replace the existing project?"
                } else {
                    "This scene has unsaved edits."
                });
                if matches!(action, Action::New) {
                    ui.label("New empty project");
                } else {
                    ui.label(path.display().to_string());
                }
                ui.horizontal(|ui| {
                    let saving = matches!(action, Action::Save);
                    if !saving
                        && ui
                            .button("Save first")
                            .on_hover_text("Save this scene, then go on")
                            .clicked()
                    {
                        p.then = p.confirm.take();
                        p.save();
                    }
                    if ui
                        .button(if saving { "Replace" } else { "Don't save" })
                        .clicked()
                    {
                        p.request = p.confirm.take();
                        p.agreed = true;
                    }
                    if ui.button("Cancel").clicked() {
                        p.confirm = None;
                        p.then = None;
                    }
                });
            }
            ui.separator();
            ui.checkbox(&mut p.automatic, "Autosave every 2 minutes");
            ui.label(&p.status);
            if !p.missing.is_empty() {
                ui.label("Place missing files in the project's assets folder and reopen.");
                egui::ScrollArea::vertical()
                    .max_height(150.)
                    .show(ui, |ui| {
                        for line in &p.missing {
                            ui.label(line);
                        }
                    });
            }
        });
    p.open = open;
    if let Some(frame) = frame {
        glass.push_logical(
            frame.response.rect,
            f32::from(crate::workspace::chrome::PANEL_RADIUS),
            crate::glass::GlassKind::Sheet,
            ctx.pixels_per_point(),
        );
    }
}
