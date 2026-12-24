//! Theme and shared controls of the workspace panels: dark, flat and grey, with
//! one blue for the tool in hand, the selection and ticks.

use std::sync::Arc;

use bevy_egui::egui::{
    self, Atom, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, RichText,
    Shadow, Stroke, TextStyle, pos2, vec2,
};

use super::icons::{self, Icon};
use crate::glass::{GlassKind, GlassSurfaces};

/// Text on panels.
pub(crate) const TEXT: Color32 = Color32::from_gray(242);
/// Names of fields and other quiet but often read text.
pub(crate) const LABEL: Color32 = Color32::from_gray(208);
/// Notes and what is switched off.
pub(crate) const MUTED: Color32 = Color32::from_gray(184);
/// Ink on selected controls.
pub(crate) const ON_ACCENT: Color32 = Color32::WHITE;
/// Lines and marks that point something out in the viewport.
pub(super) const ACCENT: Color32 = Color32::WHITE;
pub(super) const ACCENT_BRIGHT: Color32 = Color32::WHITE;
/// Selected controls, open tabs and primary buttons.
pub(crate) const ACCENT_FILL: Color32 = Color32::from_gray(72);
pub(crate) const ACCENT_RIM: Color32 = Color32::from_gray(96);
/// The one colour of the interface: the tool in hand, the selected object and
/// what is ticked. Nothing else.
pub(crate) const ACTIVE_FILL: Color32 = Color32::from_rgb(42, 114, 196);
/// Frame of the chosen library picture.
pub(super) const ACTIVE_LINE: Color32 = Color32::from_rgb(90, 162, 240);

/// Fill of quiet buttons and badges.
pub(super) const GLASS_CONTROL: Color32 = Color32::from_gray(40);
/// Hovered control.
pub(super) const RAISED: Color32 = Color32::from_gray(50);
/// Pressed or open control.
const PRESSED: Color32 = Color32::from_gray(62);
/// Fields for text and numbers.
pub(super) const FIELD_FILL: Color32 = Color32::from_gray(17);
/// Hairline between groups.
pub(super) const RULE: Color32 = Color32::from_gray(56);
/// Outline of buttons, fields and floating windows.
pub(super) const RIM: Color32 = Color32::from_gray(74);
/// Menus and tooltips.
pub(super) const POPUP_FILL: Color32 = Color32::from_gray(36);
/// Fully opaque fill shared by every panel, bar, floating window and readout.
/// The scene and neighbouring panels' text must never read through a panel.
pub(crate) const PANEL_FILL: Color32 = Color32::from_gray(28);

/// Axis greys matching the 3D transform gizmo (X white, Y silver, Z slate).
pub(super) const AXIS_COLORS: [Color32; 3] = [
    Color32::from_gray(245),
    Color32::from_gray(190),
    Color32::from_gray(150),
];

/// Size of a field that fills its row.
pub(crate) fn field(ui: &egui::Ui) -> [f32; 2] {
    [ui.available_width().clamp(80.0, 240.0), 28.0]
}

pub(super) const MARGIN: f32 = 14.0;
/// Logical points.
pub(crate) const CONTROL_RADIUS: u8 = 5;
pub(crate) const PANEL_RADIUS: u8 = 6;

/// Loads clean system UI fonts: Segoe UI Variable (or Segoe UI), Cascadia Mono
/// (or Consolas) for aligned numbers, and Malgun Gothic for Hangul names.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut load_first = |name: &str, files: &[&str]| {
        for file in files {
            if let Ok(bytes) = std::fs::read(format!("C:/Windows/Fonts/{file}")) {
                let mut font = FontData::from_owned(bytes);
                // Centre Segoe's visible letterforms against the neighbouring glyphs.
                if name == "tecta-ui" {
                    font.tweak.y_offset_factor = -0.07;
                }
                fonts.font_data.insert(name.to_owned(), Arc::new(font));
                return Some(name.to_owned());
            }
        }
        None
    };
    let ui = load_first("tecta-ui", &["SegUIVar.ttf", "segoeui.ttf"]);
    let mono = load_first("tecta-mono", &["CascadiaMono.ttf", "consola.ttf"]);
    let hangul = load_first("tecta-hangul", &["malgun.ttf"]);
    let families = &mut fonts.families;
    if let Some(name) = ui {
        families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, name);
    }
    if let Some(name) = mono {
        families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, name);
    }
    if let Some(name) = hangul {
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            families.entry(family).or_default().push(name.clone());
        }
    }
    ctx.set_fonts(fonts);
}

