//! Запуск при входе в Windows через Планировщик заданий.
//!
//! Папку «Автозагрузка» Windows обрабатывает в последнюю очередь: программа появлялась через
//! десятки секунд после входа. Задание стартует сразу, ещё до панели задач. Прав администратора
//! не нужно. Если Планировщик запрещён, остаётся обычный ярлык в автозагрузке.
use crate::install::{create_shortcut, known_folder};
use crate::{APP_NAME, AUTOSTART_ARG, TASK_NAME};
use std::path::{Path, PathBuf};
use std::{env, fs};
use windows::core::{Result, BSTR, VARIANT};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::UI::Shell::FOLDERID_Startup;

fn link() -> PathBuf {
    known_folder(&FOLDERID_Startup).join(format!("{TASK_NAME}.lnk"))
}

fn folder() -> Result<ITaskFolder> {
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let empty = VARIANT::default();
        service.Connect(&empty, &empty, &empty, &empty)?;
        service.GetFolder(&BSTR::from("\\"))
    }
}

fn task_exists() -> bool {
    folder().is_ok_and(|folder| unsafe { folder.GetTask(&BSTR::from(TASK_NAME)) }.is_ok())
}

pub fn is_enabled() -> bool {
    link().exists() || task_exists()
}

pub fn enable(exe: &Path) {
    if create_task(exe).is_ok() {
        let _ = fs::remove_file(link());
    } else {
        let _ = create_shortcut(&link(), exe, AUTOSTART_ARG, APP_NAME);
    }
}

pub fn disable() {
    let _ = fs::remove_file(link());
    let _ = delete_task();
}

fn delete_task() -> Result<()> {
    unsafe { folder()?.DeleteTask(&BSTR::from(TASK_NAME), 0) }
}

fn create_task(exe: &Path) -> Result<()> {
    let user = format!(
        "{}\\{}",
        env::var("USERDOMAIN").unwrap_or_default(),
        env::var("USERNAME").unwrap_or_default()
    );
    let xml = BSTR::from(task_xml(&user, &exe.to_string_lossy()));
    let empty = VARIANT::default();
    unsafe {
        folder()?.RegisterTask(
            &BSTR::from(TASK_NAME),
            &xml,
            TASK_CREATE_OR_UPDATE.0,
            &empty,
            &empty,
            TASK_LOGON_INTERACTIVE_TOKEN,
            &empty,
        )?;
    }
    Ok(())
}

/// Priority 4 — обычный приоритет; по умолчанию задания запускаются с пониженным
fn task_xml(user: &str, exe: &str) -> String {
    let escape = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let (user, exe) = (escape(user), escape(exe));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>{APP_NAME}</Description></RegistrationInfo>
  <Triggers><LogonTrigger><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author">
    <UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel>
  </Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd></IdleSettings>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author"><Exec>
    <Command>"{exe}"</Command><Arguments>{AUTOSTART_ARG}</Arguments>
  </Exec></Actions>
</Task>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

    /// Меняет настоящий Планировщик, поэтому запускается вручную: cargo test -- --ignored
    #[test]
    #[ignore]
    fn creates_and_removes_task() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        create_task(Path::new("C:\\Windows\\System32\\where.exe")).unwrap();
        assert!(task_exists());
        create_task(Path::new("C:\\Windows\\System32\\where.exe")).unwrap();
        delete_task().unwrap();
        assert!(!task_exists());
    }

    #[test]
    fn escapes_names_in_task() {
        let xml = task_xml("PC\\Том & Co", "C:\\A&B\\app.exe");
        assert!(xml.contains("<UserId>PC\\Том &amp; Co</UserId>"));
        assert!(xml.contains("<Command>\"C:\\A&amp;B\\app.exe\"</Command>"));
    }
}
