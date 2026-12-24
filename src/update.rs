//! Updates from inside the app. When TECTA starts it asks GitHub whether
//! there is a newer release and, if so, offers it in a window. Nothing is
//! downloaded or changed before the user says so, and unsaved work is asked
//! about before TECTA restarts.

mod fetch;
mod install;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use bevy::prelude::*;
use bevy::winit::EventLoopProxyWrapper;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};

use crate::project::{Fallible, Project};
use crate::workspace::chrome;
use fetch::{Release, Transfer, Version};
pub(crate) use install::start_next;
use install::{Place, Prepared};

/// In `%LOCALAPPDATA%\TECTA`, a line each: `off`, and `skip` and a version.
const SETTING: &str = "update-check";
const OFF: &str = "off";
const TITLE: &str = "TECTA update";

pub struct UpdatePlugin;
impl Plugin for UpdatePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Updates::new(crate::connection::default_dir()))
            .add_message::<AppExit>()
            .add_systems(Startup, start)
            .add_systems(Update, follow)
            .add_systems(
                EguiPrimaryContextPass,
                window.after(crate::workspace::WorkspacePass),
            )
            .add_systems(Last, stop_on_exit);
    }
}

/// What the work on another thread reports.
enum News {
    Checked(Fallible<Option<Release>>),
    Unpacking,
    Prepared(Fallible<Prepared>),
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    /// Without a window if TECTA asks by itself.
    Checking {
        quiet: bool,
    },
    Newest,
    Found(Release),
    Loading {
        release: Release,
        transfer: Transfer,
        unpacking: bool,
    },
    Ready(Release, Prepared),
    /// What went wrong, and what can be tried again.
    Failed(String, Option<Release>),
}

#[derive(Resource)]
struct Updates {
    /// Where the setting is kept.
    dir: Option<PathBuf>,
    /// `None` for a program outside a release's folder.
    place: Option<Place>,
    state: State,
    open: bool,
    news: Option<Mutex<Receiver<News>>>,
    /// The menu's switch as last written down.
    at_start: bool,
    /// The version the user does not want to be asked about.
    skip: Option<Version>,
}

impl Updates {
    fn new(dir: Option<PathBuf>) -> Self {
        let setting = dir
            .as_ref()
            .and_then(|dir| std::fs::read_to_string(dir.join(SETTING)).ok())
            .unwrap_or_default();
        let mut lines = setting.lines().map(str::trim);
        Self {
            at_start: lines.clone().all(|line| line != OFF),
            skip: lines.find_map(|line| Version::parse(line.strip_prefix("skip ")?)),
            dir,
            place: std::env::current_exe().ok().and_then(install::place),
            state: State::Idle,
            open: false,
            news: None,
        }
    }

    /// Writes the switch and the skipped version down.
    fn remember(&self) {
        let mut setting = String::new();
        if !self.at_start {
            setting.push_str("off\n");
        }
        if let Some(version) = self.skip {
            setting.push_str(&format!("skip {version}\n"));
        }
        if let Some(dir) = &self.dir
            && let Err(e) = std::fs::create_dir_all(dir)
                .and_then(|()| std::fs::write(dir.join(SETTING), setting))
        {
            warn!("Updates: cannot remember the setting: {e}");
        }
    }

    /// Runs `work` on a thread of its own; it wakes the app with its news.
    fn run(
        &mut self,
        wake: std::sync::Arc<dyn Fn() + Send + Sync>,
        work: impl FnOnce(&dyn Fn(News)) + Send + 'static,
    ) {
        let (send, receive) = channel();
        self.news = Some(Mutex::new(receive));
        let started = std::thread::Builder::new()
            .name("update".into())
            .spawn(move || {
                work(&|news| {
                    let _ = send.send(news);
                    wake();
                });
            });
        if let Err(e) = started {
            self.news = None;
            self.state = State::Failed(e.to_string(), None);
        }
    }

    fn check(&mut self, quiet: bool, wake: std::sync::Arc<dyn Fn() + Send + Sync>) {
        let Some(place) = &self.place else { return };
        let package = place.package;
        self.state = State::Checking { quiet };
        self.run(wake, move |tell| {
            tell(News::Checked(fetch::check(package)));
        });
    }

    fn load(&mut self, release: Release, wake: std::sync::Arc<dyn Fn() + Send + Sync>) {
        let Some(place) = self.place.clone() else {
            return;
        };
        let transfer = Transfer::default();
        self.state = State::Loading {
            release: release.clone(),
            transfer: transfer.clone(),
            unpacking: false,
        };
        self.run(wake, move |tell| {
            let result = install::prepare(&place, &release, &transfer, || tell(News::Unpacking));
            tell(News::Prepared(result));
        });
    }

    fn receive(&mut self) {
        while let Some(news) = self
            .news
            .as_ref()
            .and_then(|news| news.lock().ok()?.try_recv().ok())
        {
            self.take(news);
        }
    }

