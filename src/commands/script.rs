//! The one undo step of a script run.
//!
//! While a [`ScriptRun`] exists, each command the script sends still succeeds
//! or fails on its own, but the history holds what it changed, together with
//! whatever is edited by hand meanwhile. A run that ends well records it all
//! as one step; a run that fails or is stopped takes it all back and offers it
//! to Redo, so that work done by hand meanwhile is not lost. Keeping both in one list, in order, is what lets either end
//! leave the history true to the scene.

use bevy::prelude::*;

use super::rollback::Checkpoint;
use crate::history::{self, History, HistoryRequest, Transaction};

/// The script that is running, if any.
#[derive(Resource)]
pub struct ScriptRun {
    /// Tells this run's commands from those of an earlier one.
    pub(crate) id: u64,
    checkpoint: Checkpoint,
}

/// Starts collecting a run's edits. One run at a time.
pub fn begin(world: &mut World) -> u64 {
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    debug_assert!(!world.contains_resource::<ScriptRun>());
    let id = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let run = ScriptRun {
        id,
        checkpoint: Checkpoint::capture_run(world),
    };
    world.resource_mut::<History>().hold();
    world.insert_resource(run);
    id
}

/// Ends the run: `keep` records its edits as one step named `label`,
/// otherwise they are undone and Redo gets them as that step. Returns how many edits there were.
pub fn finish(world: &mut World, keep: bool, label: &str) -> usize {
    let Some(run) = world.remove_resource::<ScriptRun>() else {
        return 0;
    };
    let changes = world.resource_mut::<History>().release();
    // An undo asked for while the run was still on must not take its step.
    if let Some(mut requests) = world.get_resource_mut::<Messages<HistoryRequest>>() {
        requests.clear();
    }
    let count = changes.len();
    crate::project::script_over(world);
    if keep {
        world
            .resource_mut::<History>()
            .record(Transaction::new(label, changes));
        return count;
    }
    let materials = history::has_material_change(&changes);
    history::apply_changes(world, &changes, false);
    run.checkpoint.restore_run(world);
    if materials {
        world
            .resource_mut::<crate::materials::MaterialLibrary>()
            .save();
    }
    world
        .resource_mut::<History>()
        .shelve(Transaction::new(label, changes));
    count
}
