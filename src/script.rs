//! For tests: SWOOP_PLAYER_TRY holds steps that are done as if by a user, without touching the real mouse.
//! Like "wait 1; click 400 300; key Space; shot C:/a.png; quit". `print` writes down what is playing.

use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use std::{
    collections::VecDeque,
    path::PathBuf,
    time::{Duration, Instant},
};

pub struct Script {
    steps: VecDeque<String>,
    next: Instant,
    at: Pos2,
    pub shot: Option<PathBuf>,
    pub print: bool,
    pub quit: bool,
}

impl Script {
    pub fn new() -> Option<Script> {
        let text = std::env::var("SWOOP_PLAYER_TRY").ok()?;
        let steps = text.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        Some(Script { steps, next: Instant::now(), at: Pos2::ZERO, shot: None, print: false, quit: false })
    }

    /// When the window has to be drawn for the next step.
    pub fn due(&self) -> Option<Instant> {
        (!self.steps.is_empty()).then_some(self.next)
    }

    /// Add what happens now to the input of the window.
    pub fn play(&mut self, input: &mut egui::RawInput) {
        (self.shot, self.print) = (None, false);
        input.focused = true;
        if Instant::now() < self.next {
            return;
        }
        let Some(step) = self.steps.pop_front() else { return };
        self.next = Instant::now() + Duration::from_millis(50);
        let words: Vec<&str> = step.split_whitespace().collect();
        let number = |i: usize| words.get(i).and_then(|w| w.parse::<f32>().ok()).unwrap_or(0.0);
        let button = |pressed, button, pos| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
        match words[0] {
            "wait" => self.next = Instant::now() + Duration::from_secs_f32(number(1)),
            "move" | "click" | "menu" | "down" => {
                self.at = Pos2::new(number(1), number(2));
                input.events.push(Event::PointerMoved(self.at));
                let b = if words[0] == "menu" { PointerButton::Secondary } else { PointerButton::Primary };
                if words[0] != "move" {
                    // The button has to see the pointer before it is pressed.
                    if words[0] != "down" {
                        self.steps.push_front(format!("up {}", words[0]));
                    }
                    self.steps.push_front(format!("press {}", if b == PointerButton::Secondary { "menu" } else { "" }));
                }
            }
            "press" | "up" => {
                let b = if words.get(1) == Some(&"menu") { PointerButton::Secondary } else { PointerButton::Primary };
                input.events.push(button(words[0] == "press", b, self.at));
            }
            "key" => {
                let modifiers = match words.len() {
                    3 if words[1] == "Ctrl" => Modifiers::CTRL | Modifiers::COMMAND,
                    3 => Modifiers::SHIFT,
                    _ => Modifiers::NONE,
                };
                if let Some(key) = words.last().and_then(|k| Key::from_name(k)) {
                    for pressed in [true, false] {
                        input.events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
                    }
                }
            }
            "text" => input.events.push(Event::Text(words[1..].join(" "))),
            "shot" => self.shot = Some(words[1..].join(" ").into()),
            "print" => self.print = true,
            "quit" => self.quit = true,
            other => crate::note(|| format!("unknown step {other}")),
        }
    }
}
