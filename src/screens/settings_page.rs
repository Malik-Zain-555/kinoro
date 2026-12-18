//! Everything that can be set, on one page instead of a small menu.

use crate::{app::App, fonts::strong, home::PRO, install, net, speech, widgets::*};
use egui::{RichText, ScrollArea, Ui};

const SITE: &str = "https://malik-zain-555.github.io/kinoro/";
const PRIVACY: &str = "https://malik-zain-555.github.io/kinoro/privacy.html";

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(18.0);
    ui.label(RichText::new(text).font(strong(18.0)));
    ui.add_space(4.0);
}

fn quiet(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(MUTED));
}

impl App {
    pub fn settings_page(&mut self, ui: &mut Ui) {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.set_max_width(560.0);
            ui.label(RichText::new("Settings").font(strong(24.0)));

            heading(ui, "Library");
            self.folders(ui);

            heading(ui, "Playback");
            let mut on = self.settings.subtitles;
            if ui.checkbox(&mut on, "Show subtitles when a video has them").changed() {
                self.change(|s| s.subtitles = on);
            }
            ui.horizontal(|ui| {
                ui.label("Size of subtitles");
                let mut size = self.settings.subtitle_size;
                if ui.add(egui::Slider::new(&mut size, 0.5..=2.0).show_value(false)).changed() {
                    self.change(|s| s.subtitle_size = size);
                }
            });

            heading(ui, "English subtitles");
            self.speech_settings(ui);

            if install::is_installed() {
                heading(ui, "Windows");
                if ui.button("Open videos and songs with Kinoro").on_hover_text("Opens the page of Windows where you choose").clicked() {
                    install::choose_default();
                }
            }

            if net::counts() {
                heading(ui, "Privacy");
                let mut on = self.settings.be_counted;
                if ui.checkbox(&mut on, "Be counted").changed() {
                    self.change(|s| (s.be_counted, s.count_notice_seen) = (on, true));
                }
                quiet(ui, "Once a day, counts your system on GitHub. Nothing that could tell who you are.");
            }

            heading(ui, "Kinoro Pro");
            quiet(ui, "Coming soon, for a one-time payment. Everything Kinoro does now stays free.");
            for line in PRO {
                ui.label(format!("{}  {line}", egui_phosphor::regular::CHECK));
            }

            heading(ui, "About");
            ui.label(format!("Kinoro {}", env!("CARGO_PKG_VERSION")));
            ui.horizontal(|ui| {
                ui.hyperlink_to("Website", SITE);
                ui.hyperlink_to("Privacy", PRIVACY);
            });
            ui.add_space(24.0);
        });
    }

    /// The same choices as in the cards and menus, in one place.
    fn speech_settings(&mut self, ui: &mut Ui) {
        if let Some(done) = self.getting.as_ref().and_then(|g| g.part()) {
            quiet(ui, &format!("Downloading, {:.0} %", done * 100.0));
            if ui.button("Stop").clicked() {
                self.change(|s| s.speech = Some(false));
            }
        } else if self.making.is_some() {
            quiet(ui, "Subtitles are being made now.");
        } else if speech::is_here() {
            quiet(ui, "Ready. Kinoro can write down what is said in English, without the internet.");
            if ui.button("Remove them").on_hover_text("Frees 730 MB. The subtitles you have made stay.").clicked() {
                speech::remove();
                self.change(|s| s.speech = Some(false));
                self.say("Removed");
            }
        } else {
            quiet(ui, "For videos without subtitles. Needs a download of 730 MB, once.");
            if ui.button("Get them").clicked() {
                self.may_get = true;
                self.change(|s| s.speech = Some(true));
            }
        }
    }
}
