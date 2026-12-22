//! Stable storeys. Changes to the storey and its contents share a transaction.
use crate::{
    history::{self, Change, History, Transaction},
    scene::ObjectIds,
    walls::WallDefaults,
};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub id: u64,
    pub name: String,
    pub elevation: f32,
    pub height: f32,
    pub visible: bool,
}
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct Levels {
    pub rows: Vec<Level>,
    pub active: u64,
    pub isolate: bool,
    /// Show the levels above the active one; off hides them so the floor
    /// being worked on is open from above.
    pub show_above: bool,
}
impl Default for Levels {
    fn default() -> Self {
        Self {
            rows: vec![Level {
                id: 0,
                name: "Ground floor".into(),
                elevation: 0.,
                height: 3.,
                visible: true,
            }],
            active: 0,
            isolate: false,
            show_above: false,
        }
    }
}
impl Levels {
    pub fn current(&self) -> &Level {
        self.rows.iter().find(|r| r.id == self.active).unwrap()
    }
    pub fn visible(&self, id: u64) -> bool {
        let floor = self.current().elevation;
        self.rows.iter().any(|r| {
            r.id == id
                && r.visible
                && (!self.isolate || id == self.active)
                && (self.show_above || r.elevation <= floor + 1e-4)
        })
    }

    /// Levels from the lowest up.
    pub fn stack(&self) -> Vec<&Level> {
        let mut rows: Vec<&Level> = self.rows.iter().collect();
        rows.sort_by(|a, b| a.elevation.total_cmp(&b.elevation));
        rows
    }

    /// The level above (`up`) or below the active one.
    pub fn neighbour(&self, up: bool) -> Option<&Level> {
        let stack = self.stack();
        let i = stack.iter().position(|r| r.id == self.active)?;
        if up {
            stack.get(i + 1).copied()
        } else {
            i.checked_sub(1).map(|i| stack[i])
        }
    }

    /// Makes the level above or below active. Returns whether it moved.
    pub fn step(&mut self, up: bool) -> bool {
        let Some(id) = self.neighbour(up).map(|r| r.id) else {
            return false;
        };
        self.active = id;
        if let Some(row) = self.rows.iter_mut().find(|r| r.id == id) {
            row.visible = true;
        }
        true
    }

    /// Adds a level on top of the highest one, as tall as the active one,
    /// and makes it active.
    pub fn add_above(&mut self, id: u64) {
        let elevation = self
            .rows
            .iter()
            .map(|r| r.elevation + r.height)
            .fold(f32::NEG_INFINITY, f32::max);
        let height = self.current().height;
        self.rows.push(Level {
            id,
            name: format!("Level {}", self.rows.len() + 1),
            elevation,
            height,
            visible: true,
        });
        self.active = id;
    }

    /// Moves the levels that stood on top of level `id` in `before` along
    /// with its new top, so a taller storey lifts everything above it.
    pub fn lift_above(&mut self, before: &Levels, id: u64) {
        let row = |levels: &Levels| {
            let row = levels.rows.iter().find(|r| r.id == id)?;
            Some(row.elevation + row.height)
        };
        let (Some(old), Some(new)) = (row(before), row(self)) else {
            return;
        };
        for row in &mut self.rows {
            if row.id != id && row.elevation >= old - 1e-3 {
                row.elevation += new - old;
            }
        }
    }

    /// Short storey label: 1F for the lowest level at or above zero, B1 for
    /// the first below it.
    pub fn label(&self, id: u64) -> String {
        let stack = self.stack();
        let ground = stack
            .iter()
            .position(|r| r.elevation >= -1e-3)
            .unwrap_or(stack.len());
        let i = stack.iter().position(|r| r.id == id).unwrap_or(ground);
        if i >= ground {
            format!("{}F", i - ground + 1)
        } else {
            format!("B{}", ground - i)
        }
    }
}
#[derive(Resource, Default)]
pub struct LevelPanel {
    pub open: bool,
    draft: Option<Level>,
    confirm: bool,
    /// Whether an edit leaves the levels above where they are.
    keep_above: bool,
}

