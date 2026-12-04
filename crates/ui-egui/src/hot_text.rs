//! Encore's "hot text" timecodes (M6.483): the time in orange with a dotted line under it. Dragging it sideways moves
//! the time a frame for every point; a click lets the time be typed (Enter goes there, Esc or a click elsewhere
//! leaves it). Used by the Timeline viewer's timeline and source times and the Monitor's current time.

use crate::theme::Shade;
use craft_theme::ColorToken;
use egui::{Align2, Color32, FontId, Galley, Id, Pos2, Rect, Sense, Ui};
use std::sync::Arc;

/// How much wider and taller the field is than the time it replaces.
const FIELD_ROOM: egui::Vec2 = egui::vec2(4.0, 2.0);

/// `text` laid out with tabular figures (after FilmCraft's `widgets::tabular_text`, NOTICE): each digit centred in a
/// cell as wide as the font's widest digit, the runs between digits laid out whole. The interface's face (Inter since
/// M9.68) has digits of different widths, so a timecode that runs during playback would otherwise change width every
/// frame and move what is beside it. The pieces with their x offsets, and the width.
pub(crate) fn tabular_text(
    painter: &egui::Painter,
    text: &str,
    font: &FontId,
    color: Color32,
) -> (Vec<(f32, Arc<Galley>)>, f32) {
    let layout = |s: String| painter.layout_no_wrap(s, font.clone(), color);
    let cell = ('0'..='9')
        .map(|c| layout(c.to_string()).size().x)
        .fold(0.0, f32::max);
    let mut runs: Vec<(bool, String)> = Vec::new();
    for c in text.chars() {
        match runs.last_mut() {
            Some((false, run)) if !c.is_ascii_digit() => run.push(c),
            _ => runs.push((c.is_ascii_digit(), c.to_string())),
        }
    }
    let (mut pieces, mut x) = (Vec::with_capacity(runs.len()), 0.0);
    for (digit, run) in runs {
        let galley = layout(run);
        let width = galley.size().x;
        pieces.push((if digit { x + (cell - width) / 2.0 } else { x }, galley));
        x += if digit { cell } else { width };
    }
    (pieces, x)
}

/// The width of `text` laid out by [`tabular_text`]: the same for every time of the same form.
pub(crate) fn tabular_width(painter: &egui::Painter, text: &str, font: &FontId) -> f32 {
    tabular_text(painter, text, font, crate::theme::MASK).1
}

/// The time's colour (Encore: (198,145,0); darker on the light look's ground).
pub(crate) const HOT_TIME: Shade = Shade::new(
    crate::theme::rgb(198, 145, 0),
    crate::theme::rgb(170, 100, 0),
)
.role(ColorToken::AccentText);

/// What happened to a hot timecode this frame.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum HotChange {
    /// Nothing.
    None,
    /// Dragged by this many frames (negative: back).
    Frames(i64),
    /// A timecode was typed and Enter pressed.
    Typed(String),
}

