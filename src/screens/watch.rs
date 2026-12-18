//! The screen with the video, or with the cover and the words of a song, and the controls they share.

use crate::{
    app::{App, Fit, Side, Sleep, Wish},
    dsp::{BANDS, PRESETS},
    fonts::{block, one_row, rows, strong},
    media::Look,
    paint::{quad, MAIN, PREVIEW},
    queue::Repeat,
    speech::Stage,
    widgets::*,
};
use egui::{
    pos2, vec2, Align, Align2, Color32, CursorIcon, FontId, Layout, Popup, PopupCloseBehavior, Rect, RichText, ScrollArea, Sense, Ui,
};
use std::time::{Duration, Instant};

/// A picture of this shape in the middle of `all`.
fn fitted(all: Rect, shape: f32, fit: Fit) -> Rect {
    let wide = all.width() / all.height() > shape;
    let size = match (fit, wide) {
        (Fit::Stretch, _) => all.size(),
        (Fit::Whole, true) | (Fit::Fill, false) => vec2(all.height() * shape, all.height()),
        _ => vec2(all.width(), all.width() / shape),
    };
    Rect::from_center_size(all.center(), size)
}

fn shape(l: &Look) -> f32 {
    if l.turns % 2 == 1 { 1.0 / l.aspect } else { l.aspect }
}

const HIDE: Duration = Duration::from_millis(2200);

