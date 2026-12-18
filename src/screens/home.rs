//! The library, and the bar at the bottom while a song plays.

use crate::{
    app::{App, Side, Tab},
    fonts::strong,
    install,
    library::{fold, title_of, Item},
    net,
    player::is_song,
    settings::Settings,
    speech,
    watch::menu,
    widgets::*,
};
use egui::{pos2, vec2, Align, Align2, Color32, FontId, Frame, Layout, Margin, Rect, RichText, ScrollArea, Sense, Ui};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{atomic::Ordering::Relaxed, Arc},
    time::{Duration, Instant},
};

/// What the user did with a row or a tile.
enum Act {
    Play(usize),
    Soon(PathBuf),
    Last(PathBuf),
    To(String, PathBuf),
    Out(usize),
    /// From one place in the shown playlist to another.
    Move(usize, usize),
}

impl App {
    pub fn name_of(&self, p: &Path) -> String {
        match self.lib.items().iter().find(|i| i.path == p) {
            Some(i) if !i.artist.is_empty() => format!("{}, {}", i.title, i.artist),
            Some(i) => i.title.clone(),
            None => title_of(p),
        }
    }

    pub fn home_screen(&mut self, ui: &mut Ui) {
        egui::Panel::left("side").exact_size(190.0).resizable(false).show_separator_line(false).frame(Frame::new().fill(SIDE).inner_margin(Margin::symmetric(12, 14))).show(ui, |ui| {
            self.side_bar(ui);
        });
        egui::CentralPanel::default().frame(Frame::new().fill(GROUND).inner_margin(Margin::symmetric(20, 14))).show(ui, |ui| {
            self.notice(ui);
            if self.tab == Tab::Settings {
                return self.settings_page(ui);
            }
            let items = self.lib.items();
            if items.is_empty() && self.tab != Tab::Playlists {
                return self.welcome(ui);
            }
            self.search_field(ui);
            ui.add_space(6.0);
            match self.tab {
                Tab::Songs => self.songs(ui, &items),
                Tab::Albums => self.groups(ui, &items, |i| i.album.clone(), "Songs without an album"),
                Tab::Artists => self.groups(ui, &items, |i| i.artist.clone(), "Unknown artist"),
                Tab::Videos => self.videos(ui, &items),
                Tab::Playlists => self.playlists(ui),
                Tab::Settings => {}
            }
        });
    }

