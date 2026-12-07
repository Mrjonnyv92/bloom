//! Keeps "start with Windows" pointing at the Bloom that's installed. The
//! entry holds the path of whichever copy turned it on, so a development
//! build, or an install that moved, would otherwise be what Windows starts.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const RUN_KEY: PCWSTR = windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
/// The value name tauri-plugin-autostart uses: the product name.
const VALUE_NAME: PCWSTR = windows::core::w!("bloom");

fn read_entry() -> Option<String> {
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

/// The program an entry starts, without quotes or arguments.
fn entry_program(entry: &str) -> &str {
    let entry = entry.trim();
    match entry.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(rest),
        None => entry.split(" --").next().unwrap_or(entry).trim(),
    }
}

fn points_at(entry: &str, exe: &std::path::Path) -> bool {
    entry_program(entry).eq_ignore_ascii_case(&exe.to_string_lossy())
}

/// When "start with Windows" is on and starts another copy of Bloom, makes it
/// start this one, if this is the installed copy (the installer puts
/// uninstall.exe beside it). Builds run from a source tree never take it over.
pub fn repair() {
    let (Some(entry), Ok(exe)) = (read_entry(), std::env::current_exe()) else {
        return;
    };
    let installed = exe
        .parent()
        .is_some_and(|dir| dir.join("uninstall.exe").is_file());
    if !installed || points_at(&entry, &exe) {
        return;
    }
    let value = HSTRING::from(format!("\"{}\"", exe.display()));
    let bytes = (value.len() + 1) * 2;
    let written = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE_NAME,
            REG_SZ.0,
            Some(value.as_ptr() as *const _),
            bytes as u32,
        )
    };
    crate::diagnostics::record(
        "startup_entry",
        &format!("repointed from {entry} ok={}", written.is_ok()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn reads_the_program_from_an_entry() {
        assert_eq!(
            entry_program(r#""C:\A B\bloom.exe" --minimized"#),
            r"C:\A B\bloom.exe"
        );
        assert_eq!(entry_program(r"C:\x\bloom.exe"), r"C:\x\bloom.exe");
        assert_eq!(entry_program(r"C:\x\bloom.exe --flag"), r"C:\x\bloom.exe");
    }

    #[test]
    fn matches_this_exe_ignoring_case_and_quotes() {
        let exe = Path::new(r"C:\Users\me\AppData\Local\bloom\bloom.exe");
        assert!(points_at(
            r#""c:\users\me\appdata\local\bloom\bloom.exe""#,
            exe
        ));
        assert!(!points_at(
            r"C:\Users\me\.bloom-target\debug\bloom.exe",
            exe
        ));
    }
}
