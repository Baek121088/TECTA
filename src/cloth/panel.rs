use super::*;
use crate::{
    history::{self, Change, History, ObjectSnapshot, Transaction},
    scene::{Ground, ObjectIds},
    selection::{Selected, SelectionCounter},
    walls::{fixtures::WallFixture, openings::OpeningFrame},
};
use bevy::ecs::system::SystemParam;
use bevy_egui::egui;

type SupportItem = (
    &'static ObjectId,
    &'static GlobalTransform,
    &'static Aabb,
    Option<&'static Name>,
);

#[derive(SystemParam)]
pub(crate) struct Panel<'w, 's> {
    commands: Commands<'w, 's>,
    ids: ResMut<'w, ObjectIds>,
    counter: ResMut<'w, SelectionCounter>,
    materials: ResMut<'w, Assets<StandardMaterial>>,
    selection: Query<'w, 's, (Entity, &'static ObjectId, &'static Selected)>,
    bounds: Query<'w, 's, SupportItem, (Without<Cloth>, Without<Ground>)>,
    windows: Query<'w, 's, &'static WallFixture>,
    openings: Query<'w, 's, &'static OpeningFrame>,
    live: Query<'w, 's, (&'static mut Cloth, &'static Mesh3d)>,
    draft: Local<'s, Option<(ObjectId, Settings, Settings)>>,
}

impl Panel<'_, '_> {
    pub fn show(&mut self, ui: &mut egui::Ui, history: &mut History, ground: f32) {
        let selected = self
            .selection
            .iter()
            .max_by_key(|(_, _, s)| s.0)
            .map(|(e, id, _)| (e, *id));
        if let Some((entity, id)) = selected
            && self.live.contains(entity)
        {
            self.edit(ui, history, entity, id);
            return;
        }
        *self.draft = None;
        let mut fit = super::fit::free(ground);
        let mut parent = None;
        if let Some((entity, id)) = selected
            && let Ok((_, t, bounds, _)) = self.bounds.get(entity)
        {
            let window = self.windows.get(entity).ok();
            fit = super::fit::around(ground, id, t, bounds, window);
            parent = Some((id, entity));
            if window.is_some() {
                ui.weak("Curtain hangs across the selected opening.");
            } else if let Ok(frame) = self.openings.get(entity)
                && !frame.cuts.is_empty()
            {
                ui.weak("Hang across an opening on this wall");
                let mut chosen = None;
                for (i, transform, size) in super::fit::openings(frame) {
                    if ui.button(format!("Curtain · opening {}", i + 1)).clicked() {
                        chosen = Some(transform);
                        fit.curtain.size = size;
                        break;
                    }
                }
                if let Some(transform) = chosen {
                    self.create(history, fit.curtain, transform, parent);
                }
                return;
            } else {
                ui.weak("Use the selection as a rail or a table top.");
            }
        } else {
            ui.weak("Select a rail, opening or tabletop to fit the cloth. Without a selection, cloth starts near the level origin and falls to the floor.");
        }
        let super::fit::Fit {
            curtain,
            mount,
            table,
            drop,
        } = fit;
        ui.horizontal_wrapped(|ui| {
            if ui.button("+ Curtain").clicked() {
                self.create(history, curtain, mount, parent);
            }
            if ui.button("+ Tablecloth").clicked() {
                self.create(history, table, drop, None);
            }
        });
    }

    fn create(
        &mut self,
        history: &mut History,
        mut settings: Settings,
        transform: Transform,
        parent: Option<(ObjectId, Entity)>,
    ) {
        settings.size = settings.size.clamp(Vec2::splat(0.2), Vec2::splat(20.));
        let name = if settings.curtain {
            "Curtain"
        } else {
            "Tablecloth"
        };
        let snapshot = ObjectSnapshot {
            id: self.ids.next(),
            name: Some(Name::new(name)),
            parent: parent.map(|p| p.0),
            transform,
            cloth: Some(Snapshot::new(settings)),
            material: Some(self.materials.add(super::fit::fabric())),
            ..default()
        };
        let existing = parent.into_iter().collect();
        let e = history::spawn_snapshot(&mut self.commands, &snapshot, &mut default(), &existing);
        for (entity, ..) in &self.selection {
            self.commands.entity(entity).remove::<Selected>();
        }
        self.commands.entity(e).insert(self.counter.next());
        history.record(Transaction::new(
            format!("Create {name}"),
            vec![Change::Create(vec![snapshot])],
        ));
    }

