//! Installation to LocalAppData, shortcuts, removal, a single running copy.
use crate::lang::{fill, to_russian, tr};
use crate::win::message_box;
use crate::{autostart, APP_NAME, MAIN_CLASS, OVERVIEW_ARG, WELCOME_ARG};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};
use windows::core::{w, Interface, GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER,
};
use windows::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, CREATE_NO_WINDOW, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::Shell::{
    FOLDERID_LocalAppData, FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, ShellLink,
    KF_FLAG_DEFAULT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn known_folder(id: &GUID) -> PathBuf {
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).expect("known folder");
        let text = path.to_string().unwrap_or_default();
        CoTaskMemFree(Some(path.0 as _));
        PathBuf::from(text)
    }
}

fn install_dir() -> PathBuf {
    known_folder(&FOLDERID_LocalAppData).join("VirtualDesktopSwitcher")
}

fn installed_exe() -> PathBuf {
    install_dir().join("VirtualDesktopSwitcher.exe")
}

fn menu_dir() -> PathBuf {
    known_folder(&FOLDERID_Programs).join("Virtual Desktop Switcher")
}

fn current_exe() -> PathBuf {
    env::current_exe().unwrap_or_default()
}

pub fn is_installed_copy() -> bool {
    let lower = |path: PathBuf| path.to_string_lossy().to_lowercase();
    lower(current_exe()) == lower(installed_exe())
}

// ---- The copy that is already running ----

pub fn running_copy() -> Option<HWND> {
    unsafe { FindWindowW(MAIN_CLASS, PCWSTR::null()).ok() }
}

/// Ask the running copy to open the settings or the overview. false — it does not answer
pub fn ask(running: HWND, message: u32) -> bool {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(running, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let (wp, lp) = (WPARAM(0), LPARAM(0));
        SendMessageTimeoutW(running, message, wp, lp, SMTO_ABORTIFHUNG, 3000, None).0 != 0
    }
}

/// Close the running copy and wait until it exits. The second search is for version 0.1
/// on AutoHotkey: its main window is named after the path of the exe
pub fn close_running_copy() {
    let old_title = HSTRING::from(installed_exe().as_os_str());
    unsafe {
        close_and_wait(running_copy());
        close_and_wait(FindWindowW(w!("AutoHotkey"), &old_title).ok());
    }
}

unsafe fn close_and_wait(window: Option<HWND>) {
    let Some(hwnd) = window else { return };
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let process = OpenProcess(PROCESS_SYNCHRONIZE, false, pid);
    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
    if let Ok(process) = process {
        WaitForSingleObject(process, 5000);
        let _ = CloseHandle(process);
    }
}

pub fn start_self(arg: &str) {
    let _ = Command::new(current_exe()).arg(arg).spawn();
}

// ---- Installation ----

pub fn create_shortcut(
    link: &Path,
    target: &Path,
    args: &str,
    description: &str,
) -> windows::core::Result<()> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(&HSTRING::from(target.as_os_str()))?;
        if let Some(dir) = target.parent() {
            shell.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        shell.SetArguments(&HSTRING::from(args))?;
        shell.SetDescription(&HSTRING::from(description))?;
        shell.cast::<IPersistFile>()?.Save(&HSTRING::from(link.as_os_str()), true)
    }
}

/// The downloaded exe was started: copy it to LocalAppData, make shortcuts, start the copy
pub fn install() {
    let (dir, exe) = (install_dir(), installed_exe());
    let first_time = !exe.exists();
    if let Err(error) = fs::create_dir_all(&dir).and_then(|_| fs::copy(current_exe(), &exe)) {
        message_box(&fill("Could not install the program:\n{}", &[&error]), APP_NAME, MB_ICONERROR);
        return;
    }
    // left from version 0.1, the new program does not need it
    let _ = fs::remove_file(dir.join("VirtualDesktopAccessor.dll"));

    // autostart that was turned off stays off after an update
    if first_time || autostart::is_enabled() {
        autostart::enable(&exe);
    }
    let menu = menu_dir();
    if fs::create_dir_all(&menu).is_ok() {
        let _ = create_shortcut(&menu.join("Virtual Desktop Switcher.lnk"), &exe, "", APP_NAME);
        let overview = ("Desktop overview", OVERVIEW_ARG, tr("All desktops and windows on one screen"));
        let uninstall = ("Uninstall Virtual Desktop Switcher", "/uninstall", tr("Uninstall Virtual Desktop Switcher"));
        for (name, arg, description) in [overview, uninstall] {
            let link = |name: &str| menu.join(format!("{name}.lnk"));
            // the language may have changed since the last time
            for other in [name, to_russian(name)].into_iter().filter(|other| *other != tr(name)) {
                let _ = fs::remove_file(link(other));
            }
            let _ = create_shortcut(&link(tr(name)), &exe, arg, description);
        }
    }
    let _ = Command::new(exe).args(first_time.then_some(WELCOME_ARG)).spawn();
}

pub fn set_autostart(on: bool) {
    if on {
        autostart::enable(&current_exe());
    } else {
        autostart::disable();
    }
}

/// Removal: VirtualDesktopSwitcher.exe /uninstall
pub fn uninstall() {
    autostart::disable();
    let _ = fs::remove_dir_all(menu_dir());
    message_box(tr("Virtual Desktop Switcher is removed."), tr("Uninstall"), MB_ICONINFORMATION);
    if !is_installed_copy() {
        return;
    }
    // A running exe cannot be deleted from inside, so cmd deletes it after the exit
    // (two tries with a pause in case an antivirus or the system still holds the file)
    let (dir, exe) = (install_dir(), installed_exe());
    let script = format!(
        r#"/d /c "ping -n 2 127.0.0.1 >nul & del /f /q "{exe}" 2>nul & ping -n 2 127.0.0.1 >nul & del /f /q "{exe}" 2>nul & rd /s /q "{dir}"""#,
        exe = exe.display(),
        dir = dir.display(),
    );
    let _ = Command::new("cmd.exe")
        .raw_arg(script)
        .current_dir(env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn();
}
