//! Where the docked panels go: the header, the tools at the bottom, the
//! library drawer, the inspector and the footer leave the canvas free, and
//! none of them ever covers another.

use bevy_egui::egui::{self, Align, Color32, Id, Layout, Rect, Stroke, UiBuilder, pos2, vec2};

use super::chrome::{self, PANEL_FILL, RULE};
use crate::glass::{GlassKind, GlassSurfaces};

pub(super) const HEADER: f32 = 52.0;
pub(super) const FOOTER: f32 = 32.0;
pub(super) const TOOLS: f32 = 82.0;
pub(super) const DRAWER: f32 = 340.0;
pub(super) const INSPECTOR: f32 = 340.0;
/// Room between the canvas edge and what floats on it.
pub(super) const INSET: f32 = 12.0;
/// The inspector makes way for the drawer rather than leave less than this.
const LEAST_CANVAS: f32 = 400.0;

/// Area ids, and so layers, of the sheets other systems draw on.
pub(crate) const INSPECTOR_ID: &str = "inspector_sheet";
pub(crate) const DRAWER_ID: &str = "drawer_sheet";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Docks {
    pub header: Rect,
    pub footer: Rect,
    pub drawer: Option<Rect>,
    pub inspector: Option<Rect>,
    pub tools: Rect,
    /// What is left for the scene.
    pub canvas: Rect,
}

/// Splits the window. `inspector` is its wanted width while it is shown.
pub(super) fn arrange(screen: Rect, inspector: Option<f32>, drawer: bool) -> Docks {
    let header = screen.with_max_y(screen.top() + HEADER);
    let footer = screen.with_min_y((screen.bottom() - FOOTER).max(header.bottom()));
    let middle = Rect::from_min_max(header.left_bottom(), footer.right_top());
    let mut free = middle;
    let drawer = drawer.then(|| {
        let edge = middle.left() + DRAWER.min(middle.width());
        free.min.x = edge;
        middle.with_max_x(edge)
    });
    let inspector = inspector
        .filter(|width| drawer.is_none() || free.width() - width >= LEAST_CANVAS)
        .map(|width| {
            let edge = (middle.right() - width).max(free.left());
            free.max.x = edge;
            middle.with_min_x(edge)
        });
    let split = (free.bottom() - TOOLS).max(free.top());
    Docks {
        header,
        footer,
        drawer,
        inspector,
        tools: free.with_min_y(split),
        canvas: free.with_max_y(split),
    }
}

/// The side of a docked panel that carries its hairline.
#[derive(Clone, Copy)]
pub(super) enum Line {
    Top,
    Bottom,
    Left,
    Right,
}

fn hairline(painter: &egui::Painter, rect: Rect, side: Line) {
    let stroke = Stroke::new(1.0, RULE);
    match side {
        Line::Top => painter.hline(rect.x_range(), rect.top() + 0.5, stroke),
        Line::Bottom => painter.hline(rect.x_range(), rect.bottom() - 0.5, stroke),
        Line::Left => painter.vline(rect.left() + 0.5, rect.y_range(), stroke),
        Line::Right => painter.vline(rect.right() - 0.5, rect.y_range(), stroke),
    };
}

/// A panel that fills exactly `rect`. The scene gets no pointer under it.
pub(super) fn sheet<R>(
    ctx: &egui::Context,
    glass: &mut GlassSurfaces,
    id: &'static str,
    rect: Rect,
    side: Line,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    glass.push_logical(rect, 0.0, GlassKind::Sheet, ctx.pixels_per_point());
    egui::Area::new(Id::new(id))
        // Background layers count as canvas for egui pointer capture.
        .order(egui::Order::Middle)
        .movable(false)
        .constrain(false)
        .fixed_pos(rect.min)
        .default_size(rect.size())
        .show(ctx, |ui| {
            ui.allocate_exact_size(rect.size(), egui::Sense::hover());
            ui.painter().rect_filled(rect, 0.0, PANEL_FILL);
            hairline(ui.painter(), rect, side);
            let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
            child.set_clip_rect(rect);
            add_contents(&mut child)
        })
        .inner
}