pub(super) fn apply_theme(ctx: &egui::Context) {
    install_fonts(ctx);
    let mut style = egui::Style {
        visuals: egui::Visuals::dark(),
        ..Default::default()
    };
    for (text_style, font) in [
        (TextStyle::Heading, FontId::proportional(16.0)),
        (TextStyle::Body, FontId::proportional(14.0)),
        (TextStyle::Button, FontId::proportional(14.0)),
        (TextStyle::Small, FontId::proportional(12.5)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
    ] {
        style.text_styles.insert(text_style, font);
    }
    let s = &mut style.spacing;
    s.button_padding = vec2(9.0, 4.0);
    s.interact_size = vec2(40.0, 28.0);
    s.item_spacing = vec2(6.0, 6.0);
    s.indent = 14.0;
    s.menu_margin = egui::Margin::same(7);
    s.window_margin = egui::Margin::same(14);
    s.combo_width = 104.0;
    s.scroll.bar_width = 6.0;
    s.scroll.floating_allocated_width = 8.0;
    s.scroll.bar_inner_margin = 3.0;
    s.scroll.bar_outer_margin = 2.0;

    let v = &mut style.visuals;
    v.dark_mode = true;
    v.override_text_color = None;
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = POPUP_FILL;
    v.window_stroke = Stroke::new(1.0, RIM);
    v.window_corner_radius = CornerRadius::same(PANEL_RADIUS);
    v.menu_corner_radius = CornerRadius::same(PANEL_RADIUS);
    v.window_shadow = Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: Color32::from_black_alpha(115),
    };
    v.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: Color32::from_black_alpha(120),
    };
    v.extreme_bg_color = FIELD_FILL;
    v.text_edit_bg_color = Some(FIELD_FILL);
    v.faint_bg_color = GLASS_CONTROL;
    v.code_bg_color = FIELD_FILL;
    v.weak_text_color = Some(MUTED);
    v.selection.bg_fill = ACCENT_FILL;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.hyperlink_color = ACCENT_BRIGHT;
    v.text_cursor.stroke = Stroke::new(1.5, ACCENT_BRIGHT);
    v.warn_fg_color = Color32::from_gray(215);
    v.error_fg_color = Color32::from_rgb(255, 255, 255);
    v.striped = false;
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;

    for (widgets, fill, weak_fill, border, fg) in [
        (
            &mut v.widgets.noninteractive,
            Color32::TRANSPARENT,
            Color32::TRANSPARENT,
            RULE,
            TEXT,
        ),
        (
            &mut v.widgets.inactive,
            GLASS_CONTROL,
            FIELD_FILL,
            RIM,
            TEXT,
        ),
        (&mut v.widgets.hovered, RAISED, RAISED, RIM, Color32::WHITE),
        // egui also uses the active foreground for strong labels on the panel.
        (&mut v.widgets.active, PRESSED, PRESSED, RIM, TEXT),
        (&mut v.widgets.open, PRESSED, PRESSED, RIM, Color32::WHITE),
    ] {
        widgets.bg_fill = fill;
        widgets.weak_bg_fill = weak_fill;
        widgets.bg_stroke = Stroke::new(1.0, border);
        widgets.fg_stroke = Stroke::new(1.0, fg);
        widgets.corner_radius = CornerRadius::same(CONTROL_RADIUS);
        widgets.expansion = 0.0;
    }
    ctx.set_global_style(style);
}

/// Opaque panel frame; the GPU blur pass only registers the rect for hit testing.
pub(crate) fn glass_frame(radius: u8, margin: egui::Margin) -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL_FILL)
        .stroke(Stroke::new(1.0, RIM))
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(margin)
}

/// Transparent frame for floating `egui::Window`s that register with [`GlassSurfaces`].
pub(crate) fn glass_window_frame() -> egui::Frame {
    glass_frame(PANEL_RADIUS, egui::Margin::same(14))
}

const SAFE_RECT_ID: &str = "tecta_safe_viewport";

/// Remembers the canvas area left between the docks so floating windows can
/// stay out from under the tool dock and the inspector.
pub(crate) fn publish_safe_rect(ctx: &egui::Context, safe: egui::Rect) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(SAFE_RECT_ID), safe));
}

/// A floating window kept inside the canvas between the docks that opens in a
/// free column, so it starts clear of every other floating window. `width` is
/// only used until egui has measured the window once. When no column is left,
/// the oldest `closable` window is asked to close (see [`take_evicted`]).
pub(crate) fn safe_window<'a>(
    ctx: &egui::Context,
    title: &'static str,
    width: f32,
    closable: bool,
) -> egui::Window<'a> {
    let window = egui::Window::new(title);
    let Some(safe) = ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::new(SAFE_RECT_ID)))
    else {
        return window;
    };
    let mut window = window.constrain_to(safe);
    let now = ctx.cumulative_pass_nr();
    let list_id = egui::Id::new("tecta_floating_windows");
    let mut list = ctx.data(|data| data.get_temp::<Vec<Floating>>(list_id).unwrap_or_default());
    let measured = |title| ctx.memory(|memory| memory.area_rect(egui::Id::new(title)));
    let index = list
        .iter()
        .position(|w| w.title == title)
        .unwrap_or_else(|| {
            list.push(Floating {
                title,
                closable,
                opened: 0,
                last_pass: 0,
                x: safe.left(),
                width,
            });
            list.len() - 1
        });
    if list[index].opened == 0 || list[index].last_pass + 1 < now {
        let previous = measured(title);
        let width = previous.map_or(width, |rect| rect.width());
        let mut others: Vec<(u64, &'static str, bool, egui::Rangef)> = list
            .iter()
            .filter(|w| w.title != title && w.last_pass + 1 >= now)
            .map(|w| {
                let span = measured(w.title)
                    .map_or(egui::Rangef::new(w.x, w.x + w.width), |rect| rect.x_range());
                (w.opened, w.title, w.closable, span)
            })
            .collect();
        others.sort_by_key(|other| other.0);
        let x = loop {
            let spans: Vec<egui::Rangef> = others.iter().map(|other| other.3).collect();
            let preferred = previous.map(|rect| rect.left());
            if let Some(x) = free_x(safe.x_range(), width, preferred, &spans) {
                break x;
            }
            let Some(oldest) = others.iter().position(|other| other.2) else {
                break safe.left();
            };
            let (_, evicted, ..) = others.remove(oldest);
            ctx.data_mut(|data| data.insert_temp(egui::Id::new(("tecta_evict", evicted)), true));
        };
        // A reopened window whose old place is still free stays where it was.
        if previous.is_none_or(|rect| rect.left() != x) {
            window = window.current_pos(pos2(x, safe.top()));
        }
        list[index].x = x;
        list[index].width = width;
        list[index].opened = now.max(1);
    }
    list[index].last_pass = now;
    ctx.data_mut(|data| data.insert_temp(list_id, list));
    window
}

/// True once if a newer window needed this window's space.
pub(crate) fn take_evicted(ctx: &egui::Context, title: &'static str) -> bool {
    ctx.data_mut(|data| data.remove_temp::<bool>(egui::Id::new(("tecta_evict", title))))
        .is_some()
}

#[derive(Clone)]
struct Floating {
    title: &'static str,
    closable: bool,
    opened: u64,
    last_pass: u64,
    x: f32,
    width: f32,
}

