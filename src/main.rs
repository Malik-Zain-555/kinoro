#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // no console window
#![allow(non_upper_case_globals)] // names of Windows constants in patterns
#[cfg(not(windows))]
compile_error!("Kinoro is for Windows");

mod app;
mod collection;
mod play;
mod screens;
mod subtitles;
mod system;

// Each module keeps its short name, as `crate::player`, wherever its folder is.
use collection::{library, queue, settings};
use play::{dsp, ffmpeg, gpu, media, output, paint, pics, player};
use screens::{fonts, home, watch, widgets};
use subtitles::{keep, speech, subs};
use system::{install, net, script, win};

use app::{App, Wish};
use gpu::Gpu;
use paint::{Painter, MAIN, PREVIEW};
use player::Player;
use settings::Settings;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::HWND, UI::HiDpi::GetDpiForSystem};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize},
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    platform::windows::{IconExtWindows, WindowAttributesExtWindows},
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::{Fullscreen, Icon, Window, WindowId, WindowLevel},
};

/// News from other threads and from Windows.
#[derive(Debug)]
pub enum Told {
    Redraw(Instant),
    /// A picture of the video, or an event of the player.
    Picture,
    Files(Vec<PathBuf>),
    Play(bool),
    Skip(i32),
    Seek(f64),
    Show,
    Quit,
}

/// For whoever looks for a problem: KINORO_NOTES=1 prints these.
pub fn note(text: impl FnOnce() -> String) {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("KINORO_NOTES").is_some());
    if *ON {
        eprintln!("note: {}", text());
    }
}

struct Shown {
    window: Window,
    painter: Painter,
    input: egui_winit::State,
    keys: Option<win::MediaKeys>,
    visible: bool,
    /// Size of the window when it was drawn last.
    drawn: PhysicalSize<u32>,
}

struct Main {
    started: Instant,
    gpu: Gpu,
    ctx: egui::Context,
    tell: EventLoopProxy<Told>,
    app: App,
    shown: Option<Shown>,
    /// Number of the picture that is on screen.
    picture: u64,
    next: Option<Instant>,
    dropped: (Vec<PathBuf>, Instant),
    /// Size and place from before the mini player.
    before: Option<(PhysicalSize<u32>, PhysicalPosition<i32>, bool)>,
    /// Closed while a song plays: there is no window, but the music goes on.
    hidden: Option<Instant>,
    tray: Option<tray_icon::TrayIcon>,
    first: bool,
    /// What was drawn last. A new picture of the video alone is put under the same controls.
    last: (Vec<egui::ClippedPrimitive>, f32),
    /// Something besides the picture may have changed.
    stale: bool,
    /// When egui wants to draw again.
    stale_at: Option<Instant>,
    script: Option<script::Script>,
}