/// A row of controls in `rect`, `align`ed between its left (0) and right (1).
/// It is placed by the width it had last time. Returns where it went.
pub(super) fn group(
    ui: &mut egui::Ui,
    salt: &'static str,
    rect: Rect,
    align: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> Rect {
    let id = ui.id().with(salt);
    let last = ui.data(|data| data.get_temp::<f32>(id));
    let slack = (rect.width() - last.unwrap_or(0.0)).max(0.0);
    let place = rect.with_min_x((rect.left() + slack * align).round());
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(salt)
            .max_rect(place)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.spacing_mut().item_spacing.x = 4.0;
    if last.is_none() {
        child.set_invisible();
    }
    add_contents(&mut child);
    let used = child.min_rect();
    if last.is_none_or(|last| (last - used.width()).abs() > 0.5) {
        ui.data_mut(|data| data.insert_temp(id, used.width()));
        ui.ctx().request_repaint();
    }
    used
}

/// The option bars of the active tool, stacked upwards from the tools.
#[derive(Clone, Copy)]
struct Bars {
    canvas: Rect,
    used: f32,
}

fn bars_id() -> Id {
    Id::new("tecta_tool_bars")
}

/// Starts this frame's option bars on the lower edge of `canvas`. Returns the
/// height they took last time.
pub(super) fn begin_bars(ctx: &egui::Context, canvas: Rect) -> f32 {
    ctx.data_mut(|data| {
        let last = data.get_temp::<Bars>(bars_id()).map_or(0.0, |b| b.used);
        data.insert_temp(bars_id(), Bars { canvas, used: 0.0 });
        last
    })
}

/// The options of a tool, in a strip right above the tools. They are centred,
/// and wrap when they do not fit.
pub(super) fn bar(
    ctx: &egui::Context,
    glass: &mut GlassSurfaces,
    id: &'static str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let Some(mut bars) = ctx.data(|data| data.get_temp::<Bars>(bars_id())) else {
        return;
    };
    let width_id = Id::new((id, "content width"));
    let last = ctx.data(|data| data.get_temp::<f32>(width_id));
    let margin = vec2(12.0, 9.0);
    let width = bars.canvas.width();
    let inner = (width - 2.0 * margin.x).max(1.0);
    let area = egui::Area::new(Id::new(id))
        .order(egui::Order::Middle)
        .movable(false)
        .constrain(false)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(pos2(bars.canvas.left(), bars.canvas.bottom() - bars.used))
        .default_width(width)
        .show(ctx, |ui| {
            let fill = ui.painter().add(egui::Shape::Noop);
            let min = ui.max_rect().min;
            let pad = ((inner - last.unwrap_or(inner)) * 0.5).max(0.0).round();
            let mut child = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(
                min + margin + vec2(pad, 0.0),
                vec2(inner, f32::INFINITY),
            )));
            child.set_clip_rect(ui.clip_rect());
            child.spacing_mut().item_spacing = vec2(6.0, 6.0);
            // As tall as the icon buttons, so words line up with them.
            child.spacing_mut().interact_size.y = 32.0;
            add_contents(&mut child);
            let used = child.min_rect().size();
            ui.data_mut(|data| data.insert_temp(width_id, used.x));
            if last.is_none_or(|last| (last - used.x).abs() > 0.5) {
                ui.ctx().request_repaint();
            }
            let size = vec2(width, (used.y + 2.0 * margin.y).max(48.0).round());
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            ui.painter()
                .set(fill, egui::Shape::rect_filled(rect, 0.0, PANEL_FILL));
            hairline(ui.painter(), rect, Line::Top);
        });
    let rect = area.response.rect;
    glass.push_logical(rect, 0.0, GlassKind::Sheet, ctx.pixels_per_point());
    bars.used += rect.height();
    ctx.data_mut(|data| data.insert_temp(bars_id(), bars));
}

/// A ui on the layer of a sheet drawn earlier this frame, clipped to `rect`.
/// It paints over the sheet and stacks with it.
pub(crate) fn on_sheet(
    ctx: &egui::Context,
    sheet: &'static str,
    salt: &'static str,
    rect: Rect,
) -> egui::Ui {
    let mut ui = egui::Ui::new(
        ctx.clone(),
        Id::new(salt),
        UiBuilder::new()
            .layer_id(egui::LayerId::new(egui::Order::Middle, Id::new(sheet)))
            .max_rect(rect),
    );
    ui.set_clip_rect(rect);
    ui
}

fn drawer_id() -> Id {
    Id::new("tecta_drawer")
}

