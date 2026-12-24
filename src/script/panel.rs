//! The "Python script" window.

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::text::{LayoutJob, TextFormat};
use bevy_egui::egui::{self, Color32, Id, Key, Modifiers, RichText, TextStyle};

use super::editor::{Pending, script_path};
use super::{Scripts, process};
use crate::glass::{GlassKind, GlassSurfaces};
use crate::workspace::chrome;

const TITLE: &str = "Python script";
const WIDTH: f32 = 580.0;
const ERROR: Color32 = Color32::from_rgb(255, 138, 128);
const ERROR_LINE: Color32 = Color32::from_rgb(92, 34, 30);
const WARNING: Color32 = Color32::from_rgb(240, 190, 90);
const MUTED: Color32 = Color32::from_rgb(180, 180, 180);
/// Room left of the text for line numbers.
const GUTTER: i8 = 40;
const HINT: &str = "import tecta\n\ntecta.wall.create(start=[0, 0], end=[6, 0])";

pub(super) fn path_id() -> Id {
    Id::new("tecta_script_path")
}

/// The text field; another one for each text loaded into it.
pub(super) fn code_id(generation: u64) -> Id {
    Id::new(("tecta_script_code", generation))
}

pub(crate) fn script_panel(
    mut contexts: EguiContexts,
    mut scripts: ResMut<Scripts>,
    capture: Res<crate::look::Capture>,
    mut glass: ResMut<GlassSurfaces>,
) {
    // At start the window waits for "Project files", which may open with an
    // autosave to recover, so as to be placed beside it rather than under it.
    let settled = contexts
        .ctx_mut()
        .is_ok_and(|ctx| ctx.cumulative_pass_nr() > 3);
    if capture.hiding() || !scripts.open || !settled {
        return;
    }
    let Ok(ctx) = contexts.ctx_mut() else { return };
    let scripts = &mut *scripts;
    let code_id = code_id(scripts.editor.generation);
    keys(ctx, scripts, code_id);
    let mut open = true;
    // Never closed to make room for another window: it holds the text and,
    // while a script runs, the Stop button.
    let frame = chrome::safe_window(ctx, TITLE, WIDTH, false)
        .open(&mut open)
        .default_width(WIDTH)
        .frame(chrome::glass_window_frame())
        .show(ctx, |ui| {
            toolbar(ui, scripts);
            code(ui, scripts, code_id);
            confirm(ui, scripts);
            status(ui, scripts);
            output(ui, scripts);
        });
    scripts.open = open;
    if let Some(frame) = frame {
        glass.push_logical(
            frame.response.rect,
            f32::from(chrome::PANEL_RADIUS),
            GlassKind::Sheet,
            ctx.pixels_per_point(),
        );
    }
}

/// F5 runs, Shift+F5 stops; Ctrl+S in the editor saves the script rather
/// than the project; Tab types four spaces.
fn keys(ctx: &egui::Context, scripts: &mut Scripts, code_id: Id) {
    let (in_code, in_path) = ctx.memory(|m| (m.has_focus(code_id), m.has_focus(path_id())));
    let (stop, run, save) = ctx.input_mut(|i| {
        let stop = i.consume_key(Modifiers::SHIFT, Key::F5);
        let run = i.consume_key(Modifiers::NONE, Key::F5)
            || (in_code && i.consume_key(Modifiers::COMMAND, Key::Enter));
        let save = (in_code || in_path) && i.consume_key(Modifiers::COMMAND, Key::S);
        if in_code {
            for event in &mut i.events {
                if matches!(
                    event,
                    egui::Event::Key { key: Key::Tab, pressed: true, modifiers, .. }
                        if modifiers.is_none()
                ) {
                    *event = egui::Event::Text("    ".into());
                }
            }
        }
        (stop, run, save)
    });
    if stop {
        scripts.stop_requested = true;
    } else if run {
        scripts.run_requested = true;
    }
    if save {
        save_current(scripts);
    }
}

fn save_current(scripts: &mut Scripts) {
    let path = match &scripts.editor.path {
        Some(path) => Ok(path.clone()),
        None => script_path(&scripts.path),
    };
    let result = path.and_then(|path| scripts.editor.save(path));
    scripts.say(result);
    scripts.keep_draft();
}

fn toolbar(ui: &mut egui::Ui, scripts: &mut Scripts) {
    let running = scripts.running();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!running, egui::Button::new("▶ Run").shortcut_text("F5"))
            .clicked()
        {
            scripts.run_requested = true;
        }
        if ui
            .add_enabled(
                running,
                egui::Button::new("■ Stop").shortcut_text("Shift+F5"),
            )
            .clicked()
        {
            scripts.stop_requested = true;
        }
        ui.separator();
        let generation = scripts.editor.generation;
        if ui.button("New").clicked() {
            scripts.editor.new_script();
            let done = scripts.editor.confirm.is_none();
            scripts.say(Ok(done.then(|| "New script".into())));
        }
        if ui.button("Open").clicked() {
            let result = script_path(&scripts.path).and_then(|path| scripts.editor.open(path));
            scripts.say(result);
        }
        if ui.button("Save").clicked() {
            save_current(scripts);
        }
        if ui.button("Save as").clicked() {
            let result = script_path(&scripts.path).and_then(|path| scripts.editor.save(path));
            scripts.say(result);
            scripts.keep_draft();
        }
        if generation != scripts.editor.generation {
            scripts.touched();
        }
    });
    ui.add(
        egui::TextEdit::singleline(&mut scripts.path)
            .margin(egui::Margin::symmetric(8, 5))
            .id(path_id())
            .desired_width(f32::INFINITY)
            .hint_text("Path to a .py file, for Open and Save as"),
    );
    ui.horizontal(|ui| {
        ui.strong(scripts.editor.name());
        if scripts.editor.unsaved() {
            ui.label(RichText::new("• unsaved").color(ERROR));
        }
    });
    ui.label(
        RichText::new("Scripts run with your own Windows permissions: run only scripts you trust.")
            .size(12.5)
            .color(MUTED),
    );
}