fn main() {
    let started = Instant::now();
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    if args.iter().any(|a| a == "--version") {
        println!("Kinoro {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--uninstall") {
        return install::uninstall(args.iter().any(|a| a == "--quiet"));
    }
    if args.iter().any(|a| a == "--install") {
        // The new one could not start next to the old one.
        if !Settings::is_separate() {
            win::ask_to_quit();
        }
        // The question was asked by the one who runs this.
        let said = args.iter().position(|a| a == "--subtitles").and_then(|i| args.get(i + 1));
        if let Some(said) = said {
            let mut s = Settings::load();
            s.speech = Some(said == "yes");
            s.save();
        }
        std::process::exit(install::install().is_err() as i32);
    }
    if let Some(pid) = args.iter().position(|a| a == "--after").and_then(|i| args.get(i + 1)?.parse().ok()) {
        win::wait_for(pid, 10_000);
    }
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).filter(|p| p.exists()).collect();
    if !Settings::is_separate() && install::is_update() {
        win::ask_to_quit(); // or it would only get the files of this one
    }
    if !Settings::is_separate() && !win::first_copy(&files) {
        return;
    }
    note(|| format!("from the Store: {}", install::from_store()));
    media::start_windows();
    let gpu = match Gpu::new() {
        Ok(g) => g,
        Err(e) => {
            rfd::MessageDialog::new().set_title("Kinoro").set_description(format!("Windows could not start Direct3D 11: {e}")).show();
            return;
        }
    };
    let ctx = egui::Context::default();
    // Reads the file while the window is being made.
    let events = EventLoop::<Told>::with_user_event().build().expect("a window system");
    let tell = events.create_proxy();
    let t = tell.clone();
    let player = Player::new(gpu.clone(), move || drop(t.send_event(Told::Picture)));
    let t = tell.clone();
    ctx.set_request_repaint_callback(move |i| drop(t.send_event(Told::Redraw(Instant::now() + i.delay.min(Duration::from_secs(3600))))));
    if !Settings::is_separate() {
        let t = tell.clone();
        win::listen(move |e| drop(t.send_event(e)));
    }
    let mut app = App::new(&ctx, &gpu, player, Settings::load());
    app.open(&files);
    app.wishes.push(Wish::State);
    let mut main = Main {
        started,
        gpu,
        ctx,
        tell,
        app,
        shown: None,
        picture: 0,
        next: None,
        dropped: (vec![], started),
        before: None,
        hidden: None,
        tray: None,
        first: true,
        last: (vec![], 1.0),
        stale: true,
        stale_at: None,
        script: script::Script::new(),
    };
    let _ = events.run_app(&mut main);
    main.app.remember();
    main.app.save();
    // With the player the video is closed, and can get its subtitles.
    drop(main);
    keep::finish();
}

/// The icon that build.rs puts into the program, sharp also on a screen that shows everything larger.
fn icon(size: u32) -> Option<Icon> {
    let size = size * unsafe { GetDpiForSystem() } / 96;
    Icon::from_resource(1, Some(PhysicalSize::new(size, size))).ok()
}

fn handle(w: &Window) -> Option<HWND> {
    match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as _)),
        _ => None,
    }
}

impl Main {
    fn make_window(&mut self, events: &ActiveEventLoop) -> Option<Shown> {
        let (w, h) = self.app.settings.size;
        let look = Window::default_attributes()
            .with_title("Kinoro")
            .with_class_name("Kinoro")
            // The large one is for the taskbar.
            .with_window_icon(icon(16))
            .with_taskbar_icon(icon(32))
            .with_inner_size(LogicalSize::new(w, h))
            .with_min_inner_size(LogicalSize::new(560, 380))
            .with_visible(false);
        let window = events.create_window(look).ok()?;
        let hwnd = handle(&window)?;
        win::title_bar(hwnd, [widgets::SIDE.r(), widgets::SIDE.g(), widgets::SIDE.b()]);
        let size = window.inner_size();
        let painter = Painter::new(&self.gpu, hwnd, (size.width, size.height)).map_err(|e| note(|| format!("painter: {e}"))).ok()?;
        let input = egui_winit::State::new(self.ctx.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(16384));
        Some(Shown { window, painter, input, keys: None, visible: false, drawn: PhysicalSize::default() })
    }