    fn take(&mut self, news: News) {
        let state = std::mem::take(&mut self.state);
        self.state = match (news, state) {
            (News::Checked(Ok(Some(release))), State::Checking { quiet }) => {
                let skipped = quiet && self.skip == Some(release.version);
                self.open |= !skipped;
                State::Found(release)
            }
            (News::Checked(Ok(None)), State::Checking { quiet: false }) => State::Newest,
            (News::Checked(Err(e)), State::Checking { quiet: false }) => State::Failed(e, None),
            (News::Checked(Err(e)), _) => {
                info!("Updates: {e}");
                State::Idle
            }
            (News::Checked(_), _) => State::Idle,
            (
                News::Unpacking,
                State::Loading {
                    release, transfer, ..
                },
            ) => State::Loading {
                release,
                transfer,
                unpacking: true,
            },
            (
                News::Prepared(result),
                State::Loading {
                    release, transfer, ..
                },
            ) => {
                if transfer.stopped() {
                    if let Ok(prepared) = result {
                        prepared.discard();
                    }
                    State::Found(release)
                } else {
                    // Also if the window was closed meanwhile.
                    self.open = true;
                    match result {
                        Ok(prepared) => State::Ready(release, prepared),
                        Err(e) => State::Failed(e, Some(release)),
                    }
                }
            }
            (_, state) => state,
        };
    }
}

fn start(
    mut updates: ResMut<Updates>,
    mut project: ResMut<Project>,
    proxy: Option<Res<EventLoopProxyWrapper>>,
) {
    project.update_at_start = updates.at_start;
    if let Some(place) = updates.place.clone() {
        let _ = std::thread::Builder::new()
            .name("update tidy".into())
            .spawn(move || install::tidy(&place));
    }
    if std::env::args_os().any(|arg| arg == install::FAILED) {
        updates.open = true;
        updates.state = State::Failed(
            "The installer could not replace the program. Close other TECTA windows, or \
             download the new version from GitHub."
                .into(),
            None,
        );
    } else if updates.at_start && !cfg!(debug_assertions) {
        updates.check(true, crate::connection::waker(proxy.as_deref()));
    }
}

/// Follows the menu and the thread at work.
fn follow(
    mut updates: ResMut<Updates>,
    mut project: ResMut<Project>,
    proxy: Option<Res<EventLoopProxyWrapper>>,
) {
    if updates.news.is_some() {
        updates.receive();
    }
    if updates.at_start != project.update_at_start {
        updates.at_start = project.update_at_start;
        updates.remember();
    }
    if project.update_ask {
        project.update_ask = false;
        updates.open = true;
        match &mut updates.state {
            // Its answer is now wanted, whatever it is.
            State::Checking { quiet } => *quiet = false,
            State::Loading { .. } | State::Ready(..) => {}
            _ => updates.check(false, crate::connection::waker(proxy.as_deref())),
        }
    }
}

fn stop_on_exit(mut exits: MessageReader<AppExit>, updates: Res<Updates>) {
    if exits.read().next().is_some()
        && let State::Loading { transfer, .. } = &updates.state
    {
        transfer.stop();
    }
}

/// Puts the downloaded version in place and closes TECTA; the new one opens
/// `project`. Unsaved work has been asked about.
pub(crate) fn finish(world: &mut World, project: Option<&Path>) -> Fallible<()> {
    let mut updates = world.resource_mut::<Updates>();
    let updates = &mut *updates;
    let (Some(place), State::Ready(release, prepared)) = (&updates.place, &updates.state) else {
        return Err("There is no update to install".into());
    };
    if let Err(e) = install::install(place, prepared, project) {
        // Another try needs a new download only if this one is spoilt.
        if !prepared.whole() {
            updates.state = State::Failed(e.clone(), Some(release.clone()));
        }
        updates.open = true;
        return Err(e);
    }
    world.write_message(AppExit::Success);
    Ok(())
}

/// What the user chose in the window.
enum Choice {
    Load(Release),
    Stop,
    Skip(Version),
    Check,
    Restart,
    Page(Version),
    Releases,
    Close,
}

