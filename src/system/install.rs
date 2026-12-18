//! Kinoro is one file that installs itself: into the user's own programs folder, with a Start menu entry, an
//! entry in the list of installed apps, and as a choice for "Open with". No administrator is needed.

use crate::{
    player::{kinds, SONGS},
    settings::Settings,
    win,
};
use std::{
    io,
    path::{Path, PathBuf},
    sync::OnceLock,
};
use windows::{
    core::{w, Interface, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Storage::Packaging::Appx::{GetCurrentApplicationUserModelId, GetCurrentPackagePath},
        System::{
            Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED},
            Registry::*,
        },
        UI::Shell::{IShellLinkW, SHChangeNotify, ShellLink, SHCNE_ASSOCCHANGED, SHCNF_IDLIST},
    },
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const APPS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Kinoro";
/// Makes "kinoro" work in the Run dialog, and tells Swoop where this is.
const RUN_NAME: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\Kinoro.exe";
/// Swoop up to 0.6.1 knows only this name.
const OLD_RUN_NAME: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\SwoopPlayer.exe";
const ABOUT: &str = "Software\\Kinoro";
const CHOICES: PCWSTR = w!("Software\\RegisteredApplications");
const VIDEO: &str = "Kinoro.Video";
const SONG: &str = "Kinoro.Song";

fn folder() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("Programs").join("Kinoro"))
}

fn shortcut() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("Microsoft/Windows/Start Menu/Programs/Kinoro.lnk"))
}

fn here() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

/// Installed by the Microsoft Store, which also updates and removes it. Being started by another app from there does not
/// count, although Windows then passes the name of that one on.
pub fn from_store() -> bool {
    static STORE: OnceLock<bool> = OnceLock::new();
    *STORE.get_or_init(|| {
        let (mut buf, mut n) = ([0u16; 1024], 1024);
        let r = unsafe { GetCurrentPackagePath(&mut n, Some(PWSTR(buf.as_mut_ptr()))) };
        let folder = PathBuf::from(String::from_utf16_lossy(&buf[..(n as usize).clamp(1, 1024) - 1]));
        r.is_ok() && here().is_some_and(|h| h.parent() == Some(&folder))
    })
}

pub fn is_installed_copy() -> bool {
    from_store() || matches!((here(), folder()), (Some(h), Some(f)) if h.parent() == Some(&f))
}

fn installed_version() -> Option<String> {
    let mut buf = [0u16; 64];
    let mut n = size_of_val(&buf) as u32;
    let key = HSTRING::from(APPS);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, w!("DisplayVersion"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut n)) };
    r.is_ok().then(|| String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]))
}

/// Whether this file is an update for the installed one.
pub fn is_update() -> bool {
    !is_installed_copy() && installed_version().is_some_and(|v| crate::net::newer(VERSION, &v))
}

pub fn is_installed() -> bool {
    from_store() || folder().is_some_and(|f| f.join("Kinoro.exe").is_file())
}

fn set(key: &str, name: PCWSTR, value: &str) -> io::Result<()> {
    let v = HSTRING::from(value);
    let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), name, REG_SZ.0, Some(v.as_ptr() as _), (v.len() as u32 + 1) * 2) };
    r.ok().map_err(io::Error::other)
}

fn make_shortcut(exe: &Path, at: &Path) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe))?;
        link.SetDescription(w!("Play videos and music"))?;
        link.SetIconLocation(&HSTRING::from(exe), 0)?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(at), true)
    }
}

/// Let Windows offer this program for videos and songs. Which one opens them stays the user's choice.
fn offer_for_files(exe: &str) -> io::Result<()> {
    for (id, name) in [(VIDEO, "Video"), (SONG, "Song")] {
        let key = format!("Software\\Classes\\{id}");
        set(&key, PCWSTR::null(), name)?;
        set(&format!("{key}\\DefaultIcon"), PCWSTR::null(), &format!("{exe},0"))?;
        set(&format!("{key}\\shell\\open\\command"), PCWSTR::null(), &format!("\"{exe}\" \"%1\""))?;
    }
    let about = format!("{ABOUT}\\Capabilities");
    set(&about, w!("ApplicationName"), "Kinoro")?;
    set(&about, w!("ApplicationDescription"), "Plays videos and music")?;
    for kind in kinds() {
        let id = if SONGS.contains(&kind) { SONG } else { VIDEO };
        set(&format!("{about}\\FileAssociations"), PCWSTR(HSTRING::from(format!(".{kind}")).as_ptr()), id)?;
        set(&format!("Software\\Classes\\.{kind}\\OpenWithProgids"), PCWSTR(HSTRING::from(id).as_ptr()), "")?;
    }
    set("Software\\RegisteredApplications", w!("Kinoro"), &about)?;
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    Ok(())
}