/// Asks for a new storey height; the walls, the ceiling, whatever stands on
/// top and the levels above follow in one undo step.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub struct ResizeFloor {
    pub level: u64,
    pub height: f32,
}

pub struct LevelsPlugin;
impl Plugin for LevelsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Levels>()
            .init_resource::<LevelPanel>()
            .add_systems(
                EguiPrimaryContextPass,
                levels_panel.after(crate::workspace::WorkspacePass),
            )
            .add_message::<ResizeFloor>()
            .add_systems(Update, (ride_floor, resize_floor))
            .add_systems(PostUpdate, sync_defaults);
    }
}

/// Moves the viewport camera with the floor being worked on, like a lift:
/// switching storeys (from any source, undo included) eases the camera up
/// or down by the change in floor height, keeping the view of the floor.
fn ride_floor(
    levels: Res<Levels>,
    time: Res<Time>,
    mut camera: Single<&mut Transform, With<crate::camera::ViewportCamera>>,
    mut last: Local<Option<f32>>,
    mut remaining: Local<f32>,
) {
    let floor = levels.current().elevation;
    if let Some(previous) = *last
        && previous != floor
    {
        *remaining += floor - previous;
    }
    *last = Some(floor);
    if *remaining == 0.0 {
        return;
    }
    let step = if remaining.abs() < 0.005 {
        *remaining
    } else {
        *remaining * (1.0 - (-time.delta_secs() * 14.0).exp())
    };
    camera.translation.y += step;
    *remaining -= step;
}

pub(crate) fn resize_floor(
    mut requests: MessageReader<ResizeFloor>,
    mut commands: Commands,
    mut levels: ResMut<Levels>,
    mut history: ResMut<History>,
    mut ids: ResMut<ObjectIds>,
    objects: Query<history::SnapshotItem>,
) {
    // Only the last one: earlier ones would settle on stale contents.
    let Some(request) = requests.read().last() else {
        return;
    };
    let before = levels.clone();
    let mut after = before.clone();
    let Some(row) = after.rows.iter_mut().find(|r| r.id == request.level) else {
        return;
    };
    let height = request.height.clamp(0.05, 10000.0);
    if !height.is_finite() || (row.height - height).abs() < 1e-5 {
        return;
    }
    let label = format!("{} height {height:.2} m", row.name);
    row.height = height;
    after.lift_above(&before, request.level);
    let changes = settle(
        &mut commands,
        &objects,
        &mut ids,
        &before,
        &mut after,
        false,
        false,
    );
    *levels = after;
    history.record(Transaction::new(label, changes));
}

