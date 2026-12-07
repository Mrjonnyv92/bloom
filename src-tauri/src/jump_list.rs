//! App jump lists for the dock's right-click menu: the tasks, custom
//! categories and recent files an app shows on the Windows taskbar.
//!
//! Apps publish their tasks and custom categories through
//! `ICustomDestinationList`; Windows stores them per AppUserModelID in
//! `%APPDATA%\Microsoft\Windows\Recent\CustomDestinations\<hash>.customDestinations-ms`,
//! where the hash is a CRC-64 of the uppercased ID. The file holds a header,
//! then categories, each a run of serialized shell links (or shell items)
//! closed by a footer. There is no public API to read another app's list, so
//! the file is read here, with each link restored by the shell's own
//! `IPersistStream`. Recent files come from `IApplicationDocumentLists`.
//!
//! Many apps set their AppUserModelID only inside their own process (Steam's
//! is `Valve.Steam.Client`), where no other process can read it. When no ID
//! is known, the list whose tasks start the app's own program is used.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;
use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::Foundation::{HWND, PROPERTYKEY};
use windows::Win32::System::Com::StructuredStorage::{
    PropVariantClear, PropVariantToBoolean, PropVariantToStringAlloc,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistStream,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STREAM_SEEK_CUR,
};
use windows::Win32::UI::Shell::Common::IObjectArray;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    ApplicationDocumentLists, IApplicationDocumentLists, IShellItem, IShellLinkW,
    SHCreateMemStream, SHLoadIndirectString, ADLT_FREQUENT, ADLT_RECENT, SIGDN_FILESYSPATH,
    SIGDN_NORMALDISPLAY,
};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct JumpItem {
    pub title: String,
    /// What to start: a program, a file or a URL.
    pub path: String,
    pub args: String,
    pub workdir: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct JumpCategory {
    /// "tasks", "custom", "recent" or "frequent".
    pub kind: &'static str,
    /// The app's own heading for a custom category; empty otherwise.
    pub name: String,
    /// `None` marks a separator, which only tasks have.
    pub items: Vec<Option<JumpItem>>,
}

const FOOTER: u32 = 0xBABF_FBAB;
const SHELL_LINK: GUID = GUID::from_u128(0x00021401_0000_0000_c000_000000000046);
const PKEY_TITLE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
    pid: 2,
};
const PKEY_IS_DEST_LIST_SEPARATOR: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 6,
};
/// How many recent files to show, like the taskbar's default.
const RECENT_LIMIT: u32 = 10;

/// The name Windows gives an app's jump list files: a CRC-64 (reflected,
/// polynomial 0x92C64265D32139A4, initial value all ones) of the uppercased
/// AppUserModelID in UTF-16, in lowercase hex without leading zeros.
pub fn app_id_hash(app_id: &str) -> String {
    const POLY: u64 = 0x92C6_4265_D321_39A4;
    let mut crc = u64::MAX;
    for unit in app_id.to_uppercase().encode_utf16() {
        for byte in unit.to_le_bytes() {
            crc ^= byte as u64;
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ POLY
                } else {
                    crc >> 1
                };
            }
        }
    }
    format!("{crc:x}")
}

fn destinations_dir(kind: &str) -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join(format!("Microsoft\\Windows\\Recent\\{kind}")))
}

/// What a parsed list file holds: its categories, and the "known" categories
/// (recent, frequent) whose items Windows keeps elsewhere.
#[derive(Clone, Debug, Default)]
struct ParsedList {
    categories: Vec<JumpCategory>,
    known: Vec<&'static str>,
}

impl ParsedList {
    fn starts(&self, exe: &str) -> bool {
        self.categories
            .iter()
            .flat_map(|c| c.items.iter().flatten())
            .any(|item| item.path.eq_ignore_ascii_case(exe))
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn u32(&mut self) -> Option<u32> {
        let v = self.bytes.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(u32::from_le_bytes(v.try_into().ok()?))
    }
    fn u16(&mut self) -> Option<u16> {
        let v = self.bytes.get(self.pos..self.pos + 2)?;
        self.pos += 2;
        Some(u16::from_le_bytes(v.try_into().ok()?))
    }
    /// A GUID as it is laid out in memory: three little-endian fields, then
    /// eight bytes.
    fn guid(&mut self) -> Option<GUID> {
        let b = self.bytes.get(self.pos..self.pos + 16)?;
        self.pos += 16;
        Some(GUID::from_values(
            u32::from_le_bytes(b[0..4].try_into().ok()?),
            u16::from_le_bytes(b[4..6].try_into().ok()?),
            u16::from_le_bytes(b[6..8].try_into().ok()?),
            b[8..16].try_into().ok()?,
        ))
    }
}

fn wide_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len]).trim().to_string()
}

