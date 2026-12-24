//! The Python script editor and its runs.
//!
//! A script is a separate process of the Python installed on this PC. It
//! reaches the scene through the same command registry as MCP, over a
//! loopback connection made for that run alone, and the whole run is one
//! undo step ([`crate::commands::ScriptRun`]). See `docs/user-guide.md`.

mod editor;
mod panel;
mod process;
#[cfg(test)]
mod tests;

pub(crate) use panel::script_panel;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::window::RequestRedraw;
use bevy::winit::EventLoopProxyWrapper;
use bevy_egui::{EguiContext, PrimaryEguiContext};

use crate::commands::{self, Queue};
use crate::connection::{self, Server};
use editor::{Draft, Editor};
use process::{End, Launch, Output, Process};

/// How long typing may go unkept in the draft.
const DRAFT_EVERY: Duration = Duration::from_millis(700);
/// Frames for a field that lost the keyboard to have its edit recorded.
const FIELD_FRAMES: u8 = 3;

struct Running {
    process: Process,
    /// How it ended, while the scene waits to be settled.
    ending: Option<Option<End>>,
    /// A field was already left so that its edit could be settled.
    left_field: bool,
    /// The way in for this run's commands; dropping it closes it.
    _server: Server,
    label: String,
}

/// What the status line says.
#[derive(Debug, Default, PartialEq)]
pub struct Status {
    pub text: String,
    pub error: bool,
}

#[derive(Resource)]
pub struct Scripts {
    pub open: bool,
    editor: Editor,
    /// The path field.
    path: String,
    status: Status,
    /// The line of the last error, until the text changes.
    error_line: Option<usize>,
    output: Arc<Mutex<Output>>,
    running: Option<Running>,
    run_requested: bool,
    stop_requested: bool,
    draft: Option<Draft>,
    draft_due: Option<Instant>,
    /// Where a script without a file of its own runs.
    home: PathBuf,
    /// Frames left before an edit under the mouse is surely recorded.
    hand_busy: u8,
}

fn default_path() -> String {
    std::path::absolute("scripts/script.py")
        .unwrap_or_else(|_| std::env::temp_dir().join("script.py"))
        .display()
        .to_string()
}

impl Scripts {
    /// With unsaved text of an earlier session from `drafts`, if there is any.
    pub fn in_dir(drafts: Option<PathBuf>) -> Self {
        let (draft, recovered) = drafts.map(Draft::open).unzip();
        let recovered = recovered.flatten();
        let open = recovered.is_some();
        let status = Status {
            text: if open {
                "Unsaved text from the last session is back. Save it, or press New to drop it."
                    .into()
            } else {
                String::new()
            },
            error: false,
        };
        let editor = recovered.unwrap_or_default();
        let path = editor
            .path
            .as_ref()
            .map_or_else(default_path, |p| p.display().to_string());
        Self {
            open,
            editor,
            path,
            status,
            error_line: None,
            output: Default::default(),
            running: None,
            run_requested: false,
            stop_requested: false,
            draft,
            draft_due: None,
            home: PathBuf::from(default_path())
                .parent()
                .map_or_else(std::env::temp_dir, PathBuf::from),
            hand_busy: 0,
        }
    }

    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    fn say(&mut self, result: crate::project::Fallible<Option<String>>) {
        match result {
            Ok(Some(text)) => {
                self.status = Status { text, error: false };
                if let Some(path) = &self.editor.path {
                    self.path = path.display().to_string();
                }
            }
            // It asks the user first.
            Ok(None) => self.status = Status::default(),
            Err(text) => self.status = Status { text, error: true },
        }
    }

    /// The text changed by typing or by loading another one.
    fn touched(&mut self) {
        self.error_line = None;
        self.draft_due
            .get_or_insert_with(|| Instant::now() + DRAFT_EVERY);
    }

    fn keep_draft(&mut self) {
        self.draft_due = None;
        if let Some(draft) = &mut self.draft
            && let Err(error) = draft.keep(&self.editor)
        {
            self.status = Status {
                text: format!("Cannot keep the unsaved text: {error}. Save it to a file."),
                error: true,
            };
        }
    }
}

pub struct ScriptPlugin;

impl Plugin for ScriptPlugin {
    fn build(&self, app: &mut App) {
        if !app.world().contains_resource::<Scripts>() {
            let drafts = connection::default_dir().map(|d| d.join("script-drafts"));
            app.insert_resource(Scripts::in_dir(drafts));
        }
        app.add_message::<AppExit>()
            .add_message::<RequestRedraw>()
            .add_systems(Update, drive.before(commands::run_queue))
            .add_systems(Last, leave);
    }
}