fn window(
    mut contexts: EguiContexts,
    mut updates: ResMut<Updates>,
    mut project: ResMut<Project>,
    capture: Res<crate::look::Capture>,
    mut glass: ResMut<crate::glass::GlassSurfaces>,
    proxy: Option<Res<EventLoopProxyWrapper>>,
) {
    if !updates.open || capture.hiding() {
        return;
    }
    let Ok(ctx) = contexts.ctx_mut() else { return };
    let mut open = true;
    let mut choice = None;
    let shown = chrome::safe_window(ctx, TITLE, 380.0, false)
        .open(&mut open)
        .default_width(360.0)
        .resizable(false)
        .frame(chrome::glass_window_frame())
        .show(ctx, |ui| {
            choice = contents(ui, updates.place.is_some(), &updates.state);
        });
    if let Some(shown) = shown {
        glass.push_logical(
            shown.response.rect,
            f32::from(chrome::PANEL_RADIUS),
            crate::glass::GlassKind::Sheet,
            ctx.pixels_per_point(),
        );
    }
    if matches!(updates.state, State::Loading { .. }) {
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    updates.open = open;
    let wake = || crate::connection::waker(proxy.as_deref());
    match choice {
        None => {}
        Some(Choice::Load(release)) => updates.load(release, wake()),
        Some(Choice::Check) => updates.check(false, wake()),
        Some(Choice::Stop) => {
            if let State::Loading { transfer, .. } = &updates.state {
                transfer.stop();
            }
        }
        Some(Choice::Skip(version)) => {
            updates.skip = Some(version);
            updates.remember();
            updates.open = false;
        }
        Some(Choice::Restart) => project.restart(),
        Some(Choice::Page(version)) => show_page(&version.page()),
        Some(Choice::Releases) => show_page(fetch::RELEASES),
        Some(Choice::Close) => updates.open = false,
    }
}

fn contents(ui: &mut egui::Ui, updatable: bool, state: &State) -> Option<Choice> {
    let mut choice = None;
    let current = fetch::CURRENT;
    if !updatable {
        ui.label(
            "This tecta.exe is not in the folder of a release, so it cannot update itself. \
             Download TECTA from GitHub.",
        );
        return ui
            .button("See it on GitHub")
            .clicked()
            .then_some(Choice::Releases);
    }
    let mut button = |ui: &mut egui::Ui, label: &str, chosen: &dyn Fn() -> Choice| {
        if ui.button(label).clicked() {
            choice = Some(chosen());
        }
    };
    match state {
        State::Idle | State::Checking { .. } => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Looking for a newer version…");
            });
        }
        State::Newest => {
            ui.strong("TECTA is up to date");
            ui.weak(format!("You have version {current}, the newest one."));
        }
        State::Found(release) => {
            ui.strong(format!("TECTA {} is available", release.version));
            ui.weak(format!(
                "You have {current}. The download is {}.",
                megabytes(release.size)
            ));
            if !release.news.is_empty() {
                ui.add_space(4.0);
                for line in &release.news {
                    ui.horizontal_wrapped(|ui| ui.label(format!("• {line}")));
                }
            }
            ui.add_space(6.0);
            ui.weak("Update it now? Your projects stay as they are.");
            ui.horizontal(|ui| {
                button(ui, "Update now", &|| Choice::Load(release.clone()));
                button(ui, "Later", &|| Choice::Close);
                button(ui, "Skip this version", &|| Choice::Skip(release.version));
            });
            button(ui, "See the release on GitHub", &|| {
                Choice::Page(release.version)
            });
        }
        State::Loading {
            release,
            transfer,
            unpacking,
        } => {
            ui.strong(format!("Getting TECTA {}", release.version));
            let done = transfer.done().min(release.size);
            if *unpacking {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Unpacking…");
                });
            } else {
                ui.add(egui::ProgressBar::new(done as f32 / release.size as f32).show_percentage());
                ui.weak(format!(
                    "{} of {}. You can go on working.",
                    megabytes(done),
                    megabytes(release.size)
                ));
                button(ui, "Cancel", &|| Choice::Stop);
            }
        }
        State::Ready(release, _) => {
            ui.strong(format!("TECTA {} is ready", release.version));
            ui.weak("TECTA closes, updates and opens again with your project.");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                button(ui, "Restart and update", &|| Choice::Restart);
                button(ui, "Later", &|| Choice::Close);
            });
        }
        State::Failed(why, release) => {
            ui.strong("The update did not work");
            ui.label(why);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                button(ui, "Try again", &|| match release {
                    Some(release) => Choice::Load(release.clone()),
                    None => Choice::Check,
                });
                button(ui, "Close", &|| Choice::Close);
            });
        }
    }
    choice
}

fn megabytes(bytes: u64) -> String {
    format!("{:.0} MB", bytes as f64 / 1e6)
}

/// Opens a page in the user's browser.
fn show_page(page: &str) {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let _ = std::process::Command::new(Path::new(&root).join("explorer.exe"))
        .arg(page)
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipping_a_version_leaves_the_switch_alone() {
        let dir = std::env::temp_dir().join(format!("tecta-update-{}", std::process::id()));
        let mut updates = Updates::new(Some(dir.clone()));
        assert!(updates.at_start && updates.skip.is_none());
        updates.at_start = false;
        updates.skip = Version::parse("0.0.9");
        updates.remember();
        let updates = Updates::new(Some(dir.clone()));
        assert!(!updates.at_start);
        assert_eq!(updates.skip, Version::parse("0.0.9"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
