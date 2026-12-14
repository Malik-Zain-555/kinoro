//! Small pieces of Windows: one running copy, media keys, the title bar, keeping the screen on.

use crate::Told;
use std::path::{Path, PathBuf};
use windows::{
    core::{factory, w, BOOL, HSTRING, PCWSTR},
    Foundation::{TimeSpan, TypedEventHandler},
    Media::{
        MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls, SystemMediaTransportControlsButton as Button,
        SystemMediaTransportControlsTimelineProperties,
    },
    Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM},
        Globalization::{GetLocaleInfoEx, LOCALE_SENGLISHLANGUAGENAME},
        Graphics::Dwm::*,
        System::{
            DataExchange::COPYDATASTRUCT,
            LibraryLoader::GetModuleHandleW,
            Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED},
            Threading::{CreateMutexW, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
            WinRT::ISystemMediaTransportControlsInterop,
        },
        UI::WindowsAndMessaging::*,
    },
};

const INBOX: PCWSTR = w!("SwoopPlayerInbox");
const QUIT: u32 = WM_APP + 1;

fn inbox() -> Option<HWND> {
    unsafe { FindWindowExW(Some(HWND_MESSAGE), None, INBOX, PCWSTR::null()) }.ok()
}

/// False if the player is running already. That copy then gets the files.
pub fn first_copy(files: &[PathBuf]) -> bool {
    unsafe {
        let made = CreateMutexW(None, false, w!("swoop-player-running"));
        if made.is_err() || GetLastError() != ERROR_ALREADY_EXISTS {
            return true; // the handle stays open until the process ends
        }
        // The other copy may have started only a moment ago.
        for _ in 0..50 {
            let Some(h) = inbox() else {
                std::thread::sleep(std::time::Duration::from_millis(40));
                continue;
            };
            let full: Vec<PathBuf> = files.iter().map(|f| std::path::absolute(f).unwrap_or(f.clone())).collect();
            let text = serde_json::to_vec(&full).unwrap_or_default();
            let data = COPYDATASTRUCT { dwData: 1, cbData: text.len() as u32, lpData: text.as_ptr() as _ };
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            SendMessageW(h, WM_COPYDATA, Some(WPARAM(0)), Some(LPARAM(&data as *const _ as _)));
            return false;
        }
        true
    }
}

/// A window nobody sees, where other copies leave their files.
pub fn listen(tell: impl Fn(Told) + Send + 'static) {
    type Tell = Box<dyn Fn(Told)>;
    unsafe extern "system" fn got(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        let tell = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Tell;
        if tell.is_null() {
            return DefWindowProcW(h, m, w, l);
        }
        match m {
            WM_COPYDATA => {
                let d = &*(l.0 as *const COPYDATASTRUCT);
                if d.dwData == 1 && !d.lpData.is_null() {
                    let text = std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize);
                    (*tell)(Told::Files(serde_json::from_slice(text).unwrap_or_default()));
                }
                LRESULT(1)
            }
            QUIT => {
                (*tell)(Told::Quit);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, w, l),
        }
    }
    std::thread::spawn(move || unsafe {
        let module = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
        let class = WNDCLASSW { lpfnWndProc: Some(got), hInstance: module, lpszClassName: INBOX, ..Default::default() };
        RegisterClassW(&class);
        let Ok(h) = CreateWindowExW(Default::default(), INBOX, PCWSTR::null(), Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(module), None)
        else {
            return;
        };
        let tell: Tell = Box::new(tell);
        SetWindowLongPtrW(h, GWLP_USERDATA, Box::into_raw(Box::new(tell)) as _);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
}

/// Have a running copy end, and give it time for that.
pub fn ask_to_quit() {
    let Some(h) = inbox() else { return };
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = PostMessageW(Some(h), QUIT, WPARAM(0), LPARAM(0));
        wait_for(pid, 5000);
    }
}

pub fn wait_for(pid: u32, ms: u32) {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return };
        WaitForSingleObject(h, ms);
        let _ = CloseHandle(h);
    }
}

pub fn title_bar(h: HWND, color: [u8; 3]) {
    let color = u32::from_le_bytes([color[0], color[1], color[2], 0]);
    let dark = BOOL::from(true);
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(h, DWMWA_CAPTION_COLOR, &color as *const _ as _, 4);
    }
}

/// No screen saver during a video, and no sleep during music. Counts for the thread that calls it.
pub fn stay_awake(screen: bool, computer: bool) {
    let mut s = ES_CONTINUOUS;
    if screen {
        s |= ES_DISPLAY_REQUIRED;
    }
    if screen || computer {
        s |= ES_SYSTEM_REQUIRED;
    }
    unsafe { SetThreadExecutionState(s) };
}

/// Open the folder with the file selected.
pub fn reveal(p: &Path) {
    use std::os::windows::process::CommandExt;
    // Explorer wants the quotes around the path only.
    let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", p.display())).spawn();
}

