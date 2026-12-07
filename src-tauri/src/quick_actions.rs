//! The command center's quick buttons that change Windows directly instead of
//! opening Settings: power mode, dark mode, microphone mute, Do Not Disturb
//! and locking the PC.

use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD,
};

/// What `GetProcAddress` returns once unwrapped from `FARPROC`.
type RawProc = unsafe extern "system" fn() -> isize;

fn proc_in(dll: PCWSTR, name: windows::core::PCSTR, loaded: bool) -> Option<RawProc> {
    unsafe {
        let module = if loaded {
            GetModuleHandleW(dll).ok()?
        } else {
            LoadLibraryExW(dll, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?
        };
        GetProcAddress(module, name)
    }
}

// ── Power mode ──────────────────────────────────────────────────────────────
// The "Power mode" choice in Settings > System > Power: powrprof's overlay
// scheme. Balanced is the empty GUID.

const BEST_EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const BALANCED: GUID = GUID::zeroed();
const BEST_PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

type GetOverlay = unsafe extern "system" fn(*mut GUID) -> u32;
type SetOverlay = unsafe extern "system" fn(GUID) -> u32;

fn mode_name(guid: GUID) -> &'static str {
    match guid {
        BEST_EFFICIENCY => "efficiency",
        BEST_PERFORMANCE => "performance",
        _ => "balanced",
    }
}

fn mode_guid(name: &str) -> Option<GUID> {
    match name {
        "efficiency" => Some(BEST_EFFICIENCY),
        "balanced" => Some(BALANCED),
        "performance" => Some(BEST_PERFORMANCE),
        _ => None,
    }
}

/// "efficiency", "balanced" or "performance".
#[tauri::command]
pub fn get_power_mode() -> Result<String, String> {
    let get = proc_in(
        windows::core::w!("powrprof.dll"),
        windows::core::s!("PowerGetEffectiveOverlayScheme"),
        false,
    )
    .ok_or("Power modes aren't available on this PC")?;
    let get = unsafe { std::mem::transmute::<RawProc, GetOverlay>(get) };
    let mut guid = GUID::zeroed();
    match unsafe { get(&mut guid) } {
        0 => Ok(mode_name(guid).into()),
        code => Err(format!("Could not read the power mode ({code})")),
    }
}

#[tauri::command]
pub fn set_power_mode(mode: String) -> Result<(), String> {
    let guid = mode_guid(&mode).ok_or("Unknown power mode")?;
    let set = proc_in(
        windows::core::w!("powrprof.dll"),
        windows::core::s!("PowerSetActiveOverlayScheme"),
        false,
    )
    .ok_or("Power modes aren't available on this PC")?;
    let set = unsafe { std::mem::transmute::<RawProc, SetOverlay>(set) };
    match unsafe { set(guid) } {
        0 => Ok(()),
        code => Err(format!("Could not change the power mode ({code})")),
    }
}

// ── Dark mode ───────────────────────────────────────────────────────────────

const PERSONALIZE: PCWSTR =
    windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

fn read_dword(name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PERSONALIZE,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    Some(value)
}

/// Whether apps use the dark theme.
#[tauri::command]
pub fn get_dark_mode() -> bool {
    read_dword(windows::core::w!("AppsUseLightTheme")) == Some(0)
}

/// Switches apps and Windows (taskbar, Start) to dark or light, as the
/// Personalization > Colors page does, and tells open windows to repaint.
#[tauri::command]
pub fn set_dark_mode(dark: bool) -> Result<(), String> {
    let light: u32 = u32::from(!dark);
    for name in [
        windows::core::w!("AppsUseLightTheme"),
        windows::core::w!("SystemUsesLightTheme"),
    ] {
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PERSONALIZE,
                name,
                REG_DWORD.0,
                Some(&light as *const u32 as *const _),
                4,
            )
            .ok()
            .map_err(|e| e.to_string())?;
        }
    }
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    let area = windows::core::w!("ImmersiveColorSet");
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(area.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            200,
            None,
        );
    }
    Ok(())
}

