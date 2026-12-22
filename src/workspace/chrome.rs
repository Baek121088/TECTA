//! Shared geometry and monochrome controls for the blurred workspace panels.

use std::sync::Arc;

use bevy_egui::egui::{
    self, Atom, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, RichText,
    Shadow, Stroke, TextStyle, pos2, vec2,
};

use super::icons::{self, Icon};
use crate::glass::{GlassKind, GlassSurfaces};

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(
        ((r as u16 * a as u16 + 127) / 255) as u8,
        ((g as u16 * a as u16 + 127) / 255) as u8,
        ((b as u16 * a as u16 + 127) / 255) as u8,
        a,
    )
}

/// Primary crisp white text over dark obsidian glass.
pub(super) const TEXT: Color32 = Color32::from_rgb(245, 245, 245);
/// Secondary neutral silver metadata & labels.
pub(super) const MUTED: Color32 = Color32::from_rgb(180, 180, 180);
/// Ink for selected controls.
pub(super) const ON_ACCENT: Color32 = Color32::from_gray(30);
/// Pure monochrome white accent (active indicators, sliders, highlights).
pub(super) const ACCENT: Color32 = Color32::from_rgb(255, 255, 255);
/// Luminous pure-white highlight for icons and status indicators on black glass.
pub(super) const ACCENT_BRIGHT: Color32 = Color32::from_rgb(255, 255, 255);
/// Crisp inverted pure-white fill for selected buttons, active tabs and primary actions.
pub(super) const ACCENT_FILL: Color32 = Color32::from_gray(238);
/// Crisp white border for active controls.
pub(super) const ACCENT_RIM: Color32 = Color32::from_rgb(255, 255, 255);

/// Frosted pill fill for interactive buttons and drag fields inside glass sheets.
pub(super) const GLASS_CONTROL: Color32 = rgba(255, 255, 255, 18);
/// Hovered control lift.
pub(super) const RAISED: Color32 = rgba(255, 255, 255, 36);
/// Pressed / open control state.
const PRESSED: Color32 = rgba(255, 255, 255, 54);
/// Recessed well for text fields, drag values and segmented tracks.
pub(super) const FIELD_FILL: Color32 = rgba(16, 16, 16, 138);
/// Delicate translucent hairline divider inside glass panels.
pub(super) const RULE: Color32 = rgba(255, 255, 255, 30);
/// Subtle specular rim stroke for inner cards & popups.
pub(super) const RIM: Color32 = rgba(255, 255, 255, 44);
/// Solid smoked obsidian backdrop for dynamic egui popups, menus and tooltips.
pub(super) const POPUP_FILL: Color32 = Color32::from_rgb(32, 32, 32);
/// Fully opaque fill shared by every panel, bar, floating window and readout.
/// The scene and neighbouring panels' text must never read through a panel.
pub(crate) const PANEL_FILL: Color32 = Color32::from_rgb(26, 26, 26);
/// Subtle inner card fill for grouped sections inside the inspector sheet.
pub(super) const WELL_FILL: Color32 = rgba(255, 255, 255, 14);

/// Monochrome axis luminance gradation matching the 3D transform gizmo (X white, Y silver, Z slate).
pub(super) const AXIS_COLORS: [Color32; 3] = [
    Color32::from_rgb(245, 245, 245),
    Color32::from_rgb(180, 180, 180),
    Color32::from_rgb(122, 122, 122),
];

