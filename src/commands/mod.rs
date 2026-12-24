//! Named commands on the running scene: the one list every outside client
//! (the MCP connection now, the Python editor later) translates to. See
//! `docs/commands.md`.
//!
//! A [`Command`] is static data (name, description, typed parameters, from
//! which the JSON schema and the checks both come) and a handler. Commands
//! run on the main thread, one per frame, from [`run_queue`]. A scene edit
//! is made of [`Change`]s applied through the history's own path, so one
//! command (or one `batch`) is one undo step, and a failed one leaves
//! nothing behind.

mod assets;
mod build;
mod cloth;
mod faces;
mod files;
mod objects;
mod ornaments;
mod params;
mod repeat;
mod rollback;
mod scene;
mod script;
mod shape;
mod solids;
mod stage;
#[cfg(test)]
pub(crate) mod tests;
mod view;
mod walls;

use std::sync::LazyLock;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy::window::RequestRedraw;
use serde_json::{Map, Value, json};

use crate::history::{self, Change, History, Transaction};

pub use params::{Args, Param, Type};
pub use script::{ScriptRun, begin as begin_script, finish as finish_script};

/// What a command does to the scene, which decides where it may run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Changes nothing.
    Read,
    /// A scene edit: one undo step, and may be part of a `batch`.
    Edit,
    /// Selection, history, files and captures: not part of a `batch`.
    Session,
    /// Runs other commands.
    Batch,
}

pub struct Command {
    pub name: &'static str,
    pub description: &'static str,
    pub params: &'static [Param],
    pub access: Access,
    run: fn(&mut Ctx, &Args) -> Result<Outcome, Error>,
}

/// Why a command did nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
    pub param: Option<String>,
    /// The values or range `param` takes.
    pub allowed: Option<Value>,
    /// The failing step of a batch.
    pub index: Option<usize>,
}

impl Error {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            ..Default::default()
        }
    }

    pub fn param(mut self, name: impl Into<String>) -> Self {
        self.param = Some(name.into());
        self
    }

    pub fn allowed(mut self, allowed: Value) -> Self {
        self.allowed = Some(allowed);
        self
    }

    pub fn to_json(&self) -> Value {
        let mut out = Map::new();
        out.insert("code".into(), self.code.into());
        out.insert("message".into(), self.message.clone().into());
        if let Some(param) = &self.param {
            out.insert("param".into(), param.clone().into());
        }
        if let Some(allowed) = &self.allowed {
            out.insert("allowed".into(), allowed.clone());
        }
        if let Some(index) = self.index {
            out.insert("index".into(), index.into());
        }
        Value::Object(out)
    }
}

/// Work that finishes some frames later (a capture): called each frame
/// until it returns the result.
type Wait = Box<dyn FnMut(&mut World) -> Option<Result<Value, Error>> + Send + Sync>;

pub enum Outcome {
    Done(Value),
    Wait(Wait),
}

impl From<Value> for Outcome {
    fn from(value: Value) -> Self {
        Self::Done(value)
    }
}

/// The scene a handler works on and the changes it has made so far.
pub struct Ctx<'w> {
    pub world: &'w mut World,
    changes: Vec<Change>,
    /// The undo label; the last edit of a command names it.
    label: String,
}

impl<'w> Ctx<'w> {
    fn new(world: &'w mut World) -> Self {
        Self {
            world,
            changes: Vec::new(),
            label: String::new(),
        }
    }

    /// Applies an edit at once, as redo would, and keeps it for the step.
    pub fn apply(&mut self, change: Change) {
        history::apply_changes(self.world, std::slice::from_ref(&change), true);
        self.changes.push(change);
    }

    /// Keeps an edit the caller has already made to the scene.
    pub fn applied(&mut self, change: Change) {
        self.changes.push(change);
    }

    pub fn label(&mut self, label: impl Into<String>) {
        self.label = label.into();
    }

    fn revert(&mut self) {
        history::apply_changes(self.world, &self.changes, false);
        self.changes.clear();
    }

    fn record(&mut self) {
        if self.changes.is_empty() {
            return;
        }
        let label = std::mem::take(&mut self.label);
        let changes = std::mem::take(&mut self.changes);
        if history::has_material_change(&changes) {
            self.world
                .resource_mut::<crate::materials::MaterialLibrary>()
                .save();
        }
        self.world
            .resource_mut::<History>()
            .record(Transaction::new(label, changes));
    }
}

/// Moves a pasted copy by `offset`; what follows walls stays with them.
pub(crate) fn shift_copy(snapshot: &mut history::ObjectSnapshot, offset: Vec3) {
    let _ = objects::shift(snapshot, offset, Transform::IDENTITY);
}

/// Every command, in the order clients see them.
pub fn registry() -> &'static [&'static Command] {
    static ALL: LazyLock<Vec<&'static Command>> = LazyLock::new(|| {
        [
            scene::COMMANDS,
            objects::COMMANDS,
            build::COMMANDS,
            solids::COMMANDS,
            stage::COMMANDS,
            walls::COMMANDS,
            faces::COMMANDS,
            shape::COMMANDS,
            ornaments::COMMANDS,
            repeat::COMMANDS,
            assets::COMMANDS,
            view::COMMANDS,
            cloth::COMMANDS,
            files::COMMANDS,
            BATCH,
        ]
        .into_iter()
        .flatten()
        .collect()
    });
    &ALL
}