fn sync_defaults(
    levels: Res<Levels>,
    mut defaults: ResMut<WallDefaults>,
    mut fence_defaults: Option<ResMut<crate::paths::FenceDefaults>>,
    mut last: Local<Option<(u64, f32, f32)>>,
) {
    let r = levels.current();
    let key = (r.id, r.elevation, r.height);
    if *last != Some(key) {
        defaults.level = r.id;
        defaults.elevation = r.elevation;
        defaults.height = r.height;
        if let Some(fence) = fence_defaults.as_deref_mut() {
            fence.level = r.id;
            fence.elevation = r.elevation;
        }
        *last = Some(key);
    }
}
#[allow(clippy::too_many_arguments)]
fn levels_panel(
    mut ctx: EguiContexts,
    mut panel: ResMut<LevelPanel>,
    mut levels: ResMut<Levels>,
    mut history: ResMut<History>,
    mut commands: Commands,
    objects: Query<history::SnapshotItem>,
    mut ids: ResMut<ObjectIds>,
    capture: Res<crate::look::Capture>,
    mut glass: ResMut<crate::glass::GlassSurfaces>,
) -> Result {
    if !panel.open || capture.hiding() {
        return Ok(());
    }
    let before = levels.clone();
    let old = before.current();
    if panel.draft.as_ref().is_none_or(|draft| draft.id != old.id) || levels.is_changed() {
        panel.draft = Some(old.clone());
        panel.confirm = false;
    }
    let egui_ctx = ctx.ctx_mut()?;
    let mut open = !crate::workspace::chrome::take_evicted(egui_ctx, "Building levels");
    let mut duplicate = false;
    let mut delete = false;
    let frame = crate::workspace::chrome::safe_window(egui_ctx, "Building levels", 334.0, true)
        .frame(crate::workspace::chrome::glass_window_frame())
        .open(&mut open)
        .default_width(304.)
        .show(egui_ctx, |ui| {
            egui::ScrollArea::vertical()
                .max_height(220.)
                .show(ui, |ui| {
                    for row in before.rows.iter().rev() {
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(
                                    row.visible,
                                    if row.visible { "On" } else { "Off" },
                                )
                                .on_hover_text("Toggle visibility")
                                .clicked()
                            {
                                levels
                                    .rows
                                    .iter_mut()
                                    .find(|r| r.id == row.id)
                                    .unwrap()
                                    .visible = !row.visible;
                            }
                            if ui
                                .selectable_label(
                                    row.id == old.id,
                                    format!("{}    {:+.2} m", row.name, row.elevation),
                                )
                                .clicked()
                            {
                                levels.active = row.id;
                                levels
                                    .rows
                                    .iter_mut()
                                    .find(|r| r.id == row.id)
                                    .unwrap()
                                    .visible = true;
                            }
                        });
                    }
                });
            let mut isolate = levels.isolate;
            if ui.checkbox(&mut isolate, "Isolate active level").changed() {
                levels.isolate = isolate;
            }
            ui.separator();
            let panel = &mut *panel;
            let draft = panel.draft.as_mut().unwrap();
            // Applied when a field is left or its drag ends.
            let mut apply = ui.text_edit_singleline(&mut draft.name).lost_focus();
            for (label, value, min) in [
                ("Elevation", &mut draft.elevation, -10000.),
                ("Height", &mut draft.height, 0.05),
            ] {
                ui.horizontal(|ui| {
                    ui.label(label);
                    let field = ui.add(
                        egui::DragValue::new(value)
                            .range(min..=10000.)
                            .speed(0.05)
                            .suffix(" m"),
                    );
                    apply |= field.lost_focus() || field.drag_stopped();
                });
            }
            let mut carry = !panel.keep_above;
            ui.checkbox(&mut carry, "Move the floors above with it")
                .on_hover_text("Off leaves the other floors where they are");
            panel.keep_above = !carry;
            if apply && !draft.name.trim().is_empty() && *draft != *old {
                *levels.rows.iter_mut().find(|r| r.id == old.id).unwrap() = draft.clone();
                if carry {
                    levels.lift_above(&before, old.id);
                }
            }
            ui.horizontal(|ui| {
                for (label, copy) in [("+ Level", false), ("Duplicate", true)] {
                    if ui.button(label).clicked() {
                        duplicate = copy;
                        let id = ids.next().0;
                        let elevation = levels
                            .rows
                            .iter()
                            .map(|r| r.elevation + r.height)
                            .fold(f32::NEG_INFINITY, f32::max);
                        let name = if copy {
                            format!("{} copy", old.name)
                        } else {
                            format!("Level {}", levels.rows.len() + 1)
                        };
                        levels.rows.push(Level {
                            id,
                            name,
                            elevation,
                            height: old.height,
                            visible: true,
                        });
                        levels.active = id;
                    }
                }
                if ui
                    .add_enabled(levels.rows.len() > 1, egui::Button::new("Delete"))
                    .clicked()
                {
                    panel.confirm = true;
                }
            });
            if panel.confirm {
                ui.label("Remove this level and its contents?");
                ui.horizontal(|ui| {
                    if ui.button("Remove level").clicked() {
                        delete = true;
                        levels.rows.retain(|r| r.id != old.id);
                        levels.active = levels.rows[0].id;
                    }
                    if ui.button("Cancel").clicked() {
                        panel.confirm = false;
                    }
                });
            }
        });
    if let Some(frame) = frame {
        glass.push_logical(
            frame.response.rect,
            f32::from(crate::workspace::chrome::PANEL_RADIUS),
            crate::glass::GlassKind::Sheet,
            egui_ctx.pixels_per_point(),
        );
    }
    panel.open = open;
    if before == *levels {
        return Ok(());
    }
    panel.draft = None;
    panel.confirm = false;
    let changes = settle(
        &mut commands,
        &objects,
        &mut ids,
        &before,
        &mut levels,
        duplicate,
        delete,
    );
    history.record(Transaction::new("Building level", changes));
    Ok(())
}