/// Starts, stops and finishes runs, and keeps the draft.
fn drive(world: &mut World) {
    world.resource_scope(|world, mut scripts: Mut<Scripts>| {
        let scripts = &mut *scripts;
        if std::mem::take(&mut scripts.run_requested) && scripts.running.is_none() {
            start(world, scripts);
        }
        let stop = std::mem::take(&mut scripts.stop_requested);
        // A drag is recorded when the button comes up, a frame or so later.
        // It belongs to the run, so the run is not settled before then.
        let dragging = world
            .get_resource::<ButtonInput<MouseButton>>()
            .is_some_and(|mouse| mouse.pressed(MouseButton::Left));
        scripts.hand_busy = if dragging {
            2
        } else {
            scripts.hand_busy.saturating_sub(1)
        };
        if let Some(running) = &mut scripts.running {
            if stop {
                running.process.stop();
                running.ending = Some(None);
            } else if running.ending.is_none() {
                running.ending = running.process.end().map(Some);
            }
            if scripts.hand_busy == 0
                && let Some(end) = running.ending.take()
            {
                // A field still being typed in records on losing the keyboard.
                // If the run is to be taken back, that edit must be in it.
                if end != Some(End::Finished)
                    && !std::mem::replace(&mut running.left_field, true)
                    && leave_field(world, scripts.editor.generation)
                {
                    scripts.hand_busy = FIELD_FRAMES;
                    running.ending = Some(end);
                } else {
                    finish(world, scripts, end);
                }
            }
            // Keeps the output and the run's state current on screen.
            world.write_message(RequestRedraw);
        }
        if scripts.draft_due.is_some_and(|due| Instant::now() >= due) {
            scripts.keep_draft();
        }
    });
}

/// Takes the keyboard from a field outside the script window. The window's own
/// fields edit no scene, so they neither lose it nor delay the run's end.
fn leave_field(world: &mut World, generation: u64) -> bool {
    let mut contexts = world.query_filtered::<&mut EguiContext, With<PrimaryEguiContext>>();
    let Ok(mut context) = contexts.single_mut(world) else {
        return false;
    };
    let own = [panel::code_id(generation), panel::path_id()];
    context
        .get_mut()
        .memory_mut(|memory| match memory.focused() {
            Some(id) if !own.contains(&id) => {
                memory.surrender_focus(id);
                true
            }
            _ => false,
        })
}

fn start(world: &mut World, scripts: &mut Scripts) {
    scripts.keep_draft();
    scripts.error_line = None;
    process::lock(&scripts.output).clear();
    let wake = connection::waker(world.get_resource::<EventLoopProxyWrapper>());
    let submit = world.resource::<Queue>().submit(wake);
    let run = commands::begin_script(world);
    let (server, secret) = match Server::private(submit.for_script(run)) {
        Ok(server) => server,
        Err(error) => {
            commands::finish_script(world, false, "");
            scripts.status = Status {
                text: format!("Cannot open a connection for the script: {error}"),
                error: true,
            };
            return;
        }
    };
    let launch = Launch {
        dir: std::env::temp_dir().join(format!("tecta-script-{}-{run}", std::process::id())),
        source: scripts.editor.text.clone(),
        path: scripts.editor.path.clone(),
        home: scripts.home.clone(),
        port: server.port(),
        secret,
    };
    scripts.running = Some(Running {
        process: Process::start(launch, scripts.output.clone()),
        ending: None,
        left_field: false,
        _server: server,
        label: format!("Script: {}", scripts.editor.name()),
    });
    scripts.status = Status {
        text: "Running…".into(),
        error: false,
    };
}

/// Ends the run: `end` is `None` when the user stopped it.
fn finish(world: &mut World, scripts: &mut Scripts, end: Option<End>) {
    let Some(running) = scripts.running.take() else {
        return;
    };
    let keep = end == Some(End::Finished);
    let edits = commands::finish_script(world, keep, &running.label);
    let undone = if edits == 0 {
        "The scene was not changed."
    } else {
        "The scene edits made while it ran, by hand too, were undone. Redo brings them back."
    };
    scripts.status = match end {
        Some(End::Finished) => Status {
            text: if edits == 0 {
                "Finished. The scene was not changed.".into()
            } else {
                "Finished. Ctrl+Z undoes the whole run in one step.".into()
            },
            error: false,
        },
        Some(End::Failed { line, message }) => {
            scripts.error_line = line;
            let place = line.map_or_else(String::new, |n| format!(" on line {n}"));
            Status {
                text: format!("Error{place}: {message}\n{undone}"),
                error: true,
            }
        }
        Some(End::NotStarted(message)) => Status {
            text: if edits == 0 {
                message
            } else {
                format!("{message}\n{undone}")
            },
            error: true,
        },
        None => Status {
            text: format!("Stopped. {undone}"),
            error: false,
        },
    };
    world.write_message(RequestRedraw);
}

/// Keeps unsaved text when TECTA closes.
pub(crate) fn leave(mut exits: MessageReader<AppExit>, mut scripts: ResMut<Scripts>) {
    if exits.read().next().is_some() {
        scripts.keep_draft();
        // Ends the process with it.
        scripts.running = None;
    }
}