/// Hands this frame's drawer space to the panel that is open.
pub(super) fn lend_drawer(ctx: &egui::Context, rect: Option<Rect>) {
    ctx.data_mut(|data| data.insert_temp(drawer_id(), rect));
}

/// The contents of the open drawer. With `scroll` they scroll as a whole;
/// without, they get exactly the room there is. Returns the drawer's space.
pub(crate) fn drawer(
    ctx: &egui::Context,
    salt: &'static str,
    scroll: bool,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> Option<Rect> {
    let rect = ctx.data(|data| data.get_temp::<Option<Rect>>(drawer_id()))??;
    let mut ui = on_sheet(ctx, DRAWER_ID, salt, rect);
    if scroll {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(&mut ui, add_contents);
    } else {
        add_contents(&mut ui);
    }
    Some(rect)
}

/// Whether the Details page can hold the settings of what is selected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Details {
    #[default]
    Hidden,
    /// The inspector shows another page.
    Away,
    Open,
}

/// Settings other systems want to show on the Details page.
#[derive(Clone, Default)]
struct Slots {
    details: Details,
    /// Title, height it needs and the pass that last asked.
    wishes: Vec<(&'static str, f32, u64)>,
    granted: Vec<(&'static str, Rect)>,
}

fn slots_id() -> Id {
    Id::new("tecta_details_slots")
}

/// The panels that asked for room last frame, with the height they need.
pub(super) fn wishes(ctx: &egui::Context) -> Vec<(&'static str, f32)> {
    let now = ctx.cumulative_pass_nr();
    let slots = ctx.data(|data| data.get_temp::<Slots>(slots_id()).unwrap_or_default());
    slots
        .wishes
        .iter()
        .filter(|wish| wish.2 + 1 >= now)
        .map(|wish| (wish.0, wish.1))
        .collect()
}

pub(super) fn grant(ctx: &egui::Context, details: Details, granted: Vec<(&'static str, Rect)>) {
    ctx.data_mut(|data| {
        let slots = data.get_temp_mut_or_default::<Slots>(slots_id());
        slots.details = details;
        slots.granted = granted;
    });
}

/// Settings of what is selected: on the Details page, or in a floating window
/// while the inspector is hidden.
pub(crate) fn settings(
    ctx: &egui::Context,
    glass: &mut GlassSurfaces,
    title: &'static str,
    width: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let now = ctx.cumulative_pass_nr();
    let (details, rect, asked) = ctx.data_mut(|data| {
        let slots = data.get_temp_mut_or_default::<Slots>(slots_id());
        let mut asked = false;
        match slots.wishes.iter_mut().find(|wish| wish.0 == title) {
            Some(wish) => asked = std::mem::replace(&mut wish.2, now) + 1 >= now,
            None => slots.wishes.push((title, 160.0, now)),
        }
        let rect = slots.granted.iter().find(|g| g.0 == title).map(|g| g.1);
        (slots.details, rect, asked)
    });
    if let Some(rect) = rect {
        let mut ui = on_sheet(ctx, INSPECTOR_ID, title, rect);
        let shown = egui::ScrollArea::vertical()
            .id_salt(title)
            .auto_shrink([false, false])
            .show(&mut ui, |ui| {
                chrome::section(ui, title);
                chrome::card(ui, add_contents);
            });
        let height = shown.content_size.y.ceil() + 2.0;
        let changed = ctx.data_mut(|data| {
            let slots = data.get_temp_mut_or_default::<Slots>(slots_id());
            slots
                .wishes
                .iter_mut()
                .find(|wish| wish.0 == title)
                .is_some_and(|wish| (std::mem::replace(&mut wish.1, height) - height).abs() > 0.5)
        });
        if changed {
            ctx.request_repaint();
        }
    } else if details == Details::Hidden {
        let window = chrome::safe_window(ctx, title, width, false)
            .frame(chrome::glass_window_frame())
            .default_width(width - 30.0)
            .resizable(false)
            .show(ctx, add_contents);
        if let Some(window) = window {
            glass.push_logical(
                window.response.rect,
                f32::from(chrome::PANEL_RADIUS),
                GlassKind::Sheet,
                ctx.pixels_per_point(),
            );
        }
    } else if !asked {
        // Room is made for it in the next frame.
        ctx.request_repaint();
    }
}

/// A key and what it does, as the footer shows it. Returns whether it fits.
pub(super) fn key_hint(ui: &mut egui::Ui, key: &str, what: &str) -> bool {
    let painter = ui.painter();
    let font = egui::FontId::proportional(12.5);
    let ink = if key.is_empty() {
        Color32::TRANSPARENT
    } else {
        Color32::WHITE
    };
    let key = painter.layout_no_wrap(key.to_owned(), font, ink);
    let what = painter.layout_no_wrap(
        what.to_owned(),
        egui::FontId::proportional(13.0),
        chrome::LABEL,
    );
    let cap = if key.size().x > 0.0 {
        key.size().x + 12.0
    } else {
        0.0
    };
    let gap = if cap > 0.0 && what.size().x > 0.0 {
        7.0
    } else {
        0.0
    };
    let size = vec2(cap + gap + what.size().x, 20.0);
    if size.x > ui.available_width() {
        return false;
    }
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let y = rect.center().y;
    if cap > 0.0 {
        let outline = Rect::from_min_size(rect.min, vec2(cap, 20.0));
        ui.painter().rect_stroke(
            outline,
            4.0,
            Stroke::new(1.0, Color32::from_gray(85)),
            egui::StrokeKind::Inside,
        );
        let at = pos2(rect.left() + 6.0, y - key.size().y * 0.5);
        ui.painter().galley(at, key, Color32::WHITE);
    }
    let at = pos2(rect.left() + cap + gap, y - what.size().y * 0.5);
    ui.painter().galley(at, what, chrome::LABEL);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docks_fill_the_window_and_never_overlap() {
        for width in [800.0, 1120.0, 1280.0, 1600.0, 2560.0] {
            for inspector in [None, Some(284.0), Some(INSPECTOR), Some(480.0)] {
                for drawer in [false, true] {
                    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 900.0));
                    let d = arrange(screen, inspector, drawer);
                    let mut all = vec![d.header, d.footer, d.tools, d.canvas];
                    all.extend(d.drawer);
                    all.extend(d.inspector);
                    let area: f32 = all.iter().map(|r| r.area()).sum();
                    assert!((area - screen.area()).abs() < 1.0, "{width} {d:?}");
                    for (i, a) in all.iter().enumerate() {
                        assert!(screen.contains_rect(*a), "{d:?}");
                        for b in &all[i + 1..] {
                            assert!(!a.shrink(0.1).intersects(b.shrink(0.1)), "{d:?}");
                        }
                    }
                    assert_eq!(d.drawer.is_some(), drawer);
                    assert!(d.canvas.width() >= 300.0, "{width} {d:?}");
                }
            }
        }
    }

    #[test]
    fn the_inspector_makes_way_for_the_drawer_in_a_small_window() {
        let screen = |w| Rect::from_min_size(pos2(0.0, 0.0), vec2(w, 700.0));
        assert!(
            arrange(screen(900.0), Some(INSPECTOR), true)
                .inspector
                .is_none()
        );
        assert!(
            arrange(screen(900.0), Some(INSPECTOR), false)
                .inspector
                .is_some()
        );
        assert!(
            arrange(screen(1120.0), Some(INSPECTOR), true)
                .inspector
                .is_some()
        );
    }

    #[test]
    fn option_bars_stack_and_report_their_height() {
        let ctx = egui::Context::default();
        let canvas = Rect::from_min_size(pos2(10.0, 50.0), vec2(600.0, 500.0));
        let mut glass = GlassSurfaces::default();
        let mut last = 0.0;
        for _ in 0..3 {
            glass.clear();
            ctx.run_ui(Default::default(), |ui| {
                let ctx = ui.ctx().clone();
                last = begin_bars(&ctx, canvas);
                for id in ["one", "two"] {
                    bar(&ctx, &mut glass, id, |ui| {
                        ui.label(id);
                    });
                }
            })
            .drop_without_applying_deltas();
        }
        let [one, two] = glass.panels[..] else {
            panic!("two bars")
        };
        assert_eq!(one.max.y, canvas.bottom());
        assert_eq!(two.max.y, one.min.y);
        assert_eq!(last, canvas.bottom() - two.min.y);
        assert_eq!((one.min.x, one.max.x), (canvas.left(), canvas.right()));
    }
}