pub(super) const FIELD: [f32; 2] = [124.0, 25.0];
pub(super) const MARGIN: f32 = 14.0;
/// Logical points. Inset controls and their surrounding panel share a centre of curvature.
pub(crate) const CONTROL_RADIUS: u8 = 6;
pub(super) const DOCK_PADDING: i8 = 6;
pub(super) const TOOL_SIZE: f32 = 38.0;
pub(crate) const PANEL_RADIUS: u8 = CONTROL_RADIUS + DOCK_PADDING as u8;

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
        (TextStyle::Heading, FontId::proportional(14.5)),
        (TextStyle::Body, FontId::proportional(12.5)),
        (TextStyle::Button, FontId::proportional(12.5)),
        (TextStyle::Small, FontId::proportional(11.0)),
        (TextStyle::Monospace, FontId::monospace(11.5)),
    ] {
        style.text_styles.insert(text_style, font);
    }
    let s = &mut style.spacing;
    s.button_padding = vec2(9.0, 4.5);
    s.interact_size = vec2(36.0, 24.0);
    s.item_spacing = vec2(6.0, 5.0);
    s.indent = 14.0;
    s.menu_margin = egui::Margin::same(7);
    s.window_margin = egui::Margin::same(14);
    s.combo_width = 104.0;
    s.scroll.bar_width = 4.0;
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
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(115),
    };
    v.popup_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(120),
    };
    v.extreme_bg_color = FIELD_FILL;
    v.text_edit_bg_color = Some(FIELD_FILL);
    v.faint_bg_color = WELL_FILL;
    v.code_bg_color = FIELD_FILL;
    v.weak_text_color = Some(MUTED);
    v.selection.bg_fill = rgba(255, 255, 255, 52);
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.hyperlink_color = ACCENT_BRIGHT;
    v.text_cursor.stroke = Stroke::new(1.5, ACCENT_BRIGHT);
    v.warn_fg_color = Color32::from_rgb(215, 215, 215);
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
            rgba(255, 255, 255, 38),
            TEXT,
        ),
        (&mut v.widgets.hovered, RAISED, RAISED, RIM, Color32::WHITE),
        // egui also uses the active foreground for strong labels on the panel.
        // Selected buttons set their own light background and dark ink.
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
            // Below the contextual tool capsule at the top of the canvas.
            window = window.current_pos(pos2(x, safe.top() + 56.0));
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

/// Area id, and so layer, of the inspector sheet. Docked content draws on it.
pub(crate) const INSPECTOR_ID: &str = "inspector_sheet";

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
        Color32::from_rgba_unmultiplied(12, 12, 12, if state.hovered { 120 } else { 175 }),
    );
    let border = if state.selected {
        Stroke::new(2.0, Color32::WHITE)
    } else {
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 28))
    };
    painter.rect_stroke(picture, CONTROL_RADIUS, border, egui::StrokeKind::Inside);
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_owned(),
        egui::FontId::proportional(11.5),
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

/// Subtle translucent card well for grouping related inspector properties.
pub(super) fn card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(WELL_FILL)
        .stroke(Stroke::new(1.0, rgba(255, 255, 255, 32)))
        .corner_radius(CornerRadius::same(PANEL_RADIUS))
        .inner_margin(egui::Margin::symmetric(11, 9))
        .show(ui, add_contents);
}

/// A panel's heading with trailing metadata/controls.
pub(super) fn pane_heading(ui: &mut egui::Ui, name: &str, trailing: impl FnOnce(&mut egui::Ui)) {
    let height = 28.0;
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_height(height);
            ui.label(RichText::new(name).size(13.5).color(TEXT).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), trailing);
        },
    );
    ui.add_space(4.0);
}