/// Left edge for a window of `width` that overlaps none of `taken`: `preferred`
/// if it is clear, otherwise the leftmost gap inside `area`.
fn free_x(
    area: egui::Rangef,
    width: f32,
    preferred: Option<f32>,
    taken: &[egui::Rangef],
) -> Option<f32> {
    let clear = |x: f32| {
        x >= area.min
            && x + width <= area.max
            && taken
                .iter()
                .all(|span| x + width <= span.min || x >= span.max)
    };
    preferred.filter(|&x| clear(x)).or_else(|| {
        std::iter::once(area.min)
            .chain(taken.iter().map(|span| span.max + MARGIN))
            .filter(|&x| clear(x))
            .min_by(f32::total_cmp)
    })
}

/// Renders a floating container and registers its exact rect with
/// the GPU blur pass on the same frame.
pub(crate) fn show_glass_area<R>(
    ctx: &egui::Context,
    glass: &mut GlassSurfaces,
    id: impl std::hash::Hash + std::fmt::Debug,
    pos: egui::Pos2,
    pivot: egui::Align2,
    margin: egui::Margin,
    kind: GlassKind,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> (egui::Rect, R) {
    let mut inner = None;
    let area = egui::Area::new(egui::Id::new(id))
        // Background layers count as canvas for egui pointer capture.
        .order(egui::Order::Middle)
        .movable(false)
        .pivot(pivot)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            glass_frame(PANEL_RADIUS, margin).show(ui, |ui| {
                inner = Some(add_contents(ui));
            });
        });
    let rect = area.response.rect;
    glass.push_logical(rect, f32::from(PANEL_RADIUS), kind, ctx.pixels_per_point());
    (rect, inner.expect("glass area closure always runs"))
}

/// Floating cursor readout (non-interactive tooltip).
pub(crate) fn readout_pill(
    ctx: &egui::Context,
    glass: &mut GlassSurfaces,
    id: &'static str,
    pos: egui::Pos2,
    text: &str,
) {
    let area = egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            glass_frame(CONTROL_RADIUS, egui::Margin::symmetric(10, 5)).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(text).monospace().color(TEXT)).extend());
            });
        });
    let rect = area.response.rect;
    glass.push_logical(
        rect,
        f32::from(CONTROL_RADIUS),
        GlassKind::Pill,
        ctx.pixels_per_point(),
    );
}

/// A readout with the sign and colour of how a preview fits.
pub(crate) fn sign_pill(
    ctx: &egui::Context,
    glass: &mut GlassSurfaces,
    id: &'static str,
    pos: egui::Pos2,
    fit: crate::ghost::Fit,
    text: &str,
) {
    let area = egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            glass_frame(CONTROL_RADIUS, egui::Margin::symmetric(10, 5)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    ui.add(egui::Label::new(
                        RichText::new(fit.sign())
                            .monospace()
                            .strong()
                            .color(fit.ink()),
                    ));
                    ui.add(egui::Label::new(RichText::new(text).monospace().color(TEXT)).extend());
                });
            });
        });
    glass.push_logical(
        area.response.rect,
        f32::from(CONTROL_RADIUS),
        GlassKind::Pill,
        ctx.pixels_per_point(),
    );
}

/// How a library tile is drawn.
pub(crate) struct Tile {
    pub selected: bool,
    pub hovered: bool,
}

/// The well and name of a library tile; the picture goes over it.
pub(crate) fn tile(
    painter: &egui::Painter,
    rect: egui::Rect,
    picture: egui::Rect,
    name: &str,
    state: Tile,
) {
    painter.rect_filled(
        picture,
        CONTROL_RADIUS,
        Color32::from_gray(if state.hovered { 44 } else { 17 }),
    );
    let border = if state.selected {
        Stroke::new(2.0, ACTIVE_LINE)
    } else {
        Stroke::new(1.0, RULE)
    };
    painter.rect_stroke(picture, CONTROL_RADIUS, border, egui::StrokeKind::Inside);
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_owned(),
        egui::FontId::proportional(12.5),
        if state.selected { Color32::WHITE } else { TEXT },
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 2.0);
    let galley = painter.layout_job(job);
    painter.galley(
        pos2(
            rect.center().x - galley.size().x * 0.5,
            picture.bottom() + 3.0,
        ),
        galley,
        TEXT,
    );
}

/// A number pinned to something in the viewport that can be dragged to change
/// it, centred on `at`.
pub(crate) fn handle_badge(
    ctx: &egui::Context,
    glass: &mut GlassSurfaces,
    id: impl std::hash::Hash + std::fmt::Debug,
    at: egui::Pos2,
    text: &str,
    cursor: egui::CursorIcon,
    hint: &str,
) -> egui::Response {
    let area = egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Middle)
        .movable(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .fixed_pos(at)
        .show(ctx, |ui| {
            ui.add(
                egui::Button::new((
                    egui::Atom::grow(),
                    RichText::new(text).monospace().color(TEXT),
                    egui::Atom::grow(),
                ))
                .wrap_mode(egui::TextWrapMode::Extend)
                .min_size(egui::vec2(86., 28.))
                .fill(PANEL_FILL)
                .stroke(egui::Stroke::NONE)
                .sense(egui::Sense::click_and_drag()),
            )
            .on_hover_cursor(cursor)
            .on_hover_text(hint)
        });
    glass.push_logical(
        area.response.rect,
        f32::from(CONTROL_RADIUS),
        GlassKind::Pill,
        ctx.pixels_per_point(),
    );
    area.inner
}

/// The contents of a [`section`]: nothing while it is folded.
pub(crate) fn card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    let now = ui.ctx().cumulative_pass_nr();
    let folded = ui.data(|data| data.get_temp::<(u64, bool)>(fold_id(ui)));
    if folded.is_some_and(|(pass, folded)| pass == now && folded) {
        return;
    }
    ui.scope(add_contents);
    ui.add_space(6.0);
}

