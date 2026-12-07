//! "Start with Windows", through a Task Scheduler logon task.
//!
//! Programs in the registry Run key are started only once the desktop has
//! loaded, behind every other startup app: on a cold boot that was about 20 s
//! after sign-in, with the native taskbar showing the whole time. A logon task
//! starts as the user signs in, alongside Explorer. The task is created for the
//! current user only, so no administrator rights are needed.
//!
//! Older versions used the Run key (tauri-plugin-autostart); an entry found
//! there is moved to the task.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ,
};

const RUN_KEY: PCWSTR = windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
/// The value name tauri-plugin-autostart used: the product name.
const VALUE_NAME: PCWSTR = windows::core::w!("bloom");
const TASK_NAME: &str = "Bloom";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn read_run_entry() -> Option<String> {
    let mut size = 0u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE_NAME,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
        .ok()
        .ok()?;
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE_NAME,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
        .ok()
        .ok()?;
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

fn delete_run_entry() {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE_NAME);
    }
}

fn schtasks(args: &[&str]) -> Option<std::process::Output> {
    Command::new("schtasks.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
}

/// The program the logon task starts, or `None` when there is no task.
fn task_program() -> Option<String> {
    let output = schtasks(&["/Query", "/TN", TASK_NAME, "/XML"])?;
    if !output.status.success() {
        return None;
    }
    command_in_task_xml(&String::from_utf8_lossy(&output.stdout))
}

fn command_in_task_xml(xml: &str) -> Option<String> {
    let start = xml.find("<Command>")? + "<Command>".len();
    let end = start + xml[start..].find("</Command>")?;
    Some(xml_unescape(xml[start..end].trim().trim_matches('"')))
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn xml_unescape(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn task_xml(user: &str, exe: &Path) -> String {
    let user = xml_escape(user);
    let exe = xml_escape(&exe.to_string_lossy());
    // Priority 4 is a normal-priority process; the Task Scheduler default (7)
    // starts it below normal. Battery limits and the 72-hour time limit are
    // off so a laptop on battery starts Bloom and keeps it running.
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Starts Bloom when you sign in.</Description></RegistrationInfo>
  <Triggers>
    <LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
  </Settings>
  <Actions Context="Author">
    <Exec><Command>"{exe}"</Command></Exec>
  </Actions>
</Task>
"#
    )
}

fn current_user() -> Option<String> {
    let name = std::env::var("USERNAME").ok()?;
    Some(match std::env::var("USERDOMAIN") {
        Ok(domain) if !domain.is_empty() => format!("{domain}\\{name}"),
        _ => name,
    })
}

fn create_task(exe: &Path) -> Result<(), String> {
    let user = current_user().ok_or("no user name")?;
    // schtasks reads the file in the encoding its declaration names.
    let mut bytes = vec![0xFF, 0xFE];
    for unit in task_xml(&user, exe).encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let file = std::env::temp_dir().join(format!("bloom-task-{}.xml", std::process::id()));
    std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
    let output = schtasks(&[
        "/Create",
        "/TN",
        TASK_NAME,
        "/XML",
        &file.to_string_lossy(),
        "/F",
    ]);
    let _ = std::fs::remove_file(&file);
    match output {
        Some(out) if out.status.success() => Ok(()),
        Some(out) => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
        None => Err("schtasks did not run".into()),
    }
}

fn is_enabled() -> bool {
    task_program().is_some() || read_run_entry().is_some()
}

fn enable() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    create_task(&exe)?;
    delete_run_entry();
    Ok(())
}

fn disable() {
    let _ = schtasks(&["/Delete", "/TN", TASK_NAME, "/F"]);
    delete_run_entry();
}

/// The installed copy has the installer's uninstall.exe beside it. Builds run
/// from a source tree never take "start with Windows" over.
fn is_installed_copy(exe: &Path) -> bool {
    exe.parent()
        .is_some_and(|dir| dir.join("uninstall.exe").is_file())
}

/// When "start with Windows" is on, makes the installed Bloom start from the
/// logon task: moves an old Run-key entry over, and repoints a task that
/// starts another copy.
pub fn repair() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if !is_installed_copy(&exe) {
        return;
    }
    let run_entry = read_run_entry();
    let task = task_program();
    let task_ok = task
        .as_deref()
        .is_some_and(|program| program.eq_ignore_ascii_case(&exe.to_string_lossy()));
    if task_ok && run_entry.is_none() {
        return;
    }
    if run_entry.is_none() && task.is_none() {
        return;
    }
    let result = create_task(&exe);
    if result.is_ok() {
        delete_run_entry();
    }
    crate::diagnostics::record(
        "startup_entry",
        &format!("moved to logon task (run={run_entry:?} task={task:?}) result={result:?}"),
    );
}

#[tauri::command]
pub async fn autostart_is_enabled() -> bool {
    tauri::async_runtime::spawn_blocking(is_enabled)
        .await
        .unwrap_or(false)
}

#[tauri::command]
pub async fn autostart_set(enabled: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if enabled {
            enable()
        } else {
            disable();
            Ok(())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_command_back_from_task_xml() {
        let xml = task_xml(r"PC\me", Path::new(r"C:\A & B\bloom.exe"));
        assert_eq!(
            command_in_task_xml(&xml).as_deref(),
            Some(r"C:\A & B\bloom.exe")
        );
    }

    #[test]
    fn no_command_in_other_output() {
        assert_eq!(command_in_task_xml("ERROR: not found"), None);
    }
}
