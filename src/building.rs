//! Presentation filters. Never edit the model to switch representations.
use crate::{
    levels::Levels,
    scene::ObjectId,
    selection::Selected,
    surfaces::{Rooms, Surface, slab},
    walls::{Wall, WallAssets, WallEdgeLines, build_mesh},
};
use bevy::{camera::visibility::VisibilitySystems, prelude::*};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use std::collections::HashSet;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Exterior,
    #[default]
    Full,
    Partial,
}
#[derive(Resource, Default, Clone)]
pub struct Building {
    pub open: bool,
    mode: Mode,
    levels: HashSet<u64>,
    rooms: HashSet<Vec<ObjectId>>,
    hide_ceilings: bool,
    pub(crate) hide_walls: bool,
    hidden: HashSet<ObjectId>,
}
crate::project::codec::cases!(Mode {
    Exterior,
    Full,
    Partial
});
crate::project::codec::record!(Building {mode, levels, rooms, hide_ceilings, hide_walls, hidden} skip {open});
/// Changes to the view filters, for scripts; `None` leaves a value alone.
pub(crate) struct Show {
    /// 0 full, 1 exterior, 2 partial.
    pub mode: Option<usize>,
    pub hide_walls: Option<bool>,
    pub hide_ceilings: Option<bool>,
    pub level: Option<(u64, bool)>,
    pub room: Option<(Vec<ObjectId>, bool)>,
    pub hide: Vec<ObjectId>,
    pub clear: bool,
}

impl Building {
    pub(crate) fn show(&mut self, show: Show) {
        if show.clear {
            // As "Clear temporary hiding".
            self.hidden.clear();
            self.hide_ceilings = false;
            self.hide_walls = false;
        }
        if let Some(mode) = show.mode {
            self.mode = [Mode::Full, Mode::Exterior, Mode::Partial][mode.min(2)];
        }
        self.hide_walls = show.hide_walls.unwrap_or(self.hide_walls);
        self.hide_ceilings = show.hide_ceilings.unwrap_or(self.hide_ceilings);
        if let Some((level, on)) = show.level {
            if on {
                self.levels.insert(level);
            } else {
                self.levels.remove(&level);
            }
        }
        if let Some((room, on)) = show.room {
            if on {
                self.rooms.insert(room);
            } else {
                self.rooms.remove(&room);
            }
        }
        self.hidden.extend(show.hide);
    }

    pub(crate) fn summary(&self) -> serde_json::Value {
        let mode = match self.mode {
            Mode::Full => "full",
            Mode::Exterior => "exterior",
            Mode::Partial => "partial",
        };
        let mut levels: Vec<u64> = self.levels.iter().copied().collect();
        levels.sort_unstable();
        let mut hidden: Vec<u64> = self.hidden.iter().map(|i| i.0).collect();
        hidden.sort_unstable();
        serde_json::json!({
            "mode": mode,
            "hide_walls": self.hide_walls,
            "hide_ceilings": self.hide_ceilings,
            "levels": levels,
            "rooms_shown": self.rooms.len(),
            "hidden": hidden,
        })
    }
}