/// `@resource,-id` and `ms-resource:` titles name a string in the app's
/// resources rather than holding the text.
unsafe fn resolve_indirect(text: String) -> String {
    if !(text.starts_with('@') || text.starts_with("ms-resource:")) {
        return text;
    }
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let mut out = [0u16; 512];
    match SHLoadIndirectString(PCWSTR(wide.as_ptr()), &mut out, None) {
        Ok(()) => wide_to_string(&out),
        Err(_) => String::new(),
    }
}

unsafe fn string_property(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    let mut value = store.GetValue(key).ok()?;
    let text = PropVariantToStringAlloc(&value).ok().map(|p| {
        let s = String::from_utf16_lossy(p.as_wide());
        CoTaskMemFree(Some(p.0 as _));
        s
    });
    let _ = PropVariantClear(&mut value);
    text.filter(|s| !s.trim().is_empty())
}

unsafe fn bool_property(store: &IPropertyStore, key: &PROPERTYKEY) -> bool {
    let Ok(mut value) = store.GetValue(key) else {
        return false;
    };
    let result = PropVariantToBoolean(&value)
        .map(|b| b.as_bool())
        .unwrap_or(false);
    let _ = PropVariantClear(&mut value);
    result
}

/// One entry: `Some(None)` is a separator, `None` an entry that could not be
/// read (the list is abandoned then: its length can't be known).
unsafe fn read_entry(reader: &mut Reader) -> Option<Option<Option<JumpItem>>> {
    let clsid = reader.guid()?;
    let stream = SHCreateMemStream(Some(&reader.bytes[reader.pos..]))?;
    let persist: IPersistStream = CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER).ok()?;
    persist.Load(&stream).ok()?;
    let mut consumed = 0u64;
    stream.Seek(0, STREAM_SEEK_CUR, Some(&mut consumed)).ok()?;
    reader.pos += consumed as usize;

    if clsid == SHELL_LINK {
        let link: IShellLinkW = persist.cast().ok()?;
        let store: Option<IPropertyStore> = link.cast().ok();
        if store
            .as_ref()
            .is_some_and(|s| bool_property(s, &PKEY_IS_DEST_LIST_SEPARATOR))
        {
            return Some(Some(None));
        }
        let mut path = [0u16; 1024];
        let mut args = [0u16; 4096];
        let mut dir = [0u16; 1024];
        let mut desc = [0u16; 1024];
        let _ = link.GetPath(&mut path, std::ptr::null_mut(), 0);
        let _ = link.GetArguments(&mut args);
        let _ = link.GetWorkingDirectory(&mut dir);
        let _ = link.GetDescription(&mut desc);
        let path = wide_to_string(&path);
        let title = store
            .as_ref()
            .and_then(|s| string_property(s, &PKEY_TITLE))
            .map(|t| resolve_indirect(t))
            .filter(|t| !t.is_empty())
            .or_else(|| Some(resolve_indirect(wide_to_string(&desc))).filter(|t| !t.is_empty()))
            .or_else(|| {
                Path::new(&path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
            })
            .unwrap_or_default();
        if path.is_empty() || title.is_empty() {
            // An entry Bloom can't start (a packaged app's internal target).
            return Some(None);
        }
        return Some(Some(Some(JumpItem {
            title,
            path,
            args: wide_to_string(&args),
            workdir: wide_to_string(&dir),
        })));
    }
    // A shell item: a file or folder in a custom category.
    let item: IShellItem = persist.cast().ok()?;
    Some(shell_item_entry(&item).map(Some))
}

unsafe fn shell_item_entry(item: &IShellItem) -> Option<JumpItem> {
    let take = |p: windows::core::PWSTR| {
        let s = String::from_utf16_lossy(p.as_wide());
        CoTaskMemFree(Some(p.0 as _));
        s
    };
    let path = item.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take)?;
    let title = item
        .GetDisplayName(SIGDN_NORMALDISPLAY)
        .ok()
        .map(take)
        .unwrap_or_else(|| path.clone());
    Some(JumpItem {
        title,
        path,
        args: String::new(),
        workdir: String::new(),
    })
}