/// Carries a level edit from `before` to `levels` into the level's contents
/// (moved, copied or removed), and returns every change of the step, the
/// level list first. The contents are changed through `commands`.
pub(crate) fn settle(
    commands: &mut Commands,
    objects: &Query<history::SnapshotItem>,
    ids: &mut ObjectIds,
    before: &Levels,
    levels: &mut Levels,
    duplicate: bool,
    delete: bool,
) -> Vec<Change> {
    let old = before.current();
    levels
        .rows
        .sort_by(|a, b| a.elevation.total_cmp(&b.elevation));
    let mut changes = vec![Change::Levels {
        before: before.clone(),
        after: levels.clone(),
    }];
    let pairs: Vec<(Level, Level)> = if duplicate || delete {
        vec![(old.clone(), levels.current().clone())]
    } else {
        before
            .rows
            .iter()
            .filter_map(|o| {
                let n = levels.rows.iter().find(|n| n.id == o.id)?;
                (n.elevation != o.elevation || n.height != o.height).then(|| (o.clone(), n.clone()))
            })
            .collect()
    };
    let existing: HashMap<_, _> = objects.iter().map(|item| (*item.id, item.entity)).collect();
    // Where each storey's top goes, for what reaches it.
    let tops: Vec<(f32, f32)> = pairs
        .iter()
        .map(|(o, n)| (o.elevation + o.height, n.elevation + n.height))
        .collect();
    for (old, new) in &pairs {
        let dy = new.elevation - old.elevation;
        let old_top = old.elevation + old.height;
        // What stands on the storey's walls goes up and down with them.
        let on_top = |y: f32| {
            if duplicate || y < old_top - 0.05 {
                dy
            } else {
                dy + new.height - old.height
            }
        };
        let mut contents = vec![];
        for item in objects {
            if item.wall.is_some_and(|w| w.level == old.id)
                || item.surface.is_some_and(|s| s.level == old.id)
                || item.instance.is_some_and(|i| i.level == old.id)
                || item.mass.is_some_and(|m| m.level == old.id)
                || item.fixture.is_some_and(|f| f.level == old.id)
                || item.fence.is_some_and(|p| p.level == old.id)
            {
                history::snapshot_tree(item.entity, objects, &mut contents);
            }
        }
        if delete {
            for obj in contents.iter().rev() {
                commands.entity(existing[&obj.id]).despawn();
            }
            changes.push(Change::Delete(contents));
        } else {
            let remap: HashMap<_, _> = if duplicate {
                contents.iter().map(|o| (o.id, ids.next())).collect()
            } else {
                default()
            };
            let mut spawned = HashMap::new();
            for obj in &mut contents {
                if let Some(instance) = &mut obj.instance {
                    instance.level = new.id;
                    let before = obj.transform;
                    obj.transform.translation.y += on_top(before.translation.y);
                    if !duplicate {
                        commands.entity(existing[&obj.id]).insert(obj.transform);
                        changes.push(Change::Transform {
                            id: obj.id,
                            before,
                            after: obj.transform,
                        });
                    }
                }
                if let Some(m) = &mut obj.mass {
                    let prior = m.clone();
                    m.level = new.id;
                    let before = obj.transform;
                    obj.transform.translation.y += on_top(foot(m, &before, old));
                    if !duplicate {
                        commands
                            .entity(existing[&obj.id])
                            .insert((obj.transform, m.clone()));
                        changes.push(Change::Transform {
                            id: obj.id,
                            before,
                            after: obj.transform,
                        });
                        changes.push(Change::Mass {
                            id: obj.id,
                            before: prior,
                            after: m.clone(),
                        });
                    }
                }
                if let Some(w) = &mut obj.wall {
                    let prior = *w;
                    w.elevation += dy;
                    w.level = new.id;
                    let top = prior.elevation + prior.height;
                    if (w.height - old.height).abs() < 1e-5 {
                        w.height = new.height;
                    } else if !duplicate
                        && let Some((_, to)) =
                            tops.iter().find(|(from, _)| (from - top).abs() < 1e-3)
                    {
                        // A wall on a plinth or through several storeys still
                        // ends at the storey it reached.
                        w.height = (to - w.elevation).max(0.05);
                    }
                    if !duplicate {
                        commands.entity(existing[&obj.id]).insert(*w);
                        changes.push(Change::Wall {
                            id: obj.id,
                            before: prior,
                            after: *w,
                        });
                    }
                }
                if let Some(s) = &mut obj.surface {
                    let prior = s.clone();
                    s.level = new.id;
                    if s.source.is_empty() {
                        s.elevation += if s.ceiling {
                            dy + new.height - old.height
                        } else if s.roof {
                            on_top(s.elevation)
                        } else {
                            dy
                        };
                    }
                    if duplicate {
                        for id in &mut s.source {
                            if let Some(new) = remap.get(id) {
                                *id = *new;
                            }
                        }
                        s.source.sort();
                    } else {
                        commands.entity(existing[&obj.id]).insert(s.clone());
                        changes.push(Change::Surface {
                            id: obj.id,
                            before: prior,
                            after: s.clone(),
                        });
                    }
                }
                if let Some(f) = &mut obj.fixture {
                    let prior = f.clone();
                    f.level = new.id;
                    if duplicate {
                        if let Some(&new_host) = remap.get(&f.host) {
                            f.host = new_host;
                        }
                    } else {
                        commands.entity(existing[&obj.id]).insert(f.clone());
                        changes.push(Change::Fixture {
                            id: obj.id,
                            before: prior,
                            after: f.clone(),
                        });
                    }
                }
                if let Some(p) = &mut obj.fence {
                    let prior = p.clone();
                    p.level = new.id;
                    p.elevation += on_top(p.elevation);
                    if !duplicate {
                        commands.entity(existing[&obj.id]).insert(p.clone());
                        changes.push(Change::FencePath {
                            id: obj.id,
                            before: prior,
                            after: p.clone(),
                        });
                    }
                }
                if duplicate {
                    obj.id = remap[&obj.id];
                    obj.parent = obj.parent.map(|id| remap[&id]);
                    obj.name = Some(Name::new(format!(
                        "{} · {}",
                        obj.name.as_ref().map_or("Object", |n| n.as_str()),
                        new.name
                    )));
                    history::spawn_snapshot(commands, obj, &mut spawned, &existing);
                }
            }
            if duplicate {
                changes.push(Change::Create(contents));
            }
        }
    }
    changes
}