pub fn find(name: &str) -> Option<&'static Command> {
    registry().iter().copied().find(|c| c.name == name)
}

/// The JSON schema of a command's arguments.
pub fn schema(command: &Command) -> Value {
    params::object_schema(command.params)
}

/// Checks `args` against `command` and runs it on `world`.
#[cfg(test)]
pub fn execute(world: &mut World, name: &str, args: Value) -> Result<Outcome, Error> {
    execute_from(world, name, args, None)
}

/// Whether the running script (`run`) or anything else may send `command`
/// now. A run is taken back as a whole, so nothing else may edit under it,
/// and the script itself may not move the history or replace the scene.
fn allowed_now(world: &World, command: &Command, run: Option<u64>) -> Result<(), Error> {
    let active = world.get_resource::<ScriptRun>().map(|r| r.id);
    match run {
        Some(run) if active != Some(run) => Err(Error::new("stopped", "This script run has ended")),
        Some(_)
            if matches!(
                command.name,
                "history.undo" | "history.redo" | "project.new" | "project.open"
            ) =>
        {
            Err(Error::new(
                "not_allowed_in_script",
                format!(
                    "{} cannot be used in a script: a run is one undo step on one scene",
                    command.name
                ),
            ))
        }
        None if active.is_some()
            && command.access != Access::Read
            && command.name != "view.capture" =>
        {
            Err(Error::new(
                "script_running",
                "A script is running in TECTA: wait for it to end or stop it",
            ))
        }
        _ => Ok(()),
    }
}

/// [`execute`] for a command sent by script run `run`.
pub fn execute_from(
    world: &mut World,
    name: &str,
    args: Value,
    run: Option<u64>,
) -> Result<Outcome, Error> {
    let command =
        find(name).ok_or_else(|| Error::new("unknown_command", format!("No command {name}")))?;
    allowed_now(world, command, run)?;
    let args = params::check(command.params, args)?;
    let checkpoint = matches!(command.access, Access::Edit | Access::Batch)
        .then(|| rollback::Checkpoint::capture(world, command.access == Access::Batch));
    let mut ctx = Ctx::new(world);
    match (command.run)(&mut ctx, &args) {
        Ok(outcome) => {
            ctx.record();
            Ok(outcome)
        }
        Err(error) => {
            ctx.revert();
            if let Some(checkpoint) = checkpoint {
                checkpoint.restore(ctx.world);
            }
            Err(error)
        }
    }
}

const BATCH: &[Command] = &[Command {
    name: "batch",
    description: "Run several scene edits (and reads) as one undo step, all or nothing: if one \
        fails, nothing stays changed and the error gives its index. A value \"$0\" stands for \
        the id made by step 0, \"$name\" for the id of the step given \"as\": \"name\", and \
        \"$name.slot\" for another field of its result. Selection, history, project, export \
        and capture commands cannot be steps.",
    params: &[
        Param::required(
            "commands",
            Type::Steps,
            "Steps, run in order: {\"command\": \"wall.create\", \"args\": {...}, \"as\": \"name\"}",
        ),
        Param::optional("label", Type::Text, "Undo label of the whole step"),
    ],
    access: Access::Batch,
    run: run_batch,
}];

fn run_batch(ctx: &mut Ctx, args: &Args) -> Result<Outcome, Error> {
    let steps = args.array("commands");
    let mut results: Vec<Value> = Vec::new();
    let mut names: Map<String, Value> = Map::new();
    for (index, step) in steps.iter().enumerate() {
        let result = run_step(ctx, step, &results, &names).map_err(|mut error| {
            error.index = Some(index);
            error.message = format!("Step {index}: {}", error.message);
            error
        })?;
        if let Some(name) = step.get("as").and_then(Value::as_str) {
            names.insert(name.to_owned(), result.clone());
        }
        results.push(result);
    }
    ctx.label(
        args.text("label")
            .map_or_else(|| format!("Batch of {}", steps.len()), str::to_owned),
    );
    Ok(json!({ "results": results }).into())
}

fn run_step(
    ctx: &mut Ctx,
    step: &Value,
    results: &[Value],
    names: &Map<String, Value>,
) -> Result<Value, Error> {
    let bad = |message: &str| Error::new("invalid_param", message).param("commands");
    let step = step.as_object().ok_or_else(|| bad("A step is an object"))?;
    if let Some(extra) = step
        .keys()
        .find(|k| !matches!(k.as_str(), "command" | "args" | "as"))
    {
        return Err(bad(&format!("A step has no field {extra}")));
    }
    let name = step
        .get("command")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("A step names its command"))?;
    let command =
        find(name).ok_or_else(|| Error::new("unknown_command", format!("No command {name}")))?;
    if !matches!(command.access, Access::Edit | Access::Read) {
        return Err(Error::new(
            "not_allowed_in_batch",
            format!("{name} cannot be a step of a batch"),
        ));
    }
    let mut args = step.get("args").cloned().unwrap_or_else(|| json!({}));
    substitute(&mut args, results, names)?;
    let args = params::check(command.params, args)?;
    match (command.run)(ctx, &args)? {
        Outcome::Done(value) => Ok(value),
        Outcome::Wait(_) => Err(Error::new(
            "not_allowed_in_batch",
            format!("{name} cannot be a step of a batch"),
        )),
    }
}