// ── Microphone ──────────────────────────────────────────────────────────────

fn with_mic<T>(
    f: impl FnOnce(
        &windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume,
    ) -> windows::core::Result<T>,
) -> Result<T, String> {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eCapture, eCommunications, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let result = (|| {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumerator.GetDefaultAudioEndpoint(eCapture, eCommunications)?;
            let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
            f(&endpoint)
        })()
        .map_err(|_| "No microphone found".to_string());
        if initialized {
            CoUninitialize();
        }
        result
    }
}

/// Whether the default microphone is muted; an error when there's none.
#[tauri::command]
pub async fn get_mic_muted() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(|| {
        with_mic(|mic| unsafe { mic.GetMute() }.map(|m| m.as_bool()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn set_mic_muted(muted: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_mic(|mic| unsafe { mic.SetMute(muted, std::ptr::null()) })
    })
    .await
    .map_err(|e| e.to_string())?
}

// ── Do Not Disturb ──────────────────────────────────────────────────────────
// Windows keeps the active quiet-hours profile in a WNF state that the shell
// watches: 0 is off, 1 lets priority notifications through (Do Not Disturb).

const WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED: u64 = 0x0D83_063E_A3BF_1C75;

type QueryWnf = unsafe extern "system" fn(
    *const u64,
    *const GUID,
    *const u8,
    *mut u32,
    *mut u8,
    *mut u32,
) -> i32;
type UpdateWnf =
    unsafe extern "system" fn(*const u64, *const u8, u32, *const GUID, *const u8, u32, u32) -> i32;

fn ntdll(name: windows::core::PCSTR) -> Option<RawProc> {
    proc_in(windows::core::w!("ntdll.dll"), name, true)
}

#[tauri::command]
pub fn get_do_not_disturb() -> Result<bool, String> {
    let query =
        ntdll(windows::core::s!("NtQueryWnfStateData")).ok_or("Do Not Disturb isn't available")?;
    let query = unsafe { std::mem::transmute::<RawProc, QueryWnf>(query) };
    let (mut stamp, mut profile, mut size) = (0u32, 0u32, 4u32);
    let status = unsafe {
        query(
            &WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED,
            std::ptr::null(),
            std::ptr::null(),
            &mut stamp,
            &mut profile as *mut u32 as *mut u8,
            &mut size,
        )
    };
    if status < 0 {
        return Err(format!("Could not read Do Not Disturb ({status:#x})"));
    }
    Ok(size >= 4 && profile != 0)
}

#[tauri::command]
pub fn set_do_not_disturb(on: bool) -> Result<(), String> {
    let update =
        ntdll(windows::core::s!("NtUpdateWnfStateData")).ok_or("Do Not Disturb isn't available")?;
    let update = unsafe { std::mem::transmute::<RawProc, UpdateWnf>(update) };
    let profile: u32 = u32::from(on);
    let status = unsafe {
        update(
            &WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED,
            &profile as *const u32 as *const u8,
            4,
            std::ptr::null(),
            std::ptr::null(),
            0,
            0,
        )
    };
    if status < 0 {
        return Err(format!("Could not change Do Not Disturb ({status:#x})"));
    }
    Ok(())
}

// ── Lock ────────────────────────────────────────────────────────────────────

#[tauri::command]
pub fn lock_pc() -> Result<(), String> {
    unsafe { windows::Win32::System::Shutdown::LockWorkStation() }.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_modes_round_trip() {
        for name in ["efficiency", "balanced", "performance"] {
            assert_eq!(mode_name(mode_guid(name).unwrap()), name);
        }
        assert_eq!(mode_guid("turbo"), None);
        // An overlay Windows doesn't name (an OEM's) reads as balanced.
        assert_eq!(mode_name(GUID::from_u128(1)), "balanced");
    }
}