/// Where a ui remembers whether its latest section is folded.
fn fold_id(ui: &egui::Ui) -> egui::Id {
    ui.id().with("section fold")
}

/// A panel's heading with trailing controls.
pub(super) fn pane_heading(ui: &mut egui::Ui, name: &str, trailing: impl FnOnce(&mut egui::Ui)) {
    let height = 34.0;
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_height(height);
            ui.label(RichText::new(name).size(15.0).color(TEXT).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), trailing);
        },
    );
}

/// Tabs across the whole of `rect`; the open one is underlined.
/// Returns the tab that was clicked.
pub(super) fn tab_strip<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    current: Option<T>,
    tabs: &[(T, &str)],
) -> Option<T> {
    let mut clicked = None;
    // Longer names get more of the strip.
    let font = FontId::proportional(14.0);
    let galleys: Vec<_> = tabs
        .iter()
        .map(|&(tab, name)| {
            let color = if current == Some(tab) {
                Color32::WHITE
            } else {
                MUTED
            };
            ui.painter()
                .layout_no_wrap(name.to_owned(), font.clone(), color)
        })
        .collect();
    let inner = rect.shrink2(vec2(6.0, 0.0));
    let text: f32 = galleys.iter().map(|galley| galley.size().x).sum();
    let pad = (inner.width() - text) / tabs.len().max(1) as f32;
    let mut left = inner.left();
    for (&(tab, name), galley) in tabs.iter().zip(galleys) {
        let open = current == Some(tab);
        let right = left + galley.size().x + pad;
        let place = egui::Rect::from_x_y_ranges(left..=right, rect.y_range());
        left = right;
        let response = ui.interact(place, ui.id().with(("tab", name)), egui::Sense::click());
        response
            .widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, open, name));
        let painter = ui.painter();
        if !open && (response.hovered() || response.has_focus()) {
            painter.rect_filled(place.shrink2(vec2(2.0, 5.0)), CONTROL_RADIUS, RAISED);
        }
        painter.galley(place.center() - galley.size() * 0.5, galley, TEXT);
        if open {
            painter.hline(place.x_range(), rect.bottom() - 1.0, (2.0, TEXT));
        }
        if response.clicked() {
            clicked = Some(tab);
        }
    }
    let painter = ui.painter();
    painter.hline(rect.x_range(), rect.top() + 0.5, (1.0, RULE));
    if current.is_none() {
        painter.hline(rect.x_range(), rect.bottom() - 0.5, (1.0, RULE));
    }
    clicked
}

/// Heading of a group of settings, under a hairline. A click folds the
/// [`card`] that follows it.
pub(crate) fn section(ui: &mut egui::Ui, name: &str) {
    ui.add_space(2.0);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 32.0), egui::Sense::click());
    let kept = ui.id().with(("folded", name));
    let mut folded = ui.data(|data| data.get_temp(kept).unwrap_or(false));
    if response.clicked() {
        folded = !folded;
        ui.data_mut(|data| data.insert_temp(kept, folded));
    }
    let now = ui.ctx().cumulative_pass_nr();
    let latest = fold_id(ui);
    ui.data_mut(|data| data.insert_temp(latest, (now, folded)));
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader, true, !folded, name)
    });
    let painter = ui.painter();
    painter.hline(ui.clip_rect().x_range(), rect.top() + 0.5, (1.0, RULE));
    icons::paint(
        painter,
        egui::Rect::from_center_size(pos2(rect.left() + 5.0, rect.center().y), vec2(13.0, 13.0)),
        if folded {
            Icon::ChevronRight
        } else {
            Icon::ChevronDown
        },
        if response.hovered() { TEXT } else { MUTED },
    );
    // egui has no bold weight: drawn twice a hair apart.
    let galley =
        painter.layout_no_wrap(name.to_owned(), FontId::proportional(14.0), Color32::WHITE);
    let at = pos2(rect.left() + 18.0, rect.center().y - galley.size().y * 0.5);
    painter.galley(at + vec2(0.4, 0.0), galley.clone(), Color32::WHITE);
    painter.galley(at, galley, Color32::WHITE);
}

/// A tick box. Ticked is one of the few things that show in colour.
pub(crate) struct Check<'a> {
    value: &'a mut bool,
    text: egui::WidgetText,
    mixed: bool,
}

impl<'a> Check<'a> {
    pub(crate) fn new(value: &'a mut bool, text: impl Into<egui::WidgetText>) -> Self {
        Self {
            value,
            text: text.into(),
            mixed: false,
        }
    }

    /// Neither on nor off, as with several objects that differ.
    pub(crate) fn mixed(mut self, mixed: bool) -> Self {
        self.mixed = mixed;
        self
    }
}

impl egui::Widget for Check<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        const BOX: f32 = 17.0;
        let Self { value, text, mixed } = self;
        let wrap = (ui.available_width() - BOX - 9.0).max(40.0);
        let galley = text.into_galley(ui, None, wrap, TextStyle::Body);
        let size = vec2(
            BOX + 9.0 + galley.size().x,
            galley.size().y.max(ui.spacing().interact_size.y),
        );
        let (rect, mut response) = ui.allocate_exact_size(size, egui::Sense::click());
        if response.clicked() {
            *value = !*value;
            response.mark_changed();
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::Checkbox,
                ui.is_enabled(),
                *value,
                galley.text(),
            )
        });
        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            let place = egui::Rect::from_min_size(
                pos2(rect.left(), rect.center().y - BOX * 0.5),
                egui::Vec2::splat(BOX),
            );
            let lit = response.hovered() || response.has_focus();
            if *value || mixed {
                painter.rect_filled(place, 4.0, ACTIVE_FILL);
            } else {
                painter.rect_filled(place, 4.0, FIELD_FILL);
            }
            if lit || !(*value || mixed) {
                let line = if lit {
                    Color32::WHITE
                } else {
                    Color32::from_gray(150)
                };
                let stroke = Stroke::new(1.5, line);
                painter.rect_stroke(place, 4.0, stroke, egui::StrokeKind::Inside);
            }
            let at = |x: f32, y: f32| place.min + vec2(x, y);
            let stroke = Stroke::new(2.0, Color32::WHITE);
            if mixed {
                painter.line_segment([at(4.5, 8.5), at(12.5, 8.5)], stroke);
            } else if *value {
                let points = vec![at(4.0, 8.8), at(7.3, 12.0), at(13.0, 5.4)];
                painter.add(egui::Shape::line(points, stroke));
            }
            painter.galley(
                pos2(place.right() + 9.0, rect.center().y - galley.size().y * 0.5),
                galley,
                TEXT,
            );
        }
        response
    }
}