/// Draws `text` as a hot timecode placed at `at` by `align`, in `font`, and reports a drag or a typed time.
// egui's text field in the time's place, in the drawn time's font, its text chosen as it opens (Encore's hot text).
#[allow(clippy::disallowed_types)]
pub(crate) fn hot_timecode(
    ui: &mut Ui,
    id: Id,
    (at, align): (Pos2, Align2),
    text: &str,
    font: FontId,
) -> HotChange {
    let color = HOT_TIME.get();
    // M9.77: tabular figures, so the time keeps its width while it runs (and so does what is beside it).
    let (pieces, width) = tabular_text(ui.painter(), text, &font, color);
    let height = pieces
        .iter()
        .map(|(_, galley)| galley.size().y)
        .fold(0.0, f32::max);
    let rect = align.anchor_size(at, egui::vec2(width, height));
    let editing_key = id.with("editing");
    // The typed text, and whether the field has just opened (its text is chosen then, as Encore's is, so typing
    // replaces it).
    let editing: Option<(String, bool)> = ui.data(|data| data.get_temp(editing_key));
    if let Some((mut typed, fresh)) = editing {
        // Typing: a field in the time's place, on a child that leaves the parent's layout as it is.
        let field_id = id.with("field");
        let field_rect = rect.expand2(FIELD_ROOM);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(field_rect));
        let mut output = egui::TextEdit::singleline(&mut typed)
            .id(field_id)
            .font(font)
            .desired_width(field_rect.width())
            .margin(egui::vec2(1.0, 0.0))
            .show(&mut child);
        let field = output.response.clone();
        if fresh {
            field.request_focus();
            output
                .state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::select_all_str(&typed)));
            output.state.store(ui.ctx(), field_id);
        }
        let (enter, escape) = ui.input(|input| {
            (
                input.key_pressed(egui::Key::Enter),
                input.key_pressed(egui::Key::Escape),
            )
        });
        if !fresh && (field.lost_focus() || escape || !field.has_focus()) {
            ui.data_mut(|data| data.remove::<(String, bool)>(editing_key));
            if enter {
                // M6.618: the Enter that ends the typing is this field's alone (not an open preview's remote's).
                let _ = ui
                    .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            }
            if enter && !escape {
                return HotChange::Typed(typed);
            }
            return HotChange::None;
        }
        ui.data_mut(|data| data.insert_temp(editing_key, (typed, false)));
        return HotChange::None;
    }
    let response = ui
        .interact(rect.expand(2.0), id, Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    let painter = ui.painter();
    for (dx, galley) in pieces {
        painter.galley(egui::pos2(rect.min.x + dx, rect.min.y), galley, color);
    }
    dotted_underline(painter, rect, color);
    if response.clicked() {
        ui.data_mut(|data| data.insert_temp(editing_key, (text.to_owned(), true)));
        ui.ctx().request_repaint();
        return HotChange::None;
    }
    if response.dragged() {
        // A frame a point; the part of a point left over is kept for the next frame of the drag.
        let carry_key = id.with("carry");
        let carry: f32 = ui.data(|data| data.get_temp(carry_key)).unwrap_or(0.0);
        let total = carry + response.drag_delta().x;
        let frames = total.trunc();
        ui.data_mut(|data| data.insert_temp(carry_key, total - frames));
        // `as` saturates; a drag is a few hundred points.
        let frames = frames as i64;
        if frames != 0 {
            return HotChange::Frames(frames);
        }
    }
    if response.drag_stopped() {
        ui.data_mut(|data| data.remove::<f32>(id.with("carry")));
    }
    HotChange::None
}

/// Encore's dotted line under a hot text: a pixel on, a pixel off, just under the text. The dots are squares of one
/// pixel in a mesh of their own (lines and rectangles that small are rounded away when drawn).
fn dotted_underline(painter: &egui::Painter, rect: Rect, color: Color32) {
    let ppp = painter.pixels_per_point().max(0.25);
    let pixel = 1.0 / ppp;
    // On the pixel grid.
    let snap = |v: f32| (v * ppp).round() / ppp;
    let y = snap(rect.max.y + 1.0);
    let mut mesh = egui::Mesh::default();
    let mut x = snap(rect.min.x);
    let mut count = 0_u32;
    while x < rect.max.x && count < 400 {
        mesh.add_colored_rect(
            Rect::from_min_size(egui::pos2(x, y), egui::vec2(pixel, pixel)),
            color,
        );
        x += 2.0 * pixel;
        count += 1;
    }
    let _ = painter.add(egui::Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// M9.77: a running time keeps its width whatever its digits are (the interface face's digits differ in width),
    /// so the Monitor's controls beside it do not move during playback.
    #[test]
    fn a_running_time_keeps_its_width() {
        let ctx = egui::Context::default();
        crate::fonts::install_fonts(&ctx);
        let mut widths = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = FontId::proportional(12.5);
            for text in ["00;00;00;00", "00;00;11;11", "01;47;58;29", "00;00;07;24"] {
                widths.push(tabular_width(ui.painter(), text, &font));
            }
            // The plain layout does change: the reason for the cells.
            let plain = |s: &str| {
                ui.painter()
                    .layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE)
                    .size()
                    .x
            };
            assert!(plain("00;00;00;00") != plain("11;11;11;11") || widths.is_empty());
        });
        output.textures_delta.clear();
        let first = widths.first().copied().unwrap_or(0.0);
        assert!(first > 0.0);
        for width in &widths {
            assert!((width - first).abs() < 0.01, "{widths:?}");
        }
    }
}