#[derive(Component)]
struct Cap;
pub struct BuildingPlugin;
impl Plugin for BuildingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Building>()
            .add_systems(
                EguiPrimaryContextPass,
                panel.after(crate::workspace::WorkspacePass),
            )
            .add_systems(
                PostUpdate,
                (filter, cap_rooms)
                    .chain()
                    .after(crate::surfaces::rebuild)
                    .after(crate::walls::rebuild_walls)
                    .before(VisibilitySystems::VisibilityPropagate),
            );
    }
}
fn panel(
    mut ctx: EguiContexts,
    mut view: ResMut<Building>,
    levels: Res<Levels>,
    rooms: Res<Rooms>,
    capture: Res<crate::look::Capture>,
    mut glass: ResMut<crate::glass::GlassSurfaces>,
    selection: Query<&ObjectId, (With<Selected>, Or<(With<Wall>, With<Surface>)>)>,
) -> Result {
    if !view.open || capture.hiding() {
        return Ok(());
    }
    let egui_ctx = ctx.ctx_mut()?;
    let mut open = !crate::workspace::chrome::take_evicted(egui_ctx, "Building view");
    let view = view.bypass_change_detection();
    let mut changed = false;
    let frame = crate::workspace::chrome::safe_window(egui_ctx, "Building view", 322.0, true)
        .frame(crate::workspace::chrome::glass_window_frame())
        .open(&mut open)
        .default_width(292.)
        .show(egui_ctx, |ui| {
            for (mode, label) in [
                (Mode::Full, "Full Building"),
                (Mode::Exterior, "Exterior Only"),
                (Mode::Partial, "Partial Interior"),
            ] {
                changed |= ui.radio_value(&mut view.mode, mode, label).changed();
            }
            if view.mode == Mode::Partial {
                ui.separator();
                ui.label("Show interiors for");
                egui::ScrollArea::vertical()
                    .max_height(240.)
                    .show(ui, |ui| {
                        for l in &levels.rows {
                            let mut all = view.levels.contains(&l.id);
                            if ui.checkbox(&mut all, &l.name).changed() {
                                if all {
                                    view.levels.insert(l.id);
                                } else {
                                    view.levels.remove(&l.id);
                                }
                                changed = true;
                            }
                            ui.indent(l.id, |ui| {
                                for (i, r) in rooms.0.iter().filter(|r| r.level == l.id).enumerate()
                                {
                                    let mut show = view.rooms.contains(&r.source);
                                    if ui
                                        .add_enabled(
                                            !all,
                                            egui::Checkbox::new(
                                                &mut show,
                                                format!(
                                                    "Room {}   ·   {:.2} m²",
                                                    i + 1,
                                                    crate::walls::geometry::signed_area(&r.polygon)
                                                ),
                                            ),
                                        )
                                        .changed()
                                    {
                                        if show {
                                            view.rooms.insert(r.source.clone());
                                        } else {
                                            view.rooms.remove(&r.source);
                                        }
                                        changed = true;
                                    }
                                }
                            });
                        }
                    });
            }
            ui.separator();
            changed |= ui.checkbox(&mut view.hide_walls, "Hide walls").changed();
            changed |= ui
                .checkbox(&mut view.hide_ceilings, "Hide ceilings")
                .changed();
            if ui
                .add_enabled(
                    !selection.is_empty(),
                    egui::Button::new("Hide selected construction"),
                )
                .clicked()
            {
                view.hide(selection.iter().copied());
                changed = true;
            }
            if ui.button("Clear temporary hiding").clicked() {
                view.show_all();
                changed = true;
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
    view.open = open;
    if changed {
        egui_ctx.request_repaint();
    }
    Ok(())
}
impl Building {
    /// Hides objects until [`Self::show_all`].
    pub(crate) fn hide(&mut self, ids: impl IntoIterator<Item = ObjectId>) {
        self.hidden.extend(ids);
    }

    /// Shows what was hidden by hand or with the wall and ceiling switches.
    pub(crate) fn show_all(&mut self) {
        self.hidden.clear();
        self.hide_ceilings = false;
        self.hide_walls = false;
    }

    fn inside(&self, level: u64, room: &[ObjectId]) -> bool {
        self.mode == Mode::Full
            || self.mode == Mode::Partial
                && (self.levels.contains(&level) || self.rooms.contains(room))
    }
}
fn contains(poly: &[Vec2], p: Vec2) -> bool {
    poly.iter()
        .zip(poly.iter().cycle().skip(1))
        .filter(|&(a, b)| {
            (a.y > p.y) != (b.y > p.y) && p.x < a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y)
        })
        .count()
        % 2
        == 1
}
fn filter(
    mut commands: Commands,
    view: Res<Building>,
    levels: Res<Levels>,
    rooms: Res<Rooms>,
    mut objects: Query<(
        Entity,
        &ObjectId,
        Option<&Wall>,
        Option<&Surface>,
        Option<&crate::library::Instance>,
        &Transform,
        &mut Visibility,
        Option<&mut WallEdgeLines>,
        Has<Selected>,
        Option<&crate::mass::Mass>,
        Option<&crate::walls::fixtures::WallFixture>,
        Option<&crate::paths::FencePath>,
    )>,
) {
    for (
        entity,
        id,
        wall,
        surface,
        instance,
        transform,
        mut visibility,
        lines,
        selected,
        mass,
        fixture,
        fence,
    ) in &mut objects
    {
        let show = if let Some(w) = wall {
            let mut adjacent = rooms.0.iter().filter(|r| r.source.contains(id));
            let exterior = adjacent.clone().any(|r| r.perimeter.contains(id))
                || (adjacent.clone().next().is_none()
                    && !rooms
                        .0
                        .iter()
                        .any(|r| r.level == w.level && contains(&r.polygon, w.point_at(0.5))));
            levels.visible(w.level)
                && !view.hide_walls
                && (exterior
                    || view.inside(w.level, &[])
                    || adjacent.any(|r| view.inside(w.level, &r.source))
                    || rooms.0.iter().any(|r| {
                        r.level == w.level
                            && view.inside(w.level, &r.source)
                            && contains(&r.polygon, w.point_at(0.5))
                    }))
        } else if let Some(s) = surface {
            levels.visible(s.level)
                && if s.ceiling {
                    !view.hide_ceilings
                        && (view.mode != Mode::Partial
                            || !(view.inside(s.level, &s.source)
                                || (s.roof
                                    && rooms.0.iter().any(|r| {
                                        view.inside(r.level, &r.source)
                                            && !r.shell.is_empty()
                                            && r.shell == s.source
                                    }))))
                } else {
                    view.inside(s.level, &s.source)
                }
        } else if let Some(instance) = instance {
            levels.visible(instance.level)
                && (view.inside(instance.level, &[])
                    || rooms.0.iter().any(|r| {
                        r.level == instance.level
                            && view.inside(instance.level, &r.source)
                            && contains(&r.polygon, transform.translation.xz())
                    }))
        } else if let Some(mass) = mass {
            levels.visible(mass.level)
        } else if let Some(fixture) = fixture {
            levels.visible(fixture.level)
                && !view.hide_walls
                && !view.hidden.contains(&fixture.host)
        } else if let Some(fence) = fence {
            levels.visible(fence.level)
        } else {
            continue;
        } && !view.hidden.contains(id);
        visibility.set_if_neq(if show {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        if let Some(mut lines) = lines
            && lines.hidden == show
        {
            lines.hidden = !show;
        }
        if !show && selected {
            commands.entity(entity).remove::<Selected>();
        }
    }
}
// A presentation-only lid closes unmodelled ceilings in shell views.
fn cap_rooms(
    mut commands: Commands,
    rooms: Res<Rooms>,
    levels: Res<Levels>,
    view: Res<Building>,
    surfaces: Query<&Surface>,
    caps: Query<Entity, With<Cap>>,
    assets: Res<WallAssets>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut last: Local<Vec<Vec<ObjectId>>>,
) {
    let desired: Vec<_> = rooms
        .0
        .iter()
        .filter(|r| {
            !view.hide_ceilings
                && levels.visible(r.level)
                && !view.inside(r.level, &r.source)
                && !surfaces.iter().any(|s| {
                    s.ceiling
                        && (s.source == r.source
                            || (s.roof && !r.shell.is_empty() && r.shell == s.source))
                })
        })
        .map(|r| r.source.clone())
        .collect();
    if *last == desired && !rooms.is_changed() {
        return;
    }
    for e in &caps {
        commands.entity(e).despawn();
    }
    for r in rooms.0.iter().filter(|r| desired.contains(&r.source)) {
        commands.spawn((
            Cap,
            Mesh3d(meshes.add(build_mesh(slab(
                r.lid.as_deref().unwrap_or(&r.polygon),
                r.top,
                0.01,
            )))),
            MeshMaterial3d(assets.material.clone()),
        ));
    }
    *last = desired;
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_filters_are_additive() {
        let mut v = Building {
            mode: Mode::Partial,
            ..default()
        };
        v.rooms.insert(vec![ObjectId(3)]);
        v.levels.insert(4);
        assert!(v.inside(0, &[ObjectId(3)]));
        assert!(v.inside(4, &[]));
        assert!(!v.inside(0, &[]));
        v.mode = Mode::Exterior;
        assert!(!v.inside(4, &[]));
        v.mode = Mode::Full;
        assert!(v.inside(0, &[]));
    }
}