pub(crate) fn checkbox(
    ui: &mut egui::Ui,
    value: &mut bool,
    text: impl Into<egui::WidgetText>,
) -> egui::Response {
    ui.add(Check::new(value, text))
}

pub(crate) fn properties(id: &'static str) -> egui::Grid {
    egui::Grid::new(id)
        .num_columns(2)
        .min_col_width(96.0)
        .spacing([8.0, 6.0])
}

#[derive(Clone, Copy)]
pub(crate) enum Scale {
    Number,
    Fine,
    Clock,
    Degrees,
    Exposure,
    FocalLength,
    Aperture,
}

fn clock_label(hours: f64) -> String {
    let minutes = (hours * 60.0).round() as u32;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn parse_clock(text: &str) -> Option<f64> {
    let text = text.trim();
    let Some((h, m)) = text.split_once(':') else {
        return text.parse().ok();
    };
    let hours = h.parse::<u32>().ok()?;
    let minutes = m.parse::<u32>().ok()?;
    (minutes < 60).then_some(hours as f64 + minutes as f64 / 60.0)
}

fn fraction(value: f32, min: f32, max: f32, log: bool) -> f32 {
    let t = if log {
        (value / min).ln() / (max / min).ln()
    } else {
        (value - min) / (max - min)
    };
    t.clamp(0.0, 1.0)
}

/// Keep egui's keyboard and drag behaviour. Only the rail is custom, so
/// the thumb can be opaque white without also turning the empty rail white.
pub(crate) fn slider(
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    scale: Scale,
) -> impl egui::Widget + '_ {
    move |ui: &mut egui::Ui| {
        let (lo, hi) = (*range.start(), *range.end());
        let log = matches!(scale, Scale::FocalLength | Scale::Aperture);
        let decimals = if matches!(scale, Scale::Fine) { 3 } else { 2 };
        const VALUE_WIDTH: f32 = 66.0;
        const GAP: f32 = 8.0;
        let width = (ui.available_width() - VALUE_WIDTH - GAP).clamp(56.0, 300.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let track = ui.painter().add(egui::Shape::Noop);
            let progress = ui.painter().add(egui::Shape::Noop);
            let response = ui
                .scope(|ui| {
                    let style = ui.style_mut();
                    style.spacing.slider_width = width;
                    style.spacing.slider_rail_height = 0.0;
                    let widgets = &mut style.visuals.widgets;
                    for (state, expansion) in [
                        (&mut widgets.inactive, -2.6),
                        (&mut widgets.hovered, -1.6),
                        (&mut widgets.active, -1.0),
                    ] {
                        state.bg_fill = Color32::WHITE;
                        state.fg_stroke = Stroke::new(1.0, Color32::from_black_alpha(125));
                        state.expansion = expansion;
                    }
                    let mut control = egui::Slider::new(value, range.clone())
                        .show_value(false)
                        .trailing_fill(false)
                        .logarithmic(log)
                        .max_decimals(decimals);
                    if matches!(scale, Scale::Clock) {
                        control = control.max_decimals(4).step_by(1.0 / 60.0);
                    }
                    ui.add(control)
                })
                .inner;

            ui.spacing_mut().interact_size.x = VALUE_WIDTH;
            ui.spacing_mut().button_padding = vec2(4.0, 3.0);
            let field = egui::DragValue::new(value)
                .range(range)
                .speed((hi - lo) / 250.0)
                .max_decimals(decimals);
            let field = match scale {
                // Do not reformat a partial minute (17:4) as 17:04 while typing.
                Scale::Clock => field
                    .update_while_editing(false)
                    .speed(1.0 / 60.0)
                    .max_decimals(4)
                    .custom_formatter(|v, _| clock_label(v))
                    .custom_parser(parse_clock),
                Scale::Degrees => field.suffix("°"),
                Scale::Exposure => field.suffix(" EV"),
                Scale::FocalLength => field.suffix(" mm"),
                Scale::Aperture => field.prefix("f/").min_decimals(1),
                _ => field.fixed_decimals(decimals),
            };
            let edit = ui.add(field);
            let r = response.rect;
            // Match egui's circular handle travel, including the end stops.
            let travel = r.x_range().shrink(r.height() / 2.5);
            let y = r.center().y;
            let x = egui::lerp(travel, fraction(*value, lo, hi, log));
            let start = if lo < 0.0 {
                travel.center()
            } else {
                travel.min
            };
            let line = |a: f32, b: f32, color| {
                egui::Shape::rect_filled(
                    egui::Rect::from_two_pos(pos2(a.min(b), y - 2.0), pos2(a.max(b), y + 2.0)),
                    2.0,
                    color,
                )
            };
            ui.painter()
                .set(track, line(travel.min, travel.max, Color32::from_gray(108)));
            if (x - start).abs() > 0.01 {
                ui.painter()
                    .set(progress, line(start, x, Color32::from_gray(225)));
            }
            if edit.has_focus() {
                edit | response
            } else {
                response | edit
            }
        })
        .inner
    }
}