    fn draw(&mut self, events: &ActiveEventLoop) {
        self.next = None;
        // New pictures of the video call for drawing too, and are not a reason to think about the controls.
        if self.stale_at.is_some_and(|s| s <= Instant::now() + Duration::from_millis(2)) {
            (self.stale, self.stale_at) = (true, None);
        }
        let app = &mut self.app;
        let Some(s) = &mut self.shown else { return };
        app.update(&self.ctx, &mut s.painter);
        if self.hidden.is_some() || s.window.is_minimized() == Some(true) {
            return self.grant(events);
        }
        let painter = &mut s.painter;
        let before = self.picture;
        let due = app.player.frame(&mut self.picture, |f| {
            if let Err(e) = painter.set_picture(MAIN, f) {
                note(|| format!("picture: {e}"));
            }
        });
        if app.current.is_none() {
            painter.drop_picture(MAIN);
        }
        // The last picture of another video is not shown with this one.
        let look = painter.look(MAIN).filter(|_| app.player.info().look.is_some());
        let video = app.is_video() && app.watching;
        let shape = painter.look(MAIN).map(|l| (l.aspect, l.turns));
        let stale = std::mem::take(&mut self.stale) || !video || self.script.as_ref().and_then(|t| t.due()).is_some_and(|t| t <= Instant::now()) || app.needs_drawing(shape) || s.window.inner_size() != s.drawn;
        if !stale && !self.last.0.is_empty() {
            let (pieces, scale) = &self.last;
            if self.picture != before {
                if let Err(e) = s.painter.paint(pieces, Default::default(), *scale, false) {
                    note(|| format!("drawing: {e}"));
                    return self.start_over(events);
                }
            }
            let script = self.script.as_ref().and_then(|t| t.due());
            self.next = due.map(|d| Instant::now() + d).into_iter().chain(self.stale_at).chain(script).min();
            return self.grant(events);
        }
        let preview = painter.look(PREVIEW);
        let mut shoot = false;
        let mut input = s.input.take_egui_input(&s.window);
        if let Some(t) = &mut self.script {
            t.play(&mut input);
            if t.print {
                let i = app.player.info();
                println!("{:?} at {:.2} of {:.2}, playing {}, speed {}, sound {}, pictures {}, controls {}", app.title, app.player.position(), i.duration, app.player.is_playing(), app.speed, i.track, self.picture, app.controls);
            }
        }
        let out = self.ctx.run_ui(input, |ui| {
            let taken = app.keys(ui);
            if video {
                let asked = app.video_screen(ui, look, preview);
                shoot = taken || asked;
            } else {
                app.bottom_bar(ui);
                if app.watching && app.current.is_some() {
                    egui::CentralPanel::default().show(ui, |ui| app.song_screen(ui));
                } else {
                    app.home_screen(ui);
                }
            }
            app.show_toast(ui);
            if app.player.is_playing() && !video {
                ui.ctx().request_repaint_after(Duration::from_millis(250));
            }
        });
        s.input.handle_platform_output(&s.window, out.platform_output);
        let scale = out.pixels_per_point;
        let pieces = self.ctx.tessellate(out.shapes, scale);
        let size = s.window.inner_size();
        s.drawn = size;
        let shot = self.script.as_mut().and_then(|t| t.shot.take());
        let drawn = s.painter.resize((size.width, size.height)).and_then(|()| s.painter.paint(&pieces, out.textures_delta, scale, shot.is_some()));
        match drawn {
            Ok(Some(i)) => drop(i.save(shot.expect("asked for"))),
            Ok(None) => self.last = (pieces, scale),
            Err(e) => {
                // The driver was replaced or has crashed. A new start has everything again.
                note(|| format!("drawing: {e}"));
                return self.start_over(events);
            }
        }
        if shoot {
            app.take_picture(&mut s.painter);
        }
        if !s.visible {
            s.window.set_visible(true);
            s.visible = true;
            let t = self.started.elapsed();
            note(|| format!("window after {t:?}"));
        }
        if self.first && self.picture > 0 {
            self.first = false;
            let t = self.started.elapsed();
            note(|| format!("first picture after {t:?}"));
        }
        if let Some(d) = due {
            self.next = Some(Instant::now() + d);
        }
        if let Some(t) = self.stale_at {
            self.soon(t);
        }
        if let Some(t) = self.script.as_ref().and_then(|t| t.due()) {
            self.soon(t);
        }
        if self.script.as_ref().is_some_and(|t| t.quit) {
            return events.exit();
        }
        self.grant(events);
    }