fn code(ui: &mut egui::Ui, scripts: &mut Scripts, id: Id) {
    let font = TextStyle::Monospace.resolve(ui.style());
    let error_line = scripts.error_line;
    let color = ui.visuals().text_color();
    let text_font = font.clone();
    let mut layouter = move |ui: &egui::Ui, text: &dyn egui::TextBuffer, _wrap: f32| {
        // One row per line, so numbers and the error line match.
        let mut job = LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        job.keep_trailing_whitespace = true;
        for (i, line) in text.as_str().split_inclusive('\n').enumerate() {
            let mut format = TextFormat::simple(text_font.clone(), color);
            if error_line == Some(i + 1) {
                format.background = ERROR_LINE;
            }
            job.append(line, 0.0, format);
        }
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let width = ui.available_width();
    let changed = egui::ScrollArea::both()
        .id_salt("tecta_script_scroll")
        .max_height(300.0)
        .min_scrolled_height(300.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let out = egui::TextEdit::multiline(&mut scripts.editor.text)
                .id(id)
                .code_editor()
                .margin(egui::Margin {
                    left: GUTTER,
                    right: 6,
                    top: 4,
                    bottom: 4,
                })
                .desired_width(width)
                .desired_rows(19)
                .hint_text(HINT)
                .layouter(&mut layouter)
                .show(ui);
            let painter = ui.painter();
            let lines = scripts.editor.text.split('\n').count();
            for (i, row) in out.galley.rows.iter().take(lines).enumerate() {
                let y = out.galley_pos.y + row.pos.y;
                painter.text(
                    egui::pos2(out.galley_pos.x - 8.0, y),
                    egui::Align2::RIGHT_TOP,
                    i + 1,
                    font.clone(),
                    if error_line == Some(i + 1) {
                        ERROR
                    } else {
                        MUTED.gamma_multiply(0.6)
                    },
                );
            }
            out.response.changed()
        })
        .inner;
    if changed {
        scripts.touched();
    }
}

fn confirm(ui: &mut egui::Ui, scripts: &mut Scripts) {
    let Some(pending) = scripts.editor.confirm.clone() else {
        return;
    };
    let (question, yes) = match &pending {
        Pending::New => (
            "Drop the unsaved changes and start a new script?".into(),
            "Discard changes",
        ),
        Pending::Open(path) => (
            format!("Drop the unsaved changes and open {}?", path.display()),
            "Discard changes",
        ),
        Pending::Replace(path) => (
            format!("{} exists. Replace it?", path.display()),
            "Replace file",
        ),
        Pending::Overwrite(path) => (
            format!(
                "{} was changed outside this editor. Replace it?",
                path.display()
            ),
            "Replace file",
        ),
    };
    ui.label(RichText::new(question).strong());
    ui.horizontal(|ui| {
        if ui.button(yes).clicked() {
            let generation = scripts.editor.generation;
            let result = scripts.editor.agree().map(Some);
            scripts.say(result);
            if generation != scripts.editor.generation {
                scripts.touched();
            }
            scripts.keep_draft();
        }
        if ui.button("Cancel").clicked() {
            scripts.editor.confirm = None;
        }
    });
}

fn status(ui: &mut egui::Ui, scripts: &Scripts) {
    if scripts.running() {
        ui.label(
            RichText::new(
                "Scene edits you make now, by hand too, are undone if the script fails \
                 or is stopped. Redo brings them back.",
            )
            .color(WARNING),
        );
    }
    if scripts.status.text.is_empty() {
        return;
    }
    let text = RichText::new(&scripts.status.text);
    ui.label(if scripts.status.error {
        text.color(ERROR)
    } else {
        text
    });
}

fn output(ui: &mut egui::Ui, scripts: &Scripts) {
    ui.separator();
    let mut output = process::lock(&scripts.output);
    ui.horizontal(|ui| {
        ui.strong("Output");
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(output.text());
        }
        if ui.button("Clear").clicked() {
            output.clear();
        }
        if output.dropped > 0 {
            ui.label(
                RichText::new(format!("{} earlier lines dropped", output.dropped)).color(MUTED),
            );
        }
    });
    let height = ui.text_style_height(&TextStyle::Monospace);
    egui::ScrollArea::both()
        .id_salt("tecta_script_output")
        .max_height(120.0)
        .min_scrolled_height(120.0)
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show_rows(ui, height, output.lines.len(), |ui, rows| {
            for line in output.lines.range(rows) {
                let mut text = RichText::new(&line.text).monospace();
                if line.error {
                    text = text.color(ERROR);
                }
                ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend));
            }
        });
}
