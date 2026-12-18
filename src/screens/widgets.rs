//! Colours and small pieces that the screens share. They look like the ones in Swoop.

use crate::fonts::strong;
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};

pub mod icon {
    use egui_phosphor::regular as p;
    pub const PLAY: &str = p::PLAY;
    pub const PAUSE: &str = p::PAUSE;
    pub const BACK: &str = p::SKIP_BACK;
    pub const NEXT: &str = p::SKIP_FORWARD;
    pub const AGAIN: &str = p::ARROW_COUNTER_CLOCKWISE;
    pub const LOUD: &str = p::SPEAKER_HIGH;
    pub const QUIET: &str = p::SPEAKER_LOW;
    pub const MUTE: &str = p::SPEAKER_X;
    pub const SUBTITLES: &str = p::SUBTITLES;
    pub const LANGUAGE: &str = p::TRANSLATE;
    pub const MINI: &str = p::PICTURE_IN_PICTURE;
    pub const FULL: &str = p::CORNERS_OUT;
    pub const SMALL: &str = p::CORNERS_IN;
    pub const REPEAT: &str = p::REPEAT;
    pub const REPEAT_ONE: &str = p::REPEAT_ONCE;
    pub const SHUFFLE: &str = p::SHUFFLE;
    pub const QUEUE: &str = p::QUEUE;
    pub const EQUALIZER: &str = p::EQUALIZER;
    pub const MUSIC: &str = p::MUSIC_NOTES;
    pub const VIDEO: &str = p::FILM_STRIP;
    pub const PLAYLIST: &str = p::PLAYLIST;
    pub const CLOSE: &str = p::X;
    pub const SEARCH: &str = p::MAGNIFYING_GLASS;
    pub const LEFT: &str = p::ARROW_LEFT;
    pub const MORE: &str = p::DOTS_THREE;
}

pub const fn c(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}
pub const GROUND: Color32 = c(0x12, 0x13, 0x1C);
pub const SIDE: Color32 = c(0x18, 0x1A, 0x26);
pub const CARD: Color32 = c(0x1F, 0x22, 0x31);
pub const RAISED: Color32 = c(0x2B, 0x2F, 0x43);
pub const HOVER: Color32 = c(0x38, 0x3D, 0x56);
pub const TEXT: Color32 = c(0xF1, 0xF2, 0xF8);
pub const MUTED: Color32 = c(0xA2, 0xA8, 0xBE);
pub const ACCENT: Color32 = c(0xFF, 0xA3, 0x52);
pub const INK: Color32 = c(0x23, 0x12, 0x0A);

pub fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        use egui::TextStyle::*;
        s.text_styles = [(Small, 13.0), (Body, 15.0), (Button, 15.0), (Heading, 22.0), (Monospace, 14.0)]
            .map(|(k, v)| (k, FontId::proportional(v)))
            .into();
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(12.0, 7.0);
        s.interaction.selectable_labels = false;
        let v = &mut s.visuals;
        v.panel_fill = GROUND;
        v.window_fill = CARD;
        v.text_edit_bg_color = Some(RAISED);
        v.extreme_bg_color = RAISED;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
        v.selection.stroke = Stroke::new(1.0, TEXT);
        v.window_stroke = Stroke::new(1.0, RAISED);
        for (w, fill) in [
            (&mut v.widgets.noninteractive, GROUND),
            (&mut v.widgets.inactive, RAISED),
            (&mut v.widgets.hovered, HOVER),
            (&mut v.widgets.active, HOVER),
            (&mut v.widgets.open, RAISED),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke = Stroke::new(1.5, TEXT);
            w.corner_radius = CornerRadius::same(8);
            w.expansion = 0.0;
        }
        // An empty box has to be seen.
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, HOVER);
        // Keyboard focus has to be visible, and egui draws it like hovering.
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, MUTED);
    });
}

/// "1:02:03".
pub fn clock(s: f64) -> String {
    let s = s.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn button(ui: &mut Ui, symbol: &str, name: &str, on: bool) -> Response {
    sized_button(ui, symbol, name, on, 36.0, 19.0)
}

pub fn sized_button(ui: &mut Ui, symbol: &str, name: &str, on: bool, size: f32, text: f32) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, name));
    let lit = r.hovered() || r.has_focus();
    if lit {
        ui.painter().rect_filled(rect, 9, Color32::from_white_alpha(28));
    }
    let color = match (on, lit) {
        (true, _) => ACCENT,
        (_, true) => TEXT,
        _ => TEXT.gamma_multiply(0.82),
    };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, symbol, FontId::proportional(text), color);
    if r.clicked() {
        r.surrender_focus(); // the space bar is for playing
    }
    r.on_hover_text(name)
}

/// The button that matters most.
pub fn play_button(ui: &mut Ui, symbol: &str, name: &str, size: f32) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, name));
    let lit = r.hovered() || r.has_focus();
    ui.painter().circle_filled(rect.center(), size / 2.0, if lit { ACCENT.lerp_to_gamma(Color32::WHITE, 0.25) } else { ACCENT });
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, symbol, FontId::proportional(size * 0.46), INK);
    if r.clicked() {
        r.surrender_focus();
    }
    r.on_hover_text(name)
}

/// One line of text that is cut off where the space ends.
pub fn line(ui: &Ui, rect: Rect, text: &str, font: FontId, color: Color32) {
    let mut job = crate::fonts::one_row(ui, text, &font, color, rect.width());
    job.break_on_newline = false;
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width().max(0.0));
    let g = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter().galley(pos2(rect.left(), rect.center().y - g.size().y / 2.0), g, color);
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(crate::fonts::readable(text, &strong(21.0), Color32::PLACEHOLDER));
}