    fn start_over(&mut self, events: &ActiveEventLoop) {
        self.app.remember();
        self.app.save();
        // Not again and again, if it cannot work at all.
        if self.started.elapsed() > Duration::from_secs(10) {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe).arg("--after").arg(std::process::id().to_string()).args(&self.app.current).spawn();
            }
        }
        events.exit();
    }

    /// Do what only the window can do.
    fn grant(&mut self, events: &ActiveEventLoop) {
        for w in std::mem::take(&mut self.app.wishes) {
            let Some(s) = &mut self.shown else { return };
            match w {
                Wish::Title(t) => s.window.set_title(&t),
                Wish::Full(on) => {
                    if on && self.app.mini {
                        self.mini(false);
                    }
                    let Some(s) = &self.shown else { return };
                    s.window.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
                    self.app.full = on;
                }
                Wish::Mini(on) => self.mini(on),
                Wish::Drag => drop(s.window.drag_window()),
                Wish::Song(title, artist) => {
                    if s.keys.is_none() {
                        let t = self.tell.clone();
                        s.keys = handle(&s.window).and_then(|h| win::MediaKeys::new(h, move |e| drop(t.send_event(e))).ok());
                    }
                    if let Some(k) = &s.keys {
                        k.show(&title, &artist);
                    }
                }
                Wish::State => {
                    let p = &self.app.player;
                    let playing = p.is_playing();
                    win::stay_awake(playing && self.app.is_video(), playing);
                    if let Some(k) = &s.keys {
                        k.state(self.app.current.as_ref().map(|_| playing), p.position(), p.info().duration);
                    }
                }
            }
        }
        if self.hidden.is_some() && (self.app.current.is_none() || self.app.over) {
            events.exit();
        }
    }

    /// A small window on top of the others, without a frame.
    fn mini(&mut self, on: bool) {
        let Some(s) = &self.shown else { return };
        let w = &s.window;
        if on == self.app.mini {
            return;
        }
        if on {
            if self.app.full {
                w.set_fullscreen(None);
                self.app.full = false;
            }
            self.before = w.outer_position().ok().map(|p| (w.inner_size(), p, w.is_maximized()));
        }
        self.app.mini = on;
        w.set_window_level(if on { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal });
        w.set_decorations(!on);
        if on {
            w.set_maximized(false);
            w.set_min_inner_size(Some(LogicalSize::new(240, 120)));
            let shape = self.app.player.info().look.map_or(16.0 / 9.0, |l| if l.turns % 2 == 1 { 1.0 / l.aspect } else { l.aspect }) as f64;
            let size = if shape >= 1.0 { LogicalSize::new(400.0, 400.0 / shape) } else { LogicalSize::new(400.0 * shape, 400.0) };
            let _ = w.request_inner_size(size);
            if let Some(m) = w.current_monitor() {
                let screen = m.size().to_logical::<f64>(m.scale_factor());
                let corner = m.position().to_logical::<f64>(m.scale_factor());
                w.set_outer_position(LogicalPosition::new(corner.x + screen.width - size.width - 24.0, corner.y + screen.height - size.height - 72.0));
            }
        } else {
            w.set_min_inner_size(Some(LogicalSize::new(560, 380)));
            if let Some((size, place, large)) = self.before.take() {
                let _ = w.request_inner_size(size);
                w.set_outer_position(place);
                w.set_maximized(large);
            }
        }
    }

    fn close(&mut self, events: &ActiveEventLoop) {
        self.app.remember();
        self.app.save();
        if self.app.is_video() || !self.app.player.is_playing() {
            return events.exit();
        }
        // Music goes on. The icon near the clock brings the window back.
        self.hidden = Some(Instant::now());
        if let Some(s) = &self.shown {
            s.window.set_visible(false);
        }
        if self.tray.is_none() {
            self.tray = self.make_tray();
        }
    }

    fn make_tray(&self) -> Option<tray_icon::TrayIcon> {
        use tray_icon::{
            menu::{Menu, MenuEvent, MenuItem},
            MouseButton as Button, MouseButtonState, TrayIconBuilder, TrayIconEvent,
        };
        let (show, quit) = (MenuItem::new("Open Kinoro", true, None), MenuItem::new("Quit", true, None));
        let menu = Menu::new();
        menu.append_items(&[&show, &quit]).ok()?;
        let (t, id) = (self.tell.clone(), quit.id().clone());
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| drop(t.send_event(if e.id == id { Told::Quit } else { Told::Show })))));
        let t = self.tell.clone();
        TrayIconEvent::set_event_handler(Some(move |e| {
            if let TrayIconEvent::Click { button: Button::Left, button_state: MouseButtonState::Up, .. } = e {
                let _ = t.send_event(Told::Show);
            }
        }));
        let picture = image::load_from_memory(include_bytes!("../packaging/icon32.png")).ok()?.into_rgba8();
        let icon = tray_icon::Icon::from_rgba(picture.into_raw(), 32, 32).ok()?;
        TrayIconBuilder::new().with_menu(Box::new(menu)).with_menu_on_left_click(false).with_tooltip("Kinoro").with_icon(icon).build().ok()
    }

    fn show(&mut self) {
        (self.hidden, self.tray) = (None, None);
        if let Some(s) = &self.shown {
            s.window.set_visible(true);
            s.window.set_minimized(false);
            s.window.focus_window();
        }
    }

    fn soon(&mut self, at: Instant) {
        self.next = Some(self.next.map_or(at, |n| n.min(at)));
    }
}