    fn edit(&mut self, ui: &mut egui::Ui, history: &mut History, entity: Entity, id: ObjectId) {
        let Ok((mut cloth, mesh)) = self.live.get_mut(entity) else {
            return;
        };
        let s = cloth.settings;
        let (key, original, draft) = self.draft.get_or_insert((id, s, s));
        if *key != id || *original != s {
            *key = id;
            *original = s;
            *draft = s;
        }
        let mut action = None;
        if *draft != s {
            ui.weak("Apply changes to rebuild the cloth before starting.");
        }
        ui.horizontal_wrapped(|ui| {
            if cloth.running {
                if ui.button("Pause").clicked() {
                    cloth.running = false;
                }
            } else if ui
                .add_enabled(*draft == s, egui::Button::new("Start"))
                .clicked()
            {
                cloth.start();
            }
            if ui.button("Reset").clicked() {
                action = Some(("Reset cloth", State::Live(Snapshot::new(s))));
            }
            if ui
                .button("Freeze shape")
                .on_hover_text("Freeze this shape. Undo to edit the cloth again.")
                .clicked()
            {
                action = Some(("Freeze cloth", State::Baked(mesh.0.clone())));
            }
        });
        ui.weak(if cloth.running {
            "Simulating"
        } else if cloth.quiet_steps >= solver::REST_STEPS {
            "At rest"
        } else {
            "Paused"
        });
        fields(ui, draft);
        let label = |id: ObjectId, name: Option<&Name>| {
            format!("{} #{}", name.map_or("Object", Name::as_str), id.0)
        };
        let selected = draft.support.map_or_else(
            || "Ground only".to_string(),
            |id| {
                self.bounds
                    .iter()
                    .find(|(key, ..)| **key == id)
                    .map_or_else(
                        || "Missing support".to_string(),
                        |(_, _, _, n)| label(id, n),
                    )
            },
        );
        egui::ComboBox::from_label("Support")
            .width(145.)
            .selected_text(selected)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut draft.support, None, "Ground only");
                for (key, _, _, name) in &self.bounds {
                    ui.selectable_value(&mut draft.support, Some(*key), label(*key, name));
                }
            });
        if draft.support.is_some() {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut draft.shape, Shape::Box, "Box / slab");
                ui.selectable_value(&mut draft.shape, Shape::Sphere, "Sphere");
            });
        }
        if *draft != s {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Apply and reset").clicked() {
                    action = Some(("Edit cloth", State::Live(Snapshot::new(*draft))));
                }
                if ui.button("Discard").clicked() {
                    *draft = s;
                }
            });
        }
        if let Some((label, after)) = action {
            let before = State::Live(cloth.snapshot());
            after.apply(&mut self.commands, entity);
            history.record(Transaction::new(
                label,
                vec![Change::Cloth { id, before, after }],
            ));
            *self.draft = None;
        }
    }
}

fn fields(ui: &mut egui::Ui, s: &mut Settings) {
    egui::Grid::new("cloth_grid").num_columns(2).show(ui, |ui| {
        ui.label(if s.curtain {
            "Width × drop (m)"
        } else {
            "Width × depth (m)"
        });
        ui.horizontal(|ui| {
            ui.add(
                egui::DragValue::new(&mut s.size.x)
                    .speed(0.01)
                    .range(0.2..=20.),
            );
            ui.add(
                egui::DragValue::new(&mut s.size.y)
                    .speed(0.01)
                    .range(0.2..=20.),
            );
        });
        ui.end_row();
        ui.label("Grid cells");
        ui.horizontal(|ui| {
            ui.add(egui::DragValue::new(&mut s.cells.x).range(4..=48));
            ui.add(egui::DragValue::new(&mut s.cells.y).range(4..=48));
        });
        ui.end_row();
        for (label, value, range) in [
            ("Weight (kg/m²)", &mut s.mass, 0.02..=5.),
            ("Gravity (m/s²)", &mut s.gravity, 0.0..=30.),
            ("Damping (/s)", &mut s.damping, 0.0..=20.),
            ("Stretch", &mut s.stretch, 0.05..=1.),
            ("Bend", &mut s.bend, 0.0..=1.),
            ("Wind (N/m²)", &mut s.pressure, 0.0..=30.),
            ("Ground (m)", &mut s.ground, -1000.0..=1000.),
        ] {
            ui.label(label);
            ui.add(egui::DragValue::new(value).speed(0.01).range(range));
            ui.end_row();
        }
    });
    ui.label("Wind direction · world X, Y, Z");
    ui.horizontal(|ui| {
        for k in 0..3 {
            ui.add(
                egui::DragValue::new(&mut s.wind[k])
                    .range(-1.0..=1.)
                    .speed(0.01),
            );
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Pins");
        for (mode, label) in [
            (Pins::Top, "Top row"),
            (Pins::Ends, "Top ends"),
            (Pins::Corners, "Corners"),
            (Pins::None, "Free"),
        ] {
            ui.selectable_value(&mut s.pins, mode, label);
        }
    });
}
