//! Установка в LocalAppData, ярлыки, удаление, единственный экземпляр.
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

// ---- Уже запущенная копия ----

pub fn running_copy() -> Option<HWND> {
    unsafe { FindWindowW(MAIN_CLASS, PCWSTR::null()).ok() }
}

/// Попросить работающую копию открыть настройки или обзор. false — она не отвечает
pub fn ask(running: HWND, message: u32) -> bool {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(running, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let (wp, lp) = (WPARAM(0), LPARAM(0));
        SendMessageTimeoutW(running, message, wp, lp, SMTO_ABORTIFHUNG, 3000, None).0 != 0
    }
}

/// Закрыть запущенную копию и дождаться её выхода. Второй поиск — версия 0.1
/// на AutoHotkey: её главное окно названо по пути к exe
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

// ---- Установка ----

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

/// Запуск скачанного exe: копия в LocalAppData, ярлыки, старт копии
pub fn install() {
    let (dir, exe) = (install_dir(), installed_exe());
    let first_time = !exe.exists();
    if let Err(error) = fs::create_dir_all(&dir).and_then(|_| fs::copy(current_exe(), &exe)) {
        message_box(&format!("Не удалось установить программу:\n{error}"), APP_NAME, MB_ICONERROR);
        return;
    }
    // осталась от версии 0.1, новой программе не нужна
    let _ = fs::remove_file(dir.join("VirtualDesktopAccessor.dll"));

    // при обновлении выключенный автозапуск остаётся выключенным
    if first_time || autostart::is_enabled() {
        autostart::enable(&exe);
    }
    let menu = menu_dir();
    if fs::create_dir_all(&menu).is_ok() {
        let _ = create_shortcut(&menu.join("Virtual Desktop Switcher.lnk"), &exe, "", APP_NAME);
        let _ = create_shortcut(&menu.join("Обзор столов.lnk"), &exe, OVERVIEW_ARG, "Все столы и окна на одном экране");
        let _ = create_shortcut(&menu.join("Удалить.lnk"), &exe, "/uninstall", "Удалить Virtual Desktop Switcher");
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

/// Удаление: VirtualDesktopSwitcher.exe /uninstall
pub fn uninstall() {
    autostart::disable();
    let _ = fs::remove_dir_all(menu_dir());
    message_box("Virtual Desktop Switcher удалён.", "Удаление", MB_ICONINFORMATION);
    if !is_installed_copy() {
        return;
    }
    // Работающий exe нельзя удалить изнутри — доудаляет cmd после выхода
    // (две попытки с паузой на случай, если файл ещё занят антивирусом/системой)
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