/// The height a block counts as standing at: its base if it reaches the
/// storey's top from the upper half of the storey (a cornice, a chimney),
/// otherwise the floor (a column, a table).
fn foot(mass: &crate::mass::Mass, transform: &Transform, level: &Level) -> f32 {
    let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
    for v in &mass.vertices {
        let y = transform.transform_point(*v).y;
        (low, high) = (low.min(y), high.max(y));
    }
    let top = level.elevation + level.height;
    if high >= top - 0.05 && low > level.elevation + 0.5 * level.height {
        top
    } else {
        level.elevation
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn floors_step_add_and_hide_above() {
        let mut l = Levels::default();
        assert!(!l.step(true));
        assert!(!l.step(false));
        l.add_above(7);
        assert_eq!(l.active, 7);
        assert_eq!(l.current().elevation, 3.);
        assert_eq!(l.label(7), "2F");
        assert!(l.step(false));
        assert_eq!(l.active, 0);
        // The floor above is hidden until shown.
        assert!(!l.visible(7));
        l.show_above = true;
        assert!(l.visible(7));
        assert!(l.step(true));
        assert_eq!(l.active, 7);
        assert!(l.visible(0));
    }

    #[test]
    fn isolation_and_switching() {
        let mut l = Levels::default();
        l.rows.push(Level {
            id: 5,
            elevation: 3.,
            ..l.current().clone()
        });
        l.isolate = true;
        assert!(!l.visible(5));
        l.active = 5;
        assert!(!l.visible(0));
        assert_eq!(l.current().elevation, 3.);
    }
}