/// Until 0.1.0 Kinoro was called Swoop Player. Remove that one, after its settings have come along.
fn remove_old_name() {
    let Some(old) = dirs::data_local_dir().map(|d| d.join("Programs").join("Swoop Player").join("SwoopPlayer.exe")) else { return };
    // Tests have settings of their own, which the old one would not look at.
    if Settings::is_separate() || !old.is_file() {
        return;
    }
    let _ = Settings::load();
    if let Ok(mut c) = std::process::Command::new(&old).args(["--uninstall", "--quiet"]).spawn() {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while matches!(c.try_wait(), Ok(None)) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

/// Copy this file to the programs folder and tell Windows about it. Returns the installed file.
pub fn install() -> io::Result<PathBuf> {
    if from_store() {
        return Err(io::Error::other("the Microsoft Store has installed it"));
    }
    remove_old_name();
    let (from, to) = (here().ok_or(io::ErrorKind::NotFound)?, folder().ok_or(io::ErrorKind::NotFound)?);
    std::fs::create_dir_all(&to)?;
    let exe = to.join("Kinoro.exe");
    if from != exe {
        // A running program can be renamed, but not replaced.
        let old = to.join("Kinoro.old.exe");
        let _ = std::fs::remove_file(&old);
        if exe.exists() {
            std::fs::rename(&exe, &old)?;
        }
        std::fs::copy(&from, &exe)?;
        let _ = std::fs::remove_file(&old);
    }
    make_shortcut(&exe, &shortcut().ok_or(io::ErrorKind::NotFound)?).map_err(io::Error::other)?;
    let path = exe.display().to_string();
    let size = exe.metadata().map_or(0, |m| m.len() / 1024) as u32;
    for (name, value) in [
        (w!("DisplayName"), "Kinoro".to_string()),
        (w!("DisplayVersion"), VERSION.into()),
        (w!("Publisher"), "Swoop".into()),
        (w!("DisplayIcon"), path.clone()),
        (w!("InstallLocation"), to.display().to_string()),
        (w!("UninstallString"), format!("\"{path}\" --uninstall")),
        (w!("QuietUninstallString"), format!("\"{path}\" --uninstall --quiet")),
    ] {
        set(APPS, name, &value)?;
    }
    for (name, value) in [(w!("EstimatedSize"), size), (w!("NoModify"), 1), (w!("NoRepair"), 1)] {
        let _ = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(APPS), name, REG_DWORD.0, Some(&value as *const u32 as _), 4) };
    }
    set(RUN_NAME, PCWSTR::null(), &path)?;
    set(OLD_RUN_NAME, PCWSTR::null(), &path)?;
    offer_for_files(&path)?;
    Ok(exe)
}

/// Start the installed copy. It waits until this one is gone.
pub fn hand_over(exe: &Path) -> io::Result<()> {
    std::process::Command::new(exe).args(["--after", &std::process::id().to_string()]).spawn().map(drop)
}

/// Remove everything `install` made, and the settings. Videos and songs stay.
pub fn uninstall(quiet: bool) {
    if from_store() {
        return;
    }
    let sure = quiet
        || rfd::MessageDialog::new()
            .set_title("Uninstall Kinoro")
            .set_description("Remove Kinoro from this computer? Your videos and songs stay.")
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes;
    if !sure {
        return;
    }
    if !Settings::is_separate() {
        win::ask_to_quit();
    }
    let _ = shortcut().map(std::fs::remove_file);
    let classes = [VIDEO, SONG].map(|id| format!("Software\\Classes\\{id}"));
    for key in [APPS, RUN_NAME, OLD_RUN_NAME, ABOUT].into_iter().chain(classes.iter().map(String::as_str)) {
        let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) };
    }
    for kind in kinds() {
        let id = if SONGS.contains(&kind) { SONG } else { VIDEO };
        let key = HSTRING::from(format!("Software\\Classes\\.{kind}\\OpenWithProgids"));
        let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &HSTRING::from(id)) };
    }
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, CHOICES, w!("Kinoro"));
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
    for name in ["settings.json", "library.json"] {
        let _ = Settings::path().map(|p| std::fs::remove_file(p.with_file_name(name)));
    }
    let _ = Settings::path().and_then(|p| Some(std::fs::remove_dir(p.parent()?))); // only if nothing else is in it
    if !Settings::is_separate() {
        crate::speech::remove();
    }
    // ffmpeg is shared with Swoop, and stays for it.
    // A program cannot delete itself, so a command does it a moment later. Only the two files that are ours
    // go, and then the folder if it is empty.
    if let Some(f) = folder().filter(|_| is_installed_copy()) {
        use std::os::windows::process::CommandExt;
        let f = f.display();
        let line = format!("/d /c ping -n 3 127.0.0.1 >nul & del \"{f}\\Kinoro.exe\" \"{f}\\Kinoro.old.exe\" & rmdir \"{f}\"");
        let _ = std::process::Command::new("cmd").raw_arg(line).current_dir(std::env::temp_dir()).creation_flags(0x0800_0000).spawn();
    }
}

/// The page of Windows where the user chooses which program opens what.
pub fn choose_default() {
    let mut page = "ms-settings:defaultapps?registeredAppUser=Kinoro".to_string();
    if from_store() {
        let (mut buf, mut n) = ([0u16; 256], 256);
        if unsafe { GetCurrentApplicationUserModelId(&mut n, Some(PWSTR(buf.as_mut_ptr()))) }.is_ok() {
            page = format!("ms-settings:defaultapps?registeredAUMID={}", String::from_utf16_lossy(&buf[..n as usize - 1]));
        }
    }
    let _ = std::process::Command::new("explorer").arg(page).spawn();
}