impl ApplicationHandler<Told> for Main {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.shown.is_some() {
            return;
        }
        self.shown = self.make_window(events);
        if self.shown.is_none() {
            return events.exit();
        }
        self.draw(events);
        self.app.look_through_folders();
        self.app.ask_the_internet();
    }

    fn user_event(&mut self, events: &ActiveEventLoop, t: Told) {
        match t {
            Told::Redraw(at) => {
                self.stale_at = Some(self.stale_at.map_or(at, |s| s.min(at)));
                return self.soon(at);
            }
            Told::Picture => return self.soon(Instant::now()),
            Told::Quit => return events.exit(),
            Told::Show => self.show(),
            Told::Files(f) => {
                self.show();
                self.app.open(&f);
            }
            t => self.app.told(t),
        }
        self.stale = true;
        self.soon(Instant::now());
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, e: WindowEvent) {
        match &e {
            WindowEvent::CloseRequested => return self.close(events),
            WindowEvent::RedrawRequested => {
                self.stale = true;
                return self.draw(events);
            }
            WindowEvent::DroppedFile(p) => {
                // Several files come one by one.
                self.dropped.0.push(p.clone());
                self.dropped.1 = Instant::now();
                return self.soon(Instant::now() + Duration::from_millis(60));
            }
            WindowEvent::Resized(size) => {
                if let Some(s) = self.shown.as_ref().filter(|s| size.width > 0 && s.visible && !s.window.is_maximized()) {
                    let l = size.to_logical::<u32>(s.window.scale_factor());
                    if !self.app.full && !self.app.mini {
                        self.app.change(|s| s.size = (l.width, l.height));
                    }
                }
                return self.draw(events);
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button, .. } => match button {
                MouseButton::Back => self.app.watching = false,
                MouseButton::Forward => self.app.watching = true,
                _ => {}
            },
            _ => {}
        }
        let Some(s) = &mut self.shown else { return };
        if s.input.on_window_event(&s.window, &e).repaint {
            self.stale = true;
            self.soon(Instant::now());
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let now = Instant::now();
        if !self.dropped.0.is_empty() && self.dropped.1.elapsed() >= Duration::from_millis(50) {
            let files = std::mem::take(&mut self.dropped.0);
            self.app.open(&files);
            self.next = Some(now);
        }
        if self.hidden.is_some_and(|h| h.elapsed() > Duration::from_secs(600)) && !self.app.player.is_playing() {
            events.exit();
        }
        if self.next.is_some_and(|n| n <= now) {
            self.draw(events);
        }
        events.set_control_flow(match self.next {
            // Otherwise it would end only when something else happens.
            _ if events.exiting() => ControlFlow::Poll,
            Some(n) => ControlFlow::WaitUntil(n),
            None if self.hidden.is_some() => ControlFlow::WaitUntil(now + Duration::from_secs(30)),
            None => ControlFlow::Wait,
        });
    }
}