/// Files name languages with two or with three letters. Windows knows the two.
const SHORT: &str = "ara ar ben bn bul bg cat ca ces cs cze cs chi zh zho zh dan da deu de ger de ell el gre el eng en est et fas fa per fa fin fi \
    fil fil fra fr fre fr guj gu heb he hin hi hrv hr hun hu ind id isl is ita it jpn ja kan kn kor ko lav lv lit lt mal ml mar mr may ms msa ms \
    nep ne nld nl dut nl nor no nob nb pan pa pol pl por pt pus ps ron ro rum ro rus ru slk sk slo sk slv sl snd sd spa es srp sr swe sv \
    tam ta tel te tha th tur tr ukr uk urd ur uzb uz vie vi";

/// "ur" or "urd" as "Urdu". Anything unknown stays as it is.
pub fn language(code: &str) -> String {
    let mut pairs = SHORT.split_whitespace();
    while let (Some(long), Some(short)) = (pairs.next(), pairs.next()) {
        if long == code {
            return language(short);
        }
    }
    let mut buf = [0u16; 85];
    let n = unsafe { GetLocaleInfoEx(&HSTRING::from(code), LOCALE_SENGLISHLANGUAGENAME, Some(&mut buf)) };
    let name = String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)]);
    if name.is_empty() || name.starts_with("Unknown") { code.into() } else { name }
}

/// The media keys, and the small player that Windows shows with the volume.
pub struct MediaKeys(SystemMediaTransportControls);

impl MediaKeys {
    pub fn new(h: HWND, tell: impl Fn(Told) + Send + Sync + 'static) -> windows::core::Result<MediaKeys> {
        let c: SystemMediaTransportControls =
            unsafe { factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?.GetForWindow(h)? };
        c.SetIsEnabled(true)?;
        c.SetIsPlayEnabled(true)?;
        c.SetIsPauseEnabled(true)?;
        c.SetIsNextEnabled(true)?;
        c.SetIsPreviousEnabled(true)?;
        c.SetIsStopEnabled(true)?;
        let tell = std::sync::Arc::new(tell);
        let t = tell.clone();
        c.ButtonPressed(&TypedEventHandler::new(move |_, e: windows::core::Ref<windows::Media::SystemMediaTransportControlsButtonPressedEventArgs>| {
            match e.ok()?.Button()? {
                Button::Play => t(Told::Play(true)),
                Button::Pause | Button::Stop => t(Told::Play(false)),
                Button::Next => t(Told::Skip(1)),
                Button::Previous => t(Told::Skip(-1)),
                _ => {}
            }
            Ok(())
        }))?;
        c.PlaybackPositionChangeRequested(&TypedEventHandler::new(
            move |_, e: windows::core::Ref<windows::Media::PlaybackPositionChangeRequestedEventArgs>| {
                tell(Told::Seek(e.ok()?.RequestedPlaybackPosition()?.duration as f64 / 1e7));
                Ok(())
            },
        ))?;
        Ok(MediaKeys(c))
    }

    pub fn show(&self, title: &str, artist: &str) {
        let _ = (|| {
            let d = self.0.DisplayUpdater()?;
            d.ClearAll()?;
            d.SetType(MediaPlaybackType::Music)?;
            let m = d.MusicProperties()?;
            m.SetTitle(&HSTRING::from(title))?;
            m.SetArtist(&HSTRING::from(artist))?;
            d.Update()
        })();
    }

    pub fn state(&self, playing: Option<bool>, at: f64, of: f64) {
        let _ = (|| {
            self.0.SetPlaybackStatus(match playing {
                None => MediaPlaybackStatus::Closed,
                Some(true) => MediaPlaybackStatus::Playing,
                Some(false) => MediaPlaybackStatus::Paused,
            })?;
            let t = SystemMediaTransportControlsTimelineProperties::new()?;
            let span = |s: f64| TimeSpan { duration: (s * 1e7) as i64 };
            t.SetEndTime(span(of))?;
            t.SetMaxSeekTime(span(of))?;
            t.SetPosition(span(at))?;
            self.0.UpdateTimelineProperties(&t)
        })();
    }
}

/// Let a program end together with this one, however this one ends.
pub fn tie(child: &std::process::Child) {
    use std::{os::windows::io::AsRawHandle, sync::OnceLock};
    use windows::Win32::{Foundation::HANDLE, System::JobObjects::*};
    static JOB: OnceLock<Option<isize>> = OnceLock::new();
    let job = JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(None, None).ok()?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = size_of_val(&limits) as u32;
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits as *const _ as _, size).ok()?;
        // Windows closes it with this program.
        Some(job.0 as isize)
    });
    if let Some(job) = job {
        let _ = unsafe { AssignProcessToJobObject(HANDLE(*job as _), HANDLE(child.as_raw_handle())) };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn languages_have_names() {
        for (code, name) in [("ur", "Urdu"), ("en", "English"), ("eng", "English"), ("urd", "Urdu"), ("xq", "xq")] {
            assert_eq!(super::language(code), name);
        }
    }
}