/// Parses a `.customDestinations-ms` file. Entries that can't be shown are
/// skipped; a file that can't be read to its end yields what came before.
unsafe fn parse_custom(bytes: &[u8]) -> ParsedList {
    let mut out = ParsedList::default();
    let mut r = Reader { bytes, pos: 0 };
    let (Some(2), Some(count), Some(_)) = (r.u32(), r.u32(), r.u32()) else {
        return out;
    };
    for _ in 0..count {
        let Some(kind) = r.u32() else { break };
        let (category, entries) = match kind {
            0 => {
                let Some(len) = r.u16() else { break };
                let Some(raw) = r.bytes.get(r.pos..r.pos + len as usize * 2) else {
                    break;
                };
                let units: Vec<u16> = raw
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                r.pos += len as usize * 2;
                let name = resolve_indirect(String::from_utf16_lossy(&units));
                let Some(n) = r.u32() else { break };
                (("custom", name), n)
            }
            1 => {
                match r.u32() {
                    Some(1) => out.known.push("frequent"),
                    Some(2) => out.known.push("recent"),
                    _ => {}
                }
                if r.u32() != Some(FOOTER) {
                    break;
                }
                continue;
            }
            2 => {
                let Some(n) = r.u32() else { break };
                (("tasks", String::new()), n)
            }
            _ => break,
        };
        let mut items = Vec::new();
        let mut complete = true;
        for _ in 0..entries {
            match read_entry(&mut r) {
                Some(Some(entry)) => items.push(entry),
                Some(None) => {}
                None => {
                    complete = false;
                    break;
                }
            }
        }
        // No separator at either end or twice in a row.
        let mut cleaned: Vec<Option<JumpItem>> = Vec::new();
        for item in items {
            if item.is_none() && cleaned.last().is_none_or(|last| last.is_none()) {
                continue;
            }
            cleaned.push(item);
        }
        while cleaned.last().is_some_and(|last| last.is_none()) {
            cleaned.pop();
        }
        if !cleaned.is_empty() {
            out.categories.push(JumpCategory {
                kind: category.0,
                name: category.1,
                items: cleaned,
            });
        }
        if !complete || r.u32() != Some(FOOTER) {
            break;
        }
    }
    out
}

/// Parsed files by path, kept while the file is unchanged.
static PARSED: Mutex<Option<HashMap<PathBuf, (SystemTime, ParsedList)>>> = Mutex::new(None);

unsafe fn parsed(path: &Path) -> Option<(SystemTime, ParsedList)> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    if let Ok(cache) = PARSED.lock() {
        if let Some((when, list)) = cache.as_ref().and_then(|c| c.get(path)) {
            if *when == modified {
                return Some((modified, list.clone()));
            }
        }
    }
    let bytes = std::fs::read(path).ok()?;
    let list = parse_custom(&bytes);
    if let Ok(mut cache) = PARSED.lock() {
        cache
            .get_or_insert_with(HashMap::new)
            .insert(path.to_path_buf(), (modified, list.clone()));
    }
    Some((modified, list))
}

/// The app's list: by AppUserModelID when one is known, otherwise the most
/// recently written list whose entries start the app's program.
unsafe fn find_list(exe: &str, app_ids: &[String]) -> Option<ParsedList> {
    let dir = destinations_dir("CustomDestinations")?;
    for id in app_ids {
        let path = dir.join(format!("{}.customDestinations-ms", app_id_hash(id)));
        if let Some((_, list)) = parsed(&path) {
            return Some(list);
        }
    }
    if exe.is_empty() {
        return None;
    }
    std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("customDestinations-ms"))
        })
        .filter_map(|p| parsed(&p))
        .filter(|(_, list)| list.starts(exe))
        .max_by_key(|(when, _)| *when)
        .map(|(_, list)| list)
}

/// Recent or frequent files Windows recorded for the app.
unsafe fn document_list(app_id: &str, frequent: bool, exe: &str) -> Vec<Option<JumpItem>> {
    let Ok(lists) = CoCreateInstance::<_, IApplicationDocumentLists>(
        &ApplicationDocumentLists,
        None,
        CLSCTX_INPROC_SERVER,
    ) else {
        return Vec::new();
    };
    let id: Vec<u16> = app_id.encode_utf16().chain(Some(0)).collect();
    if lists.SetAppID(PCWSTR(id.as_ptr())).is_err() {
        return Vec::new();
    }
    let kind = if frequent { ADLT_FREQUENT } else { ADLT_RECENT };
    let Ok(array) = lists.GetList::<IObjectArray>(kind, RECENT_LIMIT) else {
        return Vec::new();
    };
    let count = array.GetCount().unwrap_or(0);
    (0..count)
        .filter_map(|i| {
            if let Ok(item) = array.GetAt::<IShellItem>(i) {
                return shell_item_entry(&item);
            }
            let link: IShellLinkW = array.GetAt(i).ok()?;
            let mut path = [0u16; 1024];
            link.GetPath(&mut path, std::ptr::null_mut(), 0).ok()?;
            let path = wide_to_string(&path);
            let title = Path::new(&path).file_name()?.to_string_lossy().into_owned();
            Some(JumpItem {
                title,
                path,
                args: String::new(),
                workdir: String::new(),
            })
        })
        // A recent file opens in this app, as it does from the taskbar.
        .map(|mut item| {
            if !exe.is_empty() && !item.path.eq_ignore_ascii_case(exe) {
                item.args = format!("\"{}\"", item.path);
                item.path = exe.to_string();
            }
            Some(item)
        })
        .collect()
}