    fn side_bar(&mut self, ui: &mut Ui) {
        for (tab, symbol, name) in [
            (Tab::Songs, icon::MUSIC, "Songs"),
            (Tab::Albums, egui_phosphor::regular::VINYL_RECORD, "Albums"),
            (Tab::Artists, egui_phosphor::regular::USER, "Artists"),
            (Tab::Videos, icon::VIDEO, "Videos"),
            (Tab::Playlists, icon::PLAYLIST, "Playlists"),
        ] {
            let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
            let on = self.tab == tab;
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
            if on || r.hovered() || r.has_focus() {
                ui.painter().rect_filled(rect, 10, if on { RAISED } else { CARD });
            }
            let left = rect.left_center();
            ui.painter().text(left + vec2(21.0, 0.0), Align2::CENTER_CENTER, symbol, FontId::proportional(18.0), if on { ACCENT } else { MUTED });
            ui.painter().text(left + vec2(42.0, 0.0), Align2::LEFT_CENTER, name, strong(15.5), if on { TEXT } else { MUTED });
            if r.clicked() {
                (self.tab, self.group) = (tab, None);
                self.search.clear();
            }
        }
        ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
            let wide = vec2(ui.available_width(), 36.0);
            let on = self.tab == Tab::Settings;
            let b = egui::Button::new("Settings").min_size(wide);
            let b = if on { b.fill(HOVER) } else { b };
            if ui.add(b).clicked() {
                (self.tab, self.group) = (Tab::Settings, None);
                self.search.clear();
            }
            if ui.add(egui::Button::new("Open a file").min_size(wide)).on_hover_text("Ctrl+O").clicked() {
                self.choose_files();
            }
            if self.lib.looking.load(Relaxed) {
                ui.label(RichText::new("Looking through your folders").color(MUTED).size(13.0));
            }
        });
    }

    /// At most one thing to tell the user, above the library.
    fn notice(&mut self, ui: &mut Ui) {
        let news = self.news.lock().unwrap().clone();
        // For tests, which otherwise never install anything.
        let try_install = std::env::var_os("KINORO_TRY_INSTALL").is_some();
        if let Some(done) = news.getting {
            let text = "Getting ffmpeg, which opens rare kinds of files and reads subtitles. This happens only once.";
            card(ui, "Setting up", text, |ui| {
                ui.label(RichText::new(format!("{:.0} %", done * 100.0)).font(strong(15.0)));
            });
        } else if let Some((version, page)) = news.update {
            card(ui, &format!("Kinoro {version} is out"), "Download it and open it. It replaces this version.", |ui| {
                if ui.button("Get it").clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(&page));
                }
                if ui.button("Later").clicked() {
                    self.news.lock().unwrap().update = None;
                }
            });
        } else if self.installing.is_some() {
            self.offer_subtitles(ui);
        } else if let Some(done) = self.getting.as_ref().and_then(|g| g.part()) {
            let text = "Getting what makes English subtitles for videos that have none. You can use the player, and close it: it goes on at the next start.";
            card(ui, "Setting up", text, |ui| {
                ui.label(RichText::new(format!("{:.0} %", done * 100.0)).font(strong(15.0)));
                if ui.button("Stop").clicked() {
                    self.change(|s| s.speech = Some(false));
                }
            });
        } else if !self.settings.no_install && (!Settings::is_separate() || try_install) && !install::is_installed_copy() {
            self.offer_install(ui);
        } else if self.settings.speech.is_none() && !speech::is_here() && (install::is_installed_copy() || Settings::is_separate()) {
            // Installed in another way, or an update of a version that could not do this.
            self.offer_subtitles(ui);
        } else if net::counts() && !self.settings.count_notice_seen {
            let text = "Once a day Kinoro fetches a tiny file from GitHub, so that your system is counted. No name, no id, nothing about what you play.";
            card(ui, "Help count how many people use Kinoro", text, |ui| {
                if ui.button("Fine").clicked() {
                    self.change(|s| s.count_notice_seen = true);
                }
                if ui.button("Don't count me").clicked() {
                    self.change(|s| (s.count_notice_seen, s.be_counted) = (true, false));
                }
            });
        }
    }

    fn install(&mut self) {
        self.installing = None;
        // The installed one reads them.
        self.remember();
        self.save();
        match install::install().and_then(|exe| install::hand_over(&exe)) {
            Ok(()) => std::process::exit(0),
            Err(e) => self.install_problem = Some(format!("That did not work: {e}")),
        }
    }

    /// Asked in the middle of the installation, and once after it if it has not been asked.
    fn offer_subtitles(&mut self, ui: &mut Ui) {
        let text = "It can write down what is said in English, for videos without subtitles. This needs a download of 730 MB, once. After that it works without the internet.";
        let mut said = None;
        card(ui, "Do you want English subtitles too?", text, |ui| {
            if ui.button("Yes, get them").clicked() {
                said = Some(true);
            }
            if ui.button("No").clicked() {
                said = Some(false);
            }
        });
        // The second half of a double click on "Install" is not an answer.
        if said.is_some() && self.installing.is_none_or(|t| t.elapsed() > Duration::from_millis(600)) {
            self.change(|s| s.speech = said);
            if self.installing.is_some() {
                self.install();
            }
        }
    }

    fn offer_install(&mut self, ui: &mut Ui) {
        let update = install::is_installed();
        let (title, text) = if update {
            ("Update the installed Kinoro?", "This is another copy than the one in your Start menu.")
        } else {
            ("Install Kinoro?", "Puts it into your Start menu and lets you open videos and songs with it. You can remove it like any app.")
        };
        let text = self.install_problem.clone().unwrap_or_else(|| text.into());
        card(ui, title, &text, |ui| {
            if ui.button(if update { "Update" } else { "Install" }).clicked() {
                if self.settings.speech.is_none() && !speech::is_here() {
                    self.installing = Some(Instant::now());
                } else {
                    self.install();
                }
            }
            if ui.button("Not now").clicked() {
                self.change(|s| s.no_install = true);
            }
        });
    }

    pub fn folders(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Videos and songs in these folders are shown").color(MUTED));
        let mut out = None;
        for (i, f) in self.settings.folders.iter().enumerate() {
            ui.horizontal(|ui| {
                if sized_button(ui, icon::CLOSE, "Do not look here. The files stay", false, 26.0, 14.0).clicked() {
                    out = Some(i);
                }
                ui.label(crate::widgets::name(&f.display().to_string()));
            });
        }
        let mut add = None;
        if ui.button("Add a folder").clicked() {
            add = rfd::FileDialog::new().pick_folder();
        }
        if out.is_some() || add.is_some() {
            self.change(|s| {
                out.map(|i| s.folders.remove(i));
                s.folders.extend(add);
                s.folders.dedup();
            });
            self.look_through_folders();
        }
    }

    fn welcome(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.28);
            if self.lib.looking.load(Relaxed) {
                ui.add(egui::Spinner::new().color(ACCENT));
                return;
            }
            ui.label(RichText::new("Drop a video or a song here").font(strong(24.0)));
            ui.add_space(4.0);
            ui.label(RichText::new("Or add the folders with your music and videos in Settings, at the bottom left.").color(MUTED));
            ui.add_space(14.0);
            if ui.add(egui::Button::new(RichText::new("Open a file").font(strong(16.0)).color(INK)).fill(ACCENT).min_size(vec2(150.0, 44.0))).clicked() {
                self.choose_files();
            }
        });
    }

    fn search_field(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if self.group.is_some() && button(ui, icon::LEFT, "Back (Esc)", false).clicked() {
                self.group = None;
            }
            let field = egui::TextEdit::singleline(&mut self.search)
                .hint_text(RichText::new(format!("{}  Search", icon::SEARCH)).color(MUTED))
                .margin(Margin::symmetric(12, 8))
                .desired_width(ui.available_width().min(420.0));
            let r = ui.add(field);
            if std::mem::take(&mut self.focus_search) {
                r.request_focus();
            }
            if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.search.clear();
                r.surrender_focus();
            }
            let pro = egui::Button::new(RichText::new(format!("{}  Pro", egui_phosphor::regular::CROWN)).font(strong(15.0)).color(INK))
                .fill(ACCENT)
                .min_size(vec2(0.0, r.rect.height()));
            let b = ui.add(pro).on_hover_text("Kinoro Pro");
            menu(&b, pro_menu);
        });
    }

    fn songs(&mut self, ui: &mut Ui, items: &Arc<Vec<Item>>) {
        let wanted = fold(&self.search);
        let shown: Vec<&Item> = items.iter().filter(|i| i.is_song && i.fits(&wanted)).collect();
        self.song_list(ui, &shown, None);
    }

    /// `list` is the playlist that is shown, whose songs can be taken out.
    fn song_list(&mut self, ui: &mut Ui, shown: &[&Item], list: Option<&str>) {
        if shown.is_empty() {
            ui.label(RichText::new("Nothing here").color(MUTED));
            return;
        }
        let all = |s: &[&Item]| s.iter().map(|i| i.path.clone()).collect::<Vec<_>>();
        ui.horizontal(|ui| {
            if ui.button(RichText::new(format!("{}  Play all", icon::PLAY))).clicked() {
                self.play_list(all(shown), 0);
            }
            if ui.button(RichText::new(format!("{}  Shuffle", icon::SHUFFLE))).clicked() {
                self.queue.set_shuffle(true);
                self.change(|s| s.shuffle = true);
                let first = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.subsec_nanos() as usize) % shown.len();
                self.play_list(all(shown), first);
            }
            let long: f64 = shown.iter().map(|i| i.duration).sum();
            ui.label(RichText::new(format!("{} {}, {}", shown.len(), if shown.len() == 1 { "song" } else { "songs" }, clock(long))).color(MUTED));
        });
        let mut act = None;
        ScrollArea::vertical().id_salt("songs").auto_shrink([false, false]).show_rows(ui, 52.0, shown.len(), |ui, rows| {
            for n in rows {
                let i = shown[n];
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, 52.0), Sense::click());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &i.title));
                let on = self.current.as_deref() == Some(&i.path);
                let over = r.contains_pointer();
                if over || on || r.has_focus() {
                    ui.painter().rect_filled(rect, 9, if on { RAISED } else { CARD });
                }
                let pic = Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(40.0, 40.0));
                self.cover_at(ui, pic, &i.path, 6, 18.0);
                let right = rect.right() - 90.0;
                let half = pic.right() + (right - pic.right()) * 0.62;
                let part = |from: f32, to: f32, y: f32| Rect::from_min_max(pos2(from, rect.top() + y), pos2(to, rect.top() + y + 22.0));
                line(ui, part(pic.right() + 12.0, half, 5.0), &i.title, strong(15.0), if on { ACCENT } else { TEXT });
                line(ui, part(pic.right() + 12.0, half, 25.0), &i.artist, FontId::proportional(13.5), MUTED);
                line(ui, part(half + 14.0, right, 15.0), &i.album, FontId::proportional(14.0), MUTED);
                ui.painter().text(rect.right_center() - vec2(44.0, 0.0), Align2::RIGHT_CENTER, clock(i.duration), FontId::proportional(14.0), MUTED);
                let at = Rect::from_center_size(rect.right_center() - vec2(20.0, 0.0), egui::Vec2::splat(32.0));
                let mut b = ui.new_child(egui::UiBuilder::new().max_rect(at).id_salt(n));
                let more = sized_button(&mut b, if over { icon::MORE } else { " " }, "More", false, 32.0, 17.0);
                let mut show = |ui: &mut Ui| act = self.item_menu(ui, &i.path, list.map(|_| n)).or(act.take());
                egui::Popup::menu(&more).show(&mut show);
                r.context_menu(show);
                if r.clicked() && !self.closing_menu {
                    act = Some(Act::Play(n));
                }
            }
        });
        if let Some(a) = act {
            self.act(a, || all(shown), list);
        }
    }

    fn item_menu(&self, ui: &mut Ui, p: &Path, place: Option<usize>) -> Option<Act> {
        let mut act = None;
        if ui.button("Play next").clicked() {
            act = Some(Act::Soon(p.into()));
        }
        if ui.button("Add to the queue").clicked() {
            act = Some(Act::Last(p.into()));
        }
        ui.separator();
        for l in &self.settings.playlists {
            if ui.button(crate::widgets::name(&format!("Add to {}", l.name))).clicked() {
                act = Some(Act::To(l.name.clone(), p.into()));
            }
        }
        if ui.button("Add to a new playlist").clicked() {
            act = Some(Act::To(self.new_playlist_name(), p.into()));
        }
        if let Some(n) = place {
            if n > 0 && ui.button("Move up").clicked() {
                act = Some(Act::Move(n, n - 1));
            }
            if ui.button("Move down").clicked() {
                act = Some(Act::Move(n, n + 1));
            }
            if ui.button("Take out of this playlist").clicked() {
                act = Some(Act::Out(n));
            }
        }
        ui.separator();
        if ui.button("Show in folder").clicked() {
            crate::win::reveal(p);
        }
        act
    }

    fn act(&mut self, a: Act, all: impl FnOnce() -> Vec<PathBuf>, list: Option<&str>) {
        match a {
            Act::Play(n) => self.play_list(all(), n),
            Act::Soon(p) | Act::Last(p) if self.current.is_none() => self.play_list(vec![p], 0),
            Act::Soon(p) => {
                self.queue.add(vec![p], true);
                self.follow();
                self.say("Plays next");
            }
            Act::Last(p) => {
                self.queue.add(vec![p], false);
                self.follow();
                self.say("Added to the queue");
            }
            Act::To(name, p) => self.add_to_playlist(&name, &[p]),
            Act::Out(n) => {
                let name = list.unwrap_or_default().to_string();
                self.change(|s| {
                    if let Some(l) = s.playlists.iter_mut().find(|l| l.name == name).filter(|l| n < l.items.len()) {
                        l.items.remove(n);
                    }
                });
            }
            Act::Move(from, to) => {
                let name = list.unwrap_or_default().to_string();
                self.change(|s| s.move_in_playlist(&name, from, to));
            }
        }
    }

    /// A new, empty playlist, opened so that it can be named and filled.
    fn new_playlist(&mut self) {
        let name = self.new_playlist_name();
        self.change(|s| s.add_to_playlist(&name, &[]));
        self.group = Some(name);
    }

    /// The songs and videos in a folder and its folders, by name.
    fn add_folder_to(&mut self, list: &str) {
        let Some(folder) = rfd::FileDialog::new().pick_folder() else { return };
        const MOST: usize = 10_000;
        let mut found = vec![];
        let mut open = vec![folder];
        while let Some(f) = open.pop() {
            for e in std::fs::read_dir(&f).into_iter().flatten().flatten() {
                let p = e.path();
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    open.push(p);
                } else if crate::player::is_media(&p) && found.len() < MOST {
                    found.push(p);
                }
            }
        }
        found.sort();
        if found.is_empty() {
            self.say("No songs or videos in that folder");
        } else {
            self.add_to_playlist(list, &found);
        }
    }

    /// Tiles with a picture and two lines. Returns the one that was clicked.
    fn tiles(&mut self, ui: &mut Ui, all: &[(String, String, PathBuf, f32)], shape: f32, mut extra: impl FnMut(&App, &mut Ui, usize)) -> Option<usize> {
        let gap = 14.0;
        let columns = ((ui.available_width() + gap) / (if shape > 1.0 { 220.0 } else { 164.0 } + gap)).floor().max(1.0) as usize;
        let wide = (ui.available_width() - 8.0 - gap * (columns - 1) as f32) / columns as f32;
        let high = wide / shape + 50.0;
        let mut clicked = None;
        ui.spacing_mut().item_spacing = vec2(gap, 10.0);
        ScrollArea::vertical().id_salt("tiles").auto_shrink([false, false]).show_rows(ui, high, all.len().div_ceil(columns), |ui, rows| {
            for row in rows {
                ui.horizontal(|ui| {
                    for n in (row * columns..(row + 1) * columns).take_while(|n| *n < all.len()) {
                        let (title, below, pic, seen) = &all[n];
                        let (rect, r) = ui.allocate_exact_size(vec2(wide, high), Sense::click());
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
                        let image = Rect::from_min_size(rect.min, vec2(wide, wide / shape));
                        self.cover_at(ui, image, pic, 10, 40.0);
                        if r.hovered() || r.has_focus() {
                            ui.painter().rect_filled(image, 10, Color32::from_white_alpha(22));
                        }
                        if *seen > 0.0 {
                            let bar = Rect::from_min_max(image.left_bottom() + vec2(8.0, -11.0), image.right_bottom() - vec2(8.0, 7.0));
                            ui.painter().rect_filled(bar, 2, Color32::from_black_alpha(160));
                            ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * seen), 2, ACCENT);
                        }
                        let text = |y: f32| Rect::from_min_size(pos2(rect.left() + 2.0, image.bottom() + y), vec2(wide - 4.0, 20.0));
                        line(ui, text(5.0), title, strong(14.5), TEXT);
                        line(ui, text(25.0), below, FontId::proportional(13.0), MUTED);
                        r.context_menu(|ui| extra(self, ui, n));
                        if r.on_hover_ui(|ui| full_title(ui, title)).clicked() && !self.closing_menu {
                            clicked = Some(n);
                        }
                    }
                });
            }
        });
        clicked
    }

    fn groups(&mut self, ui: &mut Ui, items: &Arc<Vec<Item>>, by: impl Fn(&Item) -> String, none: &str) {
        let wanted = fold(&self.search);
        let name = |i: &Item| Some(by(i)).filter(|n| !n.is_empty()).unwrap_or_else(|| none.into());
        if let Some(g) = self.group.clone() {
            let mut shown: Vec<&Item> = items.iter().filter(|i| i.is_song && name(i) == g && i.fits(&wanted)).collect();
            shown.sort_by(|a, b| (&a.album, a.track).cmp(&(&b.album, b.track)));
            heading(ui, &g);
            return self.song_list(ui, &shown, None);
        }
        let mut all: BTreeMap<String, (String, Vec<&Item>)> = BTreeMap::new();
        for i in items.iter().filter(|i| i.is_song && i.fits(&wanted)) {
            let n = name(i);
            all.entry(fold(&n)).or_insert_with(|| (n, vec![])).1.push(i);
        }
        let songs = |n: usize| if n == 1 { "1 song".to_string() } else { format!("{n} songs") };
        let tiles: Vec<_> = all.into_values().map(|(n, i)| (n, songs(i.len()), i[0].path.clone(), 0.0)).collect();
        if let Some(n) = self.tiles(ui, &tiles, 1.0, |_, _, _| {}) {
            self.group = Some(tiles[n].0.clone());
        }
    }

    fn videos(&mut self, ui: &mut Ui, items: &Arc<Vec<Item>>) {
        let wanted = fold(&self.search);
        let mut shown: Vec<&Item> = items.iter().filter(|i| !i.is_song && i.fits(&wanted)).collect();
        if shown.is_empty() {
            ui.label(RichText::new("Nothing here").color(MUTED));
            return;
        }
        // What was begun first, then the newest.
        let begun = |i: &Item| self.settings.stopped.iter().rposition(|s| s.path == i.path);
        shown.sort_by_key(|i| std::cmp::Reverse((begun(i), i.changed)));
        let tiles: Vec<_> = shown
            .iter()
            .map(|i| {
                let stopped = self.settings.stopped.iter().find(|s| s.path == i.path);
                let below = stopped.map_or_else(
                    || i.path.parent().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy().into_owned(),
                    |s| format!("{} left", clock(s.of - s.at)),
                );
                (i.title.clone(), below, i.path.clone(), stopped.map_or(0.0, |s| (s.at / s.of) as f32))
            })
            .collect();
        let mut act = None;
        let clicked = self.tiles(ui, &tiles, 16.0 / 9.0, |app, ui, n| act = app.item_menu(ui, &tiles[n].2, None).or(act.take()));
        if let Some(n) = clicked {
            self.open(&[tiles[n].2.clone()]);
        } else if let Some(a) = act {
            self.act(a, Vec::new, None);
        }
    }

    fn playlists(&mut self, ui: &mut Ui) {
        if let Some(g) = self.group.clone() {
            let Some(l) = self.settings.playlists.iter().find(|l| l.name == g).cloned() else {
                self.group = None;
                return;
            };
            ui.horizontal(|ui| {
                let id = ui.scope_id().with("name");
                let mut name = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| g.clone());
                let r = ui.add(egui::TextEdit::singleline(&mut name).font(strong(19.0)).desired_width(260.0).margin(Margin::symmetric(10, 6)));
                if r.lost_focus() {
                    let new = name.trim().to_string();
                    ui.data_mut(|d| d.remove::<String>(id));
                    if !new.is_empty() && !self.settings.playlists.iter().any(|l| l.name == new) {
                        self.change(|s| s.playlists.iter_mut().filter(|l| l.name == g).for_each(|l| l.name = new.clone()));
                        self.group = Some(new);
                    }
                } else if r.has_focus() {
                    ui.data_mut(|d| d.insert_temp(id, name));
                }
                if ui.button("Add a folder").on_hover_text("Its songs and videos, also those in its folders").clicked() {
                    self.add_folder_to(&g);
                }
                if ui.button("Delete this playlist").on_hover_text("The songs stay").clicked() {
                    self.change(|s| s.playlists.retain(|l| l.name != g));
                    self.group = None;
                }
            });
            let items = self.lib.items();
            // Files that are gone keep their place, in case they come back.
            let gone: Vec<Item> = l.items.iter().map(|p| Item { title: title_of(p), path: p.clone(), is_song: is_song(p), ..Default::default() }).collect();
            let shown: Vec<&Item> = gone.iter().map(|g| items.iter().find(|i| i.path == g.path).unwrap_or(g)).collect();
            return self.song_list(ui, &shown, Some(&l.name));
        }
        if ui.button(format!("{}  New playlist", egui_phosphor::regular::PLUS)).clicked() {
            return self.new_playlist();
        }
        ui.add_space(8.0);
        if self.settings.playlists.is_empty() {
            ui.label(RichText::new("No playlists yet. Make one here, or use the menu at the right of a song.").color(MUTED));
            return;
        }
        let songs = |n: usize| if n == 1 { "1 song".to_string() } else { format!("{n} songs") };
        let lists = self.settings.playlists.iter();
        let tiles: Vec<_> = lists.map(|l| (l.name.clone(), songs(l.items.len()), l.items.first().cloned().unwrap_or_default(), 0.0)).collect();
        if let Some(n) = self.tiles(ui, &tiles, 1.0, |_, _, _| {}) {
            self.group = Some(tiles[n].0.clone());
        }
    }

    /// What plays, at the bottom of the library and of the song screen.
    pub fn bottom_bar(&mut self, ui: &mut Ui) {
        let Some(path) = self.current.clone() else { return };
        egui::Panel::bottom("now").exact_size(92.0).show_separator_line(false).frame(Frame::new().fill(SIDE).inner_margin(Margin::symmetric(16, 4))).show(ui, |ui| {
            let (at, of) = (self.player.position(), self.player.info().duration);
            if let Some(to) = time_line(ui, at, of, self.part).to {
                self.seek(to);
            }
            ui.horizontal(|ui| {
                ui.set_height(54.0);
                let wide = ui.available_width();
                let (rect, r) = ui.allocate_exact_size(vec2((wide * 0.3).max(150.0), 54.0), Sense::click());
                let pic = Rect::from_min_size(rect.min + vec2(0.0, 2.0), vec2(50.0, 50.0));
                self.cover_at(ui, pic, &path, 7, 22.0);
                let part = |y: f32| Rect::from_min_max(pos2(pic.right() + 12.0, rect.top() + y), pos2(rect.right(), rect.top() + y + 22.0));
                line(ui, part(6.0), &self.title, strong(15.0), TEXT);
                line(ui, part(27.0), &self.artist, FontId::proportional(13.5), MUTED);
                if r.on_hover_text(if self.watching { "Back to the library" } else { "Show it large" }).clicked() {
                    self.watching = !self.watching;
                }
                self.transport(ui, 44.0);
                ui.label(RichText::new(format!("{} / {}", clock(at), clock(of))).color(MUTED).size(13.5));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let b = button(ui, icon::MORE, "More", self.sleep.is_some());
                    menu(&b, |ui| self.sleep_menu(ui));
                    for (side, symbol, name) in [(Side::Equalizer, icon::EQUALIZER, "Equalizer"), (Side::Words, egui_phosphor::regular::MICROPHONE_STAGE, "Lyrics"), (Side::Queue, icon::QUEUE, "Up next")] {
                        let on = self.watching && self.side == Some(side);
                        if button(ui, symbol, name, on).clicked() {
                            self.side = Some(side).filter(|_| !on);
                            self.watching = true;
                        }
                    }
                    if wide > 820.0 {
                        self.order_buttons(ui);
                        self.speed_control(ui);
                    }
                    if wide > 700.0 {
                        // Written from right to left.
                        let mut v = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(ui.available_rect_before_wrap().right() - 148.0, ui.max_rect().center().y - 18.0), vec2(148.0, 36.0))).layout(Layout::left_to_right(Align::Center)));
                        self.volume_control(&mut v);
                    }
                });
            });
        });
    }
}

/// What Pro will add. Everything Kinoro does today stays free.
pub const PRO: [&str; 6] = [
    "Make clips and GIFs from any video, quickly",
    "English subtitles for videos in any language",
    "An English voice for videos in other languages",
    "Skip intros, outros and sponsors, marked on the time line",
    "Sharper picture: low-res videos and anime made crisp live",
    "A transcript, and search what is said in all your videos",
];

fn pro_menu(ui: &mut Ui) {
    ui.set_min_width(330.0);
    ui.label(RichText::new("Kinoro Pro").font(strong(18.0)));
    ui.label(RichText::new("Coming soon, for a one-time payment. Everything Kinoro does now stays free.").color(MUTED));
    ui.add_space(6.0);
    for line in PRO {
        ui.label(format!("{}  {line}", egui_phosphor::regular::CHECK));
    }
}