/// A name that may be in Urdu, for a label or a button.
pub fn name(text: &str) -> egui::text::LayoutJob {
    crate::fonts::readable(text, &FontId::proportional(15.0), Color32::PLACEHOLDER)
}

/// What is shown under the mouse for something with this title.
pub fn full_title(ui: &mut Ui, text: &str) {
    // It would be as narrow as its longest word otherwise.
    ui.set_max_width(ui.spacing().tooltip_width);
    let font = FontId::proportional(15.0);
    ui.label(crate::fonts::block(crate::fonts::rows(ui, text, &font, Color32::PLACEHOLDER, ui.available_width() - 4.0)));
}

/// Something to tell the user, with buttons.
pub fn card(ui: &mut Ui, title: &str, text: &str, buttons: impl FnOnce(&mut Ui)) {
    use egui::{Align, Frame, Label, Layout, Margin, RichText};
    let edge = Stroke::new(1.0, ACCENT);
    Frame::new().fill(CARD).stroke(edge).corner_radius(12).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.set_width(ui.available_width());
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - 230.0).max(160.0));
                ui.label(RichText::new(title).font(strong(15.5)));
                ui.add(Label::new(RichText::new(text).size(14.0)).wrap());
            });
            ui.with_layout(Layout::right_to_left(Align::Center), buttons);
        });
    });
    ui.add_space(8.0);
}

/// The volume. From 0 to 2, with a mark where the sound is as loud as in the file.
pub fn volume(ui: &mut Ui, v: &mut f32, width: f32) -> Response {
    let (rect, mut r) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click_and_drag());
    if let Some(p) = r.interact_pointer_pos().filter(|_| r.is_pointer_button_down_on() || r.clicked()) {
        let x = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0) * 1.5;
        // Easy to get back to exactly 100 %.
        *v = if (x - 1.0).abs() < 0.04 { 1.0 } else { x };
        r.mark_changed();
    }
    r.widget_info(|| WidgetInfo::slider(true, *v as f64 * 100.0, "Volume"));
    let bar = Rect::from_center_size(rect.center(), vec2(rect.width(), 4.0));
    let x = bar.left() + bar.width() * (*v / 1.5).min(1.0);
    ui.painter().rect_filled(bar, 2, Color32::from_white_alpha(60));
    ui.painter().rect_filled(Rect::from_min_max(bar.min, pos2(x, bar.bottom())), 2, if *v > 1.0 { ACCENT } else { TEXT });
    ui.painter().rect_filled(Rect::from_center_size(pos2(bar.left() + bar.width() / 1.5, bar.center().y), vec2(2.0, 9.0)), 0, Color32::from_white_alpha(110));
    ui.painter().circle_filled(pos2(x, bar.center().y), if r.hovered() || r.dragged() { 7.0 } else { 5.0 }, TEXT);
    r.on_hover_text(format!("Volume {:.0} %", *v * 100.0))
}

pub struct TimeLine {
    /// Where the user wants to go.
    pub to: Option<f64>,
    /// What the pointer is at: the place on the screen and the time.
    pub over: Option<(f32, f64)>,
}

/// The time line. `part` is the part that repeats.
pub fn time_line(ui: &mut Ui, at: f64, of: f64, part: (Option<f64>, Option<f64>)) -> TimeLine {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click_and_drag());
    r.widget_info(|| WidgetInfo::slider(of > 0.0, at, "Position"));
    let lit = r.hovered() || r.dragged();
    let bar = Rect::from_center_size(rect.center(), vec2(rect.width(), if lit { 6.0 } else { 4.0 }));
    let x = |t: f64| bar.left() + bar.width() * if of > 0.0 { (t / of).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let time = |x: f32| ((x - bar.left()) / bar.width()).clamp(0.0, 1.0) as f64 * of;
    let over = r.hover_pos().or(r.interact_pointer_pos()).filter(|_| of > 0.0).map(|p| (p.x.clamp(bar.left(), bar.right()), time(p.x)));
    let to = r.interact_pointer_pos().filter(|_| of > 0.0 && (r.clicked() || r.drag_started() || r.dragged())).map(|p| time(p.x));
    let shown = x(to.unwrap_or(at));
    let p = ui.painter();
    p.rect_filled(bar, 3, Color32::from_white_alpha(60));
    if let Some((o, _)) = over {
        p.rect_filled(Rect::from_min_max(bar.min, pos2(o, bar.bottom())), 3, Color32::from_white_alpha(50));
    }
    p.rect_filled(Rect::from_min_max(bar.min, pos2(shown, bar.bottom())), 3, ACCENT);
    if let Some(a) = part.0 {
        let b = x(part.1.unwrap_or(a));
        p.rect_stroke(Rect::from_min_max(pos2(x(a), bar.top() - 4.0), pos2(b.max(x(a) + 2.0), bar.bottom() + 4.0)), 2, Stroke::new(2.0, TEXT), StrokeKind::Middle);
    }
    if lit {
        p.circle_filled(pos2(shown, bar.center().y), 8.0, TEXT);
    }
    TimeLine { to, over }
}

#[cfg(test)]
mod tests {
    #[test]
    fn times() {
        assert_eq!([0.0, 61.9, 3723.0, -3.0].map(super::clock), ["0:00", "1:01", "1:02:03", "0:00"]);
    }
}