/// A small slider without a number, in the look of [`slider`].
pub(crate) fn size_slider(
    ui: &mut egui::Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    name: &str,
) -> egui::Response {
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(84.0, 28.0), egui::Sense::click_and_drag());
    let travel = rect.x_range().shrink(8.0);
    if let Some(pointer) = response.interact_pointer_pos() {
        *value = egui::remap_clamp(pointer.x, travel, range.clone());
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(*value), name));
    let x = egui::remap_clamp(*value, range, travel);
    let y = rect.center().y;
    let painter = ui.painter();
    for (end, grey) in [(travel.max, 108), (x, 225)] {
        let rail = egui::Rect::from_min_max(pos2(travel.min, y - 2.0), pos2(end, y + 2.0));
        painter.rect_filled(rail, 2.0, Color32::from_gray(grey));
    }
    painter.circle_filled(pos2(x, y), 7.0, Color32::WHITE);
    response
}

/// Icon colour for a control's state.
fn ink(ui: &egui::Ui, response: &egui::Response, selected: bool) -> Color32 {
    if !ui.is_enabled() {
        MUTED.gamma_multiply(0.50)
    } else if selected {
        ON_ACCENT
    } else if response.hovered() || response.has_focus() {
        Color32::WHITE
    } else {
        TEXT
    }
}

const TOOL_GLYPH: f32 = 20.0;

/// A toolbar button: an icon, optionally followed by a label.
pub(super) fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: Option<&str>,
    selected: bool,
) -> egui::Response {
    let glyph = Atom::custom("tool_icon".into(), egui::Vec2::splat(TOOL_GLYPH));
    let button = match label {
        Some(label) => {
            let text = RichText::new(label).color(if selected { ON_ACCENT } else { TEXT });
            egui::Button::new((glyph, text))
        }
        None => egui::Button::new(glyph),
    };
    paint_icon_button(ui, button, icon, selected)
}

fn paint_icon_button(
    ui: &mut egui::Ui,
    button: egui::Button<'_>,
    icon: Icon,
    selected: bool,
) -> egui::Response {
    let mut button = button
        .selected(selected)
        .frame_when_inactive(selected)
        .min_size(vec2(32.0, 32.0));
    if selected {
        button = button
            .fill(ACCENT_FILL)
            .stroke(Stroke::new(1.0, ACCENT_RIM));
    }
    let button = button.atom_ui(ui);
    if let Some((_, rect)) = button.custom_rects().next() {
        let color = ink(ui, &button.response, selected);
        let center = pos2(rect.center().x, button.response.rect.center().y);
        icons::paint(
            ui.painter(),
            egui::Rect::from_center_size(center, rect.size()),
            icon,
            color,
        );
    }
    button.response
}

/// A toolbar menu trigger with an inline downward chevron.
pub(super) fn icon_menu<R>(
    ui: &mut egui::Ui,
    icon: Option<Icon>,
    label: &str,
    min_width: f32,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::Response {
    let glyph = Atom::custom("menu_icon".into(), egui::Vec2::splat(TOOL_GLYPH));
    let caret = Atom::custom("menu_caret".into(), vec2(8.0, 14.0));
    let button = match icon {
        Some(_) => egui::Button::new((glyph, label, Atom::grow(), caret)),
        None => egui::Button::new((label, Atom::grow(), caret)),
    }
    .frame_when_inactive(false)
    .min_size(vec2(min_width, 32.0));
    let (response, _) = egui::containers::menu::MenuButton::from_button(button).ui(ui, contents);
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    let color = if !ui.is_enabled() {
        MUTED.gamma_multiply(0.50)
    } else if open || response.hovered() || response.has_focus() {
        Color32::WHITE
    } else {
        TEXT
    };
    let pad = ui.spacing().button_padding.x;
    let rect = response.rect;
    if let Some(icon) = icon {
        let glyph = egui::Rect::from_center_size(
            pos2(rect.left() + pad + TOOL_GLYPH * 0.5, rect.center().y),
            egui::Vec2::splat(TOOL_GLYPH),
        );
        icons::paint(ui.painter(), glyph, icon, color);
    }
    let caret_x = if label.is_empty() && icon.is_none() {
        rect.center().x
    } else {
        rect.right() - pad - 4.0
    };
    icons::caret(
        ui.painter(),
        pos2(caret_x, rect.center().y),
        if open { ACCENT_BRIGHT } else { MUTED },
    );
    response
}

/// A tool in the dock: its icon over its name, or the icon alone when `named`
/// is off. The accessible name stays on the button either way.
pub(super) fn tool_button(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    icon: Icon,
    label: &str,
    named: bool,
    active: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), active, label)
    });
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, PANEL_RADIUS, ACTIVE_FILL);
    } else if response.hovered() || response.has_focus() {
        painter.rect_filled(rect, PANEL_RADIUS, RAISED);
    }
    let color = ink(ui, &response, active);
    let glyph = if named {
        rect.translate(vec2(0.0, -11.0))
    } else {
        rect
    };
    icons::paint(painter, icons_rect(glyph, 28.0), icon, color);
    if named {
        painter.text(
            pos2(rect.center().x, rect.bottom() - 15.0),
            egui::Align2::CENTER_CENTER,
            label,
            FontId::proportional(13.0),
            color,
        );
    }
    response
}