/// Segmented tabs on a recessed track.
pub(super) fn tab_strip<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    current: &mut T,
    tabs: &[(T, Icon, &str)],
) {
    let height = 34.0;
    let total_w = ui.available_width();
    let (track_rect, _) = ui.allocate_exact_size(vec2(total_w, height), egui::Sense::hover());
    let painter = ui.painter();
    let pad = 3.0;
    let track_r = f32::from(CONTROL_RADIUS) + pad;
    painter.rect_filled(track_rect, track_r, FIELD_FILL);
    painter.rect_stroke(
        track_rect,
        track_r,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 20)),
        egui::StrokeKind::Inside,
    );

    let inner = track_rect.shrink(pad);
    let count = tabs.len().max(1) as f32;
    let tab_w = inner.width() / count;

    for (idx, &(tab, icon, name)) in tabs.iter().enumerate() {
        let open = *current == tab;
        let rect = egui::Rect::from_min_size(
            pos2(inner.left() + idx as f32 * tab_w, inner.top()),
            vec2(tab_w, inner.height()),
        );
        let response = ui.interact(rect, ui.id().with(("tab", idx)), egui::Sense::click());
        response
            .widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, open, name));
        let thumb_r = CONTROL_RADIUS;
        if open {
            // Crisp inverted white pill thumb.
            painter.rect_filled(rect, thumb_r, ACCENT_FILL);
            painter.rect_stroke(
                rect,
                thumb_r,
                Stroke::new(1.0, ACCENT_RIM),
                egui::StrokeKind::Inside,
            );
        } else if response.hovered() {
            painter.rect_filled(
                rect,
                thumb_r,
                Color32::from_rgba_unmultiplied(255, 255, 255, 18),
            );
        }
        let color = if open {
            ON_ACCENT
        } else if response.hovered() {
            TEXT
        } else {
            MUTED
        };
        let galley = painter.layout_no_wrap(name.to_owned(), FontId::proportional(12.0), color);
        let content_w = 14.0 + 5.0 + galley.size().x;
        let start_x = rect.center().x - content_w * 0.5;
        let glyph =
            egui::Rect::from_min_size(pos2(start_x, rect.center().y - 7.0), vec2(14.0, 14.0));
        icons::paint(painter, glyph, icon, color);
        painter.galley(
            pos2(glyph.right() + 5.0, rect.center().y - galley.size().y * 0.5),
            galley,
            color,
        );
        if response.clicked() {
            *current = tab;
        }
    }
    ui.add_space(8.0);
}

/// A full-width subtle translucent hairline.
pub(super) fn rule(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, (1.0, color));
}

/// Inspector group heading.
pub(super) fn section(ui: &mut egui::Ui, name: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(name).size(12.5).color(TEXT).strong());
    ui.add_space(4.0);
}

pub(crate) fn properties(id: &'static str) -> egui::Grid {
    egui::Grid::new(id)
        .num_columns(2)
        .min_col_width(94.0)
        .spacing([8.0, 5.0])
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

/// Icon colour for a control's state (jet-black on inverted white pills).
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

const TOOL_GLYPH: f32 = 17.0;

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

/// An [`icon_button`] whose label is cut short past `max_width`.
pub(super) fn icon_button_clipped(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    selected: bool,
    max_width: f32,
) -> egui::Response {
    ui.scope(|ui| {
        ui.set_max_width(max_width);
        let glyph = Atom::custom("tool_icon".into(), egui::Vec2::splat(TOOL_GLYPH));
        let text = RichText::new(label).color(if selected { ON_ACCENT } else { TEXT });
        let button = egui::Button::new((glyph, text)).truncate();
        paint_icon_button(ui, button, icon, selected)
    })
    .inner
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
        .min_size(vec2(28.0, 28.0));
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

/// A frosted toolbar menu trigger with an inline downward chevron.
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
    .min_size(vec2(min_width, 28.0));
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

/// Keep the accessible name on the button, with its description in the tooltip.
pub(super) fn tool_button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    active: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::Vec2::splat(TOOL_SIZE), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), active, label)
    });
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, CONTROL_RADIUS, ACCENT_FILL);
    } else if response.hovered() || response.has_focus() {
        painter.rect_filled(rect, CONTROL_RADIUS, RAISED);
    }
    icons::paint(
        painter,
        icons_rect(rect, 21.0),
        icon,
        ink(ui, &response, active),
    );
    response
}

fn icons_rect(rect: egui::Rect, size: f32) -> egui::Rect {
    egui::Rect::from_center_size(rect.center(), vec2(size, size))
}

/// A muted icon beside a field, such as the search pill.
pub(super) fn glyph(ui: &mut egui::Ui, icon: Icon) {
    let (rect, _) = ui.allocate_exact_size(vec2(16.0, 22.0), egui::Sense::hover());
    icons::paint(ui.painter(), icons_rect(rect, 14.0), icon, MUTED);
}