/// AppUserModelIDs the app's windows carry, set per window or by its package.
fn window_app_ids(hwnds: &[isize]) -> Vec<String> {
    let mut ids = Vec::new();
    for &raw in hwnds {
        let hwnd = HWND(raw as *mut _);
        let id = crate::utils::get_window_app_user_model_id(hwnd).or_else(|| unsafe {
            use windows::Win32::System::Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            };
            use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let id = crate::utils::process_app_user_model_id(process);
            let _ = windows::Win32::Foundation::CloseHandle(process);
            id
        });
        if let Some(id) = id {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    ids
}

fn build(exe: &str, hwnds: &[isize]) -> Vec<JumpCategory> {
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let app_ids = window_app_ids(hwnds);
        let list = find_list(exe, &app_ids).unwrap_or_default();
        let mut categories = Vec::new();
        // Like the taskbar: known categories first, then custom ones, tasks last.
        if let Some(id) = app_ids.first() {
            let mut wanted = list.known.clone();
            if wanted.is_empty() {
                wanted.push("recent");
            }
            for kind in wanted {
                let items = document_list(id, kind == "frequent", exe);
                if !items.is_empty() {
                    categories.push(JumpCategory {
                        kind,
                        name: String::new(),
                        items,
                    });
                }
            }
        }
        categories.extend(
            list.categories
                .iter()
                .filter(|c| c.kind == "custom")
                .cloned(),
        );
        categories.extend(list.categories.into_iter().filter(|c| c.kind == "tasks"));
        if initialized {
            CoUninitialize();
        }
        categories
    }
}

/// The jump list for a dock app: `exe` is its program, `hwnds` its windows.
#[tauri::command]
pub async fn get_jump_list(exe: String, hwnds: Vec<isize>) -> Vec<JumpCategory> {
    tauri::async_runtime::spawn_blocking(move || {
        // A pinned shortcut stands for the program it starts.
        let exe = if exe.to_lowercase().ends_with(".lnk") {
            unsafe {
                let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
                let target = crate::utils::resolve_shortcut(&exe).map(|(target, _)| target);
                if initialized {
                    CoUninitialize();
                }
                target.unwrap_or(exe)
            }
        } else {
            exe
        };
        build(&exe, &hwnds)
    })
    .await
    .unwrap_or_default()
}

/// Starts a jump list entry the way the taskbar does.
#[tauri::command]
pub async fn open_jump_item(item: JumpItem) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || unsafe {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (path, args, dir) = (wide(&item.path), wide(&item.args), wide(&item.workdir));
        let result = ShellExecuteW(
            None,
            windows::core::w!("open"),
            PCWSTR(path.as_ptr()),
            if item.args.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(args.as_ptr())
            },
            if item.workdir.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(dir.as_ptr())
            },
            SW_SHOWNORMAL,
        );
        if result.0 as usize > 32 {
            Ok(())
        } else {
            Err(format!("Windows could not open {}.", item.title))
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_app_ids_like_windows() {
        // Steam's jump list file on a real machine.
        assert_eq!(app_id_hash("Valve.Steam.Client"), "d356105fac5527ef");
        assert_eq!(app_id_hash("valve.steam.client"), "d356105fac5527ef");
    }

    #[test]
    fn reads_guids_in_file_layout() {
        let bytes = [
            0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x46,
        ];
        let mut r = Reader {
            bytes: &bytes,
            pos: 0,
        };
        assert_eq!(r.guid(), Some(SHELL_LINK));
    }

    #[test]
    fn a_file_with_another_version_is_empty() {
        let list = unsafe { parse_custom(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]) };
        assert!(list.categories.is_empty());
    }
}