/// One of a few: joined buttons in one outline, each an icon or a word.
/// Returns the one that was clicked.
pub(super) fn segments<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    current: Option<T>,
    options: &[(T, Option<Icon>, &str, &str)],
) -> Option<T> {
    const HEIGHT: f32 = 32.0;
    let mut picked = None;
    let font = FontId::proportional(14.0);
    let widths: Vec<f32> = options
        .iter()
        .map(|(_, icon, name, _)| match icon {
            Some(_) => 36.0,
            None => {
                let galley = ui
                    .painter()
                    .layout_no_wrap((*name).to_owned(), font.clone(), TEXT);
                (galley.size().x + 20.0).round()
            }
        })
        .collect();
    let (rect, _) = ui.allocate_exact_size(vec2(widths.iter().sum(), HEIGHT), egui::Sense::hover());
    let mut left = rect.left();
    let last = options.len().saturating_sub(1);
    for (i, (&(value, icon, name, hint), width)) in options.iter().zip(widths).enumerate() {
        let place = egui::Rect::from_min_size(pos2(left, rect.top()), vec2(width, HEIGHT));
        left += width;
        let on = current == Some(value);
        let response = ui
            .interact(place, ui.id().with(("segment", name)), egui::Sense::click())
            .on_hover_text(hint);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::RadioButton, ui.is_enabled(), on, name)
        });
        let end = |outer: bool| if outer { CONTROL_RADIUS } else { 0 };
        let radius = CornerRadius {
            nw: end(i == 0),
            sw: end(i == 0),
            ne: end(i == last),
            se: end(i == last),
        };
        let painter = ui.painter();
        if on {
            painter.rect_filled(place, radius, ACCENT_FILL);
        } else if response.hovered() || response.has_focus() {
            painter.rect_filled(place, radius, RAISED);
        }
        if i > 0 {
            painter.vline(place.left(), place.y_range(), (1.0, RIM));
        }
        let color = if on || !ui.is_enabled() {
            ink(ui, &response, on)
        } else {
            LABEL
        };
        match icon {
            Some(icon) => icons::paint(painter, icons_rect(place, 19.0), icon, color),
            None => {
                painter.text(
                    place.center(),
                    egui::Align2::CENTER_CENTER,
                    name,
                    font.clone(),
                    color,
                );
            }
        }
        if response.clicked() {
            picked = Some(value);
        }
    }
    let line = Stroke::new(1.0, RIM);
    ui.painter()
        .rect_stroke(rect, CONTROL_RADIUS, line, egui::StrokeKind::Inside);
    picked
}

fn icons_rect(rect: egui::Rect, size: f32) -> egui::Rect {
    egui::Rect::from_center_size(rect.center(), vec2(size, size))
}

/// A vertical hairline between groups in a bar.
pub(super) fn divider(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(9.0, 22.0), egui::Sense::hover());
    ui.painter().vline(r.center().x, r.y_range(), (1.0, RULE));
}

/// A row of the Outliner. `open` is given for rows that hold others.
/// Returns the row, and whether its arrow was clicked.
pub(super) fn tree_row(
    ui: &mut egui::Ui,
    depth: usize,
    open: Option<bool>,
    icon: Icon,
    name: &str,
    selected: bool,
) -> (egui::Response, bool) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), TREE_ROW), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), selected, name)
    });
    let left = rect.left() + 10.0 + 18.0 * depth as f32;
    let y = rect.center().y;
    let square =
        |x: f32, size: f32| egui::Rect::from_center_size(pos2(x, y), egui::Vec2::splat(size));
    if selected {
        ui.painter().rect_filled(rect, 0.0, ACTIVE_FILL);
    } else if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 0.0, RAISED);
    }
    let ink = if selected { Color32::WHITE } else { MUTED };
    let mut toggled = false;
    if let Some(open) = open {
        let place = square(left + 6.0, 22.0);
        let arrow = ui.interact(place, response.id.with("arrow"), egui::Sense::click());
        toggled = arrow.clicked();
        let icon = if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        icons::paint(
            ui.painter(),
            square(left + 6.0, 13.0),
            icon,
            if arrow.hovered() { Color32::WHITE } else { ink },
        );
    }
    icons::paint(ui.painter(), square(left + 26.0, 18.0), icon, ink);
    let start = left + 42.0;
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_owned(),
        FontId::proportional(14.0),
        if selected { Color32::WHITE } else { TEXT },
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - 12.0 - start).max(20.0));
    let galley = ui.painter().layout_job(job);
    ui.painter()
        .galley(pos2(start, y - galley.size().y * 0.5), galley, TEXT);
    (response, toggled)
}

pub(super) const TREE_ROW: f32 = 29.0;

/// Clickable cross-section swatch for a straight cut or a round cut.
pub(super) fn profile_choice(
    ui: &mut egui::Ui,
    width: f32,
    label: &str,
    round: bool,
    selected: bool,
) -> egui::Response {
    let icon = Atom::custom("bevel_profile".into(), vec2(15.0, 17.0));
    let label_text = RichText::new(label).color(if selected { ON_ACCENT } else { TEXT });
    let mut button = egui::Button::new((icon, label_text))
        .selected(selected)
        .corner_radius(CornerRadius::same(CONTROL_RADIUS))
        .min_size(vec2(width, 36.0));
    if selected {
        button = button
            .fill(ACCENT_FILL)
            .stroke(Stroke::new(1.0, ACCENT_RIM));
    }
    let button = button.atom_ui(ui);
    let Some((_, icon_rect)) = button.custom_rects().next() else {
        return button.response;
    };
    let origin = icon_rect.min;
    let color = ink(ui, &button.response, selected);
    let stroke = Stroke::new(1.4, color);
    let mut points = vec![origin + vec2(0.0, 2.0), origin + vec2(4.0, 2.0)];
    if round {
        points.extend((1..=8).map(|i| {
            let angle = std::f32::consts::FRAC_PI_2 * i as f32 / 8.0;
            origin + vec2(4.0 + angle.sin() * 9.0, 11.0 - angle.cos() * 9.0)
        }));
    } else {
        points.push(origin + vec2(13.0, 11.0));
    }
    points.push(origin + vec2(13.0, 16.0));
    ui.painter().add(egui::Shape::line(points, stroke));
    button.response
}