/// Replaces "$step" strings with what the earlier step made.
fn substitute(
    value: &mut Value,
    results: &[Value],
    names: &Map<String, Value>,
) -> Result<(), Error> {
    match value {
        Value::String(text) if text.starts_with('$') => {
            let (step, field) = text[1..].split_once('.').unwrap_or((&text[1..], "id"));
            let result = match step.parse::<usize>() {
                Ok(i) => results.get(i),
                Err(_) => names.get(step),
            };
            let found = result.and_then(|r| r.get(field)).ok_or_else(|| {
                Error::new(
                    "bad_reference",
                    format!("{text} does not name a result of an earlier step"),
                )
            })?;
            *value = found.clone();
        }
        Value::Array(items) => {
            for item in items {
                substitute(item, results, names)?;
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                substitute(item, results, names)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// A command waiting to run, and where its result goes.
pub struct Job {
    /// The script run that sent it, if a script did.
    pub run: Option<u64>,
    pub command: String,
    pub args: Value,
    pub reply: Sender<Result<Value, Error>>,
}

/// Hands jobs to the main thread from any other, and wakes it.
#[derive(Clone)]
pub struct Submit {
    /// The script run these jobs belong to.
    run: Option<u64>,
    jobs: Sender<Job>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Submit {
    /// The same way in, for the commands of script run `run`.
    pub fn for_script(mut self, run: u64) -> Self {
        self.run = Some(run);
        self
    }

    pub fn run(&self) -> Option<u64> {
        self.run
    }

    pub fn send(&self, job: Job) -> bool {
        let sent = self.jobs.send(job).is_ok();
        (self.wake)();
        sent
    }
}

/// A command that takes frames to finish: who sent it and where it answers.
struct Waiting {
    run: Option<u64>,
    /// Only reads, so it can be given up half way. A capture cannot: it puts
    /// the grid and gizmos back when it ends.
    droppable: bool,
    wait: Wait,
    reply: Sender<Result<Value, Error>>,
}

/// The receiving side of the queue.
#[derive(Resource)]
pub struct Queue {
    jobs: Mutex<Receiver<Job>>,
    sender: Sender<Job>,
    waiting: Option<Waiting>,
}

impl Default for Queue {
    fn default() -> Self {
        let (sender, jobs) = channel();
        Self {
            jobs: Mutex::new(jobs),
            sender,
            waiting: None,
        }
    }
}

impl Queue {
    pub fn submit(&self, wake: Arc<dyn Fn() + Send + Sync>) -> Submit {
        Submit {
            run: None,
            jobs: self.sender.clone(),
            wake,
        }
    }
}

pub struct CommandsPlugin;

impl Plugin for CommandsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Queue>()
            .add_message::<RequestRedraw>()
            .add_systems(Update, run_queue.before(crate::walls::WallEditSystems));
        files::watch_pipelines(app);
    }
}

/// Runs the next queued command. One a frame, so everything derived from
/// the scene (meshes, rooms, transforms) has caught up before the next.
pub(crate) fn run_queue(world: &mut World) {
    let mut queue = world.resource_mut::<Queue>();
    if let Some(mut waiting) = queue.waiting.take() {
        let ended = waiting.droppable
            && waiting.run.is_some()
            && waiting.run != world.get_resource::<ScriptRun>().map(|r| r.id);
        // A stopped script no longer waits for its answer.
        if !ended {
            match (waiting.wait)(world) {
                Some(result) => {
                    let _ = waiting.reply.send(result);
                }
                None => world.resource_mut::<Queue>().waiting = Some(waiting),
            }
            world.write_message(RequestRedraw);
            return;
        }
    }
    // Never edit under the user's own drag: it would record on top of it.
    if world
        .get_resource::<ButtonInput<MouseButton>>()
        .is_some_and(|mouse| mouse.pressed(MouseButton::Left))
    {
        return;
    }
    let next = world
        .resource_mut::<Queue>()
        .jobs
        .get_mut()
        .ok()
        .and_then(|jobs| jobs.try_recv().ok());
    let Some(job) = next else {
        return;
    };
    match execute_from(world, &job.command, job.args, job.run) {
        Ok(Outcome::Done(value)) => {
            let _ = job.reply.send(Ok(value));
        }
        Ok(Outcome::Wait(wait)) => {
            world.resource_mut::<Queue>().waiting = Some(Waiting {
                run: job.run,
                droppable: job.command != "view.capture",
                wait,
                reply: job.reply,
            });
        }
        Err(error) => {
            let _ = job.reply.send(Err(error));
        }
    }
    // Show the change, and look for the next command.
    world.write_message(RequestRedraw);
}