impl App {
    /// True if a picture should be taken.
    pub fn video_screen(&mut self, ui: &mut Ui, look: Option<Look>, preview: Option<Look>) -> bool {
        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0, Color32::BLACK);
        let back = ui.allocate_rect(all, Sense::click_and_drag());
        if let Some(l) = look {
            ui.painter().with_clip_rect(all).add(quad(MAIN, fitted(all, shape(&l), self.fit), l.turns));
        }
        if back.clicked() && !self.closing_menu {
            self.toggle();
        }
        if back.double_clicked() && !self.closing_menu {
            let wish = if self.mini { Wish::Mini(false) } else { Wish::Full(!self.full) };
            self.wishes.push(wish);
        }
        if back.drag_started() && !self.full {
            self.wishes.push(Wish::Drag);
        }
        if ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO || i.pointer.any_down()) {
            self.moved = Instant::now();
        }
        let wheel = ui.input(|i| i.smooth_scroll_delta().y);
        if wheel != 0.0 && back.hovered() {
            self.set_volume(self.settings.volume + wheel * 0.0008);
            self.say(format!("Volume {:.0} %", self.settings.volume * 100.0));
        }
        let busy = Popup::is_any_open(ui.ctx()) || self.preview_at.is_some();
        let shown = !self.player.is_playing() || busy || (self.moved.elapsed() < HIDE && ui.input(|i| i.pointer.has_pointer()));
        let t = ui.ctx().animate_bool_with_time(ui.scope_id().with("controls"), shown, 0.15);
        self.controls = shown || t > 0.0;
        if shown && self.player.is_playing() {
            ui.ctx().request_repaint_after(HIDE.saturating_sub(self.moved.elapsed()) + Duration::from_millis(20));
        }
        let space = if self.mini { 52.0 } else { 108.0 };
        let mut shoot = false;
        if t > 0.0 {
            let shade = |r: Rect, top: u8, bottom: u8| {
                let mut m = egui::Mesh::default();
                let a = |n: u8| Color32::from_black_alpha((n as f32 * t) as u8);
                for (p, c) in [(r.left_top(), a(top)), (r.right_top(), a(top)), (r.right_bottom(), a(bottom)), (r.left_bottom(), a(bottom))] {
                    m.colored_vertex(p, c);
                }
                m.indices = vec![0, 1, 2, 0, 2, 3];
                m
            };
            ui.painter().add(shade(Rect::from_min_max(pos2(all.left(), all.bottom() - space * 1.5), all.max), 0, 225));
            ui.painter().add(shade(Rect::from_min_size(all.min, vec2(all.width(), 84.0)), 170, 0));
            ui.scope(|ui| {
                ui.set_opacity(t);
                self.top_bar(ui, all);
                let bar = Rect::from_min_max(pos2(all.left() + 16.0, all.bottom() - space + 8.0), all.max - vec2(16.0, 8.0));
                let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(bar));
                shoot = if self.mini { self.mini_controls(&mut ui) } else { self.controls(&mut ui, preview) };
            });
        } else if back.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::None);
        }
        // After the shade, which would darken it.
        self.subtitle(ui, all, 26.0 + (space - 26.0) * t);
        if self.over {
            let r = Rect::from_center_size(all.center(), egui::Vec2::splat(76.0));
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(r));
            if play_button(&mut ui, icon::AGAIN, "Play again", 76.0).clicked() {
                self.toggle();
            }
        }
        shoot
    }

    fn top_bar(&mut self, ui: &mut Ui, all: Rect) {
        let bar = Rect::from_min_size(all.min + vec2(12.0, 8.0), vec2(all.width() - 24.0, 40.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(Layout::left_to_right(Align::Center)));
        if self.mini {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, icon::CLOSE, "Back to the window", false).clicked() {
                    self.wishes.push(Wish::Mini(false));
                }
            });
            return;
        }
        if button(&mut ui, icon::LEFT, "Back to the library", false).clicked() {
            self.leave_full();
            self.watching = false;
        }
        let title = one_row(&ui, &self.title, &strong(17.0), TEXT, ui.available_width());
        ui.add(egui::Label::new(title).truncate());
    }

    fn subtitle(&self, ui: &Ui, all: Rect, up: f32) {
        let text = self.subtitle_now();
        if text.is_empty() {
            return;
        }
        let size = (all.height() * 0.047).clamp(13.0, 64.0) * self.settings.subtitle_size;
        let mut y = all.bottom() - up;
        // Each line has its own box, like on television.
        for mut job in rows(ui, &text, &strong(size), Color32::WHITE, all.width() * 0.84).into_iter().rev() {
            job.wrap.max_width = all.width() * 0.86;
            job.halign = Align::Center;
            let g = ui.fonts_mut(|f| f.layout_job(job));
            let r = Rect::from_min_size(pos2(all.center().x - g.size().x / 2.0, y - g.size().y), g.size());
            ui.painter().rect_filled(r.expand2(vec2(size * 0.35, size * 0.08)), 4, Color32::from_black_alpha(165));
            let at = pos2(all.center().x, r.top());
            y = r.top() - size * 0.16;
            ui.painter().galley(at, g, Color32::WHITE);
        }
    }

    fn mini_controls(&mut self, ui: &mut Ui) -> bool {
        let line = time_line(ui, self.player.position(), self.player.info().duration, self.part);
        if let Some(to) = line.to {
            self.seek(to);
        }
        false
    }

    fn controls(&mut self, ui: &mut Ui, preview: Option<Look>) -> bool {
        let (at, of) = (self.player.position(), self.player.info().duration);
        let line = time_line(ui, at, of, self.part);
        if let Some(to) = line.to {
            self.seek(to);
        }
        match line.over {
            Some((x, t)) => {
                self.ask_preview(t);
                let size = preview.filter(|_| self.has_preview).map(|l| fitted(Rect::from_min_size(pos2(0.0, 0.0), vec2(208.0, 130.0)), shape(&l), Fit::Whole).size());
                let all = ui.ctx().content_rect();
                let wide = size.map_or(60.0, |s| s.x);
                let x = x.clamp(all.left() + wide / 2.0 + 8.0, all.right() - wide / 2.0 - 8.0);
                let mut y = ui.min_rect().top() - 12.0;
                let g = ui.painter().layout_no_wrap(clock(t), strong(14.0), TEXT);
                let tag = Rect::from_center_size(pos2(x, y - 10.0), g.size() + vec2(12.0, 4.0));
                let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, ui.scope_id().with("preview")));
                p.rect_filled(tag, 5, Color32::from_black_alpha(200));
                p.galley(tag.center() - g.size() / 2.0, g, TEXT);
                y = tag.top() - 6.0;
                if let (Some(s), Some(l)) = (size, preview) {
                    let r = Rect::from_min_size(pos2(x - s.x / 2.0, y - s.y), s);
                    p.rect_filled(r.expand(2.0), 3, TEXT);
                    p.add(quad(PREVIEW, r, l.turns));
                }
            }
            None => self.preview_at = None,
        }
        let mut shoot = false;
        ui.horizontal(|ui| {
            ui.set_height(44.0);
            self.transport(ui, 42.0);
            self.volume_control(ui);
            ui.label(RichText::new(format!("{} / {}", clock(at), clock(of))).size(14.5));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, if self.full { icon::SMALL } else { icon::FULL }, "Full screen (F)", self.full).clicked() {
                    self.wishes.push(Wish::Full(!self.full));
                }
                if button(ui, icon::MINI, "Mini player (I)", false).clicked() {
                    self.wishes.push(Wish::Mini(true));
                }
                let b = button(ui, icon::MORE, "More", false);
                menu(&b, |ui| shoot = self.more_menu(ui));
                let b = button(ui, icon::EQUALIZER, "Equalizer", self.settings.tone.on || self.settings.tone.even);
                menu(&b, |ui| self.equalizer(ui));
                self.speed_control(ui);
                let i = self.player.info();
                if i.tracks.len() > 1 {
                    let b = button(ui, icon::LANGUAGE, "Language of the sound (A)", false);
                    menu(&b, |ui| {
                        for n in 0..i.tracks.len() {
                            if ui.selectable_label(i.track == n, crate::widgets::name(&self.track_name(n))).clicked() {
                                self.choose_track(n);
                            }
                        }
                    });
                }
                let b = button(ui, icon::SUBTITLES, "Subtitles (C)", self.chosen.is_some());
                menu(&b, |ui| self.subtitle_menu(ui));
            });
        });
        shoot
    }

    pub fn transport(&mut self, ui: &mut Ui, size: f32) {
        if button(ui, icon::BACK, "Previous (P)", false).clicked() {
            self.skip(-1);
        }
        let (symbol, name) = match (self.over, self.player.is_playing()) {
            (true, _) => (icon::AGAIN, "Play again"),
            (_, true) => (icon::PAUSE, "Pause (Space)"),
            _ => (icon::PLAY, "Play (Space)"),
        };
        if play_button(ui, symbol, name, size).clicked() {
            self.toggle();
        }
        if button(ui, icon::NEXT, "Next (N)", false).clicked() {
            self.skip(1);
        }
    }

    pub fn volume_control(&mut self, ui: &mut Ui) {
        let mut v = if self.muted { 0.0 } else { self.settings.volume };
        let symbol = match v {
            0.0 => icon::MUTE,
            v if v < 0.5 => icon::QUIET,
            _ => icon::LOUD,
        };
        if button(ui, symbol, "Mute (M)", false).clicked() {
            self.mute();
        }
        if volume(ui, &mut v, 96.0).changed() {
            self.set_volume(v);
        }
    }

    pub fn speed_control(&mut self, ui: &mut Ui) {
        let on = self.speed != 1.0;
        let text = RichText::new(format!("{}x", self.speed)).font(strong(15.0)).color(if on { ACCENT } else { TEXT });
        let b = ui.add(egui::Button::new(text).fill(Color32::TRANSPARENT).stroke(egui::Stroke::NONE).min_size(vec2(40.0, 36.0))).on_hover_text("Speed ([ and ])");
        menu(&b, |ui| {
            for s in [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0, 4.0] {
                if ui.selectable_label(self.speed == s, format!("{s}x")).clicked() {
                    self.set_speed(s);
                }
            }
        });
    }

    fn subtitle_menu(&mut self, ui: &mut Ui) {
        if ui.selectable_label(self.chosen.is_none(), "Off").clicked() {
            self.choose_subtitle(None);
        }
        let names: Vec<String> = self.subtitles.iter().map(|s| s.name.clone()).collect();
        ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
            for (n, name) in names.into_iter().enumerate() {
                if ui.selectable_label(self.chosen == Some(n), crate::widgets::name(&name)).clicked() {
                    self.choose_subtitle(Some(n));
                }
            }
        });
        if ui.button("Add a file").clicked() {
            self.add_subtitle_file();
        }
        self.make_menu(ui);
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Size").color(MUTED));
            let mut s = self.settings.subtitle_size;
            if ui.add(egui::Slider::new(&mut s, 0.5..=2.0).show_value(false)).changed() {
                self.change(|x| x.subtitle_size = s);
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("Delay").color(MUTED));
            if ui.button("-").clicked() {
                self.set_delay(self.delay - 0.1);
            }
            ui.label(format!("{:+.1} s", self.delay));
            if ui.button("+").clicked() {
                self.set_delay(self.delay + 0.1);
            }
        });
    }

    /// Subtitles from what is said.
    fn make_menu(&mut self, ui: &mut Ui) {
        if let Some(m) = &self.making {
            let what = if self.making_for_this() { "Making English subtitles".into() } else { format!("Making subtitles for {}", self.name_of(&m.file)) };
            let (text, part) = match m.stage() {
                Stage::Getting(p) => ("Downloading what makes them".into(), p),
                Stage::Working(p) => (what, p),
                _ => ("Starting".into(), 0.0),
            };
            ui.separator();
            let font = egui::TextStyle::Body.resolve(ui.style());
            let text = one_row(ui, &text, &font, ui.visuals().text_color(), ui.available_width());
            ui.horizontal(|ui| ui.add(egui::Label::new(text).truncate()));
            ui.horizontal(|ui| {
                ui.add(egui::ProgressBar::new(part).desired_width(110.0).desired_height(6.0).fill(ACCENT));
                ui.label(format!("{:.0} %", part * 100.0));
                if ui.button("Stop").clicked() {
                    self.stop_making();
                }
            });
        } else if self.asking {
            ui.separator();
            for row in ["This needs a download of 730 MB, only once.", "After that it works without the internet, and", "nothing you watch leaves this computer."] {
                ui.horizontal(|ui| ui.add(egui::Label::new(row).extend()));
            }
            ui.horizontal(|ui| {
                let yes = egui::Button::new(RichText::new("Download").color(GROUND)).fill(ACCENT).corner_radius(8).min_size(vec2(96.0, 28.0));
                if ui.add(yes).clicked() {
                    self.make_subtitles();
                }
                if ui.button("Not now").clicked() {
                    self.asking = false;
                }
            });
        } else if self.could_make_subtitles() && ui.button("Make English subtitles").on_hover_text("From what is said in English").clicked() {
            if crate::speech::is_here() {
                self.make_subtitles();
            } else {
                self.asking = true;
            }
        }
    }

    fn more_menu(&mut self, ui: &mut Ui) -> bool {
        let part = match self.part {
            (None, _) => "Repeat a part: start here (B)",
            (_, None) => "Repeat a part: end here (B)",
            _ => "Stop repeating the part (B)",
        };
        if ui.button(part).clicked() {
            self.mark_part();
        }
        let shoot = ui.button("Save this picture (S)").clicked();
        if ui.button("Fill, stretch or whole picture (Z)").clicked() {
            self.cycle_fit();
        }
        if ui.button("Show in folder").clicked() {
            if let Some(p) = &self.current {
                crate::win::reveal(p);
            }
        }
        ui.separator();
        self.sleep_menu(ui);
        ui.separator();
        ui.label(RichText::new("More keys: J and L skip 10 s, comma and\nperiod go one picture back or on,\nG and H move the subtitles").color(MUTED).size(13.0));
        shoot
    }

    pub fn sleep_menu(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Sleep timer").color(MUTED));
        ui.horizontal(|ui| {
            for m in [15, 30, 60] {
                if ui.button(format!("{m} min")).clicked() {
                    self.set_sleep(Some(Sleep::At(Instant::now() + Duration::from_secs(m * 60))));
                }
            }
        });
        ui.horizontal(|ui| {
            if ui.button("After this").clicked() {
                self.set_sleep(Some(Sleep::AfterThis));
            }
            if self.sleep.is_some() && ui.button("Off").clicked() {
                self.set_sleep(None);
            }
        });
    }

    pub fn equalizer(&mut self, ui: &mut Ui) {
        let mut t = self.settings.tone.clone();
        ui.set_min_width(340.0);
        ui.horizontal(|ui| {
            ui.checkbox(&mut t.on, "Equalizer");
            ui.checkbox(&mut t.even, "Even volume").on_hover_text("Brings quiet and loud ones to the same level");
        });
        ui.horizontal_wrapped(|ui| {
            for (name, bands) in PRESETS {
                if ui.selectable_label(t.on && t.bands == bands, name).clicked() {
                    (t.on, t.bands) = (true, bands);
                }
            }
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (b, hz) in t.bands.iter_mut().zip(BANDS) {
                ui.vertical(|ui| {
                    ui.set_width(30.0);
                    ui.spacing_mut().slider_width = 120.0;
                    let s = egui::Slider::new(b, -12.0..=12.0).vertical().show_value(false);
                    if ui.add(s).on_hover_text(format!("{hz} Hz")).changed() {
                        t.on = true;
                    }
                    let name = if hz >= 1000.0 { format!("{}k", hz / 1000.0) } else { format!("{hz}") };
                    ui.label(RichText::new(name).size(12.0).color(MUTED));
                });
            }
        });
        if t != self.settings.tone {
            self.player.set_tone(t.clone());
            self.change(|s| s.tone = t);
        }
    }

    // ---- a song

    pub fn song_screen(&mut self, ui: &mut Ui) {
        let all = ui.max_rect();
        let side = self.side.filter(|s| *s != Side::Equalizer || all.width() > 500.0);
        let (left, right) = match side {
            Some(_) => all.split_left_right_at_x(all.right() - (all.width() * 0.42).clamp(300.0, 460.0)),
            None => (all, Rect::NOTHING),
        };
        let size = (left.width() * 0.62).min(left.height() - 130.0).clamp(80.0, 460.0);
        let cover = Rect::from_center_size(left.center() - vec2(0.0, 40.0), egui::Vec2::splat(size));
        let path = self.current.clone().unwrap_or_default();
        self.cover_at(ui, cover, &path, 14, size * 0.3);
        let text = |ui: &Ui, y: f32, t: &str, f: FontId, c: Color32| {
            let mut job = block(rows(ui, t, &f, c, left.width() - 44.0));
            job.wrap.max_width = left.width() - 40.0;
            let g = ui.fonts_mut(|f| f.layout_job(job));
            let h = g.size().y.min(60.0);
            ui.painter().with_clip_rect(Rect::from_center_size(pos2(left.center().x, y + h / 2.0), vec2(left.width(), h))).galley(
                pos2(left.center().x - g.size().x / 2.0, y),
                g,
                c,
            );
        };
        text(ui, cover.bottom() + 20.0, &self.title, strong(23.0), TEXT);
        text(ui, cover.bottom() + 54.0, &self.artist, FontId::proportional(16.0), MUTED);
        let bar = Rect::from_min_size(left.min + vec2(4.0, 2.0), vec2(40.0, 40.0));
        let mut b = ui.new_child(egui::UiBuilder::new().max_rect(bar));
        if button(&mut b, icon::LEFT, "Back to the library", false).clicked() {
            self.watching = false;
        }
        let Some(side) = side else { return };
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(right.shrink2(vec2(10.0, 4.0))));
        match side {
            Side::Queue => self.queue_list(&mut ui),
            Side::Equalizer => {
                heading(&mut ui, "Equalizer");
                self.equalizer(&mut ui);
            }
            Side::Words => self.word_list(&mut ui),
        }
    }

    fn word_list(&mut self, ui: &mut Ui) {
        heading(ui, "Lyrics");
        if self.words.is_empty() {
            ui.label(RichText::new("This song has no lyrics. A .lrc file with the same name next to it would be shown here.").color(MUTED));
            return;
        }
        let now = self.player.position() + 0.2;
        let timed = self.words.iter().any(|w| w.from > 0.0);
        let at = self.words.iter().rposition(|w| w.from <= now).filter(|_| timed);
        let mut to = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            for (i, w) in self.words.iter().enumerate() {
                let on = at == Some(i);
                let color = if on || !timed { TEXT } else { MUTED.gamma_multiply(0.75) };
                let font = strong(if on { 21.0 } else { 18.0 });
                let label = egui::Label::new(block(rows(ui, &w.text, &font, color, ui.available_width() - 4.0))).wrap();
                let r = ui.add(label.sense(if timed { Sense::click() } else { Sense::hover() }));
                if r.clicked() {
                    to = Some(w.from);
                }
                let memory = ui.scope_id().with("line");
                if on && ui.data(|d| d.get_temp::<usize>(memory)) != Some(i) {
                    ui.data_mut(|d| d.insert_temp(memory, i));
                    r.scroll_to_me(Some(Align::Center));
                }
            }
            ui.add_space(120.0);
        });
        if let Some(to) = to {
            self.seek(to);
        }
    }

    fn queue_list(&mut self, ui: &mut Ui) {
        heading(ui, "Up next");
        let now = self.queue.position();
        let (mut go, mut out) = (None, None);
        ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 34.0, self.queue.items.len(), |ui, rows| {
            for i in rows {
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                let on = now == Some(i);
                if r.hovered() || r.contains_pointer() || on {
                    ui.painter().rect_filled(rect, 7, if on { RAISED } else { CARD });
                }
                let name = self.name_of(&self.queue.items[i]);
                line(ui, rect.shrink2(vec2(12.0, 0.0)).with_max_x(rect.right() - 40.0), &name, FontId::proportional(15.0), if on { ACCENT } else { TEXT });
                if r.contains_pointer() && !on {
                    let x = Rect::from_center_size(rect.right_center() - vec2(20.0, 0.0), egui::Vec2::splat(28.0));
                    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(x).id_salt(i));
                    if sized_button(&mut ui, icon::CLOSE, "Take out of the queue", false, 28.0, 14.0).clicked() {
                        out = Some(i);
                    }
                }
                if r.clicked() {
                    go = Some(i);
                }
            }
        });
        if let Some(i) = out {
            self.queue.remove(i);
            self.follow();
        } else if let Some(i) = go {
            self.jump_to(i);
        }
    }

    pub fn order_buttons(&mut self, ui: &mut Ui) {
        let (symbol, name, next) = match self.queue.repeat {
            Repeat::Off => (icon::REPEAT, "Repeat: off", Repeat::All),
            Repeat::All => (icon::REPEAT, "Repeat: everything", Repeat::One),
            Repeat::One => (icon::REPEAT_ONE, "Repeat: this one", Repeat::Off),
        };
        if button(ui, symbol, name, self.queue.repeat != Repeat::Off).clicked() {
            self.queue.repeat = next;
            self.change(|s| s.repeat = next);
            self.follow();
        }
        let on = self.queue.is_shuffled();
        if button(ui, icon::SHUFFLE, "Shuffle", on).clicked() {
            self.queue.set_shuffle(!on);
            self.change(|s| s.shuffle = !on);
            self.follow();
        }
    }

    pub fn show_toast(&mut self, ui: &Ui) {
        let Some((text, since)) = &self.toast else { return };
        let left = Duration::from_millis(if text.len() > 60 { 5000 } else { 1800 }).saturating_sub(since.elapsed());
        if left.is_zero() {
            self.toast = None;
            return;
        }
        let all = ui.ctx().content_rect();
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("toast")));
        let fade = (left.as_secs_f32() / 0.25).min(1.0);
        let mut job = block(rows(ui, text, &strong(15.0), TEXT.gamma_multiply(fade), all.width() * 0.79));
        job.wrap.max_width = all.width() * 0.8;
        let g = ui.fonts_mut(|f| f.layout_job(job));
        let r = Rect::from_center_size(pos2(all.center().x, all.top() + 74.0), g.size() + vec2(28.0, 16.0));
        p.rect_filled(r, 10, Color32::from_black_alpha((190.0 * fade) as u8));
        p.galley(r.center() - g.size() / 2.0, g, TEXT);
        ui.ctx().request_repaint_after(if fade < 1.0 { Duration::from_millis(16) } else { left.saturating_sub(Duration::from_millis(250)) });
    }

    /// The cover in this place, or a symbol if there is none.
    pub fn cover_at(&mut self, ui: &Ui, rect: Rect, path: &std::path::Path, radius: u8, symbol: f32) {
        ui.painter().rect_filled(rect, radius, RAISED);
        let Some(t) = self.picture(path) else {
            let s = if crate::player::is_song(path) { icon::MUSIC } else { icon::VIDEO };
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, s, FontId::proportional(symbol), MUTED.gamma_multiply(0.6));
            return;
        };
        // Cut to the shape of the place.
        let (have, want) = (t.aspect_ratio(), rect.aspect_ratio());
        let cut = if have > want { vec2((1.0 - want / have) / 2.0, 0.0) } else { vec2(0.0, (1.0 - have / want) / 2.0) };
        let uv = Rect::from_min_max(pos2(cut.x, cut.y), pos2(1.0 - cut.x, 1.0 - cut.y));
        egui::Image::new(&t).uv(uv).corner_radius(radius).paint_at(ui, rect);
    }
}

/// A list that opens at a button and stays until the user clicks somewhere else.
pub fn menu(at: &egui::Response, show: impl FnOnce(&mut Ui)) {
    Popup::menu(at).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(show);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_keep_their_shape() {
        let window = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 1000.0));
        assert_eq!(fitted(window, 2.0, Fit::Whole).size(), vec2(1000.0, 500.0));
        assert_eq!(fitted(window, 2.0, Fit::Fill).size(), vec2(2000.0, 1000.0));
        assert_eq!(fitted(window, 0.5, Fit::Whole).size(), vec2(500.0, 1000.0));
        assert_eq!(fitted(window, 0.5, Fit::Stretch), window);
    }
}