/// The TECTA wordmark, which is also the project menu.
pub(super) fn brand(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    let text = RichText::new("TECTA")
        .size(15.0)
        .extra_letter_spacing(1.4)
        .color(Color32::WHITE)
        .strong();
    let caret = Atom::custom("menu_caret".into(), vec2(8.0, 14.0));
    let button = egui::Button::new((text, caret))
        .frame_when_inactive(false)
        .min_size(vec2(0.0, 32.0));
    let (response, _) = egui::containers::menu::MenuButton::from_button(button).ui(ui, contents);
    let right = response.rect.right() - ui.spacing().button_padding.x - 4.0;
    icons::caret(ui.painter(), pos2(right, response.rect.center().y), MUTED);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A row with a name on the left and its keys on the right. Returns whether
/// it was clicked.
pub(super) fn key_row(ui: &mut egui::Ui, name: &str, keys: &str, active: bool) -> bool {
    let size = vec2(ui.available_width(), 27.0);
    let sense = if active {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), name));
    let painter = ui.painter();
    let lit = active && (response.hovered() || response.has_focus());
    if lit {
        painter.rect_filled(rect, CONTROL_RADIUS, RAISED);
    }
    let keys = painter.layout_no_wrap(
        keys.to_owned(),
        egui::FontId::monospace(12.5),
        if lit { Color32::WHITE } else { TEXT },
    );
    let chip = egui::Rect::from_min_size(
        pos2(rect.right() - keys.size().x - 16.0, rect.center().y - 10.0),
        vec2(keys.size().x + 12.0, 20.0),
    );
    if !keys.is_empty() {
        painter.rect_filled(chip, CONTROL_RADIUS, FIELD_FILL);
        painter.galley(
            pos2(chip.left() + 6.0, chip.center().y - keys.size().y * 0.5),
            keys,
            TEXT,
        );
    }
    painter
        .with_clip_rect(rect.with_max_x(chip.left() - 6.0))
        .text(
            pos2(rect.left() + 6.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            name,
            egui::FontId::proportional(14.0),
            if active { TEXT } else { MUTED },
        );
    if active {
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    } else {
        false
    }
}

/// The padlock beside a sill: closed, new windows all go at this height and
/// none moves up or down; open, they go where the pointer is.
pub(crate) fn padlock(
    ui: &mut egui::Ui,
    lock: &mut crate::walls::openings::SillLock,
    sill: f32,
    words: bool,
) {
    let on = lock.0.is_some();
    let icon = if on { Icon::Locked } else { Icon::Unlocked };
    let text = match lock.0 {
        Some(at) => format!("Height kept at {at:.2} m"),
        None => "Keep this height".to_owned(),
    };
    if icon_button(ui, icon, words.then_some(&text), on)
        .on_hover_text(if on {
            "Every new window goes at this height, and dragging keeps it. Click to place freely"
        } else {
            "Windows go where the pointer is. Click to keep every new one at this height"
        })
        .clicked()
    {
        lock.0 = if on { None } else { Some(sill) };
    }
}

/// How the scene is shaded, for the header.
pub(super) fn shading(
    ui: &mut egui::Ui,
    settings: &mut crate::rendering::DisplaySettings,
    grid: &mut crate::grid::GridView,
) {
    if settings.random
        && icon_button(ui, Icon::Shuffle, None, false)
            .on_hover_text("New random colours")
            .clicked()
    {
        settings.seed = settings.seed.wrapping_add(1);
    }

    if let Some(random) = segments(
        ui,
        Some(settings.random),
        &[
            (true, None, "Random", "Solid colour per object"),
            (false, None, "Material", "Original materials"),
        ],
    ) {
        settings.random = random;
    }

    if icon_button(ui, Icon::Shadows, Some("Shadows"), settings.shadows)
        .on_hover_text("Light and shadow. Off: plain, flat colours (Shift+S)")
        .clicked()
    {
        settings.shadows = !settings.shadows;
    }
    if icon_button(ui, Icon::Grid, Some("Grid"), grid.shown)
        .on_hover_text("Construction grid (Shift+G)")
        .clicked()
    {
        grid.shown = !grid.shown;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_rows_align_at_both_inspector_widths() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let output = ctx.run_ui(Default::default(), |ui| {
            for width in [136.0, 332.0] {
                ui.scope(|ui| {
                    ui.set_width(width);
                    let mut time = 17.7;
                    let mut angle = 250.;
                    let mut strength = 1.;
                    let a = ui.add(slider(&mut time, 5.0..=21.0, Scale::Clock)).rect;
                    let b = ui.add(slider(&mut angle, 0.0..=360.0, Scale::Degrees)).rect;
                    let c = ui.add(slider(&mut strength, 0.0..=1.5, Scale::Number)).rect;
                    assert_eq!(a.x_range(), b.x_range());
                    assert_eq!(b.x_range(), c.x_range());
                    assert!((a.width() - width).abs() < 1.0, "{width} vs {a:?}");
                });
            }
        });
        output.drop_without_applying_deltas();
    }

    #[test]
    fn floating_windows_take_free_columns() {
        let area = egui::Rangef::new(100.0, 1100.0);
        let first = egui::Rangef::new(100.0, 500.0);
        assert_eq!(free_x(area, 400.0, None, &[]), Some(100.0));
        assert_eq!(free_x(area, 400.0, None, &[first]), Some(500.0 + MARGIN));
        assert_eq!(free_x(area, 400.0, Some(600.0), &[first]), Some(600.0));
        assert_eq!(free_x(area, 700.0, Some(100.0), &[first]), None);
    }

    #[test]
    fn slider_time_and_units() {
        assert_eq!(clock_label(17.7), "17:42");
        assert_eq!(clock_label(17.999), "18:00");
        assert_eq!(parse_clock("17:42"), Some(17.7));
        assert_eq!(parse_clock("17:60"), None);
        assert_eq!(parse_clock("17.5"), Some(17.5));
        assert_eq!(fraction(0.0, -1.0, 1.0, false), 0.5);
        assert!((fraction(20.0, 10.0, 40.0, true) - 0.5).abs() < 1e-6);
    }
}