/// A delicate vertical glass hairline between groups in a horizontal capsule.
pub(super) fn divider(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(8.0, 18.0), egui::Sense::hover());
    ui.painter().vline(r.center().x, r.y_range(), (1.0, RULE));
}

/// Compact pill count badge (e.g., object count in the Outliner header).
pub(super) fn badge(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(GLASS_CONTROL)
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(255, 255, 255, 24),
        ))
        .corner_radius(CornerRadius::same(CONTROL_RADIUS))
        .inner_margin(egui::Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).color(MUTED));
        });
}

pub(super) fn object_row(
    ui: &mut egui::Ui,
    name: &str,
    selected: bool,
    wall: bool,
    surface: Option<&crate::surfaces::Surface>,
) -> egui::Response {
    let glyph = Atom::custom("object_icon".into(), vec2(14.0, 14.0));
    let text = RichText::new(name).color(if selected { ON_ACCENT } else { TEXT });
    let mut button = egui::Button::new((glyph, text, Atom::grow()))
        .truncate()
        .frame_when_inactive(selected)
        .min_size(vec2(ui.available_width(), 24.0))
        .selected(selected);
    if selected {
        button = button
            .fill(ACCENT_FILL)
            .stroke(Stroke::new(1.0, ACCENT_RIM));
    }
    let button = button.atom_ui(ui);
    let Some((_, rect)) = button.custom_rects().next() else {
        return button.response;
    };
    let icon = match surface {
        Some(s) if s.roof => Icon::Roof,
        Some(s) if s.ceiling => Icon::Ceiling,
        Some(_) => Icon::Floor,
        None if wall => Icon::WallObject,
        None => Icon::Object,
    };
    icons::paint(
        ui.painter(),
        rect,
        icon,
        if selected { ON_ACCENT } else { MUTED },
    );
    button.response
}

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

/// Luminous TECTA wordmark in clean letter-spaced type. It is also the
/// project menu button: it lifts on hover and while the menu is open.
pub(super) fn brand(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    let text = RichText::new("TECTA")
        .size(12.5)
        .extra_letter_spacing(2.2)
        .color(Color32::WHITE)
        .strong();
    let button = egui::Button::new(text).frame_when_inactive(false);
    let (response, _) = egui::containers::menu::MenuButton::from_button(button).ui(ui, contents);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A row with a name on the left and its keys on the right. Returns whether
/// it was clicked.
pub(super) fn key_row(ui: &mut egui::Ui, name: &str, keys: &str, active: bool) -> bool {
    let size = vec2(ui.available_width(), 24.0);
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
        egui::FontId::monospace(11.0),
        if lit { Color32::WHITE } else { TEXT },
    );
    let chip = egui::Rect::from_min_size(
        pos2(rect.right() - keys.size().x - 16.0, rect.center().y - 9.0),
        vec2(keys.size().x + 12.0, 18.0),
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
            egui::FontId::proportional(13.0),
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

/// Compact shading controls for the top-center blur capsule.
pub(super) fn shading(ui: &mut egui::Ui, settings: &mut crate::rendering::DisplaySettings) {
    if ui
        .add_enabled_ui(settings.random, |ui| {
            icon_button(ui, Icon::Shuffle, None, false)
        })
        .inner
        .on_hover_text("Reassign viewport colours")
        .on_disabled_hover_text("Reassign viewport colours (Random only)")
        .clicked()
    {
        settings.seed = settings.seed.wrapping_add(1);
    }

    if icon_button(ui, Icon::Random, Some("Random"), settings.random)
        .on_hover_text("Solid colour per object")
        .clicked()
    {
        settings.random = true;
    }
    if icon_button(ui, Icon::Material, Some("Material"), !settings.random)
        .on_hover_text("Original materials")
        .clicked()
    {
        settings.random = false;
    }

    divider(ui);
    if icon_button(ui, Icon::Shadows, Some("Shadows"), settings.shadows)
        .on_hover_text("Cast shadows")
        .clicked()
    {
        settings.shadows = !settings.shadows;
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
